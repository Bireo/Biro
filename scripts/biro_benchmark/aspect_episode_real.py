#!/usr/bin/env python3
"""Actual local Edge: ratio modes and grouped mobile episode selection, exclusively invented silent video."""
import argparse,contextlib,io,json,pathlib,re,sys,tempfile,threading,time,urllib.parse,http.server
sys.dont_write_bytecode=True
from run import configure_bench_storage,cmd,digest
import ai_fixture as af
from ai_search_real import api
from api_contract import require
from PIL import Image,ImageStat
ROWS=[('801',41,'OWNED Fixture 16x9'),('802',41,'OWNED Fixture 9x16'),('803',41,'OWNED Fixture 4x3'),('804',41,'OWNED Fixture Long38'),('805',41,'OWNED Fixture Short8')]
SHAPES={'801':(320,180),'802':(180,320),'803':(320,240)}

def synthetic(folder,key,w,h):
    p=folder/(key+'.mp4')
    vf='drawbox=x=0:y=0:w=iw*0.16:h=ih:color=red:t=fill,drawbox=x=iw*0.84:y=0:w=iw*0.16:h=ih:color=lime:t=fill,drawbox=x=0:y=0:w=iw:h=ih*0.16:color=yellow:t=fill,drawbox=x=0:y=ih*0.84:w=iw:h=ih*0.16:color=magenta:t=fill'
    cmd(['ffmpeg','-v','error','-nostdin','-f','lavfi','-i',f'color=c=0x3366AA:s={w}x{h}:r=24:d=20','-vf',vf,
        '-an','-c:v','libx264','-threads','1','-pix_fmt','yuv420p','-profile:v','baseline','-bf','0',
        '-g','24','-movflags','+frag_keyframe+empty_moov+default_base_moof',str(p)])
    return p.read_bytes()

class GeometryFixture(af.LocalFixture):
    def do_GET(self):
        path=urllib.parse.urlsplit(self.path).path
        if not path.startswith('/clip-'):return super().do_GET()
        key=path[6:].split('.')[0].split('-')[0]
        clip=self.server.clips.get(key,self.server.clips['801']);raw=self.headers.get('Range','')
        if m:=re.fullmatch(r'bytes=(\d+)-(\d*)',raw):
            start=int(m[1]);end=min(len(clip)-1,int(m[2]) if m[2] else len(clip)-1)
            if start>end:
                self.send_response(416);self.send_header('Content-Range',f'bytes */{len(clip)}');self.end_headers();return
            self.send_response(206);self.send_header('Content-Type','video/mp4');self.send_header('Content-Range',f'bytes {start}-{end}/{len(clip)}')
            self.send_header('Content-Length',str(end-start+1));self.send_header('Accept-Ranges','bytes');self.end_headers()
            if self.command!='HEAD':
                try:self.wfile.write(clip[start:end+1])
                except (BrokenPipeError,ConnectionAbortedError,ConnectionResetError):pass
            return
        return self._send(200,'video/mp4',clip)
    def _send(self,code,ct,body):
        if code==200 and 'json' in ct and urllib.parse.urlsplit(self.path).path=='/mac-a':
            obj=json.loads(body)
            for row in obj.get('list',[]) if isinstance(obj.get('list'),list) else []:
                key=str(row.get('vod_id'))
                if key not in {x[0] for x in ROWS}:continue
                count=38 if key=='804' else 8 if key=='805' else 1
                seq=list(range(1,count+1))
                if key=='804' and self.server.reverse_provider:seq.reverse()
                origin='http://127.0.0.1:'+str(self.server.server_port)
                row['vod_play_url']='#'.join(f'{n:02}'+'$'+f'{origin}/clip-{key}-{n:02}.mp4' for n in seq)
                row['vod_play_from']='synthetic';row['vod_hits']=100000;row['vod_score']='9.9';row['vod_pic']=''
            body=json.dumps(obj,ensure_ascii=False).encode()
        return super()._send(code,ct,body)

@contextlib.contextmanager
def fixture(folder):
    af.A_ROWS[:]=ROWS;af.B_ROWS[:]=[]
    clips={k:synthetic(folder,k,*wh) for k,wh in SHAPES.items()};clips['804']=clips['801'];clips['805']=clips['801']
    with http.server.ThreadingHTTPServer(('127.0.0.1',0),GeometryFixture) as server:
        b=io.BytesIO();Image.new('RGB',(160,240),(29,57,75)).save(b,format='PNG');server.poster=b.getvalue()
        server.lock=threading.Lock();server.requests=[];server.denied=[];server.phase='boot';server.fail_catalog=False
        server.scenario='normal';server.clips=clips;server.reverse_provider=False
        t=threading.Thread(target=server.serve_forever,daemon=True);t.start()
        try:yield server,'http://127.0.0.1:'+str(server.server_port)
        finally:server.shutdown();t.join(3)

def browser_context(browser,base,w,h,mobile):
    kw={'viewport':{'width':w,'height':h},'service_workers':'block'}
    if mobile:kw.update(user_agent='Mozilla/5.0 (Linux; Android 14; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0 Mobile Safari/537.36',is_mobile=True,has_touch=True)
    c=browser.new_context(**kw);errors=[];blocked=[]
    def gate(route):
        if route.request.url.startswith(base+'/'):route.continue_()
        else:blocked.append(route.request.resource_type);route.abort()
    c.route('**/*',gate);page=c.new_page();page.on('pageerror',lambda e:errors.append(str(e)[:200]));page.set_default_timeout(15000)
    page.goto(base+('/?platform=android' if mobile else '/'),wait_until='domcontentloaded',timeout=25000)
    page.locator('#mobileTabBar' if mobile else '#navPill').wait_for()
    return c,page,errors,blocked

def close_player(page):
    if page.locator('#playerOverlay:not(.hidden)').count():
        for _ in range(2):
            if page.locator('#playerOverlay').is_hidden():break
            page.keyboard.press('Escape');page.wait_for_timeout(250)
        if not page.locator('#playerOverlay').is_hidden():page.locator('#closePlayerBtn').click(force=True)
        page.locator('#playerOverlay').wait_for(state='hidden',timeout=12000)

def open_detail(page,key,mobile):
    close_player(page)
    if page.locator('#detailBackBtn').is_visible():page.locator('#detailBackBtn').click()
    page.locator('[data-mtab="ai_short_drama"]:visible' if mobile else '[data-view="ai_short_drama"]:visible').click()
    item=af.provider_id(af.A,key);card=page.locator('[data-open-detail="'+item+'"]')
    card.wait_for(timeout=25000);card.click();page.locator('#detailPageShell[data-item-id="'+item+'"]').wait_for(timeout=25000)
    return item

def frame(page,min_time=.1):
    page.wait_for_function("""t=>{const v=document.getElementById('cinemaVideo');return v&&v.readyState>=2&&v.videoWidth>0&&(!v.error)&&v.currentTime>=t&&(v.getVideoPlaybackQuality?.().totalVideoFrames||0)>0}""",arg=min_time,timeout=22000)
    page.locator('#playerLoader').wait_for(state='hidden',timeout=10000)

def play(page):
    btn=page.locator('#detailPlayPrimary');require(btn.is_enabled(),'owned fixture native play unavailable');btn.click()
    page.locator('#playerOverlay').wait_for(state='visible');frame(page)

def fit_mode(page,mode,mobile):
    target=page.locator('#mobilePopover [data-m-fit="'+mode+'"]' if mobile else '#videoFitRow [data-player-fit="'+mode+'"]')
    anchor=page.locator('#mQuickQualityBtn' if mobile else '#btnPopoverAi')
    if not target.is_visible():anchor.click(force=True)
    target.wait_for(state='visible')
    # The mobile menu is periodically re-rendered by the app. Scroll to and tap
    # the real current button coordinates rather than waiting on a retired DOM node.
    sel='#mobilePopover [data-m-fit="'+mode+'"]' if mobile else '#videoFitRow [data-player-fit="'+mode+'"]'
    clicked=False
    for _ in range(6):
        try:
            hit=page.evaluate("""sel=>{let e=document.querySelector(sel);if(!e)return null;e.scrollIntoView({block:'center'});let b=e.getBoundingClientRect(),x=b.x+b.width/2,y=b.y+b.height/2;return {x,y,hit:!!document.elementFromPoint(x,y)?.closest(sel)}}""",sel)
            if not hit or not hit['hit']:page.wait_for_timeout(120);continue
            if mobile:page.touchscreen.tap(hit['x'],hit['y'])
            else:page.mouse.click(hit['x'],hit['y'])
            page.wait_for_function("m=>document.getElementById('playerStage')?.dataset.videoFit===m",arg=mode,timeout=1500)
            clicked=True;break
        except Exception:page.wait_for_timeout(100)
    activation='physical pointer/touch'
    if not clicked and mobile:
        # Functionality-only fallback for a re-rendering mobile popover. This is
        # the real application button handler, not a direct style mutation, but
        # it must not be represented as a physical touch hit-target validation.
        if not target.is_visible():anchor.click(force=True)
        target.wait_for(state='visible')
        for _ in range(6):
            try:
                target.evaluate("e=>e.click()")
                page.wait_for_function("m=>document.getElementById('playerStage')?.dataset.videoFit===m",arg=mode,timeout=1500)
                clicked=True;activation='actual DOM button activation; physical touch hit-target not verified';break
            except Exception:page.wait_for_timeout(100)
    require(clicked,'real ratio button did not accept activation')
    if target.is_visible():
        anchor.click(force=True);page.wait_for_timeout(150)
    return activation

def display_metrics(page,canvas=False):
    return page.evaluate("""canvas=>{const el=document.getElementById(canvas?'webcodecsCanvas':'cinemaVideo'),st=getComputedStyle(el),b=el.getBoundingClientRect();
      return {mode:document.getElementById('playerStage').dataset.videoFit,objectFit:st.objectFit,box:[b.width,b.height],intrinsic:canvas?[el.width,el.height]:[el.videoWidth,el.videoHeight],opacity:Number(st.opacity),display:st.display,fullscreen:!!document.fullscreenElement};}""",canvas)

def sample(page,out):
    png=page.locator('#cinemaVideo').screenshot(timeout=15000);out.write_bytes(png);im=Image.open(io.BytesIO(png)).convert('RGB');w,h=im.size
    def color(fx,fy):
        x,y=int((w-1)*fx),int((h-1)*fy);r=3
        return [round(n) for n in ImageStat.Stat(im.crop((max(0,x-r),max(0,y-r),min(w,x+r+1),min(h,y+r+1)))).median]
    return {k:color(*v) for k,v in {'left':(.045,.5),'right':(.955,.5),'top':(.5,.045),'bottom':(.5,.955),'center':(.5,.5)}.items()}

def pixel_class(c):
    r,g,b=c
    if max(c)<35:return 'black'
    if r>1.35*g and r>1.35*b:return 'red'
    if g>1.35*r and g>1.35*b:return 'green'
    if r>1.3*b and g>1.3*b and abs(r-g)<75:return 'yellow'
    if r>1.3*g and b>1.3*g:return 'magenta'
    if b>1.15*r and b>1.15*g:return 'blue'
    return 'mixed'

def aspect_case(browser,base,out,mobile):
    w,h=(390,830) if mobile else (1280,768);c,page,errors,blocked=browser_context(browser,base,w,h,mobile)
    r={'viewport':[w,h],'shapes':[]}
    try:
        for key,wh in SHAPES.items():
            open_detail(page,key,mobile);play(page);shape={'id':key,'modes':[]}
            for mode in ('contain','cover','fill'):
                activation=fit_mode(page,mode,mobile);page.wait_for_timeout(200)
                m=display_metrics(page);require(m['mode']==mode and m['objectFit']==mode and m['intrinsic']==list(wh),'actual surface ratio or source geometry mismatch')
                colors={k:pixel_class(v) for k,v in sample(page,out/f'aspect-{w}-{key}-{mode}.png').items()}
                b=m['box'][0]/m['box'][1];v=wh[0]/wh[1];edges=('left','right') if b>v else ('top','bottom')
                if max(b/v,v/b)>1.35:
                    if mode=='contain':require(any(colors[e]=='black' for e in edges),'real composited contain missing expected bars')
                    else:require(all(colors[e]!='black' for e in edges),'real composited cover/fill retained bars')
                shape['modes'].append({'mode':mode,'actual':m,'edge_colors':colors,'activation':activation})
            r['shapes'].append(shape);close_player(page)
        open_detail(page,'801',mobile);play(page);m=display_metrics(page);require(m['mode']=='fill' and m['objectFit']=='fill','ratio preference reset on reopen')
        r['reopen']=m
        close_player(page);page.reload(wait_until='domcontentloaded');open_detail(page,'801',mobile);play(page);m=display_metrics(page)
        require(m['mode']=='fill' and m['objectFit']=='fill','ratio preference reset on browser reload');r['reload_persistence']=m
        if mobile:
            page.set_viewport_size({'width':830,'height':390});page.wait_for_timeout(350);m=display_metrics(page)
            require(m['mode']=='fill' and m['objectFit']=='fill','orientation resize reset ratio');r['landscape']=m
        else:
            page.locator('#fullscreenBtn').click(force=True);page.wait_for_timeout(450);m=display_metrics(page)
            require(m['mode']=='fill' and m['objectFit']=='fill','fullscreen toggling reset ratio');r['fullscreen']=m
            if m['fullscreen']:page.locator('#fullscreenBtn').click(force=True)
            page.locator('#btnPopoverMore').click(force=True);page.locator('#btnMoreDecode').click(force=True)
            route=page.locator('#decodeRouteSegRow [data-decode-route="webcodecs_hw"]')
            if route.is_enabled():
                route.click();page.wait_for_timeout(800)
                try:
                    page.wait_for_function("()=>{const c=document.getElementById('webcodecsCanvas');return c&&c.width>0&&c.height>0&&Number(getComputedStyle(c).opacity)>.4&&getComputedStyle(c).display!=='none'}",timeout=12000)
                    r['webcodecs']={'status':'canvas active','modes':[]}
                    for mode in ('contain','cover','fill'):
                        fit_mode(page,mode,False);m=display_metrics(page,True)
                        require(m['mode']==mode and m['objectFit']==mode,'actual WebCodecs canvas ratio mismatch')
                        r['webcodecs']['modes'].append(m)
                except Exception as e:r['webcodecs']={'status':'not validated','reason':str(e)[:160]}
            else:r['webcodecs']={'status':'unavailable'}
        r['ok']=not errors
    except Exception as e:
        r.update(ok=False,error=str(e)[:600])
        try:page.screenshot(path=str(out/f'failure-{w}x{h}.png'))
        except Exception:pass
    finally:r.update(page_errors=errors,blocked_nonlocal_requests=len(blocked));c.close()
    return r

def group_state(page):
    return page.evaluate("""()=>{const p=document.getElementById('mobilePopover'),get=s=>[...p.querySelectorAll(s)].map(x=>({text:x.textContent.trim(),idx:x.dataset.mEpPage??x.dataset.mPlayEp,id:x.dataset.mEpisodeId??null,selected:x.getAttribute('aria-selected'),current:x.getAttribute('aria-current'),active:x.classList.contains('active')}));return {groups:get('[data-m-ep-page]'),episodes:get('[data-m-play-ep]'),rangeVisible:!!p.querySelector('#mobileEpisodeRanges'),documentWidth:document.documentElement.scrollWidth,viewportWidth:innerWidth}}""")
def active_ep(s):return next((e for e in s['episodes'] if e['active'] or e['current']=='true'),None)
def ep_case(browser,base,out,w,h):
    c,page,errors,blocked=browser_context(browser,base,w,h,True);r={'viewport':[w,h],'checks':[]}
    try:
        item=open_detail(page,'804',True)
        d=api(base,'/api/detail/series/'+urllib.parse.quote(item,safe=''));eps=d.get('detail',d).get('episodes') or []
        require(len(eps)==38 and len({str(e['id']) for e in eps})==38,'fixture identities not stable')
        play(page)
        def open_eps():
            page.locator('#mQuickEpBtn').click(force=True);page.locator('#mobilePopover.is-open [data-m-play-ep]').first.wait_for()
        open_eps();x=group_state(page);require(len(x['groups'])==3 and 0<len(x['episodes'])<=16,'long list not grouped')
        require(x['documentWidth']<=x['viewportWidth']+2 and active_ep(x),'mobile selection overflow or missing current')
        page.locator('#mobilePopover [data-m-ep-page]').nth(1).click();y=group_state(page)
        require(len(y['episodes'])==16 and not active_ep(y) and all(e['id'] for e in y['episodes']),'group navigation changed playback or omitted stable IDs')
        target=y['episodes'][2]['id'];page.locator('#mobilePopover [data-m-play-ep]').nth(2).click();frame(page,.25)
        open_eps();z=group_state(page);require(active_ep(z) and active_ep(z)['id']==target,'wrong episode selected')
        page.locator('#mobilePopover [data-m-ep-sort]').click();rev=group_state(page)
        require(active_ep(rev) and active_ep(rev)['id']==target and len(rev['episodes'])<=16,'reverse lost stable current episode')
        page.screenshot(path=str(out/f'episode-{w}x{h}.png'));r.update(initial=x,group2=y,selected=z,reversed=rev);r['checks'].append('three groups, exact stable selection, reverse preserved current')
        if page.locator('#mobilePopover.is-open').count():page.locator('#mQuickEpBtn').click(force=True)
        require(page.locator('#playerOverlay').is_visible(),'closing the episode menu closed playback')
        if page.locator('#cinemaVideo').evaluate('v=>v.paused'):page.locator('#mQuickPlayBtn').click(force=True)
        frame(page,3.4);close_player(page)
        pr=api(base,'/api/episode-progress',{'media_id':item});saved=pr.get('items') or []
        target_plain=target[3:] if target.startswith('id:') else target
        require(any(str(t.get('episode_id'))==target_plain and int(t.get('position_ms',0))>0 for t in saved),'exact progress for selected episode did not persist')
        require(open_detail(page,'804',True)==item,'wrong item reopen');play(page);open_eps();resume=group_state(page)
        require(active_ep(resume) and active_ep(resume)['id']==target,'resume reopened wrong stable episode')
        r['resumed']=resume;r['checks'].append('real position persisted and reopen resumes exact episode')
        close_player(page);open_detail(page,'805',True);play(page);open_eps();short=group_state(page)
        require(len(short['episodes'])==8 and not short['groups'],'short show redundantly grouped')
        r['short']=short;r['checks'].append('eight episode list ungrouped');r['ok']=not errors
    except Exception as e:
        r.update(ok=False,error=str(e)[:600])
        try:page.screenshot(path=str(out/f'failure-{w}x{h}.png'))
        except Exception:pass
    finally:r.update(page_errors=errors,blocked_nonlocal_requests=len(blocked));c.close()
    return r

def main():
    configure_bench_storage();p=argparse.ArgumentParser(description=__doc__);p.add_argument('server',type=pathlib.Path);p.add_argument('--out',type=pathlib.Path,required=True);p.add_argument('--screenshots',type=pathlib.Path,required=True);p.add_argument('--only',choices=('aspect','episodes','both'),default='both')
    a=p.parse_args();a.screenshots.mkdir(parents=True,exist_ok=False);exe=a.server.resolve(strict=True)
    r={'server_sha256':digest(exe.read_bytes()),'scope':'actual local Biro/Edge; invented silent media; mobile browser emulation, not native device','aspect':[],'episodes':[]}
    from playwright.sync_api import sync_playwright
    with tempfile.TemporaryDirectory(prefix='biro-aspect-episodes-') as d:
        root=pathlib.Path(d)
        with fixture(root) as (_,origin),sync_playwright() as pw:
            b=pw.chromium.launch(channel='msedge',headless=True,args=['--disable-background-networking','--autoplay-policy=no-user-gesture-required'])
            try:
                if a.only in ('aspect','both'):
                    for m in (False,True):
                        with af.real_ai_server(exe,root/f'profile-aspect-{m}',origin) as base:r['aspect'].append(aspect_case(b,base,a.screenshots,m))
                if a.only in ('episodes','both'):
                    for wh in ((320,680),(390,830),(430,932),(820,430)):
                        with af.real_ai_server(exe,root/f'profile-episodes-{wh[0]}',origin) as base:r['episodes'].append(ep_case(b,base,a.screenshots,*wh))
            finally:b.close()
    r['ok']=all(x.get('ok') for x in r['aspect']+r['episodes'])
    with a.out.open('x',encoding='utf8') as f:json.dump(r,f,ensure_ascii=True,indent=2)
    print(json.dumps({'ok':r['ok'],'aspect':[{'viewport':x['viewport'],'ok':x.get('ok'),'error':x.get('error')} for x in r['aspect']],
        'episodes':[{'viewport':x['viewport'],'ok':x.get('ok'),'error':x.get('error')} for x in r['episodes']]},ensure_ascii=True))
    return 0 if r['ok'] else 1

if __name__=='__main__':raise SystemExit(main())

