#!/usr/bin/env python3
"""Actual Biro navigation and settings surface smoke, synthetic providers/isolated DB only."""
import argparse,json,pathlib,sys,tempfile
from urllib.parse import urlsplit
sys.dont_write_bytecode=True
from run import configure_bench_storage,digest
from ai_fixture import serve_ai,real_ai_server
from ai_search_real import api
from api_contract import require

def main():
    configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('server',type=pathlib.Path);p.add_argument('--out',type=pathlib.Path)
    a=p.parse_args();exe=a.server.resolve(strict=True)
    r={'server_sha256':digest(exe.read_bytes()),'contexts':[],'scope':'DOM navigation, responsive layouts and read-only settings surfaces. Not exhaustive validation of every control or all accounts/media.'}
    from playwright.sync_api import sync_playwright
    with tempfile.TemporaryDirectory(prefix='biro-all-pages-') as d:
        root=pathlib.Path(d)
        with serve_ai(root) as (fake,origin), real_ai_server(exe,root/'profile',origin) as base, sync_playwright() as pw:
            browser=pw.chromium.launch(channel='msedge',headless=True,args=['--disable-background-networking','--disable-component-update'])
            try:
                r['browser']=browser.version
                for width,height,theme in [(1747,995,'dark'),(1280,768,'light'),(390,830,'dark'),(820,1180,'light')]:
                    api(base,'/api/settings',body={'theme':theme,'filterLowQuality':True})
                    kw={}
                    if width==390:kw={'user_agent':'Mozilla/5.0 (Linux; Android 14; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0 Mobile Safari/537.36','is_mobile':True,'has_touch':True}
                    elif width==820:kw={'user_agent':'Mozilla/5.0 (iPad; CPU OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile Safari/604.1','is_mobile':True,'has_touch':True}
                    c=browser.new_context(viewport={'width':width,'height':height},service_workers='block',color_scheme=theme,**kw)
                    result={'viewport':[width,height],'theme':theme,'cases':[],'page_errors':[],'blocked_browser_requests':0}
                    def gate(q):
                        path=urlsplit(q.request.url).path
                        allowed=q.request.url.startswith(base+'/') and q.request.method=='GET' and q.request.resource_type!='media' and not path.startswith(('/api/media','/api/play','/api/hls','/api/remux','/api/transcode','/api/cast/dlna','/api/updater','/api/packs/download'))
                        if allowed:q.continue_()
                        else:result['blocked_browser_requests']+=1;q.abort()
                    c.route('**/*',gate);page=c.new_page();page.set_default_timeout(7000)
                    page.on('pageerror',lambda e:result['page_errors'].append(str(e)[:350]))
                    def case(name,fn):
                        row={'name':name}
                        try:row.update(fn() or {});row['ok']=True
                        except Exception as e:row['ok']=False;row['reason']=str(e)[:350]
                        result['cases'].append(row)
                    def structure(selector):
                        page.locator(selector).first.wait_for(state='visible',timeout=8500)
                        page.wait_for_timeout(140)
                        overflow=page.evaluate('document.documentElement.scrollWidth-innerWidth')
                        require(overflow<=3,'horizontal overflow')
                        return {'body_classes':page.locator('body').get_attribute('class'),'main_visible':page.locator('#appMain').is_visible(),'horizontal_overflow':overflow}
                    try:
                        page.goto(base+'/',timeout=15000)
                        case('discover',lambda:structure('#appMain .page-shell, #appMain .home-page, #appMain .hero-section, #appMain .poster-card, #appMain .empty-state-box'))
                        page.wait_for_function('theme=>document.documentElement.classList.contains("theme-light")===(theme==="light")',arg=theme,timeout=9000)
                        def nav(view,selector):
                            if width==390:
                                if view in ('movie','series','anime','variety'):
                                    page.locator('[data-mtab="all"]:visible').click();page.locator('[data-mobile-cat-view="'+view+'"]:visible').click()
                                else:page.locator('[data-mtab="'+view+'"]:visible').click()
                            else:
                                page.locator('[data-view="'+view+'"]:visible').first.click()
                            return structure(selector)
                        for v in ['all','movie','series','anime','variety','ai_short_drama']:
                            case(v,lambda v=v:nav(v,'#catalogShell[data-catalog-view="'+v+'"]'))
                        case('calendar',lambda:nav('calendar','#appMain .page-shell, #appMain .calendar-page, #appMain .calendar-shell'))
                        case('library',lambda:nav('library','#appMain .page-shell, #appMain .library-page, #appMain .library-shell'))
                        def profile():
                            if width==390:page.locator('[data-mtab=profile]:visible').click()
                            else:page.locator('#openProfileBtn:visible').click()
                            return structure('#profilePageShell')
                        case('profile',profile)
                        for sheet in ('vod','pansou','servers','stremio','packs'):
                            if sheet=='packs' and width<1000 and not page.locator('[data-open-sheet="packs"]:visible').count():
                                result['cases'].append({'name':'profile:packs','skipped':'Desktop enhancement packs are not exposed on this mobile native-style shell'});continue
                            def hub_sheet(sheet=sheet):
                                page.locator('[data-open-sheet="'+sheet+'"]:visible').click()
                                z=structure('#hubSubpageShell')
                                page.locator('#hubSheetBody').wait_for(state='visible',timeout=8000)
                                z['body_text_length']=len(page.locator('#hubSheetBody').inner_text())
                                if sheet=='vod':
                                    z['unified_ai_modes']=page.locator('[data-hub-ai-mode]').count()
                                    require(z['unified_ai_modes']>=2,'ordinary provider management does not expose AI source mode')
                                page.locator('#hubSheetCloseBtn').click()
                                page.locator('#profilePageShell').wait_for(timeout=8000)
                                return z
                            case('profile:'+sheet,hub_sheet)
                        def open_settings():
                            page.locator('#profOpenSettingsBtn').click()
                            return structure('#settingsShell, .settings-page-shell')
                        case('settings',open_settings)
                        keys=page.locator('[data-set-tab]').evaluate_all('(els)=>Array.from(new Set(els.map(e=>e.dataset.setTab)))')
                        for key in keys:
                            def sett(key=key):
                                page.locator('[data-set-tab="'+key+'"]:visible').first.click()
                                return structure('#settingsTabPanel')
                            case('settings:'+key,sett)
                        # Actual current global search UI open/keyboard dismissal. Do not submit to upstream.
                        def search():
                            # Some settings views hide the top nav; return profile then home.
                            for k in range(2):
                                if page.locator('#openSearchBtn:visible').count():break
                                page.keyboard.press('Escape')
                            page.locator('#openSearchBtn:visible').click()
                            fld=page.locator('#searchInput');fld.wait_for(state='visible')
                            fld.fill('q-no-result-fixture-009');page.wait_for_timeout(380)
                            fld.press('Escape')
                            return {'keyboard_dismissed':True}
                        case('search-empty-keyboard',search)
                    except Exception as e:result['setup_failure']=str(e)[:450]
                    finally:c.close()
                    result['ok']=not result.get('setup_failure') and not result['page_errors'] and all(x.get('ok') or x.get('skipped') for x in result['cases'])
                    r['contexts'].append(result)
            finally:browser.close()
    r['ok']=all(x['ok'] for x in r['contexts'])
    if a.out:
        with a.out.open('x',encoding='utf8') as fp:json.dump(r,fp,indent=2,ensure_ascii=False)
    print(json.dumps({'ok':r['ok'],'contexts':[{'viewport':x['viewport'],'theme':x['theme'],'passed':sum(bool(j.get('ok')) for j in x['cases']),
                    'total':len(x['cases']),'failures':[j for j in x['cases'] if not j.get('ok') and not j.get('skipped')],'page_errors':x['page_errors'],'setup_failure':x.get('setup_failure')} for x in r['contexts']]},ensure_ascii=True))
    return 0 if r['ok'] else 1
if __name__=='__main__':raise SystemExit(main())
