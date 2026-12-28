"""Actual local Biro browser audit using only isolated invented metadata/images/media.
Desktop, Android, iPhone and iPad are browser simulations, not native-device certification.
"""
from __future__ import annotations
import argparse,json,os,sys,tempfile,time
from pathlib import Path
from urllib.parse import urlsplit
sys.dont_write_bytecode=True
from test_ai_catalog_layout import prepare_layout_fixture,context_options,navigate as browse,loopback
ROOT=Path(__file__).resolve().parents[1]
MODES={'windows':(1280,768,''),'android':(390,830,'android'),'iphone':(390,844,'ios26'),'ipad':(834,1194,'ipad26')}
IPHONE_UA='Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Mobile/15E148 Safari/604.1'
IPAD_UA='Mozilla/5.0 (iPad; CPU OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Mobile/15E148 Safari/604.1'
SCAN="""selector=>{
 const root=document.querySelector(selector);if(!root)return {missing:true};
 const visible=e=>{const s=getComputedStyle(e),r=e.getBoundingClientRect();return !e.hidden&&s.display!=='none'&&s.visibility!=='hidden'&&r.width>0&&r.height>0;};
 const label=e=>e.getAttribute('aria-label')||e.getAttribute('title')||e.textContent.trim();
 const buttons=Array.from(root.querySelectorAll('button,[role=button],a[href]')).filter(visible);
 const unlabeled=buttons.filter(e=>!label(e)).map(e=>e.id||e.className?.toString().slice(0,60)||e.tagName).slice(0,20);
 const fs=Array.from(root.querySelectorAll('button,label,h1,h2,h3,p,.poster-title,.poster-sub')).filter(e=>visible(e)&&e.textContent.trim()).map(e=>parseFloat(getComputedStyle(e).fontSize)).filter(Number.isFinite);
 const r=root.getBoundingClientRect();
 return {viewport:[innerWidth,innerHeight],theme:document.body.classList.contains('theme-light')?'light':'dark',
  mode:document.body.classList.contains('biro-mobile')?'phone':document.body.classList.contains('biro-ipad')?'ipad':'desktop',
  overflow:document.documentElement.scrollWidth>innerWidth+1,rootWidth:Math.round(r.width*100)/100,visibleButtons:buttons.length,
  unlabeled,smallTextCount:fs.filter(n=>n<10).length,minTextPx:fs.length?Math.min(...fs):null,
  heading:root.querySelector('h1,h2')?.textContent?.trim()?.slice(0,70)||'',fontFamily:getComputedStyle(root).fontFamily};
}"""
def run_mode(pp,base,out,mode):
    w,h,forced=MODES[mode];folder=out/mode;folder.mkdir()
    findings={};errors=[];denied=[]
    with tempfile.TemporaryDirectory(prefix='biro-full-profile-') as work:
        opts=context_options(Path(work),w,h)
        if mode=='iphone':opts.update(user_agent=IPHONE_UA,is_mobile=True,has_touch=True,device_scale_factor=1)
        if mode=='ipad':opts.update(user_agent=IPAD_UA,is_mobile=True,has_touch=True,device_scale_factor=1)
        context=pp.chromium.launch_persistent_context(str(Path(work)/'userdata'),**opts)
        page=context.pages[0]
        page.on('pageerror',lambda e:errors.append(str(e)[:160]))
        def gate(route):
            req=route.request
            if not loopback(req.url):denied.append(req.resource_type);route.abort()
            elif req.method not in ('GET','HEAD','POST','PUT','DELETE','OPTIONS'):route.abort()
            else:route.continue_()
        context.route('**/*',gate)
        mobile=mode in ('android','iphone')
        def step(name,fn):
            try:
                value=fn();findings[name]={'status':'passed','evidence':value}
            except Exception as exc:
                findings[name]={'status':'failed','reason':str(exc)[:320]}
                try:page.screenshot(path=str(folder/(name+'-failure.png')))
                except Exception:pass
            (folder/'audit.json').write_text(json.dumps(findings,ensure_ascii=False,indent=2),encoding='utf8')
            print(mode,name,findings[name]['status'],flush=True)
        def snap(name,selector):
            page.wait_for_selector(selector,timeout=12000)
            page.wait_for_timeout(200)
            info=page.evaluate(SCAN,selector);page.screenshot(path=str(folder/(name+'.png')))
            if info.get('missing') or info.get('overflow'):raise AssertionError(f'layout overflow or missing: {info}')
            return info
        def go(view):
            if page.locator('#detailBackBtn').is_visible():
                page.locator('#detailBackBtn').click();page.wait_for_selector('#detailPageShell',state='hidden')
            if view=='profile' and page.locator('#hubSheetCloseBtn').is_visible():
                page.locator('#hubSheetCloseBtn').click()
            if view in ('movie','series','anime','variety','ai_short_drama'):
                browse(page,view,mobile);return
            if mobile:
                page.locator(f'#mobileTabBar [data-mtab="{view}"]').click()
            elif view=='profile':page.locator('#openProfileBtn').click()
            else:page.locator(f'#navPill [data-view="{view}"]').click()
            page.wait_for_timeout(300)
        def home():go('home');return snap('home','#appMain')
        def keyboard_focus():
            go('home')
            page.evaluate("document.activeElement?.blur?.()")
            page.keyboard.press('Tab')
            info=page.evaluate("()=>{\n              const e=document.activeElement,r=e?.getBoundingClientRect();return {id:e?.id||'',tag:e?.tagName||'',label:e?.getAttribute('aria-label')||e?.getAttribute('title')||e?.textContent?.trim()?.slice(0,70)||'',\n                visible:!!r&&r.width>0&&r.height>0,insideViewport:!!r&&r.bottom>0&&r.right>0&&r.top<innerHeight&&r.left<innerWidth};}\n            ")
            assert info['visible'] and info['insideViewport'] and info['tag']!='BODY',info
            page.screenshot(path=str(folder/'keyboard_focus.png'));return info
        def catalog(view):
            go(view)
            selector='#catalogShell'
            if view=='all':
                page.wait_for_selector('#catalogShell[data-catalog-view="all"]')
                page.wait_for_function("!document.querySelector('#catalogShell .skel-poster-card')",timeout=30000)
            d=snap(view,selector)
            d['cardCount']=page.locator('#catalogShell .poster-grid .poster-card').count()
            d['emptyState']=page.locator('#catalogShell .empty-state-box').count()>0
            assert d['cardCount'] or d['emptyState'],'catalog neither populated nor explicit empty'
            return d
        def filter_panel():
            go('ai_short_drama')
            b=page.locator('#btnToggleCatalogDrawer');b.click()
            page.wait_for_selector('#catalogFilterDrawer.open')
            d=snap('ai_filter','#catalogFilterDrawer')
            b.click();page.wait_for_function("!document.querySelector('#catalogFilterDrawer')?.classList.contains('open')")
            return d
        def calendar():
            go('calendar');page.wait_for_selector('#calendarShell')
            buttons=page.locator('#calendarDaysBar button')
            if buttons.count()>1:
                buttons.nth(1).click()
                assert 'active' in (buttons.nth(1).get_attribute('class') or '')
            return snap('calendar','#calendarShell')
        def library():
            go('library');return snap('library','#appMain')
        def search():
            go('ai_short_drama')
            page.locator('#openSearchBtn').click()
            inp=page.locator('#searchInput');inp.wait_for()
            inp.fill('凡')
            page.wait_for_function("document.querySelector('#searchSuggestStatus')?.textContent?.length>0",timeout=7000)
            page.wait_for_timeout(450)
            d=snap('search','#searchIsland')
            d['combobox']=inp.get_attribute('role')=='combobox'
            d['listbox']=page.locator('#searchSuggestList[role=listbox]').count()==1
            d['suggestions']=page.locator('#searchSuggest [role=option]').count()
            assert d['combobox'] and d['listbox']
            if d['suggestions']:
                inp.press('ArrowDown');assert inp.get_attribute('aria-activedescendant')
            if not page.locator('#searchSuggest').is_hidden():
                inp.press('Escape');assert page.locator('#searchSuggest').is_hidden()
                assert page.locator('#searchIsland').is_visible()
            page.locator('#closeSearchBtn').click()
            page.wait_for_selector('#searchIsland',state='hidden')
            return d
        def detail():
            go('movie')
            cards=page.locator('#catalogShell .poster-grid .poster-card')
            assert cards.count(),'synthetic movie detail fixture empty'
            cards.first.click();page.wait_for_selector('#detailPageShell',timeout=30000)
            d=snap('detail','#detailPageShell')
            d['itemId']=page.locator('#detailPageShell').get_attribute('data-item-id')
            assert d['itemId']
            fav=page.locator('#detailFavBtn')
            before=fav.inner_text();fav.click();page.wait_for_function("document.querySelector('#detailFavBtn')?.textContent?.includes('已收藏')")
            d['favoriteToggle']=before!=fav.inner_text()
            fav.click();page.wait_for_function("!document.querySelector('#detailFavBtn')?.textContent?.includes('已收藏')")
            return d
        def show_player_controls():
            page.mouse.move(w/2,h/2)
            if mobile:
                page.locator('#playerStage').click(position={'x':min(120,w//3),'y':min(110,h//3)},timeout=1500,force=True)
        def player():
            if not page.locator('#detailPageShell').count():detail()
            play=page.locator('#detailPlayPrimary');assert play.is_enabled(),'native media line unavailable'
            play.click();page.wait_for_selector('#playerOverlay:not(.hidden)',timeout=22000)
            d=snap('player','#playerOverlay')
            try:page.wait_for_function("document.getElementById('cinemaVideo')?.readyState>=2",timeout=12000)
            except Exception:pass
            d['mediaReady']=page.evaluate("document.getElementById('cinemaVideo')?.readyState||0")
            d['videoError']=page.evaluate("document.getElementById('cinemaVideo')?.error?.code||null")
            start=page.evaluate("document.getElementById('cinemaVideo')?.currentTime||0")
            page.wait_for_timeout(350)
            d['timeAdvanced']=page.evaluate("document.getElementById('cinemaVideo')?.currentTime||0")-start
            d['browserVideoFrames']=page.evaluate("document.getElementById('cinemaVideo')?.getVideoPlaybackQuality?.()?.totalVideoFrames ?? null")
            d['playbackReady']=d['mediaReady']>=2 and not d['videoError']
            d['actualLocalFrames']=bool(d['browserVideoFrames'] and d['browserVideoFrames']>0)
            assert d['playbackReady'] and (d['actualLocalFrames'] or d['timeAdvanced']>0.05),d
            return d
        def popover(name,desktop_id,mobile_id=None):
            assert page.locator('#playerOverlay:not(.hidden)').count(),'player not open'
            touch=page.evaluate("document.body.classList.contains('biro-mobile')||document.body.classList.contains('biro-ipad')")
            btn=page.locator('#'+(mobile_id if touch and mobile_id else desktop_id))
            if not btn.is_visible():
                page.mouse.move(w/2,h/2)
                if touch:page.locator('#playerStage').click(position={'x':min(120,w//3),'y':min(110,h//3)},timeout=2000,force=True)
            if touch and name=='Tracks' and not btn.is_visible():
                # Phone shells intentionally place tracks inside More, not the quick row.
                more=page.locator('#mPlayerMoreBtn')
                if not more.is_visible():page.locator('#playerStage').click(position={'x':min(120,w//3),'y':min(110,h//3)},timeout=2000,force=True)
                more.click(timeout=5000)
                page.locator('#mobilePopover [data-m-open-tracks]').click(timeout=5000)
            else:btn.click(timeout=5000)
            d=snap('player_'+name,'#mobilePopover.is-open' if touch else '#popover'+name)
            if name=='Ai':
                summary=page.locator('#mobileRuntimeEvidence summary' if touch else '#runtimeEvidencePanel summary')
                assert summary.is_visible()
                assert not summary.evaluate("(e)=>e.parentElement.open"),'diagnostics default must be collapsed'
                summary.click()
                d['diagnosticFields']=page.locator('#mobileRuntimeEvidence dd' if touch else '#runtimeEvidencePanel dd').count()
                assert d['diagnosticFields']>=5
                if touch:page.screenshot(path=str(folder/'player_ai_diagnostic.png'))
            if name=='Tracks':
                if touch:d['audioControls']=page.locator('#mobilePopover [data-m-audio-track]').count()
                else:d['translationOptInDefault']=not page.locator('#whisperOnlineConsent').is_checked()
            if name=='Speed' and touch:
                page.locator('#mobilePopover [data-m-rate="1.25"]').click()
                page.wait_for_selector('#mobilePopover.is-open',state='hidden')
                d['selectedRate']=page.evaluate("document.getElementById('cinemaVideo')?.playbackRate")
                assert d['selectedRate']==1.25
                return d
            if touch:
                page.locator('#mobilePopoverLayer').click(position={'x':4,'y':4},force=True)
                page.wait_for_selector('#mobilePopover.is-open',state='hidden')
            else:page.keyboard.press('Escape')
            return d
        def close_player():
            if page.locator('#playerOverlay:not(.hidden)').count():
                try:page.keyboard.press('Escape');page.wait_for_selector('#playerOverlay',state='hidden',timeout=4000)
                except Exception:
                    page.locator('#closePlayerBtn').click(timeout=3000,force=True)
            return {'closed':page.locator('#playerOverlay').is_hidden()}
        def profile():
            go('profile');return snap('profile','#profilePageShell')
        def sources():
            go('profile');page.locator('#profilePageShell [data-open-sheet="vod"]').click()
            return snap('sources','#hubSubpageShell')
        def settings():
            go('profile');page.locator('#profOpenSettingsBtn').click()
            d=snap('settings_dark','#settingsShell')
            light=page.locator('#settingsShell [data-set-theme="light"]').first
            light.click();page.wait_for_function("document.body.classList.contains('theme-light')")
            d['light']=snap('settings_light','#settingsShell')
            if page.locator('#settingsBackProfileBtn').is_visible():page.locator('#settingsBackProfileBtn').click()
            go('ai_short_drama');d['ai_light']=snap('ai_light','#catalogShell');assert d['ai_light']['theme']=='light'
            go('profile');page.locator('#profOpenSettingsBtn').click()
            page.locator('#settingsShell [data-set-theme="dark"]').first.click()
            page.wait_for_function("!document.body.classList.contains('theme-light')")
            return d
        try:
            page.goto(base+('?platform='+forced if forced else ''),wait_until='domcontentloaded',timeout=45000)
            page.wait_for_selector('#appMain',state='attached')
            step('home',home);step('keyboard_focus',keyboard_focus)
            for view in ('all','movie','series','anime','variety','ai_short_drama'):step(view,lambda view=view:catalog(view))
            step('ai_filter',filter_panel);step('calendar',calendar);step('library',library);step('search',search)
            step('detail',detail);step('player',player)
            step('player_ai',lambda:popover('Ai','btnPopoverAi','mQuickQualityBtn'))
            step('player_tracks',lambda:popover('Tracks','btnPopoverTracks','mQuickTracksBtn'))
            step('player_speed',lambda:popover('Speed','btnPopoverSpeed','mQuickSpeedBtn'))
            step('player_close',close_player)
            step('profile',profile);step('sources',sources);step('settings_theme',settings)
        finally:
            context.close()
    findings['_observations']={'pageErrors':errors,'externalBlocked':len(denied),'simulated':mode!='windows'}
    (folder/'audit.json').write_text(json.dumps(findings,ensure_ascii=False,indent=2),encoding='utf8')
    return findings

def run():
    parser=argparse.ArgumentParser();parser.add_argument('--binary',type=Path,required=True);parser.add_argument('--out',type=Path,required=True)
    parser.add_argument('--mode',choices=list(MODES),action='append');a=parser.parse_args()
    out=a.out.resolve();out.mkdir(parents=True,exist_ok=True)
    for key in ('TEMP','TMP','TMPDIR'):os.environ[key]=str(out)
    tempfile.tempdir=str(out)
    sys.path.insert(0,str(ROOT/'scripts'/'biro_benchmark'))
    import ai_fixture as af
    from playwright.sync_api import sync_playwright
    prepare_layout_fixture(af)
    result={}
    with af.serve_ai(out) as (fixture,origin),af.real_ai_server(a.binary.resolve(),out/'profile',origin) as base,sync_playwright() as pp:
        for mode in a.mode or MODES:
            result[mode]=run_mode(pp,base,out,mode)
            (out/'audit.json').write_text(json.dumps(result,ensure_ascii=False,indent=2),encoding='utf8')
    for name,data in result.items():
        passed=sum(x.get('status')=='passed' for x in data.values());failed=sum(x.get('status')=='failed' for x in data.values())
        print(name,'passed',passed,'failed',failed,'page errors',len(data['_observations']['pageErrors']))
    if any(any(x.get('status')=='failed' for x in d.values()) or d['_observations']['pageErrors'] for d in result.values()):sys.exit(1)
if __name__=='__main__':run()
