import {test} from 'node:test';
import assert from 'node:assert/strict';
import {createPlayerLoadingUi,playbackFailurePresentation} from '../apps/cinema_web/player-loading-ui.js';

function fixture(){
  const ids=['playerLoader','loaderText','playerEmptyState','playerEmptyTitle','playerEmptyDesc','playerEmptyRetryBtn','playerEmptySwitchBtn','playerEmptySearchBtn','playerLoaderCancelBtn','playerOverlay'];
  const nodes=new Map(ids.map(id=>{const classes=new Set(),attrs={},listeners={};
    return [id,{textContent:'',classList:{toggle:(k,on)=>on?classes.add(k):classes.delete(k),contains:k=>classes.has(k)},
      setAttribute:(k,v)=>attrs[k]=v,getAttribute:k=>attrs[k],addEventListener:(k,f)=>listeners[k]=f,removeEventListener:(k,f)=>{if(listeners[k]===f)delete listeners[k];},
      click:()=>listeners.click?.({stopPropagation(){}})}];}));
  let time=0,seq=0;const timers=new Map(),timed=[],cancelled=[],switched=[];
  const ui=createPlayerLoadingUi({document:{getElementById:id=>nodes.get(id)},now:()=>time,
    setTimer:(f,ms)=>{const id=++seq;timers.set(id,{f,at:time+ms});return id;},clearTimer:id=>timers.delete(id),
    onTimeout:g=>timed.push(g),onCancel:g=>cancelled.push(g),onSwitch:g=>switched.push(g)});
  function tick(ms){const target=time+ms;
    while(true){const due=[...timers.entries()].filter(([,x])=>x.at<=target).sort((a,b)=>a[1].at-b[1].at)[0];if(!due)break;
      timers.delete(due[0]);time=due[1].at;due[1].f();}
    time=target;}
  return {ui,nodes,tick,timed,cancelled,switched};
}
test('automatic retries/waiting do not extend the first absolute start deadline',async()=>{
  const {ui,nodes,tick,timed}=fixture();
  assert.equal(ui.begin(1,{timeoutMs:1000}),true);tick(400);
  ui.update(1,'connecting');ui.begin(1,{phase:'buffering',timeoutMs:9000});
  tick(400);ui.begin(2,{phase:'recovering',timeoutMs:9000});
  assert.equal(ui.getState().deadline,1000);assert.equal(ui.ready(1),false);
  tick(200);await Promise.resolve();
  assert.equal(ui.getState().phase,'failed');assert.deepEqual(timed,[2]);
  assert.equal(nodes.get('playerLoader').classList.contains('hidden'),true);
  assert.equal(nodes.get('playerEmptyState').classList.contains('hidden'),false);
  assert.match(nodes.get('playerEmptyTitle').textContent,/超时/);
  assert.equal(ui.ready(2),false);assert.equal(ui.update(2,'buffering'),false);assert.equal(ui.begin(2,{phase:'buffering'}),false);
});
test('only current confirmed ready clears spinner; a later real buffering window is bounded',async()=>{
  const {ui,nodes,tick,timed}=fixture();ui.begin(3,{timeoutMs:500});
  assert.equal(ui.ready(2),false);assert.equal(ui.ready(3),true);
  tick(2000);assert.equal(timed.length,0);
  assert.equal(nodes.get('playerOverlay').getAttribute('aria-busy'),'false');
  ui.begin(3,{phase:'buffering',timeoutMs:300});tick(100);ui.begin(3,{phase:'buffering',timeoutMs:9000});
  assert.equal(ui.getState().deadline,2300);tick(200);await Promise.resolve();assert.deepEqual(timed,[3]);
});
test('explicit new user action may reset a deadline, late previous generation cannot clear it',()=>{
 const {ui,tick}=fixture();ui.begin(5,{timeoutMs:1000});tick(500);
 ui.begin(6,{phase:'connecting',timeoutMs:1000,resetDeadline:true});
 assert.equal(ui.getState().deadline,1500);assert.equal(ui.ready(5),false);assert.equal(ui.begin(4),false);
 ui.reset();assert.equal(ui.ready(6),false);tick(2000);assert.equal(ui.getState().phase,'idle');
});
test('failure actions are limited to explicit permitted real adapters and no unsupported search',async()=>{
 const {ui,nodes,switched}=fixture();ui.begin(1);
 ui.fail(1,{code:'register_rejected',canSwitch:false,allowSearch:false});
 assert.match(nodes.get('playerEmptyTitle').textContent,/未获准/);
 assert.equal(nodes.get('playerEmptySwitchBtn').classList.contains('hidden'),true);
 assert.equal(nodes.get('playerEmptySearchBtn').classList.contains('hidden'),true);
 ui.fail(1,{code:'network',canSwitch:true,allowSearch:false});nodes.get('playerEmptySwitchBtn').click();await Promise.resolve();
 assert.deepEqual(switched,[1]);assert.equal(nodes.get('playerEmptySearchBtn').classList.contains('hidden'),true);
 const unknown=playbackFailurePresentation('https://example.invalid/private?token=bad',{canRetry:false});
 assert.doesNotMatch(JSON.stringify(unknown),/example.invalid|token/);assert.equal(unknown.canRetry,false);
});
test('cancel hides pending UI and prevents late readiness, destroy removes handlers',async()=>{
 const {ui,nodes,tick,timed,cancelled}=fixture();ui.begin(1,{timeoutMs:1000});
 nodes.get('playerLoaderCancelBtn').click();await Promise.resolve();
 assert.deepEqual(cancelled,[1]);assert.equal(ui.getState().phase,'cancelled');assert.equal(ui.ready(1),false);
 assert.equal(nodes.get('playerLoader').classList.contains('hidden'),true);tick(2000);assert.equal(timed.length,0);
 ui.destroy();nodes.get('playerLoaderCancelBtn').click();assert.equal(cancelled.length,1);
});

test('no-source may terminate before beginning; stale failure after close cannot reopen UI',()=>{
 const {ui,nodes}=fixture();
 assert.equal(ui.fail(0,{code:'no_source',canRetry:false}),true);
 assert.equal(nodes.get('playerEmptyState').classList.contains('hidden'),false);
 ui.reset();assert.equal(ui.fail(0,{code:'network'}),false);
 assert.equal(nodes.get('playerEmptyState').classList.contains('hidden'),true);
 assert.equal(ui.fail(1,{code:'no_source'}),true);
});
