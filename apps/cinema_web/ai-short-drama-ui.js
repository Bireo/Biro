// Dedicated AI short-drama view. Classification and playback identity are provided
// by the backend. Never infer AI production from wording in a title or description.
export const AI_SHORT_ROUTE='ai_short_drama';
export const AI_SHORT_ENDPOINT='/api/ai-short-dramas';
export const AI_SHORT_CATEGORIES=Object.freeze({all:'全部',live_action:'AI真人剧',comic:'AI漫剧',animation:'AI动画',unknown:'其他'});
export const AI_SHORT_EVIDENCE=Object.freeze({all:'全部',source_declared:'来源标注',confirmed:'已确认'});
export const AI_SHORT_SORTS=Object.freeze({hot:'综合热度',newest:'最新收录',title:'标题排序'});
const DEFAULTS=Object.freeze({category:'all',q:'',status:'all',source:'all',sort:'hot',page:1,page_size:24});
const owns=(obj,key)=>Object.prototype.hasOwnProperty.call(obj,key);
const str=x=>typeof x==='string'?x.trim():'';
const validId=x=>typeof x==='string'&&x.length>0&&x.length<=240&&!/[\u0000-\u001f]/.test(x);
const num=x=>Number.isSafeInteger(x)&&x>=0?x:null;
const pick=(obj,key,alt)=>typeof key==='string'&&owns(obj,key)?key:alt;
function text(x,max=200){return str(x).slice(0,max);}
// Mirrors the curated backend CCTV episode allowlist (not a general domain allow).
const CCTV_EPISODES=new Set([
 'VIDEMFg2fMYhgfIbT5AXqKKM240430','VIDE25Pe5uwSgWYEzRCNmAqM240430',
 'VIDEhT2Qk1ovU2SUPNVLQTzB240430','VIDEnB0hJgdoEZHH3jphlHfX240430',
 'VIDElr1V1YXXKPRWxQqf4RI2240430','VIDEEWkc5zIFUHFSdd01SWWu240430'
].map(id=>'https://5gai.cctv.com/2024/04/30/'+id+'.shtml'));
export function validOfficialWatchUrl(value){
  if(typeof value!=='string'||value.length>512)return null;
  if(/^https:\/\/hollywood\.ai\/watch\/[A-Za-z0-9_-]{1,180}$/.test(value)||CCTV_EPISODES.has(value))return value;
  return null;
}
function officialEpisodeId(url){return url.split('/').at(-1)?.replace(/\.shtml$/,'')||'';}
export function normalizeAiShortQuery(query={}) {
  return {category:pick(AI_SHORT_CATEGORIES,query.category,'all'),q:text(query.q,120),
    status:pick(AI_SHORT_EVIDENCE,query.status,'all'),
    source:validId(query.source)?query.source:'all',sort:pick(AI_SHORT_SORTS,query.sort,'hot'),
    page:Math.max(1,Math.min(10000,num(query.page)??1)),page_size:Math.max(1,Math.min(60,num(query.page_size)??24))};
}
export function normalizeAiShortItem(raw) {
  const a=raw?.ai_short;
  // This is defense in depth, not a second taxonomy engine. Uncertain promotional
  // keywords or regular short dramas must not pass simply because they look similar.
  if (!validId(raw?.id)||!validId(raw?.kind)||!text(raw?.title)
      ||!a||!['source_declared','confirmed'].includes(a.status)
      ||!['strong','moderate'].includes(a.confidence)) return null;
  const evidence=Array.isArray(a.evidence)?a.evidence.filter(e=>validId(e?.source_id)&&text(e?.kind)&&text(e?.label)).map(e=>({
    source_id:e.source_id,kind:text(e.kind,80),label:text(e.label,120)
  })):[];
  if(!evidence.length)return null;
  const category=pick(AI_SHORT_CATEGORIES,a.category,'unknown');
  // Never change raw.kind / id: detail, favorites, and episode history depend on
  // exactly the existing backing media route and canonical identity.
  const official=a.availability==='official_watch'?validOfficialWatchUrl(a.official_watch_url):null;
  const availability=a.availability==='native_source'?'native_source':official?'official_watch':'metadata_only';
  const official_episode_links=official&&Array.isArray(a.official_episode_links)?a.official_episode_links.flatMap(e=>{
    const url=validOfficialWatchUrl(e?.official_watch_url);return url&&validId(e.episode_id)&&(officialEpisodeId(url)===e.episode_id||/^ai-short:official:ep:[0-9a-f]{64}$/.test(e.episode_id))&&Number.isSafeInteger(e.number)&&e.number>0?[{episode_id:e.episode_id,number:e.number,title:text(e.title,120),official_watch_url:url}]:[];
  }):[];
  return {...raw,ai_short:{status:a.status,category:category==='all'?'unknown':category,
    confidence:a.confidence,source_count:num(a.source_count),evidence,availability,official_watch_url:official,official_episode_links,
    rights_note:text(a.rights_note,260)||null,creator:text(a.creator,180)||null,stale:a.stale===true,numbering_ambiguous:a.numbering_ambiguous===true}};
}
export function normalizeAiShortPage(payload,expectedPage) {
  if(!payload||payload.ok!==true||!Array.isArray(payload.items)||payload.page!==expectedPage
    ||typeof payload.has_more!=='boolean'||!['ready','empty','unavailable','partial'].includes(payload.source_status)){
    throw new Error('invalid catalog response');
  }
  if(payload.source_status==='unavailable') throw new Error('catalog unavailable');
  const items=[],seen=new Set();let omitted=0;
  for(const raw of payload.items) {
    const card=normalizeAiShortItem(raw);
    if(!card){omitted++;continue;}
    if(!seen.has(card.id)){items.push(card);seen.add(card.id);}
  }
  const source_options=[];const seenSources=new Set(['all']);
  for(const row of Array.isArray(payload.source_options)?payload.source_options:[]) {
    if(!validId(row?.id)||!text(row?.label)||seenSources.has(row.id))continue;
    seenSources.add(row.id);source_options.push({id:row.id,label:text(row.label,80)});
  }
  return {items,omitted,page:payload.page,page_size:num(payload.page_size),total:num(payload.total),
    has_more:payload.has_more,source_status:payload.source_status,sources_queried:num(payload.sources_queried),
    classified_count:num(payload.classified_count),source_options,
    snapshot_id:validId(payload.snapshot_id)?payload.snapshot_id:null,scan_truncated:payload.scan_truncated===true};
}
// Stable IDs only. Never merge distinct works solely by translated title/year.
export function mergeAiShortItems(previous,incoming) {
  const all=new Map(previous.map(c=>[c.id,c]));
  for(const c of incoming) {
    if(!all.has(c.id)) all.set(c.id,c);
    // Backend owns source reconciliation; don't add counts from repeated pages.
    else {
      const prior=all.get(c.id);
      if(prior.kind!==c.kind)continue; // inconsistent identity, keep the earlier real route
      if(prior.ai_short?.status==='source_declared'&&c.ai_short.status==='confirmed')all.set(c.id,c);
    }
  }
  return Array.from(all.values());
}
