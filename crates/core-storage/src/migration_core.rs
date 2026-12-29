//! Candidate: explicit, local, bounded, sanitized Biro 1.0.15 migration.
//! No networking, sandbox access, credentials, media downloads or auto playback.
use serde_json::{json, Map, Value};
use sha2::{Digest,Sha256};
use std::collections::{BTreeMap,BTreeSet};
use serde::de::{self,Deserialize,Deserializer,MapAccess,SeqAccess,Visitor};
use std::fmt;
struct StrictJson(Value);
impl<'de> Deserialize<'de> for StrictJson {
 fn deserialize<D:Deserializer<'de>>(d:D)->Result<Self,D::Error>{
  struct V;
  impl<'de> Visitor<'de> for V {
   type Value=StrictJson;
   fn expecting(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{f.write_str("JSON with unique object keys")}
   fn visit_bool<E:de::Error>(self,v:bool)->Result<Self::Value,E>{Ok(StrictJson(json!(v)))}
   fn visit_i64<E:de::Error>(self,v:i64)->Result<Self::Value,E>{Ok(StrictJson(json!(v)))}
   fn visit_u64<E:de::Error>(self,v:u64)->Result<Self::Value,E>{Ok(StrictJson(json!(v)))}
   fn visit_f64<E:de::Error>(self,v:f64)->Result<Self::Value,E>{if v.is_finite(){Ok(StrictJson(json!(v)))}else{Err(E::custom("non-finite number"))}}
   fn visit_str<E:de::Error>(self,v:&str)->Result<Self::Value,E>{Ok(StrictJson(json!(v)))}
   fn visit_string<E:de::Error>(self,v:String)->Result<Self::Value,E>{Ok(StrictJson(json!(v)))}
   fn visit_none<E:de::Error>(self)->Result<Self::Value,E>{Ok(StrictJson(Value::Null))}
   fn visit_unit<E:de::Error>(self)->Result<Self::Value,E>{Ok(StrictJson(Value::Null))}
   fn visit_seq<A:SeqAccess<'de>>(self,mut a:A)->Result<Self::Value,A::Error>{
    let mut out=Vec::new();while let Some(StrictJson(v))=a.next_element()?{out.push(v)}
    Ok(StrictJson(Value::Array(out)))
   }
   fn visit_map<A:MapAccess<'de>>(self,mut a:A)->Result<Self::Value,A::Error>{
    let mut out=Map::new();while let Some((k,StrictJson(v)))=a.next_entry::<String,StrictJson>()?{
     if out.insert(k,v).is_some(){return Err(de::Error::custom("duplicate JSON key"))}
    }
    Ok(StrictJson(Value::Object(out)))
   }
  }
  d.deserialize_any(V)
 }
}
fn parse_strict(input:&[u8])->Result<Value,&'static str>{
 serde_json::from_slice::<StrictJson>(input).map(|v|v.0).map_err(|_|"invalid_json")
}
pub const FORMAT:&str="biro.parallel.migration";
pub const MAX_BYTES:usize=4*1024*1024;
const MAX_ROWS:usize=500;
const MAX_TEXT:usize=2048;

#[derive(Clone,Copy,Debug)]
pub struct Selection{
 pub favorites:bool,pub preferences:bool,pub resume_history:bool,pub taste:bool,
}
impl Default for Selection{
 fn default()->Self{Self{favorites:true,preferences:true,resume_history:false,taste:false}}
}
fn fail(code:&'static str)->Result<Value,&'static str>{Err(code)}
fn safe_text(s:&str,max:usize)->bool{
 let lower=s.to_ascii_lowercase();
 let apparent_secret_or_address=["://","token=","password=","authorization:","bearer ","fid_token","magnet:?","content:","file:"].iter().any(|x|lower.contains(x));
 !apparent_secret_or_address&&!s.trim().is_empty()&&s.len()<=max&&!s.chars().any(|c|c.is_control()||matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{200e}'|'\u{200f}'))
}
fn safe_key(s:&str)->bool{
 safe_text(s,256)&&!matches!(s,"__proto__"|"constructor"|"prototype")&&
 !s.contains("://")&&!s.contains('@')&&!s.contains('?')&&!s.contains('#')&&!s.contains('\\')
}
fn safe_id(s:&str)->bool{
 safe_key(s)&&!s.starts_with('/')&&!s.starts_with("file:")&&!s.starts_with("content:")&&!s.starts_with("magnet:")
}
fn canon(v:&Value)->Value{
 match v{
  Value::Object(m)=>{let sorted=m.iter().map(|(k,v)|(k.clone(),canon(v))).collect::<BTreeMap<_,_>>();Value::Object(sorted.into_iter().collect())},
  Value::Array(a)=>Value::Array(a.iter().map(canon).collect()),
  _=>v.clone()
 }
}
fn hash(v:&Value)->String{
 let bytes=serde_json::to_vec(&canon(v)).expect("JSON Value serialization");
 format!("{:x}",Sha256::digest(bytes))
}
fn allowed_string(value:Option<&Value>,max:usize)->Option<Value>{
 let s=value?.as_str()?;safe_text(s,max).then(||Value::String(s.to_owned()))
}
fn list_strings(value:Option<&Value>,max_items:usize,max_bytes:usize)->Result<Option<Value>,&'static str>{
 let Some(v)=value else{return Ok(None)};
 let a=v.as_array().ok_or("invalid_text_list")?;
 if a.len()>max_items{return Err("text_list_too_large")}
 let mut seen=BTreeSet::new();let mut out=Vec::new();
 for e in a{
  let s=e.as_str().filter(|s|safe_text(s,max_bytes)).ok_or("invalid_text_list_entry")?;
  if seen.insert(s){out.push(Value::String(s.to_owned()))}
 }
 Ok(Some(Value::Array(out)))
}
fn allowed_num(v:Option<&Value>,min:f64,max:f64)->Option<Value>{
 let v=v?;let n=v.as_f64()?;(n.is_finite()&&n>=min&&n<=max).then(||v.clone())
}
fn card(row:&Value,resume:bool)->Result<Value,&'static str>{
 let obj=row.as_object().ok_or("invalid_card")?;
 let id=obj.get("id").and_then(Value::as_str).filter(|s|safe_id(s)).ok_or("invalid_card_id")?;
 let title=obj.get("title").and_then(Value::as_str).filter(|s|safe_text(s,512)).ok_or("invalid_card_title")?;
 let kind=obj.get("kind").and_then(Value::as_str).filter(|s|matches!(*s,"movie"|"series"|"anime"|"variety")).ok_or("invalid_card_kind")?;
 let mut out=Map::new();out.insert("id".into(),json!(id));out.insert("title".into(),json!(title));out.insert("kind".into(),json!(kind));
 if let Some(y)=obj.get("year").and_then(|v|v.as_str().map(ToOwned::to_owned).or_else(||v.as_u64().map(|n|n.to_string()))){
  if y.len()==4&&y.parse::<u16>().is_ok_and(|n|(1888..=2100).contains(&n)){out.insert("year".into(),json!(y));}
 }
 if let Some(v)=allowed_num(obj.get("rating"),0.0,10.0){out.insert("rating".into(),v);}
 if let Some(v)=list_strings(obj.get("genres"),32,128)?{out.insert("genres".into(),v);}
 // No URLs, raw filesystem paths, share tokens, source config or replay payloads.
 for (key,max) in [("overview",MAX_TEXT),("runtime",128),("original_title",512)]{
  if let Some(v)=allowed_string(obj.get(key),max){out.insert(key.into(),v);}
 }
 // All legacy identity records need the current catalog to recheck the work;
 // old favorites are metadata, not permission to play an arbitrary same-title item.
 out.insert("migrationNeedsRecheck".into(),json!(true));
 if resume{
  let pos=allowed_num(obj.get("positionSec"),0.0,604800.0).ok_or("invalid_resume_position")?;
  let dur=allowed_num(obj.get("durationSec"),0.0,604800.0).ok_or("invalid_resume_duration")?;
  if pos.as_f64().unwrap()>dur.as_f64().unwrap(){return Err("resume_position_exceeds_duration")}
  let ts=obj.get("updatedAt").and_then(Value::as_u64).filter(|n|*n<=9007199254740991).ok_or("invalid_resume_timestamp")?;
  out.insert("positionSec".into(),pos);out.insert("durationSec".into(),dur);out.insert("updatedAt".into(),json!(ts));
  if let Some(n)=obj.get("episodeIdx").and_then(Value::as_u64).filter(|n|*n<=10000){out.insert("episodeIdx".into(),json!(n));}
  if let Some(v)=allowed_string(obj.get("episodeLabel"),128){out.insert("episodeLabel".into(),v);}
  if let Some(v)=allowed_num(obj.get("pct"),0.0,100.0){out.insert("pct".into(),v);}
  if let Some(s)=obj.get("matchedCardId").and_then(Value::as_str).filter(|s|safe_id(s)){out.insert("matchedCardId".into(),json!(s));}
  // A legacy array offset is display metadata only. Never resume a different
  // numbered episode or synthetic hub stream without the new detail resolver
  // and a user-confirmed match. No playable URL / credentials transferred.
 }
 Ok(Value::Object(out))
}
fn cards(src:&Value,key:&str,resume:bool)->Result<Value,&'static str>{
 let a=src.get(key).and_then(Value::as_array).ok_or("invalid_card_list")?;
 if a.len()>MAX_ROWS{return Err("card_list_limit")}
 let mut output=Vec::new();let mut seen=BTreeMap::<String,Value>::new();
 for row in a{
  let row=card(row,resume)?;let id=row["id"].as_str().unwrap().to_owned();
  if let Some(old)=seen.get(&id){if old!=&row{return Err("conflicting_duplicate_id")}continue;}
  seen.insert(id,row.clone());output.push(row);
 }
 Ok(Value::Array(output))
}
fn settings(src:&Value)->Result<Value,&'static str>{
 let m=src.get("settings").and_then(Value::as_object).ok_or("invalid_settings")?;
 let mut out=Map::new();
 for key in ["reducedMotion","hoverSheen","filterLowQuality","defaultDeband","autoPlayNext","rememberProgress","showOneShotHints","danmakuEnabled","showGeekOsd"]{
  if let Some(v)=m.get(key).and_then(Value::as_bool){out.insert(key.into(),json!(v));}
 }
 if let Some(v)=m.get("theme").and_then(Value::as_str).filter(|s|matches!(*s,"dark"|"light"|"auto"|"system")){out.insert("theme".into(),json!(v));}
 for (k,lo,hi) in [("danmakuOpacity",0.0,1.0),("danmakuFontSize",10.0,72.0),("danmakuArea",0.0,1.0)]{
  if let Some(v)=allowed_num(m.get(k),lo,hi){out.insert(k.into(),v);}
 }
 // No old ad-filtering defaults, paths, model provider, device name, sync endpoints,
 // authorization or runtime-specific GPU configuration are auto-applied.
 Ok(Value::Object(out))
}
fn taste(src:&Value)->Result<Value,&'static str>{
 let m=src.get("taste").and_then(Value::as_object).ok_or("invalid_taste")?;
 let mut out=Map::new();
 for key in ["kind_weights","sub_weights","genre_weights","region_weights"]{
  if let Some(v)=m.get(key){
   let weights=v.as_object().ok_or("invalid_taste_weights")?;
   if weights.len()>MAX_ROWS{return Err("taste_size_limit")}
   let mut actual=Map::new();
   for (label,val) in weights{
    if !safe_key(label){return Err("invalid_taste_key")}
    actual.insert(label.clone(),allowed_num(Some(val),-10000.0,10000.0).ok_or("invalid_taste_weight")?);
   }
   out.insert(key.into(),Value::Object(actual));
  }
 }
 for key in ["disliked_ids","disliked_titles"]{
  if let Some(v)=list_strings(m.get(key),300,256)?{
   if v.as_array().unwrap().iter().any(|x|!safe_key(x.as_str().unwrap())){return Err("invalid_taste_entry")}
   out.insert(key.into(),v);
  }
 }
 Ok(Value::Object(out))
}
pub fn make_package(input:&[u8],pick:Selection)->Result<Value,&'static str>{
 if input.len()>MAX_BYTES{return fail("input_size_limit")}
 let parsed=parse_strict(input)?;
 if !parsed.is_object()||parsed.get("ok").is_some_and(|v|v.as_bool()!=Some(true)){return fail("invalid_legacy_wrapper")}
 let legacy=parsed.get("backup").unwrap_or(&parsed);
 if legacy["app"]!="Biro"||legacy["version"]!=1{return fail("unsupported_legacy_schema")}
 let mut body=Map::new();
 if pick.favorites{body.insert("favorites".into(),cards(legacy,"favorites",false)?);}
 if pick.resume_history{body.insert("continueWatching".into(),cards(legacy,"continueWatching",true)?);}
 if pick.preferences{body.insert("settings".into(),settings(legacy)?);}
 if pick.taste{body.insert("taste".into(),taste(legacy)?);}
 let payload=Value::Object(body);
 let material=json!({"format":FORMAT,"version":1,"source":{"app":"Biro","legacy_backup_version":1,"package":"io.biro.cinema","mode":"user_selected_v1_export"},"payload":payload});
 let mut result=material.clone();result["sha256"]=json!(hash(&material));
 Ok(result)
}
/// A sanitized package can be safely re-opened after restart. Re-select only
/// present categories; never expand scope or trust a malformed checksum.
pub fn preview_package(input:&[u8],pick:Selection)->Result<Value,&'static str>{
 if input.len()>MAX_BYTES{return fail("input_size_limit")}
 let parsed=parse_strict(input)?;
 if parsed.get("format").is_none(){return make_package(input,pick)}
 let verified=verify_package(input)?;
 let mut legacy=verified["payload"].clone();legacy["app"]=json!("Biro");legacy["version"]=json!(1);
 let chosen=Selection{favorites:pick.favorites&&legacy.get("favorites").is_some(),
  preferences:pick.preferences&&legacy.get("settings").is_some(),
  resume_history:pick.resume_history&&legacy.get("continueWatching").is_some(),
  taste:pick.taste&&legacy.get("taste").is_some()};
 make_package(&serde_json::to_vec(&legacy).map_err(|_|"invalid_payload")?,chosen)
}
pub fn verify_package(input:&[u8])->Result<Value,&'static str>{
 if input.len()>MAX_BYTES{return fail("input_size_limit")}
 let mut v=parse_strict(input)?;
 let obj=v.as_object_mut().ok_or("invalid_package")?;
 let digest=obj.remove("sha256").and_then(|v|v.as_str().map(ToOwned::to_owned)).ok_or("missing_checksum")?;
 if obj.len()!=4||digest.len()!=64||hash(&v)!=digest||v["format"]!=FORMAT||v["version"]!=1||
    v["source"]!=json!({"app":"Biro","legacy_backup_version":1,"package":"io.biro.cinema","mode":"user_selected_v1_export"}){
   return fail("invalid_checksum_or_schema")
 }
 // Hash alone detects accidental corruption, not an attacker's validly rehashed
 // JSON. Reconstruct the allowlisted payload and require exact equality.
 let payload=v["payload"].as_object().ok_or("invalid_payload")?;
 if payload.keys().any(|k|!matches!(k.as_str(),"favorites"|"continueWatching"|"taste"|"settings")){return fail("forbidden_field")}
 let mut old=v["payload"].clone();old["app"]=json!("Biro");old["version"]=json!(1);
 let pick=Selection{favorites:payload.contains_key("favorites"),preferences:payload.contains_key("settings"),resume_history:payload.contains_key("continueWatching"),taste:payload.contains_key("taste")};
 let canonical=make_package(&serde_json::to_vec(&old).map_err(|_|"invalid_payload")?,pick)?;
 if canonical["payload"]!=v["payload"]||canonical["sha256"]!=digest{return fail("noncanonical_or_forbidden_payload")}
 Ok(canonical)
}
#[derive(Clone,Debug,PartialEq)]
pub struct Snapshot{pub library:Value,pub preferences:Value,pub receipts:Value}
#[derive(Clone,Debug)]
pub struct Plan{pub next:Snapshot,pub receipt:Value,pub no_op:bool}
fn snapshot_hash(s:&Snapshot)->String{hash(&json!([&s.library,&s.preferences]))}
fn local_array<'a>(v:&'a Value,key:&str)->Result<&'a Vec<Value>,&'static str>{
 v.get(key).and_then(Value::as_array).ok_or("invalid_local_library")
}
fn year(v:&Value)->Option<u16>{v.as_str().and_then(|s|s.parse().ok()).or_else(||v.as_u64().and_then(|n|u16::try_from(n).ok())).filter(|n|(1888..=2100).contains(n))}
fn conflicting_work(a:&Value,b:&Value)->bool{
 a["kind"].as_str().zip(b["kind"].as_str()).is_some_and(|(x,y)|x!=y)||
 year(&a["year"]).zip(year(&b["year"])).is_some_and(|(x,y)|x!=y)
}
fn valid_local_library(v:&Value)->bool{
 let Some(fav)=v.get("favorites").and_then(Value::as_array) else{return false};
 let visible:BTreeSet<_>=fav.iter().filter_map(|c|c["id"].as_str()).filter(|id|!id.is_empty()).collect();
 if visible.len()!=fav.len() || v.get("continueWatching").and_then(Value::as_array).is_none(){return false}
 v.get("favoriteVersions").is_none_or(|raw|raw.as_object().is_some_and(|versions|versions.iter().all(|(id,row)|
  !id.is_empty()&&row["revision"].as_u64().is_some_and(|n|n>0&&n<u64::MAX)&&row["deleted"].as_bool()==Some(!visible.contains(id.as_str())))))
}
pub fn plan_import(current:&Snapshot,package_bytes:&[u8],replace_preferences:bool)->Result<Plan,&'static str>{
 let p=verify_package(package_bytes)?;
 let digest=p["sha256"].as_str().unwrap();
 let mut ledger=current.receipts.as_object().ok_or("invalid_local_receipts")?.clone();
 if let Some(old)=ledger.get(digest){return Ok(Plan{next:current.clone(),receipt:old["summary"].clone(),no_op:true})}
 if !current.preferences.is_object()||!valid_local_library(&current.library){return Err("invalid_local_state")}
 if ledger.len()>=8{return Err("migration_receipt_limit")}
 if serde_json::to_vec(&json!([&current.library,&current.preferences,&current.receipts])).map_err(|_|"invalid_local_state")?.len()>16*1024*1024{return Err("rollback_snapshot_size_limit")}
 let pre_receipts_digest=hash(&current.receipts);
 let before_digest=snapshot_hash(current);
 let mut next=current.clone();let payload=&p["payload"];
 let mut n_fav=0usize;let mut n_history=0usize;let mut conflicts=Vec::<Value>::new();
 if let Some(items)=payload["favorites"].as_array(){
  let existing=local_array(&next.library,"favorites")?.clone();let mut merged=existing.clone();
  let versions=next.library.get("favoriteVersions").and_then(Value::as_object);
  for entry in items{
   let id=entry["id"].as_str().unwrap();
   if let Some(prev)=existing.iter().find(|v|v["id"]==entry["id"]){
    if conflicting_work(prev,entry){conflicts.push(json!({"category":"favorite","id":id,"reason":"identity_conflict"}));}
    continue;
   }
   if versions.and_then(|m|m.get(id)).is_some_and(|v|v["deleted"].as_bool()==Some(true)){
    conflicts.push(json!({"category":"favorite","id":id,"reason":"local_tombstone"}));continue;
   }
   merged.push(entry.clone());n_fav+=1;
  }
  next.library["favorites"]=Value::Array(merged);
 }
 if let Some(items)=payload["continueWatching"].as_array(){
  let mut merged=local_array(&next.library,"continueWatching")?.clone();
  for entry in items{
   if let Some(i)=merged.iter().position(|v|v["id"]==entry["id"]){
    if conflicting_work(&merged[i],entry){conflicts.push(json!({"category":"resume","id":entry["id"],"reason":"identity_conflict"}));continue;}
    if entry["updatedAt"].as_u64().unwrap()>merged[i]["updatedAt"].as_u64().unwrap_or(0){merged[i]=entry.clone();n_history+=1;}
   }else{merged.push(entry.clone());n_history+=1;}
  }
  merged.sort_by(|a,b|b["updatedAt"].as_u64().unwrap_or(0).cmp(&a["updatedAt"].as_u64().unwrap_or(0))
   .then_with(||a["id"].as_str().cmp(&b["id"].as_str())));
  // No silent truncation; a production UI can paginate after import.
  next.library["continueWatching"]=Value::Array(merged);
 }
 let mut n_prefs=0usize;
 if let Some(incoming)=payload["settings"].as_object(){
  let dest=next.preferences.as_object_mut().ok_or("invalid_local_prefs")?;
  for (k,v) in incoming{if replace_preferences||!dest.contains_key(k){if dest.get(k)!=Some(v){dest.insert(k.clone(),v.clone());n_prefs+=1;}}}
 }
 if let Some(t)=payload.get("taste"){
  if next.library.get("taste").and_then(Value::as_object).is_none_or(|m|m.is_empty()) {next.library["taste"]=t.clone();}
  else if next.library["taste"]!=*t{conflicts.push(json!({"category":"taste","reason":"local_preferences_exist"}));}
 }
 let post=snapshot_hash(&next);
 let summary=json!({"digest":digest,"favorites_added":n_fav,"history_added_or_updated":n_history,"preferences_changed":n_prefs,
  "manual_review":conflicts,"credentials_imported":0,"legacy_private_fields_imported":0,"resume_requires_detail_recheck":true});
 // Snapshot is only for local rollback inside the new app, never part of export.
 // Store atomically with the writes and post-image checksum.
 ledger.insert(digest.to_owned(),json!({"summary":summary,"before":{"library":current.library,"preferences":current.preferences},"before_digest":before_digest,"post_digest":post,"pre_receipts_digest":pre_receipts_digest}));
 next.receipts=Value::Object(ledger);
 Ok(Plan{next,receipt:summary,no_op:false})
}
pub fn plan_rollback(current:&Snapshot,digest:&str)->Result<Snapshot,&'static str>{
 let mut ledger=current.receipts.as_object().ok_or("invalid_local_receipts")?.clone();
 let receipt=ledger.get(digest).ok_or("unknown_migration_receipt")?;
 if receipt["post_digest"].as_str()!=Some(snapshot_hash(current).as_str()){return Err("post_import_state_changed")}
 let before=Snapshot{library:receipt["before"]["library"].clone(),preferences:receipt["before"]["preferences"].clone(),receipts:json!({})};
 if receipt["before_digest"].as_str()!=Some(snapshot_hash(&before).as_str()){return Err("damaged_rollback_snapshot")}
 let expected_ledger=receipt["pre_receipts_digest"].as_str().ok_or("damaged_rollback_snapshot")?.to_owned();
 ledger.remove(digest);
 if hash(&Value::Object(ledger.clone()))!=expected_ledger{return Err("later_migration_exists")}
 Ok(Snapshot{receipts:Value::Object(ledger),..before})
}
