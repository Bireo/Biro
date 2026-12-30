import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { PlaybackSession } from '../apps/cinema_web/playback-session.js';
import { WebCodecsPlayer } from '../apps/cinema_web/player-webcodecs.js';
import { DecodeArbiter, buildOptimalDecodeLadder } from '../apps/cinema_web/decode-arbiter.js';

const session = new PlaybackSession();
const a = session.begin(650, 2000);
const stale = session.controller.signal;
assert.equal(session.positionSec, 650);
assert.equal(session.setTimeline(a,{originSec:648,durationSec:2000,mode:'remux'}),true);
assert.equal(session.fromLocalTime(2),650);
assert.equal(session.toLocalTime(650),2);
assert.equal(session.fromLocalDuration(0),2000);
assert.equal(session.claimRecovery(a),true);
assert.equal(session.claimRecovery(a),false);
const b = session.begin(120);
assert.equal(stale.aborted,true);
assert.equal(session.confirm(a,1000),false);
assert.equal(session.confirm(b,120),true);
assert.equal(session.close(),b+1);
assert.equal(session.current(b),false);

const app = readFileSync(new URL('../apps/cinema_web/app.js',import.meta.url),'utf8');
const nativePos = app.match(/const posSec = Math\.max\(\s*0,\s*([\s\S]*?)\n  \);/);
assert.ok(nativePos);
const resolvePos = new Function('startSecOverride','getActivePlaybackTime','return Math.max(0,'+nativePos[1]+');');
for (const x of [null, undefined, '', NaN]) assert.equal(resolvePos(x,()=>650),650);
assert.equal(resolvePos(0,()=>650),0);
assert.equal(resolvePos(23,()=>650),23);
assert.ok(app.includes("effectiveRoute === 'mpv_vulkan' ? 'vulkan'"));
assert.ok(app.includes("target === 'mpv_vulkan' ? 'vulkan'"));

const p = new WebCodecsPlayer({});
let states = [], closes = 0, drawn = [];
p._onStateChange = s=>states.push(s);
p._onTimeUpdate = t=>drawn.push(t);
p._active=true; p._playing=true; p._inputEof=true; p._clockRunning=true;
p._lastVideoEndSec=0.167; p._decodedFrames=4;p._presentedFrames=0;p._droppedFrames=0;
p._discardedPreroll=0;p._fpsWindowFrames=0;p._fpsWindowStartMs=0;p._lastTimeEmitMs=-Infinity;
p._targetSec=0;p._hasAudio=false;p._audioExhausted=false;
const frame = () => ({close(){closes++}, displayWidth:16, displayHeight:16});
for(let i=0;i<4;i++) p._videoQueue.push({frame:frame(), ptsSec:i/24,durationSec:1/24});
let clock=0;
p._getMediaClockSec=()=>clock;
p._checkDrained();
assert.equal(p._ended,false);
for(let i=0;i<4;i++){clock=i/24;p._renderDueFrame();assert.equal(p._ended,false);}
clock=0.2;p._renderDueFrame();
assert.deepEqual(states.slice(-1),['ended']);
assert.equal(closes,4);assert.equal(p._presentedFrames,4);
assert.equal(p._droppedFrames,0);
p._renderDueFrame();assert.equal(states.filter(s=>s==='ended').length,1);
p.destroy();

const ladder=buildOptimalDecodeLadder({deviceClass:'web',availableEngines:{ffmpegReady:true,hasProxyToken:true},penalties:{browser_native:20}});
const candidate=ladder.ladder.find(x=>x.engine==='browser_native');
assert.equal(candidate.rawScore-candidate.score,20);
const arb = new DecodeArbiter({getPlaybackMetrics:()=>({totalFrames:100,droppedFrames:10,stallCount:0,bufferAheadSec:4,currentTime:20,videoWidth:1080}),nowFn:()=>2000});
arb.startSession({activeEngine:'other',ladder:[{engine:'browser_native',rawScore:100,score:80},{engine:'remux_aac',rawScore:70,score:70}]});
arb.penalties.set('browser_native',20);
assert.equal(arb._pickNextEngine(),'browser_native');
const first=arb.sampleOnce();assert.equal(first.dropRate,0);
arb.stopSession();
const hdr10Ladder=buildOptimalDecodeLadder({
  deviceClass:'pc_desktop',
  codecCaps:{hevc_4k:{supported:false}},
  streamProfile:{is4k:true,isHevc:true,is10bit:true,isHdr:true,isMkvOrRemux:true,hasAudioRisk:true},
  availableEngines:{mpvReady:false,ffmpegReady:true,hasProxyToken:true,isHls:false},
});
assert.notEqual(hdr10Ladder.primary,'ffmpeg_transcode','HDR/10-bit must never auto-downgrade to 8-bit ffmpeg_transcode');
assert.equal(hdr10Ladder.ladder.some(x=>x.engine==='ffmpeg_transcode'),false,'HDR/10-bit auto ladder must exclude 8-bit transcode');
assert.equal(hdr10Ladder.primary,'remux_aac');
const winHlsLadder=buildOptimalDecodeLadder({
  deviceClass:'pc_desktop',
  codecCaps:{h264_1080p:{supported:true,smooth:true,powerEfficient:true}},
  streamProfile:{is4k:false,is2k:false,isHevc:false,is10bit:false,isHdr:false,isMkvOrRemux:false,hasAudioRisk:false},
  availableEngines:{mpvReady:true,ffmpegReady:true,hasProxyToken:true,isHls:true},
});
assert.equal(winHlsLadder.primary,'mpv_d3d11','Windows desktop with native mpv ready must default to mpv_d3d11 for 1080p HLS');
const winMp4Ladder=buildOptimalDecodeLadder({
  deviceClass:'pc_desktop',
  codecCaps:{h264_1080p:{supported:true,smooth:true,powerEfficient:true}},
  streamProfile:{is4k:false,is2k:false,isHevc:false,is10bit:false,isHdr:false,isMkvOrRemux:false,hasAudioRisk:false},
  availableEngines:{mpvReady:true,ffmpegReady:true,hasProxyToken:true,isHls:false},
});
assert.equal(winMp4Ladder.primary,'mpv_d3d11','Windows desktop with native mpv ready must default to mpv_d3d11 for MP4');
console.log('PASS PlaybackSession generation/timeline/recovery; actual 650s expression + Vulkan dispatch; WebCodecs tail drain/exact close; single penalty/window baseline; HDR/10-bit no silent 8-bit downgrade; Windows default mpv_d3d11.');
