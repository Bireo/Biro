use super::*;

// ======================== Unified 4K Multi-Channel Hub (A + B + C + JSON Subs) ========================

pub(crate) async fn api_hub_state(State(state): State<AppState>) -> Json<Value> {
    Json(json!({ "ok": true, "hub": state.hub.ui_summary_json() }))
}

#[derive(Deserialize)]
pub(crate) struct HubPolicyReq {
    priority_policy: String,
}

pub(crate) async fn api_hub_policy(
    State(state): State<AppState>,
    Json(req): Json<HubPolicyReq>,
) -> Json<Value> {
    match state.hub.update_policy(&req.priority_policy) {
        Ok(_) => Json(json!({ "ok": true, "hub": state.hub.ui_summary_json() })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

#[derive(Deserialize)]
pub(crate) struct HubPanSouConfigReq {
    enabled: bool,
    api_url: String,
    #[serde(default = "hub_default_true")]
    auto_clean_temp: bool,
    #[serde(default)]
    temp_folder_name: Option<String>,
    #[serde(default)]
    api_token: Option<String>,
    #[serde(default)]
    clear_api_token: bool,
}

pub(crate) fn hub_default_true() -> bool {
    true
}

pub(crate) async fn api_hub_pansou_config(
    State(state): State<AppState>,
    Json(req): Json<HubPanSouConfigReq>,
) -> Json<Value> {
    match state.hub.save_pansou_settings_with_token(
        req.enabled,
        req.api_url,
        req.auto_clean_temp,
        req.temp_folder_name,
        req.api_token,
        req.clear_api_token,
    ) {
        Ok(_) => Json(json!({ "ok": true, "hub": state.hub.ui_summary_json() })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

#[derive(Deserialize)]
pub(crate) struct HubDriveUpsertReq {
    #[serde(default)]
    id: String,
    provider: String,
    label: String,
    #[serde(default = "hub_default_true")]
    enabled: bool,
    #[serde(default)]
    credential: String,
    #[serde(default)]
    endpoint_url: String,
}

pub(crate) async fn api_hub_pansou_drive(
    State(state): State<AppState>,
    Json(req): Json<HubDriveUpsertReq>,
) -> Json<Value> {
    let id = if req.id.trim().is_empty() {
        format!(
            "drive:{}:{}",
            req.provider.trim().to_ascii_lowercase(),
            uuid::Uuid::new_v4().simple()
        )
    } else {
        req.id.trim().to_string()
    };
    let existing_cred = state
        .hub
        .snapshot()
        .pansou
        .drives
        .into_iter()
        .find(|d| d.id == id)
        .map(|d| d.credential)
        .unwrap_or_default();
    let final_cred = if req.credential.trim().is_empty() {
        existing_cred
    } else {
        req.credential.trim().to_string()
    };
    let status = if final_cred.is_empty() && req.provider.trim().to_ascii_lowercase() != "openlist" {
        "待填写 Cookie / Token".to_string()
    } else {
        "已授权 · 支持临时转存直连".to_string()
    };
    let account = premium_sources::CloudDriveAccount {
        id,
        provider: req.provider.trim().to_ascii_lowercase(),
        label: if req.label.trim().is_empty() {
            format!("{} 空盘账号", req.provider.to_uppercase())
        } else {
            req.label.trim().to_string()
        },
        enabled: req.enabled,
        credential: final_cred,
        endpoint_url: req.endpoint_url.trim().to_string(),
        status,
        last_checked_ms: Some(chrono::Utc::now().timestamp_millis() as u64),
    };
    match state.hub.upsert_cloud_drive(account) {
        Ok(_) => Json(json!({ "ok": true, "hub": state.hub.ui_summary_json() })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

#[derive(Deserialize)]
pub(crate) struct HubIdReq {
    id: String,
}

pub(crate) async fn api_hub_pansou_drive_remove(
    State(state): State<AppState>,
    Json(req): Json<HubIdReq>,
) -> Json<Value> {
    match state.hub.remove_cloud_drive(&req.id) {
        Ok(_) => Json(json!({ "ok": true, "hub": state.hub.ui_summary_json() })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

#[derive(Deserialize)]
pub(crate) struct HubSearchQuery {
    q: String,
    #[serde(default)]
    filter_dead: Option<bool>,
}

pub(crate) async fn api_hub_pansou_search(
    State(state): State<AppState>,
    Query(q): Query<HubSearchQuery>,
) -> Json<Value> {
    let auto_filter = q.filter_dead.unwrap_or(true);
    match state.hub.search_pansou_with_stats(&q.q, auto_filter).await {
        Ok(res) => Json(json!({
            "ok": true,
            "hits": res.hits,
            "total_before_filter": res.total_before_filter,
            "filtered_dead_count": res.filtered_dead_count,
            "auto_filtered": res.auto_filtered,
        })),
        Err(e) => Json(json!({ "ok": false, "error": e, "hits": [] })),
    }
}

#[derive(Deserialize)]
pub(crate) struct HubPanSouFilesReq {
    provider: String,
    share_url: String,
    #[serde(default)]
    passcode: String,
}

pub(crate) async fn api_hub_pansou_files(
    State(state): State<AppState>,
    Json(req): Json<HubPanSouFilesReq>,
) -> Json<Value> {
    match state
        .hub
        .list_cloud_share_files(&req.provider, &req.share_url, &req.passcode)
        .await
    {
        Ok(res) => Json(res),
        Err(e) => Json(json!({ "ok": false, "error": e, "files": [] })),
    }
}

#[derive(Deserialize)]
pub(crate) struct HubPanSouResolveReq {
    provider: String,
    share_url: String,
    #[serde(default)]
    passcode: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    episode: Option<u32>,
    #[serde(default)]
    file_id: Option<String>,
    #[serde(default)]
    file_token: Option<String>,
    #[serde(default)]
    parent_dir_fid: Option<String>,
    #[serde(default)]
    file_name: Option<String>,
    #[serde(default)]
    client_mode: Option<String>,
}

pub(crate) async fn api_hub_pansou_resolve(
    State(state): State<AppState>,
    Json(req): Json<HubPanSouResolveReq>,
) -> Json<Value> {
    let file_override = premium_sources::CloudFileOverride {
        file_id: req.file_id.clone(),
        file_token: req.file_token.clone(),
        parent_dir_fid: req.parent_dir_fid.clone(),
        file_name: req.file_name.clone(),
        client_mode: req.client_mode.clone(),
    };
    match state
        .hub
        .resolve_cloud_share_direct(
            &req.provider,
            &req.share_url,
            &req.passcode,
            &req.title,
            req.episode,
            Some(file_override),
        )
        .await
    {
        Ok(mut res) => {
            // Auto-register stream URL + raw_download_url + hls_url into same-origin /api/media/{token} proxy!
            let redirect_domains = premium_sources::cloud_drive_redirect_domains(&req.provider);
            if let Some(stream_url) = res.get("stream_url").and_then(|v| v.as_str()).map(ToString::to_string) {
                let mut hdrs = HashMap::new();
                if let Some(obj) = res.get("headers").and_then(|v| v.as_object()) {
                    for (k, v) in obj {
                        if let Some(s) = v.as_str() {
                            hdrs.insert(k.clone(), s.to_string());
                        }
                    }
                }
                let stream_url_is_hls = stream_url.to_ascii_lowercase().contains(".m3u8");
                let token = register_cloud_media_token(&state, stream_url, hdrs.clone(), redirect_domains.clone());
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("proxy_url".into(), json!(format!("/api/media/{token}")));
                    if !obj.contains_key("is_hls") {
                        obj.insert("is_hls".into(), json!(stream_url_is_hls));
                    }
                }
                if let Some(raw_url) = res
                    .get("raw_download_url")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string)
                {
                    let raw_tok = register_cloud_media_token(&state, raw_url, hdrs.clone(), redirect_domains.clone());
                    if let Some(obj) = res.as_object_mut() {
                        obj.insert("raw_proxy_url".into(), json!(format!("/api/media/{raw_tok}")));
                    }
                }
                if let Some(hls_u) = res
                    .get("hls_url")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string)
                {
                    let hls_tok = register_cloud_media_token(&state, hls_u, hdrs, redirect_domains);
                    if let Some(obj) = res.as_object_mut() {
                        obj.insert("hls_proxy_url".into(), json!(format!("/api/media/{hls_tok}")));
                    }
                }
            }
            // Auto-scrape canonical title, poster/backdrop, episode & preserved source/spec badges
            // Strictly bounded (900ms) so slow external metadata scraping never stalls 4K playback startup!
            let file_name = res
                .get("file_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let q_hint = res
                .get("hls_resolution")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if let Ok(resolved) = tokio::time::timeout(
                Duration::from_millis(900),
                resolve_universal_with_catalog(
                    &state,
                    premium_sources::ResolveMediaInput {
                        id: format!("pansou:{}", req.share_url),
                        raw_title: req.title.clone(),
                        file_name,
                        share_title: req.title.clone(),
                        source_kind: "pansou".into(),
                        provider: req.provider.clone(),
                        quality_hint: q_hint,
                        url: req.share_url.clone(),
                    },
                ),
            )
            .await
            {
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("resolved_meta".into(), json!(resolved));
                }
            }
            Json(res)
        }
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

pub(crate) async fn api_hub_pansou_cleanup(State(state): State<AppState>) -> Json<Value> {
    let mut res = state.hub.cleanup_temp_transfers().await;
    if let Some(obj) = res.as_object_mut() {
        obj.insert("hub".into(), state.hub.ui_summary_json());
    }
    Json(res)
}

#[derive(Deserialize)]
pub(crate) struct HubEmbySaveReq {
    #[serde(default)]
    id: String,
    name: String,
    #[serde(default = "default_emby_flavor")]
    flavor: String,
    #[serde(alias = "base_url")]
    url: String,
    #[serde(default)]
    user_id: String,
    #[serde(default, alias = "api_token")]
    api_key: String,
    #[serde(default = "hub_default_true")]
    enabled: bool,
}

fn default_emby_flavor() -> String {
    "emby".to_string()
}

pub(crate) async fn api_hub_emby_save(
    State(state): State<AppState>,
    Json(req): Json<HubEmbySaveReq>,
) -> Json<Value> {
    let profile = premium_sources::EmbyServerProfile {
        id: req.id.trim().to_string(),
        name: req.name.trim().to_string(),
        flavor: req.flavor.trim().to_ascii_lowercase(),
        base_url: req.url.trim().trim_end_matches('/').to_string(),
        user_id: req.user_id.trim().to_string(),
        api_token: req.api_key.trim().to_string(),
        enabled: req.enabled,
        status: String::new(),
        server_version: String::new(),
        last_latency_ms: None,
    };
    match state.hub.upsert_emby_server(profile).await {
        Ok(_) => Json(json!({ "ok": true, "hub": state.hub.ui_summary_json() })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

pub(crate) async fn api_hub_emby_remove(
    State(state): State<AppState>,
    Json(req): Json<HubIdReq>,
) -> Json<Value> {
    match state.hub.remove_emby_server(&req.id) {
        Ok(_) => Json(json!({ "ok": true, "hub": state.hub.ui_summary_json() })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

#[derive(Deserialize)]
pub(crate) struct HubProbeUrlReq {
    url: String,
}

pub(crate) async fn api_hub_emby_probe(
    State(state): State<AppState>,
    Json(req): Json<HubProbeUrlReq>,
) -> Json<Value> {
    match state.hub.probe_emby_endpoint(&req.url).await {
        Ok((version, latency_ms)) => Json(json!({
            "ok": true,
            "latency_ms": latency_ms,
            "version": version,
        })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

#[derive(Deserialize)]
pub(crate) struct HubStremioInstallReq {
    manifest_url: String,
}

pub(crate) async fn api_hub_stremio_install(
    State(state): State<AppState>,
    Json(req): Json<HubStremioInstallReq>,
) -> Json<Value> {
    match state.hub.install_stremio_addon(&req.manifest_url).await {
        Ok(addon) => Json(json!({
            "ok": true,
            "addon": addon,
            "hub": state.hub.ui_summary_json(),
        })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

pub(crate) async fn api_hub_stremio_remove(
    State(state): State<AppState>,
    Json(req): Json<HubIdReq>,
) -> Json<Value> {
    match state.hub.remove_stremio_addon(&req.id) {
        Ok(_) => Json(json!({ "ok": true, "hub": state.hub.ui_summary_json() })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

#[derive(Deserialize)]
pub(crate) struct HubRqbitConfigReq {
    rqbit_url: String,
    rqbit_enabled: bool,
    #[serde(default)]
    allow_mobile_p2p: bool,
    #[serde(default = "hub_default_true")]
    auto_delete_on_stop: bool,
    #[serde(default)]
    mediaflow_proxy_url: Option<String>,
    #[serde(default)]
    mediaflow_api_password: Option<String>,
}

pub(crate) async fn api_hub_rqbit_config(
    State(state): State<AppState>,
    Json(req): Json<HubRqbitConfigReq>,
) -> Json<Value> {
    match state.hub.save_rqbit_settings(
        req.rqbit_enabled,
        req.rqbit_url,
        req.allow_mobile_p2p,
        req.auto_delete_on_stop,
        req.mediaflow_proxy_url,
        req.mediaflow_api_password,
    ) {
        Ok(_) => Json(json!({ "ok": true, "hub": state.hub.ui_summary_json() })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

#[derive(Deserialize)]
pub(crate) struct HubDebridConfigReq {
    #[serde(default)]
    debrid_provider: String,
    #[serde(default)]
    debrid_api_key: Option<String>,
}

pub(crate) async fn api_hub_debrid_config(
    State(state): State<AppState>,
    Json(req): Json<HubDebridConfigReq>,
) -> Json<Value> {
    match state
        .hub
        .save_debrid_settings(req.debrid_provider, req.debrid_api_key)
    {
        Ok(hub) => Json(json!({ "ok": true, "hub": hub })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

pub(crate) async fn api_hub_rqbit_install(State(state): State<AppState>) -> Json<Value> {
    match state.hub.install_local_rqbit_binary().await {
        Ok(mut v) => {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("hub".into(), state.hub.ui_summary_json());
            }
            Json(v)
        }
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

#[derive(Deserialize)]
pub(crate) struct HubRqbitProbeQuery {
    #[serde(default)]
    url: Option<String>,
}

pub(crate) async fn api_hub_rqbit_probe(
    State(state): State<AppState>,
    Query(q): Query<HubRqbitProbeQuery>,
) -> Json<Value> {
    Json(state.hub.probe_rqbit(q.url.as_deref()).await)
}

#[derive(Deserialize)]
pub(crate) struct HubRqbitStreamReq {
    magnet: String,
    #[serde(default)]
    episode: Option<u32>,
}

pub(crate) async fn api_hub_rqbit_stream(
    State(state): State<AppState>,
    Json(req): Json<HubRqbitStreamReq>,
) -> Json<Value> {
    match state
        .hub
        .start_rqbit_magnet_stream(&req.magnet, req.episode)
        .await
    {
        Ok(mut res) => {
            if let Some(stream_url) = res.get("stream_url").and_then(|v| v.as_str()) {
                let token = register_media_token(&state, stream_url.to_string(), HashMap::new());
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("proxy_url".into(), json!(format!("/api/media/{token}")));
                }
            }
            let file_name = res
                .get("file_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let dn_hint = url::Url::parse(&req.magnet)
                .ok()
                .and_then(|u| {
                    u.query_pairs()
                        .find(|(k, _)| k == "dn")
                        .map(|(_, v)| v.into_owned())
                })
                .unwrap_or_default();
            let resolved = resolve_universal_with_catalog(
                &state,
                premium_sources::ResolveMediaInput {
                    id: format!("magnet:{}", req.magnet),
                    raw_title: dn_hint.clone(),
                    file_name,
                    share_title: dn_hint,
                    source_kind: "magnet".into(),
                    provider: "magnet".into(),
                    quality_hint: String::new(),
                    url: req.magnet.clone(),
                },
            )
            .await;
            if let Some(obj) = res.as_object_mut() {
                obj.insert("resolved_meta".into(), json!(resolved));
            }
            Json(res)
        }
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

pub(crate) async fn api_hub_rqbit_cleanup(State(state): State<AppState>) -> Json<Value> {
    let mut res = state.hub.cleanup_rqbit_torrents().await;
    if let Some(obj) = res.as_object_mut() {
        obj.insert("hub".into(), state.hub.ui_summary_json());
    }
    Json(res)
}

#[derive(Deserialize)]
pub(crate) struct HubImportVodSubReq {
    #[serde(default)]
    url: String,
    #[serde(default)]
    raw_json: String,
}

pub(crate) async fn api_hub_vod_import_sub(
    State(state): State<AppState>,
    Json(req): Json<HubImportVodSubReq>,
) -> Json<Value> {
    let payload = if !req.raw_json.trim().is_empty() {
        req.raw_json
    } else if req.url.trim().starts_with("http://") || req.url.trim().starts_with("https://") {
        match state.http.get(req.url.trim()).send().await {
            Ok(resp) if resp.status().is_success() => match resp.text().await {
                Ok(t) => t,
                Err(e) => return Json(json!({ "ok": false, "error": format!("读取订阅失败: {e}") })),
            },
            Ok(resp) => {
                return Json(json!({ "ok": false, "error": format!("订阅链接返回 HTTP {}", resp.status()) }))
            }
            Err(e) => return Json(json!({ "ok": false, "error": format!("拉取订阅失败: {e}") })),
        }
    } else {
        return Json(json!({ "ok": false, "error": "请输入订阅 JSON 链接或直接粘贴 MoonTV / TVBox JSON 内容" }));
    };

    let parsed = match premium_sources::parse_vod_subscription_json(&payload) {
        Ok(list) => list,
        Err(e) => return Json(json!({ "ok": false, "error": e })),
    };

    let _guard=state.ai_short_grant_write.lock().await;
    let mut sources = state.catalog.list_vod_sources().await;
    let existing_urls: std::collections::HashSet<String> = sources
        .iter()
        .map(|s| s.api_url.trim().to_ascii_lowercase())
        .collect();
    let mut added = 0usize;
    for mut item in parsed {
        if !existing_urls.contains(&item.api_url.trim().to_ascii_lowercase()) {
            item.priority = (sources.len() as u8).saturating_add(1);
            sources.push(item);
            added += 1;
        }
    }
    state.catalog.set_vod_sources(sources.clone()).await;
    let _ = state.core.set_setting("vod_sources_v2", &json!(sources));
    Json(json!({
        "ok": true,
        "added_count": added,
        "total_count": sources.len(),
        "sources": unified_vod_sources(&state).await,
    }))
}

#[derive(Deserialize)]
pub(crate) struct HubVodDemoteReq {
    #[serde(default)]
    vod_id: Option<String>,
    demote_watermarked_vod: bool,
}

pub(crate) async fn api_hub_vod_demote(
    State(state): State<AppState>,
    Json(req): Json<HubVodDemoteReq>,
) -> Json<Value> {
    let _guard=state.ai_short_grant_write.lock().await;
    let mut sources = state.catalog.list_vod_sources().await;
    if let Some(target_id) = req.vod_id.as_deref().filter(|s| !s.trim().is_empty()) {
        if let Err(e) = state
            .hub
            .toggle_watermark_demote(target_id, req.demote_watermarked_vod)
        {
            return Json(json!({ "ok": false, "error": e }));
        }
        for s in sources.iter_mut() {
            if s.id == target_id {
                s.priority = if req.demote_watermarked_vod { 28 } else { 5 };
            }
        }
    } else {
        for s in sources.iter_mut() {
            let lower = format!("{} {}", s.name, s.api_url).to_ascii_lowercase();
            let noisy = !s.ad_free
                || lower.contains("ffzy")
                || lower.contains("lzi")
                || lower.contains("lzzy")
                || lower.contains("非凡")
                || lower.contains("量子");
            if noisy {
                let _ = state
                    .hub
                    .toggle_watermark_demote(&s.id, req.demote_watermarked_vod);
                if req.demote_watermarked_vod {
                    s.priority = s.priority.max(25);
                } else if s.priority >= 25 {
                    s.priority = 6;
                }
            }
        }
    }
    sources.sort_by_key(|s| s.priority);
    state.catalog.set_vod_sources(sources.clone()).await;
    let _ = state.core.set_setting("vod_sources_v2", &json!(sources));
    Json(json!({
        "ok": true,
        "hub": state.hub.ui_summary_json(),
        "sources": unified_vod_sources(&state).await,
    }))
}

