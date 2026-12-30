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
  artcnn_dml_c4f16:'需安装并启用「原生内核包」与「AI 超分与补帧包」，且需 ≥6GB 独立显卡',
  artcnn_dml_c4f32:'需安装并启用「原生内核包」与「AI 超分与补帧包」，且需 ≥6GB 独立显卡',
  cas_light:'需安装并启用「原生 GPU-Next 影院内核包」',
  rtx_vsr:'需 NVIDIA RTX 显卡与已启用的「原生 GPU-Next 影院内核包」',
  art_cnn_c4_f16:'需安装并启用「原生 GPU-Next 影院内核包」',
  art_cnn_c4_f32:'需安装并启用「原生 GPU-Next 影院内核包」',
  anime4k_small:'需安装并启用「原生 GPU-Next 影院内核包」',
  anime4k_medium:'需安装并启用「原生 GPU-Next 影院内核包」',
  anime4k_large:'需安装并启用「原生 GPU-Next 影院内核包」',
  span_onnx:'需安装并启用「原生内核包」与「AI 超分与补帧包」',
  real_esrgan_onnx:'需安装并启用「原生内核包」与「AI 超分与补帧包」',
  animejanai_onnx:'AnimeJaNai 模型因开源协议限制暂不随通用包分发',
  rife_v4_25_lite:'需安装并启用「原生内核包」与「AI 超分与补帧包」，且需 ≥6GB 独立显卡',
  rife_v4_26_heavy:'需安装并启用「原生内核包」与「AI 超分与补帧包」，且需 ≥6GB 独立显卡'
};
const AI_DML_SR_KEYS = Object.freeze(['span_onnx', 'real_esrgan_onnx', 'artcnn_dml_c4f16', 'artcnn_dml_c4f32']);
const AI_DML_INTERP_KEYS = Object.freeze(['rife_v4_25_lite', 'rife_v4_26_heavy']);
const NATIVE_SHADER_SR_KEYS = Object.freeze(['cas_light', 'rtx_vsr', 'art_cnn_c4_f16', 'art_cnn_c4_f32', 'anime4k_small', 'anime4k_medium', 'anime4k_large']);
function observedMatches(key, observed) {
  if (!observed) return false;
  if (observed === key) return true;
  if (key === 'rtx_vsr' && observed === 'rtx_vsr_d3d11vpp_2x') return true;
  return false;
}
export function advancedModeState(field,key,c={}){
  const isSr=field==='super_res',keys=isSr?ADVANCED_SR_KEYS:field==='interp'?ADVANCED_INTERP_KEYS:[];
  const selected=(isSr?c.sr:c.interp)===key;
  const pending=Boolean(selected&&c.pending);
  const out=(enabled,reason='',retryable=false,effective=false,needPack='')=>({enabled,selected,pending,reason,retryable,effective,needPack});
  if(!keys.includes(key))return out(false,'未知模式');
  if(!c.open)return out(false,'请先播放媒体');
  if(key==='off')return out(true,selected?'已请求关闭':'关闭',false,selected&&!pending&&c.observed===key);
  if(key==='animejanai_onnx')return out(false,unavailableReason.animejanai_onnx);
  const quarantined=c.quarantine?.[`${field}:${key}`];if(quarantined)return out(false,quarantined,true);
  if(c.reduceWork)return out(false,'当前低功耗或后台限制');
  const w=Number(c.width),h=Number(c.height),ow=Number(c.outputWidth),oh=Number(c.outputHeight);
  const hasDims=[w,h].every(n=>Number.isFinite(n)&&n>0);
  const hasOutDims=[ow,oh].every(n=>Number.isFinite(n)&&n>0);
  if(isSr&&key==='fsr_easu'){
    if(c.nativeReady&&c.nativeFsrVerified)return out(true,c.observed===key?'窗内原生 FSR 已启用':'请求窗内原生 FSR',false,c.observed===key&&!pending);
    if(c.softwareReady||c.loading||!hasDims)return out(true,c.observed==='spatial_fsr_fallback'?'WebGL FSR 已启用':'请求轻量通用超分 (FSR)',false,c.observed==='spatial_fsr_fallback'&&!pending);
    return out(false,'当前解码路径没有可用的 FSR 渲染能力');
  }
  if(!isSr&&key==='temporal_smooth'){
    if(c.touch)return out(false,'此端当前不启用高级运动处理');
    if(hasDims&&(Math.max(w,h)>1920||Math.min(w,h)>1080))return out(false,'当前画面超过 1080p，自动保留原帧率');
    if(hasOutDims&&(Math.max(ow,oh)>3840||Math.min(ow,oh)>2160))return out(false,'当前显示分辨率超出运动平滑预算');
    if(c.nativeReady)return out(true,'窗内显示平滑（display-resample）',false,c.observedInterp==='display_resample'&&!pending);
    if(c.softwareReady||c.loading)return out(true,'WebGL 光流平滑',false,c.observedInterp==='webgl_optical_flow'&&!pending);
    return out(false,'当前解码路径不支持此平滑模式');
  }
  if(c.touch)return out(false,'此端暂不支持桌面原生拓展引擎');
  const needsDmlPack=(isSr&&AI_DML_SR_KEYS.includes(key))||(!isSr&&AI_DML_INTERP_KEYS.includes(key));
  const needsNativePack=needsDmlPack||(isSr&&NATIVE_SHADER_SR_KEYS.includes(key));
  if(needsNativePack&&!c.nativePackReady){
    return out(false,'需先下载并启用「原生 GPU-Next 影院内核包」',false,false,'native-mpv-gpu');
  }
  if(isSr&&NATIVE_SHADER_SR_KEYS.includes(key)&&key!=='rtx_vsr'&&key!=='cas_light'&&!c.assetReady?.[key]){
    return out(false,'原生着色器未就绪，请核验启用「原生 GPU-Next 影院内核包」',false,false,'native-mpv-gpu');
  }
  if(needsDmlPack&&!c.assetReady?.[key]){
    return out(false,'需先下载并启用「AI 超分与补帧包」',false,false,'ai-sr-rife-dml');
  }
  if(needsDmlPack&&!c.l4Eligible){
    return out(false,'此 AI 模型需要 ≥6GB 独立显卡');
  }
  if(key==='rtx_vsr'&&!c.rtxSupported){
    return out(false,'需要 NVIDIA RTX 显卡与驱动支持');
  }
  if(c.loading)return out(false,'等待当前媒体加载就绪');
  if(!c.nativeReady)return out(false,'需在原生播放模式下启用',false,false,c.nativePackReady?'':'native-mpv-gpu');
  if(hasDims){
    const maxLong=needsDmlPack?1920:2560,maxShort=needsDmlPack?1080:1440;
    if(Math.max(w,h)>maxLong||Math.min(w,h)>maxShort){
      return out(false,needsDmlPack?'当前片源超过 1080p，为防止显存过载已保护原画':'当前片源分辨率过高，自动保留原画');
    }
  }
  const verified=isSr?c.verifiedNativeSr:c.verifiedNativeInterp;
  if(!Array.isArray(verified)||!verified.includes(key))return out(false,unavailableReason[key]||'当前模式不可用');
  const observed=isSr?observedMatches(key,c.observed):observedMatches(key,c.observedInterp);
  return out(true,observed?'已生效（GPU 原生渲染已确认）':'点击启用（原生 GPU 渲染）',false,observed&&!pending);
}
