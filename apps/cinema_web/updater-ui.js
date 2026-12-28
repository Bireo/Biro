// Biro Cross-Platform Auto-Updater UI Controller (PC / Android / iPad / iOS / Web)
// Handles official release checks, digest-verified downloads and separate manual confirmation,
// and the subtle non-intrusive floating update pill.

const DISMISSED_KEY = 'biro_dismissed_update_ver';
const AUTO_CHECK_KEY = 'biro_auto_check_update';
const POLL_INTERVAL_MS = 450;
const STARTUP_DELAY_MS = 3500;
const OFFICIAL_RELEASES='https://github.com/Bireo/Biro/releases';
function officialUpdaterPage(value,platform=detectUpdaterPlatform()){
  const raw=String(value||'');if(raw===OFFICIAL_RELEASES)return raw;
  const android=platform==='android'&&isAndroidMobileUpdateChannel();
  const valid=android?/^https:\/\/github\.com\/Bireo\/Biro\/releases\/tag\/android-mobile-v(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)$/:/^https:\/\/github\.com\/Bireo\/Biro\/releases\/tag\/v(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)$/;
  return valid.test(raw)?raw:OFFICIAL_RELEASES;
}

function esc(s) {
  return String(s ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

export function detectUpdaterPlatform() {
  const nativePlat = String(window.__BIRO_NATIVE__?.platform || '').trim().toLowerCase();
  if (nativePlat) {
    if (nativePlat.includes('android')) return 'android';
    if (nativePlat.includes('ipad')) return 'ipad';
    if (nativePlat.includes('ios') || nativePlat.includes('iphone')) return 'ios';
    if (nativePlat.includes('win')) return 'windows';
    return nativePlat;
  }
  if (window.__CINEMA_DESKTOP__) return 'windows';
  return 'web';
}

export function isAndroidMobileUpdateChannel(){
  const native=window.__BIRO_NATIVE__;
  return native?.applicationId==='io.biro.cinema.mobile'&&native?.updateChannel==='android-mobile-v2';
}
function androidMobileAssetMatches(data){
  const version=String(data.latest_version||'');
  const name=`Biro-Android-Mobile-${version}-arm64.apk`;
  const tag=`android-mobile-v${version}`;
  return isAndroidMobileUpdateChannel()&&data.release_channel==='android-mobile-v2'&&/^(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)$/.test(version)&&
    data.release_url===`${OFFICIAL_RELEASES}/tag/${tag}`&&data.asset?.filename===name&&data.asset?.url===`${OFFICIAL_RELEASES}/download/${tag}/${name}`;
}

function normalizeNotes(raw) {
  if (Array.isArray(raw)) {
    return raw.map((x) => String(x ?? '').replace(/^\s*[-*•]\s*/, '').trim()).filter(Boolean);
  }
  if (typeof raw === 'string') {
    return raw
      .split(/\r?\n/)
      .map((line) => line.replace(/^\s*[-*•#]+\s*/, '').trim())
      .filter(Boolean);
  }
  return [];
}

function readStorage(key) {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeStorage(key, val) {
  try {
    localStorage.setItem(key, val);
  } catch {}
}

let state = {
  current_version: '1.0.16',
  latest_version: '',
  has_update:false,
  trusted_release:false,
  release_channel:null,
  download_allowed:false,
  stage: 'idle', // 'idle' | 'checking' | 'downloading' | 'verifying' | 'ready' | 'installing' | 'error'
  percent: 0,
  speed_bps: 0,
  downloaded_bytes: 0,
  total_bytes: 0,
  active_mirror: '',
  notes: [],
  release_url: '',
  web_url: '',
  asset: null,
  platforms: null,
  mirrors_resolved: [],
  local_path: '',
  platform: detectUpdaterPlatform(),
  error: '',
  checked_at: 0,
};

let helpers = {
  apiGet: null,
  apiPost: null,
  showToast: null,
  openUpdateSettings: null,
};

const listeners = new Set();
let pollTimer = null;
let pollInFlight = false;
let startupTimer = null;
let bannerEl = null;
let initialized = false;

async function defaultApiGet(path) {
  const res = await fetch(path);
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return res.json();
}

async function defaultApiPost(path, body) {
  const res = await fetch(path, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body ?? {}),
  });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return res.json();
}

function doGet(path, opts) {
  return (helpers.apiGet || defaultApiGet)(path, opts);
}

function doPost(path, body, opts) {
  return (helpers.apiPost || defaultApiPost)(path, body, opts);
}

function toast(msg, ms) {
  if (msg && typeof helpers.showToast === 'function') {
    helpers.showToast(msg, ms);
  }
}

export function getUpdaterState() {
  return {
    ...state,
    android_mobile_channel: isAndroidMobileUpdateChannel(),
    notes: Array.isArray(state.notes) ? state.notes.slice() : [],
  };
}

function notify() {
  renderFloatingBanner();
  const snap = getUpdaterState();
  for (const fn of listeners) {
    try {
      fn(snap);
    } catch {}
  }
}

export function subscribeUpdater(fn) {
  if (typeof fn !== 'function') return () => {};
  listeners.add(fn);
  return () => listeners.delete(fn);
}

function unwrapUpdaterPayload(raw) {
  if (!raw || typeof raw !== 'object') return null;
  // Rust cinema-server wraps snapshots in `{ ok: true, state: { ... } }`, whereas
  // static web mode returns flat fields. Normalize both cleanly!
  if (raw.state && typeof raw.state === 'object') {
    return { ...raw, ...raw.state };
  }
  return raw;
}

function parseCheckedAtMs(val) {
  if (!val) return 0;
  if (typeof val === 'number' && Number.isFinite(val)) return val;
  const asNum = Number(val);
  if (Number.isFinite(asNum) && asNum > 0) return asNum;
  const parsed = Date.parse(String(val));
  return Number.isFinite(parsed) ? parsed : Date.now();
}

function mergePayload(rawData, { preserveActiveDownload = false } = {}) {
  const data = unwrapUpdaterPayload(rawData);
  if (!data || typeof data !== 'object') return;
  const next = { ...state };
  if (data.current_version) next.current_version = String(data.current_version);
  if(data.latest_version!==undefined)next.latest_version=String(data.latest_version||'');
  if(typeof data.has_update==='boolean')next.has_update=data.has_update;
  if(typeof data.trusted_release==='boolean')next.trusted_release=data.trusted_release;
  if(data.release_channel!==undefined)next.release_channel=data.release_channel;
  if(typeof data.download_allowed==='boolean')next.download_allowed=data.download_allowed;
  if (data.platform) next.platform = String(data.platform);
  if (data.notes !== undefined) next.notes = normalizeNotes(data.notes);
  if(data.release_url!==undefined)next.release_url=officialUpdaterPage(data.release_url,next.platform);
  if(data.web_url!==undefined)next.web_url=OFFICIAL_RELEASES;
  if (data.asset !== undefined) next.asset = data.asset;
  if (data.platforms !== undefined) next.platforms = data.platforms;
  if (data.mirrors_resolved !== undefined) next.mirrors_resolved = data.mirrors_resolved;
  if (data.local_path !== undefined) next.local_path = String(data.local_path || '');
  if (data.active_mirror !== undefined) next.active_mirror = String(data.active_mirror || '');
  if (data.checked_at) next.checked_at = parseCheckedAtMs(data.checked_at);

  const busyNow = preserveActiveDownload && (state.stage === 'downloading' || state.stage === 'verifying');
  if (!busyNow) {
    if (data.stage) next.stage = String(data.stage);
    if (Number.isFinite(Number(data.percent))) next.percent = Math.max(0, Math.min(100, Number(data.percent)));
    if (Number.isFinite(Number(data.speed_bps))) next.speed_bps = Math.max(0, Number(data.speed_bps));
    if (Number.isFinite(Number(data.downloaded_bytes))) next.downloaded_bytes = Math.max(0, Number(data.downloaded_bytes));
    if (Number.isFinite(Number(data.total_bytes))) next.total_bytes = Math.max(0, Number(data.total_bytes));
    if (data.error !== undefined) next.error = String(data.error || '');
  }
  if(next.platform==='android'&&!androidMobileAssetMatches(next)){
    next.download_allowed=false;next.has_update=false;next.asset=null;next.local_path='';
    if(['ready','downloading','verifying'].includes(next.stage))next.stage='idle';
  }
  state = next;
}

function stopPolling() {
  if (pollTimer) {
    clearInterval(pollTimer);
    pollTimer = null;
  }
  pollInFlight = false;
}

function isDismissedVersion(ver) {
  if (!ver) return false;
  return readStorage(DISMISSED_KEY) === String(ver);
}

function dismissCurrentUpdate() {
  if (state.latest_version) {
    writeStorage(DISMISSED_KEY, state.latest_version);
  }
  renderFloatingBanner();
}

function ensureBannerMounted() {
  if (bannerEl && bannerEl.isConnected) return bannerEl;
  const existing = document.getElementById('biroUpdateBanner');
  if (existing) {
    bannerEl = existing;
    return bannerEl;
  }
  if (!document.body) return null;
  const el = document.createElement('div');
  el.id = 'biroUpdateBanner';
  el.className = 'update-pill-banner hidden';
  el.setAttribute('role', 'status');
  el.setAttribute('aria-live', 'polite');
  el.addEventListener('click', (e) => {
    const dismissBtn = e.target.closest('[data-update-pill-dismiss]');
    if (dismissBtn) {
      e.stopPropagation();
      dismissCurrentUpdate();
      return;
    }
    const actionBtn = e.target.closest('[data-update-pill-action]');
    if (actionBtn) {
      e.stopPropagation();
      const act = actionBtn.dataset.updatePillAction;
      if (act === 'install') {
        installDownloadedUpdate();
      } else if (typeof helpers.openUpdateSettings === 'function') {
        helpers.openUpdateSettings();
      } else if ((state.platform==='windows'||state.platform==='android')&&state.download_allowed) {
        startAppUpdateDownload('auto');
      } else {
        openExternalLink(officialUpdaterPage(state.release_url));
      }
      return;
    }
    if (typeof helpers.openUpdateSettings === 'function') {
      helpers.openUpdateSettings();
    }
  });
  document.body.appendChild(el);
  bannerEl = el;
  return bannerEl;
}

function renderFloatingBanner() {
  const el = ensureBannerMounted();
  if (!el) return;

  const show =
    Boolean(state.has_update) &&
    Boolean(state.latest_version) &&
    !isDismissedVersion(state.latest_version);

  if (!show) {
    el.classList.add('hidden');
    return;
  }

  let label = `发现新版本 v${esc(state.latest_version)}`;
  let btnText = '更新';
  let btnAction = 'open';

  if (state.stage === 'downloading') {
    label = `正在更新 v${esc(state.latest_version)} · ${Math.round(state.percent || 0)}%`;
    btnText = '进度';
  } else if (state.stage === 'verifying') {
    label = `正在校验安装包…`;
    btnText = '查看';
  } else if (state.stage === 'ready') {
    label = `v${esc(state.latest_version)} 已就绪`;
    btnText=state.platform==='windows'?'查看文件':'确认安装';
    btnAction='install';
  }

  el.innerHTML = `
    <span class="update-pill-dot" aria-hidden="true"></span>
    <span class="update-pill-text">${label}</span>
    <button class="update-pill-cta" type="button" data-update-pill-action="${btnAction}">${btnText}</button>
    <button class="update-pill-close" type="button" data-update-pill-dismiss aria-label="稍后提醒">×</button>
  `;
  el.classList.remove('hidden');
}

export function openExternalLink(url) {
  const target = String(url || '').trim();
  if (!target) return;
  if (typeof window.__BIRO_NATIVE__?.openExternalUrl === 'function') {
    try {
      window.__BIRO_NATIVE__.openExternalUrl(target);
      return;
    } catch {}
  }
  window.open(target, '_blank', 'noopener');
}

export async function checkForUpdates({ force = false, silent = true } = {}) {
  const platform = detectUpdaterPlatform();
  if(platform==='android'&&!isAndroidMobileUpdateChannel()){
    stopPolling();state={...state,platform,stage:'idle',has_update:false,trusted_release:false,release_channel:null,download_allowed:false,asset:null,
      local_path:'',latest_version:'',release_url:OFFICIAL_RELEASES,error:''};notify();
    if(!silent)toast('旧版 Android 与新版分开安装，不通过原应用覆盖升级。请查看官方发布页及备份迁移说明。');
    return getUpdaterState();
  }
  const wasBusy = state.stage === 'downloading' || state.stage === 'verifying';
  state = {
    ...state,
    platform,
    ...(wasBusy ? {} : { stage: 'checking', error: '' }),
  };
  notify();

  try {
    const qs = new URLSearchParams({
      force: force ? '1' : '0',
      platform,
      _t: String(Date.now()),
    });
    const res = await doGet(`/api/updater/check?${qs.toString()}`, { timeoutMs: 14000, retries: 1 });
    if (res && res.ok === false) {
      const errMsg=res.error||res.state?.error||'无法确认官方发布';
      if(!wasBusy){
        mergePayload(res);
        state={...state,has_update:false,trusted_release:false,release_channel:null,download_allowed:false,latest_version:'',asset:null,local_path:'',
          mirrors_resolved:[],release_url:OFFICIAL_RELEASES,checked_at:Date.now(),stage:'error',error:errMsg};
      }
      notify();
      if (!silent) toast(`检查更新失败：${errMsg}`);
      return getUpdaterState();
    }

    mergePayload(res, { preserveActiveDownload: true });
    if (!wasBusy && state.stage === 'checking') {
      state = { ...state, stage: 'idle' };
    }
    if (!state.checked_at) {
      state = { ...state, checked_at: Date.now() };
    }
    notify();

    if (!silent) {
      if (state.has_update && state.latest_version) {
        toast(`发现官方版本 v${state.latest_version}，请查看发布页或下载校验`);
      } else if (state.error) {
        toast(`检查更新失败：${state.error}`);
      } else if(platform==='android'&&state.trusted_release&&!state.asset){
        toast('官方当前未提供可核验的新版 Android 频道安装包');
      } else {
        toast(state.trusted_release?`当前 v${state.current_version} 已是最新版本`:'当前无法确认官方版本');
      }
    }
    return getUpdaterState();
  } catch (err) {
    const msg = err?.message || '网络异常，请稍后重试';
    if(!wasBusy)state={...state,has_update:false,trusted_release:false,release_channel:null,download_allowed:false,latest_version:'',asset:null,local_path:'',
      mirrors_resolved:[],release_url:OFFICIAL_RELEASES,stage:'error',error:msg};
    notify();
    if (!silent) toast(`检查更新失败：${msg}`);
    return getUpdaterState();
  }
}

async function pollDownloadStatus() {
  if (pollInFlight) return;
  pollInFlight = true;
  try {
    const res = await doGet('/api/updater/status', { timeoutMs: 10000, retries: 0 });
    if (res && typeof res === 'object') {
      mergePayload(res);
      notify();

      const st = state.stage;
      if (st === 'ready' || st === 'error' || st === 'idle') {
        stopPolling();
        if(st==='ready')toast(`Biro v${state.latest_version||''} 下载完成并核验摘要，请单独确认后继续`);
        else if(st==='error')toast(state.error||'更新下载失败，请稍后重试');
      }
    }
  } catch {
    // Keep polling through brief transient network hiccups
  } finally {
    pollInFlight = false;
  }
}

export async function startAppUpdateDownload(mirror = 'auto') {
  const platform = state.platform || detectUpdaterPlatform();
  if(!['windows','android'].includes(platform)||!state.trusted_release||!state.download_allowed||
      (platform==='android'&&!androidMobileAssetMatches(state))||!(/^[a-f0-9]{64}$/i.test(state.asset?.sha256||''))){
    toast('未有可验证的官方安装包，请查看官方发布页');return getUpdaterState();
  }
  stopPolling();
  state = {
    ...state,
    platform,
    stage: 'downloading',
    percent: 0,
    speed_bps: 0,
    downloaded_bytes: 0,
    error: '',
  };
  notify();

  try {
    const res = await doPost('/api/updater/download', { mirror, platform });
    if (res && res.ok === false) {
        state = {
        ...state,
        stage: 'error',
        error: res.error || '启动更新下载失败',
      };
      notify();
      toast(state.error);
      return getUpdaterState();
    }

    if (res && typeof res === 'object') {
      mergePayload(res);
      notify();
    }

    if(state.stage==='ready'){
      toast('官方安装包摘要已核验，请单独确认后继续');return getUpdaterState();
    }

    if (state.stage === 'error' || state.stage === 'idle') {
        return getUpdaterState();
    }

    pollTimer = setInterval(pollDownloadStatus, POLL_INTERVAL_MS);
    pollDownloadStatus();
    return getUpdaterState();
  } catch (err) {
    state = {
      ...state,
      stage: 'error',
      error: err?.message || '启动更新下载失败',
    };
    notify();
    toast(state.error);
    return getUpdaterState();
  }
}

export async function cancelAppUpdateDownload() {
  stopPolling();
  try {
    await doPost('/api/updater/cancel', {});
  } catch {}
  state = {
    ...state,
    stage: 'idle',
    percent: 0,
    speed_bps: 0,
    downloaded_bytes: 0,
    error: '',
  };
  notify();
  toast('已取消更新下载');
  return getUpdaterState();
}

export async function installDownloadedUpdate(){
  const platform=state.platform||detectUpdaterPlatform();
  if(!['windows','android'].includes(platform)){
    openExternalLink(officialUpdaterPage(state.release_url));
    return {ok:true,action:'official_release_page'};
  }
  const version=state.latest_version,sha=state.asset?.sha256;
  if(platform==='android'&&!androidMobileAssetMatches(state)){toast('安装包不属于当前新版 Android 并行频道');return {ok:false,error:'android_channel_mismatch'};}
  if(state.stage!=='ready'||!state.trusted_release||!version||!(/^[a-f0-9]{64}$/i.test(sha||''))){
    toast('安装包尚未通过官方摘要验证');return {ok:false,error:'not_verified'};
  }
  const message=platform==='windows'
    ? `Biro v${version} 官方 SHA-256 将再次核验。Biro 不会自动运行安装程序；请核对 Windows 发布者及签名后自行决定。`
    : `Biro v${version} 将重新核验官方摘要，并交由 Android 检查包名和签名。需要你确认系统安装界面。`;
  let confirmed=false;
  try{confirmed=typeof window.confirm==='function'&&window.confirm(message);}catch{}
  if(!confirmed)return {ok:false,cancelled:true};
  if(platform==='android'){
    const bridge=window.__BIRO_NATIVE__?.installApk;
    if(typeof bridge!=='function'||!state.local_path){toast('当前 Android 安装桥不可用，请查看官方发布页');return {ok:false,error:'native_bridge_unavailable'};}
    try{
      const accepted=bridge(state.local_path,sha,version);
      toast(accepted?'请确认 Android 系统安装界面':'安装前官方摘要或 APK 签名校验未通过');
      return {ok:Boolean(accepted),action:'android_apk_intent'};
    }catch{return {ok:false,error:'native_bridge_failed'};}
  }
  try{
    const res=await doPost('/api/updater/install',{confirmed:true,version,sha256:sha});
    if(!res?.ok){const error=res?.error||'安装前校验失败';state={...state,error};notify();toast(error);return res||{ok:false,error};}
    if(res.version!==version||String(res.sha256||'').toLowerCase()!==String(sha).toLowerCase()){
      toast('校验响应不匹配');return {ok:false,error:'authority_mismatch'};
    }
    if(res.action==='windows_verified_file'){
      const path=String(res.local_path||'');
      // Never pass this path to ShellExecute or executable launch. The user
      // explicitly decides outside Biro after checking the publisher.
      if(path){try{await navigator.clipboard?.writeText(path);}catch{}
        toast('已核验官方摘要，文件路径已提供。请核对发布者后手动安装。',5000);
        try{window.prompt?.('已核验官方摘要；Biro 未确认 Authenticode。请核对发布者后手动决定。',path);}catch{}
      }
    }else{
      toast('请通过官方发布页获取安装包');
    }
    return res;
  }catch(err){const msg=err?.message||'安装前确认失败';state={...state,error:msg};notify();toast(msg);return {ok:false,error:msg};}
}

export function initAutoUpdater({ apiGet, apiPost, showToast, openUpdateSettings } = {}) {
  if (apiGet) helpers.apiGet = apiGet;
  if (apiPost) helpers.apiPost = apiPost;
  if (showToast) helpers.showToast = showToast;
  if (openUpdateSettings) helpers.openUpdateSettings = openUpdateSettings;

  state = { ...state, platform: detectUpdaterPlatform() };
  ensureBannerMounted();
  renderFloatingBanner();

  if (!initialized) {
    initialized = true;
    const autoCheckEnabled = readStorage(AUTO_CHECK_KEY) !== '0';
    if (autoCheckEnabled) {
      if (startupTimer) clearTimeout(startupTimer);
      startupTimer = setTimeout(() => {
        startupTimer = null;
        if (readStorage(AUTO_CHECK_KEY) !== '0') {
          checkForUpdates({ force: false, silent: true });
        }
      }, STARTUP_DELAY_MS);
    }
  }
}
