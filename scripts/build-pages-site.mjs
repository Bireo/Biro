#!/usr/bin/env node
// Biro GitHub Pages Pure-Static Cinema Site Builder
// Pure Node.js >= 18 ESM, zero external npm dependencies.
// Concurrently fetches live Chinese HD MacCMS v10 catalogs, filters low-quality/NSFW,
// merges up to 4 clean HTTPS .m3u8 lines per title, and stages `_site/` for GitHub Pages.

import crypto from 'node:crypto';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const ROOT_DIR = path.resolve(__dirname, '..');
const WEB_SRC_DIR = path.join(ROOT_DIR, 'apps', 'cinema_web');
const UPDATE_MANIFEST_SRC = path.join(ROOT_DIR, 'docs', 'update.json');
const DOCS_DIR = path.join(ROOT_DIR, 'docs');
const IOS_SOURCE_FILES = ['esign-source.json', 'esign-source-cn.json', 'altstore-source.json'];
const DOCS_APP_ICON_SRC = path.join(DOCS_DIR, 'assets', 'biro-app-icon.png');
const SITE_DIR = path.join(ROOT_DIR, '_site');
const SITE_ASSETS_DIR = path.join(SITE_DIR, 'assets');
const SITE_DATA_DIR = path.join(SITE_DIR, 'data');

const FETCH_TIMEOUT_MS = 9000;
const PAGES_PER_SOURCE = [1, 2];
const MAX_LINES_PER_ITEM = 4;

const CURATED_SOURCES = [
  { id: 'ikun', name: '爱坤高清', api_url: 'https://ikunzyapi.com/api.php/provide/vod/' },
  { id: 'iqiyi', name: '爱奇艺云源', api_url: 'https://iqiyizyapi.com/api.php/provide/vod' },
  { id: 'maotai', name: '茅台高清', api_url: 'https://caiji.maotaizy.cc/api.php/provide/vod/' },
  { id: 'mdzy', name: '魔都 1080P', api_url: 'https://www.mdzyapi.com/api.php/provide/vod/' },
  { id: 'jyzy', name: '金鹰高清', api_url: 'https://jyzyapi.com/provide/vod/' },
  { id: 'hongniu', name: '红牛影源', api_url: 'https://www.hongniuzy2.com/api.php/provide/vod/' },
  { id: '360zy', name: '360 高清', api_url: 'https://360zy.com/api.php/provide/vod/' },
  { id: 'yinghua', name: '樱花动漫', api_url: 'https://m3u8.apiyhzy.com/api.php/provide/vod/' },
];

const AI_SHORT_SOURCES = [
  ...CURATED_SOURCES,
  { id: 'huya', name: '虎牙高清', api_url: 'https://huyazy.net/api.php/provide/vod/' },
  { id: 'liangzi', name: '量子高清', api_url: 'https://cj.lziapi.com/api.php/provide/vod/' },
  { id: 'xinlang', name: '新浪高清', api_url: 'https://api.xinlangapi.com/xinlangapi.php/provide/vod/' },
];

const AI_SHORT_PAGES = [1, 2];
const AI_SHORT_MAX_CATEGORIES_PER_SOURCE = 2;
const AI_SHORT_MAX_ITEMS_PER_CATEGORY = 40;
const AI_SHORT_MAX_ITEMS_PER_SOURCE = 60;

const ORDINARY_KIND_CAPS = {
  movie: 260,
  series: 140,
  anime: 120,
  variety: 80,
  documentary: 60,
};

const ORDINARY_MOVIE_LEAF_NAMES = [
  '动作片', '科幻片', '喜剧片', '爱情片', '悬疑片', '剧情片',
  '恐怖片', '战争片', '动画片', '犯罪片', '惊悚片',
];
const ORDINARY_SERIES_LEAF_GROUPS = [
  ['国产剧', '内地剧', '大陆剧'],
  ['韩剧', '韩国剧'],
  ['日剧', '日本剧'],
  ['欧美剧'],
  ['香港剧', '港澳剧', '台湾剧', '港台剧'],
  ['泰国剧', '泰剧', '马泰剧'],
];
const ORDINARY_ANIME_LEAF_GROUPS = [
  ['国产动漫', '中国动漫'],
  ['日韩动漫', '日本动漫'],
  ['欧美动漫'],
  ['动漫电影', '动画电影'],
];
const ORDINARY_VARIETY_LEAF_GROUPS = [
  ['大陆综艺'],
  ['日韩综艺'],
  ['港台综艺'],
  ['欧美综艺'],
];
const ORDINARY_DOC_LEAF_NAMES = ['纪录片', '记录片'];

const BLOCK_ORDINARY_TYPE_RE =
  /(伦理|福利|成人|里番|写真|三级|情色|色情|午夜|美女|热舞|擦边|体育|足球|篮球|赛事|NBA|CBA|WCBA|LPL|UFC|WWE|德甲|意甲|英超|西甲|法甲|欧冠|中超|网球|台球|斯诺克|排球|短剧|爽文|女频|反转|漫剧|动态漫|沙雕漫|AI漫剧|AI短剧|AI动漫|AI动画|AI真人|AIGC|现代都市|古装仙侠|穿越年代|年代穿越|穿越现代|言情总裁|重生民国|脑洞悬疑|悬疑烧脑|成长逆袭|新闻资讯|电影资讯|娱乐新闻|资讯|公告|头条|内地明星|港台明星|有声|解说|预告|花絮|短片|未分类)/i;
const BLOCK_ORDINARY_TITLE_RE =
  /(同步图片专用|请勿删除|\b(?:NBA|CBA|WCBA|LPL|UFC|WWE)\b|常规赛|季后赛|总决赛|\d+月\d+日.{0,24}vs|体育赛事|AI漫剧|AI短剧|AI微短剧|动态漫|沙雕漫|(?:^|[\s·\-_（(\[【])AI(?:$|[\s）)\]】]))/i;
const BLOCK_ORDINARY_CLASS_TOKEN_RE =
  /(短剧|漫剧|动态漫|沙雕漫|擦边|女频|爽文|反转爽剧|AIGC|NBA|CBA|WCBA|LPL|篮球|足球|体育|赛事|伦理|福利|里番|解说)/i;

const PLACEHOLDER_POSTER_SUBSTR = [
  'nopic', 'no_pic', 'no-pic', 'mac_default', 'default_pic', 'placeholder', 'notfound', 'not_found',
];
const PLACEHOLDER_POSTER_FILES = new Set([
  'default.jpg', 'default.jpeg', 'default.png', 'default.gif', 'default.webp',
  'none.jpg', 'none.png', 'empty.jpg', 'empty.png', 'blank.png', 'blank.gif',
  '404.jpg', '404.png', 'error.jpg', 'error.png',
]);
const BAD_POSTER_EXTS = ['.svg', '.mp4', '.m3u8', '.ts', '.html', '.htm', '.php', '.js', '.css', '.xml'];

const BLOCK_LQ_NSFW_RE =
  /(TC|TS|CAM|HDTC|HDTS|枪版|抢先|抢版|预告|先导|片花|解说|伦理|福利|写真|色情|三级|里番|情色|成人)/i;

const WEEKDAYS_CN = ['周一', '周二', '周三', '周四', '周五', '周六', '周日'];

function normKey(raw) {
  return String(raw || '')
    .toLowerCase()
    .replace(/[\s·\-_:：（）()【】\[\]《》'".,!?！？~～]/g, '');
}

function isHttpsM3u8(url) {
  return typeof url === 'string' && /^https:\/\/.+\.m3u8(\?.*)?$/i.test(url.trim());
}

function cleanText(raw, maxLen = 280) {
  const txt = String(raw || '')
    .replace(/<[^>]+>/g, ' ')
    .replace(/&nbsp;/gi, ' ')
    .replace(/&amp;/gi, '&')
    .replace(/&lt;/gi, '<')
    .replace(/&gt;/gi, '>')
    .replace(/&quot;/gi, '"')
    .replace(/&#39;/gi, "'")
    .replace(/\s+/g, ' ')
    .trim();
  return maxLen && txt.length > maxLen ? `${txt.slice(0, maxLen - 1)}…` : txt;
}

function splitList(raw, limit = 8) {
  return String(raw || '')
    .split(/[,，/、|]+/)
    .map((s) => s.trim())
    .filter((s) => s && s !== '未知' && s !== '内详')
    .slice(0, limit);
}

function normalizePosterUrl(raw) {
  let u = String(raw || '').trim();
  if (!u || u.length > 2048 || /[\s\u0000-\u001f]/.test(u)) return '';
  if (u.startsWith('//')) u = `https:${u}`;
  else if (/^http:\/\//i.test(u)) u = u.replace(/^http:\/\//i, 'https://');
  else if (!/^https:\/\//i.test(u)) return '';
  try {
    const parsed = new URL(u);
    if (!parsed.hostname || !parsed.hostname.includes('.')) return '';
    const pathLower = parsed.pathname.toLowerCase();
    if (PLACEHOLDER_POSTER_SUBSTR.some((k) => pathLower.includes(k))) return '';
    const file = pathLower.split('/').pop() || '';
    if (PLACEHOLDER_POSTER_FILES.has(file)) return '';
    if (BAD_POSTER_EXTS.some((ext) => pathLower.endsWith(ext))) return '';
    return u;
  } catch {
    return '';
  }
}

function normalizeYear(raw) {
  const m = String(raw || '').match(/(19|20)\d{2}/);
  return m ? m[0] : '';
}

function normalizeArea(raw) {
  const s = String(raw || '').trim().split(/[,，/\s]+/)[0] || '';
  if (!s || s === '未知' || s === '其他') return '其他';
  if (/^(中国大陆|中国内地|大陆|内地|国产|中国)$/.test(s)) return '中国大陆';
  if (/^(香港|中国香港)$/.test(s)) return '中国香港';
  if (/^(台湾|中国台湾)$/.test(s)) return '中国台湾';
  if (/^(日本|日漫)$/.test(s)) return '日本';
  if (/^(韩国)$/.test(s)) return '韩国';
  if (/^(美国|北美)$/.test(s)) return '美国';
  if (/^(英国)$/.test(s)) return '英国';
  return s;
}

function parseScore(vod) {
  const candidates = [vod.vod_douban_score, vod.vod_score];
  for (const val of candidates) {
    const n = Number(val);
    if (Number.isFinite(n) && n > 0 && n <= 10) {
      return Math.round(n * 10) / 10;
    }
  }
  return 0;
}

function isOrdinaryBlockedVod(vod, title) {
  const typeName = String(vod?.type_name || '').trim();
  const remarks = String(vod?.vod_remarks || '').trim();
  const clsRaw = String(vod?.vod_class || '').trim();
  if (BLOCK_ORDINARY_TYPE_RE.test(typeName)) return true;
  if (typeName && explicitAiDrama(typeName) !== null) return true;
  if (BLOCK_LQ_NSFW_RE.test(`${title} ${remarks} ${typeName} ${clsRaw}`)) return true;
  if (BLOCK_ORDINARY_TITLE_RE.test(`${title} ${remarks}`)) return true;
  if (clsRaw) {
    const tokens = clsRaw.split(/[,，/、;；|\s]+/).map((s) => s.trim()).filter(Boolean);
    if (tokens.some((tok) => explicitAiDrama(tok) !== null || BLOCK_ORDINARY_CLASS_TOKEN_RE.test(tok))) {
      return true;
    }
  }
  return false;
}

const EXACT_MOVIE_SUB_MAP = {
  动作片: '动作片',
  科幻片: '科幻片',
  喜剧片: '喜剧片',
  爱情片: '爱情片',
  悬疑片: '悬疑片',
  剧情片: '剧情片',
  恐怖片: '恐怖片',
  战争片: '战争片',
  动画片: '动画片',
  惊悚片: '惊悚片',
  犯罪片: '犯罪片',
  灾难片: '灾难片',
  古装片: '古装片',
  历史片: '历史片',
  家庭片: '家庭片',
  家庭篇: '家庭片',
  西部片: '西部片',
};

const MOVIE_CLASS_GENRE_HINTS = [
  ['动作', '动作片'],
  ['科幻', '科幻片'],
  ['喜剧', '喜剧片'],
  ['爱情', '爱情片'],
  ['悬疑', '悬疑片'],
  ['恐怖', '恐怖片'],
  ['惊悚', '惊悚片'],
  ['战争', '战争片'],
  ['动画', '动画片'],
  ['犯罪', '犯罪片'],
  ['灾难', '灾难片'],
  ['古装', '古装片'],
  ['历史', '历史片'],
  ['家庭', '家庭片'],
  ['剧情', '剧情片'],
];

function classifyVod(vod, area) {
  const typeName = String(vod?.type_name || '').trim();
  if (!typeName) return null;
  const typeAndArea = `${typeName} ${area || ''} ${vod?.vod_area || ''}`;

  if (/纪录|记录/.test(typeName)) {
    return { kind: 'documentary', sub: '纪录片' };
  }
  if (/动漫电影|动画电影/.test(typeName)) {
    return { kind: 'anime', sub: '动漫电影' };
  }
  if (/^动画片$/.test(typeName)) {
    return { kind: 'movie', sub: '动画片' };
  }
  if (/动漫|动画|番剧|国漫|日漫|少儿/.test(typeName)) {
    if (/日漫|日本|日韩/.test(typeAndArea)) return { kind: 'anime', sub: '日漫' };
    if (/欧美|美国|英国|法国/.test(typeAndArea)) return { kind: 'anime', sub: '欧美动漫' };
    return { kind: 'anime', sub: '国漫' };
  }
  if (/综艺|真人秀|脱口秀|晚会|演唱会/.test(typeName)) {
    if (/日韩|韩国|日本/.test(typeAndArea)) return { kind: 'variety', sub: '日韩综艺' };
    if (/欧美|美国|英国/.test(typeAndArea)) return { kind: 'variety', sub: '欧美综艺' };
    if (/港台|香港|台湾/.test(typeAndArea)) return { kind: 'variety', sub: '港台综艺' };
    return { kind: 'variety', sub: '大陆综艺' };
  }
  if (/(动作片|科幻片|喜剧片|爱情片|悬疑片|剧情片|恐怖片|战争片|惊悚片|犯罪片|灾难片|家庭片|家庭篇|古装片|历史片|西部片|电影)/.test(typeName)) {
    if (EXACT_MOVIE_SUB_MAP[typeName]) {
      return { kind: 'movie', sub: EXACT_MOVIE_SUB_MAP[typeName] };
    }
    const cls = String(vod?.vod_class || '');
    for (const [kw, sub] of MOVIE_CLASS_GENRE_HINTS) {
      if (cls.includes(kw)) return { kind: 'movie', sub };
    }
    if (/中国|大陆|内地|香港|台湾|港台/.test(typeAndArea)) return { kind: 'movie', sub: '华语电影' };
    if (/韩国/.test(typeAndArea)) return { kind: 'movie', sub: '韩国电影' };
    if (/日本/.test(typeAndArea)) return { kind: 'movie', sub: '日本电影' };
    return { kind: 'movie', sub: '海外电影' };
  }
  if (/(国产剧|内地剧|大陆剧|香港剧|港澳剧|台湾剧|港台剧|韩剧|韩国剧|日剧|日本剧|欧美剧|泰剧|泰国剧|马泰剧|海外剧|连续剧|电视剧)/.test(typeName)) {
    if (/韩剧|韩国/.test(typeAndArea)) return { kind: 'series', sub: '韩剧' };
    if (/日剧|日本/.test(typeAndArea)) return { kind: 'series', sub: '日剧' };
    if (/欧美|美国|英国|法国|德国|澳洲|澳大利亚|加拿大/.test(typeAndArea)) return { kind: 'series', sub: '欧美剧' };
    if (/港|台/.test(typeAndArea)) return { kind: 'series', sub: '港台剧' };
    if (/泰|马泰/.test(typeAndArea)) return { kind: 'series', sub: '泰剧' };
    if (/海外/.test(typeName)) return { kind: 'series', sub: '海外剧' };
    return { kind: 'series', sub: '国产剧' };
  }
  return null;
}

function detectQuality(vod) {
  const hay = `${vod.vod_remarks || ''} ${vod.vod_name || ''} ${vod.vod_version || ''}`;
  if (/4K|2160P|UHD/i.test(hay)) return '4K';
  return '1080P';
}

function parseMacCmsM3u8Lines(vod, source) {
  const froms = String(vod.vod_play_from || '').split('$$$');
  const groups = String(vod.vod_play_url || '').split('$$$');
  const quality = detectQuality(vod);
  const parsedLines = [];

  for (let i = 0; i < groups.length; i++) {
    const rawGroup = groups[i] || '';
    if (!/\.m3u8/i.test(rawGroup)) continue;
    const fromTag = (froms[i] || '').trim() || `m3u8_${i + 1}`;
    const rawEntries = rawGroup.split('#').filter(Boolean);
    const episodes = [];
    const seenEpUrls = new Set();

    for (let epIdx = 0; epIdx < rawEntries.length; epIdx++) {
      const entry = rawEntries[epIdx];
      const dollarIdx = entry.indexOf('$');
      const rawTitle = dollarIdx >= 0 ? entry.slice(0, dollarIdx).trim() : '';
      const rawUrl = (dollarIdx >= 0 ? entry.slice(dollarIdx + 1) : entry).trim();
      if (!isHttpsM3u8(rawUrl) || seenEpUrls.has(rawUrl)) continue;
      seenEpUrls.add(rawUrl);
      episodes.push({
        episode: episodes.length + 1,
        title: rawTitle || (rawEntries.length === 1 ? '正片' : `第${episodes.length + 1}集`),
        url: rawUrl,
      });
    }

    if (!episodes.length) continue;

    const lineLabel = `${source.name} · ${quality}`;
    parsedLines.push({
      id: `${source.id}_${fromTag}_${i}`,
      name: lineLabel,
      label: lineLabel,
      source: source.name,
      source_id: source.id,
      quality,
      source_kind: 'vod',
      is_hls: true,
      url: episodes[0].url,
      episodes,
    });
    // One clean m3u8 line per source per title keeps multi-source failover diverse
    break;
  }

  return parsedLines;
}

function stableItemId(kind, titleNorm) {
  const hash = crypto.createHash('sha1').update(`${kind}:${titleNorm}`).digest('hex').slice(0, 12);
  return `${kind}_${hash}`;
}

async function runWithConcurrency(items, worker, limit = 16) {
  const results = new Array(items.length);
  let cursor = 0;
  const run = async () => {
    while (cursor < items.length) {
      const idx = cursor++;
      results[idx] = await worker(items[idx], idx);
    }
  };
  await Promise.all(Array.from({ length: Math.min(limit, items.length) }, run));
  return results;
}

async function probeSourceClasses(source) {
  const sep = source.api_url.includes('?') ? '&' : '?';
  const url = `${source.api_url}${sep}ac=list&pg=1&pagesize=1`;
  const res = await fetch(url, {
    signal: AbortSignal.timeout(FETCH_TIMEOUT_MS),
    headers: {
      'User-Agent': 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 BiroPagesBuilder/1.0',
      Accept: 'application/json, text/plain, */*',
    },
  });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  const data = JSON.parse(await res.text());
  const rawClasses = Array.isArray(data?.class) ? data.class : [];
  const classes = [];
  const seen = new Set();
  for (const row of rawClasses) {
    const id = String(row?.type_id ?? '').trim();
    const name = String(row?.type_name ?? '').trim();
    if (!id || !name || seen.has(id)) continue;
    seen.add(id);
    classes.push({ id, name });
  }
  return classes;
}

async function fetchSourceCategoryPage(source, typeId, pg) {
  const sep = source.api_url.includes('?') ? '&' : '?';
  const typeParam = typeId != null ? `&t=${encodeURIComponent(typeId)}` : '';
  const url = `${source.api_url}${sep}ac=detail${typeParam}&pg=${pg}`;
  const res = await fetch(url, {
    signal: AbortSignal.timeout(FETCH_TIMEOUT_MS),
    headers: {
      'User-Agent': 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 BiroPagesBuilder/1.0',
      Accept: 'application/json, text/plain, */*',
    },
  });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  const text = await res.text();
  const data = JSON.parse(text);
  const list = Array.isArray(data?.list) ? data.list : [];
  return { source, typeId, pg, list };
}

function buildOrdinaryFetchJobs(classMap) {
  const jobs = [];
  const seen = new Set();
  const pushJob = (source, typeId, pg = 1) => {
    const k = `${source.id}:${typeId ?? 'all'}:${pg}`;
    if (seen.has(k)) return;
    seen.add(k);
    jobs.push({ source, typeId, pg });
  };
  for (let sIdx = 0; sIdx < CURATED_SOURCES.length; sIdx++) {
    const source = CURATED_SOURCES[sIdx];
    pushJob(source, null, 1);
    const info = classMap.get(source.id);
    const classes = info && !info.failed ? info.classes : [];
    if (!classes.length) continue;

    // Movie leaf categories (up to 8 per source across first 6 sources, plus 动作/科幻/喜剧 on rest)
    const movieCap = sIdx < 6 ? 8 : 4;
    let movieCount = 0;
    for (const name of ORDINARY_MOVIE_LEAF_NAMES) {
      if (movieCount >= movieCap) break;
      const hit = classes.find((c) => c.name === name);
      if (hit) {
        pushJob(source, hit.id, 1);
        movieCount++;
      }
    }

    // Series leaf categories (up to 4 per source)
    let seriesCount = 0;
    for (const group of ORDINARY_SERIES_LEAF_GROUPS) {
      if (seriesCount >= 4) break;
      const hit = classes.find((c) => group.includes(c.name));
      if (hit) {
        pushJob(source, hit.id, 1);
        seriesCount++;
      }
    }

    // Anime leaf categories (up to 4 per source)
    let animeCount = 0;
    for (const group of ORDINARY_ANIME_LEAF_GROUPS) {
      if (animeCount >= 4) break;
      const hit = classes.find((c) => group.includes(c.name));
      if (hit) {
        pushJob(source, hit.id, 1);
        animeCount++;
      }
    }

    // Variety leaf categories (up to 2 per source)
    let varietyCount = 0;
    for (const group of ORDINARY_VARIETY_LEAF_GROUPS) {
      if (varietyCount >= 2) break;
      const hit = classes.find((c) => group.includes(c.name));
      if (hit) {
        pushJob(source, hit.id, 1);
        varietyCount++;
      }
    }

    // Documentary leaf category (1 per source)
    const docHit = classes.find((c) => ORDINARY_DOC_LEAF_NAMES.includes(c.name));
    if (docHit) pushJob(source, docHit.id, 1);
  }
  return jobs;
}

const WEBNOVEL_SPAM_TAGS = new Set([
  '逆袭', '系统', '重生', '神豪', '打脸', '爽剧', '末日题材', '赘婿', '战神', '无敌流', '签到',
]);

function isUnverifiedMicroAiAnime(kind, sub, clsRaw, year, episodeCount, hasDoubanId, hasCast) {
  if (kind !== 'anime' || sub !== '国漫' || hasDoubanId || hasCast) return false;
  const y = Number(year) || 0;
  if (y >= 2024) {
    const yearsElapsed = Math.max(1, Math.min(20, Math.max(y, 2026) - y + 1));
    if (episodeCount >= 120 && Math.floor(episodeCount / yearsElapsed) >= 115) return true;
  } else if (!y && episodeCount >= 150) {
    return true;
  }
  if (episodeCount >= 80 && clsRaw) {
    const hasSpamTag = String(clsRaw)
      .split(/[,，/、;；|\s]+/)
      .map((s) => s.trim())
      .some((tok) => WEBNOVEL_SPAM_TAGS.has(tok));
    if (hasSpamTag) return true;
  }
  return false;
}

function buildMergedItemEpisodes(lines, kind) {
  const epMap = new Map();
  for (let lineIdx = 0; lineIdx < lines.length; lineIdx++) {
    const line = lines[lineIdx];
    for (let idx = 0; idx < line.episodes.length; idx++) {
      const ep = line.episodes[idx];
      const epNum = idx + 1;
      if (!epMap.has(epNum)) {
        epMap.set(epNum, {
          e: epNum,
          t: ep.title || `第${epNum}集`,
          s: [],
        });
      }
      const target = epMap.get(epNum);
      if (target.s.length < MAX_LINES_PER_ITEM && !target.s.some((pair) => pair[1] === ep.url)) {
        target.s.push([lineIdx, ep.url]);
      }
    }
  }
  const list = Array.from(epMap.values()).sort((a, b) => a.e - b.e);
  if (kind === 'variety' && list.length > 120) return list.slice(-120);
  if (list.length > 150) return list.slice(0, 150);
  return list;
}

function computeHotScore(item) {
  let score = 45;
  score += Math.min(4, item.lines.length) * 14;
  if (item.score > 0) score += item.score * 4.5;
  if (item.poster) score += 10;
  if (item.overview && item.overview.length >= 24) score += 4;
  const yr = Number(item.year) || 0;
  if (yr >= 2025) score += 12;
  else if (yr >= 2023) score += 6;
  const ts = Date.parse(item.updated_at || '');
  if (Number.isFinite(ts)) {
    const ageDays = Math.max(0, (Date.now() - ts) / 86400000);
    if (ageDays <= 3) score += 10;
    else if (ageDays <= 14) score += 6;
    else if (ageDays <= 30) score += 3;
  }
  return Math.round(score * 10) / 10;
}

function toSlimCard(item) {
  const { episodes: _e, lines: _l, streams: _s, ...card } = item;
  return card;
}

function buildCalendar(animeItems) {
  const buckets = WEEKDAYS_CN.map((weekday_cn, idx) => ({
    weekday_id: idx + 1,
    weekday_cn,
    items: [],
  }));

  const seenPerDay = buckets.map(() => new Set());

  for (let i = 0; i < animeItems.length; i++) {
    const item = animeItems[i];
    const ts = Date.parse(item.updated_at || '');
    let dayIdx = i % 7;
    if (Number.isFinite(ts)) {
      const jsDay = new Date(ts).getDay(); // 0=Sun..6=Sat
      dayIdx = jsDay === 0 ? 6 : jsDay - 1;
    }
    if (buckets[dayIdx].items.length < 18 && !seenPerDay[dayIdx].has(item.id)) {
      seenPerDay[dayIdx].add(item.id);
      buckets[dayIdx].items.push(toSlimCard(item));
    }
  }

  // Ensure every weekday tab has healthy content even if upstream timestamps cluster on 1-2 days
  const minPerDay = Math.min(8, animeItems.length);
  for (let d = 0; d < buckets.length; d++) {
    let offset = (d * 3) % Math.max(1, animeItems.length);
    for (let tried = 0; tried < animeItems.length && buckets[d].items.length < minPerDay; tried++) {
      const candidate = animeItems[(offset + tried) % animeItems.length];
      if (!seenPerDay[d].has(candidate.id)) {
        seenPerDay[d].add(candidate.id);
        buckets[d].items.push(toSlimCard(candidate));
      }
    }
  }

  return buckets;
}

async function fetchAndBuildCatalog(classMap) {
  const jobs = buildOrdinaryFetchJobs(classMap);
  const results = await runWithConcurrency(
    jobs,
    (job) =>
      fetchSourceCategoryPage(job.source, job.typeId, job.pg).catch((err) => ({
        source: job.source,
        typeId: job.typeId,
        pg: job.pg,
        error: err?.message || String(err),
        list: [],
      })),
    16
  );
  const okSourceIds = new Set();
  let rawCount = 0;
  let filteredLowQuality = 0;
  let skippedNoM3u8 = 0;

  const mergedByKey = new Map();

  for (const res of results) {
    if (res.error) {
      console.warn(`[warn] ${res.source.name} t=${res.typeId ?? 'all'} pg=${res.pg} failed: ${res.error}`);
      continue;
    }
    okSourceIds.add(res.source.id);
    for (const vod of res.list) {
      rawCount++;
      const title = cleanText(vod.vod_name, 120);
      if (!title) continue;

      if (isOrdinaryBlockedVod(vod, title)) {
        filteredLowQuality++;
        continue;
      }

      const area = normalizeArea(vod.vod_area);
      const classified = classifyVod(vod, area);
      if (!classified) {
        filteredLowQuality++;
        continue;
      }
      const { kind, sub } = classified;

      const newLines = parseMacCmsM3u8Lines(vod, res.source);
      if (!newLines.length) {
        skippedNoM3u8++;
        continue;
      }

      const year = normalizeYear(vod.vod_year);
      const actors = splitList(vod.vod_actor, 8);
      const maxEpCount = newLines[0].episodes.length;
      const hasDoubanId = Number(vod.vod_douban_id) > 0;
      if (isUnverifiedMicroAiAnime(kind, sub, vod.vod_class, year, maxEpCount, hasDoubanId, actors.length > 0)) {
        filteredLowQuality++;
        continue;
      }

      const key = normKey(title);
      if (!key) continue;

      const poster = normalizePosterUrl(vod.vod_pic);
      const score = parseScore(vod);
      const overview = cleanText(vod.vod_blurb || vod.vod_content, 240);
      const director = splitList(vod.vod_director, 4);
      const rawTypeNorm = String(vod.type_name || '').trim().replace(/^家庭篇$/, '家庭片').replace(/^记录片$/, '纪录片');
      const genres = Array.from(new Set([rawTypeNorm, ...splitList(vod.vod_class, 4)].filter(Boolean))).slice(0, 5);
      const remarks = cleanText(vod.vod_remarks || 'HD', 32);
      const updatedAt = String(vod.vod_time || '').trim() || new Date().toISOString();

      const existing = mergedByKey.get(key);
      if (!existing) {
        mergedByKey.set(key, {
          id: stableItemId(kind, key),
          kind,
          title,
          sub,
          sub_category: sub,
          year,
          area,
          region: area,
          score,
          rating: score,
          poster,
          poster_url: poster,
          backdrop: poster,
          backdrop_url: poster,
          overview,
          director,
          actors,
          cast: actors,
          genres,
          tags: genres,
          remarks,
          episodeLabel: remarks,
          runtime: remarks,
          quality: newLines[0].quality,
          updated_at: updatedAt,
          lines: newLines.slice(0, MAX_LINES_PER_ITEM),
        });
      } else {
        // Merge richer metadata
        if (!existing.poster && poster) {
          existing.poster = poster;
          existing.poster_url = poster;
          existing.backdrop = poster;
          existing.backdrop_url = poster;
        }
        if (score > existing.score) {
          existing.score = score;
          existing.rating = score;
        }
        if (!existing.year && year) existing.year = year;
        if (existing.area === '其他' && area !== '其他') {
          existing.area = area;
          existing.region = area;
        }
        if (overview.length > existing.overview.length) existing.overview = overview;
        if (!existing.director.length && director.length) existing.director = director;
        if (actors.length > existing.actors.length) {
          existing.actors = actors;
          existing.cast = actors;
        }
        if (genres.length > existing.genres.length) {
          existing.genres = genres;
          existing.tags = genres;
        }
        if (updatedAt > existing.updated_at) existing.updated_at = updatedAt;

        // Merge up to 4 unique HD lines
        for (const line of newLines) {
          if (existing.lines.length >= MAX_LINES_PER_ITEM) break;
          const dup = existing.lines.some((l) => l.source === line.source || l.url === line.url);
          if (!dup) {
            existing.lines.push(line);
            if (line.quality === '4K') existing.quality = '4K';
          }
        }
      }
    }
  }

  const allItems = [];
  for (const entry of mergedByKey.values()) {
    const compactEpisodes = buildMergedItemEpisodes(entry.lines, entry.kind);
    if (!compactEpisodes.length || !compactEpisodes[0].s.length) continue;

    const lineCount = entry.lines.length;
    const badges = [entry.quality, lineCount > 1 ? `${lineCount}线` : entry.lines[0].source, entry.sub]
      .filter(Boolean)
      .slice(0, 3);
    const sourceLabel = lineCount > 1 ? `${lineCount}线 ${entry.quality}` : entry.lines[0].label;

    const fullItem = {
      ...entry,
      lines: entry.lines.map(({ episodes: _ep, ...meta }) => meta),
      source_label: sourceLabel,
      badges,
      specBadges: badges,
      episodes: compactEpisodes,
    };
    fullItem.hot_score = computeHotScore(fullItem);
    allItems.push(fullItem);
  }

  allItems.sort((a, b) => b.hot_score - a.hot_score || b.score - a.score);

  const kindCounts = {};
  const items = [];
  for (const it of allItems) {
    const cap = ORDINARY_KIND_CAPS[it.kind] ?? 60;
    const cur = kindCounts[it.kind] || 0;
    if (cur >= cap) continue;
    kindCounts[it.kind] = cur + 1;
    items.push(it);
  }

  const byKind = (kind) => items.filter((it) => it.kind === kind);
  const movies = byKind('movie');
  const series = byKind('series');
  const anime = byKind('anime');
  const cnAnime = anime.filter((it) => it.sub === '国漫');
  const jpAnime = anime.filter((it) => it.sub === '日漫');
  const variety = byKind('variety');
  const documentary = byKind('documentary');

  // Build diverse hero deck with valid posters
  const heroPool = items.filter((it) => Boolean(it.poster));
  const hero = [];
  const heroIds = new Set();
  const pickFrom = (arr, n) => {
    let added = 0;
    for (const it of arr) {
      if (added >= n) break;
      if (it.poster && !heroIds.has(it.id)) {
        heroIds.add(it.id);
        hero.push(toSlimCard(it));
        added++;
      }
    }
  };
  pickFrom(series, 3);
  pickFrom(movies, 3);
  pickFrom(anime, 2);
  pickFrom(variety, 1);
  pickFrom(heroPool, 10 - hero.length);

  const generatedAt = new Date().toISOString();
  const discover = {
    generated_at: generatedAt,
    hero,
    hot_all: items.slice(0, 24).map(toSlimCard),
    movies: movies.slice(0, 24).map(toSlimCard),
    series: series.slice(0, 24).map(toSlimCard),
    cn_anime: (cnAnime.length ? cnAnime : anime).slice(0, 24).map(toSlimCard),
    jp_anime: (jpAnime.length ? jpAnime : anime).slice(0, 24).map(toSlimCard),
    anime: anime.slice(0, 24).map(toSlimCard),
    variety: variety.slice(0, 24).map(toSlimCard),
    documentary: documentary.slice(0, 24).map(toSlimCard),
    calendar: buildCalendar(anime.length ? anime : items.slice(0, 24)),
    quality_stats: {
      sources_queried: CURATED_SOURCES.length,
      sources_ok: okSourceIds.size,
      raw_records: rawCount,
      total_items: items.length,
      filtered_low_quality: filteredLowQuality,
      skipped_no_m3u8: skippedNoM3u8,
      generated_at: generatedAt,
    },
  };

  const catalog = {
    generated_at: generatedAt,
    sources_queried: CURATED_SOURCES.length,
    sources_ok: okSourceIds.size,
    filtered_low_quality: filteredLowQuality,
    total: items.length,
    items,
  };

  return { discover, catalog };
}

function rewriteIndexHtml(html) {
  let out = html;
  const injectLines =
    '  <meta name="referrer" content="no-referrer" />\n  <script>window.__BIRO_STATIC_WEB__ = true;</script>\n';

  if (!/window\.__BIRO_STATIC_WEB__/.test(out)) {
    const styleMatch = out.match(/[ \t]*<link\s+[^>]*rel=["']stylesheet["']/i);
    const scriptMatch = out.match(/[ \t]*<script\b/i);
    const targetMatch = styleMatch || scriptMatch;
    if (targetMatch && targetMatch.index !== undefined) {
      out = out.slice(0, targetMatch.index) + injectLines + out.slice(targetMatch.index);
    } else if (/<\/head>/i.test(out)) {
      out = out.replace(/<\/head>/i, `${injectLines}</head>`);
    }
  }

  // Rewrite /assets/ paths in index.html to ./assets/ for GitHub Pages subpath hosting
  out = out.replace(/(["'])\/assets\//g, '$1./assets/');
  return out;
}

function rewriteJsAsset(code) {
  // 1) HTML attribute strings embedded inside JS (rendered into document root _site/index.html)
  //    must resolve to ./assets/...
  let out = code.replace(/((?:src|href)\s*=\s*)(["'])\/assets\//gi, '$1$2./assets/');
  // 2) JS ES module imports & relative script paths inside _site/assets/ resolve to ./...
  out = out.replace(/(["'])\/assets\//g, '$1./');
  return out;
}

function rewriteCssAsset(css) {
  return css
    .replace(/url\(\s*(["']?)\/assets\//gi, 'url($1./')
    .replace(/(["'])\/assets\//g, '$1./');
}

async function copyWebAssets(srcDir, destDir, isRoot = true) {
  await fs.mkdir(destDir, { recursive: true });
  const entries = await fs.readdir(srcDir, { withFileTypes: true });
  for (const entry of entries) {
    const srcPath = path.join(srcDir, entry.name);
    if (isRoot && entry.isFile() && entry.name.toLowerCase() === 'index.html') {
      continue; // index.html goes to _site/index.html
    }
    const destPath = path.join(destDir, entry.name);
    if (entry.isDirectory()) {
      await copyWebAssets(srcPath, destPath, false);
    } else if (entry.isFile()) {
      const ext = path.extname(entry.name).toLowerCase();
      if (ext === '.js' || ext === '.mjs') {
        const raw = await fs.readFile(srcPath, 'utf8');
        await fs.writeFile(destPath, rewriteJsAsset(raw), 'utf8');
      } else if (ext === '.css') {
        const raw = await fs.readFile(srcPath, 'utf8');
        await fs.writeFile(destPath, rewriteCssAsset(raw), 'utf8');
      } else {
        await fs.copyFile(srcPath, destPath);
      }
    }
  }
}

function normalizeAiText(s) {
  return String(s || '')
    .trim()
    .replace(/\u3000/g, ' ')
    .replace(/[\uff01-\uff5e]/g, (ch) => String.fromCharCode(ch.charCodeAt(0) - 0xfee0))
    .toLowerCase();
}

function exactAiKey(s) {
  return normalizeAiText(s).replace(/[\s\-_]+/g, '');
}

const AI_DRAMA_EXACT_MAP = new Map([
  ...['ai短剧','ai微短剧','ai生成短剧','ai生成微短剧','ai原创短剧','人工智能生成短剧','生成式ai短剧','aigc短剧','ai短剧专区','ai微短剧专区','aigeneratedshortdrama','aishortdrama','aigeneratedmicrodrama'].map((k) => [k, 'unknown']),
  ...['ai真人短剧','ai真人剧','ai真人','ai真人微短剧','ai生成真人短剧','ai仿真短剧','ai写实短剧','ai影视短剧','ai实拍短剧','ai古装短剧','ai都市短剧','ai科幻短剧','ai悬疑短剧','ai短剧真人','aigc真人短剧','aigc真人剧','aigc真人微短剧','aigeneratedliveactionshortdrama','ailiveactiondrama','aishortliveaction'].map((k) => [k, 'live_action']),
  ...['ai漫剧','ai漫画短剧','ai漫画剧','ai生成漫剧','aigc漫剧','ai漫剧专区','ai动态漫','ai动态漫画','ai沙雕漫','ai二次元漫剧','ai玄幻漫剧','ai爽剧漫剧','aigeneratedcomicdrama','aicomicdrama'].map((k) => [k, 'comic']),
  ...['ai动画短剧','ai动画剧','ai动画','ai动画片','ai动漫','ai动漫短剧','ai动画微短剧','ai生成动画短剧','ai三维短剧','ai3d短剧','ai3d动画短剧','ai2d动画短剧','ai国漫短剧','ai卡通短剧','aigc动画短剧','aigc动画剧','aigc动画','aianimatedshortdrama','aigeneratedanimatedshortdrama'].map((k) => [k, 'animation']),
]);

function explicitAiDrama(s) {
  return AI_DRAMA_EXACT_MAP.get(exactAiKey(s)) || null;
}

const AI_DENY_RE = /(伦理|福利|成人|里番|写真|三级|情色|午夜|美女|热舞|有声|解说|预告|花絮|体育|足球|篮球|赛事|电影解说|影视解说|porn|adult video|nsfw|xxx|18\+)/i;
const AI_ORDINARY_TAG_SET = new Set(['真人短剧','普通短剧','传统短剧','非ai','非ai生成','真人实拍','notai','nonaigenerated']);
const AI_OTHER_KIND_SET = new Set(['教程','教学','网课','软件教程','短剧教程','ai短剧教程','ai漫剧教程','影视解说','短剧解说','幕后花絮','预告片','综艺','纪录片','体育','tutorial','howto','review','trailer','behindthescenes']);
const AI_NON_NARRATIVE_TITLE_KW = ['ai短剧制作教程','ai漫剧制作教程','ai短剧教程','ai漫剧教程','ai短剧教学','ai短剧培训','ai短剧工具推荐','如何制作ai短剧','如何制作ai漫剧','aishortdramatutorial','howtomakeaishortdrama','aicomicdramatutorial'];

function isAiUnsafeOrNonNarrative(title, rawCategory, tags) {
  const fields = [rawCategory, ...tags];
  if (AI_DENY_RE.test(normalizeAiText(title))) return true;
  if (fields.some((f) => AI_DENY_RE.test(normalizeAiText(f)))) return true;
  if (fields.some((f) => AI_ORDINARY_TAG_SET.has(exactAiKey(f)))) return true;
  if (fields.some((f) => AI_OTHER_KIND_SET.has(exactAiKey(f)))) return true;
  const titleKey = exactAiKey(title);
  if (AI_NON_NARRATIVE_TITLE_KW.some((kw) => titleKey.includes(kw))) return true;
  return false;
}

const AI_ANIM_TAGS = new Set(['动画','动画片','动画剧','3d','3d动画','三维','三维动画','cg','卡通','国漫','番剧','二次元动画','神话','animation','animated','anime','cartoon','cgi']);
const AI_COMIC_TAGS = new Set(['漫剧','漫画','动态漫','动态漫画','条漫','沙雕漫','comic','manga']);
const AI_LIVE_TAGS = new Set(['真人','真人剧','写实','实拍','仿真','古装','都市','现代','现代都市','甜宠','霸总','年代','民国','言情','现代言情','职场','家庭','战神','赘婿','重生','逆袭','悬疑','脑洞悬疑','科幻','仙侠','古装仙侠','宫斗','女频','女频恋爱','爽文','反转','反转爽剧','剧情','爱情','喜剧','动作','惊悚','drama','liveaction','scifi','thriller','romance','action','comedy','horror','mystery']);

function inferAdmittedAiStyle(title, tags, extraText = '') {
  let animScore = 0;
  let comicScore = 0;
  let liveScore = 0;
  for (const tag of tags) {
    const exp = explicitAiDrama(tag);
    if (exp === 'animation') animScore += 8;
    else if (exp === 'comic') comicScore += 8;
    else if (exp === 'live_action') liveScore += 8;
    const k = exactAiKey(tag);
    if (AI_ANIM_TAGS.has(k)) animScore += 4;
    if (AI_COMIC_TAGS.has(k)) comicScore += 4;
    if (AI_LIVE_TAGS.has(k)) liveScore += 3;
  }
  const hay = normalizeAiText(`${title} ${extraText}`);
  for (const kw of ['ai动画','动画短剧','动画片','3d动画','三维动画','cg动画','文生视频ai系列动画','文生视频动画','卡通动画','国漫动画']) {
    if (hay.includes(kw)) animScore += 4;
  }
  for (const kw of ['动态漫','动态漫画','沙雕漫','漫剧','条漫']) {
    if (hay.includes(kw)) comicScore += 4;
  }
  for (const kw of ['ai真人','真人剧','真人短剧','写实短剧','仿真短剧','实拍感','数字人演员','古装短剧','都市短剧','悬疑短剧','霸总','甜宠']) {
    if (hay.includes(kw)) liveScore += 4;
  }
  if (animScore === 0 && comicScore === 0 && liveScore === 0) return 'unknown';
  if (animScore >= comicScore && animScore >= liveScore) return 'animation';
  if (comicScore >= liveScore) return 'comic';
  return 'live_action';
}

function normalizeAiRegion(raw) {
  const s = String(raw || '').trim().split(/[,，/\s]+/)[0] || '';
  if (!s || s === '未知' || s === '内详') return null;
  if (/^(中国大陆|中国内地|大陆|内地|国产|中国)$/.test(s)) return '中国大陆';
  if (/^(香港|中国香港|台湾|中国台湾|港台|中国港台)$/.test(s)) return '中国港台';
  if (/^(日本|日漫)$/.test(s)) return '日本';
  if (/^(韩国)$/.test(s)) return '韩国';
  if (/^(美国|北美|英国|法国|德国|加拿大|澳大利亚|欧洲|欧美)$/.test(s)) return '欧美';
  return '其他';
}

function hexEncode(s) {
  return Buffer.from(String(s), 'utf8').toString('hex');
}

function makeAiProviderId(sourceId, providerSeriesId) {
  return `ai-short:p:${hexEncode(sourceId)}:${hexEncode(providerSeriesId)}`;
}

function sha256Hex(s) {
  return crypto.createHash('sha256').update(String(s), 'utf8').digest('hex');
}

function buildCctvOfficialAiItem() {
  const sourceId = 'official_catalog:cctv_ai';
  const rawSeriesId = sha256Hex('biro:cctv-ai-curated:中国神话:2024');
  const itemId = makeAiProviderId(sourceId, rawSeriesId);
  const rawEpisodes = [
    ['补天', 'VIDEMFg2fMYhgfIbT5AXqKKM240430'],
    ['逐日', 'VIDE25Pe5uwSgWYEzRCNmAqM240430'],
    ['填海', 'VIDEhT2Qk1ovU2SUPNVLQTzB240430'],
    ['奔月', 'VIDEnB0hJgdoEZHH3jphlHfX240430'],
    ['尝百草', 'VIDElr1V1YXXKPRWxQqf4RI2240430'],
    ['治水', 'VIDEEWkc5zIFUHFSdd01SWWu240430'],
  ];
  const officialEpisodeLinks = rawEpisodes.map(([title, rawId], i) => ({
    episode_id: `ai-short:official:ep:${sha256Hex(`${itemId}\0${rawId}`)}`,
    number: i + 1,
    title,
    runtime_minutes: null,
    official_watch_url: `https://5gai.cctv.com/2024/04/30/${rawId}.shtml`,
  }));
  const primaryUrl = officialEpisodeLinks[0].official_watch_url;
  return {
    id: itemId,
    kind: 'series',
    title: '中国神话',
    original_title: null,
    sub_category: 'AI短剧',
    region: null,
    year: null,
    rating: null,
    heat_score: 0,
    hot_score: 10,
    overview: '',
    genres: ['神话', '动画'],
    poster_url: null,
    backdrop_url: null,
    runtime: '6 集 · 官方目录',
    badges: ['官方AI目录', '原站观看', 'zh'],
    source_id: sourceId,
    source_label: '央视AI创作官方作品精选',
    quality: null,
    updated_at: '2024-04-30T00:00:00.000Z',
    episodes: [],
    ai_short: {
      status: 'source_declared',
      category: 'animation',
      confidence: 'strong',
      source_count: 1,
      availability: 'official_watch',
      official_watch_url: primaryUrl,
      official_episode_links: officialEpisodeLinks,
      numbering_ambiguous: false,
      declared_episode_count: 6,
      missing_episode_numbers: [],
      creator: '央视频、中央广播电视总台人工智能工作室、清华大学新闻与传播学院元宇宙文化实验室',
      language: 'zh',
      rights_note: '官方目录；仅原站观看入口',
      stale: false,
      evidence: [
        { source_id: sourceId, kind: 'source_category', label: '片源明确标注 AI 短剧' },
        { source_id: sourceId, kind: 'structured_short_drama', label: '结构化短剧类型' },
      ],
    },
  };
}

async function fetchAndBuildAiShortCatalog(classMap) {
  const capabilities = [];
  const probeResults = AI_SHORT_SOURCES.map((source) => {
    const info = classMap.get(source.id);
    if (!info || info.failed) return { source, categories: [], failed: true };
    const seen = new Set();
    const categories = [];
    for (const row of info.classes) {
      if (seen.has(row.id) || explicitAiDrama(row.name) === null) continue;
      seen.add(row.id);
      categories.push(row);
      if (categories.length >= AI_SHORT_MAX_CATEGORIES_PER_SOURCE) break;
    }
    return { source, categories, failed: false };
  });

  const pageTasks = [];
  for (const p of probeResults) {
    const state = p.failed ? 'failed' : p.categories.length ? 'supported' : 'unsupported';
    capabilities.push({ id: p.source.id, name: p.source.name, state, categories: p.categories });
    for (const cat of p.categories) {
      for (const pg of AI_SHORT_PAGES) {
        pageTasks.push(
          fetchSourceCategoryPage(p.source, cat.id, pg)
            .then((r) => ({ source: p.source, category: cat, pg, list: r.list }))
            .catch((err) => {
              console.warn(`[warn][ai-short] ${p.source.name} t=${cat.id}(${cat.name}) pg=${pg} failed: ${err?.message || err}`);
              return { source: p.source, category: cat, pg, error: true, list: [] };
            })
        );
      }
    }
  }

  const pageResults = await Promise.all(pageTasks);
  // Keep page order deterministic (pg 1 before pg 2)
  const items = [];
  const seenIds = new Set();
  const countBySource = new Map();
  const countByCategoryKey = new Map();
  const okSources = new Set();
  let scanTruncated = false;

  for (const res of pageResults) {
    if (res.error || !res.list.length) continue;
    const { source, category } = res;
    const declaredStyle = explicitAiDrama(category.name);
    if (!declaredStyle) continue;
    const catKey = `${source.id}:${category.id}`;

    for (const vod of res.list) {
      const srcCount = countBySource.get(source.id) || 0;
      const cCount = countByCategoryKey.get(catKey) || 0;
      if (srcCount >= AI_SHORT_MAX_ITEMS_PER_SOURCE || cCount >= AI_SHORT_MAX_ITEMS_PER_CATEGORY) {
        scanTruncated = true;
        break;
      }

      const rawId = String(vod?.vod_id ?? '').trim();
      const title = cleanText(vod?.vod_name, 120);
      if (!rawId || !title) continue;

      const actualType = cleanText(vod?.type_name, 60);
      const rawCategory = actualType || category.name;
      const actualStyle = explicitAiDrama(rawCategory);
      if (!actualStyle) continue;
      if (declaredStyle !== 'unknown' && actualStyle !== 'unknown' && declaredStyle !== actualStyle) continue;

      const tags = splitList(vod?.vod_class, 24);
      const remarks = cleanText(vod?.vod_remarks, 60);
      if (isAiUnsafeOrNonNarrative(title, rawCategory, tags)) continue;
      if (BLOCK_LQ_NSFW_RE.test(`${title} ${remarks}`)) continue;

      const parsedLines = parseMacCmsM3u8Lines(vod, source);
      if (!parsedLines.length) continue;
      const line = parsedLines[0];
      if (!line.episodes.length) continue;

      const itemId = makeAiProviderId(source.id, rawId);
      if (seenIds.has(itemId)) continue;
      seenIds.add(itemId);

      const overview = cleanText(vod?.vod_content || vod?.vod_blurb, 240);
      let finalCategory = actualStyle !== 'unknown' ? actualStyle : declaredStyle;
      if (finalCategory === 'unknown') {
        finalCategory = inferAdmittedAiStyle(title, tags, `${remarks} ${overview}`);
      }

      const poster = normalizePosterUrl(vod?.vod_pic) || null;
      const year = normalizeYear(vod?.vod_year) || null;
      const region = normalizeAiRegion(vod?.vod_area);
      const score = parseScore(vod);
      const alias = cleanText(vod?.vod_sub, 120);
      const originalTitle = alias && alias !== title ? alias : null;
      const genres = [rawCategory, ...tags.filter((t) => t !== rawCategory)].slice(0, 6);
      const updatedAt = String(vod?.vod_time || '').trim() || new Date().toISOString();
      const hits = Math.max(0, Math.min(1000000, Math.round(Number(vod?.vod_hits) || 0)));

      const episodes = line.episodes.map((ep, idx) => {
        const epNum = ep.episode || idx + 1;
        return {
          id: `${itemId}:e${epNum}`,
          season: 1,
          episode: epNum,
          title: cleanText(ep.title || `第${epNum}集`, 60),
          url: ep.url,
        };
      });

      const evidence = [
        { source_id: source.id, kind: 'source_category', label: '片源明确标注 AI 短剧' },
      ];
      if (tags.some((t) => explicitAiDrama(t) !== null)) {
        evidence.push({ source_id: source.id, kind: 'source_tag', label: '片源明确标注 AI 短剧' });
      }
      const confidence = evidence.length >= 2 ? 'strong' : 'moderate';

      let hotScore = 40 + (poster ? 14 : 0) + Math.min(20, episodes.length * 0.5) + (score > 0 ? score * 3 : 0);
      const yr = Number(year) || 0;
      if (yr >= 2026) hotScore += 12;
      else if (yr >= 2025) hotScore += 8;
      else if (yr >= 2023) hotScore += 4;
      hotScore = Math.round((hotScore + hits * 0.0001) * 10) / 10;

      items.push({
        id: itemId,
        kind: 'series',
        title,
        original_title: originalTitle,
        sub_category: 'AI短剧',
        region,
        year,
        rating: score > 0 ? score : null,
        heat_score: hits || Math.round(hotScore * 10),
        hot_score: hotScore,
        overview,
        genres,
        poster_url: poster,
        backdrop_url: poster,
        runtime: remarks || `${episodes.length}集`,
        badges: ['AI短剧', '来源声明'],
        source_id: source.id,
        source_label: source.name,
        quality: line.quality,
        updated_at: updatedAt,
        episodes,
        ai_short: {
          status: 'source_declared',
          category: finalCategory,
          confidence,
          source_count: 1,
          availability: 'native_source',
          rights_note: '片源分类声明；实际播放权限及版权归属未独立核验',
          stale: false,
          evidence,
        },
      });

      okSources.add(source.id);
      countBySource.set(source.id, srcCount + 1);
      countByCategoryKey.set(catKey, cCount + 1);
    }
  }

  const cctvItem = buildCctvOfficialAiItem();
  items.push(cctvItem);
  capabilities.push({
    id: cctvItem.source_id,
    name: cctvItem.source_label,
    state: 'supported',
    categories: [{ id: 'official', name: '官方AI目录' }],
  });

  const sourceOptions = [];
  for (const s of AI_SHORT_SOURCES) {
    if (okSources.has(s.id)) sourceOptions.push({ id: s.id, label: s.name });
  }
  sourceOptions.push({ id: cctvItem.source_id, label: cctvItem.source_label });

  const sourcesFailed = probeResults.filter((p) => p.failed).length;
  const sourcesSucceeded = okSources.size + 1;
  const generatedAt = new Date().toISOString();
  const snapshotId = `static-ai-${crypto.createHash('sha1').update(`${generatedAt}:${items.length}`).digest('hex').slice(0, 12)}`;
  const sourceRevision = `static:${Date.now()}`;

  return {
    generated_at: generatedAt,
    snapshot_id: snapshotId,
    source_revision: sourceRevision,
    sources_queried: AI_SHORT_SOURCES.length + 1,
    sources_succeeded: sourcesSucceeded,
    sources_failed: sourcesFailed,
    scan_truncated: scanTruncated,
    source_options: sourceOptions,
    source_capabilities: capabilities,
    total: items.length,
    items,
  };
}

async function stageSite(discover, catalog, aiShortCatalog) {
  await fs.rm(SITE_DIR, { recursive: true, force: true });
  await fs.mkdir(SITE_ASSETS_DIR, { recursive: true });
  await fs.mkdir(SITE_DATA_DIR, { recursive: true });

  // 1. .nojekyll
  await fs.writeFile(path.join(SITE_DIR, '.nojekyll'), '', 'utf8');

  // 2. Data JSONs
  await fs.writeFile(path.join(SITE_DATA_DIR, 'discover.json'), JSON.stringify(discover), 'utf8');
  const catalogJson = JSON.stringify(catalog);
  await fs.writeFile(path.join(SITE_DATA_DIR, 'catalog.json'), catalogJson, 'utf8');
  const aiJson = JSON.stringify(aiShortCatalog);
  await fs.writeFile(path.join(SITE_DATA_DIR, 'ai-short-dramas.json'), aiJson, 'utf8');

  // 3. update.json + iOS ESign / AltStore software sources
  await fs.copyFile(UPDATE_MANIFEST_SRC, path.join(SITE_DIR, 'update.json'));
  for (const filename of IOS_SOURCE_FILES) {
    const src = path.join(DOCS_DIR, filename);
    try {
      await fs.copyFile(src, path.join(SITE_DIR, filename));
    } catch (err) {
      if (err?.code !== 'ENOENT') throw err;
    }
  }

  // 4. Static assets -> _site/assets/
  await copyWebAssets(WEB_SRC_DIR, SITE_ASSETS_DIR, true);
  try {
    await fs.copyFile(DOCS_APP_ICON_SRC, path.join(SITE_ASSETS_DIR, 'biro-app-icon.png'));
  } catch (err) {
    if (err?.code !== 'ENOENT') throw err;
  }

  // 5. index.html -> _site/index.html (with referrer meta, static web flag, relative ./assets/)
  const indexHtml = await fs.readFile(path.join(WEB_SRC_DIR, 'index.html'), 'utf8');
  await fs.writeFile(path.join(SITE_DIR, 'index.html'), rewriteIndexHtml(indexHtml), 'utf8');
  return { catalogBytes: Buffer.byteLength(catalogJson, 'utf8'), aiBytes: Buffer.byteLength(aiJson, 'utf8') };
}

async function main() {
  const t0 = Date.now();
  console.log(`[biro-pages] Probing ${AI_SHORT_SOURCES.length} MacCMS sources & building per-category HD catalogs + AI short dramas...`);
  const classEntries = await Promise.all(
    AI_SHORT_SOURCES.map(async (source) => {
      try {
        const classes = await probeSourceClasses(source);
        return [source.id, { failed: false, classes }];
      } catch (err) {
        console.warn(`[warn] probe ${source.name} failed: ${err?.message || err}`);
        return [source.id, { failed: true, classes: [] }];
      }
    })
  );
  const classMap = new Map(classEntries);
  const [{ discover, catalog }, aiShortCatalog] = await Promise.all([
    fetchAndBuildCatalog(classMap),
    fetchAndBuildAiShortCatalog(classMap),
  ]);
  const { catalogBytes, aiBytes } = await stageSite(discover, catalog, aiShortCatalog);

  const elapsedSec = ((Date.now() - t0) / 1000).toFixed(2);
  const stats = discover.quality_stats;
  const kindTotals = catalog.items.reduce((acc, it) => {
    acc[it.kind] = (acc[it.kind] || 0) + 1;
    return acc;
  }, {});
  const aiCats = aiShortCatalog.items.reduce((acc, it) => {
    const k = it.ai_short?.category || 'unknown';
    acc[k] = (acc[k] || 0) + 1;
    return acc;
  }, {});
  console.log(`[biro-pages] Staged _site/ in ${elapsedSec}s`);
  console.log(
    `[biro-pages] Sources OK: ${stats.sources_ok}/${stats.sources_queried} | Raw: ${stats.raw_records} | Filtered: ${stats.filtered_low_quality} | Catalog items: ${catalog.items.length} bytes=${catalogBytes} kinds=${JSON.stringify(kindTotals)}`
  );
  console.log(
    `[biro-pages] Discover buckets: hero=${discover.hero.length}, hot_all=${discover.hot_all.length}, movies=${discover.movies.length}, series=${discover.series.length}, cn_anime=${discover.cn_anime.length}, jp_anime=${discover.jp_anime.length}, variety=${discover.variety.length}, documentary=${discover.documentary.length}, calendar_days=${discover.calendar.length}`
  );
  console.log(
    `[biro-pages] AI short dramas: ok=${aiShortCatalog.sources_succeeded}/${aiShortCatalog.sources_queried} failed=${aiShortCatalog.sources_failed} items=${aiShortCatalog.total} bytes=${aiBytes} cats=${JSON.stringify(aiCats)}`
  );
}

main().catch((err) => {
  console.error('[biro-pages] Build failed:', err);
  process.exitCode = 1;
});
