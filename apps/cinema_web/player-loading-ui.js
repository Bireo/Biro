// A presentation-side guard for actual playback session generations.
// The engine owner must cancel/abort the timed-out generation; the UI prevents
// stale ready notifications from hiding an actionable terminal error.
const PHASES=Object.freeze({resolving:'正在连接片源…',connecting:'正在加载视频…',buffering:'缓冲中…',recovering:'正在恢复播放…'});
const FAILURES=Object.freeze({
  no_source:['暂无可用片源','请重试该条目或返回。'],
  register_rejected:['片源未获准播放','请选择已授权线路，或返回。'],
  network:['线路连接失败','请重试或更换可用线路。'],
  timeout:['播放等待超时','请重试或更换可用线路。'],
  decode:['无法显示视频','请重试或更换兼容线路。'],
  autoplay_blocked:['播放尚未开始','请点击重试或返回。'],
  cancelled:['已取消播放','可返回继续浏览。'],
});
const pending=phase=>Object.hasOwn(PHASES,phase);
const validToken=g=>Number.isSafeInteger(g)&&g>=0;
const finite=n=>typeof n==='number'&&Number.isFinite(n);
const duration=(n,phase)=>finite(n)?Math.max(100,Math.min(60000,n)):phase==='buffering'?20000:35000;
export function playbackFailurePresentation(code,options={}){
  const key=Object.hasOwn(FAILURES,code)?code:'network';
  const [title,defaultDescription]=FAILURES[key];
  const canRetry=key!=='cancelled'&&options.canRetry!==false;
  const canSwitch=key!=='cancelled'&&options.canSwitch===true;
  const allowSearch=key!=='cancelled'&&options.allowSearch===true;
  let description=defaultDescription;
  if(['network','timeout','decode'].includes(key)&&!canSwitch)description=canRetry?'请重试或返回。':'请返回。';
  if(key==='register_rejected'&&!canSwitch)description=canRetry?'请核对片源后重试，或返回。':'请返回。';
  return {code:key,title,description,canRetry,canSwitch,allowSearch};
}
export function createPlayerLoadingUi({
  document:doc=globalThis.document,onTimeout=()=>{},onCancel=()=>{},onSwitch=null,
  now=()=>Date.now(),setTimer=(fn,ms)=>setTimeout(fn,ms),clearTimer=id=>clearTimeout(id)
}={}){
  if(!doc?.getElementById)throw new TypeError('player document required');
  const by=id=>doc.getElementById(id);
  const loader=by('playerLoader'),loaderText=by('loaderText'),overlay=by('playerEmptyState');
  const retryBtn=by('playerEmptyRetryBtn'),switchBtn=by('playerEmptySwitchBtn'),searchBtn=by('playerEmptySearchBtn'),cancelBtn=by('playerLoaderCancelBtn');
  let generation=null,highestGeneration=-1,phase='idle',deadline=null,timer=null,nonce=0,terminal=null;
  function visibility(el,visible){if(!el)return;el.classList.toggle('hidden',!visible);el.setAttribute('aria-hidden',String(!visible));}
  function render(){
    const loading=pending(phase),failed=phase==='failed'&&Boolean(terminal);
    visibility(loader,loading);visibility(overlay,failed);
    by('playerOverlay')?.setAttribute('aria-busy',String(loading));
    if(loading&&loaderText)loaderText.textContent=PHASES[phase];
    if(failed){
      const t=by('playerEmptyTitle'),d=by('playerEmptyDesc');
      if(t)t.textContent=terminal.title;if(d)d.textContent=terminal.description;
      if(retryBtn)retryBtn.textContent='重试';
      visibility(retryBtn,terminal.canRetry);
      visibility(switchBtn,terminal.canSwitch&&typeof onSwitch==='function');
      visibility(searchBtn,terminal.allowSearch);
    } else {
      visibility(switchBtn,false);visibility(searchBtn,false);
    }
  }
  function disarm(){nonce++;if(timer!==null){clearTimer(timer);timer=null;}}
  function arm(){
    disarm();if(!pending(phase)||deadline===null)return;
    const ticket=nonce,token=generation;
    timer=setTimer(()=>{
      timer=null;
      if(ticket!==nonce||token!==generation||!pending(phase))return;
      if(now()<deadline){arm();return;}
      fail(token,{code:'timeout'});
      Promise.resolve().then(()=>onTimeout(token)).catch(()=>{});
    },Math.max(0,deadline-now()));
  }
  function begin(token,{phase:next='resolving',timeoutMs,resetDeadline=false}={}){
    if(!validToken(token)||!pending(next)||token<highestGeneration)return false;
    if(token===generation&&(phase==='failed'||phase==='cancelled'||phase==='disposed'))return false;
    // Consecutive automatic recovery attempts share an absolute deadline.
    // New user actions explicitly reset it, and a buffer stall after confirmed
    // playback begins a fresh finite window.
    const keep=!resetDeadline&&pending(phase)&&deadline!==null;
    generation=token;highestGeneration=Math.max(highestGeneration,token);phase=next;terminal=null;
    if(!keep)deadline=now()+duration(timeoutMs,next);
    arm();render();return true;
  }
  function update(token,next){
    if(token!==generation||!pending(phase)||!pending(next))return false;
    phase=next;render();return true;
  }
  function ready(token){
    if(token!==generation||!pending(phase))return false;
    disarm();phase='ready';deadline=null;terminal=null;render();return true;
  }
  function fail(token,{code='network',canRetry=true,canSwitch=false,allowSearch=false}={}){
    if(!validToken(token))return false;
    // Empty metadata may terminate before any loader starts. Adopt only a
    // strictly newer token, never a stale event after close/reset.
    if(generation===null&&phase==='idle'&&token>highestGeneration){generation=token;highestGeneration=token;}
    if(token!==generation||phase==='cancelled'||phase==='disposed')return false;
    disarm();phase='failed';deadline=null;terminal=playbackFailurePresentation(code,{canRetry,canSwitch,allowSearch});render();return true;
  }
  function cancel(token=generation){
    if(token!==generation)return false;
    disarm();phase='cancelled';deadline=null;terminal=null;render();return true;
  }
  function reset(){
    disarm();generation=null;phase='idle';deadline=null;terminal=null;render();
  }
  const onCancelClick=e=>{
    e.stopPropagation();if(!pending(phase))return;const token=generation;
    cancel(token);Promise.resolve().then(()=>onCancel(token)).catch(()=>{if(generation===token&&phase==='cancelled'){phase='failed';terminal=playbackFailurePresentation('cancelled',{canRetry:false});render();}});
  };
  const onSwitchClick=e=>{
    e.stopPropagation();if(phase!=='failed'||!terminal?.canSwitch||typeof onSwitch!=='function')return;
    Promise.resolve().then(()=>onSwitch(generation)).catch(()=>{});
  };
  cancelBtn?.addEventListener('click',onCancelClick);switchBtn?.addEventListener('click',onSwitchClick);
  return {begin,update,ready,fail,cancel,reset,
    getState:()=>({generation,phase,deadline,terminal:terminal?{...terminal}:null}),
    destroy(){reset();cancelBtn?.removeEventListener('click',onCancelClick);switchBtn?.removeEventListener('click',onSwitchClick);}};
}
