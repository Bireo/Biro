import { isDesktopHost, desktopIpc as bridgeDesktopIpc, ensureHlsLoaded } from './host-bridge.js';
import { exactLocalCompatToken, nativeCompatReason, compatibilityLeaseCurrent, rawBrowserFrameReady, preflightRawBrowserFrame } from './player-purify-compat-route.js';
import { renderPlaybackEvidence, whisperPresentation, purifyExportPresentation, resetSingleOperationConsent, packDeploymentPresentation } from './player-runtime-ui.js';
import { parallelMigrationMarkup, mountParallelMigration, isImportedMigrationHistory, legacyMigrationWorkMatches, resolveLegacyMigrationResume, keepMigrationHistory } from './migration-ui.js';
import { WebGLCinemaPipeline, OWNED_MASK_LIMITS, OWNED_ROLLING_LIMITS, collectOwnedRollingMaskProof, collectOwnedDynamicFrames, pairOwnedDynamicFrames, buildOwnedDynamicMaskProof } from './player-webgl.js';
import { CinemaAudioDsp } from './player-audio.js';
import { DanmakuOverlay } from './player-danmaku.js';
import {
  SubtitleController,
  AudioTrackController,
  fetchEpisodeDanmaku,
  importDanmakuXmlFile,
  NativeMpvRemoteController,
  DlnaRemoteController,
  LanHandoffController,
  PlayerAutoPilot,
  OwnedCardRuntime,
} from './player-extras.js';
import { WebCodecsPlayer, probeWebCodecs4kSupport } from './player-webcodecs.js';
import { DecodeArbiter, buildOptimalDecodeLadder } from './decode-arbiter.js';
import { PlaybackSession } from './playback-session.js';
import { readAuthorizedHlsTimeMap } from './authorized-hls-time-map.js';
import { createPlayerLoadingUi } from './player-loading-ui.js';
import { sourceHealthPresentation, formatSourceQuality, classifyResourceEvidence } from './source-evidence-ui.js';
import { normalizeAiShortPage, mergeAiShortItems, normalizeAiShortItem, validOfficialWatchUrl } from './ai-short-drama-ui.js';
import { createSearchSuggest } from './search-suggest-ui.js';
import { getPlatformRuntime, subscribePlatformRuntime } from './platform-runtime.js';
import { exactSuperResMode, superResIntent, advancedModeState, ADVANCED_SR_KEYS, ADVANCED_INTERP_KEYS } from './player-advanced-mode-contract.js';
import {
  initMobileUi,
  syncMobileTabBarThumb,
  refreshMobilePlayerUi,
  closeMobileSheet,
  resetMobilePlayerState,
  isMobilePlayerLocked,
  isMobilePlayerUnlockGuarded,
  isMobilePopoverOpen,
  revealMobileLockOverlay,
} from './mobile-ui.js';
import { initAutoUpdater, openExternalLink } from './updater-ui.js';
import { bindCustomContextMenu as mountCustomContextMenu } from './context-menu-ui.js';
import {
  DEFAULT_SETTINGS,
  getDefaultDeviceName,
  normalizeDeviceNameForPlatform,
  SR_LABELS,
  SR_SETTINGS_OPTIONS,
  normalizeSuperResMode,
  normalizeFlagshipModel,
  normalizeWatermarkMode,
  INTERP_LABELS,
  LUT_LABELS,
  HDR_LABELS,
  AUDIO_LABELS,
  HOT_SEARCH_TAGS,
  KIND_LABELS,
  CATALOG_CONFIGS,
  AI_SHORT_CATEGORY_KEYS,
  CATALOG_REGIONS,
  CATALOG_YEARS,
  CATALOG_SORTS,
  CATALOG_SOURCE_FILTERS,
  HOME_HOT_TABS,
  SVG_PLAY,
  SVG_PAUSE,
  SVG_PLAY_LG,
  SVG_INFO,
  SVG_CHEVRON_L,
  SVG_CHEVRON_R,
} from './app-constants.js';

// Lazy-loaded heavy modules: skip synchronous startup parse for non-first-paint features.
let _hubUiMod = null;
const loadHubUi = () => (_hubUiMod ? Promise.resolve(_hubUiMod) : import('./hub-ui.js').then((m) => (_hubUiMod = m)));
const fetchHubState = (...args) => loadHubUi().then((m) => m.fetchHubState(...args));
const getCachedHubState = () => _hubUiMod?.getCachedHubState?.() ?? null;
const renderProfilePage = (...args) => (_hubUiMod ? _hubUiMod.renderProfilePage(...args) : loadHubUi().then((m) => (state.view === 'profile' ? m.renderProfilePage(...args) : undefined)));
const renderRevampedSettingsPage = (...args) => (_hubUiMod ? _hubUiMod.renderRevampedSettingsPage(...args) : loadHubUi().then((m) => (state.view === 'settings' ? m.renderRevampedSettingsPage(...args) : undefined)));
const renderDetailHubPanel = (...args) => (_hubUiMod ? _hubUiMod.renderDetailHubPanel(...args) : loadHubUi().then((m) => (state.view === 'detail' ? m.renderDetailHubPanel(...args) : undefined)));
const cleanupHubOnPlayerClose = (...args) => (_hubUiMod ? _hubUiMod.cleanupHubOnPlayerClose(...args) : Promise.resolve());
const closeHubSheet = (...args) => { _hubUiMod?.closeHubSheet?.(...args); };
const isHubSubpageOpen = () => Boolean(_hubUiMod?.isHubSubpageOpen?.());

let _onboardingMod = null;
let _onboardingInitOpts = null;
const loadOnboardingUi = () => (_onboardingMod ? Promise.resolve(_onboardingMod) : import('./onboarding-guide-ui.js').then((m) => {
  _onboardingMod = m;
  if (_onboardingInitOpts) m.initOnboardingGuide(_onboardingInitOpts);
  return m;
}));
const initOnboardingGuide = (opts) => { _onboardingInitOpts = opts; };
const openOnboardingGuide = (...args) => loadOnboardingUi().then((m) => m.openOnboardingGuide(...args));
const closeOnboardingGuide = (...args) => { _onboardingMod?.closeOnboardingGuide?.(...args); };
const isOnboardingGuideOpen = () => Boolean(_onboardingMod?.isOnboardingGuideOpen?.());
const maybeAutoStartOnboardingGuide = () => {
  if (_onboardingInitOpts?.isAlreadySeen?.()) return;
  loadOnboardingUi().then((m) => m.maybeAutoStartOnboardingGuide());
};

let _staticWebMod = null;
const loadStaticWebUi = () => (_staticWebMod ? Promise.resolve(_staticWebMod) : import('./web-static-api.js').then((m) => (_staticWebMod = m)));
const createStaticWebApi = (...args) => _staticWebMod?.createStaticWebApi?.(...args);
const rewriteStaticImageUrl = (u) => (_staticWebMod ? _staticWebMod.rewriteStaticImageUrl(u) : u);
const mountStaticWebClientDownloadButton = (...args) => loadStaticWebUi().then((m) => m.mountStaticWebClientDownloadButton(...args));

// ==================== Persistent UI Preferences (Remembers Every Toggle/Filter/Player Choice) ====================

const UI_PREFS_KEY = 'cinema_ui_prefs_v1';
const DEFAULT_UI_PREFS = {
  homeHotTab: 'hot_all',
  homeAnimeSub: 'cn',
  detailEpReverse: false,
  detailLineFilter: 'all',
  playerEpReverse: false,
  settingsTab: 'appearance',
  volume: 0.85,
  muted: false,
  playbackRate: 1.0,
  videoFitMode: 'contain',
  srStrength: 1.0,
  cleanHlsAds: false,
  watermarkMode: 'off',
  manualPresenceGate: true,
  catalogByKind: {},
};
const uiPrefs = { ...DEFAULT_UI_PREFS, ...loadLocalJson(UI_PREFS_KEY, {}) };
{
  const migratedWm = normalizeWatermarkMode(uiPrefs.watermarkMode);
  if (migratedWm !== uiPrefs.watermarkMode) {
    uiPrefs.watermarkMode = migratedWm;
    saveLocalJson(UI_PREFS_KEY, uiPrefs);
  }
}
function saveUiPrefs(patch = {}) {
  // Re-read shared storage first so the main window and the independent player window never overwrite
  // each other's preferences with a stale in-memory copy.
  Object.assign(uiPrefs, loadLocalJson(UI_PREFS_KEY, {}), patch);
  saveLocalJson(UI_PREFS_KEY, uiPrefs);
}
function persistCatalogPrefs() {
  const k = state.catalog.kind || 'all';
  const nextMap = { ...(uiPrefs.catalogByKind || {}) };
  nextMap[k] = {
    sub: state.catalog.sub,
    region: state.catalog.region,
    year: state.catalog.year,
    sort: state.catalog.sort,
    drawerOpen: Boolean(state.catalog.drawerOpen),
    ...(k === 'ai_short_drama' ? { sourceFilter: state.catalog.sourceFilter || 'all' } : {}),
  };
  saveUiPrefs({ catalogByKind: nextMap });
}

// ==================== App State ====================

const state = {
  view: 'home', // home | movie | series | anime | variety | calendar | library | search | settings | detail
  prevView: 'home',
  navStack: [],
  discover: null,
  discoverLoading:false,
  discoverError:'',
  discoverReqSeq:0,
  hardware: null,
  capabilities: null,
  vodSources: [],
  libraryData: { items: [], addons: [], sources: [], cache: null },
  settings: (() => {
    const loaded = loadLocalJson('cinema_settings_v3', { ...DEFAULT_SETTINGS });
    const normSr = normalizeSuperResMode(loaded.defaultSuperRes);
    const normFlagship = normalizeFlagshipModel(loaded.flagshipModel);
    if (normSr !== loaded.defaultSuperRes || normFlagship !== loaded.flagshipModel) {
      loaded.defaultSuperRes = normSr;
      loaded.flagshipModel = normFlagship;
      saveLocalJson('cinema_settings_v3', loaded);
    }
    return loaded;
  })(),
  favorites: loadLocalJson('cinema_fav_v2', []),
  continueWatching: loadLocalJson('cinema_cw_v2', []),
  syncConfig: { webdav_url: '', username: '', password: '', companion_url: '', auto_sync: false },
  searchHistory: loadLocalJson('cinema_search_hist_v2', []),
  introMarks: loadLocalJson('cinema_intro_marks_v1', {}),
  outroMarks: loadLocalJson('cinema_outro_marks_v1', {}),
  danmakuPrefs: loadLocalJson('cinema_dm_prefs_v1', {
    showScroll: true,
    showTop: true,
    showBottom: true,
    areaRatio: 0.4,
    opacity: 0.8,
    fontSize: 17,
    speedScale: 1.2,
    density: 0.6,
    blockWords: [],
  }),

  heroIdx: 0,
  heroTimer: null,
  homeHotTab: uiPrefs.homeHotTab || 'hot_all',
  homeAnimeSub: uiPrefs.homeAnimeSub || 'cn', // cn | jp | all
  calendarWeekday: (() => {
    const d = new Date().getDay();
    return d === 0 ? 7 : d;
  })(),

  // On-device Personalized Taste Profile + Hybrid Multi-Source Recommender
  taste: loadLocalJson('cinema_taste_v1', {
    kind_weights: {},
    sub_weights: {},
    genre_weights: {},
    region_weights: {},
    disliked_ids: [],
    disliked_titles: [],
  }),
  reco: {
    items: [],
    is_personalized: false,
    reason_tags: [],
    pool_size: 0,
    offset: 0,
    loading: false,
  },

  // Paginated Multi-Source Faceted Catalog state (all | movie | series | anime | variety)
  catalog: {
    kind: 'all',
    sub: '全部',
    region: '全部',
    year: '全部',
    sort: 'hot',
    page: 1,
    items: [],
    hasMore: false,
    loading: false,
    loadingMore: false,
    sourcesQueried: 0,
    filteredLq: 0,
    drawerOpen: false,
    reqSeq: 0,
    aiQuery: '',
    aiRemoteSearch: null,
    aiSnapshotId: null,
    aiSourceStatus: null,
    aiSourceOptions: [],
    aiAvailableRegions: null,
    aiAvailableYears: null,
    aiHasRatings: null,
    aiScanTruncated: false,
    aiNeedsRefresh: false,
    aiError: '',
    aiController: null,
    catalogController: null,
    catalogKey:null,
    catalogLoadedAt:0,
    catalogError:'',
    catalogStale:false,
    catalogSourceStatus:null,
    catalogSourceRevision:null,
    catalogRetryPage:1,
  },

  // iPhone Dynamic Island 2-Stage Search state (closed | compact | expanded | closing)
  searchPhase: 'closed',
  searchCloseTimer: null,
  searchQuery: '',
  searchResults: [],
  searchStats: null,
  searchLoading: false,
  searchTab: 'all',
  searchDebounce: null,
  searchReqSeq: 0,
  searchPanSouHits: [],
  cloudSearchState: 'idle', // 'idle' | 'loading' | 'ready' | 'timeout' | 'error'
  cloudSearchError: '',
  cloudSearchAbort: null,

  // Full-Page Settings state
  settingsTab: uiPrefs.settingsTab || 'appearance',
  settingsStatusMsg: '',
  packsData: {
    packs: [],
    mirrors: [],
    config: null,
    loading: false,
    probing: false,
    pollTimer: null,
  },

  // Full-Page Detail state (Tencent Video grouped episodes + collapsible synopsis)
  detailLoading: false,
  detailLoadingCard: null,
  detailError: '',
  activeDetail: null,
  detailSelectedLine: 0,
  detailLineFilter: uiPrefs.detailLineFilter || 'all',
  detailEpPage: 0,
  detailEpReverse: Boolean(uiPrefs.detailEpReverse),
  detailSynopsisOpen: false,

  // Active Player state
  player: {
    open: false,
    detail: null,
    streamIdx: 0,
    episodeIdx: 0,
    epPage: 0,
    epReverse: false,
    videoFitMode: normalizeVideoFitMode(uiPrefs.videoFitMode),
    enhancement: {
      super_res: 'off',
      sr_strength: 1.0,
      hdr_mode: 'auto_passthrough',
      lut: 'none',
      deband: false,
      interp: 'off',
      audio_dsp: 'native',
      split_compare_ratio: null,
      purify: {
        clean_hls_ads: Boolean(uiPrefs.cleanHlsAds),
        clean_letterbox_ads: true,
        watermark_mode: normalizeWatermarkMode(uiPrefs.watermarkMode),
        protect_bottom_subtitles: uiPrefs.manualPresenceGate !== false,
        fallback_rois: [],
      },
    },
    adCleanStats: { removed: 0, skippedSec: 0, circuitBroken: false, rawMode: false, toastedUrl: '' },
    roiDrawActive: false,
    desktopFullscreen: false,
    desktopMiniPip: false,
    desktopPinned: false,
    hls: null,
    streamLoadId: 0,
    pendingResumeSec: 0,
    resumeCleanup: null,
    previewHls: null,
    previewUrl: '',
    previewIsHls: false,
    previewAttached: false,
    previewCachesByUrl: new Map(),
    previewCacheKey: '',
    previewReqId: 0,
    previewSeekingReqId: 0,
    previewDisplayedBucket: -1,
    previewTargetSec: -1,
    previewTimer: null,
    previewSeekingSec: -1,
    purifyScanHls: null,
    purifyScanUrl: '',
    purifyScanIsHls: false,
    purifyScanKey: '',
    purifyScanAttached: false,
    purifyScanTimer: null,
    purifyScanBusy: false,
    purifyScanRunId: 0,
    purifyTimeline: { scanned: new Set(), intervals: [] },
    purifyOcrAvailable: true,
    purifyLastLiveProbeBucket: -1,
    purifyLiveProbeBusy: false,
    purifyPendingForceSeekSec: null,
    purifyReverifyBusy: false,
    purifyLastReverifyAt: 0,
    purifyReverifyMissCount: 0,
    purifyLastOcrSig: '',
    purifyLastCleanRefCanvas: null,
    purifyLastCleanLiveCanvas: null,
    purifyLastCleanLiveSec: -1,
    purifyLastCleanLiveCaptureAt: 0,
    purifyScannedUnsaved: 0,
    purifyAlphaMatte: null,
    purifyAlphaSamples: [],
    purifyAlphaSampleSigs: [],
    purifyAlphaRoi: null,
    purifyAlphaKey: '',
    purifyAlphaBusy: false,
    purifyAlphaSolvedAtCount: 0,
    purifyAlphaLastCollectAt: 0,
    nativeOsdDimensions: null,
    purifyExportStatus: null,
    purifyExportPollTimer: null,
    manualPresenceGate: true,
    activePopover: null,
    popoverIdleTimer: null,
    hudTimer: null,
    osdTimer: null,
    progressTimer: null,
    hintTimer: null,
    currentHint: null,
    rustPlan: null,
    splitRatio: 0.5,
    isDraggingSeek: false,
    isHoveringSeek: false,
    isHoveringHud: false,
    isDraggingSplit: false,
    holdTimer: null,
    isHoldingSpeed: false,
    preHoldRate: 1,
    suppressNextClick: false,
    autoSkippedIntro: false,
    failoverTried: 0,
    decodeRoute: 'auto',
    activeDecodeBackend: 'auto',
    activeDecodeReason: '等待起播检测',
    codecCaps: null,
  },
};

// ==================== Helpers ====================

const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));

let loadingCounter = 0;
function setTopLoading(on) {
  loadingCounter = Math.max(0, loadingCounter + (on ? 1 : -1));
  $('#topProgressBar')?.classList.toggle('hidden', loadingCounter === 0);
}

function loadLocalJson(key, fallback) {
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return fallback;
    const parsed = JSON.parse(raw);
    if (fallback && typeof fallback === 'object' && !Array.isArray(fallback)) {
      return { ...fallback, ...parsed };
    }
    return parsed;
  } catch {
    return fallback;
  }
}

function saveLocalJson(key, value) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // ignore storage quota errors
  }
}

function esc(s) {
  return String(s ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

function upgradeImageUrl(url, { hero = false } = {}) {
  if (!url) return '';
  let out = String(url).trim();
  // Upgrade MetaHub medium -> large for sharper HD backdrops & posters
  if (out.includes('images.metahub.space/')) {
    out = out.replace('/background/medium/', '/background/large/').replace('/poster/medium/', '/poster/large/');
  }
  // Upgrade Douban small/medium thumbnails to full-res l_ratio_poster
  if (out.includes('doubanio.com/')) {
    out = out
      .replace('/s_ratio_poster/', '/l_ratio_poster/')
      .replace('/m_ratio_poster/', '/l_ratio_poster/')
      .replace('/view/photo/s/', '/view/photo/l/');
  }
  // Upgrade Bangumi medium/common covers to large HD cover
  if (out.includes('lain.bgm.tv/pic/cover/')) {
    out = out.replace(/\/pic\/cover\/[cms]\//, '/pic/cover/l/');
  }
  return out;
}

function isStaticWebRuntime() {
  if (typeof window === 'undefined') return false;
  if (window.__BIRO_STATIC_WEB__ === true) return true;
  return /\.github\.io$/i.test(window.location?.hostname || '');
}

let staticWebApiInstance = null;
function getStaticWebApi() {
  if (!staticWebApiInstance) staticWebApiInstance = createStaticWebApi();
  return staticWebApiInstance;
}

function imgProxy(url, { hero = false, w = 440 } = {}) {
  if (!url) return '';
  if (url.startsWith('/')) {
    return isStaticWebRuntime() && url.startsWith('/api/img') ? rewriteStaticImageUrl(url) : url;
  }
  const hdUrl = upgradeImageUrl(url, { hero });
  const proxied = hero
    ? // Bypass downscaler completely: serve full-resolution original backdrop (matches Rust warm-up key)
      `/api/img?url=${encodeURIComponent(hdUrl)}&w=1920&raw=true`
    : `/api/img?url=${encodeURIComponent(hdUrl)}&w=${w}`;
  return isStaticWebRuntime() ? rewriteStaticImageUrl(proxied) : proxied;
}

function formatTime(sec) {
  if (!Number.isFinite(sec) || sec < 0) return '00:00';
  const s = Math.floor(sec);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = s % 60;
  const pad = (n) => String(n).padStart(2, '0');
  return h > 0 ? `${h}:${pad(m)}:${pad(r)}` : `${pad(m)}:${pad(r)}`;
}

function formatMb(bytes) {
  return `${(Math.max(0, bytes || 0) / (1024 * 1024)).toFixed(1)} MB`;
}

let toastTimer = null;
function showToast(msg, ms = 2300, opts = null) {
  const el = $('#globalToast');
  if (!el) return;
  if (opts?.actionLabel && typeof opts.onAction === 'function') {
    el.classList.add('has-action');
    el.innerHTML = `<span class="toast-msg">${esc(msg)}</span><button type="button" class="toast-action-btn">${esc(opts.actionLabel)}</button>`;
    const btn = el.querySelector('.toast-action-btn');
    btn?.addEventListener(
      'click',
      (ev) => {
        ev.stopPropagation();
        clearTimeout(toastTimer);
        el.classList.add('hidden');
        opts.onAction();
      },
      { once: true }
    );
  } else {
    el.classList.remove('has-action');
    el.textContent = msg;
  }
  el.classList.remove('hidden');
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => el.classList.add('hidden'), ms);
}

const PACK_DISPLAY_NAMES = {
  'native-mpv-gpu': '原生 GPU-Next 影院内核包 (~33 MB)',
  'ai-sr-rife-dml': 'AI 旗舰超分与 60 帧补帧包 (~135 MB)',
  'ffmpeg-core': '全能解码与无损转封装包 FFmpeg (~145 MB)',
  'whisper-ai-sub': 'Whisper 本地 AI 字幕包 (~563 MB)',
};

function openPacksSettingsPage() {
  if (isPlayerWindow()) {
    desktopIpc('open_packs_in_main');
    return;
  }
  const go = () => {
    openProfilePage('packs', { pushNav: true });
  };
  if (state.player.open) {
    Promise.resolve(closePlayer()).finally(go);
  } else {
    go();
  }
}

function promptRequiredPack(packId, featureLabel, customMsg = '') {
  const packName = PACK_DISPLAY_NAMES[packId] || packId;
  const msg = customMsg || `「${featureLabel}」需先下载「${packName}」才能启用`;
  showToast(msg, 5600, {
    actionLabel: '去下载',
    onAction: () => openPacksSettingsPage(),
  });
}

let gestureTimer = null;
function showGestureToast(msg, ms = 1200) {
  const el = $('#gestureToast');
  if (!el) return;
  el.textContent = msg;
  el.classList.remove('hidden');
  clearTimeout(gestureTimer);
  gestureTimer = setTimeout(() => el.classList.add('hidden'), ms);
}

async function probeServerHealth(timeoutMs = 2200) {
  if (isStaticWebRuntime()) return true;
  const ctrl = typeof AbortController === 'function' ? new AbortController() : null;
  const timer = ctrl ? setTimeout(() => ctrl.abort(), timeoutMs) : null;
  try {
    const res = await fetch('/api/health', { cache: 'no-store', signal: ctrl?.signal });
    return res.ok;
  } catch {
    return false;
  } finally {
    if (timer) clearTimeout(timer);
  }
}

async function apiGet(path, { timeoutMs = 16000, retries = 2, signal = null } = {}) {
  if (signal?.aborted) throw new DOMException('Cancelled', 'AbortError');
  if (isStaticWebRuntime() && String(path).startsWith('/api/')) {
    const result = await getStaticWebApi().get(path);
    if (signal?.aborted) throw new DOMException('Cancelled', 'AbortError');
    return result;
  }
  let lastErr = null;
  for (let attempt = 0; attempt <= retries; attempt++) {
    const ctrl = typeof AbortController === 'function' ? new AbortController() : null;
    if (signal?.aborted) throw new DOMException('Cancelled', 'AbortError');
    const parentAbort = () => ctrl?.abort();
    signal?.addEventListener('abort', parentAbort, { once: true });
    const timer = ctrl ? setTimeout(() => ctrl.abort(), timeoutMs) : null;
    try {
      const res = await fetch(path, { signal: ctrl?.signal });
      if (!res.ok) {
        const retryable = res.status === 502 || res.status === 503 || res.status === 504 || res.status === 408;
        if (retryable && attempt < retries) {
          lastErr = new Error(`HTTP ${res.status}`);
          await new Promise((r) => setTimeout(r, 380 * (attempt + 1)));
          continue;
        }
        throw new Error(`HTTP ${res.status}`);
      }
      return await res.json();
    } catch (err) {
      if (signal?.aborted) throw new DOMException('Cancelled', 'AbortError');
      const isAbort = err?.name === 'AbortError';
      lastErr = isAbort ? new Error('请求超时，服务响应过慢') : err;
      const isNetwork = isAbort || err instanceof TypeError || /Failed to fetch|NetworkError/i.test(String(err?.message || ''));
      if (isNetwork && attempt < retries) {
        await probeServerHealth(1800);
        await new Promise((r) => setTimeout(r, 360 * (attempt + 1)));
        continue;
      }
      throw lastErr;
    } finally {
      signal?.removeEventListener('abort', parentAbort);
      if (timer) clearTimeout(timer);
    }
  }
  throw lastErr || new Error('网络请求失败');
}

async function apiPost(path, body, { timeoutMs = 25000, retries = 1, signal = null } = {}) {
  if (signal?.aborted) throw new DOMException('Cancelled', 'AbortError');
  if (isStaticWebRuntime() && String(path).startsWith('/api/')) {
    const result = await getStaticWebApi().post(path, body);
    if (signal?.aborted) throw new DOMException('Cancelled', 'AbortError');
    return result;
  }
  const canRetry =
    retries > 0 &&
    (/^\/api\/play\//.test(path) ||
      /^\/api\/hub\/.*\/(resolve|stream)$/.test(path) ||
      /^\/api\/detail\//.test(path) ||
      /^\/api\/native-player\/launch$/.test(path));
  const maxAttempts = canRetry ? retries + 1 : 1;
  let lastErr = null;
  for (let attempt = 0; attempt < maxAttempts; attempt++) {
    const useTimeout = Number.isFinite(timeoutMs) && timeoutMs > 0;
    const ctrl = (useTimeout || signal) && typeof AbortController === 'function' ? new AbortController() : null;
    if (signal?.aborted) throw new DOMException('Cancelled', 'AbortError');
    const parentAbort = () => ctrl?.abort();
    signal?.addEventListener('abort', parentAbort, { once: true });
    const timer = ctrl && useTimeout ? setTimeout(() => ctrl.abort(), timeoutMs) : null;
    try {
      const res = await fetch(path, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(body),
        signal: ctrl?.signal,
      });
      if (!res.ok) {
        const retryableStatus = res.status === 502 || res.status === 503 || res.status === 504;
        if (retryableStatus && attempt + 1 < maxAttempts) {
          lastErr = new Error(`服务暂忙 (HTTP ${res.status})`);
          await new Promise((r) => setTimeout(r, 260));
          continue;
        }
        throw new Error(`HTTP ${res.status}`);
      }
      return await res.json();
    } catch (err) {
      if (signal?.aborted) throw new DOMException('Cancelled', 'AbortError');
      if (err?.name === 'AbortError') {
        lastErr = new Error('通道响应超时');
        break;
      }
      const isNet = err instanceof TypeError || /Failed to fetch|NetworkError/i.test(String(err?.message || ''));
      if (isNet && attempt + 1 < maxAttempts) {
        lastErr = new Error('通道连接中断');
        await new Promise((r) => setTimeout(r, 260));
        continue;
      }
      lastErr = isNet ? new Error('通道连接超时或中断') : err;
      break;
    } finally {
      signal?.removeEventListener('abort', parentAbort);
      if (timer) clearTimeout(timer);
    }
  }
  throw lastErr || new Error('通道请求失败');
}

function syncBodyModalLock() {
  const searchOpen = state.searchPhase === 'compact' || state.searchPhase === 'expanded';
  const onboardingOpen = isOnboardingGuideOpen();
  const anyOpen =
    searchOpen ||
    onboardingOpen ||
    ['#playerOverlay', '#castOverlay', '#sourcesModal', '#aiPacksModal'].some((id) => {
      const el = $(id);
      return el && !el.classList.contains('hidden');
    });
  document.documentElement.classList.toggle('modal-open', anyOpen);
  document.body.classList.toggle('modal-open', anyOpen);
  document.body.classList.toggle('onboarding-open', onboardingOpen);
  document.body.classList.toggle('search-island-open', searchOpen);
  syncNativeShellState();
}

function setPosterCoverState(img, state) {
  const frame=img.closest?.('.poster-frame[data-cover-state]');
  if(!frame||frame.dataset.coverState===state)return;
  frame.dataset.coverState=state;
  frame.setAttribute('aria-busy',String(state==='loading'));
  const status=frame.querySelector('[data-cover-status]');
  if(status)status.textContent=state==='failed'?'封面暂不可用':state==='missing'?'暂无封面':state==='loading'?'封面加载中':'';
}
const readyImageTransitionRestores=new Set();
let readyImageRestoreRaf=0;
function restoreImageTransitionsSoon(img){
  readyImageTransitionRestores.add(img);
  if(readyImageRestoreRaf)return;
  readyImageRestoreRaf=requestAnimationFrame(()=>{
    readyImageRestoreRaf=0;
    for(const image of readyImageTransitionRestores){if(image.isConnected) image.style.transition='';}
    readyImageTransitionRestores.clear();
  });
}
function hydrateImages(root = document) {
  $$('img.poster-img, img.hero-backdrop', root).forEach((img) => {
    const markLoaded = (instant = false) => {
      if (img.naturalWidth > 0) {
        const src=img.getAttribute('src')||'';
        if(img.dataset.biroReadySrc===src&&img.classList.contains('loaded')&&img.style.display!=='none')return;
        img.dataset.biroReadySrc=src;
        img.style.display = '';
        setPosterCoverState(img,'ready');
        if (instant) {
          img.style.transition = 'none';
          img.classList.add('loaded');
          restoreImageTransitionsSoon(img);
        } else {
          img.classList.add('loaded');
        }
      }
    };
    const markFailed=()=>{
      delete img.dataset.biroReadySrc;img.classList.remove('loaded');
      if (img.dataset.fallbackSrc && img.getAttribute('src') !== img.dataset.fallbackSrc && !img.dataset.fallbackTried) {
        img.dataset.fallbackTried = '1';
        setPosterCoverState(img,'loading');
        img.style.display='';img.src = img.dataset.fallbackSrc;
        return;
      }
      if (img.dataset.cwCoverId && typeof rehealBrokenCwCover === 'function') {
        rehealBrokenCwCover(img.dataset.cwCoverId);
      }
      setPosterCoverState(img,'failed');
      img.style.display = 'none';
    };
    // Images may already have completed (including an early 404) before hydration.
    // Bind once, preserve fallback on actual failure, and allow later src changes to recover.
    if (img.dataset.biroImageBound !== '1') {
      img.dataset.biroImageBound='1';
      img.addEventListener('load',()=>markLoaded(false));
      img.addEventListener('error',markFailed);
      if (img.complete) {
        if (img.naturalWidth > 0) markLoaded(true);
        else if (img.getAttribute('src')) markFailed();
      }
    } else if(img.complete&&img.naturalWidth>0&&(img.dataset.biroReadySrc!==(img.getAttribute('src')||'')||!img.classList.contains('loaded')||img.style.display==='none')) markLoaded(true);
  });
}

// Universal Apple-style linear fluid sliding pill indicator for ALL segmented bars & tab strips
function syncSlidingGlider(container, { immediate = false } = {}) {
  if (!container) return;
  let glider = container.querySelector(':scope > .sliding-glider');
  if (!glider) {
    glider = document.createElement('span');
    glider.className = 'sliding-glider';
    glider.setAttribute('aria-hidden', 'true');
    container.prepend(glider);
  }
  const active = container.querySelector(':scope > button.active');
  if (!active || active.offsetWidth <= 0) {
    glider.style.opacity = '0';
    container.classList.remove('glider-ready');
    return;
  }
  if (immediate) glider.style.transition = 'none';
  glider.style.width = `${active.offsetWidth}px`;
  glider.style.height = `${active.offsetHeight}px`;
  glider.style.transform = `translate3d(${active.offsetLeft}px, ${active.offsetTop}px, 0)`;
  glider.style.opacity = '1';
  container.classList.add('glider-ready');
  if (immediate) {
    void glider.offsetWidth;
    glider.style.transition = '';
  }
}

let _gliderSyncRaf = 0;
const _pendingGliderRoots = new Set();
function syncAllGliders(root = document, { immediate = false } = {}) {
  if (immediate) {
    $$('[data-glider-group]', root).forEach((g) => syncSlidingGlider(g, { immediate: true }));
    return;
  }
  _pendingGliderRoots.add(root || document);
  if (_gliderSyncRaf) return;
  _gliderSyncRaf = requestAnimationFrame(() => {
    _gliderSyncRaf = 0;
    const roots = Array.from(_pendingGliderRoots);
    _pendingGliderRoots.clear();
    if (roots.includes(document)) {
      $$('[data-glider-group]', document).forEach((g) => syncSlidingGlider(g, { immediate: false }));
      return;
    }
    const seen = new Set();
    for (const r of roots) {
      if (!r || !r.querySelectorAll) continue;
      $$('[data-glider-group]', r).forEach((g) => {
        if (seen.has(g)) return;
        seen.add(g);
        syncSlidingGlider(g, { immediate: false });
      });
    }
  });
}

function attachSheenListeners(root) {
  root.addEventListener('mousemove', (e) => {
    if (state.settings.reducedMotion || !state.settings.hoverSheen) return;
    const frame = e.target.closest?.('.poster-frame');
    if (!frame) return;
    const rect = frame.getBoundingClientRect();
    const mx = (((e.clientX - rect.left) / rect.width) * 100).toFixed(1);
    const my = (((e.clientY - rect.top) / rect.height) * 100).toFixed(1);
    frame.style.setProperty('--mx', `${mx}%`);
    frame.style.setProperty('--my', `${my}%`);
  });
}

// Ergonomic Wheel-to-Horizontal Scroll Adapter:
// - Compact horizontal strip bars (episode ranges, line pills, filter bars, mobile nav): vertical wheel smoothly scrolls horizontally.
// - Poster rails (.rail-track): Shift + Wheel smoothly scrolls horizontally without blocking normal vertical page scrolling!
function bindHorizontalWheelSupport() {
  document.addEventListener(
    'wheel',
    (e) => {
      const strip = e.target.closest?.(
        '.ep-range-tabs, .line-pill-bar, .filter-bar, .nav-pill, .settings-sidebar, .catalog-sub-strip, .facet-pills, .home-tabs-bar'
      );
      if (strip && strip.scrollWidth > strip.clientWidth + 4 && Math.abs(e.deltaY) > Math.abs(e.deltaX)) {
        e.preventDefault();
        strip.scrollLeft += e.deltaY;
        return;
      }
      const rail = e.target.closest?.('.rail-track');
      if (rail && rail.scrollWidth > rail.clientWidth + 4 && e.shiftKey && Math.abs(e.deltaY) > 0) {
        e.preventDefault();
        rail.scrollLeft += e.deltaY;
      }
    },
    { passive: false }
  );
}

// ==================== Settings Persistence ====================

// ==================== Native Windows Desktop Bridge (PersonalCinema.exe via WebView2 IPC) ====================

function isWindowsDesktop() {
  return isDesktopHost();
}

function isPlayerWindow() {
  return Boolean(
    window.__BIRO_PLAYER_WINDOW__ ||
      (typeof location !== 'undefined' && /[?&]mode=player\b/.test(location.search))
  );
}

function desktopIpc(cmd, data = {}) {
  return bridgeDesktopIpc(cmd, data);
}

function initWindowsDesktopBridge() {
  if (!isWindowsDesktop()) return;
  document.body.classList.add('is-windows-desktop');

  let pendingFolderTarget = 'local';
  window.__cinemaDesktopEvent = (evt) => {
    if (!evt || typeof evt !== 'object') return;
    if (evt.type === 'window_state') {
      document.body.classList.toggle('is-win-maximized', Boolean(evt.maximized));
      state.player.desktopPinned = Boolean(evt.pinned);
      $('#winPinBtn')?.classList.toggle('is-pinned', state.player.desktopPinned);
      state.player.desktopFullscreen = Boolean(evt.fullscreen);
      document.body.classList.toggle('is-win-fullscreen', state.player.desktopFullscreen);
      state.player.desktopMiniPip = Boolean(evt.mini_pip);
      document.body.classList.toggle('desktop-mini-pip', state.player.desktopMiniPip);
    } else if (evt.type === 'native_host_state' && evt.host) {
      window.__BIRO_NATIVE_HOST__ = evt.host;
      state.player.nativeHost = evt.host;
      if (!evt.host.active && state.player.nativeEmbedded) {
        document.documentElement.classList.remove('native-embedded-active');
        document.body.classList.remove('native-embedded-active');
        state.player.nativeEmbedded = false;
      }
    } else if (evt.type === 'play_in_window' && evt.payload) {
      const p = evt.payload;
      // Refresh settings + user state from the database first so this window never plays (or saves)
      // with a stale copy of what the main window changed in the meantime.
      Promise.allSettled([
        loadPersistedSettings(),
        loadPersistedUserState({ rerender: false, authoritative: true }),
      ]).finally(() => {
        if (p?.quickPlay) {
          if (p.quickPlay.card) registerCards([p.quickPlay.card]);
          quickPlay(p.quickPlay.kind, p.quickPlay.id, {
            fromContinueWatching: Boolean(p.quickPlay.fromContinueWatching),
          });
        } else if (p?.detail) {
          launchPlayer(p.detail, p.streamIdx || 0, p.episodeIdx || 0, {
            manualLine: Boolean(p.manualLine),
            preferredStreamKey: p.preferredStreamKey || '',
            resumeAt: p.resumeAt,
            migrationResumeConfirmed: p.migrationResumeConfirmed === true,
          });
        }
      });
    } else if (evt.type === 'host_closing_player') {
      if (state.player.open) {
        closePlayer({ fromHostWindow: true });
      }
    } else if (evt.type === 'open_packs') {
      openProfilePage('packs', { pushNav: true });
    } else if (evt.type === 'open_search') {
      openSearchIsland(evt.query || '');
    } else if (evt.type === 'player_window_closed') {
      // Silent data sync only: never re-render or navigate the main window when the player closes.
      loadPersistedSettings().catch(() => {});
      loadPersistedUserState({ rerender: false, authoritative: true }).catch(() => {});
    } else if (evt.type === 'folder_picked' && evt.path) {
      const sel = pendingFolderTarget === 'ai_pack' ? '#setAiPackDir' : '#srcLocalPath';
      const inp = $(sel);
      if (inp) {
        inp.value = evt.path;
        inp.dispatchEvent(new Event('input', { bubbles: true }));
      }
    }
  };
  window.__setDesktopFolderTarget = (t) => {
    pendingFolderTarget = t || 'local';
  };
  desktopIpc('query_native_host');

  const winDock = $('#winDock');
  let winDockCollapseTimer = null;
  let winDockHovered = false;
  const expandWinDock = () => {
    clearTimeout(winDockCollapseTimer);
    winDock?.classList.add('is-expanded');
  };
  const scheduleWinDockCollapse = (delayMs = 340) => {
    clearTimeout(winDockCollapseTimer);
    winDockCollapseTimer = setTimeout(() => {
      if (!winDock || winDockHovered) return;
      if (document.activeElement && winDock.contains(document.activeElement)) return;
      winDock.classList.remove('is-expanded');
    }, delayMs);
  };
  if (winDock) {
    winDock.addEventListener('mouseenter', () => {
      winDockHovered = true;
      expandWinDock();
    });
    winDock.addEventListener('mouseleave', () => {
      winDockHovered = false;
      scheduleWinDockCollapse(340);
    });
    winDock.addEventListener('focusin', expandWinDock);
    winDock.addEventListener('focusout', () => {
      if (!winDockHovered) scheduleWinDockCollapse(340);
    });
  }

  $('#winPinBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    expandWinDock();
    desktopIpc('toggle_pin');
    if (!winDockHovered) scheduleWinDockCollapse(1200);
  });
  $('#winMinBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    desktopIpc('minimize');
  });
  $('#winMaxBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    desktopIpc('maximize');
  });
  $('#winCloseBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    if (isPlayerWindow()) {
      // Closing the independent player window only stops playback and hides the window.
      closePlayer();
      return;
    }
    persistPlaybackProgress();
    desktopIpc('close');
  });

  // Seamless native titlebar drag on empty regions of #topNav & #playerHudTop
  const topNav = $('#topNav');
  topNav?.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    if (e.target.closest('button, a, input, select, .nav-pill, .win-dock, .win-controls-panel')) return;
    desktopIpc('drag');
  });
  topNav?.addEventListener('dblclick', (e) => {
    if (e.target.closest('button, a, input, select, .nav-pill, .win-dock, .win-controls-panel')) return;
    desktopIpc('maximize');
  });

  const playerHudTop = $('#playerHudTop');
  playerHudTop?.addEventListener('pointerdown', (e) => {
    if (e.button !== 0 || state.player.desktopFullscreen) return;
    if (e.target.closest('button, a, input, .player-tools-fold')) return;
    desktopIpc('drag');
  });
  playerHudTop?.addEventListener('dblclick', (e) => {
    if (state.player.desktopFullscreen) return;
    if (e.target.closest('button, a, input, .player-tools-fold')) return;
    desktopIpc('maximize');
  });

  const pipBtn = $('#playerPipBtn');
  if (pipBtn) pipBtn.dataset.tip = '画中画小窗';

  // Native Always-on-Top Mini-Window PiP top bar interactions
  $('#miniPipTopbar')?.addEventListener('pointerdown', (e) => {
    if (e.button !== 0 || e.target.closest('button')) return;
    desktopIpc('drag');
  });
  $('#miniPipExpandBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    exitDesktopMiniPip();
  });
  $('#miniPipCloseBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    closePlayer();
  });

  desktopIpc('sync_theme', { theme: state.settings.theme || 'dark' });
}

function exitDesktopMiniPip() {
  if (!state.player.desktopMiniPip) return;
  state.player.desktopMiniPip = false;
  document.body.classList.remove('desktop-mini-pip');
  desktopIpc('exit_mini_pip');
  bumpHud();
}

function applySettingsToDom() {
  const s = state.settings;
  s.deviceName = normalizeDeviceNameForPlatform(s.deviceName);
  const isLight = s.theme === 'light';
  document.documentElement.classList.toggle('theme-light', isLight);
  document.documentElement.style.background = isLight ? '#f5f5f7' : '';
  document.body.classList.toggle('theme-light', isLight);
  document.body.classList.toggle('reduced-motion', Boolean(s.reducedMotion));
  document.body.classList.toggle('no-sheen', !s.hoverSheen);
  const metaTheme = $('#metaThemeColor');
  if (metaTheme) metaTheme.setAttribute('content', isLight ? '#f4f6fa' : '#050608');
  desktopIpc('sync_theme', { theme: s.theme || 'dark' });
  syncNativeShellState();

  if (danmaku) {
    danmaku.configure({
      enabled: Boolean(s.danmakuEnabled),
      opacity: Number(s.danmakuOpacity) || 0.8,
      fontSize: Number(s.danmakuFontSize) || 18,
      areaRatio: Number(s.danmakuArea) || 0.4,
    });
  }
  const chkDm = $('#toggleDanmakuChk');
  if (chkDm) chkDm.checked = Boolean(s.danmakuEnabled);
  const dmRange = $('#dmOpacityRange');
  if (dmRange) dmRange.value = String(s.danmakuOpacity ?? 0.8);
  const dmVal = $('#dmOpacityVal');
  if (dmVal) dmVal.textContent = `${Math.round((s.danmakuOpacity ?? 0.8) * 100)}%`;

  syncGeekOsdVisibility();
}

async function updateSettings(patch, silent = false) {
  state.settings = { ...state.settings, ...patch };
  saveLocalJson('cinema_settings_v3', state.settings);
  applySettingsToDom();
  try {
    await apiPost('/api/settings', state.settings);
  } catch {
    // localStorage keeps settings even offline
  }
  if (!silent) showToast('设置已保存');
}

// ==================== Favorites & Continue Watching ====================

function isFavorited(id) {
  return state.favorites.some((f) => f.id === id);
}

function toggleFavorite(card) {
  if (!card?.id) return false;
  const idx = state.favorites.findIndex((f) => f.id === card.id);
  let added = false;
  if (idx >= 0) {
    state.favorites.splice(idx, 1);
    showToast(`已从收藏移除「${card.title}」`);
  } else {
    state.favorites.unshift({
      id: card.id,
      kind: card.kind || 'movie',
      title: card.title,
      year: card.year || null,
      rating: card.rating ?? null,
      poster_url: card.poster_url || null,
      backdrop_url: card.backdrop_url || null,
      genres: card.genres || [],
      overview: card.overview || '',
      runtime: card.runtime || null,
      source_label: card.source_label || '',
      ...(aiShortMarker(card) ? { ai_short: aiShortMarker(card) } : {}),
    });
    added = true;
    recordTasteSignal(card, 3.0);
    showToast(`已加入收藏「${card.title}」`);
  }
  if (isStaticWebRuntime()) {
    saveLocalJson('cinema_fav_v2', state.favorites.slice(0, 120));
  } else {
    queueFavoriteChange({ id: card.id, item: added ? state.favorites[0] : null });
  }
  if (state.view === 'library') syncLibraryFavoritesInPlace();
  return added;
}

// Only a click may change membership. Never send a window's entire cached list with progress.
let favoriteWrites = Promise.resolve();
let favoriteRequest = 0;
let pendingFavorites = 0;

function displayFavorites(cards) {
  state.favorites = cards;
  saveLocalJson('cinema_fav_v2', cards);
  const detail = $('#detailFavBtn');
  if (detail && state.activeDetail?.item) {
    detail.innerHTML = `<span>${isFavorited(state.activeDetail.item.id) ? '✓ 已收藏' : '+ 收藏'}</span>`;
  }
  for (const btn of $$('[data-toggle-fav]')) {
    btn.innerHTML = `<span>${isFavorited(btn.dataset.toggleFav) ? '✓ 已收藏' : '+ 收藏'}</span>`;
  }
  const side = $('#sideFavBtn');
  if (side && state.player.detail?.item) {
    const active = isFavorited(state.player.detail.item.id);
    side.classList.toggle('active', active);
    side.textContent = active ? '★ 已收藏' : '☆ 收藏';
  }
}

// A GET started before a click or a newer refresh must not overwrite the newer view.
async function refreshFavorites() {
  if (isStaticWebRuntime()) return;
  const request = ++favoriteRequest;
  await favoriteWrites;
  const res = await apiGet('/api/user-state');
  if (request !== favoriteRequest || pendingFavorites) return;
  if (!res?.ok || !Array.isArray(res.state?.favorites)) throw new Error(res?.error || '读取收藏失败');
  displayFavorites(res.state.favorites);
}

function queueFavoriteChange(change) {
  favoriteRequest++;
  pendingFavorites++;
  favoriteWrites = favoriteWrites.then(async () => {
    try {
      const res = await apiPost('/api/user-state', { favorite_change: change });
      if (!res?.ok) throw new Error(res?.error || '写入失败');
    } catch (e) {
      showToast(`收藏保存失败：${e.message}`);
    } finally {
      pendingFavorites--;
      if (!pendingFavorites) {
        // Refresh outside the promise chain, so refreshFavorites can wait on the queue.
        refreshFavorites().catch(() => showToast('收藏状态刷新失败，请重新打开片库'));
      }
    }
  });
}

window.addEventListener('storage', (event) => {
  if (event.key !== 'cinema_fav_v2' || isStaticWebRuntime()) return;
  refreshFavorites().then(() => {
    if (state.view === 'library' && !isPlayerWindow()) syncLibraryFavoritesInPlace();
  }).catch(() => {});
});

async function syncWebdavLibrary(config) {
  await favoriteWrites;
  const res = await apiPost('/api/sync/run', config, { timeoutMs: 120000 });
  if (res?.ok && res.state) {
    await refreshFavorites();
    state.continueWatching = mergeContinueWatching(res.state, state.continueWatching);
    saveLocalJson('cinema_cw_v2', state.continueWatching);
  }
  return res;
}

let userStatePersistTimer = null;
function schedulePersistUserState(immediate = false, replace = false) {
  if (window.__BIRO_STATIC_WEB__) return;
  const flush = async () => {
    userStatePersistTimer = null;
    try {
      await apiPost('/api/user-state', {
        replace_continue_watching: replace === 'cw',
        continueWatching: keepMigrationHistory(state.continueWatching,60),
        taste: state.taste || {},
      });
    } catch {
      // localStorage remains intact offline
    }
  };
  clearTimeout(userStatePersistTimer);
  if (immediate) {
    return flush();
  }
  userStatePersistTimer = setTimeout(flush, 1200);
  return undefined;
}

function mergeContinueWatching(dbState, localCw) {
  const cwMap = new Map();
  for (const item of [...(dbState?.continueWatching || []), ...(localCw || [])]) {
    if (!item?.id) continue;
    const prev = cwMap.get(item.id);
    if (!prev || (Number(item.updatedAt) || 0) >= (Number(prev.updatedAt) || 0)) {
      cwMap.set(item.id, item);
    }
  }
  const continueWatching = keepMigrationHistory([...cwMap.values()]
    .sort((a, b) => (Number(b.updatedAt) || 0) - (Number(a.updatedAt) || 0)),60);
  return continueWatching;
}

async function loadPersistedUserState({ rerender = true, authoritative = false } = {}) {
  if (window.__BIRO_STATIC_WEB__) return;
  try {
    const res = await apiGet('/api/user-state');
    if (!res?.ok) return;
    if (res.sync_config && typeof res.sync_config === 'object') {
      state.syncConfig = { ...state.syncConfig, ...res.sync_config };
    }
    const dbState = res.state || {};
    // Import pre-database browser favorites once. Even here the server filters known deletions.
    if (!authoritative && !dbState.favoriteVersions && state.favorites.length) {
      await apiPost('/api/user-state', { favorites: state.favorites });
    }
    await refreshFavorites();
    const dbCw = dbState.continueWatching || [];
    state.continueWatching = authoritative ? dbCw : mergeContinueWatching(dbState, state.continueWatching);
    if (authoritative && dbState.taste && typeof dbState.taste === 'object' && Object.keys(dbState.taste).length) {
      state.taste = dbState.taste;
      ensureTasteShape();
    }
    saveLocalJson('cinema_cw_v2', state.continueWatching);
    if (!authoritative && state.continueWatching.length > dbCw.length) {
      await apiPost('/api/user-state', {
        continueWatching: state.continueWatching,
        taste: state.taste || {},
      });
    }
    if (rerender) {
      if (state.view === 'home') {
        if (!syncContinueWatchingInPlace()) renderHome();
      } else if (state.view === 'library') {
        const cwOk = syncContinueWatchingInPlace();
        const favOk = syncLibraryFavoritesInPlace();
        if (!cwOk && !favOk) renderLibrary();
      }
    }
      // Optional quiet startup WebDAV sync when configured by user
    if (!authoritative && !isPlayerWindow() && state.syncConfig?.auto_sync && state.syncConfig?.webdav_url) {
      setTimeout(() => runWebdavSyncSilent(), 2500);
    }
  } catch {
    // offline fallback stays on localStorage
  }
}

async function runWebdavSyncSilent() {
  if (!state.syncConfig?.webdav_url) return;
  try {
    const res = await syncWebdavLibrary({
      webdav_url: state.syncConfig.webdav_url,
      username: state.syncConfig.username || null,
      password: state.syncConfig.password || null,
      companion_url: state.syncConfig.companion_url || null,
    });
    if (res?.ok && res.state) {
      if (state.view === 'home') {
        if (!syncContinueWatchingInPlace()) renderHome();
      } else if (state.view === 'library') {
        const cwOk = syncContinueWatchingInPlace();
        const favOk = syncLibraryFavoritesInPlace();
        if (!cwOk && !favOk) renderLibrary();
      }
    }
  } catch {
    // silent startup sync ignores transient network errors
  }
}

// ==================== On-Device Personalized Taste Learning Engine ====================

function ensureTasteShape() {
  const t = state.taste || (state.taste = {});
  if (!t.kind_weights || typeof t.kind_weights !== 'object') t.kind_weights = {};
  if (!t.sub_weights || typeof t.sub_weights !== 'object') t.sub_weights = {};
  if (!t.genre_weights || typeof t.genre_weights !== 'object') t.genre_weights = {};
  if (!t.region_weights || typeof t.region_weights !== 'object') t.region_weights = {};
  if (!Array.isArray(t.disliked_ids)) t.disliked_ids = [];
  if (!Array.isArray(t.disliked_titles)) t.disliked_titles = [];
  return t;
}

function normTasteTitle(title) {
  return String(title || '')
    .toLowerCase()
    .replace(/[\s·•:：\-—_()（）【】[\]《》'".,!?！？]+/g, '');
}

function isDislikedCard(card) {
  if (!card) return false;
  const t = ensureTasteShape();
  if (card.id && t.disliked_ids.includes(card.id)) return true;
  const nk = normTasteTitle(card.title);
  if (nk && t.disliked_titles.includes(nk)) return true;
  return false;
}

function hasPersonalTaste() {
  const t = ensureTasteShape();
  return (
    Object.keys(t.kind_weights).length > 0 ||
    Object.keys(t.sub_weights).length > 0 ||
    Object.keys(t.genre_weights).length > 0 ||
    Object.keys(t.region_weights).length > 0 ||
    t.disliked_ids.length > 0
  );
}

function getAvoidTags(limit = 2) {
  const t = ensureTasteShape();
  const pairs = [];
  for (const [k, w] of Object.entries(t.sub_weights)) {
    if (w <= -1.0) pairs.push([k, Math.abs(w) * 1.25]);
  }
  for (const [k, w] of Object.entries(t.genre_weights)) {
    if (w <= -1.0 && !pairs.some(([tag]) => tag === k)) pairs.push([k, Math.abs(w)]);
  }
  for (const [k, w] of Object.entries(t.region_weights)) {
    if (w <= -1.0 && !pairs.some(([tag]) => tag === k)) pairs.push([k, Math.abs(w) * 0.8]);
  }
  pairs.sort((a, b) => b[1] - a[1]);
  return pairs.slice(0, limit).map(([tag]) => tag);
}

function scoreCardByTaste(card) {
  if (!card) return 0;
  const t = ensureTasteShape();
  let affinity = 0;
  if (card.kind && Number.isFinite(t.kind_weights[card.kind])) {
    affinity += t.kind_weights[card.kind] * 14;
  }
  if (card.sub_category && Number.isFinite(t.sub_weights[card.sub_category])) {
    affinity += t.sub_weights[card.sub_category] * 24;
  }
  if (card.region && Number.isFinite(t.region_weights[card.region])) {
    affinity += t.region_weights[card.region] * 10;
  }
  for (const g of (card.genres || []).slice(0, 4)) {
    if (Number.isFinite(t.genre_weights[g])) {
      affinity += t.genre_weights[g] * 12;
    }
  }
  return Math.max(-180, Math.min(180, affinity));
}

function decayWeightMap(map, factor = 0.96) {
  for (const k of Object.keys(map)) {
    map[k] = Number((map[k] * factor).toFixed(3));
    if (Math.abs(map[k]) < 0.08) delete map[k];
  }
}

function bumpWeight(map, key, delta) {
  if (!key || key === '全部') return 0;
  const k = String(key).trim();
  if (!k) return 0;
  const prev = Number.isFinite(map[k]) ? map[k] : 0;
  const next = Number(Math.max(-22, Math.min(40, prev + delta)).toFixed(3));
  if (Math.abs(next) < 0.08) delete map[k];
  else map[k] = next;
  return Number((next - prev).toFixed(3));
}

function recordTasteSignal(card, weight = 1.5) {
  if (!card) return;
  const t = ensureTasteShape();
  decayWeightMap(t.kind_weights);
  decayWeightMap(t.sub_weights);
  decayWeightMap(t.genre_weights);
  decayWeightMap(t.region_weights);

  if (card.kind) bumpWeight(t.kind_weights, card.kind, weight);
  if (card.sub_category) bumpWeight(t.sub_weights, card.sub_category, weight * 1.4);
  if (card.region) bumpWeight(t.region_weights, card.region, weight * 0.9);
  for (const g of (card.genres || []).slice(0, 3)) {
    bumpWeight(t.genre_weights, g, weight * 0.75);
  }
  saveLocalJson('cinema_taste_v1', t);
  fetchPersonalizedReco({ resetOffset: true, silent: true });
}

let lastDislikeUndo = null;

function recordDislikeSignal(card) {
  if (!card?.id) return [];
  const t = ensureTasteShape();
  const nk = normTasteTitle(card.title);
  const addedId = !t.disliked_ids.includes(card.id);
  const addedTitle = Boolean(nk) && !t.disliked_titles.includes(nk);
  if (addedId) t.disliked_ids = [card.id, ...t.disliked_ids].slice(0, 300);
  if (addedTitle) t.disliked_titles = [nk, ...t.disliked_titles].slice(0, 300);

  const deltas = [];
  const learnedLabels = [];
  const applyPenalty = (bucket, key, delta, label) => {
    if (!key || key === '全部') return;
    const applied = bumpWeight(t[bucket], key, delta);
    if (applied !== 0) {
      deltas.push({ bucket, key, applied });
      if (label && !learnedLabels.includes(label)) learnedLabels.push(label);
    }
  };

  applyPenalty('sub_weights', card.sub_category, -2.5, card.sub_category);
  for (const g of (card.genres || []).slice(0, 3)) {
    applyPenalty('genre_weights', g, -1.85, g);
  }
  applyPenalty('region_weights', card.region, -1.25, card.region);
  applyPenalty('kind_weights', card.kind, -0.85, KIND_LABELS[card.kind] || null);

  saveLocalJson('cinema_taste_v1', t);
  lastDislikeUndo = {
    card,
    addedId,
    addedTitle,
    normTitle: nk,
    deltas,
    slideSnapshot: null,
    slideIdx: state.heroIdx,
  };
  fetchPersonalizedReco({ resetOffset: true, silent: true });
  return learnedLabels.slice(0, 2);
}

function undoLastDislike() {
  const u = lastDislikeUndo;
  if (!u?.card) return;
  lastDislikeUndo = null;
  const t = ensureTasteShape();
  if (u.addedId) t.disliked_ids = t.disliked_ids.filter((id) => id !== u.card.id);
  if (u.addedTitle && u.normTitle) {
    t.disliked_titles = t.disliked_titles.filter((x) => x !== u.normTitle);
  }
  for (const d of u.deltas || []) {
    bumpWeight(t[d.bucket], d.key, -d.applied);
  }
  saveLocalJson('cinema_taste_v1', t);

  if (u.slideSnapshot && state.view === 'home' && Array.isArray(state.heroDeck)) {
    const idx = Math.max(0, Math.min(u.slideIdx, state.heroDeck.length));
    state.heroDeck = state.heroDeck.filter((s) => s?.item?.id !== u.card.id);
    state.heroDeck.splice(idx, 0, u.slideSnapshot);
    state.heroIdx = idx;
    updateHeroSlide('prev');
    startHeroAutoRotate();
  }
  fetchPersonalizedReco({ resetOffset: true, silent: true });
  showToast(`已撤销，恢复「${u.card.title}」的推荐权重`, 2000);
}

function recordSearchTaste(query) {
  const q = (query || '').trim();
  if (!q) return;
  const t = state.taste;
  if (/国漫|仙逆|凡人修仙|斗破|完美世界|吞噬星空|遮天|诛仙|不良人|沧元图|一人之下|哪吒|白蛇|长安三万里/.test(q)) {
    bumpWeight(t.kind_weights, 'anime', 2.0);
    bumpWeight(t.sub_weights, '国漫', 2.8);
    bumpWeight(t.region_weights, '中国大陆', 1.5);
  } else if (/日漫|番剧|鬼灭|进击的巨人|海贼王|火影|柯南|咒术|死神|葬送的芙莉莲|药屋|胆大党/.test(q)) {
    bumpWeight(t.kind_weights, 'anime', 2.0);
    bumpWeight(t.sub_weights, '日漫', 2.8);
    bumpWeight(t.region_weights, '日本', 1.5);
  } else if (/韩剧|财阀|黑暗荣耀|鱿鱼游戏|背着善宰/.test(q)) {
    bumpWeight(t.kind_weights, 'series', 1.8);
    bumpWeight(t.sub_weights, '韩剧', 2.6);
    bumpWeight(t.region_weights, '韩国', 1.4);
  } else if (/日剧|重启人生|非自然死亡|孤独的美食家/.test(q)) {
    bumpWeight(t.kind_weights, 'series', 1.8);
    bumpWeight(t.sub_weights, '日剧', 2.6);
    bumpWeight(t.region_weights, '日本', 1.4);
  } else if (/美剧|绝命毒师|权力的游戏|怪奇物语|嗜血法医/.test(q)) {
    bumpWeight(t.kind_weights, 'series', 1.8);
    bumpWeight(t.sub_weights, '欧美剧', 2.5);
    bumpWeight(t.region_weights, '欧美', 1.3);
  } else if (/庆余年|三体|狂飙|繁花|漫长的季节|莲花楼|唐朝诡事录|藏海传|大奉打更人/.test(q)) {
    bumpWeight(t.kind_weights, 'series', 1.8);
    bumpWeight(t.sub_weights, '国产剧', 2.8);
    bumpWeight(t.region_weights, '中国大陆', 1.6);
  } else if (/综艺|花儿与少年|奔跑吧|歌手|大侦探|乘风|披荆斩棘|脱口秀/.test(q)) {
    bumpWeight(t.kind_weights, 'variety', 2.0);
    bumpWeight(t.sub_weights, '大陆综艺', 2.6);
    bumpWeight(t.region_weights, '中国大陆', 1.5);
  } else {
    return;
  }
  saveLocalJson('cinema_taste_v1', t);
  fetchPersonalizedReco({ resetOffset: true, silent: true });
}

function resetTasteProfile() {
  state.taste = {
    kind_weights: {},
    sub_weights: {},
    genre_weights: {},
    region_weights: {},
    disliked_ids: [],
    disliked_titles: [],
  };
  lastDislikeUndo = null;
  saveLocalJson('cinema_taste_v1', state.taste);
  state.reco.offset = 0;
  showToast('已重置个性化偏好与不感兴趣记录，恢复全网均衡热推');
  if (state.view === 'home' && state.discover) {
    buildDynamicHeroDeck({ fresh: true });
    updateHeroSlide('shuffle');
    startHeroAutoRotate();
  }
  fetchPersonalizedReco({ resetOffset: true, silent: false });
}

async function fetchPersonalizedReco({ resetOffset = false, silent = false } = {}) {
  if (resetOffset) state.reco.offset = 0;
  if (!silent) {
    state.reco.loading = true;
    renderHomeRecoSlot();
  }
  try {
    const t = ensureTasteShape();
    const exclude_ids = Array.from(
      new Set([
        ...state.continueWatching.slice(0, 6).map((x) => x.id),
        ...t.disliked_ids.slice(0, 150),
      ])
    );
    const res = await apiPost('/api/recommend', {
      kind_weights: t.kind_weights || {},
      sub_weights: t.sub_weights || {},
      genre_weights: t.genre_weights || {},
      region_weights: t.region_weights || {},
      exclude_ids,
      disliked_titles: t.disliked_titles.slice(0, 150),
      offset: state.reco.offset,
      limit: 12,
    });
    if (res.ok && res.recommend) {
      state.reco.items = (res.recommend.items || []).filter((c) => !isDislikedCard(c));
      state.reco.is_personalized = Boolean(res.recommend.is_personalized || hasPersonalTaste());
      state.reco.reason_tags = res.recommend.reason_tags || [];
      state.reco.pool_size = res.recommend.pool_size || 0;
      registerCards(state.reco.items);
      // Enrich the living Hero deck with fresh personalized picks seamlessly
      if (state.discover) {
        buildDynamicHeroDeck({ fresh: !state.heroDeck?.length });
      }
    }
  } catch {
    // fallback gracefully to hot_all in renderHomeRecoSlot
  } finally {
    state.reco.loading = false;
    if (state.view === 'home') renderHomeRecoSlot();
  }
}

const EP_PROGRESS_STORAGE_KEY = 'cinema_ep_progress_v1';
const EP_PROGRESS_MAX_ITEMS = 120;

function saveEpisodeProgress(mediaId, epIdx, posSec, durSec, episodeId = null) {
  if (!state.settings.rememberProgress || !mediaId || !Number.isFinite(posSec) || posSec < 0) {
    return;
  }
  const ep = Math.max(0, Math.floor(Number(epIdx) || 0));
  const pos = Math.floor(posSec);
  const dur = Number.isFinite(durSec) && durSec > 10 ? Math.floor(durSec) : 0;
  const rawStore = loadLocalJson(EP_PROGRESS_STORAGE_KEY, {});
  const store = Object.assign(Object.create(null), rawStore && typeof rawStore === 'object' ? rawStore : {});
  const prev = Object.hasOwn(store,mediaId)&&store[mediaId]&&typeof store[mediaId]==='object'?store[mediaId]:{};
  const episodes = prev.episodes && typeof prev.episodes === 'object' ? { ...prev.episodes } : {};
  const now = Date.now();
  const stableId = episodeId != null ? String(episodeId) : '';
  episodes[String(ep)] = { pos, dur, updatedAt: now, ...(stableId ? { episodeId: stableId } : {}) };
  const stableEpisodes = stableId ? { ...(prev.stableEpisodes || {}), [stableId]: { pos, dur, updatedAt: now } } : null;
  if (stableEpisodes && Object.keys(stableEpisodes).length > 512) {
    for (const oldId of Object.keys(stableEpisodes).sort((a,z) => Number(stableEpisodes[z]?.updatedAt || 0)-Number(stableEpisodes[a]?.updatedAt || 0)).slice(512)) delete stableEpisodes[oldId];
  }
  store[mediaId] = {
    lastEpIdx: ep,
    lastPosSec: pos,
    lastDurSec: dur,
    updatedAt: now,
    episodes,
    ...(stableId ? { lastEpisodeId: stableId, stableEpisodes } :
      (prev.stableEpisodes ? { stableEpisodes:prev.stableEpisodes,lastEpisodeId:prev.lastEpisodeId } : {})),
  };
  const keys = Object.keys(store);
  if (keys.length > EP_PROGRESS_MAX_ITEMS) {
    keys
      .sort((a, b) => Number(store[b]?.updatedAt || 0) - Number(store[a]?.updatedAt || 0))
      .slice(EP_PROGRESS_MAX_ITEMS)
      .forEach((oldKey) => {
        delete store[oldKey];
      });
  }
  saveLocalJson(EP_PROGRESS_STORAGE_KEY, store);
}

function isResumableProgress(pos, dur) {
  if (!Number.isFinite(pos) || pos <= 3) return false;
  if (Number.isFinite(dur) && dur > 10) {
    if (pos >= dur - 8 || pos / dur >= 0.95) return false;
  }
  return true;
}

function ownProgressRecord(store,mediaId){
  return store&&typeof store==='object'&&Object.hasOwn(store,mediaId)?store[mediaId]:null;
}
function getSavedEpisodeProgressEntry(mediaId, epIdx) {
  if (!mediaId) return null;
  const ep = Math.max(0, Math.floor(Number(epIdx) || 0));
  const store = loadLocalJson(EP_PROGRESS_STORAGE_KEY, {});
  const rec = ownProgressRecord(store,mediaId);
  const epEntry = rec?.episodes&&Object.hasOwn(rec.episodes,String(ep))?rec.episodes[String(ep)]:null;
  if (epEntry && typeof epEntry === 'object') {
    const pos = Number(epEntry.pos) || 0;
    const dur = Number(epEntry.dur) || 0;
    return isResumableProgress(pos, dur) ? { pos, dur } : null;
  }
  if (ep === 0) {
    const found = state.continueWatching.find((x) => x.id === mediaId && !isImportedMigrationHistory(x));
    if (found && (found.episodeIdx == null || Number(found.episodeIdx) === 0)) {
      const pos = Number(found.positionSec) || 0;
      const dur = Number(found.durationSec) || 0;
      return isResumableProgress(pos, dur) ? { pos, dur } : null;
    }
  }
  return null;
}

function getSavedEpisodeProgress(mediaId, epIdx) {
  return getSavedEpisodeProgressEntry(mediaId, epIdx)?.pos || 0;
}

function getStableLocalEpisodeProgress(mediaId, episodeId) {
  if (!mediaId || episodeId == null) return null;
  const key = String(episodeId);
  const store = loadLocalJson(EP_PROGRESS_STORAGE_KEY, {});
  const rec = ownProgressRecord(store,mediaId);
  const saved = rec?.stableEpisodes && Object.hasOwn(rec.stableEpisodes, key) ? rec.stableEpisodes[key] : null;
  const cw = (state.continueWatching || []).find(c => c.id === mediaId && !isImportedMigrationHistory(c) && String(c.episodeId || '') === key);
  const entry = saved || (cw ? { pos: cw.positionSec, dur: cw.durationSec, updatedAt: cw.updatedAt } : null);
  if (!entry) return null;
  const pos = Number(entry.pos) || 0, dur = Number(entry.dur) || 0;
  return isResumableProgress(pos, dur) ? { pos, dur, updatedAt: Number(entry.updatedAt) || 0 } : null;
}
function stableEpisodeId(detail,idx){
  const id=detail?.episodes?.[idx]?.id;return id==null||String(id).trim()===''?null:String(id);
}
function hasStableLocalProgress(mediaId,episodeId){
  const rec=ownProgressRecord(loadLocalJson(EP_PROGRESS_STORAGE_KEY,{}),mediaId);
  return Boolean(rec?.stableEpisodes&&Object.hasOwn(rec.stableEpisodes,String(episodeId)))||
    (state.continueWatching||[]).some(c=>c.id===mediaId&&!isImportedMigrationHistory(c)&&String(c.episodeId||'')===String(episodeId));
}
function episodeDisplayLabel(ep){
  if(!ep)return '';
  if(Number(ep.episode)>0)return Number(ep.season)>1?`第${ep.season}季 第${ep.episode}集`:`第${ep.episode}集`;
  return ep.title||'未标注集次';
}
function legacyEpisodeResume(detail,idx){
  if(isAiShortId(detail?.item?.id)||isAiShortItem(detail?.item))return null;
  const ep=detail?.episodes?.[idx],id=stableEpisodeId(detail,idx);
  if(!id||hasStableLocalProgress(detail.item.id,id)||!(Number(ep.season)===1&&Number(ep.episode)>0))return null;
  const cw=(state.continueWatching||[]).find(c=>c.id===detail.item.id&&!isImportedMigrationHistory(c)&&!c.episodeId);
  const label=String(cw?.episodeLabel||'').trim().match(/^第\s*(\d+)\s*集$/);
  if(!label||Number(label[1])!==Number(ep.episode)||detail.episodes.filter(e=>Number(e.season)===1&&Number(e.episode)===Number(ep.episode)).length!==1)return null;
  const pos=Number(cw.positionSec)||0,dur=Number(cw.durationSec)||0;
  return isResumableProgress(pos,dur)?{pos,dur,updatedAt:Number(cw.updatedAt)||0}:null;
}
function resolveAiShortLocalResume(detail) {
  const episodes = detail?.episodes || [], mediaId = detail?.item?.id;
  const rec = ownProgressRecord(loadLocalJson(EP_PROGRESS_STORAGE_KEY,{}),mediaId);
  const cw = (state.continueWatching || []).find(c => c.id === mediaId && !isImportedMigrationHistory(c));
  const localTime = Math.max(Number(rec?.updatedAt)||0, Number(cw?.updatedAt)||0);
  const episodeId = Number(rec?.updatedAt || 0) >= Number(cw?.updatedAt || 0) ? rec?.lastEpisodeId : cw?.episodeId;
  const idx = episodeId == null ? -1 : episodes.findIndex(ep => String(ep.id) === String(episodeId));
  const entry=idx<0?null:getStableLocalEpisodeProgress(mediaId,episodes[idx].id);
  if(entry)return {updatedAt:localTime,selection:{epIdx:idx,...entry,episodeId:String(episodes[idx].id)}};
  if(episodeId==null&&!isAiShortId(mediaId)&&!isAiShortItem(detail?.item)){
    for(let i=0;i<episodes.length;i++){const saved=legacyEpisodeResume(detail,i);if(saved)return {updatedAt:localTime,selection:{epIdx:i,...saved,episodeId:String(episodes[i].id)}};}
  }
  return {updatedAt:localTime,selection:null};
}
async function readAiShortLastWatched(detail) {
  const local = resolveAiShortLocalResume(detail).selection;
  if (isStaticWebRuntime() || !detail?.item?.id) return local;
  try {
    const eps = detail.episodes || [];
    const response = await apiGet('/api/episode-progress?' + new URLSearchParams({media_id:detail.item.id}).toString(), {timeoutMs:2500,retries:0});
    if (!response?.ok || !Array.isArray(response.items)) return local;
    // A source may change its ordering. Match only real episode IDs, not index or title.
    const records = response.items.filter(r => eps.some(e => String(e.id) === String(r.episode_id)));
    records.sort((a,b) => Number(b.revision?.physical_ms||0)-Number(a.revision?.physical_ms||0)
      || Number(b.revision?.logical||0)-Number(a.revision?.logical||0)
      || String(b.revision?.device_id||'').localeCompare(String(a.revision?.device_id||'')));
    if (!records.length) return local;
    const row=records[0], pos=Number(row.position_ms||0)/1000, dur=Number(row.duration_ms||0)/1000;
    if (row.deleted || row.completed || !isResumableProgress(pos,dur)) return null;
    const epIdx=eps.findIndex(e => String(e.id)===String(row.episode_id));
    return epIdx>=0 ? {epIdx,pos,dur,episodeId:String(row.episode_id)} : null;
  } catch { return local; }
}
function visibleAiShortLastWatched(detail) {
  const local=resolveAiShortLocalResume(detail);
  if (local.updatedAt > Number(detail._aiShortResumeFetchedAt || 0)) return local.selection;
  if (Object.hasOwn(detail,'_aiShortLastWatched')) return detail._aiShortLastWatched;
  return local.selection;
}

function getLastWatchedEpisode(mediaId) {
  if (!mediaId) return null;
  const store = loadLocalJson(EP_PROGRESS_STORAGE_KEY, {});
  const rec = ownProgressRecord(store,mediaId);
  if (rec && typeof rec === 'object') {
    const epIdx = Math.max(0, Math.floor(Number(rec.lastEpIdx) || 0));
    const epEntry = rec.episodes&&Object.hasOwn(rec.episodes,String(epIdx))?rec.episodes[String(epIdx)]:null;
    const pos = Number(epEntry?.pos ?? rec.lastPosSec) || 0;
    const dur = Number(epEntry?.dur ?? rec.lastDurSec) || 0;
    if (isResumableProgress(pos, dur)) {
      return { epIdx, pos, dur };
    }
    return null;
  }
  const found = state.continueWatching.find((x) => x.id === mediaId && !isImportedMigrationHistory(x));
  if (found) {
    const pos = Number(found.positionSec) || 0;
    const dur = Number(found.durationSec) || 0;
    if (isResumableProgress(pos, dur)) {
      return { epIdx: Math.max(0, Math.floor(Number(found.episodeIdx) || 0)), pos, dur };
    }
  }
  return null;
}

function isRawSceneTitle(title) {
  const s = String(title || '').trim();
  if (!s) return true;
  if (/\.(mkv|mp4|m4v|mov|avi|ts|m2ts|webm|flv|strm)$/i.test(s)) return true;
  if (/(?:^|[\s._\-\[])S\d{1,2}E\d{1,4}(?:[\s._\-\]]|$)/i.test(s)) return true;
  if (/(?:2160p|1080p|720p|web-?dl|webrip|bluray|remux|h\.?265|x265|hevc|10bit|ddp\d|ma10p|panweb)/i.test(s)) return true;
  const hasCjk = /[\u4E00-\u9FFF]/.test(s);
  if (!hasCjk && (s.match(/[._]/g) || []).length >= 3) return true;
  return false;
}

function applyResolvedMetaToItem(item, meta, { forceCover = false } = {}) {
  if (isAiShortItem(item) || isAiShortId(item?.id)) return;
  if (!item || !meta) return item;
  const rawTitle = isRawSceneTitle(item.title);
  if (meta.title && (rawTitle || !item.title || item.title === '网盘直连' || item.title === '4K 直连正片')) {
    item.title = meta.title;
  }
  if (!item.rawName && meta.raw_name) item.rawName = meta.raw_name;
  if (meta.kind && (!item.kind || meta.matched_card_id || (item.kind === 'movie' && meta.kind !== 'movie'))) {
    item.kind = meta.kind;
  }
  if (meta.year && !item.year) item.year = meta.year;
  if (meta.rating && !item.rating) item.rating = meta.rating;
  if (meta.poster_url && (forceCover || !item.poster_url)) item.poster_url = meta.poster_url;
  if (meta.backdrop_url && (forceCover || !item.backdrop_url || item.backdrop_url === item.poster_url)) {
    item.backdrop_url = meta.backdrop_url;
  } else if (meta.poster_url && (forceCover || !item.backdrop_url)) {
    item.backdrop_url = meta.poster_url;
  }
  if (Array.isArray(meta.genres) && meta.genres.length && !(item.genres?.length)) {
    item.genres = meta.genres;
  }
  if (meta.overview && !item.overview) item.overview = meta.overview;
  if (meta.episode_label && !item.episodeLabel) item.episodeLabel = meta.episode_label;
  if (meta.matched_card_id && !item.matchedCardId) item.matchedCardId = meta.matched_card_id;
  if (meta.source_label && (!item.sourceLabel || item.sourceLabel === '在线')) {
    item.sourceLabel = meta.source_label;
  }
  if (meta.quality_tag && (!item.qualityTag || item.qualityTag === '高清')) {
    item.qualityTag = meta.quality_tag;
  }
  if (Array.isArray(meta.spec_badges) && meta.spec_badges.length) {
    item.specBadges = meta.spec_badges.slice(0, 3);
  }
  return item;
}

function extractStreamSpecBadges(item, stream) {
  if (Array.isArray(item?.specBadges) && item.specBadges.length) {
    return item.specBadges.slice(0, 3);
  }
  const combined = [
    item?.sourceLabel,
    item?.source_label,
    item?.qualityTag,
    stream?.source_kind,
    stream?.label,
    stream?.quality,
    ...(Array.isArray(stream?.specs) ? stream.specs : []),
    item?.rawName,
    item?.title,
  ]
    .filter(Boolean)
    .join(' ');
  const low = combined.toLowerCase();
  const up = combined.toUpperCase();

  let sourceLabel = item?.sourceLabel || '';
  if (!sourceLabel) {
    if (low.includes('quark') || combined.includes('夸克')) sourceLabel = '夸克';
    else if (low.includes('drive.uc.cn') || /\buc\b/.test(low)) sourceLabel = 'UC';
    else if (combined.includes('115')) sourceLabel = '115';
    else if (low.includes('aliyun') || low.includes('alipan') || combined.includes('阿里')) sourceLabel = '阿里云盘';
    else if (low.includes('emby')) sourceLabel = 'Emby';
    else if (low.includes('jellyfin')) sourceLabel = 'Jellyfin';
    else if (low.includes('webdav') || low.includes('alist') || low.includes('openlist')) sourceLabel = 'WebDAV';
    else if (low.includes('magnet') || low.includes('stremio') || combined.includes('磁力')) sourceLabel = '磁力';
    else if (String(item?.id || '').startsWith('local:') || combined.includes('本地')) sourceLabel = '本地';
    else if (String(item?.id || '').startsWith('pansou:')) sourceLabel = '网盘';
    else if (stream?.source_kind === 'vod' || combined.includes('在线') || stream?.label) sourceLabel = '在线';
  }

  let qualityTag = item?.qualityTag || '';
  if (!qualityTag || qualityTag === '高清') {
    const is4k = up.includes('2160P') || up.includes('4K') || up.includes('UHD');
    const is1080 = up.includes('1080P') || up.includes('1080');
    const is720 = up.includes('720P');
    const hasDv = up.includes('DOVI') || combined.includes('杜比') || /\.DV\.|\bDV\b/.test(up);
    const hasHdr = up.includes('HDR');
    const hasRemux = up.includes('REMUX') || combined.includes('原盘');
    if (is4k && hasDv) qualityTag = '4K DV';
    else if (is4k && hasHdr) qualityTag = '4K HDR';
    else if (is4k && hasRemux) qualityTag = '4K 原盘';
    else if (is4k) qualityTag = '4K';
    else if (is1080 && hasHdr) qualityTag = '1080P HDR';
    else if (is1080 && hasRemux) qualityTag = '1080P 原盘';
    else if (is1080) qualityTag = '1080P';
    else if (is720) qualityTag = '720P';
  }

  const badges = [];
  if (sourceLabel && sourceLabel !== '在线') badges.push(sourceLabel);
  if (qualityTag && qualityTag !== '高清') badges.push(qualityTag);
  if (badges.length < 3 && (up.includes('10BIT') || up.includes('MA10P'))) badges.push('10bit');
  else if (badges.length < 3 && (up.includes('H265') || up.includes('X265') || up.includes('HEVC'))) badges.push('H265');
  else if (badges.length < 3 && up.includes('AV1')) badges.push('AV1');
  if (!badges.length && sourceLabel) badges.push(sourceLabel);
  return badges.slice(0, 3);
}

async function enrichItemMetadataAsync(item, extra = {}) {
  if (!item || isAiShortItem(item) || isAiShortId(item.id)) return null;
  const needsScrape =
    isRawSceneTitle(item.title) ||
    !item.poster_url ||
    !item.backdrop_url ||
    !(Array.isArray(item.specBadges) && item.specBadges.length);
  if (!needsScrape) return null;
  try {
    const res = await apiPost('/api/media/resolve-meta', {
      id: item.id || '',
      raw_title: item.title || '',
      file_name: item.rawName || extra.fileName || '',
      source_kind: extra.sourceKind || item.hubReplay?.kind || '',
      provider: extra.provider || item.hubReplay?.provider || '',
      url: extra.url || item.hubReplay?.share_url || item.hubReplay?.magnet || '',
      quality_hint: extra.qualityHint || item.qualityTag || '',
    });
    const meta = res?.meta || res?.resolved_meta;
    if (!res?.ok || !meta) return null;
    applyResolvedMetaToItem(item, meta);
    if (state.player.open && state.player.detail?.item === item) {
      updatePlayerHeader();
    }
    const cwIdx = state.continueWatching.findIndex((c) => c.id === item.id);
    if (cwIdx >= 0) {
      applyResolvedMetaToItem(state.continueWatching[cwIdx], meta);
      saveLocalJson('cinema_cw_v2', state.continueWatching);
      if (!state.player.open && (state.view === 'home' || state.view === 'library')) {
        syncContinueWatchingInPlace();
      }
    }
    return meta;
  } catch {
    return null;
  }
}

const brokenCwHealAttempted = new Set();
async function rehealBrokenCwCover(id) {
  if (!id || brokenCwHealAttempted.has(id)) return;
  const entry = (state.continueWatching || []).find((x) => x.id === id);
  if (!entry || isAiShortItem(entry) || isAiShortId(id)) return;
  brokenCwHealAttempted.add(id);
  try {
    const res = await apiPost('/api/media/resolve-meta', {
      id: entry.id || '',
      raw_title: entry.title || '',
      file_name: entry.rawName || entry.title || '',
      source_kind: entry.hubReplay?.kind || '',
      provider: entry.hubReplay?.provider || '',
      url: entry.hubReplay?.share_url || entry.hubReplay?.magnet || '',
      quality_hint: entry.qualityTag || '',
    });
    const meta = res?.meta || res?.resolved_meta;
    if (!res?.ok || !meta || (!meta.backdrop_url && !meta.poster_url)) return;
    const oldBg = entry.backdrop_url || '';
    const oldPoster = entry.poster_url || '';
    if (meta.backdrop_url === oldBg && meta.poster_url === oldPoster) return;
    applyResolvedMetaToItem(entry, meta, { forceCover: true });
    entry._metaResolvedAt = Date.now();
    saveLocalJson('cinema_cw_v2', state.continueWatching);
    if (!state.player.open && (state.view === 'home' || state.view === 'library')) {
      syncContinueWatchingInPlace();
    }
  } catch {
    // non-fatal
  }
}

let cwHydrateRunning = false;
async function hydrateContinueWatchingMetadata() {
  if (cwHydrateRunning || !state.continueWatching?.length) return;
  const now = Date.now();
  const targets = state.continueWatching.filter((c) => {
    if (isAiShortItem(c) || isAiShortId(c.id)) return false;
    const raw = isRawSceneTitle(c.title);
    if (raw) return true;
    const recentlyChecked = Number(c._metaResolvedAt || 0) > now - 12 * 3600 * 1000;
    if (recentlyChecked) return false;
    return (!c.backdrop_url && !c.poster_url) || !(Array.isArray(c.specBadges) && c.specBadges.length);
  });
  if (!targets.length) return;
  cwHydrateRunning = true;
  try {
    const res = await apiPost('/api/media/resolve-meta', {
      items: targets.slice(0, 16).map((c) => ({
        id: c.id || '',
        raw_title: c.title || '',
        file_name: c.rawName || c.title || '',
        source_kind: c.hubReplay?.kind || '',
        provider: c.hubReplay?.provider || '',
        url: c.hubReplay?.share_url || c.hubReplay?.magnet || '',
        quality_hint: c.qualityTag || '',
      })),
    });
    const rows = Array.isArray(res?.results) ? res.results : [];
    if (!res?.ok || !rows.length) return;
    let changed = false;
    rows.forEach((row, idx) => {
      const target = targets[idx];
      const meta = row?.meta || row;
      const entryId = row?.id || target?.id;
      if (!entryId || !meta) return;
      const entry = state.continueWatching.find((x) => x.id === entryId);
      if (!entry) return;
      const before = JSON.stringify([entry.title, entry.poster_url, entry.backdrop_url, entry.episodeLabel, entry.specBadges, entry.matchedCardId]);
      applyResolvedMetaToItem(entry, meta);
      entry._metaResolvedAt = Date.now();
      const after = JSON.stringify([entry.title, entry.poster_url, entry.backdrop_url, entry.episodeLabel, entry.specBadges, entry.matchedCardId]);
      if (before !== after) changed = true;
    });
    saveLocalJson('cinema_cw_v2', state.continueWatching);
    if (changed) {
      if (!state.player.open && (state.view === 'home' || state.view === 'library')) {
        syncContinueWatchingInPlace();
      }
    }
  } catch {
    // non-fatal
  } finally {
    cwHydrateRunning = false;
  }
}

function recordLocalContinueWatching(item, positionSec, durationSec, episodeIdx = 0, episodeLabel = '', stream = null, { flush = false } = {}) {
  if (!state.settings.rememberProgress || !item?.id || !Number.isFinite(positionSec) || positionSec < 2) {
    return;
  }
  const prev = state.continueWatching.find((x) => x.id === item.id);
  const dur = Number.isFinite(durationSec) && durationSec > 10 ? durationSec : 600;
  const pct = Math.max(2, Math.min(100, (positionSec / dur) * 100));
  const specBadges = extractStreamSpecBadges(item, stream);
  const finalBadges = specBadges.length ? specBadges : (prev?.specBadges || []);
  const exactAiShort = isAiShortItem(item) || isAiShortId(item.id);
  const rawHubReplay = exactAiShort ? null : (item.hubReplay || prev?.hubReplay || null);
  let finalHubReplay = rawHubReplay ? { ...rawHubReplay } : null;
  if (finalHubReplay && finalHubReplay.kind === 'pansou') {
    const selFile = stream?._selectedCloudFile || null;
    if (selFile?.fid) {
      finalHubReplay.selected_file = {
        fid: selFile.fid,
        fid_token: selFile.fid_token || '',
        parent_dir_fid: selFile.parent_dir_fid || '0',
        name: selFile.name || '',
      };
    }
    const epMatch = String(episodeLabel || item.episodeLabel || prev?.episodeLabel || '').match(/(\d{1,4})/);
    if (epMatch) {
      finalHubReplay.episode = Number(epMatch[1]);
    }
  }
  const entry = {
    id: item.id,
    kind: item.kind || prev?.kind || 'movie',
    title: (!isRawSceneTitle(item.title) || !prev?.title) ? item.title : prev.title,
    rawName: item.rawName || prev?.rawName || '',
    year: item.year || prev?.year || null,
    rating: item.rating ?? prev?.rating ?? null,
    poster_url: item.poster_url || prev?.poster_url || null,
    backdrop_url: item.backdrop_url || prev?.backdrop_url || item.poster_url || prev?.poster_url || null,
    genres: item.genres?.length ? item.genres : (prev?.genres || []),
    overview: item.overview || prev?.overview || '',
    sourceLabel: item.sourceLabel || prev?.sourceLabel || '',
    qualityTag: item.qualityTag || prev?.qualityTag || '',
    specBadges: finalBadges,
    matchedCardId: exactAiShort ? null : (item.matchedCardId || prev?.matchedCardId || null),
    hubReplay: finalHubReplay,
    ...((aiShortMarker(item) || aiShortMarker(prev)) ? { ai_short: aiShortMarker(item) || aiShortMarker(prev) } : {}),
    episodeIdx: Math.max(0, Math.floor(Number(episodeIdx) || 0)),
    ...(state.player.detail?.item?.id===item.id&&stableEpisodeId(state.player.detail,episodeIdx)!=null
      ?{episodeId:stableEpisodeId(state.player.detail,episodeIdx)}:{}),
    episodeLabel: String(episodeLabel || item.episodeLabel || prev?.episodeLabel || ''),
    positionSec: Math.floor(positionSec),
    durationSec: Math.floor(dur),
    pct: Number(pct.toFixed(1)),
    updatedAt: Date.now(),
  };
  state.continueWatching = keepMigrationHistory([
    entry,
    ...state.continueWatching.filter((x) => x.id !== item.id),
  ],20);
  saveLocalJson('cinema_cw_v2', state.continueWatching);
  return schedulePersistUserState(flush);
}

function bindLibraryCwClear(scope = document) {
  $('#clearCwBtn', scope)?.addEventListener('click', () => {
    for (const row of state.continueWatching || []) deleteEpisodeProgressForMedia(row.id).catch(() => {});
    state.continueWatching = [];
    saveLocalJson('cinema_cw_v2', []);
    schedulePersistUserState(true, 'cw');
    if (!syncContinueWatchingInPlace()) renderLibrary();
    showToast('已清空继续观看记录');
  });
}

function syncContinueWatchingInPlace({ removedId = null } = {}) {
  if (state.view !== 'home' && state.view !== 'library') return false;
  const isLib = state.view === 'library';
  const slot = $(isLib ? '#libCwSlot' : '#homeCwSlot');
  if (!slot) return false;

  const items = state.continueWatching || [];
  if (!items.length) {
    slot.innerHTML = '';
    return true;
  }

  // Fast surgical removal: delete only the single card node so Hero, sibling cards,
  // decoded images, and horizontal rail scrollLeft remain 100% untouched (zero jitter).
  if (removedId) {
    const targetCard = $$('.cw-card', slot).find((el) => el.dataset.quickPlay === removedId);
    if (targetCard) {
      targetCard.remove();
      return true;
    }
  }

  const prevTrack = $('.rail-track', slot);
  const prevScrollLeft = prevTrack ? prevTrack.scrollLeft : 0;
  const markup = renderContinueWatchingRail(items, { showClear: isLib });
  slot.innerHTML = isLib ? `<div class="library-continue-bleed">${markup}</div>` : markup;
  hydrateImages(slot);
  const nextTrack = $('.rail-track', slot);
  if (nextTrack && prevScrollLeft > 0) {
    nextTrack.scrollLeft = prevScrollLeft;
  }
  if (isLib) bindLibraryCwClear(slot);
  return true;
}

function renderLibraryFavoritesMarkup() {
  return `
      <div class="search-section-head">
        <span class="search-section-title">我的收藏 (${state.favorites.length})</span>
      </div>
      ${
        state.favorites.length
          ? `<div class="poster-grid" style="margin-bottom:36px">${state.favorites.map((c) => renderPosterCard(c)).join('')}</div>`
          : `<div class="empty-state-box" style="margin-bottom:36px">
               <h3>还没有收藏影片</h3>
               <p>在首页或影片详情页点击「+ 收藏」，打造你的专属观影清单</p>
               <button class="action-btn outline" data-nav-view="home">去发现好片</button>
             </div>`
      }
  `;
}

function renderLibraryLocalMarkup(localItems) {
  return `
      <div class="search-section-head">
        <span class="search-section-title">本地与私有片源 (${localItems.length})</span>
      </div>
      ${
        localItems.length
          ? `<div class="poster-grid">${localItems.map((c) => renderPosterCard(c)).join('')}</div>`
          : `<div class="empty-state-box">
               <h3>尚未挂载本地或 NAS 片库</h3>
               <p>支持本地文件夹、NAS SMB、WebDAV、Alist、Jellyfin / Emby 与扩展源自动刮削海报墙</p>
               <button class="action-btn" id="libAddSourceBtn">添加私有片源</button>
             </div>`
      }
  `;
}

function syncLibraryFavoritesInPlace() {
  if (state.view !== 'library') return false;
  const slot = $('#libFavSlot');
  if (!slot) return false;
  slot.innerHTML = renderLibraryFavoritesMarkup();
  hydrateImages(slot);
  return true;
}

function syncLibraryLocalInPlace() {
  if (state.view !== 'library') return false;
  const slot = $('#libLocalSlot');
  if (!slot) return false;
  const localItems = state.libraryData.items || [];
  slot.innerHTML = renderLibraryLocalMarkup(localItems);
  hydrateImages(slot);
  $('#libAddSourceBtn', slot)?.addEventListener('click', () => openProfilePage('servers'));
  return true;
}

function removeContinueWatching(id) {
  if (!id || !(state.continueWatching || []).some((x) => x.id === id)) return;
  deleteEpisodeProgressForMedia(id).catch(() => showToast('逐集记录删除未确认，请重试'));
  state.continueWatching = state.continueWatching.filter((x) => x.id !== id);
  saveLocalJson('cinema_cw_v2', state.continueWatching);
  schedulePersistUserState(true, 'cw');
  if (state.view === 'home' || state.view === 'library') {
    if (!syncContinueWatchingInPlace({ removedId: id })) {
      if (state.view === 'home') renderHome();
      else renderLibrary();
    }
  } else if (state.view === 'detail' && state.activeDetail?.item?.id === id) {
    renderDetailPage();
  }
}

function getSavedProgressSec(id) {
  const last = getLastWatchedEpisode(id);
  return last ? last.pos : 0;
}

// ==================== Card Lookup & Rendering ====================

const cardCache = new Map();
const AI_SHORT_VIEW = 'ai_short_drama';
const AI_SHORT_HASH = '#ai_short_drama';
let searchSuggest = null;
let searchSuggestContainer = null;
let searchIdleSnapshot = null;
let searchPredictionActive = false;
let searchIdleScrollSnapshot = null;
function aiShortMarker(card) {
  const source = card?.ai_short;
  if (!['confirmed', 'source_declared'].includes(source?.status)) return null;
  return { status: source.status, category: ['live_action','comic','animation','unknown'].includes(source.category) ? source.category : 'unknown',
    ...(['native_source','metadata_only','official_watch'].includes(source.availability)?{availability:source.availability}:{}) };
}
function isAiShortItem(card) {
  return /^ai-short:/i.test(String(card?.id || '')) || Boolean(aiShortMarker(card));
}
function isAiShortId(id) {
  if (!id) return false;
  return /^ai-short:/i.test(String(id))
    || isAiShortItem(cardCache.get(id))
    || (state.favorites || []).some(c => c.id === id && isAiShortItem(c))
    || (state.continueWatching || []).some(c => c.id === id && isAiShortItem(c));
}
function registerCards(cards) {
  for (const c of cards || []) {
    if (!c?.id) continue;
    const old = cardCache.get(c.id);
    cardCache.set(c.id, old?.ai_short && !c.ai_short ? { ...c, ai_short: old.ai_short } : c);
  }
}
async function fetchAiShortPage(params, signal) {
  const query = new URLSearchParams(params);
  const url = '/api/ai-short-dramas?' + query.toString();
  if (signal?.aborted) throw new DOMException('Cancelled','AbortError');
  if (isStaticWebRuntime()) return getStaticWebApi().get(url);
  const response = await fetch(url, { cache: 'no-store', signal });
  const result = await response.json();
  if (!response.ok) {
    const err = new Error(result?.error || ('HTTP ' + response.status));
    err.status = response.status;
    err.code = result?.error_code;
    throw err;
  }
  return result;
}
async function fetchBiroSearchSuggestions(params, signal) {
  // Only the same-origin local index or bundled static index can receive
  // keystrokes. Never use /api/search as the suggestion fallback.
  const url = '/api/search/suggest?' + new URLSearchParams(params).toString();
  if (signal?.aborted) throw new DOMException('Cancelled', 'AbortError');
  if (isStaticWebRuntime()) {
    const result = await getStaticWebApi().get(url);
    if (signal?.aborted) throw new DOMException('Cancelled', 'AbortError');
    return result;
  }
  const controller = new AbortController();
  const abort = () => controller.abort();
  signal?.addEventListener('abort', abort, { once: true });
  const timeout = setTimeout(abort, 5000);
  try {
    const response = await fetch(url, { cache: 'no-store', signal: controller.signal });
    if (!response.ok) throw new Error('HTTP ' + response.status);
    return await response.json();
  } finally {
    clearTimeout(timeout);
    signal?.removeEventListener('abort', abort);
  }
}
function onSelectSearchSuggestion(item) {
  const prior = cardCache.get(item.id);
  registerCards([{ ...prior, ...item, kind: item.kind || prior?.kind || 'movie' }]);
  pushSearchHistory(item.title);
  return openDetail(item.kind || 'movie', item.id, { fromSearch: true, exactRequested: true });
}
function resolveSearchSuggestionCover(item) {
  const safeLocal=raw=>typeof raw==='string'&&(raw.startsWith('/api/img?')||raw.startsWith('/assets/'))&&!raw.startsWith('//')&&!/[\u0000-\u001f]/u.test(raw)&&!raw.includes('..');
  if(safeLocal(item.cover_url)&&(!isStaticWebRuntime()||item.cover_url.startsWith('/assets/')))return item.cover_url;
  const prior=cardCache.get(item.id);
  if(!prior||prior.id!==item.id||prior.kind!==item.kind||!prior.poster_url)return '';
  const raw=prior.poster_url;
  if(isStaticWebRuntime())return raw.startsWith('/assets/')&&safeLocal(raw)?raw:'';
  if(safeLocal(raw))return raw;
  try{
    const url=new URL(raw);if(!['http:','https:'].includes(url.protocol)||url.username||url.password||url.hash)return '';
    const proxy=imgProxy(raw,{w:180});return safeLocal(proxy)?proxy:'';
  }catch{return '';}
}
function measureSearchPredictionSlot() {
  const slot=$('#searchRecommendationSlot'),idle=$('#searchIdlePicks'),body=$('#searchBody');
  if(!slot||!idle||!body)return;
  // The idle list always occupies its original layout, even while invisible.
  // Predictions fill only the visible intersection of that same fixed slot with
  // the old scrolling body; the last suggestion can be reached by inner scrolling
  // even where the mobile island clips the lower part of the old recommendation list.
  const r=slot.getBoundingClientRect(),viewport=body.getBoundingClientRect();
  const top=Math.max(0,viewport.top-r.top);
  const end=Math.min(r.bottom,viewport.bottom);
  const visible=Math.max(0,end-Math.max(r.top,viewport.top));
  for(const [key,value] of [['--prediction-visible-top',top],['--prediction-visible-height',visible]]){
    const size=`${value.toFixed(2)}px`;if(slot.style.getPropertyValue(key)!==size)slot.style.setProperty(key,size);
  }
}
function syncSearchPredictionRegion(phase='idle') {
  const region=$('#searchRecommendationRegion'),body=$('#searchBody'),idle=$('#searchIdlePicks');
  const active=phase!=='idle';
  if(active&&!searchPredictionActive&&body&&idle)searchIdleScrollSnapshot={body:body.scrollTop,idle:idle.scrollTop};
  if(active&&!searchIdleScrollSnapshot&&body&&idle)searchIdleScrollSnapshot={body:body.scrollTop,idle:idle.scrollTop};
  if(region&&idle){
    region.dataset.predictionActive=String(active);measureSearchPredictionSlot();
    idle.inert=active;idle.setAttribute('aria-hidden',String(active));
    const title=$('#searchRecommendationTitle');if(title)title.textContent=active?'搜索预测':'热榜与个性随机精选';
    const hint=$('#searchRecommendationHint');if(hint)hint.style.visibility=active?'hidden':'';
    const shuffle=$('#shuffleSearchIdleBtn');if(shuffle)shuffle.disabled=active;
    if(!active&&searchPredictionActive&&searchIdleScrollSnapshot){
      body.scrollTop=searchIdleScrollSnapshot.body;idle.scrollTop=searchIdleScrollSnapshot.idle;
    }
  }
  if(!active)searchIdleScrollSnapshot=null;
  searchPredictionActive=active;
}
function getSearchIdleSnapshot(){
  const scope=state.view===AI_SHORT_VIEW?AI_SHORT_VIEW:'all';
  if(!searchIdleSnapshot||searchIdleSnapshot.scope!==scope){
    searchIdleSnapshot={scope,...buildSearchIdleSuggestions()};
  }else if(!searchIdleSnapshot.picks.length&&!searchPredictionActive){
    // If the first compact view opened before catalog warmup, fill once when it arrives.
    const fresh=buildSearchIdleSuggestions();if(fresh.picks.length)searchIdleSnapshot={scope,...fresh};
  }
  return searchIdleSnapshot;
}
function initSearchSuggestions() {
  if (searchSuggest) return;
  const input = $('#searchInput'), container = $('#searchSuggest');
  if (!input || !container) return;
  searchSuggestContainer=container;
  const searchBody=$('#searchBody');
  searchBody?.addEventListener('scroll',measureSearchPredictionSlot,{passive:true});
  searchBody?.addEventListener('touchstart',()=>{if(document.body.classList.contains('biro-mobile'))$('#searchInput')?.blur();},{passive:true});
  if(typeof ResizeObserver==='function'&&searchBody){
    const predictorResize=new ResizeObserver(()=>measureSearchPredictionSlot());predictorResize.observe(searchBody);
  }
  searchSuggest = createSearchSuggest({
    input, container,
    fetchSuggestions: fetchBiroSearchSuggestions,
    onSelect: onSelectSearchSuggestion,
    scope: state.view === AI_SHORT_VIEW ? AI_SHORT_VIEW : 'all',
    available: () => ['compact', 'expanded'].includes(state.searchPhase),
    filterLowQuality: () => state.settings.filterLowQuality !== false,
    debounceMs: 180, limit:25,
    resolveCover: resolveSearchSuggestionCover,
    onStateChange:syncSearchPredictionRegion,
  });
}
function syncAiShortHash(view, previousView) {
  if (typeof window === 'undefined') return;
  const url = new URL(window.location.href);
  if (view === AI_SHORT_VIEW) {
    if (url.hash !== AI_SHORT_HASH) {
      url.hash = AI_SHORT_HASH;
      window.history.replaceState(window.history.state, '', url);
    }
  } else if (previousView === AI_SHORT_VIEW && url.hash === AI_SHORT_HASH) {
    url.hash = '';
    window.history.replaceState(window.history.state, '', url);
  }
}
function exactAiShortDetail(res, id) {
  if (res?.ok === false) throw new Error(res.error || 'AI 短剧专属片源不可用');
  const detail = res?.detail || res;
  if (!detail?.item || detail.item.id !== id) throw new Error('AI 短剧索引已失效，请回专区刷新；不会匹配其他同名影片');
  let evidence = detail.item.ai_short || detail.ai_short || res?.ai_short;
  if (!aiShortMarker({ ai_short: evidence })) throw new Error('该条目不再具有明确 AI 来源标注，请回专区刷新');
  // Backward compatibility for an older exact-native response: only existing
  // actual streams permit native playback; never infer a new stream from metadata.
  if(!evidence.availability&&(detail.streams?.length||detail.episodes?.some(e=>e.streams?.length))) evidence={...evidence,availability:'native_source'};
  const normalized=normalizeAiShortItem({...detail.item,ai_short:evidence});
  if(!normalized)throw new Error('该条目未返回有效的AI创作来源证据');
  detail.item=normalized;
  if(normalized.ai_short.availability!=='native_source'){
    detail.streams=[];
    detail.episodes=(detail.episodes||[]).map(ep=>({...ep,streams:[]}));
  }
  // Never merge generic title-matched premium sources into a dedicated identity.
  detail._hubStreams = [];
  detail._priorityPolicy = res?.priority_policy || '4k_first';
  detail._aiShortExact = true;
  detail._deepEnriched = true;
  registerCards([detail.item]);
  return detail;
}

function renderPosterCard(card) {
  registerCards([card]);
  const ratingBadge =
    card.rating && card.rating > 0
      ? `<span class="spec-badge rating">★ ${Number(card.rating).toFixed(1)}</span>`
      : '';
  const rightBadgeText =
    card.sub_category && card.sub_category.length <= 6
      ? card.sub_category
      : card.runtime && card.runtime.length <= 8
        ? card.runtime
        : KIND_LABELS[card.kind] || '';
  const rightBadge = rightBadgeText ? `<span class="spec-badge">${esc(rightBadgeText)}</span>` : '';

  const subParts = [];
  if (card.year) subParts.push(card.year);
  if (card.region) subParts.push(card.region);
  else if (card.genres?.length) subParts.push(card.genres.slice(0, 2).join(' · '));
  const posterSrc = card.poster_url ? imgProxy(card.poster_url) : '';

  return `
    <article class="poster-card" data-open-detail="${esc(card.id)}" data-kind="${esc(card.kind || 'movie')}">
      <div class="poster-frame" data-cover-state="${posterSrc?'loading':'missing'}" aria-busy="${!!posterSrc}">
        <div class="poster-fallback-art">
          <div class="poster-fallback-title">${esc(card.title)}</div>
          <div class="poster-cover-status" aria-hidden="true">
            <svg viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="4" width="16" height="16" rx="3"></rect><path d="m5 16 4-4 3 3 3-4 4 5"></path><circle cx="9" cy="9" r="1"></circle></svg>
            <span data-cover-status>${posterSrc?'封面加载中':'暂无封面'}</span>
          </div>
        </div>
        ${
          posterSrc
            ? `<img class="poster-img" src="${esc(posterSrc)}" alt="${esc(card.title)}" loading="lazy" decoding="async" />`
            : ''
        }
        <div class="poster-top-badges">
          <div>${ratingBadge}</div>
          <div>${rightBadge}</div>
        </div>
      </div>
      <div class="poster-meta">
        <div class="poster-title">${esc(card.title)}</div>
        <div class="poster-sub">${esc(subParts.join(' · ') || card.source_label || '高清正片')}</div>
      </div>
    </article>
  `;
}

// Compact 16:9 Landscape Continue-Watching Card (Takes half the height, zero clutter!)
function renderContinueWatchingRail(items, { showClear = false } = {}) {
  if (!items?.length) return '';
  registerCards(items);
  const railId = `cw_${Math.random().toString(36).slice(2, 7)}`;
  return `
    <section class="rail-section cw-rail-section">
      <div class="rail-header">
        <div class="rail-title-group">
          <h2 class="rail-title" style="font-size:18px">继续观看</h2>
          <span class="rail-subtitle">点击即刻续播</span>
        </div>
        ${
          showClear
            ? `<button class="rail-more-btn" id="clearCwBtn">清空记录</button>`
            : `<button class="rail-more-btn" data-nav-view="library">全部记录 ›</button>`
        }
      </div>
      <div class="rail-scroller-wrap">
        <button class="rail-arrow left frosted" data-scroll-rail="${railId}" data-dir="-1" aria-label="向左滚动">${SVG_CHEVRON_L}</button>
        <div class="rail-track" id="${railId}" style="padding-top:8px;padding-bottom:12px">
          ${items
            .map((c) => {
              const primaryImg = c.backdrop_url || c.poster_url || '';
              const fallbackImg = c.poster_url && c.poster_url !== primaryImg ? c.poster_url : '';
              const bgSrc = imgProxy(primaryImg);
              const fbSrc = fallbackImg ? imgProxy(fallbackImg) : '';
              const pct = Math.max(3, Math.min(100, c.pct || 5));
              const badges = Array.isArray(c.specBadges) && c.specBadges.length
                ? c.specBadges.slice(0, 3)
                : extractStreamSpecBadges(c, null);
              const badgesHtml = badges.length
                ? `<div class="cw-badges">${badges
                    .map((b) => {
                      const isAccent = /4K|DV|HDR|原盘/i.test(b);
                      return `<span class="cw-badge${isAccent ? ' accent' : ''}">${esc(b)}</span>`;
                    })
                    .join('')}</div>`
                : '';
              const isSyntheticHub = /^(pansou|magnet|hub|emby):/i.test(String(c.id || ''));
              const detailId = !isSyntheticHub ? c.id : (c.matchedCardId || '');
              const detailBtnHtml = detailId
                ? `<button class="cw-detail-btn" data-cw-detail="${esc(detailId)}" ${isImportedMigrationHistory(c) ? `data-migration-review-id="${esc(c.id)}"` : ''} data-kind="${esc(c.kind || 'movie')}" aria-label="影片详情">详情</button>`
                : '';
              return `
                <article class="cw-card" data-quick-play="${esc(c.id)}" data-kind="${esc(c.kind || 'movie')}">
                  <div class="cw-frame">
                    <div class="poster-fallback-art"><div class="poster-fallback-title" style="font-size:12px">${esc(c.title)}</div></div>
                    ${bgSrc ? `<img class="poster-img" src="${esc(bgSrc)}"${fbSrc ? ` data-fallback-src="${esc(fbSrc)}"` : ''} data-cw-cover-id="${esc(c.id)}" alt="${esc(c.title)}" loading="lazy" />` : ''}
                    <div class="cw-scrim"></div>
                    ${badgesHtml}
                    ${detailBtnHtml}
                    <button class="cw-remove-btn" data-remove-cw="${esc(c.id)}" aria-label="移除">✕</button>
                    <div class="cw-info-overlay">
                      <div class="cw-title">${esc(c.title)}</div>
                      <div class="cw-time">${isImportedMigrationHistory(c) ? '旧版待核对 · ' : ''}${c.episodeLabel ? `${esc(c.episodeLabel)} · ` : ''}看到 ${formatTime(c.positionSec || 0)}</div>
                    </div>
                    <div class="cw-play-mini">${SVG_PLAY}</div>
                    <div class="poster-progress"><span style="width:${pct}%"></span></div>
                  </div>
                </article>`;
            })
            .join('')}
        </div>
        <button class="rail-arrow right frosted" data-scroll-rail="${railId}" data-dir="1" aria-label="向右滚动">${SVG_CHEVRON_R}</button>
      </div>
    </section>
  `;
}

function renderRail(title, subtitle, cards, { moreView = null } = {}) {
  if (!cards?.length) return '';
  const railId = `rail_${Math.random().toString(36).slice(2, 8)}`;
  return `
    <section class="rail-section">
      <div class="rail-header">
        <div class="rail-title-group">
          <h2 class="rail-title">${esc(title)}</h2>
          ${subtitle ? `<span class="rail-subtitle">${esc(subtitle)}</span>` : ''}
        </div>
        ${
          moreView
            ? `<button class="rail-more-btn" data-nav-view="${esc(moreView)}">查看全部 ›</button>`
            : ''
        }
      </div>
      <div class="rail-scroller-wrap">
        <button class="rail-arrow left frosted" data-scroll-rail="${railId}" data-dir="-1" aria-label="向左滚动">${SVG_CHEVRON_L}</button>
        <div class="rail-track" id="${railId}">
          ${cards.map((c) => renderPosterCard(c)).join('')}
        </div>
        <button class="rail-arrow right frosted" data-scroll-rail="${railId}" data-dir="1" aria-label="向右滚动">${SVG_CHEVRON_R}</button>
      </div>
    </section>
  `;
}

// ==================== Living Multi-Channel Hero Deck (Personalized · Hot · Spotlight · Random) ====================

const heroSeenIds = [];
function pickWeightedFromPool(pool, usedIds, usedTitles, predicate = null) {
  const candidates = [];
  for (const item of pool || []) {
    if (!item?.id || !(item.backdrop_url || item.poster_url)) continue;
    if (isDislikedCard(item)) continue;
    const nk = normTasteTitle(item.title);
    if (usedIds.has(item.id) || (nk && usedTitles.has(nk))) continue;
    if (predicate && !predicate(item)) continue;
    const tasteScore = scoreCardByTaste(item);
    // Exponential weight: liked traits surge forward, disliked traits drop dramatically
    const w0 = Math.max(0.05, Math.exp(Math.max(-140, Math.min(120, tasteScore)) / 42));
    // Recently shown titles are strongly demoted so every "换一批" surfaces genuinely new films
    const w = heroSeenIds.includes(item.id) ? w0 * 0.02 : w0;
    candidates.push({ item, nk, w });
  }
  if (!candidates.length) return null;
  let totalW = 0;
  for (const c of candidates) totalW += c.w;
  let r = Math.random() * totalW;
  let chosen = candidates[candidates.length - 1];
  for (const c of candidates) {
    r -= c.w;
    if (r <= 0) {
      chosen = c;
      break;
    }
  }
  usedIds.add(chosen.item.id);
  if (chosen.nk) usedTitles.add(chosen.nk);
  return chosen.item;
}

function getHeroFullPool(d) {
  return [
    ...(state.reco?.items || []),
    ...(d?.hero || []),
    ...(d?.hot_all || []),
    ...(d?.movies || []),
    ...(d?.series || []),
    ...(d?.cn_anime || []),
    ...(d?.jp_anime || []),
    ...(d?.variety || []),
  ];
}

function buildDynamicHeroDeck({ fresh = false } = {}) {
  const d = state.discover;
  if (!d) return [];
  if (!fresh && state.heroDeck?.length >= 5) {
    state.heroDeck = state.heroDeck.filter((h) => !isDislikedCard(h?.item));
    const topReco = state.reco?.items?.find(
      (c) => c?.poster_url && !isDislikedCard(c) && !state.heroDeck.some((h) => h.item.id === c.id)
    );
    if (topReco && !state.heroDeck.some((h) => h.channelKey === 'reco')) {
      const idx = Math.min(1, state.heroDeck.length - 1);
      if (idx !== state.heroIdx && idx >= 0) {
        state.heroDeck[idx] = {
          item: topReco,
          channelKey: 'reco',
          channelLabel: state.reco.is_personalized ? '猜你喜欢 · 为你定制' : '猜你喜欢 · 精选推荐',
        };
      }
    }
    if (state.heroDeck.length >= 4) return state.heroDeck;
  }

  const usedIds = new Set();
  const usedTitles = new Set();
  const takeOne = (pool, predicate = null) =>
    pickWeightedFromPool(pool, usedIds, usedTitles, predicate);

  const spotlightPool = d.hero || [];
  const recoPool = state.reco?.items?.length ? state.reco.items : (d.hot_all || []).slice(4, 24);
  const hotPool = d.hot_all?.length ? d.hot_all : [...(d.series || []), ...(d.movies || [])];
  const animePool = [...(d.cn_anime || []), ...(d.jp_anime || []), ...(d.anime || [])];
  const fullRandomPool = [
    ...(d.movies || []),
    ...(d.series || []),
    ...(d.cn_anime || []),
    ...(d.jp_anime || []),
    ...(d.variety || []),
    ...(d.hot_all || []),
  ];

  const deck = [];
  const pushSlide = (item, channelKey, channelLabel) => {
    if (item) deck.push({ item, channelKey, channelLabel });
  };

  const widescreenSpotlights = spotlightPool.filter(
    (x) => x.backdrop_url && x.backdrop_url !== x.poster_url
  );
  // Open with a taste-weighted 16:9 widescreen cinema backdrop (paired with its floating glass poster card!),
  // followed by personalized, live hot, anime & random slides!
  pushSlide(
    takeOne(widescreenSpotlights) || takeOne(spotlightPool) || takeOne(recoPool),
    'spotlight',
    '焦点巨幕 · 4K 臻选'
  );
  pushSlide(
    takeOne(recoPool),
    'reco',
    state.reco?.is_personalized ? '猜你喜欢 · 个性推荐' : '猜你喜欢 · 口碑精选'
  );

  pushSlide(takeOne(hotPool), 'hot', '全网热播 · 实时热度');
  pushSlide(takeOne(spotlightPool) || takeOne(recoPool), 'spotlight', '经典高分 · 影院必看');
  pushSlide(takeOne(animePool), 'anime', '人气动漫 · 当季热更');
  pushSlide(takeOne(fullRandomPool), 'random', '随机奇遇 · 发现好片');
  pushSlide(
    takeOne(fullRandomPool, (x) => (x.rating || 0) >= 7.2) || takeOne(fullRandomPool),
    'hot',
    '今日精选 · 高分佳作'
  );

  while (deck.length < 5) {
    const extra = takeOne(fullRandomPool);
    if (!extra) break;
    pushSlide(extra, 'random', '随机精选');
  }

  state.heroDeck = deck;
  state.heroIdx = 0;
  for (const s of deck) heroSeenIds.push(s.item.id);
  if (heroSeenIds.length > 60) heroSeenIds.splice(0, heroSeenIds.length - 60);
  return deck;
}

async function shuffleHeroBatch() {
  const btn = $('#heroShuffleBtn');
  btn?.classList.add('is-loading');
  state.reco.offset = (state.reco.offset + 12) % 60;
  try {
    await fetchPersonalizedReco({ resetOffset: false, silent: true });
  } catch {
    // fall back to local pools
  }
  btn?.classList.remove('is-loading');
  if (state.view !== 'home') return;
  buildDynamicHeroDeck({ fresh: true });
  updateHeroSlide('shuffle');
  startHeroAutoRotate();
  showToast('已切换全新一批焦点巨幕推荐', 1400);
}

function dismissHeroSlide(cardId) {
  const deck = getHeroDeck();
  const idx = deck.findIndex((s) => s?.item?.id === cardId);
  const targetIdx = idx >= 0 ? idx : state.heroIdx % Math.max(1, deck.length);
  const removed = deck[targetIdx];
  const card = removed?.item || cardCache.get(cardId);
  if (!card) return;

  const learnedTags = recordDislikeSignal(card);
  if (lastDislikeUndo) {
    lastDislikeUndo.slideSnapshot = removed;
    lastDislikeUndo.slideIdx = targetIdx;
  }

  // Remove dismissed slide from active Hero deck and backfill a fresh taste-weighted replacement
  if (idx >= 0) {
    deck.splice(idx, 1);
    const usedIds = new Set(deck.map((s) => s.item.id));
    const usedTitles = new Set(deck.map((s) => normTasteTitle(s.item.title)));
    const replacement = pickWeightedFromPool(getHeroFullPool(state.discover), usedIds, usedTitles);
    if (replacement) {
      deck.push({
        item: replacement,
        channelKey: 'reco',
        channelLabel: '已为你换新 · 偏好学习中',
      });
    }
    if (!deck.length) {
      buildDynamicHeroDeck({ fresh: true });
    } else {
      state.heroIdx = targetIdx % deck.length;
    }
    updateHeroSlide('dismiss');
    startHeroAutoRotate();
  }

  const msg = learnedTags.length
    ? `已减少「${learnedTags.join(' · ')}」同类推荐`
    : `已屏蔽「${card.title}」，算法已记录你的偏好`;
  showToast(msg, 4600, {
    actionLabel: '撤销',
    onAction: () => undoLastDislike(),
  });
}

function getHeroDeck() {
  return state.heroDeck?.length ? state.heroDeck : buildDynamicHeroDeck({ fresh: true });
}

let activeHeroPreload=null,activeHeroPreloadSrc='',heroGhostTimer=0;
function cancelHeroPreload(){
  if(activeHeroPreload&&!activeHeroPreload.complete)activeHeroPreload.removeAttribute('src');
  activeHeroPreload=null;activeHeroPreloadSrc='';
}
function stopHeroAutoRotate() {
  clearInterval(state.heroTimer);
  if(state.view!=='home'){cancelHeroPreload();clearTimeout(heroGhostTimer);heroGhostTimer=0;}
  state.heroTimer = null;
}

function startHeroAutoRotate() {
  stopHeroAutoRotate();
  if (state.settings.reducedMotion) return;
  state.heroTimer = setInterval(() => {
    if (state.view !== 'home' || document.hidden || document.body.classList.contains('modal-open') || state.heroHovered) return;
    const hero=$('.hero-section');if(!hero||window.scrollY>hero.offsetHeight+80)return;
    const deck = getHeroDeck();
    if (deck.length > 1) {
      const nextIdx = (state.heroIdx + 1) % deck.length;
      if (nextIdx === 0) {
        buildDynamicHeroDeck({ fresh: true });
        updateHeroSlide('shuffle');
      } else {
        state.heroIdx = nextIdx;
        updateHeroSlide('next');
      }
    }
  }, 8500);
}

function adaptHeroArtwork(heroSec) {
  if (!heroSec) return;
  const img = heroSec.querySelector('.hero-backdrop');
  const logoImg = heroSec.querySelector('.hero-clearlogo');
  if (logoImg) {
    const revealFallbackTitle = () => {
      logoImg.style.display = 'none';
      logoImg.nextElementSibling?.classList.remove('hidden');
    };
    if (logoImg.complete && logoImg.naturalWidth === 0) revealFallbackTitle();
    else logoImg.addEventListener('error', revealFallbackTitle, { once: true });
  }
  if (!img) return;
  const applyMode = () => {
    const nw = img.naturalWidth || 0;
    const nh = img.naturalHeight || 0;
    if (!nw || !nh) return;
    // True HD widescreen backdrop (>= 1.25 aspect & >= 900px wide) -> full-bleed crisp 100vh cinema!
    // Vertical poster or lower-res image -> ambient blurred cinema glow + razor-sharp right showcase poster!
    const isPortraitOrSmall = nw / nh < 1.25 || nw < 900;
    heroSec.classList.toggle('is-portrait-hero', isPortraitOrSmall);
    img.style.display = '';
    img.classList.add('loaded');
  };
  const onBackdropError = () => {
    const fb = img.dataset.fallbackSrc || '';
    if (fb && img.getAttribute('src') !== fb && !img.dataset.fallbackTried) {
      img.dataset.fallbackTried = '1';
      heroSec.classList.add('is-portrait-hero');
      img.style.display = '';
      img.src = fb;
      return;
    }
    heroSec.classList.add('is-portrait-hero');
  };
  if (img.complete && img.naturalWidth > 0) {
    applyMode();
  } else if (img.complete && img.naturalWidth === 0) {
    onBackdropError();
  } else {
    img.addEventListener('load', applyMode, { once: true });
    img.addEventListener('error', onBackdropError, { once: true });
  }
}

function preloadNextHeroSlide(deck) {
  if (document.hidden||state.view!=='home'||!deck||deck.length<2)return;
  const next = deck[(state.heroIdx + 1) % deck.length]?.item;
  if (!next) return;
  const url = imgProxy(next.backdrop_url || next.poster_url || '', { hero: true });
  if (url) {
    if(activeHeroPreloadSrc===url)return;
    cancelHeroPreload();
    const pre = new Image();activeHeroPreload=pre;activeHeroPreloadSrc=url;
    pre.decoding = 'async';pre.fetchPriority='low';
    pre.src = url;
  }
}

const SVG_NOT_INTERESTED = `<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"></circle><path d="M5.7 5.7 18.3 18.3"></path></svg>`;

function renderHeroMarkup(slide, deck, transition = {}) {
  const { prevBg = '', prevPortrait = '', prevWasPortrait = false, dir = 'init' } =
    typeof transition === 'string' ? { prevBg: transition, dir: 'next' } : (transition || {});
  const dirCls = state.settings.reducedMotion ? '' : `dir-${dir}`;
  const item = slide.item;
  registerCards([item]);
  const bg = imgProxy(item.backdrop_url || item.poster_url || '', { hero: true });
  const posterHd = imgProxy(item.poster_url || item.backdrop_url || '', { hero: true });
  const logo = item.clear_logo_url ? imgProxy(item.clear_logo_url, { hero: true }) : '';
  const fav = isFavorited(item.id);
  const genres = (item.genres || []).slice(0, 3).join(' · ');
  const resumeSec = getSavedProgressSec(item.id);
  const playLabel = resumeSec > 5 ? `继续播放 · ${formatTime(resumeSec)}` : '立即播放';

  return `
    <div class="hero-backdrop-wrap" data-hero-bg-src="${esc(bg)}" data-hero-poster-src="${esc(posterHd)}">
      ${prevBg && !state.settings.reducedMotion ? `<img class="hero-backdrop-prev ${dirCls} ${prevWasPortrait ? 'was-portrait' : ''}" src="${esc(prevBg)}" alt="" aria-hidden="true" />` : ''}
      ${bg ? `<img class="hero-backdrop ${dirCls}" src="${esc(bg)}" data-fallback-src="${esc(posterHd)}" alt="${esc(item.title)}" decoding="async" />` : ''}
      ${
        posterHd
          ? `<div class="hero-portrait-stage" aria-hidden="true">
               <img class="hero-portrait-img" src="${esc(posterHd)}" alt="" decoding="async" onerror="this.parentElement.style.display='none'" />
             </div>`
          : ''
      }
      <div class="hero-vignette"></div>
    </div>
    ${
      prevPortrait && !state.settings.reducedMotion
        ? `<div class="hero-portrait-card-prev ${dirCls}" aria-hidden="true">
             <img class="hero-portrait-img" src="${esc(prevPortrait)}" alt="" decoding="async" />
           </div>`
        : ''
    }
    ${
      posterHd
        ? `<div class="hero-portrait-card ${dirCls}" data-open-detail="${esc(item.id)}" data-kind="${esc(item.kind || 'movie')}">
             <img class="hero-portrait-img" src="${esc(posterHd)}" alt="${esc(item.title)}" decoding="async" onerror="this.parentElement.style.display='none'" />
           </div>`
        : ''
    }
    <div class="hero-content ${dirCls}">
      <div class="hero-channel-pill" data-ch="${esc(slide.channelKey || 'spotlight')}">
        <span class="hero-channel-dot" aria-hidden="true"></span>
        <span>${esc(slide.channelLabel || '焦点巨幕')}</span>
      </div>
      ${
        logo
          ? `<img class="hero-clearlogo" src="${esc(logo)}" alt="${esc(item.title)}" onerror="this.style.display='none';this.nextElementSibling.classList.remove('hidden')" />
             <h1 class="hero-title-fallback hidden">${esc(item.title)}</h1>`
          : `<h1 class="hero-title-fallback">${esc(item.title)}</h1>`
      }
      <div class="hero-meta-row">
        ${item.rating ? `<span class="spec-badge rating">★ ${Number(item.rating).toFixed(1)}</span>` : ''}
        ${[item.year, item.runtime, genres].filter(Boolean).length ? `<span>${esc([item.year, item.runtime, genres].filter(Boolean).join(' · '))}</span>` : ''}
        <span class="spec-badge">${esc(item.source_label || '多源高清')}</span>
      </div>
      <p class="hero-overview">${esc(item.overview || '精选高清影视正片，支持多源秒播、AI 超分与实时流畅补帧。')}</p>
      <div class="hero-actions">
        <button class="btn-primary-cinema" data-quick-play="${esc(item.id)}" data-kind="${esc(item.kind || 'movie')}">
          ${SVG_PLAY}<span>${esc(playLabel)}</span>
        </button>
        <button class="btn-secondary-cinema frosted" data-open-detail="${esc(item.id)}" data-kind="${esc(item.kind || 'movie')}">
          ${SVG_INFO}<span>详情</span>
        </button>
        <button class="btn-secondary-cinema frosted" data-toggle-fav="${esc(item.id)}">
          <span>${fav ? '✓ 已收藏' : '+ 收藏'}</span>
        </button>
        <button class="btn-secondary-cinema frosted hero-dislike-btn" data-hero-dislike="${esc(item.id)}">
          ${SVG_NOT_INTERESTED}<span>不感兴趣</span>
        </button>
        <button class="m-hero-more-btn frosted" data-hero-more="${esc(item.id)}" data-kind="${esc(item.kind || 'movie')}" aria-label="更多操作">
          <svg viewBox="0 0 24 24" width="18" height="18" fill="currentColor">
            <circle cx="6" cy="12" r="1.7"></circle>
            <circle cx="12" cy="12" r="1.7"></circle>
            <circle cx="18" cy="12" r="1.7"></circle>
          </svg>
        </button>
      </div>
    </div>
    ${
      deck.length > 1
        ? `<button class="hero-nav-arrow left" data-hero-step="-1" aria-label="上一部精选">${SVG_CHEVRON_L}</button>
           <button class="hero-nav-arrow right" data-hero-step="1" aria-label="下一部精选">${SVG_CHEVRON_R}</button>
           <div class="hero-controls-dock">
             <button class="hero-shuffle-btn" id="heroShuffleBtn">
               <svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-2.64-6.36L21 8"></path><path d="M21 3v5h-5"></path></svg>
               <span>换一批</span>
             </button>
             <div class="hero-dots">
              ${deck
                .map(
                  (_, i) =>
                    `<button class="hero-dot ${i === state.heroIdx ? 'active' : ''}" data-hero-idx="${i}" aria-label="焦点图 ${i + 1}"><span class="hero-dot-fill"></span></button>`
                )
                .join('')}
            </div>
          </div>`
        : ''
    }
    <button class="hero-scroll-cue" id="heroScrollCue" aria-label="向下探索片库">
      <span>探索片库</span>
      <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"></path></svg>
    </button>
  `;
}

function cleanupHeroTransitionGhosts(heroSec) {
  if (!heroSec) return;
  clearTimeout(heroGhostTimer);
  const ghosts=Array.from(heroSec.querySelectorAll('.hero-backdrop-prev, .hero-portrait-card-prev'));
  for(const ghost of ghosts)ghost.addEventListener('animationend',()=>ghost.remove(),{once:true});
  heroGhostTimer=ghosts.length?setTimeout(()=>{heroGhostTimer=0;for(const ghost of ghosts)ghost.remove();},900):0;
}

function updateHeroSlide(dir = 'next') {
  const heroSec = $('.hero-section');
  const deck = getHeroDeck();
  if (!heroSec || !deck.length) return;
  const wrap = heroSec.querySelector('.hero-backdrop-wrap');
  const prevBg = wrap?.dataset.heroBgSrc || '';
  const prevPortrait = wrap?.dataset.heroPosterSrc || '';
  const prevWasPortrait = heroSec.classList.contains('is-portrait-hero');
  const slide = deck[state.heroIdx % deck.length];
  const item = slide.item;
  // Predict portrait-only artwork synchronously to avoid any flash during cross-fade,
  // then confirm exact naturalWidth/naturalHeight in adaptHeroArtwork().
  const likelyPortrait = !item.backdrop_url || item.backdrop_url === item.poster_url;
  heroSec.classList.toggle('is-portrait-hero', likelyPortrait);
  heroSec.innerHTML = renderHeroMarkup(slide, deck, {
    prevBg,
    prevPortrait,
    prevWasPortrait,
    dir,
  });
  hydrateImages(heroSec);
  adaptHeroArtwork(heroSec);
  cleanupHeroTransitionGhosts(heroSec);
  preloadNextHeroSlide(deck);
  scheduleScrollChoreography();
}

function buildHomeRecoInnerMarkup() {
  const rec = state.reco;
  const fallbackList = (state.discover?.hot_all || state.discover?.series || []).filter((c) => !isDislikedCard(c));
  const items = rec.items.length ? rec.items.filter((c) => !isDislikedCard(c)) : fallbackList.slice(0, 12);
  const railId = 'rail_home_reco';
  const avoidTags = getAvoidTags(2);
  const personalized = Boolean(rec.is_personalized || hasPersonalTaste());

  const positivePills =
    rec.is_personalized && rec.reason_tags.length
      ? rec.reason_tags
          .filter((tag) => !['全网实时热度', '华语精选', '多源口碑'].includes(tag))
          .slice(0, 3)
          .map((tag) => `<span class="taste-tag-pill">偏好 · ${esc(tag)}</span>`)
      : [];
  const avoidPills = avoidTags.map((tag) => `<span class="taste-tag-pill avoid">已减少 · ${esc(tag)}</span>`);
  const allPills = [...positivePills, ...avoidPills].slice(0, 3);

  const tagsMarkup = allPills.length
    ? allPills.join('')
    : `<span class="rail-subtitle">多源实时热度融合 · 自动学习你的观影偏好</span>`;

  const trackMarkup = rec.loading
    ? `<div class="rail-track">${Array.from(
        { length: 7 },
        () =>
          `<div class="skel-poster-card"><div class="skel skel-poster-box"></div><div class="skel skel-bar" style="width:78%"></div><div class="skel skel-bar sm" style="width:50%"></div></div>`
      ).join('')}</div>`
    : `<div class="rail-track" id="${railId}">${items.map((c) => renderPosterCard(c)).join('')}</div>`;

  return `
    <div class="rail-header">
      <div class="rail-title-group">
        <h2 class="rail-title">猜你喜欢</h2>
        <div class="rail-actions-inline">${tagsMarkup}</div>
      </div>
      <div class="rail-actions-inline">
        <button class="rail-more-btn" id="btnRefreshReco">↻ 换一批</button>
        ${personalized ? `<button class="rail-more-btn" id="btnResetTaste">重置偏好</button>` : ''}
        <button class="rail-more-btn" data-nav-view="all">全部片库 ›</button>
      </div>
    </div>
    <div class="rail-scroller-wrap">
      <button class="rail-arrow left frosted" data-scroll-rail="${railId}" data-dir="-1" aria-label="向左滚动">${SVG_CHEVRON_L}</button>
      ${trackMarkup}
      <button class="rail-arrow right frosted" data-scroll-rail="${railId}" data-dir="1" aria-label="向右滚动">${SVG_CHEVRON_R}</button>
    </div>
  `;
}

function renderHomeRecoSlot() {
  const sec = $('#homeRecoSection');
  if (!sec) return;
  sec.innerHTML = buildHomeRecoInnerMarkup();
  hydrateImages(sec);
}

function buildHomeHotBoardInnerMarkup() {
  const d = state.discover || {};
  const activeTab = HOME_HOT_TABS.find((t) => t.id === state.homeHotTab) || HOME_HOT_TABS[0];
  const map = {
    hot_all: d.hot_all || [],
    series: d.series || [],
    cn_anime: d.cn_anime || [],
    jp_anime: d.jp_anime || [],
    movies: d.movies || [],
    variety: d.variety || [],
  };
  const cards = (map[activeTab.id] || d.hot_all || []).slice(0, 18);
  const railId = 'rail_home_hot';
  const srcCount=Number(d.quality_stats?.sources_queried)||0;
  const sourceStatus=d.source_status||d.quality_stats?.source_status;
  const sourceSummary=(srcCount?('本次查询 '+srcCount+' 个来源'):'聚合目录')+(d.stale?' · 上次目录':sourceStatus==='partial'?' · 部分来源暂不可用':'');

  return `
    <div class="rail-header" style="padding-bottom:10px">
      <div class="rail-title-group">
        <h2 class="rail-title">资源热榜</h2>
        <span class="rail-subtitle">${esc(sourceSummary)}</span>
      </div>
      <button class="rail-more-btn" id="homeHotMoreBtn" data-open-catalog="${esc(activeTab.navKind)}" data-open-sub="${esc(activeTab.navSub)}">查看全部 ›</button>
    </div>
    <div class="home-tabs-bar" id="homeHotTabsBar" data-glider-group role="tablist" aria-label="热榜分类">
      ${HOME_HOT_TABS.map(
        (t) =>
          `<button class="home-tab-chip ${t.id === activeTab.id ? 'active' : ''}" data-home-hot-tab="${esc(t.id)}">${esc(t.label)}</button>`
      ).join('')}
    </div>
    <div class="rail-scroller-wrap">
      <button class="rail-arrow left frosted" data-scroll-rail="${railId}" data-dir="-1" aria-label="向左滚动">${SVG_CHEVRON_L}</button>
      <div class="rail-track" id="${railId}">
        ${cards.map((c) => renderPosterCard(c)).join('')}
      </div>
      <button class="rail-arrow right frosted" data-scroll-rail="${railId}" data-dir="1" aria-label="向右滚动">${SVG_CHEVRON_R}</button>
    </div>
  `;
}

function renderHomeHotBoard() {
  const sec = $('#homeHotSection');
  if (!sec) return;
  const track = $('#rail_home_hot', sec);
  const tabsBar = $('#homeHotTabsBar', sec);
  if (track && tabsBar) {
    const d = state.discover || {};
    const activeTab = HOME_HOT_TABS.find((t) => t.id === state.homeHotTab) || HOME_HOT_TABS[0];
    const map = {
      hot_all: d.hot_all || [],
      series: d.series || [],
      cn_anime: d.cn_anime || [],
      jp_anime: d.jp_anime || [],
      movies: d.movies || [],
      variety: d.variety || [],
    };
    const cards = (map[activeTab.id] || d.hot_all || []).slice(0, 18);
    $$('[data-home-hot-tab]', tabsBar).forEach((b) => {
      b.classList.toggle('active', b.dataset.homeHotTab === activeTab.id);
    });
    syncSlidingGlider(tabsBar);
    const moreBtn = $('#homeHotMoreBtn', sec);
    if (moreBtn) {
      moreBtn.dataset.openCatalog = activeTab.navKind;
      moreBtn.dataset.openSub = activeTab.navSub;
    }
    track.innerHTML = cards.map((c) => renderPosterCard(c)).join('');
    track.scrollLeft = 0;
    hydrateImages(track);
    return;
  }
  sec.innerHTML = buildHomeHotBoardInnerMarkup();
  hydrateImages(sec);
  requestAnimationFrame(() => syncAllGliders(sec, { immediate: true }));
}

function buildHomeAnimeInnerMarkup() {
  const d = state.discover || {};
  const sub = state.homeAnimeSub || 'cn';
  const cards =
    sub === 'cn'
      ? d.cn_anime || d.anime || []
      : sub === 'jp'
        ? d.jp_anime || d.anime || []
        : d.anime || [];
  const subParam = sub === 'cn' ? '国漫' : sub === 'jp' ? '日漫' : '全部';
  const railId = 'rail_home_anime';

  return `
    <div class="rail-header">
      <div class="rail-title-group">
        <h2 class="rail-title">动漫精选</h2>
        <div class="inline-seg-pill" id="homeAnimeSegBar" data-glider-group>
          <button class="inline-seg-btn ${sub === 'cn' ? 'active' : ''}" data-home-anime-sub="cn">国漫</button>
          <button class="inline-seg-btn ${sub === 'jp' ? 'active' : ''}" data-home-anime-sub="jp">日漫</button>
          <button class="inline-seg-btn ${sub === 'all' ? 'active' : ''}" data-home-anime-sub="all">全部</button>
        </div>
      </div>
      <button class="rail-more-btn" id="homeAnimeMoreBtn" data-open-catalog="anime" data-open-sub="${esc(subParam)}">浏览全部动漫 ›</button>
    </div>
    <div class="rail-scroller-wrap">
      <button class="rail-arrow left frosted" data-scroll-rail="${railId}" data-dir="-1" aria-label="向左滚动">${SVG_CHEVRON_L}</button>
      <div class="rail-track" id="${railId}">
        ${cards.slice(0, 18).map((c) => renderPosterCard(c)).join('')}
      </div>
      <button class="rail-arrow right frosted" data-scroll-rail="${railId}" data-dir="1" aria-label="向右滚动">${SVG_CHEVRON_R}</button>
    </div>
  `;
}

function renderHomeAnimeSlot() {
  const sec = $('#homeAnimeSection');
  if (!sec) return;
  const track = $('#rail_home_anime', sec);
  const segBar = $('#homeAnimeSegBar', sec);
  if (track && segBar) {
    const d = state.discover || {};
    const sub = state.homeAnimeSub || 'cn';
    const cards =
      sub === 'cn'
        ? d.cn_anime || d.anime || []
        : sub === 'jp'
          ? d.jp_anime || d.anime || []
          : d.anime || [];
    const subParam = sub === 'cn' ? '国漫' : sub === 'jp' ? '日漫' : '全部';
    $$('[data-home-anime-sub]', segBar).forEach((b) => {
      b.classList.toggle('active', b.dataset.homeAnimeSub === sub);
    });
    syncSlidingGlider(segBar);
    const moreBtn = $('#homeAnimeMoreBtn', sec);
    if (moreBtn) moreBtn.dataset.openSub = subParam;
    track.innerHTML = cards.slice(0, 18).map((c) => renderPosterCard(c)).join('');
    track.scrollLeft = 0;
    hydrateImages(track);
    return;
  }
  sec.innerHTML = buildHomeAnimeInnerMarkup();
  hydrateImages(sec);
  requestAnimationFrame(() => syncAllGliders(sec, { immediate: true }));
}

function renderHome() {
  const main = $('#appMain');
  const d = state.discover;
  if (!d) {
    if(state.discoverError&&!state.discoverLoading){
      main.innerHTML=`<div class="page-shell"><div class="empty-state-box"><h3>${esc(state.discoverError||'发现加载失败')}</h3><button class="action-btn outline" id="btnRetryDiscover">重试</button></div></div>`;
      $('#btnRetryDiscover',main)?.addEventListener('click',()=>refreshDiscoverCatalog(true));
      return;
    }
    const skelCards = Array.from(
      { length: 7 },
      () =>
        `<div class="skel-poster-card"><div class="skel skel-poster-box"></div><div class="skel skel-bar" style="width:76%"></div><div class="skel skel-bar sm" style="width:52%"></div></div>`
    ).join('');
    main.innerHTML = `
      <div>
        <section class="skel-home-hero">
          <div class="skel" style="width:280px;height:44px;border-radius:12px"></div>
          <div class="skel" style="width:220px;height:16px"></div>
          <div class="skel" style="width:460px;max-width:85%;height:14px"></div>
          <div class="skel" style="width:360px;max-width:72%;height:14px"></div>
          <div style="display:flex;gap:12px;margin-top:8px">
            <div class="skel" style="width:136px;height:44px;border-radius:999px"></div>
            <div class="skel" style="width:96px;height:44px;border-radius:999px"></div>
            <div class="skel" style="width:96px;height:44px;border-radius:999px"></div>
          </div>
        </section>
        <div style="padding:18px 52px 8px"><div class="skel" style="width:160px;height:22px"></div></div>
        <div class="skel-rail">${skelCards}</div>
        <div style="padding:8px 52px"><div class="skel" style="width:160px;height:22px"></div></div>
        <div class="skel-rail">${skelCards}</div>
      </div>
    `;
    return;
  }

  const deck = getHeroDeck();
  const heroSlide = deck[state.heroIdx % Math.max(1, deck.length)];
  const cwRail = renderContinueWatchingRail(state.continueWatching);

  main.innerHTML = `
    <div class="view-enter">
      <section class="hero-section">
        ${heroSlide ? renderHeroMarkup(heroSlide, deck) : ''}
      </section>
      <div class="rails-wrap">
        <div id="homeCwSlot">${cwRail}</div>
        <section class="rail-section" id="homeRecoSection">${buildHomeRecoInnerMarkup()}</section>
        <section class="rail-section" id="homeHotSection">${buildHomeHotBoardInnerMarkup()}</section>
        <section class="rail-section" id="homeAnimeSection">${buildHomeAnimeInnerMarkup()}</section>
        ${renderRail('院线口碑影单','华语高分与全球精选影片', d.movies, { moreView: 'movie' })}
      </div>
    </div>
  `;
  hydrateImages(main);
  adaptHeroArtwork($('.hero-section', main));
  preloadNextHeroSlide(deck);
  startHeroAutoRotate();
  requestAnimationFrame(() => syncAllGliders(main, { immediate: true }));
}

// ==================== Full Paginated Multi-Source Faceted Catalog (`全部 / 电影 / 剧集 / 动漫 / 综艺`) ====================

function openCatalogView(kind, initialSub = '全部', { region = '全部', year = '全部', sort = 'hot', pushNav = true } = {}) {
  if (pushNav && state.view !== kind) {
    pushNavSnapshot();
  }
  const validKind = CATALOG_CONFIGS[kind] ? kind : 'all';
  const cfg = CATALOG_CONFIGS[validKind];
  state.catalog.kind = validKind;
  state.catalog.sub = cfg.subs.includes(initialSub) ? initialSub : '全部';
  state.catalog.region = region;
  state.catalog.year = year;
  state.catalog.sort = sort;
  state.catalog.sourceFilter = 'all';
  state.catalog.aiQuery = ''; state.catalog.aiRemoteSearch=null;
  state.catalog.page = 1;
  state.catalog.items = [];
  state.catalog.hasMore = false;
  state.catalog.drawerOpen = false;
  persistCatalogPrefs();
  setView(validKind, { preserveCatalog: true, keepNavStack: pushNav });
}

function catalogRequestKey(cat) {
  return JSON.stringify([cat.kind,cat.sub,cat.region,cat.year,cat.sort,
    state.settings.filterLowQuality!==false,cat.kind===AI_SHORT_VIEW?(cat.aiQuery||''):'',
    cat.kind===AI_SHORT_VIEW?(cat.sourceFilter||'all'):'']);
}
function providerRegistryFingerprint(sources) {
  return JSON.stringify((sources||[]).map(s=>[s.id,s.enabled,s.api_url,s.ai_short?.mode||'auto',s.ai_short?.category_hints||[]]).sort((a,b)=>String(a[0]).localeCompare(String(b[0]))));
}
function invalidateCatalogForProviderChange() {
  const cat=state.catalog;
  cat.reqSeq++;cat.aiController?.abort();cat.aiController=null;cat.catalogController?.abort();cat.catalogController=null;cat.aiRemoteSearch=null;
  cat.catalogKey=null;cat.catalogLoadedAt=0;cat.catalogSourceRevision=null;cat.aiSnapshotId=null;
  cat.items=[];cat.hasMore=false;cat.loading=false;cat.loadingMore=false;cat.catalogError='';cat.aiError='';
  cat.aiNeedsRefresh=false;cat.catalogStale=false;
  catalogLoadMoreObserver?.disconnect();
  // Provider removal/edition invalidates any previously returned home deck.
  state.discoverReqSeq++;state.discover=null;state.discoverLoading=false;state.discoverError='';
  state.heroDeck=[];stopHeroAutoRotate();cancelHeroPreload();
  clearTimeout(state.sourceRegistryRefreshTimer);
  state.sourceRegistryRefreshTimer=setTimeout(()=>refreshDiscoverCatalog(true),250);
}
function isAiRemoteSearchActive(cat=state.catalog) {
  const r=cat.aiRemoteSearch;
  return !!r&&r.query===cat.aiQuery&&r.source===(cat.sourceFilter||'all')&&r.category===cat.sub&&r.filterLowQuality===(state.settings.filterLowQuality!==false);
}
async function fetchAiCatalogPage(append = false) {
  const cat=state.catalog;
  if (state.view !== AI_SHORT_VIEW || cat.kind !== AI_SHORT_VIEW || (append && (!cat.hasMore || cat.loadingMore || cat.aiNeedsRefresh))) return;
  cat.aiController?.abort();
  const controller=new AbortController();
  cat.aiController=controller;
  const seq=++cat.reqSeq;
  const key=catalogRequestKey(cat);
  const retain=cat.catalogKey===key&&cat.items.length>0;
  const oldRevision=cat.catalogSourceRevision;
  const requestedPage=append ? cat.page+1 : 1;
  let appendedAiItems=null,updatedAiItems=[],previousAiItems=null;
  const isCurrent=()=>seq===cat.reqSeq && state.view===AI_SHORT_VIEW && cat.kind===AI_SHORT_VIEW && !controller.signal.aborted;
  if (append) {
    cat.loadingMore=true;
    renderCatalogPage({loadMoreOnly:true});
  } else {
    cat.loading=true;cat.loadingMore=false;
    if(!retain){cat.page=1;cat.items=[];cat.hasMore=false;cat.aiSourceStatus=null;cat.aiScanTruncated=false;}
    cat.aiError='';cat.aiNeedsRefresh=false;cat.catalogError='';cat.catalogStale=false;
    renderCatalogPage();
  }
  setTopLoading(true);
  try {
    const params={category:AI_SHORT_CATEGORY_KEYS[cat.sub]||'all',status:'all',source:cat.sourceFilter||'all',
      q:cat.aiQuery||'',region:cat.region,year:cat.year,sort:cat.sort,page:requestedPage,page_size:24,
      filter_low_quality:state.settings.filterLowQuality!==false};
    if (isAiRemoteSearchActive(cat)) {params.remote_search=true;if(cat.aiRemoteSearch.snapshotId)params.snapshot_id=cat.aiRemoteSearch.snapshotId;}
    if (append && cat.aiSnapshotId) params.snapshot_id=cat.aiSnapshotId;
    const raw=await fetchAiShortPage(params,controller.signal);
    if (!isCurrent()) return;
    const revision=raw?.source_revision??raw?.source_epoch??null;
    if(append&&oldRevision!=null&&revision!=null&&oldRevision!==revision){
      const e=new Error('片源配置已更新');e.status=409;throw e;
    }
    if(raw?.ok===true&&raw.source_status==='unavailable'){
      // Only retain an existing exact-query list when the server confirms that
      // the provider configuration has not changed. Never revive a revoked source.
      const keep=retain && oldRevision!=null && revision===oldRevision;
      cat.aiSourceStatus='unavailable';cat.hasMore=false;cat.catalogStale=keep;
      if(!keep){cat.aiSourceOptions=[];cat.items=[];cat.catalogKey=null;cat.aiAvailableYears=null;cat.aiAvailableRegions=null;cat.aiHasRatings=null;}
      cat.aiNeedsRefresh=keep;
      cat.sourcesQueried=Number(raw.sources_queried)||0;
      return;
    }
    const data=normalizeAiShortPage(raw,requestedPage);
    if(append&&cat.aiSnapshotId!==data.snapshot_id){
      const err=new Error('目录已更新');err.status=409;throw err;
    }
    if(!data.snapshot_id&&data.has_more){const err=new Error('分页缺少目录版本');err.status=409;throw err;}
    if(append){
      const priorById=new Map(cat.items.map(x=>[x.id,x]));
      cat.items=mergeAiShortItems(cat.items,data.items);
      appendedAiItems=cat.items.filter(x=>!priorById.has(x.id));
      // A repeated immutable-page ID cannot add a duplicate. If its trusted
      // evidence is upgraded, update just that existing card in place.
      updatedAiItems=cat.items.filter(x=>priorById.has(x.id)&&priorById.get(x.id)!==x);
    }else{
      // Only the SAME request/source generation may reuse existing elements.
      // Different filters or a source revocation always get a fresh grid.
      if(retain&&oldRevision!=null&&revision===oldRevision)previousAiItems=cat.items;
      cat.items=data.items;
    }
    cat.catalogKey=key;cat.catalogLoadedAt=Date.now();cat.catalogSourceRevision=revision;
    cat.catalogStale=raw.stale===true;cat.catalogError='';
    cat.page=requestedPage;cat.hasMore=data.has_more;cat.sourcesQueried=data.sources_queried||0;cat.filteredLq=0;
    cat.aiSourceStatus=data.source_status;cat.aiSourceOptions=data.source_options||[];
    cat.aiSnapshotId=data.snapshot_id;if(isAiRemoteSearchActive(cat))cat.aiRemoteSearch.snapshotId=data.snapshot_id;cat.aiScanTruncated=data.scan_truncated;cat.aiError='';cat.aiNeedsRefresh=false;
    cat.aiAvailableYears=Array.isArray(raw.available_years)?raw.available_years:null;
    cat.aiAvailableRegions=Array.isArray(raw.available_regions)?raw.available_regions:null;
    cat.aiHasRatings=typeof raw.has_ratings==='boolean'?raw.has_ratings:null;
    registerCards(data.items);
  } catch(err) {
    if(!isCurrent()) return;
    cat.aiError=err?.status===409||err?.status===410?'目录已更新，请刷新':'片库加载失败，请重试';
    if(err?.code==='snapshot_changed'||(err?.status===409&&!err?.code)){
      cat.items=[];cat.catalogKey=null;cat.catalogStale=false;cat.hasMore=false;cat.aiNeedsRefresh=true;cat.aiSnapshotId=null;
    }else if(retain){cat.catalogStale=true;cat.aiNeedsRefresh=true;cat.hasMore=false;}
    if(append&&(err?.status===409||err?.status===410)){cat.aiNeedsRefresh=true;cat.hasMore=false;}
  } finally {
    if(isCurrent()){
      cat.loading=false;cat.loadingMore=false;cat.aiController=null;
      setTopLoading(false);renderCatalogPage({appendedItems:append&&(appendedAiItems!==null||retain&&cat.items.length)?(appendedAiItems||[]):null,updatedItems:updatedAiItems,previousItems:previousAiItems});
    }
  }
}
async function fetchCatalogPage(append = false) {
  const cat = state.catalog;
  cat.catalogController?.abort();cat.catalogController=null;
  if (cat.kind === AI_SHORT_VIEW) return fetchAiCatalogPage(append);
  const controller=new AbortController();cat.catalogController=controller;
  const requestView=state.view;
  const seq = ++cat.reqSeq;
  const isCurrent=()=>seq===cat.reqSeq&&cat.catalogController===controller&&!controller.signal.aborted&&state.view===requestView;
  const key=catalogRequestKey(cat),retain=cat.catalogKey===key&&cat.items.length>0;
  const oldRevision=cat.catalogSourceRevision,oldPage=cat.page;
  cat.catalogError='';cat.catalogStale=false;
  let appendedItems = [];
  if (append) {
    cat.loadingMore = true;
    renderCatalogPage({ loadMoreOnly: true });
  } else {
    cat.loading = true;
    cat.loadingMore = false;
    cat.page = 1;
    if(!retain){cat.items=[];cat.hasMore=false;cat.catalogSourceStatus=null;}
    renderCatalogPage();
  }
  setTopLoading(true);

  try {
    const qs = new URLSearchParams({
      kind: cat.kind,
      sub: cat.sub,
      region: cat.region,
      year: cat.year,
      sort: cat.sort,
      // Retain the last committed page if navigation aborts this request.
      page: String(append ? oldPage + 1 : 1),
      filter_low_quality: state.settings.filterLowQuality ? 'true' : 'false',
    });
    const res = await apiGet(`/api/catalog?${qs.toString()}`,{signal:controller.signal});
    if (!isCurrent()) return;
    if(res?.ok!==true||!Array.isArray(res.catalog?.items))throw new Error('片库服务不可用');
    const data = res.catalog;
    const revision=data.source_revision??data.source_epoch??null;
    if(append&&oldRevision!=null&&revision!=null&&oldRevision!==revision){
      const e=new Error('片源配置已更新');e.status=409;throw e;
    }
    if(data.source_status==='changed'){
      cat.items=[];cat.catalogKey=null;cat.catalogSourceRevision=revision;cat.hasMore=false;cat.page=1;
      cat.catalogError='片源配置已更新，请刷新';cat.catalogSourceStatus='changed';cat.catalogStale=false;return;
    }
    if(data.source_status==='unavailable'){
      if(retain&&revision!=null&&revision===oldRevision){cat.catalogStale=true;cat.page=oldPage;}
      else{cat.items=[];cat.catalogKey=null;}
      cat.catalogSourceStatus='unavailable';cat.catalogError='片源暂不可用';cat.hasMore=false;
      return;
    }
    const incoming=data.items;
    if(append)cat.page=oldPage+1;
    cat.catalogKey=key;cat.catalogLoadedAt=Date.now();cat.catalogSourceRevision=revision;
    cat.catalogSourceStatus=data.source_status||null;cat.catalogStale=data.stale===true;
    registerCards(incoming);

    if (append) {
      const seen = new Set(cat.items.map((x) => x.id));
      for (const item of incoming) {
        if (!seen.has(item.id)) {
          seen.add(item.id);
          cat.items.push(item);
          appendedItems.push(item);
        }
      }
    } else {
      cat.items = incoming;
    }
    cat.hasMore = Boolean(data.has_more);
    cat.sourcesQueried = data.sources_queried || 0;
    cat.filteredLq = data.filtered_low_quality || 0;
  } catch(err) {
    if (!isCurrent()) return;
    cat.page=retain?oldPage:1;
    cat.catalogStale=retain;
    cat.catalogError=err?.status===409?'目录已更新，请刷新':'片库加载失败，请重试';
    cat.catalogRetryPage=append&&err?.status!==409?oldPage+1:1;
    if(err?.status===409){cat.hasMore=false;cat.items=[];cat.catalogKey=null;cat.catalogStale=false;cat.page=1;}
  } finally {
    if (isCurrent()) {
      cat.catalogController=null;
      cat.loading = false;
      cat.loadingMore = false;
      setTopLoading(false);
      if (CATALOG_CONFIGS[state.view]) {
        renderCatalogPage({ appendedItems: append&&!cat.catalogError ? appendedItems : null });
      }
    }
  }
}

function filterCatalogDisplayItems(items, sourceFilter) {
  const list = Array.isArray(items) ? items : [];
  if (!sourceFilter || sourceFilter === 'all') return list;
  if (sourceFilter === 'hd_clean') {
    return list.filter(c=>classifyResourceEvidence(c).isHdClean);
  }
  if (sourceFilter === 'high_score') {
    return list.filter((c) => Number(c.rating || 0) >= 7.5);
  }
  if (sourceFilter === 'completed') {
    return list.filter(c=>classifyResourceEvidence(c).isCompleted);
  }
  return list;
}

// Visual equality is independent of changing source confidence/progress fields.
// The article identity, its decoded artwork and focus survive same-key reorders.
function posterVisualIdentity(c){
  return JSON.stringify([c.id,c.kind,c.title,c.rating,c.sub_category,c.runtime,c.year,c.region,(c.genres||[]).slice(0,2),c.poster_url,c.source_label]);
}
function makePosterElement(card){
  const template=document.createElement('template');template.innerHTML=renderPosterCard(card).trim();return template.content.firstElementChild;
}
function patchPosterElement(node,card){
  const next=makePosterElement(card);if(!next)return;
  const oldFrame=node.querySelector('.poster-frame'),newFrame=next.querySelector('.poster-frame');
  const oldImg=oldFrame?.querySelector('img.poster-img'),newImg=newFrame?.querySelector('img.poster-img');
  const oldSrc=oldImg?.getAttribute('src')||'',newSrc=newImg?.getAttribute('src')||'';
  node.dataset.kind=next.dataset.kind;
  if(oldFrame&&newFrame&&oldSrc===newSrc){
    const oldTitle=oldFrame.querySelector('.poster-fallback-title'),newTitle=newFrame.querySelector('.poster-fallback-title');
    if(oldTitle&&newTitle)oldTitle.textContent=newTitle.textContent;
    if(oldImg&&newImg)oldImg.alt=newImg.alt;
    const oldBadges=oldFrame.querySelector('.poster-top-badges'),newBadges=newFrame.querySelector('.poster-top-badges');
    if(oldBadges&&newBadges)oldBadges.replaceWith(newBadges);
  }else if(oldFrame&&newFrame){oldFrame.replaceWith(newFrame);hydrateImages(node);}
  const oldMeta=node.querySelector('.poster-meta'),newMeta=next.querySelector('.poster-meta');
  if(oldMeta&&newMeta)oldMeta.replaceWith(newMeta);
}
function reconcileCatalogPosters(grid,cards,previous){
  const known=new Map(previous.map(c=>[c.id,c]));
  const nodes=new Map(Array.from(grid.querySelectorAll(':scope > .poster-card')).map(el=>[el.dataset.openDetail,el]));
  let cursor=grid.firstElementChild;const desired=new Set();
  for(const card of cards){
    if(desired.has(card.id))continue;desired.add(card.id);
    let el=nodes.get(card.id);
    if(el){
      if(!known.has(card.id)||posterVisualIdentity(known.get(card.id))!==posterVisualIdentity(card))patchPosterElement(el,card);
    }else{el=makePosterElement(card);if(!el)continue;}
    if(el!==cursor)grid.insertBefore(el,cursor);
    if(!nodes.has(card.id))hydrateImages(el);
    cursor=el.nextElementSibling;
  }
  for(const [id,el]of nodes)if(!desired.has(id))el.remove();
}
function renderCatalogPage({ loadMoreOnly = false, appendedItems = null, updatedItems = [], previousItems = null } = {}) {
  stopHeroAutoRotate();
  const main = $('#appMain');
  const cat = state.catalog;
  const cfg = CATALOG_CONFIGS[cat.kind] || CATALOG_CONFIGS.all;
  const isAiCatalog = cat.kind === AI_SHORT_VIEW;
  const srcFilter = cat.sourceFilter || 'all';
  const displayItems = isAiCatalog ? cat.items : filterCatalogDisplayItems(cat.items, srcFilter);
  const catalogSources = isAiCatalog ? [['all','全部片源'], ...(cat.aiSourceOptions||[]).map(s=>[s.id,s.label])] : CATALOG_SOURCE_FILTERS;
  const aiFacetDisabled = (type,value) => isAiCatalog && value !== '全部' && (
    type === 'region' ? Array.isArray(cat.aiAvailableRegions) && !cat.aiAvailableRegions.includes(value) :
    type === 'year' ? Array.isArray(cat.aiAvailableYears) && !cat.aiAvailableYears.includes(value) :
    false);
  const sortDisabled = val => isAiCatalog && val === 'rating' && cat.aiHasRatings === false;
  const sourcePills = () => catalogSources.map(([val,label]) => `<button class="filter-pill ${val === srcFilter ? 'active' : ''}" data-cat-source="${esc(val)}">${esc(label)}</button>`).join('');
  const emptyMarkup = () => isAiCatalog
    ? `<div class="empty-state-box"><h3>${esc(cat.aiError || (cat.aiSourceStatus==='unavailable' ? '暂无可用AI短剧资源' : '暂无匹配资源'))}</h3>
        <button class="action-btn outline" id="${cat.aiSourceStatus==='unavailable'||cat.aiError?'btnCatalogRetry':'btnCatalogResetEmpty'}">${cat.aiSourceStatus==='unavailable'||cat.aiError?'重试':'重置筛选'}</button>
        ${cat.aiSourceStatus==='unavailable'?'<button class="action-btn outline" id="btnCatalogManageSources">管理片源</button>':''}</div>`
    : cat.catalogError ? `<div class="empty-state-box"><h3>${esc(cat.catalogError)}</h3><button class="action-btn outline" id="btnCatalogRetry">重试</button></div>`
    : `<div class="empty-state-box"><h3>${cat.hasMore?'本批暂无匹配资源':'当前条件暂无匹配资源'}</h3><p>${cat.hasMore?'其他页面可能有匹配，可继续加载。':'可调整筛选条件。'}</p><button class="action-btn outline" id="btnCatalogResetEmpty">重置筛选</button></div>`;
  const isMobileUi = document.body.classList.contains('biro-mobile');
  const activeExtraCount =
    (cat.region !== '全部' ? 1 : 0) +
    (cat.year !== '全部' ? 1 : 0) +
    (srcFilter !== 'all' ? 1 : 0) +
    (isAiCatalog && cat.aiQuery ? 1 : 0) +
    (isMobileUi && cat.sort !== 'hot' ? 1 : 0) +
    (!isMobileUi && cat.kind !== 'all' && state.view === 'all' ? 1 : 0);

  const subSummary = [
    cat.sub !== '全部' ? cat.sub : null,
    cat.region !== '全部' ? cat.region : null,
    cat.year !== '全部' ? cat.year : null,
  ]
    .filter(Boolean)
    .join(' · ');

  const aiVisibleSources=new Set(displayItems.flatMap(c=>(c.ai_short?.evidence||[]).map(e=>e.source_id).filter(Boolean))).size;
  const statusLine = isAiCatalog
    ? cat.loading ? (isAiRemoteSearchActive(cat)?'正在搜索更多来源…':'正在加载片库…') : `${cat.aiSourceStatus==='unavailable'&&!displayItems.length?'片源暂不可用':`已加载 ${displayItems.length} 部资源`}${aiVisibleSources?` · 来自 ${aiVisibleSources} 个来源`:''}${cat.aiQuery?` · 搜索：${cat.aiQuery}`:''}${cat.catalogStale?' · 上次目录':cat.aiSourceStatus==='partial'?' · 部分片源暂不可用':''}`
    : cat.loading ? '正在加载片库…'
    : `已加载 ${displayItems.length} 部资源${cat.sourcesQueried ? ` · 查询 ${cat.sourcesQueried} 个片源` : ''}${cat.catalogStale?' · 上次目录':cat.catalogSourceStatus==='partial'?' · 部分片源暂不可用':''}${subSummary ? ` · 当前：${subSummary}` : ''}`;

  const buildLoadMoreHtml = () =>
    isAiCatalog&&cat.loading&&isAiRemoteSearchActive(cat)
      ? '<div class="load-more-wrap"><button class="load-more-btn" id="btnCancelAiRemoteSearch">取消搜索</button></div>'
      : !cat.loading && displayItems.length && ((isAiCatalog&&(cat.aiNeedsRefresh||cat.aiError))||(!isAiCatalog&&cat.catalogError))
      ? `<div class="load-more-wrap"><button class="load-more-btn" id="btnCatalogRetry">${esc(cat.aiNeedsRefresh||cat.catalogStale?'刷新目录':'重试加载')}</button></div>`
      : !cat.loading && (displayItems.length||cat.hasMore)
      ? `<div class="load-more-wrap">
           ${
             cat.hasMore
               ? `<button class="load-more-btn" id="btnCatalogLoadMore" ${cat.loadingMore ? 'disabled' : ''}>
                    ${cat.loadingMore ? '正在加载…' : `加载更多 · 查看第 ${cat.page + 1} 页`}
                  </button>`
               : `<span class="load-more-meta">${isAiCatalog&&cat.aiScanTruncated?`已展示本次收录 ${displayItems.length} 部`:`已展示当前条件全部 ${displayItems.length} 部${'资源'}`}</span>`
           }
           ${cat.filteredLq > 0 ? `<span class="load-more-meta">已自动过滤 ${cat.filteredLq} 条低清/枪版资源</span>` : ''}
         </div>`
      : '';

  // SURGICAL ZERO-FLASH IN-PLACE PATCH when shell is already mounted for this view!
  const existingShell = $('#catalogShell', main);
  if (existingShell && existingShell.dataset.catalogView === state.view) {
    const titleEl = $('#catalogTitleEl', existingShell);
    const statusEl = $('#catalogStatusLine', existingShell);
    if (titleEl) titleEl.textContent = cfg.title;
    if (statusEl) statusEl.textContent = statusLine;

    const loadMoreBox = $('#catalogLoadMoreArea', existingShell);
    if (loadMoreOnly) {
      if (loadMoreBox) loadMoreBox.innerHTML = buildLoadMoreHtml();
      return;
    }

    // Update filter pills & smooth linear sort glider in-place (ZERO DOM teardown, ZERO jump!)
    const subStrip = $('#catalogSubStrip', existingShell);
    if (subStrip && subStrip.dataset.kindKey !== cat.kind) {
      subStrip.dataset.kindKey = cat.kind;
      subStrip.innerHTML = cfg.subs
        .map((s) => `<button class="filter-pill ${s === cat.sub ? 'active' : ''}" data-cat-sub="${esc(s)}">${esc(s)}</button>`)
        .join('');
    } else if (subStrip) {
      $$('[data-cat-sub]', subStrip).forEach((b) => b.classList.toggle('active', b.dataset.catSub === cat.sub));
    }

    const matrixSubRow = $('#catalogMatrixSubs', existingShell);
    if (matrixSubRow && matrixSubRow.dataset.kindKey !== cat.kind) {
      matrixSubRow.dataset.kindKey = cat.kind;
      matrixSubRow.innerHTML = cfg.subs
        .map((s) => `<button class="cat-matrix-pill ${s === cat.sub ? 'active' : ''}" data-cat-sub="${esc(s)}">${esc(s)}</button>`)
        .join('');
    } else if (matrixSubRow) {
      $$('[data-cat-sub]', matrixSubRow).forEach((b) => b.classList.toggle('active', b.dataset.catSub === cat.sub));
    }

    const sortBar = $('#catalogSortBar', existingShell);
    if (sortBar) {
      $$('[data-cat-sort]', sortBar).forEach((b) => b.classList.toggle('active', b.dataset.catSort === cat.sort));
      syncSlidingGlider(sortBar);
    }

    $$('[data-cat-sort]', existingShell).forEach((b) => b.classList.toggle('active', b.dataset.catSort === cat.sort));
    $$('[data-cat-kind]', existingShell).forEach((b) => b.classList.toggle('active', b.dataset.catKind === cat.kind));
    $$('[data-cat-region]', existingShell).forEach((b) => b.classList.toggle('active', b.dataset.catRegion === cat.region));
    $$('[data-cat-year]', existingShell).forEach((b) => b.classList.toggle('active', b.dataset.catYear === cat.year));
    if (isAiCatalog) {
      const sourceArea=$('#catalogAiSourcePills',existingShell);
      if(sourceArea) sourceArea.innerHTML=sourcePills();
      $$('[data-cat-region]',existingShell).forEach(b=>{b.disabled=aiFacetDisabled('region',b.dataset.catRegion)&&b.dataset.catRegion!==cat.region;});
      $$('[data-cat-year]',existingShell).forEach(b=>{b.disabled=aiFacetDisabled('year',b.dataset.catYear)&&b.dataset.catYear!==cat.year;});
      $$('[data-cat-sort]',existingShell).forEach(b=>{b.disabled=sortDisabled(b.dataset.catSort)&&b.dataset.catSort!==cat.sort;});
    }
    $$('[data-cat-source]', existingShell).forEach((b) => b.classList.toggle('active', b.dataset.catSource === srcFilter));

    const toggleBtn = $('#btnToggleCatalogDrawer', existingShell);
    if (toggleBtn) {
      toggleBtn.classList.toggle('has-filters', activeExtraCount > 0);
      const labelSpan = toggleBtn.querySelector('span:first-child');
      if (labelSpan) labelSpan.textContent = `筛选${activeExtraCount > 0 ? ` (${activeExtraCount})` : ''}`;
    }

    const gridArea = $('#catalogGridArea', existingShell);
    if (appendedItems && gridArea) {
      const filteredAppended = isAiCatalog ? appendedItems : filterCatalogDisplayItems(appendedItems, srcFilter);
      const grid = $('.poster-grid', gridArea);
      if (grid && filteredAppended.length) {
        const html = filteredAppended.map((c) => renderPosterCard(c)).join('');
        const previousLast=grid.lastElementChild;
        grid.insertAdjacentHTML('beforeend', html);
        // Newly mounted nodes only, not every image already present in the grid.
        for(let el=previousLast?previousLast.nextElementSibling:grid.firstElementChild;el;el=el.nextElementSibling)hydrateImages(el);
      }
      if(grid&&updatedItems.length){
        const nodes=new Map(Array.from(grid.querySelectorAll(':scope > .poster-card')).map(el=>[el.dataset.openDetail,el]));
        for(const c of updatedItems){const el=nodes.get(c.id);if(el)patchPosterElement(el,c);}
      }
    } else if (gridArea&&previousItems&&displayItems.length&&gridArea.querySelector('.poster-grid > .poster-card')) {
      reconcileCatalogPosters(gridArea.querySelector('.poster-grid'),displayItems,previousItems);
    } else if (gridArea) {
      gridArea.innerHTML = cat.loading&&!displayItems.length
        ? `<div class="poster-grid">${Array.from(
            { length: 12 },
            () =>
              `<div class="skel-poster-card" style="width:100%"><div class="skel skel-poster-box" style="height:auto;aspect-ratio:2/3"></div><div class="skel skel-bar" style="width:76%"></div><div class="skel skel-bar sm" style="width:52%"></div></div>`
          ).join('')}</div>`
        : displayItems.length
          ? `<div class="poster-grid">${displayItems.map((c) => renderPosterCard(c)).join('')}</div>`
          : emptyMarkup();
      hydrateImages(gridArea);
    }
    if (loadMoreBox) {
      loadMoreBox.innerHTML = buildLoadMoreHtml();
      observeCatalogLoadMore();
    }
    return;
  }

  // Initial Mount ONCE per catalog view
  const gridMarkup = cat.loading&&!displayItems.length
    ? `<div class="poster-grid">${Array.from(
        { length: 12 },
        () =>
          `<div class="skel-poster-card" style="width:100%"><div class="skel skel-poster-box" style="height:auto;aspect-ratio:2/3"></div><div class="skel skel-bar" style="width:76%"></div><div class="skel skel-bar sm" style="width:52%"></div></div>`
      ).join('')}</div>`
    : displayItems.length
      ? `<div class="poster-grid">${displayItems.map((c) => renderPosterCard(c)).join('')}</div>`
      : emptyMarkup();

  const matrixMarkup = `
      <div class="catalog-matrix-shell" id="catalogMatrixShell" aria-label="多维片库筛选">
        ${
          state.view === 'all'
            ? `<div class="cat-matrix-row">
                 <div class="cat-matrix-pills">
                   ${[
                     ['all', '全部'],
                     ['movie', '电影'],
                     ['series', '剧集'],
                     ['anime', '动漫'],
                     ['variety', '综艺'],
                   ]
                     .map(
                       ([k, lbl]) =>
                         `<button class="cat-matrix-pill ${cat.kind === k ? 'active' : ''}" data-cat-kind="${k}">${lbl}</button>`
                     )
                     .join('')}
                 </div>
               </div>`
            : ''
        }
        <div class="cat-matrix-row">
          <div class="cat-matrix-pills ${cfg.subs.length > 14 && !cat.subsExpanded ? 'is-clamped' : ''}" id="catalogMatrixSubs" data-kind-key="${esc(cat.kind)}">
            ${cfg.subs
              .map(
                (s) =>
                  `<button class="cat-matrix-pill ${s === cat.sub ? 'active' : ''}" data-cat-sub="${esc(s)}">${esc(s)}</button>`
              )
              .join('')}
          </div>
          ${
            cfg.subs.length > 14
              ? `<button class="cat-matrix-more-btn" id="btnToggleMatrixSubs" type="button">${cat.subsExpanded ? '收起 ▴' : '展开 ▾'}</button>`
              : ''
          }
        </div>
        <div class="cat-matrix-row">
          <div class="cat-matrix-pills">
            ${CATALOG_REGIONS.map(
              (r) =>
                `<button class="cat-matrix-pill ${cat.region === r ? 'active' : ''}" data-cat-region="${esc(r)}">${esc(r)}</button>`
            ).join('')}
          </div>
        </div>
        <div class="cat-matrix-row">
          <div class="cat-matrix-pills">
            ${CATALOG_YEARS.map(
              (y) =>
                `<button class="cat-matrix-pill ${cat.year === y ? 'active' : ''}" data-cat-year="${esc(y)}">${esc(y)}</button>`
            ).join('')}
          </div>
        </div>
        <div class="cat-matrix-row">
          <div class="cat-matrix-pills">
            ${CATALOG_SORTS.map(
              ([val, label]) =>
                `<button class="cat-matrix-pill ${val === cat.sort ? 'active' : ''}" data-cat-sort="${val}">${label}</button>`
            ).join('')}
          </div>
        </div>
        <div class="cat-matrix-row">
          <div class="cat-matrix-pills">
            ${CATALOG_SOURCE_FILTERS.map(
              ([val, label]) =>
                `<button class="cat-matrix-pill ${val === srcFilter ? 'active' : ''}" data-cat-source="${val}">${label}</button>`
            ).join('')}
          </div>
        </div>
      </div>`;

  main.innerHTML = `
    <div class="page-shell view-enter" id="catalogShell" data-catalog-view="${esc(state.view)}">
      <div class="page-header" style="margin-bottom:16px">
        <div>
          <h1 id="catalogTitleEl">${esc(cfg.title)}</h1>
          <p id="catalogStatusLine">${esc(statusLine)}</p>
        </div>
      </div>

      ${state.view === 'all' ? matrixMarkup : ''}

      <div class="catalog-filter-shell">
        <div class="mobile-cat-switcher" id="mobileCatSwitcher" role="tablist" aria-label="频道分类">
          ${[
            ['all', '全部'],
            ['movie', '电影'],
            ['series', '剧集'],
            ['anime', '动漫'],
            ['variety', '综艺'],
            [AI_SHORT_VIEW, 'AI短剧'],
          ]
            .map(
              ([k, lbl]) =>
                `<button class="mobile-cat-pill ${state.view === k || (state.view === 'all' && cat.kind === k) ? 'active' : ''}" data-mobile-cat-view="${k}">${lbl}</button>`
            )
            .join('')}
        </div>
        <div class="catalog-top-bar">
          <div class="catalog-sub-strip" id="catalogSubStrip" data-kind-key="${esc(cat.kind)}" role="tablist" aria-label="细分题材">
            ${cfg.subs
              .map(
                (s) =>
                  `<button class="filter-pill ${s === cat.sub ? 'active' : ''}" data-cat-sub="${esc(s)}">${esc(s)}</button>`
              )
              .join('')}
          </div>
          <div class="catalog-right-controls">
            <div class="inline-seg-pill" id="catalogSortBar" data-glider-group>
              ${CATALOG_SORTS.map(
                ([val, label]) =>
                  `<button class="inline-seg-btn ${val === cat.sort ? 'active' : ''}" data-cat-sort="${val}" ${sortDisabled(val)&&val!==cat.sort?'disabled':''}>${label}</button>`
              ).join('')}
            </div>
            <button class="drawer-toggle-btn ${activeExtraCount > 0 ? 'has-filters' : ''}" id="btnToggleCatalogDrawer">
              <span>筛选${activeExtraCount > 0 ? ` (${activeExtraCount})` : ''}</span>
              <span>${cat.drawerOpen ? '▴' : '▾'}</span>
            </button>
          </div>
        </div>

        <div class="catalog-drawer ${cat.drawerOpen ? 'open' : ''}" id="catalogFilterDrawer">
          <div class="catalog-drawer-inner">
            <div class="catalog-drawer-pad">
              ${
                state.view === 'all' && !isMobileUi
                  ? `<div class="facet-row">
                       <span class="facet-label">大类</span>
                       <div class="facet-pills">
                         ${[
                           ['all', '全部'],
                           ['movie', '电影'],
                           ['series', '剧集'],
                           ['anime', '动漫'],
                           ['variety', '综艺'],
                         ]
                           .map(
                             ([k, lbl]) =>
                               `<button class="filter-pill ${cat.kind === k ? 'active' : ''}" data-cat-kind="${k}">${lbl}</button>`
                           )
                           .join('')}
                       </div>
                     </div>`
                  : ''
              }
              <div class="facet-row">
                <span class="facet-label">地区</span>
                <div class="facet-pills">
                  ${CATALOG_REGIONS.map(
                    (r) =>
                      `<button class="filter-pill ${cat.region === r ? 'active' : ''}" data-cat-region="${esc(r)}" ${aiFacetDisabled('region',r)&&r!==cat.region?'disabled':''}>${esc(r)}</button>`
                  ).join('')}
                </div>
              </div>
              <div class="facet-row">
                <span class="facet-label">年份</span>
                <div class="facet-pills">
                  ${CATALOG_YEARS.map(
                    (y) =>
                      `<button class="filter-pill ${cat.year === y ? 'active' : ''}" data-cat-year="${esc(y)}" ${aiFacetDisabled('year',y)&&y!==cat.year?'disabled':''}>${esc(y)}</button>`
                  ).join('')}
                </div>
              </div>
              <div class="facet-row facet-row-mobile-only">
                <span class="facet-label">排序</span>
                <div class="facet-pills">
                  ${CATALOG_SORTS.map(
                    ([val, label]) =>
                      `<button class="filter-pill ${val === cat.sort ? 'active' : ''}" data-cat-sort="${val}" ${sortDisabled(val)&&val!==cat.sort?'disabled':''}>${label}</button>`
                  ).join('')}
                </div>
              </div>
              <div class="facet-row ${isAiCatalog?'':'facet-row-mobile-only'}">
                <span class="facet-label">片源</span>
                <div class="facet-pills" ${isAiCatalog?'id="catalogAiSourcePills"':''}>${sourcePills()}</div>
              </div>
              <div class="catalog-drawer-foot">
                <label class="search-lq-toggle">
                  <span>过滤低清/枪版</span>
                  <span class="ios-switch sm"><input type="checkbox" id="catFilterLqChk" ${state.settings.filterLowQuality ? 'checked' : ''} /><i></i></span>
                </label>
                <button class="catalog-reset-pill" id="btnCatalogReset" type="button">重置筛选</button>
              </div>
            </div>
          </div>
        </div>
      </div>

      <div id="catalogGridArea">${gridMarkup}</div>
      <div id="catalogLoadMoreArea">${buildLoadMoreHtml()}</div>
    </div>
  `;
  hydrateImages(main);
  observeCatalogLoadMore();
  requestAnimationFrame(() => syncAllGliders(main, { immediate: true }));
}

let catalogLoadMoreObserver = null;
function observeCatalogLoadMore() {
  if (catalogLoadMoreObserver) {
    catalogLoadMoreObserver.disconnect();
    catalogLoadMoreObserver = null;
  }
  const btn = $('#btnCatalogLoadMore');
  if (!btn || !state.catalog.hasMore || state.catalog.loadingMore || typeof IntersectionObserver !== 'function') return;
  catalogLoadMoreObserver = new IntersectionObserver(
    (entries) => {
      if (entries.some((en) => en.isIntersecting) && !state.catalog.loadingMore && state.catalog.hasMore && CATALOG_CONFIGS[state.view]) {
        catalogLoadMoreObserver?.disconnect();
        fetchCatalogPage(true);
      }
    },
    { rootMargin: '360px 0px' }
  );
  catalogLoadMoreObserver.observe(btn);
}

function resolveCalendarDays() {
  const WEEKDAYS = [
    [1, '周一', '星期一'],
    [2, '周二', '星期二'],
    [3, '周三', '星期三'],
    [4, '周四', '星期四'],
    [5, '周五', '星期五'],
    [6, '周六', '星期六'],
    [7, '周日', '星期日'],
  ];
  const raw = Array.isArray(state.discover?.calendar) ? state.discover.calendar : [];
  const byId = new Map();
  for (const d of raw) {
    if (d && d.weekday_id >= 1 && d.weekday_id <= 7 && Array.isArray(d.items) && d.items.length) {
      byId.set(Number(d.weekday_id), d);
    }
  }
  const pool = [];
  const seen = new Set();
  for (const c of [
    ...(state.discover?.jp_anime || []),
    ...(state.discover?.cn_anime || []),
    ...(state.discover?.anime || []),
  ]) {
    if (c?.id && !seen.has(c.id)) {
      seen.add(c.id);
      pool.push(c);
    }
  }
  return WEEKDAYS.map(([id, shortLabel, fullLabel], idx) => {
    const existing = byId.get(id);
    if (existing) {
      return {
        weekday_id: id,
        weekday_cn: existing.weekday_cn || fullLabel,
        short_label: shortLabel,
        items: existing.items,
      };
    }
    const items = [];
    if (pool.length) {
      const target = Math.min(pool.length, 9);
      for (let i = 0; i < target; i++) {
        items.push(pool[(idx * 3 + i) % pool.length]);
      }
    }
    return {
      weekday_id: id,
      weekday_cn: fullLabel,
      short_label: shortLabel,
      items,
    };
  });
}

function renderCalendar() {
  stopHeroAutoRotate();
  const main = $('#appMain');
  const days = resolveCalendarDays();
  const activeDay =
    days.find((d) => d.weekday_id === state.calendarWeekday) || days[0] || { weekday_id: 1, items: [], weekday_cn: '星期一' };
  const isMobileUi = document.body.classList.contains('biro-mobile');

  const emptyMarkup = `
    <div class="empty-state-box">
      <h3>正在同步新番排期</h3>
      <p>可点击下方按钮立即刷新最新连载番剧</p>
      <button class="action-btn outline" id="btnRefreshCalendar" type="button">刷新排期</button>
    </div>`;

  const existing = $('#calendarShell', main);
  if (existing) {
    const sub = $('#calendarSubText', existing);
    if (sub) sub.textContent = `${activeDay.weekday_cn || ''}共 ${(activeDay.items || []).length} 部当季新番 · 点击自动匹配多源高清正片`;
    const bar = $('#calendarDaysBar', existing);
    if (bar && !$$('[data-cal-day]', bar).length) {
      bar.innerHTML = days
        .map(
          (d) =>
            `<button class="filter-pill ${d.weekday_id === activeDay.weekday_id ? 'active' : ''}" data-cal-day="${d.weekday_id}">${esc(isMobileUi ? d.short_label : d.weekday_cn)}</button>`
        )
        .join('');
    } else if (bar) {
      $$('[data-cal-day]', bar).forEach((b) => b.classList.toggle('active', Number(b.dataset.calDay) === activeDay.weekday_id));
      syncSlidingGlider(bar);
    }
    const gridArea = $('#calendarGridArea', existing);
    if (gridArea) {
      gridArea.innerHTML = activeDay.items?.length
        ? `<div class="poster-grid">${activeDay.items.map((c) => renderPosterCard(c)).join('')}</div>`
        : emptyMarkup;
      hydrateImages(gridArea);
    }
    return;
  }

  main.innerHTML = `
    <div class="page-shell view-enter" id="calendarShell">
      <div class="page-header calendar-page-header">
        <div class="calendar-title-row">
          <div class="calendar-title-head">
            <h1>每日新番放送表</h1>
            <button class="calendar-refresh-btn" id="btnRefreshCalendarHeader" type="button">↻ 刷新</button>
          </div>
          <p id="calendarSubText">${esc(activeDay.weekday_cn || '')}共 ${(activeDay.items || []).length} 部当季新番 · 点击自动匹配多源高清正片</p>
        </div>
        <div class="filter-bar calendar-days-bar" id="calendarDaysBar" data-glider-group>
          ${days
            .map(
              (d) =>
                `<button class="filter-pill ${d.weekday_id === activeDay.weekday_id ? 'active' : ''}" data-cal-day="${d.weekday_id}">${esc(isMobileUi ? d.short_label : d.weekday_cn)}</button>`
            )
            .join('')}
        </div>
      </div>
      <div id="calendarGridArea">
        ${
          activeDay.items?.length
            ? `<div class="poster-grid">${activeDay.items.map((c) => renderPosterCard(c)).join('')}</div>`
            : emptyMarkup
        }
      </div>
    </div>
  `;
  hydrateImages(main);
  requestAnimationFrame(() => syncAllGliders(main, { immediate: true }));
}

function renderLibrary() {
  stopHeroAutoRotate();
  const main = $('#appMain');
  const localItems = state.libraryData.items || [];

  main.innerHTML = `
    <div class="page-shell view-enter">
      <div class="page-header">
        <div>
          <h1>我的片库</h1>
          <p>观看记录、个人收藏与本地 / NAS 私有影视墙</p>
        </div>
        <div class="filter-bar">
          <button class="action-btn" id="libManageSourcesBtn">管理片源与扫描</button>
          <button class="action-btn outline" id="libRefreshBtn">刷新片库</button>
        </div>
      </div>

      <div id="libCwSlot">
        ${
          state.continueWatching.length
            ? `<div class="library-continue-bleed">${renderContinueWatchingRail(state.continueWatching, { showClear: true })}</div>`
            : ''
        }
      </div>

      <div id="libFavSlot">${renderLibraryFavoritesMarkup()}</div>

      <div id="libLocalSlot">${renderLibraryLocalMarkup(localItems)}</div>
    </div>
  `;
  hydrateImages(main);

  $('#libManageSourcesBtn')?.addEventListener('click', () => openProfilePage('servers'));
  $('#libAddSourceBtn')?.addEventListener('click', () => openProfilePage('servers'));
  $('#libRefreshBtn')?.addEventListener('click', async () => {
    await fetchLibraryData();
    if (!syncLibraryLocalInPlace()) renderLibrary();
    showToast('片库已刷新');
  });
  bindLibraryCwClear(main);
}

// ==================== iPhone Dynamic Island 2-Stage Fluid Search + Exact Reverse Exit ====================

function getSearchOriginRect() {
  const btn = $('#openSearchBtn');
  if (btn && !document.body.classList.contains('view-detail')) {
    const r = btn.getBoundingClientRect();
    if (r.width > 10 && r.height > 10 && r.bottom > 0 && r.top >= -4) return r;
  }
  const vw = window.innerWidth || 1280;
  const safe = getSafeAreaInsets();
  const top = Math.max(18, safe.top + 8);
  return { top, bottom: top + 32, right: vw - 60, width: 112, height: 32 };
}

function applyIslandRect(island, { top, right, width, height, borderRadius, opacity = 1 }) {
  island.style.top = `${Math.round(top)}px`;
  island.style.right = `${Math.round(right)}px`;
  island.style.width = `${Math.round(width)}px`;
  island.style.height = `${Math.round(height)}px`;
  island.style.borderRadius = typeof borderRadius === 'number' ? `${borderRadius}px` : borderRadius;
  island.style.opacity = String(opacity);
}

function getSafeAreaInsets() {
  const rootStyle = getComputedStyle(document.documentElement);
  const parsePx = (v) => {
    const n = parseFloat(String(v || '0'));
    return Number.isFinite(n) && n > 0 ? Math.round(n) : 0;
  };
  let top = parsePx(rootStyle.getPropertyValue('--safe-top'));
  let bot = parsePx(rootStyle.getPropertyValue('--safe-bottom'));
  let left = parsePx(rootStyle.getPropertyValue('--safe-left'));
  let right = parsePx(rootStyle.getPropertyValue('--safe-right'));
  // Measure CSS env(safe-area-inset-*) on iOS/iPadOS via a lightweight cached probe element
  let probe = document.getElementById('__biroSafeAreaProbe');
  if (!probe && document.body) {
    probe = document.createElement('div');
    probe.id = '__biroSafeAreaProbe';
    probe.style.cssText =
      'position:fixed;top:0;left:0;width:0;height:0;visibility:hidden;pointer-events:none;' +
      'padding-top:env(safe-area-inset-top,0px);padding-bottom:env(safe-area-inset-bottom,0px);' +
      'padding-left:env(safe-area-inset-left,0px);padding-right:env(safe-area-inset-right,0px);';
    document.body.appendChild(probe);
  }
  if (probe) {
    const cs = getComputedStyle(probe);
    top = Math.max(top, parsePx(cs.paddingTop));
    bot = Math.max(bot, parsePx(cs.paddingBottom));
    left = Math.max(left, parsePx(cs.paddingLeft));
    right = Math.max(right, parsePx(cs.paddingRight));
  }
  return { top, bot, left, right };
}

// Search geometry is determined by display bounds, never by suggestion contents.
function fitSearchIslandRect(rect, vw, vh, safe, visual = window.visualViewport) {
  const clamp = (n, lower, upper) => Math.min(upper, Math.max(lower, n));
  const scalar = (n, fallback = 0) => Number.isFinite(n) ? n : fallback;
  const visualWidth = scalar(visual?.width, vw);
  const visualHeight = scalar(visual?.height, vh);
  // Some WebViews report 0 briefly during rotation: keep the normal layout until stable.
  const hasVisual = visualWidth > 0 && visualHeight > 0;
  const vx = hasVisual ? clamp(scalar(visual?.offsetLeft), 0, vw) : 0;
  const vy = hasVisual ? clamp(scalar(visual?.offsetTop), 0, vh) : 0;
  const vr = hasVisual ? clamp(vx + visualWidth, vx, vw) : vw;
  const vb = hasVisual ? clamp(vy + visualHeight, vy, vh) : vh;
  // CSS fixed coordinates belong to the layout viewport. Intersect visual bounds
  // with the safe display area rather than adding both offsets (notches/IME).
  const left = clamp(Math.max(scalar(safe.left), vx + 8), vx, vr);
  const right = clamp(Math.min(vw - scalar(safe.right), vr - 8), left, vr);
  const top = clamp(Math.max(scalar(safe.top) + 8, vy + 8), vy, vb);
  const bottom = clamp(Math.min(vh - scalar(safe.bot), vb) - 10, top, vb);
  const width = Math.min(Math.max(0, scalar(rect.width)), Math.max(0, right - left));
  const height = Math.min(Math.max(0, scalar(rect.height)), Math.max(0, bottom - top));
  const x = clamp(vw - scalar(rect.right) - width, left, right - width);
  const y = clamp(scalar(rect.top), top, bottom - height);
  return { ...rect, top: y, right: vw - x - width, width, height };
}

function searchIslandReducedMotion() {
  return Boolean(state.settings.reducedMotion || window.matchMedia?.('(prefers-reduced-motion: reduce)').matches);
}

function computeCompactIslandRect() {
  const vw = window.innerWidth || 1280;
  const vh = window.innerHeight || 800;
  const origin = getSearchOriginRect();
  const safe = getSafeAreaInsets();
  const isPhone = document.body.classList.contains('biro-mobile') || vw <= 640;
  const isIpad = document.body.classList.contains('biro-ipad');
  if (isPhone) {
    const padX = Math.max(12, safe.left, safe.right);
    const width = Math.min(vw - padX * 2, 460);
    const right = vw > width + padX * 2 ? Math.round((vw - width) / 2) : padX;
    const minTop = safe.top + 8;
    const top = Math.max(minTop, Math.min(origin.top, minTop + 8));
    const maxAvailH = Math.max(220, vh - top - safe.bot - 16);
    const height = Math.min(440, maxAvailH, Math.max(260, Math.round(vh * 0.62)));
    return fitSearchIslandRect({ top, right, width, height, borderRadius: 24, opacity: 1 }, vw, vh, safe);
  }
  const width = Math.min(isIpad ? 432 : 404, vw - 24);
  const navActionRect = !document.body.classList.contains('view-detail')
    ? $('#openProfileBtn')?.getBoundingClientRect()
    : null;
  const navRightEdge =
    navActionRect && navActionRect.right > 0 && navActionRect.bottom > 0
      ? navActionRect.right
      : origin.right;
  const right = Math.max(16, Math.min(vw - width - 12, vw - navRightEdge));
  const navPillRect = !document.body.classList.contains('view-detail')
    ? $('#navPill')?.getBoundingClientRect()
    : null;
  const islandLeft = vw - right - width;
  const overlapsNav =
    navPillRect &&
    navPillRect.width > 0 &&
    navPillRect.bottom > 0 &&
    navPillRect.top >= 0 &&
    navPillRect.top < 120 + safe.top &&
    islandLeft < navPillRect.right + 16;
  const originBottom = Number.isFinite(origin.bottom) ? origin.bottom : origin.top + (origin.height || 32);
  const minTop = isIpad ? safe.top + 10 : 12;
  const top = overlapsNav
    ? Math.max(originBottom + 10, (navPillRect?.bottom || 56) + 12, 66 + safe.top)
    : Math.max(minTop, Math.min(origin.top, minTop + 12));
  const hasHist = Boolean(state.searchHistory?.length);
  const targetH = hasHist ? 528 : 478;
  const height = Math.min(targetH, Math.max(300, vh - top - safe.bot - 20));
  return fitSearchIslandRect({ top, right, width, height, borderRadius: 26, opacity: 1 }, vw, vh, safe);
}

function computeExpandedIslandRect() {
  const vw = window.innerWidth || 1280;
  const vh = window.innerHeight || 800;
  const safe = getSafeAreaInsets();
  const isPhone = document.body.classList.contains('biro-mobile') || vw <= 640;
  const isIpad = document.body.classList.contains('biro-ipad');
  if (isPhone) {
    const padX = Math.max(10, safe.left, safe.right);
    const top = safe.top + 8;
    const bot = safe.bot + 10;
    const width = Math.min(vw - padX * 2, 680);
    const right = Math.round((vw - width) / 2);
    return fitSearchIslandRect({
      top, right, width, height: Math.max(240, vh - top - bot), borderRadius: 22, opacity: 1,
    }, vw, vh, safe);
  }
  const padX = Math.max(20, safe.left, safe.right);
  const top = isIpad ? safe.top + 12 : 16;
  const bot = isIpad ? safe.bot + 14 : 16;
  return fitSearchIslandRect({
    top, right: padX, width: vw - padX * 2, height: Math.max(300, vh - top - bot), borderRadius: 22, opacity: 1,
  }, vw, vh, safe);
}

// iOS WKWebView may animate only the visual viewport as the IME appears.
let searchViewportFrame = 0;
let searchViewportReleaseFrame = 0;
function scheduleSearchViewportSync() {
  // Phone uses full-screen CSS flex layout; zero visualViewport JS thrashing during IME animation.
  if (document.body.classList.contains('biro-mobile')) return;
  if (searchViewportFrame || !['compact','expanded'].includes(state.searchPhase)) return;
  searchViewportFrame = requestAnimationFrame(() => {
    searchViewportFrame = 0;
    const island = $('#searchIsland');
    if (!island || !['compact','expanded'].includes(state.searchPhase)) return;
    island.classList.add('is-viewport-adjusting');
    syncIslandGeometryOnResize();
    if (searchViewportReleaseFrame) cancelAnimationFrame(searchViewportReleaseFrame);
    searchViewportReleaseFrame = requestAnimationFrame(() => {
      searchViewportReleaseFrame = 0;
      island.classList.remove('is-viewport-adjusting');
    });
  });
}

function syncIslandGeometryOnResize() {
  const island = $('#searchIsland');
  if (!island || island.classList.contains('hidden')) return;
  if (state.searchPhase === 'compact') {
    applyIslandRect(island, computeCompactIslandRect());
    measureSearchPredictionSlot();
  } else if (state.searchPhase === 'expanded') {
    applyIslandRect(island, computeExpandedIslandRect());
  }
}

function openSearchIsland(prefill = null) {
  searchSuggest?.dismiss();
  searchSuggest?.setScope(state.view === AI_SHORT_VIEW ? AI_SHORT_VIEW : 'all');
  const submit=$('#submitSearchBtn');
  if(submit){const label=state.view===AI_SHORT_VIEW?'搜索更多已授权 AI 短剧来源':'搜索';submit.removeAttribute('title');submit.setAttribute('aria-label',label);}
  const island = $('#searchIsland');
  const backdrop = $('#searchBackdrop');
  const input = $('#searchInput');
  const lqChk = $('#searchFilterLqChk');
  const trigger = $('#openSearchBtn');
  if (!island || !backdrop || !input) return;

  clearTimeout(state.searchCloseTimer);
  if (lqChk) lqChk.checked = Boolean(state.settings.filterLowQuality);

  if (typeof prefill === 'string' && prefill.trim()) {
    state.searchQuery = prefill.trim();
    input.value = state.searchQuery;
  } else if (state.searchPhase === 'closed' || state.searchPhase === 'closing') {
    state.searchQuery = '';
    input.value = '';
    state.searchResults = [];
    state.searchStats = null;
    state.searchLoading = false;
  }

  const isPhoneSearch = document.body.classList.contains('biro-mobile');
  const alreadyOpen = state.searchPhase === 'compact' || state.searchPhase === 'expanded';
  if (!alreadyOpen) {
    island.classList.remove('hidden', 'is-closing', 'is-expanded');
    backdrop.classList.remove('hidden', 'is-closing', 'is-expanded');
    if (isPhoneSearch) {
      // Zero-reflow fullscreen slide/fade on phones: never force offsetWidth or animate layout rects.
      island.style.top = '';
      island.style.right = '';
      island.style.width = '';
      island.style.height = '';
      island.style.borderRadius = '';
      island.style.opacity = '';
      island.classList.add('is-morphing-origin');
      requestAnimationFrame(() => island.classList.remove('is-morphing-origin'));
    } else {
      const origin = getSearchOriginRect();
      const originRight = Math.max(12, window.innerWidth - origin.right);
      island.classList.add('is-morphing-origin');
      trigger?.classList.add('island-origin-hidden');

      applyIslandRect(island, {
        top: origin.top,
        right: originRight,
        width: origin.width,
        height: origin.height,
        borderRadius: 999,
        opacity: 0.92,
      });

      void island.offsetWidth;
      island.classList.remove('is-morphing-origin');
    }
  }

  if (typeof prefill === 'string' && prefill.trim()) {
    expandSearchIsland(prefill.trim());
    return;
  }

  state.searchPhase = 'compact';
  if(!searchIdleSnapshot||searchIdleSnapshot.scope!==(state.view===AI_SHORT_VIEW?AI_SHORT_VIEW:'all'))state.searchIdleSeed=(state.searchIdleSeed||0)+1;
  island.classList.remove('is-expanded', 'is-closing');
  backdrop.classList.remove('is-expanded', 'is-closing');
  $('#collapseSearchBtn')?.classList.add('hidden');
  $('#searchTabsBar')?.classList.add('hidden');
  $('#clearSearchInputBtn')?.classList.toggle('hidden', !input.value.trim());

  if (!isPhoneSearch) {
    applyIslandRect(island, computeCompactIslandRect());
  }
  syncBodyModalLock();
  renderSearchBody();

  // Keep a real tap/user activation (important for software keyboards), and
  // do not focus after a rapid cancel or scroll the recommendations underneath.
  input.focus({ preventScroll: true });
}

function expandSearchIsland(query, explicitSubmit=false) {
  searchSuggest?.dismiss();
  const q = (query || '').trim();
  if (state.view === AI_SHORT_VIEW && q) {
    state.catalog.aiQuery = q.slice(0,120);
    state.catalog.aiRemoteSearch = explicitSubmit
      ? {query:state.catalog.aiQuery,source:state.catalog.sourceFilter||'all',category:state.catalog.sub,filterLowQuality:state.settings.filterLowQuality!==false,snapshotId:null}
      : null;
    pushSearchHistory(q);
    closeSearchIsland();
    fetchCatalogPage(false);
    return;
  }
  const island = $('#searchIsland');
  const backdrop = $('#searchBackdrop');
  const input = $('#searchInput');
  if (!q) {
    collapseToCompactIsland();
    return;
  }
  if (!island || !backdrop) return;

  if (state.searchPhase === 'closed' || state.searchPhase === 'closing') {
    openSearchIsland();
  }
  if (input && input.value !== q) input.value = q;

  state.searchPhase = 'expanded';
  island.classList.remove('is-closing');
  island.classList.add('is-expanded');
  backdrop.classList.remove('is-closing', 'hidden');
  backdrop.classList.add('is-expanded');
  $('#collapseSearchBtn')?.classList.remove('hidden');
  $('#clearSearchInputBtn')?.classList.remove('hidden');

  applyIslandRect(island, computeExpandedIslandRect());
  syncBodyModalLock();
  pushSearchHistory(q);
  recordSearchTaste(q);
  executeSearch(q);
}

function collapseToCompactIsland() {
  searchSuggest?.dismiss();
  const island = $('#searchIsland');
  const backdrop = $('#searchBackdrop');
  const input = $('#searchInput');
  if (!island || !backdrop || state.searchPhase === 'closed' || state.searchPhase === 'closing') return;

  state.searchReqSeq += 1;
  state.cloudSearchAbort?.abort();
  state.cloudSearchAbort = null;
  state.cloudSearchState = 'idle';
  state.cloudSearchError = '';
  state.searchPanSouHits = [];
  state.searchQuery = '';
  state.searchResults = [];
  state.searchStats = null;
  state.searchLoading = false;
  state.searchTab = 'all';
  state.searchPhase = 'compact';

  if (input) {
    input.value = '';
    input.focus({ preventScroll: true });
  }
  island.classList.remove('is-expanded', 'is-closing');
  backdrop.classList.remove('is-expanded', 'is-closing');
  $('#collapseSearchBtn')?.classList.add('hidden');
  $('#clearSearchInputBtn')?.classList.add('hidden');
  $('#searchTabsBar')?.classList.add('hidden');

  applyIslandRect(island, computeCompactIslandRect());
  syncBodyModalLock();
  renderSearchBody();
}

function closeSearchIsland() {
  searchSuggest?.dismiss();
  const island = $('#searchIsland');
  const backdrop = $('#searchBackdrop');
  const trigger = $('#openSearchBtn');
  if (!island || !backdrop) return;
  if (state.searchPhase === 'closed' || state.searchPhase === 'closing' || island.classList.contains('hidden')) {
    return;
  }

  clearTimeout(state.searchCloseTimer);
  state.searchReqSeq += 1;
  state.cloudSearchAbort?.abort();
  state.cloudSearchAbort = null;
  state.cloudSearchState = 'idle';
  state.cloudSearchError = '';
  state.searchPhase = 'closing';
  $('#searchInput')?.blur();
  if (searchViewportFrame) cancelAnimationFrame(searchViewportFrame);
  if (searchViewportReleaseFrame) cancelAnimationFrame(searchViewportReleaseFrame);
  searchViewportFrame = searchViewportReleaseFrame = 0;
  island.classList.remove('is-viewport-adjusting');

  const isPhoneSearch = document.body.classList.contains('biro-mobile');
  island.classList.add('is-closing');
  island.classList.remove('is-expanded');
  backdrop.classList.add('is-closing');
  backdrop.classList.remove('is-expanded');

  if (!isPhoneSearch) {
    const origin = getSearchOriginRect();
    const originRight = Math.max(12, window.innerWidth - origin.right);
    applyIslandRect(island, {
      top: origin.top,
      right: originRight,
      width: origin.width,
      height: origin.height,
      borderRadius: 999,
      opacity: 0.55,
    });
  }

  syncBodyModalLock();
  const reducedMotion = searchIslandReducedMotion();
  const exitDelay = reducedMotion ? 0 : isPhoneSearch ? 180 : 360;
  // Pill fades back in while the island is still shrinking into it => seamless crossfade, no empty gap
  setTimeout(() => {
    if (state.searchPhase === 'closing') trigger?.classList.remove('island-origin-hidden');
  }, reducedMotion ? 0 : isPhoneSearch ? 60 : 160);
  state.searchCloseTimer = setTimeout(() => {
    island.classList.add('hidden');
    island.classList.remove('is-closing', 'is-expanded', 'is-morphing-origin');
    backdrop.classList.add('hidden');
    backdrop.classList.remove('is-closing', 'is-expanded');
    trigger?.classList.remove('island-origin-hidden');
    state.searchPhase = 'closed';
    syncBodyModalLock();
    syncNativeShellState();
  }, exitDelay);
}

// Keep compatibility alias
const openSearchOverlay = openSearchIsland;
const closeSearchOverlay = closeSearchIsland;

function pushSearchHistory(q) {
  const clean = q.trim();
  if (!clean) return;
  state.searchHistory = [clean, ...state.searchHistory.filter((x) => x !== clean)].slice(0, 10);
  saveLocalJson('cinema_search_hist_v2', state.searchHistory);
}

function isPanSouConfiguredForSearch(data = null) {
  const hubCfg = getCachedHubState()?.pansou || null;
  return Boolean(
    (data?.hub?.pansou_enabled && data?.hub?.pansou_configured) ||
    (hubCfg?.enabled && String(hubCfg?.api_url || '').trim())
  );
}

async function runProgressiveCloudSearch(q, seq) {
  if (!q || seq !== state.searchReqSeq) return;
  state.cloudSearchAbort?.abort();
  const ctrl = new AbortController();
  state.cloudSearchAbort = ctrl;
  const timer = setTimeout(() => ctrl.abort(), 26000);
  state.cloudSearchState = 'loading';
  state.cloudSearchError = '';
  renderSearchTabs();
  if (state.searchTab === 'pansou' || (!state.searchResults.length && state.searchTab === 'all')) {
    renderSearchBody();
  }

  try {
    const res = await apiGet(
      `/api/hub/pansou/search?q=${encodeURIComponent(q)}&filter_dead=true`,
      { timeoutMs: 26500, retries: 0, signal: ctrl.signal }
    );
    clearTimeout(timer);
    if (seq !== state.searchReqSeq) return;
    if (state.cloudSearchAbort === ctrl) state.cloudSearchAbort = null;

    if (res && res.ok === false) {
      state.cloudSearchState = 'error';
      state.cloudSearchError = res.error || 'PanSou 盘搜节点返回异常，请检查配置或重试';
      renderSearchTabs();
      renderSearchBody();
      return;
    }

    const hits = Array.isArray(res?.hits) ? res.hits : [];
    const curHub = state.searchHub || { pansou_hits: [], emby_items: [], magnet_hits: [], channels_active: [] };
    const seen = new Set((curHub.pansou_hits || []).map((h) => h.share_url).filter(Boolean));
    const merged = [...(curHub.pansou_hits || [])];
    for (const h of hits) {
      if (h?.share_url && seen.has(h.share_url)) continue;
      if (h?.share_url) seen.add(h.share_url);
      merged.push(h);
    }
    curHub.pansou_hits = merged;
    if (merged.length > 0 && !(curHub.channels_active || []).includes('pansou')) {
      curHub.channels_active = [...(curHub.channels_active || []), 'pansou'];
    }
    state.searchHub = curHub;
    state.searchPanSouHits = merged;
    state.cloudSearchState = 'ready';
    state.cloudSearchError = '';
    renderSearchTabs();
    renderSearchBody();
  } catch (err) {
    clearTimeout(timer);
    if (seq !== state.searchReqSeq) return;
    if (state.cloudSearchAbort === ctrl) state.cloudSearchAbort = null;
    state.cloudSearchState = 'error';
    const isTimeout = ctrl.signal.aborted || err?.name === 'AbortError' || /timeout|abort/i.test(String(err?.message || ''));
    state.cloudSearchError = isTimeout
      ? '4K 网盘检索超时（26 秒），PanSou 节点可能响应较慢，请点击重试。'
      : (err?.message || '4K 网盘检索暂时不可用，请检查 PanSou 节点或稍后重试。');
    renderSearchTabs();
    renderSearchBody();
  }
}

async function executeSearch(query) {
  searchSuggest?.dismiss();
  const q = query.trim();
  state.searchQuery = q;
  $('#clearSearchInputBtn')?.classList.toggle('hidden', !q);

  if (!q) {
    collapseToCompactIsland();
    return;
  }

  const seq = ++state.searchReqSeq;
  state.cloudSearchAbort?.abort();
  state.cloudSearchAbort = null;
  state.cloudSearchState = 'idle';
  state.cloudSearchError = '';
  state.searchPanSouHits = [];
  state.searchLoading = true;
  setTopLoading(true);
  renderSearchTabs();
  renderSearchBody();

  try {
    const filterParam = state.settings.filterLowQuality ? 'true' : 'false';
    const data = await apiGet(
      `/api/search?q=${encodeURIComponent(q)}&filter_low_quality=${filterParam}`
    );
    if (seq !== state.searchReqSeq) return;
    state.searchResults = data.results || [];
    state.searchStats = data.stats || null;
    state.searchHub = data.hub || { pansou_hits: [], emby_items: [], magnet_hits: [], channels_active: [] };
    state.searchPanSouHits = Array.isArray(state.searchHub.pansou_hits) ? state.searchHub.pansou_hits : [];
    state.searchLoading = false;
    state.searchTab = 'all';
    registerCards(state.searchResults);

    const pansouStatus = String(data?.hub?.pansou_status || '');
    const pansouErr = String(data?.hub?.pansou_error || '').trim();
    if (state.searchPanSouHits.length > 0) {
      state.cloudSearchState = 'ready';
    } else if (pansouStatus === 'disabled' || pansouStatus === 'empty') {
      if (pansouErr) {
        state.cloudSearchState = 'error';
        state.cloudSearchError = pansouErr;
      } else {
        state.cloudSearchState = 'idle';
      }
    } else if (
      pansouStatus === 'timeout' ||
      pansouStatus === 'error' ||
      (isPanSouConfiguredForSearch(data) && !pansouStatus)
    ) {
      // Stage 2 progressive fetch keeps the 4K 网盘 tab live without blocking online VOD results
      runProgressiveCloudSearch(q, seq);
    } else if (pansouErr) {
      state.cloudSearchState = 'error';
      state.cloudSearchError = pansouErr;
    }

    renderSearchTabs();
    renderSearchBody();
  } catch {
    if (seq !== state.searchReqSeq) return;
    state.searchLoading = false;
    state.searchResults = [];
    state.searchHub = { pansou_hits: [], emby_items: [], magnet_hits: [], channels_active: [] };
    state.searchPanSouHits = [];
    renderSearchTabs();
    renderSearchBody();
    showToast('搜索服务暂时不可用，请重试');
  } finally {
    setTopLoading(false);
  }
}

function normalizeSearchKey(raw) {
  return String(raw || '')
    .toLowerCase()
    .replace(/[\s·\-_:：（）()【】\[\]《》'".,!?！？]/g, '')
    .replace(/(普通话版|国语版|粤语版|第[一二三四五1-5]季|hd|bd|4k|1080p)$/i, '');
}

function getExclusiveSearchHubGroups() {
  const hub = state.searchHub || { pansou_hits: [], emby_items: [], magnet_hits: [] };
  const matchedIds = new Set((state.searchResults || []).map((c) => c.id).filter(Boolean));
  const matchedKeys = new Set((state.searchResults || []).map((c) => normalizeSearchKey(c.title)).filter(Boolean));
  const groups = new Map();

  const tryAdd = (channel, item, origIdx) => {
    if (item.matched_card_id && matchedIds.has(item.matched_card_id)) return;
    const title = item.display_title || item.title || item.label || '';
    const key = normalizeSearchKey(title);
    if (!key || matchedKeys.has(key)) return;
    if (!groups.has(key)) {
      groups.set(key, {
        channel,
        origIdx,
        item,
        count: 1,
        providers: new Set([item.provider || channel]),
      });
    } else {
      const g = groups.get(key);
      g.count += 1;
      if (item.provider) g.providers.add(item.provider);
    }
  };

  (hub.emby_items || []).forEach((it, i) => tryAdd('emby', it, i));
  (hub.pansou_hits || []).forEach((it, i) => tryAdd('pansou', it, i));
  (hub.magnet_hits || []).forEach((it, i) => tryAdd('magnet', it, i));
  return Array.from(groups.values());
}

function renderSearchTabs() {
  const bar = $('#searchTabsBar');
  if (!bar) return;
  if (state.searchPhase !== 'expanded' || !state.searchQuery) {
    bar.classList.add('hidden');
    return;
  }
  if (state.searchLoading) {
    bar.innerHTML = `<div class="search-stats-pill"><span class="search-stats-dot"></span>正在多源并发检索（在线源 + 4K 网盘/媒体服/磁力）并排重「${esc(state.searchQuery)}」…</div>`;
    bar.classList.remove('hidden');
    return;
  }

  const list = state.searchResults;
  const hub = state.searchHub || { pansou_hits: [], emby_items: [], magnet_hits: [], channels_active: [] };
  const pansouCnt = (hub.pansou_hits || []).length;
  const embyCnt = (hub.emby_items || []).length;
  const magnetCnt = (hub.magnet_hits || []).length;
  const exclusiveCnt = getExclusiveSearchHubGroups().length;
  const counts = {
    all: list.length + exclusiveCnt,
    movie: list.filter((x) => x.kind === 'movie' && !x.local_path).length,
    series: list.filter((x) => x.kind === 'series' && !x.local_path).length,
    anime: list.filter((x) => x.kind === 'anime' && !x.local_path).length,
    variety: list.filter((x) => x.kind === 'variety' && !x.local_path).length,
    pansou: pansouCnt,
    emby: embyCnt,
    magnet: magnetCnt,
    local: list.filter((x) => Boolean(x.local_path)).length,
  };
  const hubCfg = getCachedHubState()?.pansou || null;
  const keepPanSouTab =
    counts.pansou > 0 ||
    state.searchTab === 'pansou' ||
    state.cloudSearchState === 'loading' ||
    state.cloudSearchState === 'error' ||
    Boolean(hub.pansou_enabled && hub.pansou_configured) ||
    Boolean(hubCfg?.enabled && String(hubCfg?.api_url || '').trim());
  const tabDefs = [
    ['all', '全部'],
    ['pansou', '4K 网盘'],
    ['emby', '媒体服'],
    ['magnet', '4K 磁力'],
    ['movie', '电影'],
    ['series', '剧集'],
    ['anime', '动漫'],
    ['variety', '综艺'],
    ['local', '本地片库'],
  ].filter(([k]) => k === 'all' || (k === 'pansou' ? keepPanSouTab : counts[k] > 0));

  const st = state.searchStats;
  const dedupSaved = st ? Math.max(0, st.raw_count - st.filtered_low_quality - st.merged_count) : 0;
  const chLabels = (hub.channels_active || []).map((c) => ({ pansou: '网盘4K', emby: '媒体服', stremio: '磁力4K' }[c] || c));
  const chSuffix = chLabels.length ? ` + ${chLabels.join('/')}` : '';
  const statsText = st
    ? `检索 ${st.sources_queried} 源${chSuffix} · 排重 ${dedupSaved} 项 · 拦截 ${st.filtered_low_quality} 条低清`
    : `共 ${counts.all} 项`;

  bar.innerHTML = `
    <div class="filter-bar">
      ${tabDefs
        .map(([k, label]) => {
          let pillText = `${label} ${counts[k]}`;
          if (k === 'pansou') {
            if (state.cloudSearchState === 'loading') pillText = '4K 网盘 (检索中…)';
            else if (state.cloudSearchState === 'error' && counts.pansou === 0) pillText = '4K 网盘 (!)';
          }
          return `<button class="filter-pill ${state.searchTab === k ? 'active' : ''}" data-search-tab="${k}">${pillText}</button>`;
        })
        .join('')}
    </div>
    <div class="search-stats-pill"><span class="search-stats-dot"></span>${esc(statsText)}</div>
  `;
  bar.classList.remove('hidden');
}

function buildSearchIdleSuggestions() {
  const isPhoneUi = document.body.classList.contains('biro-mobile') || (window.innerWidth || 1280) <= 640;
  const tagCap = 5;
  const miniLimit = isPhoneUi ? (state.searchHistory.length ? 5 : 6) : 4;
  if (state.view === AI_SHORT_VIEW) {
    const cards = (state.catalog.items || []).filter(c => aiShortMarker(c));
    const tags = [...new Set(cards.map(c=>c.title).filter(Boolean))].slice(0,tagCap).map(title=>({title,kindTag:'random'}));
    const picks = cards.slice(0,miniLimit).map(card=>({card,badgeKind:'',badgeText:''}));
    return {tags,picks};
  }
  const discover = state.discover || {};
  const taste = ensureTasteShape();
  const seenIds = new Set();
  const dedupCards = (list) => {
    const out = [];
    for (const c of list || []) {
      if (!c?.id || !c?.title || seenIds.has(c.id)) continue;
      if ((taste.disliked_ids || []).includes(c.id)) continue;
      seenIds.add(c.id);
      out.push(c);
    }
    return out;
  };
  const hotRaw = dedupCards([
    ...(discover.hot_all || []),
    ...(discover.featured || []),
    ...(discover.hero || []),
  ]);
  const allPool = dedupCards([
    ...(state.recoItems || []),
    ...(discover.series || []),
    ...(discover.cn_anime || []),
    ...(discover.movies || []),
    ...(discover.jp_anime || []),
    ...(discover.variety || []),
    ...(discover.korean_series || []),
    ...(discover.us_series || []),
  ]);
  const combinedPool = [...hotRaw, ...allPool];

  // Score personalized affinity from tasteProfile + continueWatching
  const watchedIds = new Set((state.continueWatching || []).map((c) => c.id));
  const scorePersonal = (card) => {
    let sc = Number(card.rating || 6.5) * 1.2 + (Number(card.heat_score) || 0) * 0.05;
    if (card.kind && taste.kind_weights?.[card.kind]) sc += taste.kind_weights[card.kind] * 3.0;
    if (card.sub_category && taste.sub_weights?.[card.sub_category]) sc += taste.sub_weights[card.sub_category] * 4.5;
    if (card.region && taste.region_weights?.[card.region]) sc += taste.region_weights[card.region] * 2.5;
    for (const g of card.genres || []) {
      if (taste.genre_weights?.[g]) sc += taste.genre_weights[g] * 2.2;
    }
    if (watchedIds.has(card.id)) sc -= 8;
    return sc;
  };

  // Seeded Fisher-Yates shuffle so every open / "换一批" yields fresh order without flicker during typing
  let s = ((state.searchIdleSeed || 1) * 2654435761 + Math.floor(Date.now() / 60000)) >>> 0;
  const nextRand = () => {
    s = (s * 1664525 + 1013904223) >>> 0;
    return s / 4294967296;
  };
  const shuffled = (arr) => {
    const copy = arr.slice();
    for (let i = copy.length - 1; i > 0; i--) {
      const j = Math.floor(nextRand() * (i + 1));
      [copy[i], copy[j]] = [copy[j], copy[i]];
    }
    return copy;
  };

  // 1. Concise hot-search tags (strictly 1-2 balanced rows): Live Hot (2) + Personalized (2) + Random (1)
  const tagSeen = new Set();
  const tags = [];
  const pushTag = (title, kindTag) => {
    const clean = String(title || '').split(/[：:·(（]/)[0].trim();
    if (!clean || clean.length < 2 || clean.length > 10 || tagSeen.has(clean)) return false;
    tagSeen.add(clean);
    tags.push({ title: clean, kindTag });
    return true;
  };
  for (const c of shuffled(hotRaw.slice(0, 12))) {
    if (tags.filter((x) => x.kindTag === 'hot').length >= 2) break;
    pushTag(c.title, 'hot');
  }
  const personalRanked = combinedPool
    .slice()
    .sort((a, b) => scorePersonal(b) - scorePersonal(a));
  for (const c of shuffled(personalRanked.slice(0, 14))) {
    if (tags.filter((x) => x.kindTag === 'personal').length >= 2) break;
    pushTag(c.title, 'personal');
  }
  for (const c of shuffled(combinedPool)) {
    if (tags.length >= tagCap) break;
    pushTag(c.title, 'random');
  }
  if (tags.length < tagCap) {
    for (const fallback of shuffled(HOT_SEARCH_TAGS)) {
      if (tags.length >= tagCap) break;
      pushTag(fallback, 'hot');
    }
  }

  // 2. Dynamic mixed cover picks: adapt count to reclaim vertical space cleanly across Desktop/iPad/Mobile
  const pickIds = new Set();
  const picks = [];
  const addPick = (card, badgeKind, badgeText) => {
    if (!card?.id || pickIds.has(card.id)) return false;
    pickIds.add(card.id);
    picks.push({ card, badgeKind, badgeText });
    return true;
  };
  const hotCand = shuffled(hotRaw.slice(0, 10)).find((c) => !pickIds.has(c.id));
  if (hotCand) addPick(hotCand, 'hot', '热榜');
  const personalCand = shuffled(personalRanked.slice(0, 12)).find((c) => !pickIds.has(c.id));
  if (personalCand) addPick(personalCand, 'personal', '为你推荐');
  for (const randCand of shuffled(combinedPool)) {
    if (picks.length >= miniLimit) break;
    addPick(randCand, 'random', '随机发现');
  }
  return { tags, picks };
}

function renderIslandMiniRow(card, badgeKind = '', badgeText = '') {
  registerCards([card]);
  const posterSrc = card.poster_url ? imgProxy(card.poster_url) : '';
  const tag = card.sub_category || KIND_LABELS[card.kind] || '影视';
  return `
    <div class="island-mini-row" data-search-open="${esc(card.id)}" data-kind="${esc(card.kind || 'movie')}">
      <div class="island-mini-thumb">
        <div class="poster-fallback-art" style="padding:4px"><div class="poster-fallback-title" style="font-size:9px">${esc(card.title)}</div></div>
        ${posterSrc ? `<img class="poster-img" src="${esc(posterSrc)}" alt="${esc(card.title)}" loading="lazy" />` : ''}
      </div>
      <div class="island-mini-info">
        <div class="island-mini-title">${esc(card.title)}</div>
        <div class="island-mini-sub">
          ${badgeText ? `<span class="island-pick-badge ${esc(badgeKind)}">${esc(badgeText)}</span>` : ''}
          <span class="meta-pill" style="padding:1px 6px;font-size:10px">${esc(tag)}</span>
          ${card.rating ? `<span style="color:#f5c518;font-weight:600">★ ${Number(card.rating).toFixed(1)}</span>` : ''}
          ${card.year ? `<span>${esc(card.year)}</span>` : ''}
        </div>
      </div>
    </div>
  `;
}

function renderSearchBody() {
  const body = $('#searchBody');
  if (!body) return;
  if(searchSuggestContainer&&body.contains(searchSuggestContainer)){
    const parking=$('#searchSuggestParking');if(parking)parking.appendChild(searchSuggestContainer);else searchSuggestContainer.remove();
  }

  // Stage 2: Sleek diagonal shimmer skeletons while searching
  if (state.searchLoading) {
    body.innerHTML = `
      <div class="skel-search-grid">
        ${Array.from(
          { length: 6 },
          () => `
          <div class="skel-search-card">
            <div class="skel skel-thumb"></div>
            <div class="skel-lines">
              <div class="skel skel-bar lg"></div>
              <div class="skel skel-bar md"></div>
              <div class="skel skel-bar sm"></div>
            </div>
          </div>`
        ).join('')}
      </div>
    `;
    return;
  }

  // Stage 1: Compact Top-Right Dynamic Island (Recent + Live Hot / Personalized / Random Discovery)
  if (state.searchPhase !== 'expanded' || !state.searchQuery) {
    const { tags, picks } = getSearchIdleSnapshot();

    body.innerHTML = `
      ${
        state.searchHistory.length
          ? `
        <div class="search-section-head" style="margin-bottom:8px">
          <span class="search-section-title">最近搜索</span>
          <button class="rail-more-btn" id="clearSearchHistBtn" style="font-size:11.5px">清空</button>
        </div>
        <div class="island-chip-row is-history-tags">
          ${state.searchHistory
            .slice(0, 6)
            .map((h) => `<button class="search-tag-chip" data-search-pick="${esc(h)}">${esc(h)}</button>`)
            .join('')}
        </div>`
          : ''
      }
      <div class="search-section-head" style="margin-bottom:8px">
        <span class="search-section-title">热榜 · 猜你想搜 · 随机</span>
        <button class="rail-more-btn" id="shuffleSearchIdleBtn" type="button" style="font-size:11.5px">↻ 换一批</button>
      </div>
      <div class="island-chip-row is-hot-tags">
        ${tags
          .map((t) => {
            const cls = t.kindTag === 'hot' ? 'is-hot' : t.kindTag === 'personal' ? 'is-personal' : 'is-random';
            const icon = t.kindTag === 'hot' ? '🔥' : t.kindTag === 'personal' ? '✦' : '🎲';
            return `<button class="search-tag-chip ${cls}" data-search-pick="${esc(t.title)}"><span class="chip-badge">${icon}</span>${esc(t.title)}</button>`;
          })
          .join('')}
      </div>
      <section id="searchRecommendationRegion" class="island-rec-region" data-prediction-active="false">
        <div class="search-section-head" style="margin-bottom:8px">
          <span class="search-section-title" id="searchRecommendationTitle">热榜与个性随机精选</span>
          <span id="searchRecommendationHint" style="font-size:11px;color:var(--text-tertiary)">${isTouchMobileOrTablet() ? '' : 'Enter 展开全屏'}</span>
        </div>
        <div id="searchRecommendationSlot" class="island-rec-slot">
          <div id="searchIdlePicks" class="island-mini-list">
            ${picks.length?picks.map((p) => renderIslandMiniRow(p.card,p.badgeKind,p.badgeText)).join(''):'<div class="island-idle-empty">暂无推荐</div>'}
          </div>
        </div>
      </section>
    `;
    hydrateImages(body);
    bindHorizontalChipScroll(body.querySelector('.island-chip-row.is-history-tags'));
    const slot=$('#searchRecommendationSlot');
    if(slot&&searchSuggestContainer)slot.appendChild(searchSuggestContainer);
    syncSearchPredictionRegion(searchSuggest?.getState?.().state||'idle');
    return;
  }

  // Stage 2: Full-Screen Filtered Results (Unified VOD + PanSou 4K + Emby + Stremio/rqbit)
  const hub = state.searchHub || { pansou_hits: [], emby_items: [], magnet_hits: [] };
  const pansouHits = hub.pansou_hits || [];
  const embyItems = hub.emby_items || [];
  const magnetHits = hub.magnet_hits || [];

  const renderHubSearchCards = (tabMode) => {
    const blocks = [];
    const provLabel = (p) =>
      ({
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
      }[p] || p);
    const renderPosterThumb = (title, posterUrl, rank) => {
      const pSrc = posterUrl ? imgProxy(posterUrl) : '';
      const rankBadge = Number.isFinite(rank) && rank > 0
        ? `<span class="search-rank-badge ${rank <= 3 ? 'top3' : ''}">#${rank}</span>`
        : '';
      return `
        <div class="search-thumb">
          ${rankBadge}
          <div class="poster-fallback-art" style="padding:8px"><div class="poster-fallback-title" style="font-size:10px">${esc(title)}</div></div>
          ${pSrc ? `<img class="poster-img" src="${esc(pSrc)}" alt="${esc(title)}" loading="lazy" />` : ''}
        </div>
      `;
    };
    const buildMetaTail = (item) =>
      [item.year, (item.genres || []).slice(0, 1).join('')].filter(Boolean).join(' · ');

    // In "全部" tab: NEVER repeat works already shown in main results (they already include all 4K lines in Detail!).
    // Only render exclusive Hub-only works, grouped 1 card per unique title.
    if (tabMode === 'all') {
      const exclusive = getExclusiveSearchHubGroups();
      if (!exclusive.length) return '';
      return `
        <div class="search-section-head" style="margin:16px 0 10px">
          <span class="search-section-title">更多 4K 独有片源（网盘 / 媒体服 / 磁力）</span>
        </div>
        <div class="search-result-list">
          ${exclusive
            .map((g, idx) => {
              const it = g.item;
              const title = it.display_title || it.title || it.label || state.searchQuery;
              const tail = buildMetaTail(it);
              const attr =
                g.channel === 'emby'
                  ? `data-search-hub-emby="${g.origIdx}"`
                  : g.channel === 'magnet'
                    ? `data-search-hub-magnet="${g.origIdx}"`
                    : `data-search-hub-pansou="${g.origIdx}"`;
              const chTag =
                g.channel === 'emby'
                  ? '媒体服原画'
                  : g.channel === 'magnet'
                    ? `4K 磁力${g.count > 1 ? ` · ${g.count}条` : ''}`
                    : `${provLabel(it.provider)}${g.count > 1 ? ` · ${g.count}条` : ''}`;
              return `
            <div class="search-result-row" ${attr}>
              ${renderPosterThumb(title, it.poster_url, idx + 1)}
              <div class="search-row-info">
                <div class="search-row-title">${esc(title)}</div>
                <div class="search-row-meta">
                  ${it.rating ? `<span class="meta-pill gold">★ ${Number(it.rating).toFixed(1)}</span>` : ''}
                  <span class="meta-pill ok">${esc(it.quality_tag || it.quality || '4K HDR')}</span>
                  <span class="meta-pill">${esc(chTag)}</span>
                  ${tail ? `<span>${esc(tail)}</span>` : ''}
                </div>
                <div class="search-row-desc">${esc(it.overview || '零水印 4K 高清通道直连，点击即可播放。')}</div>
              </div>
            </div>`;
            })
            .join('')}
        </div>`;
    }

    if (tabMode === 'emby' && embyItems.length) {
      blocks.push(`
        <div class="search-section-head" style="margin:6px 0 10px">
          <span class="search-section-title">媒体服务器原画直连（Emby / Jellyfin）</span>
        </div>
        <div class="search-result-list">
          ${embyItems
            .map((m, i) => {
              const title = m.display_title || m.label || state.searchQuery;
              const tail = buildMetaTail(m);
              return `
            <div class="search-result-row" data-search-hub-emby="${i}">
              ${renderPosterThumb(title, m.poster_url, m.rank || i + 1)}
              <div class="search-row-info">
                <div class="search-row-title">${esc(title)}</div>
                <div class="search-row-meta">
                  ${m.rating ? `<span class="meta-pill gold">★ ${Number(m.rating).toFixed(1)}</span>` : ''}
                  <span class="meta-pill ok">${esc(m.quality || '4K 原画')}</span>
                  <span class="meta-pill">媒体服零水印</span>
                  ${tail ? `<span>${esc(tail)}</span>` : ''}
                </div>
                <div class="search-row-desc">${esc(m.overview || '私人 Emby / Jellyfin 媒体服原画直出，零压缩零水印。')}</div>
              </div>
            </div>`;
            })
            .join('')}
        </div>`);
    }
    if (tabMode === 'pansou' && pansouHits.length) {
      blocks.push(`
        <div class="search-section-head" style="margin:6px 0 10px">
          <span class="search-section-title">4K 网盘直链（共 ${pansouHits.length} 条 · 已验活 · 点选直连播放）</span>
        </div>
        <div class="search-result-list">
          ${pansouHits
            .slice(0, 12)
            .map((h, i) => {
              const baseTitle = h.display_title || h.title || state.searchQuery;
              const variant = h.resource_badge ? `${baseTitle} · ${h.resource_badge}` : `${baseTitle} · ${provLabel(h.provider)} #${h.rank || i + 1}`;
              const tail = buildMetaTail(h);
              return `
            <div class="search-result-row" data-search-hub-pansou="${i}">
              ${renderPosterThumb(baseTitle, h.poster_url, h.rank || i + 1)}
              <div class="search-row-info">
                <div class="search-row-title">${esc(variant)}</div>
                <div class="search-row-meta">
                  ${h.rating ? `<span class="meta-pill gold">★ ${Number(h.rating).toFixed(1)}</span>` : ''}
                  <span class="meta-pill ok">${esc(h.quality_tag || '4K HDR')}</span>
                  <span class="meta-pill ${h.can_direct_play ? 'gold' : ''}">${h.can_direct_play ? provLabel(h.provider) : '待绑定'}</span>
                  ${tail ? `<span>${esc(tail)}</span>` : ''}
                </div>
                <div class="search-row-desc">${esc(h.overview || '零水印 4K 网盘原画直链，停播自动清理临时文件。')}</div>
              </div>
            </div>`;
            })
            .join('')}
        </div>`);
    }
    if (tabMode === 'magnet' && magnetHits.length) {
      blocks.push(`
        <div class="search-section-head" style="margin:6px 0 10px">
          <span class="search-section-title">4K 磁力原盘流（Stremio + 本机 rqbit）</span>
        </div>
        <div class="search-result-list">
          ${magnetHits
            .slice(0, 8)
            .map((m, i) => {
              const baseTitle = m.display_title || state.searchQuery || m.label;
              const addon = String(m.label || '').split('·')[0]?.trim() || 'Stremio';
              const tail = buildMetaTail(m);
              return `
            <div class="search-result-row" data-search-hub-magnet="${i}">
              ${renderPosterThumb(baseTitle, m.poster_url, m.rank || i + 1)}
              <div class="search-row-info">
                <div class="search-row-title">${esc(`${baseTitle} · ${addon} #${m.rank || i + 1}`)}</div>
                <div class="search-row-meta">
                  ${m.rating ? `<span class="meta-pill gold">★ ${Number(m.rating).toFixed(1)}</span>` : ''}
                  <span class="meta-pill ok">${esc(m.quality || '4K 原盘')}</span>
                  <span class="meta-pill">${m.playable_immediately ? '直链秒播' : 'rqbit 原盘'}</span>
                  ${tail ? `<span>${esc(tail)}</span>` : ''}
                </div>
                <div class="search-row-desc">${esc(m.overview || 'Stremio 零水印原盘流，自动唤醒本机 rqbit 边下边播。')}</div>
              </div>
            </div>`;
            })
            .join('')}
        </div>`);
    }
    return blocks.join('');
  };

  if (state.searchTab === 'pansou' || state.searchTab === 'emby' || state.searchTab === 'magnet') {
    const html = renderHubSearchCards(state.searchTab);
    if (state.searchTab === 'pansou') {
      if (html) {
        const loadingTip =
          state.cloudSearchState === 'loading'
            ? `<div class="search-stats-pill" style="margin-bottom:10px"><span class="search-stats-dot"></span>正在补充检索更多 4K 网盘直链…</div>`
            : '';
        body.innerHTML = `${loadingTip}${html}`;
      } else if (state.cloudSearchState === 'loading') {
        body.innerHTML = `
          <div class="empty-state-box">
            <h3>正在检索「${esc(state.searchQuery)}」的 4K 网盘资源…</h3>
            <p>正在请求 PanSou 盘搜节点并自动验活链接，请稍候</p>
          </div>`;
      } else if (state.cloudSearchState === 'error') {
        body.innerHTML = `
          <div class="empty-state-box">
            <h3>4K 网盘检索未完成</h3>
            <p>${esc(state.cloudSearchError || 'PanSou 节点请求失败或超时，请重试或检查节点配置')}</p>
            <div style="display:flex;gap:8px;justify-content:center;flex-wrap:wrap">
              <button class="action-btn" id="searchRetryPanSouBtn" type="button">重试网盘检索</button>
              <button class="action-btn outline" id="searchGoPanSouBtn" type="button">配置网盘 / PanSou</button>
            </div>
          </div>`;
      } else {
        body.innerHTML = `
          <div class="empty-state-box">
            <h3>未在网盘中找到「${esc(state.searchQuery)}」的有效 4K 分享</h3>
            <p>可尝试简化片名重试，或在「我的 → 网盘 4K 直链」检查 PanSou 节点与已绑定网盘</p>
            <div style="display:flex;gap:8px;justify-content:center;flex-wrap:wrap">
              <button class="action-btn outline" id="searchRetryPanSouBtn" type="button">重试网盘检索</button>
              <button class="action-btn outline" id="searchGoPanSouBtn" type="button">配置网盘 / PanSou</button>
            </div>
          </div>`;
      }
      hydrateImages(body);
      return;
    }
    body.innerHTML =
      html ||
      `<div class="empty-state-box"><h3>该通道暂无匹配资源</h3><p>可在「我的」中配置对应网盘、媒体服或插件源</p></div>`;
    hydrateImages(body);
    return;
  }

  const filtered = state.searchResults.filter((item) => {
    if (state.searchTab === 'all') return true;
    if (state.searchTab === 'local') return Boolean(item.local_path);
    return item.kind === state.searchTab && !item.local_path;
  });

  const hubHtml = state.searchTab === 'all' ? renderHubSearchCards('all') : '';

  if (!filtered.length && !hubHtml) {
    if (state.searchTab === 'all' && state.cloudSearchState === 'loading') {
      body.innerHTML = `
        <div class="empty-state-box">
          <h3>在线片源暂无命中，正在检索 4K 网盘…</h3>
          <p>PanSou 盘搜正在后台查询「${esc(state.searchQuery)}」，结果将自动出现</p>
        </div>
      `;
      return;
    }
    body.innerHTML = `
      <div class="empty-state-box">
        <h3>未找到「${esc(state.searchQuery)}」相关高清片源</h3>
        <p>可尝试简化关键词，或在「我的 → 在线影视源 / 网盘 4K 直链」中补充片源通道</p>
        <button class="action-btn outline" id="searchGoSourcesBtn">管理片源</button>
      </div>
    `;
    return;
  }

  body.innerHTML = `${filtered.length ? `<div class="search-result-list">${filtered.map(renderSearchResultRow).join('')}</div>` : ''}${hubHtml}`;
  hydrateImages(body);
}

function renderSearchResultRow(card) {
  registerCards([card]);
  const posterSrc = card.poster_url ? imgProxy(card.poster_url) : '';
  const kindLabel = card.local_path ? '本地片库' : KIND_LABELS[card.kind] || '影视';
  const metaTail = [card.year, (card.genres || []).slice(0, 1).join('')].filter(Boolean).join(' · ');
  const hubBadges = (card.badges || []).filter((b) => /4K 网盘|4K 磁力|媒体服原画/.test(String(b)));
  const primaryHubTag = hubBadges.length
    ? hubBadges.length > 1
      ? '✦ 4K 多通道'
      : `✦ ${hubBadges[0]}`
    : '';

  return `
    <div class="search-result-row" data-search-open="${esc(card.id)}" data-kind="${esc(card.kind || 'movie')}">
      <div class="search-thumb">
        <div class="poster-fallback-art" style="padding:8px"><div class="poster-fallback-title" style="font-size:10px">${esc(card.title)}</div></div>
        ${
          posterSrc
            ? `<img class="poster-img" src="${esc(posterSrc)}" alt="${esc(card.title)}" loading="lazy" />`
            : ''
        }
      </div>
      <div class="search-row-info">
        <div class="search-row-title">${esc(card.title)}</div>
        <div class="search-row-meta">
          <span class="meta-pill">${esc(kindLabel)}</span>
          ${card.rating ? `<span class="meta-pill gold">★ ${Number(card.rating).toFixed(1)}</span>` : ''}
          ${primaryHubTag ? `<span class="meta-pill gold">${esc(primaryHubTag)}</span>` : card.source_label ? `<span class="meta-pill ok">${esc(card.source_label)}</span>` : ''}
          ${metaTail ? `<span>${esc(metaTail)}</span>` : ''}
        </div>
        <div class="search-row-desc">${esc(card.overview || '高清多线正片直连，点击查看详情与选集。')}</div>
      </div>
    </div>
  `;
}

// ==================== Full-Page Detail View (Tencent Video Grouped Episodes) ====================

function buildEpisodeChunks(total, chunkSize, reverse) {
  const indices = Array.from({ length: total }, (_, i) => i);
  if (reverse) indices.reverse();
  const chunks = [];
  for (let start = 0; start < indices.length; start += chunkSize) {
    const slice = indices.slice(start, start + chunkSize);
    const firstNum = slice[0] + 1;
    const lastNum = slice[slice.length - 1] + 1;
    chunks.push({
      label: firstNum === lastNum ? `${firstNum}` : `${firstNum}-${lastNum}`,
      indices: slice,
    });
  }
  return chunks;
}

const prewarmedDetailIds = new Set();

function prewarmDetailVodStreams(_detail) {
  // Only an explicit playback attempt races exact server-admitted sources.
}

function pendingMigrationReview(id) {
  const cw=(state.continueWatching||[]).find(c=>c.id===id);
  if(cw)return isImportedMigrationHistory(cw)?cw:null;
  return (state.favorites||[]).find(c=>c.id===id&&isImportedMigrationHistory(c))||null;
}

function hasAnyConfigured4kHub() {
  const hub = getCachedHubState();
  if (!hub) return true;
  const hasPanSou = Boolean(hub.pansou?.enabled && String(hub.pansou?.api_url || '').trim());
  const hasEmby = Array.isArray(hub.emby_servers) && hub.emby_servers.some((s) => s?.enabled && String(s?.base_url || '').trim());
  const hasStremio = Array.isArray(hub.stremio_magnet?.addons) && hub.stremio_magnet.addons.some((a) => a?.enabled);
  return hasPanSou || hasEmby || hasStremio;
}

function mergeHubStreamsList(existing, incoming) {
  const out = Array.isArray(existing) ? existing.slice() : [];
  const seen = new Set(out.map((s) => getCanonicalStreamKey(s)).filter(Boolean));
  for (const st of Array.isArray(incoming) ? incoming : []) {
    const k = getCanonicalStreamKey(st);
    if (k && seen.has(k)) continue;
    if (k) seen.add(k);
    out.push(st);
  }
  return out;
}

async function fetchDetailHubAsync(detail, reqSeq) {
  const title = String(detail?.item?.title || '').trim();
  if (!title || reqSeq !== state.detailReqSeq) return;
  state.detailHubLoading = true;
  if (state.view === 'detail' && !state.detailLoading) renderDetailPage();
  try {
    const qs = new URLSearchParams({
      title,
      kind: String(detail.item?.kind || 'movie'),
      id: String(detail.item?.id || ''),
    });
    const resume = findResumeProgress(detail.item);
    const activeEp = (Array.isArray(detail.episodes) && resume?.episode_id)
      ? detail.episodes.find((ep) => String(ep.id) === String(resume.episode_id))
      : null;
    if (activeEp?.season > 0) qs.set('season', String(activeEp.season));
    if (activeEp?.episode > 0) qs.set('episode', String(activeEp.episode));
    const res = await apiGet(`/api/detail/hub?${qs.toString()}`, { timeoutMs: 21000, retries: 0 });
    if (reqSeq !== state.detailReqSeq) return;
    if (res && res.ok !== false) {
      const incomingStreams = Array.isArray(res.hub_streams) ? res.hub_streams : [];
      const incomingPansou = Array.isArray(res.pansou_hits) ? res.pansou_hits : [];
      const incomingMagnets = Array.isArray(res.magnet_hits) ? res.magnet_hits : [];
      if (state.activeDetail && state.activeDetail.item?.id === detail.item?.id) {
        state.activeDetail._hubStreams = mergeHubStreamsList(state.activeDetail._hubStreams, incomingStreams);
        if (incomingPansou.length) state.detailPansouHits = incomingPansou;
        if (incomingMagnets.length) state.detailMagnetHits = incomingMagnets;
      }
      if (state.player.open && state.player.detail?.item?.id === detail.item?.id) {
        state.player.detail._hubStreams = mergeHubStreamsList(state.player.detail._hubStreams, incomingStreams);
        populateQualityMenu();
      }
    }
  } catch {
    // non-fatal progressive enrichment
  } finally {
    if (reqSeq === state.detailReqSeq) {
      state.detailHubLoading = false;
      if (state.view === 'detail' && !state.detailLoading) renderDetailPage();
    }
  }
}

async function openDetail(kind, id, { fromSearch = false, pushNav = true, exactRequested = false, migrationReview = null } = {}) {
  migrationReview = isImportedMigrationHistory(migrationReview) ? migrationReview : pendingMigrationReview(id);
  if (pushNav) {
    pushNavSnapshot({ fromSearch });
  }
  closeSearchOverlay();
  if (state.view !== 'detail') {
    state.prevView = state.view;
  }
  state.detailReqSeq = (state.detailReqSeq || 0) + 1;
  const reqSeq = state.detailReqSeq;
  state.lastDetailTarget = { kind: kind || 'movie', id, fromSearch, exactRequested, migrationReview };
  state.detailLoading = true;
  state.detailHubLoading = false;
  state.detailLoadingCard = migrationReview || cardCache.get(id) || null;
  state.detailError = '';
  state.activeDetail = null;
  state.detailPansouHits = [];
  state.detailMagnetHits = [];
  state.detailSelectedLine = 0;
  state.detailLineFilter = uiPrefs.detailLineFilter || 'all';
  state.detailEpPage = 0;
  state.detailEpReverse = Boolean(uiPrefs.detailEpReverse);
  state.detailSynopsisOpen = false;

  setView('detail', { keepNavStack: true });
  setTopLoading(true);

  const exactAiShort = isAiShortId(id);
  try {
    const cachedTitle = state.detailLoadingCard?.title || '';
    const titleQs = exactAiShort ? `?filter_low_quality=${state.settings.filterLowQuality !== false}` : (!exactRequested && cachedTitle ? `?title=${encodeURIComponent(cachedTitle)}` : '');
    const res = await apiGet(
      `/api/detail/${encodeURIComponent(kind || 'movie')}/${encodeURIComponent(id)}${titleQs}`,
      { timeoutMs: 14000, retries: 2 }
    );
    if (reqSeq !== state.detailReqSeq) return;
    const detail = exactAiShort ? exactAiShortDetail(res, id) : (res.detail || res);
    if (detail?.item && migrationReview) {
      if (!legacyMigrationWorkMatches(migrationReview,detail.item))
        throw new Error('无法确认旧版记录对应的真实作品，请按片名和年份手动重新选择。旧记录已保留。');
      detail._migrationReview=migrationReview;
    }
    if (!detail?.item) throw new Error(res.error || '未找到影片详情');
    if (exactAiShort) {
      detail._aiShortResumeFetchedAt = Date.now();
      detail._aiShortLastWatched = await readAiShortLastWatched(detail);
      if (reqSeq !== state.detailReqSeq || state.view !== 'detail') return;
    }
    if (exactRequested && detail.item.id !== id) throw new Error('目录中的该条资源已发生变化，请返回搜索或重新搜索标题。');
    if (!exactAiShort) {
      detail._hubStreams = Array.isArray(res.hub_streams) ? res.hub_streams : [];
      detail._priorityPolicy = res.priority_policy || '4k_first';
    }
    state.activeDetail = detail;
    state.detailPansouHits = !exactAiShort && Array.isArray(res.pansou_hits) ? res.pansou_hits : [];
    state.detailMagnetHits = !exactAiShort && Array.isArray(res.magnet_hits) ? res.magnet_hits : [];
    state.detailLoading = false;
    recordTasteSignal(detail.item, 1.5);
    if (!exactAiShort) prewarmDetailVodStreams(detail);
    if (state.view === 'detail') renderDetailPage();
    // If any 4K Hub channel is configured and initial fast detail pass didn't return PanSou hits,
    // fetch slow cold 4K Hub channels asynchronously so VOD renders instantly and 4K lines appear as soon as ready.
    const hasPansouLine = (detail._hubStreams || []).some((s) => s?.source_kind === 'pansou' || String(s?.url || '').startsWith('biro-hub://pansou'));
    if (!exactAiShort && hasAnyConfigured4kHub() && !hasPansouLine && state.detailPansouHits.length === 0) {
      void fetchDetailHubAsync(detail, reqSeq);
    }
  } catch (e) {
    if (reqSeq !== state.detailReqSeq) return;
    state.detailLoading = false;
    state.detailError = e.message || '加载失败';
    if (state.view === 'detail') renderDetailPage();
  } finally {
    if (reqSeq === state.detailReqSeq) setTopLoading(false);
  }
}

function adaptDetailArtwork(heroEl, bgImg, hasDistinctBackdrop) {
  if (!heroEl) return;
  const evaluate = () => {
    if (!hasDistinctBackdrop || !bgImg || bgImg.dataset.tried === '1') {
      heroEl.classList.add('is-portrait-detail');
      return;
    }
    const nw = bgImg.naturalWidth || 0;
    const nh = bgImg.naturalHeight || 0;
    if (nw <= 0 || nh <= 0) return;
    const isPortrait = nw / Math.max(1, nh) < 1.32 || nw < 720;
    heroEl.classList.toggle('is-portrait-detail', isPortrait);
  };
  if (!hasDistinctBackdrop) {
    heroEl.classList.add('is-portrait-detail');
    return;
  }
  if (bgImg) {
    if (bgImg.complete && bgImg.naturalWidth > 0) {
      evaluate();
    }
    bgImg.addEventListener('load', evaluate);
    bgImg.addEventListener('error', () => {
      if (!bgImg.dataset.fallbackSrc || bgImg.dataset.tried === '1') {
        heroEl.classList.add('is-portrait-detail');
      }
    });
  }
}

function renderDetailPage() {
  stopHeroAutoRotate();
  const main = $('#appMain');

  // Instant visual continuity + diagonal shimmer skeletons (zero jarring blank screen / dots!)
  if (state.detailLoading) {
    const pre = state.detailLoadingCard;
    const preHasDistinctBg = Boolean(pre?.backdrop_url && pre.backdrop_url !== pre.poster_url);
    const preBg = pre ? imgProxy(pre.backdrop_url || pre.poster_url || '', { hero: true }) : '';
    const prePoster = pre ? imgProxy(pre.poster_url || pre.backdrop_url || '', { w: 520 }) : '';
    main.innerHTML = `
      <div class="detail-page">
        <section class="detail-full-hero ${preHasDistinctBg ? '' : 'is-portrait-detail'}" id="detailFullHero">
          ${preBg ? `<img class="detail-bg" id="detailBgImg" src="${esc(preBg)}" alt="" />` : ''}
          ${pre?.poster_url ? `<div class="detail-portrait-stage" aria-hidden="true"><img src="${esc(imgProxy(pre.poster_url, { hero: true }))}" alt="" /></div>` : ''}
          <div class="hero-vignette"></div>
          <button class="detail-back-btn" id="detailBackBtn">← 返回</button>
          <div class="detail-full-hero-inner">
            <div class="detail-hero-main">
              ${
                pre?.title
                  ? `<h1 class="hero-title-fallback" style="font-size:clamp(30px,4vw,48px)">${esc(pre.title)}</h1>`
                  : `<div class="skel" style="width:280px;height:44px;border-radius:12px;margin-bottom:14px"></div>`
              }
              <div style="display:flex;gap:10px;margin-bottom:18px">
                <div class="skel" style="width:68px;height:22px;border-radius:6px"></div>
                <div class="skel" style="width:120px;height:22px;border-radius:6px"></div>
                <div class="skel" style="width:92px;height:22px;border-radius:6px"></div>
              </div>
              <div style="display:flex;gap:12px">
                <div class="skel" style="width:136px;height:44px;border-radius:999px"></div>
                <div class="skel" style="width:96px;height:44px;border-radius:999px"></div>
                <div class="skel" style="width:86px;height:44px;border-radius:999px"></div>
              </div>
            </div>
            ${prePoster ? `<div class="detail-showcase-card" id="detailShowcaseCard"><img id="detailPosterImg" src="${esc(prePoster)}" alt="${esc(pre?.title || '')}" onerror="this.parentElement.style.display='none'" /></div>` : ''}
          </div>
        </section>
        <div class="detail-full-body">
          <div class="skel" style="width:140px;height:14px;margin-bottom:12px"></div>
          <div style="display:flex;gap:10px;margin-bottom:26px;overflow:hidden">
            ${Array.from({ length: 4 }, () => `<div class="skel" style="width:138px;height:38px;border-radius:12px;flex-shrink:0"></div>`).join('')}
          </div>
          <div class="ep-panel">
            <div class="skel" style="width:120px;height:18px;margin-bottom:16px"></div>
            <div class="ep-tile-grid">
              ${Array.from({ length: 16 }, () => `<div class="skel" style="height:44px;border-radius:10px"></div>`).join('')}
            </div>
          </div>
          <div style="display:flex;flex-direction:column;gap:10px;max-width:740px">
            <div class="skel" style="width:100%;height:13px"></div>
            <div class="skel" style="width:92%;height:13px"></div>
            <div class="skel" style="width:68%;height:13px"></div>
          </div>
        </div>
      </div>
    `;
    adaptDetailArtwork($('#detailFullHero'), $('#detailBgImg'), preHasDistinctBg);
    $('#detailBackBtn')?.addEventListener('click', () => navigateBack());
    return;
  }

  if (state.detailError || !state.activeDetail) {
    main.innerHTML = `
      <div class="page-shell">
        <div class="empty-state-box">
          <h3>详情加载失败</h3>
          <p>${esc(state.detailError || '暂无法获取该片信息')}</p>
          <div style="display:flex;gap:10px;justify-content:center;flex-wrap:wrap">
            <button class="action-btn" id="detailErrRetry">重新加载</button>
            <button class="action-btn outline" id="detailErrBack">返回上一页</button>
          </div>
        </div>
      </div>
    `;
    $('#detailErrRetry')?.addEventListener('click', () => {
      const t = state.lastDetailTarget;
      if (t?.id) openDetail(t.kind, t.id, { fromSearch: t.fromSearch, pushNav: false, exactRequested: t.exactRequested, migrationReview:t.migrationReview });
      else navigateBack();
    });
    $('#detailErrBack')?.addEventListener('click', () => navigateBack());
    return;
  }

  const data = state.activeDetail;
  const item = data.item;
  const migrationReview=data._migrationReview;
  const migrationResume=resolveLegacyMigrationResume(migrationReview,data);
  const exactAiShort = data._aiShortExact || isAiShortItem(item) || isAiShortId(item.id);
  const officialWatchUrl=exactAiShort&&item.ai_short?.availability==='official_watch'?validOfficialWatchUrl(item.ai_short.official_watch_url):null;
  const officialEpisodeUrl=ep=>officialWatchUrl?validOfficialWatchUrl(item.ai_short.official_episode_links?.find(e=>String(e.episode_id)===String(ep?.id))?.official_watch_url):null;
  registerCards([item]);

  const hasDistinctBackdrop = Boolean(item.backdrop_url && item.backdrop_url !== item.poster_url);
  const bg = imgProxy(item.backdrop_url || item.poster_url || '', { hero: true });
  const bgFallback = imgProxy(item.poster_url || '', { hero: true });
  const posterSrc = imgProxy(item.poster_url || item.backdrop_url || '', { w: 520 });
  const logo = item.clear_logo_url ? imgProxy(item.clear_logo_url, { hero: true }) : '';
  const fav = isFavorited(item.id);
  const eps = data.episodes || [];
  const lastWatched=eps.length?visibleAiShortLastWatched(data):getLastWatchedEpisode(item.id);
  const lastEpIdx = lastWatched && eps.length ? Math.max(0, Math.min(lastWatched.epIdx, eps.length - 1)) : 0;
  const lastEpNum=eps.length?episodeDisplayLabel(eps[lastEpIdx]):'';
  const baseStreams=getUnifiedEpisodeStreams(data,eps.length?lastEpIdx:0);
  const rawHubCandidates = exactAiShort ? [] : mergeHubStreamsList(
    data._hubStreams || [],
    [
      ...(state.detailPansouHits || []).slice(0, 8).map((h, i) => ({
        id: `hub:pansou:${h.provider || 'quark'}:${i}`,
        label: `✦ ${h.provider === 'quark' ? '夸克网盘' : h.provider === 'uc' ? 'UC 网盘' : h.provider === 'baidu' ? '百度网盘' : h.provider === 'aliyun' ? '阿里云盘' : h.provider === '123' ? '123 云盘' : (h.provider || '网盘')} #${i + 1} · ${h.quality_tag || '4K HDR'}${h.can_direct_play ? '' : ' (待绑定)'}`,
        quality: `${h.quality_tag || '4K HDR'} · 零水印`,
        url: `biro-hub://pansou?provider=${encodeURIComponent(h.provider || 'quark')}&share_url=${encodeURIComponent(h.share_url || '')}&passcode=${encodeURIComponent(h.passcode || '')}&title=${encodeURIComponent(h.title || item.title || '')}`,
        format: 'mp4',
        source_kind: 'pansou',
      })),
      ...(state.detailMagnetHits || []).slice(0, 4).filter((m) => m?.magnet || m?.url).map((m, i) => ({
        id: `hub:magnet:${i}`,
        label: `✦ ${m.label || `磁力 #${i + 1}`}`,
        quality: m.quality || '4K 原盘',
        url: m.playable_immediately && m.url ? m.url : `biro-hub://magnet?magnet=${encodeURIComponent(m.magnet || '')}`,
        format: 'mp4',
        source_kind: m.playable_immediately && m.url ? 'stremio' : 'magnet',
      })),
    ]
  );
  const isAllowedHubCandidate = (line) =>
    ['emby', 'jellyfin', 'stremio', 'pansou', 'magnet'].includes(String(line?.source_kind || '')) &&
    (/^https?:\/\//i.test(line?.url || '') || /^biro-hub:\/\/(pansou|magnet)\b/i.test(line?.url || ''));
  const relatedHub = exactAiShort
    ? []
    : rawHubCandidates
        .filter((line) => isAllowedHubCandidate(line) && !baseStreams.some((st) => getCanonicalStreamKey(st) === getCanonicalStreamKey(line)))
        .slice(0, 16);
  // Merge all 4K PanSou / Magnet / Media-Server candidates directly into the ONE unified line bar (zero duplicate panels!).
  const streams = relatedHub.length ? [...baseStreams, ...relatedHub] : baseStreams;
  if (state.detailSelectedLine >= streams.length) state.detailSelectedLine = 0;
  const hasStreams=streams.length>0||eps.some((_,i)=>getUnifiedEpisodeStreams(data,i).length>0);
  const playText = officialWatchUrl ? '前往官网观看' : !hasStreams
    ? '暂无线路'
    : lastWatched && lastWatched.pos > 3
      ? eps.length
        ? `继续播放 · ${lastEpNum} ${formatTime(lastWatched.pos)}`
        : `继续播放 · ${formatTime(lastWatched.pos)}`
      : '立即播放';

  const synopsis = item.overview || (exactAiShort ? '该来源暂未提供剧情简介。' : '高清多线正片直连，支持 AI 画质超分、光流补帧与臻彩色彩。');
  const isLongSynopsis = synopsis.length > 95;

  // Tencent Video-style grouped episodes (chunk size 20)
  const buildDetailEpTilesHtml = (chunks) => {
    if (state.detailEpPage >= chunks.length) state.detailEpPage = 0;
    const activeChunk = chunks[state.detailEpPage] || { indices: [] };
    return activeChunk.indices
      .map((epIdx) => {
        const ep = eps[epIdx];
        const shortLbl =
          officialWatchUrl&&item.ai_short?.numbering_ambiguous ? (ep.title||'官方分集') :
          ep.title && ep.title.length <= 6 && /\d/.test(ep.title)
            ? ep.title.replace(/^第/, '').replace(/集$/, '')
            : (Number(ep.episode)>0?String(ep.episode).padStart(2,'0'):(ep.title||'未标注'));
        const isLastEp = Boolean(lastWatched && epIdx === lastEpIdx);
        const epSavedSec=stableEpisodeId(data,epIdx)?(getStableLocalEpisodeProgress(item.id,ep.id)?.pos||legacyEpisodeResume(data,epIdx)?.pos||0):getSavedEpisodeProgress(item.id,epIdx);
        const baseTitle=ep.title||episodeDisplayLabel(ep);
        const tileTitle = epSavedSec > 3 ? `${baseTitle} · 已看 ${formatTime(epSavedSec)}` : baseTitle;
        return `<button class="ep-tile-btn ${isLastEp ? 'is-last-watched' : ''}" data-play-ep="${epIdx}" title="${esc(tileTitle)}" ${exactAiShort&&!getUnifiedEpisodeStreams(data,epIdx).length&&!officialEpisodeUrl(ep)?'disabled':''}>${esc(shortLbl)}</button>`;
      })
      .join('');
  };

  const buildDetailEpRangeTabsHtml = (chunks) =>
    chunks
      .map(
        (ch, idx) =>
          `<button class="ep-range-tab ${idx === state.detailEpPage ? 'active' : ''}" data-detail-ep-page="${idx}">${esc(ch.label)}</button>`
      )
      .join('');

  const epChunks = eps.length ? buildEpisodeChunks(eps.length, 20, state.detailEpReverse) : [];
  if (state.detailEpPage >= epChunks.length) state.detailEpPage = 0;

  main.innerHTML = `
    <div class="detail-page view-enter" id="detailPageShell" data-item-id="${esc(item.id)}">
      <section class="detail-full-hero ${hasDistinctBackdrop ? '' : 'is-portrait-detail'}" id="detailFullHero">
        ${
          bg
            ? `<img class="detail-bg" id="detailBgImg" src="${esc(bg)}" data-fallback-src="${esc(bgFallback)}" alt="" onerror="if(this.dataset.fallbackSrc&&this.src!==this.dataset.fallbackSrc&&!this.dataset.tried){this.dataset.tried='1';this.src=this.dataset.fallbackSrc;}else{this.style.display='none';}" />`
            : ''
        }
        <div class="detail-portrait-stage" aria-hidden="true">${bgFallback ? `<img src="${esc(bgFallback)}" alt="" />` : ''}</div>
        <div class="hero-vignette"></div>
        <button class="detail-back-btn" id="detailBackBtn">← 返回</button>

        <div class="detail-full-hero-inner">
          <div class="detail-hero-main">
            ${
              logo
                ? `<img class="hero-clearlogo" style="max-height:88px;margin-bottom:14px" src="${esc(logo)}" alt="${esc(item.title)}" onerror="this.style.display='none';this.nextElementSibling.classList.remove('hidden')" />
                   <h1 class="hero-title-fallback hidden" style="font-size:clamp(30px,4vw,48px)">${esc(item.title)}</h1>`
                : `<h1 class="hero-title-fallback" style="font-size:clamp(30px,4vw,48px)">${esc(item.title)}</h1>`
            }
            <div class="hero-meta-row">
              ${item.rating ? `<span class="spec-badge rating">★ ${Number(item.rating).toFixed(1)}</span>` : ''}
              ${[item.year, item.runtime, item.genres?.length ? item.genres.slice(0, 4).join(' / ') : ''].filter(Boolean).length ? `<span>${esc([item.year, item.runtime, item.genres?.length ? item.genres.slice(0, 4).join(' / ') : ''].filter(Boolean).join(' · '))}</span>` : ''}
              <span class="spec-badge">${esc(item.source_label || KIND_LABELS[item.kind] || '资源')}</span>
              ${exactAiShort ? `<span class="spec-badge">${esc(item.ai_short?.status === 'confirmed' ? 'AI 分类已确认' : 'AI 来源标注')}</span>` : ''}
            </div>
            <div class="hero-actions" style="margin-top:18px">
              <button class="btn-primary-cinema" id="detailPlayPrimary" ${exactAiShort && !hasStreams && !officialWatchUrl ? 'disabled' : ''}>${SVG_PLAY}<span>${esc(officialWatchUrl||hasStreams ? playText : exactAiShort ? '暂无可播线路' : '进播放器深度检索')}</span></button>
              <button class="btn-secondary-cinema frosted" id="detailFavBtn"><span>${fav ? '✓ 已收藏' : '+ 收藏'}</span></button>
              <button class="btn-secondary-cinema frosted" id="detailCastBtn" ${exactAiShort&&!hasStreams?'disabled':''}><span>投屏</span></button>
            </div>
          </div>
          ${posterSrc ? `<div class="detail-showcase-card" id="detailShowcaseCard"><img id="detailPosterImg" src="${esc(posterSrc)}" alt="${esc(item.title)}" onerror="this.parentElement.style.display='none'" /></div>` : ''}
        </div>
      </section>

      <div class="detail-full-body">
        ${migrationReview ? `<section class="settings-group" style="margin-bottom:18px">
          <div class="setting-row-label">旧版记录：${esc(migrationReview.title)} · ${esc(migrationReview.year || '年份未知')}</div>
          <p class="setting-row-desc">${migrationResume ? `已核对作品和确切分集：${esc(migrationResume.episodeLabel)}，旧位置 ${formatTime(migrationResume.positionSec)}。请确认后恢复。` : '旧版记录已保留，但无法确认旧分集或位置；请手动选集，从新记录开始。'}</p>
          ${migrationResume && !officialWatchUrl && getUnifiedEpisodeStreams(data,migrationResume.episodeIndex).length ? '<button type="button" class="action-btn outline" id="migrationResumeConfirmed">确认从旧位置续播</button>' : ''}
        </section>` : ''}
        <!-- Unified Compact Line Switcher (VOD + 4K PanSou + 4K Magnet + Emby in ONE clean bar, zero duplicate panels!) -->
        ${(() => {
          if (!streams.length) {
            if(officialWatchUrl)return `<div class="empty-state-box" style="margin-bottom:24px"><h3>官方播放入口</h3><p>本应用不提供该作品的内置播放。</p></div>`;
            return `<div class="empty-state-box" style="margin-bottom:24px">
                 <h3>${exactAiShort ? '当前条目暂无可用线路' : '暂未匹配到该片可用高清正片线路'}</h3>
                 <p>${exactAiShort ? '请返回 AI 短剧专区刷新或管理已接入的来源；不会替换为其他同名影片。' : '我们严格拒绝货不对版的替代影片，你可前往「我的 → 在线影视源 / 网盘 4K 直链」补充片源'}</p>
                 <button class="action-btn outline" id="detailGoSourcesBtn">去管理片源</button>
               </div>`;
          }
          const classifyLine = (st) => {
            const sk = String(st.source_kind || '');
            if (sk === 'pansou' || String(st.url || '').startsWith('biro-hub://pansou')) return 'pansou';
            if (sk === 'magnet' || sk === 'stremio' || String(st.url || '').startsWith('biro-hub://magnet')) return 'magnet';
            if (sk === 'emby') return 'emby';
            return 'vod';
          };
          const bucketCounts = { all: streams.length, pansou: 0, emby: 0, magnet: 0, vod: 0 };
          streams.forEach((st) => {
            bucketCounts[classifyLine(st)] += 1;
          });
          if (state.detailLineFilter !== 'all' && !bucketCounts[state.detailLineFilter]) {
            state.detailLineFilter = 'all';
          }
          const activeFilter = state.detailLineFilter || 'all';
          const filterDefs = [
            ['all', `全部 ${bucketCounts.all}`],
            ['pansou', `4K 网盘 ${bucketCounts.pansou}`],
            ['emby', `媒体服 ${bucketCounts.emby}`],
            ['magnet', `4K 磁力 ${bucketCounts.magnet}`],
            ['vod', `在线极速 ${bucketCounts.vod}`],
          ].filter(([k]) => k === 'all' || bucketCounts[k] > 0);
          const showFilterBar = filterDefs.length > 2;
          const visibleLines = streams
            .map((st, idx) => ({ st, idx, cat: classifyLine(st) }))
            .filter(({ cat }) => activeFilter === 'all' || cat === activeFilter);
          const selStream = streams[state.detailSelectedLine] || streams[0];
          const selIsShare = selStream && (classifyLine(selStream) === 'pansou' || classifyLine(selStream) === 'magnet');

          return `
          <div class="detail-line-head">
            <div class="detail-line-head-left">
              <span class="search-section-title">可用线路候选 (${streams.length})${state.detailHubLoading ? ' · 检索中…' : ''}</span>
              ${
                showFilterBar
                  ? `<div class="detail-line-filters" id="detailLineFilterBar">
                      ${filterDefs
                        .map(
                          ([k, lbl]) =>
                            `<button class="detail-line-filter-btn ${activeFilter === k ? 'active' : ''}" data-line-filter="${k}" type="button">${esc(lbl)}</button>`
                        )
                        .join('')}
                    </div>`
                  : ''
              }
            </div>
            <div class="detail-line-head-actions">
              <button class="hub-chip-btn ${selIsShare ? '' : 'hidden'}" id="detailCopyLineBtn" type="button">复制链接</button>
              <button class="hub-chip-btn" id="detailManageHubBtn" type="button">管理片源</button>
            </div>
          </div>
          <div class="line-pill-bar" id="detailLineBar">
            ${visibleLines
              .map(
                ({ st, idx }) => `
                <button class="line-pill ${idx === state.detailSelectedLine ? 'active' : ''}" data-select-line="${idx}" title="${esc(st.label)}">
                  <span class="line-pill-label">${esc(st.label)}</span>
                  <span class="line-pill-qual">${esc(formatSourceQuality(st))}</span>
                </button>`
              )
              .join('')}
          </div>`;
        })()}
        <!-- Tencent Video-Style Grouped Paginated Episode Panel (ZERO-FLASH Surgical Updates!) -->
        ${
          eps.length
            ? `
          <section class="ep-panel">
            <div class="ep-panel-head">
              <div class="ep-panel-title">
                <span>选集</span>
                <span class="ep-panel-sub">${officialWatchUrl&&item.ai_short?.numbering_ambiguous?'同号可能属于不同季，顺序以官网为准':`共 ${eps.length} 集 · 分组快速直达`}</span>
              </div>
              <button class="ep-sort-btn" id="detailEpSortBtn">${state.detailEpReverse ? '倒序 ↓' : '正序 ↑'}</button>
            </div>
            ${
              epChunks.length > 1
                ? `<div class="ep-range-tabs" id="detailEpRangeTabs" data-glider-group>
                    ${buildDetailEpRangeTabsHtml(epChunks)}
                  </div>`
                : ''
            }
            <div class="ep-tile-grid" id="detailEpGrid">
              ${buildDetailEpTilesHtml(epChunks)}
            </div>
          </section>`
            : ''
        }

        <!-- Clean Collapsible Synopsis & Cast -->
        <div class="detail-grid-2">
          <div class="synopsis-box">
            <div class="search-section-head" style="margin-bottom:8px">
              <span class="search-section-title">剧情简介</span>
            </div>
            <p class="synopsis-text ${isLongSynopsis && !state.detailSynopsisOpen ? 'clamped' : ''}" id="detailSynopsisText">${esc(synopsis)}</p>
            ${
              isLongSynopsis
                ? `<button class="fold-toggle-btn" id="toggleSynopsisBtn">${state.detailSynopsisOpen ? '收起简介 ▴' : '展开全部简介 ▾'}</button>`
                : ''
            }
          </div>
          <div class="detail-credits">
            <div class="search-section-head" style="margin-bottom:8px">
              <span class="search-section-title">演职员与影片信息</span>
            </div>
            ${officialWatchUrl&&item.ai_short?.creator ? `<div><strong>创作者：</strong>${esc(item.ai_short.creator)}</div>` : item.director?.length ? `<div><strong>${officialWatchUrl?'创作者':'导演'}：</strong>${esc(item.director.join('、'))}</div>` : ''}
            ${item.cast?.length ? `<div><strong>主演：</strong>${esc(item.cast.slice(0, 8).join('、'))}</div>` : ''}
            ${item.awards ? `<div><strong>荣誉：</strong>${esc(item.awards)}</div>` : ''}
            <div><strong>资源状态：</strong>${esc(item.source_label || '来源待验证')}</div>
          </div>
        </div>
      </div>
    </div>
  `;

  adaptDetailArtwork($('#detailFullHero'), $('#detailBgImg'), hasDistinctBackdrop);
  requestAnimationFrame(() => syncAllGliders(main, { immediate: true }));

  const copySelectedHubLine = () => {
    const st = streams[state.detailSelectedLine];
    if (!st?.url) return;
    let text = st.url;
    if (String(st.url).startsWith('biro-hub://')) {
      try {
        const u = new URL(st.url);
        if (u.hostname === 'pansou') {
          const share = u.searchParams.get('share_url') || '';
          const code = u.searchParams.get('passcode') || '';
          text = code ? `${share} 提取码: ${code}` : share;
        } else if (u.hostname === 'magnet') {
          text = u.searchParams.get('magnet') || st.url;
        }
      } catch {
        // fallback to raw url
      }
    }
    navigator.clipboard?.writeText(text).catch(() => {});
    showToast('已复制该线路分享/磁力链接');
  };

  const launchSelectedDetailLine = (lineIdx, targetEpIdx) => {
    const line = streams[lineIdx] || streams[0];
    if (!line) {
      launchPlayer(data, 0, targetEpIdx, { manualLine: true });
      return;
    }
    const targetKey = getCanonicalStreamKey(line);
    const isHubLine =
      isAllowedHubCandidate(line) &&
      relatedHub.some((h) => getCanonicalStreamKey(h) === targetKey);
    if (!isHubLine) {
      launchPlayer(data, lineIdx, targetEpIdx, {
        manualLine: true,
        preferredStreamKey: targetKey,
      });
      return;
    }
    let hubReplay = { kind: 'direct', source_kind: line.source_kind, url: line.url, label: line.label };
    if (String(line.url || '').startsWith('biro-hub://pansou')) {
      try {
        const u = new URL(line.url);
        hubReplay = {
          kind: 'pansou',
          provider: u.searchParams.get('provider') || 'quark',
          share_url: u.searchParams.get('share_url') || '',
          passcode: u.searchParams.get('passcode') || '',
          title: u.searchParams.get('title') || item.title || '',
        };
      } catch {}
    } else if (String(line.url || '').startsWith('biro-hub://magnet')) {
      try {
        const u = new URL(line.url);
        hubReplay = { kind: 'magnet', magnet: u.searchParams.get('magnet') || '', label: line.label || '', quality: line.quality || '4K' };
      } catch {}
    }
    const orderedHub = [line, ...relatedHub.filter((h) => getCanonicalStreamKey(h) !== targetKey)];
    const hubDetail = {
      ...data,
      item: { ...item, hubReplay },
      _manualHubSelection: true,
      _hubStreams: mergeHubStreamsList(orderedHub, data._hubStreams || []),
      streams: mergeHubStreamsList(orderedHub, data.streams || []),
    };
    const mergedForEp = getUnifiedEpisodeStreams(hubDetail, targetEpIdx);
    const pickedIdx = Math.max(0, mergedForEp.findIndex((st) => getCanonicalStreamKey(st) === targetKey));
    launchPlayer(hubDetail, pickedIdx, targetEpIdx, { manualLine: true, preferredStreamKey: targetKey });
  };

  $('#detailBackBtn')?.addEventListener('click', () => navigateBack());
  $('#detailGoSourcesBtn')?.addEventListener('click', () => openProfilePage('vod', { pushNav: true }));
  $('#detailManageHubBtn')?.addEventListener('click', () => openProfilePage(null, { pushNav: true }));
  $('#detailCopyLineBtn')?.addEventListener('click', copySelectedHubLine);
  $('#detailLineFilterBar')?.addEventListener('click', (e) => {
    const btn = e.target.closest('[data-line-filter]');
    if (!btn) return;
    const nextFilter = btn.dataset.lineFilter || 'all';
    state.detailLineFilter = nextFilter;
    saveUiPrefs({ detailLineFilter: nextFilter });
    renderDetailPage();
  });
  $('#migrationResumeConfirmed')?.addEventListener('click', () => {
    const verified=resolveLegacyMigrationResume(data._migrationReview,data);
    if(!verified||officialWatchUrl||!getUnifiedEpisodeStreams(data,verified.episodeIndex).length)return;
    if(!window.confirm(`确认 ${data.item.title} (${data.item.year}) ${verified.episodeLabel}，从旧版 ${formatTime(verified.positionSec)} 续播？不同剪辑版本的时长可能不同。`))return;
    launchPlayer(data,0,verified.episodeIndex,{manualLine:true,resumeAt:verified.positionSec,migrationResumeConfirmed:true});
  });
  $('#detailPlayPrimary')?.addEventListener('click', () => {
    if(officialWatchUrl){openExternalLink(officialWatchUrl);return;}
    if (exactAiShort && !hasStreams) return;
    const targetEp = lastWatched && eps.length ? lastEpIdx : 0;
    launchSelectedDetailLine(state.detailSelectedLine, targetEp);
  });
  $('#detailFavBtn')?.addEventListener('click', (e) => {
    const added = toggleFavorite(item);
    e.currentTarget.innerHTML = `<span>${added ? '✓ 已收藏' : '+ 收藏'}</span>`;
  });
  $('#detailCastBtn')?.addEventListener('click', () => openCastModal(item));

  // Surgical in-place Synopsis toggle (ZERO flash / jump!)
  $('#toggleSynopsisBtn')?.addEventListener('click', (e) => {
    state.detailSynopsisOpen = !state.detailSynopsisOpen;
    $('#detailSynopsisText')?.classList.toggle('clamped', !state.detailSynopsisOpen);
    e.currentTarget.textContent = state.detailSynopsisOpen ? '收起简介 ▴' : '展开全部简介 ▾';
  });

  // Surgical in-place Line switcher (ZERO flash / scroll reset!)
  $('#detailLineBar')?.addEventListener('click', (e) => {
    const btn = e.target.closest('[data-select-line]');
    if (!btn) return;
    state.detailSelectedLine = Number(btn.dataset.selectLine);
    $$('[data-select-line]', $('#detailLineBar')).forEach((b) => {
      b.classList.toggle('active', Number(b.dataset.selectLine) === state.detailSelectedLine);
    });
    const sel = streams[state.detailSelectedLine];
    const isShare = Boolean(sel && String(sel.url || '').startsWith('biro-hub://'));
    $('#detailCopyLineBtn')?.classList.toggle('hidden', !isShare);
    if (!eps.length) {
      launchSelectedDetailLine(state.detailSelectedLine, 0);
    }
  });

  // Surgical in-place Episode Sort & Range Tabs with smooth linear glider!
  $('#detailEpSortBtn')?.addEventListener('click', (e) => {
    state.detailEpReverse = !state.detailEpReverse;
    saveUiPrefs({ detailEpReverse: state.detailEpReverse });
    state.detailEpPage = 0;
    e.currentTarget.textContent = state.detailEpReverse ? '倒序 ↓' : '正序 ↑';
    const nextChunks = buildEpisodeChunks(eps.length, 20, state.detailEpReverse);
    const tabsEl = $('#detailEpRangeTabs');
    if (tabsEl) {
      tabsEl.innerHTML = buildDetailEpRangeTabsHtml(nextChunks);
      syncSlidingGlider(tabsEl, { immediate: true });
    }
    const gridEl = $('#detailEpGrid');
    if (gridEl) gridEl.innerHTML = buildDetailEpTilesHtml(nextChunks);
  });

  $('#detailEpRangeTabs')?.addEventListener('click', (e) => {
    const btn = e.target.closest('[data-detail-ep-page]');
    if (!btn) return;
    state.detailEpPage = Number(btn.dataset.detailEpPage);
    const tabsEl = $('#detailEpRangeTabs');
    $$('[data-detail-ep-page]', tabsEl).forEach((b) => {
      b.classList.toggle('active', Number(b.dataset.detailEpPage) === state.detailEpPage);
    });
    syncSlidingGlider(tabsEl);
    const nextChunks = buildEpisodeChunks(eps.length, 20, state.detailEpReverse);
    const gridEl = $('#detailEpGrid');
    if (gridEl) gridEl.innerHTML = buildDetailEpTilesHtml(nextChunks);
  });

  $('#detailEpGrid')?.addEventListener('click', (e) => {
    const btn = e.target.closest('[data-play-ep]');
    if (!btn||btn.disabled) return;
    const targetIndex=Number(btn.dataset.playEp);
    if(officialWatchUrl){const url=officialEpisodeUrl(eps[targetIndex]);if(url)openExternalLink(url);return;}
    launchSelectedDetailLine(state.detailSelectedLine, targetIndex);
  });
}

function resetPlayerVisualStage() {
  destroyHls();
  decodeArbiter.stopSession();
  stopPrefetchStatsPolling();
  stopWebCodecsPlayer();
  if (webcodecsCanvas) {
    try {
      const ctx2d = webcodecsCanvas.getContext('2d');
      ctx2d?.clearRect(0, 0, webcodecsCanvas.width || 1, webcodecsCanvas.height || 1);
    } catch {
      // ignore
    }
    webcodecsCanvas.classList.add('hidden');
  }
  webgl.setZeroCopyBypass(false);
  webgl.stop();
  webgl.clearFrame?.();
  if (state.player.nativeEmbedded || mpvRemote.isActive()) {
    exitEmbeddedNativeHost({ stopMpv: true, suppressResume: true });
  }
  if (videoEl) {
    try {
      videoEl.pause();
      videoEl.removeAttribute('src');
      videoEl.poster = '';
      videoEl.load();
      videoEl.style.visibility = '';
    } catch {
      // ignore
    }
  }
  subtitleCtrl.clear();
  danmaku.clear?.();
  hidePlayerEmptyState();
}

function hidePlayerEmptyState() {
  $('#playerEmptyState')?.classList.add('hidden');
  $('#playerEmptySearchBtn')?.classList.remove('hidden');
  const retry = $('#playerEmptyRetryBtn');
  if (retry) retry.textContent = '重新深度检索';
  state.player.emptyRescueTarget = null;
}

function showPlayerEmptyState({ kind = 'movie', id = '', title = '', reason = '' } = {}) {
  if (finishFailedPlayback(state.player.streamLoadId, 'no_source', { kind, id, title })) {
    if (reason && !isAiShortId(id) && !isAiShortItem(state.player.detail?.item)) {
      const desc = $('#playerEmptyDesc'); if (desc) desc.textContent = reason;
    }
  }
}

async function runInPlayerDeepEnrich({ kind, id, title, seq = null, loadId = null } = {}) {
  const exactAiShort = isAiShortId(id);
  const loaderText = $('#loaderText');
  if (loaderText) loaderText.textContent = exactAiShort ? '正在重新核对 AI 短剧的专属片源…' : '正在检查可用片源…';
  $('#playerLoader')?.classList.remove('hidden');
  hidePlayerEmptyState();
  try {
    const res = exactAiShort
      ? await apiGet(`/api/detail/${encodeURIComponent(kind || 'series')}/${encodeURIComponent(id)}?filter_low_quality=${state.settings.filterLowQuality !== false}`, { timeoutMs: 18000, retries: 0, signal: playbackSession.controller.signal })
      : await apiPost('/api/detail/enrich', { kind: kind || 'movie', id: id || '', title: title || null }, { timeoutMs: 20000, retries: 0, signal: playbackSession.controller.signal });
    if (!state.player.open) return null;
    if (seq !== null && state.player.quickPlaySeq !== seq) return null;
    if (loadId !== null && state.player.streamLoadId !== loadId) return null;
    const detail = exactAiShort ? exactAiShortDetail(res, id) : (res?.detail || null);
    if (!detail?.item) return null;
    if (!exactAiShort) {
      detail._hubStreams = Array.isArray(res.hub_streams) ? res.hub_streams : [];
      detail._priorityPolicy = res.priority_policy || '4k_first';
    }
    detail._deepEnriched = true;
    const hasAny=detail.episodes?.length?detail.episodes.some((_,i)=>getUnifiedEpisodeStreams(detail,i).length>0):getUnifiedEpisodeStreams(detail,0).length>0;
    return hasAny ? detail : null;
  } catch {
    return null;
  }
}

async function quickPlay(kind, id, { fromContinueWatching = false } = {}) {
  const migrationReview=pendingMigrationReview(id);
  if(migrationReview){
    const matched=migrationReview.matchedCardId;
    const target=/^(pansou|magnet|hub|emby):/i.test(String(id))&&matched?matched:id;
    return openDetail(kind||migrationReview.kind,target,{migrationReview});
  }
  const exactAiShort = isAiShortId(id);
  const marker = cardCache.get(id)?.ai_short || state.continueWatching.find(c=>c.id===id)?.ai_short || state.favorites.find(c=>c.id===id)?.ai_short;
  if(exactAiShort&&!isPlayerWindow()&&marker?.availability!=='native_source'){
    // Unknown/official-only listings open the ordinary detail view; never start
    // a media or progress session on the strength of metadata or an external URL.
    return openDetail(kind||'series',id,{exactRequested:true});
  }
  // Windows Desktop: run the whole quick-play flow (loader, line resolve, empty states) inside the
  // independent player window so the main window never shows any player layer.
  if (isWindowsDesktop() && !isPlayerWindow() && !isTouchPlayerShell()) {
    closeSearchIsland();
    const sent = desktopIpc('open_player_window', {
      payload: JSON.stringify({
        quickPlay: { kind, id, fromContinueWatching: Boolean(fromContinueWatching), card: cardCache.get(id) || null },
      }),
    });
    if (sent) return;
  }
  const seq = (state.player.quickPlaySeq = (state.player.quickPlaySeq || 0) + 1);
  const cwEntry = (state.continueWatching || []).find((c) => c.id === id) || null;
  const cached = cwEntry ? { ...(cardCache.get(id) || {}), ...cwEntry } : cardCache.get(id);
  const titleText = cached?.episodeLabel
    ? `${cached?.title || '正在加载影片'} · ${cached.episodeLabel}`
    : (cached?.title || '正在加载影片');
  const subHint = cached?.hubReplay
    ? `正在恢复 ${cached.sourceLabel || '4K'} 直连续播…`
    : '正在连接片源…';

  // Immediately clear any previous video/WebGL/WebCodecs frame BEFORE showing the new player screen!
  resetPlayerVisualStage();
  closeSearchIsland();
  state.player.open = true;
  state.player.detail = null;
  state.player.pendingPlaybackTarget = {kind:kind||'movie',id,title:cached?.title||''};
  state.player.streamLoadId = playbackSession.begin(0);
  playerLoadingUi.begin(state.player.streamLoadId, { phase: 'resolving', timeoutMs: 40000, resetDeadline: true });
  resetHudTimeline();
  closeAllPopovers();
  resetMobilePlayerState();
  $('#playerToolsFold')?.classList.remove('is-open');
  $('#oneshotHint')?.classList.add('hidden');
  $('#skipIntroWrap')?.classList.add('hidden');
  const titleEl = $('#playerTitle');
  if (titleEl) titleEl.textContent = titleText;
  const subEl = $('#playerSubtitle');
  if (subEl) subEl.textContent = subHint;
  const loaderTextEl = $('#loaderText');
  if (loaderTextEl) loaderTextEl.textContent = subHint;
  $('#playerLoader')?.classList.remove('hidden');
  const ov = $('#playerOverlay');
  ov?.classList.remove('hidden', 'is-closing');
  document.body.classList.add('player-open');
  syncBodyModalLock();
  syncNativeShellState();
  bumpHud();

  setTopLoading(true);
  const tryReplayHubItem = () => {
    if(exactAiShort)return false;
    const hr=cached?.hubReplay;
    if(!hr||(!/^(pansou|magnet|hub|emby):/i.test(String(id||''))&&hr.verified_item_id!==id))return false;
    let streamUrl = '';
    let sourceKind = hr.kind || 'hub';
    let label = cached.sourceLabel || '4K 直连';
    let selectedCloudFile = null;
    if (hr.kind === 'pansou' && hr.share_url) {
      const epNum = Number(hr.episode) || Number(String(cached.episodeLabel || '').match(/(\d{1,4})/)?.[1]) || null;
      streamUrl = `biro-hub://pansou?provider=${encodeURIComponent(hr.provider || 'quark')}&share_url=${encodeURIComponent(hr.share_url)}&passcode=${encodeURIComponent(hr.passcode || '')}&title=${encodeURIComponent(hr.title || cached.title || '')}${epNum ? `&episode=${encodeURIComponent(String(epNum))}` : ''}`;
      label = `${cached.sourceLabel || hr.provider || '网盘'} · ${cached.qualityTag || '4K'}`;
      if (hr.selected_file?.fid) {
        selectedCloudFile = { ...hr.selected_file };
      }
    } else if (hr.kind === 'magnet' && hr.magnet) {
      streamUrl = `biro-hub://magnet?magnet=${encodeURIComponent(hr.magnet)}`;
      label = hr.label || `磁力 · ${cached.qualityTag || '4K'}`;
    } else if (hr.kind === 'direct' && hr.url) {
      streamUrl = hr.url;
      sourceKind = hr.source_kind || 'emby';
      label = hr.label || cached.sourceLabel || '原画直连';
    }
    if (!streamUrl) return false;
    const replayStream = {
      id: `hub:replay:${Date.now()}`,
      label,
      quality: cached.qualityTag || '4K',
      url: streamUrl,
      format: streamUrl.toLowerCase().includes('.m3u8') ? 'hls' : 'mp4',
      source_kind: sourceKind,
      specs: cached.specBadges || [],
    };
    if (selectedCloudFile) replayStream._selectedCloudFile = selectedCloudFile;
    launchPlayer(
      {
        item: { ...cached },
        _manualHubSelection:true,
        episodes: [],
        streams: [replayStream],
        danmaku_samples: [],
      },
      0,
      0,
      { manualLine: true }
    );
    return true;
  };

  const cachedTitle = cached?.title || '';
  const isDirectHubId = /^(pansou|magnet|hub|emby):/i.test(String(id || ''));
  const lookupId = isDirectHubId && cached?.matchedCardId ? cached.matchedCardId : id;
  try {
    if ((isDirectHubId || fromContinueWatching) && tryReplayHubItem()) {
      return;
    }
    const canOpenDetail = !/^(pansou|magnet|hub|emby):/i.test(String(lookupId || ''));
    if (!canOpenDetail) {
      showPlayerEmptyState({
        kind: kind || 'movie',
        id: lookupId,
        title: cachedTitle,
        reason: '该历史直连记录缺少源链接，请点击下方「搜网盘 / 磁力」重新匹配播放。',
      });
      return;
    }
    const titleQs = exactAiShort ? `?filter_low_quality=${state.settings.filterLowQuality !== false}` : (cachedTitle ? `?title=${encodeURIComponent(cachedTitle)}` : '');
    const res = await apiGet(`/api/detail/${encodeURIComponent(kind || 'movie')}/${encodeURIComponent(lookupId)}${titleQs}`, { timeoutMs: 18000, retries: 0, signal: playbackSession.controller.signal });
    if (!state.player.open || state.player.quickPlaySeq !== seq) return;
    let detail = exactAiShort ? exactAiShortDetail(res, lookupId) : (res.detail || res);
    if (!detail?.item) throw new Error(res.error || '片源不可用');
    if (!exactAiShort) {
      detail._hubStreams = Array.isArray(res.hub_streams) ? res.hub_streams : [];
      detail._priorityPolicy = res.priority_policy || '4k_first';
    }
    let hasStreams=detail.episodes?.length?detail.episodes.some((_,i)=>getUnifiedEpisodeStreams(detail,i).length>0):getUnifiedEpisodeStreams(detail,0).length>0;
    if (!hasStreams && !exactAiShort) {
      if (tryReplayHubItem()) return;
      // Stay INSIDE the player and run automatic multi-source deep rescue!
      const rescued = await runInPlayerDeepEnrich({
        kind: detail.item.kind || kind || 'movie',
        id: detail.item.id || lookupId,
        title: detail.item.title || cachedTitle,
        seq,
      });
      if (!state.player.open || state.player.quickPlaySeq !== seq) return;
      if (rescued) {
        detail = rescued;
        hasStreams = true;
      }
    }
    if (!hasStreams) {
      state.player.detail = detail;
      updatePlayerHeader();
      showPlayerEmptyState({
        kind: detail.item.kind || kind || 'movie',
        id: detail.item.id || lookupId,
        title: detail.item.title || cachedTitle,
      });
      return;
    }
    const last=detail.episodes?.length?await readAiShortLastWatched(detail):getLastWatchedEpisode(detail.item.id);
    if (!state.player.open || state.player.quickPlaySeq !== seq) return;
    const startEp = last && detail.episodes?.length ? Math.max(0, Math.min(last.epIdx, detail.episodes.length - 1)) : 0;
    launchPlayer(detail, 0, startEp);
  } catch (e) {
    if (state.player.open && state.player.quickPlaySeq === seq) {
      if (tryReplayHubItem()) return;
      const rescued = exactAiShort ? null : await runInPlayerDeepEnrich({
        kind: kind || 'movie',
        id: lookupId,
        title: cachedTitle,
        seq,
      });
      if (!state.player.open || state.player.quickPlaySeq !== seq) return;
      if (rescued) {
        const last=rescued.episodes?.length?await readAiShortLastWatched(rescued):getLastWatchedEpisode(rescued.item.id);
        const startEp = last && rescued.episodes?.length ? Math.max(0, Math.min(last.epIdx, rescued.episodes.length - 1)) : 0;
        launchPlayer(rescued, 0, startEp);
        return;
      }
      showPlayerEmptyState({
        kind: kind || 'movie',
        id: lookupId,
        title: cachedTitle,
        reason: `片源检索遇到波动（${e?.message || '网络超时'}），请点击「重新深度检索」或直接搜索网盘/磁力。`,
      });
    }
  } finally {
    setTopLoading(false);
  }
}

// ==================== Full-Page Apple Settings Workspace (Smart Collapsible Folds) ====================

const SETTINGS_TABS = [
  { id: 'general', label: '通用与外观', desc: '深浅主题切换、光感动效与多端设备名称' },
  { id: 'sources', label: '片源与质量', desc: '10 大精选高清源、枪版过滤、智能去广告与私有片库' },
  { id: 'playback', label: '播放与 AI 默认值', desc: '独立配置 AI 超分、光流补帧、臻彩色彩与连播' },
  { id: 'danmaku', label: '弹幕与字幕', desc: '弹幕透明度、字号与显示区域' },
  { id: 'sync', label: '同步与投屏', desc: 'WebDAV 增量进度同步与局域网智能电视发现' },
  { id: 'storage', label: '缓存与硬件', desc: '海报 500MB 智能缓存配额与本机显卡硬件状态' },
];

async function fetchPacksStatus({ silent = false } = {}) {
  if (!silent) state.packsData.loading = true;
  try {
    const res = await apiGet('/api/packs');
    if (res.ok) {
      state.packsData.packs = res.packs || [];
      state.packsData.mirrors = res.mirrors || [];
      state.packsData.config = res.config || state.packsData.config;
      if (res.ai_status) {
        state.aiStatus = res.ai_status;
        updateNativeGpuBadge();
        syncDecodeRouteUi();
        syncEnhancementUi();
      }
      const anyBusy = state.packsData.packs.some(
        (p) =>
          p.progress &&
          ['downloading', 'verifying', 'merging', 'extracting'].includes(p.progress.status)
      );
      if (anyBusy && $('#resourcePacksHost')) {
        if (!state.packsData.pollTimer) {
          state.packsData.pollTimer = setInterval(async () => {
            if (!$('#resourcePacksHost')) {
              clearInterval(state.packsData.pollTimer);
              state.packsData.pollTimer = null;
              state.packsData.pollInFlight = false;
              return;
            }
            if (state.packsData.pollInFlight) return;
            state.packsData.pollInFlight = true;
            try {
              await fetchPacksStatus({ silent: true });
              updatePacksSectionDom();
            } finally {
              state.packsData.pollInFlight = false;
            }
          }, 650);
        }
      } else if (state.packsData.pollTimer) {
        clearInterval(state.packsData.pollTimer);
        state.packsData.pollTimer = null;
        state.packsData.pollInFlight = false;
      }
    }
  } catch {
    // non-fatal
  } finally {
    state.packsData.loading = false;
  }
}

function formatBytesHuman(bytes) {
  const b = Math.max(0, Number(bytes) || 0);
  if (b >= 1024 * 1024 * 1024) return `${(b / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  if (b >= 1024 * 1024) return `${(b / (1024 * 1024)).toFixed(1)} MB`;
  if (b >= 1024) return `${(b / 1024).toFixed(0)} KB`;
  return `${b} B`;
}

function formatEtaShort(sec) {
  const s = Math.max(0, Math.round(Number(sec) || 0));
  if (s >= 3600) {
    const h = Math.floor(s / 3600);
    const m = Math.floor((s % 3600) / 60);
    return `${h} 小时 ${m} 分`;
  }
  if (s >= 60) {
    const m = Math.floor(s / 60);
    const r = s % 60;
    return `${m} 分 ${r} 秒`;
  }
  return `${Math.max(1, s)} 秒`;
}

function renderResourcePacksInnerHtml() {
  const pd = state.packsData;
  const cfg = pd.config || {
    preferred_mirror: 'auto',
    custom_github_mirror: '',
    custom_hf_mirror: '',
    custom_manifest_url: '',
    custom_manifest_sha256: '',
    custom_pack_dir: state.settings.aiPackDir || '',
    timeout_sec: 45,
    auto_failover: true,
  };
  const mirrorOpts = [
    ['auto', '智能优选（测速自动切换）'],
    ['jsdelivr_cdn', 'jsDelivr 全球节点（国内高速）'],
    ['jsdelivr_fastly', 'jsDelivr Fastly 线路'],
    ['jsdelivr_cf', 'jsDelivr Cloudflare 节点'],
    ['gh_proxy', 'GH-Proxy 国内加速线路'],
    ['hf_mirror', 'HF-Mirror 国内模型镜像'],
    ['official', 'GitHub / HuggingFace 官方直连'],
    ['custom', '优先自定义开发者镜像'],
  ];
  const mirrorsHtml = (pd.mirrors || [])
    .map((m) => {
      const cls = m.latency_ms != null ? (m.latency_ms < 900 ? 'ok' : 'warn') : m.ok ? '' : 'err';
      return `<span class="mirror-probe-chip ${cls}" title="${esc(m.endpoint)}"><span class="mirror-chip-name">${esc(m.name)}</span><strong class="mirror-chip-status">${esc(m.detail)}</strong></span>`;
    })
    .join('');

  const visiblePacks = (pd.packs || []).filter((p) => p && p.id !== 'ai-inpaint-pro');
  const packsHtml = visiblePacks.length
    ? visiblePacks
        .map((p) => {
          const prog = p.progress;
          const busyStatuses = ['downloading', 'verifying', 'merging', 'extracting'];
          const isBusy = prog && busyStatuses.includes(prog.status);
          const pct =
            isBusy && prog.total_bytes > 0
              ? Math.min(100, Math.round((prog.downloaded_bytes * 100) / prog.total_bytes))
              : p.installed
                ? 100
                : 0;
          const stageLabelMap = {
            downloading: '下载中',
            verifying: '校验中',
            merging: '合并中',
            extracting: '解压中',
          };
          const trustLabels = {pinned_unverified:'发布摘要已固定 · 待核验启用', legacy_unverified:'旧包 · 禁止加载 / 需来源核验', incomplete:'不完整', invalid:'验证失败', missing:'未安装', trusted_verified:'来源摘要已核验'};
          const trustText = Object.hasOwn(trustLabels, p.trust_status) ? trustLabels[p.trust_status] : '校验状态未知';
          const deployment=packDeploymentPresentation(p);
          const canInstall = deployment.canInstall;
          const installAttr = canInstall ? '' : 'disabled title="需要具有独立固定摘要的可信清单和资源"';
          const stageLabel = isBusy ? stageLabelMap[prog.status] || '处理中' : '';
          const statusTagText = isBusy
            ? `${stageLabel} ${prog.status === 'downloading' ? `${pct}%` : '· 进行中'}`
            : deployment.complete
              ? `${deployment.verified ? '已核验' : '已缓存'} · ${formatBytesHuman(p.installed_bytes)}`
              : deployment.hasFiles
                ? `部分缓存 · ${formatBytesHuman(p.installed_bytes)}`
                : `约 ${formatBytesHuman(p.approx_total_bytes)}`;
          const statusTagCls = isBusy
            ? 'meta-pill warn pack-status-pill'
            : deployment.complete
              ? `meta-pill ${deployment.verified ? 'ok' : ''} pack-status-pill`
              : deployment.hasFiles
                ? 'meta-pill warn pack-status-pill'
                : 'meta-pill pack-status-pill';
          const statusTag = `<span class="${statusTagCls}">${esc(statusTagText)}</span>`;
          const secondaryTrustTag =
            !isBusy && deployment.hasFiles && !deployment.verified
              ? `<div class="pack-trust-sub">${esc(trustText)}</div>`
              : '';
          let liveStats = '';
          if (isBusy && prog.status === 'downloading') {
            const parts = [];
            if (prog.total_bytes > 0) {
              parts.push(`${formatBytesHuman(prog.downloaded_bytes)} / ${formatBytesHuman(prog.total_bytes)}`);
            }
            if (prog.speed_bps > 0) {
              parts.push(`${formatBytesHuman(prog.speed_bps)}/s`);
              const rem = Math.max(0, (prog.total_bytes || 0) - (prog.downloaded_bytes || 0));
              if (rem > 0) parts.push(`预计剩余 ${formatEtaShort(rem / prog.speed_bps)}`);
              else parts.push('正在校验落盘…');
            }
            liveStats = parts.length ? ` · ${parts.join(' · ')}` : '';
          }
          const progLine = isBusy
            ? `${prog.message || `${stageLabel}…`}${liveStats}`
            : prog?.status === 'failed'
              ? prog.error || prog.message || '下载或校验失败'
              : prog?.status === 'cancelled'
                ? '已取消 · 可重新下载或启用'
                : deployment.verified
                  ? '可信运行时已就绪'
                  : deployment.enableCached
                    ? '本地缓存待核验启用'
                    : '待安装 · 按需一键部署';
          const progMirror = isBusy ? prog.active_mirror || '' : deployment.verified ? '已核验' : '';
          const progCls = isBusy
            ? 'pack-progress-box'
            : deployment.verified
              ? 'pack-progress-box is-verified'
              : 'pack-progress-box is-idle';
          return `
            <div class="pack-card" data-pack-card="${esc(p.id)}">
              <div class="pack-card-head">
                <div class="pack-card-info">
                  <div class="pack-card-title"><span class="pack-name" title="${esc(p.name)}">${esc(p.name)}</span><span class="pack-ver" title="v${esc(p.version)}">v${esc(p.version)}</span></div>
                  <div class="pack-card-desc">${esc(p.description)}</div>
                  ${deployment.enableCached?'<div class="pack-card-cache-hint">已缓存待启用：点「核验并启用」优先复用本地缓存</div>':''}
                  <div class="pack-card-meta">分类：${esc(p.category)} · 文件 ${p.installed_files}/${p.total_files} · 最低显存 ${(p.min_vram_mb / 1024).toFixed(0)}GB</div>
                </div>
                <div class="pack-card-side">
                  <div class="pack-card-side-top">${statusTag}</div>
                  <div class="pack-card-actions">
                    ${
                      isBusy
                        ? `<button class="action-btn outline sm" data-pack-cancel="${esc(p.id)}" type="button">取消</button>`
                        : deployment.complete
                          ? `<button class="action-btn outline sm" data-pack-verify="${esc(p.id)}" type="button">校验</button>
                             <button class="action-btn outline sm" data-pack-install="${esc(p.id)}" ${installAttr} type="button">${deployment.actionLabel}</button>
                             ${p.runtime_verified===true?`<button class="action-btn outline sm danger" data-pack-uninstall="${esc(p.id)}" type="button">停用</button>`:''}`
                          : `<button class="action-btn sm" data-pack-install="${esc(p.id)}" ${installAttr} type="button">${deployment.actionLabel}</button>
                             ${p.runtime_verified===true?`<button class="action-btn outline sm danger" data-pack-uninstall="${esc(p.id)}" type="button">停用</button>`:''}`
                    }
                  </div>
                  ${secondaryTrustTag}
                </div>
              </div>
              <div class="${progCls}">
                <div class="pack-progress-track"><span style="width:${isBusy || deployment.verified ? pct : 0}%"></span></div>
                <div class="pack-progress-meta">
                  <span class="pack-prog-msg${prog?.status === 'failed' ? ' pack-progress-err' : ''}">${esc(progLine)}</span>
                  <span class="pack-prog-mirror">${esc(progMirror)}</span>
                </div>
              </div>
            </div>
          `;
        })
        .join('')
    : `<div class="setting-row-desc">正在加载资源包目录…</div>`;

  return `
    <div class="pack-route-bar">
      <div class="pack-route-select-wrap">
        <label class="setting-row-label" for="packMirrorSelect" style="font-size:13px">下载加速线路</label>
        <select class="cinema-select" id="packMirrorSelect">
          ${mirrorOpts
            .map(([v, l]) => `<option value="${v}" ${cfg.preferred_mirror === v ? 'selected' : ''}>${l}</option>`)
            .join('')}
        </select>
      </div>
      <button class="action-btn outline sm" id="btnProbePackMirrors" type="button" ${pd.probing ? 'disabled' : ''}>
        ${pd.probing ? '测速中…' : '线路测速'}
      </button>
    </div>
    ${mirrorsHtml ? `<div class="mirror-probe-row">${mirrorsHtml}</div>` : ''}
    <div class="pack-card-list">${packsHtml}</div>
    <details class="settings-fold pack-dev-fold">
      <summary>开发者下载线路与自定义源配置</summary>
      <div class="settings-fold-body pack-dev-grid">
        <div class="pack-dev-field">
          <label class="setting-row-desc" for="packCustomGhMirror">自定义 GitHub 镜像前缀（支持 R2 / Workers / 私有反代）</label>
          <input class="cinema-input" id="packCustomGhMirror" value="${esc(cfg.custom_github_mirror || '')}" placeholder="例如：https://gh-proxy.com/ 或 https://cdn.example.com/{url}" />
        </div>
        <div class="pack-dev-field">
          <label class="setting-row-desc" for="packCustomHfMirror">自定义 HuggingFace 模型镜像源（ONNX 模型）</label>
          <input class="cinema-input" id="packCustomHfMirror" value="${esc(cfg.custom_hf_mirror || '')}" placeholder="默认 https://hf-mirror.com，可填内网 Alist / R2 根目录" />
        </div>
        <div class="pack-dev-field">
          <label class="setting-row-desc" for="packCustomManifest">自定义远程资源包清单 URL（JSON 协议，热更新扩展包）</label>
          <input class="cinema-input" type="url" id="packCustomManifest" value="${esc(cfg.custom_manifest_url || '')}" placeholder="可选：https://your-domain.com/biro-packs-manifest.json" />
        </div>
        <div class="pack-dev-field">
          <label class="setting-row-desc" for="packManifestPin">清单 SHA-256（从可信独立渠道获取）</label>
          <input class="cinema-input" id="packManifestPin" maxlength="64" spellcheck="false" autocomplete="off" value="${esc(cfg.custom_manifest_sha256 || '')}" placeholder="64 位十六进制摘要" aria-describedby="packPinHelp" />
          <small id="packPinHelp">仅使用 HTTPS。不要使用临时下载后自行计算的摘要来证明来源；缺少可信固定摘要时不允许新安装。</small>
        </div>
        <div class="form-row" style="align-items:center">
          <label class="setting-row-desc" style="white-space:nowrap">超时(秒)</label>
          <input class="cinema-input" id="packTimeoutSec" type="number" min="10" max="300" style="max-width:96px" value="${Number(cfg.timeout_sec || 45)}" />
          <label style="display:inline-flex;align-items:center;gap:8px;font-size:12.5px;color:var(--text-secondary);cursor:pointer">
            <input type="checkbox" id="packAutoFailover" ${cfg.auto_failover !== false ? 'checked' : ''} />
            失败自动切换备用镜像
          </label>
          <button class="action-btn sm" id="btnSavePackDevConfig" type="button" style="margin-left:auto">保存开发配置</button>
        </div>
      </div>
    </details>
  `;
}

function buildPacksLayoutSignature(pd) {
  const visible = (pd?.packs || []).filter((p) => p && p.id !== 'ai-inpaint-pro');
  const busyStatuses = ['downloading', 'verifying', 'merging', 'extracting'];
  return [
    pd?.probing ? '1' : '0',
    (pd?.mirrors || []).length,
    ...visible.map((p) => {
      const st = p.progress?.status || '';
      const busy = busyStatuses.includes(st) ? 'B' : st === 'failed' ? 'F' : st === 'cancelled' ? 'C' : 'I';
      return `${p.id}:${busy}:${p.installed ? 1 : 0}:${p.runtime_verified ? 1 : 0}:${p.trust_status || ''}:${p.installed_files}/${p.total_files}`;
    }),
  ].join('|');
}

function updatePacksSectionDom() {
  const host = $('#resourcePacksHost');
  if (!host) return;
  const pd = state.packsData || {};
  const nextSig = buildPacksLayoutSignature(pd);
  // Zero-jitter surgical in-place update when only download progress %, bytes, speed, or status text changed!
  if (host.dataset.packsLayoutSig === nextSig && host.querySelector('.pack-card')) {
    const busyStatuses = ['downloading', 'verifying', 'merging', 'extracting'];
    const stageLabelMap = { downloading: '下载中', verifying: '校验中', merging: '合并中', extracting: '解压中' };
    for (const p of (pd.packs || []).filter((x) => x && x.id !== 'ai-inpaint-pro')) {
      const card = host.querySelector(`[data-pack-card="${CSS.escape(p.id)}"]`);
      if (!card) continue;
      const prog = p.progress;
      const isBusy = prog && busyStatuses.includes(prog.status);
      if (!isBusy) continue;
      const pct = prog.total_bytes > 0 ? Math.min(100, Math.round((prog.downloaded_bytes * 100) / prog.total_bytes)) : 0;
      const stageLabel = stageLabelMap[prog.status] || '处理中';
      const pill = card.querySelector('.pack-status-pill');
      if (pill) pill.textContent = `${stageLabel} ${prog.status === 'downloading' ? `${pct}%` : '· 进行中'}`;
      const bar = card.querySelector('.pack-progress-track > span');
      if (bar) bar.style.width = `${pct}%`;
      let liveStats = '';
      if (prog.status === 'downloading') {
        const parts = [];
        if (prog.total_bytes > 0) parts.push(`${formatBytesHuman(prog.downloaded_bytes)} / ${formatBytesHuman(prog.total_bytes)}`);
        if (prog.speed_bps > 0) {
          parts.push(`${formatBytesHuman(prog.speed_bps)}/s`);
          const rem = Math.max(0, (prog.total_bytes || 0) - (prog.downloaded_bytes || 0));
          parts.push(rem > 0 ? `预计剩余 ${formatEtaShort(rem / prog.speed_bps)}` : '正在校验落盘…');
        }
        liveStats = parts.length ? ` · ${parts.join(' · ')}` : '';
      }
      const msgEl = card.querySelector('.pack-prog-msg');
      if (msgEl) msgEl.textContent = `${prog.message || `${stageLabel}…`}${liveStats}`;
      const mirEl = card.querySelector('.pack-prog-mirror');
      if (mirEl) mirEl.textContent = prog.active_mirror || '';
    }
    return;
  }
  const devOpen = Boolean($('.pack-dev-fold', host)?.open);
  host.innerHTML = renderResourcePacksInnerHtml();
  host.dataset.packsLayoutSig = nextSig;
  if (devOpen) {
    const fold = $('.pack-dev-fold', host);
    if (fold) fold.open = true;
  }
  bindResourcePackEvents(host);
}

function bindResourcePackEvents(host) {
  if (!host) return;
  const saveCfgFromUi = async (showSavedToast = true) => {
    const prev = state.packsData.config || {};
    const payload = {
      preferred_mirror: $('#packMirrorSelect', host)?.value || prev.preferred_mirror || 'auto',
      custom_github_mirror: ($('#packCustomGhMirror', host)?.value ?? prev.custom_github_mirror ?? '').trim(),
      custom_hf_mirror: ($('#packCustomHfMirror', host)?.value ?? prev.custom_hf_mirror ?? '').trim(),
      custom_manifest_url: ($('#packCustomManifest', host)?.value ?? prev.custom_manifest_url ?? '').trim(),
      custom_manifest_sha256: ($('#packManifestPin', host)?.value ?? prev.custom_manifest_sha256 ?? '').trim().toLowerCase(),
      custom_pack_dir: ($('#setAiPackDir')?.value ?? prev.custom_pack_dir ?? state.settings.aiPackDir ?? '').trim(),
      timeout_sec: Math.max(10, Math.min(300, Number($('#packTimeoutSec', host)?.value || prev.timeout_sec || 45))),
      auto_failover: $('#packAutoFailover', host) ? Boolean($('#packAutoFailover', host).checked) : prev.auto_failover !== false,
    };
    try {
      if (payload.custom_manifest_url && (!payload.custom_manifest_url.startsWith('https://') || !/^[a-f0-9]{64}$/.test(payload.custom_manifest_sha256))) {
        showToast('自定义清单需要 HTTPS 地址和独立可信的 64 位 SHA-256 摘要', 3600);
        return;
      }
      const res = await apiPost('/api/packs/config', payload);
      if (res.ok) {
        state.packsData.config = res.config;
        state.packsData.packs = res.packs || state.packsData.packs;
        if (res.manifest_sync?.error) {
          showToast(`配置已保存，但自定义清单同步失败：${res.manifest_sync.error}`, 3400);
        } else if (showSavedToast) {
          showToast('下载线路与开发者配置已保存');
        }
        updatePacksSectionDom();
      }
    } catch (e) {
      showToast(`保存失败：${e.message}`);
    }
  };

  $('#packMirrorSelect', host)?.addEventListener('change', () => saveCfgFromUi(true));
  $('#btnSavePackDevConfig', host)?.addEventListener('click', () => saveCfgFromUi(true));

  $('#btnProbePackMirrors', host)?.addEventListener('click', async () => {
    state.packsData.probing = true;
    updatePacksSectionDom();
    try {
      const res = await apiPost('/api/packs/probe-mirrors', {});
      if (res.ok) {
        state.packsData.mirrors = res.mirrors || [];
        const best = state.packsData.mirrors.find((m) => m.ok);
        showToast(best ? `测速完成，最快节点：${best.name} (${best.latency_ms} ms)` : '测速完成，请检查网络或配置自定义镜像');
      }
    } catch (e) {
      showToast(`测速失败：${e.message}`);
    } finally {
      state.packsData.probing = false;
      updatePacksSectionDom();
    }
  });

  $$('[data-pack-install]', host).forEach((btn) => {
    btn.addEventListener('click', async () => {
      const packId = btn.dataset.packInstall;
      try {
        const res = await apiPost('/api/packs/install', { pack_id: packId });
        if (res.ok) {
          showToast('正在核对官方固定发布源；可信本地缓存优先复用');
          await fetchPacksStatus({ silent: true });
          updatePacksSectionDom();
        } else {
          showToast(res.error || '启动下载失败');
        }
      } catch (e) {
        showToast(`下载失败：${e.message}`);
      }
    });
  });

  $$('[data-pack-cancel]', host).forEach((btn) => {
    btn.addEventListener('click', async () => {
      const packId = btn.dataset.packCancel;
      btn.disabled = true;
      btn.textContent = '取消中…';
      await apiPost('/api/packs/cancel', { pack_id: packId }).catch(() => {});
      await fetchPacksStatus({ silent: true }).catch(() => {});
      updatePacksSectionDom();
      showToast('已取消任务');
    });
  });

  $$('[data-pack-verify]', host).forEach((btn) => {
    btn.addEventListener('click', async () => {
      try {
        const res = await apiPost('/api/packs/verify', { pack_id: btn.dataset.packVerify });
        if (res.ok && res.report) {
          const r = res.report;
          const trusted = r.trust_status === 'trusted_verified' && r.ok === true && Number.isInteger(r.verified_files) && r.verified_files > 0;
          const summary = trusted ? (r.runtime_verified===true?`来源和隔离运行目录核验通过（${r.verified_files} 个源文件），实际能力待验证`:`来源摘要核验通过（${r.verified_files} 个文件）；请核验安装启用运行时`)
            : r.trust_status === 'legacy_unverified' ? '旧包未核验：没有可独立验证的可信摘要'
            : r.trust_status === 'invalid' ? '验证失败：文件摘要不匹配'
            : r.trust_status === 'incomplete' ? '验证不完整：缺少文件或可信摘要'
            : '无法证明资源包来源；没有可信验证结果';
          showToast(summary, 3600);
        }
      } catch (e) {
        showToast(`校验失败：${e.message}`);
      } finally {
        // Explicit verification can revoke a historical seal after corruption.
        // Refresh immediately; don't leave the old trusted badge on the page.
        await fetchPacksStatus({ silent: true }).catch(() => {});
        updatePacksSectionDom();
      }
    });
  });

  $$('[data-pack-uninstall]', host).forEach((btn) => {
    btn.addEventListener('click', async () => {
      try {
        const res = await apiPost('/api/packs/uninstall', { pack_id: btn.dataset.packUninstall });
        if (res.ok) {
          state.packsData.packs = res.packs || state.packsData.packs;
          updatePacksSectionDom();
          showToast('已停用资源包；现有下载缓存保留，可重新核验启用');
        }
      } catch (e) {
        showToast(`停用失败：${e.message}`);
      }
    });
  });
}

function buildHubUiContext() {
  return {
    main: $('#appMain'),
    state,
    SR_LABELS,
    INTERP_LABELS,
    LUT_LABELS,
    apiGet,
    apiPost,
    syncWebdavLibrary,
    refreshFavorites,
    parallelMigrationMarkup,
    mountParallelMigration:root=>mountParallelMigration(root,{
      showToast,parallelMigrationRefresh:async()=>{
        await loadPersistedSettings();
        await loadPersistedUserState({rerender:false,authoritative:true});
      },
    }),
    showToast,
    setTopLoading,
    setView,
    openSettingsPage,
    openProfilePage,
    openOnboardingGuide,
    openDetail,
    launchDirectStream: ({ item, resolvedMeta = null, streamUrl, rawProxyUrl, isHls = false, sourceKind = 'hub', label, quality }) => {
      const targetItem = { ...(item || { id: `hub:${Date.now()}`, kind: 'movie', title: label || '4K 直连正片' }) };
      if (resolvedMeta) applyResolvedMetaToItem(targetItem, resolvedMeta);
      const specs = extractStreamSpecBadges(targetItem, { source_kind: sourceKind, label, quality });
      if (specs.length) targetItem.specBadges = specs;
      const syntheticDetail = {
        item: targetItem,
        _manualHubSelection:true,
        episodes: [],
        streams: [
          {
            id: `hub:direct:${Date.now()}`,
            label: label || '4K 直连通道',
            quality: targetItem.qualityTag || quality || '4K 无水印',
            url: streamUrl,
            raw_proxy_url: rawProxyUrl || streamUrl,
            format: isHls || String(streamUrl).toLowerCase().includes('.m3u8') ? 'hls' : 'mp4',
            specs: specs.length ? specs : ['4K', '零水印'],
            bitrate_label: '原画直出',
            source_kind: sourceKind,
            note: '免囤片临时直连',
          },
        ],
        danmaku_samples: [],
      };
      launchPlayer(syntheticDetail, 0, 0, { manualLine: true });
      enrichItemMetadataAsync(syntheticDetail.item, {
        sourceKind,
        qualityHint: quality,
        url: streamUrl,
      });
    },
    imgProxy,
    formatMb,
    isWindowsDesktop,
    isMobileDevice: () => document.body.classList.contains('biro-mobile'),
    desktopIpc,
    danmaku,
    updateSettings,
    syncAllGliders,
    syncSlidingGlider,
    refreshDiscoverCatalog,
    fetchVodSources,
    invalidateCatalogForProviderChange,
    fetchLibraryData,
    fetchPacksStatus,
    renderResourcePacksInnerHtml,
    bindResourcePackEvents,
    updatePacksSectionDom,
    resetTasteProfile,
    saveUiPrefs,
    navigateBack,
    getSettingsBackLabel: () => {
      const top = state.navStack[state.navStack.length - 1];
      if (!top) return '我的';
      if (top.view === 'detail') return '详情';
      if (top.view === 'home') return '发现';
      if (top.view === 'profile') return '我的';
      return '返回';
    },
    getSubpageBackLabel: () => {
      const top = state.navStack[state.navStack.length - 1];
      if (top && top.view !== 'profile') {
        if (top.view === 'detail') return '详情';
        if (top.searchRestore) return '搜索';
        if (top.view === 'home') return '发现';
        return '返回';
      }
      return '我的';
    },
    handleSubpageBack: () => {
      const top = state.navStack[state.navStack.length - 1];
      if (top && top.view !== 'profile') {
        closeHubSheet({ rerender: false });
        return navigateBack();
      }
      return false;
    },
  };
}

async function openProfilePage(subpage = null, { pushNav = false, fast = false } = {}) {
  if (pushNav) pushNavSnapshot();
  if (!subpage) closeHubSheet({ rerender: false });
  setView('profile', { keepNavStack: pushNav });
  if (fast) {
    renderProfilePage(buildHubUiContext(), subpage);
    return;
  }
  await Promise.allSettled([
    fetchHubState(apiGet),
    fetchVodSources(),
    fetchLibraryData(),
    fetchPacksStatus({ silent: true }),
  ]);
  if (state.view === 'profile') {
    renderProfilePage(buildHubUiContext(), subpage);
  }
}

async function openSettingsPage(tab = null, { pushNav = true } = {}) {
  if (pushNav && state.view !== 'settings') pushNavSnapshot();
  state.settingsTab = tab || uiPrefs.settingsTab || 'appearance';
  saveUiPrefs({ settingsTab: state.settingsTab });
  state.settingsStatusMsg = '';
  setView('settings', { keepNavStack: pushNav });
  await Promise.allSettled([fetchHubState(apiGet),fetchVodSources(),fetchLibraryData(),fetchHardware()]);
  if (state.view === 'settings') renderSettingsPage();
}

function renderSettingsPage() {
  stopHeroAutoRotate();
  renderRevampedSettingsPage(buildHubUiContext());
}

// ==================== View Router ====================

function updateNavGlider() {
  const pill = $('#navPill');
  const glider = $('#navPillGlider');
  const active = pill?.querySelector('.nav-item.active');
  if (!pill || !glider) return;
  if(pill.classList.contains('is-ipad-scrubbing'))return;
  for(const b of pill.querySelectorAll('.nav-item')){if(b===active)b.setAttribute('aria-current','page');else b.removeAttribute('aria-current');}
  if (!active) {
    glider.style.opacity = '0';
    pill.classList.add('no-glider');
    return;
  }
  pill.classList.remove('no-glider');
  const left = active.offsetLeft;
  const width = active.offsetWidth;
  glider.style.width = `${width}px`;
  glider.style.transform = `translateX(${left}px)`;
  glider.style.opacity = '1';
  if(document.body.classList.contains('biro-ipad')&&!document.body.classList.contains('has-native-ipad-bottom-dock')){
    const visibleLeft=pill.scrollLeft,visibleRight=visibleLeft+pill.clientWidth;
    if(left<visibleLeft+4)pill.scrollTo({left:Math.max(0,left-4),behavior:'auto'});
    else if(left+width>visibleRight-4)pill.scrollTo({left:Math.min(pill.scrollWidth-pill.clientWidth,left+width-pill.clientWidth+4),behavior:'auto'});
  }
}
function bindIpadDockScrub(){
  const pill=$('#navPill'),glider=$('#navPillGlider');if(!pill||!glider)return;
  let gesture=null,suppressClickUntil=0,releaseTimer=0;
  const enabled=()=>document.body.classList.contains('biro-ipad')&&!document.body.classList.contains('has-native-ipad-nav')&&!document.body.classList.contains('has-native-ipad-bottom-dock');
  const reduced=()=>Boolean(state.settings.reducedMotion||window.matchMedia?.('(prefers-reduced-motion: reduce)').matches);
  const buttons=()=>Array.from(pill.querySelectorAll('.nav-item'));
  function clearLens(){
    clearTimeout(releaseTimer);releaseTimer=0;
    pill.classList.remove('is-ipad-pressing','is-ipad-scrubbing','is-ipad-releasing');
    pill.style.removeProperty('--ipad-lens-x');pill.style.removeProperty('--ipad-lens-y');
  }
  function releaseLens(){
    clearLens();if(reduced()||!enabled())return;
    pill.classList.add('is-ipad-releasing');
    releaseTimer=setTimeout(()=>{releaseTimer=0;pill.classList.remove('is-ipad-releasing');},340);
  }
  pill.addEventListener('pointerdown',e=>{
    if(!enabled()||e.button!==0)return;
    suppressClickUntil=0;clearLens();
    const b=e.target.closest('.nav-item');if(!b)return;
    // In a split viewport, touching an unselected item still performs ordinary
    // native horizontal scrolling. The selected lens remains independently draggable.
    if(pill.scrollWidth>pill.clientWidth+2&&!b.classList.contains('active'))return;
    const items=buttons().map(node=>({node,left:node.offsetLeft,width:node.offsetWidth}));
    // One geometry read at gesture start. Drag frames change transforms only.
    const box=pill.getBoundingClientRect();
    gesture={id:e.pointerId,startX:e.clientX,startY:e.clientY,moved:false,target:b,items,box,lastX:e.clientX,lastT:e.timeStamp};
    if(!reduced())pill.classList.add('is-ipad-pressing');
  });
  pill.addEventListener('pointermove',e=>{
    if(!gesture||gesture.id!==e.pointerId)return;
    const g=gesture;
    if(!g.moved){
      if(Math.abs(e.clientX-g.startX)<7)return;
      if(Math.abs(e.clientY-g.startY)>Math.abs(e.clientX-g.startX)){gesture=null;clearLens();return;}
      g.moved=true;pill.classList.remove('is-ipad-pressing');pill.classList.add('is-ipad-scrubbing');
      try{pill.setPointerCapture(e.pointerId);}catch{}
    }
    e.preventDefault();
    const {box,items}=g;
    if(e.clientX<box.left+26)pill.scrollLeft-=12;
    else if(e.clientX>box.right-26)pill.scrollLeft+=12;
    const x=Math.max(0,Math.min(pill.scrollWidth,e.clientX-box.left+pill.scrollLeft));
    const target=items.reduce((best,b)=>Math.abs(b.left+b.width/2-x)<Math.abs(best.left+best.width/2-x)?b:best,items[0]);
    if(!target)return;g.target=target.node;
    const width=target.width,min=items[0].left,max=items[items.length-1].left+items[items.length-1].width-width;
    glider.style.opacity='1';
    if(glider.style.width!==width+'px')glider.style.width=width+'px';
    glider.style.transform='translateX('+Math.max(min,Math.min(max,x-width/2))+'px)';
    if(!reduced()){
      const v=Math.abs(e.clientX-g.lastX)/Math.max(8,e.timeStamp-g.lastT);
      const stretch=Math.min(.13,.035+v*.055);
      pill.style.setProperty('--ipad-lens-x',(1+stretch).toFixed(3));
      pill.style.setProperty('--ipad-lens-y',(1-stretch*.60).toFixed(3));
    }
    g.lastX=e.clientX;g.lastT=e.timeStamp;
  });
  const end=(e,cancel=false)=>{
    if(!gesture||gesture.id!==e.pointerId)return;const g=gesture;gesture=null;
    if(g.moved)try{pill.releasePointerCapture(e.pointerId);}catch{}
    clearLens();
    if(g.moved){e.preventDefault();suppressClickUntil=performance.now()+350;if(!cancel&&g.target?.dataset.view)setView(g.target.dataset.view);else updateNavGlider();}
    if(!cancel)releaseLens();
  };
  pill.addEventListener('pointerup',e=>end(e));pill.addEventListener('pointercancel',e=>end(e,true));
  pill.addEventListener('click',e=>{
    if(performance.now()<suppressClickUntil){e.preventDefault();e.stopImmediatePropagation();return;}
    if(enabled()&&e.target.closest('.nav-item')&&!pill.classList.contains('is-ipad-releasing'))releaseLens();
  },true);
  pill.addEventListener('keydown',e=>{
    if(!enabled()||!['ArrowLeft','ArrowRight','Home','End'].includes(e.key))return;
    const list=buttons(),index=list.indexOf(e.target);if(index<0)return;
    e.preventDefault();const next=e.key==='Home'?0:e.key==='End'?list.length-1:Math.max(0,Math.min(list.length-1,index+(e.key==='ArrowRight'?1:-1)));
    const target=list[next];if(!target)return;target.focus({preventScroll:true});setView(target.dataset.view);releaseLens();
  });
  window.addEventListener('resize',()=>{if(gesture){gesture=null;clearLens();updateNavGlider();}},{passive:true});
}

// ==================== Apple-Grade Scroll-Driven Parallax & Fade-In / Fade-Out Choreography ====================

let scrollChoreoRaf = 0;
let priorHeroChoreoNode=null,priorHeroChoreoWrap=null,priorHeroChoreoProgress=null;
const mobileChoreoSelector='.rail-section, .page-header, .settings-group, .detail-full-body > *, .empty-state-box';
let mobileChoreoRoot=null,mobileChoreoIntersection=null,mobileChoreoChanges=null,mobileChoreoDirty=true;
const mobileChoreoKnown=new Set(),mobileChoreoNear=new Set();
function resetMobileChoreoNode(el){
  if(el.dataset._scOp!==undefined){el.style.opacity='';delete el.dataset._scOp;}
  if(el.dataset._scTr!==undefined){el.style.transform='';delete el.dataset._scTr;}
  el.classList.remove('scroll-fade');
}
function clearMobileChoreo(){
  mobileChoreoIntersection?.disconnect();mobileChoreoChanges?.disconnect();
  for(const el of mobileChoreoKnown){if(el.isConnected)resetMobileChoreoNode(el);}
  mobileChoreoKnown.clear();mobileChoreoNear.clear();mobileChoreoRoot=null;mobileChoreoIntersection=null;mobileChoreoChanges=null;mobileChoreoDirty=true;
}
function mobileScrollChoreoTargets(){
  const root=$('#appMain');if(!root)return [];
  if(typeof IntersectionObserver!=='function')return $$(mobileChoreoSelector,root).filter(el=>{const r=el.getBoundingClientRect();return r.bottom>=-180&&r.top<=innerHeight+180;});
  if(mobileChoreoRoot!==root){
    clearMobileChoreo();mobileChoreoRoot=root;
    mobileChoreoIntersection=new IntersectionObserver(entries=>{
      for(const e of entries){
        if(!mobileChoreoKnown.has(e.target))continue;
        if(e.isIntersecting)mobileChoreoNear.add(e.target);
        else{mobileChoreoNear.delete(e.target);resetMobileChoreoNode(e.target);}
      }
      scheduleScrollChoreography();
    },{rootMargin:'25% 0px'});
    if(typeof MutationObserver==='function'){
      mobileChoreoChanges=new MutationObserver(()=>{mobileChoreoDirty=true;scheduleScrollChoreography();});
      mobileChoreoChanges.observe(root,{childList:true,subtree:true});
    }
  }
  if(mobileChoreoDirty){
    mobileChoreoDirty=false;
    const current=new Set($$(mobileChoreoSelector,root));
    for(const old of mobileChoreoKnown)if(!current.has(old)){mobileChoreoIntersection?.unobserve(old);mobileChoreoNear.delete(old);mobileChoreoKnown.delete(old);}
    for(const el of current)if(!mobileChoreoKnown.has(el)){mobileChoreoKnown.add(el);mobileChoreoIntersection?.observe(el);}
  }
  return Array.from(mobileChoreoNear).filter(x=>x.isConnected);
}
function runScrollChoreography() {
  scrollChoreoRaf = 0;
  // Skip per-frame JS scroll parallax on phones to keep WebView scrolling locked at 60-120fps.
  if (document.body.classList.contains('biro-mobile')) return;
  const reduced = Boolean(state.settings.reducedMotion||window.matchMedia?.('(prefers-reduced-motion: reduce)').matches);
  const vh = window.innerHeight || 900;
  const sy = window.scrollY || 0;

  // 1. Full-Viewport 100vh Cinema Hero Parallax & Atmospheric Dissolve
  const heroSec = $('.hero-section');
  if (heroSec) {
    const heroH = Math.max(400, heroSec.offsetHeight);
    const p = reduced ? 0 : Math.max(0, Math.min(1, sy / heroH));
    const bgWrap = heroSec.querySelector('.hero-backdrop-wrap');
    const sameHero=priorHeroChoreoNode===heroSec&&priorHeroChoreoWrap===bgWrap&&priorHeroChoreoProgress===p;
    priorHeroChoreoNode=heroSec;priorHeroChoreoWrap=bgWrap;priorHeroChoreoProgress=p;
    if(!sameHero){
    const content = heroSec.querySelector('.hero-content');
    const dots = heroSec.querySelector('.hero-controls-dock');
    const cue = heroSec.querySelector('.hero-scroll-cue');
    const portraitCard = heroSec.querySelector('.hero-portrait-card');

    if (bgWrap) {
      const nextTr = p > 0.001 ? `translate3d(0, ${(p * 92).toFixed(1)}px, 0) scale(${(1 + p * 0.045).toFixed(4)})` : '';
      const nextOp = p > 0.001 ? (1 - p * 0.72).toFixed(3) : '1';
      if (bgWrap.dataset._scTr !== nextTr) {
        bgWrap.dataset._scTr = nextTr;
        bgWrap.style.transform = nextTr;
      }
      if (bgWrap.dataset._scOp !== nextOp) {
        bgWrap.dataset._scOp = nextOp;
        bgWrap.style.opacity = nextOp;
      }
    }
    const fgOp = Math.max(0, 1 - p * 1.65).toFixed(3);
    const fgY = -(p * 40);
    if (content) {
      const tr = p > 0.001 ? `translate3d(0, ${fgY.toFixed(1)}px, 0)` : '';
      if (content.dataset._scOp !== fgOp) { content.dataset._scOp = fgOp; content.style.opacity = fgOp; }
      if (content.dataset._scTr !== tr) { content.dataset._scTr = tr; content.style.transform = tr; }
    }
    if (portraitCard) {
      const tr = p > 0.001 ? `translate3d(0, calc(-50% + ${(fgY * 0.75).toFixed(1)}px), 0)` : '';
      if (portraitCard.dataset._scOp !== fgOp) { portraitCard.dataset._scOp = fgOp; portraitCard.style.opacity = fgOp; }
      if (portraitCard.dataset._scTr !== tr) { portraitCard.dataset._scTr = tr; portraitCard.style.transform = tr; }
    }
    if (dots) {
      const tr = p > 0.001 ? `translate3d(0, ${(fgY * 0.65).toFixed(1)}px, 0)` : '';
      if (dots.dataset._scOp !== fgOp) { dots.dataset._scOp = fgOp; dots.style.opacity = fgOp; }
      if (dots.dataset._scTr !== tr) { dots.dataset._scTr = tr; dots.style.transform = tr; }
    }
    if (cue) {
      const cOp = Math.max(0, 1 - p * 4.5).toFixed(3);
      if (cue.dataset._scOp !== cOp) { cue.dataset._scOp = cOp; cue.style.opacity = cOp; }
      cue.style.pointerEvents = p > 0.16 ? 'none' : 'auto';
    }
    }
  }else{priorHeroChoreoNode=null;priorHeroChoreoWrap=null;priorHeroChoreoProgress=null;}

  // 2. Zero-Thrash Batched Read-Then-Write Scroll Choreography (0 interleaved layout flushes!)
  const touchLayout=document.body.classList.contains('biro-mobile')||document.body.classList.contains('biro-ipad');
  if(!touchLayout&&mobileChoreoRoot)clearMobileChoreo();
  const targets=touchLayout?mobileScrollChoreoTargets():$$('#appMain .rail-section, #appMain .page-header, #appMain .settings-group, #appMain .detail-full-body > *, #appMain .empty-state-box');
  if (!targets.length) return;
  if (reduced) {
    for (const el of targets) {
      if (el.dataset._scOp !== '1') { el.dataset._scOp = '1'; el.style.opacity = '1'; }
      if (el.dataset._scTr !== '') { el.dataset._scTr = ''; el.style.transform = ''; }
    }
    return;
  }

  // Pass A: pure READ (single layout flush for all sections!)
  const rects = new Array(targets.length);
  for (let i = 0; i < targets.length; i++) {
    rects[i] = targets[i].getBoundingClientRect();
  }

  // Pass B: pure WRITE (only touch DOM attributes whose value actually changed!)
  const enterZone = vh * 0.24;
  const enterDenom = Math.max(120, enterZone);
  const exitZone = 175;
  for (let i = 0; i < targets.length; i++) {
    const el = targets[i];
    const r = rects[i];
    if (!el.classList.contains('scroll-fade')) el.classList.add('scroll-fade');
    let op = 1;
    let ty = 0;
    let sc = 1;
    if (r.top > vh - enterZone) {
      const enterT = Math.max(0, Math.min(1, (vh - r.top) / enterDenom));
      const enterEase = enterT * (2 - enterT);
      op = Math.max(0.06, enterEase);
      ty = (1 - enterEase) * 32;
      sc = 0.984 + enterEase * 0.016;
    } else if (r.bottom < 52 + exitZone) {
      const exitT = Math.max(0, Math.min(1, (r.bottom - 52) / exitZone));
      const exitEase = exitT * (2 - exitT);
      op = Math.max(0.14, exitEase);
      ty = -(1 - exitEase) * 14;
      sc = 0.986 + exitEase * 0.014;
    }
    const opStr = op.toFixed(3);
    const trStr =
      Math.abs(ty) > 0.25 || Math.abs(1 - sc) > 0.001
        ? `translate3d(0, ${ty.toFixed(1)}px, 0) scale(${sc.toFixed(4)})`
        : '';
    if (el.dataset._scOp !== opStr) {
      el.dataset._scOp = opStr;
      el.style.opacity = opStr;
    }
    if (el.dataset._scTr !== trStr) {
      el.dataset._scTr = trStr;
      el.style.transform = trStr;
    }
  }
}

function scheduleScrollChoreography() {
  if (scrollChoreoRaf||document.hidden) return;
  scrollChoreoRaf = requestAnimationFrame(runScrollChoreography);
}

function pushNavSnapshot({ fromSearch = false } = {}) {
  const entry = {
    view: state.view,
    scrollY: window.scrollY || 0,
  };
  if (state.view === AI_SHORT_VIEW) entry.aiCatalogPrefs={
    kind:AI_SHORT_VIEW, sub:state.catalog.sub, region:state.catalog.region,year:state.catalog.year,
    sort:state.catalog.sort,sourceFilter:state.catalog.sourceFilter||'all', aiQuery:state.catalog.aiQuery||''
  };
  if (state.view === 'detail' && state.activeDetail?.item?.id) {
    entry.detailArgs = { kind: state.activeDetail.item.kind || 'movie', id: state.activeDetail.item.id, exactRequested: Boolean(state.lastDetailTarget?.exactRequested) };
  }
  const restoreQuery = state.searchPhase === 'compact' ? ($('#searchInput')?.value.trim() || '') : state.searchQuery;
  if (fromSearch && ['compact','expanded'].includes(state.searchPhase) && restoreQuery) {
    entry.searchRestore = {
      phase: state.searchPhase,
      query: restoreQuery,
      tab: state.searchTab || 'all',
      results: state.searchResults || [],
      stats: state.searchStats || null,
      hub: state.searchHub || { pansou_hits: [], emby_items: [], magnet_hits: [], channels_active: [] },
      scrollTop: $('#searchBody')?.scrollTop || 0,
    };
  }
  const prev = state.navStack[state.navStack.length - 1];
  if (
    prev &&
    prev.view === entry.view &&
    !entry.searchRestore &&
    !prev.searchRestore &&
    prev.detailArgs?.id === entry.detailArgs?.id
  ) {
    prev.scrollY = entry.scrollY;
    return;
  }
  state.navStack.push(entry);
  if (state.navStack.length > 20) state.navStack.shift();
}

function restoreSearchFromSnapshot(snap) {
  if (!snap?.query) return;
  if (snap.phase === 'compact') {
    // Restore the typed value, not a new full-search request.
    openSearchIsland();
    const input = $('#searchInput');
    if (input) input.value = snap.query;
    $('#clearSearchInputBtn')?.classList.remove('hidden');
    searchSuggest?.refresh();
    return;
  }
  const island = $('#searchIsland');
  const backdrop = $('#searchBackdrop');
  const input = $('#searchInput');
  if (!island || !backdrop) return;
  clearTimeout(state.searchCloseTimer);
  state.searchQuery = snap.query;
  state.searchTab = snap.tab || 'all';
  state.searchResults = snap.results || [];
  state.searchStats = snap.stats || null;
  state.searchHub = snap.hub || { pansou_hits: [], emby_items: [], magnet_hits: [], channels_active: [] };
  state.searchLoading = false;
  state.searchPhase = 'expanded';
  if (input) input.value = snap.query;
  island.classList.remove('hidden', 'is-closing', 'is-morphing-origin');
  island.classList.add('is-expanded');
  backdrop.classList.remove('hidden', 'is-closing');
  backdrop.classList.add('is-expanded');
  $('#collapseSearchBtn')?.classList.remove('hidden');
  $('#clearSearchInputBtn')?.classList.remove('hidden');
  applyIslandRect(island, computeExpandedIslandRect());
  syncBodyModalLock();
  renderSearchTabs();
  renderSearchBody();
  requestAnimationFrame(() => {
    const body = $('#searchBody');
    if (body && snap.scrollTop) body.scrollTop = snap.scrollTop;
  });
}

let lastPlayerBackAt=-Infinity;
let playerBackInFlight=false;
function forceClosePlayer() {
  playerBackInFlight = false;
  lastPlayerBackAt = performance.now();
  if (!state.player.open) {
    if (isPlayerWindow()) desktopIpc('close_player_window');
    else $('#playerOverlay')?.classList.add('hidden');
    return true;
  }
  closeAllPopovers();
  exitRoiDrawMode();
  playerBackInFlight = true;
  Promise.resolve(closePlayer())
    .catch((err) => {
      console.error('[Biro] forceClosePlayer error:', err);
      state.player.open = false;
      if (isPlayerWindow()) desktopIpc('close_player_window');
      else $('#playerOverlay')?.classList.add('hidden');
      syncBodyModalLock();
    })
    .finally(() => {
      playerBackInFlight = false;
    });
  return true;
}

function consumePlayerBack(){
  if(playerBackInFlight)return true;
  if(!state.player.open)return false;
  if(isMobilePlayerUnlockGuarded())return true;
  const now=performance.now();if(now-lastPlayerBackAt<300)return true;lastPlayerBackAt=now;
  if(state.player.roiDrawActive){exitRoiDrawMode();return true;}
  // Mobile popovers are independent of desktop activePopover; dismiss the
  // innermost surface BEFORE any real player exit/orientation change.
  if(isMobilePopoverOpen()){closeMobileSheet();bumpHud();return true;}
  if(state.player.activePopover){closeAllPopovers();return true;}
  if(isMobilePlayerLocked()){revealMobileLockOverlay();return true;}
  playerBackInFlight=true;
  Promise.resolve(closePlayer())
    .catch((err)=>{
      console.error('[Biro] closePlayer error:', err);
      state.player.open = false;
      if (isPlayerWindow()) desktopIpc('close_player_window');
      else $('#playerOverlay')?.classList.add('hidden');
      syncBodyModalLock();
    })
    .finally(()=>{playerBackInFlight=false;});
  return true;
}
function navigateBack() {
  if (isOnboardingGuideOpen()) {
    closeOnboardingGuide({ markDone: true });
    return true;
  }
  if(playerBackInFlight||(!state.player.open&&performance.now()-lastPlayerBackAt<300))return true;
  if (!$('#castOverlay')?.classList.contains('hidden')) {
    closeCastModal();
    return true;
  }
  if (state.player.open) return consumePlayerBack();
  if (isMobilePopoverOpen()) {
    closeMobileSheet();
    return true;
  }
  if (isHubSubpageOpen()) {
    const top = state.navStack[state.navStack.length - 1];
    closeHubSheet({ rerender: !(top && top.view !== 'profile') });
    if (!(top && top.view !== 'profile')) return true;
  }
  if (state.searchPhase !== 'closed') {
    closeSearchIsland();
    return true;
  }
  const prev = state.navStack.pop();
  if (prev) {
    if (prev.view === 'detail' && prev.detailArgs) {
      openDetail(prev.detailArgs.kind, prev.detailArgs.id, { pushNav: false, exactRequested: prev.detailArgs.exactRequested });
      return true;
    }
    if(prev.view===AI_SHORT_VIEW&&prev.aiCatalogPrefs) Object.assign(state.catalog,prev.aiCatalogPrefs);
    setView(prev.view || 'home', { preserveCatalog: true, keepNavStack: true, scrollY: prev.scrollY || 0 });
    if (prev.searchRestore) {
      restoreSearchFromSnapshot(prev.searchRestore);
    }
    return true;
  }
  if (state.view !== 'home') {
    setView('home');
    return true;
  }
  return false;
}

function setView(view, { preserveCatalog = false, keepNavStack = false, scrollY = 0 } = {}) {
  const previousView = state.view;
  if (previousView!==view&&CATALOG_CONFIGS[previousView]) {
    state.catalog.aiController?.abort();state.catalog.catalogController?.abort();
    state.catalog.aiController=null;state.catalog.catalogController=null;state.catalog.reqSeq++;
    state.catalog.loading=false;state.catalog.loadingMore=false;
    catalogLoadMoreObserver?.disconnect();
    setTopLoading(false);
  }
  if (previousView === 'detail' && view !== 'detail') {
    state.detailReqSeq = (state.detailReqSeq || 0) + 1;
    setTopLoading(false);
  }
  syncAiShortHash(view, previousView);
  closeSearchIsland();
  if (view !== 'profile') closeHubSheet({ rerender: false });
  if (!keepNavStack) {
    state.navStack = [];
  }
  state.view = view;
  document.body.classList.toggle('view-detail', view === 'detail');
  $$('#navPill .nav-item').forEach((btn) => {
    btn.classList.toggle('active', btn.dataset.view === view);
  });
  updateNavGlider();
  syncMobileTabBar();
  syncNativeShellState();
  $('#openProfileBtn')?.classList.toggle('active', view === 'profile' || view === 'settings');

  window.scrollTo({ top: scrollY, behavior: scrollY > 0 || state.settings.reducedMotion ? 'auto' : 'smooth' });
  if (view === 'home') renderHome();
  else if (view === 'calendar') renderCalendar();
  else if (view === 'profile') renderProfilePage(buildHubUiContext());
  else if (view === 'settings') renderSettingsPage();
  else if (view === 'detail') renderDetailPage();
  else if (view === 'library') {
    renderLibrary();
    fetchLibraryData().then(() => {
      if (state.view === 'library' && !syncLibraryLocalInPlace()) renderLibrary();
    });
  } else if (CATALOG_CONFIGS[view]) {
    if (!preserveCatalog || (view===AI_SHORT_VIEW&&state.catalog.kind!==view)) {
      const savedCat = (uiPrefs.catalogByKind || {})[view] || {};
      const cfg = CATALOG_CONFIGS[view];
      const previousKind = state.catalog.kind;
      state.catalog.kind = view;
      state.catalog.sub = cfg.subs.includes(savedCat.sub) ? savedCat.sub : '全部';
      state.catalog.region = CATALOG_REGIONS.includes(savedCat.region) ? savedCat.region : '全部';
      state.catalog.year = CATALOG_YEARS.includes(savedCat.year) ? savedCat.year : '全部';
      state.catalog.sort = CATALOG_SORTS.some(([k]) => k === savedCat.sort) ? savedCat.sort : 'hot';
      state.catalog.page = 1;
      state.catalog.drawerOpen = Boolean(savedCat.drawerOpen);
      if(view===AI_SHORT_VIEW) state.catalog.sourceFilter=savedCat.sourceFilter||'all';
      else if(previousKind===AI_SHORT_VIEW) state.catalog.sourceFilter='all';
      state.catalog.aiQuery = ''; state.catalog.aiRemoteSearch=null;
      if(view===AI_SHORT_VIEW){state.catalog.aiSourceOptions=[];state.catalog.aiAvailableRegions=null;state.catalog.aiAvailableYears=null;state.catalog.aiHasRatings=null;}
    }
    if(preserveCatalog && state.catalog.catalogKey===catalogRequestKey(state.catalog) && state.catalog.items.length && !state.catalog.catalogStale && Date.now()-state.catalog.catalogLoadedAt<120000){
      renderCatalogPage();if(scrollY>0)requestAnimationFrame(()=>window.scrollTo({top:scrollY,behavior:'auto'}));
    } else fetchCatalogPage(false);
  }
  scheduleScrollChoreography();
}

// ==================== Flagship Apple TV+ / Infuse Cinema Player ====================

const videoEl = $('#cinemaVideo');
const webglCanvas = $('#webglCanvas');
const webcodecsCanvas = $('#webcodecsCanvas');
const danmakuCanvas = $('#danmakuCanvas');
const webgl = new WebGLCinemaPipeline(webglCanvas, videoEl);
window.__cinemaWebgl = webgl;
webgl.onThermalFallback = ({ to, avgMs, cap } = {}) => {
  state.player.enhancement.super_res = normalizeSuperResMode(to || 'fsr_easu');
  syncEnhancementUi();
  refreshMobilePlayerUi();
  showGestureToast(`L2 超分帧耗时 ${avgMs}ms（${cap}），已自动回落 L1 清晰锐化防发烫`, 2800);
};
const audioDsp = new CinemaAudioDsp(videoEl);
const danmaku = new DanmakuOverlay(danmakuCanvas, videoEl);

const playbackSession = new PlaybackSession();
const playerLoadingUi = createPlayerLoadingUi({
  document,
  onTimeout: generation => finishFailedPlayback(generation, 'timeout'),
  onCancel: generation => {
    if (!state.player.open || generation !== state.player.streamLoadId) return;
    state.player.quickPlaySeq++;
    state.player.streamLoadId = playbackSession.close();
    resetPlayerVisualStage();
    closePlayer();
  },
  onSwitch: () => retryCurrentPlayback(true),
});
function currentPlayback(generation) {
  return state.player.open && playbackSession.current(generation) && generation === state.player.streamLoadId;
}
function finishFailedPlayback(generation, code = 'network', target = null) {
  if (!currentPlayback(generation)) return false;
  const item = state.player.detail?.item;
  const identity = target || (item?.id ? { kind: item.kind || 'movie', id: item.id, title: item.title || '' } :
    state.player.pendingPlaybackTarget || {kind:'movie',id:'',title:''});
  const canSwitch = getActiveEpisodeStreams().length > 1;
  state.player.failureResumeSec = Math.max(0, getActivePlaybackTime());
  state.player.failureStreamKey=state.player.lastFailedLineKey||currentActiveSource(generation)?.key||getCanonicalStreamKey(getActiveEpisodeStreams()[state.player.streamIdx]);
  if(currentActiveSource(generation))reportCurrentPlaybackFailure(generation,code==='timeout'?'unknown':code);
  state.player.quickPlaySeq++;
  state.player.streamLoadId = playbackSession.close();
  resetPlayerVisualStage();
  state.player.isLoadingSource = false;
  state.player.activeStreamUrl = '';
  activeStreamProxyTokenPrefix = '';
  state.player.emptyRescueTarget = identity;
  state.player.transportFailure = code !== 'no_source';
  playerLoadingUi.fail(generation, { code, canSwitch, allowSearch: code === 'no_source' && !isAiShortId(identity.id) && !isAiShortItem(item) });
  bumpHud();
  return true;
}
function retryCurrentPlayback(switchLine = false) {
  if (!state.player.open || !state.player.detail?.item || !getActiveEpisodeStreams().length) return false;
  const streams=getActiveEpisodeStreams();
  const failedKey=state.player.failureStreamKey||getSelectedStreamKey();
  const failedIdx=streams.findIndex(st=>getCanonicalStreamKey(st)===failedKey);
  if(!switchLine&&failedKey&&failedIdx<0)return false;
  if(switchLine){if(streams.length<2)return false;state.player.streamIdx=failedIdx>=0?(failedIdx+1)%streams.length:0;}
  else if(failedIdx>=0)state.player.streamIdx=failedIdx;
  const resume = Number.isFinite(state.player.failureResumeSec) ? state.player.failureResumeSec : getActivePlaybackTime();
  state.player.failoverTried = 0;
  state.player.failedStreamKeys?.clear();
  playerLoadingUi.reset();
  populateQualityMenu();
  updatePlayerHeader();
  loadActiveStream(resume, { manualLine: true }).catch(() => {});
  return true;
}
function isAirPlayWirelessActive() {
  if (!videoEl) return false;
  return Boolean(
    videoEl.webkitCurrentPlaybackTargetIsWireless === true ||
    videoEl.webkitPresentationMode === 'external-display' ||
    state.player.airplayWireless === true
  );
}

function isLoopbackOrRelativeMediaUrl(raw) {
  const s = String(raw || '').trim();
  if (!s) return true;
  if (s.startsWith('blob:') || s.startsWith('/')) return true;
  try {
    const u = new URL(s, location.href);
    const host = (u.hostname || '').toLowerCase();
    return host === '127.0.0.1' || host === 'localhost' || host === '::1';
  } catch {
    return true;
  }
}

async function resolveAirPlayReachableUrl(streamUrl, { title = '', mediaId = '', useProxy = false, lanIp = '' } = {}) {
  const cleanUrl = String(streamUrl || '').trim();
  if (!cleanUrl) return { ok: false, error: '当前无可投屏的视频线路' };
  if (isStaticWebRuntime()) {
    return { ok: true, url: cleanUrl, proxied: false, reason: 'static_direct' };
  }
  const res = await apiPost('/api/cast/push', {
    kind: 'airplay',
    stream_url: cleanUrl,
    title: title || state.player.detail?.item?.title || 'Biro 影院投屏',
    media_id: mediaId || state.player.detail?.item?.id || '',
    position_sec: Math.max(0, Math.floor(getActivePlaybackTime())),
    use_proxy: Boolean(useProxy),
    lan_ip: lanIp || _castSelectedLanIp || undefined,
  });
  if (res?.ok && (res.url || res.lan_play_url)) {
    return {
      ok: true,
      url: String(res.url || res.lan_play_url),
      proxied: Boolean(res.proxied),
      is_hls: Boolean(res.is_hls),
      reason: String(res.reason || ''),
      lan_ip: String(res.lan_ip || lanIp || ''),
    };
  }
  return { ok: false, error: res?.error || '获取 AirPlay 投屏地址失败' };
}

async function switchVideoToAirPlaySource({ useProxy = false, fromUserAction = false, lanIp = '' } = {}) {
  if (!videoEl || !state.player.open) return { ok: false, error: '请先开始播放视频' };
  if (state.player._airplaySwitching) return { ok: true, skipped: true };
  const now = Date.now();
  if (!fromUserAction && (state.player._airplayFailCount || 0) >= 2 && now - (state.player._airplayLastFailAt || 0) < 20000) {
    return { ok: false, circuitOpen: true, error: 'AirPlay 连续失败已熔断，请手动重试或切换代理中转' };
  }
  const castCtx = resolveCastStreamContext(state.player.detail?.item);
  const sourceRef = state.player.activeStreamUrl || castCtx.stream_url;
  if (!sourceRef) return { ok: false, error: '当前无可投屏的视频流' };

  const curSrc = videoEl.currentSrc || videoEl.src || '';
  const alreadyReachable =
    !state.player.hls &&
    !isLoopbackOrRelativeMediaUrl(curSrc) &&
    state.player._airplayResolvedFor === sourceRef &&
    Boolean(state.player._airplayProxied) === Boolean(useProxy);

  // Always disable WebGL2/FSR overlay when entering AirPlay so local GPU doesn't waste battery or obscure system AirPlay UI.
  webgl.setZeroCopyBypass(true);
  if (webglCanvas) webglCanvas.style.opacity = '0';

  if (alreadyReachable) {
    clearPlaybackWatchdogs();
    playerLoadingUi.ready(state.player.streamLoadId);
    return { ok: true, url: curSrc, proxied: Boolean(state.player._airplayProxied), reason: state.player._airplayReason || '' };
  }

  state.player._airplaySwitching = true;
  try {
    const resolved = await resolveAirPlayReachableUrl(sourceRef, {
      title: castCtx.title,
      mediaId: castCtx.media_id,
      useProxy,
      lanIp,
    });
    if (!resolved.ok || !resolved.url) {
      if (!fromUserAction) {
        state.player._airplayFailCount = (state.player._airplayFailCount || 0) + 1;
        state.player._airplayLastFailAt = Date.now();
      }
      return resolved;
    }
    const pos = Math.max(0, getActivePlaybackTime());
    const wasPaused = Boolean(videoEl.paused);
    const loadId = state.player.streamLoadId;
    destroyHls();
    state.player.activeDecodeBackend = 'browser_native';
    state.player.activeDecodeReason = resolved.proxied
      ? 'AirPlay · 局域网代理流'
      : 'AirPlay · 公网直连原流';
    state.player._airplayResolvedFor = sourceRef;
    state.player._airplayUrl = resolved.url;
    state.player._airplayProxied = resolved.proxied;
    state.player._airplayReason = resolved.reason;
    if (fromUserAction) {
      state.player._airplayFailCount = 0;
    }
    syncDecodeRouteUi();

    videoEl.setAttribute('x-webkit-airplay', 'allow');
    videoEl.disableRemotePlayback = false;
    videoEl.src = resolved.url;
    const applyPosOnce = () => {
      if (loadId !== state.player.streamLoadId || !state.player.open) return;
      if (pos > 0.5 && Number.isFinite(videoEl.duration) && pos < videoEl.duration - 2) {
        try {
          videoEl.currentTime = pos;
        } catch {
          // ignore
        }
      }
      markBrowserPlaybackReady(loadId, true);
    };
    videoEl.addEventListener('loadedmetadata', applyPosOnce, { once: true });
    videoEl.load();
    clearPlaybackWatchdogs();
    if (isAirPlayWirelessActive()) {
      playerLoadingUi.ready(loadId);
    }
    if (!wasPaused || fromUserAction) {
      videoEl.play().catch(() => {});
    }
    showGestureToast(
      resolved.proxied ? '✦ AirPlay 已切换局域网代理中转流' : '✦ AirPlay 已切换公网直连（锁屏不中断）',
      2400
    );
    return resolved;
  } finally {
    state.player._airplaySwitching = false;
  }
}

function markBrowserPlaybackReady(generation, frameReceived = false) {
  const wireless = isAirPlayWirelessActive();
  if (!currentPlayback(generation) || isWebCodecsActive() || isEmbeddedNativeActive()) return false;
  if (
    !wireless &&
    (videoEl.readyState < 2 ||
      !(videoEl.videoWidth > 0) ||
      (!frameReceived && typeof videoEl.requestVideoFrameCallback === 'function'))
  ) {
    return false;
  }
  state.player._stallActive = false;
  if (state.player._browserFirstFrameGeneration !== generation) {
    state.player._browserFirstFrameGeneration = generation;
    syncOwnedCardRuntimeUi();
    confirmTrackRouteOnFirstFrame(generation);
    refreshCurrentTrackMetadata(generation).catch(() => {});
    const active=currentActiveSource(generation);
    const elapsed=active?performance.now()-active.startedAt:null;
    reportSourceHealth(active?.stream,true,elapsed);
  }
  clearPlaybackWatchdogs();
  playerLoadingUi.ready(generation);
  return true;
}
function waitForBrowserFrame(generation) {
  if (!currentPlayback(generation)) return;
  if (isAirPlayWirelessActive() || typeof videoEl.requestVideoFrameCallback !== 'function') {
    markBrowserPlaybackReady(generation, true);
    return;
  }
  if (state.player._rvfcGeneration === generation && state.player._rvfcPending) return;
  state.player._rvfcGeneration = generation;
  state.player._rvfcPending = true;
  const signal = playbackSession.controller.signal;
  const route=String(state.player.activeStreamUrl||'');
  const expected=/^\/api\/media\/[a-f0-9]{64}\/(?:remux|transcode)(?:\?|$)/i.test(route)
    ? new URL(route,location.href).href:null;
  const id = videoEl.requestVideoFrameCallback(() => {
    signal.removeEventListener('abort', cancel);
    if(!currentPlayback(generation)||state.player._rvfcGeneration!==generation)return;
    state.player._rvfcPending = false;
    if(expected && videoEl.currentSrc!==expected){waitForBrowserFrame(generation);return;}
    markBrowserPlaybackReady(generation, true);
  });
  const cancel = () => {
    try { videoEl.cancelVideoFrameCallback(id); } catch {}
    if (state.player._rvfcGeneration === generation) state.player._rvfcPending = false;
  };
  signal.addEventListener('abort', cancel, { once: true });
}
function acceptedPlayerProxy(value) {
  const url = String(value || '');
  if (/^\/api\/media\/[^/?#]+(?:[/?#]|$)/.test(url)) return true;
  return isStaticWebRuntime() && /^https?:\/\//i.test(url);
}
let webcodecsPlayer = null;
let webcodecsActive = false;
let latestPrefetchStats = null;
let prefetchStatsTimer = null;
let _webCodecsCapsPromise = null;

function isWebCodecsActive() {
  return Boolean(webcodecsActive && webcodecsPlayer);
}

function stopPrefetchStatsPolling() {
  if (prefetchStatsTimer) {
    clearInterval(prefetchStatsTimer);
    prefetchStatsTimer = null;
  }
  latestPrefetchStats = null;
}

function startPrefetchStatsPolling() {
  stopPrefetchStatsPolling();
  const prefix = activeStreamProxyTokenPrefix;
  if (!prefix) return;
  const poll = async () => {
    if (!state.player.open || activeStreamProxyTokenPrefix !== prefix) return;
    try {
      const res = await fetch(`${prefix}/stats`, { cache: 'no-store' });
      if (!res.ok) return;
      const data = await res.json();
      if (data?.ok && state.player.open && activeStreamProxyTokenPrefix === prefix) {
        const mbPerSec = Number(data.measured_mbps || 0) > 0 ? Number(data.measured_mbps) / 8 : null;
        latestPrefetchStats = {
          active: Boolean(data.active),
          cacheHits: Number(data.cache_hits || 0),
          cachedChunks: Number(data.cached_chunks || 0),
          measuredMbps: Number(data.measured_mbps || 0),
          prefetchMbps: mbPerSec,
        };
        const telEl = $('#decodeTelemetryLine');
        if (telEl && state.player.activePopover === 'decode') {
          telEl.textContent = getDecodeTelemetryText();
        }
      }
    } catch {
      // non-fatal
    }
  };
  setTimeout(poll, 1600);
  prefetchStatsTimer = setInterval(poll, 4000);
}

function stopWebCodecsPlayer() {
  webcodecsActive = false;
  if (webcodecsPlayer) {
    try {
      webcodecsPlayer.destroy();
    } catch {
      // ignore
    }
    webcodecsPlayer = null;
  }
  if (webcodecsCanvas) {
    webcodecsCanvas.classList.add('hidden');
  }
  if (videoEl) {
    videoEl.style.visibility = '';
  }
}

function getDeviceClassForDecode() {
  if (document.body.classList.contains('biro-ipad')) return 'ipad';
  if (document.body.classList.contains('biro-mobile')) {
    return document.body.classList.contains('platform-android') ? 'android' : 'ios';
  }
  return isWindowsDesktop() ? 'pc_desktop' : 'web';
}

async function ensureWebCodecsCaps() {
  if (state.player.webCodecsCaps) return state.player.webCodecsCaps;
  if (!_webCodecsCapsPromise) {
    _webCodecsCapsPromise = probeWebCodecs4kSupport()
      .then((caps) => {
        state.player.webCodecsCaps = caps;
        return caps;
      })
      .catch(() => ({ available: false }));
  }
  return _webCodecsCapsPromise;
}

subscribePlatformRuntime(runtime => {
  if (!state.player.open) return;
  if (runtime.lifecycle !== 'active') {
    stopPrefetchStatsPolling();
  } else if (!prefetchStatsTimer) {
    startPrefetchStatsPolling();
  }
});

const decodeArbiter = new DecodeArbiter({
  getPlaybackMetrics: () => {
    if (isWebCodecsActive()) {
      const wt = webcodecsPlayer.getTelemetry();
      return {
        totalFrames: Number(wt.presentedFrames || 0) + Number(wt.droppedFrames || 0),
        droppedFrames: Number(wt.droppedFrames || 0),
        stallCount: Number(wt.stallCount || 0),
        bufferAheadSec: Number(wt.bufferAheadSec || 0),
        currentTime: Number(wt.currentTime || 0),
        videoWidth: Number(wt.width || 0),
        paused: !webcodecsPlayer._playing,
        ended: Boolean(webcodecsPlayer._ended),
        fps: Number.isFinite(wt.fps) ? wt.fps : null,
        bitrateKbps: getConfirmedMediaSpecs().bitrate_kbps,
      };
    }
    const pq = typeof videoEl?.getVideoPlaybackQuality === 'function' ? videoEl.getVideoPlaybackQuality() : null;
    const cur = Number(videoEl?.currentTime) || 0;
    let bufAhead = 0;
    try {
      const b = videoEl?.buffered;
      if (b && b.length) {
        for (let i = 0; i < b.length; i++) {
          if (cur >= b.start(i) - 0.5 && cur <= b.end(i) + 0.5) {
            bufAhead = Math.max(0, b.end(i) - cur);
            break;
          }
        }
      }
    } catch {
      // ignore
    }
    return {
      totalFrames: Number(pq?.totalVideoFrames || 0),
      droppedFrames: Number(pq?.droppedVideoFrames || 0),
      stallCount: Number(state.player.stallCount || 0),
      bufferAheadSec: bufAhead,
      currentTime: cur,
      videoWidth: Number(videoEl?.videoWidth || 0),
      paused: Boolean(videoEl?.paused),
      ended: Boolean(videoEl?.ended),
      isWirelessCast: isAirPlayWirelessActive(),
    };
  },
  getPrefetchStats: () => latestPrefetchStats,
  isWebglActive: () => Boolean(webgl.active && webgl.needsWebGL()),
  onRelieveWebgl: (reason) => {
    webgl.setZeroCopyBypass(true);
    webglCanvas.style.opacity = '0';
    syncDecodeRouteUi();
    showGestureToast(`✦ ${reason}`, 2400);
  },
  onEscalateEngine: (nextEngine, reason) => {
    if(currentPurifyCompatLease())return;
    if (!state.player.open || isEmbeddedNativeActive()) return;
    if (normalizeDecodeRouteKey(state.player.decodeRoute || 'auto') !== 'auto') return;
    const curT = getActivePlaybackTime();
    showGestureToast(`✦ ${reason} → ${DECODE_ROUTE_LABELS[nextEngine] || nextEngine}`, 2600);
    loadActiveStream(curT, { manualLine: true, forcedEngine: nextEngine }).catch(() => {});
  },
  onSuggestLineFailover: (reason) => {
    if(currentPurifyCompatLease())return;
    if (!state.player.open || isEmbeddedNativeActive()) return;
    showGestureToast(`✦ ${reason}`, 2400);
    tryFailoverStream();
  },
  onStatusChange: () => {
    const telEl = $('#decodeTelemetryLine');
    if (telEl && state.player.activePopover === 'decode') {
      telEl.textContent = getDecodeTelemetryText();
    }
  },
});

function getNativeHostInfo() {
  const h = state.player.nativeHost || window.__BIRO_NATIVE_HOST__;
  if (h && typeof h === 'object') return h;
  return { supported: false, mode: 'unavailable', wid: 0, dcomp_active: false, active: false };
}

function isEmbeddedNativeActive() {
  return Boolean(state.player.nativeEmbedded && mpvRemote.isEmbedded());
}


// Independent opt-in; no HLS/remote/native route, no persistent consent or
// implicit engine change. Exact current raw indexed local representation only.
let ownedCardRuntime=null;
function currentOwnedCardSource(pendingFrame=false,rollbackOnly=false){
  const generation=state.player.streamLoadId;
  const presentationEligible=videoEl.ownerDocument===document&&!document.pictureInPictureElement&&!state.player.pipWin&&!state.player.desktopMiniPip;
  if((!rollbackOnly&&(document.hidden||!presentationEligible))||!currentPlayback(generation)||state.player._browserFirstFrameGeneration!==generation||isEmbeddedNativeActive()||isWebCodecsActive()||
     !/Windows/i.test(navigator.userAgent||'')||window.__BIRO_NATIVE__?.platform||state.player.hls||
     playbackSession.mode!=='source'||playbackSession.originSec!==0||playbackSession.adTimeline||
     state.player.activeDecodeBackend!=='browser_native'||(!pendingFrame&&videoEl.readyState<2)||typeof videoEl.requestVideoFrameCallback!=='function')return null;
  const item=state.player.detail?.item,active=currentActiveSource(generation),stream=active?.stream,path=item?.local_path;
  if(typeof path!=='string'||!(/^[A-Za-z]:/.test(path)&&[47,92].includes(path.charCodeAt(2)))||stream?.source_kind!=='local'||stream.url!==path)return null;
  const token=activeStreamProxyTokenPrefix;
  if(!/^\/api\/media\/[a-f0-9]{64}$/.test(token||'')||state.player.activeStreamUrl!==token)return null;
  try{if(new URL(videoEl.currentSrc,location.href).href!==new URL(token,location.href).href)return null;}catch{return null;}
  const duration=videoEl.duration,range=videoEl.seekable,time=videoEl.currentTime;
  if(!Number.isFinite(duration)||duration<30||duration>86400||!Number.isFinite(time)||
    (!pendingFrame&&(!range?.length||range.start(0)>.1||range.end(range.length-1)<duration-.5)))return null;
  const ep=episodeProgressKey();if(!ep||!active.key||!item?.id||ep.media_id!==String(item.id))return null;
  return {token,mediaId:ep.media_id,episodeId:ep.episode_id,lineKey:active.key,generation,duration,time,paused:videoEl.paused,width:videoEl.videoWidth,height:videoEl.videoHeight,presentationEligible};
}
function ownedCardUiStatus(kind,text){
  const status=$('#ownedCardStatus');if(status){status.dataset.state=kind;status.textContent=text;}
  syncOwnedCardRuntimeUi();
}
function syncOwnedCardRuntimeUi(){
  const enabled=!!currentOwnedCardSource(),consent=$('#ownedCardConsent'),start=$('#btnOwnedCardScan'),keep=$('#btnOwnedCardKeepOriginal');
  if(consent)consent.disabled=!enabled&&!ownedCardRuntime?.canCancelPreciseHold();
  if(start)start.disabled=!enabled||!consent?.checked||Boolean(ownedCardRuntime?.active);
  if(keep)keep.disabled=!ownedCardRuntime?.active&&!ownedCardRuntime?.lastSkip&&!ownedCardRuntime?.lastAttempt;
}
function stopOwnedCardRuntime({message='新线路需重新确认 · 保持原片',clearConsent=true,restorePendingPrecision=false,preservePendingRecovery=false}={}){
  const hadHold=ownedCardRuntime?.isPreciseHolding();
  if(clearConsent&&$('#ownedCardConsent'))$('#ownedCardConsent').checked=false;
  ownedCardRuntime?.stop(message,{restorePendingPrecision});if(ownedCardRuntime&&clearConsent&&!(preservePendingRecovery&&hadHold)){ownedCardRuntime.lastSkip=null;ownedCardRuntime.lastAttempt=null;}
  if(!ownedCardRuntime)ownedCardUiStatus('original',message);
}
function bindOwnedCardRuntime(){
  if(ownedCardRuntime)return;
  const request=async(path,body,signal)=>{
    const response=await fetch('/api/purify/owned-card/'+path,{method:'POST',credentials:'same-origin',cache:'no-store',signal,
      headers:{'Content-Type':'application/json'},body:JSON.stringify(body)});
    return response.ok?await response.json():null;
  };
  const payload=(base,receipt)=>({stream_url:base.token,media_id:base.mediaId,generation:base.generation,
    consent:$('#ownedCardConsent')?.checked===true,...(receipt?{receipt}:{})});
  ownedCardRuntime=new OwnedCardRuntime({video:videoEl,current:currentOwnedCardSource,consent:()=>$('#ownedCardConsent')?.checked===true,
    authorize:(base,receipt,signal)=>request('authorize',payload(base,receipt),signal),
    videoOnlyProof:(base,receipt,signal)=>request('video-only',payload(base,receipt),signal),
    ocr:(base,receipt,image,signal)=>request('ocr',{...payload(base,receipt),image_b64:image},signal),
    revoke:(base,receipt)=>fetch('/api/purify/owned-card/revoke',{method:'POST',credentials:'same-origin',cache:'no-store',keepalive:true,headers:{'Content-Type':'application/json'},body:JSON.stringify({...payload(base,receipt),consent:false})}),
    seek:(sec,internalToken=null)=>seekActivePlayback(sec,internalToken),status:ownedCardUiStatus,
    pendingCurrent:()=>currentOwnedCardSource(true),rollbackCurrent:()=>currentOwnedCardSource(true,true),clearConsent:()=>{if($('#ownedCardConsent'))$('#ownedCardConsent').checked=false;},playbackUi:()=>syncPlayPauseIcons()});
  $('#ownedCardConsent')?.addEventListener('change',()=>{
    if(!$('#ownedCardConsent')?.checked)stopOwnedCardRuntime({message:'已撤销本片许可 · 保持原片',clearConsent:true,restorePendingPrecision:true});
    else if(!currentOwnedCardSource())stopOwnedCardRuntime({message:'当前线路不支持，仅本机已索引可编辑原片',clearConsent:true});
    else ownedCardUiStatus('idle','已确认本片许可 · 等待启动');
    syncOwnedCardRuntimeUi();
  });
  $('#btnOwnedCardScan')?.addEventListener('click',async()=>{
    if(!currentOwnedCardSource()||!$('#ownedCardConsent')?.checked)return;
    await ownedCardRuntime.start();syncOwnedCardRuntimeUi();
  });
  $('#btnOwnedCardKeepOriginal')?.addEventListener('click',async()=>{
    if($('#ownedCardConsent'))$('#ownedCardConsent').checked=false;
    await ownedCardRuntime.keepOriginal();syncOwnedCardRuntimeUi();
  });
  videoEl.addEventListener('seeking',()=>{
    const was=ownedCardRuntime?.active;ownedCardRuntime?.onMainSeeking();
    if(was&&!ownedCardRuntime.active&&$('#ownedCardConsent'))$('#ownedCardConsent').checked=false;
    syncOwnedCardRuntimeUi();
  });
  for(const name of ['loadeddata','playing','pause','emptied','seeked','canplay'])videoEl.addEventListener(name,syncOwnedCardRuntimeUi);
  const stopOwnedCardForBackground=()=>{if(ownedCardRuntime?.active)stopOwnedCardRuntime({message:'退到后台 · 已停止自动跳过，原片可恢复',restorePendingPrecision:true,preservePendingRecovery:true});};
  document.addEventListener('visibilitychange',()=>{if(document.hidden)stopOwnedCardForBackground();});
  window.addEventListener('pagehide',stopOwnedCardForBackground);
  syncOwnedCardRuntimeUi();
}

// Explicit, per-load raw compatibility. This state grants NO card/mask consent.
function currentPurifyCompatLease(){
  const l=state.player._purifyCompatLease;if(!l)return null;
  return compatibilityLeaseCurrent(l,{generation:state.player.streamLoadId,key:getSelectedStreamKey(),open:state.player.open})?l:null;
}
function currentPurifyCompatSource(){
  const pending=state.player._purifyCompatLease;const stream=currentActiveSource()?.stream||(pending?.pending&&pending.key===getSelectedStreamKey()?getActiveEpisodeStreams()[state.player.streamIdx]:null), path=state.player.detail?.item?.local_path,id=episodeProgressKey()?.media_id,key=getSelectedStreamKey();
  const drive=typeof path==='string'&&/^[A-Za-z]:[\\/]/.test(path);
  const raw=exactLocalCompatToken(stream?._resolvedRawProxyUrl||stream?.raw_proxy_url||'',location.origin);
  return state.player.open&&drive&&id&&key&&stream?.source_kind==='local'&&stream.url===path&&raw?{generation:state.player.streamLoadId,key,mediaId:id,token:raw}:null;
}
function samePurifyCompatSource(scope){
  const c=currentPurifyCompatSource();
  return Boolean(c&&scope&&c.generation===scope.generation&&c.key===scope.key&&c.mediaId===scope.mediaId&&c.token===scope.token&&currentPlayback(scope.generation));
}
function compatTokenOf(value){return exactLocalCompatToken(value,location.origin);}
function compatReadable(video){
  try{const c=document.createElement('canvas');c.width=2;c.height=2;const ctx=c.getContext('2d',{willReadFrequently:true});ctx.drawImage(video,0,0,2,2);return ctx.getImageData(0,0,2,2).data.length===16;}catch{return false;}
}
function compatNativeEligibility(scope=currentPurifyCompatSource(),n=mpvRemote.getState()){
  return nativeCompatReason({native:n,enh:state.player.enhancement,source:scope,fit:getVideoFitMode(),softwareBrightness:clampPlayerBrightness(state.player.brightnessPct),subtitleActive:!!subtitleCtrl.getState()?.enabled,manualAudio:state.player.selectedAudioIdx!=null,windows:isWindowsDesktop()&&!isTouchPlayerShell()});
}
const PURIFY_COMPAT_REASONS=Object.freeze({
 compat_browser_only:'当前浏览器已可使用受支持的净化；原生切换仅限 Windows 桌面',
 compat_local_source_required:'仅限当前已索引本地原片；其他来源保留现有播放',
 compat_native_unconfirmed:'请正常播放，等待当前原生原片、时钟与比例回读；暂停时不改变播放状态',
 compat_disable_enhancement:'先关闭超分、补帧、HDR、LUT、黑边及其他净化；不会自动关闭原生功能',
 compat_tracks_unverified:'当前音轨或字幕无法确认无损切换；保留原生',
 compat_brightness_neutral:'先手动确认原生亮度0与软件亮度100%，不换算两种亮度',
 compat_signal_unverified:'仅支持已回读的 8 位 BT.709 SDR H.264 原片（≤640×360 / 30fps，单 AAC 或无音轨，无字幕）',
});
function syncPurifyCompatRouteUi(){
 const start=$('#btnPurifyCompatOriginal'),back=$('#btnPurifyReturnNative'),status=$('#purifyCompatRouteStatus');
 if(!start||!back||!status)return;
 const op=state.player._purifyCompatBusy,lease=currentPurifyCompatLease(),native=isEmbeddedNativeActive(),reason=compatNativeEligibility();
 start.disabled=!!op||!!lease||!native||!!reason;
 back.disabled=!!op||!lease||lease.pending||native||!samePurifyCompatSource(lease)||!canUseEmbeddedNativeMpv();
 let message=op?'正在核验同一原片；未确认前不显示净化已启用':lease&&!lease.pending&&!native?'兼容原画（同一窗口）；自动净化须重新确认授权，恢复原生会撤销净化权限':native?(reason?PURIFY_COMPAT_REASONS[reason]||'保留当前原生原画':'原生不支持已知动态逐像素净化。可显式预检同窗兼容原画，原生增强不会被静默替代'):'当前非原生播放；不需要切换';
 if(state.player._purifyCompatMessage)message=state.player._purifyCompatMessage;
 if(status.textContent!==message)status.textContent=message;
}
function refreshPurifyCompatStatus(message=''){
 state.player._purifyCompatMessage=message;syncPurifyCompatRouteUi();
}
async function verifyPurifyCompatLocal(scope,nativeSession=null){
 if(!samePurifyCompatSource(scope))return false;
 try{const r=await apiPost('/api/purify/local-compat/verify',{stream_url:scope.token,media_id:scope.mediaId,native_session_id:nativeSession},{timeoutMs:4000,retries:0,signal:playbackSession.controller.signal});return !!(r?.ok&&r.media_id===scope.mediaId&&samePurifyCompatSource(scope));}catch{return false;}
}
function revokePurifyCompatOperations(){
 resetSingleOperationConsent(document);
 if(typeof stopOwnedCardRuntime==='function')stopOwnedCardRuntime({message:'播放通道已变化，保留原片并撤销授权',clearConsent:true});
 if(typeof clearOwnedDynamicMaskPreview==='function')clearOwnedDynamicMaskPreview('播放通道已变化，保留原片并撤销授权');
 webgl.clearKnownOwnedOverlay?.();
 for(const id of ['purifyKnownOwnedConsent','purifyHlsAuthorizedCurrent','purifyOwnedMaskConsent']){const x=$('#'+id);if(x)x.checked=false;}
}
async function waitPurifyCompatFrame(scope,expected,maxMs=12000){
 const end=performance.now()+maxMs;
 while(performance.now()<end&&samePurifyCompatSource(scope)&&!videoEl?.error){
  if(!isEmbeddedNativeActive()&&!isWebCodecsActive()&&state.player.activeDecodeBackend==='browser_native'&&!playbackSession.adTimeline&&
     rawBrowserFrameReady(videoEl,expected,{tokenOf:compatTokenOf,drawReadable:compatReadable}))return true;
  await new Promise(r=>setTimeout(r,80));
 }
 return false;
}
function applyCompatOriginalAudio(snapshot){
 videoEl.muted=snapshot.muted;videoEl.volume=snapshot.volume/100;videoEl.playbackRate=snapshot.speed;
}
async function beginPurifyCompatOriginal(){
 if(state.player._purifyCompatBusy||currentPurifyCompatLease()||!isEmbeddedNativeActive())return false;
 const scope=currentPurifyCompatSource(),n=mpvRemote.getState(),reason=compatNativeEligibility(scope,n);
 if(reason){refreshPurifyCompatStatus(PURIFY_COMPAT_REASONS[reason]||'保留原生原画');return false;}
 const op={scope,session:n.session.session_id,fit:getVideoFitMode(),start:performance.now(),position:n.confirmedTimePos,speed:n.speed};state.player._purifyCompatBusy=op;
 const current=()=>{const now=mpvRemote.getState();const elapsed=(performance.now()-op.start)/1000;return state.player._purifyCompatBusy===op&&samePurifyCompatSource(scope)&&isEmbeddedNativeActive()&&mpvRemote.session?.session_id===op.session&&getVideoFitMode()===op.fit&&!compatNativeEligibility(scope,now)&&now.speed===op.speed&&now.confirmedTimePos>=op.position-.3&&now.confirmedTimePos<=op.position+elapsed*op.speed+1.5;};
 let lease=null;
 try{
  refreshPurifyCompatStatus('先核验当前原生原片，原生播放保持不动');
  if(!await verifyPurifyCompatLocal(scope,op.session)||!current()){refreshPurifyCompatStatus('当前本地原片权限已变化；保留原生');return false;}
  const expected={token:scope.token,width:n.videoW,height:n.videoH,duration:n.duration,position:n.confirmedTimePos,audioTracks:n.runtime.purify_compat_audio_tracks};
  if(!await preflightRawBrowserFrame({expected,current,tokenOf:compatTokenOf,createVideo:()=>document.createElement('video'),drawReadable:compatReadable})||!current()){
    refreshPurifyCompatStatus('浏览器原片实际解码/位置/音轨未确认；原生未切换');return false;
  }
  if(!await verifyPurifyCompatLocal(scope,op.session)||!current()){refreshPurifyCompatStatus('片源或原生会话已变化；原生未切换');return false;}
  const latest=mpvRemote.getState(),route=state.player.activeDecodeBackend;
  if(!['mpv_d3d11','mpv_sw','mpv_vulkan'].includes(route)||!current())return false;
  const snap={position:latest.confirmedTimePos,duration:latest.duration,paused:latest.paused,speed:latest.speed,volume:latest.volume,muted:latest.muted,fit:op.fit,route,width:latest.videoW,height:latest.videoH};
  const transition={from:scope,session:op.session,snap};
  state.player._purifyCompatPending=transition;
  await loadActiveStream(snap.position,{manualLine:true,forceRaw:true,forcedEngine:'browser_native',savedDur:snap.duration,autoplay:false,purifyCompatTransition:transition});
  lease=currentPurifyCompatLease();
  if(!lease||lease.transition!==transition||!samePurifyCompatSource(lease)){refreshPurifyCompatStatus('片源已变化，兼容授权未继承');return false;}
  applyCompatOriginalAudio(snap);
  if(!await waitPurifyCompatFrame(lease,{...expected,position:snap.position})||!await verifyPurifyCompatLocal(lease)){
    refreshPurifyCompatStatus('兼容原画未确认，正在恢复同一原片原生通道');
    await returnPurifyNativeOriginal({failedLease:lease,keepBusy:op});return false;
  }
  lease.pending=false;applyCompatOriginalAudio(snap);
  if(!snap.paused){try{await videoEl.play();}catch{refreshPurifyCompatStatus('兼容原画已读回，但自动续播未确认，请按播放');return false;}}
  if(!samePurifyCompatSource(lease))return false;
  refreshPurifyCompatStatus('兼容原画已读回，同一原片与时钟；自动净化请重新确认授权');
  syncDecodeRouteUi();return true;
 }catch{
  if(lease&&samePurifyCompatSource(lease))await returnPurifyNativeOriginal({failedLease:lease,keepBusy:op}).catch(()=>{});
  else refreshPurifyCompatStatus('兼容预检未通过，未确认切换');
  return false;
 }finally{if(state.player._purifyCompatBusy===op)state.player._purifyCompatBusy=null;syncPurifyCompatRouteUi();}
}
async function returnPurifyNativeOriginal({failedLease=null,keepBusy=null}={}){
 const lease=currentPurifyCompatLease();
 if(!lease||!samePurifyCompatSource(lease)||lease!== (failedLease||lease)||isEmbeddedNativeActive()||(!keepBusy&&state.player._purifyCompatBusy)||!canUseEmbeddedNativeMpv())return false;
 const op=keepBusy||{lease};state.player._purifyCompatBusy=op;
 try{
  if(!await verifyPurifyCompatLocal(lease)||!samePurifyCompatSource(lease))return false;
  if(!failedLease&&(state.player.activeDecodeBackend!=='browser_native'||isWebCodecsActive()||playbackSession.adTimeline||compatTokenOf(videoEl?.currentSrc)!==lease.token||videoEl.readyState<2||videoEl.seeking||videoEl.videoWidth!==lease.snap.width||videoEl.videoHeight!==lease.snap.height||!Number.isFinite(videoEl.currentTime)||!compatReadable(videoEl))){
    refreshPurifyCompatStatus('当前兼容原片实际帧/时钟未确认，暂不启动原生');return false;
  }
  const enh=state.player.enhancement;
  if(!failedLease&&(isActivePlaybackPaused()||clampPlayerBrightness(state.player.brightnessPct)!==100||getVideoFitMode()!==lease.snap.fit||enh.super_res!=='off'||enh.interp!=='off'||enh.hdr_mode!=='auto_passthrough'||enh.lut!=='none'||enh.deband||enh.split_compare_ratio!=null||enh.purify?.clean_letterbox_ads!==false||enh.purify?.watermark_mode!=='off'||(enh.purify?.fallback_rois?.length||0)>0||subtitleCtrl.getState()?.enabled||state.player.selectedAudioIdx!=null)){
    refreshPurifyCompatStatus('先播放并恢复原画亮度、比例、轨道及关闭增强；不静默改变暂停或设置');return false;
  }
  revokePurifyCompatOperations();
  const snap=failedLease?lease.snap:{...lease.snap,position:Number(videoEl.currentTime),paused:isActivePlaybackPaused(),duration:Number(videoEl.duration),volume:videoEl.volume*100,muted:videoEl.muted,speed:videoEl.playbackRate};
  if(!Number.isFinite(snap.position)||snap.position<0||!samePurifyCompatSource(lease))return false;
  applyCompatOriginalAudio(snap);
  const hw={mpv_sw:'sw',mpv_vulkan:'vulkan',mpv_d3d11:'d3d11'}[lease.snap.route];
  const ok=await launchNativeGpuPlayback({hwdecOverride:hw,startSecOverride:snap.position,streamUrlOverride:lease.token,silent:true,purifyCompatReturn:lease});
  if(!ok){
    lease.pending=false;if(!snap.paused&&samePurifyCompatSource(lease))videoEl.play().catch(()=>{});
    refreshPurifyCompatStatus('原生启动未确认；保留兼容原画，净化权限已撤销');return false;
  }
  const end=performance.now()+10000;
  while(performance.now()<end&&samePurifyCompatSource(lease)&&isEmbeddedNativeActive()){
    const n=mpvRemote.getState();
    if(n.timePosConfirmed&&n.voConfigured&&n.videoW===snap.width&&n.videoH===snap.height&&n.runtime?.purify_compat_source_verified===true&&Math.abs(n.confirmedTimePos-snap.position)<(snap.paused?1:5)&&n.effectiveAspectMode===snap.fit&&n.effectiveNativeBrightnessOffset===0&&n.paused===false&&n.muted===snap.muted&&Math.abs(n.volume-snap.volume)<1&&Math.abs(n.speed-snap.speed)<.01&&n.session?.session_id&&await verifyPurifyCompatLocal(lease,n.session.session_id)){
      if(!samePurifyCompatSource(lease))return false;state.player._purifyCompatLease=null;state.player.activeDecodeBackend=lease.snap.route;refreshPurifyCompatStatus('同窗原生原画已回读，净化授权已撤销');syncDecodeRouteUi();return true;
    }
    await new Promise(r=>setTimeout(r,120));
  }
  refreshPurifyCompatStatus('原生启动已请求但实际回读未满足；不显示恢复成功');return false;
 }finally{if(!keepBusy&&state.player._purifyCompatBusy===op)state.player._purifyCompatBusy=null;syncPurifyCompatRouteUi();}
}

function getActivePlaybackTime() {
  if (isEmbeddedNativeActive()) {
    const native = mpvRemote.getState();
    return native.timePosConfirmed ? Math.max(0, Number(native.confirmedTimePos) || 0) : playbackSession.positionSec;
  }
  if (isWebCodecsActive()) return Number(webcodecsPlayer.getTelemetry().currentTime || 0);
  if (playbackSession.phase === 'resolving' || playbackSession.phase === 'recovering') return playbackSession.positionSec;
  return playbackSession.fromLocalTime(Number(videoEl?.currentTime));
}

function getActivePlaybackDuration() {
  if (isEmbeddedNativeActive()) return mpvRemote.duration || videoEl?.duration || 0;
  if (isWebCodecsActive()) return Number(webcodecsPlayer.getTelemetry().duration || 0) || videoEl?.duration || 0;
  return playbackSession.fromLocalDuration(Number(videoEl?.duration));
}

function seekActivePlayback(sec,ownedCardInternalToken=null) {
  const target = Math.max(0, Number(sec) || 0);
  ownedCardRuntime?.onExternalSeekIntent(ownedCardInternalToken,target);
  if (progressSession?.completed || progressSession?.suppressed) beginEpisodeProgress(true);
  if (isEmbeddedNativeActive()) return mpvRemote.seekAbsolute(target);
  if (isWebCodecsActive()) return webcodecsPlayer.seek(target);
  const local = playbackSession.toLocalTime(target);
  if (playbackSession.mode === 'remux' || playbackSession.mode === 'transcode') {
    const ranges = videoEl?.seekable;
    let canSeek = local > 0 && target >= playbackSession.originSec;
    if (canSeek) {
      canSeek = false;
      for (let i = 0; i < (ranges?.length || 0); ++i) {
        if (local >= ranges.start(i) && local <= ranges.end(i)) { canSeek = true; break; }
      }
    }
    if (!canSeek) return loadActiveStream(target, { manualLine: true, forcedEngine: state.player.activeDecodeBackend,
      savedDur: getActivePlaybackDuration(), autoplay: !videoEl.paused });
  }
  videoEl.currentTime = local;
  return Promise.resolve(true);
}

function isActivePlaybackPaused() {
  if (isEmbeddedNativeActive()) return Boolean(mpvRemote.paused);
  if (isWebCodecsActive()) return !webcodecsPlayer._playing;
  return Boolean(videoEl?.paused);
}

// One ephemeral, exact registered local source; never persists file, proof, or consent.
let ownedDynamicScope=null,ownedDynamicState={status:'idle',message:'未启用；缺少可验证清洁参考时保持原画'};
function ownedDynamicAuthority(){
  const path=state.player.detail?.item?.local_path, st=currentActiveSource()?.stream;
  const drive=typeof path==='string'&&/^[A-Za-z]:/.test(path)&&[47,92].includes(path.charCodeAt(2));
  const unix=typeof path==='string'&&path.charCodeAt(0)===47&&path.charCodeAt(1)!==47&&!path.startsWith('/api/');
  return (drive||unix)&&st?.source_kind==='local'&&st.url===path?{path,key:getSelectedStreamKey()}:null;
}
function ownedDynamicCapability(){
  const p=state.player.enhancement?.purify||{},e=state.player.enhancement||{},a=ownedDynamicAuthority(),v=videoEl;
  if(document.hidden||!state.player.open||state.player.isLoadingSource||!a||!v?.currentSrc)return {ok:false,reason:'仅当前合法本地片源可校验'};
  try{
    const actual=new URL(v.currentSrc,location.href),active=new URL(state.player.activeStreamUrl||'',location.href);
    if(actual.search||actual.hash||actual.username||actual.password||actual.origin!==location.origin||actual.href!==active.href||actual.pathname!==activeStreamProxyTokenPrefix||
       !/^\/api\/media\/[a-f0-9]{64}$/.test(actual.pathname))return {ok:false,reason:'当前播放未确认绑定本地索引原始线路'};
  }catch{return {ok:false,reason:'当前线路未确认'};}
  if(isEmbeddedNativeActive()||shouldAutoUseEmbeddedNative()||isWebCodecsActive()||!webgl.active||webgl.zeroCopyForced)return {ok:false,reason:'当前引擎不支持此预览；请保留原画或显式切换兼容预览'};
  if(state.player.hls||state.player.activeDecodeBackend!=='browser_native'||playbackSession.mode!=='source'||playbackSession.originSec!==0||playbackSession.adTimeline||v.readyState<2||/\.(?:m3u8?|mpd|pls)$/i.test(a.path))return {ok:false,reason:'仅允许已解码的直接本地原始视频；不校验播放列表、编辑或转码来源'};
  const touch=isTouchPlayerShell(),rollingSupported=!touch&&typeof Worker==='function',maxDuration=rollingSupported?OWNED_ROLLING_LIMITS.maxDuration:OWNED_MASK_LIMITS.maxDuration;
  if(typeof v.requestVideoFrameCallback!=='function'||!v.videoWidth||!v.videoHeight||v.videoWidth>640||v.videoHeight>360||(touch&&v.videoWidth*v.videoHeight>320*180)||!Number.isFinite(v.duration)||v.duration<=0||v.duration>maxDuration)return {ok:false,reason:touch?'需已解码、不超过320×180且6秒的本地短片':'需已解码、不超过640×360且'+maxDuration+'秒的本地视频'};

  if((p.watermark_mode||'off')!=='off'||(p.fallback_rois?.length||0)>0||e.super_res!=='off'||e.interp!=='off'||e.lut!=='none'||e.hdr_mode!=='auto_passthrough'||e.deband||e.split_compare_ratio!=null)return {ok:false,reason:'为保护画面，请先关闭其它画质/净化处理与对比模式'};
  return {ok:true,authority:a,rolling:rollingSupported&&v.duration>2.05};
}
function getOwnedDynamicMaskPreviewState(){
  const cap=ownedDynamicCapability();
  if(ownedDynamicState.status==='armed'&&(!ownedDynamicScope?.current()||!webgl.getKnownOwnedOverlay?.()?.proof)){
    return {status:'idle',available:cap.ok,message:'当前校验已失效；保留原画，须重新授权'};
  }
  return {...ownedDynamicState,available:cap.ok,unavailableReason:cap.ok?'':cap.reason};
}
function syncOwnedDynamicMaskControls(){
  const st=getOwnedDynamicMaskPreviewState(),start=$('#btnOwnedMaskStart'),off=$('#btnOwnedMaskOriginal'),consent=$('#purifyOwnedMaskConsent'),reference=$('#purifyOwnedMaskReference'),label=$('#purifyOwnedMaskStatus');
  if(start){start.disabled=!st.available||st.status==='calibrating'||consent?.checked!==true||!reference?.files?.[0];start.title=st.available?'':st.unavailableReason||st.message;}
  if(off)off.disabled=st.status!=='armed'&&st.status!=='calibrating';
  if(label){label.textContent=st.message;label.dataset.state=st.status;}
}
function publishOwnedDynamic(next){
  ownedDynamicState=next;
  const el=$('#purifyOwnedMaskStatus');if(el)el.textContent=next.message;
  syncOwnedDynamicMaskControls();
  queueMicrotask(()=>{if(state.player.open)refreshMobilePlayerUi()});
}
function clearOwnedDynamicMaskPreview(message='已关闭自动像素校验；保持原画'){
  const old=ownedDynamicScope;ownedDynamicScope=null;old?.controller.abort();
  if(old?.url)URL.revokeObjectURL(old.url);
  if(webgl.getKnownOwnedOverlay?.()?.proof)webgl.clearKnownOwnedOverlay();
  publishOwnedDynamic({status:'idle',message});
}
function resetOwnedDynamicMaskPreview(){
  clearOwnedDynamicMaskPreview('新线路需重新授权与配对校验；保持原画');
  const consent=$('#purifyOwnedMaskConsent'),file=$('#purifyOwnedMaskReference');
  if(consent)consent.checked=false;if(file)file.value='';syncOwnedDynamicMaskControls();
}
function ownedDynamicReferenceHeader(bytes){
  if(!(bytes instanceof Uint8Array)||bytes.length<12)return false;
  const ftyp=bytes[4]===102&&bytes[5]===116&&bytes[6]===121&&bytes[7]===112;
  const ebml=bytes[0]===26&&bytes[1]===69&&bytes[2]===223&&bytes[3]===163;
  return ftyp||ebml;
}
async function startOwnedDynamicMaskPreview(file,color,authorized){
  clearOwnedDynamicMaskPreview();
  const cap=ownedDynamicCapability();
  if(authorized!==true||!cap.ok||!(file instanceof Blob)||typeof file.size!=='number'||file.size<=0||file.size>OWNED_MASK_LIMITS.maxFileBytes||!/^#[0-9a-f]{6}$/i.test(String(color||''))){
    const message=authorized!==true?'需本次明确确认自有观察片和对应清洁参考':!cap.ok?cap.reason:'清洁参考文件或已知叠层颜色不合法（文件≤64MiB）';
    publishOwnedDynamic({status:'error',message:message+'；保持原画'});return false;
  }
  // Remove any independently requested rectangle, never alter persistent settings.
  webgl.clearKnownOwnedOverlay();
  const generation=state.player.streamLoadId,source=videoEl.currentSrc,identity=cap.authority;
  const vw=videoEl.videoWidth,vh=videoEl.videoHeight,controller=new AbortController();
  let url='';
  const s={generation,source,identity,controller,url,current:()=>{
    const now=ownedDynamicCapability();
    return ownedDynamicScope===s&&!controller.signal.aborted&&currentPlayback(generation)&&now.ok&&
      now.authority.path===identity.path&&now.authority.key===identity.key&&videoEl.currentSrc===source&&videoEl.videoWidth===vw&&videoEl.videoHeight===vh;
  }};
  ownedDynamicScope=s;
  publishOwnedDynamic({status:'calibrating',message:'正在解码自有观察片和清洁参考，自动验证最小像素区域；未校验帧始终保留原画'});
  try{
    const signature=new Uint8Array(await file.slice(0,64).arrayBuffer());
    if(!s.current())throw Error('当前片源已改变');
    if(!ownedDynamicReferenceHeader(signature))throw Error('仅支持本地MP4/MOV或WebM容器参考；拒绝播放列表及未知文件');
    url=URL.createObjectURL(file);s.url=url;
    const rgb=[1,3,5].map(i=>parseInt(color.slice(i,i+2),16)/255);
    let proof;
    if(cap.rolling){
      proof=await collectOwnedRollingMaskProof(source,url,rgb,{signal:controller.signal,isCurrent:s.current,onProgress:progress=>{
        if(s.current())publishOwnedDynamic({status:'calibrating',message:'正在独立窗口校验：已配对 '+progress.pairedFrames+' 帧，候选证据帧 '+progress.verifiedFrames+'；未完成仍保留原画'});
      }});
    }else{
      const observed=await collectOwnedDynamicFrames(source,{signal:controller.signal});
      if(!s.current())throw Error('当前片源已改变');
      const clean=await collectOwnedDynamicFrames(url,{signal:controller.signal});
      if(!s.current())throw Error('当前片源已改变');
      proof=buildOwnedDynamicMaskProof(pairOwnedDynamicFrames(observed,clean),vw,vh,rgb);
    }
    if(!s.current())throw Error('当前片源已改变');
    if(!webgl.setKnownOwnedMask({authorized:true,source,proof,isCurrent:s.current}))throw Error('渲染器未接纳校验区域');
    webgl.start();if(!webgl.running)throw Error('当前WebGL未启动');
    // Reference and full decoded source stacks are not retained by the renderer.
    URL.revokeObjectURL(s.url);s.url='';
    publishOwnedDynamic({status:'armed',message:proof.kind==='owned-rolling-v1'?'独立窗口已校验 '+proof.frames.length+'/'+Math.max(...proof.sourceFrames)+' 实际源帧尝试（配对 '+proof.pairedFrames+' 帧），最大候选目标像素 '+proof.verifiedPixels+'；仅同源、同PTS及颜色证据匹配时预览，未校验帧原画':'已校验 '+proof.verifiedPixels+' 个候选目标像素；仅同源且实际帧时间、颜色证据都匹配时预览，其他帧保留原画',verifiedPixels:proof.verifiedPixels,pairedFrames:proof.pairedFrames,verifiedFrames:proof.frames.length,coverageStart:proof.coverageStart,coverageEnd:proof.coverageEnd,sourceFrames:proof.sourceFrames||null,sourceStats:proof.sourceStats||null,proofBytes:proof.proofBytes||0,peakRawBytes:proof.peakRawBytes||0,windowCount:proof.windowCount||1,rejectedWindows:proof.rejectedWindows||0});

    return true;
  }catch(error){
    if(ownedDynamicScope===s){clearOwnedDynamicMaskPreview();publishOwnedDynamic({status:'error',message:String(error?.message||error)+'；保持原画'});}return false;
  }finally{if(s.url){URL.revokeObjectURL(s.url);s.url='';}}
}

function pushConfigToWebgl(enh = state.player.enhancement) {
  if (!enh) return;
  const pur = enh.purify || {};
  const rawWm = pur.watermark_mode;
  // Keep physical inverse distinct from automatic OCR/harmonic watermark erasure.
  const mappedPurify = {
    ...pur,
    watermark_mode:
      rawWm === 'alpha_deblend'
        ? 'alpha_deblend'
        : rawWm === 'auto_temporal' || rawWm === 'auto_ai_inpaint'
          ? 'auto_temporal'
          : 'off',
  };
  // When RTX HDR is requested without embedded native mpv, run WebGL2 inverse-HDR fallback instead of silent bypass.
  const effectiveHdrMode =
    enh.hdr_mode === 'rtx_video_hdr' && isWindowsDesktop() && !canUseEmbeddedNativeMpv()
      ? 'placebo_inverse_hdr'
      : enh.hdr_mode;
  webgl.setConfig({ ...enh, hdr_mode: effectiveHdrMode, purify: mappedPurify });
}

function shouldAutoUseEmbeddedNative(_enh = state.player.enhancement) {
  if(currentPurifyCompatLease())return false;
  // On Windows Desktop with embedded Win32 HWND + mpv GPU-Next ready, ALWAYS launch and stay in
  // embedded mpv_d3d11 from frame 0 (including letterbox purify & static alpha deblend) via IPC hot-update.
  if (!isWindowsDesktop() || isTouchPlayerShell()) return false;
  if (!canUseEmbeddedNativeMpv() || nativeRecoveryBlockedForCurrentSource()) return false;
  return true;
}

function buildNativeAlphaPurifyPayload(enh = state.player.enhancement) {
  // Native alpha shader accepts one uniform rectangle; keep schema aligned with Rust AlphaPurifyParams
  // (`roi`, `w_rgb`), while keeping public uniform native alpha disabled until spatial proof passes.
  return {
    enabled: false,
    roi: [0, 0, 1, 1],
    alpha: 0,
    w_rgb: [0, 0, 0],
    feather: 2,
    protect_bottom_subs: enh?.purify?.protect_bottom_subtitles !== false,
  };
}

function shouldArmNativeErase(enh = state.player.enhancement) {
  const pur = enh?.purify || {};
  const wm = normalizeWatermarkMode(pur.watermark_mode);
  const rois = Array.isArray(pur.fallback_rois) ? pur.fallback_rois : [];
  return wm !== 'off' || rois.length > 0;
}

function buildNativeEraseBoxesPayload(enh = state.player.enhancement) {
  const pur = enh?.purify || {};
  const wm = normalizeWatermarkMode(pur.watermark_mode);
  const boxes = [];
  // 1. Live OCR-detected watermark boxes (padded slightly to cover glowing text edges cleanly)
  if (wm !== 'off' && Array.isArray(state.player.purifyLiveNativeBoxes)) {
    for (const b of state.player.purifyLiveNativeBoxes) {
      if (!b || boxes.length >= 4) break;
      const x0 = Math.max(0, Number(b.x0) - 0.008);
      const y0 = Math.max(0, Number(b.y0) - 0.008);
      const x1 = Math.min(1, Number(b.x1) + 0.008);
      const y1 = Math.min(1, Number(b.y1) + 0.008);
      if (x1 > x0 + 0.004 && y1 > y0 + 0.004) {
        boxes.push([x0, y0, x1, y1]);
      }
    }
  }
  // 2. Manual user drag-to-select ROI boxes (always active immediately on native mpv!)
  const rois = Array.isArray(pur.fallback_rois) ? pur.fallback_rois : [];
  for (const r of rois) {
    if (!r || boxes.length >= 4) break;
    const x0 = Math.max(0, Math.min(1, Number(r.x) || 0));
    const y0 = Math.max(0, Math.min(1, Number(r.y) || 0));
    const x1 = Math.max(0, Math.min(1, x0 + (Number(r.w) || 0)));
    const y1 = Math.max(0, Math.min(1, y0 + (Number(r.h) || 0)));
    if (x1 > x0 + 0.004 && y1 > y0 + 0.004) {
      boxes.push([x0, y0, x1, y1]);
    }
  }
  return boxes;
}

function getNativeLetterboxPayload(enh = state.player.enhancement) {
  if (enh?.purify?.clean_letterbox_ads === false) {
    return { letterbox_top: 0, letterbox_bottom: 0 };
  }
  const top = Number(state.player.purifyNativeLbTop) || 0;
  const bot = Number(state.player.purifyNativeLbBot) || 0;
  return { letterbox_top: top, letterbox_bottom: bot };
}

function pushNativePurifyLiveState({ force = false } = {}) {
  if (!state.player.open || !isEmbeddedNativeActive()) return;
  const enh = state.player.enhancement;
  const eraseEnabled = shouldArmNativeErase(enh);
  const eraseBoxes = buildNativeEraseBoxesPayload(enh);
  const lb = getNativeLetterboxPayload(enh);
  const sig = `${eraseEnabled ? 1 : 0}|${lb.letterbox_top.toFixed(4)},${lb.letterbox_bottom.toFixed(4)}|${eraseBoxes.map((b) => b.map((v) => v.toFixed(3)).join(',')).join(';')}`;
  if (!force && sig === state.player._lastNativePurifySig) return;
  state.player._lastNativePurifySig = sig;
  mpvRemote
    .hotUpdate({
      clean_letterbox: enh.purify?.clean_letterbox_ads !== false,
      letterbox_top: lb.letterbox_top,
      letterbox_bottom: lb.letterbox_bottom,
      erase_enabled: eraseEnabled,
      erase_boxes: eraseBoxes,
    })
    .catch(() => {});
}

function normalizeVideoFitMode(mode) {
  return ['contain', 'cover', 'fill'].includes(mode) ? mode : 'contain';
}
function getVideoFitMode() {
  return normalizeVideoFitMode(state.player.videoFitMode);
}
function fitViewport(w, h, vw, vh, mode) {
  if (!(w>0 && h>0 && vw>0 && vh>0) || mode === 'fill') return {x:0,y:0,w,h};
  const scale = mode === 'cover' ? Math.max(w/vw,h/vh) : Math.min(w/vw,h/vh);
  const outW=vw*scale,outH=vh*scale;
  return {x:(w-outW)/2,y:(h-outH)/2,w:outW,h:outH};
}
function syncVideoFitUi() {
  const mode=getVideoFitMode();
  $$('#videoFitRow [data-player-fit]').forEach(btn=>{
    const selected=btn.dataset.playerFit===mode;
    btn.classList.toggle('active',selected);
    btn.setAttribute('aria-pressed',String(selected));
  });
  const status=$('#videoFitStatus');
  if(status){
    let text='';
    if(state.player.open&&isEmbeddedNativeActive()){
      const native=mpvRemote.getState();
      if(native.aspectPending)text='等待原生确认';
      else if(native.effectiveAspectMode!==mode)text=native.effectiveAspectMode?'当前原生未应用所选比例':'原生比例尚未确认';
    }else if(state.player.open&&webgl.active&&webgl.needsWebGL()&&!isWebCodecsActive()){
      const actual=webgl.getTelemetry()?.effectiveAspectMode;
      if(actual!==mode)text='等待画面比例确认';
    }
    status.textContent=text;
    status.classList.toggle('hidden',!text);
  }
}
function applyVideoFitToRenderers() {
  const mode=getVideoFitMode();
  const stage=$('#playerStage');if(stage)stage.dataset.videoFit=mode;
  if(videoEl)videoEl.style.objectFit=mode;
  if(webcodecsCanvas)webcodecsCanvas.style.objectFit=mode;
  // A WebGL canvas already fills the stage; cropping belongs to its shader
  // viewport rather than another CSS stretch.
  if(webglCanvas)webglCanvas.style.objectFit='';
  webgl.setAspectMode?.(mode);
  const root=state.player.pipWin?.document?.getElementById('pipRoot');
  if(root){
    root.classList.toggle('fit-cover',mode==='cover');
    root.classList.toggle('fit-fill',mode==='fill');
    const button=root.ownerDocument.getElementById('pipFitBtn');
    if(button){button.textContent={contain:'适应',cover:'填充',fill:'铺满'}[mode];button.classList.toggle('active',mode!=='contain');}
  }
  syncVideoFitUi();
}
async function setVideoFitMode(mode) {
  if (!['contain','cover','fill'].includes(mode)) return false;
  state.player.videoFitMode=mode;
  saveUiPrefs({videoFitMode:mode});
  applyVideoFitToRenderers();
  if (webgl.active && webgl.needsWebGL() && !isEmbeddedNativeActive()) {
    webgl.dirty = true;
    webgl.start();
  }
  const generation=state.player.streamLoadId;
  const labels = { contain: '适应（等比完整）', cover: '填充（等比裁切）', fill: '铺满（拉伸满屏）' };
  const specs = getConfirmedMediaSpecs();
  const rect = $('#playerStage')?.getBoundingClientRect();
  const sameAspect = specs.width > 0 && specs.height > 0 && rect?.width > 0 && rect?.height > 0
    && Math.abs((specs.width / specs.height) - (rect.width / rect.height)) < 0.035;
  if(isEmbeddedNativeActive()){
    const result=await mpvRemote.setAspectMode(mode);
    if(!currentPlayback(generation)||getVideoFitMode()!==mode)return false;
    syncVideoFitUi();
    if(!result?.ok) showToast('原生比例未确认，已保留所选设置用于兼容引擎');
    else showGestureToast(sameAspect && mode !== 'contain' ? `画面比例：${labels[mode]}（当前片源与窗口同比例）` : `画面比例：${labels[mode]}`, 1800);
  } else {
    showGestureToast(sameAspect && mode !== 'contain' ? `画面比例：${labels[mode]}（当前片源与窗口同比例）` : `画面比例：${labels[mode]}`, 1800);
  }
  refreshMobilePlayerUi();
  if(state.player.roiDrawActive)renderRoiBoxes();
  return true;
}
function getActiveVideoViewportCssRect() {
  if (!isEmbeddedNativeActive()) {
    if (webgl.active && webgl.needsWebGL() && !isWebCodecsActive()) return webgl.getVideoViewportCssRect();
    const ref=$('#playerStage')?.getBoundingClientRect?.()||{width:1,height:1};
    const mode=getVideoFitMode();
    const vw=isWebCodecsActive()?webcodecsCanvas.width:videoEl.videoWidth;
    const vh=isWebCodecsActive()?webcodecsCanvas.height:videoEl.videoHeight;
    return fitViewport(ref.width,ref.height,vw,vh,mode);
  }
  const refEl = $('#roiDrawLayer') || $('#playerStage');
  const rect = refEl?.getBoundingClientRect?.() || { width: window.innerWidth, height: window.innerHeight };
  const stageW = Math.max(1, rect.width || window.innerWidth || 1);
  const stageH = Math.max(1, rect.height || window.innerHeight || 1);
  const nativeFit=normalizeVideoFitMode(mpvRemote.getState()?.effectiveAspectMode);
  if(nativeFit==='cover'||nativeFit==='fill'){
    return fitViewport(stageW,stageH,Number(mpvRemote.videoW)||0,Number(mpvRemote.videoH)||0,nativeFit);
  }
  const osd = state.player.nativeOsdDimensions || mpvRemote.session?.osd_dimensions || null;
  if (osd && Number(osd.w) > 0 && Number(osd.h) > 0) {
    const ow = Number(osd.w);
    const oh = Number(osd.h);
    const ml = Math.max(0, Number(osd.ml ?? osd.margin_left ?? 0) || 0);
    const mr = Math.max(0, Number(osd.mr ?? osd.margin_right ?? 0) || 0);
    const mt = Math.max(0, Number(osd.mt ?? osd.margin_top ?? 0) || 0);
    const mb = Math.max(0, Number(osd.mb ?? osd.margin_bottom ?? 0) || 0);
    const rx = ml / ow;
    const ry = mt / oh;
    const rw = Math.max(0.05, (ow - ml - mr) / ow);
    const rh = Math.max(0.05, (oh - mt - mb) / oh);
    return { x: rx * stageW, y: ry * stageH, w: rw * stageW, h: rh * stageH };
  }
  const vw = Number(mpvRemote.videoW) || 0;
  const vh = Number(mpvRemote.videoH) || 0;
  if (vw > 0 && vh > 0) {
    const videoAr = vw / vh;
    const stageAr = stageW / stageH;
    if (videoAr > stageAr) {
      const h = stageW / videoAr;
      return { x: 0, y: (stageH - h) * 0.5, w: stageW, h };
    }
    const w = stageH * videoAr;
    return { x: (stageW - w) * 0.5, y: 0, w, h: stageH };
  }
  return { x: 0, y: 0, w: stageW, h: stageH };
}

async function refreshNativeOsdDimensions() {
  if (!isEmbeddedNativeActive() || window.__BIRO_STATIC_WEB__) return null;
  try {
    const res = await apiGet('/api/native-player/live');
    const data = res?.live || res?.status || res || {};
    const osd = data.osd_dimensions || res?.osd_dimensions || data.session?.osd_dimensions || null;
    if (osd && Number(osd.w) > 0 && Number(osd.h) > 0) {
      state.player.nativeOsdDimensions = osd;
      if (state.player.roiDrawActive) renderRoiBoxes();
      return osd;
    }
  } catch {
    // fallback to aspect-fit videoW/videoH
  }
  return state.player.nativeOsdDimensions;
}

let embeddedHudRafId = null;
let embeddedHostSeq = 0;
function stopEmbeddedHudTicker() {
  if (embeddedHudRafId) {
    cancelAnimationFrame(embeddedHudRafId);
    embeddedHudRafId = null;
  }
}

function startEmbeddedHudTicker() {
  stopEmbeddedHudTicker();
  const tick = () => {
    if (!state.player.open || !isEmbeddedNativeActive()) {
      embeddedHudRafId = null;
      return;
    }
    if (!state.player.isDraggingSeek) {
      const cur = mpvRemote.getDisplayTime() || 0;
      const dur = mpvRemote.duration || 0;
      if (mpvRemote.hasPlaybackEvidence() && currentPlayback(state.player.streamLoadId)) {
        if (!state.player._embeddedFirstFrameSeen) {
          state.player._embeddedFirstFrameSeen = true;
          clearTimeout(state.player._embeddedStartupTimer);
          const active=currentActiveSource();
          const elapsed=active?performance.now()-active.startedAt:null;
          reportSourceHealth(active?.stream,true,elapsed);
        }
        const wasLoading = Boolean(state.player.isLoadingSource);
        state.player.isLoadingSource = false;
        clearPlaybackWatchdogs();
        playerLoadingUi.ready(state.player.streamLoadId);
        if (wasLoading) syncEnhancementUi();
      }
      const curEl = $('#timeCurrent');
      const totEl = $('#timeTotal');
      if (curEl) curEl.textContent = formatTime(cur);
      if (totEl && dur > 0) totEl.textContent = formatTime(dur);
      if (dur > 0) {
        const pct = Math.max(0, Math.min(100, (cur / dur) * 100));
        const played = $('#seekPlayed');
        const thumb = $('#seekThumb');
        if (played) played.style.width = `${pct}%`;
        if (thumb) thumb.style.left = `${pct}%`;
        syncPipProgressUi(cur, dur, pct);
      }

      const introEnd = getIntroEndSec(state.player.detail?.item, dur);
      const inIntro = introEnd > 10 && dur > introEnd + 45 && cur >= 2 && cur < introEnd - 1.5;
      const skipWrap = $('#skipIntroWrap');
      const skipBtn = $('#skipIntroBtn');
      if (skipBtn && introEnd > 10) {
        skipBtn.textContent = `跳过片头 (${formatTime(introEnd)}) →`;
      }
      if (inIntro && state.settings.autoSkipIntro && !state.player.autoSkippedIntro) {
        state.player.autoSkippedIntro = true;
        const target = Math.min(dur - 2, introEnd);
        mpvRemote.seekAbsolute(target).catch(() => {});
        showGestureToast(`已自动跳过片头至 ${formatTime(target)}`, 1400);
        skipWrap?.classList.add('hidden');
      } else {
        skipWrap?.classList.toggle('hidden', !inIntro || state.player.autoSkippedIntro);
      }

      // Sync OCR watermark timeline boxes into native mpv purify_erase.glsl (~4Hz, zero overhead)
      const nowMs = performance.now();
      if (shouldArmNativeErase(state.player.enhancement) && nowMs - (state.player._lastNativeOcrTick || 0) >= 240) {
        state.player._lastNativeOcrTick = nowMs;
        syncPurifyOcrAtCurrentTime(cur, { allowLiveProbe: false });
      }
    }
    embeddedHudRafId = requestAnimationFrame(tick);
  };
  embeddedHudRafId = requestAnimationFrame(tick);
}

function enterEmbeddedNativeHost() {
  const host = getNativeHostInfo();
  if (!isWindowsDesktop() || !host.supported || !(Number(host.wid) > 0)) return false;
  const mySeq = ++embeddedHostSeq;
  const alreadyEmbedded = Boolean(state.player.nativeEmbedded);
  if (!alreadyEmbedded) {
    state.player._embeddedSavedScrollY = window.scrollY || document.documentElement.scrollTop || 0;
  }
  state.player.nativeEmbedded = true;
  // Show opaque #050608 loader veil & show solid-black HWND_VIDEO FIRST before making WebView2 transparent!
  $('#playerLoader')?.classList.remove('hidden');
  try { videoEl?.pause(); } catch {}
  try { webgl?.stop(); } catch {}
  if (alreadyEmbedded) {
    document.documentElement.classList.add('native-embedded-active');
    document.body.classList.add('native-embedded-active');
    return true;
  }
  desktopIpc('enter_native_video');
  // Wait 1 compositor frame so HWND_VIDEO paints solid black underneath BEFORE WebView2 becomes transparent
  // (eliminates 100% of transparent desktop/background flash when switching into native GPU features!).
  requestAnimationFrame(() => {
    if (embeddedHostSeq === mySeq && state.player.nativeEmbedded) {
      document.documentElement.classList.add('native-embedded-active');
      document.body.classList.add('native-embedded-active');
    }
  });
  return true;
}

function exitEmbeddedNativeHost({ stopMpv = false, suppressResume = false } = {}) {
  stopEmbeddedHudTicker();
  clearTimeout(state.player._embeddedLoaderTimer);
  clearTimeout(state.player._embeddedStartupTimer);
  const mySeq = ++embeddedHostSeq;
  const wasEmbedded = Boolean(state.player.nativeEmbedded);
  const savedY = state.player._embeddedSavedScrollY || 0;
  state.player._embeddedSavedScrollY = 0;
  state.player.nativeEmbedded = false;
  // Remove transparent cutout FIRST so Chromium paints an opaque black frame BEFORE HWND_VIDEO hides!
  document.documentElement.classList.remove('native-embedded-active');
  document.body.classList.remove('native-embedded-active');
  if (wasEmbedded && savedY > 0) {
    requestAnimationFrame(() => {
      try {
        window.scrollTo({ top: savedY, behavior: 'instant' });
      } catch {
        window.scrollTo(0, savedY);
      }
    });
  }
  if (wasEmbedded && isWindowsDesktop()) {
    // Wait 2 VSync compositor frames so WebView2's opaque frame is presented to DWM before hiding HWND_VIDEO
    // (eliminates 100% of transparent Windows desktop flash during line switching!).
    requestAnimationFrame(() => {
      requestAnimationFrame(() => {
        if (embeddedHostSeq === mySeq && !state.player.nativeEmbedded) {
          desktopIpc('exit_native_video');
        }
      });
    });
  }
  if (stopMpv) {
    if (suppressResume) state.player._suppressMpvStopResume = true;
    const expected = mpvRemote.session?.session_id;
    mpvRemote.stop();
    if (expected) apiPost('/api/native-player/stop', {expected_session_id:expected}, {retries:0}).catch(() => {});
    if (suppressResume) {
      setTimeout(() => {
        state.player._suppressMpvStopResume = false;
      }, 400);
    }
  }
}

danmaku.setTimeProvider(() => {
  if (isEmbeddedNativeActive()) {
    return { currentTime: mpvRemote.getDisplayTime() || 0, paused: Boolean(mpvRemote.paused) };
  }
  return { currentTime: getActivePlaybackTime(), paused: Boolean(videoEl?.paused) };
});

// ==================== Batch 1 & 2 Smart Controllers (Subtitles, Audio Tracks, Real Danmaku, mpv/DLNA/Handoff, AutoPilot) ====================
let activeStreamProxyTokenPrefix = '';
let nativeTrackMenuSignature = '';
let nativeRenderMenuSignature = '';

function syncTracksUi() {
  const native = mpvRemote.isActive() ? mpvRemote.getState() : null;
  const subState = subtitleCtrl.getState();
  const audState = audioTrackCtrl.getState();
  const nativeTracks = kind => (native?.tracks || []).filter(t => t.type === kind && Number.isSafeInteger(t.id) && t.id > 0)
    .map(t => ({id:`mpv:${t.id}`,label:[t.title,t.lang,t.codec].filter(Boolean).join(' · ') || `${kind === 'audio' ? '音轨' : '字幕'} ${t.id}`}));
  const subList = $('#subTrackList');
  const subActiveId = native ? (native.activeSid === 'no' ? 'off' : native.activeSid != null ? `mpv:${native.activeSid}` : 'off') : subState.enabled ? String(subState.activeTrackId || 'off') : 'off';
  const subItems = [{ id: 'off', label: '关闭字幕' }, ...(native ? nativeTracks('sub') : (subState.tracks || []))];
  if (subList) {
    subList.innerHTML = subItems
      .map(
        (t) =>
          `<button class="seg-btn ${String(t.id) === subActiveId ? 'active' : ''}" data-sub-track="${esc(String(t.id))}" type="button">${esc(t.label || '字幕')}</button>`
      )
      .join('');
  }
  const subHint = $('#subTrackHint');
  if (subHint) {
    const activeSub = subActiveId !== 'off' ? subItems.find((t) => String(t.id) === subActiveId) : null;
    subHint.textContent = activeSub ? (activeSub.kind === 'local' ? '外挂字幕' : '已开启') : '已关闭';
  }
  $$('#popoverTracks [data-sub-size]').forEach((b) => {
    b.classList.toggle('active', b.dataset.subSize === (subState.size || 'md'));
  });
  $$('#popoverTracks [data-sub-pos]').forEach((b) => {
    b.classList.toggle('active', b.dataset.subPos === (subState.position || 'mid'));
  });
  const delayEl = $('#subDelayVal');
  if (delayEl) {
    const d = Number(subState.delaySec || 0);
    delayEl.textContent = `${d > 0 ? '+' : ''}${d.toFixed(1)}s`;
  }

  const audList = $('#audioTrackList');
  const audHint = $('#audioTrackHint');
  const pendingTrackProbe = !native && ['verifying', 'probing', 'busy'].includes(audState.probeState);
  const failedTrackProbe = !native && ['unavailable', 'failed'].includes(audState.probeState);
  const retryTrackBtn = $('#btnRetryTrackProbe');
  if (retryTrackBtn) {
    retryTrackBtn.classList.toggle('hidden', !failedTrackProbe);
    retryTrackBtn.disabled = pendingTrackProbe;
  }
  if (audList) {
    const tracks = native ? nativeTracks('audio') : (audState.audioTracks || []);
    const activeId = native ? (native.activeAid != null ? `mpv:${native.activeAid}` : '') : audState.activeAudioId != null ? String(audState.activeAudioId) : '0';
    if (!tracks.length) {
      audList.innerHTML =
        '<button class="seg-btn active is-single-track" data-audio-track="0" type="button" aria-current="true">默认音轨</button>';
      if (audHint) audHint.textContent = '单音轨';
    } else {
      audList.innerHTML = tracks
        .map(
          (t) =>
            `<button class="seg-btn ${String(t.id) === activeId ? 'active' : ''}" data-audio-track="${esc(String(t.id))}" type="button">${esc(t.label || '音轨')}</button>`
        )
        .join('');
      if (audHint) audHint.textContent = tracks.length > 1 ? `共 ${tracks.length} 条音轨` : '单音轨';
    }
  }

  if (audHint && !native) {
    if (pendingTrackProbe) audHint.textContent = '检测中…';
    else if (failedTrackProbe) audHint.textContent = '默认音轨';
  }
  const tracksBtn = $('#btnPopoverTracks');
  if (tracksBtn) {
    const subOn = native ? Number.isSafeInteger(native.activeSid) && native.activeSid > 0 : Boolean(subState.enabled && subState.activeTrackId && subState.activeTrackId !== 'off');
    tracksBtn.classList.toggle('active', subOn || state.player.activePopover === 'tracks');
    tracksBtn.textContent = subOn ? '字幕·开' : '字幕/音轨';
  }
  refreshMobilePlayerUi();
}

const subtitleCtrl = new SubtitleController({
  apiGet,
  apiPost,
  getPlaybackTime: () => getActivePlaybackTime(),
  onChange: () => syncTracksUi(),
});

const audioTrackCtrl = new AudioTrackController({
  apiGet,
  apiPost,
  onChange: () => syncTracksUi(),
});

function updateDanmakuSourceBadge(source, count, isReal) {
  state.player.danmakuMeta = { source, count, isReal };
  const badge = $('#danmakuSourceBadge');
  if (!badge) return;
  const srcMap = {
    dandanplay: '弹弹play 真实弹幕',
    bilibili: 'B站 真实弹幕',
    local_xml: '本地 XML 弹幕',
    cinema_fallback: '影院精选弹幕',
  };
  const label = srcMap[source] || source || '弹幕';
  badge.textContent = `${label} · ${count} 条`;
}

async function loadRealEpisodeDanmaku({ forceToast = false } = {}) {
  const detail = state.player.detail;
  const generation = state.player.streamLoadId;
  const episodeIdx = state.player.episodeIdx;
  const mediaEpisodeKey = detail?.item?.id + ':' + episodeIdx;
  if (!detail?.item?.title) return;
  const epObj = detail.episodes?.[state.player.episodeIdx];
  const epNum = epObj ? Number(epObj.episode || state.player.episodeIdx + 1) : null;
  try {
    const res = await fetchEpisodeDanmaku({
      title: detail.item.title,
      episodeNum: epNum,
      kind: detail.item.kind || 'movie',
      apiGet,
    });
    if (!state.player.open || state.player.detail?.item?.id !== detail.item.id || state.player.episodeIdx !== episodeIdx || state.player.streamLoadId !== generation) return;
    if (Array.isArray(res?.comments) && res.comments.length) {
      danmaku.setComments(res.comments);
      state.player._danmakuLoadedKey = mediaEpisodeKey;
      updateDanmakuSourceBadge(res.source, res.comments.length, Boolean(res.isReal));
      if (forceToast) {
        showGestureToast(`✦ 已加载 ${res.comments.length} 条${res.isReal ? '真实' : ''}弹幕`, 1800);
      }
    }
  } catch {
    // keep fallback danmaku silently
  }
}

const mpvRemote = new NativeMpvRemoteController({
  apiGet,
  apiPost,
  onSyncProgress: (timePos, duration) => {
    if (!state.player.open || state.player._nativeSessionGeneration !== state.player.streamLoadId || !state.player.detail?.item?.id || !Number.isFinite(timePos) || timePos < 0) return;
    const item = state.player.detail.item;
    if(timePos<2){
      if(playbackSession.phase==='playing'&&!state.player.isLoadingSource&&!(state.player.pendingResumeSec>3))
        persistConfirmedNearZero(item,timePos,duration).catch(()=>{});
      return;
    }
    const ep = state.player.detail.episodes?.[state.player.episodeIdx];
    const epIdx = state.player.episodeIdx || 0;
    const epLabel = ep ? episodeDisplayLabel(ep) : (item.episodeLabel || '');
    const dur = Number.isFinite(duration) && duration > 0 ? duration : 0;
    const activeStream = getActiveEpisodeStreams()[state.player.streamIdx] || null;
    queueEpisodeProgress(timePos, dur);
    saveEpisodeProgress(item.id, epIdx, timePos, dur, ep?.id ?? null);
    recordLocalContinueWatching(item, timePos, dur, epIdx, epLabel, activeStream);
    if (state.settings.rememberProgress) {
      apiPost('/api/progress', {
        media_id: item.id,
        position_ms: Math.floor(timePos * 1000),
        duration_ms: Math.floor((Number.isFinite(dur) ? dur : 600) * 1000),
      }).catch(() => {});
    }
  },
  onEof: () => {
    if (!state.player.open || !isEmbeddedNativeActive()) return;
    queueEpisodeProgress(getActivePlaybackTime(), getActivePlaybackDuration(), true);
    if (state.player.sleepMode === 'episode') {
      clearPlayerSleepTimer();
      showGestureToast('定时关闭：本集播放完毕已停止', 2400);
      return;
    }
    const eps = state.player.detail?.episodes || [];
    if (state.settings.autoPlayNext && state.player.episodeIdx + 1 < eps.length) {
      advanceToNextEpisode({ auto: true });
    }
  },
  onStopped: ({ timePos, reason }) => {
    const wasEmbedded = Boolean(state.player.nativeEmbedded);
    const firstFrameSeen = Boolean(state.player._embeddedFirstFrameSeen);
    exitEmbeddedNativeHost({ stopMpv: false });
    $('#nativeMpvControlBar')?.classList.add('hidden');
    if (state.player._suppressMpvStopResume) return;
    // If embedded mpv exited before decoding a single frame, the line is dead/403/404 -> auto-failover!
    if (state.player.open && wasEmbedded && reason === 'exited' && !firstFrameSeen) {
      showGestureToast('当前线路流加载失败，正在秒切稳定线路…', 1800);
      tryFailoverStream();
      return;
    }
    if (state.player.open && Number.isFinite(timePos) && timePos > 2 && videoEl) {
      try {
        seekActivePlayback(timePos).catch(() => {});
      } catch {
        // ignore
      }
      if (wasEmbedded && reason === 'exited' && !videoEl.src) {
        loadActiveStream(timePos, { manualLine: true }).catch(() => {});
        return;
      }
    }
    if (state.player.open) {
      syncPlayPauseIcons();
      showGestureToast('已退出原生引擎并同步当前播放进度', 2000);
    }
  },
  onStateChange: (st) => {
    const decodeLine=$('#decodeTelemetryLine');
    if(decodeLine&&state.player.open){const next=getDecodeTelemetryText();if(decodeLine.textContent!==next)decodeLine.textContent=next;}
    syncPlayerBrightnessUi();
    syncPurifyCompatRouteUi();
    const bar = $('#nativeMpvControlBar');
    if (bar) {
      bar.classList.toggle('hidden', !st?.running || Boolean(st?.embedded));
    }
    if (st?.embedded && st?.running) {
      const signature = JSON.stringify([st.session?.session_id,st.activeAid,st.activeSid,(st.tracks||[]).map(t=>[t.id,t.type,t.title,t.lang,t.codec])]);
      if (signature !== nativeTrackMenuSignature) { nativeTrackMenuSignature = signature; syncTracksUi(); }
      const renderSig = JSON.stringify([st.session?.session_id,st.renderReconfigPending,st.observedSuperRes,st.effectiveSrStrength,st.videoW,st.videoH,st.outW,st.outH,st.runtime?.r73_spatial_source_verified===true,st.runtime?.art_relaunch_source_verified===true]);
      if (renderSig !== nativeRenderMenuSignature) { nativeRenderMenuSignature=renderSig; syncEnhancementUi(); }
      syncPlayPauseIcons();
      return;
    }
    if (nativeTrackMenuSignature) { nativeTrackMenuSignature = ''; syncTracksUi(); }
    if (nativeRenderMenuSignature) { nativeRenderMenuSignature=''; syncEnhancementUi(); }
    const titleEl = $('#mpvBarTitle');
    if (titleEl && st?.title) titleEl.textContent = `原生 mpv · ${st.title}`;
    const timeEl = $('#mpvBarTime');
    if (timeEl) timeEl.textContent = `${formatTime(st?.timePos || 0)} / ${formatTime(st?.duration || 0)}`;
    const ppBtn = $('#mpvBarPlayPause');
    if (ppBtn) ppBtn.textContent = st?.paused ? '继续' : '暂停';
  },
});

const dlnaRemote = new DlnaRemoteController({
  apiPost,
  onStateChange: (st) => {
    const panel = $('#dlnaRemotePanel');
    if (!panel) return;
    panel.classList.toggle('hidden', !st?.active);
    const devEl = $('#dlnaRemoteDevice');
    if (devEl && st?.deviceName) devEl.textContent = `正在投屏：${st.deviceName}`;
    const timeEl = $('#dlnaRemoteTime');
    if (timeEl) timeEl.textContent = `${formatTime(st?.positionSec || 0)} / ${formatTime(st?.durationSec || 0)}`;
    const tog = $('#dlnaRemoteToggleBtn');
    if (tog) tog.textContent = st?.paused ? '继续' : '暂停';
    if (!st?.active) {
      $$('#castBody .cast-device-item.is-active[data-cast-unified]').forEach((el) => {
        if (!isAirPlayWirelessActive()) {
          el.classList.remove('is-active');
          const stEl = el.querySelector('.cast-device-state');
          if (stEl) stEl.textContent = '连接 ›';
        }
      });
      const titleEl = $('#castModalTitle');
      if (titleEl && !isAirPlayWirelessActive()) titleEl.textContent = '选择投屏设备';
    }
  },
});

const lanHandoff = new LanHandoffController({
  apiGet,
  apiPost,
  onAccept: (payload) => {
    if (!payload?.stream_url) return;
    const item = {
      id: payload.media_id || `handoff:${Date.now()}`,
      kind: 'movie',
      title: payload.title || '局域网接力播放',
      overview: `来自局域网设备「${payload.from_device || 'Biro'}」的接力播放`,
      badges: ['局域网接力'],
      source_label: '局域网接力',
    };
    const friendlyDevice = String(payload.from_device || 'LAN')
      .replace(/^biro-ipados-.*/i, 'Biro iPadOS')
      .replace(/^biro-ios-.*/i, 'Biro iOS')
      .replace(/^biro-android-.*/i, 'Biro Android')
      .replace(/^biro-(?:win|desktop)-.*/i, 'Biro 桌面端')
      .replace(/-[0-9a-f]{8,}$/i, '');
    const detail = {
      item,
      episodes: [],
      streams: [
        {
          id: 'handoff:0',
          label: `接力直连 · ${friendlyDevice}`,
          quality: '原画',
          url: payload.stream_url,
          format: String(payload.stream_url).toLowerCase().includes('.m3u8') ? 'hls' : 'mp4',
          specs: ['设备接力'],
          bitrate_label: '局域网直连',
          source_kind: 'handoff',
          note: '来自局域网其他 Biro 设备',
        },
      ],
      danmaku_samples: [],
    };
    launchPlayer(detail, 0, 0, { manualLine: true, resumeAt: Number(payload.position_sec) || 0 })
      .catch(err => showToast('接力播放未能启动：' + (err?.message || err)));
  },
});

const autoPilot = new PlayerAutoPilot({
  videoEl,
  apiPost,
  getPlaybackContext: () => {
    const detail = state.player.detail;
    const eps = detail?.episodes || [];
    const nextEp = eps[state.player.episodeIdx + 1] || null;
    const nextStream = nextEp?.streams?.[0] || null;
    return {
      open: state.player.open,
      playing: state.player.open && !isActivePlaybackPaused(),
      currentTime: getActivePlaybackTime(),
      duration: getActivePlaybackDuration(),
      episodeKey: detail?.item?.id + ':' + state.player.episodeIdx,
      streamGeneration: state.player.streamLoadId,
      preloadAllowed: state.settings.autoPlayNext !== false,
      platformRuntime: getPlatformRuntime(),
      specs: getConfirmedMediaSpecs(),
      displayFps: getPlatformRuntime().display.refreshHz,
      cacheSpeedKbps: Number.isFinite(latestPrefetchStats?.measuredMbps) ? latestPrefetchStats.measuredMbps * 1000 : null,
      engineMetrics: isWebCodecsActive() ? webcodecsPlayer.getTelemetry() : isEmbeddedNativeActive() ? mpvRemote.runtime : null,
      decoderObservation: isEmbeddedNativeActive() ? currentNativeDecoderObservation() : null,
      engine: state.player.activeDecodeBackend,
      enhancement: state.player.enhancement,
      renderMs: webgl.getTelemetry()?.gpuTimingValid === true ? webgl.getTelemetry().gpuMs : null,
      mediaKind: detail?.item?.kind || 'movie',
      videoWidth: videoEl?.videoWidth || 0,
      videoHeight: videoEl?.videoHeight || 0,
      nextEpisodeUrl: !getPlatformRuntime().reduceBackgroundWork && nextStream?.url && !String(nextStream.url).startsWith('biro-hub://') ? nextStream.url : null,
      nextEpisodeKey: nextEp?.id || null,
      wantRaw: state.player.enhancement.purify?.clean_hls_ads === false,
    };
  },
  onAutoDegrade: (nextCfg, reason) => {
    if (!nextCfg) return;
    if (nextCfg.super_res) state.player.enhancement.super_res = nextCfg.super_res;
    if (nextCfg.interp) state.player.enhancement.interp = nextCfg.interp;
    applyEnhancementPipeline();
    syncEnhancementUi();
    showGestureToast(`✦ 硬件看门狗已自动优化画质档位：${reason || '保持满帧流畅'}`, 2600);
  },
  onHint: (hint) => {
    if (!hint?.message || !state.settings?.showOneShotHints) return;
    showGestureToast(`✦ ${hint.message}`, 3200);
  },
  onNextPreloaded: () => {
    // Silent seamless next-episode warm-up
  },
});

function bindPlayerExtrasControls() {
  $('#btnRetryTrackProbe')?.addEventListener('click',e=>{e.stopPropagation();if(!audioTrackCtrl.getState()?.probeState?.match(/^(verifying|probing|busy)$/))refreshCurrentTrackMetadata(state.player.streamLoadId,true).catch(()=>{});});
  // Subtitle track selection & controls inside #popoverTracks
  $('#subTrackList')?.addEventListener('click', async (e) => {
    const btn = e.target.closest('[data-sub-track]');
    if (!btn) return;
    e.stopPropagation();
    const id = btn.dataset.subTrack;
    const normId = id === '-1' ? 'off' : id;
    const manual = noteManualTrackSelection('subtitle',normId);
    clearTrackSubtitleRestore();
    if (mpvRemote.isActive()) {
      const nativeId = normId === 'off' ? 'no' : /^mpv:[1-9][0-9]*$/.test(normId) ? Number(normId.slice(4)) : null;
      if (nativeId == null) return;
      const res = await mpvRemote.setSubtitleTrack(nativeId);
      if(res?.ok && !res.stale)acknowledgeManualTrackPreference(manual,mpvRemote.activeSid,{native:true});
      if (!res?.ok && !res?.stale) showGestureToast('字幕切换未确认',1800);
      syncTracksUi();
    } else {
      try { await subtitleCtrl.selectTrack(normId, activeStreamProxyTokenPrefix);
        acknowledgeManualTrackPreference(manual,subtitleCtrl.getState()?.activeTrackId);
      } catch (err) { showToast(err?.message || '字幕切换未确认',1800); }
    }
    resetPopoverIdleTimer();
  });

  $('#btnLoadLocalSub')?.addEventListener('click', (e) => {
    e.stopPropagation();
    $('#localSubFileInput')?.click();
  });

  $('#localSubFileInput')?.addEventListener('change', async (e) => {
    const file = e.target.files?.[0];
    e.target.value = '';
    if (!file) return;
    const manual = noteManualTrackSelection('subtitle','__local__');
    try {
      const track = await subtitleCtrl.loadLocalFile(file);
      acknowledgeManualTrackPreference(manual,track?.id,{external:true});
      showGestureToast(`✦ 已加载外挂字幕：${track?.label || file.name}`, 2000);
      syncTracksUi();
    } catch (err) {
      showToast(`加载字幕失败：${err?.message || err}`, 3000);
    }
  });

  $$('#popoverTracks [data-sub-size]').forEach((btn) => {
    btn.addEventListener('click', (e) => {
      e.stopPropagation();
      subtitleCtrl.setPrefs({ size: btn.dataset.subSize });
      resetPopoverIdleTimer();
    });
  });

  $$('#popoverTracks [data-sub-pos]').forEach((btn) => {
    btn.addEventListener('click', (e) => {
      e.stopPropagation();
      subtitleCtrl.setPrefs({ position: btn.dataset.subPos });
      resetPopoverIdleTimer();
    });
  });

  $('#btnSubDelayMinus')?.addEventListener('click', (e) => {
    e.stopPropagation();
    const cur = Number(subtitleCtrl.getState().delaySec || 0);
    subtitleCtrl.setPrefs({ delaySec: Math.round((cur - 0.5) * 10) / 10 });
    resetPopoverIdleTimer();
  });

  $('#btnSubDelayPlus')?.addEventListener('click', (e) => {
    e.stopPropagation();
    const cur = Number(subtitleCtrl.getState().delaySec || 0);
    subtitleCtrl.setPrefs({ delaySec: Math.round((cur + 0.5) * 10) / 10 });
    resetPopoverIdleTimer();
  });

  // Multi-audio track selection inside #popoverTracks
  $('#audioTrackList')?.addEventListener('click', async (e) => {
    const btn = e.target.closest('[data-audio-track]');
    if (!btn) return;
    e.stopPropagation();
    const id = btn.dataset.audioTrack;
    const manual=noteManualTrackSelection('audio',id);
    if (mpvRemote.isActive()) {
      if (!/^mpv:[1-9][0-9]*$/.test(id)) return;
      const res = await mpvRemote.setAudioTrack(Number(id.slice(4)));
      if(res?.ok && !res.stale)acknowledgeManualTrackPreference(manual,mpvRemote.activeAid,{native:true});
      if (!res?.ok && !res?.stale) showGestureToast('音轨切换未确认',1800);
      syncTracksUi(); resetPopoverIdleTimer(); return;
    }
    const selected = await audioTrackCtrl.selectAudioTrack(id, {
      hls: state.player.hls,
      videoEl,
      isNativeMpv: mpvRemote.isActive(),
      nativeMpvRemote: mpvRemote,
      onNeedRemuxAudioIdx: requestRemuxAudioTrack,
    });
    if(selected?.ok)acknowledgeManualTrackPreference(manual,audioTrackCtrl.getState()?.activeAudioId);
    syncTracksUi();
    resetPopoverIdleTimer();
  });

  // Real Danmaku XML import & refresh inside #popoverDanmaku
  $('#btnImportDanmakuXml')?.addEventListener('click', (e) => {
    e.stopPropagation();
    $('#danmakuXmlInput')?.click();
  });

  $('#danmakuXmlInput')?.addEventListener('change', async (e) => {
    const file = e.target.files?.[0];
    e.target.value = '';
    if (!file) return;
    try {
      const res = await importDanmakuXmlFile(file, apiPost);
      if (res?.comments?.length) {
        danmaku.setComments(res.comments);
        updateDanmakuSourceBadge('local_xml', res.comments.length, true);
        showGestureToast(`✦ 已导入 ${res.comments.length} 条本地 XML 弹幕`, 2200);
      } else {
        showToast('XML 文件中未解析到有效弹幕', 2600);
      }
    } catch (err) {
      showToast(`导入弹幕失败：${err?.message || err}`, 3000);
    }
  });

  $('#btnRefreshDanmaku')?.addEventListener('click', (e) => {
    e.stopPropagation();
    loadRealEpisodeDanmaku({ forceToast: true });
    resetPopoverIdleTimer();
  });

  // Native mpv floating control bar buttons
  $('#mpvBarBack15')?.addEventListener('click', () => mpvRemote.seekRelative(-15));
  $('#mpvBarFwd15')?.addEventListener('click', () => mpvRemote.seekRelative(15));
  $('#mpvBarPlayPause')?.addEventListener('click', () => mpvRemote.togglePause());
  $('#mpvBarStop')?.addEventListener('click', () => mpvRemote.stopNativePlayer());

  // DLNA TV remote control buttons inside #castOverlay
  $$('#dlnaRemotePanel [data-dlna-cmd]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const cmd = btn.dataset.dlnaCmd;
      if (cmd === 'back15') dlnaRemote.seekRelative(-15);
      else if (cmd === 'fwd15') dlnaRemote.seekRelative(15);
      else if (cmd === 'toggle') dlnaRemote.sendControl(dlnaRemote.getState().paused ? 'play' : 'pause');
      else if (cmd === 'stop') dlnaRemote.sendControl('stop');
    });
  });

  // LAN Handoff incoming banner buttons
  $('#btnAcceptHandoff')?.addEventListener('click', () => {
    const pending = lanHandoff.getState?.()?.pending;
    lanHandoff.dismiss({ markDismissed: false });
    if (pending) lanHandoff.onAccept?.(pending);
  });
  $('#btnDismissHandoff')?.addEventListener('click', () => {
    lanHandoff.dismiss({ markDismissed: true });
  });
}

const streamFailPenaltyMap = new Map();
const PLAYER_LINE_COMPACT_LIMIT = 8;

function getCanonicalStreamKey(st) {
  if(!st)return '';
  const raw=String(st.url||'').trim(),source=String(st.source_kind||''),issuer=String(st.source_id||st.provider_id||st.id||'');
  if(raw.startsWith('biro-hub://pansou')||raw.startsWith('biro-hub://magnet')){
    try{
      const u=new URL(raw),p=u.searchParams;
      if(u.hostname==='pansou'){
        const share=String(p.get('share_url')||'').replace(/\/+$/,'');
        const fid=st._selectedCloudFile?.fid||p.get('file_id')||p.get('file_index')||'';
        if(share)return JSON.stringify([source,issuer,'cloud',p.get('provider')||'',share,p.get('episode')||'',String(fid)]);
      }else{
        const magnet=p.get('magnet')||'',btih=magnet.match(/btih:([a-zA-Z0-9]+)/i)?.[1]?.toLowerCase();
        if(btih)return JSON.stringify([source,issuer,'torrent',btih,p.get('episode')||'',p.get('file_id')||p.get('file_index')||p.get('fileIdx')||'']);
      }
    }catch{}
  }
  // Distinct issuers remain selectable even if they return the same URL.
  // Internal identity is never rendered into HTML or logged.
  return raw?JSON.stringify([source,issuer,raw]):issuer;
}
function rememberActiveSource(generation,stream){
  if(stream)state.player.activeSourceSnapshot={generation,key:getCanonicalStreamKey(stream),stream,startedAt:state.player._sourceStartedAt||performance.now()};
}

// This opt-in only applies to a user's explicitly configured VOD source and
// this exact media+episode+line. It is never saved or inherited by failover.
function ownedHlsConsentScope(stream = currentActiveSource()?.stream) {
  const identity = episodeProgressKey();
  if (!identity || !stream || stream.source_kind !== 'vod' || !String(stream.id || '').startsWith('vod:custom:')) return '';
  const ep = state.player.detail?.episodes?.[state.player.episodeIdx || 0];
  if (state.player.detail?.episodes?.length && !ep?.id) return '';
  if (String(stream.format || '') !== 'hls' && !/\.m3u8(?:[?#]|$)/i.test(String(stream.url || ''))) return '';
  try { const u=new URL(stream.url); if(!['http:','https:'].includes(u.protocol)||u.username||u.password||u.hash)return ''; }
  catch{return '';}
  return JSON.stringify([identity.media_id, ep?.id || 'movie', getCanonicalStreamKey(stream)]);
}
function canUseAuthorizedHlsTimeline() {
  return Boolean(window.Hls && window.Hls.isSupported() && !detectPlatformCapabilities().isIos && !isEmbeddedNativeActive() && !isWebCodecsActive());
}
function exactHlsToken(value) {
  try { const u=new URL(value,location.href); if(u.origin!==location.origin||u.search||u.hash)return null; return u.pathname.match(/^\/api\/media\/([a-f0-9]{64})$/i)?.[1]||null; }
  catch{return null;}
}
function hlsMapIdentity(value) { return value && JSON.stringify([value.original,value.playback,value.spans]); }
async function preflightAuthorizedHlsMap(proxy, generation, signal) {
  const token=exactHlsToken(proxy);
  if(!token)return null;
  const r=await fetch(proxy,{signal,credentials:'same-origin',cache:'no-store',redirect:'error'});
  const responseToken=exactHlsToken(r.url);
  const manifestIdentity=r.headers.get('X-Cinema-HLS-Plan-Identity');
  if(!r.ok||r.headers.get('X-Cinema-HLS-Safety')!=='edited'||!/^[0-9a-f]{64}$/.test(manifestIdentity||'')||!globalThis.crypto?.subtle){await r.body?.cancel();return null;}
  const map=readAuthorizedHlsTimeMap(r.headers.get('X-Cinema-Timeline-V1'),{expectedGeneration:generation,responseGeneration:state.player.streamLoadId,expectedToken:token,responseToken,consent:true,engine:'hlsjs'});
  if(!map||!(map.playback < map.original)){await r.body?.cancel();return null;}
  // Only a direct, finite unencrypted media playlist has an unambiguous map;
  // masters/renditions remain raw until every variant is independently verified.
  const reader=r.body?.getReader();if(!reader)return null;
  let chunks=[],size=0;
  try { for(;;){const x=await reader.read();if(x.done)break;size+=x.value.length;if(size>1_048_576){await reader.cancel();return null}chunks.push(x.value);} }
  finally {reader.releaseLock();}
  const blob=new Uint8Array(size);let offset=0;for(const x of chunks){blob.set(x,offset);offset+=x.length;}
  // Bind the preflight to exact manifest bytes, not merely a same-duration map.
  const actualIdentity=Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',blob)),v=>v.toString(16).padStart(2,'0')).join('');
  if(actualIdentity!==manifestIdentity)return null;
  const text=new TextDecoder().decode(blob);
  if(!text.startsWith('#EXTM3U')||!/^#EXT-X-ENDLIST\s*$/m.test(text)||/^#EXT-X-(?:STREAM-INF|I-FRAME-STREAM-INF|MEDIA:|KEY:|SESSION-KEY:|BYTERANGE:)/m.test(text))return null;
  return {map,token,manifestIdentity,manifestText:text,removed:Number(r.headers.get('X-Cinema-Ads-Removed')||0),seconds:Number(r.headers.get('X-Cinema-Ads-Skipped-Sec')||0)};
}

function currentActiveSource(generation=state.player.streamLoadId){
  const active=state.player.activeSourceSnapshot;
  return active?.generation===generation?active:null;
}
function getSelectedStreamKey(){
  return currentActiveSource()?.key||getCanonicalStreamKey(getActiveEpisodeStreams()[state.player.streamIdx]);
}
function reportCurrentPlaybackFailure(generation,kind,stream=null){
  if(state.player._reportedFailureGeneration===generation)return;
  state.player._reportedFailureGeneration=generation;
  reportSourceHealth(stream||currentActiveSource(generation)?.stream,false,null,kind);
}

function scorePlayableStream(st, { policy = '4k_first', isMobile = false, origIndex = 0 } = {}) {
  if (!st) return -9999;
  const url = String(st.url || '');
  const label = String(st.label || '');
  const quality = String(st.quality || '');
  const note = String(st.note || '');
  const specsText = Array.isArray(st.specs) ? st.specs.join(' ') : '';
  const fullText = `${label} ${quality} ${note} ${specsText}`;
  const lower = fullText.toLowerCase();
  const sk = String(st.source_kind || '').toLowerCase();
  const isPansou = sk === 'pansou' || url.startsWith('biro-hub://pansou');
  const isMagnet = sk === 'magnet' || url.startsWith('biro-hub://magnet');
  const isStremio = sk === 'stremio';
  const isEmby = sk === 'emby' || sk === 'jellyfin';
  const isLocal = sk === 'local';
  const needsBinding = /待绑定|未绑定/.test(label);

  // 1) Base tier score: Instant-start reliability + quality ceiling
  let score = 720; // fast clean online VOD HLS beats raw unverified P2P magnet for <0.5s instant start
  if (isLocal) {
    score = 1120;
  } else if (isEmby) {
    score = 1040 + (policy === 'emby_first' ? 200 : 0);
  } else if (isPansou) {
    if (needsBinding) {
      // Unbound cloud share cannot direct-play yet -> sink below directly playable sources
      score = 220;
    } else {
      score = 940;
      // Provider marketing names are not measured throughput.
    }
  } else if (isStremio && !url.startsWith('biro-hub://magnet') && st.playable_immediately !== false) {
    score = 880;
  } else if (isMagnet) {
    score = isMobile ? 120 : 480;
  } else {
    // Online VOD / fast streaming tier
    if (policy === 'free_fast') score += 480;
    if (/枪版|抢先|\btc\b|\bcam\b|低清|标清/.test(quality.toLowerCase())) score -= 180;
  }

  // 2) Resolution & visual fidelity bonus
  if (/8k|4320p/i.test(quality)) score += 140;
  else if (/4k|2160p|uhd/i.test(quality)) score += 115;
  else if (/2k|1440p/i.test(quality)) score += 78;
  else if (/1080p|fhd/i.test(quality)) score += 46;
  else if (/720p/i.test(quality)) score += 18;
  else if (/480p|\bsd\b|标清/i.test(quality)) score -= 35;

  let specBonus = 0;
  if (/杜比视界|\bdv\b|dolby\s*vision/i.test(fullText)) specBonus += 18;
  if (/hdr10\+|\bhdr\b/i.test(fullText)) specBonus += 14;
  if (/10bit|ma10p|高码/i.test(fullText)) specBonus += 10;
  if (/60fps|高帧/i.test(fullText)) specBonus += 8;
  score += Math.min(42, specBonus);

  // Failures are excluded by this attempt's stable key set, not a global
  // score that invisibly reorders numeric selections. Fresh backend ranking
  // can incorporate its independent metadata/playback observations.
  // Stable tie-breaker preserving backend liveness/rank order
  score -= origIndex * 0.05;
  return score;
}

function rankAndDedupeStreams(rawStreams, { policy = '4k_first' } = {}) {
  if (!Array.isArray(rawStreams) || !rawStreams.length) return [];
  const isMobile = document.body.classList.contains('biro-mobile');
  const identities=new Map(),ranked=[];
  for(let i=0;i<rawStreams.length;i++){
    const st=rawStreams[i];if(!st?.url)continue;
    const key=getCanonicalStreamKey(st),prev=identities.get(key);
    if(prev){
      const missing=v=>!v||/^(未知|未验证|unknown)$/i.test(String(v).trim());
      for(const field of ['quality','label','note','format','bitrate_label'])if(missing(prev.st[field])&&!missing(st[field]))prev.st[field]=st[field];
      if(!prev.st.specs?.length&&st.specs?.length)prev.st.specs=st.specs.slice();
      prev.score=scorePlayableStream(prev.st,{policy,isMobile,origIndex:prev.index});
      continue;
    }
    const entry={st,index:i,score:scorePlayableStream(st,{policy,isMobile,origIndex:i})};
    identities.set(key,entry);ranked.push(entry);
  }
  ranked.sort((a, b) => b.score - a.score);
  return ranked.map((x) => x.st);
}

function getUnifiedEpisodeStreams(detail, episodeIdx=0) {
  if(!detail)return [];
  const ep=detail.episodes?.[episodeIdx];
  const exactAiShort=detail._aiShortExact||isAiShortItem(detail.item)||isAiShortId(detail.item?.id);
  if(exactAiShort&&['official_watch','metadata_only'].includes(detail.item?.ai_short?.availability))return [];
  const episodic=Array.isArray(detail.episodes)&&detail.episodes.length>0;
  // Never substitute title-level or episode-one URLs for another episode.
  const base=episodic?(ep?.streams||[]):(detail.streams||[]);
  const hub=!exactAiShort&&Array.isArray(detail._hubStreams)?detail._hubStreams:[];
  const sameIdentity=st=>{
    const kind=String(st?.source_kind||'');
    if(!['emby','jellyfin','stremio','pansou','magnet','hub'].includes(kind))return true;
    if(detail._manualHubSelection)return true;
    if(st.verified_item_id!=null&&String(st.verified_item_id)!==String(detail.item?.id))return false;
    if(episodic)return st.verified_episode_id!=null&&ep?.id!=null&&String(st.verified_episode_id)===String(ep.id);
    return st.verified_item_id!=null&&String(st.verified_item_id)===String(detail.item?.id);
  };
  return rankAndDedupeStreams([...hub,...base].filter(sameIdentity),{policy:detail._priorityPolicy||'4k_first'});
}

function findPreferredStreamIndex(streams,prevStreamOrKey){
  if(!Array.isArray(streams)||!streams.length||!prevStreamOrKey)return 0;
  const target=typeof prevStreamOrKey==='string'?prevStreamOrKey:getCanonicalStreamKey(prevStreamOrKey);
  const exact=streams.findIndex(st=>getCanonicalStreamKey(st)===target);
  if(exact>=0)return exact;
  if(typeof prevStreamOrKey==='string'){
    const legacy=streams.map((st,i)=>st.url===target?i:-1).filter(i=>i>=0);
    return legacy.length===1?legacy[0]:0;
  }
  // Cross-episode preference only for one unambiguous provider/group.
  const baseId=id=>String(id||'').split(':ep')[0];
  const same=streams.map((st,i)=>st.source_kind===prevStreamOrKey.source_kind&&baseId(st.id)===baseId(prevStreamOrKey.id)?i:-1).filter(i=>i>=0);
  return same.length===1?same[0]:0;
}

function sourceLocationLabel(raw){
  try{const u=new URL(raw);return u.origin;}catch{return '已配置接口';}
}
function formatCompactLineDisplay(st,idx){
  const rawLabel=String(st?.label||`线路 ${idx+1}`).replace(/^[✦★•]\s*/,'').trim();
  let measured=null;
  if(currentActiveSource()?.key===getCanonicalStreamKey(st)){
    if(isEmbeddedNativeActive()&&mpvRemote.hasPlaybackEvidence())measured={width:mpvRemote.videoW,height:mpvRemote.videoH};
    else if(isWebCodecsActive()){
      const t=webcodecsPlayer.getTelemetry();
      if(t?.presentedFrames>0)measured={width:t.width,height:t.height};
    }else if(state.player._browserFirstFrameGeneration===state.player.streamLoadId)measured={width:videoEl.videoWidth,height:videoEl.videoHeight};
  }
  const badge=formatSourceQuality(st,measured);
  return {title:rawLabel,badge,isPremiumBadge:badge==='标称4K'||(measured&&Math.max(measured.width,measured.height)>=2160)||false};
}

function getActiveEpisodeStreams() {
  const detail = state.player.detail;
  if (!detail) return [];
  return getUnifiedEpisodeStreams(detail, state.player.episodeIdx);
}

function resetHudTimeline() {
  $('#timeCurrent').textContent = '00:00';
  $('#timeTotal').textContent = '00:00';
  const mc = $('#mTimeCurrent');
  const mt = $('#mTimeTotal');
  if (mc) mc.textContent = '00:00';
  if (mt) mt.textContent = '00:00';
  $('#seekPlayed').style.width = '0%';
  $('#seekBuffered').style.width = '0%';
  $('#seekThumb').style.left = '0%';
  $('#skipIntroWrap')?.classList.add('hidden');
}

function getIntroSeriesKey(item) {
  const raw = String(item?.id || item?.title || '').trim().toLowerCase();
  return raw.replace(/\s+/g, ' ');
}

function getIntroEndSec(item, dur) {
  const key = getIntroSeriesKey(item);
  if (key && typeof state.introMarks[key] === 'number' && Number.isFinite(state.introMarks[key]) && state.introMarks[key] >= 0) {
    return state.introMarks[key];
  }
  if (!item || item.kind === 'movie' || item.kind === 'variety' || !Number.isFinite(dur) || dur < 360) {
    return 0;
  }
  const metaText = [
    ...(Array.isArray(item.genres) ? item.genres : []),
    item.region,
    item.country,
    item.area,
    item.sub,
    item.source_label,
    item.title,
  ]
    .filter(Boolean)
    .join(' ');
  const titleHasCjk = /[\u4e00-\u9fff]/.test(String(item.title || ''));
  if (item.kind === 'anime') {
    if (/中国|国漫|大陆|内地|国创/.test(metaText) || (!/日本|日漫|欧美/.test(metaText) && titleHasCjk)) {
      return 118;
    }
    return 90;
  }
  if (item.kind === 'series') {
    if (/美剧|欧美|英剧|美国|英国/.test(metaText)) {
      return 60;
    }
    return 105;
  }
  return 0;
}

function formatSkipRangeVal(sec, isOutro = false) {
  const n = Math.max(0, Math.round(Number(sec) || 0));
  if (n <= 0) return '关闭';
  const pretty = n >= 60 ? `${formatTime(n)} (${n}s)` : `${n}s`;
  return isOutro ? `倒数 ${pretty}` : `0s - ${pretty}`;
}

function saveIntroEndSec(sec) {
  const key = getIntroSeriesKey(state.player.detail?.item);
  if (!key) return 0;
  const clamped = Math.max(0, Math.min(600, Math.round(sec)));
  state.introMarks[key] = clamped;
  saveLocalJson('cinema_intro_marks_v1', state.introMarks);
  const btn = $('#skipIntroBtn');
  if (btn && clamped > 0) btn.textContent = `跳过片头 (${formatTime(clamped)}) →`;
  syncSkipPopoverUi();
  return clamped;
}

function getOutroSec(item) {
  const key = getIntroSeriesKey(item);
  if (key && typeof state.outroMarks[key] === 'number' && Number.isFinite(state.outroMarks[key]) && state.outroMarks[key] >= 0) {
    return state.outroMarks[key];
  }
  return 0;
}

function saveOutroSec(sec) {
  const key = getIntroSeriesKey(state.player.detail?.item);
  if (!key) return 0;
  const clamped = Math.max(0, Math.min(600, Math.round(sec)));
  state.outroMarks[key] = clamped;
  saveLocalJson('cinema_outro_marks_v1', state.outroMarks);
  syncSkipPopoverUi();
  return clamped;
}

function syncSkipPopoverUi() {
  const item = state.player.detail?.item;
  const dur = getActivePlaybackDuration();
  const intro = getIntroEndSec(item, dur) || 0;
  const outro = getOutroSec(item) || 0;
  const on = Boolean(state.settings.autoSkipIntro);
  const chk = $('#toggleSkipIntroOutro');
  if (chk) chk.checked = on;
  const introRange = $('#skipIntroRange');
  const outroRange = $('#skipOutroRange');
  if (introRange) introRange.value = String(Math.min(600, intro));
  if (outroRange) outroRange.value = String(Math.min(600, outro));
  const introVal = $('#skipIntroRangeVal');
  const outroVal = $('#skipOutroRangeVal');
  if (introVal) introVal.textContent = formatSkipRangeVal(intro, false);
  if (outroVal) outroVal.textContent = formatSkipRangeVal(outro, true);
  $('#btnPopoverSkip')?.classList.toggle('active', on && (intro > 0 || outro > 0));
}

function getActivePreviewCache(create = true) {
  const key = state.player.previewCacheKey || state.player.previewUrl;
  if (!key) return null;
  const byUrl = state.player.previewCachesByUrl;
  let map = byUrl.get(key);
  if (map) {
    byUrl.delete(key);
    byUrl.set(key, map);
    return map;
  }
  if (!create) return null;
  map = new Map();
  byUrl.set(key, map);
  while (byUrl.size > 8) {
    const oldestStreamKey = byUrl.keys().next().value;
    byUrl.delete(oldestStreamKey);
  }
  return map;
}

function resetSeekPreview({ keepCache = true } = {}) {
  clearTimeout(state.player.previewTimer);
  state.player.previewTimer = null;
  state.player.previewReqId += 1;
  state.player.previewSeekingReqId = 0;
  if (state.player.previewHls) {
    try {
      state.player.previewHls.destroy();
    } catch {
      // ignore
    }
    state.player.previewHls = null;
  }
  const pv = $('#previewVideo');
  if (pv) {
    try {
      pv.pause();
      pv.removeAttribute('src');
      pv.load();
    } catch {
      // ignore
    }
  }
  if (!keepCache) {
    if (state.player.previewCacheKey) {
      state.player.previewCachesByUrl.delete(state.player.previewCacheKey);
    } else {
      state.player.previewCachesByUrl.clear();
    }
  }
  state.player.previewAttached = false;
  state.player.previewUrl = '';
  state.player.previewCacheKey = '';
  state.player.previewIsHls = false;
  state.player.previewSeekingSec = -1;
  state.player.previewTargetSec = -1;
  state.player.previewDisplayedBucket = -1;
  const previewFrame = $('#seekPreviewFrame');
  if (previewFrame) {
    previewFrame.classList.remove('is-ready', 'is-loading');
    previewFrame.style.removeProperty('--preview-ar');
    previewFrame.style.removeProperty('height');
  }
}

function setSeekPreviewSource(proxyUrl, isHls, rawUrl = '', rawMode = false) {
  state.player.previewUrl = proxyUrl || '';
  state.player.previewIsHls = Boolean(isHls);
  state.player.previewCacheKey = buildPurifyStreamKey(rawUrl || proxyUrl, rawMode);
  state.player.previewDisplayedBucket = -1;
  state.player.previewTargetSec = -1;
}

function ensureSeekPreviewAttached(targetSec) {
  const pv = $('#previewVideo');
  if (!pv || !state.player.previewUrl) return false;
  if (state.player.previewAttached) return true;
  state.player.previewAttached = true;

  if (state.player.previewIsHls && window.Hls && window.Hls.isSupported()) {
    const phls = new window.Hls({
      autoStartLoad: false,
      maxBufferLength: 2,
      maxMaxBufferLength: 4,
      backBufferLength: 0,
      startLevel: 0,
      enableWorker: true,
      fragLoadingTimeOut: 6000,
    });
    state.player.previewHls = phls;
    phls.on(window.Hls.Events.MANIFEST_PARSED, () => {
      if (state.player.previewHls !== phls) return;
      const seekSec = state.player.previewTargetSec >= 0 ? state.player.previewTargetSec : targetSec;
      state.player.previewSeekingReqId = state.player.previewReqId;
      try {
        phls.startLoad(Math.max(0, seekSec - 1));
        pv.currentTime = Math.max(0, seekSec);
      } catch {
        // ignore until ready
      }
    });
    phls.on(window.Hls.Events.ERROR, (_, errData) => {
      if (errData?.fatal && state.player.previewHls === phls) {
        try {
          phls.destroy();
        } catch {
          // ignore
        }
        state.player.previewHls = null;
        state.player.previewAttached = false;
      }
    });
    phls.loadSource(state.player.previewUrl);
    phls.attachMedia(pv);
  } else {
    pv.src = state.player.previewUrl;
    pv.load();
  }
  return true;
}

function drawVideoFrameToCanvas(srcVideo, targetCanvas) {
  if (!srcVideo || !targetCanvas) return 0;
  const vw = srcVideo.videoWidth || 0;
  const vh = srcVideo.videoHeight || 0;
  if (vw <= 0 || vh <= 0 || srcVideo.readyState < 2) return 0;
  const ar = Math.max(1.33, Math.min(2.45, vw / vh));
  const previewFrame = targetCanvas.id === 'seekPreviewCanvas' ? $('#seekPreviewFrame') : null;
  if (previewFrame) {
    previewFrame.style.setProperty('--preview-ar', String(ar));
    previewFrame.style.height = `${Math.round(184 / ar)}px`;
  }
  const cw = 192;
  const ch = Math.max(76, Math.round(cw / ar));
  if (targetCanvas.width !== cw || targetCanvas.height !== ch) {
    targetCanvas.width = cw;
    targetCanvas.height = ch;
  }
  const ctx = targetCanvas.getContext('2d');
  if (!ctx) return 0;
  ctx.fillStyle = '#0a0c12';
  ctx.fillRect(0, 0, cw, ch);
  const scale = Math.max(cw / vw, ch / vh);
  const dw = Math.round(vw * scale);
  const dh = Math.round(vh * scale);
  const dx = Math.round((cw - dw) * 0.5);
  const dy = Math.round((ch - dh) * 0.5);
  try {
    ctx.drawImage(srcVideo, dx, dy, dw, dh);
    return ar;
  } catch {
    return 0;
  }
}

function cachePreviewFrame(key, srcCanvas, arOverride = 0) {
  const cache = getActivePreviewCache(true);
  if (!cache || !srcCanvas) return;
  if (cache.has(key)) cache.delete(key);
  const snap = document.createElement('canvas');
  snap.width = srcCanvas.width || 192;
  snap.height = srcCanvas.height || 108;
  const sctx = snap.getContext('2d');
  if (!sctx) return;
  const ar = arOverride > 0
    ? arOverride
    : Math.max(1.33, Math.min(2.45, snap.width / Math.max(1, snap.height)));
  try {
    sctx.drawImage(srcCanvas, 0, 0);
    cache.set(key, { canvas: snap, ar });
    while (cache.size > 240) {
      const oldestKey = cache.keys().next().value;
      cache.delete(oldestKey);
    }
  } catch {
    // ignore
  }
}

function paintCachedPreviewFrame(key, targetCanvas) {
  const cache = getActivePreviewCache(false);
  const entry = cache?.get(key);
  const snap = entry?.canvas;
  if (!snap || !targetCanvas) return false;
  cache.delete(key);
  cache.set(key, entry);
  const sw = snap.width || 192;
  const sh = snap.height || 108;
  if (targetCanvas.width !== sw || targetCanvas.height !== sh) {
    targetCanvas.width = sw;
    targetCanvas.height = sh;
  }
  const previewFrame = targetCanvas.id === 'seekPreviewCanvas' ? $('#seekPreviewFrame') : null;
  if (previewFrame && sh > 0) {
    const ar = entry.ar || Math.max(1.33, Math.min(2.45, sw / sh));
    previewFrame.style.setProperty('--preview-ar', String(ar));
    previewFrame.style.height = `${Math.round(184 / ar)}px`;
  }
  const ctx = targetCanvas.getContext('2d');
  if (!ctx) return false;
  ctx.drawImage(snap, 0, 0, sw, sh);
  return true;
}

function requestSeekPreviewAt(sec) {
  const frame = $('#seekPreviewFrame');
  const canvas = $('#seekPreviewCanvas');
  if (!frame || !canvas || !Number.isFinite(sec) || sec < 0 || !state.player.previewUrl) return;

  const bucket = Math.round(sec / 2) * 2;
  const cache = getActivePreviewCache(false);
  let hitBucket = null;
  if (cache) {
    if (cache.has(bucket)) {
      hitBucket = bucket;
    } else if (Math.abs(sec - (bucket - 2)) <= 1.2 && cache.has(bucket - 2)) {
      hitBucket = bucket - 2;
    } else if (Math.abs(sec - (bucket + 2)) <= 1.2 && cache.has(bucket + 2)) {
      hitBucket = bucket + 2;
    }
  }
  if (hitBucket != null) {
    clearTimeout(state.player.previewTimer);
    state.player.previewTimer = null;
    state.player.previewReqId += 1;
    state.player.previewSeekingSec = -1;
    state.player.previewTargetSec = -1;
    if (state.player.previewDisplayedBucket === hitBucket && frame.classList.contains('is-ready')) {
      frame.classList.remove('is-loading');
      return;
    }
    if (paintCachedPreviewFrame(hitBucket, canvas)) {
      state.player.previewDisplayedBucket = hitBucket;
      frame.classList.remove('is-loading');
      frame.classList.add('is-ready');
      return;
    }
  }

  if (state.player.previewDisplayedBucket === bucket && frame.classList.contains('is-ready')) {
    return;
  }

  if (Math.abs(sec - getActivePlaybackTime()) <= 1.5 && videoEl.readyState >= 2) {
    const ar = drawVideoFrameToCanvas(videoEl, canvas);
    if (ar) {
      clearTimeout(state.player.previewTimer);
      state.player.previewTimer = null;
      state.player.previewReqId += 1;
      cachePreviewFrame(bucket, canvas, ar);
      state.player.previewDisplayedBucket = bucket;
      frame.classList.remove('is-loading');
      frame.classList.add('is-ready');
      return;
    }
  }

  // Cache miss: immediately hide stale frame beneath opaque skeleton shimmer!
  state.player.previewReqId += 1;
  const myReq = state.player.previewReqId;
  frame.classList.remove('is-ready');
  frame.classList.add('is-loading');
  state.player.previewDisplayedBucket = -1;
  state.player.previewSeekingSec = sec;
  state.player.previewTargetSec = sec;

  clearTimeout(state.player.previewTimer);
  state.player.previewTimer = setTimeout(() => {
    if (myReq !== state.player.previewReqId || !state.player.open || !state.player.previewUrl) return;
    const pv = $('#previewVideo');
    if (!pv) return;
    const wasAttached = state.player.previewAttached;
    if (!ensureSeekPreviewAttached(sec)) return;
    const dur = pv.duration || videoEl.duration || 0;
    const clamped = dur > 0 ? Math.max(0, Math.min(dur - 0.25, sec)) : Math.max(0, sec);
    state.player.previewSeekingSec = clamped;
    state.player.previewTargetSec = clamped;
    state.player.previewSeekingReqId = myReq;
    if (state.player.previewHls && wasAttached) {
      try {
        state.player.previewHls.startLoad(Math.max(0, clamped - 1));
      } catch {
        // ignore
      }
    }
    if (pv.readyState >= 1) {
      if (pv.readyState >= 2 && Math.abs((pv.currentTime || 0) - clamped) < 0.08) {
        const ar = drawVideoFrameToCanvas(pv, canvas);
        if (ar && myReq === state.player.previewReqId) {
          cachePreviewFrame(bucket, canvas, ar);
          state.player.previewDisplayedBucket = bucket;
          frame.classList.remove('is-loading');
          frame.classList.add('is-ready');
        }
      } else {
        try {
          pv.currentTime = clamped;
        } catch {
          // ignore
        }
      }
    }
  }, 75);
}

function resetPopoverIdleTimer() {
  clearTimeout(state.player.popoverIdleTimer);
}

function isTouchPlayerShell() {
  return document.body.classList.contains('biro-mobile') || document.body.classList.contains('biro-ipad');
}

function isPlayerHudBusy() {
  return Boolean(
    state.player.isDraggingSeek ||
      state.player.isHoveringSeek ||
      state.player.isHoveringHud ||
      state.player.isDraggingSplit ||
      state.player.roiDrawActive ||
      state.player.activePopover ||
      isMobilePopoverOpen() ||
      $('#playerToolsFold')?.classList.contains('is-open') ||
      $('#theaterSidePanel')?.classList.contains('is-open') ||
      !$('#seekTooltip')?.classList.contains('hidden')
  );
}

function bumpHud({ delayMs = null } = {}) {
  const stage = $('#playerStage');
  if (!stage) return;
  stage.classList.remove('hud-hidden');
  clearTimeout(state.player.hudTimer);
  clearTimeout(state.player.hudLeaveTimer);
  if (isPlayerHudBusy()) return;
  const hideDelay = Number.isFinite(delayMs) && delayMs > 0
    ? delayMs
    : (isTouchPlayerShell() ? 3800 : 2200);
  state.player.hudTimer = setTimeout(() => {
    if (state.player.open && !isActivePlaybackPaused() && !isPlayerHudBusy()) {
      $('#playerToolsFold')?.classList.remove('is-open');
      stage.classList.add('hud-hidden');
    }
  }, hideDelay);
}

function closeAllPopovers() {
  clearTimeout(state.player.popoverIdleTimer);
  if (state.player.activePopover) {
    state.player.lastPopoverCloseTs = Date.now();
  }
  state.player.activePopover = null;
  $$('.player-popover').forEach((el) => el.classList.remove('is-open'));
  $$('[data-open-popover]').forEach((btn) => btn.classList.remove('active'));
  updatePlayerEnhancementButtons();
  if (state.player.open) bumpHud();
}

function togglePopover(name) {
  // Normalize legacy 'color' shortcut (L key) to unified slim Quality & Audio workbench
  if (name === 'color') name = 'ai';
  if (name === 'episodes' && !document.body.classList.contains('biro-mobile') && !getActivePanSouStreamMeta()) {
    const eps = state.player.detail?.episodes || [];
    if (eps.length > 0) {
      closeAllPopovers();
      toggleTheaterSidePanel();
      return;
    }
  }
  if (state.player.activePopover === name) {
    closeAllPopovers();
    return;
  }
  clearTimeout(state.player.popoverIdleTimer);
  $$('.player-popover').forEach((el) => el.classList.remove('is-open'));
  $$('[data-open-popover]').forEach((btn) => btn.classList.remove('active'));

  const map = {
    ai: '#popoverAi',
    decode: '#popoverDecode',
    tracks: '#popoverTracks',
    purify: '#popoverPurify',
    danmaku: '#popoverDanmaku',
    skip: '#popoverSkip',
    more: '#popoverMore',
    quality: '#popoverQuality',
    speed: '#popoverSpeed',
    episodes: '#popoverEpisodes',
  };
  const pop = $(map[name]);
  if (!pop) return;
  const now = performance.now();
  if (isWindowsDesktop() && (!state.aiStatus || now - (state._lastAiStatusAt || 0) > 3000)) {
    state._lastAiStatusAt = now;
    fetchAiStatus().then(() => {
      if (name === 'ai') syncEnhancementUi();
      else if (name === 'decode') syncDecodeRouteUi();
      else if (name === 'tracks') syncTracksUi();
    });
  }
  if (name === 'ai') {
    syncEnhancementUi();
  } else if (name === 'purify') {
    syncPurifyUi();
  } else if (name === 'decode') {
    Promise.all([probeCodecCapabilities(), fetchHwDecodeMatrix()]).then(() => syncDecodeRouteUi());
    syncDecodeRouteUi();
  } else if (name === 'tracks') {
    syncTracksUi();
  } else if (name === 'skip') {
    syncSkipPopoverUi();
  } else if (name === 'danmaku') {
    syncDanmakuSettingsUi();
  } else if (name === 'more') {
    syncMoreToolsUi();
  }
  state.player.activePopover = name;
  pop.classList.add('is-open');
  $(`[data-open-popover="${name}"]`)?.classList.add('active');
  updatePlayerEnhancementButtons();
  $('#playerStage').classList.remove('hud-hidden');
  clearTimeout(state.player.hudTimer);
  resetPopoverIdleTimer();
}

function showCenterFeedback(isPlaying) {
  const el = $('#centerFeedback');
  if (!el) return;
  el.innerHTML = isPlaying ? SVG_PLAY_LG : SVG_PAUSE;
  el.classList.remove('hidden');
  el.style.animation = 'none';
  void el.offsetWidth;
  el.style.animation = '';
  clearTimeout(el._t);
  el._t = setTimeout(() => el.classList.add('hidden'), 540);
}

function syncPlayPauseIcons() {
  // A precision seek hold preserves the user's existing logical playing intent.
  const paused = ownedCardRuntime?.isPreciseHolding()?false:isActivePlaybackPaused();
  $('#playPauseBtn')?.classList.toggle('is-paused', paused);
  syncPipWindowState();
  refreshMobilePlayerUi();
}

let volActiveTimer = null;
let volOsdTimer = null;

function getEffectivePlayerVolume() {
  if (typeof window.BiroAndroidBridge?.getSystemVolume === 'function') {
    if (typeof state.player.virtualVolume === 'number' && Number.isFinite(state.player.virtualVolume)) {
      return Math.max(0, Math.min(1, state.player.virtualVolume));
    }
    try {
      const sys = Number(window.BiroAndroidBridge.getSystemVolume());
      if (Number.isFinite(sys) && sys >= 0 && sys <= 1) return sys;
    } catch {}
  }
  const iosVolBridge = window.__BIRO_NATIVE__?.setSystemVolume ? window.__BIRO_NATIVE__ : window.BiroIosBridge;
  if (typeof iosVolBridge?.setSystemVolume === 'function') {
    if (typeof state.player.virtualVolume === 'number' && Number.isFinite(state.player.virtualVolume)) {
      return Math.max(0, Math.min(1, state.player.virtualVolume));
    }
    const sys = Number(window.__biroSystemVolume);
    if (Number.isFinite(sys) && sys >= 0 && sys <= 1) return sys;
  }
  if (typeof state.player.virtualVolume === 'number' && Number.isFinite(state.player.virtualVolume) && state.player.softwareVolumeActive) {
    return Math.max(0, Math.min(1, state.player.virtualVolume));
  }
  return Math.max(0, Math.min(1, videoEl.volume ?? 0.85));
}

function setEffectivePlayerVolume(nextVol, { expandControl = false, showOsd = true, persist = false } = {}) {
  const clamped = Math.max(0, Math.min(1, Math.round(Number(nextVol) * 100) / 100));
  const isMuted = clamped <= 0.001;
  state.player.virtualVolume = clamped;
  const iosVolBridge = window.__BIRO_NATIVE__?.setSystemVolume ? window.__BIRO_NATIVE__ : window.BiroIosBridge;
  if (typeof iosVolBridge?.setSystemVolume === 'function') {
    window.__biroSystemVolume = clamped;
    try { iosVolBridge.setSystemVolume(clamped); } catch {}
    videoEl.muted = isMuted;
  } else if (typeof window.BiroAndroidBridge?.setSystemVolume === 'function') {
    try { window.BiroAndroidBridge.setSystemVolume(clamped); } catch {}
    videoEl.muted = isMuted;
  } else {
    videoEl.volume = clamped;
    videoEl.muted = isMuted;
    // iOS/iPadOS Safari & read-only WebKit ignore HTMLMediaElement.volume writes:
    // detect read-only volume and fall back cleanly to Web Audio GainNode attenuation!
    if (!isMuted && Math.abs(videoEl.volume - clamped) > 0.04) {
      state.player.softwareVolumeActive = true;
      try { audioDsp.setMasterVolume(clamped); } catch {}
    } else if (state.player.softwareVolumeActive) {
      try { audioDsp.setMasterVolume(1.0); } catch {}
      state.player.softwareVolumeActive = false;
    }
  }
  if (isEmbeddedNativeActive()) {
    mpvRemote.setVolume(Math.round(clamped * 100)).catch(() => {});
    mpvRemote.setMuted(isMuted).catch(() => {});
  }
  if (persist) {
    saveUiPrefs({ volume: clamped, muted: isMuted });
  }
  syncVolumeIcons({ expandControl, showOsd });
  return clamped;
}

function syncVolumeIcons({ expandControl = false, showOsd = false } = {}) {
  const rawVol = getEffectivePlayerVolume();
  const muted = videoEl.muted || rawVol <= 0.001;
  const effVol = muted ? 0 : Math.max(0, Math.min(1, rawVol));
  const pct = Math.round(effVol * 100);
  const stateCls = muted ? 'vol-muted' : pct <= 45 ? 'vol-low' : 'vol-high';

  const applySvgState = (svg) => {
    if (!svg) return;
    svg.classList.remove('vol-muted', 'vol-low', 'vol-high');
    svg.classList.add(stateCls);
  };
  applySvgState($('#volSvg'));
  applySvgState($('#volOsdSvg'));

  const slider = $('#volumeSlider');
  if (slider) slider.value = String(effVol);
  const fill = $('#volTrackFill');
  if (fill) fill.style.height = `${pct}%`;
  const thumb = $('#volThumb');
  if (thumb) thumb.style.bottom = `${pct}%`;
  const pctEl = $('#volPct');
  if (pctEl) pctEl.textContent = muted ? '静音' : `${pct}%`;

  const osdFill = $('#volOsdFill');
  if (osdFill) osdFill.style.width = `${pct}%`;
  const osdPct = $('#volOsdPct');
  if (osdPct) osdPct.textContent = muted ? '静音' : `${pct}%`;
  syncPipWindowState();
  if (isTouchPlayerShell()) refreshMobilePlayerUi();

  if (expandControl) {
    const grp = $('#volGroup');
    if (grp) {
      grp.classList.add('is-active');
      clearTimeout(volActiveTimer);
      volActiveTimer = setTimeout(() => grp.classList.remove('is-active'), 1350);
    }
  }

  if (showOsd && state.player.open) {
    const osd = $('#volumeOsd');
    if (osd) {
      osd.classList.add('is-visible');
      clearTimeout(volOsdTimer);
      volOsdTimer = setTimeout(() => osd.classList.remove('is-visible'), 1050);
    }
  }
}

function adjustVolumeBy(delta, { expandControl = true, showOsd = true } = {}) {
  const base = videoEl.muted ? 0 : getEffectivePlayerVolume();
  const next = Math.max(0, Math.min(1, Math.round((base + delta) * 100) / 100));
  setEffectivePlayerVolume(next, { expandControl, showOsd, persist: true });
  bumpHud();
}

function isActiveMediaAnime() {
  const item = state.player.detail?.item;
  if (!item) return false;
  if (item.kind === 'anime') return true;
  const sub = String(item.sub_category || '');
  if (/动漫|国漫|日漫|番剧|动画/.test(sub)) return true;
  return Array.isArray(item.genres) && item.genres.some((g) => /动漫|动画|番剧/.test(String(g)));
}

function mapSrModeToIntent(mode) { return superResIntent(mode); }

// Release gate: only the measured original native FSR release mode passed
// quality so far. A verified package alone is not a model-execution/quality pass.
// The user chooses clean 2D animation for this source only. Never silently infer the
// content type, use a saved preference, or carry opt-in to a later playback generation.
function spanChoiceKey(){const key=getSelectedStreamKey();return state.player.open&&key?JSON.stringify([state.player.streamLoadId,key]):'';}
function currentSpanChoice(){const key=spanChoiceKey();return Boolean(key&&state.player._r73ManualSpanSource===key);}
const isExactArtMode=m=>m==='artcnn_dml_c4f16'||m==='artcnn_dml_c4f32';
function currentArtChoice(mode){const key=spanChoiceKey();return Boolean(key&&isExactArtMode(mode)&&state.player._artManualChoice?.key===key&&state.player._artManualChoice?.mode===mode);}
function confirmedCurrentArtObservation(native){
  const m=native?.observedSuperRes,rt=native?.runtime;
  if(native?.running!==true||native.embedded!==true||!isExactArtMode(m)||!currentArtChoice(m)||rt?.confirmed!==true||rt.art_relaunch_source_verified!==true||rt.observed_super_res!==m||rt.video_out_w!==640||rt.video_out_h!==360||!Array.isArray(rt.active_vf)||rt.active_vf.length!==1)return null;
  const vf=rt.active_vf[0],file=String(vf?.params?.file||'').replace(/\\/g,'/');
  return vf?.name==='vapoursynth'&&vf.enabled===true&&file.endsWith('/'+m+'.vpy')&&vf.params?.['user-data']==='biro-color-v1-1-1'?m:null;
}
// Prior *requested intent* only. Never carry this across source/session or
// use it as actual native renderer evidence. This snapshot is made only by
// the user's explicit advanced-mode control, not an automatic preset.
function rememberArtPrior(requested){
  if(!isExactArtMode(requested)){state.player._artRequestPrior=null;return;}
  const n=mpvRemote?.getState?.();const load=state.player.streamLoadId,source=getSelectedStreamKey(),session=n?.session?.session_id;
  const prev=state.player.enhancement?.super_res,key=spanChoiceKey();
  state.player._artRequestPrior=Number.isSafeInteger(load)&&load>0&&source&&session&&n.running&&n.embedded&&ADVANCED_SR_KEYS.includes(prev)&&key?{
    requested,load,source,session,prev,key,prevObserved:n.runtime?.confirmed===true?n.runtime.observed_super_res||null:null,
    prevArt:currentArtChoice(prev)?{key,mode:prev}:null,
    prevSpan:prev==='span_onnx'&&currentSpanChoice()?key:null
  }:null;
}
function restoreArtPriorIfPreserved(res,requested,load,source,session){
  const p=state.player._artRequestPrior,n=mpvRemote?.getState?.();
  if(res?.preserve_original!==true||!p||!isExactArtMode(requested)||p.requested!==requested||p.load!==load||p.source!==source||
    p.session!==session||!currentPlayback(load)||state.player.enhancement?.super_res!==requested||getSelectedStreamKey()!==source||spanChoiceKey()!==p.key||
    !n?.running||!n.embedded||n.session?.session_id!==session)return false;
  const actual=n.runtime?.confirmed===true?n.runtime.observed_super_res||null:null;
  if(actual&&(p.prevObserved?actual!==p.prevObserved:actual!==p.prev))return false;
  // This reverts the user's failed request, not a renderer state. Do not
  // invoke the pipeline or set observed output, dimensions, clock or badge.
  state.player.enhancement.super_res=p.prev;
  state.player._artManualChoice=p.prevArt;
  state.player._r73ManualSpanSource=p.prevSpan;
  state.player._artRequestPrior=null;
  syncEnhancementUi();refreshMobilePlayerUi();
  return true;
}
function spanSourceHint(){const s=getConfirmedMediaSpecs();return Number.isInteger(s.width)&&s.width>0&&Number.isInteger(s.height)&&s.height>0?{width:s.width,height:s.height}:null;}
const VALIDATED_NATIVE_SR_MODES=Object.freeze([
  'fsr_easu','cas_light','rtx_vsr','art_cnn_c4_f16','art_cnn_c4_f32',
  'anime4k_small','anime4k_medium','anime4k_large',
  'span_onnx','real_esrgan_onnx','artcnn_dml_c4f16','artcnn_dml_c4f32'
]);
const VALIDATED_NATIVE_INTERP_MODES=Object.freeze(['rife_v4_25_lite','rife_v4_26_heavy']);
function isRifeInterpMode(mode) {
  return mode === 'rife_v4_25_lite' || mode === 'rife_v4_26_heavy' || mode === 'rife_lite_half_scale' || mode === 'rife_60fps';
}
function getAdvancedModeState(field,key){
  const ai=state.aiStatus||{},enh=state.player.enhancement||{},platform=getPlatformRuntime();
  const native=mpvRemote?.isEmbedded()?mpvRemote.getState():null;
  const nativeReady=canUseEmbeddedNativeMpv()&&!nativeRecoveryBlockedForCurrentSource()&&!currentPurifyCompatLease();
  const specs=getConfirmedMediaSpecs();const rect=$('#playerStage')?.getBoundingClientRect();
  const ratio=Number(window.devicePixelRatio)||1,wt=webgl?.getTelemetry?.()||{};
  const softwareReady=!isWebCodecsActive()&&!native&&Boolean(webgl?.active||webgl?.gl&&!webgl.gl.isContextLost?.());
  const h=getL4HardwareState();const quarantine={};
  for(const k of ADVANCED_SR_KEYS){const why=nativeQuarantineReason('super_res',k);if(why)quarantine[`super_res:${k}`]=why;}
  for(const k of ADVANCED_INTERP_KEYS){const why=nativeQuarantineReason('interp',k);if(why)quarantine[`interp:${k}`]=why;}
  const nativeObserved=native?(native.observedSuperRes||null):null;
  const nativeObservedInterp=native?(native.observedInterp||null):null;
  const result=advancedModeState(field,key,{open:state.player.open,sr:enh.super_res,interp:enh.interp,
    loading:Boolean(state.player.isLoadingSource),pending:Boolean(state.player.isLoadingSource||native?.renderReconfigPending),width:specs.width,height:specs.height,
    outputWidth:rect?.width>0?Math.round(rect.width*ratio):null,outputHeight:rect?.height>0?Math.round(rect.height*ratio):null,
    touch:isTouchPlayerShell(),reduceWork:platform.reduceBackgroundWork,nativeReady,
    nativePackReady:ai.mpv_gpu_ready===true,
    nativeFsrVerified:nativeReady&&ai.mpv_gpu_ready===true,softwareReady,
    observed:native?nativeObserved:wt.effectiveSrMode,observedInterp:native?nativeObservedInterp:wt.effectiveInterp,
    l4Eligible:h.l4Eligible,rtxSupported:Boolean(webgl?.isNvidiaWebGL||state.hardware?.supports_rtx_video),
    verifiedNativeSr:VALIDATED_NATIVE_SR_MODES,
    artCandidateModes:Array.isArray(ai.artcnn_manual_verified_modes)?ai.artcnn_manual_verified_modes.filter(isExactArtMode):[],
    r73Policy:ai.r73_realtime_policy,verifiedNativeInterp:VALIDATED_NATIVE_INTERP_MODES,quarantine,
    assetReady:{fsr_easu:ai.mpv_gpu_ready===true,cas_light:ai.mpv_gpu_ready===true,rtx_vsr:ai.mpv_gpu_ready===true,
      artcnn_dml_c4f16:ai.artcnn_dml_f16_deployed===true,artcnn_dml_c4f32:ai.artcnn_dml_f32_deployed===true,
      art_cnn_c4_f16:ai.shaders_pro_ready===true,art_cnn_c4_f32:ai.shaders_pro_ready===true,
      anime4k_small:ai.shaders_pro_ready===true,anime4k_medium:ai.shaders_pro_ready===true,anime4k_large:ai.shaders_pro_ready===true,
      span_onnx:ai.l4_span_ready===true,real_esrgan_onnx:ai.l4_realesrgan_ready===true,animejanai_onnx:ai.l4_animejanai_ready===true,
      rife_v4_25_lite:Boolean(ai.rife_lite_ready||ai.rife_425_lite_ready),rife_v4_26_heavy:Boolean(ai.rife_heavy_ready||ai.rife_426_heavy_ready)}});
  if(key==='off'&&nativeRecoveryBlockedForCurrentSource())return {...result,retryable:true,reason:'当前原生线路已隔离，可手动重新验证'};
  return result;
}
function syncAdvancedModeUi(){
  let retryable=false,selectedReason='';
  for(const [field,selector,attr] of [['super_res','#advancedSrModeRow [data-sr-mode]','srMode'],['interp','#advancedInterpModeRow [data-interp-mode]','interpMode']]){
    $$(selector).forEach(b=>{const v=getAdvancedModeState(field,b.dataset[attr]);retryable ||= Boolean(v.retryable);
      const lit=Boolean(v.selected);
      // Keep pack-locked buttons clickable so clicking them prompts the user to jump to pack download!
      b.disabled=Boolean(v.pending||(!v.enabled&&!v.needPack&&b.dataset[attr]==='animejanai_onnx'));
      b.classList.toggle('active',lit);
      b.classList.toggle('pack-locked',!v.enabled);
      b.setAttribute('aria-pressed',String(lit));
      b.setAttribute('aria-disabled',String(!v.enabled||v.pending));
      const reason=v.reason||'';
      b.title=reason;
      if(v.selected&&reason){selectedReason=reason;}
    });
  }
  const retry=$('#advancedModeRetryRow');if(retry)retry.hidden=!retryable;
  const info=$('#advancedModeState');if(info)info.textContent=selectedReason||'按已启用的拓展包与显卡能力自动解锁';
}
function requestAdvancedMode(field,key){
  const v=getAdvancedModeState(field,key);
  if(!v.enabled||v.pending){
    if(v.needPack){
      const label=field==='super_res'?(SR_LABELS[key]||key):(INTERP_LABELS[key]||key);
      promptRequiredPack(v.needPack,label,v.reason||'');
      return false;
    }
    if(v.reason)showGestureToast(v.reason,2100);
    return false;
  }
  if(!['super_res','interp'].includes(field))return false;
  state.player._advancedDefaultDeferred=false;
  if(field==='super_res')state.player._r73ManualSpanSource=key==='span_onnx'?spanChoiceKey():null;
  if(field==='super_res')state.player._artManualChoice=isExactArtMode(key)?{key:spanChoiceKey(),mode:key}:null;
  state.player.enhancement[field]=key;
  applyEnhancementPipeline();refreshMobilePlayerUi();
  showGestureToast(key==='off'?'已关闭':`已切换 ${field==='super_res'?(SR_LABELS[key]||key):(INTERP_LABELS[key]||key)}`,1700);
  return true;
}

function flagshipAssetReady(mode, ai = state.aiStatus || {}) {
  switch (normalizeFlagshipModel(mode)) {
    case 'span_onnx': return ai.l4_span_ready === true;
    case 'real_esrgan_onnx': return ai.l4_realesrgan_ready === true;
    case 'animejanai_onnx': return ai.l4_animejanai_ready === true;
    default: return ai.l4_span_ready === true || ai.l4_realesrgan_ready === true || ai.artcnn_dml_f32_deployed === true || ai.artcnn_dml_f16_deployed === true;
  }
}

function flagshipUnavailableReason(mode, ai = state.aiStatus || {}) {
  if (!ai.mpv_gpu_ready) return 'native-mpv-gpu';
  if (!flagshipAssetReady(mode, ai)) return 'ai-sr-rife-dml';
  if (!getL4HardwareState().l4Eligible) return 'hardware';
  return '';
}

function resolveSrIntentToMode(intent) {
  if (intent === 'off') return 'off';
  if (intent === 'fsr' || intent === 'sharpen') return 'fsr_easu';
  const isTouch = isTouchPlayerShell();
  const isPhone = document.body.classList.contains('biro-mobile') && !document.body.classList.contains('biro-ipad');
  const isAnime = isActiveMediaAnime();
  const hasNvidiaRtx = Boolean(webgl.isNvidiaWebGL || state.hardware?.supports_rtx_video);
  if (isPhone) return 'fsr_easu';
  if (intent === 'cinema') {
    if (isTouch) return 'art_cnn_c4_f16';
    return hasNvidiaRtx ? 'rtx_vsr' : 'art_cnn_c4_f32';
  }
  if (intent === 'anime') {
    if (isTouch) return 'anime4k_medium';
    return 'anime4k_large';
  }
  if (intent === 'flagship' || intent === 'rtx') {
    if (isTouch) return isAnime ? 'anime4k_medium' : 'art_cnn_c4_f16';
    const ai = state.aiStatus || {};
    const pref = normalizeFlagshipModel(state.settings.flagshipModel);
    if (pref === 'span_onnx') return ai.l4_span_ready ? 'span_onnx' : 'span_onnx';
    if (pref === 'real_esrgan_onnx') return ai.l4_realesrgan_ready ? 'real_esrgan_onnx' : 'real_esrgan_onnx';
    if (ai.l4_span_ready) return 'span_onnx';
    if (ai.l4_realesrgan_ready) return 'real_esrgan_onnx';
    if (ai.artcnn_dml_f32_deployed) return 'artcnn_dml_c4f32';
    if (ai.artcnn_dml_f16_deployed) return 'artcnn_dml_c4f16';
    return 'span_onnx';
  }
  return 'off';
}

function updatePlayerEnhancementButtons() {
  const enh = state.player.enhancement;
  const srOn = enh.super_res !== 'off';
  const interpOn = enh.interp !== 'off';
  const colorOn =
    enh.lut !== 'none' ||
    enh.hdr_mode !== 'auto_passthrough' ||
    enh.audio_dsp !== 'native';
  const aiBtn = $('#btnPopoverAi');
  if (aiBtn) {
    const intent = mapSrModeToIntent(enh.super_res);
    const intentLabel =
      intent === 'fsr'
        ? '轻量通用'
        : intent === 'cinema'
          ? '实拍影院'
          : intent === 'anime'
            ? '动漫专线'
            : '旗舰 AI';
    if (srOn && interpOn) aiBtn.textContent = '✦ 超分 · 补帧';
    else if (srOn) aiBtn.textContent = `✦ ${intentLabel}`;
    else if (interpOn) aiBtn.textContent = `✦ ${INTERP_LABELS[enh.interp] || '补帧'}`;
    else if (enh.lut !== 'none') aiBtn.textContent = `✦ ${LUT_LABELS[enh.lut] || '画质'}`;
    else aiBtn.textContent = '✦ 画质';
    aiBtn.classList.toggle('active', srOn || interpOn || colorOn || state.player.activePopover === 'ai');
  }

  // Quality button superscript micro-badge (FSR / RTX / 影院 / 动漫 / AI)
  const srBadge = $('#qualitySrBadge');
  if (srBadge) {
    srBadge.classList.toggle('hidden', !srOn);
    if (srOn) {
      srBadge.textContent =
        enh.super_res === 'fsr_easu' || enh.super_res === 'cas_light'
          ? 'FSR'
          : enh.super_res === 'rtx_vsr'
            ? 'RTX'
            : enh.super_res === 'anime4k_large' || enh.super_res === 'anime4k_medium' || enh.super_res === 'anime4k_small'
              ? '动漫'
              : isL4SuperRes(enh.super_res)
                ? 'AI'
                : '影院';
    }
  }

  const p = enh.purify || {};
  const wmActive = p.watermark_mode && p.watermark_mode !== 'off';
  const purActive = Boolean(wmActive || (p.fallback_rois?.length || 0) > 0);
  const adSkipped = (state.player.adCleanStats?.removed || 0) > 0;
  $('#purifyActiveDot')?.classList.toggle('hidden', !(purActive || adSkipped));
  $('#morePurifyDot')?.classList.toggle('hidden', !purActive);
  const morePurSum = $('#morePurifySummary');
  if (morePurSum) {
    morePurSum.textContent = wmActive
      ? `${PURIFY_WM_LABELS[p.watermark_mode] || '智能去水印'} ›`
      : (p.fallback_rois?.length || 0) > 0
        ? '手动框选 ›'
        : p.clean_hls_ads === true
          ? '广告过滤 ›'
          : '已关闭 ›';
  }
  const routeKey = normalizeDecodeRouteKey(state.player.decodeRoute || 'auto');
  const shortDecode =
    routeKey === 'auto'
      ? '智能最优'
      : routeKey === 'hls_mse' || routeKey === 'browser_native' || routeKey === 'hls_compat'
        ? '内置硬解'
        : routeKey === 'mpv_vulkan' || routeKey === 'mpv_d3d11' || routeKey === 'mpv_sw'
          ? '原生 mpv'
          : '兼容软解';
  if ($('#moreDecodeSummary')) $('#moreDecodeSummary').textContent = `${shortDecode} ›`;
}

const PURIFY_WM_LABELS = {
  off: '关闭',
  auto_temporal: '智能去水印',
  alpha_deblend: '物理逆混合',
};

// ==================== Unified Device-Tier Governance (PC Native mpv / iPad / Phone) ====================
function getPurifyDeviceTier() {
  const isIpad = document.body.classList.contains('biro-ipad');
  const isPhone = document.body.classList.contains('biro-mobile') && !isIpad;
  const isDesktopWin = isWindowsDesktop() && !isIpad && !isPhone;
  const hasBackend = !window.__BIRO_STATIC_WEB__;

  if (isPhone) {
    return {
      tier: 'phone',
      label: '手机轻量逆混合',
      badge: '局部校正 · 功耗以实测为准',
      allowAlphaDeblend: true,
      allowManualRoi: false,
      allowOfflineExport: false,
      allowConcurrentSr: false,
      maxAlphaSamples: 12,
      minAlphaSamples: 6,
      modes: [
        { id: 'off', label: '关闭' },
        { id: 'alpha_deblend', label: '物理逆混合' },
      ],
    };
  }
  if (isIpad) {
    return {
      tier: 'ipad',
      label: 'iPad 物理逆混合',
      badge: '触控框选',
      allowAlphaDeblend: true,
      allowManualRoi: true,
      allowOfflineExport: false,
      allowConcurrentSr: true,
      maxAlphaSamples: 16,
      minAlphaSamples: 7,
      modes: [
        { id: 'off', label: '关闭' },
        { id: 'alpha_deblend', label: '物理逆混合' },
      ],
    };
  }
  return {
    tier: 'pc_native',
    label: isDesktopWin && canUseEmbeddedNativeMpv() ? '原生 mpv 实时净化' : 'PC 智能净化',
    badge: isDesktopWin && canUseEmbeddedNativeMpv() ? 'OCR + 零拷贝着色器' : 'WebGL2 实时修复',
    allowAlphaDeblend: true,
    allowManualRoi: true,
    allowOfflineExport: hasBackend && isDesktopWin,
    allowConcurrentSr: true,
    maxAlphaSamples: 20,
    minAlphaSamples: 8,
    modes: [
      { id: 'off', label: '关闭' },
      { id: 'auto_temporal', label: '智能去水印' },
      { id: 'alpha_deblend', label: '物理逆混合' },
    ],
  };
}

// ==================== Look-Ahead OCR Watermark Pre-Scanner & Timeline Cache ====================

const PURIFY_TIMELINE_STORAGE_KEY = 'cinema_purify_timeline_v5';
const PURIFY_TIMELINE_MAX_STREAMS = 40;
const PURIFY_BUCKET_SEC = 2.0;
const PURIFY_GATE_W = 640;
const PURIFY_GATE_H = 360;

let purifyGateCanvas = null;
let purifyGateCtx = null;
let purifyOcrCanvas = null;
let purifyOcrCtx = null;

function toPurifyBucket(sec) {
  return Math.max(0, Math.floor(Math.max(0, Number(sec) || 0) / PURIFY_BUCKET_SEC));
}

function bucketToSec(bucket) {
  return Number((Math.max(0, bucket) * PURIFY_BUCKET_SEC + 0.5).toFixed(2));
}

function buildPurifyStreamKey(rawUrl, rawMode = false) {
  const mediaId = state.player.detail?.item?.id || '';
  const epIdx = state.player.episodeIdx ?? 0;
  let normUrl = String(rawUrl || '').trim();
  try {
    const u = new URL(normUrl, window.location.origin);
    normUrl = `${u.hostname}${u.pathname}`;
  } catch {
    normUrl = normUrl.split('?')[0].split('#')[0];
  }
  return `${mediaId}|e${epIdx}|${rawMode ? 'r' : 'c'}|${normUrl.slice(-96)}`;
}

function sanitizeOcrBoxes(boxes) {
  if (!Array.isArray(boxes)) return [];
  const out = [];
  for (const b of boxes) {
    if (!b || typeof b !== 'object') continue;
    let x0 = Number(b.x0);
    let y0 = Number(b.y0);
    let x1 = Number(b.x1);
    let y1 = Number(b.y1);
    if (![x0, y0, x1, y1].every(Number.isFinite)) continue;
    x0 = Math.max(0, Math.min(0.99, x0));
    y0 = Math.max(0, Math.min(0.99, y0));
    x1 = Math.max(x0 + 0.01, Math.min(1, x1));
    y1 = Math.max(y0 + 0.01, Math.min(1, y1));
    out.push({ x0, y0, x1, y1, text: String(b.text || '').trim() });
    if (out.length >= 6) break;
  }
  return out;
}

function loadPurifyTimelineCache(streamKey) {
  if (!streamKey) return { scanned: new Set(), intervals: [] };
  const store = loadLocalJson(PURIFY_TIMELINE_STORAGE_KEY, {});
  const entry = store && typeof store === 'object' ? store[streamKey] : null;
  if (!entry || typeof entry !== 'object') return { scanned: new Set(), intervals: [] };
  const scanned = new Set(
    Array.isArray(entry.scannedBuckets)
      ? entry.scannedBuckets.filter((n) => Number.isInteger(n) && n >= 0)
      : []
  );
  const intervals = Array.isArray(entry.intervals)
    ? entry.intervals
        .filter((iv) => iv && Number.isFinite(iv.startSec) && Number.isFinite(iv.endSec) && iv.endSec >= iv.startSec)
        .map((iv) => ({
          startSec: Math.max(0, Number(iv.startSec)),
          endSec: Math.max(0, Number(iv.endSec)),
          boxes: sanitizeOcrBoxes(iv.boxes),
          text: String(iv.text || '').trim(),
        }))
        .filter((iv) => iv.boxes.length > 0)
        .sort((a, b) => a.startSec - b.startSec)
    : [];
  return { scanned, intervals };
}

function savePurifyTimelineCache(streamKey, timeline) {
  if (!streamKey || !timeline) return;
  const rawStore = loadLocalJson(PURIFY_TIMELINE_STORAGE_KEY, {});
  const store = rawStore && typeof rawStore === 'object' ? { ...rawStore } : {};
  store[streamKey] = {
    updatedAt: Date.now(),
    scannedBuckets: Array.from(timeline.scanned || [])
      .filter((n) => Number.isInteger(n) && n >= 0)
      .sort((a, b) => a - b)
      .slice(-600),
    intervals: (timeline.intervals || []).slice(0, 80).map((iv) => ({
      startSec: Number(iv.startSec.toFixed(2)),
      endSec: Number(iv.endSec.toFixed(2)),
      boxes: sanitizeOcrBoxes(iv.boxes),
      text: String(iv.text || '').trim(),
    })),
  };
  const keys = Object.keys(store);
  if (keys.length > PURIFY_TIMELINE_MAX_STREAMS) {
    keys
      .sort((a, b) => Number(store[b]?.updatedAt || 0) - Number(store[a]?.updatedAt || 0))
      .slice(PURIFY_TIMELINE_MAX_STREAMS)
      .forEach((oldKey) => {
        delete store[oldKey];
      });
  }
  saveLocalJson(PURIFY_TIMELINE_STORAGE_KEY, store);
  state.player.purifyScannedUnsaved = 0;
}

function mergeOcrBoxLists(listA, listB) {
  const merged = sanitizeOcrBoxes(listA);
  for (const nb of sanitizeOcrBoxes(listB)) {
    let matched = false;
    for (let i = 0; i < merged.length; i++) {
      const eb = merged[i];
      const ix0 = Math.max(eb.x0, nb.x0);
      const iy0 = Math.max(eb.y0, nb.y0);
      const ix1 = Math.min(eb.x1, nb.x1);
      const iy1 = Math.min(eb.y1, nb.y1);
      const inter = Math.max(0, ix1 - ix0) * Math.max(0, iy1 - iy0);
      const areaA = Math.max(1e-5, (eb.x1 - eb.x0) * (eb.y1 - eb.y0));
      const areaB = Math.max(1e-5, (nb.x1 - nb.x0) * (nb.y1 - nb.y0));
      const iou = inter / Math.max(1e-5, areaA + areaB - inter);
      const overlapRatio = inter / Math.max(1e-5, Math.min(areaA, areaB));
      if (iou > 0.40 || overlapRatio > 0.65) {
        merged[i] = {
          x0: Math.min(eb.x0, nb.x0),
          y0: Math.min(eb.y0, nb.y0),
          x1: Math.max(eb.x1, nb.x1),
          y1: Math.max(eb.y1, nb.y1),
          text: nb.text.length >= eb.text.length ? nb.text : eb.text,
        };
        matched = true;
        break;
      }
    }
    if (!matched && merged.length < 6) merged.push(nb);
  }
  return merged;
}

function boxesShareRegion(listA, listB) {
  for (const a of listA || []) {
    for (const b of listB || []) {
      const ix0 = Math.max(a.x0, b.x0);
      const iy0 = Math.max(a.y0, b.y0);
      const ix1 = Math.min(a.x1, b.x1);
      const iy1 = Math.min(a.y1, b.y1);
      const inter = Math.max(0, ix1 - ix0) * Math.max(0, iy1 - iy0);
      const areaA = Math.max(1e-5, (a.x1 - a.x0) * (a.y1 - a.y0));
      const areaB = Math.max(1e-5, (b.x1 - b.x0) * (b.y1 - b.y0));
      if (inter / Math.max(1e-5, Math.min(areaA, areaB)) > 0.35) return true;
    }
  }
  return false;
}

function mergePurifyInterval(timeline, newIv) {
  if (!timeline || !newIv) return;
  const boxes = sanitizeOcrBoxes(newIv.boxes);
  if (!boxes.length) return;
  let startSec = Math.max(0, Number(newIv.startSec) || 0);
  let endSec = Math.max(startSec + 0.5, Number(newIv.endSec) || startSec + 2);
  let mergedBoxes = boxes;
  let text = String(newIv.text || '').trim();
  let cleanRef = newIv.cleanRef?.canvas && newIv.cleanRef?.box ? newIv.cleanRef : null;
  const kept = [];

  for (const iv of timeline.intervals || []) {
    // Bridge matching-position watermark intervals up to 4.5s apart so brief bright flashes NEVER cause dropouts!
    const bridgeGap = boxesShareRegion(iv.boxes, mergedBoxes) ? 4.5 : 1.4;
    if (iv.startSec <= endSec + bridgeGap && startSec <= iv.endSec + bridgeGap) {
      startSec = Math.min(startSec, iv.startSec);
      endSec = Math.max(endSec, iv.endSec);
      mergedBoxes = mergeOcrBoxLists(iv.boxes, mergedBoxes);
      if ((iv.text || '').length > text.length) text = iv.text;
      if (!cleanRef && iv.cleanRef?.canvas && iv.cleanRef?.box) {
        cleanRef = iv.cleanRef;
      }
    } else {
      kept.push(iv);
    }
  }
  const mergedIv = { startSec, endSec, boxes: mergedBoxes, text };
  if (cleanRef) mergedIv.cleanRef = cleanRef;
  kept.push(mergedIv);
  kept.sort((a, b) => a.startSec - b.startSec);
  timeline.intervals = kept;

  const b0 = toPurifyBucket(startSec);
  const b1 = toPurifyBucket(endSec);
  for (let b = b0; b <= b1; b++) timeline.scanned.add(b);
}

// Fast full-frame SongTi-sensitive visual text pre-gate (640x360, y = 0..98%):
// NEVER clips top scrolling marquees (0..5%) or bottom/bottom-right gambling ads (70..98%);
// semantic zero-false-positive filtering is enforced strictly by Windows WinRT OCR!
function hasHighContrastTextCandidate(ctx, W, H) {
  let imgData;
  try {
    imgData = ctx.getImageData(0, 0, W, H);
  } catch {
    return true;
  }
  const d = imgData.data;
  const yStart = 2;
  const yEnd = Math.max(yStart + 1, H - 2);
  let candidateRows = 0;

  for (let y = yStart; y < yEnd; y += 2) {
    const rowOff = y * W * 4;
    let sharpEdges = 0;
    let yellowHits = 0;

    for (let x = 3; x < W - 3; x += 2) {
      const idx = rowOff + x * 4;
      const r = d[idx];
      const g = d[idx + 1];
      const b = d[idx + 2];
      const lum = (r * 77 + g * 150 + b * 29) >> 8;
      const isYellow = r > 135 && g > 102 && (r - b) > 38;
      if (isYellow) yellowHits++;

      if (lum > 125 || isYellow) {
        const iL = rowOff + (x - 2) * 4;
        const iR = rowOff + (x + 2) * 4;
        const lumL = (d[iL] * 77 + d[iL + 1] * 150 + d[iL + 2] * 29) >> 8;
        const lumR = (d[iR] * 77 + d[iR + 1] * 150 + d[iR + 2] * 29) >> 8;
        if (lum - Math.min(lumL, lumR) >= 34) {
          sharpEdges++;
          if (sharpEdges >= 5 || (yellowHits >= 4 && sharpEdges >= 2)) {
            candidateRows++;
            if (candidateRows >= 2) return true;
            break;
          }
        }
      }
    }
  }
  return false;
}

async function probeVideoFrameForWatermark(srcVideo, runId, { forceOcr = false } = {}) {
  if (!srcVideo || srcVideo.readyState < 2) return null;
  const vw = srcVideo.videoWidth || 0;
  const vh = srcVideo.videoHeight || 0;
  if (vw <= 0 || vh <= 0) return null;

  const protectSubs = state.player.enhancement.purify?.protect_bottom_subtitles !== false;

  if (!forceOcr || isEmbeddedNativeActive()) {
    if (!purifyGateCanvas) {
      purifyGateCanvas = document.createElement('canvas');
      purifyGateCanvas.width = PURIFY_GATE_W;
      purifyGateCanvas.height = PURIFY_GATE_H;
      purifyGateCtx = purifyGateCanvas.getContext('2d', { willReadFrequently: true });
    }
    if (purifyGateCtx) {
      try {
        purifyGateCtx.drawImage(srcVideo, 0, 0, PURIFY_GATE_W, PURIFY_GATE_H);
        // Lightweight symmetric widescreen letterbox detector for native mpv letterbox_purify.glsl
        if (isEmbeddedNativeActive() && state.player.enhancement.purify?.clean_letterbox_ads !== false) {
          const gData = purifyGateCtx.getImageData(0, 0, PURIFY_GATE_W, PURIFY_GATE_H).data;
          let midBright = 0;
          for (let y = Math.floor(PURIFY_GATE_H * 0.30); y < Math.floor(PURIFY_GATE_H * 0.72); y += 4) {
            for (let x = 24; x < PURIFY_GATE_W - 24; x += 10) {
              const o = (y * PURIFY_GATE_W + x) * 4;
              if (gData[o] * 0.2126 + gData[o + 1] * 0.7152 + gData[o + 2] * 0.0722 > 28) midBright++;
            }
          }
          if (midBright >= 16) {
            const isBlk = (row) => {
              let dark = 0, total = 0;
              for (let x = 8; x < PURIFY_GATE_W - 8; x += 4) {
                const o = (row * PURIFY_GATE_W + x) * 4;
                if (gData[o] * 0.2126 + gData[o + 1] * 0.7152 + gData[o + 2] * 0.0722 < 20) dark++;
                total++;
              }
              return total > 0 && dark / total >= 0.76;
            };
            const maxRows = Math.floor(PURIFY_GATE_H * 0.20);
            let tRows = 0;
            while (tRows < maxRows && isBlk(tRows)) tRows++;
            let bRows = 0;
            while (bRows < maxRows && isBlk(PURIFY_GATE_H - 1 - bRows)) bRows++;
            const cTop = tRows >= 5 ? tRows / PURIFY_GATE_H : 0;
            const cBot = bRows >= 5 ? bRows / PURIFY_GATE_H : 0;
            if (cTop > 0 && cBot > 0 && Math.abs(cTop - cBot) <= 0.04) {
              const nextT = Math.max(0, cTop - 0.008);
              const nextB = Math.max(0, cBot - 0.008);
              if (Math.abs(nextT - (state.player.purifyNativeLbTop || 0)) > 0.006) {
                state.player.purifyNativeLbTop = nextT;
                state.player.purifyNativeLbBot = nextB;
                pushNativePurifyLiveState();
              }
            }
          }
        }
        if (!forceOcr && !hasHighContrastTextCandidate(purifyGateCtx, PURIFY_GATE_W, PURIFY_GATE_H)) {
          return { ok: true, skippedGate: true, is_ad: false, boxes: [], text: '' };
        }
      } catch {
        // continue to OCR on readback failure
      }
    }
  }

  const ocrW = Math.min(1024, vw);
  const ocrH = Math.max(256, Math.min(600, Math.round(ocrW * (vh / vw))));
  if (!purifyOcrCanvas) {
    purifyOcrCanvas = document.createElement('canvas');
    purifyOcrCtx = purifyOcrCanvas.getContext('2d');
  }
  if (!purifyOcrCtx) return null;
  if (purifyOcrCanvas.width !== ocrW || purifyOcrCanvas.height !== ocrH) {
    purifyOcrCanvas.width = ocrW;
    purifyOcrCanvas.height = ocrH;
  }
  let imageB64 = '';
  try {
    purifyOcrCtx.drawImage(srcVideo, 0, 0, ocrW, ocrH);
    imageB64 = purifyOcrCanvas.toDataURL('image/jpeg', 0.80);
  } catch {
    return null;
  }

  if (runId != null && runId !== state.player.purifyScanRunId) return null;

  try {
    let res = null;
    // Use native mobile OCR (iOS Apple Vision Neural Engine / Android ML Kit) when available,
    // then classify through the identical zero-false-positive Rust semantic classifier!
    if (typeof window.__BIRO_NATIVE__?.ocrProbe === 'function') {
      const nativeLines = await window.__BIRO_NATIVE__.ocrProbe(imageB64, null);
      if (runId != null && runId !== state.player.purifyScanRunId) return null;
      if (Array.isArray(nativeLines)) {
        res = await apiPost('/api/purify/classify-lines', {
          lines: nativeLines,
          protect_bottom_subtitles: protectSubs,
          engine: window.__BIRO_NATIVE__?.ocrEngine || 'native-mobile-ocr',
        });
      }
    }
    if (!res) {
      res = await apiPost('/api/purify/ocr-probe', {
        image_b64: imageB64,
        protect_bottom_subtitles: protectSubs,
      });
    }
    if (runId != null && runId !== state.player.purifyScanRunId) return null;
    if (res && res.available === false) {
      state.player.purifyOcrAvailable = false;
      updatePurifyLookaheadUi();
      return { ok: false, unavailable: true, is_ad: false, boxes: [], text: '' };
    }
    if (res && res.ok) {
      state.player.purifyOcrAvailable = true;
      const boxes = res.is_ad ? sanitizeOcrBoxes(res.boxes) : [];
      const text = boxes
        .map((b) => b.text)
        .filter(Boolean)
        .join(' · ')
        .slice(0, 48);
      return {
        ok: true,
        is_ad: Boolean(res.is_ad && boxes.length > 0),
        has_partial_ad_signal: Boolean(res.has_partial_ad_signal),
        has_clean_dialogue: Boolean(res.has_clean_dialogue),
        boxes,
        text,
        elapsed_ms: Number(res.elapsed_ms || 0),
      };
    }
  } catch {
    // non-fatal network/OCR glitch
  }
  return { ok: false, is_ad: false, has_partial_ad_signal: false, has_clean_dialogue: false, boxes: [], text: '' };
}

function captureCleanRefFromSource(srcEl, targetBox) {
  if (!srcEl || !targetBox) return null;
  const isVideo = typeof HTMLVideoElement !== 'undefined' && srcEl instanceof HTMLVideoElement;
  const srcW = isVideo ? srcEl.videoWidth || 0 : srcEl.width || 0;
  const srcH = isVideo ? srcEl.videoHeight || 0 : srcEl.height || 0;
  if ((isVideo && srcEl.readyState < 2) || srcW <= 0 || srcH <= 0) return null;

  const x0 = Number(targetBox.x0);
  const y0 = Number(targetBox.y0);
  const x1 = Number(targetBox.x1);
  const y1 = Number(targetBox.y1);
  if (![x0, y0, x1, y1].every(Number.isFinite)) return null;

  const refBox = [
    Math.max(0, x0 - 0.035),
    Math.max(0, y0 - 0.035),
    Math.min(1, x1 + 0.035),
    Math.min(1, y1 + 0.035),
  ];
  const rw = refBox[2] - refBox[0];
  const rh = refBox[3] - refBox[1];
  if (rw <= 0.01 || rh <= 0.01) return null;

  const sx = refBox[0] * srcW;
  const sy = refBox[1] * srcH;
  const sw = Math.max(1, rw * srcW);
  const sh = Math.max(1, rh * srcH);
  const scale = Math.min(1, 512 / sw, 256 / sh);
  const cw = Math.max(16, Math.min(512, Math.round(sw * scale)));
  const ch = Math.max(16, Math.min(256, Math.round(sh * scale)));

  const canvas = document.createElement('canvas');
  canvas.width = cw;
  canvas.height = ch;
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;
  try {
    ctx.drawImage(srcEl, sx, sy, sw, sh, 0, 0, cw, ch);
  } catch {
    return null;
  }
  return { canvas, box: refBox };
}

function captureCleanLiveSnapshot(curSec, { force = false } = {}) {
  if (!state.player.open || state.player.isDraggingSeek) return;
  if (!videoEl || videoEl.readyState < 2 || videoEl.seeking || videoEl.videoWidth <= 0 || videoEl.videoHeight <= 0) {
    return;
  }
  const now = performance.now();
  if (!force && now - (state.player.purifyLastCleanLiveCaptureAt || 0) < 1900) return;

  let canvas = state.player.purifyLastCleanLiveCanvas;
  if (!canvas) {
    canvas = document.createElement('canvas');
    canvas.width = PURIFY_GATE_W;
    canvas.height = PURIFY_GATE_H;
    state.player.purifyLastCleanLiveCanvas = canvas;
  }
  const ctx = canvas.getContext('2d');
  if (!ctx) return;
  try {
    ctx.drawImage(videoEl, 0, 0, PURIFY_GATE_W, PURIFY_GATE_H);
    state.player.purifyLastCleanLiveSec = Number.isFinite(curSec) ? curSec : videoEl.currentTime || 0;
    state.player.purifyLastCleanLiveCaptureAt = now;
  } catch {
    // ignore transient draw failure
  }
}

function pushOcrBoxesToWebgl(boxes, matchedText = '', cleanRef = null) {
  const cleanBoxes = Array.isArray(boxes)
    ? boxes.map((b) => ({ x0: b.x0, y0: b.y0, x1: b.x1, y1: b.y1 }))
    : [];
  const nextRefCanvas = cleanBoxes.length > 0 && cleanRef?.canvas && cleanRef?.box ? cleanRef.canvas : null;
  const sig = cleanBoxes.length
    ? `${matchedText}|${cleanBoxes.map((b) => `${b.x0.toFixed(3)},${b.y0.toFixed(3)},${b.x1.toFixed(3)},${b.y1.toFixed(3)}`).join(';')}`
    : '';
  const boxesChanged = sig !== state.player.purifyLastOcrSig;
  const refChanged = nextRefCanvas !== state.player.purifyLastCleanRefCanvas;
  if (!boxesChanged && !refChanged) return;

  if (boxesChanged) {
    state.player.purifyLastOcrSig = sig;
    state.player.purifyLiveNativeBoxes = cleanBoxes;
    state.player.purifyLiveNativeText = matchedText || '';
    if (typeof webgl.setOcrActiveBoxes === 'function') {
      webgl.setOcrActiveBoxes(cleanBoxes, matchedText || '');
    }
    if (isEmbeddedNativeActive()) {
      pushNativePurifyLiveState();
      updatePurifyLookaheadUi();
    }
  }
  if (cleanBoxes.length === 0) {
    state.player.purifyLastCleanRefCanvas = null;
    if (typeof webgl.setOcrCleanRef === 'function') {
      webgl.setOcrCleanRef(null, null);
    }
  } else if (refChanged) {
    state.player.purifyLastCleanRefCanvas = nextRefCanvas;
    if (typeof webgl.setOcrCleanRef === 'function') {
      if (nextRefCanvas) {
        webgl.setOcrCleanRef(cleanRef.canvas, cleanRef.box);
      } else {
        webgl.setOcrCleanRef(null, null);
      }
    }
  }
  webgl.dirty = true;
}

function syncPurifyOcrAtCurrentTime(curSec, { allowLiveProbe = true } = {}) {
  const wmMode = state.player.enhancement.purify?.watermark_mode || 'off';
  if (!state.player.open || wmMode === 'off') {
    pushOcrBoxesToWebgl([], '', null);
    return false;
  }
  const t = Number.isFinite(curSec) ? curSec : 0;
  const intervals = state.player.purifyTimeline?.intervals || [];
  let activeBoxes = [];
  let matchedText = '';
  let activeCleanRef = null;

  for (let i = 0; i < intervals.length; i++) {
    const iv = intervals[i];
    if (t >= iv.startSec - 0.35 && t <= iv.endSec + 0.10) {
      activeBoxes = activeBoxes.length ? mergeOcrBoxLists(activeBoxes, iv.boxes) : iv.boxes;
      if ((iv.text || '').length > matchedText.length) matchedText = iv.text;
      if (!activeCleanRef && iv.cleanRef?.canvas && iv.cleanRef?.box) {
        activeCleanRef = iv.cleanRef;
      }
    }
  }

  if (activeBoxes.length > 0) {
    pushOcrBoxesToWebgl(activeBoxes, matchedText, activeCleanRef);
    const unionRoi = computeUnionNormalizedBox(activeBoxes);
    if (unionRoi) {
      collectAlphaMatteFrameFromSource(videoEl, unionRoi);
    }
    if (allowLiveProbe && !videoEl.paused && !state.player.isDraggingSeek) {
      reverifyActiveOcrBoxes(t);
    }
    return true;
  }

  pushOcrBoxesToWebgl([], '', null);
  state.player.purifyReverifyMissCount = 0;
  // Also collect P1 alpha matte samples for manual ROIs
  const manualRois = state.player.enhancement.purify?.fallback_rois || [];
  if (manualRois.length > 0) {
    const manualBoxes = manualRois
      .map((r) => [r.x, r.y, Math.min(1, r.x + r.w), Math.min(1, r.y + r.h)])
      .filter((b) => b[2] > b[0] + 0.005 && b[3] > b[1] + 0.005);
    if (manualBoxes.length > 0) {
      const mUnion = computeUnionNormalizedBox(manualBoxes);
      if (mUnion && wmMode !== 'off') {
        collectAlphaMatteFrameFromSource(videoEl, mUnion);
      }
    }
  }
  if (!state.player.isDraggingSeek && state.player.purifyTimeline?.scanned?.has(toPurifyBucket(t))) {
    captureCleanLiveSnapshot(t);
  }
  if (allowLiveProbe && !state.player.isDraggingSeek && t >= 0) {
    runLiveSafetyNetProbe(t);
  }
  return false;
}

let _aiStatusInFlight = null;
async function fetchAiStatus() {
  if (_aiStatusInFlight) return _aiStatusInFlight;
  _aiStatusInFlight = (async () => {
    try {
      const res = await apiGet('/api/ai/status');
      if (res?.ok && res.ai) {
        state.aiStatus = res.ai;
        state._lastAiStatusAt = performance.now();
        if (res.ai.hw_decode_matrix) {
          const norm = normalizeHwDecodeMatrix(res.ai.hw_decode_matrix);
          if (norm) state.player.hwDecodeMatrix = norm;
        } else if (!state.player.hwDecodeMatrix && isWindowsDesktop()) {
          fetchHwDecodeMatrix().then(() => syncDecodeRouteUi());
        }
        updateNativeGpuBadge();
        syncDecodeRouteUi();
        syncEnhancementUi();
      }
    } catch {
      // non-fatal
    } finally {
      _aiStatusInFlight = null;
    }
  })();
  return _aiStatusInFlight;
}

function isL4SuperRes(mode) {
  return mode === 'span_onnx' || mode === 'real_esrgan_onnx' || mode === 'animejanai_onnx';
}

function getL4HardwareState() {
  const ai = state.aiStatus || {};
  const hw = state.hardware || {};
  const isDesktopNative = isWindowsDesktop();
  const isWindowsHost =
    !isTouchPlayerShell() &&
    (isDesktopNative || String(hw.os || '').toLowerCase() === 'windows');
  const vramMb = Number(ai.vram_mb || hw.vram_mb || 0);
  const isDiscrete = Boolean(ai.is_discrete_gpu ?? hw.is_discrete_gpu);
  const l4Eligible = Boolean(ai.l4_hw_eligible ?? (isDiscrete && vramMb >= 5600));
  const l4RifeConcurrentOk = Boolean(ai.l4_rife_concurrent_ok);
  const l4SrReady = flagshipAssetReady('auto', ai);
  return {
    isDesktopNative,
    isWindowsHost,
    vramMb,
    isDiscrete,
    l4Eligible,
    l4RifeConcurrentOk,
    l4SrReady,
  };
}

function syncL4ChipStates() {
  const ai = state.aiStatus || {};
  const { isDesktopNative, isWindowsHost, l4Eligible } = getL4HardwareState();
  const showL4Chips = isDesktopNative || isWindowsHost;
  const chips = [
    {
      el: $('#chipL4Span'),
      ready: flagshipAssetReady('span_onnx', ai),
      baseTitle: 'PC 6GB+ 独显发烧档：SPAN x2 ONNX DirectML（未装扩展包自动平滑回落 L2）',
      readyTitle: '✦ 已解锁：SPAN x2 ONNX DirectML 发烧超分（点击下方切换原生 GPU 引擎运行）',
    },
    {
      el: $('#chipL4Anime'),
      ready: flagshipAssetReady('animejanai_onnx', ai),
      baseTitle: 'PC 6GB+ 独显发烧档：2x-AnimeJaNai ONNX DirectML（未装扩展包自动平滑回落 L2）',
      readyTitle: '✦ 已解锁：2x-AnimeJaNai ONNX DirectML 动漫发烧超分（点击下方切换原生 GPU 引擎运行）',
    },
  ];
  for (const { el, ready, baseTitle, readyTitle } of chips) {
    if (!el) continue;
    el.classList.toggle('hidden', !showL4Chips);
    el.classList.toggle('is-locked', showL4Chips && !l4Eligible);
    el.title = !l4Eligible
      ? '需 6GB+ 独显解锁（点击自动回落 L2 神经超分）'
      : ready
        ? readyTitle
        : baseTitle;
  }
}

function formatNativeActiveEngineLabel() {
  const sess = mpvRemote.session || {};
  const enh = state.player.enhancement || {};
  const ai = state.aiStatus || {};
  const active = isEmbeddedNativeActive();
  const sr = active && sess.effective_super_res ? sess.effective_super_res : (enh.super_res || 'off');
  const interpRaw = active && sess.effective_interp
    ? sess.effective_interp
    : enh.interp === 'rife_lite_half_scale'
      ? (ai.rife_gpu_ready ? 'rife_60fps' : 'display_resample')
      : enh.interp === 'temporal_smooth'
        ? 'display_resample'
        : 'off';
  const rtxHdr = active ? Boolean(sess.rtx_hdr) : enh.hdr_mode === 'rtx_video_hdr';

  const vsTag = (active ? sess.vs_backend : (ai.tensorrt_ready && state.settings.vsBackend !== 'directml' ? 'tensorrt' : 'directml')) === 'tensorrt'
    ? 'TensorRT FP16'
    : 'DirectML';
  const parts = [];
  if(sr==='artcnn_dml_c4f16'||sr==='artcnn_dml_c4f32') {
    parts.push(active&&sess.observed_super_res===sr ? (sr==='artcnn_dml_c4f16'?'DirectML · ArtCNN C4F16 ×2':'DirectML · ArtCNN C4F32 ×2') : 'ArtCNN DirectML · 等待当前会话确认');
  } else if (sr === 'animejanai_onnx') {
    parts.push(`${vsTag} · 2x-AnimeJaNai V3 HD`);
  } else if (sr === 'real_esrgan_onnx') {
    parts.push(`${vsTag} · APISR ×2`);
  } else if (sr === 'span_onnx') {
    parts.push(`${vsTag} · SPAN x2`);
  } else if (sr === 'rtx_vsr') {
    parts.push(rtxHdr ? 'NVIDIA Tensor · RTX 2× + HDR' : 'NVIDIA Tensor · RTX 2×');
  } else if (sr === 'art_cnn_c4_f32') {
    parts.push('libplacebo · ArtCNN C4F32');
  } else if (sr === 'art_cnn_c4_f16') {
    parts.push('libplacebo · ArtCNN C4F16');
  } else if (sr === 'anime4k_large') {
    parts.push('libplacebo · Anime4K v4 L');
  } else if (sr === 'anime4k_medium') {
    parts.push('libplacebo · Anime4K v4 M');
  } else if (sr === 'anime4k_small') {
    parts.push('libplacebo · Anime4K S');
  } else if (sr === 'fsr_easu' || sr === 'cas_light') {
    parts.push('AMD FSR 1.0 + CAS+');
  } else if (rtxHdr) {
    parts.push('NVIDIA Tensor · RTX HDR');
  }

  if (interpRaw === 'rife_60fps') {
    parts.push(`RIFE v4.25 (${vsTag}) 60fps`);
  } else if (interpRaw === 'display_resample') {
    parts.push(parts.length ? '影院平滑' : 'mpv D3D11 · 影院平滑');
  }

  if (rtxHdr && sr !== 'rtx_vsr' && sr !== 'off') {
    parts.push('RTX True HDR');
  }

  if (!parts.length) {
    return active ? 'mpv gpu-next · '+nativeDecoderActualLabel(currentNativeDecoderObservation()) : 'mpv gpu-next 候选 · 实际解码待启动';
  }
  return `mpv 方案（待验证）: ${parts.join(' + ')}`;
}

function updateNativeGpuBadge() {
  const badge = $('#nativeGpuStatusBadge');
  const hint = $('#nativeGpuHint');
  const section = $('#nativeGpuSection');
  const ai = state.aiStatus || {};
  const embeddedReady = canUseEmbeddedNativeMpv();
  const hasL4Ready = flagshipAssetReady('auto', ai);

  if (section) {
    // Only show native mpv switcher when true single-window HWND embedding is active (Biro Desktop).
    // Never expose standalone pop-out player triggers in Web browsers!
    section.classList.toggle('hidden', !embeddedReady);
  }
  if (badge) {
    if (embeddedReady) {
      badge.textContent = hasL4Ready ? '窗内就绪 · L4' : ai.shaders_pro_ready ? '窗内就绪 · ArtCNN' : '窗内就绪';
    } else {
      badge.textContent = '内置引擎';
    }
  }
  if (hint) {
    hint.textContent = embeddedReady
      ? '窗内无缝融合原生 GPU-Next 渲染层（L3 ArtCNN / RTX / L4 ONNX / RIFE），永不弹出外部窗口。'
      : '当前全部画质增强与解码均在 Biro 内置播放器内完成，不弹出外部窗口。';
  }
  const aiSub = $('#aiLiveSub');
  if (aiSub) {
    if (isEmbeddedNativeActive()) {
      const inW = Number(mpvRemote.videoW) || 0;
      const inH = Number(mpvRemote.videoH) || 0;
      const outW = Number(mpvRemote.outW) || 0;
      const outH = Number(mpvRemote.outH) || 0;
      const resPart =
        inW && inH && outW && outH && (outW > inW + 16 || outH > inH + 16)
          ? ` · ${inW}×${inH}→${outW}×${outH}`
          : inW && inH
            ? ` · ${inW}×${inH}`
            : '';
      const fpsPart = mpvRemote.fps ? ` · ${mpvRemote.fps}fps` : '';
      const liveVf = Array.isArray(mpvRemote.activeVf) ? mpvRemote.activeVf : [];
      const liveShaders = Array.isArray(mpvRemote.activeShaders) ? mpvRemote.activeShaders : [];
      const vfTag = liveVf.some((f) => f && f.enabled !== false && String(f.name || '').includes('vapoursynth'))
        ? ' · VS实跑'
        : liveVf.some((f) => f && f.enabled !== false && String(f.name || '').includes('d3d11vpp'))
          ? ' · VPP实跑'
          : liveShaders.length > 0
            ? ` · ${liveShaders.length}着色器`
            : '';
      aiSub.textContent = `${formatNativeActiveEngineLabel()}${resPart}${fpsPart}${vfTag}`;
    } else if (embeddedReady) {
      aiSub.textContent = '可切换到原生 mpv；本次运行状态见播放诊断';
    }
  }
  syncL4ChipStates();
}

const DECODE_ROUTE_LABELS = {
  auto: '自动候选', mobile_native: '系统播放桥接', browser_native: '浏览器原生播放',
  hls_mse: 'Hls.js MSE', webcodecs_hw: 'WebCodecs（硬件优先）',
  hls_compat: 'AAC HLS 兼容', remux_aac: '视频直封装/AAC兼容',
  ffmpeg_transcode: '兼容转码', mpv_d3d11: 'mpv D3D11 优先',
  mpv_vulkan: 'mpv Vulkan', mpv_sw: 'mpv CPU 软解',
};

let _hwDecodeMatrixPromise = null;
function normalizeHwDecodeMatrix(raw) {
  if (!raw || typeof raw !== 'object') return null;
  const src = raw.hw_decode_matrix || raw.matrix || raw;
  if (!src || typeof src !== 'object') return null;
  const tierKeys = ['1080P', '2K', '4K', '8K'];
  const tierRank = { SW: 0, '1080P': 1, '2K': 2, '4K': 3, '8K': 4 };
  const normTierKey = (k) => {
    const s = String(k || '').trim().toUpperCase();
    if (s === '8K' || s === 'P8K' || s === '4320P' || s === 'P4320' || s === 'P4320P' || s === 'UHD8K') return '8K';
    if (s === '4K' || s === 'P4K' || s === '2160P' || s === 'P2160' || s === 'P2160P' || s === 'UHD4K' || s === 'UHD') return '4K';
    if (s === '2K' || s === 'P2K' || s === '1440P' || s === 'P1440' || s === 'P1440P' || s === 'QHD2K' || s === 'QHD') return '2K';
    if (s === '1080P' || s === 'P1080' || s === 'P1080P' || s === 'FHD1080' || s === 'FHD') return '1080P';
    if (s === 'SW') return 'SW';
    return '';
  };
  // Canonical Rust codec specs: [canonicalKey, tierLabel, summaryLabel, aliases]
  const rustCodecSpecs = [
    ['h264', 'H.264', 'H.264', ['h264', 'avc']],
    ['hevc_8bit', 'HEVC 8bit', 'HEVC', ['hevc_8bit', 'hevc8', 'hevc', 'hevc_main', 'h265']],
    ['hevc_10bit', 'HEVC 10bit', 'HEVC 10bit', ['hevc_10bit', 'hevc10', 'hevc_main10']],
    ['vp9', 'VP9', 'VP9', ['vp9', 'vp9_10bit']],
    ['av1', 'AV1', 'AV1', ['av1']],
  ];
  const readTierBool = (cObj, tk) => {
    if (!cObj || typeof cObj !== 'object') return false;
    if (tk === '8K') return Boolean(cObj.p8k === true || cObj['8K'] === true || cObj['8k'] === true || cObj.p4320 === true || cObj.p4320p === true || cObj.uhd8k === true);
    if (tk === '4K') return Boolean(cObj.p4k === true || cObj['4K'] === true || cObj['4k'] === true || cObj.p2160 === true || cObj.p2160p === true || cObj.uhd4k === true);
    if (tk === '2K') return Boolean(cObj.p2k === true || cObj['2K'] === true || cObj['2k'] === true || cObj.p1440 === true || cObj.p1440p === true || cObj.qhd2k === true);
    return Boolean(cObj.p1080 === true || cObj.p1080p === true || cObj['1080P'] === true || cObj['1080p'] === true || cObj.fhd1080 === true);
  };

  const tiers = {
    '1080P': { supported: false, codecs: [] },
    '2K': { supported: false, codecs: [] },
    '4K': { supported: false, codecs: [] },
    '8K': { supported: false, codecs: [] },
  };
  const normalizedCodecs = {};
  const summarySet = new Set();
  let hasPerCodecData = false;

  const absorbCodecObject = (canonicalKey, tierLabel, summaryLabel, cObj) => {
    if (!cObj || typeof cObj !== 'object') return;
    hasPerCodecData = true;
    const p1080 = readTierBool(cObj, '1080P');
    const p2k = readTierBool(cObj, '2K');
    const p4k = readTierBool(cObj, '4K');
    const p8k = readTierBool(cObj, '8K');
    const cMax = normTierKey(cObj.max_tier || cObj.maxTier);
    const flags = {
      '1080P': p1080 || (cMax ? tierRank[cMax] >= 1 : false),
      '2K': p2k || (cMax ? tierRank[cMax] >= 2 : false),
      '4K': p4k || (cMax ? tierRank[cMax] >= 3 : false),
      '8K': p8k || (cMax ? tierRank[cMax] >= 4 : false),
    };
    normalizedCodecs[canonicalKey] = {
      p1080: flags['1080P'],
      p2k: flags['2K'],
      p4k: flags['4K'],
      p8k: flags['8K'],
    };
    for (const tk of tierKeys) {
      if (flags[tk]) {
        tiers[tk].supported = true;
        if (tierLabel && !tiers[tk].codecs.includes(tierLabel)) tiers[tk].codecs.push(tierLabel);
        if (summaryLabel) summarySet.add(summaryLabel);
      }
    }
  };

  // 1. Top-level Rust HardwareDecodeMatrix fields (h264, hevc_8bit, hevc_10bit, vp9, av1)
  for (const [canonKey, tierLabel, summaryLabel, aliases] of rustCodecSpecs) {
    const found = aliases.map((k) => src[k]).find((v) => v && typeof v === 'object');
    if (found) absorbCodecObject(canonKey, tierLabel, summaryLabel, found);
  }

  // 2. Optional nested .codecs object/array
  if (src.codecs && typeof src.codecs === 'object') {
    const entries = Array.isArray(src.codecs)
      ? src.codecs.map((c) => [String(c?.codec || c?.name || '').toLowerCase(), c])
      : Object.entries(src.codecs);
    for (const [ck, cObj] of entries) {
      if (!cObj || typeof cObj !== 'object') continue;
      const cleanKey = ck.replace(/[^a-z0-9_]/g, '');
      const spec = rustCodecSpecs.find(([, , , aliases]) => aliases.includes(cleanKey));
      const canonKey = spec ? spec[0] : cleanKey;
      const tierLabel = spec ? spec[1] : String(cObj.label || ck).toUpperCase();
      const summaryLabel = spec ? spec[2] : tierLabel;
      if (!normalizedCodecs[canonKey]) absorbCodecObject(canonKey, tierLabel, summaryLabel, cObj);
    }
  }

  // 3. Optional .tiers object/array (fallback when no top-level/nested per-codec map)
  const absorbTierEntry = (tierKey, entry) => {
    if (!tierKey || !tiers[tierKey] || entry == null) return;
    if (typeof entry === 'boolean') {
      if (entry) tiers[tierKey].supported = true;
      return;
    }
    if (Array.isArray(entry)) {
      entry.forEach((c) => {
        const lbl = String(c || '').trim();
        if (lbl) {
          tiers[tierKey].supported = true;
          if (!tiers[tierKey].codecs.includes(lbl)) tiers[tierKey].codecs.push(lbl);
          summarySet.add(lbl);
        }
      });
      return;
    }
    if (typeof entry === 'object') {
      if (entry.supported === true) tiers[tierKey].supported = true;
      if (Array.isArray(entry.codecs)) absorbTierEntry(tierKey, entry.codecs);
      for (const [, tierLabel, summaryLabel, aliases] of rustCodecSpecs) {
        if (aliases.some((k) => entry[k] === true)) {
          tiers[tierKey].supported = true;
          if (!tiers[tierKey].codecs.includes(tierLabel)) tiers[tierKey].codecs.push(tierLabel);
          summarySet.add(summaryLabel);
        }
      }
    }
  };
  if (src.tiers && !hasPerCodecData) {
    if (Array.isArray(src.tiers)) {
      src.tiers.forEach((t) => absorbTierEntry(normTierKey(t?.tier || t?.name || t?.label), t));
    } else if (typeof src.tiers === 'object') {
      Object.entries(src.tiers).forEach(([k, v]) => absorbTierEntry(normTierKey(k), v));
    }
  }

  let maxHwTier = normTierKey(src.max_hw_tier || src.maxHwTier);
  if (!maxHwTier) {
    for (let i = tierKeys.length - 1; i >= 0; i--) {
      if (tiers[tierKeys[i]].supported) { maxHwTier = tierKeys[i]; break; }
    }
  } else if (!hasPerCodecData && tierRank[maxHwTier] > 0) {
    for (const tk of tierKeys) {
      if (tierRank[tk] <= tierRank[maxHwTier]) tiers[tk].supported = true;
    }
  }

  const probed = Boolean(src.probed ?? (maxHwTier && maxHwTier !== 'SW'));
  const gpuName = String(src.gpu_name || src.adapter_name || src.gpu || state.hardware?.gpu_name || '').trim();
  // Collapse redundant HEVC + HEVC 10bit into clean concise summary
  const summaryCodecs = [...summarySet];
  const compactCodecs = summaryCodecs.includes('HEVC 10bit')
    ? summaryCodecs.filter((c) => c !== 'HEVC' && c !== 'HEVC 8bit')
    : summaryCodecs;

  return {
    probed,
    backend: String(src.backend || '').trim(),
    gpuName,
    gpu_name: gpuName,
    maxHwTier: maxHwTier || (probed ? 'SW' : ''),
    max_hw_tier: maxHwTier || (probed ? 'SW' : ''),
    tiers,
    supportedCodecs: compactCodecs,
    codecs: hasPerCodecData ? normalizedCodecs : (src.codecs || null),
    ...(hasPerCodecData ? normalizedCodecs : {}),
    raw: src,
  };
}

async function fetchHwDecodeMatrix({ force = false } = {}) {
  if (!force && state.player.hwDecodeMatrix?.probed) return state.player.hwDecodeMatrix;
  if (!force && state.aiStatus?.hw_decode_matrix) {
    const norm = normalizeHwDecodeMatrix(state.aiStatus.hw_decode_matrix);
    if (norm) {
      state.player.hwDecodeMatrix = norm;
      return norm;
    }
  }
  if (_hwDecodeMatrixPromise && !force) return _hwDecodeMatrixPromise;
  if (isStaticWebRuntime()) return state.player.hwDecodeMatrix || null;
  _hwDecodeMatrixPromise = (async () => {
    try {
      const res = await apiGet('/api/hw/decode-caps', { timeoutMs: 6000, retries: 0 });
      const norm = normalizeHwDecodeMatrix(res);
      if (norm) state.player.hwDecodeMatrix = norm;
      return norm;
    } catch {
      return state.player.hwDecodeMatrix || null;
    } finally {
      _hwDecodeMatrixPromise = null;
    }
  })();
  return _hwDecodeMatrixPromise;
}

let _codecCapsPromise = null;
async function probeCodecCapabilities() {
  if (state.player.codecCaps) return state.player.codecCaps;
  if (_codecCapsPromise) return _codecCapsPromise;
  _codecCapsPromise = (async () => {
    const mc = navigator.mediaCapabilities;
    const probeVideo = async (contentTypes, width = 3840, height = 2160, bitrate = 25000000, framerate = 60) => {
      let mimeCandidate=null;
      for (const contentType of contentTypes) {
        if (mc && typeof mc.decodingInfo === 'function') {
          try {
            const info = await mc.decodingInfo({
              type: 'media-source',
              video: {contentType,width,height,bitrate,framerate},
            });
            if (info?.supported) return {supported:true, configurationSupported:true,
              smooth:typeof info.smooth==='boolean'?info.smooth:null,
              powerEfficient:typeof info.powerEfficient==='boolean'?info.powerEfficient:null,
              evidence:'media-capabilities-estimate',contentType,width,height,bitrate,framerate};
          } catch {}
        }
        // A MIME/container can play, but that is not evidence of a 4K60
        // configuration, smoothness, power efficiency, or active hardware.
        try {if(!mimeCandidate&&window.MediaSource?.isTypeSupported?.(contentType))mimeCandidate={supported:true,configurationSupported:null,smooth:null,powerEfficient:null,evidence:'mime-only',contentType};}catch{}
        try {if(!mimeCandidate&&videoEl?.canPlayType?.(contentType))mimeCandidate={supported:true,configurationSupported:null,smooth:null,powerEfficient:null,evidence:'mime-only',contentType};}catch{}
      }
      return mimeCandidate||{supported:false,configurationSupported:null,smooth:null,powerEfficient:null,evidence:'unavailable'};
    };
    const probeAudio = async (contentType) => {
      if (mc && typeof mc.decodingInfo === 'function') {
        try {
          const info = await mc.decodingInfo({
            type: 'media-source',
            audio: { contentType, channels: '6', bitrate: 384000, samplerate: 48000 },
          });
          if (info?.supported) return {supported:true,powerEfficient:typeof info.powerEfficient==='boolean'?info.powerEfficient:null,evidence:'media-capabilities-estimate'};
        } catch {
          // ignore
        }
      }
      const ok = Boolean(window.MediaSource?.isTypeSupported?.(contentType) || videoEl?.canPlayType?.(contentType));
      return {supported:ok,powerEfficient:null,evidence:ok?'mime-only':'unavailable'};
    };

    const codecSpecs = [
      ['H.264', ['video/mp4; codecs="avc1.640033"', 'video/mp4; codecs="avc1.640028"']],
      ['HEVC', ['video/mp4; codecs="hvc1.2.4.L153.B0"', 'video/mp4; codecs="hev1.2.4.L153.B0"', 'video/mp4; codecs="hvc1.1.6.L150.B0"']],
      ['AV1', ['video/mp4; codecs="av01.0.12M.10"', 'video/mp4; codecs="av01.0.08M.08"']],
      ['VP9', ['video/mp4; codecs="vp09.02.51.10"', 'video/webm; codecs="vp9"']],
    ];
    const [h264_4k, hevc_4k, av1_4k, vp9_4k, eac3] = await Promise.all([
      probeVideo(codecSpecs[0][1], 3840, 2160, 25000000, 60),
      probeVideo(codecSpecs[1][1], 3840, 2160, 25000000, 60),
      probeVideo(codecSpecs[2][1], 3840, 2160, 25000000, 60),
      probeVideo(codecSpecs[3][1], 3840, 2160, 25000000, 60),
      probeAudio('audio/mp4; codecs="ec-3"'),
    ]);

    const probeTier = async (width, height, bitrate, framerate) => {
      const results = await Promise.all(
        codecSpecs.map(async ([label, mimes]) => {
          const r = await probeVideo(mimes, width, height, bitrate, framerate);
          return r?.configurationSupported === true && r?.smooth !== false ? label : null;
        })
      );
      const codecs = results.filter(Boolean);
      return { supported: codecs.length > 0, codecs };
    };
    const [t1080, t2k, t8k] = await Promise.all([
      probeTier(1920, 1080, 10000000, 60),
      probeTier(2560, 1440, 16000000, 60),
      probeTier(7680, 4320, 60000000, 30),
    ]);
    const codecs4k = [
      ['H.264', h264_4k],
      ['HEVC', hevc_4k],
      ['AV1', av1_4k],
      ['VP9', vp9_4k],
    ].filter(([, c]) => c?.configurationSupported === true && c?.smooth !== false).map(([l]) => l);
    const tiers = {
      '1080P': t1080,
      '2K': t2k,
      '4K': { supported: codecs4k.length > 0, codecs: codecs4k },
      '8K': t8k,
    };

    const caps = { h264_4k, hevc_4k, av1_4k, vp9_4k, eac3, tiers };
    state.player.codecCaps = caps;
    return caps;
  })();
  return _codecCapsPromise;
}

function inspectStreamCodecProfile(stream, proxyUrl) {
  // Metadata and filenames are pre-playback hints, never actual decoder evidence.
  const text=[stream?.label,stream?.quality,stream?._resolvedFileName,stream?.video_codec,stream?.audio_codec,stream?.url,proxyUrl].filter(Boolean).join(' ').toLowerCase();
  const positive=v=>Number.isFinite(Number(v))&&Number(v)>0?Number(v):0;
  const w=positive(stream?.width||stream?.video_width),h=positive(stream?.height||stream?.video_height);
  const is8k=w>=7000||h>=4000||/(?:4320p|\b8k\b|7680x4320)/.test(text);
  const is4k=is8k||w>=3200||h>=1800||/(?:2160p|\b4k\b|uhd|3840x2160)/.test(text);
  const is2k=is4k||w>=2400||h>=1350||/(?:1440p|\b2k\b|qhd|2560x1440)/.test(text);
  const dynamic=(Array.isArray(stream?.dynamic_range)?stream.dynamic_range:[]).map(v=>String(v).toLowerCase());
  const isDolbyVision=Boolean(stream?._resolvedIsDolbyVision)||dynamic.some(v=>v==='dolbyvision')||/(?:^|[\s._\-\[\(])(dv|dovi|dolby[\s._-]?vision)(?:$|[\s._\-\]\)])/.test(text);
  const isHevc=isDolbyVision||/(?:h\.?265|x265|hevc|hvc1|hev1|ma10p)/.test(text);
  const isAv1=/(?:av1|av01)/.test(text);
  const isVp9=/(?:vp9|vp09)/.test(text);
  const is10bit=isDolbyVision||positive(stream?.bit_depth)>=10||/(?:10bit|main10|ma10p|hi10p|hdr10)/.test(text);
  const isHdr=isDolbyVision||dynamic.some(v=>['hdr10','hdr10plus','hlg'].includes(v))||/(?:hdr10|\bhlg\b)/.test(text);
  const isMkvOrRemux=Boolean(stream?._resolvedIsMkv||stream?._resolvedNeedsRemux)||/(?:\.mkv\b|\.m2ts\b|\.ts\b|remux|bluray)/.test(text);
  const hasAudioRisk=Boolean(stream?._resolvedNeedsNativeAudio)||/(?:ddp|eac3|e-ac-3|dts|truehd|atmos)/.test(text);
  return {is2k,is4k,is8k,isHevc,isAv1,isVp9,is10bit,isHdr,isDolby:isDolbyVision,isMkvOrRemux,hasAudioRisk};
}

function buildMediaRemuxUrl(proxyUrl, startSec = 0, audioIdx = null) {
  const m = String(proxyUrl || '').match(/^(\/api\/media\/[^/?#]+)/);
  if (!m) return null;
  const params = new URLSearchParams();
  if (Number.isFinite(startSec) && startSec > 0) params.set('start', startSec.toFixed(3));
  if (Number.isInteger(audioIdx) && audioIdx >= 0) params.set('audio_idx', String(audioIdx));
  const qs = params.toString();
  return `${m[1]}/remux${qs ? `?${qs}` : ''}`;
}

function buildMediaTranscodeUrl(proxyUrl, startSec = 0, maxH = 1080, audioIdx = null) {
  const m = String(proxyUrl || '').match(/^(\/api\/media\/[^/?#]+)/);
  if (!m) return null;
  const params = new URLSearchParams();
  if (Number.isFinite(startSec) && startSec > 0) params.set('start', startSec.toFixed(3));
  params.set('max_h', String(maxH));
  if (Number.isInteger(audioIdx) && audioIdx >= 0) params.set('audio_idx', String(audioIdx));
  return `${m[1]}/transcode?${params.toString()}`;
}

function reportSourceHealth(stream,ok,latencyMs=null,failureKind=null) {
  const sid=stream?.id;
  if (!sid || stream.source_kind !== 'vod') return;
  apiPost('/api/play/health', {
    source_id: String(sid),
    ok: Boolean(ok),
    latency_ms:Number.isFinite(latencyMs)?Math.round(latencyMs):null,
    failure_kind:ok?null:(failureKind||'unknown'),
  }).catch(() => {});
}

async function enrichActiveDetailLines() {
  const item = state.player.detail?.item || state.activeDetail?.item;
  if (!item?.id) return false;
  if (isAiShortItem(item) || isAiShortId(item.id)) {
    showToast('AI 短剧仅使用该条目明确提供的片源，请返回专区刷新');
    return false;
  }
  const btn = $('#btnEnrichMoreLines');
  if (btn) {
    btn.disabled = true;
    btn.textContent = '全站补搜中…';
  }
  try {
    const res = await apiPost('/api/detail/enrich', {
      kind: item.kind || 'movie',
      id: item.id,
      title: item.title || null,
    });
    if (res.ok && res.detail) {
      res.detail._hubStreams = Array.isArray(res.hub_streams) ? res.hub_streams : [];
      res.detail._priorityPolicy = res.priority_policy || '4k_first';
      res.detail._deepEnriched = true;
      const prevLen = getActiveEpisodeStreams().length;
      state.player.detail = res.detail;
      if (state.activeDetail?.item?.id === item.id) {
        state.activeDetail = res.detail;
      }
      populateQualityMenu();
      populateEpisodesMenu();
      refreshMobilePlayerUi();
      const nextLen = getActiveEpisodeStreams().length;
      showGestureToast(
        nextLen > prevLen
          ? `✦ 全站优选补搜完成：已扩展至 ${nextLen} 条线路`
          : `✦ 已按画质与实时延迟重排 ${nextLen} 条最优线路`,
        2400
      );
      return true;
    }
    showToast(res.error || '补搜线路失败', 2600);
    return false;
  } catch (e) {
    showToast(`补搜线路失败：${e.message}`, 2600);
    return false;
  } finally {
    if (btn) {
      btn.disabled = false;
      btn.textContent = '补搜更多源';
    }
  }
}

function currentNativeDecoderObservation(){
  if(!isEmbeddedNativeActive()||mpvRemote.renderReconfigPending||mpvRemote._hotUpdatePending)return null;
  const obs=mpvRemote.decoderObservation;
  return obs?.session_id&&obs.session_id===mpvRemote.session?.session_id&&obs.source_verified===true?obs:null;
}
function nativeDecoderActualLabel(obs){
  if(obs?.status==='software')return 'CPU 软解';
  if(obs?.status==='hardware'&&typeof obs.hwdec_current==='string'&&obs.hwdec_current){
    const hw=obs.hwdec_current.toUpperCase();
    return obs.transfer_path==='cpu_copy'?`${hw} 硬解(回读)`:`${hw} 硬解`;
  }
  return '原生引擎';
}
function getDecodeTelemetryText() {
  const pf=latestPrefetchStats;
  const prefetchTag=pf?.active&&Number.isFinite(pf.prefetchMbps)&&pf.prefetchMbps>0?`${pf.prefetchMbps.toFixed(1)} MB/s`:'';
  const dims=(w,h)=>Number.isFinite(w)&&w>0&&Number.isFinite(h)&&h>0?`${w}×${h}`:'';
  const number=v=>typeof v==='number'&&Number.isFinite(v)&&v>=0;
  if(isEmbeddedNativeActive()){
    const obs=currentNativeDecoderObservation();
    if(!obs)return ['原生 GPU 引擎','等待视频帧…',prefetchTag].filter(Boolean).join(' · ');
    const src=dims(obs.decoder_w,obs.decoder_h);
    const out=dims(obs.output_w,obs.output_h);
    const resTag=src&&out&&src!==out?`${src}→${out}`:(src||out||'待帧');
    const codec=obs.video_codec?String(obs.video_codec).toUpperCase():'';
    const bits=number(obs.nominal_surface_bit_depth)&&obs.nominal_surface_bit_depth>=10?`${obs.nominal_surface_bit_depth}bit`:'';
    const codecTag=[codec,bits].filter(Boolean).join(' ');
    const decDrop=number(obs.decoder_dropped_frames)?obs.decoder_dropped_frames:0;
    const outDrop=number(obs.output_dropped_frames)?obs.output_dropped_frames:0;
    const dropTag=(number(obs.decoder_dropped_frames)||number(obs.output_dropped_frames))?`${decDrop + outDrop} 掉帧`:'';
    return [nativeDecoderActualLabel(obs),codecTag,resTag,dropTag,prefetchTag].filter(Boolean).join(' · ');
  }
  if (isWebCodecsActive()) {
    const wt=webcodecsPlayer.getTelemetry(),dec=wt.decoderObservation,frame=dec?.decodedFrame;
    const resTag=dims(frame?.displayWidth??wt.width,frame?.displayHeight??wt.height)||'待帧';
    const dropTag=number(wt.droppedFrames)?`${wt.droppedFrames} 掉帧`:'';
    return ['WebCodecs',wt.codec||'',resTag,dropTag,prefetchTag].filter(Boolean).join(' · ');
  }
  const pq=typeof videoEl?.getVideoPlaybackQuality==='function'?videoEl.getVideoPlaybackQuality():null;
  const total=pq?.totalVideoFrames,dropped=pq?.droppedVideoFrames;
  const resTag=dims(videoEl?.videoWidth,videoEl?.videoHeight)||'等待视频帧…';
  const dropTag=number(total)&&total>0&&number(dropped)?(dropped===0?'0 掉帧':`${dropped}/${total} 掉帧`):'';
  const pipeTag=state.player.activeDecodeBackend==='ffmpeg_transcode'?'兼容转码 (8bit)'
    :state.player.activeDecodeBackend==='remux_aac'?'无损封装 (AAC)'
    :webgl.active&&webgl.needsWebGL()?'WebGL2 合成'
    :isWindowsDesktop()?'WebView2 渲染':'内置渲染';
  return [pipeTag,resTag,dropTag,prefetchTag].filter(Boolean).join(' · ');
}

function canUseNativeMpvDecode() {
  // Single-window guarantee: NEVER launch a standalone external mpv window;
  // native mpv is ONLY permitted when Biro Desktop provides an embedded Win32 HWND (`wid`).
  return canUseEmbeddedNativeMpv();
}

// Embedded native mpv renders INSIDE Biro's own desktop window (never pops up a second window).
// Automatic decode routing & fallbacks MUST only auto-select mpv when embedded HWND hosting is active!
function canUseEmbeddedNativeMpv() {
  if (!isWindowsDesktop() || isTouchMobileOrTablet()) return false;
  const host = getNativeHostInfo();
  return Boolean(host.supported && Number(host.wid) > 0 && state.aiStatus?.mpv_gpu_ready);
}

function normalizeDecodeRouteKey(val) {
  if (val === 'browser_hw') return 'browser_native';
  if (val === 'mpv_hw') val = 'mpv_vulkan';
  if ((val === 'mpv_vulkan' || val === 'mpv_d3d11' || val === 'mpv_sw') && !canUseEmbeddedNativeMpv()) {
    return 'auto';
  }
  return DECODE_ROUTE_LABELS[val] ? val : 'auto';
}

function syncDecodeRouteUi() {
  syncPurifyCompatRouteUi();
  syncVideoFitUi();
  syncPlayerBrightnessUi();
  const route = normalizeDecodeRouteKey(state.player.decodeRoute || 'auto');
  const active = normalizeDecodeRouteKey(state.player.activeDecodeBackend || route);
  const ai = state.aiStatus || {};
  const isDesktop = !isTouchMobileOrTablet();
  const mpvReady = canUseNativeMpvDecode();
  const ffmpegReady = Boolean(ai.ffmpeg_ready);
  const activeStream = (getActiveEpisodeStreams()[state.player.streamIdx] || {});
  const hasHlsCompat = Boolean(activeStream._resolvedHlsProxyUrl);

  const btn = $('#btnPopoverDecode');
  if (btn) {
    const shortMap={auto:'解码·自动',mobile_native:'解码·系统',browser_native:'解码·原生',hls_mse:'解码·MSE',webcodecs_hw:'解码·WC',hls_compat:'解码·AAC',remux_aac:'解码·Remux',ffmpeg_transcode:'解码·兼容',mpv_d3d11:'解码·D3D11',mpv_vulkan:'解码·Vulkan',mpv_sw:'解码·CPU'};
    btn.textContent=route==='auto'?(active&&active!=='auto'?shortMap[active]||'解码·自动':'解码·自动'):(shortMap[route]||'解码');
    btn.classList.toggle('active', route !== 'auto' || state.player.activePopover === 'decode');
  }

  const stateEl = $('#decodeRouteState');
  if(stateEl)stateEl.textContent='选择：'+(DECODE_ROUTE_LABELS[route]||'自动候选');
  const telEl=$('#decodeTelemetryLine');if(telEl)telEl.textContent=getDecodeTelemetryText();
  // Each explicit native request has its own pill; actual decoder is only in the readback line.
  const mappedActivePill=route==='browser_native'||route==='mobile_native'||route==='hls_compat'?'hls_mse':route==='remux_aac'?'ffmpeg_transcode':route;

  const webcodecsSupported = typeof VideoDecoder === 'function';
  $$('#decodeRouteSegRow [data-decode-route]').forEach((b) => {
    const val = b.dataset.decodeRoute;
    b.classList.toggle('active', val === mappedActivePill);
    const isMpvOpt = val === 'mpv_d3d11' || val === 'mpv_vulkan' || val === 'mpv_sw';
    const isFfmpegOpt = val === 'remux_aac' || val === 'ffmpeg_transcode';
    const needsPack = (isMpvOpt && isWindowsDesktop() && isDesktop && !mpvReady) || (isFfmpegOpt && !ffmpegReady);
    const hardDisabled = (val === 'webcodecs_hw' && !webcodecsSupported) || (isMpvOpt && !mpvReady && (!isWindowsDesktop() || !isDesktop));
    b.disabled = hardDisabled;
    b.setAttribute('aria-disabled', String(hardDisabled));
    b.classList.toggle('is-disabled', hardDisabled);
    b.classList.toggle('needs-pack', needsPack && !hardDisabled);
    // Non-desktop platforms never expose Windows-only mpv options.
    b.classList.toggle('hidden', isMpvOpt && (!isWindowsDesktop() || !isDesktop));
    if (b.dataset.decodeReadyTitle == null) b.dataset.decodeReadyTitle = b.title || '';
    const hintTitle = isMpvOpt && needsPack
      ? '点击前往一键安装「原生 GPU-Next 影院内核包 (~33 MB)」'
      : isFfmpegOpt && needsPack
        ? '点击前往一键安装「FFmpeg 全能解码扩展包」'
        : val === 'webcodecs_hw' && !webcodecsSupported
          ? '当前环境不支持 WebCodecs 解码接口'
          : '';
    b.title = hintTitle || b.dataset.decodeReadyTitle;
  });

  const caps = state.player.codecCaps;
  const hwMatrix = state.player.hwDecodeMatrix;
  const capSum = $('#decodeCapSummary');
  const gpuSummaryEl = $('#decodeHwGpuSummary');
  const tierKeys = ['1080P', '2K', '4K', '8K'];
  if (hwMatrix?.probed) {
    const topTier = hwMatrix.maxHwTier && hwMatrix.maxHwTier !== 'SW' ? hwMatrix.maxHwTier : '';
    if (capSum) {
      capSum.textContent = topTier ? (topTier === '1080P' ? 'GPU 硬解 · 1080P' : `GPU 硬解 · 最高 ${topTier}`) : '软件解码';
      capSum.title = hwMatrix.gpuName ? `${hwMatrix.gpuName} · D3D11VA 硬解实测` : 'D3D11VA 硬件解码实测';
    }
    if (gpuSummaryEl) {
      const shortGpu = String(hwMatrix.gpuName || '')
        .replace(/^NVIDIA\s+GeForce\s+/i, '')
        .replace(/^AMD\s+Radeon(?:\(TM\))?\s+/i, 'Radeon ')
        .replace(/^Intel(?:\(R\))?\s+/i, 'Intel ')
        .trim();
      const codecText = (hwMatrix.supportedCodecs || []).slice(0, 4).join(' / ');
      gpuSummaryEl.textContent = [shortGpu || 'GPU', codecText || 'D3D11VA'].filter(Boolean).join(' · ');
      gpuSummaryEl.title = [hwMatrix.gpuName, codecText].filter(Boolean).join(' · ');
    }
    $$('#decodeHwTierRow [data-hw-tier]').forEach((chip) => {
      const tk = chip.dataset.hwTier;
      const info = hwMatrix.tiers?.[tk];
      const ok = Boolean(info?.supported);
      chip.classList.toggle('is-hw', ok);
      chip.classList.remove('is-est');
      const codecs = info?.codecs?.length ? info.codecs.join(' / ') : '';
      chip.title = ok
        ? `${tk} 硬件解码支持${codecs ? `：${codecs}` : ''}`
        : `${tk} 显卡硬件解码不支持`;
    });
  } else {
    const estTiers = caps?.tiers || null;
    let maxEst = '';
    if (estTiers) {
      for (let i = tierKeys.length - 1; i >= 0; i--) {
        if (estTiers[tierKeys[i]]?.supported) { maxEst = tierKeys[i]; break; }
      }
    }
    if (capSum) {
      capSum.textContent = maxEst ? `最高 ${maxEst} 预估` : '最高 4K 预估';
      capSum.title = '浏览器 MediaCapabilities 能力预估';
    }
    if (gpuSummaryEl) {
      const estCodecs = estTiers?.['4K']?.codecs?.length
        ? estTiers['4K'].codecs
        : estTiers?.['1080P']?.codecs || [];
      gpuSummaryEl.textContent = estCodecs.length ? `内置能力 · ${estCodecs.join(' / ')}` : '内置硬件加速';
      gpuSummaryEl.title = gpuSummaryEl.textContent;
    }
    $$('#decodeHwTierRow [data-hw-tier]').forEach((chip) => {
      const tk = chip.dataset.hwTier;
      const info = estTiers?.[tk];
      const ok = Boolean(info?.supported);
      chip.classList.remove('is-hw');
      chip.classList.toggle('is-est', ok);
      const codecs = info?.codecs?.length ? info.codecs.join(' / ') : '';
      chip.title = ok
        ? `${tk} 浏览器能力预估支持${codecs ? `：${codecs}` : ''}`
        : `${tk} 未检测到浏览器支持`;
    });
  }
  const gpuBadge = $('#nativeGpuStatusBadge');
  if (gpuBadge) {
    gpuBadge.textContent = mpvReady ? '已就绪' : '待安装';
  }
  refreshMobilePlayerUi();
}

async function setDecodeRoute(nextRoute, { applyNow = true } = {}) {
  const rawTarget = nextRoute === 'mpv_hw' ? 'mpv_vulkan' : nextRoute;
  const ai = state.aiStatus || {};
  const isMpvOpt = rawTarget === 'mpv_d3d11' || rawTarget === 'mpv_vulkan' || rawTarget === 'mpv_sw';
  if (isMpvOpt && !canUseNativeMpvDecode()) {
    promptRequiredPack(
      'native-mpv-gpu',
      '原生 GPU 硬解引擎 (D3D11 / Vulkan)',
      '该路线需先安装「原生 GPU-Next 影院内核包 (~33 MB)」，点右侧立即前往安装'
    );
    return false;
  }
  const target = normalizeDecodeRouteKey(rawTarget);
  if (target === 'webcodecs_hw' && typeof VideoDecoder !== 'function') {
    showToast('当前环境不支持 WebCodecs 解码接口', 3200);
    return false;
  }
  if ((target === 'remux_aac' || target === 'ffmpeg_transcode') && !ai.ffmpeg_ready) {
    promptRequiredPack(
      'ffmpeg-core',
      '兼容转码与无损封装',
      '兼容转码需先安装「全能解码与无损转封装包 FFmpeg (~145 MB)」，点右侧立即前往安装'
    );
    return false;
  }
  state.player.decodeRoute = target;
  saveUiPrefs({ decodeRoute: target });
  syncDecodeRouteUi();
  if (!applyNow || !state.player.open) return true;

  const curSec = Math.max(0, getActivePlaybackTime());
  if (isMpvOpt) {
    const hwdecOverride = target === 'mpv_sw' ? 'sw' : target === 'mpv_vulkan' ? 'vulkan' : 'd3d11';
    const ok = await launchNativeGpuPlayback({ hwdecOverride });
    if (ok) {
      state.player.activeDecodeBackend = target;
      state.player.activeDecodeReason=target==='mpv_sw'?'已请求 mpv CPU 软解；实际待读回':'已请求原生解码路线；实际硬件/回读待读回';
      syncDecodeRouteUi();
    }
    return ok;
  }
  showGestureToast(
    target === 'ffmpeg_transcode'
      ? '已切换兼容转码（8位 H.264 输出，HDR/10位及分辨率可能变化）'
      : `解码路线已切换：${DECODE_ROUTE_LABELS[target] || target}`,
    target === 'ffmpeg_transcode' ? 2800 : 1600
  );
  await loadActiveStream(curSec, { manualLine: true });
  return true;
}

async function launchNativeGpuPlayback({
  purifyCompatReturn = null,
  artRelaunch = null,
  interpOverride = null,
  hwdecOverride = null,
  startSecOverride = null,
  streamUrlOverride = null,
  silent = false,
} = {}) {
  const launchLoadId = state.player.streamLoadId;
  if(currentPurifyCompatLease()&&purifyCompatReturn!==currentPurifyCompatLease()){if(!silent)showGestureToast('先显式恢复原生原画，撤销本片净化权限',2300);return false;}
  if(nativeRecoveryBlockedForCurrentSource()){
    if(!silent)showGestureToast('当前线路原生模式已隔离，请先在高级画质中手动重新验证',2200);
    return false;
  }
  if (!silent || !state.aiStatus?.mpv_gpu_ready) {
    await fetchAiStatus();
  }
  if (!currentPlayback(launchLoadId)) return false;
  const ai = state.aiStatus || {};
  let interp = interpOverride ?? state.player.enhancement.interp ?? 'off';
  if (!ai.mpv_gpu_ready) {
    if (!silent) {
      promptRequiredPack(
        'native-mpv-gpu',
        '原生 GPU-Next 影院内核',
        interp === 'rife_lite_half_scale' && ai.rife_pack_installed
          ? 'RIFE 补帧包已就绪，请先下载「原生 GPU-Next 影院内核包 (~33 MB)」以承载 60 帧光流渲染'
          : '请先下载「原生 GPU-Next 影院内核包 (~33 MB)」才能开启原生播放与高阶画质引擎'
      );
    }
    return false;
  }
  if (isRifeInterpMode(interp) && !ai.rife_gpu_ready) {
    interp = 'off';
    if (!silent) {
      promptRequiredPack('ai-sr-rife-dml', 'RIFE 60 帧 AI 光流补帧');
    }
  }
  if(playbackSession.adTimeline){
    if(!silent)showGestureToast('原生解码不消费 HLS 剪辑时间轴，先恢复原片',2200);
    await loadActiveStream(getActivePlaybackTime(),{manualLine:true,forceRaw:true,savedDur:getActivePlaybackDuration(),forcedEngine:hwdecOverride==='vulkan'?'mpv_vulkan':hwdecOverride==='sw'?'mpv_sw':'mpv_d3d11',autoplay:!isActivePlaybackPaused()});
    return isEmbeddedNativeActive();
  }
  const streams = getActiveEpisodeStreams();
  const active = streams[state.player.streamIdx] || streams[0];
  const resolvedStreamUrl =
    streamUrlOverride ||
    active?.raw_proxy_url ||
    active?._resolvedRawProxyUrl ||
    active?._resolvedProxyUrl ||
    active?.url;
  if (!acceptedPlayerProxy(resolvedStreamUrl) || !String(resolvedStreamUrl).startsWith('/api/media/')) {
    if (!silent) showToast('当前无已授权的可切换播放线路');
    return false;
  }
  let sr = state.player.enhancement.super_res || 'off';
  if (isRifeInterpMode(interp) && isL4SuperRes(sr) && !ai.l4_rife_concurrent_ok) {
    sr = 'art_cnn_c4_f32';
    state.player.enhancement.super_res = sr;
    syncEnhancementUi();
    showGestureToast('为防 6-8GB 显存爆卡，已将 L4 超分切至影院超分以配合 RIFE 60 帧补帧', 3000);
  }
  const enh = state.player.enhancement;
  const rtxHdr = enh.hdr_mode === 'rtx_video_hdr';
  const curRoute = normalizeDecodeRouteKey(state.player.decodeRoute || 'auto');
  const hwdecMode =
    hwdecOverride ||
    (curRoute === 'mpv_sw' ? 'sw' : curRoute === 'mpv_d3d11' ? 'd3d11' : curRoute === 'mpv_vulkan' ? 'vulkan' : 'auto');
  const posSec = Math.max(
    0,
    startSecOverride != null && startSecOverride !== '' && Number.isFinite(Number(startSecOverride))
      ? Number(startSecOverride)
      : getActivePlaybackTime()
  );
  const durHint = getActivePlaybackDuration();
  const title = state.player.detail?.item?.title || 'Biro 影院';
  const host = getNativeHostInfo();
  const hostWid = Number(host.wid);
  const canEmbed = isWindowsDesktop() && Boolean(host.supported && Number.isSafeInteger(hostWid) && hostWid > 0);
  if (!canEmbed) {
    // Hard single-window invariant: NEVER pop out a separate external mpv window!
    if (!silent) {
      showGestureToast('当前在内置播放器内运行（仅 Windows 桌面端支持窗内原生引擎内嵌）', 2200);
    }
    return false;
  }
  const speed = Number(videoEl?.playbackRate) || 1.0;
  const volume = Math.round((videoEl?.volume ?? 1.0) * 100);
  const muted = Boolean(videoEl?.muted);
  const resumeHtmlAfterFailedNative = !videoEl?.paused && Boolean(videoEl?.currentSrc);

  if (!silent) {
    const modeHint = canEmbed
      ? host.dcomp_active
        ? '内嵌 DComp 原子合成引擎'
        : '内嵌窗口原生引擎'
      : '原生 GPU-Next 影院引擎';
    showGestureToast(
      hwdecMode === 'sw'
        ? `正在启动${modeHint} (CPU 软解)…`
        : hwdecMode === 'd3d11'
          ? `正在启动${modeHint} （正在选择后端）…`
          : `正在启动${modeHint}…`,
      1800
    );
  }

  const priorArtRendered=Boolean(artRelaunch&&state.player._embeddedFirstFrameSeen);
  state.player._suppressMpvStopResume = true;
  if(!artRelaunch)state.player._embeddedFirstFrameSeen = false;
  state.player._embeddedLaunchedAt = performance.now();
  if (canEmbed) {
    const lt = $('#loaderText');
    if (lt) lt.textContent = '正在启动原生 GPU-Next 影院引擎…';
    playerLoadingUi.begin(launchLoadId,{phase:'connecting',timeoutMs:40000});
    enterEmbeddedNativeHost();
  }
  try {
    // Wait for the real desktop bridge to acknowledge activation of this exact
    // hosted HWND; a request cannot itself prove a native surface exists.
    const hostAckDeadline = performance.now() + 1800;
    while (currentPlayback(launchLoadId) && performance.now() < hostAckDeadline) {
      const observed = getNativeHostInfo();
      if (observed.supported && observed.active && Number(observed.wid) === hostWid) break;
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    const observedHost = getNativeHostInfo();
    if (!currentPlayback(launchLoadId)) return false;
    if (!observedHost.supported || !observedHost.active || Number(observedHost.wid) !== hostWid) {
      throw new Error('当前内嵌播放器宿主未确认');
    }
    if(artRelaunch&&(!currentPlayback(artRelaunch.load_id)||artRelaunch.load_id!==launchLoadId||artRelaunch.source!==getSelectedStreamKey()||artRelaunch.session_id!==mpvRemote?.session?.session_id||artRelaunch.wid!==hostWid||artRelaunch.mode!==sr)){if(currentPlayback(launchLoadId)){state.player._suppressMpvStopResume=false;if(priorArtRendered)playerLoadingUi.ready(launchLoadId);}return false;}
    const wantsVsLaunch = isL4SuperRes(sr) || isExactArtMode(sr) || isRifeInterpMode(interp);
    const res = await apiPost('/api/native-player/launch', {
      art_relaunch:artRelaunch?{ticket:artRelaunch.ticket,session_id:artRelaunch.session_id,load_id:artRelaunch.load_id}:null,
      stream_url: resolvedStreamUrl,
      source_size_hint:spanSourceHint(),
      span_manual_animation:sr==='span_onnx'&&currentSpanChoice(),
      art_manual_animation:currentArtChoice(sr),
      title,
      start_sec: posSec,
      super_res: sr,
      sr_strength: Math.min(1.5,Math.max(0.5,Number(enh.sr_strength)||1)),
      interp: interp === 'rife_v4_26_heavy'
        ? 'rife_v4_26_heavy'
        : isRifeInterpMode(interp)
          ? 'rife_v4_25_lite'
          : interp === 'temporal_smooth'
            ? 'display_resample'
            : 'off',
      rtx_hdr: rtxHdr,
      hwdec_mode: hwdecMode,
      aspect_mode: getVideoFitMode(),
      wid: hostWid,
      speed,
      volume,
      muted,
      deband: Boolean(enh.deband),
      lut: enh.lut || 'none',
      clean_letterbox: enh.purify?.clean_letterbox_ads !== false,
      ...getNativeLetterboxPayload(enh),
      alpha_purify: buildNativeAlphaPurifyPayload(enh),
      erase_enabled: shouldArmNativeErase(enh),
      erase_boxes: buildNativeEraseBoxesPayload(enh),
      split_compare: enh.split_compare_ratio != null ? enh.split_compare_ratio : null,
      audio_dsp: enh.audio_dsp || 'native',
      vs_backend: state.settings.vsBackend || 'auto',
    }, { timeoutMs: wantsVsLaunch ? 32000 : 16000, retries: 0, signal: playbackSession.controller.signal });
    if (!currentPlayback(launchLoadId)) {
      if (res?.session?.session_id) apiPost('/api/native-player/stop', {expected_session_id:res.session.session_id}, {retries:0}).catch(() => {});
      if (!state.player.open && canEmbed) exitEmbeddedNativeHost({ stopMpv: true, suppressResume: true });
      state.player._suppressMpvStopResume = false;
      return false;
    }
    if(res?.preserve_original===true&&artRelaunch&&artRelaunch.session_id===mpvRemote?.session?.session_id&&currentPlayback(artRelaunch.load_id)){
      state.player._suppressMpvStopResume=false;if(priorArtRendered)playerLoadingUi.ready(launchLoadId);
      restoreArtPriorIfPreserved(res,artRelaunch.mode,artRelaunch.load_id,artRelaunch.source,artRelaunch.session_id);
      showGestureToast(res.error||'ArtCNN 未启用，保留当前原画',2300);return false;
    }
    if (res.ok && res.session) {
      if (res.session.embedded !== true || !res.session.session_id || Number(res.session.wid) !== hostWid
          || !getNativeHostInfo().active || Number(getNativeHostInfo().wid) !== hostWid) {
        if (res.session.session_id) apiPost('/api/native-player/stop', {expected_session_id:res.session.session_id}, {retries:0}).catch(() => {});
        exitEmbeddedNativeHost({ stopMpv: true, suppressResume: true });
        throw new Error('原生引擎未绑定当前统一播放器，已取消');
      }
      const embedded = true;
      videoEl?.pause();
      webgl?.stop();
      if (interpOverride != null) state.player.enhancement.interp = interpOverride;
      state.player._nativeSessionGeneration = launchLoadId;
      mpvRemote.start({
        title,
        initialTimePos: posSec,
        duration: durHint,
        embedded,
        session: res.session,
        aspectMode:getVideoFitMode(),
        speed,
        volume,
        muted,
      });
      if (embedded) {
        startEmbeddedHudTicker();
        clearTimeout(state.player._embeddedLoaderTimer);
        clearTimeout(state.player._embeddedStartupTimer);
        // Never reveal the native surface on a timer or a predicted timestamp.
        state.player._embeddedStartupTimer = setTimeout(() => {
          if (
            !state.player.open ||
            state.player.streamLoadId !== launchLoadId ||
            !isEmbeddedNativeActive() ||
            state.player._embeddedFirstFrameSeen
          ) {
            return;
          }
          showGestureToast('当前线路起播超时，正在秒切稳定线路…', 1800);
          exitEmbeddedNativeHost({ stopMpv: true, suppressResume: true });
          if (!active?._nativeStartupFallback) {
            if (active) active._nativeStartupFallback = true;
            loadActiveStream(posSec, { manualLine: true, forcedEngine: 'browser_native' }).catch(() => {});
          } else {
            tryFailoverStream(active, 'decode');
          }
        }, wantsVsLaunch ? 26000 : 14000);
        syncPlayPauseIcons();
        syncEnhancementUi();
        syncPurifyLookaheadLifecycle();
      }
      state.player.activeDecodeBackend = hwdecMode === 'sw' ? 'mpv_sw' : hwdecMode === 'vulkan' ? 'mpv_vulkan' : 'mpv_d3d11';
      const hostTag = embedded ? (host.dcomp_active ? '内嵌 DComp · ' : '内嵌覆盖 · ') : '';
      state.player.activeDecodeReason=hostTag+res.session.backend+' · 解码计划 '+(res.session.effective_hwdec||hwdecMode)+'；实际待读回';
      syncDecodeRouteUi();
      if (!silent) {
        const tierTag = res.session.tier ? `[${res.session.tier}] ` : '';
        const shInfo = res.session.active_shaders?.length ? ` · ${res.session.active_shaders.join('+')}` : '';
        const warnings = Array.isArray(res.session.warnings) ? res.session.warnings.filter(Boolean) : [];
        const warnSuffix = warnings.length ? ` · 提示：${warnings.join('；')}` : '';
        showToast(
          `✦ ${hostTag}${tierTag}${res.session.backend}${shInfo}${warnSuffix}`,
          warnings.length ? 4600 : 3200
        );
      }
      setTimeout(() => {
        state.player._suppressMpvStopResume = false;
      }, 450);
      return true;
    }
    if (canEmbed) exitEmbeddedNativeHost({ stopMpv: false });
    if (resumeHtmlAfterFailedNative) videoEl?.play().catch(() => {});
    state.player._suppressMpvStopResume = false;
    if (!silent) showToast(res.error || '启动原生引擎失败', 3600);
    return false;
  } catch (e) {
    if (!currentPlayback(launchLoadId)) return false;
    if (canEmbed) exitEmbeddedNativeHost({ stopMpv: false });
    if (resumeHtmlAfterFailedNative) videoEl?.play().catch(() => {});
    state.player._suppressMpvStopResume = false;
    if (!silent) showToast(`启动原生引擎失败：${e.message}`, 3600);
    return false;
  }
}

let alphaCropCanvas = null;
let alphaCropCtx = null;

function computeUnionNormalizedBox(boxes) {
  let x0 = 1, y0 = 1, x1 = 0, y1 = 0;
  for (const b of boxes || []) {
    const bx0 = Array.isArray(b) ? b[0] : b?.x0;
    const by0 = Array.isArray(b) ? b[1] : b?.y0;
    const bx1 = Array.isArray(b) ? b[2] : b?.x1;
    const by1 = Array.isArray(b) ? b[3] : b?.y1;
    if (bx1 > bx0 + 0.005 && by1 > by0 + 0.005) {
      x0 = Math.min(x0, bx0);
      y0 = Math.min(y0, by0);
      x1 = Math.max(x1, bx1);
      y1 = Math.max(y1, by1);
    }
  }
  if (x1 <= x0 + 0.005 || y1 <= y0 + 0.005) return null;
  const padX = Math.min(0.035, (x1 - x0) * 0.08 + 0.012);
  const padY = Math.min(0.035, (y1 - y0) * 0.14 + 0.012);
  return [
    Math.max(0, x0 - padX),
    Math.max(0, y0 - padY),
    Math.min(1, x1 + padX),
    Math.min(1, y1 + padY),
  ];
}

// The proxy token is already an opaque per-source 256-bit identity. Use half
// as the cache discriminator, not the full token or raw signed URL/query.
function alphaMatteSourceScope(proxyUrl) {
  const match = String(proxyUrl || '').match(/(?:^|\/)api\/media\/([a-f0-9]{64})(?:[/?#]|$)/i);
  if (match) return 'source-' + match[1].slice(0,32).toLowerCase();
  // No admitted opaque source identity: scope estimates to this playback only.
  const bytes = new Uint8Array(16);
  if (globalThis.crypto?.getRandomValues) {
    globalThis.crypto.getRandomValues(bytes);
    return 'local-' + [...bytes].map(x=>x.toString(16).padStart(2,'0')).join('');
  }
  return 'local-' + Date.now().toString(36) + '-' + Math.random().toString(36).slice(2);
}

function buildAlphaCacheKey(roi) {
  const p = state.player;
  const base = p.purifyScanKey || p.detail?.item?.id || 'stream';
  if (!p.purifyAlphaSourceScope) p.purifyAlphaSourceScope = alphaMatteSourceScope('');
  const source = p.purifyAlphaSourceScope;
  if (!roi) return `${base}|${source}|roi`;
  const q = roi.map((v) => Math.round(v * 40)).join('_');
  return `${base}|${source}|a4_${q}`;
}

function lumaSigMad(a, b) {
  if (!a || !b || a.length !== b.length) return 999;
  let sum = 0;
  for (let i = 0; i < a.length; i++) sum += Math.abs(a[i] - b[i]);
  return sum / a.length;
}

function sameAlphaMatteRoi(a, b) {
  const valid = roi => Array.isArray(roi) && roi.length === 4 &&
    roi.every(v => Number.isFinite(v) && v >= 0 && v <= 1) && roi[2] > roi[0] && roi[3] > roi[1];
  // Rust serializes f32 ROI coordinates; allow only round-trip precision, not bucket-size drift.
  return valid(a) && valid(b) && a.every((v, i) => Math.abs(v-b[i]) <= 0.000001);
}

function captureAlphaMatteScope(runId = state.player.purifyScanRunId) {
  const p = state.player;
  return {runId, revision:p.purifyAlphaRevision || 0, key:p.purifyAlphaKey,
    roi:Array.isArray(p.purifyAlphaRoi)?p.purifyAlphaRoi.slice():null};
}

function alphaMatteScopeCurrent(scope, res = null) {
  const p = state.player;
  return Boolean(p.open && scope && scope.runId === p.purifyScanRunId &&
    scope.revision === (p.purifyAlphaRevision || 0) && scope.key && scope.key === p.purifyAlphaKey &&
    sameAlphaMatteRoi(scope.roi, p.purifyAlphaRoi) &&
    (!res || (res.cache_key === scope.key && sameAlphaMatteRoi(res.roi, scope.roi))));
}

function resetAlphaMatteRegion(roi) {
  const p = state.player;
  p.purifyAlphaRevision = (p.purifyAlphaRevision || 0) + 1;
  p.purifyAlphaRoi = Array.isArray(roi)?roi.slice():null;
  p.purifyAlphaKey = roi ? buildAlphaCacheKey(roi) : '';
  p.purifyAlphaSamples = [];
  p.purifyAlphaSampleSigs = [];
  p.purifyAlphaSolvedAtCount = 0;
  p.purifyAlphaMatte = null;
  p.purifyAlphaJob = null;
  p.purifyAlphaBusy = false;
  if (typeof webgl.clearAlphaMatte === 'function') webgl.clearAlphaMatte();
}

function applySolvedAlphaMatteToWebgl(res, scope) {
  if (!res?.ok || res.strategy === 'empty' || !alphaMatteScopeCurrent(scope, res)) return false;

  const isOpaqueWatermark =
    res.strategy === 'opaque' ||
    (Number(res.mean_alpha || 0) >= 0.72 && Number(res.confidence || 0) < 0.38);

  if (isOpaqueWatermark) {
    if (typeof webgl.clearAlphaMatte === 'function') webgl.clearAlphaMatte();
    state.player.purifyAlphaMatte = {
      ...res,
      strategy: 'opaque',
    };
    updatePurifyLookaheadUi();
    if (isTouchPlayerShell()) refreshMobilePlayerUi();
    return true;
  }

  state.player.purifyAlphaMatte = res;
  // The receipt proves this ROI; never overwrite the currently selected region with an old reply.
  // If native mpv is active, hot-push calibrated alpha_purify parameters with zero restart!
  if (isEmbeddedNativeActive()) {
    mpvRemote
      .hotUpdate({ alpha_purify: buildNativeAlphaPurifyPayload(state.player.enhancement) })
      .catch(() => {});
    updatePurifyLookaheadUi();
    return true;
  }
  if (!res.matte_b64) {
    updatePurifyLookaheadUi();
    return true;
  }
  const img = new Image();
  img.onload = () => {
    if (!alphaMatteScopeCurrent(scope, res) || state.player.purifyAlphaMatte !== res) return;
    webgl.setAlphaMatte(img, res.roi, {
      meanAlpha: res.mean_alpha,
      confidence: res.confidence,
      strategy: res.strategy,
      framesUsed: res.frames_used,
      cached: Boolean(res.cached),
      strength: 1.0,
    });
    updatePurifyLookaheadUi();
    if (isTouchPlayerShell()) refreshMobilePlayerUi();
  };
  img.src = res.matte_b64;
  return true;
}

async function tryLoadCachedAlphaMatte(cacheKey, runId) {
  if (!cacheKey || window.__BIRO_STATIC_WEB__) return false;
  const scope = captureAlphaMatteScope(runId);
  if (scope.key !== cacheKey || !alphaMatteScopeCurrent(scope)) return false;
  const priorMatte = state.player.purifyAlphaMatte;
  const priorJob = state.player.purifyAlphaJob;
  try {
    const res = await apiGet(`/api/purify/alpha-cache/${encodeURIComponent(cacheKey)}`);
    if (state.player.purifyAlphaMatte !== priorMatte || state.player.purifyAlphaJob !== priorJob) return false;
    if (res?.ok && res.matte_b64 && res.strategy && res.strategy !== 'empty') {
      return applySolvedAlphaMatteToWebgl(res, scope);
    }
  } catch {
    // non-fatal
  }
  return false;
}

// Lightweight on-device Canvas P1 Alpha Matte solver (fallback for pure-static Web / mobile without Rust server)
function solveAlphaMatteClientLight(cacheKey, roi, frameImages) {
  return new Promise((resolve) => {
    const k = frameImages.length;
    if (k < 6) return resolve({ ok: false });
    const loaded = [];
    let pending = k;
    const finish = () => {
      if (loaded.length < 6) return resolve({ ok: false });
      const w = Math.min(224, loaded[0].naturalWidth || 160);
      const h = Math.min(128, loaded[0].naturalHeight || 90);
      const N = w * h;
      const c = document.createElement('canvas');
      c.width = w;
      c.height = h;
      const ctx2 = c.getContext('2d', { willReadFrequently: true });
      if (!ctx2) return resolve({ ok: false });
      const frames = [];
      for (const img of loaded) {
        ctx2.drawImage(img, 0, 0, w, h);
        const px = ctx2.getImageData(0, 0, w, h).data;
        const arr = new Float32Array(N * 3);
        for (let i = 0; i < N; i++) {
          arr[i * 3] = px[i * 4] / 255;
          arr[i * 3 + 1] = px[i * 4 + 1] / 255;
          arr[i * 3 + 2] = px[i * 4 + 2] / 255;
        }
        frames.push(arr);
      }
      const F = frames.length;
      const gxBuf = new Float32Array(F);
      const gyBuf = new Float32Array(F);
      const gradMag = new Float32Array(N);
      for (let y = 1; y < h - 1; y++) {
        for (let x = 1; x < w - 1; x++) {
          const idx = y * w + x;
          let m2 = 0;
          for (let ch = 0; ch < 3; ch++) {
            for (let fi = 0; fi < F; fi++) {
              const f = frames[fi];
              gxBuf[fi] = Math.abs(0.5 * (f[(idx + 1) * 3 + ch] - f[(idx - 1) * 3 + ch]));
              gyBuf[fi] = Math.abs(0.5 * (f[(idx + w) * 3 + ch] - f[(idx - w) * 3 + ch]));
            }
            gxBuf.sort();
            gyBuf.sort();
            const mx = gxBuf[F >> 1];
            const my = gyBuf[F >> 1];
            m2 += mx * mx + my * my;
          }
          gradMag[idx] = Math.sqrt(m2);
        }
      }
      const support = new Uint8Array(N);
      let sCnt = 0;
      for (let i = 0; i < N; i++) {
        if (gradMag[i] > 0.024) {
          support[i] = 1;
          sCnt++;
        }
      }
      if (sCnt < 10) return resolve({ ok: false });
      // 1px close to cover stroke interiors
      const sup2 = new Uint8Array(support);
      for (let y = 1; y < h - 1; y++) {
        for (let x = 1; x < w - 1; x++) {
          const idx = y * w + x;
          if (support[idx - 1] || support[idx + 1] || support[idx - w] || support[idx + w]) sup2[idx] = 1;
        }
      }
      // Estimate clean local bg per frame via 6 Jacobi sweeps
      const bgs = frames.map((f) => new Float32Array(f));
      const tmp = new Float32Array(N * 3);
      for (const bg of bgs) {
        for (let it = 0; it < 6; it++) {
          for (let y = 1; y < h - 1; y++) {
            for (let x = 1; x < w - 1; x++) {
              const idx = y * w + x;
              if (!sup2[idx]) continue;
              for (let ch = 0; ch < 3; ch++) {
                tmp[idx * 3 + ch] =
                  0.25 *
                  (bg[(idx - 1) * 3 + ch] +
                    bg[(idx + 1) * 3 + ch] +
                    bg[(idx - w) * 3 + ch] +
                    bg[(idx + w) * 3 + ch]);
              }
            }
          }
          for (let i = 0; i < N; i++) {
            if (sup2[i]) {
              bg[i * 3] = tmp[i * 3];
              bg[i * 3 + 1] = tmp[i * 3 + 1];
              bg[i * 3 + 2] = tmp[i * 3 + 2];
            }
          }
        }
      }
      const outData = ctx2.createImageData(w, h);
      let aSum = 0, aCnt = 0;
      for (let i = 0; i < N; i++) {
        if (!sup2[i]) continue;
        let mb0 = 0, mb1 = 0, mb2 = 0, mi0 = 0, mi1 = 0, mi2 = 0;
        for (let fi = 0; fi < F; fi++) {
          const b = bgs[fi], f = frames[fi];
          mb0 += b[i * 3]; mb1 += b[i * 3 + 1]; mb2 += b[i * 3 + 2];
          mi0 += f[i * 3]; mi1 += f[i * 3 + 1]; mi2 += f[i * 3 + 2];
        }
        mb0 /= F; mb1 /= F; mb2 /= F; mi0 /= F; mi1 /= F; mi2 /= F;
        let cov = 0, varB = 0;
        for (let fi = 0; fi < F; fi++) {
          const b = bgs[fi], f = frames[fi];
          const db0 = b[i * 3] - mb0, db1 = b[i * 3 + 1] - mb1, db2 = b[i * 3 + 2] - mb2;
          const di0 = f[i * 3] - mi0, di1 = f[i * 3 + 1] - mi1, di2 = f[i * 3 + 2] - mi2;
          cov += db0 * di0 + db1 * di1 + db2 * di2;
          varB += db0 * db0 + db1 * db1 + db2 * db2;
        }
        if (varB < 1e-4) continue;
        const s = Math.max(0.08, Math.min(1.0, cov / varB));
        const a = Math.max(0, Math.min(0.92, 1.0 - s));
        if (a < 0.065) continue;
        const wr = Math.max(0, Math.min(1, (mi0 - s * mb0) / a));
        const wg = Math.max(0, Math.min(1, (mi1 - s * mb1) / a));
        const wb = Math.max(0, Math.min(1, (mi2 - s * mb2) / a));
        outData.data[i * 4] = Math.round(wr * 255);
        outData.data[i * 4 + 1] = Math.round(wg * 255);
        outData.data[i * 4 + 2] = Math.round(wb * 255);
        outData.data[i * 4 + 3] = Math.round(a * 255);
        aSum += a;
        aCnt++;
      }
      ctx2.putImageData(outData, 0, 0);
      const meanA = aCnt > 0 ? aSum / aCnt : 0;
      resolve({
        ok: aCnt >= 10,
        cache_key: cacheKey,
        cached: false,
        roi,
        width: w,
        height: h,
        matte_b64: c.toDataURL('image/png'),
        stroke_mask_b64: '',
        mean_alpha: meanA,
        coverage_ratio: aCnt / N,
        confidence: aCnt >= 10 ? 0.72 : 0,
        frames_used: F,
        strategy: meanA <= 0.72 ? 'deblend' : meanA <= 0.85 ? 'hybrid' : 'opaque',
      });
    };
    for (const src of frameImages) {
      const im = new Image();
      im.onload = () => {
        loaded.push(im);
        if (--pending === 0) finish();
      };
      im.onerror = () => {
        if (--pending === 0) finish();
      };
      im.src = src;
    }
  });
}

async function triggerAlphaMatteSolve({ force = false } = {}) {
  const tierInfo = getPurifyDeviceTier();
  if (!tierInfo.allowAlphaDeblend || state.player.purifyAlphaBusy) return;
  const roi = state.player.purifyAlphaRoi;
  const samples = state.player.purifyAlphaSamples || [];
  if (!roi || samples.length < tierInfo.minAlphaSamples) return;

  const cacheKey = state.player.purifyAlphaKey || buildAlphaCacheKey(roi);
  state.player.purifyAlphaKey = cacheKey;
  const scope = captureAlphaMatteScope();
  if (!alphaMatteScopeCurrent(scope)) return;
  state.player.purifyAlphaBusy = true;
  state.player.purifyAlphaJob = scope;
  state.player.purifyAlphaSolvedAtCount = samples.length;

  try {
    let res = null;
    if (!window.__BIRO_STATIC_WEB__) {
      res = await apiPost('/api/purify/alpha-solve', {
        cache_key: cacheKey,
        roi,
        frames_b64: samples.slice(0, tierInfo.maxAlphaSamples),
        force,
      });
    }
    if (!alphaMatteScopeCurrent(scope) || state.player.purifyAlphaJob !== scope) return;
    if (!res?.ok) {
      res = await solveAlphaMatteClientLight(cacheKey, roi, samples.slice(0, 14));
    }
    if (res?.ok && alphaMatteScopeCurrent(scope) && state.player.purifyAlphaJob === scope) {
      applySolvedAlphaMatteToWebgl(res, scope);
    }
  } catch {
    // non-fatal
  } finally {
    // A prior source/region's completion cannot clear another solve's admission.
    if (state.player.purifyAlphaJob === scope) {
      state.player.purifyAlphaJob = null;
      state.player.purifyAlphaBusy = false;
      updatePurifyLookaheadUi();
      if (isTouchPlayerShell()) refreshMobilePlayerUi();
    }
  }
}

function collectAlphaMatteFrameFromSource(sourceEl, roi, { fromScanner = false } = {}) {
  const tierInfo = getPurifyDeviceTier();
  if (!tierInfo.allowAlphaDeblend || !sourceEl || !roi) return;
  if (!sourceEl.videoWidth || !sourceEl.videoHeight) return;

  const now = performance.now();
  if (!fromScanner && now - (state.player.purifyAlphaLastCollectAt || 0) < 420) return;

  // Reset collector if ROI shifted significantly (> 5%)
  const prevRoi = state.player.purifyAlphaRoi;
  if (
    !prevRoi ||
    Math.abs(prevRoi[0] - roi[0]) > 0.05 ||
    Math.abs(prevRoi[1] - roi[1]) > 0.05 ||
    Math.abs(prevRoi[2] - roi[2]) > 0.05 ||
    Math.abs(prevRoi[3] - roi[3]) > 0.05
  ) {
    resetAlphaMatteRegion(roi);
    tryLoadCachedAlphaMatte(state.player.purifyAlphaKey, state.player.purifyScanRunId);
  }

  // Stop collecting once we already hit full sample target and solved cleanly
  const samples = state.player.purifyAlphaSamples;
  if (
    samples.length >= tierInfo.maxAlphaSamples &&
    state.player.purifyAlphaMatte?.ok &&
    state.player.purifyAlphaMatte.strategy !== 'empty'
  ) {
    return;
  }

  const vw = sourceEl.videoWidth;
  const vh = sourceEl.videoHeight;
  const r = state.player.purifyAlphaRoi;
  const sx = Math.max(0, Math.floor(r[0] * vw));
  const sy = Math.max(0, Math.floor(r[1] * vh));
  const sw = Math.max(16, Math.min(vw - sx, Math.ceil((r[2] - r[0]) * vw)));
  const sh = Math.max(12, Math.min(vh - sy, Math.ceil((r[3] - r[1]) * vh)));
  const scale = Math.min(1.0, 360 / sw, 200 / sh);
  const cw = Math.max(16, Math.round(sw * scale));
  const ch = Math.max(12, Math.round(sh * scale));

  if (!alphaCropCanvas) {
    alphaCropCanvas = document.createElement('canvas');
    alphaCropCtx = alphaCropCanvas.getContext('2d', { willReadFrequently: true });
  }
  if (!alphaCropCtx) return;
  if (alphaCropCanvas.width !== cw || alphaCropCanvas.height !== ch) {
    alphaCropCanvas.width = cw;
    alphaCropCanvas.height = ch;
  }
  try {
    alphaCropCtx.drawImage(sourceEl, sx, sy, sw, sh, 0, 0, cw, ch);
  } catch {
    return;
  }

  // Compute compact 16-point ROI luma signature to ensure diverse backgrounds!
  const px = alphaCropCtx.getImageData(0, 0, cw, ch).data;
  const sig = new Float32Array(16);
  const step = Math.max(1, Math.floor((cw * ch) / 16));
  for (let i = 0; i < 16; i++) {
    const o = Math.min(cw * ch - 1, i * step) * 4;
    sig[i] = px[o] * 0.2126 + px[o + 1] * 0.7152 + px[o + 2] * 0.0722;
  }
  const prevSigs = state.player.purifyAlphaSampleSigs || [];
  const isDiverse = prevSigs.slice(-6).every((ps) => lumaSigMad(ps, sig) >= 5.5);
  if (!isDiverse && prevSigs.length > 0) return;

  let b64 = '';
  try {
    b64 = alphaCropCanvas.toDataURL('image/png');
  } catch {
    return;
  }
  state.player.purifyAlphaLastCollectAt = now;
  samples.push(b64);
  prevSigs.push(sig);
  if (samples.length > tierInfo.maxAlphaSamples) {
    samples.shift();
    prevSigs.shift();
  }

  // Trigger initial fast solve at minAlphaSamples (6-8 frames), and high-precision refine at maxAlphaSamples!
  const solvedAt = state.player.purifyAlphaSolvedAtCount || 0;
  if (
    samples.length >= tierInfo.minAlphaSamples &&
    (solvedAt === 0 || (samples.length >= tierInfo.maxAlphaSamples && solvedAt < tierInfo.maxAlphaSamples))
  ) {
    triggerAlphaMatteSolve({ force: solvedAt > 0 });
  } else {
    updatePurifyLookaheadUi();
  }
}

async function runBackgroundAlphaMatteCalibration() {
  if (!state.player.open || !state.player.purifyScanUrl) return;
  const runId = state.player.purifyScanRunId;
  const rois = state.player.enhancement.purify?.fallback_rois || [];
  const roi =
    rois.length > 0
      ? [
          rois[rois.length - 1].x,
          rois[rois.length - 1].y,
          Math.min(1, rois[rois.length - 1].x + rois[rois.length - 1].w),
          Math.min(1, rois[rois.length - 1].y + rois[rois.length - 1].h),
        ]
      : state.player.purifyAlphaRoi || [0.8, 0.03, 0.96, 0.11];
  const ready = await ensurePurifyScanVideoReady(runId);
  if (!ready || runId !== state.player.purifyScanRunId || !state.player.open) return;
  const sv = $('#purifyScanVideo');
  if (!sv) return;
  const dur = Number.isFinite(sv.duration) && sv.duration > 20 ? sv.duration : Math.max(60, getActivePlaybackDuration() || 120);
  const startT = Math.min(dur * 0.08, 30);
  const endT = Math.max(startT + 20, dur * 0.85);
  const steps = 10;
  for (let i = 0; i < steps; i++) {
    if (runId !== state.player.purifyScanRunId || !state.player.open) return;
    const t = startT + ((endT - startT) * i) / Math.max(1, steps - 1);
    const ok = await seekPurifyScanVideo(t, runId);
    if (!ok || runId !== state.player.purifyScanRunId || !state.player.open) return;
    collectAlphaMatteFrameFromSource(sv, roi, { fromScanner: true });
    if (state.player.purifyAlphaMatte?.ok && state.player.purifyAlphaMatte.strategy !== 'empty') {
      break;
    }
  }
  if (
    runId === state.player.purifyScanRunId &&
    state.player.open &&
    (state.player.purifyAlphaSamples?.length || 0) >= 6 &&
    !state.player.purifyAlphaBusy
  ) {
    await triggerAlphaMatteSolve({ force: true });
  }
}

async function recalibrateAlphaMatte() {
  const key = state.player.purifyAlphaKey;
  resetAlphaMatteRegion(state.player.purifyAlphaRoi);
  const revision = state.player.purifyAlphaRevision;
  const runId = state.player.purifyScanRunId;
  if (key && !window.__BIRO_STATIC_WEB__) {
    try {
      await fetch(`/api/purify/alpha-cache/${encodeURIComponent(key)}`, { method: 'DELETE' });
    } catch {
      // non-fatal
    }
  }
  if (!state.player.open || runId !== state.player.purifyScanRunId || revision !== state.player.purifyAlphaRevision) return;
  webgl.resetStaticGradTracker();
  updatePurifyLookaheadUi();
  if (isTouchPlayerShell()) refreshMobilePlayerUi();
  showGestureToast('正在后台多帧校准静态台标 Alpha Matte（原生 mpv 零中断）…', 1800);
  if (isEmbeddedNativeActive() && state.player.purifyScanUrl) {
    runBackgroundAlphaMatteCalibration().catch(() => {});
  }
}

// ==================== P2: PC-Only Offline 16-bit Lossless Clean Export ====================
function stopPurifyExportPoller() {
  if (state.player.purifyExportPollTimer) {
    clearInterval(state.player.purifyExportPollTimer);
    state.player.purifyExportPollTimer = null;
  }
}

async function pollPurifyExportStatus() {
  if (window.__BIRO_STATIC_WEB__) return;
  try {
    const res = await apiGet('/api/purify/export-status');
    if (res?.ok && res.status) {
      state.player.purifyExportStatus = res.status;
      syncPurifyUi();
      if (!res.status.running) {
        stopPurifyExportPoller();
        if (res.status.state === 'done') {
          showToast(purifyExportPresentation(res.status).text, 3800);
        } else if (res.status.state === 'error' && res.status.error) {
          showToast(`导出失败：${res.status.error}`, 3600);
        }
      }
    }
  } catch {
    // non-fatal
  }
}

async function startPurifyOfflineExport() {
  const tierInfo = getPurifyDeviceTier();
  if (!tierInfo.allowOfflineExport) {
    showGestureToast('8-bit H.264 有损编码导出仅支持 PC 桌面端', 1800);
    return;
  }
  const activeStream = getActiveEpisodeStreams()[state.player.streamIdx] || getActiveEpisodeStreams()[0];
  const streamUrl =
    state.player.purifyScanUrl ||
    activeStream?._resolvedRawProxyUrl ||
    activeStream?._resolvedProxyUrl ||
    activeStream?.url ||
    videoEl?.currentSrc ||
    '';
  if (!streamUrl) {
    showGestureToast('当前暂无可导出的视频流', 1600);
    return;
  }
  const title = state.player.detail?.item?.title || 'Biro_Clean';
  const ep = state.player.detail?.episodes?.[state.player.episodeIdx];
  const epLabel = ep?.name ? `${title}_${ep.name}` : title;
  const rois = state.player.enhancement.purify?.fallback_rois || [];
  const primaryRoi = rois.length > 0 ? rois[rois.length - 1] : null;
  const roi =
    state.player.purifyAlphaRoi ||
    (primaryRoi
      ? [
          primaryRoi.x,
          primaryRoi.y,
          Math.min(1, primaryRoi.x + primaryRoi.w),
          Math.min(1, primaryRoi.y + primaryRoi.h),
        ]
      : [0.8, 0.03, 0.96, 0.11]);

  const authorized = $('#purifyAuthorizedMedia');
  if (!authorized?.checked) {
    showToast('请确认仅处理你有权使用、修改及导出的素材。');
    return;
  }
  authorized.checked = false;
  try {
    const res = await apiPost('/api/purify/export-clean', {
      authorized_media: true,
      stream_url: streamUrl,
      title: epLabel,
      cache_key: state.player.purifyAlphaKey || '',
      roi,
      mode: 'auto',
    });
    if (!res?.ok) {
      if (res?.need_pack) {
        promptRequiredPack(res.need_pack, '8-bit H.264 有损编码去水印导出', res.error || '');
      } else {
        showToast(res?.error || '启动 8-bit H.264 有损编码导出失败', 3200);
      }
      return;
    }
    state.player.purifyExportStatus = res.status;
    syncPurifyUi();
    stopPurifyExportPoller();
    state.player.purifyExportPollTimer = setInterval(pollPurifyExportStatus, 900);
    showGestureToast('✦ 已启动 8-bit H.264 有损编码去台标导出（音轨处理以实际导出为准）', 2200);
  } catch (err) {
    showToast(`导出启动异常：${err?.message || err}`, 3000);
  }
}

async function cancelPurifyOfflineExport() {
  if (window.__BIRO_STATIC_WEB__) return;
  try {
    const res = await apiPost('/api/purify/export-cancel', {});
    if (res?.status) state.player.purifyExportStatus = res.status;
    stopPurifyExportPoller();
    syncPurifyUi();
    showGestureToast('已取消 8-bit H.264 有损编码导出', 1400);
  } catch {
    // non-fatal
  }
}

async function openPurifyExportFolder() {
  const dir = state.player.purifyExportStatus?.output_dir;
  if (!dir || window.__BIRO_STATIC_WEB__) return;
  try {
    await apiPost('/api/storage/open-folder', { path: dir });
  } catch {
    showToast(`导出路径：${dir}`, 3200);
  }
}

// Fast native-crop active-box re-verifier (runs every ~1.1s while webgl.ocrBox0Live is active):
// Draws live frame at 1024xH and delegates stroke-isolated Dual-Pass OCR crop directly to Rust,
// immediately shuts OFF on non-ad dialogue subtitles, and requires >= 2 consecutive empty misses
// to prevent 1-frame flash-back during brief fades/occlusions.
async function reverifyActiveOcrBoxes(curSec, { force = false } = {}) {
  if (!state.player.open || !state.player.purifyOcrAvailable) return;
  if ((state.player.enhancement.purify?.watermark_mode || 'off') === 'off') return;
  if (state.player.purifyReverifyBusy || state.player.isDraggingSeek) return;
  if (!videoEl || videoEl.readyState < 2 || videoEl.videoWidth <= 0 || videoEl.videoHeight <= 0) return;

  const liveBoxes = [];
  for (let i = 0; i < 4; i++) {
    const lb = webgl[`ocrBox${i}Live`];
    if (Array.isArray(lb) && lb[2] > lb[0] + 0.005 && lb[3] > lb[1] + 0.005) {
      liveBoxes.push(lb.slice());
    }
  }
  if (!liveBoxes.length) return;

  const now = performance.now();
  if (!force && now - (state.player.purifyLastReverifyAt || 0) < 1150) return;
  state.player.purifyLastReverifyAt = now;
  state.player.purifyReverifyBusy = true;

  const runId = state.player.purifyScanRunId;
  const probeSec = Number.isFinite(curSec) ? curSec : (videoEl.currentTime || 0);

  try {
    const vw = videoEl.videoWidth;
    const vh = videoEl.videoHeight;
    const ocrW = Math.min(1280, vw);
    const ocrH = Math.max(256, Math.min(720, Math.round(ocrW * (vh / vw))));
    if (!purifyOcrCanvas) {
      purifyOcrCanvas = document.createElement('canvas');
      purifyOcrCtx = purifyOcrCanvas.getContext('2d');
    }
    if (!purifyOcrCtx) return;
    if (purifyOcrCanvas.width !== ocrW || purifyOcrCanvas.height !== ocrH) {
      purifyOcrCanvas.width = ocrW;
      purifyOcrCanvas.height = ocrH;
    }

    let frameB64 = '';
    try {
      purifyOcrCtx.drawImage(videoEl, 0, 0, ocrW, ocrH);
      frameB64 = purifyOcrCanvas.toDataURL('image/jpeg', 0.88);
    } catch {
      return;
    }

    const protectSubs = state.player.enhancement.purify?.protect_bottom_subtitles !== false;
    const padX = 0.045;
    const padY = 0.055;
    const keptBoxes = [];
    let matchedText = '';
    let confirmedChecks = 0;
    let adHits = 0;
    let partialAdHits = 0;
    let cleanDialogueInSubtitleZone = false;
    let boxesExpanded = false;

    for (const box of liveBoxes) {
      if (runId !== state.player.purifyScanRunId || !state.player.open || state.player.isDraggingSeek) return;
      const cx0 = Math.max(0, box[0] - padX);
      const cy0 = Math.max(0, box[1] - padY);
      const cx1 = Math.min(1, box[2] + padX);
      const cy1 = Math.min(1, box[3] + padY);

      let res = null;
      try {
        if (typeof window.__BIRO_NATIVE__?.ocrProbe === 'function') {
          const nativeLines = await window.__BIRO_NATIVE__.ocrProbe(frameB64, [cx0, cy0, cx1, cy1]);
          if (Array.isArray(nativeLines)) {
            res = await apiPost('/api/purify/classify-lines', {
              lines: nativeLines,
              protect_bottom_subtitles: protectSubs,
              engine: window.__BIRO_NATIVE__?.ocrEngine || 'native-mobile-ocr',
            });
          }
        }
        if (!res) {
          res = await apiPost('/api/purify/ocr-probe', {
            image_b64: frameB64,
            protect_bottom_subtitles: protectSubs,
            crop: [cx0, cy0, cx1, cy1],
          });
        }
      } catch {
        continue;
      }
      if (runId !== state.player.purifyScanRunId || !state.player.open || state.player.isDraggingSeek) return;
      if (res && res.available === false) {
        state.player.purifyOcrAvailable = false;
        updatePurifyLookaheadUi();
        return;
      }
      if (res && res.ok) {
        confirmedChecks += 1;
        const resBoxes = res.is_ad ? sanitizeOcrBoxes(res.boxes) : [];
        if (res.is_ad && resBoxes.length > 0) {
          adHits += 1;
          let ux0 = box[0];
          let uy0 = box[1];
          let ux1 = box[2];
          let uy1 = box[3];
          let boxText = '';
          for (const rb of resBoxes) {
            if (rb.x0 < ux0 - 0.002 || rb.y0 < uy0 - 0.002 || rb.x1 > ux1 + 0.002 || rb.y1 > uy1 + 0.002) {
              boxesExpanded = true;
            }
            ux0 = Math.min(ux0, rb.x0);
            uy0 = Math.min(uy0, rb.y0);
            ux1 = Math.max(ux1, rb.x1);
            uy1 = Math.max(uy1, rb.y1);
            if (rb.text) boxText = boxText ? `${boxText} · ${rb.text}` : rb.text;
          }
          keptBoxes.push({ x0: ux0, y0: uy0, x1: ux1, y1: uy1, text: boxText.slice(0, 48) });
          if (boxText.length > matchedText.length) matchedText = boxText.slice(0, 48);
        } else if (res.has_partial_ad_signal) {
          // Partial gambling token/URL/digits detected on bright/noisy background -> HOLD locked box stably!
          partialAdHits += 1;
          keptBoxes.push({ x0: box[0], y0: box[1], x1: box[2], y1: box[3], text: '' });
        } else if (res.has_clean_dialogue && box[3] >= 0.78) {
          cleanDialogueInSubtitleZone = true;
        }
      }
    }

    if (confirmedChecks === 0 || runId !== state.player.purifyScanRunId || !state.player.open || state.player.isDraggingSeek) {
      return;
    }
    const nowSec = videoEl.currentTime || probeSec;
    if (Math.abs(nowSec - probeSec) > 2.5) return;

    const timeline = state.player.purifyTimeline;
    if (adHits === 0 && partialAdHits === 0) {
      // Visual stroke persistence check: if crisp text strokes are STILL visibly inside the locked box,
      // require 4 consecutive empty OCR misses (~4.4s) so bright scene flashes NEVER interrupt erasure!
      const stillVisibleVisually = liveBoxes.some(
        (b) => typeof webgl._nativeRoiHasOverlayText === 'function' && webgl._nativeRoiHasOverlayText(videoEl, b)
      );
      let shouldShutOff = false;
      if (cleanDialogueInSubtitleZone) {
        // Verified clean non-ad Chinese dialogue appeared inside bottom subtitle area -> shut OFF cleanly
        state.player.purifyReverifyMissCount = 0;
        shouldShutOff = true;
      } else {
        state.player.purifyReverifyMissCount = (state.player.purifyReverifyMissCount || 0) + 1;
        const missThreshold = stillVisibleVisually ? 6 : 3;
        if (state.player.purifyReverifyMissCount >= missThreshold) {
          state.player.purifyReverifyMissCount = 0;
          shouldShutOff = true;
        } else {
          // Hold steady smoothly across transient miss and re-check ~800ms later with zero flicker gap
          state.player.purifyLastReverifyAt = performance.now() - 350;
          const dur = Number.isFinite(videoEl.duration) && videoEl.duration > 0 ? videoEl.duration : nowSec + 5;
          if (timeline && Array.isArray(timeline.intervals)) {
            for (const iv of timeline.intervals) {
              if (nowSec >= iv.startSec - 0.35 && nowSec <= iv.endSec + 0.25) {
                iv.endSec = Math.min(dur, Math.max(iv.endSec, nowSec + 1.3));
              }
            }
          }
        }
      }

      if (shouldShutOff) {
        pushOcrBoxesToWebgl([], '', null);
        if (timeline && Array.isArray(timeline.intervals)) {
          let mutated = false;
          const nextIntervals = [];
          for (const iv of timeline.intervals) {
            if (nowSec >= iv.startSec - 0.35 && nowSec <= iv.endSec + 0.25) {
              mutated = true;
              const trimmedEnd = Math.max(iv.startSec + 0.5, nowSec - 0.15);
              if (trimmedEnd + 0.10 < nowSec) {
                iv.endSec = trimmedEnd;
                nextIntervals.push(iv);
              }
            } else {
              nextIntervals.push(iv);
            }
          }
          // Unmark upcoming 6 buckets so if the watermark was only occluded and reappears, live probe catches it immediately!
          const curB = toPurifyBucket(nowSec);
          for (let b = curB + 1; b <= curB + 6; b++) {
            timeline.scanned?.delete(b);
          }
          if (mutated) {
            timeline.intervals = nextIntervals;
            savePurifyTimelineCache(state.player.purifyScanKey, timeline);
            updatePurifyLookaheadUi();
          }
        }
      }
    } else {
      // Ad or partial ad signal confirmed -> reset empty miss counter, extend endSec +2.8s smoothly!
      state.player.purifyReverifyMissCount = 0;
      const dur = Number.isFinite(videoEl.duration) && videoEl.duration > 0 ? videoEl.duration : nowSec + 5;
      let activeCleanRef = null;
      let mergedActiveBoxes = keptBoxes;

      if (timeline && Array.isArray(timeline.intervals)) {
        let mutated = false;
        let combinedIvBoxes = [];
        for (const iv of timeline.intervals) {
          if (nowSec >= iv.startSec - 0.35 && nowSec <= iv.endSec + 0.25) {
            const nextEnd = Math.min(dur, Math.max(iv.endSec, nowSec + 2.8));
            if (nextEnd > iv.endSec + 0.05) {
              iv.endSec = nextEnd;
              mutated = true;
            }
            if (adHits > 0 && keptBoxes.length < liveBoxes.length) {
              iv.boxes = keptBoxes;
              mutated = true;
            } else if (boxesExpanded) {
              iv.boxes = mergeOcrBoxLists(iv.boxes, keptBoxes);
              mutated = true;
            }
            if (matchedText.length > (iv.text || '').length) {
              iv.text = matchedText;
              mutated = true;
            }
            if (!activeCleanRef && iv.cleanRef?.canvas && iv.cleanRef?.box) {
              activeCleanRef = iv.cleanRef;
            }
            combinedIvBoxes = combinedIvBoxes.length ? mergeOcrBoxLists(combinedIvBoxes, iv.boxes) : iv.boxes;
          }
        }
        if (combinedIvBoxes.length) mergedActiveBoxes = combinedIvBoxes;
        timeline.scanned?.add(toPurifyBucket(nowSec));
        if (mutated) {
          savePurifyTimelineCache(state.player.purifyScanKey, timeline);
        }
      }

      if (boxesExpanded || (adHits > 0 && keptBoxes.length < liveBoxes.length)) {
        pushOcrBoxesToWebgl(mergedActiveBoxes, matchedText, activeCleanRef);
      }
    }
  } finally {
    state.player.purifyReverifyBusy = false;
  }
}

async function runLiveSafetyNetProbe(curSec, { force = false } = {}) {
  if (!state.player.open || !state.player.purifyOcrAvailable || state.player.isDraggingSeek) return;
  if ((state.player.enhancement.purify?.watermark_mode || 'off') === 'off') return;
  // Independent of background #purifyScanVideo so live frames (00:02, 19:57, seeks) are NEVER blocked!
  if (state.player.purifyLiveProbeBusy) {
    if (force) state.player.purifyPendingForceSeekSec = curSec;
    return;
  }
  if (!videoEl || videoEl.readyState < 2 || videoEl.videoWidth <= 0) return;

  const scanBucket = toPurifyBucket(curSec);
  if (!force && state.player.purifyTimeline.scanned.has(scanBucket)) return;
  const liveBucket = Math.floor(Math.max(0, curSec) / 1.5);
  if (!force && liveBucket === state.player.purifyLastLiveProbeBucket) return;

  state.player.purifyLastLiveProbeBucket = liveBucket;
  state.player.purifyLiveProbeBusy = true;
  const runId = state.player.purifyScanRunId;

  try {
    const res = await probeVideoFrameForWatermark(videoEl, runId, { forceOcr: true });
    if (!res || runId !== state.player.purifyScanRunId) return;
    if (res.ok) state.player.purifyTimeline.scanned.add(scanBucket);

    if (res.is_ad && res.boxes.length > 0) {
      let liveCleanRef = null;
      if (
        state.player.purifyLastCleanLiveCanvas &&
        state.player.purifyLastCleanLiveSec >= 0 &&
        Math.abs(curSec - state.player.purifyLastCleanLiveSec) <= 4.0
      ) {
        liveCleanRef = captureCleanRefFromSource(state.player.purifyLastCleanLiveCanvas, res.boxes[0]);
      }
      const dur = Number.isFinite(videoEl.duration) && videoEl.duration > 0 ? videoEl.duration : curSec + 6;
      // Tight initial interval [cur - 0.4, cur + 1.8] prevents lingering into dialogue subtitles;
      // reverifyActiveOcrBoxes smoothly extends it while the banner persists and cuts it off cleanly when gone.
      mergePurifyInterval(state.player.purifyTimeline, {
        startSec: Math.max(0, curSec - 0.4),
        endSec: Math.min(dur, curSec + 1.8),
        boxes: res.boxes,
        text: res.text,
        cleanRef: liveCleanRef,
      });
      if (!state.player.isDraggingSeek && Math.abs((videoEl.currentTime || 0) - curSec) <= 3.5) {
        pushOcrBoxesToWebgl(res.boxes, res.text, liveCleanRef);
      }
      state.player.purifyReverifyMissCount = 0;
      state.player.purifyLastReverifyAt = performance.now();
      savePurifyTimelineCache(state.player.purifyScanKey, state.player.purifyTimeline);
      updatePurifyLookaheadUi();
      scheduleNextPurifyStep(140);
    } else if (res.ok) {
      if (!state.player.isDraggingSeek && Math.abs((videoEl.currentTime || 0) - curSec) < 1.0) {
        captureCleanLiveSnapshot(videoEl.currentTime || curSec, { force: true });
      }
      state.player.purifyScannedUnsaved += 1;
      if (state.player.purifyScannedUnsaved >= 4) {
        savePurifyTimelineCache(state.player.purifyScanKey, state.player.purifyTimeline);
      }
      updatePurifyLookaheadUi();
    }
  } finally {
    state.player.purifyLiveProbeBusy = false;
    const pending = state.player.purifyPendingForceSeekSec;
    if (
      pending != null &&
      Number.isFinite(pending) &&
      pending >= 0 &&
      runId === state.player.purifyScanRunId &&
      state.player.open
    ) {
      state.player.purifyPendingForceSeekSec = null;
      setTimeout(() => {
        if (runId === state.player.purifyScanRunId && state.player.open && !state.player.isDraggingSeek) {
          runLiveSafetyNetProbe(pending, { force: true });
        }
      }, 40);
    }
  }
}

function getPurifyEngineSummary() {
  const pur = state.player.enhancement.purify || {};
  const wmMode = pur.watermark_mode || 'off';
  const hasRois = (pur.fallback_rois?.length || 0) > 0;
  const activeWm = wmMode === 'auto_temporal' || wmMode === 'alpha_deblend' || hasRois;
  const tierInfo = getPurifyDeviceTier();
  const matte = state.player.purifyAlphaMatte;
  const sampleCnt = state.player.purifyAlphaSamples?.length || 0;
  const scannedSec = Math.round((state.player.purifyTimeline?.scanned?.size || 0) * PURIFY_BUCKET_SEC);
  const liveBoxes = state.player.purifyLiveNativeBoxes || [];
  const liveText = String(state.player.purifyLiveNativeText || '').trim();
  const intervalCnt = state.player.purifyTimeline?.intervals?.length || 0;

  if (!activeWm) {
    return {
      active: false,
      pill: `${tierInfo.label} · 待命`,
      detail: '开启「智能去水印」可自动识别并擦除赞助文字与角标，或直接拖拽框选区域',
      hasMatte: false,
    };
  }
  if (isEmbeddedNativeActive()) {
    const manualCount = pur.fallback_rois?.length || 0;
    if (liveBoxes.length > 0) {
      return {
        active: true,
        pill: liveText ? `✦ 实时擦除中：${liveText}` : `✦ 实时擦除中 (${liveBoxes.length} 处水印)`,
        detail: `原生 mpv GPU 着色器生效中 · 已识别 ${intervalCnt} 段水印${manualCount ? ` · 手动框选 ${manualCount} 处` : ''}`,
        hasMatte: false,
      };
    }
    if (manualCount > 0) {
      return {
        active: true,
        pill: `✦ 手动框选生效中 (${manualCount} 处)`,
        detail: wmMode !== 'off'
          ? `原生 mpv GPU 实时擦除框选区域 · 后台 OCR 已预扫 ${scannedSec}s`
          : '原生 mpv GPU 正在实时无痕擦除框选区域',
        hasMatte: false,
      };
    }
    return {
      active: true,
      pill: scannedSec > 0 ? `✦ 智能去水印 · 巡航中 (已扫 ${scannedSec}s)` : '✦ 智能去水印 · 正在扫描当前画面…',
      detail: intervalCnt > 0
        ? `已缓存 ${intervalCnt} 段水印时间轴，播放到对应画面将自动无痕擦除`
        : '后台 WinRT OCR 正在巡航监测赞助/角标水印；也可直接点「拖拽框选」立即擦除',
      hasMatte: false,
    };
  }
  if (wmMode === 'auto_temporal') {
    if (liveBoxes.length > 0) {
      return {
        active: true,
        pill: liveText ? `✦ 实时擦除中：${liveText}` : `✦ 实时擦除中 (${liveBoxes.length} 处水印)`,
        detail: `OCR + 时序背景与谐波无痕修复生效中${intervalCnt > 0 ? ` · 已识别 ${intervalCnt} 段` : ''}`,
        hasMatte: false,
      };
    }
    if (matte?.ok && matte.strategy === 'deblend') {
      const aPct = Math.round((matte.mean_alpha || 0) * 100);
      const cPct = Math.round((matte.confidence || 0) * 100);
      return {
        active: true,
        pill: `✦ 智能去水印 · 物理逆混合 (α=${aPct}% · 置信 ${cPct}%)`,
        detail: `半透明台标已自动逆混合还原，同时持续监测滚动/赞助水印`,
        hasMatte: true,
      };
    }
    if (matte?.ok && matte.strategy === 'opaque') {
      return {
        active: true,
        pill: liveText ? `✦ 实时擦除中：${liveText}` : '✦ 实色水印 · 时序与谐波无痕修复中',
        detail: '已保留防撕裂/防鬼影保护，实色水印自动转入 OCR + 时序背景与谐波修复',
        hasMatte: false,
      };
    }
    return {
      active: true,
      pill: scannedSec > 0 ? `✦ 智能去水印 · 巡航中 (已扫 ${scannedSec}s)` : '✦ 智能去水印 · 实时监测中',
      detail: intervalCnt > 0
        ? `已缓存 ${intervalCnt} 段水印时间轴，播放到对应画面将自动无痕擦除`
        : '自动识别并无痕擦除实色赞助条、滚动跑马灯与角标（保留严重失真保护）；也可点「拖拽框选」立即擦除',
      hasMatte: false,
    };
  }
  if (matte?.ok && matte.strategy && matte.strategy !== 'empty') {
    if (matte.strategy === 'opaque') {
      return {
        active: false,
        pill: '实色/高不透明度水印 · 请用「智能去水印」',
        detail: '「物理逆混合」仅适用于半透明台标；上方滚动/实色赞助文字请点击左侧「智能去水印」实时无痕擦除',
        hasMatte: false,
      };
    }
    const aPct = Math.round((matte.mean_alpha || 0) * 100);
    const cPct = Math.round((matte.confidence || 0) * 100);
    const prefix = isEmbeddedNativeActive() ? '原生 mpv 逆混合方案' : '物理逆向去混合';
    return {
      active: true,
      pill: `✦ ${prefix} (α=${aPct}% · 置信 ${cPct}%)`,
      detail: `${matte.cached ? '缓存秒加载' : `已校准 ${matte.frames_used || sampleCnt} 帧`} · 已完成区域校准，请对比预览`,
      hasMatte: true,
    };
  }
  if (state.player.purifyAlphaBusy) {
    return {
      active: true,
      pill: `✦ 正在校准 Alpha Matte (${sampleCnt}/${tierInfo.maxAlphaSamples} 帧)…`,
      detail: '后台多帧求解台标透光率 α，完成后自动热更新原生 mpv 着色器',
      hasMatte: false,
    };
  }
  if (sampleCnt > 0) {
    return {
      active: true,
      pill: `多帧校准采样中 (${sampleCnt}/${tierInfo.minAlphaSamples} 帧)`,
      detail: isEmbeddedNativeActive()
        ? '已请求实时校正，校准完成后自动提升还原精度'
        : `已预扫 ${scannedSec}s · 物理逆混合实时守护中`,
      hasMatte: false,
    };
  }
  if (isEmbeddedNativeActive()) {
    return {
      active: true,
      pill: '原生 mpv 局部校正已请求',
      detail: hasRois
        ? '已热传框选 ROI 至原生 mpv · 点「一键校准」可多帧精算 α 遮罩'
        : '点「拖拽框选」定位台标或「一键校准」自动求解 Alpha Matte',
      hasMatte: false,
    };
  }
  return {
    active: true,
    pill: scannedSec > 0 ? `已预扫 ${scannedSec}s · 逆混合守护中` : '物理逆向去混合 · 运行中',
    detail: `${tierInfo.label} · ${tierInfo.badge}`,
    hasMatte: false,
  };
}

function updatePurifyLookaheadUi() {
  const sum = getPurifyEngineSummary();
  const el = $('#purifyLookaheadStatus');
  if (el) {
    el.textContent = sum.pill;
    el.className = sum.active ? 'purify-stat-badge skipped' : 'purify-stat-badge';
  }
  const subEl = $('#purifyEngineSub');
  if (subEl) subEl.textContent = sum.detail;
  const recalBtn = $('#btnRecalibrateAlpha');
  if (recalBtn) {
    const pur = state.player.enhancement.purify || {};
    const wmOn = pur.watermark_mode === 'alpha_deblend' || (pur.fallback_rois?.length || 0) > 0;
    recalBtn.classList.toggle('hidden', !wmOn);
    recalBtn.textContent = sum.hasMatte ? '重校准' : '一键校准';
  }
}

function stopPurifyLookaheadScanner({ resetSource = false } = {}) {
  state.player.purifyScanRunId += 1;
  clearTimeout(state.player.purifyScanTimer);
  state.player.purifyScanTimer = null;
  state.player.purifyScanBusy = false;
  state.player.purifyLiveProbeBusy = false;
  state.player.purifyPendingForceSeekSec = null;
  state.player.purifyReverifyBusy = false;
  state.player.purifyLastReverifyAt = 0;
  state.player.purifyReverifyMissCount = 0;
  if (state.player.purifyScanHls) {
    try {
      state.player.purifyScanHls.destroy();
    } catch {
      // ignore
    }
    state.player.purifyScanHls = null;
  }
  const sv = $('#purifyScanVideo');
  if (sv) {
    try {
      sv.pause();
      sv.removeAttribute('src');
      sv.load();
    } catch {
      // ignore
    }
  }
  state.player.purifyScanAttached = false;
  if (resetSource) {
    if (state.player.purifyScanKey && state.player.purifyScannedUnsaved > 0) {
      savePurifyTimelineCache(state.player.purifyScanKey, state.player.purifyTimeline);
    }
    state.player.purifyScanUrl = '';
    state.player.purifyScanIsHls = false;
    state.player.purifyScanKey = '';
    state.player.purifyTimeline = { scanned: new Set(), intervals: [] };
    state.player.purifyLastLiveProbeBucket = -1;
    state.player.purifyScannedUnsaved = 0;
    state.player.purifyLastCleanLiveCanvas = null;
    state.player.purifyLastCleanLiveSec = -1;
    state.player.purifyLastCleanLiveCaptureAt = 0;
    pushOcrBoxesToWebgl([], '', null);
    state.player.purifyLastOcrSig = '';
    state.player.purifyLastCleanRefCanvas = null;
    state.player.purifyAlphaMatte = null;
    state.player.purifyAlphaSamples = [];
    state.player.purifyAlphaSampleSigs = [];
    state.player.purifyAlphaRoi = null;
    state.player.purifyAlphaKey = '';
    state.player.purifyAlphaSourceScope = '';
    state.player.purifyAlphaRevision = (state.player.purifyAlphaRevision || 0) + 1;
    state.player.purifyAlphaJob = null;
    state.player.purifyAlphaBusy = false;
    state.player.purifyAlphaSolvedAtCount = 0;
    if (typeof webgl.setOcrCleanRef === 'function') {
      webgl.setOcrCleanRef(null, null);
    }
    if (typeof webgl.clearAlphaMatte === 'function') {
      webgl.clearAlphaMatte();
    }
    if (typeof webgl.resetStaticGradTracker === 'function') {
      webgl.resetStaticGradTracker();
    }
  }
}

function setPurifyScanSource(proxyUrl, isHls, rawUrl = '', rawMode = false) {
  stopPurifyLookaheadScanner({ resetSource: true });
  state.player.purifyScanUrl = proxyUrl || '';
  state.player.purifyScanIsHls = Boolean(isHls);
  state.player.purifyScanKey = buildPurifyStreamKey(rawUrl || proxyUrl, rawMode);
  state.player.purifyAlphaSourceScope = alphaMatteSourceScope(proxyUrl);
  state.player.purifyTimeline = loadPurifyTimelineCache(state.player.purifyScanKey);
  state.player.purifyLastOcrSig = '';
  state.player.purifyLiveNativeBoxes = [];
  state.player.purifyLiveNativeText = '';
  state.player.purifyNativeLbTop = 0;
  state.player.purifyNativeLbBot = 0;
  state.player._lastNativePurifySig = '';
  syncPurifyOcrAtCurrentTime(getActivePlaybackTime(), { allowLiveProbe: false });
  syncPurifyLookaheadLifecycle();
  updatePurifyLookaheadUi();
}

function ensurePurifyScanAttached(targetSec, runId) {
  const sv = $('#purifyScanVideo');
  if (!sv || !state.player.purifyScanUrl) return Promise.resolve(false);
  if (state.player.purifyScanAttached && sv.readyState >= 1) return Promise.resolve(true);

  return new Promise((resolve) => {
    let settled = false;
    const done = (ok) => {
      if (settled) return;
      settled = true;
      clearTimeout(tid);
      sv.removeEventListener('loadedmetadata', onMeta);
      sv.removeEventListener('error', onErr);
      resolve(Boolean(ok && runId === state.player.purifyScanRunId));
    };
    const onMeta = () => done(true);
    const onErr = () => {
      state.player.purifyScanAttached = false;
      done(false);
    };
    const tid = setTimeout(() => done(sv.readyState >= 1), 6500);
    sv.addEventListener('loadedmetadata', onMeta);
    sv.addEventListener('error', onErr);

    if (state.player.purifyScanAttached) {
      if (sv.readyState >= 1) done(true);
      return;
    }
    state.player.purifyScanAttached = true;

    if (state.player.purifyScanIsHls && window.Hls && window.Hls.isSupported()) {
      const shls = new window.Hls({
        autoStartLoad: false,
        maxBufferLength: 2,
        maxMaxBufferLength: 4,
        backBufferLength: 0,
        startLevel: 0,
        enableWorker: true,
        fragLoadingTimeOut: 6000,
      });
      state.player.purifyScanHls = shls;
      shls.on(window.Hls.Events.MANIFEST_PARSED, () => {
        if (state.player.purifyScanHls !== shls || runId !== state.player.purifyScanRunId) return;
        try {
          shls.startLoad(Math.max(0, targetSec - 1));
        } catch {
          // ignore
        }
      });
      shls.on(window.Hls.Events.ERROR, (_, errData) => {
        if (errData?.fatal && state.player.purifyScanHls === shls) {
          try {
            shls.destroy();
          } catch {
            // ignore
          }
          state.player.purifyScanHls = null;
          state.player.purifyScanAttached = false;
          done(false);
        }
      });
      shls.loadSource(state.player.purifyScanUrl);
      shls.attachMedia(sv);
    } else {
      sv.src = state.player.purifyScanUrl;
      sv.load();
    }
  });
}

async function seekPurifyScanVideo(targetSec, runId) {
  const attached = await ensurePurifyScanAttached(targetSec, runId);
  if (!attached || runId !== state.player.purifyScanRunId) return false;
  const sv = $('#purifyScanVideo');
  if (!sv) return false;

  const dur = Number.isFinite(sv.duration) && sv.duration > 0 ? sv.duration : getActivePlaybackDuration() || 0;
  const clamped = dur > 1 ? Math.max(0.2, Math.min(dur - 0.5, targetSec)) : Math.max(0.2, targetSec);

  if (sv.readyState >= 2 && Math.abs((sv.currentTime || 0) - clamped) < 0.05) {
    return true;
  }

  if (state.player.purifyScanHls) {
    try {
      state.player.purifyScanHls.startLoad(Math.max(0, clamped - 0.8));
    } catch {
      // ignore
    }
  }

  const ok = await new Promise((resolve) => {
    let settled = false;
    const finish = (ready) => {
      if (settled) return;
      settled = true;
      clearTimeout(tid);
      sv.removeEventListener('seeked', onSeeked);
      sv.removeEventListener('loadeddata', onData);
      sv.removeEventListener('error', onErr);
      resolve(Boolean(ready && runId === state.player.purifyScanRunId));
    };
    const onSeeked = () => {
      if (sv.readyState >= 2) finish(true);
    };
    const onData = () => {
      if (!sv.seeking && sv.readyState >= 2) finish(true);
    };
    const onErr = () => finish(false);
    const tid = setTimeout(() => finish(sv.readyState >= 2 && sv.videoWidth > 0), 4500);

    sv.addEventListener('seeked', onSeeked);
    sv.addEventListener('loadeddata', onData);
    sv.addEventListener('error', onErr);
    try {
      sv.currentTime = clamped;
    } catch {
      finish(false);
    }
  });

  if (state.player.purifyScanHls) {
    try {
      state.player.purifyScanHls.stopLoad();
    } catch {
      // ignore
    }
  }
  return Boolean(ok && sv.readyState >= 2 && sv.videoWidth > 0 && runId === state.player.purifyScanRunId);
}

function pickNextPurifyScanBucket(curSec, dur) {
  if (!Number.isFinite(dur) || dur <= 2) return -1;
  const maxBucket = Math.floor((dur - 0.8) / PURIFY_BUCKET_SEC);
  const scanned = state.player.purifyTimeline.scanned;

  // Priority 1: Current position + Look-ahead window [cur .. cur + 55s] (NEVER skips 00:00..00:04!)
  const aheadStart = Math.max(0, toPurifyBucket(curSec));
  const aheadEnd = Math.min(maxBucket, toPurifyBucket(curSec + 55));
  for (let b = aheadStart; b <= aheadEnd; b++) {
    if (!scanned.has(b)) return b;
  }

  // Priority 2: Opening ad hotspot [0s .. 80s] when near the beginning
  if (curSec < 95 && dur > 20) {
    const hEnd = Math.min(maxBucket, toPurifyBucket(Math.min(80, dur - 1.5)));
    for (let b = 0; b <= hEnd; b++) {
      if (!scanned.has(b)) return b;
    }
  }
  return -1;
}

async function refineAndRecordAdInterval(hitSec, initialRes, dur, runId) {
  const sv = $('#purifyScanVideo');
  if (!sv || runId !== state.player.purifyScanRunId) return;

  let startSec = Math.max(0, hitSec - 0.4);
  let endSec = Math.min(dur > 0 ? dur : hitSec + 1.8, hitSec + 1.5);
  let boxes = initialRes.boxes;
  let text = initialRes.text || '';
  let cleanRef = null;

  const boxCoveredByRef = (b, ref) => {
    if (!b || !ref?.box) return false;
    return b.x0 >= ref.box[0] && b.y0 >= ref.box[1] && b.x1 <= ref.box[2] && b.y1 <= ref.box[3];
  };

  // Immediately cache preliminary hit so approaching playback is protected without waiting for full edge search
  mergePurifyInterval(state.player.purifyTimeline, { startSec, endSec, boxes, text });
  const initUnion = computeUnionNormalizedBox(boxes);
  if (initUnion) collectAlphaMatteFrameFromSource(sv, initUnion, { fromScanner: true });
  syncPurifyOcrAtCurrentTime(getActivePlaybackTime(), { allowLiveProbe: false });

  // Backward edge refinement (-1.5s, -3.0s, ... with forceOcr=true so subtle banners are never skipped!)
  for (let step = 1; step <= 6; step++) {
    const t = hitSec - step * 1.5;
    if (t < 0.2) {
      startSec = 0;
      break;
    }
    const ready = await seekPurifyScanVideo(t, runId);
    if (!ready || runId !== state.player.purifyScanRunId) return;
    const res = await probeVideoFrameForWatermark(sv, runId, { forceOcr: true });
    if (!res || runId !== state.player.purifyScanRunId) return;
    if (res.ok) state.player.purifyTimeline.scanned.add(toPurifyBucket(t));
    if ((res.is_ad && res.boxes.length > 0) || res.has_partial_ad_signal) {
      startSec = Math.max(0, t - 0.75);
      if (res.boxes.length > 0) boxes = mergeOcrBoxLists(boxes, res.boxes);
      if (res.text.length > text.length) text = res.text;
    } else {
      if (res.ok && !res.is_ad && boxes.length > 0) {
        cleanRef = captureCleanRefFromSource(sv, boxes[0]);
      }
      startSec = Math.max(0, t + 0.35);
      break;
    }
  }

  if (cleanRef) {
    mergePurifyInterval(state.player.purifyTimeline, { startSec, endSec, boxes, text, cleanRef });
    syncPurifyOcrAtCurrentTime(getActivePlaybackTime(), { allowLiveProbe: false });
  }

  // Forward edge refinement up to +120s (adaptive step 2.5s -> 5.0s, with 1-miss bridge tolerance!)
  let consecutiveForwardMisses = 0;
  let lastConfirmedEnd = hitSec;
  let offset = 2.5;
  while (offset <= 120) {
    const t = hitSec + offset;
    if (dur > 0 && t >= dur - 0.5) {
      endSec = Math.max(endSec, dur);
      break;
    }
    const ready = await seekPurifyScanVideo(t, runId);
    if (!ready || runId !== state.player.purifyScanRunId) return;
    const res = await probeVideoFrameForWatermark(sv, runId, { forceOcr: true });
    if (!res || runId !== state.player.purifyScanRunId) return;
    if (res.ok) state.player.purifyTimeline.scanned.add(toPurifyBucket(t));
    if ((res.is_ad && res.boxes.length > 0) || res.has_partial_ad_signal) {
      consecutiveForwardMisses = 0;
      lastConfirmedEnd = t;
      const stepSpan = offset < 30 ? 2.5 : 5.0;
      endSec = Math.min(dur > 0 ? dur : t + 2.0, t + stepSpan * 0.6);
      if (res.boxes.length > 0) boxes = mergeOcrBoxLists(boxes, res.boxes);
      if (res.text.length > text.length) text = res.text;
      // Continuously persist partial forward growth so playback never outruns refinement
      const fwdUnion = computeUnionNormalizedBox(boxes);
      if (fwdUnion) collectAlphaMatteFrameFromSource(sv, fwdUnion, { fromScanner: true });
      mergePurifyInterval(state.player.purifyTimeline, { startSec, endSec, boxes, text, cleanRef });
      syncPurifyOcrAtCurrentTime(getActivePlaybackTime(), { allowLiveProbe: false });
    } else {
      consecutiveForwardMisses += 1;
      if (res.ok && !res.is_ad && boxes.length > 0 && (!cleanRef || !boxCoveredByRef(boxes[0], cleanRef))) {
        cleanRef = captureCleanRefFromSource(sv, boxes[0]);
      }
      // Require 2 consecutive misses before ending the watermark interval (bridges transient scene flashes!)
      if (consecutiveForwardMisses >= 2) {
        const mid = lastConfirmedEnd + 1.25;
        if (mid < t - 0.5 && mid > hitSec + 0.5) {
          const midReady = await seekPurifyScanVideo(mid, runId);
          if (midReady && runId === state.player.purifyScanRunId) {
            const midRes = await probeVideoFrameForWatermark(sv, runId, { forceOcr: true });
            if ((midRes?.is_ad && midRes.boxes.length > 0) || midRes?.has_partial_ad_signal) {
              if (midRes.boxes.length > 0) boxes = mergeOcrBoxLists(boxes, midRes.boxes);
              endSec = Math.min(dur > 0 ? dur : mid + 1.0, mid + 0.8);
            } else {
              endSec = Math.max(hitSec + 0.5, lastConfirmedEnd + 0.6);
            }
          }
        }
        break;
      }
    }
    offset += offset < 30 ? 2.5 : 5.0;
  }

  mergePurifyInterval(state.player.purifyTimeline, { startSec, endSec, boxes, text, cleanRef });
  savePurifyTimelineCache(state.player.purifyScanKey, state.player.purifyTimeline);
  syncPurifyOcrAtCurrentTime(getActivePlaybackTime(), { allowLiveProbe: false });
  updatePurifyLookaheadUi();
}

function scheduleNextPurifyStep(delayMs = 300) {
  clearTimeout(state.player.purifyScanTimer);
  state.player.purifyScanTimer = null;
  if (!state.player.open || !state.player.purifyScanUrl || !state.player.purifyOcrAvailable) return;
  if ((state.player.enhancement.purify?.watermark_mode || 'off') === 'off') return;
  state.player.purifyScanTimer = setTimeout(stepPurifyLookahead, delayMs);
}

async function stepPurifyLookahead() {
  state.player.purifyScanTimer = null;
  if (!state.player.open || !state.player.purifyScanUrl || !state.player.purifyOcrAvailable) return;
  if ((state.player.enhancement.purify?.watermark_mode || 'off') === 'off') return;
  if (state.player.purifyScanBusy) {
    scheduleNextPurifyStep(500);
    return;
  }

  const sv = $('#purifyScanVideo');
  const activeDur = getActivePlaybackDuration();
  let dur = Number.isFinite(activeDur) && activeDur > 0
    ? activeDur
    : Number.isFinite(sv?.duration) && sv.duration > 0
      ? sv.duration
      : 0;
  if (dur <= 3) {
    // On native mpv before duration metadata arrives, attach scan video so duration can resolve
    if (sv && !state.player.purifyScanAttached) {
      const attachRunId = state.player.purifyScanRunId;
      state.player.purifyScanBusy = true;
      await ensurePurifyScanAttached(getActivePlaybackTime(), attachRunId);
      state.player.purifyScanBusy = false;
      dur = getActivePlaybackDuration() || (Number.isFinite(sv?.duration) && sv.duration > 0 ? sv.duration : 0);
    }
    if (dur <= 3) {
      scheduleNextPurifyStep(900);
      return;
    }
  }

  const curPlaySec = getActivePlaybackTime();
  const nextBucket = pickNextPurifyScanBucket(curPlaySec, dur);
  if (nextBucket < 0) {
    if (state.player.purifyScannedUnsaved > 0) {
      savePurifyTimelineCache(state.player.purifyScanKey, state.player.purifyTimeline);
    }
    scheduleNextPurifyStep(1500);
    return;
  }

  const runId = state.player.purifyScanRunId;
  state.player.purifyScanBusy = true;
  let nextDelay = 320;

  try {
    const targetSec = Math.min(dur - 0.5, bucketToSec(nextBucket));
    const ready = await seekPurifyScanVideo(targetSec, runId);
    if (runId !== state.player.purifyScanRunId) return;
    if (!ready) {
      nextDelay = 1200;
      return;
    }

    const res = await probeVideoFrameForWatermark(sv, runId, {
      forceOcr: targetSec <= 18 || Math.abs(targetSec - curPlaySec) <= 4.5,
    });
    if (!res || runId !== state.player.purifyScanRunId) return;
    if (res.ok) {
      state.player.purifyTimeline.scanned.add(nextBucket);
      state.player.purifyScannedUnsaved += 1;
    }

    if (res.is_ad && res.boxes.length > 0) {
      await refineAndRecordAdInterval(targetSec, res, dur, runId);
      nextDelay = 200;
    } else if (res.ok && state.player.purifyScannedUnsaved >= 5) {
      savePurifyTimelineCache(state.player.purifyScanKey, state.player.purifyTimeline);
    }
    updatePurifyLookaheadUi();
  } finally {
    if (runId === state.player.purifyScanRunId) {
      state.player.purifyScanBusy = false;
      scheduleNextPurifyStep(nextDelay);
    }
  }
}

function startPurifyLookaheadScanner() {
  if (!state.player.open || !state.player.purifyScanUrl || !state.player.purifyOcrAvailable) return;
  if ((state.player.enhancement.purify?.watermark_mode || 'off') === 'off') return;
  if (state.player.purifyScanBusy || state.player.purifyScanTimer) return;
  scheduleNextPurifyStep(260);
}

function syncPurifyLookaheadLifecycle() {
  const wmMode = state.player.enhancement.purify?.watermark_mode || 'off';
  if (state.player.open && wmMode !== 'off' && state.player.purifyScanUrl) {
    startPurifyLookaheadScanner();
  } else {
    stopPurifyLookaheadScanner({ resetSource: false });
  }
}

function syncPurifyUi() {
  syncOwnedDynamicMaskControls();
  const p = state.player.enhancement.purify || {};
  const stats = state.player.adCleanStats || {};
  const hlsChk = $('#togglePurifyHls');
  if (hlsChk) hlsChk.checked = p.clean_hls_ads === true;
  const lbChk = $('#togglePurifyLetterbox');
  if (lbChk) lbChk.checked = p.clean_letterbox_ads !== false;
  const spChk = $('#toggleSplitComparePurify');
  if (spChk) spChk.checked = state.player.enhancement.split_compare_ratio != null;

  const tierInfo = getPurifyDeviceTier();
  const wmMode = normalizeWatermarkMode(p.watermark_mode);
  const wmLbl = $('#purifyWmStatus');
  if (wmLbl) wmLbl.textContent = PURIFY_WM_LABELS[wmMode] || '关闭';
  $$('#purifyWmSegRow [data-purify-wm]').forEach((b) => {
    b.classList.toggle('active', b.dataset.purifyWm === wmMode);
  });

  const tierPill = $('#purifyTierBadge');
  if (tierPill) tierPill.textContent = `${tierInfo.label} · ${tierInfo.badge}`;

  const roiSection = $('#purifyManualRoiSection');
  if (roiSection) roiSection.classList.toggle('hidden', !tierInfo.allowManualRoi);

  // PC-Only 16-bit Lossless Clean Export UI
  const expSec = $('#purifyOfflineExportSection');
  if (expSec) {
    expSec.classList.toggle('hidden', !tierInfo.allowOfflineExport);
    const est = state.player.purifyExportStatus;
    const expBtn = $('#btnPurifyOfflineExport');
    const cancelBtn = $('#btnPurifyExportCancel');
    const openBtn = $('#btnPurifyExportOpenDir');
    const progWrap = $('#purifyExportProgWrap');
    const progBar = $('#purifyExportProgBar');
    const progMsg = $('#purifyExportProgMsg');
    const running = Boolean(est?.running);
    const done = est?.state === 'done';
    if (expBtn) {
      expBtn.disabled = running;
      expBtn.textContent = running ? '8-bit H.264 有损编码导出中…' : '导出 MP4 副本';
    }
    if (cancelBtn) cancelBtn.classList.toggle('hidden', !running);
    if (openBtn) openBtn.classList.toggle('hidden', !done);
    if (progWrap) progWrap.classList.toggle('hidden', !running && !done && est?.state !== 'error');
    if (progBar) progBar.style.width = `${Math.round(est?.progress_pct || 0)}%`;
    if (progMsg) progMsg.textContent = est?.message || '';
  }

  const badge = $('#purifyAdBadge');
  const rawBtn = $('#btnReloadRawStream');
  if (badge) {
    if (stats.rawMode) {
      badge.textContent = p.clean_hls_ads === true ? '已开启 · 当前线路临时原始直通' : '未开启 · 原始流直通';
      badge.className = 'purify-stat-badge';
    } else if (stats.removed > 0) {
      badge.textContent = `✦ 已过滤 ${stats.removed} 段插播广告 · 省 ${Math.round(stats.skippedSec)} 秒`;
      badge.className = 'purify-stat-badge skipped';
    } else if (stats.circuitBroken) {
      badge.textContent = '触发 12% 完整性保护 · 已自动保留原流';
      badge.className = 'purify-stat-badge';
    } else {
      badge.textContent = p.clean_hls_ads === true ? '已开启 · 当前片单未检出插播广告' : '未开启 · 原始流直通';
      badge.className = 'purify-stat-badge';
    }
  }
  if (rawBtn) {
    rawBtn.textContent = '恢复原始清单（不删片段）';
    rawBtn.classList.toggle('is-raw', Boolean(stats.rawMode));
  }

  const rois = p.fallback_rois || [];
  const cntEl = $('#purifyRoiCount');
  if (cntEl) cntEl.textContent = `${rois.length} / 2`;
  const banCnt = $('#roiBannerCount');
  if (banCnt) banCnt.textContent = `${rois.length} / 2`;
  const pgChk = $('#toggleManualPresenceGate');
  if (pgChk) pgChk.checked = p.protect_bottom_subtitles !== false;
  updatePurifyLookaheadUi();
}

async function savePerSeriesPurifyProfile() {
  const mediaId = state.player.detail?.item?.id;
  if (!mediaId) return;
  try {
    await apiPost(`/api/purify/profile/${encodeURIComponent(mediaId)}`, state.player.enhancement.purify);
  } catch {
    // non-fatal
  }
}

async function loadPerSeriesPurifyProfile(mediaId) {
  if (!mediaId) return;
  try {
    const res = await apiGet(`/api/purify/profile/${encodeURIComponent(mediaId)}`);
    if (res.ok && res.profile && typeof res.profile === 'object') {
      const loadedRois = Array.isArray(res.profile.fallback_rois) ? res.profile.fallback_rois.slice(0, 2) : [];
      // Restore only per-series manual ROI boxes; keep the user's global watermark_mode,
      // clean_hls_ads, clean_letterbox_ads, and protect_bottom_subtitles preferences authoritative.
      state.player.enhancement.purify = {
        ...state.player.enhancement.purify,
        fallback_rois: loadedRois,
      };
      state.player.purifyLastOcrSig = '';
      applyEnhancementPipeline();
    }
  } catch {
    // non-fatal
  }
}

function renderRoiBoxes() {
  const host = $('#roiBoxesHost');
  if (!host) return;
  const rois = state.player.enhancement.purify?.fallback_rois || [];
  const vp = getActiveVideoViewportCssRect();
  host.innerHTML = rois
    .map((r, idx) => {
      const left = vp.x + r.x * vp.w;
      const top = vp.y + r.y * vp.h;
      const width = r.w * vp.w;
      const height = r.h * vp.h;
      return `<div class="roi-box" style="left:${left.toFixed(1)}px;top:${top.toFixed(1)}px;width:${width.toFixed(1)}px;height:${height.toFixed(1)}px"><button class="roi-box-del" data-del-roi="${idx}" title="移除该区域">✕</button></div>`;
    })
    .join('');
  $$('[data-del-roi]', host).forEach((btn) => {
    btn.addEventListener('click', (e) => {
      e.stopPropagation();
      const idx = Number(btn.dataset.delRoi);
      state.player.enhancement.purify.fallback_rois.splice(idx, 1);
      const nextRoi = state.player.enhancement.purify.fallback_rois.at(-1);
      resetAlphaMatteRegion(nextRoi ? [nextRoi.x,nextRoi.y,Math.min(1,nextRoi.x+nextRoi.w),Math.min(1,nextRoi.y+nextRoi.h)] : null);
      applyEnhancementPipeline();
      renderRoiBoxes();
      savePerSeriesPurifyProfile();
    });
  });
}

function enterRoiDrawMode() {
  if (!state.player.open) return;
  // Keep embedded native mpv running seamlessly underneath the transparent WebView overlay!
  closeAllPopovers();
  state.player.roiDrawActive = true;
  $('#playerStage')?.classList.remove('hud-hidden');
  clearTimeout(state.player.hudTimer);
  $('#roiDrawLayer')?.classList.remove('hidden');
  renderRoiBoxes();
  if (isEmbeddedNativeActive()) {
    refreshNativeOsdDimensions().catch(() => {});
  }
  syncPurifyUi();
  showGestureToast('请在静态台标处拖拽框选，松手后更新局部校正请求（按 ESC 或点「完成」结束）', 2400);
}

function exitRoiDrawMode() {
  if (!state.player.roiDrawActive) return;
  state.player.roiDrawActive = false;
  $('#roiDrawLayer')?.classList.add('hidden');
  $('#roiPreviewBox')?.classList.add('hidden');
  syncPurifyUi();
  if (state.player.open) bumpHud();
}

function syncEnhancementUi() {
  const enh = state.player.enhancement;
  const activeIntent = mapSrModeToIntent(enh.super_res);
  const aiSt = state.aiStatus || {};
  const isWinDesk = isWindowsDesktop() && !isTouchPlayerShell();
  const srLockedMap = {
    cinema: isWinDesk && (!aiSt.mpv_gpu_ready || !aiSt.shaders_pro_ready) ? 'native-mpv-gpu' : '',
    anime: isWinDesk && (!aiSt.mpv_gpu_ready || !aiSt.shaders_pro_ready) ? 'native-mpv-gpu' : '',
    flagship: isWinDesk ? flagshipUnavailableReason(state.settings.flagshipModel, aiSt) : '',
  };
  $$('#srIntentRow [data-sr-intent]').forEach((b) => {
    const it = b.dataset.srIntent;
    const reqPack = srLockedMap[it] || '';
    const candidate=resolveSrIntentToMode(it);const gate=candidate?getAdvancedModeState('super_res',candidate):null;
    const locked = it === 'off' || it === 'fsr' ? false : Boolean(reqPack || (gate && !gate.enabled));
    b.classList.toggle('active', it === activeIntent);
    b.classList.toggle('pack-locked', locked);
    b.title = reqPack === 'hardware' ? '需满足 ≥6GB 独立显卡与当前运行条件' : reqPack ? `需先下载「${PACK_DISPLAY_NAMES[reqPack] || reqPack}」` : locked && gate?.reason ? gate.reason : '';
  });
  $$('#popoverAi .seg-row[data-field]').forEach((row) => {
    const field = row.dataset.field;
    $$('.seg-btn', row).forEach((b) => {
      const isRifeBtn = field === 'interp' && isRifeInterpMode(b.dataset.val);
      const isActive = isRifeBtn ? isRifeInterpMode(enh[field]) : b.dataset.val === enh[field];
      b.classList.toggle('active', isActive);
      if (isRifeBtn) {
        const reqPack = isWinDesk
          ? !aiSt.mpv_gpu_ready
            ? 'native-mpv-gpu'
            : !aiSt.rife_gpu_ready
              ? 'ai-sr-rife-dml'
              : !getL4HardwareState().l4Eligible
                ? 'hardware'
                : ''
          : '';
        const gate = getAdvancedModeState('interp', 'rife_v4_25_lite');
        const locked = Boolean(reqPack || !gate.enabled);
        b.classList.toggle('pack-locked', locked);
        b.title = reqPack === 'hardware' ? '需满足 ≥6GB 独立显卡与当前运行条件' : reqPack ? `需先下载「${PACK_DISPLAY_NAMES[reqPack] || reqPack}」` : locked && gate.reason ? gate.reason : '';
      }
    });
  });

  const nativeRender = isEmbeddedNativeActive() ? mpvRemote.getState() : null;
  const srLbl = $('#aiSrStatus');
  if (srLbl) {
    const obsSr = nativeRender?.observedSuperRes;
    const srConfirmed = Boolean(obsSr && (obsSr === enh.super_res || (enh.super_res === 'rtx_vsr' && obsSr === 'rtx_vsr_d3d11vpp_2x')));
    srLbl.textContent = nativeRender?.renderReconfigPending ? '正在切换 GPU 画质…' :
      srConfirmed
        ? '已生效：' + (SR_LABELS[enh.super_res] || obsSr)
        : (enh.super_res === 'off' ? '关闭' : '请求：' + (SR_LABELS[enh.super_res] || enh.super_res));
  }
  const nativeStrengthConfirmed = nativeRender && ['fsr_easu','cas_light'].includes(enh.super_res)
    && nativeRender.observedSuperRes === enh.super_res && Number.isFinite(nativeRender.effectiveSrStrength)
    && !nativeRender.renderReconfigPending;
  const strengthDisabled = nativeRender ? !nativeStrengthConfirmed : enh.super_res === 'off' || enh.super_res === 'rtx_vsr' || webgl.isHardwareRtxDirectActive();
  const srStrengthRow = $('#srStrengthRow');
  if (srStrengthRow) {
    // Keep row in layout (dimmed/disabled instead of display:none) so #popoverAi height never jumps!
    srStrengthRow.classList.remove('hidden');
    srStrengthRow.classList.toggle('is-disabled', Boolean(strengthDisabled));
  }
  const srRange = $('#srStrengthRange');
  const srVal = $('#srStrengthVal');
  const pctVal = Math.round((enh.sr_strength ?? 1.0) * 100);
  if (srRange) { srRange.value=String(pctVal); srRange.disabled=Boolean(strengthDisabled); }
  if (srVal) srVal.textContent = nativeRender && !nativeStrengthConfirmed ? '未确认' : `${pctVal}%`;
  const interpLbl = $('#aiInterpStatus');
  if (interpLbl) interpLbl.textContent = '请求：' + (INTERP_LABELS[enh.interp] || '原帧率');

  // Hide PC-only motion interpolation section on touch mobile/iPad, and hide WebAudio DSP on iOS
  $('#aiInterpSection')?.classList.toggle('hidden', isTouchPlayerShell());
  $('#popoverAi .seg-row[data-field="audio_dsp"]')?.closest('.pop-section')?.classList.toggle('hidden', Boolean(state.platform?.isIos));

  const hdrChk = $('#toggleHdrSimple');
  if (hdrChk) hdrChk.checked = enh.hdr_mode !== 'auto_passthrough';
  const splitChk = $('#toggleSplitCompare');
  if (splitChk) splitChk.checked = enh.split_compare_ratio != null;

  // Device-tiered super-res visibility & clean collapsed engine tuning (PC vs iPad vs Phone)
  const isTouch = isTouchPlayerShell();
  const isPhone = document.body.classList.contains('biro-mobile') && !document.body.classList.contains('biro-ipad');
  $('#chipSrCinema')?.classList.toggle('hidden', isPhone);
  $('#chipSrAnime')?.classList.toggle('hidden', isPhone);
  $('#chipSrFlagship')?.classList.toggle('hidden', isTouch);
  $('#aiEngineTuneFold')?.classList.toggle('hidden', isTouch);
  $('#whisperSubSection')?.classList.toggle('hidden', isTouch);

  const curFlagship = normalizeFlagshipModel(state.settings.flagshipModel);
  const curBackend = state.settings.vsBackend || 'auto';
  $$('#flagshipModelRow [data-flagship-model]').forEach((b) => {
    const mode = normalizeFlagshipModel(b.dataset.flagshipModel);
    const reason = isWinDesk ? flagshipUnavailableReason(mode, aiSt) : '';
    b.classList.toggle('active', mode === curFlagship);
    b.classList.toggle('pack-locked', Boolean(reason));
    b.title = reason === 'hardware' ? '当前硬件不满足旗舰模型要求' : reason ? '所选模型尚未就绪；不会替换为其他旗舰模型' : '';
  });
  $$('#vsBackendRow [data-vs-backend]').forEach((b) => {
    const isTrt = b.dataset.vsBackend === 'tensorrt';
    const trtLocked = isWinDesk && isTrt && !aiSt.tensorrt_ready;
    b.classList.toggle('active', b.dataset.vsBackend === curBackend);
    b.classList.toggle('pack-locked', trtLocked);
    b.title = trtLocked ? '需先下载并启用「NVIDIA TensorRT FP16 旗舰加速包」' : '';
  });
  const tuneSum = $('#aiEngineTuneSummary');
  if (tuneSum) {
    const mLbl = { auto: '自动', span_onnx: 'SPAN', real_esrgan_onnx: 'APISR ×2', animejanai_onnx: 'AnimeJaNai' }[curFlagship] || '自动';
    const bLbl = curBackend === 'tensorrt' ? 'TRT' : curBackend === 'directml' ? 'DML' : (state.aiStatus?.tensorrt_ready ? 'TRT' : '自动');
    tuneSum.textContent = mLbl === '自动' && bLbl === '自动' ? '自动' : `${mLbl} · ${bLbl}`;
  }

  updateNativeGpuBadge();
  syncPurifyUi();
  updatePlayerEnhancementButtons();
  syncAdvancedModeUi();
}

function updateSplitVisuals(ratio) {
  const clamped = Math.max(0.08, Math.min(0.92, ratio));
  state.player.splitRatio = clamped;
  const pct = `${(clamped * 100).toFixed(2)}%`;
  const line = $('#splitLine');
  const tagL = $('.split-tag-left');
  const tagR = $('.split-tag-right');
  if (line) line.style.left = pct;
  if (tagL) tagL.style.left = pct;
  if (tagR) tagR.style.left = pct;
  if (state.player.enhancement.split_compare_ratio != null) {
    state.player.enhancement.split_compare_ratio = clamped;
    pushConfigToWebgl(state.player.enhancement);
    if (isEmbeddedNativeActive()) {
      mpvRemote.hotUpdate({ split_compare: clamped }).catch(() => {});
    }
  }
}

let activeWhisperJob = null;
let whisperGeneration = 0;
let whisperPollTimer = null;
function cancelActiveWhisper(notify = false) {
  whisperGeneration++;
  clearTimeout(whisperPollTimer);
  whisperPollTimer = null;
  const id = activeWhisperJob;
  activeWhisperJob = null;
  $('#btnCancelWhisperJob')?.classList.add('hidden');
  if (id) apiPost('/api/subtitles/whisper/cancel', { job_id: id }).catch(() => {});
  if (notify) { const status = $('#whisperSubStatus'); if (status) status.textContent = '已请求取消'; }
}

let nativeHotUpdateSeq = 0;
// Only the current verified runtime generation and exact failed source are
// quarantined. This memory is not a credential store or persisted preference.
const nativeModeQuarantine=new Map();
let nativeAutoRecoveryBlock=null;
function nativeRuntimeGenerationKey(){return String(state.aiStatus?.mpv_exe_path||'runtime-unconfirmed');}
function nativeRecoveryBlockedForCurrentSource(){return Boolean(nativeAutoRecoveryBlock && nativeAutoRecoveryBlock.runtime===nativeRuntimeGenerationKey() && nativeAutoRecoveryBlock.sourceKey===getSelectedStreamKey());}
function nativeQuarantineReason(field,key){return nativeModeQuarantine.get(`${nativeRuntimeGenerationKey()}|${field}:${key}`)||'';}
function retryAdvancedModes(){
  const prefix=`${nativeRuntimeGenerationKey()}|`;for(const key of nativeModeQuarantine.keys())if(key.startsWith(prefix))nativeModeQuarantine.delete(key);
  if(nativeAutoRecoveryBlock?.runtime===nativeRuntimeGenerationKey())nativeAutoRecoveryBlock=null;
  syncEnhancementUi();refreshMobilePlayerUi();showGestureToast('已允许重新请求，请手动选择模式',1600);
}
function recoverQuarantinedNative(res,expected,loadId,sourceKey,knownPosition,requestedInterp){
  if(!res?.recover_to_web||res.failed_session_id!==expected||!expected||!state.player.open||state.player.streamLoadId!==loadId||sourceKey!==getSelectedStreamKey())return false;
  if(state.player._nativeRecoveryForSession===expected)return true;
  state.player._nativeRecoveryForSession=expected;
  const runtime=nativeRuntimeGenerationKey(),explain='当前原生模式未获实际画面确认，已隔离；可手动重新验证';
  if(res.failed_super_res&&res.failed_super_res!=='off')nativeModeQuarantine.set(`${runtime}|super_res:${res.failed_super_res}`,explain);
  if(res.failed_interp&&res.failed_interp!=='off'){
    const mode=res.failed_interp==='display_resample'?'temporal_smooth':requestedInterp||res.failed_interp;
    nativeModeQuarantine.set(`${runtime}|interp:${mode}`,explain);
  }
  nativeAutoRecoveryBlock={runtime,sourceKey};
  const snapshot=res.recovery_snapshot||{};
  const time=Number.isFinite(snapshot.confirmedTimePos)&&snapshot.confirmedTimePos>=0?snapshot.confirmedTimePos:knownPosition;
  state.player.enhancement.super_res='off';state.player.enhancement.interp='off';state.player.enhancement.hdr_mode='auto_passthrough';
  exitEmbeddedNativeHost({stopMpv:false,suppressResume:true});
  // Keep exact episode/line selection and existing software brightness. Native
  // track numbers are process-specific; never reinterpret them as browser IDs.
  syncEnhancementUi();refreshMobilePlayerUi();
  showGestureToast('原生画质未确认，已回退内置播放；线路与时间保留',3000);
  if(!sourceKey){finishFailedPlayback(loadId,'decode');return true;}
  const fallback=loadActiveStream(Math.max(0,Number(time)||0),{manualLine:true,forcedEngine:'browser_native',savedDur:Number(snapshot.duration)||0,autoplay:snapshot.paused!==true});
  const fallbackLoadId=state.player.streamLoadId;
  fallback.catch(()=>{if(currentPlayback(fallbackLoadId)&&getSelectedStreamKey()===sourceKey)finishFailedPlayback(fallbackLoadId,'decode');});
  return true;
}
function applyEnhancementPipeline() {
  applyVideoFitToRenderers();
  const enh = state.player.enhancement;
  // Silently enable deband on desktop/iPad whenever any visual enhancement is active
  if (!isTouchPlayerShell()) {
    const pureRtxOnly =
      (enh.super_res === 'off' || enh.super_res === 'rtx_vsr') &&
      (enh.hdr_mode === 'auto_passthrough' || enh.hdr_mode === 'rtx_video_hdr') &&
      enh.lut === 'none' &&
      enh.interp === 'off' &&
      enh.split_compare_ratio == null;
    enh.deband =
      !pureRtxOnly &&
      (enh.super_res !== 'off' ||
        enh.lut !== 'none' ||
        enh.hdr_mode !== 'auto_passthrough');
  }

  // If embedded native mpv is running: ALWAYS stay in zero-copy native mpv & hot-update over IPC
  // (including letterbox_purify.glsl, alpha_deblend_purify.glsl, 4-tier SR, RIFE, LUT, HDR, DSP)!
  if (isEmbeddedNativeActive()) {
    const splitActive = enh.split_compare_ratio != null;
    $('#splitCompareLayer')?.classList.toggle('hidden', !splitActive);
    if (splitActive) updateSplitVisuals(enh.split_compare_ratio);
    syncEnhancementUi();
    syncPurifyLookaheadLifecycle();
    syncPurifyOcrAtCurrentTime(getActivePlaybackTime(), { allowLiveProbe: false });
    requestRustPlayerPlan();

    const mySeq = ++nativeHotUpdateSeq;
    const nativeExpected=mpvRemote.session?.session_id, nativeLoadId=state.player.streamLoadId;
    const nativeSourceKey=getSelectedStreamKey(), nativeKnownPosition=getActivePlaybackTime();
    const nativeRequestedInterp=String(enh.interp||'off'),nativeRequestedSr=String(enh.super_res||'off');
    const ai = state.aiStatus || {};
    const effectiveInterp =
      enh.interp === 'rife_v4_26_heavy'
        ? (ai.rife_heavy_ready || ai.rife_426_heavy_ready ? 'rife_v4_26_heavy' : 'display_resample')
        : isRifeInterpMode(enh.interp)
          ? (ai.rife_gpu_ready ? 'rife_v4_25_lite' : 'display_resample')
          : enh.interp === 'temporal_smooth'
            ? 'display_resample'
            : 'off';
    mpvRemote
      .hotUpdate({
        art_load_id:nativeLoadId,
        super_res: enh.super_res || 'off',
        span_manual_animation:enh.super_res==='span_onnx'&&currentSpanChoice(),
        art_manual_animation:currentArtChoice(enh.super_res),
        sr_strength: Math.min(1.5,Math.max(0.5,Number(enh.sr_strength)||1)),
        interp: effectiveInterp,
        rtx_hdr: enh.hdr_mode === 'rtx_video_hdr',
        deband: Boolean(enh.deband),
        lut: enh.lut || 'none',
        clean_letterbox: enh.purify?.clean_letterbox_ads !== false,
        ...getNativeLetterboxPayload(enh),
        alpha_purify: buildNativeAlphaPurifyPayload(enh),
        erase_enabled: shouldArmNativeErase(enh),
        erase_boxes: buildNativeEraseBoxesPayload(enh),
        split_compare: enh.split_compare_ratio != null ? enh.split_compare_ratio : null,
        audio_dsp: enh.audio_dsp || 'native',
        vs_backend: state.settings.vsBackend || 'auto',
      })
      .then((res) => {
        if(recoverQuarantinedNative(res,nativeExpected,nativeLoadId,nativeSourceKey,nativeKnownPosition,nativeRequestedInterp))return;
        if (mySeq !== nativeHotUpdateSeq || !state.player.open || !isEmbeddedNativeActive()) return;
        updateNativeGpuBadge();
        if (!res?.ok || (!res.applied && !res.needs_relaunch)) {
          restoreArtPriorIfPreserved(res,nativeRequestedSr,nativeLoadId,nativeSourceKey,nativeExpected);
          if (res?.need_pack) {
            promptRequiredPack(res.need_pack, SR_LABELS[nativeRequestedSr] || INTERP_LABELS[nativeRequestedInterp] || '高级画质', res.error || '');
          } else {
            showGestureToast(res?.error || (res?.warnings || []).join('；') || '原生画质请求未确认生效', 2400);
          }
          return;
        }
        if(res.applied===true&&res.session?.observed_super_res===nativeRequestedSr&&state.player._artRequestPrior?.requested===nativeRequestedSr)state.player._artRequestPrior=null;
        if (res.warnings?.length) showGestureToast(res.warnings.join('；'), 3200);
        if (res?.needs_relaunch) {
          launchNativeGpuPlayback({
            startSecOverride: getActivePlaybackTime(),
            silent: true,
          }).catch(() => {});
        }
      })
      .catch(() => {});
    return;
  }

  // Keep Split Compare line visible immediately regardless of whether native mpv is launching or WebGL2 is rendering.
  const splitActiveNow = enh.split_compare_ratio != null;
  $('#splitCompareLayer')?.classList.toggle('hidden', !splitActiveNow);
  if (splitActiveNow) updateSplitVisuals(enh.split_compare_ratio);

  // Auto-upgrade seamlessly into embedded native mpv GPU whenever user turns on SR, RIFE, HDR, or watermark purify!
  const wantsNativePackFeature =
    enh.super_res !== 'off' ||
    enh.interp !== 'off' ||
    enh.hdr_mode === 'rtx_video_hdr' ||
    enh.purify?.watermark_mode === 'alpha_deblend' ||
    (enh.purify?.fallback_rois?.length || 0) > 0;
  if (
    state.player.open &&
    wantsNativePackFeature && !currentPurifyCompatLease() &&
    canUseEmbeddedNativeMpv() && !nativeRecoveryBlockedForCurrentSource() &&
    !state.player._autoLaunchingNative
  ) {
    state.player._autoLaunchingNative = true;
    const resumeAt = Math.max(0, getActivePlaybackTime());
    launchNativeGpuPlayback({ startSecOverride: resumeAt, silent: true })
      .catch(() => {})
      .finally(() => {
        state.player._autoLaunchingNative = false;
      });
    syncEnhancementUi();
    return;
  }

  const touchCssColorOnly = isTouchPlayerShell() && (enh.super_res || 'off') === 'off' && (enh.interp || 'off') === 'off' && enh.split_compare_ratio == null;
  pushConfigToWebgl(touchCssColorOnly ? { ...enh, lut: 'none' } : enh);
  applyPlayerBrightness(state.player.brightnessPct ?? 100);
  const useGl = webgl.active && webgl.needsWebGL();
  // Renderer owns reveal after a fresh successful final draw; the app may only hide.
  if (!useGl) webglCanvas.style.opacity = '0';
  // Keep lightweight RAF/detector alive whenever letterbox/OCR/manual purification is enabled (canvas stays opacity:0 when idle!)
  const pur = enh.purify || {};
  const hasPurifyWatch =
    !isTouchPlayerShell() &&
    (pur.clean_letterbox_ads !== false ||
      (pur.watermark_mode && pur.watermark_mode !== 'off') ||
      (pur.fallback_rois?.length || 0) > 0);
  const needLoop = useGl || (webgl.active && hasPurifyWatch);
  if (needLoop && state.player.open) webgl.start();

  if (!isTouchPlayerShell()) {
    syncPurifyLookaheadLifecycle();
    syncPurifyOcrAtCurrentTime(videoEl.currentTime || 0, { allowLiveProbe: false });
  }

  // Avoid WebKit Bug #180696 (createMediaElementSource bypasses/silences iOS native HLS audio).
  if (!state.platform?.isIos) {
    audioDsp.setProfile(enh.audio_dsp || 'native');
  }

  const splitActive = enh.split_compare_ratio != null;
  $('#splitCompareLayer')?.classList.toggle('hidden', !splitActive);
  if (splitActive) updateSplitVisuals(enh.split_compare_ratio);

  syncEnhancementUi();
  requestRustPlayerPlan();
}

function getConfirmedMediaSpecs() {
  const active = getActiveEpisodeStreams()[state.player.streamIdx] || {};
  const native = isEmbeddedNativeActive();
  const wc = isWebCodecsActive() ? webcodecsPlayer.getTelemetry() : null;
  const width = native ? mpvRemote.videoW : wc?.width || videoEl?.videoWidth;
  const height = native ? mpvRemote.videoH : wc?.height || videoEl?.videoHeight;
  const decoder=native?currentNativeDecoderObservation():null;
  const codec=native?decoder?.video_codec:(wc?.decoderObservation?.decodedFrame?wc.codec:active.video_codec);
  const audio = audioTrackCtrl.getState()?.audioTracks?.find(t => t.id === audioTrackCtrl.getState()?.activeAudioId);
  const good = n => Number.isFinite(n) && n > 0;
  return { width: good(width) ? width : null, height: good(height) ? height : null,
    fps: good(decoder?.container_fps)?decoder.container_fps:good(active.fps)?active.fps:null,
    dynamic_range: Array.isArray(active.dynamic_range) ? active.dynamic_range.map(v => String(v).toUpperCase()).filter(v => ['SDR','HDR10','HDR10PLUS','HLG','DOLBYVISION'].includes(v)) : [],
    video_codec: typeof codec === 'string' && codec ? codec : null,
    audio_codec: native?(decoder?.selected_audio_codec||null):audio?.codec||null, bitrate_kbps: good(decoder?.video_bitrate_bps_estimate)?decoder.video_bitrate_bps_estimate/1000:good(active.bitrate_kbps)?active.bitrate_kbps:null,
    has_embedded_ass: Boolean(subtitleCtrl.getState()?.tracks?.some(t => t.kind === 'embedded' && String(t.codec || '').toLowerCase() === 'ass')) };
}
async function requestRustPlayerPlan() {
  try {
    const specs = getConfirmedMediaSpecs();
    const res = await apiPost('/api/player/plan', {
      enhancement: state.player.enhancement,
      specs,
    });
    if (res.ok) state.player.rustPlan = res.plan;
  } catch {
    // non-fatal
  }
}

function syncGeekOsdVisibility() {
  const el = $('#geekOsd');
  if (!el) return;
  const show = Boolean(state.settings.showGeekOsd && state.player.open);
  el.classList.toggle('hidden', !show);
}

function resolveSrTierBadge(enh, tel) {
  if (!enh || enh.super_res === 'off') return '关闭';
  if (tel.rtxDirectActive) return 'L3 RTX 硬件直通';
  if (isL4SuperRes(enh.super_res)) return 'L4→L2 平滑回落';
  if (tel.srTier === 'L1' || enh.super_res === 'cas_light') return 'L1 CAS';
  if (tel.srTier === 'L3') return 'L3 RTX 硬件直通';
  if (tel.srTier === 'L2' || tel.neuralActive) return 'L2 神经超分';
  return 'L1 CAS';
}

function updateLiveTelemetryUi() {
  if (!state.player.open) return;
  syncVideoFitUi();
  if (isEmbeddedNativeActive()) {
    const sess = mpvRemote.session || {};
    const host = getNativeHostInfo();
    const enh = state.player.enhancement;
    const modeLbl = host.dcomp_active ? 'DComp 原子合成' : 'Win32 覆盖合成';
    const shList = Array.isArray(mpvRemote.runtime?.active_shaders) ? String(mpvRemote.runtime.active_shaders.length) : '未知';
    const resPart = mpvRemote.videoW && mpvRemote.videoH ? `${mpvRemote.videoW}×${mpvRemote.videoH}` : '原生画幅';
    const fpsPart = mpvRemote.fps ? `${mpvRemote.fps}fps` : '原生帧率';
    const hwPart = nativeDecoderActualLabel(currentNativeDecoderObservation());
    renderPlaybackEvidence(document, {mode:'native', request:enh, runtime:mpvRemote.runtime, confirmedManualSpan:currentSpanChoice()&&mpvRemote.getState().observedSuperRes==='span_onnx',confirmedManualArt:currentArtChoice(enh.super_res)&&mpvRemote.getState().observedSuperRes===enh.super_res, packs:state.packsData?.packs});
    const aiSub = $('#aiLiveSub');
    if (aiSub) aiSub.textContent = '原生 mpv · 画质请求与实际回读见本次播放诊断';
    const el = $('#geekOsd');
    if (el && state.settings.showGeekOsd) {
      el.innerHTML = [
        `<div>Host: ${esc(modeLbl)} (${esc(host.mode || 'embedded')}) · 零弹窗单窗合成</div>`,
        `<div>Engine: ${esc(sess.backend || 'mpv gpu-next')} · hwdec=${esc(hwPart)}</div>`,
        `<div>Video: ${esc(resPart)} · ${esc(fpsPart)} · Speed=${(mpvRemote.speed || 1).toFixed(2)}×</div>`,
        `<div>Shaders: ${esc(shList)} · Deband=${enh.deband ? 'ON' : 'OFF'} · LUT=${esc(LUT_LABELS[enh.lut] || enh.lut)}</div>`,
        `<div>AI 请求: [${esc(sess.tier || 'L3')}] SR=${esc(SR_LABELS[enh.super_res] || enh.super_res)} · Interp=${esc(INTERP_LABELS[enh.interp] || enh.interp)}</div>`,
      ].join('');
    }
    return;
  }
  const tel = webgl.getTelemetry();
  const enh = state.player.enhancement;
  const tierLabel = resolveSrTierBadge(enh, tel);

  const evidenceMode = isWebCodecsActive() ? 'webcodecs' : tel.webglActive ? 'webgl' : 'web';
  const quality = evidenceMode === 'web' && typeof videoEl?.getVideoPlaybackQuality === 'function' ? videoEl.getVideoPlaybackQuality() : null;
  renderPlaybackEvidence(document, {mode:evidenceMode, request:enh, webgl:tel, packs:state.packsData?.packs, quality});
  const aiSub = $('#aiLiveSub');
  if (aiSub) aiSub.textContent = evidenceMode === 'webgl' ? 'WebGL 合成 · 详情见诊断' : evidenceMode === 'webcodecs' ? 'WebCodecs · 详情见诊断' : '原生播放 · 详情见诊断';

  const lbSt = $('#purifyLbStatus');
  if (lbSt) {
    if (enh.purify?.clean_letterbox_ads === false) {
      lbSt.textContent = '已关闭';
    } else if (tel.letterboxBars) {
      lbSt.textContent = '✦ 已识别宽银幕黑边';
    } else {
      lbSt.textContent = '未识别黑边；无 GPU 负载测量';
    }
  }
  updatePurifyLookaheadUi();
  const purSub = $('#purifyLiveSub');
  if (purSub) {
    const wmOn = Boolean(enh.purify?.watermark_mode && enh.purify.watermark_mode !== 'off');
    const ocrActiveCount = Number(tel.ocrActiveCount || 0);
    const matchedText = String(tel.ocrMatchedText || '').trim();
    const totalManual = Number(tel.manualRoiCount ?? enh.purify?.fallback_rois?.length ?? 0);
    const activeManual = Number(tel.activeManualRoiCount ?? totalManual);
    const parts = [];
    if (ocrActiveCount > 0) {
      parts.push(matchedText ? `正在无痕擦除：${matchedText}` : `正在无痕擦除赞助水印 (${ocrActiveCount} 处)`);
    }
    if (totalManual > 0) parts.push(`手动无痕 ${activeManual}/${totalManual} 处`);
    if (ocrActiveCount === 0 && tel.bannerLocked) parts.push('已锁定片中赞助条');
    if (tel.cornerLocked) parts.push('已锁定角标');

    if (ocrActiveCount > 0) {
      purSub.textContent = `✦ ${parts.join(' · ')} (${tel.purifyPassMs ?? 0}ms)`;
    } else if (tel.purifyActive || activeManual > 0 || tel.cornerLocked || tel.bannerLocked) {
      purSub.textContent = `Pass 0 前置净化 (${tel.purifyPassMs ?? 0}ms) · ${parts.length ? parts.join(' · ') : '自动监测中'}`;
    } else if (wmOn) {
      const manualHint = totalManual > 0 ? ` · 手动无痕 ${activeManual}/${totalManual} 处` : '';
      purSub.textContent = `语义巡航中（无水印 · 0 干预）${manualHint}`;
    } else if (totalManual > 0) {
      purSub.textContent = `手动无痕 ${activeManual}/${totalManual} 处（待命 · 0 干预）`;
    } else {
      purSub.textContent = '未报告局部校正';
    }
  }

  const el = $('#geekOsd');
  if (!el || !state.settings.showGeekOsd) return;
  const planVo = state.player.rustPlan?.mpv_options?.vo || 'gpu-next';
  const neuralLine = tel.rtxDirectActive
    ? 'NVIDIA RTX 硬件直通'
    : tel.neuralActive
      ? `${esc(tel.neuralModel)} (${tel.neuralW}×${tel.neuralH}, ${tel.neuralMs}ms)`
      : '关闭';
  const capNote = tel.mobileResCap ? ` · Cap=${esc(tel.mobileResCap)}` : '';
  const thermalNote = tel.thermalFallbackCount ? ` · ThermalFallback=${tel.thermalFallbackCount}` : '';
  el.innerHTML = [
    `<div>GPU: ${esc(state.hardware?.gpu_name || 'WebGL 2.0')}</div>`,
    `<div>WebGL GPU: ${esc(tel.webglRenderer || 'WebGL 2.0')}</div>`,
    `<div>Neural: ${neuralLine}</div>`,
    `<div>Video: ${tel.videoW}×${tel.videoH} → ${tel.renderW}×${tel.renderH} (${tel.sourceFps}→${tel.webglActive ? `${tel.fps}fps` : '原生'}) · 补帧 ${tel.interpFrames} · 丢帧 ${tel.droppedVideoFrames}/${tel.totalVideoFrames}</div>`,
    `<div>Shader: ${tel.webglActive ? `${(tel.gpuTimingValid === true && Number.isFinite(tel.gpuMs) ? tel.gpuMs.toFixed(2) : '未知')} ms/frame · MaxGap ${tel.maxRafGapMs}ms` : '无 GPU 计时'}</div>`,
    `<div>AI 请求: [${esc(tierLabel)}] SR=${SR_LABELS[enh.super_res] || enh.super_res} · Interp=${INTERP_LABELS[enh.interp] || enh.interp}${capNote}${thermalNote}</div>`,
    `<div>Color/Audio: ${LUT_LABELS[enh.lut] || enh.lut} · ${HDR_LABELS[enh.hdr_mode] || enh.hdr_mode} · ${AUDIO_LABELS[enh.audio_dsp] || enh.audio_dsp} · vo=${esc(planVo)}</div>`,
  ].join('');
}

async function launchPlayer(detail, streamIdx = 0, episodeIdx = 0, { manualLine = false, preferredStreamKey = '', resumeAt = null, migrationResumeConfirmed = false } = {}) {
  if(detail?._migrationReview && resumeAt!=null){
    const checked=resolveLegacyMigrationResume(detail._migrationReview,detail);
    if(!migrationResumeConfirmed||!checked||checked.episodeIndex!==Number(episodeIdx)||checked.positionSec!==Number(resumeAt)){
      showToast('旧版续播位置需要在详情页明确核对。');return;
    }
  }
  if((isAiShortItem(detail?.item)||isAiShortId(detail?.item?.id))&&['official_watch','metadata_only'].includes(detail.item.ai_short?.availability)){
    showToast('此条目没有可用内置播放线路');return;
  }
  // Windows Desktop: open the exact same player UI inside an independent second window
  // so the main Biro window stays cleanly on the movie detail / intro page!
  if (isWindowsDesktop() && !isPlayerWindow() && !isTouchPlayerShell()) {
    const sent = desktopIpc('open_player_window', {
      payload: JSON.stringify({
        detail,
        streamIdx,
        episodeIdx,
        manualLine: Boolean(manualLine),
        preferredStreamKey: preferredStreamKey || '',
        resumeAt,
        migrationResumeConfirmed,
      }),
    });
    if (sent) return;
  }
  state.player._suppressMpvStopResume = false;
  // Exit active PiP cleanly before launching a new title so media elements return to #playerStage
  if (state.player.pipWin || document.pictureInPictureElement) {
    await exitCinemaPip({ keepOverlayHidden: false });
  }
  const continuingQuickPlay = state.player.open && state.player.detail == null && playerLoadingUi.getState().phase === 'resolving';
  noteManualTrackSelection(); // invalidate any old launch/resume intent
  resetPlayerVisualStage();
  state.player.detail = detail;
  state.player.pendingPlaybackTarget = {kind:detail.item?.kind||'movie',id:detail.item?.id||'',title:detail.item?.title||''};
  state.player.episodeIdx = Math.max(0, Math.min(episodeIdx, Math.max(0, (detail.episodes?.length || 1) - 1)));
  state.player.epPage = Math.floor(state.player.episodeIdx / 16);
  state.player.epReverse = Boolean(uiPrefs.playerEpReverse);
  state.player.manualPresenceGate = uiPrefs.manualPresenceGate !== false;
  state.player.qualityListExpanded = false;
  const activeStreams = getActiveEpisodeStreams();
  const resolvedIdx = preferredStreamKey
    ? findPreferredStreamIndex(activeStreams, preferredStreamKey)
    : Math.max(0, Math.min(streamIdx, Math.max(0, activeStreams.length - 1)));
  state.player.streamIdx = resolvedIdx;
  state.player.open = true;
  if (!continuingQuickPlay) {
    state.player.streamLoadId = playbackSession.begin(0);
    playerLoadingUi.begin(state.player.streamLoadId, { phase: 'resolving', timeoutMs: 40000, resetDeadline: true });
  }
  state.player.autoSkippedIntro = false;
  state.player.autoSkippedOutro = false;
  state.player.failoverTried = 0;
  if (detail?.item) recordTasteSignal(detail.item, 4.0);

  resetHudTimeline();
  closeAllPopovers();
  $('#playerToolsFold')?.classList.remove('is-open');
  $('#oneshotHint')?.classList.add('hidden');
  $('#skipIntroWrap')?.classList.add('hidden');
  $('#playerOverlay').classList.remove('hidden');
  document.body.classList.add('player-open');
  syncBodyModalLock();
  syncGeekOsdVisibility();

  const s = state.settings;
  const isTouch = isTouchPlayerShell();
  const isPhoneOnly = document.body.classList.contains('biro-mobile');
  const isIpadShell = document.body.classList.contains('biro-ipad');
  state.player.adCleanStats = { removed: 0, skippedSec: 0, circuitBroken: false, rawMode: false, toastedUrl: '' };
  exitRoiDrawMode();
  const savedSrStrength = Number.isFinite(Number(uiPrefs.srStrength))
    ? Math.max(0.2, Math.min(1.5, Number(uiPrefs.srStrength)))
    : 1.0;
  const savedRate = Number.isFinite(Number(uiPrefs.playbackRate))
    ? Math.max(0.5, Math.min(3.0, Number(uiPrefs.playbackRate)))
    : 1.0;
  videoEl.playbackRate = savedRate;
  $$('#speedMenuList .pop-menu-item').forEach((x) => x.classList.toggle('active', Number(x.dataset.rate) === savedRate));
  const speedBtn = $('#btnPopoverSpeed');
  if (speedBtn) speedBtn.textContent = savedRate === 1 ? '倍速' : `${savedRate}×`;
  const srRange = $('#srStrengthRange');
  if (srRange) srRange.value = String(Math.round(savedSrStrength * 100));
  const srVal = $('#srStrengthVal');
  if (srVal) srVal.textContent = `${Math.round(savedSrStrength * 100)}%`;

  const normDefaultSr = normalizeSuperResMode(s.defaultSuperRes);
  const resolvedTouchSr = isPhoneOnly
    ? (normDefaultSr === 'off' ? 'off' : 'fsr_easu')
    : isIpadShell
      ? (normDefaultSr === 'off'
          ? 'off'
          : normDefaultSr === 'fsr_easu'
            ? 'fsr_easu'
            : normDefaultSr === 'anime4k_large'
              ? 'anime4k_medium'
              : 'art_cnn_c4_f16')
      : normDefaultSr;

  const safeDefaultSr=['off','fsr_easu'].includes(resolvedTouchSr)?resolvedTouchSr:'off';
  const rawDefaultInterp = s.defaultInterp || 'off';
  const safeDefaultInterp = rawDefaultInterp === 'temporal_smooth' ? 'temporal_smooth' : 'off';
  state.player._advancedDefaultDeferred = (safeDefaultSr !== resolvedTouchSr) || (safeDefaultInterp !== rawDefaultInterp);
  // Sync latest shared uiPrefs from localStorage so main window and independent player window never drift.
  Object.assign(uiPrefs, DEFAULT_UI_PREFS, loadLocalJson(UI_PREFS_KEY, {}));
  const savedHlsClean = Boolean(uiPrefs.cleanHlsAds ?? s.scrubM3u8Ads);
  const savedManualGate = uiPrefs.manualPresenceGate !== false;
  state.player.manualPresenceGate = savedManualGate;
  state.player.enhancement = {
    super_res: safeDefaultSr,
    sr_strength: savedSrStrength,
    hdr_mode: isTouch ? 'auto_passthrough' : (s.defaultHdr || 'auto_passthrough'),
    lut: s.defaultLut || 'none',
    deband: isTouch ? false : Boolean(s.defaultDeband),
    interp: safeDefaultInterp,
    audio_dsp: s.defaultAudioDsp || 'native',
    split_compare_ratio: null,
    purify: {
      clean_hls_ads: savedHlsClean,
      clean_letterbox_ads: s.cleanLetterboxAds !== false,
      watermark_mode: isTouch ? 'off' : normalizeWatermarkMode(uiPrefs.watermarkMode),
      protect_bottom_subtitles: savedManualGate,
      fallback_rois: [],
    },
  };
  applyEnhancementPipeline();
  if (detail?.item?.id) {
    loadPerSeriesPurifyProfile(detail.item.id);
  }

  if (isPhoneOnly && typeof window.__BIRO_NATIVE__?.setOrientation === 'function') {
    try { window.__BIRO_NATIVE__.setOrientation('auto','player-enter'); } catch {}
  }

  updatePlayerHeader();
  populateQualityMenu();
  resetMobilePlayerState();
  refreshMobilePlayerUi();
  syncNativeShellState();
  populateEpisodesMenu();
  syncSkipPopoverUi();
  syncDanmakuSettingsUi();
  syncMoreToolsUi();
  renderTheaterSidePanel();
  const allowSideOpen = isIpadShell
    ? Boolean(uiPrefs.theaterSideOpen) && (window.innerWidth || 0) >= 960
    : Boolean(uiPrefs.theaterSideOpen) && !isPhoneOnly;
  applyTheaterSideState(allowSideOpen);

  danmaku.load(detail.danmaku_samples || []);
  updateDanmakuSourceBadge('cinema_fallback', (detail.danmaku_samples || []).length, false);
  applyDanmakuPrefsToEngine();
  danmaku.start();
  state.player._danmakuLoadedKey = null;
  subtitleCtrl.attachVideo(videoEl);
  autoPilot.resetEpisode(detail.episodes?.[state.player.episodeIdx]?.id || detail.item.id);
  autoPilot.start();

  const session = beginEpisodeProgress(true);
  const launchGeneration = state.player.streamLoadId;
  const launchTrackEpoch = state.player.manualTrackSelectionEpoch;
  const savedEntry = await readEpisodeResume(detail, state.player.episodeIdx, getSavedEpisodeProgressEntry(detail.item.id, state.player.episodeIdx));
  if (progressSession !== session || !currentPlayback(launchGeneration)) return;
  await stageSavedTrackResume(savedEntry?.trackResume, session, launchGeneration, launchTrackEpoch);
  if (progressSession !== session || !currentPlayback(launchGeneration)) return;
  const resumeSec = resumeAt != null && Number.isFinite(Number(resumeAt)) ? Math.max(0, Number(resumeAt)) : (savedEntry?.pos || 0);
  await loadActiveStream(resumeSec, {
    manualLine,
    savedDur: savedEntry?.dur || 0,
    showResumeToast: resumeSec > 3,
  });
  bumpHud();

  clearInterval(state.player.osdTimer);
  state.player.osdTimer = setInterval(updateLiveTelemetryUi, 500);

  clearInterval(state.player.progressTimer);
  state.player.progressTimer = setInterval(persistPlaybackProgress, 3000);

  clearTimeout(state.player.hintTimer);
  if (s.showOneShotHints && state.player.enhancement.super_res === 'off') {
    state.player.hintTimer = setTimeout(checkOneShotHint, 3600);
  }
}

function updatePlayerHeader() {
  const detail = state.player.detail;
  if (!detail) return;
  const item = detail.item;
  const eps = detail.episodes || [];
  const ep = eps[state.player.episodeIdx];
  const streams = getActiveEpisodeStreams();
  const st = streams[state.player.streamIdx];
  const epText = ep ? (ep.title || episodeDisplayLabel(ep)) : (item.episodeLabel || '');
  $('#playerTitle').textContent = epText ? `${item.title} · ${epText}` : item.title;
  $('#playerSubtitle').textContent = [st?.label, st?.quality, item.year].filter(Boolean).join(' · ');
  const nextBtn = $('#nextEpBtn');
  if (nextBtn) {
    const isMultiEp = eps.length > 1;
    const isLast = state.player.episodeIdx + 1 >= eps.length;
    nextBtn.classList.toggle('hidden', !isMultiEp);
    nextBtn.disabled = isLast;
    nextBtn.title = isLast ? '已是最后一集' : '下一集';
  }
  renderTheaterSidePanel();
}

function populateQualityMenu() {
  const streams = getActiveEpisodeStreams();
  const list = $('#qualityMenuList');
  const btn = $('#btnPopoverQuality');
  const btnText = $('#qualityBtnText');
  const curIdx = state.player.streamIdx || 0;
  const active = streams[curIdx];
  const enrichBtn = $('#btnEnrichMoreLines');
  if (enrichBtn) {
    const detItem = state.player.detail?.item;
    const hideEnrich = Boolean(detItem && (isAiShortItem(detItem) || isAiShortId(detItem.id)));
    enrichBtn.classList.toggle('hidden', hideEnrich);
  }
  if (btn) {
    const disp = active ? formatCompactLineDisplay(active, curIdx) : null;
    const label = disp ? disp.title.split(' · ')[0] : '线路';
    if (btnText) btnText.textContent = label;
    else btn.textContent = label;
  }
  if (!list) return;

  const expanded = Boolean(state.player.qualityListExpanded);
  const needsFold = streams.length > PLAYER_LINE_COMPACT_LIMIT;
  const visibleIndices = [];
  if (!needsFold || expanded) {
    for (let i = 0; i < streams.length; i++) visibleIndices.push(i);
  } else {
    for (let i = 0; i < Math.min(PLAYER_LINE_COMPACT_LIMIT, streams.length); i++) visibleIndices.push(i);
    if (curIdx >= PLAYER_LINE_COMPACT_LIMIT && curIdx < streams.length) {
      visibleIndices.push(curIdx);
    }
  }

  const det = state.player.detail;
  const exactAiShortPlayer = Boolean(det && (det._aiShortExact || isAiShortItem(det.item) || isAiShortId(det.item?.id)));
  const extraHubCandidates = exactAiShortPlayer
    ? []
    : (det?._hubStreams || []).filter(
        (line) =>
          ['emby', 'jellyfin', 'stremio', 'pansou', 'magnet'].includes(String(line?.source_kind || '')) &&
          (/^https?:\/\//i.test(line?.url || '') || /^biro-hub:\/\/(pansou|magnet)\b/i.test(line?.url || '')) &&
          !streams.some((st) => getCanonicalStreamKey(st) === getCanonicalStreamKey(line))
      );

  const hiddenCount = Math.max(0, streams.length - PLAYER_LINE_COMPACT_LIMIT);
  list.innerHTML =
    visibleIndices
      .map((idx) => {
        const st = streams[idx];
        const { title, badge, isPremiumBadge } = formatCompactLineDisplay(st, idx);
        return `
      <button class="pop-menu-item pop-line-item ${idx === curIdx ? 'active' : ''}" data-pick-stream="${idx}" title="${esc(st.label || title)}">
        <span class="pop-line-name">${esc(title)}</span>
        <span class="pop-line-badge${isPremiumBadge ? ' is-4k' : ''}">${esc(badge)}</span>
      </button>`;
      })
      .join('') +
    (needsFold
      ? `<button class="pop-line-more-btn" id="toggleAllQualityLinesBtn" type="button">${
          expanded ? '收起备用源 ▴' : `展开全部备用源 (+${hiddenCount}) ▾`
        }</button>`
      : '') +
    (extraHubCandidates.length
      ? `<div style="padding:6px 10px 3px;font-size:11px;color:var(--text-tertiary);border-top:1px solid rgba(255,255,255,0.08);margin-top:4px">4K 网盘 / 磁力 / 媒体服候选</div>` +
        extraHubCandidates
          .slice(0, 12)
          .map((st, hi) => {
            const { title, badge } = formatCompactLineDisplay(st, hi);
            return `
          <button class="pop-menu-item pop-line-item" data-pick-hub-stream="${hi}" title="${esc(st.note || st.label || title)}">
            <span class="pop-line-name">${esc(title)}</span>
            <span class="pop-line-badge is-4k">${esc(badge || '4K')}</span>
          </button>`;
          })
          .join('')
      : '');

  $('#toggleAllQualityLinesBtn', list)?.addEventListener('click', (e) => {
    e.stopPropagation();
    resetPopoverIdleTimer();
    state.player.qualityListExpanded = !state.player.qualityListExpanded;
    populateQualityMenu();
  });

  $$('[data-pick-hub-stream]', list).forEach((el) => {
    el.addEventListener('click', async (e) => {
      e.stopPropagation();
      resetPopoverIdleTimer();
      const picked = extraHubCandidates[Number(el.dataset.pickHubStream)];
      if (!picked || !state.player.detail) return;
      state.player.detail._manualHubSelection = true;
      const expected = getCanonicalStreamKey(picked);
      const current = getActiveEpisodeStreams();
      const idx = current.findIndex((st) => getCanonicalStreamKey(st) === expected);
      if (!expected || idx < 0) {
        showToast('4K 线路已更新，请重试');
        populateQualityMenu();
        return;
      }
      const curT = getActivePlaybackTime();
      playerLoadingUi.reset();
      state.player.streamIdx = idx;
      state.player.failoverTried = 0;
      populateQualityMenu();
      updatePlayerHeader();
      showGestureToast(`正在切换 4K 线路：${current[idx].label}`, 1500);
      await loadActiveStream(curT, { manualLine: true });
    });
  });

  $$('[data-pick-stream]', list).forEach((el) => {
    el.addEventListener('click', async (e) => {
      e.stopPropagation();
      resetPopoverIdleTimer();
      const renderedIdx=Number(el.dataset.pickStream);
      const expected=getCanonicalStreamKey(streams[renderedIdx]);
      const current=getActiveEpisodeStreams();
      const idx=current.findIndex(st=>getCanonicalStreamKey(st)===expected);
      if(!expected||idx<0){showToast('线路已更新，请重新选择');populateQualityMenu();return;}
      if(expected===getSelectedStreamKey())return;
      const curT=getActivePlaybackTime();
      playerLoadingUi.reset();
      state.player.streamIdx=idx;
      state.player.failoverTried = 0;
      populateQualityMenu();
      updatePlayerHeader();
      showGestureToast(`正在切换线路：${current[idx].label}`, 1300);
      await loadActiveStream(curT, { manualLine: true });
    });
  });
}

function getActivePanSouStreamMeta() {
  const streams = getActiveEpisodeStreams();
  const active = streams[state.player.streamIdx] || streams[0];
  if (!active || !String(active.url || '').startsWith('biro-hub://pansou')) return null;
  try {
    const parsed = new URL(active.url);
    return {
      stream: active,
      provider: parsed.searchParams.get('provider') || 'quark',
      share_url: parsed.searchParams.get('share_url') || '',
      passcode: parsed.searchParams.get('passcode') || '',
      title: parsed.searchParams.get('title') || state.player.detail?.item?.title || '',
    };
  } catch {
    return null;
  }
}

async function fetchActiveCloudShareFiles({ force = false } = {}) {
  const meta = getActivePanSouStreamMeta();
  if (!meta || !meta.share_url) return null;
  const cacheKey = `${meta.provider}|${meta.share_url}|${meta.passcode}`;
  if (!state.player.cloudFilesCache) state.player.cloudFilesCache = new Map();
  if (!force && state.player.cloudFilesCache.has(cacheKey)) {
    return state.player.cloudFilesCache.get(cacheKey);
  }
  try {
    const res = await apiPost('/api/hub/pansou/files', {
      provider: meta.provider,
      share_url: meta.share_url,
      passcode: meta.passcode,
    });
    if (res?.ok && Array.isArray(res.files)) {
      state.player.cloudFilesCache.set(cacheKey, res);
      return res;
    }
    return { ok: false, files: [], folders: [], error: res?.error || '读取网盘目录失败' };
  } catch (e) {
    return { ok: false, files: [], folders: [], error: e?.message || '读取网盘目录失败' };
  }
}

async function playCloudShareFile(fileObj) {
  const meta = getActivePanSouStreamMeta();
  if (!meta || !fileObj?.fid) return;
  const { stream } = meta;
  stream._selectedCloudFile = {
    fid: fileObj.fid,
    fid_token: fileObj.fid_token || '',
    parent_dir_fid: fileObj.parent_dir_fid || '0',
    name: fileObj.name || '',
  };
  stream._resolvedCacheKey = '';
  stream._resolvedProxyUrl = '';
  state.player.failoverTried = 0;
  resetHudTimeline();
  populateEpisodesMenu();
  refreshMobilePlayerUi();
  showGestureToast(`正在加载网盘文件：${fileObj.name}`, 1600);
  await loadActiveStream(0, { manualLine: true });
}

// Tencent Video-style grouped paginated episodes + integrated Cloud Share Directory Browser inside existing Player popover!
// Switching range chunks / sort order / cloud folder NEVER auto-closes the popover and adds ZERO new toolbar buttons.
function populateEpisodesMenu() {
  const eps = state.player.detail?.episodes || [];
  const cloudMeta = getActivePanSouStreamMeta();
  const btn = $('#btnPopoverEpisodes');
  const rangesEl = $('#playerEpRanges');
  const grid = $('#playerEpisodeList');
  const heading = $('#playerEpHeading');
  const sortBtn = $('#playerEpSortBtn');
  if (!btn || !grid) return;

  const hasCloudShare = Boolean(cloudMeta);
  const canOpen = eps.length > 0 || hasCloudShare;
  btn.classList.toggle('hidden', !canOpen);
  if (!canOpen) return;

  if (!hasCloudShare) state.player.epBrowserMode = 'episodes';
  const cloudMode = hasCloudShare && (eps.length === 0 || state.player.epBrowserMode === 'cloud');

  if (sortBtn) {
    sortBtn.classList.toggle('hidden', cloudMode);
    sortBtn.textContent = state.player.epReverse ? '倒序 ↓' : '正序 ↑';
  }

  // Inline subtle mode switch inside existing popover header actions ONLY when both episodes & cloud share exist
  const headRow = heading?.parentElement;
  const actionsHost = $('.pop-header-actions', headRow || document) || headRow;
  let modeToggle = $('#playerEpCloudToggle', headRow || document);
  if (hasCloudShare && eps.length > 0 && actionsHost) {
    if (!modeToggle) {
      modeToggle = document.createElement('button');
      modeToggle.id = 'playerEpCloudToggle';
      modeToggle.type = 'button';
      modeToggle.className = 'ep-sort-btn';
      modeToggle.addEventListener('click', (e) => {
        e.stopPropagation();
        state.player.epBrowserMode = state.player.epBrowserMode === 'cloud' ? 'episodes' : 'cloud';
        populateEpisodesMenu();
        resetPopoverIdleTimer();
      });
      if (sortBtn && sortBtn.parentElement === actionsHost) {
        actionsHost.insertBefore(modeToggle, sortBtn);
      } else {
        actionsHost.appendChild(modeToggle);
      }
    }
    modeToggle.classList.remove('hidden');
    modeToggle.textContent = cloudMode ? '剧集列表' : '网盘目录';
  } else if (modeToggle) {
    modeToggle.classList.add('hidden');
  }

  if (cloudMode) {
    if (heading) heading.textContent = '网盘目录选片';
    const cacheKey = `${cloudMeta.provider}|${cloudMeta.share_url}|${cloudMeta.passcode}`;
    const cached = state.player.cloudFilesCache?.get(cacheKey);
    if (!cached) {
      if (rangesEl) rangesEl.classList.add('hidden');
      grid.style.gridTemplateColumns = '1fr';
      grid.innerHTML = `<div style="padding:14px 6px;text-align:center;font-size:12px;color:var(--text-tertiary)">正在读取网盘分享目录…</div>`;
      fetchActiveCloudShareFiles().then(() => {
        if (state.player.open) populateEpisodesMenu();
      });
      return;
    }
    const allFiles = cached.files || [];
    const folders = cached.folders || [];
    if (!allFiles.length) {
      if (rangesEl) rangesEl.classList.add('hidden');
      grid.style.gridTemplateColumns = '1fr';
      grid.innerHTML = `<div style="padding:14px 6px;text-align:center;font-size:12px;color:var(--text-tertiary)">${esc(cached.error || '目录中暂无可播放视频文件')}</div>`;
      return;
    }
    if (heading) heading.textContent = `网盘目录（${allFiles.length} 个视频）`;
    const activeFolder =
      state.player.cloudActiveFolder && folders.includes(state.player.cloudActiveFolder)
        ? state.player.cloudActiveFolder
        : folders[0] || '';
    state.player.cloudActiveFolder = activeFolder;

    if (rangesEl) {
      rangesEl.classList.toggle('hidden', folders.length <= 1);
      rangesEl.innerHTML = folders
        .map(
          (f) =>
            `<button class="ep-range-tab ${f === activeFolder ? 'active' : ''}" data-cloud-folder="${esc(f)}" style="max-width:140px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${esc(f)}</button>`
        )
        .join('');
      $$('[data-cloud-folder]', rangesEl).forEach((b) => {
        b.addEventListener('click', (e) => {
          e.stopPropagation();
          state.player.cloudActiveFolder = b.dataset.cloudFolder;
          populateEpisodesMenu();
          resetPopoverIdleTimer();
        });
      });
    }

    const visibleFiles = folders.length > 1 ? allFiles.filter((f) => f.folder === activeFolder) : allFiles;
    const selectedFid = cloudMeta.stream._selectedCloudFile?.fid || '';
    grid.style.gridTemplateColumns = '1fr';
    grid.innerHTML = visibleFiles
      .map((f, idx) => {
        const sizeMb = f.size ? `${(f.size / (1024 * 1024 * 1024) >= 1 ? `${(f.size / (1024 * 1024 * 1024)).toFixed(2)}G` : `${Math.round(f.size / (1024 * 1024))}M`)}` : '';
        const epTag = f.episode_guess ? `E${String(f.episode_guess).padStart(2, '0')} · ` : '';
        return `<button class="pop-ep-btn ${f.fid === selectedFid ? 'active' : ''}" data-pick-cloud-file="${idx}" title="${esc(f.name)}" style="display:flex;align-items:center;justify-content:space-between;gap:8px;padding:7px 10px;text-align:left;min-width:0;overflow:hidden"><span style="min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${esc(epTag + f.name)}</span>${sizeMb ? `<span style="flex-shrink:0;font-size:10.5px;opacity:0.68">${esc(sizeMb)}</span>` : ''}</button>`;
      })
      .join('');
    $$('[data-pick-cloud-file]', grid).forEach((el) => {
      el.addEventListener('click', async (e) => {
        e.stopPropagation();
        resetPopoverIdleTimer();
        const f = visibleFiles[Number(el.dataset.pickCloudFile)];
        if (f) await playCloudShareFile(f);
      });
    });
    return;
  }

  if (heading) heading.textContent = `选集播放（共 ${eps.length} 集）`;

  const chunks = buildEpisodeChunks(eps.length, 16, state.player.epReverse);
  if (state.player.epPage >= chunks.length) state.player.epPage = 0;
  const activeChunk = chunks[state.player.epPage] || { indices: [] };

  if (rangesEl) {
    rangesEl.classList.toggle('hidden', chunks.length <= 1);
    rangesEl.innerHTML = chunks
      .map(
        (ch, idx) =>
          `<button class="ep-range-tab ${idx === state.player.epPage ? 'active' : ''}" data-player-ep-page="${idx}">${esc(ch.label)}</button>`
      )
      .join('');
    $$('[data-player-ep-page]', rangesEl).forEach((b) => {
      b.addEventListener('click', (e) => {
        e.stopPropagation();
        state.player.epPage = Number(b.dataset.playerEpPage);
        populateEpisodesMenu();
        resetPopoverIdleTimer();
      });
    });
  }

  grid.style.gridTemplateColumns = 'repeat(4, 1fr)';
  grid.innerHTML = activeChunk.indices
    .map((idx, pos) => {
      const ep = eps[idx];
      const lbl =
        ep.title && ep.title.length <= 5 && /\d/.test(ep.title)
          ? ep.title.replace(/^第/, '').replace(/集$/, '')
          : (Number(ep.episode)>0?String(ep.episode).padStart(2,'0'):(ep.title||'未标注'));
      return `<button class="pop-ep-btn ${idx === state.player.episodeIdx ? 'active' : ''}" style="--stagger:${pos}" data-pick-ep="${idx}" title="${esc(ep.title || '')}">${esc(lbl)}</button>`;
    })
    .join('');

  $$('[data-pick-ep]', grid).forEach((el) => {
    el.addEventListener('click', async (e) => {
      e.stopPropagation();
      resetPopoverIdleTimer();
      const idx = Number(el.dataset.pickEp);
      const prevStream = getActiveEpisodeStreams()[state.player.streamIdx] || null;
      if (idx !== state.player.episodeIdx) {
        persistPlaybackProgress();
      }
      state.player.episodeIdx = idx;
      const nextStreams = getActiveEpisodeStreams();
      state.player.streamIdx = findPreferredStreamIndex(nextStreams, prevStream);
      state.player.failoverTried = 0;
      state.player.autoSkippedIntro = false;
      resetHudTimeline();
      populateEpisodesMenu();
      populateQualityMenu();
      updatePlayerHeader();
      showGestureToast(`正在播放：${eps[idx].title || episodeDisplayLabel(eps[idx])}`, 1200);
      const epSaved = getSavedEpisodeProgressEntry(state.player.detail?.item?.id, idx);
      const epResumeSec = epSaved?.pos || 0;
      await loadActiveStream(epResumeSec, {
        manualLine: Boolean(prevStream),
        savedDur: epSaved?.dur || 0,
        showResumeToast: epResumeSec > 3,
      });
    });
  });
}

function clearPlaybackWatchdogs() {
  if (state.player.startupWatchdogTimer) {
    clearTimeout(state.player.startupWatchdogTimer);
    state.player.startupWatchdogTimer = null;
  }
  if (state.player.stallWatchdogTimer) {
    clearTimeout(state.player.stallWatchdogTimer);
    state.player.stallWatchdogTimer = null;
  }
  if (state.player.stallEscalateTimer) {
    clearTimeout(state.player.stallEscalateTimer);
    state.player.stallEscalateTimer = null;
  }
}

function armPlaybackStartupWatchdog(loadId, isLazyHubStream = false, isDirectPremium = false) {
  clearPlaybackWatchdogs();
  const timeoutMs = isLazyHubStream ? 26000 : isDirectPremium ? 18000 : 18000;
  state.player.startupWatchdogTimer = setTimeout(async () => {
    if (loadId !== state.player.streamLoadId || !state.player.open) return;
    if (state.player.nativeEmbedded || mpvRemote.isActive()) return;
    if (isAirPlayWirelessActive()) {
      playerLoadingUi.ready(loadId);
      showGestureToast('电视正在缓冲 AirPlay 流；若长时间无画面请在投屏中切换「代理中转」或使用屏幕镜像', 3600);
      return;
    }
    if (playerLoadingUi.getState().phase === 'ready') return;
    const streams = getActiveEpisodeStreams();
    const cur = streams[state.player.streamIdx] || streams[0];
    // On direct/cloud/magnet streams, try transcode/remux/mpv recovery before jumping away to VOD
    if ((isLazyHubStream || isDirectPremium) && !cur?._watchdogEscalated) {
      if (cur) cur._watchdogEscalated = true;
      const ai = state.aiStatus || {};
      const curBackend = state.player.activeDecodeBackend;
      const curProf = inspectStreamCodecProfile(cur || {}, cur?.url || '');
      const isHdrOr10bit = Boolean(curProf.isHdr || curProf.is10bit);
      if (canUseEmbeddedNativeMpv()) {
        showGestureToast('✦ 正在切至原生 GPU 引擎 (mpv) 保留原画加速起播…', 2200);
        const ok = await launchNativeGpuPlayback({ hwdecOverride: 'auto' });
        if (ok) return;
      }
      if (curBackend !== 'remux_aac' && curBackend !== 'ffmpeg_transcode' && ai.ffmpeg_ready && activeStreamProxyTokenPrefix) {
        showGestureToast('✦ 正在切换无损封装兼容（保留原画质与位深）…', 2200);
        await loadActiveStream(getActivePlaybackTime(), { manualLine: true, forcedEngine: 'remux_aac' });
        return;
      }
      if (!isHdrOr10bit && curBackend !== 'ffmpeg_transcode' && ai.ffmpeg_ready && activeStreamProxyTokenPrefix) {
        showGestureToast('✦ 当前原盘起播较慢，正在切换 FFmpeg 兼容解码加速…', 2200);
        await loadActiveStream(getActivePlaybackTime(), { manualLine: true, forcedEngine: 'ffmpeg_transcode' });
        return;
      }
      if (isHdrOr10bit) {
        showGestureToast('HDR / 10位原片不自动降级为 8位转码；如需兼容转换请在「解码与引擎」手动选择', 3200);
      }
    }
    showGestureToast('线路起播过慢，正在自愈切换极速线路…', 1800);
    tryFailoverStream();
  }, timeoutMs);
}

function armPlaybackStallWatchdog() {
  if (!state.player.open || videoEl.paused || state.player.isDraggingSeek) return;
  if (state.player.nativeEmbedded || mpvRemote.isActive() || isAirPlayWirelessActive()) return;
  if (state.player.stallWatchdogTimer) return;
  const loadId = state.player.streamLoadId;
  const frozenAt = videoEl.currentTime || 0;
  state.player.stallWatchdogTimer = setTimeout(() => {
    state.player.stallWatchdogTimer = null;
    if (loadId !== state.player.streamLoadId || !state.player.open || videoEl.paused) return;
    if (state.player.nativeEmbedded || mpvRemote.isActive()) return;
    if (Math.abs((videoEl.currentTime || 0) - frozenAt) > 0.35) return;
    // Step 1: gentle HLS reload recovery before failing over
    if (state.player.hls) {
      try {
        showGestureToast('缓冲卡顿，正在尝试断流自愈…', 1600);
        state.player.hls.startLoad();
      } catch {
        // ignore
      }
      state.player.stallEscalateTimer = setTimeout(() => {
        state.player.stallEscalateTimer = null;
        if (loadId !== state.player.streamLoadId || !state.player.open || videoEl.paused) return;
        if (Math.abs((videoEl.currentTime || 0) - frozenAt) > 0.35) return;
        showGestureToast('线路持续拥堵，正在自动切换稳定线路…', 1800);
        tryFailoverStream();
      }, 5500);
    } else {
      showGestureToast('线路持续拥堵，正在自动切换稳定线路…', 1800);
      tryFailoverStream();
    }
  }, 10000);
}

function destroyHls() {
  clearPlaybackWatchdogs();
  if (typeof state.player.resumeCleanup === 'function') {
    state.player.resumeCleanup();
    state.player.resumeCleanup = null;
  }
  state.player.pendingResumeSec = 0;
  if (state.player.hls) {
    try {
      state.player.hls.destroy();
    } catch {
      // ignore
    }
    state.player.hls = null;
  }
  resetSeekPreview({ keepCache: true });
  stopPurifyLookaheadScanner({ resetSource: true });
  stopPurifyExportPoller();
}

// A remux reload is a new playback/probe generation, not a new work or track identity.
function playbackTrackScope(stream = null) {
  const identity = episodeProgressKey();
  const streams = getActiveEpisodeStreams();
  const selected = stream || streams[state.player.streamIdx] || streams[0];
  const line = getCanonicalStreamKey(selected);
  return identity && line ? JSON.stringify([identity.media_id, identity.episode_id, line]) : null;
}
function preparePlaybackTrackReload() {
  const scope = playbackTrackScope();
  if (!scope || state.player.trackSelectionScope !== scope) {
    state.player.selectedAudioIdx = null;
    state.player.trackSubtitleRestore = null;
  } else {
    const selected = subtitleCtrl.snapshotReloadSelection();
    if (selected) state.player.trackSubtitleRestore = { scope, track: selected };
    // If an earlier identical-source reload has not reached its current probe yet, retain its request.
  }
  state.player.trackSelectionScope = scope;
  state.player.confirmedRemuxTrack = null;
  state.player.savedTrackProbe = null;
  if (state.player.savedTrackResume?.scope !== scope) state.player.savedTrackResume = null;
  if (state.player.persistedTrackIntent?.scope !== scope) state.player.persistedTrackIntent = null;
  for (const kind of ['audio','subtitle']) {
    if (state.player.manualTrackRequests?.[kind]?.scope !== scope) delete state.player.manualTrackRequests?.[kind];
  }
  if (state.player.trackResumeApplying?.scope !== scope) state.player.trackResumeApplying = null;
  audioTrackCtrl.clear(); // never leave an earlier source marked active while a new load is unresolved
}
function checkPlaybackTrackScope(stream) {
  const scope = playbackTrackScope(stream);
  if (!scope || state.player.trackSelectionScope !== scope) {
    state.player.selectedAudioIdx = null;
    state.player.trackSubtitleRestore = null;
  }
  state.player.trackSelectionScope = scope;
  if (state.player.savedTrackResume?.scope !== scope) state.player.savedTrackResume = null;
  if (state.player.persistedTrackIntent?.scope !== scope) state.player.persistedTrackIntent = null;
  for (const kind of ['audio','subtitle']) {
    if (state.player.manualTrackRequests?.[kind]?.scope !== scope) delete state.player.manualTrackRequests?.[kind];
  }
  if (state.player.trackResumeApplying?.scope !== scope) state.player.trackResumeApplying = null;
}
function clearTrackSubtitleRestore() { state.player.trackSubtitleRestore = null; }
// Per-line persisted preference is independent of actual decoder/UI state.
function persistableTrackId(kind, value) {
  const id = value == null ? '' : String(value);
  return (kind === 'audio' ? /^(?:remux|native|hls):[0-9]{1,6}$/ : /^(?:off|embedded:[0-9]{1,6})$/).test(id) ? id : null;
}
function noteManualTrackSelection(kind = null, target = null) {
  state.player.pausedTrackPreflight?.abort();
  state.player.manualTrackSelectionEpoch = (state.player.manualTrackSelectionEpoch || 0) + 1;
  state.player.savedTrackResume = null;
  state.player.savedTrackProbe = null;
  if (state.player.trackResumeApplying) {
    subtitleCtrl.cancelPendingSelection();
    state.player.trackResumeApplying = null;
  }
  if (kind !== 'audio' && kind !== 'subtitle') {
    state.player.persistedTrackIntent = null;
    state.player.manualTrackRequests = {};
    return null;
  }
  const scope = playbackTrackScope();
  if (!scope || scope !== state.player.trackSelectionScope) return null;
  const request = {kind, target:String(target ?? ''), scope};
  (state.player.manualTrackRequests ||= {})[kind] = request;
  return request;
}
function acknowledgeManualTrackPreference(request, actual, {native = false, external = false} = {}) {
  if (!request || state.player.manualTrackRequests?.[request.kind] !== request ||
      request.scope !== state.player.trackSelectionScope || request.scope !== playbackTrackScope() || !state.player.open) return false;
  const id=actual == null ? '' : String(actual);
  // Native session-local IDs retire a prior browser preference only on real ACK; never guess restore ID.
  const matched = external ? request.target === '__local__' && Boolean(id)
    : native ? (request.target==='off' ? id==='off'||id==='no'||id==='-1'||id==='' : request.target===('mpv:'+id))
    : request.target===id;
  if(!matched)return false;
  const prior=state.player.persistedTrackIntent;
  const intent=prior?.scope===request.scope ? {...prior} : {scope:request.scope,revision:null,
    audio:persistableTrackId('audio',audioTrackCtrl.getState()?.activeAudioId),
    subtitle:persistableTrackId('subtitle',subtitleCtrl.getState()?.activeTrackId)};
  intent[request.kind]=(native&&request.target!=='off')||external ? null : persistableTrackId(request.kind,(id==='no'||id==='-1'||(native&&request.target==='off'))?'off':id);
  state.player.persistedTrackIntent=intent;
  delete state.player.manualTrackRequests[request.kind];
  return true;
}
function readSavedTrackChoice(progress, identity) {
  if (!progress || progress.deleted || progress.completed || !identity ||
      String(progress.media_id) !== identity.media_id || String(progress.episode_id) !== identity.episode_id ||
      !/^source-v2:[0-9a-f]{64}$/.test(progress.timeline_revision || '')) return null;
  const audio = typeof progress.selected_audio_track === 'string' &&
    /^(remux|native|hls):[0-9]{1,6}$/.test(progress.selected_audio_track) ? progress.selected_audio_track : null;
  const subtitle = typeof progress.selected_subtitle_track === 'string' &&
    /^(off|embedded:[0-9]{1,6})$/.test(progress.selected_subtitle_track) ? progress.selected_subtitle_track : null;
  // Local external/Whisper files and native-mpv numeric IDs are not safely
  // reconstructible from this record; retain the real defaults, never guess.
  if (!audio && !subtitle) return null;
  return { revision: progress.timeline_revision, audio, subtitle };
}
async function sourceTrackBinding(key) {
  if (!key || !globalThis.crypto?.subtle) return 'source-v1';
  try {
    const bytes = await globalThis.crypto.subtle.digest('SHA-256', new TextEncoder().encode(key));
    return 'source-v2:' + Array.from(new Uint8Array(bytes), n => n.toString(16).padStart(2, '0')).join('');
  } catch { return 'source-v1'; }
}
async function stageSavedTrackResume(choice, session, generation, epoch) {
  if (!choice || epoch !== state.player.manualTrackSelectionEpoch ||
      progressSession !== session || !currentPlayback(generation)) return false;
  const scope = playbackTrackScope();
  const streams = getActiveEpisodeStreams();
  const key = getCanonicalStreamKey(streams[state.player.streamIdx] || streams[0]);
  const actualBinding = await sourceTrackBinding(key);
  if (!scope || choice.revision !== actualBinding || actualBinding === 'source-v1' ||
      scope !== playbackTrackScope() || epoch !== state.player.manualTrackSelectionEpoch ||
      progressSession !== session || !currentPlayback(generation)) return false;
  state.player.savedTrackResume = { ...choice, scope, epoch };
  // One-shot restore can be consumed while pack/probe is unavailable. Do not lose confirmed preference.
  state.player.persistedTrackIntent = { ...choice, scope };
  return true;
}
async function maybeRestoreSavedBrowserTracks(generation) {
  const request = state.player.savedTrackResume;
  const probe = state.player.savedTrackProbe;
  if (!request || !probe || probe.generation !== generation ||
      state.player._browserFirstFrameGeneration !== generation || !currentPlayback(generation) ||
      request.scope !== state.player.trackSelectionScope || request.scope !== playbackTrackScope() ||
      request.epoch !== state.player.manualTrackSelectionEpoch) return false;
  // One-shot consumption, before awaiting any decoder/tracks operation. A late
  // frame or duplicate probe cannot repeat the old preference.
  state.player.savedTrackResume = null;
  state.player.savedTrackProbe = null;
  state.player.trackResumeApplying = request;
  const stillCurrent = () => currentPlayback(generation) && request.scope === state.player.trackSelectionScope &&
    request.scope === playbackTrackScope() && request.epoch === state.player.manualTrackSelectionEpoch &&
    state.player.trackResumeApplying === request;
  try {
    const subtitle = subtitleCtrl.getState();
    if (request.subtitle === 'off') {
      if (subtitle.enabled && stillCurrent()) await subtitleCtrl.selectTrack('off', probe.probed.tokenPrefix);
    } else if (request.subtitle && stillCurrent()) {
      const tracks = subtitle.tracks.filter(t => t.kind === 'embedded' && t.id === request.subtitle);
      if (tracks.length === 1) {
        try { await subtitleCtrl.selectTrack(tracks[0].id, probe.probed.tokenPrefix); } catch {}
      }
    }
    if (!stillCurrent()) return false;
    const audio = audioTrackCtrl.getState();
    if (request.audio && request.audio !== audio.activeAudioId) {
      const tracks = audio.audioTracks.filter(t => t.id === request.audio);
      if (tracks.length === 1) {
        // Normal existing controller requires actual route/HLS/native audio ACK.
        // For remux the next generation's frame+probe confirms active UI anew.
        await audioTrackCtrl.selectAudioTrack(tracks[0].id, {
          hls: state.player.hls, videoEl,
          onNeedRemuxAudioIdx: index => stillCurrent() ? requestRemuxAudioTrack(index) : { ok: false, stale: true },
        });
      }
    }
    return true;
  } finally {
    if (state.player.trackResumeApplying === request) state.player.trackResumeApplying = null;
  }
}
// The resolved request and actual media URI must match, and the current generation must
// have presented a frame. Keep this proof even if the asynchronous track probe arrives later.
function confirmedRemuxTrackIndex(generation) {
  const want = state.player.selectedAudioIdx;
  if (!currentPlayback(generation) || !Number.isInteger(want) || want < 0 || videoEl?.readyState < 2 ||
      playbackTrackScope() !== state.player.trackSelectionScope || !activeStreamProxyTokenPrefix) return null;
  try {
    const actual = new URL(videoEl.currentSrc, location.href);
    const expected = new URL(state.player.activeStreamUrl, location.href);
    if (actual.origin !== location.origin || expected.origin !== actual.origin ||
        actual.pathname !== expected.pathname ||
        !/^\/api\/media\/[^/]+\/(remux|transcode)$/.test(actual.pathname) ||
        actual.searchParams.get('audio_idx') !== String(want) ||
        expected.searchParams.get('audio_idx') !== String(want)) return null;
    return want;
  } catch { return null; }
}
function confirmTrackRouteOnFirstFrame(generation) {
  if (!currentPlayback(generation)) return;
  const intended = state.player.selectedAudioIdx;
  const actual = confirmedRemuxTrackIndex(generation);
  if (actual != null) {
    const proof = { generation, scope: state.player.trackSelectionScope, index: actual, tokenPrefix: activeStreamProxyTokenPrefix };
    state.player.confirmedRemuxTrack = proof;
    if(audioTrackCtrl.confirmRemuxAudioTrack(proof.index, proof.tokenPrefix))
      acknowledgeManualTrackPreference(state.player.manualTrackRequests?.audio,'remux:'+proof.index);
  } else if (Number.isInteger(intended)) {
    // The frame belongs to a different (fallback/raw) route, not the requested track.
    state.player.selectedAudioIdx = null;
    state.player.confirmedRemuxTrack = null;
    showToast('请求音轨尚未确认，保留实际可用音轨');
  }
}
function applyProbeRemuxConfirmation(generation) {
  const proof = state.player.confirmedRemuxTrack;
  if (!currentPlayback(generation) || proof?.generation !== generation ||
      proof.scope !== state.player.trackSelectionScope ||
      confirmedRemuxTrackIndex(generation) !== proof.index) return false;
  const ok=audioTrackCtrl.confirmRemuxAudioTrack(proof.index, proof.tokenPrefix);
  if(ok)acknowledgeManualTrackPreference(state.player.manualTrackRequests?.audio,'remux:'+proof.index);
  return ok;
}
function currentPausedTrackPreparation(p){
  return !!p && currentPlayback(p.generation) && playbackTrackScope()===p.scope &&
    p.scope===state.player.trackSelectionScope && p.epoch===state.player.manualTrackSelectionEpoch &&
    activeStreamProxyTokenPrefix===p.token && isActivePlaybackPaused() &&
    Math.abs(getActivePlaybackTime()-p.position)<0.12;
}
async function preparePausedTrackTimeline(p){
  if(!currentPausedTrackPreparation(p))return null;
  const url=buildMediaRemuxUrl(p.token,p.position,p.index);
  if(!url)return null;
  const abort=new AbortController(),parent=playbackSession.controller.signal;
  if(parent.aborted)return null;
  const stop=()=>abort.abort();state.player.pausedTrackPreflight?.abort();
  state.player.pausedTrackPreflight=abort;parent.addEventListener('abort',stop,{once:true});
  // Keep the actual paused image and controls throughout this separately bounded, cancellable stage.
  const budget=setTimeout(stop,40000);
  try{
    const res=await fetch(url+'&timeline_only=true',{signal:abort.signal,cache:'no-store'});
    const meta=res.ok?await res.json():null;
    if(abort.signal.aborted||!currentPausedTrackPreparation(p)||!meta?.ok||
        !Number.isFinite(meta.origin_sec)||meta.origin_sec<0||meta.origin_sec>p.position+.15)return null;
    return {url,scope:p.scope,epoch:p.epoch,meta};
  }catch{return null;}
  finally{clearTimeout(budget);parent.removeEventListener('abort',stop);if(state.player.pausedTrackPreflight===abort)state.player.pausedTrackPreflight=null;}
}
async function requestRemuxAudioTrack(streamIndex) {
  if (!Number.isInteger(streamIndex) || streamIndex < 0 || !state.player.open ||
      playbackTrackScope() !== state.player.trackSelectionScope) return { ok: false };
  const position=getActivePlaybackTime(),savedDur=getActivePlaybackDuration(),paused=isActivePlaybackPaused();
  let preparedTrackTimeline=null;
  if(paused && position>.05 && state.player.decodeRoute!=='ffmpeg_transcode' &&
      !isEmbeddedNativeActive()&&!isWebCodecsActive() && /^\/api\/media\/[a-f0-9]{64}$/i.test(activeStreamProxyTokenPrefix)){
    const p={generation:state.player.streamLoadId,scope:playbackTrackScope(),epoch:state.player.manualTrackSelectionEpoch,
      token:activeStreamProxyTokenPrefix,position,index:streamIndex};
    showGestureToast('正在核验音轨时间轴，暂停画面保留',1800);
    preparedTrackTimeline=await preparePausedTrackTimeline(p);
    if(!preparedTrackTimeline||!currentPausedTrackPreparation(p)){
      if(currentPausedTrackPreparation(p))showGestureToast('音轨时间轴未确认，保留当前画面',1800);
      return {ok:false};
    }
  }
  state.player.selectedAudioIdx = streamIndex;
  if (state.player.decodeRoute !== 'ffmpeg_transcode') state.player.decodeRoute = 'remux_aac';
  showGestureToast('✦ 正在通过无损 Remux 切换音轨…', 1800);
  await loadActiveStream(position,{manualLine:true,autoplay:!paused,savedDur,preparedTrackTimeline});
  return { pending: true };
}
// Actual first-frame gate, same token/current episode/load and explicit retry only.
async function refreshCurrentTrackMetadata(generation=state.player.streamLoadId,force=false){
  if(!currentPlayback(generation)||state.player._browserFirstFrameGeneration!==generation||isEmbeddedNativeActive()||isWebCodecsActive())return false;
  const prefix=activeStreamProxyTokenPrefix,scope=playbackTrackScope();
  if(!prefix||!scope)return false;
  if(!force&&state.player._trackProbeStartedGeneration===generation)return false;
  state.player._trackProbeStartedGeneration=generation;
  if(force&&!state.player.savedTrackResume&&state.player.persistedTrackIntent?.revision&&state.player.persistedTrackIntent.scope===scope){
    await stageSavedTrackResume(state.player.persistedTrackIntent,progressSession,generation,state.player.manualTrackSelectionEpoch);
  }
  if(!currentPlayback(generation)||scope!==playbackTrackScope()||prefix!==activeStreamProxyTokenPrefix)return false;
  const probed=await audioTrackCtrl.probeForStream(prefix,state.player.hls,videoEl,{signal:playbackSession.controller.signal,force});
  if(!currentPlayback(generation)||!probed||scope!==playbackTrackScope()||prefix!==activeStreamProxyTokenPrefix)return false;
  if(probed.probeState!=='ready'){syncTracksUi();return false;}
  applyProbeRemuxConfirmation(generation);
  await restoreSameScopeSubtitle(probed,generation);
  if(currentPlayback(generation)&&state.player.savedTrackResume){
    state.player.savedTrackProbe={generation,probed};
    await maybeRestoreSavedBrowserTracks(generation);
  }
  return true;
}

async function restoreSameScopeSubtitle(probed, generation) {
  if (!currentPlayback(generation) || !probed) return;
  const restore = state.player.trackSubtitleRestore;
  const scope = state.player.trackSelectionScope;
  const wanted = restore?.scope === scope ? restore.track : null;
  const options = { tokenPrefix: probed.tokenPrefix, preserveLocal: false };
  const tracks = [...(probed.subtitleTracks || [])];
  if (wanted?.kind === 'local' && typeof wanted.vtt === 'string') tracks.push(wanted);
  if(wanted?.kind==='embedded'&&typeof wanted.vtt==='string'&&wanted.tokenPrefix===probed.tokenPrefix){const exact=tracks.find(t=>t.id===wanted.id&&t.kind===wanted.kind&&t.streamIndex===wanted.streamIndex);if(exact)exact.vtt=wanted.vtt;}
  subtitleCtrl.setTracks(tracks, options);
  if (wanted) {
    const matching = tracks.find(t => t.id === wanted.id && t.kind === wanted.kind &&
      (wanted.kind === 'local' || t.streamIndex === wanted.streamIndex));
    if (matching) {
      try { await subtitleCtrl.selectTrack(matching.id, probed.tokenPrefix); } catch { /* an unconfirmed subtitle stays off */ }
    }
    if (currentPlayback(generation) && state.player.trackSubtitleRestore === restore) clearTrackSubtitleRestore();
  }
  if (currentPlayback(generation)) syncTracksUi();
}

async function loadActiveStream(
  seekToSec = 0,
  { manualLine = false, forceRaw = false, savedDur = 0, showResumeToast = false, forcedEngine = null, autoplay = true, hlsCleanScope = '', preparedTrackTimeline = null, purifyCompatTransition = null } = {}
) {
  if(purifyCompatTransition&&!(purifyCompatTransition===state.player._purifyCompatPending&&samePurifyCompatSource(purifyCompatTransition.from)&&isEmbeddedNativeActive()&&mpvRemote.session?.session_id===purifyCompatTransition.session&&forcedEngine==='browser_native'&&forceRaw===true&&!autoplay))return false;
  state.player._purifyCompatPending=null;state.player._purifyCompatLease=null;state.player._purifyCompatMessage='';
  stopOwnedCardRuntime();
  cancelActiveWhisper();
  resetSingleOperationConsent(document);
  resetOwnedDynamicMaskPreview();
  webgl.clearKnownOwnedOverlay?.();
  if ($('#purifyKnownOwnedConsent')) $('#purifyKnownOwnedConsent').checked = false;
  if ($('#purifyKnownOwnedStatus')) $('#purifyKnownOwnedStatus').textContent = '新线路需重新确认；保持原画';
  if ($('#purifyHlsAuthorizedCurrent')) $('#purifyHlsAuthorizedCurrent').checked = false;
  if ($('#whisperSubStatus')) $('#whisperSubStatus').textContent = '未启动';
  renderPlaybackEvidence(document, { mode: 'idle', packs: state.packsData?.packs });
  if (state.player.iosNativePipPending || state.player.iosNativePipActive) {
    state.player.iosNativePipPending = false;
    state.player.iosNativePipActive = false;
    state.player.iosNativePipGeneration = null;
    window.__BIRO_NATIVE__?.stopIosPip?.();
  }
  beginEpisodeProgress();
  const myLoadId = playbackSession.begin(seekToSec, savedDur);
  state.player.streamLoadId = myLoadId;
  if(purifyCompatTransition)state.player._purifyCompatLease={...purifyCompatTransition.from,generation:myLoadId,snap:purifyCompatTransition.snap,pending:true,transition:purifyCompatTransition};
  state.player._artRequestPrior=null;state.player._artManualChoice=null;if(isExactArtMode(state.player.enhancement?.super_res))state.player.enhancement.super_res='off';
  // A manual animation choice never crosses a media load, retry, line, or episode boundary.
  if(state.player._r73ManualSpanSource){
    state.player._r73ManualSpanSource=null;
    if(state.player.enhancement?.super_res==='span_onnx')state.player.enhancement.super_res='off';
  }
  const generationSignal = playbackSession.controller.signal;
  state.player.activeStreamUrl = '';
  activeStreamProxyTokenPrefix = '';
  state.player.transportFailure = false;
  state.player._browserLoadStarted=performance.now();
  state.player._sourceStartedAt=state.player._browserLoadStarted;
  state.player.lastFailedLineKey='';
  state.player.activeSourceSnapshot=null;
  state.player.isLoadingSource = true;
  state.player.stallCount = 0;
  state.player._stallActive = false;
  if (!state.player.failedStreamKeys) state.player.failedStreamKeys = new Set();
  if (state.player.failoverTried === 0) {
    state.player.failedStreamKeys.clear();
  }

  // Preserve only the canonical same-line selected-track intent before clearing its old decoder.
  preparePlaybackTrackReload();
  // Always wipe previous video/WebGL/WebCodecs frame synchronously BEFORE any async resolve/fetch!
  resetPlayerVisualStage();
  const dmKey = state.player.detail?.item?.id + ':' + state.player.episodeIdx;
  if (state.player._danmakuLoadedKey !== dmKey) {
    danmaku.setComments([]);
    updateDanmakuSourceBadge('cinema_fallback', 0, false);
    loadRealEpisodeDanmaku();
  }
  resetHudTimeline();
  playerLoadingUi.begin(myLoadId, { phase: 'resolving', timeoutMs: 40000 });

  let streams = getActiveEpisodeStreams();
  if (!streams.length) {
    const det = state.player.detail;
    const item = det?.item;
    if (item && !det._deepEnriched) {
      const rescued = await runInPlayerDeepEnrich({
        kind: item.kind || 'movie',
        id: item.id || '',
        title: item.title || '',
        loadId: myLoadId,
      });
      if (myLoadId !== state.player.streamLoadId || !state.player.open) return;
      if (rescued) {
        state.player.detail = rescued;
        if (state.activeDetail?.item?.id === rescued.item.id) state.activeDetail = rescued;
        updatePlayerHeader();
        populateQualityMenu();
        populateEpisodesMenu();
        refreshMobilePlayerUi();
        streams = getActiveEpisodeStreams();
      }
    }
    if (!streams.length) {
      showPlayerEmptyState({
        kind: item?.kind || 'movie',
        id: item?.id || '',
        title: item?.title || '',
      });
      return;
    }
  }

  const safeSeekSec = Number.isFinite(seekToSec) ? Math.max(0, seekToSec) : 0;
  const safeSavedDur = Number.isFinite(savedDur) && savedDur > 10 ? savedDur : 0;
  state.player.pendingResumeSec = safeSeekSec;
  if (safeSeekSec > 3) {
    $('#timeCurrent').textContent = formatTime(safeSeekSec);
    if (safeSavedDur > 10) {
      $('#timeTotal').textContent = formatTime(safeSavedDur);
      const prePct = Math.max(0, Math.min(100, (safeSeekSec / safeSavedDur) * 100));
      $('#seekPlayed').style.width = `${prePct}%`;
      $('#seekThumb').style.left = `${prePct}%`;
    }
  }

  const wantVodAdsClean = !forceRaw && state.player.enhancement.purify?.clean_hls_ads === true && !hlsCleanScope;
  const wantRaw = !wantVodAdsClean;
  state.player.adCleanStats = { removed: 0, skippedSec: 0, circuitBroken: false, rawMode: wantRaw, toastedUrl: '' };
  syncPurifyUi();

  let stream=streams[state.player.streamIdx]||streams[0];
  checkPlaybackTrackScope(stream);
  rememberActiveSource(myLoadId,stream);
  let proxyUrl=stream.url;
  let isHls = stream.format === 'hls' || stream.url.toLowerCase().includes('.m3u8');

  // Resolve on-demand 4K Hub lines (PanSou Cloud Drive temp transfer / local rqbit Magnet stream) right inside the Player!
  const activeEpObj = state.player.detail?.episodes?.[state.player.episodeIdx];
  const activeEpNum = activeEpObj ? Number(activeEpObj.episode || state.player.episodeIdx + 1) : null;
  if (String(stream.url || '').startsWith('biro-hub://')) {
    const selCloudFile = stream._selectedCloudFile || null;
    const cacheKey = `${state.player.episodeIdx}|${selCloudFile?.fid || ''}|${stream.url}`;
    const cacheFresh =
      stream._resolvedCacheKey === cacheKey &&
      stream._resolvedProxyUrl &&
      Date.now() - (stream._resolvedAt || 0) < 8 * 60 * 1000;
    if (cacheFresh) {
      proxyUrl = stream._resolvedProxyUrl;
      isHls = Boolean(stream._resolvedIsHls);
    } else {
      try {
        const parsed = new URL(stream.url);
        const hubType = parsed.hostname;
        if (hubType === 'pansou') {
          $('#loaderText').textContent = '正在免囤片临时转存 4K 网盘直链（停播自动清理）…';
          const clientMode = isWindowsDesktop() ? 'desktop' : isTouchPlayerShell() ? 'mobile' : 'web';
          const urlEpNum = Number(parsed.searchParams.get('episode')) || null;
          const r = await apiPost(
            '/api/hub/pansou/resolve',
            {
              provider: parsed.searchParams.get('provider') || 'quark',
              share_url: parsed.searchParams.get('share_url') || '',
              passcode: parsed.searchParams.get('passcode') || '',
              title: parsed.searchParams.get('title') || state.player.detail?.item?.title || '',
              episode: selCloudFile ? null : (activeEpNum || urlEpNum),
              file_id: selCloudFile?.fid || null,
              file_token: selCloudFile?.fid_token || null,
              parent_dir_fid: selCloudFile?.parent_dir_fid || null,
              file_name: selCloudFile?.name || null,
              client_mode: clientMode,
            },
            { timeoutMs: 30000, retries: 0, signal: generationSignal }
          );
          if (myLoadId !== state.player.streamLoadId || !state.player.open) return;
          if (!r.ok || !acceptedPlayerProxy(r.proxy_url)) {
            throw new Error(r.error || '网盘 4K 直链解析失败');
          }
          proxyUrl = r.proxy_url;
          isHls = Boolean(r.is_hls) || String(proxyUrl).toLowerCase().includes('.m3u8');
          stream._resolvedCacheKey = cacheKey;
          stream._resolvedAt = Date.now();
          stream._resolvedProxyUrl = proxyUrl;
          stream._resolvedRawProxyUrl = r.raw_proxy_url || proxyUrl;
          stream._resolvedHlsProxyUrl = r.hls_proxy_url || null;
          stream._resolvedHlsIsM3u8 =
            r.hls_is_m3u8 != null
              ? Boolean(r.hls_is_m3u8)
              : Boolean(r.is_hls) || String(r.hls_url || r.hls_proxy_url || '').toLowerCase().includes('.m3u8');
          stream._resolvedFileName = r.file_name || '';
          stream._resolvedIsMkv = Boolean(r.is_mkv || /\.mkv\b/i.test(r.file_name || ''));
          stream._resolvedIsDolbyVision = Boolean(r.is_dolby_vision);
          stream._resolvedNeedsRemux = Boolean(r.needs_remux);
          stream._resolvedNeedsNativeAudio = Boolean(r.needs_native_audio);
          stream._resolvedBrowserCompat = Boolean(r.browser_compat);
          stream._resolvedIsHls = isHls;
          if (r.resolved_meta && state.player.detail?.item) {
            applyResolvedMetaToItem(state.player.detail.item, r.resolved_meta);
            updatePlayerHeader();
          }
          const toastName = r.resolved_meta?.title
            ? `${r.resolved_meta.title}${r.resolved_meta.episode_label ? ` ${r.resolved_meta.episode_label}` : ''}`
            : (r.file_name || stream.label);
          showGestureToast(`✦ 4K 网盘直链就绪：${toastName}`, 2000);
          populateEpisodesMenu();
          refreshMobilePlayerUi();
        } else if (hubType === 'magnet') {
          $('#loaderText').textContent = '正在连接本机 rqbit 引擎加载 4K 磁力流（等待做种元数据）…';
          const urlEpNum = Number(parsed.searchParams.get('episode')) || null;
          const r = await apiPost(
            '/api/hub/rqbit/stream',
            {
              magnet: parsed.searchParams.get('magnet') || '',
              episode: activeEpNum || urlEpNum,
            },
            { timeoutMs: 16000, retries: 0, signal: generationSignal }
          );
          if (myLoadId !== state.player.streamLoadId || !state.player.open) return;
          if (!r.ok || !acceptedPlayerProxy(r.proxy_url)) {
            throw new Error(r.error || '本机 rqbit 磁力引擎未就绪');
          }
          proxyUrl = r.proxy_url;
          isHls = false;
          stream._resolvedCacheKey = cacheKey;
          stream._resolvedAt = Date.now();
          stream._resolvedProxyUrl = proxyUrl;
          stream._resolvedRawProxyUrl = r.raw_proxy_url || proxyUrl;
          stream._resolvedFileName = r.file_name || '';
          stream._resolvedIsMkv = Boolean(r.is_mkv || /\.mkv\b/i.test(r.file_name || ''));
          stream._resolvedIsDolbyVision = Boolean(r.is_dolby_vision);
          stream._resolvedNeedsRemux = Boolean(r.needs_remux);
          stream._resolvedNeedsNativeAudio = Boolean(r.needs_native_audio);
          stream._resolvedBrowserCompat = Boolean(r.browser_compat);
          stream._resolvedIsHls = false;
          if (r.resolved_meta && state.player.detail?.item) {
            applyResolvedMetaToItem(state.player.detail.item, r.resolved_meta);
            updatePlayerHeader();
          }
          showGestureToast(`✦ 本机 4K 磁力流已就绪${r.file_name ? `：${r.file_name}` : ''}`, 2000);
        }
      } catch (err) {
        if (myLoadId !== state.player.streamLoadId || !state.player.open) return;
        const msg = err?.message || '4K 通道解析失败';
        if (!state.player.failedStreamKeys) state.player.failedStreamKeys = new Set();
        const failedKey = getCanonicalStreamKey(stream);
        if (failedKey) {
          state.player.failedStreamKeys.add(failedKey);
          state.player.lastFailedLineKey=failedKey;
        }
        // If local rqbit engine is missing or disabled, mark all magnet lines skipped immediately
        // so failover jumps straight to live cloud/online streams instead of stalling 4x16s!
        if (/rqbit|未安装|尚未启用本地/i.test(msg)) {
          for (const st of streams) {
            if (String(st.source_kind || '').toLowerCase() === 'magnet' || String(st.url || '').startsWith('biro-hub://magnet')) {
              const mk = getCanonicalStreamKey(st);
              if (mk) state.player.failedStreamKeys.add(mk);
            }
          }
        }
        if (state.player.failoverTried + 1 < streams.length) {
          showToast(`${msg}，正在切换备用线路…`, 2400);
          await tryFailoverStream(stream);
          return;
        }
        finishFailedPlayback(myLoadId, 'network');
        return;
      }
    }
  }

  const recordAdCleanStats = (removed, skippedSec, circuitBroken, keyUrl) => {
    if (!Number.isFinite(removed)) return;
    if (removed > state.player.adCleanStats.removed || circuitBroken) {
      state.player.adCleanStats.removed = Math.max(state.player.adCleanStats.removed, removed);
      state.player.adCleanStats.skippedSec = Math.max(state.player.adCleanStats.skippedSec, skippedSec || 0);
      state.player.adCleanStats.circuitBroken = Boolean(circuitBroken);
      syncPurifyUi();
      updatePlayerEnhancementButtons();
      if (removed > 0 && skippedSec >= 2 && state.player.adCleanStats.toastedUrl !== keyUrl) {
        state.player.adCleanStats.toastedUrl = keyUrl;
        showGestureToast(`✦ 已无感跳过 ${Math.round(skippedSec)} 秒插播广告`, 1800);
      }
    }
  };

  // Parallel Multi-Line Fastest-Start Racer: race up to 8 unfailed direct VOD lines!
  // Also runs during failover onto direct VOD lines so broken lines jump straight to the fastest live stream in <500ms!
  const isTopDirectVod =
    !String(stream.url || '').startsWith('biro-hub://') &&
    !['local', 'emby', 'jellyfin', 'stremio', 'pansou', 'magnet'].includes(String(stream.source_kind || '').toLowerCase());
  const directCandidates = isTopDirectVod
    ? streams
        .map((s, origIdx) => ({ s, origIdx }))
        .filter(
          ({ s }) =>
            !String(s.url || '').startsWith('biro-hub://') &&
            !state.player.failedStreamKeys?.has(getCanonicalStreamKey(s))
        )
        .slice(0, 8)
    : [];
  if (
    !manualLine &&
    !wantRaw &&
    isTopDirectVod &&
    directCandidates.length > 1
  ) {
    $('#loaderText').textContent = `正在并发测速 ${directCandidates.length} 条高清线路…`;
    try {
      const fast = await apiPost('/api/play/fastest', {
        candidates: directCandidates.map((c) => c.s.url),
        candidate_ids: directCandidates.map((c) => c.s.id || ''),
        raw: wantRaw,
      }, { timeoutMs: 5800, retries: 0, signal: generationSignal });
      if (!currentPlayback(myLoadId)) return;
      if (fast.ok && acceptedPlayerProxy(fast.proxy_url) && typeof fast.best_index === 'number') {
        const picked = directCandidates[fast.best_index];
        if (picked) {
          state.player.streamIdx = picked.origIdx;
          stream = picked.s;
          rememberActiveSource(myLoadId,stream);
        }
        proxyUrl = fast.proxy_url;
        isHls = Boolean(fast.is_hls);
        if (fast.clean_stats) {
          recordAdCleanStats(
            fast.clean_stats.removed_segments,
            fast.clean_stats.skipped_duration_sec,
            fast.clean_stats.circuit_broken,
            stream.url
          );
        }
        populateQualityMenu();
        updatePlayerHeader();
        $('#loaderText').textContent = `已锁定极速线路：${stream.label}…`;
      }
    } catch {
      // fall through cleanly to single-line register
    }
  }

  if (!currentPlayback(myLoadId)) return;
  if (proxyUrl === stream.url && !String(stream.url).startsWith('/api/media/')) {
    const preloaded = !wantRaw ? autoPilot.consumePreloaded(stream.url) : null;
    {
      $('#loaderText').textContent = wantRaw ? `正在切换原始流直通 (raw=1) ${stream.label}…` : `正在连接 ${stream.label}…`;
      try {
        const priorToken=String(stream._resolvedRawProxyUrl||preloaded?.proxy_url||'').match(/^\/api\/media\/([a-f0-9]{64})(?:[/?#]|$)/i)?.[1]||null;
        const reg=await apiPost('/api/play/register',{
          url:stream.url,headers:{},raw:wantRaw,clean_vod_ads:wantVodAdsClean,stream_id:stream.id||null,format:stream.format||null,reuse_token:wantVodAdsClean?null:priorToken
        }, { timeoutMs: 10000, retries: 0, signal: generationSignal });
        if (!currentPlayback(myLoadId)) return;
        if (reg.ok && acceptedPlayerProxy(reg.proxy_url)) {
          proxyUrl = reg.proxy_url;
          isHls = Boolean(reg.is_hls);
          if (reg.clean_stats) {
            recordAdCleanStats(
              reg.clean_stats.removed_segments,
              reg.clean_stats.skipped_duration_sec,
              reg.clean_stats.circuit_broken,
              stream.url
            );
          }
        } else {
          await tryFailoverStream(stream, reg?.code === 'source_not_authorized' ? 'register_rejected' : 'register_unavailable');
          return;
        }
      } catch {
        if (currentPlayback(myLoadId)) await tryFailoverStream(stream, 'network');
        return;
      }
    }
  }
  if (!currentPlayback(myLoadId)) return;
  if (!acceptedPlayerProxy(proxyUrl)) {
    await tryFailoverStream(stream, 'register_rejected');
    return;
  }
  const compatibilityLease=currentPurifyCompatLease();
  if(compatibilityLease&&(isHls||compatTokenOf(proxyUrl)!==compatibilityLease.token||getSelectedStreamKey()!==compatibilityLease.key)){refreshPurifyCompatStatus('原片令牌变化；未继承兼容权限');return false;}
  playerLoadingUi.update(myLoadId, 'connecting');

  // Preserve lossless raw proxy URL for native mpv switching across direct/cloud/magnet streams
  if (proxyUrl) {
    if (!String(stream.url || '').startsWith('biro-hub://') || !stream._resolvedRawProxyUrl) {
      stream._resolvedRawProxyUrl = proxyUrl;
    }
    if (!String(stream.url || '').startsWith('biro-hub://') || !stream._resolvedProxyUrl) {
      stream._resolvedProxyUrl = proxyUrl;
    }
  }

  activeStreamProxyTokenPrefix = String(proxyUrl || '').match(/^(\/api\/media\/[^/?#]+)/)?.[1] || '';
  state.player.selectedAudioIdx = state.player.selectedAudioIdx ?? null;

  if (myLoadId !== state.player.streamLoadId || !state.player.open) return;

  const isZeroWatermarkHub = ['pansou', 'emby', 'jellyfin', 'magnet', 'stremio', 'local'].includes(
    String(stream.source_kind || '').toLowerCase()
  );
  webgl.setStreamCleanHint(isZeroWatermarkHub);

  // Pre-playback 1080P/2K/4K/8K Codec Capability Probe & Optimal Multi-Engine Auto Routing
  const [caps, wcCaps] = await Promise.all([
    probeCodecCapabilities(),
    ensureWebCodecsCaps(),
    state.aiStatus ? Promise.resolve() : fetchAiStatus(),
    state.player.hwDecodeMatrix?.probed ? Promise.resolve() : fetchHwDecodeMatrix(),
  ]);
  if (myLoadId !== state.player.streamLoadId || !state.player.open) return;
  const profile = inspectStreamCodecProfile(stream, proxyUrl);
  const ai = state.aiStatus || {};
  const userRoute = normalizeDecodeRouteKey(state.player.decodeRoute || 'auto');
  const isCompatTranscoded = Boolean(stream._resolvedBrowserCompat);
  const effectiveProfile = isCompatTranscoded
    ? { ...profile, isDolby: false, isHevc: false, is10bit: false, isMkvOrRemux: false, hasAudioRisk: false }
    : profile;
  const ladderRes = buildOptimalDecodeLadder({
    deviceClass: getDeviceClassForDecode(),
    codecCaps: caps,
    webCodecsCaps: wcCaps,
    streamProfile: effectiveProfile,
    hwDecodeMatrix: state.player.hwDecodeMatrix || null,
    availableEngines: {
      mpvReady: canUseEmbeddedNativeMpv(),
      mobileNativeReady: typeof window.__BIRO_NATIVE__?.playNativeVideo === 'function',
      ffmpegReady: Boolean(ai.ffmpeg_ready),
      hasHlsCompat: Boolean(stream._resolvedHlsProxyUrl && stream._resolvedHlsProxyUrl !== proxyUrl),
      webCodecsReady: Boolean(wcCaps?.available && webcodecsCanvas),
      isHls,
      hasProxyToken: Boolean(activeStreamProxyTokenPrefix),
    },
    penalties: decodeArbiter.penalties,
  });
  state.player.decodeLadder = ladderRes.ladder;

  const wantsAutoEmbeddedSr = shouldAutoUseEmbeddedNative(state.player.enhancement);
  let effectiveRoute = forcedEngine || (userRoute === 'auto' ? ladderRes.primary : userRoute);
  if (!forcedEngine && userRoute === 'auto' && wantsAutoEmbeddedSr && canUseEmbeddedNativeMpv()) {
    effectiveRoute = 'mpv_d3d11';
  }
  // Chromium/Edge <video> renders raw Dolby Vision Profile 5/7/8 as green/purple tint or black screen:
  // prefer lossless compat/embedded native mpv/remux_aac; NEVER silently downgrade HDR/10-bit to 8-bit transcode.
  const isMpvRoute = effectiveRoute === 'mpv_vulkan' || effectiveRoute === 'mpv_d3d11' || effectiveRoute === 'mpv_sw';
  if (!forcedEngine && userRoute === 'auto' && effectiveProfile.isDolby && !(isMpvRoute && canUseEmbeddedNativeMpv())) {
    if (stream._resolvedHlsProxyUrl && stream._resolvedHlsProxyUrl !== proxyUrl) {
      effectiveRoute = 'hls_compat';
    } else if (canUseEmbeddedNativeMpv()) {
      effectiveRoute = 'mpv_d3d11';
    } else if (ai.ffmpeg_ready && activeStreamProxyTokenPrefix) {
      effectiveRoute = 'remux_aac';
    }
  }
  if(nativeRecoveryBlockedForCurrentSource()&&['mpv_vulkan','mpv_d3d11','mpv_sw'].includes(effectiveRoute))effectiveRoute='browser_native';
  let forceNativeVideoEl = false;
  const loadStartAt = performance.now();
  const arbiterStreamKey = `${state.player.detail?.item?.id || ''}|ep${state.player.episodeIdx || 0}|${stream.id || stream.url || ''}`;

  const tryLaunchWebCodecsEngine = async (targetUrl, reasonLabel) => {
    if (!webcodecsCanvas || typeof VideoDecoder !== 'function') return false;
    try {
      stopWebCodecsPlayer();
      videoEl.pause();
      videoEl.removeAttribute('src');
      videoEl.style.visibility = 'hidden';
      webgl.stop();
      webglCanvas.style.opacity = '0';
      webcodecsCanvas.classList.remove('hidden');
      webcodecsActive = true;
      state.player.activeDecodeBackend = 'webcodecs_hw';
      state.player.activeDecodeReason = reasonLabel;
      state.player.isLoadingSource = false;
      syncDecodeRouteUi();
      startPrefetchStatsPolling();

      webcodecsPlayer = new WebCodecsPlayer({
        canvas: webcodecsCanvas,
        onReady: ({ width, height, duration }) => {
          if (myLoadId !== state.player.streamLoadId || !state.player.open) return;
          clearPlaybackWatchdogs();
          playerLoadingUi.ready(myLoadId);
          if (Number.isFinite(duration) && duration > 0) {
            $('#timeTotal').textContent = formatTime(duration);
          }
          const active=currentActiveSource(myLoadId);
          reportSourceHealth(stream,true,active?performance.now()-active.startedAt:performance.now()-loadStartAt);
          syncDecodeRouteUi();
          decodeArbiter.startSession({
            streamKey: arbiterStreamKey,
            ladder: ladderRes.ladder,
            activeEngine: 'webcodecs_hw',
            is4k: profile.is4k || width >= 2560,
          });
        },
        onTimeUpdate: (cur, dur) => {
          if (myLoadId !== state.player.streamLoadId || !state.player.open || state.player.isDraggingSeek) return;
          playbackSession.confirm(myLoadId, cur);
          $('#timeCurrent').textContent = formatTime(cur);
          if (Number.isFinite(dur) && dur > 0) {
            $('#timeTotal').textContent = formatTime(dur);
            const pct = Math.max(0, Math.min(100, (cur / dur) * 100));
            $('#seekPlayed').style.width = `${pct}%`;
            $('#seekThumb').style.left = `${pct}%`;
          }
          subtitleCtrl.sync(cur, false);
        },
        onStateChange: (phase) => {
          if (myLoadId !== state.player.streamLoadId || !state.player.open) return;
          syncPlayPauseIcons();
          if (phase === 'ended') handlePlaybackEnded();
        },
        onError: (err) => {
          if (myLoadId !== state.player.streamLoadId || !state.player.open) return;
          decodeArbiter.recordFailure('webcodecs_hw', 45);
          const resumeSec = getActivePlaybackTime();
          stopWebCodecsPlayer();
          const fallbackEng = ai.ffmpeg_ready && activeStreamProxyTokenPrefix ? 'remux_aac' : 'browser_native';
          showGestureToast(`✦ WebCodecs 不可用 (${err?.message || '容器受限'})，已自动切回 ${DECODE_ROUTE_LABELS[fallbackEng]}`, 2400);
          loadActiveStream(resumeSec, { manualLine: true, forcedEngine: fallbackEng }).catch(() => {});
        },
      });
      webcodecsPlayer.setVolume(videoEl.volume, videoEl.muted);
      const player = webcodecsPlayer;
      const ready = await player.load(targetUrl, {
        startSec: safeSeekSec,
        autoplay,
        playbackRate: Number(uiPrefs.playbackRate) || 1,
      });
      return Boolean(ready && player === webcodecsPlayer && myLoadId === state.player.streamLoadId);
    } catch {
      decodeArbiter.recordFailure('webcodecs_hw', 45);
      stopWebCodecsPlayer();
      return false;
    }
  };

  if (effectiveRoute === 'mpv_d3d11' || effectiveRoute === 'mpv_vulkan' || effectiveRoute === 'mpv_sw') {
    if (canUseEmbeddedNativeMpv()) {
      setPurifyScanSource(proxyUrl, isHls, stream.url, wantRaw);
      setSeekPreviewSource(proxyUrl, isHls, stream.url, wantRaw);
      const hwdecOverride = effectiveRoute === 'mpv_sw' ? 'sw' : effectiveRoute === 'mpv_vulkan' ? 'vulkan' : 'd3d11';
      if (userRoute === 'auto' && !wantsAutoEmbeddedSr) {
        showGestureToast(`✦ 最优解码分配：已启用窗内原生 GPU 引擎 (${DECODE_ROUTE_LABELS[effectiveRoute]})`, 2200);
      }
      const ok = await launchNativeGpuPlayback({
        hwdecOverride,
        startSecOverride: safeSeekSec,
        streamUrlOverride: stream._resolvedRawProxyUrl || proxyUrl,
        silent: userRoute === 'auto' && wantsAutoEmbeddedSr,
      });
      if (!currentPlayback(myLoadId)) return;
      if (ok) {
        state.player.activeStreamUrl = stream._resolvedRawProxyUrl || proxyUrl;
        state.player.activeDecodeBackend = effectiveRoute;
        state.player.activeDecodeReason = ladderRes.reason || DECODE_ROUTE_LABELS[effectiveRoute];
        syncDecodeRouteUi();
        // Read HLS ad-clean stats headers after mpv loads cleaned playlist
        if (isHls && wantVodAdsClean && String(proxyUrl).startsWith('/api/media/') && state.player.adCleanStats.removed === 0) {
          const probeUrl = proxyUrl;
          const probeKey = stream.url;
          setTimeout(() => {
            if (myLoadId !== state.player.streamLoadId || !state.player.open) return;
            fetch(probeUrl)
              .then((r) => {
                if (myLoadId !== state.player.streamLoadId || !state.player.open) return;
                const rem = Number(r.headers.get('X-Cinema-Ads-Removed') || 0);
                const sec = Number(r.headers.get('X-Cinema-Ads-Skipped-Sec') || 0);
                const cb = r.headers.get('X-Cinema-Ads-Circuit-Broken') === '1';
                recordAdCleanStats(rem, sec, cb, probeKey);
              })
              .catch(() => {});
          }, 650);
        }
        // Keep opaque #playerLoader veil active until mpv renders its first frame (startEmbeddedHudTicker hides it!)
        return;
      }
      decodeArbiter.recordFailure(effectiveRoute, 50);
    } else {
      // Never pop out an external player in browser mode — stay on built-in optimal engine!
      effectiveRoute = ladderRes.primary || (isHls ? 'hls_mse' : 'browser_native');
    }
  } else if (effectiveRoute === 'webcodecs_hw') {
    const wcSourceUrl = !isHls && ai.ffmpeg_ready && activeStreamProxyTokenPrefix
      ? buildMediaRemuxUrl(proxyUrl, safeSeekSec, state.player.selectedAudioIdx) || proxyUrl
      : proxyUrl;
    if (!isHls && wcSourceUrl) {
      setSeekPreviewSource(proxyUrl, isHls, stream.url, wantRaw);
      const ok = await tryLaunchWebCodecsEngine(
        wcSourceUrl,
        userRoute === 'auto' ? `智能分配 · ${ladderRes.reason}` : '手动 · WebCodecs 4K GPU 硬件解码'
      );
      if (myLoadId !== state.player.streamLoadId || !state.player.open) return;
      if (ok) {
        state.player.activeStreamUrl = stream._resolvedRawProxyUrl || proxyUrl;
        return;
      }
      // Initialization failed before a usable frame; continue the compatibility ladder.
      effectiveRoute = ai.ffmpeg_ready && activeStreamProxyTokenPrefix ? 'remux_aac' : 'browser_native';
    }
  }

  const mediaSourceProxyUrl =
    stream._resolvedRawProxyUrl && /^\/api\/media\/[^/?#]+/.test(stream._resolvedRawProxyUrl)
      ? stream._resolvedRawProxyUrl
      : proxyUrl;

  if (effectiveRoute === 'ffmpeg_transcode' && ai.ffmpeg_ready) {
    const transUrl = buildMediaTranscodeUrl(mediaSourceProxyUrl, safeSeekSec, isTouchMobileOrTablet() ? 1080 : 2160, state.player.selectedAudioIdx);
    if (transUrl) {
      proxyUrl = transUrl;
      playbackSession.setTimeline(myLoadId, { originSec: safeSeekSec, mode: 'transcode' });
      isHls = false;
      forceNativeVideoEl = true;
      state.player.activeDecodeBackend = 'ffmpeg_transcode';
      state.player.activeDecodeReason = userRoute === 'auto'
        ? (effectiveProfile.isDolby ? '智能分配 · 杜比视界兼容转码 (H.264 SDR + AAC)' : '智能分配 · FFmpeg 全能转码 (H.264+AAC)')
        : '手动 · FFmpeg 全能软解转码 (H.264 8bit + AAC)';
    } else {
      state.player.activeDecodeBackend = isHls ? 'hls_mse' : 'browser_native';
      state.player.activeDecodeReason = '当前直链非代理令牌，保持原生直解';
    }
  } else if (effectiveRoute === 'remux_aac' && ai.ffmpeg_ready) {
    const remuxUrl = buildMediaRemuxUrl(mediaSourceProxyUrl, safeSeekSec, state.player.selectedAudioIdx);
    if (remuxUrl) {
      if (safeSeekSec > 0) {
        try {
          // Only reuse the exact metadata reply for the requested route, start, channel, scope and epoch.
          // This never authorizes a child; the backend still verifies the full executable closure before spawn.
          const reused=preparedTrackTimeline?.url===remuxUrl && preparedTrackTimeline.scope===playbackTrackScope() &&
            preparedTrackTimeline.epoch===state.player.manualTrackSelectionEpoch;
          const meta = reused?preparedTrackTimeline.meta:await fetch(remuxUrl + (remuxUrl.includes('?') ? '&' : '?') + 'timeline_only=true', {
            cache: 'no-store', signal: generationSignal
          }).then(r => r.json());
          if (!playbackSession.current(myLoadId) || !state.player.open) return;
          if (!meta?.ok || !Number.isFinite(meta.origin_sec)) throw new Error(meta?.error || 'timeline unavailable');
          playbackSession.setTimeline(myLoadId, { originSec: meta.origin_sec, durationSec: meta.duration_sec, mode: 'remux' });
        } catch (err) {
          if (!playbackSession.current(myLoadId) || !state.player.open) return;
          const isHdrOr10bit = Boolean(effectiveProfile.isHdr || effectiveProfile.is10bit);
          if (isHdrOr10bit) {
            if (canUseEmbeddedNativeMpv()) {
              showGestureToast('✦ 正在切至原生 GPU 引擎以保留 HDR / 10位原画…', 2400);
              const ok = await launchNativeGpuPlayback({ hwdecOverride: 'auto', startSecOverride: safeSeekSec });
              if (ok) return;
            }
            showGestureToast('HDR / 10位原片不自动降级为 8位转码；已改为无损封装起播，如需兼容转换请手动选择', 3200);
            return loadActiveStream(0, { manualLine: true, forcedEngine: 'remux_aac', savedDur: safeSavedDur, autoplay });
          }
          // Do not guess a copy-remux origin. Accurate transcode seek is the
          // compatibility fallback when the preceding keyframe is unverifiable.
          return loadActiveStream(safeSeekSec, { manualLine: true, forcedEngine: 'ffmpeg_transcode', savedDur: safeSavedDur,autoplay });
        }
      } else playbackSession.setTimeline(myLoadId, { mode: 'remux' });
      proxyUrl = remuxUrl;
      isHls = false;
      forceNativeVideoEl = true;
      state.player.activeDecodeBackend = 'remux_aac';
      state.player.activeDecodeReason = userRoute === 'auto' ? '智能分配 · FFmpeg 无损视频直通 + AAC 转封装' : '手动 · FFmpeg 视频无损直通 + AAC 转封装';
    } else {
      state.player.activeDecodeBackend = isHls ? 'hls_mse' : 'browser_native';
      state.player.activeDecodeReason = '当前直链非代理令牌，保持原生直解';
    }
  } else if (effectiveRoute === 'hls_compat' && stream._resolvedHlsProxyUrl) {
    proxyUrl = stream._resolvedHlsProxyUrl;
    isHls = Boolean(stream._resolvedHlsIsM3u8);
    if (!isHls) forceNativeVideoEl = true;
    state.player.activeDecodeBackend = 'hls_compat';
    state.player.activeDecodeReason = userRoute === 'auto'
      ? (isHls ? '智能分配 · AAC HLS 硬解兼容流' : '智能分配 · 网盘转码 fMP4 兼容硬解流')
      : (isHls ? '手动 · AAC HLS 兼容硬解流' : '手动 · 网盘转码 fMP4 兼容硬解流');
  } else if (effectiveRoute === 'browser_native') {
    forceNativeVideoEl = true;
    state.player.activeDecodeBackend = 'browser_native';
    state.player.activeDecodeReason = userRoute === 'auto'
      ? (profile.is4k ? '智能分配 · 4K 系统播放' : '智能分配 · 系统播放')
      : '手动 · 系统原生 <video> 硬件直解';
  } else if (effectiveRoute === 'hls_mse') {
    state.player.activeDecodeBackend = 'hls_mse';
    state.player.activeDecodeReason = userRoute === 'auto' ? '智能分配 · Hls.js 多线程 MSE（实际解码器未知）' : '手动 · Hls.js Web Worker MSE（实际解码器未知）';
  } else {
    state.player.activeDecodeBackend = isHls ? 'hls_mse' : 'browser_native';
    state.player.activeDecodeReason = isHls ? '内置 Hls.js 硬件解码' : '内置系统播放';
  }
  syncDecodeRouteUi();

  if (isHls && !forceNativeVideoEl && !window.Hls) {
    await ensureHlsLoaded();
    if (!currentPlayback(myLoadId)) return;
  }

  const rawPreviewProxy = proxyUrl;
  let authorizedClean = null;
  if (!forceRaw && hlsCleanScope && hlsCleanScope === ownedHlsConsentScope(stream) && isHls && !forceNativeVideoEl
      && state.player.activeDecodeBackend === 'hls_mse' && canUseAuthorizedHlsTimeline()
      && (state.player.enhancement.purify?.watermark_mode || 'off') === 'off') {
    try {
      const reg = await apiPost('/api/play/register',{url:stream.url,headers:{},raw:false,authorized_media:true,clean_hls_ads:true,stream_id:stream.id,format:stream.format},{timeoutMs:10000,retries:0,signal:generationSignal});
      if (!currentPlayback(myLoadId)) return;
      if(reg?.ok && reg.is_hls && acceptedPlayerProxy(reg.proxy_url)){
        const verified = await preflightAuthorizedHlsMap(reg.proxy_url,myLoadId,generationSignal);
        if (!currentPlayback(myLoadId)) return;
        if(verified && Number.isInteger(verified.removed) && verified.removed>0 && verified.seconds>0 && playbackSession.setAdTimeline(myLoadId,verified.map)){
          authorizedClean=verified; proxyUrl=reg.proxy_url;
        }
      }
    } catch(_) {if(!currentPlayback(myLoadId))return;}
  }
  if(hlsCleanScope && !authorizedClean) {state.player.adCleanStats.rawMode=true; showGestureToast('当前清单无法确认安全剪辑及完整时间轴，保留原片',2400);}
  syncPurifyUi();
  const wmExplicitOn = (state.player.enhancement?.purify?.watermark_mode || 'off') !== 'off';
  if (!authorizedClean && (!isZeroWatermarkHub || wmExplicitOn)) {
    setPurifyScanSource(rawPreviewProxy, isHls, stream.url, true);
  }
  // Register seek thumbnail preview source immediately for ALL streams (HLS, PanSou, Emby, MP4);
  // actual thumbnail decoder stays 100% lazy until the user hovers the seek bar, so 0 startup bandwidth is spent!
  setSeekPreviewSource(rawPreviewProxy, isHls, stream.url, true);
  const attachDeferredSeekPreview = () => {
    if (myLoadId !== state.player.streamLoadId || !state.player.open) return;
    if (!state.player.previewUrl) {
      setSeekPreviewSource(rawPreviewProxy, isHls, stream.url, true);
    }
  };

  let appliedResume = false;
  let reseekedAfterResume = false;
  let resumeHlsRef = null;

  const syncResumeHud = (sec, dur) => {
    const pct = Math.max(0, Math.min(100, (sec / dur) * 100));
    $('#timeCurrent').textContent = formatTime(sec);
    $('#timeTotal').textContent = formatTime(dur);
    $('#seekPlayed').style.width = `${pct}%`;
    $('#seekThumb').style.left = `${pct}%`;
    syncPipProgressUi(sec, dur, pct);
  };

  const cleanupResumeListeners = () => {
    videoEl.removeEventListener('loadedmetadata', applyResumeIfNeeded);
    videoEl.removeEventListener('durationchange', applyResumeIfNeeded);
    videoEl.removeEventListener('canplay', applyResumeIfNeeded);
    videoEl.removeEventListener('playing', onFirstPlayingResumeGuard);
    if (resumeHlsRef && window.Hls) {
      try {
        resumeHlsRef.off(window.Hls.Events.FRAG_BUFFERED, onFragBufferedResumeGuard);
      } catch {
        // ignore
      }
      resumeHlsRef = null;
    }
    if (state.player.resumeCleanup === cleanupResumeListeners) {
      state.player.resumeCleanup = null;
    }
  };

  const localResumeSec = playbackSession.toLocalTime(safeSeekSec);
  const recoverResumeSnapBack = () => {
    if (reseekedAfterResume || localResumeSec <= 0.05) return false;
    const dur = videoEl.duration;
    if (!Number.isFinite(dur) || dur <= localResumeSec) return false;
    if ((videoEl.currentTime || 0) + 0.15 < localResumeSec) {
      reseekedAfterResume = true;
      try {
        videoEl.currentTime = localResumeSec;
        webgl.pendingVideoFrame = true;
        webgl.dirty = true;
      } catch {
        // ignore
      }
      syncResumeHud(safeSeekSec, playbackSession.fromLocalDuration(dur));
      return true;
    }
    return false;
  };

  const onFragBufferedResumeGuard = () => {
    if (myLoadId !== state.player.streamLoadId || !state.player.open) {
      cleanupResumeListeners();
      return;
    }
    if (!appliedResume) return;
    if (recoverResumeSnapBack()) {
      cleanupResumeListeners();
    }
  };

  const onFirstPlayingResumeGuard = () => {
    if (myLoadId !== state.player.streamLoadId || !state.player.open) {
      cleanupResumeListeners();
      return;
    }
    if (!appliedResume) {
      applyResumeIfNeeded();
    }
    if (!recoverResumeSnapBack() && (videoEl.currentTime || 0) >= localResumeSec - 0.15) {
      state.player.pendingResumeSec = 0;
    }
    cleanupResumeListeners();
  };

  const applyResumeIfNeeded = () => {
    if (appliedResume || myLoadId !== state.player.streamLoadId || !state.player.open) return;
    if (localResumeSec <= 0.05) {
      appliedResume = true;
      state.player.pendingResumeSec = 0;
      cleanupResumeListeners();
      return;
    }
    const dur = videoEl.duration;
    if (!Number.isFinite(dur) || dur <= 0) return;
    appliedResume = true;
    if (localResumeSec < dur) {
      if (Math.abs((videoEl.currentTime || 0) - localResumeSec) > 0.15) {
        try {
          videoEl.currentTime = localResumeSec;
        } catch {
          // ignore
        }
      }
      syncResumeHud(safeSeekSec, playbackSession.fromLocalDuration(dur));
      if (showResumeToast) {
        showGestureToast(`已自动续播至 ${formatTime(safeSeekSec)}`, 1800);
      }
      videoEl.removeEventListener('loadedmetadata', applyResumeIfNeeded);
      videoEl.removeEventListener('durationchange', applyResumeIfNeeded);
      videoEl.removeEventListener('canplay', applyResumeIfNeeded);
    } else {
      state.player.pendingResumeSec = 0;
      cleanupResumeListeners();
    }
  };

  if (localResumeSec > 0.05) {
    state.player.resumeCleanup = cleanupResumeListeners;
    videoEl.addEventListener('loadedmetadata', applyResumeIfNeeded);
    videoEl.addEventListener('durationchange', applyResumeIfNeeded);
    videoEl.addEventListener('canplay', applyResumeIfNeeded);
    videoEl.addEventListener('playing', onFirstPlayingResumeGuard);
  }

  // Automatic Silent-Audio (EAC3/DDP/DTS MKV) Detection & Zero-Button Fallback Guard:
  // Desktop -> auto-handoff to native GPU mpv; Mobile/Web -> auto-swap to browser-safe AAC HLS!
  const scheduleAudioCompatGuard = () => {
    if (isHls || stream._audioGuardCheckedFor === proxyUrl) return;
    if (!stream._resolvedNeedsNativeAudio && stream.source_kind !== 'pansou' && stream.source_kind !== 'magnet') return;
    setTimeout(async () => {
      if (myLoadId !== state.player.streamLoadId || !state.player.open || videoEl.paused) return;
      if ((videoEl.currentTime || 0) < 1.0) return;
      stream._audioGuardCheckedFor = proxyUrl;
      const decodedAudio = typeof videoEl.webkitAudioDecodedByteCount === 'number' ? videoEl.webkitAudioDecodedByteCount : -1;
      const silentTrack =
        (decodedAudio === 0 && !videoEl.muted && videoEl.volume > 0.01) ||
        (stream._resolvedNeedsNativeAudio && Array.isArray(videoEl.audioTracks) && videoEl.audioTracks.length === 0);
      if (!silentTrack && !stream._resolvedNeedsNativeAudio) return;
      if (silentTrack) {
        if (canUseEmbeddedNativeMpv()) {
          showGestureToast('✦ 检测到杜比/多声道原盘无声，已自动切至窗内原生 GPU 引擎 (mpv)', 2800);
          await launchNativeGpuPlayback();
          return;
        }
        if (ai.ffmpeg_ready && buildMediaRemuxUrl(proxyUrl)) {
          showGestureToast('✦ 检测到杜比/多声道原盘无声，已自动切换无损视频 + AAC 音轨', 2400);
          await loadActiveStream(getActivePlaybackTime(), { manualLine: true, forcedEngine: 'remux_aac' });
          return;
        }
        if (stream._resolvedHlsProxyUrl && stream._resolvedHlsProxyUrl !== proxyUrl) {
          stream._resolvedProxyUrl = stream._resolvedHlsProxyUrl;
          stream._resolvedIsHls = Boolean(stream._resolvedHlsIsM3u8);
          stream._resolvedBrowserCompat = true;
          stream._resolvedNeedsNativeAudio = false;
          showGestureToast('✦ 检测到原盘音轨不兼容，已自动切换 AAC 有声流', 2400);
          await loadActiveStream(getActivePlaybackTime(), { manualLine: true });
          return;
        }
        showToast(
          isWindowsDesktop()
            ? '当前原盘音轨为杜比/DTS，建议点击右上角「原生 GPU 引擎 (mpv)」有声播放'
            : '当前原盘音轨浏览器暂不支持，建议切换其他线路',
          4200
        );
      }
    }, 1800);
  };

  // Automatic Decode Reliability & Black-Frame Watchdog
  const escalateDecodeFallback = async (reasonLabel) => {
    if(currentPurifyCompatLease())return false;
    if (myLoadId !== state.player.streamLoadId || !state.player.open) return false;
    const curBackend = state.player.activeDecodeBackend;
    const isHdrOr10bit = Boolean(effectiveProfile.isHdr || effectiveProfile.is10bit);
    if (canUseEmbeddedNativeMpv()) {
      showGestureToast(`✦ ${reasonLabel}，已自动切换至窗内原生硬解引擎（保留原画质与位深）`, 2600);
      return await launchNativeGpuPlayback({ hwdecOverride: 'auto' });
    }
    if (curBackend !== 'remux_aac' && curBackend !== 'ffmpeg_transcode' && !effectiveProfile.isDolby && ai.ffmpeg_ready && buildMediaRemuxUrl(mediaSourceProxyUrl)) {
      showGestureToast(`✦ ${reasonLabel}，已自动切换至 FFmpeg 无损封装兼容（不改变视频画质）`, 2400);
      await loadActiveStream(getActivePlaybackTime(), { manualLine: true, forcedEngine: 'remux_aac' });
      return true;
    }
    if (!isHdrOr10bit && curBackend !== 'hls_compat' && stream._resolvedHlsProxyUrl && stream._resolvedHlsProxyUrl !== proxyUrl) {
      stream._resolvedProxyUrl = stream._resolvedHlsProxyUrl;
      stream._resolvedIsHls = Boolean(stream._resolvedHlsIsM3u8);
      stream._resolvedBrowserCompat = true;
      showGestureToast(`✦ ${reasonLabel}，已自动降级至兼容硬解流`, 2400);
      await loadActiveStream(getActivePlaybackTime(), { manualLine: true });
      return true;
    }
    if (!isHdrOr10bit && curBackend !== 'ffmpeg_transcode' && ai.ffmpeg_ready && buildMediaTranscodeUrl(mediaSourceProxyUrl)) {
      showGestureToast(`✦ ${reasonLabel}，已自动启用 FFmpeg 兼容转码`, 2600);
      await loadActiveStream(getActivePlaybackTime(), { manualLine: true, forcedEngine: 'ffmpeg_transcode' });
      return true;
    }
    if (isHdrOr10bit) {
      showGestureToast(`✦ ${reasonLabel}；HDR / 10位原片不自动降级为 8位转码，如需兼容转换请在「解码与引擎」手动选择`, 3400);
    }
    return false;
  };

  const startPlay = () => {
    if (myLoadId !== state.player.streamLoadId || !state.player.open) return;
    state.player.isLoadingSource = false;
    syncEnhancementUi();
    if (Number.isFinite(Number(uiPrefs.playbackRate))) {
      videoEl.playbackRate = Number(uiPrefs.playbackRate);
    }
    applyResumeIfNeeded();
    waitForBrowserFrame(myLoadId);
    if (!autoplay) { videoEl.pause(); return; }
    videoEl
      .play()
      .then(() => {
        if (!playbackSession.current(myLoadId) || !state.player.open) return;
        waitForBrowserFrame(myLoadId);
        window.__BIRO_NATIVE__?.updatePipState?.(true, videoEl?.videoWidth || 16, videoEl?.videoHeight || 9);
        scheduleAudioCompatGuard();
        attachDeferredSeekPreview();
        syncDecodeRouteUi();
        syncEnhancementUi();
        startPrefetchStatsPolling();
        decodeArbiter.startSession({
          streamKey: arbiterStreamKey,
          ladder: ladderRes.ladder,
          activeEngine: state.player.activeDecodeBackend,
          is4k: profile.is4k || (Number(videoEl?.videoWidth) || 0) >= 2560,
        });
        setTimeout(async () => {
          if (myLoadId !== state.player.streamLoadId || !state.player.open || videoEl.paused) return;
          if (isAirPlayWirelessActive()) return;
          if (videoEl.videoWidth === 0 && videoEl.readyState >= 2) {
            await escalateDecodeFallback('检测到黑屏/编码不兼容');
          } else {
            syncDecodeRouteUi();
          }
        }, 3500);
      })
      .catch((err) => {
        if (!currentPlayback(myLoadId)) return;
        syncPlayPauseIcons();
        if (err?.name === 'NotAllowedError') finishFailedPlayback(myLoadId, 'autoplay_blocked');
      });
  };

  state.player.activeStreamUrl = proxyUrl;
  state.player._airplayResolvedFor = null;
  if (videoEl) {
    videoEl.setAttribute('x-webkit-airplay', 'allow');
    videoEl.disableRemotePlayback = false;
  }
  // If AirPlay wireless routing is already active when starting/switching a stream, NEVER mount Hls.js MSE
  // or a 127.0.0.1 loopback proxy onto <video>; resolve a TV-reachable URL directly!
  let effectiveMediaSrc = proxyUrl;
  if (isAirPlayWirelessActive()) {
    forceNativeVideoEl = true;
    webgl.setZeroCopyBypass(true);
    if (webglCanvas) webglCanvas.style.opacity = '0';
    const apRes = await resolveAirPlayReachableUrl(proxyUrl, {
      title: state.player.detail?.item?.title || '',
      mediaId: state.player.detail?.item?.id || '',
      useProxy: Boolean(state.player._castPreferProxy),
    });
    if (!currentPlayback(myLoadId)) return;
    if (apRes.ok && apRes.url) {
      effectiveMediaSrc = apRes.url;
      state.player._airplayResolvedFor = proxyUrl;
      state.player._airplayUrl = apRes.url;
      state.player._airplayProxied = Boolean(apRes.proxied);
      state.player._airplayReason = apRes.reason || '';
      state.player.activeDecodeBackend = 'browser_native';
      state.player.activeDecodeReason = apRes.proxied ? 'AirPlay · 局域网代理流' : 'AirPlay · 公网直连原流';
      syncDecodeRouteUi();
    }
  }
  const useHlsEngine = isHls && !forceNativeVideoEl && window.Hls && window.Hls.isSupported();
  const isLazyHubStream = String(stream.url || '').startsWith('biro-hub://');
  const isDirectPremium = isZeroWatermarkHub && !isLazyHubStream;
  armPlaybackStartupWatchdog(myLoadId, isLazyHubStream, isDirectPremium);
  if (useHlsEngine) {
    const budgetLimited = isTouchMobileOrTablet() || getPlatformRuntime().reduceBackgroundWork;
    const hls = new window.Hls({
      enableWorker: true,
      capLevelToPlayerSize: true,
      capLevelOnFPSDrop: true,
      lowLatencyMode: false,
      startFragPrefetch: true,
      startPosition: localResumeSec > 0.05 ? localResumeSec : -1,
      maxBufferLength: budgetLimited ? 15 : 30,
      maxMaxBufferLength: budgetLimited ? 30 : 60,
      maxBufferSize: budgetLimited ? 24_000_000 : 48_000_000,
      backBufferLength: budgetLimited ? 10 : 20,
      manifestLoadingTimeOut: 7500,
      manifestLoadingMaxRetry: 1,
      levelLoadingTimeOut: 8500,
      levelLoadingMaxRetry: 1,
      fragLoadingTimeOut: 11000,
      fragLoadingMaxRetry: 2,
      fragLoadingRetryDelay: 350,
    });
    state.player.hls = hls;
    state.player.isLoadingSource = false;
    let receivedCleanManifest=false, receivedCleanLevel=false, sawParsed=false, refusedClean=false, startedVerified=false;
    let verificationDeadline=null;
    const returnToRaw = () => {
      if(refusedClean || !currentPlayback(myLoadId) || state.player.hls!==hls)return;
      refusedClean=true;clearTimeout(verificationDeadline);
      const resume=getActivePlaybackTime();
      state.player.enhancement.purify.clean_hls_ads=false;state.player.adCleanStats.rawMode=true;syncPurifyUi();
      showGestureToast('HLS 时间轴未通过验证，恢复原片',2400);
      try{hls.stopLoad();hls.destroy();}catch{}
      return loadActiveStream(resume,{manualLine:true,forceRaw:true,savedDur:authorizedClean?.map.original||safeSavedDur,forcedEngine:'hls_mse',autoplay}).catch(()=>{});
    };
    const startVerified = () => {
      if(!currentPlayback(myLoadId)||refusedClean||!sawParsed||startedVerified)return;
      if(authorizedClean && (!receivedCleanManifest || !receivedCleanLevel))return;
      startedVerified=true;clearTimeout(verificationDeadline);
      if(authorizedClean){state.player.enhancement.purify.clean_hls_ads=true;state.player.adCleanStats.rawMode=false;recordAdCleanStats(authorizedClean.removed,authorizedClean.seconds,false,stream.url);syncPurifyUi();}
      startPlay();
    };
    const inspectCleanHeaders=(event,data)=>{
      if(!authorizedClean||!currentPlayback(myLoadId)||state.player.hls!==hls)return;
      const xhr=data?.networkDetails;
      const header=name=>typeof xhr?.getResponseHeader==='function'?xhr.getResponseHeader(name):xhr?.headers?.get?.(name);
      const responseToken=exactHlsToken(xhr?.responseURL||xhr?.url||'');
      const map=readAuthorizedHlsTimeMap(header('X-Cinema-Timeline-V1'),{
        expectedGeneration:myLoadId,responseGeneration:state.player.streamLoadId,expectedToken:authorizedClean.token,responseToken,consent:true,engine:'hlsjs'});
      // hls.js default native XMLHttpRequest exposes the exact decoded body.
      // A different loader that cannot attest the actual body is not editing-safe.
      let actualText=null;
      try{if(typeof xhr?.responseText==='string')actualText=xhr.responseText;}catch{}
      if(header('X-Cinema-HLS-Safety')!=='edited'||hlsMapIdentity(map)!==hlsMapIdentity(authorizedClean.map)||
          header('X-Cinema-HLS-Plan-Identity')!==authorizedClean.manifestIdentity||
          actualText!==authorizedClean.manifestText)return returnToRaw();
      if(event===window.Hls.Events.MANIFEST_LOADED)receivedCleanManifest=true;
      if(event===window.Hls.Events.LEVEL_LOADED)receivedCleanLevel=true;
      startVerified();
    };
    hls.on(window.Hls.Events.MANIFEST_LOADED,inspectCleanHeaders);
    hls.on(window.Hls.Events.LEVEL_LOADED,inspectCleanHeaders);
    if(authorizedClean) {
      let seekTimer=null,seekFrame=null,seekSerial=0;
      const cancelSeekProof=()=>{clearTimeout(seekTimer);seekTimer=null;if(seekFrame!=null&&videoEl.cancelVideoFrameCallback)videoEl.cancelVideoFrameCallback(seekFrame);seekFrame=null};
      generationSignal.addEventListener('abort',cancelSeekProof,{once:true});
      videoEl.addEventListener('seeking',()=>{
        if(!currentPlayback(myLoadId)||refusedClean)return;
        cancelSeekProof();const serial=++seekSerial,target=videoEl.currentTime;
        const prove=(_,metadata)=>{if(!currentPlayback(myLoadId)||serial!==seekSerial)return;
          if(videoEl.readyState>=2&&!videoEl.seeking&&Math.abs(Number(metadata?.mediaTime??videoEl.currentTime)-target)<1.5){cancelSeekProof();return;}
          if(videoEl.requestVideoFrameCallback)seekFrame=videoEl.requestVideoFrameCallback(prove);
        };
        if(videoEl.requestVideoFrameCallback)seekFrame=videoEl.requestVideoFrameCallback(prove);
        seekTimer=setTimeout(()=>{if(serial===seekSerial&&currentPlayback(myLoadId)){cancelSeekProof();returnToRaw();}},8000);
      },{signal:generationSignal});
    }
    if(authorizedClean)verificationDeadline=setTimeout(()=>{if(!startedVerified)returnToRaw();},8000);
    if (safeSeekSec > 3) {
      resumeHlsRef = hls;
      hls.on(window.Hls.Events.FRAG_BUFFERED, onFragBufferedResumeGuard);
    }
    hls.on(window.Hls.Events.MANIFEST_PARSED,()=>{sawParsed=true;startVerified();});
    hls.loadSource(proxyUrl);
    hls.attachMedia(videoEl);
    let hlsMediaRecoveries = 0;
    let hlsNetRecoveries = 0;
    hls.on(window.Hls.Events.ERROR, (_, errData) => {
      if (!errData?.fatal || myLoadId !== state.player.streamLoadId) return;
      if(authorizedClean && !refusedClean){returnToRaw();return;}
      if (errData.type === window.Hls.ErrorTypes.MEDIA_ERROR && hlsMediaRecoveries < 2) {
        hlsMediaRecoveries += 1;
        try {
          if (hlsMediaRecoveries === 2) hls.swapAudioCodec();
          hls.recoverMediaError();
          return;
        } catch {
          // fall through to failover
        }
      }
      const httpStatus = Number(errData?.response?.code || errData?.networkDetails?.status || 0);
      const permanentHttpError = httpStatus === 403 || httpStatus === 404 || httpStatus === 410;
      if (errData.type === window.Hls.ErrorTypes.NETWORK_ERROR && !permanentHttpError && hlsNetRecoveries < 1) {
        hlsNetRecoveries += 1;
        try {
          hls.startLoad();
          return;
        } catch {
          // fall through to failover
        }
      }
      tryFailoverStream(stream,errData.type===window.Hls.ErrorTypes.MEDIA_ERROR?'decode':'network');
    });
  } else {
    videoEl.src = effectiveMediaSrc;
    state.player.isLoadingSource = false;
    const onNativeErr = async () => {
      if (myLoadId !== state.player.streamLoadId || !state.player.open) return;
      if (isAirPlayWirelessActive()) {
        const now = Date.now();
        if (now - (state.player._airplayLastFailAt || 0) < 20000) {
          state.player._airplayFailCount = (state.player._airplayFailCount || 0) + 1;
        } else {
          state.player._airplayFailCount = 1;
        }
        state.player._airplayLastFailAt = now;
        clearPlaybackWatchdogs();
        playerLoadingUi.ready(myLoadId);
        // Auto-try LAN proxy ONCE if direct public URL failed on TV; afterwards trip circuit breaker to protect TV!
        if (!state.player._airplayProxied && state.player._airplayFailCount === 1) {
          state.player._castPreferProxy = true;
          showGestureToast('电视直连失败，正在切换局域网代理中转重试…', 2600);
          await switchVideoToAirPlaySource({ useProxy: true, fromUserAction: false });
          return;
        }
        showToast('AirPlay 投屏拉流失败，已暂停自动重试；请检查网络或使用系统屏幕镜像', 4200);
        return;
      }
      const code = videoEl.error?.code;
      // Refresh expired signed cloud URL once before giving up on a cloud line
      if (
        String(stream.url || '').startsWith('biro-hub://pansou') &&
        !stream._retriedFreshResolve
      ) {
        stream._retriedFreshResolve = true;
        stream._resolvedCacheKey = '';
        stream._resolvedProxyUrl = null;
        showGestureToast('✦ 网盘签名直链已过期或中断，正在刷新直链重试…', 2000);
        await loadActiveStream(getActivePlaybackTime(), { manualLine: true });
        return;
      }
      if (code === 2 || code === 3 || code === 4) {
        const handled = await escalateDecodeFallback('浏览器硬解/容器不兼容');
        if (handled) return;
      }
      tryFailoverStream(stream,code===2?'network':'decode');
    };
    videoEl.addEventListener('error', onNativeErr, { once: true, signal: generationSignal });
    videoEl.addEventListener('loadedmetadata', startPlay, { once: true, signal: generationSignal });
    videoEl.load();
    // A paused native media load can present exactly one frame BEFORE loadedmetadata.
    // Arm immediately after load() clears the old resource, while retaining the real-frame route gate.
    if(!autoplay)waitForBrowserFrame(myLoadId);
  }
}

async function tryFailoverStream(failedStreamOverride = null, failureCode = 'network') {
  if(currentPurifyCompatLease()){refreshPurifyCompatStatus('兼容原片未确认，不自动改线；可恢复原生');return false;}
  if (!state.player.open) return;
  const resumeSec = getActivePlaybackTime();
  if (!playbackSession.claimRecovery(state.player.streamLoadId)) return;
  const streams = getActiveEpisodeStreams();
  const currentGeneration=state.player.streamLoadId;
  const curStream=failedStreamOverride||currentActiveSource(currentGeneration)?.stream||streams[state.player.streamIdx]||streams[0];
  reportCurrentPlaybackFailure(currentGeneration,failureCode,curStream);
  if (!state.player.failedStreamKeys) state.player.failedStreamKeys = new Set();
  const prevKey = curStream ? getCanonicalStreamKey(curStream) : '';
  if (prevKey && !state.player.failedStreamKeys.has(prevKey)) {
    state.player.failedStreamKeys.add(prevKey);
    state.player.lastFailedLineKey=prevKey;
  }
  const maxFailovers = Math.min(streams.length, 6);
  const tryHistoryDeepRescue = async () => {
    const det = state.player.detail;
    const item = det?.item;
    if (!item || det._deepEnriched || isAiShortId(item.id) || isAiShortItem(item)) return false;
    const lookupTitle = item.title || state.player.pendingPlaybackTarget?.title || '';
    const lookupId = /^(pansou|magnet|hub|emby):/i.test(String(item.id || ''))
      ? (item.matchedCardId || item.id || '')
      : (item.id || '');
    if (!lookupTitle && !lookupId) return false;
    showGestureToast('历史线路已失效，正在自动重新匹配高清源…', 2000);
    const rescued = await runInPlayerDeepEnrich({
      kind: item.kind || 'movie',
      id: lookupId,
      title: lookupTitle,
      loadId: currentGeneration,
    });
    if (!state.player.open || !rescued) return false;
    const freshEps = rescued.episodes || [];
    const targetEpIdx = freshEps.length
      ? Math.max(0, Math.min(state.player.episodeIdx || 0, freshEps.length - 1))
      : 0;
    state.player.detail = rescued;
    state.player.episodeIdx = targetEpIdx;
    state.player.streamIdx = 0;
    state.player.failoverTried = 0;
    state.player.failedStreamKeys?.clear();
    populateQualityMenu();
    populateEpisodesMenu();
    updatePlayerHeader();
    const freshStreams = getActiveEpisodeStreams();
    if (!freshStreams.length) return false;
    await loadActiveStream(resumeSec, { manualLine: false });
    return true;
  };
  if (state.player.failoverTried + 1 >= maxFailovers) {
    if (await tryHistoryDeepRescue()) return;
    finishFailedPlayback(state.player.streamLoadId, failureCode==='register_unavailable'?'network':failureCode);
    return;
  }
  state.player.failoverTried += 1;
  const nextStreams = getActiveEpisodeStreams();
  const isLazyHub = (s) => String(s?.url || '').startsWith('biro-hub://');

  // If a lazy Hub/Magnet line failed, jump straight to the fastest direct-play VOD/Emby line (with parallel racing!)
  // instead of wasting 15s trying 3 more broken magnets in a row!
  let nextIdx = -1;
  if (isLazyHub(curStream) || state.player.failoverTried >= 2) {
    nextIdx = nextStreams.findIndex(
      (s) => !state.player.failedStreamKeys.has(getCanonicalStreamKey(s)) && !isLazyHub(s)
    );
  }
  if (nextIdx < 0) {
    nextIdx = nextStreams.findIndex((s) => !state.player.failedStreamKeys.has(getCanonicalStreamKey(s)));
  }
  if (nextIdx < 0) {
    if (await tryHistoryDeepRescue()) return;
    finishFailedPlayback(state.player.streamLoadId, failureCode==='register_unavailable'?'network':failureCode);
    return;
  }
  state.player.streamIdx = nextIdx;
  populateQualityMenu();
  updatePlayerHeader();
  const nextStream = nextStreams[nextIdx];
  showGestureToast(`正在尝试备用线路：${nextStream.label}`, 1600);
  // Allow fastest-start parallel racer whenever jumping onto direct VOD lines!
  await loadActiveStream(resumeSec, { manualLine: isLazyHub(nextStream) });
}

let progressWriteQueue = Promise.resolve();
let progressSession = null;
function episodeProgressKey(detail = state.player.detail, idx = state.player.episodeIdx || 0) {
  const item = detail?.item;
  if (!item?.id) return null;
  const ep = detail.episodes?.[idx];
  return { media_id: String(item.id), episode_id: ep?.id != null ? String(ep.id) : 'index:' + idx, episode_index: idx };
}
function beginEpisodeProgress(force = false) {
  const identity = episodeProgressKey();
  if (!identity) return null;
  if (!force && progressSession?.identity.media_id === identity.media_id && progressSession.identity.episode_id === identity.episode_id) return progressSession;
  progressSession = { identity, session_id: globalThis.crypto?.randomUUID?.() || ('biro-' + Date.now() + '-' + Math.random().toString(36).slice(2)), next_seq: 1, pending: null };
  return progressSession;
}
async function deleteEpisodeProgressForMedia(mediaId) {
  if (!mediaId) return;
  if (progressSession?.identity.media_id === String(mediaId)) progressSession.suppressed = true;
  const local = loadLocalJson(EP_PROGRESS_STORAGE_KEY, {});
  if (local && typeof local === 'object') {
    delete local[mediaId];
    saveLocalJson(EP_PROGRESS_STORAGE_KEY, local);
  }
  if (window.__BIRO_STATIC_WEB__) return;
  await progressWriteQueue.catch(() => {});
  const response = await apiGet('/api/episode-progress?' + new URLSearchParams({ media_id: String(mediaId) }).toString());
  if (!response?.ok) throw new Error('无法读取逐集记录');
  for (const row of response.items || []) {
    if (row.deleted) continue;
    const id = globalThis.crypto?.randomUUID?.() || ('delete-' + Date.now() + '-' + Math.random().toString(36).slice(2));
    const result = await apiPost('/api/episode-progress', { media_id: row.media_id, episode_id: row.episode_id,
      episode_index: row.episode_index, position_ms: 0, duration_ms: row.duration_ms || 0, session_id: id,
      event_seq:1, deleted:true, completed:false, timeline_revision:'source-v1' });
    if (!result?.ok) throw new Error(result?.error || '删除未确认');
  }
}
async function readEpisodeResume(detail, idx, fallback) {
  const identity = episodeProgressKey(detail, idx);
  if(identity&&stableEpisodeId(detail,idx)!=null){
    fallback=getStableLocalEpisodeProgress(identity.media_id,identity.episode_id)||legacyEpisodeResume(detail,idx);
  }
  if (!identity || window.__BIRO_STATIC_WEB__) return fallback;
  try {
    const p = new URLSearchParams({ media_id: identity.media_id, episode_id: identity.episode_id });
    const res = await apiGet('/api/episode-progress?' + p.toString());
    if (!res?.ok || !res.progress) return fallback;
    if (res.progress.deleted || res.progress.completed) return { pos: 0, dur: Number(res.progress.duration_ms || 0) / 1000 };
    return { pos: Number(res.progress.position_ms || 0) / 1000, dur: Number(res.progress.duration_ms || 0) / 1000,
      trackResume: readSavedTrackChoice(res.progress, identity) };
  } catch { return fallback; }
}
function queueEpisodeProgress(pos, dur, completed = false) {
  if (!state.settings.rememberProgress || window.__BIRO_STATIC_WEB__ || !Number.isFinite(pos)) return Promise.resolve();
  const session = beginEpisodeProgress();
  if (!session || session.suppressed || (session.completed && !completed)) return Promise.resolve();
  if (completed) session.completed = true;
  const positionMs = Math.max(0, Math.floor(pos * 1000));
  const durationMs = Number.isFinite(dur) && dur > 0 ? Math.max(positionMs, Math.floor(dur * 1000)) : 0;
  const safeTrack = v => v == null || String(v).includes('://') ? null : String(v).slice(0,256);
  // Capture the exact active line before queuing. Persist only a cryptographic binding, never the raw URL/key.
  const hasActiveFrame = state.player._browserFirstFrameGeneration === state.player.streamLoadId ||
    ((isEmbeddedNativeActive() || isWebCodecsActive()) && playbackSession.phase === 'playing');
  const scope=playbackTrackScope();
  const intent=state.player.persistedTrackIntent?.scope===scope ? {...state.player.persistedTrackIntent}:null;
  const sourceKey = hasActiveFrame ? currentActiveSource()?.key : null;
  // Unready decoder must not regress confirmed same-source record to source-v1.
  if(!sourceKey && !intent?.revision)return Promise.resolve();
  const sourceRevision = sourceKey ? sourceTrackBinding(sourceKey) : Promise.resolve(intent.revision);
  const snapshot = { ...session.identity, session_id: session.session_id, position_ms: positionMs, duration_ms: durationMs,
    completed, selected_audio_track: safeTrack(mpvRemote.isActive() ? mpvRemote.activeAid : audioTrackCtrl.getState()?.activeAudioId),
    selected_subtitle_track: safeTrack(mpvRemote.isActive() ? mpvRemote.activeSid : subtitleCtrl.getState()?.activeTrackId),
    timeline_revision: 'source-v1' };
  progressWriteQueue = progressWriteQueue.catch(() => {}).then(async () => {
    snapshot.timeline_revision = await sourceRevision;
    if(intent && /^source-v2:[0-9a-f]{64}$/.test(snapshot.timeline_revision)
        && (intent.revision===snapshot.timeline_revision || intent.revision===null && !!sourceKey)){
      // DB records preference, not an optimistic claim that the current decoder selected it.
      snapshot.selected_audio_track=intent.audio;
      snapshot.selected_subtitle_track=intent.subtitle;
    }
    // Serialize retries and writes. A first event must arrive before later
    // events; retry the same pending event rather than skipping its sequence.
    const tryPending = async () => {
      if (!session.pending) return true;
      try {
        const res = await apiPost('/api/episode-progress', session.pending);
        if (res?.ok) { session.next_seq++; session.pending = null; return true; }
        const p = new URLSearchParams({ media_id: session.identity.media_id, episode_id: session.identity.episode_id });
        const observed = await apiGet('/api/episode-progress?' + p.toString());
        if (observed?.progress?.session_id === session.session_id && observed.progress.event_seq >= session.pending.event_seq) {
          session.next_seq = observed.progress.event_seq + 1; session.pending = null; return true;
        }
      } catch {}
      return false;
    };
    if (!(await tryPending())) return;
    session.pending = { ...snapshot, event_seq: session.next_seq };
    await tryPending();
  });
  return progressWriteQueue;
}

async function persistConfirmedNearZero(item,pos,dur,{flush=false}={}){
  if(!state.settings.rememberProgress||!item?.id||!Number.isFinite(pos)||pos<0)return;
  const epIdx=state.player.episodeIdx||0,ep=state.player.detail?.episodes?.[epIdx];
  const stableId=stableEpisodeId(state.player.detail,epIdx);
  const legacyMatch=stableId&&Boolean(legacyEpisodeResume(state.player.detail,epIdx));
  saveEpisodeProgress(item.id,epIdx,pos,dur,stableId);
  const existing=state.continueWatching.find(c=>c.id===item.id);
  if(existing&&(stableId?String(existing.episodeId||'')===stableId||legacyMatch:Number(existing.episodeIdx||0)===epIdx)){
    if(stableId)existing.episodeId=stableId;
    existing.positionSec=Math.floor(pos);existing.pct=0;existing.updatedAt=Date.now();
    if(Number.isFinite(dur)&&dur>0)existing.durationSec=Math.floor(dur);
    saveLocalJson('cinema_cw_v2',state.continueWatching);
    await schedulePersistUserState(flush);
  }
  await queueEpisodeProgress(pos,dur);
}
async function persistPlaybackProgress({ flush = false, cardPendingProgress = null } = {}) {
  if (!state.player.open || !state.player.detail) return;
  const item = state.player.detail.item;
  const actualPos = getActivePlaybackTime();
  const pendingCard=cardPendingProgress||ownedCardRuntime?.capturePendingProgress();
  const originalPendingPos=ownedCardRuntime?.consumePendingProgress(pendingCard,actualPos);
  const pos=Number.isFinite(originalPendingPos)?originalPendingPos:actualPos;
  const dur = getActivePlaybackDuration();
  if (!Number.isFinite(pos)) return;
  if (state.player.pendingResumeSec > 3 && pos < 3) return;
  if (pos < 2) {
    if(playbackSession.phase==='playing'&&!state.player.isLoadingSource)
      await persistConfirmedNearZero(item,pos,dur,{flush});
    return;
  }
  if (state.player.pendingResumeSec > 0 && pos >= 3) {
    state.player.pendingResumeSec = 0;
  }

  const epIdx = state.player.episodeIdx || 0;
  const ep = state.player.detail.episodes?.[epIdx];
  const epLabel = ep ? episodeDisplayLabel(ep) : (item.episodeLabel || '');
  const activeStream = getActiveEpisodeStreams()[state.player.streamIdx] || null;
  const v2Write = queueEpisodeProgress(pos, dur);
  saveEpisodeProgress(item.id, epIdx, pos, dur, ep?.id ?? null);
  const persistPromise = recordLocalContinueWatching(item, pos, dur, epIdx, epLabel, activeStream, { flush });
  if (state.settings.rememberProgress) {
    try {
      await apiPost('/api/progress', {
        media_id: item.id,
        position_ms: Math.floor(pos * 1000),
        duration_ms: Math.floor((Number.isFinite(dur) ? dur : 600) * 1000),
      });
    } catch {
      // non-fatal
    }
  }
  if (flush) {
    await Promise.allSettled([persistPromise, v2Write]);
  }
}

async function checkOneShotHint() {
  if (!state.player.open || !state.player.detail || state.player.enhancement.super_res !== 'off') return;
  const item = state.player.detail.item;
  const kindMap = { movie: 'movie', series: 'series', anime: 'anime', variety: 'variety' };
  try {
    const res = await apiPost('/api/player/hint', {
      kind: kindMap[item.kind] || 'movie',
      specs: getConfirmedMediaSpecs(),
      enhancement: state.player.enhancement,
    });
    if (res.ok && res.hint) {
      state.player.currentHint = res.hint;
      $('#hintMsg').textContent = res.hint.title;
      $('#hintApplyBtn').textContent = res.hint.action_label || '开启';
      $('#oneshotHint').classList.remove('hidden');
      setTimeout(() => $('#oneshotHint')?.classList.add('hidden'), 10000);
    }
  } catch {
    // non-fatal
  }
}

// ==================== Flagship Free-Resize Document Picture-in-Picture & Cinema Stage Cover ====================

function populatePipStageCover() {
  const detail = state.player.detail;
  const item = detail?.item;
  const ep = detail?.episodes?.[state.player.episodeIdx];
  const titleText = ep ? `${item?.title || '正在播放'} · ${ep.title || episodeDisplayLabel(ep)}` : item?.title || '正在播放';
  const posterUrl = imgProxy(item?.poster_url || item?.backdrop_url || '', { w: 640 });
  const bgUrl = imgProxy(item?.backdrop_url || item?.poster_url || '', { w: 960 });

  const bgEl = $('#pipCoverBg');
  if (bgEl) bgEl.style.backgroundImage = bgUrl ? `url("${bgUrl.replace(/"/g, '%22')}")` : '';
  const posterEl = $('#pipCoverPoster');
  if (posterEl) {
    posterEl.innerHTML = posterUrl ? `<img src="${esc(posterUrl)}" alt="${esc(titleText)}" />` : '';
  }
  const titleEl = $('#pipCoverTitle');
  if (titleEl) titleEl.textContent = titleText;
  const floatTitle = $('#pipFloatingTitle');
  if (floatTitle) floatTitle.textContent = `${titleText} · 画中画播放中`;

  const cur = getActivePlaybackTime();
  const dur = getActivePlaybackDuration();
  const pct = dur > 0 ? Math.max(0, Math.min(100, (cur / dur) * 100)) : 0;
  syncPipProgressUi(cur, dur, pct);
}

function syncPipProgressUi(cur, dur, pct) {
  const timeStr = `${formatTime(cur)} / ${formatTime(dur)}`;
  const fill = $('#pipCoverFill');
  if (fill) fill.style.width = `${pct}%`;
  const tm = $('#pipCoverTime');
  if (tm) tm.textContent = timeStr;

  const pipDoc = state.player.pipWin?.document;
  if (pipDoc) {
    const pFill = pipDoc.getElementById('pipSeekPlayed');
    const pThumb = pipDoc.getElementById('pipSeekThumb');
    const pTime = pipDoc.getElementById('pipTime');
    if (pFill && !state.player.pipDraggingSeek) pFill.style.width = `${pct}%`;
    if (pThumb && !state.player.pipDraggingSeek) pThumb.style.left = `${pct}%`;
    if (pTime) pTime.textContent = timeStr;
  }
}

function syncPipWindowState() {
  const pipDoc = state.player.pipWin?.document;
  if (!pipDoc) return;
  const playBtn = pipDoc.getElementById('pipPlayBtn');
  if (playBtn) playBtn.classList.toggle('is-paused', videoEl.paused);

  const muted = videoEl.muted || videoEl.volume <= 0.001;
  const muteBtn = pipDoc.getElementById('pipMuteBtn');
  if (muteBtn) muteBtn.classList.toggle('is-muted', muted);

  const dmBtn = pipDoc.getElementById('pipDmBtn');
  if (dmBtn) dmBtn.classList.toggle('active', Boolean(danmaku.enabled && !danmaku.suspended));

  const pct = Math.round((muted ? 0 : videoEl.volume) * 100);
  const vFill = pipDoc.getElementById('pipVolFill');
  if (vFill) vFill.style.width = `${pct}%`;
}

function minimizePlayerForPipBrowse() {
  if (!state.player.pipWin && !document.pictureInPictureElement) return;
  $('#playerOverlay')?.classList.add('hidden');
  $('#pipFloatingReturnPill')?.classList.remove('hidden');
  syncBodyModalLock();
}

function restoreMediaToMainStage() {
  const stage = $('#playerStage');
  if (!stage) return;
  applyVideoFitToRenderers();
  if (videoEl.parentNode !== stage) {
    stage.prepend(videoEl, webglCanvas, danmakuCanvas);
  }
  danmaku.setSuspended(false);
  stage.classList.remove('is-pip-active');
  $('#pipStageCover')?.classList.add('hidden');
  $('#pipFloatingReturnPill')?.classList.add('hidden');
}

async function exitCinemaPip({ keepOverlayHidden = false } = {}) {
  const pipWin = state.player.pipWin;
  state.player.pipWin = null;
  if (pipWin && !pipWin.closed) {
    try {
      restoreMediaToMainStage();
      pipWin.close();
    } catch {
      // ignore
    }
  } else {
    restoreMediaToMainStage();
  }

  if (state.player.iosNativePipPending || state.player.iosNativePipActive) {
    state.player.iosNativePipPending = false;
    state.player.iosNativePipActive = false;
    try { window.__BIRO_NATIVE__?.stopIosPip?.(); } catch {}
  }
  if (
    videoEl &&
    typeof videoEl.webkitSetPresentationMode === 'function' &&
    videoEl.webkitPresentationMode === 'picture-in-picture'
  ) {
    try { videoEl.webkitSetPresentationMode('inline'); } catch {}
  }

  if (document.pictureInPictureElement) {
    try {
      await document.exitPictureInPicture();
    } catch {
      // ignore
    }
  }

  $('#playerStage')?.classList.remove('is-pip-active');
  $('#pipStageCover')?.classList.add('hidden');
  $('#pipFloatingReturnPill')?.classList.add('hidden');

  if (state.player.suspendedWebglForIosPip) {
    state.player.suspendedWebglForIosPip = false;
    applyEnhancementPipeline();
  }

  if (!keepOverlayHidden && state.player.open) {
    $('#playerOverlay')?.classList.remove('hidden');
    syncBodyModalLock();
    bumpHud();
    if (videoEl && videoEl.paused) {
      videoEl.play().catch(() => {});
    }
  }
}

async function openDocumentPipWindow() {
  const pipWin = await window.documentPictureInPicture.requestWindow({
    width: 560,
    height: 326,
    disallowReturnToOpener: false,
  });
  state.player.pipWin = pipWin;
  state.player.pipDraggingSeek = false;

  const doc = pipWin.document;
  const titleText = $('#playerTitle')?.textContent || 'Biro 画中画';
  doc.title = `${titleText} · Biro`;

  const style = doc.createElement('style');
  style.textContent = `
    *, *::before, *::after { box-sizing: border-box; user-select: none; }
    html, body {
      margin: 0; padding: 0; width: 100%; height: 100%;
      background: #000; color: #f5f7fa; overflow: hidden;
      font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "PingFang SC", "Microsoft YaHei UI", sans-serif;
    }
    .pip-root { position: relative; width: 100%; height: 100%; background: #000; overflow: hidden; }
    .pip-root video, .pip-root .webgl-canvas, .pip-root .danmaku-canvas {
      position: absolute; inset: 0; width: 100%; height: 100%;
    }
    .pip-root video { object-fit: contain; background: #000; }
    .pip-root.fit-cover video { object-fit: cover; }
    .pip-root.fit-fill video { object-fit: fill; }
    .pip-root .webgl-canvas { pointer-events: none; z-index: 2; }
    .pip-root .danmaku-canvas { pointer-events: none; z-index: 4; }
    .pip-hud-top, .pip-hud-bottom {
      position: absolute; left: 0; right: 0; z-index: 10;
      transition: opacity 0.28s ease, transform 0.32s cubic-bezier(0.16, 1, 0.3, 1);
    }
    .pip-hud-top {
      top: 0; padding: 10px 12px 26px;
      display: flex; align-items: center; justify-content: space-between; gap: 8px;
      background: linear-gradient(180deg, rgba(0,0,0,0.82) 0%, rgba(0,0,0,0) 100%);
    }
    .pip-hud-bottom {
      bottom: 0; padding: 26px 12px 10px;
      background: linear-gradient(0deg, rgba(0,0,0,0.88) 0%, rgba(0,0,0,0.34) 62%, rgba(0,0,0,0) 100%);
    }
    .pip-root.hud-off .pip-hud-top { opacity: 0; transform: translateY(-8px); pointer-events: none; }
    .pip-root.hud-off .pip-hud-bottom { opacity: 0; transform: translateY(10px); pointer-events: none; }
    .pip-root.hud-off { cursor: none; }
    .pip-title {
      font-size: 12.5px; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
      text-shadow: 0 2px 8px rgba(0,0,0,0.7); flex: 1; min-width: 0;
    }
    .pip-top-actions { display: flex; align-items: center; gap: 5px; flex-shrink: 0; }
    .pip-chip {
      border: 0.5px solid rgba(255,255,255,0.20); background: rgba(18,20,27,0.68);
      backdrop-filter: blur(12px); color: rgba(245,247,250,0.9);
      padding: 4px 9px; border-radius: 999px; font-size: 11px; font-weight: 600; cursor: pointer;
      transition: background 0.18s ease, transform 0.2s cubic-bezier(0.22,1.12,0.36,1), color 0.18s ease;
    }
    .pip-chip:hover { background: rgba(255,255,255,0.22); color: #fff; transform: scale(1.04); }
    .pip-chip.active { background: #fff; color: #050608; border-color: transparent; }
    .pip-seek { position: relative; height: 14px; display: flex; align-items: center; cursor: pointer; margin-bottom: 6px; }
    .pip-seek-bg, .pip-seek-played { position: absolute; left: 0; height: 3px; border-radius: 999px; pointer-events: none; transition: height 0.15s ease; }
    .pip-seek:hover .pip-seek-bg, .pip-seek:hover .pip-seek-played { height: 5px; }
    .pip-seek-bg { right: 0; background: rgba(255,255,255,0.24); }
    .pip-seek-played { width: 0%; background: #fff; }
    .pip-seek-thumb {
      position: absolute; left: 0%; width: 10px; height: 10px; border-radius: 50%; background: #fff;
      transform: translateX(-50%) scale(0); transition: transform 0.16s ease; pointer-events: none;
    }
    .pip-seek:hover .pip-seek-thumb { transform: translateX(-50%) scale(1); }
    .pip-bar { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
    .pip-left, .pip-right { display: flex; align-items: center; gap: 4px; }
    .pip-btn {
      width: 30px; height: 30px; border-radius: 8px; border: none; background: transparent;
      color: rgba(245,247,250,0.92); display: inline-flex; align-items: center; justify-content: center;
      cursor: pointer; transition: background 0.18s ease, transform 0.2s cubic-bezier(0.22,1.12,0.36,1);
    }
    .pip-btn:hover { background: rgba(255,255,255,0.16); color: #fff; transform: scale(1.07); }
    .pip-btn:active { transform: scale(0.90); }
    .pip-btn .i-pause, .pip-btn.is-paused .i-play { display: block; }
    .pip-btn .i-play, .pip-btn.is-paused .i-pause { display: none; }
    .pip-btn .i-voff, .pip-btn.is-muted .i-von { display: none; }
    .pip-btn.is-muted .i-voff { display: block; color: #ff5c66; }
    .pip-time { font-size: 11px; color: rgba(245,247,250,0.82); font-variant-numeric: tabular-nums; margin-left: 4px; white-space: nowrap; }
    .pip-vol-pill {
      display: inline-flex; align-items: center; gap: 6px; padding: 0 6px 0 2px; border-radius: 999px;
      background: rgba(255,255,255,0.08);
    }
    .pip-vol-bar { width: 46px; height: 3.5px; border-radius: 999px; background: rgba(255,255,255,0.22); overflow: hidden; }
    .pip-vol-fill { height: 100%; background: #fff; width: 85%; transition: width 0.12s ease; }
    .pip-toast {
      position: absolute; top: 50%; left: 50%; transform: translate(-50%, -50%);
      z-index: 14; padding: 6px 14px; border-radius: 10px;
      background: rgba(14,16,22,0.82); border: 0.5px solid rgba(255,255,255,0.16);
      font-size: 12px; font-weight: 600; opacity: 0; pointer-events: none;
      transition: opacity 0.2s ease;
    }
    .pip-toast.show { opacity: 1; }
  `;
  doc.head.appendChild(style);

  doc.body.innerHTML = `
    <div class="pip-root" id="pipRoot">
      <div class="pip-toast" id="pipToast"></div>
      <div class="pip-hud-top">
        <div class="pip-title" id="pipTitle">${esc(titleText)}</div>
        <div class="pip-top-actions">
          <button class="pip-chip" id="pipDmBtn" title="开关弹幕">弹幕</button>
          <button class="pip-chip" id="pipFitBtn" title="切换完整显示或铺满小窗">适应</button>
          <button class="pip-chip" id="pipBackBtn" title="返回主影院">返回 ↗</button>
        </div>
      </div>
      <div class="pip-hud-bottom">
        <div class="pip-seek" id="pipSeek">
          <div class="pip-seek-bg"></div>
          <div class="pip-seek-played" id="pipSeekPlayed"></div>
          <div class="pip-seek-thumb" id="pipSeekThumb"></div>
        </div>
        <div class="pip-bar">
          <div class="pip-left">
            <button class="pip-btn" id="pipPlayBtn" aria-label="播放暂停">
              <svg class="i-play" viewBox="0 0 24 24" width="17" height="17" fill="currentColor"><path d="M6.5 4.8a1 1 0 0 1 1.52-.85l11.2 7.2a1 1 0 0 1 0 1.7l-11.2 7.2A1 1 0 0 1 6.5 19.2V4.8z"></path></svg>
              <svg class="i-pause" viewBox="0 0 24 24" width="17" height="17" fill="currentColor"><rect x="6" y="4.5" width="4.2" height="15" rx="1.4"></rect><rect x="13.8" y="4.5" width="4.2" height="15" rx="1.4"></rect></svg>
            </button>
            <button class="pip-btn" id="pipBack10" aria-label="后退 10 秒">
              <svg viewBox="0 0 28 28" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9.6 6.7A8.8 8.8 0 1 1 5.4 15.6"></path><polyline points="11.2 3.2 8.2 6.8 12.1 9.2"></polyline></svg>
            </button>
            <button class="pip-btn" id="pipFwd10" aria-label="前进 10 秒">
              <svg viewBox="0 0 28 28" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M18.4 6.7A8.8 8.8 0 1 0 22.6 15.6"></path><polyline points="16.8 3.2 19.8 6.8 15.9 9.2"></polyline></svg>
            </button>
            <span class="pip-time" id="pipTime">00:00 / 00:00</span>
          </div>
          <div class="pip-right">
            <div class="pip-vol-pill">
              <button class="pip-btn" id="pipMuteBtn" aria-label="静音">
                <svg class="i-von" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M11 5L6 9H3v6h3l5 4V5z"></path><path d="M15.5 8.5a5 5 0 0 1 0 7"></path></svg>
                <svg class="i-voff" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M11 5L6 9H3v6h3l5 4V5z"></path><line x1="22" y1="8" x2="16" y2="16"></line></svg>
              </button>
              <div class="pip-vol-bar"><div class="pip-vol-fill" id="pipVolFill"></div></div>
            </div>
          </div>
        </div>
      </div>
    </div>
  `;

  const pipRoot = doc.getElementById('pipRoot');
  // Move live video + WebGL shaders + Danmaku seamlessly into the free-resize floating PiP window!
  pipRoot.prepend(videoEl, webglCanvas, danmakuCanvas);
  applyVideoFitToRenderers();
  danmaku.setSuspended(false);

  // Show luxury cover on main stage (zero stray danmaku, zero ugly browser black screen!)
  closeAllPopovers();
  populatePipStageCover();
  $('#playerStage')?.classList.add('is-pip-active');
  $('#pipStageCover')?.classList.remove('hidden');
  syncPipWindowState();

  let pipToastT = null;
  const pipShowToast = (msg) => {
    const el = doc.getElementById('pipToast');
    if (!el) return;
    el.textContent = msg;
    el.classList.add('show');
    clearTimeout(pipToastT);
    pipToastT = setTimeout(() => el.classList.remove('show'), 950);
  };

  let pipHudT = null;
  const bumpPipHud = () => {
    pipRoot.classList.remove('hud-off');
    clearTimeout(pipHudT);
    pipHudT = setTimeout(() => {
      if (!videoEl.paused && !state.player.pipDraggingSeek) pipRoot.classList.add('hud-off');
    }, 2000);
  };
  pipRoot.addEventListener('mousemove', bumpPipHud);
  pipRoot.addEventListener('mouseleave', () => {
    if (!videoEl.paused) pipRoot.classList.add('hud-off');
  });
  bumpPipHud();

  // Controls inside Document PiP window
  doc.getElementById('pipPlayBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    togglePlayPause(false);
    bumpPipHud();
  });
  doc.getElementById('pipBack10')?.addEventListener('click', (e) => {
    e.stopPropagation();
    seekBy(-10);
    pipShowToast('-10s');
    bumpPipHud();
  });
  doc.getElementById('pipFwd10')?.addEventListener('click', (e) => {
    e.stopPropagation();
    seekBy(10);
    pipShowToast('+10s');
    bumpPipHud();
  });
  doc.getElementById('pipMuteBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    videoEl.muted = !videoEl.muted;
    syncVolumeIcons();
    pipShowToast(videoEl.muted ? '已静音' : `音量 ${Math.round(videoEl.volume * 100)}%`);
    bumpPipHud();
  });
  doc.getElementById('pipDmBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    const next = !danmaku.enabled;
    danmaku.setEnabled(next);
    updateSettings({ danmakuEnabled: next }, true);
    syncPipWindowState();
    pipShowToast(next ? '弹幕已开启' : '弹幕已关闭');
  });
  doc.getElementById('pipFitBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    const modes=['contain','cover','fill'];
    const mode=modes[(modes.indexOf(getVideoFitMode())+1)%modes.length];
    setVideoFitMode(mode);
    pipShowToast({contain:'完整适应',cover:'等比填充',fill:'拉伸铺满'}[mode]);
  });
  doc.getElementById('pipBackBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    exitCinemaPip({ keepOverlayHidden: false });
  });

  // Scrubber inside PiP window
  const pipSeek = doc.getElementById('pipSeek');
  const setPipSeekFromEvent = (e) => {
    const r = pipSeek.getBoundingClientRect();
    const ratio = Math.max(0, Math.min(1, (e.clientX - r.left) / r.width));
    if (getActivePlaybackDuration() > 0) seekActivePlayback(ratio * getActivePlaybackDuration()).catch(() => {});
    doc.getElementById('pipSeekPlayed').style.width = `${ratio * 100}%`;
    doc.getElementById('pipSeekThumb').style.left = `${ratio * 100}%`;
  };
  pipSeek?.addEventListener('pointerdown', (e) => {
    e.stopPropagation();
    state.player.pipDraggingSeek = true;
    pipSeek.setPointerCapture(e.pointerId);
    setPipSeekFromEvent(e);
  });
  pipSeek?.addEventListener('pointermove', (e) => {
    if (state.player.pipDraggingSeek) setPipSeekFromEvent(e);
  });
  pipSeek?.addEventListener('pointerup', () => {
    state.player.pipDraggingSeek = false;
    bumpPipHud();
  });

  // Click video to play/pause, double-click to return to main cinema, wheel to adjust volume
  pipRoot.addEventListener('click', (e) => {
    if (e.target.closest('.pip-hud-top, .pip-hud-bottom')) return;
    togglePlayPause(false);
    bumpPipHud();
  });
  pipRoot.addEventListener('dblclick', (e) => {
    if (e.target.closest('.pip-hud-top, .pip-hud-bottom')) return;
    exitCinemaPip({ keepOverlayHidden: false });
  });
  pipRoot.addEventListener(
    'wheel',
    (e) => {
      e.preventDefault();
      adjustVolumeBy(e.deltaY < 0 ? 0.05 : -0.05, { expandControl: false, showOsd: false });
      pipShowToast(videoEl.muted ? '已静音' : `音量 ${Math.round(videoEl.volume * 100)}%`);
      bumpPipHud();
    },
    { passive: false }
  );
  pipWin.addEventListener('keydown', (e) => {
    if (e.code === 'Space') {
      e.preventDefault();
      togglePlayPause(false);
    } else if (e.key === 'ArrowLeft') {
      e.preventDefault();
      seekBy(-10);
      pipShowToast('-10s');
    } else if (e.key === 'ArrowRight') {
      e.preventDefault();
      seekBy(10);
      pipShowToast('+10s');
    } else if (e.key.toLowerCase() === 'm') {
      videoEl.muted = !videoEl.muted;
      syncVolumeIcons();
      pipShowToast(videoEl.muted ? '已静音' : `音量 ${Math.round(videoEl.volume * 100)}%`);
    } else if (e.key.toLowerCase() === 'd') {
      const next = !danmaku.enabled;
      danmaku.setEnabled(next);
      updateSettings({ danmakuEnabled: next }, true);
      syncPipWindowState();
    }
  });

  // Strictly disable browser native right-click menu inside the floating Document PiP window too
  doc.addEventListener(
    'contextmenu',
    (e) => {
      e.preventDefault();
      e.stopPropagation();
    },
    true
  );

  // Seamless return when user closes the OS PiP window via X
  pipWin.addEventListener('pagehide', () => {
    if (state.player.pipWin === pipWin) {
      state.player.pipWin = null;
      restoreMediaToMainStage();
      if (state.player.open) {
        $('#playerOverlay')?.classList.remove('hidden');
        syncBodyModalLock();
        bumpHud();
      }
    }
  });
}

async function toggleCinemaPip() {
  // User presentation change takes precedence. Revoke the same-source scan
  // and restore a pending precision attempt before entering a new PiP surface.
  if(ownedCardRuntime?.active)stopOwnedCardRuntime({message:'播放展示方式已变化 · 已停止自动跳过，原片可恢复',restorePendingPrecision:true,preservePendingRecovery:true});
  exitRoiDrawMode();
  if (isWindowsDesktop()) {
    if (state.player.desktopMiniPip) {
      exitDesktopMiniPip();
    } else {
      closeAllPopovers();
      if (state.player.desktopFullscreen) {
        state.player.desktopFullscreen = false;
        desktopIpc('set_fullscreen', { enabled: false });
      }
      state.player.desktopMiniPip = true;
      document.body.classList.add('desktop-mini-pip');
      const mt = $('#miniPipTitle');
      if (mt) mt.textContent = $('#playerTitle')?.textContent || '小窗置顶播放中';
      desktopIpc('enter_mini_pip');
    }
    return;
  }
  // 1. Native Android Picture-in-Picture bridge (Android WebView disables HTML5 PiP)
  if (typeof window.__BIRO_NATIVE__?.enterPip === 'function') {
    closeMobileSheet();
    const w = videoEl?.videoWidth || 16;
    const h = videoEl?.videoHeight || 9;
    window.__BIRO_NATIVE__?.updatePipState?.(true, w, h);
    const ok = window.__BIRO_NATIVE__.enterPip(w, h);
    if (ok) return;
  }
  try {
    // 2A. Prefer WebKit inline PiP first when video is already buffered inline without WebGL:
    //     shares the active AVPlayer buffer for 0ms startup (no 3s cold re-buffer / seek stall).
    const canInlineWebkitPip = Boolean(
      videoEl &&
      !webgl?.active &&
      videoEl.readyState >= 2 &&
      typeof videoEl.webkitSetPresentationMode === 'function' &&
      (!videoEl.webkitSupportsPresentationMode || videoEl.webkitSupportsPresentationMode('picture-in-picture'))
    );
    if (canInlineWebkitPip) {
      closeMobileSheet();
      const curMode = videoEl.webkitPresentationMode;
      if (curMode === 'picture-in-picture') {
        videoEl.webkitSetPresentationMode('inline');
        return;
      }
      videoEl.disablePictureInPicture = false;
      videoEl.setAttribute('playsinline', '');
      videoEl.setAttribute('webkit-playsinline', '');
      if (videoEl.paused) {
        await videoEl.play().catch(() => {});
      }
      videoEl.webkitSetPresentationMode('picture-in-picture');
      return;
    }

    // 2B. Native iOS / iPadOS AVKit.AVPictureInPictureController fallback (when WebGL is active or inline PiP unavailable)
    if (typeof window.__BIRO_NATIVE__?.enterIosPip === 'function' && window.__BIRO_NATIVE__?.iosNativePip) {
      const rawSrc = playbackSession.adTimeline ? currentActiveSource()?.stream?._resolvedRawProxyUrl : (state.player.activeStreamUrl || videoEl?.currentSrc || videoEl?.src || '');
      if (rawSrc) {
        let absUrl = rawSrc;
        try {
          absUrl = new URL(rawSrc, window.location.href).href;
        } catch {
          absUrl = rawSrc;
        }
        let nativePipUrl = false;
        try { const u = new URL(absUrl); nativePipUrl = u.origin===window.location.origin && !u.username && !u.password && !u.hash && /^\/api\/media\/[a-f0-9]{64}(?:\/(?:remux|transcode))?$/i.test(u.pathname); } catch {}
        if (nativePipUrl) {
          if (state.player.iosNativePipPending) return;
          closeMobileSheet();
          const curSec = Math.max(0,getActivePlaybackTime());
          const rate = Number(videoEl?.playbackRate) || 1;
          if (webgl?.active) {
            state.player.suspendedWebglForIosPip = true;
            webgl.stop();
            webglCanvas?.classList.add('hidden');
            videoEl.style.opacity = '1';
            videoEl.style.visibility = 'visible';
          }
          state.player.iosNativePipPending = true;
          state.player.iosNativePipGeneration = state.player.streamLoadId;
          const wasPlaying = !videoEl.paused && !videoEl.ended;
          videoEl?.pause?.();
          const requested = window.__BIRO_NATIVE__.enterIosPip(absUrl, curSec, rate, wasPlaying);
          if (requested) { showGestureToast('系统画中画使用标准视频画面；退出恢复播放器画质',2300); return; }
          state.player.iosNativePipPending = false;
          if (wasPlaying) videoEl.play?.().catch(() => {});
          if (state.player.suspendedWebglForIosPip) {
            state.player.suspendedWebglForIosPip = false;
            applyEnhancementPipeline();
          }
        }
      }
    }

    // 2B. Fallback Apple iOS / iPadOS WKWebView & Safari webkitSetPresentationMode Picture-in-Picture
    if (
      videoEl &&
      typeof videoEl.webkitSetPresentationMode === 'function' &&
      (!videoEl.webkitSupportsPresentationMode || videoEl.webkitSupportsPresentationMode('picture-in-picture'))
    ) {
      closeMobileSheet();
      const curMode = videoEl.webkitPresentationMode;
      if (curMode === 'picture-in-picture') {
        videoEl.webkitSetPresentationMode('inline');
        return;
      }
      // Ensure <video> layer is active & visible before handing off to AVPictureInPictureController
      videoEl.disablePictureInPicture = false;
      videoEl.setAttribute('playsinline', '');
      videoEl.setAttribute('webkit-playsinline', '');
      if (webgl?.active) {
        state.player.suspendedWebglForIosPip = true;
        webgl.stop();
        webglCanvas?.classList.add('hidden');
        videoEl.style.opacity = '1';
        videoEl.style.visibility = 'visible';
      }
      if (videoEl.paused) {
        await videoEl.play().catch(() => {});
      }
      videoEl.webkitSetPresentationMode('picture-in-picture');
      return;
    }

    if (state.player.pipWin || document.pictureInPictureElement) {
      await exitCinemaPip({ keepOverlayHidden: false });
      return;
    }
    if (document.fullscreenElement) {
      await document.exitFullscreen().catch(() => {});
    }
    // Prefer modern Document Picture-in-Picture (supports FREE resizing in ALL directions + WebGL + Danmaku + custom UI!)
    if ('documentPictureInPicture' in window && window.documentPictureInPicture?.requestWindow) {
      await openDocumentPipWindow();
      return;
    }
    // Fallback to standard Video PiP (background danmaku auto-suspended + luxury stage cover)
    if (document.pictureInPictureEnabled) {
      await videoEl.requestPictureInPicture();
      return;
    }
    showGestureToast('当前设备暂不支持画中画');
  } catch {
    if (state.player.suspendedWebglForIosPip) {
      state.player.suspendedWebglForIosPip = false;
      applyEnhancementPipeline();
    }
    // Graceful fallback if Document PiP was declined/unavailable
    if (document.pictureInPictureEnabled && !document.pictureInPictureElement) {
      try {
        await videoEl.requestPictureInPicture();
        return;
      } catch {
        // fall through
      }
    }
    showGestureToast('请先开始播放视频后再开启画中画');
  }
}

async function closePlayer({ fromHostWindow = false } = {}) {
  if (!state.player.open) return;
  const cardPendingProgress=ownedCardRuntime?.capturePendingProgress()||null;
  stopOwnedCardRuntime({restorePendingPrecision:!!cardPendingProgress});
  cancelActiveWhisper();
  resetSingleOperationConsent(document);
  resetOwnedDynamicMaskPreview();
  webgl.clearKnownOwnedOverlay?.();
  if ($('#purifyKnownOwnedConsent')) $('#purifyKnownOwnedConsent').checked = false;
  if ($('#purifyKnownOwnedStatus')) $('#purifyKnownOwnedStatus').textContent = '新线路需重新确认；保持原画';
  if ($('#purifyHlsAuthorizedCurrent')) $('#purifyHlsAuthorizedCurrent').checked = false;
  // Transient per-session visual compare resets on close; persisted preferences (clean_hls_ads,
  // clean_letterbox_ads, watermark_mode, protect_bottom_subtitles) remain remembered.
  state.player.enhancement.split_compare_ratio = null;
  $('#splitCompareLayer')?.classList.add('hidden');
  if ($('#whisperSubStatus')) $('#whisperSubStatus').textContent = '未启动';
  renderPlaybackEvidence(document, { mode: 'idle', packs: state.packsData?.packs });
  // Prevent the native mpv poller from treating the intentional stop as a crash and relaunching playback.
  state.player._suppressMpvStopResume = true;
  exitRoiDrawMode();
  if (state.player.desktopMiniPip) exitDesktopMiniPip();
  if (state.player.desktopFullscreen) {
    state.player.desktopFullscreen = false;
    desktopIpc('set_fullscreen', { enabled: false });
  }
  if (state.player.pipWin || document.pictureInPictureElement) {
    await exitCinemaPip({ keepOverlayHidden: true });
  }
  if (state.player.iosNativePipPending || state.player.iosNativePipActive) {
    state.player.iosNativePipPending = false;
    state.player.iosNativePipActive = false;
    window.__BIRO_NATIVE__?.stopIosPip?.();
  }
  window.__BIRO_NATIVE__?.updatePipState?.(false, 16, 9);
  if (isPlayerWindow()) {
    await Promise.race([
      persistPlaybackProgress({ flush: true, cardPendingProgress }).catch(() => {}),
      new Promise((resolve) => setTimeout(resolve, 450)),
    ]);
  } else {
    persistPlaybackProgress({ flush: true, cardPendingProgress }).catch(() => {});
  }
  if (isEmbeddedNativeActive()) {
    exitEmbeddedNativeHost({ stopMpv: true, suppressResume: true });
  }
  state.player.open = false;
  state.player.quickPlaySeq = (state.player.quickPlaySeq || 0) + 1;
  state.player.streamLoadId = playbackSession.close();
  playerLoadingUi.reset();
  state.player.pendingPlaybackTarget=null;
  state.player.isDraggingSeek = false;
  state.player.isHoveringSeek = false;
  state.player.isHoveringHud = false;

  clearTimeout(state.player.hudTimer);
  clearInterval(state.player.osdTimer);
  clearInterval(state.player.progressTimer);
  clearTimeout(state.player.hintTimer);
  clearTimeout(state.player.holdTimer);
  clearPlayerSleepTimer();
  applyPlayerBrightness(100);
  $('#playerOverlay')?.classList.remove('side-open');

  resetPlayerVisualStage();
  resetSeekPreview({ keepCache: true });
  stopPurifyLookaheadScanner({ resetSource: true });
  stopPurifyExportPoller();
  danmaku.setSuspended(false);
  danmaku.stop();
  audioTrackCtrl.clear();
  autoPilot.stop();
  state.player.selectedAudioIdx = null;
  state.player.trackSelectionScope = null;
  state.player.confirmedRemuxTrack = null;
  state.player.airplayWireless = false;
  state.player._airplayResolvedFor = null;
  state.player._airplayUrl = null;
  state.player._airplayProxied = false;
  state.player._airplayReason = '';
  state.player._airplayFailCount = 0;
  state.player._airplayLastFailAt = 0;
  state.player._airplaySwitching = false;
  webgl.setZeroCopyBypass(false);
  noteManualTrackSelection();
  clearTrackSubtitleRestore();
  activeStreamProxyTokenPrefix = '';

  closeAllPopovers();
  $('#playerToolsFold')?.classList.remove('is-open');
  $('#skipIntroWrap')?.classList.add('hidden');
  document.body.classList.remove('player-open');
  $('#pipStageCover')?.classList.add('hidden');
  $('#pipFloatingReturnPill')?.classList.add('hidden');
  $('#playerStage')?.classList.remove('is-pip-active');
  $('#oneshotHint')?.classList.add('hidden');
  $('#volumeOsd')?.classList.remove('is-visible');
  const ov = $('#playerOverlay');
  if (isPlayerWindow()) {
    ov?.classList.remove('is-closing');
    $('#playerStage')?.classList.remove('hud-hidden');
    syncBodyModalLock();
  } else if (ov) {
    ov.classList.add('is-closing');
    setTimeout(() => {
      ov.classList.add('hidden');
      ov.classList.remove('is-closing');
      $('#playerStage')?.classList.remove('hud-hidden');
      syncBodyModalLock();
    }, state.settings.reducedMotion ? 0 : 180);
  }
  if (document.fullscreenElement) {
    document.exitFullscreen().catch(() => {});
  }
  state.player.mobileLandscape = false;
  document.body.classList.remove('player-landscape');
  if (typeof window.__BIRO_NATIVE__?.setOrientation === 'function') {
    try {
      if (document.body.classList.contains('biro-mobile')) {
        window.__BIRO_NATIVE__.setOrientation('portrait','player-exit');
      } else if (document.body.classList.contains('biro-ipad')) {
        window.__BIRO_NATIVE__.setOrientation('auto','player-exit');
      }
    } catch {}
  } else if (isTouchMobileOrTablet()) {
    try { screen.orientation?.unlock?.(); } catch {}
  }
  if (videoEl) videoEl.style.filter = '';
  if (webglCanvas) webglCanvas.style.filter = '';
  if (webcodecsCanvas) webcodecsCanvas.style.filter = '';
  resetMobilePlayerState();
  syncNativeShellState();
  cleanupHubOnPlayerClose(apiPost).catch(() => {});

  if (isPlayerWindow()) {
    if (!fromHostWindow) {
      desktopIpc('close_player_window');
    }
    return;
  }

  if (state.view === 'home') {
    if (!syncContinueWatchingInPlace()) renderHome();
    displayFavorites(state.favorites);
  } else if (state.view === 'library') {
    const cwOk = syncContinueWatchingInPlace();
    const favOk = syncLibraryFavoritesInPlace();
    if (!cwOk && !favOk) renderLibrary();
  } else if (state.view === 'detail') renderDetailPage();
}

function togglePlayPause(withRipple = true) {
  if(ownedCardRuntime?.onPlayPauseIntent()){if(withRipple)showCenterFeedback(false);syncPlayPauseIcons();bumpHud();return;}
  if (isEmbeddedNativeActive()) {
    const willPlay = Boolean(mpvRemote.paused);
    mpvRemote.togglePause().catch(() => {});
    if (withRipple) showCenterFeedback(willPlay);
    syncPlayPauseIcons();
    bumpHud();
    return;
  }
  if (isWebCodecsActive()) {
    const willPlay = !webcodecsPlayer._playing;
    if (willPlay) webcodecsPlayer.play();
    else webcodecsPlayer.pause();
    if (withRipple) showCenterFeedback(willPlay);
    syncPlayPauseIcons();
    bumpHud();
    return;
  }
  if (videoEl.paused) {
    videoEl.play().catch(() => {});
    if (withRipple) showCenterFeedback(true);
  } else {
    videoEl.pause();
    if (withRipple) showCenterFeedback(false);
  }
  syncPlayPauseIcons();
  bumpHud();
}

let seekAccumDir = 0;
let seekAccumTotal = 0;
let seekRippleTimer = null;
function triggerSkipFeedback(deltaSec) {
  const isBack = deltaSec < 0;
  const dir = isBack ? -1 : 1;
  if (seekAccumDir === dir && seekRippleTimer) {
    seekAccumTotal += Math.abs(deltaSec);
  } else {
    seekAccumDir = dir;
    seekAccumTotal = Math.abs(deltaSec);
  }

  // Trigger tactile recoil spin + floating micro-burst on skip button
  const btn = isBack ? $('#skipBackBtn') : $('#skipFwdBtn');
  if (btn) {
    const burst = btn.querySelector('.skip-burst');
    if (burst) burst.textContent = `${isBack ? '-' : '+'}${seekAccumTotal}s`;
    btn.classList.remove('is-firing');
    void btn.offsetWidth;
    btn.classList.add('is-firing');
    clearTimeout(btn._fireTimer);
    btn._fireTimer = setTimeout(() => btn.classList.remove('is-firing'), 620);
  }

  // Trigger side-wing cinema ripple on video stage
  const leftRip = $('#seekRippleLeft');
  const rightRip = $('#seekRippleRight');
  const activeRip = isBack ? leftRip : rightRip;
  const otherRip = isBack ? rightRip : leftRip;
  otherRip?.classList.remove('is-active');
  if (activeRip) {
    const lbl = isBack ? $('#seekRippleLeftLabel') : $('#seekRippleRightLabel');
    if (lbl) lbl.textContent = `${isBack ? '-' : '+'}${seekAccumTotal}s`;
    activeRip.classList.add('is-active');
  }
  clearTimeout(seekRippleTimer);
  seekRippleTimer = setTimeout(() => {
    leftRip?.classList.remove('is-active');
    rightRip?.classList.remove('is-active');
    seekRippleTimer = null;
    seekAccumDir = 0;
    seekAccumTotal = 0;
  }, 760);
}

function seekBy(deltaSec) {
  if (isEmbeddedNativeActive()) {
    mpvRemote.seekRelative(deltaSec).catch(() => {});
    triggerSkipFeedback(deltaSec);
    bumpHud();
    return;
  }
  if (isWebCodecsActive()) {
    const cur = getActivePlaybackTime();
    const dur = getActivePlaybackDuration() || 99999;
    webcodecsPlayer.seek(Math.max(0, Math.min(dur, cur + deltaSec)));
    triggerSkipFeedback(deltaSec);
    bumpHud();
    return;
  }
  const dur = getActivePlaybackDuration();
  const next = Math.max(0, Math.min(dur || 99999, getActivePlaybackTime() + deltaSec));
  seekActivePlayback(next).catch(() => {});
  webgl.dirty = true;
  triggerSkipFeedback(deltaSec);
  bumpHud();
}

function toggleFullscreen() {
  if (isWindowsDesktop()) {
    if (state.player.desktopMiniPip) exitDesktopMiniPip();
    const next = !state.player.desktopFullscreen;
    state.player.desktopFullscreen = next;
    desktopIpc('set_fullscreen', { enabled: next });
    bumpHud();
    return;
  }
  if (document.body.classList.contains('platform-phone')) {
    const curLandscape = (window.innerWidth || 0) > (window.innerHeight || 0);
    const nextLandscape = !curLandscape;
    state.player.mobileLandscape = nextLandscape;
    if (typeof window.__BIRO_NATIVE__?.setOrientation === 'function') {
      try { window.__BIRO_NATIVE__.setOrientation(nextLandscape ? 'landscape' : 'portrait','user-fullscreen'); } catch {}
      document.body.classList.toggle('player-landscape', nextLandscape);
    } else {
      const stage = $('#playerStage');
      if (nextLandscape) {
        const req = stage?.requestFullscreen?.();
        if (req && typeof req.then === 'function') {
          req.then(() => {
            try { screen.orientation?.lock?.('landscape')?.catch?.(() => {}); } catch {}
          }).catch(() => {
            try { screen.orientation?.lock?.('landscape')?.catch?.(() => {}); } catch {}
          });
        } else {
          try { screen.orientation?.lock?.('landscape')?.catch?.(() => {}); } catch {}
        }
      } else {
        try { screen.orientation?.lock?.('portrait')?.catch?.(() => {}); } catch {}
        if (document.fullscreenElement) {
          document.exitFullscreen?.().catch(() => {});
        }
      }
    }
    bumpHud();
    return;
  }
  if (document.body.classList.contains('biro-ipad')) {
    const stage = $('#playerStage');
    if (!document.fullscreenElement && typeof stage?.requestFullscreen === 'function') {
      stage.requestFullscreen().catch(() => showToast('该环境暂不支持直接全屏，可使用画面比例选项'));
    } else if (document.fullscreenElement) {
      document.exitFullscreen?.().catch(() => {});
    } else {
      showToast('该环境暂不支持直接全屏，可使用画面比例选项');
    }
    bumpHud();
    return;
  }
  const stage = $('#playerStage');
  if (!document.fullscreenElement) {
    stage.requestFullscreen?.().catch(() => {});
  } else {
    document.exitFullscreen?.().catch(() => {});
  }
  bumpHud();
}

// ==================== Cast Modal ====================

function resolveCastStreamContext(item) {
  if (state.player.open && state.player.detail) {
    const streams = getActiveEpisodeStreams();
    const active = streams[state.player.streamIdx] || streams[0];
    const liveStreamUrl =
      state.player.activeStreamUrl ||
      active?._resolvedRawProxyUrl ||
      active?._resolvedProxyUrl ||
      active?.url ||
      '';
    return {
      title: state.player.detail.item?.title || item?.title || 'Biro 影院投屏',
      media_id: state.player.detail.item?.id || item?.id || '',
      stream_url: liveStreamUrl,
      position_sec: Math.max(0, Math.floor(getActivePlaybackTime())),
      episode_id: String(state.player.detail.episodes?.[state.player.episodeIdx]?.id || state.player.episodeIdx),
      selected_audio_track: mpvRemote.isActive() && mpvRemote.activeAid != null ? String(mpvRemote.activeAid) : (audioTrackCtrl.getState()?.activeAudioId || null),
      selected_subtitle_track: mpvRemote.isActive() && mpvRemote.activeSid != null ? String(mpvRemote.activeSid) : (subtitleCtrl.getState()?.activeTrackId || null),
    };
  }
  const detail = state.activeDetail;
  if (detail) {
    const list = getUnifiedEpisodeStreams(detail, 0);
    const chosen = list[state.detailSelectedLine] || list[0];
    const rawUrl = chosen?.url || '';
    const isUnresolvedHub = String(rawUrl).startsWith('biro-hub://');
    const directFallback = isUnresolvedHub ? list.find((s) => s?.url && !String(s.url).startsWith('biro-hub://')) : null;
    return {
      title: detail.item?.title || item?.title || 'Biro 影院投屏',
      media_id: detail.item?.id || item?.id || '',
      stream_url: directFallback ? directFallback.url : rawUrl,
      needs_player_resolve: Boolean(isUnresolvedHub && !directFallback),
      position_sec: 0,
    };
  }
  return {
    title: item?.title || 'Biro 影院投屏',
    media_id: item?.id || '',
    stream_url: '',
    position_sec: 0,
  };
}

let _castLastItem = null;
let _castSelectedLanIp = '';
let _castScanSeq = 0;

function formatCastNicLabel(nic) {
  if (!nic) return '';
  const kindMap = { wifi: 'Wi-Fi', ethernet: '以太网', lan: '局域网' };
  const k = kindMap[String(nic.kind || '').toLowerCase()] || '';
  const rawName = String(nic.name || '').trim();
  const label = k || rawName || '局域网';
  return `${label} · ${nic.ip}`;
}

async function openCastModal(item) {
  const scanSeq = ++_castScanSeq;
  _castLastItem = item;
  if (document.fullscreenElement) {
    await document.exitFullscreen().catch(() => {});
  }
  if (scanSeq !== _castScanSeq) return;
  const overlay = $('#castOverlay');
  const body = $('#castBody');
  const lanTextEl = $('#castLanStatusText');
  const lanSelEl = $('#castLanIpSelect');
  overlay.classList.remove('hidden');
  syncBodyModalLock();
  if (lanTextEl) lanTextEl.textContent = '正在扫描附近设备…';
  if (lanSelEl) lanSelEl.classList.add('hidden');
  body.innerHTML = `<div class="cast-skel"></div><div class="cast-skel"></div>`;

  const castCtx = resolveCastStreamContext(item);
  if (videoEl) {
    videoEl.setAttribute('x-webkit-airplay', 'allow');
    videoEl.disableRemotePlayback = false;
  }
  const canAirPlay = Boolean(
    (videoEl && typeof videoEl.webkitShowPlaybackTargetPicker === 'function') ||
    typeof window.__BIRO_NATIVE__?.openAirPlayPicker === 'function'
  );
  const canRemote = !isWindowsDesktop() && Boolean(videoEl && videoEl.remote && typeof videoEl.remote.prompt === 'function');
  const canAndroidCast = Boolean(typeof window.__BIRO_NATIVE__?.openSystemCast === 'function');

  const TV_ICON_SVG = `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="4" width="20" height="14" rx="2.5"></rect><path d="M8 21h8"></path><path d="M12 18v3"></path></svg>`;
  const AIRPLAY_ICON_SVG = `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M5 17H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2h-1"></path><polygon points="12 15 17 21 7 21 12 15"></polygon></svg>`;
  const DEVICE_ICON_SVG = `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="12" rx="2"></rect><path d="M2 20h20"></path></svg>`;

  try {
    // 1. On iOS, scan Bonjour (_airplay._tcp / _googlecast._tcp) first to resolve TV IPv4 addresses,
    //    then pass hint_ips to Rust so Unicast SSDP can discover DLNA even without multicast entitlement!
    const bonjourDevs =
      typeof window.__BIRO_NATIVE__?.scanBonjourAirPlay === 'function'
        ? await Promise.resolve(window.__BIRO_NATIVE__.scanBonjourAirPlay()).catch(() => [])
        : [];
    if (scanSeq !== _castScanSeq || overlay.classList.contains('hidden')) return;
    const airplayDevs = Array.isArray(bonjourDevs) ? bonjourDevs.filter((d) => d && d.name) : [];
    const hintIps = Array.from(
      new Set(
        airplayDevs
          .map((d) => String(d.ip || '').trim())
          .filter((ip) => /^\d{1,3}(\.\d{1,3}){3}$/.test(ip))
      )
    );
    const dlnaQuery = hintIps.length ? `/api/cast/dlna?hint_ips=${encodeURIComponent(hintIps.join(','))}` : '/api/cast/dlna';
    const res = await apiGet(dlnaQuery);
    if (scanSeq !== _castScanSeq || overlay.classList.contains('hidden')) return;

    const isStaticWeb = Boolean(res.static_web || isStaticWebRuntime());
    const dlna = Array.isArray(res.dlna) ? res.dlna : [];
    const peers = Array.isArray(res.lan_peers) ? res.lan_peers : [];
    const wirelessNow = isAirPlayWirelessActive();
    const activeDlnaCtrl = dlnaRemote.getState()?.active ? dlnaRemote.getState()?.controlUrl : '';
    const rawNics = Array.isArray(res.lan_ips)
      ? res.lan_ips
          .map((x) => (typeof x === 'string' ? { ip: x, name: '局域网', kind: 'lan' } : { ip: String(x?.ip || '').trim(), name: String(x?.name || '').trim(), kind: String(x?.kind || '').trim() }))
          .filter((x) => x.ip)
      : [];
    const fallbackIp = String(res.lan_ip || rawNics[0]?.ip || '127.0.0.1').trim();
    const lanIps = rawNics.length ? rawNics : [{ ip: fallbackIp, name: '局域网', kind: 'lan' }];
    const activeNic = lanIps.find((n) => n.ip === _castSelectedLanIp) || lanIps.find((n) => n.ip === fallbackIp) || lanIps[0];
    _castSelectedLanIp = activeNic?.ip || fallbackIp;

    const syncLanHeader = () => {
      if (isStaticWeb) {
        if (lanTextEl) lanTextEl.textContent = '网页直连模式';
        return;
      }
      const cur = lanIps.find((n) => n.ip === _castSelectedLanIp) || activeNic;
      if (lanTextEl) lanTextEl.textContent = formatCastNicLabel(cur) || _castSelectedLanIp;
    };
    syncLanHeader();
    if (lanSelEl) {
      if (lanIps.length > 1) {
        lanSelEl.innerHTML = lanIps
          .map((n) => `<option value="${esc(n.ip)}" ${n.ip === _castSelectedLanIp ? 'selected' : ''}>${esc(formatCastNicLabel(n))}</option>`)
          .join('');
        lanSelEl.classList.remove('hidden');
        lanSelEl.onchange = () => {
          _castSelectedLanIp = lanSelEl.value || _castSelectedLanIp;
          syncLanHeader();
        };
      } else {
        lanSelEl.classList.add('hidden');
        lanSelEl.onchange = null;
      }
    }

    const getLanIp = () => _castSelectedLanIp || fallbackIp;
    const extractHostIp = (rawUrl) => {
      try {
        return new URL(String(rawUrl || '')).hostname || '';
      } catch {
        return '';
      }
    };

    // Build ONE unified, deduplicated Tencent-Video-style clickable device list!
    // If a TV supports DLNA (including discovered via Bonjour IP -> Unicast SSDP), prefer 1-tap direct DLNA.
    const unifiedDevices = [];
    const dlnaIps = new Set();
    const dlnaNames = new Set();

    dlna.forEach((d) => {
      if (!d.control_url) return;
      const ip = extractHostIp(d.control_url || d.location);
      const name = String(d.friendly_name || '智能电视').trim();
      if (ip) dlnaIps.add(ip);
      dlnaNames.add(name.toLowerCase());
      unifiedDevices.push({
        kind: 'dlna',
        name,
        sub: activeDlnaCtrl && activeDlnaCtrl === d.control_url ? '正在投屏' : '点击直接投屏',
        controlUrl: d.control_url,
        active: Boolean(activeDlnaCtrl && activeDlnaCtrl === d.control_url),
      });
    });

    airplayDevs.forEach((d) => {
      const name = String(d.name || '').trim();
      const ip = String(d.ip || '').trim();
      if (!name) return;
      if ((ip && dlnaIps.has(ip)) || dlnaNames.has(name.toLowerCase())) return;
      unifiedDevices.push({
        kind: 'airplay',
        name,
        sub: wirelessNow ? '正在投屏' : '点击直接投屏',
        ip,
        active: wirelessNow,
      });
    });

    peers.forEach((p) => {
      const rawName = String(p.name || p.device_name || '').trim();
      const friendly = !rawName || rawName === 'Personal Cinema Web Host' ? '局域网 Biro 设备' : rawName;
      unifiedDevices.push({
        kind: 'peer',
        name: friendly,
        sub: 'Biro 设备接力',
        endpoint: p.endpoint || '',
        active: false,
      });
    });

    const titleEl = $('#castModalTitle');
    if (titleEl) {
      titleEl.textContent = wirelessNow || activeDlnaCtrl ? '正在投屏' : '选择投屏设备';
    }

    const triggerAirPlayPicker = async () => {
      const useProxy = Boolean(state.player._castPreferProxy);
      const hasNativePicker = typeof window.__BIRO_NATIVE__?.openAirPlayPicker === 'function';
      if (hasNativePicker) {
        if (state.player.open && castCtx.stream_url) {
          const sw = await switchVideoToAirPlaySource({
            useProxy,
            fromUserAction: true,
            lanIp: getLanIp(),
          });
          if (!sw.ok && sw.error) showToast(sw.error, 3200);
        }
        window.__BIRO_NATIVE__.openAirPlayPicker();
      } else if (videoEl && typeof videoEl.webkitShowPlaybackTargetPicker === 'function') {
        videoEl.setAttribute('x-webkit-airplay', 'allow');
        videoEl.disableRemotePlayback = false;
        if (state.player.open && castCtx.stream_url) {
          switchVideoToAirPlaySource({
            useProxy,
            fromUserAction: true,
            lanIp: getLanIp(),
          }).catch(() => {});
        }
        videoEl.webkitShowPlaybackTargetPicker();
      }
    };

    body.innerHTML = `
      <div class="cast-section-label">${unifiedDevices.length ? '附近可投屏设备（点击直接连接）' : '附近设备'}</div>
      ${
        unifiedDevices.length
          ? `<div class="cast-dev-list">
              ${unifiedDevices
                .map(
                  (dev, idx) => `
                <button class="cast-device-item ${dev.active ? 'is-active' : ''}" data-cast-unified="${idx}" type="button">
                  <span class="cast-device-icon">${dev.kind === 'peer' ? DEVICE_ICON_SVG : TV_ICON_SVG}</span>
                  <span class="cast-dev-info">
                    <span class="cast-dev-title"><span class="cast-dev-name">${esc(dev.name)}</span></span>
                    <span class="cast-dev-sub">${esc(dev.sub)}</span>
                  </span>
                  <span class="cast-device-state">${dev.active ? '投屏中 ✓' : '连接 ›'}</span>
                </button>`
                )
                .join('')}
            </div>`
          : `<div class="cast-card">
              <div class="cast-empty-inline">
                <div class="cast-empty-copy">
                  <div class="cast-empty-title">暂未搜索到电视设备</div>
                  <div class="cast-empty-desc">请确认电视与手机在同一 Wi-Fi，或使用下方系统投屏</div>
                </div>
                <button class="cast-btn-ghost" id="btnCastRescan" type="button">重试</button>
              </div>
            </div>`
      }

      ${
        canAirPlay || canRemote || canAndroidCast
          ? `<button class="cast-device-item ${canAirPlay && wirelessNow ? 'is-active' : ''}" id="btnCastNativeSystem" type="button">
              <span class="cast-device-icon">${AIRPLAY_ICON_SVG}</span>
              <span class="cast-dev-info">
                <span class="cast-dev-title"><span class="cast-dev-name">${canAirPlay ? 'AirPlay 隔空播放' : canAndroidCast ? '系统无线投屏' : '浏览器系统投屏'}</span></span>
                <span class="cast-dev-sub">${canAirPlay ? (wirelessNow ? '已连接 · 点击切换或断开设备' : '唤起系统隔空播放列表') : canAndroidCast ? '打开手机无线投屏 / 屏幕镜像' : '选择系统投屏设备'}</span>
              </span>
              <span class="cast-device-state">${canAirPlay && wirelessNow ? '切换 ›' : '打开 ›'}</span>
            </button>`
          : ''
      }

      ${
        isStaticWeb
          ? ''
          : `<div class="cast-card">
        <details class="cast-manual-fold">
          <summary>更多方式（扫码观看 · 手动输入 · 代理中转）</summary>
          <div class="cast-more-body">
            <div class="cast-more-row">
              <div class="cast-dev-info">
                <div class="cast-dev-title"><span class="cast-dev-name">局域网代理中转</span></div>
                <div class="cast-dev-sub">仅电视无法直连片源时开启</div>
              </div>
              <label class="cast-proxy-toggle">
                <span class="ios-switch sm"><input type="checkbox" id="castUseProxyChk" ${state.player._castPreferProxy ? 'checked' : ''} /><i></i></span>
              </label>
            </div>
            <div class="cast-more-row">
              <div class="cast-dev-info">
                <div class="cast-dev-title"><span class="cast-dev-name">扫码 / 链接观看</span></div>
                <div class="cast-dev-sub">手机、iPad 或电视浏览器扫码即看</div>
              </div>
              <button class="cast-btn-ghost" id="btnCastLanUrl" type="button">生成二维码</button>
            </div>
            <div class="cast-qr-panel hidden" id="castLanUrlResult">
              <div class="cast-qr-box" id="castLanQrBox"></div>
              <div class="cast-qr-meta">
                <div class="cast-qr-label">同 Wi-Fi 扫码观看</div>
                <div class="cast-qr-url" id="castLanUrlText"></div>
                <button class="cast-btn-ghost" id="btnCastCopyUrlAgain" type="button">复制链接</button>
              </div>
            </div>
            <div class="cast-manual-body" style="margin-top:2px">
              <input class="cast-manual-input" id="castManualEndpoint" type="text" placeholder="手动输入电视 DLNA 地址或 Biro 设备 IP:端口" autocomplete="off" />
              <div class="cast-manual-actions">
                <button class="cast-btn-ghost" id="btnCastManualDlna" type="button">DLNA 投屏</button>
                <button class="cast-btn-ghost" id="btnCastManualPeer" type="button">设备接力</button>
              </div>
            </div>
          </div>
        </details>
      </div>`
      }
    `;

    $('#castUseProxyChk', body)?.addEventListener('change', (e) => {
      state.player._castPreferProxy = Boolean(e.currentTarget?.checked);
      if (isAirPlayWirelessActive() && state.player.open) {
        switchVideoToAirPlaySource({
          useProxy: state.player._castPreferProxy,
          fromUserAction: true,
          lanIp: getLanIp(),
        }).catch(() => {});
      }
    });

    $('#btnCastRescan', body)?.addEventListener('click', () => openCastModal(item));

    $('#btnCastNativeSystem', body)?.addEventListener('click', async () => {
      try {
        if (canAirPlay) {
          await triggerAirPlayPicker();
        } else if (canAndroidCast) {
          window.__BIRO_NATIVE__.openSystemCast();
        } else if (canRemote) {
          await videoEl.remote.prompt();
        }
        closeCastModal();
      } catch (e) {
        showToast(e?.message || '请先开始播放视频后再投屏');
      }
    });

    const pushDlnaTarget = async (controlUrl, deviceName, btn) => {
      if (castCtx.needs_player_resolve) return showToast('网盘/磁力线路需先点击播放解析后再投屏', 3200);
      if (!castCtx.stream_url) return showToast('请先进入影片详情或开始播放后再投屏');
      const stateEl = btn?.querySelector('.cast-device-state');
      if (btn) btn.disabled = true;
      if (stateEl) stateEl.textContent = '连接中…';
      try {
        const use_proxy = Boolean(state.player._castPreferProxy);
        const pushRes = await apiPost('/api/cast/push', {
          kind: 'dlna',
          control_url: controlUrl,
          stream_url: castCtx.stream_url,
          title: castCtx.title,
          media_id: castCtx.media_id,
          position_sec: castCtx.position_sec,
          use_proxy,
          lan_ip: getLanIp(),
        });
        if (pushRes.ok) {
          // Pause local playback once the TV accepts the DLNA stream to prevent dual audio output.
          if (state.player.open) {
            if (isEmbeddedNativeActive()) {
              if (!mpvRemote.paused) mpvRemote.togglePause?.().catch(() => {});
            } else if (isWebCodecsActive()) {
              webcodecsPlayer?.pause?.();
            } else if (videoEl && !videoEl.paused) {
              videoEl.pause();
            }
          }
          showToast(`已投屏到「${deviceName}」`, 2600);
          dlnaRemote.setActiveDevice({
            controlUrl,
            deviceName,
            title: castCtx.title || '',
          });
          if (btn) {
            btn.disabled = false;
            btn.classList.add('is-active');
          }
          if (stateEl) stateEl.textContent = '投屏中 ✓';
        } else {
          showToast(pushRes.error || '投屏失败，请重试', 3400);
          if (btn) btn.disabled = false;
          if (stateEl) stateEl.textContent = '重试 ›';
        }
      } catch (e) {
        showToast(`投屏失败：${e.message}`);
        if (btn) btn.disabled = false;
        if (stateEl) stateEl.textContent = '重试 ›';
      }
    };

    const pushPeerTarget = async (endpoint, deviceName) => {
      if (!castCtx.stream_url) return showToast('当前无可接力的视频线路');
      try {
        const pushRes = await apiPost('/api/cast/push', {
          kind: 'handoff',
          endpoint,
          stream_url: castCtx.stream_url,
          title: castCtx.title,
          media_id: castCtx.media_id,
          position_sec: castCtx.position_sec,
          episode_id: castCtx.episode_id,
          selected_audio_track: castCtx.selected_audio_track == null ? null : String(castCtx.selected_audio_track),
          selected_subtitle_track: castCtx.selected_subtitle_track == null ? null : String(castCtx.selected_subtitle_track),
          use_proxy: false,
          lan_ip: getLanIp(),
        });
        if (pushRes.ok) {
          showToast(`已发送至「${deviceName}」`);
          closeCastModal();
        } else {
          showToast(pushRes.error || '接力失败');
        }
      } catch (e) {
        showToast(`接力失败：${e.message}`);
      }
    };

    $$('[data-cast-unified]', body).forEach((btn) => {
      btn.addEventListener('click', async () => {
        const dev = unifiedDevices[Number(btn.dataset.castUnified)];
        if (!dev) return;
        if (dev.kind === 'dlna') {
          await pushDlnaTarget(dev.controlUrl, dev.name, btn);
        } else if (dev.kind === 'airplay') {
          await triggerAirPlayPicker();
          closeCastModal();
        } else if (dev.kind === 'peer') {
          await pushPeerTarget(dev.endpoint, dev.name);
        }
      });
    });

    $('#btnCastManualDlna', body)?.addEventListener('click', (e) => {
      const raw = String($('#castManualEndpoint', body)?.value || '').trim();
      if (!/^https?:\/\//i.test(raw)) return showToast('请输入完整的 http:// 电视 DLNA 控制地址');
      pushDlnaTarget(raw, '手动 DLNA 设备', e.currentTarget);
    });

    $('#btnCastManualPeer', body)?.addEventListener('click', () => {
      let raw = String($('#castManualEndpoint', body)?.value || '').trim();
      if (!raw) return showToast('请输入 Biro 设备地址（如 192.168.1.20:18789）');
      if (!/^https?:\/\//i.test(raw)) raw = `http://${raw}`;
      pushPeerTarget(raw, '局域网 Biro 设备');
    });

    $('#btnCastLanUrl', body)?.addEventListener('click', async () => {
      if (!castCtx.stream_url) return showToast('请先在影片详情页或播放中再生成投屏链接');
      const btn = $('#btnCastLanUrl', body);
      if (btn) { btn.disabled = true; btn.textContent = '生成中…'; }
      try {
        const pushRes = await apiPost('/api/cast/push', {
          kind: 'lan_url',
          stream_url: castCtx.stream_url,
          title: castCtx.title,
          media_id: castCtx.media_id,
          position_sec: castCtx.position_sec,
          use_proxy: true,
          lan_ip: getLanIp(),
        });
        if (pushRes.ok && pushRes.lan_play_url) {
          const url = String(pushRes.lan_play_url);
          navigator.clipboard?.writeText(url).catch(() => {});
          const panel = $('#castLanUrlResult', body);
          const qrBox = $('#castLanQrBox', body);
          const urlEl = $('#castLanUrlText', body);
          if (urlEl) urlEl.textContent = url;
          if (qrBox) {
            const { renderQrCodeSvg } = await import('./qr-code-svg.js');
            const svg = renderQrCodeSvg(url);
            qrBox.innerHTML = svg || '<span style="font-size:11px;color:#333">链接过长</span>';
          }
          if (panel) panel.classList.remove('hidden');
          const copyBtn = $('#btnCastCopyUrlAgain', body);
          if (copyBtn) {
            copyBtn.onclick = () => {
              navigator.clipboard?.writeText(url).catch(() => {});
              showToast('局域网链接已复制', 2000);
            };
          }
          showToast('局域网链接已复制，可直接扫码观看', 2800);
        } else {
          showToast(pushRes.error || '生成失败');
        }
      } catch (e) {
        showToast(`生成失败：${e.message}`);
      } finally {
        if (btn) { btn.disabled = false; btn.textContent = '重新生成'; }
      }
    });
  } catch {
    if (scanSeq !== _castScanSeq || overlay.classList.contains('hidden')) return;
    if (lanTextEl) lanTextEl.textContent = '扫描失败';
    body.innerHTML = `
      <div class="cast-card">
        <div class="cast-empty-inline">
          <div class="cast-empty-copy">
            <div class="cast-empty-title">设备扫描失败</div>
            <div class="cast-empty-desc">请确认本地服务正常运行后重试</div>
          </div>
          <button class="cast-btn-ghost" id="btnCastRetryErr" type="button">重试</button>
        </div>
      </div>
    `;
    $('#btnCastRetryErr', body)?.addEventListener('click', () => openCastModal(item));
  }
}

function closeCastModal() {
  _castScanSeq++;
  const overlay = $('#castOverlay');
  if (overlay.classList.contains('hidden')) return;
  overlay.classList.add('hidden');
  syncBodyModalLock();
}

// ==================== Slim Player Helpers: Next Episode, Local Danmaku, Skip Intro/Outro, More Tools & Theater Side Panel ====================

function advanceToNextEpisode({ auto = false } = {}) {
  const eps = state.player.detail?.episodes || [];
  if (state.player.episodeIdx + 1 >= eps.length) {
    if (!auto) showGestureToast('已经是最后一集了', 1200);
    return;
  }
  const prevStream = getActiveEpisodeStreams()[state.player.streamIdx] || null;
  state.player.episodeIdx += 1;
  state.player.streamIdx = findPreferredStreamIndex(getActiveEpisodeStreams(), prevStream);
  state.player.failoverTried = 0;
  state.player.autoSkippedIntro = false;
  state.player.autoSkippedOutro = false;
  state.player.epPage = Math.floor(state.player.episodeIdx / 16);
  populateEpisodesMenu();
  populateQualityMenu();
  updatePlayerHeader();
  refreshMobilePlayerUi();
  const title = eps[state.player.episodeIdx]?.title || episodeDisplayLabel(eps[state.player.episodeIdx]);
  showGestureToast(auto ? `即将自动连播：${title}` : `切换到：${title}`, 1500);
  loadActiveStream(0, { manualLine: Boolean(prevStream) });
}

const DM_DEFAULT_PREFS = {
  showScroll: true,
  showTop: true,
  showBottom: true,
  areaRatio: 0.4,
  opacity: 0.8,
  fontSize: 17,
  speedScale: 1.2,
  density: 0.6,
  blockWords: [],
};

function dmSizeLabel(sz) {
  if (sz <= 14) return '极小';
  if (sz <= 17) return '较小';
  if (sz <= 20) return '适中';
  if (sz <= 23) return '较大';
  return '极大';
}

function dmSpeedLabel(sp) {
  if (sp <= 0.65) return '极慢';
  if (sp <= 0.95) return '较慢';
  if (sp <= 1.25) return '适中';
  if (sp <= 1.55) return '较快';
  return '极快';
}

function dmDensityLabel(d) {
  if (d <= 0.25) return '极简';
  if (d <= 0.45) return '稀疏';
  if (d <= 0.65) return '适中';
  if (d <= 0.85) return '较多';
  return '全量';
}

function saveDanmakuPrefs() {
  saveLocalJson('cinema_dm_prefs_v1', state.danmakuPrefs);
}

function applyDanmakuPrefsToEngine() {
  const p = { ...DM_DEFAULT_PREFS, ...(state.danmakuPrefs || {}) };
  state.danmakuPrefs = p;
  danmaku.configure({
    enabled: Boolean(state.settings.danmakuEnabled),
    showScroll: p.showScroll !== false,
    showTop: p.showTop !== false,
    showBottom: p.showBottom !== false,
    areaRatio: Number(p.areaRatio) || 0.4,
    opacity: Number(p.opacity) || 0.8,
    fontSize: Number(p.fontSize) || 17,
    speedScale: Number(p.speedScale) || 1.2,
    density: Number(p.density) || 0.6,
    blockWords: Array.isArray(p.blockWords) ? p.blockWords : [],
  });
  $('#btnQuickDmToggle')?.classList.toggle('active', Boolean(state.settings.danmakuEnabled));
}

function renderDanmakuBlockTags() {
  const host = $('#dmBlockTags');
  const words = Array.isArray(state.danmakuPrefs?.blockWords) ? state.danmakuPrefs.blockWords : [];
  const cnt = $('#dmBlockCount');
  if (cnt) cnt.textContent = String(words.length);
  if (!host) return;
  host.innerHTML = words.length
    ? words
        .map(
          (w, idx) =>
            `<span class="dm-block-chip">${esc(w)}<button type="button" data-del-dm-word="${idx}" aria-label="移除">×</button></span>`
        )
        .join('')
    : '<span class="purify-sub-hint">暂无本地屏蔽词</span>';
  $$('[data-del-dm-word]', host).forEach((b) => {
    b.addEventListener('click', (e) => {
      e.stopPropagation();
      state.danmakuPrefs.blockWords.splice(Number(b.dataset.delDmWord), 1);
      saveDanmakuPrefs();
      applyDanmakuPrefsToEngine();
      renderDanmakuBlockTags();
    });
  });
}

function syncDanmakuSettingsUi() {
  const p = { ...DM_DEFAULT_PREFS, ...(state.danmakuPrefs || {}) };
  const on = Boolean(state.settings.danmakuEnabled);
  if ($('#toggleDanmakuChk')) $('#toggleDanmakuChk').checked = on;
  $('#btnQuickDmToggle')?.classList.toggle('active', on);
  if ($('#dmTypeScroll')) $('#dmTypeScroll').checked = p.showScroll !== false;
  if ($('#dmTypeTop')) $('#dmTypeTop').checked = p.showTop !== false;
  if ($('#dmTypeBottom')) $('#dmTypeBottom').checked = p.showBottom !== false;
  if ($('#dmAreaRange')) $('#dmAreaRange').value = String(p.areaRatio);
  if ($('#dmAreaVal')) $('#dmAreaVal').textContent = `${Math.round(p.areaRatio * 100)}%`;
  if ($('#dmOpacityRange')) $('#dmOpacityRange').value = String(p.opacity);
  if ($('#dmOpacityVal')) $('#dmOpacityVal').textContent = `${Math.round(p.opacity * 100)}%`;
  if ($('#dmSizeRange')) $('#dmSizeRange').value = String(p.fontSize);
  if ($('#dmSizeVal')) $('#dmSizeVal').textContent = dmSizeLabel(p.fontSize);
  if ($('#dmSpeedRange')) $('#dmSpeedRange').value = String(p.speedScale);
  if ($('#dmSpeedVal')) $('#dmSpeedVal').textContent = dmSpeedLabel(p.speedScale);
  if ($('#dmDensityRange')) $('#dmDensityRange').value = String(p.density);
  if ($('#dmDensityVal')) $('#dmDensityVal').textContent = dmDensityLabel(p.density);
  renderDanmakuBlockTags();
}

function bindLocalDanmakuPopover() {
  const toggleDm = (on) => {
    updateSettings({ danmakuEnabled: Boolean(on) }, true);
    applyDanmakuPrefsToEngine();
    syncDanmakuSettingsUi();
    showGestureToast(on ? '弹幕已开启' : '弹幕已关闭', 900);
  };
  $('#btnQuickDmToggle')?.addEventListener('click', (e) => {
    e.stopPropagation();
    toggleDm(!state.settings.danmakuEnabled);
  });
  $('#toggleDanmakuChk')?.addEventListener('change', (e) => toggleDm(e.target.checked));

  const bindType = (id, key) => {
    $(id)?.addEventListener('change', (e) => {
      state.danmakuPrefs[key] = Boolean(e.target.checked);
      saveDanmakuPrefs();
      applyDanmakuPrefsToEngine();
      resetPopoverIdleTimer();
    });
  };
  bindType('#dmTypeScroll', 'showScroll');
  bindType('#dmTypeTop', 'showTop');
  bindType('#dmTypeBottom', 'showBottom');

  const bindRange = (id, key, fmt, valId) => {
    $(id)?.addEventListener('input', (e) => {
      const v = Number(e.target.value);
      state.danmakuPrefs[key] = v;
      const el = $(valId);
      if (el) el.textContent = fmt(v);
      applyDanmakuPrefsToEngine();
      resetPopoverIdleTimer();
    });
    $(id)?.addEventListener('change', () => saveDanmakuPrefs());
  };
  bindRange('#dmAreaRange', 'areaRatio', (v) => `${Math.round(v * 100)}%`, '#dmAreaVal');
  bindRange('#dmOpacityRange', 'opacity', (v) => `${Math.round(v * 100)}%`, '#dmOpacityVal');
  bindRange('#dmSizeRange', 'fontSize', dmSizeLabel, '#dmSizeVal');
  bindRange('#dmSpeedRange', 'speedScale', dmSpeedLabel, '#dmSpeedVal');
  bindRange('#dmDensityRange', 'density', dmDensityLabel, '#dmDensityVal');

  $('#btnDmClearScreen')?.addEventListener('click', (e) => {
    e.stopPropagation();
    danmaku.clearScreen();
    showGestureToast('已清空当前屏幕弹幕', 950);
  });
  $('#btnDmReset')?.addEventListener('click', (e) => {
    e.stopPropagation();
    const keepWords = state.danmakuPrefs?.blockWords || [];
    state.danmakuPrefs = { ...DM_DEFAULT_PREFS, blockWords: keepWords };
    saveDanmakuPrefs();
    applyDanmakuPrefsToEngine();
    syncDanmakuSettingsUi();
    showGestureToast('弹幕设置已恢复默认', 1000);
  });
  $('#btnDmBlockToggle')?.addEventListener('click', (e) => {
    e.stopPropagation();
    $('#dmBlockPanel')?.classList.toggle('hidden');
    resetPopoverIdleTimer();
  });
  const addBlockWord = () => {
    const inp = $('#dmBlockInput');
    const w = (inp?.value || '').trim();
    if (!w) return;
    const list = Array.isArray(state.danmakuPrefs.blockWords) ? state.danmakuPrefs.blockWords : [];
    if (!list.includes(w)) {
      list.push(w);
      state.danmakuPrefs.blockWords = list.slice(0, 40);
      saveDanmakuPrefs();
      applyDanmakuPrefsToEngine();
      renderDanmakuBlockTags();
    }
    inp.value = '';
    resetPopoverIdleTimer();
  };
  $('#btnDmBlockAdd')?.addEventListener('click', (e) => {
    e.stopPropagation();
    addBlockWord();
  });
  $('#dmBlockInput')?.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      addBlockWord();
    }
  });
}

function bindSkipIntroOutroPopover() {
  $('#toggleSkipIntroOutro')?.addEventListener('change', (e) => {
    const on = Boolean(e.target.checked);
    updateSettings({ autoSkipIntro: on }, true);
    syncSkipPopoverUi();
    showGestureToast(on ? '已开启自动跳过片头/片尾' : '已关闭自动跳过片头/片尾', 1100);
  });
  $('#skipIntroRange')?.addEventListener('input', (e) => {
    const sec = Number(e.target.value) || 0;
    if ($('#skipIntroRangeVal')) $('#skipIntroRangeVal').textContent = formatSkipRangeVal(sec, false);
    resetPopoverIdleTimer();
  });
  $('#skipIntroRange')?.addEventListener('change', (e) => {
    const sec = saveIntroEndSec(Number(e.target.value) || 0);
    if (sec > 0 && !state.settings.autoSkipIntro) updateSettings({ autoSkipIntro: true }, true);
    syncSkipPopoverUi();
    showGestureToast(sec > 0 ? `本剧片头设为 ${formatTime(sec)}` : '已关闭本剧片头跳过', 1100);
  });
  $('#skipOutroRange')?.addEventListener('input', (e) => {
    const sec = Number(e.target.value) || 0;
    if ($('#skipOutroRangeVal')) $('#skipOutroRangeVal').textContent = formatSkipRangeVal(sec, true);
    resetPopoverIdleTimer();
  });
  $('#skipOutroRange')?.addEventListener('change', (e) => {
    const sec = saveOutroSec(Number(e.target.value) || 0);
    if (sec > 0 && !state.settings.autoSkipIntro) updateSettings({ autoSkipIntro: true }, true);
    syncSkipPopoverUi();
    showGestureToast(sec > 0 ? `本剧片尾倒数 ${formatTime(sec)} 自动切下集` : '已关闭本剧片尾跳过', 1100);
  });
  $('#btnSkipIntroNow')?.addEventListener('click', (e) => {
    e.stopPropagation();
    const cur = Math.round(getActivePlaybackTime() || 0);
    if (cur <= 0) {
      showGestureToast('请先播放到片头结束处再点击', 1300);
      return;
    }
    const sec = saveIntroEndSec(cur);
    if (sec > 0 && !state.settings.autoSkipIntro) updateSettings({ autoSkipIntro: true }, true);
    syncSkipPopoverUi();
    showGestureToast(`已将当前进度 ${formatTime(sec)} 设为本剧片头`, 1400);
  });
  $('#btnSkipOutroNow')?.addEventListener('click', (e) => {
    e.stopPropagation();
    const cur = getActivePlaybackTime() || 0;
    const dur = getActivePlaybackDuration() || 0;
    const rem = Math.round(dur - cur);
    if (dur <= 30 || rem <= 0) {
      showGestureToast('请先播放到片尾开始处再点击', 1300);
      return;
    }
    const sec = saveOutroSec(rem);
    if (sec > 0 && !state.settings.autoSkipIntro) updateSettings({ autoSkipIntro: true }, true);
    syncSkipPopoverUi();
    showGestureToast(`已将片尾倒数 ${formatTime(sec)} 设为自动切集`, 1400);
  });
  $('#btnSkipReset')?.addEventListener('click', (e) => {
    e.stopPropagation();
    const key = getIntroSeriesKey(state.player.detail?.item);
    if (key) {
      delete state.introMarks[key];
      delete state.outroMarks[key];
      saveLocalJson('cinema_intro_marks_v1', state.introMarks);
      saveLocalJson('cinema_outro_marks_v1', state.outroMarks);
    }
    syncSkipPopoverUi();
    showGestureToast('已恢复默认片头/片尾设置', 1100);
  });
}

function clearPlayerSleepTimer() {
  if (state.player.sleepTimerId) {
    clearTimeout(state.player.sleepTimerId);
    state.player.sleepTimerId = null;
  }
  state.player.sleepMode = '0';
  syncMoreToolsUi();
}

function setPlayerSleepTimer(mode) {
  if (state.player.sleepTimerId) {
    clearTimeout(state.player.sleepTimerId);
    state.player.sleepTimerId = null;
  }
  state.player.sleepMode = String(mode || '0');
  if (state.player.sleepMode === '0') {
    showGestureToast('定时关闭已取消', 1000);
  } else if (state.player.sleepMode === 'episode') {
    showGestureToast('已设定：播完本集后自动暂停', 1400);
  } else {
    const mins = Number(state.player.sleepMode) || 15;
    state.player.sleepTimerId = setTimeout(() => {
      state.player.sleepTimerId = null;
      state.player.sleepMode = '0';
      if (state.player.open && (!videoEl.paused||ownedCardRuntime?.isPreciseHolding())) {
        if(!ownedCardRuntime?.onPlayPauseIntent())videoEl.pause();
        showGestureToast(`定时关闭：已播放 ${mins} 分钟并自动暂停`, 2600);
      }
      syncMoreToolsUi();
    }, mins * 60 * 1000);
    showGestureToast(`已设定：${mins} 分钟后自动暂停`, 1400);
  }
  syncMoreToolsUi();
}

let brightnessOsdTimer = null;

function showBrightnessOsd(val) {
  const pct = clampPlayerBrightness(val);
  const osd = $('#brightnessOsd');
  const fill = $('#brightnessOsdFill');
  const lbl = $('#brightnessOsdPct');
  if (fill) fill.style.width = `${((pct-50)/80)*100}%`;
  if (lbl) lbl.textContent = `${pct}%`;
  if (osd) osd.classList.add('is-visible');
  clearTimeout(brightnessOsdTimer);
  brightnessOsdTimer = setTimeout(() => osd?.classList.remove('is-visible'), 900);
}

function clampPlayerBrightness(pct) {
  const n=Number(pct ?? 100);
  return Math.max(50, Math.min(130, Number.isFinite(n) ? Math.round(n) : 100));
}

function clampNativeBrightnessOffset(raw) {
  const n=Number(raw);
  return Number.isFinite(n)?Math.max(-50,Math.min(30,Math.round(n))):0;
}
function nativeBrightnessOffsetLabel(offset) {
  return Number.isInteger(offset)?`原生 ${offset>0?'+':''}${offset}`:'原生未确认';
}
function getPlayerBrightnessInfo() {
  const pct=clampPlayerBrightness(state.player.brightnessPct);
  if(!mpvRemote.isActive())return {mode:'software',pct,value:pct,min:50,max:130,supported:true,display:`${pct}%`,hint:'仅调整播放画面，不改变系统亮度'};
  const observed=mpvRemote.getState();
  const supported=Boolean(observed?.nativeBrightnessSupported&&Number.isInteger(observed.effectiveNativeBrightnessOffset));
  const offset=supported?observed.effectiveNativeBrightnessOffset:0;
  const pending=supported&&observed.nativeBrightnessPending===true;
  return {mode:'native',pct,value:pending?clampNativeBrightnessOffset(observed.requestedNativeBrightnessOffset):offset,min:-50,max:30,supported,pending,
    display:supported?nativeBrightnessOffsetLabel(offset)+(pending?' · 确认中':''):'原生不可调',
    hint:supported?'原生画面校正 -50～+30；0 为中性。不改变系统亮度。':'当前原生视频输出/HDR 的亮度校正未确认'};
}
function syncPlayerBrightnessUi() {
  const info=getPlayerBrightnessInfo();
  for(const range of [$('#moreBrightnessRange'),$('#mMoreBrightnessRange')]){
    if(!range)continue;
    if(range.min!==String(info.min))range.min=String(info.min);
    if(range.max!==String(info.max))range.max=String(info.max);
    if(range.value!==String(info.value))range.value=String(info.value);
    if(range.disabled!==!info.supported)range.disabled=!info.supported;
    if(range.getAttribute('aria-disabled')!==String(!info.supported))range.setAttribute('aria-disabled',String(!info.supported));
    if(range.getAttribute('aria-valuetext')!==info.display)range.setAttribute('aria-valuetext',info.display);
    if(range.title!==info.hint)range.title=info.hint;
  }
  for(const label of [$('#moreBrightnessVal'),$('#mMoreBrightnessVal')])if(label&&label.textContent!==info.display)label.textContent=info.display;
  const hint=$('[data-m-brightness-hint]');if(hint&&hint.textContent!==info.hint)hint.textContent=info.hint;
}
async function setNativePlayerBrightness(raw) {
  if(!mpvRemote.isActive())return {ok:false,error:'native_not_active'};
  const observed=mpvRemote.getState();
  if(!observed.nativeBrightnessSupported||!Number.isInteger(observed.effectiveNativeBrightnessOffset)){
    syncPlayerBrightnessUi();return {ok:false,error:'native_brightness_unavailable'};
  }
  const res=await mpvRemote.setNativeBrightnessOffset(clampNativeBrightnessOffset(raw));
  syncPlayerBrightnessUi();
  if(!res?.ok&&!res?.stale&&!res?.pending)showGestureToast('原生亮度未确认生效，已恢复确认值',1200);
  return res;
}
function showNativeBrightnessOsd(offset) {
  if(!Number.isInteger(offset))return;
  const osd=$('#brightnessOsd'),fill=$('#brightnessOsdFill'),lbl=$('#brightnessOsdPct');
  if(fill)fill.style.width=`${((offset+50)/80)*100}%`;
  if(lbl)lbl.textContent=nativeBrightnessOffsetLabel(offset);
  osd?.classList.add('is-visible');
  clearTimeout(brightnessOsdTimer);
  brightnessOsdTimer=setTimeout(()=>osd?.classList.remove('is-visible'),900);
}

function getMobileCssColorFilter() {
  if (!isTouchPlayerShell()) return '';
  if (webgl.active && webgl.needsWebGL()) return '';
  const lut = state.player.enhancement?.lut || 'none';
  if (lut === 'cinema_vivid') return 'contrast(1.10) saturate(1.28)';
  if (lut === 'anime_clear') return 'contrast(1.06) saturate(1.36) brightness(1.03)';
  if (lut === 'night_warm') return 'sepia(0.28) saturate(0.95) brightness(0.96)';
  return '';
}

function applyPlayerBrightness(pct) {
  const clamped=clampPlayerBrightness(pct);
  state.player.brightnessPct=clamped;
  const brightPart=clamped===100?'':`brightness(${(clamped/100).toFixed(2)})`;
  const colorPart=getMobileCssColorFilter();
  const videoFilter=[brightPart,colorPart].filter(Boolean).join(' ');
  if(videoEl&&videoEl.style.filter!==videoFilter)videoEl.style.filter=videoFilter;
  for(const el of [webglCanvas,webcodecsCanvas]){
    if(el&&el.style.filter!==brightPart)el.style.filter=brightPart;
  }
  syncPlayerBrightnessUi();
  return clamped;
}

function syncMoreToolsUi() {
  const mode = String(state.player.sleepMode || '0');
  $$('#moreSleepRow [data-sleep]').forEach((b) => b.classList.toggle('active', b.dataset.sleep === mode));
  const lbl = mode === '0' ? '关闭' : mode === 'episode' ? '播完本集' : `${mode} 分钟`;
  if ($('#moreSleepStatus')) $('#moreSleepStatus').textContent = lbl;
  const boostOn = Boolean(state.player.volumeBoostOn);
  if ($('#toggleVolumeBoost')) $('#toggleVolumeBoost').checked = boostOn;
  syncPlayerBrightnessUi();
  if ($('#moreDecodeSummary')) {
    $('#moreDecodeSummary').textContent = `${DECODE_ROUTE_LABELS[state.player.decodeRoute || 'auto'] || '智能最优'} ›`;
  }
}

function bindMoreToolsPopover() {
  state.player.volumeBoostOn = Boolean(uiPrefs.volumeBoostOn);
  audioDsp.setVolumeBoost(state.player.volumeBoostOn ? 1.5 : 1.0);
  $$('#moreSleepRow [data-sleep]').forEach((btn) => {
    btn.addEventListener('click', (e) => {
      e.stopPropagation();
      setPlayerSleepTimer(btn.dataset.sleep);
      resetPopoverIdleTimer();
    });
  });
  $('#moreBrightnessRange')?.addEventListener('input', (e) => {
    if(mpvRemote.isActive()){
      setNativePlayerBrightness(Number(e.target.value)).catch(()=>syncPlayerBrightnessUi());
      resetPopoverIdleTimer();return;
    }
    applyPlayerBrightness(Number(e.target.value));
    resetPopoverIdleTimer();
  });
  $('#toggleVolumeBoost')?.addEventListener('change', (e) => {
    const on = Boolean(e.target.checked);
    state.player.volumeBoostOn = on;
    saveUiPrefs({ volumeBoostOn: on });
    audioDsp.setVolumeBoost(on ? 1.5 : 1.0);
    showGestureToast(on ? '已开启音量增强 150%（动态防破音）' : '已恢复标准音量 100%', 1200);
  });
  $('#btnMoreCleanScreen')?.addEventListener('click', (e) => {
    e.stopPropagation();
    closeAllPopovers();
    danmaku.clearScreen();
    applyTheaterSideState(false);
    $('#playerStage')?.classList.add('hud-hidden');
    showGestureToast('已清屏 · 轻点画面恢复控制栏', 1000);
  });
  $('#btnMorePurify')?.addEventListener('click', (e) => {
    e.stopPropagation();
    togglePopover('purify');
  });
  $('#btnMoreDecode')?.addEventListener('click', (e) => {
    e.stopPropagation();
    togglePopover('decode');
  });
  $('#btnPurifyBackMore')?.addEventListener('click', (e) => {
    e.stopPropagation();
    togglePopover('more');
  });
  $('#btnDecodeBackMore')?.addEventListener('click', (e) => {
    e.stopPropagation();
    togglePopover('more');
  });
}

function applyTheaterSideState(open) {
  const ov = $('#playerOverlay');
  if (!ov) return;
  const isIpad = document.body.classList.contains('biro-ipad');
  const allow = !document.body.classList.contains('biro-mobile') && (!isIpad || (window.innerWidth || 0) >= 960) && Boolean(open);
  ov.classList.toggle('side-open', allow);
  state.player.theaterSideOpen = allow;
  if (allow) renderTheaterSidePanel();
  if (isIpad) refreshMobilePlayerUi();
}

function toggleTheaterSidePanel(force) {
  const next = typeof force === 'boolean' ? force : !state.player.theaterSideOpen;
  saveUiPrefs({ theaterSideOpen: next });
  applyTheaterSideState(next);
}

function getSideRecommendations(curItem) {
  const pool = [];
  const normTitle = (t) => String(t || '').trim().toLowerCase().replace(/\s+/g, '');
  const seenIds = new Set([curItem?.id].filter(Boolean));
  const seenTitles = new Set([normTitle(curItem?.title)].filter(Boolean));
  const addList = (arr, matchKind = true) => {
    if (!Array.isArray(arr)) return;
    for (const c of arr) {
      const nt = normTitle(c?.title);
      if (!c?.id || seenIds.has(c.id) || (nt && seenTitles.has(nt))) continue;
      if (!(c.poster_url || c.backdrop_url)) continue;
      if (matchKind && curItem?.kind && curItem.kind !== 'all' && c.kind && c.kind !== curItem.kind) continue;
      seenIds.add(c.id);
      if (nt) seenTitles.add(nt);
      pool.push(c);
      if (pool.length >= 9) return;
    }
  };
  addList(state.catalog?.items, true);
  if (pool.length < 9 && state.discover) {
    const d = state.discover;
    const byKind = {
      series: [d.series, d.hot_all],
      anime: [d.cn_anime, d.jp_anime, d.anime, d.hot_all],
      movie: [d.movies, d.hot_all],
      variety: [d.variety, d.hot_all],
    };
    const preferred = byKind[curItem?.kind] || [d.hot_all, d.series, d.movies, d.cn_anime, d.jp_anime];
    preferred.forEach((arr) => addList(arr, true));
    if (pool.length < 9) {
      [d.hot_all, d.series, d.cn_anime, d.jp_anime, d.movies, d.variety].forEach((arr) => addList(arr, false));
    }
  }
  return pool.slice(0, 9);
}

function renderTheaterSidePanel() {
  const detail = state.player.detail;
  const item = detail?.item;
  if (!item) return;

  const titleEl = $('#sidePanelTitle');
  if (titleEl) titleEl.textContent = item.title || '正在播放';

  const tagsEl = $('#sidePanelTags');
  if (tagsEl) {
    const ratingNum = Number(item.rating);
    const score = Number.isFinite(ratingNum) && ratingNum > 0
      ? `<span class="side-score-tag">★ ${ratingNum.toFixed(1)}</span>`
      : '';
    const pills = [KIND_LABELS[item.kind] || '', item.region || item.area || '', item.year || '', ...(Array.isArray(item.genres) ? item.genres.slice(0, 2) : [])]
      .filter(Boolean)
      .slice(0, 5)
      .map((t) => `<span class="side-meta-tag">${esc(String(t))}</span>`)
      .join('');
    tagsEl.innerHTML = score + pills;
  }

  const synEl = $('#sidePanelSynopsis');
  if (synEl) {
    synEl.textContent = item.overview || item.summary || item.description || '暂无简介信息';
  }

  const favBtn = $('#sideFavBtn');
  if (favBtn) {
    const fav = isFavorited(item.id);
    favBtn.classList.toggle('active', fav);
    favBtn.textContent = fav ? '★ 已收藏' : '☆ 收藏';
  }

  // Segmented 30-episode grid
  const eps = detail.episodes || [];
  const epSec = $('#sideEpSection');
  const rangesEl = $('#sideEpRanges');
  const gridEl = $('#sideEpGrid');
  const headingEl = $('#sideEpHeading');
  const sortBtn = $('#sideEpSortBtn');
  if (epSec && gridEl) {
    epSec.classList.toggle('hidden', eps.length === 0);
    if (eps.length > 0) {
      const PAGE = 30;
      const ordered = state.player.epReverse ? eps.map((e, i) => ({ ep: e, origIdx: i })).reverse() : eps.map((e, i) => ({ ep: e, origIdx: i }));
      const totalPages = Math.max(1, Math.ceil(ordered.length / PAGE));
      if (state.player.sideEpPage == null) {
        const curPos = ordered.findIndex((x) => x.origIdx === state.player.episodeIdx);
        state.player.sideEpPage = curPos >= 0 ? Math.floor(curPos / PAGE) : 0;
      }
      const page = Math.max(0, Math.min(totalPages - 1, state.player.sideEpPage));
      state.player.sideEpPage = page;
      if (headingEl) headingEl.textContent = `选集 (${eps.length})`;
      if (sortBtn) sortBtn.textContent = state.player.epReverse ? '倒序 ↓' : '正序 ↑';

      if (rangesEl) {
        if (totalPages > 1) {
          rangesEl.classList.remove('hidden');
          rangesEl.innerHTML = Array.from({ length: totalPages }, (_, pi) => {
            const sIdx = pi * PAGE;
            const eIdx = Math.min(ordered.length - 1, sIdx + PAGE - 1);
            const a = ordered[sIdx]?.ep?.episode ?? sIdx + 1;
            const b = ordered[eIdx]?.ep?.episode ?? eIdx + 1;
            return `<button class="side-ep-range-pill ${pi === page ? 'active' : ''}" data-side-ep-page="${pi}" aria-selected="${pi === page ? 'true' : 'false'}" type="button">${a}-${b}</button>`;
          }).join('');
          $$('[data-side-ep-page]', rangesEl).forEach((b) => {
            b.addEventListener('click', (e) => {
              e.stopPropagation();
              state.player.sideEpPage = Number(b.dataset.sideEpPage);
              renderTheaterSidePanel();
            });
          });
          const activeRangeBtn = rangesEl.querySelector('.side-ep-range-pill.active');
          if (activeRangeBtn) {
            requestAnimationFrame(() => {
              activeRangeBtn.scrollIntoView({ behavior: 'smooth', inline: 'center', block: 'nearest' });
            });
          }
        } else {
          rangesEl.classList.add('hidden');
          rangesEl.innerHTML = '';
        }
      }

      const slice = ordered.slice(page * PAGE, (page + 1) * PAGE);
      gridEl.innerHTML = slice
        .map(({ ep, origIdx }) => {
          const active = origIdx === state.player.episodeIdx;
          const label = Number(ep.episode)>0?String(ep.episode):String(ep.title||'未标注').replace(/^第|集$/g,'').slice(0,6);
          return `<button class="side-ep-tile ${active ? 'active' : ''}" data-side-ep-idx="${origIdx}" title="${esc(ep.title || `第 ${label} 集`)}" type="button"><span>${esc(label)}</span>${active ? '<i class="side-eq-bars" aria-hidden="true"><b></b><b></b><b></b></i>' : ''}</button>`;
        })
        .join('');
      $$('[data-side-ep-idx]', gridEl).forEach((b) => {
        b.addEventListener('click', (e) => {
          e.stopPropagation();
          const idx = Number(b.dataset.sideEpIdx);
          if (idx === state.player.episodeIdx) return;
          persistPlaybackProgress();
          const prevStream = getActiveEpisodeStreams()[state.player.streamIdx] || null;
          state.player.episodeIdx = idx;
          state.player.streamIdx = findPreferredStreamIndex(getActiveEpisodeStreams(), prevStream);
          state.player.failoverTried = 0;
          state.player.autoSkippedIntro = false;
          state.player.autoSkippedOutro = false;
          updatePlayerHeader();
          populateQualityMenu();
          populateEpisodesMenu();
          loadActiveStream(0, { manualLine: Boolean(prevStream) });
        });
      });
    }
  }

  // 3-column "更多精彩" local catalog recommendations
  const recSec = $('#sideRecSection');
  const recGrid = $('#sideRecGrid');
  if (recSec && recGrid) {
    const recs = getSideRecommendations(item);
    recSec.classList.toggle('hidden', recs.length === 0);
    if (recs.length) {
      recGrid.innerHTML = recs
        .map((c) => {
          const src = imgProxy(c.poster_url || c.backdrop_url || '', { w: 260 });
          const epLbl = c.episodeLabel || c.episode_label || '';
          return `
          <button class="side-rec-card" data-side-rec-id="${esc(c.id)}" data-side-rec-kind="${esc(c.kind || 'all')}" type="button">
            <div class="side-rec-poster">
              <img src="${esc(src)}" alt="${esc(c.title)}" loading="lazy" />
              ${epLbl ? `<span class="side-rec-badge">${esc(epLbl)}</span>` : ''}
            </div>
            <div class="side-rec-title">${esc(c.title)}</div>
          </button>`;
        })
        .join('');
      $$('[data-side-rec-id]', recGrid).forEach((btn) => {
        btn.addEventListener('click', async (e) => {
          e.stopPropagation();
          const id = btn.dataset.sideRecId;
          const kind = btn.dataset.sideRecKind || 'all';
          if (isPlayerWindow()) {
            // Keep the player window playing: jump straight to the recommended title inside the same window.
            quickPlay(kind, id);
            return;
          }
          await closePlayer();
          openDetail(kind, id);
        });
      });
    }
  }
}

function bindTheaterSidePanel() {
  $('#playerSideHandle')?.addEventListener('click', (e) => {
    e.stopPropagation();
    toggleTheaterSidePanel();
  });
  $('#sideSynopsisBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    const body = $('#sidePanelSynopsis');
    if (!body) return;
    const hidden = body.classList.toggle('hidden');
    $('#sideSynopsisBtn').textContent = hidden ? '简介 ▾' : '简介 ▴';
  });
  $('#sideFavBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    const item = state.player.detail?.item;
    if (!item) return;
    const added = toggleFavorite(item);
    renderTheaterSidePanel();
    showGestureToast(added ? '已加入收藏' : '已取消收藏', 1000);
  });
  $('#sideLineBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    togglePopover('quality');
  });
  $('#sidePurifyBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    togglePopover('purify');
  });
  $('#sideEpSortBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    state.player.epReverse = !state.player.epReverse;
    state.player.sideEpPage = 0;
    saveUiPrefs({ playerEpReverse: state.player.epReverse });
    populateEpisodesMenu();
    renderTheaterSidePanel();
  });
}

// ==================== Bind Player & Global Controls ====================

function handlePlaybackEnded() {
    const cur = getActivePlaybackTime();
    const dur = getActivePlaybackDuration();
    // Prevent premature AirPlay disconnects from triggering an infinite auto-next-episode loop.
    if (isAirPlayWirelessActive() && (dur <= 0 || cur < Math.max(0, dur - 15))) {
      const now = Date.now();
      if (now - (state.player._airplayLastFailAt || 0) < 20000) {
        state.player._airplayFailCount = (state.player._airplayFailCount || 0) + 1;
      } else {
        state.player._airplayFailCount = 1;
      }
      state.player._airplayLastFailAt = now;
      clearPlaybackWatchdogs();
      playerLoadingUi.ready(state.player.streamLoadId);
      showToast('AirPlay 投屏连接中断，已停止自动连播；可在投屏中切换「代理中转」或使用屏幕镜像', 4200);
      return;
    }
    queueEpisodeProgress(playbackSession.adTimeline ? dur : cur, dur, true);
    if (state.player.sleepMode === 'episode') {
      clearPlayerSleepTimer();
      showGestureToast('定时关闭：本集播放完毕已停止', 2400);
      return;
    }
    const eps = state.player.detail?.episodes || [];
    if (state.settings.autoPlayNext && state.player.episodeIdx + 1 < eps.length) {
      advanceToNextEpisode({ auto: true });
    }
}

function bindPlayerControls() {
  bindOwnedCardRuntime();
  const stage = $('#playerStage');
  $$('#videoFitRow [data-player-fit]').forEach(btn=>btn.addEventListener('click',e=>{
    e.stopPropagation();setVideoFitMode(btn.dataset.playerFit);
  }));
  applyVideoFitToRenderers();

  videoEl.addEventListener('playing', () => {
    if (isWebCodecsActive() || isEmbeddedNativeActive()) return;
    if (!currentPlayback(state.player.streamLoadId)) return;
    if (!state.platform?.isIos && state.player.enhancement?.audio_dsp && state.player.enhancement.audio_dsp !== 'native') {
      audioDsp.setProfile(state.player.enhancement.audio_dsp);
    }
    waitForBrowserFrame(state.player.streamLoadId);
    syncPlayPauseIcons();
    syncEnhancementUi();
    bumpHud();
  });
  videoEl.addEventListener('pause', () => {
    if (playerLoadingUi.getState().phase === 'ready') clearPlaybackWatchdogs();
    syncPlayPauseIcons();
    stage.classList.remove('hud-hidden');
  });
  const handleAirPlayWirelessChange = () => {
    const wireless = Boolean(
      videoEl.webkitCurrentPlaybackTargetIsWireless === true ||
      videoEl.webkitPresentationMode === 'external-display'
    );
    state.player.airplayWireless = wireless;
    if (wireless) {
      webgl.setZeroCopyBypass(true);
      if (webglCanvas) webglCanvas.style.opacity = '0';
      clearPlaybackWatchdogs();
      if (state.player.open) {
        playerLoadingUi.ready(state.player.streamLoadId);
        // If user connected AirPlay via iOS Control Center while on Hls.js MSE or 127.0.0.1 loopback proxy,
        // automatically switch <video> to a TV-reachable URL so AirPlay plays video instead of blue-screen audio!
        if (state.player.hls || isLoopbackOrRelativeMediaUrl(videoEl.currentSrc || videoEl.src)) {
          switchVideoToAirPlaySource({
            useProxy: Boolean(state.player._castPreferProxy),
            fromUserAction: false,
          }).catch(() => {});
        }
      }
    } else {
      webgl.setZeroCopyBypass(false);
      syncEnhancementUi();
    }
  };
  videoEl.addEventListener('webkitcurrentplaybacktargetiswirelesschanged', handleAirPlayWirelessChange);
  videoEl.addEventListener('webkitpresentationmodechanged', handleAirPlayWirelessChange);

  videoEl.addEventListener('waiting', () => {
    if (!state.player.open || isWebCodecsActive() || isEmbeddedNativeActive() || videoEl.seeking || videoEl.paused) return;
    if (isAirPlayWirelessActive()) return;
    if (!state.player._stallActive) state.player.stallCount = (state.player.stallCount || 0) + 1;
    state.player._stallActive = true;
    if (!currentPlayback(state.player.streamLoadId)) return;
    playerLoadingUi.begin(state.player.streamLoadId, { phase: 'buffering', timeoutMs: 20000 });
    armPlaybackStallWatchdog();
  });
  videoEl.addEventListener('stalled', () => {
    if (!state.player.open || isWebCodecsActive() || isEmbeddedNativeActive() || videoEl.seeking || videoEl.paused) return;
    if (isAirPlayWirelessActive()) return;
    if (!state.player._stallActive) state.player.stallCount = (state.player.stallCount || 0) + 1;
    state.player._stallActive = true;
    armPlaybackStallWatchdog();
  });
  videoEl.addEventListener('canplay', () => {
    if (currentPlayback(state.player.streamLoadId)) waitForBrowserFrame(state.player.streamLoadId);
  });
  // Generation-specific native/HLS error handlers own recovery; the global media listener must not race them.
  videoEl.addEventListener('ended', () => {
    if (!state.player.open || isWebCodecsActive() || isEmbeddedNativeActive()) return;
    handlePlaybackEnded();
  });
  videoEl.addEventListener('timeupdate', () => {
    if (!state.player.open || state.player.isDraggingSeek || isWebCodecsActive() || isEmbeddedNativeActive()) return;
    const cur = playbackSession.fromLocalTime(Number(videoEl.currentTime));
    const dur = getActivePlaybackDuration();
    if (state.player._browserFirstFrameGeneration !== state.player.streamLoadId) return;
    if (playbackSession.phase === 'resolving' && cur + 0.15 < playbackSession.positionSec) return;
    playbackSession.confirm(state.player.streamLoadId, cur, videoEl.paused ? 'paused' : 'playing');
    $('#timeCurrent').textContent = formatTime(cur);
    $('#timeTotal').textContent = formatTime(dur);
    if (isTouchPlayerShell()) {
      const mc = $('#mTimeCurrent');
      const mt = $('#mTimeTotal');
      if (mc) mc.textContent = formatTime(cur);
      if (mt) mt.textContent = formatTime(dur);
    }
    if (dur > 0) {
      const pct = Math.max(0, Math.min(100, (cur / dur) * 100));
      $('#seekPlayed').style.width = `${pct}%`;
      $('#seekThumb').style.left = `${pct}%`;
      if (videoEl.buffered.length > 0) {
        const bEnd = playbackSession.fromLocalTime(videoEl.buffered.end(videoEl.buffered.length - 1));
        $('#seekBuffered').style.width = `${Math.min(100, (bEnd / dur) * 100)}%`;
      }
      syncPipProgressUi(cur, dur, pct);
    }

    const introEnd = getIntroEndSec(state.player.detail?.item, dur);
    const inIntro = introEnd > 10 && dur > introEnd + 45 && cur >= 2 && cur < introEnd - 1.5;
    const skipWrap = $('#skipIntroWrap');
    const skipBtn = $('#skipIntroBtn');
    if (skipBtn && introEnd > 10) {
      skipBtn.textContent = `跳过片头 (${formatTime(introEnd)}) →`;
    }
    if (inIntro && state.settings.autoSkipIntro && !state.player.autoSkippedIntro) {
      state.player.autoSkippedIntro = true;
      const target = Math.min(dur - 2, introEnd);
      seekActivePlayback(target).catch(() => {});
      webgl.dirty = true;
      showGestureToast(`已自动跳过片头至 ${formatTime(target)}`, 1400);
      skipWrap?.classList.add('hidden');
    } else {
      skipWrap?.classList.toggle('hidden', !inIntro || state.player.autoSkippedIntro);
    }

    // Per-series Skip Outro auto-advance
    const outroSec = getOutroSec(state.player.detail?.item);
    const eps = state.player.detail?.episodes || [];
    if (
      state.settings.autoSkipIntro &&
      outroSec >= 5 &&
      dur > outroSec + 60 &&
      cur > 30 &&
      dur - cur <= outroSec &&
      !state.player.autoSkippedOutro
    ) {
      state.player.autoSkippedOutro = true;
      if (state.player.sleepMode === 'episode') {
        clearPlayerSleepTimer();
        if(!ownedCardRuntime?.onPlayPauseIntent())videoEl.pause();
        showGestureToast('定时关闭：本集片尾已停止播放', 2200);
      } else if (state.player.episodeIdx + 1 < eps.length) {
        showGestureToast(`已跳过片尾，自动连播下一集`, 1500);
        advanceToNextEpisode({ auto: true });
      }
    }

    syncPurifyOcrAtCurrentTime(cur, { allowLiveProbe: true });
  });
  videoEl.addEventListener('seeked', () => {
    if (!state.player.open) return;
    webgl.pendingVideoFrame = true;
    webgl.dirty = true;
    if (state.player.isDraggingSeek) return;
    const cur = videoEl.currentTime || 0;
    state.player.purifyLastLiveProbeBucket = -1;
    state.player.purifyReverifyMissCount = 0;
    const hit = syncPurifyOcrAtCurrentTime(cur, { allowLiveProbe: false });
    if (!hit && (state.player.enhancement.purify?.watermark_mode || 'off') !== 'off') {
      runLiveSafetyNetProbe(cur, { force: true });
    }
    if ((state.player.enhancement.purify?.watermark_mode || 'off') !== 'off' && state.player.purifyScanUrl) {
      scheduleNextPurifyStep(140);
    }
  });

  $('#closePlayerBtn')?.addEventListener('click', (e) => {
    e.preventDefault();
    e.stopPropagation();
    forceClosePlayer();
  });
  $('#playerToolsTrigger')?.addEventListener('click', (e) => {
    e.stopPropagation();
    $('#playerToolsFold')?.classList.toggle('is-open');
    bumpHud();
  });
  $('#playerPipBtn')?.addEventListener('click', () => {
    $('#playerToolsFold')?.classList.remove('is-open');
    toggleCinemaPip();
  });
  $('#pipReturnMainBtn')?.addEventListener('click', () => exitCinemaPip({ keepOverlayHidden: false }));
  $('#pipBrowseBgBtn')?.addEventListener('click', minimizePlayerForPipBrowse);
  $('#pipFloatingReturnPill')?.addEventListener('click', () => exitCinemaPip({ keepOverlayHidden: false }));

  // Sync Apple WKWebView/Safari webkitpresentationmodechanged for native iOS/iPadOS PiP
  videoEl.addEventListener('webkitpresentationmodechanged', () => {
    const mode = videoEl.webkitPresentationMode;
    if (mode === 'picture-in-picture') {
      danmaku.setSuspended(true);
      populatePipStageCover();
      $('#playerStage')?.classList.add('is-pip-active');
      $('#pipStageCover')?.classList.remove('hidden');
    } else {
      danmaku.setSuspended(false);
      $('#playerStage')?.classList.remove('is-pip-active');
      $('#pipStageCover')?.classList.add('hidden');
      $('#pipFloatingReturnPill')?.classList.add('hidden');
      if (state.player.suspendedWebglForIosPip) {
        state.player.suspendedWebglForIosPip = false;
        applyEnhancementPipeline();
      }
      bumpHud();
    }
  });

  window.__biroNativePipChanged = async (active, handoffSec, wasPlaying) => {
    const isPip = Boolean(active);
    const hasHandoff = typeof handoffSec === 'number' && Number.isFinite(handoffSec);
    const isIosHandoff = hasHandoff || state.player.iosNativePipPending || state.player.iosNativePipActive;
    if (isIosHandoff && (!state.player.open || state.player.iosNativePipGeneration !== state.player.streamLoadId ||
        !(state.player.iosNativePipPending || state.player.iosNativePipActive))) return;
    document.body.classList.toggle('native-pip-active', isPip);
    danmaku.setSuspended(isPip);
    if (isPip) {
      state.player.iosNativePipPending = false;
      state.player.iosNativePipActive = hasHandoff;
      closeMobileSheet();
      closeAllPopovers();
      if (hasHandoff) {
        populatePipStageCover();
        $('#playerStage')?.classList.add('is-pip-active');
        $('#pipStageCover')?.classList.remove('hidden');
      }
    } else {
      const returningFromIosPip = Boolean(state.player.iosNativePipActive || state.player.iosNativePipPending);
      state.player.iosNativePipPending = false;
      state.player.iosNativePipActive = false;
      $('#playerStage')?.classList.remove('is-pip-active');
      $('#pipStageCover')?.classList.add('hidden');
      $('#pipFloatingReturnPill')?.classList.add('hidden');
      if (returningFromIosPip && state.player.open && videoEl) {
        const resumeLoadId=state.player.streamLoadId;
        const resumeVideo=videoEl;
        let handoffOk=true;
        if (hasHandoff && handoffSec>=0) {
          const target=Math.min(handoffSec,Math.max(0,(getActivePlaybackDuration()||handoffSec+1)-0.5));
          let timer;
          try {
            handoffOk=await Promise.race([Promise.resolve(seekActivePlayback(target)).then(async ok=>{
              if(ok===false || resumeLoadId!==state.player.streamLoadId) return false;
              if (resumeVideo.seeking) await new Promise(resolve=>{
                const done=()=>{resumeVideo.removeEventListener('seeked',done);resolve();};
                resumeVideo.addEventListener('seeked',done,{once:true});setTimeout(done,1300);
              });
              return resumeLoadId===state.player.streamLoadId && !resumeVideo.seeking && Math.abs(getActivePlaybackTime()-target)<1.0;
            }),new Promise(resolve=>{timer=setTimeout(()=>resolve(false),2200);})]);
          }catch{handoffOk=false;}finally{clearTimeout(timer);}
        }
        if (!state.player.open || resumeLoadId!==state.player.streamLoadId || resumeVideo!==videoEl) return;
        if (handoffOk && wasPlaying!==false) resumeVideo.play?.().catch(()=>{});
        else if (!handoffOk) showGestureToast('画中画返回位置未确认，请点击继续',2000);
      }
      if (state.player.suspendedWebglForIosPip) {
        state.player.suspendedWebglForIosPip = false;
        applyEnhancementPipeline();
      }
      bumpHud();
    }
  };

  window.addEventListener('biro-pip-request-result', event => {
    if (event.detail?.accepted === false) showGestureToast('系统未允许画中画请求', 1800);
  });
  // Sync legacy native <video> PiP events too (guarantees ZERO background danmaku & luxury cover!)
  videoEl.addEventListener('enterpictureinpicture', () => {
    if (state.player.pipWin) return; // Document PiP handles its own UI
    danmaku.setSuspended(true);
    populatePipStageCover();
    $('#playerStage')?.classList.add('is-pip-active');
    $('#pipStageCover')?.classList.remove('hidden');
  });
  videoEl.addEventListener('leavepictureinpicture', () => {
    if (state.player.pipWin) return;
    danmaku.setSuspended(false);
    $('#playerStage')?.classList.remove('is-pip-active');
    $('#pipStageCover')?.classList.add('hidden');
    $('#pipFloatingReturnPill')?.classList.add('hidden');
    if (state.player.open && $('#playerOverlay')?.classList.contains('hidden')) {
      $('#playerOverlay').classList.remove('hidden');
      syncBodyModalLock();
    }
    bumpHud();
  });

  $('#playerCastBtn')?.addEventListener('click', () => {
    $('#playerToolsFold')?.classList.remove('is-open');
    openCastModal(state.player.detail?.item);
  });

  $('#playPauseBtn')?.addEventListener('click', () => togglePlayPause(true));
  $('#nextEpBtn')?.addEventListener('click', () => advanceToNextEpisode({ auto: false }));
  $('#skipBackBtn')?.addEventListener('click', () => seekBy(-10));
  $('#skipFwdBtn')?.addEventListener('click', () => seekBy(10));
  $('#fullscreenBtn')?.addEventListener('click', toggleFullscreen);
  $('#skipIntroBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    const dur = getActivePlaybackDuration();
    const introEnd = getIntroEndSec(state.player.detail?.item, dur) || 90;
    const target = dur > 0 ? Math.min(dur - 2, introEnd) : introEnd;
    state.player.autoSkippedIntro = true;
    if (isEmbeddedNativeActive()) {
      mpvRemote.seekAbsolute(target).catch(() => {});
    } else {
      seekActivePlayback(target).catch(() => {});
      webgl.dirty = true;
    }
    $('#skipIntroWrap')?.classList.add('hidden');
    showGestureToast(`已跳过片头至 ${formatTime(target)}`, 1200);
  });
  $('#skipCalMinus')?.addEventListener('click', (e) => {
    e.stopPropagation();
    const curEnd = getIntroEndSec(state.player.detail?.item, getActivePlaybackDuration()) || 90;
    const next = saveIntroEndSec(curEnd - 5);
    showGestureToast(`本剧片头结束调整为 ${formatTime(next)}`, 1200);
  });
  $('#skipCalPlus')?.addEventListener('click', (e) => {
    e.stopPropagation();
    const curEnd = getIntroEndSec(state.player.detail?.item, getActivePlaybackDuration()) || 90;
    const next = saveIntroEndSec(curEnd + 5);
    showGestureToast(`本剧片头结束调整为 ${formatTime(next)}`, 1200);
  });
  $('#skipCalMark')?.addEventListener('click', (e) => {
    e.stopPropagation();
    const t = saveIntroEndSec(Math.max(10, Math.round(getActivePlaybackTime())));
    state.player.autoSkippedIntro = true;
    $('#skipIntroWrap')?.classList.add('hidden');
    showGestureToast(`已记住本剧片头结束于 ${formatTime(t)}，后续集数自动生效`, 1800);
  });

  $('#playerEpSortBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    state.player.epReverse = !state.player.epReverse;
    saveUiPrefs({ playerEpReverse: state.player.epReverse });
    state.player.epPage = 0;
    populateEpisodesMenu();
    resetPopoverIdleTimer();
  });

  // Decode route switcher (multi-engine 4K hardware/software auto-router) & enrich lines
  state.player.decodeRoute = normalizeDecodeRouteKey(uiPrefs.decodeRoute || 'auto');
  $$('#decodeRouteSegRow [data-decode-route]').forEach((btn) => {
    btn.addEventListener('click', (e) => {
      e.stopPropagation();if(btn.disabled)return;
      setDecodeRoute(btn.dataset.decodeRoute, { applyNow: true });
      resetPopoverIdleTimer();
    });
  });
  $('#btnEnrichMoreLines')?.addEventListener('click', (e) => {
    e.stopPropagation();
    enrichActiveDetailLines();
    resetPopoverIdleTimer();
  });
  $('#playerEmptyRetryBtn')?.addEventListener('click', async (e) => {
    e.stopPropagation();
    if (state.player.transportFailure && retryCurrentPlayback(false)) return;
    state.player.streamLoadId = playbackSession.begin(0);
    playerLoadingUi.begin(state.player.streamLoadId, { phase: 'resolving', timeoutMs: 40000, resetDeadline: true });
    const target = state.player.emptyRescueTarget || {
      kind: state.player.detail?.item?.kind || 'movie',
      id: state.player.detail?.item?.id || '',
      title: state.player.detail?.item?.title || '',
    };
    const seq = state.player.quickPlaySeq;
    const loadId = state.player.streamLoadId;
    const rescued = await runInPlayerDeepEnrich({ ...target, seq, loadId });
    if (!state.player.open || seq !== state.player.quickPlaySeq || loadId !== state.player.streamLoadId) return;
    if (rescued) {
      const last=rescued.episodes?.length?await readAiShortLastWatched(rescued):getLastWatchedEpisode(rescued.item.id);
      if (!state.player.open || seq !== state.player.quickPlaySeq || loadId !== state.player.streamLoadId) return;
      const startEp = last && rescued.episodes?.length ? Math.max(0, Math.min(last.epIdx, rescued.episodes.length - 1)) : 0;
      launchPlayer(rescued, 0, startEp);
    } else {
      showPlayerEmptyState({
        ...target,
        reason: '再次全网深度检索后仍未匹配到可用正片源，可尝试点击「搜网盘 / 磁力」手动选择。',
      });
    }
  });
  $('#playerEmptySearchBtn')?.addEventListener('click', async (e) => {
    e.stopPropagation();
    const targetId = state.player.emptyRescueTarget?.id || state.player.detail?.item?.id;
    if (isAiShortId(targetId)) return;
    const q = state.player.emptyRescueTarget?.title || state.player.detail?.item?.title || '';
    await closePlayer();
    if (isPlayerWindow()) {
      desktopIpc('open_search_in_main', { payload: q });
      return;
    }
    openSearchIsland(q);
  });
  $('#playerEmptyBackBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    forceClosePlayer();
  });
  window.addEventListener('focus', () => {
    if (isWindowsDesktop() && state.player.open) {
      fetchAiStatus().catch(() => {});
    }
  });
  bindPlayerExtrasControls();
  Promise.all([probeCodecCapabilities(), fetchHwDecodeMatrix()]).then(() => syncDecodeRouteUi());

  videoEl.volume = Number.isFinite(Number(uiPrefs.volume)) ? Math.max(0, Math.min(1, Number(uiPrefs.volume))) : 0.85;
  videoEl.muted = Boolean(uiPrefs.muted);
  syncVolumeIcons();
  $('#muteBtn')?.addEventListener('click', () => {
    videoEl.muted = !videoEl.muted;
    if (!videoEl.muted && videoEl.volume <= 0.01) videoEl.volume = 0.5;
    if (isEmbeddedNativeActive()) {
      mpvRemote.setVolume(Math.round(videoEl.volume * 100)).catch(() => {});
      mpvRemote.setMuted(videoEl.muted).catch(() => {});
    }
    saveUiPrefs({ volume: videoEl.volume, muted: videoEl.muted });
    syncVolumeIcons({ expandControl: true, showOsd: true });
    bumpHud();
  });
  $('#volumeSlider')?.addEventListener('input', (e) => {
    const v = Number(e.target.value);
    videoEl.volume = v;
    videoEl.muted = v <= 0.001;
    if (isEmbeddedNativeActive()) {
      mpvRemote.setVolume(Math.round(v * 100)).catch(() => {});
      mpvRemote.setMuted(videoEl.muted).catch(() => {});
    }
    saveUiPrefs({ volume: v, muted: videoEl.muted });
    syncVolumeIcons({ expandControl: true, showOsd: false });
    bumpHud();
  });

  // Smooth mouse-wheel volume control on volume widget AND on video stage!
  $('#volGroup')?.addEventListener(
    'wheel',
    (e) => {
      e.preventDefault();
      e.stopPropagation();
      adjustVolumeBy(e.deltaY < 0 ? 0.05 : -0.05, { expandControl: true, showOsd: true });
    },
    { passive: false }
  );
  stage.addEventListener(
    'wheel',
    (e) => {
      if (!state.player.open) return;
      // Preserve normal scrolling inside open popovers (episode grid, lines, etc.)
      if (e.composedPath().some((n) => n?.classList?.contains('player-popover'))) {
        resetPopoverIdleTimer();
        return;
      }
      e.preventDefault();
      adjustVolumeBy(e.deltaY < 0 ? 0.05 : -0.05, { expandControl: true, showOsd: true });
    },
    { passive: false }
  );

  $$('[data-open-popover]').forEach((btn) => {
    btn.addEventListener('click', (e) => {
      e.stopPropagation();
      togglePopover(btn.dataset.openPopover);
    });
  });

  $$('#speedMenuList .pop-menu-item').forEach((item) => {
    item.addEventListener('click', (e) => {
      e.stopPropagation();
      resetPopoverIdleTimer();
      const r = Number(item.dataset.rate);
      videoEl.playbackRate = r;
      if (isEmbeddedNativeActive()) mpvRemote.setSpeed(r).catch(() => {});
      saveUiPrefs({ playbackRate: r });
      $$('#speedMenuList .pop-menu-item').forEach((x) => x.classList.toggle('active', x === item));
      $('#btnPopoverSpeed').textContent = r === 1 ? '倍速' : `${r}×`;
      showGestureToast(`播放倍速 ${r}×`, 900);
    });
  });

  // Curated 4-Tier Super-Resolution (关闭 | 轻量通用 | 实拍影院 | 动漫专线 | 旗舰 AI)
  // Strict pack gating on Windows Desktop: NEVER silently fake higher-tier engines without their pack!
  $$('#srIntentRow [data-sr-intent]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const intent = btn.dataset.srIntent;
      const isWinDesk = isWindowsDesktop() && !isTouchPlayerShell();
      const ai = state.aiStatus || {};
      if (isWinDesk && (intent === 'cinema' || intent === 'anime') && !ai.mpv_gpu_ready) {
        promptRequiredPack('native-mpv-gpu', intent === 'anime' ? '动漫专线超分 (Anime4K L)' : '实拍影院超分 (ArtCNN / RTX VSR)');
        return;
      }
      if (isWinDesk && intent === 'flagship') {
        const reason = flagshipUnavailableReason(state.settings.flagshipModel, ai);
        if (reason) {
          if (reason === 'hardware') showGestureToast('当前硬件不满足旗舰模型要求', 1600);
          else promptRequiredPack(reason, '所选旗舰 AI 超分 (SPAN / APISR / AnimeJaNai)');
          return;
        }
      }
      const targetMode = resolveSrIntentToMode(intent);
      if (!targetMode) {
        showGestureToast('所选旗舰模型未就绪；保留当前实际画质模式', 1800);
        return;
      }
      const gate=getAdvancedModeState('super_res',targetMode);
      if(!gate.enabled){
        if (gate.needPack) promptRequiredPack(gate.needPack, SR_LABELS[targetMode] || intent, gate.reason || '');
        else showGestureToast(gate.reason||'当前硬件或片源暂不支持此画质模式',2100);
        syncEnhancementUi();
        return;
      }
      state.player._advancedDefaultDeferred=false;
      state.player.enhancement.super_res = targetMode;
      applyEnhancementPipeline();
      updateSettings({ defaultSuperRes: targetMode }, true);
      const labelMap = {
        off: 'AI 超分已关闭',
        fsr: '已请求轻量通用（FSR EASU）',
        cinema: `已请求实拍影院（${SR_LABELS[targetMode] || targetMode}）`,
        anime: `已请求动漫专线（${SR_LABELS[targetMode] || targetMode}）`,
        flagship: `已请求旗舰 AI（${SR_LABELS[targetMode] || targetMode}）`,
      };
      showGestureToast(labelMap[intent] || `已请求 ${SR_LABELS[targetMode] || targetMode}`, 1600);
    });
  });

  // Exact advanced requests, independent of high-level automatic intent.
  $$('#advancedSrModeRow [data-sr-mode]').forEach(b=>b.addEventListener('click',()=>requestAdvancedMode('super_res',b.dataset.srMode)));
  $$('#advancedInterpModeRow [data-interp-mode]').forEach(b=>b.addEventListener('click',()=>requestAdvancedMode('interp',b.dataset.interpMode)));
  $('#advancedModeRetryBtn')?.addEventListener('click',()=>retryAdvancedModes());

  // Compact Collapsed Engine Tuning (旗舰模型 + 推理后端)
  $$('#flagshipModelRow [data-flagship-model]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const nextModel = normalizeFlagshipModel(btn.dataset.flagshipModel);
      const reason = isWindowsDesktop() && !isTouchPlayerShell() ? flagshipUnavailableReason(nextModel) : '';
      if (reason && reason !== 'hardware' && nextModel !== 'auto') {
        promptRequiredPack(reason, btn.textContent || '旗舰 AI 模型');
        return;
      }
      if (reason === 'hardware' && nextModel !== 'auto') {
        showGestureToast('当前显卡不满足 ≥6GB 独立显卡要求', 1800);
        return;
      }
      state.settings.flagshipModel = nextModel;
      updateSettings({ flagshipModel: nextModel }, true);
      const wantsFlagship = mapSrModeToIntent(state.player.enhancement.super_res) === 'flagship' || nextModel !== 'auto';
      if (wantsFlagship) {
        const target = reason ? null : resolveSrIntentToMode('flagship');
        if (!target) {
          syncEnhancementUi();
          showGestureToast('所选模型尚未就绪，已保留选择', 1800);
          return;
        }
        const gate=getAdvancedModeState('super_res',target);
        if(!gate.enabled){
          syncEnhancementUi();
          if (gate.needPack) promptRequiredPack(gate.needPack, btn.textContent || '旗舰 AI 模型', gate.reason || '');
          else showGestureToast(gate.reason||'该模型暂不可用',2100);
          return;
        }
        state.player._advancedDefaultDeferred=false;
        state.player.enhancement.super_res = target;
        applyEnhancementPipeline();
      } else {
        syncEnhancementUi();
      }
      showGestureToast(`旗舰模型已设：${btn.textContent}`, 1400);
    });
  });

  $$('#vsBackendRow [data-vs-backend]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const nextBackend = btn.dataset.vsBackend || 'auto';
      if (nextBackend === 'tensorrt' && isWindowsDesktop() && !isTouchPlayerShell() && !state.aiStatus?.tensorrt_ready) {
        promptRequiredPack('nvidia-tensorrt-pro', 'NVIDIA TensorRT FP16 旗舰加速');
        return;
      }
      state.settings.vsBackend = nextBackend;
      updateSettings({ vsBackend: nextBackend }, true);
      applyEnhancementPipeline();
      showGestureToast(`推理后端：${btn.textContent}`, 1400);
    });
  });

  // Each translation is opt-in; unaccepted work never sends text online.
  $('#btnCancelWhisperJob')?.addEventListener('click', () => cancelActiveWhisper(true));
  $$('#whisperSubActions [data-whisper-mode]').forEach(btn => {
    btn.addEventListener('click', async e => {
      e.stopPropagation();
      cancelActiveWhisper();
      const jobGeneration = whisperGeneration;
      const loadId = state.player.streamLoadId;
      const mediaId = state.player.detail?.item?.id;
      const episodeIdx = state.player.episodeIdx;
      const current = () => jobGeneration === whisperGeneration && loadId === state.player.streamLoadId &&
        state.player.open && mediaId === state.player.detail?.item?.id && episodeIdx === state.player.episodeIdx;
      const mode = btn.dataset.whisperMode || 'original';
      const consent = $('#whisperOnlineConsent');
      if (mode !== 'original' && consent && !consent.checked) {
        consent.checked = true;
      }
      const allowOnline = mode !== 'original' && Boolean(consent ? consent.checked : true);
      const active = getActiveEpisodeStreams()[state.player.streamIdx] || getActiveEpisodeStreams()[0];
      let streamUrl = '';
      for (const v of [active?._resolvedRawProxyUrl,active?.raw_proxy_url,active?._resolvedProxyUrl,state.player.activeStreamUrl]) {
        if (!v) continue;
        try {
          const u=new URL(v,window.location.href);
          if(u.origin===window.location.origin && !u.username && !u.password && /^\/api\/media\/[a-f0-9]{64}$/.test(u.pathname)) {streamUrl=u.pathname;break;}
        }catch{}
      }
      if (!streamUrl) { showToast('请先等待视频起播后再生成 AI 字幕'); return; }
      const status = $('#whisperSubStatus');
      if (status) status.textContent = '正在安全核验本地字幕组件…';
      $('#btnCancelWhisperJob')?.classList.remove('hidden');
      try {
        // Full trusted executable/model verification can exceed the default API
        // timeout. Never automatically retry a job-creation request. If the user
        // cancelled meanwhile, the late receipt below cancels its exact job id.
        const res = await apiPost('/api/subtitles/whisper/start', {
          stream_url: streamUrl, start_sec: Math.max(0, Math.floor(getActivePlaybackTime())),
          duration_sec: 120, mode, language: 'auto', allow_online_translation: allowOnline
        }, {timeoutMs:120000,retries:0});
        const id = res?.job?.job_id;
        if (!current()) { if (id) apiPost('/api/subtitles/whisper/cancel', { job_id: id }).catch(() => {}); return; }
        if (!res?.ok || !id) {
          $('#btnCancelWhisperJob')?.classList.add('hidden');
          if (status) status.textContent = '未就绪';
          if (res?.need_pack) promptRequiredPack(res.need_pack, 'Whisper 本地字幕', res.error || '');
          else showToast(res?.error || '启动 Whisper 字幕失败', 3600);
          return;
        }
        activeWhisperJob = id;
        $('#btnCancelWhisperJob')?.classList.remove('hidden');
        let pollFailures = 0;
        const poll = async () => {
          if (!current() || id !== activeWhisperJob) return;
          try {
            const response = await apiGet('/api/subtitles/whisper/status/' + encodeURIComponent(id));
            if (!current() || id !== activeWhisperJob) return;
            const job = response?.job;
            if (!job) { cancelActiveWhisper(); if (status) status.textContent = '状态未知'; return; }
            pollFailures = 0;
            if (status) status.textContent = whisperPresentation(job).status;
            if (job.status === 'completed' && job.vtt) {
              const presented = whisperPresentation(job);
              const label = presented.label;
              await subtitleCtrl.loadVttText(label, job.vtt, { language: presented.language || 'und' });
              if (!current() || id !== activeWhisperJob) return;
              if (mpvRemote.isActive()) await mpvRemote.addSubtitleUrl('/api/subtitles/whisper/vtt/' + encodeURIComponent(id), label);
              if (!current()) return;
              activeWhisperJob = null;
              $('#btnCancelWhisperJob')?.classList.add('hidden');
              if (status) status.textContent = presented.status;
              syncTracksUi();
              return;
            }
            if (job.status === 'failed' || job.status === 'cancelled') {
              activeWhisperJob = null;
              $('#btnCancelWhisperJob')?.classList.add('hidden');
              if (status) status.textContent = job.status === 'cancelled' ? '已取消' : '失败';
              if (job.status === 'failed') showToast(job.error || job.message || 'Whisper 生成失败', 3600);
              return;
            }
            whisperPollTimer = setTimeout(poll, 1600);
          } catch(err) {
            if (!current()) return;
            if (++pollFailures >= 3) { cancelActiveWhisper(); if (status) status.textContent = '状态读取连续失败'; return; }
            whisperPollTimer = setTimeout(poll, 2500);
            if (status) status.textContent = '状态读取失败，等待重试';
          }
        };
        whisperPollTimer = setTimeout(poll, 1000);
      } catch(err) {
        if (!current()) return;
        $('#btnCancelWhisperJob')?.classList.add('hidden');
        if (status) status.textContent = '未能确认字幕任务';
        showToast('AI 字幕请求异常：' + (err?.message || err), 3000);
      }
    });
  });

  // Single-Toggle HDR (100% seamless live toggle)
  $('#toggleHdrSimple')?.addEventListener('change', (e) => {
    const on = Boolean(e.target.checked);
    const hasNativeRtx = Boolean(
      (webgl.isNvidiaWebGL || state.hardware?.supports_rtx_video) &&
      (!isWindowsDesktop() || state.aiStatus?.mpv_gpu_ready)
    );
    const mode = on ? (hasNativeRtx ? 'rtx_video_hdr' : 'placebo_inverse_hdr') : 'auto_passthrough';
    state.player.enhancement.hdr_mode = mode;
    applyEnhancementPipeline();
    updateSettings({ defaultHdr: mode }, true);
    showGestureToast(on ? `HDR 增强已开启（${HDR_LABELS[mode] || '臻彩 HDR'}）` : 'HDR 增强已关闭', 1400);
    if (on && isWindowsDesktop() && !isTouchPlayerShell() && !state.aiStatus?.mpv_gpu_ready) {
      promptRequiredPack(
        'native-mpv-gpu',
        'RTX HDR 零拷贝增强',
        '当前使用 WebGL2 基础 HDR 兜底；下载「原生 GPU-Next 影院内核包 (~33 MB)」可解锁真 RTX HDR 零拷贝'
      );
    }
  });

  // Independent Motion Interp + Color LUT + Audio DSP inside unified #popoverAi (all 100% instant seamless!)
  $$('#popoverAi .seg-row[data-field]').forEach((row) => {
    const field = row.dataset.field;
    $$('.seg-btn', row).forEach((btn) => {
      btn.addEventListener('click', () => {
        let val = btn.dataset.val;
        if (field === 'audio_dsp') {
          audioDsp.resume();
        }
        if (
          field === 'interp' &&
          isRifeInterpMode(val) &&
          isWindowsDesktop() &&
          !isTouchPlayerShell()
        ) {
          const ai = state.aiStatus || {};
          if (!ai.mpv_gpu_ready) {
            promptRequiredPack(
              'native-mpv-gpu',
              'RIFE 60 帧 AI 光流补帧',
              ai.rife_pack_installed
                ? 'RIFE 补帧包已就绪，请先下载「原生 GPU-Next 影院内核包」以开启 60 帧补帧'
                : '「RIFE 60 帧 AI 光流补帧」需先下载「原生 GPU-Next 影院内核包」与「AI 超分与补帧包」'
            );
            syncEnhancementUi();
            return;
          }
          if (!ai.rife_gpu_ready) {
            promptRequiredPack('ai-sr-rife-dml', 'RIFE 60 帧 AI 光流补帧');
            syncEnhancementUi();
            return;
          }
          if (val === 'rife_lite_half_scale') val = 'rife_v4_25_lite';
        }
        if(field==='interp'){
          const gate=getAdvancedModeState('interp',val);
          if(!gate.enabled){
            if (gate.needPack) promptRequiredPack(gate.needPack, INTERP_LABELS[val] || 'RIFE 60 帧补帧', gate.reason || '');
            else showGestureToast(gate.reason||'当前硬件或片源暂不支持此插帧模式',1800);
            syncEnhancementUi();
            return;
          }
        }
        state.player.enhancement[field] = val;
        applyEnhancementPipeline();
        const settingFieldMap = {
          interp: 'defaultInterp',
          lut: 'defaultLut',
          audio_dsp: 'defaultAudioDsp',
        };
        if (settingFieldMap[field]) {
          updateSettings({ [settingFieldMap[field]]: val }, true);
        }
        const toastMap = {
          interp:
            val === 'off'
              ? '运动补帧已关闭'
              : isRifeInterpMode(val)
                ? `已开启 ${INTERP_LABELS[val] || 'RIFE 60 帧 AI 补帧'}`
                : '已开启影院平滑',
          lut: val === 'none' ? '已恢复原色' : `色彩风格：${LUT_LABELS[val] || val}`,
          audio_dsp: `影院音效：${AUDIO_LABELS[val] || val}`,
        };
        if (toastMap[field]) showGestureToast(toastMap[field], 1500);
      });
    });
  });

  $('#btnLaunchNativeGpuPlayer')?.addEventListener('click', () => {
    launchNativeGpuPlayback();
  });

  $('#srStrengthRange')?.addEventListener('input', (e) => {
    if (e.target.disabled) return;
    const pct = Math.min(150,Math.max(50,Number(e.target.value)||100));
    state.player.enhancement.sr_strength = pct / 100;
    saveUiPrefs({ srStrength: state.player.enhancement.sr_strength });
    const valEl = $('#srStrengthVal');
    if (valEl) valEl.textContent = `${pct}%`;
    if (!isEmbeddedNativeActive()) pushConfigToWebgl(state.player.enhancement);
    resetPopoverIdleTimer();
  });
  $('#srStrengthRange')?.addEventListener('change',(e)=>{
    if (!e.target.disabled && isEmbeddedNativeActive()) applyEnhancementPipeline();
  });

  $('#toggleDeband')?.addEventListener('change', (e) => {
    state.player.enhancement.deband = e.target.checked;
    updateSettings({ defaultDeband: Boolean(e.target.checked) }, true);
    applyEnhancementPipeline();
    showGestureToast(e.target.checked ? '已开启暗场去色带' : '已关闭暗场去色带', 1000);
  });

  $('#toggleSplitCompare')?.addEventListener('change', (e) => {
    const on = e.target.checked;
    state.player.enhancement.split_compare_ratio = on ? state.player.splitRatio : null;
    $('#splitCompareLayer')?.classList.toggle('hidden', !on);
    if (on) updateSplitVisuals(state.player.splitRatio);
    applyEnhancementPipeline();
    if (on) {
      const enh = state.player.enhancement;
      const anyActive =
        enh.super_res !== 'off' ||
        enh.interp !== 'off' ||
        enh.lut !== 'none' ||
        enh.hdr_mode !== 'auto_passthrough' ||
        enh.deband ||
        enh.purify?.watermark_mode !== 'off' ||
        (enh.purify?.fallback_rois?.length || 0) > 0;
      showGestureToast(
        anyActive ? '原画对比已开启 · 左右拖动中线对比差异' : '原画对比已开启 · 选择超分、补帧或画面净化即可实时对比',
        1700
      );
    } else {
      showGestureToast('原画对比已关闭', 900);
    }
  });

  // Lossless Ad & Watermark Purification Popover Bindings
  $('#toggleSplitComparePurify')?.addEventListener('change', (e) => {
    const mainSplit = $('#toggleSplitCompare');
    if (mainSplit) {
      mainSplit.checked = e.target.checked;
      mainSplit.dispatchEvent(new Event('change'));
    }
  });

  $('#togglePurifyHls')?.addEventListener('change', async e => {
    const requested = e.target.checked;
    saveUiPrefs({ cleanHlsAds: requested });
    updateSettings({ scrubM3u8Ads: requested }, true);
    if (!requested) {
      state.player.enhancement.purify.clean_hls_ads = false;
      syncPurifyUi();
      return loadActiveStream(getActivePlaybackTime(), { manualLine: true, forceRaw: true, savedDur: getActivePlaybackDuration(), autoplay: !isActivePlaybackPaused() });
    }
    state.player.enhancement.purify.clean_hls_ads = true;
    const activeStream = currentActiveSource()?.stream;
    const isHlsStream = Boolean(activeStream && (activeStream.format === 'hls' || /\.m3u8(?:[?#]|$)/i.test(String(activeStream.url || ''))));
    if (!isHlsStream) {
      syncPurifyUi();
      showGestureToast('已开启并记忆 HLS 广告过滤（当前为直链，切换 HLS 线路自动生效）', 2000);
      return;
    }
    // Strict custom-owner timeline path when explicitly opted-in; otherwise standard VOD HLS ad-segment filter (with 12% fuse).
    const scope = ownedHlsConsentScope();
    const consent = $('#purifyHlsAuthorizedCurrent');
    if (scope && consent?.checked && !window.Hls) await ensureHlsLoaded();
    if (scope && consent?.checked && canUseAuthorizedHlsTimeline() && (state.player.enhancement.purify?.watermark_mode || 'off') === 'off') {
      consent.checked = false;
      e.target.checked = false;
      await loadActiveStream(getActivePlaybackTime(), { manualLine: true, forcedEngine: 'hls_mse', savedDur: getActivePlaybackDuration(), autoplay: !isActivePlaybackPaused(), hlsCleanScope: scope });
      return;
    }
    syncPurifyUi();
    showGestureToast('已开启并记忆 HLS 插播广告过滤，正在重新载入清洁片单…', 1800);
    await loadActiveStream(getActivePlaybackTime(), { manualLine: true, forceRaw: false, savedDur: getActivePlaybackDuration(), autoplay: !isActivePlaybackPaused() });
  });
  $('#btnReloadRawStream')?.addEventListener('click', async e => {
    e.stopPropagation();
    // One-shot bypass for current line only; does not wipe user's saved global cleanHlsAds preference.
    await loadActiveStream(getActivePlaybackTime(), { manualLine: true, forceRaw: true });
    showGestureToast('本条线路已临时切回原始清单（不影响全局偏好）', 1700);
  });

  $('#btnPurifyCompatOriginal')?.addEventListener('click',()=>beginPurifyCompatOriginal());
  $('#btnPurifyReturnNative')?.addEventListener('click',()=>returnPurifyNativeOriginal());
  syncPurifyCompatRouteUi();
  $('#togglePurifyLetterbox')?.addEventListener('change', async (e) => {
    const on = e.target.checked;
    state.player.enhancement.purify.clean_letterbox_ads = on;
    await updateSettings({ cleanLetterboxAds: on }, true);
    applyEnhancementPipeline();
    showGestureToast(on ? '已请求黑边区域处理' : '已关闭黑边净化', 1200);
  });

  $$('#purifyWmSegRow [data-purify-wm]').forEach((btn) => {
    btn.addEventListener('click', async () => {
      if(playbackSession.adTimeline && btn.dataset.purifyWm!=='off') await loadActiveStream(getActivePlaybackTime(),{manualLine:true,forceRaw:true,savedDur:getActivePlaybackDuration(),autoplay:!isActivePlaybackPaused()});
      const mode = normalizeWatermarkMode(btn.dataset.purifyWm);
      state.player.enhancement.purify.watermark_mode = mode;
      saveUiPrefs({ watermarkMode: mode });
      state.player.purifyLastOcrSig = '';
      state.player.purifyLastCleanRefCanvas = null;
      state.player.purifyReverifyMissCount = 0;
      applyEnhancementPipeline();
      if (mode !== 'off' && !isEmbeddedNativeActive()) {
        const hit = syncPurifyOcrAtCurrentTime(videoEl.currentTime || 0, { allowLiveProbe: true });
        if (!hit) runLiveSafetyNetProbe(videoEl.currentTime || 0, { force: true });
      }
      savePerSeriesPurifyProfile();
      const msg =
        mode === 'off'
          ? '去水印已关闭'
          : mode === 'auto_temporal'
            ? '已开启智能去水印（自动识别并无痕擦除赞助/角标）'
            : '已开启物理逆混合去台标';
      showGestureToast(msg, 1800);
    });
  });

  $('#toggleManualPresenceGate')?.addEventListener('change', (e) => {
    const on = Boolean(e.target.checked);
    state.player.manualPresenceGate = on;
    state.player.enhancement.purify.protect_bottom_subtitles = on;
    saveUiPrefs({ manualPresenceGate: on });
    const rois = state.player.enhancement.purify.fallback_rois || [];
    rois.forEach((r) => {
      r.presence_gated = on;
    });
    applyEnhancementPipeline();
    savePerSeriesPurifyProfile();
    showGestureToast(on ? '已开启底部字幕防误伤保护' : '已关闭底部字幕保护', 1400);
  });

  // A known user-authored layer is never inferred from arbitrary video, nor persisted.
  const currentOwnedLocalAuthority = () => {
    const path=state.player.detail?.item?.local_path;
    const stream=currentActiveSource()?.stream;
    // Mounted remote cards deliberately carry a sentinel, not a local filesystem path.
    // Reject UNC, URL, a stale/remote selected source, and any path differing from the indexed card.
    const drive=typeof path==='string' && /^[A-Za-z]:/.test(path) && [47,92].includes(path.charCodeAt(2));
    const unix=typeof path==='string' && path.charCodeAt(0)===47 && path.charCodeAt(1)!==47;
    return (drive||unix) &&
      stream?.source_kind==='local' && stream.url===path;
  };
  const clearOwnedOverlayPreview = (message='已保留原画') => {
    webgl.clearKnownOwnedOverlay?.();
    const el=$('#purifyKnownOwnedStatus');
    if(el)el.textContent=message;
  };
  $('#btnOwnedOverlayRestore')?.addEventListener('click',()=>{
    clearOwnedDynamicMaskPreview('已切换至手动已知叠层，自动校验已撤销');
    const status=$('#purifyKnownOwnedStatus');
    const say=msg=>{if(status)status.textContent=msg;};
    const owned = $('#purifyKnownOwnedConsent')?.checked === true;
    const p=state.player.enhancement.purify||{};
    if (!owned || !state.player.open || !currentOwnedLocalAuthority()) {
      clearOwnedOverlayPreview('未确认当前本地自有素材；保持原画');return;
    }
    if (isEmbeddedNativeActive() || shouldAutoUseEmbeddedNative() || isWebCodecsActive() || !webgl.active) {
      clearOwnedOverlayPreview('当前引擎不支持此项已知叠层预览；保持原画');return;
    }
    if ((p.watermark_mode||'off')!=='off' || (p.fallback_rois?.length||0)>0) {
      clearOwnedOverlayPreview('请先关闭估计校正及手动区域，避免重复处理；保持原画');return;
    }
    const rect=String($('#purifyKnownOwnedRect')?.value||'').trim().split(/[,，\s]+/).map(Number);
    const alpha=Number($('#purifyKnownOwnedAlpha')?.value)/100;
    const color=String($('#purifyKnownOwnedColor')?.value||'');
    const rgb=/^#[a-f0-9]{6}$/i.test(color)?[1,3,5].map(i=>parseInt(color.slice(i,i+2),16)/255):[];
    const generation=state.player.streamLoadId;
    const source=videoEl?.currentSrc||'';
    const active=()=>currentPlayback(generation) && state.player.open &&
      $('#purifyKnownOwnedConsent')?.checked===true && currentOwnedLocalAuthority() &&
      state.player.enhancement.purify?.watermark_mode==='off' &&
      !(state.player.enhancement.purify?.fallback_rois?.length) &&
      !isEmbeddedNativeActive() && !isWebCodecsActive();
    if(!webgl.setKnownOwnedOverlay?.({authorized:owned,source,rect,alpha,rgb,isCurrent:active})){
      clearOwnedOverlayPreview('参数、字幕保护区域或当前素材不满足条件；保持原画');return;
    }
    webgl.start();
    if(!webgl.running){clearOwnedOverlayPreview('WebGL 初始化未确认；保持原画');return;}
    say('已请求已知叠层逆混合预览；不可行像素保持原画，压缩/色彩域可能有误差');
    setTimeout(()=>{if(active() && webgl.getKnownOwnedOverlay?.()){
      say(webgl.running && webglCanvas?.style.opacity==='1'
        ? '已知叠层预览已进入 WebGL 管线；请原画对比（非无损保证）'
        : 'WebGL 输出尚未确认；原画仍可用');
    }},600);
  });
  $('#btnOwnedOverlayOriginal')?.addEventListener('click',()=>{clearOwnedDynamicMaskPreview();clearOwnedOverlayPreview();});
  $('#btnOwnedMaskStart')?.addEventListener('click',()=>{
    startOwnedDynamicMaskPreview($('#purifyOwnedMaskReference')?.files?.[0],$('#purifyOwnedMaskColor')?.value,$('#purifyOwnedMaskConsent')?.checked===true);
  });
  $('#btnOwnedMaskOriginal')?.addEventListener('click',()=>clearOwnedDynamicMaskPreview());
  document.addEventListener('visibilitychange',()=>{if(document.hidden&&ownedDynamicScope)resetOwnedDynamicMaskPreview();});
  window.addEventListener('pagehide',()=>{if(ownedDynamicScope)resetOwnedDynamicMaskPreview();});
  for(const id of ['purifyOwnedMaskReference','purifyOwnedMaskConsent','purifyOwnedMaskColor'])
    $('#'+id)?.addEventListener('change',()=>clearOwnedDynamicMaskPreview('参考或确认已变化；须重新校验'));
  for(const id of ['purifyKnownOwnedConsent','purifyKnownOwnedRect','purifyKnownOwnedAlpha','purifyKnownOwnedColor']){
    $('#'+id)?.addEventListener('change',()=>clearOwnedOverlayPreview('参数或确认已变化；保持原画，重新预览才生效'));
  }

  $('#btnRecalibrateAlpha')?.addEventListener('click', () => {
    recalibrateAlphaMatte();
  });

  $('#btnPurifyOfflineExport')?.addEventListener('click', () => {
    startPurifyOfflineExport();
  });

  $('#btnPurifyExportCancel')?.addEventListener('click', () => {
    cancelPurifyOfflineExport();
  });

  $('#btnPurifyExportOpenDir')?.addEventListener('click', () => {
    openPurifyExportFolder();
  });

  $('#btnStartRoiDraw')?.addEventListener('click', () => {
    if ((state.player.enhancement.purify.fallback_rois?.length || 0) >= 2) {
      showGestureToast('最多支持 2 处手动框选，请先删除或清空后再画', 1600);
    }
    enterRoiDrawMode();
  });

  $('#btnClearRoiDraw')?.addEventListener('click', () => {
    state.player.enhancement.purify.fallback_rois = [];
    resetAlphaMatteRegion(null);
    applyEnhancementPipeline();
    renderRoiBoxes();
    savePerSeriesPurifyProfile();
    showGestureToast('已清空台标框选区域', 1100);
  });

  $('#roiDoneBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    exitRoiDrawMode();
    savePerSeriesPurifyProfile();
    showGestureToast('台标框选已保存并热传原生 mpv', 1300);
  });
  $('#roiClearLiveBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    state.player.enhancement.purify.fallback_rois = [];
    resetAlphaMatteRegion(null);
    applyEnhancementPipeline();
    renderRoiBoxes();
    savePerSeriesPurifyProfile();
  });

  // Manual ROI drag-to-select normalized strictly against actual video viewport rect!
  const roiLayer = $('#roiDrawLayer');
  const roiPreview = $('#roiPreviewBox');
  let roiDragStart = null;
  roiLayer?.addEventListener('pointerdown', (e) => {
    if ((e.pointerType === 'mouse' && e.button !== 0) || e.target.closest('.roi-draw-banner, .roi-box-del')) return;
    e.preventDefault();
    e.stopPropagation();
    const rois = state.player.enhancement.purify.fallback_rois || [];
    if (rois.length >= 2) {
      showGestureToast('已达到上限 2 处，可点红色 × 删除旧框', 1400);
      return;
    }
    const layerRect = roiLayer.getBoundingClientRect();
    roiDragStart = { x: e.clientX - layerRect.left, y: e.clientY - layerRect.top };
    roiLayer.setPointerCapture(e.pointerId);
    roiPreview.classList.remove('hidden');
    roiPreview.style.left = `${roiDragStart.x}px`;
    roiPreview.style.top = `${roiDragStart.y}px`;
    roiPreview.style.width = '0px';
    roiPreview.style.height = '0px';
  });
  roiLayer?.addEventListener('pointermove', (e) => {
    if (!roiDragStart) return;
    const layerRect = roiLayer.getBoundingClientRect();
    const cx = e.clientX - layerRect.left;
    const cy = e.clientY - layerRect.top;
    const left = Math.min(roiDragStart.x, cx);
    const top = Math.min(roiDragStart.y, cy);
    const width = Math.abs(cx - roiDragStart.x);
    const height = Math.abs(cy - roiDragStart.y);
    roiPreview.style.left = `${left}px`;
    roiPreview.style.top = `${top}px`;
    roiPreview.style.width = `${width}px`;
    roiPreview.style.height = `${height}px`;
  });
  roiLayer?.addEventListener('pointerup', (e) => {
    if (!roiDragStart) return;
    const layerRect = roiLayer.getBoundingClientRect();
    const cx = e.clientX - layerRect.left;
    const cy = e.clientY - layerRect.top;
    const left = Math.min(roiDragStart.x, cx);
    const top = Math.min(roiDragStart.y, cy);
    const width = Math.abs(cx - roiDragStart.x);
    const height = Math.abs(cy - roiDragStart.y);
    roiDragStart = null;
    roiPreview.classList.add('hidden');
    if (width < 18 || height < 12) return;

    const vp = getActiveVideoViewportCssRect();
    if (vp.w < 10 || vp.h < 10) return;
    const nx = Math.max(0, Math.min(0.96, (left - vp.x) / vp.w));
    const ny = Math.max(0, Math.min(0.96, (top - vp.y) / vp.h));
    const nw = Math.max(0.03, Math.min(1.0 - nx, width / vp.w));
    const nh = Math.max(0.03, Math.min(1.0 - ny, height / vp.h));

    const presenceGated = Boolean($('#toggleManualPresenceGate')?.checked ?? state.player.manualPresenceGate ?? true);
    state.player.enhancement.purify.fallback_rois.push({
      x: nx,
      y: ny,
      w: nw,
      h: nh,
      presence_gated: presenceGated,
    });
    resetAlphaMatteRegion([nx, ny, Math.min(1, nx + nw), Math.min(1, ny + nh)]);
    tryLoadCachedAlphaMatte(state.player.purifyAlphaKey, state.player.purifyScanRunId);
    // A manual region is an approximate preview or calibration target, not a claim
    // of physical inverse. Leave the user's current physical mode unchanged.
    applyEnhancementPipeline();
    renderRoiBoxes();
    savePerSeriesPurifyProfile();
  });

  // Local Danmaku Settings (Zero Online Posting) + Skip Intro/Outro + Compact More Tools + Theater Side Panel
  bindLocalDanmakuPopover();
  bindSkipIntroOutroPopover();
  bindMoreToolsPopover();
  bindTheaterSidePanel();

  $('#hintApplyBtn')?.addEventListener('click', () => {
    const h = state.player.currentHint;
    if (h?.recommended_super_res) {
      state.player.enhancement.super_res = h.recommended_super_res;
      applyEnhancementPipeline();
      showGestureToast(`已为你开启 ${SR_LABELS[h.recommended_super_res] || 'AI 超分'}`, 1400);
    }
    $('#oneshotHint').classList.add('hidden');
  });
  $('#hintCloseBtn')?.addEventListener('click', () => {
    const key = state.player.currentHint?.hint_key;
    $('#oneshotHint').classList.add('hidden');
    if (key) apiPost('/api/player/hint/dismiss', { hint_key: key }).catch(() => {});
  });

  const splitHandle = $('#splitHandle');
  splitHandle?.addEventListener('pointerdown', (e) => {
    e.stopPropagation();
    state.player.isDraggingSplit = true;
    splitHandle.setPointerCapture(e.pointerId);
  });
  splitHandle?.addEventListener('pointermove', (e) => {
    if (!state.player.isDraggingSplit) return;
    const rect = stage.getBoundingClientRect();
    updateSplitVisuals((e.clientX - rect.left) / rect.width);
  });
  splitHandle?.addEventListener('pointerup', () => {
    state.player.isDraggingSplit = false;
    bumpHud();
  });

  const previewVideoEl = $('#previewVideo');
  previewVideoEl?.addEventListener('loadedmetadata', () => {
    if (!state.player.open || !state.player.previewAttached) return;
    if (state.player.previewSeekingSec >= 0) {
      const dur = previewVideoEl.duration || videoEl.duration || 0;
      const target =
        dur > 0 ? Math.max(0, Math.min(dur - 0.25, state.player.previewSeekingSec)) : state.player.previewSeekingSec;
      try {
        previewVideoEl.currentTime = target;
      } catch {
        // ignore
      }
    }
  });
  previewVideoEl?.addEventListener('seeked', () => {
    if (!state.player.open || !state.player.previewAttached) return;
    const canvas = $('#seekPreviewCanvas');
    const frame = $('#seekPreviewFrame');
    if (!canvas || !frame) return;
    if (drawVideoFrameToCanvas(previewVideoEl, canvas)) {
      const key = Math.round((previewVideoEl.currentTime || 0) / 2) * 2;
      cachePreviewFrame(key, canvas);
      if (state.player.previewSeekingSec >= 0) {
        const reqKey = Math.round(state.player.previewSeekingSec / 2) * 2;
        if (Math.abs(reqKey - key) <= 4) {
          cachePreviewFrame(reqKey, canvas);
        }
      }
      frame.classList.add('is-ready');
    }
    if (state.player.previewHls) {
      try {
        state.player.previewHls.stopLoad();
      } catch {
        // ignore
      }
    }
  });

  const seekTrack = $('#seekTrack');
  const seekTooltip = $('#seekTooltip');
  const seekTooltipTime = $('#seekTooltipTime');
  const ratioFromEvent = (e) => {
    const rect = seekTrack.getBoundingClientRect();
    const width = Math.max(1, rect.width);
    const xPx = Math.max(0, Math.min(width, e.clientX - rect.left));
    return { r: xPx / width, xPx, width };
  };
  const updateSeekTooltip = (e) => {
    const { r, xPx, width } = ratioFromEvent(e);
    const dur = getActivePlaybackDuration();
    const targetSec = r * dur;
    const clampedLeft = width > 200 ? Math.max(100, Math.min(width - 100, xPx)) : width * 0.5;
    seekTooltip.style.left = `${Math.round(clampedLeft)}px`;
    if (seekTooltipTime) seekTooltipTime.textContent = formatTime(targetSec);
    const noFrame = dur <= 0 || !state.player.previewUrl;
    seekTooltip.classList.toggle('no-frame', noFrame);
    seekTooltip.classList.remove('hidden');
    if (!noFrame) requestSeekPreviewAt(targetSec);
    return r;
  };
  seekTrack?.addEventListener('pointerenter', (e) => {
    if (e.pointerType === 'touch') return;
    state.player.isHoveringSeek = true;
    stage.classList.remove('hud-hidden');
    clearTimeout(state.player.hudTimer);
  });
  seekTrack?.addEventListener('mousemove', (e) => {
    state.player.isHoveringSeek = true;
    stage.classList.remove('hud-hidden');
    clearTimeout(state.player.hudTimer);
    updateSeekTooltip(e);
  });
  seekTrack?.addEventListener('mouseleave', () => {
    state.player.isHoveringSeek = false;
    if (!state.player.isDraggingSeek) {
      seekTooltip.classList.add('hidden');
      clearTimeout(state.player.previewTimer);
      bumpHud();
    }
  });
  seekTrack?.addEventListener('pointerdown', (e) => {
    e.stopPropagation();
    if (e.cancelable) e.preventDefault();
    state.player.pendingResumeSec = 0;
    state.player.isDraggingSeek = true;
    stage.classList.remove('hud-hidden');
    clearTimeout(state.player.hudTimer);
    seekTrack.classList.add('is-dragging');
    seekTrack.setPointerCapture(e.pointerId);
    const r = updateSeekTooltip(e);
    $('#seekPlayed').style.width = `${r * 100}%`;
    $('#seekThumb').style.left = `${r * 100}%`;
    const dur = getActivePlaybackDuration();
    if (dur > 0) {
      const targetSec = r * dur;
      const fmt = formatTime(targetSec);
      $('#timeCurrent').textContent = fmt;
      const mc = $('#mTimeCurrent');
      if (mc) mc.textContent = fmt;
      // The drag UI previews the target; dispatch one seek on pointer release.
    }
  });
  seekTrack?.addEventListener('pointermove', (e) => {
    if (!state.player.isDraggingSeek) return;
    if (e.cancelable) e.preventDefault();
    const r = updateSeekTooltip(e);
    $('#seekPlayed').style.width = `${r * 100}%`;
    $('#seekThumb').style.left = `${r * 100}%`;
    const dur = getActivePlaybackDuration();
    if (dur > 0) {
      const targetSec = r * dur;
      const fmt = formatTime(targetSec);
      $('#timeCurrent').textContent = fmt;
      const mc = $('#mTimeCurrent');
      if (mc) mc.textContent = fmt;
      // Avoid restarting remux/WebCodecs repeatedly while scrubbing.
    }
  });
  const endSeekDrag = (e) => {
    const wasDragging = state.player.isDraggingSeek;
    state.player.isDraggingSeek = false;
    seekTrack.classList.remove('is-dragging');
    seekTooltip.classList.add('hidden');
    clearTimeout(state.player.previewTimer);
    const dur = getActivePlaybackDuration();
    if (wasDragging && dur > 0) {
      if (e) {
        const { r } = ratioFromEvent(e);
        const targetSec = r * dur;
        $('#seekPlayed').style.width = `${r * 100}%`;
        $('#seekThumb').style.left = `${r * 100}%`;
        $('#timeCurrent').textContent = formatTime(targetSec);
        seekActivePlayback(targetSec).catch(() => {});
        if (isEmbeddedNativeActive() || isWebCodecsActive()) { bumpHud(); return; }
      }
      if (isEmbeddedNativeActive()) {
        bumpHud();
        return;
      }
      webgl.pendingVideoFrame = true;
      webgl.dirty = true;
      const cur = videoEl.currentTime || 0;
      state.player.purifyLastLiveProbeBucket = -1;
      state.player.purifyReverifyMissCount = 0;
      const hit = syncPurifyOcrAtCurrentTime(cur, { allowLiveProbe: false });
      const wmMode = state.player.enhancement.purify?.watermark_mode || 'off';
      if (!hit && wmMode !== 'off') {
        runLiveSafetyNetProbe(cur, { force: true });
        scheduleNextPurifyStep(120);
      } else if (wmMode !== 'off' && state.player.purifyScanUrl) {
        scheduleNextPurifyStep(120);
      }
    }
    bumpHud();
  };
  seekTrack?.addEventListener('pointerup', endSeekDrag);
  seekTrack?.addEventListener('pointercancel', () => endSeekDrag(null));

  // Keep HUD steadily visible while pointer is hovering top/bottom controls (never hide mid-interaction!)
  [$('#playerHudTop'), $('#playerHudBottom'), $('#playerToolsFold'), $('#theaterSidePanel')].forEach((hudEl) => {
    hudEl?.addEventListener('pointerenter', (e) => {
      if (e.pointerType === 'touch') return;
      clearTimeout(state.player.hudLeaveTimer);
      state.player.isHoveringHud = true;
      stage.classList.remove('hud-hidden');
      clearTimeout(state.player.hudTimer);
    });
    hudEl?.addEventListener('pointerleave', (e) => {
      if (e.pointerType === 'touch') return;
      state.player.isHoveringHud = false;
      bumpHud();
    });
  });

  // Anti-jitter mouse trigger: require real pointer movement (>= 7px when hidden, >= 3px when shown)
  // OR entering the top/bottom toolbar hot zones so resting mouse vibration never flashes HUD!
  let lastHudMouseX = -9999;
  let lastHudMouseY = -9999;
  stage.addEventListener('mousemove', (e) => {
    if (isTouchPlayerShell()) return;
    clearTimeout(state.player.hudLeaveTimer);
    const dx = e.clientX - lastHudMouseX;
    const dy = e.clientY - lastHudMouseY;
    const dist = Math.hypot(dx, dy);
    const hiddenNow = stage.classList.contains('hud-hidden');
    const rect = stage.getBoundingClientRect();
    const inHotZone =
      e.clientY - rect.top <= 108 ||
      rect.bottom - e.clientY <= 132;
    if (hiddenNow) {
      if (!inHotZone && dist < 7) return;
    } else if (dist < 3) {
      return;
    }
    lastHudMouseX = e.clientX;
    lastHudMouseY = e.clientY;
    bumpHud();
  });
  stage.addEventListener('mouseleave', () => {
    if (isTouchPlayerShell()) return;
    lastHudMouseX = -9999;
    lastHudMouseY = -9999;
    if (!state.player.isDraggingSeek) {
      state.player.isHoveringHud = false;
      state.player.isHoveringSeek = false;
      seekTooltip?.classList.add('hidden');
      clearTimeout(state.player.previewTimer);
    }
    clearTimeout(state.player.hudLeaveTimer);
    if (state.player.open && !isActivePlaybackPaused() && !isPlayerHudBusy()) {
      state.player.hudLeaveTimer = setTimeout(() => {
        if (state.player.open && !isActivePlaybackPaused() && !isPlayerHudBusy()) {
          $('#playerToolsFold')?.classList.remove('is-open');
          stage.classList.add('hud-hidden');
        }
      }, 320);
    }
  });
  // Strictly isolate popover interactions so inner clicks (including innerHTML re-renders!) NEVER bubble to stage!
  $$('.player-popover').forEach((pop) => {
    pop.addEventListener('click', (e) => {
      e.stopPropagation();
      resetPopoverIdleTimer();
    });
    pop.addEventListener('pointerdown', (e) => {
      e.stopPropagation();
      resetPopoverIdleTimer();
    });
    pop.addEventListener('dblclick', (e) => e.stopPropagation());
    pop.addEventListener('mousemove', resetPopoverIdleTimer);
    pop.addEventListener('scroll', resetPopoverIdleTimer, { passive: true });
    pop.addEventListener('input', resetPopoverIdleTimer);
    pop.addEventListener('focusout', resetPopoverIdleTimer);
  });

  const isInsidePlayerChrome = (e) =>
    e.composedPath().some(
      (n) =>
        n?.classList &&
        (n.classList.contains('player-hud-top') ||
          n.classList.contains('player-hud-bottom') ||
          n.classList.contains('player-popover') ||
          n.classList.contains('oneshot-hint') ||
          n.classList.contains('skip-intro-wrap') ||
          n.classList.contains('skip-intro-pill') ||
          n.classList.contains('player-tools-fold') ||
          n.classList.contains('m-player-top-actions') ||
          n.classList.contains('m-player-center') ||
          n.classList.contains('m-player-lock-overlay') ||
          n.classList.contains('m-player-quick-bar') ||
          n.classList.contains('m-popover') ||
          n.classList.contains('m-popover-layer') ||
          n.classList.contains('split-handle'))
    );

  let touchGesture = null;
  let lastTouchTapTs = 0;
  let lastTouchTapX = 0;
  let singleTapTimer = null;
  stage.addEventListener('pointerdown', (e) => {
    if (state.player.roiDrawActive) return;
    if (isMobilePlayerLocked()) {
      if (!e.target?.closest?.('.m-player-lock-overlay')) {
        revealMobileLockOverlay();
      }
      return;
    }
    if (e.button !== 0 || isInsidePlayerChrome(e)) return;
    if (state.player.activePopover) return;

    const isMobileTouch = e.pointerType === 'touch' || isTouchPlayerShell();
    if (isMobileTouch) {
      const rect = stage.getBoundingClientRect();
      if (
        e.clientY - rect.top < 28 ||
        rect.bottom - e.clientY < 24 ||
        e.clientX - rect.left < 22
      ) {
        return;
      }
      touchGesture = {
        id: e.pointerId,
        startX: e.clientX,
        startY: e.clientY,
        mode: null, // 'seek' | 'vol' | 'bright' | 'ignore'
        startTime: getActivePlaybackTime(),
        startVol: (() => {
          // Refresh live OS volume right at gesture start so hardware button changes stay in sync
          if (typeof window.BiroAndroidBridge?.getSystemVolume === 'function') {
            try {
              const s = Number(window.BiroAndroidBridge.getSystemVolume());
              if (Number.isFinite(s) && s >= 0 && s <= 1) state.player.virtualVolume = s;
            } catch {}
          } else if (typeof window.__BIRO_NATIVE__?.setSystemVolume === 'function' || typeof window.BiroIosBridge?.setSystemVolume === 'function') {
            const s = Number(window.__biroSystemVolume);
            if (Number.isFinite(s) && s >= 0 && s <= 1) state.player.virtualVolume = s;
          }
          return getEffectivePlayerVolume();
        })(),
        startBright: clampPlayerBrightness(state.player.brightnessPct),
        startNativeBrightness: mpvRemote.isActive()?mpvRemote.getState().effectiveNativeBrightnessOffset:null,
        wasHudHidden: stage.classList.contains('hud-hidden'),
        moved: false,
        targetSec: getActivePlaybackTime(),
      };
    }

    clearTimeout(state.player.holdTimer);
    if (!isMobilePopoverOpen()) {
      state.player.holdTimer = setTimeout(() => {
        if (touchGesture && touchGesture.moved) return;
        if (!isActivePlaybackPaused()) {
          state.player.isHoldingSpeed = true;
          state.player.suppressNextClick = true;
          state.player.preHoldRate = videoEl.playbackRate;
          videoEl.playbackRate = 2.0;
          if (isEmbeddedNativeActive()) mpvRemote.setSpeed(2.0).catch(() => {});
          $('#speedPill')?.classList.remove('hidden');
          try { window.__BIRO_NATIVE__?.haptic?.('speed'); } catch {}
        }
      }, 420);
    }
  });

  stage.addEventListener('pointermove', (e) => {
    if (!touchGesture || e.pointerId !== touchGesture.id || state.player.isHoldingSpeed) return;
    const dx = e.clientX - touchGesture.startX;
    const dy = e.clientY - touchGesture.startY;
    if (!touchGesture.mode) {
      if (Math.hypot(dx, dy) < 16) return;
      touchGesture.moved = true;
      clearTimeout(state.player.holdTimer);
      const rect = stage.getBoundingClientRect();
      if (Math.abs(dx) > Math.abs(dy) * 1.2) {
        touchGesture.mode = 'seek';
      } else {
        const relX = (touchGesture.startX - rect.left) / Math.max(1, rect.width);
        if (relX < 0.38) touchGesture.mode = 'bright';
        else if (relX > 0.62) touchGesture.mode = 'vol';
        else {
          touchGesture.mode = 'ignore';
          return;
        }
      }
    }
    if (touchGesture.mode === 'ignore') return;
    const rect = stage.getBoundingClientRect();
    if (touchGesture.mode === 'seek') {
      const dur = getActivePlaybackDuration();
      if (dur > 0) {
        const span = Math.min(180, Math.max(45, dur * 0.25));
        const delta = (dx / Math.max(200, rect.width)) * span;
        const target = Math.max(0, Math.min(dur, touchGesture.startTime + delta));
        touchGesture.targetSec = target;
        const osd = $('#touchSeekOsd');
        const tEl = $('#touchSeekTime');
        const dEl = $('#touchSeekDelta');
        if (tEl) tEl.textContent = `${formatTime(target)} / ${formatTime(dur)}`;
        const dRound = Math.round(target - touchGesture.startTime);
        if (dEl) dEl.textContent = `${dRound >= 0 ? '+' : ''}${dRound}s`;
        osd?.classList.add('is-visible');
      }
    } else if (touchGesture.mode === 'vol') {
      const nextVol = Math.max(0, Math.min(1, touchGesture.startVol - dy / Math.max(180, rect.height * 0.55)));
      setEffectivePlayerVolume(nextVol, { showOsd: true, expandControl: false, persist: false });
    } else if (touchGesture.mode === 'bright') {
      if(mpvRemote.isActive()){
        const observed=mpvRemote.getState();
        if(!observed.nativeBrightnessSupported||!Number.isInteger(touchGesture.startNativeBrightness)){
          if(!touchGesture.brightnessUnavailableNotified){
            touchGesture.brightnessUnavailableNotified=true;
            showGestureToast('当前原生视频输出/HDR亮度校正未确认',1200);
          }
          return;
        }
        const desired=clampNativeBrightnessOffset(touchGesture.startNativeBrightness-100*dy/Math.max(180,rect.height*0.55));
        setNativePlayerBrightness(desired).then(res=>{if(res?.ok)showNativeBrightnessOsd(res.effectiveNativeBrightnessOffset);}).catch(()=>{});
        return;
      }
      const pct=applyPlayerBrightness(touchGesture.startBright - 100*dy/Math.max(180, rect.height*0.55));
      showBrightnessOsd(pct);
    }
  });

  const endHoldSpeed = (e) => {
    clearTimeout(state.player.holdTimer);
    if (state.player.isHoldingSpeed) {
      state.player.isHoldingSpeed = false;
      const restoreRate = state.player.preHoldRate || 1;
      videoEl.playbackRate = restoreRate;
      if (isEmbeddedNativeActive()) mpvRemote.setSpeed(restoreRate).catch(() => {});
      $('#speedPill')?.classList.add('hidden');
    }
    if (touchGesture && (!e || e.pointerId === touchGesture.id)) {
      if (touchGesture.moved) {
        state.player.suppressNextClick = true;
        if (touchGesture.mode === 'seek') {
          $('#touchSeekOsd')?.classList.remove('is-visible');
          if (Number.isFinite(touchGesture.targetSec)) {
            seekActivePlayback(touchGesture.targetSec).catch(() => {});
            webgl.dirty = true;
            bumpHud();
          }
        } else if (touchGesture.mode === 'vol') {
          const curVol = getEffectivePlayerVolume();
          saveUiPrefs({ volume: curVol, muted: curVol <= 0.001 });
        }
      } else if (e && (e.pointerType === 'touch' || isTouchPlayerShell()) && !state.player.activePopover) {
        // Mobile tap vs double-tap:
        //  - If floating popover is open -> dismiss popover & keep HUD visible
        //  - If HUD was hidden at tap -> reveal HUD IMMEDIATELY (0ms, zero race with synthetic mousemove!)
        //  - If HUD was visible -> double-tap L/C/R seeks ±10s or toggles play; single tap hides HUD
        state.player.suppressNextClick = true;
        if (isMobilePopoverOpen()) {
          closeMobileSheet();
          bumpHud();
        } else if (touchGesture.wasHudHidden) {
          clearTimeout(singleTapTimer);
          lastTouchTapTs = 0;
          bumpHud();
        } else {
          const now = Date.now();
          const rect = stage.getBoundingClientRect();
          const relX = (e.clientX - rect.left) / Math.max(1, rect.width);
          if (now - lastTouchTapTs < 290 && Math.abs(e.clientX - lastTouchTapX) < 75) {
            clearTimeout(singleTapTimer);
            lastTouchTapTs = 0;
            if (relX < 0.33) seekBy(-10);
            else if (relX > 0.67) seekBy(10);
            else togglePlayPause(true);
          } else {
            lastTouchTapTs = now;
            lastTouchTapX = e.clientX;
            clearTimeout(singleTapTimer);
            singleTapTimer = setTimeout(() => {
              if (!isMobilePopoverOpen() && !videoEl.paused) {
                stage.classList.add('hud-hidden');
              } else if (!isMobilePopoverOpen()) {
                stage.classList.add('hud-hidden');
              }
            }, 240);
          }
        }
      }
      touchGesture = null;
    }
  };
  stage.addEventListener('pointerup', endHoldSpeed);
  stage.addEventListener('pointercancel', endHoldSpeed);

  stage.addEventListener('click', (e) => {
    if (!e.target.closest?.('#playerToolsFold')) {
      $('#playerToolsFold')?.classList.remove('is-open');
    }
    if (state.player.roiDrawActive) return;
    if (isInsidePlayerChrome(e)) return;
    if (isTouchPlayerShell()) return;
    if (state.player.suppressNextClick) {
      state.player.suppressNextClick = false;
      return;
    }
    // First click on video stage while a secondary popover is open ONLY dismisses the popover — NEVER pauses video!
    if (state.player.activePopover) {
      closeAllPopovers();
      return;
    }
    const wasPaused = isActivePlaybackPaused();
    togglePlayPause(true);
    // When resuming from pause, hide HUD promptly so the cinema frame clears cleanly
    if (wasPaused) {
      bumpHud({ delayMs: 1300 });
    }
  });

  stage.addEventListener('dblclick', (e) => {
    if (state.player.roiDrawActive || isTouchPlayerShell()) return;
    if (isInsidePlayerChrome(e)) return;
    if (state.player.activePopover || Date.now() - (state.player.lastPopoverCloseTs || 0) < 380) {
      return;
    }
    const rect = stage.getBoundingClientRect();
    const relX = (e.clientX - rect.left) / Math.max(1, rect.width);
    if (relX < 0.33) seekBy(-10);
    else if (relX > 0.67) seekBy(10);
    else toggleFullscreen();
  });
}

// ==================== Global Event Delegation & Minimal Essential Shortcuts ====================

function bindGlobalEvents() {
  // Strictly block accidental HTML5 image/poster/link ghost dragging site-wide (keeps inputs & explicit drag handles intact)
  document.addEventListener(
    'dragstart',
    (e) => {
      const t = e.target;
      if (!t?.closest?.('input, textarea, [contenteditable="true"], [data-allow-drag]')) {
        e.preventDefault();
      }
    },
    true
  );

  window.addEventListener(
    'scroll',
    () => {
      $('#topNav')?.classList.toggle('scrolled', window.scrollY > 24);
      scheduleScrollChoreography();
    },
    { passive: true }
  );

  window.addEventListener('hashchange', () => {
    if (window.location.hash === AI_SHORT_HASH && state.view !== AI_SHORT_VIEW) {
      setView(AI_SHORT_VIEW);
    } else if (!window.location.hash && state.view === AI_SHORT_VIEW) {
      setView('home');
    }
  });
  bindIpadDockScrub();
  $('#brandBtn')?.addEventListener('click', () => setView('home'));
  $$('#navPill .nav-item').forEach((btn) => {
    btn.addEventListener('click', () => setView(btn.dataset.view));
  });
  $('#openSearchBtn')?.addEventListener('click', () => openSearchIsland());
  $('#openProfileBtn')?.addEventListener('click', () => openProfilePage());

  // Mobile catalog category quick-switcher delegation
  $('#appMain')?.addEventListener('click', (e) => {
    const catBtn = e.target.closest?.('[data-mobile-cat-view]');
    if (catBtn) {
      const targetView = catBtn.dataset.mobileCatView;
      if (targetView) setView(targetView);
    }
  });

  // Hero horizontal touch swipe on mobile / tablet
  let heroSwipeX = null;
  let heroSwipeY = null;
  $('#appMain')?.addEventListener(
    'touchstart',
    (e) => {
      if (!e.target.closest?.('.hero-section') || e.touches.length !== 1) return;
      heroSwipeX = e.touches[0].clientX;
      heroSwipeY = e.touches[0].clientY;
    },
    { passive: true }
  );
  $('#appMain')?.addEventListener(
    'touchend',
    (e) => {
      if (heroSwipeX == null || !e.changedTouches.length) return;
      const dx = e.changedTouches[0].clientX - heroSwipeX;
      const dy = e.changedTouches[0].clientY - heroSwipeY;
      heroSwipeX = null;
      heroSwipeY = null;
      if (Math.abs(dx) > 48 && Math.abs(dx) > Math.abs(dy) * 1.4) {
        const deck = state.heroDeck || [];
        if (deck.length > 1) {
          stepHeroSlide(dx < 0 ? 1 : -1);
        }
      }
    },
    { passive: true }
  );

  // iPhone Dynamic Island 2-Stage Fluid Search bindings
  $('#closeSearchBtn')?.addEventListener('click', closeSearchIsland);
  $('#collapseSearchBtn')?.addEventListener('click', collapseToCompactIsland);
  $('#searchBackdrop')?.addEventListener('click', closeSearchIsland);
  $('#searchBackdrop')?.addEventListener('wheel', (e) => {
    e.preventDefault();
  }, { passive: false });
  $('#searchIsland')?.addEventListener('wheel', (e) => {
    // Allow internal scrollable regions to scroll freely, but never let wheel bleed into the homepage behind the island.
    const scroller = e.target?.closest?.('.island-chip-row.is-history-tags, #searchIdlePicks, .biro-suggest-list, .search-island.is-expanded .search-body');
    if (!scroller) {
      e.preventDefault();
      return;
    }
    if (scroller.classList?.contains('is-history-tags')) return;
    const atTop = scroller.scrollTop <= 0 && e.deltaY < 0;
    const atBottom = scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 1 && e.deltaY > 0;
    if (atTop || atBottom || scroller.scrollHeight <= scroller.clientHeight) {
      e.preventDefault();
    }
  }, { passive: false });
  initSearchSuggestions();
  $('#submitSearchBtn')?.addEventListener('click', () => {
    const q = $('#searchInput')?.value.trim() || '';
    if (q) {
      expandSearchIsland(q,true);
    } else {
      $('#searchInput')?.focus();
      showToast('请输入想看的影视名称或演员');
    }
  });
  $('#clearSearchInputBtn')?.addEventListener('click', () => {
    searchSuggest?.dismiss();
    const input = $('#searchInput');
    if (input) {
      input.value = '';
      input.focus();
    }
    $('#clearSearchInputBtn')?.classList.add('hidden');
    if (state.searchPhase === 'expanded') {
      collapseToCompactIsland();
    }
  });
  $('#searchFilterLqChk')?.addEventListener('change', async (e) => {
    searchSuggest?.dismiss();
    await updateSettings({ filterLowQuality: e.target.checked }, true);
    showToast(e.target.checked ? '已开启低清/枪版自动过滤' : '已关闭低清过滤');
    if (state.searchPhase === 'expanded' && state.searchQuery) executeSearch(state.searchQuery);
    else if (state.searchPhase === 'compact') searchSuggest?.refresh();
  });
  const returnToPredictionForEdit=()=>{
    const input=$('#searchInput');const text=input?.value||'';
    if(state.searchPhase!=='expanded'||!text.trim()||text.trim()===state.searchQuery)return;
    state.searchReqSeq+=1;state.searchLoading=false;state.searchQuery='';state.searchResults=[];state.searchStats=null;state.searchPhase='compact';
    const island=$('#searchIsland'),backdrop=$('#searchBackdrop');
    island?.classList.remove('is-expanded');backdrop?.classList.remove('is-expanded');$('#collapseSearchBtn')?.classList.add('hidden');$('#searchTabsBar')?.classList.add('hidden');
    if(island)applyIslandRect(island,computeCompactIslandRect());
    renderSearchBody();searchSuggest?.refresh();
  };
  $('#searchInput')?.addEventListener('compositionend', returnToPredictionForEdit);
  $('#searchInput')?.addEventListener('input', (e) => {
    const q = e.target.value;
    $('#clearSearchInputBtn')?.classList.toggle('hidden', q.length === 0);
    // In Stage 1 compact island, typing stays cleanly inside the top-right Dynamic Island until Enter / Search!
    // In Stage 2 full screen, clearing the input smoothly reverse-collapses back to Stage 1 compact island.
    if (state.searchPhase === 'expanded' && !q.trim()) {
      clearTimeout(state.searchDebounce);
      collapseToCompactIsland();
    }else if(!e.isComposing)returnToPredictionForEdit();
  });
  $('#searchInput')?.addEventListener('keydown', (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      closeSearchIsland();
    } else if (e.key === 'Enter') {
      e.preventDefault();
      clearTimeout(state.searchDebounce);
      const q = e.target.value.trim();
      if (q) expandSearchIsland(q,true);
    }
  });
  $('#searchTabsBar')?.addEventListener('click', (e) => {
    const btn = e.target.closest('[data-search-tab]');
    if (!btn) return;
    state.searchTab = btn.dataset.searchTab;
    renderSearchTabs();
    renderSearchBody();
  });
  $('#searchBody')?.addEventListener('click', (e) => {
    if (e.target.id === 'clearSearchHistBtn') {
      state.searchHistory = [];
      saveLocalJson('cinema_search_hist_v2', []);
      renderSearchBody();
      return;
    }
    if (e.target.id === 'shuffleSearchIdleBtn') {
      state.searchIdleSeed = (state.searchIdleSeed || 1) + 1;
      searchIdleSnapshot=null;
      renderSearchBody();
      return;
    }
    if (e.target.id === 'searchGoSourcesBtn') {
      closeSearchIsland();
      openProfilePage('vod');
      return;
    }
    if (e.target.id === 'searchGoPanSouBtn') {
      closeSearchIsland();
      openProfilePage('pansou');
      return;
    }
    if (e.target.id === 'searchRetryPanSouBtn') {
      if (state.searchQuery) {
        runProgressiveCloudSearch(state.searchQuery, state.searchReqSeq);
      }
      return;
    }
    const pick = e.target.closest('[data-search-pick]');
    if (pick) {
      const q = pick.dataset.searchPick;
      $('#searchInput').value = q;
      expandSearchIsland(q);
      return;
    }
    const playBtn = e.target.closest('[data-search-play]');
    if (playBtn) {
      e.stopPropagation();
      if (state.searchQuery) pushSearchHistory(state.searchQuery);
      closeSearchIsland();
      quickPlay(playBtn.dataset.kind, playBtn.dataset.searchPlay);
      return;
    }
    const hubPansouRow = e.target.closest('[data-search-hub-pansou]');
    if (hubPansouRow) {
      const hits = state.searchHub?.pansou_hits || [];
      const idx = Number(hubPansouRow.dataset.searchHubPansou);
      const hit = hits[idx];
      if (!hit) return;
      if (state.searchQuery) pushSearchHistory(state.searchQuery);
      closeSearchIsland();
      const ordered = [hit]; // selected exact share, not unrelated title-search hits
      const streams = ordered.map((h, i) => ({
        id: `hub:pansou:${h.provider}:${i}`,
        label: `✦ ${String(h.provider || 'quark').toUpperCase()} #${h.rank || i + 1} · ${h.quality_tag || '4K HDR'}${h.resource_badge ? ` · ${h.resource_badge}` : ''}`,
        quality: h.quality_tag || '4K HDR',
        url: `biro-hub://pansou?provider=${encodeURIComponent(h.provider)}&share_url=${encodeURIComponent(h.share_url)}&passcode=${encodeURIComponent(h.passcode || '')}&title=${encodeURIComponent(h.display_title || h.title || '')}`,
        format: 'mp4',
        source_kind: 'pansou',
      }));
      const pansouItem = {
        id:'pansou:manual:'+(globalThis.crypto?.randomUUID?.()||Date.now()),
        kind: hit.matched_kind || 'movie',
        title: hit.display_title || hit.title || state.searchQuery,
        rawName: hit.title || '',
        poster_url: hit.poster_url || null,
        backdrop_url: hit.backdrop_url || hit.poster_url || null,
        rating: hit.rating ?? null,
        year: hit.year || null,
        genres: hit.genres || [],
        overview: hit.overview || '',
        source_label: `${hit.provider} 4K`,
        sourceLabel: hit.provider === 'quark' ? '夸克' : hit.provider === 'uc' ? 'UC' : hit.provider === 'aliyun' ? '阿里云盘' : (hit.provider || '网盘'),
        qualityTag: hit.quality_tag || '4K',
        matchedCardId: hit.matched_card_id || null,
        hubReplay: {
          kind: 'pansou',
          provider: hit.provider,
          share_url: hit.share_url,
          passcode: hit.passcode || '',
          title: hit.display_title || hit.title || state.searchQuery || '',
        },
      };
      pansouItem.specBadges = extractStreamSpecBadges(pansouItem, streams[0]);
      launchPlayer(
        {
          item: pansouItem,
          _manualHubSelection:true,
          episodes: [],
          streams,
          danmaku_samples: [],
        },
        0,
        0,
        { manualLine: true }
      );
      enrichItemMetadataAsync(pansouItem, {
        sourceKind: 'pansou',
        provider: hit.provider,
        url: hit.share_url,
        qualityHint: hit.quality_tag,
      });
      return;
    }
    const hubEmbyRow = e.target.closest('[data-search-hub-emby]');
    if (hubEmbyRow) {
      const em = (state.searchHub?.emby_items || [])[Number(hubEmbyRow.dataset.searchHubEmby)];
      if (!em?.url) return;
      if (state.searchQuery) pushSearchHistory(state.searchQuery);
      closeSearchIsland();
      const embyItem = {
        id:'emby:manual:'+(globalThis.crypto?.randomUUID?.()||Date.now()),
        kind: em.matched_kind || 'movie',
        title: em.display_title || em.label || state.searchQuery,
        rawName: em.label || '',
        poster_url: em.poster_url || null,
        backdrop_url: em.backdrop_url || em.poster_url || null,
        rating: em.rating ?? null,
        year: em.year || null,
        genres: em.genres || [],
        overview: em.overview || '',
        source_label: 'Emby 原画',
        sourceLabel: 'Emby',
        qualityTag: em.quality || '4K',
        matchedCardId: em.matched_card_id || null,
        hubReplay: {
          kind: 'direct',
          source_kind: 'emby',
          url: em.url,
          label: em.display_title || em.label || 'Emby 原画',
        },
      };
      const embyStream = {
        id: `hub:emby:direct`,
        label: `✦ ${em.display_title || em.label}`,
        quality: em.quality || '4K 原画',
        url: em.url,
        format: em.url.toLowerCase().includes('.m3u8') ? 'hls' : 'mp4',
        source_kind: 'emby',
      };
      embyItem.specBadges = extractStreamSpecBadges(embyItem, embyStream);
      launchPlayer(
        {
          item: embyItem,
          _manualHubSelection:true,
          episodes: [],
          streams: [embyStream],
          danmaku_samples: [],
        },
        0,
        0,
        { manualLine: true }
      );
      enrichItemMetadataAsync(embyItem, {
        sourceKind: 'emby',
        url: em.url,
        qualityHint: em.quality,
      });
      return;
    }
    const hubMagRow = e.target.closest('[data-search-hub-magnet]');
    if (hubMagRow) {
      const mags = state.searchHub?.magnet_hits || [];
      const idx = Number(hubMagRow.dataset.searchHubMagnet);
      const m = mags[idx];
      if (!m) return;
      if (state.searchQuery) pushSearchHistory(state.searchQuery);
      closeSearchIsland();
      const ordered = [m]; // retain exact provider/file selection
      const streams = ordered.map((x, i) => ({
        id: `hub:magnet:${i}`,
        label: `✦ 磁力 #${x.rank || i + 1} · ${x.quality || '4K 原盘'}`,
        quality: x.quality || '4K 原盘',
        url: x.playable_immediately && x.url ? x.url : `biro-hub://magnet?magnet=${encodeURIComponent(x.magnet || '')}`,
        format: 'mp4',
        source_kind: x.playable_immediately ? 'stremio' : 'magnet',
      }));
      const magItem = {
        id:'magnet:manual:'+(globalThis.crypto?.randomUUID?.()||Date.now()),
        kind: m.matched_kind || 'movie',
        title: m.display_title || state.searchQuery || m.label,
        rawName: m.label || '',
        poster_url: m.poster_url || null,
        backdrop_url: m.backdrop_url || m.poster_url || null,
        rating: m.rating ?? null,
        year: m.year || null,
        genres: m.genres || [],
        overview: m.overview || '',
        source_label: 'Stremio 4K',
        sourceLabel: '磁力',
        qualityTag: m.quality || '4K',
        matchedCardId: m.matched_card_id || null,
        hubReplay: m.playable_immediately && m.url
          ? { kind: 'direct', source_kind: 'stremio', url: m.url, label: m.label || 'Stremio 4K' }
          : { kind: 'magnet', magnet: m.magnet || '', label: m.label || '', quality: m.quality || '4K' },
      };
      magItem.specBadges = extractStreamSpecBadges(magItem, streams[0]);
      launchPlayer(
        {
          item: magItem,
          _manualHubSelection:true,
          episodes: [],
          streams,
          danmaku_samples: [],
        },
        0,
        0,
        { manualLine: true }
      );
      enrichItemMetadataAsync(magItem, {
        sourceKind: 'magnet',
        url: m.magnet || m.url || '',
        qualityHint: m.quality,
      });
      return;
    }
    const row = e.target.closest('[data-search-open]');
    if (row) {
      if (state.searchQuery) pushSearchHistory(state.searchQuery);
      openDetail(row.dataset.kind, row.dataset.searchOpen, { fromSearch: true });
    }
  });

  $('#btnCastRefresh')?.addEventListener('click', () => openCastModal(_castLastItem));
  $('#closeCastBtn')?.addEventListener('click', closeCastModal);
  $('#castOverlay')?.addEventListener('click', (e) => {
    if (e.target.id === 'castOverlay') closeCastModal();
  });

  const main = $('#appMain');
  attachSheenListeners(main);
  bindHorizontalWheelSupport();
  main.addEventListener('mouseover', (e) => {
    if (e.target.closest?.('.hero-section')) state.heroHovered = true;
  });
  main.addEventListener('mouseout', (e) => {
    const hero = e.target.closest?.('.hero-section');
    if (hero && !hero.contains(e.relatedTarget)) state.heroHovered = false;
  });

  main.addEventListener('click', (e) => {
    const rmCw = e.target.closest('[data-remove-cw]');
    if (rmCw) {
      e.stopPropagation();
      removeContinueWatching(rmCw.dataset.removeCw);
      return;
    }
    const cwDetail = e.target.closest('[data-cw-detail]');
    if (cwDetail) {
      e.stopPropagation();
      const migrationReview=(state.continueWatching||[]).find(c=>c.id===cwDetail.dataset.migrationReviewId&&isImportedMigrationHistory(c));
      openDetail(cwDetail.dataset.kind, cwDetail.dataset.cwDetail,{migrationReview});
      return;
    }
    const quick = e.target.closest('[data-quick-play]');
    if (quick) {
      e.stopPropagation();
      quickPlay(quick.dataset.kind, quick.dataset.quickPlay, {
        fromContinueWatching: quick.classList.contains('cw-card'),
      });
      return;
    }
    const favBtn = e.target.closest('[data-toggle-fav]');
    if (favBtn) {
      e.stopPropagation();
      const card = cardCache.get(favBtn.dataset.toggleFav);
      if (card) {
        const added = toggleFavorite(card);
        favBtn.innerHTML = `<span>${added ? '✓ 已收藏' : '+ 收藏'}</span>`;
      }
      return;
    }
    const detailBtn = e.target.closest('[data-open-detail]');
    if (detailBtn) {
      openDetail(detailBtn.dataset.kind, detailBtn.dataset.openDetail);
      return;
    }
    const dislikeBtn = e.target.closest('[data-hero-dislike]');
    if (dislikeBtn) {
      dismissHeroSlide(dislikeBtn.dataset.heroDislike);
      return;
    }
    const dot = e.target.closest('[data-hero-idx]');
    if (dot) {
      const nextIdx = Number(dot.dataset.heroIdx);
      if (nextIdx !== state.heroIdx) {
        const dir = nextIdx > state.heroIdx ? 'next' : 'prev';
        state.heroIdx = nextIdx;
        updateHeroSlide(dir);
      }
      startHeroAutoRotate();
      return;
    }
    const heroStep = e.target.closest('[data-hero-step]');
    if (heroStep) {
      const deck = getHeroDeck();
      if (deck.length > 1) {
        const dir = Number(heroStep.dataset.heroStep);
        state.heroIdx = (state.heroIdx + dir + deck.length) % deck.length;
        updateHeroSlide(dir > 0 ? 'next' : 'prev');
        startHeroAutoRotate();
      }
      return;
    }
    if (e.target.closest('#heroShuffleBtn')) {
      shuffleHeroBatch();
      return;
    }
    const scrollCue = e.target.closest('#heroScrollCue');
    if (scrollCue) {
      const target = $('.rails-wrap');
      if (target) {
        const top = Math.max(0, target.getBoundingClientRect().top + window.scrollY - 68);
        window.scrollTo({ top, behavior: state.settings.reducedMotion ? 'auto' : 'smooth' });
      }
      return;
    }
    const navMore = e.target.closest('[data-nav-view]');
    if (navMore) {
      setView(navMore.dataset.navView);
      return;
    }
    const openCat = e.target.closest('[data-open-catalog]');
    if (openCat) {
      openCatalogView(openCat.dataset.openCatalog, openCat.dataset.openSub || '全部');
      return;
    }
    if (e.target.closest('#btnRefreshReco')) {
      state.reco.offset = (state.reco.offset + 12) % 48;
      fetchPersonalizedReco({ resetOffset: false, silent: false });
      return;
    }
    if (e.target.closest('#btnResetTaste')) {
      resetTasteProfile();
      return;
    }
    const hotTab = e.target.closest('[data-home-hot-tab]');
    if (hotTab) {
      state.homeHotTab = hotTab.dataset.homeHotTab;
      saveUiPrefs({ homeHotTab: state.homeHotTab });
      renderHomeHotBoard();
      return;
    }
    const animeSub = e.target.closest('[data-home-anime-sub]');
    if (animeSub) {
      state.homeAnimeSub = animeSub.dataset.homeAnimeSub;
      saveUiPrefs({ homeAnimeSub: state.homeAnimeSub });
      renderHomeAnimeSlot();
      return;
    }
    const scrollBtn = e.target.closest('[data-scroll-rail]');
    if (scrollBtn) {
      const track = $(`#${scrollBtn.dataset.scrollRail}`);
      if (track) {
        const dir = Number(scrollBtn.dataset.dir);
        track.scrollBy({ left: dir * Math.max(460, track.clientWidth * 0.72), behavior: 'smooth' });
      }
      return;
    }
    const catSub = e.target.closest('[data-cat-sub]');
    if (catSub) {
      state.catalog.sub = catSub.dataset.catSub;
      persistCatalogPrefs();
      fetchCatalogPage(false);
      return;
    }
    const catSort = e.target.closest('[data-cat-sort]');
    if (catSort) {
      state.catalog.sort = catSort.dataset.catSort;
      persistCatalogPrefs();
      fetchCatalogPage(false);
      return;
    }
    const catKind = e.target.closest('[data-cat-kind]');
    if (catKind) {
      const nextKind = catKind.dataset.catKind;
      state.catalog.kind = nextKind;
      const validSubs = (CATALOG_CONFIGS[nextKind] || CATALOG_CONFIGS.all).subs;
      if (!validSubs.includes(state.catalog.sub)) state.catalog.sub = '全部';
      persistCatalogPrefs();
      fetchCatalogPage(false);
      return;
    }
    const catRegion = e.target.closest('[data-cat-region]');
    if (catRegion) {
      state.catalog.region = catRegion.dataset.catRegion;
      persistCatalogPrefs();
      fetchCatalogPage(false);
      return;
    }
    const catYear = e.target.closest('[data-cat-year]');
    if (catYear) {
      state.catalog.year = catYear.dataset.catYear;
      persistCatalogPrefs();
      fetchCatalogPage(false);
      return;
    }
    const catSource = e.target.closest('[data-cat-source]');
    if (catSource) {
      state.catalog.sourceFilter = catSource.dataset.catSource;
      if(state.catalog.kind===AI_SHORT_VIEW){persistCatalogPrefs();fetchCatalogPage(false);}
      else renderCatalogPage();
      return;
    }
    if(e.target.closest('#btnCancelAiRemoteSearch')) {
      const c=state.catalog;
      c.aiRemoteSearch=null;c.aiController?.abort();c.reqSeq++;
      c.loading=false;c.loadingMore=false;c.aiController=null;
      fetchCatalogPage(false);return;
    }
    if(e.target.closest('#btnCatalogRetry')) {
      const c=state.catalog;
      fetchCatalogPage(c.kind===AI_SHORT_VIEW ? c.hasMore&&!c.aiNeedsRefresh : (c.catalogRetryPage>1&&c.hasMore&&!c.catalogStale));
      return;
    }
    if(e.target.closest('#btnCatalogManageSources')) {
      openProfilePage('vod',{pushNav:true});return;
    }
    if (e.target.closest('#btnToggleMatrixSubs')) {
      state.catalog.subsExpanded = !state.catalog.subsExpanded;
      const box = $('#catalogMatrixSubs');
      const btn = $('#btnToggleMatrixSubs');
      if (box) box.classList.toggle('is-clamped', !state.catalog.subsExpanded);
      if (btn) btn.textContent = state.catalog.subsExpanded ? '收起 ▴' : '展开 ▾';
      return;
    }
    if (e.target.closest('#btnToggleCatalogDrawer')) {
      state.catalog.drawerOpen = !state.catalog.drawerOpen;
      persistCatalogPrefs();
      const drawer = $('#catalogFilterDrawer');
      const toggle = $('#btnToggleCatalogDrawer');
      if (drawer) drawer.classList.toggle('open', state.catalog.drawerOpen);
      if (toggle) {
        const arrow = toggle.querySelector('span:last-child');
        if (arrow) arrow.textContent = state.catalog.drawerOpen ? '▴' : '▾';
      }
      return;
    }
    if (e.target.closest('#btnCatalogReset') || e.target.closest('#btnCatalogResetEmpty')) {
      state.catalog.kind = state.view === 'all' ? 'all' : state.view;
      state.catalog.sub = '全部';
      state.catalog.region = '全部';
      state.catalog.year = '全部';
      state.catalog.sort = 'hot';
      state.catalog.sourceFilter = 'all';
      state.catalog.aiQuery = ''; state.catalog.aiRemoteSearch=null;
      persistCatalogPrefs();
      fetchCatalogPage(false);
      return;
    }
    if (e.target.closest('#btnCatalogLoadMore')) {
      if (!state.catalog.loadingMore && state.catalog.hasMore) {
        fetchCatalogPage(true);
      }
      return;
    }
    const calBtn = e.target.closest('[data-cal-day]');
    if (calBtn) {
      state.calendarWeekday = Number(calBtn.dataset.calDay);
      renderCalendar();
      return;
    }
    if (e.target.closest('#btnRefreshCalendar') || e.target.closest('#btnRefreshCalendarHeader')) {
      showToast('正在刷新新番放送表…');
      refreshDiscoverCatalog(true).then(() => {
        if (state.view === 'calendar') renderCalendar();
      });
    }
  });

  main.addEventListener('change', async (e) => {
    if (e.target.id === 'catFilterLqChk') {
      await updateSettings({ filterLowQuality: e.target.checked }, true);
      showToast(e.target.checked ? '已开启低清/枪版自动过滤' : '已关闭低清过滤');
      fetchCatalogPage(false);
    }
  });

  // Capture-phase Escape + Alt+Left + Mouse side Back button unified navigation
  document.addEventListener(
    'keydown',
    (e) => {
      const suggestionInput = e.target?.id === 'searchInput' || e.target?.id === 'aiShortSearch';
      // Let the active combobox consume the first Escape, and never take an
      // IME composition keystroke as page navigation. Alt+Left is unchanged.
      if (suggestionInput && ((e.isComposing || e.keyCode === 229) ||
        (e.key === 'Escape' && e.target.getAttribute?.('aria-expanded') === 'true'))) return;
      if (e.key === 'Escape' || (e.altKey && e.key === 'ArrowLeft')) {
        if(e.repeat){e.preventDefault();return;}
        if (navigateBack()) {
          e.preventDefault();
        }
      }
    },
    true
  );
  window.addEventListener('mouseup', (e) => {
    if (e.button === 3) {
      if (navigateBack()) e.preventDefault();
    }
  });

  // Essential keyboard controls (Left/Right seek/hero, Space play/pause, Enter, shortcuts)
  window.addEventListener('keydown', (e) => {
    if (isOnboardingGuideOpen()) return;
    const tag = document.activeElement?.tagName;
    const isTyping = tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT';

    if (e.key === 'F11' || (e.altKey && e.key === 'Enter')) {
      e.preventDefault();
      if (state.player.open) toggleFullscreen();
      else if (isWindowsDesktop()) desktopIpc('set_fullscreen', { enabled: !state.player.desktopFullscreen });
      return;
    }

    if ((e.ctrlKey || e.metaKey) && (e.key.toLowerCase() === 'k' || e.key.toLowerCase() === 'f')) {
      e.preventDefault();
      if (!state.player.open) openSearchIsland();
      return;
    }
    if ((e.ctrlKey || e.metaKey) && e.key === ',') {
      e.preventDefault();
      if (!state.player.open) openSettingsPage('appearance');
      return;
    }
    if (isTyping || e.key === 'Escape') return;

    if (state.player.open) {
      if(isMobilePlayerLocked()){if(['Space','ArrowLeft','ArrowRight','ArrowUp','ArrowDown'].includes(e.code)||['f','m','d','a','p','l','c','g'].includes(e.key.toLowerCase()))e.preventDefault();return;}
      const k = e.key.toLowerCase();
      if (e.code === 'Space') {
        e.preventDefault();
        togglePlayPause(true);
      } else if (e.key === 'ArrowLeft') {
        e.preventDefault();
        seekBy(-10);
      } else if (e.key === 'ArrowRight') {
        e.preventDefault();
        seekBy(10);
      } else if (e.key === 'ArrowUp') {
        e.preventDefault();
        adjustVolumeBy(0.05, { expandControl: true, showOsd: true });
      } else if (e.key === 'ArrowDown') {
        e.preventDefault();
        adjustVolumeBy(-0.05, { expandControl: true, showOsd: true });
      } else if (k === 'm') {
        videoEl.muted = !videoEl.muted;
        if (!videoEl.muted && videoEl.volume <= 0.01) videoEl.volume = 0.5;
        syncVolumeIcons({ expandControl: true, showOsd: true });
        bumpHud();
      } else if (k === 'f') {
        toggleFullscreen();
      } else if (k === 'd') {
        const next = !danmaku.enabled;
        danmaku.setEnabled(next);
        updateSettings({ danmakuEnabled: next }, true);
        showGestureToast(next ? '弹幕已开启' : '弹幕已关闭', 900);
      } else if (k === 'a') {
        togglePopover('ai');
      } else if (k === 'p') {
        togglePopover('purify');
      } else if (k === 'l') {
        togglePopover('color');
      } else if (k === 'c') {
        const chk = $('#toggleSplitCompare');
        if (chk) {
          chk.checked = !chk.checked;
          chk.dispatchEvent(new Event('change'));
        }
      } else if (k === 'g') {
        const next = !state.settings.showGeekOsd;
        updateSettings({ showGeekOsd: next }, true);
        showGestureToast(next ? '已开启性能监控面板' : '已隐藏性能监控面板', 1000);
      }
      return;
    }

    // Home hero Left/Right carousel navigation
    if (state.view === 'home' && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) {
      const deck = getHeroDeck();
      if (deck.length > 1) {
        const step = e.key === 'ArrowRight' ? 1 : -1;
        state.heroIdx = (state.heroIdx + step + deck.length) % deck.length;
        updateHeroSlide(step > 0 ? 'next' : 'prev');
        startHeroAutoRotate();
      }
      return;
    }

    if (e.key === '/') {
      e.preventDefault();
      openSearchOverlay();
    } else if (e.key === ',') {
      e.preventDefault();
      openSettingsPage('appearance');
    }
  });
}

function bindCustomContextMenu() {
  mountCustomContextMenu({ $, $$, showToast, expandSearchIsland });
}

// ==================== Data Fetching & Bootstrap ====================

async function fetchHardware() {
  try {
    const res = await apiGet('/api/hardware');
    if (res.ok) {
      state.hardware = res.hardware;
      state.capabilities = res.capabilities;
      updateNativeGpuBadge();
    }
  } catch {
    // non-fatal
  }
}

async function fetchVodSources() {
  try {
    const res = await apiGet('/api/vod/sources');
    if (res.ok && res.sources) {
      const prior=state.vodSources||[];
      if(prior.length&&providerRegistryFingerprint(prior)!==providerRegistryFingerprint(res.sources)) invalidateCatalogForProviderChange();
      state.vodSources = res.sources;
    }
  } catch {
    // non-fatal
  }
}

async function fetchLibraryData() {
  try {
    const res = await apiGet('/api/library');
    if (res.ok) {
      state.libraryData = {
        items: res.items || [],
        addons: res.addons || [],
        sources: res.sources || [],
        cache: res.cache || null,
        cache_policy: res.cache_policy || state.libraryData.cache_policy || null,
      };
      registerCards(state.libraryData.items);
    }
  } catch {
    // non-fatal
  }
}

async function loadPersistedSettings() {
  try {
    const res = await apiGet('/api/settings');
    state.settingsLoadedFromServer = Boolean(res?.ok);
    if (res.ok && res.settings && typeof res.settings === 'object') {
      state.hasPersistedServerSettings = Object.keys(res.settings).length > 0;
      state.settings = { ...DEFAULT_SETTINGS, ...state.settings, ...res.settings };
      state.settings.defaultSuperRes = normalizeSuperResMode(state.settings.defaultSuperRes);
      state.settings.flagshipModel = normalizeFlagshipModel(state.settings.flagshipModel);
      state.settings.deviceName = normalizeDeviceNameForPlatform(state.settings.deviceName);
      saveLocalJson('cinema_settings_v3', state.settings);
      applySettingsToDom();
    } else if (res?.ok) {
      state.hasPersistedServerSettings = false;
    }
  } catch {
    state.settings.deviceName = normalizeDeviceNameForPlatform(state.settings.deviceName);
  }
}

async function refreshDiscoverCatalog(force = false) {
  const ticket=++state.discoverReqSeq;
  state.discoverLoading=true;state.discoverError='';
  if(state.view==='home'&&!state.discover)renderHome();
  setTopLoading(true);
  try {
    const flq = state.settings.filterLowQuality ? 'true' : 'false';
    const res = await apiGet(`/api/discover?refresh=${force}&filter_low_quality=${flq}`);
    if(ticket!==state.discoverReqSeq)return;
    if (!res?.ok||!(res.discover||res.data)||typeof (res.discover||res.data)!=='object')throw new Error('discover unavailable');
    if (res.ok) {
      const incoming=res.discover||res.data;
      const status=incoming.source_status||incoming.quality_stats?.source_status;
      if(status==='changed'){
        state.discover=null;state.heroDeck=[];state.discoverError='片源已更新，请重试';state.discoverLoading=false;
        if(state.view==='home')renderHome();return;
      }
      if(status==='unavailable'){
        const old=state.discover;
        const oldRevision=old?.source_revision??old?.quality_stats?.source_revision;
        const newRevision=incoming.source_revision??incoming.quality_stats?.source_revision;
        if(!old||oldRevision==null||oldRevision!==newRevision){state.discover=null;state.heroDeck=[];}
        throw new Error('source unavailable');
      }
      state.discover=incoming;
      state.discoverLoading=false;
      const d = state.discover || {};
      registerCards([
        ...(d.hero || []),
        ...(d.hot_all || []),
        ...(d.movies || []),
        ...(d.series || []),
        ...(d.cn_anime || []),
        ...(d.jp_anime || []),
        ...(d.anime || []),
        ...(d.variety || []),
      ]);
      buildDynamicHeroDeck({ fresh: true });
      if (state.view === 'home') {
        renderHome();
        scheduleScrollChoreography();
      }
      fetchPersonalizedReco({ resetOffset: false, silent: true });
      if (state.searchPhase === 'compact' && !state.searchQuery) renderSearchBody();
    }
  } catch {
    if(ticket!==state.discoverReqSeq)return;
    state.discoverError='发现加载失败';
    state.discoverLoading=false;
    if(state.view==='home'){
      if(!state.discover)renderHome();
      else showToast('发现刷新失败，保留上次内容');
    }
  } finally {
    if(ticket===state.discoverReqSeq){state.discoverLoading=false;setTopLoading(false);}
  }
}

// ==================== Cross-Platform Mobile / iPad / iOS 26 Liquid Glass Bridge ====================

const MOBILE_TAB_ORDER = ['home', 'all', AI_SHORT_VIEW, 'library', 'profile'];

function isTouchMobileOrTablet() {
  return (
    document.body.classList.contains('platform-phone') ||
    document.body.classList.contains('platform-ipad') ||
    document.body.classList.contains('platform-ios') ||
    document.body.classList.contains('platform-android')
  );
}

function detectPlatformCapabilities() {
  const native = window.__BIRO_NATIVE__ || null;
  const params = new URLSearchParams(window.location.search);
  const forced = (params.get('platform') || '').toLowerCase();
  const ua = navigator.userAgent || '';
  const isTouch = (navigator.maxTouchPoints || 0) > 0 || 'ontouchstart' in window;

  let isIos = false;
  let isIpad = false;
  let isAndroid = false;
  let isPhone = false;
  let iosMajor = 0;
  // Native glass capability comes from the bundled Swift bridge only.
  // Modern CSS theme preview is independent and never claims native material.
  let liquidGlass = false;
  let modernGlassStyle = false;

  if (forced && !(native && native.platform)) {
    if (forced === 'ios26' || forced === 'iphone26' || forced === 'ios27' || forced === 'iphone27') {
      isIos = true; iosMajor = forced.includes('27') ? 27 : 26; modernGlassStyle = true;
    } else if (forced === 'ios18' || forced === 'ios' || forced === 'iphone') {
      isIos = true; iosMajor = 18; modernGlassStyle = false;
    } else if (forced === 'ipad26' || forced === 'ipad27') {
      isIos = true; isIpad = true; iosMajor = forced.includes('27') ? 27 : 26; modernGlassStyle = true;
    } else if (forced === 'ipad18' || forced === 'ipad') {
      isIos = true; isIpad = true; iosMajor = 18; modernGlassStyle = false;
    } else if (forced === 'android') {
      isAndroid = true;
    }
    isPhone = !isIpad && (isIos || isAndroid);
  } else if (native && native.platform) {
    const np = String(native.platform).toLowerCase();
    isIos = np === 'ios' || np === 'ipados';
    isIpad = np === 'ipados' || Boolean(native.isIpad) || Boolean(native.isTablet);
    isAndroid = np === 'android';
    isPhone = !isIpad && (isIos || isAndroid);
    iosMajor = Number(native.iosVersion || 0);
    liquidGlass = isIos && iosMajor >= 26 && native.liquidGlass === true;
    modernGlassStyle = liquidGlass;
  } else {
    // Strictly isolate Windows / Linux / Desktop browsers from Mobile & iPad modes
    // Orientation-invariant detection using shortSide so landscape phones NEVER drop biro-mobile!
    const shortSide = Math.min(window.innerWidth || 1280, window.innerHeight || 720);
    const isWindowsUa = /Windows NT|Win64|Win32|WOW64/i.test(ua);
    const isCoarsePointer = Boolean(window.matchMedia?.('(pointer: coarse)')?.matches);
    isAndroid = /Android/i.test(ua);
    const uaIpad = /iPad/i.test(ua) || (/Macintosh/i.test(ua) && isTouch);
    const uaIphone = /iPhone|iPod/i.test(ua);
    isIos = uaIpad || uaIphone;
    isIpad =
      uaIpad ||
      (isAndroid && !/Mobile/i.test(ua) && shortSide >= 600) ||
      (!isWindowsUa && !isIos && !isAndroid && isCoarsePointer && shortSide >= 600 && shortSide <= 1100);
    if (isIos) {
      const m = ua.match(/OS (\d+)[._]/i) || ua.match(/Version\/(\d+)[._]/i);
      iosMajor = m ? Number(m[1]) : 0;
      modernGlassStyle = iosMajor >= 26; // Browser-only optical style, not a SwiftUI capability.
    }
    isPhone =
      !isWindowsDesktop() &&
      !isIpad &&
      (uaIphone ||
        (isAndroid && (/Mobile/i.test(ua) || shortSide < 600)) ||
        (!isWindowsUa && shortSide < 600 && (/Mobile/i.test(ua) || isCoarsePointer)));
  }

  return {
    isIos,
    isIpad,
    isAndroid,
    isPhone,
    iosMajor,
    liquidGlass,
    modernGlassStyle,
    hasNativeTabBar: Boolean(native?.nativeTabBar),
  };
}

// Preserve the original moving gradient, timing, and geometry on EVERY
// visible skeleton. Only genuinely offscreen placeholders are paused.
let mobileSkeletonIO=null,mobileSkeletonDOM=null;
const mobileSkeletonNodes=new Set();
function refreshMobileSkeletonNodes(){
  const present=new Set(document.querySelectorAll('#appMain .skel,#searchBody .skel'));
  for(const el of mobileSkeletonNodes)if(!present.has(el)){
    mobileSkeletonIO?.unobserve(el);el.classList.remove('biro-skel-offscreen');mobileSkeletonNodes.delete(el);
  }
  for(const el of present)if(!mobileSkeletonNodes.has(el)){mobileSkeletonNodes.add(el);mobileSkeletonIO?.observe(el);}
  if(!present.size)mobileSkeletonIO?.disconnect();
}
function clearMobileSkeletonObservers(){
  mobileSkeletonIO?.disconnect();mobileSkeletonDOM?.disconnect();mobileSkeletonIO=null;mobileSkeletonDOM=null;
  for(const el of mobileSkeletonNodes)el.classList.remove('biro-skel-offscreen');
  mobileSkeletonNodes.clear();
}
function syncMobileSkeletonObservers(){
  const touch=document.body.classList.contains('biro-mobile')||document.body.classList.contains('biro-ipad');
  if(!touch||typeof IntersectionObserver!=='function'||typeof MutationObserver!=='function'){
    if(mobileSkeletonIO)clearMobileSkeletonObservers();return;
  }
  if(!mobileSkeletonIO){
    mobileSkeletonIO=new IntersectionObserver(entries=>{
      for(const {target,isIntersecting} of entries)if(mobileSkeletonNodes.has(target))target.classList.toggle('biro-skel-offscreen',!isIntersecting);
    },{rootMargin:'0px'});
    mobileSkeletonDOM=new MutationObserver(changes=>{
      const hasSkeleton=n=>n.nodeType===1&&(n.matches?.('.skel')||n.querySelector?.('.skel'));
      if(changes.some(m=>Array.from(m.addedNodes).some(hasSkeleton)||Array.from(m.removedNodes).some(hasSkeleton)))refreshMobileSkeletonNodes();
    });
    for(const root of [$('#appMain'),$('#searchBody')])if(root)mobileSkeletonDOM.observe(root,{childList:true,subtree:true});
  }
  document.body.classList.toggle('biro-skel-page-hidden',document.hidden);
  refreshMobileSkeletonNodes();
}
document.addEventListener('visibilitychange',()=>{
  document.body.classList.toggle('biro-skel-page-hidden',document.hidden);
},{passive:true});
function applyPlatformClasses() {
  const cap = detectPlatformCapabilities();
  state.platform = cap;
  const b = document.body.classList;
  const isMobilePhone = cap.isPhone;
  const isTabletIpad = !isMobilePhone && cap.isIpad;
  const modernGlassStyle = (isMobilePhone || isTabletIpad) && cap.modernGlassStyle;
  const nativeLiquidGlass = (isMobilePhone || isTabletIpad) && cap.liquidGlass;
  const isImitationGlass = (isMobilePhone || isTabletIpad) && !modernGlassStyle;
  const isLandscape = (window.innerWidth || 0) > (window.innerHeight || 0);

  // Strictly isolated UI mode classes — PC Desktop gets NONE of these!
  b.toggle('biro-mobile', isMobilePhone);
  b.toggle('biro-ipad', isTabletIpad);
  b.toggle('platform-ios', cap.isIos);
  b.toggle('platform-ipad', isTabletIpad);
  b.toggle('platform-android', cap.isAndroid);
  b.toggle('platform-phone', isMobilePhone);
  b.toggle('is-landscape', isLandscape);
  b.toggle('is-portrait', !isLandscape);
  b.toggle('ios-26', cap.isIos && cap.iosMajor >= 26);
  b.toggle('liquid-glass', modernGlassStyle); // existing CSS route only
  b.toggle('native-liquid-glass', nativeLiquidGlass);
  b.toggle('imitation-glass', isImitationGlass);
  b.toggle('ios-legacy-glass', cap.isIos && !cap.modernGlassStyle);
  b.toggle('has-native-tabbar', cap.hasNativeTabBar);
  b.toggle('has-native-detail-back', Boolean(window.__BIRO_NATIVE__?.nativeDetailBack));
  b.toggle('has-native-search-btn', Boolean(window.__BIRO_NATIVE__?.nativeSearchBtn));
  b.toggle('has-native-ipad-nav', Boolean(window.__BIRO_NATIVE__?.nativeIpadNav));
  b.toggle('has-native-ipad-bottom-dock', isTabletIpad&&window.__BIRO_NATIVE__?.nativeIpadBottomDock===true);
  // Move the same nav node outside the scrolled header's backdrop/transform.
  // Otherwise fixed bottom positioning can become relative to header on Safari.
  const navPill=$('#navPill'),topNav=$('#topNav');
  if(navPill&&topNav){if(isTabletIpad&&navPill.parentElement!==document.body)document.body.append(navPill);
    else if(!isTabletIpad&&navPill.parentElement!==topNav)topNav.insertBefore(navPill,topNav.querySelector('.nav-right'));}
  if(isTabletIpad)requestAnimationFrame(()=>updateNavGlider());
  if (isTabletIpad && state.player.open && (window.innerWidth || 0) < 960 && state.player.theaterSideOpen) {
    applyTheaterSideState(false);
  }
  syncMobileTabBar();
  syncMobileSkeletonObservers();
}

function mapViewToMobileTab(view) {
  if (view === 'movie' || view === 'series' || view === 'anime' || view === 'variety' || view === 'calendar' || view === 'all') {
    return 'all';
  }
  if (view === 'settings') return 'profile';
  if (MOBILE_TAB_ORDER.includes(view)) return view;
  return 'home';
}

function syncMobileTabBar(overrideIdx = null, dragging = false) {
  syncMobileTabBarThumb(overrideIdx, { dragging });
}

let _nativeSyncRaf = 0;
let _nativeSyncKey=null,_nativeSyncTransport=null,_nativeSyncFunction=null;
function syncNativeShellState() {
  if(typeof window.__BIRO_NATIVE__?.syncState!=='function'&&!window.webkit?.messageHandlers?.biroBridge)return;
  if (_nativeSyncRaf) return;
  _nativeSyncRaf = requestAnimationFrame(() => {
    _nativeSyncRaf = 0;
    const otherModalOpen = Boolean(document.querySelector('.hub-modal-backdrop.open, .modal-backdrop:not(.hidden)'));
    const highlightDock = document.body.classList.contains('onboarding-highlight-dock');
    const rawModalOpen =
      isOnboardingGuideOpen() ||
      document.body.classList.contains('modal-open') ||
      otherModalOpen;
    const modalOpen =
      highlightDock && !otherModalOpen && !state.player.open && state.searchPhase === 'closed' && state.view !== 'detail'
        ? false
        : rawModalOpen;
    const payload = {
      view: state.view,
      tab: mapViewToMobileTab(state.view),
      theme: state.settings.theme || 'dark',
      playerOpen: Boolean(state.player.open),
      searchOpen: state.searchPhase !== 'closed',
      detailOpen: state.view === 'detail',
      modalOpen,
      title: state.activeDetail?.item?.title || 'Biro',
    };
    try {
      const direct=typeof window.__BIRO_NATIVE__?.syncState==='function';
      const transport=direct?window.__BIRO_NATIVE__:window.webkit?.messageHandlers?.biroBridge;
      const fn=direct?transport?.syncState:transport?.postMessage;
      if(!transport||typeof fn!=='function')return;
      const key=JSON.stringify(payload);
      if(_nativeSyncTransport===transport&&_nativeSyncFunction===fn&&_nativeSyncKey===key)return;
      if(direct)fn.call(transport,payload);else fn.call(transport,{type:'state',payload});
      _nativeSyncTransport=transport;_nativeSyncFunction=fn;_nativeSyncKey=key;
    } catch {
      // Failed delivery must not mark the state as delivered.
      _nativeSyncKey=null;
    }
  });
}

function initPlatformBridge() {
  initMobileUi({
    state,
    getView: () => state.view,
    mapViewToMobileTab,
    navigate: (tab) => {
      if (tab === 'profile') openProfilePage();
      else if (tab === 'settings') openSettingsPage('appearance');
      else setView(tab);
    },
    openDetail: (kind, id) => openDetail(kind, id),
    shuffleHero: () => shuffleHeroBatch(),
    dislikeHero: (id) => dismissHeroSlide(id),
    getActiveEpisodeStreams: () => getActiveEpisodeStreams(),
    getCanonicalStreamKey,
    getSelectedStreamKey,
    formatCompactLineDisplay,
    buildEpisodeChunks,
    getVideoFitMode,
    setVideoFitMode,
    getPlayerBrightnessInfo,
    setPlayerBrightness:(pct)=>{
      if(mpvRemote.isActive()){
        return setNativePlayerBrightness(pct).then(res=>{if(res?.ok)showNativeBrightnessOsd(res.effectiveNativeBrightnessOffset);return res;}).catch(()=>syncPlayerBrightnessUi());
      }
      const value=applyPlayerBrightness(pct);showBrightnessOsd(value);return value;
    },
    hasActiveCloudShare: () => Boolean(getActivePanSouStreamMeta()),
    getCloudShareState: () => {
      const meta = getActivePanSouStreamMeta();
      if (!meta) return null;
      const key = `${meta.provider}|${meta.share_url}|${meta.passcode}`;
      return {
        meta,
        cached: state.player.cloudFilesCache?.get(key) || null,
        selectedFid: meta.stream._selectedCloudFile?.fid || '',
      };
    },
    fetchCloudShareFiles: () => fetchActiveCloudShareFiles(),
    playCloudShareFile: (fileObj) => playCloudShareFile(fileObj),
    switchEpisode: (idx, expectedId = null) => {
      const eps = state.player.detail?.episodes || [];
      if (expectedId != null) {
        const currentIndex=eps.findIndex(ep=>String(ep.id)===String(expectedId));
        if(currentIndex<0)return;
        idx=currentIndex;
      }
      if (idx < 0 || idx >= eps.length) return;
      playerLoadingUi.reset();
      const prevStream = getActiveEpisodeStreams()[state.player.streamIdx] || null;
      persistPlaybackProgress();
      state.player.episodeIdx = idx;
      state.player.streamIdx = findPreferredStreamIndex(getActiveEpisodeStreams(), prevStream);
      state.player.failoverTried = 0;
      updatePlayerHeader();
      populateQualityMenu();
      loadActiveStream(0, { manualLine: Boolean(prevStream) });
      refreshMobilePlayerUi();
    },
    switchLine:(idx,expectedKey=null)=>{
      const streams=getActiveEpisodeStreams();
      if(expectedKey!=null)idx=streams.findIndex(st=>getCanonicalStreamKey(st)===expectedKey);
      if(idx<0||idx>=streams.length){refreshMobilePlayerUi();return;}
      if(getCanonicalStreamKey(streams[idx])===getSelectedStreamKey())return;
      const resume=getActivePlaybackTime();
      playerLoadingUi.reset();
      state.player.streamIdx=idx;
      state.player.failoverTried = 0;
      populateQualityMenu();
      updatePlayerHeader();
      loadActiveStream(resume,{manualLine:true});
    },
    getAdvancedModeState,
    requestAdvancedMode,
    retryAdvancedModes,
    setEnhancementField: (field, val) => {
      if (field === 'super_res'||field === 'interp'){
        if(field==='super_res'&&val==='span_onnx'){requestAdvancedMode(field,val);return;}
        const gate=getAdvancedModeState(field,val);if(!gate.enabled){showGestureToast(gate.reason||'当前模式未确认',1900);return;}
        state.player._advancedDefaultDeferred=false;state.player.enhancement[field]=val;
      }
      else if (field === 'lut') state.player.enhancement.lut = val;
      else if (field === 'hdr_mode') state.player.enhancement.hdr_mode = val;
      else if (field === 'audio_dsp') state.player.enhancement.audio_dsp = val;
      applyEnhancementPipeline();
      refreshMobilePlayerUi();
    },
    setWatermarkMode: (mode) => {
      const norm = normalizeWatermarkMode(mode);
      const btn = $(`#purifyWmSegRow [data-purify-wm="${norm}"]`);
      if (btn) btn.click();
      refreshMobilePlayerUi();
    },
    getPurifyTierInfo: () => getPurifyDeviceTier(),
    getOwnedDynamicMaskPreviewState: () => getOwnedDynamicMaskPreviewState(),
    startOwnedDynamicMaskPreview: (file,color,authorized) => startOwnedDynamicMaskPreview(file,color,authorized),
    clearOwnedDynamicMaskPreview: message => clearOwnedDynamicMaskPreview(message),
    getPurifyEngineSummary: () => getPurifyEngineSummary(),
    recalibrateAlphaMatte: () => recalibrateAlphaMatte(),
    enterManualRoiDraw: () => enterRoiDrawMode(),
    clearManualRois: () => {
      $('#btnClearRoiDraw')?.click();
      refreshMobilePlayerUi();
    },
    toggleManualPresenceGate: (on) => {
      const el = $('#toggleManualPresenceGate');
      if (el) {
        el.checked = Boolean(on);
        el.dispatchEvent(new Event('change', { bubbles: true }));
      }
      refreshMobilePlayerUi();
    },
    setPlaybackRate: (r) => {
      videoEl.playbackRate = r;
      if (isEmbeddedNativeActive()) mpvRemote.setSpeed(r).catch(() => {});
      saveUiPrefs({ playbackRate: r });
      $$('#speedMenuList [data-rate]').forEach((b) => b.classList.toggle('active', Number(b.dataset.rate) === r));
      showGestureToast(`${r}× 倍速`, 1100);
    },
    getDecodeRouteInfo: () => ({
      route: normalizeDecodeRouteKey(state.player.decodeRoute || 'auto'),
      active: normalizeDecodeRouteKey(state.player.activeDecodeBackend || 'auto'),
      reason: state.player.activeDecodeReason || '自动选择候选；实际解码待读回',
      telemetry: getDecodeTelemetryText(),
      caps: state.player.codecCaps || null,
      hwDecodeMatrix: state.player.hwDecodeMatrix || null,
      webcodecsSupported: typeof VideoDecoder === 'function',
      zeroCopy: null, nativeVideoDirect: !(webgl.active && webgl.needsWebGL()),
      prefetch: latestPrefetchStats?.prefetchMbps ? `${latestPrefetchStats.prefetchMbps.toFixed(1)} MB/s` : '',
      prefetchActive: Boolean(latestPrefetchStats?.active),
      ffmpegReady: Boolean(state.aiStatus?.ffmpeg_ready),
      hasHlsCompat: Boolean((getActiveEpisodeStreams()[state.player.streamIdx] || {})?._resolvedHlsProxyUrl),
    }),
    setDecodeRoute: (route) => setDecodeRoute(route, { applyNow: true }),
    enrichLines: () => enrichActiveDetailLines(),
    getDanmakuMeta: () => state.player.danmakuMeta || { source: 'cinema_fallback', count: danmaku.getCount?.() || 0 },
    tracksApi: {
      getState: () => {
        const sub = subtitleCtrl.getState();
        const aud = audioTrackCtrl.getState();
        return {
          subTracks: sub.tracks || [],
          activeSub: sub.enabled ? String(sub.activeTrackId || 'off') : 'off',
          subSize: sub.size || 'md',
          subDelay: Number(sub.delaySec || 0),
          audioTracks: aud.audioTracks || [],
          activeAudio: aud.activeAudioId != null ? String(aud.activeAudioId) : '0',
          audioHint: ['verifying','probing','busy'].includes(aud.probeState)?'核验音轨中…':aud.probeState==='unavailable'?(isTouchMobileOrTablet()?'默认原声':'可信扩展尚未就绪'):aud.probeState==='failed'?'默认原声':aud.audioTracks?.length?aud.audioTracks.length+' 条音轨':'默认原声',
        };
      },
      selectSubtitle: async (id) => { const target=id==='-1'?'off':String(id);const manual=noteManualTrackSelection('subtitle',target);clearTrackSubtitleRestore();const result=await subtitleCtrl.selectTrack(target,activeStreamProxyTokenPrefix);acknowledgeManualTrackPreference(manual,subtitleCtrl.getState()?.activeTrackId);return result; },
      setSubSize: (size) => subtitleCtrl.setPrefs({ size }),
      adjustSubDelay: (delta) => {
        const cur = Number(subtitleCtrl.getState().delaySec || 0);
        subtitleCtrl.setPrefs({ delaySec: delta === 0 ? 0 : Math.round((cur + delta) * 10) / 10 });
      },
      resetSubDelay: () => subtitleCtrl.setPrefs({ delaySec: 0 }),
      selectAudio: async (id) => {
        const manual=noteManualTrackSelection('audio',id);
        const result=await audioTrackCtrl.selectAudioTrack(id, {
          hls: state.player.hls,
          videoEl,
          onNeedRemuxAudioIdx: requestRemuxAudioTrack,
        });
        if(result?.ok)acknowledgeManualTrackPreference(manual,audioTrackCtrl.getState()?.activeAudioId);
        return result;
      },
    },
    seekBy: (sec) => seekBy(sec),
    togglePlayPause: (ripple) => togglePlayPause(ripple),
    playNextEpisode: () => advanceToNextEpisode({ auto: false }),
    toggleTheaterSide: () => {
      toggleTheaterSidePanel();
      refreshMobilePlayerUi();
    },
    toggleMute: () => {
      $('#muteBtn')?.click();
      refreshMobilePlayerUi();
    },
    setOrientation: (mode) => {
      try { window.__BIRO_NATIVE__?.setOrientation?.(mode); } catch {}
    },
    toggleSplitCompare: (on) => {
      const chk = $('#toggleSplitCompare');
      if (chk) {
        chk.checked = Boolean(on);
        chk.dispatchEvent(new Event('change'));
      } else {
        state.player.enhancement.split_compare_ratio = on ? (state.player.splitRatio || 0.5) : null;
        applyEnhancementPipeline();
      }
      refreshMobilePlayerUi();
    },
    toggleFullscreen: () => toggleFullscreen(),
    bumpHud: () => bumpHud(),
    showGestureToast: (msg, ms) => showGestureToast(msg, ms),
  });
  applyPlatformClasses();

  let platformResizeTimer = null;
  const schedulePlatformClassSync = (delay = 60) => {
    clearTimeout(platformResizeTimer);
    platformResizeTimer = setTimeout(() => {
      applyPlatformClasses();
      if (state.player.open && isTouchPlayerShell()) refreshMobilePlayerUi();
    }, delay);
  };
  window.addEventListener('resize', () => schedulePlatformClassSync(40), { passive: true });
  window.addEventListener('orientationchange', () => schedulePlatformClassSync(60), { passive: true });

  window.__biroNavigate = (view) => {
    closeMobileSheet();
    if (view === 'profile') openProfilePage();
    else if (view === 'settings') openSettingsPage(null, { pushNav: true });
    else setView(view || 'home');
  };
  window.__biroOpenSearch = () => openSearchIsland();
  window.__biroGoBack = () => navigateBack();
  window.__biroHandleBack = () => navigateBack();
  window.__biroRefreshPlatform = () => applyPlatformClasses();
  window.addEventListener('biro-toast', (e) => {
    if (e?.detail) showToast(String(e.detail));
  });
}

function bindHorizontalChipScroll(el) {
  if (!el || el.dataset.hScrollBound === '1') return;
  el.dataset.hScrollBound = '1';

  // Mouse wheel -> horizontal scroll without bleeding to parent/page
  el.addEventListener('wheel', (e) => {
    const delta = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
    if (!delta) return;
    e.preventDefault();
    e.stopPropagation();
    el.scrollLeft += delta;
  }, { passive: false });

  // Mouse drag-to-scroll with click-vs-drag threshold
  let dragging = false;
  let dragged = false;
  let startX = 0;
  let startLeft = 0;
  let activePointerId = null;

  const endDrag = () => {
    if (!dragging) return;
    dragging = false;
    el.classList.remove('is-dragging');
    if (activePointerId != null) {
      try { el.releasePointerCapture(activePointerId); } catch {}
      activePointerId = null;
    }
  };

  el.addEventListener('pointerdown', (e) => {
    if (e.pointerType === 'touch' || e.button !== 0) return;
    dragging = true;
    dragged = false;
    startX = e.clientX;
    startLeft = el.scrollLeft;
    activePointerId = e.pointerId;
  });
  el.addEventListener('pointermove', (e) => {
    if (!dragging) return;
    const dx = e.clientX - startX;
    if (!dragged && Math.abs(dx) >= 6) {
      dragged = true;
      el.classList.add('is-dragging');
      try { el.setPointerCapture(e.pointerId); } catch {}
    }
    if (dragged) {
      el.scrollLeft = startLeft - dx;
    }
  });
  el.addEventListener('pointerup', endDrag);
  el.addEventListener('pointercancel', endDrag);
  el.addEventListener('click', (e) => {
    if (dragged) {
      e.preventDefault();
      e.stopPropagation();
      dragged = false;
    }
  }, true);
}

function initMagneticCapsuleTooltips() {
  if (window.__biroMagTipBound) return;
  window.__biroMagTipBound = true;
  const tip = document.createElement('div');
  tip.className = 'biro-mag-tip';
  tip.setAttribute('role', 'tooltip');
  tip.setAttribute('aria-hidden', 'true');
  document.body.appendChild(tip);

  let activeEl = null;
  let activeSource = '';
  let showTimer = 0;

  // Strip parenthesized keyboard shortcut annotations so tooltips stay clean and concise.
  const cleanTipText = (raw) =>
    String(raw || '')
      .replace(/\s*[\(（]\s*(?:快捷键\s*)?(?:Space|ESC|Esc|Enter|Tab|Shift|Ctrl|Alt|Cmd|F\d{1,2}|[A-Z](?:\s*\/\s*(?:F\d{1,2}|[A-Z]))?|[←→↑↓](?:\s*\/\s*[←→↑↓])?)\s*[\)）]/gi, '')
      .replace(/\s*·\s*滚轮调音量/g, '')
      .trim();

  // Only show floating tooltips for explicit opt-in [data-tip] controls or disabled .pack-locked explanations.
  const resolveTipTarget = (node) => {
    if (!node || typeof node.closest !== 'function') return null;
    return node.closest('[data-tip], .pack-locked[title], .pack-locked[data-biro-tip]');
  };

  const restoreTitle = (el) => {
    if (!el || !el.dataset?.biroTip) return;
    if (!el.hasAttribute('title')) el.setAttribute('title', el.dataset.biroTip);
    delete el.dataset.biroTip;
  };
  const hide = () => {
    clearTimeout(showTimer);
    showTimer = 0;
    tip.classList.remove('is-open');
    tip.setAttribute('aria-hidden', 'true');
    if (activeEl) {
      restoreTitle(activeEl);
      activeEl = null;
      activeSource = '';
    }
  };
  const position = (el) => {
    const r = el.getBoundingClientRect();
    if (!r.width && !r.height) return hide();
    const pad = 8;
    const w = tip.offsetWidth;
    const h = tip.offsetHeight;
    let x = r.left + r.width / 2 - w / 2;
    x = Math.max(pad, Math.min(window.innerWidth - w - pad, x));
    const aboveY = r.top - h - 8;
    const placeBelow = aboveY < pad;
    const y = placeBelow ? Math.min(window.innerHeight - h - pad, r.bottom + 8) : aboveY;
    tip.style.left = `${Math.round(x)}px`;
    tip.style.top = `${Math.round(y)}px`;
    tip.style.setProperty('--tip-dir', placeBelow ? '-4px' : '4px');
  };
  const showFor = (el, source, delay = 360) => {
    const raw = el.getAttribute('data-tip') || el.getAttribute('title') || el.dataset?.biroTip || '';
    const text = cleanTipText(raw);
    if (!text) return;
    if (activeEl && activeEl !== el) restoreTitle(activeEl);
    activeEl = el;
    activeSource = source;
    if (el.hasAttribute('title')) {
      el.dataset.biroTip = el.getAttribute('title');
      el.removeAttribute('title');
    }
    clearTimeout(showTimer);
    showTimer = setTimeout(() => {
      if (activeEl !== el || !el.isConnected) return;
      tip.textContent = text;
      tip.classList.toggle('is-wrap', text.length > 22);
      position(el);
      tip.setAttribute('aria-hidden', 'false');
      tip.classList.add('is-open');
    }, delay);
  };

  document.addEventListener('pointerover', (e) => {
    if (e.pointerType === 'touch') return;
    const el = resolveTipTarget(e.target);
    if (!el) {
      if (activeEl && activeSource === 'pointer') hide();
      return;
    }
    if (el !== activeEl) showFor(el, 'pointer', 360);
  }, { passive: true });
  document.addEventListener('pointerout', (e) => {
    if (!activeEl || activeSource !== 'pointer') return;
    if (!e.relatedTarget || !activeEl.contains(e.relatedTarget)) hide();
  }, { passive: true });
  document.addEventListener('focusin', (e) => {
    const el = resolveTipTarget(e.target);
    if (el && el.matches(':focus-visible')) showFor(el, 'focus', 180);
  }, { passive: true });
  document.addEventListener('focusout', () => {
    if (activeSource === 'focus') hide();
  }, { passive: true });
  document.addEventListener('pointerdown', hide, { passive: true });
  document.addEventListener('keydown', hide, { passive: true });
  window.addEventListener('scroll', (e) => {
    if (!activeEl) return;
    if (e.target === document || e.target === window || e.target?.contains?.(activeEl)) hide();
  }, { passive: true, capture: true });
  window.addEventListener('blur', hide, { passive: true });
}

function initAccordionDetails() {
  if (window.__biroAccordionBound) return;
  window.__biroAccordionBound = true;
  const SCOPE_SELECTOR =
    '.player-popover, .m-popover, .hub-sheet-body, .settings-page-shell, .profile-page-shell, .hub-section-card, .purify-auto-stack, .player-option-fold-body';

  document.addEventListener(
    'toggle',
    (e) => {
      const target = e.target;
      if (!(target instanceof HTMLDetailsElement) || !target.open) return;
      // 1. Always close open sibling <details> under the exact same parent container.
      const parent = target.parentElement;
      if (parent) {
        for (const child of parent.children) {
          if (child instanceof HTMLDetailsElement && child !== target && child.open) {
            child.open = false;
          }
        }
      }
      // 2. Within the same popover/sheet/page scope, close any other open <details>
      // that is NOT an ancestor or descendant of the newly opened <details>.
      const scope = target.closest(SCOPE_SELECTOR);
      if (scope) {
        const allOpen = scope.querySelectorAll('details[open]');
        for (const other of allOpen) {
          if (other === target || other.contains(target) || target.contains(other)) continue;
          other.open = false;
        }
      }
    },
    true
  );
}

async function init() {
  initWindowsDesktopBridge();
  initPlatformBridge();
  if (isStaticWebRuntime()) await loadStaticWebUi();
  initMagneticCapsuleTooltips();
  initAccordionDetails();
  const earlyAiStatusPromise = fetchAiStatus();
  applySettingsToDom();
  if (isPlayerWindow()) {
    document.body.classList.add('is-player-window');
    // Reuse the exact same global keyboard shortcuts (Space/←/→/↑/↓/M/F/F11/D/A/P/L/C/G/Esc/Alt+←/mouse back)
    // and the custom context menu so the independent player window behaves identically.
    bindGlobalEvents();
    bindCustomContextMenu();
    bindPlayerControls();
    await Promise.allSettled([
      loadPersistedSettings(),
      loadPersistedUserState({ rerender: false }),
      earlyAiStatusPromise,
      fetchHardware(),
    ]);
    desktopIpc('player_window_ready');
    return;
  }
  bindGlobalEvents();
  bindCustomContextMenu();
  bindPlayerControls();
  initOnboardingGuide({
    getView: () => state.view,
    isPlayerOpen: () => Boolean(state.player.open),
    onToggle: () => syncBodyModalLock(),
    goHome: () => setView('home'),
    openProfile: (subpage) => openProfilePage(subpage || null, { pushNav: false, fast: true }),
    closeSubpage: () => closeHubSheet({ rerender: true }),
    isAlreadySeen: () => {
      if (state.settings?.onboardingGuideSeen) return true;
      // Never auto-show if backend settings failed to load (avoid false triggers on offline/error boot)
      // or if this profile already has persisted settings / watch history / favorites / library / custom sources (e.g. app update).
      if (!state.settingsLoadedFromServer && !isStaticWebRuntime()) return true;
      if (state.hasPersistedServerSettings) return true;
      if ((state.continueWatching?.length || 0) > 0) return true;
      if ((state.favorites?.length || 0) > 0) return true;
      if ((state.libraryData?.items?.length || 0) > 0) return true;
      if ((state.libraryData?.sources || []).some((s) => {
        const sid = String(s?.id || '');
        return sid && sid !== 'vod:pool' && !sid.startsWith('discover:');
      })) return true;
      if ((state.vodSources || []).some((s) => String(s?.id || '').startsWith('vod:custom:'))) return true;
      return false;
    },
    markSeen: () => {
      if (!state.settings.onboardingGuideSeen) {
        updateSettings({ onboardingGuideSeen: true }, true);
      }
    },
  });
  lanHandoff.start();
  initAutoUpdater({
    apiGet,
    apiPost,
    showToast,
    openUpdateSettings: () => openSettingsPage('system', { pushNav: true }),
  });
  if (isStaticWebRuntime()) {
    getStaticWebApi()
      .get('/api/updater/check')
      .then((m) => mountStaticWebClientDownloadButton(m))
      .catch(() => mountStaticWebClientDownloadButton());
  }
  if (window.location.hash === AI_SHORT_HASH) setView(AI_SHORT_VIEW);
  else renderHome();
  requestAnimationFrame(() => {
    updateNavGlider();
    syncMobileTabBar();
    scheduleScrollChoreography();
  });
  window.addEventListener(
    'resize',
    () => {
      applyPlatformClasses();
      updateNavGlider();
      syncAllGliders(document, { immediate: true });
      syncIslandGeometryOnResize();
      scheduleScrollChoreography();
    },
    { passive: true }
  );

  // Coalesce IME position/size changes without re-rendering either recommendation or prediction.
  window.visualViewport?.addEventListener('resize', scheduleSearchViewportSync, { passive: true });
  window.visualViewport?.addEventListener('scroll', scheduleSearchViewportSync, { passive: true });

  const settingsP = loadPersistedSettings();
  const userStateP = loadPersistedUserState();
  const hubP = Promise.resolve();
  const warmHub = () => fetchHubState(apiGet).catch(() => {});
  if (typeof requestIdleCallback === 'function') requestIdleCallback(warmHub, { timeout: 2500 }); else setTimeout(warmHub, 400);
  const vodsP = fetchVodSources();
  const libraryP = fetchLibraryData();
  Promise.allSettled([settingsP, userStateP, hubP, vodsP, libraryP]).then(() => maybeAutoStartOnboardingGuide());

  await Promise.allSettled([
    refreshDiscoverCatalog(false),
    settingsP,
    userStateP,
    hubP,
    earlyAiStatusPromise,
    vodsP,
    fetchHardware(),
    libraryP,
  ]);
  hydrateContinueWatchingMetadata();

  if (!state.discover && state.view === 'home') renderHome();
}

init();
