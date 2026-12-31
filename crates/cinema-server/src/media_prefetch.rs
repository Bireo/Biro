//! Multi-Thread HTTP Range Prefetch & Bounded LRU Ring-Buffer Proxy (`MediaPrefetchEngine`):
//! Accelerates high-bitrate 4K HTTP streams (Quark / UC / 115 / Emby / WebDAV / Stremio)
//! proxied via `/api/media/{token}` by converting single-connection browser reads into
//! parallel 2 MiB aligned HTTP Range fetches with single-flight deduplication and
//! bounded global LRU + idle eviction.

use axum::body::{Body, Bytes};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::stream;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};

/// Aligned chunk size for upstream parallel Range fetches (2 MiB).
pub const CHUNK_SIZE: u64 = 2 * 1024 * 1024;
/// Number of aligned chunks to prefetch ahead of the active read cursor (8 MiB).
pub const LOOKAHEAD_CHUNKS: u64 = 4;
/// Reduced lookahead depth for rate-limited cloud CDNs to prevent 429/403 throttling.
const CLOUD_CDN_LOOKAHEAD_CHUNKS: u64 = 1;
/// Maximum concurrent upstream Range fetches per media token session.
pub const MAX_CONCURRENT_FETCHES: usize = 4;
/// Reduced per-session concurrency for rate-limited cloud CDNs.
const CLOUD_CDN_MAX_CONCURRENT_FETCHES: usize = 2;
/// Global cached chunk cap across all sessions (48 × 2 MiB = 96 MiB).
pub const MAX_CACHED_CHUNKS: usize = 48;
/// Peak adaptive lookahead depth on sustained sequential strong-ETag playback (12 MiB).
const MAX_ADAPTIVE_LOOKAHEAD_CHUNKS: u64 = 6;
/// Minimum interval between full-map idle sweeps (individual entries still expire in O(1) on access).
const EVICT_SWEEP_INTERVAL: Duration = Duration::from_secs(5);

/// Only engage multi-thread chunked prefetch for Range-capable files >= 16 MiB.
const MIN_PREFETCH_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Fast probe timeout so slow CDNs never stall playback startup.
const PROBE_TIMEOUT: Duration = Duration::from_millis(4500);
/// Cached upstream metadata TTL (10 minutes).
const META_TTL: Duration = Duration::from_secs(600);
/// Idle chunk eviction TTL (90 seconds).
const CHUNK_IDLE_TTL: Duration = Duration::from_secs(90);
/// Maximum cached metadata / stats / semaphore entries to bound memory on long-lived servers.
const MAX_TRACKED_TOKENS: usize = 128;

const EXPOSED_PREFETCH_HEADERS: &str =
    "X-Biro-Prefetch, Content-Range, Content-Length, Accept-Ranges";

#[derive(Clone, Debug)]
struct StreamMeta {
    total_len: u64,
    content_type: String,
    supports_range: bool,
    strong_etag: Option<String>,
    probed_at: Instant,
}

#[derive(Clone)]
struct CachedChunk {
    data: Bytes,
    last_access: Instant,
    access_seq: u64,
}

struct ChunkLruCache {
    entries: HashMap<(String, u64), CachedChunk>,
    seq: u64,
    last_evict: Instant,
}

impl ChunkLruCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            seq: 0,
            last_evict: Instant::now(),
        }
    }

    fn next_seq(&mut self) -> u64 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    fn evict_idle(&mut self, now: Instant) {
        if now.saturating_duration_since(self.last_evict) < EVICT_SWEEP_INTERVAL {
            return;
        }
        self.last_evict = now;
        self.entries
            .retain(|_, v| now.saturating_duration_since(v.last_access) <= CHUNK_IDLE_TTL);
    }

    fn get(&mut self, token: &str, chunk_idx: u64) -> Option<Bytes> {
        let now = Instant::now();
        self.evict_idle(now);
        let key = (token.to_string(), chunk_idx);
        let is_fresh = self
            .entries
            .get(&key)
            .is_some_and(|e| now.saturating_duration_since(e.last_access) <= CHUNK_IDLE_TTL);
        if is_fresh {
            let seq = self.next_seq();
            if let Some(entry) = self.entries.get_mut(&key) {
                entry.last_access = now;
                entry.access_seq = seq;
                return Some(entry.data.clone());
            }
        } else {
            self.entries.remove(&key);
        }
        None
    }

    fn contains_fresh(&mut self, token: &str, chunk_idx: u64) -> bool {
        let now = Instant::now();
        self.evict_idle(now);
        let key = (token.to_string(), chunk_idx);
        match self.entries.get(&key) {
            Some(entry) if now.saturating_duration_since(entry.last_access) <= CHUNK_IDLE_TTL => true,
            Some(_) => {
                self.entries.remove(&key);
                false
            }
            None => false,
        }
    }

    fn missing_in_range(&mut self, token: &str, start_idx: u64, end_idx: u64) -> Vec<u64> {
        let now = Instant::now();
        self.evict_idle(now);
        let mut missing = Vec::with_capacity((end_idx.saturating_sub(start_idx) + 1) as usize);
        for idx in start_idx..=end_idx {
            let key = (token.to_string(), idx);
            let fresh = self
                .entries
                .get(&key)
                .is_some_and(|e| now.saturating_duration_since(e.last_access) <= CHUNK_IDLE_TTL);
            if !fresh {
                missing.push(idx);
            }
        }
        missing
    }

    fn insert(&mut self, token: String, chunk_idx: u64, data: Bytes) {
        let now = Instant::now();
        self.evict_idle(now);
        let seq = self.next_seq();
        self.entries.insert(
            (token, chunk_idx),
            CachedChunk {
                data,
                last_access: now,
                access_seq: seq,
            },
        );
        while self.entries.len() > MAX_CACHED_CHUNKS {
            if let Some(lru_key) = self
                .entries
                .iter()
                .min_by_key(|(_, v)| v.access_seq)
                .map(|(k, _)| k.clone())
            {
                self.entries.remove(&lru_key);
            } else {
                break;
            }
        }
    }

    fn count_for_token(&mut self, token: &str) -> usize {
        self.evict_idle(Instant::now());
        self.entries.keys().filter(|(t, _)| t == token).count()
    }
}

#[derive(Clone)]
enum InflightState {
    Pending,
    Ready(Bytes),
    Failed(String),
}

#[derive(Clone, Debug)]
struct TokenStats {
    cache_hits: u64,
    cache_misses: u64,
    bytes_fetched: u64,
    measured_mbps: f64,
    updated_at: Instant,
}

impl Default for TokenStats {
    fn default() -> Self {
        Self {
            cache_hits: 0,
            cache_misses: 0,
            bytes_fetched: 0,
            measured_mbps: 0.0,
            updated_at: Instant::now(),
        }
    }
}

struct SessionGate {
    sem: Arc<Semaphore>,
    last_used: Instant,
}

struct PrefetchInner {
    meta_cache: RwLock<HashMap<String, StreamMeta>>,
    chunk_cache: Mutex<ChunkLruCache>,
    inflight: Mutex<HashMap<(String, u64), watch::Receiver<InflightState>>>,
    sessions: Mutex<HashMap<String, SessionGate>>,
    stats: Mutex<HashMap<String, TokenStats>>,
    bypass_loopback: bool,
}

/// Multi-thread aligned Range prefetch & bounded LRU ring-buffer engine.
#[derive(Clone)]
pub struct MediaPrefetchEngine {
    inner: Arc<PrefetchInner>,
}

impl Default for MediaPrefetchEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaPrefetchEngine {
    pub fn new() -> Self {
        Self::with_loopback_policy(true)
    }

    fn with_loopback_policy(bypass_loopback: bool) -> Self {
        Self {
            inner: Arc::new(PrefetchInner {
                meta_cache: RwLock::new(HashMap::new()),
                chunk_cache: Mutex::new(ChunkLruCache::new()),
                inflight: Mutex::new(HashMap::new()),
                sessions: Mutex::new(HashMap::new()),
                stats: Mutex::new(HashMap::new()),
                bypass_loopback,
            }),
        }
    }

    #[cfg(test)]
    fn new_allowing_loopback_for_test() -> Self {
        Self::with_loopback_policy(false)
    }

    /// Learn an immutable representation from the already-authorized ordinary
    /// response. No extra HEAD or Range is needed on the first playback request.
    pub fn observe_direct_response(&self,token:&str,status:reqwest::StatusCode,headers:&reqwest::header::HeaderMap){
        if !status.is_success(){return;}
        let no_store=headers.get_all(header::CACHE_CONTROL).iter().filter_map(|v|v.to_str().ok())
            .any(|v|v.split(',').any(|part|part.trim().eq_ignore_ascii_case("no-store")));
        let content_type=header_str(headers,header::CONTENT_TYPE).unwrap_or("application/octet-stream").to_owned();
        let encoding_ok=header_str(headers,header::CONTENT_ENCODING).is_none_or(|v|v.eq_ignore_ascii_case("identity"));
        let declared_len=header_str(headers,header::CONTENT_LENGTH).and_then(|v|v.parse::<u64>().ok());
        let strong=strong_etag(headers);
        let total=if status==reqwest::StatusCode::PARTIAL_CONTENT{
            header_str(headers,header::CONTENT_RANGE).and_then(|raw|{
                let (range,total)=raw.strip_prefix("bytes ")?.split_once('/')?;
                let (start,end)=range.split_once('-')?;
                let (start,end,total)=(start.parse::<u64>().ok()?,end.parse::<u64>().ok()?,total.parse::<u64>().ok()?);
                (start<=end&&end<total&&declared_len==end.checked_sub(start)?.checked_add(1)).then_some(total)
            })
        }else if status==reqwest::StatusCode::OK&&header_str(headers,header::ACCEPT_RANGES).is_some_and(|v|v.eq_ignore_ascii_case("bytes")){
            declared_len
        }else{None};
        let supports=!no_store&&encoding_ok&&!is_hls_content_type(&content_type)&&strong.is_some()&&total.is_some_and(|n|n>=MIN_PREFETCH_FILE_BYTES);
        self.inner.store_meta(token,StreamMeta{total_len:total.unwrap_or(0),content_type,supports_range:supports,
            strong_etag:if supports{strong}else{None},probed_at:Instant::now()});
    }

    /// The public media proxy only attempts prefetch after a real direct response
    /// established validators. A warm miss has a short absolute budget and then
    /// falls back to the original single-stream request. Unknown is not failure.
    pub async fn serve_warm_range(&self,token:&str,client:&Client,url:&str,extra_headers:&HashMap<String,String>,
        req_headers:&HeaderMap,budget:Duration)->Option<Response>{
        if budget.is_zero(){return None;}
        let fresh=self.inner.meta_cache.read().ok().and_then(|m|m.get(token).cloned())
            .is_some_and(|m|m.supports_range&&m.strong_etag.is_some()&&m.probed_at.elapsed()<META_TTL);
        if !fresh{return None;}
        tokio::time::timeout(budget,self.serve_range(token,client,url,extra_headers,req_headers)).await.ok().flatten()
    }

    /// Serves a browser HTTP Range (or full-file GET) via aligned 2 MiB parallel chunk prefetch.
    /// Returns `None` if upstream is a loopback/P2P torrent stream, does not support Range, is
    /// `< 16 MiB`, looks like an HLS manifest, or fails initial probing/fetch — letting the
    /// caller fall back transparently to `proxy_http_stream`.
    pub async fn serve_range(
        &self,
        token: &str,
        client: &Client,
        url: &str,
        extra_headers: &HashMap<String, String>,
        req_headers: &HeaderMap,
    ) -> Option<Response> {
        if is_p2p_torrent_url(url) || (self.inner.bypass_loopback && is_loopback_url(url)) {
            return None;
        }

        let meta = self
            .inner
            .probe_or_get_meta(token, client, url, extra_headers)
            .await?;

        if !meta.supports_range || meta.total_len < MIN_PREFETCH_FILE_BYTES {
            return None;
        }
        // Never stitch independently fetched ranges without a strong validator.
        // For servers that omit it, keep the original single-response route.
        let validator = meta.strong_etag.as_deref()?;
        if req_headers.get(header::IF_RANGE).is_some_and(|v| v.to_str().ok() != Some(validator)) {
            return None;
        }
        let version_key = format!("{token}\n{validator}");
        let token = version_key.as_str();
        let mut versioned_headers = extra_headers.clone();
        versioned_headers.retain(|k, _| !k.eq_ignore_ascii_case("if-range") && !k.eq_ignore_ascii_case("accept-encoding"));
        versioned_headers.insert("If-Range".into(), validator.to_string());
        versioned_headers.insert("Accept-Encoding".into(), "identity".into());
        let extra_headers = &versioned_headers;

        let range_header = req_headers
            .get(header::RANGE)
            .and_then(|v| v.to_str().ok());

        let (start, end, is_partial) = if let Some(rh) = range_header {
            match core_casting::proxy::parse_single_byte_range(rh, meta.total_len) {
                Some((s, e)) => (s, e, true),
                None => {
                    return Some(
                        Response::builder()
                            .status(StatusCode::RANGE_NOT_SATISFIABLE)
                            .header(header::CONTENT_RANGE, format!("bytes */{}", meta.total_len))
                            .header(header::ACCEPT_RANGES, "bytes")
                            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                            .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, EXPOSED_PREFETCH_HEADERS)
                            .body(Body::empty())
                            .unwrap_or_else(|_| StatusCode::RANGE_NOT_SATISFIABLE.into_response()),
                    );
                }
            }
        } else {
            (0, meta.total_len - 1, false)
        };

        let first_chunk_idx = start / CHUNK_SIZE;
        let max_chunk_idx = (meta.total_len - 1) / CHUNK_SIZE;

        // Fetch (or hit cache for) the first chunk before committing response headers so
        // `X-Biro-Prefetch` is exact and upstream errors fall back cleanly to `proxy_http_stream`.
        let (first_bytes, first_hit) = match self
            .inner
            .get_or_fetch_first_with_lookahead(
                token,
                client,
                url,
                extra_headers,
                meta.total_len,
                first_chunk_idx,
                max_chunk_idx,
            )
            .await
        {
            Ok(pair) => pair,
            Err(_) => return None,
        };

        let content_len = end - start + 1;
        let stream_state = RangeStreamState {
            inner: self.inner.clone(),
            token: token.to_string(),
            client: client.clone(),
            url: url.to_string(),
            extra_headers: extra_headers.clone(),
            total_len: meta.total_len,
            max_chunk_idx,
            pos: start,
            end,
            prefetched_first: Some((first_chunk_idx, first_bytes)),
        };

        let byte_stream = stream::unfold(stream_state, |mut st| async move {
            if st.pos > st.end {
                return None;
            }
            let chunk_idx = st.pos / CHUNK_SIZE;
            let chunk_start = chunk_idx * CHUNK_SIZE;

            let chunk_bytes = if let Some((idx, bytes)) = st.prefetched_first.take() {
                if idx == chunk_idx {
                    bytes
                } else {
                    match st
                        .inner
                        .get_or_fetch_chunk(
                            &st.token,
                            &st.client,
                            &st.url,
                            &st.extra_headers,
                            st.total_len,
                            chunk_idx,
                            true,
                        )
                        .await
                    {
                        Ok((b, _)) => b,
                        Err(e) => {
                            st.pos = st.end.saturating_add(1);
                            return Some((
                                Err(std::io::Error::other(e)),
                                st,
                            ));
                        }
                    }
                }
            } else {
                match st
                    .inner
                    .get_or_fetch_chunk(
                        &st.token,
                        &st.client,
                        &st.url,
                        &st.extra_headers,
                        st.total_len,
                        chunk_idx,
                        true,
                    )
                    .await
                {
                    Ok((b, _)) => b,
                    Err(e) => {
                        st.pos = st.end.saturating_add(1);
                        return Some((
                            Err(std::io::Error::other(e)),
                            st,
                        ));
                    }
                }
            };

            // Keep the ring-buffer saturated ahead of the streaming cursor.
            st.inner.spawn_lookahead(
                &st.token,
                &st.client,
                &st.url,
                &st.extra_headers,
                st.total_len,
                chunk_idx,
                st.max_chunk_idx,
            );

            let chunk_end = ((chunk_idx + 1) * CHUNK_SIZE - 1).min(st.total_len - 1);
            let slice_end_abs = st.end.min(chunk_end);
            let rel_start = (st.pos - chunk_start) as usize;
            let rel_end_excl = (slice_end_abs - chunk_start + 1) as usize;

            if rel_start >= chunk_bytes.len() || rel_end_excl > chunk_bytes.len() {
                st.pos = st.end.saturating_add(1);
                return Some((
                    Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "upstream chunk shorter than expected range",
                    )),
                    st,
                ));
            }

            let out = chunk_bytes.slice(rel_start..rel_end_excl);
            st.pos = slice_end_abs + 1;
            Some((Ok::<Bytes, std::io::Error>(out), st))
        });

        let mut builder = Response::builder()
            .status(if is_partial {
                StatusCode::PARTIAL_CONTENT
            } else {
                StatusCode::OK
            })
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_TYPE, crate::media_security::media_content_type(&meta.content_type))
            .header("X-Content-Type-Options","nosniff")
            .header("Content-Security-Policy","default-src 'none'; sandbox")
            .header(header::ETAG, validator)
            .header(header::CONTENT_LENGTH, content_len.to_string())
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, EXPOSED_PREFETCH_HEADERS)
            .header("X-Biro-Prefetch", if first_hit { "hit" } else { "miss" });

        if is_partial {
            builder = builder.header(
                header::CONTENT_RANGE,
                format!("bytes {start}-{end}/{}", meta.total_len),
            );
        }

        Some(
            builder
                .body(Body::from_stream(byte_stream))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        )
    }

    /// Returns per-token prefetch cache & throughput telemetry JSON for `/api/media/{token}/stats`.
    pub async fn stats_json(&self, token: &str) -> Value {
        let meta = self
            .inner
            .meta_cache
            .read()
            .ok()
            .and_then(|m| m.get(token).cloned());
        let version_key = meta.as_ref().and_then(|m| m.strong_etag.as_ref()).map(|tag| format!("{token}\n{tag}"));
        let stats_key = version_key.as_deref().unwrap_or(token);
        let stats = self
            .inner
            .stats
            .lock()
            .ok()
            .and_then(|s| s.get(stats_key).cloned())
            .unwrap_or_default();
        let cached_chunks = self
            .inner
            .chunk_cache
            .lock()
            .map(|mut c| c.count_for_token(stats_key))
            .unwrap_or(0);

        let (total_len, active) = match meta {
            Some(m) => (
                m.total_len,
                m.supports_range && m.strong_etag.is_some() && m.total_len >= MIN_PREFETCH_FILE_BYTES,
            ),
            None => (0, false),
        };

        json!({
            "ok": true,
            "token": token,
            "active": active,
            "cache_hits": stats.cache_hits,
            "cache_misses": stats.cache_misses,
            "bytes_fetched": stats.bytes_fetched,
            "measured_mbps": (stats.measured_mbps * 100.0).round() / 100.0,
            "total_len": total_len,
            "cached_chunks": cached_chunks,
            "chunk_size": CHUNK_SIZE,
            "lookahead_chunks": LOOKAHEAD_CHUNKS,
            "max_cached_chunks": MAX_CACHED_CHUNKS,
        })
    }
}

struct RangeStreamState {
    inner: Arc<PrefetchInner>,
    token: String,
    client: Client,
    url: String,
    extra_headers: HashMap<String, String>,
    total_len: u64,
    max_chunk_idx: u64,
    pos: u64,
    end: u64,
    prefetched_first: Option<(u64, Bytes)>,
}

impl PrefetchInner {
    fn session_semaphore(&self, token: &str, url: &str) -> Arc<Semaphore> {
        let now = Instant::now();
        let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(gate) = guard.get_mut(token) {
            gate.last_used = now;
            return gate.sem.clone();
        }
        if guard.len() >= MAX_TRACKED_TOKENS {
            if let Some(oldest) = guard
                .iter()
                .min_by_key(|(_, g)| g.last_used)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest);
            }
        }
        let max_permits = if is_rate_limited_cloud_cdn(url) {
            CLOUD_CDN_MAX_CONCURRENT_FETCHES
        } else {
            MAX_CONCURRENT_FETCHES
        };
        let sem = Arc::new(Semaphore::new(max_permits));
        guard.insert(
            token.to_string(),
            SessionGate {
                sem: sem.clone(),
                last_used: now,
            },
        );
        sem
    }

    fn record_hit_or_miss(&self, token: &str, is_hit: bool) {
        let now = Instant::now();
        let mut guard = self.stats.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.contains_key(token) && guard.len() >= MAX_TRACKED_TOKENS {
            if let Some(oldest) = guard
                .iter()
                .min_by_key(|(_, st)| st.updated_at)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest);
            }
        }
        let entry = guard.entry(token.to_string()).or_default();
        if is_hit {
            entry.cache_hits = entry.cache_hits.saturating_add(1);
        } else {
            entry.cache_misses = entry.cache_misses.saturating_add(1);
        }
        entry.updated_at = now;
    }

    fn record_fetch_throughput(&self, token: &str, bytes_len: usize, elapsed: Duration) {
        let now = Instant::now();
        let secs = elapsed.as_secs_f64().max(0.001);
        let instant_mbps = (bytes_len as f64 * 8.0) / (secs * 1_000_000.0);
        let mut guard = self.stats.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.entry(token.to_string()).or_default();
        entry.bytes_fetched = entry.bytes_fetched.saturating_add(bytes_len as u64);
        entry.measured_mbps = if entry.measured_mbps <= 0.0 {
            instant_mbps
        } else {
            0.35 * instant_mbps + 0.65 * entry.measured_mbps
        };
        entry.updated_at = now;
    }

    async fn probe_or_get_meta(
        &self,
        token: &str,
        client: &Client,
        url: &str,
        extra_headers: &HashMap<String, String>,
    ) -> Option<StreamMeta> {
        let now = Instant::now();
        if let Ok(map) = self.meta_cache.read() {
            if let Some(cached) = map.get(token) {
                if now.saturating_duration_since(cached.probed_at) < META_TTL {
                    return Some(cached.clone());
                }
            }
        }

        // 1. Try lightweight HEAD first, except for signed cloud CDNs that reject HEAD or add RTT.
        if !should_skip_head_probe(url) {
            let head_req = apply_extra_headers(client.head(url), extra_headers)
                .header(header::ACCEPT_ENCODING, "identity")
                .timeout(PROBE_TIMEOUT);
            if let Ok(resp) = head_req.send().await {
                if resp.status().is_success() {
                    let ct = header_str(resp.headers(), header::CONTENT_TYPE)
                        .unwrap_or("application/octet-stream")
                        .to_string();
                    if is_hls_content_type(&ct) {
                        let meta = StreamMeta {
                            total_len: 0,
                            content_type: ct,
                            supports_range: false,
                            strong_etag: strong_etag(resp.headers()),
                            probed_at: Instant::now(),
                        };
                        self.store_meta(token, meta.clone());
                        return Some(meta);
                    }

                    let accept_ranges = header_str(resp.headers(), header::ACCEPT_RANGES)
                        .map(|s| s.to_ascii_lowercase());
                    let content_len = header_str(resp.headers(), header::CONTENT_LENGTH)
                        .and_then(|s| s.trim().parse::<u64>().ok());

                    if let Some(ar) = &accept_ranges {
                        if ar.contains("none") {
                            let meta = StreamMeta {
                                total_len: content_len.unwrap_or(0),
                                content_type: ct,
                                supports_range: false,
                                strong_etag: strong_etag(resp.headers()),
                                probed_at: Instant::now(),
                            };
                            self.store_meta(token, meta.clone());
                            return Some(meta);
                        }
                        if ar.contains("bytes") {
                            if let Some(len) = content_len.filter(|_| strong_etag(resp.headers()).is_some()) {
                                let meta = StreamMeta {
                                    total_len: len,
                                    content_type: ct,
                                    supports_range: true,
                                    strong_etag: strong_etag(resp.headers()),
                                    probed_at: Instant::now(),
                                };
                                self.store_meta(token, meta.clone());
                                return Some(meta);
                            }
                        }
                    }
                }
            }
        }

        // 2. Single `Range: bytes=0-0` probe for signed cloud CDNs or servers rejecting HEAD.
        let probe_req = apply_extra_headers(client.get(url), extra_headers)
            .header(header::RANGE, "bytes=0-0")
            .header(header::ACCEPT_ENCODING, "identity")
            .timeout(PROBE_TIMEOUT);
        let mut resp = probe_req.send().await.ok()?;
        let status = resp.status();
        let ct = header_str(resp.headers(), header::CONTENT_TYPE)
            .unwrap_or("application/octet-stream")
            .to_string();

        if is_hls_content_type(&ct) {
            let meta = StreamMeta {
                total_len: 0,
                content_type: ct,
                supports_range: false,
                strong_etag: strong_etag(resp.headers()),
                probed_at: Instant::now(),
            };
            self.store_meta(token, meta.clone());
            return Some(meta);
        }

        if status == reqwest::StatusCode::PARTIAL_CONTENT {
            let total_len = header_str(resp.headers(), header::CONTENT_RANGE)
                .and_then(|raw| {
                    let len = parse_content_range_total(raw)?;
                    (raw == format!("bytes 0-0/{len}")).then_some(len)
                });
            if let Ok(Some(first_chunk)) = resp.chunk().await {
                if looks_like_hls_manifest_prefix(&first_chunk) {
                    let meta = StreamMeta {
                        total_len: total_len.unwrap_or(0),
                        content_type: ct,
                        supports_range: false,
                        strong_etag: strong_etag(resp.headers()),
                        probed_at: Instant::now(),
                    };
                    self.store_meta(token, meta.clone());
                    return Some(meta);
                }
            }
            if let Some(len) = total_len {
                let meta = StreamMeta {
                    total_len: len,
                    content_type: ct,
                    supports_range: true,
                    strong_etag: strong_etag(resp.headers()),
                    probed_at: Instant::now(),
                };
                self.store_meta(token, meta.clone());
                return Some(meta);
            }
        } else if status.is_success() {
            // Upstream ignored Range header and sent 200 OK — peek first chunk for HLS/non-range.
            let total_len = header_str(resp.headers(), header::CONTENT_LENGTH)
                .and_then(|s| s.trim().parse::<u64>().ok())
                .unwrap_or(0);
            let _ = resp.chunk().await;
            let meta = StreamMeta {
                total_len,
                content_type: ct,
                supports_range: false,
                strong_etag: strong_etag(resp.headers()),
                probed_at: Instant::now(),
            };
            self.store_meta(token, meta.clone());
            return Some(meta);
        }

        None
    }

    fn store_meta(&self, token: &str, meta: StreamMeta) {
        if let Ok(mut map) = self.meta_cache.write() {
            if !map.contains_key(token) && map.len() >= MAX_TRACKED_TOKENS {
                if let Some(oldest) = map
                    .iter()
                    .min_by_key(|(_, m)| m.probed_at)
                    .map(|(k, _)| k.clone())
                {
                    map.remove(&oldest);
                }
            }
            map.insert(token.to_string(), meta);
        }
    }

    /// Fetches the first requested chunk with priority (acquiring its permit before spawning
    /// lookahead tasks so lookahead never starves initial playback), while kicking off parallel
    /// lookahead immediately so chunks `first+1..=first+LOOKAHEAD_CHUNKS` fetch concurrently.
    #[allow(clippy::too_many_arguments)]
    async fn get_or_fetch_first_with_lookahead(
        self: &Arc<Self>,
        token: &str,
        client: &Client,
        url: &str,
        extra_headers: &HashMap<String, String>,
        total_len: u64,
        first_chunk_idx: u64,
        max_chunk_idx: u64,
    ) -> Result<(Bytes, bool), String> {
        let cached_first = self
            .chunk_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(token, first_chunk_idx);
        if let Some(bytes) = cached_first {
            self.record_hit_or_miss(token, true);
            self.spawn_lookahead(
                token,
                client,
                url,
                extra_headers,
                total_len,
                first_chunk_idx,
                max_chunk_idx,
            );
            return Ok((bytes, true));
        }

        let sem = self.session_semaphore(token, url);
        let rx = match self.claim_or_join_inflight(token, first_chunk_idx) {
            ClaimOutcome::Cached(bytes) => {
                self.record_hit_or_miss(token, true);
                self.spawn_lookahead(
                    token,
                    client,
                    url,
                    extra_headers,
                    total_len,
                    first_chunk_idx,
                    max_chunk_idx,
                );
                return Ok((bytes, true));
            }
            ClaimOutcome::Joined(rx) => {
                self.record_hit_or_miss(token, false);
                rx
            }
            ClaimOutcome::Leader(tx, rx) => {
                self.record_hit_or_miss(token, false);
                // Acquire permit for the priority first chunk BEFORE spawning lookahead tasks.
                // Never await after claiming a unique inflight slot: a dropped
                // request would orphan the watch receiver and future seeks.
                let permit=sem.try_acquire_owned().ok();
                self.spawn_chunk_fetch_task(
                    token.to_string(),
                    client.clone(),
                    url.to_string(),
                    extra_headers.clone(),
                    total_len,
                    first_chunk_idx,
                    tx,
                    permit,
                    Some(Duration::from_secs(3)),
                );
                rx
            }
        };

        // A slow initial chunk must not fan out speculative background work.
        // Once it actually arrived, warm the next chunks concurrently.
        let bytes = wait_inflight(rx).await?;
        self.spawn_lookahead(
            token,
            client,
            url,
            extra_headers,
            total_len,
            first_chunk_idx,
            max_chunk_idx,
        );

        Ok((bytes, false))
    }

    #[allow(clippy::too_many_arguments)]
    async fn get_or_fetch_chunk(
        self: &Arc<Self>,
        token: &str,
        client: &Client,
        url: &str,
        extra_headers: &HashMap<String, String>,
        total_len: u64,
        chunk_idx: u64,
        record_stats: bool,
    ) -> Result<(Bytes, bool), String> {
        let cached_chunk = self
            .chunk_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(token, chunk_idx);
        if let Some(bytes) = cached_chunk {
            if record_stats {
                self.record_hit_or_miss(token, true);
            }
            return Ok((bytes, true));
        }

        let rx = match self.claim_or_join_inflight(token, chunk_idx) {
            ClaimOutcome::Cached(bytes) => {
                if record_stats {
                    self.record_hit_or_miss(token, true);
                }
                return Ok((bytes, true));
            }
            ClaimOutcome::Joined(rx) => {
                if record_stats {
                    self.record_hit_or_miss(token, false);
                }
                rx
            }
            ClaimOutcome::Leader(tx, rx) => {
                if record_stats {
                    self.record_hit_or_miss(token, false);
                }
                self.spawn_chunk_fetch_task(
                    token.to_string(),
                    client.clone(),
                    url.to_string(),
                    extra_headers.clone(),
                    total_len,
                    chunk_idx,
                    tx,
                    None,
                    None,
                );
                rx
            }
        };

        let bytes = wait_inflight(rx).await?;
        Ok((bytes, false))
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_lookahead(
        self: &Arc<Self>,
        token: &str,
        client: &Client,
        url: &str,
        extra_headers: &HashMap<String, String>,
        total_len: u64,
        current_chunk_idx: u64,
        max_chunk_idx: u64,
    ) {
        let lookahead = if is_rate_limited_cloud_cdn(url) {
            CLOUD_CDN_LOOKAHEAD_CHUNKS
        } else {
            // Adaptive Rclone-VFS-style lookahead ramp: start lean for fast TTFF,
            // expand up to 6 chunks (12 MiB) once sequential hits prove sustained playback.
            let seq_hits = self
                .stats
                .lock()
                .ok()
                .and_then(|map| map.get(token).map(|s| s.cache_hits))
                .unwrap_or(0);
            if seq_hits >= 4 {
                MAX_ADAPTIVE_LOOKAHEAD_CHUNKS
            } else {
                LOOKAHEAD_CHUNKS
            }
        };
        let start_idx = current_chunk_idx.saturating_add(1);
        let end_idx = current_chunk_idx
            .saturating_add(lookahead)
            .min(max_chunk_idx);
        if start_idx > end_idx {
            return;
        }
        let missing = self
            .chunk_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .missing_in_range(token, start_idx, end_idx);
        for next_idx in missing {
            if let ClaimOutcome::Leader(tx, _rx) = self.claim_or_join_inflight(token, next_idx) {
                self.spawn_chunk_fetch_task(
                    token.to_string(),
                    client.clone(),
                    url.to_string(),
                    extra_headers.clone(),
                    total_len,
                    next_idx,
                    tx,
                    None,
                    None,
                );
            }
        }
    }

    fn claim_or_join_inflight(&self, token: &str, chunk_idx: u64) -> ClaimOutcome {
        let mut inflight = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        let key = (token.to_string(), chunk_idx);
        if let Some(existing_rx) = inflight.get(&key) {
            return ClaimOutcome::Joined(existing_rx.clone());
        }
        // Double-check cache while holding `inflight` lock to close leader-finish race window.
        let cached_double = self
            .chunk_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(token, chunk_idx);
        if let Some(bytes) = cached_double {
            return ClaimOutcome::Cached(bytes);
        }
        let (tx, rx) = watch::channel(InflightState::Pending);
        inflight.insert(key, rx.clone());
        ClaimOutcome::Leader(tx, rx)
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_chunk_fetch_task(
        self: &Arc<Self>,
        token: String,
        client: Client,
        url: String,
        extra_headers: HashMap<String, String>,
        total_len: u64,
        chunk_idx: u64,
        tx: watch::Sender<InflightState>,
        preacquired_permit: Option<OwnedSemaphorePermit>,
        initial_budget:Option<Duration>,
    ) {
        let inner = self.clone();
        tokio::spawn(async move {
            let started=Instant::now();
            let fetch=async{
                let _permit=match preacquired_permit{
                    Some(p)=>p,
                    None=>inner.session_semaphore(&token,&url).acquire_owned().await.map_err(|_|"semaphore closed".to_owned())?,
                };
                fetch_upstream_chunk(&client,&url,&extra_headers,total_len,chunk_idx).await
            };
            let res=if let Some(budget)=initial_budget{
                tokio::time::timeout(budget,fetch).await.unwrap_or_else(|_|Err("first prefetch chunk budget elapsed".into()))
            }else{fetch.await};
            match res {
                Ok(bytes) => {
                    inner.record_fetch_throughput(&token, bytes.len(), started.elapsed());
                    inner
                        .chunk_cache
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(token.clone(), chunk_idx, bytes.clone());
                    let _ = tx.send(InflightState::Ready(bytes));
                }
                Err(err) => {
                    let _ = tx.send(InflightState::Failed(err));
                }
            }
            inner
                .inflight
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&(token, chunk_idx));
        });
    }
}

enum ClaimOutcome {
    Cached(Bytes),
    Joined(watch::Receiver<InflightState>),
    Leader(watch::Sender<InflightState>, watch::Receiver<InflightState>),
}

async fn wait_inflight(mut rx: watch::Receiver<InflightState>) -> Result<Bytes, String> {
    loop {
        let state = rx.borrow_and_update().clone();
        match state {
            InflightState::Pending => {
                if rx.changed().await.is_err() {
                    return Err("upstream chunk fetch aborted".to_string());
                }
            }
            InflightState::Ready(bytes) => return Ok(bytes),
            InflightState::Failed(err) => return Err(err),
        }
    }
}

async fn fetch_upstream_chunk(
    client: &Client,
    url: &str,
    extra_headers: &HashMap<String, String>,
    total_len: u64,
    chunk_idx: u64,
) -> Result<Bytes, String> {
    let chunk_start = chunk_idx * CHUNK_SIZE;
    let chunk_end = ((chunk_idx + 1) * CHUNK_SIZE - 1).min(total_len - 1);
    let expected_len = (chunk_end - chunk_start + 1) as usize;
    let range_val = format!("bytes={chunk_start}-{chunk_end}");

    let mut last_err = String::new();
    let backoffs_ms = [150u64, 350u64];
    for attempt in 0..=2 {
        let req = apply_extra_headers(client.get(url), extra_headers)
            .header(header::RANGE, &range_val)
            .timeout(Duration::from_secs(25));
        match req.send().await {
            Ok(resp) => {
                let status = resp.status();
                let code = status.as_u16();
                if matches!(code, 429 | 500 | 502 | 503 | 504) {
                    last_err = format!("transient upstream status {code} for {range_val}");
                    if attempt < 2 {
                        tokio::time::sleep(Duration::from_millis(backoffs_ms[attempt])).await;
                        continue;
                    }
                    return Err(last_err);
                }
                let accept_200 = status == reqwest::StatusCode::OK
                    && chunk_idx == 0
                    && total_len <= CHUNK_SIZE;
                if status != reqwest::StatusCode::PARTIAL_CONTENT && !accept_200 {
                    return Err(format!("unexpected upstream status {code} for {range_val}"));
                }
                let required_etag = extra_headers.iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("if-range")).map(|(_, value)| value.as_str());
                if let Some(expected) = required_etag {
                    if status != reqwest::StatusCode::PARTIAL_CONTENT
                        || strong_etag(resp.headers()).as_deref() != Some(expected) {
                        return Err("upstream representation changed or validator missing".into());
                    }
                }
                if status == reqwest::StatusCode::PARTIAL_CONTENT {
                    let expected = format!("bytes {chunk_start}-{chunk_end}/{total_len}");
                    if header_str(resp.headers(), header::CONTENT_RANGE) != Some(expected.as_str()) {
                        return Err("upstream Content-Range does not match requested bytes".into());
                    }
                }
                if header_str(resp.headers(), header::CONTENT_ENCODING).is_some_and(|v| !v.eq_ignore_ascii_case("identity")) {
                    return Err("encoded range response is unsafe to join".into());
                }
                let mut body = Vec::with_capacity(expected_len);
                let mut resp = resp;
                let result = loop {
                    match resp.chunk().await {
                        Ok(Some(chunk)) => {
                            if chunk.len() > expected_len.saturating_sub(body.len()) {
                                break Err("upstream chunk exceeds expected range length".to_string());
                            }
                            body.extend_from_slice(&chunk);
                        }
                        Ok(None) => {
                            if body.len() == expected_len { break Ok(Bytes::from(body)); }
                            break Err(format!("truncated chunk {chunk_idx}: got {} of {} bytes", body.len(), expected_len));
                        }
                        Err(e) => break Err(format!("chunk read error: {e}")),
                    }
                };
                match result {
                    Ok(bytes) => return Ok(bytes),
                    Err(e) => {
                        last_err = e;
                        if attempt < 2 {
                            tokio::time::sleep(Duration::from_millis(backoffs_ms[attempt])).await;
                            continue;
                        }
                        return Err(last_err);
                    }
                }
            }
            Err(e) => {
                last_err = format!("chunk request error: {e}");
                if attempt < 2 {
                    tokio::time::sleep(Duration::from_millis(backoffs_ms[attempt])).await;
                    continue;
                }
            }
        }
    }
    Err(last_err)
}

fn strong_etag(headers: &reqwest::header::HeaderMap) -> Option<String> {
    let all=headers.get_all(header::ETAG);
    let mut values=all.iter();
    let value=values.next()?;
    if values.next().is_some(){return None;}
    let bytes=value.as_bytes();
    // A single quoted opaque tag with no whitespace, controls or extra quotes.
    if bytes.len()<2||bytes.first()!=Some(&b'"')||bytes.last()!=Some(&b'"')
        ||!bytes[1..bytes.len()-1].iter().all(|&c|c==0x21||(0x23..=0x7e).contains(&c)||c>=0x80){return None;}
    value.to_str().ok().map(ToOwned::to_owned)
}

fn is_p2p_torrent_url(url: &str) -> bool {
    url.to_ascii_lowercase().contains("/torrents/")
}

fn is_loopback_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if let Ok(parsed) = reqwest::Url::parse(url) {
        if let Some(host) = parsed.host_str() {
            let h = host.to_ascii_lowercase();
            if h == "127.0.0.1"
                || h == "localhost"
                || h == "[::1]"
                || h == "::1"
                || h.starts_with("127.")
            {
                return true;
            }
        }
    }
    lower.contains("://127.0.0.1")
        || lower.contains("://localhost")
        || lower.contains("://[::1]")
}

fn should_skip_head_probe(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    const PATTERNS: &[&str] = &[
        "quark.cn",
        "uc.cn",
        "baidupcs.com",
        "123pan",
        "123684",
        "123865",
        "123912",
        "aliyundrive",
        "alipan",
        "openlist",
        "alist",
    ];
    PATTERNS.iter().any(|p| lower.contains(p))
}

fn is_rate_limited_cloud_cdn(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    const PATTERNS: &[&str] = &[
        "quark.cn",
        "uc.cn",
        "baidupcs.com",
        "123pan",
        "123684",
        "123865",
        "123912",
        "aliyundrive",
        "alipan",
    ];
    PATTERNS.iter().any(|p| lower.contains(p))
}

fn looks_like_hls_manifest_prefix(bytes: &[u8]) -> bool {
    let trimmed = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let start = trimmed
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(trimmed.len());
    trimmed[start..].starts_with(b"#EXTM3U")
}

fn apply_extra_headers(
    mut req: reqwest::RequestBuilder,
    extra_headers: &HashMap<String, String>,
) -> reqwest::RequestBuilder {
    for (k, v) in extra_headers {
        if !k.eq_ignore_ascii_case("range") {
            req = req.header(k, v);
        }
    }
    req
}

fn header_str(headers: &reqwest::header::HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

fn is_hls_content_type(ct: &str) -> bool {
    let lower = ct.to_ascii_lowercase();
    lower.contains("mpegurl") || lower.contains("m3u8")
}

fn parse_content_range_total(val: &str) -> Option<u64> {
    let (_, total_str) = val.trim().split_once('/')?;
    let total_str = total_str.trim();
    if total_str == "*" {
        return None;
    }
    total_str.parse::<u64>().ok().filter(|&n| n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::State;
    use axum::http::Method;
    use axum::routing::get;
    use axum::Router;
    use futures_util::StreamExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    const MOCK_LARGE_LEN: u64 = 20 * 1024 * 1024; // 20 MiB (> 16 MiB threshold)
    const MOCK_SMALL_LEN: u64 = 4 * 1024 * 1024; // 4 MiB (< 16 MiB threshold)

    fn deterministic_byte(offset: u64) -> u8 {
        ((offset.wrapping_mul(31) ^ (offset >> 8) ^ (offset >> 16)) & 0xff) as u8
    }

    fn deterministic_slice(start: u64, end_incl: u64) -> Vec<u8> {
        let len = (end_incl - start + 1) as usize;
        let mut out = Vec::with_capacity(len);
        for off in start..=end_incl {
            out.push(deterministic_byte(off));
        }
        out
    }

    #[derive(Clone)]
    struct MockState {
        range_get_count: Arc<AtomicUsize>,
        chunk_hits: Arc<Mutex<HashMap<u64, usize>>>,
        delay_ms: u64,
        held_chunk1: Arc<Mutex<Option<Arc<Semaphore>>>>,
    }

    async fn mock_large_range(
        State(st): State<MockState>,
        method: Method,
        headers: HeaderMap,
    ) -> Response {
        if method == Method::HEAD {
            return Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "video/mp4")
                .header(header::ETAG, "\"biro-test-v1\"")
                .header(header::CONTENT_LENGTH, MOCK_LARGE_LEN.to_string())
                .header(header::ACCEPT_RANGES, "bytes")
                .body(Body::empty())
                .unwrap();
        }
        if st.delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(st.delay_ms)).await;
        }
        st.range_get_count.fetch_add(1, Ordering::SeqCst);
        let range_str = headers
            .get(header::RANGE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("bytes=0-0");
        let (s, e) = core_casting::proxy::parse_single_byte_range(range_str, MOCK_LARGE_LEN)
            .expect("valid range");
        {
            let mut map = st.chunk_hits.lock().unwrap();
            *map.entry(s / CHUNK_SIZE).or_insert(0) += 1;
        }
        // Optional deterministic barrier: the GET is observed before bytes are
        // released, so tests can distinguish pending lookahead from RAM hits.
        if s / CHUNK_SIZE == 1 {
            let gate = st.held_chunk1.lock().unwrap().clone();
            if let Some(gate) = gate {
                let _permit = gate.acquire().await.unwrap();
            }
        }
        let body = deterministic_slice(s, e);
        Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_TYPE, "video/mp4")
                .header(header::ETAG, "\"biro-test-v1\"")
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_LENGTH, body.len().to_string())
            .header(
                header::CONTENT_RANGE,
                format!("bytes {s}-{e}/{MOCK_LARGE_LEN}"),
            )
            .body(Body::from(body))
            .unwrap()
    }

    async fn mock_small_range(method: Method, headers: HeaderMap) -> Response {
        if method == Method::HEAD {
            return Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "video/mp4")
                .header(header::ETAG, "\"biro-test-v1\"")
                .header(header::CONTENT_LENGTH, MOCK_SMALL_LEN.to_string())
                .header(header::ACCEPT_RANGES, "bytes")
                .body(Body::empty())
                .unwrap();
        }
        let range_str = headers
            .get(header::RANGE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("bytes=0-0");
        let (s, e) = core_casting::proxy::parse_single_byte_range(range_str, MOCK_SMALL_LEN)
            .expect("valid range");
        let body = deterministic_slice(s, e);
        Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_TYPE, "video/mp4")
                .header(header::ETAG, "\"biro-test-v1\"")
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_LENGTH, body.len().to_string())
            .header(
                header::CONTENT_RANGE,
                format!("bytes {s}-{e}/{MOCK_SMALL_LEN}"),
            )
            .body(Body::from(body))
            .unwrap()
    }

    async fn mock_no_range(method: Method) -> Response {
        let mut b = Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "video/mp4")
                .header(header::ETAG, "\"biro-test-v1\"")
            .header(header::CONTENT_LENGTH, MOCK_LARGE_LEN.to_string())
            .header(header::ACCEPT_RANGES, "none");
        if method == Method::HEAD {
            b.body(Body::empty()).unwrap()
        } else {
            // Return small body on GET so test client doesn't stall if probed
            b = Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "video/mp4")
                .header(header::ETAG, "\"biro-test-v1\"");
            b.body(Body::from(vec![0u8; 64])).unwrap()
        }
    }

    async fn mock_head_rejected_range_ok(method: Method, headers: HeaderMap) -> Response {
        if method == Method::HEAD {
            return StatusCode::METHOD_NOT_ALLOWED.into_response();
        }
        let range_str = headers
            .get(header::RANGE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("bytes=0-0");
        let (s, e) = core_casting::proxy::parse_single_byte_range(range_str, MOCK_LARGE_LEN)
            .expect("valid range");
        let body = deterministic_slice(s, e);
        Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_TYPE, "video/x-matroska")
            .header(header::ETAG, "\"biro-test-head405-v1\"")
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_LENGTH, body.len().to_string())
            .header(
                header::CONTENT_RANGE,
                format!("bytes {s}-{e}/{MOCK_LARGE_LEN}"),
            )
            .body(Body::from(body))
            .unwrap()
    }

    async fn spawn_mock_server(delay_ms: u64) -> (String, MockState) {
        let st = MockState {
            range_get_count: Arc::new(AtomicUsize::new(0)),
            chunk_hits: Arc::new(Mutex::new(HashMap::new())),
            delay_ms,
            held_chunk1: Arc::new(Mutex::new(None)),
        };
        let app = Router::new()
            .route("/large.mp4", get(mock_large_range).head(mock_large_range))
            .route("/small.mp4", get(mock_small_range).head(mock_small_range))
            .route("/no-range.mp4", get(mock_no_range).head(mock_no_range))
            .route(
                "/head-405.mkv",
                get(mock_head_rejected_range_ok).head(mock_head_rejected_range_ok),
            )
            .with_state(st.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), st)
    }

    async fn collect_response_bytes(resp: Response) -> Vec<u8> {
        let mut out = Vec::new();
        let mut data_stream = resp.into_body().into_data_stream();
        while let Some(chunk) = data_stream.next().await {
            out.extend_from_slice(&chunk.expect("body chunk"));
        }
        out
    }

    #[tokio::test]
    async fn cold_start_skips_probe_and_warm_slow_first_chunk_stays_bounded() {
        let (base, st)=spawn_mock_server(500).await;
        let engine=MediaPrefetchEngine::new_allowing_loopback_for_test();
        let client=Client::builder().no_proxy().build().unwrap();
        let url=format!("{base}/large.mp4");
        let mut range=HeaderMap::new();range.insert(header::RANGE,"bytes=0-65535".parse().unwrap());
        let started=Instant::now();
        assert!(engine.serve_warm_range("token",&client,&url,&HashMap::new(),&range,Duration::from_millis(100)).await.is_none());
        assert!(started.elapsed()<Duration::from_millis(200));
        assert_eq!(st.range_get_count.load(Ordering::SeqCst),0);
        // Only actual origin metadata can warm this token; preserve exact ETag.
        let head=client.head(&url).send().await.unwrap();
        engine.observe_direct_response("token",head.status(),head.headers());
        let started=Instant::now();
        assert!(engine.serve_warm_range("token",&client,&url,&HashMap::new(),&range,Duration::from_millis(100)).await.is_none());
        assert!(started.elapsed()<Duration::from_millis(350));
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert_eq!(st.range_get_count.load(Ordering::SeqCst),1,"slow first chunk must not fan out");
        // The late completed, strongly validated chunk may be reused, rather than
        // orphaning an inflight claim or launching duplicate fetches.
        let response=engine.serve_warm_range("token",&client,&url,&HashMap::new(),&range,Duration::from_millis(300)).await.unwrap();
        assert_eq!(response.headers().get("X-Biro-Prefetch").unwrap(),"hit");
        assert_eq!(collect_response_bytes(response).await,deterministic_slice(0,65535));
    }

    #[test]
    fn direct_observation_requires_exact_strong_validator_and_real_range() {
        let engine=MediaPrefetchEngine::new_allowing_loopback_for_test();
        let mut h=HeaderMap::new();
        h.insert(header::ETAG,"\"v1\"".parse().unwrap());
        h.insert(header::CONTENT_TYPE,"video/mp4".parse().unwrap());
        h.insert(header::CONTENT_RANGE,format!("bytes 0-63/{MOCK_LARGE_LEN}").parse().unwrap());
        h.insert(header::CONTENT_LENGTH,"64".parse().unwrap());
        engine.observe_direct_response("good",reqwest::StatusCode::PARTIAL_CONTENT,&h);
        assert!(engine.inner.meta_cache.read().unwrap()["good"].supports_range);
        h.append(header::ETAG,"\"v2\"".parse().unwrap());
        engine.observe_direct_response("good",reqwest::StatusCode::PARTIAL_CONTENT,&h);
        assert!(!engine.inner.meta_cache.read().unwrap()["good"].supports_range);
        h.remove(header::ETAG);h.insert(header::ETAG,"\"bad tag\"".parse().unwrap());
        assert!(strong_etag(&h).is_none());
        h.remove(header::ETAG);h.insert(header::ETAG,"\"v1\"".parse().unwrap());
        h.insert(header::CACHE_CONTROL,"no-store".parse().unwrap());
        engine.observe_direct_response("private",reqwest::StatusCode::PARTIAL_CONTENT,&h);
        assert!(!engine.inner.meta_cache.read().unwrap()["private"].supports_range);
    }

    #[tokio::test]
    async fn parallel_chunk_prefetch_and_cross_chunk_subrange_accuracy() {
        let (base, _st) = spawn_mock_server(0).await;
        let engine = MediaPrefetchEngine::new_allowing_loopback_for_test();
        let client = Client::builder().no_proxy().build().unwrap();
        let url = format!("{base}/large.mp4");

        // Unaligned sub-range spanning chunk 0 tail, full chunk 1, and chunk 2 head.
        let start = CHUNK_SIZE - 52;
        let end = CHUNK_SIZE * 2 + 96;
        let mut req_headers = HeaderMap::new();
        req_headers.insert(
            header::RANGE,
            format!("bytes={start}-{end}").parse().unwrap(),
        );

        let resp = engine
            .serve_range("tok-acc", &client, &url, &HashMap::new(), &req_headers)
            .await
            .expect("prefetch engine should handle 20 MiB range stream");

        assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(resp.headers().get(header::ACCEPT_RANGES).unwrap(), "bytes");
        assert_eq!(
            resp.headers().get(header::CONTENT_RANGE).unwrap(),
            &format!("bytes {start}-{end}/{MOCK_LARGE_LEN}")
        );
        assert_eq!(
            resp.headers().get(header::CONTENT_LENGTH).unwrap(),
            &(end - start + 1).to_string()
        );
        assert_eq!(resp.headers().get("X-Biro-Prefetch").unwrap(), "miss");
        assert_eq!(
            resp.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(),
            "*"
        );

        let body = collect_response_bytes(resp).await;
        assert_eq!(body.len() as u64, end - start + 1);
        let expected = deterministic_slice(start, end);
        assert_eq!(body, expected);

        // Allow background lookahead tasks to populate ring-buffer.
        tokio::time::sleep(Duration::from_millis(180)).await;
        let stats = engine.stats_json("tok-acc").await;
        assert_eq!(stats["active"], true);
        assert_eq!(stats["total_len"], MOCK_LARGE_LEN);
        assert!(
            stats["cached_chunks"].as_u64().unwrap() >= 4,
            "expected lookahead chunks cached, got {stats}"
        );
        assert!(stats["bytes_fetched"].as_u64().unwrap() >= 4 * CHUNK_SIZE);
    }

    #[tokio::test]
    async fn cache_hit_on_repeat_read_and_single_flight_dedup() {
        let (base, st) = spawn_mock_server(40).await;
        let chunk1_gate = Arc::new(Semaphore::new(0));
        *st.held_chunk1.lock().unwrap() = Some(chunk1_gate.clone());
        let engine = MediaPrefetchEngine::new_allowing_loopback_for_test();
        let client = Client::builder().no_proxy().build().unwrap();
        let url = format!("{base}/large.mp4");

        // Fire two concurrent requests for chunk 0 to verify single-flight deduplication.
        let mut h1 = HeaderMap::new();
        h1.insert(header::RANGE, "bytes=0-65535".parse().unwrap());
        let mut h2 = HeaderMap::new();
        h2.insert(header::RANGE, "bytes=1024-32767".parse().unwrap());

        let empty_headers = HashMap::new();
        let (r1, r2) = tokio::join!(
            engine.serve_range("tok-hit", &client, &url, &empty_headers, &h1),
            engine.serve_range("tok-hit", &client, &url, &empty_headers, &h2),
        );
        let b1 = collect_response_bytes(r1.unwrap()).await;
        let b2 = collect_response_bytes(r2.unwrap()).await;
        assert_eq!(b1, deterministic_slice(0, 65535));
        assert_eq!(b2, deterministic_slice(1024, 32767));

        // Chunk 0 must have been fetched from upstream exactly once!
        assert_eq!(
            *st.chunk_hits.lock().unwrap().get(&0).unwrap_or(&0),
            1,
            "single-flight must deduplicate concurrent chunk 0 fetches"
        );

        // Wait for the real speculative GET, not an assumed wall-clock time.
        // Its data is held by the mock barrier and therefore cannot be a hit.
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if *st.chunk_hits.lock().unwrap().get(&1).unwrap_or(&0) > 0 { break; }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.expect("lookahead must request chunk 1 without a demand read");
        assert_eq!(*st.chunk_hits.lock().unwrap().get(&1).unwrap_or(&0), 1);
        let version_key = "tok-hit\n\"biro-test-v1\"";
        assert!(!engine.inner.chunk_cache.lock().unwrap().contains_fresh(version_key, 1));

        // Already completed chunk 0 must be a real hit even while the next
        // speculative request is held back.
        let mut h_repeat = HeaderMap::new();
        h_repeat.insert(header::RANGE, "bytes=4096-16383".parse().unwrap());
        let resp_repeat = engine
            .serve_range("tok-hit", &client, &url, &HashMap::new(), &h_repeat)
            .await
            .unwrap();
        assert_eq!(resp_repeat.headers().get("X-Biro-Prefetch").unwrap(), "hit");
        assert_eq!(
            collect_response_bytes(resp_repeat).await,
            deterministic_slice(4096, 16383)
        );

        let mut h_chunk1 = HeaderMap::new();
        h_chunk1.insert(
            header::RANGE,
            format!("bytes={}-{}", CHUNK_SIZE, CHUNK_SIZE + 8191)
                .parse()
                .unwrap(),
        );
        let misses_before = engine.stats_json("tok-hit").await["cache_misses"].as_u64().unwrap();
        let (joined, ()) = tokio::join!(
            tokio::time::timeout(Duration::from_secs(6), engine.serve_range("tok-hit", &client, &url, &empty_headers, &h_chunk1)),
            async {
                // The demand request must first observe the pending flight as
                // a miss, without starting another upstream GET. After that
                // observation the fixture releases the speculative bytes.
                tokio::time::timeout(Duration::from_secs(3), async {
                    loop {
                        if engine.stats_json("tok-hit").await["cache_misses"].as_u64().unwrap() > misses_before { break; }
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                }).await.expect("pending lookahead read must join as a miss");
                chunk1_gate.add_permits(1);
            },
        );
        let pending = joined.expect("joined flight timed out").expect("joined flight must serve bytes");
        assert_eq!(pending.headers().get("X-Biro-Prefetch").unwrap(), "miss");
        assert_eq!(collect_response_bytes(pending).await, deterministic_slice(CHUNK_SIZE, CHUNK_SIZE + 8191));
        assert!(engine.inner.chunk_cache.lock().unwrap().contains_fresh(version_key, 1), "completed validated flight must be RAM-cached");
        let gets_before = st.range_get_count.load(Ordering::SeqCst);

        // Now chunk 1 is genuinely cached. The same bytes must use the hit
        // path and never re-fetch or confuse an in-flight join with a hit.
        let resp_c1 = engine.serve_range("tok-hit", &client, &url, &empty_headers, &h_chunk1).await.unwrap();
        assert_eq!(resp_c1.headers().get("X-Biro-Prefetch").unwrap(), "hit");
        assert_eq!(collect_response_bytes(resp_c1).await, deterministic_slice(CHUNK_SIZE, CHUNK_SIZE + 8191));

        // Chunk 0 & chunk 1 should still have only 1 upstream fetch each.
        let map = st.chunk_hits.lock().unwrap();
        assert_eq!(*map.get(&0).unwrap_or(&0), 1);
        assert_eq!(*map.get(&1).unwrap_or(&0), 1);
        drop(map);
        assert!(gets_before >= 2);

        let stats = engine.stats_json("tok-hit").await;
        assert!(stats["cache_hits"].as_u64().unwrap() >= 2);
    }

    #[tokio::test]
    async fn graceful_none_fallback_for_small_or_non_range_and_head_405_recovery() {
        let (base, _st) = spawn_mock_server(0).await;
        let engine = MediaPrefetchEngine::new_allowing_loopback_for_test();
        let client = Client::builder().no_proxy().build().unwrap();
        let mut req_headers = HeaderMap::new();
        req_headers.insert(header::RANGE, "bytes=0-1023".parse().unwrap());

        // 1. Small file (< 16 MiB) -> None fallback.
        let small = engine
            .serve_range(
                "tok-small",
                &client,
                &format!("{base}/small.mp4"),
                &HashMap::new(),
                &req_headers,
            )
            .await;
        assert!(small.is_none());

        // 2. Non-range upstream -> None fallback.
        let no_range = engine
            .serve_range(
                "tok-norange",
                &client,
                &format!("{base}/no-range.mp4"),
                &HashMap::new(),
                &req_headers,
            )
            .await;
        assert!(no_range.is_none());

        // 3. Upstream rejects HEAD with 405, but supports Range: bytes=0-0 -> recovers cleanly!
        let recovered = engine
            .serve_range(
                "tok-head405",
                &client,
                &format!("{base}/head-405.mkv"),
                &HashMap::new(),
                &req_headers,
            )
            .await
            .expect("should recover via Range: bytes=0-0 probe");
        assert_eq!(recovered.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            recovered.headers().get(header::CONTENT_TYPE).unwrap(),
            "video/x-matroska"
        );
        assert_eq!(
            collect_response_bytes(recovered).await,
            deterministic_slice(0, 1023)
        );
    }

    #[tokio::test]
    async fn loopback_and_p2p_torrent_urls_bypass_prefetch() {
        let (base, _st) = spawn_mock_server(0).await;
        let engine = MediaPrefetchEngine::new();
        let client = Client::builder().no_proxy().build().unwrap();
        let mut req_headers = HeaderMap::new();
        req_headers.insert(header::RANGE, "bytes=0-1023".parse().unwrap());

        for url in [
            format!("{base}/large.mp4"),
            "http://localhost:3030/stream.mp4".to_string(),
            "http://[::1]:3030/stream.mp4".to_string(),
            "http://media.example.com/torrents/1/stream/0".to_string(),
        ] {
            assert!(
                engine
                    .serve_range("tok-bypass", &client, &url, &HashMap::new(), &req_headers)
                    .await
                    .is_none(),
                "expected loopback/P2P URL {url} to bypass prefetch"
            );
        }

        // Verify cloud CDN detection & concurrency cap helpers.
        assert!(should_skip_head_probe("https://dl.quark.cn/file.mp4"));
        assert!(should_skip_head_probe("https://cdn.openlist.example/d/a.mp4"));
        assert!(is_rate_limited_cloud_cdn("https://vip.123684.com/dl/a.mp4"));
        assert!(!is_rate_limited_cloud_cdn("https://cdn.example.com/a.mp4"));
        let cloud_sem = engine
            .inner
            .session_semaphore("tok-cloud", "https://d.baidupcs.com/file.mp4");
        assert_eq!(cloud_sem.available_permits(), CLOUD_CDN_MAX_CONCURRENT_FETCHES);
        let std_sem = engine
            .inner
            .session_semaphore("tok-std", "https://cdn.example.com/file.mp4");
        assert_eq!(std_sem.available_permits(), MAX_CONCURRENT_FETCHES);
    }

    #[tokio::test]
    async fn retry_on_transient_429_and_accept_200_for_single_chunk_and_hls_prefix() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_flaky = attempts.clone();
        let app = Router::new()
            .route(
                "/flaky.mp4",
                get(move || {
                    let c = attempts_flaky.clone();
                    async move {
                        let n = c.fetch_add(1, Ordering::SeqCst);
                        if n < 2 {
                            return StatusCode::TOO_MANY_REQUESTS.into_response();
                        }
                        let data = deterministic_slice(0, 1023);
                        Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_LENGTH, data.len().to_string())
                            .body(Body::from(data))
                            .unwrap()
                    }
                }),
            )
            .route(
                "/fake-hls",
                get(|| async {
                    Response::builder()
                        .status(StatusCode::PARTIAL_CONTENT)
                        .header(header::CONTENT_TYPE, "application/octet-stream")
                        .header(header::CONTENT_RANGE, format!("bytes 0-19/{MOCK_LARGE_LEN}"))
                        .body(Body::from("#EXTM3U\n#EXT-X-VERS"))
                        .unwrap()
                }),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = Client::builder().no_proxy().build().unwrap();
        let bytes = fetch_upstream_chunk(
            &client,
            &format!("http://{addr}/flaky.mp4"),
            &HashMap::new(),
            1024,
            0,
        )
        .await
        .expect("should succeed on 3rd attempt with 200 OK for single-chunk file");
        assert_eq!(bytes.as_ref(), deterministic_slice(0, 1023).as_slice());
        assert_eq!(attempts.load(Ordering::SeqCst), 3);

        let engine = MediaPrefetchEngine::new_allowing_loopback_for_test();
        let mut req_headers = HeaderMap::new();
        req_headers.insert(header::RANGE, "bytes=0-1023".parse().unwrap());
        let hls = engine
            .serve_range(
                "tok-hls",
                &client,
                &format!("http://{addr}/fake-hls"),
                &HashMap::new(),
                &req_headers,
            )
            .await;
        assert!(hls.is_none(), "HLS #EXTM3U body should bypass prefetch");
    }

    #[tokio::test]
    async fn strict_range_validation_rejects_wrong_extent_version_and_oversize() {
        let app = Router::new()
            .route("/wrong-range", get(|| async {
                Response::builder().status(StatusCode::PARTIAL_CONTENT)
                    .header(header::ETAG, "\"v1\"")
                    .header(header::CONTENT_RANGE, "bytes 1-1024/1024")
                    .body(Body::from(vec![0; 1024])).unwrap()
            }))
            .route("/wrong-version", get(|| async {
                Response::builder().status(StatusCode::PARTIAL_CONTENT)
                    .header(header::ETAG, "\"v2\"")
                    .header(header::CONTENT_RANGE, "bytes 0-1023/1024")
                    .body(Body::from(vec![0; 1024])).unwrap()
            }))
            .route("/oversize", get(|| async {
                Response::builder().status(StatusCode::PARTIAL_CONTENT)
                    .header(header::ETAG, "\"v1\"")
                    .header(header::CONTENT_RANGE, "bytes 0-1023/1024")
                    .body(Body::from(vec![0; 1025])).unwrap()
            }))
            .route("/weak", get(|| async {
                Response::builder().status(StatusCode::PARTIAL_CONTENT)
                    .header(header::ETAG, "W/\"v1\"")
                    .header(header::CONTENT_RANGE, format!("bytes 0-0/{MOCK_LARGE_LEN}"))
                    .body(Body::from(vec![0])).unwrap()
            }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { let _ = axum::serve(listener, app).await; });
        let client = Client::builder().no_proxy().build().unwrap();
        let extra = HashMap::from([("If-Range".to_string(), "\"v1\"".to_string())]);
        for suffix in ["wrong-range", "wrong-version", "oversize"] {
            let url = format!("http://{addr}/{suffix}");
            assert!(fetch_upstream_chunk(&client, &url, &extra, 1024, 0).await.is_err(), "{suffix}");
        }
        let engine = MediaPrefetchEngine::new_allowing_loopback_for_test();
        assert!(engine.serve_range("weak", &client, &format!("http://{addr}/weak"), &HashMap::new(), &HeaderMap::new()).await.is_none());
    }

}
