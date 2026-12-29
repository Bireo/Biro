// Browser probe; imports one frozen Biro source module from the localhost test origin.
// Measures actual decoded VideoFrame draws / canvas submissions, NOT physical scanout.
export async function trial({kind, variant, target, frameDuration, lastPts, timeoutMs}) {
  const origin=location.origin, url=origin+'/clip.mp4';
  const {WebCodecsPlayer}=await import(origin+'/'+variant+'.mjs');
  const start=performance.now(), frames=[], states=[], errors=[];
  let endedAt=null, endedDraws=null, seekAt=null, seekFirst=null, player;
  const canvas=document.createElement('canvas');
  document.body.appendChild(canvas);
  const ctx=canvas.getContext('2d',{alpha:false,desynchronized:true});
  const draw=ctx.drawImage.bind(ctx);
  const hasCodec=typeof VideoDecoder!=='undefined';
  if (!hasCodec) throw Error('VideoDecoder unavailable');
  ctx.drawImage=(frame,...args)=>{
    draw(frame,...args);
    if (!Number.isFinite(frame.timestamp)) throw Error('No frame timestamp');
    const record={t:performance.now()-start,pts:frame.timestamp/1e6};
    frames.push(record);
    if (seekAt!=null && !seekFirst) seekFirst=record;
  };
  player=new WebCodecsPlayer({canvas,onReady:()=>player.play(),onError:e=>errors.push(String(e?.message||e)),onStateChange:s=>{
    states.push(String(s));
    if(s==='ended'&&endedAt===null){endedAt=performance.now()-start;endedDraws=frames.length;}
  }});
  let seekIssued=false;
  try {
    player.load(url,{autoplay:true}).catch(e=>errors.push(String(e)));
    const end=start+timeoutMs;
    while(performance.now()<end && !errors.length) {
      if(kind==='seek' && frames.length && !seekIssued) {
        seekIssued=true;seekAt=performance.now()-start;endedAt=null;endedDraws=null;
        player.seek(target,{autoplay:true}).catch(e=>errors.push(String(e)));
      }
      if((kind==='seek'&&seekFirst) || (kind==='drain'&&endedAt!==null)) break;
      await new Promise(r=>setTimeout(r,4));
    }
    const lastAtEof=endedDraws ? frames[endedDraws-1]?.pts : null;
    const ttff=frames.length ? frames[0].t : null;
    const ok=kind==='seek' ? (seekFirst!=null && Math.abs(seekFirst.pts-target)<=frameDuration+1e-5) :
       (endedAt!==null && lastAtEof!==null && Math.abs(lastAtEof-lastPts)<=0.001);
    return {kind,ok:ok&&!errors.length,errors,states,canvas_first_draw_ms:ttff,canvas_draws:frames.length,
      canvas_draws_at_ended:endedDraws,last_display_candidate_pts_at_ended:lastAtEof,last_source_pts:lastPts,
      seek_first_draw_ms:seekFirst?seekFirst.t-seekAt:null,seek_first_draw_pts:seekFirst?.pts??null,
      seek_position_error_ms:seekFirst?1000*(seekFirst.pts-target):null,
      timed_out:!errors.length&&(kind==='seek'?!seekFirst:endedAt===null)};
  } finally {player.destroy();canvas.remove();}
}

export async function nativeTrial({target, timeoutMs}) {
  // Independent browser media baseline. requestVideoFrameCallback != screen scanout.
  const v=document.createElement('video');v.muted=true;v.playsInline=true;
  document.body.appendChild(v);
  const frames=[];let seekAt=null, pendingSeek=null,firstAfterSeek=null,endedAt=null;
  if(typeof v.requestVideoFrameCallback!=='function') {v.remove();return {skipped:'rVFC unavailable'};}
  const t0=performance.now();
  function cb(now,md) {
    const f={t:performance.now()-t0,pts:md.mediaTime,browser_presented:md.presentedFrames};
    frames.push(f);
    if(seekAt!==null&&!v.seeking&&Math.abs(f.pts-target)<0.1&&!firstAfterSeek)firstAfterSeek=f;
    pendingSeek=v.requestVideoFrameCallback(cb);
  }
  try {
    pendingSeek=v.requestVideoFrameCallback(cb);v.onended=()=>{endedAt=performance.now()-t0};
    v.src='/clip.mp4';
    let playTimer;
    try {await Promise.race([v.play(),new Promise((_,fail)=>{playTimer=setTimeout(()=>fail(Error('HTMLVideoElement.play timed out')),timeoutMs);})]);}
    finally {clearTimeout(playTimer);}
    const end=t0+timeoutMs;
    while(performance.now()<end && endedAt===null) {
      if(frames.length>=2 && seekAt==null){seekAt=performance.now()-t0;v.currentTime=target;}
      await new Promise(r=>setTimeout(r,4));
    }
    const q=v.getVideoPlaybackQuality?.();
    return {ok:frames.length>0&&endedAt!=null&&firstAfterSeek!=null,
      first_compositor_callback_ms:frames[0]?.t??null,seek_compositor_callback_ms:firstAfterSeek?firstAfterSeek.t-seekAt:null,
      compositor_callbacks:frames.length,compositor_presented:frames.at(-1)?.browser_presented??null,
      total_video_frames:q?.totalVideoFrames??null,dropped_video_frames:q?.droppedVideoFrames??null,
      ended_ms:endedAt};
  } finally {if(pendingSeek!=null)v.cancelVideoFrameCallback(pendingSeek);v.pause();v.removeAttribute('src');v.load();v.remove();}
}
