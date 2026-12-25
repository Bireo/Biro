//! WebDAV (PROPFIND XML) and Alist/OpenList API media source clients.

use crate::local_smb::stable_id;
use crate::{MediaSource, SourceError};
use async_trait::async_trait;
use base64::Engine;
use chrono::Utc;
use core_domain::{ArtworkSet, ExternalIds, MediaItem, SourceKind, StreamCandidate};
use core_metadata::parser::{is_video_file, parse_media_filename};
use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::{Client, Method};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Duration;

// ======================== WebDAV Source ========================

pub struct WebDavSource {
    source_id: String,
    base_url: String,
    username: Option<String>,
    password: Option<String>,
    client: Client,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebDavEntry {
    pub href: String,
    pub is_collection: bool,
    pub content_length: Option<u64>,
}

impl WebDavSource {
    pub fn new(
        source_id: impl Into<String>,
        base_url: impl Into<String>,
        username: Option<String>,
        password: Option<String>,
    ) -> Result<Self, SourceError> {
        let client = Client::builder().timeout(Duration::from_secs(20)).build()?;
        Ok(Self {
            source_id: source_id.into(),
            base_url: base_url.into().trim_end_matches('/').to_string(),
            username,
            password,
            client,
        })
    }

    fn auth_header(&self) -> Option<String> {
        let user = self.username.as_ref()?;
        let pass = self.password.as_deref().unwrap_or("");
        let token = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"));
        Some(format!("Basic {token}"))
    }

    pub async fn propfind_dir(&self, dir_url: &str) -> Result<Vec<WebDavEntry>, SourceError> {
        let method = Method::from_bytes(b"PROPFIND").expect("valid PROPFIND");
        let mut req = self
            .client
            .request(method, dir_url)
            .header("Depth", "1")
            .header("Content-Type", "application/xml; charset=utf-8")
            .body(r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getcontentlength/></d:prop></d:propfind>"#);
        if let Some(auth) = self.auth_header() {
            req = req.header("Authorization", auth);
        }
        let xml = req.send().await?.error_for_status()?.text().await?;
        parse_propfind_xml(&xml)
    }
}

/// Parses standard RFC 4918 WebDAV PROPFIND multistatus XML responses cleanly.
pub fn parse_propfind_xml(xml: &str) -> Result<Vec<WebDavEntry>, SourceError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut entries = Vec::new();
    let mut current_href: Option<String> = None;
    let mut is_collection = false;
    let mut content_length: Option<u64> = None;
    let mut current_tag = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let local = local_name(e.name().as_ref());
                if local == "response" {
                    current_href = None;
                    is_collection = false;
                    content_length = None;
                } else if local == "collection" {
                    is_collection = true;
                }
                current_tag = local;
            }
            Ok(Event::Empty(e)) => {
                if local_name(e.name().as_ref()) == "collection" {
                    is_collection = true;
                }
            }
            Ok(Event::Text(t)) => {
                let text = t.unescape().unwrap_or_default().to_string();
                match current_tag.as_str() {
                    "href" => current_href = Some(text),
                    "getcontentlength" => content_length = text.parse::<u64>().ok(),
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                if local_name(e.name().as_ref()) == "response" {
                    if let Some(href) = current_href.take() {
                        entries.push(WebDavEntry {
                            href,
                            is_collection,
                            content_length,
                        });
                    }
                }
                current_tag.clear();
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(SourceError::Xml(e.to_string())),
            _ => {}
        }
    }
    Ok(entries)
}

fn local_name(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    s.rsplit(':').next().unwrap_or(&s).to_ascii_lowercase()
}

#[async_trait]
impl MediaSource for WebDavSource {
    fn source_id(&self) -> &str {
        &self.source_id
    }

    fn kind(&self) -> SourceKind {
        SourceKind::WebDav
    }

    async fn scan_library(&self) -> Result<Vec<MediaItem>, SourceError> {
        let base = url::Url::parse(&self.base_url)
            .map_err(|e| SourceError::Config(e.to_string()))?;
        let entries = self.propfind_dir(&self.base_url).await?;
        let mut items = Vec::new();

        for entry in entries {
            if entry.is_collection || !is_video_file(&entry.href) {
                continue;
            }
            let full_url = base
                .join(&entry.href)
                .map(|u| u.to_string())
                .unwrap_or_else(|_| entry.href.clone());
            let decoded_name = entry.href.rsplit('/').next().unwrap_or(&entry.href);
            let parsed = parse_media_filename(decoded_name);
            items.push(MediaItem {
                id: stable_id(&self.source_id, &full_url),
                kind: parsed.inferred_kind,
                title: parsed.clean_title,
                original_title: None,
                year: parsed.year,
                overview: None,
                genres: Vec::new(),
                rating: None,
                external_ids: ExternalIds::default(),
                artwork: ArtworkSet::default(),
                season_number: parsed.season,
                episode_number: parsed.episode,
                runtime_sec: None,
                source_id: self.source_id.clone(),
                source_path: full_url,
                updated_at: Utc::now(),
            });
        }
        Ok(items)
    }

    async fn resolve_streams(&self, item: &MediaItem) -> Result<Vec<StreamCandidate>, SourceError> {
        let mut headers = BTreeMap::new();
        if let Some(auth) = self.auth_header() {
            headers.insert("Authorization".into(), auth);
        }
        let parsed = parse_media_filename(&item.source_path);
        Ok(vec![StreamCandidate {
            id: stable_id("webdav", &item.source_path),
            source_id: self.source_id.clone(),
            source_kind: SourceKind::WebDav,
            label: "WebDAV 直连".into(),
            url: item.source_path.clone(),
            headers,
            specs: parsed.specs,
            subtitles: Vec::new(),
            danmaku: None,
            skip_segments: Vec::new(),
            measured_ttfb_ms: None,
        }])
    }
}

// ======================== Alist / OpenList Source ========================

pub struct AlistSource {
    source_id: String,
    base_url: String,
    root_path: String,
    token: Option<String>,
    client: Client,
}

#[derive(Debug, Deserialize)]
struct AlistEnvelope<T> {
    code: i32,
    message: String,
    data: Option<T>,
}

#[derive(Debug, Deserialize)]
struct AlistListData {
    #[serde(default)]
    content: Option<Vec<AlistFileItem>>,
}

#[derive(Debug, Deserialize)]
struct AlistFileItem {
    name: String,
    is_dir: bool,
}

#[derive(Debug, Deserialize)]
struct AlistGetData {
    raw_url: String,
    #[serde(default)]
    header: Option<BTreeMap<String, String>>,
}

impl AlistSource {
    pub fn new(
        source_id: impl Into<String>,
        base_url: impl Into<String>,
        root_path: impl Into<String>,
        token: Option<String>,
    ) -> Result<Self, SourceError> {
        let client = Client::builder().timeout(Duration::from_secs(20)).build()?;
        Ok(Self {
            source_id: source_id.into(),
            base_url: base_url.into().trim_end_matches('/').to_string(),
            root_path: root_path.into(),
            token,
            client,
        })
    }
}

#[async_trait]
impl MediaSource for AlistSource {
    fn source_id(&self) -> &str {
        &self.source_id
    }

    fn kind(&self) -> SourceKind {
        SourceKind::Alist
    }

    async fn scan_library(&self) -> Result<Vec<MediaItem>, SourceError> {
        let url = format!("{}/api/fs/list", self.base_url);
        let mut req = self.client.post(&url).json(&serde_json::json!({
            "path": self.root_path,
            "page": 1,
            "per_page": 200,
            "refresh": false
        }));
        if let Some(tok) = &self.token {
            req = req.header("Authorization", tok);
        }
        let env: AlistEnvelope<AlistListData> = req.send().await?.error_for_status()?.json().await?;
        if env.code != 200 {
            return Err(SourceError::Protocol(format!("Alist error {}: {}", env.code, env.message)));
        }
        let files = env.data.and_then(|d| d.content).unwrap_or_default();
        let mut items = Vec::new();
        for f in files {
            if f.is_dir || !is_video_file(&f.name) {
                continue;
            }
            let full_path = format!("{}/{}", self.root_path.trim_end_matches('/'), f.name);
            let parsed = parse_media_filename(&f.name);
            items.push(MediaItem {
                id: stable_id(&self.source_id, &full_path),
                kind: parsed.inferred_kind,
                title: parsed.clean_title,
                original_title: None,
                year: parsed.year,
                overview: None,
                genres: Vec::new(),
                rating: None,
                external_ids: ExternalIds::default(),
                artwork: ArtworkSet::default(),
                season_number: parsed.season,
                episode_number: parsed.episode,
                runtime_sec: None,
                source_id: self.source_id.clone(),
                source_path: full_path,
                updated_at: Utc::now(),
            });
        }
        Ok(items)
    }

    async fn resolve_streams(&self, item: &MediaItem) -> Result<Vec<StreamCandidate>, SourceError> {
        let url = format!("{}/api/fs/get", self.base_url);
        let mut req = self.client.post(&url).json(&serde_json::json!({
            "path": item.source_path
        }));
        if let Some(tok) = &self.token {
            req = req.header("Authorization", tok);
        }
        let env: AlistEnvelope<AlistGetData> = req.send().await?.error_for_status()?.json().await?;
        let data = env
            .data
            .ok_or_else(|| SourceError::Protocol(format!("Alist /fs/get empty: {}", env.message)))?;
        let parsed = parse_media_filename(&item.source_path);
        Ok(vec![StreamCandidate {
            id: stable_id("alist", &item.source_path),
            source_id: self.source_id.clone(),
            source_kind: SourceKind::Alist,
            label: "Alist 云盘直链".into(),
            url: data.raw_url,
            headers: data.header.unwrap_or_default(),
            specs: parsed.specs,
            subtitles: Vec::new(),
            danmaku: None,
            skip_segments: Vec::new(),
            measured_ttfb_ms: None,
        }])
    }
}
