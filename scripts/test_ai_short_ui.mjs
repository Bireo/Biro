// Pure UI boundary checks; synthetic metadata only; no network, accounts or playback.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {normalizeAiShortQuery,normalizeAiShortItem,normalizeAiShortPage,mergeAiShortItems,validOfficialWatchUrl} from '../apps/cinema_web/ai-short-drama-ui.js';
import {normalizeAiShortSourceConfig,makeAiShortGrants} from '../apps/cinema_web/ai-short-source-ui.js';
import {suggestionQuery,normalizeSuggestions} from '../apps/cinema_web/search-suggest-ui.js';

const card=(id='fixture-a',title='虚构短剧 A',status='source_declared')=>({
 id,kind:'series',title,year:'2026',overview:'synthetic fixture',ai_short:{status,category:'comic',source_count:1,confidence:'strong',evidence:[{kind:'explicit_metadata',source_id:'fixture_source',label:'合成测试来源的 AI 创作字段'}]}
});
const page=(items,opts={})=>({ok:true,items,page:1,page_size:24,total:items.length,has_more:false,source_status:'ready',sources_queried:1,source_options:[],...opts});
const suggest=(id,title,scope='catalog')=>({id,kind:'series',scope,title,year:'2026',sub_category:'fixture',match_reason:'title_prefix'});
const sr=(q,scope,items)=>({ok:true,query:q,scope,items,coverage:scope==='ai_short_drama'?'ai_provider_catalog':'cached_catalog',truncated:false});
test('AI admission requires actual source metadata, not title substring',()=>{
 assert.equal(normalizeAiShortItem({id:'1',kind:'series',title:'AI短剧标题（未声明）'}),null);
 assert.equal(normalizeAiShortItem(card('1','标题','candidate')),null);
 const c=card();assert.equal(normalizeAiShortItem({...c,ai_short:{...c.ai_short,evidence:[]}}),null);
 const valid=normalizeAiShortItem(c);assert.equal(valid.id,c.id);assert.equal(valid.kind,'series');assert.equal(valid.ai_short.status,'source_declared');
});
test('stable ids, not titles, determine dedup; route survives collisions',()=>{
 const a=normalizeAiShortItem(card('a','同名虚构短剧'));const b=normalizeAiShortItem(card('b','同名虚构短剧'));
 assert.equal(mergeAiShortItems([a],[b,a]).length,2);
 const invalid={...a,kind:'movie'};assert.equal(mergeAiShortItems([a],[invalid])[0].kind,'series');
 assert.equal(mergeAiShortItems([a],[{...a,ai_short:{...a.ai_short,status:'confirmed'}}])[0].ai_short.status,'confirmed');
});
test('query fields bounded, valid enum only, no alternate catalog route',()=>{
 const q=normalizeAiShortQuery({category:'series',q:'  虚构  ',status:'candidate',source:'fixture_source',sort:'rating',page:-9,page_size:400});
 assert.deepEqual(q,{category:'all',q:'虚构',status:'all',source:'fixture_source',sort:'hot',page:1,page_size:60});
});
test('empty/partial valid; invalid and unavailable distinct; page order checked',()=>{
 const none=normalizeAiShortPage(page([],{source_status:'empty'}),1);assert.equal(none.items.length,0);
 const partial=normalizeAiShortPage(page([card(),{id:'bad',kind:'series',title:'AI'}],{source_status:'partial',has_more:true}),1);
 assert.equal(partial.source_status,'partial');assert.equal(partial.omitted,1);
 assert.throws(()=>normalizeAiShortPage(page([],{source_status:'unavailable'}),1),/unavailable/);
 assert.throws(()=>normalizeAiShortPage(page([card()],{page:2}),1),/invalid/);
});
test('suggestions scope gate and exact ID, no title fallback',()=>{
 const req=suggestionQuery(' 凡 ','ai_short_drama');const one=suggest('ai-short:fixture','凡构虚构短剧','ai_short_drama');
 const result=normalizeSuggestions(sr('凡','ai_short_drama',[one,suggest('other','凡构普通剧'),one]),req);
 assert.equal(result.items.length,1);assert.equal(result.items[0].id,one.id);assert.equal(result.items[0].scope,'ai_short_drama');
 assert.throws(()=>normalizeSuggestions(sr('凡构','ai_short_drama',[one]),req));
 const general=normalizeSuggestions(sr('凡','all',[suggest('fixture','凡构普通剧'),{...one,match_reason:'guess'}]),suggestionQuery('凡'));
 assert.equal(general.items[0].scope,'catalog');assert.equal(general.items.length,1);
});
test('suggestion query uses local coverage, capped and low-quality policy',()=>{
 assert.deepEqual(suggestionQuery(' 文 ','unknown',false),{q:'文',scope:'all',limit:8,offset:0,filter_low_quality:false});
 assert.equal(normalizeSuggestions(sr('凡','all',[]),suggestionQuery('凡')).items.length,0);
 assert.throws(()=>normalizeSuggestions({ok:false,error:'simulated failure'},suggestionQuery('凡')));
});

test('snapshot and incomplete scan evidence survive normalization',()=>{
 const data=normalizeAiShortPage(page([card()],{snapshot_id:'batch-fixture-1',scan_truncated:true}),1);
 assert.equal(data.snapshot_id,'batch-fixture-1');assert.equal(data.scan_truncated,true);
});
test('existing source grants never expose URL and custom/disabled semantics are explicit',()=>{
 const rows=normalizeAiShortSourceConfig({ok:true,sources:[{id:'builtin',name:'合成来源1',enabled:true,url:'https://example.invalid/private'},
   {id:'vod:custom:fixture',name:'合成来源2',enabled:true,is_custom:true},{id:'off',name:'已停用',enabled:false}],
   grants:[{source_id:'vod:custom:fixture',enabled:false,category_id:null,category_name:null}]});
 assert.equal(rows[0].selected,false);assert.equal(rows[1].selected,false);assert.equal(rows[2].enabled,false);
 assert.doesNotMatch(JSON.stringify(rows),/example.invalid|private/);
 rows[0].selected=true;rows[0].category_id='fixture-category';rows[0].category_name='AI 漫剧';
 const grants=makeAiShortGrants(rows);
 assert.deepEqual(grants[0],{source_id:'builtin',enabled:true,category_id:'fixture-category',category_name:'AI 漫剧'});
 assert.equal(grants.length,2);assert.equal(grants[1].enabled,false);
 rows[0].category_name='';assert.throws(()=>makeAiShortGrants(rows),/category pair/);
 rows[0].selected=false;assert.equal(makeAiShortGrants(rows)[0].category_id,null);
 rows[0].selected=true;rows[0].category_name='AI 漫剧';rows[0].category_id='https://example.invalid';
 assert.throws(()=>makeAiShortGrants(rows),/not URL/);
});

test('official watch is restricted to the exact public official watch URL; unsupported metadata stays unplayable',()=>{
 const valid='https://hollywood.ai/watch/fixture-id';
 assert.equal(validOfficialWatchUrl(valid),valid);
 const cctv='https://5gai.cctv.com/2024/04/30/VIDEMFg2fMYhgfIbT5AXqKKM240430.shtml';
 assert.equal(validOfficialWatchUrl(cctv),cctv);
 for(const bad of ['http://hollywood.ai/watch/id','https://hollywood.ai/about','https://other.example/watch/id','https://hollywood.ai@evil.example/watch/x','https://username:password@hollywood.ai/watch/x','https://127.0.0.1/watch/x','https://hollywood.ai/watch/%2fprivate','javascript:alert(1)','https://hollywood.ai/watch/x?x=1','https://hollywood.ai/watch/x#y','https://hollywood.ai/watch/x/other','https://5gai.cctv.com/2024/04/30/VIDEfake.shtml'])assert.equal(validOfficialWatchUrl(bad),null);
 const c=card();
 const admitted=normalizeAiShortItem({...c,ai_short:{...c.ai_short,availability:'official_watch',official_watch_url:valid,official_episode_links:[{episode_id:'fixture-id',number:1,title:'虚构分集',official_watch_url:valid},{episode_id:'bad',number:2,official_watch_url:'https://evil.example/watch/2'}]}});
 assert.equal(admitted.ai_short.availability,'official_watch');assert.equal(admitted.ai_short.official_episode_links.length,1);
 const hashed='ai-short:official:ep:'+'f'.repeat(64);
 const realShape=normalizeAiShortItem({...c,ai_short:{...c.ai_short,availability:'official_watch',official_watch_url:cctv,official_episode_links:[{episode_id:hashed,number:1,title:'虚构分集',official_watch_url:cctv}]}});
 assert.equal(realShape.ai_short.official_episode_links[0].episode_id,hashed);
 const rejected=normalizeAiShortItem({...c,ai_short:{...c.ai_short,availability:'official_watch',official_watch_url:'https://evil.example/watch/x'}});
 assert.equal(rejected.ai_short.availability,'metadata_only');assert.equal(rejected.ai_short.official_watch_url,null);
 assert.equal(normalizeAiShortItem(c).ai_short.availability,'metadata_only');
});
