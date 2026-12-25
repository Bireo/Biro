//! Unified CastBackend trait (DLNA / LAN Handoff / iOS AirPlay / future Chromecast module)
//! plus real LAN multi-device handoff HTTP receiver/sender & UDP discovery beacon.

use crate::CastError;
use async_trait::async_trait;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use core_domain::{PlatformOs, StreamCandidate};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::oneshot;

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

#[derive(Clone)]
struct HandoffServerState {
    info: LanPeerAnnouncement,
    inbox: Arc<Mutex<VecDeque<HandoffPayload>>>,
}

/// Running LAN Handoff HTTP receiver accepting incoming handoffs from phone/tablet peers.
pub struct LanHandoffServer {
    addr: SocketAddr,
    inbox: Arc<Mutex<VecDeque<HandoffPayload>>>,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl LanHandoffServer {
    pub async fn start(
        bind_addr: SocketAddr,
        mut info: LanPeerAnnouncement,
    ) -> Result<Self, CastError> {
        let listener = TcpListener::bind(bind_addr).await?;
        let addr = listener.local_addr()?;
        info.http_port = addr.port();
        let inbox = Arc::new(Mutex::new(VecDeque::new()));
        let state = HandoffServerState {
            info,
            inbox: inbox.clone(),
        };

        let app = Router::new()
            .route("/info", get(handle_info))
            .route("/handoff", post(handle_incoming_handoff))
            .with_state(state);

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
            inbox,
            shutdown_tx: Some(tx),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn pop_incoming(&self) -> Option<HandoffPayload> {
        self.inbox.lock().ok()?.pop_front()
    }
}

impl Drop for LanHandoffServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

async fn handle_info(State(state): State<HandoffServerState>) -> Json<LanPeerAnnouncement> {
    Json(state.info)
}

async fn handle_incoming_handoff(
    State(state): State<HandoffServerState>,
    Json(payload): Json<HandoffPayload>,
) -> StatusCode {
    if let Ok(mut q) = state.inbox.lock() {
        if q.len() >= 16 {
            q.pop_front();
        }
        q.push_back(payload);
        StatusCode::ACCEPTED
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

/// Sends a HandoffPayload directly to a discovered LAN Cinema peer (e.g., phone -> Windows RTX host).
pub async fn send_lan_handoff(endpoint: &str, payload: &HandoffPayload) -> Result<(), CastError> {
    let client = Client::builder().timeout(Duration::from_secs(6)).build()?;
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
    let sock = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)).await?;
    sock.set_broadcast(true)?;
    let probe = b"CINEMA_PEER_DISCOVER_V1";
    let _ = sock
        .send_to(probe, SocketAddrV4::new(Ipv4Addr::BROADCAST, HANDOFF_BEACON_PORT))
        .await;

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
