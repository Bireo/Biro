//! Pure-Rust DLNA / UPnP SSDP discovery and AVTransport SOAP controller.

use crate::{CastError, local_control_url};
use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::Duration;
use tokio::net::UdpSocket;

const SSDP_MULTICAST_ADDR: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 250);
const SSDP_PORT: u16 = 1900;
const AV_TRANSPORT_URN: &str = "urn:schemas-upnp-org:service:AVTransport:1";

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

/// Builds a standard SSDP M-SEARCH packet targeting UPnP AVTransport MediaRenderers.
pub fn build_ssdp_msearch_packet() -> String {
    format!(
        "M-SEARCH * HTTP/1.1\r\n\
         HOST: 239.255.255.250:1900\r\n\
         MAN: \"ssdp:discover\"\r\n\
         MX: 2\r\n\
         ST: {AV_TRANSPORT_URN}\r\n\r\n"
    )
}

/// Parses an SSDP HTTP-over-UDP discovery response, extracting `(USN, LOCATION)`.
pub fn parse_ssdp_response(raw: &str) -> Option<(String, String)> {
    let mut usn = None;
    let mut location = None;
    for line in raw.lines() {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "usn" {
                usn = Some(val);
            } else if key == "location" {
                location = Some(val);
            }
        }
    }
    Some((usn?, location?))
}

/// Sends SSDP multicast discovery packets on the LAN and collects unique MediaRenderer locations.
pub async fn discover_ssdp_locations(timeout: Duration) -> Result<Vec<(String, String)>, CastError> {
    let socket = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)).await?;
    let target = SocketAddrV4::new(SSDP_MULTICAST_ADDR, SSDP_PORT);
    let packet = build_ssdp_msearch_packet();
    socket.send_to(packet.as_bytes(), target).await?;

    let mut found = Vec::new();
    let mut buf = [0u8; 2048];
    let deadline = tokio::time::Instant::now() + timeout;

    while let Ok(Ok((n, _))) = tokio::time::timeout_at(deadline, socket.recv_from(&mut buf)).await {
        let text = String::from_utf8_lossy(&buf[..n]);
        if let Some(pair) = parse_ssdp_response(&text) {
            if !found.iter().any(|(_, loc)| loc == &pair.1) {
                found.push(pair);
            }
        }
    }
    Ok(found)
}

/// Builds a UPnP `SetAVTransportURI` SOAP envelope carrying the proxied media URL and title.
pub fn build_set_uri_soap(media_url: &str, title: &str) -> String {
    let esc_url = escape_xml(media_url);
    let esc_title = escape_xml(title);
    let didl = escape_xml(&format!(
        r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/"><item id="0" parentID="-1" restricted="1"><dc:title>{esc_title}</dc:title><upnp:class>object.item.videoItem</upnp:class><res protocolInfo="http-get:*:video/*:*">{esc_url}</res></item></DIDL-Lite>"#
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
        let resp = self
            .client
            .post(control_url)
            .header("Content-Type", "text/xml; charset=\"utf-8\"")
            .header("SOAPACTION", format!("\"{AV_TRANSPORT_URN}#{action}\""))
            .body(body)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        if has_soap_fault(&resp)? {
            return Err(CastError::Protocol("Renderer returned SOAP Fault".into()));
        }
        Ok(resp)
    }

    pub async fn cast_media(&self, control_url: &str, media_url: &str, title: &str) -> Result<(), CastError> {
        let set_body = build_set_uri_soap(media_url, title);
        self.send_soap(control_url, "SetAVTransportURI", set_body).await?;
        let play_body = build_simple_av_soap("Play", "<Speed>1</Speed>");
        self.send_soap(control_url, "Play", play_body).await?;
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
}

fn escape_xml(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
