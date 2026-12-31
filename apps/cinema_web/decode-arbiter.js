/**
 * Deterministic Optimal Decode-Ladder Builder & Closed-Loop DecodeArbiter.
 * Separates WebGL2 overhead, decoder-bound stutter, zero-frame black-screen,
 * and network-bound stalls so engines escalate only when the decoder is truly at fault.
 */

const ENGINE_TIE_ORDER = [
  'mobile_native',
  'mpv_d3d11',
  'mpv_vulkan',
  'browser_native',
  'hls_mse',
  'webcodecs_hw',
  'hls_compat',
  'remux_aac',
  'ffmpeg_transcode',
  'mpv_sw',
];

function getPenaltyValue(penalties, engine) {
  if (!penalties) return 0;
  if (penalties instanceof Map) return Number(penalties.get(engine)) || 0;
  return Number(penalties[engine]) || 0;
}

function selectTargetCodecKey(streamProfile) {
  if (streamProfile?.isAv1) return 'av1_4k';
  if (streamProfile?.isHevc) return 'hevc_4k';
  if (streamProfile?.isVp9) return 'vp9_4k';
  return 'h264_4k';
}

const HW_TIER_RANK = { SW: 0, '1080P': 1, '2K': 2, '4K': 3, '8K': 4 };

function normalizeTierKey(raw) {
  const s = String(raw || '').trim().toUpperCase();
  if (s === '8K' || s === 'P8K' || s === '4320P' || s === 'P4320' || s === 'P4320P' || s === 'UHD8K') return '8K';
  if (s === '4K' || s === 'P4K' || s === '2160P' || s === 'P2160' || s === 'P2160P' || s === 'UHD4K' || s === 'UHD') return '4K';
  if (s === '2K' || s === 'P2K' || s === '1440P' || s === 'P1440' || s === 'P1440P' || s === 'QHD2K' || s === 'QHD') return '2K';
  if (s === '1080P' || s === 'P1080' || s === 'P1080P' || s === 'FHD1080' || s === 'FHD') return '1080P';
  if (s === 'SW') return 'SW';
  return '';
}

function readCodecTierFlag(cObj, needTier) {
  if (!cObj || typeof cObj !== 'object') return null;
  const flag = needTier === '8K'
    ? (cObj.p8k ?? cObj['8K'] ?? cObj['8k'] ?? cObj.p4320 ?? cObj.p4320p ?? cObj.uhd8k)
    : needTier === '4K'
      ? (cObj.p4k ?? cObj['4K'] ?? cObj['4k'] ?? cObj.p2160 ?? cObj.p2160p ?? cObj.uhd4k)
      : needTier === '2K'
        ? (cObj.p2k ?? cObj['2K'] ?? cObj['2k'] ?? cObj.p1440 ?? cObj.p1440p ?? cObj.qhd2k)
        : (cObj.p1080 ?? cObj.p1080p ?? cObj['1080P'] ?? cObj['1080p'] ?? cObj.fhd1080);
  if (typeof flag === 'boolean') return flag;
  const cMax = normalizeTierKey(cObj.max_tier || cObj.maxTier);
  if (cMax) return HW_TIER_RANK[cMax] >= HW_TIER_RANK[needTier];
  return null;
}

export function isHwMatrixTierSupported(hwDecodeMatrix, streamProfile = {}) {
  if (!hwDecodeMatrix || !hwDecodeMatrix.probed) return false;
  const needTier = streamProfile?.is8k ? '8K' : streamProfile?.is4k ? '4K' : streamProfile?.is2k ? '2K' : '1080P';
  const needCodec = streamProfile?.isAv1
    ? 'av1'
    : streamProfile?.isHevc && streamProfile?.is10bit
      ? 'hevc10'
      : streamProfile?.isHevc
        ? 'hevc'
        : streamProfile?.isVp9
          ? 'vp9'
          : 'h264';

  const lookupCodecObj = (bag) => {
    if (!bag || typeof bag !== 'object') return null;
    if (Array.isArray(bag)) {
      return bag.find((c) => {
        const k = String(c?.codec || c?.name || '').toLowerCase().replace(/[^a-z0-9]/g, '');
        if (needCodec === 'hevc10') return k === 'hevc10' || k === 'hevc10bit' || k === 'hevcmain10' || k === 'h26510';
        if (needCodec === 'hevc') return k === 'hevc8bit' || k === 'hevc8' || k === 'hevc' || k === 'hevcmain' || k === 'h265';
        if (needCodec === 'h264') return k === 'h264' || k === 'avc';
        return k === needCodec;
      }) || null;
    }
    if (needCodec === 'hevc10') return bag.hevc_10bit ?? bag.hevc10 ?? bag.hevc_main10 ?? null;
    if (needCodec === 'hevc') return bag.hevc_8bit ?? bag.hevc ?? bag.hevc_main ?? bag.h265 ?? bag.hevc_10bit ?? null;
    if (needCodec === 'h264') return bag.h264 ?? bag.avc ?? null;
    return bag[needCodec] ?? null;
  };

  // 1. Authoritative per-codec resolution objects: Rust top-level fields OR normalized .codecs map
  const topHasCodecs = Boolean(
    hwDecodeMatrix.h264 || hwDecodeMatrix.hevc_8bit || hwDecodeMatrix.hevc_10bit || hwDecodeMatrix.vp9 || hwDecodeMatrix.av1
  );
  const rawHasCodecs = Boolean(
    hwDecodeMatrix.raw && (hwDecodeMatrix.raw.h264 || hwDecodeMatrix.raw.hevc_8bit || hwDecodeMatrix.raw.hevc_10bit || hwDecodeMatrix.raw.vp9 || hwDecodeMatrix.raw.av1)
  );
  const codecsBag = hwDecodeMatrix.codecs && typeof hwDecodeMatrix.codecs === 'object' ? hwDecodeMatrix.codecs : null;
  if (topHasCodecs || codecsBag || rawHasCodecs) {
    const cObj = lookupCodecObj(hwDecodeMatrix) || lookupCodecObj(codecsBag) || lookupCodecObj(hwDecodeMatrix.raw);
    const flag = readCodecTierFlag(cObj, needTier);
    if (flag !== null) return flag;
    // Per-codec matrix is present, do NOT falsely fall back to max_hw_tier.
    return false;
  }

  // 2. Per-tier map/array (e.g. synthetic or normalized tier list)
  const checkCodecList = (list) => {
    const lowered = list.map((x) => String(x || '').toLowerCase().replace(/[^a-z0-9]/g, ''));
    if (needCodec === 'hevc10') return lowered.some((x) => x === 'hevc10' || x === 'hevc10bit' || x === 'hevcmain10' || x === 'h26510');
    if (needCodec === 'hevc') return lowered.some((x) => x === 'hevc' || x === 'hevc8' || x === 'hevc8bit' || x === 'hevc10' || x === 'hevc10bit' || x === 'h265');
    if (needCodec === 'h264') return lowered.some((x) => x === 'h264' || x === 'avc');
    return lowered.includes(needCodec);
  };

  const checkTierEntry = (entry) => {
    if (entry == null) return null;
    if (typeof entry === 'boolean') return entry;
    if (Array.isArray(entry)) return entry.length > 0 ? checkCodecList(entry) : null;
    if (typeof entry === 'object') {
      const direct = entry[needCodec]
        ?? (needCodec === 'hevc10' ? (entry.hevc_10bit ?? entry.hevc_main10) : undefined)
        ?? (needCodec === 'hevc' ? (entry.hevc_8bit ?? entry.hevc_main ?? entry.h265) : undefined)
        ?? (needCodec === 'h264' ? entry.avc : undefined);
      if (typeof direct === 'boolean') return direct;
      if (Array.isArray(entry.codecs) && entry.codecs.length > 0) {
        return checkCodecList(entry.codecs);
      }
      if (entry.codecs && !Array.isArray(entry.codecs) && typeof entry.codecs === 'object' && Object.keys(entry.codecs).length > 0) {
        const sub = checkTierEntry(entry.codecs);
        if (sub !== null) return sub;
      }
      if (typeof entry.supported === 'boolean') return entry.supported;
    }
    return null;
  };

  const tiers = hwDecodeMatrix.tiers;
  if (tiers && typeof tiers === 'object') {
    const tierEntry = Array.isArray(tiers)
      ? tiers.find((t) => normalizeTierKey(t?.tier || t?.name || t?.label) === needTier)
      : (tiers[needTier] ?? tiers[needTier.toLowerCase()] ?? Object.entries(tiers).find(([k]) => normalizeTierKey(k) === needTier)?.[1]);
    const res = checkTierEntry(tierEntry);
    if (res !== null) return res;
  }

  // 3. Fallback only when no per-codec or per-tier breakdown exists
  const maxTier = normalizeTierKey(hwDecodeMatrix.max_hw_tier || hwDecodeMatrix.maxHwTier);
  if (maxTier) return HW_TIER_RANK[maxTier] >= HW_TIER_RANK[needTier];
  return false;
}

function readPrefetchSpeed(stats) {
  if (!stats || typeof stats !== 'object') return null;
  if (Number.isFinite(stats.prefetchMbps)) return stats.prefetchMbps;
  if (Number.isFinite(stats.mbps)) return stats.mbps;
  if (Number.isFinite(stats.mbPerSec)) return stats.mbPerSec;
  if (Number.isFinite(stats.speedMBps)) return stats.speedMBps;
  if (Number.isFinite(stats.bytesPerSec)) return stats.bytesPerSec / (1024 * 1024);
  return null;
}

/**
 * Score all applicable candidate decode engines and produce an ordered fallback ladder.
 */
export function buildOptimalDecodeLadder({
  deviceClass = 'web',
  codecCaps = {},
  webCodecsCaps = {},
  streamProfile = {},
  availableEngines = {},
  penalties = null,
  hwDecodeMatrix = null,
} = {}) {
  const isPcDesktop = deviceClass === 'pc_desktop';
  const isAppleMobile = deviceClass === 'ios' || deviceClass === 'ipad';
  const isMobile = isAppleMobile || deviceClass === 'android';

  const is8k = Boolean(streamProfile?.is8k);
  const is4k = is8k || Boolean(streamProfile?.is4k);
  const is2k = is4k || Boolean(streamProfile?.is2k);
  const isHevc = Boolean(streamProfile?.isHevc);
  const isAv1 = Boolean(streamProfile?.isAv1);
  const is10bit = Boolean(streamProfile?.is10bit);
  const isHdr = Boolean(streamProfile?.isHdr);
  const isHighBitOrHdr = is10bit || isHdr;
  const isMkvOrRemux = Boolean(streamProfile?.isMkvOrRemux);
  const hasAudioRisk = Boolean(streamProfile?.hasAudioRisk || streamProfile?.isDolby);

  const mpvReady = Boolean(availableEngines?.mpvReady);
  const mobileNativeReady = Boolean(availableEngines?.mobileNativeReady);
  const ffmpegReady = Boolean(availableEngines?.ffmpegReady);
  const hasHlsCompat = Boolean(availableEngines?.hasHlsCompat);
  const webCodecsReady = Boolean(availableEngines?.webCodecsReady);
  const isHls = Boolean(availableEngines?.isHls);
  const hasProxyToken = Boolean(availableEngines?.hasProxyToken);

  const codecKey = selectTargetCodecKey(streamProfile);
  const browserCap = codecCaps?.[codecKey] || null;
  const browserSupported = browserCap ? Boolean(browserCap.supported) : !isHevc && !isAv1;
  // Capability estimates are routing hints only, never active decoder proof.
  const browserEfficientCandidate = Boolean(browserSupported && browserCap?.powerEfficient===true && browserCap?.smooth===true);
  const browserKnownInefficient = Boolean(browserSupported && (browserCap?.powerEfficient===false || browserCap?.smooth===false));

  const wcCap = webCodecsCaps?.[codecKey] || null;
  const wcAvailable = Boolean(webCodecsReady && webCodecsCaps?.available && wcCap?.supported);
  // isConfigSupported('prefer-hardware') can echo a preference even when the implementation is unknown.

  const hwTierConfirmed = Boolean(isPcDesktop && hwDecodeMatrix?.probed && isHwMatrixTierSupported(hwDecodeMatrix, { ...streamProfile, is8k, is4k, is2k }));
  const needsHeavyNative = is4k || is2k || isMkvOrRemux || isHevc || is10bit || hasAudioRisk;
  const browserIncompatible = isMkvOrRemux || !browserSupported || hasAudioRisk;

  const candidates = [];
  const add = (engine, rawScore, reason) => {
    const penalty = getPenaltyValue(penalties, engine);
    candidates.push({
      engine,
      score: Math.round((rawScore - penalty) * 10) / 10,
      rawScore: Number(rawScore),
      reason: penalty > 0 ? `${reason} (penalized -${penalty})` : reason,
    });
  };

  // 1. Mobile native shell (VideoToolbox / MediaCodec)
  if (mobileNativeReady) {
    let score = 92;
    if (isMobile) score += 16;
    if (is8k) score += 22;
    else if (is4k) score += 16;
    else if (is2k) score += 8;
    if (isMkvOrRemux) score += 14;
    if (isHevc || is10bit || isAv1) score += 10;
    if (hasAudioRisk) score += 12;
    add(
      'mobile_native',
      score,
      isAppleMobile ? 'iOS/iPadOS 系统播放桥接候选（实际解码未确认）' : 'Android 系统播放桥接候选（实际解码未确认）',
    );
  }

  // 2. Desktop embedded mpv: ALWAYS default native GPU player on Windows Desktop
  // when native-mpv-gpu is ready (zero-copy D3D11VA + full HDR/Audio/Shader/10-bit support).
  // Falls back cleanly to browser/MSE only if mpv fails and accumulates runtime penalties.
  if (mpvReady) {
    let nativeScore = isPcDesktop ? 120 : 88;
    if (is8k) nativeScore += 22;
    else if (is4k) nativeScore += 14;
    else if (is2k) nativeScore += 8;
    if (isMkvOrRemux) nativeScore += 14;
    if (isHevc || is10bit || isAv1) nativeScore += 10;
    if (hasAudioRisk) nativeScore += 12;
    // On our Windows embedded host, the D3D11 plan keeps decoder surfaces
    // zero-copy on GPU; boost further when Win32 ID3D11VideoDevice confirmed ASIC support.
    const d3d11HwBoost = hwTierConfirmed ? 8 : 0;
    add(
      'mpv_d3d11',
      nativeScore + 2 + d3d11HwBoost,
      hwTierConfirmed ? 'mpv D3D11VA GPU 硬件解码（已探测支持）' : 'mpv D3D11 原生 GPU 引擎（默认优先）',
    );
    add('mpv_vulkan', nativeScore - 4, 'mpv Vulkan 渲染 / D3D11VA-copy 候选');
    let swScore = 44;
    if (isMkvOrRemux) swScore += 8;
    if (hasAudioRisk) swScore += 8;
    if (is8k) swScore -= 24;
    else if (is4k) swScore -= 12;
    add('mpv_sw', swScore, 'mpv CPU 软解兜底');
  }

  // 3. HLS MSE (Hls.js)
  if (isHls) {
    let mseScore = 94;
    if (browserEfficientCandidate) mseScore += 6;
    if (!browserSupported) mseScore -= 30;
    if (isAppleMobile) mseScore -= 16; // Safari prefers native HLS
    if (hasAudioRisk) mseScore -= 18;
    add('hls_mse', mseScore, 'Hls.js MSE（浏览器实际解码未知）');
  }

  // 4. Browser native <video>
  {
    let nativeScore = 98;
    let reason = '原生视频直显（浏览器实际解码未知）';
    if (isHls) {
      if (isAppleMobile) {
        nativeScore = 104;
        reason = 'Safari 原生 HLS（实际解码未知）';
      } else {
        nativeScore = 66;
        reason = '浏览器原生 HLS 尝试';
      }
    } else {
      if (is4k && browserEfficientCandidate && !browserIncompatible) nativeScore += 6;
      if (isMkvOrRemux) nativeScore -= 56;
      if (!browserSupported) nativeScore -= 52;
      else if (browserKnownInefficient) nativeScore -= 20;
      if (hasAudioRisk) nativeScore -= 34;
    }
    add('browser_native', nativeScore, reason);
  }

  // 5. WebCodecs configuration support only (fMP4 + browser VideoDecoder).
  if (wcAvailable && !isHls && ((ffmpegReady && hasProxyToken) || !isMkvOrRemux)) {
    let wcScore = 76;
    // Unknown implementation is neither a proven hardware boost nor a software penalty.
    if (browserIncompatible) {
      wcScore += 20;
    }
    add(
      'webcodecs_hw',
      wcScore,
      'fMP4 + WebCodecs（硬件优先，实际解码未知）',
    );
  }

  // 6. HLS Compat (pre-remuxed AAC HLS)
  if (hasHlsCompat) {
    let compatScore = 76;
    if (hasAudioRisk) compatScore += 16;
    if (isMkvOrRemux) compatScore += 6;
    if (!browserSupported) compatScore -= 24;
    add('hls_compat', compatScore, '兼容 AAC HLS 流');
  }

  // 7. FFmpeg lossless fMP4/AAC remux (no video re-encode, preserves 10-bit/HDR & original resolution)
  if (ffmpegReady && hasProxyToken && !isHls) {
    let remuxScore = 76;
    if (isMkvOrRemux) remuxScore += 16;
    if (hasAudioRisk) remuxScore += 14;
    if (isHighBitOrHdr) remuxScore += 10;
    if (!browserSupported && !isHighBitOrHdr) remuxScore -= 20;
    add('remux_aac', remuxScore, '无损视频 Remux + AAC 音频转码（不改变视频画质）');
  }

  // 8. FFmpeg full transcode (8-bit H.264 compat fallback — NEVER auto-selected for HDR/10-bit streams!)
  if (ffmpegReady && hasProxyToken && !isHighBitOrHdr) {
    let tcScore = 58;
    if (!browserSupported) tcScore += 22;
    if (isMkvOrRemux) tcScore += 6;
    if (hasAudioRisk) tcScore += 6;
    if (is4k) tcScore -= 8;
    add('ffmpeg_transcode', tcScore, 'FFmpeg 兼容转码兜底（8位）');
  }

  candidates.sort((a, b) => {
    if (b.score !== a.score) return b.score - a.score;
    return ENGINE_TIE_ORDER.indexOf(a.engine) - ENGINE_TIE_ORDER.indexOf(b.engine);
  });

  const top = candidates[0] || {
    engine: 'browser_native',
    score: 0,
    reason: '默认浏览器直解',
  };

  return {
    primary: top.engine,
    reason: top.reason,
    ladder: candidates,
  };
}

/**
 * Closed-loop 2-second runtime decode arbiter with bottleneck classification and hysteresis.
 */
export class DecodeArbiter {
  constructor({
    getPlaybackMetrics = null,
    getPrefetchStats = null,
    isWebglActive = null,
    onRelieveWebgl = null,
    onEscalateEngine = null,
    onSuggestLineFailover = null,
    onStatusChange = null,
    sampleIntervalMs = 2000,
    cooldownMs = 15000,
    maxEscalations = 2,
    nowFn = () => Date.now(),
  } = {}) {
    this._getPlaybackMetrics = getPlaybackMetrics;
    this._getPrefetchStats = getPrefetchStats;
    this._isWebglActive = isWebglActive;
    this._onRelieveWebgl = onRelieveWebgl;
    this._onEscalateEngine = onEscalateEngine;
    this._onSuggestLineFailover = onSuggestLineFailover;
    this._onStatusChange = onStatusChange;

    this._sampleIntervalMs = Math.max(250, Number(sampleIntervalMs) || 2000);
    this._cooldownMs = Math.max(0, Number(cooldownMs) ?? 15000);
    this._maxEscalations = Math.max(0, Number(maxEscalations) ?? 2);
    this._now = nowFn;

    this.penalties = new Map();

    this._timer = null;
    this._active = false;
    this._streamKey = null;
    this._ladder = [];
    this._activeEngine = '';
    this._is4k = false;

    this._triedEngines = new Set();
    this._escalations = 0;
    this._lastEscalationAt = -Infinity;
    this._lastLineSuggestAt = -Infinity;
    this._webglReliefRequested = false;

    this._hasBaseline = false;
    this._prevTotalFrames = 0;
    this._prevDroppedFrames = 0;
    this._prevStallCount = 0;

    this._decoderBadStreak = 0;
    this._networkBadStreak = 0;

    this._lastSnapshot = {
      activeEngine: '',
      webglActive: false,
      dropRate: 0,
      fps: 0,
      bufferAheadSec: 0,
      prefetchMbps: null,
      bottleneck: 'idle',
    };
  }

  startSession({ streamKey, ladder = [], activeEngine = '', is4k = false } = {}) {
    this.stopSession();
    const isNewEpisode = streamKey !== this._streamKey;
    if (isNewEpisode) {
      this._streamKey = streamKey ?? null;
      this._escalations = 0;
      this._lastEscalationAt = -Infinity;
      this._lastLineSuggestAt = -Infinity;
      this._triedEngines.clear();
      this._webglReliefRequested = false;
    }

    this._ladder = Array.isArray(ladder) ? ladder.slice() : [];
    this._activeEngine = activeEngine || this._ladder[0]?.engine || 'browser_native';
    this._is4k = Boolean(is4k);
    this._triedEngines.add(this._activeEngine);

    this._hasBaseline = false;
    this._prevTotalFrames = 0;
    this._prevDroppedFrames = 0;
    this._prevStallCount = 0;
    this._decoderBadStreak = 0;
    this._networkBadStreak = 0;
    this._active = true;

    this._lastSnapshot = {
      activeEngine: this._activeEngine,
      webglActive: Boolean(this._isWebglActive?.()),
      dropRate: 0,
      fps: 0,
      bufferAheadSec: 0,
      prefetchMbps: readPrefetchSpeed(this._getPrefetchStats?.()),
      bottleneck: 'monitoring',
    };

    this._timer = setInterval(() => this.sampleOnce(), this._sampleIntervalMs);
    if (typeof this._timer?.unref === 'function') this._timer.unref();
  }

  stopSession() {
    this._active = false;
    if (this._timer !== null) {
      clearInterval(this._timer);
      this._timer = null;
    }
  }

  recordFailure(engine, weight = 40) {
    if (!engine) return 0;
    const next = (this.penalties.get(engine) || 0) + (Number(weight) || 0);
    this.penalties.set(engine, next);
    return next;
  }

  _pickNextEngine() {
    let best = null;
    let bestScore = -Infinity;
    for (const item of this._ladder) {
      const eng = typeof item === 'string' ? item : item?.engine;
      if (!eng || eng === this._activeEngine || this._triedEngines.has(eng)) continue;
      const baseScore = typeof item === 'object' && Number.isFinite(item.rawScore) ? item.rawScore :
        (typeof item === 'object' && Number.isFinite(item.score) ? item.score : 50);
      const effective = baseScore - (this.penalties.get(eng) || 0);
      if (effective > bestScore) {
        bestScore = effective;
        best = eng;
      }
    }
    return best;
  }

  _escalate(reason, penaltyWeight = 35, { bypassCooldown = false } = {}) {
    const now = this._now();
    if (this._escalations >= this._maxEscalations) return false;
    if (!bypassCooldown && now - this._lastEscalationAt < this._cooldownMs) return false;

    const nextEngine = this._pickNextEngine();
    if (!nextEngine) return false;

    const prevEngine = this._activeEngine;
    this.recordFailure(prevEngine, penaltyWeight);
    this._triedEngines.add(prevEngine);
    this._escalations++;
    this._lastEscalationAt = now;
    this._decoderBadStreak = 0;
    this._networkBadStreak = 0;
    this._activeEngine = nextEngine;
    this._triedEngines.add(nextEngine);
    this._hasBaseline = false;

    this._lastSnapshot.bottleneck = 'escalated';
    this._lastSnapshot.activeEngine = nextEngine;
    this._onStatusChange?.({
      type: 'escalate',
      from: prevEngine,
      to: nextEngine,
      reason,
      summary: this.getDiagnosticSummary(),
    });
    this._onEscalateEngine?.(nextEngine, reason);
    return true;
  }

  /**
   * Run one 2-second closed-loop sampling & bottleneck classification cycle.
   */
  sampleOnce() {
    if (!this._active) return null;
    const m = this._getPlaybackMetrics?.() || {};
    const prefetch = this._getPrefetchStats?.() || null;
    const webglActive = Boolean(this._isWebglActive?.());
    if (!webglActive) this._webglReliefRequested = false;

    const totalFrames = Number(m.totalFrames) || 0;
    const droppedFrames = Number(m.droppedFrames) || 0;
    const stallCount = Number(m.stallCount) || 0;
    const bufferAheadSec = Number.isFinite(m.bufferAheadSec) ? m.bufferAheadSec : 0;
    const currentTime = Number.isFinite(m.currentTime) ? m.currentTime : 0;
    const videoWidth = Number(m.videoWidth) || 0;
    const paused = Boolean(m.paused);
    const ended = Boolean(m.ended);
    const isWirelessCast = Boolean(m.isWirelessCast);
    const prefetchMbps = readPrefetchSpeed(prefetch);

    if (paused || ended || isWirelessCast) {
      this._prevTotalFrames = totalFrames;
      this._prevDroppedFrames = droppedFrames;
      this._prevStallCount = stallCount;
      this._hasBaseline = true;
      this._lastSnapshot.webglActive = webglActive;
      this._lastSnapshot.prefetchMbps = prefetchMbps;
      this._lastSnapshot.bufferAheadSec = bufferAheadSec;
      if (isWirelessCast) {
        this._decoderBadStreak = 0;
        this._networkBadStreak = 0;
        this._lastSnapshot.bottleneck = 'wireless_cast';
      }
      return this._lastSnapshot;
    }

    const deltaTotal = this._hasBaseline ? Math.max(0, totalFrames - this._prevTotalFrames) : 0;
    const deltaDropped = this._hasBaseline
      ? Math.max(0, droppedFrames - this._prevDroppedFrames)
      : 0;
    const stallDelta = this._hasBaseline ? Math.max(0, stallCount - this._prevStallCount) : 0;

    this._prevTotalFrames = totalFrames;
    this._prevDroppedFrames = droppedFrames;
    this._prevStallCount = stallCount;
    this._hasBaseline = true;

    const dropRate = deltaTotal > 0 ? Math.min(1, deltaDropped / deltaTotal) : 0;
    const fps = Number.isFinite(m.fps)
      ? m.fps
      : deltaTotal > 0
        ? Number((((deltaTotal - deltaDropped) * 1000) / this._sampleIntervalMs).toFixed(1))
        : 0;

    this._lastSnapshot = {
      activeEngine: this._activeEngine,
      webglActive,
      dropRate,
      fps,
      bufferAheadSec,
      prefetchMbps,
      bottleneck: 'healthy',
    };

    // 1. Zero-Frame / Black-Screen -> immediate escalation
    if (currentTime > 3.5 && videoWidth === 0) {
      this._lastSnapshot.bottleneck = 'black_screen';
      this._escalate('检测到黑屏零帧 (videoWidth=0)，立即切换解码引擎', 50, {
        bypassCooldown: true,
      });
      return this._lastSnapshot;
    }

    // 2. Stage 0 Instant Relief: WebGL2 4K Overhead -> drop to zero-copy passthrough before touching decoder
    if (this._is4k && webglActive && !this._webglReliefRequested && deltaTotal > 0 && dropRate >= 0.10) {
      this._webglReliefRequested = true;
      this._decoderBadStreak = 0;
      this._lastSnapshot.bottleneck = 'webgl_overhead';
      const reason = `4K WebGL2 渲染掉帧 ${(dropRate * 100).toFixed(0)}%，降级为原生视频直显`;
      this._onStatusChange?.({
        type: 'webgl_relief',
        dropRate,
        reason,
        summary: this.getDiagnosticSummary(),
      });
      this._onRelieveWebgl?.(reason);
      return this._lastSnapshot;
    }

    // 3. Decoder-Bound Stutter (high drops despite healthy buffer or prefetch speed)
    const hasHealthyFeed = bufferAheadSec >= 2.5 || (prefetchMbps !== null && prefetchMbps >= 2.0);
    if (deltaTotal >= 20 && dropRate >= 0.15 && hasHealthyFeed) {
      this._decoderBadStreak++;
      this._networkBadStreak = 0;
      this._lastSnapshot.bottleneck = 'decoder_bound';
      if (this._decoderBadStreak >= 2) {
        const reason = `持续解码掉帧 ${(dropRate * 100).toFixed(0)}% (缓冲 ${bufferAheadSec.toFixed(1)}s)，升级解码引擎`;
        this._escalate(reason, 35);
      } else {
        this._onStatusChange?.({
          type: 'decoder_warning',
          dropRate,
          streak: this._decoderBadStreak,
          summary: this.getDiagnosticSummary(),
        });
      }
      return this._lastSnapshot;
    }
    this._decoderBadStreak = 0;

    // 4. Network-Bound Stall (low buffer + stall + slow prefetch -> suggest line failover, NOT decoder switch)
    if (bufferAheadSec < 1.2 && stallDelta > 0 && prefetchMbps !== null && prefetchMbps < 1.5) {
      this._networkBadStreak++;
      this._lastSnapshot.bottleneck = 'network_bound';
      if (this._networkBadStreak >= 3) {
        const now = this._now();
        if (now - this._lastLineSuggestAt >= this._cooldownMs) {
          this._lastLineSuggestAt = now;
          this._networkBadStreak = 0;
          const reason = `网络带宽不足 (${prefetchMbps.toFixed(1)} MB/s，缓冲 ${bufferAheadSec.toFixed(1)}s)，建议切换线路`;
          this._onStatusChange?.({
            type: 'network_failover',
            prefetchMbps,
            bufferAheadSec,
            reason,
            summary: this.getDiagnosticSummary(),
          });
          this._onSuggestLineFailover?.(reason);
        }
      }
      return this._lastSnapshot;
    }
    this._networkBadStreak = 0;

    this._onStatusChange?.({
      type: 'healthy',
      snapshot: this._lastSnapshot,
      summary: this.getDiagnosticSummary(),
    });
    return this._lastSnapshot;
  }

  getDiagnosticSummary() {
    const s = this._lastSnapshot;
    const parts = [s.webglActive ? 'WebGL2' : '原生视频直显'];
    if (s.bottleneck === 'network_bound') {
      parts.push('网络受限');
    } else if (s.bottleneck === 'decoder_bound') {
      parts.push(`掉帧 ${(s.dropRate * 100).toFixed(0)}%`);
    } else if (s.dropRate >= 0.05) {
      parts.push(`掉帧 ${(s.dropRate * 100).toFixed(0)}%`);
    } else if (s.fps > 0) {
      parts.push(`${s.fps} fps`);
    }
    if (s.prefetchMbps !== null && Number.isFinite(s.prefetchMbps)) {
      parts.push(`预读 ${s.prefetchMbps.toFixed(1)} MB/s`);
    }
    return parts.join(' · ');
  }
}
