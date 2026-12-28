//! Jellyfin & Emby unified client supporting poster walls, direct streams,
//! and native bidirectional watch-progress / watched-status write-back.

use crate::{MediaSource, SourceError,ScanPolicy,ScanReport};
use crate::scan_policy::{Collector,Pager,PageStatus,numeric,fetch_readonly_page};
use serde_json::Value;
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
        let client = Client::builder().no_proxy().timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none()).build()?;
        let base_url=base_url.into().trim_end_matches('/').to_owned();
        let endpoint=url::Url::parse(&base_url).map_err(|_|SourceError::Config("invalid media server endpoint".into()))?;
        if !matches!(endpoint.scheme(),"http"|"https")||endpoint.host_str().is_none()||!endpoint.username().is_empty()||endpoint.password().is_some()||endpoint.query().is_some()||endpoint.fragment().is_some(){
            return Err(SourceError::Config("invalid media server endpoint".into()));
        }
        let user_id=user_id.into();
        if !safe_server_id(&user_id){return Err(SourceError::Config("invalid media server user id".into()))}
        let api_token=api_token.into();
        if api_token.is_empty()||api_token.len()>4096||api_token.chars().any(char::is_control){return Err(SourceError::Config("invalid media server token".into()))}
        Ok(Self {source_id:source_id.into(),flavor,base_url,user_id,api_token,client})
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

fn safe_server_id(id:&str)->bool{
 !id.is_empty()&&id.len()<=256&&id.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_'|b'.'))&&id!="."&&id!=".."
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

    async fn scan_library_report(&self,policy:ScanPolicy)->Result<ScanReport,SourceError>{
        let url=format!("{}/Users/{}/Items",self.base_url,self.user_id);
        let mut c=Collector::new(policy);let mut pager=Pager::new(500);
        loop{
            let Some(budget)=c.begin_page()else{break};
            let start=pager.offset.to_string();let limit=pager.size.to_string();
            let response=self.client.get(&url).timeout(budget)
                .header("X-Emby-Authorization",self.auth_header_value())
                .query(&[("Recursive","true"),("IncludeItemTypes","Movie,Series,Episode"),("Fields","Overview,Genres,ProviderIds,OriginalTitle"),
                    ("SortBy","SortName"),("SortOrder","Ascending"),("StartIndex",start.as_str()),("Limit",limit.as_str())])
                ;
            let bytes=match fetch_readonly_page(response,budget).await{Ok(b)=>b,Err(_)=>{c.issue("page_unavailable");break}};
            let data:Value=match serde_json::from_slice(&bytes){Ok(v)=>v,Err(_)=>{c.issue("invalid_page");break}};
            let Some(raw)=data.get("Items").and_then(Value::as_array)else{c.issue("invalid_page");break};
            if numeric(data.get("StartIndex")).is_some_and(|i|i!=pager.offset){c.issue("offset_mismatch");break;}
            let total=numeric(data.get("TotalRecordCount"));
            let status=pager.accept(raw,total,&mut c);
            if matches!(status,PageStatus::Invalid("repeated_page")|PageStatus::Invalid("premature_empty_page")){if let PageStatus::Invalid(reason)=status{c.issue(reason);}break}
            c.success();let count=c.count_raw(raw.len());
            for raw_item in raw.iter().take(count){
                let it:JfItem=match serde_json::from_value(raw_item.clone()){Ok(v)=>v,Err(_)=>{c.issue("invalid_entry");continue}};
                if !safe_server_id(&it.id)||it.name.trim().is_empty()||it.name.len()>4096||it.name.chars().any(char::is_control){c.issue("invalid_entry");continue;}
                let item={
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

                };
                if !c.add(item){return Ok(c.finish());}
            }
            if count<raw.len(){break}
            match status{PageStatus::More if c.raw_entries>=c.policy.max_entries=>{c.issue("entry_limit");break},PageStatus::More=>{},PageStatus::Done=>break,PageStatus::Invalid(reason)=>{c.issue(reason);break}}
        }
        Ok(c.finish())
    }

    async fn resolve_streams(&self, item: &MediaItem) -> Result<Vec<StreamCandidate>, SourceError> {
        if item.source_id!=self.source_id||!safe_server_id(&item.source_path){return Err(SourceError::Config("invalid media server item identity".into()));}
        let mut stream_url=url::Url::parse(&format!("{}/Videos/{}/stream",self.base_url,item.source_path))
            .map_err(|_|SourceError::Config("invalid media server stream URL".into()))?;
        stream_url.query_pairs_mut().append_pair("static","true").append_pair("api_key",&self.api_token);
        let stream_url=stream_url.to_string();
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
