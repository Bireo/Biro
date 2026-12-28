//! Android migration endpoints, closed unless native strict session nonce is present.
//! IMPORTANT: attach these handlers only when Android parallel-app native
//! handshake supplies an unguessable per-launch migration nonce. Never expose
//! them to a normal standalone server, old 18789, static web or other apps.
use axum::{extract::State,http::{HeaderMap,StatusCode},Json};
use serde::Deserialize;
use serde_json::{json,Value};
use base64::{Engine as _,engine::general_purpose::STANDARD};
use core_storage::migration_core::{preview_package,verify_package,Selection,MAX_BYTES};
use super::AppState;
#[derive(Deserialize)] struct Picks{favorites:bool,preferences:bool,resume_history:bool,taste:bool}
#[derive(Deserialize)] pub(super) struct PreviewReq{legacy_b64:String,selection:Picks}
#[derive(Deserialize)] pub(super) struct ApplyReq{package_json:String,digest:String,#[serde(default)]replace_preferences:bool}
#[derive(Deserialize)] pub(super) struct RollbackReq{digest:String}
fn fail(code:&str,status:StatusCode)->(StatusCode,Json<Value>){(status,Json(json!({"ok":false,"code":code})))}
// AppState.android_migration_nonce: Option<Arc<str>> is proposed to be provided
// from the *native owner only* at strict server startup; never exposed by any GET.
fn gate_for(port:u16,secret:Option<&str>,headers:&HeaderMap)->bool{
 let Some(secret)=secret else{return false};
 if port!=18790{return false}
 if headers.get("origin").and_then(|v|v.to_str().ok())!=Some("http://127.0.0.1:18790"){return false}
 let Some(incoming)=headers.get("x-biro-migration-nonce").and_then(|v|v.to_str().ok())else{return false};
 if incoming.len()!=secret.len(){return false}
 incoming.as_bytes().iter().zip(secret.as_bytes()).fold(0u8,|a,(b,c)|a|(*b^*c))==0
}
fn gate(state:&AppState,headers:&HeaderMap)->bool{
 gate_for(state.server_port,state.android_migration_nonce.as_deref(),headers)
}
pub(super) async fn preview(State(state):State<AppState>,headers:HeaderMap,Json(req):Json<PreviewReq>)->(StatusCode,Json<Value>){
 if !gate(&state,&headers){return fail("migration_not_authorized",StatusCode::FORBIDDEN)}
 if req.legacy_b64.len()>((MAX_BYTES+2)/3)*4{return fail("input_size_limit",StatusCode::PAYLOAD_TOO_LARGE)}
 let raw=match STANDARD.decode(req.legacy_b64){Ok(v)=>v,Err(_)=>return fail("invalid_legacy_encoding",StatusCode::BAD_REQUEST)};
 let pick=Selection{favorites:req.selection.favorites,preferences:req.selection.preferences,resume_history:req.selection.resume_history,taste:req.selection.taste};
 let package=match preview_package(&raw,pick){Ok(v)=>v,Err(code)=>return fail(code,StatusCode::BAD_REQUEST)};
 // Raw v1 JSON may contain plaintext credentials; raw and decoded values remain
 // request memory only. No logs, telemetry, network, files or source fetch.
 let payload=&package["payload"];
 let summary=json!({"digest":package["sha256"],
   "counts":{"favorites":payload["favorites"].as_array().map_or(0,Vec::len),"resume_history":payload["continueWatching"].as_array().map_or(0,Vec::len),
   "preferences":payload["settings"].as_object().map_or(0,|m|m.len()),"taste_selected":payload.get("taste").is_some()},
   "credentials_imported":0,"resume_requires_detail_recheck":true});
 (StatusCode::OK,Json(json!({"ok":true,"package":package,"summary":summary})))
}
pub(super) async fn apply(State(state):State<AppState>,headers:HeaderMap,Json(req):Json<ApplyReq>)->(StatusCode,Json<Value>){
 if !gate(&state,&headers){return fail("migration_not_authorized",StatusCode::FORBIDDEN)}
 let bytes=req.package_json.as_bytes();
 let p=match verify_package(bytes){Ok(p)=>p,Err(code)=>return fail(code,StatusCode::BAD_REQUEST)};
 if p["sha256"].as_str()!=Some(req.digest.as_str()){return fail("preview_mismatch",StatusCode::CONFLICT)}
 // Same lock used by normal library writes/sync; underlying core-storage also
 // reads and commits all affected SQLite keys as one IMMEDIATE transaction.
 let _write=state.library_write.lock().await;
 match state.core.import_parallel_migration(bytes,req.replace_preferences){
  Ok(plan)=>(StatusCode::OK,Json(json!({"ok":true,"no_op":plan.no_op,"receipt":plan.receipt}))),
  Err(_)=>fail("migration_commit_failed",StatusCode::CONFLICT)
 }
}
pub(super) async fn rollback(State(state):State<AppState>,headers:HeaderMap,Json(req):Json<RollbackReq>)->(StatusCode,Json<Value>){
 if !gate(&state,&headers){return fail("migration_not_authorized",StatusCode::FORBIDDEN)}
 if req.digest.len()!=64||!req.digest.bytes().all(|b|b.is_ascii_hexdigit()){return fail("invalid_receipt",StatusCode::BAD_REQUEST)}
 let _write=state.library_write.lock().await;
 match state.core.rollback_parallel_migration(&req.digest){Ok(())=>(StatusCode::OK,Json(json!({"ok":true}))),Err(_)=>fail("rollback_not_safe_or_missing",StatusCode::CONFLICT)}
}
// Route wiring: POST /api/migration/preview, /apply, /rollback each with bounded
// DefaultBodyLimit::max(6*1024*1024), no permissive CORS, no credential logs.
// The UI invokes each only after the native picker and explicit confirmation.



pub(super) async fn receipts(State(state):State<AppState>,headers:HeaderMap)->(StatusCode,Json<Value>){
 if !gate(&state,&headers){return fail("migration_not_authorized",StatusCode::FORBIDDEN)}
 match state.core.list_parallel_migration_receipts(){
  Ok(items)=>(StatusCode::OK,Json(json!({"ok":true,"items":items}))),
  Err(_)=>fail("migration_receipts_unavailable",StatusCode::CONFLICT)
 }
}

#[cfg(test)]
mod tests {
 use super::*;
 #[test]fn migration_only_native_origin_and_matching_nonce(){
  let mut headers=HeaderMap::new();headers.insert("origin","http://127.0.0.1:18790".parse().unwrap());
  headers.insert("x-biro-migration-nonce","synthetic-only-nonce-123".parse().unwrap());
  assert!(gate_for(18790,Some("synthetic-only-nonce-123"),&headers));
  assert!(!gate_for(18789,Some("synthetic-only-nonce-123"),&headers));
  assert!(!gate_for(18790,None,&headers));
  assert!(!gate_for(18790,Some("synthetic-only-nonce-124"),&headers));
  headers.insert("origin","https://fixture.invalid".parse().unwrap());
  assert!(!gate_for(18790,Some("synthetic-only-nonce-123"),&headers));
  headers.remove("origin");assert!(!gate_for(18790,Some("synthetic-only-nonce-123"),&headers));
 }
}
