// Biro Static Web Cinema API (GitHub Pages Pure-Static Mode)
// Static JSON + localStorage + optional live CORS MacCMS search for explicit search submission only.
import { CatalogSuggestionIndex, catalogSuggestionEntry, staticSuggestionResponse } from './search-suggest-index.js';

const SETTINGS_KEY = 'biro_static_settings_v1';
const PROGRESS_KEY = 'biro_static_progress_v1';
const FALLBACK_MANIFEST_URL = 'https://cdn.jsdelivr.net/gh/Bireo/Biro@main/docs/update.json';

const CURATED_VOD_SOURCES = [
  { id: 'jyzy', name: '金鹰高清', api_url: 'https://jyzyapi.com/provide/vod/', enabled: true, ad_free: true, readonly: true },
  { id: 'jszy', name: '极速极清', api_url: 'https://jszyapi.com/api.php/provide/vod/', enabled: true, ad_free: true, readonly: true },
  { id: 'guangsu', name: '光速影院', api_url: 'https://api.guangsuapi.com/api.php/provide/vod/', enabled: true, ad_free: true, readonly: true },
  { id: 'huya', name: '虎牙高清', api_url: 'https://www.huyaapi.com/api.php/provide/vod/', enabled: true, ad_free: true, readonly: true },
  { id: 'ffzy', name: '非凡 1080P', api_url: 'https://cj.ffzyapi.com/api.php/provide/vod/', enabled: true, ad_free: true, readonly: true },
  { id: 'mdzy', name: '魔都 1080P', api_url: 'https://www.mdzyapi.com/api.php/provide/vod/', enabled: true, ad_free: true, readonly: true },
  { id: 'lzi', name: '量子高清', api_url: 'https://cj.lziapi.com/api.php/provide/vod/', enabled: true, ad_free: true, readonly: true },
];

const LQ_RE = /(TC|TS|CAM|HDTC|HDTS|抢版|枪版|预告|先导|片花|解说|伦理|福利|写真|色情|三级|里番|情色|成人)/i;
// Ordinary suggestions preserve the backend's unconditional blocked-category policy,
// independently of the optional low-quality filter.
const SUGGEST_BLOCKED = /(伦理|福利|成人|里番|写真|三级|情色|色情|午夜|美女|热舞|短剧|爽文|女频|反转|有声|解说|预告|花絮|体育|足球|篮球|赛事)/u;

const DEFAULT_MANIFEST = {
  version: '1.0.7',
  tag: 'v1.0.7',
  released_at: '2026-12-26T08:15:00Z',
  repo: 'Bireo/Biro',
  release_url: 'https://github.com/Bireo/Biro/releases/tag/v1.0.7',
  web_url: 'https://bireo.github.io/Biro/',
  notes: [
    '新增全端自动更新系统：支持国内多镜像测速免梯子高速拉取与 SHA-256 校验，Windows 无感静默升级并自动重启，Android 无损覆盖安装，iOS/iPadOS 国内加速直链与 AltStore 导入',
    '修复桌面端内嵌原生 mpv 播放时底层页面透底与置顶 Z 序问题',
    '新增 GitHub Pages 在线影院站点，打开浏览器即可免费在线观看并一键下载全端客户端',
  ],
  mirrors: [
    { id: 'gh_proxy_com', label: '国内加速节点 1 (gh-proxy.com)', prefix: 'https://gh-proxy.com/' },
    { id: 'gh_proxy_org', label: '国内加速节点 2 (gh-proxy.org)', prefix: 'https://gh-proxy.org/' },
    { id: 'hk_gh_proxy', label: '香港加速节点 (hk.gh-proxy.org)', prefix: 'https://hk.gh-proxy.org/' },
    { id: 'moeyy', label: '国内加速节点 3 (moeyy)', prefix: 'https://github.moeyy.xyz/' },
    { id: 'official', label: 'GitHub 官方直连', prefix: '' },
  ],
  platforms: {
    windows: {
      filename: 'Biro_1.0.7_x64-setup.exe',
      url: 'https://github.com/Bireo/Biro/releases/download/v1.0.7/Biro_1.0.7_x64-setup.exe',
      size: 0,
      sha256: '',
    },
    android: {
      filename: 'Biro-Android-1.0.7.apk',
      url: 'https://github.com/Bireo/Biro/releases/download/v1.0.7/Biro-Android-1.0.7.apk',
      size: 0,
      sha256: '',
    },
    ios: {
      filename: 'Biro-iOS-1.0.7.ipa',
      url: 'https://github.com/Bireo/Biro/releases/download/v1.0.7/Biro-iOS-1.0.7.ipa',
      size: 0,
      sha256: '',
    },
  },
};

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

  function updateStaticSuggestion(item){
    const entry=isAdmittedStaticSuggestion(item)?catalogSuggestionEntry(item,{lowQuality:isLowQualityItem(item)}):null;
    if(entry)suggestionIndex.upsert(entry);
    else if(typeof item?.kind==='string'&&typeof item?.id==='string')suggestionIndex.remove('catalog',item.kind,item.id);
  }
  async function loadSuggestionCatalog() {
    if (suggestCatalogLoaded) return;
    if (!suggestCatalogLoad) suggestCatalogLoad = (async () => {
      // No partial query reaches the network. This fetch is a fixed same-origin bundled data file.
      const [catalog, discover] = await Promise.all([loadCatalog(), loadDiscover()]);
      if (!catalogCache) throw new Error('Suggestion catalog unavailable');
      const pools = [catalog?.items, discover?.hero, discover?.hot_all, discover?.movies,
        discover?.series, discover?.cn_anime, discover?.jp_anime, discover?.anime,
        discover?.variety, discover?.documentary, [...liveItemCache.values()]];
      for (const items of pools) for (const item of (Array.isArray(items)?items:[])) {
        // Static deployment currently has no admitted AI provider index. Never infer from titles.
        updateStaticSuggestion(item);
      }
      suggestCatalogLoaded = true;
    })().finally(() => { suggestCatalogLoad = null; });
    await suggestCatalogLoad;
  }

  async function loadUpdateManifest() {
    if (!manifestCache) {
      let data = await fetchJsonSafe('./update.json', null);
      if (!data) data = await fetchJsonSafe(FALLBACK_MANIFEST_URL, null);
      manifestCache = data && typeof data === 'object' ? { ...DEFAULT_MANIFEST, ...data } : { ...DEFAULT_MANIFEST };
    }
    return manifestCache;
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
    const episodes = Array.isArray(item.episodes) && item.episodes.length
      ? item.episodes
      : item.streams?.length
        ? [{ episode: 1, title: item.episodeLabel || '正片', streams: item.streams }]
        : [];
    const streams = Array.isArray(item.streams) && item.streams.length
      ? item.streams
      : (episodes[0]?.streams || []);
    const lines = Array.isArray(item.lines) && item.lines.length
      ? item.lines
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
        version: manifest?.version || '1.0.7',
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
        items = items.filter((it) => String(it.kind || '').toLowerCase() === kind);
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
        return staticSuggestionResponse(suggestionIndex, qs);
      } catch {
        return { ok: false, error: 'suggestion_unavailable' };
      }
    }
    if (pathname === '/api/ai-short-dramas' && m === 'GET') {
      return { ok: true, items: [], page: Number(qs.get('page') || 1), page_size: Number(qs.get('page_size') || 24),
        total: 0, has_more: false, source_status: 'unavailable', sources_queried: 0,
        classified_count: 0, source_options: [] };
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
        if (/^ai-short:/i.test(String(body?.id || ''))) return { ok: false, error: '静态网页没有该 AI 短剧专属索引' };
        const [catalog, discover] = await Promise.all([loadCatalog(), loadDiscover()]);
        const item = findItemInAllSources(catalog, discover, body?.id, body?.title);
        return item
          ? buildDetailResponse(item, catalog)
          : { ok: true, detail: null, item: null, streams: [], episodes: [], lines: [], similar: [] };
      }
      const parts = pathname.replace(/^\/api\/detail\//, '').split('/');
      const id = decodeURIComponent(parts.slice(1).join('/') || parts[0] || '');
      const titleHint = qs.get('title') || '';
      if (/^ai-short:/i.test(id)) return { ok: false, error: '静态网页没有该 AI 短剧专属索引' };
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
      return { ok: true, static_web: true, sources: CURATED_VOD_SOURCES.map(v=>({...v,ai_short:{mode:'auto',state:'unknown',categories:[],category_hints:[],provider_kind:'maccms',metadata_only:false,official_watch:false}})) };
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
    if (pathname === '/api/updater/check' || pathname === '/api/updater/status') {
      const manifest = await loadUpdateManifest();
      const platform = String(qs.get('platform') || 'web').trim().toLowerCase() || 'web';
      const version = manifest.version || DEFAULT_MANIFEST.version;
      const notes = Array.isArray(manifest.notes)
        ? manifest.notes
        : manifest.notes
          ? [String(manifest.notes)]
          : DEFAULT_MANIFEST.notes;
      const rawPlatforms = manifest.platforms || DEFAULT_MANIFEST.platforms;
      const platforms = {};
      for (const [k, p] of Object.entries(rawPlatforms)) {
        if (!p || typeof p !== 'object') continue;
        platforms[k] = {
          ...p,
          filename: p.filename || p.file || '',
          url: p.url || '',
          size: Number(p.size) || 0,
          sha256: p.sha256 || '',
        };
      }
      const rawMirrors =
        Array.isArray(manifest.mirrors) && manifest.mirrors.length
          ? manifest.mirrors
          : DEFAULT_MANIFEST.mirrors;
      const mirrors = rawMirrors.map((mir, idx) => ({
        id: mir.id || `mirror_${idx + 1}`,
        label: mir.label || mir.name || mir.id || `节点 ${idx + 1}`,
        prefix: mir.prefix || '',
      }));
      const targetAsset = platforms[platform] || platforms.windows || null;
      const mirrors_resolved = targetAsset?.url
        ? mirrors.map((mir) => ({
            id: mir.id,
            label: mir.label,
            url: buildMirrorUrl(targetAsset.url, mir.prefix),
          }))
        : [];
      return {
        ok: true,
        has_update: false,
        stage: 'idle',
        platform,
        current_version: version,
        latest_version: version,
        tag: manifest.tag || `v${version}`,
        released_at: manifest.released_at || DEFAULT_MANIFEST.released_at,
        notes,
        release_url: manifest.release_url || DEFAULT_MANIFEST.release_url,
        web_url: manifest.web_url || DEFAULT_MANIFEST.web_url,
        asset: targetAsset,
        platforms,
        mirrors,
        mirrors_resolved,
        checked_at: Date.now(),
      };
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
 * opening a sleek glass modal with one-click China-accelerated download links for Windows / Android / iOS.
 */
export function mountStaticWebClientDownloadButton(updateManifest) {
  if (!isStaticWebRuntime() || typeof document === 'undefined') return null;
  if (document.getElementById('biroClientDownloadBtn')) return document.getElementById('biroClientDownloadBtn');

  const navRight = document.querySelector('#topNav .nav-right');
  if (!navRight) return null;

  ensureDownloadModalStyles();

  const manifest = { ...DEFAULT_MANIFEST, ...(updateManifest || {}) };
  const mirrors = Array.isArray(manifest.mirrors) && manifest.mirrors.length ? manifest.mirrors : DEFAULT_MANIFEST.mirrors;
  const platforms = manifest.platforms || DEFAULT_MANIFEST.platforms;
  let activeMirrorIdx = 0;

  const btn = document.createElement('button');
  btn.id = 'biroClientDownloadBtn';
  btn.type = 'button';
  btn.className = 'biro-dl-pill frosted';
  btn.title = `下载 Biro 客户端 (${manifest.tag || `v${manifest.version || '1.0.7'}`})`;
  btn.setAttribute('aria-label', '下载客户端');
  btn.innerHTML = `
    <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M12 3v12"></path>
      <path d="m7 10 5 5 5-5"></path>
      <path d="M5 20h14"></path>
    </svg>
    <span>下载客户端</span>
  `;

  const profileBtn = navRight.querySelector('#openProfileBtn');
  if (profileBtn) navRight.insertBefore(btn, profileBtn);
  else navRight.appendChild(btn);

  const backdrop = document.createElement('div');
  backdrop.id = 'biroClientDownloadModal';
  backdrop.className = 'biro-dl-backdrop hidden';
  backdrop.setAttribute('role', 'dialog');
  backdrop.setAttribute('aria-modal', 'true');
  backdrop.setAttribute('aria-label', '下载 Biro 客户端');

  const platformOrder = [
    ['windows', 'Windows 桌面版'],
    ['android', 'Android 移动版'],
    ['ios', 'iOS / iPadOS 版'],
  ];

  const renderModal = () => {
    const mirror = mirrors[activeMirrorIdx] || mirrors[0] || { prefix: '' };
    const cardsHtml = platformOrder
      .map(([key, fallbackLabel]) => {
        const p = platforms[key];
        if (!p || !p.url) return '';
        const href = buildMirrorUrl(p.url, mirror.prefix || '');
        const fname = p.filename || p.file || '';
        return `
          <a class="biro-dl-card" href="${escHtml(href)}" target="_blank" rel="noopener noreferrer" download>
            <div>
              <div class="biro-dl-card-name">${escHtml(p.label || fallbackLabel)}</div>
              <div class="biro-dl-card-file">${escHtml(fname)}</div>
            </div>
            <span class="biro-dl-card-cta">立即下载</span>
          </a>
        `;
      })
      .join('');

    const mirrorsHtml = mirrors
      .map(
        (m, idx) =>
          `<button type="button" class="biro-dl-mirror-chip ${idx === activeMirrorIdx ? 'active' : ''}" data-mirror-idx="${idx}">${escHtml(m.label || m.name || m.id || `线路 ${idx + 1}`)}</button>`
      )
      .join('');

    const noteLine = Array.isArray(manifest.notes)
      ? manifest.notes[0] || DEFAULT_MANIFEST.notes[0]
      : manifest.notes || DEFAULT_MANIFEST.notes[0];

    backdrop.innerHTML = `
      <div class="biro-dl-modal">
        <div class="biro-dl-head">
          <div>
            <h3 class="biro-dl-title">
              <span>下载 Biro 客户端</span>
              <span class="biro-dl-ver">${escHtml(manifest.tag || `v${manifest.version || '1.0.7'}`)}</span>
            </h3>
            <p class="biro-dl-notes">${escHtml(noteLine)}</p>
          </div>
          <button type="button" class="biro-dl-close" id="biroDlCloseBtn" aria-label="关闭">✕</button>
        </div>
        <div class="biro-dl-mirrors" role="tablist" aria-label="下载加速线路">
          ${mirrorsHtml}
        </div>
        <div class="biro-dl-cards">
          ${cardsHtml}
        </div>
        <div class="biro-dl-foot">
          <span>选择国内加速节点可大幅提升下载速度</span>
          <a href="${escHtml(manifest.release_url || DEFAULT_MANIFEST.release_url)}" target="_blank" rel="noopener noreferrer">GitHub Releases ›</a>
        </div>
      </div>
    `;
  };

  const closeModal = () => backdrop.classList.add('hidden');
  const openModal = () => {
    renderModal();
    backdrop.classList.remove('hidden');
  };

  btn.addEventListener('click', openModal);
  backdrop.addEventListener('click', (e) => {
    if (e.target === backdrop || e.target.closest('#biroDlCloseBtn')) {
      closeModal();
      return;
    }
    const chip = e.target.closest('[data-mirror-idx]');
    if (chip) {
      activeMirrorIdx = Number(chip.dataset.mirrorIdx) || 0;
      renderModal();
    }
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && !backdrop.classList.contains('hidden')) closeModal();
  });

  document.body.appendChild(backdrop);
  return btn;
}
