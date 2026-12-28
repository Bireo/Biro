#!/usr/bin/env python3
"""Real search-suggest-ui.js using fully controlled, synthetic delayed replies.
No real search API/third-party provider/user data. Uses existing Edge in E: isolated profile.
This validates stale/IME/error/selection UI behavior, not actual backend ranking.
"""
import argparse, json, os, pathlib, tempfile
ROOT=pathlib.Path(__file__).resolve().parent

def main():
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('--project',type=pathlib.Path,required=True);p.add_argument('--browser',type=pathlib.Path,required=True);p.add_argument('--out',type=pathlib.Path);a=p.parse_args()
 w=(a.project/'apps/cinema_web').resolve(strict=True)
 source=(w/'search-suggest-ui.js').read_bytes();css=(w/'search-suggest-ui.css').read_bytes()
 assert a.browser.is_file(),'use an installed browser, not a download'
 scratch=(pathlib.Path(ROOT.resolve().anchor)/'Biro-Verification'/'ai-short-review'/'playwright-scratch') if os.name=='nt' else ROOT/'playwright-scratch';scratch.mkdir(exist_ok=True,parents=True)
 for key in ('TEMP','TMP','TMPDIR','PLAYWRIGHT_BROWSERS_PATH'):os.environ[key]=str(scratch)
 tempfile.tempdir=str(scratch)
 from playwright.sync_api import sync_playwright,expect
 origin='http://biro-synthetic.invalid';out={'notice':'actual production suggestion UI module, synthetic promise replies only, no ranking/backend claim','checks':[]}
 with tempfile.TemporaryDirectory(prefix='biro-suggest-',dir=scratch) as td, sync_playwright() as pw:
  d=pathlib.Path(td);ctx=pw.chromium.launch_persistent_context(str(d/'profile'),executable_path=str(a.browser),headless=True,viewport={'width':390,'height':760},service_workers='block',
    args=['--disable-background-networking','--disable-component-update','--no-first-run','--disable-breakpad','--disable-crash-reporter','--disable-gpu','--disable-gpu-shader-disk-cache','--disk-cache-dir='+str(d/'cache'),'--crash-dumps-dir='+str(d/'crash')])
  html='<!doctype html><html lang="zh-CN"><meta charset="utf-8"><link rel="stylesheet" href="/suggest.css"><form id="f"><label for="searchInput">搜索</label><input id="searchInput"><button>提交</button><div id="searchSuggest"></div></form></html>'
  def serve(route):
   paths={origin+'/':('text/html',html),origin+'/suggest.js':('text/javascript',source),origin+'/suggest.css':('text/css',css)}
   r=paths.get(route.request.url);route.fulfill(status=200,content_type=r[0],body=r[1]) if r else route.abort()
  ctx.route('**/*',serve);page=ctx.pages[0];errors=[];page.on('pageerror',lambda e:errors.append(str(e)))
  try:
   page.goto(origin+'/',timeout=10000)
   page.evaluate('''async()=>{
    const {createSearchSuggest}=await import('/suggest.js');
    window.pending=[];window.selected=[];window.submits=[];
    document.querySelector('form').addEventListener('submit',e=>{e.preventDefault();submits.push(document.querySelector('input').value)});
    window.ctrl=createSearchSuggest({input:document.querySelector('input'),container:document.getElementById('searchSuggest'),fetchSuggestions:(q,signal)=>new Promise((resolve,reject)=>pending.push({q,signal,resolve,reject})),onSelect:item=>selected.push(item),scope:'all',debounceMs:20});
    window.emit=value=>{let inp=document.querySelector('input');inp.value=value;inp.dispatchEvent(new InputEvent('input',{bubbles:true,inputType:'insertText'}));};
    window.finish=(idx,items,override={})=>{let p=pending[idx];p.resolve({ok:true,query:p.q.q,scope:p.q.scope,coverage:'cached_catalog',items,...override});};
   }''')
   inp=page.locator('#searchInput');list=page.locator('#searchSuggestList');status=page.locator('#searchSuggestStatus')
   def pass_(x):out['checks'].append(x)
   def emit(q):page.evaluate('q=>emit(q)',q)
   def pending(n):page.wait_for_function('n=>pending.length===n',arg=n,timeout=3000)
   def item(id,title,reason='title_prefix',scope='catalog',matched=None):return {'id':id,'kind':'ai_short_drama' if scope=='ai_short_drama' else 'series','title':title,'match_reason':reason,'scope':scope,'year':'2026','sub_category':'','matched_text':matched}
   def fixture(n,items,override=None):page.evaluate('x=>finish(x.n,x.items,x.override)',{'n':n,'items':items,'override':override or {}})
   def options(n):expect(list.locator('[role="option"]')).to_have_count(n,timeout=3000)
   expect(inp).to_have_attribute('role','combobox');expect(inp).to_have_attribute('aria-controls','searchSuggestList')
   a1=item('a','凡人修仙传');b=item('b','凡人修仙传 第二季');c=item('c','凡人之路');d1=item('d','不凡旅途','title_contains');e=item('e','凡心')
   emit('凡');pending(1);assert page.evaluate('() => pending[0].q.q')=='凡';fixture(0,[a1,b,c,d1,e]);options(5);pass_('concrete single-character results displayed (server order preserved)')
   emit('凡人');pending(2);fixture(1,[a1,b,c]);options(3);emit('凡人修仙传');pending(3);fixture(2,[item('a','凡人修仙传','exact_title'),b]);options(2)
   expect(list.locator('[role="option"]').first).to_contain_text('标题完全匹配');pass_('progressive input + exact title top result from controlled API response')
   inp.press('ArrowDown');expect(inp).to_have_attribute('aria-activedescendant','searchSuggestOption0');inp.press('Enter');page.wait_for_function('selected.length===1');assert page.evaluate('selected[0].id')=='a';assert page.evaluate('submits.length')==0;pass_('keyboard chooses exact stable ID; prevents duplicate full search')
   emit('别名');pending(4);fixture(3,[item('alias','另一部作品','exact_alias',matched='别名')]);options(1);expect(list.locator('[role="option"]').first).to_contain_text('匹配：别名');pass_('trusted alias explanation without changing underlying title')
   emit('慢');pending(5);emit('慢输入新');pending(6);fixture(5,[item('new','新匹配')]);options(1);expect(list).to_contain_text('新匹配');fixture(4,[item('old','迟到陈旧候选')]);page.wait_for_timeout(80);expect(list).not_to_contain_text('迟到陈旧候选');assert page.evaluate('pending[4].signal.aborted');pass_('late obsolete result cannot overwrite newer query even if producer ignores abort signal')
   emit('取消');pending(7);inp.press('Escape');fixture(6,[item('escape','不应重开')]);page.wait_for_timeout(80);expect(page.locator('#searchSuggest')).to_be_hidden();pass_('Escape aborts and stale reply cannot reopen list')
   page.evaluate("() => {const e=document.querySelector('input');e.dispatchEvent(new CompositionEvent('compositionstart',{bubbles:true}));emit('中文拼字中')}" );page.wait_for_timeout(80);assert page.evaluate('pending.length')==7
   page.evaluate("() => {const e=document.querySelector('input');e.value='中文提交';e.dispatchEvent(new CompositionEvent('compositionend',{bubbles:true,data:'中文提交'}))}");pending(8);fixture(7,[item('ime','中文提交','exact_title')]);options(1);pass_('IME suppresses partial composing input, one query after composition end')
   emit('无结果');pending(9);fixture(8,[]);options(0);expect(status).to_contain_text('暂无匹配');inp.press('Enter');page.wait_for_function('submits.length===1');pass_('zero results stays empty; unselected Enter performs user full search')
   emit('出错');pending(10);page.evaluate("() => pending[9].reject(Error('fixture outage'))");expect(status).to_contain_text('联想暂不可用');options(0);pass_('failure is explicit and never invents fallback suggestions')
   emit('错误响应');pending(11);fixture(10,[item('fake','假候选')],{'query':'错误旧值'});expect(status).to_contain_text('联想暂不可用');options(0);pass_('mismatched response query rejected')
   page.evaluate("() => ctrl.setScope('ai_short_drama')");emit('晨');pending(12);fixture(11,[item('ordinary','普通剧'),item('ai','晨雾信箱',scope='ai_short_drama'),item('ai','重复项',scope='ai_short_drama'),item('bad','伪匹配','guess',scope='ai_short_drama')],{'coverage':'ai_provider_catalog'});options(1);expect(list).to_contain_text('晨雾信箱');expect(list).not_to_contain_text('普通剧');pass_('AI scope excludes ordinary and unsupported reason, ID duplicate suppressed')
   page.locator('[role="option"]').click();page.wait_for_function('selected.length===2');assert page.evaluate('selected[1].id')=='ai';pass_('scoped selection preserves exact admitted identity')
   emit('撤销');pending(13);page.evaluate('ctrl.destroy()');fixture(12,[item('stale','迟来建议',scope='ai_short_drama')]);page.wait_for_timeout(80);expect(page.locator('#searchSuggest')).to_be_hidden();pass_('destroy invalidates pending requests')
   out['ok']=not errors
  except Exception as e:out['ok']=False;out['error']=str(e)[:1500]
  finally:out['pageerrors']=errors;ctx.close()
 if a.out:a.out.write_text(json.dumps(out,ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
 print(json.dumps(out,ensure_ascii=False,indent=2));return 0 if out['ok'] else 1
if __name__=='__main__':raise SystemExit(main())
