import assert from 'node:assert/strict';
import { interpolationSample, GpuFrameTimer } from '../apps/cinema_web/gpu-frame-scheduler.js';

// The WebGL renderer should process unique media samples and never repeat its
// expensive CNN after the last sample in a pair has been reached.
const start = 650, end = 650 + 1/24;
const at = ms => interpolationSample(start, end, ms, 1, 60);
const keys = Array.from({length:16}, (_,i) => at(i*1000/144).key);
assert.equal(at(0).alpha, 0);
assert.equal(at(70).alpha, 1);
assert.equal(at(95).key, at(70).key);
assert.equal(at(70).synthetic, false);
assert.ok(new Set(keys).size <= 4, keys.join(','));
assert.equal(interpolationSample(NaN,end,10).alpha, 1);
assert.equal(interpolationSample(start,start,10).synthetic, false);
assert.ok(interpolationSample(start,end,20,2,60).alpha > at(20).alpha);

let available = false, disjoint = false, deleted = 0;
let active = null, next = 0;
const gl = {
  QUERY_RESULT_AVAILABLE: 1, QUERY_RESULT: 2,
  getExtension: () => ({ TIME_ELAPSED_EXT: 3, GPU_DISJOINT_EXT: 4 }),
  isContextLost: () => false,
  createQuery: () => ({ id: ++next }),
  beginQuery: (_,q) => { assert.equal(active, null); active=q; },
  endQuery: () => { assert.ok(active); active=null; },
  deleteQuery: () => { deleted++; },
  getParameter: () => disjoint,
  getQueryParameter: (_,p) => p === 1 ? available : 5e6,
};
const timer = new GpuFrameTimer(gl, 2);
assert.equal(timer.begin(),true); timer.end({drawn:true,test:1});
assert.equal(timer.poll().samples.length,0);
assert.equal(timer.begin(),true); timer.end({drawn:true,test:2});
assert.equal(timer.begin(),false);
available=true;
assert.deepEqual(timer.poll().samples.map(s=>s.ms),[5,5]);
assert.equal(deleted, 2);
assert.equal(timer.begin(),true); timer.end({drawn:true}); disjoint=true;
assert.equal(timer.poll().invalidated,true);
assert.equal(deleted,3);
const unsupported = new GpuFrameTimer({...gl,getExtension:()=>null});
assert.equal(unsupported.begin(),false);
assert.equal(unsupported.poll().invalidated,true);
console.log('GPU cadence and asynchronous timer fixtures PASS');
