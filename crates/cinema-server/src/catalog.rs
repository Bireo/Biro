//! Live Chinese-First Boutique Media Aggregator, Faceted Full-Catalog Engine & Personalized Recommender:
//! - Combines 10 live-benchmarked MacCMS v10 HD VOD stations + Chinese-first Douban Hot Charts + Bangumi Calendar
//! - Real-time paginated multi-source `/api/catalog` with sub-category routing (国漫/日漫/欧美动漫/国产剧/韩剧/日剧/美剧/动作/科幻/大陆综艺...)
//! - Hybrid Personalized Affinity + Multi-Source Consensus Heat recommendation engine (`/api/recommend`)
//! - Strict low-quality/camrip/NSFW rejection + cross-source title dedup + exact-title playback matching

use crate::vod::{self, AggregatedVodItem, SearchFilterStats, VodSourceConfig};
use crate::search_suggest::{ItemScope, SearchScope, SuggestEntry, SuggestError, SuggestIndex, SuggestResult};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex,RwLock};

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebMediaCard {
    pub id: String,
    pub kind: String, // movie | series | anime | variety
    #[serde(default)]
    pub sub_category: Option<String>, // 国漫 | 日漫 | 国产剧 | 韩剧 | 动作片 | 大陆综艺 ...
    #[serde(default)]
    pub region: Option<String>, // 中国大陆 | 中国港台 | 日本 | 韩国 | 欧美 | 其他
    #[serde(default)]
    pub heat_score: f32,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<String>,
    pub rating: Option<f32>,
    pub overview: String,
    pub genres: Vec<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub clear_logo_url: Option<String>,
    pub runtime: Option<String>,
    pub cast: Vec<String>,
    pub director: Vec<String>,
    pub awards: Option<String>,
    pub badges: Vec<String>,
    pub source_label: String,
    pub local_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebEpisode {
    pub id: String,
    pub season: u32,
    pub episode: u32,
    pub title: String,
    pub overview: String,
    pub thumbnail: Option<String>,
    pub released: Option<String>,
    #[serde(default)]
    pub streams: Vec<WebPlayableStream>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebPlayableStream {
    pub id: String,
    pub label: String,
    pub quality: String,
    pub url: String,
    pub format: String, // hls | mp4
    pub specs: Vec<String>,
    pub bitrate_label: String,
    pub source_kind: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebDetailResponse {
    pub item: WebMediaCard,
    pub episodes: Vec<WebEpisode>,
    pub streams: Vec<WebPlayableStream>,
    pub danmaku_samples: Vec<DanmakuSeed>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DanmakuSeed {
    pub time_sec: f64,
    pub text: String,
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalendarDayDto {
    pub weekday_id: u8,
    pub weekday_cn: String,
    pub items: Vec<WebMediaCard>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoverPayload {
    pub updated_at: String,
    pub hero: Vec<WebMediaCard>,
    pub hot_all: Vec<WebMediaCard>,
    pub movies: Vec<WebMediaCard>,
    pub series: Vec<WebMediaCard>,
    pub cn_anime: Vec<WebMediaCard>,
    pub jp_anime: Vec<WebMediaCard>,
    pub anime: Vec<WebMediaCard>,
    pub variety: Vec<WebMediaCard>,
    pub calendar: Vec<CalendarDayDto>,
    pub quality_stats: SearchFilterStats,
    #[serde(default)] pub sources_queried: usize,
    #[serde(default)] pub sources_succeeded: usize,
    #[serde(default)] pub stale: bool,
    #[serde(default)] pub source_status: String,
    #[serde(default)] pub source_revision: String,
    #[serde(default)] pub sources_checked: usize,
    #[serde(default)] pub sources_failed: usize,
    #[serde(default)] pub sources_deferred: usize,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CatalogQueryParams {
    pub kind: Option<String>,   // all | movie | series | anime | variety
    pub sub: Option<String>,    // 全部 | 国漫 | 日漫 | 国产剧 | 韩剧 | 动作片 ...
    pub region: Option<String>, // 全部 | 中国大陆 | 中国港台 | 日本 | 韩国 | 欧美 | 其他
    pub year: Option<String>,   // 全部 | 2026 | 2025 | 2024 | 2023 | 2020-2022 | 更早
    pub sort: Option<String>,   // hot | newest | rating
    pub page: Option<u32>,
    pub filter_low_quality: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CatalogPageResponse {
    pub items: Vec<WebMediaCard>,
    pub page: u32,
    pub has_more: bool,
    pub filtered_low_quality: usize,
    pub sources_queried: usize,
    #[serde(default)] pub sources_succeeded: usize,
    #[serde(default)] pub stale: bool,
    #[serde(default)] pub source_status: String,
    #[serde(default)] pub source_revision: String,
    #[serde(default)] pub sources_checked: usize,
    #[serde(default)] pub sources_failed: usize,
    #[serde(default)] pub sources_deferred: usize,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TasteProfileReq {
    pub kind_weights: HashMap<String, f32>,
    pub sub_weights: HashMap<String, f32>,
    pub genre_weights: HashMap<String, f32>,
    pub region_weights: HashMap<String, f32>,
    pub exclude_ids: Vec<String>,
    pub disliked_titles: Vec<String>,
    pub offset: usize,
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecommendResponse {
    pub items: Vec<WebMediaCard>,
    pub is_personalized: bool,
    pub reason_tags: Vec<String>,
    pub pool_size: usize,
}

#[derive(Clone)]
pub struct LiveCatalogCache {
    http: Client,
    ai_short: crate::ai_short_catalog::AiShortCatalog,
    vod_sources: Arc<RwLock<Vec<VodSourceConfig>>>,
    discover_cache: Arc<RwLock<Option<(Instant, bool, DiscoverPayload)>>>,
    catalog_page_cache: Arc<RwLock<HashMap<String, (Instant, CatalogPageResponse)>>>,
    discover_refresh: Arc<Mutex<()>>,
    catalog_refresh: Arc<RwLock<HashMap<String,Arc<Mutex<()>>>>>,
    vod_index: Arc<RwLock<HashMap<String, AggregatedVodItem>>>,
    item_index: Arc<RwLock<CatalogItemIndex>>,
    poster_fallbacks: Arc<RwLock<HashMap<String, Vec<String>>>>,
    enriched_vod_ids: Arc<RwLock<HashMap<String, Instant>>>,
    enriching_inflight: Arc<RwLock<HashSet<(String,u64)>>>,
    source_health: Arc<RwLock<HashMap<String, vod::SourceHealthRecord>>>,
    playback_source_health: Arc<RwLock<HashMap<String, vod::SourceHealthRecord>>>,
    vod_class_cache: Arc<RwLock<HashMap<String, (Instant, Vec<(String, String)>)>>>,
    revision_salt:Arc<String>,
}

/// Keep a bounded, pre-normalized title index beside the pre-existing detail cache.
#[derive(Default)]
struct CatalogItemIndex {
    cards: HashMap<String, WebMediaCard>,
    suggestions: SuggestIndex,
    generation: u64,
}
impl CatalogItemIndex {
    fn values(&self) -> std::collections::hash_map::Values<'_, String, WebMediaCard> { self.cards.values() }
    fn get(&self, id: &str) -> Option<&WebMediaCard> { self.cards.get(id) }
    fn invalidate_suggestions(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.suggestions.clear();
    }
    fn insert_at(&mut self, generation: u64, card: WebMediaCard, low_quality: Option<bool>) {
        // In-flight requests from removed/changed source configs may finish late. Never
        // repopulate suggestions from an old generation.
        if generation != self.generation { return; }
        upsert_suggestion_card(&mut self.suggestions, &card, ItemScope::Catalog, low_quality);
        self.cards.insert(card.id.clone(), card);
    }
}

fn all_lines_low_quality(agg: &AggregatedVodItem) -> bool {
    !agg.lines.is_empty() && agg.lines.iter().all(|l| {
        vod::is_low_quality_release(&l.remarks, &agg.card.title)
            || vod::is_low_quality_release(&l.quality, &agg.card.title)
    })
}

fn upsert_suggestion_card(index: &mut SuggestIndex, card: &WebMediaCard, scope: ItemScope, explicit_low_quality: Option<bool>) {
    let category = card.sub_category.as_deref().unwrap_or("");
    // Preserve catalog gate and never expose local filesystem or account-only metadata
    // through a new ambient partial-query endpoint. Existing explicit library search is unchanged.
    // Ordinary VOD forbids short dramas; dedicated AI cards already pass the separate admission gate.
    if card.local_path.is_some() || (scope == ItemScope::Catalog && vod::is_blocked_category(category, &card.title)) {
        index.remove(scope, &card.kind, &card.id);
        return;
    }
    let low_quality = vod::is_low_quality_release("", &card.title)
        || explicit_low_quality.unwrap_or_else(|| {
            card.badges.iter().take(8).any(|b| vod::is_low_quality_release(b, &card.title))
                || card.runtime.as_deref().is_some_and(|r| vod::is_low_quality_release(r, &card.title))
        });
    let entry = SuggestEntry {
        id: card.id.clone(), kind: card.kind.clone(), scope, title: card.title.clone(),
        year: card.year.clone(), sub_category: card.sub_category.clone(), source_label:Some(card.source_label.clone()),poster_url:card.poster_url.clone(),
        aliases: card.original_title.iter().cloned().collect(),
        trusted_pinyin: Vec::new(), canonical_identity: None,
        heat: card.heat_score, low_quality,
    };
    if !index.upsert(entry) { index.remove(scope, &card.kind, &card.id); }
}

/// Zero-latency in-memory cover backfill: fills missing posters from already-indexed Douban/Bangumi/VOD cards.
fn backfill_missing_posters(cards: &mut [WebMediaCard], index: &CatalogItemIndex) {
    if !cards.iter().any(|c| c.poster_url.is_none()) {
        return;
    }
    let mut best_by_key: HashMap<(String, String), (i32, String, Option<String>)> = HashMap::new();
    for c in index.values() {
        let Some(poster) = c.poster_url.as_deref().filter(|s| !s.is_empty()) else {
            continue;
        };
        let norm = vod::normalize_dedup_title(&c.title);
        if norm.is_empty() {
            continue;
        }
        let score = vod::poster_cdn_score(poster) + if c.backdrop_url.is_some() { 10 } else { 0 };
        let key = (c.kind.clone(), norm);
        let replace = best_by_key
            .get(&key)
            .map(|(cur, _, _)| score > *cur)
            .unwrap_or(true);
        if replace {
            best_by_key.insert(key, (score, poster.to_string(), c.backdrop_url.clone()));
        }
    }
    for card in cards.iter_mut() {
        if card.poster_url.is_some() {
            continue;
        }
        let norm = vod::normalize_dedup_title(&card.title);
        if let Some((_, poster, backdrop)) = best_by_key.get(&(card.kind.clone(), norm)) {
            card.poster_url = Some(poster.clone());
            if card.backdrop_url.is_none() {
                card.backdrop_url = backdrop.clone().or_else(|| Some(poster.clone()));
            }
        }
    }
}

fn record_agg_fallbacks(map: &mut HashMap<String, Vec<String>>, agg: &AggregatedVodItem) {
    if map.len() > 4000 {
        map.clear();
    }
    if let Some(primary) = agg.card.poster_url.as_deref() {
        if !agg.poster_fallbacks.is_empty() {
            let entry = map.entry(primary.to_string()).or_default();
            for fb in &agg.poster_fallbacks {
                if fb != primary && !entry.contains(fb) && entry.len() < 4 {
                    entry.push(fb.clone());
                }
            }
        }
    }
    if let (Some(bg), Some(poster)) = (agg.card.backdrop_url.as_deref(), agg.card.poster_url.as_deref()) {
        if bg != poster {
            let entry = map.entry(bg.to_string()).or_default();
            if !entry.contains(&poster.to_string()) {
                entry.insert(0, poster.to_string());
            }
            for fb in &agg.poster_fallbacks {
                if fb != bg && !entry.contains(fb) && entry.len() < 4 {
                    entry.push(fb.clone());
                }
            }
        }
    }
}

fn display_work_identity(card:&WebMediaCard)->String{
    if card.id.starts_with("vod:"){return card.id.clone();}
    let norm=vod::normalize_dedup_title(&card.title);
    let year=card.year.as_deref().and_then(|y|y.get(..4)).and_then(|y|y.parse::<u16>().ok()).filter(|y|(1900..=2100).contains(y));
    if let Some(y)=year{if !norm.is_empty()&&norm.len()<=128&&!norm.contains(':'){return format!("vod:{}:{}:y{}",card.kind,norm,y);}}
    card.id.clone()
}
fn canonical_vod_id(id:&str)->bool{
    id.strip_prefix("vod:").and_then(|rest|rest.rsplit_once(':')).is_some_and(|(_,suffix)|
      suffix.strip_prefix('y').is_some_and(|v|v.len()==4&&v.bytes().all(|b|b.is_ascii_digit()))||
      suffix.strip_prefix('p').is_some_and(|v|v.len()==64&&v.bytes().all(|b|b.is_ascii_hexdigit())))
}
fn recovery_match(base:&WebMediaCard,requested:&str,cards:&[WebMediaCard],index:&HashMap<String,AggregatedVodItem>,complete:bool)->Option<AggregatedVodItem>{
    if canonical_vod_id(requested){return cards.iter().find(|c|c.id==requested&&c.kind==base.kind).and_then(|c|index.get(&c.id)).cloned();}
    let norm=vod::normalize_dedup_title(&base.title);
    let legacy=requested.strip_prefix("vod:").and_then(|rest|rest.split_once(':')).map(|(_,v)|v);
    let year=base.year.as_deref().and_then(|y|y.get(..4));
    let is_editorial_card = requested.starts_with("db:") || requested.starts_with("bgm:");

    let mut matches=cards.iter().filter(|c|c.kind==base.kind&&(legacy.map(|v|vod::legacy_normalize_dedup_title(&c.title)==v).unwrap_or_else(||vod::normalize_dedup_title(&c.title)==norm))&&
      year.is_none_or(|y|c.year.as_deref().and_then(|s|s.get(..4))==Some(y))).filter_map(|c|index.get(&c.id)).collect::<Vec<_>>();
    matches.sort_by(|a,b|a.card.id.cmp(&b.card.id));matches.dedup_by(|a,b|a.card.id==b.card.id);
    if matches.len()==1&&(year.is_some()||complete||is_editorial_card){return Some(matches[0].clone());}

    // Editorial recommendation cards (Douban Hot `db:*` / Bangumi Calendar `bgm:*`) do not carry
    // a fixed year or provider-scoped VOD ID. Never discard valid playable streams just because
    // one slow source timed out (`complete == false`), multiple years exist, or Douban classified
    // an anime under `tv`/`series` while VOD stations tag it as `anime`.
    if is_editorial_card {
        let pick_best = |mut pool: Vec<&AggregatedVodItem>| -> Option<AggregatedVodItem> {
            pool.sort_by(|a, b| a.card.id.cmp(&b.card.id));
            pool.dedup_by(|a, b| a.card.id == b.card.id);
            pool.retain(|agg| !agg.lines.is_empty());
            pool.into_iter()
                .max_by(|a, b| {
                    let a_same_kind = a.card.kind == base.kind;
                    let b_same_kind = b.card.kind == base.kind;
                    let a_yr = a.card.year.as_deref().and_then(|y| y.get(..4)).and_then(|y| y.parse::<u16>().ok()).unwrap_or(0);
                    let b_yr = b.card.year.as_deref().and_then(|y| y.get(..4)).and_then(|y| y.parse::<u16>().ok()).unwrap_or(0);
                    a_same_kind.cmp(&b_same_kind)
                        .then_with(|| a_yr.cmp(&b_yr))
                        .then_with(|| a.lines.len().cmp(&b.lines.len()))
                        .then_with(|| b.card.id.cmp(&a.card.id))
                })
                .cloned()
        };
        if !matches.is_empty() {
            if let Some(best) = pick_best(matches) {
                return Some(best);
            }
        }
        // Fallback 1: exact normalized title across compatible kinds (e.g., Douban `series` <-> VOD `anime`)
        let cross_kind: Vec<&AggregatedVodItem> = cards
            .iter()
            .filter(|c| vod::normalize_dedup_title(&c.title) == norm && year.is_none_or(|y| c.year.as_deref().and_then(|s| s.get(..4)) == Some(y)))
            .filter_map(|c| index.get(&c.id))
            .collect();
        if let Some(best) = pick_best(cross_kind) {
            return Some(best);
        }
        // Fallback 2: stripped title match (e.g. season/subtitle differences)
        let stripped_norm = vod::normalize_dedup_title(&strip_deep_search_title(&base.title));
        if !stripped_norm.is_empty() && stripped_norm.chars().count() >= 2 {
            let fuzzy: Vec<&AggregatedVodItem> = cards
                .iter()
                .filter(|c| {
                    let cn = vod::normalize_dedup_title(&c.title);
                    let cs = vod::normalize_dedup_title(&strip_deep_search_title(&c.title));
                    cn == stripped_norm || cs == stripped_norm
                })
                .filter_map(|c| index.get(&c.id))
                .collect();
            if let Some(best) = pick_best(fuzzy) {
                return Some(best);
            }
        }
    }
    None
}

fn registered_health_source(sources:&[VodSourceConfig],raw:&str)->Option<String>{
    let normalized=vod::vod_line_base_id(raw);
    sources.iter().filter(|s|s.enabled&&(raw==s.id||normalized==s.id||
        raw.strip_prefix(s.id.as_str()).and_then(|tail|tail.strip_prefix(":g")).and_then(|tail|tail.split_once(":ep"))
            .is_some_and(|(group,ep)|group.len()==128&&group.bytes().all(|b|b.is_ascii_hexdigit())&&
                !ep.is_empty()&&ep.len()<=1024&&ep.len()%2==0&&ep.bytes().all(|b|b.is_ascii_hexdigit()))))
        .max_by_key(|s|s.id.len()).map(|s|s.id.clone())
}
fn update_runtime_health(rec:&mut vod::SourceHealthRecord,ok:bool,latency_ms:Option<u32>,base_seconds:u64){
    if ok{rec.wins=rec.wins.saturating_add(1).min(12);rec.fails=rec.fails.saturating_sub(1);rec.consecutive_fails=0;rec.cooldown_until=None;}
    else{rec.fails=rec.fails.saturating_add(1).min(12);rec.consecutive_fails=rec.consecutive_fails.saturating_add(1).min(20);
        if rec.consecutive_fails>=2{let delay=base_seconds.saturating_mul(1u64<<rec.consecutive_fails.saturating_sub(2).min(3)).min(120);rec.cooldown_until=Some(Instant::now()+Duration::from_secs(delay));}}
    if let Some(ms)=latency_ms.filter(|&v|v>0&&v<60_000){rec.ema_latency_ms=Some(rec.ema_latency_ms.map(|prev|((u64::from(prev)*7+u64::from(ms)*3)/10)as u32).unwrap_or(ms));}
}
fn runtime_health_json(record:Option<&vod::SourceHealthRecord>,enabled:bool)->serde_json::Value{
    let state=if !enabled{"disabled"}else{match record{
        None=>"unknown",Some(r) if r.is_in_cooldown()=>"cooldown",Some(r) if r.consecutive_fails>0=>"degraded",Some(r) if r.wins>0=>"ready",_=>"unknown"}};
    let retry_after=record.and_then(|r|r.cooldown_until).map(|until|until.saturating_duration_since(Instant::now()).as_millis().min(u128::from(u64::MAX)) as u64).filter(|ms|*ms>0);
    serde_json::json!({"state":state,"latency_ms":record.and_then(|r|r.ema_latency_ms),"consecutive_failures":record.map(|r|r.consecutive_fails).unwrap_or(0),"retry_after_ms":retry_after})
}

impl LiveCatalogCache {
    pub fn new(initial_sources: Option<Vec<VodSourceConfig>>) -> Self {
        let http = Client::builder()
            .user_agent(UA)
            .connect_timeout(Duration::from_millis(2000))
            .timeout(Duration::from_secs(6))
            .tcp_nodelay(true)
            .pool_max_idle_per_host(32)
            .build()
            .expect("http client");
        let sources = initial_sources
            .filter(|v| !v.is_empty())
            .unwrap_or_else(vod::default_vod_sources);
        Self {
            http,
            ai_short: crate::ai_short_catalog::AiShortCatalog::default(),
            vod_sources: Arc::new(RwLock::new(sources)),
            discover_cache: Arc::new(RwLock::new(None)),
            catalog_page_cache: Arc::new(RwLock::new(HashMap::new())),
            discover_refresh:Arc::new(Mutex::new(())),
            catalog_refresh:Arc::new(RwLock::new(HashMap::new())),
            vod_index: Arc::new(RwLock::new(HashMap::new())),
            item_index: Arc::new(RwLock::new(CatalogItemIndex::default())),
            poster_fallbacks: Arc::new(RwLock::new(HashMap::new())),
            enriched_vod_ids: Arc::new(RwLock::new(HashMap::new())),
            enriching_inflight: Arc::new(RwLock::new(HashSet::new())),
            source_health: Arc::new(RwLock::new(HashMap::new())),
            playback_source_health: Arc::new(RwLock::new(HashMap::new())),
            vod_class_cache: Arc::new(RwLock::new(HashMap::new())),
            revision_salt:Arc::new(uuid::Uuid::new_v4().simple().to_string()),
        }
    }

    /// Dynamically discovers MacCMS `?ac=list` category trees (`type_id -> type_name`) for
    /// all enabled sources (built-in and user custom), caching results for 6 hours.
    async fn discover_source_classes(
        &self,
        sources: &[VodSourceConfig],
    ) -> HashMap<String, Vec<(String, String)>> {
        const CLASS_TTL: Duration = Duration::from_secs(6 * 3600);
        const EMPTY_TTL: Duration = Duration::from_secs(300);
        let mut out = HashMap::new();
        let mut missing = Vec::new();
        {
            let cache = self.vod_class_cache.read().await;
            for src in sources {
                if let Some((ts, classes)) = cache.get(&src.id) {
                    let ttl = if classes.is_empty() { EMPTY_TTL } else { CLASS_TTL };
                    if ts.elapsed() < ttl {
                        if !classes.is_empty() {
                            out.insert(src.id.clone(), classes.clone());
                        }
                        continue;
                    }
                }
                missing.push(src.clone());
            }
        }
        if missing.is_empty() {
            return out;
        }
        use futures_util::StreamExt;
        let http = self.http.clone();
        let missing_ids: Vec<String> = missing.iter().map(|s| s.id.clone()).collect();
        let futs = futures_util::stream::iter(missing.into_iter().map(move |src| {
            let http = http.clone();
            async move {
                let sep = if src.api_url.contains('?') { '&' } else { '?' };
                let url = format!("{}{}ac=list&pg=1&pagesize=1", src.api_url, sep);
                let resp = tokio::time::timeout(
                    Duration::from_millis(2200),
                    http.get(&url).send(),
                )
                .await
                .ok()
                .and_then(|r| r.ok());
                let mut classes = Vec::new();
                if let Some(r) = resp {
                    if let Some(bytes) = crate::media_security::bounded_bytes(r, 2 * 1024 * 1024).await {
                        if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                        if let Some(arr) = val.get("class").and_then(|c| c.as_array()) {
                            for row in arr {
                                let tid = row
                                    .get("type_id")
                                    .and_then(|v| {
                                        v.as_str()
                                            .map(str::to_string)
                                            .or_else(|| v.as_u64().map(|n| n.to_string()))
                                    })
                                    .unwrap_or_default();
                                let tname = row
                                    .get("type_name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                if !tid.is_empty() && !tname.is_empty() {
                                    classes.push((tid, tname));
                                }
                            }
                        }
                    }
                    }
                }
                (src.id, classes)
            }
        }))
        .buffer_unordered(12);
        tokio::pin!(futs);
        let deadline = tokio::time::Instant::now() + Duration::from_millis(2400);
        let mut discovered = HashMap::new();
        while let Ok(Some((sid, classes))) = tokio::time::timeout_at(deadline, futs.next()).await {
            discovered.insert(sid, classes);
        }
        {
            let mut cache = self.vod_class_cache.write().await;
            let now = Instant::now();
            for sid in missing_ids {
                let classes = discovered.remove(&sid).unwrap_or_default();
                if !classes.is_empty() {
                    out.insert(sid.clone(), classes.clone());
                }
                // Cache both populated trees (6h) and empty/timed-out probes (5m) so
                // unreachable stations never add a repeated 2.4s blocking stall.
                cache.insert(sid, (now, classes));
            }
        }
        out
    }

    fn revision_label(&self,generation:u64)->String{format!("{}:{generation}",self.revision_salt)}

    /// Record metadata availability independently of first-frame playback. Only exact
    /// current registered source identities may receive health feedback.
    pub async fn record_source_health(&self,source_id:&str,ok:bool,latency_ms:Option<u32>){
        let generation=self.item_index.read().await.generation;self.record_source_health_at(generation,source_id,ok,latency_ms).await;
    }
    async fn record_source_health_at(&self,generation:u64,source_id:&str,ok:bool,latency_ms:Option<u32>){
        let sources=self.vod_sources.read().await;
        if self.item_index.read().await.generation!=generation{return;}
        let Some(id)=registered_health_source(&sources,source_id) else{return;};
        let mut map=self.source_health.write().await;
        update_runtime_health(map.entry(id).or_default(),ok,latency_ms,10);
    }
    pub async fn record_playback_health(&self,source_id:&str,ok:bool,latency_ms:Option<u32>,failure_kind:Option<&str>){
        // Decode/autoplay/cancellation/security rejection are not proof the source is offline.
        if !ok&&!matches!(failure_kind,Some("connect"|"network"|"http"|"timeout"|"register_unavailable")){return;}
        let sources=self.vod_sources.read().await;
        let Some(id)=registered_health_source(&sources,source_id) else{return;};
        let mut map=self.playback_source_health.write().await;
        update_runtime_health(map.entry(id).or_default(),ok,latency_ms,30);
    }
    pub async fn vod_source_runtime_health(&self)->Vec<serde_json::Value>{
        let sources=self.vod_sources.read().await;
        let metadata=self.source_health.read().await;
        let playback=self.playback_source_health.read().await;
        sources.iter().map(|s|serde_json::json!({
            "source_id":s.id,
            "metadata":runtime_health_json(metadata.get(&s.id),s.enabled),
            "playback":runtime_health_json(playback.get(&s.id),s.enabled)
        })).collect()
    }

    /// Cooldown is a priority/backoff hint, never a silent coverage exclusion. A
    /// bounded directory fan-out may defer a slow source and mark partial; it
    /// must not make enabled-source resources permanently invisible.
    async fn select_healthy_sources(&self, mut sources:Vec<VodSourceConfig>)->Vec<VodSourceConfig>{
        let health_snap=self.source_health.read().await;
        let play_snap=self.playback_source_health.read().await;
        sources.retain(|s|s.enabled);
        sources.sort_by(|a,b|{
            let ar=health_snap.get(&a.id);let br=health_snap.get(&b.id);
            let ap=play_snap.get(&a.id);let bp=play_snap.get(&b.id);
            let a_cool = ar.is_some_and(vod::SourceHealthRecord::is_in_cooldown) || ap.is_some_and(vod::SourceHealthRecord::is_in_cooldown);
            let b_cool = br.is_some_and(vod::SourceHealthRecord::is_in_cooldown) || bp.is_some_and(vod::SourceHealthRecord::is_in_cooldown);
            a_cool.cmp(&b_cool)
                .then_with(||a.priority.cmp(&b.priority))
                .then_with(||b.ad_free.cmp(&a.ad_free))
                .then_with(||ap.and_then(|r|r.ema_latency_ms).or_else(||ar.and_then(|r|r.ema_latency_ms)).or(a.last_latency_ms).unwrap_or(9999)
                    .cmp(&bp.and_then(|r|r.ema_latency_ms).or_else(||br.and_then(|r|r.ema_latency_ms)).or(b.last_latency_ms).unwrap_or(9999)))
                .then_with(||a.id.cmp(&b.id))
        });
        sources
    }

    pub async fn get_poster_fallbacks(&self, primary_url: &str) -> Vec<String> {
        self.poster_fallbacks
            .read()
            .await
            .get(primary_url)
            .cloned()
            .unwrap_or_default()
    }

    /// Instant zero-network lookup of the richest cached catalog card matching a normalized title.
    pub async fn find_best_card_by_title(&self, title: &str) -> Option<WebMediaCard> {
        let needle = vod::normalize_dedup_title(title);
        if needle.is_empty() {
            return None;
        }
        let idx = self.item_index.read().await;
        let mut best: Option<(i32, &WebMediaCard)> = None;
        for card in idx.values() {
            let ct = vod::normalize_dedup_title(&card.title);
            let orig_match = card
                .original_title
                .as_deref()
                .map(|o| vod::normalize_dedup_title(o) == needle)
                .unwrap_or(false);
            let score = if ct == needle || orig_match {
                100
            } else if !ct.is_empty() && needle.chars().count() >= 2 && (ct.starts_with(&needle) || needle.starts_with(&ct)) {
                65
            } else {
                continue;
            };
            let bonus = (if card.backdrop_url.is_some() { 25 } else { 0 })
                + (if card.poster_url.is_some() { 20 } else { 0 })
                + (card.rating.unwrap_or(0.0) * 5.0) as i32
                + (if card.overview.chars().count() > 16 { 10 } else { 0 });
            let total = score + bonus;
            if best.map(|(bs, _)| total > bs).unwrap_or(true) {
                best = Some((total, card));
            }
        }
        best.map(|(_, c)| c.clone())
    }

    pub async fn browse_ai_shorts(&self, q: &crate::ai_short_catalog::AiShortQuery) -> serde_json::Value {
        // Capture source config and revision atomically, then release the config lock
        // during network reads. Revocation is immediate; old in-flight results are discarded.
        let (sources,revision)={let current=self.vod_sources.read().await;(current.clone(),self.ai_short.revision())};
        self.ai_short.browse_at(&sources,q,revision).await
    }

    pub async fn ai_short_detail(&self, id: &str) -> Option<(WebDetailResponse, serde_json::Value)> {
        let (sources,revision)={let current=self.vod_sources.read().await;(current.clone(),self.ai_short.revision())};
        self.ai_short.detail_at(&sources,id,true,revision).await
    }

    pub async fn ai_short_detail_with_filter(&self,id:&str,filter_low_quality:bool)->Option<(WebDetailResponse,serde_json::Value)>{
        let (sources,revision)={let current=self.vod_sources.read().await;(current.clone(),self.ai_short.revision())};
        self.ai_short.detail_at(&sources,id,filter_low_quality,revision).await
    }

    pub async fn ai_short_provider_capabilities(&self) -> Vec<serde_json::Value> {
        let sources=self.vod_sources.read().await;
        self.ai_short.provider_capabilities(&sources).await
    }

    pub async fn ai_short_cached_cards(&self) -> Vec<WebMediaCard> {
        self.ai_short.cached_cards().await
    }

    pub async fn get_ai_short_grants(&self) -> Vec<crate::ai_short_catalog::AiShortGrant> {
        self.ai_short.grants().await
    }

    pub async fn set_ai_short_grants(&self, grants: Vec<crate::ai_short_catalog::AiShortGrant>) -> Result<(), String> {
        let sources = self.vod_sources.read().await;
        self.ai_short.set_grants(grants, &sources).await
    }

    /// Zero external I/O: only ordinary catalog titles previously admitted by successful
    /// discovery/browse/explicit search, or AI titles from the current admitted non-expired cache.
    pub async fn suggest_catalog(
        &self, raw: &str, scope: SearchScope, limit: usize, offset: usize, filter_low_quality: bool,
    ) -> Result<SuggestResult, SuggestError> {
        if scope == SearchScope::AiShortDrama {
            let mut suggestions = SuggestIndex::default();
            for card in self.ai_short_cached_cards().await {
                upsert_suggestion_card(&mut suggestions, &card, ItemScope::AiShortDrama, None);
            }
            return suggestions.search(raw, scope, limit, offset, filter_low_quality);
        }
        self.item_index.read().await.suggestions.search(raw, scope, limit, offset, filter_low_quality)
    }

    pub async fn list_vod_sources(&self) -> Vec<VodSourceConfig> {
        self.vod_sources.read().await.clone()
    }

    /// Zero-clone hot-path authorization check for per-segment HLS proxying.
    pub async fn any_enabled_maccms_source(&self, ids: &[String]) -> bool {
        if ids.is_empty() {
            return false;
        }
        let sources = self.vod_sources.read().await;
        sources
            .iter()
            .any(|s| s.enabled && ids.contains(&s.id) && vod::provider_kind(s) == "maccms")
    }

    async fn apply_source_registry(&self,current:&mut Vec<VodSourceConfig>,next:Vec<VodSourceConfig>){
        let unchanged=current.iter().filter(|old|old.enabled&&next.iter().any(|n|n.enabled&&n.id==old.id&&n.api_url==old.api_url))
            .map(|s|s.id.clone()).collect::<HashSet<_>>();
        let mut vidx=self.vod_index.write().await;
        let mut cidx=self.item_index.write().await;
        cidx.invalidate_suggestions();
        // Preserve unaffected same-work lines, not removed/retargeted endpoints. A
        // changed aggregated card loses uncertain artwork/episode count until requery.
        vidx.retain(|_,agg|{
            let before=agg.lines.len();
            agg.lines.retain(|line|registered_health_source(current,&line.source_id).is_some_and(|id|unchanged.contains(&id)));
            if agg.lines.len()!=before{
                agg.card.poster_url=None;agg.card.backdrop_url=None;agg.card.clear_logo_url=None;agg.card.runtime=None;
                agg.card.source_label=agg.lines.first().map(|l|l.source_name.clone()).unwrap_or_default();
            }
            !agg.lines.is_empty()
        });
        cidx.cards.retain(|id,_|!id.starts_with("vod:")||vidx.contains_key(id));
        for (id,agg) in vidx.iter(){if cidx.cards.contains_key(id){cidx.cards.insert(id.clone(),agg.card.clone());}}
        let cards=cidx.cards.values().cloned().collect::<Vec<_>>();
        for card in cards{upsert_suggestion_card(&mut cidx.suggestions,&card,ItemScope::Catalog,None);}
        *current=next;
        self.poster_fallbacks.write().await.clear();
        self.enriched_vod_ids.write().await.clear();
        self.enriching_inflight.write().await.clear();
        self.source_health.write().await.retain(|id,_|unchanged.contains(id));
        self.playback_source_health.write().await.retain(|id,_|unchanged.contains(id));
        self.vod_class_cache.write().await.retain(|id,_|unchanged.contains(id));
        *self.discover_cache.write().await=None;
        self.catalog_page_cache.write().await.clear();
        self.catalog_refresh.write().await.clear();
        drop(cidx);drop(vidx);
        self.ai_short.invalidate().await;
    }
    pub async fn set_vod_sources(&self,next:Vec<VodSourceConfig>){
        let mut current=self.vod_sources.write().await;
        self.apply_source_registry(&mut current,next).await;
    }

    /// Two-stage real health verification across all registered MacCMS VOD sources:
    /// Stage 1: catalog API RTT (`ac=detail&pg=1&pagesize=3`) + sample stream extraction.
    /// Stage 2: sample stream first-byte probe (`Range: bytes=0-511`) via `public_media_http`.
    /// Updates runtime health maps, latency, status, and (when `apply_healthy_only` is true)
    /// enables only verified healthy sources while disabling dead/unplayable sources.
    pub async fn probe_and_score_vod_sources(
        &self,
        public_media_http: &Client,
        apply_healthy_only: bool,
    ) -> serde_json::Value {
        let sources = self.list_vod_sources().await;
        let generation = self.item_index.read().await.generation;
        let sem = Arc::new(tokio::sync::Semaphore::new(12));
        let mut futs = futures_util::stream::FuturesUnordered::new();

        for src in sources.iter().cloned() {
            let http = self.http.clone();
            let media_http = public_media_http.clone();
            let sem = sem.clone();
            futs.push(async move {
                let _permit = sem.acquire_owned().await.ok();
                if !vod::is_maccms_source(&src) {
                    return (src.id, true, true, Some(50u32), Some(50u32));
                }
                let t0 = Instant::now();
                let (items, _, lat) = vod::fetch_vod_query(&http, &src, "ac=detail&pg=1&pagesize=3", false).await;
                let meta_ok = lat.is_some();
                let meta_ms = lat.or_else(|| meta_ok.then_some(t0.elapsed().as_millis() as u32));
                if !meta_ok {
                    return (src.id, false, false, None, None);
                }
                let sample_url = items
                    .iter()
                    .flat_map(|it| it.line.episodes.iter())
                    .map(|ep| ep.1.trim())
                    .find(|u| u.starts_with("http://") || u.starts_with("https://"))
                    .map(str::to_string);
                let Some(stream_url) = sample_url else {
                    return (src.id, true, false, meta_ms, None);
                };
                let t1 = Instant::now();
                let play_probe = tokio::time::timeout(
                    Duration::from_millis(3200),
                    media_http
                        .get(&stream_url)
                        .header(reqwest::header::RANGE, "bytes=0-511")
                        .header(reqwest::header::ACCEPT_ENCODING, "identity")
                        .send(),
                )
                .await;
                let play_ok = match play_probe {
                    Ok(Ok(mut resp)) if resp.status().is_success() || resp.status().as_u16() == 206 => {
                        let ct = resp
                            .headers()
                            .get(reqwest::header::CONTENT_TYPE)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        if ct.contains("mpegurl") || ct.starts_with("video/") || ct.starts_with("audio/") {
                            true
                        } else if let Ok(Some(chunk)) = resp.chunk().await {
                            let head = &chunk[..chunk.len().min(64)];
                            std::str::from_utf8(head)
                                .ok()
                                .is_some_and(|s| s.trim_start_matches('\u{feff}').trim_start().starts_with("#EXTM3U"))
                                || (head.len() >= 8 && &head[4..8] == b"ftyp")
                                || head.starts_with(&[0x1a, 0x45, 0xdf, 0xa3])
                                || head.first() == Some(&0x47)
                        } else {
                            false
                        }
                    }
                    _ => false,
                };
                let play_ms = play_ok.then_some(t1.elapsed().as_millis() as u32);
                (src.id, true, play_ok, meta_ms, play_ms)
            });
        }

        use futures_util::StreamExt;
        let mut results: HashMap<String, (bool, bool, Option<u32>, Option<u32>)> = HashMap::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(14);
        while let Ok(Some((sid, meta_ok, play_ok, meta_ms, play_ms))) =
            tokio::time::timeout_at(deadline, futs.next()).await
        {
            results.insert(sid, (meta_ok, play_ok, meta_ms, play_ms));
        }

        let mut healthy_count = 0usize;
        let mut dead_count = 0usize;
        let mut next_sources = sources;
        for src in &mut next_sources {
            if !vod::is_maccms_source(src) {
                continue;
            }
            let (meta_ok, play_ok, meta_ms, play_ms) = results
                .get(&src.id)
                .copied()
                .unwrap_or((false, false, None, None));
            self.record_source_health_at(generation, &src.id, meta_ok, meta_ms).await;
            self.record_playback_health(
                &src.id,
                play_ok,
                play_ms,
                if play_ok { None } else { Some("timeout") },
            )
            .await;
            if meta_ok && play_ok {
                healthy_count += 1;
                let total_ms = play_ms.unwrap_or(meta_ms.unwrap_or(500));
                src.last_latency_ms = Some(total_ms);
                src.status = format!(
                    "极速健康 · 目录{}ms · 流{}ms",
                    meta_ms.unwrap_or(0),
                    play_ms.unwrap_or(0)
                );
                if apply_healthy_only {
                    src.enabled = true;
                }
            } else if meta_ok {
                dead_count += 1;
                src.last_latency_ms = meta_ms;
                src.status = format!("目录正常({}ms) · 流不可播", meta_ms.unwrap_or(0));
                if apply_healthy_only {
                    src.enabled = false;
                }
            } else {
                dead_count += 1;
                src.status = "已失效 · 连接超时".into();
                if apply_healthy_only {
                    src.enabled = false;
                }
            }
        }

        // If `apply_healthy_only` found 0 dual-pass healthy sources (e.g. offline), keep metadata-ok sources so catalog isn't blank
        if apply_healthy_only && healthy_count == 0 {
            for src in &mut next_sources {
                if results.get(&src.id).is_some_and(|(m, _, _, _)| *m) {
                    src.enabled = true;
                }
            }
        }

        // Rank healthy & lowest-latency sources first so tiered scheduling always prefers fast active stations
        next_sources.sort_by(|a, b| {
            let ra = results.get(&a.id).copied().unwrap_or((false, false, None, None));
            let rb = results.get(&b.id).copied().unwrap_or((false, false, None, None));
            let ta = (ra.0 as u8) + (ra.1 as u8) * 2;
            let tb = (rb.0 as u8) + (rb.1 as u8) * 2;
            tb.cmp(&ta)
                .then_with(|| b.ad_free.cmp(&a.ad_free))
                .then_with(|| a.last_latency_ms.unwrap_or(9999).cmp(&b.last_latency_ms.unwrap_or(9999)))
                .then_with(|| a.priority.cmp(&b.priority))
        });
        for (i, src) in next_sources.iter_mut().enumerate() {
            src.priority = (i as u8).saturating_add(1);
        }
        let enabled_count = next_sources.iter().filter(|s| s.enabled).count();
        let total = next_sources.len();
        self.set_vod_sources(next_sources).await;

        serde_json::json!({
            "total": total,
            "healthy_count": healthy_count,
            "dead_count": dead_count,
            "enabled_count": enabled_count,
        })
    }

    /// Curates Top 8~12 fastest, verified healthy online VOD lines for detail & player views,
    /// filtering out cooled-down / dead playback sources while keeping fallback safety.
    async fn curate_vod_detail_lines(&self, agg: &mut AggregatedVodItem) {
        const MAX_CURATED_VOD_LINES: usize = 12;
        if agg.lines.is_empty() {
            return;
        }
        let play_snap = self.playback_source_health.read().await.clone();
        let meta_snap = self.source_health.read().await.clone();
        vod::rank_vod_lines(&mut agg.lines, &play_snap);

        let healthy_count = agg
            .lines
            .iter()
            .filter(|l| {
                let base = vod::vod_line_base_id(&l.source_id);
                let play_cool = play_snap.get(base).is_some_and(vod::SourceHealthRecord::is_in_cooldown);
                let meta_cool = meta_snap.get(base).is_some_and(vod::SourceHealthRecord::is_in_cooldown);
                !play_cool && !meta_cool
            })
            .count();

        if healthy_count >= 3 {
            agg.lines.retain(|l| {
                let base = vod::vod_line_base_id(&l.source_id);
                let play_cool = play_snap.get(base).is_some_and(vod::SourceHealthRecord::is_in_cooldown);
                let meta_cool = meta_snap.get(base).is_some_and(vod::SourceHealthRecord::is_in_cooldown);
                !play_cool && !meta_cool
            });
        }
        agg.lines.truncate(MAX_CURATED_VOD_LINES);
    }

    pub async fn sync_ziyuanzhan(&self)->Result<Vec<VodSourceConfig>,String>{
        let existing=self.list_vod_sources().await;
        let added=vod::sync_ziyuanzhan_clean_sources(&self.http,&existing).await?;
        if added.is_empty(){return Ok(added);}
        let mut current=self.vod_sources.write().await;
        let mut next=current.clone();
        let mut actually_added=Vec::new();
        for source in added{
            if !next.iter().any(|s|s.id==source.id||s.api_url==source.api_url){
                next.push(source.clone());actually_added.push(source);
            }
        }
        if !actually_added.is_empty(){self.apply_source_registry(&mut current,next).await;}
        Ok(actually_added)
    }
    pub async fn get_discover(
        &self,
        force_refresh: bool,
        filter_low_quality: bool,
    ) -> DiscoverPayload {
        let requested_at=Instant::now();
        let _flight=self.discover_refresh.lock().await;
        let suggestion_generation = self.item_index.read().await.generation;
        let previous=self.discover_cache.read().await.as_ref().filter(|(ts,policy,p)|*policy==filter_low_quality&&p.source_revision==self.revision_label(suggestion_generation)&&ts.elapsed()<Duration::from_secs(1800)).cloned();
        if let Some((ts,_,cached))=&previous{
            let ttl=if cached.source_status=="ready"||cached.source_status=="empty"{Duration::from_secs(600)}else{Duration::from_secs(15)};
            if ( !force_refresh||*ts>=requested_at )&&ts.elapsed()<ttl{return cached.clone();}
        }

        let enabled_raw: Vec<VodSourceConfig> = self
            .vod_sources
            .read()
            .await
            .iter()
            .filter(|s| s.enabled && vod::is_maccms_source(s))
            .cloned()
            .collect();
        // Tiered scheduling: even when 30+ sources are enabled in Settings, fan out Tier-1
        // top 14 healthiest/fastest sources for Discover to eliminate 37-way tail latency!
        let enabled: Vec<VodSourceConfig> = self
            .select_healthy_sources(enabled_raw)
            .await
            .into_iter()
            .take(14)
            .collect();

        // Concurrently pull Chinese-first multi-source VOD sub-categories from verified live stations
        let mut futs = Vec::new();
        for src in enabled.iter() {
            let queries: Vec<&str> = match src.id.as_str() {
                "vod:hongniu" => vec![
                    "ac=detail&t=12&pg=1", // 国产剧
                    "ac=detail&t=36&pg=1", // 中国动漫
                    "ac=detail&t=37&pg=1", // 日本动漫
                    "ac=detail&t=5&pg=1",  // 动作片
                    "ac=detail&t=8&pg=1",  // 科幻片
                ],
                "vod:huya" | "vod:jinying" => vec![
                    "ac=detail&t=24&pg=1", // 国漫
                    "ac=detail&t=25&pg=1", // 日漫
                    "ac=detail&t=20&pg=1", // 国产剧
                    "ac=detail&t=27&pg=1", // 综艺
                    "ac=detail&t=11&pg=1", // 喜剧片
                ],
                "vod:modu" => vec![
                    "ac=detail&t=1&pg=1",  // 国产动漫
                    "ac=detail&t=2&pg=1",  // 日韩动漫
                    "ac=detail&t=3&pg=1",  // 欧美动漫
                ],
                "vod:yinghua" => vec![
                    "ac=detail&t=30&pg=1", // 国产动漫
                    "ac=detail&t=31&pg=1", // 日本动漫
                ],
                "vod:ikun" => vec![
                    "ac=detail&t=23&pg=1", // 国产剧
                    "ac=detail&t=31&pg=1", // 大陆综艺
                    "ac=detail&t=6&pg=1",  // 动作片
                ],
                "vod:maotai" => vec![
                    "ac=detail&t=13&pg=1", // 国产剧
                    "ac=detail&t=25&pg=1", // 大陆综艺
                ],
                _ => vec!["ac=detail&pg=1"],
            };
            for q in queries {
                let http = self.http.clone();
                let s = src.clone();
                futs.push(async move {
                    let (items, filt, lat) = vod::fetch_vod_query(&http, &s, q, filter_low_quality).await;
                    (s.id, items, filt, lat)
                });
            }
        }

        let expected_tasks=futs.len();
        let vod_task=async move{
            use futures_util::StreamExt;
            let tasks=futures_util::stream::iter(futs).buffer_unordered(16);tokio::pin!(tasks);
            let deadline=tokio::time::Instant::now()+Duration::from_millis(4800);let mut rows=Vec::new();
            while let Ok(Some(row))=tokio::time::timeout_at(deadline,tasks.next()).await{rows.push(row);}rows
        };
        // Parallel Chinese-first Douban Hot Charts + Live VOD Sub-Categories + Bangumi + Balanced Hero
        let (
            vod_batches,
            db_cn_movies,
            db_top_movies,
            db_cn_series,
            db_kr_series,
            db_us_series,
            db_cn_anime,
            db_jp_anime,
            db_variety,
            calendar_res,
            hero_items,
        ) = tokio::join!(
            vod_task,
            self.fetch_douban_hot("movie", "华语", "movie", Some("华语电影"), Some("中国大陆"), 20),
            self.fetch_douban_hot("movie", "豆瓣高分", "movie", Some("剧情片"), None, 16),
            self.fetch_douban_hot("tv", "国产剧", "series", Some("国产剧"), Some("中国大陆"), 22),
            self.fetch_douban_hot("tv", "韩剧", "series", Some("韩剧"), Some("韩国"), 12),
            self.fetch_douban_hot("tv", "美剧", "series", Some("欧美剧"), Some("欧美"), 10),
            self.fetch_douban_hot("tv", "国产动画", "anime", Some("国漫"), Some("中国大陆"), 16),
            self.fetch_douban_hot("tv", "日本动画", "anime", Some("日漫"), Some("日本"), 20),
            self.fetch_douban_hot("tv", "综艺", "variety", Some("大陆综艺"), Some("中国大陆"), 20),
            self.fetch_bangumi_calendar(),
            self.build_verified_hero(&enabled, filter_low_quality, suggestion_generation),
        );

        let mut raw_all = Vec::new();
        let mut total_filtered = 0usize;
        let mut latencies: HashMap<String, u32> = HashMap::new();
        let mut failed_vod=vod_batches.len()<expected_tasks;
        let mut checked_sources=HashSet::new();let mut failed_sources=HashSet::new();
        for (sid,items,filt,lat) in vod_batches{
            checked_sources.insert(sid.clone());if lat.is_none(){failed_sources.insert(sid.clone());}
            self.record_source_health_at(suggestion_generation,&sid,lat.is_some(),lat).await;
            failed_vod|=lat.is_none();
            raw_all.extend(items);
            total_filtered += filt;
            if let Some(ms) = lat {
                latencies.insert(sid, ms);
            }
        }

        if !latencies.is_empty() {
            let mut guard = self.vod_sources.write().await;
            if self.item_index.read().await.generation==suggestion_generation{for src in guard.iter_mut() {
                if let Some(ms) = latencies.get(&src.id) {
                    src.last_latency_ms = Some(*ms);
                }
            }}
        }

        let raw_count = raw_all.len() + total_filtered;
        let merged = vod::dedup_and_merge(raw_all);
        let merged_count = merged.len();

        let mut movies = Vec::new();
        let mut series = Vec::new();
        let mut cn_anime = Vec::new();
        let mut jp_anime = Vec::new();
        let mut anime = Vec::new();
        let mut variety = Vec::new();
        let mut seen_titles: HashSet<String> = HashSet::new();

        let mut push_unique = |target: &mut Vec<WebMediaCard>, list: Vec<WebMediaCard>, cap: usize| {
            for card in list {
                let k = display_work_identity(&card);
                if target.len() < cap && seen_titles.insert(k) {
                    target.push(card);
                }
            }
        };

        // 1. Chinese-first curated Douban hot hits lead each bucket
        push_unique(&mut movies, db_cn_movies.unwrap_or_default(), 20);
        push_unique(&mut movies, db_top_movies.unwrap_or_default(), 32);
        push_unique(&mut series, db_cn_series.unwrap_or_default(), 22);
        push_unique(&mut series, db_kr_series.unwrap_or_default(), 32);
        push_unique(&mut series, db_us_series.unwrap_or_default(), 40);
        push_unique(&mut cn_anime, db_cn_anime.unwrap_or_default(), 16);
        push_unique(&mut jp_anime, db_jp_anime.unwrap_or_default(), 20);
        push_unique(&mut variety, db_variety.unwrap_or_default(), 20);

        // 2. Index ALL VOD merged items + split 国漫 vs 日漫 + append fresh VOD hits
        {
            let mut vidx = self.vod_index.write().await;
            let mut cidx = self.item_index.write().await;
            let mut fb = self.poster_fallbacks.write().await;
            if cidx.generation==suggestion_generation{for agg in &merged {
                record_agg_fallbacks(&mut fb, agg);
                vidx.insert(agg.card.id.clone(), agg.clone());
                cidx.insert_at(suggestion_generation, agg.card.clone(), Some(all_lines_low_quality(&agg)));
            }}
            for c in movies
                .iter()
                .chain(series.iter())
                .chain(cn_anime.iter())
                .chain(jp_anime.iter())
                .chain(variety.iter())
            {
                cidx.insert_at(suggestion_generation, c.clone(), None);
            }
        }

        let mut vod_sorted = merged;
        vod_sorted.sort_by(|a, b| {
            b.card
                .heat_score
                .partial_cmp(&a.card.heat_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        for agg in vod_sorted {
            if agg.card.poster_url.is_none() {
                continue;
            }
            let sub = agg.card.sub_category.as_deref().unwrap_or("");
            let k = display_work_identity(&agg.card);
            if !seen_titles.insert(k) {
                continue;
            }
            match agg.card.kind.as_str() {
                "movie" if movies.len() < 56 => movies.push(agg.card),
                "series" if series.len() < 56 => series.push(agg.card),
                "anime" => {
                    if sub == "国漫" && cn_anime.len() < 32 {
                        cn_anime.push(agg.card);
                    } else if jp_anime.len() < 36 {
                        jp_anime.push(agg.card);
                    }
                }
                "variety" if variety.len() < 44 => variety.push(agg.card),
                _ => {}
            }
        }

        // Interleave 国漫 & 日漫 into unified `anime` rail so Chinese & Japanese anime both shine!
        let max_a = cn_anime.len().max(jp_anime.len());
        for i in 0..max_a {
            if let Some(c) = cn_anime.get(i) {
                anime.push(c.clone());
            }
            if let Some(j) = jp_anime.get(i) {
                anime.push(j.clone());
            }
        }

        // Build balanced Real-Time Multi-Source Hot All-Star Leaderboard (`hot_all`)
        let mut hot_all = Vec::new();
        let mut hot_seen = HashSet::new();
        let buckets: [&Vec<WebMediaCard>; 5] = [&series, &cn_anime, &movies, &jp_anime, &variety];
        for rank in 0..8 {
            for b in buckets {
                if let Some(card) = b.get(rank) {
                    if hot_seen.insert(card.id.clone()) {
                        hot_all.push(card.clone());
                    }
                }
            }
        }

        let calendar = merge_or_fallback_calendar(
            calendar_res.unwrap_or_default(),
            &cn_anime,
            &jp_anime,
            &anime,
        );
        {
            let mut cidx = self.item_index.write().await;
            for day in &calendar {
                for item in &day.items {
                    cidx.insert_at(suggestion_generation, item.clone(), None);
                }
            }
            for item in cn_anime.iter().chain(anime.iter()) {
                cidx.insert_at(suggestion_generation, item.clone(), None);
            }
        }

        let hero = if !hero_items.is_empty() {
            hero_items
        } else {
            movies.iter().take(5).cloned().collect()
        };

        let mut payload = DiscoverPayload {
            updated_at: chrono::Utc::now().to_rfc3339(),
            hero,
            hot_all,
            movies,
            series,
            cn_anime,
            jp_anime,
            anime,
            variety,
            calendar,
            quality_stats: SearchFilterStats {
                raw_count,
                merged_count,
                filtered_low_quality: total_filtered,
                sources_queried: enabled.len(),
            },
            sources_queried:enabled.len(),sources_succeeded:latencies.len(),sources_checked:checked_sources.len(),
            sources_failed:failed_sources.len(),sources_deferred:enabled.len().saturating_sub(checked_sources.len()),
            stale:false,
            source_status:if failed_vod{"partial".into()}else{"ready".into()},
            source_revision:self.revision_label(suggestion_generation),
        };

        let same_revision=self.item_index.read().await.generation==suggestion_generation;
        if failed_vod&&same_revision{
            if let Some((_,_,old))=&previous{
                fn restore_cards(now:&mut Vec<WebMediaCard>,before:&[WebMediaCard])->bool{
                    let mut seen=now.iter().map(|c|c.id.clone()).collect::<HashSet<_>>();
                    let start=now.len();now.extend(before.iter().filter(|c|seen.insert(c.id.clone())).cloned());now.len()>start
                }
                payload.stale=restore_cards(&mut payload.hero,&old.hero)
                    | restore_cards(&mut payload.hot_all,&old.hot_all)
                    | restore_cards(&mut payload.movies,&old.movies)
                    | restore_cards(&mut payload.series,&old.series)
                    | restore_cards(&mut payload.cn_anime,&old.cn_anime)
                    | restore_cards(&mut payload.jp_anime,&old.jp_anime)
                    | restore_cards(&mut payload.anime,&old.anime)
                    | restore_cards(&mut payload.variety,&old.variety);
                if payload.calendar.is_empty()&&!old.calendar.is_empty(){payload.calendar=old.calendar.clone();payload.stale=true;}
            }
        }
        if payload.hot_all.is_empty()&&payload.movies.is_empty()&&payload.series.is_empty()&&payload.anime.is_empty()&&payload.variety.is_empty(){
            payload.source_status=if failed_vod{"unavailable".into()}else{"empty".into()};
        }
        // Never refresh the age of stale data; a later successful refresh remains necessary.
        if !payload.stale {
            let idx = self.item_index.read().await;
            if idx.generation == suggestion_generation {
                *self.discover_cache.write().await = Some((Instant::now(),filter_low_quality,payload.clone()));
            }
        }
        let current=self.item_index.read().await.generation;
        if current!=suggestion_generation{payload.hero.clear();payload.hot_all.clear();payload.movies.clear();payload.series.clear();payload.cn_anime.clear();payload.jp_anime.clear();payload.anime.clear();payload.variety.clear();payload.calendar.clear();payload.source_status="changed".into();payload.source_revision=self.revision_label(current);payload.stale=false;}
        payload
    }

    /// Real paginated multi-source faceted catalog endpoint (`/api/catalog`):
    /// Lets users browse HUNDREDS/THOUSANDS of titles across ALL sources with fine-grained sub-categories!
    pub async fn browse_catalog(&self, params: &CatalogQueryParams) -> CatalogPageResponse {
        let suggestion_generation = self.item_index.read().await.generation;
        let kind = params.kind.as_deref().unwrap_or("all");
        let sub = params.sub.as_deref().unwrap_or("全部");
        let region = params.region.as_deref().unwrap_or("全部");
        let year = params.year.as_deref().unwrap_or("全部");
        let sort = params.sort.as_deref().unwrap_or("hot");
        let page = params.page.unwrap_or(1).clamp(1, 100);
        let filter_lq = params.filter_low_quality.unwrap_or(true);

        let cache_key = format!("{kind}|{sub}|{region}|{year}|{sort}|{page}|{filter_lq}");
        let flight_key=format!("{suggestion_generation}|{cache_key}");
        let flight={let mut f=self.catalog_refresh.write().await;if f.len()>128{f.retain(|_,v|Arc::strong_count(v)>1);}f.entry(flight_key).or_insert_with(||Arc::new(Mutex::new(()))).clone()};
        let _flight=flight.lock().await;
        let previous=self.catalog_page_cache.read().await.get(&cache_key).filter(|(ts,p)|p.source_revision==self.revision_label(suggestion_generation)&&ts.elapsed()<Duration::from_secs(1800)).cloned();
        if let Some((ts,cached))=&previous {
            let ttl=if cached.source_status=="ready"||cached.source_status=="empty"{Duration::from_secs(300)}else{Duration::from_secs(15)};if ts.elapsed()<ttl{return cached.clone();}
        }

        let enabled_raw: Vec<VodSourceConfig> = self
            .vod_sources
            .read()
            .await
            .iter()
            .filter(|s| s.enabled && vod::is_maccms_source(s))
            .cloned()
            .collect();
        // Skip circuit-broken dead stations & prioritize highest-trust, lowest-latency stations first
        let enabled = self.select_healthy_sources(enabled_raw).await;

        // Map (kind, sub) -> dynamically discovered live MacCMS type_ids (falling back to static
        // verified mappings when a station's class list wasn't cached yet), covering all built-in
        // AND user-imported sources without stale hardcoded ID drift.
        let discovered_classes = self.discover_source_classes(&enabled).await;
        let mut tasks: Vec<(VodSourceConfig, String)> = Vec::new();
        let mut queried_sources = HashSet::new();
        let mut unmapped_clean: Vec<VodSourceConfig> = Vec::new();
        let mut unmapped_fallback: Vec<VodSourceConfig> = Vec::new();

        for src in enabled.iter() {
            let dyn_tids = discovered_classes
                .get(&src.id)
                .map(|cls| match_dynamic_type_ids(cls, kind, sub))
                .unwrap_or_default();
            if !dyn_tids.is_empty() {
                for tid in dyn_tids {
                    queried_sources.insert(src.id.clone());
                    tasks.push((src.clone(), format!("ac=detail&t={tid}&pg={page}")));
                }
            } else {
                let tids = resolve_vod_type_ids(&src.id, kind, sub);
                if !tids.is_empty() {
                    for tid in tids {
                        queried_sources.insert(src.id.clone());
                        tasks.push((src.clone(), format!("ac=detail&t={tid}&pg={page}")));
                    }
                } else if src.priority < 180 {
                    unmapped_clean.push(src.clone());
                } else {
                    unmapped_fallback.push(src.clone());
                }
            }
        }

        // Every enabled registry source gets a scheduled request, including user-added
        // fallback sources. The semaphore/deadline bounds latency and reports unfinished work.
        let extra_sources=unmapped_clean.into_iter().chain(unmapped_fallback);
        for src in extra_sources {
            queried_sources.insert(src.id.clone());
            tasks.push((src, format!("ac=detail&pg={page}")));
        }

        let expected_tasks=tasks.len();
        let vod_fut = async {
            let sem = Arc::new(tokio::sync::Semaphore::new(20));
            let mut futs = futures_util::stream::FuturesUnordered::new();
            for (s, q) in tasks {
                let http = self.http.clone();
                let sem = sem.clone();
                futs.push(async move {
                    let _permit = sem.acquire_owned().await.ok();
                    let sid = s.id.clone();
                    let (items, filt, lat, more) = vod::fetch_vod_query_page(&http, &s, &q, filter_lq).await;
                    (sid, items, filt, lat, more)
                });
            }
            let mut out = Vec::new();
            let deadline = tokio::time::Instant::now() + Duration::from_millis(3600);
            use futures_util::StreamExt;
            while let Ok(Some(batch)) = tokio::time::timeout_at(deadline, futs.next()).await {
                out.push(batch);
            }
            out
        };

        // Also blend real Douban hot charts on page=1 when sort="hot" for curated popularity!
        let db_fut = async {
            if page != 1 || sort != "hot" {
                return Vec::new();
            }
            if kind == "all" && sub == "全部" {
                let (m_res, tv_res) = tokio::join!(
                    self.fetch_douban_hot("movie", "热门", "movie", Some("华语电影"), Some("中国大陆"), 12),
                    self.fetch_douban_hot("tv", "热门", "series", Some("国产剧"), Some("中国大陆"), 12),
                );
                let mut combined = m_res.unwrap_or_default();
                combined.extend(tv_res.unwrap_or_default());
                return combined;
            }
            let req_pair: Option<(&str, &str, &str, Option<&str>, Option<&str>)> = match (kind, sub) {
                ("movie", "全部") | ("movie", "华语电影") => {
                    Some(("movie", "华语", "movie", Some("华语电影"), Some("中国大陆")))
                }
                ("series", "全部") | ("series", "国产剧") => {
                    Some(("tv", "国产剧", "series", Some("国产剧"), Some("中国大陆")))
                }
                ("series", "韩剧") => Some(("tv", "韩剧", "series", Some("韩剧"), Some("韩国"))),
                ("series", "日剧") => Some(("tv", "日剧", "series", Some("日剧"), Some("日本"))),
                ("series", "欧美剧") => Some(("tv", "美剧", "series", Some("欧美剧"), Some("欧美"))),
                ("anime", "全部") | ("anime", "国漫") => {
                    Some(("tv", "国产动画", "anime", Some("国漫"), Some("中国大陆")))
                }
                ("anime", "日漫") => Some(("tv", "日本动画", "anime", Some("日漫"), Some("日本"))),
                ("variety", "全部") | ("variety", "大陆综艺") => {
                    Some(("tv", "综艺", "variety", Some("大陆综艺"), Some("中国大陆")))
                }
                _ => None,
            };
            if let Some((dt, tag, k, sc, rg)) = req_pair {
                self.fetch_douban_hot(dt, tag, k, sc, rg, 16)
                    .await
                    .unwrap_or_default()
            } else {
                Vec::new()
            }
        };

        let (batches, db_cards) = tokio::join!(vod_fut, db_fut);

        let mut raw_all = Vec::new();
        let mut filtered_total = 0usize;
        let mut failed=batches.len()<expected_tasks;
        let mut successful=HashSet::new();
        let mut upstream_more=false;
        let mut checked_sources=HashSet::new();let mut failed_sources=HashSet::new();
        for (sid, items, filt, lat, more) in batches {
            let ok = lat.is_some();
            checked_sources.insert(sid.clone());if !ok{failed_sources.insert(sid.clone());}
            self.record_source_health_at(suggestion_generation,&sid,ok,lat).await;
            if ok{successful.insert(sid);upstream_more|=more==Some(true);}else{failed=true;}
            raw_all.extend(items);
            filtered_total += filt;
        }

        let merged = vod::dedup_and_merge(raw_all);
        let mut has_more = page < 100 && upstream_more;

        // Index newly discovered VOD items so clicking ANY page-2/3/4 item plays immediately!
        {
            let mut vidx = self.vod_index.write().await;
            let mut cidx = self.item_index.write().await;
            let mut fb = self.poster_fallbacks.write().await;
            if cidx.generation==suggestion_generation{for agg in &merged {
                record_agg_fallbacks(&mut fb, agg);
                vidx.insert(agg.card.id.clone(), agg.clone());
                cidx.insert_at(suggestion_generation, agg.card.clone(), Some(all_lines_low_quality(&agg)));
            }}
            for c in &db_cards {
                cidx.insert_at(suggestion_generation, c.clone(), None);
            }
        }

        let mut cards: Vec<WebMediaCard> = Vec::new();
        let mut seen = HashSet::new();
        for c in db_cards {
            let k = display_work_identity(&c);
            if seen.insert(k) {
                cards.push(c);
            }
        }
        for agg in merged {
            let k = display_work_identity(&agg.card);
            if seen.insert(k) {
                cards.push(agg.card);
            }
        }

        // Resilient backfill from already-aggregated discover/item index whenever live VOD queries
        // transiently rate-limit or return sparse results on page 1 (eliminates empty "0 items" screen!).
        if page == 1 && cards.len() < 12 {
            let mut pool: Vec<WebMediaCard> = Vec::new();
            if let Some((_,_,disc)) = self.discover_cache.read().await.as_ref().filter(|(_,policy,_)|*policy==filter_lq) {
                pool.extend(disc.hot_all.iter().cloned());
                pool.extend(disc.movies.iter().cloned());
                pool.extend(disc.series.iter().cloned());
                pool.extend(disc.anime.iter().cloned());
                pool.extend(disc.variety.iter().cloned());
            }
            if pool.is_empty() {
                pool.extend(self.item_index.read().await.values().cloned());
            }
            for c in pool {
                let k = display_work_identity(&c);
                if seen.insert(k) {
                    cards.push(c);
                }
            }
        }

        // Cross-exclude titles already admitted into the dedicated AI Short Drama section so
        // mislabeled station entries (e.g. AI漫剧 placed inside 国漫) never leak into mainstream anime.
        let ai_short_titles: HashSet<String> = self
            .ai_short_cached_cards()
            .await
            .into_iter()
            .map(|c| {
                let stripped = c
                    .title
                    .replace("(AI漫剧)", "")
                    .replace("（AI漫剧）", "")
                    .replace("(AI短剧)", "")
                    .replace("（AI短剧）", "");
                vod::normalize_dedup_title(&stripped)
            })
            .filter(|t| t.chars().count() >= 2)
            .collect();

        // Cross-exclude confirmed live-action series/variety works from anime views using
        // (normalized_title, release_year) matching while preserving genuine donghua that share
        // a title with a live-action adaptation (e.g. 凡人修仙传 / 斗罗大陆 / 一人之下).
        let known_non_anime_keys: HashSet<(String, String)> = if kind == "anime" {
            let mut set = HashSet::new();
            if let Some((_, _, disc)) = self.discover_cache.read().await.as_ref() {
                for c in disc.series.iter().chain(disc.variety.iter()) {
                    let norm = vod::normalize_dedup_title(&c.title);
                    if let Some(yr) = c.year.as_deref().and_then(|s| s.get(..4)) {
                        if norm.chars().count() >= 2 && yr.bytes().all(|b| b.is_ascii_digit()) {
                            set.insert((norm, yr.to_string()));
                        }
                    }
                }
            }
            set
        } else {
            HashSet::new()
        };

        // Apply fine-grained client-selected facet filters (kind, sub, region, year)
        cards.retain(|c| {
            if !ai_short_titles.is_empty() && matches!(c.kind.as_str(), "anime" | "series") {
                let norm = vod::normalize_dedup_title(&c.title);
                if ai_short_titles.contains(&norm) {
                    return false;
                }
            }
            if !known_non_anime_keys.is_empty() && c.kind == "anime" && !c.id.starts_with("db:") {
                let norm = vod::normalize_dedup_title(&c.title);
                let has_explicit_anim_tag = c.genres.iter().skip(1).any(|g| {
                    matches!(g.trim(), "动画" | "动漫" | "国漫" | "日漫" | "番剧")
                });
                if !has_explicit_anim_tag {
                    if let Some(yr) = c.year.as_deref().and_then(|s| s.get(..4)) {
                        if known_non_anime_keys.contains(&(norm, yr.to_string())) {
                            return false;
                        }
                    }
                }
            }
            if kind != "all" && c.kind != kind {
                return false;
            }
            if sub != "全部" {
                let sc = c.sub_category.as_deref().unwrap_or("");
                let g_match = c.genres.iter().any(|g| g.contains(sub));
                let r_match = sub == "华语电影"
                    && matches!(c.region.as_deref(), Some("中国大陆") | Some("中国港台"));
                if sc != sub && !g_match && !r_match {
                    return false;
                }
            }
            if region != "全部" && c.region.as_deref().unwrap_or("其他") != region {
                return false;
            }
            if year != "全部" {
                let y = c.year.as_deref().and_then(|s| s.parse::<u16>().ok());
                let ok = match (year, y) {
                    ("2026", Some(2026)) => true,
                    ("2025", Some(2025)) => true,
                    ("2024", Some(2024)) => true,
                    ("2023", Some(2023)) => true,
                    ("2020-2022", Some(v)) if (2020..=2022).contains(&v) => true,
                    ("更早", Some(v)) if v < 2020 => true,
                    _ => false,
                };
                if !ok {
                    return false;
                }
            }
            true
        });

        // Backfill any missing covers from already-indexed Douban/Bangumi/multi-source cards before sorting.
        {
            let idx = self.item_index.read().await;
            backfill_missing_posters(&mut cards, &idx);
        }

        // Always prioritize cards with valid covers ahead of coverless entries in every sort mode.
        match sort {
            "rating" => cards.sort_by(|a, b| {
                b.poster_url
                    .is_some()
                    .cmp(&a.poster_url.is_some())
                    .then_with(|| {
                        b.rating
                            .unwrap_or(0.0)
                            .partial_cmp(&a.rating.unwrap_or(0.0))
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
            }),
            "newest" => cards.sort_by(|a, b| {
                b.poster_url
                    .is_some()
                    .cmp(&a.poster_url.is_some())
                    .then_with(|| b.year.cmp(&a.year))
            }),
            _ => cards.sort_by(|a, b| {
                b.poster_url
                    .is_some()
                    .cmp(&a.poster_url.is_some())
                    .then_with(|| {
                        b.heat_score
                            .partial_cmp(&a.heat_score)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
            }),
        }

        let mut stale=false;
        if failed&&self.item_index.read().await.generation==suggestion_generation {
            if let Some((_,old))=&previous{
                let mut ids=cards.iter().map(|c|c.id.clone()).collect::<HashSet<_>>();
                let before=cards.len();
                cards.extend(old.items.iter().filter(|c|ids.insert(c.id.clone())).cloned());
                stale=cards.len()>before || old.has_more&&!has_more;
                has_more|=page<100&&old.has_more;
            }
        }
        let source_status=if failed&&cards.is_empty(){"unavailable"}else if failed{"partial"}else if cards.is_empty(){"empty"}else{"ready"};
        let mut resp = CatalogPageResponse {
            items: cards,
            page,
            has_more,
            filtered_low_quality: filtered_total,
            sources_queried: queried_sources.len(),
            sources_succeeded: successful.len(),sources_checked:checked_sources.len(),
            sources_failed:failed_sources.len(),sources_deferred:queried_sources.len().saturating_sub(checked_sources.len()),
            stale,
            source_status:source_status.into(),
            source_revision:self.revision_label(suggestion_generation),
        };
        // Never cache empty transient responses for 300s (prevents sticky "0 items" after upstream hiccups!)
        if !resp.items.is_empty() && !resp.stale {
            let idx = self.item_index.read().await;
            if idx.generation == suggestion_generation {
                self.catalog_page_cache
                    .write()
                    .await
                    .insert(cache_key, (Instant::now(), resp.clone()));
            }
        }
        let current=self.item_index.read().await.generation;
        if current!=suggestion_generation{resp.items.clear();resp.has_more=false;resp.stale=false;resp.source_status="changed".into();resp.source_revision=self.revision_label(current);}
        resp
    }

    /// Hybrid Personalized Affinity + Multi-Source Consensus Heat Recommendation Engine.
    pub async fn recommend_personalized(&self, req: &TasteProfileReq) -> RecommendResponse {
        let exclude: HashSet<&str> = req.exclude_ids.iter().map(String::as_str).collect();
        let disliked_titles: HashSet<String> = req
            .disliked_titles
            .iter()
            .map(|t| vod::normalize_dedup_title(t))
            .filter(|t| !t.is_empty())
            .collect();
        let has_taste = !req.kind_weights.is_empty()
            || !req.sub_weights.is_empty()
            || !req.genre_weights.is_empty()
            || !req.region_weights.is_empty();

        // Collect all indexed cards across ALL sources (Douban + 10 VOD stations + Bangumi)
        let pool: Vec<WebMediaCard> = {
            let idx = self.item_index.read().await;
            idx.values()
                .filter(|c| {
                    c.poster_url.is_some()
                        && !exclude.contains(c.id.as_str())
                        && (disliked_titles.is_empty()
                            || !disliked_titles.contains(&vod::normalize_dedup_title(&c.title)))
                })
                .cloned()
                .collect()
        };
        let pool_size = pool.len();

        // Compute top human-readable taste tags for UI transparency
        let mut top_tags: Vec<(String, f32)> = Vec::new();
        for (k, &w) in &req.sub_weights {
            if w > 0.5 {
                top_tags.push((k.clone(), w * 1.2));
            }
        }
        for (k, &w) in &req.genre_weights {
            if w > 0.5 && !top_tags.iter().any(|(t, _)| t == k) {
                top_tags.push((k.clone(), w));
            }
        }
        top_tags.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        let reason_tags: Vec<String> = if top_tags.is_empty() {
            vec!["全网实时热度".into(), "华语精选".into(), "多源口碑".into()]
        } else {
            top_tags.into_iter().take(3).map(|(k, _)| k).collect()
        };

        // Score every candidate: 55% personal affinity + 45% real-time multi-source heat + Chinese-first balance
        let mut scored: Vec<(f32, WebMediaCard)> = pool
            .into_iter()
            .map(|c| {
                let mut affinity = 0.0f32;
                if let Some(&w) = req.kind_weights.get(&c.kind) {
                    affinity += w * 14.0;
                }
                if let Some(sc) = c.sub_category.as_deref() {
                    if let Some(&w) = req.sub_weights.get(sc) {
                        affinity += w * 24.0;
                    }
                }
                if let Some(rg) = c.region.as_deref() {
                    if let Some(&w) = req.region_weights.get(rg) {
                        affinity += w * 10.0;
                    }
                }
                for g in &c.genres {
                    if let Some(&w) = req.genre_weights.get(g) {
                        affinity += w * 12.0;
                    }
                }

                // Multi-source real-time heat baseline (Chinese/Asian mainstream balance on cold start)
                let mut heat = c.heat_score.min(180.0);
                if c.source_label.contains("合并") {
                    heat += 22.0;
                }
                if matches!(c.region.as_deref(), Some("中国大陆") | Some("中国港台")) {
                    heat += 18.0;
                } else if matches!(c.region.as_deref(), Some("日本") | Some("韩国")) {
                    heat += 8.0;
                }
                if let Some(r) = c.rating {
                    heat += r * 4.5;
                }

                let total = if has_taste {
                    affinity.clamp(-180.0, 180.0) * 0.58 + heat * 0.42
                } else {
                    heat
                };
                (total, c)
            })
            .collect();

        scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

        // Diversity-aware selection so one category doesn't completely monopolize all slots
        let limit = req.limit.clamp(6, 24);
        let skip = req.offset;
        let mut picked = Vec::new();
        let mut seen_norm = HashSet::new();
        let mut kind_counts: HashMap<String, usize> = HashMap::new();
        let max_per_kind = if has_taste { (limit * 2) / 3 } else { (limit + 2) / 3 };

        let mut skipped = 0usize;
        for (_, card) in scored {
            let nk = vod::normalize_dedup_title(&card.title);
            if !seen_norm.insert(nk) {
                continue;
            }
            let kc = kind_counts.entry(card.kind.clone()).or_insert(0);
            if *kc >= max_per_kind && picked.len() + 3 < limit {
                continue;
            }
            if skipped < skip {
                skipped += 1;
                continue;
            }
            *kc += 1;
            picked.push(card);
            if picked.len() >= limit {
                break;
            }
        }

        RecommendResponse {
            items: picked,
            is_personalized: has_taste,
            reason_tags,
            pool_size,
        }
    }

    /// Balanced Chinese-First + Global Blockbuster Hero Spotlights paired strictly with verified VOD streams!
    async fn build_verified_hero(
        &self,
        sources: &[VodSourceConfig],
        filter_low_quality: bool,
        suggestion_generation: u64,
    ) -> Vec<WebMediaCard> {
        // Balanced: Chinese animated blockbuster + Top Chinese drama + Top 国漫 + Global Sci-Fi epics!
        let spotlights: &[(&str, &str, &str, &str, &str, Option<&str>)] = &[
            ("tt34956443", "movie", "哪吒之魔童闹海", "哪吒之魔童闹海", "2025", Some("华语电影")),
            ("tt11099394", "series", "庆余年 第一季", "庆余年", "2019", Some("国产剧")),
            ("tt29368186", "anime", "仙逆", "仙逆", "2023", Some("国漫")),
            ("tt15239678", "movie", "沙丘2", "沙丘2", "2024", Some("科幻片")),
            ("tt0816692", "movie", "星际穿越", "星际穿越", "2014", Some("科幻片")),
        ];

        let mut futs = Vec::new();
        for &(imdb, kind, cn_title, search_kw, expect_year, sub_cat) in spotlights {
            let http = self.http.clone();
            let srcs = sources.iter().take(6).cloned().collect::<Vec<_>>();
            futs.push(async move {
                let meta_kind = if kind == "anime" { "series" } else { kind };
                let meta_url = format!("https://v3-cinemeta.strem.io/meta/{meta_kind}/{imdb}.json");
                let enc = url::form_urlencoded::byte_serialize(search_kw.as_bytes()).collect::<String>();
                let q_str = format!("ac=detail&wd={enc}");

                let meta_fut = async {
                    let r = http.get(&meta_url).timeout(Duration::from_secs(4)).send().await.ok()?;
                    r.json::<Value>().await.ok()
                };
                let vod_futs = srcs.iter().map(|s| {
                    let h = http.clone();
                    let s2 = s.clone();
                    let q2 = q_str.clone();
                    async move { vod::fetch_vod_query(&h, &s2, &q2, filter_low_quality).await.0 }
                });

                let (meta_opt, vod_vecs) =
                    tokio::join!(meta_fut, futures_util::future::join_all(vod_futs));

                let mut raw: Vec<_> = vod_vecs.into_iter().flatten().collect();
                let norm_kw = vod::normalize_dedup_title(search_kw);
                raw.retain(|r| {
                    let nt = vod::normalize_dedup_title(&r.title);
                    let title_ok = nt == norm_kw || nt.starts_with(&norm_kw);
                    let year_ok = r
                        .year
                        .as_deref()
                        .and_then(|y| y.parse::<i32>().ok())
                        .zip(expect_year.parse::<i32>().ok())
                        .map(|(ry, ey)| (ry - ey).abs() <= 3)
                        .unwrap_or(true);
                    title_ok && year_ok
                });
                let mut merged = vod::dedup_and_merge(raw);
                merged.sort_by(|a, b| {
                    let ea = vod::normalize_dedup_title(&a.card.title) == norm_kw;
                    let eb = vod::normalize_dedup_title(&b.card.title) == norm_kw;
                    eb.cmp(&ea).then_with(|| b.lines.len().cmp(&a.lines.len()))
                });
                let mut agg = merged.into_iter().next()?;
                agg.card.title = cn_title.to_string();
                agg.card.kind = kind.to_string();
                if let Some(sc) = sub_cat {
                    agg.card.sub_category = Some(sc.to_string());
                }

                if let Some(meta) = meta_opt.and_then(|v| v.get("meta").cloned()) {
                    if let Some(bg) = meta.get("background").and_then(|x| x.as_str()) {
                        agg.card.backdrop_url = Some(bg.to_string());
                    }
                    if let Some(lg) = meta.get("logo").and_then(|x| x.as_str()) {
                        agg.card.clear_logo_url = Some(lg.to_string());
                    }
                    if let Some(r) = meta
                        .get("imdbRating")
                        .and_then(|x| x.as_str())
                        .and_then(|s| s.parse::<f32>().ok())
                    {
                        agg.card.rating = Some(r);
                    }
                    if let Some(y) = meta
                        .get("year")
                        .and_then(|x| x.as_str())
                        .and_then(|s| s.get(0..4))
                    {
                        agg.card.year = Some(y.to_string());
                    }
                }
                Some(agg)
            });
        }

        let resolved: Vec<AggregatedVodItem> = futures_util::future::join_all(futs)
            .await
            .into_iter()
            .flatten()
            .collect();

        let mut cards = Vec::new();
        let mut vidx = self.vod_index.write().await;
        let mut cidx = self.item_index.write().await;
        let mut fb = self.poster_fallbacks.write().await;
        if cidx.generation!=suggestion_generation{return Vec::new();}
        for agg in resolved {
            record_agg_fallbacks(&mut fb, &agg);
            cards.push(agg.card.clone());
            cidx.insert_at(suggestion_generation, agg.card.clone(), Some(all_lines_low_quality(&agg)));
            vidx.insert(agg.card.id.clone(), agg);
        }
        cards
    }

    pub async fn search_all(
        &self,
        query: &str,
        filter_low_quality: bool,
    ) -> (Vec<WebMediaCard>, SearchFilterStats) {
        let (cards,stats,_)=self.search_all_inner(query,filter_low_quality,false).await;(cards,stats)
    }

    async fn search_all_inner(
        &self,
        query: &str,
        filter_low_quality: bool,
        include_cooled_down: bool,
    ) -> (Vec<WebMediaCard>, SearchFilterStats,bool) {
        let suggestion_generation = self.item_index.read().await.generation;
        let q = query.trim();
        if q.is_empty() {
            return (
                Vec::new(),
                SearchFilterStats {
                    raw_count: 0,
                    merged_count: 0,
                    filtered_low_quality: 0,
                    sources_queried: 0,
                },false,
            );
        }

        let enabled_raw: Vec<VodSourceConfig> = self
            .vod_sources
            .read()
            .await
            .iter()
            .filter(|s| s.enabled && vod::is_maccms_source(s))
            .cloned()
            .collect();
        // Skip circuit-broken stations unless running a deep rescue pass!
        let enabled = if include_cooled_down {
            enabled_raw
        } else {
            self.select_healthy_sources(enabled_raw).await
        };

        let mapped_cn = map_english_query_to_cn(q);
        let effective_q = mapped_cn.unwrap_or(q);
        let encoded = url::form_urlencoded::byte_serialize(effective_q.as_bytes()).collect::<String>();
        let params = format!("ac=detail&wd={encoded}");

        let sem = Arc::new(tokio::sync::Semaphore::new(28));
        let mut futs = futures_util::stream::FuturesUnordered::new();
        for src in enabled.iter() {
            let http = self.http.clone();
            let s = src.clone();
            let p = params.clone();
            let sem = sem.clone();
            futs.push(async move {
                let _permit = sem.acquire_owned().await.ok();
                let sid = s.id.clone();
                let (items,filt,lat,more)=vod::fetch_vod_query_page(&http,&s,&p,filter_low_quality).await;
                (sid,items,filt,lat,more)
            });
        }

        let mut raw_all=Vec::new();let mut filtered_total=0usize;let mut finished=0usize;let mut proven_complete=true;
        let deadline=tokio::time::Instant::now()+Duration::from_millis(3600);
        use futures_util::StreamExt;
        while let Ok(Some((sid,items,filt,lat,more)))=tokio::time::timeout_at(deadline,futs.next()).await{
            finished+=1;proven_complete&=lat.is_some()&&more==Some(false);
            self.record_source_health_at(suggestion_generation,&sid,lat.is_some(),lat).await;
            raw_all.extend(items);filtered_total+=filt;
        }
        proven_complete&=finished==enabled.len()&&!enabled.is_empty();

        let raw_count = raw_all.len() + filtered_total;
        let q_lower = effective_q.to_ascii_lowercase();
        let orig_lower = q.to_ascii_lowercase();
        let q_norm = vod::normalize_dedup_title(effective_q);

        let before_rel = raw_all.len();
        raw_all.retain(|item| {
            let t = item.title.to_ascii_lowercase();
            let nt = vod::normalize_dedup_title(&item.title);
            let sub = item.sub_title.as_deref().unwrap_or("").to_ascii_lowercase();
            let cast_hit = item
                .cast
                .iter()
                .any(|c| c.to_ascii_lowercase().contains(&q_lower) || c.to_ascii_lowercase().contains(&orig_lower));
            t.contains(&q_lower)
                || t.contains(&orig_lower)
                || (!q_norm.is_empty() && nt.contains(&q_norm))
                || sub.contains(&q_lower)
                || sub.contains(&orig_lower)
                || cast_hit
        });
        filtered_total += before_rel.saturating_sub(raw_all.len());

        let health_snap = self.playback_source_health.read().await.clone();
        let mut merged = vod::dedup_and_merge(raw_all);
        for agg in &mut merged {
            vod::rank_vod_lines(&mut agg.lines, &health_snap);
        }
        merged.sort_by(|a, b| {
            let sa = search_vod_score(a, &q_lower, &orig_lower);
            let sb = search_vod_score(b, &q_lower, &orig_lower);
            sb.cmp(&sa)
        });

        proven_complete&=merged.len()<=48;
        let mut results = Vec::new();
        {
            let mut vidx = self.vod_index.write().await;
            let mut cidx = self.item_index.write().await;
            let mut fb = self.poster_fallbacks.write().await;
            if cidx.generation==suggestion_generation{
                for agg in merged.into_iter().take(48) {
                    record_agg_fallbacks(&mut fb, &agg);
                    results.push(agg.card.clone());
                    cidx.insert_at(suggestion_generation, agg.card.clone(), Some(all_lines_low_quality(&agg)));
                    vidx.insert(agg.card.id.clone(), agg);
                }
                backfill_missing_posters(&mut results, &cidx);
            }
        }

        let stats = SearchFilterStats {
            raw_count,
            merged_count: results.len(),
            filtered_low_quality: filtered_total,
            sources_queried: enabled.len(),
        };
        let current=self.item_index.read().await.generation;
        if current!=suggestion_generation{results.clear();proven_complete=false;}
        (results,stats,proven_complete)
    }

    async fn enrich_agg_across_all_sources(
        &self,
        id: &str,
        mut agg: AggregatedVodItem,
        budget_ms: u64,
        early_stop_lines: usize,
        filter_low_quality: bool,
        include_cooled_down: bool,
        generation:u64,
    ) -> AggregatedVodItem {
        if self.item_index.read().await.generation!=generation{agg.lines.clear();return agg;}
        let existing_base_ids: HashSet<String> = agg
            .lines
            .iter()
            .map(|l|vod::vod_line_base_id(&l.source_id).to_owned())
            .collect();
        let enabled_raw: Vec<VodSourceConfig> = self
            .vod_sources
            .read()
            .await
            .iter()
            .filter(|s| s.enabled && vod::is_maccms_source(s) && !existing_base_ids.contains(&s.id))
            .cloned()
            .collect();
        if enabled_raw.is_empty() {
            let health_snap = self.playback_source_health.read().await.clone();
            vod::rank_vod_lines(&mut agg.lines, &health_snap);
            return agg;
        }
        // Skip circuit-broken dead stations unless doing a deep rescue pass
        let enabled = if include_cooled_down {
            enabled_raw
        } else {
            self.select_healthy_sources(enabled_raw).await
        };

        let clean_title = strip_deep_search_title(&agg.card.title);
        let query_title = if clean_title.chars().count() >= 2 {
            clean_title.as_str()
        } else {
            agg.card.title.trim()
        };
        let encoded = url::form_urlencoded::byte_serialize(query_title.as_bytes()).collect::<String>();
        let params = format!("ac=detail&wd={encoded}");
        let exact_id=agg.card.id.clone();

        let sem = Arc::new(tokio::sync::Semaphore::new(24));
        let mut futs = futures_util::stream::FuturesUnordered::new();
        for src in enabled.into_iter().take(if include_cooled_down { 48 } else { 36 }) {
            let http = self.http.clone();
            let p = params.clone();
            let sem = sem.clone();
            futs.push(async move {
                let _permit = sem.acquire_owned().await.ok();
                let sid = src.id.clone();
                let (items, _, lat) = vod::fetch_vod_query(&http, &src, &p, filter_low_quality).await;
                (sid, items, lat)
            });
        }

        let mut matched_lines = Vec::new();
        let mut inferred_year: Option<String> = agg.card.year.clone();
        let mut dated_candidates_for_yearless: Vec<(Option<String>, Option<String>, vod::VodLineEpisodes)> = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(budget_ms);
        use futures_util::StreamExt;
        let target_norm = vod::normalize_dedup_title(&agg.card.title);
        while let Ok(Some((sid, items, lat))) = tokio::time::timeout_at(deadline, futs.next()).await {
            self.record_source_health_at(generation,&sid,lat.is_some(),lat).await;
            for item in items {
                // Match exact canonical work ID, or allow safe no-year merge when a station
                // omitted `vod_year` on the exact same normalized title and media kind.
                let exact_match = vod::vod_work_id(&item) == exact_id;
                let same_norm_kind = item.kind == agg.card.kind
                    && !target_norm.is_empty()
                    && vod::normalize_dedup_title(&item.title) == target_norm;
                let safe_noyear_match = !exact_match && item.year.is_none() && same_norm_kind;
                // When the base card itself came from a yearless station (`:p<hash>`), collect
                // exact-title dated matches so we can unify on the consensus/latest year without mixing remakes.
                if !exact_match && !safe_noyear_match && agg.card.year.is_none() && same_norm_kind {
                    dated_candidates_for_yearless.push((item.year.clone(), item.poster_url.clone(), item.line));
                    continue;
                }
                if exact_match || safe_noyear_match {
                    if let Some(pic) = item.poster_url.clone() {
                        match agg.card.poster_url.clone() {
                            None => {
                                agg.card.poster_url = Some(pic.clone());
                                if agg.card.backdrop_url.is_none() {
                                    agg.card.backdrop_url = Some(pic);
                                }
                            }
                            Some(cur) if cur != pic => {
                                if vod::poster_cdn_score(&pic) > vod::poster_cdn_score(&cur) {
                                    if !agg.poster_fallbacks.contains(&cur) {
                                        agg.poster_fallbacks.push(cur);
                                    }
                                    agg.card.poster_url = Some(pic.clone());
                                    if agg.card.backdrop_url.is_none() {
                                        agg.card.backdrop_url = Some(pic);
                                    }
                                } else if !agg.poster_fallbacks.contains(&pic) {
                                    agg.poster_fallbacks.push(pic);
                                }
                            }
                            _ => {}
                        }
                    }
                    matched_lines.push(item.line);
                }
            }
            if agg.lines.len() + matched_lines.len() >= early_stop_lines {
                break;
            }
        }
        if agg.card.year.is_none() && !dated_candidates_for_yearless.is_empty() {
            // Pick the single year with the most station consensus (tie-break by newest year)
            // so a yearless `:p<hash>` card can aggregate multi-station lines without mixing remakes.
            let mut year_counts: HashMap<String, usize> = HashMap::new();
            for (yr_opt, _, _) in &dated_candidates_for_yearless {
                if let Some(y) = yr_opt {
                    *year_counts.entry(y.clone()).or_insert(0) += 1;
                }
            }
            if let Some((best_year, _)) = year_counts
                .into_iter()
                .max_by(|(ya, ca), (yb, cb)| ca.cmp(cb).then_with(|| ya.cmp(yb)))
            {
                inferred_year = Some(best_year.clone());
                for (yr_opt, pic_opt, line) in dated_candidates_for_yearless {
                    if yr_opt.as_deref() == Some(best_year.as_str()) {
                        if let Some(pic) = pic_opt {
                            if agg.card.poster_url.is_none() {
                                agg.card.poster_url = Some(pic.clone());
                                if agg.card.backdrop_url.is_none() {
                                    agg.card.backdrop_url = Some(pic);
                                }
                            } else if !agg.poster_fallbacks.contains(&pic) {
                                agg.poster_fallbacks.push(pic);
                            }
                        }
                        matched_lines.push(line);
                    }
                }
            }
        }
        if agg.card.year.is_none() && inferred_year.is_some() {
            agg.card.year = inferred_year;
        }

        let health_snap = self.playback_source_health.read().await.clone();
        vod::merge_lines_into_agg(&mut agg, matched_lines, &health_snap);
        let mut vidx=self.vod_index.write().await;let cidx=self.item_index.read().await;
        if cidx.generation!=generation{agg.lines.clear();return agg;}
        {
            let mut fb = self.poster_fallbacks.write().await;
            record_agg_fallbacks(&mut fb, &agg);
        }
        self.enriched_vod_ids.write().await.insert(id.to_string(),Instant::now());
        vidx.insert(id.to_string(),agg.clone());
        agg
    }

    fn spawn_background_enrich(&self,id:String,agg:AggregatedVodItem,generation:u64){
        let this = self.clone();
        tokio::spawn(async move {
            {
                let mut inflight = this.enriching_inflight.write().await;
                if !inflight.insert((id.clone(),generation)) {
                    return;
                }
            }
            let _ = this
                .enrich_agg_across_all_sources(&id,agg,3600,32,true,false,generation)
                .await;
            this.enriching_inflight.write().await.remove(&(id,generation));
        });
    }

    pub async fn force_enrich_detail(&self, kind: &str, id: &str) -> Option<WebDetailResponse> {
        self.force_enrich_detail_with_title(kind, id, None).await
    }

    pub async fn force_enrich_detail_with_title(
        &self,
        kind: &str,
        id: &str,
        title_hint: Option<&str>,
    ) -> Option<WebDetailResponse> {
        if crate::ai_short_catalog::is_ai_short_id(id) {
            return if kind == "series" { self.ai_short_detail(id).await.map(|(d,_)|d) } else { None };
        }
        let generation=self.item_index.read().await.generation;
        self.enriched_vod_ids.write().await.remove(id);
        // Drop vod_index read guard BEFORE awaiting enrichment (prevents RwLock self-deadlock!)
        let existing_agg = { self.vod_index.read().await.get(id).cloned() };
        if let Some(agg) = existing_agg {
            if agg.card.kind!=kind{return None;}
            let mut enriched = self
                .enrich_agg_across_all_sources(id,agg,3400,24,true,false,generation)
                .await;
            if enriched.lines.is_empty() {
                enriched = self
                    .enrich_agg_across_all_sources(id,enriched,4200,16,false,true,generation)
                    .await;
            }
            if self.item_index.read().await.generation!=generation{return None;}
            let (episodes, streams) = if enriched.lines.is_empty(){(vec![],vec![])}else{vod::build_vod_detail_parts(&enriched)};
            let danmaku_samples = build_cinema_danmaku(&enriched.card.title);
            return Some(WebDetailResponse {
                item: enriched.card,
                episodes,
                streams,
                danmaku_samples,
            });
        }
        self.get_detail_inner(kind, id, title_hint, true).await
    }

    pub async fn get_detail(&self, kind: &str, id: &str) -> Option<WebDetailResponse> {
        self.get_detail_inner(kind, id, None, false).await
    }

    pub async fn get_detail_with_title(
        &self,
        kind: &str,
        id: &str,
        title_hint: Option<&str>,
    ) -> Option<WebDetailResponse> {
        self.get_detail_inner(kind, id, title_hint, false).await
    }

    async fn get_detail_inner(
        &self,
        kind: &str,
        id: &str,
        title_hint: Option<&str>,
        deep_rescue: bool,
    ) -> Option<WebDetailResponse> {
        if crate::ai_short_catalog::is_ai_short_id(id) {
            return if kind == "series" { self.ai_short_detail(id).await.map(|(d,_)|d) } else { None };
        }
        let generation=self.item_index.read().await.generation;
        // CRITICAL: Always clone & drop the RwLockReadGuard BEFORE any .await or write()!
        let existing_agg = { self.vod_index.read().await.get(id).cloned() };
        if let Some(mut agg) = existing_agg {
            if agg.card.kind!=kind{return None;}
            let recently_enriched = {
                self.enriched_vod_ids
                    .read()
                    .await
                    .get(id)
                    .is_some_and(|ts| ts.elapsed() < Duration::from_secs(1200))
            };
            if agg.lines.is_empty() || (agg.lines.len() < 8 && (!recently_enriched || deep_rescue)) {
                let budget = if agg.lines.is_empty() { 2600 } else { 1800 };
                agg = self
                    .enrich_agg_across_all_sources(id,agg,budget,24,true,deep_rescue,generation)
                    .await;
                if agg.lines.is_empty() {
                    agg = self
                        .enrich_agg_across_all_sources(id,agg,3600,24,false,true,generation)
                        .await;
                }
            } else {
                let health_snap = self.playback_source_health.read().await.clone();
                vod::rank_vod_lines(&mut agg.lines, &health_snap);
                // Instant 0ms detail load when >= 8 lines exist; silently enrich remaining sources in background!
                if agg.lines.len() < 24 && !recently_enriched {
                    self.spawn_background_enrich(id.to_string(),agg.clone(),generation);
                }
            }
            if self.item_index.read().await.generation!=generation{return None;}
            self.curate_vod_detail_lines(&mut agg).await;
            let (episodes,streams)=if agg.lines.is_empty(){(vec![],vec![])}else{vod::build_vod_detail_parts(&agg)};
            let danmaku_samples = build_cinema_danmaku(&agg.card.title);
            return Some(WebDetailResponse {
                item: agg.card,
                episodes,
                streams,
                danmaku_samples,
            });
        }

        let base_card = match { self.item_index.read().await.get(id).cloned() } {
            Some(c) => c,
            None => {
                // Recover seamlessly when a client opens a cached card or `vod:<kind>:<title>` after restart
                let inferred_title = title_hint
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .or_else(|| {
                        let rest = id.strip_prefix("vod:")?;
                        let (id_kind,t)=rest.split_once(':')?;
                        if id_kind!=kind{return None;}
                        let trimmed=if canonical_vod_id(id){t.rsplit_once(':')?.0}else{t}.trim();
                        if trimmed.is_empty()||trimmed.len()==65&&trimmed.starts_with('h')&&trimmed[1..].bytes().all(|b|b.is_ascii_hexdigit()){None}else{Some(trimmed.to_owned())}
                    })?;
                let norm_kind = if kind.trim().is_empty() { "movie" } else { kind.trim() };
                WebMediaCard {
                    id: id.to_string(),
                    kind: norm_kind.to_string(),
                    sub_category: None,
                    region: None,
                    heat_score: 70.0,
                    title: inferred_title,
                    original_title: None,
                    year: if canonical_vod_id(id){id.rsplit_once(':').and_then(|(_,suffix)|suffix.strip_prefix('y')).map(str::to_owned)}else{None},
                    rating: None,
                    overview: "正在核对同一作品的已知片源…".into(),
                    genres: Vec::new(),
                    poster_url: None,
                    backdrop_url: None,
                    clear_logo_url: None,
                    runtime: None,
                    cast: Vec::new(),
                    director: Vec::new(),
                    awards: None,
                    badges: Vec::new(),
                    source_label: "全网深度检索".into(),
                    local_path: None,
                }
            }
        };
        if base_card.kind!=kind{return None;}
        let is_editorial_card = id.starts_with("db:") || id.starts_with("bgm:");
        // Fast 0ms path: if an editorial Douban/Bangumi card's exact title is already indexed
        // with playable streams in `vod_index`, resolve immediately without waiting for network!
        let mut matched_agg = if is_editorial_card {
            let vidx = self.vod_index.read().await;
            let all_cards: Vec<WebMediaCard> = vidx.values().map(|a| a.card.clone()).collect();
            recovery_match(&base_card, id, &all_cards, &vidx, false)
        } else {
            None
        };
        // Recover an exact canonical work, editorial Douban/Bangumi recommendation, known-year
        // exact metadata work, or unambiguous legacy identity via multi-source search.
        let query=base_card.title.clone();
        let stripped=strip_deep_search_title(&query);
        if matched_agg.is_none() {
            let (matched_cards,_,complete)=self.search_all_inner(&query,true,deep_rescue).await;
            let vidx=self.vod_index.read().await;
            matched_agg = recovery_match(&base_card,id,&matched_cards,&vidx,complete);
        }
        if matched_agg.is_none()&&(canonical_vod_id(id)||is_editorial_card)&&stripped!=query&&stripped.chars().count()>=2{
            let (cards,_,complete)=self.search_all_inner(&stripped,true,deep_rescue).await;
            let vidx=self.vod_index.read().await;
            matched_agg=recovery_match(&base_card,id,&cards,&vidx,complete);
        }
        // For brand-new trending Douban/Bangumi hits that only have newly uploaded releases,
        // retry once with `filter_low_quality = false` instead of returning zero streams.
        if matched_agg.is_none() && is_editorial_card {
            let q2 = if stripped.chars().count() >= 2 { stripped.as_str() } else { query.as_str() };
            let (cards,_,complete)=self.search_all_inner(q2,false,true).await;
            let vidx=self.vod_index.read().await;
            matched_agg=recovery_match(&base_card,id,&cards,&vidx,complete);
        }
        if self.item_index.read().await.generation!=generation{return None;}

        if let Some(mut agg) = matched_agg {
            if let Some(base_pic) = base_card.poster_url.clone() {
                if let Some(old_pic) = agg.card.poster_url.clone() {
                    if old_pic != base_pic && !agg.poster_fallbacks.contains(&old_pic) {
                        agg.poster_fallbacks.push(old_pic);
                    }
                }
                agg.card.poster_url = Some(base_pic);
                let mut fb = self.poster_fallbacks.write().await;
                record_agg_fallbacks(&mut fb, &agg);
            }
            if base_card.rating.is_some() {
                agg.card.rating = base_card.rating;
            }
            if base_card.sub_category.is_some() && agg.card.sub_category.is_none() {
                agg.card.sub_category = base_card.sub_category.clone();
            }
            if self.item_index.read().await.generation!=generation{return None;}
            self.curate_vod_detail_lines(&mut agg).await;
            let (episodes,streams)=if agg.lines.is_empty(){(vec![],vec![])}else{vod::build_vod_detail_parts(&agg)};
            let danmaku_samples = build_cinema_danmaku(&agg.card.title);
            // Do not silently persist a legacy alias with unknown identity. Cache canonical,
            // known-year, and editorial Douban/Bangumi cards so repeat playback is instant.
            if canonical_vod_id(id)||base_card.year.is_some()||is_editorial_card{let mut vidx=self.vod_index.write().await;let cidx=self.item_index.read().await;if cidx.generation!=generation{return None;}vidx.insert(id.to_owned(),agg.clone());}
            return Some(WebDetailResponse {
                item: agg.card,
                episodes,
                streams,
                danmaku_samples,
            });
        }

        Some(WebDetailResponse {
            item: base_card.clone(),
            episodes: Vec::new(),
            streams: Vec::new(),
            danmaku_samples: build_cinema_danmaku(&base_card.title),
        })
    }

    async fn fetch_douban_hot(
        &self,
        db_type: &str,
        tag: &str,
        kind: &str,
        sub_cat: Option<&str>,
        region: Option<&str>,
        limit: usize,
    ) -> Result<Vec<WebMediaCard>, String> {
        let enc_tag = url::form_urlencoded::byte_serialize(tag.as_bytes()).collect::<String>();
        let url = format!(
            "https://movie.douban.com/j/search_subjects?type={db_type}&tag={enc_tag}&sort=recommend&page_limit={limit}&page_start=0"
        );
        let resp = self
            .http
            .get(&url)
            .header(reqwest::header::USER_AGENT, UA)
            .header(reqwest::header::REFERER, "https://movie.douban.com/")
            .timeout(Duration::from_secs(6))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let val: Value = resp.json().await.map_err(|e| e.to_string())?;
        let Some(arr) = val.get("subjects").and_then(|x| x.as_array()) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for (rank, s) in arr.iter().enumerate() {
            let id = s.get("id").and_then(|x| x.as_str()).unwrap_or("");
            let title = s.get("title").and_then(|x| x.as_str()).unwrap_or("").trim();
            if id.is_empty() || title.is_empty() {
                continue;
            }
            let rate = s
                .get("rate")
                .and_then(|x| x.as_str())
                .and_then(|r| r.parse::<f32>().ok())
                .filter(|&f| f > 0.5);
            let cover = s
                .get("cover")
                .and_then(|x| x.as_str())
                .filter(|u| u.starts_with("http"))
                .map(String::from);
            let is_new = s.get("is_new").and_then(|x| x.as_bool()).unwrap_or(false);
            let mut genres = vec![sub_cat.unwrap_or(tag).to_string()];
            if is_new {
                genres.push("新片".into());
            }
            let heat = 115.0 - (rank as f32 * 2.2) + rate.unwrap_or(7.0) * 5.0;
            out.push(WebMediaCard {
                id: format!("db:{kind}:{id}"),
                kind: kind.to_string(),
                sub_category: sub_cat.map(String::from),
                region: region.map(String::from),
                heat_score: heat,
                title: title.to_string(),
                original_title: None,
                year: None,
                rating: rate,
                overview: format!("豆瓣{tag}实时热榜佳作，点击智能匹配 10 大高清资源站正片线路。"),
                genres,
                poster_url: cover.clone(),
                backdrop_url: cover,
                clear_logo_url: None,
                runtime: if is_new { Some("热映新片".into()) } else { None },
                cast: Vec::new(),
                director: Vec::new(),
                awards: None,
                badges: vec!["实时热榜".into()],
                source_label: "多源热榜 · 自动匹配正片".into(),
                local_path: None,
            });
        }
        Ok(out)
    }

    async fn fetch_bangumi_calendar(&self) -> Result<Vec<CalendarDayDto>, String> {
        let resp = self
            .http
            .get("https://api.bgm.tv/calendar")
            .header(reqwest::header::USER_AGENT, "PersonalCinema/0.3")
            .timeout(Duration::from_secs(8))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let arr: Vec<Value> = resp.json().await.map_err(|e| e.to_string())?;
        let mut days = Vec::new();
        for day in arr {
            let weekday_id = day
                .pointer("/weekday/id")
                .and_then(|x| x.as_u64())
                .unwrap_or(1) as u8;
            let weekday_cn = day
                .pointer("/weekday/cn")
                .and_then(|x| x.as_str())
                .unwrap_or("今日")
                .to_string();
            let mut items = Vec::new();
            if let Some(list) = day.get("items").and_then(|x| x.as_array()) {
                for item in list.iter().take(18) {
                    let id = item.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
                    let name_cn = item
                        .get("name_cn")
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.trim().is_empty());
                    let name_jp = item.get("name").and_then(|x| x.as_str()).unwrap_or("新番");
                    let title = name_cn.unwrap_or(name_jp).to_string();
                    let poster = item
                        .pointer("/images/large")
                        .or_else(|| item.pointer("/images/common"))
                        .and_then(|x| x.as_str())
                        .map(|s| s.replace("http://", "https://"));
                    let rating = item
                        .pointer("/rating/score")
                        .and_then(|x| x.as_f64())
                        .map(|f| f as f32)
                        .filter(|&r| r > 0.0);
                    let year = item
                        .get("air_date")
                        .and_then(|x| x.as_str())
                        .and_then(|s| s.get(0..4))
                        .map(String::from);

                    items.push(WebMediaCard {
                        id: format!("bgm:{id}"),
                        kind: "anime".into(),
                        sub_category: Some("日漫".into()),
                        region: Some("日本".into()),
                        heat_score: 75.0 + rating.unwrap_or(6.5) * 4.0,
                        title,
                        original_title: Some(name_jp.to_string()),
                        year,
                        rating,
                        overview: format!("{weekday_cn} 更新连载番剧，点击自动匹配多源高清正片线路。"),
                        genres: vec!["日漫".into(), weekday_cn.clone()],
                        poster_url: poster.clone(),
                        backdrop_url: poster,
                        clear_logo_url: None,
                        runtime: Some(format!("{weekday_cn}更新")),
                        cast: Vec::new(),
                        director: Vec::new(),
                        awards: None,
                        badges: vec!["当季新番".into()],
                        source_label: "番剧放送表 · 自动匹配正片".into(),
                        local_path: None,
                    });
                }
            }
            days.push(CalendarDayDto {
                weekday_id,
                weekday_cn,
                items,
            });
        }
        Ok(days)
    }
}

/// Matches a MacCMS station's live `?ac=list` `class` list against `(kind, sub)` while
/// strictly excluding blocked, adult, commentary, trailer, and AI/short-drama buckets.
fn match_dynamic_type_ids(classes: &[(String, String)], kind: &str, sub: &str) -> Vec<String> {
    let mut matched = Vec::new();
    let mut push_id = |tid: &str| {
        if matched.len() < 4 && !matched.iter().any(|x| x == tid) {
            matched.push(tid.to_string());
        }
    };
    for (tid, raw_name) in classes {
        let n = raw_name.trim();
        if n.is_empty()
            || vod::is_blocked_category(n, "")
            || crate::ai_short_core::explicit_ai_drama(n).is_some()
            || n.contains("短剧")
            || n.contains("漫剧")
            || n.contains("解说")
            || n.contains("预告")
        {
            continue;
        }
        let is_anime_cat = n.contains("动漫") || n.contains("动画") || n.contains("番剧") || n.contains("国漫") || n.contains("日漫") || n.contains("美漫");
        let is_anime_movie = (n.contains("动漫") || n.contains("动画")) && (n.contains("电影") || n.contains("片") || n.contains("剧场"));
        let is_variety_cat = n.contains("综艺") || n.contains("真人秀") || n.contains("脱口秀");
        let is_series_cat = !is_anime_cat && !is_variety_cat && (n.contains("剧") || n.contains("连续"));
        let is_movie_cat = (!is_anime_cat || is_anime_movie) && !is_variety_cat && !is_series_cat && (n.contains("片") || n.contains("电影") || n.contains("纪录") || n.contains("记录"));

        let ok = match (kind, sub) {
            ("anime", "国漫") | ("all", "国漫") => is_anime_cat && !is_anime_movie && (n.contains("国产") || n.contains("中国") || n.contains("国漫") || n.contains("大陆")),
            ("anime", "日漫") | ("all", "日漫") => is_anime_cat && !is_anime_movie && (n.contains("日本") || n.contains("日漫") || n.contains("日韩")),
            ("anime", "欧美动漫") | ("all", "欧美动漫") => is_anime_cat && !is_anime_movie && (n.contains("欧美") || n.contains("美漫")),
            ("anime", "动漫电影") | ("all", "动漫电影") => is_anime_movie,
            ("anime", "全部") => is_anime_cat && !is_anime_movie && (n.contains("国产") || n.contains("中国") || n.contains("国漫") || n.contains("日本") || n.contains("日漫") || n.contains("日韩") || n.contains("欧美")),
            ("series", "国产剧") | ("all", "国产剧") => is_series_cat && (n.contains("国产") || n.contains("大陆") || n.contains("内地")),
            ("series", "韩剧") | ("all", "韩剧") => is_series_cat && n.contains("韩"),
            ("series", "日剧") | ("all", "日剧") => is_series_cat && n.contains("日") && !n.contains("日韩"),
            ("series", "欧美剧") | ("all", "欧美剧") => is_series_cat && (n.contains("欧美") || n.contains("美剧")),
            ("series", "港台剧") | ("all", "港台剧") => is_series_cat && (n.contains("港") || n.contains("台")),
            ("series", "泰剧") | ("all", "泰剧") => is_series_cat && n.contains("泰"),
            ("series", "全部") => is_series_cat && (n.contains("国产") || n.contains("大陆") || n.contains("内地") || n.contains("韩") || n.contains("欧美") || n.contains("美剧")),
            ("variety", "大陆综艺") | ("all", "大陆综艺") => is_variety_cat && (n.contains("大陆") || n.contains("国产") || n == "综艺"),
            ("variety", "日韩综艺") | ("all", "日韩综艺") => is_variety_cat && (n.contains("日韩") || n.contains("韩")),
            ("variety", "港台综艺") | ("all", "港台综艺") => is_variety_cat && n.contains("港台"),
            ("variety", "欧美综艺") | ("all", "欧美综艺") => is_variety_cat && n.contains("欧美"),
            ("variety", "全部") => is_variety_cat,
            ("movie", "动作片") | ("all", "动作片") => is_movie_cat && n.contains("动作"),
            ("movie", "喜剧片") | ("all", "喜剧片") => is_movie_cat && n.contains("喜剧"),
            ("movie", "爱情片") | ("all", "爱情片") => is_movie_cat && n.contains("爱情"),
            ("movie", "科幻片") | ("all", "科幻片") => is_movie_cat && n.contains("科幻"),
            ("movie", "恐怖片") | ("all", "恐怖片") => is_movie_cat && n.contains("恐怖"),
            ("movie", "剧情片") | ("all", "剧情片") => is_movie_cat && n.contains("剧情"),
            ("movie", "战争片") | ("all", "战争片") => is_movie_cat && n.contains("战争"),
            ("movie", "悬疑片") | ("all", "悬疑片") => is_movie_cat && n.contains("悬疑"),
            ("movie", "纪录片") | ("all", "纪录片") => is_movie_cat && (n.contains("纪录") || n.contains("记录")),
            ("movie", "动画片") | ("all", "动画片") => is_anime_movie,
            ("movie", "全部") | ("movie", "华语电影") | ("all", "华语电影") => is_movie_cat && (n == "电影" || n == "电影片" || n.contains("动作") || n.contains("科幻") || n.contains("剧情")),
            ("all", "全部") => (is_series_cat && (n.contains("国产") || n.contains("大陆")))
                || (is_anime_cat && !is_anime_movie && (n.contains("国产") || n.contains("国漫") || n.contains("日本") || n.contains("日漫")))
                || (is_movie_cat && (n == "电影" || n.contains("动作"))),
            _ => false,
        };
        if ok {
            push_id(tid);
        }
    }
    matched
}

/// Exact MacCMS v10 `type_id` router per verified live station for full paginated sub-category browsing!
fn resolve_vod_type_ids(source_id: &str, kind: &str, sub: &str) -> Vec<&'static str> {
    match source_id {
        "vod:huya" | "vod:jinying" => match (kind, sub) {
            ("all", "全部") => vec!["2", "1", "24", "25", "27"],
            ("all", "国漫") | ("anime", "国漫") => vec!["24"],
            ("all", "日漫") | ("anime", "日漫") => vec!["25"],
            ("all", "欧美动漫") | ("anime", "欧美动漫") => vec!["26"],
            ("all", "动漫电影") | ("anime", "动漫电影") => vec!["23"],
            ("anime", "全部") => vec!["24", "25", "26", "23"],
            ("all", "国产剧") | ("series", "国产剧") => vec!["20"],
            ("all", "韩剧") | ("series", "韩剧") => vec!["5"],
            ("all", "日剧") | ("series", "日剧") => vec!["6"],
            ("all", "欧美剧") | ("series", "欧美剧") => vec!["3"],
            ("all", "港台剧") | ("series", "港台剧") => vec!["4", "28"],
            ("all", "泰剧") | ("series", "泰剧") => vec!["7"],
            ("series", "全部") => vec!["20", "5", "6", "3"],
            ("all", "动作片") | ("movie", "动作片") => vec!["9"],
            ("all", "爱情片") | ("movie", "爱情片") => vec!["10"],
            ("all", "喜剧片") | ("movie", "喜剧片") => vec!["11"],
            ("all", "科幻片") | ("movie", "科幻片") => vec!["12"],
            ("all", "恐怖片") | ("movie", "恐怖片") => vec!["13"],
            ("all", "剧情片") | ("movie", "剧情片") => vec!["14"],
            ("all", "战争片") | ("movie", "战争片") => vec!["15"],
            ("all", "纪录片") | ("movie", "纪录片") => vec!["16"],
            ("all", "动画片") | ("movie", "动画片") => vec!["23"],
            ("movie", "全部") | ("movie", "华语电影") | ("all", "华语电影") => vec!["2"],
            ("variety", _) | ("all", "大陆综艺") | ("all", "日韩综艺") => vec!["27"],
            _ => vec![],
        },
        "vod:hongniu" => match (kind, sub) {
            ("all", "全部") => vec!["1", "2", "36", "37", "39"],
            ("all", "国漫") | ("anime", "国漫") => vec!["36"],
            ("all", "日漫") | ("anime", "日漫") => vec!["37"],
            ("all", "欧美动漫") | ("anime", "欧美动漫") => vec!["38"],
            ("all", "动漫电影") | ("anime", "动漫电影") => vec!["20"],
            ("anime", "全部") => vec!["36", "37", "38"],
            ("all", "国产剧") | ("series", "国产剧") => vec!["12"],
            ("all", "港台剧") | ("series", "港台剧") => vec!["13", "16"],
            ("all", "日剧") | ("series", "日剧") => vec!["14"],
            ("all", "欧美剧") | ("series", "欧美剧") => vec!["15"],
            ("all", "泰剧") | ("series", "泰剧") => vec!["17"],
            ("all", "韩剧") | ("series", "韩剧") => vec!["18"],
            ("series", "全部") => vec!["12", "18", "15", "14"],
            ("movie", "动作片") | ("all", "动作片") => vec!["5"],
            ("movie", "喜剧片") | ("all", "喜剧片") => vec!["6"],
            ("movie", "爱情片") | ("all", "爱情片") => vec!["7"],
            ("movie", "科幻片") | ("all", "科幻片") => vec!["8"],
            ("movie", "恐怖片") | ("all", "恐怖片") => vec!["9"],
            ("movie", "剧情片") | ("all", "剧情片") => vec!["10"],
            ("movie", "战争片") | ("all", "战争片") => vec!["11"],
            ("movie", "纪录片") | ("all", "纪录片") => vec!["19"],
            ("movie", "全部") | ("movie", "华语电影") | ("all", "华语电影") => vec!["1"],
            ("all", "大陆综艺") | ("variety", "大陆综艺") => vec!["39"],
            ("all", "日韩综艺") | ("variety", "日韩综艺") => vec!["40"],
            ("variety", "港台综艺") => vec!["41"],
            ("variety", "欧美综艺") => vec!["42"],
            ("variety", "全部") => vec!["39", "40", "41"],
            _ => vec![],
        },
        "vod:suoni" => match (kind, sub) {
            ("all", "全部") => vec!["1", "13", "25", "29", "30"],
            ("all", "国漫") | ("anime", "国漫") => vec!["29"],
            ("all", "日漫") | ("anime", "日漫") => vec!["30"],
            ("all", "欧美动漫") | ("anime", "欧美动漫") => vec!["31"],
            ("anime", "全部") => vec!["29", "30", "31"],
            ("all", "国产剧") | ("series", "国产剧") => vec!["13"],
            ("all", "欧美剧") | ("series", "欧美剧") => vec!["14"],
            ("all", "韩剧") | ("series", "韩剧") => vec!["15"],
            ("all", "日剧") | ("series", "日剧") => vec!["16"],
            ("all", "港台剧") | ("series", "港台剧") => vec!["17", "18"],
            ("all", "泰剧") | ("series", "泰剧") => vec!["19"],
            ("series", "全部") => vec!["13", "15", "14"],
            ("all", "大陆综艺") | ("variety", "大陆综艺") => vec!["25"],
            ("all", "日韩综艺") | ("variety", "日韩综艺") => vec!["26"],
            ("variety", "港台综艺") => vec!["27"],
            ("variety", "欧美综艺") => vec!["28"],
            ("variety", "全部") => vec!["25", "26", "27"],
            ("movie", "动作片") => vec!["6"],
            ("movie", "喜剧片") => vec!["7"],
            ("movie", "爱情片") => vec!["8"],
            ("movie", "科幻片") => vec!["9"],
            ("movie", "恐怖片") => vec!["10"],
            ("movie", "剧情片") => vec!["11"],
            ("movie", "战争片") => vec!["12"],
            ("movie", "纪录片") => vec!["20"],
            ("movie", "全部") | ("movie", "华语电影") => vec!["1"],
            _ => vec![],
        },
        "vod:maotai" => match (kind, sub) {
            ("all", "全部") => vec!["1", "13", "25", "30", "31"],
            ("all", "国漫") | ("anime", "国漫") => vec!["30"],
            ("all", "日漫") | ("anime", "日漫") => vec!["31"],
            ("all", "欧美动漫") | ("anime", "欧美动漫") => vec!["32"],
            ("all", "动漫电影") | ("anime", "动漫电影") => vec!["20"],
            ("anime", "全部") => vec!["30", "31", "32"],
            ("all", "国产剧") | ("series", "国产剧") => vec!["13"],
            ("all", "港台剧") | ("series", "港台剧") => vec!["14", "23"],
            ("all", "欧美剧") | ("series", "欧美剧") => vec!["15"],
            ("all", "韩剧") | ("series", "韩剧") => vec!["16"],
            ("all", "泰剧") | ("series", "泰剧") => vec!["21"],
            ("all", "日剧") | ("series", "日剧") => vec!["22"],
            ("series", "全部") => vec!["13", "16", "15"],
            ("all", "大陆综艺") | ("variety", "大陆综艺") => vec!["25"],
            ("all", "日韩综艺") | ("variety", "日韩综艺") => vec!["26"],
            ("variety", "港台综艺") => vec!["27"],
            ("variety", "全部") => vec!["25", "26"],
            ("movie", "全部") | ("movie", "华语电影") => vec!["1"],
            _ => vec![],
        },
        "vod:ikun" => match (kind, sub) {
            ("all", "全部") => vec!["1", "23", "31", "35", "37"],
            ("all", "国漫") | ("anime", "国漫") => vec!["35"],
            ("all", "欧美动漫") | ("anime", "欧美动漫") => vec!["36"],
            ("all", "日漫") | ("anime", "日漫") => vec!["37"],
            ("anime", "全部") => vec!["35", "37", "36"],
            ("all", "国产剧") | ("series", "国产剧") => vec!["23"],
            ("all", "港台剧") | ("series", "港台剧") => vec!["24", "27"],
            ("all", "韩剧") | ("series", "韩剧") => vec!["25"],
            ("all", "欧美剧") | ("series", "欧美剧") => vec!["26"],
            ("all", "日剧") | ("series", "日剧") => vec!["28"],
            ("all", "泰剧") | ("series", "泰剧") => vec!["30"],
            ("series", "全部") => vec!["23", "25", "26"],
            ("all", "大陆综艺") | ("variety", "大陆综艺") => vec!["31"],
            ("variety", "港台综艺") => vec!["32"],
            ("all", "日韩综艺") | ("variety", "日韩综艺") => vec!["33"],
            ("variety", "全部") => vec!["31", "33"],
            ("movie", "悬疑片") => vec!["17"],
            ("movie", "全部") | ("movie", "华语电影") => vec!["1"],
            _ => vec![],
        },
        "vod:yinghua" => match (kind, sub) {
            ("all", "国漫") | ("anime", "国漫") => vec!["30"],
            ("all", "日漫") | ("anime", "日漫") => vec!["31"],
            ("all", "欧美动漫") | ("anime", "欧美动漫") => vec!["32"],
            ("all", "动漫电影") | ("anime", "动漫电影") => vec!["22"],
            ("anime", "全部") => vec!["30", "31", "32"],
            ("all", "国产剧") | ("series", "国产剧") => vec!["13"],
            ("all", "韩剧") | ("series", "韩剧") => vec!["16"],
            ("all", "日剧") | ("series", "日剧") => vec!["23"],
            ("all", "欧美剧") | ("series", "欧美剧") => vec!["24"],
            ("all", "大陆综艺") | ("variety", "大陆综艺") => vec!["26"],
            ("variety", "全部") => vec!["26", "27"],
            _ => vec![],
        },
        "vod:modu" => match (kind, sub) {
            ("all", "国漫") | ("anime", "国漫") => vec!["1"],
            ("all", "日漫") | ("anime", "日漫") => vec!["2"],
            ("all", "欧美动漫") | ("anime", "欧美动漫") => vec!["3"],
            ("all", "动漫电影") | ("anime", "动漫电影") => vec!["5"],
            ("anime", "全部") => vec!["1", "2"],
            ("all", "全部") => vec!["1", "2", "7", "8"],
            ("movie", "悬疑片") => vec!["21"],
            ("variety", _) => vec!["9"],
            _ => vec![],
        },
        _ => vec![],
    }
}

fn map_english_query_to_cn(q: &str) -> Option<&'static str> {
    match q.trim().to_ascii_lowercase().as_str() {
        "dune" => Some("沙丘"),
        "dune 2" | "dune part two" | "dune: part two" => Some("沙丘2"),
        "interstellar" => Some("星际穿越"),
        "oppenheimer" => Some("奥本海默"),
        "breaking bad" => Some("绝命毒师"),
        "inception" => Some("盗梦空间"),
        "avatar" => Some("阿凡达"),
        "dexter" => Some("嗜血法医"),
        "stranger things" => Some("怪奇物语"),
        "attack on titan" => Some("进击的巨人"),
        "demon slayer" => Some("鬼灭之刃"),
        "one piece" => Some("海贼王"),
        "naruto" => Some("火影忍者"),
        "spirited away" => Some("千与千寻"),
        "the dark knight" => Some("蝙蝠侠：黑暗骑士"),
        "avengers" => Some("复仇者联盟"),
        "matrix" | "the matrix" => Some("黑客帝国"),
        _ => None,
    }
}

/// Strips trailing season/edition/language/year tags so deep VOD search matches Douban/Bangumi titles cleanly.
fn strip_deep_search_title(raw: &str) -> String {
    let mut s = raw
        .split(|c| c == '：' || c == ':' || c == '·' || c == '(' || c == '（')
        .next()
        .unwrap_or(raw)
        .trim()
        .to_string();
    for suffix in [
        "普通话版", "国语版", "粤语版", "日语版", "英语版", "配音版", "中字版", "未删减版",
        "加长版", "导演剪辑版", "重制版", "特别篇", "剧场版", "电影版", "动画版", "完整版",
        "第一季", "第二季", "第三季", "第四季", "第五季", "第六季", "第七季", "第八季", "第九季", "第十季",
        "第1季", "第2季", "第3季", "第4季", "第5季", "第6季", "第7季", "第8季", "第9季",
        "第1部", "第2部", "第3部", "第一部", "第二部", "第三部", "4K", "4k", "HD",
    ] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            let t = stripped.trim();
            if t.chars().count() >= 2 {
                s = t.to_string();
            }
        }
    }
    if let Some(first_word) = s.split_whitespace().next() {
        if first_word.chars().count() >= 2 && s.contains(' ') {
            s = first_word.to_string();
        }
    }
    s
}

/// Resilient normalized title matcher used during deep retrieval & multi-source enrichment.
fn fuzzy_title_matches(cand_norm: &str, target_norm: &str, short_norm: &str) -> bool {
    if cand_norm.is_empty() || target_norm.is_empty() {
        return false;
    }
    if cand_norm == target_norm || (!short_norm.is_empty() && cand_norm == short_norm) {
        return true;
    }
    let t_len = target_norm.chars().count();
    let c_len = cand_norm.chars().count();
    let s_len = short_norm.chars().count();
    if t_len >= 2 && (cand_norm.starts_with(target_norm) || target_norm.starts_with(cand_norm)) {
        return true;
    }
    if s_len >= 2 && (cand_norm.starts_with(short_norm) || short_norm.starts_with(cand_norm)) {
        return true;
    }
    if t_len >= 3 && (cand_norm.contains(target_norm) || (c_len >= 3 && target_norm.contains(cand_norm))) {
        return true;
    }
    if s_len >= 3 && cand_norm.contains(short_norm) {
        return true;
    }
    if t_len >= 3 && c_len >= 3 {
        let t_chars: Vec<char> = target_norm.chars().collect();
        let hits = t_chars.iter().filter(|&&ch| cand_norm.contains(ch)).count();
        if hits * 4 >= t_len * 3 && c_len <= t_len * 2 + 2 {
            return true;
        }
    }
    false
}

fn search_vod_score(agg: &AggregatedVodItem, q_lower: &str, orig_lower: &str) -> i64 {
    let title = agg.card.title.to_ascii_lowercase();
    let orig = agg
        .card
        .original_title
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();

    let mut score: i64 = 0;
    if title == q_lower || title == orig_lower || orig == q_lower || orig == orig_lower {
        score += 1200;
    } else if title.starts_with(q_lower) || title.starts_with(orig_lower) {
        score += 800;
    } else if title.contains(q_lower) || orig.contains(q_lower) {
        score += 400;
    }

    score += (agg.lines.len() as i64) * 140;
    if agg.lines.iter().any(|l| l.ad_free) {
        score += 90;
    }
    if agg.card.poster_url.is_some() {
        score += 60;
    }
    if let Some(y) = agg
        .card
        .year
        .as_deref()
        .and_then(|s| s.get(0..4))
        .and_then(|s| s.parse::<i64>().ok())
    {
        if y >= 2020 {
            score += 75;
        } else if y >= 2010 {
            score += 35;
        }
    }
    score += (agg.card.rating.unwrap_or(6.0) * 25.0) as i64;
    score
}

pub fn build_cinema_danmaku(title: &str) -> Vec<DanmakuSeed> {
    vec![
        DanmakuSeed { time_sec: 3.0, text: format!("《{title}》高能开场，影院模式启动！"), color: "#FFFFFF".into() },
        DanmakuSeed { time_sec: 12.0, text: "画质超清晰，开启 AI 超分细节拉满".into(), color: "#E6F4FF".into() },
        DanmakuSeed { time_sec: 25.0, text: "流畅补帧丝滑到离谱".into(), color: "#FDE68A".into() },
        DanmakuSeed { time_sec: 42.0, text: "这个光影构图和配乐太顶了".into(), color: "#FFFFFF".into() },
        DanmakuSeed { time_sec: 65.0, text: "前方名场面预警！".into(), color: "#FCA5A5".into() },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_agg(id: &str, line_count: usize) -> AggregatedVodItem {
        let mut lines = Vec::new();
        for i in 0..line_count {
            lines.push(vod::VodLineEpisodes {
                source_id: format!("vod:test{i}"),
                source_name: format!("测试源{i}"),
                ad_free: true,
                priority: (i + 1) as u8,
                quality: "1080P".into(),
                remarks: "HD".into(),
                latency_ms: Some(120),
                group_tag: "m3u8".into(),
                episodes: vec![("正片".into(), format!("https://cdn{i}.example.com/index.m3u8"))],
            });
        }
        AggregatedVodItem {
            card: WebMediaCard {
                id: id.into(),
                kind: "movie".into(),
                sub_category: Some("动作片".into()),
                region: Some("中国大陆".into()),
                heat_score: 90.0,
                title: "测试电影".into(),
                original_title: None,
                year: Some("2025".into()),
                rating: Some(8.5),
                overview: "test".into(),
                genres: vec!["动作".into()],
                poster_url: None,
                backdrop_url: None,
                clear_logo_url: None,
                runtime: None,
                cast: vec![],
                director: vec![],
                awards: None,
                badges: vec![],
                source_label: "测试".into(),
                local_path: None,
            },
            lines,
            poster_fallbacks: vec![],
        }
    }

    #[tokio::test]
    async fn search_suggest_uses_only_current_indexed_metadata() {
        let cache = LiveCatalogCache::new(None);
        let mut card = sample_agg("suggest-a", 1).card;
        card.id = "suggest-a".into();
        card.title = "凡人修仙传".into();
        card.original_title = Some("Fixture title".into());
        card.local_path = None;
        {
            let mut idx = cache.item_index.write().await;
            let generation = idx.generation;
            idx.insert_at(generation, card.clone(), Some(false));
        }
        let result = cache.suggest_catalog("凡", SearchScope::All, 8, 0, true).await.unwrap();
        assert_eq!(result.items[0].id, "suggest-a");
        let alias = cache.suggest_catalog("fixture title", SearchScope::All, 8, 0, true).await.unwrap();
        assert_eq!(alias.items[0].match_reason, crate::search_suggest::MatchReason::ExactAlias);
        assert!(cache.suggest_catalog("凡", SearchScope::AiShortDrama, 8, 0, true).await.unwrap().items.is_empty());
        // A real admitted AI short-drama card must not be rejected by the old ordinary
        // VOD short-drama exclusion. The dedicated cache remains the sole AI entry point.
        let mut admitted = card.clone();
        admitted.id = "ai-short:fixture".into();
        admitted.kind = "series".into();
        admitted.sub_category = Some("AI短剧".into());
        let mut ai_index = SuggestIndex::default();
        upsert_suggestion_card(&mut ai_index, &admitted, ItemScope::AiShortDrama, Some(false));
        assert_eq!(ai_index.search("凡", SearchScope::AiShortDrama, 8, 0, true).unwrap().items[0].id, "ai-short:fixture");
        let mut ordinary_index = SuggestIndex::default();
        upsert_suggestion_card(&mut ordinary_index, &admitted, ItemScope::Catalog, Some(false));
        assert!(ordinary_index.search("凡", SearchScope::All, 8, 0, true).unwrap().items.is_empty());
        {
            let mut idx = cache.item_index.write().await;
            let old = idx.generation;
            idx.invalidate_suggestions();
            idx.insert_at(old, card.clone(), Some(false));
        }
        assert!(cache.suggest_catalog("凡", SearchScope::All, 8, 0, true).await.unwrap().items.is_empty());
        {
            let mut idx = cache.item_index.write().await;
            let generation = idx.generation;
            card.local_path = Some("fixture-private-only".into());
            idx.insert_at(generation, card, Some(false));
        }
        assert!(cache.suggest_catalog("凡", SearchScope::All, 8, 0, true).await.unwrap().items.is_empty());
    }

    #[tokio::test]
    async fn get_detail_and_force_enrich_never_deadlock_vod_index() {
        let disabled_src = VodSourceConfig {
            id: "vod:stub".into(),
            name: "Stub".into(),
            api_url: "http://127.0.0.1:1/unreachable".into(),
            enabled: false,
            ad_free: true,
            priority: 1,
            last_latency_ms: None,
            status: "offline".into(),
        };
        let cache = LiveCatalogCache::new(Some(vec![disabled_src]));
        let id = "vod:movie:test-deadlock";
        // Only 1 line so get_detail takes the foreground enrich_agg_across_all_sources path (previously deadlocked!)
        cache.vod_index.write().await.insert(id.into(), sample_agg(id, 1));

        let d1 = tokio::time::timeout(Duration::from_secs(3), cache.get_detail("movie", id))
            .await
            .expect("get_detail must never deadlock vod_index");
        assert!(d1.is_some());

        let d2 = tokio::time::timeout(Duration::from_secs(3), cache.force_enrich_detail("movie", id))
            .await
            .expect("force_enrich_detail must never deadlock vod_index");
        assert!(d2.is_some());

        // Subsequent readers must remain completely unblocked
        let guard = tokio::time::timeout(Duration::from_secs(1), cache.vod_index.read())
            .await
            .expect("vod_index read must not be starved");
        assert!(guard.contains_key(id));
    }

    #[tokio::test]
    async fn independent_health_domains_and_registry_revision_revoke_only_changed_sources(){
        let mut sources=vod::default_vod_sources().into_iter().take(2).collect::<Vec<_>>();
        sources[0].id="vod:test0".into();sources[1].id="vod:guangsu".into();
        let cache=LiveCatalogCache::new(Some(sources.clone()));
        let generation=cache.item_index.read().await.generation;
        for _ in 0..3{cache.record_playback_health("vod:guangsu:g1:ep12",false,None,Some("network")).await;}
        cache.record_playback_health("vod:test0",false,None,Some("decode")).await;
        assert!(cache.source_health.read().await.is_empty());
        assert!(cache.playback_source_health.read().await.get("vod:guangsu").unwrap().is_in_cooldown());
        assert!(!cache.playback_source_health.read().await.contains_key("vod:test0"));
        assert_eq!(cache.select_healthy_sources(sources.clone()).await.len(),2);
        cache.record_source_health("vod:guangsu",true,Some(42)).await;
        let health=cache.vod_source_runtime_health().await;
        let item=health.iter().find(|h|h["source_id"]=="vod:guangsu").unwrap();
        assert_eq!(item["metadata"]["latency_ms"],42);assert_eq!(item["playback"]["state"],"cooldown");
        let mut agg=sample_agg("vod:movie:测试电影:y2025",2);
        agg.lines[1].source_id="vod:guangsu".into();
        let id=agg.card.id.clone();
        cache.vod_index.write().await.insert(id.clone(),agg.clone());
        cache.item_index.write().await.insert_at(generation,agg.card,None);
        sources[1].enabled=false;
        cache.set_vod_sources(sources).await;
        let now=cache.item_index.read().await.generation;assert_ne!(now,generation);
        let indexed=cache.vod_index.read().await.get(&id).cloned().unwrap();
        assert_eq!(indexed.lines.len(),1);assert_eq!(indexed.lines[0].source_id,"vod:test0");
        cache.record_source_health_at(generation,"vod:guangsu",true,Some(9)).await;
        assert!(!cache.source_health.read().await.contains_key("vod:guangsu"));
        assert!(!cache.playback_source_health.read().await.contains_key("vod:guangsu"));
    }

    #[test]
    fn exact_work_recovery_does_not_choose_same_named_remake_or_incomplete_legacy_results(){
        let a=sample_agg("vod:movie:测试电影:y2025",1);
        let mut b=sample_agg("vod:movie:测试电影:y2024",1);b.card.year=Some("2024".into());
        let index=HashMap::from([(a.card.id.clone(),a.clone()),(b.card.id.clone(),b.clone())]);
        let cards=vec![b.card.clone(),a.card.clone()];
        assert_eq!(recovery_match(&a.card,&a.card.id,&cards,&index,false).unwrap().card.id,a.card.id);
        let mut legacy=a.card.clone();legacy.id="vod:movie:测试电影".into();legacy.year=None;
        assert!(recovery_match(&legacy,&legacy.id,&cards,&index,true).is_none());
        assert!(recovery_match(&legacy,&legacy.id,&cards[..1],&index,false).is_none());
        assert_eq!(recovery_match(&legacy,&legacy.id,&cards[..1],&index,true).unwrap().card.id,b.card.id);
        let mut db=a.card.clone();db.id="db:movie:synthetic".into();
        assert_eq!(recovery_match(&db,&db.id,&cards,&index,false).unwrap().card.id,a.card.id);
        // Real Douban Hot cards have year=None; must still recover newest playable match even when
        // search is incomplete (complete=false) or multiple years exist!
        let mut db_no_year=a.card.clone();db_no_year.id="db:movie:hot123".into();db_no_year.year=None;
        assert_eq!(recovery_match(&db_no_year,&db_no_year.id,&cards,&index,false).unwrap().card.id,a.card.id);
        // Cross-kind Douban tv/series -> VOD anime match
        let mut anime_agg=sample_agg("vod:anime:凡人修仙传:y2025",2);anime_agg.card.kind="anime".into();anime_agg.card.title="凡人修仙传".into();
        let idx2=HashMap::from([(anime_agg.card.id.clone(),anime_agg.clone())]);
        let mut db_tv=anime_agg.card.clone();db_tv.id="db:series:999".into();db_tv.kind="series".into();db_tv.year=None;
        assert_eq!(recovery_match(&db_tv,&db_tv.id,&[anime_agg.card.clone()],&idx2,false).unwrap().card.id,anime_agg.card.id);
        assert_ne!(display_work_identity(&a.card),display_work_identity(&b.card));
    }

    #[tokio::test]
    async fn source_circuit_breaker_opens_and_heals_automatically() {
        let mut source=vod::default_vod_sources().remove(0);source.id="vod:flaky".into();
        let cache = LiveCatalogCache::new(Some(vec![source]));
        for _ in 0..3 {
            cache.record_source_health("vod:flaky:ep1", false, None).await;
        }
        {
            let map = cache.source_health.read().await;
            let rec = map.get("vod:flaky").expect("record exists");
            assert!(rec.is_in_cooldown(), "3 consecutive fails must trip cooldown");
        }
        // Single healthy probe auto-heals and closes circuit
        cache.record_source_health("vod:flaky", true, Some(180)).await;
        let map = cache.source_health.read().await;
        let rec = map.get("vod:flaky").expect("record exists");
        assert!(!rec.is_in_cooldown(), "success must auto-heal circuit");
        assert_eq!(rec.consecutive_fails, 0);
    }

    #[tokio::test]
    async fn select_healthy_sources_never_starves_when_all_cooled_down() {
        let sources: Vec<VodSourceConfig> = vod::default_vod_sources().into_iter().take(3).collect();
        let cache = LiveCatalogCache::new(Some(sources.clone()));
        for s in &sources {
            for _ in 0..3 {
                cache.record_source_health(&s.id, false, None).await;
            }
        }
        let picked = cache.select_healthy_sources(sources.clone()).await;
        assert_eq!(picked.len(), sources.len(), "must never return 0 sources when all cooled down");
    }

    #[test]
    fn deep_title_stripping_and_fuzzy_matching_handles_editions() {
        assert_eq!(strip_deep_search_title("沙丘2 普通话版"), "沙丘2");
        assert_eq!(strip_deep_search_title("凡人修仙传：魔道争锋（2025）"), "凡人修仙传");
        assert_eq!(strip_deep_search_title("庆余年第二季"), "庆余年");
        let cand = vod::normalize_dedup_title("剧场版鬼灭之刃无限城篇第一章");
        let target = vod::normalize_dedup_title("鬼灭之刃 无限城篇");
        let short = vod::normalize_dedup_title(&strip_deep_search_title("鬼灭之刃 无限城篇"));
        assert!(fuzzy_title_matches(&cand, &target, &short));
    }

    #[test]
    fn backfill_missing_posters_recovers_cover_from_indexed_card() {
        let mut idx = CatalogItemIndex::default();
        let mut rich = sample_agg("db:anime:1", 0).card;
        rich.kind = "anime".into();
        rich.title = "遮天".into();
        rich.poster_url = Some("https://img9.doubanio.com/view/photo/s_ratio_poster/public/p1.jpg".into());
        rich.backdrop_url = rich.poster_url.clone();
        idx.insert_at(0, rich, None);

        let mut bare = sample_agg("vod:anime:遮天:y2023", 1).card;
        bare.kind = "anime".into();
        bare.title = "遮天（国语版）".into();
        bare.poster_url = None;
        bare.backdrop_url = None;

        let mut cards = vec![bare];
        backfill_missing_posters(&mut cards, &idx);
        assert_eq!(
            cards[0].poster_url.as_deref(),
            Some("https://img9.doubanio.com/view/photo/s_ratio_poster/public/p1.jpg")
        );
        assert!(cards[0].backdrop_url.is_some());
    }

    #[test]
    fn calendar_fallback_always_builds_seven_days() {
        let sample: Vec<WebMediaCard> = (0..14)
            .map(|i| WebMediaCard {
                id: format!("vod:test:{i}"),
                kind: "anime".into(),
                sub_category: Some(if i % 2 == 0 { "国漫".into() } else { "日漫".into() }),
                region: Some(if i % 2 == 0 { "中国大陆".into() } else { "日本".into() }),
                heat_score: 90.0 - i as f32,
                title: format!("测试新番第{i}部"),
                original_title: None,
                year: Some("2026".into()),
                rating: Some(8.5),
                overview: "测试简介".into(),
                genres: vec!["动漫".into()],
                poster_url: Some(format!("https://example.com/{i}.jpg")),
                backdrop_url: None,
                clear_logo_url: None,
                runtime: None,
                cast: vec![],
                director: vec![],
                awards: None,
                badges: vec![],
                source_label: "高清资源".into(),
                local_path: None,
            })
            .collect();
        let days = merge_or_fallback_calendar(vec![], &sample[..7], &sample[7..], &sample);
        assert_eq!(days.len(), 7, "must always return 7 weekdays");
        for (idx, d) in days.iter().enumerate() {
            assert_eq!(d.weekday_id as usize, idx + 1);
            assert!(!d.items.is_empty(), "weekday {} must not be empty", d.weekday_cn);
        }
    }
}

fn merge_or_fallback_calendar(
    fetched: Vec<CalendarDayDto>,
    cn_anime: &[WebMediaCard],
    jp_anime: &[WebMediaCard],
    anime: &[WebMediaCard],
) -> Vec<CalendarDayDto> {
    const WEEKDAYS: [(u8, &str); 7] = [
        (1, "星期一"),
        (2, "星期二"),
        (3, "星期三"),
        (4, "星期四"),
        (5, "星期五"),
        (6, "星期六"),
        (7, "星期日"),
    ];

    let mut by_day: std::collections::HashMap<u8, Vec<WebMediaCard>> =
        std::collections::HashMap::new();
    for d in fetched {
        if (1..=7).contains(&d.weekday_id) && !d.items.is_empty() {
            by_day
                .entry(d.weekday_id)
                .or_default()
                .extend(d.items.into_iter().take(18));
        }
    }

    // Build deduplicated live anime pool for guaranteed fallback when api.bgm.tv fails or times out
    let mut pool: Vec<WebMediaCard> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    for card in jp_anime.iter().chain(cn_anime.iter()).chain(anime.iter()) {
        if seen_ids.insert(card.id.clone()) {
            pool.push(card.clone());
        }
    }

    // Pre-bucket pool deterministically across 7 days so each weekday has a stable curated lineup
    let mut fallback_buckets: [Vec<WebMediaCard>; 7] = Default::default();
    for (idx, card) in pool.iter().enumerate() {
        let mut h: u64 = 5381;
        for b in card.title.as_bytes() {
            h = h.wrapping_mul(33).wrapping_add(*b as u64);
        }
        let slot = ((h as usize).wrapping_add(idx)) % 7;
        if fallback_buckets[slot].len() < 12 {
            fallback_buckets[slot].push(card.clone());
        }
    }

    // Ensure no bucket is starved when pool is non-empty
    if !pool.is_empty() {
        let target_min = pool.len().min(6);
        for (slot, bucket) in fallback_buckets.iter_mut().enumerate() {
            let mut cursor = slot;
            let mut guard = 0;
            while bucket.len() < target_min && guard < pool.len() * 2 {
                let cand = &pool[cursor % pool.len()];
                if !bucket.iter().any(|x| x.id == cand.id) {
                    bucket.push(cand.clone());
                }
                cursor += 1;
                guard += 1;
            }
        }
    }

    WEEKDAYS
        .iter()
        .enumerate()
        .map(|(idx, (wid, cn))| {
            let items = match by_day.remove(wid) {
                Some(list) if !list.is_empty() => list,
                _ => fallback_buckets[idx]
                    .iter()
                    .map(|c| {
                        let mut item = c.clone();
                        if item.runtime.is_none() {
                            item.runtime = Some(format!("{cn}连载"));
                        }
                        item
                    })
                    .collect(),
            };
            CalendarDayDto {
                weekday_id: *wid,
                weekday_cn: (*cn).to_string(),
                items,
            }
        })
        .collect()
}
