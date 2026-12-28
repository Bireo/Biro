// Isolated browser-controller regressions; no actual network or user's media.
import fs from 'node:fs';
import assert from 'node:assert/strict';
const moduleOf = async path => import('data:text/javascript;base64,' + Buffer.from(fs.readFileSync(new URL('../' + path, import.meta.url), 'utf8')).toString('base64'));
const { SubtitleController, AudioTrackController, DlnaRemoteController, LanHandoffController, normalizeHandoffPayload, NativeMpvRemoteController, PlayerAutoPilot } = await moduleOf('apps/cinema_web/player-extras.js');
const { DanmakuOverlay } = await moduleOf('apps/cinema_web/player-danmaku.js');

const sub = new SubtitleController({});
sub.prefs = { enabled: true, delaySec: 0 }; sub.activeTrackId = 'local';
sub.cues = [{ start: 0, end: 120, text: 'long', html: 'long' }, ...Array.from({ length: 13 }, (_, i) => ({ start: i + 1, end: i + 1.25, text: 'short' }))];
let shown = [];
sub._renderCues = cues => shown = cues;
sub.sync(20, true); assert.deepEqual(shown.map(c => c.text), ['long']);
sub.sync(120, true); assert.deepEqual(shown, []);
const pending = {};
globalThis.fetch = (url, opts) => new Promise(resolve => pending[url] = () => resolve({ ok: true, text: async () => 'WEBVTT\n\n00:00:01.000 --> 00:00:03.000\nself-made\n' }));
sub.videoEl = { currentTime: 1 }; sub._savePrefs = () => {}; sub._emitChange = () => {};
sub.setTracks([{ id: 'a', kind: 'remote', url: 'a' }, { id: 'b', kind: 'remote', url: 'b' }]);
const pa = sub.selectTrack('a'), pb = sub.selectTrack('b'); pending.b(); await pb; pending.a(); await pa;
assert.equal(sub.activeTrackId, 'b');
const pOff = sub.selectTrack('a'); await sub.selectTrack('off'); pending.a(); await pOff; assert.equal(sub.activeTrackId, 'off');
const ai = await sub.loadVttText('Original', 'WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nour own cue', { language: 'und' });
assert.equal(ai.language, 'und');
console.log('OK subtitle overlap, end boundary, delayed cancellation, off, actual language');

const audio = new AudioTrackController();
audio.audioTracks = [{ id: 'one', kind:'mpv', nativeId:11, active: true }, { id: 'two', kind:'mpv', nativeId:23, active: false }];
audio.activeAudioId = 'one';
const rejected = await audio.selectAudioTrack('two', { isNativeMpv: true, nativeMpvRemote: { setAudioTrack: async () => ({ ok: false, error: 'unsupported' }) } });
assert.equal(rejected.ok, false); assert.equal(audio.activeAudioId, 'one');
const nested = await audio.selectAudioTrack('two', { isNativeMpv: true, nativeMpvRemote: { setAudioTrack: async () => ({ ok: true, result: { error: 'unavailable' } }) } });
assert.equal(nested.ok, false); assert.equal(audio.activeAudioId, 'one');
const success = await audio.selectAudioTrack('two', { isNativeMpv: true, nativeMpvRemote: { setAudioTrack: async id => ({ ok: true, result: { error: 'success', confirmed_track:id } }) } });
assert.equal(success.ok, true); assert.equal(audio.activeAudioId, 'two');
let resolver;
const select = audio.selectAudioTrack('one', { isNativeMpv: true, nativeMpvRemote: { setAudioTrack: () => new Promise(r => resolver = r) } });
while (!resolver) await Promise.resolve();
audio.clear(); resolver({ ok: true,result:{error:'success',confirmed_track:11} }); assert.equal((await select).stale, true); assert.equal(audio.activeAudioId, null);
console.log('OK native audio fail, nested IPC failure, success, old-session result');

let allow = false;
const dlna = new DlnaRemoteController({ apiPost: async (_, b) => ({ ok: allow, error: 'unsupported' }) });
dlna.session = { controlUrl: 'no-network', paused: false, positionSec: 20, durationSec: 100 };
for (const action of ['pause', 'play', 'seek', 'stop']) {
  const result = await dlna.sendControl(action, 50);
  assert.equal(result.ok, false); assert.equal(dlna.session.paused, false); assert.equal(dlna.session.positionSec, 20);
}
allow = true; await dlna.sendControl('pause'); assert.equal(dlna.session.paused, true);
await dlna.sendControl('stop'); assert.equal(dlna.session, null);
const canonical = { protocol_version: 1, sender_device_id: 'device', media_id: 'm', title: 'Test', candidate: { url: 'https://example.invalid/self-made.mp4' }, position_ms: 650000, selected_audio_track: 'one' };
const handoff = new LanHandoffController({ apiGet: async () => ({ ok: true, handoff: canonical }) }); handoff._running = true;
const normalized = await handoff.pollNow();
assert.equal(normalized.position_sec, 650); assert.equal(normalized.media_id, 'm'); assert.equal(normalized.selected_audio_track, 'one');
assert.equal(normalizeHandoffPayload({ ...canonical, protocol_version: 22 }), null);
assert.equal(normalizeHandoffPayload({ stream_url: 'file:///no-actual-file', position_sec: 1 }), null);
assert.equal(normalizeHandoffPayload({ stream_url: 'https://example.invalid/legacy.mp4', position_sec: 12 }).position_sec, 12);
console.log('OK DLNA rejects without changing state; LAN v1 and flat legacy payload');

globalThis.window = { devicePixelRatio: 1 };
const ctx = { setTransform() {}, clearRect() {}, measureText() { return { width: 30 }; }, fillText() {} };
const canvas = { getContext() { return ctx; }, getBoundingClientRect() { return { width: 1280, height: 720 }; }, style: {}, width: 1280, height: 720 };
let clock = { currentTime: 10.1, paused: false };
const dm = new DanmakuOverlay(canvas, null); dm.setTimeProvider(() => clock); dm.density = 1;
dm.load([{ time_sec: 10, text: 'self-made' }]); let fired = [];
dm._spawn = c => fired.push(c.text);
dm._render(0.016); clock.currentTime = 15; dm._render(0.016); clock.currentTime = 9.9; dm._render(0.016); clock.currentTime = 10.1; dm._render(0.016);
assert.deepEqual(fired, ['self-made', 'self-made']);
dm._render(0.016); assert.equal(fired.length, 2);
dm.seekTo(9.8); clock.currentTime = 10.1; dm._render(0.016); assert.equal(fired.length, 3);
dm.load([{ time_sec: 10, text: 'new episode' }]); dm._render(0.016);
assert.equal(fired.at(-1), 'new episode');
console.log('OK danmaku backward seek, explicit seek, no repeated cues, episode reload');

// Runtime evidence expires on native IPC failure or replacement; no false control success.
const mpv = new NativeMpvRemoteController({ apiPost: async () => ({ ok: false }) });
mpv._schedulePoll = () => {};
mpv._emitState = () => {};
mpv.start({ embedded:true, session:{session_id:'runtime-a'}, initialTimePos: 12, duration: 45, speed: 1 });
mpv.paused = true;
mpv.runtime = { confirmed: true, hwdec_current: 'observed' };
assert.equal((await mpv.seekAbsolute(30)).ok, false);
assert.equal(mpv.timePos, 12); assert.equal(mpv.runtime, null);
await mpv.togglePause(); assert.equal(mpv.paused, true);
mpv.apiGet = async () => ({ ok: true, live: { running: true, session:{session_id:'runtime-a'}, time_pos: 15, runtime: { confirmed: true } } });
await mpv._pollOnce(); assert.equal(mpv.getState().runtime.confirmed, true);
mpv.apiGet = async () => { throw new Error('simulated IPC loss'); };
await mpv._pollOnce(); assert.equal(mpv.runtime, null);
mpv.stop();
let ackId;
const inbox = new LanHandoffController({ apiGet: async () => ({ok:true,handoff:{...canonical,handoff_id:'request-1'}}), apiPost: async(_,body) => {ackId=body.handoff_id;return {ok:true};} });
inbox._running=true; await inbox.pollNow(); inbox.dismiss(); await Promise.resolve(); assert.equal(ackId,'request-1');
console.log('OK native runtime IPC evidence and rejection, LAN user-decision ack');

const nativeReports=[];
let playbackReply={ok:false}, nativeStopped=null;
const readinessMpv=new NativeMpvRemoteController({apiGet:async()=>playbackReply,apiPost:async(_,body)=>({ok:true,result:{error:'success',session_id:body.expected_session_id}}),
  onSyncProgress:(t,d)=>nativeReports.push([t,d]),onStopped:s=>nativeStopped=s});
readinessMpv._schedulePoll=()=>{};
readinessMpv.start({embedded:true,session:{session_id:'readiness-1'},initialTimePos:30,duration:100});
assert.equal(readinessMpv.getDisplayTime(),30);
assert.equal(readinessMpv.hasPlaybackEvidence(),false);
readinessMpv.videoW=1920;readinessMpv.videoH=1080;readinessMpv.outW=1920;readinessMpv.outH=1080;readinessMpv.fps=60;
readinessMpv.start({embedded:true,session:{session_id:'readiness-2'},initialTimePos:0,duration:100});
assert.deepEqual([readinessMpv.videoW,readinessMpv.videoH,readinessMpv.outW,readinessMpv.outH,readinessMpv.fps],[0,0,0,0,0]);
const realNativeSample=(t,more={})=>({ok:true,live:{running:true,session:{session_id:readinessMpv.session?.session_id},time_pos:t,duration:100,paused:false,
  core_idle:false,paused_for_cache:false,vo_configured:true,video_w:1920,video_h:1080,video_out_w:1920,video_out_h:1080,
  runtime:{confirmed:true},...more}});
playbackReply=realNativeSample(0);await readinessMpv._pollOnce();assert.equal(readinessMpv.hasPlaybackEvidence(),false);
playbackReply=realNativeSample(.3);await readinessMpv._pollOnce();assert.equal(readinessMpv.hasPlaybackEvidence(),true);
playbackReply=realNativeSample(.6,{paused_for_cache:true});await readinessMpv._pollOnce();assert.equal(readinessMpv.hasPlaybackEvidence(),false);
playbackReply=realNativeSample(.7,{video_out_w:null,video_out_h:null,vo_configured:false});await readinessMpv._pollOnce();assert.equal(readinessMpv.hasPlaybackEvidence(),false);
playbackReply=realNativeSample(.8);await readinessMpv._pollOnce();assert.equal(readinessMpv.hasPlaybackEvidence(),true);
await readinessMpv.seekAbsolute(0);assert.equal(readinessMpv.getState().timePosConfirmed,false);assert.equal(readinessMpv.hasPlaybackEvidence(),false);
playbackReply=realNativeSample(0,{paused:true});readinessMpv._lastProgressSyncAt=0;await readinessMpv._pollOnce();
assert.equal(nativeReports.at(-1)[0],0);
playbackReply={ok:true,live:{running:false,time_pos:0,duration:100}};await readinessMpv._pollOnce();
assert.equal(nativeStopped.timePos,0);assert.equal(nativeStopped.confirmedPlayback,true);
readinessMpv.start({embedded:true,session:{session_id:'readiness-3'},initialTimePos:40,duration:100});
let releaseOldPoll;
readinessMpv.apiGet=()=>new Promise(resolve=>releaseOldPoll=resolve);
const oldPoll=readinessMpv._pollOnce();
readinessMpv.start({embedded:true,session:{session_id:'readiness-4'},initialTimePos:0,duration:100});
releaseOldPoll(realNativeSample(90,{session:{session_id:'readiness-3'}}));await oldPoll;
assert.equal(readinessMpv.getState().confirmedTimePos,null);assert.equal(readinessMpv.hasPlaybackEvidence(),false);
readinessMpv.apiGet=async()=>realNativeSample(0);await readinessMpv._pollOnce();
readinessMpv.apiGet=async()=>realNativeSample(.3);await readinessMpv._pollOnce();assert.equal(readinessMpv.hasPlaybackEvidence(),true);
readinessMpv.apiGet=async()=>{throw new Error('synthetic IPC loss')};await readinessMpv._pollOnce();
assert.equal(readinessMpv.runtime,null);assert.equal(readinessMpv.hasPlaybackEvidence(),false);readinessMpv.stop();
console.log('OK native readiness current IPC clock advance, actual video output, cache/VO gate, zero rewind, stale generation');

// Native ratio control: backend ACK needs a genuine observed mode, not the launch
// request or a generic success. Race results from previous sessions/intent are inert.
let aspectLive = 'contain', aspectResponseMode = 'contain', aspectCalls = [], aspectResult = null;
const aspect = new NativeMpvRemoteController({
  apiGet: async () => ({ ok: true, live: { running: true, session:{session_id:'aspect-1'}, aspect_mode: aspectLive, time_pos: 12, speed: 1.25 } }),
  apiPost: async (url, payload) => {
    aspectCalls.push([url, payload]);
    if (url.endsWith('/hot-update')) return aspectResult || { ok: true, running: true, applied: true,
      session: { session_id:payload.expected_session_id, requested_aspect_mode: payload.aspect_mode, effective_aspect_mode: aspectResponseMode } };
    return { ok: true };
  },
});
aspect._schedulePoll = () => {};
aspect.start({ embedded: true, initialTimePos: 12, duration: 30, speed: 1.25, volume: 62,
  session: { session_id:'aspect-1', requested_aspect_mode: 'contain', effective_aspect_mode: 'contain' } });
assert.equal(aspect.getState().requestedAspectMode, 'contain');
assert.equal(aspect.getState().effectiveAspectMode, null);
await aspect._pollOnce();
assert.equal(aspect.getState().effectiveAspectMode, 'contain');
for (const mode of ['cover', 'fill', 'contain']) {
  aspectResponseMode = mode;
  const command = aspect.setAspectMode(mode);
  assert.equal(aspect.getState().aspectPending, true);
  assert.equal(aspect.getState().requestedAspectMode, mode);
  const result = await command;
  assert.equal(result.ok, true);
  assert.equal(result.effectiveAspectMode, mode);
  assert.equal(result.aspectPending, false);
  assert.deepEqual(aspectCalls.at(-1), ['/api/native-player/hot-update', { aspect_mode: mode,expected_session_id:'aspect-1' }]);
}
assert.equal(aspect.speed, 1.25); assert.equal(aspect.volume, 62); assert.equal(aspect.timePos, 12);
assert.equal((await aspect.setAspectMode('stretch')).error, 'invalid_aspect_mode');
aspectResult = { ok: true, applied: true, running: true, session: { session_id:'aspect-1',requested_aspect_mode: 'fill' } };
assert.equal((await aspect.setAspectMode('fill')).ok, false);
assert.equal(aspect.getState().requestedAspectMode, 'contain');
assert.equal(aspect.getState().effectiveAspectMode, null);
aspectResult = { ok: true, applied: false, running: true, needs_relaunch: true,
  session: { session_id:'aspect-1',requested_aspect_mode: 'fill', effective_aspect_mode: 'cover' } };
assert.equal((await aspect.setAspectMode('fill')).error, 'native_aspect_relaunch_required');
assert.equal(aspect.getState().effectiveAspectMode, 'cover');
assert.equal(aspect.getState().requestedAspectMode, 'cover');
aspectResult = null; aspectResponseMode = 'fill';
let releaseAspectPoll;
aspect.apiGet = () => new Promise(resolve => releaseAspectPoll = resolve);
const oldAspectPoll = aspect._pollOnce();
assert.equal((await aspect.setAspectMode('fill')).ok, true);
releaseAspectPoll({ ok: true, live: { running: true,session:{session_id:'aspect-1'}, aspect_mode: 'cover', time_pos: 12 } });
await oldAspectPoll;
assert.equal(aspect.getState().effectiveAspectMode, 'fill');
let finishAspectWrite; aspect.apiPost = (_, payload) => new Promise(resolve => {
  finishAspectWrite = () => resolve({ ok: true, running: true,
    session: { session_id:payload.expected_session_id,requested_aspect_mode: payload.aspect_mode, effective_aspect_mode: payload.aspect_mode } });
});
const oldSessionAspect = aspect.setAspectMode('cover');
while (!finishAspectWrite) await Promise.resolve();
aspect.start({ embedded:true, session:{session_id:'aspect-2'}, aspectMode:'contain' });
finishAspectWrite(); assert.equal((await oldSessionAspect).stale, true);
assert.equal(aspect.getState().requestedAspectMode, 'contain');
assert.equal(aspect.getState().effectiveAspectMode, null);
let pendingAspectWrites = [];
aspect.apiPost = (_, payload) => new Promise(resolve => pendingAspectWrites.push({ payload, resolve }));
const a1 = aspect.setAspectMode('cover');
while (!pendingAspectWrites.length) await Promise.resolve();
const a2 = aspect.setAspectMode('fill');
const a3 = aspect.setAspectMode('contain');
assert.equal(pendingAspectWrites.length, 1);
pendingAspectWrites[0].resolve({ ok: true, running: true, session: { session_id:'aspect-2',effective_aspect_mode: 'cover' } });
assert.equal((await a1).stale, true);
assert.equal((await a2).stale, true);
while (pendingAspectWrites.length < 2) await Promise.resolve();
assert.deepEqual(pendingAspectWrites[1].payload, { aspect_mode:'contain',expected_session_id:'aspect-2' });
pendingAspectWrites[1].resolve({ ok: true, running: true, session: { session_id:'aspect-2',effective_aspect_mode: 'contain' } });
assert.equal((await a3).ok, true);
assert.equal(aspect.getState().aspectPending, false);
assert.equal(aspect.getState().effectiveAspectMode, 'contain');
aspectLive = null; aspect.apiGet = async () => ({ ok: true, live: { running:true,session:{session_id:'aspect-2'},aspect_mode:aspectLive } });
await aspect._pollOnce(); assert.equal(aspect.getState().effectiveAspectMode, null);
aspect.stop(); assert.equal((await aspect.setAspectMode('fill')).error, 'native_not_active');
aspect.start({ embedded:true,session: { session_id: 'synthetic-session-a', requested_aspect_mode: 'contain' } });
let aspectSessionReply = 'synthetic-session-a';
aspect.apiPost = async (url, payload) => {
  assert.equal(url, '/api/native-player/hot-update');
  aspectCalls.push([url,payload]);
  return { ok: true, running: true, session: { session_id: aspectSessionReply, effective_aspect_mode: 'cover' } };
};
assert.equal((await aspect.setAspectMode('cover')).ok, true);
assert.deepEqual(aspectCalls.at(-1)[1], { aspect_mode: 'cover', expected_session_id: 'synthetic-session-a' });
await aspect.hotUpdate({ split_compare: .6 });
assert.deepEqual(aspectCalls.at(-1)[1], { split_compare: .6, expected_session_id: 'synthetic-session-a' });
assert.equal(aspect.getState().requestedAspectMode, 'cover');
assert.equal(aspect.getState().effectiveAspectMode, 'cover');
aspectSessionReply = 'synthetic-session-b';
assert.equal((await aspect.setAspectMode('cover')).ok, false);
assert.equal(aspect.getState().effectiveAspectMode, null);
assert.equal(aspect.session.session_id, 'synthetic-session-a');
aspect.stop();
console.log('OK native ratio contain/cover/fill actual ACK, failure rollback, no speed/volume overwrite, stale poll/session, coalesced rapid changes');


// Never synthesize unavailable measurements or schedule background prefetch.
let counters = { totalVideoFrames: 100, droppedVideoFrames: 1 };
let context = { engine: 'mpv_vulkan', playing: true, episodeKey: 'one', streamGeneration: 1,
  currentTime: 80, duration: 120, specs: {fps:null}, enhancement: {}, displayFps:null,
  renderMs:null, cacheSpeedKbps:null, platformRuntime:{lifecycle:'active'}, nextEpisodeUrl:'https://example.invalid/self-made.mp4'};
const requests = [];
const ap = new PlayerAutoPilot({videoEl:{getVideoPlaybackQuality:()=>counters},getPlaybackContext:()=>context,
  apiPost: async (path,body)=>{requests.push(path);return {ok:true,proxy_url:'/local/mocked'};}});
ap._running=true;
let telemetry=ap._collectTelemetry(context);
assert.equal(telemetry.measured,false);assert.equal(telemetry.payload.video_fps,null);assert.equal(telemetry.totalFrames,null);
context={...context,platformRuntime:{lifecycle:'background',reduceBackgroundWork:true}};
await ap.tick();assert.deepEqual(requests,[]);
context={...context,engine:'hls_mse',specs:{fps:24},displayFps:60,renderMs:5,cacheSpeedKbps:4000,platformRuntime:{lifecycle:'active'},currentTime:20};
ap._collectTelemetry(context);
counters={totalVideoFrames:124,droppedVideoFrames:2};
telemetry=ap._collectTelemetry(context);assert.equal(telemetry.measured,true);assert.equal(telemetry.droppedFrames,1);
context={...context,episodeKey:'other',streamGeneration:2};
assert.equal(ap._collectTelemetry(context).measured,false);
context={...context,currentTime:80,nextEpisodeUrl:'https://example.invalid/next.mp4',nextEpisodeKey:'next'};
const pre=await ap.checkPreload(80,120,context);assert.equal(pre.proxy_url,'/local/mocked');
ap.stop();
console.log('OK autopilot unknown telemetry never fabricated, real deltas, background gating, session-safe prefetch');
