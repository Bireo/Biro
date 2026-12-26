//! Online danmaku fetching (Dandanplay + Bilibili fallback), Bilibili XML parsing,
//! and 30-minute in-memory TTL cache.

use crate::catalog::{build_cinema_danmaku, DanmakuSeed};
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};

const CACHE_TTL_REAL: Duration = Duration::from_secs(30 * 60);
const CACHE_TTL_FALLBACK: Duration = Duration::from_secs(2 * 60);
const CACHE_MAX_ENTRIES: usize = 80;
const MAX_DANMAKU_COMMENTS: usize = 1500;
const HTTP_TIMEOUT: Duration = Duration::from_millis(3500);
const CHROME_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone, Serialize)]
pub struct DanmakuFetchResult {
    pub source: String, // e.g. "dandanplay" | "bilibili" | "local_xml" | "cinema_fallback"
    pub episode_id: Option<String>,
    pub is_real: bool,
    pub comments: Vec<DanmakuSeed>,
}

static DANMAKU_CACHE: OnceLock<RwLock<HashMap<String, (Instant, DanmakuFetchResult)>>> =
    OnceLock::new();

fn cache_store() -> &'static RwLock<HashMap<String, (Instant, DanmakuFetchResult)>> {
    DANMAKU_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn bilibili_d_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?s)<d\s+[^>]*p\s*=\s*["']([^"']+)["'][^>]*>(.*?)</d>"#)
            .expect("valid bilibili xml regex")
    })
}

/// Map Bilibili / Dandanplay numeric danmaku mode to canonical position label.
pub fn map_danmaku_mode(mode: u32) -> &'static str {
    match mode {
        4 => "bottom",
        5 => "top",
        _ => "scroll",
    }
}

/// Convert decimal RGB integer (e.g. `16777215`) to `#RRGGBB` hex string.
pub fn decimal_color_to_hex(dec: u32) -> String {
    let rgb = dec & 0x00FF_FFFF;
    format!("#{rgb:06X}")
}

/// Single-pass basic XML entity decoder (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&#39;`, `&apos;`, numeric).
pub fn decode_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi_rel) = input[i..].find(';') {
                let end = i + semi_rel;
                if semi_rel <= 10 {
                    let entity = &input[i + 1..end];
                    let decoded = match entity {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "quot" => Some('"'),
                        "apos" | "#39" | "#x27" | "#X27" => Some('\''),
                        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                            u32::from_str_radix(&entity[2..], 16)
                                .ok()
                                .and_then(char::from_u32)
                        }
                        _ if entity.starts_with('#') => {
                            entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                        }
                        _ => None,
                    };
                    if let Some(ch) = decoded {
                        out.push(ch);
                        i = end + 1;
                        continue;
                    }
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn clean_comment_text(raw: &str) -> String {
    let mut s = String::with_capacity(raw.len());
    let mut prev_ws = false;
    for ch in raw.trim().chars() {
        if ch == '\r' || ch == '\n' || ch == '\t' {
            if !prev_ws {
                s.push(' ');
                prev_ws = true;
            }
        } else if !ch.is_control() {
            s.push(ch);
            prev_ws = ch.is_whitespace();
        }
    }
    s.trim().to_string()
}

/// Sort by `time_sec`, deduplicate noisy repeats within a 2-second window,
/// and evenly cap at 1500 entries for smooth 60fps canvas rendering.
fn finalize_comments(mut comments: Vec<DanmakuSeed>) -> Vec<DanmakuSeed> {
    comments.retain(|c| c.time_sec.is_finite() && !c.text.is_empty());
    for c in &mut comments {
        if c.time_sec < 0.0 {
            c.time_sec = 0.0;
        }
    }
    comments.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));

    let mut seen: HashSet<(i64, String)> = HashSet::with_capacity(comments.len().min(2048));
    let mut deduped = Vec::with_capacity(comments.len().min(MAX_DANMAKU_COMMENTS));
    for c in comments {
        let bucket = (c.time_sec / 2.0).floor() as i64;
        let key = (bucket, c.text.to_lowercase());
        if seen.insert(key) {
            deduped.push(c);
        }
    }

    if deduped.len() <= MAX_DANMAKU_COMMENTS {
        return deduped;
    }

    let step = deduped.len() as f64 / MAX_DANMAKU_COMMENTS as f64;
    let mut sampled = Vec::with_capacity(MAX_DANMAKU_COMMENTS);
    for idx in 0..MAX_DANMAKU_COMMENTS {
        let pick = ((idx as f64) * step).floor() as usize;
        if let Some(item) = deduped.get(pick) {
            sampled.push(item.clone());
        }
    }
    sampled
}

/// Parse Bilibili/Dandanplay `<d p="time,mode,size,color,...">text</d>` XML into sorted,
/// deduplicated `DanmakuSeed` items (capped at 1500 entries).
pub fn parse_bilibili_xml(xml: &str) -> Vec<DanmakuSeed> {
    let mut out = Vec::new();
    for cap in bilibili_d_regex().captures_iter(xml) {
        let p_attr = cap.get(1).map(|m| m.as_str()).unwrap_or_default();
        let raw_text = cap.get(2).map(|m| m.as_str()).unwrap_or_default();
        let mut parts = p_attr.split(',');

        let Some(time_sec) = parts.next().and_then(|s| s.trim().parse::<f64>().ok()) else {
            continue;
        };
        if !time_sec.is_finite() {
            continue;
        }
        let mode = parts
            .next()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(1);
        // Skip scripted/code danmaku (mode 8) which contains raw JS rather than text
        if mode == 8 {
            continue;
        }
        let _mode_label = map_danmaku_mode(mode);
        let _size = parts.next();
        let color = parts
            .next()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .map(decimal_color_to_hex)
            .unwrap_or_else(|| "#FFFFFF".to_string());

        let text = clean_comment_text(&decode_xml_entities(raw_text));
        if text.is_empty() {
            continue;
        }
        out.push(DanmakuSeed {
            time_sec: time_sec.max(0.0),
            text,
            color,
        });
    }
    finalize_comments(out)
}

/// Parse Dandanplay `/api/v2/comment/{episodeId}` JSON payload.
/// Each item has `p: "time,mode,color,uid"` and `m: "text"`.
pub fn parse_dandanplay_comments_json(payload: &Value) -> Vec<DanmakuSeed> {
    let Some(arr) = payload.get("comments").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len().min(MAX_DANMAKU_COMMENTS));
    for item in arr {
        let Some(p_str) = item.get("p").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(m_str) = item.get("m").and_then(|v| v.as_str()) else {
            continue;
        };
        let mut parts = p_str.split(',');
        let Some(time_sec) = parts.next().and_then(|s| s.trim().parse::<f64>().ok()) else {
            continue;
        };
        if !time_sec.is_finite() {
            continue;
        }
        let mode = parts
            .next()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(1);
        if mode == 8 {
            continue;
        }
        let _mode_label = map_danmaku_mode(mode);
        let color = parts
            .next()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .map(decimal_color_to_hex)
            .unwrap_or_else(|| "#FFFFFF".to_string());

        let text = clean_comment_text(m_str);
        if text.is_empty() {
            continue;
        }
        out.push(DanmakuSeed {
            time_sec: time_sec.max(0.0),
            text,
            color,
        });
    }
    finalize_comments(out)
}

fn pick_dandanplay_episode_id(payload: &Value, episode: Option<u32>) -> Option<i64> {
    let animes = payload.get("animes").and_then(|v| v.as_array())?;
    let target_ep = episode.unwrap_or(1);
    for anime in animes {
        let Some(eps) = anime.get("episodes").and_then(|v| v.as_array()) else {
            continue;
        };
        if eps.is_empty() {
            continue;
        }
        if episode.is_some() {
            let needle_cn = format!("第{target_ep}话");
            let needle_ji = format!("第{target_ep}集");
            let needle_num = target_ep.to_string();
            for ep in eps {
                let title = ep
                    .get("episodeTitle")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                if title.contains(&needle_cn)
                    || title.contains(&needle_ji)
                    || title.split_whitespace().any(|tok| tok == needle_num)
                {
                    if let Some(id) = ep.get("episodeId").and_then(|v| v.as_i64()) {
                        return Some(id);
                    }
                }
            }
            if let Some(idx) = target_ep.checked_sub(1) {
                if let Some(id) = eps
                    .get(idx as usize)
                    .and_then(|ep| ep.get("episodeId"))
                    .and_then(|v| v.as_i64())
                {
                    return Some(id);
                }
            }
        }
        if let Some(id) = eps[0].get("episodeId").and_then(|v| v.as_i64()) {
            return Some(id);
        }
    }
    None
}

async fn fetch_from_dandanplay(
    http: &reqwest::Client,
    title: &str,
    episode: Option<u32>,
) -> Option<DanmakuFetchResult> {
    let mut url = reqwest::Url::parse("https://api.dandanplay.net/api/v2/search/episodes").ok()?;
    {
        let mut qp = url.query_pairs_mut();
        qp.append_pair("anime", title);
        if let Some(ep) = episode {
            qp.append_pair("episode", &ep.to_string());
        }
    }

    let resp = http
        .get(url)
        .timeout(HTTP_TIMEOUT)
        .header("Accept", "application/json")
        .header("User-Agent", CHROME_UA)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let search_json: Value = resp.json().await.ok()?;
    let ep_id = pick_dandanplay_episode_id(&search_json, episode)?;

    let comment_url = format!(
        "https://api.dandanplay.net/api/v2/comment/{ep_id}?withRelated=true"
    );
    let c_resp = http
        .get(&comment_url)
        .timeout(HTTP_TIMEOUT)
        .header("Accept", "application/json")
        .header("User-Agent", CHROME_UA)
        .send()
        .await
        .ok()?;
    if !c_resp.status().is_success() {
        return None;
    }
    let c_json: Value = c_resp.json().await.ok()?;
    let comments = parse_dandanplay_comments_json(&c_json);
    if comments.is_empty() {
        return None;
    }
    Some(DanmakuFetchResult {
        source: "dandanplay".to_string(),
        episode_id: Some(ep_id.to_string()),
        is_real: true,
        comments,
    })
}

async fn resolve_bilibili_season_cid(
    http: &reqwest::Client,
    season_id: i64,
    episode: Option<u32>,
) -> Option<i64> {
    let url = format!("https://api.bilibili.com/pgc/view/web/season?season_id={season_id}");
    let resp = http
        .get(&url)
        .timeout(HTTP_TIMEOUT)
        .header("User-Agent", CHROME_UA)
        .header("Referer", "https://www.bilibili.com/")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json: Value = resp.json().await.ok()?;
    let episodes = json
        .pointer("/result/episodes")
        .and_then(|v| v.as_array())?;
    if episodes.is_empty() {
        return None;
    }
    if let Some(ep_num) = episode {
        let ep_str = ep_num.to_string();
        for ep in episodes {
            let title = ep.get("title").and_then(|v| v.as_str()).unwrap_or_default();
            if title == ep_str || title == format!("第{ep_num}话") || title == format!("第{ep_num}集")
            {
                if let Some(cid) = ep.get("cid").and_then(|v| v.as_i64()) {
                    return Some(cid);
                }
            }
        }
        if let Some(idx) = ep_num.checked_sub(1) {
            if let Some(cid) = episodes
                .get(idx as usize)
                .and_then(|ep| ep.get("cid"))
                .and_then(|v| v.as_i64())
            {
                return Some(cid);
            }
        }
    }
    episodes[0].get("cid").and_then(|v| v.as_i64())
}

async fn resolve_bilibili_bvid_cid(
    http: &reqwest::Client,
    bvid: &str,
    episode: Option<u32>,
) -> Option<i64> {
    let mut url = reqwest::Url::parse("https://api.bilibili.com/x/player/pagelist").ok()?;
    url.query_pairs_mut().append_pair("bvid", bvid);
    let resp = http
        .get(url)
        .timeout(HTTP_TIMEOUT)
        .header("User-Agent", CHROME_UA)
        .header("Referer", "https://www.bilibili.com/")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json: Value = resp.json().await.ok()?;
    let pages = json.get("data").and_then(|v| v.as_array())?;
    let idx = episode.and_then(|e| e.checked_sub(1)).unwrap_or(0) as usize;
    pages
        .get(idx)
        .or_else(|| pages.first())
        .and_then(|p| p.get("cid"))
        .and_then(|v| v.as_i64())
}

async fn fetch_from_bilibili(
    http: &reqwest::Client,
    title: &str,
    episode: Option<u32>,
    kind: &str,
) -> Option<DanmakuFetchResult> {
    let mut cid: Option<i64> = None;

    // 1. Try typed bangumi / film-tv search first
    let search_types: &[&str] = match kind.trim().to_ascii_lowercase().as_str() {
        "anime" | "cn_anime" | "jp_anime" => &["media_bangumi", "media_ft"],
        _ => &["media_ft", "media_bangumi"],
    };

    'typed: for st in search_types {
        let Ok(mut url) =
            reqwest::Url::parse("https://api.bilibili.com/x/web-interface/search/type")
        else {
            continue;
        };
        url.query_pairs_mut()
            .append_pair("search_type", st)
            .append_pair("keyword", title);

        let Ok(resp) = http
            .get(url)
            .timeout(HTTP_TIMEOUT)
            .header("User-Agent", CHROME_UA)
            .header("Referer", "https://www.bilibili.com/")
            .send()
            .await
        else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(json) = resp.json::<Value>().await else {
            continue;
        };
        if let Some(items) = json.pointer("/data/result").and_then(|v| v.as_array()) {
            for item in items.iter().take(3) {
                if let Some(season_id) = item.get("season_id").and_then(|v| v.as_i64()) {
                    if let Some(found) = resolve_bilibili_season_cid(http, season_id, episode).await
                    {
                        cid = Some(found);
                        break 'typed;
                    }
                }
            }
        }
    }

    // 2. Fallback to general search/all/v2 to find a matching video bvid
    if cid.is_none() {
        if let Ok(mut url) =
            reqwest::Url::parse("https://api.bilibili.com/x/web-interface/search/all/v2")
        {
            url.query_pairs_mut().append_pair("keyword", title);
            if let Ok(resp) = http
                .get(url)
                .timeout(HTTP_TIMEOUT)
                .header("User-Agent", CHROME_UA)
                .header("Referer", "https://www.bilibili.com/")
                .send()
                .await
            {
                if resp.status().is_success() {
                    if let Ok(json) = resp.json::<Value>().await {
                        if let Some(groups) =
                            json.pointer("/data/result").and_then(|v| v.as_array())
                        {
                            'outer: for group in groups {
                                let rtype = group
                                    .get("result_type")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or_default();
                                if rtype != "video" {
                                    continue;
                                }
                                if let Some(videos) =
                                    group.get("data").and_then(|v| v.as_array())
                                {
                                    for v in videos.iter().take(3) {
                                        if let Some(bvid) =
                                            v.get("bvid").and_then(|b| b.as_str())
                                        {
                                            if !bvid.is_empty() {
                                                if let Some(found) =
                                                    resolve_bilibili_bvid_cid(http, bvid, episode)
                                                        .await
                                                {
                                                    cid = Some(found);
                                                    break 'outer;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let cid = cid?;
    let xml_url = format!("https://comment.bilibili.com/{cid}.xml");
    let xml_resp = http
        .get(&xml_url)
        .timeout(HTTP_TIMEOUT)
        .header("User-Agent", CHROME_UA)
        .header("Referer", "https://www.bilibili.com/")
        .send()
        .await
        .ok()?;
    if !xml_resp.status().is_success() {
        return None;
    }
    let xml_text = xml_resp.text().await.ok()?;
    if !xml_text.contains("<d ") {
        return None;
    }
    let comments = parse_bilibili_xml(&xml_text);
    if comments.is_empty() {
        return None;
    }
    Some(DanmakuFetchResult {
        source: "bilibili".to_string(),
        episode_id: Some(cid.to_string()),
        is_real: true,
        comments,
    })
}

/// Fetch real online danmaku from Dandanplay (primary) or Bilibili (fallback), with
/// a 30-minute in-memory RAM cache (cap 80 entries) and guaranteed safe cinema fallback.
pub async fn fetch_real_danmaku(
    http: &reqwest::Client,
    title: &str,
    episode: Option<u32>,
    kind: &str,
) -> DanmakuFetchResult {
    let clean_title = title.trim();
    if clean_title.is_empty() {
        return DanmakuFetchResult {
            source: "cinema_fallback".to_string(),
            episode_id: None,
            is_real: false,
            comments: build_cinema_danmaku("影院播放"),
        };
    }

    let cache_key = format!(
        "{}|{}|{}",
        clean_title.to_lowercase(),
        episode.unwrap_or(0),
        kind.trim().to_ascii_lowercase()
    );

    if let Ok(guard) = cache_store().read() {
        if let Some((inserted_at, cached)) = guard.get(&cache_key) {
            let ttl = if cached.is_real {
                CACHE_TTL_REAL
            } else {
                CACHE_TTL_FALLBACK
            };
            if inserted_at.elapsed() < ttl {
                return cached.clone();
            }
        }
    }

    // Step A: Dandanplay public API
    let result = if let Some(dd) = fetch_from_dandanplay(http, clean_title, episode).await {
        dd
    } else if let Some(bili) = fetch_from_bilibili(http, clean_title, episode, kind).await {
        // Step B: Bilibili public search + comment XML
        bili
    } else {
        // Step C: Safe offline / rate-limited fallback
        DanmakuFetchResult {
            source: "cinema_fallback".to_string(),
            episode_id: None,
            is_real: false,
            comments: build_cinema_danmaku(clean_title),
        }
    };

    if let Ok(mut guard) = cache_store().write() {
        if guard.len() >= CACHE_MAX_ENTRIES && !guard.contains_key(&cache_key) {
            guard.retain(|_, (ts, val)| {
                let ttl = if val.is_real {
                    CACHE_TTL_REAL
                } else {
                    CACHE_TTL_FALLBACK
                };
                ts.elapsed() < ttl
            });
            if guard.len() >= CACHE_MAX_ENTRIES {
                if let Some(oldest_key) = guard
                    .iter()
                    .min_by_key(|(_, (ts, _))| *ts)
                    .map(|(k, _)| k.clone())
                {
                    guard.remove(&oldest_key);
                }
            }
        }
        guard.insert(cache_key, (Instant::now(), result.clone()));
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_bilibili_xml_entities_colors_modes_and_sorting() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?><i>
            <d p="30.5,4,25,16711680,1700000000,0,abc,1">Bottom &amp; Red &lt;3</d>
            <d p="5.25,5,25,65280,1700000001,0,def,2">Top &quot;Green&quot; &#39;ok&#39;</d>
            <d p="12.0,1,25,16777215,1700000002,0,ghi,3">Scroll &gt; All</d>
            <d p="12.4,1,25,16777215,1700000003,0,jkl,4">Scroll &gt; All</d>
            <d p="18.0,8,25,16777215,1700000004,0,mno,5">alert('script')</d>
            <d p="-2.0,1,25,255,1700000005,0,pqr,6">Clamped blue</d>
        </i>"#;

        assert_eq!(map_danmaku_mode(4), "bottom");
        assert_eq!(map_danmaku_mode(5), "top");
        assert_eq!(map_danmaku_mode(1), "scroll");
        assert_eq!(decimal_color_to_hex(16_777_215), "#FFFFFF");
        assert_eq!(decimal_color_to_hex(16_711_680), "#FF0000");

        let parsed = parse_bilibili_xml(xml);
        // Mode 8 script danmaku dropped, duplicate within 2s dropped => 4 comments
        assert_eq!(parsed.len(), 4);

        assert_eq!(parsed[0].time_sec, 0.0);
        assert_eq!(parsed[0].text, "Clamped blue");
        assert_eq!(parsed[0].color, "#0000FF");

        assert_eq!(parsed[1].time_sec, 5.25);
        assert_eq!(parsed[1].text, "Top \"Green\" 'ok'");
        assert_eq!(parsed[1].color, "#00FF00");

        assert_eq!(parsed[2].time_sec, 12.0);
        assert_eq!(parsed[2].text, "Scroll > All");
        assert_eq!(parsed[2].color, "#FFFFFF");

        assert_eq!(parsed[3].time_sec, 30.5);
        assert_eq!(parsed[3].text, "Bottom & Red <3");
        assert_eq!(parsed[3].color, "#FF0000");
    }

    #[test]
    fn parses_dandanplay_comment_json_and_picks_episode() {
        let search_payload = json!({
            "animes": [
                {
                    "animeId": 100,
                    "animeTitle": "Test Anime",
                    "episodes": [
                        { "episodeId": 1000001, "episodeTitle": "第1话 开端" },
                        { "episodeId": 1000002, "episodeTitle": "第2话 转折" }
                    ]
                }
            ]
        });
        assert_eq!(pick_dandanplay_episode_id(&search_payload, Some(2)), Some(1000002));
        assert_eq!(pick_dandanplay_episode_id(&search_payload, None), Some(1000001));

        let comments_payload = json!({
            "count": 3,
            "comments": [
                { "cid": 2, "p": "45.5,5,16766720,userA", "m": "名场面！" },
                { "cid": 1, "p": "10.0,1,16777215,userB", "m": "前排打卡\n继续" },
                { "cid": 3, "p": "10.5,4,16777215,userC", "m": "前排打卡 继续" }
            ]
        });
        let parsed = parse_dandanplay_comments_json(&comments_payload);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].time_sec, 10.0);
        assert_eq!(parsed[0].text, "前排打卡 继续");
        assert_eq!(parsed[0].color, "#FFFFFF");
        assert_eq!(parsed[1].time_sec, 45.5);
        assert_eq!(parsed[1].text, "名场面！");
        assert_eq!(parsed[1].color, "#FFD700");
    }

    #[test]
    fn caps_danmaku_count_at_1500() {
        let mut xml = String::from("<i>");
        for i in 0..2100 {
            xml.push_str(&format!(
                r#"<d p="{:.1},1,25,16777215">line {i}</d>"#,
                i as f64 * 0.5
            ));
        }
        xml.push_str("</i>");
        let parsed = parse_bilibili_xml(&xml);
        assert_eq!(parsed.len(), 1500);
        assert!(parsed.first().unwrap().time_sec < parsed.last().unwrap().time_sec);
    }
}
