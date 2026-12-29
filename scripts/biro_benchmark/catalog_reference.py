#!/usr/bin/env python3
"""Measure actual locally served Biro catalog shell. No account, POST, or playback actions."""
import argparse,json,pathlib,sys,time
from urllib.parse import urlsplit
sys.dont_write_bytecode=True
from run import configure_bench_storage

METRIC_JS="""() => {
 const sel={shell:'#catalogShell',header:'#catalogShell .page-header',title:'#catalogTitleEl',status:'#catalogStatusLine',
   toolbar:'.catalog-filter-shell',matrix:'#catalogMatrixShell',grid:'.poster-grid',card:'.poster-grid .poster-card',poster:'.poster-grid .poster-frame'};
 const out={};
 for(const [k,v] of Object.entries(sel)){
  const el=document.querySelector(v);if(!el){out[k]=null;continue;}
  const r=el.getBoundingClientRect(),s=getComputedStyle(el);
  out[k]={x:Math.round(r.x),y:Math.round(r.y),w:Math.round(r.width),h:Math.round(r.height),
    font:s.fontSize,fontWeight:s.fontWeight,visibility:s.visibility,display:s.display,
    gridColumns:k==='grid'?s.gridTemplateColumns:null};
 }
 return {elements:out,titleText:document.querySelector('#catalogTitleEl')?.textContent??null,
   statusText:document.querySelector('#catalogStatusLine')?.textContent??null,
   cardCount:document.querySelectorAll('.poster-grid .poster-card').length,
   pageScrollWidth:document.documentElement.scrollWidth,innerWidth,innerHeight,
   phone:document.body.classList.contains('biro-mobile'),light:document.documentElement.classList.contains('theme-light'),
   standaloneAiRoot:Boolean(document.querySelector('#aiShortDramaPage')),standaloneAiSourcePanel:Boolean(document.querySelector('#aiShortSourcesPanel'))};
}"""

def main():
    storage=configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('base');p.add_argument('--out',type=pathlib.Path,required=True);p.add_argument('--ai',action='store_true');p.add_argument('--mobile-only',action='store_true')
    a=p.parse_args()
    u=urlsplit(a.base);base=a.base.rstrip('/')
    if u.scheme!='http' or u.hostname!='127.0.0.1' or not u.port or u.path not in ('','/'):p.error('Expected explicit localhost preview URL')
    out=a.out.resolve()
    if storage.parent not in out.parents:p.error('Use an E: verification directory')
    out.mkdir(exist_ok=False)
    from playwright.sync_api import sync_playwright
    report={'base':base,'timestamp_utc':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime()),'samples':[],'scope':'Observed actual localhost shell; catalog/poster metadata only. No media requests.'}
    with sync_playwright() as pw:
        b=pw.chromium.launch(channel='msedge',headless=True,args=['--disable-background-networking'])
        try:
            report['browser']=b.version
            for width,height in ([(390,830)] if a.mobile_only else [(1747,995),(1280,768),(390,830)]):
                kw={'user_agent':'Mozilla/5.0 (Linux; Android 14; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0 Mobile Safari/537.36','is_mobile':True,'has_touch':True} if width<600 else {}
                c=b.new_context(viewport={'width':width,'height':height},service_workers='block',**kw)
                def gate(r):
                    path=urlsplit(r.request.url).path
                    allowed=r.request.url.startswith(base+'/') and r.request.method=='GET' and r.request.resource_type!='media' and not path.startswith(('/api/media','/api/play','/api/hls','/api/remux','/api/transcode'))
                    if allowed:r.continue_()
                    else:r.abort()
                c.route('**/*',gate);page=c.new_page();page.set_default_timeout(12000)
                errs=[];page.on('pageerror',lambda e:errs.append(str(e)[:300]))
                try:
                    page.goto(base+'/',timeout=15000)
                    views=['movie','series','anime']+(['ai_short_drama'] if a.ai else [])
                    for view in views:
                        s={'viewport':[width,height],'view':view}
                        try:
                            if width<600:
                                mb='[data-mtab="ai_short_drama"]' if view=='ai_short_drama' else '[data-mtab="all"]'
                                if view=='ai_short_drama' or not page.locator('#catalogShell').count():page.locator(mb).click()
                                if view!='ai_short_drama':page.locator('[data-mobile-cat-view="'+view+'"]:visible').first.click()
                            else:page.locator('[data-view="'+view+'"]:visible').first.click()
                            page.locator('#catalogShell').wait_for(timeout=13000)
                            # The old catalog shows an immediate shell and asynchronously receives list data.
                            try:page.locator('.poster-grid .poster-card').first.wait_for(timeout=18000)
                            except Exception:pass
                            page.wait_for_timeout(500)
                            s.update(page.evaluate(METRIC_JS));s['ok']=bool(s.get('elements',{}).get('shell'))
                            page.screenshot(path=str(out/f'{width}-{view}.png'))
                        except Exception as e:s['ok']=False;s['failure']=str(e)[:500]
                        report['samples'].append(s)
                    report.setdefault('page_errors',[]).extend(errs)
                finally:c.close()
        finally:b.close()
    (out/'metrics.json').write_text(json.dumps(report,indent=2,ensure_ascii=False),encoding='utf8')
    print(json.dumps({'output':str(out),'samples':[{k:s.get(k) for k in ['viewport','view','ok','cardCount','failure']} for s in report['samples']],'page_errors':report.get('page_errors')},ensure_ascii=True))
    return int(any(not z.get('ok') for z in report['samples']))
if __name__=='__main__':raise SystemExit(main())
