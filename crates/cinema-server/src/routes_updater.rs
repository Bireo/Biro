use super::*;

// ======================== Auto-Updater API ========================

#[derive(Deserialize, Default)]
pub(crate) struct UpdaterCheckQuery {
    force: Option<String>,
    platform: Option<String>,
}

#[derive(Deserialize, Default)]
pub(crate) struct UpdaterDownloadReq {
    platform: Option<String>,
    mirror: Option<String>,
}

// An explicitly launched isolated developer demo must not contact the release provider.
// Exact opt-in only; ordinary products retain the existing updater behavior.
pub(crate) fn local_preview_updater_offline() -> bool {
    std::env::var("CINEMA_LOCAL_PREVIEW_OFFLINE").ok().as_deref() == Some("1")
}
pub(crate) fn local_preview_updater_refusal(state: &AppState) -> Json<Value> {
    Json(json!({"ok":false,"code":"local_preview_offline","message":"Updates are disabled in this isolated local developer preview.","state":state.updater.get_state()}))
}

pub(crate) async fn api_updater_check(
    State(state): State<AppState>,
    Query(q): Query<UpdaterCheckQuery>,
) -> Json<Value> {
    if local_preview_updater_offline() { return local_preview_updater_refusal(&state); }
    let force = parse_bool_flag(q.force.as_deref());
    let snap = state.updater.check_for_updates(force, q.platform).await;
    Json(json!({ "ok": snap.error.is_none(), "state": snap }))
}

pub(crate) async fn api_updater_status(State(state): State<AppState>) -> Json<Value> {
    Json(json!({ "ok": true, "state": state.updater.get_state() }))
}

pub(crate) async fn api_updater_download(
    State(state): State<AppState>,
    req: Option<Json<UpdaterDownloadReq>>,
) -> Json<Value> {
    if local_preview_updater_offline() { return local_preview_updater_refusal(&state); }
    let body = req.map(|Json(v)| v).unwrap_or_default();
    let custom_mirror = body.mirror.or_else(|| {
        let cfg = state.packs.get_config();
        (!cfg.custom_github_mirror.trim().is_empty()).then_some(cfg.custom_github_mirror)
    });
    Json(state.updater.start_download(body.platform, custom_mirror).await)
}

pub(crate) async fn api_updater_cancel(State(state): State<AppState>) -> Json<Value> {
    Json(json!({ "ok": true, "state": state.updater.cancel_download() }))
}

#[derive(Deserialize,Default)]
pub(crate) struct UpdaterInstallReq{
    #[serde(default)] confirmed:bool,
    version:Option<String>,
    sha256:Option<String>,
}
pub(crate) async fn api_updater_install(State(state):State<AppState>,req:Option<Json<UpdaterInstallReq>>)->Json<Value>{
    if local_preview_updater_offline() { return local_preview_updater_refusal(&state); }
    let body=req.map(|Json(v)|v).unwrap_or_default();
    Json(state.updater.trigger_install(body.confirmed,body.version,body.sha256).await)
}

