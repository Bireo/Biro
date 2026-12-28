// Offline product WebGL smoke. Samples framebuffer values during the renderer's rAF.
// Includes browser WebGL implementation, not physical-display/GPU-quality attestations.
export async function runGpuTrial({interp,sr}) {
  const {WebGLCinemaPipeline}=await import('/player-webgl.js');
  const video=document.createElement('video'), cvs=document.createElement('canvas');
  video.src='/clip.mp4'; video.muted=true; video.loop=true; video.playsInline=true;
  const stage=document.createElement('div');stage.style.cssText='width:480px;height:270px;position:relative';
  for(const e of [video,cvs]){e.style.cssText='position:absolute;width:480px;height:270px;top:0;left:0';stage.appendChild(e)}
  document.body.appendChild(stage);
  const p=new WebGLCinemaPipeline(cvs,video);
  const subset=o=>Object.fromEntries(['effectiveSrMode','effectiveInterp','sourceFps','presentFps','rafFps','gpuMs','gpuTimingValid',
    'cpuSubmitMs','syntheticFrames','uniqueVideoFrames','totalVideoFrames','droppedVideoFrames','webglRenderer',
    'renderW','renderH','videoW','videoH','webglActive','neuralActive','neuralSupported','neuralModel','neuralW','neuralH'].map(k=>[k,o[k]??null]));
  let gl,last=null,ticks=0,sample=null;
  const frame=()=>new Promise(r=>requestAnimationFrame(r));
  try {
    p.setConfig({super_res:sr,interp,purify:{clean_hls_ads:false,clean_letterbox_ads:false,watermark_mode:'off'}});
    await video.play();
    p.start();gl=p.gl;
    if(!gl||!p.running)return {ok:false,reason:'Product could not initialize WebGL2; timing unavailable',interp};
    const start=performance.now();
    while(performance.now()-start<8500){
      await frame();ticks++;
      const t=p.getTelemetry();last=subset(t);
      if(!sample && t.uniqueVideoFrames>=3 && cvs.style.opacity==='1') {
        // Sparse readback once in the same callback cycle as a draw (drawing buffer may be cleared
        // between frames). Real color bars should have distinct channels and spatially different colors.
        gl.bindFramebuffer(gl.FRAMEBUFFER,null);
        const pixels=[];
        for(const fy of [.3,.5,.72])for(const fx of [.18,.32,.5,.65,.82]){
          const pixel=new Uint8Array(4);
          gl.readPixels(Math.floor(fx*gl.drawingBufferWidth),Math.floor(fy*gl.drawingBufferHeight),1,1,gl.RGBA,gl.UNSIGNED_BYTE,pixel);
          pixels.push(Array.from(pixel));
        }
        const colors=new Set(pixels.map(v=>v.slice(0,3).join(',')));
        if(colors.size>=4 && pixels.some(v=>Math.max(...v.slice(0,3))-Math.min(...v.slice(0,3))>25))
          sample={distinctColors:colors.size,reads:pixels};
      }
      if(t.uniqueVideoFrames>10 && sample && t.presentFps!=null &&
          (interp==='off'||t.syntheticFrames>0))break;
    }
    if(!last)last=subset(p.getTelemetry());
    const beforeStop=last; const loseContext=gl.getExtension('WEBGL_lose_context');
    p.stop();
    const stopped={running:p.running,rafCancelled:p.rafId==null,pendingVideoCancelled:p.vfcId==null,
        telemetry:subset(p.getTelemetry()),canvasHidden:cvs.style.opacity==='0'};
    let contextLoss=null;
    if(loseContext){p.start();loseContext.loseContext();
      const until=performance.now()+1000;
      while(p.active&&performance.now()<until)await new Promise(r=>setTimeout(r,10));
      contextLoss={inactive:!p.active,hidden:cvs.style.opacity==='0',gpuMs:p.getTelemetry().gpuMs};p.stop();
    }
    const expectedRoute=sr==='anime4k_small' ? (beforeStop.neuralActive && /Anime4K/i.test(beforeStop.effectiveSrMode)) : beforeStop.effectiveSrMode==='spatial_fsr_fallback';
    const ok=sample!==null && expectedRoute &&
        beforeStop.uniqueVideoFrames>3 && beforeStop.sourceFps>0 && beforeStop.presentFps>0 &&
        (interp==='off'?beforeStop.syntheticFrames===0:beforeStop.syntheticFrames>0 && beforeStop.syntheticFrames<ticks && beforeStop.presentFps<=61 && beforeStop.effectiveInterp==='webgl_optical_flow') &&
        (beforeStop.gpuTimingValid?Number.isFinite(beforeStop.gpuMs):beforeStop.gpuMs==null) &&
        !stopped.running && !stopped.telemetry.webglActive && stopped.rafCancelled && stopped.pendingVideoCancelled && stopped.canvasHidden &&
        (!contextLoss||contextLoss.inactive&&contextLoss.hidden&&contextLoss.gpuMs===null);
    return {ok,interp,sr,observedRafCallbacks:ticks,beforeStop,pixelSample:sample,stopped,contextLoss};
  } finally {p.stop();video.pause();video.removeAttribute('src');video.load();stage.remove();}
}
