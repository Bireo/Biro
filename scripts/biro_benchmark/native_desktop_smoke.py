#!/usr/bin/env python3
"""Windows native Tao/Wry smoke in disposable E: profile, no installs or external media."""
from __future__ import annotations
import argparse,contextlib,ctypes,json,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.request
from ctypes import wintypes
sys.dont_write_bytecode=True
from run import ROOT,configure_bench_storage,digest
import ai_fixture as af
from ai_shared_catalog_real import long_clip
from api_contract import require

def windows_owned(pid):
    out=[];u=ctypes.windll.user32;cb=ctypes.WINFUNCTYPE(wintypes.BOOL,wintypes.HWND,wintypes.LPARAM)
    @cb
    def callback(hwnd,_):
        owner=wintypes.DWORD();u.GetWindowThreadProcessId(hwnd,ctypes.byref(owner))
        if owner.value==pid and u.IsWindowVisible(hwnd):
            rr=wintypes.RECT();u.GetWindowRect(hwnd,ctypes.byref(rr))
            out.append({'hwnd':int(hwnd),'width':rr.right-rr.left,'height':rr.bottom-rr.top})
        return True
    u.EnumWindows(callback,0);return out

def safe_shutdown(proc):
    before=windows_owned(proc.pid) if proc.poll() is None else []
    for win in before:
        owner=wintypes.DWORD();ctypes.windll.user32.GetWindowThreadProcessId(win['hwnd'],ctypes.byref(owner))
        if owner.value==proc.pid:ctypes.windll.user32.PostMessageW(win['hwnd'],0x0010,0,0) # WM_CLOSE only owned process.
    forced=False
    try:proc.wait(8)
    except subprocess.TimeoutExpired:forced=True;proc.terminate();proc.wait(5)
    return {'owned_visible_windows_before_close':len(before),'exited':proc.poll() is not None,'forced_only_own_process':forced,'exitcode':proc.returncode}

def reserve_hint():
    with socket.socket() as s:s.bind(('127.0.0.1',0));return int(s.getsockname()[1])

def connect_cdp(pw,proc,port,timeout=35):
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}));t=time.monotonic()
    while time.monotonic()-t<timeout and proc.poll() is None:
        try:
            with opener.open(f'http://127.0.0.1:{port}/json/version',timeout=1) as f:data=json.load(f)
            if data.get('webSocketDebuggerUrl'):return pw.chromium.connect_over_cdp(f'http://127.0.0.1:{port}',timeout=5000)
        except Exception:time.sleep(.5)
    raise RuntimeError('actual Wry CDP endpoint unavailable; no generic browser substitute')

def pages(browser):
    return [p for c in browser.contexts for p in c.pages if p.url.startswith('http://127.0.0.1:')]

def app_page(browser,player=False,timeout=20):
    t=time.monotonic()
    while time.monotonic()-t<timeout:
        for p in pages(browser):
            try:
                is_native=p.evaluate("()=>window.__CINEMA_DESKTOP__===true&&typeof window.ipc?.postMessage==='function'")
                visible=p.locator('#playerOverlay:not(.hidden)').count()>0
                if is_native and (not player or visible):return p
            except Exception:pass
        time.sleep(.2)
    raise RuntimeError('not an actual native Biro page' if not player else 'native player page failed to appear')

def frame(page):
    page.wait_for_function("""()=>{const v=document.getElementById('cinemaVideo');return v&&v.readyState>=2&&v.videoWidth>0&&(v.getVideoPlaybackQuality?.().totalVideoFrames||0)>0&&!v.error}""",timeout=22000)
    page.locator('#playerLoader').wait_for(state='hidden',timeout=13000)
    return page.evaluate("""()=>{const v=document.getElementById('cinemaVideo');return {time:v.currentTime,frames:v.getVideoPlaybackQuality().totalVideoFrames,width:v.videoWidth,height:v.videoHeight,desktop:window.__CINEMA_DESKTOP__,player_window:!!window.__BIRO_PLAYER_WINDOW__}}""")

def main():
    storage=configure_bench_storage();p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=pathlib.Path);p.add_argument('--out',type=pathlib.Path,required=True);p.add_argument('--web-root',type=pathlib.Path,required=True)
    a=p.parse_args();exe=a.binary.resolve(strict=True);out=a.out.resolve();web_root=a.web_root.resolve(strict=True)
    if os.name!='nt' or storage.parent not in out.parents or not out.name.startswith('native-desktop-smoke-'):p.error('explicit isolated E: native smoke directory required')
    if storage.parent not in exe.parents or storage.parent not in web_root.parents or not (web_root/'index.html').is_file():p.error('copied native binary and explicit E: web snapshot required')
    out.mkdir(exist_ok=False)
    report={'scope':'actual Windows Tao/Wry/WebView2 process and own synthetic silent local media; no install, no original DB or protected media','binary_sha256':digest(exe.read_bytes()),'checks':{},'ok':False}
    # In the copied project no remote fixture is ever enabled; the browser proxy rejects all non-loopback.
    sys.path.insert(0,str(ROOT/'scripts'))
    from test_ai_catalog_layout import prepare_layout_fixture,navigate
    prepare_layout_fixture(af)
    from playwright.sync_api import sync_playwright
    root=out/'fixture';root.mkdir()
    with af.serve_ai(root,clip=long_clip(root)) as (fixture,origin):
        profile=out/'profile';af.seed_only_fixture(profile,origin)
        if (profile/'db/biro_hub_config.json').exists():raise RuntimeError('unexpected fixture hub config')
        webview=profile/'wv-userdata';webview.mkdir()
        port=reserve_hint()
        env=dict(os.environ,CINEMA_DATA_DIR=str(profile/'db'),CINEMA_WEB_ROOT=str(web_root),
                 WEBVIEW2_USER_DATA_FOLDER=str(webview),WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=f'--remote-debugging-port={port} --remote-debugging-address=127.0.0.1 --disable-background-networking --proxy-server={origin} --proxy-bypass-list=127.0.0.1;localhost',
                 HTTP_PROXY=origin,HTTPS_PROXY=origin,ALL_PROXY=origin,NO_PROXY='127.0.0.1,localhost',
                 HOME=str(profile),USERPROFILE=str(profile),LOCALAPPDATA=str(profile),APPDATA=str(profile),
                 TEMP=str(profile),TMP=str(profile),TMPDIR=str(profile),XDG_DATA_HOME=str(profile),XDG_CONFIG_HOME=str(profile))
        report['isolation']={'data':'fresh profile/db','webview':'fresh E: profile/wv-userdata','temporary':'E: profile','proxy':'local synthetic deny-all','version':'copied portable debug Biro'}
        # An actual visible native window is part of the authorized app smoke, not an installer.
        with (out/'owned-process.log').open('wb') as log:
            proc=subprocess.Popen([str(exe)],cwd=exe.parent,env=env,stdout=log,stderr=subprocess.STDOUT)
            report['pid']=proc.pid
            try:
                with sync_playwright() as pw:
                    browser=connect_cdp(pw,proc,port);page=app_page(browser)
                    report['checks']['real_native_bridge']=page.evaluate("""()=>({desktop:window.__CINEMA_DESKTOP__===true,platform:window.__BIRO_PLATFORM_KIND__,ipc:typeof window.ipc?.postMessage==='function',nativeHost:!!window.__BIRO_NATIVE_HOST__})""")
                    require(report['checks']['real_native_bridge']['ipc'] and report['checks']['real_native_bridge']['desktop'],'not native bridge')
                    report['checks']['owned_windows']=windows_owned(proc.pid);require(bool(report['checks']['owned_windows']),'no visible actual Tao window')
                    report['checks']['catalog']=page.evaluate("()=>({title:document.title,nav:!!document.getElementById('navPill')})")
                    # Verify only the disposable registry; never display tokens/URLs to report.
                    q=page.evaluate("async()=>{const r=await fetch('/api/vod/sources');const j=await r.json();return (j.sources||[]).filter(s=>s.enabled).map(s=>s.id)}")
                    require(set(q)=={af.A,af.B},'unexpected nonfixture source enabled')
                    navigate(page,'movie',False);page.locator('#catalogShell .poster-grid .poster-card').first.click()
                    page.locator('#detailPageShell').wait_for(timeout=20000);page.locator('#detailPlayPrimary').click()
                    player=app_page(browser,True);report['checks']['native_movie_frame']=frame(player)
                    player.screenshot(path=str(out/'native-first-frame.png'))
                    # Real desktop fit UI, not JavaScript style assignment.
                    player.locator('#btnPopoverAi').click(force=True)
                    target=player.locator('#videoFitRow [data-player-fit="cover"]');target.scroll_into_view_if_needed();target.click()
                    player.wait_for_function("()=>document.getElementById('playerStage')?.dataset.videoFit==='cover'")
                    report['checks']['native_fit']=player.evaluate("""()=>({stage:document.getElementById('playerStage').dataset.videoFit,actual:getComputedStyle(document.getElementById('cinemaVideo')).objectFit})""")
                    require(report['checks']['native_fit']['actual']=='cover','native WebView fit not effective on video')
                    player.locator('#btnPopoverAi').click(force=True)
                    player.locator('#fullscreenBtn').click(force=True);player.wait_for_timeout(600)
                    report['checks']['fullscreen']={'bodyNativeClass':player.locator('body').evaluate("e=>e.classList.contains('is-win-fullscreen')"),'ownedWindows':windows_owned(proc.pid)}
                    player.locator('#fullscreenBtn').click(force=True);player.wait_for_timeout(350)
                    # Small-window capability is explicitly recorded and not claimed if unavailable.
                    if player.locator('#playerPipBtn').is_visible():
                        player.locator('#playerPipBtn').click(force=True);player.wait_for_timeout(850)
                        report['checks']['small_window']={'mini_bar_visible':player.locator('#miniPipTopbar').is_visible(),'ownedWindows':windows_owned(proc.pid)}
                        if player.locator('#miniPipExpandBtn').is_visible():player.locator('#miniPipExpandBtn').click(force=True)
                    else:report['checks']['small_window']={'status':'not available'}
                    # Return through actual owned WebView. Native player may be separate.
                    try:player.locator('#closePlayerBtn').click(force=True);player.wait_for_timeout(350)
                    except Exception:pass
                    main=app_page(browser)
                    if main.locator('#detailBackBtn').is_visible():main.locator('#detailBackBtn').click()
                    navigate(main,'ai_short_drama',False);main.locator('#catalogShell .poster-grid .poster-card').first.click()
                    main.locator('#detailPageShell').wait_for(timeout=20000);main.locator('#detailPlayPrimary').click()
                    pl=app_page(browser,True);report['checks']['native_ai_frame']=frame(pl)
                    pl.screenshot(path=str(out/'native-ai-first-frame.png'))
                    report['ok']=True
            except Exception as e:report['failure']=str(e)[:450]
            finally:
                report['shutdown']=safe_shutdown(proc)
        with fixture.lock:report['blocked_external_proxy_attempts']=len(fixture.denied)
    (out/'report.json').write_text(json.dumps(report,ensure_ascii=True,indent=2))
    print(json.dumps(report,ensure_ascii=True))
    return 0 if report['ok'] else 1
if __name__=='__main__':raise SystemExit(main())

