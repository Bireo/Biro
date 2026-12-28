/* Runner-only synthetic simulator diagnostics. App UI remains the actual
 * production WebView; this script observes the one owned video and reports
 * numeric local fixture metrics. It never changes playback, routes or style.
 * Added only to simulator QA Resources after the physical IPA is uploaded. */
;(() => {
  if (location.origin !== 'http://127.0.0.1:18789') return;
  if (!['ios', 'ipados'].includes(window.__BIRO_NATIVE__?.platform)) return;
  let frames=0, lastMedia=-1, video=null, seq=0, lastSource='';
  const fixture='http://127.0.0.1:18888/ci-video-metrics';
  let activeRVFC=0;
  function readSearchGeometry() {
    const island=document.getElementById('searchIsland'), input=document.getElementById('searchInput');
    const region=document.getElementById('searchRecommendationRegion'),slot=document.getElementById('searchRecommendationSlot');
    const picks=document.getElementById('searchIdlePicks'),list=document.getElementById('searchSuggestList'),panel=document.getElementById('searchSuggest');
    const v=window.visualViewport, ir=island?.getBoundingClientRect(), sr=slot?.getBoundingClientRect();
    const visible=!!(island&&!island.classList.contains('hidden')&&!island.classList.contains('is-closing'));
    const allOptions=[...(list?.querySelectorAll('[role=option]')||[])];
    // The fixture is synthetic. Emit only geometry, numeric fingerprint, and fixed known-title booleans.
    let hash=2166136261;
    for(const c of String(picks?.textContent||'')) hash=Math.imul(hash^c.charCodeAt(0),16777619);
    const vw=v?.width||innerWidth,vh=v?.height||innerHeight,vx=v?.offsetLeft||0,vy=v?.offsetTop||0;
    const active=region?.dataset.predictionActive==='true';
    return {searchVisible:Number(visible),searchFocused:Number(document.activeElement===input),searchQueryLength:input?.value.length||0,
      searchExactQuery:Number(input?.value==='Biro CI'),searchActive:Number(active),searchReady:Number(panel?.dataset.suggestState==='ready'),
      searchOptions:allOptions.length,searchFixtureFound:Number(allOptions.some(e=>e.querySelector('.biro-suggest-title')?.textContent==='Biro CI 合成短剧')),
      searchRectX:ir?.x||0,searchRectY:ir?.y||0,searchRectW:ir?.width||0,searchRectH:ir?.height||0,
      searchSlotX:sr?.x||0,searchSlotY:sr?.y||0,searchSlotW:sr?.width||0,searchSlotH:sr?.height||0,
      searchFingerprint:picks?(hash>>>0)%10000000:0,searchPicks:picks?.querySelectorAll('.island-mini-row').length||0,
      searchListH:list?.clientHeight||0,searchListScroll:list?.scrollHeight||0,searchScrollTop:list?.scrollTop||0,
      searchOuterOverflow:Number(!!(island&&island.scrollHeight>island.clientHeight+2)),
      searchVisibleViewportW:vw,searchVisibleViewportH:vh,
      searchContained:Number(!!(ir&&ir.left>=vx-2&&ir.right<=vx+vw+2&&ir.top>=vy-2&&ir.bottom<=vy+vh+2))};
  }
  function observe(v) {
    if (video === v) return;
    if (video && activeRVFC && video.cancelVideoFrameCallback) {
      try { video.cancelVideoFrameCallback(activeRVFC); } catch {}
    }
    video=v; frames=0; lastMedia=-1; lastSource=''; activeRVFC=0;
    if (v?.requestVideoFrameCallback) {
      const tick=(_,metadata) => {
        if(video!==v)return;
        if (v.currentSrc!==lastSource) {lastSource=v.currentSrc;frames=0;lastMedia=-1;}
        if (Number.isFinite(metadata.mediaTime) && metadata.mediaTime!==lastMedia) {
          lastMedia=metadata.mediaTime;frames++;
        }
        activeRVFC=v.requestVideoFrameCallback(tick);
      };
      activeRVFC=v.requestVideoFrameCallback(tick);
    }
  }
  setInterval(() => {
    const v=document.getElementById('cinemaVideo');
    observe(v);
    if (!v) return;
    const kind=window.__BIRO_NATIVE__?.platform;
    if(!['ios','ipados'].includes(kind))return;
    let srcOK=0;
    try {
      const u=new URL(v.currentSrc,location.href);
      srcOK=Number(u.origin===location.origin && /^\/api\/media\/[0-9a-f]{64}(?:\/(?:remux|transcode))?$/.test(u.pathname));
    } catch {}
    const q=v.getVideoPlaybackQuality?.(),r=v.getBoundingClientRect(),w=v.videoWidth||0,h=v.videoHeight||0;
    const fit=getComputedStyle(v).objectFit;
    let sx=0,sy=0;
    if(w&&h) {
      if(fit==='fill'){sx=r.width/w;sy=r.height/h;}
      else { sx=sy=fit==='cover'?Math.max(r.width/w,r.height/h):Math.min(r.width/w,r.height/h); }
    }
    const ox=r.x+(r.width-w*sx)/2,oy=r.y+(r.height-h*sy)/2;
    const grayX=ox+216*sx,grayY=oy+66*sy,grayW=32*sx,grayH=32*sy;
    const body=document.getElementById('playerOverlay');
    const snap=window.__BIRO_PLATFORM_SNAPSHOT__||{};
    const data={
      kind,ready:v.readyState,videoW:w,videoH:h,frames,decoded:q?.totalVideoFrames||v.webkitDecodedFrameCount||0,
      time:Math.max(0,Number.isFinite(v.currentTime)?v.currentTime:0),paused:Number(v.paused),
      viewportW:innerWidth,viewportH:innerHeight,brightness:Number(document.getElementById('moreBrightnessRange')?.value||100),
      pip:Number(snap.pipActive===true),pipSupported:Number(snap.pipSupported===true),
      player:Number(!!body&&!body.classList.contains('hidden')),srcOK,seq:++seq,
      grayX,grayY,grayW,grayH,...readSearchGeometry()
    };
    if (Object.entries(data).some(([k,v])=>k!=='kind'&&!Number.isFinite(v)))return;
    fetch(fixture+'?'+new URLSearchParams(data),{credentials:'omit',cache:'no-store',mode:'cors'}).catch(()=>{});
  },400);
})();
