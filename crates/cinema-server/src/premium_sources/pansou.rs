use super::*;

impl PremiumHubManager {
    // ======================== Route A: PanSou Search & Quark/UC Temp Transfer ========================

    pub(super) async fn fetch_pansou_once(&self, base: &str, kw: &str, api_token: &str) -> Result<Value, String> {
        let get_url = format!("{base}/api/search?kw={}&res=merge", urlencoding_simple(kw));
        let auth_header = if api_token.trim().is_empty() {
            None
        } else if api_token.trim().to_ascii_lowercase().starts_with("bearer ") {
            Some(api_token.trim().to_string())
        } else {
            Some(format!("Bearer {}", api_token.trim()))
        };
        let mut last_err = String::new();
        for attempt in 0..2 {
            // Cold TG-channel searches on public PanSou take 10–18s; allow 22s per attempt with clean connection
            let mut req = if attempt == 0 {
                self.http
                    .get(&get_url)
                    .header("Accept", "application/json")
                    .header("Connection", "close")
                    .timeout(Duration::from_secs(22))
            } else {
                self.http
                    .post(format!("{base}/api/search"))
                    .header("Accept", "application/json")
                    .header("Connection", "close")
                    .timeout(Duration::from_secs(20))
                    .json(&json!({ "kw": kw, "res": "merge" }))
            };
            if let Some(ref auth) = auth_header {
                req = req.header("Authorization", auth.as_str());
            }
            match req.send().await {
                Ok(r) if r.status().is_success() => match r.text().await {
                    Ok(txt) if !txt.trim().is_empty() => {
                        let trimmed = txt.trim_start();
                        let lower_head: String = trimmed.chars().take(512).collect::<String>().to_ascii_lowercase();
                        if trimmed.starts_with('<')
                            || lower_head.contains("non-compliance icp filing")
                            || lower_head.contains("cf-browser-verification")
                            || lower_head.contains("<title>just a moment")
                        {
                            return Err("PanSou 节点返回拦截网页（疑似 ICP 备案阻断或 Cloudflare 拦截），将尝试备用/内置通道".to_string());
                        }
                        match serde_json::from_str::<Value>(trimmed) {
                            Ok(v) => return Ok(v),
                            Err(e) => last_err = format!("PanSou JSON 解析失败: {e}"),
                        }
                    }
                    Ok(_) => last_err = "PanSou 返回空响应".to_string(),
                    Err(e) => last_err = format!("PanSou 响应读取中断: {e}"),
                },
                Ok(r) if r.status().as_u16() == 401 || r.status().as_u16() == 403 => {
                    return Err(format!("PanSou 节点需要鉴权（HTTP {}），请在配置中填写 API Token", r.status().as_u16()));
                }
                Ok(r) => last_err = format!("PanSou HTTP {}", r.status()),
                Err(e) => last_err = format!("PanSou 请求失败: {e}"),
            }
            if attempt == 0 {
                tokio::time::sleep(Duration::from_millis(220)).await;
            }
        }
        Err(last_err)
    }

    pub async fn search_pansou(&self, keyword: &str) -> Result<Vec<PanSouHit>, String> {
        // Keep search/detail interactive: bound live share probing to 2.2s and retain unprobed hits as Unknown.
        Ok(self.search_pansou_with_stats_budget(keyword, true, 2200).await?.hits)
    }

    /// Deep 3-state liveness probe for Quark / UC public share links:
    /// - `Alive`: valid `stoken` AND root/subfolders contain playable video content.
    /// - `ConfirmedDead`: explicit dead/expired/deleted API code, missing `stoken` on valid HTTP 200
    ///   error payload, or confirmed empty HTTP 200 share directory.
    /// - `Unknown`: network errors, timeouts, HTTP 429/5xx, JSON parse errors, or rate-limit/auth
    ///   responses — never treated as dead so transient failures cannot wipe search results.
    async fn probe_quark_uc_share_status(
        &self,
        provider: &str,
        share_url: &str,
        passcode: &str,
    ) -> ShareProbeStatus {
        if self.is_share_dead(share_url) {
            return ShareProbeStatus::ConfirmedDead;
        }
        let Some(pwd_id) = extract_quark_uc_pwd_id(share_url) else {
            return ShareProbeStatus::ConfirmedDead;
        };
        let is_uc = provider == "uc";
        let api_base = if is_uc {
            "https://pc-api.uc.cn/1/clouddrive"
        } else {
            "https://drive-pc.quark.cn/1/clouddrive"
        };
        let origin = if is_uc { "https://drive.uc.cn" } else { "https://pan.quark.cn" };
        let referer = format!("{origin}/");
        let user_cookie: Option<String> = self
            .snapshot()
            .pansou
            .drives
            .into_iter()
            .find(|d| d.enabled && d.provider == provider && !d.credential.trim().is_empty())
            .map(|d| d.credential.trim().to_string());

        let mut token_req = self
            .http
            .post(format!("{api_base}/share/sharepage/token?pr=ucpro&fr=pc"))
            .header("Origin", origin)
            .header("Referer", &referer)
            .timeout(Duration::from_millis(2400))
            .json(&json!({ "pwd_id": pwd_id, "passcode": passcode.trim() }));
        if let Some(ref cookie) = user_cookie {
            token_req = token_req.header("Cookie", cookie.as_str());
        }
        let resp = token_req.send().await;
        let Ok(r) = resp else {
            return ShareProbeStatus::Unknown;
        };
        let http_status = r.status().as_u16();
        if http_status == 429 || http_status >= 500 {
            return ShareProbeStatus::Unknown;
        }
        let Ok(v) = r.json::<Value>().await else {
            return ShareProbeStatus::Unknown;
        };
        let stoken = match classify_quark_uc_token_response(http_status, &v) {
            Ok(s) => s,
            Err(status) => {
                if status == ShareProbeStatus::ConfirmedDead {
                    self.mark_share_dead(share_url);
                }
                return status;
            }
        };

        // Step 2: Check root directory actually has playable videos or non-empty video subfolders!
        let check_dir = |pdir_fid: String| {
            let http = self.http.clone();
            let url = format!(
                "{api_base}/share/sharepage/detail?pr=ucpro&fr=pc&pwd_id={}&stoken={}&pdir_fid={}&force=0&_page=1&_size=30",
                urlencoding_simple(&pwd_id),
                urlencoding_simple(&stoken),
                urlencoding_simple(&pdir_fid),
            );
            let orig = origin.to_string();
            let rf = referer.clone();
            let cookie_opt = user_cookie.clone();
            async move {
                let mut req = http
                    .get(&url)
                    .header("Origin", orig)
                    .header("Referer", rf)
                    .timeout(Duration::from_millis(2400));
                if let Some(ref cookie) = cookie_opt {
                    req = req.header("Cookie", cookie.as_str());
                }
                let r = req.send().await.map_err(|_| ShareProbeStatus::Unknown)?;
                let status_u16 = r.status().as_u16();
                if status_u16 == 429 || status_u16 >= 500 {
                    return Err(ShareProbeStatus::Unknown);
                }
                let v: Value = r.json().await.map_err(|_| ShareProbeStatus::Unknown)?;
                let msg = v
                    .get("message")
                    .or_else(|| v.get("msg"))
                    .and_then(|s| s.as_str())
                    .unwrap_or("");
                match v.get("code").and_then(|c| c.as_i64()) {
                    Some(0) => v
                        .pointer("/data/list")
                        .and_then(|x| x.as_array())
                        .cloned()
                        .ok_or(ShareProbeStatus::Unknown),
                    Some(c) if is_quark_uc_transient_or_auth(c, msg) => {
                        Err(ShareProbeStatus::Unknown)
                    }
                    Some(c) if is_quark_uc_dead_code(c) => Err(ShareProbeStatus::ConfirmedDead),
                    _ => Err(ShareProbeStatus::Unknown),
                }
            }
        };

        let root_list = match check_dir("0".to_string()).await {
            Ok(list) => list,
            Err(status) => {
                if status == ShareProbeStatus::ConfirmedDead {
                    self.mark_share_dead(share_url);
                }
                return status;
            }
        };
        if root_list.is_empty() {
            self.mark_share_dead(share_url);
            return ShareProbeStatus::ConfirmedDead;
        }
        if root_list.iter().any(is_playable_video_item) {
            return ShareProbeStatus::Alive;
        }
        // Only folders at root: inspect up to 2 subfolders to confirm video presence.
        // Never mark a non-empty folder tree as `ConfirmedDead` just because a 3+ level
        // 4K collection wasn't exhausted within our shallow sample — return `Unknown` instead.
        let sub_fids: Vec<String> = root_list
            .iter()
            .filter(|f| is_dir_item(f))
            .filter_map(|f| f.get("fid").and_then(|v| v.as_str()).map(ToString::to_string))
            .collect();
        if sub_fids.is_empty() {
            // Root has files only and none are playable videos (e.g. promo txt/jpg only)
            self.mark_share_dead(share_url);
            return ShareProbeStatus::ConfirmedDead;
        }
        let mut saw_unknown = false;
        let mut all_inspected_dirs_empty = sub_fids.len() <= 2;
        for sfid in sub_fids.into_iter().take(2) {
            match check_dir(sfid).await {
                Ok(sub_list) => {
                    if sub_list.iter().any(is_playable_video_item) {
                        return ShareProbeStatus::Alive;
                    }
                    if !sub_list.is_empty() {
                        all_inspected_dirs_empty = false;
                    }
                    // One more hop for 2-level season folders (e.g. Root -> Show -> Season 1 -> E01.mkv)
                    if let Some(deep_fid) = sub_list
                        .iter()
                        .filter(|f| is_dir_item(f))
                        .filter_map(|f| f.get("fid").and_then(|v| v.as_str()))
                        .next()
                    {
                        match check_dir(deep_fid.to_string()).await {
                            Ok(deep_list) => {
                                if deep_list
                                    .iter()
                                    .any(|f| is_playable_video_item(f) || is_dir_item(f))
                                {
                                    return ShareProbeStatus::Alive;
                                }
                            }
                            Err(ShareProbeStatus::Unknown) => saw_unknown = true,
                            Err(_) => {}
                        }
                    }
                }
                Err(ShareProbeStatus::Unknown) => {
                    saw_unknown = true;
                    all_inspected_dirs_empty = false;
                }
                Err(_) => {
                    all_inspected_dirs_empty = false;
                }
            }
        }
        if !saw_unknown && all_inspected_dirs_empty {
            self.mark_share_dead(share_url);
            ShareProbeStatus::ConfirmedDead
        } else {
            ShareProbeStatus::Unknown
        }
    }

    /// Probes a Baidu Netdisk public share to filter cancelled/deleted (`errno=-21`/`105`/`-9`/`-7`/`140`)
    /// or empty shares before surfacing them to the user.
    async fn probe_baidu_share_status(
        &self,
        share_url: &str,
        passcode: &str,
    ) -> ShareProbeStatus {
        if self.is_share_dead(share_url) {
            return ShareProbeStatus::ConfirmedDead;
        }
        let Some(surl_raw) = extract_share_segment(share_url) else {
            return ShareProbeStatus::ConfirmedDead;
        };
        let surl = surl_raw.strip_prefix('1').unwrap_or(&surl_raw).to_string();
        let effective_pwd = if passcode.trim().is_empty() {
            extract_share_passcode_from_url(share_url).unwrap_or_default()
        } else {
            passcode.trim().to_string()
        };
        let user_cookie: String = self
            .snapshot()
            .pansou
            .drives
            .into_iter()
            .find(|d| d.enabled && d.provider == "baidu" && !d.credential.trim().is_empty())
            .map(|d| d.credential.trim().to_string())
            .unwrap_or_default();
        let mut combined_cookie = user_cookie.clone();

        if !effective_pwd.is_empty() {
            let verify_referer = format!("https://pan.baidu.com/share/init?surl={surl}");
            let mut v_req = self
                .http
                .post(format!(
                    "https://pan.baidu.com/share/verify?surl={}&app_id=250528&web=1&channel=chunlei&clienttype=0",
                    urlencoding_simple(&surl)
                ))
                .header("User-Agent", USER_AGENT)
                .header("Origin", "https://pan.baidu.com")
                .header("Referer", &verify_referer)
                .timeout(Duration::from_millis(2600))
                .form(&[("pwd", effective_pwd.as_str()), ("vcode", ""), ("vcode_str", "")]);
            if !user_cookie.is_empty() {
                v_req = v_req.header("Cookie", user_cookie.as_str());
            }
            let Ok(v_resp) = v_req.send().await else {
                return ShareProbeStatus::Unknown;
            };
            let mut bdclnd_from_header: Option<String> = None;
            for hdr in v_resp.headers().get_all(reqwest::header::SET_COOKIE) {
                if let Ok(raw_sc) = hdr.to_str() {
                    if let Some(val) = extract_cookie_value(raw_sc, "BDCLND") {
                        bdclnd_from_header = Some(val);
                        break;
                    }
                }
            }
            let Ok(vj) = v_resp.json::<Value>().await else {
                return ShareProbeStatus::Unknown;
            };
            let errno = vj.get("errno").and_then(|v| v.as_i64()).unwrap_or(0);
            // Only explicit dead/cancelled/deleted codes are ConfirmedDead.
            // -9 (passcode mismatch/missing in PanSou), -12 (captcha/verify), -1 (login/anti-bot) stay Unknown.
            if matches!(errno, -21 | -7 | 105 | 140) {
                self.mark_share_dead(share_url);
                return ShareProbeStatus::ConfirmedDead;
            }
            if errno != 0 {
                return ShareProbeStatus::Unknown;
            }
            let bdclnd_from_json = vj
                .get("randsk")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(normalize_baidu_bdclnd);
            if let Some(bdclnd) = bdclnd_from_header.or(bdclnd_from_json) {
                combined_cookie = if user_cookie.is_empty() {
                    format!("BDCLND={bdclnd}")
                } else {
                    upsert_cookie_pair(&user_cookie, "BDCLND", &bdclnd)
                };
            }
        }

        let share_referer = format!("https://pan.baidu.com/s/1{surl}");
        let mut l_req = self
            .http
            .get(format!(
                "https://pan.baidu.com/share/list?web=1&channel=chunlei&clienttype=0&root=1&shorturl={}&page=1&num=20",
                urlencoding_simple(&surl)
            ))
            .header("User-Agent", USER_AGENT)
            .header("Referer", &share_referer)
            .timeout(Duration::from_millis(2600));
        if !combined_cookie.is_empty() {
            l_req = l_req.header("Cookie", combined_cookie.as_str());
        }
        let Ok(l_resp) = l_req.send().await else {
            return ShareProbeStatus::Unknown;
        };
        let Ok(lj) = l_resp.json::<Value>().await else {
            return ShareProbeStatus::Unknown;
        };
        let list_errno = lj.get("errno").and_then(|v| v.as_i64()).unwrap_or(0);
        if matches!(list_errno, -21 | -7 | 105 | 140) {
            self.mark_share_dead(share_url);
            return ShareProbeStatus::ConfirmedDead;
        }
        if list_errno != 0 {
            return ShareProbeStatus::Unknown;
        }
        let Some(arr) = lj.get("list").and_then(|v| v.as_array()) else {
            return ShareProbeStatus::Unknown;
        };
        if arr.is_empty() {
            self.mark_share_dead(share_url);
            return ShareProbeStatus::ConfirmedDead;
        }
        let has_playable_or_dir = arr.iter().any(|f| {
            let is_dir = f.get("isdir").and_then(|v| v.as_i64()).unwrap_or(0) == 1;
            if is_dir {
                return true;
            }
            let name = f.get("server_filename").and_then(|v| v.as_str()).unwrap_or("");
            let mut norm = f.clone();
            norm["file_name"] = json!(name);
            is_playable_video_item(&norm)
        });
        if has_playable_or_dir {
            ShareProbeStatus::Alive
        } else {
            self.mark_share_dead(share_url);
            ShareProbeStatus::ConfirmedDead
        }
    }

    pub async fn search_pansou_with_stats(
        &self,
        keyword: &str,
        auto_filter_dead: bool,
    ) -> Result<PanSouSearchResult, String> {
        self.search_pansou_with_stats_budget(keyword, auto_filter_dead, 4200).await
    }

    /// Built-in zero-config cloud-drive search fallback via public Telegram web preview pages
    /// when external PanSou nodes are ICP-blocked, down, or unconfigured.
    async fn search_builtin_tg_cloud_shares(
        &self,
        keyword: &str,
        enabled_drives: &HashSet<String>,
    ) -> Vec<PanSouHit> {
        const CHANNELS: &[&str] = &[
            "Quark_Movies",
            "tianyirigeng",
            "ucquark",
            "yunpanpan",
            "BaiduCloudDisk",
            "alyp_1",
            "Q66Share",
            "zyfb123",
        ];
        let enc_kw = urlencoding_simple(keyword);
        let mut set = tokio::task::JoinSet::new();
        for &ch in CHANNELS {
            let client = self.http.clone();
            let url = format!("https://t.me/s/{ch}?q={enc_kw}");
            let drives = enabled_drives.clone();
            set.spawn(async move {
                let resp = client
                    .get(&url)
                    .header("User-Agent", USER_AGENT)
                    .header("Accept", "text/html,application/xhtml+xml")
                    .timeout(Duration::from_millis(5500))
                    .send()
                    .await
                    .ok()?;
                if !resp.status().is_success() {
                    return None;
                }
                let html = resp.text().await.ok()?;
                Some(parse_tg_channel_html_to_pansou_hits(&html, ch, &drives))
            });
        }
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(6200);
        while let Ok(Some(joined)) = tokio::time::timeout_at(deadline, set.join_next()).await {
            if let Ok(Some(list)) = joined {
                for hit in list {
                    if seen.insert(hit.share_url.clone()) {
                        out.push(hit);
                    }
                }
            }
        }
        set.abort_all();
        out.sort_by(|a, b| {
            b.can_direct_play
                .cmp(&a.can_direct_play)
                .then_with(|| b.quality_score.cmp(&a.quality_score))
        });
        out.truncate(36);
        out
    }

    pub async fn search_pansou_with_stats_budget(
        &self,
        keyword: &str,
        auto_filter_dead: bool,
        probe_budget_ms: u64,
    ) -> Result<PanSouSearchResult, String> {
        let cfg = self.snapshot().pansou;
        if !cfg.enabled {
            return Err("PanSou 盘搜开关未开启，请在个人中心开启后再试".to_string());
        }
        let kw = keyword.trim();
        if kw.is_empty() {
            return Ok(PanSouSearchResult {
                hits: Vec::new(),
                total_before_filter: 0,
                filtered_dead_count: 0,
                auto_filtered: auto_filter_dead,
            });
        }
        let enabled_drives: HashSet<String> = cfg
            .drives
            .iter()
            .filter(|d| d.enabled && (!d.credential.trim().is_empty() || d.provider == "openlist"))
            .map(|d| d.provider.clone())
            .collect();

        let norm_kw = normalize_search_title(kw);
        let search_kw = if norm_kw.is_empty() { kw } else { norm_kw.as_str() };
        let cache_key = format!("{}|{}", search_kw.to_ascii_lowercase(), auto_filter_dead);
        if let Ok(cache) = self.pansou_cache.read() {
            if let Some((ts, cached)) = cache.get(&cache_key) {
                if ts.elapsed() < Duration::from_secs(1800) {
                    let mut res = cached.clone();
                    res.hits.retain(|h| !self.is_share_dead(&h.share_url));
                    for h in res.hits.iter_mut() {
                        h.can_direct_play = is_provider_direct_ready(&h.provider, &enabled_drives);
                    }
                    res.hits.sort_by(|a, b| {
                        b.verified_alive
                            .cmp(&a.verified_alive)
                            .then_with(|| b.can_direct_play.cmp(&a.can_direct_play))
                            .then_with(|| b.quality_score.cmp(&a.quality_score))
                    });
                    return Ok(res);
                }
            }
        }

        // Multi-node PanSou automatic failover: try primary node first, seamlessly switch to backups on error or 0 hits!
        let mut nodes: Vec<String> = Vec::new();
        let primary = cfg.api_url.trim().trim_end_matches('/').to_string();
        if !primary.is_empty() {
            nodes.push(primary);
        }
        for b in &cfg.backup_api_urls {
            let clean = b.trim().trim_end_matches('/').to_string();
            if !clean.is_empty() && !nodes.contains(&clean) {
                nodes.push(clean);
            }
        }
        let mut hits = Vec::new();
        let mut last_err = String::new();
        for base in &nodes {
            match self.fetch_pansou_once(base, search_kw, &cfg.api_token).await {
                Ok(body) => {
                    hits = parse_pansou_response(&body, &enabled_drives);
                    if hits.is_empty() && search_kw != kw {
                        if let Ok(raw_body) = self.fetch_pansou_once(base, kw, &cfg.api_token).await {
                            hits = parse_pansou_response(&raw_body, &enabled_drives);
                        }
                    }
                    if !hits.is_empty() {
                        break;
                    }
                }
                Err(e) => {
                    last_err = e;
                }
            }
        }
        if hits.is_empty() {
            let tg_hits = self
                .search_builtin_tg_cloud_shares(search_kw, &enabled_drives)
                .await;
            if !tg_hits.is_empty() {
                hits = tg_hits;
            }
        }
        if hits.is_empty() && !last_err.is_empty() {
            return Err(last_err);
        }

        let total_before_filter = hits.len();
        let mut filtered_dead_count = 0usize;

        if auto_filter_dead && !hits.is_empty() && probe_budget_ms > 0 {
            let mut verifiable: Vec<PanSouHit> = Vec::new();
            let mut others: Vec<PanSouHit> = Vec::new();
            for h in hits {
                if matches!(h.provider.as_str(), "quark" | "uc" | "baidu") {
                    verifiable.push(h);
                } else {
                    others.push(h);
                }
            }
            let sem = Arc::new(tokio::sync::Semaphore::new(10));
            let split_at = verifiable.len().min(16);
            let unprobed_verifiable = verifiable.split_off(split_at);
            let probe_slice = verifiable;
            let mut statuses = vec![ShareProbeStatus::Unknown; probe_slice.len()];
            let mut futs = futures_util::stream::FuturesUnordered::new();
            let per_item_ms = probe_budget_ms.clamp(1200, 2600);
            for (idx, h) in probe_slice.iter().enumerate() {
                let sem_c = sem.clone();
                let provider = h.provider.clone();
                let share_url = h.share_url.clone();
                let passcode = h.passcode.clone();
                futs.push(async move {
                    let _permit = sem_c.acquire().await.ok();
                    let status = tokio::time::timeout(
                        Duration::from_millis(per_item_ms),
                        async {
                            if provider == "baidu" {
                                self.probe_baidu_share_status(&share_url, &passcode).await
                            } else {
                                self.probe_quark_uc_share_status(&provider, &share_url, &passcode).await
                            }
                        },
                    )
                    .await
                    .unwrap_or(ShareProbeStatus::Unknown);
                    (idx, status)
                });
            }
            let probe_deadline = tokio::time::Instant::now() + Duration::from_millis(probe_budget_ms);
            use futures_util::StreamExt;
            while let Ok(Some((idx, status))) =
                tokio::time::timeout_at(probe_deadline, futs.next()).await
            {
                statuses[idx] = status;
            }
            // Any items whose probe did not finish before `probe_deadline`, plus overflow
            // verifiable hits beyond index 16, remain `Unknown` rather than silently dropped.
            let mut probed: Vec<(PanSouHit, ShareProbeStatus)> =
                probe_slice.into_iter().zip(statuses).collect();
            for h in unprobed_verifiable.into_iter().take(24) {
                if self.is_share_dead(&h.share_url) {
                    probed.push((h, ShareProbeStatus::ConfirmedDead));
                } else {
                    probed.push((h, ShareProbeStatus::Unknown));
                }
            }
            let (kept_hits, dead_cnt) = apply_probe_outcomes(probed, others);
            filtered_dead_count = dead_cnt;
            hits = kept_hits;
        }

        let result = PanSouSearchResult {
            hits,
            total_before_filter,
            filtered_dead_count,
            auto_filtered: auto_filter_dead,
        };

        if !result.hits.is_empty() {
            if let Ok(mut cache) = self.pansou_cache.write() {
                if cache.len() > 120 {
                    cache.clear();
                }
                cache.insert(cache_key, (Instant::now(), result.clone()));
            }
        }
        Ok(result)
    }

    /// Lists playable video files inside a cloud share (Quark / UC / Aliyun) up to 3 levels deep (15m cached),
    /// powering the Player's integrated cloud directory browser inside the existing Episodes popover!
    pub async fn list_cloud_share_files(
        &self,
        provider: &str,
        share_url: &str,
        passcode: &str,
    ) -> Result<Value, String> {
        let prov = provider.trim().to_ascii_lowercase();
        let cache_key = format!("{prov}|{}|{}", share_url.trim(), passcode.trim());
        if let Ok(cache) = self.share_files_cache.read() {
            if let Some((ts, cached)) = cache.get(&cache_key) {
                if ts.elapsed() < Duration::from_secs(900) {
                    return Ok(cached.clone());
                }
            }
        }

        let cfg = self.snapshot().pansou;
        let drive = cfg
            .drives
            .iter()
            .find(|d| d.enabled && d.provider == prov && !d.credential.trim().is_empty())
            .cloned();

        let mut files: Vec<CloudShareFileItem> = Vec::new();
        match prov.as_str() {
            "quark" | "uc" => {
                let is_uc = prov == "uc";
                let api_base = if is_uc {
                    "https://pc-api.uc.cn/1/clouddrive"
                } else {
                    "https://drive-pc.quark.cn/1/clouddrive"
                };
                let origin = if is_uc { "https://drive.uc.cn" } else { "https://pan.quark.cn" };
                let referer = format!("{origin}/");
                let cookie = drive.as_ref().map(|d| d.credential.as_str()).unwrap_or("");
                let pwd_id = extract_quark_uc_pwd_id(share_url)
                    .ok_or_else(|| "无法从分享链接提取 pwd_id".to_string())?;
                let token_resp: Value = self
                    .http
                    .post(format!("{api_base}/share/sharepage/token?pr=ucpro&fr=pc"))
                    .header("Cookie", cookie)
                    .header("Origin", origin)
                    .header("Referer", &referer)
                    .json(&json!({ "pwd_id": pwd_id, "passcode": passcode.trim() }))
                    .send()
                    .await
                    .map_err(|e| format!("获取分享令牌失败: {e}"))?
                    .json()
                    .await
                    .map_err(|e| format!("分享令牌解析失败: {e}"))?;
                let stoken = token_resp
                    .pointer("/data/stoken")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "分享已失效或提取码错误".to_string())?
                    .to_string();

                let mut queue: Vec<(String, String, u8)> = vec![("0".to_string(), "根目录".to_string(), 0)];
                let mut visited_dirs = 0usize;
                while let Some((dir_fid, folder_lbl, depth)) = queue.pop() {
                    if visited_dirs >= 16 || files.len() >= 400 {
                        break;
                    }
                    visited_dirs += 1;
                    let Ok(items) = self
                        .fetch_quark_uc_share_dir(api_base, origin, &referer, cookie, &pwd_id, &stoken, &dir_fid)
                        .await
                    else {
                        continue;
                    };
                    for f in items {
                        if is_playable_video_item(&f) {
                            let name = f.get("file_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let fid = f.get("fid").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let fid_token = f.get("share_fid_token").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let size = f.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
                            if !fid.is_empty() {
                                files.push(CloudShareFileItem {
                                    fid,
                                    fid_token,
                                    parent_dir_fid: dir_fid.clone(),
                                    folder: folder_lbl.clone(),
                                    episode_guess: guess_episode_number_from_filename(&name),
                                    name,
                                    size,
                                });
                            }
                        } else if is_dir_item(&f) && depth < 3 {
                            if let Some(sub_fid) = f.get("fid").and_then(|v| v.as_str()) {
                                let sub_name = f.get("file_name").and_then(|v| v.as_str()).unwrap_or("子目录").to_string();
                                queue.push((sub_fid.to_string(), sub_name, depth + 1));
                            }
                        }
                    }
                }
            }
            "aliyun" => {
                let share_id = extract_share_segment(share_url)
                    .ok_or_else(|| "无法从阿里云盘链接提取 share_id".to_string())?;
                let st_resp: Value = self
                    .http
                    .post("https://api.alipan.com/v2/share_link/get_share_token")
                    .json(&json!({ "share_id": share_id, "share_pwd": passcode.trim() }))
                    .send()
                    .await
                    .map_err(|e| format!("阿里云盘分享校验失败: {e}"))?
                    .json()
                    .await
                    .map_err(|e| format!("阿里云盘响应解析失败: {e}"))?;
                let share_token = st_resp
                    .get("share_token")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "阿里云盘分享已失效或提取码错误".to_string())?
                    .to_string();
                let mut queue: Vec<(String, String, u8)> = vec![("root".to_string(), "根目录".to_string(), 0)];
                let mut visited = 0usize;
                while let Some((pid, folder_lbl, depth)) = queue.pop() {
                    if visited >= 12 || files.len() >= 300 {
                        break;
                    }
                    visited += 1;
                    let Ok(resp) = self
                        .http
                        .post("https://api.alipan.com/adrive/v2/file/list_by_share")
                        .header("x-share-token", &share_token)
                        .json(&json!({
                            "share_id": share_id,
                            "parent_file_id": pid,
                            "limit": 200,
                            "order_by": "name",
                            "order_direction": "ASC"
                        }))
                        .send()
                        .await
                    else {
                        continue;
                    };
                    let Ok(v) = resp.json::<Value>().await else {
                        continue;
                    };
                    for f in v.get("items").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
                        let ftype = f.get("type").and_then(|x| x.as_str()).unwrap_or("");
                        let name = f.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
                        let fid = f.get("file_id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                        if ftype == "folder" && depth < 3 && !fid.is_empty() {
                            queue.push((fid, name, depth + 1));
                        } else {
                            let mut norm = f.clone();
                            norm["file_name"] = json!(&name);
                            if is_playable_video_item(&norm) && !fid.is_empty() {
                                files.push(CloudShareFileItem {
                                    fid,
                                    fid_token: String::new(),
                                    parent_dir_fid: pid.clone(),
                                    folder: folder_lbl.clone(),
                                    episode_guess: guess_episode_number_from_filename(&name),
                                    name,
                                    size: f.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                                });
                            }
                        }
                    }
                }
            }
            _ => {
                return Err(format!("{} 暂不支持目录浏览，可直接自动选集播放", provider_cn_name(&prov)));
            }
        }

        files.sort_by(|a, b| {
            a.folder
                .cmp(&b.folder)
                .then_with(|| a.episode_guess.unwrap_or(u32::MAX).cmp(&b.episode_guess.unwrap_or(u32::MAX)))
                .then_with(|| a.name.cmp(&b.name))
        });

        let mut folders: Vec<String> = Vec::new();
        for f in &files {
            if !folders.contains(&f.folder) {
                folders.push(f.folder.clone());
            }
        }
        let result = json!({
            "ok": true,
            "provider": prov,
            "total": files.len(),
            "folders": folders,
            "files": files,
        });
        if !files.is_empty() {
            if let Ok(mut cache) = self.share_files_cache.write() {
                if cache.len() > 64 {
                    cache.clear();
                }
                cache.insert(cache_key, (Instant::now(), result.clone()));
            }
        }
        Ok(result)
    }
}
