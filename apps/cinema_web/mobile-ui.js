/**
 * Biro Isolated Mobile & iPad Interaction Engine v2
 * First-Principles Architecture:
 *  - ZERO full-width bottom drawers: uses Apple iOS compact floating Liquid Glass popovers
 *    anchored right beside trigger buttons (>70% video stays unobstructed!)
 *  - Mobile Silicon Thermal & Capability Guard:
 *    * Prunes heavy desktop-only features on phone (MEMC/RIFE, 18-layer 4K SR, RTX, manual ROI draw)
 *    * Auto-enforces mutual exclusion between GPU sharpening and iOS Vision OCR watermark removal
 *    * Hides non-functional watermark OCR toggle on Android/Web without native OCR engine
 *  - Q-Bounce Jelly Bottom Tab Bar Physics with pixel-exact offsetLeft/offsetWidth tracking
 */

const TAB_ORDER = ['home', 'all', 'calendar', 'library', 'profile'];

let ctx = null;
let activePopoverKind = null; // 'hero' | 'speed' | 'lines' | 'episodes' | 'more'
let activeAnchorEl = null;
let heroActionItemId = null;
let heroActionKind = 'movie';
let isScreenLocked = false;
let isFillMode = false;

const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));

function esc(str) {
  return String(str ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

function haptic(style = 'light') {
  try {
    window.__BIRO_NATIVE__?.haptic?.(style);
  } catch {
    // ignore
  }
}

function hasNativeMobileOcr() {
  return typeof window.__BIRO_NATIVE__?.ocrProbe === 'function';
}

/* ==================== Dynamic Touch Specular Highlight (Imitation Liquid Glass) ==================== */
function bindLiquidSpecularTracking() {
  document.addEventListener(
    'pointermove',
    (e) => {
      if (!document.body.classList.contains('imitation-glass')) return;
      const target = e.target?.closest?.('.mobile-tab-bar, .m-popover, .lg-surface');
      if (!target) return;
      const rect = target.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) return;
      const px = Math.max(0, Math.min(100, ((e.clientX - rect.left) / rect.width) * 100));
      const py = Math.max(0, Math.min(100, ((e.clientY - rect.top) / rect.height) * 100));
      target.style.setProperty('--lg-x', `${px.toFixed(1)}%`);
      target.style.setProperty('--lg-y', `${py.toFixed(1)}%`);
    },
    { passive: true }
  );
}

let lastRenderedTabIdx = 0;

function ensureThumbLens(thumb) {
  let lens = thumb.querySelector('.mobile-tab-thumb-lens');
  if (!lens) {
    lens = document.createElement('span');
    lens.className = 'mobile-tab-thumb-lens';
    thumb.appendChild(lens);
  }
  return lens;
}

function triggerClassAnim(el, cls) {
  if (!el) return;
  el.classList.remove(cls);
  void el.offsetWidth;
  el.classList.add(cls);
  el.addEventListener(
    'animationend',
    (e) => {
      if (e.target === el) el.classList.remove(cls);
    },
    { once: true }
  );
}

/* ==================== Pixel-Exact iOS 26 Liquid Glass Dock (Zero Jitter, Unified Optical Coupling) ==================== */
export function syncMobileTabBarThumb(
  overrideIdx = null,
  { dragging = false, stretchX = 1.0, popIdx = -1, animateJump = false, landDrop = false } = {}
) {
  const bar = $('#mobileTabBar');
  const thumb = $('#mobileTabThumb');
  if (!bar || !thumb || !ctx) return;

  const lens = ensureThumbLens(thumb);
  const activeTab = overrideIdx != null ? TAB_ORDER[overrideIdx] : ctx.mapViewToMobileTab(ctx.getView());
  const items = $$('.mobile-tab-item', bar);
  let activeIdx = 0;
  items.forEach((btn, idx) => {
    const isAct = btn.dataset.mtab === activeTab;
    btn.classList.toggle('active', isAct);
    if (isAct) activeIdx = idx;
    if (idx === popIdx) {
      triggerClassAnim(btn, 'just-popped');
    }
  });
  // Optical proximity coupling so neighboring tabs subtly respond to the refractive lens
  items.forEach((btn, idx) => {
    const dist = Math.abs(idx - activeIdx);
    btn.dataset.prox = dist <= 1 ? String(dist) : '2';
  });

  const movedDist = Math.abs(activeIdx - lastRenderedTabIdx);
  lastRenderedTabIdx = activeIdx;

  const activeBtn = items[activeIdx];
  if (activeBtn && activeBtn.offsetWidth > 0) {
    thumb.style.left = '0px';
    thumb.style.width = `${activeBtn.offsetWidth}px`;
    thumb.style.transform = `translate3d(${activeBtn.offsetLeft}px, 0, 0)`;
    const centerPct = ((activeBtn.offsetLeft + activeBtn.offsetWidth * 0.5) / Math.max(1, bar.clientWidth)) * 100;
    bar.style.setProperty('--dock-light-x', `${centerPct.toFixed(1)}%`);
  } else {
    const count = Math.max(1, items.length);
    thumb.style.left = '4px';
    thumb.style.width = `calc((100% - 8px) / ${count})`;
    thumb.style.transform = `translate3d(${activeIdx * 100}%, 0, 0)`;
    bar.style.setProperty('--dock-light-x', `${(((activeIdx + 0.5) / count) * 100).toFixed(1)}%`);
  }

  bar.classList.toggle('is-scrubbing', dragging);
  if (dragging) {
    const sx = Math.min(1.16, Math.max(1.06, stretchX));
    const sy = Math.max(0.96, Math.min(1.08, 1.15 / sx));
    lens.style.setProperty('--scrub-sx', sx.toFixed(3));
    lens.style.setProperty('--scrub-sy', sy.toFixed(3));
    lens.classList.remove('is-morphing', 'is-landing');
  } else if (animateJump && movedDist > 0) {
    lens.classList.remove('is-landing');
    triggerClassAnim(lens, 'is-morphing');
  } else if (landDrop) {
    lens.classList.remove('is-morphing');
    triggerClassAnim(lens, 'is-landing');
  }
}

function bindJellyTabBar() {
  const bar = $('#mobileTabBar');
  if (!bar || bar.dataset.jellyBound) return;
  bar.dataset.jellyBound = '1';

  let active = false;
  let isDragging = false;
  let startX = 0;
  let lastX = 0;
  let lastIdx = -1;

  const idxFromX = (clientX) => {
    const rect = bar.getBoundingClientRect();
    const rel = Math.max(0, Math.min(0.9999, (clientX - rect.left) / Math.max(1, rect.width)));
    return Math.min(TAB_ORDER.length - 1, Math.floor(rel * TAB_ORDER.length));
  };

  bar.addEventListener('pointerdown', (e) => {
    if (e.button !== 0 && e.pointerType === 'mouse') return;
    active = true;
    isDragging = false;
    startX = e.clientX;
    lastX = e.clientX;
    lastIdx = idxFromX(e.clientX);
    bar.setPointerCapture?.(e.pointerId);
    const rect = bar.getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) {
      const pctX = (((e.clientX - rect.left) / rect.width) * 100).toFixed(1);
      bar.style.setProperty('--lg-x', `${pctX}%`);
      bar.style.setProperty('--lg-y', `${(((e.clientY - rect.top) / rect.height) * 100).toFixed(1)}%`);
    }
  });

  bar.addEventListener('pointermove', (e) => {
    if (!active) return;
    const totalDx = Math.abs(e.clientX - startX);
    if (!isDragging && totalDx > 6) {
      isDragging = true;
    }
    if (!isDragging) return;
    const vx = Math.abs(e.clientX - lastX);
    lastX = e.clientX;
    const stretch = 1.07 + Math.min(0.09, vx * 0.006);
    const idx = idxFromX(e.clientX);
    if (idx !== lastIdx) {
      lastIdx = idx;
      haptic('light');
    }
    syncMobileTabBarThumb(idx, { dragging: true, stretchX: stretch });
  });

  const finish = (e) => {
    if (!active) return;
    active = false;
    const wasDragging = isDragging;
    isDragging = false;
    const idx = e && Number.isFinite(e.clientX) ? idxFromX(e.clientX) : lastIdx;
    const finalIdx = idx >= 0 ? idx : 0;
    const target = TAB_ORDER[finalIdx];
    syncMobileTabBarThumb(finalIdx, {
      dragging: false,
      popIdx: finalIdx,
      animateJump: !wasDragging,
      landDrop: wasDragging,
    });
    if (target && ctx) {
      haptic('light');
      ctx.navigate(target);
    }
    lastIdx = -1;
  };

  bar.addEventListener('pointerup', finish);
  bar.addEventListener('pointercancel', () => {
    active = false;
    isDragging = false;
    lastIdx = -1;
    syncMobileTabBarThumb(null, { dragging: false, landDrop: true });
  });
}

/* ==================== Compact Anchored Floating Liquid Glass Popover System ==================== */
function ensurePopoverDom() {
  if ($('#mobilePopover')) return;
  const layer = document.createElement('div');
  layer.id = 'mobilePopoverLayer';
  layer.className = 'm-popover-layer';
  layer.addEventListener('pointerdown', (e) => {
    if (e.target === layer) {
      e.stopPropagation();
      closeMobileSheet();
    }
  });

  const pop = document.createElement('div');
  pop.id = 'mobilePopover';
  pop.className = 'm-popover lg-surface';
  pop.setAttribute('role', 'menu');
  pop.addEventListener('pointerdown', (e) => e.stopPropagation());
  pop.addEventListener('click', (e) => {
    e.stopPropagation();
    handlePopoverClick(e);
  });
  pop.addEventListener('change', (e) => {
    e.stopPropagation();
    handlePopoverChange(e);
  });

  document.body.appendChild(layer);
  document.body.appendChild(pop);
}

function positionPopover(pop, anchorEl, { width = 220, prefer = 'above' } = {}) {
  const vw = window.innerWidth || 393;
  const vh = window.innerHeight || 852;
  const pad = 10;
  const w = Math.min(width, vw - pad * 2);
  pop.style.width = `${w}px`;
  pop.style.top = '';
  pop.style.bottom = '';
  pop.style.left = '';
  pop.style.right = '';

  if (!anchorEl) {
    pop.style.right = `${pad}px`;
    pop.style.top = '58px';
    pop.style.transformOrigin = 'top right';
    return;
  }

  const r = anchorEl.getBoundingClientRect();
  let left = r.right - w;
  if (left < pad) left = Math.max(pad, r.left);
  if (left + w > vw - pad) left = vw - pad - w;
  pop.style.left = `${Math.round(left)}px`;

  if (prefer === 'below' || r.top < vh * 0.42) {
    const top = Math.min(vh - 180, Math.round(r.bottom + 8));
    pop.style.top = `${top}px`;
    pop.style.transformOrigin = `${Math.round(Math.max(16, Math.min(w - 16, r.left + r.width * 0.5 - left)))}px top`;
  } else {
    const bottom = Math.max(pad, Math.round(vh - r.top + 8));
    pop.style.bottom = `${bottom}px`;
    pop.style.transformOrigin = `${Math.round(Math.max(16, Math.min(w - 16, r.left + r.width * 0.5 - left)))}px bottom`;
  }
}

export function isMobilePopoverOpen() {
  return Boolean(activePopoverKind && $('#mobilePopover')?.classList.contains('is-open'));
}

export function closeMobileSheet() {
  activePopoverKind = null;
  activeAnchorEl = null;
  $('#mobilePopover')?.classList.remove('is-open');
  $('#mobilePopoverLayer')?.classList.remove('is-open');
}

function openFloatingPopover(kind, anchorEl, html, { width = 220, prefer = 'above' } = {}) {
  ensurePopoverDom();
  if (activePopoverKind === kind && $('#mobilePopover')?.classList.contains('is-open')) {
    closeMobileSheet();
    return;
  }
  activePopoverKind = kind;
  activeAnchorEl = anchorEl;
  const pop = $('#mobilePopover');
  pop.innerHTML = html;
  positionPopover(pop, anchorEl, { width, prefer });
  $('#mobilePopoverLayer')?.classList.add('is-open');
  requestAnimationFrame(() => pop.classList.add('is-open'));
  haptic('light');
}

/* ==================== Hero Compact ⋯ Context Menu (172px Floating Glass) ==================== */
export function openHeroActionSheet(itemId, kind = 'movie', anchorEl = null) {
  heroActionItemId = itemId;
  heroActionKind = kind || 'movie';
  openFloatingPopover(
    'hero',
    anchorEl,
    `
      <button class="m-menu-item" data-m-hero-act="detail">
        <span>影片详情</span>
        <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="9"></circle><path d="M12 16v-4M12 8h.01"></path></svg>
      </button>
      <button class="m-menu-item" data-m-hero-act="shuffle">
        <span>换一批精选</span>
        <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M21 12a9 9 0 1 1-2.64-6.36L21 8"></path><path d="M21 3v5h-5"></path></svg>
      </button>
      <button class="m-menu-item danger" data-m-hero-act="dislike">
        <span>不感兴趣</span>
        <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="9"></circle><path d="m4.9 4.9 14.2 14.2"></path></svg>
      </button>
    `,
    { width: 168, prefer: 'above' }
  );
}

/* ==================== Mobile Player Floating Glass Popovers ==================== */
function renderSpeedPopover(anchorEl) {
  const curRate = Number($('#cinemaVideo')?.playbackRate || 1);
  const rates = [2.0, 1.5, 1.25, 1.0, 0.75, 0.5];
  openFloatingPopover(
    'speed',
    anchorEl,
    rates
      .map(
        (r) =>
          `<button class="m-menu-item ${Math.abs(curRate - r) < 0.01 ? 'active' : ''}" data-m-rate="${r}">
            <span>${r === 1 ? '1.0× 正常' : `${r}×`}</span>
            ${Math.abs(curRate - r) < 0.01 ? '<span>✓</span>' : ''}
          </button>`
      )
      .join(''),
    { width: 124, prefer: 'above' }
  );
}

function renderLinesPopover(anchorEl) {
  if (!ctx) return;
  const streams = ctx.getActiveEpisodeStreams();
  const curIdx = ctx.state.player.streamIdx || 0;
  openFloatingPopover(
    'lines',
    anchorEl,
    `<div class="m-pop-scroll" style="padding:4px 0">
      ${streams
        .map(
          (st, idx) =>
            `<button class="m-menu-item ${idx === curIdx ? 'active' : ''}" data-m-line="${idx}">
              <span style="overflow:hidden;text-overflow:ellipsis">${esc(st.label || `线路 ${idx + 1}`)}</span>
              ${idx === curIdx ? '<span>✓</span>' : ''}
            </button>`
        )
        .join('')}
    </div>`,
    { width: 176, prefer: 'above' }
  );
}

function renderEpisodesPopover(anchorEl) {
  if (!ctx) return;
  const eps = ctx.state.player.detail?.episodes || [];
  const curIdx = ctx.state.player.episodeIdx || 0;
  openFloatingPopover(
    'episodes',
    anchorEl,
    `<div class="m-pop-scroll">
      <div class="m-pop-label"><span>选集 (${eps.length})</span><span>第 ${curIdx + 1} 集</span></div>
      <div class="m-ep-grid">
        ${eps
          .map((ep, idx) => {
            const lbl = String(ep.episode ?? idx + 1).padStart(2, '0');
            return `<button class="m-chip ${idx === curIdx ? 'active' : ''}" data-m-play-ep="${idx}" style="text-align:center;padding:6px 2px">${esc(lbl)}</button>`;
          })
          .join('')}
      </div>
    </div>`,
    { width: 244, prefer: 'above' }
  );
}

function getMobileSrTier(sr) {
  if (!sr || sr === 'off') return 'off';
  if (sr === 'cas_light') return 'cas_light';
  return 'anime4k_small';
}

function applyMobileSuperRes(nextVal) {
  if (!ctx) return;
  const hadWm = nextVal !== 'off' && (ctx.state.player.enhancement?.purify?.watermark_mode || 'off') !== 'off';
  if (hadWm) {
    ctx.setWatermarkMode('off');
  }
  // Always keep MEMC off on phone/iPad
  ctx.state.player.enhancement.interp = 'off';
  ctx.setEnhancementField('super_res', nextVal);
  if (hadWm) {
    ctx.showGestureToast('为防发热掉帧，已自动暂停去水印', 1700);
  } else if (nextVal === 'cas_light') {
    ctx.showGestureToast('已开启 L1 清晰锐化 (CAS)', 1200);
  } else if (nextVal === 'anime4k_small') {
    ctx.showGestureToast('已开启 L2 轻量超分 (Anime4K-S · 温控护航)', 1500);
  } else {
    ctx.showGestureToast('已切回原画省电', 1100);
  }
  refreshMobilePlayerUi();
}

function buildMorePopoverHtml() {
  if (!ctx) return '';
  const s = ctx.state;
  const enh = s.player.enhancement || {};
  const pur = enh.purify || {};
  const wmActive = (pur.watermark_mode || 'off') !== 'off';
  const canOcr = hasNativeMobileOcr();
  const srTier = getMobileSrTier(enh.super_res);
  const isIpad = document.body.classList.contains('biro-ipad');
  const srHint =
    srTier === 'anime4k_small'
      ? isIpad
        ? '≤900p 温控'
        : '≤720p 温控'
      : srTier === 'cas_light'
        ? '轻量 CAS'
        : '硬解省电';

  return `
    <div class="m-pop-scroll">
      <div class="m-pop-label"><span>画质增强</span><span class="m-pop-hint">${srHint}</span></div>
      <div class="m-pop-chips">
        ${[
          ['off', '原画省电'],
          ['cas_light', 'L1 锐化'],
          ['anime4k_small', 'L2 轻超分'],
        ]
          .map(
            ([val, lbl]) =>
              `<button class="m-chip ${srTier === val ? 'active' : ''}" data-m-sr="${val}">${lbl}</button>`
          )
          .join('')}
      </div>

      <div class="m-pop-label"><span>色彩</span></div>
      <div class="m-pop-chips">
        ${[
          ['none', '原色'],
          ['cinema_vivid', '臻彩'],
          ['anime_clear', '动漫'],
          ['night_warm', '暖光'],
        ]
          .map(
            ([val, lbl]) =>
              `<button class="m-chip ${enh.lut === val ? 'active' : ''}" data-m-lut="${val}">${lbl}</button>`
          )
          .join('')}
      </div>

      <div class="m-pop-label"><span>画面比例</span></div>
      <div class="m-pop-chips">
        <button class="m-chip ${!isFillMode ? 'active' : ''}" data-m-fit="contain">适应</button>
        <button class="m-chip ${isFillMode ? 'active' : ''}" data-m-fit="cover">满屏</button>
      </div>

      <div class="m-pop-row" style="margin-top:8px">
        <div>
          <div>去插播广告</div>
          <div class="m-pop-hint">切片层剔除 · 零耗电</div>
        </div>
        <label class="ios-switch sm"><input type="checkbox" data-m-toggle="purify_hls" ${pur.clean_hls_ads !== false ? 'checked' : ''} /><i></i></label>
      </div>

      ${
        canOcr
          ? `<div class="m-pop-row">
              <div>
                <div>智能去水印</div>
                <div class="m-pop-hint">Vision 引擎 · 与画质增强互斥</div>
              </div>
              <label class="ios-switch sm"><input type="checkbox" data-m-toggle="mobile_wm" ${wmActive ? 'checked' : ''} /><i></i></label>
            </div>`
          : `<div class="m-pop-row">
              <div>
                <div>黑边净化</div>
                <div class="m-pop-hint">宽屏黑边硬字无损清零</div>
              </div>
              <label class="ios-switch sm"><input type="checkbox" data-m-toggle="purify_lb" ${pur.clean_letterbox_ads !== false ? 'checked' : ''} /><i></i></label>
            </div>`
      }
    </div>
  `;
}

function renderMorePopover(anchorEl) {
  openFloatingPopover('more', anchorEl, buildMorePopoverHtml(), { width: 238, prefer: 'below' });
}

function applyVideoFitMode(cover) {
  isFillMode = Boolean(cover);
  const fit = isFillMode ? 'cover' : 'contain';
  const v = $('#cinemaVideo');
  const c = $('#cinemaCanvas');
  if (v) v.style.objectFit = fit;
  if (c) c.style.objectFit = fit;
}

function refreshActivePopover() {
  if (!isMobilePopoverOpen()) return;
  const pop = $('#mobilePopover');
  if (!pop) return;
  if (activePopoverKind === 'more') {
    pop.innerHTML = buildMorePopoverHtml();
  }
}

export function refreshMobilePlayerUi() {
  if (!ctx) return;
  const s = ctx.state;
  const video = $('#cinemaVideo');
  const paused = Boolean(video?.paused);

  const centerPlay = $('#mCenterPlayBtn');
  if (centerPlay) centerPlay.classList.toggle('is-paused', paused);

  const curEl = $('#mTimeCurrent');
  const totEl = $('#mTimeTotal');
  if (curEl) curEl.textContent = $('#timeCurrent')?.textContent || '00:00';
  if (totEl) totEl.textContent = $('#timeTotal')?.textContent || '00:00';

  const dmOn = Boolean(s.settings?.danmakuEnabled);
  $('#mQuickDanmakuBtn')?.classList.toggle('active', dmOn);

  const sharpBtn = $('#mQuickSharpBtn');
  if (sharpBtn) {
    const srTier = getMobileSrTier(s.player.enhancement?.super_res);
    sharpBtn.classList.toggle('active', srTier !== 'off');
    sharpBtn.textContent = srTier === 'anime4k_small' ? 'L2 超分' : srTier === 'cas_light' ? 'L1 锐化' : '画质';
  }

  const eps = s.player.detail?.episodes || [];
  $('#mQuickEpBtn')?.classList.toggle('hidden', eps.length <= 1);

  const speedPill = $('#mQuickSpeedBtn');
  if (speedPill && video) {
    const r = Number(video.playbackRate || 1);
    speedPill.textContent = `${r === 1 ? '1.0' : r}×`;
  }

  refreshActivePopover();
}

/* ==================== Popover Action Handlers (with Mobile Thermal Mutual Exclusion) ==================== */
function handlePopoverClick(e) {
  if (!ctx) return;

  const heroBtn = e.target.closest?.('[data-m-hero-act]');
  if (heroBtn) {
    const act = heroBtn.dataset.mHeroAct;
    closeMobileSheet();
    haptic('light');
    if (act === 'detail' && heroActionItemId) ctx.openDetail(heroActionKind, heroActionItemId);
    else if (act === 'shuffle') ctx.shuffleHero();
    else if (act === 'dislike' && heroActionItemId) ctx.dislikeHero(heroActionItemId);
    return;
  }

  const rateBtn = e.target.closest?.('[data-m-rate]');
  if (rateBtn) {
    haptic('light');
    ctx.setPlaybackRate(Number(rateBtn.dataset.mRate));
    closeMobileSheet();
    refreshMobilePlayerUi();
    return;
  }

  const lineBtn = e.target.closest?.('[data-m-line]');
  if (lineBtn) {
    haptic('light');
    ctx.switchLine(Number(lineBtn.dataset.mLine));
    closeMobileSheet();
    return;
  }

  const epBtn = e.target.closest?.('[data-m-play-ep]');
  if (epBtn) {
    haptic('light');
    closeMobileSheet();
    ctx.switchEpisode(Number(epBtn.dataset.mPlayEp));
    return;
  }

  const srBtn = e.target.closest?.('[data-m-sr]');
  if (srBtn) {
    haptic('light');
    applyMobileSuperRes(srBtn.dataset.mSr);
    return;
  }

  const lutBtn = e.target.closest?.('[data-m-lut]');
  if (lutBtn) {
    haptic('light');
    ctx.setEnhancementField('lut', lutBtn.dataset.mLut);
    refreshActivePopover();
    return;
  }

  const fitBtn = e.target.closest?.('[data-m-fit]');
  if (fitBtn) {
    haptic('light');
    applyVideoFitMode(fitBtn.dataset.mFit === 'cover');
    ctx.showGestureToast(isFillMode ? '已切换满屏铺满' : '已切换比例适应', 1100);
    refreshActivePopover();
    return;
  }

  const actBtn = e.target.closest?.('[data-m-action]');
  if (actBtn) {
    const act = actBtn.dataset.mAction;
    closeMobileSheet();
    if (act === 'lock') setPlayerLocked(true);
    else if (act === 'pip') $('#playerPipBtn')?.click();
  }
}

function handlePopoverChange(e) {
  const input = e.target;
  const key = input?.dataset?.mToggle;
  if (!key || !ctx) return;
  haptic('light');

  if (key === 'mobile_wm') {
    if (input.checked) {
      // Thermal mutual exclusion: disable GPU sharpening when running Vision OCR watermark removal
      if (ctx.state.player.enhancement?.super_res !== 'off') {
        ctx.setEnhancementField('super_res', 'off');
        ctx.showGestureToast('为防发热掉帧，已切回原画省电以运行去水印', 1800);
      }
      ctx.setWatermarkMode('auto_temporal');
    } else {
      ctx.setWatermarkMode('off');
    }
    refreshActivePopover();
  } else if (key === 'purify_hls') {
    const el = $('#togglePurifyHls');
    if (el) {
      el.checked = input.checked;
      el.dispatchEvent(new Event('change', { bubbles: true }));
    }
  } else if (key === 'purify_lb') {
    const el = $('#togglePurifyLetterbox');
    if (el) {
      el.checked = input.checked;
      el.dispatchEvent(new Event('change', { bubbles: true }));
    }
  } else if (key === 'danmaku') {
    const el = $('#toggleDanmakuChk');
    if (el) {
      el.checked = input.checked;
      el.dispatchEvent(new Event('change', { bubbles: true }));
    }
  }
}

/* ==================== Screen Lock & Mobile Player Chrome Bindings ==================== */
function setPlayerLocked(locked) {
  isScreenLocked = Boolean(locked);
  const stage = $('#playerStage');
  stage?.classList.toggle('is-locked', isScreenLocked);
  if (isScreenLocked) {
    closeMobileSheet();
    ctx?.showGestureToast?.('屏幕已锁定，点击左侧图标解锁', 1500);
  } else {
    ctx?.bumpHud?.();
    ctx?.showGestureToast?.('屏幕已解锁', 1100);
  }
}

export function isMobilePlayerLocked() {
  return isScreenLocked;
}

export function resetMobilePlayerState() {
  isScreenLocked = false;
  applyVideoFitMode(false);
  $('#playerStage')?.classList.remove('is-locked');
  closeMobileSheet();
}

function bindMobilePlayerButtons() {
  $('#mCenterPlayBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    haptic('light');
    ctx?.togglePlayPause(false);
    refreshMobilePlayerUi();
  });
  $('#mUnlockBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    haptic('medium');
    setPlayerLocked(false);
  });
  $('#mPlayerLockBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    haptic('medium');
    setPlayerLocked(true);
  });
  $('#mPlayerPipBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    haptic('light');
    closeMobileSheet();
    $('#playerPipBtn')?.click();
  });
  $('#mPlayerCastBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    haptic('light');
    closeMobileSheet();
    $('#playerCastBtn')?.click();
  });
  $('#mPlayerMoreBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    ctx?.bumpHud?.();
    renderMorePopover(e.currentTarget);
  });
  $('#mQuickDanmakuBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    haptic('light');
    ctx?.bumpHud?.();
    const el = $('#toggleDanmakuChk');
    if (el) {
      el.checked = !el.checked;
      el.dispatchEvent(new Event('change', { bubbles: true }));
      ctx?.showGestureToast?.(el.checked ? '弹幕已开启' : '弹幕已关闭', 1100);
    }
    setTimeout(refreshMobilePlayerUi, 0);
  });
  $('#mQuickSharpBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    haptic('light');
    ctx?.bumpHud?.();
    if (!ctx) return;
    const cur = getMobileSrTier(ctx.state.player.enhancement?.super_res);
    const next = cur === 'off' ? 'cas_light' : cur === 'cas_light' ? 'anime4k_small' : 'off';
    applyMobileSuperRes(next);
  });
  $('#mQuickEpBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    ctx?.bumpHud?.();
    renderEpisodesPopover(e.currentTarget);
  });
  $('#mQuickSpeedBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    ctx?.bumpHud?.();
    renderSpeedPopover(e.currentTarget);
  });
  $('#mQuickLineBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    ctx?.bumpHud?.();
    renderLinesPopover(e.currentTarget);
  });
  $('#mQuickFsBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    haptic('light');
    closeMobileSheet();
    ctx?.toggleFullscreen();
  });
}

export function initMobileUi(bridgeCtx) {
  ctx = bridgeCtx;
  bindLiquidSpecularTracking();
  bindJellyTabBar();
  bindMobilePlayerButtons();
  ensurePopoverDom();

  // Delegate Hero ⋯ compact floating glass menu
  $('#appMain')?.addEventListener('click', (e) => {
    const moreBtn = e.target.closest?.('[data-hero-more]');
    if (moreBtn) {
      e.stopPropagation();
      openHeroActionSheet(moreBtn.dataset.heroMore, moreBtn.dataset.kind || 'movie', moreBtn);
    }
  });

  window.addEventListener(
    'resize',
    () => {
      closeMobileSheet();
      requestAnimationFrame(() => syncMobileTabBarThumb());
    },
    { passive: true }
  );
}
