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
use std::sync::{Arc, RwLock, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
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
    /// Explicit per-job authorization to send recognized text (never the audio)
    /// to the online translation provider. Never inferred from language/mode.
    #[serde(default)]
    pub allow_online_translation: bool,
    /// `"auto"` | `"en"` | `"ja"` | `"ko"` | `"zh"`
    #[serde(default = "default_lang")]
    pub language: String,
}

fn default_window_sec() -> f64 {
    600.0
}

fn default_mode() -> String {
    "original".to_string()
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
    pub actual_mode: String,
    pub translation_state: String,
    pub language: String,
    pub cue_count: usize,
    pub translated: bool,
    pub vtt: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Default)]
pub struct WhisperSubManager {
    jobs: Arc<RwLock<HashMap<String, WhisperSubJobState>>>,
    busy: Arc<AtomicBool>,
    cancellations: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
}

struct JobGuard {
    busy: Arc<AtomicBool>,
    cancellations: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    job_id: String,
}
impl Drop for JobGuard {
    fn drop(&mut self) {
        if let Ok(mut jobs) = self.cancellations.lock() { jobs.remove(&self.job_id); }
        self.busy.store(false, Ordering::Release);
    }
}

fn translate_requested(mode: &str, language: &str, allowed: bool) -> bool {
    mode != "original" && language != "zh" && allowed
}

fn translation_summary(mode: &str, language: &str, allowed: bool, translated: usize, count: usize)
    -> (&'static str, &'static str) {
    if mode == "original" { return ("original", "not_requested"); }
    if language == "zh" { return ("original", "not_needed"); }
    if !allowed { return ("original", "not_authorized"); }
    if translated == 0 || count == 0 { return ("original", "unavailable"); }
    if translated < count { return ("partial", "partial"); }
    (if mode == "zh" { "zh" } else { "bilingual" }, "completed")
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
                // Do not evict live jobs. Evict an already completed/failed job instead.
                if let Some(oldest) = map.iter().find(|(key, val)| *key != &st.job_id &&
                    matches!(val.status.as_str(), "completed" | "failed" | "cancelled"))
                    .map(|(key, _)| key.clone()) {
                    map.remove(&oldest);
                }
            }
            map.insert(st.job_id.clone(), st);
        }
    }

    fn update_progress(&self, job_id: &str, progress: u8) {
        if let Ok(mut map) = self.jobs.write() {
            if let Some(job) = map.get_mut(job_id) {
                if matches!(job.status.as_str(), "extracting" | "transcribing") && progress > job.progress {
                    job.progress = progress;
                }
            }
        }
    }

    pub fn cancel_job(&self, job_id: &str) -> bool {
        let flag=self.cancellations.lock().ok().and_then(|map|map.get(job_id).cloned());
        let Some(flag)=flag else{return false;};
        flag.store(true,Ordering::Release);
        if let Ok(mut jobs)=self.jobs.write(){if let Some(job)=jobs.get_mut(job_id){
            if job.status=="verifying"{job.status="cancelled".into();job.progress=0;job.message="字幕安全核验已请求取消".into();job.translation_state="cancelled".into();}
        }}
        true
    }

    /// Reserve the one local worker and expose a job receipt before expensive
    /// tool/model hashes. The admission callback has no subprocess authority
    /// until it returns current verified paths and a current media grant.
    pub fn start_verified_job<F,Fut>(
        &self,
        _http: Client,
        req: WhisperSubStartReq,
        verify: F,
    ) -> WhisperSubJobState where
        F:FnOnce(Arc<AtomicBool>)->Fut+Send+'static,
        Fut:std::future::Future<Output=Result<(PathBuf,PathBuf,PathBuf),String>>+Send+'static
    {
        let job_id = format!("wh_{}", uuid::Uuid::new_v4().simple());
        let mode = match req.mode.trim().to_ascii_lowercase().as_str() {
            "zh" => "zh".to_string(),
            "bilingual" => "bilingual".to_string(),
            _ => "original".to_string(),
        };
        let lang = {
            let l = req.language.trim().to_ascii_lowercase();
            if l.is_empty() || l == "auto" {
                "auto".to_string()
            } else {
                l
            }
        };
        let reported_lang = if lang == "auto" { "und".to_string() } else { lang.clone() };
        let allow = req.allow_online_translation;
        let start_sec = if req.start_sec.is_finite() { req.start_sec.max(0.0) } else { 0.0 };
        let duration_sec = if req.duration_sec <= 0.0 {
            1800.0
        } else {
            req.duration_sec.clamp(60.0, 3600.0)
        };

        let mut init = WhisperSubJobState {
            job_id: job_id.clone(),
            status: "verifying".into(),
            progress: 0,
            message: "正在安全核验本地字幕组件…".into(),
            mode: mode.clone(),
            actual_mode: "original".into(),
            translation_state: "not_started".into(),
            language: reported_lang.clone(),
            cue_count: 0,
            translated: false,
            vtt: None,
            error: None,
        };
        if self.busy.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
            init.status = "failed".into();
            init.progress = 0;
            init.message = "已有本地字幕作业，无需重复启动".into();
            init.error = Some("本地字幕作业繁忙，请等待或取消".into());
            self.update_job(init.clone());
            return init;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        if let Ok(mut map) = self.cancellations.lock() {
            map.insert(job_id.clone(), cancelled.clone());
        }
        let guard = JobGuard { busy: self.busy.clone(), cancellations: self.cancellations.clone(), job_id: job_id.clone() };
        self.update_job(init.clone());

        let mgr = self.clone();
        let stream_url = req.stream_url.clone();
        let mut verifying_state=init.clone();
        tokio::spawn(async move {
            let _guard = guard;
            let mut verification=Box::pin(verify(cancelled.clone()));
            let checked=tokio::select!{
                result=&mut verification=>Some(result),
                _=tokio::time::sleep(Duration::from_secs(120))=>None,
            };
            if checked.is_none(){
                cancelled.store(true,Ordering::Release);
                let already_cancelled=mgr.get_job(&job_id).is_some_and(|j|j.status=="cancelled");
                verifying_state.status=if already_cancelled{"cancelled".into()}else{"failed".into()};
                verifying_state.message=if already_cancelled{"字幕作业已取消".into()}else{"字幕安全核验超时；未启动工具".into()};
                verifying_state.error=if already_cancelled{None}else{Some("字幕安全核验超过120秒".into())};
                mgr.update_job(verifying_state);
                // A blocking file hash cannot necessarily be interrupted mid-read.
                // Retain the single-worker guard until it exits, never launch a child.
                let _=verification.await;
                return;
            }
            let (ffmpeg_exe,whisper_cli,whisper_model)=match checked.unwrap(){
                Ok(paths) if !cancelled.load(Ordering::Acquire)=>paths,
                result=>{
                    let was_cancelled=cancelled.load(Ordering::Acquire);
                    verifying_state.status=if was_cancelled{"cancelled".into()}else{"failed".into()};
                    verifying_state.message=if was_cancelled{"字幕作业已取消".into()}else{"字幕安全核验失败".into()};
                    verifying_state.translation_state=if was_cancelled{"cancelled".into()}else{"not_started".into()};
                    verifying_state.error=if was_cancelled{None}else{Some(result.err().unwrap_or_else(||"字幕安全核验未确认".into()))};
                    mgr.update_job(verifying_state);
                    return;
                }
            };
            if cancelled.load(Ordering::Acquire){
                verifying_state.status="cancelled".into();verifying_state.message="字幕作业已取消".into();verifying_state.translation_state="cancelled".into();mgr.update_job(verifying_state);return;
            }
            verifying_state.status="extracting".into();verifying_state.progress=8;
            verifying_state.message="正在用 FFmpeg 提取 16kHz 音轨…".into();mgr.update_job(verifying_state);
            let work_dir = std::env::temp_dir().join(format!("biro-whisper-{}", job_id));
            let _ = std::fs::create_dir_all(&work_dir);
            let wav_path = work_dir.join("audio_16k.wav");
            let out_prefix = work_dir.join("transcript");
            let raw_vtt_path = work_dir.join("transcript.vtt");

            // Step 1: Extract mono 16kHz PCM WAV via local FFmpeg (with live progress 8% -> 34%)
            let ff_res = tokio::task::spawn_blocking({
                let ffmpeg_exe = ffmpeg_exe.clone();
                let stream_url = stream_url.clone();
                let wav_path = wav_path.clone();
                let flag = cancelled.clone();
                let mgr_p = mgr.clone();
                let jid_p = job_id.clone();
                move || extract_audio_wav(&ffmpeg_exe, &stream_url, start_sec, duration_sec, &wav_path, &flag, move |pct| mgr_p.update_progress(&jid_p, pct))
            })
            .await;

            match ff_res {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    let _ = std::fs::remove_dir_all(&work_dir);
                    mgr.update_job(WhisperSubJobState {
                        job_id,
                        status: if cancelled.load(Ordering::Acquire) { "cancelled".into() } else { "failed".into() },
                        progress: 0,
                        message: "音轨提取失败".into(),
                        mode,
                        actual_mode: "original".into(),
                        translation_state: "not_started".into(),
                        language: reported_lang.clone(),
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
                        status: if cancelled.load(Ordering::Acquire) { "cancelled".into() } else { "failed".into() },
                        progress: 0,
                        message: "音轨提取线程异常".into(),
                        mode,
                        actual_mode: "original".into(),
                        translation_state: "not_started".into(),
                        language: reported_lang.clone(),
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
                actual_mode: "original".into(),
                translation_state: "not_started".into(),
                language: reported_lang.clone(),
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
                let flag = cancelled.clone();
                let mgr_p = mgr.clone();
                let jid_p = job_id.clone();
                move || run_whisper_cli(&whisper_cli, &whisper_model, &wav_path, &out_prefix, &raw_vtt_path, &lang, &flag, move |pct| mgr_p.update_progress(&jid_p, pct))
            })
            .await;

            let raw_vtt = match wh_res {
                Ok(Ok(text)) => text,
                Ok(Err(e)) => {
                    let _ = std::fs::remove_dir_all(&work_dir);
                    mgr.update_job(WhisperSubJobState {
                        job_id,
                        status: if cancelled.load(Ordering::Acquire) { "cancelled".into() } else { "failed".into() },
                        progress: 0,
                        message: "Whisper 本地识别失败".into(),
                        mode,
                        actual_mode: "original".into(),
                        translation_state: "not_started".into(),
                        language: reported_lang.clone(),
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
                        status: if cancelled.load(Ordering::Acquire) { "cancelled".into() } else { "failed".into() },
                        progress: 0,
                        message: "Whisper 识别线程异常".into(),
                        mode,
                        actual_mode: "original".into(),
                        translation_state: "not_started".into(),
                        language: reported_lang.clone(),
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
                    actual_mode: "original".into(),
                    translation_state: "not_started".into(),
                    language: reported_lang.clone(),
                    cue_count: 0,
                    translated: false,
                    vtt: None,
                    error: Some("未识别到语音对白，请确认片段包含清晰人声".into()),
                });
                return;
            }

            // Only a per-job explicit authorization can send recognized text online.
            if translate_requested(&mode, &lang, allow) && !cancelled.load(Ordering::Acquire) {
                mgr.update_job(WhisperSubJobState {
                    job_id: job_id.clone(),
                    status: "translating".into(), progress: 78,
                    message: format!("经确认正在在线翻译 {} 条识别文字…", cues.len()),
                    mode: mode.clone(), actual_mode: "original".into(),
                    translation_state: "translating".into(), language: reported_lang.clone(),
                    cue_count: cues.len(), translated: false, vtt: None, error: None,
                });
                let _ = translate_cues_to_zh(&mut cues, &cancelled).await;
            }
            if cancelled.load(Ordering::Acquire) {
                mgr.update_job(WhisperSubJobState {
                    job_id, status: "cancelled".into(), progress: 0,
                    message: "字幕作业已取消".into(), mode, actual_mode: "original".into(),
                    translation_state: "cancelled".into(), language: reported_lang,
                    cue_count: 0, translated: false, vtt: None, error: None,
                });
                return;
            }
            let translated_count = cues.iter().filter(|cue| cue.zh_text.is_some()).count();
            let (actual_mode, translation_state) =
                translation_summary(&mode, &lang, allow, translated_count, cues.len());
            let final_vtt = render_vtt(&cues, &mode, translated_count > 0);
            let language = match actual_mode {
                "zh" => "zh".into(),
                "bilingual" | "partial" => "mul".into(),
                _ => reported_lang,
            };
            let done_msg = match translation_state {
                "completed" => format!("AI {}字幕已就绪（{} 条）", if actual_mode == "zh" {"中文"} else {"双语"}, cues.len()),
                "partial" => format!("部分字幕已翻译（{translated_count}/{} 条），其他保留原语", cues.len()),
                "not_authorized" => "未授权在线翻译，已保留本地原语字幕".into(),
                "unavailable" => "在线翻译未完成，已保留本地原语字幕".into(),
                _ => format!("AI 原语字幕已就绪（{} 条）", cues.len()),
            };
            mgr.update_job(WhisperSubJobState {
                job_id, status: "completed".into(), progress: 100,
                message: done_msg, mode, actual_mode: actual_mode.into(),
                translation_state: translation_state.into(), language,
                cue_count: cues.len(), translated: translated_count > 0,
                vtt: Some(final_vtt), error: None,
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

fn extract_audio_wav<F>(
    ffmpeg_exe: &Path,
    stream_url: &str,
    start_sec: f64,
    duration_sec: f64,
    wav_path: &Path,
    cancelled: &AtomicBool,
    on_progress: F,
) -> Result<(), String>
where
    F: Fn(u8) + Send + 'static,
{
    let mut cmd = crate::pack_runtime_trust::verified_tool_command(ffmpeg_exe).map_err(|e|format!("FFmpeg音轨提取：{e}"))?;
    cmd.arg("-y").arg("-nostdin");
    if stream_url.starts_with("http://") || stream_url.starts_with("https://") {
        cmd.arg("-rw_timeout")
            .arg("15000000")
            .arg("-reconnect")
            .arg("1")
            .arg("-reconnect_streamed")
            .arg("1")
            .arg("-reconnect_delay_max")
            .arg("2")
            .arg("-probesize")
            .arg("500000")
            .arg("-analyzeduration")
            .arg("1000000");
    }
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
        .arg("-nostats")
        .arg("-progress")
        .arg("pipe:1")
        .arg(wav_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let dur_us = (duration_sec.max(1.0) * 1_000_000.0).max(1.0);
    run_bounded_with_pipe(
        &mut cmd,
        cancelled,
        Duration::from_secs(240),
        "FFmpeg音轨提取",
        true,
        move |line| {
            let trimmed = line.trim();
            if let Some(raw) = trimmed.strip_prefix("out_time_us=").or_else(|| trimmed.strip_prefix("out_time_ms=")) {
                if let Ok(us) = raw.trim().parse::<f64>() {
                    if us >= 0.0 {
                        let ratio = (us / dur_us).clamp(0.0, 1.0);
                        let pct = 8u8.saturating_add((ratio * 26.0).round() as u8).min(34);
                        on_progress(pct);
                    }
                }
            }
        },
    )?;
    if !wav_path.is_file() {
        return Err("FFmpeg 未生成有效音轨".into());
    }
    Ok(())
}

fn run_whisper_cli<F>(
    whisper_cli: &Path,
    whisper_model: &Path,
    wav_path: &Path,
    out_prefix: &Path,
    raw_vtt_path: &Path,
    lang: &str,
    cancelled: &AtomicBool,
    on_progress: F,
) -> Result<String, String>
where
    F: Fn(u8) + Send + 'static,
{
    let threads = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 8))
        .unwrap_or(4);
    let mut cmd = crate::pack_runtime_trust::verified_tool_command(whisper_cli).map_err(|e|format!("Whisper语音识别：{e}"))?;
    // verified_tool_command confines the executable CWD/PATH to the sealed
    // sibling DLL closure and OS system directories. Never reintroduce PATH.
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
        .arg("-pp")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    run_bounded_with_pipe(
        &mut cmd,
        cancelled,
        Duration::from_secs(1800),
        "Whisper语音识别",
        false,
        move |line| {
            // Parse only the numeric percentage from whisper-cli `-pp` lines; never expose raw text.
            if let Some(idx) = line.find("progress =") {
                let tail = &line[idx + "progress =".len()..];
                let digits: String = tail.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(p) = digits.parse::<u32>() {
                    let ratio = (p.min(100) as f64) / 100.0;
                    let pct = 35u8.saturating_add((ratio * 41.0).round() as u8).min(76);
                    on_progress(pct);
                }
            }
        },
    )?;
    if !raw_vtt_path.is_file() {
        return Err("Whisper 未生成有效字幕文件".into());
    }
    std::fs::read_to_string(raw_vtt_path).map_err(|e| format!("读取 Whisper VTT 输出失败: {e}"))
}

fn run_bounded_with_pipe<F>(
    cmd: &mut std::process::Command,
    cancelled: &AtomicBool,
    timeout: Duration,
    stage: &'static str,
    read_stdout: bool,
    on_line: F,
) -> Result<(), String>
where
    F: Fn(&str) + Send + 'static,
{
    if cancelled.load(Ordering::Acquire) { return Err("字幕作业已取消".into()); }
    // Do not propagate potentially sensitive URL/credential/text from subprocess logs.
    let mut child = cmd.spawn().map_err(|error| {
        if let Some(code)=error.raw_os_error(){
            format!("{stage}子进程无法启动（系统错误 {code}）")
        }else{format!("{stage}子进程无法启动（{:?}）",error.kind())}
    })?;
    let reader_handle = if read_stdout {
        child.stdout.take().map(|out| {
            std::thread::spawn(move || {
                use std::io::{BufRead, BufReader};
                let mut r = BufReader::new(out);
                let mut buf = String::new();
                while let Ok(n) = r.read_line(&mut buf) {
                    if n == 0 { break; }
                    on_line(&buf);
                    buf.clear();
                }
            })
        })
    } else {
        child.stderr.take().map(|err| {
            std::thread::spawn(move || {
                use std::io::{BufRead, BufReader};
                let mut r = BufReader::new(err);
                let mut buf = String::new();
                while let Ok(n) = r.read_line(&mut buf) {
                    if n == 0 { break; }
                    on_line(&buf);
                    buf.clear();
                }
            })
        })
    };
    let started = Instant::now();
    let res = loop {
        if cancelled.load(Ordering::Acquire) || started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            break Err(if cancelled.load(Ordering::Acquire) { "字幕作业已取消" } else { "本地字幕子进程超时" }.into());
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break Ok(()),
            Ok(Some(status)) => break Err(format!("{stage}子进程退出失败（退出码 {}）",status.code().map(|v|v.to_string()).unwrap_or_else(||"未知".into()))),
            Ok(None) => std::thread::sleep(Duration::from_millis(80)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err("无法监测本地字幕子进程".into());
            }
        }
    };
    if let Some(h) = reader_handle {
        let _ = h.join();
    }
    res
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

// The provider may merge/drop newlines in a multi-cue query. Never assign an
// ambiguous response to timestamped cues by index; retry individually only
// when a real response arrived, within one bounded/cancellable job budget.
#[derive(Clone, Debug)]
struct TranslationReply {
    translated: String,
    original: Option<String>,
}

const TRANSLATION_QUERY_BYTES: usize = 4096;
const TRANSLATION_RESPONSE_BYTES: usize = 128 * 1024;
const TRANSLATION_MAX_REQUESTS: usize = 64;
const TRANSLATION_JOB_TIMEOUT: Duration = Duration::from_secs(60);
const TRANSLATION_REQUEST_TIMEOUT: Duration = Duration::from_secs(6);

fn flatten_cue(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_translation_response(value: &serde_json::Value) -> Option<TranslationReply> {
    let segments = value.get(0)?.as_array()?;
    let mut translated = String::new();
    let mut original = String::new();
    let mut all_original = true;
    for segment in segments {
        let part = segment.get(0)?.as_str()?;
        translated.push_str(part);
        if let Some(part) = segment.get(1).and_then(|v| v.as_str()) {
            original.push_str(part);
        } else {
            all_original = false;
        }
    }
    if translated.trim().is_empty() {
        return None;
    }
    Some(TranslationReply { translated, original: all_original.then_some(original) })
}

fn align_translation(reply: &TranslationReply, originals: &[String]) -> Option<Vec<String>> {
    if originals.is_empty() {
        return None;
    }
    // Single-cue inference has an unambiguous target. If the provider includes
    // an original-text echo, ensure it corresponds to the actual request.
    if originals.len() == 1 {
        if reply.original.as_deref().is_some_and(|text| flatten_cue(text) != originals[0]) {
            return None;
        }
        return Some(vec![flatten_cue(&reply.translated)]);
    }
    // Require an exact ordered original-text echo to trust multi-cue mapping.
    // A matching translated line count alone cannot prove which cue was split
    // or dropped. No echo/merged echo means fall back to separate queries.
    let echoed: Vec<String> = reply.original.as_deref()?.lines().map(flatten_cue).collect();
    let translated: Vec<String> = reply.translated.lines().map(flatten_cue).collect();
    if echoed.as_slice() != originals || translated.len() != originals.len()
        || translated.iter().any(|line| line.is_empty()) {
        return None;
    }
    Some(translated)
}

fn apply_translation(cue: &mut VttCue, source: &str, translated: &str) -> bool {
    let text = flatten_cue(translated);
    // Unchanged text is not evidence of a Chinese translation. Preserve the
    // original instead of labelling an echo as an actual translated cue.
    if text.is_empty() || text == source || text.contains("-->")
        || text.chars().any(|c| c.is_control()) {
        return false;
    }
    // Keep third-party text single-line and plain WebVTT display text.
    cue.zh_text = Some(text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"));
    true
}

async fn bounded_translation_call<Fut>(
    future: Fut,
    cancelled: &AtomicBool,
    deadline: tokio::time::Instant,
) -> Option<TranslationReply>
where
    Fut: std::future::Future<Output = Option<TranslationReply>>,
{
    if cancelled.load(Ordering::Acquire) || tokio::time::Instant::now() >= deadline {
        return None;
    }
    let end = deadline.min(tokio::time::Instant::now() + TRANSLATION_REQUEST_TIMEOUT);
    tokio::pin!(future);
    loop {
        if cancelled.load(Ordering::Acquire) {
            return None;
        }
        tokio::select! {
            answer = &mut future => {
                return if cancelled.load(Ordering::Acquire) { None } else { answer };
            }
            _ = tokio::time::sleep_until(end) => return None,
            _ = tokio::time::sleep(Duration::from_millis(100)) => {}
        }
    }
}

async fn translate_cues_with<F, Fut>(
    cues: &mut [VttCue],
    cancelled: &AtomicBool,
    timeout: Duration,
    max_requests: usize,
    mut request: F,
) -> bool
where
    F: FnMut(String) -> Fut,
    Fut: std::future::Future<Output = Option<TranslationReply>>,
{
    let deadline = tokio::time::Instant::now() + timeout;
    let mut any_ok = false;
    let mut attempts = 0;
    let mut failures = 0;
    'chunks: for chunk in cues.chunks_mut(16) {
        if cancelled.load(Ordering::Acquire) || attempts >= max_requests
            || tokio::time::Instant::now() >= deadline {
            break;
        }
        let originals: Vec<String> = chunk.iter().map(|cue| flatten_cue(&cue.text)).collect();
        let joined = originals.join("\n");
        if joined.len() <= TRANSLATION_QUERY_BYTES && originals.iter().all(|s| !s.is_empty()) {
            attempts += 1;
            let Some(reply) = bounded_translation_call(request(joined), cancelled, deadline).await else {
                failures += 1;
                // A network/service failure does not justify sixteen requests
                // to the same unavailable provider.
                if failures >= 2 { break; }
                continue;
            };
            failures = 0;
            if let Some(parts) = align_translation(&reply, &originals) {
                for ((cue, source), translated) in chunk.iter_mut().zip(&originals).zip(parts) {
                    any_ok |= apply_translation(cue, source, &translated);
                }
                continue;
            }
            // Only a malformed/merged multi-cue response needs retries. A
            // malformed single-cue result cannot be repaired by retransmitting
            // identical text repeatedly.
            if chunk.len() == 1 { continue; }
        }
        for (cue, source) in chunk.iter_mut().zip(&originals) {
            if cancelled.load(Ordering::Acquire) || attempts >= max_requests
                || tokio::time::Instant::now() >= deadline {
                break 'chunks;
            }
            if source.is_empty() || source.len() > TRANSLATION_QUERY_BYTES { continue; }
            attempts += 1;
            let Some(reply) = bounded_translation_call(request(source.clone()), cancelled, deadline).await else {
                failures += 1;
                if failures >= 2 { break 'chunks; }
                continue;
            };
            failures = 0;
            if let Some(parts) = align_translation(&reply, std::slice::from_ref(source)) {
                any_ok |= apply_translation(cue, source, &parts[0]);
            }
        }
    }
    any_ok
}

async fn request_translation(http: &Client, query: String) -> Option<TranslationReply> {
    let mut resp = http
        .get("https://translate.googleapis.com/translate_a/single")
        .query(&[("client","gtx"),("sl","auto"),("tl","zh-CN"),("dt","t"),("q",query.as_str())])
        .timeout(TRANSLATION_REQUEST_TIMEOUT)
        .send().await.ok()?;
    if !resp.status().is_success() { return None; }
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await.ok()? {
        if bytes.len().saturating_add(chunk.len()) > TRANSLATION_RESPONSE_BYTES { return None; }
        bytes.extend_from_slice(&chunk);
    }
    let value = serde_json::from_slice(&bytes).ok()?;
    parse_translation_response(&value)
}

async fn translate_cues_to_zh(cues: &mut [VttCue], cancelled: &AtomicBool) -> bool {
    // Per-job consent remains mandatory at the call site. Restrict this client
    // to the same fixed HTTPS provider; do not follow redirects carrying the
    // user's recognized text to another service. Keep the existing UA/proxy
    // defaults. Failure leaves local original cues intact.
    let Ok(http) = Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36")
        .connect_timeout(Duration::from_millis(2500))
        .timeout(TRANSLATION_REQUEST_TIMEOUT)
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .build() else { return false; };
    translate_cues_with(cues, cancelled, TRANSLATION_JOB_TIMEOUT, TRANSLATION_MAX_REQUESTS,
        move |query| { let client=http.clone(); async move { request_translation(&client, query).await } }).await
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

    fn test_cue(text:&str)->VttCue{
        VttCue{start_ms:1000,end_ms:2000,text:text.into(),zh_text:None}
    }
    fn test_reply(original:&str,translated:&str)->Option<TranslationReply>{
        Some(TranslationReply{translated:translated.into(),original:Some(original.into())})
    }

    #[tokio::test]
    async fn translation_merged_or_dropped_lines_retry_cues_without_wrong_alignment(){
        let mut cues=vec![test_cue("First"),test_cue("Second"),test_cue("Third")];
        let cancelled=AtomicBool::new(false);let mut queries=Vec::new();
        let ok=translate_cues_with(&mut cues,&cancelled,Duration::from_secs(2),8,|q|{
            queries.push(q.clone());
            std::future::ready(match q.as_str(){
                "First\nSecond\nThird"=>test_reply("First\nSecond\nThird","第一 第二"),
                "First"=>test_reply("First","第一"),
                "Second"=>None, // individual provider unavailable: leave original
                "Third"=>test_reply("Third","第三"),
                _=>None,
            })
        }).await;
        assert!(ok);assert_eq!(queries,["First\nSecond\nThird","First","Second","Third"]);
        assert_eq!(cues[0].zh_text.as_deref(),Some("第一"));
        assert_eq!(cues[1].zh_text,None);
        assert_eq!(cues[2].zh_text.as_deref(),Some("第三"));
        assert_eq!(translation_summary("bilingual","auto",true,2,cues.len()),("partial","partial"));
    }

    #[tokio::test]
    async fn translation_exact_echo_fast_path_and_unchanged_not_mislabelled(){
        let mut cues=vec![test_cue("Hello"),test_cue("OK")];
        let cancelled=AtomicBool::new(false);let mut calls=0;
        let ok=translate_cues_with(&mut cues,&cancelled,Duration::from_secs(2),8,|q|{
            calls+=1;assert_eq!(q,"Hello\nOK");
            std::future::ready(test_reply("Hello\nOK","你好\nOK"))
        }).await;
        assert!(ok);assert_eq!(calls,1);assert_eq!(cues[0].zh_text.as_deref(),Some("你好"));assert!(cues[1].zh_text.is_none());
        let bad=TranslationReply{translated:"第一\n第二".into(),original:Some("Second\nFirst".into())};
        assert!(align_translation(&bad,&["First".into(),"Second".into()]).is_none());
    }

    #[tokio::test]
    async fn translation_unavailable_budget_and_cancel_preserve_original_cues(){
        let mut cues:Vec<_>=(0..48).map(|_|test_cue("Owned text")).collect();
        let cancelled=AtomicBool::new(false);let mut calls=0;
        assert!(!translate_cues_with(&mut cues,&cancelled,Duration::from_secs(2),64,|_|{
            calls+=1;std::future::ready(None)
        }).await);
        assert_eq!(calls,2);assert!(cues.iter().all(|c|c.zh_text.is_none()));
        let mut calls=0;
        assert!(!translate_cues_with(&mut cues,&cancelled,Duration::from_secs(2),1,|_|{
            calls+=1;std::future::ready(Some(TranslationReply{translated:"merged".into(),original:None}))
        }).await);
        assert_eq!(calls,1);
        let start=Instant::now();
        let (answer,_)=tokio::join!(
            translate_cues_with(&mut cues,&cancelled,Duration::from_secs(5),64,|_|std::future::pending()),
            async {tokio::time::sleep(Duration::from_millis(120)).await;cancelled.store(true,Ordering::Release);}
        );
        assert!(!answer);assert!(start.elapsed()<Duration::from_secs(2));
        assert!(cues.iter().all(|c|c.zh_text.is_none()));
    }

    #[test]
    fn translation_response_parser_and_vtt_text_fail_closed(){
        let value=serde_json::json!([[["你好\n","Hello\n"],["世界","World"]],null,"en"]);
        let reply=parse_translation_response(&value).unwrap();
        assert_eq!(align_translation(&reply,&["Hello".into(),"World".into()]).unwrap(),["你好","世界"]);
        assert!(parse_translation_response(&serde_json::json!([[[]]])).is_none());
        let mut cue=test_cue("Owned");
        assert!(!apply_translation(&mut cue,"Owned","00:01 --> 00:02"));
        assert!(!apply_translation(&mut cue,"Owned","Owned"));
        assert!(apply_translation(&mut cue,"Owned","<tag> & 中文"));
        assert_eq!(cue.zh_text.as_deref(),Some("&lt;tag&gt; &amp; 中文"));
    }

    #[tokio::test]
    async fn admission_receipt_is_immediate_and_cancel_keeps_single_flight_until_verifier_stops(){
        let manager=WhisperSubManager::new();
        let req:WhisperSubStartReq=serde_json::from_str(r#"{"stream_url":"http://127.0.0.1:1/api/media/fixture"}"#).unwrap();
        let (began_tx,began_rx)=tokio::sync::oneshot::channel::<()>();
        let (release_tx,release_rx)=tokio::sync::oneshot::channel::<()>();
        let first=manager.start_verified_job(Client::new(),req.clone(),move |flag|async move{
            let _=began_tx.send(());let _=release_rx.await;
            assert!(flag.load(Ordering::Acquire));
            Err("fixture verifier cancelled".to_string())
        });
        assert_eq!(first.status,"verifying");assert!(!first.job_id.is_empty());
        began_rx.await.unwrap();
        let second=manager.start_verified_job(Client::new(),req.clone(),|_|async move{
            panic!("duplicate verification must not start");
            #[allow(unreachable_code)] Err("unexpected".into())
        });
        assert_eq!(second.status,"failed");assert!(manager.cancel_job(&first.job_id));
        assert_eq!(manager.get_job(&first.job_id).unwrap().status,"cancelled");
        assert!(manager.busy.load(Ordering::Acquire));
        let _=release_tx.send(());
        tokio::time::timeout(Duration::from_secs(2),async{while manager.busy.load(Ordering::Acquire){tokio::time::sleep(Duration::from_millis(10)).await;}}).await.unwrap();
        assert_eq!(manager.get_job(&first.job_id).unwrap().status,"cancelled");
        let third=manager.start_verified_job(Client::new(),req,|_|async move{Err("fixture failure".into())});
        assert_eq!(third.status,"verifying");
        tokio::time::timeout(Duration::from_secs(2),async{while manager.busy.load(Ordering::Acquire){tokio::time::sleep(Duration::from_millis(10)).await;}}).await.unwrap();
        assert_eq!(manager.get_job(&third.job_id).unwrap().status,"failed");
    }

    #[test]
    fn whisper_defaults_local_and_online_requires_explicit_authorization() {
        let req: WhisperSubStartReq = serde_json::from_str(r#"{"stream_url":"http://127.0.0.1/test"}"#).unwrap();
        assert_eq!(req.mode, "original");
        assert!(!req.allow_online_translation);
        assert!(!translate_requested("zh", "en", false));
        assert!(!translate_requested("original", "en", true));
        assert!(translate_requested("zh", "en", true));
        assert!(!translate_requested("zh", "zh", true));
        assert_eq!(translation_summary("zh", "en", false, 0, 4), ("original", "not_authorized"));
        assert_eq!(translation_summary("bilingual", "en", true, 2, 4), ("partial", "partial"));
        assert_eq!(translation_summary("zh", "en", true, 4, 4), ("zh", "completed"));
    }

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
