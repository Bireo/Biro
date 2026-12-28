use serde_json::{json,Value};
use crate::db::LocalDatabase;
use crate::migration_core::*;
const LIB:&str="user_library_state_v1";
const PREF:&str="user_preferences";
const RECEIPTS:&str="parallel_migration_receipts_v1";
fn blank()->Snapshot{Snapshot{library:json!({"favorites":[],"continueWatching":[],"taste":{},"updatedAt":0}),preferences:json!({}),receipts:json!({})}}
fn read(c:&LocalDatabase)->Result<Snapshot,String>{
 let b=blank();Ok(Snapshot{library:c.get_setting(LIB).map_err(|e|e.to_string())?.unwrap_or(b.library),preferences:c.get_setting(PREF).map_err(|e|e.to_string())?.unwrap_or(b.preferences),receipts:c.get_setting(RECEIPTS).map_err(|e|e.to_string())?.unwrap_or(b.receipts)})
}
fn write(c:&LocalDatabase,k:&str,v:&Value)->Result<(),String>{c.set_setting(k,v).map_err(|e|e.to_string())}
fn write_snapshot(c:&LocalDatabase,s:&Snapshot)->Result<(),String>{write(c,LIB,&s.library)?;write(c,PREF,&s.preferences)?;write(c,RECEIPTS,&s.receipts)}
fn import(c:&LocalDatabase,data:&[u8],replace:bool)->Result<Plan,String>{c.import_parallel_migration(data,replace).map_err(|e|match e{crate::StorageError::Sync(s)=>s,_=>e.to_string()})}
fn rollback(c:&LocalDatabase,digest:&str)->Result<(),String>{c.rollback_parallel_migration(digest).map_err(|e|match e{crate::StorageError::Sync(s)=>s,_=>e.to_string()})}
fn fixture()->Value{
 json!({"app":"Biro","version":1,"exported_at":"2026-12-28T01:00:00Z",
 "favorites":[{"id":"vod:series:synthetic","title":"自制合成剧","kind":"series","year":"2024","rating":7.5,"genres":["自制"],"poster_url":"https://fixture.invalid/secret?token=NEVER_MIGRATE","local_path":"private"}],
 "continueWatching":[{"id":"vod:series:synthetic","title":"自制合成剧","kind":"series","year":"2024","episodeIdx":8,"episodeLabel":"第9集","positionSec":35,"durationSec":100,"updatedAt":1700000000000u64,"pct":35,"hubReplay":{"selected_file":{"fid_token":"NEVER_MIGRATE"},"share_url":"https://fixture.invalid/secret"},"url":"https://fixture.invalid/secret"}],
 "settings":{"theme":"dark","reducedMotion":true,"danmakuFontSize":18,"scrubM3u8Ads":true,"aiPackDir":"NEVER_MIGRATE","password":"NEVER_MIGRATE"},
 "taste":{"genre_weights":{"合成":3},"disliked_ids":["vod:movie:fixture"],"disliked_titles":["自制片"]},
 "sync_config":{"webdav_url":"https://fixture.invalid/private","username":"NEVER_MIGRATE","password":"NEVER_MIGRATE","auto_sync":true},
 "searchHistory":["NEVER_MIGRATE"],"localStorage":{"secret":"NEVER_MIGRATE"}})
}
fn pkg(pick:Selection)->Vec<u8>{
 serde_json::to_vec(&make_package(&serde_json::to_vec(&fixture()).unwrap(),pick).unwrap()).unwrap()
}
#[test]fn default_excludes_secrets_view_history_and_paths(){
 let bytes=pkg(Selection::default());let text=String::from_utf8(bytes.clone()).unwrap();
 assert!(!text.contains("NEVER_MIGRATE"));assert!(!text.contains("https://"));assert!(!text.contains("sync_config"));
 let p=verify_package(&bytes).unwrap();
 assert!(p["payload"].get("continueWatching").is_none());assert!(p["payload"].get("taste").is_none());
 assert_eq!(p["payload"]["favorites"][0]["title"],"自制合成剧");
 assert_eq!(p["payload"]["settings"]["theme"],"dark");
 assert!(p["payload"]["settings"].get("scrubM3u8Ads").is_none());
}
#[test]fn explicit_history_remembers_label_position_but_never_replay_token(){
 let p=verify_package(&pkg(Selection{resume_history:true,taste:true,..Selection::default()})).unwrap();
 let e=&p["payload"]["continueWatching"][0];assert_eq!(e["episodeLabel"],"第9集");assert_eq!(e["episodeIdx"],8);
 assert_eq!(e["positionSec"],35);assert_eq!(e["migrationNeedsRecheck"],true);assert!(e.get("hubReplay").is_none());
 assert_eq!(p["payload"]["taste"]["genre_weights"]["合成"],3);
}
#[test]fn malformed_version_duplicate_and_size_fail_before_state_changes(){
 let mut old=fixture();old["version"]=json!(2);
 assert_eq!(make_package(&serde_json::to_vec(&old).unwrap(),Selection::default()),Err("unsupported_legacy_schema"));
 let mut old=fixture();let duplicate=json!({"id":"vod:series:synthetic","title":"same id different year","kind":"series","year":"2025"});
 old["favorites"].as_array_mut().unwrap().push(duplicate);
 assert_eq!(make_package(&serde_json::to_vec(&old).unwrap(),Selection::default()),Err("conflicting_duplicate_id"));
 let mut old=fixture();old["favorites"][0]["id"]=json!("https://fixture.invalid?token=secret");
 assert_eq!(make_package(&serde_json::to_vec(&old).unwrap(),Selection::default()),Err("invalid_card_id"));
 assert_eq!(make_package(&vec![b' ';MAX_BYTES+1],Selection::default()),Err("input_size_limit"));
 let mut old=fixture();old["continueWatching"][0]["positionSec"]=json!(200);
 assert_eq!(make_package(&serde_json::to_vec(&old).unwrap(),Selection{resume_history:true,..Selection::default()}),Err("resume_position_exceeds_duration"));
 let mut p:Value=serde_json::from_slice(&pkg(Selection::default())).unwrap();p["payload"]["favorites"][0]["title"]=json!("tampered");
 assert_eq!(verify_package(&serde_json::to_vec(&p).unwrap()),Err("invalid_checksum_or_schema"));
}
#[test]fn digest_recomputed_does_not_allow_secret_injected(){
 use sha2::{Digest,Sha256};
 let mut p:Value=serde_json::from_slice(&pkg(Selection::default())).unwrap();
 p["payload"]["favorites"][0]["hubReplay"]=json!({"token":"never accepted"});
 p.as_object_mut().unwrap().remove("sha256");
 let bytes=serde_json::to_vec(&p).unwrap(); // serde_json map sorted (same canonical representation)
 p["sha256"]=json!(format!("{:x}",Sha256::digest(bytes)));
 assert_eq!(verify_package(&serde_json::to_vec(&p).unwrap()),Err("noncanonical_or_forbidden_payload"));
}
#[test]fn real_sqlite_roundtrip_idempotent_and_rollback(){
 let c=LocalDatabase::open_in_memory().unwrap();let before=read(&c).unwrap();
 let bytes=pkg(Selection{resume_history:true,..Selection::default()});
 let first=import(&c,&bytes,false).unwrap();assert_eq!(first.receipt["favorites_added"],1);
 assert_eq!(first.receipt["history_added_or_updated"],1);assert_eq!(&read(&c).unwrap(),&first.next);
 let again=import(&c,&bytes,false).unwrap();assert!(again.no_op);assert_eq!(again.next,first.next);
 let digest=first.receipt["digest"].as_str().unwrap();rollback(&c,digest).unwrap();assert_eq!(read(&c).unwrap(),before);
 assert!(!import(&c,&bytes,false).unwrap().no_op);
}
#[test]fn sqlite_failure_rolls_back_all_rows(){
 let c=LocalDatabase::open_in_memory().unwrap();let start=read(&c).unwrap();
 c.with_conn(|conn|{conn.execute_batch("CREATE TRIGGER refuse_migration_receipt BEFORE INSERT ON kv_settings WHEN NEW.key='parallel_migration_receipts_v1' BEGIN SELECT RAISE(ABORT,'synthetic write failure');END;")?;Ok(())}).unwrap();
 assert!(import(&c,&pkg(Selection::default()),false).is_err());assert_eq!(read(&c).unwrap(),start);
 assert_eq!(c.with_conn(|conn|Ok(conn.query_row("SELECT COUNT(*) FROM kv_settings",[],|r|r.get::<_,i64>(0))?)).unwrap(),0);
}
#[test]fn current_state_newer_history_tombstones_and_identity_conflict_protected(){
 let c=LocalDatabase::open_in_memory().unwrap();
 let mut before=blank();before.library["favoriteVersions"]["vod:series:synthetic"]=json!({"revision":9,"deleted":true});
 before.library["continueWatching"]=json!([{"id":"vod:series:synthetic","title":"different release","kind":"series","year":"2025","positionSec":80,"updatedAt":1800000000000u64}]);
 before.preferences["theme"]=json!("light");write_snapshot(&c,&before).unwrap();
 let bytes=pkg(Selection{resume_history:true,..Selection::default()});
 let p=import(&c,&bytes,false).unwrap();assert_eq!(p.receipt["favorites_added"],0);assert_eq!(p.receipt["history_added_or_updated"],0);
 assert_eq!(p.next.library["favoriteVersions"]["vod:series:synthetic"]["deleted"],true);
 assert_eq!(p.next.library["continueWatching"][0]["positionSec"],80);assert_eq!(p.next.preferences["theme"],"light");
 assert_eq!(p.receipt["manual_review"].as_array().unwrap().len(),2);
 // Subsequent local edit must not be destroyed by rollback.
 write(&c,PREF,&json!({"theme":"system"})).unwrap();
 assert_eq!(rollback(&c,p.receipt["digest"].as_str().unwrap()),Err("post_import_state_changed".to_owned()));
 assert_eq!(read(&c).unwrap().preferences["theme"],"system");
}
#[test]fn distinct_old_ids_and_duplicate_exact_cards_are_preserved_without_fuzzy_merge(){
 let mut old=fixture();let a=old["favorites"][0].clone();old["favorites"].as_array_mut().unwrap().push(a);
 old["favorites"].as_array_mut().unwrap().push(json!({"id":"vod:series:other","kind":"series","title":"自制合成剧","year":"2025"}));
 let p=make_package(&serde_json::to_vec(&old).unwrap(),Selection::default()).unwrap();
 assert_eq!(p["payload"]["favorites"].as_array().unwrap().len(),2);
 let c=LocalDatabase::open_in_memory().unwrap();
 let applied=import(&c,&serde_json::to_vec(&p).unwrap(),false).unwrap();assert_eq!(applied.receipt["favorites_added"],2);
}
#[test]fn explicit_user_preference_replace_and_receipt_survive_reopen(){
 let dir=tempfile::tempdir().unwrap();
 let path=dir.path().join("roundtrip.sqlite");
 let bytes=pkg(Selection::default());let digest;
 {
  let c=LocalDatabase::open(&path).unwrap();write(&c,PREF,&json!({"theme":"light"})).unwrap();
  let p=import(&c,&bytes,true).unwrap();assert_eq!(p.next.preferences["theme"],"dark");digest=p.receipt["digest"].as_str().unwrap().to_owned();
 }
 {
  let c=LocalDatabase::open(&path).unwrap();assert!(import(&c,&bytes,false).unwrap().no_op);rollback(&c,&digest).unwrap();assert_eq!(read(&c).unwrap().preferences["theme"],"light");
 }
}


#[test]fn duplicate_json_keys_are_rejected_before_checksum_or_import(){
 let bytes=br#"{"app":"Biro","version":1,"favorites":[],"favorites":[],"settings":{}}"#;
 assert_eq!(make_package(bytes,Selection::default()),Err("invalid_json"));
}
#[test]fn rollback_cannot_erase_a_later_receipt_even_if_later_import_had_no_data_changes(){
 let c=LocalDatabase::open_in_memory().unwrap();
 let p1=import(&c,&pkg(Selection::default()),false).unwrap();
 let p2=import(&c,&pkg(Selection{favorites:true,preferences:false,resume_history:false,taste:false}),false).unwrap();
 assert_eq!(p2.receipt["favorites_added"],0);
 assert_eq!(rollback(&c,p1.receipt["digest"].as_str().unwrap()),Err("later_migration_exists".to_owned()));
 rollback(&c,p2.receipt["digest"].as_str().unwrap()).unwrap();
 rollback(&c,p1.receipt["digest"].as_str().unwrap()).unwrap();
 assert_eq!(read(&c).unwrap(),blank());
}

#[test]fn optional_text_never_carries_obvious_secret_urls(){
 let mut old=fixture();old["favorites"][0]["overview"]=json!("https://fixture.invalid?token=NEVER_MIGRATE");
 let package=make_package(&serde_json::to_vec(&old).unwrap(),Selection::default()).unwrap();
 assert!(package["payload"]["favorites"][0].get("overview").is_none());
 assert!(!serde_json::to_string(&package).unwrap().contains("NEVER_MIGRATE"));
}

#[test]fn receipt_listing_never_exposes_rollback_private_snapshot(){
 let c=LocalDatabase::open_in_memory().unwrap();
 let applied=import(&c,&pkg(Selection::default()),false).unwrap();
 let items=c.list_parallel_migration_receipts().unwrap();assert_eq!(items.len(),1);
 assert_eq!(items[0]["digest"],applied.receipt["digest"]);assert_eq!(items[0]["rollback_allowed"],true);
 assert!(items[0].get("before").is_none());assert!(items[0].get("preferences").is_none());
 write(&c,PREF,&json!({"theme":"system"})).unwrap();
 assert_eq!(c.list_parallel_migration_receipts().unwrap()[0]["rollback_allowed"],false);
}

#[test]fn verified_sanitized_package_can_reopen_with_narrower_scope(){
 let raw=pkg(Selection{resume_history:true,taste:true,..Selection::default()});
 let new=preview_package(&raw,Selection::default()).unwrap();
 assert!(new["payload"].get("continueWatching").is_none());assert!(new["payload"].get("taste").is_none());
 assert!(new["payload"]["favorites"][0]["migrationNeedsRecheck"].as_bool().unwrap());
 let selected=preview_package(&serde_json::to_vec(&new).unwrap(),Selection{resume_history:true,taste:true,..Selection::default()}).unwrap();
 assert!(selected["payload"].get("continueWatching").is_none());assert!(selected["payload"].get("taste").is_none());
}
