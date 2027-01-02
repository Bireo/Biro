//! Unified CastBackend trait (DLNA / LAN Handoff / iOS AirPlay / future Chromecast module)
//! plus real LAN multi-device handoff HTTP receiver/sender & UDP discovery beacon.

use crate::{CastError, local_control_url, local_ip};
use async_trait::async_trait;
use axum::extract::{ConnectInfo, DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use core_domain::{PlatformOs, StreamCandidate};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::watch;

pub const HANDOFF_BEACON_PORT: u16 = 45888;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CastTargetKind {
    DlnaRenderer,
    LanCinemaPeer,
    IosAirPlay,
    ChromecastModule,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CastTarget {
    pub id: String,
    pub name: String,
    pub kind: CastTargetKind,
    pub endpoint: String,
    pub peer_os: Option<PlatformOs>,
    pub supports_full_rtx_rife: bool,
}

/// Seamless multi-device playback handoff payload sent over LAN between Personal Cinema instances.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HandoffPayload {
    pub protocol_version: u8,
    pub sender_device_id: String,
    pub media_id: String,
    #[serde(default)]
    pub episode_id: Option<String>,
    #[serde(default)]
    pub handoff_id: Option<String>,
    pub title: String,
    pub candidate: StreamCandidate,
    pub position_ms: u64,
    pub selected_audio_track: Option<String>,
    pub selected_subtitle_track: Option<String>,
}

/// Live status reported back from the remote cast receiver for progress sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CastPlaybackStatus {
    pub target_id: String,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub is_playing: bool,
}

/// Extensible cast backend trait so Chromecast or AirPlay plugins can attach cleanly without core bloat.
#[async_trait]
pub trait CastBackend: Send + Sync {
    fn kind(&self) -> CastTargetKind;
    async fn discover(&self) -> Result<Vec<CastTarget>, CastError>;
    async fn start_cast(&self, target: &CastTarget, payload: HandoffPayload) -> Result<(), CastError>;
    async fn poll_status(&self, target: &CastTarget) -> Result<CastPlaybackStatus, CastError>;
}

/// Metadata advertised by a Personal Cinema LAN peer over UDP/HTTP.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanPeerAnnouncement {
    pub device_id: String,
    pub name: String,
    pub os: PlatformOs,
    pub http_port: u16,
    pub supports_full_rtx_rife: bool,
}

struct QueuedHandoff {
    payload: HandoffPayload,
    accepted_at: Instant,
}

const HANDOFF_TTL: Duration = Duration::from_secs(120);
const HANDOFF_RATE_WINDOW: Duration = Duration::from_secs(60);
const HANDOFF_RATE_MAX_PER_IP: usize = 8;
const HANDOFF_RATE_MAX_IPS: usize = 64;

fn prune_inbox(inbox: &mut VecDeque<QueuedHandoff>) {
    inbox.retain(|entry| entry.accepted_at.elapsed() < HANDOFF_TTL);
}

fn is_safe_handoff_media_url(raw: &str) -> bool {
    let Ok(u) = url::Url::parse(raw) else {
        return false;
    };
    if !matches!(u.scheme(), "http" | "https") || !u.username().is_empty() || u.password().is_some() {
        return false;
    }
    match u.host() {
        Some(url::Host::Ipv4(v4)) => {
            let [a, b, _, _] = v4.octets();
            if v4.is_loopback()
                || v4.is_unspecified()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_broadcast()
                || (a == 198 && (18..=19).contains(&b))
                || v4.octets() == [100, 100, 100, 200]
            {
                return false;
            }
            true
        }
        Some(url::Host::Ipv6(v6)) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return !mapped.is_loopback()
                    && !mapped.is_unspecified()
                    && !mapped.is_link_local()
                    && !mapped.is_multicast()
                    && !(mapped.octets()[0] == 198 && (18..=19).contains(&mapped.octets()[1]));
            }
            let s = v6.segments();
            let is_fake_tun_v6 = (s[0] == 0x2001 && s[1] == 0x0002 && s[2] == 0x0000)
                || (s[0] == 0xfc00 && (s[1] & 0xc000) == 0)
                || (s[0] == 0xfdfe && s[1] == 0xdcba && s[2] == 0x9876);
            !is_fake_tun_v6
                && !v6.is_loopback()
                && !v6.is_unspecified()
                && !v6.is_unicast_link_local()
                && !v6.is_multicast()
        }
        Some(url::Host::Domain(h)) => {
            let low = h.trim_end_matches('.').to_ascii_lowercase();
            !low.is_empty()
                && low != "localhost"
                && !low.ends_with(".localhost")
                && low != "metadata"
                && low != "metadata.google.internal"
        }
        None => false,
    }
}

#[cfg(test)]
pub(crate) fn is_valid_handoff_payload(payload: &HandoffPayload) -> bool {
    valid_handoff(payload)
}

fn valid_handoff(payload: &HandoffPayload) -> bool {
    let bounded = |value: &str, limit: usize| !value.trim().is_empty() && value.len() <= limit;
    if payload.protocol_version != 1 || !bounded(&payload.sender_device_id, 128)
        || !bounded(&payload.media_id, 512) || !bounded(&payload.title, 1024)
        || payload.position_ms > 7 * 24 * 3600 * 1000
        || !payload.candidate.headers.is_empty()
        || payload.episode_id.as_deref().is_some_and(|v| !bounded(v, 512))
        || payload.handoff_id.as_deref().is_some_and(|v| !bounded(v, 128)) {
        return false;
    }
    is_safe_handoff_media_url(&payload.candidate.url)
}

#[derive(Clone)]
struct HandoffServerState {
    info: LanPeerAnnouncement,
    inbox: Arc<Mutex<VecDeque<QueuedHandoff>>>,
    rate_limits: Arc<Mutex<HashMap<IpAddr, VecDeque<Instant>>>>,
}

/// Running LAN Handoff HTTP receiver accepting incoming handoffs from phone/tablet peers,
/// paired with a UDP discovery beacon responder on `HANDOFF_BEACON_PORT`.
pub struct LanHandoffServer {
    addr: SocketAddr,
    beacon_port: Option<u16>,
    inbox: Arc<Mutex<VecDeque<QueuedHandoff>>>,
    shutdown_tx: Option<watch::Sender<bool>>,
}

fn bind_handoff_beacon_udp(port: u16) -> Option<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).ok()?;
    let _ = sock.set_reuse_address(true);
    sock.set_nonblocking(true).ok()?;
    sock.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port).into())
        .ok()?;
    let std_sock: std::net::UdpSocket = sock.into();
    UdpSocket::from_std(std_sock).ok()
}

impl LanHandoffServer {
    pub async fn start(
        bind_addr: SocketAddr,
        info: LanPeerAnnouncement,
    ) -> Result<Self, CastError> {
        Self::start_with_beacon_port(bind_addr, info, HANDOFF_BEACON_PORT).await
    }

    pub async fn start_with_beacon_port(
        bind_addr: SocketAddr,
        mut info: LanPeerAnnouncement,
        requested_beacon_port: u16,
    ) -> Result<Self, CastError> {
        let listener = TcpListener::bind(bind_addr).await?;
        let addr = listener.local_addr()?;
        info.http_port = addr.port();
        let beacon_info = info.clone();
        let inbox = Arc::new(Mutex::new(VecDeque::new()));
        let state = HandoffServerState {
            info,
            inbox: inbox.clone(),
            rate_limits: Arc::new(Mutex::new(HashMap::new())),
        };

        let app = Router::new()
            .route("/info", get(handle_info))
            .route("/handoff", post(handle_incoming_handoff))
            .layer(DefaultBodyLimit::max(64 * 1024))
            .with_state(state);

        let (shutdown_tx, mut http_rx) = watch::channel(false);
        tokio::spawn(async move {
            let _ = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
                .with_graceful_shutdown(async move {
                    let _ = http_rx.wait_for(|&stopped| stopped).await;
                })
                .await;
        });

        // Start UDP peer-discovery beacon responder so other Biro clients on the LAN can find this host.
        let mut bound_beacon_port = None;
        if let Some(udp) = bind_handoff_beacon_udp(requested_beacon_port) {
            bound_beacon_port = udp.local_addr().ok().map(|a| a.port());
            let mut beacon_rx = shutdown_tx.subscribe();
            let payload_bytes = serde_json::to_vec(&beacon_info).unwrap_or_default();
            tokio::spawn(async move {
                let mut buf = [0u8; 512];
                loop {
                    tokio::select! {
                        _ = async {
                            while !*beacon_rx.borrow_and_update() {
                                if beacon_rx.changed().await.is_err() {
                                    break;
                                }
                            }
                        } => break,
                        res = udp.recv_from(&mut buf) => {
                            let Ok((n, src)) = res else { continue; };
                            if !local_ip(src.ip()) { continue; }
                            if buf[..n].starts_with(b"CINEMA_PEER_DISCOVER_V1") && !payload_bytes.is_empty() {
                                let _ = udp.send_to(&payload_bytes, src).await;
                            }
                        }
                    }
                }
            });
        }

        Ok(Self {
            addr,
            beacon_port: bound_beacon_port,
            inbox,
            shutdown_tx: Some(shutdown_tx),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn beacon_port(&self) -> Option<u16> {
        self.beacon_port
    }

    pub fn pop_incoming(&self) -> Option<HandoffPayload> {
        let mut inbox = self.inbox.lock().ok()?;
        prune_inbox(&mut inbox);
        inbox.pop_front().map(|item| item.payload)
    }

    /// UI may inspect an incoming request repeatedly without consuming it.
    pub fn peek_incoming(&self) -> Option<HandoffPayload> {
        let mut inbox = self.inbox.lock().ok()?;
        prune_inbox(&mut inbox);
        inbox.front().map(|item| item.payload.clone())
    }

    /// Explicit accept/dismiss consumes only the displayed request.
    pub fn acknowledge_incoming(&self, handoff_id: &str) -> bool {
        let Ok(mut inbox) = self.inbox.lock() else { return false; };
        prune_inbox(&mut inbox);
        let before = inbox.len();
        inbox.retain(|item| item.payload.handoff_id.as_deref() != Some(handoff_id));
        before != inbox.len()
    }
}

impl Drop for LanHandoffServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(true);
        }
    }
}

async fn handle_info(
    State(state): State<HandoffServerState>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
) -> impl IntoResponse {
    if !local_ip(remote.ip()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    Json(state.info).into_response()
}

fn allow_handoff_rate(state: &HandoffServerState, ip: IpAddr) -> bool {
    let Ok(mut map) = state.rate_limits.lock() else {
        return false;
    };
    let now = Instant::now();
    map.retain(|_, q| {
        q.retain(|t| now.saturating_duration_since(*t) < HANDOFF_RATE_WINDOW);
        !q.is_empty()
    });
    if map.len() >= HANDOFF_RATE_MAX_IPS && !map.contains_key(&ip) {
        return false;
    }
    let bucket = map.entry(ip).or_default();
    if bucket.len() >= HANDOFF_RATE_MAX_PER_IP {
        return false;
    }
    bucket.push_back(now);
    true
}

async fn handle_incoming_handoff(
    State(state): State<HandoffServerState>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    Json(mut payload): Json<HandoffPayload>,
) -> StatusCode {
    // Restrict incoming requests to local peers and enforce per-IP rate limit.
    // The UI still requires an explicit accept gesture before opening media.
    if !local_ip(remote.ip()) { return StatusCode::FORBIDDEN; }
    if !valid_handoff(&payload) { return StatusCode::BAD_REQUEST; }
    if !allow_handoff_rate(&state, remote.ip()) { return StatusCode::TOO_MANY_REQUESTS; }
    if payload.handoff_id.is_none() { payload.handoff_id = Some(uuid::Uuid::new_v4().to_string()); }
    if let Ok(mut q) = state.inbox.lock() {
        prune_inbox(&mut q);
        if q.iter().any(|entry| entry.payload.handoff_id == payload.handoff_id) {
            return StatusCode::ACCEPTED;
        }
        if q.len() >= 16 { return StatusCode::TOO_MANY_REQUESTS; }
        q.push_back(QueuedHandoff { payload, accepted_at: Instant::now() });
        StatusCode::ACCEPTED
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

/// Sends a HandoffPayload directly to a discovered LAN Cinema peer (e.g., phone -> Windows RTX host).
pub async fn send_lan_handoff(endpoint: &str, payload: &HandoffPayload) -> Result<(), CastError> {
    if !local_control_url(endpoint) || !valid_handoff(payload) {
        return Err(CastError::Protocol("Invalid local handoff endpoint or payload".into()));
    }
    let client = Client::builder().timeout(Duration::from_secs(6))
        .redirect(reqwest::redirect::Policy::none()).no_proxy().build()?;
    let url = format!("{}/handoff", endpoint.trim_end_matches('/'));
    client
        .post(&url)
        .json(payload)
        .send()
        .await?
        .error_for_status()?;
    Ok(())
}

/// Broadcasts a lightweight LAN discovery probe and collects responding Personal Cinema peers.
pub async fn discover_lan_peers(timeout: Duration) -> Result<Vec<CastTarget>, CastError> {
    discover_lan_peers_on_port(timeout, HANDOFF_BEACON_PORT, false).await
}

/// Broadcasts a peer discovery probe on a specific UDP port (optionally including loopback for tests).
pub async fn discover_lan_peers_on_port(
    timeout: Duration,
    beacon_port: u16,
    include_loopback: bool,
) -> Result<Vec<CastTarget>, CastError> {
    let sock = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)).await?;
    sock.set_broadcast(true)?;
    let probe = b"CINEMA_PEER_DISCOVER_V1";
    let _ = sock
        .send_to(probe, SocketAddrV4::new(Ipv4Addr::BROADCAST, beacon_port))
        .await;
    if include_loopback {
        let _ = sock
            .send_to(probe, SocketAddrV4::new(Ipv4Addr::LOCALHOST, beacon_port))
            .await;
    } else {
        // Also send subnet directed broadcasts on each physical LAN IPv4 interface (helps multi-NIC hosts).
        for iface in crate::list_physical_lan_ipv4s() {
            if let Ok(ip) = iface.ip.parse::<Ipv4Addr>() {
                let o = ip.octets();
                let bcast = Ipv4Addr::new(o[0], o[1], o[2], 255);
                let _ = sock
                    .send_to(probe, SocketAddrV4::new(bcast, beacon_port))
                    .await;
            }
        }
    }

    let mut peers = Vec::new();
    let mut buf = [0u8; 2048];
    let deadline = tokio::time::Instant::now() + timeout;

    while let Ok(Ok((n, src))) = tokio::time::timeout_at(deadline, sock.recv_from(&mut buf)).await {
        if let Ok(ann) = serde_json::from_slice::<LanPeerAnnouncement>(&buf[..n]) {
            let endpoint = format!("http://{}:{}", src.ip(), ann.http_port);
            if !peers.iter().any(|p: &CastTarget| p.id == ann.device_id) {
                peers.push(CastTarget {
                    id: ann.device_id,
                    name: ann.name,
                    kind: CastTargetKind::LanCinemaPeer,
                    endpoint,
                    peer_os: Some(ann.os),
                    supports_full_rtx_rife: ann.supports_full_rtx_rife,
                });
            }
        }
    }
    Ok(peers)
}
