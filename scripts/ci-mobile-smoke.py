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
def verify_png(path):
    assert path.stat().st_size>4096 and path.read_bytes()[:8]==b"\x89PNG\r\n\x1a\n","missing/invalid native screenshot"
def android(apk:pathlib.Path,evidence:pathlib.Path):
    evidence.mkdir(parents=True,exist_ok=True)
    run(["adb","install","-t",str(apk)],120)
    run(["adb","reverse",f"tcp:{FIXTURE_PORT}",f"tcp:{FIXTURE_PORT}"])
    run(["adb","forward",f"tcp:{CORE_PORT}",f"tcp:{CORE_PORT}"])
    # Fresh emulator only. Disable all guest radio routes; ADB reverse preserves localhost fixture.
    run(["adb","shell","cmd","connectivity","airplane-mode","enable"])
    run(["adb","shell","svc","wifi","disable"]);run(["adb","shell","svc","data","disable"])
    assert run(["adb","shell","settings","get","global","airplane_mode_on"]).stdout.strip()=="1"
    db=evidence/"seed-fixture.sqlite";seed(db)
    run(["adb","shell","run-as",BUNDLE,"mkdir","-p","files/biro_data"])
    with db.open("rb") as fp:subprocess.run(["adb","shell","-T",f"run-as {BUNDLE} sh -c 'cat > files/biro_data/cinema.db'"],stdin=fp,check=True,timeout=30)
    db.unlink()  # Never upload DBs, even synthetic ones.
    activity=f"{BUNDLE}/.MainActivity"
    run(["adb","shell","am","start","-W","-n",activity],60)
    result=core_probe()
    time.sleep(2)
    resumed=run(["adb","shell","dumpsys","activity","activities"]).stdout
    assert BUNDLE in "\n".join(x for x in resumed.splitlines() if "ResumedActivity" in x or "topResumedActivity" in x)
    png(evidence/"android-native-start.png",["adb","exec-out","screencap","-p"])
    nav=False
    for _ in range(3):
        dumped=run(["adb","shell","uiautomator","dump","/sdcard/biro-ci-window.xml"],30,False)
        if dumped.returncode:continue
        xml=run(["adb","shell","cat","/sdcard/biro-ci-window.xml"],15).stdout
        try:nodes=list(ET.fromstring(xml).iter("node"))
        except ET.ParseError:continue
        assert any(x.get("class")=="android.webkit.WebView" or x.get("package")==BUNDLE for x in nodes),"native hierarchy lacked Biro/WebView"
        for node in nodes:
            label=(node.get("text","")+" "+node.get("content-desc","")).replace(" ","")
            if "AI短剧" not in label:continue
            coords=re.findall(r"\d+",node.get("bounds",""))
            if len(coords)!=4:continue
            x1,y1,x2,y2=map(int,coords)
            if x2<=x1 or y2<=y1:continue
            run(["adb","shell","input","tap",str((x1+x2)//2),str((y1+y2)//2)])
            time.sleep(3);png(evidence/"android-ai-tab.png",["adb","exec-out","screencap","-p"]);nav=True;break
        break
    run(["adb","shell","input","keyevent","KEYCODE_HOME"])
    time.sleep(1);run(["adb","shell","am","start","-W","-n",activity],60);wait_core()
    png(evidence/"android-native-resume.png",["adb","exec-out","screencap","-p"])
    result.update({"foreground":True,"native_background_resume":True,"ai_tab_tapped":nav,"actual_media_playback":False,"real_device":False,"abi":"x86_64 emulator smoke only"})
    (evidence/"android-native-smoke.json").write_text(json.dumps(result,indent=2),encoding="utf-8")
    if not nav:print("::warning::AI tab accessibility tap not verified; see native screenshot and exact API evidence")
def ios(app:pathlib.Path,evidence:pathlib.Path):
    evidence.mkdir(parents=True,exist_ok=True)
    info=plistlib.loads((app/"Info.plist").read_bytes());assert info["CFBundleIdentifier"]==BUNDLE and set(info["UIDeviceFamily"])=={1,2}
    swift=run(["swift","--version"]).stdout.splitlines()[0]
    xcode=run(["xcodebuild","-version"]).stdout.splitlines()
    native_source=(ROOT/"mobile/ios/BiroApp/LiquidGlass.swift").read_text("utf-8")
    root_source=(ROOT/"mobile/ios/BiroApp/BiroApp.swift").read_text("utf-8")
    source_guard=all(marker in native_source for marker in ("#if compiler(>=6.2)","#available(iOS 26.0, *)",".glassEffect(","GlassEffectContainer(")) and all(marker in root_source for marker in ("BiroLiquidGlassTabBar(","BiroIpadLiquidGlassNavPill("))
    assert source_guard,"Official native SwiftUI glass source guard/path missing"
    # Undefined SwiftUI imports in the compiled native app prove the compiler did
    # not discard #if compiler(>=6.2) and fall back to only Web CSS/material.
    nm=run(["xcrun","nm","-u",str(app/info["CFBundleExecutable"])],60,False)
    demangled=subprocess.run(["xcrun","swift-demangle","--compact"],input=nm.stdout,text=True,capture_output=True,timeout=60)
    glass_symbols=sorted(set(x.strip() for x in (nm.stdout+"\n"+demangled.stdout).splitlines() if "glasseffect" in x.lower()))[:20]
    glass_api_compiled=bool(glass_symbols)
    print("Native compiled Liquid Glass import observed:",glass_api_compiled)
    devices=json.loads(run(["xcrun","simctl","list","devices","available","-j"]).stdout)["devices"]
    def runtime_key(runtime):
        return tuple(int(x) for x in re.findall(r"\d+",runtime))
    reports=[]
    for family in ("iPhone","iPad"):
        row={"family":family,"native_backend":False,"real_device":False,"actual_media_playback":False,
             "swift_compiler":swift,"xcode":xcode,"official_glass_api_source_guard":source_guard,
             "native_compiled_glass_import":glass_api_compiled,"native_compiled_glass_symbols":glass_symbols,
             "native_navigation_path":"SwiftUI BiroLiquidGlassTabBar / bottom native capsule" if family=="iPhone" else "SwiftUI BiroIpadLiquidGlassNavPill / top native pill"}
        candidates=[(runtime_key(rt),rt,d) for rt,ds in devices.items() for d in ds if runtime_key(rt) and runtime_key(rt)[0]>=26 and d.get("isAvailable",True) and d.get("name","").startswith(family)]
        candidates.sort(key=lambda v:(v[0],v[2].get("state")=="Booted",v[2].get("name","")),reverse=True)
        chosen=candidates[0][2] if candidates else None
        if not chosen:row["error"]="No available iOS 26+ "+family+" simulator";reports.append(row);continue
        udid=chosen["udid"];row["model"]=chosen["name"];row["runtime_identifier"]=candidates[0][1];row["runtime_version"]=".".join(map(str,candidates[0][0]))
        try:
            if chosen.get("state")!="Booted":run(["xcrun","simctl","boot",udid],180)
            # Latest preinstalled runtime + Apple Silicon; bounded boot migration.
            run(["xcrun","simctl","bootstatus",udid,"-b"],420)
            row["boot_completed"]=True
            run(["xcrun","simctl","install",udid,str(app)],90)
            container=pathlib.Path(run(["xcrun","simctl","get_app_container",udid,BUNDLE,"data"],30).stdout.strip())
            seed(container/"Library"/"Application Support"/"Biro"/"cinema.db")
            proxy=f"http://127.0.0.1:{DENY_PORT}"
            env=dict(os.environ,SIMCTL_CHILD_HTTP_PROXY=proxy,SIMCTL_CHILD_HTTPS_PROXY=proxy,SIMCTL_CHILD_ALL_PROXY=proxy,SIMCTL_CHILD_NO_PROXY="127.0.0.1,localhost",SIMCTL_CHILD_http_proxy=proxy,SIMCTL_CHILD_https_proxy=proxy,SIMCTL_CHILD_no_proxy="127.0.0.1,localhost")
            cmd=["xcrun","simctl","launch",udid,BUNDLE]
            launch=run(cmd,60,env=env).stdout;assert BUNDLE in launch
            row.update(core_probe())
            time.sleep(3);path=evidence/f"{family}-native-start.png";run(["xcrun","simctl","io",udid,"screenshot",str(path)],60);verify_png(path);row["native_navigation_screenshot"]=path.name
            run(["xcrun","simctl","launch",udid,"com.apple.Preferences"],45)
            time.sleep(2);run(cmd,60,env=env);wait_core()
            path=evidence/f"{family}-native-resume.png";run(["xcrun","simctl","io",udid,"screenshot",str(path)],60);verify_png(path)
            row.update({"native_install":True,"native_launch":True,"native_background_resume":True,"bundle_assets":True,
                        "native_navigation_tap_automated":False,"native_screenshot_visual_review_required":True})
        except Exception as exc:
            row["error"]=f"{type(exc).__name__}: {str(exc)[:240]}"
            print(f"::warning::{family} simulator smoke failed: {row['error']}")
        finally:
            try:run(["xcrun","simctl","terminate",udid,BUNDLE],30,False)
            except Exception:pass
            try:run(["xcrun","simctl","shutdown",udid],45,False)
            except Exception:pass
            reports.append(row)
            (evidence/"ios-native-smoke.json").write_text(json.dumps(reports,indent=2),encoding="utf-8")
    if not all(row.get("native_background_resume") and row.get("boot_completed") and row.get("native_compiled_glass_import") for row in reports):
        raise SystemExit("One or both simulator launch/lifecycle or compiled native glass import gates unverified; physical unsigned IPA remains separate.")
if __name__=="__main__":
    parser=argparse.ArgumentParser();sub=parser.add_subparsers(dest="command",required=True)
    sub.add_parser("fixture")
    sp=sub.add_parser("seed");sp.add_argument("target",type=pathlib.Path)
    ap=sub.add_parser("android");ap.add_argument("apk",type=pathlib.Path);ap.add_argument("evidence",type=pathlib.Path)
    ip=sub.add_parser("ios");ip.add_argument("app",type=pathlib.Path);ip.add_argument("evidence",type=pathlib.Path)
    args=parser.parse_args()
    if args.command=="fixture":fixture()
    elif args.command=="seed":seed(args.target)
    elif args.command=="android":android(args.apk,args.evidence)
    else:ios(args.app,args.evidence)
