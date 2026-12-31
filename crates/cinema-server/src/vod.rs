//! Multi-source MacCMS v10 (AppleCMS) VOD aggregator with:
//! - Curated top-benchmarked clean Chinese cinema sources (zero-ad & 1080P HD prioritized)
//! - Live `mylazily/ziyuanzhan` (`online.json`) health sync & custom source management
//! - Strict low-quality / camrip / trailer / NSFW filtering (`TC/TS/CAM/枪版/预告/伦理`)
//! - Cross-source smart title deduplication & multi-line episode fusion

use crate::catalog::{WebEpisode, WebMediaCard, WebPlayableStream};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use sha2::{Digest,Sha256};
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
/// Strictly clean mainstream cinema/anime/variety stations — verified fast live CDNs hold priorities 1-8,
/// while stations currently returning upstream 403/404/reset default to disabled (users can re-enable anytime).
pub fn default_vod_sources() -> Vec<VodSourceConfig> {
    vec![
        VodSourceConfig {
            id: "vod:ikun".into(),
            name: "爱坤高清".into(),
            api_url: "https://ikunzyapi.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: true,
            priority: 1,
            last_latency_ms: Some(420),
            status: "在线 · 极速秒播".into(),
        },
        VodSourceConfig {
            id: "vod:iqiyi".into(),
            name: "爱奇艺云源".into(),
            api_url: "https://iqiyizyapi.com/api.php/provide/vod".into(),
            enabled: true,
            ad_free: false,
            priority: 2,
            last_latency_ms: Some(440),
            status: "在线 · 极速切片".into(),
        },
        VodSourceConfig {
            id: "vod:maotai".into(),
            name: "茅台高清".into(),
            api_url: "https://caiji.maotaizy.cc/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: true,
            priority: 3,
            last_latency_ms: Some(480),
            status: "在线 · 15万+高清".into(),
        },
        VodSourceConfig {
            id: "vod:modu".into(),
            name: "魔都 1080P".into(),
            api_url: "https://www.mdzyapi.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: true,
            priority: 4,
            last_latency_ms: Some(520),
            status: "在线 · 1080P 番剧".into(),
        },
        VodSourceConfig {
            id: "vod:jinying".into(),
            name: "金鹰高清".into(),
            api_url: "https://jyzyapi.com/provide/vod/".into(),
            enabled: true,
            ad_free: true,
            priority: 5,
            last_latency_ms: Some(620),
            status: "在线 · 无广秒播".into(),
        },
        VodSourceConfig {
            id: "vod:hongniu".into(),
            name: "红牛影源".into(),
            api_url: "https://www.hongniuzy2.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: true,
            priority: 6,
            last_latency_ms: Some(680),
            status: "在线 · 无广稳定".into(),
        },
        VodSourceConfig {
            id: "vod:360zy".into(),
            name: "360 高清".into(),
            api_url: "https://360zy.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 7,
            last_latency_ms: Some(740),
            status: "在线 · 热门同步".into(),
        },
        VodSourceConfig {
            id: "vod:yinghua".into(),
            name: "樱花动漫".into(),
            api_url: "https://m3u8.apiyhzy.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 8,
            last_latency_ms: Some(780),
            status: "在线 · 动漫专精".into(),
        },
        // Broad mainstream MacCMS stations: enabled by default for full catalog coverage across
        // both mainland China residential/mobile networks and overseas lines; runtime circuit
        // breakers automatically cool down any node unavailable on the user's current network.
        VodSourceConfig {
            id: "vod:huya".into(),
            name: "虎牙高清".into(),
            api_url: "https://huyazy.net/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: true,
            priority: 9,
            last_latency_ms: Some(540),
            status: "在线 · 高清全库".into(),
        },
        VodSourceConfig {
            id: "vod:niuniu".into(),
            name: "牛牛高清".into(),
            api_url: "https://api.niuniuzy.me/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 10,
            last_latency_ms: Some(710),
            status: "在线 · 全库高速".into(),
        },
        VodSourceConfig {
            id: "vod:yaya".into(),
            name: "鸭鸭高清".into(),
            api_url: "https://cj.yayazy.net/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 11,
            last_latency_ms: Some(860),
            status: "在线 · 全库稳定".into(),
        },
        VodSourceConfig {
            id: "vod:shandian".into(),
            name: "闪电高清".into(),
            api_url: "https://sdzyapi.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 12,
            last_latency_ms: Some(760),
            status: "在线 · 全库极速".into(),
        },
        VodSourceConfig {
            id: "vod:suoni".into(),
            name: "索尼高清".into(),
            api_url: "https://suonizy.net/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 13,
            last_latency_ms: Some(840),
            status: "在线 · 15万+片库".into(),
        },
        VodSourceConfig {
            id: "vod:wujin".into(),
            name: "无尽高清".into(),
            api_url: "https://api.wujinapi.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 14,
            last_latency_ms: Some(910),
            status: "在线 · 12万+片库".into(),
        },
        VodSourceConfig {
            id: "vod:kuaiche".into(),
            name: "快车高清".into(),
            api_url: "https://caiji.kuaichezy.org/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 15,
            last_latency_ms: Some(910),
            status: "在线 · 高速多线".into(),
        },
        VodSourceConfig {
            id: "vod:ruyi".into(),
            name: "如意高清".into(),
            api_url: "https://cj.rycjapi.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: true,
            priority: 16,
            last_latency_ms: Some(780),
            status: "在线 · 稳定流畅".into(),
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
        VodSourceConfig {
            id: "vod:360zz".into(),
            name: "360 备用云源".into(),
            api_url: "https://360zyzz.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 19,
            last_latency_ms: Some(980),
            status: "在线 · 热门备份".into(),
        },
        VodSourceConfig {
            id: "vod:wolong".into(),
            name: "卧龙高清".into(),
            api_url: "https://collect.wolongzyw.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 20,
            last_latency_ms: Some(960),
            status: "在线 · 老牌全库".into(),
        },
        VodSourceConfig {
            id: "vod:heimuer".into(),
            name: "黑木耳高清".into(),
            api_url: "https://json.heimuer.xyz/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: true,
            priority: 21,
            last_latency_ms: Some(890),
            status: "在线 · 蓝光切片".into(),
        },
        VodSourceConfig {
            id: "vod:xinlang".into(),
            name: "新浪高清".into(),
            api_url: "https://api.xinlangapi.com/xinlangapi.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 22,
            last_latency_ms: Some(920),
            status: "在线 · 综合多线".into(),
        },
        VodSourceConfig {
            id: "vod:baiduyun".into(),
            name: "百度云源".into(),
            api_url: "https://api.apibdzy.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 23,
            last_latency_ms: Some(980),
            status: "在线 · 剧集全库".into(),
        },
        VodSourceConfig {
            id: "vod:ukzy".into(),
            name: "U酷高清".into(),
            api_url: "https://api.ukuapi88.com/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 24,
            last_latency_ms: Some(950),
            status: "在线 · 热门剧集".into(),
        },
        VodSourceConfig {
            id: "vod:dbzy".into(),
            name: "豆瓣云源".into(),
            api_url: "https://dbzy.tv/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 25,
            last_latency_ms: Some(1020),
            status: "在线 · 高分片库".into(),
        },
        VodSourceConfig {
            id: "vod:wwzy".into(),
            name: "旺旺高清".into(),
            api_url: "https://wwzy.tv/api.php/provide/vod/".into(),
            enabled: true,
            ad_free: false,
            priority: 26,
            last_latency_ms: Some(1050),
            status: "在线 · 综合备用".into(),
        },
        // Official read-only creator catalog. It uses a dedicated metadata adapter and external
        // watch links only, never the MacCMS aggregating/stream adapter.
        VodSourceConfig {
            id: "official_catalog:hollywood_ai".into(),
            name: "Hollywood.AI 官方国际AI剧集".into(),
            api_url: "https://hollywood.ai/api/agent/search".into(),
            enabled: true,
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
        || low.contains("haohuazy.com")
        || low.contains("bfzyapi.com")
        || low.contains("tyyszy.com")
        || low.contains("subocaiji.com")
        || low.contains("subocj.com")
}

// Strict NSFW / blocked category terms
const BLOCKED_TYPE_TERMS: &[&str] = &[
    "伦理", "福利", "成人", "里番", "写真", "三级", "情色", "午夜", "美女", "热舞", "短剧",
    "爽文", "女频", "反转", "有声", "解说", "预告", "花絮", "体育", "足球", "篮球", "赛事",
    "电影解说", "影视解说",
];


// Release format signals must not be arbitrary ASCII substrings of a work title.
// HDRip denotes an HD source/rip, not camera capture; it is not low quality proof.
const LOW_QUALITY_REMARKS: &[&str] = &["TC","TS","CAM","CAMRIP","HDCAM","HDTC","HDTS","TSCAM","TSRIP","TCRIP","HC",
    "枪版","抢先","抢先版","尝鲜","预告","点映","试看","解说","花絮"];

/// Detect MacCMS placeholder/error image paths so broken covers never hide real posters.
pub fn is_placeholder_poster_path(path_lower: &str) -> bool {
    const BAD_SUBSTR: &[&str] = &[
        "nopic", "no_pic", "no-pic", "mac_default", "default_pic", "placeholder", "notfound", "not_found",
    ];
    if BAD_SUBSTR.iter().any(|k| path_lower.contains(k)) {
        return true;
    }
    let file = path_lower.rsplit('/').next().unwrap_or("");
    matches!(
        file,
        "default.jpg" | "default.jpeg" | "default.png" | "default.gif" | "default.webp"
            | "none.jpg" | "none.png" | "empty.jpg" | "empty.png" | "blank.png" | "blank.gif"
            | "404.jpg" | "404.png" | "error.jpg" | "error.png"
    )
}

/// Normalize and validate a remote poster URL, promoting protocol-relative `//` URLs and
/// rejecting MacCMS placeholder/non-image URLs.
pub fn normalize_valid_poster_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let promoted = if trimmed.starts_with("//") {
        format!("https:{trimmed}")
    } else if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        return None;
    };
    let parsed = reqwest::Url::parse(&promoted).ok()?;
    let host = parsed.host_str()?;
    if !host.contains('.') {
        return None;
    }
    let path_lower = parsed.path().to_ascii_lowercase();
    if is_placeholder_poster_path(&path_lower) {
        return None;
    }
    if [".svg", ".mp4", ".m3u8", ".ts", ".html", ".htm", ".php", ".js", ".css", ".xml"]
        .iter()
        .any(|ext| path_lower.ends_with(ext))
    {
        return None;
    }
    Some(promoted)
}

/// Detect AI-generated / AIGC / dynamic comic short dramas that MacCMS sources mix into
/// generic categories like 「国产动漫」/「中国动漫」 so they stay out of mainstream catalogs.
pub fn is_ai_or_comic_short(type_name: &str, cls_raw: &str, title: &str, remarks: &str) -> bool {
    if crate::ai_short_core::explicit_ai_drama(type_name).is_some() {
        return true;
    }
    let norm = |s: &str| -> String {
        s.trim()
            .chars()
            .map(|c| match c {
                '\u{3000}' => ' ',
                '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
                _ => c,
            })
            .flat_map(char::to_lowercase)
            .collect()
    };
    let has_aigc_token = |s: &str| {
        s.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| tok == "aigc")
    };
    for tok in cls_raw.split(|c| matches!(c, ',' | '，' | '/' | '、' | ';' | '；' | '|' | ' ')) {
        let tok = tok.trim();
        if tok.is_empty() {
            continue;
        }
        if crate::ai_short_core::explicit_ai_drama(tok).is_some()
            || crate::ai_short_core::explicitly_generated(tok)
        {
            return true;
        }
        let nt = norm(tok);
        if nt.contains("动态漫") || nt.contains("漫剧") || nt.contains("短剧") || nt.contains("沙雕漫") || has_aigc_token(&nt) {
            return true;
        }
    }
    let hay = norm(&format!("{type_name} {title} {remarks}"));
    const MARKERS: &[&str] = &[
        "ai漫剧", "ai短剧", "ai微短剧", "ai真人剧", "ai真人短剧", "ai动画短剧", "ai动态漫",
        "ai动漫", "ai动画", "ai番剧", "ai生成", "ai制作", "ai原创", "人工智能生成", "生成式ai",
        "动态漫画", "动态漫", "漫剧", "沙雕漫", "沙雕动画", "沙雕动漫",
    ];
    MARKERS.iter().any(|m| hay.contains(m)) || has_aigc_token(&hay)
}

/// Detects unverified AI漫剧 / 2-minute micro-anime flooded into 「国产动漫」/「中国动漫」
/// (e.g. `苍绝剑尊`: yr=2026, 272 eps, no Douban ID, no voice cast, webnovel tags like `逆袭`/`系统`).
/// Real donghua with Douban ID, voice cast, or normal weekly cadence (~52 eps/yr) are preserved.
pub fn is_unverified_micro_ai_anime(
    kind: &str,
    sub_category: &str,
    cls_raw: &str,
    title: &str,
    year_opt: Option<&str>,
    episode_count: usize,
    has_douban_id: bool,
    has_cast: bool,
) -> bool {
    if kind != "anime" || sub_category != "国漫" || has_douban_id || has_cast {
        return false;
    }
    let yr = year_opt.and_then(|s| s.get(..4)?.parse::<u32>().ok());
    // Compute release-velocity bound against current year (2026+ safe via saturating floor).
    let ref_year = yr.map(|y| y.max(2026)).unwrap_or(2026);
    if let Some(y) = yr {
        if y >= 2024 {
            let years_elapsed = ref_year.saturating_sub(y).saturating_add(1).clamp(1, 20) as usize;
            let eps_per_year = episode_count / years_elapsed;
            if episode_count >= 120 && eps_per_year >= 115 {
                return true;
            }
        }
    } else if episode_count >= 150 {
        return true;
    }
    const WEBNOVEL_AI_TAGS: &[&str] = &[
        "逆袭", "系统", "重生", "神豪", "打脸", "爽剧", "末日题材", "赘婿", "战神", "无敌流", "签到",
    ];
    let has_micro_tag = cls_raw
        .split(|c| matches!(c, ',' | '，' | '/' | '、' | ';' | '；' | '|' | ' '))
        .map(str::trim)
        .any(|tok| WEBNOVEL_AI_TAGS.contains(&tok));
    if has_micro_tag {
        if episode_count >= 50 {
            return true;
        }
        const CLICKBAIT_CUES: &[&str] = &[
            "开局", "我有", "我却", "全民", "系统", "逆袭", "签到", "重生", "万亿", "满级", "横扫全球",
        ];
        if CLICKBAIT_CUES.iter().any(|c| title.contains(c)) {
            return true;
        }
    }
    false
}

pub fn is_blocked_category(type_name: &str, title: &str) -> bool {
    let hay = format!("{type_name} {title}");
    BLOCKED_TYPE_TERMS.iter().any(|k| hay.contains(k))
}

fn release_tokens(raw:&str)->impl Iterator<Item=String>+'_ {
    raw.split(|c:char| !c.is_ascii_alphanumeric()).filter(|s|!s.is_empty()).map(str::to_ascii_uppercase)
}
fn ascii_low_quality_token(token:&str)->bool {
    LOW_QUALITY_REMARKS.iter().any(|kw|kw.is_ascii()&&
        (token==*kw || token.strip_prefix(kw).is_some_and(|rest|
            matches!(rest,"480P"|"720P"|"1080P"|"2160P"|"4K"))))
}
pub fn is_low_quality_release(remarks: &str, title: &str) -> bool {
    // Remarks are dedicated source release metadata; explicit Chinese flags and
    // whole ASCII format tokens are allowed. Titles are only stripped if clearly
    // annotated, never because they contain Cats/Watch/Campus or similar strings.
    if release_tokens(remarks).any(|t|ascii_low_quality_token(&t)) ||
        LOW_QUALITY_REMARKS.iter().any(|k|!k.is_ascii()&&remarks.contains(k)) {
        return true;
    }
    let t=title.trim();
    for (open,closed) in [('(',')'),('[',']'),('（','）'),('【','】')] {
        if let Some(before)=t.strip_suffix(closed) {
            if let Some((base,annotation))=before.rsplit_once(open) {
                if !base.trim().is_empty() && (release_tokens(annotation).any(|v|ascii_low_quality_token(&v)) ||
                    LOW_QUALITY_REMARKS.iter().any(|k|!k.is_ascii()&&annotation.trim()==*k)) {
                    return true;
                }
            }
        }
    }
    ["枪版","抢先版","尝鲜版","预告片","试看版","花絮"].iter().any(|k|t.strip_suffix(k).is_some_and(|rest|rest.trim().chars().count()>=2))
    || LOW_QUALITY_REMARKS.iter().any(|k|!k.is_ascii()&&t.strip_suffix(k).is_some_and(|rest|
        !rest.trim().is_empty()&&rest.chars().last().is_some_and(|c|char::is_whitespace(c)||matches!(c,'-'|'_'|'·'))))
}

pub fn infer_kind(type_name: &str) -> Option<&'static str> {
    if is_blocked_category(type_name, "") {
        return None;
    }
    if type_name.contains("动漫") || type_name.contains("动画") || type_name.contains("番剧") || type_name.contains("国漫") || type_name.contains("日漫") || type_name.contains("美漫") {
        return Some("anime");
    }
    if type_name.contains("综艺") || type_name.contains("真人秀") || type_name.contains("脱口秀") || type_name.contains("晚会") {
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

/// Multi-signal kind inference: combines `type_name`, episode count, remarks, title season/episode
/// cues, and `vod_class` genres so vague or mislabeled VOD categories don't dump series into movies.
pub fn infer_kind_rich(
    type_name: &str,
    title: &str,
    remarks: &str,
    genres_raw: &str,
    episode_count: usize,
) -> Option<&'static str> {
    if is_blocked_category(type_name, title) {
        return None;
    }
    let t = type_name.trim();
    let lower_t = t.to_ascii_lowercase();
    let lower_g = genres_raw.to_ascii_lowercase();

    if (t.contains("动画片") || t.contains("动画电影") || t.contains("剧场版")) && episode_count <= 1 {
        return Some("movie");
    }
    if t.contains("动漫") || t.contains("动画") || t.contains("番剧") || t.contains("国漫") || t.contains("日漫") || t.contains("美漫") || lower_t.contains("anime") {
        return Some("anime");
    }
    if t.contains("综艺") || t.contains("真人秀") || t.contains("脱口秀") || t.contains("晚会") || t.contains("访谈") {
        return Some("variety");
    }
    if t.contains("剧") || t.contains("连续") {
        return Some("series");
    }
    if t.contains("纪录") || t.contains("记录") || lower_t.contains("documentary") {
        return Some("movie");
    }
    if t.contains("片") || t.contains("电影") {
        return Some("movie");
    }

    let hay = format!("{title} {remarks} {genres_raw}");
    let looks_episodic = episode_count >= 2
        || remarks.contains("更新至")
        || (remarks.contains('全') && remarks.contains('集'))
        || (remarks.contains('第') && (remarks.contains('集') || remarks.contains('期') || remarks.contains('话')))
        || title.contains("第一季")
        || title.contains("第二季")
        || title.contains("第三季")
        || title.contains("第四季")
        || title.to_ascii_uppercase().contains("S01E");
    if looks_episodic {
        if genres_raw.contains("动漫") || genres_raw.contains("动画") || genres_raw.contains("番剧") || lower_g.contains("anime") {
            return Some("anime");
        }
        if hay.contains("综艺") || hay.contains("真人秀") || hay.contains("脱口秀") || remarks.contains('期') {
            return Some("variety");
        }
        return Some("series");
    }
    Some("movie")
}

/// Refines an initial `"anime"` classification using rich metadata (`cls_raw`, `overview`, `cast`,
/// `title`, `episode_count`) so dirty VOD sources that dump live-action dramas or variety shows
/// into anime categories are corrected without hurting genuine donghua/anime.
pub fn refine_kind_with_metadata(
    kind: &'static str,
    type_name: &str,
    title: &str,
    cls_raw: &str,
    overview: &str,
    cast: &[String],
    episode_count: usize,
) -> &'static str {
    if kind != "anime" {
        return kind;
    }

    let title_lower = title.to_ascii_lowercase();
    let cls_lower = cls_raw.to_ascii_lowercase();
    let overview_lower = overview.to_ascii_lowercase();

    let has_cv_token = |s: &str| -> bool {
        s.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| tok == "cv")
    };

    const ANIM_CUES: &[&str] = &[
        "动画", "动漫", "番剧", "国漫", "日漫", "美漫", "配音", "声优", "绘梦", "玄机",
        "若森", "原力", "铸梦", "福煦", "追光", "彩条屋", "漫改动画", "3d动画", "2d动画",
        "三维动画", "二维动画", "剧场版动画", "ova", "anime", "animation",
    ];
    const VARIETY_CUES: &[&str] = &[
        "真人秀", "脱口秀", "晚会", "综艺节目", "选秀", "访谈节目",
    ];
    const STRONG_DRAMA_TAGS: &[&str] = &[
        "国产剧", "大陆剧", "内地剧", "古装剧", "现代剧", "都市剧", "言情剧", "偶像剧",
        "甜宠剧", "悬疑剧", "谍战剧", "年代剧", "刑侦剧", "军旅剧", "医疗剧", "职场剧",
        "家庭剧", "乡村剧", "历史剧", "宫廷剧", "武侠剧", "仙侠剧", "真人剧", "电视剧",
        "网剧", "韩剧", "日剧", "美剧", "泰剧", "港剧", "台剧", "真人版", "连续剧",
    ];
    const LIVE_OVERVIEW_CUES: &[&str] = &[
        "领衔主演", "特别出演", "友情出演", "联合主演", "电视剧", "网剧", "真人剧",
        "该剧由", "本剧由", "该剧讲述", "本剧讲述", "古装剧", "都市剧", "悬疑剧",
        "谍战剧", "年代剧", "刑侦剧", "偶像剧", "甜宠剧", "卫视播出", "开机拍摄", "杀青",
    ];
    const LIVE_GENRE_TAGS: &[&str] = &[
        "都市", "言情", "家庭", "谍战", "刑侦", "年代", "职场", "甜宠", "军旅", "乡村",
        "医疗", "罪案", "商战", "宫廷", "古装爱情", "现代",
    ];
    const MOVIE_CUES: &[&str] = &[
        "电影", "影片", "院线", "大电影", "喜剧片", "动作片", "剧情片", "爱情片", "科幻片",
        "悬疑片", "恐怖片", "战争片", "纪录片", "真人电影", "上映", "票房",
    ];

    let anim_overview_hits = ANIM_CUES
        .iter()
        .filter(|&&c| overview_lower.contains(c))
        .count()
        + usize::from(has_cv_token(&overview_lower));
    let anim_title_hits = ANIM_CUES
        .iter()
        .filter(|&&c| title_lower.contains(c))
        .count();
    let anim_cls_hits = ANIM_CUES
        .iter()
        .filter(|&&c| cls_lower.contains(c))
        .count()
        + usize::from(has_cv_token(&cls_lower));

    let has_anim_overview = anim_overview_hits > 0;

    // Catch variety shows leaked into anime categories when overview lacks animation cues.
    let variety_hay = format!("{title} {cls_raw} {overview}");
    if !has_anim_overview
        && (VARIETY_CUES.iter().any(|&c| variety_hay.contains(c)) || cls_raw.contains("综艺"))
    {
        return "variety";
    }

    let mut anim_score: i32 = 0;
    if anim_overview_hits > 0 {
        anim_score += 5 + ((anim_overview_hits - 1).min(2) as i32) * 2;
    }
    if anim_title_hits > 0 {
        anim_score += 4;
    }
    if anim_cls_hits > 0 {
        anim_score += 5 + ((anim_cls_hits - 1).min(2) as i32) * 2;
    }

    let mut live_score: i32 = 0;
    let strong_drama_hits = STRONG_DRAMA_TAGS
        .iter()
        .filter(|&&tag| cls_raw.contains(tag) || title.contains(tag))
        .count();
    if strong_drama_hits > 0 {
        live_score += 4 + ((strong_drama_hits - 1).min(2) as i32) * 2;
    }

    // Generic overview phrasing ("该剧讲述"/"本剧讲述") must never override explicit anime tags
    // in `vod_class` unless strong live-action-only drama tags are also present.
    if anim_cls_hits == 0 || strong_drama_hits > 0 {
        let live_overview_hits = LIVE_OVERVIEW_CUES
            .iter()
            .filter(|&&cue| overview.contains(cue))
            .count();
        if live_overview_hits > 0 {
            live_score += 4 + ((live_overview_hits - 1).min(2) as i32) * 2;
        }
    }

    // Only apply the large-cast + live-action genre heuristic when neither `vod_class` nor
    // `overview` carries animation cues, and match genres strictly against `cls_raw` (never
    // free-text synopsis).
    if !has_anim_overview && anim_cls_hits == 0 && cast.len() >= 4 {
        if LIVE_GENRE_TAGS.iter().any(|&tag| cls_raw.contains(tag)) {
            live_score += 4;
        }
    }

    if live_score >= 4 && live_score > anim_score {
        if episode_count <= 1 {
            let movie_hay = format!("{type_name} {title} {cls_raw} {overview}");
            if MOVIE_CUES.iter().any(|&c| movie_hay.contains(c)) {
                return "movie";
            }
        }
        return "series";
    }

    kind
}


/// Remove only explicit terminal quality/language edition annotations. Preserve
/// ordinary words, meaningful punctuation-separated numbers and release years.
fn known_edition_tag(raw:&str)->bool {
    if raw.trim().bytes().all(|b|b.is_ascii_digit()) {return false;}
    let tag:String=raw.trim().chars().filter(|c|!c.is_whitespace()).flat_map(char::to_lowercase).collect();
    matches!(tag.as_str(),"1080p"|"4k"|"2160p"|"720p"|"bd"|"hd"|"国语"|"国语版"|"普通话"|"普通话版"|
        "国英双语"|"粤语"|"粤语版"|"原声"|"原声版"|"英语"|"英语版"|"日语版"|"韩语版"|"中英双字幕"|"中英双语"|
        "双语"|"双语版"|"蓝光"|"蓝光中字"|"蓝光原盘"|"高清"|"中字"|"国语中字"|"英语中字"|"未删减版"|"未删减"|"导演剪辑版"|"导演剪辑"|"加长版"|"完整版"|"修复版"|"重制版")
}
pub fn normalize_dedup_title(raw: &str) -> String {
    let mut base=raw.trim();
    loop {
        let mut next=None;
        for (open,close) in [('(',')'),('[',']'),('（','）'),('【','】')] {
            if let Some((head,tag))=base.strip_suffix(close).and_then(|v|v.rsplit_once(open)) {
                if !head.trim().is_empty()&&known_edition_tag(tag){next=Some(head.trim());break;}
            }
        }
        if next.is_none(){
            if let Some((head,tag))=base.rsplit_once(|c:char|c.is_whitespace()||matches!(c,'_'|'·')) {
                if !head.trim().is_empty()&&known_edition_tag(tag){next=Some(head.trim());}
            }
        }
        // Some Chinese providers append a quality/language annotation without
        // spacing; only the explicit "...版" forms are sufficiently bounded.
        if next.is_none(){
            for suffix in ["国语版","普通话版","粤语版","原声版","英语版","日语版","韩语版","未删减版"] {
                if let Some(head)=base.strip_suffix(suffix).filter(|v|!v.trim().is_empty()){
                    next=Some(head.trim());break;
                }
            }
        }
        match next{Some(v)=>base=v,None=>break}
    }
    let cleaned:String=base.chars().map(|c|match c {
        '\u{ff01}'..='\u{ff5e}'=>char::from_u32(c as u32-0xfee0).unwrap_or(c),
        _=>c,
    }).filter(|c|c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    if cleaned.is_empty(){base.to_lowercase()}else{cleaned}
}

pub(crate) fn legacy_normalize_dedup_title(raw: &str) -> String {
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


fn identity_year(year:Option<&str>)->Option<&str>{
    year.filter(|y|y.len()==4&&y.bytes().all(|b|b.is_ascii_digit())&&y.parse::<u16>().is_ok_and(|n|(1888..=2100).contains(&n)))
}
fn identity_hash(parts:&[&str])->String{
    let mut h=Sha256::new();
    for p in parts{h.update((p.len() as u64).to_be_bytes());h.update(p.as_bytes());}
    format!("{:x}",h.finalize())
}
pub(crate) fn vod_line_base_id(mut id:&str)->&str {
    // Strip only our own terminal line/episode suffixes, never a substring of
    // source names such as vod:guangsu.
    if let Some((base,ep))=id.rsplit_once(":ep:"){
        if ep.starts_with('s') || ep.starts_with('p') {id=base;}
    }else if let Some((base,ep))=id.rsplit_once(":ep"){
        if !ep.is_empty()&&ep.bytes().all(|b|b.is_ascii_digit()){id=base;}
    }
    if let Some((base,group))=id.rsplit_once(":g"){
        if !group.is_empty()&&group.bytes().all(|b|b.is_ascii_digit()){id=base;}
    }
    if let Some((base,record))=id.rsplit_once(":r"){
        if record.len()==64&&record.bytes().all(|b|b.is_ascii_hexdigit()){id=base;}
    }
    id
}
pub(crate) fn vod_work_id(raw:&ParsedVodRaw)->String{
    // The work ID does not depend on input order or network arrival. Unverified
    // year/record identity is scoped, not used to attach unrelated sources.
    let norm=normalize_dedup_title(&raw.title);
    let safe_norm=if norm.len()<=128&&!norm.contains(':'){norm}else{format!("h{}",identity_hash(&[&norm]))};
    if let Some(y)=identity_year(raw.year.as_deref()){
        return format!("vod:{}:{}:y{}",raw.kind,safe_norm,y);
    }
    let provider=vod_line_base_id(&raw.line.source_id);
    let record=raw.provider_item_id.as_deref().unwrap_or(&safe_norm);
    format!("vod:{}:{}:p{}",raw.kind,safe_norm,identity_hash(&[provider,record]))
}

/// URL path indicates a conventional native media type, not a successful media probe.
/// Never use a query string containing a media extension as proof that an endpoint is media.
fn direct_url_path_format(url:&reqwest::Url)->Option<&'static str>{
    let path=url.path();
    let lower_tail = |n: usize| path.get(path.len().saturating_sub(n)..).map(|s| s.to_ascii_lowercase());
    if lower_tail(5).as_deref() == Some(".m3u8") {
        Some("hls")
    } else if matches!(
        lower_tail(4).as_deref(),
        Some(".mp4" | ".mkv" | ".flv")
    ) || lower_tail(5).as_deref() == Some(".webm") {
        Some("mp4")
    } else {
        None
    }
}
pub(crate) fn direct_vod_url_format(raw:&str)->Option<&'static str>{
    direct_url_path_format(&parsed_vod_http_url(raw)?)
}
fn parsed_vod_http_url(raw:&str)->Option<reqwest::Url>{
    if raw.len()>8192||raw.chars().any(char::is_control){return None;}
    let url=reqwest::Url::parse(raw).ok()?;
    if !matches!(url.scheme(),"http"|"https")||url.host().is_none()||!url.username().is_empty()||url.password().is_some(){return None;}
    Some(url)
}
/// Shared MacCMS/AI parser. A source-declared HLS/MP4 line may point to an
/// extensionless delivery endpoint; expose it only as an *unverified* candidate.
/// Registration must check the authorized exact URL and MIME/bounded media magic.
pub(crate) fn maccms_playback_candidate_format(group:&str,raw:&str)->Option<&'static str>{
    let url=parsed_vod_http_url(raw)?;
    if let Some(format)=direct_url_path_format(&url){return Some(format);}
    let path_lower=url.path().to_ascii_lowercase();
    if ["/share/","/play/","/player/","/embed/","/vodplay/","/jx/","/jiexi/"].iter().any(|p|path_lower.contains(p)){return None;}
    let leaf=url.path().rsplit('/').next().unwrap_or("");
    if leaf.is_empty()||leaf.contains('.') {return None;}
    let marker=group.trim().to_ascii_lowercase();
    if marker.ends_with("m3u8")
        || marker.ends_with("mp4")
        || marker == "hls"
        || marker.ends_with("_hls")
        || marker.ends_with("-hls")
        || marker.ends_with("4k")
        || marker.contains("2160")
        || marker == "uhd"
    {
        Some("unknown")
    }else{None}
}

/// Extract ALL candidate native media groups (up to 3 distinct CDN groups) from MacCMS.
// Explicit extensionless groups remain unverified until secure registration.
pub fn parse_all_direct_play_groups(play_from: &str, play_url: &str) -> Vec<(String, Vec<(String, String)>)> {
    let from_groups: Vec<&str> = play_from.split("$$$").collect();
    let url_groups: Vec<&str> = play_url.split("$$$").collect();

    let mut ranked: Vec<(i32, String, Vec<(String, String)>)> = Vec::new();
    let multiple_groups=url_groups.len()>1;
    let mut seen_groups: HashSet<Vec<(String,String)>> = HashSet::new();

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
            if maccms_playback_candidate_format(from_raw,&url).is_some() {
                eps.push((if label.is_empty() { "正片".into() } else { label }, url));
            }
        }
        if eps.is_empty() {
            continue;
        }
        // URL path/query tokens are case-sensitive; a shared first episode does
        // not imply that every subsequent episode/CDN is the same.
        if multiple_groups && !seen_groups.insert(eps.clone()) {
            continue;
        }
        let mut score = eps.len() as i32;
        if from_name.contains("m3u8") {
            score += 500;
        }
        if direct_vod_url_format(&eps[0].1)==Some("hls") {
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


fn infer_quality_badge(remarks: &str, _source_name: &str) -> String {
    let tokens=release_tokens(remarks).collect::<Vec<_>>();
    let has=|choices:&[&str]|tokens.iter().any(|t| choices.contains(&t.as_str()));
    if has(&["4K","2160P","UHD","UHD2160P"]){
        "4K（来源标称）".into()
    }else if has(&["2K","1440P"]){
        "2K（来源标称）".into()
    }else if has(&["1080P","FHD","HD1080P","BD1080P"]){
        "1080P（来源标称）".into()
    }else if has(&["720P","HD720P"]){
        "720P（来源标称）".into()
    }else if has(&["480P","360P","SD"]){
        "SD（来源标称）".into()
    }else if has(&["HD","BD","BLURAY","HDRIP"]) || remarks.contains("高清") || remarks.contains("蓝光"){
        "HD（来源标称）".into()
    }else{"清晰度未验证".into()}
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
    pub provider_item_id: Option<String>,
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
        if t.contains("电影") || t.contains("剧场") {
            return "动漫电影".into();
        }
        if t.contains("国产") || t.contains("国漫") || t.contains("中国") || t.contains("大陆") || a.contains("中国") || a.contains("大陆") {
            return "国漫".into();
        }
        if t.contains("欧美") || t.contains("美漫") || a.contains("美国") || a.contains("欧美") || a.contains("英国") {
            return "欧美动漫".into();
        }
        if t.contains("日本") || t.contains("日漫") || t.contains("日韩") || a.contains("日本") {
            return "日漫".into();
        }
        return "其他动漫".into();
    }
    if kind == "series" {
        if t.contains("短剧") || t.contains("微短剧") || t.contains("爽剧") {
            return "短剧".into();
        }
        if t.contains("国产") || t.contains("内地") || t.contains("大陆") || a.contains("中国大陆") || a == "大陆" || a == "中国" {
            return "国产剧".into();
        }
        if t.contains("韩") || a.contains("韩国") {
            return "韩剧".into();
        }
        if t.contains("日") || a.contains("日本") {
            return "日剧".into();
        }
        if t.contains("欧美") || t.contains("美剧") || a.contains("美国") || a.contains("英国") || a.contains("欧美") {
            return "欧美剧".into();
        }
        if t.contains("港") || t.contains("台") || a.contains("香港") || a.contains("台湾") {
            return "港台剧".into();
        }
        if t.contains("泰") || a.contains("泰国") {
            return "泰剧".into();
        }
        return "其他剧集".into();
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
        return "其他综艺".into();
    }
    if t.contains("动画电影") || t.contains("动画片") || t.contains("剧场版") {
        return "动画电影".into();
    }
    for m in ["动作片", "科幻片", "喜剧片", "爱情片", "悬疑片", "恐怖片", "战争片", "剧情片", "纪录片", "记录片"] {
        if t.contains(m) {
            return if m == "记录片" { "纪录片".into() } else { m.into() };
        }
    }
    if a.contains("中国") || a.contains("大陆") || a.contains("香港") || a.contains("台湾") {
        return "华语电影".into();
    }
    "其他电影".into()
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

type ParsedVodGroup=(String,Vec<(String,String)>);
fn parse_vod_entry(v: &Value, src: &VodSourceConfig, filter_low_quality: bool) -> Result<Option<(ParsedVodRaw,Vec<ParsedVodGroup>)>, bool> {
    let raw_title = v
        .get("vod_name")
        .and_then(|x| x.as_str())
        .unwrap_or("");
    let title_cleaned: String = raw_title
        .chars()
        .filter(|&c| !matches!(c, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}'))
        .collect();
    let title = title_cleaned.trim();
    if title.is_empty() {
        return Ok(None);
    }
    let type_name = v
        .get("type_name")
        .and_then(|x| x.as_str())
        .unwrap_or("");
    let cls_raw = v.get("vod_class").and_then(|x| x.as_str()).unwrap_or("");
    let remarks = v
        .get("vod_remarks")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if is_blocked_category(type_name, title) || is_ai_or_comic_short(type_name, cls_raw, title, &remarks) {
        // Explicit AI taxonomy, AIGC tags, and dynamic comic shorts stay out of mainstream catalogs
        // (especially 「国漫」) so AI short drama remains isolated in its dedicated section.
        return Err(true); // filtered
    }

    if filter_low_quality && is_low_quality_release(&remarks, title) {
        return Err(true); // low quality rejected
    }

    let play_from = v.get("vod_play_from").and_then(|x| x.as_str()).unwrap_or("");
    let play_url = v.get("vod_play_url").and_then(|x| x.as_str()).unwrap_or("");
    let mut groups = parse_all_direct_play_groups(play_from, play_url).into_iter();
    let Some((group_tag,episodes))=groups.next() else {return Err(true);};
    let remaining_groups=groups.collect::<Vec<_>>();
    let Some(kind) = infer_kind_rich(type_name, title, &remarks, cls_raw, episodes.len()) else {
        return Err(true);
    };

    let poster_url = v
        .get("vod_pic")
        .and_then(|x| x.as_str())
        .and_then(normalize_valid_poster_url);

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

    let cast: Vec<String> = v
        .get("vod_actor")
        .and_then(|x| x.as_str())
        .map(|s| {
            s.split(|c| c == ',' || c == '/' || c == '、')
                .map(str::trim)
                .filter(|x| {
                    !x.is_empty()
                        && !matches!(*x, "未知" | "内详" | "暂无" | "无" | "不详" | "N/A" | "-")
                })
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
    let refined_kind = refine_kind_with_metadata(
        kind,
        type_name,
        title,
        cls_raw,
        &overview,
        &cast,
        episodes.len(),
    );
    let effective_type_name = if refined_kind != kind { "" } else { type_name };
    let kind = refined_kind;
    let area = Some(normalize_region(area_raw, effective_type_name));
    let sub_category = normalize_sub_category(effective_type_name, area_raw, kind);
    let year = parse_year(v);
    let has_douban_id = v
        .get("vod_douban_id")
        .and_then(|x| x.as_u64().or_else(|| x.as_str()?.trim().parse::<u64>().ok()))
        .is_some_and(|id| id > 0);
    if is_unverified_micro_ai_anime(
        kind,
        &sub_category,
        cls_raw,
        title,
        year.as_deref(),
        episodes.len(),
        has_douban_id,
        !cast.is_empty(),
    ) {
        return Err(true);
    }
    let hits = v
        .get("vod_hits")
        .and_then(|x| {
            x.as_u64()
                .or_else(|| x.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
        })
        .unwrap_or(0).min(u32::MAX as u64) as u32;

    let quality = infer_quality_badge(&remarks, &src.name);

    let provider_item_id=v.get("vod_id").and_then(|id|id.as_str().map(str::to_string).or_else(||id.as_u64().map(|n|n.to_string())))
        .filter(|id|!id.trim().is_empty()&&id.len()<=128&&!id.chars().any(char::is_control));
    Ok(Some((ParsedVodRaw {
        provider_item_id: provider_item_id.clone(),
        kind,
        sub_category,
        area,
        hits,
        title: title.to_string(),
        sub_title,
        year,
        rating: parse_rating(v),
        overview,
        genres,
        poster_url,
        cast,
        director,
        remarks: remarks.clone(),
        line: VodLineEpisodes {
            source_id: provider_item_id.as_deref().map(|id|format!("{}:r{}",src.id,identity_hash(&[id]))).unwrap_or_else(||src.id.clone()),
            source_name: src.name.clone(),
            ad_free: src.ad_free,
            priority: src.priority,
            quality,
            remarks,
            latency_ms: src.last_latency_ms,
            group_tag,
            episodes,
        },
    },remaining_groups)))
}

fn parse_vod_entry_multi(
    v: &Value,
    src: &VodSourceConfig,
    filter_low_quality: bool,
    measured_latency: Option<u32>,
) -> Result<Vec<ParsedVodRaw>, bool> {
    let (mut base,remaining_groups) = match parse_vod_entry(v, src, filter_low_quality)? {
        Some(p) => p,
        None => return Ok(Vec::new()),
    };
    if measured_latency.is_some() {
        base.line.latency_ms = measured_latency;
    }
    if remaining_groups.is_empty(){return Ok(vec![base]);}
    let mut out=Vec::with_capacity(1+remaining_groups.len());
    out.push(base.clone());
    for (idx, (tag, eps)) in remaining_groups.into_iter().enumerate() {
        let mut alt = base.clone();
        alt.line.source_id = format!("{}:g{}", base.line.source_id, idx + 2);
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
    if !src.enabled || !is_maccms_source(src) {
        return (Vec::new(), 0, None, None);
    }
    let sep = if src.api_url.contains('?') { "&" } else { "?" };
    let url = format!("{}{sep}{params}", src.api_url);
    let t0 = Instant::now();
    let resp = match http
        .get(&url)
        .header(reqwest::header::USER_AGENT, UA)
        .timeout(Duration::from_millis(4500))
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
    let q_up = line.quality.to_ascii_uppercase();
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
        match direct_vod_url_format(first_url){
            Some("hls")=>score+=40,Some("mp4")=>score+=35,_=>{}
        }
    }
    if line.group_tag.is_empty() {
        score += 25;
    }

    // 5. Measured latency + live runtime health memory (EMA latency + wins/fails)
    let base_source_id = vod_line_base_id(&line.source_id);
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
    // Precompute each score once instead of repeatedly allocating strings in
    // comparisons. Add deterministic identity tie-breaks, independent of arrival.
    lines.sort_by_cached_key(|line| (
        std::cmp::Reverse(score_vod_line(line,max_eps,health)),
        std::cmp::Reverse(line.episodes.len()),line.priority,
        line.source_id.clone(),line.group_tag.clone(),
        line.episodes.first().map(|(_,u)|u.clone()).unwrap_or_default(),
    ));
}

/// Merges newly discovered lines into an existing `AggregatedVodItem`, deduplicating by URL/source and re-ranking.
pub fn merge_lines_into_agg(
    agg: &mut AggregatedVodItem,
    incoming: Vec<VodLineEpisodes>,
    health: &HashMap<String, SourceHealthRecord>,
) {

    for line in incoming {
        if line.episodes.is_empty(){continue;}
        if let Some(current)=agg.lines.iter_mut().find(|x|x.source_id==line.source_id){
            if line.episodes==current.episodes{continue;}
            // Only use an incoming roster to expand a source's own stable
            // provider-record line. Never infer omitted positions.
            if line.episodes.len()>=current.episodes.len() {*current=line;}
        }else{agg.lines.push(line);}
    }


    rank_vod_lines(&mut agg.lines, health);
    let line_cnt = agg.lines.len();
    if let Some(best) = agg.lines.first() {
        agg.card.source_label = if line_cnt > 1 {
            format!("已优选聚合 {} 条线路", line_cnt)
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
pub fn dedup_and_merge(mut raw_items: Vec<ParsedVodRaw>) -> Vec<AggregatedVodItem> {
    // Phase 1: Deterministic cross-kind consensus voting across episodic items sharing
    // (normalize_dedup_title, identity_year) so minority dirty-source misclassifications
    // converge onto the consensus kind before grouping by `vod_work_id`.
    // Deduplicate votes per (cluster_key, base_source_id, kind) taking max weight so a
    // single dirty multi-line source cannot outvote multiple clean sources.
    const EPISODIC_KINDS: [&str; 3] = ["series", "anime", "variety"];
    let mut per_source_votes: HashMap<((String, Option<String>), String, usize), u32> =
        HashMap::new();
    for raw in &raw_items {
        let slot = match raw.kind {
            "series" => 0,
            "anime" => 1,
            "variety" => 2,
            _ => continue,
        };
        let norm = normalize_dedup_title(&raw.title);
        if norm.is_empty() {
            continue;
        }
        let year_key = identity_year(raw.year.as_deref()).map(ToString::to_string);
        let base_source_id = vod_line_base_id(&raw.line.source_id).to_string();
        let weight = 10u32
            + if raw.line.ad_free { 4 } else { 0 }
            + if raw.line.priority <= 10 { 3 } else { 0 }
            + if !raw.cast.is_empty() { 2 } else { 0 }
            + if !raw.overview.is_empty() { 1 } else { 0 };
        let entry = per_source_votes
            .entry(((norm, year_key), base_source_id, slot))
            .or_insert(0);
        if weight > *entry {
            *entry = weight;
        }
    }
    let mut kind_votes: HashMap<(String, Option<String>), [u32; 3]> = HashMap::new();
    for ((cluster_key, _base_source_id, slot), max_weight) in per_source_votes {
        kind_votes.entry(cluster_key).or_insert([0; 3])[slot] += max_weight;
    }
    let mut consensus_winners: HashMap<(String, Option<String>), &'static str> = HashMap::new();
    for (k, counts) in kind_votes {
        if counts.iter().filter(|&&c| c > 0).count() < 2 {
            continue;
        }
        let mut ranked = [(counts[0], 0usize), (counts[1], 1usize), (counts[2], 2usize)];
        ranked.sort_by(|a, b| b.0.cmp(&a.0));
        if ranked[0].0 > ranked[1].0 {
            consensus_winners.insert(k, EPISODIC_KINDS[ranked[0].1]);
        }
    }
    if !consensus_winners.is_empty() {
        for raw in &mut raw_items {
            if !matches!(raw.kind, "series" | "anime" | "variety") {
                continue;
            }
            let norm = normalize_dedup_title(&raw.title);
            if norm.is_empty() {
                continue;
            }
            let year_key = identity_year(raw.year.as_deref()).map(ToString::to_string);
            if let Some(&winner) = consensus_winners.get(&(norm, year_key)) {
                if raw.kind != winner {
                    raw.kind = winner;
                    raw.sub_category =
                        normalize_sub_category("", raw.area.as_deref().unwrap_or(""), winner);
                }
            }
        }
    }

    // Phase 2: Build a deterministic single-year index `(kind, norm_title) -> Some(canonical_dated_id)`
    // so stations that omitted `vod_year` cleanly merge into the unambiguous dated work instead of
    // fracturing into isolated single-line `:p<hash>` duplicate cards. When 2+ distinct years exist
    // for the same `(kind, norm_title)` (e.g. remakes), value becomes `None` so they never collide.
    let mut dated_unique: HashMap<(&str, String), Option<String>> = HashMap::new();
    for raw in &raw_items {
        if identity_year(raw.year.as_deref()).is_none() {
            continue;
        }
        let norm = normalize_dedup_title(&raw.title);
        if norm.is_empty() {
            continue;
        }
        let wid = vod_work_id(raw);
        dated_unique
            .entry((raw.kind, norm))
            .and_modify(|slot| {
                if slot.as_deref() != Some(wid.as_str()) {
                    *slot = None;
                }
            })
            .or_insert(Some(wid));
    }

    let mut grouped: HashMap<String, AggregatedVodItem> = HashMap::new();
    let mut order: Vec<String> = Vec::new();

    for raw in raw_items {

        let kind_bucket = raw.kind;
        let stable_id = if identity_year(raw.year.as_deref()).is_none() {
            let norm = normalize_dedup_title(&raw.title);
            dated_unique
                .get(&(raw.kind, norm))
                .and_then(|v| v.clone())
                .unwrap_or_else(|| vod_work_id(&raw))
        } else {
            vod_work_id(&raw)
        };
        let key=stable_id.clone();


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
            if let Some(line)=existing.lines.iter_mut().find(|l|l.source_id==raw.line.source_id){
                // Deterministic repeated same-provider records: prefer a fuller
                // list; tie by exact roster rather than network arrival.
                if raw.line.episodes.len()>line.episodes.len()||
                    (raw.line.episodes.len()==line.episodes.len()&&raw.line.episodes<line.episodes){
                    *line=raw.line;
                }
            }else{existing.lines.push(raw.line);}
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
                source_label: format!("{} · 1 条线路", raw.line.source_name),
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
                format!("已合并 {} 条线路", line_cnt)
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


fn detail_stream(line:&VodLineEpisodes,url:&str,id:String)->WebPlayableStream {
    let format=direct_vod_url_format(url).unwrap_or("unknown");
    let tag=if line.group_tag.is_empty(){String::new()}else{format!("({})",line.group_tag)};
    WebPlayableStream{
        id,label:format!("{}{}",line.source_name,tag),
        quality:line.quality.clone(),format:format.into(),url:url.to_owned(),
        specs:vec![line.quality.clone()],bitrate_label:"来源标称，待实际播放验证".into(),source_kind:"vod".into(),
        note:if format=="unknown"{format!("{} · 媒体格式待验证",line.source_name)}else{line.remarks.clone()},
    }
}
/// Explicit episode labels are joined by canonical verified season/episode number.
/// Unparseable/special labels stay source-scoped. No Nth-entry fallback is allowed.
pub fn build_vod_detail_parts(agg: &AggregatedVodItem) -> (Vec<WebEpisode>, Vec<WebPlayableStream>) {
    if agg.lines.is_empty(){return (Vec::new(),Vec::new());}
    if agg.card.kind=="movie" && agg.lines.iter().all(|l|l.episodes.len()<=1) {
        let streams=agg.lines.iter().filter_map(|line|line.episodes.first().map(|(_,url)|
            detail_stream(line,url,line.source_id.clone()))).collect();
        return (Vec::new(),streams);
    }
    use crate::episode_identity::{anchored_episode,EpisodeNumber};
    let mut numeric:BTreeMap<EpisodeNumber,Vec<WebPlayableStream>>=BTreeMap::new();
    let mut specials:BTreeMap<String,(String,Vec<WebPlayableStream>)>=BTreeMap::new();
    for line in &agg.lines {
        let mut local_numeric:BTreeMap<EpisodeNumber,Option<&str>>=BTreeMap::new();
        let mut local_special:BTreeMap<&str,Option<&str>>=BTreeMap::new();
        for (label,url) in &line.episodes {
            let label=label.trim();
            if label.is_empty()||label.len()>256||label.chars().any(char::is_control){continue;}
            if let Some(key)=anchored_episode(label){
                let row=local_numeric.entry(key).or_insert(Some(url));
                if *row!=Some(url){*row=None;}
            }else{
                let row=local_special.entry(label).or_insert(Some(url));
                if *row!=Some(url){*row=None;}
            }
        }
        for (num,url) in local_numeric.into_iter().filter_map(|(n,u)|u.map(|u|(n,u))) {
            let id=format!("{}:ep:s{}e{}",line.source_id,num.season,num.episode);
            numeric.entry(num).or_default().push(detail_stream(line,url,id));
        }
        for (label,url) in local_special.into_iter().filter_map(|(l,u)|u.map(|u|(l,u))) {
            let key=identity_hash(&[&line.source_id,label]);
            specials.entry(key.clone()).or_insert_with(||(label.to_owned(),Vec::new())).1
                .push(detail_stream(line,url,format!("{}:ep:p{}",line.source_id,key)));
        }
    }
    let mut episodes=Vec::with_capacity(numeric.len()+specials.len());
    for (num,streams) in numeric {
        let id=if num.season==1{format!("{}:ep:{}",agg.card.id,num.episode)}
            else{format!("{}:ep:s{}e{}",agg.card.id,num.season,num.episode)};
        let title=if num.season==1{format!("第{}集",num.episode)}else{format!("第{}季 第{}集",num.season,num.episode)};
        episodes.push(WebEpisode{id,season:num.season,episode:num.episode,title,overview:String::new(),
            thumbnail:agg.card.poster_url.clone(),released:agg.card.year.clone(),streams});
    }
    for (key,(title,streams)) in specials {
        episodes.push(WebEpisode{id:format!("{}:ep:p{}",agg.card.id,key),season:0,episode:0,title,overview:String::new(),
            thumbnail:agg.card.poster_url.clone(),released:agg.card.year.clone(),streams});
    }
    // A series detail's top-level fallback must refer to the first actual
    // canonical row, not each provider's first (which may be episode 2 or 3).
    let streams=episodes.first().map(|e|e.streams.clone()).unwrap_or_default();
    (episodes,streams)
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
    let mut set = tokio::task::JoinSet::new();
    for url in mirrors {
        let client = http.clone();
        set.spawn(async move {
            match client
                .get(url)
                .header(reqwest::header::USER_AGENT, UA)
                .timeout(Duration::from_secs(7))
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => match resp.json::<Value>().await {
                    Ok(v) if v.get("data").and_then(|x| x.as_array()).is_some() => Ok(v),
                    Ok(_) => Err("ziyuanzhan 返回格式异常".to_string()),
                    Err(e) => Err(format!("解析 ziyuanzhan 数据失败: {e}")),
                },
                Ok(resp) => Err(format!("ziyuanzhan 镜像返回 HTTP {}", resp.status().as_u16())),
                Err(e) => Err(format!("无法连接 ziyuanzhan 监测源: {e}")),
            }
        });
    }
    let mut val_opt: Option<Value> = None;
    let mut last_err = String::from("无法连接 ziyuanzhan 监测源");
    while let Some(joined) = set.join_next().await {
        match joined {
            Ok(Ok(v)) => {
                val_opt = Some(v);
                set.abort_all();
                break;
            }
            Ok(Err(e)) => last_err = e,
            Err(e) => last_err = format!("ziyuanzhan 并发任务异常: {e}"),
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

    // Strict adult/NSFW blocklist only — let all clean online mainstream cinema stations sync freely!
    let blocked_names = [
        "麻豆", "成人", "福利", "伦理", "色", "18", "AV", "JKUN", "155", "奶香", "玉兔", "森林",
        "鲨鱼", "辣椒", "乐播", "番号", "精品", "大奶", "桃花", "杏吧", "奥斯卡", "小鸡", "黑料",
        "番茄", "艾旦", "鸡坤", "探探", "花魁", "百花", "大地", "老鸭", "黄瓜", "丝袜", "无码",
        "有码", "人妻", "少妇", "熟女", "自拍", "三级", "情色", "里番", "大X子", "传媒", "草榴",
        "色猫", "淫", "骚", "裸",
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
        if blocked_names.iter().any(|b| name.contains(b) || api.to_ascii_lowercase().contains(&b.to_ascii_lowercase())) {
            continue;
        }
        if is_deprecated_dead_vod_source("", api) {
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
        if added.len() >= 60 {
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
    fn declared_extensionless_maccms_lines_require_registration_probe(){
        assert_eq!(maccms_playback_candidate_format("vendorM3U8","https://fixture.example/media/opaque?sig=test"),Some("unknown"));
        assert_eq!(maccms_playback_candidate_format("vendorMP4","https://fixture.example/video/42"),Some("unknown"));
        assert_eq!(maccms_playback_candidate_format("","https://fixture.example/media/a.m3u8?sig=test"),Some("hls"));
        assert_eq!(maccms_playback_candidate_format("","https://fixture.example/media/a.MP4?sig=test"),Some("mp4"));
        for (group,url) in [
            ("iframe","https://fixture.example/watch/42"),
            ("","https://fixture.example/media/opaque?sig=a.m3u8"),
            ("m3u8","https://fixture.example/watch.html"),
            ("mp4","https://fixture.example/watch.php"),
            ("hls","https://fixture.example/"),
            ("m3u8","https://fixture.example/video/a.svg"),
            ("mp4","file:///fixture/42"),
            ("m3u8","https://user:pass@fixture.example/media/42"),
        ]{assert_eq!(maccms_playback_candidate_format(group,url),None,"{group} {url}");}
        let groups=parse_all_direct_play_groups("vendorM3U8$$$iframe","第1集$https://fixture.example/media/opaque$$$第1集$https://fixture.example/watch/42");
        assert_eq!(groups.len(),1);assert_eq!(groups[0].1.len(),1);
        assert_eq!(direct_vod_url_format(&groups[0].1[0].1),None);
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
    fn multi_signal_kind_and_unbiased_sub_category_fallbacks() {
        assert_eq!(infer_kind("国漫"), Some("anime"));
        assert_eq!(infer_kind_rich("热播精选", "三体", "更新至12集", "科幻", 12), Some("series"));
        assert_eq!(infer_kind_rich("", "葬送的芙莉莲", "全28集", "动漫,奇幻", 28), Some("anime"));
        assert_eq!(infer_kind_rich("动画电影", "铃芽之旅", "HD1080P", "动画", 1), Some("movie"));
        assert_eq!(normalize_sub_category("动画电影", "日本", "movie"), "动画电影");
        assert_eq!(normalize_sub_category("热门短剧", "中国大陆", "series"), "短剧");
        assert_eq!(normalize_sub_category("番剧", "", "anime"), "其他动漫");
        assert_eq!(normalize_sub_category("连续剧", "", "series"), "其他剧集");
        assert_eq!(normalize_sub_category("精选", "", "movie"), "其他电影");
    }

    #[test]
    fn filters_ai_and_dynamic_comic_out_of_guoman_and_rejects_placeholder_posters() {
        assert!(is_ai_or_comic_short("国产动漫", "AI漫剧,玄幻", "修仙记", "更新至第12集"));
        assert!(is_ai_or_comic_short("中国动漫", "冒险,热血", "从哥布林到哥布林神 动态漫画", "第94集"));
        assert!(is_ai_or_comic_short("国产动漫", "动画", "暴富系统：我有999个新马甲动态漫", "更新至第281集"));
        assert!(is_ai_or_comic_short("国产动漫", "AIGC,科幻", "星河纪元", "全10集"));
        assert!(!is_ai_or_comic_short("中国动漫", "东方玄幻,中国动漫", "遮天", "更新至第150集"));
        assert!(!is_ai_or_comic_short("中国动漫", "中国动漫", "一念永恒 完结季", "第52集"));
        assert!(!is_ai_or_comic_short("科幻片", "科幻,剧情", "人工智能", "HD"));
        assert_eq!(normalize_valid_poster_url("//img.example.com/p.jpg").as_deref(), Some("https://img.example.com/p.jpg"));
        assert!(normalize_valid_poster_url("https://img.example.com/static/images/nopic.gif").is_none());
        assert!(normalize_valid_poster_url("https://img.example.com/mac_default.jpg").is_none());
        assert!(normalize_valid_poster_url("https://img.example.com/icon.svg").is_none());
        assert!(normalize_valid_poster_url("https://hongniuzyimage.com/cover/eabe8e1fe6add3ddf6d65b6df954b376").is_some());
        // Unverified high-velocity AI漫剧 / micro-anime inside 国漫 must be excluded while real donghua stays.
        assert!(is_unverified_micro_ai_anime("anime", "国漫", "玄幻,冒险,逆袭,中国动漫", "苍绝剑尊", Some("2026"), 272, false, false));
        assert!(is_unverified_micro_ai_anime("anime", "国漫", "系统,热血,逆袭,中国动漫", "高危禁药我却越喝越强", Some("2026"), 78, false, false));
        assert!(is_unverified_micro_ai_anime("anime", "国漫", "玄幻,重生,系统,逆袭", "太玄胎珠传", Some("2026"), 1638, false, false));
        assert!(!is_unverified_micro_ai_anime("anime", "国漫", "动漫,中国动漫", "遮天", Some("2023"), 196, false, false));
        assert!(!is_unverified_micro_ai_anime("anime", "国漫", "东方玄幻,中国动漫", "一念永恒 完结季", Some("2026"), 26, false, false));
        assert!(!is_unverified_micro_ai_anime("anime", "国漫", "动画,中国动漫", "武神主宰", Some("2020"), 722, true, true));
        assert!(!is_unverified_micro_ai_anime("anime", "国漫", "动作,动画,奇幻", "炼气十万年", Some("2023"), 407, true, false));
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

    #[test]
    fn live_action_mislabeled_as_anime_is_corrected_and_consensus_wins() {
        let drama_cast: Vec<String> = ["张若昀", "李沁", "陈道明", "吴刚"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(
            refine_kind_with_metadata(
                "anime",
                "国产动漫",
                "庆余年",
                "国产剧,古装,剧情",
                "该剧讲述了身世神秘的少年范闲历练成长的故事，由张若昀、李沁领衔主演。",
                &drama_cast,
                46,
            ),
            "series"
        );
        // Real donghua must stay anime.
        let va_cast: Vec<String> = ["徐翔", "赵乾景", "吴磊", "张琦"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(
            refine_kind_with_metadata(
                "anime",
                "国产动漫",
                "遮天",
                "东方玄幻,中国动漫",
                "冰冷与黑暗并存的宇宙深处，九龙拉棺启程。本动画改编自辰东同名小说，原力动画制作。",
                &va_cast,
                150,
            ),
            "anime"
        );
        // Variety show leaked into anime must become variety.
        assert_eq!(
            refine_kind_with_metadata(
                "anime",
                "国产动漫",
                "奔跑吧",
                "真人秀",
                "大型户外竞技真人秀节目",
                &drama_cast,
                12,
            ),
            "variety"
        );

        // Phase 1 consensus voting: 2 国产剧 + 1 dirty 国产动漫 -> 1 merged series card with 3 lines.
        let mk_src = |id: &str, name: &str, ad_free: bool, priority: u8| VodSourceConfig {
            id: id.into(),
            name: name.into(),
            api_url: "https://example.invalid/vod".into(),
            enabled: true,
            ad_free,
            priority,
            last_latency_ms: Some(120),
            status: "在线".into(),
        };
        let s1 = mk_src("vod:clean1", "源1", true, 5);
        let s2 = mk_src("vod:clean2", "源2", true, 8);
        let s3 = mk_src("vod:dirty3", "脏源3", false, 20);
        let item1 = serde_json::json!({
            "vod_id": "101",
            "vod_name": "庆余年",
            "vod_year": "2019",
            "vod_area": "中国大陆",
            "type_name": "国产剧",
            "vod_class": "古装,剧情",
            "vod_actor": "张若昀,李沁",
            "vod_content": "少年范闲成长记",
            "vod_remarks": "全46集",
            "vod_play_from": "m3u8",
            "vod_play_url": "第01集$https://example.invalid/s1/1.m3u8#第02集$https://example.invalid/s1/2.m3u8"
        });
        let item2 = serde_json::json!({
            "vod_id": "202",
            "vod_name": "庆余年",
            "vod_year": "2019",
            "vod_area": "中国大陆",
            "type_name": "国产剧",
            "vod_class": "古装",
            "vod_actor": "张若昀,陈道明",
            "vod_content": "权谋古装传奇",
            "vod_remarks": "全46集",
            "vod_play_from": "m3u8",
            "vod_play_url": "第01集$https://example.invalid/s2/1.m3u8#第02集$https://example.invalid/s2/2.m3u8"
        });
        // Dirty item without strong drama metadata so it still parses as anime initially,
        // exercising Phase 1 consensus voting in dedup_and_merge.
        let item3 = serde_json::json!({
            "vod_id": "303",
            "vod_name": "庆余年",
            "vod_year": "2019",
            "vod_area": "中国大陆",
            "type_name": "国产动漫",
            "vod_class": "古装",
            "vod_actor": "",
            "vod_content": "少年成长故事",
            "vod_remarks": "全46集",
            "vod_play_from": "m3u8",
            "vod_play_url": "第01集$https://example.invalid/s3/1.m3u8#第02集$https://example.invalid/s3/2.m3u8"
        });
        let mut raws = Vec::new();
        raws.extend(parse_vod_entry_multi(&item1, &s1, false, Some(100)).unwrap());
        raws.extend(parse_vod_entry_multi(&item2, &s2, false, Some(110)).unwrap());
        raws.extend(parse_vod_entry_multi(&item3, &s3, false, Some(120)).unwrap());
        assert_eq!(raws[2].kind, "anime");

        let merged = dedup_and_merge(raws);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].card.kind, "series");
        assert_eq!(merged[0].card.sub_category.as_deref(), Some("国产剧"));
        assert_eq!(merged[0].lines.len(), 3);

        // Regression: genuine anime with >=4 voice actors + "家庭"/"都市"/"该剧讲述" in synopsis
        // + "动漫,动画" in vod_class must remain "anime".
        let spy_va: Vec<String> = ["江口拓也", "种崎敦美", "早见沙织", "松田健一郎", "吉野裕行"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(
            refine_kind_with_metadata(
                "anime",
                "日本动漫",
                "间谍过家家",
                "动漫,动画,喜剧",
                "为了执行秘密任务，代号黄昏的顶尖间谍组建了一个临时家庭，开启鸡飞狗跳的家庭日常。",
                &spy_va,
                25,
            ),
            "anime"
        );
        assert_eq!(
            refine_kind_with_metadata(
                "anime",
                "国产动漫",
                "时光代理人",
                "中国动漫,动画,悬疑",
                "该剧讲述了在繁华都市角落的照相馆里，程小时与陆光联手进入照片委托的奇幻故事。",
                &spy_va,
                12,
            ),
            "anime"
        );
        // Mislabeled live-action drama with strong drama tag + 领衔主演 still becomes series.
        assert_eq!(
            refine_kind_with_metadata(
                "anime",
                "国产动漫",
                "庆余年",
                "古装剧,权谋",
                "由张若昀、李沁领衔主演的权谋传奇。",
                &drama_cast,
                46,
            ),
            "series"
        );

        // Consensus per-source dedup: 1 dirty multi-line source (4 lines across play groups &
        // duplicate provider records, which without dedup would score 4*11=44 > 2*20=40) vs 2
        // clean single-line sources must still resolve to "series".
        let dirty_multi = serde_json::json!({
            "vod_id": "404",
            "vod_name": "庆余年",
            "vod_year": "2019",
            "vod_area": "中国大陆",
            "type_name": "国产动漫",
            "vod_class": "古装",
            "vod_actor": "",
            "vod_content": "少年成长故事",
            "vod_remarks": "全46集",
            "vod_play_from": "line1$$$line2$$$line3",
            "vod_play_url": "第01集$https://example.invalid/d1/1.m3u8$$$第01集$https://example.invalid/d2/1.m3u8$$$第01集$https://example.invalid/d3/1.m3u8"
        });
        let dirty_dup = serde_json::json!({
            "vod_id": "405",
            "vod_name": "庆余年",
            "vod_year": "2019",
            "vod_area": "中国大陆",
            "type_name": "国产动漫",
            "vod_class": "古装",
            "vod_actor": "",
            "vod_content": "少年成长故事",
            "vod_remarks": "全46集",
            "vod_play_from": "line4",
            "vod_play_url": "第01集$https://example.invalid/d4/1.m3u8"
        });
        let mut raws_multi = Vec::new();
        raws_multi.extend(parse_vod_entry_multi(&item1, &s1, false, Some(100)).unwrap());
        raws_multi.extend(parse_vod_entry_multi(&item2, &s2, false, Some(110)).unwrap());
        let mut dirty_rows = parse_vod_entry_multi(&dirty_multi, &s3, false, Some(120)).unwrap();
        dirty_rows.extend(parse_vod_entry_multi(&dirty_dup, &s3, false, Some(125)).unwrap());
        assert_eq!(dirty_rows.len(), 4);
        assert!(dirty_rows.iter().all(|r| r.kind == "anime"));
        raws_multi.extend(dirty_rows);

        let merged_multi = dedup_and_merge(raws_multi);
        assert_eq!(merged_multi.len(), 1);
        assert_eq!(merged_multi[0].card.kind, "series");
        assert_eq!(merged_multi[0].lines.len(), 6);
    }

    #[test]
    fn dedup_and_merge_unifies_yearless_station_with_single_dated_work_without_merging_remakes() {
        let mk_src = |id: &str, name: &str, prio: u8| VodSourceConfig {
            id: id.into(),
            name: name.into(),
            api_url: format!("https://{name}.example/api.php/provide/vod/"),
            enabled: true,
            ad_free: true,
            priority: prio,
            last_latency_ms: Some(100),
            status: "在线".into(),
        };
        let s1 = mk_src("vod:s1", "站一", 1);
        let s2 = mk_src("vod:s2", "站二", 2);
        let s3 = mk_src("vod:s3", "站三", 3);
        let dated = serde_json::json!({
            "vod_id": "10", "vod_name": "沙丘2", "vod_year": "2024", "type_name": "科幻片",
            "vod_remarks": "4K", "vod_play_from": "ikm3u8",
            "vod_play_url": "正片$https://cdn1.example/dune2.m3u8"
        });
        let yearless = serde_json::json!({
            "vod_id": "20", "vod_name": "沙丘2", "vod_year": "", "type_name": "科幻片",
            "vod_remarks": "4K", "vod_play_from": "mtm3u8",
            "vod_play_url": "正片$https://cdn2.example/dune2.m3u8"
        });
        let mut raws = Vec::new();
        raws.extend(parse_vod_entry_multi(&dated, &s1, true, Some(100)).unwrap());
        raws.extend(parse_vod_entry_multi(&yearless, &s2, true, Some(110)).unwrap());
        let merged = dedup_and_merge(raws);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].card.id, "vod:movie:沙丘2:y2024");
        assert_eq!(merged[0].lines.len(), 2);

        // Two distinct years (remakes) + a yearless item: never merge the two remakes or guess wrong year!
        let remake_old = serde_json::json!({
            "vod_id": "31", "vod_name": "沙丘", "vod_year": "1984", "type_name": "科幻片",
            "vod_remarks": "HD", "vod_play_from": "ikm3u8",
            "vod_play_url": "正片$https://cdn1.example/dune1984.m3u8"
        });
        let remake_new = serde_json::json!({
            "vod_id": "32", "vod_name": "沙丘", "vod_year": "2021", "type_name": "科幻片",
            "vod_remarks": "4K", "vod_play_from": "mtm3u8",
            "vod_play_url": "正片$https://cdn2.example/dune2021.m3u8"
        });
        let remake_yearless = serde_json::json!({
            "vod_id": "33", "vod_name": "沙丘", "vod_year": "", "type_name": "科幻片",
            "vod_remarks": "HD", "vod_play_from": "hnm3u8",
            "vod_play_url": "正片$https://cdn3.example/dune_unk.m3u8"
        });
        let mut raws2 = Vec::new();
        raws2.extend(parse_vod_entry_multi(&remake_old, &s1, true, Some(100)).unwrap());
        raws2.extend(parse_vod_entry_multi(&remake_new, &s2, true, Some(100)).unwrap());
        raws2.extend(parse_vod_entry_multi(&remake_yearless, &s3, true, Some(100)).unwrap());
        let merged2 = dedup_and_merge(raws2);
        assert_eq!(merged2.len(), 3);
    }

    #[test]
    fn maccms_format_accepts_mkv_webm_and_4k_groups() {
        assert_eq!(maccms_playback_candidate_format("", "https://cdn.example/movie.mkv"), Some("mp4"));
        assert_eq!(maccms_playback_candidate_format("", "https://cdn.example/movie.webm"), Some("mp4"));
        assert_eq!(maccms_playback_candidate_format("vip4k", "https://cdn.example/stream/999"), Some("unknown"));
        assert_eq!(maccms_playback_candidate_format("uhd", "https://cdn.example/stream/999"), Some("unknown"));
        assert_eq!(maccms_playback_candidate_format("vip4k", "https://cdn.example/share/999"), None);
    }
}

#[cfg(test)] mod quality_cases { use super::*; include!("vod_quality_tests.rs"); }
