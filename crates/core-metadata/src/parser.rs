//! Smart Chinese/English movie, series, anime fansub, and variety filename parser.
//! Extracts clean title, year, season/episode, media kind, and technical HDR/DV/codec specs.

use core_domain::{DynamicRange, MediaKind, MediaSpecs};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::LazyLock;

static RE_SEASON_EP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[\s._\-\[\(])S(\d{1,2})\s*E(\d{1,4})(?:[\s._\-\]\)]|$)").unwrap());
static RE_EP_ONLY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[\s._\-\[\(])(?:EP|E)(\d{1,4})(?:[\s._\-\]\)]|$)").unwrap());
static RE_SEASON_DIR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:Season\s*(\d{1,2})|第\s*(\d{1,2})\s*季)").unwrap());
static RE_CN_EP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"第\s*(\d{1,4})\s*[集话話期]").unwrap());
static RE_ANIME_EP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:[\[\s\-_])(\d{2,3})(?:v\d)?(?:[\]\s\._\-]|$)").unwrap());
static RE_YEAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"((?:19|20)\d{2})").unwrap());
static RE_BRACKETS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[[^\]]*\]|【[^】]*】|\([^\)]*\)").unwrap());
static RE_DATE_EP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:20\d{2})[-.]?(?:0[1-9]|1[0-2])[-.]?(?:0[1-9]|[12]\d|3[01])").unwrap());
static RE_TECH_CUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(2160p|4k|1080p|720p|480p|bluray|blu-ray|remux|web-dl|webdl|webrip|hdtv|hevc|x265|h265|x264|h264|av1|hdr10\+?|hdr|dv|dovi|dolby|atmos|dts|truehd|flac|aac|10bit|ma10p|hi10p|chs|cht|ass)\b").unwrap()
});

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedFilename {
    pub clean_title: String,
    pub year: Option<u16>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub inferred_kind: MediaKind,
    pub release_group: Option<String>,
    pub specs: MediaSpecs,
}

/// Parses a file path or filename into structured metadata hints and technical specs.
pub fn parse_media_filename(path_or_name: &str) -> ParsedFilename {
    let path = Path::new(path_or_name);
    let container = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(path_or_name);
    let full_lower = path_or_name.to_ascii_lowercase();

    // 1. Extract leading fansub/release group e.g. [VCB-Studio] or 【悠哈璃羽字幕社】.
    let release_group = extract_leading_group(stem);

    // 2. Extract technical specs before stripping tokens.
    let specs = extract_media_specs(stem, container);

    // 3. Extract season/episode & infer kind.
    let mut season: Option<u32> = None;
    let mut episode: Option<u32> = None;
    let mut is_date_variety = false;

    if let Some(caps) = RE_SEASON_EP.captures(stem) {
        season = caps.get(1).and_then(|m| m.as_str().parse().ok());
        episode = caps.get(2).and_then(|m| m.as_str().parse().ok());
    } else if let Some(caps) = RE_CN_EP.captures(stem) {
        episode = caps.get(1).and_then(|m| m.as_str().parse().ok());
        if stem.contains('期') {
            is_date_variety = true;
        }
    } else if let Some(caps) = RE_EP_ONLY.captures(stem) {
        episode = caps.get(1).and_then(|m| m.as_str().parse().ok());
    } else if RE_DATE_EP.is_match(stem) && (stem.contains("综艺") || stem.contains("第") || full_lower.contains("variety")) {
        is_date_variety = true;
    }

    if season.is_none() {
        if let Some(caps) = RE_SEASON_DIR.captures(path_or_name) {
            season = caps
                .get(1)
                .or_else(|| caps.get(2))
                .and_then(|m| m.as_str().parse().ok());
        }
    }

    // Use the LAST realistic release year so titles containing years (e.g., "Blade Runner 2049 (2017)", "1917 (2019)") stay intact.
    let year = find_release_years(stem).last().map(|&(_, y)| y);

    let looks_anime = full_lower.contains("anime")
        || path_or_name.contains("动漫")
        || path_or_name.contains("番剧")
        || path_or_name.contains("国漫")
        || path_or_name.contains("日漫")
        || path_or_name.contains("字幕组")
        || path_or_name.contains("字幕社")
        || full_lower.contains("ma10p")
        || full_lower.contains("hi10p")
        || release_group
            .as_deref()
            .is_some_and(|g| g.contains("Studio") || g.contains("Subs") || g.contains("字幕"));

    if episode.is_none() && looks_anime {
        // Check bracketed or spaced episode numbers like [04] or - 12 (avoid matching year/1080/265).
        for caps in RE_ANIME_EP.captures_iter(stem) {
            if let Some(m) = caps.get(1) {
                if let Ok(ep) = m.as_str().parse::<u32>() {
                    if (1..=300).contains(&ep) && Some(ep as u16) != year {
                        episode = Some(ep);
                        break;
                    }
                }
            }
        }
    }

    let inferred_kind = if is_date_variety || path_or_name.contains("综艺") || full_lower.contains("variety") {
        MediaKind::Variety
    } else if looks_anime {
        MediaKind::Anime
    } else if season.is_some()
        || episode.is_some()
        || path_or_name.contains("剧集")
        || path_or_name.contains("电视剧")
        || path_or_name.contains("短剧")
    {
        MediaKind::Series
    } else if path_or_name.contains("纪录片") || full_lower.contains("documentary") {
        MediaKind::Documentary
    } else {
        MediaKind::Movie
    };

    let clean_title = derive_clean_title(stem);

    ParsedFilename {
        clean_title,
        year,
        season,
        episode,
        inferred_kind,
        release_group,
        specs,
    }
}

fn extract_leading_group(stem: &str) -> Option<String> {
    let trimmed = stem.trim();
    if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let group = rest[..end].trim();
            if !group.is_empty() && group.len() <= 40 {
                return Some(group.to_string());
            }
        }
    } else if let Some(rest) = trimmed.strip_prefix('【') {
        if let Some(end) = rest.find('】') {
            let group = rest[..end].trim();
            if !group.is_empty() && group.len() <= 40 {
                return Some(group.to_string());
            }
        }
    }
    None
}

fn extract_media_specs(stem: &str, container: Option<String>) -> MediaSpecs {
    let upper = stem.to_ascii_uppercase();
    let mut specs = MediaSpecs {
        container,
        ..MediaSpecs::default()
    };

    if upper.contains("2160P") || upper.contains("4K") || upper.contains("UHD") {
        specs.resolution = Some("2160p".into());
        specs.width = Some(3840);
        specs.height = Some(2160);
    } else if upper.contains("1080P") {
        specs.resolution = Some("1080p".into());
        specs.width = Some(1920);
        specs.height = Some(1080);
    } else if upper.contains("720P") {
        specs.resolution = Some("720p".into());
        specs.width = Some(1280);
        specs.height = Some(720);
    }

    if upper.contains("DOLBY VISION") || upper.contains("DOVI") || has_word(&upper, "DV") {
        specs.dynamic_range.push(DynamicRange::DolbyVision);
    }
    if upper.contains("HDR10+") || upper.contains("HDR10PLUS") {
        specs.dynamic_range.push(DynamicRange::Hdr10Plus);
    } else if upper.contains("HDR10") || has_word(&upper, "HDR") {
        specs.dynamic_range.push(DynamicRange::Hdr10);
    }
    if has_word(&upper, "HLG") {
        specs.dynamic_range.push(DynamicRange::Hlg);
    }
    if specs.dynamic_range.is_empty() {
        specs.dynamic_range.push(DynamicRange::Sdr);
    }

    if upper.contains("AV1") {
        specs.video_codec = Some("AV1".into());
    } else if upper.contains("HEVC") || upper.contains("X265") || upper.contains("H265") || upper.contains("H.265") {
        specs.video_codec = Some("HEVC".into());
    } else if upper.contains("AVC") || upper.contains("X264") || upper.contains("H264") || upper.contains("H.264") {
        specs.video_codec = Some("H264".into());
    }

    if upper.contains("ATMOS") {
        specs.audio_codec = Some("Atmos".into());
        specs.audio_channels = Some(8);
    } else if upper.contains("TRUEHD") {
        specs.audio_codec = Some("TrueHD".into());
        specs.audio_channels = Some(8);
    } else if upper.contains("DTS-HD") || upper.contains("DTSHD") || upper.contains("DTS") {
        specs.audio_codec = Some("DTS".into());
        specs.audio_channels = Some(6);
    } else if upper.contains("DDP5.1") || upper.contains("EAC3") || upper.contains("5.1") {
        specs.audio_codec = Some("EAC3".into());
        specs.audio_channels = Some(6);
    } else if upper.contains("FLAC") {
        specs.audio_codec = Some("FLAC".into());
        specs.audio_channels = Some(2);
    } else if upper.contains("AAC") {
        specs.audio_codec = Some("AAC".into());
        specs.audio_channels = Some(2);
    }

    if upper.contains("7.1") {
        specs.audio_channels = Some(8);
    } else if upper.contains("5.1") && specs.audio_channels.is_none() {
        specs.audio_channels = Some(6);
    }

    specs.has_embedded_ass = upper.contains("ASS") || upper.contains("CHS") || upper.contains("双语");
    specs
}

fn has_word(haystack: &str, needle: &str) -> bool {
    haystack
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| tok == needle)
}

fn derive_clean_title(stem: &str) -> String {
    // Strip bracketed tags like [VCB-Studio] [Ma10p_1080p] first, unless the entire stem is bracketed.
    let stripped = RE_BRACKETS.replace_all(stem, " ");
    let mut candidate = if stripped.trim().is_empty() {
        // Fallback: take the longest bracket segment (common in Chinese fansub naming `[Group][Title][01]`).
        let parts: Vec<&str> = stem
            .split(['[', ']', '【', '】'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        parts
            .get(1)
            .copied()
            .or_else(|| parts.first().copied())
            .unwrap_or(stem)
            .to_string()
    } else {
        stripped.into_owned()
    };

    // Cut everything starting from SxxExx, Chinese episode marker, tech specs, or the LAST release year.
    let mut cut_at = candidate.len();
    for re in [&*RE_SEASON_EP, &*RE_EP_ONLY, &*RE_CN_EP, &*RE_TECH_CUT] {
        if let Some(m) = re.find(&candidate) {
            if m.start() > 0 && m.start() < cut_at {
                cut_at = m.start();
            }
        }
    }
    if let Some((year_start, _)) = find_release_years(&candidate).last().copied() {
        if year_start > 0 && year_start < cut_at {
            cut_at = year_start;
        }
    }
    candidate.truncate(cut_at);

    let normalized: String = candidate
        .replace(['.', '_'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    normalized
        .trim_matches(|c: char| c == '-' || c == '·' || c.is_whitespace())
        .to_string()
}

fn find_release_years(input: &str) -> Vec<(usize, u16)> {
    let bytes = input.as_bytes();
    RE_YEAR
        .find_iter(input)
        .filter_map(|m| {
            let before_ok = m.start() == 0 || !bytes[m.start() - 1].is_ascii_alphanumeric();
            let after_ok = m.end() == bytes.len() || !bytes[m.end()].is_ascii_alphanumeric();
            if !(before_ok && after_ok) {
                return None;
            }
            let y: u16 = m.as_str().parse().ok()?;
            (1900..=2035).contains(&y).then_some((m.start(), y))
        })
        .collect()
}

/// Checks if a filename has a recognized video extension.
pub fn is_video_file(path: &str) -> bool {
    const VIDEO_EXTS: &[&str] = &[
        "mkv", "mp4", "m4v", "mov", "avi", "ts", "m2ts", "webm", "flv", "wmv", "iso", "strm",
    ];
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| VIDEO_EXTS.iter().any(|&v| v.eq_ignore_ascii_case(ext)))
}

/// Checks if a filename has a recognized external subtitle extension.
pub fn is_subtitle_file(path: &str) -> bool {
    const SUB_EXTS: &[&str] = &["ass", "ssa", "srt", "vtt", "sup", "sub", "idx"];
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| SUB_EXTS.iter().any(|&s| s.eq_ignore_ascii_case(ext)))
}
