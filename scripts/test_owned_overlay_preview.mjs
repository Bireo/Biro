// Actual WebGL pipeline/controller source unit contract (no GPU, media, network, file edits).
// Math oracle uses wholly synthetic quantized samples; it is NOT a GPU/video or original recovery test.
import fs from 'node:fs';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import assert from 'node:assert/strict';
const here=path.dirname(fileURLToPath(import.meta.url));
const dir=process.argv[2]||path.join(here,'..','apps','cinema_web');
const gpu=fs.readFileSync(path.join(dir,'player-webgl.js'),'utf8'), app=fs.readFileSync(path.join(dir,'app.js'),'utf8');
let passed=[];
function check(name,ok){assert.ok(ok,name);passed.push(name);}
const slice=(s,a,b)=>{const i=s.indexOf(a),j=s.indexOf(b,i+a.length);assert.ok(i>=0&&j>i);return s.slice(i,j)};
const methods=slice(gpu,'  setKnownOwnedOverlay','  resetStaticGradTracker');
const C=new Function('return class Pipeline {'+methods+'}')();
let gen=12;
const video={currentSrc:'blob:owned-fixture-A',videoWidth:320,videoHeight:180}, pipeline=new C();pipeline.video=video;
const request={authorized:true,source:video.currentSrc,rect:[120,70,80,40],alpha:.35,rgb:[1,0,0],isCurrent:()=>gen===12};
check('authorized supported known overlay',pipeline.setKnownOwnedOverlay(request));
check('exact normalized pixel box',pipeline.getKnownOwnedOverlay().box.every((v,i)=>v===[.375,70/180,.625,110/180][i]));
const negatives=[['consent',{authorized:false}],['NaN alpha',{alpha:NaN}],['opacity 1',{alpha:1}],['high opacity',{alpha:.70}],['negative coordinates',{rect:[-1,1,5,5]}],['too small',{rect:[1,1,1,1]}],['subtitle zone',{rect:[1,130,10,20]}],['oversized ROI',{rect:[0,0,320,135]}],['out of bounds',{rect:[310,10,20,10]}],['wrong source',{source:'blob:other'}],['bad RGB',{rgb:[0,2,0]}],['wrong RGB length',{rgb:[1,0]}],['fractional coordinates',{rect:[.5,1,20,20]}],['stale generation',{isCurrent:()=>false}]];
for(const [name,edit] of negatives){check('rearm '+name,pipeline.setKnownOwnedOverlay(request));check('reject '+name,!pipeline.setKnownOwnedOverlay({...request,...edit}));check('no prior layer left on '+name,!pipeline.getKnownOwnedOverlay());}
check('zero-copy precondition setup',pipeline.setKnownOwnedOverlay(request));pipeline.zeroCopyForced=true;check('protect forced zero copy',!pipeline.setKnownOwnedOverlay(request)&&!pipeline.getKnownOwnedOverlay());pipeline.zeroCopyForced=false;
check('source precondition setup',pipeline.setKnownOwnedOverlay(request));video.currentSrc='blob:other';check('source switch clears',!pipeline.getKnownOwnedOverlay());video.currentSrc=request.source;
check('size precondition setup',pipeline.setKnownOwnedOverlay(request));video.videoWidth=640;check('resolution switch clears',!pipeline.getKnownOwnedOverlay());video.videoWidth=320;
check('generation precondition setup',pipeline.setKnownOwnedOverlay(request));gen++;check('generation switch clears',!pipeline.getKnownOwnedOverlay());
// Actual app adapter: physical UI state remains distinct from compatibility auto/inpaint.
let outgoing;
new Function('webgl',slice(app,'function pushConfigToWebgl','function shouldAutoUseEmbeddedNative')+";pushConfigToWebgl({purify:{watermark_mode:'alpha_deblend'}})")({setConfig:c=>outgoing=c});
check('product adapter preserves canonical physical mode',outgoing.purify.watermark_mode==='alpha_deblend');
check('shader physical dispatch distinct from legacy',/watermark_mode === 'alpha_deblend'\s*\? 3[\s\S]{0,130}watermark_mode === 'auto_ai_inpaint'\s*\? 2/.test(gpu));
check('mode3 is physically bounded and returns original before legacy estimate',/u_knownOwnedOverlay != 0 \|\| u_watermarkMode == 3[\s\S]*?uv\.y >= 0\.76[\s\S]*?a > 0\.70[\s\S]*?lessThan\(estimate[\s\S]*?clamp\(estimate, 0\.0, 1\.0\), 0\.0\)[\s\S]*?Legacy estimate retained/.test(gpu));
// Actual event handlers, synthetic UI stubs. Reject remote/mismatched authorities, stale generations,
// native or unsupported mode, and independently test switch back to original.
const handlers=slice(app,'  // A known user-authored layer',"  $('#btnRecalibrateAlpha')");
const dynamicClear=slice(app,'function clearOwnedDynamicMaskPreview','function resetOwnedDynamicMaskPreview');
check('dynamic proof branch preserves unverified original',/u_knownOwnedOverlay == 2[\s\S]*?u_knownOwnedProofValid != 1[\s\S]*?fragColor = vec4\(src, 0\.0\); return;[\s\S]*?proof\.a > 0\.65[\s\S]*?fragColor = vec4\(src, 0\.0\); return;/.test(gpu));
const elem=(value='',checked=false)=>({value,checked,textContent:'',events:{},addEventListener(t,f){this.events[t]=f},fire(t){this.events[t]?.();}});
const els={purifyKnownOwnedConsent:elem('',true),purifyKnownOwnedRect:elem('120,70,80,40'),purifyKnownOwnedAlpha:elem('35'),purifyKnownOwnedColor:elem('#ff0000'),btnOwnedOverlayRestore:elem(),btnOwnedOverlayOriginal:elem(),purifyKnownOwnedStatus:elem()};
pipeline.active=true;pipeline.start=()=>{pipeline.running=true};
let native=false,forceNative=false,codec=false;const ownedPath='E:\\Synthetic\\owned.mp4';let active={stream:{source_kind:'local',url:ownedPath}};
const state={player:{open:true,detail:{item:{local_path:ownedPath}},streamLoadId:gen,enhancement:{purify:{watermark_mode:'off',fallback_rois:[]}}}};
new Function('$','webgl','state','videoEl','isEmbeddedNativeActive','shouldAutoUseEmbeddedNative','isWebCodecsActive','currentPlayback','currentActiveSource','webglCanvas','setTimeout','document','window','publishOwnedDynamic','ownedDynamicScope',dynamicClear+handlers)(
 s=>els[s.slice(1)],pipeline,state,video,()=>native,()=>forceNative,()=>codec,x=>x===gen,()=>active,{style:{opacity:'1'}},()=>{},{addEventListener(){}},{addEventListener(){}},()=>{},null);
const click=()=>els.btnOwnedOverlayRestore.fire('click');
click();check('actual authorized click creates local known preview',!!pipeline.getKnownOwnedOverlay()&&pipeline.running);
els.btnOwnedOverlayOriginal.fire('click');check('actual original click removes preview',!pipeline.getKnownOwnedOverlay());
const reset=()=>{els.purifyKnownOwnedConsent.checked=true;state.player.detail.item={local_path:ownedPath};active={stream:{source_kind:'local',url:ownedPath}};native=forceNative=codec=false;state.player.enhancement.purify={watermark_mode:'off',fallback_rois:[]};els.purifyKnownOwnedRect.value='120,70,80,40';};
const cases=[
 ['no consent',()=>els.purifyKnownOwnedConsent.checked=false],
 ['remote mounted sentinel',()=>{state.player.detail.item.local_path='mounted-library';active.stream.url='mounted-library'}],
 ['remote HLS URL pretending local',()=>{state.player.detail.item.local_path='https://example.invalid/a';active.stream.url='https://example.invalid/a'}],
 ['UNC mount',()=>{state.player.detail.item.local_path='\\\\NAS\\owned.mp4';active.stream.url='\\\\NAS\\owned.mp4'}],
 ['wrong active URL',()=>active.stream.url='E:\\Synthetic\\other.mp4'],
 ['wrong authority',()=>active.stream.source_kind='jellyfin'],
 ['no active source',()=>active=null],
 ['native engine',()=>native=true],['forced native',()=>forceNative=true],['WebCodecs',()=>codec=true],
 ['existing manual preview',()=>state.player.enhancement.purify.fallback_rois=[{}]],['overlapping physical preview',()=>state.player.enhancement.purify.watermark_mode='alpha_deblend'],
 ['invalid rectangle',()=>els.purifyKnownOwnedRect.value='1,170,3,3']
];
for(const [name,set] of cases){reset();set();click();check('product rejects '+name,!pipeline.getKnownOwnedOverlay());}
reset();state.player.detail.item.local_path='/storage/emulated/0/owned.mp4';active.stream.url=state.player.detail.item.local_path;click();check('POSIX local source accepted',!!pipeline.getKnownOwnedOverlay());gen++;check('live handler loses authority on next generation',!pipeline.getKnownOwnedOverlay());
// Pure compositing-domain oracle (24 moving random frames, 3200 pixels, five specified alphas).
let seed=4862;const rnd=()=>{seed=(Math.imul(seed,1664525)+1013904223)>>>0;return seed/0x100000000;};
const samples=[];
for(const alpha of [.05,.15,.35,.50,.65]){
 let before=0,after=0,maxError=0,n=0;
 for(let frame=0;frame<24;frame++)for(let i=0;i<3200;i++){
   const truth=[0,1,2].map(()=>Math.floor(rnd()*256)), w=[211,57,106];
   const observed=truth.map((x,c)=>Math.round((1-alpha)*x+alpha*w[c]));
   const inv=observed.map((x,c)=>(x-alpha*w[c])/(1-alpha));
   const corrected=inv.some(x=>x< -3/(1-alpha)||x>255+3/(1-alpha)) ? observed:inv.map(x=>Math.round(Math.max(0,Math.min(255,x))));
   truth.forEach((t,c)=>{before+=Math.abs(observed[c]-t);after+=Math.abs(corrected[c]-t);maxError=Math.max(maxError,Math.abs(corrected[c]-t));n++;});
 }
 const metric={alpha,baselineMAE:before/n,restoredMAE:after/n,improvementPercent:100*(before-after)/before,maxError,channels:n};
 samples.push(metric);check('quantized RGB bound alpha='+alpha,maxError<=1&&metric.improvementPercent>=97);
}
console.log(JSON.stringify({scope:'actual method/handler source units and ideal quantized synthetic RGB oracle only; no shader compilation, GPU or video playback claim',passed:passed.length,checks:passed,math:samples},null,2))
