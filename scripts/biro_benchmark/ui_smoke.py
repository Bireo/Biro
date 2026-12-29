#!/usr/bin/env python3
"""Real Biro player-window entry smoke, fresh server profile, no streaming or external requests."""
import argparse, json, pathlib, sys, tempfile, time
from urllib.parse import urlsplit
sys.dont_write_bytecode=True
from run import configure_bench_storage, isolated_server, digest
from playwright.sync_api import sync_playwright


def main():
    storage=configure_bench_storage()
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('server',type=pathlib.Path)
    parser.add_argument('--browser',choices=['chrome','msedge','chromium'],default='msedge')
    parser.add_argument('--out',type=pathlib.Path)
    args=parser.parse_args(); exe=args.server.resolve(strict=True)
    if args.out and args.out.exists():parser.error("Supply a new report path")
    allowed_apis={'/api/hardware','/api/ai/status','/api/settings','/api/user-state'}
    report={'test':'Biro independent player-window DOM and JS mute binding; not physical audio/video', 'timestamp_utc':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime()),
            'server_sha256':digest(exe.read_bytes()),'page_errors':[],'http_failures':[],
            'local_api_count':{},'denied_nonessential_requests':0,'ok':False}
    with tempfile.TemporaryDirectory(prefix='biro-ui-') as folder:
        with isolated_server(exe,pathlib.Path(folder)/'profile') as base, sync_playwright() as pw:
            kw={} if args.browser=='chromium' else {'channel':args.browser}
            browser=pw.chromium.launch(headless=True,args=['--disable-background-networking'],**kw)
            try:
                report['browser']={'channel':args.browser,'version':browser.version}
                ctx=browser.new_context(service_workers='block')
                def gate(route):
                    u=urlsplit(route.request.url)
                    # Only this process's own static assets + four read-only, local startup APIs.
                    if (u.scheme+'://'+u.netloc==base and route.request.method=='GET' and
                        (u.path in {'/','/favicon.ico'} or u.path.startswith('/assets/') or u.path in allowed_apis)):
                        if u.path in allowed_apis:
                            counts=report['local_api_count'];counts[u.path]=counts.get(u.path,0)+1
                        route.continue_()
                    else:
                        report['denied_nonessential_requests']+=1
                        route.abort()
                ctx.route('**/*',gate)
                page=ctx.new_page()
                page.on('pageerror',lambda error:report['page_errors'].append(str(error)[:600]))
                def response(r):
                    p=urlsplit(r.url).path
                    if r.status>=400 and p!='/favicon.ico':report['http_failures'].append({'path':p,'status':r.status})
                page.on('response',response)
                status=page.goto(base+'/?mode=player',wait_until='domcontentloaded',timeout=15000)
                if not status or status.status!=200:raise AssertionError("Biro entry did not return 200")
                page.wait_for_function("document.body.classList.contains('is-player-window')",timeout=8000)
                # Normal browser event path (DOM activation in a dormant/hidden player window).
                # Do not unlock real files or change a persisted user preference.
                report['checks']=page.evaluate("""() => {
                    const video=document.querySelector('#cinemaVideo'),mute=document.querySelector('#muteBtn');
                    const canvases=['#webglCanvas','#webcodecsCanvas','#danmakuCanvas'].every(x=>document.querySelector(x) instanceof HTMLCanvasElement);
                    if (!(video instanceof HTMLVideoElement) || !(mute instanceof HTMLButtonElement)) return {components:false};
                    const before=video.muted; mute.click(); const once=video.muted; mute.click();
                    return {components:true,canvases,mediaInitiallyEmpty:!video.currentSrc, muteToggled:once!==before,
                        muteRestored:video.muted===before,title:document.title};
                }""")
                # Flush events for explicitly allowed APIs; multimedia hardware queries may be slower.
                page.wait_for_load_state('networkidle',timeout=10000)
                ck=report['checks']
                report['ok']=all(ck.get(k) for k in ['components','canvases','mediaInitiallyEmpty','muteToggled','muteRestored']) and (
                    ck.get('title')=='Biro' and not report['http_failures'] and not report['page_errors'] and
                    '/api/settings' in report['local_api_count'] and '/api/user-state' in report['local_api_count'])
            except Exception as exc:report['failure']=str(exc)[:1000]
            finally:browser.close()
    if args.out:
        with args.out.open('x',encoding='utf8') as fp:json.dump(report,fp,indent=2,ensure_ascii=False)
    print(json.dumps(report,ensure_ascii=True))
    return 0 if report['ok'] else 1

if __name__=='__main__':raise SystemExit(main())
