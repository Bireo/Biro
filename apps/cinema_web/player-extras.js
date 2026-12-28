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

async function defaultApiGet(path) {
  const res = await fetch(path);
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

  attachVideo(videoEl) {
    this.detachVideo();
    this.videoEl = videoEl || null;
    if (!this.videoEl) return;

    this._onTimeUpdate = () => {
      if (!this.videoEl) return;
      this.sync(this.videoEl.currentTime || 0, false);
    };
    this._onSeeked = () => {
      if (!this.videoEl) return;
      this.sync(this.videoEl.currentTime || 0, true);
    };
    this.videoEl.addEventListener('timeupdate', this._onTimeUpdate);
    this.videoEl.addEventListener('seeked', this._onSeeked);

    const loop = () => {
      if (this.videoEl && !this.videoEl.paused && this.prefs.enabled && this.cues.length) {
        this.sync(this.videoEl.currentTime || 0, false);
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
    }
    if (!isCurrent() || !this.tracks.includes(track)) return null;
    if (this._selectionAbort === controller) this._selectionAbort = null;
    this.cues = parseWebVttCues(vttText);
    this.activeTrackId = track.id;
    this.prefs.enabled = true;
    this._savePrefs();
    this._lastRenderedKey = '';
    this.sync(this.videoEl?.currentTime ?? Math.max(0, this._lastVideoTime), true);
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
    this.sync(this.videoEl?.currentTime ?? Math.max(0, this._lastVideoTime), true);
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

    if (cueSig === this._lastRenderedKey) return;
    this._lastRenderedKey = cueSig;

    layer.dataset.subSize = this.prefs.size;
    layer.dataset.subPos = this.prefs.position;

    if (!activeCues.length) {
      layer.innerHTML = '';
      layer.classList.add('empty');
      return;
    }

    layer.classList.remove('empty');
    layer.style.bottom = SUB_POS_BOTTOM[this.prefs.position] || SUB_POS_BOTTOM.low;
    layer.style.fontSize = SUB_SIZE_PX[this.prefs.size] || SUB_SIZE_PX.md;

    layer.innerHTML = activeCues
      .map((cue) => `<span class="cinema-sub-cue">${cue.html}</span>`)
      .join('');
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

  async probeForStream(proxyUrl, hls = null, videoEl = null) {
    const generation = ++this._probeGeneration;
    const tokenPrefix = extractMediaTokenPrefix(proxyUrl);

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
    if (tokenPrefix) {
      try {
        const res = await this.apiGet(`${tokenPrefix}/tracks`);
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
        // Non-fatal: stream may be plain HLS or FFmpeg probe unavailable.
      }
    }

    if (generation !== this._probeGeneration) return null;
    this.tokenPrefix = tokenPrefix;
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
    const currentActive = this.audioTracks.find((t) => t.active) || this.audioTracks[0] || null;
    this.activeAudioId = currentActive ? currentActive.id : null;
    this._emitChange();

    return {
      audioTracks: this.audioTracks,
      subtitleTracks: this.subtitleTracks,
      tokenPrefix,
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
      const aid = track.trackOrder ?? (Number.isInteger(track.hlsIndex) ? track.hlsIndex + 1 : 1);
      const res = nativeMpvRemote?.setAudioTrack
        ? await nativeMpvRemote.setAudioTrack(aid)
        : await this.apiPost('/api/native-player/command', {
            command: ['set_property', 'aid', aid],
          });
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
      tokenPrefix: this.tokenPrefix,
    };
  }

  clear() {
    this._probeGeneration += 1;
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
    this.activeVf = [];
    this.activeShaders = [];
    this.tracks = [];
    this.activeAid = null;
    this.activeSid = null;
    this.runtime = null;
    this._runtimeGeneration = 0;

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

  getDisplayTime() {
    if (!this.active || !this.running) return this.timePos;
    if (this.paused || !this._lastSyncPerfMs) return this.timePos;
    const elapsedSec = Math.max(0, (performance.now() - this._lastSyncPerfMs) / 1000);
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
  } = {}) {
    this._runtimeGeneration += 1;
    this.runtime = null;
    this.hwdecCurrent = '';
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
    this._lastSyncPerfMs = typeof performance !== 'undefined' ? performance.now() : 0;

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

    this._schedulePoll(this.embedded ? 180 : 200);
    this._emitState();
  }

  stop() {
    this._runtimeGeneration += 1;
    this.runtime = null;
    this.hwdecCurrent = '';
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
    let res;
    try { res = await this.apiPost('/api/native-player/command', { command }); }
    catch (error) { res = { ok: false, error: String(error?.message || error) }; }
    if (generation !== this._runtimeGeneration) return { ok: false, stale: true };
    if (!commandSucceeded(res)) {
      this.runtime = null;
      this._emitState();
    }
    return res;
  }

  async togglePause() {
    const nowTime = this.getDisplayTime();
    const paused = !this.paused;
    const res = await this.sendCommand(['set_property', 'pause', paused]);
    if (commandSucceeded(res)) {
      this.timePos = nowTime;
      this._lastSyncPerfMs = typeof performance !== 'undefined' ? performance.now() : 0;
      this.paused = paused;
      const bar = this._getBarEl();
      if (bar && !this.embedded) this._updateBarUi(bar);
      this._emitState();
    }
    this._schedulePoll(this.embedded ? 160 : 300);
    return res;
  }

  async seekRelative(deltaSec) {
    const delta = Number(deltaSec) || 0;
    const next = Math.max(0, this.getDisplayTime() + delta);
    const res = await this.sendCommand(['seek', delta, 'relative']);
    if (commandSucceeded(res)) {
      this.timePos = this.duration > 0 ? Math.min(this.duration, next) : next;
      this._lastSyncPerfMs = typeof performance !== 'undefined' ? performance.now() : 0;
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
      this._lastSyncPerfMs = typeof performance !== 'undefined' ? performance.now() : 0;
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
      this._lastSyncPerfMs = typeof performance !== 'undefined' ? performance.now() : 0;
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

  async hotUpdate(payload) {
    const generation = this._runtimeGeneration;
    this.runtime = null;
    const res = await this.apiPost('/api/native-player/hot-update', payload || {});
    if (generation !== this._runtimeGeneration) return { ok: false, stale: true };
    if (res?.ok && res?.session) {
      this.session = res.session;
      this._emitState();
    }
    return res;
  }

  async setAudioTrack(id) {
    const val = id === 'no' ? 'no' : Number(id) || id;
    const res = await this.sendCommand(['set_property', 'aid', val]);
    if (commandSucceeded(res)) this.activeAid = val;
    this._schedulePoll(400);
    return res;
  }

  async setSubtitleTrack(id) {
    const val = id === 'no' || id === 'off' ? 'no' : Number(id) || id;
    const res = await this.sendCommand(['set_property', 'sid', val]);
    if (commandSucceeded(res)) this.activeSid = val;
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
    this._schedulePoll(450);
    return res;
  }

  async stopNativePlayer() {
    const snapshot = {
      timePos: this.timePos,
      duration: this.duration,
      title: this.title,
      reason: 'user_stop',
    };
    if (snapshot.timePos > 0 && this.onSyncProgress) {
      try {
        this.onSyncProgress(snapshot.timePos, snapshot.duration);
      } catch {
        // non-fatal
      }
    }
    this.stop();
    try {
      await this.apiPost('/api/native-player/stop', {});
    } catch {
      // non-fatal if mpv already closed
    }
    if (this.onStopped) {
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
    const ms = delayMs != null ? delayMs : (this.embedded ? this.embeddedPollIntervalMs : this.pollIntervalMs);
    if (this._pollTimer) clearTimeout(this._pollTimer);
    this._pollTimer = setTimeout(() => {
      this._pollOnce();
    }, ms);
  }

  async _pollOnce() {
    if (!this.active || this._polling) return;
    this._polling = true;
    const generation = this._runtimeGeneration;
    try {
      const res = await this.apiGet('/api/native-player/live');
      if (!this.active || generation !== this._runtimeGeneration) return;
      if (res?.ok === false) {
        this.runtime = null;
        this._lastSyncPerfMs = 0;
        this._emitState();
        return;
      }

      const data = res?.live || res?.status || res || {};
      this.runtime = data.runtime && typeof data.runtime === 'object' ? { ...data.runtime } : null;
      const running = Boolean(data.running ?? res?.running);

      if (!running) {
        const snapshot = {
          timePos: Number(data.time_pos ?? this.timePos) || this.timePos,
          duration: Number(data.duration ?? this.duration) || this.duration,
          title: String(data.title || this.title || ''),
          reason: 'exited',
        };
        if (snapshot.timePos > 0 && this.onSyncProgress) {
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
      if (data.session) this.session = data.session;
      if (data.title) this.title = String(data.title);
      if (data.time_pos != null && Number.isFinite(Number(data.time_pos))) {
        this.timePos = Math.max(0, Number(data.time_pos));
        this._lastSyncPerfMs = typeof performance !== 'undefined' ? performance.now() : 0;
      }
      if (data.duration != null && Number.isFinite(Number(data.duration)) && Number(data.duration) > 0) {
        this.duration = Math.max(0, Number(data.duration));
      }
      if (typeof data.pause === 'boolean') this.paused = data.pause;
      else if (typeof data.paused === 'boolean') this.paused = data.paused;
      if (data.speed != null && Number.isFinite(Number(data.speed))) this.speed = Number(data.speed);
      if (data.volume != null && Number.isFinite(Number(data.volume))) this.volume = Number(data.volume);
      if (typeof data.muted === 'boolean') this.muted = data.muted;
      if (data.video_w != null && Number.isFinite(Number(data.video_w))) this.videoW = Number(data.video_w);
      if (data.video_h != null && Number.isFinite(Number(data.video_h))) this.videoH = Number(data.video_h);
      if (data.video_out_w != null && Number.isFinite(Number(data.video_out_w))) this.outW = Number(data.video_out_w);
      if (data.video_out_h != null && Number.isFinite(Number(data.video_out_h))) this.outH = Number(data.video_out_h);
      if (data.fps != null && Number.isFinite(Number(data.fps))) this.fps = Math.round(Number(data.fps));
      if (typeof data.hwdec_current === 'string') this.hwdecCurrent = data.hwdec_current;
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
        this.timePos > 0 &&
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
    } catch {
      // IPC loss invalidates evidence; retain last reported position, do not extrapolate it.
      if (generation === this._runtimeGeneration) {
        this.runtime = null;
        this._lastSyncPerfMs = 0;
        this._emitState();
      }
    } finally {
      this._polling = false;
      if (this.active) this._schedulePoll();
    }
  }

  _ensureBarUi(bar) {
    if (this._barWired && bar.dataset.mpvBound === '1') return;

    // If HTML already provides declarative slots, reuse them; otherwise render a compact control bar.
    if (!bar.querySelector('[data-mpv-action]')) {
      bar.innerHTML = `
        <div class="mpv-bar-meta">
          <span class="mpv-bar-badge">mpv 原生硬解</span>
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

  _renderBanner(handoff) {
    const banner = this._getBannerEl();
    if (!banner) return;

    const posText = handoff.position_sec > 0 ? ` · 进度 ${formatClock(handoff.position_sec)}` : '';
    banner.innerHTML = `
      <div class="handoff-info">
        <div class="handoff-from">来自 ${escapeHtml(handoff.from_device)}${escapeHtml(posText)}</div>
        <div class="handoff-title">${escapeHtml(handoff.title)}</div>
      </div>
      <div class="handoff-actions">
        <button type="button" class="handoff-btn primary" data-handoff-act="accept">立即接续播放</button>
        <button type="button" class="handoff-btn ghost" data-handoff-act="ignore">忽略</button>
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
    const payload = {
      hw_decoder: ctx.hwDecoder || (isNative && m.confirmed === true ? m.hwdec_current : null) || null,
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
