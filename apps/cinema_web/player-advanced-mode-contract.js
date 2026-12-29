// Exact advanced-mode requests; capability is not execution or quality proof.
export const ADVANCED_SR_KEYS=Object.freeze(['off','fsr_easu','cas_light','rtx_vsr','art_cnn_c4_f16','art_cnn_c4_f32','artcnn_dml_c4f16','artcnn_dml_c4f32','anime4k_small','anime4k_medium','anime4k_large','span_onnx','real_esrgan_onnx','animejanai_onnx']);
export const ADVANCED_INTERP_KEYS=Object.freeze(['off','temporal_smooth','rife_v4_25_lite','rife_v4_26_heavy']);
export function exactSuperResMode(key){
  if (ADVANCED_SR_KEYS.includes(key))return key;
  if(key==='apisr_onnx')return 'real_esrgan_onnx';
  if(key==='anime_janai_onnx')return 'animejanai_onnx';
  return 'off';
}
export function superResIntent(key){
  const mode=exactSuperResMode(key);
  if(['fsr_easu','cas_light'].includes(mode))return 'fsr';
  if(['rtx_vsr','art_cnn_c4_f16','art_cnn_c4_f32'].includes(mode))return 'cinema';
  if(['anime4k_small','anime4k_medium','anime4k_large'].includes(mode))return 'anime';
  if(['span_onnx','real_esrgan_onnx','animejanai_onnx','artcnn_dml_c4f16','artcnn_dml_c4f32'].includes(mode))return 'flagship';
  return 'off';
}
const unavailableReason={
  artcnn_dml_c4f16:'ArtCNN C4F16 DirectML ×2 仅本机已验证手动范围，当前设备或运行时不满足则保留原画',
  artcnn_dml_c4f32:'ArtCNN C4F32 DirectML ×2 仅本机已验证手动范围，当前设备或运行时不满足则保留原画',
  cas_light:'原生 CAS 当前画质门槛未通过；WebGL 不提供独立 CAS',
  rtx_vsr:'RTX 驱动路径当前画质对照未通过',
  art_cnn_c4_f16:'本机 ArtCNN C4F16（16滤波器）原生运行未通过',
  art_cnn_c4_f32:'本机 ArtCNN C4F32（32滤波器）原生运行未通过',
  anime4k_small:'Anime4K S 已见实际着色器，但画质门槛未通过',
  anime4k_medium:'Anime4K M 已见实际着色器，但画质门槛未通过',
  anime4k_large:'Anime4K L 已见实际着色器，但画质门槛未通过',
  span_onnx:'SPAN 模型尚未通过当前嵌入播放器真实核验',
  real_esrgan_onnx:'APISR 实测可运行，但参考画面出现光晕和细节丢失；保留原画',
  animejanai_onnx:'AnimeJaNai 尚未通过当前嵌入播放器真实核验',
  rife_v4_25_lite:'RIFE Lite 可生成 60 fps 媒体帧，但实播未跟上原速；保留原帧率',
  rife_v4_26_heavy:'RIFE Heavy 可生成 60 fps 媒体帧，但实播未跟上原速；保留原帧率'
};
export function advancedModeState(field,key,c={}){
  const isSr=field==='super_res',keys=isSr?ADVANCED_SR_KEYS:field==='interp'?ADVANCED_INTERP_KEYS:[];
  const selected=(isSr?c.sr:c.interp)===key;
  const pending=Boolean(selected&&c.pending);
  const out=(enabled,reason='',retryable=false,effective=false)=>({enabled,selected,pending,reason,retryable,effective});
  if(!keys.includes(key))return out(false,'未知模式');
  if(!c.open)return out(false,'请先播放媒体');
  if(key==='off')return out(true,selected?'已请求关闭':'关闭',false,selected&&!pending&&c.observed===key);
  if(c.loading)return out(false,'等待当前媒体实际就绪');
  const quarantined=c.quarantine?.[`${field}:${key}`];if(quarantined)return out(false,quarantined,true);
  if(c.reduceWork)return out(false,'当前低功耗或后台限制');
  const w=Number(c.width),h=Number(c.height),ow=Number(c.outputWidth),oh=Number(c.outputHeight);
  if(![w,h,ow,oh].every(n=>Number.isFinite(n)&&n>0))return out(false,'等待实际视频和显示尺寸');
  if(isSr&&key==='fsr_easu'){
    if(c.nativeReady&&c.nativeFsrVerified)return out(true,c.observed===key?'窗内原生 FSR 已回读':'请求窗内原生 FSR',false,c.observed===key&&!pending);
    if(c.softwareReady)return out(true,c.observed==='spatial_fsr_fallback'?'WebGL FSR 已观测':'请求 WebGL FSR',false,c.observed==='spatial_fsr_fallback'&&!pending);
    return out(false,'当前解码路径没有已确认的 FSR 渲染能力');
  }
  if(!isSr&&key==='temporal_smooth'){
    if(c.touch)return out(false,'此端当前不启用高级运动处理');
    if(Math.max(w,h)>1920||Math.min(w,h)>1080||Math.max(ow,oh)>3840||Math.min(ow,oh)>2160)return out(false,'当前画面超出已核验的运动处理预算');
    if(c.nativeReady)return out(true,'窗内显示同步（非 RIFE AI）',false,c.observedInterp==='display_resample'&&!pending);
    if(c.softwareReady)return out(true,'请求 WebGL 光流平滑；以实际帧诊断为准',false,c.observedInterp==='webgl_optical_flow'&&!pending);
    return out(false,'当前解码路径不支持此平滑模式');
  }
  if(key==='span_onnx'){
    const policy=c.r73Policy||{};
    if(policy.span_manual_animation_only!==true||policy.span_quality_verified!==true)return out(false,'等待本机精确模型、动画清晰度与实播核验');
    if(Math.max(w,h)>policy.live_max_long_edge||Math.min(w,h)>policy.live_max_short_edge)return out(false,'当前片源超过已验证的手动动画超分尺寸；保留原画');
    if(c.touch||!c.r73SourceVerified)return out(false,'请先进入本窗口的原生播放，核验当前片源为 8 位 SDR 4:2:0、24 fps 以内');
    if(!c.nativeReady||!c.l4Eligible||!c.assetReady?.span_onnx)return out(false,'缺少已核验的 Windows 原生内核、独显预算或 SPAN 模型');
    return out(true,c.observed===key?'当前窗口已确认 SPAN 2× 输出':'仅手动用于清晰二维动画；压缩、文字与实拍可能丢细节',false,c.observed===key&&!pending);
  }
  if(isSr&&['artcnn_dml_c4f16','artcnn_dml_c4f32'].includes(key)){
    if(!Array.isArray(c.artCandidateModes)||!c.artCandidateModes.includes(key))return out(false,unavailableReason[key]);
    if(c.touch||!c.artSourceVerified||w!==320||h!==180||c.interp!=='off')return out(false,'仅限当前实际核验的 H.264 320×180 / 24fps / 8 位 4:2:0 BT.709 limited SDR 原片；不叠加补帧或 HDR');
    if(c.artGpu!=='NVIDIA GeForce RTX 3060 Laptop GPU'||!c.nativeReady||!c.l4Eligible||!c.assetReady?.[key])return out(false,'当前显卡或已核验的原生内核 / 精确模型不满足本机实测手动条件');
    const switchHint=key==='artcnn_dml_c4f16'?'本机首次切换确认约16秒':'本机已加载同窗切换确认约5秒；首次可能更久';
    return out(true,c.observed===key?'当前精确模型已回读 2× 输出；'+switchHint:'手动选择已验证的干净二维动画亮度 2×；'+switchHint+'，等待实际回读',false,c.observed===key&&!pending);
  }
  const verified=isSr?c.verifiedNativeSr:c.verifiedNativeInterp;
  if(!Array.isArray(verified)||!verified.includes(key))return out(false,unavailableReason[key]||'当前模式未通过实际运行核验');
  if(!c.nativeReady)return out(false,'需已核验窗内原生内核');
  if(Math.max(w,h)>1920||Math.min(w,h)>1080||Math.max(ow,oh)>3840||Math.min(ow,oh)>2160)return out(false,'当前画面超出已核验的高级模式预算');
  if(['span_onnx','real_esrgan_onnx','animejanai_onnx'].includes(key)&&!c.l4Eligible)return out(false,'当前显卡不满足此模型预算');
  if(key==='rtx_vsr'&&!c.rtxSupported)return out(false,'未确认可用 RTX 驱动路径');
  if(!c.assetReady?.[key])return out(false,'所选模式的精确可信资产未就绪');
  const observed=(isSr?c.observed:c.observedInterp)===key;
  return out(true,observed?'当前模式已取得实际回读':'请求精确模式，等待实际回读',false,observed&&!pending);
}
