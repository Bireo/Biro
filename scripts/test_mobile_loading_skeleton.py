"""Real localhost Edge loading-state audit; delayed requests to an isolated synthetic Biro service.
No actual accounts, titles, media or external browser requests. Browser device sizes are simulations.
"""
from __future__ import annotations
import argparse,json,os,sys,tempfile
from pathlib import Path
from urllib.parse import urlsplit
sys.dont_write_bytecode=True
from test_ai_catalog_layout import prepare_layout_fixture,context_options,loopback
ROOT=Path(__file__).resolve().parents[1]
SIZES={'320':(320,720,'android'),'390':(390,830,'android'),'430':(430,932,'ios26'),'820':(820,1180,'ipad26'),'landscape':(820,390,'android')}
UA_PHONE='Mozilla/5.0 (Linux; Android 14; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/132.0.0.0 Mobile Safari/537.36'
UA_IPAD='Mozilla/5.0 (iPad; CPU OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Mobile/15E148 Safari/604.1'
CHECK="""selector=>{
 const root=document.querySelector(selector);if(!root)return {error:'missing root'};
 const elements=Array.from(root.querySelectorAll('.skel')).filter(e=>{const r=e.getBoundingClientRect();return r.width>0&&r.height>0;});
 const outside=[],overlaps=[],unclipped=[],cards=[];
 const r=e=>e.getBoundingClientRect();
 const tolerance=1.5, rects=elements.map(e=>({e,b:r(e)}));
 for(const {e,b} of rects){
  const p=e.parentElement,pb=r(p),s=getComputedStyle(e),after=getComputedStyle(e,'::after');
  if(b.left<pb.left-tolerance||b.right>pb.right+tolerance||b.top<pb.top-tolerance||b.bottom>pb.bottom+tolerance)outside.push([e.className,Math.round(b.width),Math.round(pb.width)]);
  if((s.overflowX!=='hidden'&&s.overflowX!=='clip')||!s.contain.includes('paint'))unclipped.push(e.className);
  if(after.pointerEvents!=='none')unclipped.push('pseudo '+e.className);
  if(e.classList.contains('skel-poster-box')){
   const card=e.closest('.skel-poster-card'),cb=card?r(card):null;
   cards.push({width:Math.round(b.width*100)/100,height:Math.round(b.height*100)/100,
     parentWidth:cb?Math.round(cb.width*100)/100:null,ratio:Math.round(b.width/b.height*1000)/1000});
  }
 }
 // Rectangles may be in a deliberately clipped rail, but never overlap another live placeholder.
 for(let i=0;i<rects.length;i++)for(let j=i+1;j<rects.length;j++){
  const a=rects[i],b=rects[j];const x=Math.min(a.b.right,b.b.right)-Math.max(a.b.left,b.b.left);
  const y=Math.min(a.b.bottom,b.b.bottom)-Math.max(a.b.top,b.b.top);
  if(x>tolerance&&y>tolerance)overlaps.push([a.e.className,b.e.className,Math.round(x),Math.round(y)]);
 }
 const first=elements[0],after=first?getComputedStyle(first,'::after'):null;
 return {count:elements.length,viewport:[innerWidth,innerHeight],docWidth:document.documentElement.scrollWidth,
  overflow:document.documentElement.scrollWidth>innerWidth+1,outside,overlaps,unclipped,cards,
  animationName:after?.animationName||null,rootHeight:Math.round(root.getBoundingClientRect().height*100)/100};
}"""
def run_view(pp,base,out,name,strict_discover=False):
    w,h,platform=SIZES[name];folder=out/name;folder.mkdir()
    holds=[];rule={'target':None,'mode':'pass'};errors=[];blocked=[]
    result={}
    with tempfile.TemporaryDirectory(prefix='biro-load-profile-') as work:
        opts=context_options(Path(work),w,h);opts.update(user_agent=UA_IPAD if platform=='ipad26' else UA_PHONE,is_mobile=True,has_touch=True,device_scale_factor=1)
        ctx=pp.chromium.launch_persistent_context(str(Path(work)/'userdata'),**opts)
        page=ctx.pages[0];page.on('pageerror',lambda e:errors.append(str(e)[:150]))
        def gate(route):
            req=route.request
            if not loopback(req.url) or req.resource_type=='media':
                blocked.append(req.resource_type);route.abort();return
            pathname=urlsplit(req.url).path
            target=rule['target']
            if target and (pathname==target or target.endswith('/') and pathname.startswith(target)):
                if rule['mode']=='hold':holds.append(route);return
                if rule['mode']=='fail':route.fulfill(status=500,content_type='application/json',body='{"ok":false,"error":"synthetic local failure"}');return
            route.continue_()
        ctx.route('**/*',gate)
        def hold(target,mode='hold'):
            assert not holds
            rule.update(target=target,mode=mode)
        def release(fail=False):
            rule.update(mode='fail' if fail else 'pass')
            for r in holds[:]:
                try:
                    if fail:r.fulfill(status=500,content_type='application/json',body='{"ok":false,"error":"synthetic local failure"}')
                    else:r.continue_()
                except Exception:pass
            holds.clear()
        def inspect(label,selector):
            page.wait_for_selector(selector,timeout=15000)
            page.wait_for_timeout(150)
            m=page.evaluate(CHECK,selector)
            page.screenshot(path=str(folder/(label+'.png')))
            result[label]=m
            (folder/'metrics.json').write_text(json.dumps(result,ensure_ascii=False,indent=2),encoding='utf8')
            assert m.get('count',0)>0,m
            assert not m['overflow'] and not m['outside'] and not m['overlaps'] and not m['unclipped'],m
            for c in m['cards']:
                assert c['parentWidth'] is not None and abs(c['width']-c['parentWidth'])<=1.2,c
                assert abs(c['ratio']-2/3)<=.025,c
            return m
        def open_movie():
            if platform=='ipad26':page.locator('#navPill [data-view="movie"]').click()
            else:
                page.locator('#mobileTabBar [data-mtab="all"]').click()
                page.locator('#catalogShell [data-mobile-cat-view="movie"]').click()
            page.wait_for_selector('#catalogShell[data-catalog-view="movie"] .poster-grid .poster-card',timeout=30000)
        def search_start(query):
            page.locator('#openSearchBtn').click();inp=page.locator('#searchInput');inp.wait_for()
            inp.fill(query);page.locator('#submitSearchBtn').click()
        def reopen_search(query):
            page.locator('#searchInput').fill(query);page.locator('#submitSearchBtn').click()
        def check_search_loading(label):
            page.wait_for_selector('#searchBody .skel-search-grid',timeout=12000)
            return inspect(label,'#searchBody .skel-search-grid')
        def check_detail_loading(label):
            page.wait_for_selector('.detail-page:not(#detailPageShell) .skel',timeout=12000)
            return inspect(label,'.detail-page:not(#detailPageShell)')
        try:
            hold('/api/discover');page.goto(base+'/?platform='+platform,wait_until='domcontentloaded')
            page.wait_for_selector('.skel-home-hero')
            if name in ('320','landscape'):
                page.evaluate("""()=>{for(const [k,v] of [['--safe-left','12px'],['--safe-right','14px'],['--safe-top','10px'],['--safe-bottom','16px']])document.documentElement.style.setProperty(k,v);document.documentElement.style.fontSize='125%';}""")
            inspect('home_loading','#appMain')
            homePlaceholderHeight=page.locator('.skel-home-hero').bounding_box()['height']
            page.emulate_media(reduced_motion='reduce')
            rm=inspect('home_reduced_motion','#appMain');assert rm['animationName']=='none',rm
            page.emulate_media(reduced_motion='no-preference')
            release();page.wait_for_selector('.skel-home-hero',state='detached',timeout=40000)
            result['home_success']=True
            if page.locator('.hero-section').count():
                actualH=page.locator('.hero-section').first.bounding_box()['height']
                result['home_hero_match']={'placeholder':homePlaceholderHeight,'actual':actualH}
                assert abs(homePlaceholderHeight-actualH)<=1.5,result['home_hero_match']
            # Search full results, failure/explicit retry, and stale cancellation.
            hold('/api/search');search_start('本地合成目录');check_search_loading('search_loading')
            searchPlaceholder=page.locator('.skel-search-card').first.bounding_box()
            release(True);page.wait_for_selector('#searchBody .skel-search-grid',state='detached',timeout=15000)
            result['search_failure_no_skeleton']=True;page.screenshot(path=str(folder/'search_failure.png'))
            hold('/api/search');reopen_search('本地合成目录');check_search_loading('search_retry_loading')
            release();page.wait_for_selector('#searchBody .skel-search-grid',state='detached',timeout=40000)
            result['search_success']=True
            page.wait_for_timeout(420)  # loaded row's existing entry scale settles before size comparison
            if page.locator('#searchBody .search-result-row').count():
                actual=page.locator('#searchBody .search-result-row').first.bounding_box()
                result['search_row_match']={'placeholder':searchPlaceholder['height'],'actual':actual['height']}
                assert abs(searchPlaceholder['height']-actual['height'])<=1.5,result['search_row_match']
            page.screenshot(path=str(folder/'search_success.png'))
            hold('/api/search');reopen_search('本地合成目录B');check_search_loading('search_cancel_loading')
            page.locator('#closeSearchBtn').click();release()
            page.wait_for_selector('#searchIsland',state='hidden');result['search_cancel_no_reopen']=True
            # Detail loading, real retry, and navigation cancellation.
            open_movie();hold('/api/detail/');page.locator('#catalogShell .poster-grid .poster-card').first.click()
            check_detail_loading('detail_loading');detailHeroLoading=page.locator('#detailFullHero').bounding_box()['height'];release(True);page.wait_for_selector('#detailErrRetry',timeout=20000)
            result['detail_failure_no_skeleton']=page.locator('.detail-page .skel').count()==0
            assert result['detail_failure_no_skeleton'];page.screenshot(path=str(folder/'detail_failure.png'))
            hold('/api/detail/');page.locator('#detailErrRetry').click();check_detail_loading('detail_retry_loading')
            release();page.wait_for_selector('#detailPageShell',timeout=40000);result['detail_success']=True
            page.wait_for_timeout(350)
            actualDetailHero=page.locator('#detailFullHero').bounding_box()['height']
            result['detail_hero_match']={'placeholder':detailHeroLoading,'actual':actualDetailHero}
            assert abs(detailHeroLoading-actualDetailHero)<=42,result['detail_hero_match']
            page.screenshot(path=str(folder/'detail_success.png'))
            page.locator('#detailBackBtn').click();page.wait_for_selector('#catalogShell .poster-grid .poster-card')
            hold('/api/detail/');page.locator('#catalogShell .poster-grid .poster-card').first.click();check_detail_loading('detail_cancel_loading')
            page.locator('#detailBackBtn').click();release();page.wait_for_selector('#catalogShell',timeout=16000);page.wait_for_timeout(300)
            assert page.locator('.detail-page').count()==0
            result['detail_cancel_no_reopen']=True
            if strict_discover:
                hold('/api/discover');page.goto(base+'/?platform='+platform,wait_until='domcontentloaded')
                page.wait_for_selector('.skel-home-hero');release(True)
                page.wait_for_selector('#appMain .empty-state-box',timeout=20000)
                assert page.locator('.skel-home-hero').count()==0
                btn=page.locator('#btnRetryDiscover')
                assert btn.is_visible()
                hold('/api/discover');btn.click();inspect('home_retry_loading','#appMain')
                release();page.wait_for_selector('.skel-home-hero',state='detached',timeout=40000)
                result['home_failure_retry']=True
                # Existing successful home content must survive a later refresh
                # error. Calendar's existing refresh action uses the same discover request.
                page.locator('#mobileTabBar [data-mtab="calendar"]').click()
                page.wait_for_selector('#calendarShell')
                hold('/api/discover')
                page.locator('#btnRefreshCalendar:visible,#btnRefreshCalendarHeader:visible').first.click()
                page.wait_for_timeout(120)
                page.locator('#mobileTabBar [data-mtab="home"]').click()
                page.wait_for_selector('.hero-section')
                assert page.locator('.skel-home-hero').count()==0
                release(True)
                page.get_by_text('发现刷新失败，保留上次内容',exact=True).wait_for(timeout=8000)
                assert page.locator('.hero-section').count()>0 and page.locator('.skel-home-hero').count()==0
                result['home_refresh_failure_retains_loaded']=True
                page.screenshot(path=str(folder/'home_refresh_failure_retained.png'))
                hold('/api/discover');page.goto(base+'/?platform='+platform,wait_until='domcontentloaded')
                page.wait_for_selector('.skel-home-hero');open_movie();release()
                page.wait_for_selector('#catalogShell[data-catalog-view="movie"]');page.wait_for_timeout(300)
                assert page.locator('.skel-home-hero').count()==0
                result['home_cancel_no_reopen']=True
            result['_observations']={'pageErrors':errors,'blockedBrowserRequests':len(blocked),'simulatedPlatform':platform}
            assert not errors,errors
            print(name,'PASS: home/search/detail delayed loading, scoped clipping, reduced motion, success/failure/retry/cancel',flush=True)
        except Exception as exc:
            result['failure']=str(exc)[:600];page.screenshot(path=str(folder/'failure.png'));print(name,'FAIL',result['failure'],flush=True)
        finally:
            release();ctx.close()
            (folder/'metrics.json').write_text(json.dumps(result,ensure_ascii=False,indent=2),encoding='utf8')
    return result

def run():
    parser=argparse.ArgumentParser();parser.add_argument('--binary',type=Path,required=True);parser.add_argument('--out',type=Path,required=True)
    parser.add_argument('--size',choices=SIZES,action='append');parser.add_argument('--strict-discover',action='store_true');a=parser.parse_args()
    out=a.out.resolve();out.mkdir(parents=True,exist_ok=True)
    for key in ('TEMP','TMP','TMPDIR'):os.environ[key]=str(out)
    tempfile.tempdir=str(out);sys.path.insert(0,str(ROOT/'scripts'/'biro_benchmark'))
    import ai_fixture as af
    from playwright.sync_api import sync_playwright
    prepare_layout_fixture(af)
    results={}
    with af.serve_ai(out,clip=b'') as (fixture,origin),af.real_ai_server(a.binary.resolve(),out/'profile',origin) as base,sync_playwright() as pp:
        for name in a.size or SIZES:
            results[name]=run_view(pp,base,out,name,a.strict_discover and name=='390')
            (out/'metrics.json').write_text(json.dumps(results,ensure_ascii=False,indent=2),encoding='utf8')
    if any('failure' in d for d in results.values()):sys.exit(1)
if __name__=='__main__':run()
