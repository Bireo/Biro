// Parallel Android migration panel + old-history exact recheck logic.
import {MigrationController,DEFAULT_SELECTION,makeNativeDocuments} from './migration-controller.js';

const APP='io.biro.cinema.mobile',ORIGIN='http://127.0.0.1:18790';
const tokenPattern=/^[A-Za-z0-9_-]{43,128}$/;
function config(){
 const native=globalThis.window?.__BIRO_NATIVE__,token=native?.migrationNonce;
 return native?.platform==='android'&&native?.applicationId===APP&&globalThis.location?.origin===ORIGIN&&tokenPattern.test(token||'')
  &&globalThis.window?.BiroMigrationDocs?.postMessage ? {native,token} : null;
}
export function parallelMigrationMarkup(){
 if(!config())return '';
 return `<section class="settings-group" id="parallelMigrationPanel">
  <div class="settings-group-title">从旧版 Biro 并行迁移</div>
  <p class="setting-row-desc">新版独立包关闭系统自动云备份，并配置排除系统设备迁移的数据规则；您主动选择的脱敏备份与已授权同步仍可使用。请保留旧应用和原始备份。</p>
  <p class="setting-row-desc">保留旧版应用，不卸载、不读取旧版私有文件。选择旧版已导出 JSON，先预览再确认；账号密码、分享令牌及未导出的私有数据不迁移。</p>
  <div class="setting-row col"><button type="button" class="action-btn outline" data-migration="pick">选择旧版备份（Android 文件选择器）</button>
   <label><input type="checkbox" data-selection="favorites" checked> 收藏</label>
   <label><input type="checkbox" data-selection="preferences" checked> 安全偏好</label>
   <label><input type="checkbox" data-selection="resume_history"> 继续观看记录（需重新核对作品及分集）</label>
   <label><input type="checkbox" data-selection="taste"> 兴趣画像 / 不喜欢项</label>
   <label><input type="checkbox" data-replace-preferences> 明确覆盖新版同名安全偏好（默认不覆盖）</label>
  </div>
  <div style="display:flex;gap:8px;flex-wrap:wrap"><button type="button" class="action-btn outline" data-migration="preview">预览导入范围</button>
   <button type="button" class="action-btn outline" data-migration="save">保存脱敏迁移包</button>
   <button type="button" class="action-btn" data-migration="apply">确认导入</button>
   <button type="button" class="action-btn outline" data-migration="cancel">取消 / 清除所选文件</button>
  </div>
  <p data-migration-status role="status" aria-live="polite" class="setting-row-desc"></p>
  <p data-migration-summary class="setting-row-desc"></p>
  <section class="setting-row col"><button type="button" class="action-btn outline" data-migration="receipts">查看迁移记录与回滚</button>
   <div data-migration-receipt-list></div>
   <p class="setting-row-desc">仅允许回滚最后一次迁移且新版数据未在迁移后修改的记录。</p>
  </section>
 </section>`;
}
async function localRequest(action,body,token){
 if(!config()||config().token!==token)throw Error('migration_session_changed');
 const result=await fetch('/api/migration/'+action,{method:'POST',headers:{'Content-Type':'application/json','X-Biro-Migration-Nonce':token},
  credentials:'same-origin',redirect:'error',cache:'no-store',body:JSON.stringify(body)});
 const value=await result.json();
 if(!result.ok||value?.ok!==true)throw Error(value?.code||'migration_request_failed');
 return value;
}
let installed=null;
export function mountParallelMigration(root,ctx){
 const panel=root.querySelector('#parallelMigrationPanel'),c=config();if(!panel||!c)return;
 if(!installed||installed.token!==c.token){
  const documents=makeNativeDocuments(window.BiroMigrationDocs);
  const api={preview:r=>localRequest('preview',r,c.token),apply:r=>localRequest('apply',r,c.token)};
  installed={token:c.token,controller:new MigrationController({documents,api,onUpdate:s=>installed?.paint?.(s)})};
 }
 const ctl=installed.controller,button=n=>panel.querySelector('[data-migration="'+n+'"]');
 const selection=()=>Object.fromEntries([...panel.querySelectorAll('[data-selection]')].map(x=>[x.dataset.selection,x.checked]));
 const status=panel.querySelector('[data-migration-status]'), summary=panel.querySelector('[data-migration-summary]');
 installed.paint=s=>{
  if(!panel.isConnected)return;
  const stage=s.stage;
  button('pick').disabled=stage==='applying'||stage==='picking';
  button('preview').disabled=!['selected','preview'].includes(stage);
  button('save').disabled=stage!=='preview';button('apply').disabled=stage!=='preview';
  button('cancel').disabled=stage==='applying'||stage==='idle';
  panel.querySelectorAll('[data-selection], [data-replace-preferences]').forEach(x=>x.disabled=stage==='applying');
  const labels={idle:'等待选择旧版备份。',picking:'等待 Android 文件选择器。',selected:'文件已选，等待预览；尚未写入。',previewing:'正在本机核对格式及脱敏范围。',preview:'预览完成；未写入数据库。',applying:'正在原子导入，请勿关闭。',complete:'导入结果已确认。',error:'文件未导入。'};
  status.textContent=(labels[stage]||'')+(s.error?' '+(s.error==='import_status_uncertain_retry_same_package'?'导入响应未确认，可对同一脱敏包重试，不会重复写入。':'文件或格式无效，请重新选择。'):'');
  const x=s.summary||{},count=x.counts;
  summary.textContent=count?`收藏 ${Number(count.favorites)||0} 项；续看记录 ${Number(count.resume_history)||0} 项；安全设置 ${Number(count.preferences)||0} 项；兴趣画像 ${count.taste_selected?'已选':'未选'}。账号密码、令牌和旧版私有字段均不导入。`:
   stage==='complete'?`新增收藏 ${Number(x.favorites_added)||0}；新增或更新续看 ${Number(x.history_added_or_updated)||0}；修改偏好 ${Number(x.preferences_changed)||0}；需人工核对 ${Array.isArray(x.manual_review)?x.manual_review.length:0}。`:'';
 };
 const refreshState=async()=>{
  try{await ctx.parallelMigrationRefresh?.();}catch{ctx.showToast?.('迁移已确认，刷新显示失败；可重新打开应用。');}
 };
 button('pick').addEventListener('click',async()=>{if(await ctl.chooseFile())for(const el of panel.querySelectorAll('[data-selection]'))el.checked=DEFAULT_SELECTION[el.dataset.selection]===true;});
 button('preview').addEventListener('click',()=>ctl.preview(selection()));
 button('save').addEventListener('click',async()=>{ctx.showToast?.(await ctl.exportSanitized()?'已保存脱敏包':'未保存脱敏包（取消或保存失败）');});
 button('cancel').addEventListener('click',()=>ctl.cancel());
 // Changing a scope or replacement policy after preview invalidates confirmation;
 // the user must deliberately preview the exact current selection again.
 panel.querySelectorAll('[data-selection]').forEach(el=>el.addEventListener('change',()=>{
  if(ctl.getState().stage==='preview') {button('apply').disabled=true;button('save').disabled=true;status.textContent='导入范围已变更，请重新预览。';}
 }));
 button('apply').addEventListener('click',async()=>{
  const s=ctl.getState(),replace=panel.querySelector('[data-replace-preferences]').checked;
  if(button('apply').disabled||JSON.stringify(selection())!==JSON.stringify(s.selection))return;
  if(!window.confirm('确认只在新版独立应用导入已预览的脱敏记录？旧版数据不会被修改。'))return;
  if(await ctl.apply({confirm:true,digest:s.digest,replacePreferences:replace})){await refreshState();ctx.showToast?.('迁移已确认，可在记录页查看回滚。');}
 });
 const receipts=panel.querySelector('[data-migration-receipt-list]');
 button('receipts').addEventListener('click',async()=>{
  receipts.replaceChildren();
  try{
   const res=await localRequest('receipts',{},installed.token);
   if(!Array.isArray(res.items)||!res.items.length){receipts.textContent='暂无迁移记录。';return;}
   for(const item of res.items){
    const digest=String(item.digest||'');if(!/^[a-f0-9]{64}$/.test(digest))continue;
    const row=document.createElement('div'),label=document.createElement('span'),action=document.createElement('button');
    label.textContent=`记录 ${digest.slice(0,12)} · 收藏 ${Number(item.favorites_added)||0} · 续看 ${Number(item.history_added_or_updated)||0}`;
    action.type='button';action.className='action-btn outline';action.textContent=item.rollback_allowed?'回滚此记录':'当前不可安全回滚';action.disabled=!item.rollback_allowed;
    action.addEventListener('click',async()=>{
     if(!window.confirm('仅回滚新版此迁移记录，旧版应用和文件保持不变。确认继续？'))return;
     action.disabled=true;
     try{await localRequest('rollback',{digest},installed.token);await refreshState();receipts.textContent='回滚已确认。';ctl.cancel();}
     catch{receipts.textContent='回滚未确认或迁移后数据已修改，未强制覆盖。';}
    });
    row.append(label,action);receipts.append(row);
   }
  }catch{receipts.textContent='无法读取本机迁移记录。';}
 });
 installed.paint(ctl.getState());
}
export function isImportedMigrationHistory(row){return row?.migrationNeedsRecheck===true;}
function normTitle(s){return typeof s==='string'?s.normalize('NFC').trim().replace(/\s+/gu,' ').toLowerCase():'';}
function knownYear(y){const s=String(y??'');return /^\d{4}$/.test(s)&&Number(s)>=1888&&Number(s)<=2100?s:null;}
export function legacyMigrationWorkMatches(row,item){
 if(!isImportedMigrationHistory(row)||!item||!knownYear(row.year)||knownYear(row.year)!==knownYear(item.year))return false;
 return row.kind===item.kind&&normTitle(row.title)!==''&&normTitle(row.title)===normTitle(item.title);
}
function exactEpisodeLabel(label){
 const text=String(label??'').normalize('NFKC').trim();
 const m=text.match(/^第\s*(\d{1,4})\s*季\s*第\s*(\d{1,4})\s*集$/u)||text.match(/^S(\d{1,4})E(\d{1,4})$/i);
 if(m)return Number(m[1])>0&&Number(m[2])>0?[Number(m[1]),Number(m[2])]:null;
 const one=text.match(/^第\s*(\d{1,4})\s*集$/u)||text.match(/^EP\s*(\d{1,4})$/i);
 return one&&Number(one[1])>0?[1,Number(one[1])]:null;
}
export function resolveLegacyMigrationResume(row,detail){
 if(!legacyMigrationWorkMatches(row,detail?.item))return null;
 const pos=Number(row.positionSec),dur=Number(row.durationSec);
 if(!Number.isFinite(pos)||!Number.isFinite(dur)||pos<=0||pos>=dur)return null;
 const episodes=Array.isArray(detail.episodes)?detail.episodes:[];
 if(!episodes.length){
  if(row.kind!=='movie'||String(row.episodeLabel||'').trim()!=='')return null;
  return {episodeIndex:0,positionSec:pos,episodeLabel:'正片'};
 }
 const exact=exactEpisodeLabel(row.episodeLabel);if(!exact)return null;
 const matches=episodes.map((episode,index)=>({episode,index})).filter(({episode})=>Number(episode.season)===exact[0]&&Number(episode.episode)===exact[1]&&typeof episode.id==='string'&&episode.id.trim()!=='');
 return matches.length===1?{episodeIndex:matches[0].index,positionSec:pos,episodeLabel:matches[0].episode.title||row.episodeLabel}:null;
}


// Keep pending imported rows until the user actually rechecks/removes them.
// Normal recent-history caps still apply to ordinary play events.
export function keepMigrationHistory(rows,ordinaryLimit){
 let ordinary=0;
 return (Array.isArray(rows)?rows:[]).filter(r=>isImportedMigrationHistory(r)||ordinary++<ordinaryLimit);
}
