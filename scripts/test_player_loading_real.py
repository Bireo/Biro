"""Actual local Edge playback recovery tests; only an isolated invented-source Biro fixture.
Exercises ordinary and AI exact routes. No external provider links, accounts or protected media.
"""
from __future__ import annotations
import argparse,json,os,sys,tempfile,time
from pathlib import Path
from urllib.parse import urlsplit
sys.dont_write_bytecode=True
from test_ai_catalog_layout import prepare_layout_fixture,context_options,navigate as browse,loopback
ROOT=Path(__file__).resolve().parents[1]
MODES={'desktop':(1280,768,''),'mobile':(390,830,'android')}
def run_view(pp,base,out,mode,slow=False):
    w,h,platform=MODES[mode];mobile=bool(platform);folder=out/mode;folder.mkdir()
    metrics={};errors=[];external=[];events=[];held=[]
    rule={'register':'pass','media':'pass'}
    with tempfile.TemporaryDirectory(prefix='biro-recovery-profile-') as work:
        opts=context_options(Path(work),w,h)
        ctx=pp.chromium.launch_persistent_context(str(Path(work)/'userdata'),**opts)
        page=ctx.pages[0];page.on('pageerror',lambda e:errors.append(str(e)[:160]))
        def route_request(route):
            req=route.request;u=urlsplit(req.url)
            if not loopback(req.url):
                external.append(req.resource_type);route.abort();return
            if u.path=='/api/play/register' and req.method=='POST':
                behavior=rule['register'];events.append(('register',behavior))
                if behavior=='reject':
                    route.fulfill(status=200,content_type='application/json',body='{"ok":false,"code":"source_not_authorized","error":"isolated fixture registration refusal"}');return
                if behavior=='hold':held.append(route);return
            if req.resource_type=='media' or u.path.startswith('/clip-') or (u.path.startswith('/api/media/') and req.method=='GET'):
                behavior=rule['media'];events.append(('media',behavior))
                if behavior=='fail':route.fulfill(status=503,content_type='text/plain',body='isolated unavailable fixture');return
            route.continue_()
        ctx.route('**/*',route_request)
        def release():
            for r in held[:]:
                try:r.continue_()
                except Exception:pass
            held.clear()
        def terminal(label,exact=False):
            page.wait_for_selector('#playerEmptyState:not(.hidden)',timeout=65000)
            page.wait_for_selector('#playerLoader',state='hidden',timeout=8000)
            snap(label)
            data=page.evaluate("""()=>{const q=id=>document.getElementById(id),v=q('cinemaVideo');return {
                title:q('playerEmptyTitle')?.textContent,desc:q('playerEmptyDesc')?.textContent,
                loaderHidden:q('playerLoader')?.classList.contains('hidden'),errorShown:!q('playerEmptyState')?.classList.contains('hidden'),
                retryShown:!q('playerEmptyRetryBtn')?.classList.contains('hidden'),switchShown:!q('playerEmptySwitchBtn')?.classList.contains('hidden'),
                searchShown:!q('playerEmptySearchBtn')?.classList.contains('hidden'),paused:v?.paused,
                videoSourcePresent:Boolean(v?.getAttribute('src')),ariaBusy:q('playerOverlay')?.getAttribute('aria-busy')
            }}""")
            assert data['loaderHidden'] and data['errorShown'],data
            assert data['paused'] and not data['videoSourcePresent'] and data['ariaBusy']=='false',data
            assert data['title'] and not ('正在缓冲' in data['title'] or '高清' in data['title']),data
            if exact:assert not data['searchShown'],data
            metrics[label]=data;return data
        def stale_notifications():
            # Simulated delayed events from the retired source must not recreate loading.
            page.evaluate("""()=>{const v=document.getElementById('cinemaVideo');
              for(const n of ['waiting','stalled','canplay','playing','waiting'])v.dispatchEvent(new Event(n));
            }""")
            page.wait_for_timeout(400)
            assert page.locator('#playerEmptyState').is_visible() and page.locator('#playerLoader').is_hidden()
        def snap(label):page.screenshot(path=str(folder/(label+'.png')))
        def frame(label):
            page.wait_for_selector('#playerOverlay:not(.hidden)',timeout=12000)
            page.wait_for_function("""()=>{const v=document.getElementById('cinemaVideo');
              return v&&v.readyState>=2&&(!v.error)&&((v.getVideoPlaybackQuality?.().totalVideoFrames||0)>0||v.currentTime>0.02);
            }""",timeout=45000)
            page.wait_for_selector('#playerLoader',state='hidden',timeout=12000)
            assert page.locator('#playerEmptyState').is_hidden()
            data=page.evaluate("""()=>{const v=document.getElementById('cinemaVideo');return {readyState:v.readyState,currentTime:v.currentTime,totalVideoFrames:v.getVideoPlaybackQuality?.().totalVideoFrames??null,loaderHidden:document.getElementById('playerLoader').classList.contains('hidden')};}""")
            metrics[label]=data;snap(label)
        def close():
            if page.locator('#playerOverlay:not(.hidden)').count():
                page.keyboard.press('Escape')
                try:page.wait_for_selector('#playerOverlay',state='hidden',timeout=3000)
                except Exception:page.locator('#closePlayerBtn').click(force=True);page.wait_for_selector('#playerOverlay',state='hidden',timeout=8000)
        def return_from_detail():
            close()
            if page.locator('#detailBackBtn').is_visible():page.locator('#detailBackBtn').click()
        def open_detail(view,index=0):
            return_from_detail();browse(page,view,mobile)
            cards=page.locator('#catalogShell .poster-grid .poster-card')
            assert cards.count()>index,'invented catalog missing card'
            cards.nth(index).click()
            page.wait_for_selector('#detailPageShell',timeout=30000)
            return page.locator('#detailPageShell').get_attribute('data-item-id')
        def play():
            btn=page.locator('#detailPlayPrimary')
            assert btn.is_enabled(),'no native source in this invented detail'
            btn.click();page.wait_for_selector('#playerOverlay:not(.hidden)',timeout=15000)
        def persist():
            metrics['_observations']={'externalBlocked':len(external),'pageErrors':errors,'registerEvents':events.count(('register','reject')),'mediaFailureEvents':events.count(('media','fail'))}
            (folder/'metrics.json').write_text(json.dumps(metrics,ensure_ascii=False,indent=2),encoding='utf8')
        try:
            page.goto(base+('?platform='+platform if platform else ''),wait_until='domcontentloaded',timeout=45000)
            page.wait_for_selector('#mobileTabBar' if mobile else '#navPill')
            # Registration refused, persistence, explicit retry, decoded first frame.
            rule['register']='reject';before=events.count(('register','reject'));open_detail('movie');play()
            ordinary=terminal('ordinary_register_refused')
            assert events.count(('register','reject'))>before and ordinary['title']=='片源未获准播放',ordinary
            stale_notifications();metrics['ordinary_stale_events_rejected']=True
            rule['register']='pass';page.locator('#playerEmptyRetryBtn').click();frame('ordinary_retry_first_frame')
            close();persist()
            # Strict AI source must not fall back to generic search/direct raw media.
            rule['register']='reject';before=events.count(('register','reject'));aiid=open_detail('ai_short_drama')
            assert aiid.startswith('ai-short:'),aiid
            play();aierr=terminal('ai_register_refused',True);assert events.count(('register','reject'))>before and aierr['title']=='片源未获准播放',aierr;stale_notifications();metrics['ai_stale_events_rejected']=True
            rule['register']='pass';page.locator('#playerEmptyRetryBtn').click();frame('ai_retry_first_frame');close()
            # Actual media requests denied after legitimate registration.
            rule['media']='fail';before=events.count(('media','fail'));open_detail('movie',1);play();network=terminal('ordinary_network_unavailable');assert events.count(('media','fail'))>before
            stale_notifications();rule['media']='pass'
            if network['switchShown']:
                page.locator('#playerEmptySwitchBtn').click();page.wait_for_timeout(180)
                selector='#mobilePopover [data-m-line]:not(.active)' if mobile else '#qualityMenuList [data-pick-stream]:not(.active)'
                if page.locator(selector).count() and page.locator(selector).first.is_visible():
                    page.locator(selector).first.click()
                frame('ordinary_switch_first_frame')
            else:
                page.locator('#playerEmptyRetryBtn').click();frame('ordinary_network_retry_first_frame')
            close()
            # Cancel while registration response is held, then deliver late response.
            rule['register']='hold';open_detail('movie',2);play()
            page.wait_for_selector('#playerLoader:not(.hidden)')
            page.wait_for_timeout(180);assert held,'expected delayed registration'
            page.locator('#playerLoaderCancelBtn').click();page.wait_for_selector('#playerOverlay',state='hidden',timeout=12000)
            rule['register']='pass';release();page.wait_for_timeout(500)
            assert page.locator('#playerOverlay').is_hidden() and page.locator('#playerLoader').is_hidden()
            metrics['registration_cancel_no_reopen']=True
            if slow:
                rule['register']='hold';open_detail('movie',3);t=time.monotonic();play()
                terminal('bounded_real_timeout')
                metrics['bounded_real_timeout']['elapsedSeconds']=round(time.monotonic()-t,2)
                assert metrics['bounded_real_timeout']['elapsedSeconds']<=65
                rule['register']='pass';release();stale_notifications()
                page.locator('#playerEmptyRetryBtn').click();frame('timeout_retry_first_frame');close()
            assert not external,external
            assert not errors,errors
            print(mode,'PASS: ordinary/AI persistent failure, stale rejection, actual retry, cancellation',flush=True)
        except Exception as exc:
            metrics['failure']=str(exc)[:600]
            snap('failure');print(mode,'FAIL',metrics['failure'],flush=True)
        finally:
            rule.update(register='pass',media='pass');release();persist();ctx.close()
    return metrics
def run():
    parser=argparse.ArgumentParser();parser.add_argument('--binary',type=Path,required=True);parser.add_argument('--out',type=Path,required=True)
    parser.add_argument('--mode',choices=MODES,action='append');parser.add_argument('--slow',action='store_true');a=parser.parse_args()
    out=a.out.resolve();out.mkdir(parents=True,exist_ok=True)
    for key in ('TEMP','TMP','TMPDIR'):os.environ[key]=str(out)
    tempfile.tempdir=str(out);sys.path.insert(0,str(ROOT/'scripts'/'biro_benchmark'))
    import ai_fixture as af
    from playwright.sync_api import sync_playwright
    prepare_layout_fixture(af)
    # Two authorized, local synthetic source records of the same ordinary work.
    b=af.B_ROWS[0];af.B_ROWS[0]=(b[0],b[1],af.A_ROWS[0][2])
    results={}
    with af.serve_ai(out) as (fixture,origin),af.real_ai_server(a.binary.resolve(),out/'profile',origin) as base,sync_playwright() as pp:
        for mode in a.mode or MODES:
            results[mode]=run_view(pp,base,out,mode,a.slow and mode=='desktop')
            (out/'metrics.json').write_text(json.dumps(results,ensure_ascii=False,indent=2),encoding='utf8')
    if any('failure' in d for d in results.values()):sys.exit(1)
if __name__=='__main__':run()
