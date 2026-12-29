"""Real Biro localhost catalogue and provider-management UI with synthetic MacCMS data.
Uses a fresh E: fixture and actual HTTP; only one explicit POST is intentionally rejected to test rollback.
"""
from __future__ import annotations
import argparse,json,os,sys,tempfile
from pathlib import Path
from urllib.parse import urlsplit
sys.dont_write_bytecode=True
from test_ai_catalog_layout import context_options,prepare_layout_fixture,navigate,loopback
ROOT=Path(__file__).resolve().parents[1]
A='vod:custom:synthetic-ai-a';B='vod:custom:synthetic-ai-b'
CASES={5000:'HD',5004:'全12集',5008:'正片',5012:'4K',5016:'枪版'}
def prepare(af):
    prepare_layout_fixture(af)
    original=af.LocalFixture._send
    def send(handler,status,mime,body):
        if 'application/json' in mime:
            try:
                raw=json.loads(body)
                for row in raw.get('list',[]):
                    if row.get('vod_id') in CASES:row['vod_remarks']=CASES[row['vod_id']]
                body=json.dumps(raw,ensure_ascii=False).encode()
            except (ValueError,TypeError,AttributeError):pass
        return original(handler,status,mime,body)
    af.LocalFixture._send=send
def run_view(pp,base,folder,view):
    mobile=view!='desktop';platform='ios' if view=='ios' else 'android'
    folder.mkdir();results={};errors=[];external=[];deny={'toggle':False}
    with tempfile.TemporaryDirectory(prefix='biro-source-ui-') as work:
        w,h=(390,830) if mobile else (1280,768)
        opts=context_options(Path(work),w,h)
        if platform=='ios':
            opts.update(user_agent='Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1',is_mobile=True,has_touch=True,device_scale_factor=1)
        context=pp.chromium.launch_persistent_context(str(Path(work)/'userdata'),**opts)
        page=context.pages[0];page.on('pageerror',lambda e:errors.append(str(e)[:160]))
        def guard(route):
            req=route.request
            if not loopback(req.url):external.append(req.resource_type);route.abort();return
            if deny['toggle'] and urlsplit(req.url).path=='/api/vod/sources/toggle' and req.method=='POST':
                route.fulfill(status=200,content_type='application/json',body='{"ok":false,"error":"合成保存失败"}');return
            route.continue_()
        context.route('**/*',guard)
        def sources():
            result=page.request.get(base+'/api/vod/sources').json()
            return {s['id']:s for s in result['sources']}
        def open_sources():
            if page.locator('#detailBackBtn').is_visible():page.locator('#detailBackBtn').click()
            if page.locator('#hubSheetCloseBtn').is_visible():page.locator('#hubSheetCloseBtn').click()
            if mobile:page.locator('#mobileTabBar [data-mtab="profile"]').tap()
            else:page.locator('#openProfileBtn').click()
            page.locator('#profilePageShell [data-open-sheet="vod"]').click()
            page.wait_for_selector('#hubSubpageShell [data-hub-toggle-vod]',state='attached')
        def checkbox(id):return page.locator('#hubSubpageShell [data-hub-toggle-vod="'+id+'"]')
        def row(id):return checkbox(id).locator('xpath=ancestor::div[contains(@class,"hub-mini-item")][1]')
        def click_toggle(id):
            loc=checkbox(id).locator('xpath=ancestor::label[1]')
            if mobile:loc.tap()
            else:loc.click()
        def open_catalog(view):
            if page.locator('#hubSheetCloseBtn').is_visible():page.locator('#hubSheetCloseBtn').click()
            if page.locator('#detailBackBtn').is_visible():page.locator('#detailBackBtn').click()
            navigate(page,view,mobile)
        def visible_titles():return page.locator('#catalogShell .poster-card .poster-title').all_text_contents()
        def pick_filter(value):
            page.evaluate("()=>{window.scrollTo(0,0);document.querySelector('#appMain')?.scrollTo(0,0)}")
            matrix=page.locator('#catalogMatrixShell [data-cat-source="'+value+'"]:visible')
            if matrix.count():
                matrix.first.click();page.wait_for_timeout(250);return
            drawer=page.locator('#catalogFilterDrawer')
            if drawer.count() and 'open' not in (drawer.get_attribute('class') or '').split():
                page.locator('#btnToggleCatalogDrawer').click();page.wait_for_timeout(300)
            loc=page.locator('#catalogFilterDrawer [data-cat-source="'+value+'"]:visible')
            if not loc.count() and value=='all':return
            assert loc.count(), 'ordinary filter hidden in this view'
            loc.first.scroll_into_view_if_needed()
            loc.first.click();page.wait_for_timeout(250)
        def snap(name):page.screenshot(path=str(folder/(name+'.png')))
        def health_label(state,lane):
            return {'metadata':{'ready':'目录正常','degraded':'目录不稳','cooldown':'目录暂缓','disabled':'目录停用','unknown':'目录未测'},
                    'playback':{'ready':'已观察首帧','degraded':'播放不稳','cooldown':'播放暂缓','disabled':'播放停用','unknown':'播放未测'}}[lane].get(state,'目录未测' if lane=='metadata' else '播放未测')
        try:
            page.goto(base+(('?platform='+platform) if mobile else ''),wait_until='domcontentloaded',timeout=45000)
            if mobile:
                open_catalog('movie')
            else:
                # Ordinary desktop resource facets historically live in the
                # expanded "全部" matrix; choose its movie kind for parity.
                open_catalog('all')
                page.locator('#catalogMatrixShell [data-cat-kind="movie"]').click()
                page.wait_for_function("!document.querySelector('#catalogShell .skel-poster-card')",timeout=45000)
            titles=visible_titles();assert '本地合成目录 00' in titles and '本地合成目录 04' in titles,titles
            assert '高清影片' not in page.locator('#catalogStatusLine').inner_text()
            pick_filter('completed');complete=visible_titles()
            assert '本地合成目录 04' in complete and '本地合成目录 00' not in complete and '本地合成目录 12' not in complete,complete
            pick_filter('hd_clean');hd=visible_titles()
            assert '本地合成目录 00' in hd and '本地合成目录 12' in hd and '本地合成目录 04' not in hd and '本地合成目录 08' not in hd,hd
            results['filterSeparation']={'completed':len(complete),'declaredHd':len(hd)}
            snap('declared-hd')
            pick_filter('all');open_sources()
            backend=sources();a=backend[A];assert 'runtime_health' in a,a.keys()
            runtime=a['runtime_health'];text=row(A).inner_text()
            assert health_label(runtime['metadata']['state'],'metadata') in text,(text,runtime)
            assert health_label(runtime['playback']['state'],'playback') in text,(text,runtime)
            assert runtime['playback']['state']=='unknown',runtime
            assert '无广' not in text and '秒播' not in text,text
            health=row(A).locator('[data-source-health]')
            results['healthBounds']=health.evaluate("(e)=>({clientWidth:e.clientWidth,scrollWidth:e.scrollWidth,height:e.clientHeight,scrollHeight:e.scrollHeight})")
            results['metadataNotPlayback']=runtime['metadata']['state'];snap('source-health-before-play')
            # Failed persistence must not leave the visible switch in the wrong state.
            deny['toggle']=True;assert checkbox(B).is_checked()
            click_toggle(B);page.wait_for_timeout(500)
            assert checkbox(B).is_checked() and sources()[B]['enabled'], 'failed toggle did not restore committed state'
            deny['toggle']=False;results['failedToggleRolledBack']=True
            click_toggle(B);page.wait_for_function("(id)=>!document.querySelector('[data-hub-toggle-vod=\"'+id+'\"]')?.checked",arg=B,timeout=9000)
            page.wait_for_timeout(400);assert not sources()[B]['enabled']
            assert '已停用' in row(B).inner_text() or '停用' in row(B).inner_text()
            results['sourceDisabled']=True;snap('source-disabled')
            open_catalog('movie')
            assert not any('本地合成目录B' in x for x in visible_titles()),visible_titles()
            open_catalog('ai_short_drama')
            assert not any('未知类型乙' in x for x in visible_titles()),visible_titles()
            results['disabledExcludedFromBoth']=True
            open_sources();click_toggle(B);page.wait_for_timeout(500);assert sources()[B]['enabled'] and checkbox(B).is_checked()
            results['sourceReenabled']=True
            open_catalog('movie');pick_filter('all')
            assert any('本地合成目录B' in x for x in visible_titles()),visible_titles()
            # Actual media first frame through the authorized synthetic source.
            card=page.locator('#catalogShell .poster-card').filter(has_text='本地合成目录 00').first
            card.click();page.wait_for_selector('#detailPlayPrimary',timeout=25000);page.locator('#detailPlayPrimary').click()
            page.wait_for_function("""()=>{const v=document.querySelector('#cinemaVideo');return v?.readyState>=2&&((v.getVideoPlaybackQuality?.().totalVideoFrames||0)>0||v.currentTime>0.01)}""",timeout=45000)
            page.wait_for_selector('#playerLoader',state='hidden',timeout=12000)
            page.wait_for_timeout(800)
            result=sources()[A].get('runtime_health',{});lane=result.get('playback',{})
            assert lane.get('state')=='ready',result
            results['firstFrameObserved']=True
            if page.locator('#closePlayerBtn').is_visible():page.locator('#closePlayerBtn').click()
            else:page.keyboard.press('Escape')
            page.wait_for_selector('#playerOverlay',state='hidden',timeout=10000)
            open_sources()
            assert '已观察首帧' in row(A).inner_text(),row(A).inner_text()
            snap('source-health-first-frame')
            assert not errors and not external,(errors,external)
            print(view,'PASS source UI health/first frame/toggle failure/disable/reenable/filter separation',flush=True)
        except Exception as exc:
            import traceback
            results['failure']=traceback.format_exc()[-1800:]
            try:snap('failure')
            except Exception:pass
            print(view,'FAIL',results['failure'],flush=True)
        finally:
            results['pageErrors']=errors;results['externalBlocked']=len(external)
            (folder/'metrics.json').write_text(json.dumps(results,ensure_ascii=False,indent=2),encoding='utf8')
            context.close()
    return results
def main():
    p=argparse.ArgumentParser();p.add_argument('--binary',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--view',choices=['desktop','mobile','ios'],action='append');a=p.parse_args()
    out=a.out.resolve();out.mkdir(parents=True,exist_ok=True)
    for k in ('TEMP','TMP','TMPDIR'):os.environ[k]=str(out)
    tempfile.tempdir=str(out);sys.path.insert(0,str(ROOT/'scripts'/'biro_benchmark'))
    import ai_fixture as af
    from playwright.sync_api import sync_playwright
    prepare(af);results={}
    # Fresh backend for each viewport: previous first-frame observations must
    # not be mistaken for the untouched fixture's initial playback evidence.
    with sync_playwright() as pp:
        for view in a.view or ('desktop','mobile','ios'):
            root=out/(view+'-fixture');root.mkdir()
            with af.serve_ai(root) as (f,origin),af.real_ai_server(a.binary.resolve(),root/'profile',origin) as base:
                results[view]=run_view(pp,base,out/view,view)
    (out/'metrics.json').write_text(json.dumps(results,ensure_ascii=False,indent=2),encoding='utf8')
    if any('failure' in x for x in results.values()):sys.exit(1)
if __name__=='__main__':main()
