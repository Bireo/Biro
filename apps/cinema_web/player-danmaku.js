// Smooth 60/120fps Canvas Danmaku (Bullet Comments) Engine
// Supports user-configured opacity, font size, display region, and live user comments.

export class DanmakuOverlay {
  constructor(canvas, video) {
    this.canvas = canvas;
    this.ctx = canvas.getContext('2d');
    this.video = video;
    this.enabled = true;
    this.suspended = false;
    this.opacity = 0.80;
    this.fontSize = 18;
    this.areaRatio = 0.40; // 0.25 top, 0.45 half, 0.80 full
    this.pool = [];
    this.active = [];
    this.sentIdx = new Set();
    this.rafId = null;
    this.lastTs = 0;
  }

  load(items) {
    this.pool = (items || []).slice().sort((a, b) => a.time_sec - b.time_sec);
    this.active = [];
    this.sentIdx.clear();
  }

  configure({ enabled, opacity, fontSize, areaRatio } = {}) {
    if (typeof enabled === 'boolean') this.setEnabled(enabled);
    if (typeof opacity === 'number') this.opacity = Math.max(0.15, Math.min(1.0, opacity));
    if (typeof fontSize === 'number') this.fontSize = Math.max(13, Math.min(28, fontSize));
    if (typeof areaRatio === 'number') this.areaRatio = Math.max(0.22, Math.min(0.85, areaRatio));
  }

  setEnabled(on) {
    this.enabled = on;
    this.canvas.style.opacity = on && !this.suspended ? '1' : '0';
  }

  setSuspended(paused) {
    this.suspended = Boolean(paused);
    if (this.suspended) {
      this.active = [];
      this.canvas.style.opacity = '0';
      if (this.ctx) {
        this.ctx.clearRect(0, 0, this.canvas.width, this.canvas.height);
      }
    } else {
      this.canvas.style.opacity = this.enabled ? '1' : '0';
    }
  }

  sendUserComment(text, color = '#FFFFFF') {
    const clean = text.trim();
    if (!clean) return;
    if (!this.enabled) this.setEnabled(true);
    this._spawn({ text: clean, color, isUser: true });
  }

  _spawn(item) {
    if (this.suspended) return;
    const rect = this.canvas.getBoundingClientRect();
    const w = rect.width || 1280;
    const h = rect.height || 720;
    const effSize = h < 420 ? Math.max(12, Math.min(this.fontSize, Math.round(h * 0.052))) : this.fontSize;
    const topPad = h < 420 ? 18 : 72;
    const laneHeight = effSize + 12;
    const usableH = Math.max(laneHeight * 2, (h - topPad) * this.areaRatio);
    const tracks = Math.max(2, Math.min(14, Math.floor(usableH / laneHeight)));
    const track = Math.floor(Math.random() * tracks);
    this.active.push({
      text: item.text,
      color: item.color || '#F5F7FA',
      isUser: Boolean(item.isUser),
      x: w + 20,
      y: topPad + track * laneHeight,
      speed: (w < 680 ? 88 : 120) + Math.random() * 44,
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
  }

  _render(dt) {
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const rect = this.canvas.getBoundingClientRect();
    const w = Math.max(1, Math.round(rect.width * dpr));
    const h = Math.max(1, Math.round(rect.height * dpr));
    if (this.canvas.width !== w || this.canvas.height !== h) {
      this.canvas.width = w;
      this.canvas.height = h;
    }

    const ctx = this.ctx;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, rect.width, rect.height);
    if (!this.enabled || this.suspended) return;

    const effSize =
      rect.height < 420
        ? Math.max(12, Math.min(this.fontSize, Math.round(rect.height * 0.052)))
        : this.fontSize;

    const curT = this.video?.currentTime || 0;
    if (curT < 0.4 && this.sentIdx.size > 0) this.sentIdx.clear();

    if (!this.video?.paused) {
      for (let i = 0; i < this.pool.length; i++) {
        if (!this.sentIdx.has(i) && this.pool[i].time_sec <= curT && curT - this.pool[i].time_sec < 2.0) {
          this.sentIdx.add(i);
          this._spawn(this.pool[i]);
        }
      }
    }

    ctx.font = `600 ${effSize}px -apple-system, BlinkMacSystemFont, "PingFang SC", "Microsoft YaHei UI", sans-serif`;
    ctx.textBaseline = 'top';
    ctx.globalAlpha = this.opacity;

    const remaining = [];
    for (const d of this.active) {
      if (!this.video?.paused) d.x -= d.speed * dt;
      const tw = ctx.measureText(d.text).width;
      if (d.x + tw < -40) continue;

      ctx.shadowColor = 'rgba(0, 0, 0, 0.82)';
      ctx.shadowBlur = 4;
      ctx.shadowOffsetX = 0;
      ctx.shadowOffsetY = 1;
      ctx.fillStyle = d.color;
      ctx.fillText(d.text, d.x, d.y);

      if (d.isUser) {
        ctx.shadowBlur = 0;
        ctx.strokeStyle = 'rgba(255, 255, 255, 0.55)';
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.roundRect?.(d.x - 10, d.y - 4, tw + 20, this.fontSize + 9, 999);
        ctx.stroke();
      }
      remaining.push(d);
    }
    this.active = remaining;
    ctx.globalAlpha = 1;
  }
}
