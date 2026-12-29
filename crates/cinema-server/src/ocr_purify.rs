//! Native Windows WinRT OCR semantic gambling/sponsor watermark detector.
//!
//! Runs zero-false-positive semantic classification over WinRT OCR bounding boxes so Pass 0
//! erases ONLY confirmed gambling/betting/sponsor URL ads and leaves real video content
//! (anime titles, calligraphy, credits, normal dialogue subtitles) 100% untouched.

use base64::Engine as _;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use std::time::Instant;

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
pub struct OcrProbeRequest {
    pub image_b64: String,
    #[serde(default = "default_true")]
    pub protect_bottom_subtitles: bool,
    /// Optional `[x0, y0, x1, y1]` normalized crop for ultra-fast live box re-verification.
    #[serde(default)]
    pub crop: Option<[f32; 4]>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OcrAdBox {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub score: i32,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct OcrProbeResponse {
    pub ok: bool,
    pub available: bool,
    pub engine: String,
    pub elapsed_ms: u64,
    pub is_ad: bool,
    pub boxes: Vec<OcrAdBox>,
    pub line_count: usize,
    /// True when OCR sees partial ad tokens / URL stubs / digits (prevents premature shutoff during re-verify).
    pub has_partial_ad_signal: bool,
    /// True ONLY when clean non-ad dialogue text appears in the bottom subtitle zone.
    pub has_clean_dialogue: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RawOcrLine {
    pub text: String,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

#[derive(Debug, Deserialize)]
pub struct ClassifyLinesRequest {
    pub lines: Vec<RawOcrLine>,
    #[serde(default = "default_true")]
    pub protect_bottom_subtitles: bool,
    #[serde(default)]
    pub engine: Option<String>,
}

const DOMAIN_SCORE: i32 = 65;
const TIER_S_SCORE: i32 = 65;
const TIER_A_SCORE: i32 = 24;
const BLOCK_CONFIRM_THRESHOLD: i32 = 55;
const BOTTOM_SUBTITLE_Y_THRESHOLD: f32 = 0.83;
const BOTTOM_SUBTITLE_SCORE_THRESHOLD: i32 = 95;

const TIER_S_PHRASES: &[&str] = &[
    "赞助发布",
    "赞助播出",
    "赞助提供",
    "本片由",
    "主营棋牌",
    "真人娱乐",
    "美女视讯",
    "真人视讯",
    "澳门新葡京",
    "澳门威尼斯",
    "开元棋牌",
    "注册送",
    "首存送",
    "充值送",
    "官方网址",
    "永久域名",
    "备用域名",
    "赌博",
    "博彩",
    "六合彩",
    "体育投注",
    "彩票投注",
    "电子游艺",
    "线上娱乐",
    "威尼斯人",
    "太阳城",
    "金沙娱乐",
    "新葡京",
    "云顶国际",
    "星空体育",
    "开云体育",
    "乐鱼体育",
    "华体会",
    "亚博体育",
    "博鱼",
    "半岛体育",
    "米乐",
    "爱游戏",
    "熊猫体育",
    "微信扫码",
    "加微信号",
    "加qq群",
    "诚招代理",
    "高薪兼职",
    "永久地址",
    "最新地址",
    "官方推荐",
    "信誉平台",
    "秒提现",
    "站长推荐",
    "赚钱平台",
    "香港六合彩",
    "澳门六合彩",
    "奥门六合彩",
    "体育棋牌",
    "真人棋牌",
    "抢庄牛牛",
    "麻将胡了",
    "棋牌电子",
    "电子百家乐",
    "防失联",
    "防走丢",
    "永久收藏",
    "记住域名",
    "收藏不迷路",
    "充多少送多少",
    "大额无忧",
    "信誉保障",
    "秒到账",
    "赏金女王",
    "冰球突破",
    "糖果派对",
    "pg电子",
    "pp电子",
    "ag视讯",
    "dg视讯",
    "wm视讯",
    "ng28",
    "江南体育",
    "皇冠体育",
    "必威体育",
    "万博体育",
    "永利皇宫",
    "美高梅",
    "新濠天地",
    "同城约",
    "导航站",
    "资源采集",
];

const TIER_A_TERMS: &[&str] = &[
    "棋牌",
    "捕鱼",
    "视讯",
    "真人",
    "体育",
    "电子",
    "主营",
    "赞助",
    "投注",
    "赔率",
    "提现",
    "首存",
    "彩金",
    "荷官",
    "百家乐",
    "德州扑克",
    "老虎机",
    "炸金花",
    "三公",
    "龙虎斗",
    "牛牛",
    "斗地主",
    "麻将",
    "电游",
    "竞猜",
    "返水",
    "网址",
    "域名",
    "官网",
    "下载app",
    "扫码",
    "彩票",
    "娱乐城",
    "棋牌室",
    "免费看",
    "资源站",
    "包赔",
    "开元",
    "葡京",
    "威尼斯",
    "太阳城",
    "金沙",
    "电报",
    "飞机号",
    "福利群",
];

const COMPANION_MARKERS: &[&str] = &[
    "主营", "注册", "客服", "官网", "代理", "备用", "永久", "网址", "域名", "赞助", "下载",
    "扫码", "提现", "彩金", "福利", "电报", "微信号", "qq", "vx", "tg",
];

fn dot_collapse_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)([a-z0-9-])\s*[.,。'·]\s*([a-z0-9])").unwrap())
}

/// Recover WinRT zh-Hans-CN OCR misreading `.c` in glowing fonts as `℃` (e.g. `69107 ℃ om` -> `69107.com`).
fn celsius_dot_c_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)([a-z0-9-])\s*℃\s*(om|0m|c|n|o|lub)([^a-z0-9]|$)").unwrap()
    })
}

/// Recover WinRT OCR dropping a tiny 2px `.` between a 4-8 digit gambling domain and unambiguous TLD (e.g. `69107Com` -> `69107.com`).
/// Deliberately excludes `cc` (e.g. `2000cc` engine displacement) to preserve zero false positives.
fn digit_dot_com_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(^|[^a-z0-9])([0-9]{4,8})(com|vip|bet|xyz)([^a-z0-9]|$)")
            .unwrap()
    })
}

fn partial_ad_digits_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:[0-9]{4,}|www\.|https?://|\.(?:com|cc|vip|net|tv|xyz|top|app|bet|win|me|org|co|club|cn|io|live))")
            .unwrap()
    })
}

fn domain_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:^|[^a-z0-9-])(?:(?:https?://)?(?:[a-z0-9-]+\.)*[a-z0-9][a-z0-9-]{1,}\.(?:com|cc|vip|net|tv|xyz|top|app|bet|win|me|org|co|club|info|la|tw|hk|cn|io|ws|live|pro|icu)|www\.[a-z0-9][a-z0-9-]{1,})(?:[^a-z0-9]|$)",
        )
        .unwrap()
    })
}

fn companion_url_digits_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:[0-9]{4,}\.[a-z]{2,}|[a-z0-9-]{2,}\.[a-z]{2,4}(?:/|$|[^a-z0-9]))")
            .unwrap()
    })
}

/// Normalize fullwidth ASCII (`！`..`～`) to halfwidth and lowercase ASCII letters.
fn normalize_ascii_and_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let c = match ch {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32((ch as u32) - 0xFEE0).unwrap_or(ch),
            '\u{3000}' => ' ',
            _ => ch,
        };
        for lc in c.to_lowercase() {
            out.push(lc);
        }
    }
    out
}

/// Collapse spaces around dots so OCR like `69107 . com` or `www . 69107 . com` matches `69107.com`,
/// recover `.c` misread as `℃` (`69107 ℃ om` -> `69107.com`), recover `0` misread as `o` in `.c0m`,
/// and recover dropped `.` in numeric gambling domains (`69107Com` -> `69107.com`).
fn normalize_dots(text: &str) -> String {
    let recovered = celsius_dot_c_regex().replace_all(text, "$1.c$2$3");
    let recovered = recovered.replace(".c0m", ".com").replace("。com", ".com");
    let recovered = digit_dot_com_regex().replace_all(&recovered, "$1$2.$3$4");
    let re = dot_collapse_regex();
    let pass1 = re.replace_all(&recovered, "$1.$2");
    re.replace_all(&pass1, "$1.$2").into_owned()
}

fn is_cjk_char(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF)
}

/// Analyzes raw OCR lines for partial ad signals (prevents premature shutoff during transient OCR noise)
/// and clean bottom dialogue subtitles (protects real subtitles when an ad ends).
pub fn analyze_line_signals(lines: &[RawOcrLine]) -> (bool, bool) {
    let mut has_partial_ad = false;
    let mut has_clean_dialogue = false;

    for line in lines {
        if line.x1 <= line.x0 || line.y1 <= line.y0 || line.text.trim().is_empty() {
            continue;
        }
        let s = score_line(line);
        let compact = strip_whitespace(&s.display_text);
        let partial_hit = s.score >= TIER_A_SCORE
            || s.has_domain
            || s.is_companion
            || partial_ad_digits_regex().is_match(&s.display_text)
            || partial_ad_digits_regex().is_match(&compact);
        if partial_hit {
            has_partial_ad = true;
            continue;
        }
        let cjk_count = compact.chars().filter(|&c| is_cjk_char(c)).count();
        let center_y = (line.y0 + line.y1) * 0.5;
        if center_y >= 0.72 && cjk_count >= 3 && s.score == 0 {
            has_clean_dialogue = true;
        }
    }

    (has_partial_ad, has_clean_dialogue)
}

/// Strip all whitespace so WinRT `zh-Hans-CN` spaced CJK output (`本 片 由`) matches phrases reliably.
fn strip_whitespace(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

#[derive(Debug, Clone)]
struct ScoredLine<'a> {
    line: &'a RawOcrLine,
    score: i32,
    has_domain: bool,
    is_companion: bool,
    display_text: String,
}

fn score_line(line: &RawOcrLine) -> ScoredLine<'_> {
    let lowered = normalize_ascii_and_case(&line.text);
    let dot_norm = normalize_dots(&lowered);
    let compact = strip_whitespace(&dot_norm);

    let mut score = 0i32;
    let has_domain = domain_regex().is_match(&dot_norm) || domain_regex().is_match(&compact);
    if has_domain {
        score += DOMAIN_SCORE;
    }

    for &phrase in TIER_S_PHRASES {
        if compact.contains(phrase) {
            score += TIER_S_SCORE;
        }
    }

    for &term in TIER_A_TERMS {
        if compact.contains(term) {
            score += TIER_A_SCORE;
        }
    }

    let is_companion = score == 0
        && (COMPANION_MARKERS.iter().any(|&m| compact.contains(m))
            || companion_url_digits_regex().is_match(&dot_norm));

    ScoredLine {
        line,
        score,
        has_domain,
        is_companion,
        display_text: dot_norm.trim().to_string(),
    }
}

struct AdBlock {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    sum_line_h: f32,
    line_count: usize,
    total_score: i32,
    max_line_score: i32,
    has_domain: bool,
    texts: Vec<String>,
}

impl AdBlock {
    fn from_line(s: &ScoredLine<'_>) -> Self {
        let h = (s.line.y1 - s.line.y0).max(0.005);
        Self {
            x0: s.line.x0,
            y0: s.line.y0,
            x1: s.line.x1,
            y1: s.line.y1,
            sum_line_h: h,
            line_count: 1,
            total_score: s.score,
            max_line_score: s.score,
            has_domain: s.has_domain,
            texts: vec![s.display_text.clone()],
        }
    }

    fn avg_line_h(&self) -> f32 {
        self.sum_line_h / (self.line_count.max(1) as f32)
    }

    fn merge(&mut self, s: &ScoredLine<'_>) {
        let h = (s.line.y1 - s.line.y0).max(0.005);
        self.x0 = self.x0.min(s.line.x0);
        self.y0 = self.y0.min(s.line.y0);
        self.x1 = self.x1.max(s.line.x1);
        self.y1 = self.y1.max(s.line.y1);
        self.sum_line_h += h;
        self.line_count += 1;
        self.total_score += s.score;
        self.max_line_score = self.max_line_score.max(s.score);
        self.has_domain |= s.has_domain;
        if !s.display_text.is_empty() {
            self.texts.push(s.display_text.clone());
        }
    }
}

fn box_iou(a: &RawOcrLine, b: &RawOcrLine) -> f32 {
    let ix0 = a.x0.max(b.x0);
    let iy0 = a.y0.max(b.y0);
    let ix1 = a.x1.min(b.x1);
    let iy1 = a.y1.min(b.y1);
    let inter = (ix1 - ix0).max(0.0) * (iy1 - iy0).max(0.0);
    if inter <= 0.0 {
        return 0.0;
    }
    let area_a = (a.x1 - a.x0).max(0.0) * (a.y1 - a.y0).max(0.0);
    let area_b = (b.x1 - b.x0).max(0.0) * (b.y1 - b.y0).max(0.0);
    let union = area_a + area_b - inter;
    if union <= 0.0 { 0.0 } else { inter / union }
}

fn box_overlap_over_first(a: &RawOcrLine, b: &RawOcrLine) -> f32 {
    let ix0 = a.x0.max(b.x0);
    let iy0 = a.y0.max(b.y0);
    let ix1 = a.x1.min(b.x1);
    let iy1 = a.y1.min(b.y1);
    let inter = (ix1 - ix0).max(0.0) * (iy1 - iy0).max(0.0);
    let area_a = (a.x1 - a.x0).max(0.0) * (a.y1 - a.y0).max(0.0);
    if area_a <= 0.0 { 0.0 } else { inter / area_a }
}

/// Merge primary (`base`) and secondary (`extra`) OCR passes:
/// keep all `base` lines plus any `extra` line that does NOT heavily overlap (`IoU > 0.65`)
/// an already equal-or-higher-scoring line in `base`; replace lower-scoring overlapped `base` lines.
fn merge_ocr_lines(base: Vec<RawOcrLine>, extra: Vec<RawOcrLine>) -> Vec<RawOcrLine> {
    if extra.is_empty() {
        return base;
    }
    let mut merged = base;
    let mut scores: Vec<i32> = merged.iter().map(|l| score_line(l).score).collect();

    for cand in extra {
        if cand.x1 <= cand.x0 || cand.y1 <= cand.y0 || cand.text.trim().is_empty() {
            continue;
        }
        let cand_score = score_line(&cand).score;

        let mut dominated_by_existing = false;
        let mut replace_indices: Vec<usize> = Vec::new();

        for (i, existing) in merged.iter().enumerate() {
            let iou = box_iou(&cand, existing);
            let cand_in_existing = box_overlap_over_first(&cand, existing);
            let existing_in_cand = box_overlap_over_first(existing, &cand);

            if iou > 0.65 {
                if scores[i] >= cand_score {
                    dominated_by_existing = true;
                    break;
                } else {
                    replace_indices.push(i);
                }
            } else if cand_in_existing > 0.78 && scores[i] >= cand_score {
                dominated_by_existing = true;
                break;
            } else if existing_in_cand > 0.78
                && (cand_score > scores[i]
                    || (cand_score == scores[i]
                        && cand.text.chars().count() > existing.text.chars().count()))
            {
                replace_indices.push(i);
            }
        }

        if dominated_by_existing {
            continue;
        }
        for &idx in replace_indices.iter().rev() {
            merged.remove(idx);
            scores.remove(idx);
        }
        merged.push(cand);
        scores.push(cand_score);
    }

    merged
}

/// Internal classifier returning `(OcrAdBox, line_count)` so multi-pass OCR knows
/// when a partially detected block (`line_count <= 2`) warrants stroke-isolated recovery.
fn classify_ad_blocks(
    lines: &[RawOcrLine],
    protect_bottom_subtitles: bool,
) -> Vec<(OcrAdBox, usize)> {
    let mut candidates: Vec<ScoredLine<'_>> = lines
        .iter()
        .filter(|l| l.x1 > l.x0 && l.y1 > l.y0 && !l.text.trim().is_empty())
        .map(score_line)
        .filter(|s| s.score >= TIER_A_SCORE || s.is_companion)
        .collect();

    if candidates.is_empty() {
        return Vec::new();
    }

    candidates.sort_by(|a, b| {
        a.line
            .y0
            .total_cmp(&b.line.y0)
            .then_with(|| a.line.x0.total_cmp(&b.line.x0))
    });

    let mut blocks: Vec<AdBlock> = Vec::new();

    for cand in &candidates {
        let cand_h = (cand.line.y1 - cand.line.y0).max(0.005);
        let mut best_idx: Option<usize> = None;
        let mut best_dist = f32::MAX;

        for (idx, block) in blocks.iter().enumerate() {
            // At least one side must have an actual ad signal (>= 24) to merge with a companion line.
            if cand.score < TIER_A_SCORE && block.max_line_score < TIER_A_SCORE {
                continue;
            }

            let v_gap = if cand.line.y0 >= block.y1 {
                cand.line.y0 - block.y1
            } else if block.y0 >= cand.line.y1 {
                block.y0 - cand.line.y1
            } else {
                0.0
            };

            let h_gap = if cand.line.x0 >= block.x1 {
                cand.line.x0 - block.x1
            } else if block.x0 >= cand.line.x1 {
                block.x0 - cand.line.x1
            } else {
                0.0
            };

            if h_gap > 0.28 {
                continue;
            }

            let avg_h = (block.avg_line_h() + cand_h) * 0.5;
            let max_v_gap = if cand.score >= TIER_A_SCORE && block.max_line_score >= TIER_A_SCORE {
                (avg_h * 2.4).max(0.095)
            } else {
                // Score-0 companion lines must be immediately adjacent.
                (avg_h * 1.35).max(0.045)
            };

            if v_gap <= max_v_gap {
                let dist = v_gap + h_gap * 0.5;
                if dist < best_dist {
                    best_dist = dist;
                    best_idx = Some(idx);
                }
            }
        }

        if let Some(idx) = best_idx {
            blocks[idx].merge(cand);
        } else {
            blocks.push(AdBlock::from_line(cand));
        }
    }

    let mut confirmed = Vec::new();
    for block in blocks {
        if block.max_line_score < TIER_A_SCORE || block.total_score < BLOCK_CONFIRM_THRESHOLD {
            continue;
        }

        let center_y = (block.y0 + block.y1) * 0.5;
        if protect_bottom_subtitles
            && center_y > BOTTOM_SUBTITLE_Y_THRESHOLD
            && !block.has_domain
            && block.total_score < BOTTOM_SUBTITLE_SCORE_THRESHOLD
        {
            continue;
        }

        const PAD_X: f32 = 0.011;
        const PAD_Y_TOP: f32 = 0.014;
        const PAD_Y_BOT: f32 = 0.020;
        let mut x0 = (block.x0 - PAD_X).clamp(0.005, 0.995);
        let mut y0 = (block.y0 - PAD_Y_TOP).clamp(0.005, 0.995);
        let mut x1 = (block.x1 + PAD_X).clamp(0.005, 0.995);
        let y1 = (block.y1 + PAD_Y_BOT).clamp(0.005, 0.995);

        let joined_text = block.texts.join(" / ");
        let box_h = y1 - y0;
        // Expand horizontally to full width ONLY for genuine single-line top scrolling marquees.
        let is_top_marquee = block.y1 <= 0.36 && box_h <= 0.14 && block.line_count == 1;
        if is_top_marquee {
            x0 = 0.005;
            x1 = 0.995;
        }

        // Bottom-right multi-line gambling corner blocks sometimes miss a fainter "官网 69107.com"
        // top line: add subtle headroom ONLY when the top line did not already contain a domain.
        if !is_top_marquee
            && !block.has_domain
            && x0 > 0.52
            && y0 > 0.45
            && block.total_score >= 100
            && block.line_count <= 2
            && box_h < 0.18
        {
            y0 = (y0 - 0.048).max(0.42);
        }

        if x1 > x0 && y1 > y0 {
            confirmed.push((
                OcrAdBox {
                    x0,
                    y0,
                    x1,
                    y1,
                    score: block.total_score,
                    text: joined_text,
                },
                block.line_count,
            ));
        }
    }

    confirmed
}

/// Zero-false-positive semantic classifier over normalized `[0..1]` OCR lines.
pub fn classify_ad_lines(lines: &[RawOcrLine], protect_bottom_subtitles: bool) -> Vec<OcrAdBox> {
    classify_ad_blocks(lines, protect_bottom_subtitles)
        .into_iter()
        .map(|(b, _)| b)
        .collect()
}

fn decode_base64_image(image_b64: &str) -> Result<Vec<u8>, String> {
    let trimmed = image_b64.trim();
    let payload = if trimmed.starts_with("data:") {
        match trimmed.find(',') {
            Some(pos) => &trimmed[pos + 1..],
            None => return Err("malformed data URI: missing comma".to_string()),
        }
    } else {
        trimmed
    };

    if payload.is_empty() {
        return Err("empty image_b64 payload".to_string());
    }

    if payload.bytes().any(|b| b.is_ascii_whitespace()) {
        let cleaned: String = payload.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        base64::engine::general_purpose::STANDARD
            .decode(cleaned)
            .map_err(|e| format!("base64 decode failed: {e}"))
    } else {
        base64::engine::general_purpose::STANDARD
            .decode(payload)
            .map_err(|e| format!("base64 decode failed: {e}"))
    }
}

// Live Web/native OCR capture is at most 1024x600. Keep headroom for
// panorama/portrait and authorized 1080p direct calls, but reject compressed
// oversized frames before allocating pixels or entering the expensive OCR passes.
#[cfg(any(target_os = "windows", test))]
fn decode_ocr_image_bounded(image_bytes: &[u8]) -> Result<image::DynamicImage, String> {
    use image::ImageDecoder as _;
    const MAX_SIDE: u32 = 2048;
    const MAX_PIXELS: u64 = 2_097_152;
    const MAX_ALLOC: u64 = 32 * 1024 * 1024;

    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    let mut reader = image::ImageReader::new(std::io::Cursor::new(image_bytes))
        .with_guessed_format()
        .map_err(|e| format!("OCR image format: {e}"))?;
    // PNG gets the limits at decoder construction; JPEG/WebP get them before
    // read_image. This step only reads the decoder/header, not a pixel buffer.
    reader.limits(limits.clone());
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| format!("OCR image header/limits: {e}"))?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err("OCR image dimensions exceed input pixel budget".into());
    }
    // Mirror ImageReader::decode's reservation, using the same decoder so we
    // do not parse or decode the image twice. Reserve its exact output bytes.
    limits
        .reserve(decoder.total_bytes())
        .map_err(|e| format!("OCR image allocation limit: {e}"))?;
    decoder
        .set_limits(limits)
        .map_err(|e| format!("OCR image decoder limits: {e}"))?;
    image::DynamicImage::from_decoder(decoder)
        .map_err(|e| format!("image decode failed: {e}"))
}

#[cfg(target_os = "windows")]
mod winrt_ocr {
    use super::{classify_ad_blocks, merge_ocr_lines, RawOcrLine};
    use image::imageops::FilterType;
    use image::DynamicImage;
    use std::sync::{mpsc, OnceLock};
    use windows::core::HSTRING;
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Security::Cryptography::CryptographicBuffer;
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

    pub type OcrWorkerResult = Result<(String, Vec<RawOcrLine>, bool), String>;

    const WORKER_QUEUE_CAPACITY: usize = 8;

    enum ReplyTx {
        #[cfg_attr(not(test), allow(dead_code))]
        Sync(mpsc::SyncSender<OcrWorkerResult>),
        Async(tokio::sync::oneshot::Sender<OcrWorkerResult>),
    }

    impl ReplyTx {
        fn receiver_closed(&self) -> bool {
            match self {
                // The legacy synchronous caller blocks for its worker result.
                ReplyTx::Sync(_) => false,
                ReplyTx::Async(tx) => tx.is_closed(),
            }
        }

        fn send(self, result: OcrWorkerResult) {
            match self {
                ReplyTx::Sync(tx) => {
                    let _ = tx.send(result);
                }
                ReplyTx::Async(tx) => {
                    let _ = tx.send(result);
                }
            }
        }
    }

    #[cfg(test)]
    #[test]
    fn abandoned_async_ocr_queue_reply_is_skipped_but_live_reply_remains() {
        let (tx, rx) = tokio::sync::oneshot::channel::<OcrWorkerResult>();
        let reply = ReplyTx::Async(tx);
        assert!(!reply.receiver_closed());
        drop(rx);
        assert!(reply.receiver_closed());

        let (tx, rx) = tokio::sync::oneshot::channel::<OcrWorkerResult>();
        let reply = ReplyTx::Async(tx);
        assert!(!reply.receiver_closed());
        reply.send(Ok(("live-ocr-test".into(), Vec::new(), true)));
        let (engine, _, available) = rx.blocking_recv().unwrap().unwrap();
        assert_eq!(engine, "live-ocr-test");
        assert!(available);

        let (tx, rx) = mpsc::sync_channel::<OcrWorkerResult>(1);
        let reply = ReplyTx::Sync(tx);
        assert!(!reply.receiver_closed());
        reply.send(Ok(("sync-ocr-test".into(), Vec::new(), true)));
        assert!(rx.recv().unwrap().unwrap().2);
    }

    struct OcrJob {
        image_bytes: Vec<u8>,
        crop: Option<[f32; 4]>,
        protect_bottom_subtitles: bool,
        reply: ReplyTx,
    }

    fn worker_tx() -> &'static mpsc::SyncSender<OcrJob> {
        static WORKER: OnceLock<mpsc::SyncSender<OcrJob>> = OnceLock::new();
        WORKER.get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel::<OcrJob>(WORKER_QUEUE_CAPACITY);
            std::thread::Builder::new()
                .name("winrt-ocr-worker".into())
                .spawn(move || worker_loop(rx))
                .expect("failed to spawn permanent winrt-ocr-worker thread");
            tx
        })
    }

    fn create_ocr_engine() -> Result<(OcrEngine, String), String> {
        if let Ok(lang) = Language::CreateLanguage(&HSTRING::from("zh-Hans-CN")) {
            if let Ok(engine) = OcrEngine::TryCreateFromLanguage(&lang) {
                let tag = engine
                    .RecognizerLanguage()
                    .and_then(|l| l.LanguageTag())
                    .map(|h| h.to_string_lossy())
                    .unwrap_or_else(|_| "zh-Hans-CN".to_string());
                return Ok((engine, format!("winrt-ocr:{tag}")));
            }
        }

        let engine = OcrEngine::TryCreateFromUserProfileLanguages()
            .map_err(|e| format!("WinRT OcrEngine unavailable: {e}"))?;
        let tag = engine
            .RecognizerLanguage()
            .and_then(|l| l.LanguageTag())
            .map(|h| h.to_string_lossy())
            .unwrap_or_else(|_| "user-profile".to_string());
        Ok((engine, format!("winrt-ocr:{tag}")))
    }

    fn worker_loop(rx: mpsc::Receiver<OcrJob>) {
        // Initialize WinRT MTA ONCE on this permanent OS thread (never RoUninitialize on transient TLS teardown).
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }

        // Create and reuse ONE OcrEngine for the process lifetime so all WinRT calls stay serialized and fast.
        let cached_engine: Result<(OcrEngine, String, u32), String> =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let (engine, engine_name) = create_ocr_engine()?;
                let max_dim = OcrEngine::MaxImageDimension().unwrap_or(4096);
                Ok((engine, engine_name, max_dim))
            }))
            .unwrap_or_else(|_| Err("WinRT OcrEngine initialization panicked".to_string()));

        for job in rx {
            // HTTP/source timeout or cancellation may drop the async receiver
            // while this frame was queued. Do not spend decode/OCR on abandoned
            // frames. An OCR call already inside WinRT remains serialized; we
            // do not pretend it can be forcibly interrupted.
            if job.reply.receiver_closed() {
                continue;
            }
            let result = match &cached_engine {
                Ok((engine, engine_name, max_dim)) => {
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        recognize_with_engine(
                            engine,
                            engine_name,
                            *max_dim,
                            &job.image_bytes,
                            job.crop,
                            job.protect_bottom_subtitles,
                        )
                    })) {
                        Ok(res) => res,
                        Err(_) => Err("WinRT OCR worker caught panic".to_string()),
                    }
                }
                Err(e) => Err(format!("UNAVAILABLE:{e}")),
            };
            job.reply.send(result);
        }
    }

    fn sanitize_crop(crop: Option<[f32; 4]>) -> Option<[f32; 4]> {
        let [x0, y0, x1, y1] = crop?;
        if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() {
            return None;
        }
        let nx0 = x0.clamp(0.0, 1.0);
        let ny0 = y0.clamp(0.0, 1.0);
        let nx1 = x1.clamp(0.0, 1.0);
        let ny1 = y1.clamp(0.0, 1.0);
        if nx1 - nx0 < 0.01 || ny1 - ny0 < 0.01 {
            return None;
        }
        if nx0 <= 0.001 && ny0 <= 0.001 && nx1 >= 0.999 && ny1 >= 0.999 {
            return None;
        }
        Some([nx0, ny0, nx1, ny1])
    }

    fn run_ocr_on_bgra(
        engine: &OcrEngine,
        bgra: &[u8],
        width: u32,
        height: u32,
        offset_x: f32,
        offset_y: f32,
        scale_x: f32,
        scale_y: f32,
    ) -> Result<Vec<RawOcrLine>, String> {
        let ibuf = CryptographicBuffer::CreateFromByteArray(bgra)
            .map_err(|e| format!("CryptographicBuffer::CreateFromByteArray failed: {e}"))?;
        let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
            &ibuf,
            BitmapPixelFormat::Bgra8,
            width as i32,
            height as i32,
            BitmapAlphaMode::Premultiplied,
        )
        .map_err(|e| format!("SoftwareBitmap::CreateCopyWithAlphaFromBuffer failed: {e}"))?;

        let ocr_result = engine
            .RecognizeAsync(&bitmap)
            .map_err(|e| format!("OcrEngine::RecognizeAsync failed: {e}"))?
            .get()
            .map_err(|e| format!("OcrResult wait failed: {e}"))?;

        let _ = bitmap.Close();

        let ocr_lines = ocr_result
            .Lines()
            .map_err(|e| format!("OcrResult::Lines failed: {e}"))?;
        let line_count = ocr_lines.Size().unwrap_or(0);

        let w_f = width as f32;
        let h_f = height as f32;
        let mut out = Vec::with_capacity(line_count as usize);

        for i in 0..line_count {
            let Ok(line) = ocr_lines.GetAt(i) else {
                continue;
            };
            let text = line
                .Text()
                .map(|h| h.to_string_lossy())
                .unwrap_or_default();
            let Ok(words) = line.Words() else {
                continue;
            };
            let word_count = words.Size().unwrap_or(0);
            if word_count == 0 {
                continue;
            }

            let mut min_x = f32::MAX;
            let mut min_y = f32::MAX;
            let mut max_x = f32::MIN;
            let mut max_y = f32::MIN;

            for j in 0..word_count {
                let Ok(word) = words.GetAt(j) else {
                    continue;
                };
                let Ok(rect) = word.BoundingRect() else {
                    continue;
                };
                if rect.Width <= 0.0 && rect.Height <= 0.0 {
                    continue;
                }
                min_x = min_x.min(rect.X);
                min_y = min_y.min(rect.Y);
                max_x = max_x.max(rect.X + rect.Width);
                max_y = max_y.max(rect.Y + rect.Height);
            }

            if min_x < max_x && min_y < max_y {
                let rel_x0 = (min_x / w_f).clamp(0.0, 1.0);
                let rel_y0 = (min_y / h_f).clamp(0.0, 1.0);
                let rel_x1 = (max_x / w_f).clamp(0.0, 1.0);
                let rel_y1 = (max_y / h_f).clamp(0.0, 1.0);
                out.push(RawOcrLine {
                    text,
                    x0: (offset_x + rel_x0 * scale_x).clamp(0.0, 1.0),
                    y0: (offset_y + rel_y0 * scale_y).clamp(0.0, 1.0),
                    x1: (offset_x + rel_x1 * scale_x).clamp(0.0, 1.0),
                    y1: (offset_y + rel_y1 * scale_y).clamp(0.0, 1.0),
                });
            }
        }

        Ok(out)
    }

    fn resize_gray_bilinear_to_bgra(
        gray: &[u8],
        sw: usize,
        sh: usize,
        dw: usize,
        dh: usize,
    ) -> Vec<u8> {
        let mut bgra = vec![255u8; dw * dh * 4];
        if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
            return bgra;
        }
        let x_step = ((sw as u64) << 16) / (dw as u64);
        let y_step = ((sh as u64) << 16) / (dh as u64);
        let sw_max = sw - 1;
        let sh_max = sh - 1;

        let mut x0s = Vec::with_capacity(dw);
        let mut x1s = Vec::with_capacity(dw);
        let mut wxs = Vec::with_capacity(dw);
        for dx in 0..dw {
            let sx_fp = (dx as u64) * x_step;
            let x0 = ((sx_fp >> 16) as usize).min(sw_max);
            let x1 = (x0 + 1).min(sw_max);
            let wx = ((sx_fp >> 8) & 0xFF) as u32;
            x0s.push(x0);
            x1s.push(x1);
            wxs.push(wx);
        }

        for dy in 0..dh {
            let sy_fp = (dy as u64) * y_step;
            let y0 = ((sy_fp >> 16) as usize).min(sh_max);
            let y1 = (y0 + 1).min(sh_max);
            let wy = ((sy_fp >> 8) & 0xFF) as u32;
            let iwy = 256 - wy;
            let row0 = &gray[y0 * sw..(y0 + 1) * sw];
            let row1 = &gray[y1 * sw..(y1 + 1) * sw];
            let out_row = &mut bgra[dy * dw * 4..(dy + 1) * dw * 4];

            for dx in 0..dw {
                let x0 = x0s[dx];
                let x1 = x1s[dx];
                let p00 = row0[x0];
                let p01 = row0[x1];
                let p10 = row1[x0];
                let p11 = row1[x1];
                // Fast path: 95%+ of pixels are pure white background already initialized to 255.
                if (p00 & p01 & p10 & p11) == 255 {
                    continue;
                }
                let wx = wxs[dx];
                let iwx = 256 - wx;
                let top = (p00 as u32) * iwx + (p01 as u32) * wx;
                let bot = (p10 as u32) * iwx + (p11 as u32) * wx;
                let v = ((top * iwy + bot * wy) >> 16) as u8;
                let o = dx * 4;
                out_row[o] = v;
                out_row[o + 1] = v;
                out_row[o + 2] = v;
            }
        }
        bgra
    }

    /// Build a high-contrast black-ink-on-white-paper BGRA bitmap isolating bright white and
    /// yellow/gold watermark strokes from busy video backgrounds via local stroke edge contrast.
    fn build_stroke_isolated_bgra(
        img: &DynamicImage,
        requested_scale: f32,
        max_dim: u32,
    ) -> (Vec<u8>, u32, u32, usize) {
        let rgba = img.to_rgba8();
        let (src_w, src_h) = rgba.dimensions();
        let w = src_w as usize;
        let h = src_h as usize;
        let raw = rgba.as_raw();
        let pixel_count = w * h;
        if pixel_count == 0 {
            return (Vec::new(), 0, 0, 0);
        }

        let mut y_buf = vec![0u8; pixel_count];
        for (dst, px) in y_buf.iter_mut().zip(raw.chunks_exact(4)) {
            let r = px[0] as u32;
            let g = px[1] as u32;
            let b = px[2] as u32;
            *dst = ((77 * r + 150 * g + 29 * b) >> 8) as u8;
        }

        // Isolate strokes at sharp native 1x resolution (exact ±3px local contrast) BEFORE upscaling
        // so bilinear interpolation never bleeds warm wood/skin backgrounds into neutral white letters.
        const RADIUS: usize = 3;
        let mut gray = vec![255u8; pixel_count];
        let mut ink_count = 0usize;

        for py in 0..h {
            let row_off = py * w;
            let y_min = py.saturating_sub(RADIUS);
            let y_max = (py + RADIUS).min(h - 1);

            for px_i in 0..w {
                let idx = row_off + px_i;
                let y = y_buf[idx];
                if y < 120 {
                    continue;
                }
                let base = idx * 4;
                let r = raw[base];
                let g = raw[base + 1];
                let b = raw[base + 2];

                let max_c = r.max(g).max(b);
                let min_c = r.min(g).min(b);
                // Neutral bright white strokes (rejects warm beige/tan wooden tables where max-min >= 45).
                let is_white = y >= 155 && (max_c - min_c) <= 40;
                // True gold/yellow watermark ink (R≈G >> B; rejects orange wood/skin where R-G approaches G-B).
                let rb = r as i32 - b as i32;
                let gb = g as i32 - b as i32;
                let rg = r as i32 - g as i32;
                let is_yellow =
                    r >= 155 && g >= 130 && rb >= 70 && gb >= 52 && gb * 2 >= rg * 3;
                if !is_white && !is_yellow {
                    continue;
                }

                let contrast_thresh = if is_yellow {
                    y.saturating_sub(24)
                } else {
                    y.saturating_sub(36)
                };

                let x_min = px_i.saturating_sub(RADIUS);
                let x_max = (px_i + RADIUS).min(w - 1);
                let mut has_edge = false;

                for nx in x_min..=x_max {
                    if y_buf[row_off + nx] <= contrast_thresh {
                        has_edge = true;
                        break;
                    }
                }
                if !has_edge {
                    for ny in y_min..=y_max {
                        if y_buf[ny * w + px_i] <= contrast_thresh {
                            has_edge = true;
                            break;
                        }
                    }
                }

                if has_edge {
                    gray[idx] = 0;
                    ink_count += 1;
                }
            }
        }

        if ink_count < 24 {
            return (Vec::new(), src_w, src_h, ink_count);
        }

        let effective_scale = if max_dim > 0 {
            let max_side = src_w.max(src_h).max(1) as f32;
            requested_scale.min(max_dim as f32 / max_side)
        } else {
            requested_scale
        };

        // Upscaling the 1-channel crisp black-on-white mask with bilinear filtering simultaneously
        // enlarges small SongTi glyphs AND adds smooth anti-aliasing without closing 1px inner gaps.
        if effective_scale > 1.02 {
            let out_w = ((src_w as f32 * effective_scale).round() as u32).max(1);
            let out_h = ((src_h as f32 * effective_scale).round() as u32).max(1);
            let bgra =
                resize_gray_bilinear_to_bgra(&gray, w, h, out_w as usize, out_h as usize);
            (bgra, out_w, out_h, ink_count)
        } else {
            let mut bgra = vec![255u8; pixel_count * 4];
            for (dst, &v) in bgra.chunks_exact_mut(4).zip(gray.iter()) {
                if v != 255 {
                    dst[0] = v;
                    dst[1] = v;
                    dst[2] = v;
                }
            }
            (bgra, src_w, src_h, ink_count)
        }
    }

    fn recognize_with_engine(
        engine: &OcrEngine,
        engine_name: &str,
        max_dim: u32,
        image_bytes: &[u8],
        crop: Option<[f32; 4]>,
        protect_bottom_subtitles: bool,
    ) -> OcrWorkerResult {
        let orig_img = super::decode_ocr_image_bounded(image_bytes)?;

        let full_w = orig_img.width();
        let full_h = orig_img.height();
        if full_w == 0 || full_h == 0 {
            return Err("empty image dimensions".to_string());
        }

        let sanitized_crop = sanitize_crop(crop);
        let (cropped_opt, offset_x, offset_y, scale_x, scale_y) =
            if let Some([nx0, ny0, nx1, ny1]) = sanitized_crop {
                let px0 = ((nx0 * full_w as f32).floor() as u32).min(full_w.saturating_sub(1));
                let py0 = ((ny0 * full_h as f32).floor() as u32).min(full_h.saturating_sub(1));
                let px1 = ((nx1 * full_w as f32).ceil() as u32).clamp(px0 + 1, full_w);
                let py1 = ((ny1 * full_h as f32).ceil() as u32).clamp(py0 + 1, full_h);
                let crop_w = px1 - px0;
                let crop_h = py1 - py0;
                (
                    Some(orig_img.crop_imm(px0, py0, crop_w, crop_h)),
                    px0 as f32 / full_w as f32,
                    py0 as f32 / full_h as f32,
                    crop_w as f32 / full_w as f32,
                    crop_h as f32 / full_h as f32,
                )
            } else {
                (None, 0.0, 0.0, 1.0, 1.0)
            };

        let base_ref: &DynamicImage = cropped_opt.as_ref().unwrap_or(&orig_img);
        let resized_opt = if max_dim > 0 && (base_ref.width() > max_dim || base_ref.height() > max_dim)
        {
            Some(base_ref.resize(max_dim, max_dim, FilterType::Triangle))
        } else {
            None
        };
        let work_img: &DynamicImage = resized_opt.as_ref().unwrap_or(base_ref);

        // Pass 1: raw RGB frame -> WinRT OCR.
        let rgba = work_img.to_rgba8();
        let (width, height) = rgba.dimensions();
        let mut bgra = rgba.into_raw();
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2); // RGBA -> BGRA
            px[3] = 255; // Opaque premultiplied alpha
        }
        let lines_raw =
            run_ocr_on_bgra(engine, &bgra, width, height, offset_x, offset_y, scale_x, scale_y)?;

        // Pass 2: high-contrast stroke-isolated black-on-white OCR whenever Pass 1 found no ads
        // OR found an ad block with <= 2 lines (recovers missing lines over bright foregrounds).
        // When verifying a cropped ROI, upscale 2.0x so small SongTi corner watermarks never fail re-verify!
        let raw_blocks = classify_ad_blocks(&lines_raw, protect_bottom_subtitles);
        let need_pass2 =
            raw_blocks.is_empty() || raw_blocks.iter().any(|(_, line_count)| *line_count <= 2);

        let mut lines = if need_pass2 {
            let pass2_scale = if sanitized_crop.is_some() && work_img.width() < 640 {
                2.0
            } else if work_img.width() < 1280 {
                1.5
            } else {
                1.0
            };
            let (iso_bgra, iso_w, iso_h, ink_count) =
                build_stroke_isolated_bgra(work_img, pass2_scale, max_dim);
            if ink_count >= 16 {
                let lines_iso = run_ocr_on_bgra(
                    engine, &iso_bgra, iso_w, iso_h, offset_x, offset_y, scale_x, scale_y,
                )?;
                merge_ocr_lines(lines_raw, lines_iso)
            } else {
                lines_raw
            }
        } else {
            lines_raw
        };

        // Pass 3 (full-frame fallback): targeted bottom-right quadrant stroke-isolated crop
        // upscaled 1.6x for small 18px SongTi 3-line MacCMS corner blocks over bright foregrounds.
        if sanitized_crop.is_none() && full_w >= 600 {
            let combined_blocks = classify_ad_blocks(&lines, protect_bottom_subtitles);
            let need_br_crop = combined_blocks.is_empty()
                || combined_blocks
                    .iter()
                    .any(|(b, lc)| *lc <= 2 && b.x0 >= 0.48 && b.y0 >= 0.45);
            if need_br_crop {
                let [qx0, qy0, qx1, qy1] = [0.52f32, 0.55f32, 1.0f32, 0.99f32];
                let px0 = ((qx0 * full_w as f32).floor() as u32).min(full_w.saturating_sub(1));
                let py0 = ((qy0 * full_h as f32).floor() as u32).min(full_h.saturating_sub(1));
                let px1 = ((qx1 * full_w as f32).ceil() as u32).clamp(px0 + 1, full_w);
                let py1 = ((qy1 * full_h as f32).ceil() as u32).clamp(py0 + 1, full_h);
                let br_w = px1 - px0;
                let br_h = py1 - py0;
                let br_img = orig_img.crop_imm(px0, py0, br_w, br_h);
                let (br_bgra, iso_w, iso_h, ink_count) =
                    build_stroke_isolated_bgra(&br_img, 1.6, max_dim);
                if ink_count >= 24 {
                    let lines_br = run_ocr_on_bgra(
                        engine,
                        &br_bgra,
                        iso_w,
                        iso_h,
                        px0 as f32 / full_w as f32,
                        py0 as f32 / full_h as f32,
                        br_w as f32 / full_w as f32,
                        br_h as f32 / full_h as f32,
                    )?;
                    lines = merge_ocr_lines(lines, lines_br);
                }
            }
        }

        Ok((engine_name.to_string(), lines, true))
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn recognize_image_bytes_sync(
        image_bytes: Vec<u8>,
        crop: Option<[f32; 4]>,
        protect_bottom_subtitles: bool,
    ) -> OcrWorkerResult {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        worker_tx()
            .send(OcrJob {
                image_bytes,
                crop,
                protect_bottom_subtitles,
                reply: ReplyTx::Sync(reply_tx),
            })
            .map_err(|_| "WinRT OCR worker channel closed".to_string())?;
        reply_rx
            .recv()
            .map_err(|_| "WinRT OCR worker dropped reply".to_string())?
    }

    pub async fn recognize_image_bytes_async(
        image_bytes: Vec<u8>,
        crop: Option<[f32; 4]>,
        protect_bottom_subtitles: bool,
    ) -> OcrWorkerResult {
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
        match worker_tx().try_send(OcrJob {
            image_bytes,
            crop,
            protect_bottom_subtitles,
            reply: ReplyTx::Async(reply_tx),
        }) {
            Ok(()) => reply_rx
                .await
                .map_err(|_| "WinRT OCR worker dropped reply".to_string())?,
            Err(mpsc::TrySendError::Full(_)) => Err("ocr busy".to_string()),
            Err(mpsc::TrySendError::Disconnected(_)) => {
                Err("WinRT OCR worker channel closed".to_string())
            }
        }
    }
}

fn build_probe_response(
    result: Result<(String, Vec<RawOcrLine>, bool), String>,
    protect_bottom_subtitles: bool,
    started: Instant,
) -> OcrProbeResponse {
    match result {
        Ok((engine, lines, available)) => {
            let line_count = lines.len();
            let boxes = classify_ad_lines(&lines, protect_bottom_subtitles);
            let is_ad = !boxes.is_empty();
            let (has_partial_ad_signal, has_clean_dialogue) = analyze_line_signals(&lines);
            OcrProbeResponse {
                ok: true,
                available,
                engine,
                elapsed_ms: started.elapsed().as_millis() as u64,
                is_ad,
                boxes,
                line_count,
                has_partial_ad_signal: is_ad || has_partial_ad_signal,
                has_clean_dialogue,
                error: None,
            }
        }
        Err(err) => {
            let (available, msg) = if let Some(rest) = err.strip_prefix("UNAVAILABLE:") {
                (false, rest.to_string())
            } else {
                (true, err)
            };
            OcrProbeResponse {
                ok: false,
                available,
                engine: if available {
                    "winrt-ocr".to_string()
                } else {
                    "unavailable".to_string()
                },
                elapsed_ms: started.elapsed().as_millis() as u64,
                is_ad: false,
                boxes: Vec::new(),
                line_count: 0,
                has_partial_ad_signal: false,
                has_clean_dialogue: false,
                error: Some(msg),
            }
        }
    }
}

/// Classify raw OCR lines produced by mobile native OCR engines (iOS Apple Vision / Android ML Kit).
pub fn classify_external_lines(req: ClassifyLinesRequest) -> OcrProbeResponse {
    let started = Instant::now();
    let engine = req
        .engine
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "native-mobile-ocr".to_string());
    build_probe_response(Ok((engine, req.lines, true)), req.protect_bottom_subtitles, started)
}

/// Synchronously run OCR + semantic ad classification on raw encoded image bytes (PNG/JPEG/WebP).
#[cfg_attr(not(test), allow(dead_code))]
pub fn probe_image_bytes(
    image_bytes: &[u8],
    protect_bottom_subtitles: bool,
) -> OcrProbeResponse {
    probe_image_bytes_with_crop(image_bytes, protect_bottom_subtitles, None)
}

/// Synchronously run OCR + semantic ad classification with an optional normalized `[x0, y0, x1, y1]` crop.
#[cfg_attr(not(test), allow(dead_code))]
pub fn probe_image_bytes_with_crop(
    image_bytes: &[u8],
    protect_bottom_subtitles: bool,
    crop: Option<[f32; 4]>,
) -> OcrProbeResponse {
    let started = Instant::now();

    #[cfg(target_os = "windows")]
    {
        let res = winrt_ocr::recognize_image_bytes_sync(
            image_bytes.to_vec(),
            crop,
            protect_bottom_subtitles,
        );
        build_probe_response(res, protect_bottom_subtitles, started)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (image_bytes, protect_bottom_subtitles, crop);
        build_probe_response(
            Err("UNAVAILABLE:WinRT OCR is only supported on Windows".to_string()),
            protect_bottom_subtitles,
            started,
        )
    }
}

/// Async entry point for Axum route — dispatches to the permanent WinRT OCR worker thread
/// with bounded backpressure (`try_send` -> `"ocr busy"`) and awaits via `tokio::sync::oneshot`.
/// Raw OCR evidence for the separately authorized indexed-local card endpoint.
    /// Bound dimensions and queue; do not infer success from a merged ad score.
pub async fn owned_card_ocr_lines(image_b64:&str)->Result<(String,Vec<RawOcrLine>),String>{
    if image_b64.len()>1_450_000{return Err("owned card image too large".into());}
    #[cfg(target_os="windows")]
    {
        let bytes=decode_base64_image(image_b64)?;
        if bytes.len()>1_000_000||!bytes.starts_with(&[0xff,0xd8,0xff]){return Err("expected bounded JPEG".into());}
        let reader=image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().map_err(|_|"unknown JPEG")?;
        let (width,height)=reader.into_dimensions().map_err(|_|"invalid image dimensions")?;
        if width<32||height<32||width>1280||height>720{return Err("image dimensions out of bounds".into());}
        let (engine,lines,available)=winrt_ocr::recognize_image_bytes_async(bytes,None,true).await?;
        if !available||lines.len()>32||lines.iter().any(|l|l.text.len()>1024||![l.x0,l.y0,l.x1,l.y1].iter().all(|v|v.is_finite()&&*v>=0.0&&*v<=1.0)||l.x1<=l.x0||l.y1<=l.y0){
            return Err("unconfirmed OCR evidence".into());
        }
        Ok((engine,lines))
    }
    #[cfg(not(target_os="windows"))]
    {Err("not supported on this device".into())}
}

pub async fn probe_base64_async(req: OcrProbeRequest) -> OcrProbeResponse {
    let started = Instant::now();
    let protect = req.protect_bottom_subtitles;
    let crop = req.crop;

    let bytes = match decode_base64_image(&req.image_b64) {
        Ok(b) => b,
        Err(err) => {
            return OcrProbeResponse {
                ok: false,
                available: cfg!(target_os = "windows"),
                engine: if cfg!(target_os = "windows") {
                    "winrt-ocr".to_string()
                } else {
                    "unavailable".to_string()
                },
                elapsed_ms: started.elapsed().as_millis() as u64,
                is_ad: false,
                boxes: Vec::new(),
                line_count: 0,
                has_partial_ad_signal: false,
                has_clean_dialogue: false,
                error: Some(err),
            };
        }
    };

    #[cfg(target_os = "windows")]
    {
        let res = winrt_ocr::recognize_image_bytes_async(bytes, crop, protect).await;
        build_probe_response(res, protect, started)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (bytes, protect, crop);
        build_probe_response(
            Err("UNAVAILABLE:WinRT OCR is only supported on Windows".to_string()),
            protect,
            started,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn synthetic_ocr_png(width: u32, height: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(width, height, |x, y| {
            if x % 71 < 14 && y % 57 < 7 { image::Rgb([228, 235, 241]) }
            else { image::Rgb([22, 30, 48]) }
        });
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn synthetic_png_claiming_dimensions(width: u32, height: u32) -> Vec<u8> {
        // 1x1 valid PNG, change only IHDR dimensions and CRC. Do not allocate a
        // giant fixture or attempt to inflate malicious pixel payload.
        let mut bytes = synthetic_ocr_png(1, 1);
        assert_eq!(&bytes[12..16], b"IHDR");
        bytes[16..20].copy_from_slice(&width.to_be_bytes());
        bytes[20..24].copy_from_slice(&height.to_be_bytes());
        let mut crc = 0xffff_ffffu32;
        for &byte in &bytes[12..29] {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
            }
        }
        bytes[29..33].copy_from_slice(&(!crc).to_be_bytes());
        bytes
    }

    #[test]
    fn bounded_ocr_decoder_preserves_normal_player_png_and_jpeg() {
        let png = synthetic_ocr_png(1024, 600);
        let decoded = decode_ocr_image_bounded(&png).expect("normal player PNG");
        assert_eq!((decoded.width(), decoded.height()), (1024, 600));
        assert_eq!(decoded.to_rgb8().get_pixel(0, 0).0, [228, 235, 241]);
        let mut jpeg = std::io::Cursor::new(Vec::new());
        decoded.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
        let decoded = decode_ocr_image_bounded(jpeg.get_ref()).expect("normal player JPEG");
        assert_eq!((decoded.width(), decoded.height()), (1024, 600));
        // Conservative direct-call headroom for 1080p, still within the cap.
        let direct = synthetic_ocr_png(1920, 1080);
        assert!(decode_ocr_image_bounded(&direct).is_ok());
    }

    #[test]
    fn bounded_ocr_decoder_rejects_huge_headers_area_and_malformed() {
        let oversized_side = synthetic_png_claiming_dimensions(8192, 8192);
        assert!(oversized_side.len() < 1024);
        assert!(decode_ocr_image_bounded(&oversized_side)
            .unwrap_err().contains("OCR image header/limits"));
        let oversized_area = synthetic_png_claiming_dimensions(1600, 1600);
        assert!(decode_ocr_image_bounded(&oversized_area)
            .unwrap_err().contains("input pixel budget"));
        assert!(decode_ocr_image_bounded(b"malformed-image").is_err());
        assert!(decode_ocr_image_bounded(&oversized_side[..24]).is_err());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn bounded_ocr_winrt_entry_keeps_normal_and_bad_images_honest() {
        let good = probe_image_bytes(&synthetic_ocr_png(1024, 600), true);
        // This is an actual local WinRT call on a self-generated image. A
        // machine without a language engine must truthfully report unavailable.
        if good.available {
            assert!(good.ok, "{good:?}");
            assert!(!good.is_ad && good.boxes.is_empty());
        } else {
            assert!(!good.ok && !good.is_ad && good.boxes.is_empty());
        }
        let bad = probe_image_bytes(&synthetic_png_claiming_dimensions(8192, 8192), true);
        assert!(!bad.ok && !bad.is_ad && bad.boxes.is_empty());
    }

    fn mk_line(text: &str, x0: f32, y0: f32, x1: f32, y1: f32) -> RawOcrLine {
        RawOcrLine {
            text: text.to_string(),
            x0,
            y0,
            x1,
            y1,
        }
    }

    #[test]
    fn classifier_detects_gambling_sponsor_multiline_ad() {
        let lines = vec![
            mk_line("本 片 由 69107 . com 赞 助 发 布", 0.22, 0.44, 0.78, 0.49),
            mk_line(
                "主 营 ： 棋 牌 体 育 真 人 娱 乐 电 子 捕 鱼",
                0.24,
                0.50,
                0.76,
                0.54,
            ),
        ];
        let boxes = classify_ad_lines(&lines, true);
        assert_eq!(boxes.len(), 1, "expected 1 merged ad box, got: {boxes:?}");
        assert!(
            boxes[0].score >= 150,
            "expected score >= 150, got {}",
            boxes[0].score
        );
        assert!(boxes[0].x0 < 0.22 && boxes[0].x1 > 0.78);
        assert!(boxes[0].y0 < 0.44 && boxes[0].y1 > 0.54);
    }

    #[test]
    fn classifier_strict_zero_false_positives_on_real_content() {
        let innocent_samples = vec![
            vec![mk_line("仙 逆", 0.35, 0.30, 0.65, 0.48)],
            vec![mk_line("化 凡 修 仙 仅 在 一 念 之 间", 0.20, 0.62, 0.80, 0.68)],
            vec![mk_line("导 演 ： 石 头 熊", 0.30, 0.50, 0.70, 0.55)],
            vec![mk_line("今 天 去 体 育 馆 打 球", 0.22, 0.86, 0.78, 0.92)],
            vec![mk_line("电 子 产 品", 0.28, 0.85, 0.72, 0.91)],
            // Innocent subtitle near a confirmed ad must NOT be swallowed either
            vec![
                mk_line("仙 逆", 0.35, 0.20, 0.65, 0.35),
                mk_line("化 凡 修 仙 仅 在 一 念 之 间", 0.20, 0.36, 0.80, 0.41),
                mk_line("导 演 ： 石 头 熊", 0.30, 0.85, 0.70, 0.90),
            ],
        ];

        for (i, sample) in innocent_samples.iter().enumerate() {
            let boxes = classify_ad_lines(sample, true);
            assert!(
                boxes.is_empty(),
                "sample #{i} falsely flagged as ad: {boxes:?}"
            );
        }
    }

    #[test]
    fn classifier_protects_bottom_dialogue_subtitles() {
        // Single Tier-S word in bottom subtitle region (no domain, score 65 < 95) is protected.
        let lines = vec![mk_line("远 离 赌 博 珍 爱 生 命", 0.22, 0.86, 0.78, 0.92)];
        let protected = classify_ad_lines(&lines, true);
        assert!(protected.is_empty(), "bottom subtitle should be protected");

        // Same region WITH a gambling domain IS still caught.
        let ad_lines = vec![mk_line("官 网 69107.com 欢 迎 您", 0.22, 0.86, 0.78, 0.92)];
        let caught = classify_ad_lines(&ad_lines, true);
        assert_eq!(caught.len(), 1);
    }

    #[test]
    fn classifier_does_not_swallow_adjacent_innocent_line() {
        let lines = vec![
            mk_line("本 片 由 69107.com 赞 助 发 布", 0.22, 0.44, 0.78, 0.49),
            mk_line("仙 逆 第 一 集", 0.30, 0.51, 0.70, 0.56),
        ];
        let boxes = classify_ad_lines(&lines, true);
        assert_eq!(boxes.len(), 1);
        assert!(
            boxes[0].y1 < 0.52,
            "innocent line should not be merged into ad box: {:?}",
            boxes[0]
        );
    }

    #[test]
    fn classifier_recovers_celsius_dot_c_ocr_glyph_without_false_positive_on_temp() {
        let ad = vec![mk_line("69107 ℃ om", 0.30, 0.10, 0.70, 0.15)];
        let boxes = classify_ad_lines(&ad, true);
        assert_eq!(boxes.len(), 1);
        assert_eq!(boxes[0].score, DOMAIN_SCORE);
        assert!(boxes[0].text.contains("69107.com"));

        let temp = vec![mk_line("今 日 气 温 37 ℃ 晴", 0.25, 0.85, 0.75, 0.90)];
        assert!(classify_ad_lines(&temp, true).is_empty());
    }

    #[test]
    fn classifier_scores_normal_chinese_dialogue_subtitles_strictly_zero() {
        let dialogues = [
            mk_line("老二 这个月的利钱准备得怎么样了", 0.20, 0.86, 0.80, 0.92),
            mk_line("老 二 这 个 月 的 利 钱 准 备 得 怎 么 样 了", 0.20, 0.50, 0.80, 0.56),
            mk_line("也是我们这些人想象不到的", 0.22, 0.86, 0.78, 0.92),
            mk_line("也 是 我 们 这 些 人 想 象 不 到 的", 0.22, 0.45, 0.78, 0.51),
        ];
        for line in &dialogues {
            let scored = score_line(line);
            assert_eq!(
                scored.score, 0,
                "normal Chinese subtitle {:?} must score strictly 0, got {}",
                line.text, scored.score
            );
            assert!(!scored.is_companion);
            assert!(
                classify_ad_lines(std::slice::from_ref(line), true).is_empty(),
                "normal Chinese subtitle {:?} falsely classified as ad",
                line.text
            );
            assert!(
                classify_ad_lines(std::slice::from_ref(line), false).is_empty(),
                "normal Chinese subtitle {:?} falsely classified as ad even without bottom protection",
                line.text
            );
        }
    }

    #[test]
    fn classifier_expanded_gambling_terms_without_dialogue_false_positives() {
        // Full 3-line corner gambling block over bright table
        let lines = vec![
            mk_line("官 网 69107.com", 0.76, 0.62, 0.96, 0.65),
            mk_line("棋 牌 电 子 百 家 乐", 0.78, 0.655, 0.96, 0.68),
            mk_line("抢 庄 牛 牛 麻 将 胡 了 炸 金 花", 0.70, 0.685, 0.96, 0.71),
        ];
        let boxes = classify_ad_lines(&lines, true);
        assert_eq!(boxes.len(), 1);
        assert!(boxes[0].score >= 400, "got score {}", boxes[0].score);
        // Tight padding (PAD_X = 0.011, PAD_Y_TOP = 0.014, PAD_Y_BOT = 0.020) keeps distant innocent text untouched while covering bottom descenders
        assert!((boxes[0].x0 - (0.70 - 0.011)).abs() < 1e-4);
        assert!((boxes[0].y0 - (0.62 - 0.014)).abs() < 1e-4);
        assert!((boxes[0].y1 - (0.71 + 0.020)).abs() < 1e-4);

        // Single-term innocent dialogue mentions must remain strictly non-ad
        let safe_lines = [
            mk_line("三 公 九 卿 齐 聚 朝 堂", 0.20, 0.86, 0.80, 0.92),
            mk_line("这 是 一 场 龙 虎 斗", 0.20, 0.50, 0.80, 0.56),
            mk_line("小 牛 牛 快 回 家 吃 饭", 0.20, 0.86, 0.80, 0.92),
            mk_line("发 证 机 关 ： 上 海 广 播 电 视 局", 0.70, 0.78, 0.94, 0.82),
            mk_line("2000cc 排 量 1080p 高 清 2023 年", 0.10, 0.04, 0.40, 0.08),
        ];
        for l in &safe_lines {
            assert!(
                classify_ad_lines(std::slice::from_ref(l), true).is_empty(),
                "innocent line {:?} must NOT be flagged as ad",
                l.text
            );
        }

        // Dot-dropped numeric gambling domain recovery (`69107Com` -> `69107.com`)
        let dropped_dot = mk_line("官 网 69107Com", 0.75, 0.62, 0.95, 0.65);
        let recovered = classify_ad_lines(&[dropped_dot], true);
        assert_eq!(recovered.len(), 1);
        assert!(recovered[0].text.contains("69107.com"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "opt-in: provide authorized synthetic ad-block.png and clean-card.png via BIRO_OCR_TEST_FIXTURE_DIR"]
    fn live_winrt_ocr_authorized_ad_block_and_clean_card() {
        let dir = std::env::var_os("BIRO_OCR_TEST_FIXTURE_DIR")
            .expect("set BIRO_OCR_TEST_FIXTURE_DIR to an explicitly authorized fixture directory");
        for (name, expected) in [("ad-block.png", true), ("clean-card.png", false)] {
            let bytes = std::fs::read(Path::new(&dir).join(name))
                .expect("required authorized fixture not found");
            let resp = probe_image_bytes(&bytes, true);
            assert!(resp.ok && resp.available, "OCR engine unavailable for authorized fixture");
            assert_eq!(resp.is_ad, expected, "incorrect classification for {name}");
            if expected { assert!(!resp.boxes.is_empty(), "no box for known ad fixture"); }
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "opt-in: provide authorized synthetic corner-ad.png via BIRO_OCR_TEST_FIXTURE_DIR"]
    fn live_winrt_ocr_authorized_corner_sample() {
        let dir = std::env::var_os("BIRO_OCR_TEST_FIXTURE_DIR")
            .expect("set BIRO_OCR_TEST_FIXTURE_DIR to an explicitly authorized fixture directory");
        let bytes = std::fs::read(Path::new(&dir).join("corner-ad.png"))
            .expect("required authorized fixture not found");
        let resp = probe_image_bytes(&bytes, true);
        assert!(resp.ok && resp.available && resp.is_ad);
        let b = resp.boxes.first().expect("missing bounding box on known synthetic ad");
        let crop = [b.x0, b.y0, b.x1, b.y1];
        assert!(b.x0 >= 0.0 && b.x1 <= 1.0 && b.x0 < b.x1);
        assert!(b.y0 >= 0.0 && b.y1 <= 1.0 && b.y0 < b.y1);
        let cropped = probe_image_bytes_with_crop(&bytes, true, Some(crop));
        assert!(cropped.ok && cropped.is_ad, "known positive crop not confirmed");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn stress_test_16_concurrent_winrt_ocr_requests_and_crop_reverify() {
        use std::sync::Arc;

        // Negative subtitle check inside the same suite
        let subtitle = mk_line("老二 这个月的利钱准备得怎么样了", 0.20, 0.86, 0.80, 0.92);
        assert_eq!(score_line(&subtitle).score, 0);
        assert!(classify_ad_lines(&[subtitle], true).is_empty());
        let subtitle2 = mk_line("也是我们这些人想象不到的", 0.22, 0.86, 0.78, 0.92);
        assert_eq!(score_line(&subtitle2).score, 0);
        assert!(classify_ad_lines(&[subtitle2], true).is_empty());

        // Build a valid blank synthetic PNG for fallback/negative image probing.
        let blank_png = {
            let img = image::RgbaImage::from_pixel(320, 180, image::Rgba([24, 24, 28, 255]));
            let mut buf = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(img)
                .write_to(&mut buf, image::ImageFormat::Png)
                .expect("encode blank png");
            Arc::new(buf.into_inner())
        };

        // Do not auto-discover user screenshots. Two in-memory, generated negative images
        // exercise real WinRT, crop mapping and concurrency without access to personal media.
        let bars = image::RgbaImage::from_fn(320, 180, |x, y| {
            if x > 76 && x < 242 && y > 48 && y < 114 {
                image::Rgba([192, 204, 216, 255])
            } else { image::Rgba([24, 32, 40, 255]) }
        });
        let mut data = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(bars).write_to(&mut data, image::ImageFormat::Png)
            .expect("encode synthetic shape");
        let samples: Vec<(String, Arc<Vec<u8>>, bool)> = vec![
            ("synthetic_blank".into(), blank_png.clone(), false),
            ("synthetic_shape".into(), Arc::new(data.into_inner()), false),
        ];
        for (name, bytes, _) in &samples {
            let cropped = probe_image_bytes_with_crop(bytes, true, Some([0.12, 0.14, 0.88, 0.82]));
            assert!(cropped.ok && cropped.available && !cropped.is_ad, "false positive crop in {name}");
        }

        // Malformed bytes must fail cleanly without panicking or crashing the permanent worker.
        let bad_resp = probe_image_bytes(b"not-a-valid-image-bytes", true);
        assert!(!bad_resp.ok);
        assert!(bad_resp.error.is_some());

        // Now hammer the permanent worker with 16 concurrent threads simultaneously!
        let mut jobs: Vec<(String, Arc<Vec<u8>>, bool)> = Vec::with_capacity(16);
        for i in 0..16 {
            if !samples.is_empty() && i % 4 != 3 {
                let (name, bytes, expect_ad) = &samples[i % samples.len()];
                jobs.push((format!("t{i}:{name}"), bytes.clone(), *expect_ad));
            } else {
                jobs.push((format!("t{i}:blank_neg"), blank_png.clone(), false));
            }
        }

        let stress_started = Instant::now();
        let handles: Vec<_> = jobs
            .into_iter()
            .map(|(label, bytes, expect_ad)| {
                std::thread::spawn(move || {
                    let resp = probe_image_bytes(&bytes, true);
                    (label, expect_ad, resp)
                })
            })
            .collect();

        let mut total_req_ms = 0u64;
        let mut max_req_ms = 0u64;
        for h in handles {
            let (label, expect_ad, resp) = h.join().expect("worker caller thread panicked");
            assert!(resp.ok, "{label} failed: {:?}", resp.error);
            assert!(resp.available, "{label} reported unavailable");
            assert_eq!(
                resp.is_ad, expect_ad,
                "{label} expected is_ad={expect_ad}, got {} (boxes={:?})",
                resp.is_ad, resp.boxes
            );
            total_req_ms += resp.elapsed_ms;
            max_req_ms = max_req_ms.max(resp.elapsed_ms);
        }
        let wall_ms = stress_started.elapsed().as_millis() as u64;
        println!(
            "[WinRT OCR 16-thread stress] 16/16 passed | wall_ms={wall_ms} avg_per_req_wall={:.1}ms avg_wait+ocr={:.1}ms max_wait+ocr={max_req_ms}ms",
            wall_ms as f64 / 16.0,
            total_req_ms as f64 / 16.0
        );
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn async_probe_base64_supports_crop_and_invalid_input() {
        let img = image::RgbaImage::from_pixel(160, 90, image::Rgba([10, 10, 14, 255]));
        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut buf, image::ImageFormat::Png)
            .expect("encode png");
        let b64 = base64::engine::general_purpose::STANDARD.encode(buf.into_inner());

        let resp = probe_base64_async(OcrProbeRequest {
            image_b64: format!("data:image/png;base64,{b64}"),
            protect_bottom_subtitles: true,
            crop: Some([0.1, 0.1, 0.9, 0.9]),
        })
        .await;
        assert!(resp.ok, "async probe failed: {:?}", resp.error);
        assert!(!resp.is_ad);

        let bad = probe_base64_async(OcrProbeRequest {
            image_b64: "!!!not-base64!!!".to_string(),
            protect_bottom_subtitles: true,
            crop: None,
        })
        .await;
        assert!(!bad.ok);
        assert!(bad.error.is_some());

        // Burst 16 concurrent async probes: every call must either succeed cleanly or return backpressure "ocr busy".
        let mut futs = Vec::with_capacity(16);
        for _ in 0..16 {
            let payload = format!("data:image/png;base64,{b64}");
            futs.push(tokio::spawn(async move {
                probe_base64_async(OcrProbeRequest {
                    image_b64: payload,
                    protect_bottom_subtitles: true,
                    crop: None,
                })
                .await
            }));
        }
        let mut ok_count = 0usize;
        let mut busy_count = 0usize;
        for f in futs {
            let r = f.await.expect("async probe task panicked");
            if r.ok {
                ok_count += 1;
            } else if r.error.as_deref() == Some("ocr busy") {
                busy_count += 1;
            } else {
                panic!("unexpected async probe error: {:?}", r.error);
            }
        }
        assert_eq!(ok_count + busy_count, 16);
        assert!(ok_count >= 1, "at least one async probe must succeed");
        println!("[WinRT OCR async burst] ok={ok_count} busy={busy_count}");
    }
}
