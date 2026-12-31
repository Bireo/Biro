// Shared settings defaults, labels, and pure mode normalizers extracted from app.js.
import { exactSuperResMode } from './player-advanced-mode-contract.js';

export const DEFAULT_SETTINGS = {
  theme: 'dark',
  reducedMotion: false,
  hoverSheen: true,
  filterLowQuality: true,
  scrubM3u8Ads: false,
  cleanLetterboxAds: true,
  defaultSuperRes: 'off',
  defaultInterp: 'off',
  defaultLut: 'none',
  defaultHdr: 'auto_passthrough',
  defaultAudioDsp: 'native',
  defaultDeband: false,
  autoSkipIntro: false,
  autoPlayNext: true,
  rememberProgress: true,
  showOneShotHints: true,
  danmakuEnabled: true,
  danmakuOpacity: 0.8,
  danmakuFontSize: 18,
  danmakuArea: 0.4,
  showGeekOsd: false,
  stage2Libplacebo: false,
  aiPackDir: '',
  flagshipModel: 'auto',
  vsBackend: 'auto',
  deviceName: '',
  onboardingGuideSeen: false,
};

export function getDefaultDeviceName() {
  const nat = window.__BIRO_NATIVE__;
  if (nat?.platform === 'ipados' || nat?.isIpad) return 'Biro iPad';
  if (nat?.platform === 'ios') return 'Biro iPhone';
  if (nat?.platform === 'android') return nat?.isTablet ? 'Biro Android 平板' : 'Biro Android';
  if (document.body?.classList?.contains('biro-ipad')) return 'Biro iPad';
  if (document.body?.classList?.contains('biro-mobile')) {
    const ua = navigator.userAgent || '';
    if (/iPhone|iPod/i.test(ua)) return 'Biro iPhone';
    if (/Android/i.test(ua)) return 'Biro Android';
    return 'Biro 移动端';
  }
  return 'Biro 桌面端';
}

export function normalizeDeviceNameForPlatform(name) {
  const trimmed = String(name || '').trim();
  const isTouch =
    Boolean(window.__BIRO_NATIVE__?.platform) ||
    document.body?.classList?.contains('biro-mobile') ||
    document.body?.classList?.contains('biro-ipad');
  if (!trimmed || (isTouch && (trimmed === 'Biro 桌面端' || trimmed === 'Biro 影院'))) {
    return getDefaultDeviceName();
  }
  return trimmed;
}

export const SR_LABELS = {
  off: '关闭',
  fsr_easu: '轻量通用 (FSR EASU)',
  cas_light: 'CAS 原生锐化',
  rtx_vsr: 'RTX VSR 驱动路径',
  art_cnn_c4_f32: 'ArtCNN C4F32',
  artcnn_dml_c4f16: 'ArtCNN C4F16 DirectML ×2',
  artcnn_dml_c4f32: 'ArtCNN C4F32 DirectML ×2',
  art_cnn_c4_f16: 'ArtCNN C4F16',
  anime4k_large: 'Anime4K L',
  anime4k_medium: 'Anime4K M',
  anime4k_small: 'Anime4K S',
  span_onnx: '旗舰 AI (SPAN ×2)',
  animejanai_onnx: '旗舰 AI (AnimeJaNai)',
  real_esrgan_onnx: '旗舰 AI (APISR ×2)',
};

export const SR_SETTINGS_OPTIONS = [
  ['off', '关闭'],
  ['fsr_easu', '轻量通用'],
  ['art_cnn_c4_f32', '实拍影院'],
  ['anime4k_large', '动漫专线'],
  ['span_onnx', '旗舰 AI · SPAN'],
  ['real_esrgan_onnx', '旗舰 AI · APISR ×2'],
  ['animejanai_onnx', '旗舰 AI · AnimeJaNai'],
];

export function normalizeSuperResMode(mode) { return exactSuperResMode(mode); }

export function normalizeFlagshipModel(model) {
  // Existing real_esrgan_onnx was the APISR asset key. Never silently map it to SPAN.
  if (model === 'span_onnx' || model === 'real_esrgan_onnx') return model;
  if (model === 'apisr_onnx') return 'real_esrgan_onnx';
  if (model === 'animejanai_onnx' || model === 'anime_janai_onnx') return 'animejanai_onnx';
  return 'auto';
}

export function normalizeWatermarkMode(mode) {
  if (!mode || mode === 'off') return 'off';
  if (mode === 'alpha_deblend') return 'alpha_deblend';
  if (mode === 'auto_temporal' || mode === 'auto_ai_inpaint') return 'auto_temporal';
  return 'off';
}

export const INTERP_LABELS = {
  off: '原帧率',
  temporal_smooth: '影院平滑',
  rife_lite_half_scale: '旧 RIFE 请求（未确认）',
  rife_v4_25_lite: 'RIFE 4.25 Lite',
  rife_v4_26_heavy: 'RIFE 4.26 Heavy',
};

export const LUT_LABELS = {
  none: '原色',
  cinema_vivid: '臻彩影院',
  anime_clear: '通透动漫',
  film_dark: '胶片暗调',
  night_warm: '护眼暖光',
};

export const HDR_LABELS = {
  auto_passthrough: '关闭',
  placebo_tone_map: '电影映射',
  placebo_inverse_hdr: '臻彩 HDR',
  rtx_video_hdr: 'RTX HDR',
};

export const AUDIO_LABELS = {
  native: '原声',
  spatial_hrtf: '空间环绕',
  night_dialogue_boost: '人声增强',
  spatial_night_combo: '环绕+人声',
};

export const HOT_SEARCH_TAGS = [
  '仙逆',
  '庆余年',
  '哪吒之魔童闹海',
  '凡人修仙传',
  '沙丘2',
  '斗破苍穹',
  '鬼灭之刃',
  '花儿与少年',
];

export const KIND_LABELS = {
  all: '全部',
  movie: '电影',
  series: '剧集',
  anime: '动漫',
  variety: '综艺',
  documentary: '纪录片',
};

export const CATALOG_CONFIGS = {
  all: {
    title: '全部片库',
    sub: '聚合全网多源高清片库 · 自由组合大类、细分题材、地区与年份',
    subs: ['全部', '国漫', '日漫', '国产剧', '韩剧', '日剧', '欧美剧', '动作片', '科幻片', '喜剧片', '悬疑片', '大陆综艺', '日韩综艺'],
  },
  movie: {
    title: '电影',
    sub: '华语大片与全球高分院线 · 自动拦截枪版低清与重复源',
    subs: ['全部', '华语电影', '动作片', '科幻片', '喜剧片', '爱情片', '悬疑片', '剧情片', '恐怖片', '战争片', '动画片', '纪录片'],
  },
  series: {
    title: '剧集',
    sub: '国产热剧、韩剧、日剧、美剧与港台泰剧全集直连',
    subs: ['全部', '国产剧', '韩剧', '日剧', '欧美剧', '港台剧', '泰剧'],
  },
  anime: {
    title: '动漫',
    sub: '热播国漫、当季日漫、欧美动画与剧场版全库同步更新',
    subs: ['全部', '国漫', '日漫', '欧美动漫', '动漫电影'],
  },
  variety: {
    title: '综艺',
    sub: '大陆热门真人秀、港台综艺与日韩口碑脱口秀',
    subs: ['全部', '大陆综艺', '港台综艺', '日韩综艺', '欧美综艺'],
  },
  ai_short_drama: {
    title: 'AI短剧',
    sub: 'AI短剧',
    subs: ['全部', 'AI真人剧', 'AI漫剧', 'AI动画短剧', '其他'],
  },
};

export const AI_SHORT_CATEGORY_KEYS = Object.freeze({ 全部: 'all', AI真人剧: 'live_action', AI漫剧: 'comic', AI动画短剧: 'animation', 其他: 'unknown' });

export const CATALOG_REGIONS = ['全部', '中国大陆', '中国港台', '日本', '韩国', '欧美', '其他'];
export const CATALOG_YEARS = ['全部', '2026', '2025', '2024', '2023', '2020-2022', '更早'];
export const CATALOG_SORTS = [
  ['hot', '综合热度'],
  ['newest', '最新上线'],
  ['rating', '高分口碑'],
];
export const CATALOG_SOURCE_FILTERS = [
  ['all', '全部片源'],
  ['hd_clean', '标称高清'],
  ['high_score', '高分佳作'],
  ['completed', '完结'],
];

export const HOME_HOT_TABS = [
  { id: 'hot_all', label: '综合热播', navKind: 'all', navSub: '全部' },
  { id: 'series', label: '华语热剧', navKind: 'series', navSub: '国产剧' },
  { id: 'cn_anime', label: '热门国漫', navKind: 'anime', navSub: '国漫' },
  { id: 'jp_anime', label: '当季日漫', navKind: 'anime', navSub: '日漫' },
  { id: 'movies', label: '华语大片', navKind: 'movie', navSub: '华语电影' },
  { id: 'variety', label: '口碑综艺', navKind: 'variety', navSub: '大陆综艺' },
];

export const SVG_PLAY = `<svg viewBox="0 0 24 24" width="15" height="15" fill="currentColor"><path d="M7 5.2a1 1 0 0 1 1.52-.85l10.6 6.8a1 1 0 0 1 0 1.7l-10.6 6.8A1 1 0 0 1 7 18.8V5.2z"></path></svg>`;
export const SVG_PAUSE = `<svg viewBox="0 0 24 24" width="24" height="24" fill="currentColor"><rect x="6" y="4.5" width="4.2" height="15" rx="1.4"></rect><rect x="13.8" y="4.5" width="4.2" height="15" rx="1.4"></rect></svg>`;
export const SVG_PLAY_LG = `<svg viewBox="0 0 24 24" width="24" height="24" fill="currentColor"><path d="M6.5 4.8a1 1 0 0 1 1.52-.85l11.2 7.2a1 1 0 0 1 0 1.7l-11.2 7.2A1 1 0 0 1 6.5 19.2V4.8z"></path></svg>`;
export const SVG_INFO = `<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="9"></circle><path d="M12 16v-4M12 8h.01"></path></svg>`;
export const SVG_CHEVRON_L = `<svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 18l-6-6 6-6"></path></svg>`;
export const SVG_CHEVRON_R = `<svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 18l6-6-6-6"></path></svg>`;
