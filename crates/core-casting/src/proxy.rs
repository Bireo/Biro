//! Built-in zero-disk local HTTP streaming proxy for DLNA / LAN casting.
//! Supports:
//! - Cryptographic per-session tokens (prevents open-proxy SSRF & path traversal)
//! - Full HTTP 206 Partial Content Range seeking on local / SMB files and upstream HTTP/WebDAV
//! - Transparent injection of custom anti-hotlink Referer / User-Agent / Authorization headers
//! - Sidecar subtitle serving for smart TVs

use crate::CastError;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use core_domain::{StreamCandidate, SubtitleTrack};
use core_player::hls_cleaner::preserve_hls_manifest;
use futures_util::{stream, StreamExt};
use reqwest::Client;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use url::{Host, Url};

const MAX_PROXY_SESSIONS: usize = 64;
const MAX_ALLOWED_HLS_URLS: usize = 8192;
const MAX_CAST_MANIFEST_BYTES: usize = 4 * 1024 * 1024;
const MAX_CAST_SUBTITLE_BYTES: usize = 6 * 1024 * 1024;
const PROXY_SESSION_TTL: Duration = Duration::from_secs(2 * 3600);
const PREFERRED_CAST_PORT_START: u16 = 18890;
const PREFERRED_CAST_PORT_END: u16 = 18899;

fn cast_clock_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

#[derive(Clone)]
struct ProxySession {
    candidate: StreamCandidate,
    advertise_host: String,
    allowed_hls_urls: Arc<RwLock<HashSet<String>>>,
    last_accessed_ms: Arc<AtomicU64>,
}

impl ProxySession {
    fn new(candidate: StreamCandidate, advertise_host: String) -> Self {
        let mut allowed = HashSet::new();
        if let Ok(parsed) = Url::parse(&candidate.url) {
            if matches!(parsed.scheme(), "http" | "https") {
                allowed.insert(parsed.to_string());
            }
        }
        Self {
            candidate,
            advertise_host,
            allowed_hls_urls: Arc::new(RwLock::new(allowed)),
            last_accessed_ms: Arc::new(AtomicU64::new(cast_clock_ms())),
        }
    }

    fn touch(&self, now_ms: u64) {
        self.last_accessed_ms.store(now_ms, Ordering::Relaxed);
    }

    fn last_accessed_ms(&self) -> u64 {
        self.last_accessed_ms.load(Ordering::Relaxed)
    }

    fn admit_hls_url(&self, abs: &Url) -> bool {
        if !is_allowed_cast_child_url(&self.candidate.url, abs) {
            return false;
        }
        let Ok(mut set) = self.allowed_hls_urls.write() else {
            return false;
        };
        if set.len() >= MAX_ALLOWED_HLS_URLS && !set.contains(abs.as_str()) {
            return false;
        }
        set.insert(abs.to_string());
        true
    }

    fn is_hls_url_allowed(&self, raw: &str) -> bool {
        let Ok(parsed) = Url::parse(raw) else {
            return false;
        };
        self.allowed_hls_urls
            .read()
            .ok()
            .is_some_and(|set| set.contains(parsed.as_str()))
    }
}

fn same_http_origin(a: &str, b: &str) -> bool {
    match (Url::parse(a), Url::parse(b)) {
        (Ok(x), Ok(y)) => matches!(x.scheme(), "http" | "https") && x.origin() == y.origin(),
        _ => false,
    }
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            !(a == 0
                || a == 10
                || a == 127
                || a >= 224
                || (a == 100 && (64..=127).contains(&b))
                || (a == 169 && b == 254)
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && b == 168)
                || (a == 192 && b == 0 && (c == 0 || c == 2))
                || (a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100)))
                || (a == 203 && b == 0 && c == 113))
        }
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return is_public_ip(v4.into());
            }
            let s = v.segments();
            (s[0] & 0xe000) == 0x2000 && !(s[0] == 0x2001 && s[1] == 0x0db8)
        }
    }
}

fn is_forbidden_special_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a, b, _, _] = v.octets();
            v.is_unspecified()
                || v.is_multicast()
                || v.is_broadcast()
                || v.is_link_local()
                || (a == 198 && (18..=19).contains(&b))
                || v.octets() == [100, 100, 100, 200]
        }
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                is_forbidden_special_ip(v4.into())
            } else {
                v.is_unspecified() || v.is_multicast() || v.is_unicast_link_local()
            }
        }
    }
}

/// Validates that an HLS child URL or redirect target cannot pivot a cast session
/// into loopback, link-local/cloud metadata, or unowned LAN hosts.
fn is_allowed_cast_child_url(root_url: &str, url: &Url) -> bool {
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    let same_origin = same_http_origin(root_url, url.as_str());
    match url.host() {
        Some(Host::Ipv4(v)) => {
            let ip: IpAddr = v.into();
            if is_forbidden_special_ip(ip) {
                return false;
            }
            same_origin || is_public_ip(ip)
        }
        Some(Host::Ipv6(v)) => {
            let ip: IpAddr = v.into();
            if is_forbidden_special_ip(ip) {
                return false;
            }
            same_origin || is_public_ip(ip)
        }
        Some(Host::Domain(h)) => {
            let low = h.trim_end_matches('.').to_ascii_lowercase();
            if low == "metadata.google.internal" || low == "metadata" {
                return false;
            }
            if same_origin {
                return true;
            }
            low.contains('.')
                && low != "localhost"
                && !low.ends_with(".localhost")
                && !low.ends_with(".local")
                && !low.ends_with(".internal")
                && !low.ends_with(".lan")
        }
        None => false,
    }
}

fn safe_cast_content_type(raw: &str, fallback_url: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.starts_with("video/")
        || lower.starts_with("audio/")
        || lower.starts_with("application/vnd.apple.mpegurl")
        || lower.starts_with("application/x-mpegurl")
        || lower.starts_with("application/octet-stream")
    {
        raw.trim().to_string()
    } else if lower.is_empty() {
        guess_mime(fallback_url).to_string()
    } else {
        "application/octet-stream".to_string()
    }
}

async fn read_bounded_bytes(mut resp: reqwest::Response, limit: usize) -> Option<Vec<u8>> {
    if resp.content_length().is_some_and(|l| l > limit as u64) {
        return None;
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await.ok()? {
        if out.len().saturating_add(chunk.len()) > limit {
            return None;
        }
        out.extend_from_slice(&chunk);
    }
    Some(out)
}

async fn send_cast_http_with_safe_redirects(
    client: &Client,
    method: Method,
    root_url: &str,
    initial_url: &str,
    candidate_headers: &std::collections::BTreeMap<String, String>,
    range_hdr: Option<&str>,
) -> Result<reqwest::Response, StatusCode> {
    let Ok(mut current) = Url::parse(initial_url) else {
        return Err(StatusCode::BAD_REQUEST);
    };
    if !is_allowed_cast_child_url(root_url, &current) {
        return Err(StatusCode::FORBIDDEN);
    }
    for _ in 0..=6 {
        let mut req = client.request(method.clone(), current.clone());
        // Never leak registered upstream credentials (Cookie/Authorization/Referer) cross-origin.
        if same_http_origin(root_url, current.as_str()) {
            for (k, v) in candidate_headers {
                req = req.header(k, v);
            }
        }
        if let Some(range) = range_hdr {
            req = req.header(header::RANGE, range);
        }
        let resp = req.send().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
        if !resp.status().is_redirection() {
            return Ok(resp);
        }
        let Some(loc) = resp
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
        else {
            return Ok(resp);
        };
        let Ok(next) = current.join(loc) else {
            return Err(StatusCode::BAD_GATEWAY);
        };
        if !is_allowed_cast_child_url(root_url, &next) {
            return Err(StatusCode::FORBIDDEN);
        }
        current = next;
    }
    Err(StatusCode::BAD_GATEWAY)
}

#[derive(Clone)]
struct ProxyState {
    sessions: Arc<RwLock<HashMap<String, ProxySession>>>,
    client: Client,
    port: u16,
}

fn strip_token_ext(raw: &str) -> &str {
    let lower = raw.to_ascii_lowercase();
    for ext in [".m3u8", ".mp4", ".m4v", ".mkv", ".ts", ".webm", ".mov", ".avi"] {
        if lower.ends_with(ext) && raw.len() > ext.len() {
            return &raw[..raw.len() - ext.len()];
        }
    }
    raw
}

fn infer_stream_ext(path_or_url: &str) -> &'static str {
    let clean = path_or_url.split('?').next().unwrap_or(path_or_url).to_ascii_lowercase();
    if clean.ends_with(".m3u8") {
        ".m3u8"
    } else if clean.ends_with(".mkv") {
        ".mkv"
    } else if clean.ends_with(".webm") {
        ".webm"
    } else if clean.ends_with(".ts") {
        ".ts"
    } else if clean.ends_with(".mov") {
        ".mov"
    } else {
        ".mp4"
    }
}

fn prune_sessions(map: &mut HashMap<String, ProxySession>) {
    let now_ms = cast_clock_ms();
    let ttl_ms = PROXY_SESSION_TTL.as_millis() as u64;
    map.retain(|_, s| now_ms.saturating_sub(s.last_accessed_ms()) < ttl_ms);
    while map.len() >= MAX_PROXY_SESSIONS {
        let oldest = map
            .iter()
            .min_by_key(|(_, s)| s.last_accessed_ms())
            .map(|(k, _)| k.clone());
        match oldest {
            Some(key) => {
                map.remove(&key);
            }
            None => break,
        }
    }
}

async fn bind_cast_listener(bind_addr: SocketAddr) -> Result<TcpListener, CastError> {
    if bind_addr.ip() == IpAddr::V4(Ipv4Addr::UNSPECIFIED) && bind_addr.port() == 0 {
        for port in PREFERRED_CAST_PORT_START..=PREFERRED_CAST_PORT_END {
            let candidate = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port);
            if let Ok(listener) = TcpListener::bind(candidate).await {
                return Ok(listener);
            }
        }
    }
    Ok(TcpListener::bind(bind_addr).await?)
}

/// Detect HLS segments disguised with a fake JPEG/PNG/GIF/BMP/WebP image header
/// prepended immediately before real 188-byte MPEG-TS packets (triple 0x47 sync).
pub fn strip_fake_image_ts_prefix(buf: &[u8]) -> Option<usize> {
    if buf.len() < 378 {
        return None;
    }
    let has_fake_image_magic = buf.starts_with(&[0xff, 0xd8, 0xff])
        || buf.starts_with(b"\x89PNG\r\n\x1a\n")
        || buf.starts_with(b"GIF8")
        || buf.starts_with(b"BM")
        || (buf.len() >= 12 && buf.starts_with(b"RIFF") && &buf[8..12] == b"WEBP");
    if !has_fake_image_magic {
        return None;
    }
    let limit = buf.len().saturating_sub(377).min(4096);
    for i in 1..=limit {
        if buf[i] == 0x47 && buf[i + 188] == 0x47 && buf[i + 376] == 0x47 {
            return Some(i);
        }
    }
    None
}

/// Running local HTTP streaming proxy server bound on LAN/loopback.
pub struct LocalCastProxy {
    addr: SocketAddr,
    state: ProxyState,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl LocalCastProxy {
    /// Starts the local proxy server on `bind_addr` (e.g. `0.0.0.0:0` for LAN DLNA or `127.0.0.1:0` for tests).
    pub async fn start(bind_addr: SocketAddr) -> Result<Self, CastError> {
        let listener = bind_cast_listener(bind_addr).await?;
        let addr = listener.local_addr()?;
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .build()?;

        let state = ProxyState {
            sessions: Arc::new(RwLock::new(HashMap::new())),
            client,
            port: addr.port(),
        };

        let app = Router::new()
            .route("/stream/{token}", get(handle_stream).head(handle_head))
            .route("/hls/{token}", get(handle_hls).head(handle_hls_head))
            .route("/sub/{token}/{idx}", get(handle_subtitle))
            .with_state(state.clone());

        let (tx, rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = rx.await;
                })
                .await;
        });

        Ok(Self {
            addr,
            state,
            shutdown_tx: Some(tx),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Registers a stream candidate under a fresh 256-bit random token and returns the proxy URL.
    pub fn register_session(&self, advertise_host: &str, candidate: StreamCandidate) -> (String, String) {
        let ext = infer_stream_ext(&candidate.url);
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        if let Ok(mut map) = self.state.sessions.write() {
            prune_sessions(&mut map);
            map.insert(
                token.clone(),
                ProxySession::new(candidate, advertise_host.to_string()),
            );
        }
        let url = format!(
            "http://{advertise_host}:{}/stream/{token}{ext}",
            self.addr.port()
        );
        (token, url)
    }

    /// Registers an HLS stream candidate under a fresh token routed through the lossless cast HLS proxy.
    pub fn register_hls_session(
        &self,
        advertise_host: &str,
        candidate: StreamCandidate,
        raw_bypass: bool,
    ) -> (String, String) {
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        if let Ok(mut map) = self.state.sessions.write() {
            prune_sessions(&mut map);
            map.insert(
                token.clone(),
                ProxySession::new(candidate, advertise_host.to_string()),
            );
        }
        let suffix = if raw_bypass { "?raw=1" } else { "" };
        let url = format!(
            "http://{advertise_host}:{}/hls/{token}.m3u8{suffix}",
            self.addr.port()
        );
        (token, url)
    }

    pub fn subtitle_url(&self, advertise_host: &str, token: &str, sub_idx: usize) -> String {
        format!(
            "http://{advertise_host}:{}/sub/{token}/{sub_idx}",
            self.addr.port()
        )
    }

    pub fn revoke_session(&self, token: &str) {
        if let Ok(mut map) = self.state.sessions.write() {
            map.remove(token);
        }
    }
}

impl Drop for LocalCastProxy {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

fn lookup_session(state: &ProxyState, raw_token: &str) -> Option<(String, ProxySession)> {
    let clean = strip_token_ext(raw_token);
    let now_ms = cast_clock_ms();
    let ttl_ms = PROXY_SESSION_TTL.as_millis() as u64;
    let expired = {
        let map = state.sessions.read().ok()?;
        let entry = map.get(clean)?;
        if now_ms.saturating_sub(entry.last_accessed_ms()) < ttl_ms {
            entry.touch(now_ms);
            return Some((clean.to_string(), entry.clone()));
        }
        true
    };
    if expired {
        if let Ok(mut map) = state.sessions.write() {
            if map
                .get(clean)
                .is_some_and(|e| cast_clock_ms().saturating_sub(e.last_accessed_ms()) >= ttl_ms)
            {
                map.remove(clean);
            }
        }
    }
    None
}

fn is_http_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

fn resolve_cast_origin_base(state: &ProxyState, session: &ProxySession, req_headers: &HeaderMap) -> String {
    if let Some(host_hdr) = req_headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
        let host_trimmed = host_hdr.trim();
        let expected = format!("{}:{}", session.advertise_host, state.port);
        if host_trimmed.eq_ignore_ascii_case(&expected) {
            return format!("http://{expected}");
        }
        if let Some((h, p)) = host_trimmed.rsplit_once(':') {
            if p.parse::<u16>().ok() == Some(state.port) {
                if let Ok(ip) = h.parse::<Ipv4Addr>() {
                    if crate::is_rfc1918_lan_v4(ip) || (ip.is_loopback() && session.advertise_host == "127.0.0.1") {
                        return format!("http://{ip}:{}", state.port);
                    }
                }
            }
        }
    }
    format!("http://{}:{}", session.advertise_host, state.port)
}

async fn handle_head(State(state): State<ProxyState>, Path(token): Path<String>) -> Response {
    let Some((_, session)) = lookup_session(&state, &token) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if is_http_url(&session.candidate.url) {
        match send_cast_http_with_safe_redirects(
            &state.client,
            Method::HEAD,
            &session.candidate.url,
            &session.candidate.url,
            &session.candidate.headers,
            None,
        )
        .await
        {
            Ok(resp) => {
                let mut builder = Response::builder()
                    .status(StatusCode::OK)
                    .header(header::ACCEPT_RANGES, "bytes")
                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                    .header("X-Content-Type-Options", "nosniff")
                    .header("transferMode.dlna.org", "Streaming");
                let ct_raw = resp
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                builder = builder.header(
                    header::CONTENT_TYPE,
                    safe_cast_content_type(ct_raw, &session.candidate.url),
                );
                if let Some(cl) = resp.headers().get(header::CONTENT_LENGTH) {
                    builder = builder.header(header::CONTENT_LENGTH, cl);
                }
                builder.body(Body::empty()).unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
            }
            Err(status) => status.into_response(),
        }
    } else {
        let path = PathBuf::from(&session.candidate.url);
        match tokio::fs::metadata(&path).await {
            Ok(meta) => Response::builder()
                .status(StatusCode::OK)
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .header("transferMode.dlna.org", "Streaming")
                .header(header::CONTENT_TYPE, guess_mime(&session.candidate.url))
                .header(header::CONTENT_LENGTH, meta.len().to_string())
                .body(Body::empty())
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
            Err(_) => StatusCode::NOT_FOUND.into_response(),
        }
    }
}

async fn handle_stream(
    State(state): State<ProxyState>,
    Path(token): Path<String>,
    req_headers: HeaderMap,
) -> Response {
    let Some((_, session)) = lookup_session(&state, &token) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    if is_http_url(&session.candidate.url) {
        stream_upstream_http(
            &state.client,
            &session.candidate.url,
            &session.candidate.url,
            &session.candidate.headers,
            &req_headers,
            false,
        )
        .await
    } else {
        stream_local_or_smb_file(&session.candidate.url, &req_headers).await
    }
}

#[derive(Deserialize)]
struct HlsQuery {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    raw: Option<u8>,
}

async fn handle_hls_head(
    State(state): State<ProxyState>,
    Path(token): Path<String>,
    Query(q): Query<HlsQuery>,
) -> Response {
    let Some((_, session)) = lookup_session(&state, &token) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let target_url = match q.url.as_deref() {
        Some(u) => {
            if !session.is_hls_url_allowed(u) {
                return StatusCode::FORBIDDEN.into_response();
            }
            u
        }
        None => session.candidate.url.as_str(),
    };
    if !is_http_url(target_url) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let ct = if q.url.is_none() || target_url.to_ascii_lowercase().contains(".m3u8") {
        "application/vnd.apple.mpegurl"
    } else {
        guess_mime(target_url)
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, ct)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header("X-Content-Type-Options", "nosniff")
        .header("transferMode.dlna.org", "Streaming")
        .body(Body::empty())
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn handle_hls(
    State(state): State<ProxyState>,
    Path(token): Path<String>,
    Query(q): Query<HlsQuery>,
    req_headers: HeaderMap,
) -> Response {
    let Some((clean_token, session)) = lookup_session(&state, &token) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let target_url = match q.url.as_deref() {
        Some(u) => {
            if !session.is_hls_url_allowed(u) {
                return StatusCode::FORBIDDEN.into_response();
            }
            u
        }
        None => session.candidate.url.as_str(),
    };
    if !is_http_url(target_url) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let raw_bypass = q.raw == Some(1);
    let is_manifest_request =
        q.url.is_none() || target_url.to_ascii_lowercase().contains(".m3u8");

    if !is_manifest_request {
        return stream_upstream_http(
            &state.client,
            &session.candidate.url,
            target_url,
            &session.candidate.headers,
            &req_headers,
            true,
        )
        .await;
    }

    let resp = match send_cast_http_with_safe_redirects(
        &state.client,
        Method::GET,
        &session.candidate.url,
        target_url,
        &session.candidate.headers,
        None,
    )
    .await
    {
        Ok(r) if r.status().is_success() => r,
        Ok(_) => return StatusCode::BAD_GATEWAY.into_response(),
        Err(status) => return status.into_response(),
    };
    let final_url = resp.url().clone();
    let Some(bytes) = read_bounded_bytes(resp, MAX_CAST_MANIFEST_BYTES).await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    if !text.trim_start_matches('\u{feff}').trim_start().starts_with("#EXTM3U") {
        return StatusCode::BAD_GATEWAY.into_response();
    }

    // Remote renderer must use the original content timeline. No independent
    // filtering or edit authorization is inferred from a cast token.
    let rep = preserve_hls_manifest(&text);
    let (cleaned, stats) = (rep.cleaned_playlist, rep.stats);

    let origin_base = resolve_cast_origin_base(&state, &session, &req_headers);
    let rewritten = rewrite_cast_m3u8(
        &session,
        &origin_base,
        &clean_token,
        &final_url,
        &cleaned,
        raw_bypass,
    );
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header("X-Content-Type-Options", "nosniff")
        .header(header::CACHE_CONTROL, "no-cache")
        .header("transferMode.dlna.org", "Streaming")
        .header("X-Cinema-Ads-Removed", stats.removed_segments.to_string())
        .header(
            "X-Cinema-Ads-Skipped-Sec",
            format!("{:.1}", stats.skipped_duration_sec),
        )
        .header(
            "X-Cinema-Ads-Circuit-Broken",
            if stats.circuit_broken { "1" } else { "0" },
        )
        .body(Body::from(rewritten))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn rewrite_cast_m3u8(
    session: &ProxySession,
    origin_base: &str,
    token: &str,
    base: &Url,
    playlist: &str,
    raw_bypass: bool,
) -> String {
    let raw_suffix = if raw_bypass { "&raw=1" } else { "" };
    let origin = origin_base.trim_end_matches('/');
    let mut out = String::with_capacity(playlist.len() + 512);
    for line in playlist.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            out.push('\n');
            continue;
        }
        if trimmed.starts_with('#') {
            if let Some(pos) = trimmed.find("URI=\"") {
                let start = pos + 5;
                if let Some(end_rel) = trimmed[start..].find('"') {
                    let raw_uri = &trimmed[start..start + end_rel];
                    let proxied = base
                        .join(raw_uri)
                        .ok()
                        .filter(|abs| session.admit_hls_url(abs))
                        .map(|abs| {
                            let enc: String =
                                url::form_urlencoded::byte_serialize(abs.as_str().as_bytes())
                                    .collect();
                            let child_suffix =
                                if abs.as_str().to_ascii_lowercase().contains(".m3u8") {
                                    raw_suffix
                                } else {
                                    ""
                                };
                            format!("{origin}/hls/{token}?url={enc}{child_suffix}")
                        })
                        .unwrap_or_else(|| format!("{origin}/hls/{token}?url=blocked"));
                    out.push_str(&trimmed[..start]);
                    out.push_str(&proxied);
                    out.push_str(&trimmed[start + end_rel..]);
                    out.push('\n');
                    continue;
                }
            }
            out.push_str(line);
            out.push('\n');
        } else if let Some(abs) = base.join(trimmed).ok().filter(|u| session.admit_hls_url(u)) {
            let enc: String =
                url::form_urlencoded::byte_serialize(abs.as_str().as_bytes()).collect();
            let child_suffix = if abs.as_str().to_ascii_lowercase().contains(".m3u8") {
                raw_suffix
            } else {
                ""
            };
            out.push_str(&format!("{origin}/hls/{token}?url={enc}{child_suffix}\n"));
        } else {
            out.push_str(&format!("{origin}/hls/{token}?url=blocked\n"));
        }
    }
    out
}

async fn handle_subtitle(
    State(state): State<ProxyState>,
    Path((token, idx)): Path<(String, usize)>,
) -> Response {
    let Some((_, session)) = lookup_session(&state, &token) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(sub): Option<&SubtitleTrack> = session.candidate.subtitles.get(idx) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    if is_http_url(&sub.url) {
        match send_cast_http_with_safe_redirects(
            &state.client,
            Method::GET,
            &session.candidate.url,
            &sub.url,
            &session.candidate.headers,
            None,
        )
        .await
        {
            Ok(resp) if resp.status().is_success() => {
                match read_bounded_bytes(resp, MAX_CAST_SUBTITLE_BYTES).await {
                    Some(bytes) => Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
                        .header("X-Content-Type-Options", "nosniff")
                        .body(Body::from(bytes))
                        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
                    None => StatusCode::BAD_GATEWAY.into_response(),
                }
            }
            Ok(_) => StatusCode::BAD_GATEWAY.into_response(),
            Err(status) => status.into_response(),
        }
    } else {
        match tokio::fs::read(&sub.url).await {
            Ok(bytes) => Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
                .header("X-Content-Type-Options", "nosniff")
                .body(Body::from(bytes))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
            Err(_) => StatusCode::NOT_FOUND.into_response(),
        }
    }
}

async fn stream_upstream_http(
    client: &Client,
    root_url: &str,
    target_url: &str,
    candidate_headers: &std::collections::BTreeMap<String, String>,
    req_headers: &HeaderMap,
    strip_disguised_ts: bool,
) -> Response {
    let range_str = req_headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok());
    let has_range = range_str.is_some();

    let resp = match send_cast_http_with_safe_redirects(
        client,
        Method::GET,
        root_url,
        target_url,
        candidate_headers,
        range_str,
    )
    .await
    {
        Ok(r) => r,
        Err(status) => return status.into_response(),
    };

    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::OK);
    let upstream_headers = resp.headers().clone();

    if strip_disguised_ts && !has_range && status.is_success() {
        let mut upstream = resp.bytes_stream();
        let mut peek: Vec<u8> = Vec::with_capacity(4096);
        while peek.len() < 4096 {
            match upstream.next().await {
                Some(Ok(chunk)) => peek.extend_from_slice(&chunk),
                Some(Err(_)) => return StatusCode::BAD_GATEWAY.into_response(),
                None => break,
            }
        }
        let strip_off = strip_fake_image_ts_prefix(&peek).unwrap_or(0);
        let first_slice = if strip_off > 0 && strip_off < peek.len() {
            peek[strip_off..].to_vec()
        } else {
            peek
        };
        let mut builder = Response::builder()
            .status(status)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .header(header::ACCEPT_RANGES, "bytes")
            .header("X-Content-Type-Options", "nosniff")
            .header("transferMode.dlna.org", "Streaming");
        if strip_off > 0 {
            builder = builder.header(header::CONTENT_TYPE, "video/mp2t");
            if let Some(cl) = upstream_headers
                .get(header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
            {
                let adjusted = cl.saturating_sub(strip_off as u64);
                builder = builder.header(header::CONTENT_LENGTH, adjusted.to_string());
            }
        } else {
            let ct_raw = upstream_headers
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            builder = builder.header(
                header::CONTENT_TYPE,
                safe_cast_content_type(ct_raw, target_url),
            );
            if let Some(val) = upstream_headers.get(header::CONTENT_LENGTH) {
                if let Ok(hv) = HeaderValue::from_bytes(val.as_bytes()) {
                    builder = builder.header(header::CONTENT_LENGTH, hv);
                }
            }
        }
        let combined = stream::once(async move { Ok::<Vec<u8>, std::io::Error>(first_slice) })
            .chain(upstream.map(|res| {
                res.map(|b| b.to_vec())
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
            }));
        return builder
            .body(Body::from_stream(combined))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    let ct_raw = upstream_headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let mut builder = Response::builder()
        .status(status)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header("X-Content-Type-Options", "nosniff")
        .header("transferMode.dlna.org", "Streaming")
        .header(
            header::CONTENT_TYPE,
            safe_cast_content_type(ct_raw, target_url),
        );

    for name in [
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
    ] {
        if let Some(val) = upstream_headers.get(&name) {
            if let Ok(hv) = HeaderValue::from_bytes(val.as_bytes()) {
                builder = builder.header(HeaderName::from(name), hv);
            }
        }
    }
    if upstream_headers.get(header::ACCEPT_RANGES).is_none() {
        builder = builder.header(header::ACCEPT_RANGES, "bytes");
    }

    let body = Body::from_stream(resp.bytes_stream());
    builder
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn stream_local_or_smb_file(path_str: &str, req_headers: &HeaderMap) -> Response {
    let mut file = match tokio::fs::File::open(path_str).await {
        Ok(f) => f,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    let total_len = match file.metadata().await {
        Ok(m) => m.len(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };

    let (start, end, is_partial) = if let Some(range_hdr) = req_headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
    {
        match parse_single_byte_range(range_hdr, total_len) {
            Some((s, e)) => (s, e, true),
            None => {
                return Response::builder()
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::CONTENT_RANGE, format!("bytes */{total_len}"))
                    .body(Body::empty())
                    .unwrap_or_else(|_| StatusCode::RANGE_NOT_SATISFIABLE.into_response());
            }
        }
    } else if total_len == 0 {
        (0, 0, false)
    } else {
        (0, total_len - 1, false)
    };

    if start > 0 && file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    let content_len = if total_len == 0 { 0 } else { end - start + 1 };

    // Stream file in 64 KiB chunks directly over HTTP with O(1) memory footprint.
    let byte_stream = stream::unfold((file, content_len), |(mut f, remaining)| async move {
        if remaining == 0 {
            return None;
        }
        let chunk_sz = (remaining as usize).min(64 * 1024);
        let mut buf = vec![0u8; chunk_sz];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<Vec<u8>, std::io::Error>(buf), (f, remaining - n as u64)))
            }
            Err(e) => Some((Err(e), (f, 0))),
        }
    });

    let mut builder = Response::builder()
        .status(if is_partial {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        })
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header("transferMode.dlna.org", "Streaming")
        .header(header::CONTENT_TYPE, guess_mime(path_str))
        .header(header::CONTENT_LENGTH, content_len.to_string());

    if is_partial {
        builder = builder.header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{total_len}"),
        );
    }

    builder
        .body(Body::from_stream(byte_stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Parses standard HTTP `Range: bytes=start-end` / `bytes=start-` / `bytes=-suffix` headers.
pub fn parse_single_byte_range(header_val: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }
    let spec = header_val.trim().strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    let (start_str, end_str) = first.split_once('-')?;

    if start_str.is_empty() {
        let suffix: u64 = end_str.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total_len.saturating_sub(suffix);
        Some((start, total_len - 1))
    } else {
        let start: u64 = start_str.parse().ok()?;
        if start >= total_len {
            return None;
        }
        let end = if end_str.is_empty() {
            total_len - 1
        } else {
            end_str.parse::<u64>().ok()?.min(total_len - 1)
        };
        if end < start {
            return None;
        }
        Some((start, end))
    }
}

fn guess_mime(path_or_url: &str) -> &'static str {
    let lower = path_or_url.to_ascii_lowercase();
    if lower.ends_with(".mp4") || lower.ends_with(".m4v") {
        "video/mp4"
    } else if lower.ends_with(".mkv") {
        "video/x-matroska"
    } else if lower.ends_with(".webm") {
        "video/webm"
    } else if lower.ends_with(".m3u8") {
        "application/vnd.apple.mpegurl"
    } else if lower.ends_with(".ts") || lower.ends_with(".m2ts") {
        "video/mp2t"
    } else {
        "application/octet-stream"
    }
}

#[cfg(test)]
mod perf_baseline_tests {
    use super::*;
    use core_domain::{MediaSpecs, SourceKind};
    use std::collections::BTreeMap;

    #[test]
    fn perf04_benchmark_lookup_session_contention() {
        let state = ProxyState {
            sessions: Arc::new(RwLock::new(HashMap::new())),
            client: Client::new(),
            port: 18890,
        };
        let cand = StreamCandidate {
            id: "bench".into(),
            source_id: "local".into(),
            source_kind: SourceKind::Local,
            label: "Bench".into(),
            url: "http://127.0.0.1:8080/video.mp4".into(),
            headers: BTreeMap::new(),
            specs: MediaSpecs::default(),
            subtitles: vec![],
            danmaku: None,
            skip_segments: vec![],
            measured_ttfb_ms: None,
        };
        let tok = "a".repeat(64);
        state
            .sessions
            .write()
            .unwrap()
            .insert(tok.clone(), ProxySession::new(cand, "127.0.0.1".into()));

        let t0 = Instant::now();
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let st = state.clone();
                let t = tok.clone();
                std::thread::spawn(move || {
                    let mut ok = 0usize;
                    for _ in 0..25_000 {
                        if lookup_session(&st, &t).is_some() {
                            ok += 1;
                        }
                    }
                    ok
                })
            })
            .collect();
        let total: usize = handles.into_iter().map(|h| h.join().unwrap()).sum();
        assert_eq!(total, 200_000);
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        println!(
            "PERF04_LOOKUP_AFTER: 8 threads x 25k lookup_session (200k ops, RwLock::read+AtomicU64) = {elapsed_ms:.2} ms ({:.0} ops/s)",
            200_000.0 / (elapsed_ms / 1000.0)
        );
    }
}
