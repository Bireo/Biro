//! Built-in zero-disk local HTTP streaming proxy for DLNA / LAN casting.
//! Supports:
//! - Cryptographic per-session tokens (prevents open-proxy SSRF & path traversal)
//! - Full HTTP 206 Partial Content Range seeking on local / SMB files and upstream HTTP/WebDAV
//! - Transparent injection of custom anti-hotlink Referer / User-Agent / Authorization headers
//! - Sidecar subtitle serving for smart TVs

use crate::CastError;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use core_domain::{StreamCandidate, SubtitleTrack};
use core_player::hls_cleaner::preserve_hls_manifest;
use futures_util::stream;
use reqwest::Client;
use serde::Deserialize;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use url::Url;

#[derive(Clone)]
struct ProxySession {
    candidate: StreamCandidate,
}

#[derive(Clone)]
struct ProxyState {
    sessions: Arc<RwLock<HashMap<String, ProxySession>>>,
    client: Client,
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
        let listener = TcpListener::bind(bind_addr).await?;
        let addr = listener.local_addr()?;
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()?;

        let state = ProxyState {
            sessions: Arc::new(RwLock::new(HashMap::new())),
            client,
        };

        let app = Router::new()
            .route("/stream/{token}", get(handle_stream).head(handle_head))
            .route("/hls/{token}", get(handle_hls))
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
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        if let Ok(mut map) = self.state.sessions.write() {
            map.insert(token.clone(), ProxySession { candidate });
        }
        let url = format!("http://{advertise_host}:{}/stream/{token}", self.addr.port());
        (token, url)
    }

    /// Registers an HLS stream candidate under a fresh token routed through the lossless ad-cleaning proxy.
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
            map.insert(token.clone(), ProxySession { candidate });
        }
        let suffix = if raw_bypass { "?raw=1" } else { "" };
        let url = format!("http://{advertise_host}:{}/hls/{token}{suffix}", self.addr.port());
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

fn lookup_session(state: &ProxyState, token: &str) -> Option<ProxySession> {
    state.sessions.read().ok()?.get(token).cloned()
}

fn is_http_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

async fn handle_head(State(state): State<ProxyState>, Path(token): Path<String>) -> Response {
    let Some(session) = lookup_session(&state, &token) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if is_http_url(&session.candidate.url) {
        let mut req = state.client.head(&session.candidate.url);
        for (k, v) in &session.candidate.headers {
            req = req.header(k, v);
        }
        match req.send().await {
            Ok(resp) => {
                let mut builder = Response::builder()
                    .status(StatusCode::OK)
                    .header(header::ACCEPT_RANGES, "bytes");
                if let Some(ct) = resp.headers().get(header::CONTENT_TYPE) {
                    builder = builder.header(header::CONTENT_TYPE, ct);
                }
                if let Some(cl) = resp.headers().get(header::CONTENT_LENGTH) {
                    builder = builder.header(header::CONTENT_LENGTH, cl);
                }
                builder.body(Body::empty()).unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
            }
            Err(_) => StatusCode::BAD_GATEWAY.into_response(),
        }
    } else {
        let path = PathBuf::from(&session.candidate.url);
        match tokio::fs::metadata(&path).await {
            Ok(meta) => Response::builder()
                .status(StatusCode::OK)
                .header(header::ACCEPT_RANGES, "bytes")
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
    let Some(session) = lookup_session(&state, &token) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    if is_http_url(&session.candidate.url) {
        stream_upstream_http(&state.client, &session.candidate, &req_headers).await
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

async fn handle_hls(
    State(state): State<ProxyState>,
    Path(token): Path<String>,
    Query(q): Query<HlsQuery>,
    req_headers: HeaderMap,
) -> Response {
    let Some(session) = lookup_session(&state, &token) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let target_url = q.url.as_deref().unwrap_or(&session.candidate.url);
    if !is_http_url(target_url) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let raw_bypass = q.raw == Some(1);

    if !target_url.to_ascii_lowercase().contains(".m3u8") {
        let mut sub_cand = session.candidate.clone();
        sub_cand.url = target_url.to_string();
        return stream_upstream_http(&state.client, &sub_cand, &req_headers).await;
    }

    let mut req = state.client.get(target_url);
    for (k, v) in &session.candidate.headers {
        req = req.header(k, v);
    }
    let resp = match req.send().await {
        Ok(r) if r.status().is_success() => r,
        _ => return StatusCode::BAD_GATEWAY.into_response(),
    };
    let final_url = resp.url().clone();
    let Ok(text) = resp.text().await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };

    // Remote renderer must use the original content timeline. No independent
    // filtering or edit authorization is inferred from a cast token.
    let rep = preserve_hls_manifest(&text);
    let (cleaned, stats) = (rep.cleaned_playlist, rep.stats);

    let rewritten = rewrite_cast_m3u8(&token, &final_url, &cleaned, raw_bypass);
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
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

fn rewrite_cast_m3u8(token: &str, base: &Url, playlist: &str, raw_bypass: bool) -> String {
    let raw_suffix = if raw_bypass { "&raw=1" } else { "" };
    let mut out = String::with_capacity(playlist.len() + 256);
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
                    if let Ok(abs) = base.join(raw_uri) {
                        let enc: String =
                            url::form_urlencoded::byte_serialize(abs.as_str().as_bytes()).collect();
                        let child_suffix = if abs.as_str().to_ascii_lowercase().contains(".m3u8") {
                            raw_suffix
                        } else {
                            ""
                        };
                        out.push_str(&trimmed[..start]);
                        out.push_str(&format!("/hls/{token}?url={enc}{child_suffix}"));
                        out.push_str(&trimmed[start + end_rel..]);
                        out.push('\n');
                        continue;
                    }
                }
            }
            out.push_str(line);
            out.push('\n');
        } else if let Ok(abs) = base.join(trimmed) {
            let enc: String =
                url::form_urlencoded::byte_serialize(abs.as_str().as_bytes()).collect();
            let child_suffix = if abs.as_str().to_ascii_lowercase().contains(".m3u8") {
                raw_suffix
            } else {
                ""
            };
            out.push_str(&format!("/hls/{token}?url={enc}{child_suffix}\n"));
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

async fn handle_subtitle(
    State(state): State<ProxyState>,
    Path((token, idx)): Path<(String, usize)>,
) -> Response {
    let Some(session) = lookup_session(&state, &token) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(sub): Option<&SubtitleTrack> = session.candidate.subtitles.get(idx) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    if is_http_url(&sub.url) {
        match state.client.get(&sub.url).send().await {
            Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                Ok(bytes) => Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
                    .body(Body::from(bytes))
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
                Err(_) => StatusCode::BAD_GATEWAY.into_response(),
            },
            _ => StatusCode::BAD_GATEWAY.into_response(),
        }
    } else {
        match tokio::fs::read(&sub.url).await {
            Ok(bytes) => Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
                .body(Body::from(bytes))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
            Err(_) => StatusCode::NOT_FOUND.into_response(),
        }
    }
}

async fn stream_upstream_http(
    client: &Client,
    candidate: &StreamCandidate,
    req_headers: &HeaderMap,
) -> Response {
    let mut req = client.get(&candidate.url);
    for (k, v) in &candidate.headers {
        req = req.header(k, v);
    }
    // Forward TV/player Range seeking header transparently to WebDAV/Alist/CDN.
    if let Some(range) = req_headers.get(header::RANGE) {
        if let Ok(r_str) = range.to_str() {
            req = req.header(header::RANGE, r_str);
        }
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(_) => return StatusCode::BAD_GATEWAY.into_response(),
    };

    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::OK);
    let mut builder = Response::builder().status(status);

    for name in [
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
    ] {
        if let Some(val) = resp.headers().get(&name) {
            if let Ok(hv) = HeaderValue::from_bytes(val.as_bytes()) {
                builder = builder.header(HeaderName::from(name), hv);
            }
        }
    }
    if resp.headers().get(header::ACCEPT_RANGES).is_none() {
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
