//! Free legal metadata & danmaku API clients:
//! - TMDB API (movies, TV, variety, trending, posters/backdrops)
//! - Bangumi API (bgm.tv anime broadcast calendar & Chinese metadata)
//! - Fanart.tv API (high-res transparent ClearLogo artwork)
//! - Dandanplay Open Platform API (16MB partial MD5 hash + signed danmaku matching)
//! - Trakt API (watch history / scrobble helper)

use crate::MetadataError;
use base64::Engine;
use chrono::{DateTime, Utc};
use core_domain::{ArtworkSet, ExternalIds, MediaItem, MediaKind};
use md5::{Digest as Md5Digest, Md5};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

const DEFAULT_UA: &str = "PersonalCinemaCore/0.1 (Rust; https://localhost/personal-cinema)";

// ======================== TMDB Client ========================

pub struct TmdbClient {
    client: Client,
    api_key: String,
    language: String,
    base_url: String,
}

#[derive(Debug, Deserialize)]
struct TmdbPagedResponse {
    results: Vec<TmdbRawItem>,
}

#[derive(Debug, Deserialize)]
struct TmdbRawItem {
    id: u64,
    media_type: Option<String>,
    title: Option<String>,
    name: Option<String>,
    original_title: Option<String>,
    original_name: Option<String>,
    overview: Option<String>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    vote_average: Option<f32>,
    release_date: Option<String>,
    first_air_date: Option<String>,
    #[serde(default)]
    genre_ids: Vec<u32>,
}

impl TmdbClient {
    pub fn new(api_key: impl Into<String>, language: impl Into<String>) -> Result<Self, MetadataError> {
        let client = Client::builder()
            .user_agent(DEFAULT_UA)
            .timeout(Duration::from_secs(15))
            .build()?;
        Ok(Self {
            client,
            api_key: api_key.into(),
            language: language.into(),
            base_url: "https://api.themoviedb.org/3".into(),
        })
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    pub async fn search_multi(&self, query: &str) -> Result<Vec<MediaItem>, MetadataError> {
        let url = format!("{}/search/multi", self.base_url);
        let resp: TmdbPagedResponse = self
            .client
            .get(&url)
            .query(&[
                ("api_key", self.api_key.as_str()),
                ("language", self.language.as_str()),
                ("query", query),
                ("include_adult", "false"),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(resp.results.into_iter().map(tmdb_raw_to_media).collect())
    }

    pub async fn trending(&self, media_type: &str, window: &str) -> Result<Vec<MediaItem>, MetadataError> {
        let url = format!("{}/trending/{media_type}/{window}", self.base_url);
        let resp: TmdbPagedResponse = self
            .client
            .get(&url)
            .query(&[
                ("api_key", self.api_key.as_str()),
                ("language", self.language.as_str()),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(resp.results.into_iter().map(tmdb_raw_to_media).collect())
    }
}

fn tmdb_raw_to_media(raw: TmdbRawItem) -> MediaItem {
    let is_anime_genre = raw.genre_ids.contains(&16);
    let is_variety_genre = raw.genre_ids.contains(&10764) || raw.genre_ids.contains(&10767);
    let kind = if is_variety_genre {
        MediaKind::Variety
    } else if is_anime_genre {
        MediaKind::Anime
    } else if raw.media_type.as_deref() == Some("tv") || raw.name.is_some() {
        MediaKind::Series
    } else {
        MediaKind::Movie
    };

    let date_str = raw.release_date.or(raw.first_air_date);
    let year = date_str
        .as_deref()
        .and_then(|d| d.get(0..4))
        .and_then(|y| y.parse::<u16>().ok());

    MediaItem {
        id: format!("tmdb:{}", raw.id),
        kind,
        title: raw.title.or(raw.name).unwrap_or_else(|| "Untitled".into()),
        original_title: raw.original_title.or(raw.original_name),
        year,
        overview: raw.overview.filter(|s| !s.trim().is_empty()),
        genres: raw.genre_ids.iter().map(tmdb_genre_name).collect(),
        rating: raw.vote_average,
        external_ids: ExternalIds {
            tmdb_id: Some(raw.id),
            ..ExternalIds::default()
        },
        artwork: ArtworkSet {
            poster_url: raw
                .poster_path
                .map(|p| format!("https://image.tmdb.org/t/p/w500{p}")),
            backdrop_url: raw
                .backdrop_path
                .map(|p| format!("https://image.tmdb.org/t/p/w1280{p}")),
            ..ArtworkSet::default()
        },
        season_number: None,
        episode_number: None,
        runtime_sec: None,
        source_id: "discover:tmdb".into(),
        source_path: format!("tmdb://{}", raw.id),
        updated_at: Utc::now(),
    }
}

fn tmdb_genre_name(id: &u32) -> String {
    match *id {
        16 => "动画",
        18 => "剧情",
        28 => "动作",
        35 => "喜剧",
        80 => "犯罪",
        99 => "纪录片",
        878 => "科幻",
        10759 => "动作冒险",
        10764 => "真人秀",
        10765 => "科幻奇幻",
        10767 => "脱口秀",
        _ => "其他",
    }
    .to_string()
}

// ======================== Bangumi (bgm.tv) Client ========================

pub struct BangumiClient {
    client: Client,
    access_token: Option<String>,
    base_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BangumiCalendarDay {
    pub weekday_cn: String,
    pub weekday_id: u8,
    pub items: Vec<MediaItem>,
}

#[derive(Debug, Deserialize)]
struct BgmCalendarRaw {
    weekday: BgmWeekdayRaw,
    items: Vec<BgmSubjectRaw>,
}

#[derive(Debug, Deserialize)]
struct BgmWeekdayRaw {
    id: u8,
    cn: String,
}

#[derive(Debug, Deserialize)]
struct BgmSubjectRaw {
    id: u64,
    name: String,
    name_cn: Option<String>,
    summary: Option<String>,
    air_date: Option<String>,
    rating: Option<BgmRatingRaw>,
    images: Option<BgmImagesRaw>,
}

#[derive(Debug, Deserialize)]
struct BgmRatingRaw {
    score: Option<f32>,
}

#[derive(Debug, Deserialize)]
struct BgmImagesRaw {
    large: Option<String>,
    common: Option<String>,
}

impl BangumiClient {
    pub fn new(access_token: Option<String>) -> Result<Self, MetadataError> {
        let client = Client::builder()
            .user_agent(DEFAULT_UA)
            .timeout(Duration::from_secs(15))
            .build()?;
        Ok(Self {
            client,
            access_token,
            base_url: "https://api.bgm.tv".into(),
        })
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    /// Fetches the real-time weekly anime broadcast calendar (新番放送表).
    pub async fn fetch_calendar(&self) -> Result<Vec<BangumiCalendarDay>, MetadataError> {
        let url = format!("{}/calendar", self.base_url);
        let mut req = self.client.get(&url);
        if let Some(tok) = &self.access_token {
            req = req.bearer_auth(tok);
        }
        let raw: Vec<BgmCalendarRaw> = req.send().await?.error_for_status()?.json().await?;
        Ok(raw
            .into_iter()
            .map(|day| BangumiCalendarDay {
                weekday_cn: day.weekday.cn,
                weekday_id: day.weekday.id,
                items: day
                    .items
                    .into_iter()
                    .map(|s| {
                        let year = s
                            .air_date
                            .as_deref()
                            .and_then(|d| d.get(0..4))
                            .and_then(|y| y.parse().ok());
                        let title = s
                            .name_cn
                            .filter(|c| !c.trim().is_empty())
                            .unwrap_or_else(|| s.name.clone());
                        MediaItem {
                            id: format!("bgm:{}", s.id),
                            kind: MediaKind::Anime,
                            title,
                            original_title: Some(s.name),
                            year,
                            overview: s.summary.filter(|x| !x.trim().is_empty()),
                            genres: vec!["动画".into()],
                            rating: s.rating.and_then(|r| r.score),
                            external_ids: ExternalIds {
                                bangumi_id: Some(s.id),
                                ..ExternalIds::default()
                            },
                            artwork: ArtworkSet {
                                poster_url: s
                                    .images
                                    .and_then(|i| i.large.or(i.common)),
                                ..ArtworkSet::default()
                            },
                            season_number: None,
                            episode_number: None,
                            runtime_sec: None,
                            source_id: "discover:bangumi".into(),
                            source_path: format!("bgm://{}", s.id),
                            updated_at: Utc::now(),
                        }
                    })
                    .collect(),
            })
            .collect())
    }
}

// ======================== Fanart.tv Client (ClearLogo) ========================

pub struct FanartClient {
    client: Client,
    api_key: String,
    base_url: String,
}

#[derive(Debug, Deserialize)]
struct FanartAsset {
    url: String,
    lang: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FanartMovieResp {
    #[serde(default)]
    hdmovielogo: Vec<FanartAsset>,
    #[serde(default)]
    movielogo: Vec<FanartAsset>,
}

impl FanartClient {
    pub fn new(api_key: impl Into<String>) -> Result<Self, MetadataError> {
        let client = Client::builder()
            .user_agent(DEFAULT_UA)
            .timeout(Duration::from_secs(12))
            .build()?;
        Ok(Self {
            client,
            api_key: api_key.into(),
            base_url: "https://webservice.fanart.tv/v3".into(),
        })
    }

    pub async fn fetch_movie_clear_logo(&self, tmdb_id: u64) -> Result<Option<String>, MetadataError> {
        let url = format!("{}/movies/{tmdb_id}", self.base_url);
        let resp = self
            .client
            .get(&url)
            .query(&[("api_key", self.api_key.as_str())])
            .send()
            .await?;
        if !resp.status().is_success() {
            return Ok(None);
        }
        let parsed: FanartMovieResp = resp.json().await?;
        let pool = if !parsed.hdmovielogo.is_empty() {
            &parsed.hdmovielogo
        } else {
            &parsed.movielogo
        };
        // Prefer Chinese or English ClearLogo cleanly for Apple TV style hero banners.
        let picked = pool
            .iter()
            .find(|a| a.lang.as_deref() == Some("zh"))
            .or_else(|| pool.iter().find(|a| a.lang.as_deref() == Some("en")))
            .or_else(|| pool.first());
        Ok(picked.map(|a| a.url.clone()))
    }
}

// ======================== Dandanplay Danmaku Client ========================

pub struct DandanplayClient {
    client: Client,
    app_id: String,
    app_secret: String,
    base_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DanmakuComment {
    pub time_sec: f64,
    pub mode: u8,
    pub color_rgb: u32,
    pub text: String,
}

#[derive(Debug, Deserialize)]
struct DandanCommentResp {
    #[serde(default)]
    comments: Vec<DandanRawComment>,
}

#[derive(Debug, Deserialize)]
struct DandanRawComment {
    p: String,
    m: String,
}

impl DandanplayClient {
    pub fn new(app_id: impl Into<String>, app_secret: impl Into<String>) -> Result<Self, MetadataError> {
        let client = Client::builder()
            .user_agent(DEFAULT_UA)
            .timeout(Duration::from_secs(15))
            .build()?;
        Ok(Self {
            client,
            app_id: app_id.into(),
            app_secret: app_secret.into(),
            base_url: "https://api.dandanplay.net".into(),
        })
    }

    /// Computes Dandanplay's standard partial-file MD5 hash over the first 16 MiB.
    pub fn compute_first_16mb_md5(path: impl AsRef<Path>) -> Result<(String, u64), MetadataError> {
        const MAX_HASH_BYTES: u64 = 16 * 1024 * 1024;
        let mut file = std::fs::File::open(path)?;
        let file_size = file.metadata()?.len();
        let mut hasher = Md5::new();
        let mut remaining = file_size.min(MAX_HASH_BYTES) as usize;
        let mut buf = vec![0u8; 64 * 1024];

        while remaining > 0 {
            let to_read = remaining.min(buf.len());
            let n = file.read(&mut buf[..to_read])?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            remaining -= n;
        }
        Ok((hex::encode(hasher.finalize()), file_size))
    }

    /// Computes Dandanplay Open Platform cryptographic signature header:
    /// Base64(SHA256(AppId + Timestamp + ApiPath + AppSecret)).
    pub fn compute_signature(&self, api_path: &str, timestamp: i64) -> String {
        let raw = format!("{}{}{}{}", self.app_id, timestamp, api_path, self.app_secret);
        let digest = Sha256::digest(raw.as_bytes());
        base64::engine::general_purpose::STANDARD.encode(digest)
    }

    pub async fn fetch_comments(&self, episode_id: u64) -> Result<Vec<DanmakuComment>, MetadataError> {
        let path = format!("/api/v2/comment/{episode_id}");
        let ts = Utc::now().timestamp();
        let sig = self.compute_signature(&path, ts);
        let url = format!("{}{}", self.base_url, path);

        let resp: DandanCommentResp = self
            .client
            .get(&url)
            .query(&[("withRelated", "true")])
            .header("X-AppId", &self.app_id)
            .header("X-Timestamp", ts.to_string())
            .header("X-Signature", sig)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        Ok(resp
            .comments
            .into_iter()
            .filter_map(|c| parse_dandan_comment(&c.p, c.m))
            .collect())
    }
}

pub fn parse_dandan_comment(params_csv: &str, text: String) -> Option<DanmakuComment> {
    let mut parts = params_csv.split(',');
    let time_sec = parts.next()?.parse::<f64>().ok()?;
    let mode = parts.next()?.parse::<u8>().ok().unwrap_or(1);
    let color_rgb = parts.next()?.parse::<u32>().ok().unwrap_or(0xFFFFFF);
    Some(DanmakuComment {
        time_sec,
        mode,
        color_rgb,
        text,
    })
}

// ======================== Trakt Watch Sync Client ========================

pub struct TraktClient {
    client: Client,
    client_id: String,
    access_token: String,
    base_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraktScrobblePayload {
    pub tmdb_id: u64,
    pub is_episode: bool,
    pub progress_percent: f32,
    pub action: String, // "start" | "pause" | "stop"
    pub synced_at: DateTime<Utc>,
}

impl TraktClient {
    pub fn new(client_id: impl Into<String>, access_token: impl Into<String>) -> Result<Self, MetadataError> {
        let client = Client::builder()
            .user_agent(DEFAULT_UA)
            .timeout(Duration::from_secs(12))
            .build()?;
        Ok(Self {
            client,
            client_id: client_id.into(),
            access_token: access_token.into(),
            base_url: "https://api.trakt.tv".into(),
        })
    }

    pub async fn scrobble(&self, payload: &TraktScrobblePayload) -> Result<(), MetadataError> {
        let endpoint = match payload.action.as_str() {
            "start" => "start",
            "stop" => "stop",
            _ => "pause",
        };
        let url = format!("{}/scrobble/{endpoint}", self.base_url);
        let body = if payload.is_episode {
            serde_json::json!({
                "episode": { "ids": { "tmdb": payload.tmdb_id } },
                "progress": payload.progress_percent.clamp(0.0, 100.0)
            })
        } else {
            serde_json::json!({
                "movie": { "ids": { "tmdb": payload.tmdb_id } },
                "progress": payload.progress_percent.clamp(0.0, 100.0)
            })
        };
        self.client
            .post(&url)
            .header("trakt-api-version", "2")
            .header("trakt-api-key", &self.client_id)
            .bearer_auth(&self.access_token)
            .json(&body)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
}
