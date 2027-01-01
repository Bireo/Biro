//! Pure-Rust DLNA/UPnP casting, built-in local HTTP Range/Auth streaming proxy,
//! and LAN multi-device handoff protocol.

pub mod dlna;
pub mod handoff;
pub mod proxy;

use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr};
use thiserror::Error;

/// Physical LAN IPv4 interface discovered on the host (excluding VPN/TUN/Hyper-V/WSL virtual NICs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanInterface {
    pub ip: String,
    pub name: String,
    /// `"wifi"` | `"ethernet"` | `"other"`
    pub kind: String,
    pub score: i32,
}

/// Returns `true` only for RFC1918 private LAN IPv4 addresses (excluding loopback, APIPA `169.254/16`,
/// and Clash/Mihomo Fake-IP `198.18.0.0/15`).
pub fn is_rfc1918_lan_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    if ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_link_local()
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
    {
        return false;
    }
    o[0] == 10 || (o[0] == 172 && (16..=31).contains(&o[1])) || (o[0] == 192 && o[1] == 168)
}

fn has_token(haystack: &str, token: &str) -> bool {
    haystack
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| part == token || (token == "tun" && part.starts_with("tun") && part[3..].chars().all(|c| c.is_ascii_digit())))
}

/// Returns `true` when an adapter friendly name or hardware description belongs to a virtual,
/// hypervisor, VPN, proxy TUN/TAP, Bluetooth, or loopback interface.
pub fn is_virtual_adapter_name(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    const SUBSTRINGS: &[&str] = &[
        "vethernet",
        "wsl",
        "hyper-v",
        "mihomo",
        "clash",
        "clashmeta",
        "wireguard",
        "tailscale",
        "zerotier",
        "vmware",
        "virtualbox",
        "bluetooth",
        "loopback",
        "tunnel",
        "sing-box",
        "nekoray",
        "v2ray",
        "virtual",
        "wan miniport",
        "npcap",
        "wintun",
        "utun",
    ];
    if SUBSTRINGS.iter().any(|k| low.contains(k)) {
        return true;
    }
    const TOKENS: &[&str] = &["tun", "tap", "meta", "vpn"];
    TOKENS.iter().any(|t| has_token(&low, t))
}

fn ip_subnet_score_adjustment(ip: Ipv4Addr) -> i32 {
    let o = ip.octets();
    if o[0] == 192 && o[1] == 168 {
        15
    } else if o[0] == 10 {
        5
    } else if o[0] == 172 && (16..=31).contains(&o[1]) {
        -20
    } else {
        0
    }
}

fn fallback_udp_probe_lan_ipv4s() -> Vec<LanInterface> {
    let mut out: Vec<LanInterface> = Vec::new();
    for probe in ["192.168.1.1:80", "10.0.0.1:80", "172.16.0.1:80", "8.8.8.8:80"] {
        if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
            if sock.connect(probe).is_ok() {
                if let Ok(local) = sock.local_addr() {
                    if let IpAddr::V4(v4) = local.ip() {
                        if is_rfc1918_lan_v4(v4) {
                            let ip_str = v4.to_string();
                            if !out.iter().any(|e| e.ip == ip_str) {
                                out.push(LanInterface {
                                    ip: ip_str,
                                    name: "LAN".to_string(),
                                    kind: "other".to_string(),
                                    score: 40 + ip_subnet_score_adjustment(v4),
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.ip.cmp(&b.ip)));
    out
}

#[cfg(target_os = "windows")]
fn list_windows_physical_lan_ipv4s() -> Vec<LanInterface> {
    use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
    use windows::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST, IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211,
        IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut buf_len: u32 = 16 * 1024;
    // Allocate u64-backed storage so `*const IP_ADAPTER_ADDRESSES_LH` is always 8-byte aligned (zero UB).
    let mut buf: Vec<u64> = vec![0u64; (buf_len as usize).div_ceil(8)];
    let mut ok = false;

    for _ in 0..4 {
        let ret = unsafe {
            GetAdaptersAddresses(
                AF_INET.0 as u32,
                flags,
                None,
                Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                &mut buf_len,
            )
        };
        if ret == ERROR_SUCCESS.0 {
            ok = true;
            break;
        }
        if ret == ERROR_BUFFER_OVERFLOW.0 && buf_len > 0 {
            buf.resize((buf_len as usize).div_ceil(8), 0);
            continue;
        }
        return Vec::new();
    }
    if !ok {
        return Vec::new();
    }

    let mut found: Vec<LanInterface> = Vec::new();
    let mut cur = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
    while !cur.is_null() {
        let adapter = unsafe { &*cur };
        cur = adapter.Next;

        if adapter.OperStatus != IfOperStatusUp {
            continue;
        }
        if adapter.IfType == IF_TYPE_SOFTWARE_LOOPBACK || adapter.IfType == IF_TYPE_TUNNEL {
            continue;
        }

        let friendly = unsafe { adapter.FriendlyName.to_string() }.unwrap_or_default();
        let desc = unsafe { adapter.Description.to_string() }.unwrap_or_default();
        if is_virtual_adapter_name(&friendly) || is_virtual_adapter_name(&desc) {
            continue;
        }

        let low_friendly = friendly.to_ascii_lowercase();
        let low_desc = desc.to_ascii_lowercase();
        let is_wifi = adapter.IfType == IF_TYPE_IEEE80211
            || low_friendly.contains("wi-fi")
            || low_friendly.contains("wlan")
            || friendly.contains("无线")
            || low_desc.contains("wi-fi")
            || low_desc.contains("wireless");
        let (kind, base_score) = if is_wifi {
            ("wifi", 100)
        } else if adapter.IfType == IF_TYPE_ETHERNET_CSMACD {
            ("ethernet", 90)
        } else {
            ("other", 40)
        };

        let display_name = if !friendly.trim().is_empty() {
            friendly.trim().to_string()
        } else if !desc.trim().is_empty() {
            desc.trim().to_string()
        } else {
            kind.to_string()
        };

        let mut ua = adapter.FirstUnicastAddress;
        while !ua.is_null() {
            let unicast = unsafe { &*ua };
            ua = unicast.Next;
            let sa = unicast.Address.lpSockaddr;
            if sa.is_null()
                || unicast.Address.iSockaddrLength < std::mem::size_of::<SOCKADDR_IN>() as i32
            {
                continue;
            }
            if unsafe { (*sa).sa_family } != AF_INET {
                continue;
            }
            let sa_in = sa as *const SOCKADDR_IN;
            let octets = unsafe { (*sa_in).sin_addr.S_un.S_un_b };
            let ip = Ipv4Addr::new(octets.s_b1, octets.s_b2, octets.s_b3, octets.s_b4);
            if !is_rfc1918_lan_v4(ip) {
                continue;
            }
            let score = base_score + ip_subnet_score_adjustment(ip);
            found.push(LanInterface {
                ip: ip.to_string(),
                name: display_name.clone(),
                kind: kind.to_string(),
                score,
            });
        }
    }

    found.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.ip.cmp(&b.ip)));
    let mut deduped: Vec<LanInterface> = Vec::new();
    for item in found {
        if !deduped.iter().any(|existing| existing.ip == item.ip) {
            deduped.push(item);
        }
    }
    deduped
}

#[cfg(any(unix, test))]
fn classify_unix_iface(name: &str) -> Option<(&'static str, i32)> {
    let low = name.trim().to_ascii_lowercase();
    if low.is_empty() || is_virtual_adapter_name(&low) {
        return None;
    }
    const SKIP_PREFIXES: &[&str] = &[
        "lo",
        "tun",
        "utun",
        "ppp",
        "rmnet",
        "ccmni",
        "pdp_ip",
        "bridge",
        "awdl",
        "llw",
        "docker",
        "veth",
        "virbr",
        "tailscale",
        "wg",
    ];
    if SKIP_PREFIXES.iter().any(|p| low.starts_with(p)) {
        return None;
    }
    if low == "en0" || low.starts_with("wlan") || low.starts_with("wl") {
        Some(("wifi", 100))
    } else if low.starts_with("eth") || low.starts_with("en") {
        Some(("ethernet", 90))
    } else {
        Some(("other", 40))
    }
}

#[cfg(unix)]
fn list_unix_physical_lan_ipv4s() -> Vec<LanInterface> {
    struct IfAddrsGuard(*mut libc::ifaddrs);
    impl Drop for IfAddrsGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { libc::freeifaddrs(self.0) };
            }
        }
    }

    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut head) } != 0 || head.is_null() {
        return Vec::new();
    }
    let _guard = IfAddrsGuard(head);

    let mut found: Vec<LanInterface> = Vec::new();
    let mut cur = head;
    while !cur.is_null() {
        let ifa = unsafe { &*cur };
        cur = ifa.ifa_next;

        let flags = ifa.ifa_flags as i32;
        if (flags & libc::IFF_UP) == 0 || (flags & libc::IFF_LOOPBACK) != 0 {
            continue;
        }
        if ifa.ifa_name.is_null() || ifa.ifa_addr.is_null() {
            continue;
        }
        if unsafe { (*ifa.ifa_addr).sa_family as i32 } != libc::AF_INET {
            continue;
        }
        let name = unsafe { std::ffi::CStr::from_ptr(ifa.ifa_name) }
            .to_string_lossy()
            .into_owned();
        let Some((kind, base_score)) = classify_unix_iface(&name) else {
            continue;
        };
        let sa_in = ifa.ifa_addr as *const libc::sockaddr_in;
        let ip = Ipv4Addr::from(u32::from_be(unsafe { (*sa_in).sin_addr.s_addr }));
        if !is_rfc1918_lan_v4(ip) {
            continue;
        }
        let score = base_score + ip_subnet_score_adjustment(ip);
        found.push(LanInterface {
            ip: ip.to_string(),
            name,
            kind: kind.to_string(),
            score,
        });
    }

    found.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.ip.cmp(&b.ip)));
    let mut deduped: Vec<LanInterface> = Vec::new();
    for item in found {
        if !deduped.iter().any(|existing| existing.ip == item.ip) {
            deduped.push(item);
        }
    }
    deduped
}

/// Lists all active physical LAN IPv4 interfaces sorted descending by priority score.
pub fn list_physical_lan_ipv4s() -> Vec<LanInterface> {
    #[cfg(target_os = "windows")]
    {
        let win = list_windows_physical_lan_ipv4s();
        if !win.is_empty() {
            return win;
        }
    }
    #[cfg(unix)]
    {
        let unix = list_unix_physical_lan_ipv4s();
        if !unix.is_empty() {
            return unix;
        }
    }
    fallback_udp_probe_lan_ipv4s()
}

/// Returns the highest-priority physical LAN IPv4 address (or `"127.0.0.1"` if offline).
pub fn preferred_lan_ipv4() -> String {
    list_physical_lan_ipv4s()
        .into_iter()
        .next()
        .map(|iface| iface.ip)
        .unwrap_or_else(|| "127.0.0.1".to_string())
}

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

pub(crate) fn is_lan_peer_ip(ip: IpAddr, allow_loopback: bool) -> bool {
    match ip {
        IpAddr::V4(v4) => is_rfc1918_lan_v4(v4) || (allow_loopback && v4.is_loopback()),
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                is_rfc1918_lan_v4(mapped) || (allow_loopback && mapped.is_loopback())
            } else {
                v6.is_unique_local() || (allow_loopback && v6.is_loopback())
            }
        }
    }
}

pub(crate) fn local_ip(ip: IpAddr) -> bool {
    // Reject link-local (169.254.0.0/16, fe80::/10) everywhere; loopback is only
    // permitted in unit tests and strictly forbidden in production builds.
    is_lan_peer_ip(ip, cfg!(test))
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

    #[test]
    fn lan_interface_filters_virtual_adapters_and_detects_physical_nics() {
        assert!(super::is_virtual_adapter_name("vEthernet (WSL (Hyper-V firewall))"));
        assert!(super::is_virtual_adapter_name("Mihomo"));
        assert!(super::is_virtual_adapter_name("Clash Meta Tunnel"));
        assert!(super::is_virtual_adapter_name("Wintun Userspace Tunnel"));
        assert!(super::is_virtual_adapter_name("Tailscale"));
        assert!(super::is_virtual_adapter_name("TAP-Windows Adapter V9"));
        assert!(super::is_virtual_adapter_name("sing-box tun0"));
        assert!(super::is_virtual_adapter_name("Bluetooth Network Connection"));
        assert!(super::is_virtual_adapter_name("WAN Miniport (IP)"));

        assert!(!super::is_virtual_adapter_name("WLAN"));
        assert!(!super::is_virtual_adapter_name("Intel(R) Wi-Fi 6 AX201 160MHz"));
        assert!(!super::is_virtual_adapter_name("Realtek PCIe GbE Family Controller"));
        assert!(!super::is_virtual_adapter_name("Realtek USB GbE Family NDIS Miniport"));
        assert!(!super::is_virtual_adapter_name("以太网"));

        // Verify Unix (Android/iOS/macOS/Linux) NIC classifier skips VPN/cellular and scores Wi-Fi/Ethernet
        assert_eq!(super::classify_unix_iface("en0"), Some(("wifi", 100)));
        assert_eq!(super::classify_unix_iface("wlan0"), Some(("wifi", 100)));
        assert_eq!(super::classify_unix_iface("wlp3s0"), Some(("wifi", 100)));
        assert_eq!(super::classify_unix_iface("eth0"), Some(("ethernet", 90)));
        assert_eq!(super::classify_unix_iface("en5"), Some(("ethernet", 90)));
        assert_eq!(super::classify_unix_iface("utun3"), None);
        assert_eq!(super::classify_unix_iface("rmnet_data0"), None);
        assert_eq!(super::classify_unix_iface("pdp_ip0"), None);
        assert_eq!(super::classify_unix_iface("awdl0"), None);
        assert_eq!(super::classify_unix_iface("docker0"), None);
        assert_eq!(super::classify_unix_iface("wg0"), None);

        assert!(super::is_rfc1918_lan_v4(Ipv4Addr::new(192, 168, 1, 20)));
        assert!(super::is_rfc1918_lan_v4(Ipv4Addr::new(10, 0, 0, 5)));
        assert!(super::is_rfc1918_lan_v4(Ipv4Addr::new(172, 20, 10, 2)));
        assert!(!super::is_rfc1918_lan_v4(Ipv4Addr::new(198, 18, 0, 1)));
        assert!(!super::is_rfc1918_lan_v4(Ipv4Addr::new(169, 254, 1, 2)));
        assert!(!super::is_rfc1918_lan_v4(Ipv4Addr::new(127, 0, 0, 1)));

        let ifaces = super::list_physical_lan_ipv4s();
        eprintln!("[core-casting] detected physical LAN interfaces: {ifaces:?}");
        for iface in &ifaces {
            let parsed: Ipv4Addr = iface.ip.parse().expect("valid IPv4");
            assert!(super::is_rfc1918_lan_v4(parsed));
        }
    }

    #[tokio::test]
    async fn live_hls_cast_proxy_rewrites_absolute_urls_strips_fake_png_ts_and_serves_head() {
        // Upstream serves a master/media M3U8 plus a TS segment disguised with a PNG header.
        let mut fake_png_ts = Vec::with_capacity(64 + 188 * 3);
        fake_png_ts.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        fake_png_ts.resize(64, 0xAA);
        for pkt_idx in 0..3 {
            let mut pkt = [0u8; 188];
            pkt[0] = 0x47;
            pkt[1] = pkt_idx as u8;
            fake_png_ts.extend_from_slice(&pkt);
        }
        let seg_bytes = fake_png_ts.clone();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_addr = listener.local_addr().unwrap();
        let app = Router::new()
            .route(
                "/vod/index.m3u8",
                get(|| async {
                    (
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")],
                        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\nseg0.png\n#EXT-X-ENDLIST\n",
                    )
                }),
            )
            .route(
                "/vod/seg0.png",
                get(move || {
                    let body = seg_bytes.clone();
                    async move {
                        (
                            StatusCode::OK,
                            [(header::CONTENT_TYPE, "image/png")],
                            body,
                        )
                    }
                }),
            );
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let proxy = LocalCastProxy::start(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .await
            .unwrap();
        let candidate = StreamCandidate {
            id: "hls-1".into(),
            source_id: "vod".into(),
            source_kind: SourceKind::StremioAddon,
            label: "HLS Test".into(),
            url: format!("http://{upstream_addr}/vod/index.m3u8"),
            headers: BTreeMap::new(),
            specs: MediaSpecs::default(),
            subtitles: vec![],
            danmaku: None,
            skip_segments: vec![],
            measured_ttfb_ms: None,
        };
        let (_token, hls_url) = proxy.register_hls_session("127.0.0.1", candidate, true);
        assert!(hls_url.contains(".m3u8"), "HLS cast URL must include .m3u8 extension: {hls_url}");

        let client = reqwest::Client::new();
        let head_resp = client.head(&hls_url).send().await.unwrap();
        assert_eq!(head_resp.status().as_u16(), 200);
        assert_eq!(
            head_resp.headers().get(header::CONTENT_TYPE).unwrap().to_str().unwrap(),
            "application/vnd.apple.mpegurl"
        );

        let manifest = client.get(&hls_url).send().await.unwrap().text().await.unwrap();
        let seg_line = manifest
            .lines()
            .find(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .expect("rewritten segment line");
        assert!(
            seg_line.starts_with("http://127.0.0.1:"),
            "HLS cast proxy must rewrite segments to absolute URLs, got: {seg_line}"
        );

        let seg_resp = client.get(seg_line).send().await.unwrap();
        assert_eq!(seg_resp.status().as_u16(), 200);
        assert_eq!(
            seg_resp.headers().get(header::CONTENT_TYPE).unwrap().to_str().unwrap(),
            "video/mp2t"
        );
        let cleaned = seg_resp.bytes().await.unwrap();
        assert_eq!(cleaned.len(), 188 * 3);
        assert_eq!(cleaned[0], 0x47);
        assert_eq!(cleaned[188], 0x47);
        assert_eq!(cleaned[376], 0x47);
    }

    #[tokio::test]
    async fn live_lan_handoff_udp_beacon_responds_to_discovery_probe() {
        use super::handoff::{
            discover_lan_peers_on_port, LanHandoffServer, LanPeerAnnouncement,
        };
        use core_domain::PlatformOs;

        let server = LanHandoffServer::start_with_beacon_port(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            LanPeerAnnouncement {
                device_id: "peer-beacon-test".into(),
                name: "Living Room Biro".into(),
                os: PlatformOs::Windows,
                http_port: 0,
                supports_full_rtx_rife: false,
            },
            0,
        )
        .await
        .unwrap();
        let beacon_port = server.beacon_port().expect("UDP beacon must bind");
        let peers = discover_lan_peers_on_port(
            std::time::Duration::from_millis(600),
            beacon_port,
            true,
        )
        .await
        .unwrap();
        let found = peers
            .iter()
            .find(|p| p.id == "peer-beacon-test")
            .expect("peer should respond over UDP beacon");
        assert_eq!(found.name, "Living Room Biro");
        assert!(found.endpoint.ends_with(&format!(":{}", server.local_addr().port())));
    }

    #[test]
    fn dlna_protocol_info_and_ssdp_mx_match_media_types() {
        use super::dlna::{build_ssdp_msearch_packet_with_mx, dlna_protocol_info};

        assert_eq!(
            dlna_protocol_info("http://192.168.1.5:18890/hls/abc.m3u8?raw=1"),
            "http-get:*:application/vnd.apple.mpegurl:*"
        );
        assert!(dlna_protocol_info("http://192.168.1.5:18890/stream/abc.mp4").contains("video/mp4"));
        assert!(dlna_protocol_info("http://192.168.1.5:18890/stream/abc.mkv").contains("video/x-matroska"));
        assert!(build_ssdp_msearch_packet_with_mx("ssdp:all", 1).contains("MX: 1\r\n"));
        assert!(build_ssdp_msearch_packet_with_mx("ssdp:all", 9).contains("MX: 5\r\n"));
        assert!(build_ssdp_msearch_packet_with_mx("upnp:rootdevice", 2).contains("USER-AGENT: Biro/1.0 UPnP/1.1\r\n"));
        let unicast = super::dlna::build_ssdp_unicast_msearch_packet(
            Ipv4Addr::new(192, 168, 43, 88),
            "upnp:rootdevice",
        );
        assert!(unicast.contains("HOST: 192.168.43.88:1900\r\n"));
        assert!(unicast.contains("ST: upnp:rootdevice\r\n"));
        let plain = super::dlna::build_set_uri_soap_plain("http://192.168.1.5:18890/stream/abc.mp4");
        assert!(plain.contains("<CurrentURIMetaData></CurrentURIMetaData>"));
    }

    #[tokio::test]
    async fn sec03_cast_hls_proxy_blocks_ssrf_arbitrary_url_header_leak_and_host_injection() {
        // Secret internal server that must NEVER be reached via cast proxy ?url= or M3U8 injection.
        let secret_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let secret_addr = secret_listener.local_addr().unwrap();
        let secret_app = Router::new().route(
            "/secret",
            get(|headers: HeaderMap| async move {
                let leaked = headers.get(header::AUTHORIZATION).is_some()
                    || headers.get(header::COOKIE).is_some();
                (
                    StatusCode::OK,
                    if leaked { "LEAKED_CRED" } else { "INTERNAL_SECRET" },
                )
            }),
        );
        tokio::spawn(async move {
            let _ = axum::serve(secret_listener, secret_app).await;
        });

        // Upstream HLS server serving a playlist that tries to pivot into secret_addr and metadata IP.
        let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_addr = upstream_listener.local_addr().unwrap();
        let playlist = format!(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\nhttp://{secret_addr}/secret\n#EXTINF:4.0,\nhttp://169.254.169.254/latest/meta-data/\n#EXT-X-ENDLIST\n"
        );
        let upstream_app = Router::new()
            .route(
                "/vod/index.m3u8",
                get(move || {
                    let body = playlist.clone();
                    async move {
                        (
                            StatusCode::OK,
                            [(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")],
                            body,
                        )
                    }
                }),
            )
            .route(
                "/redirect-to-secret",
                get(move || async move {
                    (
                        StatusCode::FOUND,
                        [(header::LOCATION, format!("http://{secret_addr}/secret"))],
                    )
                }),
            );
        tokio::spawn(async move {
            let _ = axum::serve(upstream_listener, upstream_app).await;
        });

        let proxy = LocalCastProxy::start(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .await
            .unwrap();
        let mut headers = BTreeMap::new();
        headers.insert("Authorization".into(), "Bearer super-secret".into());
        headers.insert("Cookie".into(), "sid=topsecret".into());
        let candidate = StreamCandidate {
            id: "hls-sec".into(),
            source_id: "vod".into(),
            source_kind: SourceKind::StremioAddon,
            label: "HLS Sec Test".into(),
            url: format!("http://{upstream_addr}/vod/index.m3u8"),
            headers: headers.clone(),
            specs: MediaSpecs::default(),
            subtitles: vec![],
            danmaku: None,
            skip_segments: vec![],
            measured_ttfb_ms: None,
        };
        let (token, hls_url) = proxy.register_hls_session("127.0.0.1", candidate, true);

        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        // 1. Direct arbitrary ?url= SSRF must return 403 Forbidden.
        let ssrf_url = format!(
            "http://127.0.0.1:{}/hls/{token}?url=http%3A%2F%2F{secret_addr}%2Fsecret",
            proxy.local_addr().port()
        );
        let ssrf_resp = client.get(&ssrf_url).send().await.unwrap();
        assert_eq!(ssrf_resp.status().as_u16(), 403);

        // 2. Spoofed Host header must NOT be reflected into rewritten M3U8, and cross-origin loopback/metadata URIs must be blocked.
        let manifest_resp = client
            .get(&hls_url)
            .header(header::HOST, "evil.attacker.invalid:18890")
            .send()
            .await
            .unwrap();
        assert_eq!(manifest_resp.status().as_u16(), 200);
        let manifest = manifest_resp.text().await.unwrap();
        assert!(!manifest.contains("evil.attacker.invalid"));
        assert!(!manifest.contains(&secret_addr.to_string()));
        assert!(!manifest.contains("169.254.169.254"));
        assert!(manifest.contains("?url=blocked"));

        // 3. Upstream 302 redirect into a different loopback service must be blocked with 403.
        let redir_cand = StreamCandidate {
            id: "redir-sec".into(),
            source_id: "vod".into(),
            source_kind: SourceKind::StremioAddon,
            label: "Redirect Sec Test".into(),
            url: format!("http://{upstream_addr}/redirect-to-secret"),
            headers,
            specs: MediaSpecs::default(),
            subtitles: vec![],
            danmaku: None,
            skip_segments: vec![],
            measured_ttfb_ms: None,
        };
        let (_tok2, redir_proxy_url) = proxy.register_session("127.0.0.1", redir_cand);
        let redir_resp = client.get(&redir_proxy_url).send().await.unwrap();
        assert_eq!(redir_resp.status().as_u16(), 403);
    }

    #[test]
    fn sec04_sec05_local_ip_and_handoff_reject_metadata_and_loopback_in_production() {
        // SEC-04: link-local (IMDS 169.254.169.254) is always rejected; loopback is rejected in prod mode.
        assert!(!super::is_lan_peer_ip(IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)), true));
        assert!(!super::is_lan_peer_ip(IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)), false));
        assert!(!super::is_lan_peer_ip(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), false));
        assert!(!super::is_lan_peer_ip(IpAddr::V4(Ipv4Addr::new(198, 18, 0, 1)), false));
        assert!(super::is_lan_peer_ip(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50)), false));
        assert!(!super::local_control_url("http://169.254.169.254/latest/meta-data/"));
        assert!(super::local_control_url("http://192.168.1.50:8096/avtransport"));

        // SEC-05: handoff payload URL must reject loopback, link-local, Fake-IP, and metadata domains.
        let mut p = super::handoff::HandoffPayload {
            protocol_version: 1,
            sender_device_id: "phone".into(),
            media_id: "m1".into(),
            episode_id: None,
            handoff_id: Some("h1".into()),
            title: "Test".into(),
            candidate: StreamCandidate {
                id: "s1".into(),
                source_id: "lan".into(),
                source_kind: SourceKind::Jellyfin,
                label: "4K".into(),
                url: "http://192.168.1.10:8096/stream.mp4".into(),
                headers: BTreeMap::new(),
                specs: MediaSpecs::default(),
                subtitles: vec![],
                danmaku: None,
                skip_segments: vec![],
                measured_ttfb_ms: None,
            },
            position_ms: 0,
            selected_audio_track: None,
            selected_subtitle_track: None,
        };
        assert!(super::handoff::is_valid_handoff_payload(&p));
        for bad_url in [
            "http://127.0.0.1:18789/api/user-state/export",
            "http://localhost:18789/api/health",
            "http://169.254.169.254/latest/meta-data/",
            "http://198.18.0.2/video.mp4",
            "http://metadata.google.internal/computeMetadata/v1/",
            "http://[::1]:18789/",
        ] {
            p.candidate.url = bad_url.into();
            assert!(
                !super::handoff::is_valid_handoff_payload(&p),
                "handoff must reject unsafe url: {bad_url}"
            );
        }
    }
}
