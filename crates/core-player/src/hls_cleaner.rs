//! Precision lossless HLS (M3U8) ad-slice purification engine shared across Web & Desktop.
//!
//! Zero-false-positive safeguards:
//! 1. Majority main-program profiling (>75% total duration establishes host/dir/name template/median dur).
//! 2. 4-signal independent evidence voting (need >= 2 signals to delete any block):
//!    - Signal A: `#EXT-X-DISCONTINUITY` structural isolation (pre-roll or mid-roll, 2.5s..=40s, <=18 segs)
//!    - Signal B: Host, parent directory prefix, or numeric-normalized filename template mutation
//!      (catches silent ad insertions that omit `#EXT-X-DISCONTINUITY`)
//!    - Signal C: High-confidence ad URL keyword or strong segment duration outlier
//!    - Signal D: Optional concurrent 4KB MPEG-TS PAT/PMT/H.264-SPS probe ONLY for ambiguous opening blocks
//! 3. Hard circuit breaker: never delete any block > 45s, and abort cleanly returning the untouched
//!    original playlist if cumulative removed duration exceeds 12% of total duration or 180s.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use url::Url;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HlsCleanStats {
    pub removed_segments: usize,
    pub skipped_duration_sec: f64,
    pub circuit_broken: bool,
    pub probe_triggered: bool,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HlsCleanReport {
    pub cleaned_playlist: String,
    pub stats: HlsCleanStats,
}

#[derive(Debug, Clone)]
struct SegmentEntry<'a> {
    prefix_lines: Vec<&'a str>,
    uri_line: &'a str,
    resolved_url: Option<String>,
    host: String,
    dir_prefix: String,
    name_template: String,
    duration_sec: f64,
    preceded_by_discontinuity: bool,
}

#[derive(Debug, Clone)]
struct SegmentBlock<'a> {
    segments: Vec<SegmentEntry<'a>>,
    total_dur: f64,
    has_leading_discontinuity: bool,
    has_trailing_discontinuity: bool,
    host: String,
    dir_prefix: String,
    name_template: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TsStreamSignature {
    pub video_stream_type: Option<u8>, // 0x1B = H.264, 0x24 = HEVC
    pub video_pid: Option<u16>,
    pub pmt_pid: Option<u16>,
    pub h264_dims: Option<(u32, u32)>,
}

/// Pure text-signal synchronous cleaning (no network I/O).
pub fn clean_m3u8_playlist(base_url: &Url, playlist: &str) -> HlsCleanReport {
    clean_internal(base_url, playlist, None)
}

/// Full cleaning with optional concurrent 4KB MPEG-TS probe ONLY on ambiguous opening blocks.
/// The caller supplies `fetch_head_4kb(url)` so SSRF validation and HTTP pooling stay centralized.
pub async fn clean_m3u8_playlist_with_probe<F, Fut>(
    base_url: &Url,
    playlist: &str,
    fetch_head_4kb: F,
) -> HlsCleanReport
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Option<Vec<u8>>>,
{
    if playlist.contains("#EXT-X-STREAM-INF") || !playlist.contains("#EXTINF:") {
        return HlsCleanReport {
            cleaned_playlist: playlist.to_string(),
            stats: HlsCleanStats::default(),
        };
    }

    let parsed = parse_playlist(base_url, playlist);
    let Some(main_fp) = dominant_fingerprint(&parsed.blocks) else {
        return HlsCleanReport {
            cleaned_playlist: playlist.to_string(),
            stats: HlsCleanStats::default(),
        };
    };

    // Determine whether opening block (index 0) is an ambiguous candidate needing a 4KB TS probe:
    // exactly 1 text signal (e.g., DISCONTINUITY after block 0, or short duration <=35s),
    // not already >=2 signals, and there is a clear main block with >=3 segments to compare against.
    let mut probe_verdict: Option<(bool, String)> = None;
    if parsed.blocks.len() >= 2 {
        let b0 = &parsed.blocks[0];
        let (signals0, _) = evaluate_block_signals(0, parsed.blocks.len(), b0, &main_fp);
        if signals0 == 1 && b0.total_dur >= 2.0 && b0.total_dur <= 35.0 && b0.segments.len() <= 16 {
            let main_sample_url = parsed
                .blocks
                .iter()
                .enumerate()
                .skip(1)
                .filter(|(_, b)| matches_main(b, &main_fp) && b.total_dur >= 40.0)
                .max_by(|(_, a), (_, b)| a.total_dur.total_cmp(&b.total_dur))
                .and_then(|(_, b)| {
                    b.segments
                        .get(2)
                        .or_else(|| b.segments.first())
                        .and_then(|s| s.resolved_url.clone())
                });
            let head_sample_url = b0.segments.first().and_then(|s| s.resolved_url.clone());

            if let (Some(u0), Some(um)) = (head_sample_url, main_sample_url) {
                let (head_bytes, main_bytes) =
                    futures_util::future::join(fetch_head_4kb(u0), fetch_head_4kb(um)).await;
                if let (Some(b_head), Some(b_main)) = (head_bytes, main_bytes) {
                    let sig0 = parse_mpegts_signature(&b_head);
                    let sigm = parse_mpegts_signature(&b_main);
                    if let (Some(s0), Some(sm)) = (sig0, sigm) {
                        let mismatch = signatures_differ(&s0, &sm);
                        let reason = if mismatch {
                            format!(
                                "4KB TS 探针确认片头编码/分辨率突变 ({:?} vs {:?})",
                                s0.h264_dims.or(s0.video_stream_type.map(|t| (t as u32, 0))),
                                sm.h264_dims.or(sm.video_stream_type.map(|t| (t as u32, 0)))
                            )
                        } else {
                            "4KB TS 探针确认片头与正片一致，保守放行".into()
                        };
                        probe_verdict = Some((mismatch, reason));
                    }
                }
            }
        }
    }

    clean_internal(base_url, playlist, probe_verdict)
}

struct ParsedPlaylist<'a> {
    header_lines: Vec<&'a str>,
    blocks: Vec<SegmentBlock<'a>>,
    has_endlist: bool,
}

#[derive(Debug, Clone)]
struct MainFingerprint {
    host: String,
    dir_prefix: String,
    name_template: String,
    median_seg_dur: f64,
    total_playlist_dur: f64,
}

fn clean_internal(
    base_url: &Url,
    playlist: &str,
    opening_probe: Option<(bool, String)>,
) -> HlsCleanReport {
    if playlist.contains("#EXT-X-STREAM-INF") || !playlist.contains("#EXTINF:") {
        return HlsCleanReport {
            cleaned_playlist: playlist.to_string(),
            stats: HlsCleanStats::default(),
        };
    }

    let parsed = parse_playlist(base_url, playlist);
    let Some(main_fp) = dominant_fingerprint(&parsed.blocks) else {
        return HlsCleanReport {
            cleaned_playlist: playlist.to_string(),
            stats: HlsCleanStats::default(),
        };
    };

    if parsed.blocks.len() < 2 || main_fp.total_playlist_dur < 60.0 {
        return HlsCleanReport {
            cleaned_playlist: playlist.to_string(),
            stats: HlsCleanStats::default(),
        };
    }

    let mut drop_flags = vec![false; parsed.blocks.len()];
    let mut stats = HlsCleanStats::default();

    for (idx, block) in parsed.blocks.iter().enumerate() {
        // Hard guard: never drop long blocks (>45s) or final ending block unless strong ad keyword + template mismatch.
        if block.total_dur > 45.0 || block.segments.len() > 20 {
            continue;
        }
        let (mut score, mut block_reasons) =
            evaluate_block_signals(idx, parsed.blocks.len(), block, &main_fp);

        if idx == 0 {
            if let Some((mismatch, ref reason)) = opening_probe {
                stats.probe_triggered = true;
                if mismatch {
                    score += 1;
                    block_reasons.push(reason.clone());
                }
            }
        }

        // Prevent dropping trailing outro block unless it explicitly mutates host/template AND has ad keyword.
        if idx + 1 == parsed.blocks.len() && score < 3 {
            continue;
        }

        if score >= 2 {
            drop_flags[idx] = true;
            stats.removed_segments += block.segments.len();
            stats.skipped_duration_sec += block.total_dur;
            stats.reasons.extend(block_reasons);
        }
    }

    if stats.removed_segments == 0 {
        return HlsCleanReport {
            cleaned_playlist: playlist.to_string(),
            stats,
        };
    }

    // Circuit breaker: >12% of total duration or >180s removed -> abort and preserve original 100%!
    if stats.skipped_duration_sec > main_fp.total_playlist_dur * 0.12
        || stats.skipped_duration_sec > 180.0
    {
        stats.removed_segments = 0;
        stats.skipped_duration_sec = 0.0;
        stats.circuit_broken = true;
        stats
            .reasons
            .push("触发 12% 正片完整性熔断，已自动回退保留原始清单".into());
        return HlsCleanReport {
            cleaned_playlist: playlist.to_string(),
            stats,
        };
    }

    let mut out = String::with_capacity(playlist.len());
    for h in &parsed.header_lines {
        out.push_str(h);
        out.push('\n');
    }

    let mut emitted_blocks = 0usize;
    for (idx, block) in parsed.blocks.iter().enumerate() {
        if drop_flags[idx] {
            continue;
        }
        if emitted_blocks > 0 && block.has_leading_discontinuity {
            out.push_str("#EXT-X-DISCONTINUITY\n");
        }
        for seg in &block.segments {
            for pl in &seg.prefix_lines {
                out.push_str(pl);
                out.push('\n');
            }
            out.push_str(seg.uri_line);
            out.push('\n');
        }
        emitted_blocks += 1;
    }

    if parsed.has_endlist {
        out.push_str("#EXT-X-ENDLIST\n");
    }

    HlsCleanReport {
        cleaned_playlist: out,
        stats,
    }
}

fn evaluate_block_signals(
    idx: usize,
    total_blocks: usize,
    block: &SegmentBlock<'_>,
    main: &MainFingerprint,
) -> (u8, Vec<String>) {
    let mut score = 0u8;
    let mut reasons = Vec::new();

    // Signal A: Structural isolation via #EXT-X-DISCONTINUITY + typical ad duration 2.5s..=40s
    let isolated_mid = idx > 0
        && idx + 1 < total_blocks
        && block.has_leading_discontinuity
        && block.has_trailing_discontinuity;
    let isolated_head = idx == 0 && block.has_trailing_discontinuity;
    if (isolated_mid || isolated_head)
        && block.total_dur >= 2.5
        && block.total_dur <= 40.0
        && block.segments.len() <= 18
    {
        score += 1;
        reasons.push(format!(
            "DISCONTINUITY 孤立短块 ({:.1}s, {} 片)",
            block.total_dur,
            block.segments.len()
        ));
    }

    // Signal B: Host, parent directory, or filename template diverges from dominant main program
    let host_changed = !block.host.is_empty() && block.host != main.host;
    let dir_changed = block.dir_prefix != main.dir_prefix;
    let template_changed = block.name_template != main.name_template;
    if (host_changed || dir_changed || template_changed)
        && block.total_dur <= 42.0
        && block.segments.len() <= 18
    {
        score += 1;
        reasons.push(format!(
            "切片路径/命名模板偏离主片 ({}/{} vs {}/{})",
            block.dir_prefix, block.name_template, main.dir_prefix, main.name_template
        ));
    }

    // Signal C: High-confidence ad URL keyword OR strong segment duration outlier across block
    let keyword_hit = block.segments.iter().any(|s| {
        let lower = s.uri_line.to_ascii_lowercase();
        lower.contains("/ad/")
            || lower.contains("/ads/")
            || lower.contains("guanggao")
            || lower.contains("advert")
            || lower.contains("/promo/")
            || lower.contains("sponsor")
            || lower.starts_with("ad_")
            || lower.contains("/ad_")
            || lower.contains("_ad_")
    });

    let block_avg_dur = if block.segments.is_empty() {
        0.0
    } else {
        block.total_dur / block.segments.len() as f64
    };
    let dur_outlier = main.median_seg_dur >= 2.0
        && block.segments.len() >= 2
        && ((block_avg_dur < main.median_seg_dur * 0.45)
            || (block_avg_dur > main.median_seg_dur * 2.15));

    if keyword_hit {
        score += 1;
        reasons.push("切片路径命中高置信广告特征词".into());
    } else if dur_outlier && block.total_dur <= 38.0 {
        score += 1;
        reasons.push(format!(
            "分片均长偏离主片中位数 ({:.2}s vs {:.2}s)",
            block_avg_dur, main.median_seg_dur
        ));
    }

    (score, reasons)
}

fn matches_main(block: &SegmentBlock<'_>, main: &MainFingerprint) -> bool {
    block.host == main.host
        && block.dir_prefix == main.dir_prefix
        && block.name_template == main.name_template
}

fn dominant_fingerprint(blocks: &[SegmentBlock<'_>]) -> Option<MainFingerprint> {
    let total_playlist_dur: f64 = blocks.iter().map(|b| b.total_dur).sum();
    if total_playlist_dur <= 1.0 {
        return None;
    }

    let mut by_key: HashMap<(String, String, String), f64> = HashMap::new();
    for b in blocks {
        *by_key
            .entry((b.host.clone(), b.dir_prefix.clone(), b.name_template.clone()))
            .or_insert(0.0) += b.total_dur;
    }
    let ((host, dir_prefix, name_template), best_dur) = by_key
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))?;

    // Require clear majority (>75%) so playlists with intentionally varied CDNs are never misclassified.
    if best_dur / total_playlist_dur < 0.75 {
        return None;
    }

    let mut durs: Vec<f64> = blocks
        .iter()
        .filter(|b| b.host == host && b.dir_prefix == dir_prefix && b.name_template == name_template)
        .flat_map(|b| b.segments.iter().map(|s| s.duration_sec))
        .filter(|d| *d > 0.1)
        .collect();
    durs.sort_by(|a, b| a.total_cmp(b));
    let median_seg_dur = if durs.is_empty() {
        4.0
    } else {
        durs[durs.len() / 2]
    };

    Some(MainFingerprint {
        host,
        dir_prefix,
        name_template,
        median_seg_dur,
        total_playlist_dur,
    })
}

fn parse_playlist<'a>(base_url: &Url, playlist: &'a str) -> ParsedPlaylist<'a> {
    let mut header_lines = Vec::new();
    let mut segments: Vec<SegmentEntry<'a>> = Vec::new();
    let mut pending_prefix: Vec<&'a str> = Vec::new();
    let mut pending_dur = 0.0f64;
    let mut pending_disc = false;
    let mut in_body = false;
    let mut has_endlist = false;

    for line in playlist.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if t == "#EXT-X-ENDLIST" {
            has_endlist = true;
            continue;
        }
        if !in_body {
            if t.starts_with("#EXTINF:") || t == "#EXT-X-DISCONTINUITY" || !t.starts_with('#') {
                in_body = true;
            } else {
                header_lines.push(line);
                continue;
            }
        }
        if t == "#EXT-X-DISCONTINUITY" {
            pending_disc = true;
            continue;
        }
        if t.starts_with('#') {
            if let Some(rest) = t.strip_prefix("#EXTINF:") {
                if let Some(num) = rest.split(',').next().and_then(|n| n.trim().parse::<f64>().ok()) {
                    pending_dur = num;
                }
            }
            pending_prefix.push(line);
        } else {
            let resolved = base_url.join(t).ok();
            let (host, dir_prefix, name_template) = match &resolved {
                Some(u) => fingerprint_url(u),
                None => (String::new(), String::new(), normalize_template(t)),
            };
            segments.push(SegmentEntry {
                prefix_lines: std::mem::take(&mut pending_prefix),
                uri_line: line,
                resolved_url: resolved.map(|u| u.to_string()),
                host,
                dir_prefix,
                name_template,
                duration_sec: pending_dur,
                preceded_by_discontinuity: pending_disc,
            });
            pending_dur = 0.0;
            pending_disc = false;
        }
    }

    // Group contiguous segments into blocks whenever DISCONTINUITY OR host/dir/template mutates!
    let mut blocks: Vec<SegmentBlock<'a>> = Vec::new();
    for seg in segments {
        let split_needed = match blocks.last() {
            None => true,
            Some(last) => {
                seg.preceded_by_discontinuity
                    || last.host != seg.host
                    || last.dir_prefix != seg.dir_prefix
                    || last.name_template != seg.name_template
            }
        };
        if split_needed {
            if seg.preceded_by_discontinuity {
                if let Some(prev) = blocks.last_mut() {
                    prev.has_trailing_discontinuity = true;
                }
            }
            blocks.push(SegmentBlock {
                total_dur: seg.duration_sec,
                has_leading_discontinuity: seg.preceded_by_discontinuity,
                has_trailing_discontinuity: false,
                host: seg.host.clone(),
                dir_prefix: seg.dir_prefix.clone(),
                name_template: seg.name_template.clone(),
                segments: vec![seg],
            });
        } else if let Some(last) = blocks.last_mut() {
            last.total_dur += seg.duration_sec;
            last.segments.push(seg);
        }
    }

    ParsedPlaylist {
        header_lines,
        blocks,
        has_endlist,
    }
}

fn fingerprint_url(u: &Url) -> (String, String, String) {
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    let path = u.path();
    let (dir, file) = match path.rsplit_once('/') {
        Some((d, f)) => (d.to_string(), f),
        None => (String::new(), path),
    };
    (host, dir, normalize_template(file))
}

/// Replaces hex/digit runs in segment filenames with `{N}` so `seg_0001.ts` & `seg_0999.ts` share a template.
fn normalize_template(filename: &str) -> String {
    let mut out = String::with_capacity(filename.len());
    let mut in_digits = false;
    for ch in filename.chars() {
        if ch.is_ascii_digit() {
            if !in_digits {
                out.push_str("{N}");
                in_digits = true;
            }
        } else {
            in_digits = false;
            out.push(ch.to_ascii_lowercase());
        }
    }
    out
}

// ==================== Zero-Dependency 4KB MPEG-TS PAT/PMT/H.264 SPS Parser ====================

fn signatures_differ(a: &TsStreamSignature, b: &TsStreamSignature) -> bool {
    if let (Some(ta), Some(tb)) = (a.video_stream_type, b.video_stream_type) {
        if ta != tb {
            return true;
        }
    }
    if let (Some(da), Some(db)) = (a.h264_dims, b.h264_dims) {
        if da != db {
            return true;
        }
    }
    if let (Some(pa), Some(pb)) = (a.video_pid, b.video_pid) {
        if pa != pb {
            return true;
        }
    }
    false
}

/// Parses PAT, PMT, video codec stream_type, and H.264 SPS dimensions from the first <=4KB of an MPEG-TS segment.
pub fn parse_mpegts_signature(bytes: &[u8]) -> Option<TsStreamSignature> {
    // Locate 188-byte sync alignment (0x47).
    let start = (0..bytes.len().min(376)).find(|&i| {
        bytes[i] == 0x47 && (i + 188 >= bytes.len() || bytes[i + 188] == 0x47)
    })?;

    let mut pmt_pid: Option<u16> = None;
    let mut video_pid: Option<u16> = None;
    let mut video_stream_type: Option<u8> = None;
    let mut video_pes = Vec::new();

    let mut pos = start;
    while pos + 188 <= bytes.len() {
        let pkt = &bytes[pos..pos + 188];
        pos += 188;
        if pkt[0] != 0x47 {
            continue;
        }
        let pusi = (pkt[1] & 0x40) != 0;
        let pid = (((pkt[1] & 0x1F) as u16) << 8) | (pkt[2] as u16);
        let afc = (pkt[3] >> 4) & 0x03;
        if afc == 0 || afc == 2 {
            continue;
        }
        let mut off = 4usize;
        if afc == 3 {
            let afl = pkt[4] as usize;
            off = 5 + afl;
        }
        if off >= 188 {
            continue;
        }
        let payload = &pkt[off..];

        // PAT (PID 0x0000)
        if pid == 0 && pmt_pid.is_none() && pusi && !payload.is_empty() {
            let ptr = payload[0] as usize;
            if 1 + ptr + 12 <= payload.len() {
                let sec = &payload[1 + ptr..];
                if sec[0] == 0x00 {
                    let sec_len = ((((sec[1] & 0x0F) as usize) << 8) | sec[2] as usize)
                        .min(sec.len().saturating_sub(3));
                    let mut i = 8usize;
                    while i + 4 <= 3 + sec_len.saturating_sub(4) {
                        let prog_num = ((sec[i] as u16) << 8) | sec[i + 1] as u16;
                        let prog_pid = (((sec[i + 2] & 0x1F) as u16) << 8) | sec[i + 3] as u16;
                        if prog_num != 0 {
                            pmt_pid = Some(prog_pid);
                            break;
                        }
                        i += 4;
                    }
                }
            }
            continue;
        }

        // PMT
        if Some(pid) == pmt_pid && video_pid.is_none() && pusi && !payload.is_empty() {
            let ptr = payload[0] as usize;
            if 1 + ptr + 12 <= payload.len() {
                let sec = &payload[1 + ptr..];
                if sec[0] == 0x02 {
                    let sec_len = ((((sec[1] & 0x0F) as usize) << 8) | sec[2] as usize)
                        .min(sec.len().saturating_sub(3));
                    let prog_info_len = (((sec[10] & 0x0F) as usize) << 8) | sec[11] as usize;
                    let mut i = 12 + prog_info_len;
                    let end = (3 + sec_len).saturating_sub(4).min(sec.len());
                    while i + 5 <= end {
                        let st = sec[i];
                        let es_pid = (((sec[i + 1] & 0x1F) as u16) << 8) | sec[i + 2] as u16;
                        let es_info_len = (((sec[i + 3] & 0x0F) as usize) << 8) | sec[i + 4] as usize;
                        if matches!(st, 0x1B | 0x24 | 0x02 | 0x10) {
                            video_stream_type = Some(st);
                            video_pid = Some(es_pid);
                            break;
                        }
                        i += 5 + es_info_len;
                    }
                }
            }
            continue;
        }

        // Collect elementary video stream bytes to scan for H.264 SPS NAL unit (type 7)
        if Some(pid) == video_pid && video_stream_type == Some(0x1B) && video_pes.len() < 1536 {
            if pusi && payload.len() >= 9 && payload[0] == 0 && payload[1] == 0 && payload[2] == 1 {
                let pes_hdr_len = payload[8] as usize;
                let es_start = 9 + pes_hdr_len;
                if es_start < payload.len() {
                    video_pes.extend_from_slice(&payload[es_start..]);
                }
            } else {
                video_pes.extend_from_slice(payload);
            }
        }
    }

    if pmt_pid.is_none() && video_pid.is_none() {
        return None;
    }

    let h264_dims = if video_stream_type == Some(0x1B) {
        extract_h264_sps_dims(&video_pes)
    } else {
        None
    };

    Some(TsStreamSignature {
        video_stream_type,
        video_pid,
        pmt_pid,
        h264_dims,
    })
}

fn extract_h264_sps_dims(annex_b: &[u8]) -> Option<(u32, u32)> {
    let mut i = 0usize;
    while i + 4 < annex_b.len() {
        let sc_len = if annex_b[i] == 0 && annex_b[i + 1] == 0 && annex_b[i + 2] == 1 {
            3
        } else if i + 5 < annex_b.len()
            && annex_b[i] == 0
            && annex_b[i + 1] == 0
            && annex_b[i + 2] == 0
            && annex_b[i + 3] == 1
        {
            4
        } else {
            i += 1;
            continue;
        };

        let nal_start = i + sc_len;
        let nal_type = annex_b[nal_start] & 0x1F;
        if nal_type == 7 && nal_start + 4 < annex_b.len() {
            // Strip emulation prevention bytes (0x00 0x00 0x03 -> 0x00 0x00)
            let mut rbsp = Vec::with_capacity(64);
            let mut j = nal_start + 1;
            let limit = (nal_start + 96).min(annex_b.len());
            while j < limit {
                if j + 2 < limit && annex_b[j] == 0 && annex_b[j + 1] == 0 && annex_b[j + 2] == 3 {
                    rbsp.push(0);
                    rbsp.push(0);
                    j += 3;
                } else {
                    rbsp.push(annex_b[j]);
                    j += 1;
                }
            }
            if let Some(dims) = parse_h264_sps_rbsp(&rbsp) {
                return Some(dims);
            }
        }
        i = nal_start + 1;
    }
    None
}

struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, bit_pos: 0 }
    }
    fn read_bit(&mut self) -> Option<u32> {
        let byte_idx = self.bit_pos / 8;
        if byte_idx >= self.data.len() {
            return None;
        }
        let bit_idx = 7 - (self.bit_pos % 8);
        self.bit_pos += 1;
        Some(((self.data[byte_idx] >> bit_idx) & 1) as u32)
    }
    fn read_bits(&mut self, n: usize) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            v = (v << 1) | self.read_bit()?;
        }
        Some(v)
    }
    fn read_ue(&mut self) -> Option<u32> {
        let mut zeros = 0usize;
        while zeros < 31 {
            if self.read_bit()? == 0 {
                zeros += 1;
            } else {
                break;
            }
        }
        let suffix = if zeros > 0 { self.read_bits(zeros)? } else { 0 };
        Some(((1u32 << zeros) - 1) + suffix)
    }
    fn read_se(&mut self) -> Option<i32> {
        let code = self.read_ue()?;
        let val = ((code + 1) / 2) as i32;
        Some(if code % 2 == 0 { -val } else { val })
    }
}

fn parse_h264_sps_rbsp(rbsp: &[u8]) -> Option<(u32, u32)> {
    let mut r = BitReader::new(rbsp);
    let profile_idc = r.read_bits(8)?;
    let _constraints = r.read_bits(8)?;
    let _level_idc = r.read_bits(8)?;
    let _sps_id = r.read_ue()?;

    let mut chroma_format_idc = 1u32;
    if matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134
    ) {
        chroma_format_idc = r.read_ue()?;
        if chroma_format_idc == 3 {
            let _separate_colour_plane = r.read_bit()?;
        }
        let _bit_depth_luma = r.read_ue()?;
        let _bit_depth_chroma = r.read_ue()?;
        let _qpprime = r.read_bit()?;
        let seq_scaling = r.read_bit()?;
        if seq_scaling == 1 {
            let count = if chroma_format_idc != 3 { 8 } else { 12 };
            for i in 0..count {
                if r.read_bit()? == 1 {
                    let size = if i < 6 { 16 } else { 64 };
                    let mut last_scale = 8i32;
                    let mut next_scale = 8i32;
                    for _ in 0..size {
                        if next_scale != 0 {
                            let delta = r.read_se()?;
                            next_scale = (last_scale + delta + 256) % 256;
                        }
                        last_scale = if next_scale == 0 { last_scale } else { next_scale };
                    }
                }
            }
        }
    }

    let _log2_max_frame_num = r.read_ue()?;
    let pic_order_cnt_type = r.read_ue()?;
    if pic_order_cnt_type == 0 {
        let _log2_max_poc = r.read_ue()?;
    } else if pic_order_cnt_type == 1 {
        let _delta = r.read_bit()?;
        let _off_non_ref = r.read_se()?;
        let _off_top_bot = r.read_se()?;
        let num_ref = r.read_ue()?;
        for _ in 0..num_ref.min(256) {
            let _ = r.read_se()?;
        }
    }
    let _max_num_ref = r.read_ue()?;
    let _gaps = r.read_bit()?;
    let pic_w_mbs = r.read_ue()? + 1;
    let pic_h_map_units = r.read_ue()? + 1;
    let frame_mbs_only = r.read_bit()?;
    if frame_mbs_only == 0 {
        let _mb_adaptive = r.read_bit()?;
    }
    let _direct_8x8 = r.read_bit()?;
    let mut width = pic_w_mbs * 16;
    let mut height = (2 - frame_mbs_only) * pic_h_map_units * 16;

    if r.read_bit()? == 1 {
        let left = r.read_ue()?;
        let right = r.read_ue()?;
        let top = r.read_ue()?;
        let bottom = r.read_ue()?;
        let crop_unit_x = if chroma_format_idc == 0 || chroma_format_idc == 3 { 1 } else { 2 };
        let crop_unit_y = (if chroma_format_idc == 1 { 2 } else { 1 }) * (2 - frame_mbs_only);
        width = width.saturating_sub((left + right) * crop_unit_x);
        height = height.saturating_sub((top + bottom) * crop_unit_y);
    }

    if (64..=8192).contains(&width) && (64..=4320).contains(&height) {
        Some((width, height))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_mock_playlist(blocks: &[(&str, usize, f64, bool)]) -> String {
        let mut s = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n");
        let mut seq = 1usize;
        for (i, (prefix, count, dur, disc)) in blocks.iter().enumerate() {
            if i > 0 && *disc {
                s.push_str("#EXT-X-DISCONTINUITY\n");
            }
            for _ in 0..*count {
                s.push_str(&format!("#EXTINF:{dur:.2},\n{prefix}{seq:04}.ts\n"));
                seq += 1;
            }
        }
        s.push_str("#EXT-X-ENDLIST\n");
        s
    }

    /// Constructs a valid 3-packet MPEG-TS buffer (PAT + PMT + H.264 SPS) for probe testing.
    fn build_mock_ts(video_pid: u16, width_mbs: u32, height_mbs: u32) -> Vec<u8> {
        let mut out = Vec::new();
        // Packet 1: PAT -> program 1 -> PMT PID 0x0100
        let mut pat = [0xFFu8; 188];
        pat[0] = 0x47;
        pat[1] = 0x40; // PUSI=1, PID=0
        pat[2] = 0x00;
        pat[3] = 0x10;
        pat[4] = 0x00; // pointer
        pat[5] = 0x00; // table_id PAT
        pat[6] = 0xB0;
        pat[7] = 0x0D; // section_length = 13
        pat[8..13].copy_from_slice(&[0x00, 0x01, 0xC1, 0x00, 0x00]);
        pat[13] = 0x00;
        pat[14] = 0x01; // program 1
        pat[15] = 0xE1; // PMT PID 0x0100
        pat[16] = 0x00;
        out.extend_from_slice(&pat);

        // Packet 2: PMT (PID 0x0100) -> H.264 (0x1B) on video_pid
        let mut pmt = [0xFFu8; 188];
        pmt[0] = 0x47;
        pmt[1] = 0x41;
        pmt[2] = 0x00;
        pmt[3] = 0x10;
        pmt[4] = 0x00;
        pmt[5] = 0x02; // table_id PMT
        pmt[6] = 0xB0;
        pmt[7] = 0x12; // section_length = 18
        pmt[8..17].copy_from_slice(&[0x00, 0x01, 0xC1, 0x00, 0x00, 0xE1, 0x00, 0xF0, 0x00]);
        pmt[17] = 0x1B; // H.264
        pmt[18] = 0xE0 | ((video_pid >> 8) as u8 & 0x1F);
        pmt[19] = (video_pid & 0xFF) as u8;
        pmt[20] = 0xF0;
        pmt[21] = 0x00;
        out.extend_from_slice(&pmt);

        // Packet 3: Video PES containing Annex-B H.264 Baseline SPS (profile 66)
        let mut sps_bits = Vec::new();
        fn push_bits(bits: &mut Vec<u8>, val: u32, n: usize) {
            for i in (0..n).rev() {
                bits.push(((val >> i) & 1) as u8);
            }
        }
        fn push_ue(bits: &mut Vec<u8>, val: u32) {
            let code = val + 1;
            let len = 32 - code.leading_zeros() as usize;
            for _ in 0..(len - 1) {
                bits.push(0);
            }
            push_bits(bits, code, len);
        }
        push_bits(&mut sps_bits, 66, 8); // Baseline profile
        push_bits(&mut sps_bits, 0, 8);  // constraints
        push_bits(&mut sps_bits, 31, 8); // level 3.1
        push_ue(&mut sps_bits, 0);       // sps_id
        push_ue(&mut sps_bits, 0);       // log2_max_frame_num_minus4
        push_ue(&mut sps_bits, 0);       // pic_order_cnt_type
        push_ue(&mut sps_bits, 0);       // log2_max_poc
        push_ue(&mut sps_bits, 2);       // max_num_ref_frames
        push_bits(&mut sps_bits, 0, 1);  // gaps
        push_ue(&mut sps_bits, width_mbs - 1);
        push_ue(&mut sps_bits, height_mbs - 1);
        push_bits(&mut sps_bits, 1, 1);  // frame_mbs_only
        push_bits(&mut sps_bits, 1, 1);  // direct_8x8
        push_bits(&mut sps_bits, 0, 1);  // no crop
        while sps_bits.len() % 8 != 0 {
            sps_bits.push(0);
        }
        let mut rbsp = Vec::new();
        for ch in sps_bits.chunks(8) {
            let mut b = 0u8;
            for bit in ch {
                b = (b << 1) | *bit;
            }
            rbsp.push(b);
        }

        let mut vid = [0xFFu8; 188];
        vid[0] = 0x47;
        vid[1] = 0x40 | ((video_pid >> 8) as u8 & 0x1F);
        vid[2] = (video_pid & 0xFF) as u8;
        vid[3] = 0x10;
        // PES header (9 bytes) + Annex-B start code + NAL header (0x67) + RBSP
        let mut payload = vec![0, 0, 1, 0xE0, 0, 0, 0x80, 0, 0, 0, 0, 0, 1, 0x67];
        payload.extend_from_slice(&rbsp);
        vid[4..4 + payload.len()].copy_from_slice(&payload);
        out.extend_from_slice(&vid);
        out
    }

    #[test]
    fn removes_preroll_and_midroll_and_silent_template_mutation_ads() {
        let base = Url::parse("https://cdn.example.com/vod/ep1/index.m3u8").unwrap();
        let m3u8 = build_mock_playlist(&[
            ("https://ad.cdn.test/ads/pre_", 3, 4.0, false), // Pre-roll (DISCONTINUITY + host/template + keyword)
            ("seg_", 50, 5.0, true),                         // Main part 1 (250s)
            ("promo/ad_mid_", 3, 4.0, true),                 // Mid-roll with DISCONTINUITY
            ("seg_", 50, 5.0, true),                         // Main part 2 (250s)
            ("guanggao/slot_", 2, 5.0, false),               // Silent injection WITHOUT DISCONTINUITY!
            ("seg_", 40, 5.0, false),                        // Main part 3 (200s)
        ]);
        let rep = clean_m3u8_playlist(&base, &m3u8);
        assert!(!rep.stats.circuit_broken);
        assert_eq!(rep.stats.removed_segments, 8);
        assert!((rep.stats.skipped_duration_sec - 34.0).abs() < 0.01);
        assert!(!rep.cleaned_playlist.contains("pre_"));
        assert!(!rep.cleaned_playlist.contains("ad_mid_"));
        assert!(!rep.cleaned_playlist.contains("guanggao/"));
        assert!(rep.cleaned_playlist.contains("seg_"));
    }

    #[tokio::test]
    async fn opening_4kb_ts_probe_strips_resolution_mismatch_and_keeps_matching_stream() {
        let base = Url::parse("https://cdn.example.com/vod/ep1/index.m3u8").unwrap();
        // Same dir & template ("seg_"), ONLY 1 text signal (DISCONTINUITY after 12s block 0) -> triggers probe!
        let m3u8 = build_mock_playlist(&[("seg_", 3, 4.0, false), ("seg_", 80, 4.0, true)]);

        let ts_720p = build_mock_ts(0x0101, 80, 45);  // 1280x720
        let ts_1080p = build_mock_ts(0x0101, 120, 68); // 1920x1088

        // Case 1: Opening is 720p ad while main is 1080p -> MUST remove opening!
        let rep_mismatch = clean_m3u8_playlist_with_probe(&base, &m3u8, |u| {
            let a = ts_720p.clone();
            let b = ts_1080p.clone();
            async move {
                if u.ends_with("seg_0001.ts") { Some(a) } else { Some(b) }
            }
        })
        .await;
        assert!(rep_mismatch.stats.probe_triggered);
        assert_eq!(rep_mismatch.stats.removed_segments, 3);
        assert!(!rep_mismatch.cleaned_playlist.contains("seg_0001.ts"));

        // Case 2: Both opening and main are 1080p -> MUST preserve conservatively!
        let rep_same = clean_m3u8_playlist_with_probe(&base, &m3u8, |_| {
            let b = ts_1080p.clone();
            async move { Some(b) }
        })
        .await;
        assert!(rep_same.stats.probe_triggered);
        assert_eq!(rep_same.stats.removed_segments, 0);
        assert!(rep_same.cleaned_playlist.contains("seg_0001.ts"));
    }

    #[test]
    fn circuit_breaker_protects_playlist_when_removal_exceeds_12_percent() {
        let base = Url::parse("https://cdn.example.com/vod/short/index.m3u8").unwrap();
        // Short 90s clip with 20s suspect block (>12%) -> must trip circuit breaker and keep original intact!
        let m3u8 = build_mock_playlist(&[
            ("seg_", 10, 4.0, false),
            ("other/clip_", 5, 4.0, true), // 20s out of 100s = 20% > 12%
            ("seg_", 10, 4.0, true),
        ]);
        let rep = clean_m3u8_playlist(&base, &m3u8);
        assert!(rep.stats.circuit_broken);
        assert_eq!(rep.stats.removed_segments, 0);
        assert_eq!(rep.cleaned_playlist, m3u8);
    }
}
