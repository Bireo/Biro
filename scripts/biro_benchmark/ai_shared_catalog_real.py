#!/usr/bin/env python3
"""Real localhost AI catalogue using shared Biro shell and global search. Own synthetic media only."""
import argparse,contextlib,json,pathlib,sys,tempfile,time
from urllib.parse import urlsplit,parse_qs,quote
sys.dont_write_bytecode=True
from run import configure_bench_storage,digest,ROOT,cmd
from ai_fixture import serve_ai,real_ai_server,A,B,EXACT,PREFIX,provider_id
from ai_search_real import backend,api,request,AI,SUG,DETAIL,FAV,phase,wait_idle
from catalog_reference import METRIC_JS
from api_contract import require

SHELL='#catalogShell[data-catalog-view="ai_short_drama"]'
def long_clip(folder):
    path=folder/'owned-test-pattern.mp4'
    cmd(['ffmpeg','-v','error','-nostdin','-f','lavfi','-i','testsrc2=size=320x180:rate=24:duration=16',
         '-an','-c:v','libx264','-threads','1','-pix_fmt','yuv420p','-profile:v','baseline','-bf','0',
         '-g','24','-movflags','+frag_keyframe+empty_moov+default_base_moof',str(path)])
    return path.read_bytes()

def metrics_ok(m,width):
    e=m['elements'];expected={1747:{'x':86,'w':1576,'font':'30px','cols':8,'poster':181},
                 1280:{'x':52,'w':1176,'font':'30px','cols':6,'poster':181},
                 390:{'x':14,'w':362,'font':'17px','cols':3,'poster':116}}[width]
    require(e['shell'] and e['title'] and e['toolbar'] and e['grid'] and e['poster'],'AI no shared shell/grid/toolbar')
    require(not m['standaloneAiRoot'] and not m['standaloneAiSourcePanel'],'previous independent AI page/authorization panel still mounted')
    require(e['title']['font']==expected['font'],'heading typography different from regular catalog')
    for key in ('toolbar','grid'):
        require(abs(e[key]['x']-expected['x'])<=2 and abs(e[key]['w']-expected['w'])<=3,key+' width/gutter different from regular catalog')
    require(len(e['grid']['gridColumns'].split())==expected['cols'],'grid column count different')
    require(abs(e['poster']['w']-expected['poster'])<=2 and abs(e['poster']['h']/e['poster']['w']-1.5)<.03,'poster size/aspect differs')
    require(m['pageScrollWidth']<=m['innerWidth']+2,'horizontal overflow')
    require(len(m.get('statusText') or '')<=100,'overlong status line')

def browser_trial(browser,base,fixture,origin,width,height,theme,out,index):
    phase(fixture,'boot-shared')
    api(base,'/api/settings',body={'theme':theme,'filterLowQuality':True,'rememberProgress':True})
    r={'viewport':[width,height],'theme':theme,'checks':[],'browser_calls':[],'page_errors':[],'blocked_browser':0}
    kw={'user_agent':'Mozilla/5.0 (Linux; Android 14; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0 Mobile Safari/537.36','is_mobile':True,'has_touch':True} if width<600 else {}
    ctx=browser.new_context(viewport={'width':width,'height':height},color_scheme=theme,service_workers='block',**kw)
    held=[]
    def gate(route):
        req=route.request;u=urlsplit(req.url);path=u.path
        local=req.url.startswith(base+'/')
        ownvideo=req.url.startswith(origin+'/clip-')
        localmedia=local and path.startswith(('/api/media/','/api/media-proxy/'))
        allow=ownvideo and fixture.phase=='shared-own-playback'
        if local:
            allow=(req.method=='GET' and path in ('/','/favicon.ico') or path.startswith('/assets/') or
                   path in (AI,SUG,FAV,'/api/discover','/api/settings','/api/hardware','/api/ai/status','/api/vod/sources',
                            '/api/browse','/api/catalog','/api/search','/api/library','/api/hub/state','/api/episode-progress','/api/progress',
                            '/api/cast/handoff/pending') or path.startswith(DETAIL) or path.startswith('/api/image') or path=='/api/img' or
                   (fixture.phase=='shared-own-playback' and (localmedia or path.startswith(('/api/play/','/api/media/','/api/subtitles','/api/streams')))))
            if req.resource_type=='media' and not (localmedia and fixture.phase=='shared-own-playback'):allow=False
        if not allow:r['blocked_browser']+=1;route.abort();return
        if local and path.startswith('/api/'):
            q=parse_qs(u.query);item={'phase':fixture.phase,'path':path,'method':req.method}
            if path==SUG:item.update(q=q.get('q',[''])[0],scope=q.get('scope',[''])[0])
            r['browser_calls'].append(item)
            if path==SUG and fixture.phase=='shared-race' and item['q']=='\u51e1':
                z=route.fetch(timeout=8000);held.append((route,z));return
        route.continue_()
    ctx.route('**/*',gate)
    ctx.add_init_script('''(()=>{window.__biroTestDecoded={draws:0,first:null,last:null};const original=CanvasRenderingContext2D.prototype.drawImage;
      CanvasRenderingContext2D.prototype.drawImage=function(...args){const value=original.apply(this,args);
      const f=args[0];if(typeof VideoFrame!=='undefined'&&f instanceof VideoFrame&&Number.isFinite(f.timestamp)){
       const probe=window.__biroTestDecoded;probe.draws++;probe.first=probe.first??f.timestamp/1e6;probe.last=f.timestamp/1e6;}return value;};})();''')
    page=ctx.new_page();page.set_default_timeout(8500);page.on('pageerror',lambda e:r['page_errors'].append(str(e)[:400]))
    def done(s):r['checks'].append(s)
    def action_tab(view):
        if width<600:
            if view=='ai_short_drama':page.locator('[data-mtab="ai_short_drama"]:visible').click()
            else:page.locator('[data-mtab="all"]:visible').click();page.locator('[data-mobile-cat-view="'+view+'"]:visible').click()
        else:page.locator('[data-view="'+view+'"]:visible').click()
    try:
        page.goto(base+'/',wait_until='domcontentloaded',timeout=15000);action_tab('ai_short_drama')
        page.locator(SHELL).wait_for(timeout=12000);page.locator(SHELL+' .poster-card').first.wait_for(timeout=12000)
        page.wait_for_function('t=>document.documentElement.classList.contains("theme-light")===(t==="light")',arg=theme,timeout=8000)
        wait_idle(page);page.wait_for_timeout(650)
        m=page.evaluate(METRIC_JS);r['metrics']=m;metrics_ok(m,width)
        if out:page.screenshot(path=str(out/f'ai-{width}-{theme}.png'))
        done('shared catalog shell, header, toolbar, grid/gutters/posters match regular UI')
        before=page.locator(SHELL+' .poster-card').count();button=page.locator('#btnCatalogLoadMore')
        if button.is_visible() and button.is_enabled():
            button.click();page.wait_for_function('n=>document.querySelectorAll("#catalogShell .poster-card").length>n',arg=before,timeout=10000)
        ids=page.locator(SHELL+' [data-open-detail]').evaluate_all('(els)=>els.map(e=>e.dataset.openDetail)')
        require(len(ids)>24 and len(ids)==len(set(ids)),'shared catalog pages not complete or duplicate')
        done('shared load-more same stable snapshot')
        other=page.locator('#catalogSubStrip [data-cat-sub="\u5176\u4ed6"]')
        if other.is_visible():
            with page.expect_response(lambda z:urlsplit(z.url).path==AI,timeout=9000):other.click()
            page.wait_for_function("""id=>!!document.querySelector('[data-open-detail="'+id+'"]')""",arg=provider_id(A,'105'),timeout=10000)
            require(page.locator('[data-open-detail="'+provider_id(A,'104')+'"]').count()==0,'unknown category leaked comic card')
            with page.expect_response(lambda z:urlsplit(z.url).path==AI,timeout=9000):page.locator('#catalogSubStrip [data-cat-sub="\u5168\u90e8"]').click()
            done('shared category filter other excludes comic')
        else:raise AssertionError('missing shared other category')

        phase(fixture,'shared-search-boot');page.locator('#openSearchBtn').click()
        field=page.locator('#searchInput');field.wait_for(timeout=8000);listbox=page.locator('#searchSuggest [role=listbox]');opts=listbox.locator('[role=option]')
        require(field.get_attribute('role')=='combobox' and field.get_attribute('aria-controls')==listbox.get_attribute('id'),'global scoped combobox ARIA')
        wait_idle(page);phase(fixture,'shared-ime');p0=len(fixture.requests);d0=len(fixture.denied);r0=len(r['browser_calls'])
        field.evaluate("""e=>{e.dispatchEvent(new CompositionEvent('compositionstart',{bubbles:true,data:'fan'}));e.value='f';e.dispatchEvent(new InputEvent('input',{bubbles:true,isComposing:true,data:'f'}))}""")
        page.wait_for_timeout(450);require(not any(x['path']==SUG for x in r['browser_calls'][r0:]),'IME intermediate leaked request')
        field.evaluate("""(e,q)=>{e.value=q;e.dispatchEvent(new CompositionEvent('compositionend',{bubbles:true,data:q}));e.dispatchEvent(new InputEvent('input',{bubbles:true,data:q}))}""","\u51e1")
        opts.first.wait_for(timeout=8000)
        for q in ['\u51e1\u4eba',PREFIX,EXACT]:
            with page.expect_response(lambda z,q=q:urlsplit(z.url).path==SUG and parse_qs(urlsplit(z.url).query).get('q')==[q],timeout=8000):field.fill(q)
            opts.first.wait_for(timeout=8000)
        require(EXACT in opts.first.inner_text(),'visible exact title not first')
        require(all(x.get('scope')=='ai_short_drama' for x in r['browser_calls'][r0:] if x['path']==SUG),'AI global input used ordinary scope')
        phase(fixture,'shared-race');field.fill('\u51e1');page.wait_for_timeout(350);require(held,'test failed to hold real old response')
        field.fill(EXACT);page.wait_for_timeout(600);opts.first.wait_for(timeout=8000)
        for rt,z in held:
            try:rt.fulfill(response=z)
            except Exception:pass
        page.wait_for_timeout(350);require(EXACT in opts.first.inner_text() and field.input_value()==EXACT,'old response overwrote exact UI')
        field.press('ArrowDown');active=field.get_attribute('aria-activedescendant');require(active and page.locator('#'+active).get_attribute('aria-selected')=='true','no keyboard active option')
        field.press('Escape');require(field.get_attribute('aria-expanded')=='false' and page.locator(SHELL).count()==1,'first Escape navigated away')
        require(len(fixture.requests)==p0 and len(fixture.denied)==d0 and not any(x['path']=='/api/search' for x in r['browser_calls'][r0:]),'typed suggestions contacted upstream/full search')
        done('global AI scope: IME, first character, exact rank, real stale response, keyboard/Escape, zero provider traffic')
        # Pointer activation uses real suggestion detail. This is not a separate fake detail page.
        phase(fixture,'shared-suggest-detail');field.fill(PREFIX)
        opts.first.wait_for(timeout=8000)
        with page.expect_response(lambda z:z.url.startswith(base+DETAIL),timeout=10000) as got:opts.first.click()
        j=got.value.json();it=(j.get('detail',j).get('item') or {});require(j.get('ok') and it.get('id','').startswith('ai-short:'),'AI suggestion selected wrong detail route')
        page.locator('#detailFavBtn').wait_for(timeout=9000)
        done('real pointer selection opens exact existing detail')
        # Keep exact source identity even when same name exists. Verify a known item with actual card.
        # Exact suggestion detail records a search-origin navigation snapshot. Back may
        # correctly restore the Search Island rather than jump directly to the catalogue.
        for i in range(5):
            island=page.locator('#searchIsland')
            if page.locator(SHELL).is_visible() and not island.is_visible():break
            page.wait_for_timeout(450)
            close_search=page.locator('#closeSearchBtn')
            back=page.locator('#detailBackBtn')
            if island.is_visible() and close_search.is_visible():close_search.click()
            elif back.is_visible():back.click()
            else:page.keyboard.press('Escape')
            page.wait_for_timeout(450)
        require(page.locator(SHELL).is_visible(),'bounded legitimate back/dismiss actions did not restore shared AI catalog')
        done('search-origin detail returned to catalog using layered back/dismiss')
        row=page.locator('[data-open-detail="'+provider_id(A,'104')+'"]')
        if not row.count():
            page.locator('#openSearchBtn').click();page.locator('#searchInput').fill(EXACT)
            page.locator('#submitSearchBtn').click();row.wait_for(timeout=10000)
        row.click();fav=page.locator('#detailFavBtn');fav.wait_for(timeout=9000)
        state=api(base,FAV)['state'];present=any(it.get('id')==provider_id(A,'104') for it in state.get('favorites',[]))
        if not present:
            with page.expect_response(lambda z:urlsplit(z.url).path==FAV and z.request.method=='POST',timeout=8000):fav.click()
        state=api(base,FAV)['state'];require(any(it.get('id')==provider_id(A,'104') for it in state['favorites']) and not any(it.get('id')==provider_id(B,'901') for it in state['favorites']),'favorite identity persistence collision')
        require(page.locator('#detailPlayPrimary').is_enabled(),'synthetic known native stream unavailable')
        done('existing detail/favorite/continue entry with exact source ID')
        # Do not repeatedly overwrite progress while testing six viewport/theme combinations.
        # One real playback check exercises actual owned stream only.
        if index==0:
            phase(fixture,'shared-own-playback')
            media_requests=len(r['browser_calls'])
            page.locator('#detailPlayPrimary').click()
            page.locator('#playerOverlay').wait_for(state='visible',timeout=12000)
            page.wait_for_function("""()=>{const v=document.querySelector('#cinemaVideo');return !!(v&&v.readyState>=2&&v.currentTime>4.5)||!!(window.__biroTestDecoded?.draws>0&&window.__biroTestDecoded?.last>4.5)}""",timeout=18000)
            # HTML currentTime and decoded-frame counter are direct runtime evidence, not physical screen.
            v=page.locator('#cinemaVideo').evaluate("""v=>({time:v.currentTime,readyState:v.readyState,frames:v.getVideoPlaybackQuality?.().totalVideoFrames??null})""")
            d=page.evaluate('window.__biroTestDecoded');r['owned_playback']={'html_video':v,'actual_canvas_video_frames':d}
            require((v['readyState']>=2 and v['time']>4.5 and (v['frames'] is None or v['frames']>0)) or (d['draws']>0 and d['last']>4.5),'no observed decoded synthetic frame near resume')
            done('actual owned synthetic media: decoded frame and resume time')
            # Close only this temporary player's overlay; no user process/device involved.
            page.keyboard.press('Escape')
        require(not r['page_errors'],'uncaught browser exceptions '+str(r['page_errors']))
        r['ok']=True
    except Exception as e:r['ok']=False;r['error']=str(e)[:700]
    finally:
        for rt,z in held:
            try:rt.abort()
            except Exception:pass
        ctx.close()
    return r

def main():
    configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('server',type=pathlib.Path);p.add_argument('--out',type=pathlib.Path)
    p.add_argument('--screenshots',type=pathlib.Path);p.add_argument('--quick',action='store_true');a=p.parse_args();exe=a.server.resolve(strict=True)
    if a.out and a.out.exists():p.error('New output only')
    if a.screenshots:a.screenshots.mkdir(exist_ok=False,parents=True)
    report={'server_sha256':digest(exe.read_bytes()),'errors':[],'browser':[],'owned_fixture_only':True}
    with tempfile.TemporaryDirectory(prefix='biro-shared-ai-') as d:
        root=pathlib.Path(d)
        with serve_ai(root,clip=long_clip(root)) as (f,origin),real_ai_server(exe,root/'profile',origin) as base:
            try:
                report['backend']=backend(base,f)
                sid=provider_id(A,'104');eid=report['backend']['details'][sid]['episode_ids'][0]
                # Replace pre-existing tiny progress with explicit new event on the same exact episode.
                api(base,'/api/episode-progress',body=dict(media_id=sid,episode_id=eid,position_ms=5500,duration_ms=16000,
                    session_id='fixture-resume-long-v2',event_seq=1,timeline_revision='fixture-v1'))
                from playwright.sync_api import sync_playwright
                with sync_playwright() as pw:
                    b=pw.chromium.launch(channel='msedge',headless=True,args=['--disable-background-networking','--autoplay-policy=no-user-gesture-required'])
                    try:
                        report['browser_version']=b.version
                        sizes=[(1747,995,'dark'),(1280,768,'light'),(390,830,'dark')] if a.quick else [(w,h,t) for w,h in [(1747,995),(1280,768),(390,830)] for t in ('dark','light')]
                        for i,(w,h,t) in enumerate(sizes):report['browser'].append(browser_trial(b,base,f,origin,w,h,t,a.screenshots,i))
                    finally:b.close()
            except Exception as exc:report['errors'].append(str(exc)[:500])
            report['provider_calls']=f.requests;report['denied_proxy_calls']=f.denied
    report['ok']=not report['errors'] and bool(report['browser']) and all(x.get('ok') for x in report['browser'])
    if a.out:
        with a.out.open('x',encoding='utf8') as fp:json.dump(report,fp,indent=2,ensure_ascii=False)
    print(json.dumps({'ok':report['ok'],'errors':report['errors'],'browser':[{k:v for k,v in x.items() if k in ('viewport','theme','ok','checks','error','owned_playback')} for x in report['browser']]},ensure_ascii=True))
    return 0 if report['ok'] else 1
if __name__=='__main__':raise SystemExit(main())
