// Pure scheduling and asynchronous timing for the WebGL enhancement pipeline.
// A RAF callback is not necessarily a source frame or a new synthesized frame.

export function interpolationSample(pairStart, pairEnd, elapsedMs, playbackRate = 1, targetFps = 60) {
  if (!Number.isFinite(pairStart) || !Number.isFinite(pairEnd) || pairEnd <= pairStart) {
    return { key: 'unpaired', alpha: 1, synthetic: false, mediaTime: pairEnd };
  }
  const rate = Math.max(0.25, Math.min(4, Number(playbackRate) || 1));
  const fps = Math.max(1, Math.min(60, Number(targetFps) || 60));
  const desired = Math.min(pairEnd, pairStart + Math.max(0, elapsedMs) * rate / 1000);
  const slot = Math.floor((desired * fps) / rate + 1e-7);
  const sample = desired >= pairEnd
    ? pairEnd
    : Math.max(pairStart, Math.min(pairEnd, slot * rate / fps));
  const alpha = Math.max(0, Math.min(1, (sample - pairStart) / (pairEnd - pairStart)));
  return {
    key: alpha >= 0.99999 ? 'end' : alpha <= 0.00001 ? 'start' : String(slot),
    alpha,
    synthetic: alpha > 0.00001 && alpha < 0.99999,
    mediaTime: sample,
  };
}

export class GpuFrameTimer {
  constructor(gl, maxPending = 4) {
    this.gl = gl;
    this.ext = gl.getExtension('EXT_disjoint_timer_query_webgl2');
    this.maxPending = maxPending;
    this.pending = [];
    this.active = null;
  }

  begin() {
    if (!this.ext || this.active || this.pending.length >= this.maxPending || this.gl.isContextLost()) return false;
    const gl = this.gl;
    let query;
    try {
      query = gl.createQuery();
      if (!query) return false;
      gl.beginQuery(this.ext.TIME_ELAPSED_EXT, query);
      this.active = query;
      return true;
    } catch {
      if (query) gl.deleteQuery(query);
      return false;
    }
  }

  end(meta = {}) {
    if (!this.active) return;
    const query = this.active;
    this.active = null;
    try {
      this.gl.endQuery(this.ext.TIME_ELAPSED_EXT);
      this.pending.push({ query, meta });
    } catch {
      this.gl.deleteQuery(query);
    }
  }

  poll() {
    if (!this.ext || this.gl.isContextLost()) return { invalidated: true, samples: [] };
    const gl = this.gl;
    const samples = [];
    try {
      if (gl.getParameter(this.ext.GPU_DISJOINT_EXT)) {
        this.pending.forEach(entry => gl.deleteQuery(entry.query));
        this.pending = [];
        return { invalidated: true, samples: [] };
      }
      while (this.pending.length && gl.getQueryParameter(this.pending[0].query, gl.QUERY_RESULT_AVAILABLE)) {
        const entry = this.pending.shift();
        const ms = Number(gl.getQueryParameter(entry.query, gl.QUERY_RESULT)) / 1e6;
        gl.deleteQuery(entry.query);
        if (entry.meta?.drawn && Number.isFinite(ms) && ms >= 0) samples.push({ ms, meta: entry.meta });
      }
      return { invalidated: false, samples };
    } catch {
      this.pending.forEach(entry => { try { gl.deleteQuery(entry.query); } catch {} });
      this.pending = [];
      return { invalidated: true, samples: [] };
    }
  }

  reset() {
    if (this.active) this.end({ drawn: false });
    this.pending.forEach(entry => { try { this.gl.deleteQuery(entry.query); } catch {} });
    this.pending = [];
  }
}
