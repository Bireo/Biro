#!/usr/bin/env python3
"""Read-only local old/new poster and hero regression comparison; never fetch playable media."""
import argparse,collections,ipaddress,json,pathlib,socket,sys,time,urllib.error,urllib.parse,urllib.request
from urllib.parse import urlsplit,parse_qs
sys.dont_write_bytecode=True
from run import configure_bench_storage
OPEN=urllib.request.build_opener(urllib.request.ProxyHandler({}))
def valid_base(v):
    u=urlsplit(v);return u.scheme=='http' and u.hostname=='127.0.0.1' and u.port and u.path in ('','/')
def image_probe(base,url):
    t=time.monotonic();u=urlsplit(url)
    try:
        with OPEN.open(base+'/api/img?'+urllib.parse.urlencode({'url':url,'w':440}),timeout=15) as f:
            b=f.read(16*1024*1024+1)
            return {'base':base,'status':f.status,'mime':f.headers.get('Content-Type'),'bytes':len(b),'seconds':round(time.monotonic()-t,3)}
    except urllib.error.HTTPError as e:return {'base':base,'status':e.code,'seconds':round(time.monotonic()-t,3)}
    except Exception as e:return {'base':base,'error':type(e).__name__,'seconds':round(time.monotonic()-t,3)}
def dns_class(host):
    try:
        ips=set(x[4][0] for x in socket.getaddrinfo(host,443,type=socket.SOCK_STREAM))
        return {'resolved_count':len(ips),'global':sum(ipaddress.ip_address(x).is_global for x in ips),'non_global':sum(not ipaddress.ip_address(x).is_global for x in ips)}
    except Exception as e:return {'error':type(e).__name__}
def main():
    configure_bench_storage();p=argparse.ArgumentParser(description=__doc__);p.add_argument('bases',nargs='+');p.add_argument('--out',type=pathlib.Path,required=True);p.add_argument('--skip-old-ai',action='store_true');a=p.parse_args()
    if len(a.bases)<2 or any(not valid_base(x) for x in a.bases):p.error('At least two explicit localhost URLs')
    a.out.mkdir(parents=True,exist_ok=False);r={'scope':'public poster/hero images and catalogue DOM only, same picture URLs through old/new localhost backends; no playable media','previews':[]}
    from playwright.sync_api import sync_playwright
    common_urls=[]
    with sync_playwright() as pw:
        b=pw.chromium.launch(channel='msedge',headless=True,args=['--disable-background-networking'])
        try:
            for base in a.bases:
                base=base.rstrip('/');port=urlsplit(base).port;c=b.new_context(viewport={'width':1747,'height':995},service_workers='block')
                def gate(rt):
                    path=urlsplit(rt.request.url).path
                    if rt.request.url.startswith(base+'/') and rt.request.method=='GET' and rt.request.resource_type!='media' and not path.startswith(('/api/media','/api/play','/api/hls','/api/remux','/api/transcode')):rt.continue_()
                    else:rt.abort()
                c.route('**/*',gate);page=c.new_page();page.set_default_timeout(10000)
                phase=['home'];responses=[];errs=[]
                page.on('response',lambda x:responses.append({'phase':phase[0],'status':x.status}) if urlsplit(x.url).path=='/api/img' else None)
                page.on('pageerror',lambda e:errs.append(str(e)[:200]))
                rows=[]
                try:
                    page.goto(base+'/',timeout=15000)
                    for view in (('home','movie') if a.skip_old_ai and base==a.bases[0].rstrip('/') else ('home','movie','ai_short_drama')):
                        phase[0]=view
                        if view!='home':page.locator('[data-view="'+view+'"]:visible').click()
                        try:
                            page.locator('.hero-backdrop, .poster-grid .poster-card, #appMain .poster-card').first.wait_for(timeout=18000)
                        except Exception:pass
                        page.wait_for_timeout(2600)
                        try:page.wait_for_function('Array.from(document.querySelectorAll("img.poster-img,img.hero-backdrop")).some(i=>i.complete&&i.naturalWidth>0)',timeout=25000)
                        except Exception:pass
                        if view=='home':
                            try:page.wait_for_function('Array.from(document.querySelectorAll("img.hero-backdrop")).some(i=>i.complete&&i.naturalWidth>0)',timeout=20000)
                            except Exception:pass
                        page.wait_for_timeout(1200)
                        x=page.evaluate("""() => {
                         const images=[...document.querySelectorAll('img.poster-img,img.hero-backdrop')];
                         const visible=i=>{let r=i.getBoundingClientRect();return r.width>0&&r.height>0&&r.top<innerHeight&&r.bottom>0};
                         const loaded=i=>i.complete&&i.naturalWidth>0;
                         const heroes=[...document.querySelectorAll('img.hero-backdrop')];const cards=[...document.querySelectorAll('.poster-card')];
                         const sourceUrls=images.slice(0,12).map(i=>i.src);
                         return {poster_elements:images.length,visible_images:images.filter(visible).length,loaded_images:images.filter(loaded).length,
                           visible_loaded:images.filter(i=>visible(i)&&loaded(i)).length,hero_images:heroes.length,
                           hero_loaded:heroes.filter(loaded).length,card_count:cards.length,visible_cards:cards.filter(visible).length,visible_cards_with_image:cards.filter(c=>visible(c)&&!!c.querySelector('img.poster-img')?.naturalWidth).length,sourceUrls};
                        }""")
                        srcs=x.pop('sourceUrls')
                        if base==a.bases[0].rstrip('/') and view in ('home','movie'):
                            for url in srcs:
                                p=urlsplit(url);u=parse_qs(p.query).get('url',[None])[0]
                                if p.path=='/api/img' and u and u not in common_urls:common_urls.append(u)
                        counts=collections.Counter(z['status'] for z in responses if z['phase']==view)
                        x.update(view=view,image_http=dict(counts))
                        rows.append(x);page.screenshot(path=str(a.out/f'{port}-{view}.png'))
                except Exception as e:r.setdefault('errors',[]).append(str(e)[:350])
                finally:c.close()
                r['previews'].append({'base':base,'pages':rows,'page_errors':errs})
        finally:b.close()
    same=[]
    for u in common_urls[:5]:
        remote=urlsplit(u)
        same.append({'host':remote.hostname,'dns':dns_class(remote.hostname),'results':[image_probe(base.rstrip('/'),u) for base in a.bases]})
    r['same_image_comparison']=same
    (a.out/'comparison.json').write_text(json.dumps(r,indent=2,ensure_ascii=False),encoding='utf8')
    print(json.dumps(r,ensure_ascii=True))
if __name__=='__main__':main()

