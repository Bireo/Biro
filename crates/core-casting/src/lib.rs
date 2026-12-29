//! Pure-Rust DLNA/UPnP casting, built-in local HTTP Range/Auth streaming proxy,
//! and LAN multi-device handoff protocol.

pub mod dlna;
pub mod handoff;
pub mod proxy;

use thiserror::Error;
use std::net::IpAddr;

/// Restrict direct renderer/control connections to local numeric addresses.
/// No redirects or credential-bearing URLs are accepted by the adapters.
pub(crate) fn local_control_url(value: &str) -> bool {
    let Ok(parsed) = url::Url::parse(value) else { return false; };
    if !matches!(parsed.scheme(), "http" | "https") || !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    let Some(host) = parsed.host_str() else { return false; };
    let host = host.trim_matches(|c| c == '[' || c == ']');
    host.parse::<IpAddr>().is_ok_and(local_ip)
}

pub(crate) fn local_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local()
            || ip.to_ipv4_mapped().is_some_and(|mapped| mapped.is_private() || mapped.is_loopback() || mapped.is_link_local()),
    }
}

#[derive(Debug, Error)]
pub enum CastError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Protocol error: {0}")]
    Protocol(String),
}

#[cfg(test)]
mod tests {
    use super::dlna::{
        build_set_uri_soap, format_sec_to_hms, parse_position_info_soap, parse_ssdp_response,
    };
    use super::proxy::{parse_single_byte_range, LocalCastProxy};
    use axum::http::{header, HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::get;
    use axum::Router;
    use core_domain::{MediaSpecs, SourceKind, StreamCandidate};
    use std::collections::BTreeMap;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use tokio::net::TcpListener;

    #[test]
    fn parses_ranges_ssdp_and_dlna_soap() {
        assert_eq!(parse_single_byte_range("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(parse_single_byte_range("bytes=500-", 1000), Some((500, 999)));
        assert_eq!(parse_single_byte_range("bytes=-100", 1000), Some((900, 999)));
        assert_eq!(parse_single_byte_range("bytes=1000-1005", 1000), None);

        let ssdp = "HTTP/1.1 200 OK\r\nLOCATION: http://192.168.1.9:49152/desc.xml\r\nUSN: uuid:tv-1\r\n";
        let (usn, loc) = parse_ssdp_response(ssdp).unwrap();
        assert_eq!(usn, "uuid:tv-1");
        assert_eq!(loc, "http://192.168.1.9:49152/desc.xml");

        let soap = build_set_uri_soap("http://192.168.1.2:9000/stream/tok", "Dune & Part 2");
        assert!(soap.contains("SetAVTransportURI"));
        assert!(soap.contains("Dune &amp;amp; Part 2"));

        let pos_xml = "<u:GetPositionInfoResponse><TrackDuration>02:15:30</TrackDuration><RelTime>00:45:10</RelTime></u:GetPositionInfoResponse>";
        let pos = parse_position_info_soap(pos_xml).unwrap();
        assert_eq!(pos.track_duration_sec, 8130);
        assert_eq!(pos.rel_time_sec, 2710);
        assert_eq!(format_sec_to_hms(2710), "00:45:10");
    }

    #[tokio::test]
    async fn live_local_proxy_serves_local_file_with_http_206_range_and_rejects_bad_tokens() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), b"0123456789ABCDEFGHIJ").unwrap();

        let proxy = LocalCastProxy::start(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .await
            .unwrap();
        let candidate = StreamCandidate {
            id: "c1".into(),
            source_id: "local".into(),
            source_kind: SourceKind::Local,
            label: "Local".into(),
            url: tmp.path().to_string_lossy().to_string(),
            headers: BTreeMap::new(),
            specs: MediaSpecs::default(),
            subtitles: vec![],
            danmaku: None,
            skip_segments: vec![],
            measured_ttfb_ms: Some(1),
        };
        let (token, url) = proxy.register_session("127.0.0.1", candidate);

        let client = reqwest::Client::new();
        let resp = client
            .get(&url)
            .header("Range", "bytes=10-14")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 206);
        assert_eq!(
            resp.headers().get("content-range").unwrap().to_str().unwrap(),
            "bytes 10-14/20"
        );
        assert_eq!(resp.bytes().await.unwrap().as_ref(), b"ABCDE");

        // Invalid token must return 404 (no path traversal / open proxy exposure).
        let bad_url = format!("http://127.0.0.1:{}/stream/not-a-valid-token", proxy.local_addr().port());
        let bad = client.get(&bad_url).send().await.unwrap();
        assert_eq!(bad.status().as_u16(), 404);

        proxy.revoke_session(&token);
        let revoked = client.get(&url).send().await.unwrap();
        assert_eq!(revoked.status().as_u16(), 404);
    }

    #[tokio::test]
    async fn live_local_proxy_forwards_custom_auth_referer_headers_and_range_to_upstream() {
        // Spin up a protected mock upstream mimicking WebDAV / anti-hotlink CDN.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_addr = listener.local_addr().unwrap();
        let app = Router::new().route(
            "/protected.mkv",
            get(|headers: HeaderMap| async move {
                let auth_ok = headers
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    == Some("Basic ZGVtbzpwYXNz");
                let ref_ok = headers
                    .get(header::REFERER)
                    .and_then(|v| v.to_str().ok())
                    == Some("https://secure.origin/");
                if !auth_ok || !ref_ok {
                    return (StatusCode::FORBIDDEN, "denied").into_response();
                }
                if headers.get(header::RANGE).and_then(|v| v.to_str().ok()) == Some("bytes=2-5") {
                    (
                        StatusCode::PARTIAL_CONTENT,
                        [(header::CONTENT_RANGE, "bytes 2-5/10")],
                        "2345",
                    )
                        .into_response()
                } else {
                    (StatusCode::OK, "0123456789").into_response()
                }
            }),
        );
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let proxy = LocalCastProxy::start(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .await
            .unwrap();
        let mut headers = BTreeMap::new();
        headers.insert("Authorization".into(), "Basic ZGVtbzpwYXNz".into());
        headers.insert("Referer".into(), "https://secure.origin/".into());

        let candidate = StreamCandidate {
            id: "c2".into(),
            source_id: "webdav".into(),
            source_kind: SourceKind::WebDav,
            label: "Protected WebDAV".into(),
            url: format!("http://{upstream_addr}/protected.mkv"),
            headers,
            specs: MediaSpecs::default(),
            subtitles: vec![],
            danmaku: None,
            skip_segments: vec![],
            measured_ttfb_ms: None,
        };
        let (_token, proxy_url) = proxy.register_session("127.0.0.1", candidate);

        // TV client sends ZERO auth/referer headers, only Range -> proxy injects credentials cleanly!
        let client = reqwest::Client::new();
        let resp = client
            .get(&proxy_url)
            .header("Range", "bytes=2-5")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 206);
        assert_eq!(resp.bytes().await.unwrap().as_ref(), b"2345");
    }

    #[tokio::test]
    async fn live_lan_handoff_transfers_playback_session_to_windows_peer() {
        use super::handoff::{
            send_lan_handoff, HandoffPayload, LanHandoffServer, LanPeerAnnouncement,
        };
        use core_domain::PlatformOs;

        let server = LanHandoffServer::start(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            LanPeerAnnouncement {
                device_id: "win-rtx3060".into(),
                name: "Windows RTX 影院主机".into(),
                os: PlatformOs::Windows,
                http_port: 0,
                supports_full_rtx_rife: true,
            },
        )
        .await
        .unwrap();

        let payload = HandoffPayload {
            protocol_version: 1,
            sender_device_id: "ios-phone".into(),
            media_id: "tmdb:693134".into(),
            episode_id: Some("episode:1".into()),
            handoff_id: Some("handoff-test-1".into()),
            title: "Dune: Part Two".into(),
            candidate: StreamCandidate {
                id: "s1".into(),
                source_id: "jellyfin".into(),
                source_kind: SourceKind::Jellyfin,
                label: "4K DV".into(),
                url: "http://192.168.1.10:8096/Videos/1/stream".into(),
                headers: BTreeMap::new(),
                specs: MediaSpecs::default(),
                subtitles: vec![],
                danmaku: None,
                skip_segments: vec![],
                measured_ttfb_ms: Some(3),
            },
            position_ms: 1_542_300,
            selected_audio_track: Some("eng".into()),
            selected_subtitle_track: Some("zh-CN".into()),
        };

        let endpoint = format!("http://127.0.0.1:{}", server.local_addr().port());
        send_lan_handoff(&endpoint, &payload).await.unwrap();

        // Retry the same request; the inbox must remain idempotent until acknowledged.
        send_lan_handoff(&endpoint, &payload).await.unwrap();
        let pending = server.peek_incoming().expect("handoff queued");
        assert_eq!(pending.episode_id.as_deref(), Some("episode:1"));
        let received = server.pop_incoming().expect("handoff queued");
        assert!(server.pop_incoming().is_none());
        assert_eq!(received.position_ms, 1_542_300);
        assert_eq!(received.sender_device_id, "ios-phone");
        assert_eq!(received.title, "Dune: Part Two");
    }
}
