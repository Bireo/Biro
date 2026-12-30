//! Dedicated authorized AI short-drama adapter. It never consults ordinary title search, premium hubs,
//! global VOD dedup, or unrelated sources. All network access is deferred until an explicit feature request.
use crate::{
    ai_short_core::{self as core, Candidate, CardGroup, Category, Decision, Filters, Narrative, Production, ProviderKey, Sort, SourceStatus, Status},
    catalog::{WebDetailResponse, WebEpisode, WebMediaCard, WebPlayableStream},
    episode_identity::{self, EpisodeInput, LineRef},
    vod::{self, VodSourceConfig},
};
use futures_util::stream::{self, StreamExt};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::{BTreeMap, BTreeSet}, sync::{Arc, atomic::{AtomicU64, Ordering}}, time::{Duration, Instant}};
use tokio::sync::{Mutex, RwLock};

const MAX_PROBE_SOURCES: usize = 32;
const CAPABILITY_TTL: Duration = Duration::from_secs(1800);
const CAPABILITY_ERROR_TTL: Duration = Duration::from_secs(15);
const MAX_CATEGORIES: usize = 6;
const MAX_PAGES_PER_CATEGORY: u32 = 4;
const MAX_RECORDS_PER_PAGE: usize = 100;
const MAX_JSON_BYTES: usize = 2 * 1024 * 1024;
const MAX_EPISODES_PER_RECORD: usize = 400;
const MAX_STREAMS_PER_RECORD: usize = 800;
const MAX_RECORDS_PER_SOURCE: usize = 120;
const MAX_LINES_PER_RECORD: usize = 16;
const LIVE_TTL: Duration = Duration::from_secs(180);
const PAGE_LEASE: Duration = Duration::from_secs(1800);
// Only explicit committed searches use this second, independent metadata pool.
// Six authorized sources at most, two category-list requests total per source.
const REMOTE_SEARCH_SOURCES: usize = 6;
const REMOTE_SEARCH_PAGES: usize = 2;
const REMOTE_SEARCH_RECORDS: usize = 600;
const REMOTE_SEARCH_CACHES: usize = 6;
const REMOTE_SEARCH_BUDGET: Duration = Duration::from_millis(3500);

fn true_default() -> bool { true }
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiShortGrant {
    pub source_id: String,
    #[serde(default = "true_default")]
    pub enabled: bool,
    #[serde(default)]
    pub category_id: Option<String>,
    #[serde(default)]
    pub category_name: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AiShortQuery {
    pub category: Option<String>,
    pub q: Option<String>,
    pub status: Option<String>,
    pub source: Option<String>,
    pub sort: Option<String>,
    pub year: Option<String>,
    pub region: Option<String>,
    pub page: Option<u32>,
    pub page_size: Option<u32>,
    pub snapshot_id: Option<String>,
    pub filter_low_quality: Option<bool>,
    #[serde(default)]
    pub remote_search: Option<bool>,
}

#[derive(Clone)]
struct SourceRecord {
    candidate: Candidate,
    card: WebMediaCard,
    streams: Vec<(EpisodeInput, WebPlayableStream)>,
    official: Option<crate::official_ai_catalog::OfficialAiSeries>,
    fetched_at: Instant,
    stale: bool,
    type_id: Option<String>,
}
#[derive(Clone)]
struct Snapshot {
    id: String,
    created: Instant,
    epoch: u64,
    filter_low_quality: bool,
    groups: Vec<CardGroup>,
    records: BTreeMap<ProviderKey, SourceRecord>,
    queried: usize,
    succeeded: usize,
    capable: usize,
    checked: usize,
    failed: usize,
    deferred: usize,
    truncated: bool,
    partial: bool,
    source_options: Vec<Value>,
    stale_sources: Vec<String>,
    source_health: BTreeMap<String, u8>,
}

const STREAM_HEALTH_TTL: Duration = Duration::from_secs(600);
const STREAM_HEALTH_DEGRADED_TTL: Duration = Duration::from_secs(120);

#[derive(Clone, Debug)]
struct SourceStreamHealth {
    probed: usize,
    playable: usize,
    checked: Instant,
}
impl SourceStreamHealth {
    fn valid(&self) -> bool {
        let ttl = if self.probed > 0 && (self.playable == 0 || self.playable == self.probed) {
            STREAM_HEALTH_TTL
        } else {
            STREAM_HEALTH_DEGRADED_TTL
        };
        self.checked.elapsed() < ttl
    }
    fn is_dead(&self) -> bool {
        self.probed >= 2 && self.playable == 0
    }
    fn tier(&self) -> u8 {
        if self.probed == 0 {
            1
        } else if self.playable == self.probed {
            2
        } else {
            0
        }
    }
}

#[derive(Clone,Debug,PartialEq,Eq,PartialOrd,Ord)]
struct RemoteQueryKey { filter_lq:bool, query:String, source:Option<String>, category:Option<Category> }
impl RemoteQueryKey {
    fn new(q:&AiShortQuery,f:&Filters)->Result<Self,&'static str>{
        let text=f.query.trim();
        if text.is_empty()||text.chars().count()>120||text.contains("://")||text.chars().any(|c|c.is_control()||matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')){return Err("请输入有效影视名称");}
        Ok(Self{filter_lq:q.filter_low_quality.unwrap_or(true),query:text.to_string(),source:f.source.clone(),category:f.category})
    }
}
#[derive(Clone)]
struct SourceCapability {
    source_id: String,
    categories: Vec<(String,String)>,
    checked: Instant,
    checked_unix_ms: u64,
    latency_ms: u64,
    failed: bool,
    official: bool,
}
impl SourceCapability {
    fn valid(&self) -> bool {
        self.checked.elapsed() < if self.failed {CAPABILITY_ERROR_TTL}else{CAPABILITY_TTL}
    }
    fn exact_count(&self) -> usize {self.categories.iter().filter(|(_,name)|core::explicit_ai_drama(name).is_some()).count()}
    fn json(&self)->Value{
        json!({"source_id":self.source_id,"provider_kind":if self.official{"official_catalog"}else{"maccms"},
            "state":if self.failed{"error"}else if self.exact_count()>0{"supported"}else if !self.categories.is_empty(){"unknown"}else{"unsupported"},
            "metadata_only":true,"official_watch":self.official,"last_checked_unix_ms":self.checked_unix_ms,"latency_ms":self.latency_ms,
            "categories":self.categories.iter().map(|(id,name)|json!({"id":id,"label":name,"category":core::explicit_ai_drama(name).unwrap_or(Category::Unknown).as_str(),
            "explicit_ai":core::explicit_ai_drama(name).is_some()})).collect::<Vec<_>>()})
    }
}

#[derive(Clone)]
pub struct AiShortCatalog {
    client: Client,
    probe_client: Client,
    grants: Arc<RwLock<Vec<AiShortGrant>>>,
    capabilities: Arc<RwLock<BTreeMap<String, SourceCapability>>>,
    stream_health: Arc<RwLock<BTreeMap<String, SourceStreamHealth>>>,
    metadata: Arc<RwLock<BTreeMap<ProviderKey, MetadataCache>>>,
    snapshot: Arc<RwLock<BTreeMap<bool,Arc<Snapshot>>>>,
    remote_snapshots: Arc<RwLock<BTreeMap<RemoteQueryKey,Arc<Snapshot>>>>,
    remote_slots: Arc<tokio::sync::Semaphore>,
    refresh: Arc<Mutex<()>>,
    epoch: Arc<AtomicU64>,
    revision_salt: Arc<String>,
    probe_cursor: Arc<AtomicU64>,
}

impl Default for AiShortCatalog {
    fn default() -> Self {
        Self {
            // Unlike the historical general catalog client, AI source metadata requires valid TLS.
            client: Client::builder().connect_timeout(Duration::from_secs(2))
                .timeout(Duration::from_secs(5)).redirect(reqwest::redirect::Policy::none())
                .user_agent("Biro AI Short Drama Catalog/1")
                .build().expect("AI short catalog client"),
            probe_client: Client::builder().connect_timeout(Duration::from_secs(3))
                .timeout(Duration::from_secs(6))
                .redirect(crate::media_security::redirect_policy(false, false))
                .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36")
                .build().expect("AI short probe client"),
            grants: Arc::default(),
            capabilities: Arc::default(),
            stream_health: Arc::default(),
            metadata: Arc::default(),
            snapshot: Arc::default(),
            remote_snapshots: Arc::default(),
            remote_slots: Arc::new(tokio::sync::Semaphore::new(2)),
            refresh: Arc::default(),
            epoch: Arc::new(AtomicU64::new(0)),
            revision_salt: Arc::new(uuid::Uuid::new_v4().simple().to_string()),
            probe_cursor: Arc::new(AtomicU64::new(0)),
        }
    }
}

fn id_value(v: &Value) -> Option<String> {
    let id = match v {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    (!id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control)).then_some(id)
}
fn type_id_valid(id: &str) -> bool {
    !id.is_empty() && id.len() <= 10 && id.bytes().all(|v|v.is_ascii_digit())
}
fn field<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("").trim()
}
fn limited(s: &str, max: usize) -> String { s.chars().take(max).collect() }
fn is_http(s: &str) -> bool {
    Url::parse(s).ok().is_some_and(|u| matches!(u.scheme(),"http"|"https") && u.host().is_some() && u.username().is_empty() && u.password().is_none())
}
fn hex(s: &str) -> String { hex::encode(s.as_bytes()) }
fn decode_id(s: &str) -> Option<String> {
    if s.is_empty() || s.len() > 256 { return None; }
    let id = String::from_utf8(hex::decode(s).ok()?).ok()?;
    id_value(&Value::String(id))
}
pub fn provider_from_card_id(id: &str) -> Option<ProviderKey> {
    if id.len()>240{return None;}
    let (a,b) = id.strip_prefix("ai-short:p:")?.split_once(':')?;
    let source_id=decode_id(a)?;
    let provider_series_id=decode_id(b)?;
    let stable=|s:&str|!s.is_empty()&&s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_'|b':'|b'.'));
    if !stable(&source_id)||!stable(&provider_series_id)||source_id.len()+provider_series_id.len()>104{return None;}
    Some(ProviderKey{source_id,provider_series_id})
}
pub fn is_ai_short_id(id: &str) -> bool { id.starts_with("ai-short:") }

/// Unified registry: an enabled source participates automatically. Legacy explicit opt-outs and
/// optional category mappings remain effective; absence of a sidecar never blocks a configured source.
fn eligible(s: &VodSourceConfig, grants: &[AiShortGrant]) -> bool {
    s.enabled && !grants.iter().any(|g|g.source_id==s.id&&!g.enabled)
}
fn validate_grants(grants: &[AiShortGrant], sources: &[VodSourceConfig]) -> Result<(),String> {
    if grants.len()>128 { return Err("AI短剧来源授权过多".into()); }
    for g in grants {
        if !sources.iter().any(|s|s.id==g.source_id) {return Err("仅可配置已有片源".into());}
        match (&g.category_id,&g.category_name) {
            (None,None)=>{},
            (Some(id),Some(name)) if type_id_valid(id) && core::explicit_ai_drama(name).is_some()=>{},
            _=>return Err("必须提供明确AI短剧分类ID与名称，或均留空以自动识别分类".into()),
        }
    }
    Ok(())
}

/// Existing source configuration only. Replaces reserved protocol query pairs, preserves other
/// configured pairs without exposing them to the response, and never follows a foreign redirect.
fn request_url(source: &VodSourceConfig, pairs: &[(&str,&str)]) -> Option<Url> {
    let mut url=Url::parse(&source.api_url).ok()?;
    if !matches!(url.scheme(),"http"|"https") || url.host().is_none() || !url.username().is_empty() || url.password().is_some() {return None;}
    let keep=url.query_pairs().filter(|(k,_)|!matches!(k.as_ref(),"ac"|"t"|"pg"|"wd"|"ids"|"pagesize")).map(|(k,v)|(k.into_owned(),v.into_owned())).collect::<Vec<_>>();
    url.set_query(None);
    {let mut q=url.query_pairs_mut();q.extend_pairs(keep);q.extend_pairs(pairs.iter().copied());}
    Some(url)
}
async fn get_body(client: &Client, source: &VodSourceConfig, pairs: &[(&str,&str)]) -> Option<Vec<u8>> {
    let url=request_url(source,pairs)?;
    let mut resp=client.get(url).send().await.ok()?.error_for_status().ok()?;
    if resp.content_length().is_some_and(|n|n>MAX_JSON_BYTES as u64){return None;}
    let mut data=Vec::new();
    while let Some(chunk)=resp.chunk().await.ok()? {
        if data.len().saturating_add(chunk.len())>MAX_JSON_BYTES {return None;}
        data.extend_from_slice(&chunk);
    }
    Some(data)
}

#[derive(Clone,Debug)]
struct PublicOverlay { poster:Option<String>, year:Option<String>, remarks:Option<String> }
#[derive(Clone)]
struct MetadataCache { overlay:Option<PublicOverlay>, fetched:Instant, epoch:u64 }
impl MetadataCache {
    fn valid(&self,epoch:u64)->bool {
        self.epoch==epoch && self.fetched.elapsed()<if self.overlay.as_ref().is_some_and(|o|o.poster.is_some()){CAPABILITY_TTL}else{CAPABILITY_ERROR_TTL}
    }
}
#[derive(Clone)]
struct ExpectedMetadata { key:ProviderKey,title:String,type_id:String,raw_category:String }
/// This dedicated envelope deliberately ignores all non-metadata fields, including vod_play_*
/// no stream parsing, caching, logging, return, or request to a stream URL.
#[derive(Deserialize)]
struct PublicMetadataEnvelope { #[serde(default)] list:Vec<PublicMetadataRow> }
#[derive(Deserialize)]
struct PublicMetadataRow {
    #[serde(default)] vod_id:Value,
    #[serde(default)] type_id:Value,
    #[serde(default)] type_name:Option<String>,
    #[serde(default)] vod_name:Option<String>,
    #[serde(default)] vod_pic:Option<String>,
    #[serde(default)] vod_year:Value,
    #[serde(default)] vod_remarks:Option<String>,
}
fn public_raster(s:&str)->Option<String>{
    let s=s.trim();
    if s.len()>2048||!is_http(s)||!crate::media_security::safe_http_url(s,false){return None;}
    let url=Url::parse(s).ok()?;
    if url.fragment().is_some(){return None;}
    let path=url.path().to_ascii_lowercase();
    if vod::is_placeholder_poster_path(&path){return None;}
    let last_seg=path.rsplit('/').next().unwrap_or("");
    let has_raster_ext=[".jpg",".jpeg",".png",".webp",".avif",".gif",".bmp"].iter().any(|ext|path.ends_with(ext));
    // Many MacCMS image CDNs (e.g. hongniuzyimage.com/cover/<32-hex>, jinyingimg.com/cover/<hex>)
    // serve verified JPEG/WebP images at extensionless hash paths; /api/img still validates magic bytes.
    let extensionless_cover_hash=!last_seg.contains('.')&&last_seg.len()>=12&&last_seg.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_'))&&(path.contains("/cover/")||path.contains("/pic/")||path.contains("/img/")||path.contains("/poster/"));
    if !has_raster_ext&&!extensionless_cover_hash{return None;}
    if let url::Host::Domain(d)=url.host()?{
        let d=d.trim_end_matches('.').to_ascii_lowercase();
        if !d.contains('.')||[".local",".localhost",".internal",".lan",".home",".test",".invalid",".example",".onion"].iter().any(|suffix|d.ends_with(suffix)){return None;}
    }
    Some(url.to_string())
}
/// Verify origins appearing in already accepted catalog cover metadata. Use exactly the same
/// public image resolver/trust registry as /api/img; do not resolve media streams or retain fake IPs.
async fn verified_cover_origins<'a>(urls:impl Iterator<Item=&'a str>,budget:Duration)->BTreeMap<String,bool>{
    let origins=urls.filter_map(|raw|Url::parse(&public_raster(raw)?).ok())
        .map(|url|(url.origin().ascii_serialization(),url)).collect::<BTreeMap<_,_>>();
    let jobs=stream::iter(origins).map(|(origin,url)|async move{
        let allowed=crate::media_security::verified_public_catalog_image(&url).await;
        (origin,allowed)
    }).buffer_unordered(4);
    tokio::pin!(jobs);
    let deadline=tokio::time::Instant::now()+budget;
    let mut checked=BTreeMap::new();
    while let Ok(Some((origin,allowed)))=tokio::time::timeout_at(deadline,jobs.next()).await{
        checked.insert(origin,allowed);
    }
    checked
}
fn cover_origin_approved(raw:&str,verified:&BTreeMap<String,bool>)->bool{
    Url::parse(raw).ok().is_some_and(|url|verified.get(&url.origin().ascii_serialization())==Some(&true))
}
fn apply_public_overlay(card:&mut WebMediaCard,overlay:&PublicOverlay){
    if card.poster_url.is_none(){card.poster_url=overlay.poster.clone();card.backdrop_url=card.poster_url.clone();}
    if card.year.is_none(){card.year=overlay.year.clone();}
    if card.runtime.is_none(){card.runtime=overlay.remarks.clone();}
}
async fn hydrate_batch(client:&Client,source:&VodSourceConfig,expected:Vec<ExpectedMetadata>)->Vec<(ProviderKey,Option<PublicOverlay>)>{
    let ids=expected.iter().map(|r|r.key.provider_series_id.as_str()).collect::<Vec<_>>().join(",");
    let body=tokio::time::timeout(Duration::from_millis(2700),get_body(client,source,&[("ac","detail"),("ids",&ids)])).await.ok().flatten();
    let envelope=body.as_deref().and_then(|b|serde_json::from_slice::<PublicMetadataEnvelope>(b).ok());
    let mut by_id=BTreeMap::<String,PublicMetadataRow>::new();
    if let Some(envelope)=envelope{
        for row in envelope.list {
            if let Some(id)=id_value(&row.vod_id){by_id.entry(id).or_insert(row);}
        }
    }
    let mut result=expected.into_iter().map(|e|{
        let overlay=(||{
            let row=by_id.get(&e.key.provider_series_id)?;
            if id_value(&row.type_id).as_deref()!=Some(e.type_id.as_str())||row.vod_name.as_deref().map(|v|limited(v.trim(),300)).as_deref()!=Some(e.title.as_str()){return None;}
            if let Some(actual)=row.type_name.as_deref().map(str::trim).filter(|s|!s.is_empty()){
                let a=core::explicit_ai_drama(actual);let b=core::explicit_ai_drama(&e.raw_category);
                if a.is_none()!=b.is_none(){return None;}
                if let (Some(x),Some(y))=(a,b){if x!=Category::Unknown&&y!=Category::Unknown&&x!=y{return None;}}
                if a.is_none()&&!core::explicit_short_drama(actual){return None;}
            }
            let year=id_value(&row.vod_year).and_then(|s|s.get(..4)?.parse::<u16>().ok()).filter(|y|(1900..=2100).contains(y)).map(|y|y.to_string());
            Some(PublicOverlay{poster:row.vod_pic.as_deref().and_then(public_raster),year,remarks:row.vod_remarks.as_deref().map(str::trim).filter(|s|!s.is_empty()).map(|s|limited(s,80))})
        })();
        (e.key,overlay)
    }).collect::<Vec<_>>();
    // Only these exact-ID/class/title matched records can register potential public image
    // origins. Shared /api/img policy validates real global addresses and the original TLS host.
    let checked=verified_cover_origins(result.iter().filter_map(|(_,o)|o.as_ref()?.poster.as_deref()),Duration::from_millis(2300)).await;
    for (_,overlay) in &mut result{
        if let Some(o)=overlay{
            if o.poster.as_deref().is_some_and(|raw|!cover_origin_approved(raw,&checked)){o.poster=None;}
        }
    }
    result
}
async fn get_json(client:&Client,source:&VodSourceConfig,pairs:&[(&str,&str)])->Option<Value>{
    serde_json::from_slice(&get_body(client,source,pairs).await?).ok()
}
async fn source_categories(client:&Client,source:&VodSourceConfig,grants:&[AiShortGrant])->Option<Vec<(String,String)>> {
    let granted:Vec<_>=grants.iter().filter(|g|g.enabled&&g.source_id==source.id)
        .filter_map(|g|Some((g.category_id.clone()?,g.category_name.clone()?))).collect();
    let candidates=if granted.is_empty(){
        let raw=get_json(client,source,&[("ac","list"),("pg","1"),("pagesize","1")]).await?;
        raw.get("class")?.as_array()?.iter().filter_map(|row|Some((id_value(row.get("type_id")?)?,field(row,"type_name").to_owned()))).collect::<Vec<_>>()
    }else{granted};
    let mut candidates=candidates;
    candidates.sort_by_key(|(_,name)|core::explicit_ai_drama(name).is_none());
    let mut seen=BTreeSet::new();
    Some(candidates.into_iter().filter(|(id,name)|type_id_valid(id)&&(core::explicit_ai_drama(name).is_some()||core::explicit_short_drama(name))&&seen.insert(id.clone())).take(MAX_CATEGORIES).collect())
}
fn now_millis()->u64{std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d|d.as_millis().min(u64::MAX as u128) as u64).unwrap_or(0)}
fn looks_like_html_bytes(bytes: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(64)]).trim_start().to_ascii_lowercase();
    head.starts_with("<!doctype") || head.starts_with("<html") || head.starts_with("<head") || head.starts_with("<body") || head.starts_with("<?xml")
}

async fn read_bounded_probe_bytes(mut resp: reqwest::Response, max_bytes: usize) -> Option<Vec<u8>> {
    let mut buf = Vec::with_capacity(max_bytes.min(4096));
    while buf.len() < max_bytes {
        let Some(chunk) = resp.chunk().await.ok()? else { break; };
        let take = (max_bytes - buf.len()).min(chunk.len());
        buf.extend_from_slice(&chunk[..take]);
    }
    Some(buf)
}

async fn probe_segment_playable(client: &Client, url: &str) -> bool {
    if !crate::media_security::safe_http_url(url, false) {
        return false;
    }
    let Ok(Ok(resp)) = tokio::time::timeout(
        Duration::from_millis(3500),
        client.get(url).header(reqwest::header::RANGE, "bytes=0-511").send(),
    ).await else {
        return false;
    };
    if !resp.status().is_success() {
        return false;
    }
    let Some(bytes) = read_bounded_probe_bytes(resp, 512).await else {
        return false;
    };
    !bytes.is_empty() && !looks_like_html_bytes(&bytes)
}

async fn probe_stream_url_playable(client: &Client, url: &str, format: &str) -> bool {
    if !crate::media_security::safe_http_url(url, false) {
        return false;
    }
    if format == "hls" || url.to_ascii_lowercase().contains(".m3u8") {
        let Ok(Ok(resp)) = tokio::time::timeout(Duration::from_millis(4500), client.get(url).send()).await else {
            return false;
        };
        if !resp.status().is_success() {
            return false;
        }
        let base_url = resp.url().clone();
        let Some(bytes) = read_bounded_probe_bytes(resp, 128 * 1024).await else {
            return false;
        };
        let text = String::from_utf8_lossy(&bytes);
        if !text.trim_start_matches('\u{feff}').trim_start().starts_with("#EXTM3U") {
            return false;
        }
        let Some(first_uri) = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')) else {
            return false;
        };
        let Ok(next_url) = base_url.join(first_uri) else {
            return false;
        };
        if next_url.path().to_ascii_lowercase().ends_with(".m3u8") || text.contains("#EXT-X-STREAM-INF") {
            if !crate::media_security::safe_http_url(next_url.as_str(), false) {
                return false;
            }
            let Ok(Ok(vresp)) = tokio::time::timeout(Duration::from_millis(3800), client.get(next_url.as_str()).send()).await else {
                return false;
            };
            if !vresp.status().is_success() {
                return false;
            }
            let vbase = vresp.url().clone();
            let Some(vbytes) = read_bounded_probe_bytes(vresp, 128 * 1024).await else {
                return false;
            };
            let vtext = String::from_utf8_lossy(&vbytes);
            if !vtext.trim_start_matches('\u{feff}').trim_start().starts_with("#EXTM3U") {
                return false;
            }
            let Some(seg_uri) = vtext.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')) else {
                return false;
            };
            let Ok(seg_url) = vbase.join(seg_uri) else {
                return false;
            };
            return probe_segment_playable(client, seg_url.as_str()).await;
        }
        return probe_segment_playable(client, next_url.as_str()).await;
    }
    probe_segment_playable(client, url).await
}

async fn probe_single_source_health(
    api_client: &Client,
    probe_client: &Client,
    source: &VodSourceConfig,
    categories: &[(String, String)],
    sample_ids: &[String],
    preparsed_streams: Vec<(String, String)>,
    filter_lq: bool,
) -> Option<SourceStreamHealth> {
    let sample_streams = if !preparsed_streams.is_empty() {
        preparsed_streams
    } else {
        let ids = sample_ids.join(",");
        let raw = tokio::time::timeout(
            Duration::from_millis(3800),
            get_json(api_client, source, &[("ac", "detail"), ("ids", &ids)]),
        ).await.ok().flatten()?;
        let list = raw.get("list").and_then(Value::as_array)?;
        if list.is_empty() {
            return None;
        }
        let mut extracted: Vec<(String, String)> = Vec::new();
        let mut matched_rows = 0usize;
        for row in list {
            if let Some(record) = parse_source_record(row, source, categories, filter_lq) {
                matched_rows += 1;
                if let Some((_, s)) = record.streams.iter().find(|(_, s)| s.format == "hls" || s.format == "mp4")
                    .or_else(|| record.streams.first())
                {
                    extracted.push((s.url.clone(), s.format.clone()));
                }
            }
        }
        if matched_rows == 0 {
            return None;
        }
        if extracted.is_empty() {
            return Some(SourceStreamHealth {
                probed: matched_rows.max(2),
                playable: 0,
                checked: Instant::now(),
            });
        }
        extracted
    };
    let probed = sample_streams.len();
    let checks = stream::iter(sample_streams.into_iter().map(|(url, fmt)| {
        let client = probe_client.clone();
        async move { probe_stream_url_playable(&client, &url, &fmt).await }
    }))
    .buffer_unordered(3)
    .collect::<Vec<_>>()
    .await;
    let playable = checks.into_iter().filter(|ok| *ok).count();
    Some(SourceStreamHealth { probed, playable, checked: Instant::now() })
}

async fn probe_capability(client:&Client,source:&VodSourceConfig,grants:&[AiShortGrant])->SourceCapability{
    let start=Instant::now();
    let observed=source_categories(client,source,grants).await;
    SourceCapability{source_id:source.id.clone(),checked:Instant::now(),checked_unix_ms:now_millis(),latency_ms:start.elapsed().as_millis().min(u64::MAX as u128) as u64,
        failed:observed.is_none(),categories:observed.unwrap_or_default(),official:false}
}

fn parse_source_record(raw:&Value,source:&VodSourceConfig,categories:&[(String,String)],filter_lq:bool)->Option<SourceRecord> {
    parse_record(raw,source,categories,filter_lq,true)
}
fn parse_public_record(raw:&Value,source:&VodSourceConfig,categories:&[(String,String)],filter_lq:bool)->Option<SourceRecord>{
    parse_record(raw,source,categories,filter_lq,false)
}
fn parse_record(raw:&Value,source:&VodSourceConfig,categories:&[(String,String)],filter_lq:bool,resolve_streams:bool)->Option<SourceRecord> {
    let provider=ProviderKey{source_id:source.id.clone(),provider_series_id:id_value(raw.get("vod_id")?)?};
    let type_id=id_value(raw.get("type_id")?)?;
    let declared=categories.iter().find(|(id,_)|id==&type_id)?.1.as_str();
    let actual=field(raw,"type_name");
    // A category-filter result can be mislabeled by the origin. A present contradictory category
    // never inherits approval from the request; only a missing name may use the exact class mapping.
    let raw_category=if actual.is_empty(){declared}else{actual};
    let declared_style=core::explicit_ai_drama(declared);
    let actual_style=core::explicit_ai_drama(raw_category);
    if declared_style.is_some()&&actual_style.is_none(){return None;}
    if declared_style.is_none()&&!core::explicit_short_drama(raw_category)&&actual_style.is_none(){return None;}
    if let (Some(a),Some(b))=(declared_style,actual_style){if a!=Category::Unknown&&b!=Category::Unknown&&a!=b{return None;}}
    let style_raw=actual_style.filter(|c|*c!=Category::Unknown).or(declared_style).unwrap_or(Category::Unknown);
    let title=limited(field(raw,"vod_name"),300);
    let remarks=field(raw,"vod_remarks");
    if filter_lq&&vod::is_low_quality_release(remarks,&title){return None;}
    let tags=field(raw,"vod_class").split([',','，','/','、',';','；','|']).map(str::trim).filter(|s|!s.is_empty()).take(24).map(|s|limited(s,100)).collect::<Vec<_>>();
    let overview_raw=field(raw,"vod_content");
    let blurb_raw=if overview_raw.is_empty(){field(raw,"vod_blurb")}else{overview_raw};
    let actor_raw=field(raw,"vod_actor");
    let mut narrative=Narrative::Unknown;
    let mut production=Production::Unknown;
    if declared_style.is_none()&&actual_style.is_none()&&core::explicit_short_drama(raw_category) {
        let lower_meta=format!("{blurb_raw} {remarks}").to_lowercase();
        let has_explicit_ai_meta=tags.iter().any(|t|core::explicit_ai_drama(t).is_some()||core::explicitly_generated(t))
            || ["ai生成","aigc","ai制作","ai短剧","ai真人","ai动画","ai漫剧","文生视频","人工智能生成","即梦ai","可灵ai"]
                .iter().any(|kw|lower_meta.contains(kw));
        if has_explicit_ai_meta {
            narrative=Narrative::ShortDrama;
            production=Production::SourceDeclaresGenerated;
        }
    }
    let year=id_value(raw.get("vod_year").unwrap_or(&Value::Null)).and_then(|s|s.get(..4)?.parse::<u16>().ok()).filter(|v|(1900..=2100).contains(v));
    // No arbitrary source JSON "verified" flag is trusted. Current MacCMS adapter only asserts source declaration.
    // Always run core::classify BEFORE inferring sub-style so explicit style tags in structured_tags
    // (e.g. "AI漫剧,古装,爽文") are honored first and never conflict with heuristic style refinement.
    let mut c=Candidate{provider:provider.clone(),authorized:true,authority:None,title:title.clone(),raw_category:raw_category.into(),structured_tags:tags.clone(),narrative,production,style:style_raw,year,heat:raw.get("vod_hits").and_then(|v|id_value(v)?.parse::<u32>().ok()).unwrap_or(0).min(1_000_000)};
    let Decision::Include(class)=core::classify(&c) else{return None;};
    if class.category==Category::Unknown {
        let refined=core::infer_admitted_style(&title,&tags,&format!("{remarks} {blurb_raw} {actor_raw}"));
        if refined!=Category::Unknown { c.style=refined; }
    }
    let poster=public_raster(field(raw,"vod_pic"));
    let mut by_ref=Vec::new();
    if resolve_streams {
    // The regular VOD parser sorts lines by quality and silently skips duplicate first URLs.
    // Keep source-declared line identity instead, and let episode_identity reject ambiguous labels.
    let group_names=field(raw,"vod_play_from").split("$$$").collect::<Vec<_>>();
    let raw_lines=field(raw,"vod_play_url").split("$$$").take(MAX_LINES_PER_RECORD).collect::<Vec<_>>();
    let mut line_counts=BTreeMap::<String,usize>::new();
    for name in &group_names {
        if !name.trim().is_empty(){*line_counts.entry(name.trim().into()).or_default()+=1;}
    }
    let mut line_names=BTreeSet::new();
    for (line_no,raw_line) in raw_lines.iter().enumerate(){
        let group=group_names.get(line_no).copied().unwrap_or("").trim();
        // A named group uses its stable name when unique; repeated source group names are
        // disambiguated by line index so valid backup CDNs are never silently discarded.
        let labels=raw_line.split('#').take(MAX_EPISODES_PER_RECORD).filter_map(|s|s.split_once('$').map(|(l,_)|l.trim())).collect::<BTreeSet<_>>();
        let group_material=if group.is_empty(){
            let label_key=labels.into_iter().collect::<Vec<_>>().join("|");
            let hosts=raw_line.split('#').take(MAX_EPISODES_PER_RECORD)
                .filter_map(|s|Url::parse(s.split_once('$').map(|(_,u)|u.trim()).unwrap_or(s.trim())).ok())
                .filter_map(|u|u.host_str().map(str::to_owned)).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>().join("|");
            format!("labels:{label_key}|hosts:{hosts}")
        }else if line_counts.get(group).copied().unwrap_or(0)>1{
            format!("named:{group}#line:{line_no}")
        }else{format!("named:{group}")};
        let group_key=format!("{:x}",Sha256::digest(group_material.as_bytes()));
        // Identical unnamed line signatures cannot establish alternate identity; one actual line remains.
        if !line_names.insert(group_key.clone()){continue;}
        let line=LineRef{provider:provider.clone(),line_id:group_key.clone()};
        for segment in raw_line.split('#').take(MAX_EPISODES_PER_RECORD){
            if by_ref.len()>=MAX_STREAMS_PER_RECORD{break;}
            let (label,url)=segment.split_once('$').map(|(l,u)|(l.trim(),u.trim())).unwrap_or(("正片",segment.trim()));
            let Some(format)=vod::maccms_playback_candidate_format(group,url) else{continue;};
            let label=if label.is_empty(){"正片"}else{label};
            let opaque=format!("{}:{}",hex(&group_key),by_ref.len());
            let stream_id=format!("{}:g{}:ep{}",source.id,hex(&group_key),hex(label));
            by_ref.push((EpisodeInput{line:line.clone(),label:limited(label,200),verified:None,provider_episode_id:None,stream_ref:opaque},WebPlayableStream{
                id:stream_id,label:if group.is_empty(){source.name.clone()}else{format!("{} ({})",source.name,limited(group,80))},quality:"片源原画".into(),
                url:url.to_owned(),format:format.into(),
                specs:vec![],bitrate_label:if format=="unknown"{"待媒体类型验证".into()}else{"片源直连".into()},source_kind:"vod".into(),
                note:if format=="unknown"{"AI短剧专区 · 原片源声明线路（待媒体类型验证）".into()}else{"AI短剧专区 · 原片源线路（制作方式由片源声明）".into()}
            }));
        }
    }
    // An ambiguous or missing line remains metadata-only, not imaginary playback.
    if !by_ref.is_empty(){
        let admitted=core::group_candidates(vec![c.clone()]).into_iter().next()?;
        if episode_identity::group_episodes(&admitted,by_ref.iter().map(|(ep,_)|ep.clone()).collect()).is_empty(){by_ref.clear();}
    }
    }
    let mut genres=vec![raw_category.to_owned()];genres.extend(tags.into_iter().filter(|s|s!=raw_category));
    let area=field(raw,"vod_area");
    let region=(!area.is_empty()).then(||vod::normalize_region(area,raw_category));
    let rating=raw.get("vod_score").and_then(|v|v.as_f64().or_else(||v.as_str()?.trim().parse::<f64>().ok())).filter(|v|(0.5..=10.0).contains(v)).map(|v|v as f32);
    let alias=field(raw,"vod_sub");
    let original_title=(!alias.is_empty()&&alias!=title).then(||limited(alias,300));
    let card=WebMediaCard{id:String::new(),kind:"series".into(),sub_category:Some("AI短剧".into()),region,heat_score:c.heat as f32,title,original_title,year:year.map(|y|y.to_string()),rating,
        overview:vod::clean_html(&limited(field(raw,"vod_content"),2000)),genres,poster_url:poster.clone(),backdrop_url:poster,clear_logo_url:None,runtime:if remarks.is_empty(){None}else{Some(limited(remarks,80))},
        cast:vec![],director:vec![],awards:None,badges:vec!["AI短剧".into(),"来源声明".into()],source_label:source.name.clone(),local_path:None};
    let _=class;
    Some(SourceRecord{candidate:c,card,streams:by_ref,official:None,fetched_at:Instant::now(),stale:false,type_id:Some(type_id)})
}

#[derive(Default)]
struct ScanResult {
    source_id:String, records:Vec<SourceRecord>, checked:bool, capable:bool, succeeded:bool, truncated:bool, partial:bool,
}
async fn scan_source(client:&Client,source:&VodSourceConfig,cats:&[(String,String)],filter_lq:bool)->ScanResult{
    let is_public_remote = crate::media_security::safe_http_url(&source.api_url, false);
    let deadline=tokio::time::Instant::now()+Duration::from_secs(if is_public_remote { 7 } else { 5 });
    let mut out=ScanResult{source_id:source.id.clone(),checked:true,capable:!cats.is_empty(),..Default::default()};
    for (category_id,name) in cats{
        let limit=if core::explicit_ai_drama(name).is_some(){MAX_PAGES_PER_CATEGORY}else{2};
        for page in 1..=limit{
            let page_str=page.to_string();
            // For public MacCMS sources, request `ac=detail` directly so we immediately get
            // posters, year/region/tags, and verified playable streams in 1 HTTP call per page,
            // filtering out unplayable/empty-stream entries at scan time. Loopback test fixtures
            // stay on `ac=list` to preserve strict metadata-only fixture contracts.
            let (raw, resolved_detail) = if is_public_remote {
                match tokio::time::timeout_at(deadline,get_json(client,source,&[("ac","detail"),("t",category_id),("pg",&page_str),("pagesize","30")])).await.ok().flatten() {
                    Some(v) if v.get("list").and_then(Value::as_array).is_some() => (v, true),
                    _ => match tokio::time::timeout_at(deadline,get_json(client,source,&[("ac","list"),("t",category_id),("pg",&page_str),("pagesize","30")])).await.ok().flatten() {
                        Some(v) => (v, false),
                        None => { out.partial=true; break; }
                    }
                }
            } else {
                match tokio::time::timeout_at(deadline,get_json(client,source,&[("ac","list"),("t",category_id),("pg",&page_str),("pagesize","30")])).await.ok().flatten() {
                    Some(v) => (v, false),
                    None => { out.partial=true; break; }
                }
            };
            let Some(list)=raw.get("list").and_then(Value::as_array) else{out.partial=true;break;};
            out.succeeded=true;
            if list.len()>MAX_RECORDS_PER_PAGE{out.truncated=true;}
            let remaining=MAX_RECORDS_PER_SOURCE.saturating_sub(out.records.len());
            let admitted=list.iter().take(MAX_RECORDS_PER_PAGE).filter_map(|row|{
                if resolved_detail {
                    let rec = parse_source_record(row,source,cats,filter_lq)?;
                    (!rec.streams.is_empty()).then_some(rec)
                } else {
                    parse_public_record(row,source,cats,filter_lq)
                }
            }).take(remaining.saturating_add(1)).collect::<Vec<_>>();
            if admitted.len()>remaining {out.truncated=true;}
            out.records.extend(admitted.into_iter().take(remaining));
            if out.records.len()>=MAX_RECORDS_PER_SOURCE {out.truncated=true;return out;}
            let page_count=raw.get("pagecount").and_then(id_value).and_then(|s|s.parse::<u32>().ok());
            if list.is_empty()||page_count.is_some_and(|p|page>=p){break;}
            // No pagecount: don't infer "no more" from the number of accepted records.
            if page==limit{out.truncated=true;}
        }
    }
    out
}
// A category-scoped read-only MacCMS title query. Response evidence must
// agree with the requested category AND actual title. It never resolves media.
async fn scan_committed_source(catalog:&AiShortCatalog,source:&VodSourceConfig,cats:&[(String,String)],key:&RemoteQueryKey,epoch:u64,deadline:tokio::time::Instant)->ScanResult{
    let mut out=ScanResult{source_id:source.id.clone(),checked:true,..Default::default()};
    let mut categories=cats.iter().filter(|(_,name)|core::explicit_ai_drama(name).is_some_and(|c|key.category.is_none_or(|wanted|c==wanted||c==Category::Unknown)))
        .cloned().collect::<std::collections::VecDeque<_>>();
    out.capable=!categories.is_empty();
    let mut pages=std::collections::VecDeque::new();
    while let Some((id,name))=categories.pop_front(){pages.push_back((id,name,1u32));}
    for _ in 0..REMOTE_SEARCH_PAGES{
        if catalog.revision()!=epoch||tokio::time::Instant::now()>=deadline{out.partial=true;break;}
        let Some((id,name,page))=pages.pop_front()else{break;};
        let page_str=page.to_string();
        let Some(raw)=tokio::time::timeout_at(deadline,get_json(&catalog.client,source,&[("ac","list"),("t",&id),("wd",&key.query),("pg",&page_str),("pagesize","30")])).await.ok().flatten()
            else{out.partial=true;continue;};
        if catalog.revision()!=epoch{out.partial=true;break;}
        let Some(list)=raw.get("list").and_then(Value::as_array)else{out.partial=true;continue;};
        out.succeeded=true;
        if list.len()>MAX_RECORDS_PER_PAGE{out.truncated=true;}
        let exact_category=[(id.clone(),name.clone())];
        for record in list.iter().take(MAX_RECORDS_PER_PAGE).filter_map(|row|parse_public_record(row,source,&exact_category,key.filter_lq)){
            // Some providers ignore wd or t: never admit unrelated titles/categories.
            if core::title_matches_query(&record.candidate.title,&key.query){out.records.push(record);}
        }
        let page_count=raw.get("pagecount").and_then(id_value).and_then(|v|v.parse::<u32>().ok());
        if !list.is_empty()&&page_count.is_none_or(|p|page<p){pages.push_back((id,name,page+1));}
    }
    out.truncated|=!pages.is_empty();
    out
}
fn official_record(series:crate::official_ai_catalog::OfficialAiSeries,source:&VodSourceConfig)->Option<SourceRecord>{
    let mut structured_tags=series.genres.clone();
    let style=if source.id==crate::official_ai_catalog::CCTV_SOURCE_ID {
        if !structured_tags.iter().any(|t|t=="动画") { structured_tags.push("动画".into()); }
        Category::Animation
    } else {
        core::infer_admitted_style(&series.title,&structured_tags,"")
    };
    let candidate=Candidate{provider:ProviderKey{source_id:source.id.clone(),provider_series_id:series.id.clone()},authorized:true,authority:None,
        title:series.title.clone(),raw_category:"AI短剧".into(),structured_tags,narrative:Narrative::ShortDrama,production:Production::SourceDeclaresGenerated,style,year:None,heat:0};
    if !matches!(core::classify(&candidate),Decision::Include(_)){return None;}
    let mut badges=vec!["官方AI目录".into(),"原站观看".into()];
    if !series.language.is_empty(){badges.push(series.language.clone());}
    let card=WebMediaCard{id:String::new(),kind:"series".into(),sub_category:Some("AI短剧".into()),region:None,heat_score:0.0,title:series.title.clone(),original_title:None,year:None,rating:None,overview:String::new(),
        genres:series.genres.clone(),poster_url:None,backdrop_url:None,clear_logo_url:None,runtime:Some(format!("{} 集 · 官方目录",series.episodes.len())),
        cast:vec![],director:vec![],awards:None,badges,source_label:source.name.clone(),local_path:None};
    Some(SourceRecord{candidate,card,streams:vec![],official:Some(series),fetched_at:Instant::now(),stale:false,type_id:None})
}
fn official_episode_id(group:&CardGroup,episode_id:&str)->String{
    format!("ai-short:official:ep:{:x}",Sha256::digest(format!("{}\0{}",group.id,episode_id).as_bytes()))
}
fn normalize_display_dedup_key(title: &str) -> String {
    let cleaned = vod::normalize_dedup_title(title);
    let mut out = String::with_capacity(cleaned.len());
    for ch in cleaned.chars() {
        let c = match ch {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32((ch as u32) - 0xFEE0).unwrap_or(ch),
            '\u{3000}' => ' ',
            other => other,
        };
        if c.is_alphanumeric() {
            for lc in c.to_lowercase() {
                out.push(lc);
            }
        }
    }
    out
}

fn display_rep_score(
    g: &CardGroup,
    records: &BTreeMap<ProviderKey, SourceRecord>,
    source_health: &BTreeMap<String, u8>,
) -> (u8, u8, u8, u8, u8, u32, u8) {
    let card = records.get(&g.representative.provider).map(|r| &r.card);
    let health_tier = source_health.get(&g.representative.provider.source_id).copied().unwrap_or(1);
    let has_poster = u8::from(card.and_then(|c| c.poster_url.as_deref()).is_some_and(|u| !u.is_empty()));
    let has_rating = u8::from(card.and_then(|c| c.rating).is_some());
    let has_year = u8::from(g.representative.year.is_some() || card.and_then(|c| c.year.as_deref()).is_some());
    let has_remarks = u8::from(card.and_then(|c| c.runtime.as_deref()).is_some_and(|s| !s.is_empty()));
    let cat_known = u8::from(g.classification.category != Category::Unknown);
    (health_tier, has_poster, has_rating, has_year, has_remarks, g.representative.heat, cat_known)
}

fn dedup_and_rank_display_groups(
    rows: Vec<CardGroup>,
    records: &BTreeMap<ProviderKey, SourceRecord>,
    source_health: &BTreeMap<String, u8>,
    sort: Sort,
    committed: bool,
) -> (Vec<CardGroup>, BTreeMap<String, usize>) {
    // Collapse duplicate short dramas across independent MacCMS sources (and duplicate uploads
    // in browse mode), choosing the best representative with verified cover & richest metadata.
    let mut buckets: Vec<(String, Option<u16>, BTreeSet<String>, CardGroup)> = Vec::with_capacity(rows.len());
    let mut index_by_key: BTreeMap<String, Vec<usize>> = BTreeMap::new();

    for g in rows {
        let key = normalize_display_dedup_key(&g.representative.title);
        let year = g.representative.year;
        let src_id = g.representative.provider.source_id.clone();

        let matched_idx = if key.is_empty() {
            None
        } else {
            index_by_key.get(&key).and_then(|indices| {
                indices.iter().copied().find(|&idx| {
                    let (_, existing_year, ref existing_srcs, _) = buckets[idx];
                    let year_ok = match (existing_year, year) {
                        (Some(a), Some(b)) => a == b,
                        _ => true,
                    };
                    if !year_ok {
                        return false;
                    }
                    // Always dedup across different sources; in normal browse mode also collapse same-source duplicates.
                    !committed || !existing_srcs.contains(&src_id)
                })
            })
        };

        if let Some(idx) = matched_idx {
            let (_, ref mut existing_year, ref mut existing_srcs, ref mut rep) = buckets[idx];
            if existing_year.is_none() {
                *existing_year = year;
            }
            existing_srcs.insert(src_id);
            let new_score = display_rep_score(&g, records, source_health);
            let old_score = display_rep_score(rep, records, source_health);
            if new_score > old_score || (new_score == old_score && g.id < rep.id) {
                *rep = g;
            }
        } else {
            let idx = buckets.len();
            let mut srcs = BTreeSet::new();
            srcs.insert(src_id);
            buckets.push((key.clone(), year, srcs, g));
            if !key.is_empty() {
                index_by_key.entry(key).or_default().push(idx);
            }
        }
    }

    let mut source_counts = BTreeMap::new();
    let mut deduped: Vec<(u8, u8, u32, CardGroup)> = buckets
        .into_iter()
        .map(|(_, _, srcs, g)| {
            let sc = srcs.len().max(g.source_count());
            source_counts.insert(g.id.clone(), sc);
            let (health_tier, has_poster, has_rating, has_year, has_remarks, heat, cat_known) = display_rep_score(&g, records, source_health);
            let multi_source_bonus = (sc.saturating_sub(1).min(4) as u32) * 300;
            let quality_score = multi_source_bonus
                + u32::from(has_rating) * 200
                + u32::from(has_year) * 80
                + u32::from(has_remarks) * 60
                + u32::from(cat_known) * 40
                + heat.min(5000);
            (health_tier, has_poster, quality_score, g)
        })
        .collect();

    if sort == Sort::Hot {
        // Verified healthy sources ALWAYS outrank unverified/degraded sources, and verified covers
        // ALWAYS outrank missing-cover placeholders; round-robin across sources within each tier so
        // page 1 is never monopolized by a single provider.
        deduped.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| b.2.cmp(&a.2))
                .then_with(|| a.3.id.cmp(&b.3.id))
        });
        let mut mixed = Vec::with_capacity(deduped.len());
        let mut i = 0;
        while i < deduped.len() {
            let tier = (deduped[i].0, deduped[i].1, deduped[i].2 / 300);
            let mut j = i + 1;
            while j < deduped.len() && (deduped[j].0, deduped[j].1, deduped[j].2 / 300) == tier {
                j += 1;
            }
            let mut by_source: BTreeMap<&str, std::collections::VecDeque<CardGroup>> = BTreeMap::new();
            for (_, _, _, g) in deduped[i..j].iter() {
                by_source
                    .entry(g.representative.provider.source_id.as_str())
                    .or_default()
                    .push_back(g.clone());
            }
            loop {
                let mut added = false;
                for q in by_source.values_mut() {
                    if let Some(item) = q.pop_front() {
                        mixed.push(item);
                        added = true;
                    }
                }
                if !added {
                    break;
                }
            }
            i = j;
        }
        return (mixed, source_counts);
    }

    if sort == Sort::Newest {
        deduped.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.3.representative.year.cmp(&a.3.representative.year))
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| b.2.cmp(&a.2))
                .then_with(|| a.3.id.cmp(&b.3.id))
        });
    }
    (deduped.into_iter().map(|(_, _, _, g)| g).collect(), source_counts)
}

fn meta(group:&CardGroup,records:&BTreeMap<ProviderKey,SourceRecord>)->Value{
    let record=records.get(&group.representative.provider);
    let mut value=json!({"status":group.classification.status.as_str(),"category":group.classification.category.as_str(),
        "source_count":group.source_count(),"confidence":group.classification.confidence.as_str(),"stale":record.is_some_and(|r|r.stale),
        "availability":if record.is_some_and(|r|r.official.is_some()){"official_watch"}else if record.is_some_and(|r|!r.streams.is_empty()){"native_source"}else{"metadata_only"},
        "requires_media_probe":record.is_some_and(|r|r.streams.iter().any(|(_,stream)|stream.format=="unknown")),
        "rights_note":if record.is_some_and(|r|r.official.is_some()){"官方目录；仅原站观看入口"}else{"片源分类声明；实际播放权限及版权归属未独立核验"},
        "evidence":group.classification.evidence.iter().map(|e|json!({"kind":e.kind,"source_id":e.source_id,"label":e.label})).collect::<Vec<_>>()});
    if let Some(official)=record.and_then(|r|r.official.as_ref()){
        value["official_watch_url"]=json!(official.official_watch_url);
        value["official_episode_links"]=json!(official.episodes.iter().map(|e|json!({"episode_id":official_episode_id(group,&e.id),"number":e.number,"title":e.title,"runtime_minutes":e.runtime_minutes,"official_watch_url":e.official_watch_url})).collect::<Vec<_>>());
        value["numbering_ambiguous"]=json!(official.numbering_ambiguous);
        value["declared_episode_count"]=json!(official.declared_episode_count);
        value["missing_episode_numbers"]=json!(official.missing_episode_numbers);
        value["creator"]=json!(official.creator);
        value["creator_url"]=json!(official.creator_url);
        value["language"]=json!(official.language);
    }
    value
}
fn card_for(group:&CardGroup,records:&BTreeMap<ProviderKey,SourceRecord>)->Option<WebMediaCard>{
    let mut c=records.get(&group.representative.provider)?.card.clone();
    c.id=group.id.clone();
    c.kind="series".into();
    if group.source_count()>1 {c.source_label=format!("{} 个已验证同一作品的来源",group.source_count());}
    Some(c)
}
fn detail_for(group:&CardGroup,records:&BTreeMap<ProviderKey,SourceRecord>)->Option<(WebDetailResponse,Value)> {
    let card=card_for(group,records)?;
    if let Some(series)=records.get(&group.representative.provider)?.official.as_ref(){
        let episodes=series.episodes.iter().map(|e|WebEpisode{id:official_episode_id(group,&e.id),season:0,episode:e.number,
            title:e.title.clone(),overview:String::new(),thumbnail:None,released:None,streams:vec![]}).collect();
        return Some((WebDetailResponse{item:card,episodes,streams:vec![],danmaku_samples:vec![]},meta(group,records)));
    }
    let mut inputs=Vec::new();
    let mut streams=BTreeMap::new();
    for key in &group.providers{
        if let Some(record)=records.get(key){
            for (ep,s) in &record.streams{
                let mut ep=ep.clone();
                ep.stream_ref=format!("{}:{}:{}",hex(&key.source_id),hex(&key.provider_series_id),ep.stream_ref);
                streams.insert(ep.stream_ref.clone(),s.clone());
                inputs.push(ep);
            }
        }
    }
    let eps=episode_identity::group_episodes(group,inputs);
    let episodes=eps.into_iter().filter_map(|ep|{
        let mut available=ep.streams.iter().filter_map(|s|streams.get(&s.stream_ref).cloned()).collect::<Vec<_>>();
        if available.is_empty(){return None;}
        available.sort_by_key(|s| match s.format.as_str() { "hls" => 0u8, "mp4" => 1, _ => 2 });
        Some(WebEpisode{id:ep.id,season:ep.number.as_ref().map(|n|n.season).unwrap_or(1),episode:ep.number.as_ref().map(|n|n.episode).unwrap_or(0),title:ep.label,
            overview:String::new(),thumbnail:card.poster_url.clone(),released:card.year.clone(),streams:available})
    }).collect::<Vec<_>>();
    let first=episodes.first().map(|e|e.streams.clone()).unwrap_or_default();
    Some((WebDetailResponse{item:card,episodes,streams:first,danmaku_samples:vec![]},meta(group,records)))
}
fn filters(q:&AiShortQuery)->Result<Filters,&'static str>{
    let category=match q.category.as_deref().unwrap_or("all"){"all"=>None,"live_action"=>Some(Category::LiveAction),"comic"=>Some(Category::Comic),"animation"=>Some(Category::Animation),"unknown"=>Some(Category::Unknown),_=>return Err("未知AI短剧分类")};
    let status=match q.status.as_deref().unwrap_or("all"){"all"=>None,"source_declared"=>Some(Status::SourceDeclared),"confirmed"=>Some(Status::Confirmed),_=>return Err("未知证据状态")};
    let sort=match q.sort.as_deref().unwrap_or("hot"){"hot"|"rating"=>Sort::Hot,"newest"=>Sort::Newest,"title"=>Sort::Title,_=>return Err("未知排序方式")};
    Ok(Filters{category,status,source:q.source.as_ref().filter(|v|v.as_str()!="all"&&!v.is_empty()).cloned(),query:q.q.clone().unwrap_or_default(),sort,page:q.page.unwrap_or(1).max(1),page_size:q.page_size.unwrap_or(24).clamp(1,60)})
}
fn year_bucket(year:u16)->String{
    if year>=2023{year.to_string()}else if year>=2020{"2020-2022".into()}else{"更早".into()}
}
fn matches_year(year:Option<&str>,filter:&str)->bool{
    if filter=="全部"||filter=="all"{return true;}
    let Some(y)=year.and_then(|s|s.parse::<u16>().ok())else{return false;};
    match filter{"2020-2022"=>(2020..=2022).contains(&y),"更早"=>y<2020,_=>filter.parse::<u16>().ok()==Some(y)}
}
fn snapshot_fresh(snapshot:&Snapshot)->bool{
    // Never turn a cold/upstream transient one-card result into a three-minute empty directory.
    let ttl=if snapshot.partial{Duration::from_secs(if snapshot.groups.len()<8{8}else{25})}else{LIVE_TTL};
    snapshot.created.elapsed()<ttl
}
fn error_json(code:&str,msg:&str)->Value{json!({"ok":false,"error":msg,"error_code":code,"items":[],"has_more":false,"source_status":"unavailable"})}

impl AiShortCatalog {
    pub async fn invalidate(&self){
        self.epoch.fetch_add(1,Ordering::AcqRel);
        self.snapshot.write().await.clear();
        self.remote_snapshots.write().await.clear();
        self.probe_cursor.store(0,Ordering::Release);
        self.capabilities.write().await.clear();
        self.stream_health.write().await.clear();
        self.metadata.write().await.clear();
    }
    pub fn revision(&self)->u64{self.epoch.load(Ordering::Acquire)}
    pub async fn grants(&self)->Vec<AiShortGrant>{self.grants.read().await.clone()}
    pub async fn set_grants(&self,grants:Vec<AiShortGrant>,sources:&[VodSourceConfig])->Result<(),String>{
        validate_grants(&grants,sources)?;
        *self.grants.write().await=grants;
        self.invalidate().await;
        Ok(())
    }
    async fn hydrate_visible(&self,sources:&[VodSourceConfig],snapshot:&Snapshot,visible:&[CardGroup],verified_originals:&BTreeMap<String,bool>)->BTreeMap<ProviderKey,PublicOverlay>{
        let epoch=snapshot.epoch;
        let grants=self.grants.read().await.clone();
        {
            let mut cache=self.metadata.write().await;
            cache.retain(|_,v|v.valid(epoch));
        }
        let cached=self.metadata.read().await.clone();
        let mut pending=BTreeMap::<String,Vec<ExpectedMetadata>>::new();
        let keys=visible.iter().take(24).filter_map(|g|{
            let r=snapshot.records.get(&g.representative.provider)?;
            if r.official.is_some()||r.card.poster_url.as_deref().is_some_and(|raw|cover_origin_approved(raw,verified_originals)){return None;}
            Some((r.candidate.provider.clone(),r))
        }).collect::<Vec<_>>();
        let mut seen=BTreeSet::new();
        for (key,record) in &keys{
            if !seen.insert(key.clone())||cached.contains_key(key){continue;}
            let Some(type_id)=record.type_id.as_ref()else{continue;};
            if !sources.iter().any(|s|s.id==key.source_id&&eligible(s,&grants)&&vod::is_maccms_source(s)){continue;}
            pending.entry(key.source_id.clone()).or_default().push(ExpectedMetadata{key:key.clone(),title:record.candidate.title.clone(),type_id:type_id.clone(),raw_category:record.candidate.raw_category.clone()});
        }
        let mut jobs=Vec::new();
        let mut waiting=BTreeSet::new();
        for (source_id,expected) in pending{
            let Some(source)=sources.iter().find(|s|s.id==source_id).cloned()else{continue;};
            for batch in expected.chunks(8){
                waiting.extend(batch.iter().map(|e|e.key.clone()));
                jobs.push((source.clone(),batch.to_vec()));
            }
        }
        if !jobs.is_empty(){
            let client=self.client.clone();
            let task=stream::iter(jobs.into_iter().map(move |(source,batch)|{let c=client.clone();async move{hydrate_batch(&c,&source,batch).await}})).buffer_unordered(4);
            tokio::pin!(task);
            let deadline=tokio::time::Instant::now()+Duration::from_millis(3500);
            let mut results=Vec::new();
            while let Ok(Some(batch))=tokio::time::timeout_at(deadline,task.next()).await{
                for (k,value) in batch{waiting.remove(&k);results.push((k,value));}
            }
            results.extend(waiting.into_iter().map(|k|(k,None)));
            if self.epoch.load(Ordering::Acquire)==epoch{
                let mut cache=self.metadata.write().await;
                if self.epoch.load(Ordering::Acquire)==epoch{
                    for (k,overlay) in results{cache.insert(k,MetadataCache{overlay,fetched:Instant::now(),epoch});}
                    if cache.len()>2048{
                        let mut oldest=cache.iter().map(|(k,v)|(v.fetched,k.clone())).collect::<Vec<_>>();
                        oldest.sort();
                        for (_,k) in oldest.into_iter().take(cache.len()-2048){cache.remove(&k);}
                    }
                }
            }
        }
        if self.epoch.load(Ordering::Acquire)!=epoch{return BTreeMap::new();}
        let live=self.metadata.read().await;
        keys.into_iter().filter_map(|(k,_)|Some((k.clone(),live.get(&k)?.overlay.clone()?))).collect()
    }
    pub async fn provider_capabilities(&self,sources:&[VodSourceConfig])->Vec<Value>{
        let cache=self.capabilities.read().await;
        let grants=self.grants.read().await;
        sources.iter().map(|s|{
            let enabled=eligible(s,&grants);
            if enabled {
                if let Some(cap)=cache.get(&s.id).filter(|v|v.valid()){return cap.json();}
            }
            json!({"source_id":s.id,"provider_kind":vod::provider_kind(s),
                "state":if enabled{"unknown"}else{"disabled"},"metadata_only":true,
                "official_watch":s.id==crate::official_ai_catalog::HOLLYWOOD_SOURCE_ID||s.id==crate::official_ai_catalog::CCTV_SOURCE_ID,"categories":[]})
        }).collect()
    }
    async fn cached_capability(&self,source:&VodSourceConfig,grants:&[AiShortGrant],epoch:u64)->SourceCapability{
        if let Some(v)=self.capabilities.read().await.get(&source.id).filter(|c|c.valid()).cloned(){return v;}
        let started=Instant::now();
        let result=tokio::time::timeout(Duration::from_secs(3),probe_capability(&self.client,source,grants)).await.unwrap_or_else(|_|SourceCapability{source_id:source.id.clone(),categories:vec![],checked:Instant::now(),checked_unix_ms:std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64,latency_ms:started.elapsed().as_millis() as u64,failed:true,official:false});
        let mut caps=self.capabilities.write().await;
        if self.epoch.load(Ordering::Acquire)==epoch {caps.insert(source.id.clone(),result.clone());}
        result
    }
    async fn verify_source_stream_health(
        &self,
        maccms_meta: &BTreeMap<String, (VodSourceConfig, Vec<(String, String)>)>,
        records: &BTreeMap<ProviderKey, SourceRecord>,
        filter_lq: bool,
        epoch: u64,
    ) -> BTreeMap<String, SourceStreamHealth> {
        let mut result = BTreeMap::new();
        let mut to_probe: Vec<(VodSourceConfig, Vec<(String, String)>, Vec<String>, Vec<(String, String)>)> = Vec::new();
        let cached = self.stream_health.read().await.clone();
        for (source_id, (source, cats)) in maccms_meta {
            // Only probe real public remote MacCMS CDNs; keep loopback/local test fixtures untouched.
            if !crate::media_security::safe_http_url(&source.api_url, false) {
                continue;
            }
            if let Some(h) = cached.get(source_id).filter(|h| h.valid()) {
                result.insert(source_id.clone(), h.clone());
                continue;
            }
            // Pick the 3 NEWEST records (highest numeric vod_id) rather than the oldest
            // lexicographical BTreeMap keys so archived/expired old entries never poison health scores.
            let mut source_recs: Vec<(&ProviderKey, &SourceRecord)> = records
                .iter()
                .filter(|(k, _)| &k.source_id == source_id)
                .collect();
            source_recs.sort_by(|(a, _), (b, _)| {
                let na = a.provider_series_id.parse::<u64>().unwrap_or(0);
                let nb = b.provider_series_id.parse::<u64>().unwrap_or(0);
                nb.cmp(&na).then_with(|| b.provider_series_id.cmp(&a.provider_series_id))
            });
            let sample_ids: Vec<String> = source_recs
                .iter()
                .take(3)
                .map(|(k, _)| k.provider_series_id.clone())
                .collect();
            let preparsed_streams: Vec<(String, String)> = source_recs
                .iter()
                .take(3)
                .filter_map(|(_, r)| {
                    r.streams
                        .iter()
                        .find(|(_, s)| s.format == "hls" || s.format == "mp4")
                        .or_else(|| r.streams.first())
                        .map(|(_, s)| (s.url.clone(), s.format.clone()))
                })
                .collect();
            if !sample_ids.is_empty() {
                to_probe.push((source.clone(), cats.clone(), sample_ids, preparsed_streams));
            }
        }
        if to_probe.is_empty() {
            return result;
        }
        let queued_ids: BTreeSet<String> = to_probe.iter().map(|(s, _, _, _)| s.id.clone()).collect();
        let api_client = self.client.clone();
        let probe_client = self.probe_client.clone();
        let jobs = stream::iter(to_probe.into_iter().map(move |(source, cats, sample_ids, preparsed)| {
            let api_client = api_client.clone();
            let probe_client = probe_client.clone();
            async move {
                let health = probe_single_source_health(&api_client, &probe_client, &source, &cats, &sample_ids, preparsed, filter_lq).await;
                (source.id, health)
            }
        }))
        .buffer_unordered(16);
        tokio::pin!(jobs);
        let deadline = tokio::time::Instant::now() + Duration::from_millis(9500);
        let mut fresh = Vec::new();
        while let Ok(Some((source_id, health_opt))) = tokio::time::timeout_at(deadline, jobs.next()).await {
            if let Some(health) = health_opt {
                result.insert(source_id.clone(), health.clone());
                fresh.push((source_id, health));
            }
        }
        // Any source that timed out without producing a single playable sample is demoted to
        // degraded (tier 0) instead of quietly staying unverified (tier 1) and winning page 1.
        for id in queued_ids {
            if !result.contains_key(&id) {
                let h = SourceStreamHealth { probed: 1, playable: 0, checked: Instant::now() };
                result.insert(id.clone(), h.clone());
                fresh.push((id, h));
            }
        }
        if !fresh.is_empty() && self.epoch.load(Ordering::Acquire) == epoch {
            let mut map = self.stream_health.write().await;
            if self.epoch.load(Ordering::Acquire) == epoch {
                for (id, h) in fresh {
                    map.insert(id, h);
                }
            }
        }
        let healthy_ids: Vec<&str> = result.iter().filter(|(_, h)| h.tier() == 2).map(|(id, _)| id.as_str()).collect();
        let dead_ids: Vec<&str> = result.iter().filter(|(_, h)| h.is_dead()).map(|(id, _)| id.as_str()).collect();
        tracing::info!(?healthy_ids, ?dead_ids, "AI short drama stream health probe finished");
        result
    }
    async fn refresh_snapshot(&self,sources:&[VodSourceConfig],filter_lq:bool,epoch:u64)->Option<Arc<Snapshot>>{
        let _lock=self.refresh.lock().await;
        if self.revision()!=epoch{return None;}
        if let Some(cached)=self.snapshot.read().await.get(&filter_lq).cloned().filter(|v|v.epoch==epoch&&snapshot_fresh(v)){return Some(cached);}
        let previous=self.snapshot.read().await.get(&filter_lq).cloned().filter(|v|v.epoch==epoch&&v.created.elapsed()<PAGE_LEASE);
        let grants=self.grants.read().await.clone();
        let mut enabled=sources.iter().filter(|s|eligible(s,&grants)).cloned().collect::<Vec<_>>();
        enabled.sort_by(|a,b|a.priority.cmp(&b.priority).then_with(||a.id.cmp(&b.id)));
        let mut distinct=BTreeSet::new();enabled.retain(|s|distinct.insert(s.id.clone()));
        let eligible_ids=enabled.iter().map(|s|s.id.clone()).collect::<BTreeSet<_>>();
        let official=enabled.iter().filter(|s|s.id==crate::official_ai_catalog::HOLLYWOOD_SOURCE_ID&&s.api_url==crate::official_ai_catalog::HOLLYWOOD_API_URL
            ||s.id==crate::official_ai_catalog::CCTV_SOURCE_ID&&s.api_url==crate::official_ai_catalog::CCTV_CATALOG_URL).cloned().collect::<Vec<_>>();
        let mut source_pool=enabled.into_iter().filter(vod::is_maccms_source).collect::<Vec<_>>();
        let mut truncated=source_pool.len()>MAX_PROBE_SOURCES;
        if source_pool.len()>MAX_PROBE_SOURCES{let len=source_pool.len();let offset=self.probe_cursor.fetch_add(MAX_PROBE_SOURCES as u64,Ordering::AcqRel) as usize%len;source_pool.rotate_left(offset);source_pool.truncate(MAX_PROBE_SOURCES);}
        let count=source_pool.len()+official.len();
        let mut candidates=Vec::<(VodSourceConfig,SourceCapability)>::new();
        let mut partial=false;
        let mut checked_sources=BTreeSet::new();let mut failed_sources=BTreeSet::new();let mut deferred_sources=BTreeSet::new();
        let mut scanned=0;
        let mut healthy_without_category=BTreeSet::new();
        // The category capability is discovered independently of priority, so a source late in the
        // ordinary cinematic priority list can still contribute thousands of AI-labelled titles.
        {
            let catalog=self.clone();let probe_grants=grants.clone();
            let jobs=stream::iter(source_pool.into_iter().map(move |source|{
                let catalog=catalog.clone();let grants=probe_grants.clone();
                async move {let cap=catalog.cached_capability(&source,&grants,epoch).await;(source,cap)}
            })).buffer_unordered(16);
            tokio::pin!(jobs);
            let deadline=tokio::time::Instant::now()+Duration::from_secs(7);
            while let Ok(Some((source,cap)))=tokio::time::timeout_at(deadline,jobs.next()).await{
                scanned+=1;checked_sources.insert(source.id.clone());
                partial|=cap.failed;if cap.failed{failed_sources.insert(source.id.clone());}
                if !cap.categories.is_empty()&&!cap.failed {candidates.push((source,cap));}
                else if !cap.failed{healthy_without_category.insert(source.id);}
            }
        }
        if scanned < count-official.len(){partial=true;truncated=true;}
        // Exact AI categories first, then a bounded metadata-only short-drama tag check.
        candidates.sort_by(|(a,ca),(b,cb)| (cb.exact_count()>0).cmp(&(ca.exact_count()>0))
            .then_with(||a.priority.cmp(&b.priority)).then_with(||ca.latency_ms.cmp(&cb.latency_ms)).then_with(||a.id.cmp(&b.id)));
        let mut generic_count=0;
        candidates.retain(|(source,c)|{
            if c.exact_count()>0{return true;}
            if generic_count>=6{truncated=true;deferred_sources.insert(source.id.clone());return false;}
            generic_count+=1;true
        });
        let mut source_options=candidates.iter().map(|(s,_)|json!({"id":s.id,"label":s.name,"provider_kind":"maccms"})).collect::<Vec<_>>();
        for source in &official{source_options.push(json!({"id":source.id,"label":source.name,"provider_kind":"official_catalog"}));}
        let maccms_meta:BTreeMap<String,(VodSourceConfig,Vec<(String,String)>)>=candidates.iter().map(|(s,c)|(s.id.clone(),(s.clone(),c.categories.clone()))).collect();
        let mut all_candidates=Vec::new();
        let mut records=BTreeMap::<ProviderKey,SourceRecord>::new();
        let mut fresh_sources=healthy_without_category;
        let mut ingest=|result:ScanResult|{
            partial|=result.partial;truncated|=result.truncated;
            if result.succeeded&&!result.partial{fresh_sources.insert(result.source_id.clone());}
            for r in result.records{
                all_candidates.push(r.candidate.clone());
                let key=r.candidate.provider.clone();
                match records.get(&key){
                    Some(old) if old.streams.len()>=r.streams.len()=>{},
                    _=>{records.insert(key,r);}
                }
            }
            (usize::from(result.succeeded),usize::from(result.capable))
        };
        let expected_scan_ids=candidates.iter().map(|(s,_)|s.id.clone()).chain(official.iter().map(|s|s.id.clone())).collect::<BTreeSet<_>>();
        let mut completed_scan_ids=BTreeSet::new();
        let total_scans=expected_scan_ids.len();
        let (mut done,mut succeeded,mut capable)=(0,0,0);
        let deadline=tokio::time::Instant::now()+Duration::from_secs(13);
        // Official metadata retrieval is a separate branch: no MacCMS parameters, redirects or media fetch.
        let official_task=async{
            let tasks=stream::iter(official.into_iter().map(|source|async move{
                let started=Instant::now();
                let response=if source.id==crate::official_ai_catalog::CCTV_SOURCE_ID{crate::official_ai_catalog::fetch_cctv_ai().await}else{crate::official_ai_catalog::fetch_hollywood_ai().await};
                (source,started,response)
            })).buffer_unordered(2);
            tokio::pin!(tasks);
            let mut results=Vec::new();
            while let Ok(Some((source,started,response)))=tokio::time::timeout_at(deadline,tasks.next()).await{
            let failed=response.is_err();
            let cap=SourceCapability{source_id:source.id.clone(),categories:if failed{vec![]}else{vec![("series".into(),"AI短剧".into())]},checked:Instant::now(),checked_unix_ms:now_millis(),
                latency_ms:started.elapsed().as_millis().min(u64::MAX as u128) as u64,failed,official:true};
            if self.epoch.load(Ordering::Acquire)==epoch{
                let mut caps=self.capabilities.write().await;
                if self.epoch.load(Ordering::Acquire)==epoch{caps.insert(source.id.clone(),cap);}
            }
            let result=match response{
                Ok(catalog)=>ScanResult{source_id:source.id.clone(),records:catalog.series.into_iter().filter_map(|r|official_record(r,&source)).collect(),checked:true,capable:true,succeeded:true,truncated:catalog.truncated,partial:false},
                Err(_)=>ScanResult{source_id:source.id.clone(),partial:true,..Default::default()},
            };
            results.push(result);
            }
            results
        };
        let maccms_task=async{
            let client=self.client.clone();
            let jobs=stream::iter(candidates.into_iter().map(move |(source,cap)|{
                let client=client.clone();
                async move{scan_source(&client,&source,&cap.categories,filter_lq).await}
            })).buffer_unordered(6);
            tokio::pin!(jobs);
            let mut results=Vec::new();
            while let Ok(Some(result))=tokio::time::timeout_at(deadline,jobs.next()).await{results.push(result);}
            results
        };
        let (results,official_results)=tokio::join!(maccms_task, official_task);
        for result in results.into_iter().chain(official_results){
            checked_sources.insert(result.source_id.clone());completed_scan_ids.insert(result.source_id.clone());
            if result.partial||!result.succeeded{failed_sources.insert(result.source_id.clone());}
            done+=1;let (a,b)=ingest(result);succeeded+=a;capable+=b;
        }
        drop(ingest);
        if done<total_scans {partial=true;truncated=true;}
        deferred_sources.extend(eligible_ids.difference(&checked_sources).cloned());
        deferred_sources.extend(expected_scan_ids.difference(&completed_scan_ids).cloned());
        if !deferred_sources.is_empty(){partial=true;}
        let mut stale_sources=BTreeSet::new();
        if let Some(old)=previous {
            for (key,old_record) in &old.records {
                if !fresh_sources.contains(&key.source_id)&&eligible_ids.contains(&key.source_id)&&old_record.fetched_at.elapsed()<PAGE_LEASE&&!records.contains_key(key){
                    let mut record=old_record.clone();record.stale=true;
                    all_candidates.push(record.candidate.clone());records.insert(key.clone(),record);stale_sources.insert(key.source_id.clone());
                }
            }
        }
        let stale_sources=stale_sources.into_iter().collect::<Vec<_>>();
        if !stale_sources.is_empty(){partial=true;}
        for id in &stale_sources{if !source_options.iter().any(|o|o["id"].as_str()==Some(id)){if let Some(s)=sources.iter().find(|s|&s.id==id){source_options.push(json!({"id":s.id,"label":s.name,"provider_kind":vod::provider_kind(s)}));}}}
        if self.epoch.load(Ordering::Acquire)!=epoch{return None;}
        // Cached metadata becomes part of the next immutable snapshot; don't shift a live page
        // ordering mid-session when visual enrichment finishes.
        let cache=self.metadata.read().await;
        for (key,r) in records.iter_mut(){
            if let Some(overlay)=cache.get(key).filter(|v|v.valid(epoch)).and_then(|v|v.overlay.as_ref()){
                apply_public_overlay(&mut r.card,overlay);
                if r.candidate.year.is_none(){r.candidate.year=r.card.year.as_deref().and_then(|y|y.parse().ok());}
            }
        }
        for c in &mut all_candidates{
            if c.year.is_none(){c.year=records.get(&c.provider).and_then(|r|r.candidate.year);}
        }
        drop(cache);
        let source_health=self.verify_source_stream_health(&maccms_meta,&records,filter_lq,epoch).await;
        if self.epoch.load(Ordering::Acquire)!=epoch{return None;}
        let dead_sources:BTreeSet<String>=source_health.iter().filter_map(|(id,h)|h.is_dead().then_some(id.clone())).collect();
        if !dead_sources.is_empty() && records.keys().any(|k|!dead_sources.contains(&k.source_id)){
            tracing::info!(dead_sources=?dead_sources,"AI short drama catalog filtered dead/unplayable sources");
            records.retain(|k,_|!dead_sources.contains(&k.source_id));
            all_candidates.retain(|c|!dead_sources.contains(&c.provider.source_id));
            source_options.retain(|opt|opt.get("id").and_then(Value::as_str).is_none_or(|id|!dead_sources.contains(id)));
        }
        let health_tiers:BTreeMap<String,u8>=source_health.into_iter().map(|(id,h)|(id,h.tier())).collect();
        let groups=core::group_candidates(all_candidates);
        let snapshot=Arc::new(Snapshot{id:uuid::Uuid::new_v4().simple().to_string(),created:Instant::now(),epoch,filter_low_quality:filter_lq,groups,records,queried:count,succeeded,capable,checked:checked_sources.len(),failed:failed_sources.len(),deferred:deferred_sources.len(),truncated,partial,source_options,stale_sources,source_health:health_tiers});
        let mut slot=self.snapshot.write().await;
        if self.epoch.load(Ordering::Acquire)!=epoch{return None;}
        slot.insert(filter_lq,snapshot.clone());
        Some(snapshot)
    }
    async fn committed_snapshot(&self,sources:&[VodSourceConfig],key:&RemoteQueryKey,epoch:u64)->Option<Arc<Snapshot>>{
        if self.revision()!=epoch{return None;}
        let prior=self.remote_snapshots.read().await.get(key).cloned().filter(|v|v.epoch==epoch&&v.created.elapsed()<PAGE_LEASE);
        // A failed result is briefly reusable, but may be retried after five seconds.
        if let Some(v)=prior.as_ref().filter(|v|v.created.elapsed()<Duration::from_secs(if v.partial{5}else{30})){return Some(v.clone());}
        let base=self.snapshot.read().await.get(&key.filter_lq).cloned().filter(|s|s.epoch==epoch&&s.created.elapsed()<PAGE_LEASE);
        let grants=self.grants.read().await.clone();
        let mut eligible_sources=sources.iter().filter(|s|eligible(s,&grants)&&vod::is_maccms_source(s)&&key.source.as_ref().is_none_or(|id|id==&s.id)).cloned().collect::<Vec<_>>();
        let known=self.capabilities.read().await;
        eligible_sources.sort_by(|a,b|{
            let exact=|s:&VodSourceConfig|known.get(&s.id).is_some_and(|c|c.valid()&&!c.failed&&c.exact_count()>0);
            exact(b).cmp(&exact(a)).then_with(||a.priority.cmp(&b.priority)).then_with(||a.id.cmp(&b.id))
        });drop(known);
        let mut distinct=BTreeSet::new();eligible_sources.retain(|s|distinct.insert(s.id.clone()));
        let eligible_ids=sources.iter().filter(|s|eligible(s,&grants)&&key.source.as_ref().is_none_or(|id|id==&s.id)).map(|s|s.id.clone()).collect::<BTreeSet<_>>();
        let source_count=eligible_sources.len();
        let mut truncated=source_count>REMOTE_SEARCH_SOURCES||base.as_ref().is_some_and(|s|s.truncated);
        eligible_sources.truncate(REMOTE_SEARCH_SOURCES);
        let mut records=BTreeMap::<ProviderKey,SourceRecord>::new();
        let mut candidates=Vec::new();let mut partial=false;
        // Keep previously admitted exact query matches. Do not mutate the normal browse or
        // suggestion cache; never copy unrelated or revoked provider records into this pool.
        if let Some(b)=base.as_ref(){
            let filters=Filters{category:key.category,source:key.source.clone(),query:key.query.clone(),..Default::default()};
            for g in core::select_groups(&b.groups,&filters){
                for provider in g.providers.iter().filter(|k|eligible_ids.contains(&k.source_id)){
                    if records.len()>=REMOTE_SEARCH_RECORDS{truncated=true;break;}
                    if let Some(r)=b.records.get(provider){records.insert(provider.clone(),r.clone());candidates.push(r.candidate.clone());}
                }
            }
        }
        let deadline=tokio::time::Instant::now()+REMOTE_SEARCH_BUDGET;
        let mut complete=BTreeSet::new();let mut checked=0;let mut succeeded=0;let mut capable=0;let mut failed=0;
        let used=eligible_sources.len();
        let mut source_options=base.as_ref().map(|s|s.source_options.clone()).unwrap_or_default();
        if let Ok(_permit)=self.remote_slots.try_acquire(){
            let jobs=stream::iter(eligible_sources.into_iter().map(|source|{
                let catalog=self.clone();let grants=grants.clone();let key=key.clone();
                async move{
                    let cap=tokio::time::timeout_at(deadline,catalog.cached_capability(&source,&grants,epoch)).await.ok();
                    let result=if let Some(cap)=cap.filter(|c|!c.failed){
                        scan_committed_source(&catalog,&source,&cap.categories,&key,epoch,deadline).await
                    }else{ScanResult{source_id:source.id.clone(),partial:true,..Default::default()}};
                    (source,result)
                }
            })).buffer_unordered(REMOTE_SEARCH_SOURCES);
            tokio::pin!(jobs);
            while let Ok(Some((source,result)))=tokio::time::timeout_at(deadline,jobs.next()).await{
                if self.revision()!=epoch{return None;}
                checked+=1;capable+=usize::from(result.capable);succeeded+=usize::from(result.succeeded);
                if result.partial{failed+=1;partial=true;}
                truncated|=result.truncated;
                if result.succeeded&&!result.partial&&!result.truncated{complete.insert(source.id.clone());}
                if result.capable&&!source_options.iter().any(|v|v["id"].as_str()==Some(source.id.as_str())){
                    source_options.push(json!({"id":source.id,"label":source.name,"provider_kind":"maccms"}));
                }
                for r in result.records{
                    let provider=r.candidate.provider.clone();
                    if !records.contains_key(&provider)&&records.len()>=REMOTE_SEARCH_RECORDS{truncated=true;continue;}
                    // Independent provider IDs never combine by title. Feed duplicate observations to
                    // the existing conflict-aware grouping rather than silently choosing metadata.
                    candidates.push(r.candidate.clone());records.insert(provider,r);
                }
            }
            if checked<used{partial=true;truncated=true;}
        }else if used>0{partial=true;truncated=true;}
        if self.revision()!=epoch{return None;}
        // Same query + same registry generation LKG only, no revival of reconfigured sources.
        let mut stale_sources=BTreeSet::new();
        if let Some(old)=prior{
            for (provider,r) in &old.records{
                if !eligible_ids.contains(&provider.source_id)||complete.contains(&provider.source_id)||records.contains_key(provider)||r.fetched_at.elapsed()>=PAGE_LEASE{continue;}
                if records.len()>=REMOTE_SEARCH_RECORDS{truncated=true;break;}
                let mut r=r.clone();r.stale=true;stale_sources.insert(provider.source_id.clone());candidates.push(r.candidate.clone());records.insert(provider.clone(),r);
            }
        }
        if partial && !records.is_empty(){
            for(provider,r)in records.iter_mut(){if !complete.contains(&provider.source_id)&&r.fetched_at.elapsed()>REMOTE_SEARCH_BUDGET{r.stale=true;stale_sources.insert(provider.source_id.clone());}}
        }
        let groups=core::group_candidates(candidates);
        let health_tiers:BTreeMap<String,u8>=self.stream_health.read().await.iter().filter(|(_,h)|h.valid()).map(|(id,h)|(id.clone(),h.tier())).collect();
        let snapshot=Arc::new(Snapshot{id:uuid::Uuid::new_v4().simple().to_string(),created:Instant::now(),epoch,filter_low_quality:key.filter_lq,groups,records,queried:used,succeeded,capable,checked,failed,deferred:source_count.saturating_sub(checked),truncated,partial,source_options,stale_sources:stale_sources.into_iter().collect(),source_health:health_tiers});
        let mut slot=self.remote_snapshots.write().await;
        if self.revision()!=epoch{return None;}
        // Keep a bounded number of independent immutable query generations.
        if !slot.contains_key(key)&&slot.len()>=REMOTE_SEARCH_CACHES{
            if let Some(old)=slot.iter().min_by_key(|(_,s)|s.created).map(|(k,_)|k.clone()){slot.remove(&old);}
        }
        slot.insert(key.clone(),snapshot.clone());Some(snapshot)
    }
    pub async fn browse(&self,sources:&[VodSourceConfig],q:&AiShortQuery)->Value{self.browse_at(sources,q,self.revision()).await}
    pub async fn browse_at(&self,sources:&[VodSourceConfig],q:&AiShortQuery,epoch:u64)->Value{
        if self.revision()!=epoch{return error_json("snapshot_changed","片源配置已改变，请重新加载AI短剧");}
        let f=match filters(q){Ok(f)=>f,Err(msg)=>return error_json("bad_request",msg)};
        let filter_lq=q.filter_low_quality.unwrap_or(true);
        let committed=if q.remote_search==Some(true){
            match RemoteQueryKey::new(q,&f){Ok(k)=>Some(k),Err(msg)=>return error_json("bad_request",msg)}
        }else{None};
        let snapshot=if let Some(key)=committed.as_ref(){
            let existing=self.remote_snapshots.read().await.get(key).cloned().filter(|v|v.epoch==epoch&&v.created.elapsed()<PAGE_LEASE);
            if let Some(expected)=&q.snapshot_id{
                match existing.filter(|v|&v.id==expected){Some(v)=>v,None=>return error_json("snapshot_expired","搜索目录已更新，请从第一页重新搜索")}
            }else if f.page>1{return error_json("snapshot_expired","请从第一页重新搜索");}
            else{match self.committed_snapshot(sources,key,epoch).await{Some(v)=>v,None=>return error_json("snapshot_changed","片源配置已改变，请重新搜索AI短剧")}}
        }else{
            let existing=self.snapshot.read().await.get(&filter_lq).cloned().filter(|v|v.epoch==epoch&&v.created.elapsed()<PAGE_LEASE);
            if let Some(expected)=&q.snapshot_id{
                match existing.filter(|v|v.id==*expected){Some(v)=>v,None=>return error_json("snapshot_expired","AI短剧目录已刷新，请从第一页重新加载")}
            }else if let Some(v)=existing.filter(|v|f.page>1||snapshot_fresh(v)){v}
            else{match self.refresh_snapshot(sources,filter_lq,epoch).await{Some(v)=>v,None=>return error_json("snapshot_changed","片源配置已改变，请重新加载AI短剧")}}
        };
        if self.epoch.load(Ordering::Acquire)!=snapshot.epoch{return error_json("snapshot_changed","片源配置已改变，请重新加载AI短剧");}
        let year=q.year.as_deref().unwrap_or("全部");let region=q.region.as_deref().unwrap_or("全部");
        if !(matches!(year,"all"|"全部"|"2020-2022"|"更早")||year.parse::<u16>().is_ok_and(|y|(1900..=2100).contains(&y))){
            return error_json("bad_request","未知年份筛选");
        }
        if !matches!(region,"all"|"全部"|"中国大陆"|"中国港台"|"日本"|"韩国"|"欧美"|"其他"){return error_json("bad_request","未知地区筛选");}
        let all_cards=snapshot.groups.iter().filter_map(|g|card_for(g,&snapshot.records)).collect::<Vec<_>>();
        let available_years=all_cards.iter().filter_map(|c|c.year.as_deref()?.parse::<u16>().ok().map(year_bucket)).collect::<BTreeSet<_>>();
        let available_regions=all_cards.iter().filter_map(|c|c.region.clone()).collect::<BTreeSet<_>>();
        let has_ratings=all_cards.iter().any(|c|c.rating.is_some());
        let filtered=snapshot.groups.iter().filter(|g|{
            let Some(record)=snapshot.records.get(&g.representative.provider)else{return false;};
            matches_year(record.card.year.as_deref(),year)&&(matches!(region,"all"|"全部")||record.card.region.as_deref()==Some(region))
        }).cloned().collect::<Vec<_>>();
        let raw_rows=core::select_groups(&filtered,&f);
        let (mut rows, merged_source_counts)=dedup_and_rank_display_groups(raw_rows,&snapshot.records,&snapshot.source_health,f.sort,committed.is_some());
        if q.sort.as_deref()==Some("rating"){
            let rating=|g:&CardGroup|snapshot.records.get(&g.representative.provider).and_then(|r|r.card.rating);
            let has_poster=|g:&CardGroup|snapshot.records.get(&g.representative.provider).and_then(|r|r.card.poster_url.as_deref()).is_some_and(|u|!u.is_empty());
            // Stable sort preserves deterministic quality/source diversity when real ratings tie or are missing.
            rows.sort_by(|a,b|has_poster(b).cmp(&has_poster(a)).then_with(||rating(b).partial_cmp(&rating(a)).unwrap_or(std::cmp::Ordering::Equal)));
        }
        let page=core::page_selected(rows,snapshot.groups.len(),f.page,f.page_size);
        // Metadata list responses sometimes contain covers already. Verify their actual public
        // origin before exposing them, and let a failed original attempt exact-ID public metadata
        // hydration rather than circumvent the shared image connector's checks.
        let original_origins=verified_cover_origins(page.items.iter().filter_map(|g|
            snapshot.records.get(&g.representative.provider)?.card.poster_url.as_deref()),
            Duration::from_millis(if committed.is_some(){400}else{2300})).await;
        if self.epoch.load(Ordering::Acquire)!=snapshot.epoch{return error_json("snapshot_changed","片源配置已改变，请重新加载AI短剧");}
        // The committed route has a shared 3.5s query budget. Do not start secondary
        // provider detail/cover hydration traffic; use verified covers or neutral fallback.
        let overlays=if committed.is_some(){BTreeMap::new()}else{self.hydrate_visible(sources,&snapshot,&page.items,&original_origins).await};
        if self.epoch.load(Ordering::Acquire)!=snapshot.epoch{return error_json("snapshot_changed","片源配置已改变，请重新加载AI短剧");}
        let items=page.items.iter().filter_map(|g|{
            let mut card=card_for(g,&snapshot.records)?;
            if card.poster_url.as_deref().is_some_and(|raw|!cover_origin_approved(raw,&original_origins)){
                card.poster_url=None;card.backdrop_url=None;
            }
            if let Some(meta)=overlays.get(&g.representative.provider){apply_public_overlay(&mut card,meta);}
            let mut value=serde_json::to_value(card).ok()?;
            let mut m=meta(g,&snapshot.records);
            if let Some(&sc)=merged_source_counts.get(&g.id){
                if let Some(obj)=m.as_object_mut(){obj.insert("source_count".into(),json!(sc));}
            }
            value.as_object_mut()?.insert("ai_short".into(),m);Some(value)
        }).collect::<Vec<_>>();
        let source_status=if !snapshot.stale_sources.is_empty(){SourceStatus::Partial}
            else if snapshot.partial&&snapshot.succeeded==0&&snapshot.groups.is_empty(){SourceStatus::Unavailable}
            else if snapshot.partial{SourceStatus::Partial}
            else if page.total==0{SourceStatus::Empty}else{SourceStatus::Ready};
        json!({"ok":true,"items":items,"page":page.page,"page_size":page.page_size,"total":page.total,"has_more":page.has_more,
            "source_status":source_status.as_str(),"sources_queried":snapshot.queried,"classified_count":page.classified_count,
            "source_options":snapshot.source_options,"snapshot_id":snapshot.id,"scan_truncated":snapshot.truncated,"sources_succeeded":snapshot.succeeded,
            "sources_checked":snapshot.checked,"sources_failed":snapshot.failed,"sources_deferred":snapshot.deferred,"sources_capable":snapshot.capable,
            "available_years":available_years,"available_regions":available_regions,"has_ratings":has_ratings,
            "remote_search":committed.is_some(),"source_revision":format!("{}:{}",self.revision_salt,snapshot.epoch),"stale":!snapshot.stale_sources.is_empty(),"stale_sources":snapshot.stale_sources})
    }
    pub async fn cached_cards(&self)->Vec<WebMediaCard>{
        let epoch=self.epoch.load(Ordering::Acquire);
        let snapshots=self.snapshot.read().await.values().filter(|s|s.epoch==epoch&&s.created.elapsed()<PAGE_LEASE).cloned().collect::<Vec<_>>();
        let mut by_id=BTreeMap::new();for s in snapshots{for g in &s.groups{if let Some(card)=card_for(g,&s.records){by_id.insert(card.id.clone(),card);}}}
        let cards=by_id.into_values().collect();
        if self.epoch.load(Ordering::Acquire)==epoch {cards}else{vec![]}
    }
    pub async fn detail(&self,sources:&[VodSourceConfig],id:&str)->Option<(WebDetailResponse,Value)>{
        self.detail_with_filter(sources,id,true).await
    }
    /// The caller's explicit low-quality preference must match list and exact detail;
    /// it never replaces enabled-source, category or exact provider identity checks.
    pub async fn detail_with_filter(&self,sources:&[VodSourceConfig],id:&str,filter_low_quality:bool)->Option<(WebDetailResponse,Value)>{self.detail_at(sources,id,filter_low_quality,self.revision()).await}
    pub async fn detail_at(&self,sources:&[VodSourceConfig],id:&str,filter_low_quality:bool,epoch:u64)->Option<(WebDetailResponse,Value)>{
        if self.revision()!=epoch{return None;}
        let snapshot=self.snapshot.read().await.get(&filter_low_quality).cloned().filter(|s|s.epoch==epoch&&s.created.elapsed()<PAGE_LEASE);
        if let Some(s)=snapshot{
            if let Some(g)=s.groups.iter().find(|g|g.id==id){
                if s.records.get(&g.representative.provider).is_some_and(|r|r.official.is_some()||!r.streams.is_empty()){
                    let mut detail=detail_for(g,&s.records);
                    // Attach verified backup lines from OTHER already-admitted healthy AI short-drama
                    // sources in the same snapshot with the exact same normalized title & episode.
                    if let Some((ref mut d, _)) = detail {
                        let norm_title = normalize_display_dedup_key(&g.representative.title);
                        if !norm_title.is_empty() && s.records.get(&g.representative.provider).is_some_and(|r| r.official.is_none()) {
                            let mut alt_groups: Vec<&CardGroup> = s.groups.iter().filter(|other| {
                                other.id != g.id
                                    && other.representative.provider.source_id != g.representative.provider.source_id
                                    && normalize_display_dedup_key(&other.representative.title) == norm_title
                                    && match (g.representative.year, other.representative.year) { (Some(a), Some(b)) => a == b, _ => true }
                                    && s.records.get(&other.representative.provider).is_some_and(|r| r.official.is_none() && !r.streams.is_empty())
                            }).collect();
                            alt_groups.sort_by(|a, b| {
                                let ha = s.source_health.get(&a.representative.provider.source_id).copied().unwrap_or(1);
                                let hb = s.source_health.get(&b.representative.provider.source_id).copied().unwrap_or(1);
                                hb.cmp(&ha).then_with(|| a.id.cmp(&b.id))
                            });
                            for alt in alt_groups.into_iter().take(4) {
                                let Some((alt_d, _)) = detail_for(alt, &s.records) else { continue; };
                                let both_single = d.episodes.len() == 1 && alt_d.episodes.len() == 1;
                                for ep in &mut d.episodes {
                                    let matching = alt_d.episodes.iter().find(|aep| {
                                        both_single
                                            || (ep.episode > 0 && aep.season == ep.season && aep.episode == ep.episode)
                                            || (ep.episode == 0 && aep.title == ep.title)
                                    });
                                    if let Some(mep) = matching {
                                        for st in &mep.streams {
                                            if !ep.streams.iter().any(|ex| ex.url == st.url) {
                                                ep.streams.push(st.clone());
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(first) = d.episodes.first() {
                                d.streams = first.streams.clone();
                            }
                        }
                    }
                    return (self.epoch.load(Ordering::Acquire)==epoch).then_some(detail).flatten();
                }
            }
        }
        // Restart/cached favorite recovery uses only the exact source ID + provider's stable record ID.
        // Never infer from title, never query other providers, and never accept a response with a different record ID.
        let key=provider_from_card_id(id)?;
        let grants=self.grants.read().await.clone();
        let source=sources.iter().find(|s|s.id==key.source_id&&eligible(s,&grants))?;
        if source.id==crate::official_ai_catalog::HOLLYWOOD_SOURCE_ID||source.id==crate::official_ai_catalog::CCTV_SOURCE_ID{
            let result=if source.id==crate::official_ai_catalog::CCTV_SOURCE_ID&&source.api_url==crate::official_ai_catalog::CCTV_CATALOG_URL{
                crate::official_ai_catalog::fetch_cctv_ai().await
            }else if source.id==crate::official_ai_catalog::HOLLYWOOD_SOURCE_ID&&source.api_url==crate::official_ai_catalog::HOLLYWOOD_API_URL{
                crate::official_ai_catalog::fetch_hollywood_ai().await
            }else{return None;};
            let series=result.ok()?.series.into_iter().find(|s|s.id==key.provider_series_id)?;
            let record=official_record(series,source)?;
            let group=core::group_candidates(vec![record.candidate.clone()]).into_iter().find(|g|g.id==id)?;
            if self.epoch.load(Ordering::Acquire)!=epoch{return None;}
            return detail_for(&group,&BTreeMap::from([(key,record)]));
        }
        if !vod::is_maccms_source(source){return None;}
        let categories=self.cached_capability(source,&grants,epoch).await.categories;
        if categories.is_empty(){return None;}
        let raw=get_json(&self.client,source,&[("ac","detail"),("ids",&key.provider_series_id)]).await?;
        let row=raw.get("list")?.as_array()?.iter().find(|r|id_value(r.get("vod_id").unwrap_or(&Value::Null)).as_deref()==Some(key.provider_series_id.as_str()))?;
        let record=parse_source_record(row,source,&categories,filter_low_quality)?;
        let group=core::group_candidates(vec![record.candidate.clone()]).into_iter().find(|g|g.id==id)?;
        let records=BTreeMap::from([(key,record)]);
        if self.epoch.load(Ordering::Acquire)!=epoch{return None;}
        detail_for(&group,&records)
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn fixture_source()->VodSourceConfig{VodSourceConfig{id:"vod:custom:synthetic".into(),name:"合成来源".into(),api_url:"http://127.0.0.1:9".into(),enabled:true,ad_free:false,priority:1,last_latency_ms:None,status:"fixture".into()}}
    fn raw(id:u32,cat:u32,name:&str)->Value{json!({"vod_id":id,"type_id":cat,"type_name":name,"vod_name":"合成短篇","vod_year":"2026","vod_class":"悬疑","vod_play_from":"fixture","vod_play_url":"第02集$http://127.0.0.1:9/b.mp4#第03集$http://127.0.0.1:9/c.mp4"})}
    #[test]fn strict_category_and_provider_id(){
        let s=fixture_source();let cats=vec![("7".into(),"AI漫剧".into())];
        let record=parse_source_record(&raw(42,7,"AI漫剧"),&s,&cats,true).unwrap();
        assert!(parse_source_record(&raw(42,7,"普通短剧"),&s,&cats,true).is_none());
        assert!(parse_source_record(&raw(42,8,"AI漫剧"),&s,&cats,true).is_none());
        let g=core::group_candidates(vec![record.candidate.clone()]).remove(0);
        assert_eq!(provider_from_card_id(&g.id),Some(record.candidate.provider.clone()));
        let r=BTreeMap::from([(record.candidate.provider.clone(),record)]);
        let (d,proof)=detail_for(&g,&r).unwrap();assert_eq!(d.item.id,g.id);assert_eq!(d.item.kind,"series");
        assert_eq!(d.episodes[0].episode,2);assert_eq!(d.episodes[0].streams[0].url,"http://127.0.0.1:9/b.mp4");assert_eq!(proof["status"],"source_declared");
    }
    #[test]
    fn exact_ai_extensionless_detail_marks_candidate_unverified(){
        let source=fixture_source();
        let mut item=raw(42,7,"AI漫剧");
        item["vod_play_from"]=json!("fixturem3u8$$$embed");
        item["vod_play_url"]=json!("第02集$http://127.0.0.1:9/media/opaque$$$第02集$http://127.0.0.1:9/watch/opaque");
        let cats=vec![("7".into(),"AI漫剧".into())];
        let record=parse_source_record(&item,&source,&cats,true).unwrap();
        let group=core::group_candidates(vec![record.candidate.clone()]).remove(0);
        let (detail,proof)=detail_for(&group,&BTreeMap::from([(record.candidate.provider.clone(),record)])).unwrap();
        assert_eq!(detail.item.id,group.id);
        assert_eq!(detail.episodes.len(),1);
        assert_eq!(detail.episodes[0].episode,2);
        assert_eq!(detail.episodes[0].streams.len(),1);
        assert_eq!(detail.episodes[0].streams[0].format,"unknown");
        assert_eq!(proof["requires_media_probe"],true);
        assert!(detail.episodes[0].streams[0].note.contains("待媒体类型验证"));
        // Metadata scan never resolves candidate URLs; no stream appears in list.
        let public_record=parse_public_record(&item,&source,&cats,true).unwrap();
        assert!(public_record.streams.is_empty());
    }
    #[tokio::test]
    async fn explicit_quality_preference_is_consistent_across_list_and_exact_detail(){
        use axum::{Router,Json,extract::Query,routing::get};
        use std::collections::HashMap;
        async fn fixture(Query(q):Query<HashMap<String,String>>)->Json<Value>{
            let mut item=raw(42,7,"AI漫剧");
            item["vod_remarks"]=json!("枪版");
            if q.get("ac").map(String::as_str)==Some("detail"){
                assert_eq!(q.get("ids").map(String::as_str),Some("42"));
                return Json(json!({"list":[item]}));
            }
            // Metadata-only source list; no fixture media route is served or requested.
            item.as_object_mut().unwrap().remove("vod_play_from");
            item.as_object_mut().unwrap().remove("vod_play_url");
            Json(json!({"class":[{"type_id":7,"type_name":"AI漫剧"}],"list":[item],"pagecount":1}))
        }
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address=listener.local_addr().unwrap();
        let server=tokio::spawn(async move {axum::serve(listener,Router::new().route("/fixture",get(fixture))).await.unwrap();});
        let mut source=fixture_source();
        source.api_url=format!("http://{address}/fixture");
        let sources=vec![source];
        let catalog=AiShortCatalog::default();
        let allow=AiShortQuery{filter_low_quality:Some(false),..Default::default()};
        let list=catalog.browse(&sources,&allow).await;
        assert_eq!(list["items"].as_array().map(Vec::len),Some(1));
        let id=list["items"][0]["id"].as_str().unwrap().to_owned();
        assert!(catalog.detail(&sources,&id).await.is_none());
        assert!(catalog.detail_with_filter(&sources,&id,true).await.is_none());
        let (detail,proof)=catalog.detail_with_filter(&sources,&id,false).await.unwrap();
        assert_eq!(detail.item.id,id);
        assert_eq!(proof["availability"],"native_source");
        assert_eq!(detail.episodes[0].episode,2);
        let mut disabled=sources.clone();
        disabled[0].enabled=false;
        assert!(catalog.detail_with_filter(&disabled,&id,false).await.is_none());
        let mut unsafe_category=raw(42,7,"普通短剧");
        unsafe_category["vod_remarks"]=json!("枪版");
        assert!(parse_source_record(&unsafe_category,&sources[0],&[("7".into(),"AI漫剧".into())],false).is_none());
        let strict=catalog.browse(&sources,&AiShortQuery::default()).await;
        assert_eq!(strict["items"].as_array().map(Vec::len),Some(0));
        server.abort();
    }
    #[test]fn public_metadata_cover_is_raster_and_typed(){
        for bad in ["file:///tmp/poster.png","http://127.0.0.1/poster.png","http://192.168.1.2/a.png","https://bad.local/a.jpg","https://x.example/a.svg","https://user:pass@images.site/a.jpg","https://images.site/a.mp4","https://cdn.public-site.com/static/nopic.jpg"]{assert!(public_raster(bad).is_none());}
        assert!(public_raster("https://cdn.public-site.com/p.jpg?size=320").is_some());
        assert!(public_raster("https://hongniuzyimage.com/cover/eabe8e1fe6add3ddf6d65b6df954b376").is_some());
        let vetted=BTreeMap::from([("https://cdn.public-site.com".to_owned(),true)]);
        assert!(cover_origin_approved("https://cdn.public-site.com/other.jpg",&vetted));
        assert!(!cover_origin_approved("http://cdn.public-site.com/other.jpg",&vetted));
        assert!(!cover_origin_approved("https://other.public-site.com/other.jpg",&vetted));
        let env:PublicMetadataEnvelope=serde_json::from_value(json!({"list":[{"vod_id":42,"type_id":7,"type_name":"AI漫剧","vod_name":"样片","vod_pic":"https://cdn.public-site.com/p.jpg","vod_play_url":{"arbitrary":"ignored"}}]})).unwrap();
        assert_eq!(env.list[0].vod_id,42);
        assert_eq!(env.list[0].vod_pic.as_deref(),Some("https://cdn.public-site.com/p.jpg"));
    }
    #[test]fn display_dedup_collapses_cross_source_duplicates_and_ranks_covers_first(){
        let mk = |src:&str,id:&str,title:&str,poster:Option<&str>,heat:u32| -> (CardGroup, SourceRecord) {
            let prov = ProviderKey { source_id: src.into(), provider_series_id: id.into() };
            let cand = Candidate {
                provider: prov.clone(), authorized: true, authority: None, title: title.into(),
                raw_category: "AI漫剧".into(), structured_tags: vec![], narrative: Narrative::Unknown,
                production: Production::Unknown, style: Category::Comic, year: Some(2026), heat,
            };
            let Decision::Include(class) = core::classify(&cand) else { panic!("expected include"); };
            let g = CardGroup { id: format!("ai-short:p:{src}:{id}"), representative: cand.clone(), providers: vec![prov.clone()], classification: class };
            let rec = SourceRecord {
                candidate: cand,
                card: WebMediaCard {
                    id: g.id.clone(), kind: "series".into(), sub_category: Some("AI漫剧".into()),
                    title: title.into(), original_title: None, year: Some("2026".into()), region: None,
                    rating: None, overview: String::new(), genres: vec![], poster_url: poster.map(str::to_string),
                    backdrop_url: poster.map(str::to_string), clear_logo_url: None, runtime: Some("全80集".into()),
                    director: vec![], cast: vec![], awards: None, badges: vec![], heat_score: heat as f32,
                    source_label: src.into(), local_path: None,
                },
                streams: vec![], official: None, fetched_at: Instant::now(), stale: false, type_id: Some("41".into()),
            };
            (g, rec)
        };
        let rows_and_recs = vec![
            mk("vod:a", "1", "中国神话", None, 999),
            mk("vod:a", "2", "燃春续昼第四季", None, 50),
            mk("vod:b", "3", "燃春续昼 第四季", Some("https://cdn.example.com/rc.jpg"), 40),
            mk("vod:c", "4", "燃春续昼第四季", Some("https://cdn.example.com/rc2.jpg"), 60),
            mk("vod:a", "5", "属二sure", Some("https://cdn.example.com/s2.jpg"), 10),
            mk("vod:b", "6", "属二SURE", Some("https://cdn.example.com/s2b.jpg"), 20),
        ];
        let mut records = BTreeMap::new();
        let mut groups = Vec::new();
        for (g, r) in rows_and_recs {
            records.insert(g.representative.provider.clone(), r);
            groups.push(g);
        }
        let (out, counts) = dedup_and_rank_display_groups(groups, &records, &BTreeMap::new(), Sort::Hot, false);
        assert_eq!(out.len(), 3, "6 raw rows must collapse into 3 unique titles");
        assert_eq!(out[2].representative.title, "中国神话");
        assert_eq!(normalize_display_dedup_key(&out[0].representative.title), "燃春续昼第四季");
        assert_eq!(counts.get(&out[0].id), Some(&3));
        assert!(records.get(&out[0].representative.provider).unwrap().card.poster_url.is_some());
        assert_eq!(counts.get(&out[1].id), Some(&2));

        // Healthy source (tier 2) must win representative selection over degraded source (tier 0)
        // even when the degraded source has higher heat.
        let health = BTreeMap::from([("vod:b".to_owned(), 2u8), ("vod:c".to_owned(), 0u8)]);
        let (out_h, _) = dedup_and_rank_display_groups(
            vec![
                mk("vod:b", "3", "燃春续昼 第四季", Some("https://cdn.example.com/rc.jpg"), 40).0,
                mk("vod:c", "4", "燃春续昼第四季", Some("https://cdn.example.com/rc2.jpg"), 999).0,
            ],
            &records,
            &health,
            Sort::Hot,
            false,
        );
        assert_eq!(out_h.len(), 1);
        assert_eq!(out_h[0].representative.provider.source_id, "vod:b");
    }
    #[test]fn duplicate_play_from_groups_preserve_backup_lines_and_filter_html_share(){
        let source = fixture_source();
        let cats = vec![("56".into(), "AI动画短剧".into())];
        let mut item = raw(99, 56, "AI动画短剧");
        item["vod_play_from"] = json!("ffm3u8$$$ffm3u8");
        item["vod_play_url"] = json!("第01集$http://127.0.0.1:9/share/abc123$$$第01集$http://127.0.0.1:9/2026/a/index.m3u8");
        let rec = parse_source_record(&item, &source, &cats, true).unwrap();
        assert_eq!(rec.candidate.style, Category::Animation);
        let group = core::group_candidates(vec![rec.candidate.clone()]).remove(0);
        let (detail, _) = detail_for(&group, &BTreeMap::from([(rec.candidate.provider.clone(), rec)])).unwrap();
        assert_eq!(detail.episodes.len(), 1);
        assert_eq!(detail.episodes[0].streams.len(), 1);
        assert_eq!(detail.episodes[0].streams[0].format, "hls");
        assert!(detail.episodes[0].streams[0].url.ends_with("/index.m3u8"));
    }
    #[test]fn source_permission_and_encoded_request(){
        let mut s=fixture_source();s.api_url="http://127.0.0.1:9/vod?token=fixture&wd=old".into();
        assert!(eligible(&s,&[]));let q=request_url(&s,&[("ac","detail"),("ids","9&wd=not-another-param")]).unwrap();
        assert_eq!(q.query_pairs().find(|(k,_)|k=="ids").unwrap().1,"9&wd=not-another-param");assert!(!q.query_pairs().any(|(k,_)|k=="wd"));
        s.id="vod:builtin".into();assert!(eligible(&s,&[]));
        let grant=AiShortGrant{source_id:s.id.clone(),enabled:true,category_id:None,category_name:None};assert!(eligible(&s,&[grant.clone()]));assert!(validate_grants(&[grant],&[s]).is_ok());
    }
}

#[cfg(test)]
mod committed_search_tests {
    use super::*;
    use axum::{Router,Json,extract::{State,Query},routing::get,http::StatusCode};
    use std::{collections::HashMap,sync::{Arc,atomic::{AtomicUsize,Ordering}},time::Instant as Wall};
    #[derive(Clone,Default)]
    struct Fixture {queries:Arc<AtomicUsize>,mode:Arc<AtomicUsize>,started:Arc<AtomicUsize>}
    fn row(id:u32,cat:u32,title:&str)->Value{
        json!({"vod_id":id,"type_id":cat,"type_name":if cat==41{"AI漫剧"}else{"普通短剧"},"vod_name":title,"vod_year":"2026","vod_play_from":"fixture","vod_play_url":format!("01$http://127.0.0.1:9/owned-{id}.mp4")})
    }
    async fn serve(State(s):State<Fixture>,Query(q):Query<HashMap<String,String>>)->(StatusCode,Json<Value>){
        let page=q.get("pg").and_then(|p|p.parse::<usize>().ok()).unwrap_or(1).max(1);
        if let Some(id)=q.get("ids").and_then(|v|v.parse::<u32>().ok()){
            return (StatusCode::OK,Json(json!({"list":[row(id,41,"合成深层目标")]})));
        }
        if let Some(word)=q.get("wd"){
            s.queries.fetch_add(1,Ordering::SeqCst);s.started.fetch_add(1,Ordering::SeqCst);
            assert_eq!(q.get("t").map(String::as_str),Some("41"));
            if s.mode.load(Ordering::SeqCst)==1{return (StatusCode::SERVICE_UNAVAILABLE,Json(json!({})))}
            if s.mode.load(Ordering::SeqCst)==2{tokio::time::sleep(Duration::from_secs(6)).await;}
            let start=(page-1)*18;let end=(start+18).min(28);
            let mut rows=(start..end).map(|i|row(1000+i as u32,41,word)).collect::<Vec<_>>();
            // Deliberately malicious provider replies despite t/wd; these must never be admitted.
            rows.push(row(3000,91,word));rows.push(row(3001,41,"不同查询非匹配"));
            return (StatusCode::OK,Json(json!({"list":rows,"pagecount":2})));
        }
        if q.get("t").is_none(){return (StatusCode::OK,Json(json!({"class":[{"type_id":41,"type_name":"AI漫剧"},{"type_id":91,"type_name":"普通短剧"}],"list":[],"pagecount":1})))}
        let start=(page-1)*18;let end=(start+18).min(100);
        let rows=(start..end).map(|i|if i<72{row(100+i as u32,41,&format!("常规合成目录 {i}"))}else{row(1000+(i-72)as u32,41,"合成深层目标")}).collect::<Vec<_>>();
        (StatusCode::OK,Json(json!({"list":rows,"pagecount":6})))
    }
    async fn setup()->(AiShortCatalog,Vec<VodSourceConfig>,Fixture,tokio::task::JoinHandle<()>) {
        let state=Fixture::default();let app=Router::new().fallback(get(serve)).with_state(state.clone());
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url=format!("http://{}",listener.local_addr().unwrap());let handle=tokio::spawn(async move{axum::serve(listener,app).await.unwrap();});
        let mut catalog=AiShortCatalog::default();catalog.client=Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(5)).build().unwrap();
        (catalog,vec![VodSourceConfig{id:"vod:custom:remote-test".into(),name:"本机合成源".into(),api_url:url,enabled:true,ad_free:false,priority:1,last_latency_ms:None,status:"fixture".into()}],state,handle)
    }
    fn items(v:&Value)->Vec<Value>{v["items"].as_array().unwrap().clone()}
    fn query(word:&str,remote:bool)->AiShortQuery{AiShortQuery{q:Some(word.into()),remote_search:Some(remote),page_size:Some(25),..Default::default()}}
    #[tokio::test]async fn committed_query_recovers_beyond_four_pages_and_has_independent_snapshot(){
        let (catalog,sources,state,server)=setup().await;
        let base=catalog.browse(&sources,&AiShortQuery{page_size:Some(60),..Default::default()}).await;
        assert_eq!(base["scan_truncated"],true);assert_eq!(base["total"],72);
        assert_eq!(catalog.browse(&sources,&query("合成深层目标",false)).await["total"],0);
        assert_eq!(state.queries.load(Ordering::SeqCst),0);
        let first=catalog.browse(&sources,&query("合成深层目标",true)).await;assert_eq!(first["remote_search"],true,"{first}");assert_eq!(first["total"],28,"{first}");assert_eq!(items(&first).len(),25);
        let mut next=query("合成深层目标",true);next.page=Some(2);next.snapshot_id=first["snapshot_id"].as_str().map(str::to_string);
        let last=catalog.browse(&sources,&next).await;assert_eq!(items(&last).len(),3);assert_eq!(state.queries.load(Ordering::SeqCst),2);
        let ids=items(&first).into_iter().chain(items(&last)).map(|v|v["id"].as_str().unwrap().to_string()).collect::<BTreeSet<_>>();assert_eq!(ids.len(),28);
        assert_eq!(catalog.cached_cards().await.len(),72,"committed query must not mutate suggestions/base index");
        let exact=ids.iter().next().unwrap();let detail=catalog.detail(&sources,exact).await.unwrap();assert_eq!(detail.0.item.id,*exact);
        let invalid=AiShortQuery{q:Some("另一查询".into()),..next};assert_eq!(catalog.browse(&sources,&invalid).await["error_code"],"snapshot_expired");
        let before=state.queries.load(Ordering::SeqCst);assert_eq!(catalog.browse(&sources,&query("",true)).await["error_code"],"bad_request");assert_eq!(state.queries.load(Ordering::SeqCst),before);
        server.abort();
    }
    #[tokio::test]async fn committed_failed_refresh_retains_same_query_lkg_and_revoke_rejects_late(){
        let (catalog,sources,state,server)=setup().await;
        let q=query("合成深层目标",true);let initial=catalog.browse(&sources,&q).await;assert_eq!(initial["total"],28);
        {let mut slot=catalog.remote_snapshots.write().await;for value in slot.values_mut(){Arc::make_mut(value).created=Wall::now()-Duration::from_secs(31);}}
        state.mode.store(1,Ordering::SeqCst);let failed=catalog.browse(&sources,&q).await;assert_eq!(failed["total"],28);assert_eq!(failed["source_status"],"partial");assert_eq!(failed["stale"],true);
        state.mode.store(2,Ordering::SeqCst);let before=state.started.load(Ordering::SeqCst);let c=catalog.clone();let ss=sources.clone();
        let pending=tokio::spawn(async move{c.browse(&ss,&query("撤销合成目标",true)).await});
        tokio::time::timeout(Duration::from_secs(3),async{while state.started.load(Ordering::SeqCst)==before{tokio::time::sleep(Duration::from_millis(10)).await;}}).await.unwrap();
        catalog.invalidate().await;
        let stale=pending.await.unwrap();assert_eq!(stale["error_code"],"snapshot_changed");assert!(catalog.remote_snapshots.read().await.is_empty());
        server.abort();
    }
    #[tokio::test]async fn committed_cancel_drops_future_without_publishing_or_sending_more_pages(){
        let (catalog,sources,state,server)=setup().await;state.mode.store(2,Ordering::SeqCst);
        let c=catalog.clone();let ss=sources.clone();let pending=tokio::spawn(async move{c.browse(&ss,&query("取消合成查询",true)).await});
        tokio::time::timeout(Duration::from_secs(3),async{while state.started.load(Ordering::SeqCst)==0{tokio::time::sleep(Duration::from_millis(10)).await;}}).await.unwrap();
        pending.abort();assert!(pending.await.unwrap_err().is_cancelled());tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(state.queries.load(Ordering::SeqCst),1);assert!(catalog.remote_snapshots.read().await.is_empty());server.abort();
    }
}
