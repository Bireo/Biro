// Synthetic-only visual regression: our red rectangle, our blue background and subtitle marker.
export async function runPurify(mode){
  const alpha=mode==='known_alpha';
  const {WebGLCinemaPipeline}=await import('/player-webgl.js');
  const v=document.createElement('video'),c=document.createElement('canvas'),stage=document.createElement('div');
  stage.style.cssText='position:relative;width:480px;height:270px';
  for(const e of [v,c]){e.style.cssText='position:absolute;inset:0;width:480px;height:270px';stage.appendChild(e)}
  document.body.appendChild(stage);v.src=alpha?'/own-alpha.mp4':'/own-overlay.mp4';v.muted=true;v.loop=true;v.playsInline=true;
  const p=new WebGLCinemaPipeline(c,v),cfg={clean_hls_ads:false,clean_letterbox_ads:false,watermark_mode:'off',protect_bottom_subtitles:true};
  const waitFrame=()=>new Promise(r=>requestAnimationFrame(r));const dist=(a,b)=>a.reduce((s,x,i)=>s+Math.abs(x-b[i]),0);
  function acquire(){
    const gl=p.gl;if(!gl||!p.getTelemetry().uniqueVideoFrames||c.style.opacity!=='1')return null;
    gl.bindFramebuffer(gl.FRAMEBUFFER,null);
    const pixel=(x,y)=>{const u=new Uint8Array(4);gl.readPixels(Math.floor(x*gl.drawingBufferWidth),Math.floor((1-y)*gl.drawingBufferHeight),1,1,gl.RGBA,gl.UNSIGNED_BYTE,u);return Array.from(u.slice(0,3))};
    return {roi:pixel(.50,.50),reference:pixel(.18,.50),subtitle:pixel(.50,.84),size:[gl.drawingBufferWidth,gl.drawingBufferHeight]};
  }
  async function sampleIf(test){
    const until=performance.now()+8500;let latest=null;
    while(performance.now()<until){await waitFrame();const s=acquire();if(s){if(s.reference[2]>100&&s.subtitle[0]>100){latest=s;if(test(s))return s;}}}
    return latest;
  }
  try{
    p.setConfig({super_res:'fsr_easu',interp:'off',purify:cfg});await v.play();p.start();
    const visible=s=>alpha?(dist(s.roi,s.reference)>100 && s.roi[0]>55 && s.roi[2]>75):s.roi[0]>s.roi[2]+80;
    const before=await sampleIf(visible);
    if(!before||!visible(before))return {ok:false,reason:'Baseline synthetic overlay or subtitle marker not visible',before};
    if(alpha){
      const matte=document.createElement('canvas');matte.width=80;matte.height=40;
      const ctx=matte.getContext('2d');ctx.fillStyle='rgba(255,0,0,0.35)';ctx.fillRect(0,0,80,40);
      p.setConfig({purify:{...cfg,authorized_media:true,watermark_mode:'auto_temporal'}});
      p.setAlphaMatte(matte,[120/320,70/180,200/320,110/180],{strength:1});
    }else p.setConfig({purify:{...cfg,authorized_media:true,fallback_rois:[{x:.35,y:.365,w:.30,h:.27,presence_gated:false}]}});
    const after=await sampleIf(s=>dist(s.roi,s.reference)<.5*dist(before.roi,before.reference));
    const beforeError=dist(before.roi,before.reference),afterError=after?dist(after.roi,after.reference):null;
    const subtitleDelta=after?dist(before.subtitle,after.subtitle):null,backgroundDelta=after?dist(before.reference,after.reference):null;
    const active=p.getTelemetry().purifyActive;
    return {mode,ok:!!after&&active&&afterError<.5*beforeError&&subtitleDelta<45&&backgroundDelta<45,
      before,after,manualRoiActive:active,centerErrorToOwnBackgroundBefore:beforeError,centerErrorToOwnBackgroundAfter:afterError,
      unchangedSubtitleL1:subtitleDelta,unchangedBackgroundL1:backgroundDelta,
      scope:alpha?'known generated red at 35% alpha, independently supplied exact synthetic RGBA matte + uniform reference; not arbitrary marks':'one opaque synthetic patch on uniform ground + separated subtitle marker; not arbitrary watermark recovery or content removal'};
  }finally{p.stop();v.pause();v.removeAttribute('src');v.load();stage.remove()}
}
