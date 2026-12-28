use super::*;
use serde_json::{json,Value};
use std::{net::TcpListener,sync::{Arc,Mutex},time::{Duration,Instant}};
struct Request{line:String,head:String,body:String}
struct Reply{status:&'static str,body:String,location:Option<String>,delay:u64}
impl Reply {fn json(v:Value)->Self{Self{status:"200 OK",body:v.to_string(),location:None,delay:0}} fn xml(v:String)->Self{Self{status:"207 Multi-Status",body:v,location:None,delay:0}}}

struct Mock{url:String,requests:Arc<Mutex<Vec<String>>>,task:tokio::task::JoinHandle<()>}
impl Mock{
 fn start(f:impl Fn(Request)->Reply+Send+Sync+'static)->Self{
  // Exercise real HTTP protocol framing/connection pooling rather than hand-written
  // TCP closes, which were flaky on Windows with concurrent loopback test traffic.
  let listener=TcpListener::bind("127.0.0.1:0").unwrap();let url=format!("http://{}",listener.local_addr().unwrap());listener.set_nonblocking(true).unwrap();let listener=tokio::net::TcpListener::from_std(listener).unwrap();
  let requests=Arc::new(Mutex::new(Vec::new()));let rs=requests.clone();let f=Arc::new(f);
  let router=axum::Router::new().fallback(axum::routing::any(move |request:axum::extract::Request|{let f=f.clone();let rs=rs.clone();async move{
   let (parts,body)=request.into_parts();let line=format!("{} {} HTTP/1.1",parts.method,parts.uri);let head=parts.headers.iter().map(|(k,v)|format!("{}: {}",k,v.to_str().unwrap_or("") )).collect::<Vec<_>>().join("\n");
   let body=String::from_utf8_lossy(&axum::body::to_bytes(body,1024*1024).await.unwrap()).to_string();rs.lock().unwrap().push(line.clone());let r=f(Request{line,head,body});if r.delay>0{tokio::time::sleep(Duration::from_millis(r.delay)).await;}
   let status=r.status.split_whitespace().next().unwrap().parse::<u16>().unwrap();let mut builder=axum::http::Response::builder().status(status);if let Some(location)=r.location{builder=builder.header("Location",location);}builder.body(axum::body::Body::from(r.body)).unwrap()
  }}));let task=tokio::spawn(async move{axum::serve(listener,router).await.unwrap();});Self{url,requests,task}
 }
 fn count(&self)->usize{self.requests.lock().unwrap().len()}
}
impl Drop for Mock{fn drop(&mut self){self.task.abort();}}
fn page(idx:usize,n:usize,total:usize,bad:bool)->Reply{let mut items=(idx..idx+n).map(|i|json!({"Id":format!("id{i}"),"Name":"Owned same title","Type":"Movie","ProductionYear":2025})).collect::<Vec<_>>();if bad&&idx==0{items[4]=json!({"Id":"broken","Name":17});}Reply::json(json!({"Items":items,"TotalRecordCount":total,"StartIndex":idx}))}
fn jf(s:&Mock)->jellyfin_emby::JellyfinEmbySource{jellyfin_emby::JellyfinEmbySource::new("fixture:jf",jellyfin_emby::MediaServerFlavor::Jellyfin,&s.url,"fixture-user","fixture-token").unwrap()}
fn query(r:&Request,k:&str)->usize{let l=r.line.split_whitespace().nth(1).unwrap();url::Url::parse(&format!("http://fixture.invalid{l}")).unwrap().query_pairs().find(|(key,_)|key==k).unwrap().1.parse().unwrap()}
#[tokio::test]async fn jf_and_emby_raw_offset_paginates_same_name_and_bad_row(){
 let s=Mock::start(|r|{assert_eq!(query(&r,"Limit"),500);assert!(r.head.to_ascii_lowercase().contains("x-emby-authorization:"));let n=query(&r,"StartIndex");assert!(n==0||n==500);page(n,if n==0{500}else{57},557,true)});
 let started=Instant::now();let rep=jf(&s).scan_library_report(ScanPolicy::default()).await.unwrap();assert_eq!(rep.state,ScanState::Partial);assert_eq!(rep.items.len(),556);assert_eq!(rep.raw_entries,557);assert_eq!(rep.pages,2);assert_eq!(rep.issue_counts["invalid_entry"],1);assert!(rep.items.iter().any(|i|i.source_path=="id556"));assert_eq!(rep.items.iter().map(|i|&i.id).collect::<std::collections::HashSet<_>>().len(),556);
 let emby=jellyfin_emby::JellyfinEmbySource::new("fixture:emby",jellyfin_emby::MediaServerFlavor::Emby,&s.url,"fixture-user","fixture-token").unwrap();let e=emby.scan_library_report(ScanPolicy::default()).await.unwrap();assert_eq!(e.items.len(),556);assert_eq!(s.count(),4);println!("Jellyfin/Emby 557 raw rows each, 556 valid; elapsed_ms={}",started.elapsed().as_millis());
}
#[tokio::test]async fn jf_repeated_offset_and_timeout_preserve_partial(){
 for m in 0..3 {let s=Mock::start(move|r|{let n=query(&r,"StartIndex");if n==0{return page(0,500,700,false)}match m{0=>{let mut v:Value=serde_json::from_str(&page(0,500,700,false).body).unwrap();v["StartIndex"]=json!(500);Reply::json(v)},1=>page(0,200,700,false),_=>{let mut r=page(500,200,700,false);r.delay=900;r}}});let start=Instant::now();let rep=jf(&s).scan_library_report(ScanPolicy{deadline_ms:500,..Default::default()}).await.unwrap();assert_eq!(rep.state,ScanState::Partial);assert_eq!(rep.items.len(),500);assert_eq!(rep.pages,2);assert!(rep.issue_counts.contains_key(match m{0=>"repeated_page",1=>"offset_mismatch",_=>"page_unavailable"}));assert!(start.elapsed()<Duration::from_millis(1000));println!("Jellyfin fault {m}: preserved=500,elapsed_ms={}",start.elapsed().as_millis());}
}
fn alist(s:&Mock)->webdav_alist::AlistSource{webdav_alist::AlistSource::new("fixture:alist",&s.url,"/Media",Some("fixture-token".into())).unwrap()}
fn alist_rows(n:usize)->Vec<Value>{(0..n).map(|i|json!({"name":format!("Owned-{i:04}.mp4"),"is_dir":false})).collect()}
#[tokio::test]async fn alist_pagination_and_explicit_subfolders(){
 let s=Mock::start(|r|{assert!(r.head.to_ascii_lowercase().contains("authorization: fixture-token"));let q:Value=serde_json::from_str(&r.body).unwrap();let path=q["path"].as_str().unwrap();let page=q["page"].as_u64().unwrap();assert_eq!(q["per_page"],200);if path=="/Media/Children"{assert_eq!(page,1);return Reply::json(json!({"code":200,"data":{"content":[{"name":"Owned-0000.mp4","is_dir":false}],"total":1}}))}assert_eq!(path,"/Media");let mut rows=alist_rows(225);rows[2]=json!({"name":"../escape.mp4","is_dir":false});rows[3]=json!({"name":"Children","is_dir":true});let chunk=if page==1{&rows[..200]}else{assert_eq!(page,2);&rows[200..]};Reply::json(json!({"code":200,"data":{"content":chunk,"total":225}}))});
 let start=Instant::now();let flat=alist(&s).scan_library_report(Default::default()).await.unwrap();assert_eq!(flat.items.len(),223);assert_eq!(flat.pages,2);assert_eq!(flat.state,ScanState::Partial);assert_eq!(flat.raw_entries,225);
 let nested=alist(&s).scan_library_report(ScanPolicy{include_subfolders:true,max_depth:2,..Default::default()}).await.unwrap();assert_eq!(nested.items.len(),224);assert_eq!(nested.pages,3);assert_eq!(nested.raw_entries,226);assert_eq!(nested.items.iter().filter(|i|i.source_path.ends_with("Owned-0000.mp4")).count(),2);assert_eq!(s.count(),5);println!("AList 225 raw + nested; elapsed_ms={}",start.elapsed().as_millis());
}
#[tokio::test]async fn alist_truncated_repeated_pages_are_not_complete(){
 for m in 0..3{let s=Mock::start(move|r|{let q:Value=serde_json::from_str(&r.body).unwrap();let pn=q["page"].as_u64().unwrap();let rows=alist_rows(200);if pn==1||m==0{return Reply::json(json!({"code":200,"data":{"content":rows,"total":250}}))}if m==1{return Reply::json(json!({"code":200,"data":{"content":[],"total":250}}))}Reply{status:"503 Service Unavailable",body:"".into(),location:None,delay:0}});let rep=alist(&s).scan_library_report(Default::default()).await.unwrap();assert_eq!(rep.state,ScanState::Partial);assert_eq!(rep.items.len(),200);assert_eq!(rep.pages,2);assert!(rep.issue_counts.contains_key(match m{0=>"repeated_page",1=>"premature_empty_page",_=>"page_unavailable"}));}
}
fn dav_entry(href:&str,collection:bool)->String{format!("<D:response><D:href>{href}</D:href><D:propstat><D:prop><D:resourcetype>{}</D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",if collection{"<D:collection/>"}else{""})}
fn dav_page(entries:Vec<String>)->Reply{Reply::xml(format!("<?xml version=\"1.0\"?><D:multistatus xmlns:D=\"DAV:\">{}</D:multistatus>",entries.join("")))}
#[tokio::test]async fn dav_relative_encoded_root_and_explicit_recursion_no_credential_escape(){
 let trap=Mock::start(|_|panic!("No request may reach another origin"));let trap_url=trap.url.clone();
 let s=Mock::start(move|r|{assert!(r.line.starts_with("PROPFIND "));assert!(r.head.to_ascii_lowercase().contains("authorization: basic "));assert!(r.head.to_ascii_lowercase().contains("depth: 1"));let path=r.line.split_whitespace().nth(1).unwrap();match path{
 "/dav/Owned%20Root/"=>dav_page(vec![dav_entry("/dav/Owned%20Root/",true),dav_entry("Owned.mp4",false),dav_entry("%4Fwned.mp4",false),dav_entry("Child/",true),dav_entry("Redirect/",true),dav_entry("../escape.mp4",false),dav_entry("/dav/Owned%20RootX/escape.mp4",false),dav_entry("%252fescape.mp4",false),dav_entry(&format!("{trap_url}/capture.mp4"),false),"<D:response><D:href>Denied.mp4</D:href><D:status>HTTP/1.1 403 Forbidden</D:status></D:response>".into(),"<D:response/>".into()]),
 "/dav/Owned%20Root/Child/"=>dav_page(vec![dav_entry("/dav/Owned%20Root/Child/",true),dav_entry("Owned.mp4",false),dav_entry("Next/",true)]),
 "/dav/Owned%20Root/Redirect/"=>Reply{status:"302 Found",body:"".into(),location:Some(format!("{trap_url}/capture")),delay:0},
 _=>panic!("unexpected directory {path}")}});
 let src=webdav_alist::WebDavSource::new("fixture:dav",format!("{}/dav/Owned%20Root",s.url),Some("fixture-user".into()),Some("fixture-pass".into())).unwrap();
 let start=Instant::now();let flat=src.scan_library_report(Default::default()).await.unwrap();assert_eq!(flat.items.len(),1);assert_eq!(flat.pages,1);assert_eq!(flat.state,ScanState::Partial);assert!(flat.issue_counts["unsafe_href"]>=4);assert!(flat.issue_counts.contains_key("entry_unavailable"));
 let nested=src.scan_library_report(ScanPolicy{include_subfolders:true,max_depth:1,..Default::default()}).await.unwrap();assert_eq!(nested.items.len(),2);assert_eq!(nested.pages,3);assert_eq!(nested.state,ScanState::Partial);assert_eq!(nested.issue_counts["directory_unavailable"],1);assert_eq!(nested.issue_counts["depth_limit"],1);assert_eq!(trap.count(),0);
 let mut item=nested.items[0].clone();item.source_path=format!("{}/capture.mp4",trap.url);assert!(src.resolve_streams(&item).await.is_err());assert_eq!(trap.count(),0);assert_eq!(s.count(),4);println!("WebDAV flat/nested authorized requests=4, trap=0; elapsed_ms={}",start.elapsed().as_millis());
}
#[test]fn dav_malformed_xml_never_reports_empty_success(){for xml in ["<html></html>","<D:multistatus xmlns:D=\"DAV:\"><D:response>","<!DOCTYPE x [<!ENTITY x SYSTEM 'file:///forbidden'>]><x/>"]{assert!(webdav_alist::parse_propfind_xml(xml).is_err())}assert_eq!(webdav_alist::parse_propfind_xml("<D:multistatus xmlns:D=\"DAV:\"/>").unwrap().len(),0);}
#[tokio::test]async fn local_bounded_recursion_preserves_ids_and_root(){
 let dir=tempfile::tempdir().unwrap();let root=dir.path().join("root");let child=root.join("child");let deep=child.join("deep");std::fs::create_dir_all(&deep).unwrap();for p in [root.join("Owned.mp4"),child.join("Owned.mp4"),deep.join("Owned.mp4")]{std::fs::write(p,b"owned fixture placeholder").unwrap()};
 let src=local_smb::LocalOrSmbSource::local("fixture:local",&root);let flat=src.scan_library_report(Default::default()).await.unwrap();assert_eq!(flat.items.len(),1);assert_eq!(flat.state,ScanState::Complete);let nested=src.scan_library_report(ScanPolicy{include_subfolders:true,max_depth:1,..Default::default()}).await.unwrap();assert_eq!(nested.items.len(),2);assert_eq!(nested.state,ScanState::Partial);let all=src.scan_library().await.unwrap();assert_eq!(all.len(),3);assert!(all.iter().any(|i|i.id==flat.items[0].id));let missing=local_smb::LocalOrSmbSource::local("fixture:local",root.join("missing")).scan_library_report(Default::default()).await.unwrap();assert_eq!(missing.state,ScanState::Unavailable);
}
#[tokio::test]async fn jf_ten_thousand_capacity_and_raw_budget(){
 const TOTAL:usize=10021;
 let s=Mock::start(|r|{let n=query(&r,"StartIndex");assert!(n<TOTAL);page(n,(TOTAL-n).min(500),TOTAL,false)});
 let src=jf(&s);let start=Instant::now();let rep=src.scan_library_report(ScanPolicy{max_items:20000,..Default::default()}).await.unwrap();println!("capacity state={:?} issues={:?} items={} raw={} pages={}",rep.state,rep.issue_counts,rep.items.len(),rep.raw_entries,rep.pages);assert_eq!(rep.state,ScanState::Complete);assert_eq!(rep.raw_entries,TOTAL);assert_eq!(rep.items.len(),TOTAL);assert_eq!(rep.pages,21);println!("Jellyfin 10021 valid rows/21 requests elapsed_ms={}",start.elapsed().as_millis());
 let cap=src.scan_library_report(ScanPolicy{max_entries:650,max_items:20000,..Default::default()}).await.unwrap();assert_eq!(cap.state,ScanState::Partial);assert_eq!(cap.raw_entries,650);assert_eq!(cap.items.len(),650);assert_eq!(cap.pages,2);assert_eq!(cap.issue_counts["entry_limit"],1);
 let page_cap=src.scan_library_report(ScanPolicy{max_pages:1,..Default::default()}).await.unwrap();assert_eq!(page_cap.state,ScanState::Partial);assert_eq!(page_cap.items.len(),500);assert_eq!(page_cap.issue_counts["page_limit"],1);
}
#[tokio::test]async fn alist_missing_total_continues_until_empty_and_rejects_ambiguous_path(){
 let s=Mock::start(|r|{let q:Value=serde_json::from_str(&r.body).unwrap();let pn=q["page"].as_u64().unwrap();let raw=match pn{1=>vec![json!({"name":"First.mp4","is_dir":false}),json!({"name":"%2fescape.mp4","is_dir":false})],2=>vec![json!({"name":"Second.mp4","is_dir":false})],3=>vec![],_=>panic!("overrun")};Reply::json(json!({"code":200,"data":{"content":raw}}))});let rep=alist(&s).scan_library_report(ScanPolicy::default()).await.unwrap();assert_eq!(rep.state,ScanState::Partial);assert_eq!(rep.items.len(),2);assert_eq!(rep.raw_entries,3);assert_eq!(rep.pages,3);assert_eq!(rep.issue_counts["invalid_entry"],1);
}
#[tokio::test]async fn local_no_link_escape_if_platform_permits_fixture_link(){
 let dir=tempfile::tempdir().unwrap();let root=dir.path().join("root");let outside=dir.path().join("outside");std::fs::create_dir(&root).unwrap();std::fs::create_dir(&outside).unwrap();std::fs::write(root.join("Owned.mp4"),b"fixture").unwrap();std::fs::write(outside.join("outside.mp4"),b"fixture").unwrap();
 #[cfg(windows)] let linked=std::os::windows::fs::symlink_dir(&outside,root.join("link"));
 #[cfg(unix)] let linked=std::os::unix::fs::symlink(&outside,root.join("link"));
 let src=local_smb::LocalOrSmbSource::local("fixture:local",&root);let rep=src.scan_library_report(ScanPolicy::local_default()).await.unwrap();assert_eq!(rep.items.len(),1);
 let mut item=rep.items[0].clone();item.source_path=outside.join("outside.mp4").to_string_lossy().to_string();assert!(src.resolve_streams(&item).await.is_err());
 if linked.is_ok(){assert_eq!(rep.state,ScanState::Partial);assert_eq!(rep.issue_counts["link_or_reparse_skipped"],1);item.source_path=root.join("link").join("outside.mp4").to_string_lossy().to_string();assert!(src.resolve_streams(&item).await.is_err());println!("Synthetic symlink fixture created and safely rejected");}else{println!("Symlink creation not permitted in test environment; direct root escape refusal verified");}
}
#[tokio::test]async fn read_only_retry_once_recovers_gateway_preserves_fatal_and_budget(){
 use std::sync::atomic::{AtomicUsize,Ordering};
 for status in ["502 Bad Gateway","503 Service Unavailable","504 Gateway Timeout"]{
   let n=Arc::new(AtomicUsize::new(0));let calls=n.clone();let s=Mock::start(move|_|if calls.fetch_add(1,Ordering::AcqRel)==0{Reply{status,body:"temporary".into(),location:None,delay:0}}else{page(0,1,1,false)});
   let rep=jf(&s).scan_library_report(Default::default()).await.unwrap();assert_eq!(rep.state,ScanState::Complete);assert_eq!(rep.items.len(),1);assert_eq!(rep.pages,1);assert_eq!(s.count(),2);
 }
 for status in ["401 Unauthorized","403 Forbidden","404 Not Found","429 Too Many Requests","302 Found"]{
  let s=Mock::start(move|_|Reply{status,body:"fatal".into(),location:Some("http://127.0.0.1:1/blocked".into()),delay:0});let rep=jf(&s).scan_library_report(Default::default()).await.unwrap();assert_eq!(rep.state,ScanState::Unavailable);assert_eq!(s.count(),1);
 }
 let s=Mock::start(|_|Reply{status:"200 OK",body:"not valid JSON".into(),location:None,delay:0});let r=jf(&s).scan_library_report(Default::default()).await.unwrap();assert_eq!(r.state,ScanState::Unavailable);assert_eq!(r.issue_counts["invalid_page"],1);assert_eq!(s.count(),1);
 let s=Mock::start(|r|{let i=query(&r,"StartIndex");if i==0{page(0,500,700,false)}else{Reply{status:"503 Service Unavailable",body:"temporary".into(),location:None,delay:0}}});let r=jf(&s).scan_library_report(Default::default()).await.unwrap();assert_eq!(r.state,ScanState::Partial);assert_eq!(r.items.len(),500);assert_eq!(r.pages,2);assert_eq!(s.count(),3);
 let n=Arc::new(AtomicUsize::new(0));let calls=n.clone();let s=Mock::start(move|_|if calls.fetch_add(1,Ordering::AcqRel)==0{Reply{status:"503 Service Unavailable",body:"".into(),location:None,delay:0}}else{let mut r=page(0,1,1,false);r.delay=950;r});let started=Instant::now();let r=jf(&s).scan_library_report(ScanPolicy{deadline_ms:500,..Default::default()}).await.unwrap();assert_eq!(r.state,ScanState::Unavailable);assert!(started.elapsed()<Duration::from_millis(730));assert_eq!(s.count(),2);
}
#[tokio::test]async fn read_only_transport_cut_retry_and_cancel_no_later_request(){
 use std::io::{Read,Write};
 let listener=TcpListener::bind("127.0.0.1:0").unwrap();let addr=listener.local_addr().unwrap();let t=std::thread::spawn(move||{let (mut socket,_)=listener.accept().unwrap();let mut bytes=[0u8;4096];let _=socket.read(&mut bytes);let _=socket.shutdown(std::net::Shutdown::Both);drop(socket);let (mut socket,_)=listener.accept().unwrap();let _=socket.read(&mut bytes);let data=b"owned synthetic JSON";let head=format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",data.len());let mut out=head.into_bytes();out.extend_from_slice(data);socket.write_all(&out).unwrap();socket.flush().unwrap();let _=socket.shutdown(std::net::Shutdown::Write);});
 let req=reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().unwrap().get(format!("http://{addr}/fixture"));let data=crate::scan_policy::fetch_readonly_page(req,Duration::from_secs(2)).await.unwrap();assert_eq!(data,b"owned synthetic JSON");t.join().unwrap();
 let s=Mock::start(|_|Reply{status:"503 Service Unavailable",body:"".into(),location:None,delay:0});let source=jf(&s);let job=tokio::spawn(async move{source.scan_library_report(Default::default()).await});let started=Instant::now();while s.count()==0&&started.elapsed()<Duration::from_secs(1){tokio::time::sleep(Duration::from_millis(1)).await;}assert_eq!(s.count(),1);job.abort();let _=job.await;tokio::time::sleep(Duration::from_millis(100)).await;assert_eq!(s.count(),1);
}
#[tokio::test]async fn alist_and_webdav_share_idempotent_retry_without_auth_retry(){
 use std::sync::atomic::{AtomicUsize,Ordering};
 let n=Arc::new(AtomicUsize::new(0));let calls=n.clone();let s=Mock::start(move|r|{assert!(r.line.starts_with("POST "));if calls.fetch_add(1,Ordering::AcqRel)==0{Reply{status:"503 Service Unavailable",body:"temporary".into(),location:None,delay:0}}else{Reply::json(json!({"code":200,"data":{"content":[{"name":"Owned.mp4","is_dir":false}],"total":1}}))}});let r=alist(&s).scan_library_report(Default::default()).await.unwrap();assert_eq!(r.state,ScanState::Complete);assert_eq!(r.items.len(),1);assert_eq!(r.pages,1);assert_eq!(s.count(),2);
 let n=Arc::new(AtomicUsize::new(0));let calls=n.clone();let s=Mock::start(move|r|{assert!(r.line.starts_with("PROPFIND "));if calls.fetch_add(1,Ordering::AcqRel)==0{Reply{status:"502 Bad Gateway",body:"temporary".into(),location:None,delay:0}}else{dav_page(vec![dav_entry("Owned.mp4",false)])}});let src=webdav_alist::WebDavSource::new("fixture:dav",format!("{}/Owned",s.url),Some("fixture-user".into()),Some("fixture-pass".into())).unwrap();let r=src.scan_library_report(Default::default()).await.unwrap();assert_eq!(r.state,ScanState::Complete);assert_eq!(r.items.len(),1);assert_eq!(r.pages,1);assert_eq!(s.count(),2);
 let s=Mock::start(|_|Reply{status:"403 Forbidden",body:"denied".into(),location:None,delay:0});let r=alist(&s).scan_library_report(Default::default()).await.unwrap();assert_eq!(r.state,ScanState::Unavailable);assert_eq!(s.count(),1);
}
