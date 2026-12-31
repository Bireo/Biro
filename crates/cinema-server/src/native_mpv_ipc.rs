//! Bounded, single-owner mpv JSON IPC transport.
//! Only this worker reads the named pipe. Commands and property responses are correlated
//! by request ID; unrelated property events update the observation cache.
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, mpsc as std_mpsc};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{broadcast, mpsc};

const MAX_COMMANDS: usize = 64;
const MAX_LINE: usize = 1_048_576;
const IPC_TIMEOUT: Duration = Duration::from_millis(1500);
const RECONFIG_TIMEOUT: Duration = Duration::from_secs(8);
const OBSERVED: &[&str] = &[
    "time-pos", "pause", "speed", "volume", "mute", "eof-reached",
    "core-idle", "paused-for-cache", "cache-buffering-state", "vo-configured", "fullscreen",
    "video-params/w", "video-params/h", "video-params/primaries", "video-params/gamma",
    "video-params/pixelformat", "video-params/colormatrix",
    "video-out-params/w", "video-out-params/h", "video-out-params/dw", "video-out-params/dh",
    "video-out-params/primaries", "video-out-params/gamma", "video-out-params/colormatrix",
    "video-out-params/pixelformat", "video-out-params/sig-peak",
    "estimated-vf-fps", "container-fps", "frame-drop-count", "decoder-frame-drop-count",
    "hwdec-current", "current-vo", "vf", "glsl-shaders", "aid", "sid", "track-list",
    "duration", "osd-dimensions",
];

static EPOCH: AtomicU64 = AtomicU64::new(0);
static LIVE_EVENT_SEQ: AtomicU64 = AtomicU64::new(1);
static LIVE_EVENTS: OnceLock<broadcast::Sender<u64>> = OnceLock::new();

fn live_event_sender() -> &'static broadcast::Sender<u64> {
    LIVE_EVENTS.get_or_init(|| {
        let (tx, _) = broadcast::channel(64);
        tx
    })
}

pub(crate) fn subscribe_live_events() -> broadcast::Receiver<u64> {
    live_event_sender().subscribe()
}

fn notify_live_event() {
    let seq = LIVE_EVENT_SEQ.fetch_add(1, Ordering::Relaxed);
    let _ = live_event_sender().send(seq);
}

pub(super) fn invalidate() {
    EPOCH.fetch_add(1, Ordering::SeqCst);
    notify_live_event();
}

fn response_result(value: Value) -> Result<Value, String> {
    match value.get("error").and_then(Value::as_str) {
        Some("success") => Ok(value),
        Some(error) => Err(format!("mpv 拒绝命令: {error}")),
        None => Err("mpv IPC 响应缺少状态".into()),
    }
}

#[derive(Default)]
struct Observations {
    values: HashMap<String, Value>,
    registered: HashSet<String>,
}

impl Observations {
    fn event(&mut self, value: &Value) {
        if value.get("event").and_then(Value::as_str) == Some("property-change") {
            if let Some(name) = value.get("name").and_then(Value::as_str) {
                self.values.insert(name.to_string(), value.get("data").cloned().unwrap_or(Value::Null));
                notify_live_event();
            }
        } else if matches!(value.get("event").and_then(Value::as_str), Some("start-file" | "end-file" | "shutdown")) {
            self.values.clear();
            notify_live_event();
        }
    }

    fn invalidate_for_commands(&mut self, commands: &[Value]) {
        for cmd in commands {
            let Some(arr) = cmd.as_array() else {
                self.values.clear();
                return;
            };
            let op = arr.first().and_then(Value::as_str).unwrap_or("");
            match op {
                "set_property" | "cycle" | "add" | "multiply" => {
                    if let Some(prop) = arr.get(1).and_then(Value::as_str) {
                        self.values.remove(prop);
                        if matches!(prop, "vf" | "glsl-shaders" | "hwdec" | "video-aspect-override" | "panscan" | "keepaspect") {
                            for derived in ["vf", "glsl-shaders", "hwdec-current", "video-out-params/w", "video-out-params/h", "video-out-params/dw", "video-out-params/dh"] {
                                self.values.remove(derived);
                            }
                        }
                    } else {
                        self.values.clear();
                        return;
                    }
                }
                "seek" => {
                    self.values.remove("time-pos");
                    self.values.remove("eof-reached");
                    self.values.remove("paused-for-cache");
                }
                "vf" => {
                    self.values.remove("vf");
                    self.values.remove("hwdec-current");
                }
                "change-list" => {
                    if let Some(prop) = arr.get(1).and_then(Value::as_str) {
                        self.values.remove(prop);
                    } else {
                        self.values.clear();
                        return;
                    }
                }
                "sub-add" | "sub-remove" | "audio-add" | "audio-remove" => {
                    self.values.remove("track-list");
                    self.values.remove("aid");
                    self.values.remove("sid");
                }
                _ => {
                    self.values.clear();
                    return;
                }
            }
        }
    }
}

enum Request {
    Commands(Vec<Value>),
    Properties(Vec<String>),
}

struct Job {
    epoch: u64,
    deadline: Instant,
    kind: Request,
    reply: std_mpsc::SyncSender<Result<Vec<Value>, String>>,
}

#[cfg(windows)]
type Pipe = BufReader<tokio::net::windows::named_pipe::NamedPipeClient>;

async fn read_message<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    line: &mut Vec<u8>,
) -> Result<Value, String> {
    // read_until is cancellation safe. Keep the same buffer across polls so an idle
    // observation read can be interrupted by a queued command without losing bytes.
    loop {
        let available = reader.fill_buf().await.map_err(|e| format!("mpv IPC 读取失败: {e}"))?;
        if available.is_empty() { return Err("mpv IPC 已关闭".into()); }
        let count = available.iter().position(|&b| b == b'\n').map_or(available.len(), |i| i + 1);
        if line.len().saturating_add(count) > MAX_LINE {
            return Err("mpv IPC 响应超过大小限制".into());
        }
        let done = available[count - 1] == b'\n';
        line.extend_from_slice(&available[..count]);
        reader.consume(count);
        if done {
            let value = serde_json::from_slice::<Value>(line);
            line.clear();
            return value.map_err(|e| format!("mpv IPC JSON 无效: {e}"));
        }
    }
}

async fn transact<S>(
    pipe: &mut BufReader<S>,
    commands: &[Value],
    next_id: &mut u64,
    line: &mut Vec<u8>,
    observations: &mut Observations,
) -> Result<Vec<Value>, String>
where S: tokio::io::AsyncRead + AsyncWrite + Unpin {
    if commands.len() > MAX_COMMANDS { return Err("mpv IPC 批处理太大".into()); }
    let mut ids = HashMap::new();
    for (index, command) in commands.iter().enumerate() {
        *next_id = next_id.wrapping_add(1);
        let id = *next_id;
        let mut bytes = serde_json::to_vec(&json!({"command": command, "request_id": id}))
            .map_err(|e| e.to_string())?;
        if bytes.len() >= MAX_LINE { return Err("mpv IPC 请求过大".into()); }
        bytes.push(b'\n');
        pipe.get_mut().write_all(&bytes).await.map_err(|e| format!("mpv IPC 写入失败: {e}"))?;
        ids.insert(id, index);
    }
    pipe.get_mut().flush().await.map_err(|e| e.to_string())?;
    let mut results = vec![Value::Null; commands.len()];
    let mut read_count = 0usize;
    while !ids.is_empty() {
        read_count += 1;
        if read_count > 512 { return Err("mpv IPC 响应数量超出限制".into()); }
        let value = read_message(pipe, line).await?;
        if let Some(index) = value.get("request_id").and_then(Value::as_u64).and_then(|id| ids.remove(&id)) {
            results[index] = value;
        } else {
            observations.event(&value);
        }
    }
    Ok(results)
}

#[cfg(windows)]
async fn run_worker(mut queue: mpsc::Receiver<Job>) {
    use tokio::net::windows::named_pipe::ClientOptions;
    let mut pipe: Option<Pipe> = None;
    let mut epoch = EPOCH.load(Ordering::SeqCst);
    let mut next_id = 100u64;
    let mut line = Vec::new();
    let mut observations = Observations::default();
    loop {
        let job = if let Some(conn) = pipe.as_mut() {
            tokio::select! {
                message = queue.recv() => message,
                incoming = read_message(conn, &mut line) => {
                    match incoming {
                        Ok(event) => observations.event(&event),
                        Err(_) => { pipe = None; line.clear(); observations = Observations::default(); }
                    }
                    continue;
                }
            }
        } else {
            queue.recv().await
        };
        let Some(job) = job else { break };
        let current_epoch = EPOCH.load(Ordering::SeqCst);
        if current_epoch != epoch {
            epoch = current_epoch;
            pipe = None;
            line.clear();
            observations = Observations::default();
        }
        let remaining = job.deadline.saturating_duration_since(Instant::now());
        if job.epoch != current_epoch || remaining.is_zero() {
            let _ = job.reply.send(Err("mpv IPC 请求已过期".into()));
            continue;
        }
        let result = tokio::time::timeout(remaining, async {
            if pipe.is_none() {
                // The pipe is opened with Tokio's overlapped I/O: a missing or busy
                // server is an explicit failure, not a synchronous infinite wait.
                let client = ClientOptions::new().open(super::PIPE_PATH)
                    .map_err(|e| format!("连接 mpv IPC 通道失败: {e}"))?;
                pipe = Some(BufReader::new(client));
                line.clear();
                observations = Observations::default();
            }
            let conn = pipe.as_mut().expect("initialized above");
            match job.kind {
                Request::Commands(commands) => {
                    let results = transact(conn, &commands, &mut next_id, &mut line, &mut observations).await?;
                    // Selectively invalidate only properties mutated by these commands instead
                    // of purging all observed property snapshots on every control action.
                    observations.invalidate_for_commands(&commands);
                    notify_live_event();
                    results.into_iter().map(response_result).collect()
                }
                Request::Properties(props) => {
                    let mut commands = Vec::new();
                    let mut pending = Vec::new();
                    for prop in &props {
                        if OBSERVED.contains(&prop.as_str()) && !observations.registered.contains(prop) {
                            commands.push(json!(["observe_property", 200 + observations.registered.len(), prop]));
                            pending.push((Some(prop.clone()), true));
                            observations.registered.insert(prop.clone());
                        }
                        if !observations.values.contains_key(prop) {
                            commands.push(json!(["get_property", prop]));
                            pending.push((Some(prop.clone()), false));
                        }
                    }
                    if !commands.is_empty() {
                        let replies = transact(conn, &commands, &mut next_id, &mut line, &mut observations).await?;
                        for ((prop, subscription), reply) in pending.into_iter().zip(replies) {
                            let Some(prop) = prop else { continue };
                            if subscription {
                                if response_result(reply).is_err() { observations.registered.remove(&prop); }
                            } else if let Ok(reply) = response_result(reply) {
                                let data = reply.get("data").cloned().unwrap_or(Value::Null);
                                // Only keep subscribed values across snapshots.
                                if observations.registered.contains(&prop) { observations.values.entry(prop.clone()).or_insert(data.clone()); }
                                else { observations.values.insert(prop.clone(), data); }
                            }
                        }
                    }
                    let result = props.iter().map(|p| observations.values.get(p).cloned().unwrap_or(Value::Null)).collect();
                    observations.values.retain(|p,_| observations.registered.contains(p));
                    Ok(result)
                }
            }
        }).await;
        let answer = match result {
            Ok(answer) => answer,
            Err(_) => Err("mpv IPC 请求超时".into()),
        };
        // Never resend a timed out mutation; close the pipe, so responses cannot
        // accidentally be applied to a later request or session.
        if answer.is_err() {
            pipe = None;
            line.clear();
            observations = Observations::default();
        }
        let _ = job.reply.send(answer);
    }
}

#[cfg(windows)]
fn submit(kind: Request, timeout: Duration) -> Result<Vec<Value>, String> {
    static WORKER: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
    let queue = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel(24);
        std::thread::spawn(move || {
            if let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
                rt.block_on(run_worker(rx));
            }
        });
        tx
    });
    let (reply, rx) = std_mpsc::sync_channel(1);
    let deadline = Instant::now() + timeout;
    queue.try_send(Job { epoch: EPOCH.load(Ordering::SeqCst), deadline, kind, reply })
        .map_err(|_| "mpv IPC 繁忙或不可用".to_string())?;
    rx.recv_timeout(timeout + Duration::from_millis(100))
        .map_err(|_| "mpv IPC 请求超时".to_string())?
}

#[cfg(not(windows))]
fn submit(_kind: Request, _timeout: Duration) -> Result<Vec<Value>, String> {
    Err("原生 mpv IPC 仅在 Windows 桌面端启用".into())
}

pub(super) fn commands(commands: Vec<Value>) -> Result<Vec<Value>, String> {
    if commands.is_empty() { return Ok(Vec::new()); }
    if commands.iter().any(|c| !c.is_array()) { return Err("mpv IPC 命令应为数组".into()); }
    submit(Request::Commands(commands), IPC_TIMEOUT)
}

pub(super) fn command(command: Value) -> Result<Value, String> {
    if !command.is_array() { return Err("mpv IPC 命令应为数组".into()); }
    submit(Request::Commands(vec![command]), IPC_TIMEOUT)?.into_iter().next().ok_or_else(|| "mpv IPC 未返回响应".into())
}

pub(super) fn properties(props: &[&str]) -> HashMap<String, Value> {
    let names = props.iter().map(|p| p.to_string()).collect::<Vec<_>>();
    submit(Request::Properties(names.clone()), IPC_TIMEOUT).map(|replies| {
        names.into_iter().zip(replies).filter(|(_,v)| !v.is_null()).collect()
    }).unwrap_or_default()
}

// The controller uses this only when a known verified GPU shader/filter chain
// actually changes. Routine transport commands retain the original 1.5s limit.
// All command, render-confirmation and property reads share ONE deadline.
pub(super) fn reconfigure_deadline() -> Instant { Instant::now() + RECONFIG_TIMEOUT }
fn reconfigure_remaining(deadline: Instant) -> Result<Duration, String> {
    let left = deadline.saturating_duration_since(Instant::now()).min(RECONFIG_TIMEOUT);
    if left.is_zero() { return Err("native render confirmation deadline elapsed".into()); }
    Ok(left)
}
pub(super) fn reconfigure(commands: Vec<Value>, deadline: Instant) -> Result<Vec<Value>, String> {
    if commands.is_empty() { return Ok(Vec::new()); }
    if commands.iter().any(|c| !c.is_array()) { return Err("mpv IPC 命令应为数组".into()); }
    submit(Request::Commands(commands), reconfigure_remaining(deadline)?)
}
pub(super) fn reconfigure_properties(props: &[&str], deadline: Instant) -> HashMap<String, Value> {
    let Ok(left)=reconfigure_remaining(deadline) else{return HashMap::new()};
    let names = props.iter().map(|p| p.to_string()).collect::<Vec<_>>();
    submit(Request::Properties(names.clone()), left).map(|replies|
        names.into_iter().zip(replies).filter(|(_,v)| !v.is_null()).collect()
    ).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reconfigure_deadline_cannot_restart_on_second_probe() {
        assert!(reconfigure_remaining(Instant::now()-Duration::from_millis(1)).is_err());
        let short=Instant::now()+Duration::from_millis(20);
        let r=reconfigure_remaining(short).unwrap();
        assert!(r<=Duration::from_millis(20));
        assert!(reconfigure_remaining(Instant::now()+Duration::from_secs(20)).unwrap()<=RECONFIG_TIMEOUT);
    }

    #[tokio::test]
    async fn correlates_replies_and_ignores_events() {
        let (a,b) = tokio::io::duplex(4096);
        let server = tokio::spawn(async move {
            let mut pipe = BufReader::new(b);
            let mut buf = String::new();
            for _ in 0..2 {
                pipe.read_line(&mut buf).await.unwrap(); buf.clear();
            }
            pipe.get_mut().write_all(br#"{"event":"property-change","name":"pause","data":false}
{"request_id":102,"error":"property unavailable"}
{"request_id":101,"error":"success","data":650.0}
"#).await.unwrap();
        });
        let mut pipe = BufReader::new(a);
        let mut id = 100; let mut line = Vec::new(); let mut obs = Observations::default();
        let replies = transact(&mut pipe, &[json!(["get_property","time-pos"]),json!(["get_property","vf"])], &mut id, &mut line, &mut obs).await.unwrap();
        assert_eq!(response_result(replies[0].clone()).unwrap()["data"], json!(650.0));
        assert!(response_result(replies[1].clone()).is_err());
        assert_eq!(obs.values["pause"],json!(false));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn disconnected_and_oversize_messages_are_errors() {
        let (a,b) = tokio::io::duplex(16);
        drop(b);
        let mut line = Vec::new();
        assert!(read_message(&mut BufReader::new(a), &mut line).await.is_err());
        let (a,b) = tokio::io::duplex(4096);
        let server = tokio::spawn(async move {
            let mut b = b;
            let _ = b.write_all(&vec![b'a'; MAX_LINE + 1]).await;
        });
        assert!(read_message(&mut BufReader::new(a), &mut Vec::new()).await.is_err());
        server.await.unwrap();
    }
}
