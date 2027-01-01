// Biro Cinema Web Player Extras — Subtitles, Multi-Audio, Danmaku Fetch/Import,
// Native mpv Remote, DLNA Remote, LAN Handoff, and Hardware Watchdog / Auto-Pilot.
// Pure ES module, zero external runtime dependencies.

const SUB_PREFS_STORAGE_KEY = 'biro_sub_prefs_v1';

const DEFAULT_SUB_PREFS = Object.freeze({
  enabled: true,
  size: 'md',       // 'sm' | 'md' | 'lg'
  position: 'low',  // 'low' | 'mid' | 'high'
  delaySec: 0,      // -10.0 .. +10.0, step 0.5
});

const SUB_SIZE_PX = Object.freeze({
  sm: 'var(--cinema-sub-size-sm, clamp(14px, 1.8vw, 18px))',
  md: 'var(--cinema-sub-size-md, clamp(18px, 2.3vw, 24px))',
  lg: 'var(--cinema-sub-size-lg, clamp(22px, 2.9vw, 31px))',
});

const SUB_POS_BOTTOM = Object.freeze({
  low: 'var(--cinema-sub-pos-low, 6%)',
  mid: 'var(--cinema-sub-pos-mid, 14%)',
  high: 'var(--cinema-sub-pos-high, 24%)',
});

async function defaultApiGet(path, {signal} = {}) {
  const res = await fetch(path,{signal});
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return res.json();
}

async function defaultApiPost(path, body) {
  const res = await fetch(path, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return res.json();
}

function escapeHtml(str) {
  return String(str ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

function formatClock(sec) {
  const s = Math.max(0, Math.floor(Number(sec) || 0));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = s % 60;
  const mm = String(m).padStart(2, '0');
  const ss = String(r).padStart(2, '0');
  return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
}

function parseClockToSec(val) {
  if (typeof val === 'number' && Number.isFinite(val)) return Math.max(0, val);
  if (typeof val !== 'string') return 0;
  const trimmed = val.trim();
  if (!trimmed) return 0;
  if (/^\d+(\.\d+)?$/.test(trimmed)) return Math.max(0, Number(trimmed));
  const parts = trimmed.replace(',', '.').split(':');
  if (parts.length === 3) {
    return Math.max(0, (Number(parts[0]) || 0) * 3600 + (Number(parts[1]) || 0) * 60 + (Number(parts[2]) || 0));
  }
  if (parts.length === 2) {
    return Math.max(0, (Number(parts[0]) || 0) * 60 + (Number(parts[1]) || 0));
  }
  return 0;
}

function extractMediaTokenPrefix(urlOrPrefix) {
  if (!urlOrPrefix || typeof urlOrPrefix !== 'string') return null;
  const match = urlOrPrefix.match(/(\/api\/media\/[^/?#]+)/);
  if (match) return match[1].replace(/\/+$/, '');
  const trimmed = urlOrPrefix.trim().replace(/\/+$/, '');
  if (/^[A-Za-z0-9_-]{8,}$/.test(trimmed)) return `/api/media/${trimmed}`;
  return null;
}

function commandSucceeded(res) {
  return res?.ok === true && (!res.result?.error || res.result.error === 'success');
}
function rejectedCommand(res, fallback) {
  return { ok: false, error: String(res?.error || res?.result?.error || fallback) };
}

function isElementVisible(el) {
  if (!el) return false;
  if (el.classList?.contains('hidden')) return false;
  const style = window.getComputedStyle?.(el);
  if (style && (style.display === 'none' || style.visibility === 'hidden' || style.opacity === '0')) {
    return false;
  }
  return true;
}

function normalizeDanmakuComment(item) {
  if (!item || typeof item !== 'object') return null;
  const text = String(item.text ?? item.content ?? '').trim();
  if (!text) return null;
  const timeSec = Number(item.time_sec ?? item.time ?? item.t ?? 0);
  return {
    time_sec: Number.isFinite(timeSec) && timeSec >= 0 ? timeSec : 0,
    text,
    color: item.color || '#F5F7FA',
    kind: item.kind ?? item.type ?? item.mode ?? 'scroll',
  };
}

// ==================== 1. WebVTT Parser & SubtitleController ====================

function parseVttTimestamp(raw) {
  if (!raw) return NaN;
  const cleaned = raw.trim().replace(',', '.');
  const m3 = cleaned.match(/^(\d{1,3}):(\d{2}):(\d{2})(?:\.(\d{1,3}))?$/);
  if (m3) {
    const ms = m3[4] ? Number(m3[4].padEnd(3, '0')) : 0;
    return Number(m3[1]) * 3600 + Number(m3[2]) * 60 + Number(m3[3]) + ms / 1000;
  }
  const m2 = cleaned.match(/^(\d{1,3}):(\d{2})(?:\.(\d{1,3}))?$/);
  if (m2) {
    const ms = m2[3] ? Number(m2[3].padEnd(3, '0')) : 0;
    return Number(m2[1]) * 60 + Number(m2[2]) + ms / 1000;
  }
  return NaN;
}

function sanitizeVttCueText(rawText) {
  // Strip WebVTT/HTML tags other than simple <i>, </i>, <b>, </b>, while escaping everything else.
  const tokens = [];
  let i = 0;
  const src = String(rawText || '');
  const openStack = [];

  while (i < src.length) {
    const lt = src.indexOf('<', i);
    if (lt === -1) {
      tokens.push(escapeHtml(src.slice(i)));
      break;
    }
    if (lt > i) {
      tokens.push(escapeHtml(src.slice(i, lt)));
    }
    const gt = src.indexOf('>', lt + 1);
    if (gt === -1) {
      tokens.push(escapeHtml(src.slice(lt)));
      break;
    }
    const tagInner = src.slice(lt + 1, gt).trim();
    const lower = tagInner.toLowerCase();
    if (lower === 'i' || lower === 'b') {
      openStack.push(lower);
      tokens.push(`<${lower}>`);
    } else if (lower === '/i' || lower === '/b') {
      const tag = lower.slice(1);
      const idx = openStack.lastIndexOf(tag);
      if (idx !== -1) {
        openStack.splice(idx, 1);
        tokens.push(`</${tag}>`);
      }
    }
    // All other tags (<c.*>, <v ...>, <u...>, <font...>, timestamps) are stripped safely.
    i = gt + 1;
  }

  while (openStack.length) {
    tokens.push(`</${openStack.pop()}>`);
  }

  const html = tokens.join('').replace(/\n/g, '<br>');
  const plain = src.replace(/<[^>]*>/g, '').trim();
  return { plain, html };
}

/**
 * Parses WebVTT text into sorted cue objects:
 * [{ start: number, end: number, text: string, html: string }]
 */
export function parseWebVttCues(vttText) {
  if (!vttText || typeof vttText !== 'string') return [];
  const normalized = vttText.replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n');
  const blocks = normalized.split(/\n{2,}/);
  const cues = [];

  for (const rawBlock of blocks) {
    const lines = rawBlock.split('\n');
    while (lines.length && !lines[0].trim()) lines.shift();
    while (lines.length && !lines[lines.length - 1].trim()) lines.pop();
    if (!lines.length) continue;

    const head = lines[0].trim();
    if (
      /^WEBVTT(?:\s|$)/i.test(head) ||
      /^NOTE(?:\s|$)/i.test(head) ||
      /^STYLE(?:\s|$)/i.test(head) ||
      /^REGION(?:\s|$)/i.test(head)
    ) {
      continue;
    }

    let timingIdx = lines.findIndex((l) => l.includes('-->'));
    if (timingIdx === -1) continue;

    const timingLine = lines[timingIdx].trim();
    const arrowParts = timingLine.split('-->');
    if (arrowParts.length < 2) continue;

    const start = parseVttTimestamp(arrowParts[0].trim());
    const endToken = arrowParts[1].trim().split(/\s+/)[0];
    const end = parseVttTimestamp(endToken);
    if (!Number.isFinite(start) || !Number.isFinite(end) || end <= start) continue;

    const bodyLines = lines.slice(timingIdx + 1);
    const rawBody = bodyLines.join('\n').trim();
    if (!rawBody) continue;

    const { plain, html } = sanitizeVttCueText(rawBody);
    if (!plain && !html) continue;

    cues.push({ start, end, text: plain, html });
  }

  cues.sort((a, b) => a.start - b.start || a.end - b.end);
  return cues;
}

function clampSubDelay(val) {
  const num = Number(val);
  if (!Number.isFinite(num)) return 0;
  const clamped = Math.max(-10.0, Math.min(10.0, num));
  return Math.round(clamped * 2) / 2;
}

export class SubtitleController {
  constructor(opts = {}) {
    this._explicitLayerEl = opts.layerEl || null;
    this.videoEl = opts.videoEl || null;
    this.apiGet = opts.apiGet || defaultApiGet;
    this.apiPost = opts.apiPost || defaultApiPost;
    this.onChange = typeof opts.onChange === 'function' ? opts.onChange : null;
    this.getPlaybackTime = typeof opts.getPlaybackTime === 'function' ? opts.getPlaybackTime : null;

    this.prefs = this._loadPrefs();
    this.tracks = [];
    this.activeTrackId = 'off';
    this.cues = [];
    this._vttCache = new Map();
    this._tokenPrefix = null;
    this._selectionGeneration = 0;
    this._selectionAbort = null;
    this._cueIndexSource = null;
    this._cueMaxEnds = [];

    this._lastSyncMs = 0;
    this._lastVideoTime = -1;
    this._lastRenderedKey = '';
    this._rafId = null;
    this._onTimeUpdate = null;
    this._onSeeked = null;

    if (this.videoEl) {
      this.attachVideo(this.videoEl);
    }
  }

  _getLayerEl() {
    if (this._explicitLayerEl && this._explicitLayerEl.isConnected !== false) {
      return this._explicitLayerEl;
    }
    return typeof document !== 'undefined' ? document.getElementById('cinemaSubLayer') : null;
  }

  _loadPrefs() {
    try {
      const raw = localStorage.getItem(SUB_PREFS_STORAGE_KEY);
      if (!raw) return { ...DEFAULT_SUB_PREFS };
      const parsed = JSON.parse(raw);
      return {
        enabled: typeof parsed.enabled === 'boolean' ? parsed.enabled : DEFAULT_SUB_PREFS.enabled,
        size: ['sm', 'md', 'lg'].includes(parsed.size) ? parsed.size : DEFAULT_SUB_PREFS.size,
        position: ['low', 'mid', 'high'].includes(parsed.position) ? parsed.position : DEFAULT_SUB_PREFS.position,
        delaySec: clampSubDelay(parsed.delaySec),
      };
    } catch {
      return { ...DEFAULT_SUB_PREFS };
    }
  }

  _savePrefs() {
    try {
      localStorage.setItem(SUB_PREFS_STORAGE_KEY, JSON.stringify(this.prefs));
    } catch {
      // ignore storage quota / private mode failures
    }
  }

  _emitChange() {
    if (this.onChange) {
      try {
        this.onChange(this.getState());
      } catch {
        // non-fatal
      }
    }
  }

  _currentVideoTime() {
    const sourceTime = this.getPlaybackTime?.();
    return Number.isFinite(sourceTime) ? Math.max(0, sourceTime) : (this.videoEl?.currentTime ?? Math.max(0, this._lastVideoTime));
  }

  cancelPendingSelection() { this._invalidateSelection(); }

  snapshotReloadSelection() {
    if (!this.prefs.enabled || this.activeTrackId === 'off') return null;
    const track = this.tracks.find(t => t.id === this.activeTrackId);
    if (!track) return null;
    if (track.kind === 'local' && typeof track.vtt === 'string') return { ...track, tokenPrefix: null };
    return { id: track.id, kind: track.kind, streamIndex: track.streamIndex, ...(track.kind==='embedded'&&typeof track.vtt==='string'&&this._tokenPrefix ? {vtt:track.vtt,tokenPrefix:this._tokenPrefix}: {}) };
  }

  attachVideo(videoEl) {
    this.detachVideo();
    this.videoEl = videoEl || null;
    if (!this.videoEl) return;

    this._onTimeUpdate = () => {
      if (!this.videoEl) return;
      this.sync(this._currentVideoTime(), false);
    };
    this._onSeeked = () => {
      if (!this.videoEl) return;
      this.sync(this._currentVideoTime(), true);
    };
    this.videoEl.addEventListener('timeupdate', this._onTimeUpdate);
    this.videoEl.addEventListener('seeked', this._onSeeked);

    const loop = () => {
      if (this.videoEl && !this.videoEl.paused && this.prefs.enabled && this.cues.length) {
        this.sync(this._currentVideoTime(), false);
      }
      this._rafId = typeof requestAnimationFrame === 'function' ? requestAnimationFrame(loop) : null;
    };
    if (typeof requestAnimationFrame === 'function') {
      this._rafId = requestAnimationFrame(loop);
    }
  }

  detachVideo() {
    if (this._rafId && typeof cancelAnimationFrame === 'function') {
      cancelAnimationFrame(this._rafId);
      this._rafId = null;
    }
    if (this.videoEl && this._onTimeUpdate) {
      this.videoEl.removeEventListener('timeupdate', this._onTimeUpdate);
    }
    if (this.videoEl && this._onSeeked) {
      this.videoEl.removeEventListener('seeked', this._onSeeked);
    }
    this._onTimeUpdate = null;
    this._onSeeked = null;
  }

  _invalidateSelection() {
    this._selectionGeneration += 1;
    this._selectionAbort?.abort();
    this._selectionAbort = null;
    return this._selectionGeneration;
  }

  _cacheVtt(key, text) {
    this._vttCache.delete(key);
    while (this._vttCache.size >= 32) this._vttCache.delete(this._vttCache.keys().next().value);
    this._vttCache.set(key, text);
  }

  setTracks(tracks = [], { tokenPrefix = null, preserveLocal = false } = {}) {
    this._invalidateSelection();
    const previousTrack = this.tracks.find(t => t.id === this.activeTrackId);
    if (tokenPrefix) {
      this._tokenPrefix = extractMediaTokenPrefix(tokenPrefix) || tokenPrefix;
    }
    const existingLocals = preserveLocal ? this.tracks.filter((t) => t.kind === 'local') : [];
    const normalized = (Array.isArray(tracks) ? tracks : []).map((t, idx) => ({
      id: String(t.id ?? `sub_${t.streamIndex ?? t.stream_index ?? idx}`),
      label: String(t.label || t.title || t.language || `字幕 ${idx + 1}`),
      language: String(t.language || t.lang || ''),
      kind: t.kind || 'embedded',
      streamIndex: t.streamIndex ?? t.stream_index ?? null,
      trackOrder: t.trackOrder ?? t.track_order ?? idx + 1,
      url: t.url || null,
      vtt: typeof t.vtt === 'string' ? t.vtt : null,
      tokenPrefix: t.tokenPrefix || this._tokenPrefix || null,
    }));

    this.tracks = [...normalized, ...existingLocals];
    const nextTrack = this.tracks.find(t => t.id === this.activeTrackId);
    const changedSource = previousTrack && nextTrack && previousTrack !== nextTrack &&
      (previousTrack.kind !== nextTrack.kind || previousTrack.tokenPrefix !== nextTrack.tokenPrefix ||
       previousTrack.url !== nextTrack.url || previousTrack.streamIndex !== nextTrack.streamIndex);
    if (this.activeTrackId !== 'off' && (!nextTrack || changedSource)) {
      this.activeTrackId = 'off';
      this.cues = [];
      this._renderCues([]);
    }
    this._emitChange();
    return this.tracks;
  }

  async loadLocalFile(file) {
    if (!file) throw new Error('未选择字幕文件');
    if (Number(file.size) > 8 * 1024 * 1024) throw new Error('字幕文件过大');
    const generation = this._invalidateSelection();
    const content = await file.text();
    if (generation !== this._selectionGeneration) return null;
    const name = String(file.name || 'local.vtt');
    const dotIdx = name.lastIndexOf('.');
    const ext = dotIdx >= 0 ? name.slice(dotIdx + 1).toLowerCase() : 'srt';

    let vttText = '';
    try {
      const res = await this.apiPost('/api/subtitles/convert', { content, ext });
      if (res && typeof res === 'object') {
        if (res.ok === false && ext !== 'vtt') {
          throw new Error(res.error || '字幕格式转换失败');
        }
        vttText = String(res.vtt ?? res.content ?? res.data ?? '');
      }
    } catch (err) {
      if (ext === 'vtt') {
        vttText = content;
      } else {
        throw err;
      }
    }

    if (generation !== this._selectionGeneration) return null;
    if (!vttText.trim()) {
      throw new Error('转换后的字幕内容为空');
    }

    const trackId = `local_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`;
    const track = {
      id: trackId,
      label: name.replace(/\.[^.]+$/, '') || '本地字幕',
      language: 'local',
      kind: 'local',
      streamIndex: null,
      vtt: vttText,
    };

    this.tracks.push(track);
    this._cacheVtt(trackId, vttText);
    await this.selectTrack(trackId);
    return track;
  }

  async loadVttText(label, vttText, { language = '' } = {}) {
    const clean = String(vttText || '').trim();
    if (!clean) throw new Error('字幕内容为空');
    const trackId = `ai_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`;
    const track = {
      id: trackId,
      label: label || 'AI 字幕',
      language: String(language || ''),
      kind: 'local',
      streamIndex: null,
      vtt: clean,
    };
    this.tracks.push(track);
    this._cacheVtt(trackId, clean);
    await this.selectTrack(trackId);
    return track;
  }

  async selectTrack(trackId, tokenPrefix = null) {
    const generation = this._invalidateSelection();
    const controller = typeof AbortController === 'function' ? new AbortController() : null;
    this._selectionAbort = controller;
    const isCurrent = () => generation === this._selectionGeneration;
    if (tokenPrefix) {
      this._tokenPrefix = extractMediaTokenPrefix(tokenPrefix) || tokenPrefix;
    }

    if (!trackId || trackId === 'off') {
      this.activeTrackId = 'off';
      this.prefs.enabled = false;
      this.cues = [];
      this._savePrefs();
      this._renderCues([]);
      this._emitChange();
      return null;
    }

    const track = this.tracks.find((t) => String(t.id) === String(trackId));
    if (!track) {
      throw new Error(`未找到字幕轨道: ${trackId}`);
    }

    let vttText = track.vtt || (track.kind === 'local' ? this._vttCache.get(track.id) : '') || '';
    const trustedReadTimer=track.kind==='embedded'&&!vttText&&controller ? setTimeout(()=>controller.abort(),120000):null;
    try {

    if (!vttText && track.kind === 'embedded' && track.streamIndex != null) {
      const prefix = extractMediaTokenPrefix(tokenPrefix || track.tokenPrefix || this._tokenPrefix);
      if (!prefix) throw new Error('缺少媒体令牌前缀，无法提取内嵌字幕');
      const cacheKey = `${prefix}:sub:${track.streamIndex}`;
      if (this._vttCache.has(cacheKey)) {
        vttText = this._vttCache.get(cacheKey);
      } else {
        const res = await fetch(`${prefix}/subtitle/${encodeURIComponent(track.streamIndex)}`, { signal: controller?.signal });
        if (!res.ok) throw new Error(`内嵌字幕提取失败 (HTTP ${res.status})`);
        const ct = (res.headers.get('content-type') || '').toLowerCase();
        if (ct.includes('application/json')) {
          const json = await res.json();
          if (json.ok === false) throw new Error(json.error || '内嵌字幕提取失败');
          vttText = String(json.vtt ?? json.content ?? '');
        } else {
          vttText = await res.text();
        }
        if (isCurrent()) this._cacheVtt(cacheKey, vttText);
      }
      track.vtt = vttText;
    } else if (!vttText && track.kind === 'remote' && track.url) {
      const cacheKey = `remote:${track.url}`;
      if (this._vttCache.has(cacheKey)) {
        vttText = this._vttCache.get(cacheKey);
      } else {
        const res = await fetch(track.url, { signal: controller?.signal });
        if (!res.ok) throw new Error(`远程字幕加载失败 (HTTP ${res.status})`);
        vttText = await res.text();
        if (isCurrent()) this._cacheVtt(cacheKey, vttText);
      }
      track.vtt = vttText;
    }

    } catch (err) {
      if (!isCurrent() || err?.name === 'AbortError') return null;
      throw err;
    } finally {clearTimeout(trustedReadTimer);}
    if (!isCurrent() || !this.tracks.includes(track)) return null;
    if (this._selectionAbort === controller) this._selectionAbort = null;
    this.cues = parseWebVttCues(vttText);
    this.activeTrackId = track.id;
    this.prefs.enabled = true;
    this._savePrefs();
    this._lastRenderedKey = '';
    this.sync(this._currentVideoTime(), true);
    this._emitChange();
    return track;
  }

  setPrefs(partial = {}) {
    if (typeof partial.enabled === 'boolean') this.prefs.enabled = partial.enabled;
    if (['sm', 'md', 'lg'].includes(partial.size)) this.prefs.size = partial.size;
    if (['low', 'mid', 'high'].includes(partial.position)) this.prefs.position = partial.position;
    if (partial.delaySec !== undefined) this.prefs.delaySec = clampSubDelay(partial.delaySec);
    this._savePrefs();
    this._lastRenderedKey = '';
    this.sync(this._currentVideoTime(), true);
    this._emitChange();
    return { ...this.prefs };
  }

  sync(currentTimeSec, force = false) {
    const t = Number(currentTimeSec);
    if (!Number.isFinite(t)) return;

    const now = typeof performance !== 'undefined' ? performance.now() : Date.now();
    const jumped = Math.abs(t - this._lastVideoTime) > 0.45;
    if (!force && !jumped && now - this._lastSyncMs < 95) {
      return;
    }
    this._lastSyncMs = now;
    this._lastVideoTime = t;

    if (!this.prefs.enabled || this.activeTrackId === 'off' || !this.cues.length) {
      this._renderCues([]);
      return;
    }

    // Positive delaySec delays subtitle display (+1.0s => cue at 10s displays at video time 11s).
    const lookupTime = t - this.prefs.delaySec;
    const active = [];
    // Binary search for first cue that could overlap lookupTime.
    let lo = 0;
    let hi = this.cues.length - 1;
    let startIdx = this.cues.length;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      if (this.cues[mid].start <= lookupTime) {
        lo = mid + 1;
      } else {
        startIdx = mid;
        hi = mid - 1;
      }
    }
    // Prefix maximum ends locate every overlapping cue, without a fixed back-scan limit.
    if (this._cueIndexSource !== this.cues) {
      this._cueIndexSource = this.cues;
      let maxEnd = -Infinity;
      this._cueMaxEnds = this.cues.map(cue => (maxEnd = Math.max(maxEnd, cue.end)));
    }
    lo = 0;
    hi = startIdx;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (this._cueMaxEnds[mid] <= lookupTime) lo = mid + 1;
      else hi = mid;
    }
    for (let i = lo; i < startIdx; i++) {
      const cue = this.cues[i];
      if (cue.start <= lookupTime && lookupTime < cue.end) {
        active.push(cue);
      }
    }

    this._renderCues(active);
  }

  _renderCues(activeCues) {
    const layer = this._getLayerEl();
    if (!layer) return;

    const styleSig = `${this.prefs.size}|${this.prefs.position}`;
    const cueSig = activeCues.length
      ? `${styleSig}|${activeCues.map((c) => `${c.start}:${c.end}:${c.html}`).join('||')}`
      : 'EMPTY';

    // The actual DOM starts hidden; writing cues alone cannot display them
    // because the shared .hidden rule is !important. Keep visibility in sync
    // even for repeated cue signatures (e.g. after a native window redraw).
    const visible = activeCues.length > 0;
    if (visible) {
      layer.classList.remove('hidden');
      layer.classList.remove('empty');
    } else {
      layer.classList.add('hidden');
      layer.classList.add('empty');
    }
    const size = this.prefs.size || 'md';
    const position = this.prefs.position || 'low';
    layer.dataset.subSize = size;
    layer.dataset.subPos = position;
    for (const item of ['sm','md','lg']) {
      if (item === size) layer.classList.add('size-'+item);
      else layer.classList.remove('size-'+item);
    }
    for (const item of ['low','mid','high']) {
      if (item === position) layer.classList.add('pos-'+item);
      else layer.classList.remove('pos-'+item);
    }
    // Native Biro subtitle layer has desktop/mobile/HUD-aware CSS. Avoid
    // inline bottom/size overrides that place text under the HUD or safe area.
    if (layer.id === 'cinemaSubLayer' || layer.classList.contains?.('cinema-sub-layer')) {
      layer.style.bottom = '';
      layer.style.fontSize = '';
    } else {
      // Preserve the explicitly supplied custom layer fallback.
      layer.style.bottom = SUB_POS_BOTTOM[position] || SUB_POS_BOTTOM.low;
      layer.style.fontSize = SUB_SIZE_PX[size] || SUB_SIZE_PX.md;
    }
    if (cueSig === this._lastRenderedKey) return;
    this._lastRenderedKey = cueSig;
    if (!visible) {
      layer.textContent = '';
      layer.setAttribute?.('aria-hidden','true');
      return;
    }
    layer.setAttribute?.('aria-hidden','false');
    // Never insert provider subtitle text as raw HTML. Retain the existing
    // tiny allowlist (<b>, <i>, line breaks) using constructed DOM nodes and
    // text nodes only. No URL, style, event or attribute can become markup.
    const doc = layer.ownerDocument;
    if (!doc?.createElement || !doc?.createTextNode) {
      layer.textContent = activeCues.map(cue => cue.text).join('\n');
      return;
    }
    const entities = { amp:'&', lt:'<', gt:'>', quot:'"', '#39':"'" };
    const textNode = text => doc.createTextNode(text.replace(/&(amp|lt|gt|quot|#39);/g, (_, k) => entities[k]));
    const spans = activeCues.map(cue => {
      const span = doc.createElement('span');
      span.className = 'cinema-sub-cue';
      const stack = [span];
      for (const part of String(cue.html || '').split(/(<\/?[bi]>|<br>)/g)) {
        if (!part) continue;
        if (part === '<br>') { stack.at(-1).appendChild(doc.createElement('br')); continue; }
        if (part === '<b>' || part === '<i>') {
          const element = doc.createElement(part[1]);
          stack.at(-1).appendChild(element);stack.push(element);continue;
        }
        if (part === '</b>' || part === '</i>') {
          const tag=part[2].toUpperCase();
          const index=stack.findLastIndex((node,index) => index>0 && node.tagName===tag);
          if(index>0)stack.length=index;
          continue;
        }
        stack.at(-1).appendChild(textNode(part));
      }
      return span;
    });
    if (layer.replaceChildren) layer.replaceChildren(...spans);
    else { layer.textContent='';spans.forEach(span=>layer.appendChild(span)); }
  }

  clear() {
    this._invalidateSelection();
    this._vttCache.clear();
    this._cueIndexSource = null;
    this._cueMaxEnds = [];
    this.tracks = [];
    this.activeTrackId = 'off';
    this.cues = [];
    this._tokenPrefix = null;
    this._lastVideoTime = -1;
    this._lastRenderedKey = '';
    this._renderCues([]);
    this._emitChange();
  }

  getState() {
    return {
      enabled: this.prefs.enabled && this.activeTrackId !== 'off',
      activeTrackId: this.activeTrackId,
      size: this.prefs.size,
      position: this.prefs.position,
      delaySec: this.prefs.delaySec,
      prefs: { ...this.prefs },
      tracks: this.tracks.map((t) => ({
        id: t.id,
        label: t.label,
        language: t.language,
        kind: t.kind,
        streamIndex: t.streamIndex,
      })),
      cueCount: this.cues.length,
    };
  }

  destroy() {
    this.detachVideo();
    this.clear();
  }
}

// ==================== 2. AudioTrackController ====================

export class AudioTrackController {
  constructor(opts = {}) {
    this.apiGet = opts.apiGet || defaultApiGet;
    this.apiPost = opts.apiPost || defaultApiPost;
    this.onChange = typeof opts.onChange === 'function' ? opts.onChange : null;

    this.audioTracks = [];
    this.subtitleTracks = [];
    this.activeAudioId = null;
    this.tokenPrefix = null;
    this._probeGeneration = 0;
    this._selectionTail = Promise.resolve();
    this._probeAbort=null; this._probeTask=null; this._probeSubscription=null; this.probeState='idle';
  }

  _emitChange() {
    if (this.onChange) {
      try {
        this.onChange(this.getState());
      } catch {
        // non-fatal
      }
    }
  }

  _publishProbeState(state,generation) {
    if(generation!==this._probeGeneration||state===this.probeState)return;
    this.probeState=state;this._emitChange();
  }

  _cancelProbe() {
    const sub=this._probeSubscription;this._probeSubscription=null;
    this._probeAbort?.abort();this._probeAbort=null;this._probeTask=null;
    if(sub?.clientId){
      // Best-effort release only our subscription; server binds it to same token/generation.
      Promise.resolve().then(()=>this.apiPost(sub.prefix+'/tracks/cancel',{probe_id:sub.probeId??null,client_id:sub.clientId},{timeoutMs:5000,retries:0})).catch(()=>{});
    }
  }

  probeForStream(proxyUrl,hls=null,videoEl=null,opts={}) {
    const prefix=extractMediaTokenPrefix(proxyUrl);
    if(this._probeTask?.prefix===prefix&&!opts.force&&!opts.signal?.aborted)return this._probeTask.promise;
    this._cancelProbe();
    const generation=++this._probeGeneration;
    const controller=new AbortController();this._probeAbort=controller;
    const abort=()=>{if(this._probeAbort===controller)this._cancelProbe();};
    opts.signal?.addEventListener('abort',abort,{once:true});
    if(opts.signal?.aborted){abort();return Promise.resolve(null);}
    const task={prefix,promise:null};this._probeTask=task;
    const overall=setTimeout(()=>{if(this._probeTask===task){this._publishProbeState('failed',generation);this._cancelProbe();}},120000);
    task.promise=this._probeForStream(prefix,hls,videoEl,opts,generation,controller.signal)
      .finally(()=>{clearTimeout(overall);opts.signal?.removeEventListener('abort',abort);if(this._probeTask===task){this._probeTask=null;this._probeAbort=null;this._probeSubscription=null;}});
    return task.promise;
  }

  async _readVerifiedTrackMetadata(tokenPrefix,generation,signal) {
    if(!tokenPrefix)return {state:'unavailable',audio_tracks:[],subtitle_tracks:[]};
    const current=()=>generation===this._probeGeneration&&!signal.aborted;
    const clientId=globalThis.crypto?.getRandomValues ? Array.from(globalThis.crypto.getRandomValues(new Uint8Array(16)),v=>v.toString(16).padStart(2,'0')).join('') : null;
    const subscription={prefix:tokenPrefix,clientId,probeId:null};
    this._probeSubscription=subscription;
    const deadline=Date.now()+120000;
    let succeeded=false;
    const wait=ms=>new Promise((resolve,reject)=>{
      if(signal.aborted){reject(new DOMException('Cancelled','AbortError'));return;}
      const cancelled=()=>{clearTimeout(timer);reject(new DOMException('Cancelled','AbortError'));};
      const timer=setTimeout(()=>{signal.removeEventListener('abort',cancelled);resolve();},ms);
      signal.addEventListener('abort',cancelled,{once:true});
    });
    try {
      for(;;){
        if(!current())return null;
        const left=deadline-Date.now();if(left<=0)throw new Error('track probe deadline');
        const suffix=clientId?'?async_probe=1&client_id='+encodeURIComponent(clientId):'';
        // Compatibility with old blocking server is narrowly scoped to this
        // single request; no automatic transport retry may duplicate a hash.
        const res=await this.apiGet(tokenPrefix+'/tracks'+suffix,{timeoutMs:Math.max(1,Math.min(left,120000)),retries:0,signal});
        if(!current())return null;
        if(!res||res.ok!==true) return {state:'failed'};
        const received=res.probe_id==null?null:String(res.probe_id);
        if(received&&!/^[a-f0-9-]{16,80}$/i.test(received))return {state:'failed'};
        if(subscription.probeId&&received&&subscription.probeId!==received)return {state:'failed'};
        if(received)subscription.probeId=received;
        // A legacy server returning actual arrays after verification is a valid
        // response; its lack of async state is not a guessed success.
        const status=res.state||(res.ffmpeg_ready===false?'unavailable':'ready');
        if(status==='ready'){
          if(!Array.isArray(res.audio_tracks||res.audioTracks)||!Array.isArray(res.subtitle_tracks||res.subtitleTracks))return {state:'failed'};
          succeeded=true;return {...res,state:'ready'};
        }
        if(status==='unavailable'||status==='failed'){succeeded=true;return {...res,state:status};}
        if(!clientId||!['verifying','probing','busy'].includes(status))return {state:'failed'};
        if(status!=='busy'&&!subscription.probeId)return {state:'failed'};
        this._publishProbeState(status,generation);
        await wait(Math.max(250,Math.min(2000,Number(res.retry_after_ms)||500)));
      }
    } finally {
      if(this._probeSubscription===subscription){
        this._probeSubscription=null;
        if(!succeeded&&clientId){
          Promise.resolve().then(()=>this.apiPost(tokenPrefix+'/tracks/cancel',{probe_id:subscription.probeId??null,client_id:clientId},{timeoutMs:5000,retries:0})).catch(()=>{});
        }
      }
    }
  }

  async _probeForStream(tokenPrefix,hls,videoEl,{confirmedRemuxAudioIdx=null}={},generation,signal) {

    const hlsTracks = [];
    if (hls && Array.isArray(hls.audioTracks) && hls.audioTracks.length) {
      hls.audioTracks.forEach((t, idx) => {
        const lang = String(t.lang || t.language || '').trim();
        const name = String(t.name || lang || `音轨 ${idx + 1}`).trim();
        hlsTracks.push({
          id: `hls:${idx}`,
          label: name,
          language: lang,
          codec: t.audioCodec || '',
          kind: 'hls',
          hlsIndex: idx,
          streamIndex: null,
          trackOrder: idx + 1,
          active: hls.audioTrack === idx || (hls.audioTrack < 0 && !!t.default),
        });
      });
    }

    const nativeTracks = [];
    const mediaAudioList = videoEl?.audioTracks;
    if (mediaAudioList && mediaAudioList.length) {
      for (let i = 0; i < mediaAudioList.length; i++) {
        const t = mediaAudioList[i];
        const lang = String(t.language || '').trim();
        const label = String(t.label || lang || `音轨 ${i + 1}`).trim();
        nativeTracks.push({
          id: `native:${i}`,
          label,
          language: lang,
          codec: '',
          kind: 'native',
          nativeIndex: i,
          streamIndex: null,
          trackOrder: i + 1,
          active: Boolean(t.enabled),
        });
      }
    }

    let probedAudio = [];
    let probedSubs = [];
    let probeStatus='unavailable';
    this.tokenPrefix=tokenPrefix;
    if(hlsTracks.length||nativeTracks.length){
      this.audioTracks=hlsTracks.length?hlsTracks:nativeTracks;
      this.activeAudioId=this.audioTracks.find(t=>t.active)?.id??null;
    }
    this._publishProbeState(tokenPrefix?'verifying':'unavailable',generation);
    if (tokenPrefix) {
      try {
        const res=await this._readVerifiedTrackMetadata(tokenPrefix,generation,signal);
        if(generation!==this._probeGeneration||signal.aborted||!res)return null;
        probeStatus=res.state;

        const rawAudio = res?.audio_tracks || res?.audioTracks || [];
        const rawSubs = res?.subtitle_tracks || res?.subtitleTracks || [];

        probedAudio = rawAudio.map((t, idx) => {
          const streamIndex = t.stream_index ?? t.streamIndex ?? t.index ?? idx;
          const lang = String(t.language || t.lang || '').trim();
          const codec = String(t.codec || t.codec_name || '').trim();
          const channels = Number(t.channels || 0);
          const chLabel = channels >= 6 ? `${channels}ch` : channels === 2 ? '2.0' : '';
          const title = String(t.title || t.label || '').trim();
          const label =
            title ||
            [lang ? lang.toUpperCase() : `音轨 ${idx + 1}`, codec ? codec.toUpperCase() : '', chLabel]
              .filter(Boolean)
              .join(' · ');
          return {
            id: `remux:${streamIndex}`,
            label,
            language: lang,
            codec,
            channels,
            kind: 'remux',
            streamIndex,
            trackOrder: t.track_order ?? t.trackOrder ?? idx + 1,
            active: Boolean(t.default || idx === 0),
            tokenPrefix,
          };
        });

        probedSubs = rawSubs.map((t, idx) => {
          const streamIndex = t.stream_index ?? t.streamIndex ?? t.index ?? idx;
          const lang = String(t.language || t.lang || '').trim();
          const codec = String(t.codec || t.codec_name || '').trim();
          const title = String(t.title || t.label || '').trim();
          const label = title || [lang ? lang.toUpperCase() : `内嵌字幕 ${idx + 1}`, codec.toUpperCase()].filter(Boolean).join(' · ');
          return {
            id: `embedded:${streamIndex}`,
            label,
            language: lang,
            codec,
            kind: 'embedded',
            streamIndex,
            trackOrder: t.track_order ?? t.trackOrder ?? idx + 1,
            tokenPrefix,
          };
        });
      } catch {
        if(generation!==this._probeGeneration||signal.aborted)return null;
        probeStatus='failed'; // actual metadata is unavailable, not proof of zero tracks
      }
    }

    if (generation !== this._probeGeneration || signal.aborted) return null;
    this.tokenPrefix = tokenPrefix;
    // Refresh actual selected native/HLS tracks rather than trusting the earlier pending snapshot.
    for(const t of hlsTracks)t.active=Number(hls?.audioTrack)===t.hlsIndex;
    for(const t of nativeTracks)t.active=Boolean(videoEl?.audioTracks?.[t.nativeIndex]?.enabled);
    this.probeState=probeStatus;
    // Prefer HLS multi-audio if present (>1 or no probed), then native audioTracks, then FFmpeg probed tracks.
    if (hlsTracks.length > 1 || (hlsTracks.length === 1 && probedAudio.length <= 1)) {
      this.audioTracks = hlsTracks;
    } else if (probedAudio.length > 0) {
      this.audioTracks = probedAudio;
    } else if (nativeTracks.length > 0) {
      this.audioTracks = nativeTracks;
    } else {
      this.audioTracks = hlsTracks;
    }

    this.subtitleTracks = probedSubs;
    // A new probe invalidates the old command generation. Only an actual loaded remux/transcode
    // route matching the current source may override its original-container default metadata.
    const confirmedRemux = Number.isInteger(confirmedRemuxAudioIdx) ?
      this.audioTracks.find(t => t.kind === 'remux' && Number(t.streamIndex) === confirmedRemuxAudioIdx) : null;
    const currentActive = confirmedRemux || this.audioTracks.find((t) => t.active) || this.audioTracks[0] || null;
    this.activeAudioId = currentActive ? currentActive.id : null;
    this.audioTracks = this.audioTracks.map(t => ({ ...t, active: t.id === this.activeAudioId }));
    this._emitChange();

    return {
      audioTracks: this.audioTracks,
      subtitleTracks: this.subtitleTracks,
      tokenPrefix, probeState:this.probeState,
    };
  }

  selectAudioTrack(trackOrId, options = {}) {
    const generation = this._probeGeneration;
    // Serialize backend-changing commands so newer requests execute last.
    const operation = this._selectionTail.catch(() => {}).then(() => {
      if (generation !== this._probeGeneration) return { ok: false, stale: true };
      return this._selectAudioTrack(trackOrId, options, generation);
    });
    this._selectionTail = operation;
    return operation;
  }

  async _selectAudioTrack(trackOrId, { hls = null, videoEl = null, onNeedRemuxAudioIdx = null, isNativeMpv = false, nativeMpvRemote = null } = {}, generation) {
    const track =
      typeof trackOrId === 'string'
        ? this.audioTracks.find((t) => t.id === trackOrId)
        : trackOrId;
    if (!track) throw new Error('未找到目标音轨');

    const mpvActive = Boolean(isNativeMpv || nativeMpvRemote?.isActive?.());
    if (mpvActive) {
      // FFprobe order is not an mpv track ID. The native menu uses its own real IPC list.
      const aid = track.kind === 'mpv' ? track.nativeId : null;
      if (!Number.isSafeInteger(aid) || aid <= 0 || !nativeMpvRemote?.setAudioTrack)
        return {ok:false,error:'当前原生音轨标识未确认'};
      const res = await nativeMpvRemote.setAudioTrack(aid);
      if (!commandSucceeded(res)) return rejectedCommand(res, '音轨切换未获原生播放器确认');
      if (generation !== this._probeGeneration) return { ok: false, stale: true };
      this._markActive(track.id);
      return { ok: true, mode: 'mpv', track };
    }

    if (track.kind === 'hls' && hls && Array.isArray(hls.audioTracks) && Number.isInteger(track.hlsIndex)) {
      const index = track.hlsIndex;
      if (index < 0 || index >= hls.audioTracks.length) return { ok: false, error: 'HLS 音轨不存在' };
      if (hls.audioTrack !== index && typeof hls.on === 'function' && typeof hls.off === 'function') {
        const event = hls.constructor?.Events?.AUDIO_TRACK_SWITCHED || 'hlsAudioTrackSwitched';
        const matched = await new Promise(resolve => {
          let timer;
          const finish = value => { clearTimeout(timer); hls.off(event, listener); resolve(value); };
          const listener = (_, data) => { if (Number(data?.id) === index) finish(true); };
          hls.on(event, listener);
          timer = setTimeout(() => finish(false), 7000);
          try { hls.audioTrack = index; } catch { finish(false); }
        });
        if (!matched) return { ok: false, error: 'HLS 音轨切换尚未确认' };
      } else {
        hls.audioTrack = index;
        if (hls.audioTrack !== index) return { ok: false, error: 'HLS 音轨切换失败' };
      }
      if (generation !== this._probeGeneration) return { ok: false, stale: true };
      this._markActive(track.id);
      return { ok: true, mode: 'hls', track };
    }

    if (track.kind === 'native' && videoEl?.audioTracks && Number.isInteger(track.nativeIndex)) {
      const list = videoEl.audioTracks;
      for (let i = 0; i < list.length; i++) {
        list[i].enabled = i === track.nativeIndex;
      }
      if (!list[track.nativeIndex]?.enabled) return { ok: false, error: '系统未启用所选音轨' };
      if (generation !== this._probeGeneration) return { ok: false, stale: true };
      this._markActive(track.id);
      return { ok: true, mode: 'native', track };
    }

    if (track.streamIndex != null && typeof onNeedRemuxAudioIdx === 'function') {
      const res = await onNeedRemuxAudioIdx(track.streamIndex, track);
      if (res?.ok === false) return rejectedCommand(res, '转封装音轨切换失败');
      if (generation !== this._probeGeneration) return { ok: false, stale: true };
      if (res?.ok !== true) return { ok: false, pending: true, mode: 'remux', track };
      this._markActive(track.id);
      return { ok: true, mode: 'remux', track };
    }

    throw new Error('当前播放通路不支持直接切换该音轨');
  }

  confirmRemuxAudioTrack(streamIndex, tokenPrefix) {
    const expected = extractMediaTokenPrefix(tokenPrefix);
    if (!expected || expected !== this.tokenPrefix || !Number.isInteger(streamIndex)) return false;
    const matching = this.audioTracks.filter(t => t.kind === 'remux' && Number(t.streamIndex) === streamIndex);
    if (matching.length !== 1) return false;
    this._markActive(matching[0].id);
    return true;
  }

  _markActive(trackId) {
    this.activeAudioId = trackId;
    this.audioTracks = this.audioTracks.map((t) => ({ ...t, active: t.id === trackId }));
    this._emitChange();
  }

  getState() {
    return {
      audioTracks: this.audioTracks,
      subtitleTracks: this.subtitleTracks,
      activeAudioId: this.activeAudioId,
      tokenPrefix: this.tokenPrefix,probeState:this.probeState,
    };
  }

  clear() {
    this._probeGeneration += 1;this._cancelProbe();this.probeState='idle';
    this.audioTracks = [];
    this.subtitleTracks = [];
    this.activeAudioId = null;
    this.tokenPrefix = null;
    this._emitChange();
  }
}

// ==================== 3. Danmaku Fetch & Local XML Import ====================

function parseBilibiliXmlFallback(xmlText) {
  const comments = [];
  const regex = /<d\s+[^>]*p="([^"]+)"[^>]*>([\s\S]*?)<\/d>/gi;
  let match;
  while ((match = regex.exec(xmlText)) !== null) {
    const attrs = match[1].split(',');
    const timeSec = Number(attrs[0]);
    const modeNum = Number(attrs[1] || 1);
    const colorInt = Number(attrs[3] || 0xffffff);
    const text = match[2]
      .replace(/&lt;/g, '<')
      .replace(/&gt;/g, '>')
      .replace(/&amp;/g, '&')
      .replace(/&quot;/g, '"')
      .replace(/&#39;/g, "'")
      .trim();
    if (!text || !Number.isFinite(timeSec)) continue;
    const kind = modeNum === 5 ? 'top' : modeNum === 4 ? 'bottom' : 'scroll';
    const hex = Number.isFinite(colorInt)
      ? `#${(Math.max(0, Math.min(0xffffff, Math.floor(colorInt)))).toString(16).padStart(6, '0')}`
      : '#F5F7FA';
    comments.push({ time_sec: Math.max(0, timeSec), text, color: hex, kind });
  }
  comments.sort((a, b) => a.time_sec - b.time_sec);
  return comments;
}

export async function fetchEpisodeDanmaku({ title = '', episodeNum = '', kind = '', apiGet = defaultApiGet } = {}) {
  const params = new URLSearchParams();
  if (title) params.set('title', String(title));
  if (episodeNum !== '' && episodeNum !== null && episodeNum !== undefined) {
    params.set('ep', String(episodeNum));
  }
  if (kind) params.set('kind', String(kind));

  try {
    const res = await apiGet(`/api/danmaku?${params.toString()}`);
    const rawList = res?.comments || res?.items || res?.danmaku || [];
    const comments = Array.isArray(rawList) ? rawList.map(normalizeDanmakuComment).filter(Boolean) : [];
    const source = String(res?.source || (comments.length ? 'remote' : 'none'));
    const isReal = Boolean(
      res?.is_real ??
      res?.isReal ??
      (comments.length > 0 && source !== 'synthetic' && source !== 'mock' && source !== 'none')
    );
    return { source, isReal, comments };
  } catch (err) {
    return { source: 'none', isReal: false, comments: [], error: String(err?.message || err) };
  }
}

export async function importDanmakuXmlFile(file, apiPost = defaultApiPost) {
  if (!file) throw new Error('未选择弹幕 XML 文件');
  const content = await file.text();
  let comments = [];

  try {
    const res = await apiPost('/api/danmaku/parse-xml', {
      xml: content,
      content,
      filename: file.name || '',
    });
    const rawList = res?.comments || res?.items || res?.danmaku || [];
    if (Array.isArray(rawList) && rawList.length) {
      comments = rawList.map(normalizeDanmakuComment).filter(Boolean);
    }
  } catch {
    // Fallback to built-in Bilibili XML parser so local import remains resilient.
  }

  if (!comments.length) {
    comments = parseBilibiliXmlFallback(content);
  }

  return {
    source: 'local_xml',
    isReal: true,
    comments,
  };
}

// ==================== 4. NativeMpvRemoteController ====================

const normalizeNativeAspectMode = mode => ['contain', 'cover', 'fill'].includes(mode) ? mode : null;
const normalizeNativeBrightnessOffset = value =>
  typeof value==='number'&&Number.isInteger(value)&&value>=-50&&value<=30 ? value : null;

export class NativeMpvRemoteController {
  constructor(opts = {}) {
    this._explicitBarEl = opts.barEl || null;
    this.apiGet = opts.apiGet || defaultApiGet;
    this.apiPost = opts.apiPost || defaultApiPost;
    this.onSyncProgress = typeof opts.onSyncProgress === 'function' ? opts.onSyncProgress : null;
    this.onStopped = typeof opts.onStopped === 'function' ? opts.onStopped : null;
    this.onStateChange = typeof opts.onStateChange === 'function' ? opts.onStateChange : null;
    this.onEof = typeof opts.onEof === 'function' ? opts.onEof : null;
    this.pollIntervalMs = Math.max(1000, Number(opts.pollIntervalMs) || 2500);
    this.embeddedPollIntervalMs = Math.max(160, Number(opts.embeddedPollIntervalMs) || 260);
    this.syncIntervalMs = Math.max(3000, Number(opts.syncIntervalMs) || 10000);

    this.active = false;
    this.running = false;
    this.embedded = false;
    this.session = null;
    this.title = '';
    this.timePos = 0;
    this.duration = 0;
    this.paused = false;
    this.speed = 1.0;
    this.volume = 100;
    this.muted = false;
    this.eof = false;
    this.videoW = 0;
    this.videoH = 0;
    this.outW = 0;
    this.outH = 0;
    this.fps = 0;
    this.hwdecCurrent = '';
    this.decoderObservation = null;
    this.activeVf = [];
    this.activeShaders = [];
    this.tracks = [];
    this.activeAid = null;
    this.activeSid = null;
    this.runtime = null;
    this._runtimeGeneration = 0;
    this._timePosConfirmed = false;
    this._lastConfirmedPos = null;
    this._lastRawTimePos = null;
    this._lastRawSampleAt = 0;
    this._clockAdvancing = false;
    this._playbackEvidence = false;
    this._playedEvidenceSeen = false;
    this.coreIdle = null;
    this.pausedForCache = null;
    this.voConfigured = null;
    this.requestedAspectMode = 'contain';
    this.effectiveAspectMode = null;
    this.aspectPending = false;
    this.aspectError = null;
    this._lastConfirmedAspectMode = null;
    this._aspectInitialRequest = 'contain';
    this._aspectSerial = 0;
    this._aspectEvidenceEpoch = 0;
    this._aspectQueue = Promise.resolve();
    this.requestedNativeBrightnessOffset=0;
    this.effectiveNativeBrightnessOffset=null;
    this.nativeBrightnessSupported=false;
    this.nativeBrightnessPending=false;
    this.nativeBrightnessError=null;
    this._nativeBrightnessSerial=0;
    this._nativeBrightnessEpoch=0;
    this._nativeBrightnessQueue=Promise.resolve();
    this._hotUpdateQueue = Promise.resolve();
    this._hotUpdateSerial = 0;
    this._hotUpdatePending = false;
    this.renderReconfigPending = false;

    this._pollTimer = null;
    this._polling = false;
    this._lastProgressSyncAt = 0;
    this._lastSyncPerfMs = 0;
    this._eofFired = false;
    this._barWired = false;
    this._lastTracksSig = '';
  }

  _getBarEl() {
    if (this._explicitBarEl && this._explicitBarEl.isConnected !== false) {
      return this._explicitBarEl;
    }
    return typeof document !== 'undefined' ? document.getElementById('nativeMpvControlBar') : null;
  }

  isActive() {
    return this.active && this.running;
  }

  isEmbedded() {
    return this.active && this.running && this.embedded;
  }

  // A launch/seek request, decoder metadata or interpolated UI time is not a first
  // frame. This is conservative *playback-advancing evidence*, not proof of a
  // presented frame: it requires current IPC outputs plus two actual progressing samples.
  hasPlaybackEvidence() {
    return this.isActive() && this._playbackEvidence;
  }

  _clearNativeEvidence({ resetSession = false } = {}) {
    this.decoderObservation=null;this.hwdecCurrent='';
    this._r73LiveReceipt = null;
    this._lastRawTimePos = null;
    this._lastRawSampleAt = 0;
    this._lastSyncPerfMs = 0;
    this._timePosConfirmed = false;
    this._clockAdvancing = false;
    this._playbackEvidence = false;
    this.coreIdle = null;
    this.pausedForCache = null;
    this.voConfigured = null;
    this.videoW = 0; this.videoH = 0; this.outW = 0; this.outH = 0; this.fps = 0;
    if (resetSession) {
      this._playedEvidenceSeen = false;
      this._lastConfirmedPos = null;
    }
  }

  _resetAspectSession(request = 'contain') {
    this._aspectSerial += 1;
    this._aspectEvidenceEpoch += 1;
    this._aspectQueue = Promise.resolve();
    this.requestedAspectMode = normalizeNativeAspectMode(request) || 'contain';
    this._aspectInitialRequest = this.requestedAspectMode;
    this.effectiveAspectMode = null;
    this._lastConfirmedAspectMode = null;
    this.aspectPending = false;
    this.aspectError = null;
  }

  _observeAspectMode(mode) {
    this.effectiveAspectMode = normalizeNativeAspectMode(mode);
    if (this.effectiveAspectMode) this._lastConfirmedAspectMode = this.effectiveAspectMode;
  }

  _aspectState() {
    return {
      requestedAspectMode: this.requestedAspectMode,
      effectiveAspectMode: this.effectiveAspectMode,
      aspectPending: this.aspectPending,
      aspectError: this.aspectError,
    };
  }

  _resetNativeBrightnessSession() {
    this._nativeBrightnessSerial+=1;
    this._nativeBrightnessEpoch+=1;
    this._nativeBrightnessQueue=Promise.resolve();
    this.requestedNativeBrightnessOffset=0;
    this.effectiveNativeBrightnessOffset=null;
    this.nativeBrightnessSupported=false;
    this.nativeBrightnessPending=false;
    this.nativeBrightnessError=null;
  }

  _observeNativeBrightness(data) {
    const observed=normalizeNativeBrightnessOffset(data?.effective_native_brightness_offset);
    this.nativeBrightnessSupported=data?.native_brightness_supported===true && observed!=null;
    this.effectiveNativeBrightnessOffset=this.nativeBrightnessSupported?observed:null;
    if(!this.nativeBrightnessPending){
      this.requestedNativeBrightnessOffset=this.nativeBrightnessSupported?
        (normalizeNativeBrightnessOffset(data?.requested_native_brightness_offset)??observed):0;
    }
  }

  _nativeBrightnessState() {
    return {requestedNativeBrightnessOffset:this.requestedNativeBrightnessOffset,
      effectiveNativeBrightnessOffset:this.effectiveNativeBrightnessOffset,nativeBrightnessSupported:this.nativeBrightnessSupported,
      nativeBrightnessPending:this.nativeBrightnessPending,nativeBrightnessError:this.nativeBrightnessError};
  }

  getDisplayTime() {
    if (!this.isActive() || this.paused || !this._timePosConfirmed || !this._clockAdvancing ||
        this.coreIdle === true || this.pausedForCache === true || !this._lastSyncPerfMs) return this.timePos;
    // Smooth the HUD only between healthy real IPC samples. Do not keep inventing
    // progress if the IPC request stalls; resume/progress persistence uses confirmed time.
    const interval = this.embedded ? this.embeddedPollIntervalMs : this.pollIntervalMs;
    const elapsedSec = Math.min(Math.max(0, (performance.now() - this._lastSyncPerfMs) / 1000),
      Math.max(0.25, Math.min(2, interval * 2 / 1000)));
    const est = this.timePos + elapsedSec * (this.speed || 1);
    return this.duration > 0 ? Math.min(this.duration, est) : est;
  }

  start({
    title = '',
    initialTimePos = 0,
    duration = 0,
    embedded = false,
    session = null,
    speed = 1.0,
    volume = 100,
    muted = false,
    aspectMode = null,
  } = {}) {
    this._runtimeGeneration += 1;
    this._hotUpdateSerial += 1;
    this._hotUpdatePending = false;
    this.renderReconfigPending = false;
    this._hotUpdateQueue = Promise.resolve();
    this._resetAspectSession(aspectMode || session?.requested_aspect_mode);
    this._resetNativeBrightnessSession();
    this._clearNativeEvidence({ resetSession: true });
    this.runtime = null;
    this.hwdecCurrent = '';
    this.decoderObservation = null;
    this.activeVf = [];
    this.activeShaders = [];
    this.tracks = [];
    this.activeAid = null;
    this.activeSid = null;
    this.active = true;
    this.running = true;
    this.embedded = Boolean(embedded);
    this.session = session || null;
    if (title) this.title = title;
    if (Number.isFinite(Number(initialTimePos))) this.timePos = Math.max(0, Number(initialTimePos));
    if (Number.isFinite(Number(duration))) this.duration = Math.max(0, Number(duration));
    this.paused = false;
    this.speed = Number.isFinite(Number(speed)) ? Number(speed) : 1.0;
    this.volume = Number.isFinite(Number(volume)) ? Number(volume) : 100;
    this.muted = Boolean(muted);
    this.eof = false;
    this._eofFired = false;
    this._lastProgressSyncAt = Date.now();
    // Do not extrapolate from a launch request or a prior episode's dimensions.
    this._lastSyncPerfMs = 0;

    const bar = this._getBarEl();
    if (bar) {
      if (this.embedded) {
        bar.classList.add('hidden');
      } else {
        this._ensureBarUi(bar);
        bar.classList.remove('hidden');
        this._updateBarUi(bar);
      }
    }

    this._openSseStream();
    this._schedulePoll(this.embedded ? 180 : 200);
    this._emitState();
  }

  _closeSseStream() {
    if (this._sse) {
      try { this._sse.close(); } catch {}
      this._sse = null;
    }
    this._sseConnected = false;
  }

  _openSseStream() {
    this._closeSseStream();
    if (!this.embedded || this.apiGet !== defaultApiGet || typeof EventSource !== 'function') return;
    try {
      const es = new EventSource('/api/native-player/events');
      this._sse = es;
      es.addEventListener('open', () => {
        if (this._sse !== es || !this.active) return;
        this._sseConnected = true;
      });
      es.addEventListener('live', (evt) => {
        if (this._sse !== es || !this.active || !evt?.data) return;
        this._sseConnected = true;
        try {
          const parsed = JSON.parse(evt.data);
          this._applyLiveResponse(parsed);
        } catch {}
      });
      es.addEventListener('error', () => {
        if (this._sse !== es) return;
        this._closeSseStream();
        if (this.active) this._schedulePoll(this.embeddedPollIntervalMs);
      });
    } catch {
      this._closeSseStream();
    }
  }

  stop() {
    this._runtimeGeneration += 1;
    this._hotUpdateSerial += 1;
    this._hotUpdatePending = false;
    this.renderReconfigPending = false;
    this._hotUpdateQueue = Promise.resolve();
    this._resetAspectSession();
    this._resetNativeBrightnessSession();
    this._clearNativeEvidence({ resetSession: true });
    this.runtime = null;
    this.hwdecCurrent = '';
    this.decoderObservation = null;
    this.activeVf = [];
    this.activeShaders = [];
    this.tracks = [];
    this.activeAid = null;
    this.activeSid = null;
    this.active = false;
    this.running = false;
    this.embedded = false;
    this.session = null;
    this.eof = false;
    this._eofFired = false;
    this._closeSseStream();
    if (this._pollTimer) {
      clearTimeout(this._pollTimer);
      this._pollTimer = null;
    }
    const bar = this._getBarEl();
    if (bar) bar.classList.add('hidden');
    this._emitState();
  }

  async sendCommand(command) {
    const generation = this._runtimeGeneration;
    const expected = this.session?.session_id;
    if (!this.isActive() || !this.embedded || typeof expected !== 'string' || !expected) return {ok:false,error:'native_session_missing'};
    let res;
    try { res = await this.apiPost('/api/native-player/command', { command, expected_session_id: expected }, {retries:0}); }
    catch (error) { res = { ok: false, error: String(error?.message || error) }; }
    if (generation !== this._runtimeGeneration || this.session?.session_id !== expected) return { ok: false, stale: true };
    if (res?.ok && res.result?.session_id !== expected) res = {ok:false,error:'native_session_unconfirmed'};
    if (!commandSucceeded(res)) {
      this.runtime = null;
      this._clearNativeEvidence();
      this._aspectEvidenceEpoch += 1;
      this._observeAspectMode(null);
      this._nativeBrightnessEpoch += 1;
      this._observeNativeBrightness(null);
      this._emitState();
    }
    return res;
  }

  async togglePause() {
    const nowTime = this.getDisplayTime();
    const prevPaused = this.paused;
    const paused = !prevPaused;
    // Optimistically update pause icon immediately & guard against stale in-flight polls for 900ms.
    this.paused = paused;
    this._pauseIntentUntil = (typeof performance !== 'undefined' ? performance.now() : Date.now()) + 900;
    const bar = this._getBarEl();
    if (bar && !this.embedded) this._updateBarUi(bar);
    this._emitState();
    const res = await this.sendCommand(['set_property', 'pause', paused]);
    if (commandSucceeded(res)) {
      this.timePos = nowTime;
      this._clearNativeEvidence();
      this.paused = paused;
    } else {
      this.paused = prevPaused;
      this._pauseIntentUntil = 0;
    }
    if (bar && !this.embedded) this._updateBarUi(bar);
    this._emitState();
    this._schedulePoll(this.embedded ? 160 : 300);
    return res;
  }

  async seekRelative(deltaSec) {
    const delta = Number(deltaSec) || 0;
    const next = Math.max(0, this.getDisplayTime() + delta);
    const res = await this.sendCommand(['seek', delta, 'relative']);
    if (commandSucceeded(res)) {
      this.timePos = this.duration > 0 ? Math.min(this.duration, next) : next;
      this._clearNativeEvidence();
      this._eofFired = false;
      const bar = this._getBarEl();
      if (bar && !this.embedded) this._updateBarUi(bar);
    }
    this._schedulePoll(this.embedded ? 160 : 300);
    return res;
  }

  async seekAbsolute(sec) {
    const target = Math.max(0, Number(sec) || 0);
    const next = this.duration > 0 ? Math.min(this.duration, target) : target;
    const res = await this.sendCommand(['seek', next, 'absolute']);
    if (commandSucceeded(res)) {
      this.timePos = next;
      this._clearNativeEvidence();
      this._eofFired = false;
    }
    this._schedulePoll(this.embedded ? 160 : 300);
    return res;
  }

  async setSpeed(rate) {
    const clamped = Math.max(0.25, Math.min(4.0, Number(rate) || 1.0));
    const position = this.getDisplayTime();
    const res = await this.sendCommand(['set_property', 'speed', clamped]);
    if (commandSucceeded(res)) {
      this.timePos = position;
      this._clearNativeEvidence();
      this.speed = clamped;
    }
    this._emitState();
    return res;
  }

  async setVolume(vol0to100) {
    const clamped = Math.max(0, Math.min(100, Math.round(Number(vol0to100) || 0)));
    const res = await this.sendCommand(['set_property', 'volume', clamped]);
    if (commandSucceeded(res)) this.volume = clamped;
    return res;
  }

  async setMuted(muted) {
    const next = Boolean(muted);
    const res = await this.sendCommand(['set_property', 'mute', next]);
    if (commandSucceeded(res)) this.muted = next;
    return res;
  }

  hotUpdate(payload) {
    const generation = this._runtimeGeneration;
    const expected = this.session?.session_id;
    if (!this.isActive() || !expected) return Promise.resolve({ok:false,error:'native_session_missing'});
    const serial = ++this._hotUpdateSerial;
    const body = { ...(payload || {}), expected_session_id: expected };
    const valid = () => this.isActive() && generation === this._runtimeGeneration && this.session?.session_id === expected;
    this._hotUpdatePending = true;
    this._emitState();
    // Only the latest queued intent is sent after an in-flight bounded GPU update.
    // Keep the last genuinely observed frame/clock; pending is not a stop or ACK.
    const run = async () => {
      if (!valid() || serial !== this._hotUpdateSerial) return {ok:false,stale:true};
      let res;
      try { res = await this.apiPost('/api/native-player/hot-update', body, {timeoutMs:22000,retries:0}); }
      catch { res = {ok:false,error:'当前原生画质请求未确认或超时'}; }
      if (!valid()) return {ok:false,stale:true};
      if (res?.recover_to_web === true && res.failed_session_id === expected && res.running === false) {
        // Terminal response from the exact owned child. Snapshot only the last
        // confirmed position; do not reuse numeric native track IDs on a new engine.
        const recovery_snapshot={confirmedTimePos:this._lastConfirmedPos, timePosConfirmed:this._timePosConfirmed,
          duration:this.duration, paused:this.paused, session_id:expected, activeAid:this.activeAid, activeSid:this.activeSid};
        this.stop(); // invalidates even a newer queued GPU intent for the dead child
        return {...res,recovery_snapshot};
      }
      if (res?.recover_to_web) res={ok:false,error:'native_recovery_session_unconfirmed'};
      if (res?.ok && res?.session?.session_id !== expected) res = {ok:false,error:'native_session_unconfirmed'};
      if (res?.ok) this.session = res.session;
      if (serial !== this._hotUpdateSerial) return {ok:false,stale:true};
      this._hotUpdatePending = false;
      this.renderReconfigPending = false;
      this._emitState();
      this._schedulePoll(160);
      return res;
    };
    const pending = this._hotUpdateQueue.then(run,run);
    this._hotUpdateQueue = pending.then(()=>{},()=>{});
    return pending;
  }

  // A setting request is not proof that the native renderer applied it. Serialize
  // ratio updates, invalidate pre-update live samples, and only acknowledge a real
  // IPC readback matching the requested mode. Other native settings are untouched.
  setAspectMode(mode) {
    const value = normalizeNativeAspectMode(mode);
    if (!value) return Promise.resolve({ ok: false, error: 'invalid_aspect_mode', ...this._aspectState() });
    if (!this.isActive()) return Promise.resolve({ ok: false, error: 'native_not_active', ...this._aspectState() });
    const generation = this._runtimeGeneration;
    const serial = ++this._aspectSerial;
    this.requestedAspectMode = value;
    this.aspectPending = true;
    this.aspectError = null;
    this._aspectEvidenceEpoch += 1;
    this._emitState();
    const stale = () => ({ ok: false, stale: true, ...this._aspectState() });
    const operation = async () => {
      // A superseded queued intent must not issue its own write.
      if (!this.isActive() || generation !== this._runtimeGeneration || serial !== this._aspectSerial) return stale();
      this._aspectEvidenceEpoch += 1;
      let res;
      const expected = this.session?.session_id;
      try {
        const payload = { aspect_mode: value };
        if (!expected) throw new Error('native_session_missing');
        payload.expected_session_id = expected;
        res = await this.apiPost('/api/native-player/hot-update', payload, { timeoutMs: 10000, retries: 0 });
      } catch {
        res = null;
      }
      if (!this.isActive() || generation !== this._runtimeGeneration) return stale();
      this._aspectEvidenceEpoch += 1;
      const matchingSession = Boolean(expected && this.session?.session_id === expected && res?.session?.session_id === expected);
      if (res?.session && matchingSession) this.session = res.session;
      // Only the live IPC-derived effective field is evidence. The requested field,
      // mismatched session or even a general ok response are insufficient.
      const actual = matchingSession ? normalizeNativeAspectMode(res?.session?.effective_aspect_mode) : null;
      this._observeAspectMode(actual);
      const acknowledged = res?.ok === true && res?.running !== false && res?.needs_relaunch !== true &&
        actual === value;
      if (serial !== this._aspectSerial) {
        this._emitState();
        return stale();
      }
      this.aspectPending = false;
      if (acknowledged) {
        this.requestedAspectMode = value;
        this.aspectError = null;
      } else {
        // Roll back the displayed requested selection without claiming an unobserved
        // native state; an unknown result remains unknown until the next live poll.
        this.requestedAspectMode = actual || this._lastConfirmedAspectMode || this._aspectInitialRequest;
        this.aspectError = res?.needs_relaunch === true ? 'native_aspect_relaunch_required' :
          res ? 'native_aspect_not_confirmed' : 'native_aspect_request_failed';
      }
      this._emitState();
      this._schedulePoll(this.embedded ? 160 : 300);
      return { ok: acknowledged, ...this._aspectState(), ...(acknowledged ? {} : { error: this.aspectError }) };
    };
    const next = this._aspectQueue.then(operation, operation);
    this._aspectQueue = next.then(() => {}, () => {});
    return next;
  }

  // Native mpv EQ offset is not the CSS percentage multiplier or system brightness.
  // Backend confirms supported current VO/transfer and effective IPC readback.
  setNativeBrightnessOffset(offset) {
    const value=normalizeNativeBrightnessOffset(offset);
    const answer=(error)=>({ok:false,error,...this._nativeBrightnessState()});
    if(value==null)return Promise.resolve(answer('invalid_native_brightness_offset'));
    if(!this.isActive()||!this.nativeBrightnessSupported||this.effectiveNativeBrightnessOffset==null||
      typeof this.session?.session_id!=='string'||!this.session.session_id)return Promise.resolve(answer('native_brightness_unavailable'));
    if(this.nativeBrightnessPending&&this.requestedNativeBrightnessOffset===value)
      return Promise.resolve({ok:false,pending:true,...this._nativeBrightnessState()});
    if(!this.nativeBrightnessPending&&this.effectiveNativeBrightnessOffset===value)
      return Promise.resolve({ok:true,...this._nativeBrightnessState()});
    const generation=this._runtimeGeneration;
    const serial=++this._nativeBrightnessSerial;
    this.requestedNativeBrightnessOffset=value;
    this.nativeBrightnessPending=true;
    this.nativeBrightnessError=null;
    this._nativeBrightnessEpoch+=1;
    this._emitState();
    const stale=()=>({ok:false,stale:true,...this._nativeBrightnessState()});
    const operation=async()=>{
      if(!this.isActive()||generation!==this._runtimeGeneration||serial!==this._nativeBrightnessSerial)return stale();
      const expected=this.session?.session_id;
      if(!this.nativeBrightnessSupported||!expected){
        this.nativeBrightnessPending=false;
        this.requestedNativeBrightnessOffset=this.effectiveNativeBrightnessOffset??0;
        this.nativeBrightnessError='native_brightness_unavailable';
        this._emitState();return answer(this.nativeBrightnessError);
      }
      this._nativeBrightnessEpoch+=1;
      let res;
      try{
        res=await this.apiPost('/api/native-player/hot-update',{
          native_brightness_offset:value,expected_session_id:expected
        },{timeoutMs:10000,retries:0});
      }catch{res=null;}
      if(!this.isActive()||generation!==this._runtimeGeneration)return stale();
      this._nativeBrightnessEpoch+=1;
      const matching=res?.session?.session_id===expected&&this.session?.session_id===expected;
      this._observeNativeBrightness(matching?res.session:null);
      const confirmed=res?.ok===true&&res?.running!==false&&res?.needs_relaunch!==true&&matching&&
        this.nativeBrightnessSupported&&this.effectiveNativeBrightnessOffset===value;
      if(serial!==this._nativeBrightnessSerial){this._emitState();return stale();}
      this.nativeBrightnessPending=false;
      this.requestedNativeBrightnessOffset=confirmed?value:(this.effectiveNativeBrightnessOffset??0);
      this.nativeBrightnessError=confirmed?null:'native_brightness_not_confirmed';
      this._emitState();this._schedulePoll(this.embedded?160:300);
      return {ok:confirmed,...this._nativeBrightnessState(),...(confirmed?{}:{error:this.nativeBrightnessError})};
    };
    const next=this._nativeBrightnessQueue.then(operation,operation);
    this._nativeBrightnessQueue=next.then(()=>{},()=>{});
    return next;
  }

  async setAudioTrack(id) {
    const val = id === 'no' ? 'no' : Number(id) || id;
    const res = await this.sendCommand(['set_property', 'aid', val]);
    if (commandSucceeded(res) && res.result?.confirmed_track != null) { this.activeAid = res.result.confirmed_track; this._emitState(); }
    else if (commandSucceeded(res)) return {ok:false,error:'native_track_unconfirmed'};
    this._schedulePoll(400);
    return res;
  }

  async setSubtitleTrack(id) {
    const val = id === 'no' || id === 'off' ? 'no' : Number(id) || id;
    const res = await this.sendCommand(['set_property', 'sid', val]);
    if (commandSucceeded(res) && res.result?.confirmed_track != null) { this.activeSid = res.result.confirmed_track; this._emitState(); }
    else if (commandSucceeded(res)) return {ok:false,error:'native_track_unconfirmed'};
    this._schedulePoll(400);
    return res;
  }

  async addSubtitleUrl(url, title = 'Whisper AI 字幕') {
    if (!url) return { ok: false };
    let absUrl = url;
    try {
      absUrl = new URL(url, window.location.href).href;
    } catch {}
    const res = await this.sendCommand(['sub-add', absUrl, 'select', title]);
    if (commandSucceeded(res) && res.result?.confirmed_track != null) { this.activeSid = res.result.confirmed_track; this._emitState(); }
    this._schedulePoll(450);
    return res;
  }

  async stopNativePlayer() {
    const snapshot = {
      timePos: this._lastConfirmedPos ?? this.timePos,
      duration: this.duration,
      title: this.title,
      reason: 'user_stop',
      timePosConfirmed: this._lastConfirmedPos != null,
      confirmedPlayback: this._playedEvidenceSeen,
    };
    if (snapshot.confirmedPlayback && snapshot.timePosConfirmed && this.onSyncProgress) {
      try {
        this.onSyncProgress(snapshot.timePos, snapshot.duration);
      } catch {
        // non-fatal
      }
    }
    const expected = this.session?.session_id;
    this.stop();
    const stoppedGeneration = this._runtimeGeneration;
    try {
      if (expected) await this.apiPost('/api/native-player/stop', {expected_session_id:expected}, {retries:0});
    } catch {
      // non-fatal if mpv already closed
    }
    if (stoppedGeneration === this._runtimeGeneration && this.onStopped) {
      try {
        this.onStopped(snapshot);
      } catch {
        // non-fatal
      }
    }
    return snapshot;
  }

  _schedulePoll(delayMs = null) {
    if (!this.active) return;
    const baseMs = this.embedded
      ? (this._sseConnected ? this.pollIntervalMs : this.embeddedPollIntervalMs)
      : this.pollIntervalMs;
    const ms = delayMs != null ? delayMs : baseMs;
    if (this._pollTimer) clearTimeout(this._pollTimer);
    this._pollTimer = setTimeout(() => {
      this._pollOnce();
    }, ms);
  }

  async _pollOnce() {
    if (!this.active || this._polling) return;
    this._polling = true;
    const generation = this._runtimeGeneration;
    const aspectEpoch = this._aspectEvidenceEpoch;
    const brightnessEpoch=this._nativeBrightnessEpoch;
    const expectedBrightnessSession=this.session?.session_id;
    const expectedR73Host=this.session?.wid;
    try {
      const res = await this.apiGet('/api/native-player/live', { timeoutMs: 2500, retries: 0 });
      this._applyLiveResponse(res, {
        generation,
        aspectEpoch,
        brightnessEpoch,
        expectedBrightnessSession,
        expectedR73Host,
      });
    } catch {
      if (generation === this._runtimeGeneration) {
        this.runtime = null;
        this._clearNativeEvidence();
        if (aspectEpoch === this._aspectEvidenceEpoch) this._observeAspectMode(null);
        if (brightnessEpoch === this._nativeBrightnessEpoch) this._observeNativeBrightness(null);
        this._emitState();
      }
    } finally {
      this._polling = false;
      if (this.active) this._schedulePoll();
    }
  }

  _applyLiveResponse(
    res,
    {
      generation = this._runtimeGeneration,
      aspectEpoch = this._aspectEvidenceEpoch,
      brightnessEpoch = this._nativeBrightnessEpoch,
      expectedBrightnessSession = this.session?.session_id,
      expectedR73Host = this.session?.wid,
    } = {},
  ) {
    if (!this.active || generation !== this._runtimeGeneration) return;
    if (res?.ok === false) {
      this.runtime = null;
      this._clearNativeEvidence();
      if (aspectEpoch === this._aspectEvidenceEpoch) this._observeAspectMode(null);
      if (brightnessEpoch === this._nativeBrightnessEpoch) this._observeNativeBrightness(null);
      this._emitState();
      return;
    }

    const data = res?.live || res?.status || res || {};
    if (data.busy === true || data.render_reconfig_pending === true) {
      this.decoderObservation = null;
      this.hwdecCurrent = '';
      if (data.render_reconfig_pending === true && data.session?.session_id === this.session?.session_id) {
        this.renderReconfigPending = true;
        this._emitState();
      }
      return;
    }
    this.renderReconfigPending = false;
      if (data.running === true && (!this.session?.session_id || data.session?.session_id !== this.session.session_id)) {
        // Never adopt a replacement session or its clock/track evidence.
        this.runtime = null;
        this._clearNativeEvidence();
        this.tracks = []; this.activeAid = null; this.activeSid = null;
        this._resetNativeBrightnessSession();
        this._emitState();
        return;
      }
      this.runtime = data.runtime && typeof data.runtime === 'object' ? { ...data.runtime } : null;
      const running = Boolean(data.running ?? res?.running);

      if (!running) {
        // The bounded hot-update may have quarantined the current child; wait
        // for its exact typed terminal receipt before triggering normal stop.
        if (this._hotUpdatePending) return;
        const stoppedAt = typeof data.time_pos === 'number' && Number.isFinite(data.time_pos) && data.time_pos >= 0
          ? data.time_pos : this._lastConfirmedPos;
        const duration = typeof data.duration === 'number' && Number.isFinite(data.duration) && data.duration > 0
          ? data.duration : this.duration;
        const snapshot = {
          timePos: stoppedAt ?? this.timePos,
          duration,
          title: String(data.title || this.title || ''),
          reason: 'exited',
          timePosConfirmed: stoppedAt != null,
          confirmedPlayback: this._playedEvidenceSeen,
        };
        if (snapshot.confirmedPlayback && snapshot.timePosConfirmed && this.onSyncProgress) {
          try {
            this.onSyncProgress(snapshot.timePos, snapshot.duration);
          } catch {
            // non-fatal
          }
        }
        this.stop();
        if (this.onStopped) {
          try {
            this.onStopped(snapshot);
          } catch {
            // non-fatal
          }
        }
        return;
      }

      this.running = true;
      if (data.session && aspectEpoch === this._aspectEvidenceEpoch) this.session = data.session;
      if (aspectEpoch === this._aspectEvidenceEpoch) this._observeAspectMode(data.aspect_mode);
      if(brightnessEpoch===this._nativeBrightnessEpoch){
        const matching=Boolean(expectedBrightnessSession&&data.session?.session_id===expectedBrightnessSession&&this.session?.session_id===expectedBrightnessSession);
        this._observeNativeBrightness(matching?data:null);
      }
      if (data.title) this.title = String(data.title);
      const nowSample = typeof performance !== 'undefined' ? performance.now() : Date.now();
      const positive = value => typeof value === 'number' && Number.isFinite(value) && value > 0 ? value : 0;
      const observed = typeof data.time_pos === 'number' && Number.isFinite(data.time_pos) && data.time_pos >= 0
        ? data.time_pos : null;
      if (positive(data.duration)) this.duration = data.duration;
      const pauseGuardActive = nowSample < (this._pauseIntentUntil || 0);
      if (!pauseGuardActive) {
        if (typeof data.pause === 'boolean') this.paused = data.pause;
        else if (typeof data.paused === 'boolean') this.paused = data.paused;
      }
      this.coreIdle = typeof data.core_idle === 'boolean' ? data.core_idle : null;
      this.pausedForCache = typeof data.paused_for_cache === 'boolean' ? data.paused_for_cache : null;
      this.voConfigured = typeof data.vo_configured === 'boolean' ? data.vo_configured : null;
      if (positive(data.speed)) this.speed = data.speed;
      if (data.volume != null && Number.isFinite(Number(data.volume))) this.volume = Number(data.volume);
      if (typeof data.muted === 'boolean') this.muted = data.muted;
      // Never retain a prior session's dimensions, or assume unknown values from IPC.
      this.videoW = positive(data.video_w);
      this.videoH = positive(data.video_h);
      this.outW = positive(data.video_out_w ?? data.runtime?.video_out_w);
      this.outH = positive(data.video_out_h ?? data.runtime?.video_out_h);
      this.fps = Math.round(positive(data.fps));
      // Bind observed SPAN to this specific live poll, decoder dimensions and native host.
      // A launch receipt or a prior session's filter name is not output evidence.
      const liveSession=data.session, rt=this.runtime;
      this._r73LiveReceipt = this.embedded && liveSession?.embedded===true &&
        this.voConfigured===true && liveSession.session_id===this.session?.session_id &&
        Number.isSafeInteger(liveSession.wid)&&liveSession.wid>0&&liveSession.wid===expectedR73Host&&liveSession.session_id===expectedBrightnessSession&&
        liveSession.super_res==='span_onnx'&&rt?.confirmed===true&&
        rt.observed_super_res==='span_onnx'&&rt.r73_spatial_source_verified===true&&
        Number.isInteger(this.videoW)&&this.videoW>0&&Number.isInteger(this.videoH)&&this.videoH>0&&
        Math.max(this.videoW,this.videoH)<=1920&&Math.min(this.videoW,this.videoH)<=1080&&
        this.outW===2*this.videoW&&this.outH===2*this.videoH&&
        rt.video_out_w===this.outW&&rt.video_out_h===this.outH?
        {generation,sessionId:liveSession.session_id,wid:liveSession.wid}:null;
      let advancing = false;
      if (observed != null) {
        const elapsed = Math.max(0, (nowSample - this._lastRawSampleAt) / 1000);
        const delta = this._lastRawTimePos == null ? 0 : observed - this._lastRawTimePos;
        // A large time discontinuity (seek, resume or stale result) is not clock advance.
        advancing = this._lastRawTimePos != null && delta > 0.02 &&
          delta <= Math.max(2, elapsed * (this.speed || 1) * 3 + 0.25);
        this._lastRawTimePos = observed;
        this._lastRawSampleAt = nowSample;
        this.timePos = observed;
        this._lastConfirmedPos = observed;
        this._timePosConfirmed = true;
        this._lastSyncPerfMs = nowSample;
      } else {
        this._lastRawTimePos = null;
        this._lastRawSampleAt = 0;
        this._timePosConfirmed = false;
        this._lastSyncPerfMs = 0;
      }
      const notBuffering = !this.paused && this.coreIdle !== true && this.pausedForCache !== true;
      const videoOut = this.outW > 0 && this.outH > 0 ||
        this.voConfigured === true && this.videoW > 0 && this.videoH > 0;
      this._clockAdvancing = advancing && notBuffering;
      this._playbackEvidence = Boolean(this._timePosConfirmed && this._clockAdvancing &&
        this.voConfigured !== false && videoOut);
      this._playedEvidenceSeen = this._playedEvidenceSeen || this._playbackEvidence;
      // Never retain an earlier hardware value across a null/readback failure.
      this.hwdecCurrent=typeof data.hwdec_current==='string'?data.hwdec_current:'';
      const dec=data.decoder_observation||data.runtime?.decoder_observation;
      const sameDecoderSession=!!dec&&dec.session_id===this.session?.session_id&&data.session?.session_id===this.session?.session_id&&dec.source_verified===true;
      if(sameDecoderSession){
        const raw=typeof dec.hwdec_current==='string'?dec.hwdec_current:'';
        const ready=dec.actual_decoder_ready===true&&this.voConfigured===true&&positive(dec.decoder_w)>0&&positive(dec.decoder_h)>0&&raw===this.hwdecCurrent;
        const status=ready&&raw==='no'&&dec.status==='software'?'software':
          ready&&raw&&raw!=='no'&&dec.status==='hardware'?'hardware':'unknown';
        this.decoderObservation={...dec,status,transfer_path:status==='hardware'?dec.transfer_path:null};
      }else{this.decoderObservation=null;this.hwdecCurrent='';}
      if (Array.isArray(data.active_vf)) this.activeVf = data.active_vf;
      if (Array.isArray(data.active_shaders)) this.activeShaders = data.active_shaders;

      const eofNow = Boolean(data.eof);
      this.eof = eofNow;
      if (eofNow && !this._eofFired && this.duration > 5) {
        this._eofFired = true;
        if (this.onEof) {
          try {
            this.onEof({ timePos: this.timePos, duration: this.duration });
          } catch {
            // non-fatal
          }
        }
      } else if (!eofNow) {
        this._eofFired = false;
      }

      if (Array.isArray(data.tracks)) {
        this.tracks = data.tracks;
        const activeA = data.tracks.find((t) => t.type === 'audio' && t.selected);
        const activeS = data.tracks.find((t) => t.type === 'sub' && t.selected);
        this.activeAid = activeA ? activeA.id : (data.aid ?? this.activeAid);
        this.activeSid = activeS ? activeS.id : (data.sid ?? 'no');
      }

      const bar = this._getBarEl();
      if (bar) {
        if (this.embedded) {
          bar.classList.add('hidden');
        } else {
          this._ensureBarUi(bar);
          bar.classList.remove('hidden');
          this._updateBarUi(bar);
        }
      }

      const now = Date.now();
      if (
        this.onSyncProgress &&
        this._playedEvidenceSeen && this._timePosConfirmed &&
        now - this._lastProgressSyncAt >= this.syncIntervalMs
      ) {
        this._lastProgressSyncAt = now;
        try {
          this.onSyncProgress(this.timePos, this.duration);
        } catch {
          // non-fatal
        }
      }

      this._emitState();
  }

  _ensureBarUi(bar) {
    if (this._barWired && bar.dataset.mpvBound === '1') return;

    // If HTML already provides declarative slots, reuse them; otherwise render a compact control bar.
    if (!bar.querySelector('[data-mpv-action]')) {
      bar.innerHTML = `
        <div class="mpv-bar-meta">
          <span class="mpv-bar-badge">mpv 原生播放</span>
          <span class="mpv-bar-title" data-mpv-title></span>
          <span class="mpv-bar-time" data-mpv-time>00:00 / 00:00</span>
        </div>
        <div class="mpv-bar-controls">
          <button type="button" class="mpv-bar-btn" data-mpv-action="seek-back" title="快退 15 秒">-15s</button>
          <button type="button" class="mpv-bar-btn primary" data-mpv-action="toggle-pause" data-mpv-toggle title="播放/暂停">⏸ 暂停</button>
          <button type="button" class="mpv-bar-btn" data-mpv-action="seek-fwd" title="快进 15 秒">+15s</button>
          <select class="mpv-bar-select hidden" data-mpv-audio aria-label="mpv 音轨"></select>
          <select class="mpv-bar-select hidden" data-mpv-sub aria-label="mpv 字幕"></select>
          <button type="button" class="mpv-bar-btn danger" data-mpv-action="stop" title="停止原生内核并返回网页播放">返回网页播放</button>
        </div>
      `;
    }

    bar.addEventListener('click', (e) => {
      const btn = e.target?.closest?.('[data-mpv-action]');
      if (!btn) return;
      const action = btn.dataset.mpvAction;
      if (action === 'toggle-pause') this.togglePause().catch(() => {});
      else if (action === 'seek-back') this.seekRelative(-15).catch(() => {});
      else if (action === 'seek-fwd') this.seekRelative(15).catch(() => {});
      else if (action === 'stop') this.stopNativePlayer().catch(() => {});
    });

    bar.addEventListener('change', (e) => {
      const target = e.target;
      if (target?.matches?.('[data-mpv-audio]')) {
        this.setAudioTrack(target.value).catch(() => {});
      } else if (target?.matches?.('[data-mpv-sub]')) {
        this.setSubtitleTrack(target.value).catch(() => {});
      }
    });

    bar.dataset.mpvBound = '1';
    this._barWired = true;
  }

  _updateBarUi(bar) {
    const titleEl = bar.querySelector('[data-mpv-title]');
    if (titleEl) titleEl.textContent = this.title || '原生影院播放中';

    const timeEl = bar.querySelector('[data-mpv-time]');
    if (timeEl) {
      timeEl.textContent = `${formatClock(this.timePos)} / ${formatClock(this.duration)}`;
    }

    const toggleBtn = bar.querySelector('[data-mpv-toggle]');
    if (toggleBtn) {
      toggleBtn.textContent = this.paused ? '▶ 继续' : '⏸ 暂停';
      toggleBtn.setAttribute('aria-pressed', this.paused ? 'true' : 'false');
    }

    const audioTracks = this.tracks.filter((t) => t.type === 'audio');
    const subTracks = this.tracks.filter((t) => t.type === 'sub');
    const sig = `${audioTracks.map((t) => `${t.id}:${t.selected}`).join(',')}|${subTracks.map((t) => `${t.id}:${t.selected}`).join(',')}`;

    if (sig !== this._lastTracksSig) {
      this._lastTracksSig = sig;
      const audioSel = bar.querySelector('[data-mpv-audio]');
      if (audioSel) {
        if (audioTracks.length > 1) {
          audioSel.classList.remove('hidden');
          audioSel.innerHTML = audioTracks
            .map((t) => {
              const label = escapeHtml(t.title || t.lang || `音轨 ${t.id}`);
              const sel = t.selected || String(t.id) === String(this.activeAid) ? ' selected' : '';
              return `<option value="${escapeHtml(t.id)}"${sel}>音轨: ${label}</option>`;
            })
            .join('');
        } else {
          audioSel.classList.add('hidden');
        }
      }

      const subSel = bar.querySelector('[data-mpv-sub]');
      if (subSel) {
        if (subTracks.length > 0) {
          subSel.classList.remove('hidden');
          const opts = [
            `<option value="no"${this.activeSid === 'no' ? ' selected' : ''}>字幕: 关闭</option>`,
            ...subTracks.map((t) => {
              const label = escapeHtml(t.title || t.lang || `字幕 ${t.id}`);
              const sel = t.selected || String(t.id) === String(this.activeSid) ? ' selected' : '';
              return `<option value="${escapeHtml(t.id)}"${sel}>字幕: ${label}</option>`;
            }),
          ];
          subSel.innerHTML = opts.join('');
        } else {
          subSel.classList.add('hidden');
        }
      }
    }
  }

  _emitState() {
    if (this.onStateChange) {
      try {
        this.onStateChange(this.getState());
      } catch {
        // non-fatal
      }
    }
  }

  getState() {
    return {
      active: this.active,
      running: this.running,
      embedded: this.embedded,
      session: this.session,
      title: this.title,
      timePos: this.getDisplayTime(),
      confirmedTimePos: this._lastConfirmedPos,
      timePosConfirmed: this._timePosConfirmed,
      playbackEvidence: this.hasPlaybackEvidence(),
      coreIdle: this.coreIdle,
      pausedForCache: this.pausedForCache,
      voConfigured: this.voConfigured,
      ...this._aspectState(),
      ...this._nativeBrightnessState(),
      renderReconfigPending: this._hotUpdatePending || this.renderReconfigPending,
      observedSuperRes: this.session?.super_res==='span_onnx'||this.session?.observed_super_res==='span_onnx'
        ? this.isEmbedded()&&!this._hotUpdatePending&&!this.renderReconfigPending&&
          this._r73LiveReceipt?.generation===this._runtimeGeneration&&
          this._r73LiveReceipt?.sessionId===this.session?.session_id&&
          this._r73LiveReceipt?.wid===this.session?.wid?'span_onnx':null
        : this.session?.observed_super_res ?? null,
      requestedSrStrength: this.session?.requested_sr_strength ?? null,
      effectiveSrStrength: this.session?.effective_sr_strength ?? null,
      duration: this.duration,
      paused: this.paused,
      speed: this.speed,
      volume: this.volume,
      muted: this.muted,
      eof: this.eof,
      videoW: this.videoW,
      videoH: this.videoH,
      outW: this.outW,
      outH: this.outH,
      fps: this.fps,
      hwdecCurrent: this.hwdecCurrent,
      decoderObservation: this.decoderObservation,
      activeVf: this.activeVf,
      activeShaders: this.activeShaders,
      tracks: this.tracks,
      activeAid: this.activeAid,
      activeSid: this.activeSid,
      runtime: this.runtime,
    };
  }

  destroy() {
    this.stop();
  }
}

// ==================== 5. DlnaRemoteController ====================

export class DlnaRemoteController {
  constructor(opts = {}) {
    this._explicitOverlayEl = opts.overlayEl || null;
    this._explicitContainerEl = opts.remoteContainerEl || null;
    this._explicitPillEl = opts.pillEl || null;
    this.apiPost = opts.apiPost || defaultApiPost;
    this.onStop = typeof opts.onStop === 'function' ? opts.onStop : null;
    this.onStateChange = typeof opts.onStateChange === 'function' ? opts.onStateChange : null;
    this.pollIntervalMs = Math.max(2000, Number(opts.pollIntervalMs) || 4000);

    this.session = null; // { controlUrl, deviceName, title, positionSec, durationSec, paused }
    this._controlTail = Promise.resolve();
    this._controlEpoch = 0;
    this._pollTimer = null;
    this._polling = false;
  }

  _getOverlayEl() {
    if (this._explicitOverlayEl) return this._explicitOverlayEl;
    return typeof document !== 'undefined' ? document.getElementById('castOverlay') : null;
  }

  _getPillEl() {
    if (this._explicitPillEl) return this._explicitPillEl;
    return typeof document !== 'undefined' ? document.getElementById('dlnaRemotePill') : null;
  }

  _getContainerEl() {
    if (this._explicitContainerEl) return this._explicitContainerEl;
    if (typeof document === 'undefined') return null;
    return (
      document.getElementById('dlnaRemoteControls') ||
      document.getElementById('castRemoteBar') ||
      this._getPillEl()
    );
  }

  setActiveDevice(dev) {
    if (!dev || !(dev.controlUrl || dev.control_url)) {
      this.clear();
      return null;
    }

    this.session = {
      controlUrl: String(dev.controlUrl || dev.control_url),
      deviceName: String(dev.deviceName || dev.name || dev.friendly_name || 'DLNA 电视'),
      title: String(dev.title || ''),
      positionSec: Math.max(0, Number(dev.positionSec ?? dev.position_sec ?? 0) || 0),
      durationSec: Math.max(0, Number(dev.durationSec ?? dev.duration_sec ?? 0) || 0),
      paused: Boolean(dev.paused),
    };

    this._renderControls();
    this._startPolling();
    this._emitState();
    return { ...this.session };
  }

  sendControl(action, seekSec = 0) {
    const session = this.session;
    const operation = this._controlTail.catch(() => {}).then(() => {
      if (session !== this.session) return { ok: false, stale: true };
      return this._sendControl(action, seekSec);
    });
    this._controlTail = operation;
    return operation;
  }

  async _sendControl(action, seekSec = 0) {
    this._controlEpoch += 1;
    if (!this.session?.controlUrl) {
      throw new Error('当前无正在投屏的 DLNA 设备');
    }
    const act = String(action || '').toLowerCase();
    const pos = Math.max(0, Math.round(Number(seekSec) || 0));

    const session = this.session;
    const res = await this.apiPost('/api/cast/control', {
      control_url: session.controlUrl,
      action: act,
      position_sec: pos,
    });
    if (this.session !== session) return { ok: false, stale: true };
    if (!commandSucceeded(res)) return rejectedCommand(res, '投屏设备未确认该操作');

    if (act === 'play') {
      this.session.paused = false;
    } else if (act === 'pause') {
      this.session.paused = true;
    } else if (act === 'seek') {
      this.session.positionSec = pos;
    } else if (act === 'stop') {
      const prev = { ...this.session };
      this.clear();
      if (this.onStop) {
        try {
          this.onStop(prev);
        } catch {
          // non-fatal
        }
      }
      return res;
    }

    this._updateControlsUi();
    this._emitState();
    return res;
  }

  async seekRelative(deltaSec) {
    if (!this.session) return null;
    const target = Math.max(0, (this.session.positionSec || 0) + (Number(deltaSec) || 0));
    return this.sendControl('seek', target);
  }

  async pollPosition() {
    if (!this.session?.controlUrl || this._polling) return null;
    const overlayVisible = isElementVisible(this._getOverlayEl());
    const pillVisible = isElementVisible(this._getPillEl());
    const containerVisible = isElementVisible(this._getContainerEl());
    if (!overlayVisible && !pillVisible && !containerVisible) return null;

    this._polling = true;
    try {
      const session = this.session;
      const epoch = this._controlEpoch;
      const res = await this.apiPost('/api/cast/control', {
        control_url: session.controlUrl,
        action: 'position',
        position_sec: 0,
      });
      if (this.session !== session || epoch !== this._controlEpoch || !commandSucceeded(res)) return null;
      const data = res.data || {};
      const pos = parseClockToSec(
        data.position_sec ?? data.rel_time_sec ?? data.rel_time ?? data.RelTime ?? this.session.positionSec
      );
      const dur = parseClockToSec(
        data.duration_sec ?? data.track_duration_sec ?? data.track_duration ?? data.TrackDuration ?? this.session.durationSec
      );
      this.session.positionSec = pos;
      if (dur > 0) this.session.durationSec = dur;
      // UPnP GetTransportInfo may be unsupported by a device; do not infer
      // a paused/playing state from its position or a failing query.
      try {
        const transport = await this.apiPost('/api/cast/control', {
          control_url: session.controlUrl, action: 'transport', position_sec: 0,
        });
        if (this.session !== session || epoch !== this._controlEpoch) return null;
        if (commandSucceeded(transport)) {
          const actual = String(transport.data?.transport_state || '');
          this.session.transportState = actual;
          if (actual === 'PLAYING') this.session.paused = false;
          else if (actual === 'PAUSED_PLAYBACK' || actual === 'STOPPED') this.session.paused = true;
        }
      } catch {}
      if (this.session !== session || epoch !== this._controlEpoch) return null;
      this._updateControlsUi();
      this._emitState();
      return { positionSec: pos, durationSec: dur };
    } catch {
      return null;
    } finally {
      this._polling = false;
    }
  }

  _startPolling() {
    if (this._pollTimer) clearInterval(this._pollTimer);
    this._pollTimer = setInterval(() => {
      if (!this.session) {
        this._stopPolling();
        return;
      }
      this.pollPosition().catch(() => {});
    }, this.pollIntervalMs);
    this.pollPosition().catch(() => {});
  }

  _stopPolling() {
    if (this._pollTimer) {
      clearInterval(this._pollTimer);
      this._pollTimer = null;
    }
  }

  _renderControls() {
    const container = this._getContainerEl();
    const pill = this._getPillEl();
    if (!this.session) {
      if (container) container.classList.add('hidden');
      if (pill) pill.classList.add('hidden');
      return;
    }

    if (pill) pill.classList.remove('hidden');
    if (!container) return;
    container.classList.remove('hidden');

    if (container.dataset.dlnaBound !== '1') {
      container.innerHTML = `
        <div class="dlna-remote-head">
          <span class="dlna-remote-device" data-dlna-device></span>
          <span class="dlna-remote-time" data-dlna-time>00:00 / 00:00</span>
        </div>
        <div class="dlna-remote-title" data-dlna-title></div>
        <div class="dlna-remote-actions">
          <button type="button" class="dlna-remote-btn" data-dlna-act="play">播放</button>
          <button type="button" class="dlna-remote-btn" data-dlna-act="pause">暂停</button>
          <button type="button" class="dlna-remote-btn" data-dlna-act="seek-back">-15s</button>
          <button type="button" class="dlna-remote-btn" data-dlna-act="seek-fwd">+15s</button>
          <button type="button" class="dlna-remote-btn danger" data-dlna-act="stop">停止投屏</button>
        </div>
      `;
      container.addEventListener('click', (e) => {
        const btn = e.target?.closest?.('[data-dlna-act]');
        if (!btn) return;
        const act = btn.dataset.dlnaAct;
        if (act === 'play') this.sendControl('play').catch(() => {});
        else if (act === 'pause') this.sendControl('pause').catch(() => {});
        else if (act === 'seek-back') this.seekRelative(-15).catch(() => {});
        else if (act === 'seek-fwd') this.seekRelative(15).catch(() => {});
        else if (act === 'stop') this.sendControl('stop').catch(() => {});
      });
      container.dataset.dlnaBound = '1';
    }

    this._updateControlsUi();
  }

  _updateControlsUi() {
    const container = this._getContainerEl();
    if (!container || !this.session) return;
    const devEl = container.querySelector('[data-dlna-device]');
    if (devEl) devEl.textContent = `正在投屏 · ${this.session.deviceName}`;
    const titleEl = container.querySelector('[data-dlna-title]');
    if (titleEl) titleEl.textContent = this.session.title || '';
    const timeEl = container.querySelector('[data-dlna-time]');
    if (timeEl) {
      const durText = this.session.durationSec > 0 ? ` / ${formatClock(this.session.durationSec)}` : '';
      timeEl.textContent = `${formatClock(this.session.positionSec)}${durText}`;
    }
  }

  _emitState() {
    if (this.onStateChange) {
      try {
        this.onStateChange(this.getState());
      } catch {
        // non-fatal
      }
    }
  }

  getState() {
    return this.session ? { active: true, ...this.session } : { active: false };
  }

  clear() {
    this._controlEpoch += 1;
    this.session = null;
    this._stopPolling();
    const container = this._getContainerEl();
    if (container) container.classList.add('hidden');
    const pill = this._getPillEl();
    if (pill) pill.classList.add('hidden');
    this._emitState();
  }

  destroy() {
    this.clear();
  }
}

// ==================== 6. LanHandoffController ====================

export function normalizeHandoffPayload(payload) {
  if (!payload || typeof payload !== 'object') return null;
  if (payload.protocol_version != null && Number(payload.protocol_version) !== 1) return null;
  const source = payload.candidate?.url ?? payload.stream_url;
  if (!source || typeof source !== 'string') return null;
  try {
    const parsed = new URL(source);
    if (!['http:', 'https:'].includes(parsed.protocol) || parsed.username || parsed.password) return null;
  } catch { return null; }
  const seconds = payload.position_ms != null ? Number(payload.position_ms) / 1000 :
    Number(payload.position_sec ?? payload.positionSec ?? 0);
  if (!Number.isFinite(seconds) || seconds < 0) return null;
  return {
    id: payload.id ?? payload.handoff_id ?? null,
    protocol_version: payload.protocol_version ?? 1,
    media_id: String(payload.media_id || ''),
    title: String(payload.title || '局域网接力播放'),
    stream_url: source,
    position_sec: seconds,
    from_device: String(payload.sender_device_id || payload.from_device || payload.fromDevice || '同局域网设备'),
    selected_audio_track: payload.selected_audio_track ?? null,
    selected_subtitle_track: payload.selected_subtitle_track ?? null,
    episode_id: payload.episode_id ?? null,
  };
}

export class LanHandoffController {
  constructor(opts = {}) {
    this._explicitBannerEl = opts.bannerEl || null;
    this.apiGet = opts.apiGet || defaultApiGet;
    this.apiPost = opts.apiPost || defaultApiPost;
    this.onAccept = typeof opts.onAccept === 'function' ? opts.onAccept : null;
    this.onIgnore = typeof opts.onIgnore === 'function' ? opts.onIgnore : null;
    this.pollIntervalMs = Math.max(2000, Number(opts.pollIntervalMs) || 5000);

    this._running = false;
    this._timer = null;
    this._polling = false;
    this._currentHandoff = null;
    this._currentKey = null;
    this._dismissedKeys = new Set();
    this._onVisibility = null;
  }

  _getBannerEl() {
    if (this._explicitBannerEl && this._explicitBannerEl.isConnected !== false) {
      return this._explicitBannerEl;
    }
    return typeof document !== 'undefined' ? document.getElementById('lanHandoffBanner') : null;
  }

  start() {
    if (this._running) return;
    this._running = true;

    if (typeof document !== 'undefined' && !this._onVisibility) {
      this._onVisibility = () => {
        if (!this._running) return;
        if (document.hidden) {
          this._clearTimer();
        } else {
          this.pollNow();
          this._schedule();
        }
      };
      document.addEventListener('visibilitychange', this._onVisibility);
    }

    if (typeof document === 'undefined' || !document.hidden) {
      this.pollNow();
      this._schedule();
    }
  }

  stop() {
    this._running = false;
    this._clearTimer();
    if (typeof document !== 'undefined' && this._onVisibility) {
      document.removeEventListener('visibilitychange', this._onVisibility);
      this._onVisibility = null;
    }
  }

  _clearTimer() {
    if (this._timer) {
      clearTimeout(this._timer);
      this._timer = null;
    }
  }

  _schedule() {
    this._clearTimer();
    if (!this._running) return;
    if (typeof document !== 'undefined' && document.hidden) return;
    this._timer = setTimeout(async () => {
      await this.pollNow();
      this._schedule();
    }, this.pollIntervalMs);
  }

  async pollNow() {
    if (!this._running || this._polling) return null;
    if (typeof document !== 'undefined' && document.hidden) return null;
    this._polling = true;
    try {
      const res = await this.apiGet('/api/cast/handoff/pending');
      const payload = res?.handoff || res?.pending || (res?.stream_url ? res : null);
      const normalized = normalizeHandoffPayload(payload);
      if (!normalized) return null;
      const key = String(
        normalized.id || `${normalized.stream_url}|${payload.created_at ?? payload.timestamp ?? normalized.position_sec}`
      );

      if (this._dismissedKeys.has(key)) {
        if (normalized.id) await this._acknowledge(normalized.id);
        return normalized;
      }
      if (key === this._currentKey) return normalized;

      this._currentHandoff = normalized;
      this._currentKey = key;
      this._renderBanner(normalized);
      return normalized;
    } catch {
      return null;
    } finally {
      this._polling = false;
    }
  }

  _formatDeviceName(raw) {
    const s = String(raw || '').trim();
    if (!s) return '同局域网设备';
    if (/^biro-ios-/i.test(s)) return 'Biro iOS 设备';
    if (/^biro-ipad-/i.test(s)) return 'Biro iPad';
    if (/^biro-android-/i.test(s)) return 'Biro Android 设备';
    if (/^biro-win/i.test(s) || /^biro-desktop-/i.test(s)) return 'Biro 桌面端';
    if (/^biro-mac/i.test(s)) return 'Biro Mac';
    return s.replace(/-[0-9a-f]{8,}$/i, '');
  }

  _renderBanner(handoff) {
    const banner = this._getBannerEl();
    if (!banner) return;

    const posText = handoff.position_sec > 0 ? ` · 进度 ${formatClock(handoff.position_sec)}` : '';
    const deviceName = this._formatDeviceName(handoff.from_device);
    banner.innerHTML = `
      <div class="lan-handoff-copy">
        <div class="lan-handoff-title">${escapeHtml(handoff.title)}</div>
        <div class="lan-handoff-sub">来自 ${escapeHtml(deviceName)}${escapeHtml(posText)}</div>
      </div>
      <div class="lan-handoff-actions">
        <button type="button" class="lan-handoff-btn primary" data-handoff-act="accept">立即接续</button>
        <button type="button" class="lan-handoff-btn" data-handoff-act="ignore">忽略</button>
      </div>
    `;

    if (banner.dataset.handoffBound !== '1') {
      banner.addEventListener('click', (e) => {
        const btn = e.target?.closest?.('[data-handoff-act]');
        if (!btn) return;
        const act = btn.dataset.handoffAct;
        const current = this._currentHandoff;
        if (!current) return;
        if (act === 'accept') {
          this.dismiss({ markDismissed: true });
          if (this.onAccept) {
            try {
              this.onAccept(current);
            } catch {
              // non-fatal
            }
          }
        } else if (act === 'ignore') {
          this.dismiss({ markDismissed: true });
          if (this.onIgnore) {
            try {
              this.onIgnore(current);
            } catch {
              // non-fatal
            }
          }
        }
      });
      banner.dataset.handoffBound = '1';
    }

    banner.classList.remove('hidden');
  }

  async _acknowledge(id) {
    if (!id) return false;
    try {
      const res = await this.apiPost('/api/cast/handoff/ack', { handoff_id: String(id) });
      return res?.ok === true;
    } catch { return false; }
  }

  dismiss({ markDismissed = true } = {}) {
    if (markDismissed && this._currentKey) {
      if (this._currentHandoff?.id) void this._acknowledge(this._currentHandoff.id);
      if (this._dismissedKeys.size >= 128) this._dismissedKeys.delete(this._dismissedKeys.values().next().value);
      this._dismissedKeys.add(this._currentKey);
    }
    this._currentHandoff = null;
    this._currentKey = null;
    const banner = this._getBannerEl();
    if (banner) banner.classList.add('hidden');
  }

  destroy() {
    this.stop();
    this.dismiss({ markDismissed: false });
  }
}

// ==================== 7. PlayerAutoPilot (Watchdog + Smart Hints + Preloader) ====================

export class PlayerAutoPilot {
  constructor(opts = {}) {
    this.videoEl = opts.videoEl || null;
    this.apiPost = opts.apiPost || defaultApiPost;
    this.getPlaybackContext = typeof opts.getPlaybackContext === 'function' ? opts.getPlaybackContext : () => ({});
    this.onAutoDegrade = typeof opts.onAutoDegrade === 'function' ? opts.onAutoDegrade : null;
    this.onHint = typeof opts.onHint === 'function' ? opts.onHint : null;
    this.onNextPreloaded = typeof opts.onNextPreloaded === 'function' ? opts.onNextPreloaded : null;
    this.intervalMs = Math.max(4000, Number(opts.intervalMs) || 12000);

    this._timer = null;
    this._running = false;
    this._ticking = false;
    this._prevDropped = null;
    this._prevTotal = null;
    this._counterKey = null;
    this._generation = 0;

    this._battery = null;
    this._batteryInit = false;
    this._dismissedHints = new Set();
    this._hintCheckedEpisodes = new Set();

    this._preloadedEpisodes = new Set(); // keyed by current episodeKey
    this._preloadingEpisodes = new Set();
    this._preloadedStreams = new Map();  // keyed by nextEpisodeKey or next stream URL
  }

  start() {
    if (this._running) return;
    this._running = true;
    this._initBattery();
    this._snapshotFrameCounters();

    if (this._timer) clearInterval(this._timer);
    this._timer = setInterval(() => {
      this.tick().catch(() => {});
    }, this.intervalMs);
  }

  stop() {
    this._generation += 1;
    this._running = false;
    if (this._timer) {
      clearInterval(this._timer);
      this._timer = null;
    }
  }

  resetEpisode(episodeKey = '') {
    this._generation += 1;
    this._snapshotFrameCounters();
    if (episodeKey) {
      this._hintCheckedEpisodes.delete(String(episodeKey));
    }
  }

  _initBattery() {
    if (this._batteryInit) return;
    this._batteryInit = true;
    if (typeof navigator !== 'undefined' && typeof navigator.getBattery === 'function') {
      navigator
        .getBattery()
        .then((bat) => {
          this._battery = bat;
        })
        .catch(() => {});
    }
  }

  _snapshotFrameCounters() {
    this._prevDropped = null;
    this._prevTotal = null;
    this._counterKey = null;
  }

  _collectTelemetry(ctx) {
    const positive = x => typeof x === 'number' && Number.isFinite(x) && x > 0 ? x : null;
    const counter = x => typeof x === 'number' && Number.isSafeInteger(x) && x >= 0 ? x : null;
    const engine = String(ctx.engine || '');
    const m = ctx.engineMetrics || {};
    const isNative = engine.startsWith('mpv') || engine === 'native_mpv';
    const isWebCodecs = engine.startsWith('webcodecs');
    const key = [engine,ctx.episodeKey,ctx.streamGeneration].join('|');
    let curDropped = null, curTotal = null;
    if (isWebCodecs && m.active === true) {
      curDropped = counter(m.droppedFrames);
      const presented = counter(m.presentedFrames);
      if (presented != null && curDropped != null) curTotal = presented + curDropped;
    } else if (!isNative && !isWebCodecs && ['browser_native','hls_mse','hls_compat','ffmpeg_transcode','remux_aac'].includes(engine)) {
      const q = this.videoEl?.getVideoPlaybackQuality?.();
      curDropped = counter(q?.droppedVideoFrames);
      curTotal = counter(q?.totalVideoFrames);
    }
    let droppedFrames = null, totalFrames = null;
    if (key === this._counterKey && curDropped != null && curTotal != null &&
        this._prevDropped != null && this._prevTotal != null &&
        curTotal >= this._prevTotal && curDropped >= this._prevDropped) {
      const td = curTotal - this._prevTotal, dd = curDropped - this._prevDropped;
      if (td > 0 && dd <= td && td <= 0xffffffff) { totalFrames = td; droppedFrames = dd; }
    }
    this._counterKey = key;
    this._prevDropped = curDropped;
    this._prevTotal = curTotal;

    const renderMs = isNative ? null : positive(ctx.renderMs);
    const fps = positive(ctx.specs?.fps) ?? (isWebCodecs && m.active === true ? positive(m.fps) : null);
    const displayFps = positive(ctx.displayFps);
    const cache = positive(ctx.cacheSpeedKbps);
    const battery = this._battery ? {
      level: Number.isFinite(this._battery.level) ? Math.round(this._battery.level * 100) : null,
      charging: Boolean(this._battery.charging),
    } : null;
    const thermal = ['nominal','fair','moderate','serious','critical'].includes(ctx.platformRuntime?.thermal)
      ? ctx.platformRuntime.thermal : null;
    const decoder=ctx.decoderObservation;
    const actualNative= isNative&&decoder?.actual_decoder_ready===true&&decoder?.source_verified===true&&
      decoder?.session_id&&['software','hardware'].includes(decoder.status);
    const payload = {
      hw_decoder: actualNative ? decoder.hwdec_current : null,
      video_fps: fps,
      display_fps: displayFps,
      frame_render_ms: renderMs,
      dropped_frames_window: droppedFrames,
      total_frames_window: totalFrames,
      cache_speed_kbps: cache == null ? null : Math.min(0xffffffff, Math.floor(cache)),
      thermal_state: thermal,
    };
    return {
      droppedFrames, totalFrames, renderMs, battery, payload,
      measured: fps != null && displayFps != null && renderMs != null && cache != null &&
        droppedFrames != null && totalFrames != null,
    };
  }

  _reduceWork(ctx) {
    const runtime = ctx.platformRuntime || {};
    return runtime.reduceBackgroundWork === true || runtime.lowPower === true ||
      ['background','inactive'].includes(runtime.lifecycle) ||
      ['serious','critical'].includes(runtime.thermal) ||
      (typeof document !== 'undefined' && document.hidden) ||
      this._battery?.charging === false && Number(this._battery?.level) < 0.15;
  }

  async tick() {
    if (!this._running || this._ticking) return;
    const ctx = this.getPlaybackContext() || {};
    const playing = ctx.playing === true;
    if (!playing || this._reduceWork(ctx)) { this._snapshotFrameCounters(); return; }
    const generation = this._generation;
    const currentSession = () => {
      const latest = this.getPlaybackContext() || {};
      return generation === this._generation && this._running && latest.playing === true &&
        String(latest.episodeKey || '') === String(ctx.episodeKey || '') &&
        latest.streamGeneration === ctx.streamGeneration && !this._reduceWork(latest);
    };

    this._ticking = true;
    try {
      const currentTime = ctx.currentTime;
      const duration = ctx.duration;

      // 1. Hardware Watchdog telemetry check
      const telemetry = this._collectTelemetry(ctx);
      if (ctx.enhancement && telemetry.measured) {
        try {
          const wdRes = await this.apiPost('/api/player/watchdog', {
            enhancement: ctx.enhancement,
            telemetry: telemetry.payload,
          });
          const decision = wdRes?.decision || wdRes;
          const nextConfig = decision?.next_config || decision?.updated_config || null;
          if (wdRes?.ok === true && decision?.degraded === true && nextConfig && this.onAutoDegrade && currentSession()) {
            this.onAutoDegrade(nextConfig, decision.reason || '检测到掉帧或渲染负载过高，已自动降级画质增强');
          }
        } catch {
          // non-fatal watchdog failure
        }
      }

      // 2. Smart One-Shot Hint check (once per episode unless reset)
      const epKey = String(ctx.episodeKey || '');
      const specs = ctx.specs;
      const knownSpecs = specs && ['width','height','fps','bitrate_kbps'].every(k => Number.isFinite(specs[k]) && specs[k] > 0)
        && typeof specs.video_codec === 'string' && typeof specs.audio_codec === 'string' && Array.isArray(specs.dynamic_range) && specs.dynamic_range.length > 0;
      if (ctx.enhancement && knownSpecs && epKey && currentSession() && !this._hintCheckedEpisodes.has(epKey)) {
        this._hintCheckedEpisodes.add(epKey);
        try {
          const hintRes = await this.apiPost('/api/player/hint', {
            kind: ctx.kind || ctx.mediaKind || 'movie',
            specs: ctx.specs,
            enhancement: ctx.enhancement,
          });
          const hint = hintRes?.hint || null;
          if (hintRes?.ok && hint && !this._dismissedHints.has(hint.hint_key) && this.onHint && currentSession()) {
            this.onHint(hint);
          }
        } catch {
          // non-fatal hint failure
        }
      }

      // 3. Next-Episode Smart Preloader
      if (currentSession()) await this.checkPreload(currentTime, duration, ctx);
    } finally {
      this._ticking = false;
    }
  }

  async dismissHint(hintKey) {
    if (!hintKey) return { ok: false };
    const key = String(hintKey);
    this._dismissedHints.add(key);
    try {
      return await this.apiPost('/api/player/hint/dismiss', { hint_key: key });
    } catch {
      return { ok: false };
    }
  }

  _isCellularConnection() {
    const conn = typeof navigator !== 'undefined' ? navigator.connection || navigator.mozConnection || navigator.webkitConnection : null;
    if (!conn) return false;
    return conn.saveData === true || String(conn.type || '').toLowerCase() === 'cellular';
  }

  async checkPreload(currentTime, duration, ctxOverride = null) {
    if (this._isCellularConnection()) return null;
    const ctx = ctxOverride || this.getPlaybackContext() || {};
    if (ctx.playing !== true || ctx.preloadAllowed === false || this._reduceWork(ctx)) return null;
    const cur = currentTime;
    const dur = duration;
    if (!Number.isFinite(cur) || !Number.isFinite(dur) || dur <= 60) return null;

    const remaining = dur - cur;
    if (remaining > 60 || remaining <= 5) return null;

    const epKey = String(ctx.episodeKey || '');
    const generation = this._generation;
    if (!epKey || this._preloadedEpisodes.has(epKey) || this._preloadingEpisodes.has(epKey)) {
      return null;
    }

    const nextEp = ctx.nextEpisode || (ctx.nextEpisodeUrl ? {
      url: ctx.nextEpisodeUrl, episodeKey: ctx.nextEpisodeKey, raw: ctx.wantRaw === true,
    } : null);
    if (!nextEp && typeof ctx.resolveNextStream !== 'function') return null;

    this._preloadingEpisodes.add(epKey);
    try {
      let targetUrl = nextEp?.streamUrl || nextEp?.url || '';
      let headers = nextEp?.headers || {};
      let raw = Boolean(nextEp?.raw);
      let nextKey = String(nextEp?.episodeKey || nextEp?.id || targetUrl || '');

      if (!targetUrl && typeof ctx.resolveNextStream === 'function') {
        const resolved = await ctx.resolveNextStream();
        if (resolved && (resolved.url || resolved.streamUrl)) {
          targetUrl = resolved.url || resolved.streamUrl;
          headers = resolved.headers || {};
          raw = Boolean(resolved.raw);
          nextKey = String(resolved.episodeKey || nextKey || targetUrl);
        }
      }

      if (!targetUrl) return null;
      const stillCurrent = () => {
        const latest = this.getPlaybackContext() || {};
        return generation === this._generation && latest.playing === true &&
          String(latest.episodeKey || '') === epKey && latest.streamGeneration === ctx.streamGeneration &&
          latest.preloadAllowed !== false && !this._reduceWork(latest) && !this._isCellularConnection();
      };
      if (!stillCurrent()) return null;

      const reg = await this.apiPost('/api/play/register', {
        url: targetUrl,
        headers,
        raw,
      });
      if (!reg?.ok || !reg?.proxy_url || !stillCurrent()) return null;

      const record = {
        episodeKey: nextKey || targetUrl,
        sourceUrl: targetUrl,
        token: reg.token,
        proxy_url: reg.proxy_url,
        is_hls: Boolean(reg.is_hls),
        registeredAt: Date.now(),
      };
      while (this._preloadedEpisodes.size >= 32) this._preloadedEpisodes.delete(this._preloadedEpisodes.values().next().value);
      while (this._preloadedStreams.size >= 12) this._preloadedStreams.delete(this._preloadedStreams.keys().next().value);
      this._preloadedEpisodes.add(epKey);
      this._preloadedStreams.set(record.episodeKey, record);
      this._preloadedStreams.set(targetUrl, record);

      if (this.onNextPreloaded) {
        try {
          this.onNextPreloaded(record);
        } catch {
          // non-fatal
        }
      }
      return record;
    } catch {
      return null;
    } finally {
      this._preloadingEpisodes.delete(epKey);
    }
  }

  getPreloaded(keyOrUrl) {
    if (!keyOrUrl) return null;
    const rec = this._preloadedStreams.get(String(keyOrUrl)) || null;
    if (rec && Date.now() - rec.registeredAt > 120000) {
      this._preloadedStreams.delete(rec.episodeKey);
      this._preloadedStreams.delete(rec.sourceUrl);
      return null;
    }
    return rec;
  }

  consumePreloaded(keyOrUrl) {
    if (!keyOrUrl) return null;
    const key = String(keyOrUrl);
    const rec = this.getPreloaded(key);
    if (rec) {
      this._preloadedStreams.delete(rec.episodeKey);
      this._preloadedStreams.delete(rec.sourceUrl);
    }
    return rec;
  }

  destroy() {
    this.stop();
    this._preloadedStreams.clear();
  }
}


/** Conservative authorized local full-screen card decision module; no external media. */
export const ownedVisualCardRules=(()=>{
/**
 * Stage15 EXPERIMENT: structurally conservative *owned* visual insertion-card
 * candidate planning. Does not run OCR, contact networks, alter pixels, modify
 * media files, patch Stage14, or seek a real player. Caller must supply actual
 * decoded-frame/source-generation evidence and independently verified editing
 * authority. Only an explicitly enabled, finite original timeline can produce
 * non-destructive seek proposals; unclear evidence always retains the original.
 */
const provenPlans=new WeakSet();
const MAX_GAP=0.55,MIN_FRAMES=6,MIN_SPAN=2.0,MAX_SPAN=30.0,EDGE_MARGIN=0.20;
const HEADER=/本片由.{1,96}赞助(?:发布|播出|提供)/u;
const DOMAIN=/\b(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,16}\b/i;
const TOPICS=['棋牌','捕鱼','真人娱乐','电子游艺','体育投注','彩票投注','游戏','体育','博彩'];
const STRONG_TOPICS=['棋牌','捕鱼','真人娱乐','电子游艺','体育投注','彩票投注','博彩'];
const finite=n=>typeof n==='number'&&Number.isFinite(n);
const str=s=>typeof s==='string'&&s.length>0&&s.length<=300;
const norm=s=>s.normalize('NFKC').toLowerCase().replace(/\s+/gu,'');
const sameScope=(a,b)=>!!a&&!!b&&a.mediaId===b.mediaId&&a.episodeId===b.episodeId&&a.lineKey===b.lineKey&&a.generation===b.generation&&a.sourceReceipt===b.sourceReceipt;
const validScope=s=>!!s&&str(s.mediaId)&&str(s.episodeId)&&str(s.lineKey)&&str(s.sourceReceipt)&&/^[a-f0-9]{64}$/.test(s.sourceReceipt)&&Number.isSafeInteger(s.generation)&&s.generation>0;
const fraction=n=>finite(n)&&n>=0&&n<=1;
const rect=b=>b&&['x0','y0','x1','y1'].every(k=>fraction(b[k]))&&b.x0<b.x1&&b.y0<b.y1;
/**
 * Small bounded decoded RGBA evidence helper for future local frame acquisition.
 * Measures luminance and temporal changes OUTSIDE actual OCR glyph boxes. A mask
 * which would hide too much of the active picture is rejected rather than
 * making a busy image appear static. No pixel is modified or exported.
 * The caller supplies the independently measured active decoded image rectangle;
 * unknown/encoded letterbox boundaries are not to be guessed as full coverage.
 */
function measureOwnedCardPixels(current,previous,lines,activeRect){
  if(!current||!previous||!rect(activeRect)||!Array.isArray(lines)||lines.length>8||!lines.every(rect))return null;
  const {width:w,height:h}=current;
  if(!Number.isInteger(w)||!Number.isInteger(h)||w<16||h<16||w*h>640*360||previous.width!==w||previous.height!==h||
    !(current.data instanceof Uint8ClampedArray)||!(previous.data instanceof Uint8ClampedArray)||current.data.length!==w*h*4||previous.data.length!==current.data.length)return null;
  const coverage=(activeRect.x1-activeRect.x0)*(activeRect.y1-activeRect.y0);
  let total=0,masked=0,dark=0,moved=0;
  for(let y=0;y<h;y++)for(let x=0;x<w;x++){
    const u=(x+.5)/w,v=(y+.5)/h;
    if(u<activeRect.x0||u>activeRect.x1||v<activeRect.y0||v>activeRect.y1)continue;
    total++;
    if(lines.some(b=>u>=b.x0-.008&&u<=b.x1+.008&&v>=b.y0-.008&&v<=b.y1+.008)){masked++;continue;}
    const i=(y*w+x)*4;
    if(current.data[i+3]!==255||previous.data[i+3]!==255)return null;
    const R=current.data[i],G=current.data[i+1],B=current.data[i+2],l=.2126*R+.7152*G+.0722*B;
    if(l<=25&&Math.max(R,G,B)<=44)dark++;
    if(Math.max(Math.abs(R-previous.data[i]),Math.abs(G-previous.data[i+1]),Math.abs(B-previous.data[i+2]))>=20)moved++;
  }
  if(total<256||masked/total>0.35||total-masked<256)return null;
  return {darkOutsideText:dark/(total-masked),motionOutsideText:moved/(total-masked),activeImageCoverage:coverage,
    measuredPixels:total-masked,maskedFraction:masked/total};
}
function authorized(context){
  return validScope(context?.scope)&&sameScope(context.scope,context.authorizedScope)&&
    context.explicitEditConsent===true&&context.sourceEditingAuthorityVerified===true&&
    context.autoSkipOwnedFullScreenCard===true&&context.finiteOriginalTimeline===true&&
    context.seekable===true&&context.alreadyEditedTimeline===false&&
    finite(context.duration)&&context.duration>=30&&context.duration<=86400;
}
function validFrame(f,c){
  return f&&sameScope(f.scope,c.scope)&&f.decodedPresented===true&&f.originalTimeline===true&&
    finite(f.t)&&f.t>=0&&f.t<=c.duration&&Number.isSafeInteger(f.serial)&&f.serial>=0&&
    f.ocrComplete===true&&f.activeImageMeasured===true&&
    Number.isSafeInteger(f.measuredPixels)&&f.measuredPixels>=256&&f.measuredPixels<=640*360&&fraction(f.maskedFraction)&&f.maskedFraction<=.35&&
    fraction(f.darkOutsideText)&&fraction(f.motionOutsideText)&&fraction(f.activeImageCoverage)&&
    Array.isArray(f.lines)&&f.lines.length<=32&&f.lines.every(b=>rect(b)&&typeof b.text==='string'&&b.text.length<=256);
}
function adCardSignal(f,c){
  if(!validFrame(f,c))return null;
  // Active decoded picture (not bars, subtitles, image analysis of a partial crop).
  // Dark, stationary *whole-card* background is independent of OCR semantics;
  // dynamic/complex footage or a small logo cannot qualify here.
  if(f.activeImageCoverage<0.90||f.darkOutsideText<0.92||f.motionOutsideText>0.035)return null;
  const lines=f.lines.map(b=>({...b,n:norm(b.text)})).filter(b=>b.n.length);
  if(lines.length<2||lines.length>4)return null;
  const first=lines.filter(b=>HEADER.test(b.n)&&DOMAIN.test(b.n));
  if(first.length!==1)return null;
  const head=first[0];
  const below=lines.filter(b=>b!==head&&b.y0>=head.y0&&b.y0-head.y1<=0.15&&
    TOPICS.filter(word=>b.n.includes(word)).length>=3&&STRONG_TOPICS.some(word=>b.n.includes(word)));
  if(below.length!==1)return null;
  const body=below[0];const x0=Math.min(head.x0,body.x0),x1=Math.max(head.x1,body.x1);
  const y0=Math.min(head.y0,body.y0),y1=Math.max(head.y1,body.y1);
  // Broad centered card lines, not corner branding, scrolling strips or subtitles.
  const centerX=(x0+x1)/2,centerY=(y0+y1)/2;
  if(x1-x0<0.40||x1-x0>0.96||y1-y0<0.075||y1-y0>0.46||
     centerX<0.35||centerX>0.65||centerY<0.30||centerY>0.70||y1>0.83||
     Math.min(head.x1-head.x0,body.x1-body.x0)<0.27)return null;
  // Additional unconfirmed OCR text may be plot/credits/subtitles. Fail closed.
  if(lines.some(b=>b!==head&&b!==body))return null;
  const position=[centerX,centerY,x1-x0,y1-y0];
  // WinRT may intermittently insert a single separator after the same visible
  // 'main business' prefix. Only that separator is canonicalized; all sponsor
  // text/domain, remaining lexical body, geometry and frame/boundary proof stay exact.
  const bodyFingerprint=body.n.replace(/^主营[.:,]/u,'主营');
  return {fingerprint:head.n+'|'+bodyFingerprint,position};
}
const stableCard=(a,b)=>a?.fingerprint===b?.fingerprint&&a.position.every((v,k)=>Math.abs(v-b.position[k])<=0.055);
// Positive evidence of actual different, non-black moving content, not merely
// an OCR miss. These are deliberately strict exit/entry observations.
const cleanBoundary=(f,c)=>validFrame(f,c)&&f.activeImageCoverage>=0.90&&f.darkOutsideText<0.68&&
  f.motionOutsideText>=0.065&&!adCardSignal(f,c)&&
  f.lines.every(b=>!HEADER.test(norm(b.text)));
const adjacent=(a,b)=>b.t>a.t&&b.t-a.t<=MAX_GAP&&b.serial>a.serial;
/** Return source-time seek proposals only; never modifies a frame or source file. */
function planOwnedVisualCards(context,frames){
  if(!authorized(context)||!Array.isArray(frames)||frames.length>128||frames.length<MIN_FRAMES+4)return {accepted:false,intervals:[],reason:'authority-or-evidence-insufficient'};
  if(!frames.every(f=>validFrame(f,context)))return {accepted:false,intervals:[],reason:'stale-or-unverified-frame'};
  // Dataset is ordered presented frames of the same exact source. Do not sort
  // away replayed samples or let duplicate serial numbers manufacture evidence.
  for(let i=1;i<frames.length;i++)if(frames[i].t<=frames[i-1].t||frames[i].serial<=frames[i-1].serial)return {accepted:false,intervals:[],reason:'duplicate-or-non-monotonic-frames'};
  const accepted=[];
  for(let i=2;i+MIN_FRAMES+1<frames.length;){
    const first=adCardSignal(frames[i],context);
    if(!first){i++;continue;}
    let j=i+1;
    while(j<frames.length&&adjacent(frames[j-1],frames[j])&&stableCard(first,adCardSignal(frames[j],context)))j++;
    const prev=[frames[i-2],frames[i-1]],next=[frames[j],frames[j+1]];
    const before=prev.every(f=>cleanBoundary(f,context))&&adjacent(prev[0],prev[1])&&adjacent(prev[1],frames[i]);
    const after=next.every(f=>cleanBoundary(f,context))&&adjacent(frames[j-1],next[0])&&adjacent(next[0],next[1]);
    const span=frames[j-1].t-frames[i].t;
    if(before&&after&&j-i>=MIN_FRAMES&&span>=MIN_SPAN&&span<=MAX_SPAN){
      // Never include uncertain boundary time. Only the interior between two
      // positively observed frames is eligible; preserve unproved transitions.
      const start=frames[i].t+EDGE_MARGIN,end=frames[j-1].t-EDGE_MARGIN;
      if(start>=0&&end>start&&end<context.duration&&end-start>=1.5)accepted.push({start,end,firstPositive:frames[i].t,lastPositive:frames[j-1].t,samples:j-i,firstSerial:frames[i].serial,lastSerial:frames[j-1].serial,entryNormal:prev[1].t,exitNormal:next[0].t,entrySerial:prev[1].serial,exitSerial:next[0].serial,cardFingerprint:first.fingerprint,cardPosition:Object.freeze([...first.position]),scope:{...context.scope}});
    }
    i=Math.max(i+1,j);
  }
  const total=accepted.reduce((n,x)=>n+x.end-x.start,0);
  if(total>context.duration*0.10||total>90||accepted.length>8)return {accepted:false,intervals:[],reason:'integrity-fuse'};
  // A later seek proposal can consume only a plan produced by this module,
  // not an externally fabricated interval or an edited serialized object.
  const intervals=Object.freeze(accepted.map(x=>Object.freeze({...x,scope:Object.freeze({...x.scope})})));
  const result=Object.freeze({accepted:intervals.length>0,intervals,sourceDuration:context.duration,
    reason:intervals.length?'strong-owned-card-candidates':'no-complete-boundary-proof'});
  if(result.accepted)provenPlans.add(result);
  return result;
}
// Refinement is never a new ad detector. Only an immutable proven coarse plan
// and a fresh source/lease-bound, bounded verified FFprobe decoded video-only
// frame list may prove closer edges. Browser FPS or empty unverified tracks is
// not evidence. Dense pixels still come from separately observed rVFC frames.
const preciseVideoProofs=new WeakSet(),coarseForPrecise=new WeakMap();
const PTS_EPS_US=1200,MAX_EXTRA_EDGE_FRAMES=16;
function acceptOwnedVideoOnlyProof(context,base,auth,res){
  if(!authorized(context)||!base||!auth||!res||auth.ok!==true||res.ok!==true||res.verified_video_only_mp4!==true||
    res.time_basis!=='ffprobe-video-frame-pts'||!/^\/api\/media\/[a-f0-9]{64}$/.test(base.token||'')||base.episodeId!==context.scope.episodeId||base.lineKey!==context.scope.lineKey||res.stream_url!==base.token||res.media_id!==context.scope.mediaId||
    res.media_id!==base.mediaId||res.generation!==context.scope.generation||res.generation!==base.generation||
    res.receipt!==context.scope.sourceReceipt||auth.receipt!==res.receipt||auth.media_id!==res.media_id||auth.generation!==res.generation||
    !/^[a-f0-9]{64}$/.test(auth.source_id||'')||res.source_id!==auth.source_id||
    typeof auth.pack_generation!=='string'||!/^[a-f0-9]{64}$/.test(auth.pack_generation)||res.pack_generation!==auth.pack_generation||
    !Number.isSafeInteger(base.width)||!Number.isSafeInteger(base.height)||base.width<=0||base.height<=0||res.width!==base.width||res.height!==base.height||
    !Number.isSafeInteger(res.duration_us)||res.duration_us<=0||res.duration_us>120000000||
    Math.abs(res.duration_us-context.duration*1e6)>50000||Math.abs(base.duration-context.duration)>.05||
    !Array.isArray(res.frame_pts_us)||res.frame_pts_us.length<2||res.frame_pts_us.length>3600)return null;
  const pts=res.frame_pts_us;
  if(pts[0]!==0||res.duration_us-pts[pts.length-1]<10000||res.duration_us-pts[pts.length-1]>500002||!pts.every((t,i)=>Number.isSafeInteger(t)&&t>=0&&t<res.duration_us&&(!i||(t-pts[i-1]>=10000&&t-pts[i-1]<=500002))))return null;
  const proof=Object.freeze({scope:Object.freeze({...context.scope}),token:base.token,sourceId:res.source_id,packGeneration:res.pack_generation,
    durationUs:res.duration_us,width:res.width,height:res.height,pts:Object.freeze([...pts]),timeBasis:res.time_basis});preciseVideoProofs.add(proof);return proof;
}
function preciseProofCurrent(context,proof){return authorized(context)&&preciseVideoProofs.has(proof)&&sameScope(context.scope,proof.scope)&&Math.abs(context.duration*1e6-proof.durationUs)<=50000;}
function matchingPtsIndex(pts,sec){
  if(!finite(sec))return -1;const us=Math.round(sec*1e6);let i=-1;
  for(let k=0;k<pts.length;k++)if(Math.abs(pts[k]-us)<=PTS_EPS_US){if(i!==-1)return -1;i=k;}
  return i;
}
function ownedCardBoundaryTargets(context,coarse,proof){
  if(!preciseProofCurrent(context,proof)||!provenPlans.has(coarse)||coarseForPrecise.has(coarse)||coarse.intervals.length!==1)return null;
  const x=coarse.intervals[0];if(!sameScope(x.scope,context.scope)||!finite(x.entryNormal)||!finite(x.exitNormal))return null;
  const a=matchingPtsIndex(proof.pts,x.entryNormal),b=matchingPtsIndex(proof.pts,x.firstPositive),c=matchingPtsIndex(proof.pts,x.lastPositive),d=matchingPtsIndex(proof.pts,x.exitNormal);
  if(a<0||!(a<b&&b<=c&&c<d)||proof.pts[b]-proof.pts[a]>550000||proof.pts[d]-proof.pts[c]>550000)return null;
  const head=proof.pts.slice(a+1,b),tail=proof.pts.slice(c+1,d);
  if(head.length+tail.length>MAX_EXTRA_EDGE_FRAMES)return null;
  return Object.freeze({head:Object.freeze(head),tail:Object.freeze(tail),entry:proof.pts[a],firstCard:proof.pts[b],lastCard:proof.pts[c],exit:proof.pts[d]});
}
function refineOwnedVisualCardPlan(context,coarse,proof,frames){
  const targets=ownedCardBoundaryTargets(context,coarse,proof);if(!targets||!Array.isArray(frames))return coarse;
  const wanted=[...targets.head,...targets.tail];if(frames.length!==wanted.length)return coarse;
  const x=coarse.intervals[0],ref={fingerprint:x.cardFingerprint,position:x.cardPosition};let prevSerial=Math.max(x.firstSerial,x.lastSerial,x.entrySerial,x.exitSerial);
  const labels=[];
  for(let i=0;i<frames.length;i++){
    const f=frames[i];if(!validFrame(f,context)||f.serial<=prevSerial||Math.abs(Math.round(f.t*1e6)-wanted[i])>PTS_EPS_US)return coarse;prevSerial=f.serial;
    const ad=adCardSignal(f,context);if(ad&&stableCard(ref,ad))labels.push('card');else if(!ad&&cleanBoundary(f,context))labels.push('normal');else return coarse;
  }
  // Each decoded timestamp in both gaps has been freshly verified. There must
  // be exactly one ordinary-to-card and one card-to-ordinary transition;
  // ambiguous/inconsistent visual content never expands a boundary.
  const headLabels=['normal',...labels.slice(0,targets.head.length),'card'];
  const tailLabels=['card',...labels.slice(targets.head.length),'normal'];
  const h=headLabels.indexOf('card'),t=tailLabels.indexOf('normal');
  if(h<=0||t<=0||headLabels.slice(h).some(v=>v!=='card')||tailLabels.slice(t).some(v=>v!=='normal'))return coarse;
  const headPts=[targets.entry,...targets.head,targets.firstCard],tailPts=[targets.lastCard,...targets.tail,targets.exit];
  const firstCardUs=headPts[h],firstNormalUs=tailPts[t],lastCardUs=tailPts[t-1],priorNormalUs=headPts[h-1];
  if(!(priorNormalUs<firstCardUs&&firstCardUs<=targets.firstCard&&lastCardUs>=targets.lastCard&&lastCardUs<firstNormalUs))return coarse;
  const start=firstCardUs/1e6,end=firstNormalUs/1e6;
  if(start<0||end>=context.duration||end<=start||end-start<1.5||end-start>context.duration*.10||end-start>90)return coarse;
  const precision=Object.freeze({firstCardUs,firstNormalUs,lastCardUs,priorNormalUs,extraFrames:frames.length,sourceId:proof.sourceId,
    packGeneration:proof.packGeneration,timeBasis:proof.timeBasis,width:proof.width,height:proof.height,
    cardPtsUs:Object.freeze(proof.pts.filter(us=>us>=firstCardUs&&us<firstNormalUs))});
  const interval=Object.freeze({...x,start,end,precision});const result=Object.freeze({accepted:true,intervals:Object.freeze([interval]),sourceDuration:coarse.sourceDuration,reason:'verified-adjacent-video-only-card-boundaries'});
  provenPlans.add(result);coarseForPrecise.set(result,coarse);return result;
}
function conservativeOwnedCardPlan(plan){return coarseForPrecise.get(plan)||plan;}

/**
 * Non-destructive seek intent only. Must be bound by a future player owner to the
 * *same* canonical timeline, current decoded identity, and a cancellable action.
 * Pass declined/used keys for user manual overrides; never persist globally.
 */
function proposeOwnedCardSeek(context,plan,currentTime,{declinedKeys=[],usedKeys=[],actualFrameTime=null,actualPriorNormalTime=null}={}){
  if(!authorized(context)||!plan?.accepted||!provenPlans.has(plan)||context.duration!==plan.sourceDuration||!finite(currentTime)||!Array.isArray(plan.intervals)||!Array.isArray(declinedKeys)||!Array.isArray(usedKeys))return null;
  const x=plan.intervals.find(a=>sameScope(a.scope,context.scope)&&finite(a.start)&&finite(a.end)&&a.start<=currentTime&&currentTime<a.end&&a.start>=0&&a.end<context.duration);
  if(!x)return null;
  if(x.precision&&(!finite(actualFrameTime)||actualFrameTime<x.start-.0005||actualFrameTime>=x.end||Math.abs(currentTime-actualFrameTime)>.22||matchingPtsIndex(x.precision.cardPtsUs,actualFrameTime)<0||!finite(actualPriorNormalTime)||Math.abs(Math.round(actualPriorNormalTime*1e6)-x.precision.priorNormalUs)>PTS_EPS_US))return null;
  const key=JSON.stringify([x.scope.sourceReceipt,x.scope.generation,x.firstSerial,x.lastSerial]);
  if(declinedKeys.includes(key)||usedKeys.includes(key)||x.end-currentTime<0.25)return null;
  return {type:'seek-original-time-only',from:currentTime,to:x.end,key,preserveOriginalMedia:true,scope:{...context.scope}};
}

return Object.freeze({measureOwnedCardPixels,planOwnedVisualCards,proposeOwnedCardSeek,acceptOwnedVideoOnlyProof,ownedCardBoundaryTargets,refineOwnedVisualCardPlan,conservativeOwnedCardPlan});
})();
/**
 * Only used after explicit user opt-in and independently verified indexed disk
 * authority. One local preview decoder, bounded sample windows, abortable
 * requests, no edits to source bytes or timeline and no arbitrary URLs.
 */
export class OwnedCardRuntime {
  constructor({video,current,authorize,ocr,seek,status,consent,revoke,videoOnlyProof,pendingCurrent,rollbackCurrent,clearConsent,playbackUi}) {
    Object.assign(this,{video,current,authorize,ocr,seek,status,consent,revoke,videoOnlyProof,pendingCurrent,rollbackCurrent,clearConsent,playbackUi});
    this.active=false;this.session=null;this.lastSkip=null;this.lastAttempt=null;this.progressEpoch=0;this.precisionProgressSnapshots=new WeakSet();
  }
  say(state,text){this.status?.(state,text);}
  stop(message='已停止 · 保持原片',{restorePendingPrecision=false,preserveCurrentPlayState=false}={}) {
    const s=this.session,hold=s?.preciseHold;
    if(hold){if(hold.stopping)return;hold.stopping=true;if(hold.listeners)for(const [e,fn] of hold.listeners)this.video.removeEventListener?.(e,fn);hold.listeners=null;}
    // Returning to original source time is allowed after consent is removed,
    // but only with unchanged raw identity. User-initiated/new-source seeks do
    // not ask for this rollback and always win. Do not force play on failure.
    if(hold&&restorePendingPrecision&&this.sameRollbackPrecision(s,hold)){
      try{if(!preserveCurrentPlayState)this.video.pause();s.expectedSeek={to:hold.from,until:performance.now()+2500};
        Promise.resolve(this.seek(hold.from,hold)).catch(()=>{});
      }catch{}
    }
    this.active=false;this.session=null;
    if(s){if(hold){hold.cancelled=true;this.detachPreciseHold(s,hold);try{this.clearConsent?.();this.playbackUi?.();}catch{}}
      s.abort.abort();clearTimeout(s.timer);if(s.mainFrameId!=null){this.video.cancelVideoFrameCallback?.(s.mainFrameId);s.mainFrameId=null;}this.closePreview(s);
      // Revoke independently of the aborted OCR/preview request and checkbox.
      if(s.receipt)try{Promise.resolve(this.revoke?.(s.base,s.receipt)).catch(()=>{});}catch{}}

    this.say('original',message);
  }
  same(a,b){return a&&b&&a.token===b.token&&a.mediaId===b.mediaId&&a.episodeId===b.episodeId&&a.lineKey===b.lineKey&&a.generation===b.generation&&Math.abs(a.duration-b.duration)<.10;}
  currentSession(s){const a=this.current();return this.active&&this.session===s&&!s.abort.signal.aborted&&this.consent()&&this.same(s.base,a)?a:null;}
  // Only pending/rollback identity, never authorization for a new cut. The
  // app may expose same-generation raw identity while HTML seek is readyState1.
  pendingSource(){return typeof this.pendingCurrent==='function'?this.pendingCurrent():this.current();}
  samePendingPrecision(s,hold,requireConsent=true){
    const a=this.pendingSource();
    return Boolean(this.active&&this.session===s&&s.preciseHold===hold&&!hold.cancelled&&!s.abort.signal.aborted&&
      (!requireConsent||this.consent())&&a?.presentationEligible!==false&&this.same(s.base,a));
  }
  sameRollbackPrecision(s,hold){
    // Visibility can change between a programmatic target seek and its ACK.
    // This separate identity is rollback-only; it cannot authorize/ACK/resume
    // any cut and never seeks an old cursor into a new source or PiP surface.
    const a=typeof this.rollbackCurrent==='function'?this.rollbackCurrent():this.pendingSource();
    return Boolean(this.active&&this.session===s&&s.preciseHold===hold&&!hold.cancelled&&!s.abort.signal.aborted&&
      a?.presentationEligible!==false&&this.same(s.base,a));
  }
  isPreciseHolding(){return Boolean(this.session?.preciseHold&&!this.session.preciseHold.cancelled);}
  canCancelPreciseHold(){const s=this.session,hold=s?.preciseHold;return !!hold&&this.samePendingPrecision(s,hold,false);}
  detachPreciseHold(s,hold){
    clearTimeout(hold.timer);
    if(hold.listeners)for(const [e,fn] of hold.listeners)this.video.removeEventListener?.(e,fn);
    if(s.preciseHold===hold)s.preciseHold=null;
  }
  onPlayPauseIntent(){
    if(!this.isPreciseHolding())return false;
    // The pre-hold logical user intent was playing, so the trusted product
    // toggle is a request to pause, not a request to resume our temporary hold.
    this.stop('用户暂停 · 已撤销自动跳过，返回原片',{restorePendingPrecision:true});return true;
  }
  onExternalSeekIntent(token,target){
    const s=this.session,hold=s?.preciseHold;
    const own=hold&&token===hold&&!hold.cancelled&&(Math.abs(target-hold.target)<.0005||Math.abs(target-hold.from)<.0005);
    if(own)return false;
    this.progressEpoch++;
    if(!hold)return false;
    this.stop('用户重新定位 · 已停止自动跳过');return true;
  }
  // Temporary target position is not an accepted original-time playback
  // cursor until exact paused frame and resume checks complete. Capture a
  // single-use old-source position for an already-running persistence flush.
  capturePendingProgress(){
    const s=this.session,hold=s?.preciseHold;if(!hold||!this.sameRollbackPrecision(s,hold))return null;
    const snap=Object.freeze({base:Object.freeze({...s.base}),from:hold.from,target:hold.target,epoch:this.progressEpoch});
    this.precisionProgressSnapshots.add(snap);return snap;
  }
  consumePendingProgress(snap,actualTime){
    if(!snap||!this.precisionProgressSnapshots.has(snap))return null;
    this.precisionProgressSnapshots.delete(snap);
    const a=typeof this.rollbackCurrent==='function'?this.rollbackCurrent():this.pendingSource();
    if(snap.epoch!==this.progressEpoch||!this.same(snap.base,a)||!Number.isFinite(actualTime)||
      (Math.abs(actualTime-snap.from)>.30&&Math.abs(actualTime-snap.target)>.30))return null;
    return snap.from;
  }
  async start(){
    this.stop();this.lastSkip=null;this.lastAttempt=null;const a=this.current();
    if(!a||!this.consent()){this.say('blocked','未确认可编辑的本地原片；保持原片');return false;}
    const s={base:a,abort:new AbortController(),preview:null,plans:[],used:new Set(),declined:new Set(),scanUntil:Math.max(0,a.time-1),usedRanges:[],retryFrom:null,busy:false,applying:false,expectedSeek:null,timer:null};
    this.session=s;this.active=true;this.say('detecting','检测中 · 原片继续');
    try{
      const auth=await this.authorize(a,null,s.abort.signal);
      if(!this.currentSession(s)||!auth?.ok||!/^[0-9a-f]{64}$/.test(auth.receipt||'')||auth.media_id!==a.mediaId||auth.generation!==a.generation)throw Error('authority');
      s.receipt=auth.receipt;s.lastAuthorityCheck=performance.now();
      const scope={mediaId:a.mediaId,episodeId:a.episodeId,lineKey:a.lineKey,generation:a.generation,sourceReceipt:auth.receipt};
      s.context={scope,authorizedScope:scope,explicitEditConsent:true,sourceEditingAuthorityVerified:true,autoSkipOwnedFullScreenCard:true,finiteOriginalTimeline:true,seekable:true,alreadyEditedTimeline:false,duration:a.duration};
      this.beginVideoOnlyProof(s,auth);
      await this.ensurePreview(s);
      if(!this.currentSession(s))throw Error('scope');
      this.tick(s);
      return true;
    }catch{
      if(this.session===s){this.stop('未能确认本地解码/授权 · 保持原片');}
      return false;
    }
  }
  // Only already-authorized short owned raw clips can request the bounded
  // independent verified video-only FFprobe fact. No UI-state/empty-track guess.
  beginVideoOnlyProof(s,auth){
    if(typeof this.videoOnlyProof!=='function'||!auth?.source_id||!auth?.pack_generation||s.base.duration>120)return;
    const request=new AbortController(),abort=()=>request.abort();s.abort.signal.addEventListener('abort',abort,{once:true});
    const timeout=setTimeout(abort,14000);
    s.videoProofTask=Promise.resolve().then(()=>this.videoOnlyProof(s.base,s.receipt,request.signal)).then(res=>{
      if(this.currentSession(s)&&!request.signal.aborted)s.videoProof=ownedVisualCardRules.acceptOwnedVideoOnlyProof(s.context,s.base,auth,res);
      return s.videoProof||null;
    }).catch(()=>null).finally(()=>{clearTimeout(timeout);s.abort.signal.removeEventListener('abort',abort);s.videoProofTask=null;});
  }
  closePreview(s){
    const preview=s.preview;s.preview=null;
    if(preview){try{preview.pause();preview.removeAttribute('src');preview.load();}catch{}preview.remove();}
    s.previewSmall=s.previewOcr=s.previewSmallCtx=s.previewOcrCtx=s.preciseOcr=s.preciseOcrCtx=null;
  }
  async ensurePreview(s){
    if(!this.currentSession(s))throw Error('scope');if(s.preview)return s.preview;
    const a=s.base;
    const preview=document.createElement('video');
    // Keep a genuinely composited, tiny noninteractive decoder surface; frame
    // callback is mandatory and no frame is inferred from a seek event.
    preview.muted=true;preview.preload='auto';preview.playsInline=true;preview.setAttribute('aria-hidden','true');preview.tabIndex=-1;
    Object.assign(preview.style,{position:'fixed',left:'0',top:'0',width:'1px',height:'1px',opacity:'0.001',pointerEvents:'none',zIndex:'-1'});
    if(typeof preview.requestVideoFrameCallback!=='function')throw Error('unsupported decoded frame callback');
    s.preview=preview;document.body.appendChild(preview);preview.src=a.token;preview.load();
    await this.waitReady(preview,s.abort.signal);
    if(!this.currentSession(s)||Math.abs(preview.duration-a.duration)>.25)throw Error('timeline');
    s.previewSmall=document.createElement('canvas');s.previewSmall.width=160;s.previewSmall.height=96;
    s.previewSmallCtx=s.previewSmall.getContext('2d',{willReadFrequently:true});
    s.previewOcr=document.createElement('canvas');const w=Math.min(1024,preview.videoWidth);s.previewOcr.width=w;s.previewOcr.height=Math.min(720,Math.round(w*preview.videoHeight/preview.videoWidth));
    s.previewOcrCtx=s.previewOcr.getContext('2d');
    if(!s.previewSmallCtx||!s.previewOcrCtx)throw Error('pixels');
    return preview;
  }
  capturePreviewPixels(s,v,precise=false){
    s.previewSmallCtx.drawImage(v,0,0,160,96);const im=s.previewSmallCtx.getImageData(0,0,160,96);
    // Dense edge OCR may use higher-quality conventional interpolation of the
    // very same presented picture, not inferred text or a new video frame.
    // All geometry and dark/motion analysis still use the original small read.
    if(precise){
      if(!s.preciseOcr){
        const scale=Math.min(1.5,1280/v.videoWidth,720/v.videoHeight);
        const c=document.createElement('canvas');c.width=Math.max(32,Math.floor(v.videoWidth*scale));c.height=Math.max(32,Math.floor(v.videoHeight*scale));
        s.preciseOcr=c;s.preciseOcrCtx=c.getContext('2d');if(!s.preciseOcrCtx)throw Error('dense OCR pixels');
        s.preciseOcrCtx.imageSmoothingEnabled=true;s.preciseOcrCtx.imageSmoothingQuality='high';
      }
      s.preciseOcrCtx.drawImage(v,0,0,s.preciseOcr.width,s.preciseOcr.height);
      return {im,jpeg:s.preciseOcr.toDataURL('image/jpeg',.97)};
    }
    s.previewOcrCtx.drawImage(v,0,0,s.previewOcr.width,s.previewOcr.height);
    return {im,jpeg:s.previewOcr.toDataURL('image/jpeg',.83)};
  }
  waitReady(v,signal){return new Promise((resolve,reject)=>{
    let timer=null;
    const cleanup=()=>{clearTimeout(timer);v.removeEventListener('loadeddata',ready);v.removeEventListener('error',fail);signal.removeEventListener('abort',fail)};
    const ready=()=>{if(v.readyState>=2&&v.videoWidth>0&&Number.isFinite(v.duration)){cleanup();resolve()}};
    const fail=()=>{cleanup();reject(Error('preview not ready'))};
    if(signal.aborted)return fail();
    v.addEventListener('loadeddata',ready);v.addEventListener('error',fail,{once:true});signal.addEventListener('abort',fail,{once:true});timer=setTimeout(fail,5000);ready();
  });}
  frameAt(v,target,signal,previousSerial=-1,capture=null,expectedPtsUs=null){return new Promise((resolve,reject)=>{
    let id=null,timer=null,proof=null;
    const cleanup=()=>{clearTimeout(timer);if(id!=null)v.cancelVideoFrameCallback(id);signal.removeEventListener('abort',fail);v.removeEventListener('error',fail);v.removeEventListener('seeked',confirm)};
    const fail=()=>{cleanup();reject(Error('actual decoded frame unverified'))};
    const confirm=()=>{
      if(!signal.aborted&&proof&&!v.seeking&&v.readyState>=2&&v.videoWidth>0&&Math.abs(v.currentTime-target)<=(expectedPtsUs==null?.30:.05)){cleanup();resolve(proof);return true;}return false;
    };
    const onFrame=(_,m)=>{
      id=null;
      if(signal.aborted)return fail();
      if(Number.isFinite(m?.mediaTime)&&(expectedPtsUs==null?Math.abs(m.mediaTime-target)<=.23:Math.abs(Math.round(m.mediaTime*1e6)-expectedPtsUs)<=1200)&&Number.isSafeInteger(m.presentedFrames)&&m.presentedFrames>previousSerial){
        // Pixels are read synchronously inside the exact qualifying presented
        // frame callback, never after a different async seeked event.
        let pixels=null;try{pixels=capture?capture():null;}catch{return fail();}
        proof={time:m.mediaTime,serial:m.presentedFrames,pixels};
      }
      if(!confirm())id=v.requestVideoFrameCallback(onFrame);
    };
    if(signal.aborted)return fail();
    signal.addEventListener('abort',fail,{once:true});v.addEventListener('error',fail,{once:true});v.addEventListener('seeked',confirm);timer=setTimeout(fail,1800);
    // arm before the synchronous source seek so a paused target frame is not lost.
    id=v.requestVideoFrameCallback(onFrame);try{v.currentTime=target}catch{fail();}
  });}
  activeRect(im){
    const {width:w,height:h,data}=im,rows=new Uint16Array(h),cols=new Uint16Array(w);
    for(let y=0;y<h;y++)for(let x=0;x<w;x++){const p=(y*w+x)*4;if(Math.max(data[p],data[p+1],data[p+2])>=55){rows[y]++;cols[x]++;}}
    let y0=0,y1=h-1,x0=0,x1=w-1;while(y0<h&&rows[y0]<w*.12)y0++;while(y1>=0&&rows[y1]<w*.12)y1--;while(x0<w&&cols[x0]<h*.12)x0++;while(x1>=0&&cols[x1]<h*.12)x1--;
    return y0<y1&&x0<x1?{x0:x0/w,y0:y0/h,x1:(x1+1)/w,y1:(y1+1)/h}:null;
  }
  async scanWindow(s,from,to){
    if(!this.currentSession(s))return;
    const v=await this.ensurePreview(s),full={x0:0,y0:0,x1:1,y1:1},rows=[];let serial=-1,jpegBytes=0;
    const begin=performance.now();
    for(let t=Math.max(.08,from);t<to-.06&&rows.length<64;t+=.4){
      if(!this.currentSession(s)||performance.now()-begin>16000)return;
      const f=await this.frameAt(v,t,s.abort.signal,serial,()=>this.capturePreviewPixels(s,v));serial=f.serial;
      if(!this.currentSession(s)||!f.pixels)return;
      const {im,jpeg}=f.pixels;
      const gross=ownedVisualCardRules.measureOwnedCardPixels(im,im,[],full);
      jpegBytes+=jpeg.length;
      if(!gross||jpeg.length>1_450_000||jpegBytes>12*1024*1024)return;
      rows.push({t:f.time,serial:f.serial,im,jpeg,gross:gross.darkOutsideText});
    }
    // Cheap whole-picture darkness is only candidate scheduling. Never a cut.
    let start=0,ocrCount=0;const ocrDeadline=performance.now()+12000;
    const budget={extraFrames:0,serial,decodeUsedMs:performance.now()-begin,jpegBytes};
    const ocrOne=async row=>{
      if(!this.currentSession(s)||++ocrCount>42||performance.now()>=ocrDeadline)return false;
      const pending=new AbortController(),stop=()=>pending.abort();s.abort.signal.addEventListener('abort',stop,{once:true});
      const timeout=setTimeout(stop,Math.min(4500,Math.max(1,ocrDeadline-performance.now())));
      let response=null;try{response=await this.ocr(s.base,s.receipt,row.jpeg,pending.signal);}catch{}
      finally{clearTimeout(timeout);s.abort.signal.removeEventListener('abort',stop);}
      if(!this.currentSession(s)||!response?.ok||response.receipt!==s.receipt||response.generation!==s.base.generation||!Array.isArray(response.lines))return false;
      row.lines=response.lines;return true;
    };
    while(start<rows.length){
      if(!this.currentSession(s))return;
      if(rows[start].gross<.68){start++;continue;}
      let end=start+1;while(end<rows.length&&rows[end].gross>=.68)end++;
      if(end-start>=4&&end+2>=rows.length&&start>=3&&end-start<60){
        // A boundary outside the scanned window cannot authorize a seek.
        // Keep the known early boundary for one later overlapping lookahead.
        s.retryFrom=Math.max(0,rows[start-3].t);
      }
      if(end-start>=5&&start>=3&&end+2<rows.length&&end-start<=76){
        const group=rows.slice(start-3,end+3),evidence=[];let bad=false;
        // Actual unmodified nonblack boundaries must prove broad active image.
        const edgeRows=[rows[start-2],rows[start-1],rows[end],rows[end+1]];
        if(!edgeRows.every(x=>{const r=this.activeRect(x.im);return r&&(r.x1-r.x0)*(r.y1-r.y0)>=.90;})){start=end;continue;}
        for(const row of group){
          if(!this.currentSession(s))return;
          if(!await ocrOne(row)){bad=true;break;}
        }
        if(!bad){
          for(let k=0;k<group.length;k++){
            const x=group[k];const adjacent=[group[k-1],group[k+1]].filter(Boolean);
            const key=JSON.stringify(x.lines.map(b=>String(b.text).normalize('NFKC').replace(/\s+/gu,'')));
            // Same OCR neighbors prove static card geometry at a transition.
            const same=adjacent.filter(y=>JSON.stringify(y.lines.map(b=>String(b.text).normalize('NFKC').replace(/\s+/gu,'')))===key);
            const choices=(x.gross>=.68&&same.length?same:adjacent).map(y=>ownedVisualCardRules.measureOwnedCardPixels(x.im,y.im,x.lines,full)).filter(Boolean);
            if(!choices.length){bad=true;break;}
            const metric=choices.reduce((a,b)=>x.gross>=.68?(a.motionOutsideText<=b.motionOutsideText?a:b):(a.motionOutsideText>=b.motionOutsideText?a:b));
            evidence.push({...metric,scope:s.context.scope,t:x.t,serial:x.serial,decodedPresented:true,originalTimeline:true,ocrComplete:true,activeImageMeasured:true,lines:x.lines});
          }
        }
        if(!bad){
          const coarse=ownedVisualCardRules.planOwnedVisualCards(s.context,evidence);
          if(coarse.accepted){
            // Exact endpoints are an optional, strictly stronger bounded proof.
            // Failure never changes the original conservative accepted interval.
            const plan=await this.refineCardBoundaries(s,coarse,group,full,budget,ocrOne,ocrDeadline);
            if(!this.currentSession(s))return;
            s.plans.push(plan);if(s.plans.length>8)s.plans.shift();
            const it=plan.intervals[0];
            this.say('candidate',it.precision?'有证逐帧边界 · 原始 '+it.start.toFixed(3)+'–'+it.end.toFixed(3)+' 秒':'有证候选 · 原始 '+it.start.toFixed(1)+'–'+it.end.toFixed(1)+' 秒');
          }
        }
      }
      start=end;
    }
  }
  async refineCardBoundaries(s,coarse,group,full,budget,ocrOne,deadline){
    if(!this.currentSession(s)||s.base.duration>120)return coarse;
    try{
      if(!s.videoProof&&s.videoProofTask&&performance.now()<deadline){
        let timeout;try{await Promise.race([s.videoProofTask,new Promise(r=>{timeout=setTimeout(r,Math.min(900,Math.max(1,deadline-performance.now())))})]);}finally{clearTimeout(timeout);}
      }
      const proof=s.videoProof,targets=ownedVisualCardRules.ownedCardBoundaryTargets(s.context,coarse,proof);
      if(!targets||budget.extraFrames+targets.head.length+targets.tail.length>16)return coarse;
      const x=coarse.intervals[0],entry=group.findIndex(row=>row.serial===x.entrySerial),exit=group.findIndex(row=>row.serial===x.exitSerial);
      const first=group.find(row=>row.serial===x.firstSerial),last=group.find(row=>row.serial===x.lastSerial);
      if(entry<1||exit<0||exit+1>=group.length||!first||!last)return coarse;
      const refined=[];
      for(const [section,pts] of [['head',targets.head],['tail',targets.tail]])for(const us of pts){
        if(!this.currentSession(s)||performance.now()>=deadline||budget.decodeUsedMs>=16000||budget.extraFrames>=16)return coarse;
        budget.extraFrames++;
        const i=proof.pts.indexOf(us),next=proof.pts[i+1];if(i<0||!Number.isSafeInteger(next))return coarse;
        const cursor=us/1e6+Math.min(.004,(next-us)/4e6),started=performance.now();
        const f=await this.frameAt(s.preview,cursor,s.abort.signal,budget.serial,()=>this.capturePreviewPixels(s,s.preview,true),us);
        budget.decodeUsedMs+=performance.now()-started;if(budget.decodeUsedMs>16000||!f.pixels||!this.currentSession(s))return coarse;
        budget.serial=f.serial;const {im,jpeg}=f.pixels;budget.jpegBytes+=jpeg.length;
        if(jpeg.length>1450000||budget.jpegBytes>12*1024*1024)return coarse;
        const row={im,jpeg,t:f.time,serial:f.serial};if(!await ocrOne(row))return coarse;
        const gross=ownedVisualCardRules.measureOwnedCardPixels(im,im,[],full);if(!gross)return coarse;
        // A normal frame cannot 'prove motion' by comparison only with black
        // content; use previously verified ordinary pictures on the same side.
        const dark=gross.darkOutsideText>=.68;
        if(!dark){const r=this.activeRect(im);if(!r||(r.x1-r.x0)*(r.y1-r.y0)<.90)return coarse;}
        const refs=dark?[section==='head'?first:last]:(section==='head'?[group[entry-1],group[entry]]:[group[exit],group[exit+1]]);
        const metrics=refs.map(r=>ownedVisualCardRules.measureOwnedCardPixels(im,r.im,row.lines,full)).filter(Boolean);
        if(!metrics.length)return coarse;
        const metric=metrics.reduce((a,b)=>dark?(a.motionOutsideText<=b.motionOutsideText?a:b):(a.motionOutsideText>=b.motionOutsideText?a:b));
        refined.push({...metric,scope:s.context.scope,t:row.t,serial:row.serial,decodedPresented:true,originalTimeline:true,ocrComplete:true,activeImageMeasured:true,lines:row.lines});
      }
      return this.currentSession(s)?ownedVisualCardRules.refineOwnedVisualCardPlan(s.context,coarse,proof,refined):coarse;
    }catch{return coarse;}
  }
  fallbackPrecisePlan(s,plan){
    const i=s.plans.indexOf(plan);if(i>=0)s.plans[i]=ownedVisualCardRules.conservativeOwnedCardPlan(plan);
  }
  currentMainFrame(s){const f=s.latestMainFrame;return f&&performance.now()-f.at<=250?f.time:null;}
  actualPriorNormal(s,plan){const a=s.priorNormalFrames?.get(plan),f=s.latestMainFrame;return a&&f&&a.serial<f.serial&&a.time<f.time?a.time:null;}
  armPreciseMainFrame(s){
    if(s.mainFrameId!=null||typeof this.video.requestVideoFrameCallback!=='function')return;
    const next=(_,m)=>{
      s.mainFrameId=null;const a=this.currentSession(s);if(!a)return;
      if(Number.isFinite(m?.mediaTime)&&Number.isSafeInteger(m.presentedFrames))s.latestMainFrame={time:m.mediaTime,serial:m.presentedFrames,at:performance.now()};
      let relevant=false;
      for(const plan of s.plans){
        const x=plan.intervals[0];if(!x?.precision||a.time<x.start-1||a.time>=x.end)continue;
        relevant=true;if(a.paused||this.video.seeking||s.applying)continue;
        if(s.latestMainFrame&&Number.isFinite(m?.mediaTime)&&Math.abs(Math.round(m.mediaTime*1e6)-x.precision.priorNormalUs)<=1200){
          (s.priorNormalFrames??=new Map()).set(plan,{time:m.mediaTime,serial:m.presentedFrames});
        }
        const proposal=ownedVisualCardRules.proposeOwnedCardSeek(s.context,plan,a.time,{usedKeys:[...s.used],declinedKeys:[...s.declined],actualFrameTime:this.currentMainFrame(s),actualPriorNormalTime:this.actualPriorNormal(s,plan)});
        if(proposal){this.tryApply(s,plan,proposal).catch(()=>{});break;}
      }
      if(relevant&&this.currentSession(s)&&!a.paused)s.mainFrameId=this.video.requestVideoFrameCallback(next);
    };
    s.mainFrameId=this.video.requestVideoFrameCallback(next);
  }
  async tick(s){
    if(s.preciseHold){
      if(this.samePendingPrecision(s,s.preciseHold)){s.timer=setTimeout(()=>this.tick(s),180);return;}
      if(this.session===s)this.stop('本片授权/线路已变化 · 已停止，返回原片',{restorePendingPrecision:true});return;
    }
    if(!this.currentSession(s)){if(this.session===s)this.stop('本片授权/线路已变化 · 保持原片');return;}
    const now=this.currentSession(s);
    if(!now.paused&&!this.video.seeking&&!s.applying){
      for(const plan of s.plans){
        const edge=plan.intervals[0]?.precision;
        if(edge){
          const x=plan.intervals[0];if(now.time>=x.start-.8&&now.time<x.end){
            this.armPreciseMainFrame(s);
            // If actual main-frame evidence is unavailable well inside the old
            // conservative range, only that already-proved fallback may run.
            const coarse=ownedVisualCardRules.conservativeOwnedCardPlan(plan);
            if(now.time>=coarse.intervals[0].start+.3&&(this.currentMainFrame(s)==null||this.actualPriorNormal(s,plan)==null))this.fallbackPrecisePlan(s,plan);
          }
          continue;
        }
        const proposal=ownedVisualCardRules.proposeOwnedCardSeek(s.context,plan,now.time,{usedKeys:[...s.used],declinedKeys:[...s.declined]});
        if(proposal){await this.tryApply(s,plan,proposal);break;}
      }
    }
    if(!this.currentSession(s))return;
    const cur=this.currentSession(s);
    if(!s.renewing&&performance.now()-(s.lastAuthorityCheck||0)>30000){
      s.renewing=true;s.lastAuthorityCheck=performance.now();
      this.authorize(s.base,s.receipt,s.abort.signal).then(v=>{if(this.session===s&&(!v?.ok||v.receipt!==s.receipt))this.stop('本次本地权限已过期 · 保持原片');})
        .catch(()=>{if(this.session===s)this.stop('无法确认本地权限 · 保持原片');}).finally(()=>{s.renewing=false;});
    }
    if(!s.busy&&s.scanUntil<cur.time+8&&s.scanUntil<cur.duration-.1&&!document.hidden){
      s.busy=true;const from=s.retryFrom!=null&&cur.time-s.retryFrom<25?s.retryFrom:Math.max(0,Math.max(cur.time-1.2,s.scanUntil-2));
      s.retryFrom=null;const to=Math.min(cur.duration,Math.max(cur.time+24,from+2));
      this.scanWindow(s,from,to).then(()=>{if(this.currentSession(s)){s.scanUntil=to;if(!s.plans.length)this.say('detecting','检测中 · 未达门槛，保持原片');}})
        .catch(()=>{if(this.session===s)this.stop('无法验证实际解码或 OCR · 保持原片');})
        .finally(()=>{s.busy=false;this.closePreview(s);});
    }
    if(this.session===s)s.timer=setTimeout(()=>this.tick(s),180);
  }
  async tryApply(s,plan,p){
    if(s.applying)return;s.applying=true;
    try{
      if(s.used.has(p.key))return;
      const a=this.currentSession(s);if(!a||a.paused||this.video.seeking)return;
      const verified=await this.authorize(s.base,s.receipt,s.abort.signal);
      const now=this.currentSession(s);
      if(!now||now.paused||this.video.seeking)return;
      if(!verified?.ok||verified.receipt!==s.receipt){this.stop('当前素材权限已失效 · 保持原片');return;}
      const precise=plan.intervals[0]?.precision;
      if(precise&&(verified.source_id!==precise.sourceId||verified.pack_generation!==precise.packGeneration||verified.media_id!==s.base.mediaId||verified.generation!==s.base.generation||!s.videoProof||now.width!==precise.width||now.height!==precise.height||now.presentationEligible===false||!Number.isFinite(this.video.playbackRate)||this.video.playbackRate<=0)){
        this.fallbackPrecisePlan(s,plan);return;
      }
      const proposal=ownedVisualCardRules.proposeOwnedCardSeek(s.context,plan,now.time,{usedKeys:[...s.used],declinedKeys:[...s.declined],actualFrameTime:precise?this.currentMainFrame(s):null,actualPriorNormalTime:precise?this.actualPriorNormal(s,plan):null});
      if(!proposal||proposal.key!==p.key)return;
      const interval=plan.intervals.find(x=>x.firstSerial===JSON.parse(p.key)[2]&&x.lastSerial===JSON.parse(p.key)[3]);
      if(!interval||s.usedRanges.some(x=>x.start<interval.end&&x.end>interval.start)){s.used.add(proposal.key);return;}
      const total=s.usedRanges.reduce((n,x)=>n+x.end-x.start,0)+interval.end-interval.start;
      if(total>s.context.duration*.10||total>90||s.usedRanges.length>=8){this.stop('触发本片完整性保护 · 保持原片');return;}
      s.usedRanges.push({start:interval.start,end:interval.end});
      // One attempt only. A user seeking back is never overridden.
      s.used.add(proposal.key);s.expectedSeek={to:proposal.to,until:performance.now()+2500};
      this.lastAttempt={...proposal,base:s.base};
      this.say('candidate','正在确认跳转后的真实原片帧（可恢复）…');
      if(precise){
        const held=await this.seekPreciseWhilePaused(s,proposal,precise);
        if(!held||!this.currentSession(s))return;
      }else{
        await this.seek(proposal.to);
        const f=await this.confirmMainFrame(s,proposal.to);
        if(!this.currentSession(s)||!f){if(this.session===s)this.say('error','跳转未确认 · 可恢复原片');return;}
      }
      this.lastSkip={...proposal,base:s.base};
      this.say('skipped',precise?'已跳过 · 首正常帧 '+proposal.to.toFixed(3)+' 秒（可恢复）':'已跳过 · 原始 '+proposal.from.toFixed(1)+'–'+proposal.to.toFixed(1)+' 秒（可恢复）');
    }catch{
      if(this.session===s){if(s.preciseHold)this.stop('逐帧跳转未确认 · 已停止并返回原片',{restorePendingPrecision:true});else this.say('error','跳转未确认 · 保持原片可控');}
    }finally{s.applying=false;s.expectedSeek=null;}
  }
  async seekPreciseWhilePaused(s,proposal,precise){
    const playing=this.currentSession(s),v=this.video;
    if(!playing||playing.paused||v.paused||playing.presentationEligible===false||!Number.isFinite(v.playbackRate)||v.playbackRate<=0||!Number.isSafeInteger(s.latestMainFrame?.serial))return false;
    const hold={from:proposal.from,target:proposal.to,rate:v.playbackRate,minSerial:s.latestMainFrame.serial,cancelled:false,resumeIssued:false,listeners:null};s.preciseHold=hold;
    const cancel=(text,restore=true)=>{if(this.session===s&&s.preciseHold===hold)this.stop(text,{restorePendingPrecision:restore});};
    const externalPlay=()=>{if(!hold.resumeIssued&&this.session===s&&s.preciseHold===hold)this.stop('用户播放控制 · 已撤销自动跳过，返回原片',{restorePendingPrecision:true,preserveCurrentPlayState:true});};
    const externalPause=()=>{if(hold.resumeIssued&&v.paused)cancel('用户暂停 · 已撤销自动跳过，返回原片');};
    const rateChanged=()=>{if(v.playbackRate!==hold.rate)cancel('播放速度已变化 · 已停止自动跳过，返回原片');};
    hold.listeners=[['play',externalPlay],['pause',externalPause],['ratechange',rateChanged]];
    for(const [e,fn] of hold.listeners)v.addEventListener(e,fn);
    // Covers a stalled seek, ACK, reauthorization or play promise. A stopped
    // hold never issues a new automatic play, and pauses before raw rollback.
    hold.timer=setTimeout(()=>cancel('逐帧跳转超时 · 已停止并返回原片'),3600);
    try{this.playbackUi?.();}catch{}
    let confirmed=false,resumed=false;
    try{
      // The previous normal picture and actual first owned-card presentation
      // were already observed. Hold this same video only for the exact seek
      // so a playing decoder cannot race past the first normal target frame.
      v.pause();if(!v.paused||!this.samePendingPrecision(s,hold))throw Error('pause not confirmed');
      const exactFrame=this.confirmPreciseMainFrame(s,precise.firstNormalUs,hold);
      await this.seek(proposal.to,hold);
      confirmed=await exactFrame;
      if(!confirmed||!this.samePendingPrecision(s,hold)||!v.paused)throw Error('first normal frame not confirmed');
      // Reauthorize again while paused, before any automatic play. User
      // toggle/seek/OFF/route/revoke or changed rate/source/pack wins.
      const renewed=await this.authorize(s.base,s.receipt,s.abort.signal),current=this.currentSession(s);
      if(!this.samePendingPrecision(s,hold)||!current||!v.paused||v.playbackRate!==hold.rate||current.presentationEligible===false||
        current.width!==precise.width||current.height!==precise.height||Math.abs(current.time-hold.target)>.01||!renewed?.ok||renewed.receipt!==s.receipt||
        renewed.media_id!==s.base.mediaId||renewed.generation!==s.base.generation||renewed.source_id!==precise.sourceId||renewed.pack_generation!==precise.packGeneration)
        throw Error('play intent or authority changed');
      hold.resumeIssued=true;
      await v.play();
      resumed=Boolean(this.samePendingPrecision(s,hold)&&this.currentSession(s)&&!v.paused&&v.playbackRate===hold.rate);
      if(!resumed)throw Error('resume not verified');
      return true;
    }catch{
      if(this.session===s&&s.preciseHold===hold)cancel(confirmed?'逐帧恢复播放未确认 · 已停止并返回原片':'首正常帧未确认 · 已停止并返回原片');
      return false;
    }finally{
      if(this.session===s&&s.preciseHold===hold){this.detachPreciseHold(s,hold);try{this.playbackUi?.();}catch{}}
    }
  }
  confirmPreciseMainFrame(s,targetUs,hold=null){return new Promise(resolve=>{
    let id=null,proof=false,settled=false;const v=this.video,target=targetUs/1e6;
    const done=x=>{if(settled)return;settled=true;clearTimeout(timer);if(id!=null)v.cancelVideoFrameCallback(id);v.removeEventListener('seeked',confirm);s.abort.signal.removeEventListener('abort',abort);resolve(x);};
    const abort=()=>done(null),timer=setTimeout(abort,1900);
    const confirm=()=>{const a=this.currentSession(s);if(hold?!this.samePendingPrecision(s,hold):!a)return done(null);if(proof&&a&&!v.seeking&&(!hold||v.paused)&&v.readyState>=2&&v.videoWidth>0&&a.time>=target-.002&&a.time<=target+(hold ? .04 : .14))done(true);};
    const seen=(_,m)=>{
      id=null;if(hold?!this.samePendingPrecision(s,hold):!this.currentSession(s))return done(null);
      if(Number.isFinite(m?.mediaTime)&&Number.isSafeInteger(m.presentedFrames)&&(!hold||(v.paused&&m.presentedFrames>hold.minSerial))){
        const us=Math.round(m.mediaTime*1e6);if(Math.abs(us-targetUs)<=1200)proof=true;
        // Once playback has presented a later normal PTS without observing the
        // first one, this exact seam was not demonstrated. Fail closed.
        else if(us>targetUs+1200&&!proof)return done(null);
      }
      confirm();if(!settled)id=v.requestVideoFrameCallback(seen);
    };
    if(s.abort.signal.aborted)return done(null);s.abort.signal.addEventListener('abort',abort,{once:true});v.addEventListener('seeked',confirm);id=v.requestVideoFrameCallback(seen);
  });}
  confirmMainFrame(s,target){return new Promise(resolve=>{
    let id=null;const v=this.video;
    const done=x=>{clearTimeout(timer);if(id!=null)v.cancelVideoFrameCallback(id);s.abort.signal.removeEventListener('abort',abort);resolve(x)};
    const abort=()=>done(null);
    const timer=setTimeout(abort,1900);
    s.abort.signal.addEventListener('abort',abort,{once:true});
    const seen=(_,m)=>{
      id=null;const a=this.currentSession(s);
      if(!a)return done(null);
      if(!v.seeking&&v.readyState>=2&&v.videoWidth>0&&Number.isFinite(m?.mediaTime)&&Math.abs(m.mediaTime-target)<=.45&&Math.abs(a.time-target)<=.55&&Math.abs(a.time-m.mediaTime)<.45)return done(true);
      id=v.requestVideoFrameCallback(seen);
    };id=v.requestVideoFrameCallback(seen);
  });}
  onMainSeeking(){
    const s=this.session;if(!s)return;
    const expect=s.expectedSeek;
    if(expect&&performance.now()<=expect.until&&Math.abs(this.video.currentTime-expect.to)<(s.preciseHold ? .006 : .30))return;
    this.progressEpoch++;this.stop('用户重新定位 · 已停止自动跳过');
  }
  async keepOriginal(){
    const last=this.lastAttempt||this.lastSkip,a=this.current()||(this.isPreciseHolding()?this.pendingSource():null),canReplay=last&&this.same(last.base,a);
    this.stop('已停止 · 当前原片');this.lastSkip=null;this.lastAttempt=null;
    if(canReplay)await this.seek(last.from);
  }
}
