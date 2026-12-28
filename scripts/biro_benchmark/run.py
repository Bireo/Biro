#!/usr/bin/env python3
"""Offline Biro WebCodecs A/B and HTTP Range test. No real library, media or credentials."""
from __future__ import annotations
import argparse, contextlib, hashlib, http.server, json, math, os, pathlib, platform
import queue, re, socket, subprocess, tempfile, threading, time, urllib.error, urllib.request
from urllib.parse import urlparse

ROOT = pathlib.Path(__file__).resolve().parents[2]
MODULE = "apps/cinema_web/player-webcodecs.js"
HERE = pathlib.Path(__file__).resolve().parent
N = 20 * 1024 * 1024
OPEN = urllib.request.build_opener(urllib.request.ProxyHandler({}))
NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0)

def configure_bench_storage():
    """Use a same-volume, outside-checkout run area, for this process and children only."""
    default=(pathlib.Path(ROOT.anchor)/"Biro-Verification"/"cinema") if os.name=="nt" else ROOT.parent/".biro-verification"
    base=pathlib.Path(os.environ.get("BIRO_BENCH_ROOT",str(default))).resolve()
    if base==ROOT or ROOT in base.parents or (os.name=="nt" and base.drive.lower()!=ROOT.drive.lower()):
        raise ValueError("BIRO_BENCH_ROOT must be outside the checkout and on its volume")
    for name in ("temp","browser-local","browser-roaming","browsers","reports"):
        (base/name).mkdir(parents=True,exist_ok=True)
    scratch=str(base/"temp")
    for k in ("TMP","TEMP","TMPDIR"):os.environ[k]=scratch
    tempfile.tempdir=scratch
    if os.name=="nt":
        os.environ["LOCALAPPDATA"]=str(base/"browser-local");os.environ["APPDATA"]=str(base/"browser-roaming")
    os.environ.setdefault("PLAYWRIGHT_BROWSERS_PATH",str(base/"browsers"))
    os.environ["PYTHONDONTWRITEBYTECODE"]="1"
    return base

def cmd(args, **kwargs):
    return subprocess.check_output(args, cwd=ROOT, creationflags=NO_WINDOW, timeout=90, **kwargs)

def digest(data): return hashlib.sha256(data).hexdigest()
def pct(xs, q):
    """Nearest-rank empirical quantile; missing/failed samples stay out of latency distributions."""
    return sorted(xs)[math.ceil(q * len(xs))-1] if xs else None
def describe(xs):
    return {"n":len(xs), "p50_ms":pct(xs,.5), "p95_ms":pct(xs,.95), "min_ms":min(xs,default=None), "max_ms":max(xs,default=None)}

def cpu_sample():
    # System-wide counters, including uncontrolled activity on this computer.
    if os.name != "nt":return None
    try:
        import ctypes
        from ctypes import wintypes
        idle,kernel,user=wintypes.FILETIME(),wintypes.FILETIME(),wintypes.FILETIME()
        if not ctypes.windll.kernel32.GetSystemTimes(ctypes.byref(idle),ctypes.byref(kernel),ctypes.byref(user)):return None
        return tuple((x.dwHighDateTime<<32)|x.dwLowDateTime for x in (idle,kernel,user))
    except (AttributeError,OSError):return None

def cpu_busy(before,after):
    if not before or not after:return None
    idle,kernel,user=(b-a for a,b in zip(before,after))
    total=kernel+user
    return round(100*(total-idle)/total,2) if total>0 else None

def generate(folder):
    fp=folder/"clip.mp4"
    cmd(["ffmpeg","-v","error","-nostdin","-f","lavfi","-i","testsrc2=size=320x180:rate=24:duration=1.5",
         "-an","-c:v","libx264","-threads","1","-pix_fmt","yuv420p","-profile:v","baseline","-bf","0","-g","6",
         "-sc_threshold","0","-movflags","+frag_keyframe+empty_moov+default_base_moof","-y",str(fp)])
    meta=json.loads(cmd(["ffprobe","-v","error","-select_streams","v:0","-show_frames","-show_entries",
                         "frame=best_effort_timestamp_time","-of","json",str(fp)]))
    pts=[float(x["best_effort_timestamp_time"]) for x in meta["frames"]]
    if len(pts)!=36 or not all(a<b for a,b in zip(pts,pts[1:])): raise RuntimeError("Unexpected fixture timing")
    return fp.read_bytes(),pts

class Fixture(http.server.BaseHTTPRequestHandler):
    def log_message(self,*args):pass
    do_HEAD=lambda self:self.serve_body(True)
    do_GET=lambda self:self.serve_body(False)
    def serve_body(self,head):
        data=self.server.data; path=urlparse(self.path).path
        if path in data:
            kind,body=data[path]; size=len(body); etag='"'+digest(body)[:16]+'"'
        elif path=='/versioned.mp4':
            kind,body,size='video/mp4',None,N; version=self.server.version;etag=f'"version-{version}"'
        else: self.send_error(404);return
        start,end,status=0,size-1,200
        rq=self.headers.get('Range')
        if rq and (not self.headers.get('If-Range') or self.headers['If-Range']==etag):
            m=re.fullmatch(r'bytes=(\d+)-(\d*)',rq)
            if not m or int(m[1])>=size or (m[2] and int(m[2])<int(m[1])):
                self.send_response(416);self.send_header("Content-Range",f"bytes */{size}");self.end_headers();return
            start,end,status=int(m[1]),min(size-1,int(m[2]) if m[2] else size-1),206
        self.send_response(status);self.send_header("Content-Type",kind)
        self.send_header("Content-Length",str(end-start+1));self.send_header("Accept-Ranges","bytes")
        self.send_header("ETag",etag);self.send_header("Cache-Control","no-store")
        if status==206:self.send_header("Content-Range",f"bytes {start}-{end}/{size}")
        self.end_headers()
        if head:return
        try:
            if body is not None:self.wfile.write(body[start:end+1]);return
            remaining=end-start+1; part=bytes([65+version])*65536
            while remaining:
                chunk=part[:min(len(part),remaining)];self.wfile.write(chunk);remaining-=len(chunk)
        except (BrokenPipeError,ConnectionResetError,ConnectionAbortedError):pass

@contextlib.contextmanager
def serve(data):
    with http.server.ThreadingHTTPServer(('127.0.0.1',0),Fixture) as server:
        server.data=data;server.version=0
        t=threading.Thread(target=server.serve_forever,daemon=True);t.start()
        try:yield server,f"http://127.0.0.1:{server.server_port}"
        finally:server.shutdown();t.join(3)

def readurl(url,headers=None,body=None,limit=N+1):
    req=urllib.request.Request(url,data=None if body is None else json.dumps(body).encode(),headers={
        **({"Content-Type":"application/json"} if body is not None else {}),**(headers or {})})
    with OPEN.open(req,timeout=8) as r:return r.status,dict(r.headers),r.read(limit)

@contextlib.contextmanager
def isolated_server(binary,folder,reuse_test_profile=False):
    if reuse_test_profile:
        # A restart must never open someone else's ordinary library. Only an already-initialized
        # DB in the current runner's purpose-named temporary fixture tree may be reused.
        root=pathlib.Path(tempfile.gettempdir()).resolve()
        owner=folder.parent.resolve()
        if owner.parent!=root or not owner.name.startswith('biro-dav-episodes-') or not (folder/'db/cinema.db').is_file():
            raise ValueError("Refusing to reuse non-fixture profile")
    folder.mkdir(exist_ok=reuse_test_profile)
    env=dict(os.environ,CINEMA_PORT='0',CINEMA_DATA_DIR=str(folder/'db'),CINEMA_WEB_ROOT=str(ROOT/'apps/cinema_web'))
    for key in ['HOME','LOCALAPPDATA','APPDATA','XDG_DATA_HOME','XDG_CONFIG_HOME']:env[key]=str(folder)
    for key in ['HTTP_PROXY','HTTPS_PROXY','ALL_PROXY']:env[key]='http://127.0.0.1:1'
    env['NO_PROXY']='127.0.0.1,localhost'
    proc=subprocess.Popen([str(binary)],cwd=ROOT,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,
                          creationflags=NO_WINDOW)
    lines=queue.Queue()
    def listen():
        for row in proc.stdout:
            if b'CINEMA_WEB_READY' in row:lines.put(row.decode(errors='replace').split()[-1]);break
        for _ in proc.stdout:pass
    threading.Thread(target=listen,daemon=True).start()
    try:
        try:url=lines.get(timeout=20)
        except queue.Empty:raise RuntimeError("No loopback Biro ready signal within timeout")
        if urlparse(url).hostname not in ('127.0.0.1','localhost'):raise RuntimeError("Non-loopback backend")
        yield url.rstrip('/')
    finally:
        proc.terminate()
        try:proc.wait(5)
        except subprocess.TimeoutExpired:proc.kill();proc.wait(3)

def fixture_contract(base,server):
    server.version=0;u=base+'/versioned.mp4'
    st,h,b=readurl(u,{"Range":"bytes=7-20"})
    assert (st,len(b),b)==(206,14,b'A'*14)
    old=h["ETag"]; server.version=1
    st,h,b=readurl(u,{"Range":"bytes=7-20","If-Range":old},limit=14)
    assert st==200 and b==b'B'*14 and h["ETag"]!=old
    try:readurl(u,{"Range":f"bytes={N+1}-"})
    except urllib.error.HTTPError as e:assert e.code==416
    else:raise AssertionError("fixture should return 416")
    server.version=0
    return "206, stale If-Range 200, and 416 verified (fixture conformance, not product test)"

def proxy_contract(binary,folder,base,server):
    with isolated_server(binary,folder/'server-profile') as url:
        server.version=0
        # Register this owner-created loopback mock as an explicit source in the isolated profile.
        # Product now rejects arbitrary LAN origins; do not bypass that check.
        source=json.loads(readurl(url+'/api/vod/sources/add',body={"name":"Owned test source","api_url":base+"/fixture-api","ad_free":True})[2])
        if not source.get("ok"):raise AssertionError("Synthetic origin could not be registered")
        reg=json.loads(readurl(url+'/api/play/register',body={"url":base+"/versioned.mp4","headers":{},"raw":False})[2])
        proxy=url+reg["proxy_url"];headers={"Range":"bytes=0-63"}
        st,h,b=readurl(proxy,headers)
        prefetch={k.lower():v for k,v in h.items()}.get('x-biro-prefetch')
        route='cached prefetch' if prefetch else 'proxy without prefetch indicator (loopback bypass is expected)'
        if st!=206 or b!=b'A'*64:raise AssertionError("Biro initial range body mismatch")
        # Request an unprefetched chunk after an upstream version transition. A safe
        # proxy may fail the stale version, or relay the fresh entity, not corrupt/short bytes.
        server.version=1; a=N-500
        try:
            st,h,b=readurl(proxy,{"Range":f"bytes={a}-{a+63}"},limit=65)
            valid=st==206 and b==b'B'*64 and h.get('Content-Range',h.get('content-range'))==f'bytes {a}-{a+63}/{N}'
            if not valid:raise AssertionError("Biro range after upstream replacement did not match exact body and positions")
            return {"ok":True,"version_transition":"fresh valid 206","size":N,"initial_route":route,"initial_prefetch_header":prefetch}
        except urllib.error.HTTPError as e:
            if e.code not in (409,412,416,502,503):raise
            return {"ok":True,"version_transition":"refused stale entity","status":e.code,"size":N,"initial_route":route,"initial_prefetch_header":prefetch}

def run():
    configure_bench_storage()
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--baseline',default='HEAD',help='trusted local Git ref; no checkout')
    p.add_argument('--runs',type=int,default=3,help='paired warm browser repetitions (20+ for profiling)')
    p.add_argument('--browser',choices=['msedge','chrome','chromium'],default='msedge')
    p.add_argument('--server',type=pathlib.Path,help='optional freshly built cinema-server executable for real API Range checks')
    p.add_argument('--out',type=pathlib.Path,help='new JSON result path (default unique in system temp, never overwrites)')
    p.add_argument('--fixture-only',action='store_true',help='do not require Playwright/browser; not a playback benchmark')
    args=p.parse_args()
    if not 1<=args.runs<=100:p.error('runs must be 1..100')
    if not re.fullmatch(r'[0-9a-zA-Z_./-]+',args.baseline) or args.baseline.startswith('-'):p.error('invalid baseline ref')
    rev=cmd(['git','rev-parse','--verify',args.baseline+'^{commit}']).decode().strip()
    basejs=cmd(['git','show',rev+':'+MODULE]); current=(ROOT/MODULE).read_bytes()
    if args.out and args.out.exists():p.error('result file exists; supply a new path')
    cpu_begin=cpu_sample()
    result={"schema":1,"timestamp_utc":time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime()),
        "base_commit":rev,"working_head":cmd(['git','rev-parse','HEAD']).decode().strip(),
        "base_module_sha256":digest(basejs),"working_module_sha256":digest(current),"platform":platform.platform(),
        "processor":platform.processor(),"logical_cpus":os.cpu_count(),"load_note":"System CPU includes other activity; disk, power mode, GPU clocks, and peak contention are uncontrolled.","python":platform.python_version(),"ffmpeg_version":cmd(['ffmpeg','-version']).decode(errors='replace').splitlines()[0],
        "measurement":"Headless real browser using Biro WebCodecs with actual decoded frames submitted to canvas; not physical display, GPU path, full product UI or production video.",
        "test_scope":"WebCodecs baseline loads and seek are measured independently. HTML video rVFC is a browser capability control, not Biro speedup.",
        "samples":[],"native":[],"errors":[]}
    with tempfile.TemporaryDirectory(prefix='biro-bench-') as d:
        folder=pathlib.Path(d);clip,pts=generate(folder);result["fixture"]={"frames":len(pts),"fps":24,"sha256":digest(clip),"bytes":len(clip)}
        data={"/":("text/html",b'<!doctype html><title>Biro isolated benchmark</title>'),
            "/baseline.mjs":("application/javascript",basejs),"/working.mjs":("application/javascript",current),
            "/probe.mjs":("application/javascript",(HERE/'probe.js').read_bytes()),"/clip.mp4":("video/mp4",clip)}
        with serve(data) as (server,url):
            result["fixture_contract"]=fixture_contract(url,server)
            if args.server:
                binary=args.server.resolve(strict=True)
                result['server_sha256']=digest(binary.read_bytes())
                try:result["proxy_contract"]=proxy_contract(binary,folder,url,server)
                except Exception as e:result['errors'].append('proxy: '+str(e))
            if not args.fixture_only:
                from playwright.sync_api import sync_playwright
                with sync_playwright() as pw:
                    # No existing profile, signed-in browser, unlocked media provider or user tabs.
                    kw={} if args.browser=='chromium' else {"channel":args.browser}
                    browser=pw.chromium.launch(headless=True,args=['--autoplay-policy=no-user-gesture-required','--disable-background-networking'],**kw)
                    try:
                        result['browser']={'channel':args.browser,'version':browser.version,'headless':True}
                        context=browser.new_context(service_workers="block")
                        context.route("**/*",lambda route:route.continue_() if route.request.url.startswith(url+'/') else route.abort())
                        device_page=context.new_page()
                        try:
                            device_page.goto(url,timeout=5000)
                            result['browser']['graphics']=device_page.evaluate("""() => {
                                const gl=document.createElement('canvas').getContext('webgl');
                                if (!gl) return {available:false};
                                const ext=gl.getExtension('WEBGL_debug_renderer_info');
                                return {available:true,renderer:ext?gl.getParameter(ext.UNMASKED_RENDERER_WEBGL):null,
                                    vendor:ext?gl.getParameter(ext.UNMASKED_VENDOR_WEBGL):null,
                                    note:"Browser WebGL context only; not evidence of the video decoder or GPU SR backend."};
                            }""")
                        finally:device_page.close()
                        for i in range(args.runs):
                            for variant in (('baseline','working') if i%2==0 else ('working','baseline')):
                                for kind in ('drain','seek'):
                                    page=context.new_page()
                                    try:
                                        page.goto(url,timeout=5000)
                                        row=page.evaluate("""async cfg=>(await import('/probe.mjs')).trial(cfg)""",
                                                {"kind":kind,"variant":variant,"target":.75,"frameDuration":1/24,"lastPts":pts[-1],"timeoutMs":4500})
                                        result['samples'].append(dict(row,variant=variant,pair=i+1))
                                    except Exception as e:
                                        result['samples'].append({"variant":variant,"pair":i+1,"kind":kind,"ok":False,"errors":[str(e)]})
                                    finally:page.close()
                            page=context.new_page()
                            try:
                                page.goto(url,timeout=5000);result['native'].append(page.evaluate("""async ()=>(await import('/probe.mjs')).nativeTrial({target:.75,timeoutMs:4500})"""))
                            except Exception as e:result['native'].append({"ok":False,"error":str(e)})
                            finally:page.close()
                        context.close()
                    finally:browser.close()
    result['mean_system_cpu_busy_percent']=cpu_busy(cpu_begin,cpu_sample())
    result['summary']={}
    for variant in ('baseline','working'):
        result['summary'][variant]={}
        for kind in ('drain','seek'):
            group=[x for x in result['samples'] if x['variant']==variant and x['kind']==kind]
            key='canvas_first_draw_ms' if kind=='drain' else 'seek_first_draw_ms'
            vals=[x[key] for x in group if x.get('ok') and x.get(key) is not None]
            result['summary'][variant][kind]={"total":len(group),"passed":sum(bool(x.get('ok')) for x in group),"successful_latency":describe(vals)}
    if args.out:
        out=args.out.resolve()
        with out.open('x',encoding='utf8') as f:json.dump(result,f,indent=2,ensure_ascii=False)
    else:
        with tempfile.NamedTemporaryFile(mode='w',encoding='utf8',suffix='.json',prefix='biro-benchmark-',delete=False) as f:
            json.dump(result,f,indent=2,ensure_ascii=False);out=pathlib.Path(f.name)
    print(json.dumps({"report":str(out),"summary":result["summary"],"errors":result["errors"],"proxy":result.get("proxy_contract"),"native":result['native']},ensure_ascii=True))
    return int(bool(result["errors"]) or any(not x.get("ok") for x in result["samples"] if x["variant"]=="working") or any(not x.get("ok") and not x.get("skipped") for x in result["native"]))
if __name__=='__main__':raise SystemExit(run())

