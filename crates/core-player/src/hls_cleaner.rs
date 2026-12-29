//! Precision lossless HLS (M3U8) ad-slice purification engine (v2) shared across Web & Desktop.
//!
//! Standards basis: RFC 8216 (HLS), ISO/IEC 13818-1 (MPEG-TS / PES PTS), ITU-T H.264 & H.265 (SPS).
//!
//! Conservative safeguards; heuristics do not establish authorization or guarantee zero false positives:
//! 1. Majority main-program profiling (>75% total duration establishes host/dir/template/median dur/key/map).
//! 2. Multi-signal independent evidence voting (need >= 2 signals to delete any block):
//!    - Signal A: `#EXT-X-DISCONTINUITY` structural isolation (pre-roll or mid-roll, 2.0s..=45s, <=20 segs)
//!    - Signal B: Host, parent dir, filename template, or stable `#EXT-X-KEY` / `#EXT-X-MAP` mutation
//!    - Signal C: High-confidence ad URL keyword or strong segment duration outlier
//!    - Signal D: Concurrent 8KB MPEG-TS 4D binary probe across ALL suspicious pre-roll & mid-roll blocks
//!      (anti-PNG/GIF header sync, PAT/PMT video+audio signature, H.264 & HEVC SPS dims, 33-bit 90kHz PTS reset)
//!    - Signal E: Explicit SCTE-35 / `#EXT-X-CUE-OUT` / `#EXT-X-DATERANGE(SCTE35-OUT)` ad intervals
//!    - Stealth sequence-jump isolation: `+1` main sequence jumping >50 for 1..=18 segs then resuming `prev + 1`
//! 3. RFC 8216 `#EXT-X-KEY` / `#EXT-X-MAP` strict state restoration across dropped ad blocks.
//! 4. Smart paired `#EXT-X-DISCONTINUITY` closure when adjacent retained main blocks prove continuous PTS & codec.
//! 5. Hard circuit breaker: never delete any block > 45s (>20 segs), and abort cleanly returning the untouched
//!    original playlist if cumulative removed duration exceeds 12% of total duration or 180s.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use url::Url;

const MAX_PROBE_CANDIDATES: usize = 6;
const MAX_AD_BLOCK_DUR_SEC: f64 = 45.0;
const MAX_AD_BLOCK_SEGS: usize = 20;
const MIN_PROBE_BLOCK_DUR_SEC: f64 = 2.0;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HlsCleanStats {
    pub removed_segments: usize,
    pub skipped_duration_sec: f64,
    pub circuit_broken: bool,
    pub probe_triggered: bool,
    pub reasons: Vec<String>,
    #[serde(default)]
    pub safety_state: String,
    #[serde(default)]
    pub timeline: Option<HlsTimelineMap>,
}

/// A content-time mapping: no URL, credential or media bytes are exposed.
/// The caller must associate the map with the exact media session/manifest revision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HlsTimelineMap {
    pub original_duration_sec: f64,
    pub playback_duration_sec: f64,
    pub retained: Vec<RetainedTimeRange>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetainedTimeRange {
    pub original_start_sec: f64,
    pub original_end_sec: f64,
    pub playback_start_sec: f64,
    pub playback_end_sec: f64,
}
impl HlsTimelineMap {
    pub fn to_original(&self, playback_sec: f64) -> Option<f64> {
        if !playback_sec.is_finite() || playback_sec < 0.0 || playback_sec > self.playback_duration_sec { return None; }
        let range = self.retained.iter().find(|r| playback_sec >= r.playback_start_sec && playback_sec < r.playback_end_sec)
            .or_else(|| self.retained.last().filter(|r| playback_sec == r.playback_end_sec))?;
        Some(range.original_start_sec + playback_sec - range.playback_start_sec)
    }
    pub fn to_playback(&self, original_sec: f64) -> Option<f64> {
        if !original_sec.is_finite() || original_sec < 0.0 || original_sec > self.original_duration_sec { return None; }
        let range = self.retained.iter().find(|r| original_sec >= r.original_start_sec && original_sec < r.original_end_sec)
            .or_else(|| self.retained.last().filter(|r| original_sec == self.original_duration_sec && original_sec == r.original_end_sec))?;
        Some(range.playback_start_sec + original_sec - range.original_start_sec)
    }
}

/// Classify only finite, unencrypted, simple VOD playlists as eligible for
/// an explicitly authorized caller's editing workflow. Live, encrypted, partial,
/// byte-range, master and malformed manifests are passed through unchanged.
fn simple_vod_durations(playlist: &str) -> Option<Vec<f64>> {
    let mut durations = Vec::new();
    let mut pending = None;
    let mut end = false;
    let mut lines = playlist.trim_start_matches('\u{feff}').lines();
    if lines.next()?.trim() != "#EXTM3U" { return None; }
    for line in lines {
        let line = line.trim();
        if line.is_empty() { continue; }
        if end { return None; }
        if line == "#EXT-X-ENDLIST" { end = true; continue; }
        if ["#EXT-X-STREAM-INF", "#EXT-X-I-FRAME", "#EXT-X-PART", "#EXT-X-PRELOAD-HINT",
            "#EXT-X-SERVER-CONTROL", "#EXT-X-SKIP", "#EXT-X-BYTERANGE", "#EXT-X-SESSION-KEY",
            "#EXT-X-MAP", "#EXT-X-MEDIA:", "#EXT-X-GAP"].iter().any(|t| line.starts_with(t)) {
            return None;
        }
        if line.starts_with("#EXT-X-KEY:") && !line.eq_ignore_ascii_case("#EXT-X-KEY:METHOD=NONE") {
            return None;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let d = rest.split(',').next()?.trim().parse::<f64>().ok()?;
            if !d.is_finite() || d <= 0.0 || pending.is_some() { return None; }
            pending = Some(d);
        } else if !line.starts_with('#') {
            durations.push(pending.take()?);
        }
    }
    if !end || pending.is_some() || durations.is_empty() { return None; }
    let total: f64 = durations.iter().sum();
    if !total.is_finite() { return None; }
    Some(durations)
}

pub fn preserve_hls_manifest(playlist: &str) -> HlsCleanReport {
    let timeline = simple_vod_durations(playlist).map(|durations| {
        let total = durations.iter().sum();
        HlsTimelineMap { original_duration_sec: total, playback_duration_sec: total,
            retained: vec![RetainedTimeRange { original_start_sec: 0.0, original_end_sec: total,
                playback_start_sec: 0.0, playback_end_sec: total }] }
    });
    HlsCleanReport {
        cleaned_playlist: playlist.to_string(),
        stats: HlsCleanStats {
            safety_state: if timeline.is_some() { "unchanged".into() } else { "protected_passthrough".into() },
            timeline, ..Default::default()
        },
    }
}

fn timeline_after_selection(blocks: &[SegmentBlock<'_>], drop_flags: &[bool]) -> HlsTimelineMap {
    let (mut original, mut playback) = (0.0, 0.0);
    let mut retained: Vec<RetainedTimeRange> = Vec::new();
    for (block, drop) in blocks.iter().zip(drop_flags) {
        let length = block.total_dur;
        if !drop {
            if let Some(last) = retained.last_mut().filter(|r| r.original_end_sec == original) {
                last.original_end_sec += length;
                last.playback_end_sec += length;
            } else {
                retained.push(RetainedTimeRange { original_start_sec: original, original_end_sec: original + length,
                    playback_start_sec: playback, playback_end_sec: playback + length });
            }
            playback += length;
        }
        original += length;
    }
    HlsTimelineMap { original_duration_sec: original, playback_duration_sec: playback, retained }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HlsCleanReport {
    pub cleaned_playlist: String,
    pub stats: HlsCleanStats,
}

#[derive(Debug, Clone)]
struct SegmentEntry<'a> {
    prefix_lines: Vec<&'a str>,
    cue_in_lines: Vec<&'a str>,
    uri_line: &'a str,
    resolved_url: Option<String>,
    host: String,
    dir_prefix: String,
    name_template: String,
    seq_num: Option<u64>,
    duration_sec: f64,
    preceded_by_discontinuity: bool,
    active_key: Option<&'a str>,
    active_map: Option<&'a str>,
    explicit_ad_cue: bool,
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
    active_key: Option<&'a str>,
    active_map: Option<&'a str>,
    has_explicit_ad_cue: bool,
    is_seq_jump_stealth: bool,
}

/// 4D binary MPEG-TS probe fingerprint parsed from <=8KB segment head with zero external dependencies.
#[derive(Debug, Clone, PartialEq)]
pub struct TsProbeFingerprint {
    pub video_stream_type: Option<u8>, // 0x1B = H.264, 0x24 = HEVC
    pub video_pid: Option<u16>,
    pub audio_stream_type: Option<u8>, // 0x0F = AAC, 0x81 = AC-3, 0x03/0x04 = MP3
    pub audio_pid: Option<u16>,
    pub pmt_pid: Option<u16>,
    /// Decoded video dimensions from H.264 (NAL type 7) or HEVC (NAL type 33) SPS.
    pub video_dims: Option<(u32, u32)>,
    /// Legacy alias mirroring `video_dims` for H.264/HEVC callers.
    pub h264_dims: Option<(u32, u32)>,
    /// First 33-bit 90kHz video PES PTS converted to seconds (`pts / 90000.0`).
    pub first_video_pts_sec: Option<f64>,
}

/// Backwards-compatible alias for `TsProbeFingerprint`.
pub type TsStreamSignature = TsProbeFingerprint;

/// Pure text-signal synchronous cleaning (no network I/O).
pub fn clean_m3u8_playlist(base_url: &Url, playlist: &str) -> HlsCleanReport {
    let empty_sigs = HashMap::new();
    let empty_verdicts = HashMap::new();
    clean_internal(base_url, playlist, &empty_sigs, &empty_verdicts, false)
}

/// Full cleaning with concurrent 8KB MPEG-TS 4D probe across ALL suspicious pre-roll & mid-roll blocks.
/// The caller supplies `fetch_head_bytes(url)` so SSRF validation, caching, and HTTP pooling stay centralized.
pub async fn clean_m3u8_playlist_with_probe<F, Fut>(
    base_url: &Url,
    playlist: &str,
    fetch_head_bytes: F,
) -> HlsCleanReport
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Option<Vec<u8>>>,
{
    if simple_vod_durations(playlist).is_none() {
        return preserve_hls_manifest(playlist);
    }

    let parsed = parse_playlist(base_url, playlist);
    let Some(main_fp) = dominant_fingerprint(&parsed.blocks) else {
        return preserve_hls_manifest(playlist);
    };

    if parsed.blocks.len() < 2 || main_fp.total_playlist_dur < 60.0 {
        return preserve_hls_manifest(playlist);
    }

    // Collect up to 6 suspicious candidate blocks across the entire playlist (pre-roll & mid-roll).
    // Prioritize ambiguous signals == 1 blocks first, then signals >= 2 blocks (for neighbor PTS closure).
    let mut ambiguous_candidates: Vec<usize> = Vec::new();
    let mut confirmed_candidates: Vec<usize> = Vec::new();

    for (idx, block) in parsed.blocks.iter().enumerate() {
        if block.total_dur < MIN_PROBE_BLOCK_DUR_SEC
            || block.total_dur > MAX_AD_BLOCK_DUR_SEC
            || block.segments.len() > MAX_AD_BLOCK_SEGS
        {
            continue;
        }
        let (score, _) = evaluate_block_signals(idx, parsed.blocks.len(), block, &main_fp);
        if score == 1 {
            ambiguous_candidates.push(idx);
        } else if score >= 2 {
            confirmed_candidates.push(idx);
        }
    }

    let mut candidate_indices = Vec::with_capacity(MAX_PROBE_CANDIDATES);
    for idx in ambiguous_candidates
        .into_iter()
        .chain(confirmed_candidates.into_iter())
    {
        if candidate_indices.len() >= MAX_PROBE_CANDIDATES {
            break;
        }
        candidate_indices.push(idx);
    }

    if candidate_indices.is_empty() {
        let empty_sigs = HashMap::new();
        let empty_verdicts = HashMap::new();
        return clean_internal(base_url, playlist, &empty_sigs, &empty_verdicts, false);
    }

    // Main reference segment from the longest dominant main-program block.
    let main_sample_url = parsed
        .blocks
        .iter()
        .filter(|b| matches_main(b, &main_fp) && b.total_dur >= 40.0)
        .max_by(|a, b| a.total_dur.total_cmp(&b.total_dur))
        .or_else(|| {
            parsed
                .blocks
                .iter()
                .filter(|b| matches_main(b, &main_fp))
                .max_by(|a, b| a.total_dur.total_cmp(&b.total_dur))
        })
        .and_then(|b| {
            b.segments
                .get(2)
                .or_else(|| b.segments.first())
                .and_then(|s| s.resolved_url.clone())
        });

    let candidate_set: HashSet<usize> = candidate_indices.iter().copied().collect();

    // Gather deduplicated probe URLs: main ref + each candidate first seg + adjacent non-candidate neighbor segs.
    let mut unique_urls: Vec<String> = Vec::new();
    let mut seen_urls: HashSet<String> = HashSet::new();
    let mut push_url = |u: Option<String>| {
        if let Some(url_str) = u {
            if seen_urls.insert(url_str.clone()) {
                unique_urls.push(url_str);
            }
        }
    };

    push_url(main_sample_url.clone());

    for &idx in &candidate_indices {
        push_url(
            parsed.blocks[idx]
                .segments
                .first()
                .and_then(|s| s.resolved_url.clone()),
        );
        if let Some(prev_idx) = find_neighbor_main_idx(&parsed.blocks, idx, false, &candidate_set) {
            push_url(
                parsed.blocks[prev_idx]
                    .segments
                    .last()
                    .and_then(|s| s.resolved_url.clone()),
            );
        }
        if let Some(next_idx) = find_neighbor_main_idx(&parsed.blocks, idx, true, &candidate_set) {
            push_url(
                parsed.blocks[next_idx]
                    .segments
                    .first()
                    .and_then(|s| s.resolved_url.clone()),
            );
        }
    }

    // Concurrently probe all unique URLs via futures_util::future::join_all.
    let futs = unique_urls.iter().map(|u| fetch_head_bytes(u.clone()));
    let fetched = futures_util::future::join_all(futs).await;

    let mut probe_sigs: HashMap<String, TsProbeFingerprint> = HashMap::new();
    for (url_str, bytes_opt) in unique_urls.into_iter().zip(fetched.into_iter()) {
        if let Some(bytes) = bytes_opt {
            if let Some(sig) = parse_mpegts_signature(&bytes) {
                probe_sigs.insert(url_str, sig);
            }
        }
    }

    let main_sig = main_sample_url
        .as_ref()
        .and_then(|u| probe_sigs.get(u))
        .cloned();

    let mut probe_verdicts: HashMap<usize, (bool, String)> = HashMap::new();
    let mut any_probe_evaluated = false;

    for &idx in &candidate_indices {
        let block = &parsed.blocks[idx];
        let Some(cand_url) = block.segments.first().and_then(|s| s.resolved_url.as_ref()) else {
            continue;
        };
        let Some(cand_sig) = probe_sigs.get(cand_url) else {
            continue;
        };

        let prev_block = find_neighbor_main_idx(&parsed.blocks, idx, false, &candidate_set)
            .map(|p| &parsed.blocks[p]);
        let next_block = find_neighbor_main_idx(&parsed.blocks, idx, true, &candidate_set)
            .map(|n| &parsed.blocks[n]);

        let prev_last_seg = prev_block.and_then(|b| b.segments.last());
        let prev_sig = prev_last_seg
            .and_then(|s| s.resolved_url.as_ref())
            .and_then(|u| probe_sigs.get(u));
        let next_sig = next_block
            .and_then(|b| b.segments.first())
            .and_then(|s| s.resolved_url.as_ref())
            .and_then(|u| probe_sigs.get(u));

        let ref_sig = main_sig.as_ref().or(prev_sig).or(next_sig);
        let Some(ref_sig) = ref_sig else {
            continue;
        };
        any_probe_evaluated = true;

        // 1. Video codec / resolution / PID / audio signature divergence
        if signatures_differ(cand_sig, ref_sig) {
            let reason = format!(
                "8KB TS 探针确认编码/分辨率/音频签名突变 (video={:?}/{:?}, audio={:?} vs main={:?}/{:?}, audio={:?})",
                cand_sig.video_stream_type,
                cand_sig.video_dims,
                cand_sig.audio_stream_type,
                ref_sig.video_stream_type,
                ref_sig.video_dims,
                ref_sig.audio_stream_type,
            );
            probe_verdicts.insert(idx, (true, reason));
            continue;
        }

        // 2. Mid-roll 33-bit 90kHz PES PTS timeline reset/jump + main timeline recovery
        if idx > 0 {
            if let (Some(prev_seg), Some(p_sig), Some(c_pts)) =
                (prev_last_seg, prev_sig, cand_sig.first_video_pts_sec)
            {
                if let Some(p_pts) = p_sig.first_video_pts_sec {
                    let expected_cand_pts = p_pts + prev_seg.duration_sec;
                    let pts_reset_to_zero = expected_cand_pts > 60.0 && c_pts <= 15.0;
                    let pts_large_jump = (c_pts - expected_cand_pts).abs() > 30.0;

                    if pts_reset_to_zero || pts_large_jump {
                        let next_pts_opt = next_sig.and_then(|s| s.first_video_pts_sec);
                        let timeline_recovers = match next_pts_opt {
                            Some(n_pts) => {
                                let resumes_expected = (n_pts - expected_cand_pts).abs() <= 5.0;
                                let resumes_with_ad_dur =
                                    (n_pts - (expected_cand_pts + block.total_dur)).abs() <= 5.0;
                                let resumes_high =
                                    expected_cand_pts > 60.0 && c_pts <= 15.0 && n_pts > 60.0;
                                let stays_on_cand_timeline =
                                    (n_pts - (c_pts + block.total_dur)).abs() <= 5.0;
                                (resumes_expected || resumes_with_ad_dur || resumes_high)
                                    && !stays_on_cand_timeline
                            }
                            None => pts_reset_to_zero && block.has_leading_discontinuity && block.has_trailing_discontinuity,
                        };

                        if timeline_recovers {
                            let reason = format!(
                                "8KB TS 探针确认片中 PTS 基准断裂并恢复 (预期 {:.1}s -> 候选 {:.1}s -> 后续 {:?}s)",
                                expected_cand_pts, c_pts, next_pts_opt
                            );
                            probe_verdicts.insert(idx, (true, reason));
                            continue;
                        }
                    }
                }
            }
        }

        probe_verdicts.insert(
            idx,
            (
                false,
                "8KB TS 探针确认候选块编码与 PTS 时间轴正常，保守放行".into(),
            ),
        );
    }

    clean_internal(
        base_url,
        playlist,
        &probe_sigs,
        &probe_verdicts,
        any_probe_evaluated,
    )
}

fn find_neighbor_main_idx(
    blocks: &[SegmentBlock<'_>],
    idx: usize,
    forward: bool,
    candidate_set: &HashSet<usize>,
) -> Option<usize> {
    if forward {
        ((idx + 1)..blocks.len()).find(|k| !candidate_set.contains(k))
    } else {
        (0..idx).rev().find(|k| !candidate_set.contains(k))
    }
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
    stable_key: Option<Option<String>>,
    stable_map: Option<Option<String>>,
}

fn clean_internal(
    base_url: &Url,
    playlist: &str,
    probe_sigs: &HashMap<String, TsProbeFingerprint>,
    probe_verdicts: &HashMap<usize, (bool, String)>,
    probe_triggered: bool,
) -> HlsCleanReport {
    if simple_vod_durations(playlist).is_none() {
        return preserve_hls_manifest(playlist);
    }

    let parsed = parse_playlist(base_url, playlist);
    let Some(main_fp) = dominant_fingerprint(&parsed.blocks) else {
        return preserve_hls_manifest(playlist);
    };

    if parsed.blocks.len() < 2 || main_fp.total_playlist_dur < 60.0 {
        return preserve_hls_manifest(playlist);
    }

    let mut drop_flags = vec![false; parsed.blocks.len()];
    let mut stats = HlsCleanStats {
        probe_triggered,
        ..Default::default()
    };

    for (idx, block) in parsed.blocks.iter().enumerate() {
        // Hard guard: never drop long blocks (>45s or >20 segments).
        if block.total_dur > MAX_AD_BLOCK_DUR_SEC || block.segments.len() > MAX_AD_BLOCK_SEGS {
            continue;
        }
        let (mut score, mut block_reasons) =
            evaluate_block_signals(idx, parsed.blocks.len(), block, &main_fp);

        if let Some((mismatch, reason)) = probe_verdicts.get(&idx) {
            stats.probe_triggered = true;
            if *mismatch {
                score += 1;
                block_reasons.push(reason.clone());
            }
        }

        // Prevent dropping trailing outro block unless high-confidence (>=3 signals) or explicit SCTE-35 ad cue.
        if idx + 1 == parsed.blocks.len() && score < 3 && !block.has_explicit_ad_cue {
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
        let mut report = preserve_hls_manifest(playlist);
        report.stats.probe_triggered = stats.probe_triggered;
        return report;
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
        let mut report = preserve_hls_manifest(playlist);
        stats.safety_state = "circuit_broken".into();
        stats.timeline = report.stats.timeline.take();
        report.stats = stats;
        return report;
    }

    // Preserve the canonical/original time even when authorized processing changes playback length.
    stats.timeline = Some(timeline_after_selection(&parsed.blocks, &drop_flags));
    stats.safety_state = "edited".into();
    let mut out = String::with_capacity(playlist.len() + 128);
    for h in &parsed.header_lines {
        out.push_str(h);
        out.push('\n');
    }

    let mut last_emitted_block_idx: Option<usize> = None;
    let mut last_emitted_key: Option<&str> = None;
    let mut last_emitted_map: Option<&str> = None;

    for (idx, block) in parsed.blocks.iter().enumerate() {
        if drop_flags[idx] {
            continue;
        }

        let mut dropped_between = false;
        let mut emitted_disc_here = false;

        if let Some(prev_idx) = last_emitted_block_idx {
            dropped_between = (prev_idx + 1..idx).any(|k| drop_flags[k]);
            if !dropped_between {
                if block.has_leading_discontinuity {
                    out.push_str("#EXT-X-DISCONTINUITY\n");
                    emitted_disc_here = true;
                }
            } else {
                let had_disc_around_drop = parsed.blocks[prev_idx].has_trailing_discontinuity
                    || block.has_leading_discontinuity
                    || (prev_idx + 1..idx).any(|k| {
                        parsed.blocks[k].has_leading_discontinuity
                            || parsed.blocks[k].has_trailing_discontinuity
                    });
                if had_disc_around_drop
                    && !can_close_discontinuity_seamlessly(
                        &parsed.blocks[prev_idx],
                        block,
                        probe_sigs,
                    )
                {
                    out.push_str("#EXT-X-DISCONTINUITY\n");
                    emitted_disc_here = true;
                }
            }
        }

        // After emitting a DISCONTINUITY, explicitly re-assert active key/map if present
        // so strict players never lose AES-128 key or fMP4 init-segment context.
        if emitted_disc_here {
            if block.segments.first().and_then(|s| s.active_key).is_some() {
                last_emitted_key = None;
            }
            if block.segments.first().and_then(|s| s.active_map).is_some() {
                last_emitted_map = None;
            }
        }

        for (seg_idx, seg) in block.segments.iter().enumerate() {
            if seg.active_key != last_emitted_key {
                match seg.active_key {
                    Some(k) => {
                        out.push_str(k);
                        out.push('\n');
                        last_emitted_key = Some(k);
                    }
                    None => {
                        out.push_str("#EXT-X-KEY:METHOD=NONE\n");
                        last_emitted_key = None;
                    }
                }
            }
            if seg.active_map != last_emitted_map {
                if let Some(m) = seg.active_map {
                    out.push_str(m);
                    out.push('\n');
                    last_emitted_map = Some(m);
                } else {
                    last_emitted_map = None;
                }
            }
            if !(seg_idx == 0 && dropped_between) {
                for cl in &seg.cue_in_lines {
                    out.push_str(cl);
                    out.push('\n');
                }
            }
            for pl in &seg.prefix_lines {
                out.push_str(pl);
                out.push('\n');
            }
            out.push_str(seg.uri_line);
            out.push('\n');
        }

        last_emitted_block_idx = Some(idx);
    }

    if parsed.has_endlist {
        out.push_str("#EXT-X-ENDLIST\n");
    }

    HlsCleanReport {
        cleaned_playlist: out,
        stats,
    }
}

/// Returns `true` only when probes positively confirm that the retained blocks immediately before
/// and after a dropped ad share compatible codec/audio/map parameters AND continuous PTS (<= 2.0s).
fn can_close_discontinuity_seamlessly(
    prev_block: &SegmentBlock<'_>,
    next_block: &SegmentBlock<'_>,
    probe_sigs: &HashMap<String, TsProbeFingerprint>,
) -> bool {
    let (Some(prev_last), Some(next_first)) =
        (prev_block.segments.last(), next_block.segments.first())
    else {
        return false;
    };
    if prev_last.active_map != next_first.active_map {
        return false;
    }
    let (Some(u_prev), Some(u_next)) = (&prev_last.resolved_url, &next_first.resolved_url) else {
        return false;
    };
    let (Some(sig_prev), Some(sig_next)) = (probe_sigs.get(u_prev), probe_sigs.get(u_next)) else {
        return false;
    };
    if signatures_differ(sig_prev, sig_next) {
        return false;
    }
    let (Some(pts_prev), Some(pts_next)) =
        (sig_prev.first_video_pts_sec, sig_next.first_video_pts_sec)
    else {
        return false;
    };
    let expected_next_pts = pts_prev + prev_last.duration_sec;
    (pts_next - expected_next_pts).abs() <= 2.0
}

fn evaluate_block_signals(
    idx: usize,
    total_blocks: usize,
    block: &SegmentBlock<'_>,
    main: &MainFingerprint,
) -> (u8, Vec<String>) {
    let mut score = 0u8;
    let mut reasons = Vec::new();

    // Signal E: Explicit SCTE-35 / #EXT-X-CUE-OUT / #EXT-X-DATERANGE(SCTE35-OUT) ad interval
    if block.has_explicit_ad_cue
        && block.total_dur <= MAX_AD_BLOCK_DUR_SEC
        && block.segments.len() <= MAX_AD_BLOCK_SEGS
    {
        score += 2;
        reasons.push(format!(
            "显式 SCTE-35/CUE-OUT 广告区间 ({:.1}s, {} 片)",
            block.total_dur,
            block.segments.len()
        ));
    }

    // Stealth sequence-jump mid-roll: +1 main sequence jumped >50 for 1..=18 segs then resumed prev + 1
    if block.is_seq_jump_stealth
        && block.total_dur >= MIN_PROBE_BLOCK_DUR_SEC
        && block.total_dur <= MAX_AD_BLOCK_DUR_SEC
        && block.segments.len() <= 18
    {
        score += 2;
        reasons.push(format!(
            "切片序号隐形突跳插入 (>50 后接回主序列, {:.1}s, {} 片)",
            block.total_dur,
            block.segments.len()
        ));
    }

    // Signal A: Structural isolation via #EXT-X-DISCONTINUITY + typical ad duration 2.0s..=45s
    let isolated_mid = idx > 0
        && idx + 1 < total_blocks
        && block.has_leading_discontinuity
        && block.has_trailing_discontinuity;
    let isolated_head = idx == 0 && block.has_trailing_discontinuity;
    if (isolated_mid || isolated_head)
        && block.total_dur >= MIN_PROBE_BLOCK_DUR_SEC
        && block.total_dur <= MAX_AD_BLOCK_DUR_SEC
        && block.segments.len() <= MAX_AD_BLOCK_SEGS
    {
        score += 1;
        reasons.push(format!(
            "DISCONTINUITY 孤立短块 ({:.1}s, {} 片)",
            block.total_dur,
            block.segments.len()
        ));
    }

    // Signal B: Host, parent directory, filename template, OR stable KEY/MAP diverges from main program
    let host_changed = !block.host.is_empty() && block.host != main.host;
    let dir_changed = block.dir_prefix != main.dir_prefix;
    let template_changed = block.name_template != main.name_template;
    let key_changed = match &main.stable_key {
        Some(expected) => block.active_key != expected.as_deref(),
        None => false,
    };
    let map_changed = match &main.stable_map {
        Some(expected) => block.active_map != expected.as_deref(),
        None => false,
    };
    if (host_changed || dir_changed || template_changed || key_changed || map_changed)
        && block.total_dur <= MAX_AD_BLOCK_DUR_SEC
        && block.segments.len() <= MAX_AD_BLOCK_SEGS
    {
        score += 1;
        if host_changed || dir_changed || template_changed {
            reasons.push(format!(
                "切片路径/命名模板偏离主片 ({}/{} vs {}/{})",
                block.dir_prefix, block.name_template, main.dir_prefix, main.name_template
            ));
        } else {
            reasons.push("切片加密 KEY 或 INIT MAP 状态偏离主片".into());
        }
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
    } else if dur_outlier && block.total_dur <= 42.0 {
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
        && !block.has_explicit_ad_cue
        && !block.is_seq_jump_stealth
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

    let mut durs: Vec<f64> = Vec::new();
    let mut key_durs: HashMap<Option<String>, f64> = HashMap::new();
    let mut map_durs: HashMap<Option<String>, f64> = HashMap::new();

    for b in blocks {
        if b.host == host && b.dir_prefix == dir_prefix && b.name_template == name_template {
            for s in &b.segments {
                if s.duration_sec > 0.1 {
                    durs.push(s.duration_sec);
                }
            }
            *key_durs
                .entry(b.active_key.map(str::to_string))
                .or_insert(0.0) += b.total_dur;
            *map_durs
                .entry(b.active_map.map(str::to_string))
                .or_insert(0.0) += b.total_dur;
        }
    }

    durs.sort_by(|a, b| a.total_cmp(b));
    let median_seg_dur = if durs.is_empty() {
        4.0
    } else {
        durs[durs.len() / 2]
    };

    let stable_key = key_durs
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .and_then(|(k, d)| (d / best_dur >= 0.75).then_some(k));
    let stable_map = map_durs
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .and_then(|(m, d)| (d / best_dur >= 0.75).then_some(m));

    Some(MainFingerprint {
        host,
        dir_prefix,
        name_template,
        median_seg_dur,
        total_playlist_dur,
        stable_key,
        stable_map,
    })
}

fn is_key_method_none(line: &str) -> bool {
    line.to_ascii_uppercase().contains("METHOD=NONE")
}

fn parse_cue_out_duration(tag: &str) -> Option<f64> {
    let rest = tag.split_once(':')?.1.trim();
    if let Ok(v) = rest.parse::<f64>() {
        return (v > 0.0).then_some(v);
    }
    parse_attr_f64(rest, "DURATION")
}

fn parse_daterange_duration(tag: &str) -> Option<f64> {
    let rest = tag.split_once(':')?.1;
    parse_attr_f64(rest, "PLANNED-DURATION").or_else(|| parse_attr_f64(rest, "DURATION"))
}

fn parse_attr_f64(attrs: &str, key: &str) -> Option<f64> {
    for part in attrs.split(',') {
        if let Some((k, v)) = part.split_once('=') {
            if k.trim().eq_ignore_ascii_case(key) {
                if let Ok(num) = v.trim().trim_matches('"').parse::<f64>() {
                    if num > 0.0 {
                        return Some(num);
                    }
                }
            }
        }
    }
    None
}

fn parse_playlist<'a>(base_url: &Url, playlist: &'a str) -> ParsedPlaylist<'a> {
    let playlist_has_cue_in = playlist.lines().any(|l| {
        let t = l.trim();
        t == "#EXT-X-CUE-IN"
            || t.starts_with("#EXT-X-CUE-IN:")
            || (t.starts_with("#EXT-X-DATERANGE:")
                && t.to_ascii_uppercase().contains("SCTE35-IN"))
    });

    let mut header_lines = Vec::new();
    let mut segments: Vec<SegmentEntry<'a>> = Vec::new();
    let mut pending_prefix: Vec<&'a str> = Vec::new();
    let mut pending_cue_in: Vec<&'a str> = Vec::new();
    let mut pending_dur = 0.0f64;
    let mut pending_disc = false;
    let mut current_key: Option<&'a str> = None;
    let mut current_map: Option<&'a str> = None;
    let mut in_explicit_ad_cue = false;
    let mut cue_target_dur: Option<f64> = None;
    let mut cue_accum_dur = 0.0f64;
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
        // RFC 8216 stateful tags managed per-segment regardless of header/body position.
        if t.starts_with("#EXT-X-KEY:") {
            current_key = if is_key_method_none(t) {
                None
            } else {
                Some(line)
            };
            continue;
        }
        if t.starts_with("#EXT-X-MAP:") {
            current_map = Some(line);
            continue;
        }

        // Explicit SCTE-35 / CUE-OUT / CUE-IN ad splice markers.
        if t == "#EXT-X-CUE-IN" || t.starts_with("#EXT-X-CUE-IN:") {
            in_body = true;
            in_explicit_ad_cue = false;
            cue_target_dur = None;
            cue_accum_dur = 0.0;
            pending_cue_in.push(line);
            continue;
        }
        if t.starts_with("#EXT-X-DATERANGE:") {
            let upper = t.to_ascii_uppercase();
            if upper.contains("SCTE35-OUT") {
                in_body = true;
                in_explicit_ad_cue = true;
                cue_target_dur = parse_daterange_duration(t);
                cue_accum_dur = 0.0;
                pending_prefix.push(line);
                continue;
            } else if upper.contains("SCTE35-IN") {
                in_body = true;
                in_explicit_ad_cue = false;
                cue_target_dur = None;
                cue_accum_dur = 0.0;
                pending_cue_in.push(line);
                continue;
            }
        }
        if t == "#EXT-X-CUE-OUT" || t.starts_with("#EXT-X-CUE-OUT:") {
            in_body = true;
            in_explicit_ad_cue = true;
            cue_target_dur = parse_cue_out_duration(t);
            cue_accum_dur = 0.0;
            pending_prefix.push(line);
            continue;
        }
        if t.starts_with("#EXT-X-CUE-OUT-CONT") || t.starts_with("#EXT-OATCLS-SCTE35") {
            in_body = true;
            in_explicit_ad_cue = true;
            pending_prefix.push(line);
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
            if in_explicit_ad_cue && !playlist_has_cue_in && cue_accum_dur > 0.0 {
                in_explicit_ad_cue = false;
                cue_target_dur = None;
                cue_accum_dur = 0.0;
            }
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
            let (host, dir_prefix, name_template, seq_num) = match &resolved {
                Some(u) => fingerprint_url(u),
                None => (
                    String::new(),
                    String::new(),
                    normalize_template(t),
                    extract_segment_seq(t),
                ),
            };
            let seg_is_cue = in_explicit_ad_cue;
            segments.push(SegmentEntry {
                prefix_lines: std::mem::take(&mut pending_prefix),
                cue_in_lines: std::mem::take(&mut pending_cue_in),
                uri_line: line,
                resolved_url: resolved.map(|u| u.to_string()),
                host,
                dir_prefix,
                name_template,
                seq_num,
                duration_sec: pending_dur,
                preceded_by_discontinuity: pending_disc,
                active_key: current_key,
                active_map: current_map,
                explicit_ad_cue: seg_is_cue,
            });
            if in_explicit_ad_cue {
                cue_accum_dur += pending_dur;
                if !playlist_has_cue_in {
                    if let Some(target) = cue_target_dur {
                        if cue_accum_dur + 0.25 >= target {
                            in_explicit_ad_cue = false;
                            cue_target_dur = None;
                            cue_accum_dur = 0.0;
                        }
                    }
                }
            }
            pending_dur = 0.0;
            pending_disc = false;
        }
    }

    // Group contiguous segments into blocks whenever DISCONTINUITY, host/dir/template,
    // KEY/MAP, or explicit SCTE-35 cue state mutates.
    let mut blocks: Vec<SegmentBlock<'a>> = Vec::new();
    for seg in segments {
        let split_needed = match blocks.last() {
            None => true,
            Some(last) => {
                seg.preceded_by_discontinuity
                    || last.host != seg.host
                    || last.dir_prefix != seg.dir_prefix
                    || last.name_template != seg.name_template
                    || last.active_key != seg.active_key
                    || last.active_map != seg.active_map
                    || last.has_explicit_ad_cue != seg.explicit_ad_cue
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
                active_key: seg.active_key,
                active_map: seg.active_map,
                has_explicit_ad_cue: seg.explicit_ad_cue,
                is_seq_jump_stealth: false,
                segments: vec![seg],
            });
        } else if let Some(last) = blocks.last_mut() {
            last.total_dur += seg.duration_sec;
            last.segments.push(seg);
        }
    }

    // Second pass: split stealth sequence-jump mid-roll insertions inside homogeneous blocks
    // (e.g. main +1 sequence jumps >50 for 1..=18 segments and resumes at prev_seq + 1).
    let blocks = split_stealth_seq_jumps(blocks);

    ParsedPlaylist {
        header_lines,
        blocks,
        has_endlist,
    }
}

fn split_stealth_seq_jumps<'a>(blocks: Vec<SegmentBlock<'a>>) -> Vec<SegmentBlock<'a>> {
    let mut out = Vec::with_capacity(blocks.len());
    for block in blocks {
        if block.segments.len() < 4 || block.has_explicit_ad_cue {
            out.push(block);
            continue;
        }
        let seqs: Vec<Option<u64>> = block.segments.iter().map(|s| s.seq_num).collect();
        let mut splits: Vec<(usize, usize)> = Vec::new(); // (stealth_start, stealth_end)
        let mut i = 2usize;
        while i < seqs.len().saturating_sub(1) {
            if let (Some(s0), Some(s1), Some(sc)) = (seqs[i - 2], seqs[i - 1], seqs[i]) {
                if s1 == s0 + 1 && sc.abs_diff(s1) > 50 {
                    let mut found_end: Option<usize> = None;
                    for len in 1..=18usize {
                        let end = i + len;
                        if end >= seqs.len() {
                            break;
                        }
                        if let Some(sr) = seqs[end] {
                            let resumes_exact = sr == s1 + 1;
                            let resumes_near = sr > s1 && sr <= s1 + 2;
                            let next_continues = if end + 1 < seqs.len() {
                                seqs[end + 1] == Some(sr + 1)
                            } else {
                                resumes_exact
                            };
                            if (resumes_exact || resumes_near) && next_continues {
                                found_end = Some(end);
                                break;
                            }
                        }
                    }
                    if let Some(end) = found_end {
                        splits.push((i, end));
                        i = end + 2;
                        continue;
                    }
                }
            }
            i += 1;
        }

        if splits.is_empty() {
            out.push(block);
            continue;
        }

        let leading_disc = block.has_leading_discontinuity;
        let trailing_disc = block.has_trailing_discontinuity;
        let host = block.host;
        let dir_prefix = block.dir_prefix;
        let name_template = block.name_template;
        let active_key = block.active_key;
        let active_map = block.active_map;

        let mut all_segs = block.segments;
        let mut ranges: Vec<(usize, usize, bool)> = Vec::new();
        let mut cursor = 0usize;
        for (st, en) in splits {
            if st > cursor {
                ranges.push((cursor, st, false));
            }
            ranges.push((st, en, true));
            cursor = en;
        }
        if cursor < all_segs.len() {
            ranges.push((cursor, all_segs.len(), false));
        }

        let total_ranges = ranges.len();
        let mut consumed = 0usize;
        for (r_idx, (start, end, is_stealth)) in ranges.into_iter().enumerate() {
            let take_n = end - start;
            debug_assert_eq!(start, consumed);
            let segs: Vec<SegmentEntry<'a>> = all_segs.drain(0..take_n).collect();
            consumed += take_n;
            let total_dur = segs.iter().map(|s| s.duration_sec).sum();
            out.push(SegmentBlock {
                segments: segs,
                total_dur,
                has_leading_discontinuity: r_idx == 0 && leading_disc,
                has_trailing_discontinuity: r_idx + 1 == total_ranges && trailing_disc,
                host: host.clone(),
                dir_prefix: dir_prefix.clone(),
                name_template: name_template.clone(),
                active_key,
                active_map,
                has_explicit_ad_cue: false,
                is_seq_jump_stealth: is_stealth,
            });
        }
    }
    out
}

fn fingerprint_url(u: &Url) -> (String, String, String, Option<u64>) {
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    let path = u.path();
    let (dir, file) = match path.rsplit_once('/') {
        Some((d, f)) => (d.to_string(), f),
        None => (String::new(), path),
    };
    (
        host,
        dir,
        normalize_template(file),
        extract_segment_seq(file),
    )
}

/// Extracts the trailing numeric sequence counter from a segment filename, ignoring pure hex hashes.
fn extract_segment_seq(uri_or_file: &str) -> Option<u64> {
    let no_query = uri_or_file
        .split(['?', '#'])
        .next()
        .unwrap_or(uri_or_file);
    let file = no_query.rsplit('/').next().unwrap_or(no_query);
    let stem = file.rsplit_once('.').map(|(s, _)| s).unwrap_or(file);
    if stem.is_empty() {
        return None;
    }
    // Skip pure hexadecimal content hashes (e.g. `a3f901c2d4e5.ts`).
    let all_hex = stem.bytes().all(|b| b.is_ascii_hexdigit());
    let has_hex_alpha = stem.bytes().any(|b| matches!(b, b'a'..=b'f' | b'A'..=b'F'));
    if all_hex && has_hex_alpha && stem.len() >= 8 {
        return None;
    }

    let bytes = stem.as_bytes();
    let mut end = bytes.len();
    while end > 0 && !bytes[end - 1].is_ascii_digit() {
        end -= 1;
    }
    if end == 0 {
        return None;
    }
    let mut start = end;
    while start > 0 && bytes[start - 1].is_ascii_digit() {
        start -= 1;
    }
    if end - start > 15 {
        return None;
    }
    std::str::from_utf8(&bytes[start..end]).ok()?.parse::<u64>().ok()
}

/// Replaces digit runs in segment filenames with `{N}` so `seg_0001.ts` & `seg_0999.ts` share a template.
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

// ==================== Zero-Dependency 8KB MPEG-TS 4D Binary Probe Parser ====================

fn signatures_differ(a: &TsProbeFingerprint, b: &TsProbeFingerprint) -> bool {
    if let (Some(ta), Some(tb)) = (a.video_stream_type, b.video_stream_type) {
        if ta != tb {
            return true;
        }
    }
    if let (Some(da), Some(db)) = (a.video_dims, b.video_dims) {
        if da != db {
            return true;
        }
    }
    if let (Some(pa), Some(pb)) = (a.video_pid, b.video_pid) {
        if pa != pb {
            return true;
        }
    }
    if let (Some(aa), Some(ab)) = (a.audio_stream_type, b.audio_stream_type) {
        if aa != ab {
            return true;
        }
    }
    if let (Some(apa), Some(apb)) = (a.audio_pid, b.audio_pid) {
        if apa != apb {
            return true;
        }
    }
    // If both PMTs were parsed and one has an audio track while the other is silent, flag mismatch.
    if a.pmt_pid.is_some()
        && b.pmt_pid.is_some()
        && a.video_pid.is_some()
        && b.video_pid.is_some()
        && a.audio_stream_type.is_some() != b.audio_stream_type.is_some()
    {
        return true;
    }
    false
}

/// Parses PAT, PMT (video + audio streams), 33-bit 90kHz video PES PTS, and H.264 / HEVC SPS
/// dimensions from the first <=8KB of an MPEG-TS segment, automatically skipping disguised PNG/GIF/BMP headers.
pub fn parse_mpegts_signature(bytes: &[u8]) -> Option<TsProbeFingerprint> {
    // Anti-PNG/GIF/BMP disguised header sync: scan for 3 consecutive 0x47 sync bytes at 188-byte stride.
    let start = if bytes.len() >= 377 {
        (0..bytes.len().saturating_sub(376))
            .find(|&i| bytes[i] == 0x47 && bytes[i + 188] == 0x47 && bytes[i + 376] == 0x47)
    } else {
        None
    }
    .or_else(|| {
        (0..bytes.len().min(376))
            .find(|&i| bytes[i] == 0x47 && (i + 188 >= bytes.len() || bytes[i + 188] == 0x47))
    })?;

    let mut pmt_pid: Option<u16> = None;
    let mut pmt_parsed = false;
    let mut video_pid: Option<u16> = None;
    let mut video_stream_type: Option<u8> = None;
    let mut audio_pid: Option<u16> = None;
    let mut audio_stream_type: Option<u8> = None;
    let mut first_video_pts_sec: Option<f64> = None;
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

        // PMT: extract BOTH video and audio elementary streams
        if Some(pid) == pmt_pid && !pmt_parsed && pusi && !payload.is_empty() {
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
                        let es_info_len =
                            (((sec[i + 3] & 0x0F) as usize) << 8) | sec[i + 4] as usize;
                        if video_pid.is_none() && matches!(st, 0x1B | 0x24 | 0x02 | 0x10 | 0x01) {
                            video_stream_type = Some(st);
                            video_pid = Some(es_pid);
                        } else if audio_pid.is_none()
                            && is_pmt_audio_stream(st, sec, i + 5, es_info_len, end)
                        {
                            audio_stream_type = Some(st);
                            audio_pid = Some(es_pid);
                        }
                        i += 5 + es_info_len;
                    }
                    pmt_parsed = true;
                }
            }
            continue;
        }

        // Video elementary stream: extract first 33-bit 90kHz PTS and collect Annex-B payload for SPS parsing
        if Some(pid) == video_pid {
            if pusi && payload.len() >= 9 && payload[0] == 0 && payload[1] == 0 && payload[2] == 1 {
                if first_video_pts_sec.is_none() {
                    first_video_pts_sec = parse_pes_pts_sec(payload);
                }
                if matches!(video_stream_type, Some(0x1B | 0x24)) && video_pes.len() < 4096 {
                    let pes_hdr_len = payload[8] as usize;
                    let es_start = 9 + pes_hdr_len;
                    if es_start < payload.len() {
                        let take = (payload.len() - es_start).min(4096 - video_pes.len());
                        video_pes.extend_from_slice(&payload[es_start..es_start + take]);
                    }
                }
            } else if matches!(video_stream_type, Some(0x1B | 0x24)) && video_pes.len() < 4096 {
                let take = payload.len().min(4096 - video_pes.len());
                video_pes.extend_from_slice(&payload[..take]);
            }
        }
    }

    if pmt_pid.is_none() && video_pid.is_none() {
        return None;
    }

    let video_dims = match video_stream_type {
        Some(0x1B) => extract_h264_sps_dims(&video_pes),
        Some(0x24) => extract_hevc_sps_dims(&video_pes),
        _ => None,
    };

    Some(TsProbeFingerprint {
        video_stream_type,
        video_pid,
        audio_stream_type,
        audio_pid,
        pmt_pid,
        video_dims,
        h264_dims: video_dims,
        first_video_pts_sec,
    })
}

fn is_pmt_audio_stream(
    stream_type: u8,
    sec: &[u8],
    desc_start: usize,
    es_info_len: usize,
    sec_end: usize,
) -> bool {
    if matches!(stream_type, 0x03 | 0x04 | 0x0F | 0x11 | 0x81 | 0x87) {
        return true;
    }
    // DVB private data (0x06): inspect descriptors for AC-3 (0x6A), Enhanced AC-3 (0x7A), or registration AC-3 (0x81).
    if stream_type == 0x06 && es_info_len >= 2 {
        let mut j = desc_start;
        let desc_end = (desc_start + es_info_len).min(sec_end).min(sec.len());
        while j + 2 <= desc_end {
            let tag = sec[j];
            let len = sec[j + 1] as usize;
            if matches!(tag, 0x6A | 0x7A | 0x81) {
                return true;
            }
            j += 2 + len;
        }
    }
    false
}

/// Extracts ISO/IEC 13818-1 33-bit 90kHz PTS from a PES packet payload (`PUSI=1`) and converts to seconds.
fn parse_pes_pts_sec(payload: &[u8]) -> Option<f64> {
    if payload.len() < 14 || payload[0] != 0 || payload[1] != 0 || payload[2] != 1 {
        return None;
    }
    if (payload[6] & 0xC0) != 0x80 {
        return None;
    }
    let pts_dts_flags = (payload[7] >> 6) & 0x03;
    let pes_hdr_len = payload[8] as usize;
    if (pts_dts_flags != 0b10 && pts_dts_flags != 0b11) || pes_hdr_len < 5 {
        return None;
    }
    let b0 = payload[9];
    let b1 = payload[10];
    let b2 = payload[11];
    let b3 = payload[12];
    let b4 = payload[13];
    // Verify ISO/IEC 13818-1 marker bits
    if (b0 & 0x01) != 1 || (b2 & 0x01) != 1 || (b4 & 0x01) != 1 {
        return None;
    }
    let pts: u64 = (((b0 as u64 >> 1) & 0x07) << 30)
        | ((b1 as u64) << 22)
        | (((b2 as u64 >> 1) & 0x7F) << 15)
        | ((b3 as u64) << 7)
        | ((b4 as u64 >> 1) & 0x7F);
    Some(pts as f64 / 90_000.0)
}

fn strip_emulation_prevention(annex_b: &[u8], start: usize, max_bytes: usize) -> Vec<u8> {
    let mut rbsp = Vec::with_capacity(max_bytes.min(128));
    let mut j = start;
    let limit = (start + max_bytes).min(annex_b.len());
    while j < limit {
        // Stop at the next Annex-B start code
        if j + 2 < limit && annex_b[j] == 0 && annex_b[j + 1] == 0 && annex_b[j + 2] == 1 {
            break;
        }
        if j + 3 < limit
            && annex_b[j] == 0
            && annex_b[j + 1] == 0
            && annex_b[j + 2] == 0
            && annex_b[j + 3] == 1
        {
            break;
        }
        if j + 2 < limit && annex_b[j] == 0 && annex_b[j + 1] == 0 && annex_b[j + 2] == 3 {
            rbsp.push(0);
            rbsp.push(0);
            j += 3;
        } else {
            rbsp.push(annex_b[j]);
            j += 1;
        }
    }
    rbsp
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
            let rbsp = strip_emulation_prevention(annex_b, nal_start + 1, 128);
            if let Some(dims) = parse_h264_sps_rbsp(&rbsp) {
                return Some(dims);
            }
        }
        i = nal_start + 1;
    }
    None
}

fn extract_hevc_sps_dims(annex_b: &[u8]) -> Option<(u32, u32)> {
    let mut i = 0usize;
    while i + 5 < annex_b.len() {
        let sc_len = if annex_b[i] == 0 && annex_b[i + 1] == 0 && annex_b[i + 2] == 1 {
            3
        } else if i + 6 < annex_b.len()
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
        let nal_type = (annex_b[nal_start] >> 1) & 0x3F;
        // HEVC SPS is nal_unit_type == 33, with a 2-byte NAL unit header.
        if nal_type == 33 && nal_start + 16 < annex_b.len() {
            let rbsp = strip_emulation_prevention(annex_b, nal_start + 2, 256);
            if let Some(dims) = parse_hevc_sps_rbsp(&rbsp) {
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
    fn skip_bits(&mut self, n: usize) -> Option<()> {
        if self.bit_pos.checked_add(n)? > self.data.len() * 8 {
            return None;
        }
        self.bit_pos += n;
        Some(())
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
        let crop_unit_x = if chroma_format_idc == 0 || chroma_format_idc == 3 {
            1
        } else {
            2
        };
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

/// Parses ITU-T H.265 §7.3.2.2.1 `seq_parameter_set_rbsp` + §7.3.3 `profile_tier_level`
/// to extract `pic_width_in_luma_samples` / `pic_height_in_luma_samples` with conformance window crop.
fn parse_hevc_sps_rbsp(rbsp: &[u8]) -> Option<(u32, u32)> {
    let mut r = BitReader::new(rbsp);
    let _vps_id = r.read_bits(4)?;
    let max_sub_layers_minus1 = r.read_bits(3)? as usize;
    let _temporal_id_nesting_flag = r.read_bit()?;

    // profile_tier_level(1, max_sub_layers_minus1):
    // general_profile_space(2) + general_tier_flag(1) + general_profile_idc(5)
    // + general_profile_compatibility_flag[32](32) + constraint flags(48) + general_level_idc(8) = 96 bits
    r.skip_bits(96)?;

    let mut sub_layer_profile_present = [false; 8];
    let mut sub_layer_level_present = [false; 8];
    for i in 0..max_sub_layers_minus1.min(7) {
        sub_layer_profile_present[i] = r.read_bit()? == 1;
        sub_layer_level_present[i] = r.read_bit()? == 1;
    }
    if max_sub_layers_minus1 > 0 {
        for _ in max_sub_layers_minus1..8 {
            r.skip_bits(2)?;
        }
    }
    for i in 0..max_sub_layers_minus1.min(7) {
        if sub_layer_profile_present[i] {
            r.skip_bits(88)?;
        }
        if sub_layer_level_present[i] {
            r.skip_bits(8)?;
        }
    }

    let _sps_id = r.read_ue()?;
    let chroma_format_idc = r.read_ue()?;
    if chroma_format_idc == 3 {
        let _separate_colour_plane_flag = r.read_bit()?;
    }
    let mut width = r.read_ue()?;
    let mut height = r.read_ue()?;

    let conformance_window_flag = r.read_bit()?;
    if conformance_window_flag == 1 {
        let left = r.read_ue()?;
        let right = r.read_ue()?;
        let top = r.read_ue()?;
        let bottom = r.read_ue()?;
        let sub_width_c = if chroma_format_idc == 1 || chroma_format_idc == 2 {
            2
        } else {
            1
        };
        let sub_height_c = if chroma_format_idc == 1 { 2 } else { 1 };
        width = width.saturating_sub(sub_width_c * (left + right));
        height = height.saturating_sub(sub_height_c * (top + bottom));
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

    #[test]
    fn unsafe_manifest_is_never_modified_and_identity_is_exact() {
        let base = Url::parse("http://127.0.0.1/synthetic/index.m3u8").unwrap();
        let live = "#EXTM3U\n#EXTINF:4,\na.ts\n";
        assert_eq!(clean_m3u8_playlist(&base, live).cleaned_playlist, live);
        let invalid = "#EXTM3U\n#EXTINF:NaN,\na.ts\n#EXT-X-ENDLIST\n";
        assert_eq!(clean_m3u8_playlist(&base, invalid).cleaned_playlist, invalid);
        let vod = "#EXTM3U\n#EXTINF:4,\na.ts\n#EXTINF:6,\nb.ts\n#EXT-X-ENDLIST\n";
        let report = preserve_hls_manifest(vod);
        assert_eq!(report.cleaned_playlist, vod);
        let map = report.stats.timeline.unwrap();
        assert_eq!(map.to_original(6.5), Some(6.5));
        assert_eq!(map.to_playback(6.5), Some(6.5));
        assert_eq!(map.to_original(11.0), None);
    }

    #[test]
    fn canonical_time_map_is_explicit_at_discontinuity_and_unmapped_sections() {
        let map = HlsTimelineMap { original_duration_sec: 12.0, playback_duration_sec: 8.0,
            retained: vec![
                RetainedTimeRange { original_start_sec: 0.0, original_end_sec: 4.0,
                    playback_start_sec: 0.0, playback_end_sec: 4.0 },
                RetainedTimeRange { original_start_sec: 8.0, original_end_sec: 12.0,
                    playback_start_sec: 4.0, playback_end_sec: 8.0 },
            ] };
        assert_eq!(map.to_playback(6.0), None);
        assert_eq!(map.to_original(4.0), Some(8.0));
        assert_eq!(map.to_playback(10.0), Some(6.0));
    }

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

    fn pack_bits_with_epb(bits: &[u8]) -> Vec<u8> {
        let mut raw = Vec::new();
        for ch in bits.chunks(8) {
            let mut b = 0u8;
            for bit in ch {
                b = (b << 1) | *bit;
            }
            if ch.len() < 8 {
                b <<= 8 - ch.len();
            }
            raw.push(b);
        }
        // Insert emulation prevention byte 0x03 after 0x00 0x00 when next byte <= 0x03
        let mut out = Vec::with_capacity(raw.len() + 8);
        let mut zeros = 0usize;
        for b in raw {
            if zeros >= 2 && b <= 3 {
                out.push(0x03);
                zeros = 0;
            }
            out.push(b);
            if b == 0 {
                zeros += 1;
            } else {
                zeros = 0;
            }
        }
        out
    }

    fn encode_pts_5bytes(pts_sec: f64) -> [u8; 5] {
        let pts = (pts_sec * 90_000.0).round() as u64;
        [
            0x21 | (((pts >> 30) & 0x07) as u8) << 1,
            ((pts >> 22) & 0xFF) as u8,
            0x01 | (((pts >> 15) & 0x7F) as u8) << 1,
            ((pts >> 7) & 0xFF) as u8,
            0x01 | ((pts & 0x7F) as u8) << 1,
        ]
    }

    /// Constructs a valid 3-packet MPEG-TS buffer (PAT + PMT + H.264 SPS) with optional audio & PTS.
    fn build_mock_ts_full(
        video_pid: u16,
        width_mbs: u32,
        height_mbs: u32,
        audio: Option<(u8, u16)>,
        pts_sec: Option<f64>,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        // Packet 1: PAT -> program 1 -> PMT PID 0x0100
        let mut pat = [0xFFu8; 188];
        pat[0] = 0x47;
        pat[1] = 0x40;
        pat[2] = 0x00;
        pat[3] = 0x10;
        pat[4] = 0x00;
        pat[5] = 0x00;
        pat[6] = 0xB0;
        pat[7] = 0x0D;
        pat[8..13].copy_from_slice(&[0x00, 0x01, 0xC1, 0x00, 0x00]);
        pat[13] = 0x00;
        pat[14] = 0x01;
        pat[15] = 0xE1;
        pat[16] = 0x00;
        out.extend_from_slice(&pat);

        // Packet 2: PMT (PID 0x0100) -> H.264 (0x1B) + optional audio
        let mut pmt = [0xFFu8; 188];
        pmt[0] = 0x47;
        pmt[1] = 0x41;
        pmt[2] = 0x00;
        pmt[3] = 0x10;
        pmt[4] = 0x00;
        pmt[5] = 0x02;
        pmt[6] = 0xB0;
        let sec_len: u8 = if audio.is_some() { 23 } else { 18 };
        pmt[7] = sec_len;
        pmt[8..17].copy_from_slice(&[0x00, 0x01, 0xC1, 0x00, 0x00, 0xE1, 0x00, 0xF0, 0x00]);
        pmt[17] = 0x1B; // H.264
        pmt[18] = 0xE0 | ((video_pid >> 8) as u8 & 0x1F);
        pmt[19] = (video_pid & 0xFF) as u8;
        pmt[20] = 0xF0;
        pmt[21] = 0x00;
        if let Some((ast, apid)) = audio {
            pmt[22] = ast;
            pmt[23] = 0xE0 | ((apid >> 8) as u8 & 0x1F);
            pmt[24] = (apid & 0xFF) as u8;
            pmt[25] = 0xF0;
            pmt[26] = 0x00;
        }
        out.extend_from_slice(&pmt);

        // Packet 3: Video PES containing Annex-B H.264 Baseline SPS (profile 66)
        let mut sps_bits = Vec::new();
        push_bits(&mut sps_bits, 66, 8);
        push_bits(&mut sps_bits, 0, 8);
        push_bits(&mut sps_bits, 31, 8);
        push_ue(&mut sps_bits, 0);
        push_ue(&mut sps_bits, 0);
        push_ue(&mut sps_bits, 0);
        push_ue(&mut sps_bits, 0);
        push_ue(&mut sps_bits, 2);
        push_bits(&mut sps_bits, 0, 1);
        push_ue(&mut sps_bits, width_mbs - 1);
        push_ue(&mut sps_bits, height_mbs - 1);
        push_bits(&mut sps_bits, 1, 1);
        push_bits(&mut sps_bits, 1, 1);
        push_bits(&mut sps_bits, 0, 1);
        let rbsp = pack_bits_with_epb(&sps_bits);

        let mut vid = [0xFFu8; 188];
        vid[0] = 0x47;
        vid[1] = 0x40 | ((video_pid >> 8) as u8 & 0x1F);
        vid[2] = (video_pid & 0xFF) as u8;
        vid[3] = 0x10;
        let mut payload = if let Some(pts) = pts_sec {
            let p5 = encode_pts_5bytes(pts);
            vec![
                0, 0, 1, 0xE0, 0, 0, 0x80, 0x80, 5, p5[0], p5[1], p5[2], p5[3], p5[4], 0, 0, 0, 1,
                0x67,
            ]
        } else {
            vec![0, 0, 1, 0xE0, 0, 0, 0x80, 0, 0, 0, 0, 0, 1, 0x67]
        };
        payload.extend_from_slice(&rbsp);
        vid[4..4 + payload.len()].copy_from_slice(&payload);
        out.extend_from_slice(&vid);
        out
    }

    fn build_mock_ts(video_pid: u16, width_mbs: u32, height_mbs: u32) -> Vec<u8> {
        build_mock_ts_full(video_pid, width_mbs, height_mbs, None, None)
    }

    /// Constructs a valid 3-packet HEVC (0x24) MPEG-TS buffer with SPS conformance window crop,
    /// AAC audio (0x0F), PTS, and optional disguised PNG header prefix.
    fn build_mock_hevc_ts(
        video_pid: u16,
        coded_w: u32,
        coded_h: u32,
        crop_bottom_units: u32,
        audio: Option<(u8, u16)>,
        pts_sec: Option<f64>,
        prepend_fake_png: bool,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        if prepend_fake_png {
            // Fake 137-byte PNG header containing random bytes including an accidental 0x47 byte
            let mut png = vec![
                0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I',
                b'H', b'D', b'R',
            ];
            png.resize(137, 0x22);
            png[40] = 0x47; // decoy sync byte
            out.extend_from_slice(&png);
        }

        // PAT
        let mut pat = [0xFFu8; 188];
        pat[0] = 0x47;
        pat[1] = 0x40;
        pat[2] = 0x00;
        pat[3] = 0x10;
        pat[4] = 0x00;
        pat[5] = 0x00;
        pat[6] = 0xB0;
        pat[7] = 0x0D;
        pat[8..13].copy_from_slice(&[0x00, 0x01, 0xC1, 0x00, 0x00]);
        pat[13] = 0x00;
        pat[14] = 0x01;
        pat[15] = 0xE1;
        pat[16] = 0x00;
        out.extend_from_slice(&pat);

        // PMT with HEVC (0x24) + optional audio
        let mut pmt = [0xFFu8; 188];
        pmt[0] = 0x47;
        pmt[1] = 0x41;
        pmt[2] = 0x00;
        pmt[3] = 0x10;
        pmt[4] = 0x00;
        pmt[5] = 0x02;
        pmt[6] = 0xB0;
        pmt[7] = if audio.is_some() { 23 } else { 18 };
        pmt[8..17].copy_from_slice(&[0x00, 0x01, 0xC1, 0x00, 0x00, 0xE1, 0x00, 0xF0, 0x00]);
        pmt[17] = 0x24; // HEVC
        pmt[18] = 0xE0 | ((video_pid >> 8) as u8 & 0x1F);
        pmt[19] = (video_pid & 0xFF) as u8;
        pmt[20] = 0xF0;
        pmt[21] = 0x00;
        if let Some((ast, apid)) = audio {
            pmt[22] = ast;
            pmt[23] = 0xE0 | ((apid >> 8) as u8 & 0x1F);
            pmt[24] = (apid & 0xFF) as u8;
            pmt[25] = 0xF0;
            pmt[26] = 0x00;
        }
        out.extend_from_slice(&pmt);

        // HEVC SPS RBSP (Main profile, 4:2:0, conformance window crop)
        let mut bits = Vec::new();
        push_bits(&mut bits, 0, 4); // sps_video_parameter_set_id
        push_bits(&mut bits, 0, 3); // sps_max_sub_layers_minus1 = 0
        push_bits(&mut bits, 1, 1); // sps_temporal_id_nesting_flag
        // profile_tier_level: 96 bits (general_profile_idc = 1, general_level_idc = 120)
        push_bits(&mut bits, 1, 8); // space=0, tier=0, profile_idc=1
        push_bits(&mut bits, 0x6000_0000, 32); // compatibility flags (triggers 0x00 0x00 0x03 EPB!)
        push_bits(&mut bits, 0, 24);
        push_bits(&mut bits, 0, 24);
        push_bits(&mut bits, 120, 8); // level 4.0
        push_ue(&mut bits, 0); // sps_seq_parameter_set_id
        push_ue(&mut bits, 1); // chroma_format_idc = 1 (4:2:0)
        push_ue(&mut bits, coded_w);
        push_ue(&mut bits, coded_h);
        if crop_bottom_units > 0 {
            push_bits(&mut bits, 1, 1); // conformance_window_flag = 1
            push_ue(&mut bits, 0); // left
            push_ue(&mut bits, 0); // right
            push_ue(&mut bits, 0); // top
            push_ue(&mut bits, crop_bottom_units); // bottom
        } else {
            push_bits(&mut bits, 0, 1);
        }
        let rbsp = pack_bits_with_epb(&bits);

        let mut vid = [0xFFu8; 188];
        vid[0] = 0x47;
        vid[1] = 0x40 | ((video_pid >> 8) as u8 & 0x1F);
        vid[2] = (video_pid & 0xFF) as u8;
        vid[3] = 0x10;
        let mut payload = if let Some(pts) = pts_sec {
            let p5 = encode_pts_5bytes(pts);
            vec![
                0, 0, 1, 0xE0, 0, 0, 0x80, 0x80, 5, p5[0], p5[1], p5[2], p5[3], p5[4], 0, 0, 0, 1,
                0x42, 0x01, // HEVC SPS NAL header (type=33)
            ]
        } else {
            vec![0, 0, 1, 0xE0, 0, 0, 0x80, 0, 0, 0, 0, 0, 1, 0x42, 0x01]
        };
        payload.extend_from_slice(&rbsp);
        vid[4..4 + payload.len()].copy_from_slice(&payload);
        out.extend_from_slice(&vid);
        out
    }

    #[test]
    fn removes_preroll_and_midroll_and_silent_template_mutation_ads() {
        let base = Url::parse("https://cdn.example.com/vod/ep1/index.m3u8").unwrap();
        let m3u8 = build_mock_playlist(&[
            ("https://ad.cdn.test/ads/pre_", 3, 4.0, false),
            ("seg_", 50, 5.0, true),
            ("promo/ad_mid_", 3, 4.0, true),
            ("seg_", 50, 5.0, true),
            ("guanggao/slot_", 2, 5.0, false),
            ("seg_", 40, 5.0, false),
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
        let m3u8 = build_mock_playlist(&[("seg_", 3, 4.0, false), ("seg_", 80, 4.0, true)]);

        let ts_720p = build_mock_ts(0x0101, 80, 45);
        let ts_1080p = build_mock_ts(0x0101, 120, 68);

        let rep_mismatch = clean_m3u8_playlist_with_probe(&base, &m3u8, |u| {
            let a = ts_720p.clone();
            let b = ts_1080p.clone();
            async move {
                if u.ends_with("seg_0001.ts") {
                    Some(a)
                } else {
                    Some(b)
                }
            }
        })
        .await;
        assert!(rep_mismatch.stats.probe_triggered);
        assert_eq!(rep_mismatch.stats.removed_segments, 3);
        assert!(!rep_mismatch.cleaned_playlist.contains("seg_0001.ts"));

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

    #[tokio::test]
    async fn midroll_same_codec_same_res_detected_by_pts_reset_and_closes_discontinuity() {
        let base = Url::parse("https://cdn.example.com/vod/movie/index.m3u8").unwrap();
        // Same dir, same template ("seg_"), same 1080p H.264 + AAC!
        // Only 1 text signal (DISCONTINUITY sandwich on seg_0051..seg_0053, 12s).
        let m3u8 = build_mock_playlist(&[
            ("seg_", 50, 4.0, false), // seg_0001..seg_0050 (200s)
            ("seg_", 3, 4.0, true),   // seg_0051..seg_0053 (12s mid-roll ad, PTS resets to 1.2s!)
            ("seg_", 50, 4.0, true),  // seg_0054..seg_0103 (200s, PTS resumes continuously at 200.0s!)
        ]);

        let rep = clean_m3u8_playlist_with_probe(&base, &m3u8, |u| async move {
            let pts = if u.ends_with("seg_0050.ts") {
                196.0 // +4.0s dur -> expected next = 200.0s
            } else if u.ends_with("seg_0051.ts") {
                1.2 // Ad resets PTS to 1.2s!
            } else if u.ends_with("seg_0054.ts") {
                200.0 // Main resumes seamlessly at 200.0s!
            } else {
                8.0
            };
            Some(build_mock_ts_full(
                0x0101,
                120,
                68,
                Some((0x0F, 0x0102)),
                Some(pts),
            ))
        })
        .await;

        assert!(rep.stats.probe_triggered);
        assert!(!rep.stats.circuit_broken);
        assert_eq!(rep.stats.removed_segments, 3);
        assert!(!rep.cleaned_playlist.contains("seg_0051.ts"));
        assert!(!rep.cleaned_playlist.contains("seg_0053.ts"));
        assert!(rep.cleaned_playlist.contains("seg_0050.ts"));
        assert!(rep.cleaned_playlist.contains("seg_0054.ts"));
        // Paired DISCONTINUITY smartly closed because main PTS is continuous (|200.0 - 200.0| <= 2.0s)!
        assert_eq!(
            rep.cleaned_playlist.matches("#EXT-X-DISCONTINUITY").count(),
            0
        );
    }

    #[tokio::test]
    async fn paired_discontinuity_keeps_single_tag_when_main_pts_genuinely_jumps() {
        let base = Url::parse("https://cdn.example.com/vod/movie/index.m3u8").unwrap();
        let m3u8 = build_mock_playlist(&[
            ("seg_", 50, 4.0, false),
            ("seg_", 3, 4.0, true),  // seg_0051..seg_0053 (PTS resets to 0.5s)
            ("seg_", 50, 4.0, true), // seg_0054 resumes at 212.0s (12s jump > 2.0s!)
        ]);

        let rep = clean_m3u8_playlist_with_probe(&base, &m3u8, |u| async move {
            let pts = if u.ends_with("seg_0050.ts") {
                196.0 // +4.0s = 200.0s
            } else if u.ends_with("seg_0051.ts") {
                0.5 // Ad PTS reset
            } else if u.ends_with("seg_0054.ts") {
                212.0 // Real 12s jump (200s + 12s ad offset) -> must retain EXACTLY ONE DISCONTINUITY!
            } else {
                8.0
            };
            Some(build_mock_ts_full(
                0x0101,
                120,
                68,
                Some((0x0F, 0x0102)),
                Some(pts),
            ))
        })
        .await;

        assert_eq!(rep.stats.removed_segments, 3);
        assert!(!rep.cleaned_playlist.contains("seg_0051.ts"));
        assert_eq!(
            rep.cleaned_playlist.matches("#EXT-X-DISCONTINUITY").count(),
            1
        );
    }

    #[test]
    fn parses_png_disguised_hevc_ts_with_conformance_crop_audio_and_pts() {
        // 1920x1088 coded with 4 chroma-height units (8px) bottom crop => 1920x1080, AAC 0x0F, PTS=1234.5s
        let ts = build_mock_hevc_ts(
            0x0100,
            1920,
            1088,
            4,
            Some((0x0F, 0x0101)),
            Some(1234.5),
            true,
        );
        let sig = parse_mpegts_signature(&ts).expect("must sync past fake PNG header");
        assert_eq!(sig.video_stream_type, Some(0x24));
        assert_eq!(sig.video_pid, Some(0x0100));
        assert_eq!(sig.audio_stream_type, Some(0x0F));
        assert_eq!(sig.audio_pid, Some(0x0101));
        assert_eq!(sig.video_dims, Some((1920, 1080)));
        let pts = sig.first_video_pts_sec.expect("must extract 33-bit PTS");
        assert!((pts - 1234.5).abs() < 0.001);
    }

    #[test]
    fn restores_aes128_ext_x_key_across_dropped_ad_blocks() {
        let base = Url::parse("https://cdn.example.com/vod/enc/index.m3u8").unwrap();
        let mut m3u8 = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n");
        // Pre-roll unencrypted ad
        m3u8.push_str("#EXT-X-KEY:METHOD=NONE\n");
        for i in 1..=3 {
            m3u8.push_str(&format!("#EXTINF:4.0,\nads/pre_{i:02}.ts\n"));
        }
        // Main part 1 with AES-128 key1
        m3u8.push_str("#EXT-X-DISCONTINUITY\n");
        m3u8.push_str("#EXT-X-KEY:METHOD=AES-128,URI=\"main_k1.key\",IV=0x0000000000000001\n");
        for i in 1..=40 {
            m3u8.push_str(&format!("#EXTINF:4.0,\nseg_{i:04}.ts\n"));
        }
        // Mid-roll ad switching to METHOD=NONE (same template/dir, caught by DISCONTINUITY + KEY mutation!)
        m3u8.push_str("#EXT-X-DISCONTINUITY\n");
        m3u8.push_str("#EXT-X-KEY:METHOD=NONE\n");
        for i in 1..=3 {
            m3u8.push_str(&format!("#EXTINF:4.0,\nseg_ad_{i:02}.ts\n"));
        }
        // Main part 2 restoring AES-128 key1 (and later rotating to key2 after another ad)
        m3u8.push_str("#EXT-X-DISCONTINUITY\n");
        m3u8.push_str("#EXT-X-KEY:METHOD=AES-128,URI=\"main_k1.key\",IV=0x0000000000000001\n");
        for i in 41..=80 {
            m3u8.push_str(&format!("#EXTINF:4.0,\nseg_{i:04}.ts\n"));
        }
        m3u8.push_str("#EXT-X-ENDLIST\n");

        let rep = clean_m3u8_playlist(&base, &m3u8);
        assert_eq!(rep.cleaned_playlist, m3u8);
        assert_eq!(rep.stats.removed_segments, 0);
        assert_eq!(rep.stats.safety_state, "protected_passthrough");
        assert!(rep.stats.timeline.is_none());
    }

    #[test]
    fn removes_scte35_cue_out_and_daterange_ad_breaks_with_fuse_protection() {
        let base = Url::parse("https://cdn.example.com/vod/scte/index.m3u8").unwrap();
        let mut m3u8 = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n");
        for i in 1..=45 {
            m3u8.push_str(&format!("#EXTINF:4.0,\nseg_{i:04}.ts\n"));
        }
        // Explicit CUE-OUT ad with identical template and NO DISCONTINUITY
        m3u8.push_str("#EXT-OATCLS-SCTE35:/DAlAAAA\n");
        m3u8.push_str("#EXT-X-CUE-OUT:12.0\n");
        for i in 46..=48 {
            m3u8.push_str(&format!("#EXTINF:4.0,\nseg_{i:04}.ts\n"));
        }
        m3u8.push_str("#EXT-X-CUE-IN\n");
        for i in 49..=90 {
            m3u8.push_str(&format!("#EXTINF:4.0,\nseg_{i:04}.ts\n"));
        }
        // Explicit DATERANGE SCTE35-OUT ad
        m3u8.push_str("#EXT-X-DATERANGE:ID=\"ad2\",PLANNED-DURATION=8.0,SCTE35-OUT=0xFC30\n");
        for i in 91..=92 {
            m3u8.push_str(&format!("#EXTINF:4.0,\nseg_{i:04}.ts\n"));
        }
        m3u8.push_str("#EXT-X-DATERANGE:ID=\"ad2\",DURATION=8.0,SCTE35-IN=0xFC30\n");
        for i in 93..=130 {
            m3u8.push_str(&format!("#EXTINF:4.0,\nseg_{i:04}.ts\n"));
        }
        m3u8.push_str("#EXT-X-ENDLIST\n");

        let rep = clean_m3u8_playlist(&base, &m3u8);
        assert!(!rep.stats.circuit_broken);
        assert_eq!(rep.stats.removed_segments, 5);
        assert!(!rep.cleaned_playlist.contains("seg_0046.ts"));
        assert!(!rep.cleaned_playlist.contains("seg_0091.ts"));
        assert!(!rep.cleaned_playlist.contains("#EXT-X-CUE-OUT"));
        assert!(!rep.cleaned_playlist.contains("#EXT-X-CUE-IN"));
        assert!(!rep.cleaned_playlist.contains("SCTE35-OUT"));
        assert!(!rep.cleaned_playlist.contains("SCTE35-IN"));
        assert!(rep.cleaned_playlist.contains("seg_0045.ts"));
        assert!(rep.cleaned_playlist.contains("seg_0049.ts"));
        assert!(rep.cleaned_playlist.contains("seg_0093.ts"));
    }

    #[test]
    fn detects_and_strips_stealth_sequence_jump_midroll_without_discontinuity() {
        let base = Url::parse("https://cdn.example.com/vod/stealth/index.m3u8").unwrap();
        let mut m3u8 = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n");
        for i in 1..=50 {
            m3u8.push_str(&format!("#EXTINF:4.0,\nseg_{i:04}.ts\n"));
        }
        // Stealth injection: same host, same dir, same template, NO DISCONTINUITY, seq jumps >50!
        for i in 9001..=9003 {
            m3u8.push_str(&format!("#EXTINF:4.0,\nseg_{i:04}.ts\n"));
        }
        // Immediately resumes main sequence at 51!
        for i in 51..=100 {
            m3u8.push_str(&format!("#EXTINF:4.0,\nseg_{i:04}.ts\n"));
        }
        m3u8.push_str("#EXT-X-ENDLIST\n");

        let rep = clean_m3u8_playlist(&base, &m3u8);
        assert!(!rep.stats.circuit_broken);
        assert_eq!(rep.stats.removed_segments, 3);
        assert!((rep.stats.skipped_duration_sec - 12.0).abs() < 0.01);
        assert!(!rep.cleaned_playlist.contains("seg_9001.ts"));
        assert!(!rep.cleaned_playlist.contains("seg_9003.ts"));
        assert!(rep.cleaned_playlist.contains("seg_0050.ts"));
        assert!(rep.cleaned_playlist.contains("seg_0051.ts"));
    }
}
