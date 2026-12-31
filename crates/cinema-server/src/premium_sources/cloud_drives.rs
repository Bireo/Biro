use super::*;

impl PremiumHubManager {
    pub async fn resolve_cloud_share_direct(
        &self,
        provider: &str,
        share_url: &str,
        passcode: &str,
        title: &str,
        episode: Option<u32>,
        file_override: Option<CloudFileOverride>,
    ) -> Result<Value, String> {
        let cfg = self.snapshot().pansou;
        let prov = provider.trim().to_ascii_lowercase();
        let ov = file_override.unwrap_or_default();
        if prov == "123" {
            let opt_drive = cfg
                .drives
                .iter()
                .find(|d| d.enabled && d.provider == "123")
                .cloned();
            return self
                .resolve_123pan_direct(opt_drive.as_ref(), share_url, passcode, title, episode)
                .await;
        }
        let drive = cfg
            .drives
            .iter()
            .find(|d| d.enabled && d.provider == prov && (!d.credential.trim().is_empty() || prov == "openlist"))
            .ok_or_else(|| format!("尚未绑定 {}，请前往「我的 → 网盘 4K 直链」绑定后即可一键播放", provider_cn_name(&prov)))?
            .clone();

        let res = match prov.as_str() {
            "quark" | "uc" => {
                self.resolve_quark_uc_temp_transfer(&drive, &cfg.temp_folder_name, share_url, passcode, title, episode, &ov)
                    .await
            }
            "aliyun" => {
                self.resolve_aliyun_temp_transfer(&drive, &cfg.temp_folder_name, share_url, passcode, title, episode, &ov)
                    .await
            }
            "baidu" => {
                self.resolve_baidu_temp_transfer(&drive, &cfg.temp_folder_name, share_url, passcode, title, episode)
                    .await
            }
            "openlist" => {
                self.resolve_openlist_direct(&drive, share_url, title).await
            }
            _ => Err(format!(
                "{} 分享链接已匹配；当前自动免囤片直链原生支持 夸克 / UC / 阿里云盘 / 百度网盘 / 123云盘，其他网盘可一键复制或通过 OpenList 挂载直连",
                provider_cn_name(&prov)
            )),
        };
        if let Err(ref err_msg) = res {
            if err_msg.contains("未找到可播放视频")
                || err_msg.contains("分享已失效")
                || err_msg.contains("分享地址已失效")
                || err_msg.contains("已被取消")
                || err_msg.contains("分享校验失败")
                || err_msg.contains("已过期")
                || err_msg.contains("不存在")
                || err_msg.contains("提取码错误")
            {
                self.mark_share_dead(share_url);
            }
        }
        res
    }

    async fn resolve_openlist_direct(
        &self,
        drive: &CloudDriveAccount,
        share_url: &str,
        title: &str,
    ) -> Result<Value, String> {
        let base = drive.endpoint_url.trim().trim_end_matches('/');
        if base.is_empty() {
            return Err("请先配置 OpenList / AList 服务地址".to_string());
        }
        let trimmed = share_url.trim();
        let token = drive.credential.trim();

        // Extract an OpenList filesystem path if caller passed `/path/...` or `<endpoint>/d/<path>` / `<endpoint>/<path>`.
        let fs_path: Option<String> = if trimmed.starts_with('/') {
            Some(trimmed.to_string())
        } else if let (Ok(ep_url), Ok(sh_url)) = (reqwest::Url::parse(base), reqwest::Url::parse(trimmed)) {
            if ep_url.origin() == sh_url.origin() {
                let raw_path = sh_url.path();
                let stripped = raw_path
                    .strip_prefix("/d/")
                    .or_else(|| raw_path.strip_prefix("/p/"))
                    .map(|p| format!("/{p}"))
                    .unwrap_or_else(|| raw_path.to_string());
                Some(stripped)
            } else {
                None
            }
        } else {
            None
        };

        if let Some(path) = fs_path {
            let mut req = self
                .http
                .post(format!("{base}/api/fs/get"))
                .timeout(Duration::from_secs(8))
                .json(&json!({ "path": path, "password": "" }));
            if !token.is_empty() {
                req = req.header("Authorization", token);
            }
            if let Ok(resp) = req.send().await {
                if let Ok(v) = resp.json::<Value>().await {
                    if v.get("code").and_then(|c| c.as_i64()) == Some(200) {
                        if let Some(data) = v.get("data") {
                            let raw_url = data
                                .get("raw_url")
                                .and_then(|s| s.as_str())
                                .map(str::trim)
                                .filter(|s| !s.is_empty());
                            if let Some(direct) = raw_url {
                                let fname = data
                                    .get("name")
                                    .and_then(|s| s.as_str())
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or(title)
                                    .to_string();
                                let mut hdrs = serde_json::Map::new();
                                if let Some(hobj) = data.get("header").and_then(|h| h.as_object()) {
                                    for (k, hv) in hobj {
                                        if let Some(s) = hv.as_str() {
                                            hdrs.insert(k.clone(), json!(s));
                                        }
                                    }
                                } else if let Some(hstr) = data.get("header").and_then(|h| h.as_str()) {
                                    if let Ok(parsed_h) = serde_json::from_str::<serde_json::Map<String, Value>>(hstr) {
                                        for (k, hv) in parsed_h {
                                            if let Some(s) = hv.as_str() {
                                                hdrs.insert(k, json!(s));
                                            }
                                        }
                                    }
                                }
                                let (is_mkv, is_dv, _, is_ddp_or_mkv, browser_compat) = analyze_media_compat(&fname);
                                return Ok(json!({
                                    "ok": true,
                                    "provider": "openlist",
                                    "file_name": fname,
                                    "stream_url": direct,
                                    "raw_download_url": direct,
                                    "is_hls": direct.to_ascii_lowercase().contains(".m3u8"),
                                    "is_mkv": is_mkv,
                                    "is_dolby_vision": is_dv,
                                    "browser_compat": browser_compat,
                                    "needs_remux": !browser_compat,
                                    "needs_native_audio": !browser_compat && is_ddp_or_mkv,
                                    "headers": Value::Object(hdrs),
                                    "note": "OpenList 直链就绪"
                                }));
                            }
                        }
                    }
                }
            }
        }

        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            let mut hdrs = serde_json::Map::new();
            if !token.is_empty() && crate::media_security::same_http_origin(base, trimmed) {
                hdrs.insert("Authorization".into(), json!(token));
            }
            return Ok(json!({
                "ok": true,
                "provider": "openlist",
                "file_name": title,
                "stream_url": trimmed,
                "raw_download_url": trimmed,
                "is_hls": trimmed.to_ascii_lowercase().contains(".m3u8"),
                "headers": Value::Object(hdrs),
                "note": "OpenList 直链就绪"
            }));
        }
        Err("OpenList 无法解析该路径或分享链接，请确认 OpenList 地址、路径与 Token 正确".to_string())
    }

    async fn resolve_aliyun_temp_transfer(
        &self,
        drive: &CloudDriveAccount,
        temp_folder_name: &str,
        share_url: &str,
        passcode: &str,
        title: &str,
        episode: Option<u32>,
        ov: &CloudFileOverride,
    ) -> Result<Value, String> {
        let share_id = extract_share_segment(share_url)
            .ok_or_else(|| "无法从阿里云盘分享链接提取 share_id".to_string())?;
        let tok: Value = self
            .http
            .post("https://auth.alipan.com/v2/account/token")
            .json(&json!({
                "grant_type": "refresh_token",
                "refresh_token": drive.credential.trim()
            }))
            .send()
            .await
            .map_err(|e| format!("阿里云盘 Token 刷新失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("阿里云盘 Token 解析失败: {e}"))?;
        let access_token = tok
            .get("access_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "阿里云盘 Refresh Token 已失效，请重新获取".to_string())?
            .to_string();
        let default_drive_id = tok
            .get("default_drive_id")
            .or_else(|| tok.get("resource_drive_id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if default_drive_id.is_empty() {
            return Err("无法获取阿里云盘 drive_id".to_string());
        }
        let bearer = format!("Bearer {access_token}");

        let st_resp: Value = self
            .http
            .post("https://api.alipan.com/v2/share_link/get_share_token")
            .json(&json!({ "share_id": share_id, "share_pwd": passcode.trim() }))
            .send()
            .await
            .map_err(|e| format!("阿里云盘分享校验失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("分享令牌解析失败: {e}"))?;
        let share_token = st_resp
            .get("share_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "阿里云盘分享已失效或提取码错误".to_string())?
            .to_string();

        let list_dir = |parent_id: String| {
            let http = self.http.clone();
            let sid = share_id.clone();
            let st = share_token.clone();
            async move {
                let r: Value = http
                    .post("https://api.alipan.com/adrive/v2/file/list_by_share")
                    .header("x-share-token", st)
                    .json(&json!({
                        "share_id": sid,
                        "parent_file_id": parent_id,
                        "limit": 200,
                        "order_by": "name",
                        "order_direction": "ASC"
                    }))
                    .send()
                    .await
                    .ok()?
                    .json()
                    .await
                    .ok()?;
                r.get("items").and_then(|v| v.as_array()).cloned()
            }
        };

        let (share_file_id, file_name) = if let Some(fid) = ov.file_id.as_deref().filter(|s| !s.trim().is_empty()) {
            (
                fid.trim().to_string(),
                ov.file_name
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(title)
                    .to_string(),
            )
        } else {
            let mut videos: Vec<(String, Value)> = Vec::new();
            let mut dirs: Vec<String> = Vec::new();
            for f in list_dir("root".to_string()).await.unwrap_or_default() {
                let ftype = f.get("type").and_then(|v| v.as_str()).unwrap_or("");
                let name = f.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let mut normalized = f.clone();
                normalized["file_name"] = json!(name);
                if ftype == "folder" {
                    if let Some(fid) = f.get("file_id").and_then(|v| v.as_str()) {
                        dirs.push(fid.to_string());
                    }
                } else if is_playable_video_item(&normalized) {
                    videos.push(("root".to_string(), normalized));
                }
            }
            if videos.is_empty() {
                for dfid in dirs.into_iter().take(4) {
                    for f in list_dir(dfid.clone()).await.unwrap_or_default() {
                        let name = f.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        let mut normalized = f.clone();
                        normalized["file_name"] = json!(name);
                        if is_playable_video_item(&normalized) {
                            videos.push((dfid.clone(), normalized));
                        }
                    }
                    if !videos.is_empty() {
                        break;
                    }
                }
            }
            let (_, picked) = pick_best_video_for_episode(&videos, episode)
                .ok_or_else(|| "阿里云盘分享中未找到可播放视频".to_string())?;
            (
                picked.get("file_id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                picked.get("name").and_then(|v| v.as_str()).unwrap_or(title).to_string(),
            )
        };

        let mk_dir: Value = self
            .http
            .post("https://api.alipan.com/adrive/v2/file/createWithFolders")
            .header("Authorization", &bearer)
            .json(&json!({
                "drive_id": default_drive_id,
                "parent_file_id": "root",
                "name": temp_folder_name,
                "type": "folder",
                "check_name_mode": "refuse"
            }))
            .send()
            .await
            .map_err(|e| format!("创建阿里云盘临时目录失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("临时目录响应解析失败: {e}"))?;
        let temp_dir_id = mk_dir
            .get("file_id")
            .and_then(|v| v.as_str())
            .unwrap_or("root")
            .to_string();

        let copy_resp: Value = self
            .http
            .post("https://api.alipan.com/adrive/v3/batch")
            .header("Authorization", &bearer)
            .header("x-share-token", &share_token)
            .json(&json!({
                "resource": "file",
                "requests": [{
                    "id": "0",
                    "method": "POST",
                    "url": "/file/copy",
                    "headers": { "Content-Type": "application/json" },
                    "body": {
                        "file_id": share_file_id,
                        "share_id": share_id,
                        "auto_rename": true,
                        "to_parent_file_id": temp_dir_id,
                        "to_drive_id": default_drive_id
                    }
                }]
            }))
            .send()
            .await
            .map_err(|e| format!("阿里云盘临时转存失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("转存响应解析失败: {e}"))?;
        let saved_fid = copy_resp
            .pointer("/responses/0/body/file_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "阿里云盘临时转存失败（请检查空间或账号权限）".to_string())?
            .to_string();

        if let Ok(mut ledger) = self.temp_transfers.write() {
            ledger.push(TempTransferRecord {
                id: format!("tmp:{}", now_ms()),
                provider: "aliyun".to_string(),
                drive_id: drive.id.clone(),
                file_id: format!("{default_drive_id}|{saved_fid}"),
                title: file_name.clone(),
                created_at_ms: now_ms(),
            });
        }

        let dl_fut = self
            .http
            .post("https://api.alipan.com/v2/file/get_download_url")
            .header("Authorization", &bearer)
            .json(&json!({
                "drive_id": default_drive_id,
                "file_id": saved_fid,
                "expire_sec": 7200
            }))
            .send();
        let hls_fut = self
            .http
            .post("https://api.alipan.com/v2/file/get_video_preview_play_info")
            .header("Authorization", &bearer)
            .json(&json!({
                "drive_id": default_drive_id,
                "file_id": saved_fid,
                "category": "live_transcoding",
                "template_id": "",
                "get_subtitle_info": false
            }))
            .send();
        let (dl_res, hls_res) = tokio::join!(dl_fut, hls_fut);

        let direct_url = match dl_res {
            Ok(r) => r
                .json::<Value>()
                .await
                .ok()
                .and_then(|v| v.get("url").and_then(|u| u.as_str()).map(ToString::to_string)),
            Err(_) => None,
        };
        let mut hls_url: Option<String> = None;
        let mut hls_res_label = String::new();
        if let Ok(r) = hls_res {
            if let Ok(v) = r.json::<Value>().await {
                if let Some(tasks) = v
                    .pointer("/video_preview_play_info/live_transcoding_task_list")
                    .and_then(|x| x.as_array())
                {
                    let rank = |tid: &str| match tid {
                        "QHD" => 50,
                        "FHD" => 40,
                        "HD" => 30,
                        "SD" => 20,
                        _ => 10,
                    };
                    let mut best: Option<(i32, String, String)> = None;
                    for t in tasks {
                        let u = t.get("url").and_then(|x| x.as_str()).unwrap_or("").trim();
                        if u.is_empty() {
                            continue;
                        }
                        let tid = t.get("template_id").and_then(|x| x.as_str()).unwrap_or("FHD");
                        let sc = rank(tid);
                        if best.as_ref().map(|(b, _, _)| sc > *b).unwrap_or(true) {
                            best = Some((sc, tid.to_string(), u.to_string()));
                        }
                    }
                    if let Some((_, lbl, u)) = best {
                        hls_res_label = lbl;
                        hls_url = Some(u);
                    }
                }
            }
        }

        let audio_risk = is_audio_risk_filename(&file_name);
        let prefer_safe_hls = audio_risk || ov.client_mode.as_deref() == Some("mobile");
        let hls_is_m3u8 = hls_url
            .as_deref()
            .map(|u| {
                let l = u.to_ascii_lowercase();
                l.contains(".m3u8") || l.contains("m3u8")
            })
            .unwrap_or(false);
        let (chosen_url, is_hls, browser_compat) = if prefer_safe_hls && hls_url.is_some() {
            (hls_url.clone().unwrap(), hls_is_m3u8, true)
        } else if let Some(du) = direct_url.clone() {
            (du, false, false)
        } else if let Some(hu) = hls_url.clone() {
            (hu, hls_is_m3u8, true)
        } else {
            return Err("阿里云盘未返回有效直链".to_string());
        };
        let needs_native_audio = !browser_compat && !is_hls && audio_risk;

        Ok(json!({
            "ok": true,
            "provider": "aliyun",
            "file_name": file_name,
            "temp_file_id": saved_fid,
            "stream_url": chosen_url,
            "raw_download_url": direct_url,
            "hls_url": hls_url,
            "hls_resolution": hls_res_label,
            "is_hls": is_hls,
            "browser_compat": browser_compat,
            "needs_native_audio": needs_native_audio,
            "headers": {
                "Referer": "https://www.alipan.com/",
                "User-Agent": USER_AGENT
            },
            "auto_clean_scheduled": true
        }))
    }

    async fn resolve_baidu_temp_transfer(
        &self,
        drive: &CloudDriveAccount,
        temp_folder_name: &str,
        share_url: &str,
        passcode: &str,
        title: &str,
        episode: Option<u32>,
    ) -> Result<Value, String> {
        let surl_raw = extract_share_segment(share_url)
            .ok_or_else(|| "无法从百度网盘链接提取分享码".to_string())?;
        let surl = surl_raw.strip_prefix('1').unwrap_or(&surl_raw).to_string();
        let share_referer = format!("https://pan.baidu.com/s/1{surl}");
        let effective_pwd = if passcode.trim().is_empty() {
            extract_share_passcode_from_url(share_url).unwrap_or_default()
        } else {
            passcode.trim().to_string()
        };
        let cookie = drive.credential.trim().to_string();
        let mut combined_cookie = cookie.clone();

        if !effective_pwd.is_empty() {
            let verify_referer = format!("https://pan.baidu.com/share/init?surl={surl}");
            if let Ok(v_resp) = self
                .http
                .post(format!(
                    "https://pan.baidu.com/share/verify?surl={}&app_id=250528&web=1&channel=chunlei&clienttype=0",
                    urlencoding_simple(&surl)
                ))
                .header("User-Agent", USER_AGENT)
                .header("Cookie", &cookie)
                .header("Origin", "https://pan.baidu.com")
                .header("Referer", &verify_referer)
                .form(&[("pwd", effective_pwd.as_str()), ("vcode", ""), ("vcode_str", "")])
                .send()
                .await
            {
                let mut bdclnd_from_header: Option<String> = None;
                for hdr in v_resp.headers().get_all(reqwest::header::SET_COOKIE) {
                    if let Ok(raw_sc) = hdr.to_str() {
                        if let Some(val) = extract_cookie_value(raw_sc, "BDCLND") {
                            bdclnd_from_header = Some(val);
                            break;
                        }
                    }
                }
                let v_text = v_resp.text().await.unwrap_or_default();
                let mut bdclnd_from_json: Option<String> = None;
                if let Ok(vj) = serde_json::from_str::<Value>(&v_text) {
                    let errno = vj.get("errno").and_then(|v| v.as_i64()).unwrap_or(0);
                    if errno != 0 {
                        return Err(baidu_errno_message(errno, "校验提取码"));
                    }
                    bdclnd_from_json = vj
                        .get("randsk")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| normalize_baidu_bdclnd(s));
                }
                if let Some(bdclnd) = bdclnd_from_header.or(bdclnd_from_json) {
                    combined_cookie = upsert_cookie_pair(&cookie, "BDCLND", &bdclnd);
                }
            }
        }

        let list_text = self
            .http
            .get(format!(
                "https://pan.baidu.com/share/list?web=1&channel=chunlei&clienttype=0&root=1&shorturl={}&page=1&num=100",
                urlencoding_simple(&surl)
            ))
            .header("User-Agent", USER_AGENT)
            .header("Cookie", &combined_cookie)
            .header("Referer", &share_referer)
            .send()
            .await
            .map_err(|e| format!("拉取百度网盘分享目录失败: {e}"))?
            .text()
            .await
            .map_err(|e| format!("读取百度网盘分享目录响应失败: {e}"))?;
        let list_resp: Value = serde_json::from_str(&list_text)
            .map_err(|e| format!("百度网盘分享目录解析失败: {e}"))?;
        let list_errno = list_resp.get("errno").and_then(|v| v.as_i64()).unwrap_or(0);
        if list_errno != 0 {
            return Err(baidu_errno_message(list_errno, "读取分享目录"));
        }

        let shareid = list_resp
            .get("share_id")
            .or_else(|| list_resp.get("shareid"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let uk = list_resp
            .get("uk")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let mut videos: Vec<(String, Value)> = Vec::new();
        let mut current_dirs: Vec<String> = Vec::new();
        for f in list_resp.get("list").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
            let is_dir = f.get("isdir").and_then(|v| v.as_i64()).unwrap_or(0) == 1;
            let name = f.get("server_filename").and_then(|v| v.as_str()).unwrap_or("");
            let mut norm = f.clone();
            norm["file_name"] = json!(name);
            if is_dir {
                if let Some(path) = f.get("path").and_then(|v| v.as_str()) {
                    current_dirs.push(path.to_string());
                }
            } else if is_playable_video_item(&norm) {
                videos.push(("root".to_string(), norm));
            }
        }
        let needs_more_baidu = |vids: &[(String, Value)]| -> bool {
            if vids.is_empty() {
                return true;
            }
            match episode.filter(|&e| e > 0) {
                Some(ep) => !has_exact_episode_match(vids, ep),
                None => false,
            }
        };
        if needs_more_baidu(&videos) && shareid > 0 && uk > 0 {
            for _depth in 0..3 {
                if current_dirs.is_empty() || !needs_more_baidu(&videos) {
                    break;
                }
                let mut next_dirs: Vec<String> = Vec::new();
                for dir_path in current_dirs.into_iter().take(6) {
                    if let Ok(sr) = self
                        .http
                        .get(format!(
                            "https://pan.baidu.com/share/list?web=1&channel=chunlei&clienttype=0&shareid={}&uk={}&dir={}&page=1&num=100",
                            shareid,
                            uk,
                            urlencoding_simple(&dir_path)
                        ))
                        .header("User-Agent", USER_AGENT)
                        .header("Cookie", &combined_cookie)
                        .header("Referer", &share_referer)
                        .send()
                        .await
                    {
                        if let Ok(stxt) = sr.text().await {
                            if let Ok(sj) = serde_json::from_str::<Value>(&stxt) {
                                if sj.get("errno").and_then(|v| v.as_i64()).unwrap_or(0) != 0 {
                                    continue;
                                }
                                for f in sj.get("list").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
                                    let is_dir = f.get("isdir").and_then(|v| v.as_i64()).unwrap_or(0) == 1;
                                    let name = f.get("server_filename").and_then(|v| v.as_str()).unwrap_or("");
                                    let mut norm = f.clone();
                                    norm["file_name"] = json!(name);
                                    if is_dir {
                                        if let Some(path) = f.get("path").and_then(|v| v.as_str()) {
                                            next_dirs.push(path.to_string());
                                        }
                                    } else if is_playable_video_item(&norm) {
                                        videos.push((dir_path.clone(), norm));
                                    }
                                }
                            }
                        }
                    }
                    if !needs_more_baidu(&videos) {
                        break;
                    }
                }
                current_dirs = next_dirs;
            }
        }

        let (_, picked) = pick_best_video_for_episode(&videos, episode)
            .ok_or_else(|| "百度网盘分享中未发现可播视频（可能已失效或需要提取码）".to_string())?;
        let fs_id = picked.get("fs_id").and_then(|v| v.as_u64()).unwrap_or(0);
        let file_name = picked
            .get("server_filename")
            .and_then(|v| v.as_str())
            .unwrap_or(title)
            .to_string();
        if fs_id == 0 || shareid == 0 || uk == 0 {
            return Err("百度网盘分享缺少转存参数，请确认 Cookie 含 BDUSS 与 STOKEN".to_string());
        }

        // Fetch bdstoken so /api/create and /share/transfer pass Baidu's CSRF validation.
        let mut bdstoken: Option<String> = None;
        if let Ok(tok_resp) = self
            .http
            .get("https://pan.baidu.com/api/gettemplatevariable?fields=%5B%22bdstoken%22%5D")
            .header("User-Agent", USER_AGENT)
            .header("Cookie", &cookie)
            .header("Referer", "https://pan.baidu.com/disk/main")
            .send()
            .await
        {
            if let Ok(tok_txt) = tok_resp.text().await {
                if let Ok(tv) = serde_json::from_str::<Value>(&tok_txt) {
                    if let Some(tok) = tv
                        .pointer("/result/bdstoken")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        bdstoken = Some(tok.to_string());
                    }
                }
            }
        }
        let bds_qs = bdstoken
            .as_deref()
            .map(|t| format!("&bdstoken={}", urlencoding_simple(t)))
            .unwrap_or_default();

        let target_dir = format!("/{}", temp_folder_name.trim_matches('/'));
        let _ = self
            .http
            .post(format!(
                "https://pan.baidu.com/api/create?a=commit&channel=chunlei&web=1&clienttype=0{bds_qs}"
            ))
            .header("User-Agent", USER_AGENT)
            .header("Cookie", &cookie)
            .header("Referer", "https://pan.baidu.com/disk/main")
            .form(&[("path", target_dir.as_str()), ("isdir", "1"), ("block_list", "[]")])
            .send()
            .await;

        let tr_text = self
            .http
            .post(format!(
                "https://pan.baidu.com/share/transfer?shareid={shareid}&from={uk}&ondup=newcopy&async=0&channel=chunlei&web=1&clienttype=0{bds_qs}"
            ))
            .header("User-Agent", USER_AGENT)
            .header("Cookie", &combined_cookie)
            .header("Origin", "https://pan.baidu.com")
            .header("Referer", &share_referer)
            .form(&[
                ("fsidlist", format!("[{fs_id}]")),
                ("path", target_dir.clone()),
            ])
            .send()
            .await
            .map_err(|e| format!("百度网盘临时转存失败: {e}"))?
            .text()
            .await
            .map_err(|e| format!("读取百度网盘转存响应失败: {e}"))?;
        let tr_resp: Value = serde_json::from_str(&tr_text)
            .map_err(|e| format!("百度网盘转存响应解析失败: {e}"))?;
        let tr_errno = tr_resp.get("errno").and_then(|v| v.as_i64()).unwrap_or(0);
        if tr_errno != 0 {
            return Err(baidu_errno_message(tr_errno, "临时转存"));
        }

        let saved_path = tr_resp
            .pointer("/extra/list/0/to")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("{target_dir}/{file_name}"));
        let saved_fsid = tr_resp
            .pointer("/extra/list/0/to_fs_id")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);

        if let Ok(mut ledger) = self.temp_transfers.write() {
            ledger.push(TempTransferRecord {
                id: format!("tmp:{}", now_ms()),
                provider: "baidu".to_string(),
                drive_id: drive.id.clone(),
                file_id: saved_path.clone(),
                title: file_name.clone(),
                created_at_ms: now_ms(),
            });
        }

        let target_param = if saved_fsid > 0 {
            format!("[{saved_fsid}]")
        } else {
            urlencoding_simple(&json!([saved_path]).to_string())
        };
        let meta_url_1 = format!("https://pan.baidu.com/api/filemetas?dlink=1&target={target_param}");
        let mut dlink: Option<String> = None;
        if let Ok(mr) = self
            .http
            .get(&meta_url_1)
            .header("Cookie", &cookie)
            .header("User-Agent", "netdisk;P2SP;3.0.0.8")
            .header("Referer", "https://pan.baidu.com/disk/main")
            .send()
            .await
        {
            if let Ok(mtxt) = mr.text().await {
                if let Ok(mv) = serde_json::from_str::<Value>(&mtxt) {
                    dlink = mv
                        .pointer("/info/0/dlink")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                }
            }
        }
        if dlink.is_none() {
            let meta_url_2 = format!(
                "https://pan.baidu.com/api/filemetas?dlink=1&thumb=0&extra=0&target={target_param}"
            );
            let retry_txt = self
                .http
                .get(&meta_url_2)
                .header("Cookie", &cookie)
                .header("User-Agent", "netdisk;P2SP;3.0.0.8")
                .header("Referer", "https://pan.baidu.com/disk/main")
                .send()
                .await
                .map_err(|e| format!("获取百度网盘直链失败: {e}"))?
                .text()
                .await
                .map_err(|e| format!("读取百度网盘直链响应失败: {e}"))?;
            let meta_resp: Value = serde_json::from_str(&retry_txt)
                .map_err(|e| format!("百度网盘直链解析失败: {e}"))?;
            let meta_errno = meta_resp.get("errno").and_then(|v| v.as_i64()).unwrap_or(0);
            if meta_errno != 0 {
                return Err(baidu_errno_message(meta_errno, "获取直链"));
            }
            dlink = meta_resp
                .pointer("/info/0/dlink")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
        }
        let dlink = dlink
            .ok_or_else(|| "百度网盘未返回直链（请确认 Cookie 含有效 BDUSS/STOKEN 且空间充足）".to_string())?;

        let (is_mkv, is_dolby_vision, _is_hevc_10bit, is_ddp_or_mkv, browser_compat) =
            analyze_media_compat(&file_name);
        let needs_remux = !browser_compat;
        let needs_native_audio = !browser_compat && is_ddp_or_mkv;

        Ok(json!({
            "ok": true,
            "provider": "baidu",
            "file_name": file_name,
            "temp_file_id": saved_path,
            "stream_url": dlink,
            "raw_download_url": dlink,
            "is_hls": false,
            "is_mkv": is_mkv,
            "is_dolby_vision": is_dolby_vision,
            "browser_compat": browser_compat,
            "needs_remux": needs_remux,
            "needs_native_audio": needs_native_audio,
            "headers": {
                "Cookie": cookie,
                "User-Agent": "netdisk;P2SP;3.0.0.8",
                "Referer": "https://pan.baidu.com/"
            },
            "auto_clean_scheduled": true
        }))
    }

    async fn fetch_123pan_json(
        &self,
        origins: &[String],
        path_and_query: &str,
        post_body: Option<&Value>,
        drive: Option<&CloudDriveAccount>,
    ) -> Result<(String, Value), String> {
        let mut last_err = String::new();
        for origin in origins {
            let url = format!("{origin}{path_and_query}");
            let mut req = match post_body {
                Some(body) => self.http.post(&url).json(body),
                None => self.http.get(&url),
            }
            .header("User-Agent", USER_AGENT)
            .header("Origin", origin.as_str())
            .header("Referer", format!("{origin}/"));
            if let Some(d) = drive {
                if !d.credential.trim().is_empty() {
                    req = req.header("Authorization", format!("Bearer {}", d.credential.trim()));
                }
            }
            let resp = match req.send().await {
                Ok(r) => r,
                Err(e) => {
                    last_err = format!("{origin} 请求失败: {e}");
                    continue;
                }
            };
            let status = resp.status();
            let text = match resp.text().await {
                Ok(t) => t,
                Err(e) => {
                    last_err = format!("{origin} 读取响应失败: {e}");
                    continue;
                }
            };
            if !status.is_success() {
                let snippet: String = text.trim().chars().take(80).collect();
                last_err = format!("{origin} 返回 HTTP {} ({snippet})", status.as_u16());
                continue;
            }
            match serde_json::from_str::<Value>(&text) {
                Ok(val) => {
                    let code = val.get("code").and_then(|v| v.as_i64()).unwrap_or(0);
                    if code == 0 {
                        return Ok((origin.clone(), val));
                    }
                    let msg = val
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("接口返回异常");
                    // Valid JSON business error from a reachable 123Pan node: stop immediately
                    // instead of trying fallback domains that may mask it with HTTP 404 HTML.
                    return Err(pan123_business_error(code, msg));
                }
                Err(_) => {
                    let snippet: String = text.trim().chars().take(80).collect();
                    last_err = format!("{origin} 返回非 JSON 响应（可能域名变更或触发风控）: {snippet}");
                }
            }
        }
        Err(if last_err.is_empty() {
            "123 云盘所有节点均请求失败".to_string()
        } else {
            last_err
        })
    }

    async fn resolve_123pan_direct(
        &self,
        drive: Option<&CloudDriveAccount>,
        share_url: &str,
        passcode: &str,
        title: &str,
        episode: Option<u32>,
    ) -> Result<Value, String> {
        let share_key = extract_share_segment(share_url)
            .ok_or_else(|| "无法从 123 云盘链接提取分享码".to_string())?;
        let effective_pwd = if passcode.trim().is_empty() {
            extract_share_passcode_from_url(share_url).unwrap_or_default()
        } else {
            passcode.trim().to_string()
        };
        let origins = extract_123pan_candidate_origins(share_url);
        let root_path = format!(
            "/b/api/share/get?limit=100&next=1&orderBy=file_name&orderDirection=asc&shareKey={}&SharePwd={}&ParentFileId=0&Page=1",
            urlencoding_simple(&share_key),
            urlencoding_simple(&effective_pwd),
        );
        let (working_origin, list_resp) = self
            .fetch_123pan_json(&origins, &root_path, None, drive)
            .await
            .map_err(|e| format!("拉取 123 云盘目录失败: {e}"))?;

        let mut videos: Vec<(String, Value)> = Vec::new();
        let mut current_folders: Vec<u64> = Vec::new();
        for f in list_resp
            .pointer("/data/InfoList")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
        {
            let is_folder = f.get("Type").and_then(|v| v.as_i64()).unwrap_or(0) == 1;
            let name = f.get("FileName").and_then(|v| v.as_str()).unwrap_or("");
            let mut norm = f.clone();
            norm["file_name"] = json!(name);
            norm["size"] = f.get("Size").cloned().unwrap_or(json!(0));
            if is_folder {
                if let Some(fid) = f.get("FileId").and_then(|v| v.as_u64()) {
                    current_folders.push(fid);
                }
            } else if is_playable_video_item(&norm) {
                videos.push(("0".to_string(), norm));
            }
        }

        let needs_more_123 = |vids: &[(String, Value)]| -> bool {
            if vids.is_empty() {
                return true;
            }
            match episode.filter(|&e| e > 0) {
                Some(ep) => !has_exact_episode_match(vids, ep),
                None => false,
            }
        };
        if needs_more_123(&videos) {
            let sub_origins = vec![working_origin.clone()];
            for _depth in 0..2 {
                if current_folders.is_empty() || !needs_more_123(&videos) {
                    break;
                }
                let mut next_folders: Vec<u64> = Vec::new();
                for parent_fid in current_folders.into_iter().take(6) {
                    let sub_path = format!(
                        "/b/api/share/get?limit=100&next=1&orderBy=file_name&orderDirection=asc&shareKey={}&SharePwd={}&ParentFileId={}&Page=1",
                        urlencoding_simple(&share_key),
                        urlencoding_simple(&effective_pwd),
                        parent_fid,
                    );
                    if let Ok((_, sub_resp)) =
                        self.fetch_123pan_json(&sub_origins, &sub_path, None, drive).await
                    {
                        for f in sub_resp
                            .pointer("/data/InfoList")
                            .and_then(|v| v.as_array())
                            .cloned()
                            .unwrap_or_default()
                        {
                            let is_folder = f.get("Type").and_then(|v| v.as_i64()).unwrap_or(0) == 1;
                            let name = f.get("FileName").and_then(|v| v.as_str()).unwrap_or("");
                            let mut norm = f.clone();
                            norm["file_name"] = json!(name);
                            norm["size"] = f.get("Size").cloned().unwrap_or(json!(0));
                            if is_folder {
                                if let Some(fid) = f.get("FileId").and_then(|v| v.as_u64()) {
                                    next_folders.push(fid);
                                }
                            } else if is_playable_video_item(&norm) {
                                videos.push((parent_fid.to_string(), norm));
                            }
                        }
                    }
                    if !needs_more_123(&videos) {
                        break;
                    }
                }
                current_folders = next_folders;
            }
        }

        let (_, picked) = pick_best_video_for_episode(&videos, episode)
            .ok_or_else(|| "123 云盘该分享暂未发现可播放视频文件（可能已失效、需提取码或为压缩包）".to_string())?;
        let file_id = picked.get("FileId").and_then(|v| v.as_u64()).unwrap_or(0);
        let s3_key = picked
            .get("S3KeyFlag")
            .or_else(|| picked.get("S3keyFlag"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let etag = picked.get("Etag").and_then(|v| v.as_str()).unwrap_or("");
        let size = picked.get("Size").and_then(|v| v.as_u64()).unwrap_or(0);
        let file_name = picked.get("FileName").and_then(|v| v.as_str()).unwrap_or(title).to_string();

        let dl_origins = {
            let mut list = vec![working_origin.clone()];
            for o in &origins {
                if !list.contains(o) {
                    list.push(o.clone());
                }
            }
            list
        };
        let dl_body = json!({
            "ShareKey": share_key,
            "FileID": file_id,
            "S3keyFlag": s3_key,
            "Size": size,
            "Etag": etag
        });
        let (dl_origin, dl_resp) = self
            .fetch_123pan_json(&dl_origins, "/b/api/share/download/info", Some(&dl_body), drive)
            .await
            .map_err(|e| format!("获取 123 云盘直链失败: {e}"))?;
        let raw_dl_url = dl_resp
            .pointer("/data/DownloadURL")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "123 云盘未返回直链（大文件可能需要登录 Token 或限流）".to_string())?;
        let direct_url = decode_123pan_download_url(raw_dl_url);
        let (is_mkv, is_dolby_vision, _is_hevc_10bit, is_ddp_or_mkv, browser_compat) =
            analyze_media_compat(&file_name);
        let needs_remux = !browser_compat;
        let needs_native_audio = !browser_compat && is_ddp_or_mkv;

        Ok(json!({
            "ok": true,
            "provider": "123",
            "file_name": file_name,
            "stream_url": direct_url,
            "raw_download_url": direct_url,
            "is_hls": false,
            "is_mkv": is_mkv,
            "is_dolby_vision": is_dolby_vision,
            "browser_compat": browser_compat,
            "needs_remux": needs_remux,
            "needs_native_audio": needs_native_audio,
            "headers": {
                "Referer": format!("{dl_origin}/"),
                "User-Agent": USER_AGENT
            },
            "auto_clean_scheduled": false
        }))
    }

    pub(super) async fn fetch_quark_uc_share_dir(
        &self,
        api_base: &str,
        origin: &str,
        referer: &str,
        cookie: &str,
        pwd_id: &str,
        stoken: &str,
        pdir_fid: &str,
    ) -> Result<Vec<Value>, String> {
        let mut all_items = Vec::new();
        for page in 1..=2 {
            let detail_resp: Value = self
                .http
                .get(format!(
                    "{api_base}/share/sharepage/detail?pr=ucpro&fr=pc&pwd_id={}&stoken={}&pdir_fid={}&force=0&_page={page}&_size=200&_sort=file_type:asc,file_name:asc",
                    urlencoding_simple(pwd_id),
                    urlencoding_simple(stoken),
                    urlencoding_simple(pdir_fid),
                ))
                .header("Cookie", cookie)
                .header("Origin", origin)
                .header("Referer", referer)
                .timeout(Duration::from_secs(4))
                .send()
                .await
                .map_err(|e| format!("拉取分享目录失败: {e}"))?
                .json()
                .await
                .map_err(|e| format!("分享目录解析失败: {e}"))?;
            let list = detail_resp
                .pointer("/data/list")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let got = list.len();
            all_items.extend(list);
            if got < 200 {
                break;
            }
        }
        Ok(all_items)
    }

    async fn resolve_quark_uc_temp_transfer(
        &self,
        drive: &CloudDriveAccount,
        temp_folder_name: &str,
        share_url: &str,
        passcode: &str,
        title: &str,
        episode: Option<u32>,
        ov: &CloudFileOverride,
    ) -> Result<Value, String> {
        let is_uc = drive.provider == "uc";
        let api_base = if is_uc {
            "https://pc-api.uc.cn/1/clouddrive"
        } else {
            "https://drive-pc.quark.cn/1/clouddrive"
        };
        let origin = if is_uc { "https://drive.uc.cn" } else { "https://pan.quark.cn" };
        let referer = format!("{origin}/");
        let pwd_id = extract_quark_uc_pwd_id(share_url)
            .ok_or_else(|| "无法从分享链接提取 pwd_id，请确认是有效的夸克/UC 分享链接".to_string())?;

        // Step 1: Exchange share pwd_id + passcode for stoken
        let token_resp: Value = self
            .http
            .post(format!("{api_base}/share/sharepage/token?pr=ucpro&fr=pc"))
            .header("Cookie", &drive.credential)
            .header("Origin", origin)
            .header("Referer", &referer)
            .json(&json!({ "pwd_id": pwd_id, "passcode": passcode.trim() }))
            .send()
            .await
            .map_err(|e| format!("获取分享令牌失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("分享令牌响应解析失败: {e}"))?;
        let stoken = token_resp
            .pointer("/data/stoken")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                let msg = token_resp.get("message").and_then(|v| v.as_str()).unwrap_or("分享已失效或提取码错误");
                format!("分享校验失败: {msg}")
            })?
            .to_string();

        // Step 2: When user selected a specific file from the Cloud Directory Browser, fetch its parent folder ONCE
        // with the fresh `stoken` so `share_fid_token` always passes Quark/UC's cryptographic token validation!
        let (parent_dir_fid, share_fid, share_fid_token, file_name, episodes_found) =
            if let Some(ov_fid) = ov.file_id.as_deref().filter(|s| !s.trim().is_empty()) {
                let pdir = ov
                    .parent_dir_fid
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("0")
                    .to_string();
                let dir_items = self
                    .fetch_quark_uc_share_dir(api_base, origin, &referer, &drive.credential, &pwd_id, &stoken, &pdir)
                    .await
                    .unwrap_or_default();
                let fresh_item = dir_items
                    .iter()
                    .find(|f| f.get("fid").and_then(|v| v.as_str()) == Some(ov_fid.trim()));
                let fresh_token = fresh_item
                    .and_then(|f| f.get("share_fid_token").and_then(|v| v.as_str()))
                    .map(ToString::to_string)
                    .unwrap_or_else(|| ov.file_token.clone().unwrap_or_default());
                let resolved_name = fresh_item
                    .and_then(|f| f.get("file_name").and_then(|v| v.as_str()))
                    .map(ToString::to_string)
                    .or_else(|| ov.file_name.as_deref().filter(|s| !s.trim().is_empty()).map(ToString::to_string))
                    .unwrap_or_else(|| title.to_string());
                (pdir, ov_fid.trim().to_string(), fresh_token, resolved_name, dir_items.len().max(1))
            } else {
                // Recursively inspect root + up to 3 subfolder levels with a bounded 3.8s scan budget so giant mega-shares never stall playback!
                let scan_started = Instant::now();
                let scan_budget = Duration::from_millis(3800);
                let mut videos: Vec<(String, Value)> = Vec::new();
                let mut dirs_l1: Vec<(String, String)> = Vec::new();
                let root_items = self
                    .fetch_quark_uc_share_dir(api_base, origin, &referer, &drive.credential, &pwd_id, &stoken, "0")
                    .await?;
                for f in root_items {
                    if is_playable_video_item(&f) {
                        videos.push(("0".to_string(), f));
                    } else if is_dir_item(&f) {
                        if let Some(fid) = f.get("fid").and_then(|v| v.as_str()) {
                            let name = f.get("file_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            dirs_l1.push((fid.to_string(), name));
                        }
                    }
                }
                let sort_dirs_priority = |dirs: &mut Vec<(String, String)>| {
                    dirs.sort_by_key(|(_, name)| {
                        let low = name.to_ascii_lowercase();
                        if low.contains("剧场") || low.contains("合集") || low.contains("彩蛋") || low.contains("花絮") || low.contains("特辑") || low.contains("pv") || low.contains("ova") {
                            2u8
                        } else if low.contains("4k") || low.contains("2160") || low.contains("正片") || low.contains("臻彩") {
                            0u8
                        } else {
                            1u8
                        }
                    });
                };
                let done_scanning = |vids: &[(String, Value)]| -> bool {
                    if !vids.is_empty() && scan_started.elapsed() >= scan_budget {
                        return true;
                    }
                    if vids.is_empty() {
                        return false;
                    }
                    match episode.filter(|&e| e > 0) {
                        Some(ep) => has_exact_episode_match(vids, ep),
                        None => true,
                    }
                };
                if !done_scanning(&videos) {
                    sort_dirs_priority(&mut dirs_l1);
                    let mut dirs_l2: Vec<(String, String)> = Vec::new();
                    for (dir_fid, _) in dirs_l1.into_iter().take(6) {
                        if scan_started.elapsed() >= scan_budget && !videos.is_empty() {
                            break;
                        }
                        if let Ok(sub) = self
                            .fetch_quark_uc_share_dir(api_base, origin, &referer, &drive.credential, &pwd_id, &stoken, &dir_fid)
                            .await
                        {
                            for f in sub {
                                if is_playable_video_item(&f) {
                                    videos.push((dir_fid.clone(), f));
                                } else if is_dir_item(&f) {
                                    if let Some(fid) = f.get("fid").and_then(|v| v.as_str()) {
                                        let name = f.get("file_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                        dirs_l2.push((fid.to_string(), name));
                                    }
                                }
                            }
                        }
                        if done_scanning(&videos) {
                            break;
                        }
                    }
                    if !done_scanning(&videos) {
                        sort_dirs_priority(&mut dirs_l2);
                        let mut dirs_l3: Vec<(String, String)> = Vec::new();
                        for (dir_fid, _) in dirs_l2.into_iter().take(5) {
                            if scan_started.elapsed() >= scan_budget && !videos.is_empty() {
                                break;
                            }
                            if let Ok(sub) = self
                                .fetch_quark_uc_share_dir(api_base, origin, &referer, &drive.credential, &pwd_id, &stoken, &dir_fid)
                                .await
                            {
                                for f in sub {
                                    if is_playable_video_item(&f) {
                                        videos.push((dir_fid.clone(), f));
                                    } else if is_dir_item(&f) {
                                        if let Some(fid) = f.get("fid").and_then(|v| v.as_str()) {
                                            let name = f.get("file_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                            dirs_l3.push((fid.to_string(), name));
                                        }
                                    }
                                }
                            }
                            if done_scanning(&videos) {
                                break;
                            }
                        }
                        if !done_scanning(&videos) {
                            sort_dirs_priority(&mut dirs_l3);
                            for (dir_fid, _) in dirs_l3.into_iter().take(4) {
                                if scan_started.elapsed() >= scan_budget && !videos.is_empty() {
                                    break;
                                }
                                if let Ok(sub) = self
                                    .fetch_quark_uc_share_dir(api_base, origin, &referer, &drive.credential, &pwd_id, &stoken, &dir_fid)
                                    .await
                                {
                                    for f in sub {
                                        if is_playable_video_item(&f) {
                                            videos.push((dir_fid.clone(), f));
                                        }
                                    }
                                }
                                if done_scanning(&videos) {
                                    break;
                                }
                            }
                        }
                    }
                }

                let (pdir, video_item) = pick_best_video_for_episode(&videos, episode)
                    .ok_or_else(|| "该网盘分享中未找到可播放视频文件（可能为压缩包或空目录）".to_string())?;
                (
                    pdir.to_string(),
                    video_item.get("fid").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    video_item
                        .get("share_fid_token")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    video_item
                        .get("file_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or(title)
                        .to_string(),
                    videos.len(),
                )
            };
        if share_fid.is_empty() {
            return Err("分享文件缺少 fid".to_string());
        }

        // Step 3: Ensure temporary folder exists in user's empty drive
        let temp_dir_fid = self
            .ensure_quark_uc_temp_folder(api_base, origin, &referer, &drive.credential, temp_folder_name)
            .await?;

        // Step 3.5: Pre-prune old temp files in `Biro临时直链` when >= 3 exist (keeping the 1 most recent)
        // so free 10GB accounts don't silently fail with quota full!
        if let Ok(list_r) = self
            .http
            .get(format!(
                "{api_base}/file/sort?pr=ucpro&fr=pc&pdir_fid={temp_dir_fid}&_page=1&_size=100&_sort=file_type:asc,updated_at:desc"
            ))
            .header("Cookie", &drive.credential)
            .header("Origin", origin)
            .header("Referer", &referer)
            .timeout(Duration::from_millis(2000))
            .send()
            .await
        {
            if let Ok(lv) = list_r.json::<Value>().await {
                if let Some(items) = lv.pointer("/data/list").and_then(|v| v.as_array()) {
                    if items.len() >= 3 {
                        let mut dated: Vec<(u64, String)> = items
                            .iter()
                            .filter_map(|it| {
                                let fid = it.get("fid").and_then(|v| v.as_str())?.trim();
                                if fid.is_empty() {
                                    return None;
                                }
                                let ts = it
                                    .get("updated_at")
                                    .or_else(|| it.get("l_updated_at"))
                                    .or_else(|| it.get("created_at"))
                                    .and_then(|v| v.as_u64())
                                    .unwrap_or(0);
                                Some((ts, fid.to_string()))
                            })
                            .collect();
                        if dated.len() >= 3 {
                            dated.sort_by_key(|(ts, _)| *ts);
                            let remove_count = dated.len().saturating_sub(1);
                            let oldest_fids: Vec<String> = dated
                                .into_iter()
                                .take(remove_count)
                                .map(|(_, fid)| fid)
                                .collect();
                            if !oldest_fids.is_empty() {
                                let http_cl = self.http.clone();
                                let del_url = format!("{api_base}/file/delete?pr=ucpro&fr=pc");
                                let cred = drive.credential.clone();
                                let orig = origin.to_string();
                                let refr = referer.clone();
                                // Non-blocking background prune so playback startup is never stalled by old-file cleanup.
                                tokio::spawn(async move {
                                    let _ = http_cl
                                        .post(&del_url)
                                        .header("Cookie", &cred)
                                        .header("Origin", &orig)
                                        .header("Referer", &refr)
                                        .json(&json!({
                                            "action_type": 2,
                                            "filelist": oldest_fids,
                                            "exclude_fids": []
                                        }))
                                        .timeout(Duration::from_secs(5))
                                        .send()
                                        .await;
                                });
                            }
                        }
                    }
                }
            }
        }

        // Step 4: Save file into temporary folder
        let save_resp: Value = self
            .http
            .post(format!("{api_base}/share/sharepage/save?pr=ucpro&fr=pc"))
            .header("Cookie", &drive.credential)
            .header("Origin", origin)
            .header("Referer", &referer)
            .json(&json!({
                "fid_list": [share_fid],
                "fid_token_list": [share_fid_token],
                "to_pdir_fid": temp_dir_fid,
                "pwd_id": pwd_id,
                "stoken": stoken,
                "pdir_fid": parent_dir_fid,
                "scene": "link"
            }))
            .send()
            .await
            .map_err(|e| format!("临时转存失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("临时转存响应解析失败: {e}"))?;

        if save_resp.get("code").and_then(|c| c.as_i64()).unwrap_or(0) != 0 {
            let msg = save_resp.get("message").and_then(|v| v.as_str()).unwrap_or("网盘拒绝转存（请检查 Cookie 登录态或空间容量）");
            return Err(format!("临时转存失败: {msg}"));
        }

        let task_id = save_resp
            .pointer("/data/task_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        // Poll save task up to 10 times (4s total) to get newly saved file fid
        let mut saved_fid = save_resp
            .pointer("/data/save_as/save_as_top_fids/0")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if saved_fid.is_empty() && !task_id.is_empty() {
            for retry in 0..10 {
                tokio::time::sleep(Duration::from_millis(400)).await;
                if let Ok(t_resp) = self
                    .http
                    .get(format!("{api_base}/task?pr=ucpro&fr=pc&task_id={task_id}&retry_index={retry}"))
                    .header("Cookie", &drive.credential)
                    .header("Origin", origin)
                    .header("Referer", &referer)
                    .send()
                    .await
                {
                    if let Ok(tv) = t_resp.json::<Value>().await {
                        if let Some(fid) = tv
                            .pointer("/data/save_as/save_as_top_fids/0")
                            .and_then(|v| v.as_str())
                        {
                            saved_fid = fid.to_string();
                            break;
                        }
                        if tv.pointer("/data/status").and_then(|v| v.as_i64()) == Some(3) {
                            let emsg = tv.pointer("/data/message").and_then(|v| v.as_str()).unwrap_or("网盘容量不足或单日转存受限");
                            return Err(format!("临时转存失败: {emsg}"));
                        }
                    }
                }
            }
        }
        if saved_fid.is_empty() {
            return Err("网盘临时转存等待超时，请确认网盘 Cookie 有效且容量充足".to_string());
        }

        // Record temp transfer for automatic cleanup when playback ends!
        if let Ok(mut ledger) = self.temp_transfers.write() {
            ledger.push(TempTransferRecord {
                id: format!("tmp:{}", now_ms()),
                provider: drive.provider.clone(),
                drive_id: drive.id.clone(),
                file_id: saved_fid.clone(),
                title: file_name.clone(),
                created_at_ms: now_ms(),
            });
        }

        let (is_mkv, is_dolby_vision, _is_hevc_10bit, is_ddp_or_mkv, direct_browser_compat) =
            analyze_media_compat(&file_name);
        let is_browser_risky = !direct_browser_compat;
        let is_desktop = ov.client_mode.as_deref() == Some("desktop");
        // Quark v2/play defaults to fmp4 whenever fmp4 is included in supports; request pure m3u8
        // first for web/mobile or browser-risky files, then fall back to fmp4,m3u8 if empty.
        let request_m3u8_first = !is_desktop || is_browser_risky;
        let prefer_m3u8_entry = !is_desktop && is_browser_risky;
        let v2_supports = if request_m3u8_first { "m3u8" } else { "fmp4,m3u8" };

        // Step 5: Concurrently fetch BOTH raw lossless download URL (using QUARK_PC_UA to bypass 100MB web limit!)
        // AND browser-safe 4K HLS v2/play stream!
        let dl_fut = self
            .http
            .post(format!("{api_base}/file/download?pr=ucpro&fr=pc"))
            .header("User-Agent", QUARK_PC_UA)
            .header("Cookie", &drive.credential)
            .header("Origin", origin)
            .header("Referer", &referer)
            .json(&json!({ "fids": [saved_fid] }))
            .send();

        let hls_fut = self
            .http
            .post(format!("{api_base}/file/v2/play?pr=ucpro&fr=pc"))
            .header("User-Agent", QUARK_PC_UA)
            .header("Cookie", &drive.credential)
            .header("Origin", origin)
            .header("Referer", &referer)
            .json(&json!({
                "fid": saved_fid,
                "resolutions": "normal,low,high,super,2k,4k",
                "supports": v2_supports
            }))
            .send();

        let (dl_res, hls_res) = tokio::join!(dl_fut, hls_fut);

        let mut direct_url: Option<String> = None;
        let mut dl_err_msg = String::new();
        if let Ok(r) = dl_res {
            if let Ok(v) = r.json::<Value>().await {
                if let Some(u) = v.pointer("/data/0/download_url").and_then(|s| s.as_str()).filter(|s| !s.is_empty()) {
                    direct_url = Some(u.to_string());
                } else if let Some(m) = v.get("message").and_then(|s| s.as_str()) {
                    dl_err_msg = m.to_string();
                }
            }
        }

        let mut hls_url: Option<String> = None;
        let mut hls_res_label = String::new();
        let mut hls_is_m3u8 = false;
        let mut hls_is_browser_compat = false;
        if let Ok(r) = hls_res {
            if let Ok(v) = r.json::<Value>().await {
                if let Some(list) = v.pointer("/data/video_list").and_then(|x| x.as_array()) {
                    if let Some((rlbl, u, is_m3u8, is_compat)) =
                        select_best_quark_v2_play_stream_detailed(
                            list,
                            prefer_m3u8_entry || request_m3u8_first,
                        )
                    {
                        hls_res_label = rlbl;
                        hls_url = Some(u);
                        hls_is_m3u8 = is_m3u8;
                        hls_is_browser_compat = is_compat;
                    }
                }
            }
        }
        if hls_url.is_none() && request_m3u8_first {
            if let Ok(r) = self
                .http
                .post(format!("{api_base}/file/v2/play?pr=ucpro&fr=pc"))
                .header("User-Agent", QUARK_PC_UA)
                .header("Cookie", &drive.credential)
                .header("Origin", origin)
                .header("Referer", &referer)
                .json(&json!({
                    "fid": saved_fid,
                    "resolutions": "normal,low,high,super,2k,4k",
                    "supports": "fmp4,m3u8"
                }))
                .send()
                .await
            {
                if let Ok(v) = r.json::<Value>().await {
                    if let Some(list) = v.pointer("/data/video_list").and_then(|x| x.as_array()) {
                        if let Some((rlbl, u, is_m3u8, is_compat)) =
                            select_best_quark_v2_play_stream_detailed(list, true)
                        {
                            hls_res_label = rlbl;
                            hls_url = Some(u);
                            hls_is_m3u8 = is_m3u8;
                            hls_is_browser_compat = is_compat;
                        }
                    }
                }
            }
        }

        let prefer_safe_hls =
            !is_desktop && (is_browser_risky || ov.client_mode.as_deref() == Some("mobile"));
        let v2_browser_compat = hls_is_m3u8 || hls_is_browser_compat;

        let (chosen_url, is_hls, browser_compat) = if prefer_safe_hls && hls_url.is_some() {
            (hls_url.clone().unwrap(), hls_is_m3u8, v2_browser_compat)
        } else if let Some(du) = direct_url.clone() {
            (du, false, direct_browser_compat)
        } else if let Some(hu) = hls_url.clone() {
            (hu, hls_is_m3u8, v2_browser_compat)
        } else {
            return Err(if dl_err_msg.is_empty() {
                "获取网盘播放直链失败（Cookie 可能已过期，请重新复制网盘 Cookie）".to_string()
            } else {
                format!("获取网盘播放直链失败: {dl_err_msg}")
            });
        };
        let needs_native_audio = !browser_compat && !is_hls && is_ddp_or_mkv;
        let needs_remux = !browser_compat && !is_hls;

        Ok(json!({
            "ok": true,
            "provider": drive.provider,
            "file_name": file_name,
            "temp_file_id": saved_fid,
            "stream_url": chosen_url,
            "raw_download_url": direct_url,
            "hls_url": hls_url,
            "hls_is_m3u8": hls_is_m3u8,
            "hls_resolution": hls_res_label,
            "is_hls": is_hls,
            "is_mkv": is_mkv,
            "browser_compat": browser_compat,
            "is_dolby_vision": is_dolby_vision,
            "needs_remux": needs_remux,
            "needs_native_audio": needs_native_audio,
            "episodes_found": episodes_found,
            "headers": {
                "Cookie": drive.credential,
                "Origin": origin,
                "Referer": referer,
                "User-Agent": QUARK_PC_UA
            },
            "auto_clean_scheduled": true
        }))
    }

    async fn ensure_quark_uc_temp_folder(
        &self,
        api_base: &str,
        origin: &str,
        referer: &str,
        cookie: &str,
        folder_name: &str,
    ) -> Result<String, String> {
        let list_resp: Value = self
            .http
            .get(format!("{api_base}/file/sort?pr=ucpro&fr=pc&pdir_fid=0&_page=1&_size=100"))
            .header("Cookie", cookie)
            .header("Origin", origin)
            .header("Referer", referer)
            .send()
            .await
            .map_err(|e| format!("读取网盘根目录失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("根目录响应解析失败: {e}"))?;

        if list_resp.get("code").and_then(|c| c.as_i64()).unwrap_or(0) != 0 {
            let msg = list_resp.get("message").and_then(|v| v.as_str()).unwrap_or("网盘 Cookie 无效或已过期");
            return Err(format!("读取网盘失败: {msg}"));
        }

        if let Some(items) = list_resp.pointer("/data/list").and_then(|v| v.as_array()) {
            for it in items {
                let is_dir = it.get("dir").and_then(|v| v.as_bool()).unwrap_or(false);
                let name = it.get("file_name").and_then(|v| v.as_str()).unwrap_or("");
                if is_dir && name == folder_name {
                    if let Some(fid) = it.get("fid").and_then(|v| v.as_str()) {
                        return Ok(fid.to_string());
                    }
                }
            }
        }

        let mk_resp: Value = self
            .http
            .post(format!("{api_base}/file?pr=ucpro&fr=pc"))
            .header("Cookie", cookie)
            .header("Origin", origin)
            .header("Referer", referer)
            .json(&json!({
                "pdir_fid": "0",
                "file_name": folder_name,
                "dir_path": "",
                "dir_init_lock": false
            }))
            .send()
            .await
            .map_err(|e| format!("创建临时目录失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("创建目录响应解析失败: {e}"))?;

        mk_resp
            .pointer("/data/fid")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .ok_or_else(|| "无法创建网盘临时目录（请检查 Cookie 是否有效）".to_string())
    }

    /// Deletes all tracked temporary cloud drive files so the user's empty drive never fills up.
    pub async fn cleanup_temp_transfers(&self) -> Value {
        let records: Vec<TempTransferRecord> = {
            let Ok(mut ledger) = self.temp_transfers.write() else {
                return json!({ "ok": false, "cleaned": 0 });
            };
            std::mem::take(&mut *ledger)
        };
        let cfg = self.snapshot().pansou;
        let mut cleaned = 0usize;
        let mut failed = 0usize;

        for rec in records {
            let Some(drive) = cfg.drives.iter().find(|d| d.id == rec.drive_id) else {
                continue;
            };
            let ok = if drive.provider == "aliyun" {
                let mut parts = rec.file_id.splitn(2, '|');
                let did = parts.next().unwrap_or("");
                let fid = parts.next().unwrap_or("");
                if let Ok(tok_r) = self
                    .http
                    .post("https://auth.alipan.com/v2/account/token")
                    .json(&json!({ "grant_type": "refresh_token", "refresh_token": drive.credential.trim() }))
                    .send()
                    .await
                {
                    if let Ok(tv) = tok_r.json::<Value>().await {
                        if let Some(at) = tv.get("access_token").and_then(|v| v.as_str()) {
                            self.http
                                .post("https://api.alipan.com/v2/recyclebin/trash")
                                .header("Authorization", format!("Bearer {at}"))
                                .json(&json!({ "drive_id": did, "file_id": fid }))
                                .send()
                                .await
                                .map(|r| r.status().is_success())
                                .unwrap_or(false)
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                }
            } else if drive.provider == "baidu" {
                self.http
                    .post("https://pan.baidu.com/api/filemanager?opera=delete&async=0&channel=chunlei&web=1&clienttype=0")
                    .header("Cookie", &drive.credential)
                    .header("Referer", "https://pan.baidu.com/disk/main")
                    .form(&[("filelist", json!([rec.file_id]).to_string())])
                    .send()
                    .await
                    .map(|r| r.status().is_success())
                    .unwrap_or(false)
            } else {
                let is_uc = drive.provider == "uc";
                let api_base = if is_uc {
                    "https://pc-api.uc.cn/1/clouddrive"
                } else {
                    "https://drive-pc.quark.cn/1/clouddrive"
                };
                let referer = if is_uc {
                    "https://drive.uc.cn/"
                } else {
                    "https://pan.quark.cn/"
                };
                self.http
                    .post(format!("{api_base}/file/delete?pr=ucpro&fr=pc"))
                    .header("Cookie", &drive.credential)
                    .header("Referer", referer)
                    .json(&json!({
                        "action_type": 2,
                        "filelist": [rec.file_id],
                        "exclude_fids": []
                    }))
                    .send()
                    .await
                    .map(|r| r.status().is_success())
                    .unwrap_or(false)
            };
            if ok {
                cleaned += 1;
            } else {
                failed += 1;
            }
        }
        json!({ "ok": true, "cleaned": cleaned, "failed": failed })
    }

}
