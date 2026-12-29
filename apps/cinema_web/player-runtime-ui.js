// Per-session, display-only evidence. Never infer a model from a requested profile,
// pack availability, GPU brand, elapsed wall time, or a generic VapourSynth filter.
const NA = '未知';
const names = Object.freeze({
  off:'关闭', original:'原画', native:'原画', none:'无', fsr_easu:'FSR EASU', fsr:'FSR',
  artcnn_dml_c4f16:'ArtCNN C4F16 DirectML 2×',artcnn_dml_c4f32:'ArtCNN C4F32 DirectML 2×',
  art_cnn_c4_f32:'ArtCNN C4F32', anime4k_large:'Anime4K Large', rtx_vsr:'RTX VSR',
  spatial_fsr_fallback:'WebGL 空域缩放（FSR 路径）', webgl_optical_flow:'WebGL 光流插值', webgl_cnn:'WebGL CNN（具体模型未知）',
  sdr_canvas:'SDR 画布', native_unconfirmed:'原生输出未确认', platform_bypass:'原生播放（平台旁路）',
  span_onnx:'SPAN', animejanai_onnx:'AnimeJaNai', temporal_smooth:'显示平滑',
  rife_lite_half_scale:'RIFE 插帧', rife:'RIFE', film_like:'电影节奏',
});
const statuses = Object.freeze({off:'关闭',requested:'已请求',effective:'已生效',degraded:'已降级',failed:'失败',unknown:NA});
const off = (key) => key === 'off' || key === 'none';
// Do not display paths, media names, URLs, or arbitrary driver errors in diagnostics.
const safeToken = (x) => typeof x === 'string' && /^[\w .:()+/×→-]{1,80}$/u.test(x) && !/[\\/:]/.test(x)
  && !/\.(?:glsl|vpy|onnx|bin|dll|exe|mp4|mkv)$/i.test(x) ? x : '';
const label = (x) => Object.hasOwn(names,x) ? names[x] : safeToken(x) || NA;
const valid = (n) => typeof n === 'number' && Number.isFinite(n) && n >= 0;
const nfmt = (n, unit='', positive=false) => valid(n) && (!positive || n>0) ? String(Number(n.toFixed(2)))+unit : NA;
const resolution = (w,h) => valid(w)&&valid(h)&&w>0&&h>0 ? Math.round(w)+'×'+Math.round(h) : NA;
const known = (s) => s && s !== NA ? s : NA;
function effect(request, actual, status, detail) {
  const req = request ? label(request) : NA;
  let st;
  if (status === 'failed') st = 'failed';
  else if (request && off(request) && actual && off(actual)) st = 'off';
  else if ((status === 'degraded' && actual) || (request && actual && off(request)!==off(actual))) st = 'degraded';
  else if (actual && !off(actual)) st = 'effective';
  else if (request) st = 'requested';
  else st = 'unknown';
  const observed = actual ? label(actual) : NA;
  return statuses[st]+' · 请求：'+req+'；实际：'+observed+(detail ? '（'+detail+'）' : '');
}
// A downloaded file is not a trusted enabled runtime or a model running
// in the current playback session. Keep the distinction consistent across
// Settings, Personal Center and effect/diagnostic receipts.
export function packDeploymentPresentation(raw) {
  const p=raw && typeof raw==='object' ? raw : {};
  const complete=p.installed===true && Number.isInteger(p.total_files) && p.total_files>0 &&
    Number.isInteger(p.installed_files) && p.installed_files===p.total_files;
  const verified=complete && p.runtime_verified===true && p.trust_status==='trusted_verified';
  const canInstall=p.new_install_allowed===true;
  const hasFiles=complete || p.installed===true || (Number.isInteger(p.installed_files) && p.installed_files>0);
  const enableCached=complete && canInstall && !verified;
  return {complete,verified,canInstall,hasFiles,enableCached,
    actionLabel:enableCached?'核验并启用':complete?'核验安装':'下载'};
}
export function packCollectionPresentation(packs) {
  const rows=Array.isArray(packs)?packs.map(packDeploymentPresentation):[];
  const verified=rows.filter(p=>p.verified).length;
  const cached=rows.filter(p=>p.hasFiles&&!p.verified).length;
  const label=verified?(cached?`可信部署 ${verified} 项 · 待核验 ${cached} 项`:`可信部署 ${verified} 项`):
    cached?`检测到 ${cached} 项缓存 · 待核验`:'按需下载';
  return {verified,cached,ready:verified>0,label};
}
function packStatus(packs) {
  if (!Array.isArray(packs) || !packs.length) return '未读取校验结果';
  const counts = {verified:0,pinned:0,legacy:0,invalid:0,incomplete:0,missing:0,unknown:0};
  for (const p of packs) {
    const k = p?.trust_status;
    const group = k === 'trusted_verified' ? 'verified' : k === 'pinned_unverified' ? 'pinned' : k === 'legacy_unverified' ? 'legacy' : k === 'invalid' ? 'invalid' : k === 'incomplete' ? 'incomplete' : k === 'missing' ? 'missing' : 'unknown';
    counts[group]++;
  }
  return [['verified','文件已核验'],['pinned','清单已固定、文件待验'],['legacy','旧包未核验'],['invalid','校验失败'],['incomplete','不完整'],['missing','未安装'],['unknown','状态未知']]
    .filter(([k]) => counts[k] > 0).map(([k,v]) => v+' '+counts[k]).join(' · ')+'；不代表模型已加载';
}
const present = (id) => Array.isArray(id) ? id.length : null;
export function playbackEvidence({mode='web', request={}, runtime=null, webgl=null, packs=null, quality=null, confirmedManualSpan=false,confirmedManualArt=false}={}) {
  request = request && typeof request==='object' ? request : {};
  const out = {route:NA,sr:effect(request.super_res,null),interp:effect(request.interp,null),
    hdr:'输出色彩 / 屏幕位深：未知',resolution:NA,frames:NA,cadence:NA,timing:NA,device:NA,packs:packStatus(packs)};
  if (mode==='idle') return {...out,route:'等待本次视频',sr:effect(request.super_res,null),interp:effect(request.interp,null)};
  if (mode === 'native') {
    const rt = runtime && typeof runtime === 'object' ? runtime : {};
    // A selected native session or a generic filter is not execution evidence for a named model.
    if(confirmedManualSpan===true&&request.super_res==='span_onnx'&&rt.confirmed===true&&rt.r73_spatial_source_verified===true&&rt.observed_super_res==='span_onnx'){
      out.sr=effect(request.super_res,'span_onnx',null,'已核实 2× 输出，当前手动动画片源');
    }
    const exactArt=['artcnn_dml_c4f16','artcnn_dml_c4f32'].includes(request.super_res);
    if(confirmedManualArt&&exactArt&&rt.confirmed===true&&rt.art_relaunch_source_verified===true&&rt.observed_super_res===request.super_res&&rt.video_out_w===640&&rt.video_out_h===360&&Array.isArray(rt.active_vf)&&rt.active_vf.length===1&&rt.active_vf[0]?.name==='vapoursynth'&&rt.active_vf[0]?.enabled===true){
      out.sr=effect(request.super_res,request.super_res,null,'当前已回读精确亮度 2× 输出；本机已验证受限手动范围');
    }
    const shaders=present(rt.active_shaders), vf=Array.isArray(rt.active_vf) ? rt.active_vf.filter(f => f && f.enabled !== false).length : null;
    out.route='原生 mpv · 输出 '+known(safeToken(rt.current_vo))+' · 硬解 '+(rt.hwdec_current==='no' ? '关闭' : known(safeToken(rt.hwdec_current)));
    if (vf !== null || shaders !== null) {
      out.route += ' · 已回读滤镜 '+nfmt(vf)+' / 着色器 '+nfmt(shaders);
    }
    out.hdr='输出传递函数 '+known(safeToken(rt.output_transfer))+' · 色域 '+known(safeToken(rt.output_primaries))+' · 屏幕位深未知';
    out.resolution='mpv 输出 '+resolution(rt.video_out_w,rt.video_out_h)+' · 不等于屏幕尺寸';
    out.device='GPU API 选项 '+known(safeToken(rt.gpu_api_option))+'；非显卡或推理证明';
    out.cadence='滤镜输出估计 '+nfmt(rt.estimated_vf_fps,' fps',true)+'；屏幕呈现未知';
    return out;
  }
  const t = webgl || {};
  const active = mode === 'webgl' && t.webglActive === true;
  out.route=active ? 'WebGL2 合成' : mode === 'webcodecs' ? 'WebCodecs · 硬解未确认' : '浏览器视频 · 解码设备未知';
  if (mode==='web' && t.effectiveSrMode==='platform_bypass') {
    out.device='平台旁路，WebGL 未运行';
    if (request.super_res && !off(request.super_res)) out.sr=effect(request.super_res,'platform_bypass','degraded');
    if (request.interp && !off(request.interp)) out.interp=effect(request.interp,'off','degraded');
  }
  if (mode==='web' && t.autoDowngraded4kSr===true && t.effectiveSrMode==='native_unconfirmed' && request.super_res && !off(request.super_res)) {
    out.sr=effect(request.super_res,'native_unconfirmed','degraded','4K 预设回退，不证明原生增强');
  }
  // The backend supplies actual algorithm keys only for measured execution; old builds
  // can have guessed fps/sourceFps/renderMs. Ignore all legacy estimates without the new fields.
  const fresh = active && Object.hasOwn(t,'effectiveSrMode') && valid(t.uniqueVideoFrames) && t.uniqueVideoFrames > 0;
  if (active && t.srState==='failed') out.sr=effect(request.super_res,null,'failed');
  if (active && t.interpState==='failed') out.interp=effect(request.interp,null,'failed');
  if (fresh) {
    const sr=typeof t.effectiveSrMode==='string' ? t.effectiveSrMode : null;
    const it=typeof t.effectiveInterp==='string' ? t.effectiveInterp : null;
    const gen=valid(t.syntheticFrames) && t.syntheticFrames>0;
    const fs=sr && !off(sr) && (t.srState==='degraded' || t.autoDowngraded4kSr || (sr==='spatial_fsr_fallback' && !['fsr_easu','cas_light','off'].includes(request.super_res)) || ['rtx_vsr','span_onnx','animejanai_onnx','real_esrgan_onnx'].includes(request.super_res));
    out.sr=effect(request.super_res,sr,t.srState==='failed' ? 'failed' : fs ? 'degraded' : t.srState);
    out.interp=effect(request.interp,it && (gen || off(it)) ? it : null,
      t.interpState==='failed' ? 'failed' : gen && request.interp==='rife_lite_half_scale' ? 'degraded' : t.interpState,
      it && !off(it) && !gen ? '尚未观察到合成帧' : null);
    out.hdr= '渲染模式 '+label(t.hdrOutputMode)+' · 屏幕位深未知';
    out.resolution='片源 '+resolution(t.videoW,t.videoH)+' → 画布 '+resolution(t.renderW,t.renderH);
    out.device='移动端限制 '+known(safeToken(String(t.mobileResCap??'')))+' · 热降级次数 '+nfmt(t.thermalFallbackCount);
    out.frames='唯一视频帧 '+nfmt(t.uniqueVideoFrames)+' · 合成帧 '+nfmt(t.syntheticFrames);
    if (valid(t.totalVideoFrames)&&t.totalVideoFrames>0&&valid(t.droppedVideoFrames)) out.frames+=' · 浏览器丢帧 '+nfmt(t.droppedVideoFrames)+'/'+nfmt(t.totalVideoFrames);
    out.cadence='绘制 '+nfmt(t.presentFps,' fps',true)+' · 片源估计 '+nfmt(t.sourceFps,' fps',true);
    out.timing='CPU 提交 '+nfmt(t.cpuSubmitMs,' ms')+' · GPU '+(t.gpuTimingValid===true ? nfmt(t.gpuMs,' ms') : NA);
  } else if (mode==='web') {
    if(valid(quality?.totalVideoFrames)&&quality.totalVideoFrames>0) out.frames='浏览器总帧 '+nfmt(quality.totalVideoFrames)+' · 丢帧 '+nfmt(quality.droppedVideoFrames);
    if (valid(t.videoW)&&valid(t.videoH)&&t.videoW>0&&t.videoH>0) out.resolution='片源 '+resolution(t.videoW,t.videoH);
  }
  return out;
}
export function renderPlaybackEvidence(doc, sample) {
  if (!doc?.getElementById) return;
  const fields=playbackEvidence(sample);
  for(const [key,value] of Object.entries(fields)) {
    const el=doc.getElementById('runtimeEvidence-'+key);
    if (el && el.textContent!==value) el.textContent=value;
  }
}

// Display functions are pure and deliberately ignore backend free-text diagnostics
// that can contain paths or external service errors.
const translationLabels = Object.freeze({
  not_started:'尚未开始翻译', not_requested:'仅转录，不翻译',
  not_needed:'原音已为中文，无需翻译', not_authorized:'未授权联网，保留原语',
  unavailable:'在线翻译不可用，保留原语', translating:'翻译进行中',
  partial:'部分翻译，其余保留原语', completed:'翻译已完成', cancelled:'已取消',
});
export function whisperPresentation(job) {
  const j=job && typeof job==='object' ? job : {};
  const actual=(j.status==='completed') ? j.actual_mode : null;
  const descriptor=Object.hasOwn(translationLabels,j.translation_state) ? translationLabels[j.translation_state] : '翻译状态未知';
  const labels={original:'AI 原语字幕',zh:'AI 中文字幕',bilingual:'AI 双语字幕',partial:'AI 部分翻译字幕'};
  const consistent = actual==='original' ? !['completed','partial'].includes(j.translation_state)
    : actual==='partial' ? j.translation_state==='partial'
    : ['zh','bilingual'].includes(actual) && j.translation_state==='completed';
  const label=consistent && Object.hasOwn(labels,actual) ? labels[actual] : 'AI 字幕（语言未确认）';
  const count=Number.isInteger(j.cue_count) && j.cue_count>=0 ? String(j.cue_count)+' 条' : '条数未知';
  let status = j.status==='completed' ? label+'（'+count+'；'+descriptor+'）'
    : j.status==='failed' ? '失败' : j.status==='cancelled' ? '已取消'
    : j.status==='verifying' ? '正在安全核验本地字幕组件' : j.status==='extracting' ? '提取音轨中' : j.status==='transcribing' ? '本地转录中' : j.status==='translating' ? '翻译中' : '字幕任务状态未知';
  if (['extracting','transcribing','translating'].includes(j.status) && valid(j.progress) && j.progress<=100) status+=' '+nfmt(j.progress,'%');
  const lang=typeof j.language==='string' && /^[a-z]{2,8}(?:-[a-zA-Z0-9]{1,8}){0,4}$/i.test(j.language) ? j.language : 'und';
  return {label,status,language:consistent ? lang:'und'};
}
export function purifyExportPresentation(status) {
  const s=status && typeof status==='object' ? status : {};
  const target = '目标 H.264 / yuv420p / 8 位有损编码';
  if (s.state==='done') {
    const verified=s.output_verified===true && s.output_codec==='h264' && s.output_pixel_format==='yuv420p' && s.output_bit_depth===8 && s.lossless===false;
    if (verified) return {verified:true,text:'副本已导出并核验：H.264 / yuv420p / 8 位有损编码'};
    return {verified:false,text:'副本已导出，但格式未独立核验；'+target};
  }
  if (s.state==='running') return {verified:false,text:'导出中 '+nfmt(s.progress_pct,'%')+' · '+target};
  if (s.state==='error') return {verified:false,text:'导出失败；未报告已核验的输出'};
  if (s.state==='cancelled') return {verified:false,text:'已取消导出'};
  return {verified:false,text:'尚未导出；'+target};
}
export function resetSingleOperationConsent(doc) {
  for(const id of ['whisperOnlineConsent','purifyAuthorizedMedia']) {
    const e=doc?.getElementById?.(id);
    if(e) e.checked=false;
  }
}
