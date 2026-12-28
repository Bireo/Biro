// Management of existing source grants only. No source URL is accepted or displayed.
const str=v=>typeof v==='string'?v.trim():'';
const idOk=v=>typeof v==='string'&&v.length>0&&v.length<=240&&!/[\u0000-\u001f]/.test(v);
export function normalizeAiShortSourceConfig(payload){
 if(!payload||payload.ok!==true||!Array.isArray(payload.sources)||!Array.isArray(payload.grants))throw new Error('invalid source settings');
 const grants=new Map();
 for(const g of payload.grants){
  if(!idOk(g?.source_id)||typeof g.enabled!=='boolean')continue;
  grants.set(g.source_id,{source_id:g.source_id,enabled:g.enabled,category_id:str(g.category_id)||null,category_name:str(g.category_name)||null});
 }
 const seen=new Set(),rows=[];
 for(const s of payload.sources){
  if(!idOk(s?.id)||!str(s.name)||seen.has(s.id))continue;
  seen.add(s.id);
  const g=grants.get(s.id);
  // Existing enabled custom sources may be auto-recognized by the backend.
  // This read-only representation never creates a new grant.
  const custom=s.is_custom===true||s.id.startsWith('vod:custom:');
  rows.push({id:s.id,name:str(s.name).slice(0,120),enabled:s.enabled===true,is_custom:custom,
    selected:s.enabled===true&&(g?g.enabled:custom),category_id:g?.category_id||'',category_name:g?.category_name||''});
 }
 return rows;
}
export function makeAiShortGrants(rows){
 const grants=[];
 for(const r of rows){
  if(!idOk(r?.id)||r.enabled!==true)continue;
  const category_id=r.selected===true?str(r.category_id):'',category_name=r.selected===true?str(r.category_name):'';
  if(category_id.length>120||category_name.length>80||Boolean(category_id)!==Boolean(category_name))throw new Error('category pair required');
  if(/https?:\/\//i.test(category_id)||/https?:\/\//i.test(category_name))throw new Error('category identifier, not URL');
  grants.push({source_id:r.id,enabled:r.selected===true,category_id:category_id||null,category_name:category_name||null});
 }
 return grants;
}
