// Same ordinal page grouping as the desktop player (16 items/page by default).
// Selection of a displayed episode must resolve a stable identity in the latest
// list before handing its actual index to the playback dispatcher.
export const MOBILE_EPISODE_GROUP_SIZE=16;
export function buildMobileEpisodeChunks(total,chunkSize=MOBILE_EPISODE_GROUP_SIZE,reverse=false){
  const count=Number.isSafeInteger(total)&&total>0?total:0;
  const size=Number.isSafeInteger(chunkSize)&&chunkSize>0?chunkSize:MOBILE_EPISODE_GROUP_SIZE;
  const indices=Array.from({length:count},(_,i)=>i);if(reverse)indices.reverse();
  const chunks=[];
  for(let at=0;at<count;at+=size){
    const values=indices.slice(at,at+size),first=values[0]+1,last=values.at(-1)+1;
    chunks.push({label:first===last?String(first):first+'-'+last,indices:values});
  }
  return chunks;
}
const usableId=id=>(typeof id==='string'&&id.length>0&&id.length<=320&&!/[\u0000-\u001f]/.test(id))||Number.isSafeInteger(id);
export function episodeIdentity(ep){
  if(usableId(ep?.id))return 'id:'+String(ep.id);
  const no=ep?.episode,season=ep?.season,title=typeof ep?.title==='string'?ep.title.trim().slice(0,160):'';
  if((no!==undefined&&no!==null)||title)return 'legacy:'+JSON.stringify([season??null,no??null,title]);
  return null;
}
export function resolveEpisodeIndex(episodes,key){
  if(!Array.isArray(episodes)||typeof key!=='string'||!key)return -1;
  let idx=-1;
  for(let i=0;i<episodes.length;i++)if(episodeIdentity(episodes[i])===key){
    if(idx>=0)return -1; // never pick one of two ambiguous identities
    idx=i;
  }
  return idx;
}
export function selectMobileEpisodeGroup({episodes=[],currentIndex=0,mediaId='',reverse=false,previous=null,reopen=false,pageOverride=null,buildChunks=buildMobileEpisodeChunks}={}){
  const eps=Array.isArray(episodes)?episodes:[];
  let chunks;try{chunks=buildChunks(eps.length,MOBILE_EPISODE_GROUP_SIZE,Boolean(reverse));}catch{chunks=null;}
  // Adapter callers can only provide complete index partitions.
  const all=Array.isArray(chunks)?chunks.flatMap(c=>Array.isArray(c?.indices)?c.indices:[]):[];
  if(!Array.isArray(chunks)||chunks.some(c=>!Array.isArray(c?.indices))||all.length!==eps.length||new Set(all).size!==eps.length||all.some(i=>!Number.isSafeInteger(i)||i<0||i>=eps.length))
    chunks=buildMobileEpisodeChunks(eps.length,MOBILE_EPISODE_GROUP_SIZE,Boolean(reverse));
  const index=Number.isSafeInteger(currentIndex)&&currentIndex>=0&&currentIndex<eps.length?currentIndex:0;
  const currentKey=episodeIdentity(eps[index]);
  const groupForIndex=i=>chunks.findIndex(c=>c.indices.includes(i));
  const currentPage=Math.max(0,groupForIndex(index));
  let page=currentPage;
  if(Number.isSafeInteger(pageOverride)&&pageOverride>=0&&pageOverride<chunks.length)page=pageOverride;
  else if(!reopen&&previous&&previous.mediaId===mediaId&&previous.currentKey===currentKey&&previous.reverse===Boolean(reverse)){
    const anchor=resolveEpisodeIndex(eps,previous.anchorKey);
    const prior=groupForIndex(anchor);if(prior>=0)page=prior;
    else if(Number.isSafeInteger(previous.page)&&previous.page>=0&&previous.page<chunks.length)page=previous.page;
  }
  const selected=chunks[page]||{label:'',indices:[]};
  return {chunks,page,selected,currentPage,currentKey,currentIndex:index,mediaId,reverse:Boolean(reverse),anchorKey:episodeIdentity(eps[selected.indices[0]])};
}
export function episodeDisplayLabel(ep,index){
  const title=typeof ep?.title==='string'?ep.title:'';
  if(title.length<=5&&/\d/.test(title))return title.replace(/^第/,'').replace(/集$/,'');
  return String(ep?.episode??index+1).padStart(2,'0');
}
