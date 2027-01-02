// Biro Personal Center ("我的") + Focused Channel Sheets + Clean Apple/Infuse Settings
// Zero visual clutter on landing screens; every capability stays 1 click away in a focused sheet.

import {
  getUpdaterState,
  subscribeUpdater,
  checkForUpdates,
  startAppUpdateDownload,
  cancelAppUpdateDownload,
  installDownloadedUpdate,
  openUpdateModal,
  openExternalLink,
} from './updater-ui.js';
import { sourceHealthPresentation } from './source-evidence-ui.js';
import { packCollectionPresentation } from './player-runtime-ui.js';

const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));

function esc(s) {
  return String(s ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

const SVG_CHEVRON = `<svg class="biro-chevron" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m9 18 6-6-6-6"></path></svg>`;

export const REVAMPED_SETTINGS_TABS = [
  {
    id: 'appearance',
    label: '通用',
    desc: '外观主题、设备名称与动效',
    icon: `<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="4"></circle><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41"></path></svg>`,
  },
  {
    id: 'playback',
    label: '播放与净化',
    desc: '画质色彩、播放习惯与广告净化',
    icon: `<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><polygon points="6 4 20 12 6 20 6 4"></polygon></svg>`,
  },
  {
    id: 'system',
    label: '存储与关于',
    desc: '缓存空间、多端同步与本机信息',
    icon: `<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="12" rx="2"></rect><path d="M8 20h8M12 16v4"></path></svg>`,
  },
];

const POLICY_LABELS = [
  ['4k_first', '4K 优先'],
  ['emby_first', '媒体服'],
  ['free_fast', '秒播优先'],
];

const PROVIDER_LABELS = {
  quark: '夸克网盘',
  uc: 'UC 网盘',
  baidu: '百度网盘',
  aliyun: '阿里云盘',
  '123': '123 云盘',
  '115': '115 网盘',
  tianyi: '天翼云盘',
  xunlei: '迅雷云盘',
  mobile: '移动云盘',
  pikpak: 'PikPak',
  openlist: 'OpenList',
};

const DRIVE_HELP = {
  quark: {
    btn: '打开夸克网盘 ↗',
    url: 'https://pan.quark.cn/',
    placeholder: '粘贴夸克网盘 Cookie（原生免囤片 4K 直连）',
    hint: '登录 → F12 → Network 刷新任一请求 → 复制请求头 Cookie 粘贴即可（播完自动清理）',
  },
  uc: {
    btn: '打开 UC 网盘 ↗',
    url: 'https://drive.uc.cn/',
    placeholder: '粘贴 UC 网盘 Cookie（原生免囤片 4K 直连）',
    hint: '登录 → F12 → Network 刷新任一请求 → 复制请求头 Cookie 粘贴即可（播完自动清理）',
  },
  baidu: {
    btn: '打开百度网盘 ↗',
    url: 'https://pan.baidu.com/disk/main',
    placeholder: '粘贴百度网盘 Cookie（含 BDUSS 与 STOKEN）',
    hint: '登录 → F12 → Network 刷新任一请求 → 复制请求头 Cookie 粘贴即可（支持自动转存直连与清理）',
  },
  aliyun: {
    btn: '打开阿里云盘 ↗',
    url: 'https://www.alipan.com/drive',
    placeholder: '粘贴阿里云盘 Refresh Token（原生免囤片 4K 直连）',
    hint: '登录后按 F12 → 控制台粘贴「复制提取命令」回车，Refresh Token 自动复制（播完自动进回收站）',
    snippet: "copy(JSON.parse(localStorage.getItem('token')||'{}').refresh_token||'')",
  },
  '123': {
    btn: '打开 123 云盘 ↗',
    url: 'https://www.123pan.com/',
    placeholder: '可选：Bearer Token（推荐点击上方「一键授权登录」自动获取）',
    hint: '推荐直接点击「一键授权登录」，扫码/登录后自动提取填充；也支持手动粘贴 Token',
    snippet: "prompt('复制下方 123 云盘 Token',(localStorage.getItem('authorToken')||'').replace(/^Bearer\\s+/i,''))",
  },
  '115': {
    btn: '打开 115 网盘 ↗',
    url: 'https://115.com/',
    placeholder: '粘贴 115 Cookie（含 UID / CID / SEID）',
    hint: '登录 → F12 → Network 刷新任一请求 → 复制请求头 Cookie 粘贴即可（建议配合 OpenList 满速直连）',
  },
  tianyi: {
    btn: '打开天翼云盘 ↗',
    url: 'https://cloud.189.cn/',
    placeholder: '粘贴天翼云盘 Cookie（含 COOKIE_LOGIN_USER）',
    hint: '登录 → F12 → Network 刷新任一请求 → 复制请求头 Cookie 粘贴即可（建议配合 OpenList 直连）',
  },
  xunlei: {
    btn: '打开迅雷云盘 ↗',
    url: 'https://pan.xunlei.com/',
    placeholder: '粘贴迅雷云盘 Cookie / Token',
    hint: '登录 → F12 → Network 复制请求头 Cookie 或挂载至 OpenList 统一直连',
  },
  mobile: {
    btn: '打开移动云盘 ↗',
    url: 'https://yun.139.com/',
    placeholder: '粘贴移动云盘 Authorization / Cookie',
    hint: '登录 → F12 → Network 复制请求头 Cookie 或挂载至 OpenList 统一直连',
  },
  pikpak: {
    btn: '打开 PikPak ↗',
    url: 'https://mypikpak.com/',
    placeholder: '粘贴 PikPak Refresh Token / Cookie',
    hint: '登录 → F12 → Application/LocalStorage 获取 Token，或配合 OpenList 挂载直连',
  },
  openlist: {
    btn: '查看 OpenList 文档 ↗',
    url: 'https://doc.oplist.org/',
    placeholder: '可选：Bearer Token（未设鉴权可留空）',
    hint: '填入自建 OpenList / AList 地址，可将上述任意网盘统一挂载为满速直链',
  },
};

let hubCache = null;
let activeSheetKind = null;
let pansouTestHits = [];
let pansouFilterDead = (() => {
  try {
    const raw = localStorage.getItem('biro_pansou_filter_dead_v1');
    return raw === null ? true : raw === '1';
  } catch {
    return true;
  }
})();
let lastDriveProvider = (() => {
  try {
    return localStorage.getItem('biro_drive_provider_v1') || 'quark';
  } catch {
    return 'quark';
  }
})();
let pansouFilterStats = null;
let lastProfileCtx = null;
let cachedStoragePaths = null;
let storagePathsFetching = false;
let storagePathsFetchedOnce = false;
let storageSubPathsOpen = false;
let unsubscribeSettingsUpdater = null;

const AUTO_CHECK_UPDATE_KEY = 'biro_auto_check_update';

function isAutoCheckUpdateEnabled() {
  try {
    return localStorage.getItem(AUTO_CHECK_UPDATE_KEY) !== '0';
  } catch {
    return true;
  }
}

function formatUpdaterBytes(bytes) {
  const n = Number(bytes) || 0;
  if (n <= 0) return '0 B';
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function formatUpdaterSpeed(bps) {
  const n = Number(bps) || 0;
  if (n <= 0) return '';
  if (n < 1024 * 1024) return `${Math.max(1, Math.round(n / 1024))} KB/s`;
  return `${(n / (1024 * 1024)).toFixed(2)} MB/s`;
}

async function copyTextToClipboard(text) {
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

function resolveUpdaterUrls(u) {
  const page = String(u.release_url || '');
  const valid = /^https:\/\/github\.com\/Bireo\/Biro\/releases\/tag\/v(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)$/;
  const release = valid.test(page) ? page : 'https://github.com/Bireo/Biro/releases';
  return { release, windows: release, android: release, ios: release, primary: release };
}

function getUpdaterCardSig(u) {
  return [
    u.stage || 'idle',
    u.has_update ? '1' : '0',
    u.trusted_release ? '1' : '0',
    u.current_version || '',
    u.latest_version || '',
    u.error || '',
    (u.notes || []).length,
    u.platform || '',
    u.release_channel || '',
    u.download_allowed ? '1' : '0',
  ].join('|');
}

function renderAboutVersionHtml(u) {
  const cur = u.current_version || '1.0.20';
  let badge = `<span class="meta-pill">待检查</span>`;
  if (u.stage === 'checking') {
    badge = `<span class="meta-pill">检查中…</span>`;
  } else if (u.stage === 'error' || u.error) {
    badge = `<span class="meta-pill danger">检查失败</span>`;
  } else if (u.has_update && u.latest_version) {
    badge = `<span class="meta-pill gold">发现新版本 v${esc(u.latest_version)}</span>`;
  } else if (u.trusted_release) {
    badge = `<span class="meta-pill ok">已是最新</span>`;
  }
  return `<div class="update-version-pills"><span class="meta-pill">Biro v${esc(cur)}</span>${badge}</div>`;
}

function renderUpdaterProgressText(u) {
  const pct = Math.round(Math.max(0, Math.min(100, Number(u.percent) || 0)));
  const parts = [`${pct}%`];
  if (u.downloaded_bytes > 0) {
    const totalStr = u.total_bytes > 0 ? formatUpdaterBytes(u.total_bytes) : '计算中';
    parts.push(`${formatUpdaterBytes(u.downloaded_bytes)} / ${totalStr}`);
  }
  const spd = formatUpdaterSpeed(u.speed_bps);
  if (spd) parts.push(spd);
  return parts.join(' · ');
}

function renderUpdaterMirrorLabel(u) {
  const stageLabels = {
    downloading: '正在高速下载',
    verifying: '正在校验安装包',
    ready: '安装包已就绪',
    installing: u.platform === 'windows' ? '正在静默升级并重启' : '等待系统确认',
  };
  const base = stageLabels[u.stage] || '国内加速节点';
  return u.active_mirror ? `${base} · ${u.active_mirror}` : base;
}

function renderUpdaterCardInnerHtml(u) {
  const cur = u.current_version || '1.0.20';
  const stage = u.stage || 'idle';
  const checking = stage === 'checking';
  const isDownloading = stage === 'downloading' || stage === 'verifying';
  const showProgress = isDownloading || stage === 'ready' || stage === 'installing';
  const showDetails = Boolean(u.has_update) || showProgress || Boolean(u.error);
  const autoCheck = isAutoCheckUpdateEnabled();
  const urls = resolveUpdaterUrls(u);
  const plat = u.platform || 'web';
  const isIos = plat === 'ios' || plat === 'ipad';
  const isNative = plat === 'windows' || plat === 'android' || isIos;
  const esignDefaultUrl = 'https://bireo.github.io/Biro/esign-source.json';
  const esignCnUrl = 'https://bireo.github.io/Biro/esign-source-cn.json';
  const selectedMirror = (() => {
    try { return localStorage.getItem('biro_updater_mirror_pref') || 'auto'; } catch { return 'auto'; }
  })();
  const mirrorChoices = [
    { id: 'auto', label: '自动优选' },
    { id: 'gh_proxy_com', label: '国内 1' },
    { id: 'gh_proxy_org', label: '国内 2' },
    { id: 'hk_gh_proxy', label: '香港' },
    { id: 'official', label: '直连' },
  ];

  let statusPill = u.trusted_release ? `<span class="meta-pill ok">已是最新</span>` : `<span class="meta-pill">未检查</span>`;
  if (checking) {
    statusPill = `<span class="meta-pill">检查中…</span>`;
  } else if (stage === 'error' || u.error) {
    statusPill = `<span class="meta-pill danger">检查失败</span>`;
  } else if (u.has_update && u.latest_version) {
    statusPill = `<span class="meta-pill gold">新版本 v${esc(u.latest_version)}</span>`;
  }

  let actionsHtml = '';
  if (isNative) {
    if (isDownloading) {
      actionsHtml = `<button class="action-btn outline" id="btnCancelAppUpdate" type="button">取消下载</button>`;
    } else if (stage === 'ready') {
      actionsHtml = `<button class="action-btn" id="btnInstallAppUpdate" type="button">${isIos ? '发送到签名工具' : plat === 'windows' ? '立即安装并重启' : '立即安装更新'}</button>`;
    } else if (stage === 'installing') {
      actionsHtml = `<button class="action-btn" type="button" disabled>${plat === 'windows' ? '正在升级并重启…' : '等待系统确认…'}</button>`;
    } else if (u.has_update && u.download_allowed) {
      actionsHtml = `
        <button class="action-btn" id="btnStartAppUpdate" type="button">${isIos ? '下载新版 IPA' : '立即更新'}</button>
        <button class="action-btn outline" id="btnOpenUpdateModal" type="button">更新详情</button>
      `;
    } else if (u.has_update) {
      actionsHtml = `<button class="action-btn" data-updater-open="${esc(urls.release)}" type="button">前往发布页 ↗</button>`;
    }
  } else {
    const platMap = u.platforms || {};
    const cnPrefix = 'https://gh-proxy.com/';
    const quickLinks = [
      platMap.windows?.url ? `<button class="action-btn" type="button" data-updater-open="${esc(cnPrefix + platMap.windows.url)}">Windows 安装包</button>` : '',
      platMap.android?.url ? `<button class="action-btn outline" type="button" data-updater-open="${esc(cnPrefix + platMap.android.url)}">Android APK</button>` : '',
      platMap.ios?.url ? `<button class="action-btn outline" type="button" data-updater-open="${esc(cnPrefix + platMap.ios.url)}">iOS IPA</button>` : '',
    ].filter(Boolean).join('');
    actionsHtml = quickLinks || `<button class="action-btn" data-updater-open="${esc(urls.release)}" type="button">官方发布页 ↗</button>`;
  }
  if (!actionsHtml) { actionsHtml = `<button class="action-btn outline" data-updater-open="${esc(urls.release)}" type="button">发布页 ↗</button>`; }

  const pct = Math.max(0, Math.min(100, Number(u.percent) || 0));

  return `
    <div class="setting-row">
      <div class="update-card-head-main">
        <div class="setting-row-label">Biro v${esc(cur)}</div>
        <div class="update-version-pills" style="margin-top:4px">${statusPill}</div>
      </div>
      <button class="action-btn outline" id="btnCheckAppUpdate" type="button" ${checking || isDownloading ? 'disabled' : ''}>${checking ? '检查中…' : '检查更新'}</button>
    </div>
    <div class="setting-row">
      <div class="setting-row-label">自动检测更新</div>
      <label class="ios-switch sm"><input type="checkbox" id="chkAutoCheckUpdate" ${autoCheck ? 'checked' : ''} /><i></i></label>
    </div>
    ${isNative ? `<div class="setting-row">
      <div class="setting-row-label">下载线路</div>
      <div style="display:flex;gap:6px;flex-wrap:wrap;justify-content:flex-end">
        ${mirrorChoices.map((m) => `<button class="action-btn ${selectedMirror === m.id ? '' : 'outline'}" style="padding:4px 10px;font-size:12px" type="button" data-updater-mirror-pick="${esc(m.id)}">${esc(m.label)}</button>`).join('')}
      </div>
    </div>` : ''}
    ${(isIos || plat === 'web') ? `<div class="setting-row" id="biroEsignSourceCard">
      <div class="setting-row-label">iOS 全能签源</div>
      <div style="display:flex;gap:8px;flex-wrap:wrap;justify-content:flex-end">
        <button class="action-btn outline" type="button" data-updater-copy="${esc(esignDefaultUrl)}" data-updater-copy-label="全能签双线路源">双线路源</button>
        <button class="action-btn outline" type="button" data-updater-copy="${esc(esignCnUrl)}" data-updater-copy-label="全能签国内加速源">国内加速源</button>
      </div>
    </div>` : ''}
    ${
      showDetails
        ? `<div class="setting-row col update-detail-row">
            ${
              u.notes && u.notes.length
                ? `<ul class="update-card-notes">${u.notes.map((line) => `<li>${esc(line)}</li>`).join('')}</ul>`
                : ''
            }
            ${
              showProgress
                ? `<div class="update-progress-wrap">
                    <div class="update-mirror-meta">
                      <span data-updater-mirror-label>${esc(renderUpdaterMirrorLabel(u))}</span>
                      <span data-updater-stats>${esc(renderUpdaterProgressText(u))}</span>
                    </div>
                    <div class="update-progress-track">
                      <span class="update-progress-fill ${stage === 'verifying' ? 'is-verifying' : ''}" style="width:${pct.toFixed(1)}%"></span>
                    </div>
                  </div>`
                : u.active_mirror
                  ? `<div class="update-mirror-meta"><span>加速节点 · ${esc(u.active_mirror)}</span></div>`
                  : ''
            }
            ${u.error ? `<div class="update-error-msg">${esc(u.error)}</div>` : ''}
            ${
              actionsHtml
                ? plat === 'web'
                  ? `<div class="update-actions-row">${actionsHtml}</div>`
                  : `<div class="update-actions-row">${actionsHtml}</div>`
                : ''
            }
          </div>`
        : ''
    }
  `;
}

export function getCachedHubState() {
  return hubCache;
}

export async function fetchStoragePaths(apiGet) {
  try {
    const res = await apiGet('/api/storage/paths');
    if (res?.ok) {
      cachedStoragePaths = res;
      return cachedStoragePaths;
    }
  } catch {}
  return cachedStoragePaths;
}

export async function fetchHubState(apiGet) {
  try {
    const res = await apiGet('/api/hub/state');
    if (res?.ok && res.hub) {
      hubCache = res.hub;
      return hubCache;
    }
  } catch {
    // non-fatal
  }
  return hubCache;
}

export async function cleanupHubOnPlayerClose(apiPost) {
  if (!hubCache) return;
  const tasks = [];
  if (hubCache.pansou?.auto_clean_temp && (hubCache.pansou?.active_temp_count || 0) > 0) {
    tasks.push(
      apiPost('/api/hub/pansou/cleanup', {})
        .then((r) => {
          if (r?.hub) hubCache = r.hub;
        })
        .catch(() => {})
    );
  }
  if (hubCache.stremio_magnet?.auto_delete_on_stop && (hubCache.stremio_magnet?.active_torrent_count || 0) > 0) {
    tasks.push(
      apiPost('/api/hub/rqbit/cleanup', {})
        .then((r) => {
          if (r?.hub) hubCache = r.hub;
        })
        .catch(() => {})
    );
  }
  if (tasks.length) await Promise.allSettled(tasks);
}

function getHubSnapshot() {
  return (
    hubCache || {
      priority_policy: '4k_first',
      pansou: { enabled: false, api_url: '', auto_clean_temp: true, temp_folder_name: 'BiroTempCache', drives: [], active_temp_count: 0 },
      stremio_magnet: { addons: [], rqbit_url: 'http://127.0.0.1:3030', rqbit_enabled: false, allow_mobile_p2p: false, auto_delete_on_stop: true, active_torrent_count: 0 },
      emby_servers: [],
      watermark_demoted_vods: [],
    }
  );
}

// ==========================================================================
// 1. Personal Center ("我的") — Calm, Serene Grouped List
// ==========================================================================

export function renderProfilePage(ctx, initialSubpage = null) {
  lastProfileCtx = ctx;
  if (initialSubpage) activeSheetKind = initialSubpage;
  if (activeSheetKind) {
    renderHubSubpage(activeSheetKind, ctx);
    return;
  }
  const { main, state, apiPost, showToast, openSettingsPage, resetTasteProfile } = ctx;
  const hub = getHubSnapshot();
  const vodSources = state.vodSources || [];
  const enabledVods = vodSources.filter((v) => v.enabled).length;
  const favCount = (state.favorites || []).length;
  const isTouchUi = document.body.classList.contains('biro-mobile') || document.body.classList.contains('biro-ipad');

  const pansouDrives = hub.pansou?.drives || [];
  const pansouOn = Boolean(hub.pansou?.enabled);
  const embyCount = (hub.emby_servers || []).filter((s) => s.enabled).length;
  const addonCount = (hub.stremio_magnet?.addons || []).filter((a) => a.enabled).length;
  const rqbitOn = Boolean(hub.stremio_magnet?.rqbit_enabled);
  const packEvidence=packCollectionPresentation(state.packsData?.packs);
  const packsReady=packEvidence.ready;
  const packsRightLabel=packEvidence.label;

  main.innerHTML = `
    <div class="profile-page-shell view-enter" id="profilePageShell">
      <header class="me-header">
        <div class="me-identity">
          <div class="me-avatar">
            <img class="brand-icon-dark" src="./assets/biro-logo-dark.png" alt="Biro" />
            <img class="brand-icon-light" src="./assets/biro-logo-light.png" alt="Biro" />
          </div>
          <div style="min-width:0">
            <h1 class="me-title">${esc(resolveDisplayDeviceName(state.settings.deviceName))}</h1>
            <p class="me-subtitle">${enabledVods} 个片源 · ${favCount} 部收藏</p>
          </div>
        </div>
        <div class="me-header-actions">
          <button class="me-pill-btn" id="profOpenGuideBtn" type="button" title="逐步查看 Biro 与添加视频源引导">
            <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
              <circle cx="12" cy="12" r="9"></circle>
              <path d="M9.4 9.5a2.7 2.7 0 0 1 5.2.9c0 1.8-2.6 2.2-2.6 3.7"></path>
              <circle cx="12" cy="17.3" r="0.7" fill="currentColor" stroke="none"></circle>
            </svg>
            <span>使用引导</span>
          </button>
          <button class="me-pill-btn" id="profOpenSettingsBtn" type="button">
            <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
              <circle cx="12" cy="12" r="3"></circle>
              <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l-.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9c.26.6.85 1 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"></path>
            </svg>
            <span>设置</span>
          </button>
        </div>
      </header>

      <div class="biro-group-label">片源与服务</div>
      <div class="biro-list-group">
        <button class="biro-list-row" data-open-sheet="vod" type="button">
          <div class="biro-row-left">
            <span class="biro-row-icon">
              <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"><path d="M4 11a9 9 0 0 1 9 9"></path><path d="M4 4a16 16 0 0 1 16 16"></path><circle cx="5" cy="19" r="1"></circle></svg>
            </span>
            <div>
              <div class="biro-row-title">在线影视源</div>
              <div class="biro-row-sub">高清采集站、JSON 订阅导入与水印降权</div>
            </div>
          </div>
          <div class="biro-row-right">
            <i class="biro-dot ${enabledVods > 0 ? 'on' : ''}"></i>
            <span>${enabledVods} 个可用</span>
            ${SVG_CHEVRON}
          </div>
        </button>

        <button class="biro-list-row" data-open-sheet="pansou" type="button">
          <div class="biro-row-left">
            <span class="biro-row-icon">
              <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z"></path></svg>
            </span>
            <div>
              <div class="biro-row-title">网盘 4K 直链</div>
              <div class="biro-row-sub">PanSou 检索与空盘临时转存，播完自动清理</div>
            </div>
          </div>
          <div class="biro-row-right">
            <i class="biro-dot ${pansouOn ? 'on' : ''}"></i>
            <span>${pansouOn ? (pansouDrives.length ? `${pansouDrives.length} 个网盘` : '已联 PanSou') : '未配置'}</span>
            ${SVG_CHEVRON}
          </div>
        </button>

        <button class="biro-list-row" data-open-sheet="servers" type="button">
          <div class="biro-row-left">
            <span class="biro-row-icon">
              <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="4" width="20" height="16" rx="3"></rect><path d="m10 9 5 3-5 3V9Z"></path></svg>
            </span>
            <div>
              <div class="biro-row-title">${isTouchUi ? '媒体服务器' : '媒体服务器与本地库'}</div>
              <div class="biro-row-sub">${isTouchUi ? 'Emby、Jellyfin、WebDAV 与 AList' : 'Emby、Jellyfin、WebDAV、AList 与 NAS 文件夹'}</div>
            </div>
          </div>
          <div class="biro-row-right">
            <i class="biro-dot ${embyCount > 0 ? 'on' : ''}"></i>
            <span>${embyCount > 0 ? `${embyCount} 台在线` : '未添加'}</span>
            ${SVG_CHEVRON}
          </div>
        </button>

        <button class="biro-list-row" data-open-sheet="stremio" type="button">
          <div class="biro-row-left">
            <span class="biro-row-icon">
              <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2L3 7l9 5 9-5-9-5Z"></path><path d="M3 17l9 5 9-5"></path><path d="M3 12l9 5 9-5"></path></svg>
            </span>
            <div>
              <div class="biro-row-title">${isTouchUi ? '扩展源' : '扩展源与磁力'}</div>
              <div class="biro-row-sub">Stremio 4K 插件${isTouchUi ? '' : '与 PC 本地磁力流式播放'}</div>
            </div>
          </div>
          <div class="biro-row-right">
            <i class="biro-dot ${addonCount > 0 || rqbitOn ? 'on' : ''}"></i>
            <span>${addonCount > 0 ? `${addonCount} 个插件` : rqbitOn ? '磁力已启' : '未添加'}</span>
            ${SVG_CHEVRON}
          </div>
        </button>

        ${
          !isTouchUi
            ? `
        <button class="biro-list-row" data-open-sheet="packs" type="button">
          <div class="biro-row-left">
            <span class="biro-row-icon">
              <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16z"></path></svg>
            </span>
            <div>
              <div class="biro-row-title">AI 画质扩展包</div>
              <div class="biro-row-sub">桌面超分着色器、补帧与去水印模型按需下载</div>
            </div>
          </div>
          <div class="biro-row-right">
            <i class="biro-dot ${packsReady ? 'on' : ''}"></i>
            <span>${packsRightLabel}</span>
            ${SVG_CHEVRON}
          </div>
        </button>`
            : ''
        }
      </div>

      <div class="biro-group-label">观影策略</div>
      <div class="biro-list-group">
        <div class="biro-list-row biro-row-responsive">
          <div class="biro-row-left">
            <div>
              <div class="biro-row-title">片源优先顺序</div>
              <div class="biro-row-sub">控制详情页默认优先起播的通道</div>
            </div>
          </div>
          <div class="seg-row biro-policy-seg">
            ${POLICY_LABELS.map(
              ([val, lbl]) =>
                `<button class="seg-btn ${hub.priority_policy === val ? 'active' : ''}" data-hub-policy="${val}" type="button">${lbl}</button>`
            ).join('')}
          </div>
        </div>

        <div class="biro-list-row">
          <div class="biro-row-left">
            <div>
              <div class="biro-row-title">首页推荐偏好</div>
              <div class="biro-row-sub">清空已学习的口味权重重新推荐</div>
            </div>
          </div>
          <button class="hub-chip-btn" id="profResetTasteBtn" type="button">重置</button>
        </div>
      </div>
    </div>
  `;

  $('#profOpenGuideBtn', main)?.addEventListener('click', () => ctx.openOnboardingGuide?.({ sourceOnly: false }));
  $('#profOpenSettingsBtn', main)?.addEventListener('click', () => openSettingsPage('appearance'));
  $('#profResetTasteBtn', main)?.addEventListener('click', () => resetTasteProfile());

  $$('[data-hub-policy]', main).forEach((btn) => {
    btn.addEventListener('click', async () => {
      const res = await apiPost('/api/hub/policy', { priority_policy: btn.dataset.hubPolicy });
      if (res.ok && res.hub) {
        hubCache = res.hub;
        showToast(`已切换为「${btn.textContent}」`);
        renderProfilePage(ctx);
      }
    });
  });

  $$('[data-open-sheet]', main).forEach((btn) => {
    btn.addEventListener('click', () => openHubSheet(btn.dataset.openSheet, ctx));
  });
}

// ==========================================================================
// 2. Native Apple Push Sub-Page View (ZERO Ugly Bottom Drawers / Modal Sheets!)
// ==========================================================================

export function isHubSubpageOpen() {
  return Boolean(activeSheetKind);
}

export function closeHubSheet({ rerender = true } = {}) {
  if (!activeSheetKind) return;
  activeSheetKind = null;
  if (rerender && lastProfileCtx && lastProfileCtx.state.view === 'profile') {
    renderProfilePage(lastProfileCtx);
    window.scrollTo({ top: 0, behavior: 'auto' });
  }
}

function openHubSheet(kind, ctx) {
  lastProfileCtx = ctx;
  activeSheetKind = kind;
  renderHubSubpage(kind, ctx);
  window.scrollTo({ top: 0, behavior: 'auto' });
}

function renderHubSubpage(kind, ctx) {
  const { main } = ctx;
  if (!main) return;
  const backLbl = ctx.getSubpageBackLabel?.() || '我的';
  main.innerHTML = `
    <div class="profile-page-shell hub-subpage-shell view-enter" id="hubSubpageShell">
      <div class="hub-subpage-header">
        <button class="hub-back-pill" id="hubSheetCloseBtn" type="button" aria-label="返回${esc(backLbl)}">
          <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 18l-6-6 6-6"></path></svg>
          <span>${esc(backLbl)}</span>
        </button>
        <h2 class="hub-subpage-title" id="hubSheetTitle">管理</h2>
      </div>
      <div class="hub-subpage-body" id="hubSheetBody"></div>
    </div>
  `;
  $('#hubSheetCloseBtn', main)?.addEventListener('click', () => {
    if (ctx.handleSubpageBack?.()) return;
    closeHubSheet();
  });
  renderHubSheetBody(kind, ctx);
}

function renderHubSheetBody(kind, ctx) {
  const shell = $('#hubSubpageShell');
  if (!shell) return;
  const titleEl = $('#hubSheetTitle', shell);
  const body = $('#hubSheetBody', shell);
  const {
    state,
    apiGet,
    apiPost,
    showToast,
    setTopLoading,
    isWindowsDesktop,
    isMobileDevice,
    desktopIpc,
    fetchLibraryData,
    fetchPacksStatus,
    renderResourcePacksInnerHtml,
    bindResourcePackEvents,
    updatePacksSectionDom,
  } = ctx;

  const hub = getHubSnapshot();
  const refreshAll = () => {
    const winY = window.scrollY || 0;
    const mainEl = document.getElementById('mainStage');
    const mainY = mainEl ? mainEl.scrollTop : 0;
    const bodyY = body ? body.scrollTop : 0;
    if (state.view === 'profile') renderProfilePage(ctx);
    else renderHubSheetBody(kind, ctx);
    requestAnimationFrame(() => {
      if (winY > 0) window.scrollTo(0, winY);
      if (mainEl && mainY > 0) mainEl.scrollTop = mainY;
      const nextBody = $('#hubSheetBody');
      if (nextBody && bodyY > 0) nextBody.scrollTop = bodyY;
    });
  };

  if (kind === 'vod') {
    const vods = state.vodSources || [];
    const hasDemoted = (hub.watermark_demoted_vods || []).length > 0;
    titleEl.textContent = `在线影视源 (${vods.filter((v) => v.enabled).length}/${vods.length})`;
    body.innerHTML = `
      <div class="biro-list-group">
        <div class="biro-list-row">
          <div>
            <div class="biro-row-title">降权带水印采集站</div>
            <div class="biro-row-sub">自动将易插赌博水印的站点排到后面</div>
          </div>
          <label class="ios-switch sm"><input type="checkbox" id="hubDemoteWatermarkVod" ${hasDemoted ? 'checked' : ''} /><i></i></label>
        </div>
        <div class="biro-list-row">
          <div>
            <div class="biro-row-title">同步并体检全网源</div>
            <div class="biro-row-sub">补充可用站点并执行目录+流首包真实体检；详情页自动精选 8~12 条极速活跃源</div>
          </div>
          <button class="hub-chip-btn primary" id="hubSyncZyzBtn" type="button">同步体检</button>
        </div>
        <div class="biro-list-row" style="flex-wrap:wrap;gap:8px">
          <div style="flex:1 1 180px;min-width:0">
            <div class="biro-row-title">批量调度与健康筛选</div>
            <div class="biro-row-sub">可保留 30+ 源全开分级调度，或一键仅启用双检健康源</div>
          </div>
          <div style="display:flex;flex-wrap:wrap;gap:6px;align-items:center">
            <button class="hub-chip-btn primary" id="hubVodHealthyOnlyBtn" type="button">一键健康质量源</button>
            <button class="hub-chip-btn" id="hubVodProbeAllBtn" type="button">全量测速</button>
            <button class="hub-chip-btn" id="hubVodEnableAllBtn" type="button">一键全开</button>
            <button class="hub-chip-btn danger" id="hubVodDisableAllBtn" type="button">一键全关</button>
          </div>
        </div>
      </div>

      <div class="hub-sheet-section">
        <div class="hub-sheet-caption" style="display:flex;align-items:center;justify-content:space-between;gap:8px">
          <span>导入 JSON 订阅（MoonTV / LibreTV / TVBox）</span>
          <button class="hub-chip-btn" id="hubVodGuideBtn" type="button">添加引导</button>
        </div>
        <div class="form-row">
          <input class="cinema-input" id="hubVodSubUrl" placeholder="粘贴订阅 JSON 链接" />
          <button class="action-btn" id="hubImportVodSubBtn" type="button">导入</button>
        </div>
        <details class="hub-card-fold">
          <summary>粘贴原始 JSON 或添加单个接口</summary>
          <div class="hub-card-fold-body">
            <textarea class="hub-textarea" id="hubVodSubRaw" placeholder='支持 {"api_site":{...}} 或 {"sites":[...]}'></textarea>
            <div style="display:flex;justify-content:flex-end">
              <button class="action-btn outline" id="hubImportVodRawBtn" type="button">解析导入</button>
            </div>
            <div class="form-row">
              <input class="cinema-input" id="hubCustomVodName" style="flex:0 0 116px;min-width:100px" placeholder="站点名称" />
              <input class="cinema-input" id="hubCustomVodUrl" placeholder="https://.../api.php/provide/vod/" />
              <button class="action-btn outline" id="hubAddCustomVodBtn" type="button">添加</button>
            </div>
          </div>
        </details>
      </div>

      <div class="hub-sheet-section">
        <div class="hub-sheet-caption">站点开关</div>
        <div class="hub-mini-list">
          ${vods
            .map(
              (v) => `
            <div class="hub-mini-item hub-vod-item">
              <div class="hub-vod-row-top">
                <div class="hub-mini-item-main">
                  <div class="hub-mini-item-title">
                    <span>${esc(v.name)}</span>
                    ${v.ai_short?.state==='supported' ? '<span class="meta-pill">AI短剧</span>' : ''}
                    ${v.ai_short?.official_watch===true ? '<span class="meta-pill">官方入口</span>' : ''}
                  </div>
                  <div class="hub-mini-item-sub" data-source-health title="${esc(sourceHealthPresentation(v.runtime_health,v.enabled).detail)}" aria-label="${esc(sourceHealthPresentation(v.runtime_health,v.enabled).detail)}">${esc(sourceHealthPresentation(v.runtime_health,v.enabled).summary)}</div>
                </div>
                <div class="hub-mini-actions">
                  ${v.ai_short ? `<select class="cinema-input hub-mini-select" data-hub-ai-mode="${esc(v.id)}" aria-label="${esc(v.name)} AI短剧收录" ${v.readonly?'disabled':''}>
                    <option value="auto" ${v.ai_short.mode!=='off'?'selected':''}>短剧自动</option><option value="off" ${v.ai_short.mode==='off'?'selected':''}>短剧关闭</option>
                  </select>` : ''}
                  <label class="ios-switch sm"><input type="checkbox" aria-label="${esc(v.name)} 启用片源" data-hub-toggle-vod="${esc(v.id)}" ${v.enabled ? 'checked' : ''} /><i></i></label>
                </div>
              </div>
              ${v.ai_short && v.ai_short.provider_kind!=='official_catalog' && !v.readonly ? `
                <details class="hub-vod-ai-fold">
                  <summary>短剧分类映射</summary>
                  <div class="hub-vod-ai-fold-body">
                    <textarea class="hub-textarea" data-hub-ai-hints aria-label="AI短剧分类ID及名称" placeholder="分类ID=分类名称（留空自动匹配）">${esc((v.ai_short.category_hints||[]).map(h=>h.category_id+'='+h.category_name).join('\n'))}</textarea>
                    <div class="hub-vod-ai-fold-actions">
                      <button class="action-btn outline hub-btn-sm" data-hub-ai-save="${esc(v.id)}" type="button">保存映射</button>
                    </div>
                  </div>
                </details>` : ''}
            </div>`
            )
            .join('')}
        </div>
      </div>
    `;

    $('#hubVodGuideBtn', body)?.addEventListener('click', () => ctx.openOnboardingGuide?.({ sourceOnly: true, startStep: 1 }));
    $('#hubDemoteWatermarkVod', body)?.addEventListener('change', async (e) => {
      const res = await apiPost('/api/hub/vod/demote', { demote_watermarked_vod: e.target.checked });
      if (res.ok) {
        if (res.hub) hubCache = res.hub;
        if (res.sources) {state.vodSources = res.sources;ctx.invalidateCatalogForProviderChange?.();}
        showToast(e.target.checked ? '已自动降权水印站点' : '已恢复默认排序');
        refreshAll();
      }
    });

    $('#hubSyncZyzBtn', body)?.addEventListener('click', async () => {
      setTopLoading(true);
      try {
        const res = await apiPost('/api/vod/sources/sync-ziyuanzhan', {}, { timeoutMs: 25000 });
        if (res.ok) {
          if (res.sources) {state.vodSources = res.sources;ctx.invalidateCatalogForProviderChange?.();}
          const rep = res.report;
          const summary = rep
            ? `${res.added_count > 0 ? `新增 ${res.added_count} 个源 · ` : ''}实测健康 ${rep.healthy_count} 个 / 异常 ${rep.dead_count} 个`
            : (res.added_count > 0 ? `新增 ${res.added_count} 个健康源` : '已完成检测');
          showToast(summary, 3200);
          refreshAll();
        } else showToast(res.error || '同步失败');
      } finally {
        setTopLoading(false);
      }
    });

    const runVodBatch = async (action, label) => {
      setTopLoading(true);
      try {
        if (action === 'healthy_only' || action === 'probe_all') {
          showToast('正在并发检测目录与视频流首包，请稍候…', 2600);
        }
        const res = await apiPost('/api/vod/sources/batch', { action }, { timeoutMs: 25000 });
        if (res.ok && Array.isArray(res.sources)) {
          state.vodSources = res.sources;
          ctx.invalidateCatalogForProviderChange?.();
          const rep = res.report;
          if (action === 'healthy_only' && rep) {
            showToast(`已启用 ${rep.enabled_count} 个健康质量源，自动停用 ${rep.dead_count} 个异常源`, 3400);
          } else if (action === 'probe_all' && rep) {
            showToast(`全量体检完成：健康 ${rep.healthy_count} 个，异常 ${rep.dead_count} 个，已按速度重排`, 3400);
          } else {
            showToast(label);
          }
          refreshAll();
        } else {
          showToast(res?.error || '批量操作失败');
        }
      } finally {
        setTopLoading(false);
      }
    };
    $('#hubVodHealthyOnlyBtn', body)?.addEventListener('click', () => runVodBatch('healthy_only', '已启用健康质量源'));
    $('#hubVodProbeAllBtn', body)?.addEventListener('click', () => runVodBatch('probe_all', '全量测速完成'));
    $('#hubVodEnableAllBtn', body)?.addEventListener('click', () => runVodBatch('enable_all', '已开启全部片源（分级调度生效）'));
    $('#hubVodDisableAllBtn', body)?.addEventListener('click', () => runVodBatch('disable_all', '已关闭全部片源'));

    $('#hubImportVodSubBtn', body)?.addEventListener('click', async () => {
      const url = ($('#hubVodSubUrl', body)?.value || '').trim();
      if (!url) return showToast('请输入订阅链接');
      setTopLoading(true);
      try {
        const res = await apiPost('/api/hub/vod/import-sub', { url });
        if (res.ok) {
          if (res.sources) {state.vodSources = res.sources;ctx.invalidateCatalogForProviderChange?.();}
          showToast(`已新增 ${res.added_count} 个片源`);
          refreshAll();
        } else showToast(res.error || '导入失败');
      } finally {
        setTopLoading(false);
      }
    });

    $('#hubImportVodRawBtn', body)?.addEventListener('click', async () => {
      const raw_json = ($('#hubVodSubRaw', body)?.value || '').trim();
      if (!raw_json) return showToast('请粘贴 JSON 内容');
      const res = await apiPost('/api/hub/vod/import-sub', { raw_json });
      if (res.ok) {
        if (res.sources) {state.vodSources = res.sources;ctx.invalidateCatalogForProviderChange?.();}
        showToast(`已解析并新增 ${res.added_count} 个片源`);
        refreshAll();
      } else showToast(res.error || 'JSON 解析失败');
    });

    $('#hubAddCustomVodBtn', body)?.addEventListener('click', async () => {
      const name = ($('#hubCustomVodName', body)?.value || '').trim();
      const api_url = ($('#hubCustomVodUrl', body)?.value || '').trim();
      if (!name || !api_url) return showToast('请填写站点名称和地址');
      const res = await apiPost('/api/vod/sources/add', { name, api_url, ad_free: false });
      if (res.ok) {
        if (res.sources) {state.vodSources = res.sources;ctx.invalidateCatalogForProviderChange?.();}
        showToast(`已添加「${name}」`);
        refreshAll();
      } else showToast(res.error || '添加失败');
    });

    $$('[data-hub-ai-mode]',body).forEach(select=>{
      select.addEventListener('change',async()=>{
        const old=(state.vodSources||[]).find(v=>v.id===select.dataset.hubAiMode)?.ai_short?.mode||'auto';
        select.disabled=true;
        try{
          const res=await apiPost('/api/vod/sources',{id:select.dataset.hubAiMode,ai_short_mode:select.value});
          if(!res?.ok||!Array.isArray(res.sources))throw new Error(res?.error||'保存片源失败');
          state.vodSources=res.sources;ctx.invalidateCatalogForProviderChange?.();refreshAll();showToast('片源设置已保存');
        }catch(e){select.value=old;showToast(e?.message||'保存失败');}
        finally{select.disabled=false;}
      });
    });
    $$('[data-hub-ai-save]',body).forEach(btn=>{
      btn.addEventListener('click',async()=>{
        const input=btn.closest('details')?.querySelector('[data-hub-ai-hints]');
        const lines=(input?.value||'').split(/\r?\n/).map(v=>v.trim()).filter(Boolean);
        const hints=[];
        for(const row of lines){
          const at=row.indexOf('='),category_id=row.slice(0,at).trim(),category_name=row.slice(at+1).trim();
          if(at<1||!/^\d{1,10}$/.test(category_id)||!category_name)return showToast('请输入 分类ID=分类名称，每行一个');
          hints.push({category_id,category_name});
        }
        btn.disabled=true;
        try{
          const res=await apiPost('/api/vod/sources',{id:btn.dataset.hubAiSave,ai_category_hints:hints});
          if(!res?.ok||!Array.isArray(res.sources))throw new Error(res?.error||'保存片源失败');
          state.vodSources=res.sources;ctx.invalidateCatalogForProviderChange?.();refreshAll();showToast('分类映射已保存');
        }catch(e){showToast(e?.message||'保存失败');}
        finally{btn.disabled=false;}
      });
    });
    $$('[data-hub-toggle-vod]', body).forEach((chk) => {
      chk.addEventListener('change',async()=>{
        const desired=chk.checked,previous=!desired;chk.disabled=true;
        try{
          const id=chk.dataset.hubToggleVod;
          const res=await apiPost('/api/vod/sources/toggle',{id,enabled:desired});
          if(!res?.ok||!Array.isArray(res.sources))throw Error('片源设置未保存');
          state.vodSources=res.sources;
          ctx.invalidateCatalogForProviderChange?.();
          // In-place DOM update: never destroy innerHTML or reset scroll position!
          titleEl.textContent=`在线影视源 (${res.sources.filter((v)=>v.enabled).length}/${res.sources.length})`;
          const updated=res.sources.find((v)=>v.id===id);
          const row=chk.closest('.hub-vod-item');
          const subEl=row?.querySelector('[data-source-health]');
          if(updated && subEl){
            const hp=sourceHealthPresentation(updated.runtime_health,updated.enabled);
            subEl.textContent=hp.summary;
            subEl.title=hp.detail;
            subEl.setAttribute('aria-label',hp.detail);
          }
        }catch{chk.checked=previous;showToast('片源设置未保存，请重试');}
        finally{chk.disabled=false;}
      });
    });
    return;
  }

  if (kind === 'pansou') {
    const drives = hub.pansou?.drives || [];
    const needsPanSouDiag = drives.length > 0 && !hub.pansou?.enabled;
    titleEl.textContent = '网盘 4K 直链';
    body.innerHTML = `
      ${
        needsPanSouDiag
          ? `<div class="hub-sheet-section" id="hubPanSouDiagBanner" style="margin-bottom:12px;padding:12px 14px;border-radius:14px;border:1px solid rgba(255,159,10,0.42);background:rgba(255,159,10,0.12);display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap">
              <div style="min-width:0;flex:1 1 220px">
                <div style="font-size:13px;font-weight:700;color:#ffb340;margin-bottom:2px">⚠ PanSou 盘搜节点未就绪</div>
                <div style="font-size:12px;color:var(--text-secondary);line-height:1.45">已绑定网盘账号，但未启用或未配置 PanSou 盘搜节点，搜索框将无法搜到网盘资源</div>
              </div>
              <button class="action-btn" id="hubPanSouQuickFixBtn" type="button" style="flex:0 0 auto">${
                (hub.pansou?.api_url || '').trim() ? '一键启用 PanSou' : '去填写节点地址'
              }</button>
            </div>`
          : ''
      }
      <div class="biro-list-group">
        <div class="biro-list-row">
          <div>
            <div class="biro-row-title">启用 PanSou 盘搜</div>
            <div class="biro-row-sub">免囤片临时转存直连，播完自动删除</div>
          </div>
          <label class="ios-switch sm"><input type="checkbox" id="hubPanSouEnabled" ${hub.pansou?.enabled ? 'checked' : ''} /><i></i></label>
        </div>
        <div class="biro-list-row">
          <div>
            <div class="biro-row-title">停播自动清理临时文件</div>
            <div class="biro-row-sub">待清理 ${hub.pansou?.pending_temp_count ?? hub.pansou?.active_temp_count ?? 0} 项</div>
          </div>
          <div style="display:flex;align-items:center;gap:8px">
            <button class="hub-chip-btn" id="hubCleanTempBtn" type="button">立即清理</button>
            <label class="ios-switch sm"><input type="checkbox" id="hubPanSouAutoClean" ${hub.pansou?.auto_clean_temp !== false ? 'checked' : ''} /><i></i></label>
          </div>
        </div>
      </div>

      <div class="form-row">
        <input class="cinema-input" id="hubPanSouUrl" value="${esc([hub.pansou?.api_url, ...(hub.pansou?.backup_api_urls || [])].filter(Boolean).join(', '))}" placeholder="可选 PanSou 地址（留空或节点失效时自动启用内置多频道检索）" />
        <button class="action-btn" id="hubSavePanSouBtn" type="button">保存</button>
      </div>
      <div style="font-size:11.5px;color:var(--text-secondary);margin-top:6px;line-height:1.45">
        提示：若公共 PanSou 节点（如 so.252035.xyz）触发备案拦截或超时，Biro 会自动切换到内置多频道网盘检索兜底。
      </div>
      <div class="form-row" style="margin-top:8px">
        <input class="cinema-input" id="hubPanSouToken" type="password" value="" placeholder="${hub.pansou?.has_api_token ? `已配置 API Token (${esc(hub.pansou?.api_token_masked || '***')})，留空保留` : 'PanSou API Token（可选，仅 AUTH_ENABLED 节点需要）'}" />
        ${hub.pansou?.has_api_token ? '<button class="hub-chip-btn danger" id="hubClearPanSouTokenBtn" type="button">清除 Token</button>' : ''}
      </div>

      ${
        drives.length
          ? `<div class="hub-sheet-section">
              <div class="hub-sheet-caption">已绑定网盘 (${drives.length})</div>
              <div class="hub-mini-list hub-drives-list">
                ${drives
                  .map(
                    (d) => `
                  <div class="hub-mini-item">
                    <div class="hub-mini-item-main">
                      <div class="hub-mini-item-title">
                        <span>${esc(d.label)}</span>
                        <span class="meta-pill">${esc(PROVIDER_LABELS[d.provider] || d.provider)}</span>
                      </div>
                      <div class="hub-mini-item-sub">${esc(d.credential_masked || d.endpoint_url || '已授权')}</div>
                    </div>
                    <button class="hub-chip-btn danger" data-rm-drive="${esc(d.id)}" type="button">移除</button>
                  </div>`
                  )
                  .join('')}
              </div>
            </div>`
          : ''
      }

      <details class="hub-card-fold" ${drives.length === 0 ? 'open' : ''}>
        <summary>绑定空网盘账号</summary>
        <div class="hub-card-fold-body">
          <div class="hub-drive-bar">
            <select class="cinema-select" id="hubDriveProvider" style="min-width:136px">
              <option value="quark">夸克网盘（原生直连）</option>
              <option value="uc">UC 网盘（原生直连）</option>
              <option value="baidu">百度网盘（原生直连）</option>
              <option value="aliyun">阿里云盘（原生直连）</option>
              <option value="123">123 云盘（免绑直连）</option>
              <option value="115">115 网盘</option>
              <option value="tianyi">天翼云盘</option>
              <option value="xunlei">迅雷云盘</option>
              <option value="mobile">移动云盘</option>
              <option value="pikpak">PikPak</option>
              <option value="openlist">OpenList / AList</option>
            </select>
            <div class="hub-drive-links">
              <button class="hub-chip-btn primary" id="hubDriveAutoAuthBtn" type="button">一键授权登录</button>
              <a class="hub-chip-btn drive-help-link" id="hubDriveGetLink" data-drive-link="quark" href="${DRIVE_HELP.quark.url}" target="_blank" rel="noopener noreferrer">${DRIVE_HELP.quark.btn}</a>
              <button class="hub-chip-btn hidden" id="hubDriveCopyCmd" type="button">复制提取命令</button>
            </div>
          </div>
          <div class="hub-drive-hint" id="hubDriveHint">${esc(DRIVE_HELP.quark.hint)}</div>
          <input class="cinema-input hidden" id="hubDriveEndpoint" placeholder="OpenList 地址，如 http://127.0.0.1:5244" />
          <div class="form-row">
            <input class="cinema-input" id="hubDriveCred" type="password" placeholder="${esc(DRIVE_HELP.quark.placeholder)}" />
            <button class="action-btn" id="hubAddDriveBtn" type="button">绑定</button>
          </div>
        </div>
      </details>

      <details class="hub-card-fold" ${pansouTestHits.length ? 'open' : ''}>
        <summary>测试盘搜 4K 直链</summary>
        <div class="hub-card-fold-body">
          <div class="form-row">
            <input class="cinema-input" id="hubPanSouQuery" placeholder="输入片名测试，如：沙丘2" />
            <button class="action-btn outline" id="hubPanSouTestBtn" type="button">搜索</button>
          </div>
          <div style="display:flex;align-items:center;justify-content:space-between;gap:10px;font-size:12px;color:var(--text-secondary)">
            <span id="hubPanSouFilterSummary">${
              pansouFilterStats
                ? formatPanSouFilterSummary(pansouTestHits, pansouFilterStats)
                : '自动验活并剔除已取消/失效分享链接'
            }</span>
            <label style="display:inline-flex;align-items:center;gap:6px;flex-shrink:0;cursor:pointer">
              <span>自动筛选</span>
              <span class="ios-switch sm"><input type="checkbox" id="hubPanSouFilterDeadChk" ${pansouFilterDead ? 'checked' : ''} /><i></i></span>
            </label>
          </div>
          <div id="hubPanSouTestResults">${renderPanSouHitsHtml(pansouTestHits)}</div>
        </div>
      </details>
    `;

    const savePanSou = async (clearToken = false) => {
      const apiToken = ($('#hubPanSouToken', body)?.value || '').trim();
      const res = await apiPost('/api/hub/pansou/config', {
        enabled: Boolean($('#hubPanSouEnabled', body)?.checked),
        api_url: ($('#hubPanSouUrl', body)?.value || '').trim(),
        auto_clean_temp: Boolean($('#hubPanSouAutoClean', body)?.checked),
        ...(apiToken ? { api_token: apiToken } : {}),
        ...(clearToken ? { clear_api_token: true } : {}),
      });
      if (res.ok && res.hub) {
        hubCache = res.hub;
        showToast(clearToken ? '已清除 API Token' : '已保存');
        refreshAll();
      } else showToast(res.error || '保存失败');
    };
    $('#hubSavePanSouBtn', body)?.addEventListener('click', () => savePanSou(false));
    $('#hubClearPanSouTokenBtn', body)?.addEventListener('click', () => savePanSou(true));
    $('#hubPanSouEnabled', body)?.addEventListener('change', () => savePanSou(false));
    $('#hubPanSouAutoClean', body)?.addEventListener('change', () => savePanSou(false));
    $('#hubPanSouQuickFixBtn', body)?.addEventListener('click', async () => {
      const enabledChk = $('#hubPanSouEnabled', body);
      const urlInput = $('#hubPanSouUrl', body);
      if (enabledChk) enabledChk.checked = true;
      if (urlInput && !(urlInput.value || '').trim()) {
        urlInput.focus();
        urlInput.scrollIntoView({ behavior: 'smooth', block: 'center' });
        showToast('请填入 PanSou 盘搜节点地址后点击保存');
        return;
      }
      await savePanSou();
    });

    $('#hubCleanTempBtn', body)?.addEventListener('click', async () => {
      const res = await apiPost('/api/hub/pansou/cleanup', {});
      if (res.hub) hubCache = res.hub;
      showToast(`已清理 ${res.cleaned || 0} 个临时文件`);
      refreshAll();
    });

    const syncDriveHelpUi = () => {
      const prov = $('#hubDriveProvider', body)?.value || 'quark';
      lastDriveProvider = prov;
      try { localStorage.setItem('biro_drive_provider_v1', prov); } catch {}
      const meta = DRIVE_HELP[prov] || DRIVE_HELP.quark;
      const link = $('#hubDriveGetLink', body);
      const hint = $('#hubDriveHint', body);
      const cred = $('#hubDriveCred', body);
      const ep = $('#hubDriveEndpoint', body);
      const copyBtn = $('#hubDriveCopyCmd', body);
      if (link) {
        link.href = meta.url;
        link.textContent = meta.btn;
        link.dataset.driveLink = prov;
      }
      if (hint) hint.textContent = meta.hint;
      if (cred) cred.placeholder = meta.placeholder;
      if (ep) ep.classList.toggle('hidden', prov !== 'openlist');
      if (copyBtn) copyBtn.classList.toggle('hidden', !meta.snippet);
      const autoBtn = $('#hubDriveAutoAuthBtn', body);
      if (autoBtn) autoBtn.classList.toggle('hidden', prov === 'openlist');
    };
    $('#hubDriveProvider', body)?.addEventListener('change', syncDriveHelpUi);

    // Unified cross-platform Auto-Login Cookie/Token Capture (Windows/macOS WebView2 + Android WebView + iOS WKWebView)
    window.__biroCloudAuthCaptured = async (provider, credential) => {
      const prov = String(provider || '').trim().toLowerCase();
      const cred = String(credential || '').trim();
      if (!prov || !cred) return;
      const label = PROVIDER_LABELS[prov] || prov;
      const credInput = $('#hubDriveCred', body);
      const provSel = $('#hubDriveProvider', body);
      if (provSel) provSel.value = prov;
      if (credInput) credInput.value = cred;
      try {
        setTopLoading(true);
        const res = await apiPost('/api/hub/pansou/drive', {
          provider: prov,
          label,
          credential: cred,
          enabled: true,
        });
        if (res?.ok && res.hub) {
          hubCache = res.hub;
          showToast(`✓ 已自动捕获凭证并绑定「${label}」！`, 3200);
          refreshAll();
        } else {
          showToast(res?.error || `已填充 ${label} 凭证，请点击绑定`);
        }
      } catch (err) {
        showToast(err?.message || `自动绑定 ${label} 失败，请手动点击绑定`);
      } finally {
        setTopLoading(false);
      }
    };

    $('#hubDriveAutoAuthBtn', body)?.addEventListener('click', () => {
      const prov = ($('#hubDriveProvider', body)?.value || 'quark').trim().toLowerCase();
      if (prov === 'openlist') return showToast('OpenList 请直接填写地址和 Token');
      const name = PROVIDER_LABELS[prov] || prov;
      if (window.__CINEMA_DESKTOP__ === true && typeof window.ipc?.postMessage === 'function') {
        window.ipc.postMessage(JSON.stringify({ cmd: 'cloud_auth_login', provider: prov }));
        showToast(`已打开 ${name} 授权窗口，登录后将自动提取并绑定`, 3000);
        return;
      }
      if (typeof window.BiroAndroidBridge?.startCloudDriveAuth === 'function') {
        window.BiroAndroidBridge.startCloudDriveAuth(prov);
        showToast(`正在打开 ${name} 授权登录页…`, 2400);
        return;
      }
      const iosAuthFn = window.__BIRO_NATIVE__?.startCloudDriveAuth || window.BiroIosBridge?.startCloudDriveAuth;
      if (typeof iosAuthFn === 'function') {
        iosAuthFn(prov);
        showToast(`正在打开 ${name} 授权登录页…`, 2400);
        return;
      }
      showToast('当前为普通浏览器环境，请点击右侧打开网盘手动粘贴 Cookie/Token', 3200);
    });
    const driveSel = $('#hubDriveProvider', body);
    if (driveSel && DRIVE_HELP[lastDriveProvider]) {
      driveSel.value = lastDriveProvider;
    }
    syncDriveHelpUi();

    // Handle external drive portal links for ALL 11 DRIVE_HELP providers on
    // iOS/Android native WebViews and mobile browsers (where target=_blank may
    // be blocked or fail silently).
    const handleDriveHelpClick = (event) => {
      const link = event.currentTarget;
      const prov = link?.dataset?.driveLink || $('#hubDriveProvider', body)?.value || '';
      const official = Object.prototype.hasOwnProperty.call(DRIVE_HELP, prov) ? DRIVE_HELP[prov].url : '';
      const driveName = PROVIDER_LABELS[prov] || prov || '网盘';
      let url;
      try {
        const href = link.getAttribute('href');
        url = new URL(official);
        if (!event.isTrusted || href !== official || link.href !== url.href ||
            url.protocol !== 'https:' || url.username || url.password) throw new Error('invalid_drive_help_link');
      } catch {
        event.preventDefault();
        return;
      }
      if (event.type !== 'click' || event.button !== 0 ||
          event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
      if (window.__CINEMA_DESKTOP__ === true && typeof window.ipc?.postMessage === 'function') {
        event.preventDefault();
        event.stopPropagation();
        showToast(`正在默认浏览器打开 ${driveName} 登录页…`);
        openExternalLink(url.href);
        return;
      }
      const native = window.__BIRO_NATIVE__;
      const hasNativeOpen = typeof native?.openExternalUrl === 'function';
      const mobile = hasNativeOpen || navigator.userAgentData?.mobile === true ||
        /Android|iPhone|iPad|iPod|Mobile|\bVia\b/i.test(navigator.userAgent || '') ||
        (navigator.maxTouchPoints > 0 && (window.matchMedia?.('(pointer: coarse)').matches || isMobileDevice()));
      if (!mobile) return;
      event.preventDefault();
      event.stopPropagation();
      const copyOfficial = () => {
        try {
          if (typeof navigator.clipboard?.writeText !== 'function') throw new Error('clipboard_unavailable');
          Promise.resolve(navigator.clipboard.writeText(url.href)).then(
            () => showToast(`无法直接打开，已复制 ${driveName} 地址，请粘贴到浏览器`),
            () => showToast(`无法直接打开，请手动访问 ${driveName}：${url.host}`));
        } catch { showToast(`无法直接打开，请手动访问 ${driveName}：${url.host}`); }
      };
      if (hasNativeOpen) {
        showToast(`正在外部浏览器打开 ${driveName} 登录页…`);
        try {
          const accepted = native.openExternalUrl(url.href);
          if (accepted === false) copyOfficial();
          else if (accepted?.then) Promise.resolve(accepted).then(ok => { if (ok === false) copyOfficial(); }, copyOfficial);
        } catch { copyOfficial(); }
        return;
      }
      const navigation = document.createElement('a');
      try {
        navigation.href = url.href;
        navigation.target = '_self';
        navigation.rel = 'noopener noreferrer';
        navigation.referrerPolicy = 'no-referrer';
        navigation.hidden = true;
        navigation.addEventListener('click', ev => ev.stopPropagation(), { once: true });
        document.body.appendChild(navigation);
        navigation.click();
      } catch { copyOfficial(); }
      finally { navigation.remove(); }
    };
    $('#hubDriveGetLink', body)?.addEventListener('click', handleDriveHelpClick);
    $('#hubDriveGetLink', body)?.addEventListener('auxclick', handleDriveHelpClick);

    $('#hubDriveCopyCmd', body)?.addEventListener('click', async () => {
      const prov = $('#hubDriveProvider', body)?.value || 'quark';
      const snippet = DRIVE_HELP[prov]?.snippet;
      if (!snippet) return;
      try {
        await navigator.clipboard.writeText(snippet);
        showToast('已复制提取命令，去网盘按 F12 控制台粘贴回车即可');
      } catch {
        showToast('复制失败，请手动打开 F12 控制台查看 localStorage.token');
      }
    });

    const submitAddDrive = async () => {
      const provider = $('#hubDriveProvider', body)?.value || 'quark';
      const credential = ($('#hubDriveCred', body)?.value || '').trim();
      const endpoint_url = provider === 'openlist' ? ($('#hubDriveEndpoint', body)?.value || '').trim() : '';
      if (provider === 'openlist' && !endpoint_url) return showToast('请填写 OpenList 地址');
      if (!credential && provider !== 'openlist' && provider !== '123') return showToast('请先粘贴 Cookie 或 Token');
      const res = await apiPost('/api/hub/pansou/drive', {
        provider,
        label: PROVIDER_LABELS[provider] || provider,
        credential,
        endpoint_url,
        enabled: true,
      });
      if (res.ok && res.hub) {
        hubCache = res.hub;
        showToast(`已绑定 ${PROVIDER_LABELS[provider] || provider}`);
        refreshAll();
      } else showToast(res.error || '保存失败');
    };
    $('#hubAddDriveBtn', body)?.addEventListener('click', submitAddDrive);
    $('#hubDriveCred', body)?.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') submitAddDrive();
    });

    $$('[data-rm-drive]', body).forEach((btn) => {
      btn.addEventListener('click', async () => {
        const res = await apiPost('/api/hub/pansou/drive/remove', { id: btn.dataset.rmDrive });
        if (res.ok && res.hub) {
          hubCache = res.hub;
          showToast('已移除');
          refreshAll();
        }
      });
    });

    const runPanSouSearch = async () => {
      const q = ($('#hubPanSouQuery', body)?.value || '').trim();
      if (!q) return showToast('请输入片名');
      pansouFilterDead = Boolean($('#hubPanSouFilterDeadChk', body)?.checked ?? true);
      setTopLoading(true);
      try {
        const res = await apiGet(
          `/api/hub/pansou/search?q=${encodeURIComponent(q)}&filter_dead=${pansouFilterDead ? 'true' : 'false'}`,
          { timeoutMs: 28000, retries: 0 }
        );
        pansouTestHits = res.hits || [];
        pansouFilterStats = res.ok
          ? {
              total_before_filter: res.total_before_filter || pansouTestHits.length,
              filtered_dead_count: res.filtered_dead_count || 0,
            }
          : null;
        const sum = $('#hubPanSouFilterSummary', body);
        if (sum && pansouFilterStats) {
          sum.textContent = formatPanSouFilterSummary(pansouTestHits, pansouFilterStats);
        }
        const box = $('#hubPanSouTestResults', body);
        if (box) {
          box.innerHTML = renderPanSouHitsHtml(pansouTestHits);
          bindPanSouHitActions(box, ctx);
        }
        if (res.ok) {
          const msg =
            pansouFilterStats?.filtered_dead_count > 0
              ? `找到 ${pansouTestHits.length} 条有效资源（已自动过滤 ${pansouFilterStats.filtered_dead_count} 条失效链接）`
              : `找到 ${pansouTestHits.length} 条结果`;
          showToast(msg, 2800);
        } else {
          showToast(res.error || '检索失败');
        }
      } finally {
        setTopLoading(false);
      }
    };
    $('#hubPanSouTestBtn', body)?.addEventListener('click', runPanSouSearch);
    $('#hubPanSouQuery', body)?.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') runPanSouSearch();
    });
    $('#hubPanSouFilterDeadChk', body)?.addEventListener('change', (e) => {
      pansouFilterDead = Boolean(e.target.checked);
      try { localStorage.setItem('biro_pansou_filter_dead_v1', pansouFilterDead ? '1' : '0'); } catch {}
    });
    bindPanSouHitActions($('#hubPanSouTestResults', body), ctx);
    return;
  }

  if (kind === 'servers') {
    const servers = hub.emby_servers || [];
    const touchUi = document.body.classList.contains('biro-mobile') || document.body.classList.contains('biro-ipad') || isMobileDevice();
    titleEl.textContent = touchUi ? '媒体服务器' : '媒体服务器与本地库';
    body.innerHTML = `
      ${
        servers.length
          ? `<div class="hub-sheet-section">
              <div class="hub-sheet-caption">已添加 Emby / Jellyfin</div>
              <div class="hub-mini-list">
                ${servers
                  .map(
                    (srv) => `
                  <div class="hub-mini-item">
                    <div class="hub-mini-item-main">
                      <div class="hub-mini-item-title">
                        <span>${esc(srv.name)}</span>
                        <span class="meta-pill">${esc((srv.flavor || 'emby').toUpperCase())}</span>
                        ${srv.last_latency_ms ? `<span class="meta-pill ok">${srv.last_latency_ms}ms</span>` : ''}
                      </div>
                      <div class="hub-mini-item-sub">${esc(srv.base_url)}</div>
                    </div>
                    <div class="hub-mini-actions">
                      <button class="hub-chip-btn" data-probe-emby="${esc(srv.base_url)}" type="button">测速</button>
                      <button class="hub-chip-btn danger" data-rm-emby="${esc(srv.id)}" type="button">移除</button>
                    </div>
                  </div>`
                  )
                  .join('')}
              </div>
            </div>`
          : ''
      }

      <div class="hub-sheet-section">
        <div class="hub-sheet-caption">连接 Emby / Jellyfin</div>
        <div class="form-row">
          <select class="cinema-input" id="hubEmbyFlavor" style="flex:0 0 108px;min-width:100px">
            <option value="emby">Emby</option>
            <option value="jellyfin">Jellyfin</option>
          </select>
          <input class="cinema-input" id="hubEmbyName" placeholder="名称" />
        </div>
        <input class="cinema-input" id="hubEmbyUrl" placeholder="服务器地址，如 https://emby.example.com:8920" />
        <div class="form-row">
          <input class="cinema-input" id="hubEmbyUserId" placeholder="User ID（可选）" />
          <input class="cinema-input" id="hubEmbyToken" type="password" placeholder="API Key / Token" />
        </div>
        <div style="display:flex;justify-content:flex-end;gap:8px">
          <button class="action-btn outline" id="hubProbeEmbyBtn" type="button">测试</button>
          <button class="action-btn" id="hubSaveEmbyBtn" type="button">添加服务器</button>
        </div>
      </div>

      <details class="hub-card-fold">
        <summary>${touchUi ? 'WebDAV / AList / 远程媒体库' : '本地文件夹 / NAS SMB / WebDAV / AList'}</summary>
        <div class="hub-card-fold-body">
          ${
            touchUi
              ? ''
              : `<div class="form-row">
                   <input class="cinema-input" id="srcLocalPath" placeholder="D:\\Movies 或 \\\\NAS\\Video" />
                   ${isWindowsDesktop() ? '<button class="action-btn outline" id="btnPickLocalFolder" type="button">浏览</button>' : ''}
                   <button class="action-btn" id="hubScanLocalBtn" type="button">扫描</button>
                 </div>`
          }
          <div class="form-row">
            <select class="cinema-input" id="srcRemoteKind" style="flex:0 0 104px;min-width:96px">
              <option value="webdav">WebDAV</option>
              <option value="alist">AList</option>
              <option value="jellyfin">Jellyfin</option>
              <option value="emby">Emby</option>
            </select>
            <input class="cinema-input" id="srcRemoteUrl" placeholder="http://192.168.1.10:5244/dav" />
          </div>
          <div class="form-row">
            <input class="cinema-input" id="srcRemoteUser" placeholder="账号" />
            <input class="cinema-input" id="srcRemotePass" type="password" placeholder="密码 / Token" />
            <button class="action-btn outline" id="hubScanRemoteBtn" type="button">挂载</button>
          </div>
          <div class="hub-check-row">
            <label class="hub-check-label"><input type="checkbox" id="srcRemoteRecursive" checked /><span>WebDAV / AList 同时扫描子目录</span></label>
            <label class="hub-inline-field"><span>深度</span><input class="cinema-input hub-depth-input" id="srcRemoteScanDepth" type="number" min="1" max="16" value="4" /></label>
          </div>
          <p class="hub-muted">默认递归扫描最多 4 层子目录；有界分页，失败时保留已入库记录。</p>
          <div class="form-row">
            <select class="cinema-input" id="srcRemoteMountId" aria-label="选择挂载身份"><option value="">检查已有挂载／首次挂载</option><option value="__new">新建独立挂载</option></select>
            <button class="action-btn outline" id="hubRevokeMountBtn" type="button">撤销所选挂载</button>
          </div>
          <label class="hub-check-label"><input id="srcRemoteSameAccount" type="checkbox" /><span>确认重新授权仍属于所选挂载的原账号</span></label>
          <p class="hub-muted">不同服务器、账号与根目录彼此隔离。已有身份需明确选择；凭据变化请新建。旧版记录保留，重新挂载前不会冒认可播。重启后需确认原账号；无法核验账号的 AList / 匿名来源请新建。</p>
        </div>
      </details>
    `;

    $('#hubProbeEmbyBtn', body)?.addEventListener('click', async () => {
      const url = ($('#hubEmbyUrl', body)?.value || '').trim();
      if (!url) return showToast('请输入地址');
      const res = await apiPost('/api/hub/emby/probe', { url });
      showToast(res.ok ? `在线 · v${res.version} (${res.latency_ms}ms)` : res.error || '连接失败');
    });

    $('#hubSaveEmbyBtn', body)?.addEventListener('click', async () => {
      const url = ($('#hubEmbyUrl', body)?.value || '').trim();
      if (!url) return showToast('请输入服务器地址');
      const res = await apiPost('/api/hub/emby/save', {
        flavor: $('#hubEmbyFlavor', body)?.value || 'emby',
        name: ($('#hubEmbyName', body)?.value || '').trim(),
        url,
        user_id: ($('#hubEmbyUserId', body)?.value || '').trim(),
        api_key: ($('#hubEmbyToken', body)?.value || '').trim(),
        enabled: true,
      });
      if (res.ok && res.hub) {
        hubCache = res.hub;
        showToast('已添加媒体服');
        refreshAll();
      } else showToast(res.error || '保存失败');
    });

    $$('[data-probe-emby]', body).forEach((btn) => {
      btn.addEventListener('click', async () => {
        const res = await apiPost('/api/hub/emby/probe', { url: btn.dataset.probeEmby });
        showToast(res.ok ? `在线 · ${res.latency_ms}ms` : res.error || '不可达');
      });
    });

    $$('[data-rm-emby]', body).forEach((btn) => {
      btn.addEventListener('click', async () => {
        const res = await apiPost('/api/hub/emby/remove', { id: btn.dataset.rmEmby });
        if (res.ok && res.hub) {
          hubCache = res.hub;
          showToast('已移除');
          refreshAll();
        }
      });
    });

    $('#btnPickLocalFolder', body)?.addEventListener('click', () => {
      window.__setDesktopFolderTarget?.('local');
      desktopIpc('pick_folder');
    });

    $('#hubScanLocalBtn', body)?.addEventListener('click', async () => {
      const path = ($('#srcLocalPath', body)?.value || '').trim();
      if (!path) return showToast('请输入目录路径');
      const res = await apiPost('/api/sources/scan-local', { path, is_smb: path.startsWith('\\\\') });
      showToast(res.ok ? (res.partial ? `部分扫描，已入库 ${res.count} 部，保留旧记录` : `已入库 ${res.count} 部作品`) : res.error || '扫描失败');
      if (res.ok) await fetchLibraryData();
    });

    const refreshMountChoices = async (prefer = '') => {
      const select = $('#srcRemoteMountId', body);
      if (!select) return;
      const response = await apiGet('/api/sources/mounts');
      if (!select.isConnected || response?.ok !== true) return;
      const kind = $('#srcRemoteKind', body)?.value;
      const current = prefer || select.value;
      select.replaceChildren();
      const add = (value,label) => { const opt=document.createElement('option');opt.value=value;opt.textContent=label;select.appendChild(opt); };
      add('', '检查已有挂载／首次挂载');add('__new','新建独立挂载');
      (Array.isArray(response.items) ? response.items : []).filter(item=>item?.kind===kind&&typeof item.id==='string').forEach(item=>add(item.id, `${item.label || item.id} · ${item.status || '待验证'}`));
      if (Array.from(select.options).some(option=>option.value===current)) select.value=current;
    };
    $('#srcRemoteKind', body)?.addEventListener('change', ()=>{const s=$('#srcRemoteMountId',body);if(s)s.value='';void refreshMountChoices().catch(()=>{});});
    void refreshMountChoices().catch(()=>{});
    $('#hubRevokeMountBtn', body)?.addEventListener('click', async ()=>{
      const mount_id=$('#srcRemoteMountId',body)?.value || '';
      if (!mount_id || mount_id==='__new') return showToast('请先选择已有挂载');
      if (!window.confirm('撤销该挂载的当前访问权限？已入库资料、收藏和续看记录会保留。')) return;
      const res=await apiPost('/api/sources/mounts/revoke',{mount_id});
      showToast(res?.ok?'挂载已撤销，保留旧资料':res?.error || '撤销未完成');
      if(res?.ok){await refreshMountChoices(mount_id);await fetchLibraryData();}
    });
    $('#hubScanRemoteBtn', body)?.addEventListener('click', async () => {
      const kind = $('#srcRemoteKind', body)?.value;
      const base_url = ($('#srcRemoteUrl', body)?.value || '').trim();
      if (!base_url) return showToast('请输入远程地址');
      const user = ($('#srcRemoteUser', body)?.value || '').trim() || null;
      const pass = ($('#srcRemotePass', body)?.value || '').trim() || null;
      const payload =
        kind === 'jellyfin' || kind === 'emby'
          ? { kind, base_url, user_id: user, token: pass }
          : kind === 'alist'
            ? { kind, base_url, token: pass, root_path: '/' }
            : { kind, base_url, username: user, password: pass };
      const selectedMount = $('#srcRemoteMountId', body)?.value || '';
      if (selectedMount === '__new') payload.mount_new = true;
      else if (selectedMount) { payload.mount_id = selectedMount; payload.confirm_same_account = !!$('#srcRemoteSameAccount', body)?.checked; }
      if (kind === 'alist' && user) payload.account_profile = user;
      if (kind === 'webdav' || kind === 'alist') {
        payload.include_subfolders = !!$('#srcRemoteRecursive', body)?.checked;
        if (payload.include_subfolders) payload.max_depth = Math.min(16, Math.max(1, Number.parseInt($('#srcRemoteScanDepth', body)?.value || '4', 10) || 4));
      }
      const res = await apiPost('/api/sources/scan-remote', payload);
      showToast(res.ok ? (res.partial ? `部分扫描，已挂载 ${res.count} 部，保留旧记录` : `已挂载 ${res.count} 部作品`) : res.error || '连接失败');
      if (res.ok) { await refreshMountChoices(res.mount_id || ''); await fetchLibraryData(); }
      else if (res.code === 'mount_selection_required') await refreshMountChoices();
    });
    return;
  }

  if (kind === 'stremio') {
    const addons = hub.stremio_magnet?.addons || [];
    const mobile = isMobileDevice();
    const defaultPresets = [
      { name: 'MediaFusion 4K', manifest_url: 'https://mediafusion.elfhosted.com/manifest.json' },
      { name: 'Torrentio 4K', manifest_url: 'https://torrentio.strem.fun/manifest.json' },
      { name: 'Comet 4K', manifest_url: 'https://comet.elfhosted.com/manifest.json' },
    ];
    const rawPresets =
      Array.isArray(hub.stremio_magnet?.presets) && hub.stremio_magnet.presets.length
        ? hub.stremio_magnet.presets
        : defaultPresets;
    const presets = rawPresets
      .map((p) => ({
        name: String(p?.name || p?.label || '').trim(),
        manifest_url: String(p?.manifest_url || p?.url || '').trim(),
      }))
      .filter((p) => p.name && p.manifest_url);
    const normUrl = (u) => String(u || '').trim().replace(/\/+$/, '').toLowerCase();
    const installedUrls = new Set(addons.map((a) => normUrl(a.manifest_url)));
    const mfUrl = hub.stremio_magnet?.mediaflow_proxy_url || '';
    const mfPass = hub.stremio_magnet?.mediaflow_api_password || '';
    const touchUi = document.body.classList.contains('biro-mobile') || document.body.classList.contains('biro-ipad') || mobile;
    titleEl.textContent = touchUi ? '扩展源' : '扩展源与磁力';
    body.innerHTML = `
      <div class="hub-sheet-section">
        <div class="hub-sheet-caption">安装 Stremio 插件（支持 Torrentio / Comet / MediaFusion）</div>
        <div class="form-row">
          <input class="cinema-input" id="hubStremioManifest" placeholder="粘贴 manifest.json 链接" />
          <button class="action-btn" id="hubInstallStremioBtn" type="button">安装</button>
        </div>
        ${
          presets.length
            ? `<div style="display:flex;flex-wrap:wrap;gap:6px;align-items:center">
                ${presets
                  .map((p) => {
                    const added = installedUrls.has(normUrl(p.manifest_url));
                    return `<button class="hub-chip-btn" data-stremio-preset="${esc(p.manifest_url)}" data-stremio-preset-name="${esc(p.name)}" type="button"${added ? ' disabled style="opacity:0.55;cursor:default"' : ''}>${added ? `${esc(p.name)} · 已添加` : `+ ${esc(p.name)}`}</button>`;
                  })
                  .join('')}
              </div>`
            : ''
        }
        ${
          addons.length
            ? `<div class="hub-mini-list">
                ${addons
                  .map(
                    (a) => `
                  <div class="hub-mini-item">
                    <div class="hub-mini-item-main">
                      <div class="hub-mini-item-title">
                        <span>${esc(a.name)}</span>
                        ${a.has_debrid_hint ? '<span class="meta-pill ok">Debrid</span>' : ''}
                      </div>
                      <div class="hub-mini-item-sub">${esc(a.manifest_url)}</div>
                    </div>
                    <button class="hub-chip-btn danger" data-rm-stremio="${esc(a.id)}" type="button">移除</button>
                  </div>`
                  )
                  .join('')}
              </div>`
            : ''
        }
        <details class="hub-card-fold" ${mfUrl ? 'open' : ''}>
          <summary>MediaFlow Proxy 加速代理${mfUrl ? '（已配置）' : '（可选）'}</summary>
          <div class="hub-card-fold-body">
            <div class="form-row">
              <input class="cinema-input" id="hubMediaflowUrl" value="${esc(mfUrl)}" placeholder="可选：https://your-mediaflow.example.com" />
            </div>
            <div class="form-row">
              <input class="cinema-input" id="hubMediaflowPass" type="password" value="${esc(mfPass)}" placeholder="API 密码（可选）" autocomplete="off" />
              <button class="action-btn" id="hubSaveMediaflowBtn" type="button">保存</button>
            </div>
          </div>
        </details>
      </div>

      <div class="hub-sheet-section">
        <div class="hub-sheet-caption">Debrid 云端秒播加速（全端通用 · Windows / Android / iOS 均可秒播 4K 磁力）</div>
        <div class="form-row">
          <select class="cinema-select" id="hubDebridProvider" style="min-width:138px">
            <option value="" ${!(hub.stremio_magnet?.debrid_provider) ? 'selected' : ''}>未启用 Debrid</option>
            <option value="realdebrid" ${hub.stremio_magnet?.debrid_provider === 'realdebrid' ? 'selected' : ''}>Real-Debrid</option>
            <option value="alldebrid" ${hub.stremio_magnet?.debrid_provider === 'alldebrid' ? 'selected' : ''}>AllDebrid</option>
            <option value="torbox" ${hub.stremio_magnet?.debrid_provider === 'torbox' ? 'selected' : ''}>TorBox</option>
          </select>
          <input class="cinema-input" id="hubDebridKey" type="password" value="" placeholder="${hub.stremio_magnet?.has_debrid_key ? `已保存 (${esc(hub.stremio_magnet?.debrid_api_key_masked || '***')})，留空保留` : '粘贴 Debrid API Token'}" autocomplete="off" />
          <button class="action-btn" id="hubSaveDebridBtn" type="button">保存</button>
        </div>
      </div>

      ${
        touchUi
          ? ''
          : `<div class="hub-sheet-section">
        <div class="hub-sheet-caption">PC 本地磁力边下边播（rqbit · ${hub.stremio_magnet?.rqbit_binary_installed ? '引擎已安装' : '未安装引擎'}）</div>
        <div class="biro-list-group">
          <div class="biro-list-row">
            <div>
              <div class="biro-row-title">启用本地 rqbit 桥接</div>
              <div class="biro-row-sub">${hub.stremio_magnet?.rqbit_binary_installed ? '已检测到本机 rqbit 程序，播放磁力自动唤醒' : '本机尚未安装 rqbit.exe，点击右侧一键安装'}</div>
            </div>
            <div style="display:flex;align-items:center;gap:8px">
              ${hub.stremio_magnet?.rqbit_binary_installed ? '' : '<button class="hub-chip-btn primary" id="hubInstallRqbitBtn" type="button">一键安装引擎</button>'}
              <label class="ios-switch sm"><input type="checkbox" id="hubRqbitEnabled" ${hub.stremio_magnet?.rqbit_enabled ? 'checked' : ''} /><i></i></label>
            </div>
          </div>
          <div class="biro-list-row">
            <div>
              <div class="biro-row-title">停播自动删种</div>
              <div class="biro-row-sub">活跃 ${hub.stremio_magnet?.active_torrents ?? hub.stremio_magnet?.active_torrent_count ?? 0} 个</div>
            </div>
            <div style="display:flex;align-items:center;gap:8px">
              <button class="hub-chip-btn" id="hubCleanRqbitBtn" type="button">清理</button>
              <label class="ios-switch sm"><input type="checkbox" id="hubRqbitAutoDel" ${hub.stremio_magnet?.auto_delete_on_stop !== false ? 'checked' : ''} /><i></i></label>
            </div>
          </div>
        </div>
        <div class="form-row">
          <input class="cinema-input" id="hubRqbitUrl" value="${esc(hub.stremio_magnet?.rqbit_url || 'http://127.0.0.1:3030')}" />
          <button class="action-btn outline" id="hubProbeRqbitBtn" type="button">探测</button>
          <button class="action-btn" id="hubSaveRqbitBtn" type="button">保存</button>
        </div>
      </div>`
      }
    `;

    const installStremioManifest = async (manifest_url, fallbackName = '插件') => {
      if (!manifest_url) return showToast('请粘贴 manifest.json 链接');
      setTopLoading(true);
      try {
        const res = await apiPost('/api/hub/stremio/install', { manifest_url });
        if (res.ok && res.hub) {
          hubCache = res.hub;
          showToast(`已安装 ${res.addon?.name || fallbackName}`);
          refreshAll();
          return true;
        }
        showToast(res.error || '安装失败');
        return false;
      } finally {
        setTopLoading(false);
      }
    };

    $('#hubInstallStremioBtn', body)?.addEventListener('click', async () => {
      const manifest_url = ($('#hubStremioManifest', body)?.value || '').trim();
      await installStremioManifest(manifest_url);
    });

    $$('[data-stremio-preset]', body).forEach((btn) => {
      btn.addEventListener('click', async () => {
        if (btn.disabled) return;
        const manifest_url = (btn.dataset.stremioPreset || '').trim();
        const name = (btn.dataset.stremioPresetName || '插件').trim();
        btn.disabled = true;
        try {
          const ok = await installStremioManifest(manifest_url, name);
          if (!ok) btn.disabled = false;
        } catch (err) {
          btn.disabled = false;
          showToast(err?.message || '安装失败');
        }
      });
    });

    $$('[data-rm-stremio]', body).forEach((btn) => {
      btn.addEventListener('click', async () => {
        const res = await apiPost('/api/hub/stremio/remove', { id: btn.dataset.rmStremio });
        if (res.ok && res.hub) {
          hubCache = res.hub;
          showToast('已移除');
          refreshAll();
        }
      });
    });

    $('#hubSaveDebridBtn', body)?.addEventListener('click', async () => {
      const debrid_provider = ($('#hubDebridProvider', body)?.value || '').trim();
      const debrid_api_key = ($('#hubDebridKey', body)?.value || '').trim();
      const res = await apiPost('/api/hub/rqbit/debrid', {
        debrid_provider,
        ...(debrid_api_key ? { debrid_api_key } : {}),
      });
      if (res?.ok && res.hub) {
        hubCache = res.hub;
        showToast(debrid_provider ? 'Debrid 云端秒播已保存' : '已关闭 Debrid');
        refreshAll();
      } else {
        showToast(res?.error || '保存 Debrid 失败');
      }
    });

    $('#hubInstallRqbitBtn', body)?.addEventListener('click', async () => {
      setTopLoading(true);
      showToast('正在从镜像源下载安装本机 rqbit 磁力引擎…', 4000);
      try {
        const res = await apiPost('/api/hub/rqbit/install', {}, { timeoutMs: 110000 });
        if (res?.ok) {
          if (res.hub) hubCache = res.hub;
          showToast(res.message || 'rqbit 引擎安装成功！', 3400);
          refreshAll();
        } else {
          showToast(res?.error || '自动安装 rqbit 失败，请检查网络或改用 Debrid', 4000);
        }
      } catch (err) {
        showToast(err?.message || '安装请求超时，请稍后重试', 3600);
      } finally {
        setTopLoading(false);
      }
    });

    $('#hubProbeRqbitBtn', body)?.addEventListener('click', async () => {
      const u = ($('#hubRqbitUrl', body)?.value || '').trim();
      const res = await apiGet(`/api/hub/rqbit/probe?url=${encodeURIComponent(u)}`);
      showToast(res.online ? `本地 rqbit 在线 (${res.latency_ms}ms)` : res.hint || '未检测到本地 rqbit', 3200);
    });

    const saveRq = async () => {
      const payload = {
        rqbit_enabled: Boolean($('#hubRqbitEnabled', body)?.checked),
        rqbit_url: ($('#hubRqbitUrl', body)?.value || 'http://127.0.0.1:3030').trim(),
        allow_mobile_p2p: false,
        auto_delete_on_stop: Boolean($('#hubRqbitAutoDel', body)?.checked),
        mediaflow_proxy_url: ($('#hubMediaflowUrl', body)?.value || '').trim(),
        mediaflow_api_password: ($('#hubMediaflowPass', body)?.value || '').trim(),
      };
      let res = await apiPost('/api/hub/stremio/config', payload);
      if (!res?.ok && !res?.hub) {
        res = await apiPost('/api/hub/rqbit/config', payload);
      }
      if (res?.ok && res.hub) {
        hubCache = res.hub;
        showToast('已保存');
        refreshAll();
      } else {
        showToast(res?.error || '保存失败');
      }
    };
    $('#hubSaveRqbitBtn', body)?.addEventListener('click', saveRq);
    $('#hubSaveMediaflowBtn', body)?.addEventListener('click', saveRq);
    $('#hubRqbitEnabled', body)?.addEventListener('change', saveRq);
    $('#hubRqbitAutoDel', body)?.addEventListener('change', saveRq);

    $('#hubCleanRqbitBtn', body)?.addEventListener('click', async () => {
      const res = await apiPost('/api/hub/rqbit/cleanup', {});
      if (res.hub) hubCache = res.hub;
      showToast(`已清理 ${res.cleaned || 0} 个临时任务`);
      refreshAll();
    });
    return;
  }

  if (kind === 'packs') {
    titleEl.textContent = 'AI 画质扩展包';
    body.innerHTML = `<div id="resourcePacksHost">${renderResourcePacksInnerHtml()}</div>`;
    const host = $('#resourcePacksHost', body);
    bindResourcePackEvents(host);
    // Always re-sync live pack status on re-entry so completed/extracting jobs never stay
    // frozen on a stale in-memory snapshot after pollTimer was cleared on navigation away.
    fetchPacksStatus({ silent: true }).then(() => updatePacksSectionDom());
  }
}

function formatPanSouFilterSummary(hits, stats) {
  const list = Array.isArray(hits) ? hits : [];
  const alive = list.filter((h) => h && h.verified_alive).length;
  const unverified = Math.max(0, list.length - alive);
  const dead = Number(stats?.filtered_dead_count || 0);
  const parts = [];
  if (alive > 0) parts.push(`已验活 ${alive} 条`);
  if (unverified > 0) parts.push(`待核验 ${unverified} 条`);
  if (!parts.length) parts.push('暂无有效资源');
  if (dead > 0) parts.push(`已自动剔除 ${dead} 条失效分享`);
  return parts.join(' · ');
}

function renderPanSouHitsHtml(hits) {
  if (!hits || !hits.length) {
    return `<div style="font-size:12px;color:var(--text-tertiary)">暂无有效结果（失效链接已自动过滤）</div>`;
  }
  return `
    <div class="hub-mini-list">
      ${hits
        .slice(0, 12)
        .map(
          (h, i) => `
        <div class="hub-mini-item">
          <div class="hub-mini-item-main">
            <div class="hub-mini-item-title">
              <span>${esc(h.display_title || h.title)}</span>
              ${h.rating ? `<span class="meta-pill gold">★ ${Number(h.rating).toFixed(1)}</span>` : ''}
              ${h.verified_alive ? '<span class="meta-pill ok">已验活</span>' : '<span class="meta-pill">待核验</span>'}
              <span class="meta-pill">${esc(h.quality_tag || '4K')}</span>
              ${h.resource_badge ? `<span class="meta-pill">${esc(h.resource_badge)}</span>` : ''}
              <span class="meta-pill">${esc(PROVIDER_LABELS[h.provider] || h.provider)}</span>
            </div>
            <div class="hub-mini-item-sub">${h.passcode ? `码 ${esc(h.passcode)} · ` : ''}${esc(h.overview || h.share_url)}</div>
          </div>
          <div class="hub-mini-actions">
            ${h.can_direct_play ? `<button class="hub-chip-btn primary" data-pansou-play="${i}" type="button">播放</button>` : ''}
            <button class="hub-chip-btn" data-pansou-copy="${i}" type="button">复制</button>
          </div>
        </div>`
        )
        .join('')}
    </div>`;
}

function bindPanSouHitActions(container, ctx, hitsOverride = null, mediaItem = null) {
  if (!container) return;
  const list = hitsOverride || pansouTestHits;
  $$('[data-pansou-copy]', container).forEach((btn) => {
    btn.addEventListener('click', () => {
      const h = list[Number(btn.dataset.pansouCopy)];
      if (!h) return;
      const text = h.passcode ? `${h.share_url} 提取码: ${h.passcode}` : h.share_url;
      navigator.clipboard?.writeText(text).catch(() => {});
      ctx.showToast('已复制分享链接');
    });
  });
  $$('[data-pansou-play]', container).forEach((btn) => {
    btn.addEventListener('click', async () => {
      const h = list[Number(btn.dataset.pansouPlay)];
      if (!h) return;
      const origText = btn.textContent;
      btn.disabled = true;
      btn.textContent = '解析中…';
      ctx.showToast('正在临时转存并获取播放直链…', 3500);
      try {
        const res = await ctx.apiPost('/api/hub/pansou/resolve', {
          provider: h.provider,
          share_url: h.share_url,
          passcode: h.passcode || '',
          title: h.title || mediaItem?.title || '',
        });
        if (res.ok && (res.proxy_url || res.stream_url)) {
          closeHubSheet();
          await fetchHubState(ctx.apiGet);
          const rm = res.resolved_meta || null;
          const provName = PROVIDER_LABELS[h.provider] || h.provider;
          const baseItem = mediaItem ? { ...mediaItem } : {
            id: rm?.matched_card_id || `pansou:${h.share_url}`,
            kind: rm?.kind || 'movie',
            title: rm?.title || h.display_title || res.file_name || h.title || '网盘直连',
            poster_url: rm?.poster_url || null,
            backdrop_url: rm?.backdrop_url || rm?.poster_url || null,
            rating: rm?.rating ?? null,
            year: rm?.year || null,
            genres: rm?.genres || [],
            overview: rm?.overview || '',
          };
          baseItem.rawName = res.file_name || h.title || baseItem.rawName || '';
          baseItem.episodeLabel = rm?.episode_label || baseItem.episodeLabel || '';
          baseItem.sourceLabel = rm?.source_label || provName;
          baseItem.qualityTag = rm?.quality_tag || (res.hls_resolution ? res.hls_resolution.toUpperCase() : h.quality_tag) || '4K';
          baseItem.specBadges = Array.isArray(rm?.spec_badges) && rm.spec_badges.length ? rm.spec_badges : [provName, baseItem.qualityTag].filter(Boolean);
          baseItem.matchedCardId = rm?.matched_card_id || baseItem.matchedCardId || (mediaItem?.id || null);
          baseItem.hubReplay = {
            kind: 'pansou',
            provider: h.provider,
            share_url: h.share_url,
            passcode: h.passcode || '',
            title: h.title || res.file_name || baseItem.title || '',
          };
          ctx.launchDirectStream({
            item: baseItem,
            resolvedMeta: rm,
            streamUrl: res.proxy_url || res.stream_url,
            rawProxyUrl: res.raw_proxy_url || res.proxy_url || res.stream_url,
            isHls: Boolean(res.is_hls),
            sourceKind: 'pansou',
            label: `${provName} · ${baseItem.qualityTag}`,
            quality: baseItem.qualityTag,
          });
        } else {
          const errMsg = String(res.error || '直链解析失败');
          ctx.showToast(errMsg, 3800);
          if (/已失效|已被取消|未找到可播放视频|不存在|提取码错误/.test(errMsg)) {
            btn.closest('.hub-mini-item')?.remove();
          }
        }
      } catch (e) {
        ctx.showToast(`直链解析失败：${e.message}`);
      } finally {
        btn.disabled = false;
        btn.textContent = origText;
      }
    });
  });
}

// ==========================================================================
// 3. Detail Page 4K Direct-Play Strip
// ==========================================================================

export function renderDetailHubPanel(ctx) {
  const { container, detail, pansouHits = [], magnetHits = [], isMobileDevice, apiPost, showToast, launchDirectStream, openProfilePage } = ctx;
  if (!container) return;
  if (!pansouHits.length && !magnetHits.length) {
    container.innerHTML = '';
    return;
  }

  const mobile = isMobileDevice();
  container.innerHTML = `
    <section class="detail-hub-panel">
      <div class="detail-hub-head">
        <span class="search-section-title">高画质直连</span>
        <button class="hub-chip-btn" id="detailManageHubBtn" type="button">管理片源</button>
      </div>
      <div class="detail-hub-list" id="detailHubHitList">
        ${pansouHits
          .slice(0, 6)
          .map(
            (h, i) => `
          <div class="detail-hub-hit">
            <div class="hub-mini-item-main">
              <div class="hub-mini-item-title">
                <span>${esc(h.display_title || h.title)}</span>
                <span class="meta-pill ok">${esc(h.quality_tag)}</span>
                ${h.resource_badge ? `<span class="meta-pill">${esc(h.resource_badge)}</span>` : ''}
              </div>
              <div class="hub-mini-item-sub">${esc(PROVIDER_LABELS[h.provider] || h.provider)}${h.passcode ? ` · 码 ${esc(h.passcode)}` : ''}</div>
            </div>
            <div class="hub-mini-actions">
              ${h.can_direct_play ? `<button class="hub-chip-btn primary" data-pansou-play="${i}" type="button">直连</button>` : ''}
              <button class="hub-chip-btn" data-pansou-copy="${i}" type="button">复制</button>
            </div>
          </div>`
          )
          .join('')}
        ${magnetHits
          .slice(0, 4)
          .map(
            (m, i) => `
          <div class="detail-hub-hit">
            <div class="hub-mini-item-main">
              <div class="hub-mini-item-title">
                <span>${esc(m.label)}</span>
                <span class="meta-pill ok">${esc(m.quality)}</span>
              </div>
              <div class="hub-mini-item-sub">${mobile ? '移动端已关闭 P2P' : 'PC 本地边下边播'}</div>
            </div>
            <button class="hub-chip-btn ${mobile ? '' : 'primary'}" data-magnet-play="${i}" ${mobile ? 'disabled style="opacity:0.45"' : ''} type="button">播放</button>
          </div>`
          )
          .join('')}
      </div>
    </section>
  `;

  $('#detailManageHubBtn', container)?.addEventListener('click', () => openProfilePage());
  bindPanSouHitActions($('#detailHubHitList', container), ctx, pansouHits, detail?.item);

  $$('[data-magnet-play]', container).forEach((btn) => {
    btn.addEventListener('click', async () => {
      const m = magnetHits[Number(btn.dataset.magnetPlay)];
      if (!m?.magnet) return;
      showToast('正在缓冲磁力首片…', 3200);
      const res = await apiPost('/api/hub/rqbit/stream', { magnet: m.magnet });
      if (res.ok && (res.proxy_url || res.stream_url)) {
        await fetchHubState(ctx.apiGet);
        const rm = res.resolved_meta || null;
        const baseItem = detail?.item ? { ...detail.item } : {
          id: rm?.matched_card_id || `magnet:${m.magnet}`,
          kind: rm?.kind || 'movie',
          title: rm?.title || m.label || '磁力 4K',
          poster_url: rm?.poster_url || null,
          backdrop_url: rm?.backdrop_url || rm?.poster_url || null,
          rating: rm?.rating ?? null,
          year: rm?.year || null,
          genres: rm?.genres || [],
          overview: rm?.overview || '',
        };
        baseItem.rawName = res.file_name || m.label || baseItem.rawName || '';
        baseItem.episodeLabel = rm?.episode_label || baseItem.episodeLabel || '';
        baseItem.sourceLabel = rm?.source_label || '磁力';
        baseItem.qualityTag = rm?.quality_tag || m.quality || '4K';
        baseItem.specBadges = Array.isArray(rm?.spec_badges) && rm.spec_badges.length ? rm.spec_badges : ['磁力', baseItem.qualityTag].filter(Boolean);
        baseItem.matchedCardId = rm?.matched_card_id || baseItem.matchedCardId || (detail?.item?.id || null);
        baseItem.hubReplay = {
          kind: 'magnet',
          magnet: m.magnet,
          label: m.label || '',
          quality: baseItem.qualityTag,
        };
        launchDirectStream({
          item: baseItem,
          resolvedMeta: rm,
          streamUrl: res.proxy_url || res.stream_url,
          sourceKind: 'magnet',
          label: m.label,
          quality: baseItem.qualityTag,
        });
      } else showToast(res.error || '请先启动本地 rqbit 服务');
    });
  });
}

// ==========================================================================
// 4. Clean Apple / Infuse Settings Page ("设置")
// ==========================================================================

function getPlatformDefaultDeviceName() {
  const nat = window.__BIRO_NATIVE__;
  if (nat?.platform === 'ipados' || nat?.isIpad) return 'Biro iPad';
  if (nat?.platform === 'ios') return 'Biro iPhone';
  if (nat?.platform === 'android') return nat?.isTablet ? 'Biro Android 平板' : 'Biro Android';
  if (document.body?.classList?.contains('biro-ipad')) return 'Biro iPad';
  if (document.body?.classList?.contains('biro-mobile')) return 'Biro 移动端';
  return 'Biro 桌面端';
}

function resolveDisplayDeviceName(raw) {
  const trimmed = String(raw || '').trim();
  const isTouch =
    Boolean(window.__BIRO_NATIVE__?.platform) ||
    document.body?.classList?.contains('biro-mobile') ||
    document.body?.classList?.contains('biro-ipad');
  if (!trimmed || (isTouch && (trimmed === 'Biro 桌面端' || trimmed === 'Biro 影院'))) {
    return getPlatformDefaultDeviceName();
  }
  return trimmed;
}

export function renderRevampedSettingsPage(ctx) {
  const {
    main,
    state,
    SR_LABELS,
    INTERP_LABELS,
    LUT_LABELS,
    updateSettings,
    syncAllGliders,
    syncSlidingGlider,
    apiGet,
    apiPost,
    showToast,
    formatMb,
    isWindowsDesktop,
    desktopIpc,
    danmaku,
    refreshDiscoverCatalog,
    fetchLibraryData,
    openProfilePage,
  } = ctx;

  const tabMap = {
    general: 'appearance',
    appearance: 'appearance',
    playback: 'playback',
    danmaku: 'playback',
    sources: 'playback',
    purify: 'playback',
    sync: 'system',
    storage: 'system',
    system: 'system',
  };
  const activeTab = tabMap[state.settingsTab] || 'appearance';
  state.settingsTab = activeTab;
  const activeMeta = REVAMPED_SETTINGS_TABS.find((t) => t.id === activeTab) || REVAMPED_SETTINGS_TABS[0];
  const isTouchUi = document.body.classList.contains('biro-mobile') || document.body.classList.contains('biro-ipad');

  const renderPanelHtml = (tab) => {
    const s = state.settings;

    if (tab === 'appearance') {
      return `
        <div class="settings-group">
          <div class="setting-row">
            <div class="setting-row-label">外观主题</div>
            <div class="seg-row" data-glider-group style="width:168px">
              <button class="seg-btn ${s.theme === 'dark' ? 'active' : ''}" data-set-theme="dark">深色</button>
              <button class="seg-btn ${s.theme === 'light' ? 'active' : ''}" data-set-theme="light">浅色</button>
            </div>
          </div>
          <div class="setting-row col">
            <div class="setting-row-label">本机名称</div>
            <div class="form-row">
              <input class="cinema-input" id="setDeviceName" value="${esc(resolveDisplayDeviceName(s.deviceName))}" placeholder="例如：客厅影院" />
              <button class="action-btn" id="saveDeviceNameBtn" type="button">保存</button>
            </div>
          </div>
          <details class="settings-fold">
            <summary>视觉与动态效果</summary>
            <div class="settings-fold-body">
              ${
                !isTouchUi
                  ? `<div style="display:flex;align-items:center;justify-content:space-between;gap:10px">
                      <div>
                        <div class="setting-row-label">卡片高光动效</div>
                        <div class="setting-row-desc">悬停海报时呈现细腻光泽</div>
                      </div>
                      <label class="ios-switch sm"><input type="checkbox" data-set-bool="hoverSheen" ${s.hoverSheen ? 'checked' : ''} /><i></i></label>
                    </div>`
                  : ''
              }
              <div style="display:flex;align-items:center;justify-content:space-between;gap:10px">
                <div>
                  <div class="setting-row-label">减弱动态效果</div>
                  ${!isTouchUi ? '<div class="setting-row-desc">降低动画幅度与轮播耗电</div>' : ''}
                </div>
                <label class="ios-switch sm"><input type="checkbox" data-set-bool="reducedMotion" ${s.reducedMotion ? 'checked' : ''} /><i></i></label>
              </div>
            </div>
          </details>
        </div>
      `;
    }

    if (tab === 'playback') {
      const dmPct = Math.round((s.danmakuOpacity ?? 0.8) * 100);
      const mobileLutMap = {
        none: '原色',
        cinema_vivid: '臻彩',
        anime_clear: '动漫',
        night_warm: '暖光',
      };
      const isIpadUi = document.body.classList.contains('biro-ipad');
      const curMobileSr =
        !s.defaultSuperRes || s.defaultSuperRes === 'off'
          ? 'off'
          : s.defaultSuperRes === 'fsr_easu' || s.defaultSuperRes === 'cas_light'
            ? 'fsr_easu'
            : isIpadUi
              ? 'anime4k_medium'
              : 'fsr_easu';
      const pcSrOptions = [
        ['off', '关闭'],
        ['fsr_easu', '轻量通用'],
        ['art_cnn_c4_f32', '实拍影院'],
        ['anime4k_large', '动漫专线'],
        ['span_onnx', '旗舰 AI'],
      ];
      const curPcSr =
        !s.defaultSuperRes || s.defaultSuperRes === 'off'
          ? 'off'
          : s.defaultSuperRes === 'fsr_easu' || s.defaultSuperRes === 'cas_light'
            ? 'fsr_easu'
            : ['anime4k_small', 'anime4k_medium', 'anime4k_large'].includes(s.defaultSuperRes)
              ? 'anime4k_large'
              : ['real_esrgan_onnx', 'span_onnx', 'animejanai_onnx'].includes(s.defaultSuperRes)
                ? 'span_onnx'
                : 'art_cnn_c4_f32';
      return `
        <div class="settings-group">
          ${
            isTouchUi
              ? `
          <div class="setting-row col">
            <div class="setting-row-label">默认画质超分</div>
            <div class="seg-row wrap">
              <button class="seg-btn ${curMobileSr === 'off' ? 'active' : ''}" data-set-field="defaultSuperRes" data-val="off">关闭</button>
              <button class="seg-btn ${curMobileSr === 'fsr_easu' ? 'active' : ''}" data-set-field="defaultSuperRes" data-val="fsr_easu">FSR</button>
              ${isIpadUi ? `<button class="seg-btn ${curMobileSr === 'anime4k_medium' ? 'active' : ''}" data-set-field="defaultSuperRes" data-val="anime4k_medium">影院超分</button>` : ''}
            </div>
          </div>
          <div class="setting-row col">
            <div class="setting-row-label">默认色彩风格</div>
            <div class="seg-row wrap">
              ${Object.entries(mobileLutMap)
                .map(([val, lbl]) => `<button class="seg-btn ${s.defaultLut === val ? 'active' : ''}" data-set-field="defaultLut" data-val="${val}">${lbl}</button>`)
                .join('')}
            </div>
          </div>`
              : `
          <div class="setting-row col">
            <div class="setting-row-label">默认 AI 超分</div>
            <div class="seg-row wrap">
              ${pcSrOptions
                .map(([val, lbl]) => `<button class="seg-btn ${curPcSr === val ? 'active' : ''}" data-set-field="defaultSuperRes" data-val="${val}">${lbl}</button>`)
                .join('')}
            </div>
          </div>
          <div class="setting-row col">
            <div class="setting-row-label">默认运动补帧</div>
            <div class="seg-row wrap">
              ${Object.entries(INTERP_LABELS)
                .filter(([val]) => val !== 'rife_lite_half_scale')
                .map(([val, lbl]) => `<button class="seg-btn ${s.defaultInterp === val ? 'active' : ''}" data-set-field="defaultInterp" data-val="${val}">${lbl}</button>`)
                .join('')}
            </div>
          </div>
          <div class="setting-row col">
            <div class="setting-row-label">默认色彩风格</div>
            <div class="seg-row wrap">
              ${Object.entries(LUT_LABELS)
                .map(([val, lbl]) => `<button class="seg-btn ${s.defaultLut === val ? 'active' : ''}" data-set-field="defaultLut" data-val="${val}">${lbl}</button>`)
                .join('')}
            </div>
          </div>`
          }
        </div>

        <div class="settings-group" style="margin-top:12px">
          <div class="setting-row">
            <div class="setting-row-label">自动跳过片头</div>
            <label class="ios-switch"><input type="checkbox" data-set-bool="autoSkipIntro" ${s.autoSkipIntro ? 'checked' : ''} /><i></i></label>
          </div>
          <div class="setting-row">
            <div class="setting-row-label">自动连播下一集</div>
            <label class="ios-switch"><input type="checkbox" data-set-bool="autoPlayNext" ${s.autoPlayNext ? 'checked' : ''} /><i></i></label>
          </div>
          <div class="setting-row">
            <div class="setting-row-label">记住观看进度</div>
            <label class="ios-switch"><input type="checkbox" data-set-bool="rememberProgress" ${s.rememberProgress ? 'checked' : ''} /><i></i></label>
          </div>
          <div class="setting-row">
            <div class="setting-row-label">默认开启弹幕</div>
            <label class="ios-switch"><input type="checkbox" data-set-bool="danmakuEnabled" ${s.danmakuEnabled ? 'checked' : ''} /><i></i></label>
          </div>
        </div>

        <div class="settings-group" style="margin-top:12px">
          <div class="setting-row">
            <div>
              <div class="setting-row-label">过滤枪版与低清源</div>
              <div class="setting-row-desc">自动跳过 TC、TS、预告与解说</div>
            </div>
            <label class="ios-switch"><input type="checkbox" data-set-bool="filterLowQuality" ${s.filterLowQuality ? 'checked' : ''} /><i></i></label>
          </div>
          <div class="setting-row">
            <div>
              <div class="setting-row-label">剔除插播广告切片</div>
              <div class="setting-row-desc">播放 M3U8 时无感跳过插播广告</div>
            </div>
            <label class="ios-switch"><input type="checkbox" data-set-bool="scrubM3u8Ads" ${s.scrubM3u8Ads ? 'checked' : ''} /><i></i></label>
          </div>
          <div class="setting-row">
            <div>
              <div class="setting-row-label">宽银幕黑边硬字净化</div>
              <div class="setting-row-desc">净化黑边跑马灯并保护底部对白字幕</div>
            </div>
            <label class="ios-switch"><input type="checkbox" data-set-bool="cleanLetterboxAds" ${s.cleanLetterboxAds !== false ? 'checked' : ''} /><i></i></label>
          </div>
          <details class="settings-fold">
            <summary>更多弹幕样式${isTouchUi ? '' : '与桌面进阶渲染'}</summary>
            <div class="settings-fold-body">
              <div style="display:flex;justify-content:space-between;font-size:13px">
                <span>弹幕透明度</span>
                <span id="setDmOpacityLbl" style="color:var(--text-secondary)">${dmPct}%</span>
              </div>
              <input class="cinema-range" id="setDmOpacityRange" type="range" min="0.2" max="1" step="0.05" value="${s.danmakuOpacity ?? 0.8}" />
              <div style="display:flex;align-items:center;justify-content:space-between;gap:10px">
                <span style="font-size:13px">字号</span>
                <div class="seg-row" style="width:162px">
                  ${[[15, '小'], [18, '中'], [22, '大']]
                    .map(([sz, lbl]) => `<button class="seg-btn ${(s.danmakuFontSize || 18) === sz ? 'active' : ''}" data-set-dm-size="${sz}">${lbl}</button>`)
                    .join('')}
                </div>
              </div>
              <div style="display:flex;align-items:center;justify-content:space-between;gap:10px">
                <span style="font-size:13px">区域</span>
                <div class="seg-row" style="width:196px">
                  ${[[0.25, '顶部'], [0.4, '半屏'], [0.78, '全屏']]
                    .map(([ar, lbl]) => `<button class="seg-btn ${Math.abs((s.danmakuArea || 0.4) - ar) < 0.05 ? 'active' : ''}" data-set-dm-area="${ar}">${lbl}</button>`)
                    .join('')}
                </div>
              </div>
              ${
                !isTouchUi
                  ? `
              <div style="display:flex;align-items:center;justify-content:space-between;gap:10px">
                <span style="font-size:13px">实时性能面板 (OSD)</span>
                <label class="ios-switch sm"><input type="checkbox" data-set-bool="showGeekOsd" ${s.showGeekOsd ? 'checked' : ''} /><i></i></label>
              </div>
              <div style="display:flex;align-items:center;justify-content:space-between;gap:10px">
                <span style="font-size:13px">桌面原生 libplacebo 管线</span>
                <label class="ios-switch sm"><input type="checkbox" id="setStage2Chk" ${s.stage2Libplacebo ? 'checked' : ''} /><i></i></label>
              </div>
              <div class="form-row">
                <input class="cinema-input" id="setAiPackDir" value="${esc(s.aiPackDir || '')}" placeholder="自定义 AI 模型目录（可选）" />
                ${isWindowsDesktop() ? '<button class="action-btn outline" id="btnPickAiPackFolder" type="button">浏览</button>' : ''}
                <button class="action-btn outline" id="saveStage2Btn" type="button">应用</button>
              </div>
              <div class="storage-inline-note">
                <span>留空则跟随统一扩展包目录；如需整体迁移数据与扩展包，请前往</span>
                <button class="storage-link-btn" id="btnGoStoragePaths" type="button">存储与关于</button>
              </div>`
                  : ''
              }
            </div>
          </details>
        </div>
      `;
    }

    const c = state.libraryData.cache;
    const policy = state.libraryData.cache_policy || {
      quota_mb: 500,
      auto_clear_enabled: false,
      auto_clear_interval_days: 7,
      last_auto_clear_ms: 0,
    };
    const used = c?.total_bytes || 0;
    const quota = c?.quota_bytes || (policy.quota_mb || 500) * 1024 * 1024;
    const quotaMb = Math.round(quota / (1024 * 1024));
    const pct = Math.min(100, quota > 0 ? (used / quota) * 100 : 0);
    const hw = state.hardware;
    const updaterState = getUpdaterState();
    const autoClearOn = Boolean(policy.auto_clear_enabled);
    const intervalDays = Number(policy.auto_clear_interval_days) || 7;
    const intervalLabelMap = { 1: '每天', 3: '每 3 天', 7: '每 7 天', 30: '每 30 天' };
    const sp = cachedStoragePaths;
    const spCfg = sp?.config || {};
    const spSizes = sp?.sizes || {};
    const effectiveRoot = sp?.active_data_root || '';
    const rootInputVal = spCfg.data_root || effectiveRoot;
    const storageSizeBadge = sp
      ? `扩展包 ${formatMb(Number(spSizes.packs_bytes || 0))} · 缓存 ${formatMb(Number(spSizes.cache_bytes ?? used ?? 0))} · 磁力 ${formatMb(Number(spSizes.torrent_bytes || 0))}`
      : '读取中…';

    if (!isTouchUi && cachedStoragePaths === null && !storagePathsFetching && !storagePathsFetchedOnce) {
      storagePathsFetching = true;
      storagePathsFetchedOnce = true;
      fetchStoragePaths(apiGet)
        .then((res) => {
          if (res && $('#settingsShell', main) && state.settingsTab === 'system') {
            renderRevampedSettingsPage(ctx);
          }
        })
        .finally(() => {
          storagePathsFetching = false;
        });
    }

    const storagePathsHtml = isTouchUi
      ? ''
      : `
        <div class="setting-row col" id="storagePathsSettingRow">
          <div class="storage-row-head">
            <div class="setting-row-label">数据与插件保存路径</div>
            <div class="storage-size-pills">${esc(storageSizeBadge)}</div>
          </div>
          <div class="setting-row-desc storage-path-readout" title="${esc(effectiveRoot || '正在读取当前数据目录…')}">
            <span>${effectiveRoot ? esc(effectiveRoot) : '正在读取当前数据目录…'}</span>
            ${
              sp?.restart_required_for_db
                ? '<span class="storage-restart-note">（数据库新路径将在下次启动生效，缓存与扩展包已即时切换）</span>'
                : ''
            }
          </div>
          <div class="form-row storage-form-row">
            <input class="cinema-input" id="setStorageDataRoot" value="${esc(rootInputVal)}" placeholder="${esc(sp?.default_data_root || '输入数据与插件保存目录路径')}" />
            <button class="action-btn outline" id="btnBrowseStorageRoot" type="button">浏览</button>
            <button class="action-btn" id="btnApplyStorageRoot" type="button">保存</button>
            <button class="action-btn outline" id="btnOpenStorageRoot" type="button">打开</button>
          </div>
          <div class="storage-actions-row">
            <span class="storage-sub-label">切换时自动复制迁移已有插件与缓存</span>
            <label class="ios-switch sm"><input type="checkbox" id="setStorageMigrateChk" checked /><i></i></label>
          </div>
          <details class="settings-fold storage-sub-fold" id="storageSubPathsFold" ${storageSubPathsOpen ? 'open' : ''}>
            <summary>分项自定义路径（扩展包 / 海报缓存 / 磁力缓存）</summary>
            <div class="settings-fold-body">
              <div class="storage-sub-group">
                <label class="storage-sub-label" for="setStoragePacksDir">扩展包/插件目录</label>
                <div class="form-row storage-form-row">
                  <input class="cinema-input" id="setStoragePacksDir" value="${esc(spCfg.packs_dir || '')}" placeholder="${esc(sp?.packs_dir || '默认跟随总目录')}" />
                  <button class="action-btn outline" id="btnBrowseStoragePacks" data-browse-storage="packs" type="button">浏览</button>
                  <button class="action-btn outline" id="btnOpenStoragePacks" data-open-storage="packs" type="button">打开</button>
                </div>
              </div>
              <div class="storage-sub-group">
                <label class="storage-sub-label" for="setStorageCacheDir">海报与封面缓存</label>
                <div class="form-row storage-form-row">
                  <input class="cinema-input" id="setStorageCacheDir" value="${esc(spCfg.cache_dir || '')}" placeholder="${esc(sp?.cache_dir || '默认跟随总目录')}" />
                  <button class="action-btn outline" id="btnBrowseStorageCache" data-browse-storage="cache" type="button">浏览</button>
                  <button class="action-btn outline" id="btnOpenStorageCache" data-open-storage="cache" type="button">打开</button>
                </div>
              </div>
              <div class="storage-sub-group">
                <label class="storage-sub-label" for="setStorageTorrentDir">磁力临时缓存</label>
                <div class="form-row storage-form-row">
                  <input class="cinema-input" id="setStorageTorrentDir" value="${esc(spCfg.torrent_dir || '')}" placeholder="${esc(sp?.torrent_dir || '默认跟随总目录')}" />
                  <button class="action-btn outline" id="btnBrowseStorageTorrent" data-browse-storage="torrent" type="button">浏览</button>
                  <button class="action-btn outline" id="btnOpenStorageTorrent" data-open-storage="torrent" type="button">打开</button>
                </div>
              </div>
              <div class="storage-actions-row storage-sub-actions">
                <button class="action-btn" id="btnSaveStorageSubPaths" type="button">保存分项路径</button>
                <button class="action-btn outline" id="btnResetStoragePaths" type="button">恢复默认路径</button>
              </div>
            </div>
          </details>
        </div>`;

    return `
      <div class="settings-group">
        <div class="setting-row col">
          <div style="display:flex;justify-content:space-between;align-items:baseline">
            <div>
              <div class="setting-row-label">海报缓存 · ${formatMb(used)} / ${formatMb(quota)}</div>
              ${!isTouchUi ? '<div class="setting-row-desc">超过上限自动按旧到新清理</div>' : ''}
            </div>
            <span style="font-size:12px;color:var(--text-tertiary)">${c?.entry_count ?? 0} 张</span>
          </div>
          <div class="cache-bar"><span style="width:${pct.toFixed(1)}%"></span></div>
          <div style="display:flex;align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap">
            <div class="seg-row" style="max-width:240px">
              ${[256, 500, 1024]
                .map((mb) => `<button class="seg-btn ${quotaMb === mb ? 'active' : ''}" data-cache-quota="${mb}">${mb} MB</button>`)
                .join('')}
            </div>
            <button class="action-btn outline" id="btnClearCache" type="button">清空缓存</button>
          </div>
        </div>
        <div class="setting-row ${autoClearOn ? 'col' : ''}">
          <div style="display:flex;align-items:center;justify-content:space-between;gap:12px;width:100%">
            <div>
              <div class="setting-row-label">定时清理缓存</div>
              ${
                !isTouchUi
                  ? `<div class="setting-row-desc">${autoClearOn ? `已开启 · ${intervalLabelMap[intervalDays] || `每 ${intervalDays} 天`}自动清空全部缓存` : '开启后按设定周期自动清空所有海报与封面缓存'}</div>`
                  : ''
              }
            </div>
            <label class="ios-switch sm"><input type="checkbox" id="setAutoClearCacheChk" ${autoClearOn ? 'checked' : ''} /><i></i></label>
          </div>
          ${
            autoClearOn
              ? `<div class="seg-row" style="max-width:300px;margin-top:4px">
                  ${[
                    [1, '每天'],
                    [3, '3 天'],
                    [7, '7 天'],
                    [30, '30 天'],
                  ]
                    .map(
                      ([d, lbl]) =>
                        `<button class="seg-btn ${intervalDays === d ? 'active' : ''}" data-cache-interval="${d}" type="button">${lbl}</button>`
                    )
                    .join('')}
                </div>`
              : ''
          }
        </div>
        ${storagePathsHtml}
        <div class="setting-row">
          <div>
            <div class="setting-row-label">本地永久存档（更新 / 清缓存永不丢失）</div>
            <div class="setting-row-desc">已保护 ${(state.continueWatching || []).length} 条观影历史 · ${(state.favorites || []).length} 部收藏（写入 cinema.db）</div>
          </div>
          <div style="display:flex;gap:8px;flex-wrap:wrap">
            <button class="action-btn outline" id="btnExportBackup" type="button">导出备份</button>
            <button class="action-btn outline" id="btnImportBackup" type="button">导入恢复</button>
            <input type="file" id="inputImportBackup" accept="application/json,.json" style="display:none" />
          </div>
        </div>
        ${ctx.parallelMigrationMarkup?.() || ''}
        <details class="settings-fold">
          <summary>免费 WebDAV 多端同步与局域网发现</summary>
          <div class="settings-fold-body">
            <input class="cinema-input" id="syncWebdavUrl" value="${esc(state.syncConfig?.webdav_url || '')}" placeholder="WebDAV 目录地址（如坚果云 / Alist / NAS）" />
            <div class="form-row">
              <input class="cinema-input" id="syncUser" value="${esc(state.syncConfig?.username || '')}" placeholder="账号" />
              <input class="cinema-input" id="syncPass" type="password" value="${esc(state.syncConfig?.password || '')}" placeholder="应用密码" />
            </div>
            <div class="form-row">
              <input class="cinema-input" id="syncCompanionUrl" value="${esc(state.syncConfig?.companion_url || '')}" placeholder="伴侣服务地址（可选）" />
              <button class="action-btn" id="btnRunSync" type="button">同步</button>
              <button class="action-btn outline" id="btnScanCastSettings" type="button">扫描电视</button>
            </div>
            <div style="display:flex;align-items:center;justify-content:space-between;margin-top:4px">
              <div class="setting-row-desc" style="margin:0">启动时自动静默同步并合并最新进度</div>
              <label class="ios-switch sm"><input type="checkbox" id="syncAutoChk" ${state.syncConfig?.auto_sync ? 'checked' : ''} /><i></i></label>
            </div>
            ${state.settingsStatusMsg ? `<div style="font-size:12px;color:var(--text-secondary)">${esc(state.settingsStatusMsg)}</div>` : ''}
          </div>
        </details>
      </div>

      <div class="settings-group-title" style="margin-top:16px">软件更新</div>
      <div class="settings-group" id="biroUpdaterCard" data-updater-sig="${esc(getUpdaterCardSig(updaterState))}">
        ${renderUpdaterCardInnerHtml(updaterState)}
      </div>

      <div class="settings-group" style="margin-top:14px">
        ${
          !isTouchUi
            ? `<div class="setting-row">
                 <div class="setting-row-label">图形处理器</div>
                 <span style="font-size:12.5px;color:var(--text-secondary)">${esc(state.aiStatus?.ai?.gpu_name || hw?.gpu_name || '自动适配')}</span>
               </div>`
            : ''
        }
        <div class="setting-row">
          <div class="setting-row-label">版本</div>
          <div id="biroAboutVersionMeta">${renderAboutVersionHtml(updaterState)}</div>
        </div>
      </div>
    `;
  };

  const bindPanelEvents = (root) => {
    ctx.mountParallelMigration?.(root);
    $$('[data-set-theme]', root).forEach((btn) => {
      btn.addEventListener('click', async () => {
        const row = btn.closest('.seg-row');
        if (row) {
          $$('[data-set-theme]', row).forEach((b) => b.classList.toggle('active', b === btn));
          syncSlidingGlider(row);
        }
        await updateSettings({ theme: btn.dataset.setTheme });
        if (row) requestAnimationFrame(() => syncSlidingGlider(row));
      });
    });

    $$('[data-set-bool]', root).forEach((input) => {
      input.addEventListener('change', async () => {
        const key = input.dataset.setBool;
        await updateSettings({ [key]: input.checked });
        if (key === 'filterLowQuality') refreshDiscoverCatalog(true);
      });
    });

    $$('[data-set-field]', root).forEach((btn) => {
      btn.addEventListener('click', async () => {
        const field = btn.dataset.setField;
        const row = btn.closest('.seg-row');
        await updateSettings({ [field]: btn.dataset.val });
        if (row) {
          $$(`[data-set-field="${field}"]`, row).forEach((b) => b.classList.toggle('active', b === btn));
          if (row.hasAttribute('data-glider-group')) syncSlidingGlider(row);
        }
      });
    });

    $('#saveDeviceNameBtn', root)?.addEventListener('click', async () => {
      await updateSettings({ deviceName: $('#setDeviceName', root)?.value.trim() || getPlatformDefaultDeviceName() });
    });

    const dmRange = $('#setDmOpacityRange', root);
    if (dmRange) {
      dmRange.addEventListener('input', () => {
        const val = Number(dmRange.value);
        const lbl = $('#setDmOpacityLbl', root);
        if (lbl) lbl.textContent = `${Math.round(val * 100)}%`;
        danmaku?.configure({ opacity: val });
      });
      dmRange.addEventListener('change', () => updateSettings({ danmakuOpacity: Number(dmRange.value) }, true));
    }

    $$('[data-set-dm-size]', root).forEach((btn) => {
      btn.addEventListener('click', async () => {
        await updateSettings({ danmakuFontSize: Number(btn.dataset.setDmSize) });
        renderRevampedSettingsPage(ctx);
      });
    });

    $$('[data-set-dm-area]', root).forEach((btn) => {
      btn.addEventListener('click', async () => {
        await updateSettings({ danmakuArea: Number(btn.dataset.setDmArea) });
        renderRevampedSettingsPage(ctx);
      });
    });

    $('#btnPickAiPackFolder', root)?.addEventListener('click', () => {
      window.__setDesktopFolderTarget?.('ai_pack');
      desktopIpc('pick_folder');
    });

    $('#btnExportBackup', root)?.addEventListener('click', async () => {
      try {
        const res = await apiGet('/api/user-state/export');
        if (!res?.ok || !res.backup) return showToast(res?.error || '导出备份失败');
        const blob = new Blob([JSON.stringify(res.backup, null, 2)], { type: 'application/json' });
        const url = URL.createObjectURL(blob);
        const a = document.createElement('a');
        a.href = url;
        a.download = `biro-backup-${new Date().toISOString().slice(0, 10)}.json`;
        document.body.appendChild(a);
        a.click();
        a.remove();
        URL.revokeObjectURL(url);
        showToast('已导出本地备份文件');
      } catch (e) {
        showToast(`导出失败：${e.message}`);
      }
    });

    $('#btnImportBackup', root)?.addEventListener('click', () => {
      $('#inputImportBackup', root)?.click();
    });

    $('#inputImportBackup', root)?.addEventListener('change', async (ev) => {
      const file = ev.target?.files?.[0];
      if (!file) return;
      try {
        const parsed = JSON.parse(await file.text());
        const res = await apiPost('/api/user-state/import', { backup: parsed });
        if (!res?.ok) return showToast(res?.error || '导入恢复失败');
        if (res.state) {
          await ctx.refreshFavorites();
          state.continueWatching = res.state.continueWatching || [];
          try {
            localStorage.setItem('cinema_cw_v2', JSON.stringify(state.continueWatching));
          } catch {}
        }
        if (res.settings && typeof res.settings === 'object') {
          state.settings = { ...state.settings, ...res.settings };
          try {
            localStorage.setItem('cinema_settings_v3', JSON.stringify(state.settings));
          } catch {}
        }
        renderRevampedSettingsPage(ctx);
        showToast(`恢复成功：${state.continueWatching.length} 条历史 · ${state.favorites.length} 部收藏`);
      } catch (e) {
        showToast(`导入失败：${e.message}`);
      } finally {
        ev.target.value = '';
      }
    });

    $('#syncAutoChk', root)?.addEventListener('change', async (ev) => {
      const nextCfg = {
        webdav_url: $('#syncWebdavUrl', root)?.value.trim() || state.syncConfig?.webdav_url || '',
        username: $('#syncUser', root)?.value.trim() || '',
        password: $('#syncPass', root)?.value.trim() || '',
        companion_url: $('#syncCompanionUrl', root)?.value.trim() || '',
        auto_sync: Boolean(ev.target.checked),
      };
      state.syncConfig = nextCfg;
      try {
        await apiPost('/api/sync/config', nextCfg);
        showToast(nextCfg.auto_sync ? '已开启启动时自动同步' : '已关闭自动同步');
      } catch {
        showToast('保存同步设置失败');
      }
    });

    $('#saveStage2Btn', root)?.addEventListener('click', async () => {
      const stage2 = Boolean($('#setStage2Chk', root)?.checked);
      const packDir = ($('#setAiPackDir', root)?.value || '').trim();
      await updateSettings({ stage2Libplacebo: stage2, aiPackDir: packDir }, true);
      const res = await apiPost('/api/player/stage', { stage2, pack_dir: packDir || null }).catch(() => ({ ok: true }));
      showToast(res.ok ? '已生效' : res.error || '保存失败');
    });

    $('#btnGoStoragePaths', root)?.addEventListener('click', () => {
      state.settingsTab = 'system';
      ctx.saveUiPrefs?.({ settingsTab: 'system' });
      renderRevampedSettingsPage(ctx);
    });

    $('#storageSubPathsFold', root)?.addEventListener('toggle', (e) => {
      storageSubPathsOpen = Boolean(e.currentTarget?.open);
    });

    const pickStorageFolder = async (inputEl, title, btnEl) => {
      if (!inputEl) return;
      if (btnEl) btnEl.disabled = true;
      try {
        const res = await apiPost('/api/storage/pick-folder', { title });
        const picked = (res?.path || res?.dir || '').trim();
        if (res?.ok && picked) {
          inputEl.value = picked;
          inputEl.focus();
        } else if (res?.cancelled) {
          // Cancelled by user
        } else if (res?.error) {
          showToast(res.error);
        } else if (!res?.ok) {
          showToast('当前环境不支持弹窗选择，请直接输入目录路径');
        }
      } catch {
        showToast('当前环境不支持弹窗选择，请直接输入目录路径');
      } finally {
        if (btnEl) btnEl.disabled = false;
      }
    };

    const openStorageFolder = async (target, btnEl) => {
      if (btnEl) btnEl.disabled = true;
      try {
        const res = await apiPost('/api/storage/open-folder', { target });
        if (res?.ok) {
          showToast('已打开目录');
        } else {
          showToast(res?.error || '无法打开该目录');
        }
      } catch {
        showToast('无法打开该目录');
      } finally {
        if (btnEl) btnEl.disabled = false;
      }
    };

    const saveStoragePaths = async (payload, btnEl, successFallback) => {
      const prevText = btnEl?.textContent || '';
      if (btnEl) {
        btnEl.disabled = true;
        btnEl.textContent = '保存中…';
      }
      ctx.setTopLoading?.(true);
      try {
        const res = await apiPost('/api/storage/paths', payload);
        if (res?.ok) {
          cachedStoragePaths = res.active_data_root ? res : (await fetchStoragePaths(apiGet)) || cachedStoragePaths;
          const msg =
            res.message ||
            (res.restart_required_for_db
              ? '已保存新路径（数据库新路径将在下次启动生效）'
              : successFallback);
          showToast(msg, 3200);
          fetchLibraryData?.().catch?.(() => {});
          ctx.fetchPacksStatus?.({ silent: true })?.catch?.(() => {});
          renderRevampedSettingsPage(ctx);
        } else {
          showToast(res?.error || '保存路径失败');
        }
      } catch {
        showToast('保存路径失败，请检查路径权限');
      } finally {
        ctx.setTopLoading?.(false);
        if (btnEl && btnEl.isConnected) {
          btnEl.disabled = false;
          btnEl.textContent = prevText;
        }
      }
    };

    $('#btnBrowseStorageRoot', root)?.addEventListener('click', (e) => {
      pickStorageFolder($('#setStorageDataRoot', root), '选择 Biro 数据与插件保存目录', e.currentTarget);
    });

    $('#btnOpenStorageRoot', root)?.addEventListener('click', (e) => {
      openStorageFolder('root', e.currentTarget);
    });

    $('#btnApplyStorageRoot', root)?.addEventListener('click', (e) => {
      const data_root = ($('#setStorageDataRoot', root)?.value || '').trim();
      const migrate = Boolean($('#setStorageMigrateChk', root)?.checked);
      saveStoragePaths({ data_root, migrate }, e.currentTarget, '数据与插件保存路径已更新');
    });

    const subBrowseMeta = {
      packs: { input: '#setStoragePacksDir', title: '选择 Biro 扩展包与插件目录' },
      cache: { input: '#setStorageCacheDir', title: '选择 Biro 海报与封面缓存目录' },
      torrent: { input: '#setStorageTorrentDir', title: '选择 Biro 磁力临时缓存目录' },
    };
    $$('[data-browse-storage]', root).forEach((btn) => {
      btn.addEventListener('click', () => {
        const meta = subBrowseMeta[btn.dataset.browseStorage];
        if (meta) pickStorageFolder($(meta.input, root), meta.title, btn);
      });
    });

    $$('[data-open-storage]', root).forEach((btn) => {
      btn.addEventListener('click', () => {
        openStorageFolder(btn.dataset.openStorage, btn);
      });
    });

    $('#btnSaveStorageSubPaths', root)?.addEventListener('click', (e) => {
      storageSubPathsOpen = true;
      const payload = {
        packs_dir: ($('#setStoragePacksDir', root)?.value || '').trim(),
        cache_dir: ($('#setStorageCacheDir', root)?.value || '').trim(),
        torrent_dir: ($('#setStorageTorrentDir', root)?.value || '').trim(),
        migrate: Boolean($('#setStorageMigrateChk', root)?.checked),
      };
      saveStoragePaths(payload, e.currentTarget, '分项保存路径已更新');
    });

    $('#btnResetStoragePaths', root)?.addEventListener('click', (e) => {
      const migrate = Boolean($('#setStorageMigrateChk', root)?.checked);
      saveStoragePaths(
        { data_root: '', packs_dir: '', cache_dir: '', torrent_dir: '', reset: true, migrate },
        e.currentTarget,
        '已恢复默认保存路径'
      );
    });

    $('#btnRunSync', root)?.addEventListener('click', async () => {
      const webdav_url = ($('#syncWebdavUrl', root)?.value || '').trim();
      if (!webdav_url) return showToast('请输入 WebDAV 地址');
      const username = ($('#syncUser', root)?.value || '').trim();
      const password = ($('#syncPass', root)?.value || '').trim();
      const companion_url = ($('#syncCompanionUrl', root)?.value || '').trim();
      const auto_sync = Boolean($('#syncAutoChk', root)?.checked);
      state.syncConfig = { webdav_url, username, password, companion_url, auto_sync };
      await apiPost('/api/sync/config', state.syncConfig).catch(() => {});
      const res = await ctx.syncWebdavLibrary({
        webdav_url,
        username: username || null,
        password: password || null,
        companion_url: companion_url || null,
      }).catch((e) => ({ ok: false, error: e.message || '同步失败' }));
      state.settingsStatusMsg = res.ok
        ? `同步完成（${(state.continueWatching || []).length} 条历史 · ${(state.favorites || []).length} 部收藏）`
        : res.error || '同步失败';
      showToast(state.settingsStatusMsg);
      renderRevampedSettingsPage(ctx);
    });

    $('#btnScanCastSettings', root)?.addEventListener('click', async () => {
      const res = await apiGet('/api/cast/dlna');
      const dlna = res.dlna || [];
      const peers = res.lan_peers || [];
      state.settingsStatusMsg = dlna.length || peers.length
        ? `发现 ${dlna.length} 台 DLNA 电视、${peers.length} 台接力设备（本机 ${res.lan_ip || ''}）`
        : `未发现电视设备（本机局域网 IP：${res.lan_ip || '未知'}）`;
      showToast(state.settingsStatusMsg);
      renderRevampedSettingsPage(ctx);
    });

    $$('[data-cache-quota]', root).forEach((btn) => {
      btn.addEventListener('click', async () => {
        const mb = Number(btn.dataset.cacheQuota);
        const res = await apiPost('/api/cache/quota', { quota_mb: mb });
        if (res.ok) {
          if (res.cache) {
            state.libraryData.cache = res.cache;
            if (cachedStoragePaths?.sizes) cachedStoragePaths.sizes.cache_bytes = res.cache.total_bytes || 0;
          }
          if (res.policy) state.libraryData.cache_policy = res.policy;
          const freed = Number(res.freed_bytes || 0);
          showToast(freed > 0 ? `缓存上限已设为 ${mb} MB · 已清理 ${formatMb(freed)} 最旧缓存` : `缓存上限已设为 ${mb} MB`);
          renderRevampedSettingsPage(ctx);
        }
      });
    });

    $('#setAutoClearCacheChk', root)?.addEventListener('change', async (e) => {
      const enabled = Boolean(e.target.checked);
      const res = await apiPost('/api/cache/policy', { auto_clear_enabled: enabled });
      if (res.ok) {
        if (res.cache) state.libraryData.cache = res.cache;
        if (res.policy) state.libraryData.cache_policy = res.policy;
        showToast(enabled ? '已开启定时清理全部缓存' : '已关闭定时清理');
        renderRevampedSettingsPage(ctx);
      }
    });

    $$('[data-cache-interval]', root).forEach((btn) => {
      btn.addEventListener('click', async () => {
        const days = Number(btn.dataset.cacheInterval);
        const res = await apiPost('/api/cache/policy', { auto_clear_interval_days: days, auto_clear_enabled: true });
        if (res.ok) {
          if (res.cache) state.libraryData.cache = res.cache;
          if (res.policy) state.libraryData.cache_policy = res.policy;
          showToast(`已设为每 ${days} 天自动清理全部缓存`);
          renderRevampedSettingsPage(ctx);
        }
      });
    });

    $('#btnClearCache', root)?.addEventListener('click', async () => {
      const res = await apiPost('/api/cache/clear', {});
      if (res.ok) {
        if (res.cache) {
          state.libraryData.cache = res.cache;
          if (cachedStoragePaths?.sizes) cachedStoragePaths.sizes.cache_bytes = res.cache.total_bytes || 0;
        }
        if (res.policy) state.libraryData.cache_policy = res.policy;
        showToast('缓存已全部清空');
        renderRevampedSettingsPage(ctx);
      }
    });

    const bindUpdaterCardEvents = (cardEl) => {
      if (!cardEl) return;
      $('#btnCheckAppUpdate', cardEl)?.addEventListener('click', () => {
        checkForUpdates({ force: true, silent: false });
      });
      $('#chkAutoCheckUpdate', cardEl)?.addEventListener('change', (e) => {
        const on = Boolean(e.target.checked);
        try {
          localStorage.setItem(AUTO_CHECK_UPDATE_KEY, on ? '1' : '0');
        } catch {}
        showToast(on ? '已开启启动时自动检测更新' : '已关闭启动时自动检测更新');
      });
      $('#btnStartAppUpdate', cardEl)?.addEventListener('click', () => {
        let pref = 'auto';
        try { pref = localStorage.getItem('biro_updater_mirror_pref') || 'auto'; } catch {}
        startAppUpdateDownload(pref);
      });
      $$('[data-updater-mirror-pick]', cardEl).forEach((btn) => {
        btn.addEventListener('click', () => {
          const picked = btn.dataset.updaterMirrorPick || 'auto';
          try { localStorage.setItem('biro_updater_mirror_pref', picked); } catch {}
          $$('[data-updater-mirror-pick]', cardEl).forEach((b) => {
            b.classList.toggle('outline', b.dataset.updaterMirrorPick !== picked);
          });
          showToast(`已切换线路：${btn.textContent}`);
        });
      });
      $('#btnCancelAppUpdate', cardEl)?.addEventListener('click', () => {
        cancelAppUpdateDownload();
      });
      $('#btnInstallAppUpdate', cardEl)?.addEventListener('click', () => {
        installDownloadedUpdate();
      });
      $('#btnOpenUpdateModal', cardEl)?.addEventListener('click', () => {
        openUpdateModal();
      });
      $('#btnOpenAndroidMigration', cardEl)?.addEventListener('click', async () => {
        await ctx.openSettingsPage?.('system');
        requestAnimationFrame(()=>document.getElementById('parallelMigrationPanel')?.scrollIntoView({block:'start'}));
      });
      $$('[data-updater-open]', cardEl).forEach((btn) => {
        btn.addEventListener('click', () => {
          const url = btn.dataset.updaterOpen;
          if (url) openExternalLink(url);
        });
      });
      $$('[data-updater-copy]', cardEl).forEach((btn) => {
        btn.addEventListener('click', async () => {
          const url = btn.dataset.updaterCopy;
          const label = btn.dataset.updaterCopyLabel || '国内加速链接';
          const ok = await copyTextToClipboard(url);
          showToast(ok ? `已复制${label}` : '复制失败，请手动长按复制');
        });
      });
    };

    const updaterCard = $('#biroUpdaterCard', root);
    if (updaterCard) {
      bindUpdaterCardEvents(updaterCard);
      unsubscribeSettingsUpdater?.();
      unsubscribeSettingsUpdater = subscribeUpdater((u) => {
        if (!updaterCard.isConnected) {
          unsubscribeSettingsUpdater?.();
          unsubscribeSettingsUpdater = null;
          return;
        }
        const verMeta = $('#biroAboutVersionMeta', root);
        if (verMeta) verMeta.innerHTML = renderAboutVersionHtml(u);

        const nextSig = getUpdaterCardSig(u);
        if (updaterCard.dataset.updaterSig === nextSig && u.stage === 'downloading') {
          const fill = $('.update-progress-fill', updaterCard);
          if (fill) fill.style.width = `${Math.max(0, Math.min(100, Number(u.percent) || 0)).toFixed(1)}%`;
          const mirrorLbl = $('[data-updater-mirror-label]', updaterCard);
          if (mirrorLbl) mirrorLbl.textContent = renderUpdaterMirrorLabel(u);
          const statsLbl = $('[data-updater-stats]', updaterCard);
          if (statsLbl) statsLbl.textContent = renderUpdaterProgressText(u);
          return;
        }
        updaterCard.dataset.updaterSig = nextSig;
        updaterCard.innerHTML = renderUpdaterCardInnerHtml(u);
        bindUpdaterCardEvents(updaterCard);
      });
    } else {
      unsubscribeSettingsUpdater?.();
      unsubscribeSettingsUpdater = null;
    }
  };

  const existing = $('#settingsShell', main);
  if (existing) {
    $$('[data-set-tab]', existing).forEach((b) => b.classList.toggle('active', b.dataset.setTab === activeTab));
    const h1 = $('#settingsHeadTitle', existing);
    const desc = $('#settingsHeadDesc', existing);
    if (h1) h1.textContent = activeMeta.label;
    if (desc) desc.textContent = activeMeta.desc;
    const panel = $('#settingsTabPanel', existing);
    if (panel) {
      panel.innerHTML = renderPanelHtml(activeTab);
      bindPanelEvents(panel);
      requestAnimationFrame(() => syncAllGliders(panel, { immediate: true }));
    }
    return;
  }

  const settingsBackLbl = ctx.getSettingsBackLabel?.() || '我的';
  main.innerHTML = `
    <div class="settings-page-shell view-enter" id="settingsShell">
      <div class="hub-subpage-header settings-top-back">
        <button class="hub-back-pill" id="settingsBackProfileBtn" type="button" aria-label="返回${esc(settingsBackLbl)}">
          <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 18l-6-6 6-6"></path></svg>
          <span>${esc(settingsBackLbl)}</span>
        </button>
        <h2 class="hub-subpage-title">设置</h2>
        <button class="settings-guide-icon-btn" data-replay-onboarding-guide type="button" title="再次查看使用引导" aria-label="再次查看使用引导">
          <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"></circle><path d="M9.4 9.5a2.7 2.7 0 0 1 5.1.9c0 1.8-2.5 2.2-2.5 3.6"></path><circle cx="12" cy="17.2" r=".7" fill="currentColor" stroke="none"></circle></svg>
        </button>
      </div>
      <div class="settings-workspace">
        <aside class="settings-sidebar">
          <div class="settings-brand">设置</div>
          ${REVAMPED_SETTINGS_TABS.map(
            (t) =>
              `<button class="settings-nav-btn settings-nav-btn-v2 ${t.id === activeTab ? 'active' : ''}" data-set-tab="${t.id}">${t.icon}<span>${esc(t.label)}</span></button>`
          ).join('')}
        </aside>

        <section class="settings-main">
          <div class="settings-head">
            <div>
              <h1 id="settingsHeadTitle">${esc(activeMeta.label)}</h1>
              <p id="settingsHeadDesc">${esc(activeMeta.desc)}</p>
            </div>
            <button class="settings-guide-icon-btn" id="btnReplayOnboardingGuide" data-replay-onboarding-guide type="button" title="再次查看使用引导" aria-label="再次查看使用引导">
              <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"></circle><path d="M9.4 9.5a2.7 2.7 0 0 1 5.1.9c0 1.8-2.5 2.2-2.5 3.6"></path><circle cx="12" cy="17.2" r=".7" fill="currentColor" stroke="none"></circle></svg>
            </button>
          </div>
          <div id="settingsTabPanel">${renderPanelHtml(activeTab)}</div>
        </section>
      </div>
    </div>
  `;

  $('#settingsBackProfileBtn', main)?.addEventListener('click', () => {
    if (ctx.navigateBack?.()) return;
    openProfilePage();
  });
  $$('[data-replay-onboarding-guide]', main).forEach((btn) => {
    btn.addEventListener('click', () => {
      ctx.openOnboardingGuide?.({ sourceOnly: false, startStep: 0 });
    });
  });
  $$('[data-set-tab]', main).forEach((btn) => {
    btn.addEventListener('click', () => {
      state.settingsTab = btn.dataset.setTab;
      ctx.saveUiPrefs?.({ settingsTab: state.settingsTab });
      state.settingsStatusMsg = '';
      renderRevampedSettingsPage(ctx);
    });
  });

  const panel = $('#settingsTabPanel', main);
  if (panel) {
    bindPanelEvents(panel);
    requestAnimationFrame(() => syncAllGliders(panel, { immediate: true }));
  }
}
