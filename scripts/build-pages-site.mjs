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
  const u = String(raw || '').trim();
  if (!u) return '';
  if (u.startsWith('//')) return `https:${u}`;
  if (/^http:\/\//i.test(u)) return u.replace(/^http:\/\//i, 'https://');
  if (/^https:\/\//i.test(u)) return u;
  return '';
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

function classifyVod(vod, area) {
  const typeText = `${vod.type_name || ''} ${vod.vod_class || ''}`;
  const fullText = `${typeText} ${area || ''} ${vod.vod_area || ''}`;

  if (/纪录|记录/.test(typeText)) {
    return { kind: 'documentary', sub: '纪录片' };
  }
  if (/动漫|动画|番剧|国漫|日漫|少儿/.test(typeText)) {
    if (/日漫|日本/.test(fullText)) return { kind: 'anime', sub: '日漫' };
    if (/欧美|美国|英国|法国/.test(fullText)) return { kind: 'anime', sub: '欧美动漫' };
    return { kind: 'anime', sub: '国漫' };
  }
  if (/综艺|真人秀|脱口秀|晚会|演唱会/.test(typeText)) {
    if (/日韩|韩国|日本/.test(fullText)) return { kind: 'variety', sub: '日韩综艺' };
    if (/欧美|美国|英国/.test(fullText)) return { kind: 'variety', sub: '欧美综艺' };
    if (/港台|香港|台湾/.test(fullText)) return { kind: 'variety', sub: '港台综艺' };
    return { kind: 'variety', sub: '大陆综艺' };
  }
  if (/电影|片$/.test(typeText) && !/剧|连续|短剧/.test(typeText)) {
    if (/中国|大陆|内地|香港|台湾|港台/.test(fullText)) return { kind: 'movie', sub: '华语电影' };
    if (/韩国/.test(fullText)) return { kind: 'movie', sub: '韩国电影' };
    if (/日本/.test(fullText)) return { kind: 'movie', sub: '日本电影' };
    return { kind: 'movie', sub: '海外电影' };
  }
  if (/剧|连续|短剧/.test(typeText)) {
    if (/韩剧|韩国/.test(fullText)) return { kind: 'series', sub: '韩剧' };
    if (/日剧|日本/.test(fullText)) return { kind: 'series', sub: '日剧' };
    if (/美剧|欧美|美国|英国/.test(fullText)) return { kind: 'series', sub: '欧美剧' };
    if (/港剧|台剧|香港|台湾|港台/.test(fullText)) return { kind: 'series', sub: '港台剧' };
    if (/泰剧|泰国|海外/.test(fullText)) return { kind: 'series', sub: '海外剧' };
    return { kind: 'series', sub: '国产剧' };
  }
  return {
    kind: 'movie',
    sub: /中国|大陆|内地|香港|台湾|港台/.test(fullText) ? '华语电影' : '海外电影',
  };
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

async function fetchSourcePage(source, pg) {
  const url = `${source.api_url}?ac=detail&pg=${pg}`;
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
  return { source, pg, list };
}

function buildMergedItemEpisodes(lines) {
  const epMap = new Map();
  for (const line of lines) {
    for (let idx = 0; idx < line.episodes.length; idx++) {
      const ep = line.episodes[idx];
      const epNum = idx + 1;
      if (!epMap.has(epNum)) {
        epMap.set(epNum, {
          episode: epNum,
          title: ep.title || `第${epNum}集`,
          streams: [],
        });
      }
      const target = epMap.get(epNum);
      if (target.streams.length < MAX_LINES_PER_ITEM && !target.streams.some((s) => s.url === ep.url)) {
        target.streams.push({
          id: `${line.id}_ep${epNum}`,
          label: line.label,
          url: ep.url,
          quality: line.quality,
          source_kind: 'vod',
          is_hls: true,
        });
      }
    }
  }
  return Array.from(epMap.values()).sort((a, b) => a.episode - b.episode);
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

async function fetchAndBuildCatalog() {
  const tasks = [];
  for (const source of CURATED_SOURCES) {
    for (const pg of PAGES_PER_SOURCE) {
      tasks.push(
        fetchSourcePage(source, pg).catch((err) => ({
          source,
          pg,
          error: err?.message || String(err),
          list: [],
        }))
      );
    }
  }

  const results = await Promise.all(tasks);
  const okSourceIds = new Set();
  let rawCount = 0;
  let filteredLowQuality = 0;
  let skippedNoM3u8 = 0;

  const mergedByKey = new Map();

  for (const res of results) {
    if (res.error) {
      console.warn(`[warn] ${res.source.name} pg=${res.pg} failed: ${res.error}`);
      continue;
    }
    okSourceIds.add(res.source.id);
    for (const vod of res.list) {
      rawCount++;
      const title = cleanText(vod.vod_name, 120);
      if (!title) continue;

      const filterHay = `${title} ${vod.vod_remarks || ''} ${vod.type_name || ''} ${vod.vod_class || ''} ${vod.vod_sub || ''}`;
      if (BLOCK_LQ_NSFW_RE.test(filterHay)) {
        filteredLowQuality++;
        continue;
      }

      const newLines = parseMacCmsM3u8Lines(vod, res.source);
      if (!newLines.length) {
        skippedNoM3u8++;
        continue;
      }

      const key = normKey(title);
      if (!key) continue;

      const area = normalizeArea(vod.vod_area);
      const { kind, sub } = classifyVod(vod, area);
      const poster = normalizePosterUrl(vod.vod_pic);
      const score = parseScore(vod);
      const year = normalizeYear(vod.vod_year);
      const overview = cleanText(vod.vod_blurb || vod.vod_content, 300);
      const director = splitList(vod.vod_director, 4);
      const actors = splitList(vod.vod_actor, 8);
      const genres = splitList(vod.vod_class || vod.type_name, 4);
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

  const items = [];
  for (const entry of mergedByKey.values()) {
    const episodes = buildMergedItemEpisodes(entry.lines);
    const streams = episodes[0]?.streams || [];
    if (!streams.length) continue;

    const lineCount = entry.lines.length;
    const badges = [entry.quality, lineCount > 1 ? `${lineCount}线` : entry.lines[0].source, entry.sub]
      .filter(Boolean)
      .slice(0, 3);
    const sourceLabel = lineCount > 1 ? `${lineCount}线 ${entry.quality}` : entry.lines[0].label;

    const fullItem = {
      ...entry,
      source_label: sourceLabel,
      badges,
      specBadges: badges,
      streams,
      episodes,
    };
    fullItem.hot_score = computeHotScore(fullItem);
    items.push(fullItem);
  }

  items.sort((a, b) => b.hot_score - a.hot_score || b.score - a.score);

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

async function stageSite(discover, catalog) {
  await fs.rm(SITE_DIR, { recursive: true, force: true });
  await fs.mkdir(SITE_ASSETS_DIR, { recursive: true });
  await fs.mkdir(SITE_DATA_DIR, { recursive: true });

  // 1. .nojekyll
  await fs.writeFile(path.join(SITE_DIR, '.nojekyll'), '', 'utf8');

  // 2. Data JSONs
  await fs.writeFile(path.join(SITE_DATA_DIR, 'discover.json'), JSON.stringify(discover), 'utf8');
  await fs.writeFile(path.join(SITE_DATA_DIR, 'catalog.json'), JSON.stringify(catalog), 'utf8');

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
}

async function main() {
  const t0 = Date.now();
  console.log(`[biro-pages] Fetching live HD catalogs from ${CURATED_SOURCES.length} MacCMS sources (pg=1..2)...`);
  const { discover, catalog } = await fetchAndBuildCatalog();
  await stageSite(discover, catalog);

  const elapsedSec = ((Date.now() - t0) / 1000).toFixed(2);
  const stats = discover.quality_stats;
  console.log(`[biro-pages] Staged _site/ in ${elapsedSec}s`);
  console.log(
    `[biro-pages] Sources OK: ${stats.sources_ok}/${stats.sources_queried} | Raw: ${stats.raw_records} | Filtered LQ/NSFW: ${stats.filtered_low_quality} | Unique HD items: ${catalog.items.length}`
  );
  console.log(
    `[biro-pages] Discover buckets: hero=${discover.hero.length}, hot_all=${discover.hot_all.length}, movies=${discover.movies.length}, series=${discover.series.length}, cn_anime=${discover.cn_anime.length}, jp_anime=${discover.jp_anime.length}, variety=${discover.variety.length}, documentary=${discover.documentary.length}, calendar_days=${discover.calendar.length}`
  );
}

main().catch((err) => {
  console.error('[biro-pages] Build failed:', err);
  process.exitCode = 1;
});
