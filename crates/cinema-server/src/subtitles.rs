//! Subtitle conversion (SRT / ASS / SSA / VTT -> WebVTT) plus FFmpeg
//! audio/subtitle track probing and embedded subtitle WebVTT extraction.

use regex::Regex;
use serde::Serialize;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{OnceLock,atomic::{AtomicBool,AtomicUsize,Ordering}};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize)]
pub struct MediaTrackInfo {
    pub stream_index: usize,
    pub track_order: usize,
    pub kind: String, // "audio" | "subtitle"
    pub codec: String,
    pub language: String,
    pub title: String,
    pub channels: String,
    pub label: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct MediaTrackProbe {
    pub audio_tracks: Vec<MediaTrackInfo>,
    pub subtitle_tracks: Vec<MediaTrackInfo>,
}

fn srt_time_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^(\d{1,2}):(\d{2}):(\d{2})[,.](\d{1,3})\s*-->\s*(\d{1,2}):(\d{2}):(\d{2})[,.](\d{1,3})(.*)$")
            .expect("valid srt timestamp regex")
    })
}

fn ffmpeg_stream_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"Stream\s+#\d+:(\d+)(?:\[[^\]]*\])?(?:\(([^)]+)\))?:\s+(Audio|Subtitle|Video|Data|Attachment):\s*(.+)$",
        )
        .expect("valid ffmpeg stream regex")
    })
}

fn ass_drawing_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\\p([0-9]+)").expect("valid ass drawing regex"))
}

fn parse_ass_time(raw: &str) -> Option<(u64, String)> {
    let trimmed = raw.trim();
    let mut parts = trimmed.split(':');
    let h: u64 = parts.next()?.trim().parse().ok()?;
    let m: u64 = parts.next()?.trim().parse().ok()?;
    let sec_part = parts.next()?.trim();
    let (s_str, frac_str) = match sec_part.split_once('.').or_else(|| sec_part.split_once(',')) {
        Some((s, f)) => (s, f),
        None => (sec_part, "0"),
    };
    let s: u64 = s_str.trim().parse().ok()?;
    let frac_digits: String = frac_str.chars().take_while(|c| c.is_ascii_digit()).collect();
    let ms: u64 = match frac_digits.len() {
        0 => 0,
        1 => frac_digits.parse::<u64>().ok()? * 100,
        2 => frac_digits.parse::<u64>().ok()? * 10,
        _ => frac_digits[..3].parse::<u64>().ok()?,
    };
    let total_ms = ((h * 3600) + (m * 60) + s) * 1000 + ms;
    Some((total_ms, format!("{h:02}:{m:02}:{s:02}.{ms:03}")))
}

/// Strip `{...}` ASS override tags, drop drawing-command runs (`\p1`..`\p9`),
/// and convert `\N` / `\n` / `\h` escape sequences.
fn clean_ass_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    let mut in_drawing = false;

    while let Some(ch) = chars.next() {
        if ch == '{' {
            let mut tag_buf = String::new();
            for tc in chars.by_ref() {
                if tc == '}' {
                    break;
                }
                tag_buf.push(tc);
            }
            for cap in ass_drawing_tag_regex().captures_iter(&tag_buf) {
                if let Some(level) = cap.get(1).and_then(|m| m.as_str().parse::<u32>().ok()) {
                    in_drawing = level > 0;
                }
            }
            continue;
        }
        if in_drawing {
            continue;
        }
        if ch == '\\' {
            match chars.peek().copied() {
                Some('N') | Some('n') => {
                    chars.next();
                    out.push('\n');
                    continue;
                }
                Some('h') => {
                    chars.next();
                    out.push(' ');
                    continue;
                }
                _ => {}
            }
        }
        out.push(ch);
    }

    out.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn convert_ass_to_vtt(normalized: &str) -> String {
    let has_events_header = normalized
        .lines()
        .any(|l| l.trim().eq_ignore_ascii_case("[Events]"));
    let mut in_events = !has_events_header;

    let mut start_idx: usize = 1;
    let mut end_idx: usize = 2;
    let mut text_idx: usize = 9;
    let mut total_cols: usize = 10;

    let mut cues: Vec<(u64, u64, String, String, String)> = Vec::new();

    for line in normalized.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(';') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_events = trimmed.eq_ignore_ascii_case("[Events]");
            continue;
        }
        if !in_events {
            continue;
        }

        if let Some(rest) = trimmed
            .strip_prefix("Format:")
            .or_else(|| trimmed.strip_prefix("format:"))
        {
            let cols: Vec<String> = rest
                .split(',')
                .map(|c| c.trim().to_ascii_lowercase())
                .collect();
            if !cols.is_empty() {
                total_cols = cols.len();
                if let Some(i) = cols.iter().position(|c| c == "start") {
                    start_idx = i;
                }
                if let Some(i) = cols.iter().position(|c| c == "end") {
                    end_idx = i;
                }
                if let Some(i) = cols.iter().position(|c| c == "text") {
                    text_idx = i;
                }
            }
            continue;
        }

        if let Some(rest) = trimmed
            .strip_prefix("Dialogue:")
            .or_else(|| trimmed.strip_prefix("dialogue:"))
        {
            let fields: Vec<&str> = rest.splitn(total_cols.max(text_idx + 1), ',').collect();
            if fields.len() <= start_idx.max(end_idx).max(text_idx) {
                continue;
            }
            let Some((start_ms, start_vtt)) = parse_ass_time(fields[start_idx]) else {
                continue;
            };
            let Some((end_ms, end_vtt)) = parse_ass_time(fields[end_idx]) else {
                continue;
            };
            let text = clean_ass_text(fields[text_idx]);
            if text.is_empty() {
                continue;
            }
            cues.push((start_ms, end_ms, start_vtt, end_vtt, text));
        }
    }

    cues.sort_by_key(|(s, e, _, _, _)| (*s, *e));

    let mut out = String::from("WEBVTT\n\n");
    for (_, _, start_vtt, end_vtt, text) in cues {
        out.push_str(&start_vtt);
        out.push_str(" --> ");
        out.push_str(&end_vtt);
        out.push('\n');
        out.push_str(&text);
        out.push_str("\n\n");
    }
    out
}

fn convert_srt_to_vtt(normalized: &str) -> String {
    let re = srt_time_regex();
    let mut out = String::from("WEBVTT\n\n");
    for line in normalized.lines() {
        let trimmed = line.trim();
        if let Some(cap) = re.captures(trimmed) {
            let h1: u32 = cap[1].parse().unwrap_or(0);
            let m1 = &cap[2];
            let s1 = &cap[3];
            let ms1 = pad_ms(&cap[4]);
            let h2: u32 = cap[5].parse().unwrap_or(0);
            let m2 = &cap[6];
            let s2 = &cap[7];
            let ms2 = pad_ms(&cap[8]);
            let tail = &cap[9];
            out.push_str(&format!(
                "{h1:02}:{m1}:{s1}.{ms1} --> {h2:02}:{m2}:{s2}.{ms2}{tail}\n"
            ));
        } else {
            out.push_str(line.trim_end());
            out.push('\n');
        }
    }
    out
}

fn pad_ms(raw: &str) -> String {
    match raw.len() {
        0 => "000".to_string(),
        1 => format!("{raw}00"),
        2 => format!("{raw}0"),
        _ => raw[..3].to_string(),
    }
}

/// Convert SRT, ASS, SSA, or VTT subtitle text into a valid WebVTT string.
pub fn convert_subtitle_to_vtt(raw: &str, ext: &str) -> String {
    let stripped = raw.trim_start_matches('\u{feff}');
    let normalized = stripped.replace("\r\n", "\n").replace('\r', "\n");
    let ext_lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    let trimmed_start = normalized.trim_start();

    if ext_lower == "vtt" || ext_lower == "webvtt" || trimmed_start.starts_with("WEBVTT") {
        if let Some(first_nl) = trimmed_start.find('\n') {
            let first_line = trimmed_start[..first_nl].trim();
            let rest = trimmed_start[first_nl + 1..].trim_start_matches('\n');
            if first_line.starts_with("WEBVTT") {
                return format!("{first_line}\n\n{rest}");
            }
        } else if trimmed_start.starts_with("WEBVTT") {
            return format!("{trimmed_start}\n\n");
        }
        return format!("WEBVTT\n\n{trimmed_start}");
    }

    if ext_lower == "ass"
        || ext_lower == "ssa"
        || normalized.contains("[Events]")
        || normalized.contains("Dialogue:")
    {
        return convert_ass_to_vtt(&normalized);
    }

    convert_srt_to_vtt(&normalized)
}

fn language_display_name(code: &str) -> String {
    match code.trim().to_ascii_lowercase().as_str() {
        "" | "und" => String::new(),
        "chi" | "zho" | "zh" | "zh-cn" | "chs" | "sc" => "中文".to_string(),
        "cht" | "zht" | "tc" | "zh-tw" | "zh-hk" => "繁体中文".to_string(),
        "yue" => "粤语".to_string(),
        "eng" | "en" => "英语".to_string(),
        "jpn" | "ja" => "日语".to_string(),
        "kor" | "ko" => "韩语".to_string(),
        "fre" | "fra" | "fr" => "法语".to_string(),
        "ger" | "deu" | "de" => "德语".to_string(),
        "spa" | "es" => "西班牙语".to_string(),
        "rus" | "ru" => "俄语".to_string(),
        "ita" | "it" => "意大利语".to_string(),
        "por" | "pt" => "葡萄牙语".to_string(),
        "ara" | "ar" => "阿拉伯语".to_string(),
        "tha" | "th" => "泰语".to_string(),
        "vie" | "vi" => "越南语".to_string(),
        other => other.to_ascii_uppercase(),
    }
}

fn normalize_channels(raw: &str) -> String {
    let trimmed = raw.trim();
    let base = trimmed
        .split('(')
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_ascii_lowercase();
    match base.as_str() {
        "mono" => "Mono".to_string(),
        "stereo" => "2.0".to_string(),
        "quad" => "4.0".to_string(),
        "2.1" | "3.0" | "3.1" | "4.0" | "4.1" | "5.0" | "5.1" | "6.1" | "7.1" => base,
        _ if base.ends_with("channels") => base,
        _ => String::new(),
    }
}

fn build_track_label(track: &MediaTrackInfo) -> String {
    let lang_name = language_display_name(&track.language);
    let primary = if !track.title.is_empty() {
        if !lang_name.is_empty() && !track.title.contains(&lang_name) {
            format!("{} · {}", lang_name, track.title)
        } else {
            track.title.clone()
        }
    } else if !lang_name.is_empty() {
        lang_name
    } else if track.kind == "audio" {
        format!("音轨 {}", track.track_order + 1)
    } else {
        format!("字幕 {}", track.track_order + 1)
    };

    let codec_up = track.codec.trim().to_ascii_uppercase();
    let tech = if track.kind == "audio" {
        match (codec_up.is_empty(), track.channels.is_empty()) {
            (false, false) => format!("{} {}", codec_up, track.channels),
            (false, true) => codec_up,
            (true, false) => track.channels.clone(),
            (true, true) => String::new(),
        }
    } else {
        codec_up
    };

    if tech.is_empty() {
        primary
    } else {
        format!("{primary} · {tech}")
    }
}

/// Parse `ffmpeg -hide_banner -i ...` stderr output into audio & subtitle track lists.
pub fn parse_ffmpeg_tracks_stderr(stderr: &str) -> MediaTrackProbe {
    let re = ffmpeg_stream_regex();
    let mut probe = MediaTrackProbe::default();
    // Track currently active target: (is_audio, index_in_vec)
    let mut current: Option<(bool, usize)> = None;

    for raw_line in stderr.lines() {
        let line = raw_line.trim_end();
        if let Some(cap) = re.captures(line) {
            let stream_index: usize = cap[1].parse().unwrap_or(0);
            let language = cap
                .get(2)
                .map(|m| m.as_str().trim().to_string())
                .unwrap_or_default();
            let kind_raw = &cap[3];
            let details = cap[4].trim();

            if kind_raw != "Audio" && kind_raw != "Subtitle" {
                current = None;
                continue;
            }

            let is_audio = kind_raw == "Audio";
            let segments: Vec<&str> = details.split(',').map(|s| s.trim()).collect();
            let codec = segments
                .first()
                .and_then(|s| s.split_whitespace().next())
                .unwrap_or_default()
                .to_string();

            let mut channels = String::new();
            if is_audio {
                for seg in segments.iter().skip(1) {
                    let norm = normalize_channels(seg);
                    if !norm.is_empty() {
                        channels = norm;
                        break;
                    }
                }
            }

            let track_order = if is_audio {
                probe.audio_tracks.len()
            } else {
                probe.subtitle_tracks.len()
            };

            let mut info = MediaTrackInfo {
                stream_index,
                track_order,
                kind: if is_audio {
                    "audio".to_string()
                } else {
                    "subtitle".to_string()
                },
                codec,
                language,
                title: String::new(),
                channels,
                label: String::new(),
            };
            info.label = build_track_label(&info);

            if is_audio {
                probe.audio_tracks.push(info);
                current = Some((true, probe.audio_tracks.len() - 1));
            } else {
                probe.subtitle_tracks.push(info);
                current = Some((false, probe.subtitle_tracks.len() - 1));
            }
            continue;
        }

        // Reset current stream if a top-level section begins
        let trimmed = line.trim();
        if trimmed.starts_with("Output #")
            || trimmed.starts_with("Chapter #")
            || trimmed.starts_with("At least one output")
            || trimmed.starts_with("Duration:")
        {
            current = None;
            continue;
        }

        if let Some((is_audio, idx)) = current {
            if let Some((k, v)) = trimmed.split_once(':') {
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim();
                if !val.is_empty() && (key == "title" || key == "language") {
                    let target = if is_audio {
                        &mut probe.audio_tracks[idx]
                    } else {
                        &mut probe.subtitle_tracks[idx]
                    };
                    if key == "title" {
                        target.title = val.to_string();
                    } else if key == "language" && target.language.is_empty() {
                        target.language = val.to_string();
                    }
                    target.label = build_track_label(target);
                }
            }
        }
    }

    probe
}

fn format_ffmpeg_headers(headers: &[(String, String)]) -> String {
    let mut out = String::new();
    for (k, v) in headers {
        let kt = k.trim();
        let vt = v.trim();
        if !kt.is_empty() && !vt.is_empty() {
            out.push_str(kt);
            out.push_str(": ");
            out.push_str(vt);
            out.push_str("\r\n");
        }
    }
    out
}

fn apply_ffmpeg_http_args(cmd: &mut Command, source_url: &str, headers: &[(String, String)]) {
    let is_http = source_url.starts_with("http://") || source_url.starts_with("https://");
    if is_http {
        cmd.args(["-rw_timeout", "8000000"]);
        let hdr = format_ffmpeg_headers(headers);
        if !hdr.is_empty() {
            cmd.args(["-headers", &hdr]);
        }
    }
}

fn run_ffmpeg_with_timeout(
    cmd: &mut Command,
    timeout: Duration,
) -> Result<(bool, Vec<u8>, Vec<u8>), String> {
    run_ffmpeg_owned(cmd,timeout,None,None)
}
fn drain_bounded<R:Read>(pipe:Option<R>)->(Vec<u8>,bool){
    const CAP:usize=8*1024*1024;
    let mut bytes=Vec::new();let mut overflow=false;
    if let Some(mut r)=pipe {
        let mut buf=[0u8;8192];
        while let Ok(n)=r.read(&mut buf){if n==0{break;}let keep=n.min(CAP.saturating_sub(bytes.len()));bytes.extend_from_slice(&buf[..keep]);overflow |= keep<n;}
    }
    (bytes,overflow)
}
pub(crate) fn run_ffmpeg_owned(cmd:&mut Command,timeout:Duration,cancel:Option<&AtomicBool>,spawn_count:Option<&AtomicUsize>)->Result<(bool,Vec<u8>,Vec<u8>),String>{
    if cancel.is_some_and(|c|c.load(Ordering::Relaxed)){return Err("cancelled".into());}
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("启动 FFmpeg 失败: {e}"))?;
    if let Some(count)=spawn_count{count.fetch_add(1,Ordering::Relaxed);}

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let out_handle=std::thread::spawn(move||drain_bounded(stdout_pipe));
    let err_handle=std::thread::spawn(move||drain_bounded(stderr_pipe));

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if start.elapsed() >= timeout || cancel.is_some_and(|c|c.load(Ordering::Relaxed)) {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {let _=child.kill();let _=child.wait();break None;},
        }
    };

    let (stdout,out_overflow)=out_handle.join().unwrap_or_default();
    let (stderr,err_overflow)=err_handle.join().unwrap_or_default();
    if cancel.is_some_and(|c|c.load(Ordering::Relaxed)){return Err("cancelled".into());}
    if out_overflow||err_overflow{return Err("FFmpeg output exceeded bound".into());}

    match status {
        Some(st) => Ok((st.success(), stdout, stderr)),
        None => Err("FFmpeg 执行超时".to_string()),
    }
}

/// Probe available audio and subtitle tracks of a local file or remote stream using FFmpeg.
pub fn probe_media_tracks(ffmpeg_exe:&Path,source_url:&str,headers:&[(String,String)])->MediaTrackProbe{
    probe_media_tracks_checked(ffmpeg_exe,source_url,headers,None,None).unwrap_or_default()
}
pub(crate) fn probe_media_tracks_checked(ffmpeg_exe:&Path,source_url:&str,headers:&[(String,String)],cancel:Option<&AtomicBool>,spawn_count:Option<&AtomicUsize>)->Result<MediaTrackProbe,String>{
    let url=source_url.trim();if url.is_empty()||!ffmpeg_exe.is_file(){return Err("tool_or_media_unavailable".into());}
    let mut cmd=crate::pack_runtime_trust::verified_tool_command(ffmpeg_exe)?;
    cmd.arg("-hide_banner");apply_ffmpeg_http_args(&mut cmd,url,headers);cmd.args(["-i",url]);
    let (_,_,stderr)=run_ffmpeg_owned(&mut cmd,Duration::from_secs(10),cancel,spawn_count)?;
    let text=String::from_utf8_lossy(&stderr);
    // With only -i ffmpeg exits nonzero (no output specified); require actual input identification.
    if !text.lines().any(|line|line.starts_with("Input #0,")){return Err("media_probe_failed".into());}
    Ok(parse_ffmpeg_tracks_stderr(&text))
}

/// Extract an embedded subtitle stream (`0:<stream_idx>`) as WebVTT via FFmpeg.
pub fn extract_embedded_subtitle_vtt(
    ffmpeg_exe: &Path,
    source_url: &str,
    headers: &[(String, String)],
    stream_idx: usize,
) -> Result<String, String> {
    extract_embedded_subtitle_vtt_checked(ffmpeg_exe,source_url,headers,stream_idx,None)
}
pub(crate) fn extract_embedded_subtitle_vtt_checked(ffmpeg_exe:&Path,source_url:&str,headers:&[(String,String)],stream_idx:usize,cancel:Option<&AtomicBool>)->Result<String,String>{
    let url = source_url.trim();
    if url.is_empty() {
        return Err("媒体地址为空".to_string());
    }
    if !ffmpeg_exe.is_file() {
        return Err("未找到 FFmpeg 可执行文件".to_string());
    }

    let mut cmd=crate::pack_runtime_trust::verified_tool_command(ffmpeg_exe)?;
    cmd.args(["-hide_banner", "-loglevel", "error"]);
    apply_ffmpeg_http_args(&mut cmd, url, headers);
    cmd.args([
        "-i",
        url,
        "-map",
        &format!("0:{stream_idx}"),
        "-f",
        "webvtt",
        "pipe:1",
    ]);

    let (ok, stdout, stderr) = run_ffmpeg_owned(&mut cmd, Duration::from_secs(20),cancel,None)?;
    let text = String::from_utf8_lossy(&stdout).to_string();
    if !ok || text.trim().is_empty() {
        let err_msg = String::from_utf8_lossy(&stderr).trim().to_string();
        return Err(if err_msg.is_empty() {
            "提取内嵌字幕失败（可能为图形字幕 PGS/VobSub 或流不存在）".to_string()
        } else {
            format!("提取内嵌字幕失败: {err_msg}")
        });
    }
    Ok(convert_subtitle_to_vtt(&text, "vtt"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_srt_with_bom_to_webvtt() {
        let srt = "\u{feff}1\r\n00:00:01,500 --> 00:00:04,250\r\nHello, Cinema!\r\nSecond line\r\n\r\n2\r\n0:01:02,5 --> 0:01:05,000\r\nNext cue\r\n";
        let vtt = convert_subtitle_to_vtt(srt, "srt");
        assert!(vtt.starts_with("WEBVTT\n\n"));
        assert!(vtt.contains("00:00:01.500 --> 00:00:04.250\nHello, Cinema!\nSecond line"));
        assert!(vtt.contains("00:01:02.500 --> 00:01:05.000\nNext cue"));
    }

    #[test]
    fn converts_ass_with_override_tags_newlines_and_skips_drawings() {
        let ass = r#"[Script Info]
Title: Test

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:05.12,0:00:08.50,Default,,0,0,0,,{\an8\pos(640,50)}第一行\N第二行,带逗号
Dialogue: 0,0:00:09.00,0:00:10.00,Draw,,0,0,0,,{\p1}m 0 0 l 100 0 100 100{\p0}
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,开场字幕\h空格
"#;
        let vtt = convert_subtitle_to_vtt(ass, "ass");
        assert!(vtt.starts_with("WEBVTT\n\n"));
        assert!(!vtt.contains("{\\an8"));
        assert!(!vtt.contains("m 0 0 l 100"));
        assert!(vtt.contains("00:00:05.120 --> 00:00:08.500\n第一行\n第二行,带逗号"));
        assert!(vtt.contains("00:00:01.000 --> 00:00:03.000\n开场字幕 空格"));
        // Sorted chronologically
        let pos1 = vtt.find("00:00:01.000").unwrap();
        let pos2 = vtt.find("00:00:05.120").unwrap();
        assert!(pos1 < pos2);
    }

    #[test]
    fn preserves_existing_vtt_cleanly() {
        let vtt_in = "\u{feff}WEBVTT\r\n\r\n00:00:01.000 --> 00:00:02.000\r\nHi\r\n";
        let vtt = convert_subtitle_to_vtt(vtt_in, "vtt");
        assert!(vtt.starts_with("WEBVTT\n\n"));
        assert!(vtt.contains("00:00:01.000 --> 00:00:02.000\nHi"));
    }

    #[test]
    fn parses_ffmpeg_stderr_audio_and_subtitle_tracks() {
        let stderr = r#"
Input #0, matroska,webm, from 'movie.mkv':
  Duration: 02:10:00.00, start: 0.000000, bitrate: 12000 kb/s
  Stream #0:0(eng): Video: hevc (Main 10), yuv420p10le(tv, bt2020nc/bt2020/smpte2084), 3840x2160
    Metadata:
      title           : Main 4K HDR Video
  Stream #0:1(chi): Audio: eac3, 48000 Hz, 5.1(side), fltp, 640 kb/s (default)
  Stream #0:2(jpn): Audio: aac (LC), 48000 Hz, stereo, fltp
    Metadata:
      title           : 日语原声
  Stream #0:3(eng): Subtitle: subrip
    Metadata:
      title           : English SDH
  Stream #0:4(chi): Subtitle: ass (default)
    Metadata:
      title           : 简体中文字幕
At least one output file must be specified
"#;

        let probe = parse_ffmpeg_tracks_stderr(stderr);
        assert_eq!(probe.audio_tracks.len(), 2);
        assert_eq!(probe.subtitle_tracks.len(), 2);

        let a0 = &probe.audio_tracks[0];
        assert_eq!(a0.stream_index, 1);
        assert_eq!(a0.track_order, 0);
        assert_eq!(a0.kind, "audio");
        assert_eq!(a0.codec, "eac3");
        assert_eq!(a0.language, "chi");
        assert_eq!(a0.channels, "5.1");
        assert_eq!(a0.label, "中文 · EAC3 5.1");

        let a1 = &probe.audio_tracks[1];
        assert_eq!(a1.stream_index, 2);
        assert_eq!(a1.track_order, 1);
        assert_eq!(a1.channels, "2.0");
        assert_eq!(a1.title, "日语原声");
        assert_eq!(a1.label, "日语原声 · AAC 2.0");

        let s0 = &probe.subtitle_tracks[0];
        assert_eq!(s0.stream_index, 3);
        assert_eq!(s0.track_order, 0);
        assert_eq!(s0.kind, "subtitle");
        assert_eq!(s0.codec, "subrip");
        assert_eq!(s0.language, "eng");
        assert_eq!(s0.title, "English SDH");
        assert_eq!(s0.label, "英语 · English SDH · SUBRIP");

        let s1 = &probe.subtitle_tracks[1];
        assert_eq!(s1.stream_index, 4);
        assert_eq!(s1.track_order, 1);
        assert_eq!(s1.codec, "ass");
        assert_eq!(s1.label, "简体中文字幕 · ASS");
    }
}
