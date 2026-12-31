//! Server-side scoped private-library mounts. Persist opaque identity and generation only;
//! actual credentials live in the selected adapter for this process and never enter cards.
use super::*;
use crate::mount_registry::{self,ActiveMount,Choice,Kind,MountGrant,MountInput,RegistryDocument};
use core_sources::{MediaSource,ScanState};
const SETTINGS_KEY:&str="mounted_library_registry_v2";
fn random_salt()->[u8;32]{let a=uuid::Uuid::new_v4();let b=uuid::Uuid::new_v4();let mut salt=[0;32];salt[..16].copy_from_slice(a.as_bytes());salt[16..].copy_from_slice(b.as_bytes());salt}
fn load(state:&AppState)->Result<RegistryDocument,&'static str>{match state.core.get_setting(SETTINGS_KEY).map_err(|_|"mount_registry_unavailable")?{None=>Ok(RegistryDocument::new(random_salt())),Some(v)=>{let d:RegistryDocument=serde_json::from_value(v).map_err(|_|"mount_registry_invalid")?;d.salt().ok_or("mount_registry_invalid")?;Ok(d)}}}
fn store(state:&AppState,doc:&RegistryDocument)->Result<(),&'static str>{state.core.set_setting(SETTINGS_KEY,&serde_json::to_value(doc).map_err(|_|"mount_registry_invalid")?).map_err(|_|"mount_registry_unavailable")}
fn fail(code:&'static str)->Json<Value>{Json(json!({"ok":false,"code":code,"error":match code{"mount_credentials_changed_create_new"=>"凭据已变化。为保护旧资料，请选择新建挂载，不要复用旧挂载。","mount_scope_mismatch"=>"地址、协议、账号或根目录与所选挂载不一致。请选择新建挂载。","mount_reconfirm_account"=>"请明确确认仍为原账号后重新授权；凭据不同请新建。","mount_principal_unknown_create_new"=>"该挂载无可核验的服务端账号，重启后请新建独立挂载，旧资料保留。","mount_revoked"=>"挂载已撤销或版本已改变，本次结果未入库。",_=>"私有片库挂载未完成，已保留旧记录。"}}))}
fn kind(value:&str)->Option<Kind>{match value{"webdav"=>Some(Kind::Webdav),"alist"=>Some(Kind::Alist),"jellyfin"=>Some(Kind::Jellyfin),"emby"=>Some(Kind::Emby),_=>None}}
fn code(value:Kind)->&'static str{match value{Kind::Webdav=>"webdav",Kind::Alist=>"alist",Kind::Jellyfin=>"jellyfin",Kind::Emby=>"emby"}}
fn label(id:&str,k:Kind)->String{format!("{} · {}",code(k).to_uppercase(),id.rsplit(':').next().unwrap_or("").chars().rev().take(6).collect::<String>().chars().rev().collect::<String>())}
fn adapter(req:&ScanRemoteReq,id:&str,k:Kind)->Result<Arc<dyn MediaSource>,core_sources::SourceError>{Ok(match k{
 Kind::Webdav=>Arc::new(core_sources::webdav_alist::WebDavSource::new(id,&req.base_url,req.username.clone(),req.password.clone())?),
 Kind::Alist=>Arc::new(core_sources::webdav_alist::AlistSource::new(id,&req.base_url,req.root_path.as_deref().unwrap_or("/"),req.token.clone())?),
 Kind::Jellyfin|Kind::Emby=>Arc::new(core_sources::jellyfin_emby::JellyfinEmbySource::new(id,if k==Kind::Emby{core_sources::jellyfin_emby::MediaServerFlavor::Emby}else{core_sources::jellyfin_emby::MediaServerFlavor::Jellyfin},&req.base_url,req.user_id.as_deref().unwrap_or(""),req.token.as_deref().unwrap_or(""))?),
})}
pub(super) fn current(state:&AppState,grant:&MountGrant)->bool{state.mount_runtime.read().ok().and_then(|m|m.get(&grant.id).map(|x|x.grant==*grant)).unwrap_or(false)}
fn clear_runtime(state:&AppState,id:&str){if let Ok(mut rt)=state.mount_runtime.write(){rt.remove(id);}if let Ok(mut map)=state.media_tokens.write(){map.retain(|_,t|t.mount_grant.as_ref().is_none_or(|g|g.id!=id));}}
fn registry_public(state:&AppState,doc:&RegistryDocument)->Vec<Value>{doc.registry.mounts.iter().map(|(id,b)|{let active=current(state,&MountGrant{id:id.clone(),generation:b.generation});let partial=active&&state.mount_runtime.read().ok().and_then(|m|m.get(id).map(|a|a.scan_state==ScanState::Partial)).unwrap_or(false);json!({"id":id,"kind":code(b.kind),"label":label(id,b.kind),"active":active,"generation":b.generation,"partial":partial,"status":if b.revoked{"已撤销"}else if partial{"部分扫描"}else if active{"已验证"}else{"须重新挂载验证"}})}).collect()}
pub(super) async fn list(State(state):State<AppState>)->Json<Value>{let _gate=state.library_write.lock().await;match load(&state){Ok(doc)=>Json(json!({"ok":true,"items":registry_public(&state,&doc)})),Err(code)=>fail(code)}}
pub(super) fn list_snapshot(state:&AppState)->Vec<Value>{load(state).map(|d|registry_public(state,&d)).unwrap_or_default()}
#[derive(Deserialize)]pub(super) struct RevokeReq{mount_id:String}
pub(super) async fn revoke(State(state):State<AppState>,Json(req):Json<RevokeReq>)->Json<Value>{
 let _gate=state.library_write.lock().await;
 let mut doc=match load(&state){Ok(d)=>d,Err(e)=>return fail(e)};
 if let Err(e)=doc.revoke(&req.mount_id){return fail(e)}
 if let Err(e)=store(&state,&doc){return fail(e)}
 clear_runtime(&state,&req.mount_id);
 if let Ok(mut m)=state.mounted_sources.write(){m.retain(|v|v["id"].as_str()!=Some(&req.mount_id));}
 Json(json!({"ok":true,"mount_id":req.mount_id,"metadata_retained":true}))
}
pub(super) async fn scan(state:AppState,req:ScanRemoteReq)->Json<Value>{
 let Some(k)=kind(&req.kind)else{return fail("mount_kind_invalid")};
 let (id,grant,source,policy)={
  let _gate=state.library_write.lock().await;
  let mut doc=match load(&state){Ok(d)=>d,Err(e)=>return fail(e)};let salt=match doc.salt(){Some(s)=>s,None=>return fail("mount_registry_invalid")};
  let req_account=match k{Kind::Webdav=>req.username.as_deref().unwrap_or(""),Kind::Alist=>req.account_profile.as_deref().unwrap_or(""),_=>req.user_id.as_deref().unwrap_or("")};
  let input=MountInput{kind:k,endpoint:&req.base_url,root:req.root_path.as_deref().unwrap_or("/"),account:req_account};
  let secret=match k{Kind::Webdav=>req.password.as_deref().unwrap_or(""),_=>req.token.as_deref().unwrap_or("")};
  if secret.len()>8192{return fail("mount_credentials_invalid")}
  let tag=match doc.credential_tag(secret){Some(t)=>t,None=>return fail("mount_registry_invalid")};
  let fresh=uuid::Uuid::new_v4().simple().to_string();
  if doc.registry.mounts.len()>=128&&req.mount_id.is_none(){return fail("mount_limit")}
  let id=match doc.registry.choose(&input,&salt,req.mount_id.as_deref(),&fresh,req.mount_new.unwrap_or(false)){
   Choice::Created(id)|Choice::Existing(id)=>id,
   Choice::NeedsExistingSelection(choices)=>return Json(json!({"ok":false,"code":"mount_selection_required","error":"已有相同地址/账号的挂载，请明确选择已有挂载或新建。","choices":choices})),
   Choice::Mismatch=>return fail("mount_scope_mismatch"),Choice::Invalid=>return fail("mount_configuration_invalid"),
  };
  let source=match adapter(&req,&id,k){Ok(a)=>a,Err(_)=>return fail("mount_configuration_invalid")};
  let prior_tag=state.mount_credential_tags.read().ok().and_then(|m|m.get(&id).cloned());
  if let Some(prior)=prior_tag{if prior!=tag{return fail("mount_credentials_changed_create_new")}}
  else if doc.registry.mounts.get(&id).is_some_and(|b|b.generation>0){
    if k==Kind::Alist||req_account.is_empty(){return fail("mount_principal_unknown_create_new")}
    if !req.confirm_same_account.unwrap_or(false){return fail("mount_reconfirm_account")}
  }
  let generation=match doc.begin(&id){Ok(g)=>g,Err(e)=>return fail(e)};
  if let Err(e)=store(&state,&doc){return fail(e)}
  clear_runtime(&state,&id);
  if let Ok(mut tags)=state.mount_credential_tags.write(){tags.insert(id.clone(),tag);}else{return fail("mount_runtime_unavailable")}
  (id.clone(),MountGrant{id,generation},source,req.options.policy(false))
 };
 let report=match source.scan_library_report(policy).await{Ok(r)=>r,Err(_)=>return fail("mount_scan_failed")};
 let _gate=state.library_write.lock().await;
 let doc=match load(&state){Ok(d)=>d,Err(e)=>return fail(e)};
 if !doc.current(&id,grant.generation){return fail("mount_revoked")}
 if state.core.persist_scoped_mount_items(&id,&report.items).is_err(){return fail("mount_persist_failed")}
 if report.state!=ScanState::Unavailable{
  if let Ok(mut rt)=state.mount_runtime.write(){rt.insert(id.clone(),ActiveMount{grant:grant.clone(),adapter:source,endpoint:req.base_url.clone(),kind:k,scan_state:report.state});}else{return fail("mount_runtime_unavailable")}
 }
 record_mounted_scan(&state,&id,&req.kind,format!("{} ({} 部)",label(&id,k),report.items.len()),report.state);
 let mut body=scan_response(report,false);body["mount_id"]=json!(id);body["generation"]=json!(grant.generation);Json(body)
}
fn detail_value(item:core_domain::MediaItem,streams:Vec<catalog::WebPlayableStream>,status:&str)->Response{
 let mut card=media_item_to_card(item);card.source_label=format!("私有片库 · {status}");card.overview=if card.overview.trim().is_empty(){status.into()}else{format!("{status}。{}",card.overview)};
 Json(json!({"ok":true,"detail":{"item":card,"episodes":[],"streams":streams,"danmaku_samples":[],"source_status":status},"hub_streams":[],"pansou_hits":[],"magnet_hits":[]})).into_response()
}
pub(super) async fn detail(state:&AppState,item:core_domain::MediaItem)->Response{
 if mount_registry::legacy_remote_source(&item.source_id){return detail_value(item,vec![],"旧挂载来源待核验；收藏与续看已保留，请重新挂载原片库")}
 let active=state.mount_runtime.read().ok().and_then(|m|m.get(&item.source_id).cloned());
 let Some(active)=active else{return detail_value(item,vec![],"挂载未验证或已撤销，请重新挂载")};
 // Jellyfin/Emby Series objects are containers, not videos. Episode or Movie only.
 if matches!(active.kind,Kind::Jellyfin|Kind::Emby)&&matches!(item.kind,MediaKind::Series|MediaKind::Anime)&&item.episode_number.is_none(){return detail_value(item,vec![],"剧集目录需选择已入库的具体分集")}
 let streams=match active.adapter.resolve_streams(&item).await{Ok(v)=>v,Err(_)=>return detail_value(item,vec![],"当前挂载未能验证该媒体路径")};
 let _gate=state.library_write.lock().await;
 if !current(state,&active.grant){return detail_value(item,vec![],"挂载已撤销或改变")}
 let mut result=Vec::new();
 for stream in streams.into_iter().take(8){
  if stream.source_id!=item.source_id{continue;}
  let same_origin_ok=active.accepts_stream_url(&stream.url)&&is_safe_public_http_url(&stream.url,true);
  // AList / OpenList `/api/fs/get` returns `raw_url` pointing directly to the mounted cloud
  // drive CDN (cross-origin public HTTP/HTTPS). Permit those exact verified public CDN links
  // under `public_scope` + `mount_grant` so revoking the mount still immediately revokes access
  // and SSRF to private/LAN IPs remains strictly blocked.
  let alist_public_cdn=!same_origin_ok&&active.kind==Kind::Alist&&is_safe_public_http_url(&stream.url,false);
  if !same_origin_ok&&!alist_public_cdn{continue;}
  let is_hls=stream.url.to_ascii_lowercase().contains(".m3u8");
  let token=register_media_token_scoped(state,stream.url,stream.headers.into_iter().collect(),same_origin_ok,alist_public_cdn,is_hls);
  if let Ok(mut map)=state.media_tokens.write(){
   if let Some(t)=map.get_mut(&token){
    t.mount_grant=Some(active.grant.clone());
    t.allow_public_mount_redirect=alist_public_cdn;
   }else{continue}
  }else{continue}
  result.push(catalog::WebPlayableStream{id:format!("mount:{}",stream.id),label:format!("{} 私有片库",code(active.kind).to_uppercase()),quality:"未实测".into(),url:format!("/api/media/{token}"),format:if is_hls{"hls".into()}else{"mp4".into()},specs:vec![],bitrate_label:"".into(),source_kind:"local".into(),note:if alist_public_cdn{"AList / OpenList 云盘直链（已校验公网目标，挂载撤销即失效）".into()}else{"当前已验证挂载的精确媒体路径；真实质量由播放器回读".into()}});
 }
 let status=if result.is_empty(){"当前挂载无已验证同源媒体链接；跨域存储/CDN需进一步授权"}else{"已验证当前挂载路径；媒体尚未起播"};
 detail_value(item,result,status)
}
