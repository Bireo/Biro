// Read-only platform signals. Unknown capabilities are null; requests are never confirmations.
const nativeKinds = ['android','ios','ipados','windows','linux','macos'];
const known = (v, options, fallback) => options.includes(v) ? v : fallback;
const bool = v => typeof v === 'boolean' ? v : null;
const number = (v, max) => Number.isFinite(v) && v > 0 && v <= max ? v : null;

export function createPlatformRuntime(win, doc) {
  let native = win?.__BIRO_PLATFORM_SNAPSHOT__ || {};
  const listeners = new Set();
  let timer = null, powerTimer = null, disposed = false, pageSuspended = false;
  const desktop = win?.__CINEMA_DESKTOP__ === true && typeof win?.ipc?.postMessage === 'function';
  const docPip = win?.documentPictureInPicture;
  let docPipWindow = null;

  function browserPip() {
    const video = doc?.getElementById?.('cinemaVideo');
    const standard = bool(doc?.pictureInPictureEnabled);
    let webkit = null;
    try {
      if (typeof video?.webkitSupportsPresentationMode === 'function') {
        webkit = !!video.webkitSupportsPresentationMode('picture-in-picture');
      }
    } catch (_) {}
    const supported = standard === true || webkit === true || !!docPip ? true : standard ?? webkit;
    const active = !!doc?.pictureInPictureElement || video?.webkitPresentationMode === 'picture-in-picture' ||
      !!(docPipWindow && !docPipWindow.closed);
    return { supported, active: active ? true : (supported !== null ? false : null) };
  }
  function read() {
    const bridgeKind = known(win?.__BIRO_NATIVE__?.platform, nativeKinds, known(win?.__BIRO_PLATFORM_KIND__, nativeKinds, 'web'));
    const platform = known(native.platform, nativeKinds, bridgeKind);
    const lifecycle = pageSuspended || doc?.hidden ? 'background' : known(native.lifecycle, ['active','inactive','background'], 'active');
    const d = native.display || {};
    const display = Object.freeze({refreshHz: number(d.refreshHz, 2000), maxRefreshHz: number(d.maxRefreshHz, 2000),
      widthPx: number(d.widthPx, 65536), heightPx: number(d.heightPx, 65536)});
    const thermal = known(native.thermal, ['nominal','fair','serious','critical'], 'unknown');
    const browser = browserPip();
    const pipActive = platform === 'web' ? browser.active : browser.active === true ? true : bool(native.pipActive);
    const pipSupported = platform === 'web' ? browser.supported : bool(native.pipSupported);
    return Object.freeze({platform, lifecycle, pipActive, pipSupported,
      lowPower: bool(native.lowPower), thermal, display,
      reduceBackgroundWork: lifecycle !== 'active' || native.lowPower === true || thermal === 'serious' || thermal === 'critical'});
  }
  let current, key;
  function changed() {
    if (disposed) return;
    const next = read(), k = JSON.stringify(next);
    if (k === key) return;
    current = next; key = k;
    for (const fn of [...listeners]) { if (listeners.has(fn)) { try { fn(next); } catch (_) { /* isolate subscribers */ } } }
  }
  const docPipClosed = () => { setDocPipWindow(null); changed(); };
  function setDocPipWindow(next) {
    docPipWindow?.removeEventListener?.('pagehide', docPipClosed);
    docPipWindow = next || null;
    docPipWindow?.addEventListener?.('pagehide', docPipClosed);
  }
  setDocPipWindow(docPip?.window);
  changed();
  const onDocPipEnter = event => { setDocPipWindow(event?.window || docPip?.window); changed(); };

  function cancelScheduledQuery() {
    if (timer !== null) { win.clearTimeout(timer); timer = null; }
  }
  // Native monitor moves fan out during a drag. Coalesce OS requests and sample power
  // no more than once per minute when idle, never while the document is hidden.
  const schedule = () => {
    if (disposed || !desktop || pageSuspended || timer !== null) return;
    timer = win.setTimeout(() => {
      timer = null;
      if (disposed || pageSuspended) return;
      try { win.ipc.postMessage('{"cmd":"platform_snapshot"}'); } catch (_) {}
    }, 120);
  };
  const updatePowerSampling = () => {
    if (!desktop || disposed) return;
    const visible = !pageSuspended && !doc?.hidden && native.lifecycle !== 'background';
    if (!visible && powerTimer !== null) { win.clearInterval(powerTimer); powerTimer = null; }
    if (visible && powerTimer === null) powerTimer = win.setInterval(schedule, 60000);
  };
  const onSnapshot = event => {
    if (disposed) return;
    const v = event?.detail;
    if (v && typeof v === 'object') { native = v; changed(); updatePowerSampling(); }
  };
  const onVisibility = () => { changed(); updatePowerSampling(); schedule(); };
  const onPageHide = () => { pageSuspended = true; changed(); updatePowerSampling(); cancelScheduledQuery(); };
  const onPageShow = () => { pageSuspended = false; onVisibility(); };
  const mediaEvents = ['enterpictureinpicture','leavepictureinpicture','webkitpresentationmodechanged','loadedmetadata','emptied'];
  for (const event of mediaEvents) doc?.addEventListener?.(event, changed, true);
  win?.addEventListener?.('biro-platform-snapshot', onSnapshot);
  win?.addEventListener?.('pagehide', onPageHide);
  win?.addEventListener?.('pageshow', onPageShow);
  doc?.addEventListener?.('visibilitychange', onVisibility);
  docPip?.addEventListener?.('enter', onDocPipEnter);
  if (desktop) { win.__biroScheduleDesktopSnapshot = schedule; updatePowerSampling(); schedule(); }
  return Object.freeze({
    getSnapshot: () => current,
    subscribe(fn) {
      if (typeof fn !== 'function') throw new TypeError('listener must be a function');
      if (disposed) return () => {};
      listeners.add(fn); return () => listeners.delete(fn);
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      cancelScheduledQuery();
      if (desktop) {
        if (powerTimer !== null) { win.clearInterval(powerTimer); powerTimer = null; }
        if (win.__biroScheduleDesktopSnapshot === schedule) delete win.__biroScheduleDesktopSnapshot;
      }
      listeners.clear();
      win?.removeEventListener?.('biro-platform-snapshot', onSnapshot);
      win?.removeEventListener?.('pagehide', onPageHide);
      win?.removeEventListener?.('pageshow', onPageShow);
      doc?.removeEventListener?.('visibilitychange', onVisibility);
      docPip?.removeEventListener?.('enter', onDocPipEnter);
      setDocPipWindow(null);
      for (const event of mediaEvents) doc?.removeEventListener?.(event, changed, true);
    },
  });
}
const runtime = createPlatformRuntime(globalThis.window, globalThis.document);
if (typeof window !== 'undefined') window.BiroPlatformRuntime = runtime;
export const getPlatformRuntime = runtime.getSnapshot;
export const subscribePlatformRuntime = runtime.subscribe;
