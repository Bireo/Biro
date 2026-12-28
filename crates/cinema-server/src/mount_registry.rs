//! Isolated proposed registry. Does not modify old item IDs or real data.
use serde::{Deserialize,Serialize};
use sha2::{Digest,Sha256};
use std::collections::BTreeMap;
use url::Url;
#[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="snake_case")]
pub enum Kind{Webdav,Alist,Jellyfin,Emby}
impl Kind{fn code(self)->&'static str{match self{Self::Webdav=>"webdav",Self::Alist=>"alist",Self::Jellyfin=>"jellyfin",Self::Emby=>"emby"}}}
#[derive(Debug,Clone)]pub struct MountInput<'a>{pub kind:Kind,pub endpoint:&'a str,pub root:&'a str,pub account:&'a str}
#[derive(Debug,Clone,Serialize,Deserialize,PartialEq,Eq)]pub struct Binding{pub kind:Kind,pub scope_digest:String,pub explicit_identity:bool,#[serde(default)]pub generation:u64,#[serde(default)]pub revoked:bool}
#[derive(Debug,Clone,Serialize,Deserialize,Default)]pub struct Registry{pub mounts:BTreeMap<String,Binding>}
#[derive(Debug,PartialEq,Eq)]pub enum Choice{Created(String),Existing(String),NeedsExistingSelection(Vec<String>),Mismatch,Invalid}
fn opaque(v:&str)->bool{v.len()==32&&v.bytes().all(|c|c.is_ascii_hexdigit()&&!c.is_ascii_uppercase())}
fn clean(v:&str,max:usize)->bool{v.len()<=max&&!v.chars().any(char::is_control)}
fn frame(h:&mut Sha256,v:&str){h.update((v.len() as u64).to_be_bytes());h.update(v.as_bytes());}
fn canonical_endpoint(input:&str)->Option<String>{
 if !clean(input,8192)||input.contains('\\')||input.contains('?')||input.contains('#')||input.contains('@'){return None}
 let (_,after)=input.split_once("://")?;let path=after.find('/').map(|i|&after[i..]).unwrap_or("/");
 if path.contains("//") || path.split('/').any(|s|s=="."||s==".."||s.to_ascii_lowercase().contains("%2e")||s.to_ascii_lowercase().contains("%2f")||s.to_ascii_lowercase().contains("%5c")||s.to_ascii_lowercase().contains("%25")){return None}
 let url=Url::parse(input).ok()?;if !matches!(url.scheme(),"http"|"https")||url.host_str().is_none()||!url.username().is_empty()||url.password().is_some(){return None}
 // Keep case-sensitive path and encoded bytes; conservative non-merge for alternate encoded spelling.
 let origin=url.origin().ascii_serialization();Some(format!("{}{}",origin,url.path().trim_end_matches('/')))
}
fn root_for(kind:Kind,value:&str)->Option<String>{
 if kind!=Kind::Alist{return Some(String::new())}
 if !value.starts_with('/')||!clean(value,8192)||value.contains('\\')||value.split('/').any(|s|matches!(s,"."|"..")){return None}
 Some(format!("/{}",value.split('/').filter(|v|!v.is_empty()).collect::<Vec<_>>().join("/")))
}
fn digest(input:&MountInput<'_>,install_salt:&[u8;32])->Option<String>{
 if !clean(input.account,1024)||input.account.contains("://"){return None}
 if matches!(input.kind,Kind::Jellyfin|Kind::Emby)&&input.account.is_empty(){return None}
 let endpoint=canonical_endpoint(input.endpoint)?;let root=root_for(input.kind,input.root)?;
 let mut h=Sha256::new();h.update(b"biro.mount.scope.v1\0");h.update(install_salt);for x in [input.kind.code(),&endpoint,&root,input.account]{frame(&mut h,x)}Some(format!("{:x}",h.finalize()))
}
impl Registry{
 /// Fresh mount UUID must come from CSPRNG, never the account/URL/token. No credential is an argument.
 /// A supplied current mount id is an explicit user choice; verify config match and never rebind silently.
 /// Token-only AList must have a selected existing id to reuse; a duplicate same-root scan otherwise asks.
 pub fn choose(&mut self,input:&MountInput<'_>,salt:&[u8;32],selected:Option<&str>,fresh_uuid:&str,create_confirmed:bool)->Choice{
  let Some(scope)=digest(input,salt)else{return Choice::Invalid};
  if let Some(s)=selected{
   return match self.mounts.get(s){Some(b) if b.kind==input.kind&&b.scope_digest==scope=>Choice::Existing(s.into()),_=>Choice::Mismatch}
  }
  let same=self.mounts.iter().filter(|(_,m)|m.kind==input.kind&&m.scope_digest==scope).map(|(id,_)|id.clone()).collect::<Vec<_>>();
  if !same.is_empty()&&!create_confirmed{return Choice::NeedsExistingSelection(same)}
  if !opaque(fresh_uuid){return Choice::Invalid}let id=format!("{}:mount:{}",input.kind.code(),fresh_uuid);
  if self.mounts.contains_key(&id){return Choice::Mismatch}
  self.mounts.insert(id.clone(),Binding{kind:input.kind,scope_digest:scope,explicit_identity:true,generation:0,revoked:false});Choice::Created(id)
 }
}

#[derive(Serialize,Deserialize)]pub struct RegistryDocument{pub salt_hex:String,pub registry:Registry}
impl RegistryDocument{
 pub fn new(salt:[u8;32])->Self{Self{salt_hex:hex::encode(salt),registry:Registry::default()}}
 pub fn salt(&self)->Option<[u8;32]>{hex::decode(&self.salt_hex).ok()?.try_into().ok()}
 // Credential tag is in-memory only (never persist a weak password verifier). A changed secret
 // is never silently treated as the same authorization, even with the same username label.
 pub fn credential_tag(&self,secret:&str)->Option<String>{let salt=self.salt()?;let mut h=Sha256::new();h.update(b"biro.mount.credential.v1\0");h.update(salt);frame(&mut h,secret);Some(format!("{:x}",h.finalize()))}
 pub fn begin(&mut self,id:&str)->Result<u64,&'static str>{
  let binding=self.registry.mounts.get_mut(id).ok_or("mount_unknown")?;
  binding.revoked=false;
  binding.generation=binding.generation.checked_add(1).ok_or("mount_generation_exhausted")?;Ok(binding.generation)
 }
 pub fn revoke(&mut self,id:&str)->Result<u64,&'static str>{let b=self.registry.mounts.get_mut(id).ok_or("mount_unknown")?;b.generation=b.generation.checked_add(1).ok_or("mount_generation_exhausted")?;b.revoked=true;Ok(b.generation)}
 pub fn current(&self,id:&str,generation:u64)->bool{self.registry.mounts.get(id).is_some_and(|b|!b.revoked&&b.generation==generation)}
}
pub fn remote_source_id(id:&str)->bool{["webdav","alist","jellyfin","emby"].iter().any(|kind|id==format!("{kind}:remote")||id.starts_with(&format!("{kind}:mount:")))}
pub fn legacy_remote_source(id:&str)->bool{matches!(id,"webdav:remote"|"alist:remote"|"jellyfin:remote"|"emby:remote")}
pub fn remote_media_id(id:&str)->bool{["webdav","alist","jellyfin","emby"].iter().any(|kind|id.starts_with(&format!("{kind}:remote:"))||id.starts_with(&format!("{kind}:mount:")))}
#[derive(Debug,Clone,PartialEq,Eq)]pub struct MountGrant{pub id:String,pub generation:u64}
#[derive(Clone)]pub struct ActiveMount{pub grant:MountGrant,pub adapter:std::sync::Arc<dyn core_sources::MediaSource>,pub endpoint:String,pub kind:Kind,pub scan_state:core_sources::ScanState}
impl ActiveMount {
 pub fn accepts_stream_url(&self,raw:&str)->bool{
  let Ok(endpoint)=Url::parse(&self.endpoint)else{return false};let Ok(url)=Url::parse(raw)else{return false};
  matches!(url.scheme(),"http"|"https")&&url.username().is_empty()&&url.password().is_none()&&url.fragment().is_none()&&endpoint.origin()==url.origin()&&unambiguous_path(url.path())
 }
}
fn unambiguous_path(p:&str)->bool{!p.contains('\\')&&!p.contains("//")&&!p.split('/').any(|s|s=="."||s==".."||s.to_ascii_lowercase().contains("%2e")||s.to_ascii_lowercase().contains("%2f")||s.to_ascii_lowercase().contains("%5c")||s.to_ascii_lowercase().contains("%25"))}
pub fn same_mount_hls_scope(parent:&str,child:&Url)->bool{
 let Ok(parent)=Url::parse(parent)else{return false};
 child.origin()==parent.origin()&&child.username().is_empty()&&child.password().is_none()&&child.fragment().is_none()&&unambiguous_path(child.path())&&parent.path().rsplit_once('/').is_some_and(|(dir,_)|child.path().strip_prefix(dir).is_some_and(|suffix|suffix.starts_with('/')))
}
#[derive(Debug,Clone,PartialEq,Eq)]pub enum LegacyDecision{RetainUnresolved,LinkAfterExplicitReview(String)}
/// The old `kind:remote` ID cannot attest endpoint/credential scope. A legacy link may be
/// proposed only after exact persisted old provenance, one matching current mount, and exact
/// provider-item identity were checked. No title or current server artwork heuristics are accepted.
pub fn legacy_decision(registry:&Registry,proven_old_scope:Option<(&str,Kind)>,exact_provider_identity:bool,user_confirmed:bool)->LegacyDecision{
 if !user_confirmed||!exact_provider_identity{return LegacyDecision::RetainUnresolved}
 let Some((scope,kind))=proven_old_scope else{return LegacyDecision::RetainUnresolved};let mut matches=registry.mounts.iter().filter(|(_,b)|b.kind==kind&&b.scope_digest==scope);let Some((id,_))=matches.next()else{return LegacyDecision::RetainUnresolved};if matches.next().is_some(){return LegacyDecision::RetainUnresolved}LegacyDecision::LinkAfterExplicitReview(id.clone())
}
#[cfg(test)]mod tests{
 use super::*;
 const SALT:[u8;32]=[7;32];const A:&str="11111111111111111111111111111111";const B:&str="22222222222222222222222222222222";
 fn m<'a>(kind:Kind,host:&'a str,root:&'a str,account:&'a str)->MountInput<'a>{MountInput{kind,endpoint:host,root,account}}
 fn created(c:Choice)->String{if let Choice::Created(id)=c{id}else{panic!("expected created {c:?}")}}
 #[test]fn same_server_provider_id_cannot_collide_across_mounts(){let mut r=Registry::default();let a=created(r.choose(&m(Kind::Jellyfin,"https://owner-a.invalid/base","","u1"),&SALT,None,A,false));let b=created(r.choose(&m(Kind::Jellyfin,"https://owner-b.invalid/base","","u1"),&SALT,None,B,false));assert_ne!(format!("{a}:42"),format!("{b}:42"));assert_eq!(r.mounts.len(),2);let raw=serde_json::to_string(&r).unwrap();assert!(!raw.contains("owner-a"));assert!(!raw.contains("u1"));assert_eq!(r.choose(&m(Kind::Jellyfin,"https://owner-b.invalid/base","","u1"),&SALT,Some(&a),B,false),Choice::Mismatch);}
 #[test]fn normalized_endpoint_reopen_no_scope_change(){let mut r=Registry::default();let a=created(r.choose(&m(Kind::Webdav,"https://OWNER.invalid:443/Dav/","","User"),&SALT,None,A,false));let raw=serde_json::to_string(&r).unwrap();let mut r:Registry=serde_json::from_str(&raw).unwrap();assert_eq!(r.choose(&m(Kind::Webdav,"https://owner.invalid/Dav","","User"),&SALT,Some(&a),B,false),Choice::Existing(a.clone()));for input in [m(Kind::Webdav,"https://owner.invalid/dav","","User"),m(Kind::Webdav,"https://owner.invalid/Dav","","Other"),m(Kind::Webdav,"http://owner.invalid/Dav","","User")]{assert_eq!(r.choose(&input,&SALT,Some(&a),B,false),Choice::Mismatch)}}
 #[test]fn alist_token_only_requires_explicit_existing_or_new_choice(){let mut r=Registry::default();let cfg=m(Kind::Alist,"https://owner.invalid","/Owned/","profile-label");let a=created(r.choose(&cfg,&SALT,None,A,false));assert_eq!(r.choose(&cfg,&SALT,None,B,false),Choice::NeedsExistingSelection(vec![a.clone()]));let b=created(r.choose(&cfg,&SALT,None,B,true));assert_ne!(a,b);assert_eq!(r.choose(&cfg,&SALT,Some(&a),B,false),Choice::Existing(a));assert_eq!(r.choose(&m(Kind::Alist,"https://owner.invalid","/Other","profile-label"),&SALT,Some(&b),A,false),Choice::Mismatch);}
 #[test]fn legacy_has_no_provenance_hold_and_ambiguous_never_map(){let mut r=Registry::default();let cfg=m(Kind::Alist,"https://owner.invalid","/Owned","label");let a=created(r.choose(&cfg,&SALT,None,A,false));let d=r.mounts[&a].scope_digest.clone();assert_eq!(legacy_decision(&r,None,true,true),LegacyDecision::RetainUnresolved);assert_eq!(legacy_decision(&r,Some((&d,Kind::Alist)),false,true),LegacyDecision::RetainUnresolved);assert_eq!(legacy_decision(&r,Some((&d,Kind::Alist)),true,false),LegacyDecision::RetainUnresolved);assert_eq!(legacy_decision(&r,Some((&d,Kind::Alist)),true,true),LegacyDecision::LinkAfterExplicitReview(a));created(r.choose(&cfg,&SALT,None,B,true));assert_eq!(legacy_decision(&r,Some((&d,Kind::Alist)),true,true),LegacyDecision::RetainUnresolved);}
 #[test]fn credentialed_or_ambiguous_endpoint_invalid(){let mut r=Registry::default();for url in ["https://owner:pass@owner.invalid/dav","https://owner.invalid/dav/../outside","https://owner.invalid/dav/%252foutside","https://owner.invalid/dav?token=private","https://owner.invalid/dav//x"]{assert_eq!(r.choose(&m(Kind::Webdav,url,"","u"),&SALT,None,A,false),Choice::Invalid)}}
}
#[cfg(test)]mod scope_tests{
 use super::*;
 #[test]fn generations_and_hls_scope_fail_closed(){
  let mut d=RegistryDocument::new([9;32]);let s=d.salt().unwrap();let input=MountInput{kind:Kind::Webdav,endpoint:"https://owner.invalid/dav/root",root:"",account:"fixture-account"};let Choice::Created(id)=d.registry.choose(&input,&s,None,"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",false)else{panic!()};let first=d.begin(&id).unwrap();assert!(d.current(&id,first));let tag=d.credential_tag("synthetic-password").unwrap();assert_eq!(tag.len(),64);assert!(!serde_json::to_string(&d).unwrap().contains(&tag));let second=d.revoke(&id).unwrap();assert!(second>first&&!d.current(&id,first)&&!d.current(&id,second));let third=d.begin(&id).unwrap();assert!(third>second&&d.current(&id,third));
  let parent="https://owner.invalid/dav/root/playlist.m3u8";assert!(same_mount_hls_scope(parent,&Url::parse("https://owner.invalid/dav/root/seg/1.ts?sig=fixture").unwrap()));for invalid in ["https://trap.invalid/dav/root/1.ts","https://owner.invalid/dav/root-other/1.ts","http://owner.invalid/dav/root/1.ts","https://owner.invalid/dav/root/%252fescape.ts"]{assert!(!same_mount_hls_scope(parent,&Url::parse(invalid).unwrap()));}
 }
}
