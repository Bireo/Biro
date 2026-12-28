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
audio.audioTracks = [{ id: 'one', trackOrder: 1, active: true }, { id: 'two', trackOrder: 2, active: false }];
audio.activeAudioId = 'one';
const rejected = await audio.selectAudioTrack('two', { isNativeMpv: true, nativeMpvRemote: { setAudioTrack: async () => ({ ok: false, error: 'unsupported' }) } });
assert.equal(rejected.ok, false); assert.equal(audio.activeAudioId, 'one');
const nested = await audio.selectAudioTrack('two', { isNativeMpv: true, nativeMpvRemote: { setAudioTrack: async () => ({ ok: true, result: { error: 'unavailable' } }) } });
assert.equal(nested.ok, false); assert.equal(audio.activeAudioId, 'one');
const success = await audio.selectAudioTrack('two', { isNativeMpv: true, nativeMpvRemote: { setAudioTrack: async () => ({ ok: true, result: { error: 'success' } }) } });
assert.equal(success.ok, true); assert.equal(audio.activeAudioId, 'two');
let resolver;
const select = audio.selectAudioTrack('one', { isNativeMpv: true, nativeMpvRemote: { setAudioTrack: () => new Promise(r => resolver = r) } });
while (!resolver) await Promise.resolve();
audio.clear(); resolver({ ok: true }); assert.equal((await select).stale, true); assert.equal(audio.activeAudioId, null);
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
mpv.start({ initialTimePos: 12, duration: 45, speed: 1 });
mpv.paused = true;
mpv.runtime = { confirmed: true, hwdec_current: 'observed' };
assert.equal((await mpv.seekAbsolute(30)).ok, false);
assert.equal(mpv.timePos, 12); assert.equal(mpv.runtime, null);
await mpv.togglePause(); assert.equal(mpv.paused, true);
mpv.apiGet = async () => ({ ok: true, live: { running: true, time_pos: 15, runtime: { confirmed: true } } });
await mpv._pollOnce(); assert.equal(mpv.getState().runtime.confirmed, true);
mpv.apiGet = async () => { throw new Error('simulated IPC loss'); };
await mpv._pollOnce(); assert.equal(mpv.runtime, null);
mpv.stop();
let ackId;
const inbox = new LanHandoffController({ apiGet: async () => ({ok:true,handoff:{...canonical,handoff_id:'request-1'}}), apiPost: async(_,body) => {ackId=body.handoff_id;return {ok:true};} });
inbox._running=true; await inbox.pollNow(); inbox.dismiss(); await Promise.resolve(); assert.equal(ackId,'request-1');
console.log('OK native runtime IPC evidence and rejection, LAN user-decision ack');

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
