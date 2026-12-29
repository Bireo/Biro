"""Local-only component smoke with controlled synthetic index responses; no media."""
from pathlib import Path
import os
import tempfile
from playwright.sync_api import sync_playwright

ROOT=Path(__file__).resolve().parents[1]
WEB=ROOT/'apps'/'cinema_web'
MODULE=WEB.joinpath('search-suggest-ui.js').read_text(encoding='utf8').replace('export function ','function ').replace('export const ','const ')
STYLE='\n'.join(WEB.joinpath(n).read_text(encoding='utf8') for n in ('styles.css','search-suggest-ui.css'))
def run():
    scratch=os.getenv('BIRO_TEST_TMPDIR')
    if scratch:
        path=Path(scratch).resolve(strict=True)
        assert path.is_dir()
        for key in ('TEMP','TMP','TMPDIR'):os.environ[key]=str(path)
        tempfile.tempdir=str(path)
    with sync_playwright() as pp, tempfile.TemporaryDirectory(prefix='biro-suggest-profile-') as work:
        work=Path(work)
        opts={'headless':True,'offline':True,'service_workers':'block','viewport':{'width':390,'height':830},
            'args':['--disable-background-networking','--disable-component-update','--no-first-run',
                '--disable-breakpad','--disable-crash-reporter','--disable-gpu','--disable-gpu-shader-disk-cache',
                '--disk-cache-dir='+str(work/'cache'),'--crash-dumps-dir='+str(work/'crash')]}
        if exe:=os.getenv('BIRO_TEST_BROWSER'):opts['executable_path']=exe
        ctx=pp.chromium.launch_persistent_context(str(work/'userdata'),**opts)
        try:
            ctx.route('**/*',lambda r:r.abort())
            p=ctx.pages[0]
            p.set_content('<html lang="zh"><head><meta charset="utf-8"></head><body><input id="searchInput"><div id="searchSuggest" hidden></div></body></html>')
            p.add_style_tag(content=STYLE)
            p.add_script_tag(content=MODULE)
            p.evaluate("""()=>{
              window.requests=[];window.selected=[];window.passedEnter=0;
              const input=document.getElementById('searchInput');
              input.addEventListener('keydown',e=>{if(e.key==='Enter')window.passedEnter++});
              window.ui=createSearchSuggest({input,container:document.getElementById('searchSuggest'),
                debounceMs:180,fetchSuggestions:(q,signal)=>new Promise((resolve,reject)=>window.requests.push({q,signal,resolve,reject})),
                onSelect:item=>window.selected.push(item)});
              window.reply=(index,titles,scope='catalog')=>{
                const r=window.requests[index];
                r.resolve({ok:true,query:r.q.q,scope:r.q.scope,coverage:r.q.scope==='ai_short_drama'?'ai_provider_catalog':'cached_catalog',
                  items:titles.map(([id,title])=>({id,kind:'series',title,scope,match_reason:'title_prefix'}))});
              };
            }""")
            inp=p.locator('#searchInput')
            inp.focus()
            # IME edits may emit input repeatedly. No suggestion request before compositionend.
            p.evaluate("""()=>{
              const e=document.getElementById('searchInput');e.dispatchEvent(new CompositionEvent('compositionstart'));
              e.value='凡';e.dispatchEvent(new InputEvent('input',{bubbles:true,isComposing:true}));
            }""")
            p.wait_for_timeout(260);assert p.evaluate('requests.length')==0
            p.evaluate("""()=>{
              const e=document.getElementById('searchInput');e.dispatchEvent(new CompositionEvent('compositionend'));
            }""")
            p.wait_for_function('requests.length===1')
            inp.fill('凡构')
            p.wait_for_function('requests.length===2')
            assert p.evaluate('requests[0].signal.aborted') is True
            p.evaluate("reply(1,[['fixture-exact','凡构虚构标题']])")
            p.wait_for_selector('#searchSuggestOption0')
            p.evaluate("reply(0,[['fixture-stale','凡旧结果']])")
            p.wait_for_timeout(30)
            assert p.locator('#searchSuggestOption0').inner_text().startswith('凡构虚构标题')
            assert inp.get_attribute('role')=='combobox'
            assert inp.get_attribute('aria-controls')=='searchSuggestList'
            assert inp.get_attribute('aria-expanded')=='true'
            inp.press('ArrowDown');assert inp.get_attribute('aria-activedescendant')=='searchSuggestOption0'
            inp.press('Enter')
            p.wait_for_function("selected.length===1")
            assert p.evaluate('selected[0].id')=='fixture-exact'
            assert p.evaluate('passedEnter')==0
            assert p.locator('#searchSuggest').is_hidden()
            inp.fill('无匹配')
            p.wait_for_function('requests.length===3')
            p.evaluate('reply(2,[])')
            p.wait_for_function("ui.getState().state==='empty'")
            assert '暂无匹配' in p.locator('#searchSuggestStatus').inner_text()
            inp.press('Escape');assert p.locator('#searchSuggest').is_hidden()
            inp.press('Enter');assert p.evaluate('passedEnter')==1
            inp.fill('错误')
            p.wait_for_function('requests.length===4')
            p.evaluate("requests[3].reject(new Error('synthetic request error'))")
            p.wait_for_function("ui.getState().state==='error'")
            assert '不影响完整搜索' in p.locator('#searchSuggestStatus').inner_text()
            p.evaluate("ui.setScope('ai_short_drama')")
            inp.fill('专区')
            p.wait_for_function('requests.length===5')
            assert p.evaluate('requests[4].q.scope')=='ai_short_drama'
            p.evaluate("reply(4,[['fixture-ai','专区虚构短剧']],'ai_short_drama')")
            p.wait_for_selector('#searchSuggestOption0')
            p.locator('#searchSuggestOption0').click()
            p.wait_for_function('selected.length===2')
            assert p.evaluate('selected[1].scope')=='ai_short_drama'
            assert p.evaluate('selected[1].id')=='fixture-ai'
            assert p.locator('#searchSuggest').is_hidden()
            print('PASS: isolated Edge typeahead, IME/debounce, stale cancellation, exact keyboard/click selection, error/empty/escape')
        finally:ctx.close()
if __name__=='__main__':run()
