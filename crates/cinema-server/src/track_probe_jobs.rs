use crate::subtitles::MediaTrackProbe;
use serde_json::{json,Value};
use std::{collections::{HashMap,HashSet},sync::{Arc,Mutex,atomic::{AtomicBool,AtomicUsize,Ordering}},time::{Duration,Instant}};
use tokio::sync::{Semaphore,OwnedSemaphorePermit};

const MAX_JOBS:usize=128;
const MAX_CLIENTS:usize=32;
const READY_TTL:Duration=Duration::from_secs(120);
const FAILED_TTL:Duration=Duration::from_secs(12);
const ACTIVE_TTL:Duration=Duration::from_secs(90);
#[derive(Clone)]
pub struct TrackProbeRegistry { entries:Arc<Mutex<HashMap<String,Entry>>>, permits:Arc<Semaphore>, cancelled_clients:Arc<Mutex<HashMap<(String,String),Instant>>> }
#[derive(Clone)]
enum Phase{Verifying,Probing,Ready(MediaTrackProbe),Failed(&'static str),Unavailable}
impl Phase{
 fn active(&self)->bool{matches!(self,Self::Verifying|Self::Probing)}
 fn ttl(&self)->Duration{if self.active(){ACTIVE_TTL}else if matches!(self,Self::Ready(_)){READY_TTL}else{FAILED_TTL}}
}
struct Entry{ id:String, generation:String, clients:HashSet<String>,cancel:Arc<AtomicBool>,spawns:Arc<AtomicUsize>,phase:Phase,updated:Instant }
pub struct Work {pub id:String,pub cancel:Arc<AtomicBool>,pub spawns:Arc<AtomicUsize>,pub _permit:OwnedSemaphorePermit}
impl Default for TrackProbeRegistry{fn default()->Self{Self{entries:Arc::new(Mutex::new(HashMap::new())),permits:Arc::new(Semaphore::new(2)),cancelled_clients:Arc::new(Mutex::new(HashMap::new()))}}}
impl Entry{
 fn response(&self)->Value{
  let (state,ready,error,probe)=match &self.phase{Phase::Verifying=>("verifying",false,None,None),Phase::Probing=>("probing",true,None,None),Phase::Ready(p)=>("ready",true,None,Some(p)),Phase::Failed(code)=>("failed",false,Some(*code),None),Phase::Unavailable=>("unavailable",false,Some("ffmpeg_unavailable"),None)};
  json!({"ok":true,"state":state,"probe_id":self.id,"ffmpeg_ready":ready,"error_code":error,"audio_tracks":probe.map(|p|p.audio_tracks.clone()).unwrap_or_default(),"subtitle_tracks":probe.map(|p|p.subtitle_tracks.clone()).unwrap_or_default(),"retry_after_ms":250,"ffmpeg_probe_spawns":self.spawns.load(Ordering::Relaxed)})
 }
}
pub fn valid_client_id(id:&str)->bool{(32..=64).contains(&id.len())&&id.bytes().all(|b|b.is_ascii_hexdigit())}
pub fn basic_response(state:&str,code:Option<&str>)->Value{json!({"ok":true,"state":state,"ffmpeg_ready":false,"error_code":code,"audio_tracks":[],"subtitle_tracks":[],"retry_after_ms":400})}
impl TrackProbeRegistry{
 pub fn subscribe(&self,token:&str,generation:&str,client:&str)->(Value,Option<Work>){
  // Lock order cancel-tombstones then entries; late initial GET must not revive a cancelled subscription.
  let Ok(mut cancelled)=self.cancelled_clients.lock()else{return(basic_response("failed",Some("registry_unavailable")),None)};
  cancelled.retain(|_,at|at.elapsed()<ACTIVE_TTL);
  if cancelled.contains_key(&(token.into(),client.into())){return(basic_response("failed",Some("cancelled")),None);}
  let Ok(mut m)=self.entries.lock()else{return (basic_response("failed",Some("registry_unavailable")),None)};
  // Remove only expired / obsolete metadata, and signal any owned worker before discarding its entry.
  m.retain(|_,entry|{let keep=entry.updated.elapsed()<entry.phase.ttl();if !keep{entry.cancel.store(true,Ordering::Relaxed);}keep});
  if m.get(token).is_some_and(|e|e.generation!=generation){if let Some(e)=m.remove(token){e.cancel.store(true,Ordering::Relaxed);}}
  if let Some(e)=m.get_mut(token){
   if e.phase.active(){if !e.clients.contains(client)&&e.clients.len()>=MAX_CLIENTS{return(basic_response("busy",None),None)};e.clients.insert(client.into());}
   return(e.response(),None);
  }
  if m.len()>=MAX_JOBS{return(basic_response("busy",None),None)}
  let Ok(permit)=self.permits.clone().try_acquire_owned()else{return(basic_response("busy",None),None)};
  let id=uuid::Uuid::new_v4().simple().to_string();let cancel=Arc::new(AtomicBool::new(false));let spawns=Arc::new(AtomicUsize::new(0));
  let e=Entry{id:id.clone(),generation:generation.into(),clients:HashSet::from([client.into()]),cancel:cancel.clone(),spawns:spawns.clone(),phase:Phase::Verifying,updated:Instant::now()};
  let response=e.response();m.insert(token.into(),e);(response,Some(Work{id,cancel,spawns,_permit:permit}))
 }
 pub fn probing(&self,token:&str,id:&str)->bool{if let Ok(mut m)=self.entries.lock(){if let Some(e)=m.get_mut(token).filter(|e|e.id==id&&!e.cancel.load(Ordering::Relaxed)){e.phase=Phase::Probing;/* preserve original absolute active deadline */return true;}}false}
 fn set_phase(&self,token:&str,id:&str,phase:Phase){if let Ok(mut m)=self.entries.lock(){if let Some(e)=m.get_mut(token).filter(|e|e.id==id&&!e.cancel.load(Ordering::Relaxed)){e.phase=phase;e.updated=Instant::now();e.clients.clear();}}}
 pub fn ready(&self,token:&str,id:&str,p:MediaTrackProbe){self.set_phase(token,id,Phase::Ready(p));}
 pub fn failed(&self,token:&str,id:&str,code:&'static str){self.set_phase(token,id,Phase::Failed(code));}
 pub fn unavailable(&self,token:&str,id:&str){self.set_phase(token,id,Phase::Unavailable);}
 pub fn invalidate(&self,token:&str,id:Option<&str>){if let Ok(mut m)=self.entries.lock(){if m.get(token).is_some_and(|e|id.map_or(true,|i|e.id==i)){if let Some(e)=m.remove(token){e.cancel.store(true,Ordering::Relaxed);}}}}
 pub fn release(&self,token:&str,id:&str,client:&str)->bool{if let Ok(mut m)=self.entries.lock(){if let Some(e)=m.get_mut(token).filter(|e|e.id==id&&e.phase.active()){if !e.clients.remove(client){return false;}if e.clients.is_empty(){if let Some(e)=m.remove(token){e.cancel.store(true,Ordering::Relaxed);}}return true;}}false}
 pub fn cancel_client(&self,token:&str,id:Option<&str>,client:&str)->bool{
  let Ok(mut cancelled)=self.cancelled_clients.lock()else{return false;};
  cancelled.retain(|_,at|at.elapsed()<ACTIVE_TTL);
  let Ok(mut m)=self.entries.lock()else{return false;};
  let key=(token.to_owned(),client.to_owned());
  if let Some(id)=id{if !m.get(token).is_some_and(|e|e.id==id&&e.phase.active()&&e.clients.contains(client)){return false;}}
  if cancelled.len()>=512&&!cancelled.contains_key(&key){return false;}
  cancelled.insert(key,Instant::now());
  if let Some(e)=m.get_mut(token).filter(|e|e.phase.active()&&id.map_or(true,|id|e.id==id)){
   if e.clients.remove(client)&&e.clients.is_empty(){if let Some(old)=m.remove(token){old.cancel.store(true,Ordering::Relaxed);}}
  }
  true
 }
 // Subtitle extraction also has a bounded number of verified-tool workers.
 pub fn try_tool_permit(&self)->Option<OwnedSemaphorePermit>{self.permits.clone().try_acquire_owned().ok()}
}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn token_generation_singleflight_and_current_client_cancel(){let r=TrackProbeRegistry::default();let (v,w)=r.subscribe("token","A","client1");let w=w.unwrap();assert_eq!(v["state"],"verifying");let(v2,w2)=r.subscribe("token","A","client2");assert_eq!(v2["probe_id"],v["probe_id"]);assert!(w2.is_none());assert!(r.release("token",&w.id,"client1"));assert!(!w.cancel.load(Ordering::Relaxed));assert!(!r.release("token","wrong","client2"));assert!(r.release("token",&w.id,"client2"));assert!(w.cancel.load(Ordering::Relaxed));let(v,n)=r.subscribe("token","B","client1");let n=n.unwrap();assert_ne!(v["probe_id"],w.id);r.ready("token",&w.id,MediaTrackProbe::default());assert_eq!(r.subscribe("token","B","client1").0["state"],"verifying");assert!(r.probing("token",&n.id));r.ready("token",&n.id,MediaTrackProbe::default());assert_eq!(r.subscribe("token","B","client1").0["state"],"ready");}
 #[test]fn cancel_before_first_receipt_blocks_only_that_client(){let r=TrackProbeRegistry::default();assert!(r.cancel_client("tk",None,"a"));let(v,w)=r.subscribe("tk","A","a");assert_eq!(v["error_code"],"cancelled");assert!(w.is_none());let(_,work)=r.subscribe("tk","A","b");let work=work.unwrap();assert!(r.cancel_client("tk",None,"a"));assert!(!r.cancel_client("other",Some(&work.id),"b"));assert!(!r.cancel_client("tk",Some(&work.id),"unknown"));assert!(!r.cancel_client("tk",Some("other"),"b"));assert!(!work.cancel.load(Ordering::Relaxed));assert!(r.cancel_client("tk",None,"b"));assert!(work.cancel.load(Ordering::Relaxed));}
 #[test]fn bounded_worker_and_generation_revoke(){let r=TrackProbeRegistry::default();let(_,a)=r.subscribe("1","A","c");let a=a.unwrap();let(_,b)=r.subscribe("2","A","c");let b=b.unwrap();assert_eq!(r.subscribe("3","A","c").0["state"],"busy");assert_eq!(r.subscribe("1","B","c").0["state"],"busy");assert!(a.cancel.load(Ordering::Relaxed));drop(a);let(_,c)=r.subscribe("1","B","c");let c=c.unwrap();assert!(!c.cancel.load(Ordering::Relaxed));r.invalidate("2",None);assert!(b.cancel.load(Ordering::Relaxed));}
}
