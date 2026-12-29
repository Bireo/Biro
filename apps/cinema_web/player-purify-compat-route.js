// Current-source-only raw compatibility admission; permission to switch is
// not permission to edit. No guessed track IDs, HDR conversion or model route.
export function exactLocalCompatToken(raw,origin){
 try{const u=new URL(raw,origin);return u.origin===origin&&!u.username&&!u.password&&!u.search&&!u.hash&&/^\/api\/media\/[0-9a-f]{64}$/.test(u.pathname)?u.pathname:null;}catch{return null;}
}
export function nativeCompatReason({native,enh={},source,fit,softwareBrightness,subtitleActive,manualAudio,windows}={}){
 if(!windows)return 'compat_browser_only';
 if(!source)return 'compat_local_source_required';
 if(!native?.embedded||!native.running||!native.voConfigured||!native.timePosConfirmed||native.paused!==false||!Number.isInteger(native.videoW)||!Number.isInteger(native.videoH)||native.videoW<=0||native.videoH<=0||native.outW!==native.videoW||native.outH!==native.videoH||native.renderReconfigPending||!native.session?.session_id||native.aspectPending||native.effectiveAspectMode!==fit)return 'compat_native_unconfirmed';
 if(enh.super_res!=='off'||enh.interp!=='off'||enh.hdr_mode!=='auto_passthrough'||enh.lut!=='none'||enh.deband||
   enh.split_compare_ratio!=null||enh.purify?.clean_letterbox_ads!==false||enh.purify?.watermark_mode!=='off'||(enh.purify?.fallback_rois?.length||0)>0)return 'compat_disable_enhancement';
 if(subtitleActive||manualAudio)return 'compat_tracks_unverified';
 if(softwareBrightness!==100||native.nativeBrightnessPending||native.requestedNativeBrightnessOffset!==0||native.effectiveNativeBrightnessOffset!==0)return 'compat_brightness_neutral';
 const t=native.runtime;
 if(t?.purify_compat_source_verified!==true||![0,1].includes(t.purify_compat_audio_tracks)||!Number.isFinite(native.duration)||native.duration<2||!Number.isFinite(native.confirmedTimePos)||native.confirmedTimePos<0||native.confirmedTimePos>=native.duration-1||
    !Number.isFinite(native.speed)||native.speed<=0||!Number.isFinite(native.volume)||native.volume<0||native.volume>100||typeof native.muted!=='boolean'||typeof native.paused!=='boolean')return 'compat_signal_unverified';
 return null;
}
export function compatibilityLeaseCurrent(lease,{generation,key,open}={}){
 return !!(lease&&open&&lease.generation===generation&&typeof key==='string'&&key&&lease.key===key);
}
export function rawBrowserFrameReady(video,expected,{tokenOf,drawReadable}={}){
 return !!video&&video.readyState>=2&&!video.seeking&&tokenOf(video.currentSrc)===expected.token&&video.videoWidth===expected.width&&video.videoHeight===expected.height&&Number.isFinite(video.duration)&&Math.abs(video.duration-expected.duration)<=1.0&&Number.isFinite(video.currentTime)&&Math.abs(video.currentTime-expected.position)<=.5&&(!drawReadable||drawReadable(video));
}
export async function preflightRawBrowserFrame({expected,current,tokenOf,createVideo,drawReadable,timeoutMs=8000}){
 if(!expected||typeof expected.token!=='string'||!/^\/api\/media\/[0-9a-f]{64}$/.test(expected.token)||!Number.isInteger(expected.width)||!Number.isInteger(expected.height)||expected.width<1||expected.height<1||Math.max(expected.width,expected.height)>640||Math.min(expected.width,expected.height)>360||![0,1].includes(expected.audioTracks)||!Number.isFinite(expected.duration)||!Number.isFinite(expected.position)||expected.position<0||expected.position>=expected.duration||typeof current!=='function'||!current())return false;
 const v=createVideo();const end=Date.now()+timeoutMs;
 const wait=async predicate=>{while(Date.now()<end&&current()&&!v.error){if(predicate())return true;await new Promise(r=>setTimeout(r,65));}return false;};
 try{
  v.preload='auto';v.muted=true;v.playsInline=true;v.src=expected.token;v.load();
  if(!await wait(()=>v.readyState>=1&&v.videoWidth===expected.width&&v.videoHeight===expected.height&&Number.isFinite(v.duration)&&Math.abs(v.duration-expected.duration)<=1))return false;
  v.currentTime=expected.position;
  if(!await wait(()=>rawBrowserFrameReady(v,expected,{tokenOf,drawReadable})))return false;
  if(expected.audioTracks===1){
   // Only an actual decoded single AAC stream can support audio-preserving
   // compatibility; metadata/canPlayType alone is not audio proof. Never audible.
   await Promise.race([v.play(),new Promise((_,reject)=>setTimeout(()=>reject(new Error('audio_probe_timeout')),1200))]);
   const audioEnd=Math.min(end,Date.now()+1600);
   while(Date.now()<audioEnd&&current()&&!(Number(v.webkitAudioDecodedByteCount)>0))await new Promise(r=>setTimeout(r,80));
   if(!(Number(v.webkitAudioDecodedByteCount)>0))return false;
  }
  return current();
 }catch{return false;}
 finally{try{v.pause();v.removeAttribute('src');v.load();}catch{}}
}

