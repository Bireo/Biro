// Isolated UI controller candidate. Never polls or opens the old app,
// never uses localStorage, and only sends a user-selected file to this app's
// authenticated local backend. Native picker/HTTP adapters injected by host.
export const DEFAULT_SELECTION=Object.freeze({favorites:true,preferences:true,resume_history:false,taste:false});
const MAX_BYTES=4*1024*1024;
const HEX=/^[a-f0-9]{64}$/;
function encodedSize(b64){
  // Validate Android's bounded NO_WRAP payload without a repeated group
  // that overflows the JS regex stack on legitimate multi-megabyte files.
  if(typeof b64!=='string'||b64.length>Math.ceil(MAX_BYTES/3)*4||b64.length%4!==0)throw Error('invalid_or_large_document');
  const padding=b64.endsWith('==')?2:b64.endsWith('=')?1:0;
  const dataLength=b64.length-padding;
  if(/[^A-Za-z0-9+/]/.test(b64.slice(0,dataLength)))throw Error('invalid_or_large_document');
  const bytes=(b64.length/4)*3-padding;
  if(bytes>MAX_BYTES)throw Error('invalid_or_large_document');
  return bytes;
}
function sanitizedEnvelope(p){return p&&p.format==='biro.parallel.migration'&&p.version===1&&HEX.test(p.sha256||'')&&p.payload&&typeof p.payload==='object'}
function pickValue(raw){return Object.fromEntries(Object.keys(DEFAULT_SELECTION).map(k=>[k,raw?.[k]===true]));}
export class MigrationController{
  #raw=null;#package=null;#gen=0;
  constructor({documents,api,onUpdate=()=>{}}){this.documents=documents;this.api=api;this.onUpdate=onUpdate;this.state={stage:'idle',selection:{...DEFAULT_SELECTION},error:null,summary:null,digest:null};}
  #set(patch){Object.assign(this.state,patch);this.onUpdate(this.getState());}
  getState(){return structuredClone(this.state);}
  async chooseFile(){
    if(this.state.stage==='applying')return false; const gen=++this.#gen;this.#raw=null;this.#package=null;
    this.#set({stage:'picking',error:null,summary:null,digest:null});
    try{
      const result=await this.documents.pickLegacy();if(gen!==this.#gen)return false;
      if(result?.status==='cancelled'){this.#set({stage:'idle'});return false;}
      if(result?.status!=='ok')throw Error('document_read_failed');
      const bytes=encodedSize(result.bytes);
      this.#raw=result.bytes;this.#set({stage:'selected',bytes});return true;
    }catch{if(gen===this.#gen){this.#raw=null;this.#set({stage:'error',error:'document_read_failed_or_too_large'});}return false;}
  }
  async preview(selection=DEFAULT_SELECTION){
    if(!this.#raw||this.state.stage==='applying')return false;
    const gen=++this.#gen;const selected=pickValue(selection);this.#package=null;
    this.#set({stage:'previewing',selection:selected,error:null,summary:null,digest:null});
    try{
      const result=await this.api.preview({legacy_b64:this.#raw,selection:selected});
      if(gen!==this.#gen)return false;
      if(result?.ok!==true||!sanitizedEnvelope(result.package)||result.summary?.digest!==result.package.sha256)throw Error('invalid_preview');
      this.#package=structuredClone(result.package);
      this.#set({stage:'preview',summary:structuredClone(result.summary),digest:result.package.sha256});return true;
    }catch{if(gen===this.#gen){this.#package=null;this.#set({stage:'selected',error:'preview_failed_or_schema_invalid'});}return false;}
  }
  cancel(){
    // An in-flight atomic apply is not falsely presented as cancelled.
    if(this.state.stage==='applying')return false;
    ++this.#gen;this.#raw=null;this.#package=null;
    this.#set({stage:'idle',error:null,summary:null,digest:null,bytes:null,selection:{...DEFAULT_SELECTION}});return true;
  }
  async exportSanitized(){
    if(this.state.stage!=='preview'||!this.#package)return false;
    const gen=this.#gen;
    const bytes=new TextEncoder().encode(JSON.stringify(this.#package));
    if(bytes.length>MAX_BYTES)return false;
    let b64='';
    for(let i=0;i<bytes.length;i+=8192)b64+=String.fromCharCode(...bytes.subarray(i,i+8192));
    const result=await this.documents.saveSanitized(btoa(b64));
    return gen===this.#gen&&result?.status==='ok';
  }
  async apply({confirm=false,digest=null,replacePreferences=false}={}){
    if(!confirm||this.state.stage!=='preview'||!this.#package||digest!==this.#package.sha256)return false;
    const envelope=this.#package;const gen=++this.#gen;this.#raw=null;this.#set({stage:'applying',error:null});
    try{
      const result=await this.api.apply({package_json:JSON.stringify(envelope),digest,replace_preferences:replacePreferences===true});
      if(gen!==this.#gen)return false;
      if(result?.ok!==true||result.receipt?.digest!==digest)throw Error('import_failed');
      this.#package=null;this.#set({stage:'complete',summary:result.receipt,digest});return true;
    }catch{
      // Network loss can mean commit status is unknown. Keep sanitized envelope
      // for an explicit idempotent retry, never send raw file again.
      if(gen===this.#gen)this.#set({stage:'preview',error:'import_status_uncertain_retry_same_package'});
      return false;
    }
  }
}
export function makeNativeDocuments(bridge){
  if(!bridge?.postMessage)throw Error('native_picker_unavailable');
  let id=0;let pending=null;
  bridge.onmessage=event=>{
    let message;try{message=JSON.parse(event.data)}catch{return}
    if(!pending||message.id!==pending.id)return;
    const p=pending;pending=null;p.resolve(message);
  };
  function send(action,bytes=null){
    if(pending)return Promise.resolve({status:'error',code:'picker_busy'});
    return new Promise((resolve,reject)=>{const requestId='migration-'+(++id);pending={id:requestId,resolve};
      try{bridge.postMessage(JSON.stringify({id:requestId,action,...(bytes===null?{}:{bytes})}))}
      catch(e){pending=null;reject(e)}
    });
  }
  return {pickLegacy:()=>send('pick_legacy'),saveSanitized:(bytes)=>send('save_sanitized',bytes)};
}
