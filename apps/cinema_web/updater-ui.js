import { openExternalUrl } from './host-bridge.js';

// Biro Cross-Platform Auto-Updater UI Controller (Qlink-style)
// Supports Windows (NSIS silent upgrade + auto-relaunch), Android (in-app APK + FileProvider),
// iOS / iPadOS (in-app IPA download + share sheet to ESign/TrollStore/SideStore + signer sources),
// and Web (official release quick links).

const SKIPPED_KEY = 'biro_skipped_update_ver';
const LEGACY_DISMISSED_KEY = 'biro_dismissed_update_ver';
const AUTO_CHECK_KEY = 'biro_auto_check_update';
const MIRROR_PREF_KEY = 'biro_updater_mirror_pref';
const POLL_INTERVAL_MS = 450;
const STARTUP_DELAY_MS = 3500;
const PERIODIC_CHECK_MS = 4 * 60 * 60 * 1000; // 4 hours, matching Qlink
const OFFICIAL_RELEASES = 'https://github.com/Bireo/Biro/releases';
const ESIGN_CN_SOURCE = 'https://bireo.github.io/Biro/esign-source-cn.json';
const ALTSTORE_SOURCE = 'https://bireo.github.io/Biro/altstore-source.json';

function officialUpdaterPage(value) {
  const raw = String(value || '');
  if (raw === OFFICIAL_RELEASES) return raw;
  const valid =
    /^https:\/\/github\.com\/Bireo\/Biro\/releases\/tag\/v(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)$/;
  return valid.test(raw) ? raw : OFFICIAL_RELEASES;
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

function isIosPlatform(plat) {
  return plat === 'ios' || plat === 'ipad';
}

function isNativeDownloadPlatform(plat) {
  return plat === 'windows' || plat === 'android' || isIosPlatform(plat);
}

function backendPlatformParam(plat) {
  return isIosPlatform(plat) ? 'ios' : plat || 'web';
}

export function isAndroidMobileUpdateChannel() {
  return false;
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

function formatBytes(bytes) {
  const n = Number(bytes) || 0;
  if (n <= 0) return '0 B';
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function formatSpeed(bps) {
  const n = Number(bps) || 0;
  if (n <= 0) return '';
  if (n < 1024 * 1024) return `${Math.max(1, Math.round(n / 1024))} KB/s`;
  return `${(n / (1024 * 1024)).toFixed(2)} MB/s`;
}

async function copyText(text) {
  if (!text) return false;
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {}
  try {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.style.cssText = 'position:fixed;opacity:0;pointer-events:none';
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand('copy');
    ta.remove();
    return ok;
  } catch {
    return false;
  }
}

let state = {
  current_version: '1.0.20',
  latest_version: '',
  has_update: false,
  trusted_release: false,
  release_channel: 'main',
  download_allowed: false,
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
let periodicTimer = null;
let bannerEl = null;
let modalEl = null;
let modalOpen = false;
let modalLastSig = '';
let sessionDismissedVer = '';
let autoPromptedVer = '';
let autoInstallPending = false;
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
    android_mobile_channel: false,
    notes: Array.isArray(state.notes) ? state.notes.slice() : [],
  };
}

function notify() {
  renderFloatingBanner();
  renderUpdateModal();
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
  if (data.latest_version !== undefined) next.latest_version = String(data.latest_version || '');
  if (typeof data.has_update === 'boolean') next.has_update = data.has_update;
  if (typeof data.trusted_release === 'boolean') next.trusted_release = data.trusted_release;
  if (data.release_channel !== undefined) next.release_channel = data.release_channel;
  if (typeof data.download_allowed === 'boolean') next.download_allowed = data.download_allowed;
  // Preserve client-detected ipad distinction while keeping backend platform fallback
  if (data.platform) {
    const detected = detectUpdaterPlatform();
    next.platform = detected === 'ipad' && data.platform === 'ios' ? 'ipad' : String(data.platform);
  }
  if (data.notes !== undefined) next.notes = normalizeNotes(data.notes);
  if (data.release_url !== undefined) next.release_url = officialUpdaterPage(data.release_url);
  if (data.web_url !== undefined) next.web_url = OFFICIAL_RELEASES;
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
  state = next;
}

function stopPolling() {
  if (pollTimer) {
    clearInterval(pollTimer);
    pollTimer = null;
  }
  pollInFlight = false;
}

function isSkippedVersion(ver) {
  if (!ver) return false;
  const v = String(ver);
  return readStorage(SKIPPED_KEY) === v || readStorage(LEGACY_DISMISSED_KEY) === v;
}

export function skipCurrentUpdate() {
  if (state.latest_version) {
    writeStorage(SKIPPED_KEY, state.latest_version);
    sessionDismissedVer = state.latest_version;
  }
  modalOpen = false;
  notify();
  toast(`已忽略 v${state.latest_version || ''}，后续版本将自动提醒`);
}

function dismissModalForSession() {
  if (state.stage === 'downloading' || state.stage === 'verifying' || state.stage === 'installing') return;
  if (state.latest_version) {
    sessionDismissedVer = state.latest_version;
  }
  modalOpen = false;
  notify();
}

export function openUpdateModal() {
  modalOpen = true;
  modalLastSig = '';
  notify();
}

export function closeUpdateModal() {
  dismissModalForSession();
}

function resolvePreferredMirror() {
  return readStorage(MIRROR_PREF_KEY) || 'auto';
}

function resolveBrowserDownloadUrl() {
  const plat = state.platform || detectUpdaterPlatform();
  const key = backendPlatformParam(plat);
  const direct = state.asset?.url || state.platforms?.[key]?.url || '';
  if (direct && direct.startsWith('https://github.com/Bireo/Biro/releases/download/')) {
    return `https://gh-proxy.com/${direct}`;
  }
  return officialUpdaterPage(state.release_url);
}

function openIosSigner(scheme) {
  const nativeOpen = window.__BIRO_NATIVE__?.openSignerStore;
  if (typeof nativeOpen === 'function') {
    nativeOpen(scheme, ALTSTORE_SOURCE);
    return;
  }
  const deepLink = `${scheme}://source?url=${encodeURIComponent(ALTSTORE_SOURCE)}`;
  openExternalLink(deepLink);
}

// ---------------------------------------------------------------------------
// Qlink-Style Centered Update Modal (#biroUpdateModal)
// ---------------------------------------------------------------------------
function ensureModalMounted() {
  if (modalEl && modalEl.isConnected) return modalEl;
  const existing = document.getElementById('biroUpdateModal');
  if (existing) {
    modalEl = existing;
    return modalEl;
  }
  if (!document.body) return null;
  const el = document.createElement('div');
  el.id = 'biroUpdateModal';
  el.className = 'biro-update-backdrop hidden';
  el.setAttribute('role', 'dialog');
  el.setAttribute('aria-modal', 'true');
  el.setAttribute('aria-label', '发现 Biro 新版本');
  el.addEventListener('click', async (e) => {
    if (e.target === el) {
      dismissModalForSession();
      return;
    }
    const btn = e.target.closest('[data-upd-act]');
    if (!btn) return;
    const act = btn.dataset.updAct;
    if (act === 'close' || act === 'later') {
      dismissModalForSession();
    } else if (act === 'skip') {
      skipCurrentUpdate();
    } else if (act === 'start') {
      startAppUpdateDownload(resolvePreferredMirror());
    } else if (act === 'cancel') {
      cancelAppUpdateDownload();
    } else if (act === 'install') {
      installDownloadedUpdate();
    } else if (act === 'browser') {
      openExternalLink(resolveBrowserDownloadUrl());
    } else if (act === 'release') {
      openExternalLink(officialUpdaterPage(state.release_url));
    } else if (act === 'altstore') {
      openIosSigner('altstore');
    } else if (act === 'sidestore') {
      openIosSigner('sidestore');
    } else if (act === 'copy-esign') {
      const ok = await copyText(ESIGN_CN_SOURCE);
      toast(ok ? '已复制全能签国内加速源地址' : '复制失败，请手动复制');
    }
  });
  document.body.appendChild(el);
  modalEl = el;
  return modalEl;
}

function getModalRenderSig(s) {
  return [
    modalOpen ? '1' : '0',
    s.stage,
    s.current_version,
    s.latest_version,
    s.platform,
    s.download_allowed ? '1' : '0',
    s.error,
    (s.notes || []).length,
  ].join('|');
}

function getModalProgressMeta(s) {
  const pct = Math.round(Math.max(0, Math.min(100, Number(s.percent) || 0)));
  const parts = [`${pct}%`];
  if (s.downloaded_bytes > 0) {
    const total = s.total_bytes > 0 ? formatBytes(s.total_bytes) : '计算中';
    parts.push(`${formatBytes(s.downloaded_bytes)} / ${total}`);
  }
  const spd = formatSpeed(s.speed_bps);
  if (spd) parts.push(spd);
  return parts.join(' · ');
}

function getModalStageLabel(s) {
  if (s.stage === 'downloading') {
    return s.active_mirror ? `高速下载中 · ${s.active_mirror}` : '正在优选高速节点下载…';
  }
  if (s.stage === 'verifying') return '正在校验 SHA-256 完整性…';
  if (s.stage === 'installing') {
    return s.platform === 'windows' ? '正在静默升级并重启 Biro…' : '正在唤起系统安装…';
  }
  if (s.stage === 'ready') {
    return isIosPlatform(s.platform) ? 'IPA 校验完成，已就绪' : '安装包校验完成，已就绪';
  }
  return '';
}

function renderUpdateModal() {
  const el = ensureModalMounted();
  if (!el) return;

  if (!modalOpen || !state.latest_version) {
    el.classList.add('hidden');
    modalLastSig = '';
    return;
  }

  const sig = getModalRenderSig(state);
  if (modalLastSig === sig && state.stage === 'downloading') {
    const fill = el.querySelector('.biro-upd-progress-fill');
    if (fill) fill.style.width = `${Math.max(0, Math.min(100, Number(state.percent) || 0)).toFixed(1)}%`;
    const lbl = el.querySelector('[data-upd-stage-label]');
    if (lbl) lbl.textContent = getModalStageLabel(state);
    const stats = el.querySelector('[data-upd-stats]');
    if (stats) stats.textContent = getModalProgressMeta(state);
    return;
  }
  modalLastSig = sig;

  const plat = state.platform || detectUpdaterPlatform();
  const isIos = isIosPlatform(plat);
  const stage = state.stage || 'idle';
  const busy = stage === 'downloading' || stage === 'verifying' || stage === 'installing';
  const showProgress = busy || stage === 'ready';
  const pct = Math.max(0, Math.min(100, Number(state.percent) || 0));
  const assetSizeStr = state.asset?.size ? formatBytes(state.asset.size) : '';
  const canInAppDownload = isNativeDownloadPlatform(plat) && state.download_allowed && state.trusted_release;

  const notesHtml =
    state.notes && state.notes.length
      ? `<div class="biro-upd-notes-box">
           <div class="biro-upd-section-label">更新内容</div>
           <ul class="biro-upd-notes">${state.notes.map((n) => `<li>${esc(n)}</li>`).join('')}</ul>
         </div>`
      : '';

  const progressHtml = showProgress
    ? `<div class="biro-upd-progress-box">
         <div class="biro-upd-progress-meta">
           <span data-upd-stage-label>${esc(getModalStageLabel(state))}</span>
           <span data-upd-stats>${esc(getModalProgressMeta(state))}</span>
         </div>
         <div class="biro-upd-progress-track">
           <span class="biro-upd-progress-fill ${stage === 'verifying' || stage === 'installing' ? 'is-ok' : ''}" style="width:${pct.toFixed(1)}%"></span>
         </div>
       </div>`
    : '';

  const errorHtml = state.error
    ? `<div class="biro-upd-error">${esc(state.error)}</div>`
    : '';

  const iosSignerHtml = isIos
    ? `<div class="biro-upd-ios-box">
         <div class="biro-upd-ios-tip">下载校验完成后将自动拉起系统分享，可直接发送到轻松签、全能签、TrollStore 或 SideStore 安装</div>
         <div class="biro-upd-ios-links">
           <button class="biro-upd-chip" type="button" data-upd-act="altstore">AltStore 源</button>
           <button class="biro-upd-chip" type="button" data-upd-act="sidestore">SideStore 源</button>
           <button class="biro-upd-chip" type="button" data-upd-act="copy-esign">复制全能签源</button>
           <button class="biro-upd-chip" type="button" data-upd-act="browser">Safari 下载</button>
         </div>
       </div>`
    : '';

  let primaryBtnHtml = '';
  if (stage === 'downloading') {
    primaryBtnHtml = `<button class="biro-upd-btn secondary" type="button" data-upd-act="cancel">取消下载</button>`;
  } else if (stage === 'verifying') {
    primaryBtnHtml = `<button class="biro-upd-btn primary" type="button" disabled>正在校验安装包…</button>`;
  } else if (stage === 'installing') {
    primaryBtnHtml = `<button class="biro-upd-btn primary" type="button" disabled>${plat === 'windows' ? '正在静默升级并重启…' : '正在唤起系统安装…'}</button>`;
  } else if (stage === 'ready' && canInAppDownload) {
    const readyText = isIos ? '发送到签名工具' : plat === 'windows' ? '立即安装并重启' : '立即安装更新';
    primaryBtnHtml = `<button class="biro-upd-btn primary" type="button" data-upd-act="install">${readyText}</button>`;
  } else if (stage === 'error') {
    primaryBtnHtml = `
      <div class="biro-upd-btn-pair">
        ${canInAppDownload ? `<button class="biro-upd-btn primary" type="button" data-upd-act="start">重试更新</button>` : ''}
        <button class="biro-upd-btn secondary" type="button" data-upd-act="browser">浏览器下载</button>
      </div>`;
  } else if (canInAppDownload) {
    const startText = isIos
      ? `下载新版 IPA${assetSizeStr ? ` (${assetSizeStr})` : ''}`
      : `立即更新${assetSizeStr ? ` (${assetSizeStr})` : ''}`;
    primaryBtnHtml = `<button class="biro-upd-btn primary" type="button" data-upd-act="start">${startText}</button>`;
  } else {
    primaryBtnHtml = `<button class="biro-upd-btn primary" type="button" data-upd-act="browser">前往下载新版本</button>`;
  }

  const footerRowHtml = !busy
    ? `<div class="biro-upd-footer-links">
         <button class="biro-upd-text-btn" type="button" data-upd-act="later">稍后再说</button>
         <span class="biro-upd-sep">·</span>
         <button class="biro-upd-text-btn" type="button" data-upd-act="skip">忽略此版本</button>
         <span class="biro-upd-sep">·</span>
         <button class="biro-upd-text-btn" type="button" data-upd-act="release">发布页 ↗</button>
       </div>`
    : '';

  el.innerHTML = `
    <div class="biro-update-modal">
      <div class="biro-upd-head">
        <div class="biro-upd-head-left">
          <span class="biro-upd-badge-icon" aria-hidden="true">↑</span>
          <div>
            <div class="biro-upd-title">发现新版本</div>
            <div class="biro-upd-ver-row">
              <span class="biro-upd-ver-cur">v${esc(state.current_version)}</span>
              <span class="biro-upd-ver-arrow">→</span>
              <span class="biro-upd-ver-new">v${esc(state.latest_version)}</span>
            </div>
          </div>
        </div>
        ${busy ? '' : `<button class="biro-upd-close" type="button" data-upd-act="close" aria-label="关闭">×</button>`}
      </div>
      <div class="biro-upd-body">
        ${notesHtml}
        ${progressHtml}
        ${errorHtml}
        ${iosSignerHtml}
      </div>
      <div class="biro-upd-actions">
        ${primaryBtnHtml}
        ${footerRowHtml}
      </div>
    </div>
  `;
  el.classList.remove('hidden');
}

// ---------------------------------------------------------------------------
// Subtle Floating Pill (shown only when modal is closed & update isn't skipped)
// ---------------------------------------------------------------------------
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
      if (state.latest_version) {
        writeStorage(SKIPPED_KEY, state.latest_version);
        sessionDismissedVer = state.latest_version;
      }
      renderFloatingBanner();
      return;
    }
    const actionBtn = e.target.closest('[data-update-pill-action]');
    if (actionBtn && actionBtn.dataset.updatePillAction === 'install') {
      e.stopPropagation();
      installDownloadedUpdate();
      return;
    }
    openUpdateModal();
  });
  document.body.appendChild(el);
  bannerEl = el;
  return bannerEl;
}

function renderFloatingBanner() {
  const el = ensureBannerMounted();
  if (!el) return;

  const show =
    !modalOpen &&
    Boolean(state.has_update) &&
    Boolean(state.latest_version) &&
    !isSkippedVersion(state.latest_version);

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
    btnText = isIosPlatform(state.platform) ? '发送签名' : '立即安装';
    btnAction = 'install';
  }

  el.innerHTML = `
    <span class="update-pill-dot" aria-hidden="true"></span>
    <span class="update-pill-text">${label}</span>
    <button class="update-pill-cta" type="button" data-update-pill-action="${btnAction}">${btnText}</button>
    <button class="update-pill-close" type="button" data-update-pill-dismiss aria-label="忽略此版本">×</button>
  `;
  el.classList.remove('hidden');
}

export function openExternalLink(url) {
  return openExternalUrl(url);
}

// ---------------------------------------------------------------------------
// Check / Download / Poll / Auto-Install Flow
// ---------------------------------------------------------------------------
export async function checkForUpdates({ force = false, silent = true } = {}) {
  const platform = detectUpdaterPlatform();
  const wasBusy = state.stage === 'downloading' || state.stage === 'verifying' || state.stage === 'installing';
  state = {
    ...state,
    platform,
    ...(wasBusy ? {} : { stage: 'checking', error: '' }),
  };
  notify();

  try {
    const qs = new URLSearchParams({
      force: force ? '1' : '0',
      platform: backendPlatformParam(platform),
      _t: String(Date.now()),
    });
    const res = await doGet(`/api/updater/check?${qs.toString()}`, { timeoutMs: 14000, retries: 1 });
    if (res && res.ok === false) {
      const errMsg = res.error || res.state?.error || '无法确认官方发布';
      if (!wasBusy) {
        mergePayload(res);
        state = {
          ...state,
          has_update: false,
          trusted_release: false,
          download_allowed: false,
          latest_version: '',
          asset: null,
          local_path: '',
          mirrors_resolved: [],
          release_url: OFFICIAL_RELEASES,
          checked_at: Date.now(),
          stage: 'error',
          error: errMsg,
        };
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

    const foundNew = Boolean(state.has_update && state.latest_version);
    if (foundNew) {
      const playerOpen = Boolean(document.body?.classList.contains('player-open'));
      if (!silent) {
        modalOpen = true;
      } else if (
        !playerOpen &&
        !isSkippedVersion(state.latest_version) &&
        sessionDismissedVer !== state.latest_version &&
        autoPromptedVer !== state.latest_version
      ) {
        autoPromptedVer = state.latest_version;
        modalOpen = true;
      }
    }
    notify();

    if (!silent && !foundNew) {
      if (state.error) {
        toast(`检查更新失败：${state.error}`);
      } else {
        toast(state.trusted_release ? `当前 v${state.current_version} 已是最新版本` : '当前无法确认官方版本');
      }
    }
    return getUpdaterState();
  } catch (err) {
    const msg = err?.message || '网络异常，请稍后重试';
    if (!wasBusy) {
      state = {
        ...state,
        has_update: false,
        trusted_release: false,
        download_allowed: false,
        latest_version: '',
        asset: null,
        local_path: '',
        mirrors_resolved: [],
        release_url: OFFICIAL_RELEASES,
        stage: 'error',
        error: msg,
      };
    }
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
        if (st === 'ready' && autoInstallPending) {
          autoInstallPending = false;
          installDownloadedUpdate({ fromAutoFlow: true });
        } else if (st === 'error') {
          autoInstallPending = false;
          toast(state.error || '更新下载失败，请稍后重试');
        }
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
  if (
    !isNativeDownloadPlatform(platform) ||
    !state.trusted_release ||
    !state.download_allowed ||
    !/^[a-f0-9]{64}$/i.test(state.asset?.sha256 || '')
  ) {
    openExternalLink(resolveBrowserDownloadUrl());
    return getUpdaterState();
  }
  stopPolling();
  autoInstallPending = true;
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
    const res = await doPost('/api/updater/download', {
      mirror,
      platform: backendPlatformParam(platform),
    });
    if (res && res.ok === false) {
      autoInstallPending = false;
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

    if (state.stage === 'ready') {
      if (autoInstallPending) {
        autoInstallPending = false;
        await installDownloadedUpdate({ fromAutoFlow: true });
      }
      return getUpdaterState();
    }

    if (state.stage === 'error' || state.stage === 'idle') {
      autoInstallPending = false;
      return getUpdaterState();
    }

    pollTimer = setInterval(pollDownloadStatus, POLL_INTERVAL_MS);
    pollDownloadStatus();
    return getUpdaterState();
  } catch (err) {
    autoInstallPending = false;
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
  autoInstallPending = false;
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

export async function installDownloadedUpdate({ fromAutoFlow = false } = {}) {
  const platform = state.platform || detectUpdaterPlatform();
  if (!isNativeDownloadPlatform(platform)) {
    openExternalLink(resolveBrowserDownloadUrl());
    return { ok: true, action: 'official_release_page' };
  }
  const version = state.latest_version;
  const sha = state.asset?.sha256;
  if (state.stage !== 'ready' || !state.trusted_release || !version || !/^[a-f0-9]{64}$/i.test(sha || '')) {
    toast('安装包尚未通过官方校验，请重新下载');
    return { ok: false, error: 'not_verified' };
  }

  // Android: native bridge calls /api/updater/install, re-verifies SHA-256 + package + versionCode,
  // and opens Android FileProvider system installer.
  if (platform === 'android') {
    const bridge = window.__BIRO_NATIVE__?.installApk;
    if (typeof bridge !== 'function' || !state.local_path) {
      toast('当前安装通道不可用，将打开浏览器下载');
      openExternalLink(resolveBrowserDownloadUrl());
      return { ok: false, error: 'native_bridge_unavailable' };
    }
    try {
      const accepted = bridge(state.local_path, sha, version);
      toast(accepted ? '请在系统安装界面确认升级 Biro' : '安装包签名或摘要校验未通过');
      return { ok: Boolean(accepted), action: 'android_apk_intent' };
    } catch {
      return { ok: false, error: 'native_bridge_failed' };
    }
  }

  // Windows & iOS: confirm + re-verify SHA-256 via backend /api/updater/install
  try {
    state = { ...state, stage: 'installing', error: '' };
    notify();

    const res = await doPost('/api/updater/install', { confirmed: true, version, sha256: sha });
    if (!res?.ok) {
      const error = res?.error || '安装前校验失败';
      state = { ...state, stage: 'ready', error };
      notify();
      toast(error);
      return res || { ok: false, error };
    }
    if (res.version !== version || String(res.sha256 || '').toLowerCase() !== String(sha).toLowerCase()) {
      state = { ...state, stage: 'ready', error: '安装包校验不匹配' };
      notify();
      toast('安装包校验不匹配');
      return { ok: false, error: 'authority_mismatch' };
    }

    if (res.action === 'windows_installer_launched') {
      toast(`正在静默升级到 Biro v${version}，完成后将自动重启`, 6000);
      return res;
    }

    if (res.action === 'ios_ipa_share') {
      state = { ...state, stage: 'ready' };
      notify();
      const shareBridge = window.__BIRO_NATIVE__?.shareUpdateIpa;
      if (typeof shareBridge === 'function' && res.local_path) {
        shareBridge(res.local_path);
        toast('请选择轻松签、全能签、TrollStore 或 SideStore 安装新版 IPA', 5000);
        return res;
      }
      openExternalLink(resolveBrowserDownloadUrl());
      return res;
    }

    // Windows fallback if installer spawn failed
    state = { ...state, stage: 'ready' };
    notify();
    if (res.action === 'windows_verified_file') {
      const path = String(res.local_path || '');
      if (path) {
        await copyText(path);
        toast('安装包已校验，路径已复制到剪贴板，请手动运行安装', 5500);
      }
    } else if (!fromAutoFlow) {
      openExternalLink(resolveBrowserDownloadUrl());
    }
    return res;
  } catch (err) {
    const msg = err?.message || '启动安装失败';
    state = { ...state, stage: 'ready', error: msg };
    notify();
    toast(msg);
    return { ok: false, error: msg };
  }
}

export function initAutoUpdater({ apiGet, apiPost, showToast, openUpdateSettings } = {}) {
  if (apiGet) helpers.apiGet = apiGet;
  if (apiPost) helpers.apiPost = apiPost;
  if (showToast) helpers.showToast = showToast;
  if (openUpdateSettings) helpers.openUpdateSettings = openUpdateSettings;

  state = { ...state, platform: detectUpdaterPlatform() };
  ensureBannerMounted();
  ensureModalMounted();
  renderFloatingBanner();

  if (!initialized) {
    initialized = true;
    if (readStorage(AUTO_CHECK_KEY) !== '0') {
      if (startupTimer) clearTimeout(startupTimer);
      startupTimer = setTimeout(() => {
        startupTimer = null;
        if (readStorage(AUTO_CHECK_KEY) !== '0') {
          checkForUpdates({ force: false, silent: true });
        }
      }, STARTUP_DELAY_MS);
    }
    if (periodicTimer) clearInterval(periodicTimer);
    periodicTimer = setInterval(() => {
      if (readStorage(AUTO_CHECK_KEY) !== '0') {
        checkForUpdates({ force: false, silent: true });
      }
    }, PERIODIC_CHECK_MS);
  }
}
