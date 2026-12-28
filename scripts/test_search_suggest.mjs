import assert from 'node:assert/strict';
import { performance } from 'node:perf_hooks';
import { CatalogSuggestionIndex, normalizeSuggestionTitle, catalogSuggestionEntry, staticSuggestionResponse } from '../apps/cinema_web/search-suggest-index.js';
const entry = (id, title, heat=0, rest={}) => ({id,title,heat,kind:'anime',scope:'catalog',aliases:[],trusted_pinyin:[],low_quality:false,...rest});
function fixture() {
  const i = new CatalogSuggestionIndex();
  [
    entry('a','凡人修仙传',2), entry('b','凡人修仙传 第二季',9999), entry('c','凡人之路',10),
    entry('d','不凡旅途',99), entry('e','另一部作品',10000), entry('f','凡心',1),
    entry('ai1','凡人的实验',10000,{kind:'series',scope:'ai_short_drama'}),
  ].forEach(x => assert.equal(i.upsert(x),true));
  return i;
}
const i=fixture(), search=q=>i.search(q);
assert.deepEqual(['凡','凡人','凡人修','凡人修仙传'].map(q=>search(q).total),[5,3,2,2]);
assert(search('凡').items.some(x=>x.id==='a'));
assert.equal(search('凡人修').items[0].id,'a');
assert.deepEqual(search('凡人修仙传').items.map(x=>[x.id,x.match_reason]),[['a','exact_title'],['b','title_prefix']]);
assert.equal(search('凡').items.at(-1).match_reason,'title_contains');
assert.deepEqual(i.search('凡',{scope:'ai_short_drama'}).items.map(x=>x.id),['ai1']);
assert.equal(i.search('不存在的测试词').total,0); assert.equal(i.search(' ！ ／ ').total,0);
assert.equal(i.search('fanren').total,0);
assert(i.upsert(entry('x','云图',2,{aliases:['Ｃｌｏｕｄ Atlas'],trusted_pinyin:['yun tu']})));
assert.equal(search('cloud-atlas').items[0].match_reason,'exact_alias');
assert.equal(search('yuntu').items[0].match_reason,'exact_pinyin');
assert.equal(normalizeSuggestionTitle('第 ２ 季'),'第2季');
assert.notEqual(normalizeSuggestionTitle('2021'),normalizeSuggestionTitle('1984'));
assert.notEqual(normalizeSuggestionTitle('C++'),normalizeSuggestionTitle('C'));
assert(i.upsert(entry('bad','凡人修仙传',999999,{low_quality:true})));
assert.equal(search('凡人修仙传').items[0].id,'a');
assert.equal(i.search('凡人修仙传',{filter_low_quality:false}).items[0].id,'bad');
assert(i.upsert(entry('a','凡人修仙传',2)));
assert(i.upsert(entry('v1','鹤',2,{canonical_identity:'imdb:tt123'})));
assert(i.upsert(entry('v2','鹤',1,{canonical_identity:'imdb:tt123'})));
assert(i.upsert(entry('v3','鹤',5)));
assert.deepEqual(search('鹤').items.map(x=>x.id),['v3','v1']);
const a=i.search('凡',{limit:2}), b=i.search('凡',{limit:2,offset:2});
assert.deepEqual([...a.items,...b.items],search('凡').items.slice(0,4));
assert(a.has_more&&b.has_more);
assert.equal(i.search('凡',{offset:5}).items.length,0);
assert.throws(()=>i.search('字'.repeat(129)),{code:'query_too_long'});
assert.throws(()=>i.search('凡\n'),{code:'invalid_query'});
assert.throws(()=>i.search('凡',{scope:'bad'}),{code:'invalid_scope'});
assert.throws(()=>i.search('凡',{limit:21}),{code:'invalid_limit'});
assert.throws(()=>i.search('凡',{offset:201}),{code:'invalid_offset'});
const cap=new CatalogSuggestionIndex(2);
for(const e of [entry('a','凡甲'),entry('b','凡乙'),entry('c','凡丙')]) assert(cap.upsert(e));
assert.equal(cap.size,2); assert.equal(cap.search('凡').truncated,true);
assert(!cap.search('凡').items.some(x=>x.id==='a'));
assert.equal(cap.remove('catalog','anime','b'),true);
assert.equal(cap.search('凡').total,1); cap.clear(); assert.equal(cap.search('凡').truncated,false);
assert(!i.upsert(entry('bad-bidi','凡\u202e人')));
assert.throws(()=>i.search('凡\u202e'),{code:'invalid_query'});
assert(i.upsert(entry('rtl','مرحبا بالعالم')));
assert.equal(i.search('مرحبا').items[0].id,'rtl');
assert(i.upsert(entry('marked','另外\u200f作品')));
assert.equal(i.search('另外作品').items[0].matched_text,'另外\u200f作品');
assert.equal(normalizeSuggestionTitle('👩‍💻'),'👩‍💻');
assert(!i.upsert(entry('https://invalid.example/','凡人')));
assert(!i.upsert(entry('path','C:\\private\\secret')));
const fields=catalogSuggestionEntry({id:'safe',title:'真实作品',kind:'anime',original_title:'Original',
  poster_url:'https://example.invalid/x',streams:[{url:'https://token.invalid/secret'}],
  pinyin:['invented'],aliases:['unverified'],overview:'private data',heat_score:5,year:2024});
assert.equal(catalogSuggestionEntry({id:'local',title:'私有素材',kind:'movie',local_path:'E:\\private'}),null);
assert.equal(catalogSuggestionEntry({id:'blocked',title:'凡人',kind:'series',sub_category:'AI短剧'}),null);
assert.equal(fields.year,'2024'); assert.deepEqual(fields.aliases,['Original']); assert.deepEqual(fields.trusted_pinyin,[]);
i.upsert(fields);
const safe=staticSuggestionResponse(i,new URLSearchParams({q:'Original',scope:'all',filter_low_quality:'true'}));
assert.equal(safe.ok,true); assert.equal(safe.coverage,'static_catalog');
assert.equal(safe.items[0].id,'safe'); assert.equal(safe.items[0].match_reason,'exact_alias');
assert.deepEqual(Object.keys(safe.items[0]).sort(),['id','kind','match_reason','matched_text','scope','sub_category','title','year'].sort());
assert(!JSON.stringify(safe).includes('private')); assert(!JSON.stringify(safe).includes('token.invalid'));
assert.equal(staticSuggestionResponse(i,new URLSearchParams('limit=0')).error,'invalid_limit');
assert.equal(staticSuggestionResponse(i,new URLSearchParams('offset=-1')).error,'invalid_offset');
assert.equal(staticSuggestionResponse(i,new URLSearchParams('filter_low_quality=wat')).error,'invalid_filter_low_quality');
let networkCalls=0;
const prevFetch=globalThis.fetch; globalThis.fetch=()=>{networkCalls++;throw Error('no network allowed')};
try {
  for(const q of ['凡','凡人','凡人修','凡人修仙传','无匹配']) staticSuggestionResponse(i,new URLSearchParams({q}));
} finally { globalThis.fetch=prevFetch; }
assert.equal(networkCalls,0);
const large = new CatalogSuggestionIndex();
for(let k=0;k<20000;k++) large.upsert(entry('fixture-'+k, k%200===0?'凡甲作品 '+k:'普通作品 '+k,k%100));
const times=[];
for(let k=0;k<15;k++){ let start=performance.now(); const d=large.search('凡'); times.push(performance.now()-start); assert.equal(d.total,100); }
times.sort((a,b)=>a-b);
console.log('PASS: local-only search ranking, progressive CJK exact, privacy, scopes, deterministic bounds, aliases and no invented pinyin.');
console.log('20000-entry synthetic query fixture median ms',times[7].toFixed(2),'max ms',times.at(-1).toFixed(2), '(not production SLA)');
