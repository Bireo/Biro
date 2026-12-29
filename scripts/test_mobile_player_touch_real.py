"""Actual localhost Edge touch-target regression with invented media and real Biro UI.
Only isolated E: profiles; no remote sites or personal catalog. No source URL is logged.
"""
from __future__ import annotations
import argparse,json,os,sys,tempfile,time
from pathlib import Path
sys.dont_write_bytecode=True
from test_ai_catalog_layout import prepare_layout_fixture,context_options,navigate,loopback
ROOT=Path(__file__).resolve().parents[1]
def run_view(pp,base,out,platform,w,h):
    out.mkdir()
    errors=[];external=[];results={}
    with tempfile.TemporaryDirectory(prefix='biro-mobile-touch-') as work:
        opts=context_options(Path(work),w,h)
        if platform=='ios':
            opts.update(user_agent='Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1',is_mobile=True,has_touch=True,device_scale_factor=1)
        browser=pp.chromium.launch_persistent_context(str(Path(work)/'userdata'),**opts)
        try:
            def route(r):
                if not loopback(r.request.url):external.append(r.request.resource_type);r.abort()
                else:r.continue_()
            browser.route('**/*',route)
            page=browser.pages[0];page.on('pageerror',lambda e:errors.append(str(e)[:160]))
            cdp=browser.new_cdp_session(page)
            page.goto(base+'?platform='+platform,wait_until='domcontentloaded',timeout=45000)
            navigate(page,'movie',True)
            page.locator('#catalogShell .poster-grid .poster-card').first.tap()
            page.wait_for_selector('#detailPlayPrimary',timeout=30000)
            page.locator('#detailPlayPrimary').tap()
            page.wait_for_function("""()=>{const v=document.getElementById('cinemaVideo');return v?.readyState>=2&&((v.getVideoPlaybackQuality?.().totalVideoFrames||0)>0||v.currentTime>0.01)}""",timeout=45000)
            page.wait_for_selector('#playerLoader',state='hidden',timeout=10000)
            page.evaluate("""async()=>{const mod=await import('/assets/mobile-ui.js');window.fixtureRefresh=()=>mod.refreshMobilePlayerUi();window.fixtureTimer=setInterval(window.fixtureRefresh,35);}""")
            def touch(locator,hold=0):
                locator.wait_for(state='visible',timeout=12000)
                locator.scroll_into_view_if_needed()
                box=locator.bounding_box();assert box,locator
                x,y=box['x']+box['width']/2,box['y']+box['height']/2
                assert page.evaluate("([x,y])=>{const e=document.elementFromPoint(x,y);return !!e?.closest('button')}",[x,y]),box
                cdp.send('Input.dispatchTouchEvent',{'type':'touchStart','touchPoints':[{'x':x,'y':y}]})
                if hold:page.wait_for_timeout(hold)
                cdp.send('Input.dispatchTouchEvent',{'type':'touchEnd','touchPoints':[]})
            def open_quality():
                if not page.locator('#mobilePopover.is-open [data-m-fit]').count():
                    # Bump HUD with a tap if the chrome timed out, without forcing
                    # the button or dispatching synthetic click handlers.
                    if not page.locator('#mQuickQualityBtn').is_visible():
                        page.touchscreen.tap(w/2,h/2)
                    page.locator('#mQuickQualityBtn').tap(timeout=10000)
                page.wait_for_selector('#mobilePopover.is-open [data-m-fit="contain"]')
                page.wait_for_timeout(300)
            def pick_fit(mode,hold=0):
                sel='#mobilePopover [data-m-fit="'+mode+'"]';loc=page.locator(sel)
                page.evaluate("(s)=>{window.fixtureTouchNode=document.querySelector(s)}",sel)
                touch(loc,hold)
                page.wait_for_function("(mode)=>document.querySelector('#playerStage')?.dataset.videoFit===mode",arg=mode,timeout=7000)
                page.wait_for_function("(s)=>document.querySelector(s)?.getAttribute('aria-pressed')==='true'",arg=sel)
                return {'fit':page.locator('#playerStage').get_attribute('data-video-fit'),
                    'sameNode':page.evaluate("(s)=>window.fixtureTouchNode===document.querySelector(s)",sel),
                    'objectFit':page.locator('#cinemaVideo').evaluate("el=>getComputedStyle(el).objectFit")}
            open_quality()
            # Real touch held while production refresh runs every 35ms, and a
            # genuine short tap on another option. Both must keep their nodes.
            for fit,hold in [('cover',550),('fill',0),('contain',400)]:
                data=pick_fit(fit,hold);assert data['sameNode'] and data['objectFit']==fit,data;results['fit_'+fit]=data
            page.screenshot(path=str(out/'quality-touch.png'))
            loc=page.locator('#mobilePopover [data-m-fit="contain"]');loc.focus()
            page.wait_for_timeout(180)
            assert loc.evaluate('el=>el===document.activeElement'),'telemetry stole keyboard focus'
            results['focusRetained']=True
            page.evaluate("window.fixtureResizeNode=document.querySelector('#mobilePopover [data-m-fit=cover]')")
            page.set_viewport_size({'width':h,'height':w});page.wait_for_timeout(500)
            results['popoverRetainedOnResize']=bool(page.locator('#mobilePopover.is-open [data-m-fit="cover"]').count()) and page.evaluate("window.fixtureResizeNode===document.querySelector('#mobilePopover [data-m-fit=cover]')")
            if page.locator('#mobilePopover.is-open [data-m-fit="cover"]').count()==0:
                open_quality()
            data=pick_fit('cover',300);assert data['sameNode'],data;results['afterResize']=data
            page.screenshot(path=str(out/'quality-resize.png'))
            # Anchor may be inside chrome but backing layer intentionally catches
            # outside touch. A physical tap outside closes the floating surface.
            page.evaluate("""()=>{window.fixtureOutside=(()=>{for(let y=8;y<innerHeight-8;y+=24)for(let x=8;x<innerWidth-8;x+=24){if(document.elementFromPoint(x,y)?.id==='mobilePopoverLayer')return [x,y]}return null})()}""")
            outside=page.evaluate('window.fixtureOutside');assert outside,'no visible dismiss region'
            page.touchscreen.tap(*outside)
            page.wait_for_selector('#mobilePopover.is-open',state='detached')
            results['physicalDismiss']=True
            page.locator('#mQuickSpeedBtn').tap(timeout=10000);page.wait_for_selector('#mobilePopover.is-open [data-m-rate="1.25"]')
            page.wait_for_timeout(300);touch(page.locator('#mobilePopover [data-m-rate="1.25"]'),400)
            page.wait_for_function("()=>Math.abs(document.querySelector('#cinemaVideo').playbackRate-1.25)<0.01",timeout=6000)
            page.wait_for_selector('#mobilePopover.is-open',state='detached')
            results['speed']=1.25
            page.evaluate('clearInterval(window.fixtureTimer)')
            assert not errors and not external,(errors,external)
            print(platform,'PASS touch cover/fill/contain, focus, resize, dismiss, speed',flush=True)
        except Exception as exc:
            results['failure']=str(exc)[:1000]
            try:page.screenshot(path=str(out/'failure.png'))
            except Exception:pass
            print(platform,'FAIL',results['failure'],flush=True)
        finally:
            results['pageErrors']=errors;results['externalBlocked']=len(external)
            (out/'metrics.json').write_text(json.dumps(results,ensure_ascii=False,indent=2),encoding='utf8')
            browser.close()
    return results
def run():
    parser=argparse.ArgumentParser();parser.add_argument('--binary',type=Path,required=True);parser.add_argument('--out',type=Path,required=True);parser.add_argument('--platform',choices=['android','ios'],action='append')
    a=parser.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=True)
    for k in ('TEMP','TMP','TMPDIR'):os.environ[k]=str(out)
    tempfile.tempdir=str(out);sys.path.insert(0,str(ROOT/'scripts'/'biro_benchmark'))
    import ai_fixture as af
    from playwright.sync_api import sync_playwright
    prepare_layout_fixture(af)
    b=af.B_ROWS[0];af.B_ROWS[0]=(b[0],b[1],af.A_ROWS[0][2])
    metrics={}
    with af.serve_ai(out) as (fixture,origin),af.real_ai_server(a.binary.resolve(),out/'profile',origin) as base,sync_playwright() as pp:
        for platform in a.platform or ('android','ios'):
            metrics[platform]=run_view(pp,base,out/platform,platform,390,830)
    (out/'metrics.json').write_text(json.dumps(metrics,ensure_ascii=False,indent=2),encoding='utf8')
    if any('failure' in m for m in metrics.values()):sys.exit(1)
if __name__=='__main__':run()
