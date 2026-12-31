// Smooth 60/120fps Canvas Danmaku (Bullet Comments) Engine — Local Playback & Filtering Only
// Supports display type toggles (scroll/top/bottom), 5-axis typography/density/speed controls,
// local keyword blocklist, and instant clear-screen.

export class DanmakuOverlay {
  constructor(canvas, video) {
    this.canvas = canvas;
    this.ctx = canvas.getContext('2d');
    this.video = video;
    this.enabled = true;
    this.suspended = false;
    this.opacity = 0.80;
    this.fontSize = 18;
    this.areaRatio = 0.40; // 0.20 .. 1.00
    this.speedScale = 1.0; // 0.60 .. 1.80
    this.density = 0.70;   // 0.20 .. 1.00
    this.showScroll = true;
    this.showTop = true;
    this.showBottom = true;
    this.blockWords = [];
    this.pool = [];
    this.active = [];
    this.sentIdx = new Set();
    this.cursor = 0;
    this.lastMediaTime = null;
    this.widthCache = new Map();
    this.spriteCache = new Map();
    this._spriteBucket = '';
    this._dirty = false;
    this.rafId = null;
    this.lastTs = 0;
    this._timeProvider = null;
  }

  setTimeProvider(fn) {
    this._timeProvider = typeof fn === 'function' ? fn : null;
  }

  load(items) {
    this.pool = (Array.isArray(items) ? items : [])
      .filter(item => Number.isFinite(item?.time_sec) && item.time_sec >= 0)
      .slice().sort((a, b) => a.time_sec - b.time_sec);
    this.active = [];
    this.sentIdx.clear();
    this.cursor = 0;
    this.lastMediaTime = null;
    this.widthCache.clear();
    this.spriteCache.clear();
  }

  _lowerBound(sec) {
    let lo = 0;
    let hi = this.pool.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (this.pool[mid].time_sec < sec) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }

  seekTo(sec) {
    const t = Math.max(0, Number(sec) || 0);
    this.active = [];
    this.sentIdx.clear();
    this.cursor = this._lowerBound(Math.max(0, t - 2));
    this.lastMediaTime = t;
  }

  _measureText(text) {
    const key = this.ctx.font + '|' + text;
    if (this.widthCache.has(key)) return this.widthCache.get(key);
    const width = this.ctx.measureText(text).width;
    if (this.widthCache.size >= 1024) this.widthCache.delete(this.widthCache.keys().next().value);
    this.widthCache.set(key, width);
    return width;
  }

  setComments(items) {
    const normalized = Array.isArray(items)
      ? items
          .map((item) => {
            if (!item || typeof item !== 'object') return null;
            const text = String(item.text ?? item.content ?? '').trim().slice(0, 500);
            if (!text) return null;
            const timeSec = Number(item.time_sec ?? item.time ?? item.t ?? 0);
            return {
              time_sec: Number.isFinite(timeSec) && timeSec >= 0 ? timeSec : 0,
              text,
              color: item.color || '#F5F7FA',
              kind: item.kind ?? item.type ?? item.mode ?? 'scroll',
            };
          })
          .filter(Boolean).slice(0, 10000)
      : [];
    this.load(normalized);
    if (this.ctx) this.ctx.clearRect(0, 0, this.canvas.width, this.canvas.height);
    return this.pool.length;
  }

  getCount() {
    return this.pool.length;
  }

  configure(opts = {}) {
    if (typeof opts.enabled === 'boolean') this.setEnabled(opts.enabled);
    if (typeof opts.opacity === 'number') this.opacity = Math.max(0.15, Math.min(1.0, opts.opacity));
    if (typeof opts.fontSize === 'number') this.fontSize = Math.max(13, Math.min(28, opts.fontSize));
    if (typeof opts.areaRatio === 'number') this.areaRatio = Math.max(0.20, Math.min(1.0, opts.areaRatio));
    if (typeof opts.speedScale === 'number') this.speedScale = Math.max(0.55, Math.min(1.9, opts.speedScale));
    if (typeof opts.density === 'number') this.density = Math.max(0.20, Math.min(1.0, opts.density));
    if (typeof opts.showScroll === 'boolean') this.showScroll = opts.showScroll;
    if (typeof opts.showTop === 'boolean') this.showTop = opts.showTop;
    if (typeof opts.showBottom === 'boolean') this.showBottom = opts.showBottom;
    if (Array.isArray(opts.blockWords)) {
      this.blockWords = opts.blockWords
        .map((w) => String(w || '').trim().toLowerCase())
        .filter(Boolean);
    }
    // Filter out active items that violate updated type toggles or blocklist
    if (this.active.length) {
      this.active = this.active.filter((d) => this._isKindAllowed(d.kind) && !this._isBlocked(d.text));
    }
  }

  setEnabled(on) {
    this.enabled = Boolean(on);
    this.canvas.style.opacity = this.enabled && !this.suspended ? '1' : '0';
    if (!this.enabled) this.clearScreen();
  }

  setSuspended(paused) {
    this.suspended = Boolean(paused);
    if (this.suspended) {
      this.active = [];
      this.canvas.style.opacity = '0';
      if (this.ctx) this.ctx.clearRect(0, 0, this.canvas.width, this.canvas.height);
    } else {
      this.canvas.style.opacity = this.enabled ? '1' : '0';
    }
  }

  clearScreen() {
    this.active = [];
    if (this.ctx) this.ctx.clearRect(0, 0, this.canvas.width, this.canvas.height);
  }

  _normalizeKind(item) {
    const raw = String(item?.kind ?? item?.type ?? item?.mode ?? 'scroll').toLowerCase();
    if (raw === 'top' || raw === '5') return 'top';
    if (raw === 'bottom' || raw === '4') return 'bottom';
    return 'scroll';
  }

  _isKindAllowed(kind) {
    if (kind === 'top') return this.showTop;
    if (kind === 'bottom') return this.showBottom;
    return this.showScroll;
  }

  _isBlocked(text) {
    if (!this.blockWords.length) return false;
    const lower = String(text || '').toLowerCase();
    return this.blockWords.some((w) => lower.includes(w));
  }

  _spawn(item) {
    if (this.suspended) return;
    const text = String(item?.text || '').trim();
    if (!text || this._isBlocked(text)) return;
    const kind = this._normalizeKind(item);
    if (!this._isKindAllowed(kind)) return;

    // Density cap & gentle probabilistic thinning when screen is busy
    const maxActive = Math.max(8, Math.round(68 * this.density));
    if (this.active.length >= maxActive) return;
    if (this.density < 0.99 && Math.random() > this.density) return;

    const rect = this.canvas.getBoundingClientRect();
    const w = rect.width || 1280;
    const h = rect.height || 720;
    const effSize = h < 420 ? Math.max(12, Math.min(this.fontSize, Math.round(h * 0.052))) : this.fontSize;
    const topPad = h < 420 ? 18 : 68;
    const bottomPad = h < 420 ? 34 : 88;
    const laneHeight = effSize + 11;
    const usableH = Math.max(laneHeight * 2, (h - topPad) * this.areaRatio);
    const tracks = Math.max(2, Math.min(18, Math.floor(usableH / laneHeight)));

    if (kind === 'top' || kind === 'bottom') {
      const fixedTracks = Math.max(2, Math.min(6, tracks));
      const track = Array.from({ length: fixedTracks }, (_, i) => i).find(i =>
        !this.active.some(d => d.kind === kind && d.track === i));
      if (track == null) return;
      const y = kind === 'top' ? topPad + track * laneHeight :
        Math.max(topPad, h - bottomPad - (track + 1) * laneHeight);
      this.active.push({
        kind,
        track,
        text,
        color: item.color || '#F5F7FA',
        x: w * 0.5,
        y,
        ttl: 4.0 / Math.max(0.7, Math.min(1.4, this.speedScale)),
        speed: 0,
      });
      return;
    }

    const baseSpeed = w < 680 ? 110 : 144;
    // Same lane velocity and a minimum tail clearance prevent collisions after spawning.
    const track = Array.from({ length: tracks }, (_, i) => i).find(i =>
      !this.active.some(d => d.kind === 'scroll' && d.track === i &&
        d.x + (d.textWidth || this._measureText(d.text)) > w - 28));
    if (track == null) return;
    this.active.push({
      kind: 'scroll',
      track,
      text,
      textWidth: this._measureText(text),
      color: item.color || '#F5F7FA',
      x: w + 20,
      y: topPad + track * laneHeight,
      ttl: 0,
      speed: baseSpeed,
    });
  }

  start() {
    if (this.rafId) return;
    const step = (ts) => {
      const dt = this.lastTs ? Math.min(0.05, (ts - this.lastTs) / 1000) : 0.016;
      this.lastTs = ts;
      this._render(dt);
      this.rafId = requestAnimationFrame(step);
    };
    this.rafId = requestAnimationFrame(step);
  }

  stop() {
    if (this.rafId) {
      cancelAnimationFrame(this.rafId);
      this.rafId = null;
    }
    this.active = [];
    this.sentIdx.clear();
    this.cursor = 0;
    this.lastMediaTime = null;
    this.lastTs = 0;
    this.spriteCache.clear();
    this._dirty = false;
  }

  _getSprite(text, color, font, effSize, dpr, textWidth) {
    if (typeof this.ctx?.drawImage !== 'function') return null;
    const bucket = `${effSize}|${dpr}`;
    if (this._spriteBucket !== bucket) {
      this._spriteBucket = bucket;
      this.spriteCache.clear();
    }
    const key = `${color}|${text}`;
    const cached = this.spriteCache.get(key);
    if (cached) return cached;
    const pad = Math.ceil(Math.max(3, effSize * 0.22));
    const cssW = Math.ceil(textWidth + pad * 2);
    const cssH = Math.ceil(effSize * 1.35 + pad * 2);
    let off = null;
    if (typeof OffscreenCanvas === 'function') {
      off = new OffscreenCanvas(Math.max(1, Math.round(cssW * dpr)), Math.max(1, Math.round(cssH * dpr)));
    } else if (typeof document !== 'undefined' && typeof document.createElement === 'function') {
      off = document.createElement('canvas');
      off.width = Math.max(1, Math.round(cssW * dpr));
      off.height = Math.max(1, Math.round(cssH * dpr));
    }
    const octx = off?.getContext?.('2d');
    if (!octx) return null;
    octx.setTransform(dpr, 0, 0, dpr, 0, 0);
    octx.font = font;
    octx.textBaseline = 'top';
    octx.lineJoin = 'round';
    octx.lineWidth = Math.max(2, effSize * 0.14);
    octx.strokeStyle = 'rgba(0, 0, 0, 0.82)';
    octx.strokeText(text, pad, pad);
    octx.fillStyle = color;
    octx.fillText(text, pad, pad);
    const sprite = { canvas: off, pad, cssW, cssH };
    if (this.spriteCache.size >= 512) {
      this.spriteCache.delete(this.spriteCache.keys().next().value);
    }
    this.spriteCache.set(key, sprite);
    return sprite;
  }

  _render(dt) {
    if (!this.enabled || this.suspended || !this.ctx) return;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const rect = this.canvas.getBoundingClientRect();
    const w = Math.max(1, Math.round(rect.width * dpr));
    const h = Math.max(1, Math.round(rect.height * dpr));
    if (this.canvas.width !== w || this.canvas.height !== h) {
      this.canvas.width = w;
      this.canvas.height = h;
      this._dirty = true;
    }

    const effSize =
      rect.height < 420
        ? Math.max(12, Math.min(this.fontSize, Math.round(rect.height * 0.052)))
        : this.fontSize;

    const clock = this._timeProvider ? this._timeProvider() : null;
    const curT = Number.isFinite(clock?.currentTime) ? clock.currentTime : (this.video?.currentTime || 0);
    const isPaused = clock && typeof clock.paused === 'boolean' ? clock.paused : Boolean(this.video?.paused);
    const previousTime = this.lastMediaTime;
    const jumped = previousTime == null || curT < previousTime - 0.05 || curT - previousTime > 2.0;
    if (jumped) this.seekTo(curT);
    const mediaDt = isPaused || jumped ? 0 : Math.min(0.25, Math.max(0, curT - previousTime));
    this.lastMediaTime = curT;

    const ctx = this.ctx;
    const font = `600 ${effSize}px -apple-system, BlinkMacSystemFont, "PingFang SC", "Microsoft YaHei UI", sans-serif`;
    ctx.font = font;

    if (!isPaused) {
      while (this.cursor < this.pool.length && this.pool[this.cursor].time_sec <= curT) {
        const item = this.pool[this.cursor++];
        if (curT - item.time_sec < 2.0) this._spawn(item);
      }
    }

    if (this.active.length === 0 && !this._dirty) return;

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, rect.width, rect.height);
    if (this.active.length === 0) {
      this._dirty = false;
      return;
    }

    ctx.textBaseline = 'top';
    ctx.globalAlpha = this.opacity;

    const remaining = [];
    for (const d of this.active) {
      const tw = this._measureText(d.text);
      let drawX;
      if (d.kind === 'top' || d.kind === 'bottom') {
        if (!isPaused) d.ttl -= mediaDt;
        if (d.ttl <= 0) continue;
        drawX = Math.max(12, (rect.width - tw) * 0.5);
      } else {
        if (!isPaused) d.x -= d.speed * this.speedScale * mediaDt;
        if (d.x + tw < -40) continue;
        drawX = d.x;
      }

      const sprite = this._getSprite(d.text, d.color, font, effSize, dpr, tw);
      if (sprite) {
        ctx.drawImage(sprite.canvas, drawX - sprite.pad, d.y - sprite.pad, sprite.cssW, sprite.cssH);
      } else {
        ctx.fillStyle = d.color;
        ctx.fillText(d.text, drawX, d.y);
      }
      remaining.push(d);
    }
    this.active = remaining;
    this._dirty = remaining.length > 0;
    ctx.globalAlpha = 1;
  }
}
