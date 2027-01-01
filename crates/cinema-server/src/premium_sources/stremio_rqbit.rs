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
                    "binary_installed": has_local_rqbit_binary(),
                    "url": base,
                    "latency_ms": started.elapsed().as_millis() as u64,
                    "active_torrents": count,
                })
            }
            Ok(resp) => json!({
                "ok": false,
                "online": false,
                "binary_installed": has_local_rqbit_binary(),
                "url": base,
                "error": format!("HTTP {}", resp.status().as_u16()),
            }),
            Err(e) => {
                let installed = has_local_rqbit_binary();
                json!({
                    "ok": false,
                    "online": false,
                    "binary_installed": installed,
                    "url": base,
                    "hint": if installed {
                        "已检测到本机 rqbit 程序，播放磁力时将自动启动"
                    } else {
                        "本机尚未安装 rqbit 引擎，可点击「一键安装引擎」或配置 Debrid 秒播"
                    },
                    "error": format!("未检测到本地 rqbit 服务（{e}）"),
                })
            }
        }
    }

    /// Downloads official Windows x86_64 `rqbit.exe` into `%LOCALAPPDATA%\Biro\tools\rqbit.exe`
    /// with multi-mirror GitHub failover and starts it immediately.
    pub async fn install_local_rqbit_binary(&self) -> Result<Value, String> {
        #[cfg(not(target_os = "windows"))]
        {
            return Err("移动端/非 Windows 平台请通过上方 Debrid 极速加速播磁力，或连接局域网 PC 的 rqbit 地址".to_string());
        }
        #[cfg(target_os = "windows")]
        {
            let local_app = std::env::var("LOCALAPPDATA")
                .map_err(|_| "无法定位 LOCALAPPDATA 目录".to_string())?;
            let tools_dir = PathBuf::from(&local_app).join("Biro").join("tools");
            std::fs::create_dir_all(&tools_dir)
                .map_err(|e| format!("创建工具目录失败: {e}"))?;
            let dest_path = tools_dir.join("rqbit.exe");

            if dest_path.is_file() {
                let base = self.snapshot().stremio_magnet.rqbit_url;
                let _ = self.ensure_rqbit_running(base.trim_end_matches('/')).await;
                return Ok(json!({
                    "ok": true,
                    "installed": true,
                    "path": dest_path.to_string_lossy(),
                    "message": "本机 rqbit 引擎已存在并已就绪",
                }));
            }

            // Resolve latest release asset URL via GitHub Releases API (with mirror failover)
            let api_urls = [
                "https://api.github.com/repos/ikatson/rqbit/releases/latest",
                "https://gh-proxy.com/https://api.github.com/repos/ikatson/rqbit/releases/latest",
            ];
            let mut download_url: Option<String> = None;
            let mut asset_name = String::new();
            for api in api_urls {
                if let Ok(r) = self
                    .http
                    .get(api)
                    .header("User-Agent", "Biro-Desktop")
                    .header("Accept", "application/vnd.github+json")
                    .timeout(Duration::from_secs(10))
                    .send()
                    .await
                {
                    if r.status().is_success() {
                        if let Ok(v) = r.json::<Value>().await {
                            if let Some(assets) = v.get("assets").and_then(|a| a.as_array()) {
                                for a in assets {
                                    let name = a.get("name").and_then(|s| s.as_str()).unwrap_or("");
                                    let lower = name.to_ascii_lowercase();
                                    let url = a.get("browser_download_url").and_then(|s| s.as_str()).unwrap_or("");
                                    if url.is_empty() {
                                        continue;
                                    }
                                    if (lower.contains("windows") || lower.ends_with(".exe"))
                                        && (lower.contains("x86_64") || lower.contains("amd64") || lower.contains("win64") || lower == "rqbit.exe")
                                        && !lower.contains("desktop")
                                        && !lower.ends_with(".msi")
                                        && !lower.ends_with(".sha256")
                                    {
                                        download_url = Some(url.to_string());
                                        asset_name = name.to_string();
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
                if download_url.is_some() {
                    break;
                }
            }

            let raw_dl = download_url.ok_or_else(|| {
                "未能获取 rqbit Windows 版本下载地址，请检查网络或配置 Debrid 加速".to_string()
            })?;
            let dl_candidates = [
                raw_dl.clone(),
                format!("https://gh-proxy.com/{raw_dl}"),
                format!("https://ghfast.top/{raw_dl}"),
            ];

            let mut downloaded: Option<Vec<u8>> = None;
            let mut last_err = String::new();
            for cand in dl_candidates {
                match self
                    .http
                    .get(&cand)
                    .header("User-Agent", "Biro-Desktop")
                    .timeout(Duration::from_secs(90))
                    .send()
                    .await
                {
                    Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                        Ok(b) if b.len() > 200_000 => {
                            downloaded = Some(b.to_vec());
                            break;
                        }
                        Ok(_) => last_err = "下载文件过小（疑似拦截页）".into(),
                        Err(e) => last_err = format!("读取安装包失败: {e}"),
                    },
                    Ok(resp) => last_err = format!("镜像返回 HTTP {}", resp.status().as_u16()),
                    Err(e) => last_err = format!("下载连接失败: {e}"),
                }
            }
            let bytes = downloaded.ok_or_else(|| format!("下载 rqbit 失败: {last_err}"))?;

            // Support raw .exe (MZ header) OR .zip archive (PK header) containing rqbit.exe
            let exe_bytes: Vec<u8> = if bytes.starts_with(b"MZ") {
                bytes
            } else if bytes.starts_with(b"PK") {
                // Extract rqbit.exe from zip via PowerShell Expand-Archive into temp dir
                let tmp_zip = tools_dir.join(format!("rqbit_dl_{}.zip", now_ms()));
                let tmp_ext = tools_dir.join(format!("rqbit_ext_{}", now_ms()));
                std::fs::write(&tmp_zip, &bytes).map_err(|e| format!("写入临时压缩包失败: {e}"))?;
                let _ = std::fs::create_dir_all(&tmp_ext);
                let mut ps = std::process::Command::new("powershell.exe");
                ps.args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    &format!(
                        "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
                        tmp_zip.display(),
                        tmp_ext.display()
                    ),
                ]);
                use std::os::windows::process::CommandExt;
                ps.creation_flags(0x0800_0000);
                let status = ps.status().map_err(|e| format!("解压失败: {e}"))?;
                let _ = std::fs::remove_file(&tmp_zip);
                if !status.success() {
                    let _ = std::fs::remove_dir_all(&tmp_ext);
                    return Err("解压 rqbit 压缩包失败".into());
                }
                let found = std::fs::read_dir(&tmp_ext)
                    .ok()
                    .and_then(|rd| {
                        rd.filter_map(|e| e.ok())
                            .map(|e| e.path())
                            .find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case("rqbit.exe")))
                    })
                    .and_then(|p| std::fs::read(p).ok());
                let _ = std::fs::remove_dir_all(&tmp_ext);
                found.filter(|b| b.starts_with(b"MZ")).ok_or_else(|| "压缩包内未找到有效的 rqbit.exe".to_string())?
            } else {
                return Err(format!("下载产物（{asset_name}）不是有效的 Windows 可执行文件"));
            };

            let tmp_exe = tools_dir.join("rqbit.exe.tmp");
            std::fs::write(&tmp_exe, &exe_bytes).map_err(|e| format!("写入 rqbit.exe 失败: {e}"))?;
            std::fs::rename(&tmp_exe, &dest_path).map_err(|e| format!("保存 rqbit.exe 失败: {e}"))?;

            // Enable rqbit and start daemon immediately
            {
                if let Ok(mut guard) = self.config.write() {
                    guard.stremio_magnet.rqbit_enabled = true;
                    let _ = self.persist_locked(&guard);
                }
            }
            let base = self.snapshot().stremio_magnet.rqbit_url;
            let _ = self.ensure_rqbit_running(base.trim_end_matches('/')).await;

            Ok(json!({
                "ok": true,
                "installed": true,
                "path": dest_path.to_string_lossy(),
                "message": "本机 rqbit 磁力引擎安装并启动成功！",
            }))
        }
    }

    /// Resolves a magnet link via configured Debrid cloud-offline API (Real-Debrid / AllDebrid / TorBox),
    /// returning an instant 4K direct HTTP stream playable on Desktop, Android, AND iOS.
    async fn resolve_magnet_via_debrid(
        &self,
        provider: &str,
        api_key: &str,
        magnet_url: &str,
        episode: Option<u32>,
    ) -> Result<Value, String> {
        let key = api_key.trim();
        if key.is_empty() {
            return Err("未配置 Debrid API Key".into());
        }
        match provider {
            "realdebrid" => {
                let auth = format!("Bearer {key}");
                let add_r = self
                    .http
                    .post("https://api.real-debrid.com/rest/1.0/torrents/addMagnet")
                    .header("Authorization", &auth)
                    .form(&[("magnet", magnet_url)])
                    .timeout(Duration::from_secs(10))
                    .send()
                    .await
                    .map_err(|e| format!("Real-Debrid 连接失败: {e}"))?;
                if !add_r.status().is_success() {
                    return Err(format!("Real-Debrid 鉴权或添加失败 (HTTP {})", add_r.status().as_u16()));
                }
                let add_v: Value = add_r.json().await.map_err(|e| format!("Real-Debrid 解析失败: {e}"))?;
                let tid = add_v.get("id").and_then(|v| v.as_str()).ok_or("Real-Debrid 未返回任务 ID")?;

                // Fetch file list & select target episode or all files
                let info_url = format!("https://api.real-debrid.com/rest/1.0/torrents/info/{tid}");
                let mut files: Vec<Value> = Vec::new();
                for _ in 0..5 {
                    if let Ok(ir) = self.http.get(&info_url).header("Authorization", &auth).timeout(Duration::from_secs(6)).send().await {
                        if let Ok(iv) = ir.json::<Value>().await {
                            if let Some(arr) = iv.get("files").and_then(|v| v.as_array()) {
                                if !arr.is_empty() {
                                    files = arr.clone();
                                    break;
                                }
                            }
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                let mut video_entries: Vec<(String, Value)> = Vec::new();
                for f in &files {
                    let fid = f.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
                    let path = f.get("path").and_then(|v| v.as_str()).unwrap_or("");
                    let size = f.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0);
                    let item = json!({ "idx": fid, "file_name": path, "size": size });
                    if is_playable_video_item(&item) {
                        video_entries.push((fid.to_string(), item));
                    }
                }
                let select_id = pick_best_video_for_episode(&video_entries, episode)
                    .and_then(|(_, it)| it.get("idx").and_then(|v| v.as_u64()))
                    .map(|id| id.to_string())
                    .unwrap_or_else(|| "all".to_string());

                let _ = self
                    .http
                    .post(format!("https://api.real-debrid.com/rest/1.0/torrents/selectFiles/{tid}"))
                    .header("Authorization", &auth)
                    .form(&[("files", select_id.as_str())])
                    .timeout(Duration::from_secs(8))
                    .send()
                    .await;

                // Poll briefly for instant cached link
                let mut link_url: Option<String> = None;
                for _ in 0..8 {
                    if let Ok(ir) = self.http.get(&info_url).header("Authorization", &auth).timeout(Duration::from_secs(6)).send().await {
                        if let Ok(iv) = ir.json::<Value>().await {
                            if let Some(first) = iv.get("links").and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|v| v.as_str()) {
                                link_url = Some(first.to_string());
                                break;
                            }
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(600)).await;
                }
                let raw_link = link_url.ok_or("Real-Debrid 尚未缓存该磁力（需云端下载完成）")?;
                let un_r = self
                    .http
                    .post("https://api.real-debrid.com/rest/1.0/unrestrict/link")
                    .header("Authorization", &auth)
                    .form(&[("link", raw_link.as_str())])
                    .timeout(Duration::from_secs(8))
                    .send()
                    .await
                    .map_err(|e| format!("Real-Debrid 解锁直链失败: {e}"))?;
                let un_v: Value = un_r.json().await.map_err(|e| format!("Real-Debrid 解析直链失败: {e}"))?;
                let dl = un_v.get("download").and_then(|v| v.as_str()).filter(|s| s.starts_with("http"))
                    .ok_or("Real-Debrid 未返回有效直链")?;
                let fname = un_v.get("filename").and_then(|v| v.as_str()).unwrap_or("debrid.mp4").to_string();
                let (is_mkv, is_dv, _, is_ddp, compat) = analyze_media_compat(&fname);
                Ok(json!({
                    "ok": true,
                    "debrid": "realdebrid",
                    "file_name": fname,
                    "is_mkv": is_mkv,
                    "is_dolby_vision": is_dv,
                    "browser_compat": compat,
                    "needs_remux": !compat,
                    "needs_native_audio": !compat && is_ddp,
                    "stream_url": dl,
                    "raw_download_url": dl,
                    "is_hls": false,
                }))
            }
            "torbox" => {
                let auth = format!("Bearer {key}");
                let add_r = self
                    .http
                    .post("https://api.torbox.app/v1/api/torrents/createtorrent")
                    .header("Authorization", &auth)
                    .form(&[("magnet", magnet_url), ("seed", "1")])
                    .timeout(Duration::from_secs(10))
                    .send()
                    .await
                    .map_err(|e| format!("TorBox 连接失败: {e}"))?;
                let add_v: Value = add_r.json().await.map_err(|e| format!("TorBox 响应解析失败: {e}"))?;
                let tid = add_v.pointer("/data/torrent_id").and_then(|v| v.as_u64())
                    .ok_or_else(|| add_v.get("detail").and_then(|v| v.as_str()).unwrap_or("TorBox 添加磁力失败").to_string())?;
                let list_r = self
                    .http
                    .get(format!("https://api.torbox.app/v1/api/torrents/mylist?id={tid}"))
                    .header("Authorization", &auth)
                    .timeout(Duration::from_secs(8))
                    .send()
                    .await
                    .map_err(|e| format!("TorBox 查询任务失败: {e}"))?;
                let list_v: Value = list_r.json().await.map_err(|e| format!("TorBox 解析任务失败: {e}"))?;
                let files = list_v.pointer("/data/files").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                let mut video_entries: Vec<(String, Value)> = Vec::new();
                for f in &files {
                    let fid = f.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
                    let name = f.get("short_name").or_else(|| f.get("name")).and_then(|v| v.as_str()).unwrap_or("");
                    let size = f.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
                    let item = json!({ "idx": fid, "file_name": name, "size": size });
                    if is_playable_video_item(&item) {
                        video_entries.push((fid.to_string(), item));
                    }
                }
                let picked = pick_best_video_for_episode(&video_entries, episode)
                    .map(|(_, it)| it)
                    .ok_or("TorBox 种子未就绪或无视频文件")?;
                let fid = picked.get("idx").and_then(|v| v.as_u64()).unwrap_or(0);
                let fname = picked.get("file_name").and_then(|v| v.as_str()).unwrap_or("torbox.mp4").to_string();
                let dl_r = self
                    .http
                    .get(format!("https://api.torbox.app/v1/api/torrents/requestdl?token={}&torrent_id={tid}&file_id={fid}", urlencoding_simple(key)))
                    .timeout(Duration::from_secs(8))
                    .send()
                    .await
                    .map_err(|e| format!("TorBox 获取直链失败: {e}"))?;
                let dl_v: Value = dl_r.json().await.map_err(|e| format!("TorBox 解析直链失败: {e}"))?;
                let dl = dl_v.get("data").and_then(|v| v.as_str()).filter(|s| s.starts_with("http"))
                    .ok_or("TorBox 尚未返回有效直链")?;
                let (is_mkv, is_dv, _, is_ddp, compat) = analyze_media_compat(&fname);
                Ok(json!({
                    "ok": true,
                    "debrid": "torbox",
                    "file_name": fname,
                    "is_mkv": is_mkv,
                    "is_dolby_vision": is_dv,
                    "browser_compat": compat,
                    "needs_remux": !compat,
                    "needs_native_audio": !compat && is_ddp,
                    "stream_url": dl,
                    "raw_download_url": dl,
                    "is_hls": false,
                }))
            }
            "alldebrid" => {
                let add_r = self
                    .http
                    .post("https://api.alldebrid.com/v4/magnet/upload")
                    .header("Authorization", format!("Bearer {key}"))
                    .form(&[("magnets[]", magnet_url)])
                    .timeout(Duration::from_secs(10))
                    .send()
                    .await
                    .map_err(|e| format!("AllDebrid 连接失败: {e}"))?;
                let add_v: Value = add_r.json().await.map_err(|e| format!("AllDebrid 解析失败: {e}"))?;
                let mid = add_v.pointer("/data/magnets/0/id").and_then(|v| v.as_u64())
                    .ok_or("AllDebrid 添加磁力失败")?;
                let st_r = self
                    .http
                    .get(format!("https://api.alldebrid.com/v4/magnet/status?id={mid}"))
                    .header("Authorization", format!("Bearer {key}"))
                    .timeout(Duration::from_secs(8))
                    .send()
                    .await
                    .map_err(|e| format!("AllDebrid 查询状态失败: {e}"))?;
                let st_v: Value = st_r.json().await.map_err(|e| format!("AllDebrid 状态解析失败: {e}"))?;
                let links = st_v.pointer("/data/magnets/links").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                let mut video_entries: Vec<(String, Value)> = Vec::new();
                for (i, l) in links.iter().enumerate() {
                    let name = l.get("filename").and_then(|v| v.as_str()).unwrap_or("");
                    let size = l.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
                    let link = l.get("link").and_then(|v| v.as_str()).unwrap_or("");
                    let item = json!({ "idx": i, "file_name": name, "size": size, "link": link });
                    if !link.is_empty() && is_playable_video_item(&item) {
                        video_entries.push((i.to_string(), item));
                    }
                }
                let picked = pick_best_video_for_episode(&video_entries, episode)
                    .map(|(_, it)| it)
                    .ok_or("AllDebrid 尚未缓存该磁力")?;
                let raw_link = picked.get("link").and_then(|v| v.as_str()).unwrap_or("");
                let un_r = self
                    .http
                    .get(format!("https://api.alldebrid.com/v4/link/unlock?link={}", urlencoding_simple(raw_link)))
                    .header("Authorization", format!("Bearer {key}"))
                    .timeout(Duration::from_secs(8))
                    .send()
                    .await
                    .map_err(|e| format!("AllDebrid 解锁直链失败: {e}"))?;
                let un_v: Value = un_r.json().await.map_err(|e| format!("AllDebrid 解析直链失败: {e}"))?;
                let dl = un_v.pointer("/data/link").and_then(|v| v.as_str()).filter(|s| s.starts_with("http"))
                    .ok_or("AllDebrid 未返回直链")?;
                let fname = picked.get("file_name").and_then(|v| v.as_str()).unwrap_or("alldebrid.mp4").to_string();
                let (is_mkv, is_dv, _, is_ddp, compat) = analyze_media_compat(&fname);
                Ok(json!({
                    "ok": true,
                    "debrid": "alldebrid",
                    "file_name": fname,
                    "is_mkv": is_mkv,
                    "is_dolby_vision": is_dv,
                    "browser_compat": compat,
                    "needs_remux": !compat,
                    "needs_native_audio": !compat && is_ddp,
                    "stream_url": dl,
                    "raw_download_url": dl,
                    "is_hls": false,
                }))
            }
            _ => Err("未配置有效的 Debrid 服务商".into()),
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
        cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "本机尚未安装 rqbit 磁力引擎，请前往「我的 → 扩展源与磁力」点击「一键安装引擎」或配置 Debrid 秒播".to_string()
            } else {
                format!("启动本机 rqbit 引擎失败: {e}")
            }
        })?;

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
        // Priority 1: If user configured Debrid (Real-Debrid / AllDebrid / TorBox), resolve instant 4K HTTP stream first (works on ALL platforms!)
        if !cfg.debrid_provider.trim().is_empty() && !cfg.debrid_api_key.trim().is_empty() {
            if let Ok(debrid_ok) = self
                .resolve_magnet_via_debrid(&cfg.debrid_provider, &cfg.debrid_api_key, trimmed_magnet, episode)
                .await
            {
                return Ok(debrid_ok);
            }
        }
        if !cfg.rqbit_enabled {
            return Err("尚未启用本地 rqbit 磁力边下边播引擎（或未配置 Debrid），请前往「我的 → 扩展源与磁力」一键安装或配置".to_string());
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
