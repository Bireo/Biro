//! Pure-Rust DLNA / UPnP SSDP discovery and AVTransport SOAP controller.

use crate::{local_control_url, CastError};
use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashSet;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::Duration;
use tokio::net::UdpSocket;

const SSDP_MULTICAST_ADDR: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 250);
const SSDP_PORT: u16 = 1900;
const AV_TRANSPORT_URN: &str = "urn:schemas-upnp-org:service:AVTransport:1";
const MEDIA_RENDERER_URN: &str = "urn:schemas-upnp-org:device:MediaRenderer:1";
const UPNP_ROOT_DEVICE: &str = "upnp:rootdevice";
const SSDP_SEARCH_TARGETS: [&str; 4] = [
    AV_TRANSPORT_URN,
    MEDIA_RENDERER_URN,
    UPNP_ROOT_DEVICE,
    "ssdp:all",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DlnaDevice {
    pub usn: String,
    pub location: String,
    pub friendly_name: String,
    pub av_transport_control_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DlnaPositionInfo {
    pub rel_time_sec: u64,
    pub track_duration_sec: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsdpDiscoveryReport {
    pub locations: Vec<(String, String)>,
    pub interfaces_probed: usize,
    pub multicast_blocked: bool,
    pub send_errors: Vec<String>,
}

/// Builds a standard SSDP M-SEARCH packet for the given Search Target (`ST`) and `MX` wait seconds.
pub fn build_ssdp_msearch_packet_with_mx(st: &str, mx: u8) -> String {
    let clamped_mx = mx.clamp(1, 5);
    format!(
        "M-SEARCH * HTTP/1.1\r\n\
         HOST: 239.255.255.250:1900\r\n\
         MAN: \"ssdp:discover\"\r\n\
         MX: {clamped_mx}\r\n\
         ST: {st}\r\n\
         USER-AGENT: Biro/1.0 UPnP/1.1\r\n\r\n"
    )
}

/// Builds a UPnP 1.1 Unicast M-SEARCH packet targeting a specific LAN TV IP (`<ip>:1900`).
/// Unicast SSDP works on iOS without the restricted multicast entitlement and bypasses multicast-filtered routers.
pub fn build_ssdp_unicast_msearch_packet(target_ip: Ipv4Addr, st: &str) -> String {
    format!(
        "M-SEARCH * HTTP/1.1\r\n\
         HOST: {target_ip}:1900\r\n\
         MAN: \"ssdp:discover\"\r\n\
         ST: {st}\r\n\
         USER-AGENT: Biro/1.0 UPnP/1.1\r\n\r\n"
    )
}

/// Builds a standard SSDP M-SEARCH packet for the given Search Target (`ST`).
pub fn build_ssdp_msearch_packet_for(st: &str) -> String {
    build_ssdp_msearch_packet_with_mx(st, 2)
}

/// Builds a standard SSDP M-SEARCH packet targeting UPnP AVTransport MediaRenderers.
pub fn build_ssdp_msearch_packet() -> String {
    build_ssdp_msearch_packet_for(AV_TRANSPORT_URN)
}

/// Parses an SSDP HTTP-over-UDP discovery response, extracting `(USN, LOCATION)`.
/// Filters out non-HTTP and non-local locations for SSRF safety.
pub fn parse_ssdp_response(raw: &str) -> Option<(String, String)> {
    let mut usn = None;
    let mut location = None;
    for line in raw.lines() {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "usn" && !val.is_empty() {
                usn = Some(val);
            } else if key == "location" && !val.is_empty() {
                location = Some(val);
            }
        }
    }
    let loc = location?;
    if !local_control_url(&loc) {
        return None;
    }
    let usn = usn.unwrap_or_else(|| loc.clone());
    Some((usn, loc))
}

struct InterfaceDiscoveryOutcome {
    found: Vec<(String, String)>,
    multicast_blocked: bool,
    send_error: Option<String>,
}

fn is_multicast_permission_error(err: &std::io::Error) -> bool {
    if matches!(
        err.kind(),
        std::io::ErrorKind::PermissionDenied
            | std::io::ErrorKind::AddrNotAvailable
    ) {
        return true;
    }
    // POSIX EPERM = 1 (iOS without com.apple.developer.networking.multicast),
    // ENETUNREACH = 51 (macOS/iOS) / 101 (Linux), EHOSTUNREACH = 65 (macOS/iOS) / 113 (Linux),
    // EHOSTDOWN = 64 (macOS/iOS)
    matches!(err.raw_os_error(), Some(1 | 13 | 51 | 64 | 65 | 101 | 113 | 10013))
}

async fn discover_ssdp_on_interface(local_ip: Ipv4Addr, timeout: Duration) -> InterfaceDiscoveryOutcome {
    let Ok(sock) = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)) else {
        return InterfaceDiscoveryOutcome {
            found: Vec::new(),
            multicast_blocked: false,
            send_error: Some("failed to create UDP socket".into()),
        };
    };
    let _ = sock.set_reuse_address(true);
    if sock.set_nonblocking(true).is_err() {
        return InterfaceDiscoveryOutcome {
            found: Vec::new(),
            multicast_blocked: false,
            send_error: Some("failed to configure non-blocking UDP socket".into()),
        };
    }
    if let Err(e) = sock.bind(&SocketAddrV4::new(local_ip, 0).into()) {
        return InterfaceDiscoveryOutcome {
            found: Vec::new(),
            multicast_blocked: is_multicast_permission_error(&e),
            send_error: Some(format!("bind {local_ip}: {e}")),
        };
    }
    if !local_ip.is_unspecified() {
        let _ = sock.set_multicast_if_v4(&local_ip);
    }
    let _ = sock.set_multicast_ttl_v4(4);

    let std_sock: std::net::UdpSocket = sock.into();
    let Ok(socket) = UdpSocket::from_std(std_sock) else {
        return InterfaceDiscoveryOutcome {
            found: Vec::new(),
            multicast_blocked: false,
            send_error: Some("failed to adopt tokio UdpSocket".into()),
        };
    };

    let target = SocketAddrV4::new(SSDP_MULTICAST_ADDR, SSDP_PORT);
    // Keep UPnP MX <= listening window so compliant devices do not reply after socket closes.
    let mx: u8 = if timeout >= Duration::from_millis(2200) { 2 } else { 1 };
    let packets: Vec<String> = SSDP_SEARCH_TARGETS
        .iter()
        .map(|st| build_ssdp_msearch_packet_with_mx(st, mx))
        .collect();

    let mut multicast_blocked = false;
    let mut send_error: Option<String> = None;
    let mut sent_any = false;

    // Round 1 (0ms)
    for pkt in &packets {
        match socket.send_to(pkt.as_bytes(), target).await {
            Ok(_) => sent_any = true,
            Err(e) => {
                if is_multicast_permission_error(&e) {
                    multicast_blocked = true;
                }
                if send_error.is_none() {
                    send_error = Some(format!("{local_ip}: {e}"));
                }
            }
        }
    }

    if !sent_any && multicast_blocked {
        return InterfaceDiscoveryOutcome {
            found: Vec::new(),
            multicast_blocked: true,
            send_error,
        };
    }

    let now = tokio::time::Instant::now();
    let deadline = now + timeout;
    let round2_at = now + Duration::from_millis(300);
    let mut sent_round2 = timeout <= Duration::from_millis(350);

    let mut found: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut buf = [0u8; 4096];

    loop {
        let cur = tokio::time::Instant::now();
        if cur >= deadline {
            break;
        }
        if !sent_round2 && cur >= round2_at {
            sent_round2 = true;
            for pkt in &packets {
                let _ = socket.send_to(pkt.as_bytes(), target).await;
            }
        }
        let next_stop = if !sent_round2 && round2_at < deadline {
            round2_at
        } else {
            deadline
        };
        match tokio::time::timeout_at(next_stop, socket.recv_from(&mut buf)).await {
            Ok(Ok((n, _))) => {
                let text = String::from_utf8_lossy(&buf[..n]);
                if let Some((usn, loc)) = parse_ssdp_response(&text) {
                    let key = loc.to_ascii_lowercase();
                    if seen.insert(key) {
                        found.push((usn, loc));
                    }
                }
            }
            Ok(Err(e)) => {
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::Interrupted
                ) {
                    continue;
                }
                if is_multicast_permission_error(&e) {
                    multicast_blocked = true;
                }
                break;
            }
            Err(_) => {
                if !sent_round2 {
                    sent_round2 = true;
                    for pkt in &packets {
                        let _ = socket.send_to(pkt.as_bytes(), target).await;
                    }
                } else {
                    break;
                }
            }
        }
    }
    let is_empty = found.is_empty();
    InterfaceDiscoveryOutcome {
        found,
        multicast_blocked: multicast_blocked && is_empty,
        send_error: if is_empty { send_error } else { None },
    }
}

/// Probes specific LAN IPv4 addresses via UPnP Unicast SSDP (`<ip>:1900`).
/// Works even when multicast is blocked by hotel Wi-Fi or iOS sideloading entitlements.
pub async fn probe_ssdp_unicast(
    targets: &[Ipv4Addr],
    timeout: Duration,
) -> Vec<(String, String)> {
    let local_targets: Vec<Ipv4Addr> = targets
        .iter()
        .copied()
        .filter(|ip| crate::is_rfc1918_lan_v4(*ip))
        .collect();
    if local_targets.is_empty() {
        return Vec::new();
    }
    let Ok(socket) = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)).await else {
        return Vec::new();
    };
    const UNICAST_TARGETS: [&str; 3] = [AV_TRANSPORT_URN, MEDIA_RENDERER_URN, UPNP_ROOT_DEVICE];
    for &ip in &local_targets {
        let dest = SocketAddrV4::new(ip, SSDP_PORT);
        for st in UNICAST_TARGETS {
            let pkt = build_ssdp_unicast_msearch_packet(ip, st);
            let _ = socket.send_to(pkt.as_bytes(), dest).await;
        }
    }

    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut buf = [0u8; 4096];
    let deadline = tokio::time::Instant::now() + timeout;
    while let Ok(Ok((n, _))) = tokio::time::timeout_at(deadline, socket.recv_from(&mut buf)).await {
        let text = String::from_utf8_lossy(&buf[..n]);
        if let Some((usn, loc)) = parse_ssdp_response(&text) {
            let key = loc.to_ascii_lowercase();
            if seen.insert(key) {
                found.push((usn, loc));
            }
        }
    }
    found
}

/// Sends SSDP multicast discovery packets concurrently across all physical LAN IPv4 NICs
/// (plus wildcard `0.0.0.0` fallback) and optionally probes known LAN TV IPs via Unicast SSDP.
pub async fn discover_ssdp_with_hints(
    timeout: Duration,
    hint_ips: &[Ipv4Addr],
) -> Result<SsdpDiscoveryReport, CastError> {
    let mut bind_ips: Vec<Ipv4Addr> = crate::list_physical_lan_ipv4s()
        .into_iter()
        .filter_map(|iface| iface.ip.parse::<Ipv4Addr>().ok())
        .collect();
    if !bind_ips.contains(&Ipv4Addr::UNSPECIFIED) {
        bind_ips.push(Ipv4Addr::UNSPECIFIED);
    }
    let interfaces_probed = bind_ips.len();

    let multicast_fut = futures_util::future::join_all(
        bind_ips
            .into_iter()
            .map(|ip| discover_ssdp_on_interface(ip, timeout)),
    );
    let unicast_fut = probe_ssdp_unicast(hint_ips, timeout.min(Duration::from_millis(1200)));
    let (batches, unicast_found) = tokio::join!(multicast_fut, unicast_fut);

    let mut merged: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut any_blocked = false;
    let mut send_errors: Vec<String> = Vec::new();
    for (usn, loc) in unicast_found {
        let key = loc.to_ascii_lowercase();
        if seen.insert(key) {
            merged.push((usn, loc));
        }
    }
    for batch in batches {
        if batch.multicast_blocked {
            any_blocked = true;
        }
        if let Some(err) = batch.send_error {
            send_errors.push(err);
        }
        for (usn, loc) in batch.found {
            let key = loc.to_ascii_lowercase();
            if seen.insert(key) {
                merged.push((usn, loc));
            }
        }
    }
    Ok(SsdpDiscoveryReport {
        multicast_blocked: any_blocked && merged.is_empty(),
        interfaces_probed,
        send_errors,
        locations: merged,
    })
}

/// Sends SSDP multicast discovery packets concurrently across all physical LAN IPv4 NICs
/// and returns both discovered devices and diagnostic signals (such as iOS multicast EPERM).
pub async fn discover_ssdp_with_diagnostics(timeout: Duration) -> Result<SsdpDiscoveryReport, CastError> {
    discover_ssdp_with_hints(timeout, &[]).await
}

/// Sends SSDP multicast discovery packets concurrently across all physical LAN IPv4 NICs
/// (2 staggered rounds x 3 search targets) and collects unique `(USN, LOCATION)` pairs.
pub async fn discover_ssdp_locations(timeout: Duration) -> Result<Vec<(String, String)>, CastError> {
    Ok(discover_ssdp_with_diagnostics(timeout).await?.locations)
}

/// Parses a UPnP/DLNA device description XML document using `quick_xml` (namespace-agnostic,
/// case-insensitive, supporting `<URLBase>` and `<![CDATA[...]]>`) and returns
/// `(friendly_name, av_transport_control_url)`.
pub fn parse_device_description_xml(location: &str, xml: &str) -> (String, Option<String>) {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut friendly_name: Option<String> = None;
    let mut model_name: Option<String> = None;
    let mut url_base: Option<String> = None;
    let mut av_control_candidates: Vec<String> = Vec::new();

    let mut in_service = false;
    let mut cur_service_type = String::new();
    let mut cur_control_url = String::new();
    let mut current_tag = String::new();
    let mut tag_buf = String::new();

    let local_name = |raw: &[u8]| -> String {
        let s = String::from_utf8_lossy(raw);
        s.rsplit(':').next().unwrap_or("").to_ascii_lowercase()
    };

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag = local_name(e.name().as_ref());
                if tag == "service" {
                    in_service = true;
                    cur_service_type.clear();
                    cur_control_url.clear();
                }
                current_tag = tag;
                tag_buf.clear();
            }
            Ok(Event::Text(t)) => {
                if !current_tag.is_empty() {
                    if let Ok(unescaped) = t.unescape() {
                        tag_buf.push_str(&unescaped);
                    }
                }
            }
            Ok(Event::CData(c)) => {
                if !current_tag.is_empty() {
                    tag_buf.push_str(&String::from_utf8_lossy(c.as_ref()));
                }
            }
            Ok(Event::End(e)) => {
                let tag = local_name(e.name().as_ref());
                if tag == current_tag {
                    let val = tag_buf.trim().to_string();
                    if !val.is_empty() {
                        if in_service {
                            match tag.as_str() {
                                "servicetype" => cur_service_type = val,
                                "controlurl" => cur_control_url = val,
                                _ => {}
                            }
                        } else {
                            match tag.as_str() {
                                "friendlyname" if friendly_name.is_none() => {
                                    friendly_name = Some(val)
                                }
                                "modelname" if model_name.is_none() => model_name = Some(val),
                                "urlbase" if url_base.is_none() && local_control_url(&val) => {
                                    url_base = Some(val)
                                }
                                _ => {}
                            }
                        }
                    }
                }
                if tag == "service" {
                    if cur_service_type.to_ascii_lowercase().contains("avtransport")
                        && !cur_control_url.is_empty()
                    {
                        av_control_candidates.push(cur_control_url.clone());
                    }
                    in_service = false;
                    cur_service_type.clear();
                    cur_control_url.clear();
                }
                current_tag.clear();
                tag_buf.clear();
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }

    let base_for_join = url_base.as_deref().unwrap_or(location);
    let control_url = av_control_candidates.into_iter().find_map(|raw_ctrl| {
        let resolved = url::Url::parse(base_for_join)
            .ok()
            .and_then(|base| base.join(&raw_ctrl).ok())
            .or_else(|| {
                url::Url::parse(location)
                    .ok()
                    .and_then(|base| base.join(&raw_ctrl).ok())
            })
            .map(|u| u.to_string())
            .unwrap_or(raw_ctrl);
        local_control_url(&resolved).then_some(resolved)
    });

    let name = friendly_name
        .or(model_name)
        .unwrap_or_else(|| "DLNA 智能电视".to_string());
    (name, control_url)
}

pub fn dlna_protocol_info(media_url: &str) -> &'static str {
    let path = media_url.split('?').next().unwrap_or(media_url).to_ascii_lowercase();
    if path.ends_with(".m3u8") || path.contains("/hls/") {
        "http-get:*:application/vnd.apple.mpegurl:*"
    } else if path.ends_with(".mkv") {
        "http-get:*:video/x-matroska:DLNA.ORG_OP=01;DLNA.ORG_FLAGS=01700000000000000000000000000000"
    } else if path.ends_with(".ts") {
        "http-get:*:video/mp2t:DLNA.ORG_OP=01;DLNA.ORG_FLAGS=01700000000000000000000000000000"
    } else if path.ends_with(".webm") {
        "http-get:*:video/webm:DLNA.ORG_OP=01;DLNA.ORG_FLAGS=01700000000000000000000000000000"
    } else {
        "http-get:*:video/mp4:DLNA.ORG_OP=01;DLNA.ORG_FLAGS=01700000000000000000000000000000"
    }
}

/// Builds a UPnP `SetAVTransportURI` SOAP envelope with empty metadata (fallback for strict TVs rejecting DIDL-Lite).
pub fn build_set_uri_soap_plain(media_url: &str) -> String {
    let esc_url = escape_xml(media_url);
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
  <s:Body>
    <u:SetAVTransportURI xmlns:u="{AV_TRANSPORT_URN}">
      <InstanceID>0</InstanceID>
      <CurrentURI>{esc_url}</CurrentURI>
      <CurrentURIMetaData></CurrentURIMetaData>
    </u:SetAVTransportURI>
  </s:Body>
</s:Envelope>"#
    )
}

/// Builds a UPnP `SetAVTransportURI` SOAP envelope carrying the proxied media URL and title.
pub fn build_set_uri_soap(media_url: &str, title: &str) -> String {
    let esc_url = escape_xml(media_url);
    let esc_title = escape_xml(title);
    let protocol_info = dlna_protocol_info(media_url);
    let didl = escape_xml(&format!(
        r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/"><item id="0" parentID="-1" restricted="1"><dc:title>{esc_title}</dc:title><upnp:class>object.item.videoItem</upnp:class><res protocolInfo="{protocol_info}">{esc_url}</res></item></DIDL-Lite>"#
    ));
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
  <s:Body>
    <u:SetAVTransportURI xmlns:u="{AV_TRANSPORT_URN}">
      <InstanceID>0</InstanceID>
      <CurrentURI>{esc_url}</CurrentURI>
      <CurrentURIMetaData>{didl}</CurrentURIMetaData>
    </u:SetAVTransportURI>
  </s:Body>
</s:Envelope>"#
    )
}

pub fn build_simple_av_soap(action: &str, inner_xml: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
  <s:Body>
    <u:{action} xmlns:u="{AV_TRANSPORT_URN}">
      <InstanceID>0</InstanceID>
      {inner_xml}
    </u:{action}>
  </s:Body>
</s:Envelope>"#
    )
}

/// Parses `GetPositionInfoResponse` SOAP XML to sync TV playback progress back to the app.
pub fn parse_position_info_soap(xml: &str) -> Result<DlnaPositionInfo, CastError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut tag = String::new();
    let mut rel_sec = None;
    let mut dur_sec = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                tag = String::from_utf8_lossy(e.name().as_ref())
                    .rsplit(':')
                    .next()
                    .unwrap_or_default()
                    .to_string();
            }
            Ok(Event::Text(t)) => {
                let txt = t.unescape().unwrap_or_default();
                if tag == "RelTime" {
                    rel_sec = parse_hms_checked(&txt);
                } else if tag == "TrackDuration" {
                    dur_sec = parse_hms_checked(&txt);
                }
            }
            Ok(Event::End(_)) => tag.clear(),
            Ok(Event::Eof) => break,
            Err(e) => return Err(CastError::Protocol(e.to_string())),
            _ => {}
        }
    }
    Ok(DlnaPositionInfo {
        rel_time_sec: rel_sec.ok_or_else(|| CastError::Protocol("Missing/invalid DLNA position".into()))?,
        track_duration_sec: dur_sec.unwrap_or(0),
    })
}

pub fn format_sec_to_hms(total_sec: u64) -> String {
    let h = total_sec / 3600;
    let m = (total_sec % 3600) / 60;
    let s = total_sec % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

fn parse_hms_checked(hms: &str) -> Option<u64> {
    let parts: Vec<u64> = hms.trim().split(':')
        .map(|p| p.split('.').next()?.parse::<u64>().ok())
        .collect::<Option<_>>()?;
    match parts.as_slice() {
        [h, m, s] if *m < 60 && *s < 60 => h.checked_mul(3600)?.checked_add(m.checked_mul(60)?)?.checked_add(*s),
        [m, s] if *s < 60 => m.checked_mul(60)?.checked_add(*s),
        _ => None,
    }
}

pub fn parse_hms_to_sec(hms: &str) -> u64 {
    parse_hms_checked(hms).unwrap_or(0)
}

pub fn parse_transport_state_soap(xml: &str) -> Result<String, CastError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut in_state = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.name();
                in_state = name.as_ref().rsplit(|ch| *ch == b':').next() == Some(b"CurrentTransportState");
            }
            Ok(Event::Text(text)) if in_state => {
                let value = text.unescape().map_err(|e| CastError::Protocol(e.to_string()))?.into_owned();
                return Ok(value);
            }
            Ok(Event::End(_)) => in_state = false,
            Ok(Event::Eof) => return Err(CastError::Protocol("Missing DLNA transport state".into())),
            Err(e) => return Err(CastError::Protocol(e.to_string())),
            _ => {}
        }
    }
}

fn has_soap_fault(xml: &str) -> Result<bool, CastError> {
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                let name = e.name();
                if name.as_ref().rsplit(|ch| *ch == b':').next() == Some(b"Fault") {
                    return Ok(true);
                }
            }
            Ok(Event::Eof) => return Ok(false),
            Err(e) => return Err(CastError::Protocol(e.to_string())),
            _ => {}
        }
    }
}

const MAX_DLNA_SOAP_BYTES: usize = 512 * 1024;

async fn read_bounded_soap_text(mut resp: reqwest::Response) -> Result<String, CastError> {
    if resp
        .content_length()
        .is_some_and(|len| len > MAX_DLNA_SOAP_BYTES as u64)
    {
        return Err(CastError::Protocol("DLNA SOAP response exceeded 512 KiB limit".into()));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if bytes.len().saturating_add(chunk.len()) > MAX_DLNA_SOAP_BYTES {
            return Err(CastError::Protocol("DLNA SOAP response exceeded 512 KiB limit".into()));
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes)
        .map_err(|_| CastError::Protocol("DLNA SOAP response is not valid UTF-8".into()))
}

pub struct DlnaController {
    client: Client,
}

impl DlnaController {
    pub fn new() -> Result<Self, CastError> {
        Ok(Self {
            client: Client::builder().timeout(Duration::from_secs(8))
                .redirect(reqwest::redirect::Policy::none()).no_proxy().build()?,
        })
    }

    async fn send_soap(&self, control_url: &str, action: &str, body: String) -> Result<String, CastError> {
        if !local_control_url(control_url) {
            return Err(CastError::Protocol("Renderer control URL is not a local numeric address".into()));
        }
        let raw_resp = self
            .client
            .post(control_url)
            .header("Content-Type", "text/xml; charset=\"utf-8\"")
            .header("SOAPACTION", format!("\"{AV_TRANSPORT_URN}#{action}\""))
            .body(body)
            .send()
            .await?
            .error_for_status()?;
        let resp = read_bounded_soap_text(raw_resp).await?;
        if has_soap_fault(&resp)? {
            return Err(CastError::Protocol("Renderer returned SOAP Fault".into()));
        }
        Ok(resp)
    }

    pub async fn cast_media(&self, control_url: &str, media_url: &str, title: &str) -> Result<(), CastError> {
        // Clear any stale renderer state first (prevents UPnP Error 701 Transition Not Allowed on Xiaomi/Konka/Lebo).
        let _ = self.stop(control_url).await;
        let set_body = build_set_uri_soap(media_url, title);
        if let Err(first_err) = self.send_soap(control_url, "SetAVTransportURI", set_body).await {
            // Some lightweight smart TV DMRs reject DIDL-Lite XML with SOAP 402/714; retry once with empty metadata.
            let plain_body = build_set_uri_soap_plain(media_url);
            if self.send_soap(control_url, "SetAVTransportURI", plain_body).await.is_err() {
                return Err(first_err);
            }
        }
        let play_body = build_simple_av_soap("Play", "<Speed>1</Speed>");
        if let Err(_) = self.send_soap(control_url, "Play", play_body.clone()).await {
            // Renderer may still be TRANSITIONING right after SetAVTransportURI; retry Play once after 350ms.
            tokio::time::sleep(Duration::from_millis(350)).await;
            self.send_soap(control_url, "Play", play_body).await?;
        }
        Ok(())
    }

    pub async fn play(&self, control_url: &str) -> Result<(), CastError> {
        self.send_soap(control_url, "Play", build_simple_av_soap("Play", "<Speed>1</Speed>")).await?;
        Ok(())
    }

    pub async fn pause(&self, control_url: &str) -> Result<(), CastError> {
        self.send_soap(control_url, "Pause", build_simple_av_soap("Pause", "")).await?;
        Ok(())
    }

    pub async fn stop(&self, control_url: &str) -> Result<(), CastError> {
        self.send_soap(control_url, "Stop", build_simple_av_soap("Stop", "")).await?;
        Ok(())
    }

    pub async fn get_transport_state(&self, control_url: &str) -> Result<String, CastError> {
        let xml = self.send_soap(control_url, "GetTransportInfo", build_simple_av_soap("GetTransportInfo", "")).await?;
        parse_transport_state_soap(&xml)
    }

    pub async fn seek(&self, control_url: &str, target_sec: u64) -> Result<(), CastError> {
        let hms = format_sec_to_hms(target_sec);
        let body = build_simple_av_soap("Seek", &format!("<Unit>REL_TIME</Unit><Target>{hms}</Target>"));
        self.send_soap(control_url, "Seek", body).await?;
        Ok(())
    }

    pub async fn get_position(&self, control_url: &str) -> Result<DlnaPositionInfo, CastError> {
        let body = build_simple_av_soap("GetPositionInfo", "");
        let xml = self.send_soap(control_url, "GetPositionInfo", body).await?;
        parse_position_info_soap(&xml)
    }
}

#[cfg(test)]
mod quality_tests {
    use super::*;
    #[test]
    fn transport_position_and_fault_contracts() {
        assert_eq!(parse_transport_state_soap("<r><CurrentTransportState>PLAYING</CurrentTransportState></r>").unwrap(), "PLAYING");
        assert!(parse_transport_state_soap("<r/>").is_err());
        assert!(parse_position_info_soap("<r><RelTime>NOT_IMPLEMENTED</RelTime></r>").is_err());
        assert!(has_soap_fault("<s:Envelope><s:Fault/></s:Envelope>").unwrap());
        assert!(local_control_url("http://192.168.1.2/avtransport"));
        assert!(!local_control_url("https://example.invalid/avtransport"));
        assert!(!local_control_url("http://name:secret@192.168.1.2/"));
    }

    #[test]
    fn parses_namespaced_dlna_device_xml_and_rejects_non_local_ssdp() {
        let xml = r#"
        <u:root xmlns:u="urn:schemas-upnp-org:device-1-0">
          <u:device>
            <u:friendlyName>客厅 LG &amp; OLED</u:friendlyName>
            <u:serviceList>
              <u:service>
                <u:serviceType>urn:schemas-upnp-org:service:RenderingControl:1</u:serviceType>
                <u:controlURL>/upnp/control/RenderingControl1</u:controlURL>
              </u:service>
              <u:service>
                <u:serviceType>urn:schemas-upnp-org:service:AVTransport:1</u:serviceType>
                <u:controlURL>/upnp/control/AVTransport1</u:controlURL>
              </u:service>
            </u:serviceList>
          </u:device>
        </u:root>"#;
        let (name, ctrl) = parse_device_description_xml("http://192.168.1.88:49152/desc.xml", xml);
        assert_eq!(name, "客厅 LG & OLED");
        assert_eq!(
            ctrl.as_deref(),
            Some("http://192.168.1.88:49152/upnp/control/AVTransport1")
        );

        // Router/non-renderer XML without AVTransport yields None control_url
        let router_xml = r#"<root><device><friendlyName>Router</friendlyName></device></root>"#;
        let (rname, rctrl) = parse_device_description_xml("http://192.168.1.1:5000/rootDesc.xml", router_xml);
        assert_eq!(rname, "Router");
        assert!(rctrl.is_none());

        // Non-local SSDP location must be rejected
        let bad_ssdp = "HTTP/1.1 200 OK\r\nLOCATION: https://evil.example.com/desc.xml\r\nUSN: uuid:bad\r\n";
        assert!(parse_ssdp_response(bad_ssdp).is_none());
    }

    #[test]
    fn parses_urlbase_and_cdata_in_dlna_device_xml() {
        let xml = r#"
        <root xmlns="urn:schemas-upnp-org:device-1-0">
          <URLBase>http://192.168.1.99:49153/dlna/</URLBase>
          <device>
            <friendlyName><![CDATA[客厅小米电视 4K (主卧)]]></friendlyName>
            <serviceList>
              <service>
                <serviceType><![CDATA[urn:schemas-upnp-org:service:AVTransport:1]]></serviceType>
                <controlURL><![CDATA[avtransport/control]]></controlURL>
              </service>
            </serviceList>
          </device>
        </root>"#;
        let (name, ctrl) =
            parse_device_description_xml("http://192.168.1.99:49152/description.xml", xml);
        assert_eq!(name, "客厅小米电视 4K (主卧)");
        assert_eq!(
            ctrl.as_deref(),
            Some("http://192.168.1.99:49153/dlna/avtransport/control")
        );

        // Non-local URLBase must be ignored in favor of local SSDP location
        let bad_base_xml = r#"
        <root>
          <URLBase>https://evil.example.com/</URLBase>
          <device>
            <friendlyName>客厅<![CDATA[ 海信 ]]>电视</friendlyName>
            <serviceList>
              <service>
                <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
                <controlURL>/upnp/avt</controlURL>
              </service>
            </serviceList>
          </device>
        </root>"#;
        let (name2, ctrl2) =
            parse_device_description_xml("http://192.168.1.77:8080/desc.xml", bad_base_xml);
        assert_eq!(name2, "客厅 海信 电视");
        assert_eq!(
            ctrl2.as_deref(),
            Some("http://192.168.1.77:8080/upnp/avt")
        );
    }
}

fn escape_xml(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
