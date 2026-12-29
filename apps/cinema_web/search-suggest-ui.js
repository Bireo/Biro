// Same-origin, local-index suggestions; independent from the full-search request.
// No typeahead query is sent to media providers or third-party services.
export const SEARCH_SUGGEST_ENDPOINT='/api/search/suggest';
const REASONS=Object.freeze({exact_title:'标题完全匹配',title_prefix:'标题开头匹配',title_contains:'标题包含',exact_alias:'别名匹配',alias_prefix:'别名开头匹配',alias_contains:'别名包含',exact_pinyin:'拼音匹配',pinyin_prefix:'拼音开头匹配',pinyin_contains:'拼音包含'});
const COVERAGE=Object.freeze({cached_catalog:'已收录目录',static_catalog:'本地静态目录',ai_provider_catalog:'AI 短剧已收录目录'});
const own=(o,k)=>Object.prototype.hasOwnProperty.call(o,k);
const safe=(v,len)=>typeof v==='string'?v.trim().slice(0,len):'';
const idOk=v=>typeof v==='string'&&v.length>0&&v.length<=240&&!/[\u0000-\u001f]/.test(v);
const scopeOf=s=>s==='ai_short_drama'?'ai_short_drama':'all';
const KIND_LABEL=Object.freeze({movie:'电影',series:'剧集',anime:'动漫',variety:'综艺',ai_short_drama:'AI短剧'});
function safeSuggestionSourceLabel(value){
 if(typeof value!=='string'||!value.trim()||Array.from(value).length>32||/[\u0000-\u001f\u007f-\u009f\u202a-\u202e\u2066-\u2069\/@?#=.\\]/u.test(value)||/token|password|authorization|api_key|apikey|bearer|secret|密码|令牌/i.test(value))return null;
 return value.trim();
}

export function suggestionQuery(q,scope='all',filterLowQuality=true,limit=8) {
 return {q:safe(q,120),scope:scopeOf(scope),limit:Math.max(1,Math.min(25,Math.trunc(Number(limit)||8))),offset:0,filter_low_quality:Boolean(filterLowQuality)};
}
export function normalizeSuggestions(payload,request) {
 if(!payload||payload.ok!==true||payload.query!==request.q||payload.scope!==request.scope
   ||!own(COVERAGE,payload.coverage)||!Array.isArray(payload.items))throw new Error('invalid local suggestion response');
 const items=[],seen=new Set();
 for(const raw of payload.items){
  if(!idOk(raw?.id)||!idOk(raw?.kind)||!safe(raw?.title,200)||!own(REASONS,raw?.match_reason))continue;
  if(request.scope==='ai_short_drama'&&raw.scope!=='ai_short_drama')continue;
  const itemScope=raw.scope==='ai_short_drama'?'ai_short_drama':raw.scope==='catalog'||raw.scope==null?'catalog':null;
  if(!itemScope)continue;
  const key=raw.kind+'\u001f'+raw.id;if(seen.has(key))continue;seen.add(key);
  items.push({id:raw.id,kind:raw.kind,scope:itemScope,title:safe(raw.title,200),year:/^(18[8-9]\d|19\d{2}|20\d{2}|2100)$/.test(String(raw.year??''))?String(raw.year):null,sub_category:safe(raw.sub_category,40)||null,source_label:safeSuggestionSourceLabel(raw.source_label),cover_url:typeof raw.cover_url==='string'&&(raw.cover_url.startsWith('/api/img?')||raw.cover_url.startsWith('/assets/'))&&raw.cover_url.length<=4096&&!/[\u0000-\u001f]/u.test(raw.cover_url)?raw.cover_url:null,match_reason:raw.match_reason,matched_text:safe(raw.matched_text,100)||null});
  if(items.length>=request.limit)break;
 }
 return {items,coverage:payload.coverage,truncated:payload.truncated===true||payload.has_more===true};
}
export function createSearchSuggest({input,container,fetchSuggestions,onSelect,scope='all',available=()=>true,filterLowQuality=()=>true,debounceMs=180,limit=8,resolveCover=()=>'',onStateChange=()=>{}}={}) {
 if(!input?.ownerDocument||!container||typeof fetchSuggestions!=='function'||typeof onSelect!=='function')throw new TypeError('search suggestion adapters required');
 const doc=input.ownerDocument;const prefix=container.id||input.id+'Suggest';
 let timer=null,inflight=null,seq=0,active=-1,items=[],composing=false,destroyed=false,visible=false;
 let currentScope=scopeOf(scope),lastState='idle',lastRequest=null,pointerInList=false;
 const list=doc.createElement('div');list.id=prefix+'List';list.className='biro-suggest-list island-mini-list';list.setAttribute('role','listbox');list.setAttribute('aria-label','搜索建议');
 const status=doc.createElement('div');status.id=prefix+'Status';status.className='biro-suggest-status';status.setAttribute('role','status');status.setAttribute('aria-live','polite');
 container.classList.add('biro-suggest','biro-suggest-cards');container.replaceChildren(status,list);container.hidden=true;
 input.setAttribute('role','combobox');input.setAttribute('aria-autocomplete','list');input.setAttribute('aria-haspopup','listbox');input.setAttribute('aria-controls',list.id);input.setAttribute('aria-expanded','false');
 function invalidate(){seq++;if(timer!==null)clearTimeout(timer);timer=null;inflight?.abort();inflight=null;}
 function clearActive(){active=-1;input.removeAttribute('aria-activedescendant');for(const option of list.children)option.setAttribute('aria-selected','false');}
 function show(state,message,newItems=[]){
  if(destroyed)return;
  lastState=state;items=newItems;clearActive();list.replaceChildren();
  visible=state!=='idle';container.hidden=!visible;container.dataset.suggestState=state;input.setAttribute('aria-expanded',String(visible));
  list.setAttribute('aria-busy',String(state==='loading'));status.textContent=message;list.scrollTop=0;
  const titleCounts=new Map(),sameDisplayCounts=new Map(),seenDisplay=new Map();
  const kindLabel=item=>item.sub_category||KIND_LABEL[item.kind]||'';
  const groupKey=item=>JSON.stringify([item.title,item.year,kindLabel(item),item.source_label]);
  for(const item of items){titleCounts.set(item.title,(titleCounts.get(item.title)||0)+1);const key=groupKey(item);sameDisplayCounts.set(key,(sameDisplayCounts.get(key)||0)+1);}
  for(const [index,item] of items.entries()){
   const option=doc.createElement('div');option.id=prefix+'Option'+index;option.className='island-mini-row biro-suggest-option';
   option.setAttribute('role','option');option.setAttribute('aria-selected','false');option.dataset.suggestIndex=String(index);
   const thumb=doc.createElement('div');thumb.className='island-mini-thumb';
   const fallback=doc.createElement('div');fallback.className='poster-fallback-art biro-suggest-thumb-fallback';fallback.setAttribute('aria-hidden','true');
   const glyph=doc.createElementNS('http://www.w3.org/2000/svg','svg');glyph.setAttribute('viewBox','0 0 24 24');glyph.setAttribute('width','17');glyph.setAttribute('height','17');glyph.setAttribute('fill','none');glyph.setAttribute('stroke','currentColor');glyph.setAttribute('stroke-width','1.6');
   const outline=doc.createElementNS('http://www.w3.org/2000/svg','rect');outline.setAttribute('x','4');outline.setAttribute('y','4');outline.setAttribute('width','16');outline.setAttribute('height','16');outline.setAttribute('rx','3');glyph.append(outline);fallback.append(glyph);thumb.append(fallback);
   const cover=resolveCover(item)||'';
   if(typeof cover==='string'&&cover.startsWith('/')&&!cover.startsWith('//')&&!/[\u0000-\u001f]/u.test(cover)){
     const img=doc.createElement('img');img.className='poster-img';img.alt='';img.loading='lazy';img.decoding='async';img.addEventListener('load',()=>img.classList.add('loaded'));img.addEventListener('error',()=>img.remove());img.src=cover;thumb.append(img);
   }
   const info=doc.createElement('div');info.className='island-mini-info';
   const title=doc.createElement('div');title.className='island-mini-title biro-suggest-title';title.textContent=item.title;
   const meta=doc.createElement('div');meta.className='island-mini-sub biro-suggest-meta';
   const duplicate=titleCounts.get(item.title)>1,key=groupKey(item),sameCount=sameDisplayCounts.get(key)||0;
   const ord=(seenDisplay.get(key)||0)+1;seenDisplay.set(key,ord);
   meta.textContent=[item.year,kindLabel(item),duplicate?item.source_label:null,duplicate&&sameCount>1?`独立条目 ${ord}/${sameCount}`:null].filter(Boolean).join(' · ');
   option.title=[item.title,meta.textContent,REASONS[item.match_reason]].filter(Boolean).join(' · ');
   info.append(title,meta);option.append(thumb,info);list.append(option);
  }
  onStateChange(state);
 }
 function dismiss(){invalidate();lastRequest=null;show('idle','');}
 function setActive(index){if(!items.length)return;active=(index+items.length)%items.length;
  for(const [i,option] of Array.from(list.children).entries())option.setAttribute('aria-selected',String(i===active));
  const selected=list.children[active];input.setAttribute('aria-activedescendant',selected.id);
  const outer=list.getBoundingClientRect(),row=selected.getBoundingClientRect();if(row.top<outer.top)list.scrollTop+=row.top-outer.top;else if(row.bottom>outer.bottom)list.scrollTop+=row.bottom-outer.bottom;}
 function select(index){
  const item=items[index];if(!item)return;
  input.value=item.title;dismiss();
  Promise.resolve().then(()=>onSelect(item)).catch(()=>show('error','无法打开该条资源，请重试或提交完整搜索。'));
 }
 function schedule(){
  if(destroyed||composing)return;
  invalidate();
  const query=suggestionQuery(input.value,currentScope,filterLowQuality(),limit);lastRequest=query;
  if(!query.q||!available()){show('idle','');return;}
  const ticket=seq;
  show('loading','加载中…');
  timer=setTimeout(async()=>{
   timer=null;if(destroyed||ticket!==seq)return;
   const ac=new AbortController();inflight=ac;
   try{
    const response=await fetchSuggestions(query,ac.signal);
    if(destroyed||ticket!==seq||ac.signal.aborted)return;
    const result=normalizeSuggestions(response,query);
    if(!result.items.length)show('empty','暂无匹配，可完整搜索。');
    else show('ready',COVERAGE[result.coverage]+' · '+result.items.length+' 条建议'+(result.truncated?'（仅显示部分）':''),result.items);
   }catch{
    if(!destroyed&&ticket===seq&&!ac.signal.aborted)show('error','联想暂不可用，不影响完整搜索。');
   }finally{if(ticket===seq)inflight=null;}
  },Math.max(0,Math.min(1000,Number(debounceMs)||0)));
 }
 function onInput(e){if(!composing&&!e.isComposing)schedule();}
 function onCompositionStart(){composing=true;dismiss();}
 function onCompositionEnd(){composing=false;schedule();}
 function consume(e){e.preventDefault();e.stopImmediatePropagation();}
 function keydown(e){
  if(e.isComposing||composing||e.keyCode===229){if(e.key==='Enter')e.stopImmediatePropagation();return;}
  if(e.key==='ArrowDown'&&visible&&items.length){consume(e);setActive(active<0?0:active+1);}
  else if(e.key==='ArrowUp'&&visible&&items.length){consume(e);setActive(active<0?items.length-1:active-1);}
  else if(e.key==='Enter'&&visible&&active>=0){consume(e);select(active);}
  else if(e.key==='Escape'&&visible){consume(e);dismiss();}
  else if(e.key==='Tab'&&visible)dismiss();
 }
 function onPointer(e){if(e.target.closest?.('[data-suggest-index]')){pointerInList=true;if(e.pointerType!=='touch')e.preventDefault();}}
 function resetPointer(){setTimeout(()=>{pointerInList=false;},80);}
 function onClick(e){const option=e.target.closest?.('[data-suggest-index]');if(option&&list.contains(option)){e.preventDefault();e.stopPropagation();select(Number(option.dataset.suggestIndex));}}
 function onBlur(e){if(!pointerInList&&!container.contains(e.relatedTarget))dismiss();}
 input.addEventListener('input',onInput);
 input.addEventListener('compositionstart',onCompositionStart);
 input.addEventListener('compositionend',onCompositionEnd);
 input.addEventListener('keydown',keydown,true);
 input.addEventListener('blur',onBlur);
 list.addEventListener('pointerdown',onPointer);doc.addEventListener('pointerup',resetPointer,true);doc.addEventListener('pointercancel',resetPointer,true);
 list.addEventListener('click',onClick);
 return {dismiss,refresh:schedule,setScope(s){const next=scopeOf(s);if(next!==currentScope){currentScope=next;dismiss();}},
   getState(){return {state:lastState,active,items:items.slice(),query:lastRequest?{...lastRequest}:null};},
   destroy(){dismiss();destroyed=true;input.removeEventListener('input',onInput);input.removeEventListener('compositionstart',onCompositionStart);input.removeEventListener('compositionend',onCompositionEnd);input.removeEventListener('keydown',keydown,true);input.removeEventListener('blur',onBlur);list.removeEventListener('pointerdown',onPointer);doc.removeEventListener('pointerup',resetPointer,true);doc.removeEventListener('pointercancel',resetPointer,true);list.removeEventListener('click',onClick);
    for(const attr of ['role','aria-autocomplete','aria-haspopup','aria-controls','aria-expanded','aria-activedescendant'])input.removeAttribute(attr);container.replaceChildren();}};
}
