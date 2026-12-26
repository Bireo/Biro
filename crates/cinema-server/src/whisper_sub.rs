//! Offline Local Whisper AI Subtitle Generation & Smart Chinese/Bilingual Translation (`whisper_sub.rs`):
//!
//! Uses the user's downloaded `ffmpeg.exe` + `whisper.cpp` (`whisper-cli.exe` + `ggml-large-v3-turbo-q5_0.bin`)
//! to transcribe any playing video stream (local/VOD/cloud/HLS) into timestamped WebVTT cues locally,
//! with optional zero-key Chinese / bilingual translation and automatic offline fallback.

use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, RwLock};
use std::time::Duration;

#[derive(Debug, Clone, Deserialize)]
pub struct WhisperSubStartReq {
    pub stream_url: String,
    #[serde(default)]
    pub start_sec: f64,
    /// Duration window in seconds to transcribe (default 600s = 10 min chunk for fast response; 0 = full up to 3600s).
    #[serde(default = "default_window_sec")]
    pub duration_sec: f64,
    /// `"bilingual"` | `"zh"` | `"original"`
    #[serde(default = "default_mode")]
    pub mode: String,
    /// `"auto"` | `"en"` | `"ja"` | `"ko"` | `"zh"`
    #[serde(default = "default_lang")]
    pub language: String,
}

fn default_window_sec() -> f64 {
    600.0
}

fn default_mode() -> String {
    "bilingual".to_string()
}

fn default_lang() -> String {
    "auto".to_string()
}

#[derive(Debug, Clone, Serialize)]
pub struct WhisperSubJobState {
    pub job_id: String,
    /// `"extracting"` | `"transcribing"` | `"translating"` | `"completed"` | `"failed"`
    pub status: String,
    pub progress: u8,
    pub message: String,
    pub mode: String,
    pub cue_count: usize,
    pub translated: bool,
    pub vtt: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Default)]
pub struct WhisperSubManager {
    jobs: Arc<RwLock<HashMap<String, WhisperSubJobState>>>,
}

impl WhisperSubManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get_job(&self, job_id: &str) -> Option<WhisperSubJobState> {
        self.jobs.read().ok()?.get(job_id).cloned()
    }

    fn update_job(&self, st: WhisperSubJobState) {
        if let Ok(mut map) = self.jobs.write() {
            if map.len() > 12 {
                if let Some(oldest) = map.keys().next().cloned() {
                    map.remove(&oldest);
                }
            }
            map.insert(st.job_id.clone(), st);
        }
    }

    pub fn start_job(
        &self,
        ffmpeg_exe: PathBuf,
        whisper_cli: PathBuf,
        whisper_model: PathBuf,
        http: Client,
        req: WhisperSubStartReq,
    ) -> WhisperSubJobState {
        let job_id = format!("wh_{}", uuid::Uuid::new_v4().simple());
        let mode = match req.mode.trim().to_ascii_lowercase().as_str() {
            "zh" => "zh".to_string(),
            "original" => "original".to_string(),
            _ => "bilingual".to_string(),
        };
        let lang = {
            let l = req.language.trim().to_ascii_lowercase();
            if l.is_empty() || l == "auto" {
                "auto".to_string()
            } else {
                l
            }
        };
        let start_sec = req.start_sec.max(0.0);
        let duration_sec = if req.duration_sec <= 0.0 {
            1800.0
        } else {
            req.duration_sec.clamp(60.0, 3600.0)
        };

        let init = WhisperSubJobState {
            job_id: job_id.clone(),
            status: "extracting".into(),
            progress: 8,
            message: "正在用 FFmpeg 提取 16kHz 音轨…".into(),
            mode: mode.clone(),
            cue_count: 0,
            translated: false,
            vtt: None,
            error: None,
        };
        self.update_job(init.clone());

        let mgr = self.clone();
        let stream_url = req.stream_url.clone();
        tokio::spawn(async move {
            let work_dir = std::env::temp_dir().join(format!("biro-whisper-{}", job_id));
            let _ = std::fs::create_dir_all(&work_dir);
            let wav_path = work_dir.join("audio_16k.wav");
            let out_prefix = work_dir.join("transcript");
            let raw_vtt_path = work_dir.join("transcript.vtt");

            // Step 1: Extract mono 16kHz PCM WAV via local FFmpeg
            let ff_res = tokio::task::spawn_blocking({
                let ffmpeg_exe = ffmpeg_exe.clone();
                let stream_url = stream_url.clone();
                let wav_path = wav_path.clone();
                move || extract_audio_wav(&ffmpeg_exe, &stream_url, start_sec, duration_sec, &wav_path)
            })
            .await;

            match ff_res {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    let _ = std::fs::remove_dir_all(&work_dir);
                    mgr.update_job(WhisperSubJobState {
                        job_id,
                        status: "failed".into(),
                        progress: 0,
                        message: "音轨提取失败".into(),
                        mode,
                        cue_count: 0,
                        translated: false,
                        vtt: None,
                        error: Some(e),
                    });
                    return;
                }
                Err(e) => {
                    let _ = std::fs::remove_dir_all(&work_dir);
                    mgr.update_job(WhisperSubJobState {
                        job_id,
                        status: "failed".into(),
                        progress: 0,
                        message: "音轨提取线程异常".into(),
                        mode,
                        cue_count: 0,
                        translated: false,
                        vtt: None,
                        error: Some(e.to_string()),
                    });
                    return;
                }
            }

            // Step 2: Transcribe locally with downloaded whisper-cli + ggml-large-v3-turbo-q5_0.bin
            mgr.update_job(WhisperSubJobState {
                job_id: job_id.clone(),
                status: "transcribing".into(),
                progress: 35,
                message: "Whisper large-v3-turbo 正在本地识别语音并生成时间轴…".into(),
                mode: mode.clone(),
                cue_count: 0,
                translated: false,
                vtt: None,
                error: None,
            });

            let wh_res = tokio::task::spawn_blocking({
                let whisper_cli = whisper_cli.clone();
                let whisper_model = whisper_model.clone();
                let wav_path = wav_path.clone();
                let out_prefix = out_prefix.clone();
                let raw_vtt_path = raw_vtt_path.clone();
                let lang = lang.clone();
                move || run_whisper_cli(&whisper_cli, &whisper_model, &wav_path, &out_prefix, &raw_vtt_path, &lang)
            })
            .await;

            let raw_vtt = match wh_res {
                Ok(Ok(text)) => text,
                Ok(Err(e)) => {
                    let _ = std::fs::remove_dir_all(&work_dir);
                    mgr.update_job(WhisperSubJobState {
                        job_id,
                        status: "failed".into(),
                        progress: 0,
                        message: "Whisper 本地识别失败".into(),
                        mode,
                        cue_count: 0,
                        translated: false,
                        vtt: None,
                        error: Some(e),
                    });
                    return;
                }
                Err(e) => {
                    let _ = std::fs::remove_dir_all(&work_dir);
                    mgr.update_job(WhisperSubJobState {
                        job_id,
                        status: "failed".into(),
                        progress: 0,
                        message: "Whisper 识别线程异常".into(),
                        mode,
                        cue_count: 0,
                        translated: false,
                        vtt: None,
                        error: Some(e.to_string()),
                    });
                    return;
                }
            };

            let _ = std::fs::remove_dir_all(&work_dir);

            let mut cues = parse_and_shift_vtt_cues(&raw_vtt, start_sec);
            if cues.is_empty() {
                mgr.update_job(WhisperSubJobState {
                    job_id,
                    status: "failed".into(),
                    progress: 0,
                    message: "当前片段未识别到有效人声对白".into(),
                    mode,
                    cue_count: 0,
                    translated: false,
                    vtt: None,
                    error: Some("未识别到语音对白，请确认片段包含清晰人声".into()),
                });
                return;
            }

            // Step 3: Optional zero-key Chinese / bilingual translation (graceful offline fallback)
            let mut translated = false;
            if mode != "original" && !is_mostly_chinese(&cues) {
                mgr.update_job(WhisperSubJobState {
                    job_id: job_id.clone(),
                    status: "translating".into(),
                    progress: 78,
                    message: format!("已识别 {} 条对白，正在生成中文/双语字幕…", cues.len()),
                    mode: mode.clone(),
                    cue_count: cues.len(),
                    translated: false,
                    vtt: None,
                    error: None,
                });
                translated = translate_cues_to_zh(&http, &mut cues).await;
            }

            let final_vtt = render_vtt(&cues, &mode, translated);
            let done_msg = if translated && mode == "bilingual" {
                format!("AI 双语字幕已就绪（共 {} 条）", cues.len())
            } else if translated && mode == "zh" {
                format!("AI 中文字幕已就绪（共 {} 条）", cues.len())
            } else {
                format!("AI 原语字幕已就绪（共 {} 条）", cues.len())
            };

            mgr.update_job(WhisperSubJobState {
                job_id,
                status: "completed".into(),
                progress: 100,
                message: done_msg,
                mode,
                cue_count: cues.len(),
                translated,
                vtt: Some(final_vtt),
                error: None,
            });
        });

        init
    }
}

#[derive(Debug, Clone)]
pub struct VttCue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub zh_text: Option<String>,
}

fn extract_audio_wav(
    ffmpeg_exe: &Path,
    stream_url: &str,
    start_sec: f64,
    duration_sec: f64,
    wav_path: &Path,
) -> Result<(), String> {
    let mut cmd = std::process::Command::new(ffmpeg_exe);
    cmd.arg("-y").arg("-nostdin");
    if start_sec > 0.5 {
        cmd.arg("-ss").arg(format!("{start_sec:.2}"));
    }
    cmd.arg("-i")
        .arg(stream_url)
        .arg("-t")
        .arg(format!("{duration_sec:.1}"))
        .arg("-vn")
        .arg("-ac")
        .arg("1")
        .arg("-ar")
        .arg("16000")
        .arg("-c:a")
        .arg("pcm_s16le")
        .arg(wav_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("启动 FFmpeg 提取音轨失败: {e}"))?;
    if !out.status.success() || !wav_path.is_file() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let tail: String = stderr
            .lines()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(format!("FFmpeg 音轨提取失败: {tail}"));
    }
    Ok(())
}

fn run_whisper_cli(
    whisper_cli: &Path,
    whisper_model: &Path,
    wav_path: &Path,
    out_prefix: &Path,
    raw_vtt_path: &Path,
    lang: &str,
) -> Result<String, String> {
    let threads = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 8))
        .unwrap_or(4);
    let mut cmd = std::process::Command::new(whisper_cli);
    if let Some(dir) = whisper_cli.parent() {
        let old_path = std::env::var("PATH").unwrap_or_default();
        cmd.env("PATH", format!("{};{old_path}", dir.to_string_lossy()));
    }
    cmd.arg("-m")
        .arg(whisper_model)
        .arg("-f")
        .arg(wav_path)
        .arg("-l")
        .arg(lang)
        .arg("-t")
        .arg(threads.to_string())
        .arg("-ovtt")
        .arg("-of")
        .arg(out_prefix)
        .arg("--no-prints")
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("启动 whisper-cli 失败: {e}"))?;
    if !out.status.success() || !raw_vtt_path.is_file() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "whisper-cli 推理异常: {}",
            stderr.trim().chars().take(240).collect::<String>()
        ));
    }
    std::fs::read_to_string(raw_vtt_path).map_err(|e| format!("读取 Whisper VTT 输出失败: {e}"))
}

fn parse_vtt_ts_ms(s: &str) -> Option<u64> {
    let clean = s.trim().replace(',', ".");
    let parts: Vec<&str> = clean.split(':').collect();
    let (h, m, sec_part) = match parts.len() {
        3 => (
            parts[0].parse::<u64>().ok()?,
            parts[1].parse::<u64>().ok()?,
            parts[2],
        ),
        2 => (0u64, parts[0].parse::<u64>().ok()?, parts[1]),
        _ => return None,
    };
    let mut sp = sec_part.split('.');
    let sec = sp.next()?.parse::<u64>().ok()?;
    let ms_raw = sp.next().unwrap_or("0");
    let ms_padded = format!("{ms_raw:0<3}");
    let ms = ms_padded[..3].parse::<u64>().ok()?;
    Some(((h * 3600 + m * 60 + sec) * 1000) + ms)
}

fn format_vtt_ts_ms(ms: u64) -> String {
    let total_sec = ms / 1000;
    let rem_ms = ms % 1000;
    let h = total_sec / 3600;
    let m = (total_sec % 3600) / 60;
    let s = total_sec % 60;
    format!("{h:02}:{m:02}:{s:02}.{rem_ms:03}")
}

pub fn parse_and_shift_vtt_cues(raw_vtt: &str, offset_sec: f64) -> Vec<VttCue> {
    let offset_ms = (offset_sec.max(0.0) * 1000.0).round() as u64;
    let mut out = Vec::new();
    let lines: Vec<&str> = raw_vtt.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        if let Some((a, b)) = line.split_once("-->") {
            let b_ts = b.trim().split_whitespace().next().unwrap_or("");
            if let (Some(st), Some(en)) = (parse_vtt_ts_ms(a), parse_vtt_ts_ms(b_ts)) {
                i += 1;
                let mut text_lines = Vec::new();
                while i < lines.len() {
                    let tl = lines[i].trim();
                    if tl.is_empty() {
                        break;
                    }
                    text_lines.push(tl);
                    i += 1;
                }
                let text = text_lines.join(" ").trim().to_string();
                if !text.is_empty() {
                    out.push(VttCue {
                        start_ms: st.saturating_add(offset_ms),
                        end_ms: en.saturating_add(offset_ms),
                        text,
                        zh_text: None,
                    });
                }
            }
        }
        i += 1;
    }
    out
}

fn is_mostly_chinese(cues: &[VttCue]) -> bool {
    let mut han = 0usize;
    let mut total = 0usize;
    for c in cues.iter().take(40) {
        for ch in c.text.chars() {
            if !ch.is_whitespace() && !ch.is_ascii_punctuation() {
                total += 1;
                if ('\u{4E00}'..='\u{9FFF}').contains(&ch) {
                    han += 1;
                }
            }
        }
    }
    total > 0 && (han * 100 / total) >= 45
}

async fn translate_cues_to_zh(http: &Client, cues: &mut [VttCue]) -> bool {
    const SEP: &str = "\n";
    let mut any_ok = false;
    for chunk in cues.chunks_mut(16) {
        let joined: String = chunk
            .iter()
            .map(|c| c.text.replace('\n', " "))
            .collect::<Vec<_>>()
            .join(SEP);
        let Ok(resp) = http
            .get("https://translate.googleapis.com/translate_a/single")
            .query(&[
                ("client", "gtx"),
                ("sl", "auto"),
                ("tl", "zh-CN"),
                ("dt", "t"),
                ("q", joined.as_str()),
            ])
            .timeout(Duration::from_secs(6))
            .send()
            .await
        else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(val) = resp.json::<serde_json::Value>().await else {
            continue;
        };
        let mut combined = String::new();
        if let Some(arr) = val.get(0).and_then(|v| v.as_array()) {
            for seg in arr {
                if let Some(s) = seg.get(0).and_then(|x| x.as_str()) {
                    combined.push_str(s);
                }
            }
        }
        let parts: Vec<&str> = combined.lines().collect();
        if parts.len() == chunk.len() {
            for (cue, zh) in chunk.iter_mut().zip(parts.into_iter()) {
                let z = zh.trim();
                if !z.is_empty() {
                    cue.zh_text = Some(z.to_string());
                    any_ok = true;
                }
            }
        } else if !combined.trim().is_empty() && chunk.len() == 1 {
            chunk[0].zh_text = Some(combined.trim().to_string());
            any_ok = true;
        }
    }
    any_ok
}

pub fn render_vtt(cues: &[VttCue], mode: &str, translated: bool) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for cue in cues {
        out.push_str(&format!(
            "{} --> {}\n",
            format_vtt_ts_ms(cue.start_ms),
            format_vtt_ts_ms(cue.end_ms)
        ));
        match (mode, translated, cue.zh_text.as_deref()) {
            ("zh", true, Some(zh)) => {
                out.push_str(zh);
                out.push('\n');
            }
            ("bilingual", true, Some(zh)) if zh != cue.text => {
                out.push_str(zh);
                out.push('\n');
                out.push_str(&cue.text);
                out.push('\n');
            }
            _ => {
                out.push_str(&cue.text);
                out.push('\n');
            }
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shifts_and_renders_bilingual_vtt() {
        let raw = "WEBVTT\n\n00:00:01.200 --> 00:00:03.500\nHello world\n\n00:00:04.000 --> 00:00:06.250\nHow are you?\n";
        let mut cues = parse_and_shift_vtt_cues(raw, 120.0);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].start_ms, 121_200);
        assert_eq!(cues[0].end_ms, 123_500);
        cues[0].zh_text = Some("你好世界".into());
        cues[1].zh_text = Some("你好吗？".into());

        let vtt = render_vtt(&cues, "bilingual", true);
        assert!(vtt.starts_with("WEBVTT\n\n"));
        assert!(vtt.contains("00:02:01.200 --> 00:02:03.500\n你好世界\nHello world\n"));
        assert!(vtt.contains("00:02:04.000 --> 00:02:06.250\n你好吗？\nHow are you?\n"));

        let zh_only = render_vtt(&cues, "zh", true);
        assert!(zh_only.contains("你好世界\n\n"));
        assert!(!zh_only.contains("Hello world"));
    }
}
