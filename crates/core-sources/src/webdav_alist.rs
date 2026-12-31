//! Bounded WebDAV (RFC 4918) and Alist/OpenList metadata scan clients.
use crate::local_smb::stable_id;
use crate::{MediaSource,SourceError,ScanPolicy,ScanReport};
use crate::scan_policy::{Collector,Pager,PageStatus,numeric,body_limited,fetch_readonly_page};
use async_trait::async_trait;
use base64::Engine;
use chrono::Utc;
use core_domain::{ArtworkSet,ExternalIds,MediaItem,SourceKind,StreamCandidate};
use core_metadata::parser::{is_video_file,parse_media_filename};
use quick_xml::{events::Event,Reader};
use reqwest::{Client,Method};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap,BTreeSet};
use std::time::Duration;
use url::Url;

fn hex(c:u8)->Option<u8>{match c{b'0'..=b'9'=>Some(c-b'0'),b'a'..=b'f'=>Some(c-b'a'+10),b'A'..=b'F'=>Some(c-b'A'+10),_=>None}}
fn component(raw:&str)->Option<String>{
 let mut out=Vec::new();let b=raw.as_bytes();let mut i=0;
 while i<b.len(){if b[i]==b'%'{if i+2>=b.len(){return None}out.push(hex(b[i+1])?*16+hex(b[i+2])?);i+=3;}else{out.push(b[i]);i+=1;}}
 let s=String::from_utf8(out).ok()?;
 if s=="."||s==".."||s.contains('/')||s.contains('\\')||s.chars().any(char::is_control){return None}
 if s.as_bytes().windows(3).any(|w|w[0]==b'%'&&hex(w[1]).is_some()&&hex(w[2]).is_some()){return None}
 Some(s)
}
fn segments(url:&Url)->Option<Vec<String>>{
 let mut out=Vec::new();for p in url.path_segments()?{if !p.is_empty(){out.push(component(p)?);}}Some(out)
}
fn clean_http(url:&Url)->bool{
 matches!(url.scheme(),"http"|"https")&&url.host_str().is_some()&&url.username().is_empty()&&url.password().is_none()&&url.query().is_none()&&url.fragment().is_none()
}
fn same_origin(a:&Url,b:&Url)->bool{a.scheme()==b.scheme()&&a.host_str()==b.host_str()&&a.port_or_known_default()==b.port_or_known_default()}
fn under_root(root:&Url,target:&Url)->bool{
 clean_http(target)&&same_origin(root,target)&&segments(root).zip(segments(target)).is_some_and(|(a,b)|b.starts_with(&a))
}
fn raw_href_safe(raw:&str)->bool{
 !raw.is_empty()&&raw.len()<=8192&&!raw.chars().any(char::is_control)&&!raw.contains('\\')&&!raw.contains('?')&&!raw.contains('#')&&
 raw.split('/').filter(|s|!s.is_empty()).all(|s|component(s).is_some())
}
fn root_url(input:&str)->Result<Url,SourceError>{
 if !raw_href_safe(input){return Err(SourceError::Config("invalid WebDAV root".into()))}
 let mut url=Url::parse(input).map_err(|_|SourceError::Config("invalid WebDAV endpoint".into()))?;
 if !clean_http(&url)||segments(&url).is_none(){return Err(SourceError::Config("invalid WebDAV root".into()))}
 if !url.path().ends_with('/'){let path=format!("{}/",url.path());url.set_path(&path);}
 Ok(url)
}
fn scoped_child(root:&Url,parent:&Url,raw:&str)->Option<(Url,Vec<String>)>{
 if !raw_href_safe(raw){return None}
 let url=parent.join(raw).ok()?;
 if !under_root(root,&url){return None}
 let parent=segments(parent)?;let path=segments(&url)?;
 if path!=parent&&!(path.len()==parent.len()+1&&path.starts_with(&parent)){return None}
 Some((url,path))
}
fn scan_client()->Result<Client,SourceError>{
 Ok(Client::builder().no_proxy().timeout(Duration::from_secs(20)).redirect(reqwest::redirect::Policy::none()).build()?)
}
fn media_from_file(source:&str,path:String,name:&str)->MediaItem{
 let parsed=parse_media_filename(name);
 MediaItem{id:stable_id(source,&path),kind:parsed.inferred_kind,title:parsed.clean_title,original_title:None,year:parsed.year,
 overview:None,genres:Vec::new(),rating:None,external_ids:ExternalIds::default(),artwork:ArtworkSet::default(),
 season_number:parsed.season,episode_number:parsed.episode,runtime_sec:None,source_id:source.to_owned(),source_path:path,updated_at:Utc::now()}
}

// ======================== WebDAV ========================
pub struct WebDavSource{source_id:String,root:Url,username:Option<String>,password:Option<String>,client:Client}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct WebDavEntry{pub href:String,pub is_collection:bool,pub content_length:Option<u64>,pub status_ok:bool}
impl WebDavSource{
 pub fn new(source_id:impl Into<String>,base_url:impl Into<String>,username:Option<String>,password:Option<String>)->Result<Self,SourceError>{
  let root=root_url(&base_url.into())?;Ok(Self{source_id:source_id.into(),root,username,password,client:scan_client()?})
 }
 fn auth_header(&self)->Option<String>{
  let user=self.username.as_ref()?;let pass=self.password.as_deref().unwrap_or("");
  Some(format!("Basic {}",base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"))))
 }
 async fn propfind(&self,dir:&Url,budget:Duration)->Result<Vec<WebDavEntry>,SourceError>{
  if !under_root(&self.root,dir)||!dir.path().ends_with('/'){return Err(SourceError::Config("WebDAV path outside configured root".into()))}
  let mut req=self.client.request(Method::from_bytes(b"PROPFIND").expect("valid PROPFIND"),dir.clone()).timeout(budget)
   .header("Depth","1").header("Content-Type","application/xml; charset=utf-8")
   .body(r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getcontentlength/></d:prop></d:propfind>"#);
  if let Some(auth)=self.auth_header(){req=req.header("Authorization",auth);}
  let xml=fetch_readonly_page(req,budget).await?;
  parse_propfind_xml(std::str::from_utf8(&xml).map_err(|_|SourceError::Xml("invalid WebDAV XML encoding".into()))?)
 }
 pub async fn propfind_dir(&self,dir_url:&str)->Result<Vec<WebDavEntry>,SourceError>{
  if !raw_href_safe(dir_url){return Err(SourceError::Config("invalid WebDAV directory".into()))}
  let dir=Url::parse(dir_url).map_err(|_|SourceError::Config("invalid WebDAV directory".into()))?;
  self.propfind(&dir,Duration::from_secs(20)).await
 }
}
fn local_name(bytes:&[u8])->String{String::from_utf8_lossy(bytes).rsplit(':').next().unwrap_or("").to_ascii_lowercase()}
fn status_ok(s:&str)->bool{s.split_whitespace().any(|v|v.len()==3&&v.starts_with('2')&&v.bytes().all(|b|b.is_ascii_digit()))}
#[derive(Default)]struct Prop{collection:bool,length:Option<u64>,status:Option<bool>}
pub fn parse_propfind_xml(xml:&str)->Result<Vec<WebDavEntry>,SourceError>{
 let mut reader=Reader::from_str(xml);reader.config_mut().trim_text(true);
 let mut out=Vec::new();let mut href=None;let mut prop:Option<Prop>=None;let mut merged=Prop::default();
 let mut direct=None;let mut prop_seen=false;let mut prop_success=false;let mut tag=String::new();let mut opened=false;let mut closed=false;
 loop{match reader.read_event(){
  Ok(Event::Start(e))=>{let n=local_name(e.name().as_ref());match n.as_str(){
   "multistatus"=>{if opened||closed{return Err(SourceError::Xml("invalid WebDAV multistatus".into()))}opened=true;},
   "response"=>{if !opened||closed{return Err(SourceError::Xml("invalid WebDAV response scope".into()))}href=None;prop=None;merged=Prop::default();direct=None;prop_seen=false;prop_success=false;},
   "propstat"=>{prop_seen=true;prop=Some(Prop::default());},
   "collection"=>{if let Some(p)=prop.as_mut(){p.collection=true}else{merged.collection=true}},
   _=>{}
  }tag=n;},
  Ok(Event::Empty(e))=>{match local_name(e.name().as_ref()).as_str(){"collection"=>{if let Some(p)=prop.as_mut(){p.collection=true}else{merged.collection=true}},"multistatus"=>{if opened||closed{return Err(SourceError::Xml("invalid WebDAV multistatus".into()))}opened=true;closed=true;},"response"=>{if !opened||closed{return Err(SourceError::Xml("invalid WebDAV response scope".into()))}out.push(WebDavEntry{href:String::new(),is_collection:false,content_length:None,status_ok:false});},_=>{}}},
  Ok(Event::Text(t))=>{let text=t.unescape().map_err(|_|SourceError::Xml("invalid WebDAV XML text".into()))?.to_string();match tag.as_str(){
    "href"=>href=Some(text),
    "getcontentlength"=>{if let Some(p)=prop.as_mut(){p.length=text.parse().ok()}else{merged.length=text.parse().ok()}},
    "status"=>{if let Some(p)=prop.as_mut(){p.status=Some(status_ok(&text))}else{direct=Some(status_ok(&text))}},
    _=>{}
  }},
  Ok(Event::End(e))=>{match local_name(e.name().as_ref()).as_str(){
   "propstat"=>{if let Some(p)=prop.take(){if p.status!=Some(false){prop_success=true;merged.collection|=p.collection;if p.length.is_some(){merged.length=p.length;}}}},
   "response"=>{let href=href.take().unwrap_or_default();let ok=!href.is_empty()&&direct!=Some(false)&&(!prop_seen||prop_success);out.push(WebDavEntry{href,is_collection:merged.collection,content_length:merged.length,status_ok:ok});},
   "multistatus"=>closed=true,
   _=>{}
  }tag.clear();},
  Ok(Event::DocType(_))=>return Err(SourceError::Xml("WebDAV DTD not permitted".into())),
  Ok(Event::Eof)=>break,Err(_)=>return Err(SourceError::Xml("invalid WebDAV XML".into())),_=>{}
 }}
 if !opened||!closed{return Err(SourceError::Xml("incomplete WebDAV multistatus".into()))}
 Ok(out)
}
#[async_trait]
impl MediaSource for WebDavSource{
 fn source_id(&self)->&str{&self.source_id}
 fn kind(&self)->SourceKind{SourceKind::WebDav}
 async fn scan_library_report(&self,policy:ScanPolicy)->Result<ScanReport,SourceError>{
  let mut c=Collector::new(policy);let mut todo=vec![(self.root.clone(),0usize)];let mut visited=BTreeSet::new();let mut queued=BTreeSet::new();let mut files=BTreeSet::new();
  'walk:while let Some((dir,depth))=todo.pop(){
   if !c.begin_directory(){break}
   let key=segments(&dir).ok_or_else(||SourceError::Config("invalid WebDAV path".into()))?;
   if !visited.insert(key.clone()){c.issue("directory_cycle");continue;}
   let Some(time)=c.begin_page()else{break};
   let mut entries=match self.propfind(&dir,time).await{Ok(v)=>{c.success();v},Err(_)=>{c.issue("directory_unavailable");continue}};
   entries.sort_by(|a,b|a.href.cmp(&b.href));let count=c.count_raw(entries.len());
   for entry in entries.into_iter().take(count){
    if !entry.status_ok{c.issue("entry_unavailable");continue;}
    let Some((mut next,path))=scoped_child(&self.root,&dir,&entry.href)else{c.issue("unsafe_href");continue};
    if path==key{continue;}
    if entry.is_collection{
     if c.policy.include_subfolders&&depth<c.policy.max_depth{
      if !next.path().ends_with('/'){let p=format!("{}/",next.path());next.set_path(&p);}
      if visited.contains(&path){c.issue("directory_cycle")}else if queued.insert(path){todo.push((next,depth+1));}
     }else if c.policy.include_subfolders{c.issue("depth_limit")}
     continue
    }
    let Some(name)=path.last().filter(|s|is_video_file(s))else{continue};
    if files.insert(path.clone())&&!c.add(media_from_file(&self.source_id,next.to_string(),name)){break 'walk}
   }
   if c.raw_entries>=c.policy.max_entries&&!todo.is_empty(){c.issue("entry_limit");break}
  }
  Ok(c.finish())
 }
 async fn resolve_streams(&self,item:&MediaItem)->Result<Vec<StreamCandidate>,SourceError>{
  if item.source_id!=self.source_id||!raw_href_safe(&item.source_path){return Err(SourceError::Config("invalid WebDAV media source".into()))}
  let url=Url::parse(&item.source_path).map_err(|_|SourceError::Config("invalid WebDAV media URL".into()))?;
  if !under_root(&self.root,&url)||url.path().ends_with('/')||segments(&url)==segments(&self.root){return Err(SourceError::Config("WebDAV media outside configured root".into()))}
  let mut headers=BTreeMap::new();if let Some(auth)=self.auth_header(){headers.insert("Authorization".into(),auth);}
  let parsed=parse_media_filename(&item.source_path);
  Ok(vec![StreamCandidate{id:stable_id("webdav",&item.source_path),source_id:self.source_id.clone(),source_kind:SourceKind::WebDav,label:"WebDAV 直连".into(),
   url:item.source_path.clone(),headers,specs:parsed.specs,subtitles:Vec::new(),danmaku:None,skip_segments:Vec::new(),measured_ttfb_ms:None}])
 }
}

// ======================== AList / OpenList ========================
pub struct AlistSource{source_id:String,base_url:String,root_path:String,token:Option<String>,client:Client}
#[derive(Debug,Deserialize)]
struct AlistEnvelope<T>{code:i32,data:Option<T>}
#[derive(Debug,Deserialize)]
struct AlistGetData{
 raw_url:String,
 #[serde(default,deserialize_with="deserialize_alist_headers")]
 header:Option<BTreeMap<String,String>>,
}
fn deserialize_alist_headers<'de,D>(deserializer:D)->Result<Option<BTreeMap<String,String>>,D::Error>
where D:serde::Deserializer<'de>{
 let val=Option::<Value>::deserialize(deserializer)?;
 let Some(v)=val else{return Ok(None);};
 match v{
  Value::Null=>Ok(None),
  Value::Object(map)=>{
   let out:BTreeMap<String,String>=map.into_iter().filter_map(|(k,v)|v.as_str().map(|s|(k,s.to_string()))).collect();
   Ok(if out.is_empty(){None}else{Some(out)})
  }
  Value::String(s)=>{
   let t=s.trim();
   if t.is_empty(){return Ok(None);}
   if let Ok(map)=serde_json::from_str::<BTreeMap<String,String>>(t){
    return Ok(if map.is_empty(){None}else{Some(map)});
   }
   Ok(None)
  }
  _=>Ok(None),
 }
}
fn safe_alist_name(name:&str)->bool{
 !name.is_empty()&&name.len()<=1024&&name!="."&&name!=".."&&!name.contains('/')&&!name.contains('\\')&&!name.chars().any(char::is_control)&&!name.as_bytes().windows(3).any(|w|w[0]==b'%'&&matches!((hex(w[1]),hex(w[2])),(Some(2),Some(5|14|15))|(Some(5),Some(12))))
}
fn alist_root(path:&str)->Option<String>{
 if !path.starts_with('/')||path.len()>8192||path.contains('\\')||path.chars().any(char::is_control){return None}
 let parts=path.split('/').filter(|v|!v.is_empty()).collect::<Vec<_>>();
 if !parts.iter().all(|v|safe_alist_name(v)){return None}
 Some(format!("/{}",parts.join("/")))
}
fn alist_contains(root:&str,path:&str)->bool{
 alist_root(path).is_some_and(|canonical|canonical==path&&(root=="/"||path==root||path.strip_prefix(root).is_some_and(|p|p.starts_with('/'))))
}
impl AlistSource{
 pub fn new(source_id:impl Into<String>,base_url:impl Into<String>,root_path:impl Into<String>,token:Option<String>)->Result<Self,SourceError>{
  let base_url=base_url.into().trim_end_matches('/').to_owned();
  let parsed=Url::parse(&base_url).map_err(|_|SourceError::Config("invalid Alist endpoint".into()))?;
  if !clean_http(&parsed){return Err(SourceError::Config("invalid Alist endpoint".into()))}
  let root_path=alist_root(&root_path.into()).ok_or_else(||SourceError::Config("invalid Alist root".into()))?;
  Ok(Self{source_id:source_id.into(),base_url,root_path,token,client:scan_client()?})
 }
 async fn list_page(&self,path:&str,page:usize,size:usize,budget:Duration)->Result<Value,SourceError>{
  if !alist_contains(&self.root_path,path){return Err(SourceError::Config("invalid Alist path".into()))}
  let mut req=self.client.post(format!("{}/api/fs/list",self.base_url)).timeout(budget).json(&serde_json::json!({"path":path,"page":page,"per_page":size,"refresh":false}));
  if let Some(tok)=&self.token{req=req.header("Authorization",tok);}
  let bytes=fetch_readonly_page(req,budget).await?;
  let env:Value=serde_json::from_slice(&bytes).map_err(|_|SourceError::Protocol("invalid Alist JSON".into()))?;
  if env["code"].as_i64()!=Some(200){return Err(SourceError::Protocol("Alist list unavailable".into()))}
  env.get("data").cloned().filter(Value::is_object).ok_or_else(||SourceError::Protocol("invalid Alist listing".into()))
 }
}
#[async_trait]
impl MediaSource for AlistSource{
 fn source_id(&self)->&str{&self.source_id}
 fn kind(&self)->SourceKind{SourceKind::Alist}
 async fn scan_library_report(&self,policy:ScanPolicy)->Result<ScanReport,SourceError>{
  let mut c=Collector::new(policy);let mut todo=vec![(self.root_path.clone(),0usize)];let mut visited=BTreeSet::new();
  'walk:while let Some((dir,depth))=todo.pop(){
   if !c.begin_directory(){break}
   if !visited.insert(dir.clone()){c.issue("directory_cycle");continue;}
   let mut pager=Pager::new(200);
   loop{
    let Some(time)=c.begin_page()else{break 'walk};
    let data=match self.list_page(&dir,pager.page,pager.size,time).await{Ok(data)=>data,Err(_)=>{c.issue("page_unavailable");break}};
    let total=numeric(data.get("total"));
    let empty=Vec::new();
    let raw=match data.get("content").and_then(Value::as_array){Some(v)=>v,None if data.get("content").is_some_and(Value::is_null)&&total==Some(0)=>&empty,None=>{c.issue("invalid_page");break}};
    let status=pager.accept(raw,total,&mut c);
    if matches!(status,PageStatus::Invalid("repeated_page")|PageStatus::Invalid("premature_empty_page")){if let PageStatus::Invalid(reason)=status{c.issue(reason);}break}
    c.success();let count=c.count_raw(raw.len());
    for row in raw.iter().take(count){
     let Some(name)=row.get("name").and_then(Value::as_str).filter(|s|safe_alist_name(s))else{c.issue("invalid_entry");continue};
     let Some(is_dir)=row.get("is_dir").and_then(Value::as_bool)else{c.issue("invalid_entry");continue};
     let path=format!("{}/{}",dir.trim_end_matches('/'),name);
     if !alist_contains(&self.root_path,&path){c.issue("outside_root");continue}
     if is_dir{
      if c.policy.include_subfolders&&depth<c.policy.max_depth{if visited.contains(&path){c.issue("directory_cycle")}else{todo.push((path,depth+1));}}
      else if c.policy.include_subfolders{c.issue("depth_limit")}
     }else if is_video_file(name)&&!c.add(media_from_file(&self.source_id,path,name)){break 'walk}
    }
    if count<raw.len(){break 'walk}
    match status{PageStatus::More if c.raw_entries>=c.policy.max_entries=>{c.issue("entry_limit");break 'walk},PageStatus::More=>{},PageStatus::Done=>break,PageStatus::Invalid(reason)=>{c.issue(reason);break}}
   }
  }
  Ok(c.finish())
 }
 async fn resolve_streams(&self,item:&MediaItem)->Result<Vec<StreamCandidate>,SourceError>{
  if item.source_id!=self.source_id||!alist_contains(&self.root_path,&item.source_path){return Err(SourceError::Config("Alist media outside configured root".into()))}
  let mut req=self.client.post(format!("{}/api/fs/get",self.base_url)).json(&serde_json::json!({"path":item.source_path}));
  if let Some(tok)=&self.token{req=req.header("Authorization",tok);}
  let res=req.send().await?;if !res.status().is_success(){return Err(SourceError::Protocol("Alist item unavailable".into()))}
  let env:AlistEnvelope<AlistGetData>=serde_json::from_slice(&body_limited(res).await?).map_err(|_|SourceError::Protocol("invalid Alist item response".into()))?;
  if env.code!=200{return Err(SourceError::Protocol("Alist item unavailable".into()))}
  let data=env.data.ok_or_else(||SourceError::Protocol("Alist item unavailable".into()))?;
  let parsed=parse_media_filename(&item.source_path);
  Ok(vec![StreamCandidate{id:stable_id("alist",&item.source_path),source_id:self.source_id.clone(),source_kind:SourceKind::Alist,label:"Alist 云盘直链".into(),
    url:data.raw_url,headers:data.header.unwrap_or_default(),specs:parsed.specs,subtitles:Vec::new(),danmaku:None,skip_segments:Vec::new(),measured_ttfb_ms:None}])
 }
}

#[cfg(test)]
mod tests{
 use super::*;
 #[test]
 fn alist_get_data_accepts_empty_string_json_string_and_object_headers(){
  let empty:AlistGetData=serde_json::from_str(r#"{"raw_url":"https://cdn.example/4k.mkv","header":""}"#).unwrap();
  assert_eq!(empty.raw_url,"https://cdn.example/4k.mkv");
  assert!(empty.header.is_none());

  let json_str:AlistGetData=serde_json::from_str(r#"{"raw_url":"https://cdn.example/4k.mkv","header":"{\"Referer\":\"https://pan.quark.cn/\"}"}"#).unwrap();
  assert_eq!(json_str.header.unwrap().get("Referer").map(String::as_str),Some("https://pan.quark.cn/"));

  let obj:AlistGetData=serde_json::from_str(r#"{"raw_url":"https://cdn.example/4k.mkv","header":{"User-Agent":"Biro"}}"#).unwrap();
  assert_eq!(obj.header.unwrap().get("User-Agent").map(String::as_str),Some("Biro"));
 }
}
