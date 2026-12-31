// BiroHostBridge v2 — Unified host bridge contract across Windows Desktop (wry/WebView2),
// Android (WebView + BiroAndroidBridge), iOS/iPadOS (WKWebView + biroBridge), and Web.

let _hlsLoadPromise = null;

export function isDesktopHost() {
  return Boolean(
    typeof window !== 'undefined' &&
      window.__CINEMA_DESKTOP__ === true &&
      window.ipc &&
      typeof window.ipc.postMessage === 'function',
  );
}

export function isNativeMobileHost() {
  if (typeof window === 'undefined') return false;
  const plat = String(window.__BIRO_NATIVE__?.platform || '').trim().toLowerCase();
  return plat === 'android' || plat === 'ios';
}

export function getHostPlatform() {
  if (typeof window === 'undefined') return 'web';
  const nativePlat = String(window.__BIRO_NATIVE__?.platform || '').trim().toLowerCase();
  if (nativePlat === 'android' || nativePlat === 'ios') return nativePlat;
  if (window.__CINEMA_DESKTOP__ === true) {
    const kind = String(window.__BIRO_PLATFORM_KIND__ || '').trim().toLowerCase();
    return kind || 'windows';
  }
  return 'web';
}

export function desktopIpc(cmd, data = {}) {
  if (!isDesktopHost()) return false;
  try {
    window.ipc.postMessage(JSON.stringify({ cmd, ...data }));
    return true;
  } catch {
    return false;
  }
}

export function isAllowedExternalUrl(url) {
  const target = String(url || '').trim();
  if (!target || target.length > 2048 || /[\x00-\x1f\x7f]/.test(target)) return false;
  return /^https?:\/\/[^/\s@]+/i.test(target);
}

export function openExternalUrl(url) {
  const target = String(url || '').trim();
  if (!isAllowedExternalUrl(target)) return false;
  if (typeof window !== 'undefined' && typeof window.__BIRO_NATIVE__?.openExternalUrl === 'function') {
    try {
      const res = window.__BIRO_NATIVE__.openExternalUrl(target);
      return res !== false;
    } catch {
      return false;
    }
  }
  if (isDesktopHost()) {
    return desktopIpc('open_external_url', { url: target, payload: target });
  }
  if (typeof window !== 'undefined' && typeof window.open === 'function') {
    window.open(target, '_blank', 'noopener');
    return true;
  }
  return false;
}

export function syncPlaybackState(payload) {
  if (typeof window === 'undefined') return false;
  if (typeof window.__BIRO_NATIVE__?.syncState === 'function') {
    try {
      window.__BIRO_NATIVE__.syncState(payload);
      return true;
    } catch {
      return false;
    }
  }
  if (window.webkit?.messageHandlers?.biroBridge) {
    try {
      window.webkit.messageHandlers.biroBridge.postMessage({ type: 'state', ...payload });
      return true;
    } catch {
      return false;
    }
  }
  return false;
}

export function haptic(kind = 'light') {
  try {
    window.__BIRO_NATIVE__?.haptic?.(kind);
  } catch {}
}

export function setOrientation(mode, reason = '') {
  if (typeof window === 'undefined' || typeof window.__BIRO_NATIVE__?.setOrientation !== 'function') return false;
  try {
    window.__BIRO_NATIVE__.setOrientation(mode, reason);
    return true;
  } catch {
    return false;
  }
}

export function updatePipState(active, width = 16, height = 9) {
  try {
    window.__BIRO_NATIVE__?.updatePipState?.(Boolean(active), width || 16, height || 9);
  } catch {}
}

export function enterPip(width = 16, height = 9) {
  if (typeof window === 'undefined') return false;
  if (typeof window.__BIRO_NATIVE__?.enterPip === 'function') {
    try {
      updatePipState(true, width, height);
      return Boolean(window.__BIRO_NATIVE__.enterPip(width || 16, height || 9));
    } catch {
      return false;
    }
  }
  if (isDesktopHost()) {
    return desktopIpc('enter_mini_pip');
  }
  return false;
}

export function openSystemCast() {
  if (typeof window === 'undefined' || typeof window.__BIRO_NATIVE__?.openSystemCast !== 'function') return false;
  try {
    window.__BIRO_NATIVE__.openSystemCast();
    return true;
  } catch {
    return false;
  }
}

export async function ocrProbe(imageB64, roi = null) {
  if (typeof window === 'undefined' || typeof window.__BIRO_NATIVE__?.ocrProbe !== 'function') return null;
  return await window.__BIRO_NATIVE__.ocrProbe(imageB64, roi);
}

/**
 * Lazy-loads the bundled hls.min.js (~625 KB) on demand only when an HLS stream
 * is actually opened, keeping cold startup of Home/Discover/Search/Settings free
 * of hls.js script parse and execution cost.
 */
export function ensureHlsLoaded() {
  if (typeof window === 'undefined') return Promise.resolve(null);
  if (window.Hls) return Promise.resolve(window.Hls);
  if (_hlsLoadPromise) return _hlsLoadPromise;
  if (typeof document === 'undefined' || typeof document.createElement !== 'function') {
    return Promise.resolve(null);
  }
  _hlsLoadPromise = new Promise((resolve) => {
    const existing = document.querySelector('script[data-biro-hls-loader="1"]');
    if (existing) {
      if (window.Hls) { resolve(window.Hls); return; }
      existing.addEventListener('load', () => resolve(window.Hls || null), { once: true });
      existing.addEventListener('error', () => { _hlsLoadPromise = null; resolve(null); }, { once: true });
      return;
    }
    const script = document.createElement('script');
    script.src = './assets/vendor/hls.min.js';
    script.async = true;
    script.dataset.biroHlsLoader = '1';
    script.onload = () => resolve(window.Hls || null);
    script.onerror = () => {
      _hlsLoadPromise = null;
      resolve(null);
    };
    (document.head || document.documentElement).appendChild(script);
  });
  return _hlsLoadPromise;
}

export const BiroHostBridge = Object.freeze({
  version: 2,
  isDesktopHost,
  isNativeMobileHost,
  getHostPlatform,
  desktopIpc,
  isAllowedExternalUrl,
  openExternalUrl,
  syncPlaybackState,
  haptic,
  setOrientation,
  updatePipState,
  enterPip,
  openSystemCast,
  ocrProbe,
  ensureHlsLoaded,
});

if (typeof window !== 'undefined') {
  window.__BIRO_BRIDGE__ = BiroHostBridge;
}
