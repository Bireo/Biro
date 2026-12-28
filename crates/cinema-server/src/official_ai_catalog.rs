//! Hollywood.AI's documented public, read-only catalogue (https://hollywood.ai/agents).
//! Official external watch links ONLY. No video extraction, embedding, reposting, artwork
//! proxy, user query/history upload, credentials, playback claim or native media stream.
use futures_util::StreamExt;
use reqwest::{Client, StatusCode};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;
use url::Url;

pub const HOLLYWOOD_SOURCE_ID: &str = "official_catalog:hollywood_ai";
pub const HOLLYWOOD_API_URL: &str = "https://hollywood.ai/api/agent/search";
pub const HOLLYWOOD_DOCUMENTATION_URL: &str = "https://hollywood.ai/agents";
const PAGE_SIZE: usize = 50;
const MAX_PAGES: usize = 8;
const MAX_RECORDS: usize = PAGE_SIZE * MAX_PAGES;
const MAX_BODY_BYTES: usize = 768 * 1024;
const MAX_EP_NUMBER: u32 = 2000;
const SHORT_SERIES_MAX_MINUTES: f64 = 10.0;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct OfficialAiEpisode {
    /// Real provider record ID, not derived from title or episode number.
    pub id: String,
    pub number: u32,
    pub title: String,
    /// Provider-listed minutes; may be rounded and is NOT a measured playback duration.
    pub runtime_minutes: Option<f64>,
    pub official_watch_url: String,
}
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct OfficialAiSeries {
    /// SHA-256 of provider canonical creator URL + exact series name + listed language.
    /// Stable when episodes are added; independent of the order returned by the provider.
    pub id: String,
    pub title: String,
    pub creator: String,
    pub creator_url: String,
    /// ISO label supplied by provider; "und" when absent, never inferred from title.
    pub language: String,
    pub genres: Vec<String>,
    pub episodes: Vec<OfficialAiEpisode>,
    /// Provider's consistent series.of value, not a verified promise of final episode count.
    pub declared_episode_count: Option<u32>,
    /// Only gaps BETWEEN actual unique listed episode numbers; no fabricated tail episodes.
    pub missing_episode_numbers: Vec<u32>,
    /// Multiple distinct episodes share a provider number (e.g. seasons reset). Preserve
    /// every actual ID and let the official website control story order; never invent seasons.
    pub numbering_ambiguous: bool,
    /// A real listed episode watch page, NOT a raw stream or guaranteed first story installment.
    pub official_watch_url: String,
}
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct OfficialAiCatalog {
    pub source_id: String,
    pub series: Vec<OfficialAiSeries>,
    pub reported_episode_records: usize,
    pub rejected_episode_records: usize,
    pub excluded_series_count: usize,
    /// A partial/inconsistent pagination is never published as a complete snapshot.
    pub truncated: bool,
}
type GroupKey = (String, String, String); // canonical creator URL, exact series name, listed language

#[derive(Clone, Debug, PartialEq)]
struct Row {
    key: GroupKey,
    creator: String,
    genres: Vec<String>,
    episode: OfficialAiEpisode,
    declared: Option<u32>,
}
fn unsafe_directional_format(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}
fn bounded_text(value: Option<&Value>, max: usize) -> Option<String> {
    let raw = value?.as_str()?.trim();
    if raw.is_empty() || raw.chars().take(max + 1).count() > max ||
        raw.chars().any(|c| c.is_control() || unsafe_directional_format(c) || matches!(c, '<' | '>')) {
        return None;
    }
    Some(raw.to_owned())
}
fn stable_slug(s: &str) -> bool {
    !s.is_empty() && s.len() <= 180 &&
        s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
/// Accept only a canonical HTTPS watch/profile hyperlink under the documented provider.
/// We do not follow it server-side; the person's browser opens it on explicit click.
fn canonical_provider_link(raw: &str, kind: &str, expected_slug: Option<&str>) -> Option<String> {
    if raw.len() > 512 || raw.chars().any(char::is_control) || !raw.starts_with("https://hollywood.ai/") {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    if url.scheme() != "https" || url.host_str() != Some("hollywood.ai") ||
        url.port().is_some() || !url.username().is_empty() || url.password().is_some() ||
        url.query().is_some() || url.fragment().is_some() {
        return None;
    }
    let mut segments = url.path_segments()?;
    let path_kind = segments.next()?;
    let slug = segments.next()?;
    if path_kind != kind || !stable_slug(slug) || expected_slug.is_some_and(|id| id != slug) ||
        segments.next().is_some() {
        return None;
    }
    let canonical = format!("https://hollywood.ai/{kind}/{slug}");
    // Refuse encoded/path-normalized variants rather than allowing parser ambiguity.
    (raw == canonical).then_some(canonical)
}
fn listed_language(v: Option<&Value>) -> Option<String> {
    if v.is_none_or(Value::is_null) { return Some("und".into()); }
    let s = v?.as_str()?.trim();
    if s.is_empty() { return Some("und".into()); }
    if s.len() > 24 || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return None;
    }
    Some(s.to_ascii_lowercase())
}
fn group_key(v: &Value) -> Option<GroupKey> {
    if v.get("format")?.as_str()? != "series" { return None; }
    let url = canonical_provider_link(v.get("creatorUrl")?.as_str()?, "creators", None)?;
    let name = bounded_text(v.get("series")?.get("name"), 200)?;
    let language = listed_language(v.get("language"))?;
    Some((url, name, language))
}
fn parsed_row(v: &Value, key: GroupKey) -> Option<Row> {
    let id = v.get("id")?.as_str()?.to_owned();
    if !stable_slug(&id) { return None; }
    let watch = canonical_provider_link(v.get("url")?.as_str()?, "watch", Some(&id))?;
    let title = bounded_text(v.get("title"), 256)?;
    let creator = bounded_text(v.get("creator"), 200)?;
    let runtime = v.get("runtimeMinutes")?.as_f64()?;
    if !runtime.is_finite() || runtime <= 0.0 || runtime > 600.0 { return None; }
    let series = v.get("series")?;
    let number = u32::try_from(series.get("episode")?.as_u64()?).ok()?;
    if number > MAX_EP_NUMBER { return None; }
    let declared = series.get("of").and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0 && *n <= MAX_EP_NUMBER);
    let mut genres = BTreeSet::new();
    if let Some(raw) = v.get("genres").and_then(Value::as_array) {
        for g in raw.iter().take(16) {
            if let Some(s) = bounded_text(Some(g), 64) {
                // No claim of age rating; however never add a clearly adult-marked record.
                if matches!(s.to_ascii_lowercase().as_str(),"adult"|"pornography"|"erotica"|"explicit sex") {
                    return None;
                }
                genres.insert(s);
            }
        }
    }
    Some(Row { key, creator, genres: genres.into_iter().collect(),
        episode: OfficialAiEpisode { id, number, title, runtime_minutes: Some(runtime), official_watch_url: watch },
        declared })
}
fn series_id(key: &GroupKey) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"biro:hollywood.ai:series:v1\0");
    for part in [&key.0, &key.1, &key.2] {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    hex::encode(hasher.finalize())
}

/// Interpret a full, bounded provider snapshot. A short video, vertical video or
/// isolated record is NOT a short drama. Classify by actual series metadata and all
/// currently listed durations; groups containing malformed related records are tainted.
pub fn classify_hollywood_rows(rows: Vec<Value>, reported_episode_records: usize) -> Result<OfficialAiCatalog, String> {
    if rows.len() > MAX_RECORDS || reported_episode_records > MAX_RECORDS || rows.len() != reported_episode_records {
        return Err("official AI catalog snapshot incomplete or above bound".into());
    }
    let mut by_id: BTreeMap<String, Row> = BTreeMap::new();
    let mut tainted: BTreeSet<GroupKey> = BTreeSet::new();
    let mut rejected = 0usize;
    for raw in rows {
        let Some(key) = group_key(&raw) else { rejected += 1; continue; };
        let Some(row) = parsed_row(&raw, key.clone()) else { tainted.insert(key); rejected += 1; continue; };
        if let Some(old) = by_id.get(&row.episode.id) {
            if old != &row {
                tainted.insert(old.key.clone());
                tainted.insert(row.key.clone());
                rejected += 1;
            }
            // Repeated identical record is idempotent; conflicting record taints both groups.
            continue;
        }
        by_id.insert(row.episode.id.clone(), row);
    }
    let mut groups: BTreeMap<GroupKey, Vec<Row>> = BTreeMap::new();
    for row in by_id.into_values() {
        groups.entry(row.key.clone()).or_default().push(row);
    }
    let mut all = Vec::new();
    let mut excluded = 0usize;
    for (key, mut group) in groups {
        // Query the WHOLE series endpoint, then check every listed episode duration.
        // Filtering each episode by maxMinutes first may turn an unrelated long series into
        // a fake short drama. Unknown or malformed related data is not enough evidence.
        if tainted.contains(&key) || group.len() < 2 ||
            group.iter().any(|r| r.episode.runtime_minutes.is_none_or(|minutes| minutes > SHORT_SERIES_MAX_MINUTES)) ||
            group.iter().any(|r| r.creator != group[0].creator) {
            excluded += 1;
            continue;
        }
        group.sort_by(|a,b| a.episode.number.cmp(&b.episode.number).then_with(|| a.episode.id.cmp(&b.episode.id)));
        let creator = group[0].creator.clone();
        let genres = group.iter().flat_map(|r| r.genres.iter().cloned()).collect::<BTreeSet<_>>().into_iter().take(16).collect();
        let first_declared = group[0].declared;
        let declared_episode_count = if group.iter().all(|r| r.declared == first_declared) { first_declared } else { None };
        let nums = group.iter().map(|r| r.episode.number).collect::<BTreeSet<_>>();
        let numbering_ambiguous = nums.len() != group.len();
        let missing_episode_numbers = if numbering_ambiguous {
            Vec::new()
        } else {
            let lo = *nums.first().unwrap();
            let hi = *nums.last().unwrap();
            (lo..=hi).filter(|n| !nums.contains(n)).collect()
        };
        let episodes = group.into_iter().map(|r| r.episode).collect::<Vec<_>>();
        let official_watch_url = episodes[0].official_watch_url.clone();
        all.push(OfficialAiSeries { id: series_id(&key), title: key.1, creator, creator_url: key.0, language: key.2,
            genres, episodes, declared_episode_count, missing_episode_numbers, numbering_ambiguous, official_watch_url });
    }
    all.sort_by(|a,b| a.title.cmp(&b.title).then_with(|| a.id.cmp(&b.id)));
    Ok(OfficialAiCatalog { source_id: HOLLYWOOD_SOURCE_ID.into(), series: all,
        reported_episode_records, rejected_episode_records: rejected, excluded_series_count: excluded, truncated: false })
}

#[derive(Debug)]
struct Page { total: usize, rows: Vec<Value>, next: Option<String> }
fn parse_page(body: &[u8]) -> Result<Page, String> {
    if body.len() > MAX_BODY_BYTES { return Err("official AI catalog page too large".into()); }
    let v: Value = serde_json::from_slice(body).map_err(|_| "official AI catalog invalid JSON".to_string())?;
    if v.get("site").and_then(Value::as_str) != Some("Hollywood.AI") {
        return Err("official AI catalog wrong source schema".into());
    }
    let total = v.get("total").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n <= MAX_RECORDS).ok_or_else(|| "official AI catalog total missing or above bound".to_string())?;
    let rows = v.get("results").and_then(Value::as_array).filter(|a| a.len() <= PAGE_SIZE)
        .ok_or_else(|| "official AI catalog result page missing or too large".to_string())?.clone();
    if rows.len() > total { return Err("official AI catalog inconsistent count".into()); }
    let next = match v.get("next") {
        Some(Value::Null) => None,
        Some(Value::String(s)) if !s.is_empty() && s.len() <= 2048 && !s.chars().any(char::is_control) => Some(s.clone()),
        _ => return Err("official AI catalog invalid cursor".into()),
    };
    Ok(Page { total, rows, next })
}
#[derive(Default)]
struct PageAccumulator { total: Option<usize>, rows: Vec<Value>, seen_cursors: BTreeSet<String>, pages: usize, finished: bool }
impl PageAccumulator {
    fn push(&mut self, page: Page) -> Result<Option<String>, String> {
        if self.finished || self.pages >= MAX_PAGES { return Err("official AI catalog too many pages".into()); }
        self.pages += 1;
        if self.total.is_some_and(|n| n != page.total) {
            return Err("official AI catalog changed during paging".into());
        }
        self.total = Some(page.total);
        if self.rows.len().saturating_add(page.rows.len()) > page.total {
            return Err("official AI catalog repeated/inconsistent page count".into());
        }
        if page.next.is_some() && page.rows.is_empty() {
            return Err("official AI catalog made no paging progress".into());
        }
        self.rows.extend(page.rows);
        if let Some(cursor) = page.next {
            if self.rows.len() >= page.total || self.pages >= MAX_PAGES || !self.seen_cursors.insert(cursor.clone()) {
                return Err("official AI catalog repeated/inconsistent cursor".into());
            }
            Ok(Some(cursor))
        } else {
            if Some(self.rows.len()) != self.total { return Err("official AI catalog incomplete page snapshot".into()); }
            self.finished = true;
            Ok(None)
        }
    }
    fn finish(self) -> Result<OfficialAiCatalog, String> {
        if !self.finished { return Err("official AI catalog snapshot unfinished".into()); }
        classify_hollywood_rows(self.rows, self.total.unwrap_or(0))
    }
}
async fn fetch_page(client: &Client, cursor: Option<&str>) -> Result<Page, String> {
    // Fixed public endpoint, fixed non-personal filters, opaque cursor as URL parameter.
    // No user search text, cookies, auth token, custom provider host or media URLs.
    let mut url = Url::parse(HOLLYWOOD_API_URL).map_err(|_| "official AI catalog configuration invalid".to_string())?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("format", "series").append_pair("limit", "50").append_pair("sort", "new");
        if let Some(cursor) = cursor { pairs.append_pair("cursor", cursor); }
    }
    let response = client.get(url).header(reqwest::header::ACCEPT,"application/json").send().await
        .map_err(|_| "official AI catalog network unavailable".to_string())?;
    if response.status() == StatusCode::TOO_MANY_REQUESTS { return Err("official AI catalog rate limited".into()); }
    if response.status() != StatusCode::OK { return Err(format!("official AI catalog HTTP {}", response.status().as_u16())); }
    if response.url().scheme() != "https" || response.url().host_str() != Some("hollywood.ai") ||
        response.url().path() != "/api/agent/search" { return Err("official AI catalog unexpected endpoint".into()); }
    if !response.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok())
        .is_some_and(|s| s.split(';').next().is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json"))) {
        return Err("official AI catalog wrong content type".into());
    }
    if response.content_length().is_some_and(|n| n > MAX_BODY_BYTES as u64) {
        return Err("official AI catalog page too large".into());
    }
    let mut body = Vec::new();
    let mut chunks = response.bytes_stream();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|_| "official AI catalog response interrupted".to_string())?;
        if body.len().saturating_add(chunk.len()) > MAX_BODY_BYTES { return Err("official AI catalog page too large".into()); }
        body.extend_from_slice(&chunk);
    }
    parse_page(&body)
}
/// Network access is explicit and source-managed; caller caches the result and never
/// invokes this for every keystroke. A fresh TLS-valid, no-redirect client cannot inherit
/// credentials or historical permissive source-client settings. No video or image fetched.
pub async fn fetch_hollywood_ai() -> Result<OfficialAiCatalog, String> {
    let client = Client::builder().https_only(true).redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(4)).timeout(Duration::from_secs(12))
        .user_agent("Biro-Catalog/1.0 (public metadata only)").build()
        .map_err(|_| "official AI catalog client unavailable".to_string())?;
    let operation = async {
        let mut acc = PageAccumulator::default();
        let mut cursor: Option<String> = None;
        loop {
            cursor = acc.push(fetch_page(&client, cursor.as_deref()).await?)?;
            if cursor.is_none() { return acc.finish(); }
            // Provider has no fixed quota but explicitly asks for reasonable request rates.
            tokio::time::sleep(Duration::from_millis(350)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(45), operation).await
        .map_err(|_| "official AI catalog refresh timed out".to_string())?
}


/// Small curated Chinese catalogue from the public CCTV AI Art listing, NOT an API.
/// Evidence: https://www.cctv.com/2024/03/22/ARTImxwnEZa0LYYPusv8E57A240322.shtml
/// Official collection lists all six named episodes and their canonical public watch pages.
/// Runtime/release-specific technical properties are deliberately unknown. No network is
/// initiated by this static function; the UI opens the official page on explicit user action.
pub const CCTV_SOURCE_ID: &str = "official_catalog:cctv_ai";
pub const CCTV_CATALOG_URL: &str = "https://5gai.cctv.com/aiart/h5/index.shtml";
const CCTV_MYTHOLOGY_EVIDENCE: &str = "https://www.cctv.com/2024/03/22/ARTImxwnEZa0LYYPusv8E57A240322.shtml";
pub async fn fetch_cctv_ai() -> Result<OfficialAiCatalog, String> {
    // Titles and IDs are literal public episode facts, not invented records or video links.
    const EPISODES: [(&str,&str);6] = [
        ("补天","VIDEMFg2fMYhgfIbT5AXqKKM240430"),
        ("逐日","VIDE25Pe5uwSgWYEzRCNmAqM240430"),
        ("填海","VIDEhT2Qk1ovU2SUPNVLQTzB240430"),
        ("奔月","VIDEnB0hJgdoEZHH3jphlHfX240430"),
        ("尝百草","VIDElr1V1YXXKPRWxQqf4RI2240430"),
        ("治水","VIDEEWkc5zIFUHFSdd01SWWu240430"),
    ];
    let episodes = EPISODES.iter().enumerate().map(|(i,(title,id))| OfficialAiEpisode {
        id: (*id).into(), number: (i + 1) as u32, title: (*title).into(), runtime_minutes: None,
        official_watch_url: format!("https://5gai.cctv.com/2024/04/30/{id}.shtml"),
    }).collect::<Vec<_>>();
    let series = OfficialAiSeries {
        id: hex::encode(Sha256::digest("biro:cctv-ai-curated:中国神话:2024".as_bytes())),
        title: "中国神话".into(),
        creator: "央视频、中央广播电视总台人工智能工作室、清华大学新闻与传播学院元宇宙文化实验室".into(),
        creator_url: CCTV_MYTHOLOGY_EVIDENCE.into(), language: "zh".into(), genres: vec!["神话".into()],
        official_watch_url: episodes[0].official_watch_url.clone(), episodes,
        declared_episode_count: Some(6), missing_episode_numbers: Vec::new(), numbering_ambiguous: false,
    };
    Ok(OfficialAiCatalog { source_id: CCTV_SOURCE_ID.into(), series: vec![series],
        reported_episode_records: 6, rejected_episode_records: 0, excluded_series_count: 0, truncated: false })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[tokio::test]
    async fn cctv_curated_linkout_is_explicit_and_has_no_fake_media_or_runtime() {
        let c = fetch_cctv_ai().await.unwrap();
        assert_eq!(c.source_id, CCTV_SOURCE_ID);
        assert_eq!(c.series.len(), 1);
        let s = &c.series[0];
        assert_eq!(s.language, "zh");
        assert_eq!(s.title, "中国神话");
        assert_eq!(s.episodes.len(), 6);
        assert_eq!(s.declared_episode_count, Some(6));
        assert!(s.episodes.iter().all(|e| e.runtime_minutes.is_none()
            && e.official_watch_url.starts_with("https://5gai.cctv.com/2024/04/30/VIDE")
            && e.official_watch_url.ends_with(".shtml")));
        assert_eq!(s.episodes.iter().map(|e|e.number).collect::<Vec<_>>(), vec![1,2,3,4,5,6]);
        assert_eq!(s.episodes.iter().map(|e|e.id.as_str()).collect::<BTreeSet<_>>().len(),6);
        assert_eq!(s.episodes[0].title,"补天");
        let wire=serde_json::to_string(&c).unwrap();
        assert!(!wire.contains(".m3u8") && !wire.contains(".mp4") && !wire.contains("thumbnail"));
    }

    fn row(id: &str, creator: &str, name: &str, number: u32, duration: f64) -> Value {
        json!({"id":id,"title":format!("Fixture {id}"),"creator":creator,
            "creatorUrl":format!("https://hollywood.ai/creators/{creator}"),"url":format!("https://hollywood.ai/watch/{id}"),
            "format":"series","language":"en","runtimeMinutes":duration,"genres":["Drama","Animation"],
            "series":{"name":name,"episode":number,"of":4},"thumbnail":"https://not-licensed.invalid/image.png",
            "synopsis":"Do not retain this text","streams":[{"url":"https://never-fetch.invalid/media.m3u8"}]})
    }
    fn catalog(rows:Vec<Value>) -> OfficialAiCatalog {
        let n=rows.len(); classify_hollywood_rows(rows,n).unwrap()
    }
    #[test]
    fn only_real_series_all_listed_durations_and_safe_linkout() {
        let mut vertical=row("vertical","studio-a","Not a series",1,2.0);
        vertical["format"]="vertical".into();
        let rows=vec![row("one","studio-a","Fixture Series",1,2.0),row("three","studio-a","Fixture Series",3,5.0),
            row("long-1","studio-a","Long",1,2.0),row("long-2","studio-a","Long",2,30.0),
            row("solo","studio-a","Solo",1,4.0),vertical];
        let cat=catalog(rows);
        assert_eq!(cat.reported_episode_records,6);
        assert_eq!(cat.series.len(),1);
        let series=&cat.series[0];
        assert_eq!(series.episodes.len(),2);
        assert_eq!(series.missing_episode_numbers,vec![2]); // don't fabricate episode 4 from source "of"
        assert_eq!(series.declared_episode_count,Some(4));
        assert_eq!(series.id.len(),64);
        assert!(series.id.bytes().all(|c| c.is_ascii_hexdigit()));
        let wire=serde_json::to_string(&cat).unwrap();
        assert!(!wire.contains("never-fetch") && !wire.contains("not-licensed") && !wire.contains("Do not retain"));
        assert_eq!(series.official_watch_url,"https://hollywood.ai/watch/one");
    }
    #[test]
    fn stable_group_identity_and_ambiguous_numbers_preserve_distinct_ids() {
        let a=row("s1-e1","studio-a","Same Name",1,2.0);
        let b=row("s2-e1","studio-a","Same Name",1,2.0);
        let first=catalog(vec![a.clone(),b.clone()]);
        let cat=catalog(vec![row("other-2","studio-b","Same Name",2,1.0),a.clone(),a,b,
            row("s2-e2","studio-a","Same Name",2,2.0),row("other-1","studio-b","Same Name",1,1.0)]);
        assert_eq!(cat.series.len(),2);
        let s=cat.series.iter().find(|s|s.creator=="studio-a").unwrap();
        assert_eq!(s.id,first.series[0].id);
        assert_eq!(s.episodes.len(),3);
        assert!(s.numbering_ambiguous);
        assert!(s.missing_episode_numbers.is_empty());
        assert_ne!(cat.series[0].id,cat.series[1].id);
    }
    #[test]
    fn conflicting_ids_and_malformed_related_records_do_not_create_groups() {
        let a=row("alias","studio-a","A",1,2.0);
        let conflict=row("alias","studio-b","B",1,2.0);
        let mut taint=row("bad-runtime","studio-c","C",3,2.0);
        taint["runtimeMinutes"]=json!("NaN");
        let c=catalog(vec![a,conflict,row("a2","studio-a","A",2,2.0),row("b2","studio-b","B",2,2.0),
            row("c1","studio-c","C",1,2.0),row("c2","studio-c","C",2,2.0),taint]);
        assert!(c.series.is_empty());
        assert_eq!(c.rejected_episode_records,2);
    }
    #[test]
    fn provider_url_and_metadata_validation_blocks_spoofing_and_huge_types() {
        for bad in ["http://hollywood.ai/watch/x","https://hollywood.ai.evil.test/watch/x","https://hollywood.ai@evil.test/watch/x",
            "https://hollywood.ai/watch/x?forward=https://evil.test","https://hollywood.ai/watch/../watch/x",
            "https://hollywood.ai/watch/%78","https://hollywood.ai/watch/x#fragment","javascript:alert(1)"] {
            assert!(canonical_provider_link(bad,"watch",Some("x")).is_none(),"{bad}");
        }
        assert!(canonical_provider_link("https://hollywood.ai/watch/x","watch",Some("other")).is_none());
        assert!(canonical_provider_link("https://hollywood.ai/watch/x","watch",Some("x")).is_some());
        let mut huge=row("huge","studio-a","Malformed",3,2.0);
        huge["title"]=json!("字".repeat(257));
        let mut malicious=row("bad","studio-a","Malformed",4,2.0);
        malicious["title"]=json!("<img src=x onerror=alert(1)>");
        let c=catalog(vec![row("ok1","studio-a","Malformed",1,2.0),row("ok2","studio-a","Malformed",2,2.0),huge,malicious,
            json!({"id":["not-a-string"],"series":42}),row("good1","studio-b","正常合集",1,2.0),row("good2","studio-b","正常合集",2,2.0)]);
        assert_eq!(c.series.len(),1); assert_eq!(c.series[0].title,"正常合集");
        assert_eq!(c.rejected_episode_records,3);
    }
    fn page(total: usize, rows: Vec<Value>, next: Option<&str>) -> Page {
        parse_page(&serde_json::to_vec(&json!({"site":"Hollywood.AI","total":total,"results":rows,"next":next})).unwrap()).unwrap()
    }
    #[test]
    fn official_text_rejects_direction_override_without_rejecting_legitimate_languages() {
        assert!(bounded_text(Some(&json!("凡\u{202e}人")),256).is_none());
        assert_eq!(bounded_text(Some(&json!("مرحبا بالعالم 👩‍💻")),256).as_deref(),Some("مرحبا بالعالم 👩‍💻"));
        let mut row1=row("valid-rtl1","studio-a","مرحبا",1,2.0);
        let mut row2=row("valid-rtl2","studio-a","مرحبا",2,2.0);
        row1["language"]=json!("ar");row2["language"]=json!("ar");
        let c=catalog(vec![row1,row2]);
        assert_eq!(c.series[0].title,"مرحبا");
    }
    #[test]
    fn pagination_limits_stale_counts_and_empty_distinct() {
        assert!(parse_page(&vec![b' '; MAX_BODY_BYTES+1]).is_err());
        assert!(parse_page(br#"{"site":"lookalike","total":0,"results":[],"next":null}"#).is_err());
        assert!(parse_page(br#"{"site":"Hollywood.AI","total":999999999,"results":[],"next":null}"#).is_err());
        let x=row("x","studio-a","A",1,2.0);
        let mut p=PageAccumulator::default();
        assert_eq!(p.push(page(2,vec![x.clone()],Some("cursor1"))).unwrap(),Some("cursor1".into()));
        assert!(p.push(page(2,vec![x.clone()],Some("cursor1"))).is_err());
        let mut incomplete=PageAccumulator::default();
        assert!(incomplete.push(page(2,vec![x.clone()],None)).is_err());
        let mut changing=PageAccumulator::default();
        changing.push(page(3,vec![x.clone()],Some("c"))).unwrap();
        assert!(changing.push(page(4,vec![x.clone()],None)).is_err());
        let mut empty=PageAccumulator::default();
        assert_eq!(empty.push(page(0,vec![],None)).unwrap(),None);
        assert!(empty.finish().unwrap().series.is_empty());
        let mut good=PageAccumulator::default();
        good.push(page(2,vec![x],Some("c"))).unwrap();
        good.push(page(2,vec![row("y","studio-a","A",2,2.0)],None)).unwrap();
        assert_eq!(good.finish().unwrap().series.len(),1);
    }
}
