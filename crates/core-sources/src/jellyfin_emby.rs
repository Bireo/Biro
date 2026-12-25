//! Jellyfin & Emby unified client supporting poster walls, direct streams,
//! and native bidirectional watch-progress / watched-status write-back.

use crate::{MediaSource, SourceError};
use async_trait::async_trait;
use chrono::Utc;
use core_domain::{
    ArtworkSet, ExternalIds, MediaItem, MediaKind, MediaSpecs, SourceKind, StreamCandidate,
    WatchProgress,
};
use reqwest::Client;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaServerFlavor {
    Jellyfin,
    Emby,
}

pub struct JellyfinEmbySource {
    source_id: String,
    flavor: MediaServerFlavor,
    base_url: String,
    user_id: String,
    api_token: String,
    client: Client,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct JfItemsResp {
    #[serde(default)]
    items: Vec<JfItem>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct JfItem {
    id: String,
    name: String,
    #[serde(rename = "Type")]
    item_type: Option<String>,
    original_title: Option<String>,
    production_year: Option<u16>,
    overview: Option<String>,
    #[serde(default)]
    genres: Vec<String>,
    community_rating: Option<f32>,
    run_time_ticks: Option<u64>,
    parent_index_number: Option<u32>,
    index_number: Option<u32>,
    #[serde(default)]
    provider_ids: BTreeMap<String, String>,
}

impl JellyfinEmbySource {
    pub fn new(
        source_id: impl Into<String>,
        flavor: MediaServerFlavor,
        base_url: impl Into<String>,
        user_id: impl Into<String>,
        api_token: impl Into<String>,
    ) -> Result<Self, SourceError> {
        let client = Client::builder().timeout(Duration::from_secs(20)).build()?;
        Ok(Self {
            source_id: source_id.into(),
            flavor,
            base_url: base_url.into().trim_end_matches('/').to_string(),
            user_id: user_id.into(),
            api_token: api_token.into(),
            client,
        })
    }

    fn auth_header_value(&self) -> String {
        format!(
            r#"MediaBrowser Client="PersonalCinema", Device="RustCore", DeviceId="cinema-core", Version="0.1.0", Token="{}""#,
            self.api_token
        )
    }

    /// Reports live playback progress back to Jellyfin/Emby natively (ticks = ms * 10_000).
    pub async fn report_progress(&self, item_id: &str, progress: &WatchProgress, is_paused: bool) -> Result<(), SourceError> {
        let ticks = progress.position_ms.saturating_mul(10_000);
        let url = format!("{}/Sessions/Playing/Progress", self.base_url);
        self.client
            .post(&url)
            .header("X-Emby-Authorization", self.auth_header_value())
            .json(&serde_json::json!({
                "ItemId": item_id,
                "PositionTicks": ticks,
                "IsPaused": is_paused,
                "PlayMethod": "DirectStream"
            }))
            .send()
            .await?
            .error_for_status()?;

        if progress.completed {
            let played_url = format!("{}/Users/{}/PlayedItems/{}", self.base_url, self.user_id, item_id);
            self.client
                .post(&played_url)
                .header("X-Emby-Authorization", self.auth_header_value())
                .send()
                .await?
                .error_for_status()?;
        }
        Ok(())
    }

    /// Toggles user favorite flag natively on the Jellyfin/Emby server.
    pub async fn set_favorite(&self, item_id: &str, favorite: bool) -> Result<(), SourceError> {
        let url = format!(
            "{}/Users/{}/FavoriteItems/{}",
            self.base_url, self.user_id, item_id
        );
        let req = if favorite {
            self.client.post(&url)
        } else {
            self.client.delete(&url)
        };
        req.header("X-Emby-Authorization", self.auth_header_value())
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
}

#[async_trait]
impl MediaSource for JellyfinEmbySource {
    fn source_id(&self) -> &str {
        &self.source_id
    }

    fn kind(&self) -> SourceKind {
        match self.flavor {
            MediaServerFlavor::Jellyfin => SourceKind::Jellyfin,
            MediaServerFlavor::Emby => SourceKind::Emby,
        }
    }

    async fn scan_library(&self) -> Result<Vec<MediaItem>, SourceError> {
        let url = format!("{}/Users/{}/Items", self.base_url, self.user_id);
        let resp: JfItemsResp = self
            .client
            .get(&url)
            .header("X-Emby-Authorization", self.auth_header_value())
            .query(&[
                ("Recursive", "true"),
                ("IncludeItemTypes", "Movie,Series,Episode"),
                ("Fields", "Overview,Genres,ProviderIds,OriginalTitle"),
                ("Limit", "500"),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        Ok(resp
            .items
            .into_iter()
            .map(|it| {
                let is_anime = it.genres.iter().any(|g| g.eq_ignore_ascii_case("animation") || g.contains("动画"));
                let kind = if is_anime {
                    MediaKind::Anime
                } else {
                    match it.item_type.as_deref() {
                        Some("Series") | Some("Episode") => MediaKind::Series,
                        _ => MediaKind::Movie,
                    }
                };
                let external_ids = ExternalIds {
                    imdb_id: it.provider_ids.get("Imdb").cloned(),
                    tmdb_id: it.provider_ids.get("Tmdb").and_then(|s| s.parse().ok()),
                    bangumi_id: it.provider_ids.get("Bangumi").and_then(|s| s.parse().ok()),
                    ..ExternalIds::default()
                };
                let artwork = ArtworkSet {
                    poster_url: Some(format!("{}/Items/{}/Images/Primary?maxWidth=600&quality=90", self.base_url, it.id)),
                    backdrop_url: Some(format!("{}/Items/{}/Images/Backdrop?maxWidth=1920&quality=90", self.base_url, it.id)),
                    clear_logo_url: Some(format!("{}/Items/{}/Images/Logo", self.base_url, it.id)),
                    ..ArtworkSet::default()
                };
                MediaItem {
                    id: format!("{}:{}", self.source_id, it.id),
                    kind,
                    title: it.name,
                    original_title: it.original_title,
                    year: it.production_year,
                    overview: it.overview,
                    genres: it.genres,
                    rating: it.community_rating,
                    external_ids,
                    artwork,
                    season_number: it.parent_index_number,
                    episode_number: it.index_number,
                    runtime_sec: it.run_time_ticks.map(|t| t / 10_000_000),
                    source_id: self.source_id.clone(),
                    source_path: it.id,
                    updated_at: Utc::now(),
                }
            })
            .collect())
    }

    async fn resolve_streams(&self, item: &MediaItem) -> Result<Vec<StreamCandidate>, SourceError> {
        let stream_url = format!(
            "{}/Videos/{}/stream?static=true&api_key={}",
            self.base_url, item.source_path, self.api_token
        );
        let mut headers = BTreeMap::new();
        headers.insert("X-Emby-Authorization".into(), self.auth_header_value());

        let label = match self.flavor {
            MediaServerFlavor::Jellyfin => "Jellyfin 原画直连",
            MediaServerFlavor::Emby => "Emby 原画直连",
        };
        Ok(vec![StreamCandidate {
            id: format!("{}:stream:{}", self.source_id, item.source_path),
            source_id: self.source_id.clone(),
            source_kind: self.kind(),
            label: label.into(),
            url: stream_url,
            headers,
            specs: MediaSpecs::default(),
            subtitles: Vec::new(),
            danmaku: None,
            skip_segments: Vec::new(),
            measured_ttfb_ms: None,
        }])
    }
}
