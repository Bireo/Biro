use std::{collections::HashMap, net::{IpAddr, SocketAddr}, sync::Arc};
use reqwest::{dns::{Addrs, Name, Resolve, Resolving}, redirect::Policy, ClientBuilder};
use url::{Host, Url};
pub(crate) const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const MAX_MANIFEST_BYTES: usize = 4 * 1024 * 1024;

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a,b,c,_] = v.octets();
            !(a==0||a==10||a==127||a>=224||(a==100&&(64..=127).contains(&b))
            ||(a==169&&b==254)||(a==172&&(16..=31).contains(&b))||(a==192&&b==168)
            ||(a==192&&b==0&&(c==0||c==2))||(a==198&&(b==18||b==19||(b==51&&c==100)))
            ||(a==203&&b==0&&c==113))
        }
        IpAddr::V6(v) => {
            if let Some(v4)=v.to_ipv4_mapped(){return public_ip(v4.into());}
            let s=v.segments();
            // Exclude RFC 3849 documentation (2001:db8::/32) AND RFC 5180 benchmarking (2001:2::/48),
            // which Clash Verge Rev / Mihomo uses as its default IPv6 Fake-IP pool on Windows!
            (s[0]&0xe000)==0x2000
                && !(s[0]==0x2001&&s[1]==0x0db8)
                && !(s[0]==0x2001&&s[1]==0x0002&&s[2]==0x0000)
        }
    }
}
fn valid_local_ip(ip:IpAddr)->bool{
    if fake_tun_ip(ip){return false;}
    match ip{
        IpAddr::V4(v)=>!v.is_unspecified()&&!v.is_multicast()&&!v.is_broadcast()&&!v.is_link_local()&&v.octets()!=[100,100,100,200],
        IpAddr::V6(v)=>if let Some(v4)=v.to_ipv4_mapped(){valid_local_ip(v4.into())}else{!v.is_unspecified()&&!v.is_multicast()&&!v.is_unicast_link_local()},
    }
}
pub(crate) fn safe_http_url(raw:&str,allow_private_origin:bool)->bool{
    let Ok(url)=Url::parse(raw) else{return false;};
    if !matches!(url.scheme(),"http"|"https")||!url.username().is_empty()||url.password().is_some(){return false;}
    match url.host(){
        Some(Host::Ipv4(v))=>if allow_private_origin{valid_local_ip(v.into())}else{public_ip(v.into())},
        Some(Host::Ipv6(v))=>if allow_private_origin{valid_local_ip(v.into())}else{public_ip(v.into())},
        Some(Host::Domain(h))=>{let h=h.trim_end_matches('.').to_ascii_lowercase();
            if h=="metadata.google.internal"||h=="metadata"{return false;}
            allow_private_origin||(h.contains('.')&&!h.eq("localhost")&&!h.ends_with(".localhost")&&!h.ends_with(".local")&&!h.ends_with(".internal")&&!h.ends_with(".lan"))},
        None=>false,
    }
}
struct PublicDnsResolver;
impl Resolve for PublicDnsResolver{
 fn resolve(&self,name:Name)->Resolving{
    let host=name.as_str().to_owned();
    Box::pin(async move{
        let addresses:Vec<SocketAddr>=tokio::net::lookup_host((host.as_str(),0)).await?.collect();
        if !addresses.is_empty()&&addresses.iter().all(|a|public_ip(a.ip())){
            return Ok(Box::new(addresses.into_iter()) as Addrs);
        }
        // Under Clash/Mihomo/sing-box TUN Fake-IP (IPv4 198.18.0.0/15 and/or IPv6 fc00::/18,
        // fdfe:dcba:9876::/64), verify via independent DoH that the domain resolves strictly to
        // public IPs, then return verified public IPs first followed by TUN IPv4 Fake-IP as a
        // proxy-routed fallback for overseas CDNs blocked on direct connect.
        if only_fake_tun_addrs(&addresses){
            if let Some(mut verified)=CatalogImageDns::shared().resolve_public_tun_fallback(&host).await{
                append_tun_ipv4_fallback(&mut verified,&addresses);
                return Ok(Box::new(verified.into_iter()) as Addrs);
            }
        }
        Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied,"public media DNS resolved no uniformly public addresses").into())
    })
 }
}
pub(crate) fn is_public_ip_literal(raw:&str)->bool{
    let Ok(url)=Url::parse(raw) else{return false;};
    if !matches!(url.scheme(),"http"|"https")||!url.username().is_empty()||url.password().is_some(){return false;}
    match url.host(){
        Some(Host::Ipv4(v))=>public_ip(v.into()),
        Some(Host::Ipv6(v))=>public_ip(v.into()),
        _=>false,
    }
}
pub(crate) fn host_matches_domain_suffix(raw:&str,allowed_domains:&[String])->bool{
    if allowed_domains.is_empty(){return false;}
    let Ok(url)=Url::parse(raw) else{return false;};
    let Some(Host::Domain(h))=url.host() else{return false;};
    let host=h.trim_end_matches('.').to_ascii_lowercase();
    allowed_domains.iter().any(|d|{
        let suf=d.trim().trim_start_matches('.').to_ascii_lowercase();
        !suf.is_empty()&&(host==suf||host.ends_with(&format!(".{suf}")))
    })
}
pub(crate) fn public_client(builder:ClientBuilder,same_origin_only:bool)->ClientBuilder{
    builder.no_proxy().dns_resolver(Arc::new(PublicDnsResolver)).redirect(redirect_policy(false,same_origin_only))
}
// Explicitly configured LAN origins retain their normal resolver, but never
// connect via the TUN's reserved fake-IP addresses.
struct AuthorizedOriginDns;
impl Resolve for AuthorizedOriginDns{
 fn resolve(&self,name:Name)->Resolving{
    let host=name.as_str().to_owned();
    Box::pin(async move{
        let addresses:Vec<SocketAddr>=tokio::net::lookup_host((host.as_str(),0)).await?.collect();
        if addresses.is_empty()||addresses.iter().any(|a|!valid_local_ip(a.ip())){
            return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied,"configured media origin has no safe system address").into());
        }
        Ok(Box::new(addresses.into_iter()) as Addrs)
    })
 }
}
pub(crate) fn authorized_origin_client(builder:ClientBuilder)->ClientBuilder{
    builder.no_proxy().dns_resolver(Arc::new(AuthorizedOriginDns)).redirect(redirect_policy(true,true))
}
pub(crate) async fn resolves_configured_lan(raw:&str)->bool{
    let Ok(url)=Url::parse(raw)else{return false;};
    let Some(host)=url.host_str()else{return false;};
    let Ok(found)=tokio::net::lookup_host((host,0)).await else{return false;};
    let addrs:Vec<_>=found.collect();
    !addrs.is_empty()&&addrs.iter().all(|a|valid_local_ip(a.ip())&&!public_ip(a.ip()))
}
pub(crate) fn redirect_policy(allow_private_origin:bool,same_origin_only:bool)->Policy{
 Policy::custom(move|attempt|{
    if attempt.previous().len()>=8{return attempt.stop();}
    let same=attempt.previous().last().is_some_and(|p|p.origin()==attempt.url().origin());
    if !safe_http_url(attempt.url().as_str(),allow_private_origin&&same)||(same_origin_only&&!same){attempt.stop()}else{attempt.follow()}
 })
}
pub(crate) fn same_http_origin(a:&str,b:&str)->bool{
    match (Url::parse(a),Url::parse(b)){(Ok(x),Ok(y))=>matches!(x.scheme(),"http"|"https")&&x.origin()==y.origin(),_=>false}
}
pub(crate) fn sanitize_headers(input:HashMap<String,String>)->HashMap<String,String>{
    use reqwest::header::{HeaderName,HeaderValue};
    input.into_iter().take(64).filter_map(|(k,v)|{
        let key=k.to_ascii_lowercase();
        if key.starts_with("proxy-")||key.starts_with("x-forwarded-")||key.starts_with("sec-")
            ||matches!(key.as_str(),"host"|"connection"|"content-length"|"transfer-encoding"|"upgrade"|"te"|"trailer"|"expect"|"range"|"if-range"|"accept-encoding"|"forwarded"){return None;}
        if v.len()>8192||HeaderName::from_bytes(key.as_bytes()).is_err()||HeaderValue::from_str(&v).is_err(){return None;}
        Some((key,v))
    }).collect()
}
pub(crate) fn media_content_type(raw:&str)->&str{
    let lower=raw.to_ascii_lowercase();
    if lower.starts_with("video/")||lower.starts_with("audio/")||lower.starts_with("application/vnd.apple.mpegurl")
        ||lower.starts_with("application/x-mpegurl")||lower.starts_with("application/octet-stream"){raw}
    else{"application/octet-stream"}
}
pub(crate) fn raster_mime(bytes:&[u8])->Option<&'static str>{
    if bytes.len()>MAX_IMAGE_BYTES{return None;}
    if bytes.starts_with(&[0xff,0xd8,0xff]){return Some("image/jpeg");}
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n"){return Some("image/png");}
    if bytes.len()>=12&&bytes.starts_with(b"RIFF")&&&bytes[8..12]==b"WEBP"{return Some("image/webp");}
    if bytes.starts_with(b"GIF87a")||bytes.starts_with(b"GIF89a"){return (bytes.len()>=10).then_some("image/gif");}
    if bytes.len()>=16&&&bytes[4..8]==b"ftyp"&&matches!(&bytes[8..12],b"avif"|b"avis"){return Some("image/avif");}
    None
}
pub(crate) fn checked_image_mime(bytes:&[u8])->Option<&'static str>{
    let mime=raster_mime(bytes)?;
    let dims=if mime=="image/gif"{Some((u16::from_le_bytes(bytes[6..8].try_into().ok()?) as u32,u16::from_le_bytes(bytes[8..10].try_into().ok()?) as u32))}
        else if mime=="image/avif"{return Some(mime);}
        else{image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok()}?;
    (dims.0>0&&dims.1>0&&dims.0<=16384&&dims.1<=16384&&(dims.0 as u64)*(dims.1 as u64)<=64*1024*1024).then_some(mime)
}
pub(crate) async fn bounded_bytes(mut resp:reqwest::Response,limit:usize)->Option<Vec<u8>>{
    if resp.content_length().is_some_and(|l|l>limit as u64){return None;}
    let mut bytes=Vec::new();
    while let Some(chunk)=resp.chunk().await.ok()?{if bytes.len().saturating_add(chunk.len())>limit{return None;} bytes.extend_from_slice(&chunk);}
    Some(bytes)
}

// Image-only public DNS compatibility for networks using a reserved fake-IP TUN
// resolver. Never connect to fake addresses. Only HTTPS image domains actually
// emitted by the admitted catalog can access this independent, TLS-verified DNS.
use std::{sync::{Mutex, RwLock, Weak}, time::{Duration,Instant}};
const IMAGE_DNS_HOST_CAP:usize=2048;
const IMAGE_DNS_CACHE_CAP:usize=256;
type ImageDnsCache=HashMap<String,(Instant,Vec<SocketAddr>)>;

#[derive(Clone)]
pub(crate) struct CatalogImageDns{
    admitted:Arc<RwLock<HashMap<String,Instant>>>,
    cache:Arc<Mutex<ImageDnsCache>>,
    locks:Arc<Mutex<HashMap<String,Weak<tokio::sync::Mutex<()>>>>>,
    slots:Arc<tokio::sync::Semaphore>,
    doh:Option<reqwest::Client>,
    doh_fallback:Option<reqwest::Client>,
    doh_cf:Option<reqwest::Client>,
}
fn catalog_image_host(raw:&str)->Option<String>{
    let url=Url::parse(raw).ok()?;
    if url.scheme()!="https"||!safe_http_url(raw,false){return None;}
    let Host::Domain(host)=url.host()? else{return None;};
    canonical_doh_host(host)
}
fn canonical_doh_host(host:&str)->Option<String>{
    let h=host.trim_end_matches('.').to_ascii_lowercase();
    if h.len()>253||!h.contains('.')||h.parse::<IpAddr>().is_ok()
        ||[".local",".localhost",".internal",".lan",".home",".onion",".invalid",".test",".example",".arpa",".localdomain"].iter().any(|suffix|h.ends_with(suffix))
        ||h.split('.').any(|label|label.is_empty()||label.len()>63||label.starts_with('-')||label.ends_with('-')||!label.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-')){return None;}
    Some(h)
}
fn is_v4_fake_tun(ip:IpAddr)->bool{
    match ip{
        IpAddr::V4(v)=>{let [a,b,_,_]=v.octets();a==198&&(18..=19).contains(&b)},
        IpAddr::V6(v)=>v.to_ipv4_mapped().is_some_and(|x|is_v4_fake_tun(x.into())),
    }
}
fn is_v6_ula(ip:IpAddr)->bool{
    matches!(ip,IpAddr::V6(v) if (v.segments()[0]&0xfe00)==0xfc00)
}
fn fake_tun_ip(ip:IpAddr)->bool{
    if is_v4_fake_tun(ip){return true;}
    match ip{
        IpAddr::V6(v)=>{
            let s=v.segments();
            // Clash Verge Rev / Mihomo RFC 5180 IPv6 Fake-IP pool: 2001:2::/48
            // Mihomo / Clash Meta default ULA IPv6 Fake-IP pool: fc00::/18
            // sing-box default IPv6 Fake-IP pool: fdfe:dcba:9876::/64
            (s[0]==0x2001&&s[1]==0x0002&&s[2]==0x0000)
                ||(s[0]==0xfc00&&(s[1]&0xc000)==0)
                ||(s[0]==0xfdfe&&s[1]==0xdcba&&s[2]==0x9876)
        }
        IpAddr::V4(_)=>false,
    }
}
fn only_fake_tun_addrs(addrs:&[SocketAddr])->bool{
    if addrs.is_empty(){return false;}
    if addrs.iter().all(|a|fake_tun_ip(a.ip())){return true;}
    // Dual-stack TUN with custom IPv6 ULA fake-ip-range6 alongside RFC 2544 198.18.0.0/15
    addrs.iter().any(|a|is_v4_fake_tun(a.ip()))
        && addrs.iter().all(|a|fake_tun_ip(a.ip())||is_v6_ula(a.ip()))
}
fn append_tun_ipv4_fallback(verified:&mut Vec<SocketAddr>,system:&[SocketAddr]){
    // Only ever invoked AFTER DoH proved the domain resolves strictly to public IPs.
    for addr in system{
        if matches!(addr.ip(),IpAddr::V4(_))&&is_v4_fake_tun(addr.ip()){
            let normalized=SocketAddr::new(addr.ip(),0);
            if !verified.contains(&normalized){verified.push(normalized);}
            break;
        }
    }
}
fn parse_public_doh_answer(payload:&serde_json::Value,host:&str,kind:u16)->Option<(Vec<SocketAddr>,Duration)>{
    if payload.get("Status")?.as_u64()!=Some(0)||payload.get("TC").and_then(serde_json::Value::as_bool)==Some(true){return None;}
    // AliDNS returns a single Question object; other DoH JSON providers use
    // an array. Accept exactly one object in either representation.
    let question=match payload.get("Question")?{
        q if q.is_object()=>q,
        q if q.is_array()=>{let questions=q.as_array()?;if questions.len()!=1{return None;} &questions[0]},
        _=>return None,
    };
    if canonical_doh_host(question.get("name")?.as_str()?).as_deref()!=Some(host)
        ||question.get("type")?.as_u64()!=Some(kind as u64){return None;}
    let mut results=Vec::new();let mut ttl=300u64;
    let answers=match payload.get("Answer"){None=>return Some((results,Duration::from_secs(30))),Some(v)=>v.as_array()?};
    for answer in answers{
        let record=answer.get("type")?.as_u64()?;
        if record!=1&&record!=28{continue;}
        let ip:IpAddr=answer.get("data")?.as_str()?.parse().ok()?;
        // Refuse the complete answer if any claimed address is non-public,
        // even if another record looks usable.
        if !public_ip(ip)||((record==1)!=ip.is_ipv4()){return None;}
        if record!=kind as u64{continue;}
        ttl=ttl.min(answer.get("TTL").and_then(serde_json::Value::as_u64).unwrap_or(60));
        let addr=SocketAddr::new(ip,0);
        if !results.contains(&addr){results.push(addr);}
        if results.len()>64{return None;}
    }
    Some((results,Duration::from_secs(ttl.clamp(1,300))))
}
impl CatalogImageDns{
    pub(crate) fn shared()->Self{
        static INSTANCE:std::sync::OnceLock<CatalogImageDns>=std::sync::OnceLock::new();
        INSTANCE.get_or_init(Self::new).clone()
    }
    pub(crate) fn new()->Self{
        // Fixed public bootstraps, original resolver hostname/SNI, normal TLS
        // verification, no HTTP proxy or redirects. Only public domains
        // admitted by catalog/verified HTTPS redirect are ever sent here.
        let bootstrap=SocketAddr::from(([223,5,5,5],443));
        let doh=reqwest::Client::builder().no_proxy().resolve("dns.alidns.com",bootstrap)
            .redirect(Policy::none()).connect_timeout(Duration::from_millis(1800)).timeout(Duration::from_millis(2800))
            .tcp_nodelay(true).pool_max_idle_per_host(16).build().ok();
        let fallback_bootstrap=SocketAddr::from(([223,6,6,6],443));
        let doh_fallback=reqwest::Client::builder().no_proxy().resolve("dns.alidns.com",fallback_bootstrap)
            .redirect(Policy::none()).connect_timeout(Duration::from_millis(1800)).timeout(Duration::from_millis(2800))
            .tcp_nodelay(true).pool_max_idle_per_host(16).build().ok();
        let cf_bootstrap=SocketAddr::from(([1,1,1,1],443));
        let doh_cf=reqwest::Client::builder().no_proxy().resolve("cloudflare-dns.com",cf_bootstrap)
            .redirect(Policy::none()).connect_timeout(Duration::from_millis(1800)).timeout(Duration::from_millis(2800))
            .tcp_nodelay(true).pool_max_idle_per_host(16).build().ok();
        Self{admitted:Arc::default(),cache:Arc::default(),locks:Arc::default(),slots:Arc::new(tokio::sync::Semaphore::new(24)),doh,doh_fallback,doh_cf}
    }
    pub(crate) fn admit_catalog_url(&self,raw:&str){
        let Some(host)=catalog_image_host(raw) else{return;};
        if let Ok(mut hosts)=self.admitted.write(){
            hosts.retain(|_,t|t.elapsed()<Duration::from_secs(3600));
            if hosts.len()>=IMAGE_DNS_HOST_CAP&&!hosts.contains_key(&host){
                if let Some(old)=hosts.iter().min_by_key(|(_,t)|**t).map(|(h,_)|h.clone()){hosts.remove(&old);}
            }
            hosts.insert(host,Instant::now());
        }
    }
    fn contains_host(&self,host:&str)->bool{
        self.admitted.read().ok().and_then(|hosts|hosts.get(host).copied()).is_some_and(|t|t.elapsed()<Duration::from_secs(3600))
    }
    pub(crate) fn admitted_url(&self,url:&str)->bool{
        catalog_image_host(url).is_some_and(|host|self.contains_host(&host))
    }
    pub(crate) fn client_builder(&self,builder:ClientBuilder)->ClientBuilder{
        let policy=self.clone();
        builder.no_proxy().dns_resolver(Arc::new(self.clone())).redirect(Policy::custom(move|attempt|{
            if attempt.previous().len()>=8||catalog_image_host(attempt.url().as_str()).is_none(){return attempt.stop();}
            // A redirect from an actually admitted HTTPS image can introduce
            // a related CDN hostname. Validate all actual sockets as usual.
            if attempt.previous().last().is_some_and(|p|policy.admitted_url(p.as_str())){
                policy.admit_catalog_url(attempt.url().as_str());
            }
            attempt.follow()
        }))
    }
    fn cached(&self,host:&str)->Option<Vec<SocketAddr>>{
        self.cache.lock().ok().and_then(|cache|cache.get(host).filter(|(until,_)|*until>Instant::now()).map(|(_,v)|v.clone()))
    }
    async fn query_with(client:&reqwest::Client,endpoint:&str,host:&str,kind:u16)->Option<(Vec<SocketAddr>,Duration)>{
        let qtype=if kind==1{"A"}else{"AAAA"};
        let response=client.get(endpoint).query(&[("name",host),("type",qtype)])
            .header(reqwest::header::ACCEPT,"application/dns-json, application/json").send().await.ok()?.error_for_status().ok()?;
        let bytes=bounded_bytes(response,64*1024).await?;
        let value:serde_json::Value=serde_json::from_slice(&bytes).ok()?;
        parse_public_doh_answer(&value,host,kind)
    }
    async fn query(&self,host:&str,kind:u16)->Option<(Vec<SocketAddr>,Duration)>{
        if let Some(client)=self.doh.as_ref(){
            if let Some(res)=Self::query_with(client,"https://dns.alidns.com/resolve",host,kind).await{return Some(res);}
        }
        if let Some(client)=self.doh_fallback.as_ref(){
            if let Some(res)=Self::query_with(client,"https://dns.alidns.com/resolve",host,kind).await{return Some(res);}
        }
        if let Some(client)=self.doh_cf.as_ref(){
            if let Some(res)=Self::query_with(client,"https://cloudflare-dns.com/dns-query",host,kind).await{return Some(res);}
        }
        None
    }
    async fn resolve_verified(&self,host:&str)->Option<Vec<SocketAddr>>{
        if !self.contains_host(host){return None;}
        if let Some(v)=self.cached(host){return Some(v);}
        let lock={
            let mut locks=self.locks.lock().ok()?;
            locks.retain(|_,v|v.strong_count()>0);
            let next=locks.get(host).and_then(Weak::upgrade).unwrap_or_else(||Arc::new(tokio::sync::Mutex::new(())));
            locks.insert(host.to_owned(),Arc::downgrade(&next));
            next
        };
        let _host_lock=lock.lock().await;
        if let Some(v)=self.cached(host){return Some(v);}
        if !self.contains_host(host){return None;}
        let _slot=self.slots.acquire().await.ok()?;
        let (a,aaaa)=tokio::join!(self.query(host,1),self.query(host,28));
        // Never discard verified public IPv4 answers just because an AAAA lookup
        // timed out or returned an error, and prefer IPv4 first to avoid broken IPv6 stalls.
        let resolved=match(a,aaaa){
            (Some((mut v4,t4)),Some((v6,t6)))=>{
                let ttl=if v4.is_empty(){t6}else if v6.is_empty(){t4}else{t4.min(t6)};
                v4.extend(v6);
                Some((v4,ttl))
            }
            (Some((v4,t4)),None) if !v4.is_empty()=>Some((v4,t4)),
            (None,Some((v6,t6))) if !v6.is_empty()=>Some((v6,t6)),
            _=>None,
        };
        let (values,ttl)=match resolved{
            Some((v,t)) if !v.is_empty()=>(v,t.clamp(Duration::from_secs(60),Duration::from_secs(600))),
            _=> (Vec::new(),Duration::from_secs(8)),
        };
        // Host-only diagnostic, emitted once per uncached host resolution.
        tracing::info!(host=%host,verified_addresses=values.len(),ttl_seconds=ttl.as_secs(),"catalog image TLS DoH verification");
        if let Ok(mut cache)=self.cache.lock(){
            cache.retain(|_,(until,_)|*until>Instant::now());
            if cache.len()>=IMAGE_DNS_CACHE_CAP{
                if let Some(old)=cache.iter().min_by_key(|(_,v)|v.0).map(|(k,_)|k.clone()){cache.remove(&old);}
            }
            cache.insert(host.to_owned(),(Instant::now()+ttl,values.clone()));
        }
        Some(values)
    }
    async fn resolve_public_tun_fallback(&self,host:&str)->Option<Vec<SocketAddr>>{
        let name=canonical_doh_host(host)?;
        if let Some(v)=self.cached(&name){
            return (!v.is_empty()&&v.iter().all(|a|public_ip(a.ip()))).then_some(v);
        }
        let lock={
            let mut locks=self.locks.lock().ok()?;
            locks.retain(|_,v|v.strong_count()>0);
            let next=locks.get(&name).and_then(Weak::upgrade).unwrap_or_else(||Arc::new(tokio::sync::Mutex::new(())));
            locks.insert(name.clone(),Arc::downgrade(&next));
            next
        };
        let _host_lock=lock.lock().await;
        if let Some(v)=self.cached(&name){
            return (!v.is_empty()&&v.iter().all(|a|public_ip(a.ip()))).then_some(v);
        }
        let _slot=self.slots.acquire().await.ok()?;
        let (a,aaaa)=tokio::join!(self.query(&name,1),self.query(&name,28));
        let resolved=match(a,aaaa){
            (Some((mut v4,t4)),Some((v6,t6)))=>{
                let ttl=if v4.is_empty(){t6}else if v6.is_empty(){t4}else{t4.min(t6)};
                v4.extend(v6);
                Some((v4,ttl))
            }
            (Some((v4,t4)),None) if !v4.is_empty()=>Some((v4,t4)),
            (None,Some((v6,t6))) if !v6.is_empty()=>Some((v6,t6)),
            _=>None,
        };
        let (values,ttl)=match resolved{
            Some((v,t)) if !v.is_empty()&&v.iter().all(|a|public_ip(a.ip()))=>(v,t.clamp(Duration::from_secs(60),Duration::from_secs(600))),
            _=>return None,
        };
        if let Ok(mut cache)=self.cache.lock(){
            cache.retain(|_,(until,_)|*until>Instant::now());
            if cache.len()>=IMAGE_DNS_CACHE_CAP{
                if let Some(old)=cache.iter().min_by_key(|(_,v)|v.0).map(|(k,_)|k.clone()){cache.remove(&old);}
            }
            cache.insert(name,(Instant::now()+ttl,values.clone()));
        }
        Some(values)
    }
}
impl CatalogImageDns{
    async fn vetted_catalog_addrs(&self,host:&str,allow_fake_fallback:bool)->Option<Vec<SocketAddr>>{
        let system:Vec<SocketAddr>=tokio::net::lookup_host((host,0)).await.ok()?.collect();
        let public:Vec<SocketAddr>=system.iter().copied().filter(|a|public_ip(a.ip())).collect();
        if !public.is_empty(){return (public.len()==system.len()).then_some(public);}
        if allow_fake_fallback&&only_fake_tun_addrs(&system){
            let name=canonical_doh_host(host)?;
            let mut verified=self.resolve_verified(&name).await.filter(|a|!a.is_empty()&&a.iter().all(|v|public_ip(v.ip())))?;
            append_tun_ipv4_fallback(&mut verified,&system);
            return Some(verified);
        }
        None
    }
}
// Each registered, provenance-checked media token receives its own HTTPS
// hostname admission set while sharing a single process-wide HTTP connection
// pool (via `reqwest::Client::clone`, which is an Arc clone). This eliminates
// per-token TLS context & socket-pool allocation while keeping per-token
// hostname admissions strictly isolated.
#[derive(Clone)]
pub(crate) struct RegisteredMediaHttp{
    policy:CatalogImageDns,
    pub(crate) client:reqwest::Client,
}
impl RegisteredMediaHttp{
    fn shared_client()->Option<reqwest::Client>{
        static SHARED:std::sync::OnceLock<Option<reqwest::Client>>=std::sync::OnceLock::new();
        SHARED.get_or_init(||{
            reqwest::Client::builder().no_proxy().dns_resolver(Arc::new(PublicDnsResolver))
                .redirect(Policy::custom(|attempt|{
                    if attempt.previous().len()>=8||catalog_image_host(attempt.url().as_str()).is_none()
                        ||!attempt.previous().last().is_some_and(|p|p.origin()==attempt.url().origin()){
                        attempt.stop()
                    }else{attempt.follow()}
                }))
                .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36")
                .connect_timeout(Duration::from_secs(5)).read_timeout(Duration::from_secs(20))
                .tcp_nodelay(true).tcp_keepalive(Some(Duration::from_secs(30))).pool_max_idle_per_host(32)
                .build().ok()
        }).clone()
    }
    pub(crate) fn new(shared:&CatalogImageDns,root:&str)->Option<Self>{
        let policy=CatalogImageDns{admitted:Arc::default(),cache:shared.cache.clone(),locks:shared.locks.clone(),slots:shared.slots.clone(),doh:shared.doh.clone(),doh_fallback:shared.doh_fallback.clone(),doh_cf:shared.doh_cf.clone()};
        policy.admit_catalog_url(root);
        let client=Self::shared_client()?;
        Some(Self{policy,client})
    }
    pub(crate) fn admit(&self,raw:&str)->bool{
        if catalog_image_host(raw).is_none(){return false;}
        self.policy.admit_catalog_url(raw);
        self.policy.admitted_url(raw)
    }
    pub(crate) fn admitted(&self,raw:&str)->bool{self.policy.admitted_url(raw)}
}

// Used only for server-admitted public poster metadata. Verification and the
// actual image connector share the same process-wide DNS policy/cache. URL is
// never mutated; private responses and unknown or fake IPs remain disallowed.
pub(crate) async fn verified_public_catalog_image(url:&Url)->bool{
    if !safe_http_url(url.as_str(),false){return false;}
    let Some(Host::Domain(domain))=url.host() else{return false;};
    let Some(host)=canonical_doh_host(domain) else{return false;};
    let policy=CatalogImageDns::shared();
    let https=url.scheme()=="https";
    if https{policy.admit_catalog_url(url.as_str());}
    policy.vetted_catalog_addrs(&host,https).await.is_some()
}
impl Resolve for CatalogImageDns{
    fn resolve(&self,name:Name)->Resolving{
        let host=name.as_str().to_owned();let policy=self.clone();
        Box::pin(async move{
            if let Some(addrs)=policy.vetted_catalog_addrs(&host,true).await {
                // The validated IPs are the actual connection addresses;
                // reqwest preserves the original hostname/SNI.
                return Ok(Box::new(addrs.into_iter()) as Addrs);
            }
            Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied,"catalog image DNS resolved no verified public address").into())
        })
    }
}

#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn url_class_and_origins(){
    assert!(safe_http_url("https://example.com/media.mp4",false));
    assert!(!safe_http_url("http://127.0.0.1/media.mp4",false));
    assert!(safe_http_url("http://127.0.0.1/media.mp4",true));
    assert!(!safe_http_url("http://169.254.1.2/image",true));
    assert!(!safe_http_url("http://[::ffff:127.0.0.1]/video",false));
    assert!(!safe_http_url("https://user:secret@example.com/",false));
    assert!(same_http_origin("https://example.com/a","https://example.com/b"));
    assert!(!same_http_origin("https://example.com/a","https://example.com:444/b"));
 }
 #[test]fn image_doh_scope_and_answers(){
    use serde_json::json;
    assert!(only_fake_tun_addrs(&["198.18.1.2:0".parse().unwrap(),"198.19.0.2:0".parse().unwrap()]));
    assert!(only_fake_tun_addrs(&["[2001:2::66]:0".parse().unwrap()]));
    assert!(only_fake_tun_addrs(&["198.18.0.111:0".parse().unwrap(),"[2001:2::66]:0".parse().unwrap()]));
    assert!(!public_ip("2001:2::66".parse().unwrap()));
    assert!(only_fake_tun_addrs(&["[fc00::1]:0".parse().unwrap()]));
    assert!(only_fake_tun_addrs(&["[fc00:3fff::abcd]:0".parse().unwrap()]));
    assert!(only_fake_tun_addrs(&["[fdfe:dcba:9876::1]:0".parse().unwrap()]));
    assert!(only_fake_tun_addrs(&["198.18.1.2:0".parse().unwrap(),"[fc00::2]:0".parse().unwrap()]));
    assert!(only_fake_tun_addrs(&["198.18.1.2:0".parse().unwrap(),"[fd12:3456::1]:0".parse().unwrap()]));
    assert!(!only_fake_tun_addrs(&["[fd12:3456::1]:0".parse().unwrap()]));
    assert!(!only_fake_tun_addrs(&["[fc00::1]:0".parse().unwrap(),"127.0.0.1:0".parse().unwrap()]));
    assert!(!only_fake_tun_addrs(&["[fc00::1]:0".parse().unwrap(),"192.168.1.1:0".parse().unwrap()]));
    assert!(!only_fake_tun_addrs(&["198.18.1.2:0".parse().unwrap(),"127.0.0.1:0".parse().unwrap()]));
    assert!(!only_fake_tun_addrs(&[]));
    let good=json!({"Status":0,"Question":[{"name":"poster.example.com.","type":1}],"Answer":[{"type":1,"TTL":40,"data":"143.244.50.89"}]});
    // This is a synthetic public-looking unit fixture, not an actual DNS call.
    let (ips,ttl)=parse_public_doh_answer(&good,"poster.example.com",1).unwrap();
    assert_eq!(ips[0].ip().to_string(),"143.244.50.89");assert_eq!(ttl.as_secs(),40);
    // Real AliDNS response shape, with synthetic fixture values.
    let mut object=good.clone();object["TC"]=json!(false);object["Question"]=good["Question"][0].clone();
    let (object_ips,object_ttl)=parse_public_doh_answer(&object,"poster.example.com",1).unwrap();
    assert_eq!(object_ips,ips);assert_eq!(object_ttl,ttl);
    let nodata=json!({"Status":0,"TC":false,"Question":{"name":"poster.example.com.","type":28}});
    assert!(parse_public_doh_answer(&nodata,"poster.example.com",28).unwrap().0.is_empty());
    assert!(parse_public_doh_answer(&nodata,"poster.example.com",1).is_none());
    let mut multiple=object.clone();multiple["Question"]=json!([object["Question"],object["Question"]]);
    assert!(parse_public_doh_answer(&multiple,"poster.example.com",1).is_none());
    let mut invalid=object.clone();invalid["Question"]=json!("poster.example.com");
    assert!(parse_public_doh_answer(&invalid,"poster.example.com",1).is_none());
    let mut mismatched=object.clone();mismatched["Question"]["name"]=json!("unrelated.example.com");
    assert!(parse_public_doh_answer(&mismatched,"poster.example.com",1).is_none());
    let mut mixed=good.clone();mixed["Answer"].as_array_mut().unwrap().push(json!({"type":1,"TTL":60,"data":"127.0.0.1"}));
    assert!(parse_public_doh_answer(&mixed,"poster.example.com",1).is_none());
    let mut fake=good.clone();fake["Answer"][0]["data"]=json!("198.18.1.2");
    assert!(parse_public_doh_answer(&fake,"poster.example.com",1).is_none());
    assert!(parse_public_doh_answer(&good,"unrelated.example.com",1).is_none());
    let registry=CatalogImageDns::new();
    let media=RegisteredMediaHttp::new(&registry,"https://media.example.com/main.m3u8").unwrap();
    assert!(media.admitted("https://media.example.com/main.m3u8"));
    assert!(!media.admitted("https://poster.example.com/a.jpg"));
    assert!(!registry.admitted_url("https://media.example.com/main.m3u8"));
    assert!(!media.admit("https://127.0.0.1/secret"));
    assert!(!media.admit("https://private.local/secret"));
    assert!(!media.admit("http://media.example.com/downgrade"));
    assert!(media.admit("https://cdn.example.com/chunk.ts"));
    assert!(!registry.admitted_url("https://cdn.example.com/chunk.ts"));
    assert!(!safe_http_url("http://198.18.1.2/file",true));
    assert!(!registry.admitted_url("https://poster.example.com/a.jpg"));
    registry.admit_catalog_url("https://poster.example.com/a.jpg");
    assert!(registry.admitted_url("https://poster.example.com/b.jpg"));
    assert!(!registry.admitted_url("http://poster.example.com/b.jpg"));
    registry.admit_catalog_url("https://private.local/a.jpg");
    assert!(!registry.admitted_url("https://private.local/a.jpg"));
 }
 #[test]fn header_and_raster_boundaries(){
    let filtered=sanitize_headers(HashMap::from([("Host".into(),"x".into()),("Authorization".into(),"Bearer test".into()),("Cookie".into(),"x=y".into()),("X-Forwarded-For".into(),"bad".into())]));
    assert_eq!(filtered.len(),2);assert!(filtered.contains_key("authorization"));assert!(filtered.contains_key("cookie"));
    assert_eq!(media_content_type("text/html; charset=utf-8"),"application/octet-stream");
    assert_eq!(media_content_type("video/mp4"),"video/mp4");
    assert_eq!(raster_mime(b"<svg xmlns='http://www.w3.org/2000/svg'/>"),None);
    assert_eq!(checked_image_mime(b"GIF89a\x01\x00\x01\x00"),Some("image/gif"));
    assert_eq!(raster_mime(&vec![0;MAX_IMAGE_BYTES+1]),None);
 }
 #[test]fn cloud_redirect_domain_and_public_ip_checks(){
    let quark_domains = vec!["quark.cn".to_string()];
    assert!(host_matches_domain_suffix("https://dl-pc-zb.drive.quark.cn/file.mp4", &quark_domains));
    assert!(host_matches_domain_suffix("https://quark.cn/file.mp4", &quark_domains));
    assert!(!host_matches_domain_suffix("https://evil-quark.cn/file.mp4", &quark_domains));
    assert!(!host_matches_domain_suffix("https://quark.cn.evil.com/file.mp4", &quark_domains));
    assert!(is_public_ip_literal("https://112.80.248.75/video.mp4"));
    assert!(is_public_ip_literal("http://112.80.248.75:8080/video.mp4"));
    assert!(!is_public_ip_literal("http://127.0.0.1/secret"));
    assert!(!is_public_ip_literal("http://192.168.1.1/secret"));
    assert!(!is_public_ip_literal("http://198.18.1.2/fake"));
    assert!(!is_public_ip_literal("http://169.254.169.254/meta"));
    assert!(!is_public_ip_literal("https://example.com/video.mp4"));
 }
}
