use super::*;

// ======================== Multi-Source MacCMS VOD Manager ========================

// One provider registry for all ordinary and AI sections. The historical sidecar
// stores only explicit opt-outs / category hints (no second source authorization).
// No network or media lookup occurs when reading this settings response.
pub(crate) async fn unified_vod_sources(state: &AppState) -> Vec<Value> {
    let grants = state.catalog.get_ai_short_grants().await;
    let capabilities=state.catalog.ai_short_provider_capabilities().await;
    let runtime_health=state.catalog.vod_source_runtime_health().await;
    let sources=state.catalog.list_vod_sources().await;
    sources.into_iter().filter_map(|source| {
        let related: Vec<_> = grants.iter().filter(|g|g.source_id==source.id).collect();
        let mode = if related.iter().any(|g| !g.enabled) { "off" } else { "auto" };
        let hints: Vec<Value> = related.iter().filter_map(|g| Some(json!({
            "category_id": g.category_id.as_ref()?, "category_name": g.category_name.as_ref()?
        }))).collect();
        let capability = capabilities.iter().find(|c|c.get("source_id").and_then(Value::as_str)==Some(source.id.as_str()));
        let mut value = serde_json::to_value(&source).ok()?;
        let obj=value.as_object_mut()?;
        if let Some(health)=runtime_health.iter().find(|v|v.get("source_id").and_then(Value::as_str)==Some(source.id.as_str())){
            obj.insert("runtime_health".into(),health.clone());
        }
        obj.insert("ai_short".into(),json!({
            "mode": mode,
            "state": capability.and_then(|c|c.get("state")).cloned().unwrap_or(json!("unknown")),
            "categories": capability.and_then(|c|c.get("categories")).cloned().unwrap_or(json!([])),
            "category_hints": hints,
            "provider_kind": capability.and_then(|c|c.get("provider_kind")).cloned().unwrap_or(json!(vod::provider_kind(&source))),
            "metadata_only": capability.and_then(|c|c.get("metadata_only")).and_then(Value::as_bool).unwrap_or(false),
            "official_watch": capability.and_then(|c|c.get("official_watch")).and_then(Value::as_bool).unwrap_or(false),
        }));
        Some(value)
    }).collect()
}

pub(crate) async fn api_list_vod_sources(State(state): State<AppState>) -> Json<Value> {
    let _guard=state.ai_short_grant_write.lock().await;
    Json(json!({ "ok": true, "sources": unified_vod_sources(&state).await }))
}

#[derive(Deserialize)]
pub(crate) struct AiSourceCategoryHint {
    category_id: String,
    category_name: String,
}

#[derive(Deserialize)]
pub(crate) struct ToggleVodReq {
    id: String,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    ai_short_mode: Option<String>,
    #[serde(default)]
    ai_category_hints: Option<Vec<AiSourceCategoryHint>>,
}

pub(crate) async fn api_toggle_vod_source(
    State(state): State<AppState>,
    Json(req): Json<ToggleVodReq>,
) -> Json<Value> {
    let _guard=state.ai_short_grant_write.lock().await;
    let previous_sources=state.catalog.list_vod_sources().await;
    let mut sources=previous_sources.clone();
    let Some(source)=sources.iter_mut().find(|s|s.id==req.id) else {
        return Json(json!({"ok":false,"error":"片源不存在"}));
    };
    if let Some(enabled)=req.enabled {source.enabled=enabled;}
    let changed_global=req.enabled.is_some() && previous_sources.iter().find(|s|s.id==req.id).is_some_and(|s|s.enabled!=source.enabled);
    let prior_grants=state.catalog.get_ai_short_grants().await;
    let mut next_grants=prior_grants.clone();
    let changing_ai=req.ai_short_mode.is_some() || req.ai_category_hints.is_some();
    if changing_ai {
        let old_related:Vec<_>=prior_grants.iter().filter(|g|g.source_id==req.id).cloned().collect();
        let was_off=old_related.iter().any(|g|!g.enabled);
        let mode=match req.ai_short_mode.as_deref() {
            None => if was_off { "off" } else { "auto" },
            Some("auto") => "auto",
            Some("off") => "off",
            Some(_) => return Json(json!({"ok":false,"error":"无效AI短剧收录模式"})),
        };
        // Keep existing category mappings unless the user explicitly edits them.
        let mut related:Vec<ai_short_catalog::AiShortGrant>=if let Some(hints)=req.ai_category_hints {
            if hints.len()>16 {return Json(json!({"ok":false,"error":"分类映射数量过多"}));}
            hints.into_iter().map(|hint|ai_short_catalog::AiShortGrant{
                source_id:req.id.clone(),enabled:mode=="auto",
                category_id:Some(hint.category_id),category_name:Some(hint.category_name)
            }).collect()
        } else {
            old_related.into_iter().filter(|g|g.category_id.is_some()&&g.category_name.is_some())
                .map(|mut g|{g.enabled=mode=="auto";g}).collect()
        };
        if mode=="off" && related.is_empty(){
            related.push(ai_short_catalog::AiShortGrant{source_id:req.id.clone(),enabled:false,category_id:None,category_name:None});
        }
        next_grants.retain(|g|g.source_id!=req.id);
        next_grants.extend(related);
        // Same persisted sidecar format, now edited only in provider settings.
        if let Err(err)=state.catalog.set_ai_short_grants(next_grants.clone()).await{
            return Json(json!({"ok":false,"error":err}));
        }
        if state.core.set_setting("ai_short_sources_v1",&json!(next_grants)).is_err(){
            let _=state.catalog.set_ai_short_grants(prior_grants.clone()).await;
            return Json(json!({"ok":false,"error":"未能保存片源能力配置"}));
        }
    }
    if changed_global {
        if state.core.set_setting("vod_sources_v2",&json!(sources)).is_err(){
            if changing_ai {
                let _=state.catalog.set_ai_short_grants(prior_grants.clone()).await;
                let _=state.core.set_setting("ai_short_sources_v1",&json!(prior_grants));
            }
            return Json(json!({"ok":false,"error":"未能保存片源配置"}));
        }
        state.catalog.set_vod_sources(sources).await;
    }
    Json(json!({ "ok": true, "sources": unified_vod_sources(&state).await }))
}

#[derive(Deserialize)]
pub(crate) struct AddVodReq {
    name: String,
    api_url: String,
    #[serde(default)]
    ad_free: bool,
}

pub(crate) async fn api_add_vod_source(
    State(state): State<AppState>,
    Json(req): Json<AddVodReq>,
) -> Json<Value> {
    let url = req.api_url.trim().to_string();
    let name = req.name.trim().to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) || name.is_empty() {
        return Json(json!({ "ok": false, "error": "请填写有效的片源名称与 HTTP(S) 接口地址" }));
    }
    let _guard=state.ai_short_grant_write.lock().await;
    let mut sources = state.catalog.list_vod_sources().await;
    let id = format!("vod:custom:{}", uuid::Uuid::new_v4().simple());
    sources.push(vod::VodSourceConfig {
        id,
        name,
        api_url: url,
        enabled: true,
        ad_free: req.ad_free,
        priority: (sources.len() as u8).saturating_add(1),
        last_latency_ms: None,
        status: "自定义 · 在线".into(),
    });
    state.catalog.set_vod_sources(sources.clone()).await;
    let _ = state.core.set_setting("vod_sources_v2", &json!(sources));
    Json(json!({ "ok": true, "sources": unified_vod_sources(&state).await }))
}

#[derive(Deserialize)]
pub(crate) struct BatchVodReq {
    /// `"enable_all" | "disable_all" | "healthy_only" | "probe_all"`
    action: String,
}

pub(crate) async fn api_batch_vod_sources(
    State(state): State<AppState>,
    Json(req): Json<BatchVodReq>,
) -> Json<Value> {
    let _guard = state.ai_short_grant_write.lock().await;
    match req.action.trim().to_ascii_lowercase().as_str() {
        "enable_all" => {
            let mut sources = state.catalog.list_vod_sources().await;
            for s in &mut sources {
                s.enabled = true;
            }
            let _ = state.core.set_setting("vod_sources_v2", &json!(sources));
            state.catalog.set_vod_sources(sources).await;
            Json(json!({
                "ok": true,
                "action": "enable_all",
                "sources": unified_vod_sources(&state).await,
            }))
        }
        "disable_all" => {
            let mut sources = state.catalog.list_vod_sources().await;
            for s in &mut sources {
                s.enabled = false;
            }
            let _ = state.core.set_setting("vod_sources_v2", &json!(sources));
            state.catalog.set_vod_sources(sources).await;
            Json(json!({
                "ok": true,
                "action": "disable_all",
                "sources": unified_vod_sources(&state).await,
            }))
        }
        "healthy_only" => {
            let report = state
                .catalog
                .probe_and_score_vod_sources(&state.public_media_http, true)
                .await;
            let sources = state.catalog.list_vod_sources().await;
            let _ = state.core.set_setting("vod_sources_v2", &json!(sources));
            Json(json!({
                "ok": true,
                "action": "healthy_only",
                "report": report,
                "sources": unified_vod_sources(&state).await,
            }))
        }
        "probe_all" => {
            let report = state
                .catalog
                .probe_and_score_vod_sources(&state.public_media_http, false)
                .await;
            let sources = state.catalog.list_vod_sources().await;
            let _ = state.core.set_setting("vod_sources_v2", &json!(sources));
            Json(json!({
                "ok": true,
                "action": "probe_all",
                "report": report,
                "sources": unified_vod_sources(&state).await,
            }))
        }
        _ => Json(json!({ "ok": false, "error": "不支持的批量操作" })),
    }
}

pub(crate) async fn api_sync_ziyuanzhan(State(state): State<AppState>) -> Json<Value> {
    let _guard=state.ai_short_grant_write.lock().await;
    match state.catalog.sync_ziyuanzhan().await {
        Ok(added) => {
            let report = state
                .catalog
                .probe_and_score_vod_sources(&state.public_media_http, false)
                .await;
            let sources = state.catalog.list_vod_sources().await;
            let _ = state.core.set_setting("vod_sources_v2", &json!(sources));
            Json(json!({
                "ok": true,
                "added_count": added.len(),
                "report": report,
                "sources": unified_vod_sources(&state).await,
            }))
        }
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

