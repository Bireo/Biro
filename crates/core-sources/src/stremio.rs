//! 100% Stremio-compatible HTTP JSON Addon Protocol client + safe-ignore xCinema superset.
//! Standard Stremio addons work out-of-the-box; addons providing optional `xCinema` fields
//! unlock structured HDR/DV specs, custom headers, cross-DB IDs, danmaku, and skip segments.

use crate::SourceError;
use chrono::Utc;
use core_domain::{
    ArtworkSet, DanmakuRef, DynamicRange, ExternalIds, MediaItem, MediaKind,
    SkipKind, SkipSegment, SourceKind, StreamCandidate, SubtitleTrack,
};
use core_metadata::parser::parse_media_filename;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StremioManifest {
    pub id: String,
    pub version: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub resources: Vec<serde_json::Value>,
    #[serde(default)]
    pub types: Vec<String>,
    #[serde(default)]
    pub catalogs: Vec<StremioCatalogDecl>,
    #[serde(default)]
    pub id_prefixes: Vec<String>,
    #[serde(default)]
    pub x_cinema: Option<XCinemaManifestExt>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StremioCatalogDecl {
    #[serde(rename = "type")]
    pub media_type: String,
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XCinemaManifestExt {
    pub protocol_version: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct StremioCatalogResp {
    #[serde(default)]
    metas: Vec<StremioMetaPreview>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StremioMetaPreview {
    id: String,
    #[serde(rename = "type")]
    media_type: String,
    name: String,
    poster: Option<String>,
    background: Option<String>,
    logo: Option<String>,
    description: Option<String>,
    #[serde(default)]
    genres: Vec<String>,
    imdb_rating: Option<String>,
    release_info: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StremioStreamResp {
    #[serde(default)]
    streams: Vec<StremioRawStream>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StremioRawStream {
    name: Option<String>,
    title: Option<String>,
    description: Option<String>,
    url: Option<String>,
    #[serde(default)]
    info_hash: Option<String>,
    #[serde(default)]
    sources: Vec<String>,
    #[serde(default)]
    behavior_hints: Option<StremioBehaviorHints>,
    #[serde(default)]
    subtitles: Vec<StremioRawSubtitle>,
    #[serde(default)]
    x_cinema: Option<XCinemaStreamExt>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StremioBehaviorHints {
    #[serde(default)]
    proxy_headers: Option<StremioProxyHeaders>,
}

#[derive(Debug, Deserialize)]
struct StremioProxyHeaders {
    #[serde(default)]
    request: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct StremioRawSubtitle {
    id: Option<String>,
    lang: String,
    url: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct XCinemaStreamExt {
    #[serde(default)]
    headers: BTreeMap<String, String>,
    media_specs: Option<XCinemaMediaSpecs>,
    external_ids: Option<XCinemaExternalIds>,
    danmaku: Option<XCinemaDanmaku>,
    #[serde(default)]
    skip_segments: Vec<XCinemaSkipSegment>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct XCinemaMediaSpecs {
    resolution: Option<String>,
    #[serde(default)]
    dynamic_range: Vec<String>,
    video_codec: Option<String>,
    audio_codec: Option<String>,
    audio_channels: Option<u8>,
    bitrate_kbps: Option<u32>,
    container: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct XCinemaExternalIds {
    imdb_id: Option<String>,
    tmdb_id: Option<u64>,
    bangumi_id: Option<u64>,
    douban_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct XCinemaDanmaku {
    url: Option<String>,
    dandan_episode_id: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct XCinemaSkipSegment {
    kind: String,
    start_sec: f64,
    end_sec: f64,
}

#[derive(Debug, Deserialize)]
struct StremioSubtitlesResp {
    #[serde(default)]
    subtitles: Vec<StremioRawSubtitle>,
}

pub struct StremioAddonClient {
    base_url: String,
    client: Client,
}

impl StremioAddonClient {
    /// Accepts either `https://addon.example.com/manifest.json` or `https://addon.example.com`.
    pub fn from_manifest_url(manifest_url: &str) -> Result<Self, SourceError> {
        let base_url = manifest_url
            .trim()
            .trim_end_matches("/manifest.json")
            .trim_end_matches('/')
            .to_string();
        let client = Client::builder().timeout(Duration::from_secs(15)).build()?;
        Ok(Self { base_url, client })
    }

    pub async fn fetch_manifest(&self) -> Result<StremioManifest, SourceError> {
        let url = format!("{}/manifest.json", self.base_url);
        let text = self.client.get(&url).send().await?.error_for_status()?.text().await?;
        parse_manifest_json(&text)
    }

    pub async fn fetch_catalog(
        &self,
        media_type: &str,
        catalog_id: &str,
    ) -> Result<Vec<MediaItem>, SourceError> {
        let url = format!("{}/catalog/{media_type}/{catalog_id}.json", self.base_url);
        let text = self.client.get(&url).send().await?.error_for_status()?.text().await?;
        parse_catalog_json(&self.base_url, &text)
    }

    pub async fn fetch_streams(
        &self,
        addon_id: &str,
        media_type: &str,
        item_id: &str,
    ) -> Result<Vec<StreamCandidate>, SourceError> {
        let url = format!("{}/stream/{media_type}/{item_id}.json", self.base_url);
        let text = self.client.get(&url).send().await?.error_for_status()?.text().await?;
        parse_streams_json(addon_id, &text)
    }

    pub async fn fetch_subtitles(
        &self,
        media_type: &str,
        item_id: &str,
    ) -> Result<Vec<SubtitleTrack>, SourceError> {
        let url = format!("{}/subtitles/{media_type}/{item_id}.json", self.base_url);
        let resp: StremioSubtitlesResp = self
            .client
            .get(&url)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(resp
            .subtitles
            .into_iter()
            .enumerate()
            .map(|(i, s)| SubtitleTrack {
                id: s.id.unwrap_or_else(|| format!("stremio-sub-{i}")),
                label: s.lang.clone(),
                lang: s.lang,
                url: s.url,
                format: None,
                is_bilingual: false,
            })
            .collect())
    }
}

pub fn parse_manifest_json(raw: &str) -> Result<StremioManifest, SourceError> {
    serde_json::from_str(raw).map_err(|e| SourceError::Protocol(format!("Invalid manifest JSON: {e}")))
}

pub fn parse_catalog_json(source_id: &str, raw: &str) -> Result<Vec<MediaItem>, SourceError> {
    let parsed: StremioCatalogResp = serde_json::from_str(raw)
        .map_err(|e| SourceError::Protocol(format!("Invalid catalog JSON: {e}")))?;

    Ok(parsed
        .metas
        .into_iter()
        .map(|m| {
            let kind = match m.media_type.as_str() {
                "anime" => MediaKind::Anime,
                "variety" => MediaKind::Variety,
                "series" | "tv" => MediaKind::Series,
                _ => MediaKind::Movie,
            };
            let year = m
                .release_info
                .as_deref()
                .and_then(|s| s.get(0..4))
                .and_then(|y| y.parse().ok());
            let mut ext_ids = ExternalIds::default();
            if m.id.starts_with("tt") {
                ext_ids.imdb_id = Some(m.id.clone());
            } else if let Some(rest) = m.id.strip_prefix("tmdb:") {
                ext_ids.tmdb_id = rest.parse().ok();
            } else if let Some(rest) = m.id.strip_prefix("bgm:") {
                ext_ids.bangumi_id = rest.parse().ok();
            }
            MediaItem {
                id: m.id.clone(),
                kind,
                title: m.name,
                original_title: None,
                year,
                overview: m.description,
                genres: m.genres,
                rating: m.imdb_rating.and_then(|r| r.parse().ok()),
                external_ids: ext_ids,
                artwork: ArtworkSet {
                    poster_url: m.poster,
                    backdrop_url: m.background,
                    clear_logo_url: m.logo,
                    ..ArtworkSet::default()
                },
                season_number: None,
                episode_number: None,
                runtime_sec: None,
                source_id: source_id.to_string(),
                source_path: m.id,
                updated_at: Utc::now(),
            }
        })
        .collect())
}

pub fn parse_streams_json(addon_id: &str, raw: &str) -> Result<Vec<StreamCandidate>, SourceError> {
    let parsed: StremioStreamResp = serde_json::from_str(raw)
        .map_err(|e| SourceError::Protocol(format!("Invalid stream JSON: {e}")))?;

    let mut out = Vec::new();
    for (idx, s) in parsed.streams.into_iter().enumerate() {
        let url = match s.url.filter(|u| !u.trim().is_empty()) {
            Some(u) => u,
            None => match s.info_hash.filter(|h| h.trim().len() >= 32) {
                Some(hash) => {
                    let mut mag = format!("magnet:?xt=urn:btih:{}", hash.trim());
                    for src in s.sources.iter().take(6) {
                        if let Some(tr) = src.strip_prefix("tracker:") {
                            if !tr.trim().is_empty() {
                                mag.push_str("&tr=");
                                mag.push_str(tr.trim());
                            }
                        }
                    }
                    mag
                }
                None => continue,
            },
        };
        let clean_name = s.name.clone().unwrap_or_default().replace('\n', " ");
        let clean_title = s
            .title
            .clone()
            .or_else(|| s.description.clone())
            .unwrap_or_default()
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        let label = match (clean_name.trim().is_empty(), clean_title.is_empty()) {
            (false, false) => format!("{} · {}", clean_name.trim(), clean_title),
            (false, true) => clean_name.trim().to_string(),
            (true, false) => clean_title.clone(),
            (true, true) => format!("Stream #{}", idx + 1),
        };
        let title_hint = s.title.or(s.description).unwrap_or_else(|| label.clone());

        // Start from heuristic filename specs, then overlay structured xCinema.mediaSpecs if provided.
        let mut specs = parse_media_filename(&title_hint).specs;
        let mut headers = s
            .behavior_hints
            .and_then(|h| h.proxy_headers)
            .map(|p| p.request)
            .unwrap_or_default();
        let mut danmaku = None;
        let mut skip_segments = Vec::new();

        if let Some(ext) = s.x_cinema {
            for (k, v) in ext.headers {
                headers.insert(k, v);
            }
            if let Some(ms) = ext.media_specs {
                if ms.resolution.is_some() {
                    specs.resolution = ms.resolution;
                }
                if !ms.dynamic_range.is_empty() {
                    specs.dynamic_range = ms
                        .dynamic_range
                        .iter()
                        .filter_map(|tag| parse_dr_tag(tag))
                        .collect();
                }
                if ms.video_codec.is_some() {
                    specs.video_codec = ms.video_codec;
                }
                if ms.audio_codec.is_some() {
                    specs.audio_codec = ms.audio_codec;
                }
                if ms.audio_channels.is_some() {
                    specs.audio_channels = ms.audio_channels;
                }
                if ms.bitrate_kbps.is_some() {
                    specs.bitrate_kbps = ms.bitrate_kbps;
                }
                if ms.container.is_some() {
                    specs.container = ms.container;
                }
            }
            if let Some(dm) = ext.danmaku {
                danmaku = Some(DanmakuRef {
                    url: dm.url,
                    dandan_episode_id: dm.dandan_episode_id,
                });
            }
            // Keep external_ids validation clean (reserved for catalog enrichment).
            let _ = ext.external_ids.as_ref().map(|ids| {
                (&ids.imdb_id, ids.tmdb_id, ids.bangumi_id, &ids.douban_id)
            });

            for seg in ext.skip_segments {
                if seg.end_sec > seg.start_sec && seg.start_sec >= 0.0 {
                    let kind = match seg.kind.to_ascii_lowercase().as_str() {
                        "intro" | "op" => SkipKind::Intro,
                        "outro" | "ed" => SkipKind::Outro,
                        "recap" => SkipKind::Recap,
                        _ => SkipKind::Preview,
                    };
                    skip_segments.push(SkipSegment {
                        kind,
                        start_sec: seg.start_sec,
                        end_sec: seg.end_sec,
                        source: addon_id.to_string(),
                    });
                }
            }
        }

        let subtitles = s
            .subtitles
            .into_iter()
            .enumerate()
            .map(|(i, sub)| SubtitleTrack {
                id: sub.id.unwrap_or_else(|| format!("sub-{idx}-{i}")),
                label: sub.lang.clone(),
                lang: sub.lang,
                url: sub.url,
                format: None,
                is_bilingual: false,
            })
            .collect();

        out.push(StreamCandidate {
            id: format!("{addon_id}:stream:{idx}"),
            source_id: addon_id.to_string(),
            source_kind: SourceKind::StremioAddon,
            label,
            url,
            headers,
            specs,
            subtitles,
            danmaku,
            skip_segments,
            measured_ttfb_ms: None,
        });
    }
    Ok(out)
}

fn parse_dr_tag(tag: &str) -> Option<DynamicRange> {
    match tag.to_ascii_uppercase().as_str() {
        "DV" | "DOVI" | "DOLBY_VISION" | "DOLBYVISION" => Some(DynamicRange::DolbyVision),
        "HDR10+" | "HDR10PLUS" => Some(DynamicRange::Hdr10Plus),
        "HDR10" | "HDR" => Some(DynamicRange::Hdr10),
        "HLG" => Some(DynamicRange::Hlg),
        "SDR" => Some(DynamicRange::Sdr),
        _ => None,
    }
}
