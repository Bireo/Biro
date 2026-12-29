import {test} from 'node:test';
import assert from 'node:assert/strict';
import {buildMobileEpisodeChunks,episodeIdentity,resolveEpisodeIndex,selectMobileEpisodeGroup,episodeDisplayLabel} from '../apps/cinema_web/player-episode-groups.js';
const list=n=>Array.from({length:n},(_,i)=>({id:'fixture-ep-'+(i+1),episode:i+1,title:'第'+(i+1)+'集'}));
test('same ordinal 16-entry grouping as desktop, including >100 episodes',()=>{
 const eps=list(113);const state=selectMobileEpisodeGroup({episodes:eps,currentIndex:108,mediaId:'series'});
 assert.equal(state.chunks.length,8);assert.equal(state.page,6);assert.deepEqual(state.selected.indices,[96,97,98,99,100,101,102,103,104,105,106,107,108,109,110,111]);
 assert.equal(state.selected.label,'97-112');assert.equal(state.currentKey,'id:fixture-ep-109');
 assert.equal(resolveEpisodeIndex(eps,state.currentKey),108);
});
test('user chooses other page, re-renders preserve it, reopening selects current group',()=>{
 const eps=list(130);const start=selectMobileEpisodeGroup({episodes:eps,currentIndex:45,mediaId:'a'});
 const manual=selectMobileEpisodeGroup({episodes:eps,currentIndex:45,mediaId:'a',previous:start,pageOverride:7});
 assert.equal(manual.page,7);
 const rerender=selectMobileEpisodeGroup({episodes:[...eps],currentIndex:45,mediaId:'a',previous:manual});
 assert.equal(rerender.page,7);
 assert.equal(selectMobileEpisodeGroup({episodes:eps,currentIndex:45,mediaId:'a',previous:rerender,reopen:true}).page,2);
 assert.equal(selectMobileEpisodeGroup({episodes:eps,currentIndex:114,mediaId:'a',previous:rerender}).page,7);
});
test('reordering and insertion resolve exact stable episode identity, not original index/page position',()=>{
 const eps=list(120);const key=episodeIdentity(eps[109]);const changed=[eps[109],...eps.filter((_,i)=>i!==109)];
 assert.equal(resolveEpisodeIndex(changed,key),0);
 assert.equal(resolveEpisodeIndex(changed,episodeIdentity(eps[0])),1);
 const shifted=selectMobileEpisodeGroup({episodes:changed,currentIndex:0,mediaId:'a',reopen:true});
 assert.equal(shifted.currentKey,key);assert.equal(shifted.page,0);
 assert.equal(resolveEpisodeIndex(changed,'id:missing'),-1);
 assert.equal(resolveEpisodeIndex([eps[0],eps[0]],episodeIdentity(eps[0])),-1);
});
test('reverse grouping retains actual source indexes and current episode',()=>{
 const eps=list(33);const c=buildMobileEpisodeChunks(33,16,true);assert.equal(c[0].label,'33-18');
 const s=selectMobileEpisodeGroup({episodes:eps,currentIndex:31,mediaId:'a',reverse:true});
 assert.equal(s.page,0);assert.equal(s.currentIndex,31);assert.equal(s.selected.indices[1],31);
 assert.equal(selectMobileEpisodeGroup({episodes:list(6),currentIndex:3,mediaId:'short'}).chunks.length,1);
});
test('reject malformed adapter partition, invalid or duplicate legacy identities',()=>{
 const eps=list(20);const s=selectMobileEpisodeGroup({episodes:eps,currentIndex:18,buildChunks:()=>[{indices:[0,0]}]});
 assert.equal(s.page,1);assert.equal(s.selected.indices[2],18);
 const none=selectMobileEpisodeGroup({episodes:[],buildChunks:()=>null});
 assert.deepEqual(none.selected.indices,[]);
 assert.equal(resolveEpisodeIndex([{},{}],episodeIdentity({})), -1);
 assert.equal(resolveEpisodeIndex([{episode:3,title:'3'},{episode:3,title:'3'}],episodeIdentity({episode:3,title:'3'})),-1);
 assert.equal(episodeDisplayLabel({title:'第5集',episode:5},4),'5');
});
