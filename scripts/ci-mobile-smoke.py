#!/usr/bin/env python3
"""CI-only mobile native shell smoke. Synthetic localhost metadata, no user accounts/media."""
from __future__ import annotations
import argparse, http.server, json, os, pathlib, plistlib, re, sqlite3, subprocess, sys, threading, time, urllib.parse, urllib.request, xml.etree.ElementTree as ET
ROOT=pathlib.Path(__file__).resolve().parents[1]
BUNDLE="io.biro.cinema"
FIXTURE_ID="vod:ci_fixture"
FIXTURE_PORT=18888
DENY_PORT=18889
CORE_PORT=18789
OWNED_MEDIA_PATH=None
MEDIA_METRICS={"android":[],"ios":[],"ipados":[]}
METRICS_LOCK=threading.Lock()
TITLE="Biro CI 合成短剧"
SEARCH_JS="(function readSearchGeometry() {\n  const island=document.getElementById('searchIsland'), input=document.getElementById('searchInput');\n  const region=document.getElementById('searchRecommendationRegion'),slot=document.getElementById('searchRecommendationSlot');\n  const picks=document.getElementById('searchIdlePicks'),list=document.getElementById('searchSuggestList'),panel=document.getElementById('searchSuggest');\n  const v=window.visualViewport, ir=island?.getBoundingClientRect(), sr=slot?.getBoundingClientRect();\n  const visible=!!(island&&!island.classList.contains('hidden')&&!island.classList.contains('is-closing'));\n  const allOptions=[...(list?.querySelectorAll('[role=option]')||[])];\n  // The fixture is synthetic. Emit only geometry, numeric fingerprint, and fixed known-title booleans.\n  let hash=2166136261;\n  for(const c of String(picks?.textContent||'')) hash=Math.imul(hash^c.charCodeAt(0),16777619);\n  const vw=v?.width||innerWidth,vh=v?.height||innerHeight,vx=v?.offsetLeft||0,vy=v?.offsetTop||0;\n  const active=region?.dataset.predictionActive==='true';\n  return {searchVisible:Number(visible),searchFocused:Number(document.activeElement===input),searchQueryLength:input?.value.length||0,\n    searchExactQuery:Number(input?.value==='Biro CI'),searchActive:Number(active),searchReady:Number(panel?.dataset.suggestState==='ready'),\n    searchOptions:allOptions.length,searchFixtureFound:Number(allOptions.some(e=>e.querySelector('.biro-suggest-title')?.textContent==='Biro CI 合成短剧')),\n    searchRectX:ir?.x||0,searchRectY:ir?.y||0,searchRectW:ir?.width||0,searchRectH:ir?.height||0,\n    searchSlotX:sr?.x||0,searchSlotY:sr?.y||0,searchSlotW:sr?.width||0,searchSlotH:sr?.height||0,\n    searchFingerprint:picks?(hash>>>0)%10000000:0,searchPicks:picks?.querySelectorAll('.island-mini-row').length||0,\n    searchListH:list?.clientHeight||0,searchListScroll:list?.scrollHeight||0,searchScrollTop:list?.scrollTop||0,\n    searchOuterOverflow:Number(!!(island&&island.scrollHeight>island.clientHeight+2)),\n    searchVisibleViewportW:vw,searchVisibleViewportH:vh,\n    searchContained:Number(!!(ir&&ir.left>=vx-2&&ir.right<=vx+vw+2&&ir.top>=vy-2&&ir.bottom<=vy+vh+2))};\n})()"
SEARCH_METRIC_KEYS=('searchVisible', 'searchFocused', 'searchQueryLength', 'searchExactQuery', 'searchActive', 'searchReady', 'searchOptions', 'searchFixtureFound', 'searchRectX', 'searchRectY', 'searchRectW', 'searchRectH', 'searchSlotX', 'searchSlotY', 'searchSlotW', 'searchSlotH', 'searchFingerprint', 'searchPicks', 'searchListH', 'searchListScroll', 'searchScrollTop', 'searchOuterOverflow', 'searchVisibleViewportW', 'searchVisibleViewportH', 'searchContained')
class Fixture(http.server.BaseHTTPRequestHandler):
    def log_message(self,*args):pass
    def reply(self,status,payload,ctype="application/json; charset=utf-8"):
        if not isinstance(payload,bytes):payload=json.dumps(payload,ensure_ascii=False).encode()
        self.send_response(status);self.send_header("Content-Type",ctype);self.send_header("Content-Length",str(len(payload)));self.end_headers()
        if self.command!="HEAD":self.wfile.write(payload)
    def owned_media(self):
        if OWNED_MEDIA_PATH is None:return self.reply(404,{"error":"no synthetic playable fixture configured"})
        # Only the one fresh runner-generated silent test-pattern MP4. No
        # proxy, path traversal, media URL input or access to user data.
        total=OWNED_MEDIA_PATH.stat().st_size
        if not 0<total<=4*1024*1024:return self.reply(500,{"error":"invalid fixture size"})
        start=0;end=total-1;status=200
        range_value=self.headers.get("Range","")
        if range_value:
            m=re.fullmatch(r"bytes=(\d*)-(\d*)",range_value)
            if not m or not (m[1] or m[2]):
                self.send_response(416);self.send_header("Content-Range",f"bytes */{total}");self.send_header("Content-Length","0");self.end_headers();return
            if not m[1]:
                length=int(m[2]);start=max(0,total-length)
                if length<=0:start=total
            else:
                start=int(m[1]);end=min(end,int(m[2])) if m[2] else end
            if start>=total or end<start:
                self.send_response(416);self.send_header("Content-Range",f"bytes */{total}");self.send_header("Content-Length","0");self.end_headers();return
            status=206
        self.send_response(status);self.send_header("Content-Type","video/mp4");self.send_header("Accept-Ranges","bytes")
        self.send_header("Cache-Control","no-store");self.send_header("Content-Length",str(end-start+1))
        if status==206:self.send_header("Content-Range",f"bytes {start}-{end}/{total}")
        self.end_headers()
        if self.command!="HEAD":
            with OWNED_MEDIA_PATH.open("rb") as fp:
                fp.seek(start)
                try:self.wfile.write(fp.read(end-start+1))
                except (BrokenPipeError,ConnectionResetError):pass
    def metrics(self,q):
        # Simulator-only probe transmits numeric observations, never source
        # URLs, file names, credentials, title text, native nonce or media data.
        kind=q.get("kind",[""])[0]
        if kind not in MEDIA_METRICS:return self.reply(400,{"error":"unknown synthetic device"})
        keys=("ready","videoW","videoH","frames","decoded","time","paused","viewportW","viewportH","brightness","pip","pipSupported","player","srcOK","seq","grayX","grayY","grayW","grayH")+SEARCH_METRIC_KEYS
        row={}
        try:
            for key in keys:
                value=float(q[key][0])
                if not __import__("math").isfinite(value) or abs(value)>10000000:raise ValueError()
                row[key]=value
        except (KeyError,ValueError,TypeError):return self.reply(400,{"error":"invalid numeric probe"})
        with METRICS_LOCK:
            MEDIA_METRICS[kind].append(row);MEDIA_METRICS[kind]=MEDIA_METRICS[kind][-1500:]
        self.send_response(200)
        origin=self.headers.get("Origin")
        if origin in ("http://127.0.0.1:18789","http://127.0.0.1:18790"):self.send_header("Access-Control-Allow-Origin",origin)
        self.send_header("Cache-Control","no-store");self.send_header("Content-Length","0");self.end_headers()
    def do_GET(self):
        url=urllib.parse.urlsplit(self.path)
        if url.path=="/fixture-health":return self.reply(200,{"ok":True,"playable_media":OWNED_MEDIA_PATH is not None})
        if url.path=="/owned.mp4":return self.owned_media()
        if url.path=="/ci-video-metrics":return self.metrics(urllib.parse.parse_qs(url.query))
        if url.path=="/ci-video-summary":
            kind=urllib.parse.parse_qs(url.query).get("kind",[""])[0]
            if kind not in MEDIA_METRICS:return self.reply(400,{"error":"unknown synthetic device"})
            with METRICS_LOCK: rows=list(MEDIA_METRICS[kind])
            return self.reply(200,{"rows":rows})
        if url.path!="/vod":return self.reply(404,{"error":"synthetic fixture endpoint only"})
        q=urllib.parse.parse_qs(url.query)
        is_detail=q.get("ac")==["detail"]
        ai={"vod_id":42,"type_id":7,"type_name":"AI漫剧","vod_name":TITLE,"vod_year":"2026","vod_class":"悬疑","vod_remarks":"高清","vod_content":"CI synthetic metadata, no external media"}
        movie={"vod_id":43,"type_id":8,"type_name":"动作片","vod_name":"Biro CI Synthetic Film","vod_year":"2026","vod_remarks":"高清"}
        # Enough distinct, low-ranked owned synthetic works to exercise a real
        # overflowing local prediction list. Keep the original playback fixture
        # first by its explicit synthetic heat; never contact additional sources.
        ai["vod_hits"]="99000"
        extras=[dict(ai,vod_id=100+i,vod_name=f"Biro CI Supplement {i:02d}",vod_hits=str(100-i)) for i in range(1,17)]
        if is_detail:
            # Earlier metadata-only verification may still run without media;
            # final native tests use the one self-generated silent MP4.
            path="owned.mp4" if OWNED_MEDIA_PATH is not None else "not-a-media-file.m3u8"
            group="ci_mp4" if OWNED_MEDIA_PATH is not None else "ci_m3u8"
            for item in (ai,movie,*extras):item.update(vod_play_from=group,vod_play_url=f"第01集$http://127.0.0.1:{FIXTURE_PORT}/{path}")
        rows=[ai,movie,*extras]
        if q.get("ids"):rows=[x for x in rows if str(x["vod_id"]) in q["ids"][0].split(",")]
        if q.get("t"):rows=[x for x in rows if str(x["type_id"])==q["t"][0]]
        if q.get("pg",["1"])[0]!="1":rows=[]
        return self.reply(200,{"class":[{"type_id":7,"type_name":"AI漫剧"},{"type_id":8,"type_name":"动作片"}],"list":rows,"page":1,"pagecount":1})
    do_HEAD=do_GET
class DenyProxy(http.server.BaseHTTPRequestHandler):
    def log_message(self,*a):pass
    def deny(self):
        self.send_response(403);self.send_header("Content-Length","0");self.end_headers()
    do_CONNECT=do_GET=do_HEAD=do_POST=do_PUT=do_DELETE=deny
def fixture(media:pathlib.Path|None=None):
    global OWNED_MEDIA_PATH
    if media is not None:
        media=media.resolve()
        assert media.is_file() and media.suffix==".mp4" and 0<media.stat().st_size<=4*1024*1024
        OWNED_MEDIA_PATH=media
    deny=http.server.ThreadingHTTPServer(("127.0.0.1",DENY_PORT),DenyProxy)
    threading.Thread(target=deny.serve_forever,daemon=True).start()
    http.server.ThreadingHTTPServer(("127.0.0.1",FIXTURE_PORT),Fixture).serve_forever()
def seed(target:pathlib.Path):
    src=(ROOT/"crates/cinema-server/src/vod.rs").read_text("utf-8")
    body=src.split("pub fn default_vod_sources()",1)[1].split("pub fn is_deprecated_dead_vod_source",1)[0]
    ids=set(re.findall(r'id:\s*"([^"]+)"\.into\(\)',body))
    assert len(ids)>=18 and "official_catalog:cctv_ai" in ids,"Default source inventory changed: refuse unsafe seed"
    defaults=[{"id":i,"name":"CI disabled public source","api_url":f"http://127.0.0.1:{FIXTURE_PORT}/disabled/{urllib.parse.quote(i,safe='')}","enabled":False,"ad_free":False,"priority":180,"last_latency_ms":None,"status":"CI disabled"} for i in sorted(ids)]
    defaults.append({"id":FIXTURE_ID,"name":"CI synthetic localhost","api_url":f"http://127.0.0.1:{FIXTURE_PORT}/vod","enabled":True,"ad_free":False,"priority":1,"last_latency_ms":None,"status":"CI fixture"})
    target.parent.mkdir(parents=True,exist_ok=True)
    if target.exists():raise RuntimeError("refusing to overwrite existing simulator DB")
    db=sqlite3.connect(target)
    try:
        with db:
            db.execute("CREATE TABLE kv_settings(key TEXT PRIMARY KEY,value_json TEXT NOT NULL)")
            db.execute("INSERT INTO kv_settings VALUES(?,?)",("vod_sources_v2",json.dumps(defaults)))
    finally:
        db.close()
    print(f"seeded {len(ids)} disabled defaults + 1 synthetic localhost source")
def local_get(path,timeout=10):
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(f"http://127.0.0.1:{CORE_PORT}"+path,timeout=timeout) as response:
        assert response.status==200
        return response.read()
def wait_core(timeout=60):
    deadline=time.monotonic()+timeout
    while time.monotonic()<deadline:
        try:
            if json.loads(local_get("/api/health",2)).get("ok") is True:return
        except Exception:pass
        time.sleep(1)
    raise RuntimeError("native embedded Rust backend never became healthy")
def core_probe():
    wait_core()
    sources=json.loads(local_get("/api/vod/sources"))["sources"]
    enabled=[x["id"] for x in sources if x.get("enabled")]
    assert enabled==[FIXTURE_ID],f"Unexpected enabled source IDs: {enabled}"
    html=local_get("/").decode("utf-8")
    assert 'data-mtab="ai_short_drama"' in html and 'assets/app.js' in html
    assert len(local_get("/assets/app.js"))>10000
    data=json.loads(local_get("/api/ai-short-dramas?page=1&page_size=24",20))
    matches=[x for x in data["items"] if x.get("title")==TITLE]
    assert len(matches)==1
    identity=matches[0]["id"];assert identity.startswith("ai-short:")
    exact=json.loads(local_get("/api/detail/series/"+urllib.parse.quote(identity,safe=""),15))
    detail=exact.get("detail",exact)
    assert detail["item"]["id"]==identity
    assert detail.get("episodes"),"exact source fixture missing episode candidates"
    return {"native_backend":True,"bundle_web_assets":True,"synthetic_ai_exact_detail":True,"synthetic_ai_card_id":identity,"enabled_source_ids":enabled}
def run(cmd,timeout=60,check=True,env=None):
    return subprocess.run(cmd,timeout=timeout,check=check,env=env,capture_output=True,text=True)
def png(path,cmd):
    with path.open("wb") as fp:subprocess.run(cmd,check=True,timeout=60,stdout=fp,stderr=subprocess.DEVNULL)
    verify_png(path)
def png_metrics(path,region=None):
    # Screenshot-only standard PNG decoding. No external image tools or user files.
    import struct,zlib,collections
    data=path.read_bytes();assert data[:8]==b"\x89PNG\r\n\x1a\n"
    pos=8;chunks=[];width=height=depth=color=interlace=None
    while pos+12<=len(data):
        size=struct.unpack_from(">I",data,pos)[0];kind=data[pos+4:pos+8];chunk=data[pos+8:pos+8+size]
        assert pos+12+size<=len(data)
        if kind==b"IHDR":width,height,depth,color,_,_,interlace=struct.unpack(">IIBBBBB",chunk)
        elif kind==b"IDAT":chunks.append(chunk)
        elif kind==b"IEND":break
        pos+=12+size
    assert width and height and depth==8 and color in (0,2,4,6) and interlace==0, "unsupported screenshot PNG encoding"
    assert width*height<=20_000_000
    channels={0:1,2:3,4:2,6:4}[color];stride=width*channels
    raw=zlib.decompress(b"".join(chunks));assert len(raw)==height*(stride+1)
    prior=bytearray(stride);counts=collections.Counter();bright=0;total=0;luma=0
    if region is None:
        x0,x1=width//12,width-width//12;y0,y1=height//10,height-height//10
        step=max(8,min(width,height)//100)
    else:
        x0,y0,x1,y1=map(int,region)
        assert 0<=x0<x1<=width and 0<=y0<y1<=height,"ROI outside real device screenshot"
        step=max(2,min(x1-x0,y1-y0)//12)
    def paeth(a,b,c):
        p=a+b-c;pa=abs(p-a);pb=abs(p-b);pc=abs(p-c)
        return a if pa<=pb and pa<=pc else b if pb<=pc else c
    for y in range(height):
        start=y*(stride+1);f=raw[start];row=bytearray(raw[start+1:start+1+stride])
        if f:
            assert 1<=f<=4
            for x in range(stride):
                left=row[x-channels] if x>=channels else 0;up=prior[x];corner=prior[x-channels] if x>=channels else 0
                predictor=left if f==1 else up if f==2 else (left+up)//2 if f==3 else paeth(left,up,corner)
                row[x]=(row[x]+predictor)&255
        if y0<=y<y1 and (y-y0)%step==0:
            for x in range(x0,x1,step):
                i=x*channels
                color3=(row[i],)*3 if channels in (1,2) else tuple(row[i:i+3])
                counts[color3]+=1;total+=1;bright+=sum(color3)>=160;luma+=sum(color3)/3
        prior=row
    dominant=counts.most_common(1)[0][1]/max(1,total)
    nonblack=len(counts)>=8 and (1-dominant)>=0.004 and bright/max(1,total)>=0.001
    return {"width":width,"height":height,"central_unique_colors":len(counts),"central_samples":total,"central_non_dominant_fraction":round(1-dominant,5),"central_bright_fraction":round(bright/max(1,total),5),"visibly_nonuniform":nonblack,"mean_rgb_luma":round(luma/max(1,total),3)}
def verify_png(path):
    assert path.stat().st_size>4096 and path.read_bytes()[:8]==b"\x89PNG\r\n\x1a\n","missing/invalid native screenshot"
    metrics=png_metrics(path)
    assert metrics["visibly_nonuniform"],f"native screenshot central content blank: {metrics}"
    return metrics
class DebugWebViewProbe:
    """Read-only CDP introspection of the fresh debug emulator's own local page.
    All selection/navigation/scroll/confirmation events are real ADB input."""
    def __init__(self,bundle):
        import socket,base64,hashlib
        self.socket=None;self.buffer=b"";self.seq=0;self.port=18891;self.migration_http=[]
        pid=run(["adb","shell","pidof",bundle],10).stdout.strip().split()
        assert len(pid)==1 and pid[0].isdigit(),"exact WebView test process unavailable"
        run(["adb","forward",f"tcp:{self.port}",f"localabstract:webview_devtools_remote_{pid[0]}"],15)
        opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
        end=time.monotonic()+12
        target=None
        while time.monotonic()<end and target is None:
            try:
                with opener.open(f"http://127.0.0.1:{self.port}/json/list",timeout=2) as r:
                    tabs=json.loads(r.read(1024*1024))
                target=next((x for x in tabs if x.get("type")=="page" and urllib.parse.urlsplit(x.get("url","")).netloc=="127.0.0.1:18790"),None)
            except Exception:pass
            if target is None:time.sleep(.4)
        assert target,"no exact local WebView debug target"
        dest=urllib.parse.urlsplit(target["webSocketDebuggerUrl"])
        assert dest.scheme=="ws" and dest.hostname in ("127.0.0.1","localhost") and dest.port==self.port and re.fullmatch(r"/devtools/page/[A-Za-z0-9_-]+",dest.path)
        ws=socket.create_connection(("127.0.0.1",self.port),timeout=6);self.socket=ws
        key=base64.b64encode(os.urandom(16)).decode("ascii")
        ws.sendall((f"GET {dest.path} HTTP/1.1\r\nHost: 127.0.0.1:{self.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n").encode("ascii"))
        while b"\r\n\r\n" not in self.buffer:
            chunk=ws.recv(4096);assert chunk,"debugger handshake closed";self.buffer+=chunk;assert len(self.buffer)<65536
        response,self.buffer=self.buffer.split(b"\r\n\r\n",1)
        accept=base64.b64encode(hashlib.sha1((key+"258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode("ascii")).digest())
        assert b" 101 " in response.split(b"\r\n")[0] and accept in response
    def take(self,n):
        assert 0<=n<=1024*1024
        while len(self.buffer)<n:
            chunk=self.socket.recv(min(65536,n-len(self.buffer)));assert chunk,"WebView debug socket closed"
            self.buffer+=chunk
        data,self.buffer=self.buffer[:n],self.buffer[n:];return data
    def send(self,data,opcode=1):
        import struct
        mask=os.urandom(4);n=len(data);assert n<=65535
        size=bytes([128+n]) if n<126 else bytes([128+126])+struct.pack(">H",n)
        self.socket.sendall(bytes([128+opcode])+size+mask+bytes(v^mask[i%4] for i,v in enumerate(data)))
    def call(self,expression):
        reply=self.command("Runtime.evaluate",{"expression":expression,"returnByValue":True,"silent":True})
        assert "exceptionDetails" not in reply,"read-only WebView probe failed"
        return reply["result"].get("value")
    def command(self,method,params):
        import struct
        self.seq+=1
        self.send(json.dumps({"id":self.seq,"method":method,"params":params}).encode("utf8"))
        parts=b"";end=time.monotonic()+8
        while time.monotonic()<end:
            a,b=self.take(2);op=a&15;n=b&127
            assert (b&128)==0,"unexpected masked debugger server frame"
            if n==126:n=struct.unpack(">H",self.take(2))[0]
            elif n==127:n=struct.unpack(">Q",self.take(8))[0]
            data=self.take(n)
            if op==9:self.send(data,10);continue
            if op==8:raise RuntimeError("debugger closed")
            if op in (0,1):parts+=data;assert len(parts)<=1024*1024
            if not (a&128):continue
            if not parts:continue
            message=json.loads(parts);parts=b""
            if message.get("id")!=self.seq:
                # Exact localhost migration endpoints only, no storage of URL,
                # raw headers, nonce, POST data, resource body or other events.
                event=message.get("method")
                if event in ("Network.requestWillBeSent","Network.responseReceived"):
                    params=message.get("params",{})
                    obj=params.get("request",{}) if event=="Network.requestWillBeSent" else params.get("response",{})
                    u=urllib.parse.urlsplit(obj.get("url",""))
                    if u.scheme=="http" and u.netloc=="127.0.0.1:18790" and u.path in ("/api/migration/preview","/api/migration/apply","/api/migration/rollback"):
                        status=obj.get("status") if event=="Network.responseReceived" else None
                        self.migration_http.append({"action":u.path.rsplit("/",1)[1],"event":"response" if event=="Network.responseReceived" else "request","status":int(status) if isinstance(status,(int,float)) else None})
                        self.migration_http=self.migration_http[-30:]
                continue
            assert "error" not in message,"read-only WebView probe command failed"
            return message["result"]
        raise RuntimeError("read-only WebView query timeout")
    def rect(self,selector):
        # Return only geometric and interaction booleans, never page data or nonce.
        sel=json.dumps(selector)
        return self.call("(function(){const e=document.querySelector("+sel+");if(!e)return null;const r=e.getBoundingClientRect(),x=r.x+r.width/2,y=r.y+r.height/2,h=document.elementFromPoint(x,y);return {x,y,w:r.width,h:r.height,vw:innerWidth,vh:innerHeight,dpr:devicePixelRatio||1,hit:!!(h&&(h===e||e.contains(h))),enabled:!e.disabled};})()")
    def close(self):
        if self.socket:self.socket.close()
        run(["adb","forward","--remove",f"tcp:{self.port}"],10,False)

def same_search_frame(a,b,tolerance=2):
    keys=("searchRectX","searchRectY","searchRectW","searchRectH","searchSlotX","searchSlotY","searchSlotW","searchSlotH")
    return all(abs(a.get(k,-1)-b.get(k,-100))<=tolerance for k in keys)

def android_search_smoke(bundle,evidence,result,flush,shot,initial_ai_target):
    """Actual Android native WebView search, software keyboard + touch/scroll.
    CDP observes only known synthetic geometry; no JS clicks, text or route changes."""
    probe=DebugWebViewProbe(bundle)
    def snapshot():return probe.call(SEARCH_JS)
    def wait(pred,name,timeout=18):
        end=time.monotonic()+timeout;last={}
        while time.monotonic()<end:
            last=snapshot()
            if pred(last):
                result[name]=last;flush();return last
            time.sleep(.3)
        result[name+"_last_observation"]=last;flush()
        raise RuntimeError("native search condition not met: "+name)
    try:
        ai=probe.rect('[data-mtab="ai_short_drama"]')
        assert ai and ai["w"]>0 and ai["h"]>0
        offset=(initial_ai_target[0]-ai["x"]*ai["dpr"],initial_ai_target[1]-ai["y"]*ai["dpr"])
        def point(x,y,dpr):return int(offset[0]+x*dpr),int(offset[1]+y*dpr)
        def tap(selector):
            end=time.monotonic()+10
            while time.monotonic()<end:
                r=probe.rect(selector)
                if r and r["w"]>0 and r["h"]>0 and r["hit"] and r["enabled"]:
                    x,y=point(r["x"],r["y"],r["dpr"])
                    run(["adb","shell","input","tap",str(x),str(y)],10);return
                time.sleep(.3)
            raise RuntimeError("actual search control not hittable: "+selector)
        before=snapshot()
        tap("#openSearchBtn")
        wait(lambda x:x["searchVisible"],"native_search_open")
        tap("#searchInput")
        # Actual software IME evidence in the isolated Android emulator; a
        # hardware-key event alone is not sufficient to claim keyboard layout.
        def ime_shown():
            dump=run(["adb","shell","dumpsys","input_method"],9,False).stdout
            return bool(re.search(r"(?:mInputShown|mIsInputViewShown|isInputViewShown)=true",dump,re.I))
        end=time.monotonic()+12
        while time.monotonic()<end and not ime_shown():time.sleep(.3)
        assert ime_shown(),"actual Android software keyboard not shown"
        result["search_native_ime_shown"]=True;flush()
        baseline=wait(lambda x:x["searchVisible"] and x["searchFocused"] and not x["searchActive"] and x["searchContained"] and x["searchSlotH"]>0 and not x["searchOuterOverflow"],"native_search_recommendations")
        assert shot("search-native-idle")
        run(["adb","shell","input","text","Biro%sCI"],10)
        typed=wait(lambda x:x["searchExactQuery"] and x["searchActive"] and x["searchReady"] and x["searchOptions"]>=8 and x["searchFixtureFound"] and x["searchContained"] and not x["searchOuterOverflow"],"native_search_predictions")
        assert same_search_frame(baseline,typed),"typing resized original recommendation card/outer search frame"
        assert typed["searchListScroll"]>typed["searchListH"]+8,"synthetic native list did not genuinely overflow"
        assert shot("search-native-prediction")
        r=probe.rect("#searchSuggestList");assert r and r["w"]>0 and r["h"]>30 and r["hit"]
        p1=point(r["x"],r["y"]+r["h"]*.28,r["dpr"]);p2=point(r["x"],r["y"]-r["h"]*.28,r["dpr"])
        run(["adb","shell","input","swipe",str(p1[0]),str(p1[1]),str(p2[0]),str(p2[1]),"400"],12)
        scrolled=wait(lambda x:x["searchScrollTop"]>10,"native_search_inner_scroll")
        assert same_search_frame(typed,scrolled),"real prediction scrolling displaced outer card"
        # Real runner-emulator orientation request while search/predictions remain open.
        # Some IMEs use a smaller landscape visual viewport; validate actual visible bounds.
        rotated=False
        try:
            run(["adb","shell","cmd","window","user-rotation","lock","1"],12)
            rot=wait(lambda x:x["searchVisible"] and x["searchExactQuery"] and x["searchContained"] and x["searchVisibleViewportW"]>typed["searchVisibleViewportW"]+40,"native_search_landscape",15)
            assert rot["searchFingerprint"]==baseline["searchFingerprint"] and shot("search-native-landscape")
            rotated=True
        finally:
            run(["adb","shell","cmd","window","user-rotation","lock","0"],12,False)
            run(["adb","shell","cmd","window","user-rotation","free"],12,False)
        assert rotated
        wait(lambda x:x["searchVisible"] and x["searchExactQuery"] and x["searchContained"] and abs(x["searchVisibleViewportW"]-typed["searchVisibleViewportW"])<=2,"native_search_portrait_restored")
        tap("#clearSearchInputBtn")
        cleared=wait(lambda x:x["searchVisible"] and x["searchQueryLength"]==0 and not x["searchActive"] and x["searchContained"],"native_search_cancel_restore")
        assert cleared["searchFingerprint"]==baseline["searchFingerprint"] and same_search_frame(baseline,cleared),"cancel did not restore original recommendation snapshot/frame"
        assert shot("search-native-restored")
        # Close the actual modal, not merely its IME; verify restore before the
        # independent playback and SAF suites.
        tap("#closeSearchBtn")
        closed=wait(lambda x:not x["searchVisible"] and not x["searchFocused"],"native_search_closed")
        end=time.monotonic()+8
        while time.monotonic()<end and ime_shown():time.sleep(.25)
        assert not ime_shown(),"Android keyboard remained after closing search"
        restored=wait(lambda x:not x["searchVisible"] and not x["searchFocused"] and abs(x["searchVisibleViewportW"]-before["searchVisibleViewportW"])<=2 and x["searchVisibleViewportH"]>=before["searchVisibleViewportH"]-6,"native_search_keyboard_viewport_restored")
        result["native_search_actual_verified"]=True;flush()
    finally:
        probe.close()

def android_owned_playback(bundle,activity,evidence,result,flush,shot,initial_ai_target,logs):
    """Actual fresh emulator WebView playback of the one self-generated silent
    MP4. All app operations use ADB touch/OS lifecycle; CDP reads state only."""
    probe=None
    def save_state(name,value):
        result[name]={k:v for k,v in value.items() if k!="src"};flush()
    try:
        probe=DebugWebViewProbe(bundle)
        ai=probe.rect('[data-mtab="ai_short_drama"]')
        assert ai and ai["w"]>0 and ai["h"]>0
        offset=[initial_ai_target[0]-ai["x"]*ai["dpr"],initial_ai_target[1]-ai["y"]*ai["dpr"]]
        def point(x,y,dpr):return int(offset[0]+x*dpr),int(offset[1]+y*dpr)
        def tap(selector,wake=False,attempts=14):
            for i in range(attempts):
                r=probe.rect(selector)
                if r and r["hit"] and r["enabled"] and 0<=r["x"]<r["vw"] and 0<=r["y"]<r["vh"]:
                    x,y=point(r["x"],r["y"],r["dpr"])
                    run(["adb","shell","input","tap",str(x),str(y)],10);time.sleep(.5);return
                if wake and i in (2,7):
                    stage=probe.rect("#playerStage")
                    if stage and stage["w"]>0 and stage["h"]>0:
                        x,y=point(stage["x"]-stage["w"]*.30,stage["y"]-stage["h"]*.18,stage["dpr"])
                        run(["adb","shell","input","tap",str(x),str(y)],10)
                time.sleep(.35)
            raise RuntimeError("actual playback control not hittable: "+selector)
        def state():
            return probe.call(r"""(function(){
              const v=document.getElementById('cinemaVideo');if(!v)return {};
              const r=v.getBoundingClientRect(),stage=document.getElementById('playerStage'),sr=stage?.getBoundingClientRect();
              const q=v.getVideoPlaybackQuality?.(),src=v.currentSrc||'';
              let sourceOK=false;try{const u=new URL(src,location.href);sourceOK=u.origin===location.origin&&/^\/api\/media\/[0-9a-f]{64}(?:\/(?:remux|transcode))?$/.test(u.pathname);}catch{}
              return {ready:v.readyState,w:v.videoWidth,h:v.videoHeight,time:v.currentTime,paused:v.paused,src,sourceOK,
                decoded:q?.totalVideoFrames||v.webkitDecodedFrameCount||0,
                viewportW:innerWidth,viewportH:innerHeight,dpr:devicePixelRatio||1,
                videoRect:{x:r.x,y:r.y,w:r.width,h:r.height},objectFit:getComputedStyle(v).objectFit,
                stageRect:sr?{x:sr.x,y:sr.y,w:sr.width,h:sr.height}:null,
                brightness:Number(document.getElementById('moreBrightnessRange')?.value||100),
                playerOpen:!!document.getElementById('playerOverlay')&&!document.getElementById('playerOverlay').classList.contains('hidden'),
                pipSupported:window.__BIRO_PLATFORM_SNAPSHOT__?.pipSupported===true,
                pipActive:window.__BIRO_PLATFORM_SNAPSHOT__?.pipActive===true};
            })()""")
        def wait_state(pred,timeout=12):
            end=time.monotonic()+timeout;last={}
            while time.monotonic()<end:
                try:
                    last=state()
                    if pred(last):return last
                except Exception:pass
                time.sleep(.35)
            save_state("owned_last_wait_state",last);raise RuntimeError("owned playback wait condition not met")
        def frame_measurement():
            response=probe.command("Runtime.evaluate",{"expression":r"""(function(){
              const v=document.getElementById('cinemaVideo');if(!v)return {};
              return new Promise(resolve=>{
                let finished=false,count=0,last=-1,start=v.currentTime;
                const before=v.getVideoPlaybackQuality?.().totalVideoFrames||v.webkitDecodedFrameCount||0;
                const done=()=>{if(finished)return;finished=true;
                  resolve({rvfc:count,deltaFrames:(v.getVideoPlaybackQuality?.().totalVideoFrames||v.webkitDecodedFrameCount||0)-before,timeDelta:v.currentTime-start});};
                const tick=(now,m)=>{if(finished)return;if(m.mediaTime!==last){last=m.mediaTime;count++;}if(count>=4){setTimeout(done,450);return;}v.requestVideoFrameCallback(tick);};
                if(v.requestVideoFrameCallback)v.requestVideoFrameCallback(tick);
                setTimeout(done,2200);
              });
            })()""","awaitPromise":True,"returnByValue":True,"silent":True})
            assert "exceptionDetails" not in response
            return response["result"]["value"]
        def video_roi(st,patch=False):
            r=st["videoRect"];vw=st["w"];vh=st["h"];dpr=st["dpr"]
            if st.get("objectFit")=="fill":sx=r["w"]/vw;sy=r["h"]/vh
            else:
                scale=max(r["w"]/vw,r["h"]/vh) if st.get("objectFit")=="cover" else min(r["w"]/vw,r["h"]/vh)
                sx=sy=scale
            bx=r["x"]+(r["w"]-vw*sx)/2;by=r["y"]+(r["h"]-vh*sy)/2
            if patch: ax,ay,bxx,byy=216,66,248,98 # fixed inner gray patch 200..264 x 50..114
            else:ax,ay,bxx,byy=60,24,260,156 # moving actual image interior
            x1,y1=point(bx+ax*sx,by+ay*sy,dpr);x2,y2=point(bx+bxx*sx,by+byy*sy,dpr)
            return (x1,y1,x2,y2)
        def calibrate_rotated(st,stage):
            # An exact fullscreen viewport matching the physical screenshot
            # proves zero screen offset after native immersive rotation.
            metrics=result[stage+"_visual_metrics"]
            if abs(st["viewportW"]*st["dpr"]-metrics["width"])<=5 and abs(st["viewportH"]*st["dpr"]-metrics["height"])<=5:
                offset[:]=[0,0];return
            # Do not guess taps when device cutout/viewport coordinates differ.
            raise RuntimeError("rotated WebView viewport not exactly calibrated")
        result["owned_playback_stage"]="exact-card-touch";flush()
        card=result["synthetic_ai_card_id"]
        tap('article.poster-card[data-open-detail='+json.dumps(card)+']')
        result["owned_playback_stage"]="exact-detail-play-touch";flush()
        tap("#detailPlayPrimary")
        result["owned_playback_stage"]="actual-proxy-decoding";flush()
        loaded=wait_state(lambda x:x.get("ready",0)>=2 and x.get("w",0)>0 and x.get("sourceOK"))
        if loaded["paused"]:tap("#mCenterPlayBtn",True)
        playing=wait_state(lambda x:x.get("sourceOK") and not x.get("paused",True) and x.get("time",0)>.15)
        token=playing["src"]
        measured=frame_measurement();result["owned_actual_frame_measurement"]=measured;save_state("owned_playback_initial",playing)
        assert (measured["rvfc"]>=3 or measured["deltaFrames"]>=3) and measured["timeDelta"]>=.3,"actual decoded video frames/time not advancing"
        playing=state();assert shot("owned-playing")
        roi=png_metrics(evidence/"android-native-owned-playing.png",video_roi(playing))
        result["owned_playing_media_pixels"]=roi;flush()
        assert roi["central_unique_colors"]>=8 and roi["visibly_nonuniform"],"actual video pixels uniform/black"
        result["owned_actual_playback_verified"]=True;flush()
        # Compare a fixed grayscale patch on the exact same paused frame via
        # actual left-side touch brightness gesture, not JS style mutation.
        result["owned_playback_stage"]="actual-pause-gray-measurement";flush()
        tap("#mCenterPlayBtn",True)
        paused=wait_state(lambda x:x.get("paused") and x.get("src")==token)
        shot("owned-gray-before");before=png_metrics(evidence/"android-native-owned-gray-before.png",video_roi(paused,True))
        sr=paused["stageRect"];assert sr
        x1,y1=point(sr["x"]+sr["w"]*.14,sr["y"]+sr["h"]*.37,paused["dpr"])
        x2,y2=point(sr["x"]+sr["w"]*.14,sr["y"]+sr["h"]*.56,paused["dpr"])
        result["owned_playback_stage"]="actual-left-brightness-touch";flush()
        run(["adb","shell","input","swipe",str(x1),str(y1),str(x2),str(y2),"500"],10)
        dimmed=wait_state(lambda x:x.get("paused") and x.get("brightness",100)<paused["brightness"]-8)
        time.sleep(1);shot("owned-gray-after")
        after=png_metrics(evidence/"android-native-owned-gray-after.png",video_roi(dimmed,True))
        result["owned_brightness_gray_before"]=before["mean_rgb_luma"];result["owned_brightness_gray_after"]=after["mean_rgb_luma"]
        result["owned_brightness_state_before"]=paused["brightness"];result["owned_brightness_state_after"]=dimmed["brightness"]
        result["owned_brightness_same_paused_frame"]=abs(dimmed["time"]-paused["time"])<.15
        result["owned_brightness_verified"]=result["owned_brightness_same_paused_frame"] and after["mean_rgb_luma"]<before["mean_rgb_luma"]*.90
        flush()
        assert result["owned_brightness_verified"],"actual gray patch brightness did not follow real gesture"
        # Rotate real native Activity via existing quick fullscreen control.
        result["owned_playback_stage"]="native-rotation";flush()
        portrait=dimmed["viewportW"]<dimmed["viewportH"];tap("#mQuickFsBtn",True)
        rotated=wait_state(lambda x:(x.get("viewportW",0)<x.get("viewportH",0))!=portrait and x.get("src")==token)
        shot("owned-rotated");calibrate_rotated(rotated,"owned-rotated")
        result["owned_rotation_actual_visible_geometry"]=result["owned-rotated_visual_metrics"]["width"]>result["owned-rotated_visual_metrics"]["height"] if portrait else result["owned-rotated_visual_metrics"]["width"]<result["owned-rotated_visual_metrics"]["height"]
        result["owned_rotation_preserves_time_brightness"]=abs(rotated["time"]-dimmed["time"])<.35 and rotated["brightness"]==dimmed["brightness"]
        flush();assert result["owned_rotation_actual_visible_geometry"] and result["owned_rotation_preserves_time_brightness"]
        tap("#mQuickFsBtn",True)
        returned=wait_state(lambda x:(x.get("viewportW",0)<x.get("viewportH",0))==portrait and x.get("src")==token)
        shot("owned-rotation-return");calibrate_rotated(returned,"owned-rotation-return")
        tap("#mCenterPlayBtn",True)
        resumed=wait_state(lambda x:not x.get("paused",True) and x.get("src")==token and x.get("time",0)>dimmed["time"]+.4)
        result["owned_playback_resume_after_rotation"]=True;flush()
        result["owned_native_pip_supported"]=resumed.get("pipSupported",False)
        if result["owned_native_pip_supported"]:
            result["owned_playback_stage"]="actual-system-pip";flush()
            tap("#mPlayerPipBtn",True)
            pip=wait_state(lambda x:x.get("pipActive") and x.get("src")==token,10)
            activities=run(["adb","shell","dumpsys","activity","activities"],15).stdout
            lines=activities.splitlines()
            pinned_indexes=[i for i,line in enumerate(lines) if "pinned" in line.lower() and bundle in line]
            result["owned_native_pip_system_window"]=bool(pinned_indexes)
            shot("owned-pip")
            for i in pinned_indexes:
                block="\n".join(lines[i:i+18])
                matches=re.findall(r"(?:bounds|mBounds)=\[(\d+),(\d+)\]\[(\d+),(\d+)\]",block,re.I)
                if not matches:matches=re.findall(r"(?:bounds|mBounds)=Rect\((\d+),\s*(\d+)\s*-\s*(\d+),\s*(\d+)\)",block,re.I)
                if matches:
                    x0,y0,x1,y1=map(int,matches[0])
                    sw=result["owned-pip_visual_metrics"]["width"];sh=result["owned-pip_visual_metrics"]["height"]
                    if 0<=x0<x1<=sw and 0<=y0<y1<=sh and x1-x0>16 and y1-y0>16:
                        # Exclude system overlay borders; inspect actual pinned
                        # window interior when Android discloses its bounds.
                        roi=(x0+(x1-x0)//5,y0+(y1-y0)//5,x1-(x1-x0)//5,y1-(y1-y0)//5)
                        result["owned_native_pip_window_pixels"]=png_metrics(evidence/"android-native-owned-pip.png",roi)
                        break
            result["owned_native_pip_attachment_review_needed"]="owned_native_pip_window_pixels" not in result
            flush()
            next_pip=wait_state(lambda x:x.get("pipActive") and x.get("src")==token and x.get("time",0)>pip["time"]+.25,8)
            result["owned_native_pip_real_clock"]=True
            run(["adb","shell","am","start","-W","-n",activity],60)
            restored=wait_state(lambda x:not x.get("pipActive") and x.get("src")==token and x.get("time",0)>=next_pip["time"]-.4,15)
            shot("owned-pip-return");calibrate_rotated(restored,"owned-pip-return")
            result["owned_native_pip_restored"]=True
            result["owned_native_pip_verified"]=result["owned_native_pip_system_window"] and bool(result.get("owned_native_pip_window_pixels",{}).get("visibly_nonuniform")) and result["owned_native_pip_real_clock"]
            flush();assert result["owned_native_pip_verified"],"native PiP actual system/window/time evidence incomplete"
        else:result["owned_native_pip_skip_reason"]="native platform reports unsupported; no device claim"
        result["owned_playback_stage"]="actual-player-exit";flush()
        tap("#closePlayerBtn",True)
        wait_state(lambda x:not x.get("playerOpen"),10)
        result["owned_actual_player_exit"]=True;result["owned_playback_stage"]="complete";flush()
    finally:
        if probe:probe.close()

def android_migration_smoke(bundle,evidence,result,flush,shot,initial_ai_target,logs):
    """Real native SAF + user-confirmed import and rollback of an owned synthetic
    v1 JSON in disposable emulator storage. No actual user library/old app."""
    assert "migration-documents-installed" in logs(),"exact-origin native SAF bridge unavailable"
    result["migration_native_document_bridge"]=True
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
    for headers in ({"Content-Type":"application/json","Origin":"http://127.0.0.1:18790"},{"Content-Type":"application/json","Origin":"http://127.0.0.1:18790","X-Biro-Migration-Nonce":"A"*43}):
        req=urllib.request.Request("http://127.0.0.1:18790/api/migration/receipts",data=b"{}",headers=headers,method="POST")
        try:opener.open(req,timeout=5);raise AssertionError("unauthenticated migration unexpectedly available")
        except urllib.error.HTTPError as e:assert e.code==403
    result["migration_nonce_denies_missing_or_forged"]=True;flush()
    fav_id="vod:series:biro-ci-legacy-favorite"
    fake="CI_SYNTHETIC_PRIVATE_VALUE_NOT_TO_IMPORT"
    fixture={"app":"Biro","version":1,"favorites":[{"id":fav_id,"title":"Biro CI Synthetic Legacy Favorite","kind":"series","year":"2026"}],"continueWatching":[],"settings":{},"sync_config":{"password":fake}}
    def favorite_present():
        backup=json.loads(local_get("/api/user-state/export",10))["backup"]
        assert fake not in json.dumps(backup.get("sync_config",{})), "legacy private marker escaped migration"
        return any(x.get("id")==fav_id for x in backup.get("favorites",[]))
    assert not favorite_present(),"fixture favorite already present before preview"
    filename="Biro-CI-Legacy-Fixture.json"
    fixture_file=evidence/filename
    fixture_file.write_text(json.dumps(fixture),encoding="utf8")
    try:
        run(["adb","shell","mkdir","-p","/sdcard/Download"],10)
        run(["adb","push",str(fixture_file),"/sdcard/Download/"+filename],20)
    finally:fixture_file.unlink(missing_ok=True)
    probe=None
    try:
        probe=DebugWebViewProbe(bundle)
        # Observe only exact local migration request path and status in memory.
        # No request/response body, header, nonce or other page data persisted.
        probe.command("Network.enable",{"maxPostDataSize":0})
        ai=probe.rect('[data-mtab="ai_short_drama"]')
        assert ai and ai["w"]>0 and ai["h"]>0
        offset=(initial_ai_target[0]-ai["x"]*ai["dpr"],initial_ai_target[1]-ai["y"]*ai["dpr"])
        def display_point(x,y,dpr):
            return int(offset[0]+x*dpr),int(offset[1]+y*dpr)
        def tap(selector,attempts=11):
            for _ in range(attempts):
                r=probe.rect(selector)
                if not r or r["w"]<=0 or r["h"]<=0:time.sleep(.4);continue
                if r["hit"] and r["enabled"] and 0<=r["x"]<r["vw"] and 0<=r["y"]<r["vh"]:
                    x,y=display_point(r["x"],r["y"],r["dpr"]);run(["adb","shell","input","tap",str(x),str(y)],10);time.sleep(.5);return
                if not r["enabled"]:time.sleep(.5);continue
                # Physical scroll only: vertically for ordinary panels, horizontally
                # for the existing settings tab strip; never JS scroll/click.
                if r["x"]>=r["vw"] or r["x"]<0:
                    y=max(10,min(r["vh"]-10,r["y"]));a,b=(r["vw"]*.8,r["vw"]*.25) if r["x"]>=r["vw"] else (r["vw"]*.25,r["vw"]*.8)
                    p1,p2=display_point(a,y,r["dpr"]),display_point(b,y,r["dpr"])
                elif r["y"]>=r["vh"] or r["y"]<0:
                    a,b=(r["vh"]*.72,r["vh"]*.27) if r["y"]>=r["vh"] else (r["vh"]*.27,r["vh"]*.72)
                    p1,p2=display_point(r["vw"]*.5,a,r["dpr"]),display_point(r["vw"]*.5,b,r["dpr"])
                else:time.sleep(.5);continue
                run(["adb","shell","input","swipe",str(p1[0]),str(p1[1]),str(p2[0]),str(p2[1]),"350"],10);time.sleep(.4)
            raise RuntimeError("actual on-screen migration target unavailable: "+selector)
        def xml_tap(labels,attempts=5):
            remote="/data/local/tmp/biro-ci-migration-window.xml"
            for _ in range(attempts):
                q=run(["adb","shell","uiautomator","dump",remote],25,False)
                if q.returncode:continue
                raw=run(["adb","shell","cat",remote],10,False)
                if raw.returncode:continue
                try:nodes=list(ET.fromstring(raw.stdout).iter("node"))
                except ET.ParseError:continue
                for node in nodes:
                    label=(node.get("text","")+" "+node.get("content-desc","")+" "+node.get("resource-id","")).strip()
                    if not any(word.lower() in label.lower() for word in labels):continue
                    c=re.findall(r"\d+",node.get("bounds",""))
                    if len(c)==4:
                        x1,y1,x2,y2=map(int,c)
                        if x2>x1 and y2>y1:
                            run(["adb","shell","input","tap",str((x1+x2)//2),str((y1+y2)//2)],10);time.sleep(.5);return True
                time.sleep(.4)
            return False
        def state():
            # Return only controlled stage/booleans/status from exact migration
            # UI and same-origin resource timing. Never raw document, nonce,
            # response body, headers or user-visible arbitrary text.
            return probe.call(r"""(function(){
              const panel=document.getElementById('parallelMigrationPanel');
              if(!panel)return {stage:'missing'};
              const text=panel.querySelector('[data-migration-status]')?.textContent||'';
              const stages={idle:'等待选择旧版备份',picking:'等待 Android 文件选择器',selected:'文件已选，等待预览',previewing:'正在本机核对格式及脱敏范围',preview:'预览完成',applying:'正在原子导入',complete:'导入结果已确认',error:'文件未导入'};
              const stage=Object.entries(stages).find(([,prefix])=>text.startsWith(prefix))?.[0]||'unknown';
              const requestCounts={preview:0,apply:0,rollback:0};const http={preview:[],apply:[],rollback:[]};
              for(const item of performance.getEntriesByType('resource')){
                let p;try{const u=new URL(item.name,location.origin);if(u.origin!==location.origin)continue;p=u.pathname;}catch{continue;}
                const key=p.startsWith('/api/migration/')?p.slice('/api/migration/'.length):'';
                if(!Object.hasOwn(requestCounts,key))continue;
                requestCounts[key]++;const status=Number(item.responseStatus||0);if(Number.isInteger(status)&&status>=100&&status<=599)http[key].push(status);
              }
              const btn=k=>panel.querySelector('[data-migration="'+k+'"]');
              return {stage,previewEnabled:!!btn('preview')&&!btn('preview').disabled,applyEnabled:!!btn('apply')&&!btn('apply').disabled,
                previewReportedError:stage==='selected'&&text.includes('文件或格式无效'),nativeBridge:!!window.BiroMigrationDocs?.postMessage,
                nonceShape:/^[A-Za-z0-9_-]{43,128}$/.test(window.__BIRO_NATIVE__?.migrationNonce||''),exactOrigin:location.origin==='http://127.0.0.1:18790',
                requestCounts,http};
            })()""")
        def active_docs():
            rows=run(["adb","shell","dumpsys","activity","activities"],15).stdout.splitlines()
            top=" ".join(x for x in rows if "ResumedActivity" in x or "topResumedActivity" in x).lower()
            wins=run(["adb","shell","dumpsys","window","windows"],15).stdout.splitlines()
            focus=" ".join(x for x in wins if "mCurrentFocus" in x).lower()
            return "documentsui" in top and "documentsui" in focus
        def stable_docs():
            deadline=time.monotonic()+16;consecutive=0
            while time.monotonic()<deadline:
                consecutive=consecutive+1 if active_docs() else 0
                if consecutive>=2:
                    # A real DocumentsUI accessibility tree confirms its window
                    # actually replaced the app, not just the activity transition.
                    remote="/data/local/tmp/biro-ci-picker-stable.xml"
                    dump=run(["adb","shell","uiautomator","dump",remote],25,False)
                    if dump.returncode==0:
                        raw=run(["adb","shell","cat",remote],10,False)
                        try:
                            if raw.returncode==0 and any("documentsui" in (x.get("package") or "").lower() for x in ET.fromstring(raw.stdout).iter("node")):return True
                        except ET.ParseError:pass
                time.sleep(.4)
            return False
        tap('[data-mtab="profile"]');tap("#profOpenSettingsBtn");tap('[data-set-tab="system"]')
        result["migration_before_pick"]=state();flush()
        assert result["migration_before_pick"].get("nativeBridge") and result["migration_before_pick"].get("nonceShape") and result["migration_before_pick"].get("exactOrigin"),"migration exact native origin/bootstrap unavailable"
        tap('[data-migration="pick"]')
        assert stable_docs(),"real Android SAF picker not stably in foreground and accessible"
        result["migration_native_saf_picker_open"]=True;result["migration_picker_stable_window"]=True
        assert shot("migration-picker"),"actual picker screenshot blank";flush()
        if not xml_tap([filename],2):
            # DocumentsUI Recent may not yet index a freshly pushed file.
            xml_tap(["show roots","open navigation drawer","显示根目录","打开导航抽屉"],2)
            assert xml_tap(["Downloads","下载"],3),"native Downloads folder not accessible"
            assert xml_tap([filename],4),"native synthetic backup file not selected"
        result["migration_native_filename_tap"]=True;flush()
        # Prove the selection actually returned to the app and native file
        # reading/reply succeeded. No inference merely from tapping a filename.
        end=time.monotonic()+12
        while time.monotonic()<end:
            if not active_docs():
                try:result["migration_after_pick"]=state()
                except Exception:time.sleep(.3);continue
                if result["migration_after_pick"].get("stage")=="selected" and result["migration_after_pick"].get("previewEnabled"):break
            time.sleep(.3)
        else:
            try:shot("migration-selection-failed")
            except Exception:pass
            flush();raise RuntimeError("actual SAF selection/bridge reply did not enable preview")
        result["migration_native_uri_returned"]="BIRO_MIGRATION_URI_RETURNED" in logs()
        result["migration_native_read_ok"]="BIRO_MIGRATION_READ_OK" in logs()
        result["migration_native_reply_ok"]="BIRO_MIGRATION_REPLY_OK" in logs()
        flush();assert result["migration_native_uri_returned"] and result["migration_native_read_ok"] and result["migration_native_reply_ok"],"native result/URI read/reply markers not verified"
        tap('[data-migration="preview"]')
        result["migration_actual_preview_tap"]=True;flush()
        end=time.monotonic()+12
        while time.monotonic()<end:
            result["migration_preview_state"]=state()
            result["migration_preview_trusted_tap_event"]="BIRO_MIGRATION_JS_PREVIEW_TAP" in logs()
            result["migration_local_http_events"]=list(probe.migration_http);flush()
            if result["migration_preview_state"].get("stage")=="preview" and result["migration_preview_state"].get("applyEnabled"):break
            if result["migration_preview_state"].get("stage")=="selected" and result["migration_preview_state"].get("previewReportedError"):break
            time.sleep(.3)
        if not result["migration_preview_state"].get("applyEnabled") or not result["migration_preview_trusted_tap_event"]:
            try:shot("migration-preview-failed")
            except Exception:pass
            result["migration_preview_native_diagnostic_markers"]=[x for x in logs().splitlines() if "BIRO_MIGRATION_" in x][-30:]
            flush();raise RuntimeError("actual native-selected backup preview did not complete (see controlled stage/request/status evidence)")
        assert not favorite_present(),"migration preview wrote the library"
        result["migration_native_preview_no_write"]=True;shot("migration-preview");flush()
        tap('[data-migration="apply"]')
        assert xml_tap(["确定","确认","OK","android:id/button1"],3),"actual explicit migration confirmation dialog unavailable"
        end=time.monotonic()+12
        while time.monotonic()<end and not favorite_present():time.sleep(.4)
        assert favorite_present(),"actual native migration did not import synthetic favorite"
        result["migration_native_import_verified"]=True;shot("migration-import");flush()
        tap('[data-migration="receipts"]')
        tap('[data-migration-receipt-list] button')
        assert xml_tap(["确定","确认","OK","android:id/button1"],3),"actual explicit rollback dialog unavailable"
        end=time.monotonic()+12
        while time.monotonic()<end and favorite_present():time.sleep(.4)
        assert not favorite_present(),"actual native rollback did not restore synthetic library"
        result["migration_native_rollback_verified"]=True;shot("migration-rollback");flush()
    finally:
        if probe:probe.close()
        run(["adb","shell","rm","-f","/sdcard/Download/"+filename],10,False)

def android(apk:pathlib.Path,evidence:pathlib.Path):
    global CORE_PORT
    CORE_PORT=18790
    bundle="io.biro.cinema.mobile"
    activity=bundle+"/io.biro.cinema.MainActivity"
    evidence.mkdir(parents=True,exist_ok=True)
    result={"application_id":bundle,"new_parallel_channel":"android-mobile-v2","backend_port":CORE_PORT,"native_backend":False,"foreground":False,"startup_dom_ready":False,"startup_visual_ready":False,"ai_tab_tapped":False,"ai_view_confirmed":False,"native_background_resume":False,"actual_media_playback":False,"real_device":False,"abi":"x86_64 emulator smoke only"}
    def flush():
        (evidence/"android-native-smoke.json").write_text(json.dumps(result,indent=2),encoding="utf-8")
    def logs():
        return run(["adb","logcat","-d","-s","BiroStartup:D","*:S"],15,False).stdout
    def marker(value,timeout=25):
        deadline=time.monotonic()+timeout
        while time.monotonic()<deadline:
            if value in logs():return True
            time.sleep(.4)
        return False
    def foreground():
        rows=run(["adb","shell","dumpsys","activity","activities"],15).stdout.splitlines()
        return bundle in "\n".join(x for x in rows if "ResumedActivity" in x or "topResumedActivity" in x)
    def shot(stage):
        path=evidence/f"android-native-{stage}.png"
        with path.open("wb") as fp:subprocess.run(["adb","exec-out","screencap","-p"],check=True,timeout=30,stdout=fp,stderr=subprocess.DEVNULL)
        result[stage+"_visual_metrics"]=png_metrics(path);flush()
        return result[stage+"_visual_metrics"]["visibly_nonuniform"]
    def coords():
        # Debug-only native coordinates computed from exact-origin web shell.
        # No synthetic JS click or tab-state mutation.
        matches=re.findall(r"BIRO_STARTUP_AI_TAP_TARGET x=(\d+) y=(\d+)",logs())
        if matches:return tuple(map(int,matches[-1]))
        remote="/data/local/tmp/biro-ci-window.xml"
        for _ in range(2):
            dumped=run(["adb","shell","uiautomator","dump",remote],25,False)
            if dumped.returncode:continue
            read=run(["adb","shell","cat",remote],10,False)
            if read.returncode:continue
            try:nodes=list(ET.fromstring(read.stdout).iter("node"))
            except ET.ParseError:continue
            result["native_hierarchy_webview"]=any(x.get("class")=="android.webkit.WebView" or x.get("package")==bundle for x in nodes)
            for node in nodes:
                label=(node.get("text","")+" "+node.get("content-desc","")).replace(" ","")
                if "AI短剧" not in label:continue
                c=re.findall(r"\d+",node.get("bounds",""))
                if len(c)==4:
                    x1,y1,x2,y2=map(int,c)
                    if x2>x1 and y2>y1:return ((x1+x2)//2,(y1+y2)//2)
        return None
    flush()
    try:
        run(["adb","install","-t",str(apk)],120);result["apk_install"]=True;flush()
        assert run(["adb","shell","pm","path",bundle]).stdout.startswith("package:"),"wrong installed application ID"
        run(["adb","reverse",f"tcp:{FIXTURE_PORT}",f"tcp:{FIXTURE_PORT}"])
        run(["adb","forward",f"tcp:{CORE_PORT}",f"tcp:{CORE_PORT}"])
        run(["adb","shell","settings","put","secure","show_ime_with_hard_keyboard","1"],10)
        run(["adb","shell","cmd","connectivity","airplane-mode","enable"])
        run(["adb","shell","svc","wifi","disable"]);run(["adb","shell","svc","data","disable"])
        assert run(["adb","shell","settings","get","global","airplane_mode_on"]).stdout.strip()=="1"
        db=evidence/"seed-fixture.sqlite";seed(db)
        try:
            run(["adb","shell","run-as",bundle,"mkdir","-p","files/biro_data"])
            with db.open("rb") as fp:subprocess.run(["adb","shell","-T",f"run-as {bundle} sh -c 'cat > files/biro_data/cinema.db'"],stdin=fp,check=True,timeout=30)
        finally:db.unlink(missing_ok=True)
        run(["adb","logcat","-c"],15)
        boot=run(["adb","shell","am","start","-W","-n",activity],60)
        assert "Status: ok" in boot.stdout and "Error" not in boot.stdout
        result["actual_native_activity_started"]=True;flush()
        result.update(core_probe());flush()
        result["foreground"]=foreground();assert result["foreground"],"native Activity not foreground"
        result["startup_dom_ready"]=marker("BIRO_STARTUP_DOM_READY",30);flush()
        result["startup_visual_ready"]=marker("BIRO_STARTUP_VISUAL_READY",15);flush()
        visual=shot("start")
        assert result["startup_dom_ready"] and result["startup_visual_ready"] and visual,"actual native UI startup/visibility gate failed"
        target=coords();assert target,"no verified native AI navigation target (no guessed tap)"
        w=result["start_visual_metrics"]["width"];h=result["start_visual_metrics"]["height"]
        assert 0<=target[0]<w and 0<=target[1]<h,"tap outside actual device screenshot"
        run(["adb","shell","input","tap",str(target[0]),str(target[1])])
        result["ai_tab_tapped"]=True;flush()
        result["real_ai_tap_event"]=marker("BIRO_STARTUP_JS_AI_TAP",8);flush()
        result["ai_view_confirmed"]=marker("BIRO_STARTUP_JS_AI_VIEW",12);flush()
        ai_visible=shot("ai-tab")
        assert result["real_ai_tap_event"] and result["ai_view_confirmed"] and ai_visible,"real AI tab interaction failed"
        # The previous screenshot proved the selected tab and loading skeleton,
        # not that the synthetic resource card had actually rendered. Verify
        # native DOM fixture text / visible card and absence of loading skeleton.
        ai_probe=None;result["native_ai_fixture_card_rendered"]=False
        try:
            ai_probe=DebugWebViewProbe(bundle)
            end=time.monotonic()+20
            while time.monotonic()<end:
                query="(function(){const main=document.getElementById('appMain');if(!main)return {};const t="+json.dumps(TITLE)+";const shown=e=>{const r=e.getBoundingClientRect(),s=getComputedStyle(e);return r.width>0&&r.height>0&&s.display!=='none'&&s.visibility!=='hidden';};const cards=[...main.querySelectorAll('.poster-card[data-open-detail]')];const exact=cards.find(c=>shown(c)&&c.querySelector('.poster-title')?.textContent===t);return {fixtureCard:!!exact,visibleCards:cards.filter(shown).length,visibleSkeletons:[...main.querySelectorAll('.skel-poster-card')].filter(shown).length};})()"
                result["native_ai_render_state"]=ai_probe.call(query);flush()
                if result["native_ai_render_state"].get("fixtureCard") and result["native_ai_render_state"].get("visibleSkeletons")==0:
                    result["native_ai_fixture_card_rendered"]=shot("ai-content");break
                time.sleep(.4)
            if not result["native_ai_fixture_card_rendered"]:shot("ai-content-unverified")
        except Exception as exc:result["native_ai_render_failure_type"]=type(exc).__name__
        finally:
            if ai_probe:ai_probe.close()
            flush()
        search_error=None
        try:android_search_smoke(bundle,evidence,result,flush,shot,target)
        except Exception as exc:
            search_error=exc;result["native_search_failure_type"]=type(exc).__name__;flush()
            # Independent later suites restore the actual Android route. Do not
            # claim a modal/IME/bridge failure passed or skip playback/SAF.
            for _ in range(3):
                run(["adb","shell","input","keyevent","KEYCODE_BACK"],10,False);time.sleep(.35)
            if not foreground():
                run(["adb","shell","am","start","-W","-n",activity],60)
            restored_target=coords()
            if restored_target is not None:
                target=restored_target
                run(["adb","shell","input","tap",str(target[0]),str(target[1])],10,False)
                time.sleep(.6)
        playback_error=None
        try:android_owned_playback(bundle,activity,evidence,result,flush,shot,target,logs)
        except Exception as exc:
            playback_error=exc;result["owned_playback_failure_type"]=type(exc).__name__;flush()
        # Actual back/launcher UI restores the catalog even after a player test
        # failure. Do not let a media gate silently skip native SAF/lifecycle.
        nav_probe=None
        try:
            if not foreground():
                run(["adb","shell","am","start","-W","-n",activity],60);wait_core()
            nav_probe=DebugWebViewProbe(bundle)
            for _ in range(4):
                r=nav_probe.rect('[data-mtab="ai_short_drama"]')
                if r and r["hit"] and r["w"]>0 and r["h"]>0:break
                run(["adb","shell","input","keyevent","KEYCODE_BACK"],10);time.sleep(.5)
            else:raise RuntimeError("restore catalog after owned playback unavailable")
            refreshed_target=coords()
            if refreshed_target is not None:target=refreshed_target
            result["owned_playback_returned_to_catalog"]=True;flush()
        except Exception as exc:
            result["owned_playback_catalog_restore_error"]=type(exc).__name__;flush()
        finally:
            if nav_probe:nav_probe.close()
        migration_error=None
        try:android_migration_smoke(bundle,evidence,result,flush,shot,target,logs)
        except Exception as exc:
            migration_error=exc;result["migration_gate_failure_type"]=type(exc).__name__;flush()
            # Independently verify the actual app resumes/backgrounds even when
            # SAF selection/preview/import fails. No fake success or DB mutation.
            if not foreground():
                run(["adb","shell","am","start","-W","-n",activity],60);wait_core()
            assert foreground(),"cannot restore actual Activity to verify independent lifecycle"
        run(["adb","shell","input","keyevent","KEYCODE_HOME"]);time.sleep(1)
        result["home_background_verified"]=not foreground();flush()
        assert result["home_background_verified"],"actual Activity did not leave foreground"
        run(["adb","shell","am","start","-W","-n",activity],60);wait_core()
        result["foreground_after_resume"]=foreground()
        result["native_background_resume"]=result["foreground_after_resume"] and shot("resume")
        assert result["native_background_resume"],"actual native background/resume visual gate failed"
        flush()
        if migration_error is not None:raise RuntimeError("native migration gate failed; separate lifecycle gate recorded") from migration_error
        if playback_error is not None:raise RuntimeError("owned native playback gate failed; separate migration/lifecycle recorded") from playback_error
        if search_error is not None:raise RuntimeError("native search gate failed; other gates independently recorded") from search_error
        assert result["native_ai_fixture_card_rendered"],"actual native AI resource card/skeleton completion not verified"
        result["all_native_ui_gates_passed"]=True
    except Exception as exc:
        result["failure_type"]=type(exc).__name__
        result["failure_phase"]=[k for k,v in result.items() if isinstance(v,bool) and v]
        raise
    finally:
        # Only controlled startup markers; no arbitrary URLs, data, nonce, logcat or SQLite upload.
        try:
            safe=[]
            for line in logs().splitlines():
                if re.search(r"BIRO_(?:STARTUP|MIGRATION)_[A-Z_]+(?: x=\d+ y=\d+)?|page-finished|page-commit-visible|document-start|dom-ready-timeout|embedded-bound-fixed-origin|main-frame-network-error|renderer",line):
                    safe.append(line[:240])
            result["startup_controlled_markers"]=safe[-100:]
        except Exception:pass
        flush()
def find_owned_attachment(directory,marker):
    for path in directory.rglob("*.png"):
        if marker.lower() in path.name.lower():return path
    def visit(value):
        if isinstance(value,dict):
            filenames=[v for k,v in value.items() if isinstance(v,str) and k in ("exportedFileName","filename","fileName","path")]
            names=[v for k,v in value.items() if isinstance(v,str) and ("name" in k.lower() or "identifier" in k.lower())]
            if any(marker.lower() in x.lower() for x in names):
                for name in filenames:
                    p=directory/name
                    if p.is_file() and p.suffix.lower()==".png" and directory.resolve() in p.resolve().parents:return p
            for x in value.values():
                hit=visit(x)
                if hit:return hit
        elif isinstance(value,list):
            for x in value:
                hit=visit(x)
                if hit:return hit
        return None
    for manifest in directory.rglob("*.json"):
        try:
            hit=visit(json.loads(manifest.read_text("utf8")))
            if hit:return hit
        except Exception:pass
    return None

def ios_search_evidence(family,attachments):
    kind="ipados" if family=="iPad" else "ios"
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(f"http://127.0.0.1:{FIXTURE_PORT}/ci-video-summary?kind={kind}",timeout=6) as response:
        rows=json.loads(response.read())["rows"]
    # Match in temporal order, including original fingerprint and valid
    # visual viewport. The XCTest independently asserts real software IME.
    baseline=[(i,r) for i,r in enumerate(rows) if r["searchVisible"] and r["searchFocused"] and not r["searchActive"] and not r["searchQueryLength"] and r["searchSlotH"]>0 and r["searchContained"] and not r["searchOuterOverflow"]]
    pred=[(i,r) for i,r in enumerate(rows) if r["searchExactQuery"] and r["searchActive"] and r["searchReady"] and r["searchFixtureFound"] and r["searchOptions"]>=8 and r["searchContained"] and not r["searchOuterOverflow"] and r["searchListScroll"]>r["searchListH"]+8]
    match=None
    for i,a in baseline:
        for j,b in pred:
            if j<=i or not same_search_frame(a,b):continue
            moved=next(((k,c) for k,c in pred if k>j and c["searchScrollTop"]>10 and same_search_frame(b,c)),None)
            if not moved:continue
            k,c=moved
            cleared=next(((n,d) for n,d in baseline if n>k and d["searchFingerprint"]==a["searchFingerprint"] and same_search_frame(a,d)),None)
            if cleared and any(not r["searchVisible"] and not r["searchFocused"] for r in rows[cleared[0]+1:]):
                match=(a,b,c,cleared[1]);break
        if match:break
    screenshots={}
    for stage in ("search-native-idle","search-native-prediction","search-native-scrolled","search-native-restored","search-native-closed"):
        path=find_owned_attachment(attachments,stage)
        if path:screenshots[stage]=png_metrics(path)
    images=all(stage in screenshots and screenshots[stage]["visibly_nonuniform"] for stage in ("search-native-idle","search-native-prediction","search-native-scrolled","search-native-restored","search-native-closed"))
    # The actual iPad app allows orientation changes in this view; the iPhone
    # production non-player portrait policy is not bypassed or misrepresented.
    ipad_rotation=(family!="iPad" or (any(r["searchVisible"] and r["searchActive"] and r["searchContained"] and r["viewportW"]>r["viewportH"] for r in rows) and bool(find_owned_attachment(attachments,"search-native-ipad-rotated"))))
    result={"idle_observations":len(baseline),"prediction_observations":len(pred),"fixed_snapshot_scroll_restore":bool(match),"nonblank_actual_attachments":images,"actual_ipad_search_rotation":ipad_rotation,"screenshots":screenshots}
    if match:result["numeric_geometry"]=[{k:r[k] for k in SEARCH_METRIC_KEYS} for r in match]
    result["verified"]=bool(match and images and ipad_rotation)
    return result

def ios_owned_media_evidence(family,attachments,row):
    kind="ipados" if family=="iPad" else "ios"
    open_local=urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with open_local.open(f"http://127.0.0.1:{FIXTURE_PORT}/ci-video-summary?kind={kind}",timeout=5) as r:
        rows=json.loads(r.read())["rows"]
    video=[x for x in rows if x["srcOK"] and x["player"] and x["ready"]>=2 and x["videoW"]>0 and x["videoH"]>0]
    playing=[x for x in video if not x["paused"]]
    opened=bool(video);frames=max((max(x["frames"],x["decoded"]) for x in video),default=0)
    elapsed=max((x["time"] for x in playing),default=0)-min((x["time"] for x in playing),default=0)
    result={"telemetry_sample_count":len(rows),"actual_owned_proxy_video":opened,"video_dimensions":sorted({f"{int(x['videoW'])}x{int(x['videoH'])}" for x in video}),
      "max_observed_decoded_or_presented_frames":frames,"actual_playing_clock_range":round(elapsed,3),"frames_clock_verified":frames>=3 and elapsed>=.5}
    paused=[x for x in video if x["paused"]]
    pair=None
    for x in paused:
        for y in paused:
            if y["seq"]>x["seq"] and y["brightness"]<x["brightness"]-8 and abs(y["time"]-x["time"])<.15 and y["viewportW"]==x["viewportW"] and y["viewportH"]==x["viewportH"]:
                pair=(x,y);break
        if pair:break
    result["actual_brightness_state_same_frame"]=bool(pair)
    def roi(path,metric,whole=False):
        screen=png_metrics(path);sx=screen["width"]/metric["viewportW"];sy=screen["height"]/metric["viewportH"]
        # Validate actual screenshot and viewport aspect within small safe-area
        # rounding. Do not infer pixels from a different viewport/orientation.
        assert abs(sx-sy)/max(sx,sy) < .03,"attachment viewport geometry mismatch"
        if whole:
            px=metric["grayW"]/32;py=metric["grayH"]/32
            ox=metric["grayX"]-216*px;oy=metric["grayY"]-66*py
            bounds=(int((ox+60*px)*sx),int((oy+24*py)*sy),int((ox+260*px)*sx),int((oy+156*py)*sy))
        else:bounds=(int(metric["grayX"]*sx),int(metric["grayY"]*sy),int((metric["grayX"]+metric["grayW"])*sx),int((metric["grayY"]+metric["grayH"])*sy))
        return png_metrics(path,bounds)
    # Every actual screenshot is independently decoded and matched to the
    # corresponding known synthetic video/viewport; no generic fabricated pass.
    shot=find_owned_attachment(attachments,"owned-playing")
    result["owned_playing_attachment"]=bool(shot)
    if shot:
        for x in playing:
            try:
                m=roi(shot,x,True);result["owned_playing_pixels"]=m
                if m["central_unique_colors"]>=8 and m["visibly_nonuniform"]:break
            except Exception:continue
    result["actual_nonblack_video_pixels"]=bool(result.get("owned_playing_pixels",{}).get("visibly_nonuniform") and result.get("owned_playing_pixels",{}).get("central_unique_colors",0)>=8)
    before=find_owned_attachment(attachments,"owned-gray-before");after=find_owned_attachment(attachments,"owned-gray-after")
    if pair and before and after:
        try:
            a,b=roi(before,pair[0]),roi(after,pair[1])
            result.update(gray_before_luma=a["mean_rgb_luma"],gray_after_luma=b["mean_rgb_luma"],gray_pixel_brightness_verified=b["mean_rgb_luma"]<a["mean_rgb_luma"]*.9)
        except Exception:result["gray_pixel_brightness_verified"]=False
    rotate=find_owned_attachment(attachments,"owned-rotated");returned=find_owned_attachment(attachments,"owned-rotation-return")
    if rotate and returned:
        a,b=png_metrics(rotate),png_metrics(returned)
        actual_screen_swap=(a["width"]>a["height"])!=(b["width"]>b["height"])
        same_time_different_orientation=any(abs(x["time"]-y["time"])<.35 and x["brightness"]==y["brightness"] and (x["viewportW"]>x["viewportH"])!=(y["viewportW"]>y["viewportH"]) for x in paused for y in paused)
        result["rotation_visual_and_time_brightness_verified"]=actual_screen_swap and same_time_different_orientation
    result["actual_resumed_after_pause"]=bool(pair and any(x["seq"]>pair[1]["seq"] and x["time"]>pair[1]["time"]+.35 for x in playing))
    exit_shot=find_owned_attachment(attachments,"owned-player-exited")
    result["actual_exit_observed"]=bool(exit_shot and video and any(x["seq"]>video[-1]["seq"] and x["player"]==0 for x in rows))
    result["native_pip_supported_observed"]=any(x["pipSupported"] for x in video)
    pip_samples=[x for x in video if x["pip"]]
    if result["native_pip_supported_observed"]:
        pip_shot=find_owned_attachment(attachments,"owned-pip-system-screen")
        restored=bool(pip_samples and any(x["seq"]>pip_samples[-1]["seq"] and not x["pip"] and x["time"]>pip_samples[-1]["time"]+.1 for x in video))
        result["native_pip_actual_active_observed"]=bool(pip_samples)
        result["native_pip_actual_system_attachment"]=bool(pip_shot)
        result["native_pip_handoff_clock_verified"]=restored
        result["native_pip_verified"]=bool(pip_samples and pip_shot and restored)
    else:result["native_pip_skip_reason"]="actual simulator reports native PiP unsupported; device capability not claimed"
    result["verified"]=all(result.get(key,False) for key in ("frames_clock_verified","actual_nonblack_video_pixels","actual_brightness_state_same_frame","gray_pixel_brightness_verified","rotation_visual_and_time_brightness_verified","actual_resumed_after_pause","actual_exit_observed")) and (not result["native_pip_supported_observed"] or result.get("native_pip_verified",False))
    return result

def ios(app:pathlib.Path,evidence:pathlib.Path,ui_derived:pathlib.Path|None=None):
    evidence.mkdir(parents=True,exist_ok=True);app=app.resolve()
    info=plistlib.loads((app/"Info.plist").read_bytes());assert info["CFBundleIdentifier"]==BUNDLE and set(info["UIDeviceFamily"])=={1,2}
    swift=run(["swift","--version"]).stdout.splitlines()[0];xcode=run(["xcodebuild","-version"]).stdout.splitlines()
    native_source=(ROOT/"mobile/ios/BiroApp/LiquidGlass.swift").read_text("utf-8")
    root_source=(ROOT/"mobile/ios/BiroApp/BiroApp.swift").read_text("utf-8")
    source_guard=all(marker in native_source for marker in ("#if compiler(>=6.2)","#available(iOS 26.0, *)",".glassEffect(","GlassEffectContainer(")) and all(marker in root_source for marker in ("BiroLiquidGlassTabBar(","BiroIpadLiquidGlassNavPill("))
    assert source_guard,"Official native SwiftUI glass source guard/path missing"
    binary=app/info["CFBundleExecutable"]
    import platform
    runner_arch=platform.machine().lower()
    assert runner_arch in ("arm64","x86_64"),"unsupported actual macOS runner architecture"
    architecture=run(["file",str(binary)]).stdout
    assert runner_arch in architecture.lower(),"simulator binary architecture does not match actual runner"
    nm=run(["xcrun","nm","-u",str(binary)],60,False)
    demangled=subprocess.run(["xcrun","swift-demangle","--compact"],input=nm.stdout,text=True,capture_output=True,timeout=60)
    glass_symbols=sorted(set(x.strip() for x in (nm.stdout+"\n"+demangled.stdout).splitlines() if "glasseffect" in x.lower()))[:20]
    glass_api_compiled=bool(glass_symbols);print("Native compiled Liquid Glass import observed:",glass_api_compiled,flush=True)
    # Sign only this *simulator* app ad hoc; the separately uploaded physical IPA is untouched.
    frameworks=app/"Frameworks"
    if frameworks.is_dir():
        for dylib in sorted(frameworks.rglob("*.dylib")):run(["codesign","--force","--sign","-","--timestamp=none",str(dylib)],60)
        for fw in sorted(frameworks.glob("*.framework")):run(["codesign","--force","--sign","-","--timestamp=none",str(fw)],60)
    run(["codesign","--force","--sign","-","--timestamp=none",str(app)],90)
    run(["codesign","--verify","--deep","--strict",str(app)],60)
    runtime_rows=json.loads(run(["xcrun","simctl","list","runtimes","-j"]).stdout)["runtimes"]
    def version_key(v):return tuple(int(x) for x in re.findall(r"\d+",v))
    runtimes=[r for r in runtime_rows if r.get("isAvailable",True) and str(r.get("version","")).startswith("26.") and r.get("identifier")]
    runtimes.sort(key=lambda r:version_key(r["version"]),reverse=True);assert runtimes,"no iOS26 simulator runtime"
    runtime=runtimes[0]
    types=json.loads(run(["xcrun","simctl","list","devicetypes","-j"]).stdout)["devicetypes"]
    reports=[]
    def flush():
        (evidence/"ios-native-smoke.json").write_text(json.dumps(reports,indent=2),encoding="utf-8")
    def desired(family):
        wanted=("iPhone 17 Pro","iPhone 17","iPhone 16 Pro","iPhone 16") if family=="iPhone" else ("iPad Pro 11-inch","iPad Pro 13-inch","iPad Air 11-inch","iPad Air 13-inch")
        candidates=[d for d in types if d.get("name","").startswith(family)]
        def preference(d):
            name=d["name"]
            return next((i for i,p in enumerate(wanted) if name.startswith(p)),100)
        return sorted(candidates,key=lambda d:(preference(d),d.get("name","")))
    def capture(device,family,stage,row):
        path=evidence/f"{family}-native-{stage}.png"
        run(["xcrun","simctl","io",device,"screenshot",str(path)],60)
        result=png_metrics(path);row[stage+"_png"]=path.name;row[stage+"_visual_metrics"]=result;flush()
        assert result["visibly_nonuniform"],f"{family} actual native {stage} screenshot blank"
    for family in ("iPhone","iPad"):
        row={"family":family,"native_backend":False,"real_device":False,"actual_media_playback":False,"swift_compiler":swift,"xcode":xcode,"runner_architecture":runner_arch,"simulator_architecture":architecture.strip(),"simulator_ad_hoc_codesign_verified":True,"official_glass_api_source_guard":source_guard,"native_compiled_glass_import":glass_api_compiled,"native_compiled_glass_symbols":glass_symbols,"runtime_identifier":runtime["identifier"],"runtime_version":runtime["version"],"native_navigation_path":"SwiftUI BiroLiquidGlassTabBar / bottom native capsule" if family=="iPhone" else "SwiftUI BiroIpadLiquidGlassNavPill / top native pill"}
        reports.append(row);flush();udid=None
        try:
            # A fresh disposable device, not a potentially stale pre-existing simulator image.
            for device in desired(family)[:3]:
                created=run(["xcrun","simctl","create",f"Biro CI fresh {family}",device["identifier"],runtime["identifier"]],60,False)
                if created.returncode==0 and re.fullmatch(r"[0-9A-Fa-f-]{36}",created.stdout.strip()):
                    udid=created.stdout.strip();row["model"]=device["name"];row["fresh_device_created"]=True;break
            if not udid:raise RuntimeError("No compatible fresh simulator device could be created")
            run(["xcrun","simctl","boot",udid],180)
            run(["xcrun","simctl","bootstatus",udid,"-b"],420)
            row["boot_completed"]=True;flush()
            # Confirm guest command service responds after boot; record launchd services
            # if available. Do not call install while boot service is unavailable.
            guest_ready=False
            for _ in range(15):
                try:
                    service=run(["xcrun","simctl","spawn",udid,"launchctl","list"],12,False)
                    if service.returncode==0:
                        row["guest_launchctl_responding"]=True
                        row["springboard_service_observed"]="springboard" in service.stdout.lower()
                        row["installd_service_observed"]="installd" in service.stdout.lower()
                        guest_ready=True
                        if row["springboard_service_observed"]:break
                except subprocess.TimeoutExpired:pass
                time.sleep(2)
            assert guest_ready,"simulator guest launch services not responding"
            row["install_command_completed"]=False
            try:
                run(["xcrun","simctl","install",udid,str(app)],210);row["install_command_completed"]=True
            except subprocess.TimeoutExpired:
                row["install_command_timed_out"]=True
            # Actual installed app container must exist and match exact build; a timeout alone never counts.
            installed=pathlib.Path(run(["xcrun","simctl","get_app_container",udid,BUNDLE,"app"],60).stdout.strip())
            installed_info=plistlib.loads((installed/"Info.plist").read_bytes())
            assert (installed_info["CFBundleIdentifier"],str(installed_info["CFBundleVersion"]),installed_info["CFBundleShortVersionString"])==(BUNDLE,str(info["CFBundleVersion"]),info["CFBundleShortVersionString"])
            row["native_install"]=True;row["installed_container_version"]=str(installed_info["CFBundleVersion"]);flush()
            container=pathlib.Path(run(["xcrun","simctl","get_app_container",udid,BUNDLE,"data"],30).stdout.strip())
            seed(container/"Library"/"Application Support"/"Biro"/"cinema.db")
            proxy=f"http://127.0.0.1:{DENY_PORT}"
            env=dict(os.environ,SIMCTL_CHILD_HTTP_PROXY=proxy,SIMCTL_CHILD_HTTPS_PROXY=proxy,SIMCTL_CHILD_ALL_PROXY=proxy,SIMCTL_CHILD_NO_PROXY="127.0.0.1,localhost",SIMCTL_CHILD_http_proxy=proxy,SIMCTL_CHILD_https_proxy=proxy,SIMCTL_CHILD_no_proxy="127.0.0.1,localhost")
            cmd=["xcrun","simctl","launch",udid,BUNDLE]
            assert BUNDLE in run(cmd,75,env=env).stdout
            row["native_launch"]=True;row.update(core_probe());flush()
            time.sleep(3);capture(udid,family,"start",row)
            run(["xcrun","simctl","launch",udid,"com.apple.Preferences"],45)
            time.sleep(2);run(cmd,75,env=env);wait_core()
            capture(udid,family,"resume",row);row["native_background_resume"]=True;flush()
            # A separately compiled XCTest runner exercises real native accessibility
            # buttons, iPhone drag selection and iPad taps; screenshot attachments are kept.
            row["native_glass_interaction_verified"]=False
            if ui_derived and ui_derived.is_dir():
                for suite,case in (("glass","testOfficialNativeTabSelectionAndDrag"),("search","testNativeSearchKeyboardAndFixedPrediction"),("owned","testOwnedNativeWebViewPlayback")):
                    result_path=evidence/f"{family}-{suite}.xcresult"
                    attachments=evidence/f"{family}-{suite}-uitest-attachments";attachments.mkdir(exist_ok=True)
                    test_cmd=["xcodebuild","test-without-building","-project",str((ROOT/"mobile/ios/Biro.xcodeproj").resolve()),"-scheme","BiroNativeGlassSmoke","-destination",f"platform=iOS Simulator,id={udid}","-derivedDataPath",str(ui_derived.resolve()),"-resultBundlePath",str(result_path),"-parallel-testing-enabled","NO","-only-testing:BiroNativeGlassUITests/BiroNativeGlassSmokeTests/"+case,"-test-timeouts-enabled","YES","-default-test-execution-time-allowance","150","-maximum-test-execution-time-allowance","210"]
                    try:
                        executed=run(test_cmd,480,False)
                        success=executed.returncode==0 and "** TEST EXECUTE SUCCEEDED **" in executed.stdout
                        row[suite+"_uitest_exit"]=executed.returncode
                        row[suite+"_actual_ui_test_verified"]=success
                        print(f"{family} {suite} XCUITest rc={executed.returncode}",flush=True)
                    except subprocess.TimeoutExpired:
                        row[suite+"_uitest_error"]="bounded XCUITest timeout"
                    if result_path.is_dir():
                        run(["xcrun","xcresulttool","export","attachments","--path",str(result_path),"--output-path",str(attachments)],90,False)
                    if suite=="glass":row["native_glass_interaction_verified"]=bool(row.get("glass_actual_ui_test_verified"))
                    elif suite=="search":
                        # After owned playback test starts, search metrics may
                        # continue but temporal matching remains exact.
                        try:row["native_search_evidence"]=ios_search_evidence(family,attachments)
                        except Exception as exc:row["native_search_evidence_error"]=type(exc).__name__
                        row["native_search_verified"]=bool(row.get("search_actual_ui_test_verified") and row.get("native_search_evidence",{}).get("verified"))
                    else:
                        try:row["owned_native_playback"]=ios_owned_media_evidence(family,attachments,row)
                        except Exception as exc:row["owned_media_evidence_error"]=type(exc).__name__
                        row["owned_native_playback_verified"]=bool(row.get("owned_actual_ui_test_verified") and row.get("owned_native_playback",{}).get("verified"))
                    flush()
            else:
                row["uitest_error"]="native UI test target not compiled; glass and owned playback unverified"
            flush()
        except Exception as exc:
            row["error"]=f"{type(exc).__name__}: {str(exc)[:240]}"
            print(f"::warning::{family} simulator smoke failed: {row['error']}",flush=True)
            if udid:
                try:
                    diag=run(["xcrun","simctl","spawn",udid,"launchctl","list"],20,False)
                    row["diagnostic_springboard_service"]="springboard" in diag.stdout.lower()
                    row["diagnostic_installd_service"]="installd" in diag.stdout.lower()
                except Exception:pass
        finally:
            if udid:
                for cmd in (["terminate",udid,BUNDLE],["shutdown",udid],["delete",udid]):
                    try:run(["xcrun","simctl",*cmd],45,False)
                    except Exception:pass
            flush()
    if not all(row.get("native_background_resume") and row.get("native_compiled_glass_import") and row.get("native_glass_interaction_verified") and row.get("owned_native_playback_verified") and row.get("native_search_verified") for row in reports):
        raise SystemExit("One or both real native simulator visual/interaction gates unverified; physical unsigned IPA remains independent.")
if __name__=="__main__":
    parser=argparse.ArgumentParser();sub=parser.add_subparsers(dest="command",required=True)
    fp=sub.add_parser("fixture");fp.add_argument("--media",type=pathlib.Path)
    sp=sub.add_parser("seed");sp.add_argument("target",type=pathlib.Path)
    ap=sub.add_parser("android");ap.add_argument("apk",type=pathlib.Path);ap.add_argument("evidence",type=pathlib.Path)
    ip=sub.add_parser("ios");ip.add_argument("app",type=pathlib.Path);ip.add_argument("evidence",type=pathlib.Path);ip.add_argument("--ui-derived",type=pathlib.Path)
    args=parser.parse_args()
    if args.command=="fixture":fixture(args.media)
    elif args.command=="seed":seed(args.target)
    elif args.command=="android":android(args.apk,args.evidence)
    else:ios(args.app,args.evidence,args.ui_derived)
