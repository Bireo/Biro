use super::*;

impl PremiumHubManager {
    // ======================== Route B: Stremio Addons & Local rqbit Magnet Streaming ========================

    pub async fn query_stremio_streams(&self, media_kind: &str, item_id: &str) -> Vec<PremiumStreamItem> {
        let (cfg,generation)=self.snapshot_with_generation();
        let stremio_cfg=cfg.stremio_magnet;
        let addons: Vec<SavedStremioAddon> = stremio_cfg
            .addons
            .into_iter()
            .filter(|a| a.enabled)
            .collect();
        let mf_proxy_url = stremio_cfg.mediaflow_proxy_url;
        let mf_api_password = stremio_cfg.mediaflow_api_password;
        if addons.is_empty() || item_id.trim().is_empty() {
            return Vec::new();
        }
        let stremio_type = match media_kind {
            "series" | "anime" | "variety" => "series",
            _ => "movie",
        };
        let mut futs = Vec::new();
        for addon in addons {
            let mt = stremio_type.to_string();
            let iid = item_id.to_string();
            let proxy_url = mf_proxy_url.clone();
            let proxy_pw = mf_api_password.clone();
            futs.push(async move {
                let mut out = Vec::new();
                let Ok(client) = StremioAddonClient::from_manifest_url(&addon.manifest_url) else {
                    return out;
                };
                let Ok(cands) = client.fetch_streams(&addon.id, &mt, &iid).await else {
                    return out;
                };
                for c in cands.into_iter().take(8) {
                    let is_http = c.url.starts_with("http://") || c.url.starts_with("https://");
                    let is_magnet = c.url.starts_with("magnet:");
                    if !is_http && !is_magnet {
                        continue;
                    }
                    // Filter out dead 0-seeder Torrentio/Stremio magnets so unplayable torrents never pollute player lines
                    let seeders = parse_stremio_seeders(&c.label);
                    if is_magnet && seeders == Some(0) {
                        continue;
                    }
                    let (q_tag, q_score) = classify_quality_tag(&c.label);
                    let seeder_bonus: i32 = seeders
                        .map(|n| (n.min(200) as i32) / 2)
                        .unwrap_or(0);
                    let tracker_bonus: i32 = if is_magnet && c.url.contains("&tr=") { 30 } else { 0 };
                    let final_url = if is_http {
                        wrap_mediaflow_stream_url(&c.url, &proxy_url, &proxy_pw)
                    } else {
                        format!("biro-hub://magnet?magnet={}", urlencoding_simple(&c.url))
                    };
                    out.push(PremiumStreamItem {
                        channel: if is_http { "stremio".into() } else { "magnet".into() },
                        label: format!("{} · {}", addon.name, c.label.chars().take(36).collect::<String>()),
                        quality: format!("{q_tag} · 无水印"),
                        url: final_url,
                        playable_immediately: is_http,
                        share_url: None,
                        passcode: None,
                        provider: Some(addon.id.clone()),
                        magnet: if is_magnet { Some(c.url) } else { None },
                        score: (if is_http { 920 } else { 840 }) + q_score + seeder_bonus + tracker_bonus,
                    });
                }
                out
            });
        }

        let mut all = Vec::new();
        for batch in futures_util::future::join_all(futs).await {
            all.extend(batch);
        }
        if self.config_generation.load(std::sync::atomic::Ordering::Acquire)!=generation{return Vec::new();}
        self.admit_stremio_direct_results(generation,item_id,&all);
        all
    }

    pub async fn probe_rqbit(&self, custom_url: Option<&str>) -> Value {
        let base = custom_url
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .unwrap_or_else(|| self.snapshot().stremio_magnet.rqbit_url);
        let started = Instant::now();
        match self
            .http
            .get(format!("{base}/torrents"))
            .timeout(Duration::from_secs(3))
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                let count = resp
                    .json::<Value>()
                    .await
                    .ok()
                    .and_then(|v| v.get("torrents").and_then(|t| t.as_array()).map(|a| a.len()))
                    .unwrap_or(0);
                json!({
                    "ok": true,
                    "online": true,
                    "url": base,
                    "latency_ms": started.elapsed().as_millis() as u64,
                    "active_torrents": count,
                })
            }
            Ok(resp) => json!({
                "ok": false,
                "online": false,
                "url": base,
                "error": format!("HTTP {}", resp.status().as_u16()),
            }),
            Err(e) => json!({
                "ok": false,
                "online": false,
                "url": base,
                "error": format!("未检测到本地 rqbit 服务（{e}）"),
            }),
        }
    }

    /// Ensures local `rqbit` daemon is running if configured on localhost, auto-spawning from
    /// `%LOCALAPPDATA%\Biro\tools\rqbit.exe` (or sibling binary / PATH) so magnet streaming self-heals.
    async fn ensure_rqbit_running(&self, base: &str) -> Result<(), String> {
        if self
            .http
            .get(format!("{base}/torrents"))
            .timeout(Duration::from_millis(1200))
            .send()
            .await
            .map(|r| r.status().is_success())
            .unwrap_or(false)
        {
            return Ok(());
        }

        let is_local = base.contains("127.0.0.1") || base.contains("localhost");
        if !is_local {
            return Err(format!("无法连接远程 rqbit 服务 ({base})，请检查服务是否在线"));
        }

        let listen_addr = reqwest::Url::parse(base)
            .ok()
            .and_then(|u| Some(format!("{}:{}", u.host_str()?, u.port_or_known_default()?)))
            .unwrap_or_else(|| "127.0.0.1:3030".to_string());

        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            candidates.push(PathBuf::from(&local_app).join("Biro").join("tools").join("rqbit.exe"));
            candidates.push(PathBuf::from(&local_app).join("Biro").join("tools").join("rqbit"));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("rqbit.exe"));
                candidates.push(dir.join("tools").join("rqbit.exe"));
                candidates.push(dir.join("rqbit"));
            }
        }
        candidates.push(PathBuf::from(if cfg!(windows) { "rqbit.exe" } else { "rqbit" }));

        let bin = candidates
            .into_iter()
            .find(|p| p.components().count() == 1 || p.is_file())
            .ok_or_else(|| "未检测到本机 rqbit 引擎，请在「我的 → 扩展源与磁力」配置 rqbit".to_string())?;

        let cache_dir = self.torrent_cache_dir();
        let _ = std::fs::create_dir_all(&cache_dir);

        let mut cmd = std::process::Command::new(&bin);
        cmd.arg("--http-api-listen-addr")
            .arg(&listen_addr)
            .arg("--peer-connect-timeout")
            .arg("3s")
            .arg("--peer-read-write-timeout")
            .arg("5s")
            .arg("server")
            .arg("start")
            .arg("--disable-persistence")
            .arg(&cache_dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let _ = cmd.spawn();

        for _ in 0..15 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            if self
                .http
                .get(format!("{base}/torrents"))
                .timeout(Duration::from_millis(800))
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false)
            {
                return Ok(());
            }
        }
        Err(format!("本机 rqbit 引擎未能启动（{base}），请检查防火墙或端口占用"))
    }

    /// Starts streaming a magnet link through local `rqbit` HTTP Range streaming server (PC Desktop).
    pub async fn start_rqbit_magnet_stream(
        &self,
        magnet_url: &str,
        episode: Option<u32>,
    ) -> Result<Value, String> {
        let trimmed_magnet = magnet_url.trim();
        let info_hash = extract_magnet_btih(trimmed_magnet)
            .ok_or_else(|| "无效的磁力链接（需以 magnet:?xt=urn:btih: 开头）".to_string())?;

        let cfg = self.snapshot().stremio_magnet;
        if !cfg.rqbit_enabled {
            return Err("尚未启用本地 rqbit 磁力边下边播引擎，请前往「我的 → 扩展源与磁力」开启".to_string());
        }
        let base = cfg.rqbit_url.trim_end_matches('/');
        self.ensure_rqbit_running(base).await?;

        // Enrich bare magnet links with fast HTTP + UDP public trackers (HTTP trackers bypass ISP UDP throttling!)
        let mut enriched_magnet = trimmed_magnet.to_string();
        for tr in [
            "http://tracker.opentrackr.org:1337/announce",
            "http://open.acgnxtracker.com:80/announce",
            "http://t.nyaatracker.com/announce",
            "http://tracker.gbitt.info:80/announce",
            "http://tracker.bt4g.com:2095/announce",
            "udp://tracker.opentrackr.org:1337/announce",
            "udp://open.stealth.si:80/announce",
            "udp://tracker.torrent.eu.org:451/announce",
            "udp://exodus.desync.com:6969/announce",
            "udp://tracker.dler.org:6969/announce",
            "udp://open.demonii.com:1337/announce",
            "udp://tracker.moeking.me:6969/announce",
        ] {
            let enc = urlencoding_simple(tr);
            if !enriched_magnet.contains(&enc) {
                enriched_magnet.push_str("&tr=");
                enriched_magnet.push_str(&enc);
            }
        }

        // Fast Step 1: Resolve torrent file list with `list_only=true` (ZERO disk allocation for 200GB+ season packs!)
        // Allow 6.0s for P2P DHT/tracker metadata handshake on cold magnets.
        let mut preselected_only_files: Option<(usize, String, u64)> = None;
        if let Ok(lo_resp) = self
            .http
            .post(format!("{base}/torrents?list_only=true"))
            .timeout(Duration::from_millis(6000))
            .body(enriched_magnet.clone())
            .send()
            .await
        {
            if lo_resp.status().is_success() {
                if let Ok(lo_val) = lo_resp.json::<Value>().await {
                    let lo_files = lo_val
                        .pointer("/details/files")
                        .or_else(|| lo_val.get("files"))
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    if !lo_files.is_empty() {
                        let mut lo_videos: Vec<(String, Value)> = Vec::new();
                        for (i, f) in lo_files.iter().enumerate() {
                            let name = f.get("name").and_then(|v| v.as_str()).unwrap_or("");
                            let size = f.get("length").and_then(|v| v.as_u64()).unwrap_or(0);
                            let item = json!({ "idx": i, "file_name": name, "size": size });
                            if is_playable_video_item(&item) || name.to_ascii_lowercase().ends_with(".avi") {
                                lo_videos.push((i.to_string(), item));
                            }
                        }
                        if let Some((_, picked)) = pick_best_video_for_episode(&lo_videos, episode) {
                            preselected_only_files = Some((
                                picked.get("idx").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
                                picked.get("file_name").and_then(|v| v.as_str()).unwrap_or("video").to_string(),
                                picked.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
                            ));
                        }
                    }
                }
            }
        }

        let add_url = match &preselected_only_files {
            Some((idx, _, _)) => format!("{base}/torrents?overwrite=true&only_files={idx}"),
            None => format!("{base}/torrents?overwrite=true"),
        };

        let add_http_resp = self
            .http
            .post(&add_url)
            .timeout(Duration::from_millis(14000))
            .body(enriched_magnet)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    "该磁力做种节点不足或元数据超时，建议切换其他磁力或网盘线路".to_string()
                } else {
                    format!("提交磁力任务到 rqbit 失败: {e}")
                }
            })?;

        let add_status = add_http_resp.status();
        let add_text = add_http_resp.text().await.unwrap_or_default();
        let (torrent_id, mut files): (u64, Vec<Value>) = if add_status.is_success() {
            let add_resp: Value = serde_json::from_str(&add_text)
                .map_err(|e| format!("解析 rqbit 任务失败: {e}"))?;
            let tid = add_resp
                .get("id")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| "rqbit 未返回任务 ID".to_string())?;
            let initial_files = add_resp
                .pointer("/details/files")
                .or_else(|| add_resp.get("files"))
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            (tid, initial_files)
        } else if add_status.as_u16() == 400 || add_status.as_u16() == 409 {
            // Torrent may already exist in rqbit — locate existing torrent ID by info_hash and reuse it!
            let mut reused_id: Option<u64> = None;
            if let Ok(list_r) = self
                .http
                .get(format!("{base}/torrents"))
                .timeout(Duration::from_secs(5))
                .send()
                .await
            {
                if let Ok(lv) = list_r.json::<Value>().await {
                    let arr = lv
                        .get("torrents")
                        .and_then(|x| x.as_array())
                        .or_else(|| lv.as_array());
                    if let Some(torrents) = arr {
                        for t in torrents {
                            let thash = t
                                .get("info_hash")
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            if !thash.is_empty() && thash.eq_ignore_ascii_case(&info_hash) {
                                reused_id = t.get("id").and_then(|v| v.as_u64());
                                break;
                            }
                        }
                    }
                }
            }
            match reused_id {
                Some(tid) => (tid, Vec::new()),
                None => {
                    let snippet: String = add_text.trim().chars().take(160).collect();
                    return Err(format!(
                        "rqbit 拒绝该磁力链接 (HTTP {}): {snippet}",
                        add_status.as_u16()
                    ));
                }
            }
        } else {
            let snippet: String = add_text.trim().chars().take(160).collect();
            return Err(format!(
                "rqbit 返回异常状态 (HTTP {}): {snippet}",
                add_status.as_u16()
            ));
        };

        // Poll GET /torrents/{torrent_id} up to 6 × 350ms (2.1s) until files metadata resolves.
        if files.is_empty() {
            for _ in 0..6 {
                tokio::time::sleep(Duration::from_millis(350)).await;
                if let Ok(r) = self
                    .http
                    .get(format!("{base}/torrents/{torrent_id}"))
                    .timeout(Duration::from_secs(3))
                    .send()
                    .await
                {
                    if let Ok(v) = r.json::<Value>().await {
                        let arr = v
                            .get("files")
                            .and_then(|x| x.as_array())
                            .or_else(|| v.pointer("/details/files").and_then(|x| x.as_array()));
                        if let Some(found) = arr {
                            if !found.is_empty() {
                                files = found.clone();
                                break;
                            }
                        }
                    }
                }
            }
        }

        if files.is_empty() {
            let _ = self
                .http
                .post(format!("{base}/torrents/{torrent_id}/delete"))
                .timeout(Duration::from_secs(3))
                .send()
                .await;
            return Err(
                "该磁力做种节点不足或元数据超时，建议切换其他磁力或网盘线路".to_string(),
            );
        }

        // Pick the exact requested episode inside season packs (falling back to largest playable file).
        let mut video_entries: Vec<(String, Value)> = Vec::new();
        for (i, f) in files.iter().enumerate() {
            let name = f.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let size = f.get("length").and_then(|v| v.as_u64()).unwrap_or(0);
            let item = json!({
                "idx": i,
                "file_name": name,
                "size": size,
            });
            if is_playable_video_item(&item) || name.to_ascii_lowercase().ends_with(".avi") {
                video_entries.push((i.to_string(), item));
            }
        }
        let (file_idx, file_name, file_size) = if let Some(pre) = preselected_only_files.clone() {
            pre
        } else if let Some((_, picked)) = pick_best_video_for_episode(&video_entries, episode) {
            (
                picked.get("idx").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
                picked
                    .get("file_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("video")
                    .to_string(),
                picked.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
            )
        } else {
            files
                .iter()
                .enumerate()
                .max_by_key(|(_, f)| f.get("length").and_then(|v| v.as_u64()).unwrap_or(0))
                .map(|(i, f)| {
                    (
                        i,
                        f.get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("video")
                            .to_string(),
                        f.get("length").and_then(|v| v.as_u64()).unwrap_or(0),
                    )
                })
                .ok_or_else(|| "磁力种子中未包含可播放文件".to_string())?
        };

        // Dead-swarm fast-fail readiness gate (max 7s, 450ms cadence):
        // IMPORTANT: During `state == "initializing"`, rqbit reports disk hash-check bytes in `progress_bytes`
        // with `live: null`! Only evaluate real download readiness once `state == "live"` (or `live` is present)!
        let gate_start = Instant::now();
        let max_gate = Duration::from_millis(7000);
        let mut live_peers: u64 = 0;
        let mut torrent_state = String::from("initializing");
        let mut ready = false;
        let mut first_poll = true;
        let mut only_files_applied = preselected_only_files.is_some();

        while gate_start.elapsed() < max_gate {
            if !first_poll {
                tokio::time::sleep(Duration::from_millis(450)).await;
            }
            first_poll = false;
            if let Ok(sr) = self
                .http
                .get(format!("{base}/torrents/{torrent_id}/stats/v1"))
                .timeout(Duration::from_secs(2))
                .send()
                .await
            {
                if let Ok(sv) = sr.json::<Value>().await {
                    if let Some(st) = sv.get("state").and_then(|v| v.as_str()) {
                        torrent_state = st.to_string();
                    }
                    let is_live = torrent_state == "live" && sv.get("live").is_some_and(|v| !v.is_null());
                    let finished = sv
                        .get("finished")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                        && torrent_state != "initializing";
                    let progress_bytes = if is_live || finished {
                        sv.get("progress_bytes")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0)
                    } else {
                        0
                    };
                    if is_live && !only_files_applied {
                        only_files_applied = true;
                        let _ = self
                            .http
                            .post(format!("{base}/torrents/{torrent_id}/update_only_files"))
                            .timeout(Duration::from_secs(3))
                            .json(&json!({ "only_files": [file_idx] }))
                            .send()
                            .await;
                    }
                    live_peers = sv
                        .pointer("/live/snapshot/peer_stats/live")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let connecting = sv
                        .pointer("/live/snapshot/peer_stats/connecting")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let queued = sv
                        .pointer("/live/snapshot/peer_stats/queued")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let seen = sv
                        .pointer("/live/snapshot/peer_stats/seen")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let speed_mbps = sv
                        .pointer("/live/download_speed/mbps")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0);

                    if finished
                        || (is_live
                            && (progress_bytes >= 128 * 1024
                                || (live_peers > 0 && speed_mbps > 0.01)))
                    {
                        ready = true;
                        break;
                    }
                    if is_live
                        && gate_start.elapsed() >= Duration::from_millis(2400)
                        && seen >= 8
                        && live_peers == 0
                        && connecting == 0
                        && queued == 0
                        && progress_bytes == 0
                    {
                        let _ = self
                            .http
                            .post(format!("{base}/torrents/{torrent_id}/delete"))
                            .timeout(Duration::from_secs(3))
                            .send()
                            .await;
                        return Err(format!(
                            "该磁力暂无可用活跃做种节点（已探测 {seen} 个节点均离线），已自动切换极速线路"
                        ));
                    }
                }
            }
        }

        if !ready {
            let _ = self
                .http
                .post(format!("{base}/torrents/{torrent_id}/delete"))
                .timeout(Duration::from_secs(3))
                .send()
                .await;
            return Err(
                "该磁力当前无有效下载速度（做种不足或节点拥堵），已自动切换极速线路".to_string(),
            );
        }

        if let Ok(mut list) = self.active_torrents.write() {
            if !list.iter().any(|(b, id)| b == base && *id == torrent_id) {
                list.push((base.to_string(), torrent_id));
            }
        }

        let (is_mkv, is_dolby_vision, _is_hevc_10bit, is_ddp_or_mkv, browser_compat) =
            analyze_media_compat(&file_name);
        let needs_remux = !browser_compat;
        let needs_native_audio = !browser_compat && is_ddp_or_mkv;

        let stream_url = format!("{base}/torrents/{torrent_id}/stream/{file_idx}");
        Ok(json!({
            "ok": true,
            "torrent_id": torrent_id,
            "file_idx": file_idx,
            "file_name": file_name,
            "file_size": file_size,
            "is_mkv": is_mkv,
            "is_dolby_vision": is_dolby_vision,
            "browser_compat": browser_compat,
            "needs_remux": needs_remux,
            "needs_native_audio": needs_native_audio,
            "live_peers": live_peers,
            "torrent_state": torrent_state,
            "stream_url": stream_url,
            "raw_download_url": stream_url,
            "is_hls": false,
        }))
    }

    pub async fn cleanup_rqbit_torrents(&self) -> Value {
        let items: Vec<(String, u64)> = {
            let Ok(mut list) = self.active_torrents.write() else {
                return json!({ "ok": false, "removed": 0 });
            };
            std::mem::take(&mut *list)
        };
        let mut removed = 0usize;
        for (base, tid) in items {
            if self
                .http
                .post(format!("{base}/torrents/{tid}/delete"))
                .timeout(Duration::from_secs(4))
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false)
            {
                removed += 1;
            }
        }
        json!({ "ok": true, "removed": removed })
    }

}
