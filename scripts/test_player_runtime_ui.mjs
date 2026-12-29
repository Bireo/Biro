// Deterministic UI contract, no media, network, GPU, or user profile.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {test} from 'node:test';
import {playbackEvidence,renderPlaybackEvidence,whisperPresentation,purifyExportPresentation,resetSingleOperationConsent,packDeploymentPresentation,packCollectionPresentation} from '../apps/cinema_web/player-runtime-ui.js';

test('idle: preferences are not proof; absent evidence is unknown',() => {
 const e=playbackEvidence({request:{super_res:'span_onnx',interp:'rife_lite_half_scale'}});
 assert.match(e.sr,/已请求.*SPAN.*实际：未知/);assert.match(e.interp,/已请求/);assert.equal(e.timing,'未知');
});
test('native plans and generic filters never confirm neural model or display bit depth',() => {
 const e=playbackEvidence({mode:'native',request:{super_res:'span_onnx',interp:'rife_lite_half_scale'},
   runtime:{confirmed:true,current_vo:'gpu-next',hwdec_current:'d3d11va',active_vf:[{name:'vapoursynth'},{name:'lavfi',enabled:false}],active_shaders:['C:/private/secret.glsl'],output_transfer:'pq',output_primaries:'bt.2020'}});
 assert.match(e.route,/gpu-next.*d3d11va.*滤镜 1 \/ 着色器 1/);assert.match(e.sr,/实际：未知/);
 assert.match(e.hdr,/pq.*bt\.2020.*屏幕位深未知/);assert.doesNotMatch(JSON.stringify(e),/secret|16-bit|已生效/);
});
test('old telemetry, disabled pipeline or stale source produce no invented metrics',()=>{
 for (const [mode,webgl] of [['webgl',{webglActive:true,renderMs:0.7,fps:60,sourceFps:24}],['webcodecs',{webglActive:true,uniqueVideoFrames:10,effectiveSrMode:'rife'}],['webgl',{webglActive:true,uniqueVideoFrames:0,effectiveSrMode:'rife',sourceFps:24}]]){
   const e=playbackEvidence({mode,webgl});assert.equal(e.timing,'未知');assert.equal(e.cadence,'未知');
 }
});
test('confirmed WebGL frames distinguish a fallback, absent timer, and zero synthetic frames',()=>{
 const webgl={webglActive:true,uniqueVideoFrames:10,syntheticFrames:0,effectiveSrMode:'fsr_easu',effectiveInterp:'temporal_smooth',presentFps:59.7,sourceFps:null,cpuSubmitMs:0,gpuMs:1.25,gpuTimingValid:false};
 const e=playbackEvidence({mode:'webgl',request:{super_res:'rtx_vsr',interp:'rife_lite_half_scale'},webgl});
 assert.match(e.sr,/已降级.*RTX VSR.*FSR/);assert.match(e.interp,/已请求.*实际：未知/);
 assert.match(e.frames,/合成帧 0/);assert.match(e.timing,/CPU 提交 0 ms · GPU 未知/);assert.match(e.cadence,/59.7 fps.*片源估计 未知/);
 const f=playbackEvidence({mode:'webgl',request:{super_res:'fsr_easu',interp:'rife_lite_half_scale'},webgl:{...webgl,syntheticFrames:2,gpuTimingValid:true}});
 assert.match(f.sr,/已生效/);assert.match(f.interp,/已降级/);assert.match(f.timing,/GPU 1.25 ms/);
});
test('failure differs from unsupported / not yet observed',()=>{
 const e=playbackEvidence({mode:'webgl',request:{super_res:'fsr_easu'},webgl:{webglActive:true,uniqueVideoFrames:1,effectiveSrMode:null,srState:'failed'}});
 assert.match(e.sr,/失败/);
});
test('web dropped zero only if valid frame counter; trust is not model execution',()=>{
 const e=playbackEvidence({mode:'web',quality:{totalVideoFrames:10,droppedVideoFrames:0},packs:[{installed:true},{trust_status:'legacy_unverified'},{trust_status:'invalid'}]});
 assert.match(e.frames,/总帧 10 · 丢帧 0/);assert.match(e.packs,/旧包未核验 1.*校验失败 1.*状态未知 1/);assert.doesNotMatch(e.packs,/清单已校验/);
});
test('HTML preserves navigation hooks and defaults privacy/authority to off; render uses text only', async()=>{
 const html=await readFile(new URL('../apps/cinema_web/index.html',import.meta.url),'utf8');
 for (const id of ['popoverAi','popoverDecode','popoverPurify','popoverTracks','btnCancelWhisperJob','whisperSubActions','runtimeEvidencePanel']) assert.equal(html.split('id="'+id+'"').length,2);
 for (const id of ['whisperOnlineConsent','purifyAuthorizedMedia']) {const el=html.match(new RegExp('<input\\b[^>]*id="'+id+'"[^>]*>'))?.[0];assert.ok(el);assert.doesNotMatch(el,/\bchecked\b/);}
 const r=playbackEvidence();const nodes={};for(const key in r){const id='runtimeEvidence-'+key;assert.equal(html.split('id="'+id+'"').length,2);nodes[id]={textContent:''};}
 renderPlaybackEvidence({getElementById:id=>nodes[id]}, {mode:'native',runtime:{hwdec_current:'<img onerror="unsafe">' }});assert.doesNotMatch(nodes['runtimeEvidence-route'].textContent,/img/);
 assert.match(html,/8 位有损重编码/);assert.doesNotMatch(html,/16-bit 无损|120FPS|4K 硬解就绪/);
});

test('pinned manifest is not a verified installation; display all actual trust groups',()=>{
 const e=playbackEvidence({packs:['pinned_unverified','legacy_unverified','trusted_verified','missing','incomplete','invalid'].map(trust_status=>({trust_status}))});
 for(const msg of ['文件已核验 1','清单已固定、文件待验 1','旧包未核验 1','未安装 1','不完整 1','校验失败 1']) assert.ok(e.packs.includes(msg));
});
test('real WebGL keys: native RIFE is not WebGL interpolation; name the measured fallback',()=>{
 const e=playbackEvidence({mode:'webgl',request:{super_res:'art_cnn_c4_f32',interp:'rife_lite_half_scale'},webgl:{webglActive:true,effectiveSrMode:'spatial_fsr_fallback',effectiveInterp:'webgl_optical_flow',hdrOutputMode:'sdr_canvas',uniqueVideoFrames:6,syntheticFrames:2}});
 assert.match(e.sr,/已降级.*实际：WebGL 空域/);assert.match(e.interp,/已降级.*实际：WebGL 光流/);assert.match(e.hdr,/SDR 画布/);
});

test('platform bypass, output size and valid counters never invent screen capability',()=>{
 const mode='web';const request={super_res:'span_onnx',interp:'rife_lite_half_scale',hdr_mode:'rtx_video_hdr'};
 const bypass=playbackEvidence({mode,request,webgl:{effectiveSrMode:'platform_bypass',uniqueVideoFrames:0,videoW:1920,videoH:1080}});
 assert.match(bypass.sr,/已降级.*平台旁路/);assert.match(bypass.interp,/已降级.*关闭/);assert.match(bypass.resolution,/1920×1080/);
 assert.doesNotMatch(bypass.hdr,/HDR已生效/);
 const fallback=playbackEvidence({mode:'web',request,webgl:{effectiveSrMode:'native_unconfirmed',autoDowngraded4kSr:true}});
 assert.match(fallback.sr,/已降级.*4K 预设回退/);
 const native=playbackEvidence({mode:'native',runtime:{current_vo:'gpu-next',hwdec_current:'no',video_out_w:3840,video_out_h:2160,gpu_api_option:'vulkan'}});
 assert.match(native.route,/硬解 关闭/);assert.match(native.resolution,/3840×2160/);assert.match(native.device,/vulkan.*非显卡或推理证明/);
 const idle=playbackEvidence({mode:'idle',request:{super_res:'off'},webgl:{presentFps:60,videoW:1920,videoH:1080},runtime:{current_vo:'gpu-next'}});
 assert.equal(idle.route,'等待本次视频');assert.equal(idle.resolution,'未知');assert.equal(idle.cadence,'未知');assert.match(idle.sr,/已请求.*关闭.*实际：未知/);
});
test('whisper success only labels the actual language and complete translation status',()=>{
 for(const [actual_mode,translation_state,label] of [['original','not_authorized','AI 原语字幕'],['original','not_needed','AI 原语字幕'],['original','unavailable','AI 原语字幕'],['partial','partial','AI 部分翻译字幕'],['zh','completed','AI 中文字幕'],['bilingual','completed','AI 双语字幕']]){
  const p=whisperPresentation({status:'completed',actual_mode,translation_state,cue_count:3,language:actual_mode==='original'?'en':'mul'});
  assert.equal(p.label,label);assert.match(p.status,/3 条/);
 }
 for(const j of [{status:'completed',mode:'bilingual'},{status:'completed',actual_mode:'zh',translation_state:'not_authorized'},{status:'completed',actual_mode:'bilingual',translation_state:'unavailable'}]){
  const p=whisperPresentation(j);assert.equal(p.label,'AI 字幕（语言未确认）');assert.equal(p.language,'und');assert.doesNotMatch(p.status,/AI 双语字幕|AI 中文字幕/);
 }
 assert.equal(whisperPresentation({status:'cancelled', actual_mode:'bilingual'}).status,'已取消');
 assert.equal(whisperPresentation({status:'failed',error:'C:\\private\\title.mp4'}).status,'失败');
 assert.equal(whisperPresentation({status:'transcribing',progress:10}).status,'本地转录中 10%');
});
test('export verification needs all actual output fields; jobs have no fake success',()=>{
 const actual={state:'done',output_verified:true,output_codec:'h264',output_pixel_format:'yuv420p',output_bit_depth:8,lossless:false};
 const pass=purifyExportPresentation(actual);assert.equal(pass.verified,true);assert.match(pass.text,/已导出并核验.*8 位有损/);
 for(const status of [{state:'done'}, {...actual,output_verified:false}, {...actual,lossless:true}, {...actual,output_bit_depth:16}, {...actual,output_pixel_format:'yuv420p10le'}, {...actual,output_codec:'hevc'}]) {
  const p=purifyExportPresentation(status);assert.equal(p.verified,false);assert.match(p.text,/未独立核验/);
 }
 assert.match(purifyExportPresentation({state:'error'}).text,/失败/);
 assert.match(purifyExportPresentation({state:'cancelled'}).text,/取消/);
 assert.match(purifyExportPresentation({state:'running',progress_pct:33}).text,/33%/);
});
test('unconsumed permission is discarded on media change; no mutation of other controls',()=>{
 const boxes={whisperOnlineConsent:{checked:true},purifyAuthorizedMedia:{checked:true},anotherToggle:{checked:true}};
 resetSingleOperationConsent({getElementById:id=>boxes[id]});
 assert.equal(boxes.whisperOnlineConsent.checked,false); assert.equal(boxes.purifyAuthorizedMedia.checked,false);assert.equal(boxes.anotherToggle.checked,true);
 resetSingleOperationConsent(null);
});

test('pack presence, source digest, and enabled runtime stay distinct across all pack types',()=>{
 const cache={id:'whisper-ai-sub',installed:true,installed_files:2,total_files:2,new_install_allowed:true,trust_status:'pinned_unverified',runtime_verified:false};
 const trusted={...cache,id:'ffmpeg-core',trust_status:'trusted_verified',runtime_verified:true};
 const legacy={...cache,id:'legacy',new_install_allowed:false,trust_status:'legacy_unverified'};
 const invalid={...trusted,id:'invalid',trust_status:'invalid'};
 assert.deepEqual(packDeploymentPresentation(cache),{complete:true,verified:false,canInstall:true,hasFiles:true,enableCached:true,actionLabel:'核验并启用'});
 assert.equal(packDeploymentPresentation(trusted).verified,true);
 assert.equal(packDeploymentPresentation(legacy).enableCached,false);
 assert.equal(packDeploymentPresentation(invalid).verified,false);
 const partial={...trusted,installed:false,installed_files:1};
 assert.equal(packDeploymentPresentation(partial).verified,false);
 assert.equal(packDeploymentPresentation(partial).hasFiles,true);
 assert.deepEqual(packCollectionPresentation([cache,legacy]),{verified:0,cached:2,ready:false,label:'检测到 2 项缓存 · 待核验'});
 assert.deepEqual(packCollectionPresentation([trusted,invalid,partial]),{verified:1,cached:2,ready:true,label:'可信部署 1 项 · 待核验 2 项'});
 assert.equal(packCollectionPresentation([]).ready,false);
});
test('personal center and resource settings preserve conservative status and disable semantics',async()=>{
 const hub=await readFile(new URL('../apps/cinema_web/hub-ui.js',import.meta.url),'utf8');
 const app=await readFile(new URL('../apps/cinema_web/app.js',import.meta.url),'utf8');
 assert.match(hub,/packCollectionPresentation\(state\.packsData\?\.packs\)/);
 assert.doesNotMatch(hub,/AI 消除(?:已)?就绪/);
 assert.match(app,/已停用资源包；现有下载缓存保留，可重新核验启用/);
 assert.doesNotMatch(app,/已卸载资源包（清理/);
 assert.match(app,/deployment\.enableCached/);
});
