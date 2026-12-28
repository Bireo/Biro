// Same-origin, local-index suggestions; independent from the full-search request.
// No typeahead query is sent to media providers or third-party services.
export const SEARCH_SUGGEST_ENDPOINT='/api/search/suggest';
const REASONS=Object.freeze({exact_title:'标题完全匹配',title_prefix:'标题开头匹配',title_contains:'标题包含',exact_alias:'别名匹配',alias_prefix:'别名开头匹配',alias_contains:'别名包含',exact_pinyin:'拼音匹配',pinyin_prefix:'拼音开头匹配',pinyin_contains:'拼音包含'});
const COVERAGE=Object.freeze({cached_catalog:'已收录目录',static_catalog:'本地静态目录',ai_provider_catalog:'AI 短剧已收录目录'});
const own=(o,k)=>Object.prototype.hasOwnProperty.call(o,k);
const safe=(v,len)=>typeof v==='string'?v.trim().slice(0,len):'';
const idOk=v=>typeof v==='string'&&v.length>0&&v.length<=240&&!/[\u0000-\u001f]/.test(v);
const scopeOf=s=>s==='ai_short_drama'?'ai_short_drama':'all';
export function suggestionQuery(q,scope='all',filterLowQuality=true) {
 return {q:safe(q,120),scope:scopeOf(scope),limit:8,offset:0,filter_low_quality:Boolean(filterLowQuality)};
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
  items.push({id:raw.id,kind:raw.kind,scope:itemScope,title:safe(raw.title,200),year:safe(raw.year,12)||null,sub_category:safe(raw.sub_category,40)||null,match_reason:raw.match_reason,matched_text:safe(raw.matched_text,100)||null});
  if(items.length>=request.limit)break;
 }
 return {items,coverage:payload.coverage,truncated:payload.truncated===true||payload.has_more===true};
}
export function createSearchSuggest({input,container,fetchSuggestions,onSelect,scope='all',available=()=>true,filterLowQuality=()=>true,debounceMs=180}={}) {
 if(!input?.ownerDocument||!container||typeof fetchSuggestions!=='function'||typeof onSelect!=='function')throw new TypeError('search suggestion adapters required');
 const doc=input.ownerDocument;const prefix=container.id||input.id+'Suggest';
 let timer=null,inflight=null,seq=0,active=-1,items=[],composing=false,destroyed=false,visible=false;
 let currentScope=scopeOf(scope),lastState='idle',lastRequest=null;
 const list=doc.createElement('div');list.id=prefix+'List';list.className='biro-suggest-list';list.setAttribute('role','listbox');list.setAttribute('aria-label','搜索建议');
 const status=doc.createElement('div');status.id=prefix+'Status';status.className='biro-suggest-status';status.setAttribute('role','status');status.setAttribute('aria-live','polite');
 container.classList.add('biro-suggest');container.replaceChildren(status,list);container.hidden=true;
 input.setAttribute('role','combobox');input.setAttribute('aria-autocomplete','list');input.setAttribute('aria-haspopup','listbox');input.setAttribute('aria-controls',list.id);input.setAttribute('aria-expanded','false');
 function invalidate(){seq++;if(timer!==null)clearTimeout(timer);timer=null;inflight?.abort();inflight=null;}
 function clearActive(){active=-1;input.removeAttribute('aria-activedescendant');for(const option of list.children)option.setAttribute('aria-selected','false');}
 function show(state,message,newItems=[]){
  if(destroyed)return;
  lastState=state;items=newItems;clearActive();list.replaceChildren();
  visible=state!=='idle';container.hidden=!visible;input.setAttribute('aria-expanded',String(visible));
  list.setAttribute('aria-busy',String(state==='loading'));status.textContent=message;
  for(const [index,item] of items.entries()){
   const option=doc.createElement('div');option.id=prefix+'Option'+index;option.className='biro-suggest-option';
   option.setAttribute('role','option');option.setAttribute('aria-selected','false');option.dataset.suggestIndex=String(index);
   const title=doc.createElement('span');title.className='biro-suggest-title';title.textContent=item.title;
   const meta=doc.createElement('span');meta.className='biro-suggest-meta';
   meta.textContent=[item.year,item.sub_category,REASONS[item.match_reason],item.matched_text&&item.matched_text!==item.title?'匹配：'+item.matched_text:null].filter(Boolean).join(' · ');
   option.append(title,meta);list.append(option);
  }
 }
 function dismiss(){invalidate();lastRequest=null;show('idle','');}
 function setActive(index){if(!items.length)return;active=(index+items.length)%items.length;
  for(const [i,option] of Array.from(list.children).entries())option.setAttribute('aria-selected',String(i===active));
  const selected=list.children[active];input.setAttribute('aria-activedescendant',selected.id);selected.scrollIntoView?.({block:'nearest'});}
 function select(index){
  const item=items[index];if(!item)return;
  input.value=item.title;dismiss();
  Promise.resolve().then(()=>onSelect(item)).catch(()=>show('error','无法打开该条资源，请重试或提交完整搜索。'));
 }
 function schedule(){
  if(destroyed||composing)return;
  invalidate();
  const query=suggestionQuery(input.value,currentScope,filterLowQuality());lastRequest=query;
  if(!query.q||!available()){show('idle','');return;}
  const ticket=seq;
  show('loading','正在查询本地已收录目录…');
  timer=setTimeout(async()=>{
   timer=null;if(destroyed||ticket!==seq)return;
   const ac=new AbortController();inflight=ac;
   try{
    const response=await fetchSuggestions(query,ac.signal);
    if(destroyed||ticket!==seq||ac.signal.aborted)return;
    const result=normalizeSuggestions(response,query);
    if(!result.items.length)show('empty','暂无匹配的已收录标题，可提交完整搜索。');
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
 function onPointer(e){if(e.target.closest?.('[data-suggest-index]'))e.preventDefault();}
 function onClick(e){const option=e.target.closest?.('[data-suggest-index]');if(option&&list.contains(option)){e.preventDefault();select(Number(option.dataset.suggestIndex));}}
 function onBlur(e){if(!container.contains(e.relatedTarget))dismiss();}
 input.addEventListener('input',onInput);
 input.addEventListener('compositionstart',onCompositionStart);
 input.addEventListener('compositionend',onCompositionEnd);
 input.addEventListener('keydown',keydown,true);
 input.addEventListener('blur',onBlur);
 list.addEventListener('pointerdown',onPointer);
 list.addEventListener('click',onClick);
 return {dismiss,refresh:schedule,setScope(s){const next=scopeOf(s);if(next!==currentScope){currentScope=next;dismiss();}},
   getState(){return {state:lastState,active,items:items.slice(),query:lastRequest?{...lastRequest}:null};},
   destroy(){dismiss();destroyed=true;input.removeEventListener('input',onInput);input.removeEventListener('compositionstart',onCompositionStart);input.removeEventListener('compositionend',onCompositionEnd);input.removeEventListener('keydown',keydown,true);input.removeEventListener('blur',onBlur);list.removeEventListener('pointerdown',onPointer);list.removeEventListener('click',onClick);
    for(const attr of ['role','aria-autocomplete','aria-haspopup','aria-controls','aria-expanded','aria-activedescendant'])input.removeAttribute(attr);container.replaceChildren();}};
}
