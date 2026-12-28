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
 // Extract the actual document-start bootstrap, not the unrelated safe-area
 // JS that follows injectNativeBootstrap() in current native Activity.
 const match=kt.match(/private fun nativeBootstrapScript\(\): String \{[\s\S]*?return """([\s\S]+?)"""\.trimIndent\(\)/);assert.ok(match);
 const js=match[1].replace('$startupJsHooks','')
  .replace(/\$\{JSONObject\.quote\(packageName\)\}/g,JSON.stringify('io.biro.cinema.mobile'))
  .replace(/\$\{JSONObject\.quote\(migrationNonce\)\}/g,JSON.stringify('A'.repeat(43)))
  .replace(/\$\{if \(isTablet\) "true" else "false"\}/g,'false');
 assert.match(js,/__biroPipPlaybackObserver/);
 let primary={paused:true,ended:false,readyState:2,videoWidth:1920};const listeners=new Map(),states=[];
 const doc={getElementById:id=>id==='cinemaVideo'?primary:null,addEventListener:(k,fn)=>listeners.set(k,fn)};
 const w={addEventListener:(k,fn)=>listeners.set(k,fn)};w.top=w;
 const native={setPlaybackRunning:v=>states.push(v),enterPip:()=>true,setOcrSession:()=>{}};
 const crypto={getRandomValues:a=>{a.fill(1);return a;}};
 const subframe={top:{}};
 runInNewContext(js,{window:subframe,document:doc,BiroAndroidBridge:native,crypto});
 assert.equal(subframe.__BIRO_NATIVE__,undefined);assert.equal(states.length,0);
 runInNewContext(js,{window:w,document:doc,BiroAndroidBridge:native,crypto});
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
 const messages=[];const window={addEventListener:()=>{},webkit:{messageHandlers:{biroBridge:{postMessage:m=>messages.push(JSON.stringify(m))}}}};
 const crypto={getRandomValues:a=>{a.fill(1);return a;}};
 runInNewContext(js,{window,crypto});const bridge=window.__BIRO_NATIVE__;
 assert.equal(bridge.enterIosPip('',0,1,false),false);assert.equal(messages.length,0);
 const url='http://127.0.0.1:18789/api/media/'+'b'.repeat(64);
 assert.equal(bridge.enterIosPip(url,31.25,1.5,false),true);
 assert.deepEqual(JSON.parse(messages[0]),{type:'enterPip',url,startSec:31.25,rate:1.5,wasPlaying:false,pageToken:'00000001'.repeat(4)});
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

// Execute the actual candidate bridge scripts (not a reimplementation) with
// synthetic document identities and fake native responses. Native bitmap/ML
// execution and iOS WK recovery still need native SDK/device verification.
async function actualMobileBootstrap(kind) {
 if(kind==='android') {
  const kt=await readFile(new URL('../mobile/android/app/src/main/java/io/biro/cinema/MainActivity.kt',import.meta.url),'utf8');
  const m=kt.match(/private fun nativeBootstrapScript\(\): String \{[\s\S]*?return """([\s\S]+?)"""\.trimIndent\(\)/);assert.ok(m);
  return m[1].replace('$startupJsHooks','')
   .replace(/\$\{JSONObject\.quote\(packageName\)\}/g,JSON.stringify('io.biro.cinema.mobile'))
   .replace(/\$\{JSONObject\.quote\(migrationNonce\)\}/g,JSON.stringify('A'.repeat(43)))
   .replace(/\$\{if \(isTablet\) "true" else "false"\}/g,'false');
 }
 const swift=await readFile(new URL('../mobile/ios/BiroApp/BiroWebView.swift',import.meta.url),'utf8');
 const m=swift.match(/let initScript = """([\s\S]+?)"""/);assert.ok(m);
 return m[1].replace(/\\\(platformName\)/g,'ios').replace(/\\\(osMajor\)/g,'26').replace(/\\\(\w+ \? "true" : "false"\)/g,'true');
}
function actualMobileDoc(kind, js, seed) {
 const messages=[], events=new Map(), timers=[];
 const on=(name,fn)=>events.set(name,[...(events.get(name)||[]),fn]);
 const w={addEventListener:on};w.top=w;
 const doc={getElementById:()=>null,addEventListener:()=>{}};
 const native={setPlaybackRunning:()=>{},setOcrSession:token=>messages.push({type:'session',pageToken:token}),
  ocrProbe:(pageToken,id,b64,crop)=>messages.push({type:'ocr',pageToken,id,b64,crop})};
 w.webkit={messageHandlers:{biroBridge:{postMessage:m=>messages.push(JSON.parse(JSON.stringify(m)))}}};
 const crypto={getRandomValues:a=>{a.fill(seed);return a;}};
 runInNewContext(js,{window:w,document:doc,BiroAndroidBridge:native,crypto,setTimeout:fn=>{timers.push(fn);return timers.length;}});
 return {w,bridge:w.__BIRO_NATIVE__,messages,events,timers,ocr:()=>messages.filter(m=>m.type==='ocr')};
}
for (const kind of ['android','ios']) {
 test('actual '+kind+' OCR bridge bounds pending request and distinguishes unavailable from genuine empty',async()=>{
  const js=await actualMobileBootstrap(kind),d=actualMobileDoc(kind,js,7);
  const request=d.bridge.ocrProbe('synthetic-base64',null);let settled=false;request.then(()=>{settled=true;});
  assert.equal(d.ocr().length,1);const m=d.ocr()[0];
  assert.equal(await d.bridge.ocrProbe('second-synthetic',null),null);assert.equal(d.ocr().length,1);
  d.w.__biroNativeOcrResolve('f'.repeat(32),m.id,[]);await Promise.resolve();assert.equal(settled,false);
  d.w.__biroNativeOcrResolve(m.pageToken,m.id,[]);assert.deepEqual(await request,[]);
  const busy=d.bridge.ocrProbe('third-synthetic',null),m2=d.ocr().at(-1);
  d.w.__biroNativeOcrResolve(m2.pageToken,m2.id,null);assert.equal(await busy,null);
  const timeout=d.bridge.ocrProbe('timeout-synthetic',null);d.timers.forEach(fn=>fn());assert.equal(await timeout,null);
 });
 test('actual '+kind+' OCR ignores previous document response and safely retires pagehide work',async()=>{
  const js=await actualMobileBootstrap(kind),old=actualMobileDoc(kind,js,1),fresh=actualMobileDoc(kind,js,2);
  const oldReq=old.bridge.ocrProbe('old-synthetic',null),oldMsg=old.ocr()[0];
  const freshReq=fresh.bridge.ocrProbe('new-synthetic',null),freshMsg=fresh.ocr()[0];
  assert.equal(oldMsg.id,freshMsg.id);assert.notEqual(oldMsg.pageToken,freshMsg.pageToken);
  let settled=false;freshReq.then(()=>{settled=true;});
  fresh.w.__biroNativeOcrResolve(oldMsg.pageToken,oldMsg.id,[{text:'wrong document'}]);
  await Promise.resolve();assert.equal(settled,false);
  fresh.w.__biroNativeOcrResolve(freshMsg.pageToken,freshMsg.id,[{text:'synthetic'}]);
  assert.equal((await freshReq)[0].text,'synthetic');
  old.events.get('pagehide').forEach(fn=>fn());assert.equal(await oldReq,null);
 });
}
test('native OCR admission and iOS recovery policy source guardrails (SDK runtime not executed)',async()=>{
 const kt=await readFile(new URL('../mobile/android/app/src/main/java/io/biro/cinema/MainActivity.kt',import.meta.url),'utf8');
 const vision=await readFile(new URL('../mobile/ios/BiroApp/BiroVisionOcr.swift',import.meta.url),'utf8');
 const swift=await readFile(new URL('../mobile/ios/BiroApp/BiroWebView.swift',import.meta.url),'utf8');
 assert.match(kt,/MAX_OCR_BYTES = 2 \* 1024 \* 1024/);assert.match(kt,/MAX_OCR_PIXELS = 2_097_152L/);
 assert.match(kt,/inJustDecodeBounds = true/);assert.match(kt,/ocrInFlight\.compareAndSet\(false, true\)/);
 assert.match(kt,/ocrPageGeneration == generation && ocrDocumentToken == token/);
 assert.match(kt,/webView\.destroy\(\)/);assert.match(kt,/rendererTerminated \|\| isFinishing \|\| isDestroyed/);
 assert.match(vision,/CGImageSourceCopyPropertiesAtIndex/);assert.match(vision,/maxPixels = 2_097_152/);
 assert.match(vision,/tryBegin\(\)/);assert.match(vision,/completion\(nil\)/);
 assert.match(swift,/webViewWebContentProcessDidTerminate/);assert.match(swift,/didFailProvisionalNavigation/);
 assert.match(swift,/NSURLErrorCancelled/);assert.match(swift,/now - \$0 >= 60/);
 assert.match(swift,/token == activePageToken/);assert.match(swift,/isOwnedPlaybackProxy\(streamUrl\)/);
});
