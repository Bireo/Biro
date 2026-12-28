//! Multi-source MacCMS v10 (AppleCMS) VOD aggregator with:
//! - Curated top-benchmarked clean Chinese cinema sources (zero-ad & 1080P HD prioritized)
//! - Live `mylazily/ziyuanzhan` (`online.json`) health sync & custom source management
//! - Strict low-quality / camrip / trailer / NSFW filtering (`TC/TS/CAM/枪版/预告/伦理`)
//! - Cross-source smart title deduplication & multi-line episode fusion

use crate::catalog::{WebEpisode, WebMediaCard, WebPlayableStream};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VodSourceConfig {
    pub id: String,
    pub name: String,
    pub api_url: String,
    pub enabled: bool,
    pub ad_free: bool,
    pub priority: u8,
    pub last_latency_ms: Option<u32>,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchFilterStats {
    pub raw_count: usize,
    pub merged_count: usize,
    pub filtered_low_quality: usize,
    pub sources_queried: usize,
}

#[derive(Debug, Clone, Default)]
pub struct SourceHealthRecord {
    pub wins: u32,
    pub fails: u32,
    pub consecutive_fails: u32,
    pub cooldown_until: Option<Instant>,
    pub ema_latency_ms: Option<u32>,
}

impl SourceHealthRecord {
    pub fn is_in_cooldown(&self) -> bool {
        self.cooldown_until.is_some_and(|until| Instant::now() < until)
    }
}

#[derive(Debug, Clone)]
pub struct VodLineEpisodes {
    pub source_id: String,
    pub source_name: String,
    pub ad_free: bool,
    pub priority: u8,
    pub quality: String,
    pub remarks: String,
    pub latency_ms: Option<u32>,
    pub group_tag: String,
    pub episodes: Vec<(String, String)>, // (episode_label, m3u8_or_mp4_url)
}

#[derive(Debug, Clone)]
pub struct AggregatedVodItem {
    pub card: WebMediaCard,
    pub lines: Vec<VodLineEpisodes>,
    pub poster_fallbacks: Vec<String>,
}

pub fn provider_kind(source: &VodSourceConfig) -> &'static str {
    if source.id.starts_with("official_catalog:") { "official_catalog" } else { "maccms" }
}
pub fn is_maccms_source(source: &VodSourceConfig) -> bool { provider_kind(source) == "maccms" }

/// Rank poster CDN reliability/speed so slow or flaky hosts (e.g. jinyingimg) never beat fast CDNs!
pub fn poster_cdn_score(url: &str) -> i32 {
    let u = url.to_ascii_lowercase();
    if u.contains("doubanio.com") {
        100
    } else if u.contains("bgm.tv") || u.contains("lain.bgm.tv") {
        92
    } else if u.contains("ffzy") || u.contains("modu") || u.contains("jisu") || u.contains("huya") || u.contains("lzzy") || u.contains("ikun") || u.contains("guangsu") || u.contains("hongniu") || u.contains("dytt") {
        80
    } else if u.contains("jinyingimg") {
        22
    } else if u.contains("metahub.space") {
        28
    } else {
        60
    }
}

/// Built-in curated mainstream MacCMS VOD sources (empirically live-verified API + M3U8 + TS segments).
/// Strictly clean mainstream cinema/anime/variety stations — zero adult sites and zero dead/403 CDNs.
pub fn default_vod_sources() -> Vec<VodSourceConfig> {
    vec![
        VodSourceConfig {
            id: "vod:hongniu".into(),
            name: "红牛影源".into(),
            api_url: "https://www.hongniuzy2.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: true,
            priority: 1,
            last_latency_ms: Some(290),
            status: "在线 · 无广秒播".into(),
        },
        VodSourceConfig {
            id: "vod:jinying".into(),
            name: "金鹰高清".into(),
            api_url: "https://jyzyapi.com/provide/vod/".into(),
            enabled: true,
            ad_free: true,
            priority: 2,
            last_latency_ms: Some(450),
            status: "在线 · 无广秒播".into(),
        },
        VodSourceConfig {
            id: "vod:huya".into(),
            name: "虎牙高清".into(),
            api_url: "https://huyazy.net/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: true,
            priority: 3,
            last_latency_ms: Some(540),
            status: "在线 · 无广稳定".into(),
        },
        VodSourceConfig {
            id: "vod:iqiyi".into(),
            name: "爱奇艺云源".into(),
            api_url: "https://iqiyizyapi.com/api.php/provide/vod".into(),
            enabled: true,
            ad_free: false,
            priority: 4,
            last_latency_ms: Some(440),
            status: "在线 · 极速切片".into(),
        },
        VodSourceConfig {
            id: "vod:ikun".into(),
            name: "爱坤高清".into(),
            api_url: "https://ikunzyapi.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 5,
            last_latency_ms: Some(580),
            status: "在线 · 快速检索".into(),
        },
        VodSourceConfig {
            id: "vod:maotai".into(),
            name: "茅台高清".into(),
            api_url: "https://caiji.maotaizy.cc/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: true,
            priority: 6,
            last_latency_ms: Some(720),
            status: "在线 · 热门高清".into(),
        },
        VodSourceConfig {
            id: "vod:niuniu".into(),
            name: "牛牛高清".into(),
            api_url: "https://api.niuniuzy.me/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 7,
            last_latency_ms: Some(710),
            status: "在线 · 全库高速".into(),
        },
        VodSourceConfig {
            id: "vod:yaya".into(),
            name: "鸭鸭高清".into(),
            api_url: "https://cj.yayazy.net/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 8,
            last_latency_ms: Some(860),
            status: "在线 · 全库稳定".into(),
        },
        VodSourceConfig {
            id: "vod:shandian".into(),
            name: "闪电高清".into(),
            api_url: "https://sdzyapi.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 9,
            last_latency_ms: Some(760),
            status: "在线 · 全库极速".into(),
        },
        VodSourceConfig {
            id: "vod:suoni".into(),
            name: "索尼高清".into(),
            api_url: "https://suonizy.net/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 10,
            last_latency_ms: Some(840),
            status: "在线 · 15万+片库".into(),
        },
        VodSourceConfig {
            id: "vod:wujin".into(),
            name: "无尽高清".into(),
            api_url: "https://api.wujinapi.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 11,
            last_latency_ms: Some(910),
            status: "在线 · 12万+片库".into(),
        },
        VodSourceConfig {
            id: "vod:kuaiche".into(),
            name: "快车高清".into(),
            api_url: "https://caiji.kuaichezy.org/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 12,
            last_latency_ms: Some(910),
            status: "在线 · 高速多线".into(),
        },
        VodSourceConfig {
            id: "vod:modu".into(),
            name: "魔都 1080P".into(),
            api_url: "https://www.mdzyapi.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 13,
            last_latency_ms: Some(725),
            status: "在线 · 1080P 番剧".into(),
        },
        VodSourceConfig {
            id: "vod:yinghua".into(),
            name: "樱花动漫".into(),
            api_url: "https://m3u8.apiyhzy.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 14,
            last_latency_ms: Some(525),
            status: "在线 · 动漫专精".into(),
        },
        VodSourceConfig {
            id: "vod:ruyi".into(),
            name: "如意高清".into(),
            api_url: "https://cj.rycjapi.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: true,
            priority: 15,
            last_latency_ms: Some(780),
            status: "在线 · 稳定流畅".into(),
        },
        VodSourceConfig {
            id: "vod:360zy".into(),
            name: "360 高清".into(),
            api_url: "https://360zy.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 16,
            last_latency_ms: Some(690),
            status: "在线 · 热门同步".into(),
        },
        VodSourceConfig {
            id: "vod:liangzi".into(),
            name: "量子高清".into(),
            api_url: "https://cj.lziapi.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 17,
            last_latency_ms: Some(1180),
            status: "在线 · 17万+全库".into(),
        },
        VodSourceConfig {
            id: "vod:zuida".into(),
            name: "最大高清".into(),
            api_url: "https://api.zuidapi.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 18,
            last_latency_ms: Some(1250),
            status: "在线 · 12万+片库".into(),
        },
        // Official read-only creator catalog. It uses a dedicated metadata adapter and external
        // watch links only, never the MacCMS aggregating/stream adapter.
        VodSourceConfig {
            id: "official_catalog:hollywood_ai".into(),
            name: "Hollywood.AI 官方国际AI剧集".into(),
            api_url: "https://hollywood.ai/api/agent/search".into(),
            enabled: false,
            ad_free: false,
            priority: 180,
            last_latency_ms: None,
            status: "官方目录 · 原站观看".into(),
        },
        VodSourceConfig {
            id: "official_catalog:cctv_ai".into(),
            name: "央视AI创作官方作品精选".into(),
            api_url: "https://5gai.cctv.com/aiart/h5/index.shtml".into(),
            enabled: true,
            ad_free: false,
            priority: 179,
            last_latency_ms: None,
            status: "官方策展 · 原站观看".into(),
        },
    ]
}

/// Identifies legacy built-in VOD sources whose upstream CDNs are confirmed dead/403/404/socket-reset
/// so persisted `vod_sources_v2` configs auto-prune them while keeping user custom sources intact.
pub fn is_deprecated_dead_vod_source(id: &str, api_url: &str) -> bool {
    if id.starts_with("vod:custom:") {
        return false;
    }
    let low = api_url.trim().to_ascii_lowercase();
    matches!(
        id,
        "vod:jisu"
            | "vod:guangsu"
            | "vod:feifan"
            | "vod:dytt"
            | "vod:haohua"
            | "vod:baofeng"
            | "vod:tianya"
            | "vod:subo"
    ) || low.contains("jszyapi.com")
        || low.contains("guangsuapi.com")
        || low.contains("ffzy5.tv")
        || low.contains("dyttzyapi.com")
        || low.contains("hhzyapi.com")
        || low.contains("bfzyapi.com")
        || low.contains("tyyszy.com")
        || low.contains("subocaiji.com")
}

// Strict NSFW / blocked category terms
const BLOCKED_TYPE_TERMS: &[&str] = &[
    "伦理", "福利", "成人", "里番", "写真", "三级", "情色", "午夜", "美女", "热舞", "短剧",
    "爽文", "女频", "反转", "有声", "解说", "预告", "花絮", "体育", "足球", "篮球", "赛事",
    "电影解说", "影视解说",
];

// Low quality / camrip / preview remarks rejected when quality filter is enabled
const LOW_QUALITY_REMARKS: &[&str] = &[
    "TC", "TS", "CAM", "HC", "HDRIP", "枪版", "抢先", "清晰版", "尝鲜", "预告", "先导",
    "花絮", "解说", "送审", "TC中字", "TC国语", "TS中字",
];

pub fn is_blocked_category(type_name: &str, title: &str) -> bool {
    let hay = format!("{type_name} {title}");
    BLOCKED_TYPE_TERMS.iter().any(|k| hay.contains(k))
}

pub fn is_low_quality_release(remarks: &str, title: &str) -> bool {
    let up = format!("{remarks} {title}").to_uppercase();
    for kw in LOW_QUALITY_REMARKS {
        if up.contains(&kw.to_uppercase()) {
            return true;
        }
    }
    false
}

pub fn infer_kind(type_name: &str) -> Option<&'static str> {
    if is_blocked_category(type_name, "") {
        return None;
    }
    if type_name.contains("动漫") || type_name.contains("动画") || type_name.contains("番剧") {
        return Some("anime");
    }
    if type_name.contains("综艺") || type_name.contains("真人秀") || type_name.contains("脱口秀") {
        return Some("variety");
    }
    if type_name.contains("剧") || type_name.contains("连续") {
        return Some("series");
    }
    if type_name.contains("片") || type_name.contains("电影") || type_name.contains("记录") || type_name.contains("纪录") {
        return Some("movie");
    }
    Some("movie")
}

/// Canonical deduplication key: merges same movie/show across multiple VOD sites
/// (strips language/edition/quality/trailing-year variants like 普通话版/原声版/1080P/2021).
pub fn normalize_dedup_title(raw: &str) -> String {
    let mut s = raw.trim().to_lowercase();
    for noise in [
        "1080p", "4k", "2160p", "720p", "bd", "hd", "蓝光", "普通话版", "普通话", "国语版",
        "国语", "粤语版", "粤语", "原声版", "原声", "英语版", "英语", "日语版", "韩语版",
        "中文字幕", "中英双字", "中字", "双语", "未删减版", "未删减", "完整版", "导演剪辑版",
        "加长版", "高清版", "修复版", "重制版", "正片", "全集", "（国语）", "(国语)",
        "（粤语）", "(粤语)", "（普通话）", "(普通话)", "[hd]", "【hd】",
    ] {
        s = s.replace(noise, "");
    }
    let mut cleaned: String = s
        .chars()
        .filter(|c| c.is_alphanumeric() || ('\u{4E00}'..='\u{9FFF}').contains(c))
        .collect();
    // Strip trailing 4-digit release year if title itself is longer (e.g. "沙丘2021" -> "沙丘", keep "2012")
    if cleaned.len() > 4 {
        let chars: Vec<char> = cleaned.chars().collect();
        let n = chars.len();
        if n >= 5 && chars[n - 4..].iter().all(|c| c.is_ascii_digit()) {
            let tail: String = chars[n - 4..].iter().collect();
            if let Ok(y) = tail.parse::<u16>() {
                if (1980..=2029).contains(&y) {
                    cleaned = chars[..n - 4].iter().collect();
                }
            }
        }
    }
    if cleaned.is_empty() {
        raw.trim().to_lowercase()
    } else {
        cleaned
    }
}

/// Extract ALL direct playable `.m3u8` / `.mp4` groups (up to 3 distinct CDN groups) from MacCMS `vod_play_from` + `vod_play_url`.
pub fn parse_all_direct_play_groups(play_from: &str, play_url: &str) -> Vec<(String, Vec<(String, String)>)> {
    let from_groups: Vec<&str> = play_from.split("$$$").collect();
    let url_groups: Vec<&str> = play_url.split("$$$").collect();

    let mut ranked: Vec<(i32, String, Vec<(String, String)>)> = Vec::new();
    let mut seen_first_urls: HashSet<String> = HashSet::new();

    for (idx, group) in url_groups.iter().enumerate() {
        let from_raw = from_groups.get(idx).copied().unwrap_or("").trim();
        let from_name = from_raw.to_ascii_lowercase();
        let mut eps = Vec::new();
        for seg in group.split('#') {
            let seg = seg.trim();
            if seg.is_empty() {
                continue;
            }
            let (label, url) = match seg.split_once('$') {
                Some((l, u)) => (l.trim().to_string(), u.trim().to_string()),
                None => ("正片".to_string(), seg.to_string()),
            };
            let ul = url.to_ascii_lowercase();
            if (ul.starts_with("http://") || ul.starts_with("https://"))
                && (ul.contains(".m3u8") || ul.contains(".mp4"))
            {
                eps.push((if label.is_empty() { "正片".into() } else { label }, url));
            }
        }
        if eps.is_empty() {
            continue;
        }
        let first_url_key = eps[0].1.to_ascii_lowercase();
        if !seen_first_urls.insert(first_url_key) {
            continue;
        }
        let mut score = eps.len() as i32;
        if from_name.contains("m3u8") {
            score += 500;
        }
        if eps[0].1.to_ascii_lowercase().contains(".m3u8") {
            score += 300;
        }
        let tag = if ranked.is_empty() {
            String::new()
        } else if !from_raw.is_empty() && from_raw.chars().count() <= 12 {
            from_raw.to_string()
        } else {
            format!("备用{}", ranked.len())
        };
        ranked.push((score, tag, eps));
    }

    ranked.sort_by(|a, b| b.0.cmp(&a.0));
    ranked
        .into_iter()
        .take(3)
        .enumerate()
        .map(|(i, (_, tag, eps))| {
            let clean_tag = if i == 0 { String::new() } else if tag.is_empty() { format!("备{i}") } else { tag };
            (clean_tag, eps)
        })
        .collect()
}

/// Extract the best direct `.m3u8` / `.mp4` episode list from MacCMS `vod_play_from` + `vod_play_url`.
#[allow(dead_code)]
pub fn parse_direct_episodes(play_from: &str, play_url: &str) -> Vec<(String, String)> {
    parse_all_direct_play_groups(play_from, play_url)
        .into_iter()
        .next()
        .map(|(_, eps)| eps)
        .unwrap_or_default()
}

fn infer_quality_badge(remarks: &str, source_name: &str) -> String {
    let up = format!("{remarks} {source_name}").to_uppercase();
    if up.contains("4K") || up.contains("2160") {
        "4K 超清".into()
    } else if up.contains("1080") || up.contains("蓝光") || up.contains("BD") {
        "1080P 蓝光".into()
    } else if up.contains("HD") || up.contains("正片") || up.contains("完结") || up.contains("集") {
        "1080P 高清".into()
    } else {
        "高清".into()
    }
}

pub(crate) fn clean_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut inside = false;
    for ch in s.chars() {
        match ch {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_rating(v: &Value) -> Option<f32> {
    let f = v
        .get("vod_douban_score")
        .or_else(|| v.get("vod_score"))
        .and_then(|x| {
            x.as_f64()
                .or_else(|| x.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
        })?;
    if f > 0.5 && f <= 10.0 {
        Some(f as f32)
    } else {
        None
    }
}

fn parse_year(v: &Value) -> Option<String> {
    let raw = v.get("vod_year").and_then(|x| {
        x.as_str()
            .map(|s| s.to_string())
            .or_else(|| x.as_i64().map(|n| n.to_string()))
    })?;
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).take(4).collect();
    if digits.len() == 4 {
        Some(digits)
    } else {
        None
    }
}

#[derive(Debug, Clone)]
pub struct ParsedVodRaw {
    pub kind: &'static str,
    pub sub_category: String,
    pub area: Option<String>,
    pub hits: u32,
    pub title: String,
    pub sub_title: Option<String>,
    pub year: Option<String>,
    pub rating: Option<f32>,
    pub overview: String,
    pub genres: Vec<String>,
    pub poster_url: Option<String>,
    pub cast: Vec<String>,
    pub director: Vec<String>,
    pub remarks: String,
    pub line: VodLineEpisodes,
}

pub fn normalize_sub_category(type_name: &str, area: &str, kind: &str) -> String {
    let t = type_name;
    let a = area;
    if kind == "anime" {
        if t.contains("国产") || t.contains("中国") || t.contains("大陆") || a.contains("中国") || a.contains("大陆") {
            return "国漫".into();
        }
        if t.contains("欧美") || a.contains("美国") || a.contains("欧美") || a.contains("英国") {
            return "欧美动漫".into();
        }
        if t.contains("电影") || t.contains("剧场") {
            return "动漫电影".into();
        }
        if t.contains("日本") || t.contains("日韩") || a.contains("日本") {
            return "日漫".into();
        }
        return "国漫".into();
    }
    if kind == "series" {
        if t.contains("国产") || t.contains("内地") || t.contains("大陆") || a.contains("中国大陆") || a == "大陆" || a == "中国" {
            return "国产剧".into();
        }
        if t.contains("韩") || a.contains("韩国") {
            return "韩剧".into();
        }
        if t.contains("日") || a.contains("日本") {
            return "日剧".into();
        }
        if t.contains("欧美") || a.contains("美国") || a.contains("英国") || a.contains("欧美") {
            return "欧美剧".into();
        }
        if t.contains("港") || t.contains("台") || a.contains("香港") || a.contains("台湾") {
            return "港台剧".into();
        }
        if t.contains("泰") || a.contains("泰国") {
            return "泰剧".into();
        }
        return "国产剧".into();
    }
    if kind == "variety" {
        if t.contains("大陆") || t.contains("国产") || a.contains("中国大陆") || a == "大陆" || a == "中国" {
            return "大陆综艺".into();
        }
        if t.contains("港台") || a.contains("香港") || a.contains("台湾") {
            return "港台综艺".into();
        }
        if t.contains("日韩") || a.contains("韩国") || a.contains("日本") {
            return "日韩综艺".into();
        }
        if t.contains("欧美") || a.contains("美国") || a.contains("欧美") {
            return "欧美综艺".into();
        }
        return "大陆综艺".into();
    }
    // movie
    for m in ["动作片", "科幻片", "喜剧片", "爱情片", "悬疑片", "恐怖片", "战争片", "剧情片", "动画片", "纪录片", "记录片"] {
        if t.contains(m) {
            return if m == "记录片" { "纪录片".into() } else { m.into() };
        }
    }
    if a.contains("中国") || a.contains("大陆") || a.contains("香港") || a.contains("台湾") {
        return "华语电影".into();
    }
    "剧情片".into()
}

pub fn normalize_region(area: &str, type_name: &str) -> String {
    let hay = format!("{area} {type_name}");
    if hay.contains("中国大陆") || hay.contains("内地") || hay.contains("国产") || hay.contains("大陆") || area.trim() == "中国" {
        return "中国大陆".into();
    }
    if hay.contains("香港") || hay.contains("台湾") || hay.contains("港台") || hay.contains("港澳") {
        return "中国港台".into();
    }
    if hay.contains("日本") || hay.contains("日剧") || hay.contains("日漫") {
        return "日本".into();
    }
    if hay.contains("韩国") || hay.contains("韩剧") {
        return "韩国".into();
    }
    if hay.contains("美国") || hay.contains("英国") || hay.contains("欧美") || hay.contains("法国") || hay.contains("德国") || hay.contains("加拿大") {
        return "欧美".into();
    }
    "其他".into()
}

fn parse_vod_entry(v: &Value, src: &VodSourceConfig, filter_low_quality: bool) -> Result<Option<ParsedVodRaw>, bool> {
    let title = v
        .get("vod_name")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .unwrap_or("");
    if title.is_empty() {
        return Ok(None);
    }
    let type_name = v
        .get("type_name")
        .and_then(|x| x.as_str())
        .unwrap_or("");
    if is_blocked_category(type_name, title) || crate::ai_short_core::explicit_ai_drama(type_name).is_some() {
        // Explicit AI taxonomy is owned by the strict dedicated catalog. Preserve the original
        // global short-drama/adult checks and do not let AI comic drama enter generic series merging.
        return Err(true); // filtered
    }
    let Some(kind) = infer_kind(type_name) else {
        return Err(true);
    };

    let remarks = v
        .get("vod_remarks")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    if filter_low_quality && is_low_quality_release(&remarks, title) {
        return Err(true); // low quality rejected
    }

    let play_from = v.get("vod_play_from").and_then(|x| x.as_str()).unwrap_or("");
    let play_url = v.get("vod_play_url").and_then(|x| x.as_str()).unwrap_or("");
    let groups = parse_all_direct_play_groups(play_from, play_url);
    if groups.is_empty() {
        return Err(true); // unplayable (only iframe or dead)
    }
    let (group_tag, episodes) = groups.into_iter().next().unwrap();

    let poster_url = v
        .get("vod_pic")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        .map(String::from);

    let mut genres = Vec::new();
    if !type_name.is_empty() {
        genres.push(type_name.to_string());
    }
    if let Some(cls) = v.get("vod_class").and_then(|x| x.as_str()) {
        for g in cls.split(|c| c == ',' || c == '/' || c == ' ' || c == '、') {
            let g = g.trim();
            if !g.is_empty() && !genres.iter().any(|e| e == g) && genres.len() < 4 {
                genres.push(g.to_string());
            }
        }
    }

    let cast = v
        .get("vod_actor")
        .and_then(|x| x.as_str())
        .map(|s| {
            s.split(|c| c == ',' || c == '/' || c == '、')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .take(8)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();

    let director = v
        .get("vod_director")
        .and_then(|x| x.as_str())
        .map(|s| {
            s.split(|c| c == ',' || c == '/' || c == '、')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .take(4)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();

    let overview = v
        .get("vod_content")
        .or_else(|| v.get("vod_blurb"))
        .and_then(|x| x.as_str())
        .map(clean_html)
        .unwrap_or_default();

    let sub_title = v
        .get("vod_sub")
        .or_else(|| v.get("vod_en"))
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != title)
        .map(String::from);

    let area_raw = v
        .get("vod_area")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .unwrap_or("");
    let area = Some(normalize_region(area_raw, type_name));
    let sub_category = normalize_sub_category(type_name, area_raw, kind);
    let hits = v
        .get("vod_hits")
        .and_then(|x| {
            x.as_u64()
                .or_else(|| x.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
        })
        .unwrap_or(0) as u32;

    let quality = infer_quality_badge(&remarks, &src.name);

    Ok(Some(ParsedVodRaw {
        kind,
        sub_category,
        area,
        hits,
        title: title.to_string(),
        sub_title,
        year: parse_year(v),
        rating: parse_rating(v),
        overview,
        genres,
        poster_url,
        cast,
        director,
        remarks: remarks.clone(),
        line: VodLineEpisodes {
            source_id: src.id.clone(),
            source_name: src.name.clone(),
            ad_free: src.ad_free,
            priority: src.priority,
            quality,
            remarks,
            latency_ms: src.last_latency_ms,
            group_tag,
            episodes,
        },
    }))
}

fn parse_vod_entry_multi(
    v: &Value,
    src: &VodSourceConfig,
    filter_low_quality: bool,
    measured_latency: Option<u32>,
) -> Result<Vec<ParsedVodRaw>, bool> {
    let mut base = match parse_vod_entry(v, src, filter_low_quality)? {
        Some(p) => p,
        None => return Ok(Vec::new()),
    };
    if measured_latency.is_some() {
        base.line.latency_ms = measured_latency;
    }
    let play_from = v.get("vod_play_from").and_then(|x| x.as_str()).unwrap_or("");
    let play_url = v.get("vod_play_url").and_then(|x| x.as_str()).unwrap_or("");
    let groups = parse_all_direct_play_groups(play_from, play_url);
    let mut out = vec![base.clone()];
    for (idx, (tag, eps)) in groups.into_iter().enumerate().skip(1) {
        let mut alt = base.clone();
        alt.line.source_id = format!("{}:g{}", src.id, idx + 1);
        alt.line.group_tag = tag;
        alt.line.episodes = eps;
        alt.line.priority = src.priority.saturating_add(4);
        out.push(alt);
    }
    Ok(out)
}

pub async fn fetch_vod_query(
    http:&Client, src:&VodSourceConfig, params:&str, filter_low_quality:bool,
) -> (Vec<ParsedVodRaw>, usize, Option<u32>) {
    let (items, filtered, latency, _) = fetch_vod_query_page(http,src,params,filter_low_quality).await;
    (items,filtered,latency)
}

pub async fn fetch_vod_query_page(
    http: &Client,
    src: &VodSourceConfig,
    params: &str,
    filter_low_quality: bool,
) -> (Vec<ParsedVodRaw>, usize, Option<u32>, Option<bool>) {
    if !is_maccms_source(src) {
        return (Vec::new(), 0, None, None);
    }
    let sep = if src.api_url.contains('?') { "&" } else { "?" };
    let url = format!("{}{sep}{params}", src.api_url);
    let t0 = Instant::now();
    let resp = match http
        .get(&url)
        .header(reqwest::header::USER_AGENT, UA)
        .timeout(Duration::from_millis(6200))
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r,
        _ => return (Vec::new(), 0, None, None),
    };
    let latency = t0.elapsed().as_millis() as u32;
    let Ok(val) = resp.json::<Value>().await else {
        return (Vec::new(), 0, None, None);
    };
    let Some(list) = val.get("list").and_then(|x| x.as_array()) else {
        return (Vec::new(), 0, None, None);
    };

    let mut parsed = Vec::new();
    let mut filtered = 0usize;
    for item in list {
        match parse_vod_entry_multi(item, src, filter_low_quality, Some(latency)) {
            Ok(mut batch) => parsed.append(&mut batch),
            Err(_) => filtered += 1,
        }
    }
    let as_page = |v: &Value| v.as_u64().or_else(||v.as_str()?.parse::<u64>().ok());
    let request_page=params.split('&').find_map(|p|p.strip_prefix("pg=")?.parse::<u64>().ok()).unwrap_or(1);
    let actual_page=val.get("page").and_then(as_page).unwrap_or(request_page);
    let has_more=val.get("pagecount").and_then(as_page).map(|n|actual_page<n).or(Some(!list.is_empty()));
    (parsed, filtered, Some(latency), has_more)
}

/// Adaptive multi-factor line scoring (Quality + Ad-Free + Completeness + Latency + Runtime Health).
pub fn score_vod_line(
    line: &VodLineEpisodes,
    max_eps: usize,
    health: &HashMap<String, SourceHealthRecord>,
) -> i32 {
    let mut score: i32 = 0;

    // 1. Clean / Ad-free & source priority (watermarked-demoted sources carry priority >= 180)
    if line.ad_free {
        score += 220;
    }
    if line.priority >= 180 {
        score -= 380;
    } else {
        score += (120i32 - (line.priority as i32).min(120)) * 2;
    }

    // 2. Resolution / Quality tier
    let q_up = format!("{} {}", line.quality, line.remarks).to_ascii_uppercase();
    if q_up.contains("4K") || q_up.contains("2160") {
        score += 320;
    } else if q_up.contains("2K") || q_up.contains("1440") {
        score += 200;
    } else if q_up.contains("1080") || q_up.contains("蓝光") || q_up.contains("BD") {
        score += 140;
    } else if q_up.contains("HD") || q_up.contains("720") {
        score += 60;
    }

    // 3. Episode completeness
    let ep_len = line.episodes.len();
    if max_eps > 1 {
        if ep_len >= max_eps {
            score += 110;
        } else if ep_len * 10 >= max_eps * 8 {
            score += 50;
        } else if ep_len * 2 < max_eps {
            score -= 90;
        }
    }

    // 4. Direct format + primary group bonus
    if let Some((_, first_url)) = line.episodes.first() {
        let u = first_url.to_ascii_lowercase();
        if u.contains(".m3u8") {
            score += 40;
        } else if u.contains(".mp4") {
            score += 35;
        }
    }
    if line.group_tag.is_empty() {
        score += 25;
    }

    // 5. Measured latency + live runtime health memory (EMA latency + wins/fails)
    let base_source_id = line.source_id.split(":g").next().unwrap_or(&line.source_id);
    let h = health.get(&line.source_id).or_else(|| health.get(base_source_id));
    let eff_latency = h.and_then(|r| r.ema_latency_ms).or(line.latency_ms);
    if let Some(ms) = eff_latency {
        if ms <= 450 {
            score += 160;
        } else if ms <= 900 {
            score += 110;
        } else if ms <= 1500 {
            score += 55;
        } else if ms <= 2500 {
            score += 10;
        } else {
            score -= 85;
        }
    }
    if let Some(rec) = h {
        score += (rec.wins.min(4) as i32) * 35;
        score -= (rec.fails.min(4) as i32) * 110;
        if rec.is_in_cooldown() {
            score -= 600;
        }
    }

    score
}

/// Sorts lines in-place using the adaptive optimal ranking system.
pub fn rank_vod_lines(
    lines: &mut [VodLineEpisodes],
    health: &HashMap<String, SourceHealthRecord>,
) {
    let max_eps = lines.iter().map(|l| l.episodes.len()).max().unwrap_or(1);
    lines.sort_by(|a, b| {
        let sa = score_vod_line(a, max_eps, health);
        let sb = score_vod_line(b, max_eps, health);
        sb.cmp(&sa)
            .then_with(|| b.episodes.len().cmp(&a.episodes.len()))
            .then_with(|| a.priority.cmp(&b.priority))
    });
}

/// Merges newly discovered lines into an existing `AggregatedVodItem`, deduplicating by URL/source and re-ranking.
pub fn merge_lines_into_agg(
    agg: &mut AggregatedVodItem,
    incoming: Vec<VodLineEpisodes>,
    health: &HashMap<String, SourceHealthRecord>,
) {
    let mut seen_ids: HashSet<String> = agg.lines.iter().map(|l| l.source_id.clone()).collect();
    let mut seen_urls: HashSet<String> = agg
        .lines
        .iter()
        .filter_map(|l| l.episodes.first().map(|(_, u)| u.to_ascii_lowercase()))
        .collect();

    for line in incoming {
        let first_url = line
            .episodes
            .first()
            .map(|(_, u)| u.to_ascii_lowercase())
            .unwrap_or_default();
        if first_url.is_empty() || seen_ids.contains(&line.source_id) || seen_urls.contains(&first_url) {
            continue;
        }
        seen_ids.insert(line.source_id.clone());
        seen_urls.insert(first_url);
        agg.lines.push(line);
    }

    rank_vod_lines(&mut agg.lines, health);
    let line_cnt = agg.lines.len();
    if let Some(best) = agg.lines.first() {
        agg.card.source_label = if line_cnt > 1 {
            format!("已优选聚合 {} 条高清线路", line_cnt)
        } else {
            format!("{} · {}", best.source_name, best.quality)
        };
    }
    let max_eps = agg.lines.iter().map(|l| l.episodes.len()).max().unwrap_or(1);
    if max_eps > 1 && agg.card.runtime.is_none() {
        agg.card.runtime = Some(format!("共 {max_eps} 集"));
    }
}

/// Cross-source deduplication & multi-line quality fusion.
pub fn dedup_and_merge(raw_items: Vec<ParsedVodRaw>) -> Vec<AggregatedVodItem> {
    let mut grouped: HashMap<String, AggregatedVodItem> = HashMap::new();
    let mut order: Vec<String> = Vec::new();

    for raw in raw_items {
        let norm = normalize_dedup_title(&raw.title);
        // Merge single-episode movie dubs misclassified as "series" (e.g. 沙丘2 普通话版) cleanly under movie!
        let kind_bucket = if raw.kind == "anime" || raw.kind == "variety" {
            raw.kind
        } else if raw.line.episodes.len() <= 1 {
            "movie"
        } else if raw.line.episodes.len() > 2 {
            "series"
        } else {
            raw.kind
        };
        let key = format!("{kind_bucket}:{norm}");
        let stable_id = format!("vod:{kind_bucket}:{norm}");

        if let Some(existing) = grouped.get_mut(&key) {
            // Merge best metadata + prefer faster/more reliable poster CDN while keeping alternates as fallbacks!
            if let Some(new_pic) = raw.poster_url.clone() {
                match existing.card.poster_url.clone() {
                    None => {
                        existing.card.poster_url = Some(new_pic.clone());
                        existing.card.backdrop_url = Some(new_pic);
                    }
                    Some(cur_pic) if cur_pic != new_pic => {
                        if poster_cdn_score(&new_pic) > poster_cdn_score(&cur_pic) {
                            if !existing.poster_fallbacks.contains(&cur_pic) {
                                existing.poster_fallbacks.push(cur_pic);
                            }
                            existing.card.poster_url = Some(new_pic.clone());
                            existing.card.backdrop_url = Some(new_pic);
                        } else if !existing.poster_fallbacks.contains(&new_pic) {
                            existing.poster_fallbacks.push(new_pic);
                        }
                    }
                    _ => {}
                }
            }
            if existing.card.overview.len() < raw.overview.len() {
                existing.card.overview = raw.overview;
            }
            if existing.card.rating.is_none() && raw.rating.is_some() {
                existing.card.rating = raw.rating;
            }
            if existing.card.year.is_none() && raw.year.is_some() {
                existing.card.year = raw.year;
            }
            if existing.card.cast.is_empty() && !raw.cast.is_empty() {
                existing.card.cast = raw.cast;
            }
            if existing.card.director.is_empty() && !raw.director.is_empty() {
                existing.card.director = raw.director;
            }
            existing.card.heat_score = existing.card.heat_score.max(raw.hits.min(500) as f32 * 0.08);
            // Add line if source and first-episode URL not yet present
            let first_u = raw.line.episodes.first().map(|(_, u)| u.as_str()).unwrap_or("");
            let dup = existing.lines.iter().any(|l| {
                l.source_id == raw.line.source_id
                    || l.episodes.first().map(|(_, u)| u.as_str()).unwrap_or("") == first_u
            });
            if !dup {
                existing.lines.push(raw.line);
            }
        } else {
            let mut badges = vec![raw.line.quality.clone()];
            if !raw.remarks.is_empty() && raw.remarks.chars().count() <= 10 {
                badges.push(raw.remarks.clone());
            }
            let card = WebMediaCard {
                id: stable_id,
                kind: kind_bucket.to_string(),
                sub_category: Some(raw.sub_category),
                region: raw.area,
                heat_score: (raw.hits.min(1000) as f32) * 0.05 + raw.rating.unwrap_or(6.2) * 6.0,
                title: raw.title,
                original_title: raw.sub_title,
                year: raw.year,
                rating: raw.rating,
                overview: raw.overview,
                genres: raw.genres,
                poster_url: raw.poster_url.clone(),
                backdrop_url: raw.poster_url,
                clear_logo_url: None,
                runtime: if raw.remarks.is_empty() { None } else { Some(raw.remarks) },
                cast: raw.cast,
                director: raw.director,
                awards: None,
                badges,
                source_label: format!("{} · 1 条高清线", raw.line.source_name),
                local_path: None,
            };
            order.push(key.clone());
            grouped.insert(
                key,
                AggregatedVodItem {
                    card,
                    lines: vec![raw.line],
                    poster_fallbacks: Vec::new(),
                },
            );
        }
    }

    let empty_health = HashMap::new();
    let mut out = Vec::with_capacity(order.len());
    for key in order {
        if let Some(mut agg) = grouped.remove(&key) {
            // Adaptive ranking: quality + ad-free + completeness + latency + priority
            rank_vod_lines(&mut agg.lines, &empty_health);
            let line_cnt = agg.lines.len();
            let best = &agg.lines[0];
            let max_eps = agg.lines.iter().map(|l| l.episodes.len()).max().unwrap_or(1);
            // Multi-source consensus strongly boosts real-time popularity heat
            agg.card.heat_score += (line_cnt as f32) * 18.0
                + if agg.card.year.as_deref().is_some_and(|y| y >= "2025") { 16.0 } else { 0.0 };
            agg.card.source_label = if line_cnt > 1 {
                format!("已合并 {} 条高清线路", line_cnt)
            } else {
                format!("{} · {}", best.source_name, best.quality)
            };
            if max_eps > 1 && agg.card.runtime.is_none() {
                agg.card.runtime = Some(format!("共 {max_eps} 集"));
            }
            out.push(agg);
        }
    }
    out
}

/// Converts an aggregated multi-line VOD item into WebEpisodes + WebPlayableStreams (for active episode).
pub fn build_vod_detail_parts(agg: &AggregatedVodItem) -> (Vec<WebEpisode>, Vec<WebPlayableStream>) {
    let primary = &agg.lines[0];
    let mut episodes = Vec::new();

    // Build episode list from the line with the most episodes
    let max_line = agg
        .lines
        .iter()
        .max_by_key(|l| l.episodes.len())
        .unwrap_or(primary);

    if max_line.episodes.len() > 1 || agg.card.kind != "movie" {
        for (idx, (label, _url)) in max_line.episodes.iter().enumerate() {
            // Gather per-episode multi-line streams across all sources
            let mut ep_streams = Vec::new();
            for line in &agg.lines {
                let matched_url = line
                    .episodes
                    .iter()
                    .find(|(l, _)| l == label)
                    .or_else(|| line.episodes.get(idx))
                    .map(|(_, u)| u.clone());
                if let Some(u) = matched_url {
                    let tag_suffix = if line.group_tag.is_empty() {
                        String::new()
                    } else {
                        format!("({})", line.group_tag)
                    };
                    let lat_suffix = line
                        .latency_ms
                        .map(|ms| format!(" · {ms}ms"))
                        .unwrap_or_default();
                    ep_streams.push(WebPlayableStream {
                        id: format!("{}:ep{idx}", line.source_id),
                        label: format!(
                            "{}{}{}{}",
                            line.source_name,
                            tag_suffix,
                            if line.ad_free { " · 无广" } else { " · 去广" },
                            lat_suffix
                        ),
                        quality: line.quality.clone(),
                        url: u,
                        format: if line.episodes[0].1.to_ascii_lowercase().contains(".mp4") {
                            "mp4".into()
                        } else {
                            "hls".into()
                        },
                        specs: vec![line.quality.clone(), if line.ad_free { "纯净无广".into() } else { "智能过滤".into() }],
                        bitrate_label: if line.ad_free { "极速直连".into() } else { "高速节点".into() },
                        source_kind: "vod".into(),
                        note: if line.remarks.is_empty() {
                            format!("{} 正片源", line.source_name)
                        } else {
                            line.remarks.clone()
                        },
                    });
                }
            }
            episodes.push(WebEpisode {
                id: format!("{}:ep:{}", agg.card.id, idx + 1),
                season: 1,
                episode: (idx + 1) as u32,
                title: label.clone(),
                overview: String::new(),
                thumbnail: agg.card.poster_url.clone(),
                released: agg.card.year.clone(),
                streams: ep_streams,
            });
        }
    }

    // Top-level streams (episode 0 / movie main feature across all merged lines)
    let streams: Vec<WebPlayableStream> = agg
        .lines
        .iter()
        .filter_map(|line| {
            let (_, url) = line.episodes.first()?;
            let tag_suffix = if line.group_tag.is_empty() {
                String::new()
            } else {
                format!("({})", line.group_tag)
            };
            let lat_suffix = line
                .latency_ms
                .map(|ms| format!(" · {ms}ms"))
                .unwrap_or_default();
            Some(WebPlayableStream {
                id: line.source_id.clone(),
                label: format!(
                    "{}{}{}{}",
                    line.source_name,
                    tag_suffix,
                    if line.ad_free { " · 无广极速" } else { " · 高清去广" },
                    lat_suffix
                ),
                quality: line.quality.clone(),
                url: url.clone(),
                format: if url.to_ascii_lowercase().contains(".mp4") {
                    "mp4".into()
                } else {
                    "hls".into()
                },
                specs: vec![
                    line.quality.clone(),
                    if line.ad_free { "纯净无广".into() } else { "智能去广".into() },
                ],
                bitrate_label: if line.ad_free { "极速直连".into() } else { "多线冗余".into() },
                source_kind: "vod".into(),
                note: if line.remarks.is_empty() {
                    format!("{} 正片直连", line.source_name)
                } else {
                    format!("{} · {}", line.source_name, line.remarks)
                },
            })
        })
        .collect();

    (episodes, streams)
}

/// Syncs clean healthy mainstream cinema sites from `mylazily/ziyuanzhan` (`online.json`)
/// with automatic multi-mirror failover so mainland China users never stall on GitHub Pages.
pub async fn sync_ziyuanzhan_clean_sources(
    http: &Client,
    existing: &[VodSourceConfig],
) -> Result<Vec<VodSourceConfig>, String> {
    let mirrors = [
        "https://mylazily.github.io/ziyuanzhan/data/online.json",
        "https://gh-proxy.com/https://mylazily.github.io/ziyuanzhan/data/online.json",
        "https://cdn.jsdelivr.net/gh/mylazily/ziyuanzhan@main/data/online.json",
    ];
    let mut val_opt: Option<Value> = None;
    let mut last_err = String::from("无法连接 ziyuanzhan 监测源");
    for url in mirrors {
        match http
            .get(url)
            .header(reqwest::header::USER_AGENT, UA)
            .timeout(Duration::from_secs(7))
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => match resp.json::<Value>().await {
                Ok(v) if v.get("data").and_then(|x| x.as_array()).is_some() => {
                    val_opt = Some(v);
                    break;
                }
                Ok(_) => last_err = "ziyuanzhan 返回格式异常".into(),
                Err(e) => last_err = format!("解析 ziyuanzhan 数据失败: {e}"),
            },
            Ok(resp) => last_err = format!("ziyuanzhan 镜像返回 HTTP {}", resp.status().as_u16()),
            Err(e) => last_err = format!("无法连接 ziyuanzhan 监测源: {e}"),
        }
    }
    let val = val_opt.ok_or(last_err)?;
    let Some(arr) = val.get("data").and_then(|x| x.as_array()) else {
        return Err("ziyuanzhan 返回格式异常".into());
    };

    let known_urls: HashSet<String> = existing
        .iter()
        .map(|s| s.api_url.trim_end_matches('/').to_lowercase())
        .collect();

    // Whitelist of reputable mainstream cinema site keywords (strictly avoiding adult-only & dead-CDN sites)
    let reputable = [
        "金鹰", "红牛", "魔都", "量子", "虎牙", "索尼", "无尽", "最大", "360", "爱奇艺", "爱坤",
        "茅台", "牛牛", "鸭鸭", "闪电", "樱花", "快车", "如意",
    ];
    let blocked_names = [
        "麻豆", "成人", "福利", "伦理", "色", "18", "AV", "JKUN", "155", "奶香", "玉兔", "森林",
        "鲨鱼", "辣椒", "乐播", "番号", "精品", "大奶", "桃花", "杏吧", "奥斯卡", "小鸡", "黑料",
        "番茄", "艾旦", "鸡坤", "探探", "花魁", "非凡", "暴风", "极速", "光速", "豪华", "速播",
        "电影天堂", "天涯",
    ];

    let mut added = Vec::new();
    let mut next_prio = (existing.len() as u8).saturating_add(1);

    for s in arr {
        let name = s.get("name").and_then(|x| x.as_str()).unwrap_or("").trim();
        let api = s.get("api").and_then(|x| x.as_str()).unwrap_or("").trim();
        let status = s.get("status").and_then(|x| x.as_str()).unwrap_or("");
        if status != "ok" || !api.contains("provide/vod") {
            continue;
        }
        if blocked_names.iter().any(|b| name.contains(b)) {
            continue;
        }
        if !reputable.iter().any(|r| name.contains(r)) {
            continue;
        }
        let norm_api = api.trim_end_matches('/').to_lowercase();
        if known_urls.contains(&norm_api) {
            continue;
        }
        let resp_ms = s.get("responseTime").and_then(|x| x.as_u64()).map(|n| n as u32);
        let id = format!("vod:sync:{}", added.len() + existing.len() + 1);
        added.push(VodSourceConfig {
            id,
            name: name.replace("资源站", "").replace("采集站", ""),
            api_url: api.to_string(),
            enabled: true,
            ad_free: false,
            priority: next_prio,
            last_latency_ms: resp_ms,
            status: "已同步 · 在线".into(),
        });
        next_prio = next_prio.saturating_add(1);
        if added.len() >= 4 {
            break;
        }
    }
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_low_quality_and_nsfw_and_merges_multi_source_duplicates() {
        assert!(is_blocked_category("伦理片", "测试"));
        assert!(is_low_quality_release("TC中字", "沙丘2"));
        assert!(is_low_quality_release("抢先版", "星际穿越"));
        assert!(!is_low_quality_release("HD1080P中字", "沙丘2"));

        assert_eq!(normalize_dedup_title("沙丘2 1080P 国语"), "沙丘2");
        assert_eq!(normalize_dedup_title("沙丘2（蓝光中字）"), "沙丘2");

        let eps = parse_direct_episodes(
            "jsyun$$$jsm3u8",
            "HD$https://share.example.com/1$$$正片$https://cdn.example.com/dune2.m3u8",
        );
        assert_eq!(eps.len(), 1);
        assert!(eps[0].1.ends_with("dune2.m3u8"));

        // Multi-group M3U8 extraction retains distinct CDN play groups & drops iframe-only groups
        let groups = parse_all_direct_play_groups(
            "jsyun$$$jsm3u8$$$altm3u8",
            "HD$https://share.example.com/1$$$正片$https://cdn1.example.com/a.m3u8$$$正片$https://cdn2.example.com/b.m3u8",
        );
        assert_eq!(groups.len(), 2);
        assert!(groups[0].1[0].1.contains("cdn1"));
        assert!(groups[1].1[0].1.contains("cdn2"));
    }

    #[test]
    fn adaptive_ranking_prioritizes_fast_clean_4k_and_demotes_failing_sources() {
        let mut lines = vec![
            VodLineEpisodes {
                source_id: "slow_wm".into(),
                source_name: "慢速水印".into(),
                ad_free: false,
                priority: 190,
                quality: "1080P 高清".into(),
                remarks: "完结".into(),
                latency_ms: Some(3200),
                group_tag: String::new(),
                episodes: vec![("第1集".into(), "https://slow.test/1.m3u8".into())],
            },
            VodLineEpisodes {
                source_id: "fast_4k".into(),
                source_name: "极速4K".into(),
                ad_free: true,
                priority: 12,
                quality: "4K 超清".into(),
                remarks: "4K".into(),
                latency_ms: Some(320),
                group_tag: String::new(),
                episodes: vec![("第1集".into(), "https://fast4k.test/1.m3u8".into())],
            },
            VodLineEpisodes {
                source_id: "failing_src".into(),
                source_name: "故障源".into(),
                ad_free: true,
                priority: 5,
                quality: "4K 超清".into(),
                remarks: "4K".into(),
                latency_ms: Some(300),
                group_tag: String::new(),
                episodes: vec![("第1集".into(), "https://fail.test/1.m3u8".into())],
            },
        ];
        let mut health = HashMap::new();
        health.insert(
            "failing_src".into(),
            SourceHealthRecord { wins: 0, fails: 3, ema_latency_ms: Some(2900), ..Default::default() },
        );
        health.insert(
            "fast_4k".into(),
            SourceHealthRecord { wins: 2, fails: 0, ema_latency_ms: Some(280), ..Default::default() },
        );
        rank_vod_lines(&mut lines, &health);
        assert_eq!(lines[0].source_id, "fast_4k");
        assert_eq!(lines[2].source_id, "slow_wm");
    }

    #[test]
    fn default_sources_contain_no_deprecated_dead_stations_and_keep_custom() {
        let defs = default_vod_sources();
        assert!(defs.len() >= 16);
        for s in &defs {
            assert!(
                !is_deprecated_dead_vod_source(&s.id, &s.api_url),
                "default source {} must not be deprecated",
                s.id
            );
        }
        assert!(is_deprecated_dead_vod_source("vod:feifan", "https://ffzy5.tv/api.php/provide/vod/"));
        assert!(is_deprecated_dead_vod_source("vod:baofeng", "https://bfzyapi.com/api.php/provide/vod/"));
        assert!(!is_deprecated_dead_vod_source("vod:custom:abc", "https://ffzy5.tv/api.php/provide/vod/"));
    }
}
