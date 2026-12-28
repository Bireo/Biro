//! Bounded, explicitly configured media-library scan policy and reports.
//! No credentials or private file/URL paths in issue reports.
use crate::SourceError;
use core_domain::MediaItem;
use serde::{Serialize,Deserialize};
use serde_json::Value;
use sha2::{Digest,Sha256};
use std::collections::{BTreeMap,HashSet};
use std::time::{Duration,Instant};

#[derive(Clone,Copy,Debug,Serialize,Deserialize)]
#[serde(default)]
pub struct ScanPolicy{
 pub include_subfolders:bool,pub max_depth:usize,pub max_pages:usize,pub max_entries:usize,pub max_items:usize,pub deadline_ms:u64,
}
impl Default for ScanPolicy{fn default()->Self{Self{include_subfolders:false,max_depth:0,max_pages:128,max_entries:50000,max_items:10000,deadline_ms:45000}}}
impl ScanPolicy{
 pub fn local_default()->Self{Self{include_subfolders:true,max_depth:6,..Self::default()}}
 pub fn bounded(mut self)->Self{
  self.max_depth=if self.include_subfolders{self.max_depth.clamp(1,16)}else{0};
  self.max_pages=self.max_pages.clamp(1,256);self.max_entries=self.max_entries.clamp(1,100000);
  self.max_items=self.max_items.clamp(1,20000);self.deadline_ms=self.deadline_ms.clamp(500,120000);self
 }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize)]
#[serde(rename_all="snake_case")]
pub enum ScanState{Complete,Partial,Unavailable}
#[derive(Debug,Serialize)]
pub struct ScanReport{
 pub items:Vec<MediaItem>,pub state:ScanState,pub issue_counts:BTreeMap<String,usize>,
 pub pages:usize,pub directories:usize,pub raw_entries:usize,pub policy:ScanPolicy,
}
impl ScanReport{
 pub fn into_legacy(self)->Result<Vec<MediaItem>,SourceError>{
  if self.state==ScanState::Unavailable&&self.items.is_empty(){Err(SourceError::Protocol("library scan unavailable".into()))}
  else{Ok(self.items)}
 }
}
pub(crate) struct Collector{
 pub policy:ScanPolicy,pub pages:usize,pub directories:usize,pub raw_entries:usize,
 successful:usize,issues:BTreeMap<String,usize>,items:BTreeMap<String,MediaItem>,deadline:Instant,
}
impl Collector{
 pub fn new(policy:ScanPolicy)->Self{let policy=policy.bounded();Self{policy,pages:0,directories:0,raw_entries:0,successful:0,issues:BTreeMap::new(),items:BTreeMap::new(),deadline:Instant::now()+Duration::from_millis(policy.deadline_ms)}}
 pub fn issue(&mut self,k:&'static str){*self.issues.entry(k.to_owned()).or_default()+=1;}
 pub fn remaining(&mut self)->Option<Duration>{
  let t=self.deadline.saturating_duration_since(Instant::now());if t.is_zero(){self.issue("deadline");None}else{Some(t)}
 }
 pub fn begin_page(&mut self)->Option<Duration>{
  if self.pages>=self.policy.max_pages{self.issue("page_limit");return None;}
  let remaining=self.remaining()?;self.pages+=1;Some(remaining.min(Duration::from_secs(20)))
 }
 pub fn begin_directory(&mut self)->bool{
  if self.directories>=self.policy.max_pages{self.issue("directory_limit");return false;}
  if self.remaining().is_none(){return false;}self.directories+=1;true
 }
 pub fn success(&mut self){self.successful+=1;}
 pub fn count_raw(&mut self,n:usize)->usize{
  let accepted=n.min(self.policy.max_entries.saturating_sub(self.raw_entries));self.raw_entries+=accepted;
  if accepted<n{self.issue("entry_limit");}accepted
 }
 pub fn add(&mut self,item:MediaItem)->bool{
  if self.items.len()>=self.policy.max_items&&!self.items.contains_key(&item.id){self.issue("item_limit");return false;}
  // Same provider ID only. Same-name but distinct paths/IDs remain distinct.
  self.items.entry(item.id.clone()).or_insert(item);true
 }
 pub fn snapshot(&self)->ScanReport{
  let state=if self.issues.is_empty()&&self.successful>0{ScanState::Complete}
    else if self.successful>0||!self.items.is_empty(){ScanState::Partial}else{ScanState::Unavailable};
  ScanReport{items:self.items.values().cloned().collect(),state,issue_counts:self.issues.clone(),pages:self.pages,directories:self.directories,raw_entries:self.raw_entries,policy:self.policy}
 }
 pub fn finish(self)->ScanReport{
  let state=if self.issues.is_empty()&&self.successful>0{ScanState::Complete}
    else if self.successful>0||!self.items.is_empty(){ScanState::Partial}else{ScanState::Unavailable};
  ScanReport{items:self.items.into_values().collect(),state,issue_counts:self.issues,pages:self.pages,
   directories:self.directories,raw_entries:self.raw_entries,policy:self.policy}
 }
}
pub(crate) fn numeric(v:Option<&Value>)->Option<usize>{
 let v=v?;v.as_u64().or_else(||v.as_str()?.parse().ok()).and_then(|n|usize::try_from(n).ok())
}
pub(crate) struct Pager{pub offset:usize,pub page:usize,pub size:usize,seen:HashSet<[u8;32]>,reported_total:Option<usize>}
#[derive(Clone,Copy)]
pub(crate) enum PageStatus{More,Done,Invalid(&'static str)}
impl Pager{
 pub fn new(size:usize)->Self{Self{offset:0,page:1,size,seen:HashSet::new(),reported_total:None}}
 // Fingerprint all returned row identities/content, including invalid entries.
 // Raw count advances even if no rows survived local filtering.
 pub fn accept(&mut self,raw:&[Value],total:Option<usize>,c:&mut Collector)->PageStatus{
  if let Some(t)=total{
   if self.reported_total.is_some_and(|old|old!=t){c.issue("total_changed");}
   self.reported_total=Some(self.reported_total.unwrap_or(0).max(t));
  }
  let n=raw.len();
  if n==0{return if self.reported_total.is_some_and(|total|self.offset<total){PageStatus::Invalid("premature_empty_page")}else{PageStatus::Done}}
  let mut identities=Vec::with_capacity(n);
  for row in raw{
   let key=row.get("Id").or_else(||row.get("id")).or_else(||row.get("name")).and_then(Value::as_str);
   identities.push(key.map(|v|v.as_bytes().to_vec()).unwrap_or_else(||serde_json::to_vec(row).unwrap_or_default()));
  }
  identities.sort();let mut h=Sha256::new();for id in identities{h.update((id.len() as u64).to_be_bytes());h.update(id);}
  if !self.seen.insert(h.finalize().into()){return PageStatus::Invalid("repeated_page")}
  self.offset=self.offset.saturating_add(n);self.page=self.page.saturating_add(1);
  if n>self.size{return PageStatus::Invalid("page_size_ignored")}
  if self.reported_total.is_some_and(|total|self.offset>=total){PageStatus::Done}else{PageStatus::More}
 }
}
pub(crate) async fn body_limited(mut response:reqwest::Response)->Result<Vec<u8>,SourceError>{
 const MAX:usize=8*1024*1024;
 let mut out=Vec::new();if response.content_length().is_some_and(|v|v>MAX as u64){return Err(SourceError::Protocol("library response size limit".into()));}
 while let Some(chunk)=response.chunk().await?{if out.len().saturating_add(chunk.len())>MAX{return Err(SourceError::Protocol("library response size limit".into()));}out.extend_from_slice(&chunk);}
 Ok(out)
}

/// Only for the known idempotent library GET, PROPFIND and AList fs/list operations.
/// Retrying transport / temporary gateway failure must stay within the *same* page budget;
/// authorization, redirect, other HTTP errors and malformed schema are never retried.
pub(crate) async fn fetch_readonly_page(request:reqwest::RequestBuilder,budget:Duration)->Result<Vec<u8>,SourceError>{
 let deadline=Instant::now()+budget;
 const BACKOFF:Duration=Duration::from_millis(65);
 for attempt in 0..2{
  let remaining=deadline.saturating_duration_since(Instant::now());
  if remaining.is_zero(){return Err(SourceError::Protocol("library page deadline".into()))}
  let req=request.try_clone().ok_or_else(||SourceError::Protocol("library read request not replayable".into()))?.timeout(remaining);
  let result=tokio::time::timeout(remaining,async{
   let response=req.send().await?;let code=response.status().as_u16();
   if !response.status().is_success(){return Ok::<_,SourceError>(Err(matches!(code,502|503|504)))}
   Ok(Ok(body_limited(response).await?))
  }).await;
  let can_retry=match result{
   Ok(Ok(Ok(bytes)))=>return Ok(bytes),
   Ok(Ok(Err(transient)))=>transient,
   Ok(Err(SourceError::Http(ref error)))=>!error.is_timeout()&&(error.is_connect()||error.is_request()||error.is_body()),
   Ok(Err(e))=>return Err(e),
   Err(_)=>return Err(SourceError::Protocol("library page deadline".into())),
  };
  if !can_retry||attempt==1||deadline.saturating_duration_since(Instant::now())<=BACKOFF{return Err(SourceError::Protocol("library page unavailable".into()))}
  tokio::time::sleep(BACKOFF).await;
 }
 Err(SourceError::Protocol("library page unavailable".into()))
}
