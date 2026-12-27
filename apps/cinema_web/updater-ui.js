// Biro Cross-Platform Auto-Updater UI Controller (PC / Android / iPad / iOS / Web)
// Handles background update checks, China-mirror download polling, silent/native install,
// and the subtle non-intrusive floating update pill.

const DISMISSED_KEY = 'biro_dismissed_update_ver';
const AUTO_CHECK_KEY = 'biro_auto_check_update';
const POLL_INTERVAL_MS = 450;
const STARTUP_DELAY_MS = 3500;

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
  current_version: '1.0.15',
  latest_version: '',
  has_update: false,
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
let autoInstallPending = false;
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
  if (data.latest_version !== undefined && data.latest_version !== null) {
    next.latest_version = String(data.latest_version);
  }
  if (typeof data.has_update === 'boolean') next.has_update = data.has_update;
  if (data.platform) next.platform = String(data.platform);
  if (data.notes !== undefined) next.notes = normalizeNotes(data.notes);
  if (data.release_url !== undefined) next.release_url = String(data.release_url || '');
  if (data.web_url !== undefined) next.web_url = String(data.web_url || '');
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
      } else if (state.platform === 'windows' || state.platform === 'android') {
        startAppUpdateDownload('auto');
      } else if (state.release_url || state.web_url) {
        openExternalLink(state.release_url || state.web_url);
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
    btnText = '安装';
    btnAction = 'install';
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
      const errMsg = res.error || res.state?.error || '服务端返回异常';
      state = {
        ...state,
        checked_at: Date.now(),
        ...(wasBusy ? {} : { stage: silent ? 'idle' : 'error', error: silent ? '' : errMsg }),
      };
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
        toast(`发现新版本 v${state.latest_version}，可一键无感升级`);
      } else if (state.error) {
        toast(`检查更新失败：${state.error}`);
      } else {
        toast(`当前 v${state.current_version} 已是最新版本`);
      }
    }
    return getUpdaterState();
  } catch (err) {
    const msg = err?.message || '网络异常，请稍后重试';
    state = {
      ...state,
      ...(wasBusy ? {} : { stage: silent ? 'idle' : 'error', error: silent ? '' : msg }),
    };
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
        if (st === 'ready') {
          const shouldAuto = autoInstallPending;
          autoInstallPending = false;
          if (shouldAuto && (state.platform === 'windows' || state.platform === 'android')) {
            await installDownloadedUpdate();
          } else {
            toast(`Biro v${state.latest_version || ''} 下载完成，可立即安装`);
          }
        } else if (st === 'error') {
          autoInstallPending = false;
          toast(state.error || '更新下载失败，请稍后重试');
        } else {
          autoInstallPending = false;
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
  stopPolling();
  autoInstallPending = platform === 'windows' || platform === 'android';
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
      const shouldAuto = autoInstallPending;
      autoInstallPending = false;
      if (shouldAuto) await installDownloadedUpdate();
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

export async function installDownloadedUpdate() {
  const platform = state.platform || detectUpdaterPlatform();
  try {
    const res = await doPost('/api/updater/install', {
      platform,
      local_path: state.local_path || undefined,
    });
    if (res && res.ok === false) {
      const errMsg = res.error || '安装更新失败';
      state = { ...state, error: errMsg };
      notify();
      toast(errMsg);
      return res;
    }

    const action = res?.action || '';
    if (action === 'windows_silent_installer') {
      state = { ...state, stage: 'installing', error: '' };
      notify();
      toast('正在无感升级并自动重启 Biro，请稍候…', 5000);
      setTimeout(() => {
        try {
          window.ipc?.postMessage(JSON.stringify({ cmd: 'close' }));
        } catch {}
      }, 350);
    } else if (action === 'android_apk_intent') {
      const apkPath = res?.local_path || state.local_path;
      if (typeof window.__BIRO_NATIVE__?.installApk === 'function' && apkPath) {
        window.__BIRO_NATIVE__.installApk(apkPath);
        toast('正在唤起系统安装器…');
      } else if (res?.download_url) {
        openExternalLink(res.download_url);
      }
    } else if (action === 'ios_external_url' || platform === 'web' || res?.download_url) {
      const targetUrl = res?.download_url || state.release_url || state.web_url;
      if (targetUrl) openExternalLink(targetUrl);
    } else if (res?.message) {
      toast(res.message);
    }
    return res;
  } catch (err) {
    const msg = err?.message || '安装更新失败';
    state = { ...state, error: msg };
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
