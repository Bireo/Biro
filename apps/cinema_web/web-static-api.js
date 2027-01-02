// Biro Static Web Cinema API (GitHub Pages Pure-Static Mode)
// Static JSON + localStorage + optional live CORS MacCMS search for explicit search submission only.
import { CatalogSuggestionIndex, catalogSuggestionEntry, staticSuggestionResponse } from './search-suggest-index.js';

const SETTINGS_KEY = 'biro_static_settings_v1';
const PROGRESS_KEY = 'biro_static_progress_v1';
const OFFICIAL_RELEASES_PAGE='https://github.com/Bireo/Biro/releases';
const OFFICIAL_RELEASE_API='https://api.github.com/repos/Bireo/Biro/releases/latest';

const CURATED_VOD_SOURCES = [
  { id: 'ikun', name: '爱坤高清', api_url: 'https://ikunzyapi.com/api.php/provide/vod/', enabled: true, ad_free: true, readonly: true },
  { id: 'iqiyi', name: '爱奇艺云源', api_url: 'https://iqiyizyapi.com/api.php/provide/vod', enabled: true, ad_free: false, readonly: true },
  { id: 'maotai', name: '茅台高清', api_url: 'https://caiji.maotaizy.cc/api.php/provide/vod/', enabled: true, ad_free: true, readonly: true },
  { id: 'mdzy', name: '魔都 1080P', api_url: 'https://www.mdzyapi.com/api.php/provide/vod/', enabled: true, ad_free: true, readonly: true },
  { id: 'jyzy', name: '金鹰高清', api_url: 'https://jyzyapi.com/provide/vod/', enabled: true, ad_free: true, readonly: true },
  { id: 'hongniu', name: '红牛影源', api_url: 'https://www.hongniuzy2.com/api.php/provide/vod/', enabled: true, ad_free: true, readonly: true },
  { id: '360zy', name: '360 高清', api_url: 'https://360zy.com/api.php/provide/vod/', enabled: true, ad_free: false, readonly: true },
  { id: 'yinghua', name: '樱花动漫', api_url: 'https://m3u8.apiyhzy.com/api.php/provide/vod/', enabled: true, ad_free: false, readonly: true },
];

const LQ_RE = /(TC|TS|CAM|HDTC|HDTS|抢版|枪版|预告|先导|片花|解说|伦理|福利|写真|色情|三级|里番|情色|成人)/i;
// Ordinary suggestions preserve the backend's unconditional blocked-category policy,
// independently of the optional low-quality filter.
const SUGGEST_BLOCKED = /(伦理|福利|成人|里番|写真|三级|情色|色情|午夜|美女|热舞|短剧|爽文|女频|反转|有声|解说|预告|花絮|体育|足球|篮球|赛事)/u;

const DEFAULT_MIRRORS = [
  { id: 'gh_proxy_com', label: '国内加速 1', prefix: 'https://gh-proxy.com/' },
  { id: 'gh_proxy_org', label: '国内加速 2', prefix: 'https://gh-proxy.org/' },
  { id: 'hk_gh_proxy', label: '香港加速', prefix: 'https://hk.gh-proxy.org/' },
  { id: 'moeyy', label: '国内加速 3', prefix: 'https://github.moeyy.xyz/' },
  { id: 'official', label: 'GitHub 直连', prefix: '' },
];
const ESIGN_SOURCE_DEFAULT = 'https://bireo.github.io/Biro/esign-source.json';
const ESIGN_SOURCE_CN = 'https://bireo.github.io/Biro/esign-source-cn.json';
const FALLBACK_UPDATE_JSON_URL = 'https://cdn.jsdelivr.net/gh/Bireo/Biro@main/docs/update.json';
const DEFAULT_MANIFEST = {
  version: '1.0.20',
  tag: 'v1.0.20',
  released_at: null,
  repo: 'Bireo/Biro',
  release_url: `${OFFICIAL_RELEASES_PAGE}/tag/v1.0.20`,
  web_url: 'https://bireo.github.io/Biro/',
  esign_source_url: ESIGN_SOURCE_DEFAULT,
  esign_source_cn_url: ESIGN_SOURCE_CN,
  notes: ['多源高清聚合与 4K 网盘免囤片直连', '国内加速下载与全能签双线路源'],
  mirrors: DEFAULT_MIRRORS,
  platforms: {
    windows: { filename: 'Biro_1.0.20_x64-setup.exe', url: `${OFFICIAL_RELEASES_PAGE}/download/v1.0.20/Biro_1.0.20_x64-setup.exe`, size: 0, sha256: '' },
    android: { filename: 'Biro-Android-1.0.20.apk', url: `${OFFICIAL_RELEASES_PAGE}/download/v1.0.20/Biro-Android-1.0.20.apk`, size: 0, sha256: '' },
    ios: { filename: 'Biro-iOS-1.0.20.ipa', url: `${OFFICIAL_RELEASES_PAGE}/download/v1.0.20/Biro-iOS-1.0.20.ipa`, size: 0, sha256: '' },
  },
  trusted_release: false,
};
function normalizePagesManifest(raw) {
  if (!raw || typeof raw !== 'object') return null;
  const version = String(raw.version || '').trim();
  if (!/^(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)$/.test(version)) return null;
  const tag = String(raw.tag || `v${version}`).trim();
  const mirrors = Array.isArray(raw.mirrors) && raw.mirrors.length ? raw.mirrors : DEFAULT_MIRRORS;
  const notes = Array.isArray(raw.notes) ? raw.notes.map((x) => String(x || '').trim()).filter(Boolean).slice(0, 8) : [];
  const platforms = raw.platforms && typeof raw.platforms === 'object' ? raw.platforms : DEFAULT_MANIFEST.platforms;
  return {
    ...DEFAULT_MANIFEST,
    ...raw,
    version,
    tag,
    release_url: `${OFFICIAL_RELEASES_PAGE}/tag/${tag}`,
    esign_source_url: String(raw.esign_source_url || ESIGN_SOURCE_DEFAULT),
    esign_source_cn_url: String(raw.esign_source_cn_url || ESIGN_SOURCE_CN),
    notes,
    mirrors,
    platforms,
    trusted_release: true,
  };
}
function officialStaticMetadata(body){
  const tag=String(body?.tag_name||'');
  if(!/^[v](?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)$/.test(tag)||body?.draft!==false||body?.prerelease!==false||
    !Number.isSafeInteger(body?.id)||body.id<=0||body.html_url!==OFFICIAL_RELEASES_PAGE+'/tag/'+tag||
    body.url!=='https://api.github.com/repos/Bireo/Biro/releases/'+body.id)return null;
  if(Array.isArray(body.assets)&&body.assets.some(a=>String(a?.name||'').toLowerCase().startsWith('biro-android-mobile-')))return null;
  return {...DEFAULT_MANIFEST,trusted_release:true,tag,version:tag.slice(1),release_url:OFFICIAL_RELEASES_PAGE+'/tag/'+tag,
    released_at:typeof body.published_at==='string'?body.published_at:null};
}

function readStorage(key, fallback) {
  try {
    const raw = localStorage.getItem(key);
    return raw ? JSON.parse(raw) : fallback;
  } catch {
    return fallback;
  }
}

function writeStorage(key, value) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // ignore storage quota errors
  }
}

function escHtml(str) {
  return String(str ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

function normKey(raw) {
  return String(raw || '')
    .toLowerCase()
    .replace(/[\s·\-_:：（）()【】\[\]《》'".,!?！？]/g, '');
}

function isLowQualityItem(item) {
  const text = `${item?.title || ''} ${item?.quality || ''} ${item?.episodeLabel || ''} ${item?.sub_category || ''} ${item?.sub || ''}`;
  return LQ_RE.test(text);
}

function isAdmittedStaticSuggestion(item) {
  if (!item || item.ai_short || item.kind === 'short_drama' || /^ai-short:/i.test(String(item.id || ''))) return false;
  if (item.local_path || item.source_path || /^(local|private|webdav|smb|emby|jellyfin)$/i.test(String(item.source_kind || ''))) return false;
  return !SUGGEST_BLOCKED.test([item.title, item.sub_category, item.type_name, item.sub].filter(Boolean).join(' '));
}

function isHttpsM3u8(url) {
  return typeof url === 'string' && /^https:\/\/.+\.m3u8(\?.*)?$/i.test(url.trim());
}

function parseYearNumber(val) {
  const m = String(val || '').match(/\d{4}/);
  return m ? Number(m[0]) : 0;
}

function matchYearFilter(itemYear, filterYear) {
  if (!filterYear || filterYear === '全部' || filterYear === 'all') return true;
  const y = parseYearNumber(itemYear);
  if (!y) return false;
  if (filterYear === '更早') return y < 2020;
  const range = String(filterYear).match(/^(\d{4})\s*-\s*(\d{4})$/);
  if (range) {
    const lo = Math.min(Number(range[1]), Number(range[2]));
    const hi = Math.max(Number(range[1]), Number(range[2]));
    return y >= lo && y <= hi;
  }
  return String(y) === String(filterYear).trim();
}

function matchRegionFilter(itemRegion, filterRegion) {
  if (!filterRegion || filterRegion === '全部' || filterRegion === 'all') return true;
  const r = String(itemRegion || '').trim();
  const f = String(filterRegion).trim();
  if (!r) return f === '其他';
  if (r === f || r.includes(f) || f.includes(r)) return true;
  if (f === '中国大陆') return /大陆|内地|中国(?!香港|台湾|港台)/.test(r);
  if (f === '中国港台') return /香港|台湾|港台/.test(r);
  if (f === '欧美') return /美国|英国|法国|德国|加拿大|澳大利亚|西班牙|意大利|欧洲|欧美/.test(r);
  return false;
}

function matchSubFilter(item, filterSub) {
  if (!filterSub || filterSub === '全部' || filterSub === 'all') return true;
  const f = String(filterSub).trim();
  const hay = [
    item.sub_category,
    item.sub,
    ...(Array.isArray(item.genres) ? item.genres : []),
    ...(Array.isArray(item.tags) ? item.tags : []),
  ]
    .filter(Boolean)
    .join(' ');
  if (f === '纪录片') return item.kind === 'documentary' || /纪录片|记录片/.test(hay);
  if (f === '动画片') return /动画片|动画电影|动漫电影/.test(hay);
  if (f === '动漫电影') return /动漫电影|动画电影|动画片|剧场版/.test(hay);
  if (f === '恐怖片') return /恐怖片|惊悚片|恐怖|惊悚/.test(hay);
  if (f === '悬疑片') return /悬疑片|犯罪片|悬疑|犯罪/.test(hay);
  if (f === '泰剧') return /泰剧|泰国剧|马泰剧/.test(hay) || (item.kind === 'series' && /泰国/.test(String(item.region || '')));
  if (hay.includes(f)) return true;
  if (f === '华语电影') return item.kind === 'movie' && /中国|大陆|内地|香港|台湾|港台/.test(String(item.region || ''));
  if (f === '国漫') return item.kind === 'anime' && /国漫|国产|大陆|内地|中国/.test(`${hay} ${item.region || ''}`);
  if (f === '日漫') return item.kind === 'anime' && /日漫|日本/.test(`${hay} ${item.region || ''}`);
  return false;
}

/**
 * Turns `/api/img?u=<encoded>` or `/api/img?url=<encoded>` directly into decoded original `https://...` URL
 * so posters render directly with `<meta name="referrer" content="no-referrer">`.
 */
export function rewriteStaticImageUrl(url) {
  if (!url || typeof url !== 'string') return '';
  const trimmed = url.trim();
  if (!trimmed) return '';
  if (trimmed.startsWith('/api/img')) {
    try {
      const u = new URL(trimmed, 'https://biro.local');
      const raw = u.searchParams.get('u') || u.searchParams.get('url') || '';
      if (!raw) return '';
      const decoded = raw.startsWith('http') ? raw : decodeURIComponent(raw);
      return decoded.replace(/^http:\/\//i, 'https://');
    } catch {
      return '';
    }
  }
  return trimmed;
}

function detectWebGL2Hardware() {
  const info = {
    gpu_name: 'WebGL 2.0 GPU',
    renderer: 'WebGL 2.0',
    vendor: 'Browser',
    os: /Win/i.test(navigator.userAgent || '')
      ? 'windows'
      : /Mac|iPhone|iPad/i.test(navigator.userAgent || '')
        ? 'darwin'
        : /Android/i.test(navigator.userAgent || '')
          ? 'android'
          : 'web',
    webgl2: false,
    is_discrete_gpu: false,
    supports_rtx_video: false,
    vram_mb: 0,
    static_web: true,
  };
  try {
    const canvas = document.createElement('canvas');
    const gl = canvas.getContext('webgl2') || canvas.getContext('webgl');
    if (gl) {
      info.webgl2 = typeof WebGL2RenderingContext !== 'undefined' && gl instanceof WebGL2RenderingContext;
      const dbg = gl.getExtension('WEBGL_debug_renderer_info');
      const renderer = dbg ? gl.getParameter(dbg.UNMASKED_RENDERER_WEBGL) : gl.getParameter(gl.RENDERER);
      const vendor = dbg ? gl.getParameter(dbg.UNMASKED_VENDOR_WEBGL) : gl.getParameter(gl.VENDOR);
      if (renderer) {
        info.renderer = String(renderer);
        info.gpu_name = String(renderer).replace(/^ANGLE \((?:[^,]+,\s*)?([^,(]+).*$/i, '$1').trim() || String(renderer);
      }
      if (vendor) info.vendor = String(vendor);
      info.is_discrete_gpu = /(NVIDIA|GeForce|RTX|GTX|Radeon RX|Arc A\d)/i.test(info.renderer);
      info.supports_rtx_video = /RTX\s*[2-5]\d{3}/i.test(info.renderer);
    }
  } catch {
    // headless or restricted context
  }
  return info;
}

function parseMacCmsPlayLines(vod, sourceName) {
  const froms = String(vod.vod_play_from || '').split('$$$');
  const urls = String(vod.vod_play_url || '').split('$$$');
  const episodeMap = new Map();
  const lines = [];

  for (let i = 0; i < urls.length; i++) {
    const groupRaw = urls[i] || '';
    if (!/\.m3u8/i.test(groupRaw)) continue;
    const fromTag = (froms[i] || '').trim() || `line${i + 1}`;
    const entries = groupRaw.split('#').filter(Boolean);
    const validEps = [];
    for (let epIdx = 0; epIdx < entries.length; epIdx++) {
      const parts = entries[epIdx].split('$');
      const rawUrl = (parts.length >= 2 ? parts[1] : parts[0] || '').trim();
      const epName = (parts.length >= 2 ? parts[0] : `第${epIdx + 1}集`).trim() || `第${epIdx + 1}集`;
      if (!isHttpsM3u8(rawUrl)) continue;
      validEps.push({ epIdx, epName, url: rawUrl });
    }
    if (!validEps.length) continue;

    const lineLabel = `${sourceName} · 1080P`;
    lines.push({
      id: `${sourceName}_${fromTag}_${i}`,
      name: lineLabel,
      label: lineLabel,
      source: sourceName,
      quality: '1080P',
      source_kind: 'vod',
      is_hls: true,
      url: validEps[0].url,
      episodes: validEps.map((e, idx) => ({ episode: idx + 1, title: e.epName, url: e.url })),
    });

    validEps.forEach((e, idx) => {
      const key = idx + 1;
      if (!episodeMap.has(key)) {
        episodeMap.set(key, { episode: key, title: e.epName, streams: [] });
      }
      const epObj = episodeMap.get(key);
      if (!epObj.streams.some((s) => s.url === e.url)) {
        epObj.streams.push({
          id: `${sourceName}_${fromTag}_${key}`,
          label: lineLabel,
          url: e.url,
          quality: '1080P',
          source_kind: 'vod',
          is_hls: true,
        });
      }
    });
  }

  const episodes = Array.from(episodeMap.values()).sort((a, b) => a.episode - b.episode);
  const streams = episodes.length === 1 ? episodes[0].streams : (episodes[0]?.streams || []);
  return { episodes, lines, streams };
}

function classifyLiveVod(vod) {
  const t = `${vod.type_name || ''} ${vod.vod_class || ''}`;
  if (/动漫|动画|番剧|国漫|日漫/.test(t)) return { kind: 'anime', sub: /日/.test(`${t} ${vod.vod_area || ''}`) ? '日漫' : '国漫' };
  if (/综艺|真人秀|脱口秀/.test(t)) return { kind: 'variety', sub: '大陆综艺' };
  if (/纪录|记录/.test(t)) return { kind: 'documentary', sub: '纪录片' };
  if (/剧|连续/.test(t)) return { kind: 'series', sub: /韩/.test(t) ? '韩剧' : /日/.test(t) ? '日剧' : /美|欧/.test(t) ? '欧美剧' : '国产剧' };
  return { kind: 'movie', sub: '华语电影' };
}

async function liveClientMacCmsSearch(query, filterLq) {
  const targets = CURATED_VOD_SOURCES.slice(0, 3);
  const results = [];
  const seen = new Set();

  await Promise.allSettled(
    targets.map(async (src) => {
      const ctrl = typeof AbortController === 'function' ? new AbortController() : null;
      const timer = ctrl ? setTimeout(() => ctrl.abort(), 3500) : null;
      try {
        const res = await fetch(`${src.api_url}?ac=detail&wd=${encodeURIComponent(query)}`, {
          signal: ctrl?.signal,
        });
        if (!res.ok) return;
        const json = await res.json();
        for (const vod of (json?.list || []).slice(0, 8)) {
          const title = String(vod.vod_name || '').trim();
          if (!title) continue;
          const liveHay = `${title} ${vod.vod_remarks || ''} ${vod.type_name || ''} ${vod.vod_class || ''}`;
          if (/(同步图片专用|请勿删除|\b(?:NBA|CBA|WCBA|LPL|UFC|WWE)\b|常规赛|季后赛|篮球|足球|体育|赛事|短剧|漫剧|动态漫|沙雕漫|AI漫剧|AI短剧)/i.test(liveHay)) continue;
          if (filterLq && LQ_RE.test(`${title} ${vod.vod_remarks || ''} ${vod.type_name || ''}`)) continue;
          const parsed = parseMacCmsPlayLines(vod, src.name);
          if (!parsed.streams.length) continue;
          const key = normKey(title);
          if (seen.has(key)) continue;
          seen.add(key);
          const { kind, sub } = classifyLiveVod(vod);
          const poster = String(vod.vod_pic || '').trim().replace(/^http:\/\//i, 'https://');
          results.push({
            id: `live_${src.id}_${vod.vod_id}`,
            kind,
            sub,
            sub_category: sub,
            title,
            poster_url: poster,
            backdrop_url: poster,
            year: String(vod.vod_year || '').slice(0, 4),
            region: String(vod.vod_area || '其他').trim(),
            rating: Number(vod.vod_douban_score || vod.vod_score || 0) || 0,
            quality: '1080P',
            episodeLabel: String(vod.vod_remarks || 'HD').trim(),
            runtime: String(vod.vod_remarks || '').trim(),
            source_label: `${src.name} · 实时直连`,
            overview: String(vod.vod_blurb || vod.vod_content || '').replace(/<[^>]+>/g, '').trim(),
            genres: String(vod.vod_class || '').split(/[,，/\s]+/).filter(Boolean).slice(0, 4),
            tags: String(vod.vod_class || '').split(/[,，/\s]+/).filter(Boolean).slice(0, 4),
            director: String(vod.vod_director || '').split(/[,，/]+/).map((s) => s.trim()).filter(Boolean),
            cast: String(vod.vod_actor || '').split(/[,，/]+/).map((s) => s.trim()).filter(Boolean),
            actors: String(vod.vod_actor || '').split(/[,，/]+/).map((s) => s.trim()).filter(Boolean),
            streams: parsed.streams,
            episodes: parsed.episodes,
            lines: parsed.lines,
          });
        }
      } catch {
        // silent fallback (CORS or timeout)
      } finally {
        if (timer) clearTimeout(timer);
      }
    })
  );

  return results;
}

export function createStaticWebApi() {
  let discoverCache = null;
  let catalogCache = null;
  let catalogLoadPromise = null;
  let aiShortCatalogCache = null;
  let aiShortLoadPromise = null;
  let manifestCache = null;
  const liveItemCache = new Map();
  const suggestionIndex = new CatalogSuggestionIndex();
  let suggestCatalogLoaded = false;
  let suggestCatalogLoad = null;

  async function fetchJsonSafe(url, fallback) {
    try {
      const res = await fetch(url, { cache: 'no-cache' });
      if (!res.ok) return fallback;
      return await res.json();
    } catch {
      return fallback;
    }
  }

  async function loadDiscover() {
    if (!discoverCache) {
      discoverCache = await fetchJsonSafe('./data/discover.json', {
        hero: [],
        hot_all: [],
        movies: [],
        series: [],
        cn_anime: [],
        jp_anime: [],
        anime: [],
        variety: [],
        documentary: [],
        calendar: [],
        quality_stats: { sources_queried: CURATED_VOD_SOURCES.length, filtered_low_quality: 0 },
      });
    }
    return discoverCache;
  }

  async function loadCatalog() {
    if (catalogCache) return catalogCache;
    if (!catalogLoadPromise) catalogLoadPromise = (async () => {
      const loaded = await fetchJsonSafe('./data/catalog.json', null);
      if (loaded && Array.isArray(loaded.items)) {
        catalogCache = loaded;
        return loaded;
      }
      // Preserve legacy explicit catalog fallback, but do not cache a transport
      // failure as a successful empty catalog (typeahead must be able to retry).
      return { generated_at: new Date().toISOString(), sources_queried: 0, filtered_low_quality: 0, items: [] };
    })().finally(() => { catalogLoadPromise = null; });
    return await catalogLoadPromise;
  }

  function aiYearBucket(year) {
    const y = parseYearNumber(year);
    if (!y) return null;
    if (y >= 2023) return String(y);
    if (y >= 2020) return '2020-2022';
    return '更早';
  }

  function matchAiYear(itemYear, filterYear) {
    if (!filterYear || filterYear === '全部' || filterYear === 'all') return true;
    const y = parseYearNumber(itemYear);
    if (!y) return false;
    if (filterYear === '2020-2022') return y >= 2020 && y <= 2022;
    if (filterYear === '更早') return y < 2020;
    return String(y) === String(filterYear).trim();
  }

  function toAiShortCard(item, sourceCountOverride = null) {
    const { episodes: _e, lines: _l, streams: _s, ...card } = item;
    if (card.ai_short && Number.isSafeInteger(sourceCountOverride) && sourceCountOverride > 0) {
      card.ai_short = { ...card.ai_short, source_count: sourceCountOverride };
    }
    return card;
  }

  function dedupAiDisplayItems(items) {
    const groups = new Map();
    for (const it of items) {
      const key = normKey(it.title) || String(it.id);
      if (!groups.has(key)) groups.set(key, []);
      groups.get(key).push(it);
    }
    const out = [];
    for (const group of groups.values()) {
      const distinctSources = new Set(group.map((x) => x.source_id).filter(Boolean)).size || 1;
      group.sort((a, b) => {
        const aNative = a.ai_short?.availability === 'native_source' ? 1 : 0;
        const bNative = b.ai_short?.availability === 'native_source' ? 1 : 0;
        if (bNative !== aNative) return bNative - aNative;
        const aPoster = a.poster_url ? 1 : 0;
        const bPoster = b.poster_url ? 1 : 0;
        if (bPoster !== aPoster) return bPoster - aPoster;
        const epDiff = (b.episodes?.length || 0) - (a.episodes?.length || 0);
        if (epDiff !== 0) return epDiff;
        return (Number(b.hot_score) || Number(b.heat_score) || 0) - (Number(a.hot_score) || Number(a.heat_score) || 0);
      });
      out.push({ item: group[0], sourceCount: distinctSources });
    }
    return out;
  }

  function buildAiShortDetailResponse(item) {
    const card = toAiShortCard(item);
    let episodes = [];
    let streams = [];
    let lines = [];
    if (item.ai_short?.availability === 'official_watch') {
      const links = Array.isArray(item.ai_short.official_episode_links) ? item.ai_short.official_episode_links : [];
      episodes = links.map((e) => ({
        id: e.episode_id,
        season: 0,
        episode: e.number,
        title: e.title,
        overview: '',
        thumbnail: null,
        released: null,
        streams: [],
      }));
    } else if (Array.isArray(item.episodes) && item.episodes.length) {
      const quality = item.quality || '1080P';
      const label = `${item.source_label || 'AI短剧片源'} · ${quality}`;
      episodes = item.episodes.map((ep, idx) => {
        const epNum = Number(ep.episode) || idx + 1;
        const epStreams = ep.url ? [{
          id: `${item.source_id || 'ai'}:ep${epNum}`,
          label,
          quality,
          url: ep.url,
          format: 'hls',
          is_hls: true,
          source_kind: 'vod',
          note: 'AI短剧专区 · 原片源线路（制作方式由片源声明）',
        }] : [];
        return {
          id: ep.id || `${item.id}:e${epNum}`,
          season: Number(ep.season) || 1,
          episode: epNum,
          title: ep.title || `第${epNum}集`,
          overview: '',
          thumbnail: card.poster_url || null,
          released: card.year || null,
          streams: epStreams,
        };
      });
      streams = episodes[0]?.streams || [];
      lines = streams.map((s, idx) => ({
        id: s.id || `line_${idx}`,
        name: s.label || label,
        label: s.label || label,
        quality: s.quality || quality,
        url: s.url,
        is_hls: true,
      }));
    }
    const detail = { item: card, episodes, streams, lines, similar: [], ai_short: card.ai_short };
    return {
      ok: true,
      ...detail,
      detail,
      hub_streams: [],
      pansou_hits: [],
      magnet_hits: [],
      priority_policy: '4k_first',
    };
  }

  function indexAiShortSuggestions(data) {
    for (const item of Array.isArray(data?.items) ? data.items : []) {
      const entry = catalogSuggestionEntry(toAiShortCard(item), {
        scope: 'ai_short_drama',
        lowQuality: isLowQualityItem(item),
      });
      if (entry) suggestionIndex.upsert(entry);
    }
  }

  async function loadAiShortCatalog() {
    if (aiShortCatalogCache) return aiShortCatalogCache;
    if (!aiShortLoadPromise) aiShortLoadPromise = (async () => {
      const loaded = await fetchJsonSafe('./data/ai-short-dramas.json', null);
      if (loaded && Array.isArray(loaded.items)) {
        aiShortCatalogCache = loaded;
        indexAiShortSuggestions(loaded);
        return loaded;
      }
      return null;
    })().finally(() => { aiShortLoadPromise = null; });
    return await aiShortLoadPromise;
  }

  function updateStaticSuggestion(item){
    const entry=isAdmittedStaticSuggestion(item)?catalogSuggestionEntry(item,{lowQuality:isLowQualityItem(item)}):null;
    if(entry)suggestionIndex.upsert(entry);
    else if(typeof item?.kind==='string'&&typeof item?.id==='string')suggestionIndex.remove('catalog',item.kind,item.id);
  }
  async function loadSuggestionCatalog() {
    if (suggestCatalogLoaded) return;
    if (!suggestCatalogLoad) suggestCatalogLoad = (async () => {
      // No partial query reaches the network. This fetch is a fixed same-origin bundled data file.
      const [catalog, discover, aiCatalog] = await Promise.all([
        loadCatalog(),
        loadDiscover(),
        loadAiShortCatalog().catch(() => null),
      ]);
      if (!catalogCache && !aiCatalog) throw new Error('Suggestion catalog unavailable');
      const pools = [catalog?.items, discover?.hero, discover?.hot_all, discover?.movies,
        discover?.series, discover?.cn_anime, discover?.jp_anime, discover?.anime,
        discover?.variety, discover?.documentary, [...liveItemCache.values()]];
      for (const items of pools) for (const item of (Array.isArray(items)?items:[])) {
        updateStaticSuggestion(item);
      }
      if (aiCatalog) indexAiShortSuggestions(aiCatalog);
      suggestCatalogLoaded = true;
    })().finally(() => { suggestCatalogLoad = null; });
    await suggestCatalogLoad;
  }

  async function loadUpdateManifest() {
    if (manifestCache?.trusted_release) return manifestCache;
    const sources = [
      `./update.json?t=${Math.floor(Date.now() / 60000)}`,
      FALLBACK_UPDATE_JSON_URL,
    ];
    for (const url of sources) {
      const ctrl = new AbortController();
      const timer = setTimeout(() => ctrl.abort(), 5000);
      try {
        const res = await fetch(url, { cache: 'no-store', credentials: 'omit', signal: ctrl.signal });
        if (!res.ok) continue;
        const parsed = normalizePagesManifest(await res.json());
        if (parsed) {
          manifestCache = parsed;
          return manifestCache;
        }
      } catch {
      } finally {
        clearTimeout(timer);
      }
    }
    const ctrl = new AbortController();
    const timer = setTimeout(() => ctrl.abort(), 5000);
    try {
      const res = await fetch(OFFICIAL_RELEASE_API, { redirect: 'error', cache: 'no-store', credentials: 'omit', signal: ctrl.signal, headers: { Accept: 'application/vnd.github+json' } });
      if (res.ok && res.url === OFFICIAL_RELEASE_API) {
        const data = officialStaticMetadata(await res.json());
        if (data) manifestCache = data;
      }
    } catch {
    } finally {
      clearTimeout(timer);
    }
    return manifestCache?.trusted_release ? manifestCache : { ...DEFAULT_MANIFEST };
  }

  function getLocalContinueWatching() {
    const cw = readStorage('cinema_cw_v2', []);
    if (Array.isArray(cw) && cw.length) return cw;
    const prog = readStorage(PROGRESS_KEY, {});
    return Object.values(prog || {})
      .filter((p) => p && p.media_id)
      .sort((a, b) => Number(b.updated_at || 0) - Number(a.updated_at || 0))
      .slice(0, 20);
  }

  function findItemInAllSources(catalog, discover, id, titleHint = '') {
    if (id && liveItemCache.has(id)) return liveItemCache.get(id);
    const allPools = [
      ...(catalog?.items || []),
      ...(discover?.hero || []),
      ...(discover?.hot_all || []),
      ...(discover?.movies || []),
      ...(discover?.series || []),
      ...(discover?.anime || []),
      ...(discover?.variety || []),
      ...(discover?.documentary || []),
    ];
    if (id) {
      const exact = allPools.find((it) => String(it?.id) === String(id));
      if (exact) return exact;
    }
    if (titleHint) {
      const tk = normKey(titleHint);
      const byTitle = allPools.find((it) => normKey(it?.title) === tk);
      if (byTitle) return byTitle;
    }
    return null;
  }

  function buildDetailResponse(item, catalog) {
    if (!item) return { ok: false, error: '未找到影片详情' };
    const rawLines = Array.isArray(item.lines) ? item.lines : [];
    const expandEpisode = (ep, idx) => {
      const epNum = Number(ep.episode ?? ep.e) || idx + 1;
      const title = ep.title ?? ep.t ?? `第${epNum}集`;
      if (Array.isArray(ep.streams)) return { episode: epNum, title, streams: ep.streams };
      if (Array.isArray(ep.s)) {
        const streams = ep.s
          .map(([li, url], sIdx) => {
            const ln = rawLines[li] || {};
            return {
              id: `${ln.id || `line_${li ?? sIdx}`}_ep${epNum}`,
              label: ln.label || ln.name || `高清线路 ${(li ?? sIdx) + 1}`,
              url,
              quality: ln.quality || item.quality || '1080P',
              source_kind: 'vod',
              is_hls: isHttpsM3u8(url),
            };
          })
          .filter((s) => Boolean(s.url));
        return { episode: epNum, title, streams };
      }
      return { episode: epNum, title, streams: [] };
    };
    const rawEpisodes = Array.isArray(item.episodes) && item.episodes.length
      ? item.episodes
      : item.streams?.length
        ? [{ episode: 1, title: item.episodeLabel || '正片', streams: item.streams }]
        : [];
    const episodes = rawEpisodes.map(expandEpisode);
    const streams = Array.isArray(item.streams) && item.streams.length
      ? item.streams
      : (episodes[0]?.streams || []);
    const lines = rawLines.length
      ? rawLines
      : streams.map((s, idx) => ({
          id: s.id || `line_${idx}`,
          name: s.label || `高清线路 ${idx + 1}`,
          label: s.label || `高清线路 ${idx + 1}`,
          quality: s.quality || '1080P',
          url: s.url,
          is_hls: isHttpsM3u8(s.url),
        }));

    const similar = (catalog?.items || [])
      .filter((c) => c.id !== item.id && (c.kind === item.kind || (c.sub_category && c.sub_category === item.sub_category)))
      .slice(0, 12)
      .map(({ episodes: _e, lines: _l, streams: _s, ...card }) => card);

    const detail = { item, streams, episodes, lines, similar };
    return {
      ok: true,
      ...detail,
      detail,
      hub_streams: [],
      pansou_hits: [],
      magnet_hits: [],
      priority_policy: '4k_first',
    };
  }

  async function handle(rawPath, { method = 'GET', body = null } = {}) {
    const m = String(method || 'GET').toUpperCase();
    const parsed = new URL(rawPath, 'https://biro.local');
    const pathname = parsed.pathname;
    const qs = parsed.searchParams;

    // 1. Health
    if (pathname === '/api/health') {
      const manifest = await loadUpdateManifest();
      return {
        ok: true,
        mode: 'github-pages-web',
        version: manifest?.version || DEFAULT_MANIFEST.version,
        static_web: true,
      };
    }

    // 2. Discover
    if (pathname === '/api/discover') {
      const discover = await loadDiscover();
      const filterLq = qs.get('filter_low_quality') === 'true' || qs.get('filter_lq') === 'true';
      const clean = (arr) => (Array.isArray(arr) ? (filterLq ? arr.filter((x) => !isLowQualityItem(x)) : arr) : []);
      const payload = {
        ...discover,
        hero: clean(discover.hero),
        hot_all: clean(discover.hot_all),
        movies: clean(discover.movies),
        series: clean(discover.series),
        cn_anime: clean(discover.cn_anime),
        jp_anime: clean(discover.jp_anime),
        anime: clean(discover.anime),
        variety: clean(discover.variety),
        documentary: clean(discover.documentary),
        continue_watching: getLocalContinueWatching(),
        static_web: true,
      };
      return { ok: true, discover: payload, data: payload };
    }

    // 3. Catalog
    if (pathname === '/api/catalog') {
      const catalog = await loadCatalog();
      const kind = (qs.get('kind') || 'all').toLowerCase();
      const sub = qs.get('sub') || '全部';
      const area = qs.get('area') || qs.get('region') || '全部';
      const year = qs.get('year') || '全部';
      const sort = (qs.get('sort') || 'hot').toLowerCase();
      const page = Math.max(1, Number(qs.get('page') || 1) || 1);
      const limit = Math.max(1, Math.min(60, Number(qs.get('limit') || 24) || 24));
      const filterLq = qs.get('filter_lq') === 'true' || qs.get('filter_low_quality') === 'true';

      let items = Array.isArray(catalog.items) ? catalog.items.slice() : [];
      let filteredLqCount = 0;
      if (filterLq) {
        const before = items.length;
        items = items.filter((it) => !isLowQualityItem(it));
        filteredLqCount = before - items.length;
      }
      if (kind && kind !== 'all') {
        items = items.filter((it) => {
          const itKind = String(it.kind || '').toLowerCase();
          if (itKind === kind) return true;
          if (kind === 'movie' && sub === '纪录片' && itKind === 'documentary') return true;
          if (kind === 'movie' && sub === '动画片' && itKind === 'anime') {
            const subAndGenres = [it.sub_category, it.sub, ...(Array.isArray(it.genres) ? it.genres : [])].join(' ');
            return /动漫电影|动画电影/.test(subAndGenres);
          }
          return false;
        });
      }

      // Compute facets before sub/area/year narrowing so filter chips remain discoverable
      const subSet = new Set();
      const areaSet = new Set();
      const yearSet = new Set();
      for (const it of items) {
        if (it.sub_category || it.sub) subSet.add(it.sub_category || it.sub);
        if (it.region) areaSet.add(it.region);
        const yn = parseYearNumber(it.year);
        if (yn >= 2000) yearSet.add(String(yn));
      }
      const facets = {
        subs: ['全部', ...Array.from(subSet)],
        areas: ['全部', ...Array.from(areaSet)],
        regions: ['全部', ...Array.from(areaSet)],
        years: ['全部', ...Array.from(yearSet).sort((a, b) => Number(b) - Number(a))],
      };

      items = items.filter(
        (it) => matchSubFilter(it, sub) && matchRegionFilter(it.region, area) && matchYearFilter(it.year, year)
      );

      if (sort === 'new' || sort === 'newest') {
        items.sort((a, b) => {
          const yd = parseYearNumber(b.year) - parseYearNumber(a.year);
          if (yd !== 0) return yd;
          return String(b.updated_at || '').localeCompare(String(a.updated_at || ''));
        });
      } else if (sort === 'score' || sort === 'rating') {
        items.sort((a, b) => (Number(b.rating) || 0) - (Number(a.rating) || 0));
      } else {
        items.sort((a, b) => (Number(b.hot_score) || Number(b.rating) || 0) - (Number(a.hot_score) || Number(a.rating) || 0));
      }

      const total = items.length;
      const start = (page - 1) * limit;
      const sliced = items.slice(start, start + limit).map(({ episodes: _e, lines: _l, streams: _s, ...card }) => card);
      const has_more = start + limit < total;
      const result = {
        kind,
        page,
        total,
        has_more,
        items: sliced,
        facets,
        sources_queried: catalog.sources_queried || CURATED_VOD_SOURCES.length,
        filtered_low_quality: (catalog.filtered_low_quality || 0) + filteredLqCount,
      };
      return { ok: true, ...result, catalog: result };
    }

    // Local cached title suggestions, deliberately separate from live explicit search.
    if (pathname === '/api/search/suggest' && m === 'GET') {
      try {
        await loadSuggestionCatalog();
        const coverage = qs.get('scope') === 'ai_short_drama' ? 'ai_provider_catalog' : 'static_catalog';
        return staticSuggestionResponse(suggestionIndex, qs, { coverage });
      } catch {
        return { ok: false, error: 'suggestion_unavailable' };
      }
    }
    if (pathname === '/api/ai-short-dramas' && m === 'GET') {
      const page = Math.max(1, Math.trunc(Number(qs.get('page') || 1) || 1));
      const pageSize = Math.max(1, Math.min(60, Math.trunc(Number(qs.get('page_size') || 24) || 24)));
      const aiCatalog = await loadAiShortCatalog();
      if (!aiCatalog) {
        return {
          ok: true, items: [], page, page_size: pageSize, total: 0, has_more: false,
          source_status: 'unavailable', sources_queried: 0, sources_succeeded: 0,
          classified_count: 0, source_options: [], snapshot_id: null,
          source_revision: 'static:0', scan_truncated: false,
          available_years: [], available_regions: [], has_ratings: false,
          stale: false, stale_sources: [],
        };
      }
      const allItems = aiCatalog.items || [];
      const category = qs.get('category') || 'all';
      const status = qs.get('status') || 'all';
      const source = qs.get('source') || 'all';
      const q = (qs.get('q') || '').trim().toLowerCase();
      const year = qs.get('year') || '全部';
      const region = qs.get('region') || '全部';
      const sort = qs.get('sort') || 'hot';
      const filterLq = qs.get('filter_low_quality') !== 'false';

      const availableYears = Array.from(new Set(allItems.map((it) => aiYearBucket(it.year)).filter(Boolean))).sort().reverse();
      const availableRegions = Array.from(new Set(allItems.map((it) => it.region).filter(Boolean))).sort();
      const hasRatings = allItems.some((it) => Number(it.rating) > 0);

      const filtered = allItems.filter((it) => {
        if (filterLq && isLowQualityItem(it)) return false;
        if (category !== 'all' && it.ai_short?.category !== category) return false;
        if (status !== 'all' && it.ai_short?.status !== status) return false;
        if (source !== 'all' && it.source_id !== source) return false;
        if (!matchAiYear(it.year, year)) return false;
        if (region !== '全部' && region !== 'all' && it.region !== region) return false;
        if (q) {
          const t = String(it.title || '').toLowerCase();
          const o = String(it.original_title || '').toLowerCase();
          if (!t.includes(q) && !o.includes(q)) return false;
        }
        return true;
      });

      const entries = source === 'all'
        ? dedupAiDisplayItems(filtered)
        : filtered.map((item) => ({ item, sourceCount: 1 }));

      entries.sort((a, b) => {
        const ia = a.item;
        const ib = b.item;
        if (sort === 'newest') {
          return String(ib.updated_at || '').localeCompare(String(ia.updated_at || ''))
            || (parseYearNumber(ib.year) - parseYearNumber(ia.year))
            || ((Number(ib.hot_score) || 0) - (Number(ia.hot_score) || 0));
        }
        if (sort === 'rating') {
          const pa = ia.poster_url ? 1 : 0;
          const pb = ib.poster_url ? 1 : 0;
          if (pb !== pa) return pb - pa;
          const ra = Number(ia.rating) || 0;
          const rb = Number(ib.rating) || 0;
          if (rb !== ra) return rb - ra;
          return (Number(ib.hot_score) || 0) - (Number(ia.hot_score) || 0);
        }
        if (sort === 'title') {
          return String(ia.title || '').localeCompare(String(ib.title || ''), 'zh-Hans-CN');
        }
        return (Number(ib.hot_score) || 0) - (Number(ia.hot_score) || 0)
          || (Number(ib.heat_score) || 0) - (Number(ia.heat_score) || 0);
      });

      const total = entries.length;
      const start = (page - 1) * pageSize;
      const pageItems = entries.slice(start, start + pageSize).map(({ item, sourceCount }) => toAiShortCard(item, sourceCount));
      const sourcesSucceeded = Number(aiCatalog.sources_succeeded) || 0;
      const sourcesFailed = Number(aiCatalog.sources_failed) || 0;
      const sourceStatus = allItems.length === 0 && !sourcesSucceeded
        ? 'unavailable'
        : total === 0
          ? 'empty'
          : sourcesFailed > 0 && sourcesSucceeded > 0
            ? 'partial'
            : 'ready';
      return {
        ok: true,
        items: pageItems,
        page,
        page_size: pageSize,
        total,
        has_more: start + pageSize < total,
        source_status: sourceStatus,
        sources_queried: Number(aiCatalog.sources_queried) || 0,
        sources_succeeded: sourcesSucceeded,
        classified_count: allItems.length,
        source_options: Array.isArray(aiCatalog.source_options) ? aiCatalog.source_options : [],
        snapshot_id: aiCatalog.snapshot_id || null,
        source_revision: aiCatalog.source_revision || 'static:0',
        scan_truncated: aiCatalog.scan_truncated === true,
        available_years: availableYears,
        available_regions: availableRegions,
        has_ratings: hasRatings,
        stale: false,
        stale_sources: [],
      };
    }
    if (pathname === '/api/ai-short-dramas/sources') {
      return { ok: false, error: '静态网页没有已授权的 AI 短剧来源管理服务' };
    }

    // 4. Search
    if (pathname === '/api/search') {
      const query = (qs.get('q') || '').trim();
      const filterLq = qs.get('filter_lq') === 'true' || qs.get('filter_low_quality') === 'true';
      const catalog = await loadCatalog();
      const qLower = query.toLowerCase();
      const qNorm = normKey(query);
      const tokens = qLower.split(/\s+/).filter(Boolean);

      const scored = [];
      for (const it of catalog.items || []) {
        if (filterLq && isLowQualityItem(it)) continue;
        const title = String(it.title || '').toLowerCase();
        const actors = (Array.isArray(it.cast) ? it.cast : Array.isArray(it.actors) ? it.actors : []).join(' ').toLowerCase();
        const director = (Array.isArray(it.director) ? it.director : [it.director || '']).join(' ').toLowerCase();
        const tags = [...(it.genres || []), ...(it.tags || []), it.sub_category || it.sub || ''].join(' ').toLowerCase();
        const hay = `${title} ${actors} ${director} ${tags}`;

        let score = 0;
        if (normKey(it.title) === qNorm) score += 120;
        else if (title.startsWith(qLower)) score += 90;
        else if (title.includes(qLower)) score += 70;
        else if (normKey(it.title).includes(qNorm) && qNorm.length >= 2) score += 60;
        else if (tokens.length && tokens.every((tk) => hay.includes(tk))) score += 40;
        else if (actors.includes(qLower) || director.includes(qLower) || tags.includes(qLower)) score += 30;

        if (score > 0) scored.push({ it, score });
      }
      scored.sort((a, b) => b.score - a.score || (Number(b.it.rating) || 0) - (Number(a.it.rating) || 0));
      let matches = scored.map((s) => {
        const { episodes: _e, lines: _l, streams: _s, ...card } = s.it;
        return card;
      });

      // Optional live client-side MacCMS search if local matches < 4
      let liveAdded = 0;
      if (query.length >= 2 && matches.length < 4) {
        const liveHits = await liveClientMacCmsSearch(query, filterLq);
        const existingKeys = new Set(matches.map((m) => normKey(m.title)));
        for (const hit of liveHits) {
          liveItemCache.set(hit.id, hit);
          updateStaticSuggestion(hit);
          const k = normKey(hit.title);
          if (!existingKeys.has(k)) {
            existingKeys.add(k);
            const { episodes: _e, lines: _l, streams: _s, ...card } = hit;
            matches.push(card);
            liveAdded++;
          }
        }
      }

      const stats = {
        total: matches.length,
        sources_queried: CURATED_VOD_SOURCES.length,
        live_added: liveAdded,
        static_web: true,
      };
      return {
        ok: true,
        query,
        items: matches,
        results: matches,
        stats,
        pansou_hits: [],
        hub: { pansou_hits: [], emby_items: [], magnet_hits: [], channels_active: [] },
      };
    }

    // 5. Detail
    if (pathname.startsWith('/api/detail/')) {
      if (pathname === '/api/detail/enrich' && m === 'POST') {
        const bodyId = String(body?.id || '');
        if (/^ai-short:/i.test(bodyId)) {
          const aiCatalog = await loadAiShortCatalog();
          const found = aiCatalog?.items?.find((it) => String(it?.id) === bodyId);
          return found
            ? buildAiShortDetailResponse(found)
            : { ok: false, error: 'AI 短剧索引已失效，请回专区刷新；不会匹配其他同名影片' };
        }
        const [catalog, discover] = await Promise.all([loadCatalog(), loadDiscover()]);
        const item = findItemInAllSources(catalog, discover, body?.id, body?.title);
        return item
          ? buildDetailResponse(item, catalog)
          : { ok: true, detail: null, item: null, streams: [], episodes: [], lines: [], similar: [] };
      }
      const parts = pathname.replace(/^\/api\/detail\//, '').split('/');
      const id = decodeURIComponent(parts.slice(1).join('/') || parts[0] || '');
      const titleHint = qs.get('title') || '';
      if (/^ai-short:/i.test(id)) {
        const aiCatalog = await loadAiShortCatalog();
        const found = aiCatalog?.items?.find((it) => String(it?.id) === String(id));
        return found
          ? buildAiShortDetailResponse(found)
          : { ok: false, error: 'AI 短剧索引已失效，请回专区刷新；不会匹配其他同名影片' };
      }
      const [catalog, discover] = await Promise.all([loadCatalog(), loadDiscover()]);
      const item = findItemInAllSources(catalog, discover, id, titleHint);
      return buildDetailResponse(item, catalog);
    }

    // 6. Playback register / fastest / health
    if (pathname === '/api/play/register' || pathname === '/api/play/fastest') {
      const list = Array.isArray(body?.candidates)
        ? body.candidates
        : Array.isArray(body?.urls)
          ? body.urls
          : body?.url
            ? [body.url]
            : [];
      let bestIndex = list.findIndex((u) => isHttpsM3u8(u));
      if (bestIndex < 0) bestIndex = 0;
      const chosen = String(list[bestIndex] || body?.url || '').trim();
      return {
        ok: true,
        proxy_url: chosen,
        stream_url: chosen,
        best_index: bestIndex,
        is_hls: /\.m3u8(\?|$)/i.test(chosen),
        token: 'static',
        direct: true,
      };
    }

    if (pathname === '/api/play/health') {
      return { ok: true, healthy: true };
    }

    // 7. Settings
    if (pathname === '/api/settings') {
      if (m === 'POST') {
        const prev = readStorage(SETTINGS_KEY, {});
        const next = { ...prev, ...(body && typeof body === 'object' ? body : {}) };
        writeStorage(SETTINGS_KEY, next);
        return { ok: true, settings: next };
      }
      return { ok: true, settings: readStorage(SETTINGS_KEY, {}) };
    }

    // 8. Progress
    if (pathname === '/api/progress') {
      const store = Object.assign(Object.create(null),readStorage(PROGRESS_KEY,{})||{});
      if (m === 'POST' && body && typeof body === 'object') {
        const mediaId = String(body.media_id || body.id || '').trim();
        if (mediaId) {
          store[mediaId] = {
            ...(Object.hasOwn(store,mediaId)?store[mediaId]:{}),
            ...body,
            media_id: mediaId,
            updated_at: Date.now(),
          };
          writeStorage(PROGRESS_KEY, store);
        }
        return { ok: true, progress: store };
      }
      return { ok: true, progress: store, items: Object.values(store) };
    }

    // 9. Library
    if (pathname === '/api/library') {
      const favorites = readStorage('cinema_fav_v2', []);
      return {
        ok: true,
        items: [],
        collections: [],
        favorites: Array.isArray(favorites) ? favorites : [],
        addons: [],
        sources: [],
        cache: { used_bytes: 0, quota_mb: 0 },
        cache_policy: { auto_clear_enabled: false, auto_clear_interval_days: 7 },
        static_web: true,
      };
    }

    // 10. Hub state & VOD sources
    if (pathname === '/api/hub/state') {
      const hub = {
        static_web: true,
        priority_policy: '4k_first',
        pansou: { enabled: false, api_url: '', auto_clean_temp: true, temp_folder_name: 'BiroTempCache', drives: [], active_temp_count: 0 },
        stremio_magnet: { addons: [], rqbit_url: '', rqbit_enabled: false, allow_mobile_p2p: false, auto_delete_on_stop: true, active_torrent_count: 0 },
        emby_servers: [],
        watermark_demoted_vods: [],
        online_sources: CURATED_VOD_SOURCES,
      };
      return { ok: true, static_web: true, hub };
    }

    if (pathname === '/api/vod/sources') {
      if(m!=='GET')return {ok:false,error:'静态网页的片源设置为只读'};
      const aiCatalog = aiShortCatalogCache || await loadAiShortCatalog().catch(() => null);
      const capById = new Map((Array.isArray(aiCatalog?.source_capabilities) ? aiCatalog.source_capabilities : []).map((c) => [c.id, c]));
      return {
        ok: true,
        static_web: true,
        sources: CURATED_VOD_SOURCES.map((v) => {
          const cap = capById.get(v.id);
          return {
            ...v,
            ai_short: {
              mode: 'auto',
              state: cap?.state || 'unknown',
              categories: Array.isArray(cap?.categories) ? cap.categories : [],
              category_hints: [],
              provider_kind: 'maccms',
              metadata_only: false,
              official_watch: false,
            },
          };
        }),
      };
    }

    // 11. Hardware & AI status
    if (pathname === '/api/hardware') {
      const hardware = detectWebGL2Hardware();
      return {
        ok: true,
        hardware,
        capabilities: {
          webgl2: hardware.webgl2,
          allow_roi_ai_inpaint: false,
          native_mpv: false,
          static_web: true,
        },
      };
    }

    if (pathname === '/api/ai/status') {
      const ai = {
        mpv_gpu_ready: false,
        migan_model_ready: false,
        ffmpeg_ready: false,
        l4_sr_ready: false,
        l4_span_ready: false,
        l4_animejanai_ready: false,
        static_web: true,
      };
      return { ok: true, ...ai, ai };
    }

    // 12. Danmaku
    if (pathname === '/api/danmaku') {
      return { ok: true, comments: [] };
    }

    // 13. Updater check / status
    if(pathname==='/api/updater/check'||pathname==='/api/updater/status'){
      const manifest=await loadUpdateManifest();
      return {ok:true,has_update:false,trusted_release:manifest.trusted_release===true,download_allowed:false,
        stage:'idle',platform:'web',current_version:manifest.version,version:manifest.version,latest_version:manifest.version,tag:manifest.tag,released_at:manifest.released_at,
        notes:manifest.notes,release_url:manifest.release_url,web_url:manifest.web_url||OFFICIAL_RELEASES_PAGE,
        esign_source_url:manifest.esign_source_url||ESIGN_SOURCE_DEFAULT,
        esign_source_cn_url:manifest.esign_source_cn_url||ESIGN_SOURCE_CN,
        altstore_source_url:manifest.altstore_source_url||'',
        asset:null,platforms:manifest.platforms||{},mirrors:manifest.mirrors||DEFAULT_MIRRORS,mirrors_resolved:[],checked_at:Date.now()};
    }
    if(pathname==='/api/updater/download'||pathname==='/api/updater/install'){
      return {ok:false,error:'网页仅提供官方发布页，无法校验或启动本地安装程序',release_url:OFFICIAL_RELEASES_PAGE};
    }

    // 14. Personalized recommendations (on-device over catalog)
    if (pathname === '/api/recommend' && m === 'POST') {
      const catalog = await loadCatalog();
      const exclude = new Set(Array.isArray(body?.exclude_ids) ? body.exclude_ids : []);
      const kindW = body?.kind_weights || {};
      const subW = body?.sub_weights || {};
      const genreW = body?.genre_weights || {};
      const regionW = body?.region_weights || {};
      const offset = Math.max(0, Number(body?.offset || 0) || 0);
      const limit = Math.max(1, Math.min(30, Number(body?.limit || 12) || 12));

      const pool = (catalog.items || [])
        .filter((it) => !exclude.has(it.id))
        .map((it) => {
          let score = (Number(it.hot_score) || 50) + (Number(it.rating) || 0) * 5;
          score += Number(kindW[it.kind] || 0) * 18;
          score += Number(subW[it.sub_category || it.sub] || 0) * 15;
          score += Number(regionW[it.region] || 0) * 10;
          for (const g of it.genres || []) score += Number(genreW[g] || 0) * 10;
          return { it, score };
        })
        .sort((a, b) => b.score - a.score);

      const pageItems = pool
        .slice(offset, offset + limit)
        .map(({ it: { episodes: _e, lines: _l, streams: _s, ...card } }) => card);
      const isPersonalized = Object.keys(kindW).length > 0 || Object.keys(genreW).length > 0;
      const recommend = {
        items: pageItems,
        is_personalized: isPersonalized,
        reason_tags: isPersonalized ? Object.keys(genreW).slice(0, 3) : ['全网实时热度', '高清多线'],
        pool_size: pool.length,
      };
      return { ok: true, recommend };
    }

    // 15. Graceful static-web no-ops for desktop-only auxiliary routes
    if (pathname === '/api/packs') return { ok: true, packs: [], mirrors: [], config: {}, static_web: true };
    if (pathname === '/api/cast/dlna') return { ok: true, devices: [], static_web: true };
    if (pathname === '/api/cast/handoff/pending') return { ok: true, pending: null };
    if (pathname === '/api/native-player/live') return { ok: true, active: false };
    if (pathname === '/api/storage/paths') return { ok: true, static_web: true };
    if (pathname.startsWith('/api/purify/profile/')) return { ok: true, profile: null };

    return { ok: true, static_web: true };
  }

  return {
    isStaticWeb: true,
    handle,
    get: (path) => handle(path, { method: 'GET' }),
    post: (path, body) => handle(path, { method: 'POST', body }),
    rewriteImageUrl: rewriteStaticImageUrl,
    loadUpdateManifest,
    mountClientDownloadButton: async (manifestOverride) => {
      const m = manifestOverride || (await loadUpdateManifest());
      return mountStaticWebClientDownloadButton(m);
    },
  };
}

function isStaticWebRuntime() {
  if (typeof window === 'undefined') return false;
  if (window.__BIRO_STATIC_WEB__ === true) return true;
  return /\.github\.io$/i.test(window.location?.hostname || '');
}

function buildMirrorUrl(rawUrl, mirrorPrefix) {
  if (!rawUrl) return '';
  if (!mirrorPrefix) return rawUrl;
  return `${mirrorPrefix}${rawUrl}`;
}

function ensureDownloadModalStyles() {
  if (document.getElementById('biroStaticDlStyle')) return;
  const style = document.createElement('style');
  style.id = 'biroStaticDlStyle';
  style.textContent = `
    .biro-dl-pill {
      display: inline-flex;
      align-items: center;
      gap: 6px;
      height: 34px;
      padding: 0 13px;
      border-radius: 999px;
      border: 1px solid rgba(255, 255, 255, 0.16);
      background: rgba(255, 255, 255, 0.1);
      color: inherit;
      font-size: 12.5px;
      font-weight: 500;
      letter-spacing: 0.01em;
      cursor: pointer;
      backdrop-filter: blur(18px) saturate(160%);
      -webkit-backdrop-filter: blur(18px) saturate(160%);
      transition: transform 0.18s ease, background 0.18s ease, border-color 0.18s ease;
      white-space: nowrap;
    }
    .biro-dl-pill:hover {
      background: rgba(255, 255, 255, 0.18);
      border-color: rgba(255, 255, 255, 0.3);
      transform: translateY(-1px);
    }
    .biro-dl-backdrop {
      position: fixed;
      inset: 0;
      z-index: 9999;
      display: flex;
      align-items: center;
      justify-content: center;
      padding: 20px;
      background: rgba(4, 6, 10, 0.64);
      backdrop-filter: blur(14px);
      -webkit-backdrop-filter: blur(14px);
    }
    .biro-dl-backdrop.hidden { display: none; }
    .biro-dl-modal {
      width: 100%;
      max-width: 520px;
      border-radius: 22px;
      border: 1px solid rgba(255, 255, 255, 0.14);
      background: rgba(18, 21, 28, 0.9);
      color: #f4f6fa;
      box-shadow: 0 28px 80px rgba(0, 0, 0, 0.58);
      padding: 22px 24px 20px;
      backdrop-filter: blur(28px) saturate(160%);
      -webkit-backdrop-filter: blur(28px) saturate(160%);
    }
    .biro-dl-head {
      display: flex;
      align-items: flex-start;
      justify-content: space-between;
      gap: 12px;
      margin-bottom: 14px;
    }
    .biro-dl-title {
      margin: 0;
      font-size: 18px;
      font-weight: 600;
      display: flex;
      align-items: center;
      gap: 8px;
    }
    .biro-dl-ver {
      font-size: 11px;
      font-weight: 600;
      padding: 2px 8px;
      border-radius: 999px;
      background: rgba(94, 158, 255, 0.18);
      color: #8cc2ff;
      border: 1px solid rgba(140, 194, 255, 0.28);
    }
    .biro-dl-notes {
      margin: 6px 0 0;
      font-size: 12.5px;
      line-height: 1.55;
      color: rgba(235, 240, 248, 0.72);
    }
    .biro-dl-close {
      width: 30px;
      height: 30px;
      border-radius: 999px;
      border: 1px solid rgba(255, 255, 255, 0.14);
      background: rgba(255, 255, 255, 0.06);
      color: #e6ebf5;
      cursor: pointer;
      flex-shrink: 0;
    }
    .biro-dl-close:hover { background: rgba(255, 255, 255, 0.14); }
    .biro-dl-mirrors {
      display: flex;
      flex-wrap: wrap;
      gap: 6px;
      margin: 12px 0 16px;
    }
    .biro-dl-mirror-chip {
      padding: 5px 10px;
      border-radius: 999px;
      border: 1px solid rgba(255, 255, 255, 0.12);
      background: rgba(255, 255, 255, 0.05);
      color: rgba(235, 240, 248, 0.8);
      font-size: 11.5px;
      cursor: pointer;
      transition: background 0.15s ease, border-color 0.15s ease;
    }
    .biro-dl-mirror-chip.active {
      background: rgba(94, 158, 255, 0.22);
      border-color: rgba(140, 194, 255, 0.55);
      color: #ffffff;
    }
    .biro-dl-cards {
      display: flex;
      flex-direction: column;
      gap: 10px;
    }
    .biro-dl-card {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 12px;
      padding: 12px 14px;
      border-radius: 14px;
      border: 1px solid rgba(255, 255, 255, 0.1);
      background: rgba(255, 255, 255, 0.045);
      text-decoration: none;
      color: inherit;
      transition: background 0.16s ease, border-color 0.16s ease, transform 0.16s ease;
    }
    .biro-dl-card:hover {
      background: rgba(255, 255, 255, 0.1);
      border-color: rgba(140, 194, 255, 0.42);
      transform: translateY(-1px);
    }
    .biro-dl-card-name { font-size: 14px; font-weight: 600; }
    .biro-dl-card-file { font-size: 11.5px; color: rgba(235, 240, 248, 0.62); margin-top: 2px; word-break: break-all; }
    .biro-dl-card-cta {
      padding: 6px 12px;
      border-radius: 999px;
      background: #ffffff;
      color: #0b0d12;
      font-size: 12px;
      font-weight: 600;
      white-space: nowrap;
    }
    .biro-dl-foot {
      margin-top: 16px;
      padding-top: 12px;
      border-top: 1px solid rgba(255, 255, 255, 0.08);
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 10px;
      font-size: 12px;
      color: rgba(235, 240, 248, 0.64);
    }
    .biro-dl-foot a {
      color: #8cc2ff;
      text-decoration: none;
      font-weight: 500;
    }
    .biro-dl-foot a:hover { text-decoration: underline; }
    @media (max-width: 640px) {
      .biro-dl-pill span { display: none; }
      .biro-dl-pill { padding: 0 10px; }
    }
  `;
  document.head.appendChild(style);
}

/**
 * Injects a compact "下载客户端" pill into `#topNav .nav-right` ONLY when running in static GitHub Pages mode,
 * opening a sleek glass modal with one-click China-accelerated download links for Windows / Android / iOS
 * and one-click ESign (全能签) dual-route / CN source copy.
 */
export function mountStaticWebClientDownloadButton(updateManifest) {
  if (!isStaticWebRuntime() || typeof document === 'undefined') return null;
  if (document.getElementById('biroClientDownloadBtn')) return document.getElementById('biroClientDownloadBtn');
  const navRight = document.querySelector('#topNav .nav-right');
  if (!navRight) return null;
  ensureDownloadModalStyles();

  const incomingVer = String(updateManifest?.version || updateManifest?.latest_version || '').trim();
  const manifest = incomingVer ? { ...DEFAULT_MANIFEST, ...updateManifest, version: incomingVer } : DEFAULT_MANIFEST;
  const ver = String(manifest.version || DEFAULT_MANIFEST.version);
  const mirrors = Array.isArray(manifest.mirrors) && manifest.mirrors.length ? manifest.mirrors : DEFAULT_MIRRORS;
  const platforms =
    manifest.platforms && typeof manifest.platforms === 'object' && Object.keys(manifest.platforms).length > 0
      ? manifest.platforms
      : DEFAULT_MANIFEST.platforms;
  const notes = Array.isArray(manifest.notes) ? manifest.notes.slice(0, 5) : [];
  const esignDefault = manifest.esign_source_url || ESIGN_SOURCE_DEFAULT;
  const esignCn = manifest.esign_source_cn_url || ESIGN_SOURCE_CN;
  let activeMirrorIdx = 0;

  const formatMB = (b) => (Number(b) > 0 ? ` · ${(Number(b) / 1048576).toFixed(1)} MB` : '');
  const shortMirrorLabel = (m, idx) => {
    if (!m?.prefix) return 'GitHub 直连';
    const cleaned = String(m?.label || '')
      .replace(/\s*\([^)]*\)\s*/g, '')
      .replace(/节点/g, '')
      .replace(/\s+/g, ' ')
      .trim();
    return cleaned || `加速线路 ${idx + 1}`;
  };

  let backdrop = document.getElementById('biroStaticDlBackdrop');
  if (!backdrop) {
    backdrop = document.createElement('div');
    backdrop.id = 'biroStaticDlBackdrop';
    backdrop.className = 'biro-dl-backdrop hidden';
    document.body.appendChild(backdrop);
  }

  const renderModal = () => {
    const mirror = mirrors[activeMirrorIdx] || mirrors[0] || { prefix: '' };
    const prefix = String(mirror.prefix || '');
    const items = [
      { key: 'windows', label: 'Windows x64', meta: platforms.windows },
      { key: 'android', label: 'Android ARM64', meta: platforms.android },
      { key: 'ios', label: 'iOS / iPadOS (IPA)', meta: platforms.ios },
    ].filter((x) => x.meta && x.meta.url);

    backdrop.innerHTML = `
      <div class="biro-dl-modal" role="dialog" aria-modal="true" aria-label="下载 Biro 客户端">
        <div class="biro-dl-head">
          <div>
            <h3 class="biro-dl-title">下载 Biro <span class="biro-dl-ver">v${escHtml(ver)}</span></h3>
            ${notes.length ? `<p class="biro-dl-notes">${notes.map((n) => escHtml(n)).join(' · ')}</p>` : ''}
          </div>
          <button class="biro-dl-close" type="button" data-dl-close aria-label="关闭">✕</button>
        </div>
        <div class="biro-dl-mirrors" role="group" aria-label="下载线路">
          ${mirrors
            .map(
              (m, idx) =>
                `<button class="biro-dl-mirror-chip ${idx === activeMirrorIdx ? 'active' : ''}" type="button" data-dl-mirror="${idx}">${escHtml(shortMirrorLabel(m, idx))}</button>`
            )
            .join('')}
        </div>
        <div class="biro-dl-cards">
          ${items
            .map(({ label, meta }) => {
              const href = buildMirrorUrl(meta.url, prefix);
              return `
                <a class="biro-dl-card" href="${escHtml(href)}" target="_blank" rel="noopener noreferrer">
                  <div>
                    <div class="biro-dl-card-name">${escHtml(label)}</div>
                    <div class="biro-dl-card-file">${escHtml(meta.filename || '')}${escHtml(formatMB(meta.size))}</div>
                  </div>
                  <span class="biro-dl-card-cta">${prefix ? '加速下载' : '直连下载'}</span>
                </a>
              `;
            })
            .join('')}
        </div>
        <div class="biro-dl-mirrors" style="margin:14px 0 0;align-items:center">
          <span style="font-size:12px;color:rgba(235,240,248,0.68);margin-right:4px">全能签源</span>
          <button class="biro-dl-mirror-chip" type="button" data-dl-copy="${escHtml(esignDefault)}">复制双线路源</button>
          <button class="biro-dl-mirror-chip" type="button" data-dl-copy="${escHtml(esignCn)}">复制国内加速源</button>
        </div>
        <div class="biro-dl-foot">
          <span>免梯子国内镜像加速</span>
          <a href="${escHtml(manifest.release_url || OFFICIAL_RELEASES_PAGE)}" target="_blank" rel="noopener noreferrer">GitHub 发布页 ↗</a>
        </div>
      </div>
    `;
  };

  backdrop.addEventListener('click', async (e) => {
    if (e.target === backdrop || e.target.closest('[data-dl-close]')) {
      backdrop.classList.add('hidden');
      return;
    }
    const chip = e.target.closest('[data-dl-mirror]');
    if (chip) {
      activeMirrorIdx = Number(chip.dataset.dlMirror) || 0;
      renderModal();
      return;
    }
    const copyBtn = e.target.closest('[data-dl-copy]');
    if (copyBtn) {
      const text = copyBtn.dataset.dlCopy || '';
      const orig = copyBtn.textContent;
      try {
        if (navigator.clipboard?.writeText) await navigator.clipboard.writeText(text);
        else {
          const ta = document.createElement('textarea');
          ta.value = text;
          ta.style.cssText = 'position:fixed;opacity:0';
          document.body.appendChild(ta);
          ta.select();
          document.execCommand('copy');
          ta.remove();
        }
        copyBtn.textContent = '已复制';
        setTimeout(() => { if (copyBtn.isConnected) copyBtn.textContent = orig; }, 1600);
      } catch {}
    }
  });

  const btn = document.createElement('button');
  btn.id = 'biroClientDownloadBtn';
  btn.type = 'button';
  btn.className = 'biro-dl-pill frosted';
  btn.title = '国内加速下载全端客户端';
  btn.setAttribute('aria-label', '下载 Biro 客户端');
  btn.innerHTML = '<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3v12"></path><path d="m7 10 5 5 5-5"></path><path d="M5 20h14"></path></svg><span>下载客户端</span>';
  btn.addEventListener('click', () => {
    renderModal();
    backdrop.classList.remove('hidden');
  });
  const profileBtn = navRight.querySelector('#openProfileBtn');
  if (profileBtn) navRight.insertBefore(btn, profileBtn);
  else navRight.appendChild(btn);
  return btn;
}
