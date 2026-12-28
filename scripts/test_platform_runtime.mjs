import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import { runInNewContext } from 'node:vm';
const source = await readFile(new URL('../apps/cinema_web/platform-runtime.js', import.meta.url), 'utf8');
const { createPlatformRuntime } = await import('data:text/javascript;base64,' + Buffer.from(source).toString('base64'));
const send = (target, name, detail) => target.dispatchEvent(Object.assign(new Event(name), {detail}));
test('web does not invent hardware, preserves observed browser PiP and visibility', () => {
 const win = new EventTarget(), doc = new EventTarget(); doc.pictureInPictureEnabled = false;
 const r = createPlatformRuntime(win, doc);
 assert.equal(r.getSnapshot().platform, 'web'); assert.equal(r.getSnapshot().display.refreshHz, null);
 assert.equal(r.getSnapshot().pipSupported, false); assert.equal(r.getSnapshot().thermal, 'unknown');
 doc.hidden = true; send(doc,'visibilitychange'); assert.equal(r.getSnapshot().reduceBackgroundWork,true);
 doc.pictureInPictureElement = {}; send(doc,'enterpictureinpicture'); assert.equal(r.getSnapshot().pipActive,true);
 r.dispose();
});
test('validates hardware, deduplicates events, and treats requests as pending', () => {
 const w = new EventTarget(), d = new EventTarget();
 const base = {platform:'android',lifecycle:'active',pipSupported:true,pipActive:false,display:{refreshHz:90,maxRefreshHz:120,widthPx:2400,heightPx:1080}};
 w.__BIRO_PLATFORM_SNAPSHOT__=base;const r = createPlatformRuntime(w,d);let calls=0;
 const off = r.subscribe(() => calls++);
 send(w,'biro-platform-snapshot', {...base});send(w,'biro-pip-request-result',{accepted:true});
 assert.equal(calls,0);assert.equal(r.getSnapshot().pipActive,false);
 const hot={...base,pipActive:true,thermal:'serious',display:{refreshHz:0,maxRefreshHz:Infinity,widthPx:-1}};
 send(w,'biro-platform-snapshot',hot);assert.equal(calls,1);assert.equal(r.getSnapshot().reduceBackgroundWork,true);
 assert.equal(r.getSnapshot().pipActive,true);assert.equal(r.getSnapshot().display.refreshHz,null);
 assert.ok(Object.isFrozen(r.getSnapshot().display));off();send(w,'biro-platform-snapshot',base);assert.equal(calls,1);
 r.dispose(); send(w,'biro-platform-snapshot',hot);assert.equal(r.getSnapshot().pipActive,false);
});
test('desktop coalesces native moves, samples power only while visible, and tears down timers', () => {
 const w=new EventTarget(),d=new EventTarget();w.__CINEMA_DESKTOP__=true;
 let seq=0,sent=0;const timeouts=new Map(),intervals=new Map();
 w.ipc={postMessage:s=>{assert.deepEqual(JSON.parse(s),{cmd:'platform_snapshot'});sent++;}};
 w.setTimeout=fn=>{const id=++seq;timeouts.set(id,fn);return id;};w.clearTimeout=id=>timeouts.delete(id);
 w.setInterval=(fn,ms)=>{assert.equal(ms,60000);const id=++seq;intervals.set(id,fn);return id;};
 w.clearInterval=id=>intervals.delete(id);
 const flush=()=>{for(const [id,fn] of timeouts){timeouts.delete(id);fn();}};
 const r=createPlatformRuntime(w,d);
 for(let i=0;i<40;i++) w.__biroScheduleDesktopSnapshot();
 assert.equal(timeouts.size,1);flush();assert.equal(sent,1);assert.equal(intervals.size,1);
 d.hidden=true;send(d,'visibilitychange');assert.equal(intervals.size,0);flush();
 send(w,'biro-platform-snapshot',{platform:'windows',lifecycle:'background',pipSupported:true,pipActive:false,display:{refreshHz:165}});
 assert.equal(r.getSnapshot().display.refreshHz,165);assert.equal(r.getSnapshot().display.maxRefreshHz,null);
 d.hidden=false;send(d,'visibilitychange');assert.equal(intervals.size,0); // OS still hides this window
 send(w,'biro-platform-snapshot',{platform:'windows',lifecycle:'active'});assert.equal(intervals.size,1);
 r.dispose();assert.equal(intervals.size,0);assert.equal(timeouts.size,0);assert.equal(w.__biroScheduleDesktopSnapshot,undefined);
});
test('power and thermal thresholds never imply a playback resume', () => {
 const w=new EventTarget(), d=new EventTarget();const r=createPlatformRuntime(w,d);
 for (const [flags,expected] of [[{lowPower:true},true],[{thermal:'fair'},false],[{thermal:'critical'},true],[{lifecycle:'inactive'},true]]) {
  send(w,'biro-platform-snapshot',{platform:'ios',...flags});
  assert.equal(r.getSnapshot().reduceBackgroundWork,expected);assert.equal(r.getSnapshot().pipActive,null);
 } r.dispose();
});

test('actual Android bootstrap sends primary-player intent; preview elements never arm PiP', async () => {
 const kt=await readFile(new URL('../mobile/android/app/src/main/java/io/biro/cinema/MainActivity.kt',import.meta.url),'utf8');
 const match=kt.match(/private fun injectNativeBootstrap\(\)[\s\S]*?val js = """([\s\S]+?)"""\.trimIndent/);assert.ok(match);
 const js=match[1].replace(/\$\{if \(isTablet\) "true" else "false"\}/g,'false');
 let primary={paused:true,ended:false,readyState:2,videoWidth:1920};const listeners=new Map(),states=[];
 const doc={getElementById:id=>id==='cinemaVideo'?primary:null,addEventListener:(k,fn)=>listeners.set(k,fn)};
 const w={addEventListener:(k,fn)=>listeners.set(k,fn)};runInNewContext(js,{window:w,document:doc,BiroAndroidBridge:{setPlaybackRunning:v=>states.push(v),enterPip:()=>true}});
 assert.deepEqual(states,[false]);primary.paused=false;listeners.get('playing')({target:{}});
 assert.deepEqual(states,[false]);listeners.get('playing')({target:primary});primary.paused=true;listeners.get('pause')({target:primary});
 assert.deepEqual(states,[false,true,false]);assert.equal(w.__BIRO_NATIVE__.enterPip(16,9),true);
 primary.readyState=0;assert.equal(w.__BIRO_NATIVE__.enterPip(16,9),false);primary=null;listeners.get('loadeddata')({target:{}});assert.equal(states.at(-1),false);assert.equal(w.__BIRO_NATIVE__.enterPip(16,9),false);
 listeners.get('pagehide')();assert.equal(states.at(-1),false);
 assert.equal(w.__BIRO_PLATFORM_SNAPSHOT__,undefined);
});
test('actual iOS bootstrap preserves paused/rate/timestamp and never reports PiP active on request', async () => {
 const swift=await readFile(new URL('../mobile/ios/BiroApp/BiroWebView.swift',import.meta.url),'utf8');
 const match=swift.match(/let initScript = """([\s\S]+?)"""/);assert.ok(match);
 const js=match[1].replace(/\\\(platformName\)/g,'ios').replace(/\\\(osMajor\)/g,'17').replace(/\\\(\w+ \? "true" : "false"\)/g,'true');
 const messages=[];const window={webkit:{messageHandlers:{biroBridge:{postMessage:m=>messages.push(JSON.stringify(m))}}}};
 runInNewContext(js,{window});const bridge=window.__BIRO_NATIVE__;
 assert.equal(bridge.enterIosPip('',0,1,false),false);assert.equal(messages.length,0);
 assert.equal(bridge.enterIosPip('http://127.0.0.1/fixture.mp4',31.25,1.5,false),true);
 assert.deepEqual(JSON.parse(messages[0]),{type:'enterPip',url:'http://127.0.0.1/fixture.mp4',startSec:31.25,rate:1.5,wasPlaying:false});
 assert.equal(window.__BIRO_PLATFORM_SNAPSHOT__,undefined);
});

test('native bridge identity remains known while actual capabilities are pending or denied', () => {
 const w=new EventTarget(),d=new EventTarget();w.__BIRO_NATIVE__={platform:'ios'};d.pictureInPictureEnabled=true;
 const r=createPlatformRuntime(w,d);
 assert.equal(r.getSnapshot().platform,'ios');assert.equal(r.getSnapshot().pipSupported,null);
 assert.equal(r.getSnapshot().pipActive,null);assert.equal(r.getSnapshot().lowPower,null);
 send(w,'biro-platform-snapshot',{platform:'ios',pipSupported:false,pipActive:false,lowPower:null});
 assert.equal(r.getSnapshot().pipSupported,false);assert.equal(r.getSnapshot().reduceBackgroundWork,false);
 r.dispose();
});
test('DocumentPiP and iOS WebKit inline PiP reflect actual presentation and teardown', () => {
 const w=new EventTarget(), d=new EventTarget(), docPip=new EventTarget(), pipWindow=new EventTarget();
 const video={webkitPresentationMode:'inline',webkitSupportsPresentationMode:()=>true};
 d.getElementById=id=>id==='cinemaVideo'?video:null;w.documentPictureInPicture=docPip;
 const r=createPlatformRuntime(w,d);assert.equal(r.getSnapshot().pipSupported,true);
 assert.equal(r.getSnapshot().pipActive,false);
 docPip.window=pipWindow;send(docPip,'enter');assert.equal(r.getSnapshot().pipActive,true);
 send(pipWindow,'pagehide');assert.equal(r.getSnapshot().pipActive,false);docPip.window=null;
 video.webkitPresentationMode='picture-in-picture';send(d,'webkitpresentationmodechanged');
 assert.equal(r.getSnapshot().pipActive,true);
 video.webkitPresentationMode='inline';send(d,'webkitpresentationmodechanged');
 assert.equal(r.getSnapshot().pipActive,false);
 r.dispose();send(docPip,'enter');assert.equal(r.getSnapshot().pipActive,false);
});
test('pagehide/pageshow suspend and restore desktop sampling and disposal ignores captured callbacks', () => {
 const w=new EventTarget(),d=new EventTarget();w.__CINEMA_DESKTOP__=true;w.__BIRO_PLATFORM_KIND__='windows';
 let calls=0,seq=0;const ts=new Map(),is=new Map();
 w.ipc={postMessage:()=>calls++};w.setTimeout=fn=>{ts.set(++seq,fn);return seq;};w.clearTimeout=id=>ts.delete(id);
 w.setInterval=fn=>{is.set(++seq,fn);return seq;};w.clearInterval=id=>is.delete(id);
 const r=createPlatformRuntime(w,d);assert.equal(r.getSnapshot().platform,'windows');assert.equal(r.getSnapshot().pipSupported,null);
 const callback=[...ts.values()][0], staleSchedule=w.__biroScheduleDesktopSnapshot;
 send(w,'pagehide');assert.equal(r.getSnapshot().lifecycle,'background');assert.equal(ts.size,0);assert.equal(is.size,0);
 callback();assert.equal(calls,0);
 send(w,'pageshow');assert.equal(r.getSnapshot().lifecycle,'active');assert.equal(ts.size,1);assert.equal(is.size,1);
 r.dispose();r.dispose();staleSchedule();send(w,'pageshow');assert.equal(ts.size,0);assert.equal(is.size,0);
});
