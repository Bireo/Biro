#!/usr/bin/env python3
"""Real localhost delayed catalog response geometry (320/390/430/820 landscape). Own fixture."""
import argparse,json,pathlib,sys,tempfile,time
from urllib.parse import urlsplit,parse_qs
sys.dont_write_bytecode=True
from run import configure_bench_storage,digest
import ai_fixture as af
from api_contract import require
from ai_search_real import api
MEASURE="""()=>{const g=document.querySelector('#catalogGridArea .poster-grid');const rows=[...document.querySelectorAll('#catalogGridArea .poster-grid > .skel-poster-card')];
 const rect=e=>{const x=e.getBoundingClientRect();return {x:x.x,y:x.y,w:x.width,h:x.height,r:x.right,b:x.bottom}};
 const rects=rows.map(c=>({cell:rect(c),box:rect(c.querySelector('.skel-poster-box'))}));
 const overlap=[];let overBox=0;
 for(let i=0;i<rects.length;i++){const a=rects[i].cell,z=rects[i].box;
  if(z.x<a.x-2||z.r>a.r+2||z.y<a.y-2||z.b>a.b+2)overBox++;
  for(let j=i+1;j<rects.length;j++){const b=rects[j].cell;const area=Math.max(0,Math.min(a.r,b.r)-Math.max(a.x,b.x))*Math.max(0,Math.min(a.b,b.b)-Math.max(a.y,b.y));if(area>4)overlap.push([i,j,area]);}}
 return {grid:g?rect(g):null,count:rows.length,overBox,overlap,scrollWidth:document.documentElement.scrollWidth,innerWidth,first:rects[0]||null};}"""
def check(m):
    require(m['count']>0 and m['grid'],'loading skeleton absent')
    require(m['overBox']==0 and not m['overlap'],'skeleton boxes/cells overlap')
    require(m['scrollWidth']<=m['innerWidth']+2,'loading horizontal overflow')
    z=m['first']['box'];require(z['w']>0 and z['h']>0 and abs(z['h']/z['w']-1.5)<.1,'skeleton poster aspect incorrect')

def main():
    configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('server',type=pathlib.Path);p.add_argument('--out',type=pathlib.Path);p.add_argument('--quick',action='store_true');a=p.parse_args()
    exe=a.server.resolve(strict=True);r={'server_sha256':digest(exe.read_bytes()),'cases':[]}
    # Ordinary and AI cards are invented fixtures; no real movie catalogue is accessed.
    af.CLASSES.update({94:'\u534e\u8bed\u7535\u5f71',95:'\u56fd\u4ea7\u5267',96:'\u65e5\u672c\u52a8\u6f2b'})
    af.A_ROWS[:0]=[(str(5000+i),94+i%3,'\u81ea\u5236\u76ee\u5f55 '+str(i)) for i in range(24)]
    from playwright.sync_api import sync_playwright
    with tempfile.TemporaryDirectory(prefix='biro-skeleton-') as d:
        root=pathlib.Path(d)
        with af.serve_ai(root) as (f,origin),af.real_ai_server(exe,root/'profile',origin) as base,sync_playwright() as pw:
            browser=pw.chromium.launch(channel='msedge',headless=True,args=['--disable-background-networking'])
            try:
                for width,height in ([(320,680),(820,430)] if a.quick else [(320,680),(390,830),(430,932),(820,430)]):
                    for view in ('movie','ai_short_drama'):
                        row={'viewport':[width,height],'view':view,'checks':[],'page_errors':[]}
                        c=browser.new_context(viewport={'width':width,'height':height},service_workers='block',is_mobile=True,has_touch=True,
                              user_agent='Mozilla/5.0 (Linux; Android 14; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0 Mobile Safari/537.36')
                        mode=['normal'];held=[];selected=('/api/catalog' if view=='movie' else '/api/ai-short-dramas')
                        def matches(u):
                            if u.path!=selected:return False
                            return view!='movie' or parse_qs(u.query).get('kind',[''])[0] in ('movie','movies')
                        def gate(rt):
                            u=urlsplit(rt.request.url)
                            local=rt.request.url.startswith(base+'/') and rt.request.method=='GET' and rt.request.resource_type!='media' and not u.path.startswith(('/api/media','/api/play','/api/hls'))
                            if not local:rt.abort();return
                            if matches(u):
                                if mode[0]=='hold':
                                    # Real backend response; only its browser delivery is delayed.
                                    z=rt.fetch(timeout=14000);held.append((rt,z));return
                                if mode[0]=='fail':
                                    rt.fulfill(status=503,content_type='application/json',body='{"ok":false,"error":"synthetic network interruption"}');return
                            rt.continue_()
                        c.route('**/*',gate);page=c.new_page();page.set_default_timeout(8000);page.on('pageerror',lambda e:row['page_errors'].append(str(e)[:400]))
                        def nav():
                            if view=='movie':
                                page.locator('[data-mtab=all]:visible').click()
                                page.locator('[data-mobile-cat-view=movie]:visible').click()
                            else:page.locator('[data-mtab=ai_short_drama]:visible').click()
                        def settle():
                            page.locator('#catalogShell[data-catalog-view="'+view+'"] .poster-card').first.wait_for(timeout=18000)
                        try:
                            page.goto(base+'/',timeout=15000)
                            mode[0]='hold';nav();page.locator('#catalogGridArea .skel-poster-card').first.wait_for(timeout=9000)
                            page.wait_for_timeout(350);m=page.evaluate(MEASURE);check(m);row['held_loading']=m;row['checks'].append('held real response: skeleton cells nonoverlapping')
                            require(held,'did not hold actual catalogue response')
                            mode[0]='normal'
                            for rt,z in held:rt.fulfill(response=z)
                            held.clear();settle();row['checks'].append('successful real response replaced skeleton with cards')
                            # Fresh navigation to a non-catalog view, then inject a real browser network failure.
                            page.locator('[data-mtab=home]:visible').click();mode[0]='fail';nav()
                            retry=page.locator('#btnCatalogRetry')
                            retry.wait_for(state='visible',timeout=16000)
                            require(page.evaluate('document.documentElement.scrollWidth-innerWidth')<=3,'error layout horizontal overflow')
                            row['checks'].append('failed response exposed same shared retry control')
                            mode[0]='hold';retry.click()
                            try:
                                page.locator('#catalogGridArea .skel-poster-card').first.wait_for(timeout=5000)
                            except Exception:
                                # Some stale-preserving retries retain last good real cards instead
                                # of replacing them with skeletons. Accept only a genuine held request
                                # and no overflow, not a silent no-op.
                                require(held and page.evaluate('document.documentElement.scrollWidth-innerWidth')<=3,'retry lacks safe loading/retained rows')
                            else:
                                page.wait_for_timeout(250);m=page.evaluate(MEASURE);check(m);row['retry_loading']=m
                            require(held,'retry did not issue real catalogue request')
                            mode[0]='normal'
                            for rt,z in held:rt.fulfill(response=z)
                            held.clear();settle()
                            row['checks'].append('retry real response and loading geometry recovered')
                            require(not row['page_errors'],'uncaught page error')
                            row['ok']=True
                        except Exception as e:row['ok']=False;row['error']=str(e)[:650]
                        finally:
                            for rt,z in held:
                                try:rt.abort()
                                except Exception:pass
                            c.close()
                        r['cases'].append(row)
            finally:browser.close()
    r['ok']=all(x.get('ok') for x in r['cases'])
    if a.out:
        with a.out.open('x',encoding='utf8') as f:json.dump(r,f,indent=2,ensure_ascii=False)
    print(json.dumps({'ok':r['ok'],'cases':[{k:v for k,v in x.items() if k in ('viewport','view','ok','checks','error')} for x in r['cases']]},ensure_ascii=True))
    return 0 if r['ok'] else 1
if __name__=='__main__':raise SystemExit(main())
