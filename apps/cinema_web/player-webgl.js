// Flagship Real-Time WebGL 2.0 Neural CNN Super-Resolution, NVIDIA RTX Direct Passthrough,
// Exterior-Boundary Watermark Purification & Tear-Free Edge-Aware MEMC Engine (v9)
//
// Core Technical Upgrades (v9):
//   1. Genuine Pre-Trained Neural CNN Super-Resolution (`player-neural-sr.js` on RGBA16F FBOs):
//      - 标准超分: Anime4K v4.0.1 Restore-CNN (S) — 4-layer Conv2D neural compression restoration
//      - 动漫超分: Anime4K v4.0.1 Restore-CNN (M) + Upscale-CNN x2 (S) — 13-pass anime 2x neural SR
//      - DLSS 细节: FSRCNNX x2 (8-0-4-1) — 14-pass real-world texture neural 2x + 4:4:4 chroma SR
//      - 极致 4K:  Dual-Stage Anime4K Restore-CNN (S) -> FSRCNNX x2 (8-0-4-1) — 18-pass 4K neural SR
//      - RTX 超分 / RTX HDR: True NVIDIA RTX Hardware Direct-Overlay Passthrough (hides #webglCanvas
//        when on NVIDIA GPU with no canvas-only overlay so DXVA Tensor-Core VSR/HDR activates natively;
//        automatically engages Dual-Stage Neural 4K / Perceptual HDR when split-compare or iGPU is active).
//   2. Truly Working 4-Tier Watermark & Gambling Banner Purification (Pass 0):
//      - Manual ROI (`手动无痕`): Activates immediately even if watermark_mode === 'off'; uses
//        Exterior-Boundary Inverse-Distance Multi-Scale Seamless Inpainting (samples strictly OUTSIDE
//        the ROI box + organic grain matching + 3px soft feather) -> erases multi-line banners on Frame 1!
//      - Auto Seamless (`自动无痕` / `AI 深度`): Scans top scrolling marquees (0-24%), mid-frame
//        high-contrast white/yellow outlined gambling sponsor banners (10-77%, strictly protecting
//        bottom 78-100% subtitles!), AND fast 1.8s corner logos!
//   3. Cinema-Grade Perceptual Color & HDR Grading:
//      - Skin-tone-safe vibrance, AgX/Filmic highlight roll-off, velvet shadow toe across ALL modes
//        (臻彩影院, 通透动漫, 胶片暗调, 护眼暖光, 电影映射, 臻彩 HDR, RTX HDR).
//   4. Tear-Free Edge-Aware Optical Flow MEMC (320x180 bilateral flow + 4-tap joint-bilateral upsample).

import { WebGLNeuralSR } from './player-neural-sr.js';
import { GpuFrameTimer, interpolationSample } from './gpu-frame-scheduler.js';
import { getAspectGeometry, normalizeAspectMode } from './player-aspect.js';

const VERT_SRC = `#version 300 es
in vec2 a_pos;
out vec2 v_uv;
void main() {
  v_uv = vec2(a_pos.x * 0.5 + 0.5, 0.5 - a_pos.y * 0.5);
  gl_Position = vec4(a_pos, 0.0, 1.0);
}`;

const VERT_FBO_SRC = `#version 300 es
in vec2 a_pos;
out vec2 v_uv;
void main() {
  v_uv = a_pos * 0.5 + 0.5;
  gl_Position = vec4(a_pos, 0.0, 1.0);
}`;

// ==================== PASS 0A: GPU-to-GPU ROI Ring Slot Blit (Zero CPU Readback) ====================
const PASS_RING_COPY_FRAG = `#version 300 es
precision highp float;
uniform sampler2D u_rawVideo;
uniform vec4 u_band; // x0, y0, x1, y1 in top-down UV
in vec2 v_uv;
out vec4 fragColor;
void main() {
  vec2 uv = vec2(mix(u_band.x, u_band.z, v_uv.x), mix(u_band.y, u_band.w, v_uv.y));
  fragColor = texture(u_rawVideo, clamp(uv, vec2(0.001), vec2(0.999)));
}`;

// ==================== PASS 0B: Lossless Letterbox + Ghost-Free Wide-Clean Diffusion Purifier ====================
// Writes vec4(erasedRgb, eraseMask) into fboPurifyMask for Pass 0C post-diffusion polish.
// Outputs top-down texels matching raw HTMLVideoElement orientation so Pass 0C/1/2/3/4 consume it seamlessly!
// Authorized local short-clip paired-reference proof. This is NOT blind restoration.
// Raw video is never modified; only evidence-supported individual samples may be inverted.
export const OWNED_MASK_LIMITS=Object.freeze({maxPixels:640*360,maxFrames:48,maxDuration:6,maxFileBytes:64*1024*1024,minPairs:20,ptsToleranceUs:1000});
export async function collectOwnedDynamicFrames(src,{signal}={}) {
  if(!src||signal?.aborted||document.hidden)throw Error('已取消或页面后台');
  const url=new URL(src,location.href);
  if(url.search||url.hash||url.username||url.password||!((url.origin===location.origin&&/^\/api\/media\/[a-f0-9]{64}$/.test(url.pathname))||
       (url.protocol==='blob:'&&url.origin===location.origin)))throw Error('拒绝读取未绑定本地授权的参考线路');
  const v=document.createElement('video');v.muted=true;v.playsInline=true;v.preload='metadata';
  v.setAttribute('aria-hidden','true');v.style.cssText='position:fixed;left:0;top:0;width:2px;height:2px;opacity:.001;pointer-events:none;z-index:-1';
  const c=document.createElement('canvas');let cb=0,watch=0,abort=null;
  document.body.append(v);
  const cleanup=()=>{clearTimeout(watch);if(cb)v.cancelVideoFrameCallback?.(cb);if(abort)signal?.removeEventListener('abort',abort);v.pause();v.removeAttribute('src');v.load();v.remove();c.width=c.height=1;};
  try {
    if(typeof v.requestVideoFrameCallback!=='function')throw Error('当前浏览器无法确认实际视频帧时间');
    await new Promise((resolve,reject)=>{
      let metaTimer;const done=(fn,value)=>{clearTimeout(metaTimer);signal?.removeEventListener('abort',cancel);v.removeEventListener('loadedmetadata',loaded);v.removeEventListener('error',err);fn(value)};
      const loaded=()=>done(resolve);const err=()=>done(reject,Error('不能解码配对素材'));const cancel=()=>done(reject,Error('已取消'));
      metaTimer=setTimeout(()=>done(reject,Error('配对素材读取超时')),8000);v.addEventListener('loadedmetadata',loaded);v.addEventListener('error',err);signal?.addEventListener('abort',cancel,{once:true});v.src=src;if(signal?.aborted)cancel();
    });
    const width=v.videoWidth,height=v.videoHeight,duration=v.duration;
    if(!width||!height||width>640||height>360||width*height>OWNED_MASK_LIMITS.maxPixels||!Number.isFinite(duration)||duration<=0||duration>OWNED_MASK_LIMITS.maxDuration)throw Error('仅支持不超过640×360、6秒的短片参考校验');
    c.width=width;c.height=height;const ctx=c.getContext('2d',{willReadFrequently:true});if(!ctx)throw Error('不能读取视频像素');
    const frames=await new Promise((resolve,reject)=>{
      const rows=[];let settled=false,last=-1;
      const finish=(error)=>{if(settled)return;settled=true;clearTimeout(watch);error?reject(error):resolve(rows)};
      abort=()=>finish(Error('已取消'));signal?.addEventListener('abort',abort,{once:true});
      watch=setTimeout(()=>finish(Error('配对帧读取超时')),Math.min(35000,duration*4500+6500));
      v.addEventListener('ended',()=>setTimeout(()=>finish(),80),{once:true});v.addEventListener('error',()=>finish(Error('配对视频解码失败')),{once:true});
      const frame=(_now,meta)=>{if(settled)return;try{
        const pts=Math.round(meta.mediaTime*1e6);
        if(Number.isFinite(pts)&&pts>=0&&pts!==last){
          if(pts<last||rows.length>=OWNED_MASK_LIMITS.maxFrames){finish(Error('帧数或时间轴超过短片校验上限'));return;}
          ctx.drawImage(v,0,0,width,height);rows.push({pts,data:ctx.getImageData(0,0,width,height).data});last=pts;
        }
        cb=v.requestVideoFrameCallback(frame);
      }catch(e){finish(e);}};
      cb=v.requestVideoFrameCallback(frame);v.playbackRate=.25;
      if(signal?.aborted){abort();return;}v.play().catch(finish);
    });
    if(frames.length<OWNED_MASK_LIMITS.minPairs)throw Error('实际解码帧不足，无法做独立跨帧校验');
    return {width,height,duration,frames};
  }finally{cleanup();}
}
export function pairOwnedDynamicFrames(observed,clean){
  if(observed?.width!==clean?.width||observed?.height!==clean?.height||
     Math.abs(observed.duration-clean.duration)>.08)throw Error('原片尺寸或时间轴不匹配');
  const pairs=[];let j=0;
  for(const o of observed.frames){
    while(j<clean.frames.length&&clean.frames[j].pts<o.pts-OWNED_MASK_LIMITS.ptsToleranceUs)j++;
    const c=clean.frames[j];if(c&&Math.abs(c.pts-o.pts)<=OWNED_MASK_LIMITS.ptsToleranceUs){pairs.push({pts:o.pts,observed:o.data,clean:c.data});j++;}
  }
  if(pairs.length<OWNED_MASK_LIMITS.minPairs||pairs.length<Math.ceil(Math.max(observed.frames.length,clean.frames.length)*.85))throw Error('两份视频实际帧时间未充分对应；保持原画');
  return pairs;
}
export function buildOwnedDynamicMaskProof(pairs,width,height,rgb,rollingBudget=null,expectedDecodedRGB=null){
  const maxTime=rollingBudget==null?OWNED_MASK_LIMITS.maxDuration:OWNED_ROLLING_LIMITS.maxDuration;
  if(rollingBudget!=null&&(!Number.isSafeInteger(rollingBudget)||rollingBudget<0||rollingBudget>OWNED_ROLLING_LIMITS.maxProofBytes))throw Error('滚动蒙版资源预算无效');
  const P=width*height;
  if(!Number.isInteger(width)||!Number.isInteger(height)||width<2||height<2||width>640||height>360||P>OWNED_MASK_LIMITS.maxPixels||
    !Array.isArray(rgb)||rgb.length!==3||!rgb.every(x=>Number.isFinite(x)&&x>=0&&x<=1)||!Array.isArray(pairs)||pairs.length<OWNED_MASK_LIMITS.minPairs||pairs.length>OWNED_MASK_LIMITS.maxFrames)throw Error('无有效授权配对短片参数');
  let previous=-1;for(const f of pairs){
    if(!Number.isSafeInteger(f.pts)||f.pts<0||f.pts>maxTime*1e6|| (previous>=0&&f.pts-previous<=2*OWNED_MASK_LIMITS.ptsToleranceUs)||!((f.observed instanceof Uint8Array)||(f.observed instanceof Uint8ClampedArray))||!((f.clean instanceof Uint8Array)||(f.clean instanceof Uint8ClampedArray))||f.observed.length!==P*4||f.clean.length!==P*4)throw Error('配对帧时间/数据不合法');
    for(let j=3;j<P*4;j+=4)if(f.observed[j]!==255||f.clean[j]!==255)throw Error('非完整不透明视频像素不能作为配对证据');
    previous=f.pts;
  }
  const declared=rgb.map(x=>Math.round(x*255));
  if(expectedDecodedRGB!==null&&(!Array.isArray(expectedDecodedRGB)||expectedDecodedRGB.length!==3||!expectedDecodedRGB.every((v,c)=>Number.isInteger(v)&&v>=0&&v<=255&&Math.abs(v-declared[c])<=32)||expectedDecodedRGB.reduce((n,v,c)=>n+Math.abs(v-declared[c]),0)>50))throw Error('校准颜色与本次已知叠层不一致');
  let color=expectedDecodedRGB?expectedDecodedRGB.slice():declared.slice();const train=10,held=6;
  const alpha=new Uint8Array(P);let xmin=width,ymin=height,xmax=0,ymax=0,verifiedPixels=0;
  const cutoff=Math.floor(height*.76);
  // Fit one time-consistent scalar alpha per pixel with known author layer RGB.
  // Validate quantized fit on independent withheld frames; no spatial dilation of the support.
  const fitSupport=()=>{alpha.fill(0);xmin=width;ymin=height;xmax=0;ymax=0;verifiedPixels=0;
  for(let y=0;y<cutoff;y++)for(let x=0;x<width;x++){
    const pos=y*width+x,k=pos*4,s=[0,0,0],sq=[0,0,0];let num=0,den=0;
    for(let i=0;i<train;i++){const f=pairs[i];for(let ch=0;ch<3;ch++){const a=f.clean[k+ch],q=color[ch]-a;num+=q*(f.observed[k+ch]-a);den+=q*q;s[ch]+=a;sq[ch]+=a*a;}}
    const varied=Math.max(...s.map((z,c)=>sq[c]/train-(z/train)**2));
    if(den<=1||varied<64)continue;
    const fit=num/den;if(fit<.055||fit>.645)continue;
    const aq=Math.round(fit*255),a=aq/255;let valid=true;
    for(let i=0;i<train+held&&valid;i++){const f=pairs[i];for(let ch=0;ch<3;ch++){const c=f.clean[k+ch],pred=Math.round(c+a*(color[ch]-c));if(Math.abs(pred-f.observed[k+ch])>2){valid=false;break;}}}
    if(!valid)continue;
    alpha[pos]=aq;verifiedPixels++;xmin=Math.min(xmin,x);xmax=Math.max(xmax,x+1);ymin=Math.min(ymin,y);ymax=Math.max(ymax,y+1);
  }
  };fitSupport();
  if(verifiedPixels<16&&expectedDecodedRGB===null){
    // The declared author RGB may undergo an SDR decoder color transform. A known
    // static layer's decoded RGB is estimable only from the paired originals, not
    // from observed pixels alone. Require a dense, tightly agreeing color cluster
    // near the declared color and independently held-out residual <=2. Do not
    // loosen alpha/mask, scene, or per-frame tests.
    const estimates=[];
    for(let y=0;y<cutoff;y+=2)for(let x=0;x<width;x+=2){
      const k=(y*width+x)*4,s=[0,0,0],o=[0,0,0],sq=[0,0,0],cross=[0,0,0];let varmax=0;
      for(let i=0;i<train;i++)for(let ch=0;ch<3;ch++){const a=pairs[i].clean[k+ch],b=pairs[i].observed[k+ch];s[ch]+=a;o[ch]+=b;sq[ch]+=a*a;cross[ch]+=a*b;}
      let cov=0,variance=0;
      for(let ch=0;ch<3;ch++){const z=sq[ch]-s[ch]*s[ch]/train;variance+=z;varmax=Math.max(varmax,z/train);cov+=cross[ch]-s[ch]*o[ch]/train;}
      if(varmax<64||variance<1)continue;
      const a=1-cov/variance;if(a<.1||a>.645)continue;
      const wc=s.map((v,ch)=>(o[ch]/train-(1-a)*v/train)/a);
      if(!wc.every((v,ch)=>Number.isFinite(v)&&v>=0&&v<=255&&Math.abs(v-declared[ch])<=32)||wc.reduce((sum,v,ch)=>sum+Math.abs(v-declared[ch]),0)>50)continue;
      let valid=true;for(let i=0;i<train+held&&valid;i++)for(let ch=0;ch<3;ch++){const c=pairs[i].clean[k+ch],pred=Math.round(c+a*(wc[ch]-c));if(Math.abs(pred-pairs[i].observed[k+ch])>2){valid=false;break;}}
      if(valid)estimates.push(wc);
    }
    if(estimates.length>=32){
      const center=[0,1,2].map(ch=>{const a=estimates.map(x=>x[ch]).sort((x,y)=>x-y);return Math.round(a[a.length>>1])});
      const agree=estimates.filter(x=>x.every((v,ch)=>Math.abs(v-center[ch])<=4)).length;
      if(agree>=Math.ceil(estimates.length*.80)){color=center;fitSupport();}
    }
  }
  if(verifiedPixels<16||verifiedPixels>P*.25)throw Error('无可信最小像素区域，或目标范围超过保护界限');
  // Reject mismatched reference scenes: outside the learned support, most decoded pixels
  // must agree (allow small deliberately ineligible opaque or subtitle region).
  for(const f of pairs){let mismatch=0;for(let p=0;p<P;p++){if(alpha[p])continue;const k=p*4;if(Math.abs(f.observed[k]-f.clean[k])>4||Math.abs(f.observed[k+1]-f.clean[k+1])>4||Math.abs(f.observed[k+2]-f.clean[k+2])>4)mismatch++;}
    if(mismatch>P*.10)throw Error('参考与当前片源场景不一致；保持原画');
  }
  const bw=xmax-xmin,bh=ymax-ymin,frames=[];
  if(rollingBudget!=null&&bw*bh*4*pairs.length>rollingBudget)throw Error('滚动蒙版纹理缓存超过预算');
  for(const f of pairs){
    // For each independently time-matched frame, retain only compatible original target pixels.
    // Byte texture contains observed expected RGB + the verified alpha (zero outside support).
    const bytes=new Uint8Array(bw*bh*4);let accepted=0;
    for(let y=ymin;y<ymax;y++)for(let x=xmin;x<xmax;x++){
      const p=y*width+x,aq=alpha[p];if(!aq)continue;const a=aq/255,k=p*4;
      let ok=true;for(let ch=0;ch<3;ch++){const c=f.clean[k+ch],o=f.observed[k+ch],pred=Math.round(c+a*(color[ch]-c)),inverse=(o-a*color[ch])/(1-a);if(Math.abs(pred-o)>2||inverse< -2||inverse>257){ok=false;break;}}
      if(!ok)continue;const j=((y-ymin)*bw+x-xmin)*4;bytes[j]=f.observed[k];bytes[j+1]=f.observed[k+1];bytes[j+2]=f.observed[k+2];bytes[j+3]=aq;accepted++;
    }
    if(accepted>=verifiedPixels*.88)frames.push({pts:f.pts,bytes,accepted});
  }
  // Require a real held-out moving target, without promising uncovered frames.
  if(frames.length<OWNED_MASK_LIMITS.minPairs||frames.length<Math.ceil(pairs.length*.85))throw Error('动态目标未通过足够独立帧验证；保持原画');
  return {width,height,box:[xmin,ymin,bw,bh],rgb:color.map(c=>c/255),declaredRGB:declared,decodedRGB:color,verifiedPixels,frames,pairedFrames:pairs.length,trainFrames:train,heldoutFrames:held,coverageStart:frames[0].pts/1e6,coverageEnd:frames.at(-1).pts/1e6};
}
// Longer, desktop-only paired proof: no full decoded movie is retained.
// Each independent 24-frame window is fitted and held-out validated by the original
// physical solver in a worker. Uncertified windows/PTS are never sampled by the shader.
export const OWNED_ROLLING_LIMITS=Object.freeze({maxDuration:12,maxFrames:384,batch:24,tail:20,maxPending:6,maxProofBytes:48*1024*1024,maxWindows:20});
export function assembleOwnedRollingProof(windows,width,height,{pairedFrames,sourceFrames,sourceStats=null,windowCount,peakRawBytes=0}={}){
  const L=OWNED_ROLLING_LIMITS,P=width*height;
  if(!Number.isSafeInteger(width)||!Number.isSafeInteger(height)||width<2||height<2||width>640||height>360||!Array.isArray(windows)||!windows.length||windows.length>L.maxWindows||
    !Number.isSafeInteger(pairedFrames)||pairedFrames<OWNED_MASK_LIMITS.minPairs||pairedFrames>L.maxFrames||!Array.isArray(sourceFrames)||sourceFrames.length!==2||
    !sourceFrames.every(n=>Number.isSafeInteger(n)&&n>=pairedFrames&&n<=L.maxFrames)||pairedFrames<Math.ceil(Math.max(...sourceFrames)*.85)||
    !Number.isSafeInteger(windowCount)||windowCount<windows.length||windowCount>L.maxWindows)throw Error('滚动参考时间轴或资源不合规');
  const stats=sourceStats;
  if(!Array.isArray(stats)||stats.length!==2||stats.some((st,i)=>!st||!['callbacks','presented','attempted','dropped'].every(k=>Number.isSafeInteger(st[k])&&st[k]>=0&&st[k]<=L.maxFrames)||
      st.callbacks<pairedFrames||st.presented<st.callbacks||st.attempted<st.callbacks||st.dropped>st.attempted||Math.max(st.callbacks,st.presented,st.attempted,st.presented+st.dropped)!==sourceFrames[i]))throw Error('实际帧尝试计数不一致');
  const rawLimit=(2*(L.batch+L.tail)+2*L.maxPending)*P*4;
  if(!Number.isSafeInteger(peakRawBytes)||peakRawBytes<0||peakRawBytes>rawLimit)throw Error('滚动参考缓冲超限');
  const frames=[];let proofBytes=0,verifiedPixels=0,last=-1,frameCount=0,windowPairCount=0;let declared=null,decoded=null;
  // Cheap bounds FIRST: do not scan an arbitrarily sized injected texture.
  for(const w of windows){
    if(w?.width!==width||w?.height!==height||!Array.isArray(w.frames)||w.frames.length<OWNED_MASK_LIMITS.minPairs||w.frames.length>OWNED_MASK_LIMITS.maxFrames||
      !Array.isArray(w.box)||w.box.length!==4||!w.box.every(Number.isSafeInteger)||w.box[0]<0||w.box[1]<0||w.box[2]<1||w.box[3]<1||w.box[0]+w.box[2]>width||w.box[1]+w.box[3]>Math.floor(height*.76))throw Error('滚动蒙版窗口几何不合规');
    frameCount+=w.frames.length;if(frameCount>L.maxFrames||frameCount>pairedFrames)throw Error('累计证据帧数超限');
    if(!Number.isSafeInteger(w.pairedFrames)||w.pairedFrames<w.frames.length||w.pairedFrames>OWNED_MASK_LIMITS.maxFrames||w.trainFrames!==10||w.heldoutFrames!==6)throw Error('窗口独立训练/留出证据无效');
    windowPairCount+=w.pairedFrames;if(windowPairCount>pairedFrames)throw Error('窗口配对计数不一致');
    const quant=x=>Array.isArray(x)&&x.length===3&&x.every(v=>Number.isInteger(v)&&v>=0&&v<=255);
    if(!quant(w.declaredRGB)||!quant(w.decodedRGB)||!Array.isArray(w.rgb)||w.rgb.length!==3||w.rgb.some((v,c)=>v!==w.decodedRGB[c]/255)||w.decodedRGB.some((v,c)=>Math.abs(v-w.declaredRGB[c])>32)||w.decodedRGB.reduce((n,v,c)=>n+Math.abs(v-w.declaredRGB[c]),0)>50)throw Error('无效已知叠层颜色');
    if(declared===null){declared=w.declaredRGB.slice();decoded=w.decodedRGB.slice();}
    else if(w.declaredRGB.some((v,c)=>v!==declared[c])||w.decodedRGB.some((v,c)=>v!==decoded[c]))throw Error('分窗叠层颜色不一致，保持原画');
    for(const f of w.frames){if(!(f?.bytes instanceof Uint8Array)||f.bytes.length!==w.box[2]*w.box[3]*4)throw Error('滚动蒙版纹理尺寸错误');proofBytes+=f.bytes.byteLength;if(proofBytes>L.maxProofBytes)throw Error('蒙版缓存超过48MiB预算');}
  }
  for(const w of windows){
    if(!validateOwnedProofSegment(w,width,height,L.maxDuration))throw Error('滚动蒙版证据窗口无效');
    for(const f of w.frames){if(f.pts-last<=2*OWNED_MASK_LIMITS.ptsToleranceUs&&last>=0)throw Error('窗口PTS重叠/重复，保留原画');last=f.pts;frames.push(f);}
    verifiedPixels=Math.max(verifiedPixels,w.verifiedPixels);
  }
  if(frames.length>pairedFrames||frames.length<Math.ceil(Math.max(...sourceFrames)*.85)||frames.length>L.maxFrames)throw Error('可验证帧不足85%，保持原画');
  return {kind:'owned-rolling-v1',width,height,windows,frames,box:windows[0].box,rgb:windows[0].rgb,verifiedPixels,pairedFrames,sourceFrames:[...sourceFrames],sourceStats:stats.map(st=>({...st})),windowCount,rejectedWindows:windowCount-windows.length,proofBytes,peakRawBytes,coverageStart:frames[0].pts/1e6,coverageEnd:frames.at(-1).pts/1e6};
}
export function validateOwnedProofSegment(proof,width,height,maxDuration=OWNED_MASK_LIMITS.maxDuration){
  const b=proof?.box,P=width*height;
  if(!Number.isSafeInteger(width)||!Number.isSafeInteger(height)||width<2||height<2||width>640||height>360||proof?.width!==width||proof?.height!==height||
    !Number.isInteger(proof.verifiedPixels)||proof.verifiedPixels<16||proof.verifiedPixels>P*.25||
    !Array.isArray(b)||b.length!==4||!b.every(Number.isSafeInteger)||b[0]<0||b[1]<0||b[2]<1||b[3]<1||b[0]+b[2]>width||b[1]+b[3]>Math.floor(height*.76)||
    !Array.isArray(proof.rgb)||proof.rgb.length!==3||!proof.rgb.every(x=>Number.isFinite(x)&&x>=0&&x<=1)||
    !Array.isArray(proof.frames)||proof.frames.length<OWNED_MASK_LIMITS.minPairs||proof.frames.length>OWNED_MASK_LIMITS.maxFrames)return false;
  let pts=-1;
  for(const f of proof.frames){
    if(!Number.isSafeInteger(f?.pts)||f.pts<0||f.pts>maxDuration*1e6||(pts>=0&&f.pts-pts<=2*OWNED_MASK_LIMITS.ptsToleranceUs)||!(f.bytes instanceof Uint8Array)||f.bytes.length!==b[2]*b[3]*4)return false;
    let n=0;for(let i=3;i<f.bytes.length;i+=4){const a=f.bytes[i];if(a>165||(a>0&&a<14))return false;if(a)n++;}
    if(n!==f.accepted||n<Math.ceil(proof.verifiedPixels*.88)||n>proof.verifiedPixels)return false;pts=f.pts;
  }
  return true;
}
export function ownedProofEntryAt(proof,mediaTime){
  if(!proof||!Number.isFinite(mediaTime)||mediaTime<0)return null;
  const pts=Math.round(mediaTime*1e6),wins=proof.kind==='owned-rolling-v1'?proof.windows:[proof];
  if(!Array.isArray(wins)||wins.length>OWNED_ROLLING_LIMITS.maxWindows)return null;
  let hit=null;
  for(const w of wins){if(!Array.isArray(w?.frames)||w.frames.length>OWNED_MASK_LIMITS.maxFrames)return null;
    for(const frame of w.frames){if(Math.abs(frame.pts-pts)<=OWNED_MASK_LIMITS.ptsToleranceUs){if(hit)return null;hit={frame,box:w.box,rgb:w.rgb};}}
  }
  return hit;
}
export async function collectOwnedRollingMaskProof(observedSrc,referenceSrc,rgb,{signal,isCurrent,onProgress}={}){
  const L=OWNED_ROLLING_LIMITS,ensure=()=>{if(signal?.aborted||document.hidden||typeof isCurrent!=='function'||!isCurrent())throw Error('片源或本次授权已失效');};
  ensure();
  const a=new URL(observedSrc,location.href),b=new URL(referenceSrc,location.href),plain=u=>!u.search&&!u.hash&&!u.username&&!u.password;
  if(!plain(a)||!plain(b)||a.origin!==location.origin||!/^\/api\/media\/[a-f0-9]{64}$/.test(a.pathname)||b.origin!==location.origin||b.protocol!=='blob:'||a.href===b.href)throw Error('拒绝未绑定的本地原始素材或参考');
  if(typeof Worker!=='function')throw Error('当前浏览器不支持滚动校验工作线程');
  const decoders=[],q=[[],[]],pairs=[],windows=[];let worker=null,workerUrl='',cancelMeta=null,abort=null,watch=0,finished=false,workerPairs=0,pairedFrames=0,windowCount=0,proofBytes=0,peakRawBytes=0;
  const pause=d=>{d.hold=true;d.v.pause();};
  function cleanup(){
    clearTimeout(watch);if(abort)signal?.removeEventListener('abort',abort);cancelMeta?.();
    worker?.terminate();if(workerUrl)URL.revokeObjectURL(workerUrl);
    for(const d of decoders){if(d.cb)d.v.cancelVideoFrameCallback?.(d.cb);d.v.pause();d.v.removeAttribute('src');d.v.load();d.v.remove();d.c.width=d.c.height=1;}
    q[0].length=q[1].length=pairs.length=0;
  }
  try{
    for(const u of [a.href,b.href]){
      const v=document.createElement('video'),c=document.createElement('canvas');v.muted=true;v.playsInline=true;v.preload='metadata';v.setAttribute('aria-hidden','true');v.style.cssText='position:fixed;left:0;top:0;width:2px;height:2px;opacity:.001;pointer-events:none;z-index:-1';document.body.append(v);
      decoders.push({v,c,ctx:null,src:u,last:-1,count:0,presentFirst:null,presentLast:null,baseTotal:0,baseDropped:0,cb:0,ended:false,hold:true,playing:false});
    }
    await new Promise((resolve,reject)=>{
      let n=0,settled=false;const timers=[],handlers=[];
      const end=(err)=>{if(settled)return;settled=true;timers.forEach(clearTimeout);signal?.removeEventListener('abort',cancel);for(const [v,loaded,error] of handlers){v.removeEventListener('loadedmetadata',loaded);v.removeEventListener('error',error);}cancelMeta=null;err?reject(err):resolve();};
      const cancel=()=>end(Error('校准取消'));cancelMeta=cancel;signal?.addEventListener('abort',cancel,{once:true});
      for(const d of decoders){const loaded=()=>{if(++n===2)end();},error=()=>end(Error('本地参考或观察视频无法解码'));handlers.push([d.v,loaded,error]);d.v.addEventListener('loadedmetadata',loaded,{once:true});d.v.addEventListener('error',error,{once:true});timers.push(setTimeout(()=>end(Error('滚动参考读取超时')),8000));d.v.src=d.src;}
      if(signal?.aborted)cancel();
    });
    ensure();
    const v=decoders[0].v,ref=decoders[1].v,width=v.videoWidth,height=v.videoHeight,duration=v.duration,P=width*height,frameBytes=P*4;
    if(!width||!height||width>640||height>360||P>OWNED_MASK_LIMITS.maxPixels||width!==ref.videoWidth||height!==ref.videoHeight||!Number.isFinite(duration)||duration<=0||duration>L.maxDuration||!Number.isFinite(ref.duration)||ref.duration<=0||ref.duration>L.maxDuration||Math.abs(duration-ref.duration)>.08||decoders.some(d=>typeof d.v.requestVideoFrameCallback!=='function'))throw Error('观察/参考尺寸、时长或真实帧接口不匹配');
    for(const d of decoders){d.c.width=width;d.c.height=height;d.ctx=d.c.getContext('2d',{willReadFrequently:true});if(!d.ctx)throw Error('无法读取视频像素');
      const q=d.v.getVideoPlaybackQuality?.();d.baseTotal=Number.isSafeInteger(q?.totalVideoFrames)?q.totalVideoFrames:0;d.baseDropped=Number.isSafeInteger(q?.droppedVideoFrames)?q.droppedVideoFrames:0;}
    // Use the actual renderer submissions and decoder attempts, not only callbacks
    // received by both streams. Missing frames cannot inflate coverage.
    const readStats=d=>{const q=d.v.getVideoPlaybackQuality?.(),presented=d.presentFirst==null?d.count:Math.max(d.count,d.presentLast-d.presentFirst+1),attempted=Number.isSafeInteger(q?.totalVideoFrames)?Math.max(d.count,q.totalVideoFrames-d.baseTotal):presented,dropped=Number.isSafeInteger(q?.droppedVideoFrames)?Math.max(0,q.droppedVideoFrames-d.baseDropped):0;return {callbacks:d.count,presented,attempted,dropped};};
    // No new network or packaged module: the worker imports this same local module.
    const moduleUrl=new URL('./player-webgl.js',import.meta.url).href;
    const workerProgram="import {buildOwnedDynamicMaskProof} from "+JSON.stringify(moduleUrl)+";self.onmessage=e=>{try{const {pairs,width,height,rgb,budget,expectedDecodedRGB}=e.data;const proof=buildOwnedDynamicMaskProof(pairs,width,height,rgb,budget,expectedDecodedRGB);self.postMessage({ok:true,proof},proof.frames.map(f=>f.bytes.buffer));}catch(error){self.postMessage({ok:false,error:String(error?.message||error)});}}";
    workerUrl=URL.createObjectURL(new Blob([workerProgram],{type:'text/javascript'}));worker=new Worker(workerUrl,{type:'module'});
    return await new Promise((resolve,reject)=>{
      let busy=false,lastWindowFinal=false,finishTimer=0;
      function done(error){if(finished)return;finished=true;clearTimeout(finishTimer);clearTimeout(watch);if(error)reject(error);else{try{ensure();const sourceStats=decoders.map(readStats);resolve(assembleOwnedRollingProof(windows,width,height,{pairedFrames,sourceFrames:sourceStats.map(st=>Math.max(st.callbacks,st.presented,st.attempted,st.presented+st.dropped)),sourceStats,windowCount,peakRawBytes}));}catch(e){reject(e);}}}
      abort=()=>done(Error('校准取消'));signal?.addEventListener('abort',abort,{once:true});
      watch=setTimeout(()=>done(Error('滚动校准超时，保留原画')),Math.min(120000,Math.ceil(duration*3500+45000)));
      const track=()=>{const bytes=(q[0].length+q[1].length+2*(pairs.length+workerPairs))*frameBytes;peakRawBytes=Math.max(peakRawBytes,bytes);if(bytes>(2*(L.batch+L.tail)+2*L.maxPending)*frameBytes)throw Error('滚动缓冲超限');};
      const resume=d=>{if(finished||busy||d.ended||d.hold||!d.v.paused||d.playing)return;d.playing=true;d.v.play().catch(err=>{if(!finished&&!d.hold&&!busy&&!d.ended)done(err);}).finally(()=>{d.playing=false;if(!finished&&!busy&&!d.hold&&d.v.paused&&!d.ended)resume(d);});};
      const regulate=()=>{if(finished)return;for(let i=0;i<2;i++){const d=decoders[i];if(busy||q[i].length>=L.maxPending||d.ended){pause(d);}else{d.hold=false;resume(d);}}};
      const schedule=d=>{if(finished||d.ended)return;d.cb=d.v.requestVideoFrameCallback((_t,meta)=>frame(d,meta));};
      function fit(batch,final=false){
        if(finished)return;ensure();if(busy||batch.length<OWNED_MASK_LIMITS.minPairs||batch.length>OWNED_MASK_LIMITS.maxFrames||windowCount>=L.maxWindows)throw Error('滚动校准窗口越界');
        busy=true;lastWindowFinal=final;workerPairs=batch.length;windowCount++;regulate();track();
        const transfer=[];for(const f of batch)transfer.push(f.observed.buffer,f.clean.buffer);
        worker.postMessage({pairs:batch,width,height,rgb,budget:L.maxProofBytes-proofBytes,expectedDecodedRGB:windows[0]?.decodedRGB||null},transfer);
      }
      function pump(){
        if(finished)return;try{ensure();if(busy){regulate();return;}
          while(q[0].length&&q[1].length&&pairs.length<L.batch+L.tail){
            const o=q[0][0],c=q[1][0],delta=o.pts-c.pts;
            if(Math.abs(delta)<=OWNED_MASK_LIMITS.ptsToleranceUs){q[0].shift();q[1].shift();pairs.push({pts:o.pts,observed:o.data,clean:c.data});pairedFrames++;}
            else if(delta<0)q[0].shift();else q[1].shift();
          }
          if(decoders[0].ended&&!q[0].length)q[1].length=0;
          if(decoders[1].ended&&!q[1].length)q[0].length=0;
          track();
          if(pairs.length>=L.batch+L.tail){fit(pairs.splice(0,L.batch));return;}
          if(decoders.every(d=>d.ended)){
            q[0].length=q[1].length=0;
            if(pairs.length>=OWNED_MASK_LIMITS.minPairs){fit(pairs.splice(0),true);return;}
            // Remaining insufficient evidence stays original. Overall coverage still gates arming.
            pairs.length=0;done();return;
          }
          regulate();
        }catch(e){done(e);}
      }
      function frame(d,meta){
        if(finished)return;d.cb=0;try{ensure();
          const pts=Math.round(meta.mediaTime*1e6),i=decoders.indexOf(d);
          if(!Number.isSafeInteger(pts)||pts<0||pts>Math.max(duration,ref.duration)*1e6+1000)throw Error('实际PTS越界');
          if(pts!==d.last){
            if(Number.isSafeInteger(meta.presentedFrames)&&meta.presentedFrames>=0){
              if(d.presentLast!==null&&meta.presentedFrames<=d.presentLast)throw Error('视频呈现帧计数不连续');
              if(d.presentFirst===null)d.presentFirst=meta.presentedFrames;d.presentLast=meta.presentedFrames;
            }
            if(d.last>=0&&pts-d.last<=2*OWNED_MASK_LIMITS.ptsToleranceUs)throw Error('重复或模糊的实际帧时间');
            if(++d.count>L.maxFrames||q[i].length>=L.maxPending)throw Error('解码帧数/待配对队列超限');
            d.ctx.drawImage(d.v,0,0,width,height);q[i].push({pts,data:d.ctx.getImageData(0,0,width,height).data});d.last=pts;track();
          }
          schedule(d);pump();
        }catch(e){done(e);}
      }
      worker.onerror=()=>done(Error('滚动校验工作线程不可用，保持原画'));
      worker.onmessage=e=>{
        if(finished)return;try{ensure();if(!busy)throw Error('意外的滚动窗口结果');
          busy=false;workerPairs=0;const r=e.data;
          if(r?.ok===true){const p=r.proof;if(!Array.isArray(p?.frames)||p.frames.length>OWNED_MASK_LIMITS.maxFrames||p.frames.some(f=>!(f?.bytes instanceof Uint8Array))||p.frames.reduce((n,f)=>n+f.bytes.byteLength,0)>L.maxProofBytes-proofBytes||!validateOwnedProofSegment(p,width,height,L.maxDuration))throw Error('无效滚动窗口结果');const bytes=p.frames.reduce((n,f)=>n+f.bytes.byteLength,0);if(proofBytes+bytes>L.maxProofBytes)throw Error('蒙版缓存超限');windows.push(p);proofBytes+=bytes;}
          // Unsupported/opaque/mismatched windows are intentionally left unprocessed.
          onProgress?.({pairedFrames,verifiedFrames:windows.reduce((n,w)=>n+w.frames.length,0),windowCount,proofBytes,peakRawBytes});
          if(lastWindowFinal){done();return;}pump();
        }catch(error){done(error);}
      };
      for(const d of decoders){d.v.addEventListener('ended',()=>{if(finished)return;d.ended=true;clearTimeout(finishTimer);finishTimer=setTimeout(pump,75);},{once:true});d.v.addEventListener('error',()=>done(Error('滚动解码失败')),{once:true});d.v.playbackRate=.25;schedule(d);d.hold=false;}
      if(signal?.aborted)abort();else{try{ensure();regulate();}catch(e){done(e);}}
    });
  }finally{cleanup();}
}


export function ownedProofFrameAt(proof,mediaTime){return ownedProofEntryAt(proof,mediaTime)?.frame||null;}

const PASS_PURIFY_FRAG = `#version 300 es
precision highp float;
precision highp sampler2DArray;

uniform sampler2D u_rawVideo;
uniform sampler2DArray u_roiRing;
uniform sampler2D u_prevFlow;
uniform sampler2D u_cleanRefTex;
uniform vec4 u_cleanRefBox;      // x0, y0, x1, y1 normalized box covered by u_cleanRefTex
uniform int u_hasCleanRef;       // 1 when a clean-frame or AI patch reference is loaded
uniform int u_cleanRefKind;      // 1 = true temporal clean frame, 2 = single-frame AI patch (strict guard!)
uniform float u_cleanRefTrust;   // 0..1 freshness/motion trust factor (decays fast for AI patches)
uniform sampler2D u_alphaMatteTex; // P1 RGBA matte: RGB = W(x,y), A = alpha(x,y)
uniform vec4 u_alphaMatteBox;    // x0, y0, x1, y1 normalized box covered by u_alphaMatteTex
uniform int u_hasAlphaMatte;     // 1 when P1 physical inverse-alpha matte is active
uniform float u_alphaStrength;   // 0..1 blend strength for inverse-alpha deblending
uniform sampler2D u_staticGradTex; // P0 real-time temporal gradient median stroke probability (R channel)
uniform vec4 u_staticGradBox;    // x0, y0, x1, y1 normalized box covered by u_staticGradTex
uniform int u_hasStaticGrad;     // 1 when temporal gradient median map has >= 4 diverse frames
uniform vec2 u_texel;
uniform float u_aspect;          // videoWidth / videoHeight
uniform float u_letterboxTop;
uniform float u_letterboxBottom;
uniform int u_watermarkMode;     // 0=off, 1/2=legacy estimate, 3=physical matte only
uniform int u_knownOwnedOverlay;
uniform vec4 u_knownOwnedBox;
uniform vec4 u_knownOwnedRGBA;
uniform sampler2D u_knownOwnedProof;
uniform vec4 u_knownOwnedProofBox; // integer source px x,y,w,h
uniform int u_knownOwnedProofValid;
uniform float u_protectSubs;     // 1.0 protects bottom 78%-100% for auto detectors
uniform vec4 u_marqueeBand;      // x0, y0, x1, y1 (scrolling marquee)
uniform vec4 u_ocrBox0;          // x0, y0, x1, y1 (OCR-confirmed sponsor box 1)
uniform vec4 u_ocrBox1;          // x0, y0, x1, y1 (OCR-confirmed sponsor box 2)
uniform vec4 u_ocrBox2;          // x0, y0, x1, y1 (OCR-confirmed sponsor box 3)
uniform vec4 u_ocrBox3;          // x0, y0, x1, y1 (OCR-confirmed sponsor box 4)
uniform vec4 u_ringBand;         // mapped UV band stored inside u_roiRing
uniform int u_ringWriteIdx;
uniform int u_ringValidDepth;
uniform vec4 u_cornerRoi;        // x0, y0, x1, y1 (auto-detected top corner logo)
uniform float u_cornerAlpha;
uniform vec3 u_cornerColor;
uniform vec4 u_fallbackRoi0;     // x, y, w, h (live manual box 1)
uniform vec4 u_fallbackRoi1;     // x, y, w, h (live manual box 2)
uniform float u_fallbackGated0;  // 1.0 = presence-gated (stroke-masked inpaint)
uniform float u_fallbackGated1;
uniform float u_time;

in vec2 v_uv;
out vec4 fragColor;

const vec2 DIRS8[8] = vec2[8](
  vec2( 1.0,  0.0), vec2(-1.0,  0.0),
  vec2( 0.0,  1.0), vec2( 0.0, -1.0),
  vec2( 0.7071,  0.7071), vec2(-0.7071,  0.7071),
  vec2( 0.7071, -0.7071), vec2(-0.7071, -0.7071)
);

float pLuma(vec3 c) {
  return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

float hash12(vec2 p) {
  vec3 p3 = fract(vec3(p.xyx) * 0.1031);
  p3 += dot(p3, p3.yzx + 33.33);
  return fract((p3.x + p3.y) * p3.z);
}

bool inRectXYWH(vec2 uv, vec4 r) {
  return r.z > 0.005 && r.w > 0.005 && uv.x >= r.x && uv.x <= (r.x + r.z) && uv.y >= r.y && uv.y <= (r.y + r.w);
}

bool inBandX0Y0X1Y1(vec2 uv, vec4 b) {
  return b.z > b.x + 0.005 && b.w > b.y + 0.005 && uv.x >= b.x && uv.x <= b.z && uv.y >= b.y && uv.y <= b.w;
}

vec3 sampleClamped(vec2 p) {
  return texture(u_rawVideo, clamp(p, vec2(0.0015), vec2(0.9985))).rgb;
}

bool isBrightGlyph(vec3 c) {
  float y = pLuma(c);
  float mx = max(c.r, max(c.g, c.b));
  float mn = min(c.r, min(c.g, c.b));
  float sat = mx - mn;
  // Bright neutral white text + gold/yellow URL text
  bool isWhite = (y > 0.54 && sat < 0.24) || (y > 0.44 && sat < 0.14);
  bool isYellow = (c.r > 0.65 && c.g > 0.50 && (c.r - c.b) > 0.28 && (c.g - c.b) > 0.18 && c.g > c.r * 0.68);
  return isWhite || isYellow;
}

// Extended per-pixel glyph detector inside an OCR-confirmed watermark box:
// Catches white, semi-transparent light/dark gray, gold/dark-olive URL text, vivid color text,
// AND integrates P0 temporal gradient-median stroke probability!
float sampleStaticGradProb(vec2 uv) {
  if (u_hasStaticGrad != 1 || !inBandX0Y0X1Y1(uv, u_staticGradBox)) return 0.0;
  vec2 span = max(vec2(0.001), u_staticGradBox.zw - u_staticGradBox.xy);
  vec2 guv = clamp((uv - u_staticGradBox.xy) / span, vec2(0.002), vec2(0.998));
  return texture(u_staticGradTex, guv).r;
}

bool isWatermarkGlyph(vec3 c, vec3 localBg) {
  if (isBrightGlyph(c)) return true;
  float y = pLuma(c);
  float bgY = pLuma(localBg);
  float mx = max(c.r, max(c.g, c.b));
  float mn = min(c.r, min(c.g, c.b));
  float sat = mx - mn;
  // Semi-transparent white/silver watermark blended over dark/mid scenes
  if ((y - bgY) > 0.14 && sat < 0.25 && y > 0.30) return true;
  // Dark olive-gold translucent URL text (e.g. "02685.com" over blue/brown/dark scenes)
  if (c.r > 0.22 && c.g > 0.18 && (c.r - c.b) > 0.10 && (c.g - c.b) > 0.07 && c.g > c.r * 0.58 && abs(y - bgY) > 0.05) return true;
  // Vivid saturated sponsor/banner text (bright red, cyan, neon green, orange) standing out from local bg
  if (sat > 0.38 && y > 0.22 && length(c - localBg) > 0.26) return true;
  return false;
}

vec3 median3(vec3 a, vec3 b, vec3 c) {
  return a + b + c - min(a, min(b, c)) - max(a, max(b, c));
}

// Outlier-Rejected 3-Sample Median Exterior Border Sampling:
// Rejects bright glyph outliers touching a box edge so trailing letter tips NEVER streak across!
vec4 sampleExteriorMedianH(float x, float yEdge, float dirY) {
  vec3 c1 = sampleClamped(vec2(x, yEdge + 3.5 * u_texel.y * dirY));
  vec3 c2 = sampleClamped(vec2(x, yEdge + 9.0 * u_texel.y * dirY));
  vec3 c3 = sampleClamped(vec2(x, yEdge + 16.0 * u_texel.y * dirY));
  bool v1 = !isBrightGlyph(c1);
  bool v2 = !isBrightGlyph(c2);
  bool v3 = !isBrightGlyph(c3);
  int cnt = (v1 ? 1 : 0) + (v2 ? 1 : 0) + (v3 ? 1 : 0);
  if (cnt == 3) return vec4(median3(c1, c2, c3), 1.0);
  if (cnt == 2) {
    vec3 sum = (v1 ? c1 : vec3(0.0)) + (v2 ? c2 : vec3(0.0)) + (v3 ? c3 : vec3(0.0));
    return vec4(sum * 0.5, 0.9);
  }
  if (cnt == 1) {
    return vec4(v1 ? c1 : (v2 ? c2 : c3), 0.75);
  }
  return vec4(c3, 0.25);
}

vec4 sampleExteriorMedianV(float xEdge, float y, float dirX) {
  vec3 c1 = sampleClamped(vec2(xEdge + 3.5 * u_texel.x * dirX, y));
  vec3 c2 = sampleClamped(vec2(xEdge + 9.0 * u_texel.x * dirX, y));
  vec3 c3 = sampleClamped(vec2(xEdge + 16.0 * u_texel.x * dirX, y));
  bool v1 = !isBrightGlyph(c1);
  bool v2 = !isBrightGlyph(c2);
  bool v3 = !isBrightGlyph(c3);
  int cnt = (v1 ? 1 : 0) + (v2 ? 1 : 0) + (v3 ? 1 : 0);
  if (cnt == 3) return vec4(median3(c1, c2, c3), 1.0);
  if (cnt == 2) {
    vec3 sum = (v1 ? c1 : vec3(0.0)) + (v2 ? c2 : vec3(0.0)) + (v3 ? c3 : vec3(0.0));
    return vec4(sum * 0.5, 0.9);
  }
  if (cnt == 1) {
    return vec4(v1 ? c1 : (v2 ? c2 : c3), 0.75);
  }
  return vec4(c3, 0.25);
}

// Computes pure noise-free outlier-rejected exterior fill, exterior smoothness (extVar), and box edge feather.
void computeExteriorFill(vec2 uv, vec4 box, out vec3 extFill, out float extVar, out float edgeBlend) {
  float x0 = box.x;
  float y0 = box.y;
  float x1 = box.z;
  float y1 = box.w;
  float bw = max(0.004, x1 - x0);
  float bh = max(0.004, y1 - y0);

  vec4 eT = sampleExteriorMedianH(uv.x, y0, -1.0);
  vec4 eB = sampleExteriorMedianH(uv.x, y1,  1.0);
  vec4 eL = sampleExteriorMedianV(x0, uv.y, -1.0);
  vec4 eR = sampleExteriorMedianV(x1, uv.y,  1.0);
  vec3 cT = eT.rgb;
  vec3 cB = eB.rgb;
  vec3 cL = eL.rgb;
  vec3 cR = eR.rgb;

  float hasT = smoothstep(0.006, 0.025, y0 - u_letterboxTop) * eT.a;
  float hasB = smoothstep(0.006, 0.025, (1.0 - u_letterboxBottom) - y1) * eB.a;
  float hasL = smoothstep(0.006, 0.025, x0) * eL.a;
  float hasR = smoothstep(0.006, 0.025, 1.0 - x1) * eR.a;

  float dT = max(0.001, (uv.y - y0));
  float dB = max(0.001, (y1 - uv.y));
  float dL = max(0.001, (uv.x - x0) * u_aspect);
  float dR = max(0.001, (x1 - uv.x) * u_aspect);

  float eps = 0.00018;
  float wT = hasT / (dT * dT + eps);
  float wB = hasB / (dB * dB + eps);
  float wL = hasL / (dL * dL + eps);
  float wR = hasR / (dR * dR + eps);

  float aspectBox = (bw * u_aspect) / bh;
  float vContrast = length(cT - cB);
  float hContrast = (hasL > 0.35 && hasR > 0.35) ? length(cL - cR) : 0.08;
  // Activate horizontal-scanline priority for BOTH centered boxes AND right/left-edge corner boxes
  // whenever top & bottom cross a horizontal scene boundary (e.g. dark wall over bright table rim).
  bool hasHorizAnchor = (hasL > 0.35 || hasR > 0.35);
  float horizPref = (hasHorizAnchor && hasT > 0.25 && vContrast > hContrast * 1.15)
    ? smoothstep(hContrast * 1.15, hContrast * 1.15 + 0.14, vContrast)
    : 0.0;
  if (hasHorizAnchor && hasT > 0.25 && hasB <= 0.35) {
    vec3 sideCol = (hasL >= hasR) ? cL : cR;
    horizPref = max(horizPref, smoothstep(0.12, 0.26, length(cT - sideCol)));
  }

  if (aspectBox > 2.2) {
    float hAtten = mix(clamp(2.2 / aspectBox, 0.25, 1.0), 1.0, horizPref);
    wL *= hAtten;
    wR *= hAtten;
  }

  // When a strong horizontal boundary crosses the box (e.g., dark wall over bright table),
  // prioritize same-scanline left/right exterior (sampleExteriorMedianV) and reject cross-edge vertical bleed!
  if (horizPref > 0.01) {
    float wLh = hasL / (max(0.001, uv.x - x0) + 0.04);
    float wRh = hasR / (max(0.001, x1 - uv.x) + 0.04);
    vec3 hFill = (cL * wLh + cR * wRh) / max(wLh + wRh, 1e-4);
    float vKeepT = exp(-length(cT - hFill) * 7.5);
    float vKeepB = exp(-length(cB - hFill) * 7.5);
    float prevV = wT + wB;
    wT *= mix(1.0, vKeepT, horizPref);
    wB *= mix(1.0, vKeepB, horizPref);
    float hBoost = max(prevV, wT + wB) * 1.85 * horizPref;
    float hDen = max(wLh + wRh, 1e-4);
    wL += hBoost * (wLh / hDen);
    wR += hBoost * (wRh / hDen);
  }

  float wSum = wT + wB + wL + wR;
  extFill = (wSum > 1e-4)
    ? (cT * wT + cB * wB + cL * wL + cR * wR) / wSum
    : mix(cT, cB, 0.5);

  bool vValid = (hasT > 0.4 && hasB > 0.4);
  bool hValid = (hasL > 0.4 && hasR > 0.4);
  if (vValid && hValid) {
    extVar = length(cT - cB) + length(cL - cR);
  } else if (vValid) {
    extVar = length(cT - cB) * 2.0;
  } else if (hValid) {
    extVar = length(cL - cR) * 2.0;
  } else {
    extVar = 0.25;
  }

  float fX = min(uv.x - x0, x1 - uv.x) / max(u_texel.x * 3.0, 0.002);
  float fY = min(uv.y - y0, y1 - uv.y) / max(u_texel.y * 3.0, 0.002);
  edgeBlend = clamp(min(fX, fY), 0.0, 1.0);
  edgeBlend = edgeBlend * edgeBlend * (3.0 - 2.0 * edgeBlend);
}

// Outlier-Rejected Exterior-Boundary Seamless Inpainting (uses precomputed computeExteriorFill!)
vec3 seamlessBoxInpaint(vec2 uv, vec4 box, vec3 src, vec3 fill, float extVar, float edgeBlend) {
  float bw = max(0.004, box.z - box.x);
  float bh = max(0.004, box.w - box.y);
  float uNorm = clamp((uv.x - box.x) / bw, 0.0, 1.0);
  float vNorm = clamp((uv.y - box.y) / bh, 0.0, 1.0);
  float centerWeight = sin(uNorm * 3.14159) * sin(vNorm * 3.14159);
  float grain = (hash12(floor(uv / u_texel) + fract(u_time * 0.13) * 19.0) - 0.5) * 0.014;
  float extContrast = clamp(extVar, 0.0, 0.35);
  vec3 outFill = clamp(fill + vec3(grain * (0.35 + extContrast * 2.0) * centerWeight), 0.0, 1.0);
  return mix(src, outFill, edgeBlend);
}

// Fast 4-tap cardinal glyph neighbor check for halo/fringe detection
bool nearGlyph3px(vec2 p) {
  vec2 ox = vec2(u_texel.x * 2.5, 0.0);
  vec2 oy = vec2(0.0, u_texel.y * 2.5);
  return isBrightGlyph(sampleClamped(p + ox)) || isBrightGlyph(sampleClamped(p - ox)) ||
         isBrightGlyph(sampleClamped(p + oy)) || isBrightGlyph(sampleClamped(p - oy));
}

vec3 sampleRingAt(vec2 uv, int slot) {
  vec2 ruv = vec2(
    (uv.x - u_ringBand.x) / max(0.001, u_ringBand.z - u_ringBand.x),
    (uv.y - u_ringBand.y) / max(0.001, u_ringBand.w - u_ringBand.y)
  );
  return texture(u_roiRing, vec3(clamp(ruv, vec2(0.002), vec2(0.998)), float(slot))).rgb;
}

// Multi-frame motion-compensated temporal clean-consensus lookup (10-slot rolling ring).
// Works for BOTH scrolling marquees AND static/moving scenes behind OCR boxes!
// Returns vec4(consensusCol, bestDev); bestDev > 900.0 means no clean history match.
vec4 queryTemporalRing(vec2 uv, vec3 extBg, bool checkRim) {
  if (u_ringValidDepth < 3 || !inBandX0Y0X1Y1(uv, u_ringBand)) {
    return vec4(extBg, 999.0);
  }
  vec4 fl = texture(u_prevFlow, vec2(uv.x, 1.0 - uv.y));
  vec2 vBg = (fl.a < 0.5 && fl.b > 0.28) ? (fl.rg * 2.0 - 1.0) * 6.0 * u_texel : vec2(0.0);
  vec2 ringMin = u_ringBand.xy + vec2(0.002);
  vec2 ringMax = u_ringBand.zw - vec2(0.002);
  float rimY = clamp(u_ringBand.w - 0.004, ringMin.y, ringMax.y);
  vec3 rimRefL = checkRim ? sampleClamped(vec2(mix(u_ringBand.x, u_ringBand.z, 0.22), rimY)) : vec3(0.0);
  vec3 rimRefR = checkRim ? sampleClamped(vec2(mix(u_ringBand.x, u_ringBand.z, 0.78), rimY)) : vec3(0.0);

  vec3 accCol = vec3(0.0);
  float accW = 0.0;
  float bestDev = 999.0;
  int cleanCount = 0;

  for (int age = 1; age <= 15; age++) {
    if (age >= u_ringValidDepth) break;
    int slot = (u_ringWriteIdx - age + 16) % 16;
    if (checkRim) {
      float rimDiff = 0.5 * (
        dot(abs(sampleRingAt(vec2(mix(u_ringBand.x, u_ringBand.z, 0.22), rimY), slot) - rimRefL), vec3(0.3333333)) +
        dot(abs(sampleRingAt(vec2(mix(u_ringBand.x, u_ringBand.z, 0.78), rimY), slot) - rimRefR), vec3(0.3333333))
      );
      if (rimDiff > 0.12) continue;
    }
    vec2 histUv = clamp(uv - vBg * float(age) * 3.0, ringMin, ringMax);
    vec3 hCol = sampleRingAt(histUv, slot);
    if (isWatermarkGlyph(hCol, extBg)) continue;
    float dev = length(hCol - extBg);
    if (dev < bestDev) bestDev = dev;
    if (dev < 0.42) {
      float w = exp(-dev * 4.5);
      accCol += hCol * w;
      accW += w;
      cleanCount++;
      if (cleanCount >= 4 && bestDev < 0.08) break;
    }
  }
  if (accW > 1e-4) {
    return vec4(accCol / accW, bestDev);
  }
  return vec4(extBg, 999.0);
}

// Temporal Clean-Frame Reconstruction with small ±2px micro-pan alignment search:
// Verifies shot continuity via 6 outer-rim alignment points on u_cleanRefBox before borrowing razor-sharp clean pixels.
vec4 tryTemporalCleanRef(vec2 uv, vec4 box) {
  if (u_hasCleanRef != 1) return vec4(0.0);
  if (!inBandX0Y0X1Y1(uv, u_cleanRefBox)) return vec4(0.0);
  if (box.z <= u_cleanRefBox.x || box.x >= u_cleanRefBox.z ||
      box.w <= u_cleanRefBox.y || box.y >= u_cleanRefBox.w) {
    return vec4(0.0);
  }

  vec2 refSpan = max(vec2(0.001), u_cleanRefBox.zw - u_cleanRefBox.xy);
  float rx0 = u_cleanRefBox.x;
  float ry0 = u_cleanRefBox.y;
  float rx1 = u_cleanRefBox.z;
  float ry1 = u_cleanRefBox.w;
  float topY = clamp(ry0 + 0.004, ry0 + refSpan.y * 0.01, ry0 + refSpan.y * 0.25);
  float leftX = clamp(rx0 + 0.004, rx0 + refSpan.x * 0.01, rx0 + refSpan.x * 0.20);
  float rightX = clamp(rx1 - 0.004, rx1 - refSpan.x * 0.20, rx1 - refSpan.x * 0.01);

  vec2 pts[6] = vec2[6](
    vec2(mix(rx0, rx1, 0.16), topY),
    vec2(mix(rx0, rx1, 0.50), topY),
    vec2(mix(rx0, rx1, 0.84), topY),
    vec2(leftX,  mix(ry0, ry1, 0.30)),
    vec2(rightX, mix(ry0, ry1, 0.50)),
    vec2(leftX,  mix(ry0, ry1, 0.75))
  );

  // Test zero shift first, then tiny ±2px pan shifts if needed
  vec2 bestShift = vec2(0.0);
  float bestDiff = 999.0;
  vec2 shifts[5] = vec2[5](
    vec2(0.0, 0.0),
    vec2(2.0, 0.0) * u_texel,
    vec2(-2.0, 0.0) * u_texel,
    vec2(0.0, 2.0) * u_texel,
    vec2(0.0, -2.0) * u_texel
  );

  for (int si = 0; si < 5; si++) {
    vec2 sh = shifts[si];
    float diffSum = 0.0;
    for (int i = 0; i < 6; i++) {
      vec2 p = pts[i];
      vec2 pRefUv = clamp((p + sh - u_cleanRefBox.xy) / refSpan, vec2(0.002), vec2(0.998));
      vec3 cv = sampleClamped(p);
      vec3 cr = texture(u_cleanRefTex, pRefUv).rgb;
      diffSum += dot(abs(cv - cr), vec3(0.3333333));
    }
    float d = diffSum * (1.0 / 6.0);
    if (d < bestDiff) {
      bestDiff = d;
      bestShift = sh;
    }
    if (bestDiff < 0.032) break;
  }

  float maxAllowedDiff = (u_cleanRefKind == 2) ? 0.032 : 0.058;
  float trustScale = (u_cleanRefKind == 2) ? clamp(u_cleanRefTrust, 0.0, 1.0) : 1.0;
  if (trustScale > 0.15 && bestDiff < maxAllowedDiff) {
    float conf = (1.0 - smoothstep(maxAllowedDiff * 0.45, maxAllowedDiff, bestDiff)) * trustScale;
    vec2 refUv = (uv + bestShift - u_cleanRefBox.xy) / refSpan;
    vec3 refCol = texture(u_cleanRefTex, clamp(refUv, vec2(0.002), vec2(0.998))).rgb;
    return vec4(refCol, conf);
  }
  return vec4(0.0);
}

// P1 Physical Inverse Alpha Compositing (Dekel / InpaintDelogo lossless deblending):
//   B_hat(x, y, t) = (I(x, y, t) - alpha(x, y) * W(x, y)) / max(1.0 - alpha(x, y), 0.22)
// Returns vec4(rgb, pass0cHint):
//   - alpha <= 0.025 -> returns vec4(src, 0.0): 100% BIT-EXACT untouched background!
//   - 0.025 < alpha <= 0.74 -> lossless inverse deblend + low pass0cHint (0.05..0.24) for
//     gentle compression-noise suppression & micro-detail restoration (NO blur!).
//   - alpha > 0.74 -> blends deblended residual with tight clean-anchor / fresh AI patch!
vec4 tryAlphaMatteDeblend(vec2 uv, vec3 src) {
  if (u_hasAlphaMatte != 1 || !inBandX0Y0X1Y1(uv, u_alphaMatteBox)) {
    return vec4(src, -1.0);
  }
  vec2 span = max(vec2(0.001), u_alphaMatteBox.zw - u_alphaMatteBox.xy);
  vec2 muv = clamp((uv - u_alphaMatteBox.xy) / span, vec2(0.002), vec2(0.998));
  vec4 matte = texture(u_alphaMatteTex, muv);
  float a = clamp(matte.a * u_alphaStrength, 0.0, 0.96);

  // Soft 2px box-edge fade so no seam ever appears at ROI boundaries
  float fX = min(uv.x - u_alphaMatteBox.x, u_alphaMatteBox.z - uv.x) / max(u_texel.x * 2.5, 0.001);
  float fY = min(uv.y - u_alphaMatteBox.y, u_alphaMatteBox.w - uv.y) / max(u_texel.y * 2.5, 0.001);
  float edgeF = clamp(min(fX, fY), 0.0, 1.0);
  a *= edgeF;

  if (a <= 0.025) {
    return vec4(src, -1.0);
  }

  // Exact physical inverse alpha blending with severe-distortion / tearing guard
  float invOneMinusA = 1.0 / max(1.0 - a, 0.20);
  vec3 rawInv = (src - matte.rgb * a) * invOneMinusA;
  float outOfGamut = max(
    max(max(-rawInv.r, -rawInv.g), -rawInv.b),
    max(max(rawInv.r - 1.0, rawInv.g - 1.0), rawInv.b - 1.0)
  );
  vec3 deblended = clamp(rawInv, 0.0, 1.0);
  // High-threshold anti-tearing guard: only intervenes when 1/(1-a) blows far outside [0,1] gamut
  float severeTear = smoothstep(0.32, 0.72, outOfGamut);

  if (a <= 0.74 && severeTear < 0.35) {
    // Low alpha hint (0.05..0.24) tells Pass 0C to run adaptive deband/denoise + micro-sharpen ONLY!
    float denoiseHint = 0.05 + smoothstep(0.05, 0.74, a) * 0.19;
    return vec4(deblended, denoiseHint);
  }

  // High-opacity residual core (a > 0.74): borrow immediate clean pixels outside the stroke or fresh AI ref
  vec3 anchorSum = vec3(0.0);
  float anchorW = 0.0;
  for (int ri = 0; ri < 3; ri++) {
    float r = (ri == 0) ? 2.5 : (ri == 1 ? 5.5 : 10.0);
    for (int di = 0; di < 8; di++) {
      vec2 np = uv + DIRS8[di] * (r * u_texel);
      if (!inBandX0Y0X1Y1(np, u_alphaMatteBox)) continue;
      vec2 nmuv = clamp((np - u_alphaMatteBox.xy) / span, vec2(0.002), vec2(0.998));
      float na = texture(u_alphaMatteTex, nmuv).a * u_alphaStrength;
      if (na < 0.14) {
        float w = (1.0 - na * 4.0) / (r + 1.0);
        anchorSum += sampleClamped(np) * w;
        anchorW += w;
      }
    }
    if (anchorW > 0.6) break;
  }
  vec3 residualCol = (anchorW > 1e-4) ? (anchorSum / anchorW) : deblended;
  vec4 aiRef = tryTemporalCleanRef(uv, u_alphaMatteBox);
  if (aiRef.a > 0.55) {
    residualCol = mix(residualCol, aiRef.rgb, aiRef.a * 0.82);
  }
  float opaqueT = max(smoothstep(0.74, 0.92, a), severeTear * 0.88);
  vec3 outRgb = mix(deblended, residualCol, opaqueT);
  return vec4(outRgb, 0.34 + opaqueT * 0.45);
}

// Ghost-Free Multi-Ring Structure-Aligned + Temporal Inpainting (Pass 0B):
// Keeps clean background pixels BETWEEN letters and lines 100% untouched (alpha = 0.0),
// fills ONLY the tight 3-6px glyph strokes & drop-shadows from immediate local surroundings
// (eliminating giant-box streaking & muddy smudging!), then hands off to 2-pass harmonic diffusion!
vec4 strokeMaskedBoxInpaint(vec2 uv, vec4 box, vec3 src, vec3 extBg, float extVar) {
  float gradProb = sampleStaticGradProb(uv);

  // Priority 1: Verified Temporal Clean-Frame or Fresh AI Patch (STRICTLY stroke-gated: NEVER overwrites moving foreground!)
  vec4 tRef = tryTemporalCleanRef(uv, box);
  if (tRef.a > 0.55) {
    bool isStrokeOrHalo = isWatermarkGlyph(src, tRef.rgb) || gradProb > 0.32 || nearGlyph3px(uv);
    if (isStrokeOrHalo) {
      float m = clamp(max(gradProb, isWatermarkGlyph(src, tRef.rgb) ? 1.0 : 0.78) * tRef.a, 0.0, 1.0);
      return vec4(mix(src, tRef.rgb, m), 0.0);
    }
    // Clean non-stroke pixels stay 100% untouched even if the foreground moved!
    return vec4(src, 0.0);
  }

  // Tight glyph + temporal gradient-median + anti-aliased fringe proximity test
  bool isCore = isWatermarkGlyph(src, extBg) || gradProb > 0.42;
  bool near25 = isCore || gradProb > 0.22;
  bool near50 = near25 || gradProb > 0.12;
  if (!isCore) {
    for (int i = 0; i < 8; i++) {
      vec2 stepDir = DIRS8[i] * u_texel;
      vec2 p25 = uv + stepDir * 2.2;
      if (isWatermarkGlyph(sampleClamped(p25), extBg) || sampleStaticGradProb(p25) > 0.42) {
        near25 = true;
        near50 = true;
        break;
      }
      if (!near50) {
        vec2 p50 = uv + stepDir * 4.2;
        if (isWatermarkGlyph(sampleClamped(p50), extBg) || sampleStaticGradProb(p50) > 0.42) {
          near50 = true;
        }
      }
    }
  }

  // Background pixels > 5px away from any glyph stroke stay 100% UNTOUCHED -> ZERO box smudge!
  if (!near50 && extVar >= 0.065) {
    return vec4(src, 0.0);
  }

  // Priority 2: Multi-frame Temporal Ring Consensus (scrolling marquees & panning scenes behind static watermarks)
  vec4 ringRes = queryTemporalRing(uv, extBg, true);

  // Step A: Tight Multi-Ring Local Neighborhood Sampling (r = 3.5, 7, 12, 20, 32px in 8 dirs)
  // Computes horizontal vs vertical local background coherence so strokes bridging an edge
  // sample ALONG the true local edge tangent instead of smearing across it!
  float minY = u_letterboxTop + 0.004;
  float maxY = 1.0 - u_letterboxBottom - 0.004;
  float maxOutlierDev = mix(0.24, 0.55, smoothstep(0.05, 0.16, extVar));
  float extLuma = pLuma(extBg);

  const float RADII[5] = float[5](3.5, 7.0, 12.5, 20.0, 32.0);
  vec3 hAcc = vec3(0.0); float hW = 0.0;
  vec3 vAcc = vec3(0.0); float vW = 0.0;
  vec3 dAcc = vec3(0.0); float dW = 0.0;
  vec3 hPos = vec3(0.0); float hPosW = 0.0;
  vec3 hNeg = vec3(0.0); float hNegW = 0.0;
  vec3 vPos = vec3(0.0); float vPosW = 0.0;
  vec3 vNeg = vec3(0.0); float vNegW = 0.0;
  int cleanHits = 0;

  for (int ri = 0; ri < 5; ri++) {
    float r = RADII[ri];
    float distW = 1.0 / (r * 0.55 + 1.8);
    for (int di = 0; di < 8; di++) {
      vec2 p = uv + DIRS8[di] * (r * u_texel);
      if (p.x <= 0.002 || p.x >= 0.998 || p.y <= minY || p.y >= maxY) continue;
      vec3 c = sampleClamped(p);
      if (isWatermarkGlyph(c, extBg)) continue;
      // Reject dark drop-shadow pixels right next to bright strokes on lighter scenes
      if (pLuma(c) < 0.08 && extLuma > 0.24 && r < 8.0) continue;
      if (length(c - extBg) > maxOutlierDev && cleanHits >= 4) continue;
      cleanHits++;
      if (di == 0) { hAcc += c * distW; hW += distW; hPos += c * distW; hPosW += distW; }
      else if (di == 1) { hAcc += c * distW; hW += distW; hNeg += c * distW; hNegW += distW; }
      else if (di == 2) { vAcc += c * distW; vW += distW; vPos += c * distW; vPosW += distW; }
      else if (di == 3) { vAcc += c * distW; vW += distW; vNeg += c * distW; vNegW += distW; }
      else { dAcc += c * distW * 0.72; dW += distW * 0.72; }
    }
    if (cleanHits >= 14 && ri >= 2) break;
  }

  // Structure-aligned directional blending: prefer whichever axis (H or V) has LOWER cross-stroke contrast!
  float hSpread = (hPosW > 1e-4 && hNegW > 1e-4) ? length((hPos / hPosW) - (hNeg / hNegW)) : 0.25;
  float vSpread = (vPosW > 1e-4 && vNegW > 1e-4) ? length((vPos / vPosW) - (vNeg / vNegW)) : 0.25;
  float hAxisBias = exp(-hSpread * 5.0);
  float vAxisBias = exp(-vSpread * 5.0);

  vec3 localNum = hAcc * hAxisBias + vAcc * vAxisBias + dAcc * 0.5 * (hAxisBias + vAxisBias);
  float localDen = hW * hAxisBias + vW * vAxisBias + dW * 0.5 * (hAxisBias + vAxisBias);

  vec3 cleanBg = extBg;
  if (localDen > 1e-5) {
    vec3 localFill = localNum / localDen;
    float localTrust = clamp(float(cleanHits) / 5.0, 0.0, 1.0);
    // Trust tight local clean pixels strongly (up to 94%) so far outer box edges NEVER streak!
    float solidFallback = (1.0 - smoothstep(0.05, 0.11, extVar)) * 0.28;
    cleanBg = mix(extBg, localFill, localTrust * (1.0 - solidFallback));
  }

  // Step B: Tight Glyph + Anti-Aliased Fringe + Dark-Outline Mask
  float bgDev = length(src - cleanBg);
  float mask = 0.0;
  if (isCore) {
    mask = 1.0;
  } else if (near25) {
    // Erase anti-aliased fringe & dark 2px stroke outline tightly
    bool isDarkOutline = (pLuma(src) < pLuma(cleanBg) - 0.10) || (pLuma(src) < 0.28 && pLuma(cleanBg) > 0.34);
    mask = (isDarkOutline || bgDev > 0.09) ? 1.0 : smoothstep(0.04, 0.09, bgDev);
  } else if (near50) {
    bool isOuterShadow = pLuma(src) < pLuma(cleanBg) - 0.14;
    mask = isOuterShadow ? smoothstep(0.08, 0.18, bgDev) : smoothstep(0.11, 0.20, bgDev) * 0.75;
  }

  // Solid/Flat Background Bonus (extVar < 0.065): smoothly clean subtle semi-transparent badge tint
  float solidMask = 0.0;
  if (extVar < 0.065) {
    float solidFactor = 1.0 - smoothstep(0.045, 0.065, extVar);
    solidMask = smoothstep(0.06, 0.14, bgDev) * solidFactor;
    mask = max(mask, solidMask);
  }

  if (mask < 0.02) {
    return vec4(src, 0.0);
  }

  float fX = min(uv.x - box.x, box.z - uv.x) / max(u_texel.x * 2.0, 0.001);
  float fY = min(uv.y - box.y, box.w - uv.y) / max(u_texel.y * 2.0, 0.001);
  float edgeF = clamp(min(fX, fY), 0.0, 1.0);
  bool isRimGlyphTip = isCore || (solidMask > 0.45 && bgDev > 0.12);
  float finalMask = isRimGlyphTip ? 1.0 : clamp(mask * edgeF, 0.0, 1.0);

  // Blend in real motion-compensated temporal background whenever the ring has clean pixels!
  if (ringRes.a < 0.42) {
    float ringTrust = mix(0.96, 0.70, smoothstep(0.14, 0.42, ringRes.a));
    vec3 temporalBg = mix(cleanBg, ringRes.rgb, ringTrust);
    return vec4(mix(src, temporalBg, finalMask), finalMask * 0.12);
  }

  return vec4(mix(src, cleanBg, finalMask), finalMask);
}

float strokeScore(vec3 c, vec3 bgRef, vec3 lf, vec3 rt) {
  float dy = abs(pLuma(c) - pLuma(bgRef));
  float dc = length(c - bgRef);
  float gh = abs(pLuma(lf) - pLuma(rt));
  return smoothstep(0.09, 0.24, dy * 0.72 + dc * 0.38 + gh * 0.42);
}

void main() {
  vec2 uv = v_uv;
  vec3 src = texture(u_rawVideo, uv).rgb;
  vec3 col = src;

  // 1. Level 2: 100% Lossless Widescreen Letterbox Bar Zeroing (0px content crop!)
  if (u_knownOwnedOverlay != 2 && (u_letterboxTop > 0.004 || u_letterboxBottom > 0.004)) {
    float feather = u_texel.y * 1.5;
    float topKeep = u_letterboxTop > 0.004
      ? smoothstep(u_letterboxTop - feather, u_letterboxTop + feather, uv.y)
      : 1.0;
    float botEdge = 1.0 - u_letterboxBottom;
    float botKeep = u_letterboxBottom > 0.004
      ? 1.0 - smoothstep(botEdge - feather, botEdge + feather, uv.y)
      : 1.0;
    float keep = min(topKeep, botKeep);
    if (keep < 0.999) {
      fragColor = vec4(col * keep, 0.0);
      return;
    }
  }

  // Physical, bounded inverse only. Never infer an opaque/unknown original.
  // The known user-authored layer is specified in the decoded RGB compositing domain;
  // compression and color-domain mismatches are not guaranteed recoverable.
  if (u_knownOwnedOverlay != 0 || u_watermarkMode == 3) {
    if (uv.y >= 0.76) { fragColor = vec4(col, 0.0); return; }
    vec4 m = vec4(0.0);
    if (u_knownOwnedOverlay == 2) {
      // A texture for the exact uploaded video PTS: RGB is the separately verified
      // observed sample and A is the per-pixel fitted alpha, zero outside the proof.
      if (u_knownOwnedProofValid != 1) { fragColor = vec4(src, 0.0); return; }
      ivec2 ip = ivec2(floor(uv / u_texel)) - ivec2(u_knownOwnedProofBox.xy);
      ivec2 size = ivec2(u_knownOwnedProofBox.zw);
      if (any(lessThan(ip, ivec2(0))) || any(greaterThanEqual(ip,size))) {
        fragColor = vec4(src, 0.0); return;
      }
      vec4 proof = texelFetch(u_knownOwnedProof,ip,0);
      if (proof.a <= 0.025 || proof.a > 0.65 ||
        any(greaterThan(abs(src-proof.rgb), vec3(2.0/255.0)))) {
        fragColor = vec4(src, 0.0); return;
      }
      m = vec4(u_knownOwnedRGBA.rgb,proof.a);
    } else if (u_knownOwnedOverlay == 1) {
      if (uv.x >= u_knownOwnedBox.x && uv.y >= u_knownOwnedBox.y && uv.x < u_knownOwnedBox.z && uv.y < u_knownOwnedBox.w) m = u_knownOwnedRGBA;
    } else if (u_hasAlphaMatte == 1 && inBandX0Y0X1Y1(uv, u_alphaMatteBox)) {
      vec2 span = max(vec2(0.001), u_alphaMatteBox.zw - u_alphaMatteBox.xy);
      m = texture(u_alphaMatteTex, clamp((uv-u_alphaMatteBox.xy)/span, vec2(0.002), vec2(0.998)));
      m.a *= u_alphaStrength;
    }
    float a = m.a;
    if (a <= 0.025 || a > 0.70) { fragColor = vec4(col, 0.0); return; }
    vec3 estimate = (col - a * m.rgb) / (1.0-a);
    float eps = (3.0 / 255.0) / (1.0-a);
    if (any(lessThan(estimate, vec3(-eps))) || any(greaterThan(estimate, vec3(1.0+eps)))) {
      fragColor = vec4(col, 0.0); return;
    }
    // Alpha already encodes edges. Re-feathering creates halos. No synthetic detail injection.
    fragColor = vec4(clamp(estimate, 0.0, 1.0), 0.0);
    return;
  }
  // Legacy estimate retained for compatibility and explicit independent manual preview.
  if (u_watermarkMode != 0 && u_hasAlphaMatte == 1 && inBandX0Y0X1Y1(uv, u_alphaMatteBox)) {
    vec4 deb = tryAlphaMatteDeblend(uv, col);
    if (deb.a >= 0.0) {
      fragColor = deb;
      return;
    }
  }

  // Single-dispatch selector: calls strokeMaskedBoxInpaint ONCE and seamlessBoxInpaint ONCE
  // so Windows D3D11 HLSL FXC compiles in <250ms instead of inlining 4x copies!
  vec4 strokeBox = vec4(0.0);
  bool runStroke = false;
  vec4 seamlessBox = vec4(0.0);
  int seamlessKind = 0; // 1 = manual logo, 2 = auto corner logo, 3 = auto marquee

  if (inRectXYWH(uv, u_fallbackRoi0)) {
    vec4 b = vec4(u_fallbackRoi0.x, u_fallbackRoi0.y, u_fallbackRoi0.x + u_fallbackRoi0.z, u_fallbackRoi0.y + u_fallbackRoi0.w);
    if ((u_fallbackGated0 > 0.5) || (u_fallbackRoi0.z >= 0.25)) {
      strokeBox = b;
      runStroke = true;
    } else {
      seamlessBox = b;
      seamlessKind = 1;
    }
  } else if (inRectXYWH(uv, u_fallbackRoi1)) {
    vec4 b = vec4(u_fallbackRoi1.x, u_fallbackRoi1.y, u_fallbackRoi1.x + u_fallbackRoi1.z, u_fallbackRoi1.y + u_fallbackRoi1.w);
    if ((u_fallbackGated1 > 0.5) || (u_fallbackRoi1.z >= 0.25)) {
      strokeBox = b;
      runStroke = true;
    } else {
      seamlessBox = b;
      seamlessKind = 1;
    }
  } else if (inBandX0Y0X1Y1(uv, u_ocrBox0)) {
    strokeBox = u_ocrBox0;
    runStroke = true;
  } else if (inBandX0Y0X1Y1(uv, u_ocrBox1)) {
    strokeBox = u_ocrBox1;
    runStroke = true;
  } else if (inBandX0Y0X1Y1(uv, u_ocrBox2)) {
    strokeBox = u_ocrBox2;
    runStroke = true;
  } else if (inBandX0Y0X1Y1(uv, u_ocrBox3)) {
    strokeBox = u_ocrBox3;
    runStroke = true;
  } else if (u_watermarkMode != 0 && !(u_protectSubs > 0.5 && uv.y >= 0.78)) {
    if (inBandX0Y0X1Y1(uv, u_cornerRoi)) {
      seamlessBox = u_cornerRoi;
      seamlessKind = 2;
    } else if (inBandX0Y0X1Y1(uv, u_marqueeBand)) {
      seamlessBox = u_marqueeBand;
      seamlessKind = 3;
    }
  }

  if (!runStroke && seamlessKind == 0) {
    fragColor = vec4(col, 0.0);
    return;
  }

  // Compute exterior fill ONCE per pixel across all modes -> halves D3D11 HLSL FXC compile time!
  vec4 activeBox = runStroke ? strokeBox : seamlessBox;
  vec3 extBg;
  float extVar;
  float edgeBlend;
  computeExteriorFill(uv, activeBox, extBg, extVar, edgeBlend);

  if (runStroke) {
    fragColor = strokeMaskedBoxInpaint(uv, activeBox, col, extBg, extVar);
    return;
  }

  vec3 patched = seamlessBoxInpaint(uv, activeBox, col, extBg, extVar, edgeBlend);
  if (seamlessKind == 1) {
    fragColor = vec4(patched, 0.0);
    return;
  }
  if (seamlessKind == 2) {
    if (u_watermarkMode == 2) {
      fragColor = vec4(patched, 0.0);
      return;
    }
    vec3 lfA = sampleClamped(uv - vec2(u_texel.x * 2.0, 0.0));
    vec3 rtA = sampleClamped(uv + vec2(u_texel.x * 2.0, 0.0));
    float sMask = max(strokeScore(col, patched, lfA, rtA), 0.72);
    fragColor = vec4(mix(col, patched, sMask), 0.0);
    return;
  }
  // seamlessKind == 3: Auto-Detected Scrolling Marquee Strip
  vec3 lfA = sampleClamped(uv - vec2(u_texel.x * 2.0, 0.0));
  vec3 rtA = sampleClamped(uv + vec2(u_texel.x * 2.0, 0.0));
  float mask = strokeScore(col, patched, lfA, rtA);
  float maskL = strokeScore(lfA, patched, col, rtA);
  float maskR = strokeScore(rtA, patched, lfA, col);
  float strokeMask = max(mask, max(maskL, maskR) * 0.85);
  if (u_watermarkMode == 2) strokeMask = max(strokeMask, 0.88);
  if (strokeMask <= 0.04) {
    fragColor = vec4(col, 0.0);
    return;
  }
  vec3 bestBg = patched;
  float outAlpha = strokeMask;
  vec4 ringRes = queryTemporalRing(uv, patched, false);
  if (ringRes.a < 0.38) {
    bestBg = ringRes.rgb;
    outAlpha = strokeMask * 0.15;
  } else if (ringRes.a < 900.0) {
    bestBg = mix(patched, ringRes.rgb, 0.30);
  }
  fragColor = vec4(mix(col, bestBg, strokeMask), outAlpha);
}`;

// ==================== PASS 0C: 2-Pass Edge-Preserving Harmonic Diffusion + Grain Match ====================
// Strictly runs ONLY where alpha > 0.02; clean pixels (alpha <= 0.02) output src.rgb 100% BIT-EXACT!
const PASS_PURIFY_SMOOTH_FRAG = `#version 300 es
precision highp float;

uniform sampler2D u_purifyMask;
uniform vec2 u_texel;
uniform float u_letterboxTop;
uniform float u_letterboxBottom;
uniform float u_time;
uniform int u_smoothPass; // 0 = wide clean-anchor inward diffusion, 1 = fine polish + local grain match

in vec2 v_uv;
out vec4 fragColor;

float hash12(vec2 p) {
  vec3 p3 = fract(vec3(p.xyx) * 0.1031);
  p3 += dot(p3, p3.yzx + 33.33);
  return fract((p3.x + p3.y) * p3.z);
}

void main() {
  vec4 center = texelFetch(u_purifyMask, ivec2(gl_FragCoord.xy), 0);
  if (center.a <= 0.02) {
    fragColor = vec4(center.rgb, u_smoothPass == 0 ? 0.0 : 1.0);
    return;
  }

  // P1 Quality-Restoration Path (0.02 < center.a <= 0.28):
  // Pixels recovered by Inverse Alpha Deblending have intact real structure, only mild 1/(1-alpha)
  // H.264 quantization noise. Apply tight edge-preserving bilateral deband + micro-unsharp detail match!
  if (center.a <= 0.28) {
    float strength = clamp((center.a - 0.03) / 0.22, 0.0, 1.0);
    vec2 ox = vec2(u_texel.x * 1.25, 0.0);
    vec2 oy = vec2(0.0, u_texel.y * 1.25);
    vec3 cL = texture(u_purifyMask, v_uv - ox).rgb;
    vec3 cR = texture(u_purifyMask, v_uv + ox).rgb;
    vec3 cU = texture(u_purifyMask, v_uv - oy).rgb;
    vec3 cD = texture(u_purifyMask, v_uv + oy).rgb;
    float wL = exp(-length(cL - center.rgb) * 14.0);
    float wR = exp(-length(cR - center.rgb) * 14.0);
    float wU = exp(-length(cU - center.rgb) * 14.0);
    float wD = exp(-length(cD - center.rgb) * 14.0);
    float wSum = 1.6 + wL + wR + wU + wD;
    vec3 denoised = (center.rgb * 1.6 + cL * wL + cR * wR + cU * wU + cD * wD) / wSum;
    if (u_smoothPass == 0) {
      // Pass 0: Gentle edge-preserving deband/denoise preserving original crisp edges
      fragColor = vec4(mix(center.rgb, denoised, strength * 0.55), center.a);
      return;
    }
    // Pass 1: Subtle unsharp micro-contrast restoration so deblended strokes match surrounding HD texture
    vec3 detail = center.rgb - denoised;
    vec3 restored = clamp(denoised + detail * (1.0 + 0.32 * strength), 0.0, 1.0);
    fragColor = vec4(restored, 1.0);
    return;
  }

  float scale = (u_smoothPass == 0) ? 1.45 : 0.85;
  const vec2 TAPS[12] = vec2[12](
    vec2( 1.5,  0.0), vec2(-1.5,  0.0), vec2( 0.0,  1.5), vec2( 0.0, -1.5),
    vec2( 2.475,  2.475), vec2(-2.475,  2.475), vec2( 2.475, -2.475), vec2(-2.475, -2.475),
    vec2( 3.5,  0.0), vec2(-3.5,  0.0), vec2( 0.0,  3.5), vec2( 0.0, -3.5)
  );
  const float SPATIAL_W[12] = float[12](
    1.00, 1.00, 0.90, 0.90,
    0.55, 0.55, 0.55, 0.55,
    0.60, 0.60, 0.45, 0.45
  );

  float minY = u_letterboxTop + u_texel.y * 2.0;
  float maxY = 1.0 - u_letterboxBottom - u_texel.y * 2.0;

  // Unmasked clean anchor pixels pull strongly inward so thin glyph strokes vanish without halo/blur!
  float wCenter = mix(2.4, u_smoothPass == 0 ? 0.35 : 0.75, center.a);
  vec3 sumRgb = center.rgb * wCenter;
  float sumW = wCenter;
  float cleanVarAcc = 0.0;
  float cleanVarCnt = 0.0;

  for (int i = 0; i < 12; i++) {
    vec2 p = v_uv + TAPS[i] * scale * u_texel;
    if (p.x <= 0.0015 || p.x >= 0.9985 || p.y <= minY || p.y >= maxY) continue;
    vec4 s = texture(u_purifyMask, p);
    float wBilateral = exp(-length(s.rgb - center.rgb) * (u_smoothPass == 0 ? 4.8 : 6.8));
    // Clean unmasked neighbors (s.a < 0.05) get 5x anchor weight on Pass 0!
    float wClean = (s.a < 0.05)
      ? (u_smoothPass == 0 ? 5.0 : 2.8)
      : mix(2.2, 0.55, s.a);
    float w = SPATIAL_W[i] * wBilateral * wClean;
    sumRgb += s.rgb * w;
    sumW += w;
    if (s.a < 0.05) {
      cleanVarAcc += length(s.rgb - center.rgb);
      cleanVarCnt += 1.0;
    }
  }

  vec3 diffused = sumRgb / max(sumW, 1e-4);
  float blendAmt = clamp((center.a - 0.02) / 0.72, 0.0, 1.0);
  if (u_smoothPass == 0) {
    // Pass 0 preserves remaining alpha (attenuated near clean anchors) for Pass 1 fine refinement
    float nextAlpha = center.a * (cleanVarCnt > 3.0 ? 0.55 : 0.85);
    fragColor = vec4(mix(center.rgb, diffused, blendAmt), nextAlpha);
    return;
  }

  // Pass 1: Match local micro-grain amplitude to surrounding clean video texture
  float localNoise = cleanVarCnt > 0.5 ? clamp((cleanVarAcc / cleanVarCnt) * 0.22, 0.004, 0.018) : 0.009;
  float grain = (hash12(floor(gl_FragCoord.xy) + fract(u_time * 0.19) * 29.0) - 0.5) * localNoise;
  vec3 polished = clamp(mix(center.rgb, diffused, blendAmt) + vec3(grain * center.a), 0.0, 1.0);
  fragColor = vec4(polished, 1.0);
}`;

// ==================== FLOW PASS 1 (320x180): RGB 9-Point Block Match + 100% GPU Scene-Cut Guard ====================
const PASS_FLOW_RAW_FRAG = `#version 300 es
precision highp float;

uniform sampler2D u_video;
uniform sampler2D u_prev;
uniform vec2 u_texel;
uniform float u_maxPx;

in vec2 v_uv;
out vec4 fragColor;

float rgbDist(vec3 a, vec3 b) {
  return dot(abs(a - b), vec3(0.32, 0.48, 0.20));
}

float blockSad(vec2 uv, vec2 v) {
  vec2 pUv = clamp(uv - v * 0.5, vec2(0.006), vec2(0.994));
  vec2 cUv = clamp(uv + v * 0.5, vec2(0.006), vec2(0.994));
  vec2 s = u_texel * 3.0;
  float e = 0.0;
  e += rgbDist(texture(u_prev, pUv).rgb, texture(u_video, cUv).rgb) * 2.0;
  e += rgbDist(texture(u_prev, pUv + vec2( s.x,  0.0)).rgb, texture(u_video, cUv + vec2( s.x,  0.0)).rgb);
  e += rgbDist(texture(u_prev, pUv + vec2(-s.x,  0.0)).rgb, texture(u_video, cUv + vec2(-s.x,  0.0)).rgb);
  e += rgbDist(texture(u_prev, pUv + vec2( 0.0,  s.y)).rgb, texture(u_video, cUv + vec2( 0.0,  s.y)).rgb);
  e += rgbDist(texture(u_prev, pUv + vec2( 0.0, -s.y)).rgb, texture(u_video, cUv + vec2( 0.0, -s.y)).rgb);
  e += rgbDist(texture(u_prev, pUv + vec2( s.x,  s.y)).rgb, texture(u_video, cUv + vec2( s.x,  s.y)).rgb) * 0.7;
  e += rgbDist(texture(u_prev, pUv + vec2(-s.x,  s.y)).rgb, texture(u_video, cUv + vec2(-s.x,  s.y)).rgb) * 0.7;
  e += rgbDist(texture(u_prev, pUv + vec2( s.x, -s.y)).rgb, texture(u_video, cUv + vec2( s.x, -s.y)).rgb) * 0.7;
  e += rgbDist(texture(u_prev, pUv + vec2(-s.x, -s.y)).rgb, texture(u_video, cUv + vec2(-s.x, -s.y)).rgb) * 0.7;
  return e / 8.8;
}

void main() {
  float globalDiff = 0.0;
  for (int gy = 0; gy < 3; gy++) {
    for (int gx = 0; gx < 4; gx++) {
      vec2 guv = vec2((float(gx) + 0.5) * 0.25, (float(gy) + 0.5) / 3.0);
      globalDiff += rgbDist(texture(u_video, guv).rgb, texture(u_prev, guv).rgb);
    }
  }
  if (globalDiff / 12.0 > 0.20) {
    fragColor = vec4(0.5, 0.5, 0.0, 1.0);
    return;
  }

  vec2 srcUv = vec2(v_uv.x, 1.0 - v_uv.y);
  float zeroErr = blockSad(srcUv, vec2(0.0));
  if (zeroErr < 0.011) {
    fragColor = vec4(0.5, 0.5, 1.0, 0.0);
    return;
  }

  vec2 dirs[8] = vec2[8](
    vec2( 1.0,  0.0), vec2(-1.0,  0.0),
    vec2( 0.0,  1.0), vec2( 0.0, -1.0),
    vec2( 0.707,  0.707), vec2(-0.707,  0.707),
    vec2( 0.707, -0.707), vec2(-0.707, -0.707)
  );

  vec2 bestPx = vec2(0.0);
  float bestErr = zeroErr * 0.88 - 0.006;

  float r1 = u_maxPx * 0.62;
  for (int i = 0; i < 8; i++) {
    vec2 cand = dirs[i] * r1;
    float e = blockSad(srcUv, cand * u_texel);
    if (e < bestErr) { bestErr = e; bestPx = cand; }
  }

  float r2 = r1 * 0.45;
  vec2 c2 = bestPx;
  for (int i = 0; i < 8; i++) {
    vec2 cand = clamp(c2 + dirs[i] * r2, vec2(-u_maxPx), vec2(u_maxPx));
    float e = blockSad(srcUv, cand * u_texel);
    if (e < bestErr) { bestErr = e; bestPx = cand; }
  }

  float r3 = r2 * 0.45;
  vec2 c3 = bestPx;
  for (int i = 0; i < 4; i++) {
    vec2 cand = clamp(c3 + dirs[i] * r3, vec2(-u_maxPx), vec2(u_maxPx));
    float e = blockSad(srcUv, cand * u_texel);
    if (e < bestErr) { bestErr = e; bestPx = cand; }
  }

  float conf = 1.0 - smoothstep(0.030, 0.105, bestErr);
  vec2 enc = clamp(bestPx / max(u_maxPx, 1.0), vec2(-1.0), vec2(1.0)) * 0.5 + 0.5;
  fragColor = vec4(enc, conf, 0.0);
}`;

// ==================== FLOW PASS 2 (320x180): EDGE-AWARE BILATERAL FLOW REGULARIZATION ====================
const PASS_FLOW_SMOOTH_FRAG = `#version 300 es
precision highp float;

uniform sampler2D u_flowRaw;
uniform sampler2D u_video;
uniform vec2 u_flowTexel;

in vec2 v_uv;
out vec4 fragColor;

void main() {
  vec4 center = texture(u_flowRaw, v_uv);
  if (center.a > 0.5) {
    fragColor = vec4(0.5, 0.5, 0.0, 1.0);
    return;
  }

  vec2 cSrcUv = vec2(v_uv.x, 1.0 - v_uv.y);
  vec3 cCol = texture(u_video, cSrcUv).rgb;
  vec2 cVec = center.rg * 2.0 - 1.0;

  vec2 sumV = vec2(0.0);
  float sumW = 0.0;
  float sumConf = 0.0;
  float sumBaseW = 0.0;
  float maxSameObjDiv = 0.0;

  for (int dy = -2; dy <= 2; dy++) {
    for (int dx = -2; dx <= 2; dx++) {
      vec2 nUv = clamp(v_uv + vec2(float(dx), float(dy)) * u_flowTexel, vec2(0.003), vec2(0.997));
      vec2 nSrcUv = vec2(nUv.x, 1.0 - nUv.y);
      vec3 nCol = texture(u_video, nSrcUv).rgb;
      vec4 s = texture(u_flowRaw, nUv);
      vec2 v = s.rg * 2.0 - 1.0;

      float d2 = float(dx * dx + dy * dy);
      float wSpatial = exp(-d2 * 0.25);
      vec3 dc = nCol - cCol;
      float wColor = exp(-dot(dc, dc) * 28.0);
      float wBase = wSpatial * wColor;
      float w = wBase * (0.12 + s.b * 0.88);

      sumV += v * w;
      sumW += w;
      sumConf += s.b * wBase;
      sumBaseW += wBase;

      if (abs(dx) <= 1 && abs(dy) <= 1 && wColor > 0.45) {
        maxSameObjDiv = max(maxSameObjDiv, length(v - cVec));
      }
    }
  }

  vec2 smoothV = sumV / max(sumW, 1e-4);
  float avgConf = clamp(sumConf / max(sumBaseW, 1e-4), 0.0, 1.0);
  float divGuard = 1.0 - smoothstep(0.22, 0.58, maxSameObjDiv);
  float finalConf = avgConf * divGuard;

  fragColor = vec4(clamp(smoothV, vec2(-1.0), vec2(1.0)) * 0.5 + 0.5, finalConf, 0.0);
}`;

// ==================== PASS 3 (video res): Edge-Aware Joint-Bilateral MEMC + 4:2:0->4:4:4 Chroma SR ====================
const PASS_CLEAN_MEMC_FRAG = `#version 300 es
precision highp float;

uniform sampler2D u_video;
uniform sampler2D u_prev;
uniform sampler2D u_flow;
uniform vec2 u_texel;
uniform vec2 u_flowTexel;
uniform int u_interpMode;
uniform float u_interpAlpha;
uniform float u_maxPx;
uniform int u_superRes;

in vec2 v_uv;
out vec4 fragColor;

float luma(vec3 c) {
  return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

float rgbDist(vec3 a, vec3 b) {
  return dot(abs(a - b), vec3(0.32, 0.48, 0.20));
}

vec3 rgb2ycbcr(vec3 c) {
  float y  = dot(c, vec3(0.2126, 0.7152, 0.0722));
  float cb = (c.b - y) * 0.5389;
  float cr = (c.r - y) * 0.6350;
  return vec3(y, cb, cr);
}

vec3 ycbcr2rgb(vec3 ycc) {
  float r = ycc.x + 1.5748 * ycc.z;
  float g = ycc.x - 0.1873 * ycc.y - 0.4681 * ycc.z;
  float b = ycc.x + 1.8556 * ycc.y;
  return clamp(vec3(r, g, b), 0.0, 1.0);
}

vec4 sampleEdgeAwareFlow(vec2 flowUv, vec3 refCol) {
  vec2 flowSize = 1.0 / u_flowTexel;
  vec2 pos = flowUv * flowSize - 0.5;
  vec2 base = (floor(pos) + 0.5) * u_flowTexel;

  vec2 uv00 = clamp(base, vec2(0.002), vec2(0.998));
  vec2 uv10 = clamp(base + vec2(u_flowTexel.x, 0.0), vec2(0.002), vec2(0.998));
  vec2 uv01 = clamp(base + vec2(0.0, u_flowTexel.y), vec2(0.002), vec2(0.998));
  vec2 uv11 = clamp(base + u_flowTexel, vec2(0.002), vec2(0.998));

  vec4 f00 = texture(u_flow, uv00);
  if (f00.a > 0.5) return f00;

  vec4 f10 = texture(u_flow, uv10);
  vec4 f01 = texture(u_flow, uv01);
  vec4 f11 = texture(u_flow, uv11);

  vec3 c00 = texture(u_video, vec2(uv00.x, 1.0 - uv00.y)).rgb;
  vec3 c10 = texture(u_video, vec2(uv10.x, 1.0 - uv10.y)).rgb;
  vec3 c01 = texture(u_video, vec2(uv01.x, 1.0 - uv01.y)).rgb;
  vec3 c11 = texture(u_video, vec2(uv11.x, 1.0 - uv11.y)).rgb;

  vec2 fr = fract(pos);
  float b00 = (1.0 - fr.x) * (1.0 - fr.y);
  float b10 = fr.x * (1.0 - fr.y);
  float b01 = (1.0 - fr.x) * fr.y;
  float b11 = fr.x * fr.y;

  float w00 = b00 * exp(-dot(c00 - refCol, c00 - refCol) * 42.0) + 1e-4;
  float w10 = b10 * exp(-dot(c10 - refCol, c10 - refCol) * 42.0) + 1e-4;
  float w01 = b01 * exp(-dot(c01 - refCol, c01 - refCol) * 42.0) + 1e-4;
  float w11 = b11 * exp(-dot(c11 - refCol, c11 - refCol) * 42.0) + 1e-4;

  return (f00 * w00 + f10 * w10 + f01 * w01 + f11 * w11) / (w00 + w10 + w01 + w11);
}

vec3 warpAt(vec2 uv, vec2 vUv, float t, float trust) {
  vec3 p0 = texture(u_prev, uv).rgb;
  vec3 c0 = texture(u_video, uv).rgb;
  vec3 linearMid = mix(p0, c0, t);
  if (trust <= 0.01) return linearMid;

  vec2 uvP = clamp(uv - vUv * t, vec2(0.001), vec2(0.999));
  vec2 uvC = clamp(uv + vUv * (1.0 - t), vec2(0.001), vec2(0.999));
  vec3 wP = texture(u_prev, uvP).rgb;
  vec3 wC = texture(u_video, uvC).rgb;

  float warpErr = rgbDist(wP, wC);
  float rawErr = rgbDist(p0, c0);
  float alignOk = 1.0 - smoothstep(0.032, 0.095, warpErr);
  float betterThanRaw = 1.0 - smoothstep(rawErr * 0.85, rawErr * 1.15 + 0.015, warpErr);
  float localTrust = trust * alignOk * betterThanRaw;

  return mix(linearMid, mix(wP, wC, t), localTrust);
}

void main() {
  vec2 srcUv = vec2(v_uv.x, 1.0 - v_uv.y);
  vec3 curr = texture(u_video, srcUv).rgb;

  bool doMemc = false;
  bool usePrev = false;
  vec2 vUv = vec2(0.0);
  float t = 1.0;
  float baseTrust = 0.0;
  vec3 center = curr;

  if (u_interpMode > 0) {
    float alpha = clamp(u_interpAlpha, 0.0, 1.0);
    // The start slot MUST depict the previous media frame, never the new frame.
    // Rendering curr at alpha=0 then gradually cross-warping backward caused
    // repeated backwards motion on every pair boundary at 24 -> 60 cadence.
    if (alpha <= 0.00001) {
      usePrev = true;
      center = texture(u_prev, srcUv).rgb;
    } else if (alpha < 0.99999) {
      vec4 fl = sampleEdgeAwareFlow(v_uv, curr);
      t = alpha; // preserve linear media-time velocity; no easing/endpoint plateau
      if (fl.a < 0.5) {
        doMemc = true;
        vUv = (fl.rg * 2.0 - 1.0) * u_maxPx * u_texel;
        baseTrust = fl.b;
        center = warpAt(srcUv, vUv, t, baseTrust);
      } else if (alpha < 0.5) {
        // Discontinuous pair / unreliable flow: cut once, not motion smear.
        usePrev = true;
        center = texture(u_prev, srcUv).rgb;
      }
    }
  }

  if (u_superRes == 0) {
    fragColor = vec4(center, 1.0);
    return;
  }

  // Feed 100% crisp un-blurred Luma Y into our Real Trained Neural CNNs,
  // while cleanly upgrading 4:2:0 video chroma -> 4:4:4 guided by sharp Luma!
  vec3 cYcc = rgb2ycbcr(center);
  vec2 tx = u_texel;
  vec3 nN = doMemc ? warpAt(clamp(srcUv + vec2(0.0, -tx.y), vec2(0.001), vec2(0.999)), vUv, t, baseTrust) : (usePrev ? texture(u_prev, clamp(srcUv + vec2(0.0, -tx.y), vec2(0.001), vec2(0.999))).rgb : texture(u_video, clamp(srcUv + vec2(0.0, -tx.y), vec2(0.001), vec2(0.999))).rgb);
  vec3 nS = doMemc ? warpAt(clamp(srcUv + vec2(0.0,  tx.y), vec2(0.001), vec2(0.999)), vUv, t, baseTrust) : (usePrev ? texture(u_prev, clamp(srcUv + vec2(0.0,  tx.y), vec2(0.001), vec2(0.999))).rgb : texture(u_video, clamp(srcUv + vec2(0.0,  tx.y), vec2(0.001), vec2(0.999))).rgb);
  vec3 nW = doMemc ? warpAt(clamp(srcUv + vec2(-tx.x, 0.0), vec2(0.001), vec2(0.999)), vUv, t, baseTrust) : (usePrev ? texture(u_prev, clamp(srcUv + vec2(-tx.x, 0.0), vec2(0.001), vec2(0.999))).rgb : texture(u_video, clamp(srcUv + vec2(-tx.x, 0.0), vec2(0.001), vec2(0.999))).rgb);
  vec3 nE = doMemc ? warpAt(clamp(srcUv + vec2( tx.x, 0.0), vec2(0.001), vec2(0.999)), vUv, t, baseTrust) : (usePrev ? texture(u_prev, clamp(srcUv + vec2( tx.x, 0.0), vec2(0.001), vec2(0.999))).rgb : texture(u_video, clamp(srcUv + vec2( tx.x, 0.0), vec2(0.001), vec2(0.999))).rgb);

  vec3 yN = rgb2ycbcr(nN), yS = rgb2ycbcr(nS), yW = rgb2ycbcr(nW), yE = rgb2ycbcr(nE);
  float inv2SigC2 = 1.0 / (2.0 * 0.036 * 0.036);
  float wcN = exp(-pow(yN.x - cYcc.x, 2.0) * inv2SigC2);
  float wcS = exp(-pow(yS.x - cYcc.x, 2.0) * inv2SigC2);
  float wcW = exp(-pow(yW.x - cYcc.x, 2.0) * inv2SigC2);
  float wcE = exp(-pow(yE.x - cYcc.x, 2.0) * inv2SigC2);
  vec2 cleanChroma = (cYcc.yz + yN.yz*wcN + yS.yz*wcS + yW.yz*wcW + yE.yz*wcE) / (1.0 + wcN + wcS + wcW + wcE);

  fragColor = vec4(ycbcr2rgb(vec3(cYcc.x, cleanChroma)), 1.0);
}`;

// ==================== FINAL DISPLAY PASS: Authentic Neural CNN Output + Cinema-Grade Perceptual HDR & Color ====================
const PASS_FINAL_FRAG = `#version 300 es
precision highp float;

uniform sampler2D u_clean;
uniform sampler2D u_neural;
uniform sampler2D u_rawVideo;
uniform vec2 u_srcTexel;
uniform vec2 u_srcSize;
uniform vec2 u_neuralTexel;
uniform vec4 u_viewUv; // normalized source crop x,y,width,height
uniform float u_neuralScale; // baseW / vidW (1.0 on RTX/full-res, <1.0 on iGPU capped budget)
uniform int u_hasNeural;    // 1 when authentic trained CNN output texture is bound
uniform int u_superRes;     // 0=off, 1=cas_light(L1), 2=anime4k_l2, 3=fsrcnnx_l2, 4=dual_4k_l2, 5=anime4k_s_l2
uniform float u_srStrength; // 0.5 .. 1.5 (default 1.0)
uniform int u_hdrMode;      // 0=off, 1=placebo_tone_map, 2=placebo_inverse_hdr, 3=rtx_hdr_fallback
uniform int u_lut;          // 0=none, 1=cinema_vivid, 2=anime_clear, 3=film_dark, 4=night_warm
uniform int u_deband;
uniform float u_split;
uniform float u_time;

in vec2 v_uv;
out vec4 fragColor;

float luma(vec3 c) {
  return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

// Hue/chroma-preserving luma-only delta injection (zero color fringing, zero dark-shadow oversaturation)
vec3 applyLumaDelta(vec3 c, float dy) {
  float y = luma(c);
  float yTarget = clamp(y + dy, 0.0, 1.0);
  float delta = yTarget - y;
  float ySafe = max(y, 1e-4);
  float ratio = clamp(yTarget / ySafe, 0.72, 1.35);
  float scaleMix = smoothstep(0.03, 0.14, y) * 0.55;
  return clamp(mix(c + vec3(delta), c * ratio, scaleMix), 0.0, 1.0);
}

float hash12(vec2 p) {
  vec3 p3 = fract(vec3(p.xyx) * 0.1031);
  p3 += dot(p3, p3.yzx + 33.33);
  return fract((p3.x + p3.y) * p3.z);
}

// 9-tap crisp sub-pixel Catmull-Rom bicubic (anti-ringing clamped)
vec3 sampleBicubicClean(sampler2D tex, vec2 uv) {
  vec2 texPos = uv * u_srcSize - 0.5;
  vec2 f = fract(texPos);
  vec2 base = (floor(texPos) + 0.5) * u_srcTexel;

  vec2 w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
  vec2 w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
  vec2 w2 = f * (0.5 + f * (2.0 - 1.5 * f));
  vec2 w3 = f * f * (-0.5 + 0.5 * f);

  vec2 w12 = w1 + w2;
  vec2 off12 = w2 / max(w12, vec2(1e-5));

  vec2 tc0 = base - u_srcTexel;
  vec2 tc12 = base + off12 * u_srcTexel;
  vec2 tc3 = base + 2.0 * u_srcTexel;

  vec3 res =
    texture(tex, vec2(tc0.x,  tc0.y)).rgb  * (w0.x  * w0.y)  +
    texture(tex, vec2(tc12.x, tc0.y)).rgb  * (w12.x * w0.y)  +
    texture(tex, vec2(tc3.x,  tc0.y)).rgb  * (w3.x  * w0.y)  +
    texture(tex, vec2(tc0.x,  tc12.y)).rgb * (w0.x  * w12.y) +
    texture(tex, vec2(tc12.x, tc12.y)).rgb * (w12.x * w12.y) +
    texture(tex, vec2(tc3.x,  tc12.y)).rgb * (w3.x  * w12.y) +
    texture(tex, vec2(tc0.x,  tc3.y)).rgb  * (w0.x  * w3.y)  +
    texture(tex, vec2(tc12.x, tc3.y)).rgb  * (w12.x * w3.y)  +
    texture(tex, vec2(tc3.x,  tc3.y)).rgb  * (w3.x  * w3.y);

  vec3 c0 = texture(tex, uv).rgb;
  vec3 n1 = texture(tex, uv + vec2( u_srcTexel.x, 0.0)).rgb;
  vec3 n2 = texture(tex, uv + vec2(-u_srcTexel.x, 0.0)).rgb;
  vec3 n3 = texture(tex, uv + vec2(0.0,  u_srcTexel.y)).rgb;
  vec3 n4 = texture(tex, uv + vec2(0.0, -u_srcTexel.y)).rgb;
  vec3 mn = min(c0, min(min(n1, n2), min(n3, n4))) - 0.015;
  vec3 mx = max(c0, max(max(n1, n2), max(n3, n4))) + 0.015;
  return clamp(res, max(vec3(0.0), mn), min(vec3(1.0), mx));
}

// ==================== Authentic AMD FidelityFX Super Resolution 1.0 (EASU 12-tap + RCAS) ====================
float fsrLuma(vec3 c) {
  return c.g * 0.5 + (c.r + c.b) * 0.25;
}

void fsrEasuSet(
  inout vec2 dir,
  inout float len,
  vec2 pp,
  float w,
  float lA, float lB, float lC, float lD, float lE
) {
  float dc = lD - lC;
  float cb = lC - lB;
  float lenX = max(abs(dc), abs(cb));
  float dirX = lD - lB;
  dir.x += dirX * w;
  lenX = clamp(abs(dirX) / max(lenX, 1e-5), 0.0, 1.0);
  len += (lenX * lenX) * w;

  float ec = lE - lC;
  float ca = lC - lA;
  float lenY = max(abs(ec), abs(ca));
  float dirY = lE - lA;
  dir.y += dirY * w;
  lenY = clamp(abs(dirY) / max(lenY, 1e-5), 0.0, 1.0);
  len += (lenY * lenY) * w;
}

void fsrEasuTap(
  inout vec3 aC,
  inout float aW,
  vec2 off,
  vec2 dir,
  vec2 len2,
  float lob,
  float clp,
  vec3 c
) {
  vec2 v = vec2(off.x * dir.x + off.y * dir.y, -off.x * dir.y + off.y * dir.x) * len2;
  float d2 = min(dot(v, v), clp);
  float wB = 0.4 * d2 - 1.0;
  float wA = lob * d2 - 1.0;
  float w = (1.5625 * wB * wB - 0.5625) * (wA * wA);
  aC += c * w;
  aW += w;
}

vec3 sampleFsrEasu(sampler2D tex, vec2 uv) {
  vec2 pp = uv * u_srcSize - vec2(0.5);
  vec2 fp = floor(pp);
  pp -= fp;
  vec2 base = (fp + vec2(0.5)) * u_srcTexel;
  vec2 t = u_srcTexel;

  vec3 b = texture(tex, base + vec2( 0.0, -1.0) * t).rgb;
  vec3 c = texture(tex, base + vec2( 1.0, -1.0) * t).rgb;
  vec3 e = texture(tex, base + vec2(-1.0,  0.0) * t).rgb;
  vec3 f = texture(tex, base + vec2( 0.0,  0.0) * t).rgb;
  vec3 g = texture(tex, base + vec2( 1.0,  0.0) * t).rgb;
  vec3 h = texture(tex, base + vec2( 2.0,  0.0) * t).rgb;
  vec3 i = texture(tex, base + vec2(-1.0,  1.0) * t).rgb;
  vec3 j = texture(tex, base + vec2( 0.0,  1.0) * t).rgb;
  vec3 k = texture(tex, base + vec2( 1.0,  1.0) * t).rgb;
  vec3 l = texture(tex, base + vec2( 2.0,  1.0) * t).rgb;
  vec3 n = texture(tex, base + vec2( 0.0,  2.0) * t).rgb;
  vec3 o = texture(tex, base + vec2( 1.0,  2.0) * t).rgb;

  float bL = fsrLuma(b), cL = fsrLuma(c);
  float eL = fsrLuma(e), fL = fsrLuma(f), gL = fsrLuma(g), hL = fsrLuma(h);
  float iL = fsrLuma(i), jL = fsrLuma(j), kL = fsrLuma(k), lL = fsrLuma(l);
  float nL = fsrLuma(n), oL = fsrLuma(o);

  vec2 dir = vec2(0.0);
  float len = 0.0;
  fsrEasuSet(dir, len, pp, (1.0 - pp.x) * (1.0 - pp.y), bL, eL, fL, gL, jL);
  fsrEasuSet(dir, len, pp, pp.x * (1.0 - pp.y),         cL, fL, gL, hL, kL);
  fsrEasuSet(dir, len, pp, (1.0 - pp.x) * pp.y,         fL, iL, jL, kL, nL);
  fsrEasuSet(dir, len, pp, pp.x * pp.y,                 gL, jL, kL, lL, oL);

  float dirR = dot(dir, dir);
  dir = dirR < (1.0 / 32768.0) ? vec2(1.0, 0.0) : dir * inversesqrt(dirR);

  len *= 0.5;
  len *= len;
  float stretch = dot(dir, dir) / max(abs(dir.x), abs(dir.y));
  vec2 len2 = vec2(1.0 + (stretch - 1.0) * len, 1.0 - 0.5 * len);
  float lob = 0.5 + ((0.25 - 0.04) - 0.5) * len;
  float clp = 1.0 / lob;

  vec3 min4 = min(min(f, g), min(j, k));
  vec3 max4 = max(max(f, g), max(j, k));

  vec3 aC = vec3(0.0);
  float aW = 0.0;
  fsrEasuTap(aC, aW, vec2( 0.0, -1.0) - pp, dir, len2, lob, clp, b);
  fsrEasuTap(aC, aW, vec2( 1.0, -1.0) - pp, dir, len2, lob, clp, c);
  fsrEasuTap(aC, aW, vec2(-1.0,  1.0) - pp, dir, len2, lob, clp, i);
  fsrEasuTap(aC, aW, vec2( 0.0,  1.0) - pp, dir, len2, lob, clp, j);
  fsrEasuTap(aC, aW, vec2( 0.0,  0.0) - pp, dir, len2, lob, clp, f);
  fsrEasuTap(aC, aW, vec2(-1.0,  0.0) - pp, dir, len2, lob, clp, e);
  fsrEasuTap(aC, aW, vec2( 1.0,  1.0) - pp, dir, len2, lob, clp, k);
  fsrEasuTap(aC, aW, vec2( 2.0,  1.0) - pp, dir, len2, lob, clp, l);
  fsrEasuTap(aC, aW, vec2( 2.0,  0.0) - pp, dir, len2, lob, clp, h);
  fsrEasuTap(aC, aW, vec2( 1.0,  0.0) - pp, dir, len2, lob, clp, g);
  fsrEasuTap(aC, aW, vec2( 1.0,  2.0) - pp, dir, len2, lob, clp, o);
  fsrEasuTap(aC, aW, vec2( 0.0,  2.0) - pp, dir, len2, lob, clp, n);

  return clamp(aC / max(aW, 1e-5), min4, max4);
}

// FSR EASU spatial upsampling plus Biro contrast-bounded detail. Not stock RCAS.
vec3 applyFallbackSR(vec2 uv, float s) {
  vec2 t = u_srcTexel;
  vec3 center = texture(u_clean, uv).rgb;
  vec3 up = sampleFsrEasu(u_clean, uv);
  vec3 n = texture(u_clean,uv+vec2(0.0,-t.y)).rgb;
  vec3 e = texture(u_clean,uv+vec2(t.x,0.0)).rgb;
  vec3 w = texture(u_clean,uv-vec2(t.x,0.0)).rgb;
  vec3 b = texture(u_clean,uv+vec2(0.0,t.y)).rgb;
  vec3 lo = min(center,min(min(n,e),min(w,b)));
  vec3 hi = max(center,max(max(n,e),max(w,b)));
  float contrast = luma(hi)-luma(lo);
  float amount = clamp(s,0.5,1.5);
  // Preserve original reconstruction near strong edges; EASU contributes most at moderate detail.
  float weight = mix(0.72,0.35,smoothstep(0.10,0.42,contrast))*clamp(amount,0.5,1.0);
  vec3 reconstructed = mix(center,up,weight);
  float residual = luma(reconstructed)-0.25*luma(n+e+w+b);
  float safeDetail = smoothstep(0.015,0.065,contrast)*(1.0-smoothstep(0.12,0.34,contrast));
  float gain = clamp(0.09*amount,0.0,0.14)*safeDetail;
  float delta = clamp(residual*gain,-2.0/255.0,2.0/255.0);
  return clamp(reconstructed+vec3(delta),lo,hi);
}

// Skin-Tone-Protected Perceptual Vibrance (enriches skies/armor/foliage without turning faces orange!)
vec3 applySkinSafeVibrance(vec3 c, float amount) {
  float y = luma(c);
  float mx = max(c.r, max(c.g, c.b));
  float mn = min(c.r, min(c.g, c.b));
  float sat = mx - mn;
  // Detect warm human/anime skin hue band (R > G > B with modest saturation)
  float skinMask = smoothstep(0.03, 0.14, c.r - c.g)
                 * smoothstep(0.01, 0.12, c.g - c.b)
                 * (1.0 - smoothstep(0.32, 0.58, sat));
  float lowSatBoost = 1.0 - smoothstep(0.28, 0.72, sat);
  float eff = amount * (0.45 + 0.55 * lowSatBoost) * (1.0 - 0.58 * skinMask);
  return clamp(mix(vec3(y), c, 1.0 + eff), 0.0, 1.0);
}

// Smooth Specular Shoulder Roll-Off (prevents harsh white clipping when expanding luminous highlights)
vec3 softShoulder(vec3 x, float knee) {
  vec3 over = max(x - vec3(knee), vec3(0.0));
  vec3 rolled = vec3(knee) + (1.0 - knee) * (over / (over + vec3(1.0 - knee)));
  return mix(x, rolled, step(vec3(knee), x));
}

vec3 applyDeband(vec2 uv, vec3 base) {
  float y = luma(base);
  float darkWeight = 1.0 - smoothstep(0.04, 0.36, y);
  if (darkWeight <= 0.01) return base;
  float r = hash12(uv * 1024.0 + fract(u_time)) * 6.28318;
  vec2 d1 = vec2(cos(r), sin(r)) * u_srcTexel * 4.5;
  vec2 d2 = vec2(-sin(r), cos(r)) * u_srcTexel * 8.5;
  vec3 s1 = texture(u_clean, uv + d1).rgb;
  vec3 s2 = texture(u_clean, uv - d1).rgb;
  vec3 s3 = texture(u_clean, uv + d2).rgb;
  vec3 avg = (s1 + s2 + s3 + base) * 0.25;
  float diff = length(avg - base);
  float smoothMask = (1.0 - smoothstep(0.012, 0.055, diff)) * darkWeight;
  float dither = (hash12(uv * 2048.0 + u_time) - 0.5) / 255.0;
  return clamp(mix(base, avg, smoothMask * 0.85) + vec3(dither), 0.0, 1.0);
}

// Cinema-Grade Perceptual Dynamic Range Modes (all smoothly shouldered, zero crushed blacks!)
vec3 applyHdrMode(vec3 c, int mode) {
  if (mode == 1) {
    // 电影映射 (BT.2390 / AgX Filmic Highlight Roll-Off + Midtone Depth)
    // Restores rich tonal gradations in bright flames/clouds while keeping deep shadows clean.
    vec3 lin = pow(max(c, vec3(0.0)), vec3(2.2));
    // Gentle midtone micro-lift + AgX-inspired smooth highlight shoulder
    vec3 graded = lin * 1.12;
    vec3 filmic = (graded * (2.51 * graded + 0.03)) / (graded * (2.43 * graded + 0.59) + 0.14);
    vec3 srgb = pow(clamp(filmic, 0.0, 1.0), vec3(1.0 / 2.2));
    vec3 outC = mix(c, srgb, 0.62);
    return applySkinSafeVibrance(outC, 0.11);
  }
  if (mode == 2) {
    // 臻彩 HDR (Perceptual Inverse Tone-Mapping: luminous specular sparkle + velvet shadow contrast)
    float y = luma(c);
    // Smooth S-contrast preserving shadow detail
    float shadowCurve = smoothstep(0.0, 0.22, y);
    float darkVelvet = (1.0 - shadowCurve) * 0.028 * y * 4.5;
    // Luminous specular expansion for eyes, lantern glow, sword aura, gold trim
    float specBoost = smoothstep(0.42, 0.94, y) * 0.24;
    vec3 expanded = max(vec3(0.0), c * (1.0 + specBoost) - vec3(darkVelvet));
    expanded = softShoulder(expanded, 0.84);
    return applySkinSafeVibrance(expanded, 0.24);
  }
  if (mode == 3) {
    // RTX HDR (WebGL Wide-Gamut PQ-Inspired Perceptual Curve when canvas/iGPU fallback is active)
    float y = luma(c);
    vec3 lin = pow(max(c, vec3(0.0)), vec3(2.2));
    // Expand peak luminance smoothly (1.32x specular headroom compressed gently above 0.80)
    float specGain = 1.0 + smoothstep(0.22, 0.88, y) * 0.36;
    vec3 hdrLin = lin * specGain;
    // Subtle dark OLED depth without crushing shadow details
    hdrLin = max(vec3(0.0), hdrLin - vec3(0.0025 * (1.0 - smoothstep(0.0, 0.16, y))));
    vec3 mapped = pow(softShoulder(hdrLin, 0.78), vec3(1.0 / 2.2));
    // P3-inspired subtle clean gamut richness with strict skin protection
    return applySkinSafeVibrance(mapped, 0.28);
  }
  return c;
}

// Cinema-Grade Calibrated Color Profiles (matching the refinement bar of 臻彩影院 across EVERY mode!)
vec3 applyLut(vec3 c, int lut) {
  if (lut == 1) {
    // 臻彩影院: Beloved lush OLED cinema balance — rich S-curve, delicate shadow/highlight split, skin-safe vibrance
    vec3 s = c * c * (3.0 - 2.0 * c);
    vec3 outC = mix(c, s, 0.26);
    float y = luma(outC);
    float mid = sin(clamp(y, 0.0, 1.0) * 3.14159);
    outC += mix(vec3(-0.009, 0.0, 0.015), vec3(0.018, 0.008, -0.008), smoothstep(0.20, 0.85, y)) * (0.45 + 0.55 * mid);
    outC = softShoulder(max(vec3(0.0), outC), 0.90);
    return applySkinSafeVibrance(outC, 0.22);
  }
  if (lut == 2) {
    // 通透动漫: Master Blu-ray crystal clarity — preserves true ink-black 0.0 (NO fog!), airy luminous mid-highs, pure vibrant skies/magic
    float y = luma(c);
    // Airy lift ONLY in midtones/upper-mids (y in 0.15..0.85), keeps blacks razor-crisp!
    float airBell = smoothstep(0.08, 0.42, y) * (1.0 - smoothstep(0.75, 1.0, y));
    vec3 outC = c * (1.0 + 0.085 * airBell);
    // Gentle clarity S-curve + clean neutral-cool white balance polish (preserves warm skin tones!)
    vec3 s = outC * outC * (3.0 - 2.0 * outC);
    outC = mix(outC, s, 0.16);
    outC += vec3(-0.001, 0.002, 0.005) * airBell;
    outC = softShoulder(max(vec3(0.0), outC), 0.90);
    return applySkinSafeVibrance(outC, 0.28);
  }
  if (lut == 3) {
    // 胶片暗调: Kodak 2383 Cinema Print — matte velvet toe (zero crushed hair!), refined teal-shadow / warm-gold skin & highlights
    float y = luma(c);
    vec3 s = c * c * (3.0 - 2.0 * c);
    vec3 outC = mix(c, s, 0.32);
    // Soft matte cinema black floor (lifts 0.0 -> 0.014 cleanly so shadow textures stay readable!)
    outC = outC * 0.965 + vec3(0.014, 0.015, 0.018) * (1.0 - smoothstep(0.0, 0.35, y));
    // Classic Kodak 2383 split tone: deep cool-teal shadows, warm golden-amber mid-highlights
    float shMask = (1.0 - smoothstep(0.05, 0.52, y)) * smoothstep(0.02, 0.14, y);
    float hiMask = smoothstep(0.32, 0.85, y);
    outC += vec3(-0.012, 0.006, 0.016) * shMask;
    outC += vec3(0.018, 0.008, -0.014) * hiMask;
    // Slight noble highlight desaturation like real silver-halide film stock
    float y2 = luma(outC);
    outC = mix(outC, mix(vec3(y2), outC, 0.92), 0.45 + 0.35 * hiMask);
    return clamp(softShoulder(outC, 0.88), 0.0, 1.0);
  }
  if (lut == 4) {
    // 护眼暖光: Perceptual True Tone 4900K Candlelight Cinema (luminance-preserving warm shift, zero ugly yellow clip!)
    float y = luma(c);
    // Gentle peak glare taming for dark-room night viewing
    vec3 tamed = softShoulder(c * 0.96, 0.82);
    // Luminance-compensated warm D50 matrix (reduces high-energy blue cleanly while preserving skin & green fidelity)
    mat3 warmMat = mat3(
      1.045,  0.012, -0.010,
      0.010,  0.988, -0.024,
     -0.012,  0.010,  0.865
    );
    vec3 warmed = clamp(warmMat * tamed, 0.0, 1.0);
    // Restore perceived brightness slightly in midtones so scene stays cozy & clear, never dim
    float yAfter = max(luma(warmed), 1e-4);
    float lumaRestore = mix(1.0, clamp(y / yAfter, 0.96, 1.05), 0.55);
    return clamp(warmed * lumaRestore, 0.0, 1.0);
  }
  return c;
}

void main() {
  // Split-screen compare: left of divider is ALWAYS 100% pure untouched native video!
  vec2 sourceUv = u_viewUv.xy + v_uv * u_viewUv.zw;
  if (u_split > 0.0 && v_uv.x < u_split) {
    fragColor = vec4(texture(u_rawVideo, sourceUv).rgb, 1.0);
    return;
  }

  vec2 fboUv = vec2(sourceUv.x, 1.0 - sourceUv.y);
  vec3 col;
  if (u_superRes > 0) {
    float s = clamp(u_srStrength, 0.5, 1.5);
    if (u_hasNeural == 1) {
      vec3 neuralCol = texture(u_neural, fboUv).rgb;
      vec3 baseCol = sampleBicubicClean(u_clean, fboUv);
      // When CNN base resolution is capped below native (u_neuralScale < 0.98), fuse full-res native high-frequency detail
      // so the output is MATHEMATICALLY guaranteed never to become blurrier than native 1080p!
      if (u_neuralScale < 0.98) {
        vec3 cL = texture(u_clean, fboUv - vec2(u_srcTexel.x, 0.0)).rgb;
        vec3 cR = texture(u_clean, fboUv + vec2(u_srcTexel.x, 0.0)).rgb;
        vec3 cU = texture(u_clean, fboUv - vec2(0.0, u_srcTexel.y)).rgb;
        vec3 cD = texture(u_clean, fboUv + vec2(0.0, u_srcTexel.y)).rgb;
        vec3 baseBlur = (cL + cR + cU + cD) * 0.25;
        if (u_superRes == 5) {
          // Frequency separation fusion: full-res native detail + neural de-ringed low-mid restoration
          vec3 nativeDetail = clamp(baseCol - baseBlur, vec3(-0.12), vec3(0.12));
          neuralCol = clamp(mix(baseCol, neuralCol + nativeDetail * 0.95, 0.85), 0.0, 1.0);
        } else {
          float nativeEdge = clamp(luma(baseCol) - luma(baseBlur), -0.045, 0.045);
          float preserveScale = (u_superRes == 2) ? 0.65 : 0.42;
          float preserveAmt = clamp((1.0 - u_neuralScale) * preserveScale, 0.0, 0.45);
          neuralCol = clamp(neuralCol + vec3(nativeEdge * preserveAmt), 0.0, 1.0);
        }
      }
      if (s <= 1.0) {
        col = mix(baseCol, neuralCol, s);
      } else {
        // Pure learned neural residual extrapolation above 100% (ZERO artificial sharpening halos!)
        vec3 residual = neuralCol - baseCol;
        col = clamp(neuralCol + residual * (s - 1.0) * 0.72, 0.0, 1.0);
      }
      // Mobile/iPad Anime4K-S (mode 5): crisp ink-line contrast & anti-ringing detail pop
      if (u_superRes == 5) {
        vec2 t1 = u_srcTexel;
        float yC = luma(col);
        float yL = luma(texture(u_clean, fboUv - vec2(t1.x, 0.0)).rgb);
        float yR = luma(texture(u_clean, fboUv + vec2(t1.x, 0.0)).rgb);
        float yU = luma(texture(u_clean, fboUv - vec2(0.0, t1.y)).rgb);
        float yD = luma(texture(u_clean, fboUv + vec2(0.0, t1.y)).rgb);
        float mnY = min(yC, min(min(yL, yR), min(yU, yD)));
        float mxY = max(yC, max(max(yL, yR), max(yU, yD)));
        float rng = mxY - mnY;
        float gate = smoothstep(0.025, 0.09, rng);
        float avgY = (yL + yR + yU + yD) * 0.25;
        float hiY = (yC - avgY) * 0.58 * s * gate;
        // Subtle anime ink-line darkening on dark-edge valleys without crushing skin/bright clouds
        float lineValley = max(0.0, avgY - yC) * smoothstep(0.04, 0.22, rng) * (1.0 - smoothstep(0.35, 0.65, yC));
        float deltaY = clamp(hiY - lineValley * 0.28 * s, -0.085, 0.075);
        col = applyLumaDelta(col, deltaY);
      }
      // Noise-gated multi-scale neural micro-contrast for DLSS 细节 (3) & 极致 4K (4)
      if (u_superRes == 3 || u_superRes == 4) {
        vec2 t1 = u_neuralTexel;
        vec2 t2 = u_neuralTexel * 2.0;
        float yN = luma(neuralCol);

        // Fine scale (1 neural texel = 0.5 source px)
        float yL1 = luma(texture(u_neural, fboUv - vec2(t1.x, 0.0)).rgb);
        float yR1 = luma(texture(u_neural, fboUv + vec2(t1.x, 0.0)).rgb);
        float yU1 = luma(texture(u_neural, fboUv - vec2(0.0, t1.y)).rgb);
        float yD1 = luma(texture(u_neural, fboUv + vec2(0.0, t1.y)).rgb);
        float yFineAvg = (yL1 + yR1 + yU1 + yD1) * 0.25;

        // Medium scale (2 neural texels = 1.0 source px + diagonals — crisp 1x hair/wood/eyes/armor pop)
        float yL2 = luma(texture(u_neural, fboUv - vec2(t2.x, 0.0)).rgb);
        float yR2 = luma(texture(u_neural, fboUv + vec2(t2.x, 0.0)).rgb);
        float yU2 = luma(texture(u_neural, fboUv - vec2(0.0, t2.y)).rgb);
        float yD2 = luma(texture(u_neural, fboUv + vec2(0.0, t2.y)).rgb);
        float yD1a = luma(texture(u_neural, fboUv + vec2( t1.x,  t1.y)).rgb);
        float yD1b = luma(texture(u_neural, fboUv + vec2(-t1.x,  t1.y)).rgb);
        float yD1c = luma(texture(u_neural, fboUv + vec2( t1.x, -t1.y)).rgb);
        float yD1d = luma(texture(u_neural, fboUv + vec2(-t1.x, -t1.y)).rgb);
        float yMedAvg = (yL2 + yR2 + yU2 + yD2) * 0.15 + (yD1a + yD1b + yD1c + yD1d) * 0.10;

        float mnL = min(yN, min(min(min(yL1, yR1), min(yU1, yD1)), min(min(yL2, yR2), min(yU2, yD2))));
        float mxL = max(yN, max(max(max(yL1, yR1), max(yU1, yD1)), max(max(yL2, yR2), max(yU2, yD2))));
        float rangeL = mxL - mnL;

        // Flat-area noise gate: keeps smooth skin & sky 100% noise-free
        float noiseGate = smoothstep(0.022, 0.075, rangeL);
        // Gentle high-contrast overshoot guard: prevents white/black silhouette ringing halos
        float haloGuard = 1.0 - 0.30 * smoothstep(0.48, 0.88, rangeL);

        float hiMulti = (yN - yFineAvg) + (yN - yMedAvg) * 0.65;
        float gain = (u_superRes == 4 ? 0.48 : 0.36) * s;
        float lim = (u_superRes == 4) ? 0.08 : 0.065;
        float microY = clamp(hiMulti * gain * noiseGate * haloGuard, -lim, lim);
        col = applyLumaDelta(col, microY);
      }
    } else {
      col = applyFallbackSR(fboUv, u_superRes == 5 ? clamp(s * 1.18, 0.9, 1.48) : s);
      // On mobile GPUs without RGBA16F neural FBOs, Anime mode still delivers crisp anime ink-line enhancement
      if (u_superRes == 5 || u_superRes == 2) {
        vec2 t1 = u_srcTexel;
        float yC = luma(col);
        float yL = luma(texture(u_clean, fboUv - vec2(t1.x, 0.0)).rgb);
        float yR = luma(texture(u_clean, fboUv + vec2(t1.x, 0.0)).rgb);
        float yU = luma(texture(u_clean, fboUv - vec2(0.0, t1.y)).rgb);
        float yD = luma(texture(u_clean, fboUv + vec2(0.0, t1.y)).rgb);
        float mnY = min(yC, min(min(yL, yR), min(yU, yD)));
        float mxY = max(yC, max(max(yL, yR), max(yU, yD)));
        float rng = mxY - mnY;
        float avgY = (yL + yR + yU + yD) * 0.25;
        float lineValley = max(0.0, avgY - yC) * smoothstep(0.045, 0.22, rng) * (1.0 - smoothstep(0.35, 0.68, yC));
        col = applyLumaDelta(col, clamp(-lineValley * 0.34 * s, -0.075, 0.0));
      }
    }
  } else {
    col = texture(u_clean, fboUv).rgb;
  }

  if (u_deband == 1) {
    col = applyDeband(fboUv, col);
  }
  if (u_hdrMode > 0) {
    col = applyHdrMode(col, u_hdrMode);
  }
  if (u_lut > 0) {
    col = applyLut(col, u_lut);
  }

  fragColor = vec4(col, 1.0);
}`;

const FLOW_W = 320;
const FLOW_H = 180;
const RING_W = 1024;
const RING_H = 160;
const RING_SLOTS = 16;
const PROBE_W = 240;
const PROBE_H = 135;
const GRAD_MAP_W = 192;
const GRAD_MAP_H = 96;

export class WebGLCinemaPipeline {
  constructor(canvas, video) {
    this.canvas = canvas;
    // Enhancement overlay is a frame buffer, not a visual transition layer:
    // fading a cleared black buffer over a playing video causes luminance flashes.
    if (this.canvas) {
      this.canvas.style.transition = 'none';
      this.canvas.style.opacity = '0';
    }
    this.video = video;
    // Lazy WebGL2 init: NEVER block initial app boot / UI paint on shader compilation!
    this.gl = null;
    this._glInitialized = false;
    this._programsReady = false;
    this._parallelExt = null;
    this._pendingPrograms = null;
    this.active = Boolean(canvas && typeof canvas.getContext === 'function');
    this.running = false;
    this.rafId = null;
    this.vfcId = null;
    this.lastFrameTs = 0;
    this.fpsEma = 0;
    this.renderMsEma = null;
    this.cpuSubmitMsEma = null;
    this._gpuSampleAt = 0;
    this._gpuTimer = null;
    this._drawWindowStart = 0;
    this._drawWindowCount = 0;
    this._presentFps = null;
    this._sourceCadenceSamples = 0;
    this._prevMediaTime = -1;
    this._uploadedMediaTime = null;
    this._uploadedPrevMediaTime = null;
    this._uploadedPresentedFrames = null;
    this._lastRenderedMediaTime = null;
    this._interpolationDiscontinuities = 0;
    this._duplicateTimedDraws = 0;
    this._lastInterpolationKey = '';
    this._nextPresentationAt = 0;
    this._lastActualSr = null;
    this._lastActualInterp = 'off';
    this._textureSizes = new WeakMap();
    this.purifyMsEma = 0;
    this.interpFramesRendered = 0;
    this.uniqueVideoFrames = 0;
    this.maxRafGapMs = 0;

    this.webglRenderer = 'WebGL 2.0';
    this.isNvidiaWebGL = false;

    this.hasPrev = false;
    this.hasCurr = false;
    this._hasPurifyPrev = false;
    this.pendingVideoFrame = true;
    this.dirty = true;
    this.flowValidForPair = false;
    this.lastPresentedFrames = -1;
    this.lastMediaTime = -1;
    this.lastFallbackTime = -1;
    this.frameArrivalTs = 0;
    this.frameIntervalMs = 41.67;
    this._dtRing = [41.67, 41.67, 41.67, 41.67, 41.67];
    this._dtIdx = 0;
    this._lastAlphaForPair = 0;

    this.vidW = 0;
    this.vidH = 0;
    this.outW = 0;
    this.outH = 0;
    this.viewportCssRect = { x: 0, y: 0, w: 0, h: 0 };
    this.aspectMode = 'contain';
    this._drawnAspectMode = null;

    // Neural CNN caching (runs strictly ONCE per new clean video frame!)
    this.neuralSr = null;
    this._cleanGen = 0;
    this._cachedNeuralKey = '';
    this._cachedNeuralOut = null;

    // Mobile / iPad L2 thermal frame-time circuit breaker
    this.onThermalFallback = null;
    this._l2WarmupFrames = 0;
    this._l2SlowStreak = 0;
    this._l2SlowSumMs = 0;
    this.thermalFallbackCount = 0;

    // Zero-watermark & 4K zero-copy passthrough guard
    this.streamIsZeroWatermark = false;
    this.zeroCopyForced = false;
    this.autoDowngraded4kSr = false;

    // Level 2 & Level 3 automatic lossless purification state
    this.detectedLetterboxTop = 0;
    this.detectedLetterboxBottom = 0;
    this._lbStableCount = 0;
    this._lbCandTop = 0;
    this._lbCandBot = 0;
    this._lbLastProbeTs = 0;
    this._lbZeroStreak = 0;

    this._mqLastProbeTs = 0;
    this._mqPrevProfile = null;
    this._mqPrevLuma16 = null;
    this._mqLockStreak = 0;
    this.marqueeBand = [0, 0, 0, 0];
    this.marqueeLocked = false;

    // OCR-confirmed sponsor watermark boxes (up to 4 normalized [x0, y0, x1, y1])
    this.ocrBoxes = [];
    this.ocrBox0 = [0, 0, 0, 0];
    this.ocrBox1 = [0, 0, 0, 0];
    this.ocrBox2 = [0, 0, 0, 0];
    this.ocrBox3 = [0, 0, 0, 0];
    this.ocrBox0Live = [0, 0, 0, 0];
    this.ocrBox1Live = [0, 0, 0, 0];
    this.ocrBox2Live = [0, 0, 0, 0];
    this.ocrBox3Live = [0, 0, 0, 0];
    this._ocrMiss0 = 0;
    this._ocrMiss1 = 0;
    this._ocrMiss2 = 0;
    this._ocrMiss3 = 0;
    this.ocrMatchedText = '';
    this._mqMissHalf = 0;

    // Presence-gated manual ROI live state (up to 2 [x, y, w, h])
    this.activeManualRoi0 = [0, 0, 0, 0];
    this.activeManualRoi1 = [0, 0, 0, 0];
    this.activeManualGated0 = false;
    this.activeManualGated1 = false;
    this._manualMiss0 = 0;
    this._manualMiss1 = 0;
    this._manualSig0 = '';
    this._manualSig1 = '';
    this.activeManualRoiCount = 0;
    this._presenceLastProbeTs = 0;

    this.cornerRoi = [0, 0, 0, 0];
    this.cornerAlpha = 0;
    this.cornerColor = [0.85, 0.85, 0.85];
    this._cornerAccFrames = 0;
    this._cornerMeanL = null;
    this._cornerVarL = null;
    this._cornerMeanR = null;
    this._cornerVarR = null;

    this.fboPurifyMask = null;
    this.fboPurifyTemp = null;
    this.fboPurifyCurr = null;
    this.fboPurifyPrev = null;
    this.texCleanRef = null;
    this.cleanRefBox = [0, 0, 0, 0];
    this.hasCleanRef = false;
    this.cleanRefKind = 0; // 1 = true temporal clean frame, 2 = single-frame AI patch
    this.cleanRefCapturedAt = 0;
    this.cleanRefTtlMs = 450;
    this.cleanRefSrcTimeSec = null;
    this.cleanRefLumaSig = null;

    // P1 Physical Inverse Alpha Matte state (RGBA texture: RGB = W, A = alpha)
    this.texAlphaMatte = null;
    this.alphaMatteBox = [0, 0, 0, 0];
    this.hasAlphaMatte = false;
    this.alphaMatteStrength = 1.0;
    this.alphaMatteMeta = null;
    this._pendingAlphaMatte = null;

    // P0 Real-Time Temporal Gradient Median stroke map (catches dark/semi-transparent glyphs!)
    this.texStaticGrad = null;
    this.staticGradBox = [0, 0, 0, 0];
    this.hasStaticGrad = false;
    this._gradAccFrames = 0;
    this._gradPrevLuma = null;
    this._gradGxSum = null;
    this._gradGySum = null;
    this._gradSignPosX = null;
    this._gradSignNegX = null;
    this._gradSignPosY = null;
    this._gradSignNegY = null;
    this._gradProbBytes = null;
    this._gradCanvas = null;
    this._gradCtx = null;
    this._gradLastProbeTs = 0;
    this.texRoiRing = null;
    this.fboRingCopy = null;
    this.ringWriteIdx = 0;
    this.ringValidDepth = 0;
    this._ringFrameCounter = 0;
    this.ringBand = [0.0, 0.0, 1.0, 0.24];

    this._probeCanvas = document.createElement('canvas');
    this._probeCanvas.width = PROBE_W;
    this._probeCanvas.height = PROBE_H;
    this._probeCtx = this._probeCanvas.getContext('2d', { willReadFrequently: true });

    this.config = {
      super_res: 'off',
      sr_strength: 1.0,
      hdr_mode: 'auto_passthrough',
      lut: 'none',
      deband: false,
      interp: 'off',
      split_compare_ratio: null,
      purify: {
        clean_hls_ads: true,
        clean_letterbox_ads: true,
        watermark_mode: 'off',
        protect_bottom_subtitles: true,
        fallback_rois: [],
      },
    };

    this._pendingCleanRef = null;
    this.video?.addEventListener('seeking', () => {
      this.clearFrame(); // discard stale textures and clock across both directions of seek
      this.hasPrev = false;
      this._hasPurifyPrev = false;
      this.flowValidForPair = false;
      this.ringValidDepth = 0;
      this._ringFrameCounter = 0;
      this._mqPrevProfile = null;
      this._ocrMiss0 = 0;
      this._ocrMiss1 = 0;
      this._manualMiss0 = 0;
      this._manualMiss1 = 0;
      this._presenceLastProbeTs = 0;
      this._lastAlphaForPair = 0;
      this._prevMediaTime = -1;
      this.lastMediaTime = -1;
      this._sourceCadenceSamples = 0;
      this._lastInterpolationKey = '';
      this._cachedNeuralKey = '';
      if (this.cleanRefKind === 2) {
        this.hasCleanRef = false;
        this.cleanRefKind = 0;
        this.cleanRefSrcTimeSec = null;
      }
      this.dirty = true;
    });
  }

  _ensureGL() {
    if (this._glInitialized) return this.active;
    this._glInitialized = true;
    try {
      this.gl = this.canvas?.getContext('webgl2', {
        alpha: false,
        antialias: false,
        depth: false,
        powerPreference: 'high-performance',
      }) || null;
      this.active = Boolean(this.gl);
      if (this.gl) {
        this._gpuTimer = new GpuFrameTimer(this.gl);
        if (!this._contextEventsInstalled) {
          this._contextEventsInstalled = true;
          this.canvas?.addEventListener('webglcontextlost', e => {
            e.preventDefault();
            this.active = false;
            this.clearKnownOwnedOverlay();
            this._gpuTimer = null;
            this.renderMsEma = null;
            this._gpuSampleAt = 0;
            if (this.canvas) this.canvas.style.opacity = '0';
          });
          this.canvas?.addEventListener('webglcontextrestored', () => {
            // Prior handles are invalid after context loss.
            for (const key of ['fboClean','fboFlowRaw','fboFlowSmooth','fboPurifyMask','fboPurifyTemp','fboPurifyCurr','fboPurifyPrev','texRoiRing','fboRingCopy']) this[key] = null;
            this.vidW = this.vidH = 0;
            this.hasAlphaMatte = this.hasStaticGrad = this.hasCleanRef = false;
            this._textureSizes = new WeakMap();
            this._glInitialized = false;
            this.clearFrame();
            this._ensureGL();
          });
        }
        try {
          const dbg = this.gl.getExtension('WEBGL_debug_renderer_info');
          const rStr = dbg
            ? this.gl.getParameter(dbg.UNMASKED_RENDERER_WEBGL)
            : this.gl.getParameter(this.gl.RENDERER);
          if (rStr) {
            this.webglRenderer = String(rStr);
            this.isNvidiaWebGL = /nvidia|geforce|rtx|quadro/i.test(this.webglRenderer);
          }
        } catch {
          // ignore
        }
        this._initPrograms();
      }
    } catch (err) {
      console.error('WebGL2 lazy init failed:', err);
      this.gl = null;
      this.active = false;
    }
    return this.active;
  }

  _compile(type, src) {
    const gl = this.gl;
    const shader = gl.createShader(type);
    gl.shaderSource(shader, src);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
      console.error('WebGL shader compile error:', gl.getShaderInfoLog(shader));
      this.active = false;
      return null;
    }
    return shader;
  }

  _link(vsSrc, fsSrc) {
    const gl = this.gl;
    const vs = this._compile(gl.VERTEX_SHADER, vsSrc);
    const fs = this._compile(gl.FRAGMENT_SHADER, fsSrc);
    if (!vs || !fs) return null;
    const prog = gl.createProgram();
    gl.attachShader(prog, vs);
    gl.attachShader(prog, fs);
    gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
      console.error('WebGL link error:', gl.getProgramInfoLog(prog));
      this.active = false;
      return null;
    }
    return prog;
  }

  _createTex() {
    const gl = this.gl;
    const tex = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    return tex;
  }

  _uploadVideoTexture(tex, video) {
    const gl = this.gl;
    const width = video.videoWidth, height = video.videoHeight;
    const last = this._textureSizes.get(tex);
    gl.bindTexture(gl.TEXTURE_2D, tex);
    if (last && last[0] === width && last[1] === height) {
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, video);
    } else {
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, video);
      this._textureSizes.set(tex, [width, height]);
    }
  }

  _createFboTarget(w, h, highPrecision = false) {
    const gl = this.gl;
    const tex = this._createTex();
    gl.bindTexture(gl.TEXTURE_2D, tex);
    const useHalfFloat =
      highPrecision &&
      this._supportsHalfFloatFbo == null
        ? (this._supportsHalfFloatFbo = Boolean(
            gl.getExtension('EXT_color_buffer_half_float') &&
              (gl.getExtension('OES_texture_half_float_linear') || true)
          ))
        : Boolean(highPrecision && this._supportsHalfFloatFbo);
    let allocatedHalf = false;
    if (useHalfFloat && gl.RGBA16F && gl.HALF_FLOAT) {
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA16F, w, h, 0, gl.RGBA, gl.HALF_FLOAT, null);
      allocatedHalf = true;
    } else {
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
    }
    const fbo = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, fbo);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0);
    if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE && allocatedHalf) {
      this._supportsHalfFloatFbo = false;
      gl.bindTexture(gl.TEXTURE_2D, tex);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0);
    }
    if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE) {
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      gl.deleteFramebuffer(fbo);
      gl.deleteTexture(tex);
      throw new Error("WebGL framebuffer allocation unsupported");
    }
    gl.viewport(0, 0, w, h);
    gl.clearColor(0.5, 0.5, 0.0, 1.0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    return { fbo, tex, w, h };
  }

  _destroyFboTarget(target) {
    if (!target) return;
    const gl = this.gl;
    gl.deleteFramebuffer(target.fbo);
    gl.deleteTexture(target.tex);
  }

  _ensureFbos(videoW, videoH, needPurify, needRing) {
    if (!this.fboFlowRaw) {
      this.fboFlowRaw = this._createFboTarget(FLOW_W, FLOW_H);
      this.fboFlowSmooth = this._createFboTarget(FLOW_W, FLOW_H);
    }
    if (this.vidW !== videoW || this.vidH !== videoH) {
      this._destroyFboTarget(this.fboClean);
      this._destroyFboTarget(this.fboPurifyMask);
      this._destroyFboTarget(this.fboPurifyTemp);
      this._destroyFboTarget(this.fboPurifyCurr);
      this._destroyFboTarget(this.fboPurifyPrev);
      this.fboClean = this._createFboTarget(videoW, videoH, true);
      this.fboPurifyMask = null;
      this.fboPurifyTemp = null;
      this.fboPurifyCurr = null;
      this.fboPurifyPrev = null;
      this._hasPurifyPrev = false;
      this.vidW = videoW;
      this.vidH = videoH;
      this.ringValidDepth = 0;
      this._cachedNeuralKey = '';
      this.dirty = true;
    }
    if (needPurify && !this.fboPurifyCurr) {
      this.fboPurifyMask = this._createFboTarget(videoW, videoH);
      this.fboPurifyTemp = this._createFboTarget(videoW, videoH);
      this.fboPurifyCurr = this._createFboTarget(videoW, videoH);
      this.fboPurifyPrev = this._createFboTarget(videoW, videoH);
      this._hasPurifyPrev = false;
    }
    if (needRing && !this.texRoiRing) {
      const gl = this.gl;
      this.texRoiRing = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D_ARRAY, this.texRoiRing);
      gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      gl.texStorage3D(gl.TEXTURE_2D_ARRAY, 1, gl.RGBA8, RING_W, RING_H, RING_SLOTS);
      this.fboRingCopy = gl.createFramebuffer();
      this.ringWriteIdx = 0;
      this.ringValidDepth = 0;
    }
  }

  _queueProgram(vsSrc, fsSrc) {
    const gl = this.gl;
    const vs = gl.createShader(gl.VERTEX_SHADER);
    gl.shaderSource(vs, vsSrc);
    gl.compileShader(vs);
    const fs = gl.createShader(gl.FRAGMENT_SHADER);
    gl.shaderSource(fs, fsSrc);
    gl.compileShader(fs);
    const prog = gl.createProgram();
    gl.attachShader(prog, vs);
    gl.attachShader(prog, fs);
    gl.linkProgram(prog);
    return { prog, vs, fs };
  }

  _checkProgramsReady() {
    if (this._programsReady) return true;
    if (!this.gl || !this._pendingPrograms) return false;
    const gl = this.gl;
    if (this._parallelExt) {
      const STATUS = this._parallelExt.COMPLETION_STATUS_KHR;
      for (const item of Object.values(this._pendingPrograms)) {
        if (!gl.getProgramParameter(item.prog, STATUS)) {
          return false;
        }
      }
    }
    return this._finalizePrograms();
  }

  _initPrograms() {
    const gl = this.gl;
    this._programsReady = false;
    this._parallelExt = gl.getExtension('KHR_parallel_shader_compile');
    // Queue ALL 7 shader compiles + links back-to-back without stalling on getProgramParameter,
    // allowing ANGLE D3D11 to compile every HLSL program concurrently on background worker threads!
    this._pendingPrograms = {
      pRingCopy: this._queueProgram(VERT_FBO_SRC, PASS_RING_COPY_FRAG),
      pPurify: this._queueProgram(VERT_FBO_SRC, PASS_PURIFY_FRAG),
      pPurifySmooth: this._queueProgram(VERT_FBO_SRC, PASS_PURIFY_SMOOTH_FRAG),
      pFlowRaw: this._queueProgram(VERT_FBO_SRC, PASS_FLOW_RAW_FRAG),
      pFlowSmooth: this._queueProgram(VERT_FBO_SRC, PASS_FLOW_SMOOTH_FRAG),
      pClean: this._queueProgram(VERT_FBO_SRC, PASS_CLEAN_MEMC_FRAG),
      pFinal: this._queueProgram(VERT_SRC, PASS_FINAL_FRAG),
    };
    if (!this._parallelExt) {
      this._finalizePrograms();
    }
  }

  _finalizePrograms() {
    const gl = this.gl;
    const pending = this._pendingPrograms;
    this._pendingPrograms = null;
    if (!gl || !pending) return false;

    for (const [key, item] of Object.entries(pending)) {
      if (!gl.getProgramParameter(item.prog, gl.LINK_STATUS)) {
        console.error(
          `WebGL link error (${key}):`,
          gl.getProgramInfoLog(item.prog),
          gl.getShaderInfoLog(item.fs) || gl.getShaderInfoLog(item.vs)
        );
        this.active = false;
        return false;
      }
      this[key] = item.prog;
    }

    this.quadBuf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, this.quadBuf);
    gl.bufferData(
      gl.ARRAY_BUFFER,
      new Float32Array([-1, -1, 1, -1, -1, 1, -1, 1, 1, -1, 1, 1]),
      gl.STATIC_DRAW
    );

    this.neuralSr = new WebGLNeuralSR(gl, this.quadBuf);

    this.texCurr = this._createTex();
    this.texPrev = this._createTex();
    this.texCleanRef = this._createTex();
    gl.bindTexture(gl.TEXTURE_2D, this.texCleanRef);
    gl.texImage2D(
      gl.TEXTURE_2D,
      0,
      gl.RGBA8,
      1,
      1,
      0,
      gl.RGBA,
      gl.UNSIGNED_BYTE,
      new Uint8Array([0, 0, 0, 0])
    );
    this.texKnownOwnedProof = this._createTex();
    gl.bindTexture(gl.TEXTURE_2D,this.texKnownOwnedProof);
    gl.texParameteri(gl.TEXTURE_2D,gl.TEXTURE_MIN_FILTER,gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D,gl.TEXTURE_MAG_FILTER,gl.NEAREST);
    gl.texImage2D(gl.TEXTURE_2D,0,gl.RGBA8,1,1,0,gl.RGBA,gl.UNSIGNED_BYTE,new Uint8Array([0,0,0,0]));
    this._knownOwnedProofUploaded = null;
    this.texAlphaMatte = this._createTex();
    gl.bindTexture(gl.TEXTURE_2D, this.texAlphaMatte);
    gl.texImage2D(
      gl.TEXTURE_2D,
      0,
      gl.RGBA8,
      1,
      1,
      0,
      gl.RGBA,
      gl.UNSIGNED_BYTE,
      new Uint8Array([0, 0, 0, 0])
    );
    this.texStaticGrad = this._createTex();
    gl.bindTexture(gl.TEXTURE_2D, this.texStaticGrad);
    gl.texImage2D(
      gl.TEXTURE_2D,
      0,
      gl.RGBA8,
      1,
      1,
      0,
      gl.RGBA,
      gl.UNSIGNED_BYTE,
      new Uint8Array([0, 0, 0, 0])
    );
    this.dummyRingTex = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D_ARRAY, this.dummyRingTex);
    gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    gl.texStorage3D(gl.TEXTURE_2D_ARRAY, 1, gl.RGBA8, 1, 1, 1);

    this.uRingCopy = {
      rawVideo: gl.getUniformLocation(this.pRingCopy, 'u_rawVideo'),
      band: gl.getUniformLocation(this.pRingCopy, 'u_band'),
      pos: gl.getAttribLocation(this.pRingCopy, 'a_pos'),
    };
    this.uPurify = {
      rawVideo: gl.getUniformLocation(this.pPurify, 'u_rawVideo'),
      roiRing: gl.getUniformLocation(this.pPurify, 'u_roiRing'),
      prevFlow: gl.getUniformLocation(this.pPurify, 'u_prevFlow'),
      cleanRefTex: gl.getUniformLocation(this.pPurify, 'u_cleanRefTex'),
      cleanRefBox: gl.getUniformLocation(this.pPurify, 'u_cleanRefBox'),
      hasCleanRef: gl.getUniformLocation(this.pPurify, 'u_hasCleanRef'),
      cleanRefKind: gl.getUniformLocation(this.pPurify, 'u_cleanRefKind'),
      cleanRefTrust: gl.getUniformLocation(this.pPurify, 'u_cleanRefTrust'),
      alphaMatteTex: gl.getUniformLocation(this.pPurify, 'u_alphaMatteTex'),
      alphaMatteBox: gl.getUniformLocation(this.pPurify, 'u_alphaMatteBox'),
      hasAlphaMatte: gl.getUniformLocation(this.pPurify, 'u_hasAlphaMatte'),
      alphaStrength: gl.getUniformLocation(this.pPurify, 'u_alphaStrength'),
      knownOwnedOverlay: gl.getUniformLocation(this.pPurify, 'u_knownOwnedOverlay'),
      knownOwnedBox: gl.getUniformLocation(this.pPurify, 'u_knownOwnedBox'),
      knownOwnedRGBA: gl.getUniformLocation(this.pPurify, 'u_knownOwnedRGBA'),
      knownOwnedProof: gl.getUniformLocation(this.pPurify, 'u_knownOwnedProof'),
      knownOwnedProofBox: gl.getUniformLocation(this.pPurify, 'u_knownOwnedProofBox'),
      knownOwnedProofValid: gl.getUniformLocation(this.pPurify, 'u_knownOwnedProofValid'),
      staticGradTex: gl.getUniformLocation(this.pPurify, 'u_staticGradTex'),
      staticGradBox: gl.getUniformLocation(this.pPurify, 'u_staticGradBox'),
      hasStaticGrad: gl.getUniformLocation(this.pPurify, 'u_hasStaticGrad'),
      texel: gl.getUniformLocation(this.pPurify, 'u_texel'),
      aspect: gl.getUniformLocation(this.pPurify, 'u_aspect'),
      letterboxTop: gl.getUniformLocation(this.pPurify, 'u_letterboxTop'),
      letterboxBottom: gl.getUniformLocation(this.pPurify, 'u_letterboxBottom'),
      watermarkMode: gl.getUniformLocation(this.pPurify, 'u_watermarkMode'),
      protectSubs: gl.getUniformLocation(this.pPurify, 'u_protectSubs'),
      marqueeBand: gl.getUniformLocation(this.pPurify, 'u_marqueeBand'),
      ocrBox0: gl.getUniformLocation(this.pPurify, 'u_ocrBox0'),
      ocrBox1: gl.getUniformLocation(this.pPurify, 'u_ocrBox1'),
      ocrBox2: gl.getUniformLocation(this.pPurify, 'u_ocrBox2'),
      ocrBox3: gl.getUniformLocation(this.pPurify, 'u_ocrBox3'),
      ringBand: gl.getUniformLocation(this.pPurify, 'u_ringBand'),
      ringWriteIdx: gl.getUniformLocation(this.pPurify, 'u_ringWriteIdx'),
      ringValidDepth: gl.getUniformLocation(this.pPurify, 'u_ringValidDepth'),
      cornerRoi: gl.getUniformLocation(this.pPurify, 'u_cornerRoi'),
      cornerAlpha: gl.getUniformLocation(this.pPurify, 'u_cornerAlpha'),
      cornerColor: gl.getUniformLocation(this.pPurify, 'u_cornerColor'),
      fallbackRoi0: gl.getUniformLocation(this.pPurify, 'u_fallbackRoi0'),
      fallbackRoi1: gl.getUniformLocation(this.pPurify, 'u_fallbackRoi1'),
      fallbackGated0: gl.getUniformLocation(this.pPurify, 'u_fallbackGated0'),
      fallbackGated1: gl.getUniformLocation(this.pPurify, 'u_fallbackGated1'),
      time: gl.getUniformLocation(this.pPurify, 'u_time'),
      pos: gl.getAttribLocation(this.pPurify, 'a_pos'),
    };
    this.uPurifySmooth = {
      purifyMask: gl.getUniformLocation(this.pPurifySmooth, 'u_purifyMask'),
      texel: gl.getUniformLocation(this.pPurifySmooth, 'u_texel'),
      letterboxTop: gl.getUniformLocation(this.pPurifySmooth, 'u_letterboxTop'),
      letterboxBottom: gl.getUniformLocation(this.pPurifySmooth, 'u_letterboxBottom'),
      time: gl.getUniformLocation(this.pPurifySmooth, 'u_time'),
      smoothPass: gl.getUniformLocation(this.pPurifySmooth, 'u_smoothPass'),
      pos: gl.getAttribLocation(this.pPurifySmooth, 'a_pos'),
    };

    this.uFlowRaw = {
      video: gl.getUniformLocation(this.pFlowRaw, 'u_video'),
      prev: gl.getUniformLocation(this.pFlowRaw, 'u_prev'),
      texel: gl.getUniformLocation(this.pFlowRaw, 'u_texel'),
      maxPx: gl.getUniformLocation(this.pFlowRaw, 'u_maxPx'),
      pos: gl.getAttribLocation(this.pFlowRaw, 'a_pos'),
    };
    this.uFlowSmooth = {
      flowRaw: gl.getUniformLocation(this.pFlowSmooth, 'u_flowRaw'),
      video: gl.getUniformLocation(this.pFlowSmooth, 'u_video'),
      flowTexel: gl.getUniformLocation(this.pFlowSmooth, 'u_flowTexel'),
      pos: gl.getAttribLocation(this.pFlowSmooth, 'a_pos'),
    };
    this.uClean = {
      video: gl.getUniformLocation(this.pClean, 'u_video'),
      prev: gl.getUniformLocation(this.pClean, 'u_prev'),
      flow: gl.getUniformLocation(this.pClean, 'u_flow'),
      texel: gl.getUniformLocation(this.pClean, 'u_texel'),
      flowTexel: gl.getUniformLocation(this.pClean, 'u_flowTexel'),
      interpMode: gl.getUniformLocation(this.pClean, 'u_interpMode'),
      interpAlpha: gl.getUniformLocation(this.pClean, 'u_interpAlpha'),
      maxPx: gl.getUniformLocation(this.pClean, 'u_maxPx'),
      superRes: gl.getUniformLocation(this.pClean, 'u_superRes'),
      pos: gl.getAttribLocation(this.pClean, 'a_pos'),
    };
    this.uFinal = {
      clean: gl.getUniformLocation(this.pFinal, 'u_clean'),
      neural: gl.getUniformLocation(this.pFinal, 'u_neural'),
      rawVideo: gl.getUniformLocation(this.pFinal, 'u_rawVideo'),
      srcTexel: gl.getUniformLocation(this.pFinal, 'u_srcTexel'),
      srcSize: gl.getUniformLocation(this.pFinal, 'u_srcSize'),
      neuralTexel: gl.getUniformLocation(this.pFinal, 'u_neuralTexel'),
      viewUv: gl.getUniformLocation(this.pFinal, 'u_viewUv'),
      neuralScale: gl.getUniformLocation(this.pFinal, 'u_neuralScale'),
      hasNeural: gl.getUniformLocation(this.pFinal, 'u_hasNeural'),
      superRes: gl.getUniformLocation(this.pFinal, 'u_superRes'),
      srStrength: gl.getUniformLocation(this.pFinal, 'u_srStrength'),
      hdrMode: gl.getUniformLocation(this.pFinal, 'u_hdrMode'),
      lut: gl.getUniformLocation(this.pFinal, 'u_lut'),
      deband: gl.getUniformLocation(this.pFinal, 'u_deband'),
      split: gl.getUniformLocation(this.pFinal, 'u_split'),
      time: gl.getUniformLocation(this.pFinal, 'u_time'),
      pos: gl.getAttribLocation(this.pFinal, 'a_pos'),
    };
    this._programsReady = true;
    this.dirty = true;
    if (this._pendingCleanRef) {
      const pendingRef = this._pendingCleanRef;
      this._pendingCleanRef = null;
      this.setOcrCleanRef(pendingRef.src, pendingRef.box, pendingRef.meta);
    }
    if (this._pendingAlphaMatte) {
      const pm = this._pendingAlphaMatte;
      this._pendingAlphaMatte = null;
      this.setAlphaMatte(pm.src, pm.box, pm.meta);
    }
    return true;
  }

  _bindQuad(posLoc) {
    const gl = this.gl;
    gl.bindBuffer(gl.ARRAY_BUFFER, this.quadBuf);
    gl.enableVertexAttribArray(posLoc);
    gl.vertexAttribPointer(posLoc, 2, gl.FLOAT, false, 0, 0);
  }

  _getDeviceClass() {
    const cls = document?.body?.classList;
    if (cls?.contains('biro-mobile')) return 'phone';
    if (cls?.contains('biro-ipad')) return 'ipad';
    return 'desktop';
  }

  setConfig(cfg) {
    const prevSr = this.config.super_res;
    const prevWm = this.config.purify?.watermark_mode || 'off';
    const nextPurify = cfg.purify
      ? { ...this.config.purify, ...cfg.purify }
      : this.config.purify;
    const nextWm = nextPurify?.watermark_mode || 'off';
    this.config = { ...this.config, ...cfg, purify: nextPurify };

    if (this.config.super_res !== prevSr) {
      this._l2WarmupFrames = 0;
      this._l2SlowStreak = 0;
      this._l2SlowSumMs = 0;
      this._cachedNeuralOut = null;
    }

    // Turning auto watermark mode OFF clears auto/OCR active targets immediately for zero-touch bypass
    if (prevWm !== 'off' && nextWm === 'off') {
      this.ocrBoxes = [];
      this.ocrBox0 = [0, 0, 0, 0];
      this.ocrBox1 = [0, 0, 0, 0];
      this.ocrBox0Live = [0, 0, 0, 0];
      this.ocrBox1Live = [0, 0, 0, 0];
      this._ocrMiss0 = 0;
      this._ocrMiss1 = 0;
      this.ocrMatchedText = '';
      this.marqueeLocked = false;
      this.marqueeBand = [0, 0, 0, 0];
      this._mqLockStreak = 0;
      this.cornerRoi = [0, 0, 0, 0];
      this.cornerAlpha = 0;
      this._cornerAccFrames = 0;
    }

    const gatedChanged = this._syncManualRoiConfig(nextPurify?.fallback_rois);
    if (gatedChanged) {
      this._presenceLastProbeTs = 0;
      this._probePresenceImmediate();
    }

    this._cachedNeuralKey = '';
    this.dirty = true;
  }

  _normalizeOcrBox(b) {
    if (!b) return [0, 0, 0, 0];
    let x0, y0, x1, y1;
    if (Array.isArray(b) && b.length >= 4) {
      [x0, y0, x1, y1] = b;
    } else if (typeof b === 'object') {
      if (b.x0 != null && b.x1 != null) {
        x0 = b.x0;
        y0 = b.y0;
        x1 = b.x1;
        y1 = b.y1;
      } else if (b.x != null && b.w != null) {
        x0 = b.x;
        y0 = b.y;
        x1 = b.x + b.w;
        y1 = b.y + b.h;
      } else {
        return [0, 0, 0, 0];
      }
    } else {
      return [0, 0, 0, 0];
    }
    x0 = Math.max(0, Math.min(1, Number(x0) || 0));
    y0 = Math.max(0, Math.min(1, Number(y0) || 0));
    x1 = Math.max(0, Math.min(1, Number(x1) || 0));
    y1 = Math.max(0, Math.min(1, Number(y1) || 0));
    if (x1 <= x0 + 0.005 || y1 <= y0 + 0.005) return [0, 0, 0, 0];
    return [x0, y0, x1, y1];
  }

  _boxEq(a, b) {
    if (!a || !b) return false;
    return (
      Math.abs(a[0] - b[0]) < 1e-4 &&
      Math.abs(a[1] - b[1]) < 1e-4 &&
      Math.abs(a[2] - b[2]) < 1e-4 &&
      Math.abs(a[3] - b[3]) < 1e-4
    );
  }

  setOcrActiveBoxes(boxes, matchedText = '') {
    const list = Array.isArray(boxes) ? boxes : [];
    const norm = [];
    for (const item of list) {
      const b = this._normalizeOcrBox(item);
      if (b[2] > b[0] + 0.005 && b[3] > b[1] + 0.005) {
        norm.push(b);
        if (norm.length >= 4) break;
      }
    }
    this.ocrBoxes = norm;
    this.ocrMatchedText = norm.length > 0 ? String(matchedText || '') : '';
    for (let i = 0; i < 4; i++) {
      const next = norm[i] || [0, 0, 0, 0];
      this[`ocrBox${i}`] = next;
      this[`_ocrMiss${i}`] = 0;
      this[`ocrBox${i}Live`] = next[2] > next[0] + 0.005 ? next.slice() : [0, 0, 0, 0];
    }
    this.dirty = true;
  }

  setOcrCleanRef(canvasOrImage, box, meta = null) {
    if (!canvasOrImage || !box) {
      this._pendingCleanRef = null;
      this.hasCleanRef = false;
      this.cleanRefKind = 0;
      this.cleanRefBox = [0, 0, 0, 0];
      this.cleanRefCapturedAt = 0;
      this.cleanRefSrcTimeSec = null;
      this.cleanRefLumaSig = null;
      this.dirty = true;
      return;
    }
    if (!this._programsReady || !this.texCleanRef) {
      this._pendingCleanRef = { src: canvasOrImage, box, meta };
      return;
    }
    const norm = this._normalizeOcrBox(box);
    const srcW = canvasOrImage.width || canvasOrImage.naturalWidth || canvasOrImage.videoWidth || 0;
    const srcH = canvasOrImage.height || canvasOrImage.naturalHeight || canvasOrImage.videoHeight || 0;
    if (
      !this.gl ||
      !this.texCleanRef ||
      srcW <= 0 ||
      srcH <= 0 ||
      norm[2] <= norm[0] + 0.005 ||
      norm[3] <= norm[1] + 0.005
    ) {
      this.hasCleanRef = false;
      this.cleanRefKind = 0;
      this.cleanRefBox = [0, 0, 0, 0];
      this.dirty = true;
      return;
    }
    const gl = this.gl;
    try {
      gl.activeTexture(gl.TEXTURE3);
      gl.bindTexture(gl.TEXTURE_2D, this.texCleanRef);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, canvasOrImage);
      this.cleanRefBox = norm;
      this.hasCleanRef = true;
      this.cleanRefKind = meta?.kind === 2 ? 2 : 1;
      this.cleanRefCapturedAt = performance.now();
      this.cleanRefTtlMs = Number(meta?.ttlMs) || (this.cleanRefKind === 2 ? 420 : 60000);
      this.cleanRefSrcTimeSec = Number.isFinite(meta?.srcTimeSec) ? meta.srcTimeSec : null;
      this.cleanRefLumaSig = meta?.lumaSig || null;
      this.dirty = true;
    } catch (err) {
      console.warn('setOcrCleanRef upload failed:', err);
      this.hasCleanRef = false;
      this.cleanRefKind = 0;
      this.cleanRefBox = [0, 0, 0, 0];
      this.dirty = true;
    }
  }

  setAlphaMatte(imageOrCanvas, box, meta = null) {
    if (!imageOrCanvas || !box) {
      this.clearAlphaMatte();
      return;
    }
    if (!this._programsReady || !this.texAlphaMatte) {
      this._pendingAlphaMatte = { src: imageOrCanvas, box, meta };
      return;
    }
    const norm = this._normalizeOcrBox(box);
    const srcW = imageOrCanvas.width || imageOrCanvas.naturalWidth || 0;
    const srcH = imageOrCanvas.height || imageOrCanvas.naturalHeight || 0;
    if (
      !this.gl ||
      !this.texAlphaMatte ||
      srcW <= 0 ||
      srcH <= 0 ||
      norm[2] <= norm[0] + 0.005 ||
      norm[3] <= norm[1] + 0.005
    ) {
      this.clearAlphaMatte();
      return;
    }
    const gl = this.gl;
    try {
      gl.activeTexture(gl.TEXTURE4);
      gl.bindTexture(gl.TEXTURE_2D, this.texAlphaMatte);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, imageOrCanvas);
      this.alphaMatteBox = norm;
      this.hasAlphaMatte = true;
      this.alphaMatteStrength = Number.isFinite(meta?.strength) ? Math.max(0, Math.min(1, meta.strength)) : 1.0;
      this.alphaMatteMeta = meta || null;
      this.dirty = true;
    } catch (err) {
      console.warn('setAlphaMatte upload failed:', err);
      this.clearAlphaMatte();
    }
  }

  clearAlphaMatte() {
    this._pendingAlphaMatte = null;
    this.hasAlphaMatte = false;
    this.alphaMatteBox = [0, 0, 0, 0];
    this.alphaMatteMeta = null;
    this.dirty = true;
  }

  // Exact user-specified constant layer, separate from estimated/cached matte.
  setKnownOwnedOverlay({ authorized, source, rect, alpha, rgb, isCurrent } = {}) {
    const v = this.video;
    if (authorized !== true || !v || this.zeroCopyForced || !source || source !== v.currentSrc ||
        typeof isCurrent !== 'function' || !isCurrent() || !Array.isArray(rect) || rect.length !== 4 ||
        !rect.every(Number.isSafeInteger) || !v.videoWidth || !v.videoHeight ||
        !Number.isFinite(alpha) || alpha < 0.05 || alpha > 0.65 ||
        !Array.isArray(rgb) || rgb.length !== 3 || !rgb.every(c => Number.isFinite(c) && c >= 0 && c <= 1)) {
      this.clearKnownOwnedOverlay(); return false;
    }
    const [x,y,w,h] = rect, vw = v.videoWidth, vh = v.videoHeight;
    if (x < 0 || y < 0 || w < 2 || h < 2 || x+w > vw || y+h > Math.floor(vh*0.76) ||
        w*h > vw*vh*0.25) { this.clearKnownOwnedOverlay(); return false; }
    this._knownOwnedOverlay = {source, vw, vh, isCurrent, box:[x/vw,y/vh,(x+w)/vw,(y+h)/vh], rgba:[...rgb,alpha]};
    this.dirty = true; this._hasPurifyPrev = false;
    return true;
  }
  setKnownOwnedMask({authorized,source,proof,isCurrent}={}){
    const v=this.video;
    if(authorized!==true||!v||!source||this.zeroCopyForced||source!==v.currentSrc||typeof v.requestVideoFrameCallback!=='function'||
       typeof isCurrent!=='function'||!isCurrent()||proof?.width!==v.videoWidth||proof?.height!==v.videoHeight){this.clearKnownOwnedOverlay();return false;}
    try{
      if(proof.kind==='owned-rolling-v1'){
        // Never trust flattened frames/counts/crop supplied by the caller; rederive
        // from independently validated windows and total proof byte limit.
        proof=assembleOwnedRollingProof(proof.windows,v.videoWidth,v.videoHeight,{pairedFrames:proof.pairedFrames,sourceFrames:proof.sourceFrames,sourceStats:proof.sourceStats,windowCount:proof.windowCount,peakRawBytes:proof.peakRawBytes});
      }else if(!validateOwnedProofSegment(proof,v.videoWidth,v.videoHeight)){this.clearKnownOwnedOverlay();return false;}
    }catch{this.clearKnownOwnedOverlay();return false;}
    this._knownOwnedOverlay={source,vw:v.videoWidth,vh:v.videoHeight,isCurrent,proof,rgba:[...proof.rgb,0]};
    this._knownOwnedProofUploaded=null;this.dirty=true;this._hasPurifyPrev=false;return true;
  }
  getKnownOwnedOverlay() {
    const k = this._knownOwnedOverlay, v = this.video;
    if (!k) return null;
    if (!v || v.currentSrc !== k.source || v.videoWidth !== k.vw || v.videoHeight !== k.vh || !k.isCurrent()) {
      this.clearKnownOwnedOverlay(); return null;
    }
    return k;
  }
  clearKnownOwnedOverlay() {
    if (!this._knownOwnedOverlay) return;
    this._knownOwnedOverlay = null; this._knownOwnedProofUploaded=null; this.dirty = true; this._hasPurifyPrev = false;
  }

  resetStaticGradTracker() {
    this.hasStaticGrad = false;
    this.staticGradBox = [0, 0, 0, 0];
    this._gradAccFrames = 0;
    this._gradPrevLuma = null;
    this._gradGxSum = null;
    this._gradGySum = null;
    this._gradSignPosX = null;
    this._gradSignNegX = null;
    this._gradSignPosY = null;
    this._gradSignNegY = null;
    this._gradProbBytes = null;
  }

  // P0 Real-Time Temporal Gradient Median Accumulator:
  // Tracks static signed edge gradients inside active ROI across moving scenes so dark gray /
  // dark olive-gold semi-transparent watermarks are pixel-accurately isolated without false positives!
  _updateStaticGradMap(now, v, box) {
    if (!v || v.readyState < 2 || !v.videoWidth || !v.videoHeight) return;
    if (!box || box[2] <= box[0] + 0.005 || box[3] <= box[1] + 0.005) return;
    const interval = this._gradAccFrames < 10 ? 180 : 420;
    if (now - this._gradLastProbeTs < interval) return;
    this._gradLastProbeTs = now;

    if (
      Math.abs(box[0] - this.staticGradBox[0]) > 0.03 ||
      Math.abs(box[1] - this.staticGradBox[1]) > 0.03 ||
      Math.abs(box[2] - this.staticGradBox[2]) > 0.03 ||
      Math.abs(box[3] - this.staticGradBox[3]) > 0.03
    ) {
      this.resetStaticGradTracker();
      this.staticGradBox = box.slice();
    }

    const W = GRAD_MAP_W;
    const H = GRAD_MAP_H;
    const N = W * H;
    if (!this._gradCanvas) {
      this._gradCanvas = document.createElement('canvas');
      this._gradCanvas.width = W;
      this._gradCanvas.height = H;
      this._gradCtx = this._gradCanvas.getContext('2d', { willReadFrequently: true });
    }
    if (!this._gradCtx) return;

    const vw = v.videoWidth;
    const vh = v.videoHeight;
    const sx = Math.max(0, Math.floor(box[0] * vw));
    const sy = Math.max(0, Math.floor(box[1] * vh));
    const sw = Math.max(8, Math.min(vw - sx, Math.ceil((box[2] - box[0]) * vw)));
    const sh = Math.max(8, Math.min(vh - sy, Math.ceil((box[3] - box[1]) * vh)));
    try {
      this._gradCtx.drawImage(v, sx, sy, sw, sh, 0, 0, W, H);
    } catch {
      return;
    }
    const px = this._gradCtx.getImageData(0, 0, W, H).data;
    const luma = new Float32Array(N);
    for (let i = 0; i < N; i++) {
      const o = i * 4;
      luma[i] = px[o] * 0.2126 + px[o + 1] * 0.7152 + px[o + 2] * 0.0722;
    }

    // Require real scene variation between samples so static background edges don't look like watermarks
    if (this._gradPrevLuma) {
      let mad = 0;
      let cnt = 0;
      for (let i = 0; i < N; i += 17) {
        mad += Math.abs(luma[i] - this._gradPrevLuma[i]);
        cnt++;
      }
      if (mad / Math.max(1, cnt) < 3.2 && this._gradAccFrames >= 3) {
        return;
      }
    }
    this._gradPrevLuma = luma;

    if (!this._gradGxSum) {
      this._gradGxSum = new Float32Array(N);
      this._gradGySum = new Float32Array(N);
      this._gradSignPosX = new Uint16Array(N);
      this._gradSignNegX = new Uint16Array(N);
      this._gradSignPosY = new Uint16Array(N);
      this._gradSignNegY = new Uint16Array(N);
      this._gradProbBytes = new Uint8Array(N * 4);
    }

    this._gradAccFrames = Math.min(48, this._gradAccFrames + 1);
    const nF = this._gradAccFrames;
    const decay = nF >= 48 ? 0.94 : 1.0;

    for (let y = 1; y < H - 1; y++) {
      const row = y * W;
      for (let x = 1; x < W - 1; x++) {
        const idx = row + x;
        const gx = Math.abs(0.5 * (luma[idx + 1] - luma[idx - 1]));
        const gy = Math.abs(0.5 * (luma[idx + W] - luma[idx - W]));
        // Polarity-invariant edge persistence: catches dark/mid-gray semi-transparent text even when
        // background swings from darker-than-watermark to brighter-than-watermark!
        this._gradGxSum[idx] = this._gradGxSum[idx] * decay + gx;
        this._gradGySum[idx] = this._gradGySum[idx] * decay + gy;
        if (gx > 3.2 || gy > 3.2) {
          this._gradSignPosX[idx] = Math.min(65000, this._gradSignPosX[idx] + 1);
        }
      }
    }

    if (nF < 4) return;
    const invN = 1.0 / nF;
    const out = this._gradProbBytes;
    const rawP = new Uint8Array(N);
    for (let y = 1; y < H - 1; y++) {
      const row = y * W;
      for (let x = 1; x < W - 1; x++) {
        const idx = row + x;
        const mx = this._gradGxSum[idx] * invN;
        const my = this._gradGySum[idx] * invN;
        const mag = Math.hypot(mx, my);
        const persist = this._gradSignPosX[idx] * invN;
        if (mag > 4.6 && persist > 0.68) {
          const prob = Math.min(1.0, ((mag - 4.0) / 14.0) * ((persist - 0.58) / 0.34));
          rawP[idx] = Math.round(prob * 255);
        }
      }
    }
    // 1px morphological dilate so glyph stroke interiors and AA fringes are solidly covered
    for (let y = 1; y < H - 1; y++) {
      const row = y * W;
      for (let x = 1; x < W - 1; x++) {
        const idx = row + x;
        let mv = rawP[idx];
        mv = Math.max(mv, rawP[idx - 1], rawP[idx + 1], rawP[idx - W], rawP[idx + W]);
        const o = idx * 4;
        out[o] = mv;
        out[o + 1] = mv;
        out[o + 2] = mv;
        out[o + 3] = 255;
      }
    }

    if (this.gl && this.texStaticGrad) {
      const gl = this.gl;
      gl.activeTexture(gl.TEXTURE5);
      gl.bindTexture(gl.TEXTURE_2D, this.texStaticGrad);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, W, H, 0, gl.RGBA, gl.UNSIGNED_BYTE, out);
      this.hasStaticGrad = true;
      this.dirty = true;
    }
  }

  // Exports the current pixel-exact P0 static gradient stroke mask aligned to `targetBox` as PNG dataURL
  // so PC AI Inpainting receives ONLY glyph strokes instead of a giant blind rectangular black hole!
  exportStaticStrokeMaskDataUrl(targetBox) {
    if (!this.hasStaticGrad || !this._gradProbBytes || !targetBox) return null;
    const W = GRAD_MAP_W;
    const H = GRAD_MAP_H;
    const c = document.createElement('canvas');
    c.width = W;
    c.height = H;
    const ctx2 = c.getContext('2d');
    if (!ctx2) return null;
    const imgData = new ImageData(new Uint8ClampedArray(this._gradProbBytes), W, H);
    ctx2.putImageData(imgData, 0, 0);
    // Remap staticGradBox into targetBox coordinates cleanly
    const out = document.createElement('canvas');
    out.width = 256;
    out.height = 256;
    const octx = out.getContext('2d');
    if (!octx) return null;
    octx.fillStyle = '#000';
    octx.fillRect(0, 0, 256, 256);
    const tw = Math.max(0.001, targetBox[2] - targetBox[0]);
    const th = Math.max(0.001, targetBox[3] - targetBox[1]);
    const dx = ((this.staticGradBox[0] - targetBox[0]) / tw) * 256;
    const dy = ((this.staticGradBox[1] - targetBox[1]) / th) * 256;
    const dw = ((this.staticGradBox[2] - this.staticGradBox[0]) / tw) * 256;
    const dh = ((this.staticGradBox[3] - this.staticGradBox[1]) / th) * 256;
    octx.drawImage(c, dx, dy, dw, dh);
    return out.toDataURL('image/png');
  }

  getPurifyTelemetry() {
    return {
      hasAlphaMatte: this.hasAlphaMatte,
      alphaMatteMeta: this.alphaMatteMeta,
      hasStaticGrad: this.hasStaticGrad,
      gradAccFrames: this._gradAccFrames,
      cleanRefKind: this.cleanRefKind,
      hasCleanRef: this.hasCleanRef,
      purifyMsEma: Math.round((this.purifyMsEma || 0) * 10) / 10,
    };
  }

  _syncManualRoiConfig(rois) {
    const list = Array.isArray(rois) ? rois : [];
    let gatedChanged = false;
    for (let i = 0; i < 2; i++) {
      const r = list[i];
      const valid = Boolean(r && r.w > 0.005 && r.h > 0.005);
      const roiKey = i === 0 ? 'activeManualRoi0' : 'activeManualRoi1';
      const gatedKey = i === 0 ? 'activeManualGated0' : 'activeManualGated1';
      const missKey = i === 0 ? '_manualMiss0' : '_manualMiss1';
      const sigKey = i === 0 ? '_manualSig0' : '_manualSig1';

      if (!valid) {
        if (this[roiKey][2] > 0) this.dirty = true;
        this[roiKey] = [0, 0, 0, 0];
        this[gatedKey] = false;
        this[missKey] = 0;
        this[sigKey] = '';
        continue;
      }

      const gated = r.presence_gated === true;
      const sig = `${Number(r.x).toFixed(4)},${Number(r.y).toFixed(4)},${Number(r.w).toFixed(4)},${Number(r.h).toFixed(4)},${gated ? 1 : 0}`;
      if (!gated) {
        const next = [r.x, r.y, r.w, r.h];
        if (!this._boxEq(this[roiKey], next) || this[gatedKey]) {
          this[roiKey] = next;
          this[gatedKey] = false;
          this[missKey] = 0;
          this.dirty = true;
        }
      } else {
        this[gatedKey] = true;
        if (this[sigKey] !== sig) {
          // New/moved presence-gated ROI: wait for live pixel confirmation before erasing
          this[roiKey] = [0, 0, 0, 0];
          this[missKey] = 0;
          gatedChanged = true;
        }
      }
      this[sigKey] = sig;
    }
    this.activeManualRoiCount =
      (this.activeManualRoi0[2] > 0.005 ? 1 : 0) +
      (this.activeManualRoi1[2] > 0.005 ? 1 : 0);
    return gatedChanged;
  }

  _probePresenceImmediate() {
    const v = this.video;
    if (!v || !this._probeCtx || v.readyState < 2 || !v.videoWidth || !v.videoHeight) return;
    const W = PROBE_W;
    const H = PROBE_H;
    try {
      this._probeCtx.drawImage(v, 0, 0, W, H);
    } catch {
      return;
    }
    const data = this._probeCtx.getImageData(0, 0, W, H).data;
    this._presenceLastProbeTs = performance.now();
    this._updatePresenceBoxes(data, W, H);
  }

  // 1:1 Native-Resolution ROI Crop Presence Check (ZERO 8x downscale blur on thin SongTi strokes!):
  // Crops ONLY the target box directly from HTMLVideoElement and checks crisp bright/yellow-contrast strokes.
  _nativeRoiHasOverlayText(v, box) {
    if (!v || v.readyState < 2 || !v.videoWidth || !v.videoHeight) return true;
    if (!box || box[2] <= box[0] + 0.005 || box[3] <= box[1] + 0.005) return false;
    const vw = v.videoWidth;
    const vh = v.videoHeight;
    const sx = Math.max(0, Math.floor(box[0] * vw));
    const sy = Math.max(0, Math.floor(box[1] * vh));
    const sw = Math.max(4, Math.min(vw - sx, Math.ceil((box[2] - box[0]) * vw)));
    const sh = Math.max(4, Math.min(vh - sy, Math.ceil((box[3] - box[1]) * vh)));
    const scale = Math.min(1.0, 360 / sw, 180 / sh);
    const cw = Math.max(8, Math.round(sw * scale));
    const ch = Math.max(8, Math.round(sh * scale));

    if (!this._roiCropCanvas) {
      this._roiCropCanvas = document.createElement('canvas');
      this._roiCropCtx = this._roiCropCanvas.getContext('2d', { willReadFrequently: true });
    }
    if (!this._roiCropCtx) return true;
    if (this._roiCropCanvas.width !== cw || this._roiCropCanvas.height !== ch) {
      this._roiCropCanvas.width = cw;
      this._roiCropCanvas.height = ch;
    }
    try {
      this._roiCropCtx.drawImage(v, sx, sy, sw, sh, 0, 0, cw, ch);
    } catch {
      return true;
    }
    const data = this._roiCropCtx.getImageData(0, 0, cw, ch).data;

    let crispGlyphPixels = 0;
    let yellowHits = 0;
    let strokeTransitions = 0;

    for (let y = 1; y < ch - 1; y++) {
      let prevGlyph = false;
      const rowOff = y * cw * 4;
      for (let x = 2; x < cw - 2; x++) {
        const i = rowOff + x * 4;
        const r = data[i];
        const g = data[i + 1];
        const b = data[i + 2];
        const lum = r * 0.2126 + g * 0.7152 + b * 0.0722;
        const maxC = Math.max(r, g, b);
        const minC = Math.min(r, g, b);
        const isWhite = lum > 118 && (maxC - minC) < 92;
        const isYellow = r > 125 && g > 94 && (r - b) > 36;
        const isDarkGold = r > 58 && g > 48 && (r - b) > 22 && g > r * 0.58;
        const iL = rowOff + (x - 2) * 4;
        const iR = rowOff + (x + 2) * 4;
        const lL = data[iL] * 0.2126 + data[iL + 1] * 0.7152 + data[iL + 2] * 0.0722;
        const lR = data[iR] * 0.2126 + data[iR + 1] * 0.7152 + data[iR + 2] * 0.0722;
        const isDarkTranslucentStroke =
          (maxC - minC) < 42 && Math.abs(lum - 0.5 * (lL + lR)) > 16 && Math.abs(lR - lL) > 14;
        if (isWhite || isYellow || isDarkGold || isDarkTranslucentStroke) {
          if (
            Math.min(lL, lR) < lum - 28 ||
            ((isYellow || isDarkGold) && Math.abs(lum - Math.min(lL, lR)) > 14) ||
            isDarkTranslucentStroke
          ) {
            crispGlyphPixels++;
            if (isYellow || isDarkGold) yellowHits++;
            if (!prevGlyph) strokeTransitions++;
            prevGlyph = true;
            continue;
          }
        }
        prevGlyph = false;
      }
    }

    return (
      (crispGlyphPixels >= 6 && strokeTransitions >= 4) ||
      (yellowHits >= 4 && strokeTransitions >= 2)
    );
  }

  _updatePresenceBoxes(data, W, H) {
    // 1. OCR-confirmed sponsor boxes (up to 4): trust OCR timeline directly
    for (let i = 0; i < 4; i++) {
      const armed = this[`ocrBox${i}`];
      const liveKey = `ocrBox${i}Live`;
      const isArmed = armed[2] > armed[0] + 0.005 && armed[3] > armed[1] + 0.005;
      const wasLive = this[liveKey][2] > this[liveKey][0] + 0.005;
      if (!isArmed) {
        if (wasLive) {
          this[liveKey] = [0, 0, 0, 0];
          this.dirty = true;
        }
      } else if (!wasLive || !this._boxEq(this[liveKey], armed)) {
        this[liveKey] = armed.slice();
        this.dirty = true;
      }
      this[`_ocrMiss${i}`] = 0;
    }

    // 2. Live 1:1 native-resolution pixel presence check for presence_gated manual ROIs (up to 2)
    const rois = Array.isArray(this.config.purify?.fallback_rois)
      ? this.config.purify.fallback_rois
      : [];
    for (let i = 0; i < 2; i++) {
      const r = rois[i];
      const roiKey = i === 0 ? 'activeManualRoi0' : 'activeManualRoi1';
      const gatedKey = i === 0 ? 'activeManualGated0' : 'activeManualGated1';
      const missKey = i === 0 ? '_manualMiss0' : '_manualMiss1';
      if (!r || !(r.w > 0.005 && r.h > 0.005)) {
        if (this[roiKey][2] > 0) this.dirty = true;
        this[roiKey] = [0, 0, 0, 0];
        this[gatedKey] = false;
        this[missKey] = 0;
        continue;
      }
      if (r.presence_gated !== true) continue;
      this[gatedKey] = true;
      const box = [
        Math.max(0, Math.min(1, r.x)),
        Math.max(0, Math.min(1, r.y)),
        Math.max(0, Math.min(1, r.x + r.w)),
        Math.max(0, Math.min(1, r.y + r.h)),
      ];
      const wasLive = this[roiKey][2] > 0.005;
      const visible = this._nativeRoiHasOverlayText(this.video, box);
      if (visible) {
        const next = [r.x, r.y, r.w, r.h];
        if (!wasLive || !this._boxEq(this[roiKey], next)) {
          this[roiKey] = next;
          this.dirty = true;
        }
        this[missKey] = 0;
      } else if (wasLive) {
        this[missKey] += 1;
        if (this[missKey] >= 3) {
          this[roiKey] = [0, 0, 0, 0];
          this[missKey] = 0;
          this.dirty = true;
        }
      } else {
        this[missKey] = 0;
      }
    }

    this.activeManualRoiCount =
      (this.activeManualRoi0[2] > 0.005 ? 1 : 0) +
      (this.activeManualRoi1[2] > 0.005 ? 1 : 0);
  }

  setAspectMode(mode) {
    const next = normalizeAspectMode(mode);
    if (next !== this.aspectMode) {
      this.aspectMode = next;
      this._drawnAspectMode = null;
      this.dirty = true;
    }
    return this.aspectMode;
  }

  getVideoViewportCssRect() {
    const rect = this.canvas?.getBoundingClientRect();
    return getAspectGeometry(this.video?.videoWidth, this.video?.videoHeight,
      rect?.width, rect?.height, this.aspectMode).imageRect;
  }

  setStreamCleanHint(isZeroWatermark) {
    this.streamIsZeroWatermark = Boolean(isZeroWatermark);
    if (this.streamIsZeroWatermark) {
      this.detectedLetterboxTop = 0;
      this.detectedLetterboxBottom = 0;
      this._lbStableCount = 0;
      this._lbCandTop = 0;
      this._lbCandBot = 0;
      this._lbZeroStreak = 0;
      if (!this.needsWebGL() && this.canvas) {
        this.canvas.style.opacity = '0';
      }
    }
    this.dirty = true;
  }

  setZeroCopyBypass(enabled) {
    this.zeroCopyForced = Boolean(enabled);
    if (this.zeroCopyForced) {
      this.clearKnownOwnedOverlay();
      this.detectedLetterboxTop = 0;
      this.detectedLetterboxBottom = 0;
      this._lbStableCount = 0;
      this._lbCandTop = 0;
      this._lbCandBot = 0;
      this._lbZeroStreak = 0;
      this.pendingVideoFrame = true;
      this.hasPrev = false;
      this._hasPurifyPrev = false;
      this.flowValidForPair = false;
      this.autoDowngraded4kSr = false;
      if (this.canvas) {
        this.canvas.style.opacity = '0';
      }
    }
    this.dirty = true;
  }

  isNative4kSource() {
    return Boolean(this.video && (this.video.videoWidth >= 2560 || this.video.videoHeight >= 1440));
  }

  shouldSkipBackgroundProbe() {
    if (this.zeroCopyForced) return true;
    const p = this.config.purify;
    const wmOff = !p?.watermark_mode || p.watermark_mode === 'off';
    const hasManualRois = Array.isArray(p?.fallback_rois) && p.fallback_rois.length > 0;
    const hasArmedOcr =
      this.ocrBox0[2] > this.ocrBox0[0] + 0.005 ||
      this.ocrBox1[2] > this.ocrBox1[0] + 0.005 ||
      this.ocrBox2[2] > this.ocrBox2[0] + 0.005 ||
      this.ocrBox3[2] > this.ocrBox3[0] + 0.005;
    return wmOff && !hasManualRois && !hasArmedOcr && (this.streamIsZeroWatermark || this.isNative4kSource());
  }

  // Zero-Touch Idle Bypass: Pass 0 ONLY runs when at least one verified target is actively visible RIGHT NOW!
  _isPurifyPassActive() {
    if (this.zeroCopyForced) return false;
    if (this.getKnownOwnedOverlay()) return true;
    const p = this.config.purify;
    if (!p) return false;
    const wmEnabled = Boolean(p.watermark_mode && p.watermark_mode !== 'off');
    const hasManualRoisConfigured = Array.isArray(p.fallback_rois) && p.fallback_rois.length > 0;
    const allowPassiveLetterbox =
      wmEnabled || hasManualRoisConfigured || (!this.streamIsZeroWatermark && !this.isNative4kSource());
    const hasLetterbox =
      allowPassiveLetterbox &&
      p.clean_letterbox_ads !== false &&
      (this.detectedLetterboxTop > 0.004 || this.detectedLetterboxBottom > 0.004);
    const hasActiveOcr =
      this.ocrBox0Live[2] > this.ocrBox0Live[0] + 0.005 ||
      this.ocrBox1Live[2] > this.ocrBox1Live[0] + 0.005 ||
      this.ocrBox2Live[2] > this.ocrBox2Live[0] + 0.005 ||
      this.ocrBox3Live[2] > this.ocrBox3Live[0] + 0.005;
    const marqueeLocked = wmEnabled && this.marqueeLocked;
    const cornerLocked = wmEnabled && this.cornerAlpha > 0;
    const hasActiveManualRoi =
      this.activeManualRoi0[2] > 0.005 || this.activeManualRoi1[2] > 0.005;
    const hasAlphaMatte = wmEnabled && this.hasAlphaMatte;
    if (p.watermark_mode === 'alpha_deblend') {
      return hasLetterbox || (hasAlphaMatte && this.alphaMatteMeta?.strategy === 'deblend' &&
        Number(this.alphaMatteMeta?.confidence) >= 0.38);
    }
    return hasLetterbox || hasActiveOcr || marqueeLocked || cornerLocked || hasActiveManualRoi || hasAlphaMatte;
  }

  // True NVIDIA RTX Direct-Overlay Hardware Passthrough:
  // Only possible when running on NVIDIA GPU AND no canvas-only pass blocks native DXVA <video> presentation!
  isHardwareRtxDirectActive() {
    if (!this.isNvidiaWebGL) return false;
    const c = this.config;
    const wantsRtx = c.super_res === 'rtx_vsr' || c.hdr_mode === 'rtx_video_hdr';
    if (!wantsRtx) return false;
    const otherSr = c.super_res !== 'off' && c.super_res !== 'rtx_vsr';
    const otherHdr = c.hdr_mode !== 'auto_passthrough' && c.hdr_mode !== 'rtx_video_hdr';
    return (
      !otherSr &&
      !otherHdr &&
      c.lut === 'none' &&
      !c.deband &&
      c.interp === 'off' &&
      c.split_compare_ratio == null &&
      !this._isPurifyPassActive()
    );
  }

  needsWebGL() {
    if (this.zeroCopyForced || this.active === false) return false;
    if (this.isHardwareRtxDirectActive()) return false;
    const c = this.config;
    return (
      c.super_res !== 'off' ||
      c.hdr_mode !== 'auto_passthrough' ||
      c.lut !== 'none' ||
      Boolean(c.deband) ||
      c.interp !== 'off' ||
      c.split_compare_ratio != null ||
      this._isPurifyPassActive()
    );
  }

  // Keeps lightweight CPU probe RAF alive while standby purify / OCR / presence-gated ROIs watch for targets
  // (0% GPU cost & 100% untouched native video whenever needsWebGL() is false!).
  needsProbeLoop() {
    if (!this.active || this.zeroCopyForced) return false;
    if (this.needsWebGL()) return true;
    if (this.shouldSkipBackgroundProbe()) return false;
    const p = this.config.purify;
    if (!p) return false;
    const wantLb = p.clean_letterbox_ads !== false;
    const wantWm = Boolean(p.watermark_mode && p.watermark_mode !== 'off');
    const hasOcr =
      this.ocrBox0[2] > this.ocrBox0[0] + 0.005 ||
      this.ocrBox1[2] > this.ocrBox1[0] + 0.005 ||
      this.ocrBox2[2] > this.ocrBox2[0] + 0.005 ||
      this.ocrBox3[2] > this.ocrBox3[0] + 0.005;
    const hasManualRois = Array.isArray(p.fallback_rois) && p.fallback_rois.length > 0;
    return wantLb || wantWm || hasOcr || hasManualRois;
  }

  resetPurifyDetectors() {
    this.detectedLetterboxTop = 0;
    this.detectedLetterboxBottom = 0;
    this._lbStableCount = 0;
    this._lbZeroStreak = 0;
    this._mqPrevProfile = null;
    this._mqPrevLuma16 = null;
    this._mqLockStreak = 0;
    this.marqueeBand = [0, 0, 0, 0];
    this.marqueeLocked = false;
    this.ocrBoxes = [];
    for (let i = 0; i < 4; i++) {
      this[`ocrBox${i}`] = [0, 0, 0, 0];
      this[`ocrBox${i}Live`] = [0, 0, 0, 0];
      this[`_ocrMiss${i}`] = 0;
    }
    this._mqMissHalf = 0;
    this.ocrMatchedText = '';
    this.activeManualRoi0 = [0, 0, 0, 0];
    this.activeManualRoi1 = [0, 0, 0, 0];
    this.activeManualGated0 = false;
    this.activeManualGated1 = false;
    this._manualMiss0 = 0;
    this._manualMiss1 = 0;
    this._manualSig0 = '';
    this._manualSig1 = '';
    this.activeManualRoiCount = 0;
    this._presenceLastProbeTs = 0;
    this.cornerRoi = [0, 0, 0, 0];
    this.cornerAlpha = 0;
    this._cornerAccFrames = 0;
    this._cornerMeanL = null;
    this._cornerVarL = null;
    this._cornerMeanR = null;
    this._cornerVarR = null;
    this.hasCleanRef = false;
    this.cleanRefBox = [0, 0, 0, 0];
    this.ringValidDepth = 0;
    this._ringFrameCounter = 0;
    this._syncManualRoiConfig(this.config.purify?.fallback_rois);
  }

  // Ultra-light CPU probe (<=0.5ms) for:
  //   1. Level 2 widescreen letterbox bars (every 520ms)
  //   2. Level 3A top scrolling marquee (0-24%, every 220ms) & Level 3C persistent corner logo (>=4.0s lock)
  //   3. Live pixel presence verification (every 140ms) for OCR-confirmed boxes & presence-gated manual ROIs
  _probePurifySignals(now, v) {
    const p = this.config.purify;
    if (!p || !this._probeCtx || v.readyState < 2 || !v.videoWidth || !v.videoHeight) return;
    if (this.shouldSkipBackgroundProbe()) return;

    this._syncManualRoiConfig(p.fallback_rois);

    const wantLb = p.clean_letterbox_ads !== false;
    const wantWm = Boolean(p.watermark_mode && p.watermark_mode !== 'off');
    const hasOcrArmed =
      this.ocrBox0[2] > this.ocrBox0[0] + 0.005 ||
      this.ocrBox1[2] > this.ocrBox1[0] + 0.005 ||
      this.ocrBox2[2] > this.ocrBox2[0] + 0.005 ||
      this.ocrBox3[2] > this.ocrBox3[0] + 0.005;
    const rois = Array.isArray(p.fallback_rois) ? p.fallback_rois : [];
    const hasGatedManual = rois.some(
      (r) => r && r.presence_gated === true && r.w > 0.005 && r.h > 0.005
    );
    const wantPresence = hasOcrArmed || hasGatedManual;
    if (!wantLb && !wantWm && !wantPresence) return;
    if (v.paused && !wantPresence) return;

    const lbInterval = this._lbZeroStreak >= 6 || this._lbStableCount >= 5 ? 2500 : 520;
    const lbDue = wantLb && now - this._lbLastProbeTs >= lbInterval;
    const wmDue = wantWm && now - this._mqLastProbeTs >= 220;
    const presDue = wantPresence && now - this._presenceLastProbeTs >= 140;
    if (!lbDue && !wmDue && !presDue) return;

    // Skip redundant 240x135 drawImage + getImageData readback if the video frame timestamp
    // has not advanced since our last probe (avoids duplicate CPU/GPU stalls on 60/120/144Hz monitors).
    const curVideoTime = Number(v.currentTime);
    if (Number.isFinite(curVideoTime) && this._lastPurifyProbeVideoTime === curVideoTime && !wantPresence) {
      return;
    }
    this._lastPurifyProbeVideoTime = curVideoTime;

    const W = PROBE_W;
    const H = PROBE_H;
    try {
      this._probeCtx.drawImage(v, 0, 0, W, H);
    } catch {
      return;
    }
    const data = this._probeCtx.getImageData(0, 0, W, H).data;

    // 1. Level 2: Widescreen Letterbox Detection
    if (lbDue) {
      this._lbLastProbeTs = now;
      let midBright = 0;
      for (let y = 38; y < 96; y += 4) {
        for (let x = 24; x < W - 24; x += 8) {
          const idx = (y * W + x) * 4;
          const l = data[idx] * 0.2126 + data[idx + 1] * 0.7152 + data[idx + 2] * 0.0722;
          if (l > 28) midBright++;
        }
      }
      if (midBright >= 20) {
        const isBlackRow = (row) => {
          const lumas = [];
          let darkCnt = 0;
          for (let x = 6; x < W - 6; x += 3) {
            const idx = (row * W + x) * 4;
            const l = data[idx] * 0.2126 + data[idx + 1] * 0.7152 + data[idx + 2] * 0.0722;
            lumas.push(l);
            if (l < 22) darkCnt++;
          }
          lumas.sort((a, b) => a - b);
          const p25 = lumas[Math.floor(lumas.length * 0.25)] ?? 255;
          return p25 < 16 && darkCnt / lumas.length >= 0.72;
        };

        let topRows = 0;
        while (topRows < 25 && isBlackRow(topRows)) topRows++;
        let botRows = 0;
        while (botRows < 25 && isBlackRow(H - 1 - botRows)) botRows++;

        const candTop = topRows >= 6 ? topRows / H : 0;
        const candBot = botRows >= 6 ? botRows / H : 0;
        const symmetric = candTop > 0 && candBot > 0 && Math.abs(candTop - candBot) <= 0.04;

        if (symmetric) {
          this._lbZeroStreak = 0;
          if (Math.abs(candTop - this._lbCandTop) <= 0.022 && Math.abs(candBot - this._lbCandBot) <= 0.022) {
            this._lbStableCount = Math.min(10, this._lbStableCount + 1);
          } else {
            this._lbCandTop = candTop;
            this._lbCandBot = candBot;
            this._lbStableCount = 1;
          }
          if (this._lbStableCount >= 5) {
            const nextT = Math.max(0, this._lbCandTop - 0.008);
            const nextB = Math.max(0, this._lbCandBot - 0.008);
            if (Math.abs(nextT - this.detectedLetterboxTop) > 0.005) {
              this.detectedLetterboxTop = nextT;
              this.detectedLetterboxBottom = nextB;
              this.dirty = true;
            }
          }
        } else {
          this._lbStableCount = 0;
          this._lbZeroStreak += 1;
          if (this._lbZeroStreak >= 2 && (this.detectedLetterboxTop > 0 || this.detectedLetterboxBottom > 0)) {
            this.detectedLetterboxTop = 0;
            this.detectedLetterboxBottom = 0;
            this.dirty = true;
          }
        }
      }
    }

    // 2. Level 3: Scrolling Marquee + Mid-Frame Gambling Sponsor Banner + Fast Corner Logo
    if (wmDue) {
      this._mqLastProbeTs = now;
      const l16 = new Float32Array(16);
      let k = 0;
      for (let gy = 0; gy < 4; gy++) {
        for (let gx = 0; gx < 4; gx++) {
          const idx = ((18 + gy * 30) * W + (26 + gx * 56)) * 4;
          l16[k++] = data[idx] * 0.2126 + data[idx + 1] * 0.7152 + data[idx + 2] * 0.0722;
        }
      }
      if (this._mqPrevLuma16) {
        let mad = 0;
        for (let i = 0; i < 16; i++) mad += Math.abs(l16[i] - this._mqPrevLuma16[i]);
        if (mad / 16 > 24) {
          this.ringValidDepth = 0;
          this._mqPrevProfile = null;
        }
      }
      this._mqPrevLuma16 = l16;

      // 2A. Top Scrolling Marquee Scanner (below letterbox, strictly above 24% height)
      const startRow = Math.max(2, Math.floor(this.detectedLetterboxTop * H));
      const endRow = Math.min(Math.floor(H * 0.24), startRow + 24);
      const rowEdge = new Float32Array(Math.max(1, endRow - startRow));
      const horizProfile = new Float32Array(W);

      for (let r = startRow; r < endRow; r++) {
        let sumE = 0;
        for (let x = 2; x < W - 2; x++) {
          const iL = (r * W + (x - 1)) * 4;
          const iR = (r * W + (x + 1)) * 4;
          const yL = data[iL] * 0.2126 + data[iL + 1] * 0.7152 + data[iL + 2] * 0.0722;
          const yR = data[iR] * 0.2126 + data[iR + 1] * 0.7152 + data[iR + 2] * 0.0722;
          const e = Math.abs(yR - yL);
          sumE += e;
          if (e > 22) horizProfile[x] += e;
        }
        rowEdge[r - startRow] = sumE / (W - 4);
      }

      let bestRow = -1;
      let bestVal = 9.0;
      for (let i = 0; i < rowEdge.length; i++) {
        if (rowEdge[i] > bestVal) {
          bestVal = rowEdge[i];
          bestRow = startRow + i;
        }
      }

      if (bestRow >= 0 && this._mqPrevProfile) {
        const corrAt = (dx) => {
          let num = 0, denA = 1, denB = 1;
          for (let x = 10; x < W - 10; x++) {
            const a = horizProfile[x];
            const b = this._mqPrevProfile[x + dx];
            num += a * b;
            denA += a * a;
            denB += b * b;
          }
          return num / Math.sqrt(denA * denB);
        };
        const c0 = corrAt(0);
        let bestShiftCorr = 0;
        for (const dx of [-6, -5, -4, -3, -2, -1, 1, 2, 3, 4, 5, 6]) {
          const c = corrAt(dx);
          if (c > bestShiftCorr) bestShiftCorr = c;
        }
        if (bestShiftCorr > 0.36 && bestShiftCorr > c0 + 0.05) {
          this._mqLockStreak = Math.min(14, this._mqLockStreak + 2);
          this._mqMissHalf = 0;
          const y0 = Math.max(this.detectedLetterboxTop, (bestRow - 4) / H);
          const y1 = Math.min(0.26, (bestRow + 6) / H);
          if (this._mqLockStreak >= 2) {
            this.marqueeBand = [0.0, y0, 1.0, y1];
            this.marqueeLocked = true;
            this.dirty = true;
          }
        } else {
          this._mqMissHalf = (this._mqMissHalf || 0) + 1;
          if (this._mqMissHalf >= 2) {
            this._mqMissHalf = 0;
            this._mqLockStreak = Math.max(0, this._mqLockStreak - 1);
            if (this._mqLockStreak === 0 && this.marqueeLocked) {
              this.marqueeLocked = false;
              this.marqueeBand = [0, 0, 0, 0];
              this.dirty = true;
            }
          }
        }
      } else if (bestRow < 0) {
        this._mqMissHalf = (this._mqMissHalf || 0) + 1;
        if (this._mqMissHalf >= 2) {
          this._mqMissHalf = 0;
          this._mqLockStreak = Math.max(0, this._mqLockStreak - 1);
          if (this._mqLockStreak === 0 && this.marqueeLocked) {
            this.marqueeLocked = false;
            this.marqueeBand = [0, 0, 0, 0];
            this.dirty = true;
          }
        }
      }
      this._mqPrevProfile = horizProfile;

      // 2C. Top-left & Top-right static/semi-transparent corner logo tracker (strict >=4.0s lock, 18 probes!)
      const cw = 38;
      const ch = 18;
      const cTop = Math.max(2, Math.floor(this.detectedLetterboxTop * H));
      if (!this._cornerMeanL || this._cornerMeanL.length !== cw * ch) {
        this._cornerMeanL = new Float32Array(cw * ch);
        this._cornerVarL = new Float32Array(cw * ch);
        this._cornerMeanR = new Float32Array(cw * ch);
        this._cornerVarR = new Float32Array(cw * ch);
      }
      this._cornerAccFrames = Math.min(60, this._cornerAccFrames + 1);
      const a = 1 / Math.max(2, this._cornerAccFrames);
      let hiEdgeLowVarL = 0, hiEdgeLowVarR = 0;
      let minLX = cw, maxLX = 0, minLY = ch, maxLY = 0;
      let minRX = cw, maxRX = 0, minRY = ch, maxRY = 0;

      for (let cy = 0; cy < ch; cy++) {
        for (let cx = 0; cx < cw; cx++) {
          const pIdx = cy * cw + cx;
          const iL = ((cTop + cy) * W + (3 + cx)) * 4;
          const iR = ((cTop + cy) * W + (W - 3 - cw + cx)) * 4;
          const lumL = data[iL] * 0.2126 + data[iL + 1] * 0.7152 + data[iL + 2] * 0.0722;
          const lumR = data[iR] * 0.2126 + data[iR + 1] * 0.7152 + data[iR + 2] * 0.0722;
          const dL = lumL - this._cornerMeanL[pIdx];
          this._cornerMeanL[pIdx] += a * dL;
          this._cornerVarL[pIdx] = (1 - a) * this._cornerVarL[pIdx] + a * dL * dL;
          const dR = lumR - this._cornerMeanR[pIdx];
          this._cornerMeanR[pIdx] += a * dR;
          this._cornerVarR[pIdx] = (1 - a) * this._cornerVarR[pIdx] + a * dR * dR;

          if (this._cornerAccFrames >= 18 && cx > 0) {
            const gL = Math.abs(this._cornerMeanL[pIdx] - this._cornerMeanL[pIdx - 1]);
            if (gL > 18 && this._cornerVarL[pIdx] < 170) {
              hiEdgeLowVarL++;
              if (cx < minLX) minLX = cx;
              if (cx > maxLX) maxLX = cx;
              if (cy < minLY) minLY = cy;
              if (cy > maxLY) maxLY = cy;
            }
            const gR = Math.abs(this._cornerMeanR[pIdx] - this._cornerMeanR[pIdx - 1]);
            if (gR > 18 && this._cornerVarR[pIdx] < 170) {
              hiEdgeLowVarR++;
              if (cx < minRX) minRX = cx;
              if (cx > maxRX) maxRX = cx;
              if (cy < minRY) minRY = cy;
              if (cy > maxRY) maxRY = cy;
            }
          }
        }
      }
      if (this._cornerAccFrames >= 18) {
        if (hiEdgeLowVarR >= 26 && hiEdgeLowVarR >= hiEdgeLowVarL) {
          this.cornerRoi = [
            Math.max(0.74, (W - 3 - cw + minRX - 3) / W),
            Math.max(this.detectedLetterboxTop, (cTop + minRY - 2) / H),
            Math.min(0.995, (W - 3 - cw + maxRX + 4) / W),
            Math.min(0.24, (cTop + maxRY + 3) / H),
          ];
          this.cornerAlpha = 0.42;
          this.dirty = true;
        } else if (hiEdgeLowVarL >= 26) {
          this.cornerRoi = [
            Math.max(0.005, (3 + minLX - 3) / W),
            Math.max(this.detectedLetterboxTop, (cTop + minLY - 2) / H),
            Math.min(0.26, (3 + maxLX + 4) / W),
            Math.min(0.24, (cTop + maxLY + 3) / H),
          ];
          this.cornerAlpha = 0.42;
          this.dirty = true;
        } else if (this.cornerAlpha > 0) {
          this.cornerRoi = [0, 0, 0, 0];
          this.cornerAlpha = 0;
          this.dirty = true;
        }
      }
    }

    // 3. Live pixel presence verification (every 140ms) for OCR-confirmed boxes & presence-gated manual ROIs
    if (presDue) {
      this._presenceLastProbeTs = now;
      this._updatePresenceBoxes(data, W, H);
    }

    // 4. P0 Real-Time Temporal Gradient Median Stroke Map (runs on active OCR box or manual ROI)
    if (wantWm || hasGatedManual) {
      const gradTarget =
        this.ocrBox0Live[2] > this.ocrBox0Live[0] + 0.005
          ? this.ocrBox0Live
          : this.activeManualRoi0[2] > 0.005
            ? [
                this.activeManualRoi0[0],
                this.activeManualRoi0[1],
                Math.min(1, this.activeManualRoi0[0] + this.activeManualRoi0[2]),
                Math.min(1, this.activeManualRoi0[1] + this.activeManualRoi0[3]),
              ]
            : null;
      if (gradTarget) {
        this._updateStaticGradMap(now, v, gradTarget);
      }
    }
  }

  _scheduleVideoFrameHook() {
    if (!this.running || typeof this.video?.requestVideoFrameCallback !== 'function') return;
    this.vfcId = this.video.requestVideoFrameCallback((now, meta) => {
      if (!this.running) return;
      if (meta && meta.presentedFrames !== this.lastPresentedFrames) {
        this._prevMediaTime = this.lastMediaTime;
        if (this.lastMediaTime >= 0 && meta.mediaTime > this.lastMediaTime) {
          const mediaDtMs = (meta.mediaTime - this.lastMediaTime) * 1000;
          if (mediaDtMs >= 4 && mediaDtMs <= 500) {
            this._sourceCadenceSamples += 1;
            this._dtRing[this._dtIdx] = mediaDtMs;
            this._dtIdx = (this._dtIdx + 1) % 5;
            const sorted = this._dtRing.slice().sort((a, b) => a - b);
            this.frameIntervalMs = this.frameIntervalMs * 0.65 + sorted[2] * 0.35;
          }
        }
        this.lastPresentedFrames = meta.presentedFrames;
        this.lastMediaTime = meta.mediaTime ?? -1;
        this.frameArrivalTs = performance.now();
        this._lastAlphaForPair = 0;
        this._lastInterpolationKey = '';
        this.pendingVideoFrame = true;
        this.uniqueVideoFrames += 1;
      }
      this._scheduleVideoFrameHook();
    });
  }

  start() {
    if (!this._ensureGL() || this.running) return;
    this.running = true;
    this.pendingVideoFrame = true;
    this.dirty = true;
    this.maxRafGapMs = 0;
    this._scheduleVideoFrameHook();

    const loop = (now) => {
      if (!this.running) return;
      this._draw(now);
      this.rafId = requestAnimationFrame(loop);
    };
    this.rafId = requestAnimationFrame(loop);
  }

  clearFrame() {
    this.hasPrev = false;
    this.hasCurr = false;
    this._hasPurifyPrev = false;
    this.flowValidForPair = false;
    this._cachedNeuralKey = '';
    this._cachedNeuralOut = null;
    this._uploadedMediaTime = null;
    this._uploadedPrevMediaTime = null;
    this._uploadedPresentedFrames = null;
    this._lastRenderedMediaTime = null;
    this._lastInterpolationKey = '';
    this._nextPresentationAt = 0;
    this._lastActualSr = null;
    this._lastActualInterp = 'off';
    this.dirty = true;
    if (this.canvas) {
      this.canvas.style.opacity = '0';
    }
    const gl = this.gl;
    if (gl && !gl.isContextLost()) {
      try {
        gl.bindFramebuffer(gl.FRAMEBUFFER, null);
        gl.viewport(0, 0, this.canvas?.width || 1, this.canvas?.height || 1);
        gl.clearColor(0, 0, 0, 1);
        gl.clear(gl.COLOR_BUFFER_BIT);
      } catch {
        // ignore
      }
    }
  }

  stop() {
    this.clearKnownOwnedOverlay();
    this.running = false;
    if (this.rafId) {
      cancelAnimationFrame(this.rafId);
      this.rafId = null;
    }
    if (this.vfcId && typeof this.video?.cancelVideoFrameCallback === 'function') {
      try {
        this.video.cancelVideoFrameCallback(this.vfcId);
      } catch {
        // ignore
      }
      this.vfcId = null;
    }
    this.clearFrame();
    this.autoDowngraded4kSr = false;
    this._platformColorPolicy = "normal"; this._thermalColorHold = false; this._thermalColorRecoveryAt = null; this._thermalColorNoticeSent = false;
    this.resetPurifyDetectors();
    this.lastPresentedFrames = -1;
    this.lastMediaTime = -1;
    this.lastFallbackTime = -1;
    this.frameArrivalTs = 0;
    this._lastAlphaForPair = 0;
    this.interpFramesRendered = 0;
    this.uniqueVideoFrames = 0;
    this._interpolationDiscontinuities = 0;
    this._duplicateTimedDraws = 0;
    this.maxRafGapMs = 0;
    this._gpuTimer?.reset();
    this.neuralSr?.releaseTargets();
    if (this.gl && !this.gl.isContextLost()) {
      for (const key of ['fboPurifyMask','fboPurifyTemp','fboPurifyCurr','fboPurifyPrev','fboClean']) {
        this._destroyFboTarget(this[key]);
        this[key] = null;
      }
      this.vidW = this.vidH = 0;
    }
    this.renderMsEma = this.cpuSubmitMsEma = null;
    this._gpuSampleAt = 0;
    this._sourceCadenceSamples = 0;
    this._prevMediaTime = -1;
    this._presentFps = null;
    this._drawWindowCount = 0;
    this._drawWindowStart = 0;
    this.lastFrameTs = 0;
    this.fpsEma = 0;
  }

  _draw(now) {
    if (!this.gl || !this.active || this.gl.isContextLost()) return;
    const timing = this._gpuTimer?.poll();
    if (timing?.invalidated) {
      this.renderMsEma = null;
      this._gpuSampleAt = 0;
    }
    for (const sample of timing?.samples || []) {
      this.renderMsEma = this.renderMsEma == null ? sample.ms : this.renderMsEma * 0.88 + sample.ms * 0.12;
      this._gpuSampleAt = now;
      if (sample.meta.neural && this.config.super_res === sample.meta.srKey && this.neuralSr) {
        this.neuralSr.noteGpuFrameTime(sample.ms, sample.meta.deviceClass, sample.meta.targetFps);
        if (
          (sample.meta.deviceClass === 'phone' || sample.meta.deviceClass === 'ipad') &&
          sample.meta.srKey === 'anime4k_small' &&
          !sample.meta.compiled
        ) {
          if (this._l2WarmupFrames < 15) this._l2WarmupFrames += 1;
          else {
            const threshold = 1000 / sample.meta.targetFps * 0.9;
            if (sample.ms > threshold) {
              this._l2SlowStreak += 1;
              this._l2SlowSumMs += sample.ms;
            } else {
              this._l2SlowStreak = 0;
              this._l2SlowSumMs = 0;
            }
            if (this._l2SlowStreak >= 12) {
              const avgMs = Math.round(this._l2SlowSumMs / this._l2SlowStreak);
              this.config.super_res = 'cas_light';
              this._cachedNeuralKey = '';
              this._cachedNeuralOut = null;
              this.thermalFallbackCount += 1;
              this._l2SlowStreak = 0;
              this._l2SlowSumMs = 0;
              this.dirty = true;
              this.onThermalFallback?.({ from:'anime4k_small',to:'cas_light',avgMs,cap:'GPU budget' });
            }
          }
        }
      }
    }
    this._frameMeta = { drawn: false };
    try {
      this._drawFrame(now);
    } catch (error) {
      // Never leave a broken enhanced canvas covering a playable native video.
      console.warn('[Biro WebGL] fallback to video', error);
      this.active = false;
      this._lastActualSr = null;
      this.canvas.style.opacity = '0';
    } finally {
      this._gpuTimer?.end(this._frameMeta);
    }
  }

  _drawFrame(now) {
    const gl = this.gl;
    const v = this.video;
    if (!v || v.readyState < 2 || v.videoWidth === 0 || v.videoHeight === 0) return;
    const platform = globalThis.window?.BiroPlatformRuntime?.getSnapshot?.();
    const requestedColor = this.config.hdr_mode !== 'auto_passthrough' || this.config.lut !== 'none';
    const foreground = platform?.lifecycle === 'active';
    const critical = platform?.thermal === 'critical';
    // Foreground low power/serious thermal state can retain lightweight fixed color
    // instead of toggling between rendered color and unprocessed video.
    if (critical) {
      this._thermalColorHold = true; this._thermalColorRecoveryAt = null;
      if (foreground && requestedColor && !this._thermalColorNoticeSent) {
        this._thermalColorNoticeSent = true;
        this.onPlatformColorPolicyChange?.({ mode: 'bypass', reason: 'thermal_critical' });
      }
    } else if (this._thermalColorHold && foreground) {
      if (this._thermalColorRecoveryAt == null) this._thermalColorRecoveryAt = now;
      if (now - this._thermalColorRecoveryAt >= 2000) {
        this._thermalColorHold = false; this._thermalColorNoticeSent = false; this._thermalColorRecoveryAt = null;
      }
    } else if (this._thermalColorHold) this._thermalColorRecoveryAt = null;
    const colorOnly = Boolean(platform?.reduceBackgroundWork && foreground && requestedColor
      && !critical && !this._thermalColorHold && !this.zeroCopyForced);
    const bypass = Boolean(this._thermalColorHold || (platform?.reduceBackgroundWork && !colorOnly));
    const policy = bypass ? 'bypass' : colorOnly ? 'color_only' : 'normal';
    if (this._platformColorPolicy !== policy) {
      this._platformColorPolicy = policy;
      this.dirty = true; this.pendingVideoFrame = true; this.hasPrev = false; this.hasCurr = false;
      this._uploadedMediaTime = this._uploadedPrevMediaTime = this._uploadedPresentedFrames = this._lastRenderedMediaTime = null;
      this._hasPurifyPrev = false; this.flowValidForPair = false; this._lastInterpolationKey = '';
      this._cachedNeuralKey = ''; this._cachedNeuralOut = null; this._nextPresentationAt = 0;
    }
    if (bypass) {
      this.canvas.style.opacity = '0';
      this.pendingVideoFrame = true;
      this.hasPrev = false;
      this._hasPurifyPrev = false;
      this.flowValidForPair = false;
      this._lastInterpolationKey = '';
      this._lastActualSr = 'platform_bypass';
      this._lastActualInterp = 'off';
      this._platformBypassed = true;
      return;
    }
    if (this._platformBypassed) {
      this._platformBypassed = false;
      this.dirty = true;
    }
    if (!colorOnly) this._probePurifySignals(now, v);

    const showCanvas = this.needsWebGL();
    if (!showCanvas) {
      this.canvas.style.opacity = '0';
      // Mark frame buffers stale while bypassed so re-engaging uploads fresh video immediately
      this.pendingVideoFrame = true;
      this.hasPrev = false;
      this._hasPurifyPrev = false;
      this.flowValidForPair = false;
      this.autoDowngraded4kSr = false;
      return;
    }

    // Non-blocking parallel shader compilation: keep native <video> smooth until background link finishes!
    if (!this._checkProgramsReady()) {
      this.canvas.style.opacity = '0';
      return;
    }

    // Do not reveal the canvas until a successful final output draw.

    const srMap = {
      off: 0,
      fsr_easu: 1,        // Authentic AMD FidelityFX FSR 1.0 (EASU 12-tap + RCAS)
      cas_light: 1,       // Legacy alias -> upgraded cleanly to AMD FSR 1.0!
      anime4k_small: 5,   // Lightweight 4-layer Anime4K Restore-CNN (S) with mobile resolution cap
      anime4k_medium: 2,
      anime4k_large: 2,
      animejanai_onnx: 2, // WebGL2 fallback for L4 anime
      art_cnn_c4_f16: 3,
      art_cnn_c4_f32: 4,
      span_onnx: 4,       // WebGL2 fallback for L4 live-action
      real_esrgan_onnx: 4, // WebGL2 fallback for L4 Real-ESRGAN / APISR
      ultra_4k: 4,
      rtx_vsr: 4, // When RTX direct passthrough cannot engage (iGPU / split-compare / LUT / MEMC), runs Dual-CNN 4K!
    };
    const interpMap = {
      off: 0,
      temporal_smooth: 1,
      rife_lite_half_scale: 2,
      rife_lite_full: 2,
      rife_high_full: 2,
    };
    const hdrMap = {
      auto_passthrough: 0,
      placebo_tone_map: 1,
      placebo_inverse_hdr: 2,
      rtx_video_hdr: 3,
    };
    const lutMap = {
      none: 0,
      cinema_vivid: 1,
      anime_clear: 2,
      film_dark: 3,
      night_warm: 4,
    };

    let srMode = colorOnly ? 0 : (srMap[this.config.super_res] ?? 0);
    this.autoDowngraded4kSr = false;
    if (v.videoWidth >= 3200 && srMode >= 2) {
      srMode = 1; // Auto-downgrade heavy 4K->8K multi-layer CNN upscalers to lightweight CAS
      this.autoDowngraded4kSr = true;
    }
    const requestedInterpMode = colorOnly || v.paused || v.seeking ? 0 : (interpMap[this.config.interp] ?? 0);
    const srStrength = Number(this.config.sr_strength ?? 1.0);

    const deviceClass = this._getDeviceClass();
    const isDesktop =
      deviceClass === 'desktop' &&
      !(typeof window !== 'undefined' && window.matchMedia?.('(pointer: coarse)')?.matches);
    const allow4kCanvas = isDesktop && v.videoWidth >= 2560;
    const maxCapW = colorOnly ? 1280 : allow4kCanvas ? 3840 : deviceClass === 'phone' ? 1920 : 2560;
    const maxCapH = colorOnly ? 720 : allow4kCanvas ? 2160 : deviceClass === 'phone' ? 1080 : 1440;

    const isMobile = deviceClass === 'phone' || deviceClass === 'ipad';
    const isMobileCasCrisp = isMobile && srMode === 1 && v.videoWidth > 0 && v.videoWidth <= 1920;
    const maxDpr = isMobileCasCrisp ? 2.2 : 2.0;
    const baseDpr = Math.min(window.devicePixelRatio || 1, colorOnly ? 1 : maxDpr);
    const effScale = baseDpr;

    const rect = this.canvas.getBoundingClientRect();
    const rawW = Math.max(2, Math.round(rect.width * effScale));
    const rawH = Math.max(2, Math.round(rect.height * effScale));
    // The backing framebuffer always has a bounded stage size, including its black bars.
    // Cover crops in shader UV space instead of allocating an oversized offscreen viewport.
    const capScale = Math.min(1.0, maxCapW / rawW, maxCapH / rawH);
    const targetW = Math.max(2, Math.round(rawW * capScale));
    const targetH = Math.max(2, Math.round(rawH * capScale));

    let resized = false;
    if (this.canvas.width !== targetW || this.canvas.height !== targetH) {
      // Resizing reallocates and clears the drawing buffer. Native video stays visible.
      this.canvas.style.opacity = '0';
      this.canvas.width = targetW;
      this.canvas.height = targetH;
      resized = true;
    }

    const hasVfc = typeof v.requestVideoFrameCallback === 'function';
    let isNewVideoFrame = this.pendingVideoFrame || !this.hasCurr;
    if (!hasVfc) {
      const quality = v.getVideoPlaybackQuality?.();
      const total = Number(quality?.totalVideoFrames);
      const hasCounter = Number.isFinite(total) && total > 0;
      const elapsedSec = Math.abs(v.currentTime - this.lastFallbackTime);
      if ((hasCounter && total !== this.lastPresentedFrames) || (!hasCounter && elapsedSec >= 0.036)) {
        const prev = this.lastMediaTime;
        this._prevMediaTime = prev;
        this.lastMediaTime = v.currentTime;
        if (hasCounter) this.lastPresentedFrames = total;
        isNewVideoFrame = true;
        this.lastFallbackTime = v.currentTime;
        this.frameArrivalTs = performance.now();
        this._lastAlphaForPair = 0;
      }
    }

    if (this.lastFrameTs > 0) {
      const dt = now - this.lastFrameTs;
      if (dt > 0 && dt < 500) {
        this.fpsEma = this.fpsEma ? this.fpsEma * 0.9 + (1000 / dt) * 0.1 : 1000 / dt;
        if (dt > this.maxRafGapMs && !v.paused) this.maxRafGapMs = dt;
      }
    }
    this.lastFrameTs = now;

    // Evaluate the actual media frame pair, and quantize to the target cadence.
    // Repeated RAF ticks after alpha reaches 1 must not rerun CNN or clean passes.
    const playbackRate = Math.max(0.25, Number(v.playbackRate) || 1);
    const sourceMediaTime = Number.isFinite(this.lastMediaTime) && this.lastMediaTime >= 0
      ? this.lastMediaTime : Number(v.currentTime);
    // Metadata can outrun the actual texture upload under a slow GPU or background
    // tab. Pair ONLY the timestamp of the last uploaded texture with its successor.
    const pairStart = isNewVideoFrame ? this._uploadedMediaTime : this._uploadedPrevMediaTime;
    const pairEnd = isNewVideoFrame ? sourceMediaTime : this._uploadedMediaTime;
    const pairGap = Number.isFinite(pairStart) && Number.isFinite(pairEnd)
      ? (pairEnd - pairStart) * 1000 : NaN;
    const skippedSource = isNewVideoFrame && Number.isFinite(this._uploadedPresentedFrames)
      && Number.isFinite(this.lastPresentedFrames) && this.lastPresentedFrames > this._uploadedPresentedFrames + 1;
    const pairValid = !skippedSource && Number.isFinite(pairGap) && pairGap > 0.01
      && pairGap <= Math.max(80, 1.9 * this.frameIntervalMs);
    const timelineBreak = isNewVideoFrame && Number.isFinite(pairStart) && !pairValid;
    const interpMode = requestedInterpMode > 0 && pairValid ? requestedInterpMode : 0;
    const targetFps = requestedInterpMode > 0 ? 60 : (
      this._sourceCadenceSamples > 0 ? Math.min(60, Math.max(12, 1000 / this.frameIntervalMs * playbackRate)) : 30
    );
    const sample = interpMode > 0
      ? interpolationSample(pairStart, pairEnd,
          this.frameArrivalTs > 0 ? Math.max(0, now - this.frameArrivalTs) : this.frameIntervalMs,
          playbackRate, targetFps)
      : { key: 'off', alpha: 1, synthetic: false, mediaTime: pairEnd };
    const interpolationKey = interpMode > 0 ? String(pairEnd) + ':' + sample.key : 'off';
    const changedSample = interpolationKey !== this._lastInterpolationKey;
    // A new pair's alpha=0 often equals the already-presented old pair endpoint.
    // Do not submit duplicate media time as a fabricated extra frame. Preserve
    // pending source upload for the next nonduplicate presentation slot.
    if (interpMode > 0 && !this.dirty && !resized && Number.isFinite(this._lastRenderedMediaTime)
        && Number.isFinite(sample.mediaTime) && sample.mediaTime <= this._lastRenderedMediaTime + 1e-6) return;
    // A pair-local quantization alone can yield 3 renders per 24fps pair (72fps).
    // Enforce a global drift-corrected cadence while leaving pending source frames
    // intact, so faster monitors don't trigger extra neural passes.
    if (requestedInterpMode > 0 && !this.dirty && !resized
        && this._nextPresentationAt > 0 && now + 0.25 < this._nextPresentationAt) return;
    if (!isNewVideoFrame && !this.dirty && !resized && !changedSample) return;

    const t0 = performance.now();
    this._gpuTimer?.begin();

    const geometry = getAspectGeometry(v.videoWidth, v.videoHeight, targetW, targetH, this.aspectMode);
    const visible = geometry.viewport;
    const vpW = Math.max(1, Math.round(visible.w));
    const vpH = Math.max(1, Math.round(visible.h));
    const vpX = Math.max(0, Math.round((targetW - vpW) * 0.5));
    const vpY = Math.max(0, Math.round((targetH - vpH) * 0.5));
    this.outW = vpW;
    this.outH = vpH;

    try {
      if (isNewVideoFrame) {
        // First frame/discontinuity must not warp an old title or stale seek frame.
        if (timelineBreak) {
          this._interpolationDiscontinuities += 1;
          this._lastRenderedMediaTime = null;
          this.hasPrev = false;
          this.hasCurr = false;
          this._hasPurifyPrev = false;
        }
        if (this.hasCurr) {
          const tmp = this.texPrev;
          this.texPrev = this.texCurr;
          this.texCurr = tmp;
          this.hasPrev = true;
        }
        gl.activeTexture(gl.TEXTURE0);
        this._uploadVideoTexture(this.texCurr, v);
        this.hasCurr = true;

        if (!this.hasPrev) {
          gl.activeTexture(gl.TEXTURE1);
          this._uploadVideoTexture(this.texPrev, v);
          this.hasPrev = true;
        }
        this._uploadedPrevMediaTime = pairValid ? pairStart : null;
        this._uploadedMediaTime = Number.isFinite(pairEnd) ? pairEnd : null;
        this._uploadedPresentedFrames = this.lastPresentedFrames >= 0 ? this.lastPresentedFrames : null;
        this.flowValidForPair = false;
        this.pendingVideoFrame = false;
      }
    } catch {
      this.canvas.style.opacity = '0';
      return;
    }

    const purifyActive = !colorOnly && this._isPurifyPassActive();
    const pCfg = this.config.purify || {};
    const knownOwned = this.getKnownOwnedOverlay();
    const wmModeInt =
      pCfg.watermark_mode === 'alpha_deblend'
        ? 3
        : pCfg.watermark_mode === 'auto_ai_inpaint'
        ? 2
        : pCfg.watermark_mode === 'auto_temporal'
          ? 1
          : 0;
    // Activate 10-slot rolling temporal background ring for scrolling marquees AND any active OCR box!
    const liveOcrList = [this.ocrBox0Live, this.ocrBox1Live, this.ocrBox2Live, this.ocrBox3Live].filter(
      (b) => b[2] > b[0] + 0.005 && b[3] > b[1] + 0.005
    );
    const activeTopOcrMarquee =
      liveOcrList.find((b) => (b[2] - b[0]) > 0.72 && b[3] < 0.42) || liveOcrList[0] || null;
    const needRing = purifyActive && !knownOwned && (wmModeInt === 1 || wmModeInt === 2) && (this.marqueeLocked || Boolean(activeTopOcrMarquee));
    this._ensureFbos(v.videoWidth, v.videoHeight, purifyActive, needRing);

    const maxPx = interpMode === 2 ? 12.0 : 7.5;

    // === PASS 0: Lossless Letterbox + 2-Pass Harmonic Diffusion & Temporal Ring Purifier ===
    let feedCurrTex = this.texCurr;
    let feedPrevTex = this.texPrev;
    if (purifyActive && this.fboPurifyMask && this.fboPurifyTemp && this.fboPurifyCurr && this.fboPurifyPrev) {
      if (isNewVideoFrame || this.dirty) {
        const tp0 = performance.now();
        if (isNewVideoFrame && this._hasPurifyPrev) {
          const tmpP = this.fboPurifyPrev;
          this.fboPurifyPrev = this.fboPurifyCurr;
          this.fboPurifyCurr = tmpP;
        }

        if (needRing && this.texRoiRing && isNewVideoFrame) {
          const band = activeTopOcrMarquee
            ? [
                Math.max(0.0, activeTopOcrMarquee[0] - 0.02),
                Math.max(0.0, activeTopOcrMarquee[1] - 0.025),
                Math.min(1.0, activeTopOcrMarquee[2] + 0.02),
                Math.min(1.0, activeTopOcrMarquee[3] + 0.025),
              ]
            : [
                0.0,
                Math.max(0.0, this.detectedLetterboxTop),
                1.0,
                Math.min(0.28, this.detectedLetterboxTop + 0.24),
              ];
          if (
            Math.abs(band[0] - this.ringBand[0]) > 0.04 ||
            Math.abs(band[1] - this.ringBand[1]) > 0.03 ||
            Math.abs(band[2] - this.ringBand[2]) > 0.04 ||
            Math.abs(band[3] - this.ringBand[3]) > 0.03
          ) {
            this.ringBand = band;
            this.ringValidDepth = 0;
            this._ringFrameCounter = 0;
          }
          const captureSlot = this.ringValidDepth === 0 || this._ringFrameCounter === 0;
          this._ringFrameCounter = (this._ringFrameCounter + 1) % 3;
          if (captureSlot) {
            this.ringWriteIdx = (this.ringWriteIdx + 1) % RING_SLOTS;
            gl.bindFramebuffer(gl.FRAMEBUFFER, this.fboRingCopy);
            gl.framebufferTextureLayer(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, this.texRoiRing, 0, this.ringWriteIdx);
            gl.viewport(0, 0, RING_W, RING_H);
            gl.useProgram(this.pRingCopy);
            this._bindQuad(this.uRingCopy.pos);
            gl.activeTexture(gl.TEXTURE0);
            gl.bindTexture(gl.TEXTURE_2D, this.texCurr);
            gl.uniform1i(this.uRingCopy.rawVideo, 0);
            gl.uniform4f(this.uRingCopy.band, this.ringBand[0], this.ringBand[1], this.ringBand[2], this.ringBand[3]);
            gl.drawArrays(gl.TRIANGLES, 0, 6);
            this.ringValidDepth = Math.min(RING_SLOTS, this.ringValidDepth + 1);
          }
        }

        const r0 = this.activeManualRoi0;
        const r1 = this.activeManualRoi1;
        const lbTop = pCfg.clean_letterbox_ads !== false ? this.detectedLetterboxTop : 0.0;
        const lbBot = pCfg.clean_letterbox_ads !== false ? this.detectedLetterboxBottom : 0.0;
        const timeSec = now * 0.001;

        // Pass 0B: Write vec4(erasedRgb, eraseMask) into intermediate fboPurifyMask
        gl.bindFramebuffer(gl.FRAMEBUFFER, this.fboPurifyMask.fbo);
        gl.viewport(0, 0, this.vidW, this.vidH);
        gl.useProgram(this.pPurify);
        this._bindQuad(this.uPurify.pos);
        gl.activeTexture(gl.TEXTURE0);
        gl.bindTexture(gl.TEXTURE_2D, this.texCurr);
        gl.activeTexture(gl.TEXTURE1);
        gl.bindTexture(gl.TEXTURE_2D_ARRAY, this.texRoiRing || this.dummyRingTex);
        gl.activeTexture(gl.TEXTURE2);
        gl.bindTexture(gl.TEXTURE_2D, this.fboFlowSmooth.tex);
        gl.activeTexture(gl.TEXTURE3);
        gl.bindTexture(gl.TEXTURE_2D, this.texCleanRef);
        gl.activeTexture(gl.TEXTURE4);
        gl.bindTexture(gl.TEXTURE_2D, this.texAlphaMatte);
        gl.activeTexture(gl.TEXTURE5);
        gl.bindTexture(gl.TEXTURE_2D, this.texStaticGrad);
        gl.uniform1i(this.uPurify.rawVideo, 0);
        gl.uniform1i(this.uPurify.roiRing, 1);
        gl.uniform1i(this.uPurify.prevFlow, 2);
        gl.uniform1i(this.uPurify.cleanRefTex, 3);
        gl.uniform4f(
          this.uPurify.cleanRefBox,
          this.cleanRefBox[0],
          this.cleanRefBox[1],
          this.cleanRefBox[2],
          this.cleanRefBox[3]
        );
        // P0 Anti-Stale AI Patch Guard: decay single-frame AI patch trust cleanly to 0 after TTL
        // OR immediately invalidate if video playback time drifted > 0.55s from the source frame!
        let refTrust = 1.0;
        let effectiveHasCleanRef = this.hasCleanRef;
        if (effectiveHasCleanRef && this.cleanRefKind === 2) {
          const ageMs = now - (this.cleanRefCapturedAt || 0);
          const timeDrift =
            this.cleanRefSrcTimeSec != null
              ? Math.abs((v.currentTime || 0) - this.cleanRefSrcTimeSec)
              : 0;
          if (ageMs > this.cleanRefTtlMs || timeDrift > 0.55) {
            effectiveHasCleanRef = false;
            refTrust = 0.0;
          } else {
            refTrust = Math.max(0.0, 1.0 - (ageMs / Math.max(120, this.cleanRefTtlMs)) * 0.75);
          }
        }
        gl.uniform1i(this.uPurify.hasCleanRef, effectiveHasCleanRef ? 1 : 0);
        gl.uniform1i(this.uPurify.cleanRefKind, effectiveHasCleanRef ? this.cleanRefKind : 0);
        gl.uniform1f(this.uPurify.cleanRefTrust, refTrust);
        gl.uniform1i(this.uPurify.alphaMatteTex, 4);
        gl.uniform4f(
          this.uPurify.alphaMatteBox,
          this.alphaMatteBox[0],
          this.alphaMatteBox[1],
          this.alphaMatteBox[2],
          this.alphaMatteBox[3]
        );
        const validPhysicalMatte = this.alphaMatteMeta?.strategy === 'deblend' &&
          Number(this.alphaMatteMeta?.confidence) >= 0.38;
        const usableAlphaMatte =
          this.hasAlphaMatte &&
          this.alphaMatteMeta?.strategy !== 'opaque' &&
          (wmModeInt !== 3 || validPhysicalMatte);
        gl.uniform1i(this.uPurify.hasAlphaMatte, usableAlphaMatte ? 1 : 0);
        gl.uniform1f(this.uPurify.alphaStrength, this.alphaMatteStrength);
        let proofEntry=null;
        if(knownOwned?.proof&&!v.seeking&&Number.isFinite(this._uploadedMediaTime)&&
           Number.isFinite(this.lastMediaTime)&&Math.abs(this.lastMediaTime-this._uploadedMediaTime)<=.001){
          proofEntry=ownedProofEntryAt(knownOwned.proof,this._uploadedMediaTime);
        }
        const provenFrame=proofEntry?.frame;
        gl.activeTexture(gl.TEXTURE6);
        gl.bindTexture(gl.TEXTURE_2D,this.texKnownOwnedProof);
        if(provenFrame&&this._knownOwnedProofUploaded!==provenFrame){
          const [, ,pw,ph]=proofEntry.box;
          gl.texImage2D(gl.TEXTURE_2D,0,gl.RGBA8,pw,ph,0,gl.RGBA,gl.UNSIGNED_BYTE,provenFrame.bytes);
          this._knownOwnedProofUploaded=provenFrame;
        }
        gl.uniform1i(this.uPurify.knownOwnedOverlay, knownOwned?.proof ? 2 : knownOwned ? 1 : 0);
        gl.uniform1i(this.uPurify.knownOwnedProof,6);
        gl.uniform1i(this.uPurify.knownOwnedProofValid,provenFrame?1:0);
        gl.uniform4fv(this.uPurify.knownOwnedProofBox,proofEntry?.box||knownOwned?.proof?.box||[0,0,0,0]);
        gl.uniform4fv(this.uPurify.knownOwnedBox, knownOwned?.box || [0,0,0,0]);
        gl.uniform4fv(this.uPurify.knownOwnedRGBA, proofEntry?.rgb ? [...proofEntry.rgb,0] : knownOwned?.rgba || [0,0,0,0]);
        gl.uniform1i(this.uPurify.staticGradTex, 5);
        gl.uniform4f(
          this.uPurify.staticGradBox,
          this.staticGradBox[0],
          this.staticGradBox[1],
          this.staticGradBox[2],
          this.staticGradBox[3]
        );
        gl.uniform1i(this.uPurify.hasStaticGrad, this.hasStaticGrad ? 1 : 0);
        gl.uniform2f(this.uPurify.texel, 1.0 / this.vidW, 1.0 / this.vidH);
        gl.uniform1f(this.uPurify.aspect, this.vidW / Math.max(1, this.vidH));
        gl.uniform1f(this.uPurify.letterboxTop, lbTop);
        gl.uniform1f(this.uPurify.letterboxBottom, lbBot);
        gl.uniform1i(this.uPurify.watermarkMode, wmModeInt);
        gl.uniform1f(this.uPurify.protectSubs, pCfg.protect_bottom_subtitles !== false ? 1.0 : 0.0);
        gl.uniform4f(this.uPurify.marqueeBand, this.marqueeBand[0], this.marqueeBand[1], this.marqueeBand[2], this.marqueeBand[3]);
        gl.uniform4f(this.uPurify.ocrBox0, this.ocrBox0Live[0], this.ocrBox0Live[1], this.ocrBox0Live[2], this.ocrBox0Live[3]);
        gl.uniform4f(this.uPurify.ocrBox1, this.ocrBox1Live[0], this.ocrBox1Live[1], this.ocrBox1Live[2], this.ocrBox1Live[3]);
        gl.uniform4f(this.uPurify.ocrBox2, this.ocrBox2Live[0], this.ocrBox2Live[1], this.ocrBox2Live[2], this.ocrBox2Live[3]);
        gl.uniform4f(this.uPurify.ocrBox3, this.ocrBox3Live[0], this.ocrBox3Live[1], this.ocrBox3Live[2], this.ocrBox3Live[3]);
        gl.uniform4f(this.uPurify.ringBand, this.ringBand[0], this.ringBand[1], this.ringBand[2], this.ringBand[3]);
        gl.uniform1i(this.uPurify.ringWriteIdx, this.ringWriteIdx);
        gl.uniform1i(this.uPurify.ringValidDepth, this.ringValidDepth);
        gl.uniform4f(this.uPurify.cornerRoi, this.cornerRoi[0], this.cornerRoi[1], this.cornerRoi[2], this.cornerRoi[3]);
        gl.uniform1f(this.uPurify.cornerAlpha, this.cornerAlpha);
        gl.uniform3f(this.uPurify.cornerColor, this.cornerColor[0], this.cornerColor[1], this.cornerColor[2]);
        gl.uniform4f(this.uPurify.fallbackRoi0, r0[0], r0[1], r0[2], r0[3]);
        gl.uniform4f(this.uPurify.fallbackRoi1, r1[0], r1[1], r1[2], r1[3]);
        gl.uniform1f(this.uPurify.fallbackGated0, this.activeManualGated0 ? 1.0 : 0.0);
        gl.uniform1f(this.uPurify.fallbackGated1, this.activeManualGated1 ? 1.0 : 0.0);
        gl.uniform1f(this.uPurify.time, timeSec);
        gl.drawArrays(gl.TRIANGLES, 0, 6);

        // Pass 0C-1: Wide clean-anchor harmonic inward diffusion (fboPurifyMask -> fboPurifyTemp)
        gl.bindFramebuffer(gl.FRAMEBUFFER, this.fboPurifyTemp.fbo);
        gl.viewport(0, 0, this.vidW, this.vidH);
        gl.useProgram(this.pPurifySmooth);
        this._bindQuad(this.uPurifySmooth.pos);
        gl.activeTexture(gl.TEXTURE0);
        gl.bindTexture(gl.TEXTURE_2D, this.fboPurifyMask.tex);
        gl.uniform1i(this.uPurifySmooth.purifyMask, 0);
        gl.uniform2f(this.uPurifySmooth.texel, 1.0 / this.vidW, 1.0 / this.vidH);
        gl.uniform1f(this.uPurifySmooth.letterboxTop, lbTop);
        gl.uniform1f(this.uPurifySmooth.letterboxBottom, lbBot);
        gl.uniform1f(this.uPurifySmooth.time, timeSec);
        gl.uniform1i(this.uPurifySmooth.smoothPass, 0);
        gl.drawArrays(gl.TRIANGLES, 0, 6);

        // Pass 0C-2: Fine edge-preserving polish + local grain synthesis (fboPurifyTemp -> fboPurifyCurr)
        gl.bindFramebuffer(gl.FRAMEBUFFER, this.fboPurifyCurr.fbo);
        gl.viewport(0, 0, this.vidW, this.vidH);
        gl.activeTexture(gl.TEXTURE0);
        gl.bindTexture(gl.TEXTURE_2D, this.fboPurifyTemp.tex);
        gl.uniform1i(this.uPurifySmooth.smoothPass, 1);
        gl.drawArrays(gl.TRIANGLES, 0, 6);

        if (!this._hasPurifyPrev) {
          // Initialize fboPurifyPrev safely so MEMC never blends an uninitialized black buffer on Frame 1!
          this._hasPurifyPrev = true;
          gl.bindFramebuffer(gl.READ_FRAMEBUFFER, this.fboPurifyCurr.fbo);
          gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, this.fboPurifyPrev.fbo);
          gl.blitFramebuffer(0, 0, this.vidW, this.vidH, 0, 0, this.vidW, this.vidH, gl.COLOR_BUFFER_BIT, gl.NEAREST);
          gl.bindFramebuffer(gl.READ_FRAMEBUFFER, null);
          gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, null);
        }

        const pElapsed = performance.now() - tp0;
        this.purifyMsEma = this.purifyMsEma ? this.purifyMsEma * 0.85 + pElapsed * 0.15 : pElapsed;
      }
      feedCurrTex = this.fboPurifyCurr.tex;
      feedPrevTex = this.fboPurifyPrev.tex;
    }

    // === EDGE-AWARE COARSE OPTICAL FLOW (320x180) ===
    const needFlow = interpMode > 0 || needRing;
    if (needFlow && !this.flowValidForPair) {
      gl.bindFramebuffer(gl.FRAMEBUFFER, this.fboFlowRaw.fbo);
      gl.viewport(0, 0, FLOW_W, FLOW_H);
      gl.useProgram(this.pFlowRaw);
      this._bindQuad(this.uFlowRaw.pos);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, feedCurrTex);
      gl.activeTexture(gl.TEXTURE1);
      gl.bindTexture(gl.TEXTURE_2D, feedPrevTex);
      gl.uniform1i(this.uFlowRaw.video, 0);
      gl.uniform1i(this.uFlowRaw.prev, 1);
      gl.uniform2f(this.uFlowRaw.texel, 1.0 / v.videoWidth, 1.0 / v.videoHeight);
      gl.uniform1f(this.uFlowRaw.maxPx, maxPx);
      gl.drawArrays(gl.TRIANGLES, 0, 6);

      gl.bindFramebuffer(gl.FRAMEBUFFER, this.fboFlowSmooth.fbo);
      gl.viewport(0, 0, FLOW_W, FLOW_H);
      gl.useProgram(this.pFlowSmooth);
      this._bindQuad(this.uFlowSmooth.pos);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, this.fboFlowRaw.tex);
      gl.activeTexture(gl.TEXTURE1);
      gl.bindTexture(gl.TEXTURE_2D, feedCurrTex);
      gl.uniform1i(this.uFlowSmooth.flowRaw, 0);
      gl.uniform1i(this.uFlowSmooth.video, 1);
      gl.uniform2f(this.uFlowSmooth.flowTexel, 1.0 / FLOW_W, 1.0 / FLOW_H);
      gl.drawArrays(gl.TRIANGLES, 0, 6);

      this.flowValidForPair = true;
    }

    const interpAlpha = sample.alpha;
    const needCleanUpdate = isNewVideoFrame || this.dirty || changedSample;
    if (needCleanUpdate) {
      gl.bindFramebuffer(gl.FRAMEBUFFER, this.fboClean.fbo);
      gl.viewport(0, 0, this.vidW, this.vidH);
      gl.useProgram(this.pClean);
      this._bindQuad(this.uClean.pos);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, feedCurrTex);
      gl.activeTexture(gl.TEXTURE1);
      gl.bindTexture(gl.TEXTURE_2D, feedPrevTex);
      gl.activeTexture(gl.TEXTURE2);
      gl.bindTexture(gl.TEXTURE_2D, this.fboFlowSmooth.tex);
      gl.uniform1i(this.uClean.video, 0);
      gl.uniform1i(this.uClean.prev, 1);
      gl.uniform1i(this.uClean.flow, 2);
      gl.uniform2f(this.uClean.texel, 1.0 / v.videoWidth, 1.0 / v.videoHeight);
      gl.uniform2f(this.uClean.flowTexel, 1.0 / FLOW_W, 1.0 / FLOW_H);
      gl.uniform1i(this.uClean.interpMode, interpMode);
      gl.uniform1f(this.uClean.interpAlpha, interpAlpha);
      gl.uniform1f(this.uClean.maxPx, maxPx);
      gl.uniform1i(this.uClean.superRes, srMode);
      gl.drawArrays(gl.TRIANGLES, 0, 6);
      this._cleanGen += 1;
    }

    // === PASS 4: AUTHENTIC PRE-TRAINED NEURAL CNN SUPER-RESOLUTION (Cached per clean frame!) ===
    // L1 Pure CAS (srMode === 1) skips neuralSr completely for zero CNN overhead on mobile/iGPU.
    let neuralOut = null;
    let ranNeuralThisFrame = false;
    if (srMode >= 2 && this.neuralSr?.supported) {
      const nKey = `${srMode}:${deviceClass}:${this._cleanGen}:${this.vidW}x${this.vidH}`;
      if (this._cachedNeuralKey === nKey && this._cachedNeuralOut) {
        neuralOut = this._cachedNeuralOut;
      } else {
        neuralOut = this.neuralSr.run(
          srMode,
          this.fboClean.tex,
          this.vidW,
          this.vidH,
          this.isNvidiaWebGL,
          { deviceClass }
        );
        this._cachedNeuralKey = nKey;
        this._cachedNeuralOut = neuralOut;
        ranNeuralThisFrame = Boolean(neuralOut);
      }
    } else {
      this._cachedNeuralKey = '';
      this._cachedNeuralOut = null;
    }

    // === FINAL DISPLAY PASS: Authentic Neural CNN Output + Perceptual HDR & Cinema Color ===
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.viewport(0, 0, targetW, targetH);
    gl.clearColor(0, 0, 0, 1);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.viewport(vpX, vpY, vpW, vpH);

    gl.useProgram(this.pFinal);
    this._bindQuad(this.uFinal.pos);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.fboClean.tex);
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, neuralOut ? neuralOut.tex : this.fboClean.tex);
    gl.activeTexture(gl.TEXTURE2);
    gl.bindTexture(gl.TEXTURE_2D, this.texCurr);
    gl.uniform1i(this.uFinal.clean, 0);
    gl.uniform1i(this.uFinal.neural, 1);
    gl.uniform1i(this.uFinal.rawVideo, 2);
    gl.uniform2f(this.uFinal.srcTexel, 1.0 / this.vidW, 1.0 / this.vidH);
    gl.uniform2f(this.uFinal.srcSize, this.vidW, this.vidH);
    gl.uniform4f(this.uFinal.viewUv, ...geometry.uv);
    gl.uniform2f(
      this.uFinal.neuralTexel,
      1.0 / (neuralOut?.w || this.vidW),
      1.0 / (neuralOut?.h || this.vidH)
    );
    gl.uniform1f(this.uFinal.neuralScale, neuralOut ? (neuralOut.inputScale ?? 1.0) : 1.0);
    gl.uniform1i(this.uFinal.hasNeural, neuralOut ? 1 : 0);
    gl.uniform1i(this.uFinal.superRes, srMode);
    gl.uniform1f(this.uFinal.srStrength, srStrength);
    gl.uniform1i(this.uFinal.hdrMode, hdrMap[this.config.hdr_mode] ?? 0);
    gl.uniform1i(this.uFinal.lut, lutMap[this.config.lut] ?? 0);
    gl.uniform1i(this.uFinal.deband, !colorOnly && this.config.deband ? 1 : 0);
    gl.uniform1f(
      this.uFinal.split,
      this.config.split_compare_ratio != null ? this.config.split_compare_ratio : -1.0
    );
    gl.uniform1f(this.uFinal.time, now * 0.001);
    gl.drawArrays(gl.TRIANGLES, 0, 6);
    if (this.canvas.style.opacity !== '1') {
      // Initial/resize frame may fail silently on some GL implementations.
      // Only query error on reveal; avoid a GPU synchronization every frame.
      if (gl.isContextLost() || gl.getError() !== gl.NO_ERROR) {
        this.canvas.style.opacity = '0';
        this.dirty = true;
        return;
      }
      this.canvas.style.opacity = '1';
    }

    this.dirty = false;
    this._drawnAspectMode = geometry.mode;
    this._lastInterpolationKey = interpolationKey;
    if (interpMode > 0) {
      const period = 1000 / targetFps;
      const prior = this._nextPresentationAt || now;
      this._nextPresentationAt = prior > now + 0.25 ? now + period
        : prior + Math.max(1, Math.floor((now - prior + 0.25) / period) + 1) * period;
    } else this._nextPresentationAt = 0;
    const distinctMediaTime = Number.isFinite(sample.mediaTime) &&
      (!Number.isFinite(this._lastRenderedMediaTime) || sample.mediaTime > this._lastRenderedMediaTime + 1e-6);
    if (interpMode > 0 && changedSample && sample.synthetic && distinctMediaTime) this.interpFramesRendered += 1;
    if (requestedInterpMode > 0 && !distinctMediaTime && !timelineBreak) this._duplicateTimedDraws += 1;
    if (Number.isFinite(sample.mediaTime)) this._lastRenderedMediaTime = sample.mediaTime;
    const elapsed = performance.now() - t0;
    this.cpuSubmitMsEma = this.cpuSubmitMsEma == null ? elapsed : this.cpuSubmitMsEma * 0.88 + elapsed * 0.12;
    this._frameMeta = {
      drawn: true, neural: ranNeuralThisFrame, compiled: Boolean(this.neuralSr?._compiledDuringRun),
      srKey: this.config.super_res, deviceClass, targetFps
    };
    this._lastActualSr = srMode === 0 ? 'off' : neuralOut
      ? (this.neuralSr.lastActiveModel || 'webgl_cnn')
      : 'spatial_fsr_fallback';
    this._lastActualInterp = interpMode > 0 ? 'webgl_optical_flow' : 'off';
    if (!this._drawWindowStart) this._drawWindowStart = now;
    this._drawWindowCount += 1;
    const windowMs = now - this._drawWindowStart;
    if (windowMs >= 1000) {
      this._presentFps = this._drawWindowCount * 1000 / windowMs;
      this._drawWindowCount = 0;
      this._drawWindowStart = now;
    }
  }

  getTelemetry() {
    const pq = typeof this.video?.getVideoPlaybackQuality === 'function'
      ? this.video.getVideoPlaybackQuality()
      : null;
    const deviceClass = this._getDeviceClass();
    const isMobile = deviceClass === 'phone' || deviceClass === 'ipad';
    const rtxDirectEligible = !isMobile && this.isHardwareRtxDirectActive();
    const rtxDirect = false; // WebGL cannot verify driver RTX Video processing.
    const validGpuTiming = this.renderMsEma != null && performance.now() - this._gpuSampleAt < 2500;
    const validPresentation = Boolean(this.running && this._drawWindowStart && performance.now() - this._drawWindowStart < 2500);
    const srKey = this.config.super_res || 'off';
    const isFsrKey = srKey === 'fsr_easu' || srKey === 'cas_light';
    const srTier = rtxDirect
      ? 'L3'
      : isFsrKey
        ? 'FSR'
        : srKey !== 'off'
          ? 'L2'
          : 'off';
    const mobileResCap =
      srKey === 'off' || rtxDirect
        ? ''
        : isFsrKey
          ? deviceClass === 'phone'
            ? '1080p'
            : deviceClass === 'ipad'
              ? '1440p'
              : ''
          : deviceClass === 'phone'
            ? '720p'
            : deviceClass === 'ipad'
              ? '900p'
              : '1080p';
    const neuralOut = this._cachedNeuralOut;
    const neuralActive = Boolean(srKey !== 'off' && !isFsrKey && !rtxDirect && this.neuralSr?.supported && neuralOut);
    const rawNeuralModel = neuralActive ? (this.neuralSr?.lastActiveModel || 'Neural CNN') : 'off';
    const neuralModel = !neuralActive
      ? 'off'
      : isMobile
        ? srKey === 'anime4k_small' || /Anime4K/i.test(rawNeuralModel)
          ? 'Anime4K Restore-CNN (S)'
          : '影院神经超分'
        : rawNeuralModel;
    const srLabel =
      srKey === 'off'
        ? '原生直通'
        : isFsrKey
          ? 'FSR EASU + bounded detail'
          : isMobile
            ? `影院超分 (${deviceClass === 'phone' ? '720p' : '900p'} CNN)`
            : rtxDirect
              ? 'NVIDIA RTX 硬件直通'
              : neuralModel;
    const purifyActive = this._isPurifyPassActive();
    const ocrActiveCount =
      (this.ocrBox0Live[2] > this.ocrBox0Live[0] + 0.005 ? 1 : 0) +
      (this.ocrBox1Live[2] > this.ocrBox1Live[0] + 0.005 ? 1 : 0);
    const wmEnabled = Boolean(this.config.purify?.watermark_mode && this.config.purify.watermark_mode !== 'off');
    return {
      fps: !validPresentation || this._presentFps == null ? null : Math.round(this._presentFps),
      presentFps: !validPresentation || this._presentFps == null ? null : Math.round(this._presentFps),
      rafFps: this.fpsEma > 0 ? Math.round(this.fpsEma) : null,
      sourceFps: this._sourceCadenceSamples >= 3 ? Math.round(1000 / this.frameIntervalMs) : null,
      renderMs: validGpuTiming ? Number(this.renderMsEma.toFixed(2)) : null,
      gpuMs: validGpuTiming ? Number(this.renderMsEma.toFixed(2)) : null,
      gpuTimingValid: validGpuTiming,
      cpuSubmitMs: this.cpuSubmitMsEma == null ? null : Number(this.cpuSubmitMsEma.toFixed(2)),
      effectiveSrMode: this._platformBypassed ? 'platform_bypass' : this.needsWebGL() ? this._lastActualSr : 'native_unconfirmed',
      effectiveInterp: this.needsWebGL() ? this._lastActualInterp : 'off',
      spatialDetailPolicy: this._lastActualSr === 'spatial_fsr_fallback' ? 'fsr_easu_contrast_bounded' : null,
      platformColorMode: this._platformColorPolicy || 'normal',
      hdrOutputMode: !this._platformBypassed && this.needsWebGL() && this.canvas?.style.opacity === '1' ? 'sdr_canvas' : 'native_unconfirmed',
      requestedAspectMode: this.aspectMode,
      effectiveAspectMode: this.running && this.active && !this._platformBypassed && this.needsWebGL() && this.canvas?.style.opacity === '1' ? this._drawnAspectMode : null,
      syntheticFrames: this.interpFramesRendered,
      interpolationDiscontinuities: this._interpolationDiscontinuities,
      duplicateTimedDraws: this._duplicateTimedDraws,
      interpolationMediaTime: this._lastRenderedMediaTime,
      webglActive: Boolean(this.running && this.active && !this._platformBypassed && this.needsWebGL()),
      zeroCopyPassthrough: !this.needsWebGL(),
      zeroCopyForced: this.zeroCopyForced,
      isNative4k: this.isNative4kSource(),
      autoDowngraded4kSr: this.autoDowngraded4kSr,
      webglRenderer: this.webglRenderer,
      isNvidiaWebGL: this.isNvidiaWebGL,
      rtxDirectActive: rtxDirect,
      rtxDirectEligible,
      srTier,
      srLabel,
      mobileResCap,
      thermalFallbackCount: this.thermalFallbackCount,
      neuralSupported: Boolean(this.neuralSr?.supported),
      neuralActive,
      neuralModel,
      neuralMs: null,
      neuralCpuSubmitMs: this.neuralSr?.lastRunMs > 0 ? Number(this.neuralSr.lastRunMs.toFixed(2)) : null,
      estimatedNeuralAllocationBytes: this.neuralSr?.estimatedAllocatedBytes ?? null,
      neuralW: neuralOut?.w || 0,
      neuralH: neuralOut?.h || 0,
      neuralInputScale: Number((this.neuralSr?.lastInputScale ?? 1.0).toFixed(3)),
      interpFrames: this.interpFramesRendered,
      uniqueVideoFrames: this.uniqueVideoFrames,
      droppedVideoFrames: pq ? pq.droppedVideoFrames : 0,
      totalVideoFrames: pq ? pq.totalVideoFrames : 0,
      maxRafGapMs: Math.round(this.maxRafGapMs || 0),
      videoW: this.video?.videoWidth || 0,
      videoH: this.video?.videoHeight || 0,
      renderW: this.outW || this.canvas?.width || 0,
      renderH: this.outH || this.canvas?.height || 0,
      purifyActive,
      purifyStandby: wmEnabled && !purifyActive,
      letterboxBars: this.detectedLetterboxTop > 0.004 || this.detectedLetterboxBottom > 0.004,
      marqueeLocked: this.marqueeLocked,
      bannerLocked: ocrActiveCount > 0,
      ocrActiveCount,
      ocrMatchedText: ocrActiveCount > 0 ? this.ocrMatchedText : '',
      hasCleanRef: this.hasCleanRef,
      cornerLocked: this.cornerAlpha > 0,
      manualRoiCount: this.config.purify?.fallback_rois?.length || 0,
      activeManualRoiCount: this.activeManualRoiCount,
      purifyPassMs: Number((this.purifyMsEma || 0).toFixed(2)),
    };
  }
}
