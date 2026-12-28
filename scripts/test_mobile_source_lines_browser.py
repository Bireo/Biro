"""Real Chromium touch events against production mobile-ui.js, controlled source registry.
Component-level fixture complements the full Biro localhost playback test.
"""
from __future__ import annotations
import argparse,json,os,sys,tempfile,threading
from pathlib import Path
from http.server import ThreadingHTTPServer,SimpleHTTPRequestHandler
from urllib.parse import urlsplit
sys.dont_write_bytecode=True
from test_ai_catalog_layout import context_options,loopback
ROOT=Path(__file__).resolve().parents[1]
HTML='''<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/styles.css"><link rel="stylesheet" href="/mobile.css"></head><body class="biro-mobile"><div id="playerHudBottom" style="position:fixed;bottom:55px;left:20px;width:160px;z-index:2"><button id="mQuickLineBtn" type="button">线路</button></div><video id="cinemaVideo"></video><script type="module">
import {initMobileUi,refreshMobilePlayerUi} from '/mobile-ui.js';
import {formatSourceQuality} from '/source-evidence-ui.js';
const make=(id,label,quality='清晰度未验证')=>({id,label,quality,url:'https://example.invalid/'+id+'?token=fixture-private'});
const a=make('a','合成线路 A','1080P（来源标称）'),b=make('b','合成线路 B'),c=make('c','合成线路 C','4K（来源标称）');
const f=window.fixture={a,b,c,list:[a,b,c],selected:a,choices:[],toasts:[],state:{settings:{},player:{open:true,streamIdx:0,detail:{item:{id:'fixture-ordinary'},episodes:[]},enhancement:{super_res:'off',lut:'none'}}}};
f.key=st=>st?.url||'';
f.getSelectedStreamKey=()=>f.key(f.selected);
f.getCanonicalStreamKey=f.key;
f.getActiveEpisodeStreams=()=>f.list;
f.formatCompactLineDisplay=st=>({title:st.label,badge:formatSourceQuality(st)});
f.switchLine=(index,expectedKey)=>{const st=f.list[index];if(f.key(st)===expectedKey){f.choices.push(st.id);f.selected=st;f.state.player.streamIdx=index}};
f.showGestureToast=t=>f.toasts.push(t);
f.enrichLines=()=>Promise.resolve();
f.refresh=refreshMobilePlayerUi;
initMobileUi(f);
window.fixtureReady=true;
</script></body></html>'''
class Handler(SimpleHTTPRequestHandler):
    def __init__(self,*a,**kw):super().__init__(*a,directory=str(ROOT/'apps'/'cinema_web'),**kw)
    def log_message(self,*_):pass
    def do_GET(self):
        if urlsplit(self.path).path=='/fixture':
            data=HTML.encode();self.send_response(200);self.send_header('Content-Type','text/html;charset=utf-8');self.send_header('Content-Length',str(len(data)));self.end_headers();self.wfile.write(data)
        else:super().do_GET()
def run():
    p=argparse.ArgumentParser();p.add_argument('--out',type=Path,required=True);a=p.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=True)
    for k in ('TEMP','TMP','TMPDIR'):os.environ[k]=str(out)
    tempfile.tempdir=str(out)
    from playwright.sync_api import sync_playwright
    srv=ThreadingHTTPServer(('127.0.0.1',0),Handler);thread=threading.Thread(target=srv.serve_forever,daemon=True);thread.start()
    base=f'http://127.0.0.1:{srv.server_address[1]}'
    results={};errors=[];external=[]
    try:
      with sync_playwright() as pp,tempfile.TemporaryDirectory(prefix='biro-line-touch-') as temp:
        browser=pp.chromium.launch_persistent_context(str(Path(temp)/'userdata'),**context_options(Path(temp),390,830))
        try:
          browser.route('**/*',lambda r:r.continue_() if loopback(r.request.url) else (external.append(r.request.resource_type),r.abort()))
          page=browser.pages[0];page.on('pageerror',lambda e:errors.append(str(e)[:200]))
          page.goto(base+'/fixture');page.wait_for_function('fixtureReady')
          cdp=browser.new_cdp_session(page)
          def open_lines():
              page.locator('#mQuickLineBtn').tap();page.wait_for_selector('#mobilePopover.is-open [data-m-line]');page.wait_for_timeout(300)
          def line(label):return page.locator('#mobilePopover [data-m-line]').filter(has_text=label)
          def down(loc):
              box=loc.bounding_box();assert box
              cdp.send('Input.dispatchTouchEvent',{'type':'touchStart','touchPoints':[{'x':box['x']+box['width']/2,'y':box['y']+box['height']/2}]})
          def up():cdp.send('Input.dispatchTouchEvent',{'type':'touchEnd','touchPoints':[]})
          open_lines()
          assert line('线路 A').get_attribute('aria-current')=='true'
          assert '未验证' in line('线路 B').inner_text()
          assert not page.locator('#mobilePopover').evaluate("el=>el.outerHTML.includes('fixture-private')"),'canonical key leaked into DOM'
          down(line('线路 B'))
          page.evaluate("()=>{fixture.list=[fixture.c,fixture.a,fixture.b];fixture.refresh()}")
          page.wait_for_timeout(200);up()
          page.wait_for_function("fixture.choices.length===1")
          assert page.evaluate('fixture.choices')==['b']
          results['reorderedDuringTouch']='correct exact b'
          open_lines()
          assert line('线路 B').get_attribute('aria-current')=='true'
          down(line('线路 C'))
          page.evaluate("()=>{fixture.list=[fixture.a,fixture.b];fixture.refresh()}")
          page.wait_for_timeout(150);up();page.wait_for_timeout(200)
          assert page.evaluate('fixture.choices')==['b']
          assert '线路已更新' in ''.join(page.evaluate('fixture.toasts'))
          assert line('线路 C').count()==0
          results['removedDuringTouch']='refused'
          page.evaluate("()=>{fixture.list=[fixture.a,fixture.b,{...fixture.b,label:'重复 B'}];fixture.refresh()}")
          page.wait_for_timeout(100);assert line('线路 B').is_disabled() and line('重复 B').is_disabled()
          results['duplicateIdentity']='disabled'
          page.evaluate("()=>{fixture.list=[fixture.a,fixture.b];fixture.selected=fixture.a;fixture.refresh()}")
          page.wait_for_timeout(100);assert line('线路 A').get_attribute('aria-current')=='true'
          assert not line('线路 B').get_attribute('aria-current')
          results['recoverySelection']='updated'
          page.screenshot(path=str(out/'line-recovery.png'))
          page.evaluate("()=>{fixture.state.player.detail.item.id='ai-short:fixture'}")
          # Close by opening the same anchor, then reopen from the AI detail.
          page.evaluate("()=>import('/mobile-ui.js').then(m=>m.closeMobileSheet())")
          open_lines()
          assert page.locator('[data-m-enrich-lines]').count()==0
          results['aiNoGenericSearch']=True
          assert not errors and not external,(errors,external)
          print('PASS controlled real Edge source line identity, duplicate/revoke/recovery/AI',flush=True)
        except Exception as exc:
          import traceback
          results['failure']=traceback.format_exc()[-1600:]
          results['observedChoices']=page.evaluate('fixture.choices')
          results['observedToasts']=page.evaluate('fixture.toasts')
          try:page.screenshot(path=str(out/'failure.png'))
          except Exception:pass
          print('FAIL',results['failure'],flush=True)
        finally:
          results['pageErrors']=errors;results['externalBlocked']=len(external);browser.close()
    finally:srv.shutdown();srv.server_close()
    (out/'metrics.json').write_text(json.dumps(results,ensure_ascii=False,indent=2),encoding='utf8')
    if 'failure' in results:sys.exit(1)
if __name__=='__main__':run()
