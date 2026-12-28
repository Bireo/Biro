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
TITLE="Biro CI 合成短剧"
class Fixture(http.server.BaseHTTPRequestHandler):
    def log_message(self,*args):pass
    def reply(self,status,payload,ctype="application/json; charset=utf-8"):
        if not isinstance(payload,bytes):payload=json.dumps(payload,ensure_ascii=False).encode()
        self.send_response(status);self.send_header("Content-Type",ctype);self.send_header("Content-Length",str(len(payload)));self.end_headers()
        if self.command!="HEAD":self.wfile.write(payload)
    def do_GET(self):
        url=urllib.parse.urlsplit(self.path)
        if url.path=="/fixture-health":return self.reply(200,{"ok":True})
        if url.path!="/vod":return self.reply(404,{"error":"fixture only serves metadata"})
        q=urllib.parse.parse_qs(url.query)
        is_detail=q.get("ac")==["detail"]
        ai={"vod_id":42,"type_id":7,"type_name":"AI漫剧","vod_name":TITLE,"vod_year":"2026","vod_class":"悬疑","vod_remarks":"高清","vod_content":"CI synthetic metadata, no external media"}
        movie={"vod_id":43,"type_id":8,"type_name":"动作片","vod_name":"Biro CI Synthetic Film","vod_year":"2026","vod_remarks":"高清"}
        # These URLs intentionally serve no playable media. Exact-detail contract is checked;
        # any playback request fails locally and never reaches the Internet.
        if is_detail:
            for item in (ai,movie):item.update(vod_play_from="ci_m3u8",vod_play_url=f"第01集$http://127.0.0.1:{FIXTURE_PORT}/not-a-media-file.m3u8")
        rows=[ai,movie]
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
def fixture():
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
    return {"native_backend":True,"bundle_web_assets":True,"synthetic_ai_exact_detail":True,"enabled_source_ids":enabled}
def run(cmd,timeout=60,check=True,env=None):
    return subprocess.run(cmd,timeout=timeout,check=check,env=env,capture_output=True,text=True)
def png(path,cmd):
    with path.open("wb") as fp:subprocess.run(cmd,check=True,timeout=60,stdout=fp,stderr=subprocess.DEVNULL)
    verify_png(path)
def png_metrics(path):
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
    prior=bytearray(stride);counts=collections.Counter();bright=0;total=0
    x0,x1=width//12,width-width//12;y0,y1=height//10,height-height//10
    step=max(8,min(width,height)//100)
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
                counts[color3]+=1;total+=1;bright+=sum(color3)>=160
        prior=row
    dominant=counts.most_common(1)[0][1]/max(1,total)
    nonblack=len(counts)>=8 and (1-dominant)>=0.004 and bright/max(1,total)>=0.001
    return {"width":width,"height":height,"central_unique_colors":len(counts),"central_samples":total,"central_non_dominant_fraction":round(1-dominant,5),"central_bright_fraction":round(bright/max(1,total),5),"visibly_nonuniform":nonblack}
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
        self.socket=None;self.buffer=b"";self.seq=0;self.port=18891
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
        import struct
        self.seq+=1
        self.send(json.dumps({"id":self.seq,"method":"Runtime.evaluate","params":{"expression":expression,"returnByValue":True,"silent":True}}).encode("utf8"))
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
            if message.get("id")!=self.seq:continue
            assert "error" not in message and "exceptionDetails" not in message.get("result",{}),"read-only WebView probe failed"
            return message["result"]["result"].get("value")
        raise RuntimeError("read-only WebView query timeout")
    def rect(self,selector):
        # Return only geometric and interaction booleans, never page data or nonce.
        sel=json.dumps(selector)
        return self.call("(function(){const e=document.querySelector("+sel+");if(!e)return null;const r=e.getBoundingClientRect(),x=r.x+r.width/2,y=r.y+r.height/2,h=document.elementFromPoint(x,y);return {x,y,w:r.width,h:r.height,vw:innerWidth,vh:innerHeight,dpr:devicePixelRatio||1,hit:!!(h&&(h===e||e.contains(h))),enabled:!e.disabled};})()")
    def close(self):
        if self.socket:self.socket.close()
        run(["adb","forward","--remove",f"tcp:{self.port}"],10,False)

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
        tap('[data-mtab="profile"]');tap("#profOpenSettingsBtn");tap('[data-set-tab="system"]')
        tap('[data-migration="pick"]')
        rows=run(["adb","shell","dumpsys","activity","activities"],15).stdout.splitlines()
        top=" ".join(x for x in rows if "ResumedActivity" in x or "topResumedActivity" in x).lower()
        assert "documentsui" in top,"real Android SAF picker did not become foreground"
        result["migration_native_saf_picker_open"]=True;shot("migration-picker");flush()
        if not xml_tap([filename],2):
            # DocumentsUI Recent may not yet index a freshly pushed file.
            xml_tap(["show roots","open navigation drawer","显示根目录","打开导航抽屉"],2)
            assert xml_tap(["Downloads","下载"],3),"native Downloads folder not accessible"
            assert xml_tap([filename],4),"native synthetic backup file not selected"
        tap('[data-migration="preview"]')
        # Existing controller enables apply only after actual native-selected bytes
        # and successful gated backend preview; this is a read-only state check.
        end=time.monotonic()+12
        while time.monotonic()<end:
            r=probe.rect('[data-migration="apply"]')
            if r and r["enabled"]:break
            time.sleep(.3)
        else:raise RuntimeError("actual native-selected backup preview not completed")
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
        android_migration_smoke(bundle,evidence,result,flush,shot,target,logs)
        run(["adb","shell","input","keyevent","KEYCODE_HOME"]);time.sleep(1)
        result["home_background_verified"]=not foreground();flush()
        assert result["home_background_verified"],"actual Activity did not leave foreground"
        run(["adb","shell","am","start","-W","-n",activity],60);wait_core()
        result["foreground_after_resume"]=foreground()
        result["native_background_resume"]=result["foreground_after_resume"] and shot("resume")
        assert result["native_background_resume"],"actual native background/resume visual gate failed"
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
                if re.search(r"BIRO_STARTUP_[A-Z_]+(?: x=\d+ y=\d+)?|page-finished|page-commit-visible|document-start|dom-ready-timeout|embedded-bound-fixed-origin|main-frame-network-error|renderer",line):
                    safe.append(line[:240])
            result["startup_controlled_markers"]=safe[-100:]
        except Exception:pass
        flush()
def ios(app:pathlib.Path,evidence:pathlib.Path,ui_derived:pathlib.Path|None=None):
    evidence.mkdir(parents=True,exist_ok=True);app=app.resolve()
    info=plistlib.loads((app/"Info.plist").read_bytes());assert info["CFBundleIdentifier"]==BUNDLE and set(info["UIDeviceFamily"])=={1,2}
    swift=run(["swift","--version"]).stdout.splitlines()[0];xcode=run(["xcodebuild","-version"]).stdout.splitlines()
    native_source=(ROOT/"mobile/ios/BiroApp/LiquidGlass.swift").read_text("utf-8")
    root_source=(ROOT/"mobile/ios/BiroApp/BiroApp.swift").read_text("utf-8")
    source_guard=all(marker in native_source for marker in ("#if compiler(>=6.2)","#available(iOS 26.0, *)",".glassEffect(","GlassEffectContainer(")) and all(marker in root_source for marker in ("BiroLiquidGlassTabBar(","BiroIpadLiquidGlassNavPill("))
    assert source_guard,"Official native SwiftUI glass source guard/path missing"
    binary=app/info["CFBundleExecutable"]
    architecture=run(["file",str(binary)]).stdout;assert "arm64" in architecture.lower(),"expected Apple Silicon simulator binary"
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
        row={"family":family,"native_backend":False,"real_device":False,"actual_media_playback":False,"swift_compiler":swift,"xcode":xcode,"simulator_architecture":architecture.strip(),"simulator_ad_hoc_codesign_verified":True,"official_glass_api_source_guard":source_guard,"native_compiled_glass_import":glass_api_compiled,"native_compiled_glass_symbols":glass_symbols,"runtime_identifier":runtime["identifier"],"runtime_version":runtime["version"],"native_navigation_path":"SwiftUI BiroLiquidGlassTabBar / bottom native capsule" if family=="iPhone" else "SwiftUI BiroIpadLiquidGlassNavPill / top native pill"}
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
                result_path=(evidence/f"{family}-glass-uitest.xcresult").resolve()
                test_cmd=["xcodebuild","test-without-building","-project",str((ROOT/"mobile/ios/Biro.xcodeproj").resolve()),"-scheme","BiroNativeGlassSmoke","-destination",f"platform=iOS Simulator,id={udid}","-derivedDataPath",str(ui_derived.resolve()),"-resultBundlePath",str(result_path),"-parallel-testing-enabled","NO","-test-timeouts-enabled","YES","-default-test-execution-time-allowance","90","-maximum-test-execution-time-allowance","150"]
                try:
                    result=run(test_cmd,420,False)
                    row["native_glass_interaction_verified"]=result.returncode==0 and "** TEST EXECUTE SUCCEEDED **" in result.stdout
                    row["uitest_exit"]=result.returncode
                    # Safe, bounded summary lines only; no app payload or credential logs.
                    print(f"{family} XCUITest rc={result.returncode}",flush=True)
                    if result_path.is_dir():
                        attachments=evidence/f"{family}-uitest-attachments";attachments.mkdir(exist_ok=True)
                        run(["xcrun","xcresulttool","export","attachments","--path",str(result_path),"--output-path",str(attachments)],90,False)
                except subprocess.TimeoutExpired:row["uitest_error"]="bounded XCUITest timeout"
            else:row["uitest_error"]="optional native UI test target not compiled"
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
    if not all(row.get("native_background_resume") and row.get("native_compiled_glass_import") and row.get("native_glass_interaction_verified") for row in reports):
        raise SystemExit("One or both real native simulator visual/interaction gates unverified; physical unsigned IPA remains independent.")
if __name__=="__main__":
    parser=argparse.ArgumentParser();sub=parser.add_subparsers(dest="command",required=True)
    sub.add_parser("fixture")
    sp=sub.add_parser("seed");sp.add_argument("target",type=pathlib.Path)
    ap=sub.add_parser("android");ap.add_argument("apk",type=pathlib.Path);ap.add_argument("evidence",type=pathlib.Path)
    ip=sub.add_parser("ios");ip.add_argument("app",type=pathlib.Path);ip.add_argument("evidence",type=pathlib.Path);ip.add_argument("--ui-derived",type=pathlib.Path)
    args=parser.parse_args()
    if args.command=="fixture":fixture()
    elif args.command=="seed":seed(args.target)
    elif args.command=="android":android(args.apk,args.evidence)
    else:ios(args.app,args.evidence,args.ui_derived)
