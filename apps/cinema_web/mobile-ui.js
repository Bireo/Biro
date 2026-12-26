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
    const inQuickBar = Boolean(anchorEl.closest?.('#mobilePlayerQuickBar'));
    const gap = inQuickBar ? 38 : 8;
    const bottom = Math.max(pad, Math.round(vh - r.top + gap));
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

function openFloatingPopover(kind, anchorEl, html, { width = 220, prefer = 'above', replace = false } = {}) {
  ensurePopoverDom();
  if (!replace && activePopoverKind === kind && $('#mobilePopover')?.classList.contains('is-open')) {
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

let mobileLinesExpanded = false;

function renderLinesPopover(anchorEl, { replace = false } = {}) {
  if (!ctx) return;
  const streams = ctx.getActiveEpisodeStreams();
  const curIdx = ctx.state.player.streamIdx || 0;
  const limit = 8;
  const needsFold = streams.length > limit;
  const visibleIndices = [];
  if (!needsFold || mobileLinesExpanded) {
    for (let i = 0; i < streams.length; i++) visibleIndices.push(i);
  } else {
    for (let i = 0; i < Math.min(limit, streams.length); i++) visibleIndices.push(i);
    if (curIdx >= limit && curIdx < streams.length) visibleIndices.push(curIdx);
  }
  const hiddenCount = Math.max(0, streams.length - limit);
  openFloatingPopover(
    'lines',
    anchorEl,
    `<div class="m-pop-scroll" style="padding:4px 0">
      ${visibleIndices
        .map((idx) => {
          const st = streams[idx];
          const lbl = String(st.label || `线路 ${idx + 1}`).replace(/^[✦★•]\s*/, '');
          const qual = String(st.quality || '').split(/[·\s]/)[0] || '';
          return `<button class="m-menu-item ${idx === curIdx ? 'active' : ''}" data-m-line="${idx}">
              <span style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${esc(lbl)}</span>
              <span style="font-size:10px;opacity:0.7;flex-shrink:0;margin-left:6px">${idx === curIdx ? '✓' : esc(qual)}</span>
            </button>`;
        })
        .join('')}
      ${
        needsFold
          ? `<button class="m-menu-item" data-m-line-toggle="1" style="justify-content:center;opacity:0.75;font-size:11.5px">${
              mobileLinesExpanded ? '收起备用源 ▴' : `展开全部 (+${hiddenCount}) ▾`
            }</button>`
          : ''
      }
      <button class="m-menu-item" data-m-enrich-lines="1" style="justify-content:center;color:#60a5fa;font-size:11.5px;font-weight:600">✦ 补搜全站更多优选源</button>
    </div>`,
    { width: 214, prefer: 'above', replace }
  );
}

let mobileEpCloudMode = false;
let mobileCloudFolder = '';
let mobileCloudVisibleFiles = [];

function renderEpisodesPopover(anchorEl, { replace = false } = {}) {
  if (!ctx) return;
  const eps = ctx.state.player.detail?.episodes || [];
  const hasCloud = Boolean(ctx.hasActiveCloudShare?.());
  if (!hasCloud) mobileEpCloudMode = false;
  const showCloud = hasCloud && (eps.length === 0 || mobileEpCloudMode);

  if (showCloud) {
    const cloudInfo = ctx.getCloudShareState?.();
    const cached = cloudInfo?.cached;
    const switchLink = eps.length > 0 ? `<button type="button" data-m-ep-mode="episodes" style="background:none;border:none;color:var(--text-primary);font-size:11px;padding:0;cursor:pointer;opacity:0.85">切回剧集</button>` : '';
    if (!cached) {
      openFloatingPopover(
        'episodes',
        anchorEl,
        `<div class="m-pop-scroll">
          <div class="m-pop-label"><span>网盘目录</span>${switchLink}</div>
          <div style="padding:14px 4px;text-align:center;font-size:11.5px;opacity:0.7">正在读取目录…</div>
        </div>`,
        { width: 266, prefer: 'above' }
      );
      ctx.fetchCloudShareFiles?.().then(() => {
        if (activePopoverKind === 'episodes') renderEpisodesPopover(anchorEl, { replace: true });
      });
      return;
    }
    const allFiles = cached.files || [];
    const folders = cached.folders || [];
    if (!mobileCloudFolder || !folders.includes(mobileCloudFolder)) {
      mobileCloudFolder = folders[0] || '';
    }
    mobileCloudVisibleFiles = folders.length > 1 ? allFiles.filter((f) => f.folder === mobileCloudFolder) : allFiles;
    const selFid = cloudInfo?.selectedFid || '';
    openFloatingPopover(
      'episodes',
      anchorEl,
      `<div class="m-pop-scroll">
        <div class="m-pop-label"><span>网盘目录 (${allFiles.length})</span>${switchLink}</div>
        ${
          folders.length > 1
            ? `<div style="display:flex;gap:5px;overflow-x:auto;padding-bottom:6px;scrollbar-width:none">
                ${folders
                  .map(
                    (fl) =>
                      `<button class="m-chip ${fl === mobileCloudFolder ? 'active' : ''}" data-m-cloud-folder="${esc(fl)}" style="flex:0 0 auto;max-width:120px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;padding:4px 8px;font-size:11px">${esc(fl)}</button>`
                  )
                  .join('')}
              </div>`
            : ''
        }
        <div style="display:flex;flex-direction:column;gap:5px">
          ${
            mobileCloudVisibleFiles.length
              ? mobileCloudVisibleFiles
                  .map((f, idx) => {
                    const epTag = f.episode_guess ? `E${String(f.episode_guess).padStart(2, '0')} · ` : '';
                    return `<button class="m-chip ${f.fid === selFid ? 'active' : ''}" data-m-cloud-file="${idx}" style="text-align:left;padding:6px 8px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${esc(epTag + f.name)}</button>`;
                  })
                  .join('')
              : `<div style="padding:10px 4px;text-align:center;font-size:11.5px;opacity:0.7">${esc(cached.error || '暂无视频文件')}</div>`
          }
        </div>
      </div>`,
      { width: 266, prefer: 'above', replace }
    );
    return;
  }

  const curIdx = ctx.state.player.episodeIdx || 0;
  const cloudSwitch = hasCloud ? `<button type="button" data-m-ep-mode="cloud" style="background:none;border:none;color:var(--text-primary);font-size:11px;padding:0;cursor:pointer;opacity:0.85">网盘目录</button>` : `<span>第 ${curIdx + 1} 集</span>`;
  openFloatingPopover(
    'episodes',
    anchorEl,
    `<div class="m-pop-scroll">
      <div class="m-pop-label"><span>选集 (${eps.length})</span>${cloudSwitch}</div>
      <div class="m-ep-grid">
        ${eps
          .map((ep, idx) => {
            const lbl = String(ep.episode ?? idx + 1).padStart(2, '0');
            return `<button class="m-chip ${idx === curIdx ? 'active' : ''}" data-m-play-ep="${idx}" style="text-align:center;padding:6px 2px">${esc(lbl)}</button>`;
          })
          .join('')}
      </div>
    </div>`,
    { width: 244, prefer: 'above', replace }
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
  const tState = ctx?.tracksApi?.getState?.() || ctx?.tracksApi || {};
  const subTracks = Array.isArray(tState.subTracks) ? tState.subTracks : [];
  const activeSub = tState.activeSub ?? -1;
  const activeSubItem = subTracks.find((t, idx) => String(t.id ?? idx) === String(activeSub));
  const tracksHint = activeSubItem ? activeSubItem.label || activeSubItem.name || '已开启字幕' : '字幕关闭 · 默认音轨';
  const dmMeta = ctx?.getDanmakuMeta?.() || {};
  const dmCount = Number(dmMeta.count ?? 0);
  const dmBadgeText = dmMeta.source
    ? `${dmMeta.source}${dmCount > 0 ? ` · ${dmCount}条` : ''}`
    : dmCount > 0
      ? `${dmCount} 条弹幕`
      : '自动匹配';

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
          ['night_warm', '护眼'],
        ]
          .map(
            ([val, lbl]) =>
              `<button class="m-chip ${enh.lut === val ? 'active' : ''}" data-m-lut="${val}">${lbl}</button>`
          )
          .join('')}
      </div>

      <div class="m-pop-label"><span>定时关闭</span></div>
      <div class="m-pop-chips">
        ${[
          ['0', '关'],
          ['episode', '本集'],
          ['15', '15分'],
          ['30', '30分'],
        ]
          .map(
            ([val, lbl]) =>
              `<button class="m-chip ${String(s.player.sleepMode || '0') === val ? 'active' : ''}" data-m-sleep="${val}">${lbl}</button>`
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
          <div>音量增强 150%</div>
          <div class="m-pop-hint">人声与响度动态防破音</div>
        </div>
        <label class="ios-switch sm"><input type="checkbox" data-m-toggle="vol_boost" ${s.player.volumeBoostOn ? 'checked' : ''} /><i></i></label>
      </div>

      <div class="m-pop-row">
        <div>
          <div>自动跳过片头/尾</div>
          <div class="m-pop-hint">按本剧记忆片头与片尾</div>
        </div>
        <label class="ios-switch sm"><input type="checkbox" data-m-toggle="auto_skip" ${s.settings?.autoSkipIntro ? 'checked' : ''} /><i></i></label>
      </div>

      <div class="m-pop-row">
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
      <div class="m-pop-row">
        <div>
          <div>字幕与音轨</div>
          <div class="m-pop-hint">${esc(tracksHint)}</div>
        </div>
        <button class="m-chip" type="button" data-m-open-tracks="1">选择 ›</button>
      </div>

      <div class="m-pop-row">
        <div>
          <div>弹幕源</div>
          <div class="m-pop-hint">${esc(dmBadgeText)}</div>
        </div>
        <button class="m-chip" type="button" data-m-import-xml="1">导入 XML</button>
      </div>
    </div>
  `;
}

function renderMorePopover(anchorEl) {
  openFloatingPopover('more', anchorEl, buildMorePopoverHtml(), { width: 238, prefer: 'below' });
}

function buildTracksPopoverHtml() {
  const tState = ctx?.tracksApi?.getState?.() || ctx?.tracksApi || {};
  const subTracks = Array.isArray(tState.subTracks) ? tState.subTracks : [];
  const activeSub = tState.activeSub ?? -1;
  const subSize = tState.subSize || 'md';
  const subDelay = Number(tState.subDelay ?? 0);
  const audioTracks =
    Array.isArray(tState.audioTracks) && tState.audioTracks.length
      ? tState.audioTracks
      : [{ id: 0, label: '默认音轨' }];
  const activeAudio = tState.activeAudio ?? 0;
  const delayLabel = `${subDelay > 0 ? '+' : ''}${subDelay.toFixed(1)}s`;
  const subOffActive = String(activeSub) === '-1' || activeSub === null || activeSub === undefined || activeSub === '';

  return `
    <div class="m-pop-scroll">
      <div class="m-pop-label">
        <span>字幕轨道</span>
        <button class="m-chip" type="button" data-m-load-sub="1" style="padding:2px 7px;font-size:10.5px">+ 导入本地字幕</button>
      </div>
      <div class="m-pop-chips" style="margin-bottom:8px">
        <button class="m-chip ${subOffActive ? 'active' : ''}" type="button" data-m-sub-track="-1">关闭</button>
        ${subTracks
          .map((t, idx) => {
            const tid = t.id ?? idx;
            const label = t.label || t.name || t.lang || `字幕 ${idx + 1}`;
            return `<button class="m-chip ${String(activeSub) === String(tid) ? 'active' : ''}" type="button" data-m-sub-track="${esc(tid)}">${esc(label)}</button>`;
          })
          .join('')}
      </div>

      <div class="m-pop-label"><span>字幕字号</span></div>
      <div class="m-pop-chips" style="margin-bottom:8px">
        ${[
          ['sm', '小'],
          ['md', '中'],
          ['lg', '大'],
        ]
          .map(
            ([val, lbl]) =>
              `<button class="m-chip ${subSize === val ? 'active' : ''}" type="button" data-m-sub-size="${val}">${lbl}</button>`
          )
          .join('')}
      </div>

      <div class="m-pop-label"><span>同步偏移</span><span class="m-pop-hint">${esc(delayLabel)}</span></div>
      <div class="m-pop-chips" style="margin-bottom:8px">
        <button class="m-chip" type="button" data-m-sub-delay="-0.5">-0.5s</button>
        <button class="m-chip ${subDelay === 0 ? 'active' : ''}" type="button" data-m-sub-delay="0">归零</button>
        <button class="m-chip" type="button" data-m-sub-delay="0.5">+0.5s</button>
      </div>

      <div class="m-pop-label"><span>多音轨</span><span class="m-pop-hint">${esc(tState.audioHint || (audioTracks.length > 1 ? `${audioTracks.length} 音轨` : '默认原声'))}</span></div>
      <div class="m-pop-chips">
        ${audioTracks
          .map((t, idx) => {
            const aid = t.id ?? idx;
            const label = t.label || t.name || t.lang || `音轨 ${idx + 1}`;
            return `<button class="m-chip ${String(activeAudio) === String(aid) ? 'active' : ''}" type="button" data-m-audio-track="${esc(aid)}">${esc(label)}</button>`;
          })
          .join('')}
      </div>
    </div>
  `;
}

function renderTracksPopover(anchorEl) {
  openFloatingPopover('tracks', anchorEl, buildTracksPopoverHtml(), { width: 248, prefer: 'below' });
}

function buildDecodePopoverHtml() {
  const info = ctx?.getDecodeRouteInfo?.() || {
    route: 'auto',
    active: 'browser_native',
    reason: '原生硬解',
    telemetry: '',
    caps: null,
    ffmpegReady: false,
    hasHlsCompat: false,
  };
  const caps = info.caps;
  const badge = (label, c) => {
    const cls = !c ? '' : c.supported && c.powerEfficient ? 'active' : '';
    const mark = !c ? '·' : c.supported && c.powerEfficient ? '硬解' : c.supported ? '软解' : '无';
    return `<span class="m-chip ${cls}" style="pointer-events:none;font-size:10px;padding:3px 6px">${label} ${mark}</span>`;
  };
  const webcodecsAvail = typeof VideoDecoder === 'function' && info.webcodecsSupported !== false;
  const opts = [
    { key: 'auto', label: '智能最优', hint: '自动探测 4K 硬解与异常降级' },
    { key: 'browser_native', label: '原生直解', hint: '系统 VideoToolbox / MediaCodec' },
    { key: 'hls_mse', label: 'Hls.js MSE', hint: 'Web Worker 多线程硬解' },
    {
      key: 'webcodecs_hw',
      label: webcodecsAvail ? 'WebCodecs 硬解' : 'WebCodecs (不可用)',
      hint: 'GPU 硬解 4K HEVC/MKV',
      disabled: !webcodecsAvail,
    },
  ];
  if (info.hasHlsCompat) {
    opts.push({ key: 'hls_compat', label: 'AAC HLS', hint: '有声兼容流畅流' });
  }
  if (info.ffmpegReady) {
    opts.push({ key: 'remux_aac', label: '无损 Remux', hint: '视频直通 + AAC 音频' });
    opts.push({ key: 'ffmpeg_transcode', label: '全能软解转码', hint: '万能 H.264 + AAC 防黑屏' });
  }
  const activeMap = {
    browser_native: '原生硬解',
    hls_mse: 'MSE 硬解',
    webcodecs_hw: 'WebCodecs 硬解',
    hls_compat: 'AAC HLS',
    remux_aac: 'Remux',
    ffmpeg_transcode: '软解转码',
  };
  const extraBits = [];
  if (info.zeroCopy === true || info.zero_copy === true) extraBits.push('零拷贝直通');
  if (typeof info.prefetch === 'string' && info.prefetch) {
    extraBits.push(info.prefetch);
  } else if (info.prefetch && typeof info.prefetch === 'object') {
    const ahead = info.prefetch.aheadSec ?? info.prefetch.ahead_sec ?? info.prefetch.bufferedSec;
    const queued = info.prefetch.queued ?? info.prefetch.chunks;
    if (ahead != null) extraBits.push(`预取 ${Number(ahead).toFixed(1)}s`);
    else if (queued != null) extraBits.push(`预取 ${queued} 片`);
  } else if (info.prefetchActive === true) {
    extraBits.push('预取就绪');
  }
  const telemetryLine = [info.telemetry, ...extraBits].filter(Boolean).join(' · ');
  return `
    <div class="m-pop-scroll">
      <div class="m-pop-label"><span>本机 4K 编码探测</span></div>
      <div class="m-pop-chips" style="margin-bottom:8px">
        ${badge('H.264', caps?.h264_4k)}
        ${badge('HEVC', caps?.hevc_4k)}
        ${badge('AV1', caps?.av1_4k)}
        ${badge('VP9', caps?.vp9_4k)}
      </div>
      <div class="m-pop-label"><span>解码路线</span><span>${esc(activeMap[info.active] || '智能最优')}</span></div>
      <div class="m-pop-chips">
        ${opts
          .map(
            (o) =>
              `<button class="m-chip ${info.route === o.key ? 'active' : ''}" data-m-decode-route="${o.key}" title="${esc(o.hint)}"${o.disabled ? ' disabled style="opacity:0.42;cursor:not-allowed"' : ''}>${esc(o.label)}</button>`
          )
          .join('')}
      </div>
      <div class="m-pop-hint" style="margin-top:8px">${esc(info.reason)}</div>
      ${telemetryLine ? `<div class="m-pop-hint" style="margin-top:4px;opacity:0.78;white-space:nowrap;overflow:hidden;text-overflow:ellipsis">${esc(telemetryLine)}</div>` : ''}
    </div>
  `;
}

function renderDecodePopover(anchorEl) {
  openFloatingPopover('decode', anchorEl, buildDecodePopoverHtml(), { width: 242, prefer: 'above' });
}

function applyVideoFitMode(cover) {
  isFillMode = Boolean(cover);
  const fit = isFillMode ? 'cover' : 'contain';
  const v = $('#cinemaVideo');
  const c = $('#cinemaCanvas');
  const wc = $('#webcodecsCanvas');
  if (v) v.style.objectFit = fit;
  if (c) c.style.objectFit = fit;
  if (wc) wc.style.objectFit = fit;
}

function refreshActivePopover() {
  if (!isMobilePopoverOpen()) return;
  const pop = $('#mobilePopover');
  if (!pop) return;
  if (activePopoverKind === 'more') {
    pop.innerHTML = buildMorePopoverHtml();
  } else if (activePopoverKind === 'decode') {
    pop.innerHTML = buildDecodePopoverHtml();
  } else if (activePopoverKind === 'tracks') {
    pop.innerHTML = buildTracksPopoverHtml();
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
  const hasCloudShare = Boolean(ctx?.hasActiveCloudShare?.());
  $('#mQuickEpBtn')?.classList.toggle('hidden', eps.length <= 1 && !hasCloudShare);

  const speedPill = $('#mQuickSpeedBtn');
  if (speedPill && video) {
    const r = Number(video.playbackRate || 1);
    speedPill.textContent = `${r === 1 ? '1.0' : r}×`;
  }

  const decodePill = $('#mQuickDecodeBtn');
  if (decodePill) {
    const dInfo = ctx?.getDecodeRouteInfo?.();
    const active = dInfo?.active || 'auto';
    const route = dInfo?.route || 'auto';
    decodePill.classList.toggle('active', route !== 'auto');
    decodePill.textContent =
      route === 'ffmpeg_transcode' || active === 'ffmpeg_transcode'
        ? '软解转'
        : route === 'remux_aac' || active === 'remux_aac'
          ? 'Remux'
          : route === 'webcodecs_hw' || active === 'webcodecs_hw'
            ? 'WC硬解'
            : route === 'hls_compat'
              ? 'AAC流'
              : route === 'hls_mse'
                ? 'MSE'
                : route === 'browser_native'
                  ? '硬解'
                  : '解码';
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

  const lineToggleBtn = e.target.closest?.('[data-m-line-toggle]');
  if (lineToggleBtn) {
    haptic('light');
    mobileLinesExpanded = !mobileLinesExpanded;
    renderLinesPopover(activeAnchorEl || $('#mQuickLineBtn'), { replace: true });
    return;
  }

  const lineBtn = e.target.closest?.('[data-m-line]');
  if (lineBtn) {
    haptic('light');
    mobileLinesExpanded = false;
    ctx.switchLine(Number(lineBtn.dataset.mLine));
    closeMobileSheet();
    return;
  }

  const enrichBtn = e.target.closest?.('[data-m-enrich-lines]');
  if (enrichBtn) {
    haptic('light');
    enrichBtn.textContent = '全站补搜中…';
    const anchor = activeAnchorEl || $('#mQuickLineBtn');
    Promise.resolve(ctx.enrichLines?.()).then(() => {
      if (activePopoverKind === 'lines' && anchor) {
        renderLinesPopover(anchor, { replace: true });
      }
    });
    return;
  }

  const decodeBtn = e.target.closest?.('[data-m-decode-route]');
  if (decodeBtn) {
    if (decodeBtn.disabled) return;
    haptic('light');
    ctx.setDecodeRoute?.(decodeBtn.dataset.mDecodeRoute);
    closeMobileSheet();
    refreshMobilePlayerUi();
    return;
  }

  const epBtn = e.target.closest?.('[data-m-play-ep]');
  if (epBtn) {
    haptic('light');
    closeMobileSheet();
    ctx.switchEpisode(Number(epBtn.dataset.mPlayEp));
    return;
  }

  const epModeBtn = e.target.closest?.('[data-m-ep-mode]');
  if (epModeBtn) {
    haptic('light');
    mobileEpCloudMode = epModeBtn.dataset.mEpMode === 'cloud';
    renderEpisodesPopover(activeAnchorEl || $('#mQuickEpBtn'), { replace: true });
    return;
  }

  const cloudFolderBtn = e.target.closest?.('[data-m-cloud-folder]');
  if (cloudFolderBtn) {
    haptic('light');
    mobileCloudFolder = cloudFolderBtn.dataset.mCloudFolder || '';
    renderEpisodesPopover(activeAnchorEl || $('#mQuickEpBtn'), { replace: true });
    return;
  }

  const cloudFileBtn = e.target.closest?.('[data-m-cloud-file]');
  if (cloudFileBtn) {
    haptic('light');
    const f = mobileCloudVisibleFiles[Number(cloudFileBtn.dataset.mCloudFile)];
    closeMobileSheet();
    if (f) ctx.playCloudShareFile?.(f);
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

  const sleepBtn = e.target.closest?.('[data-m-sleep]');
  if (sleepBtn) {
    haptic('light');
    const desktopBtn = $(`#moreSleepRow [data-sleep="${sleepBtn.dataset.mSleep}"]`);
    if (desktopBtn) desktopBtn.click();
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

  const openTracksBtn = e.target.closest?.('[data-m-open-tracks]');
  if (openTracksBtn) {
    haptic('light');
    renderTracksPopover(activeAnchorEl || $('#mPlayerMoreBtn'));
    return;
  }

  const loadSubBtn = e.target.closest?.('[data-m-load-sub]');
  if (loadSubBtn) {
    haptic('light');
    const input = $('#localSubFileInput');
    if (input) {
      input.value = '';
      input.click();
    }
    return;
  }

  const importXmlBtn = e.target.closest?.('[data-m-import-xml]');
  if (importXmlBtn) {
    haptic('light');
    const input = $('#danmakuXmlInput');
    if (input) {
      input.value = '';
      input.click();
    }
    return;
  }

  const subTrackBtn = e.target.closest?.('[data-m-sub-track]');
  if (subTrackBtn) {
    haptic('light');
    const raw = subTrackBtn.dataset.mSubTrack;
    const id = /^-?\d+$/.test(raw) ? Number(raw) : raw;
    ctx.tracksApi?.selectSubtitle?.(id);
    refreshActivePopover();
    return;
  }

  const subSizeBtn = e.target.closest?.('[data-m-sub-size]');
  if (subSizeBtn) {
    haptic('light');
    ctx.tracksApi?.setSubSize?.(subSizeBtn.dataset.mSubSize);
    refreshActivePopover();
    return;
  }

  const subDelayBtn = e.target.closest?.('[data-m-sub-delay]');
  if (subDelayBtn) {
    haptic('light');
    const val = Number(subDelayBtn.dataset.mSubDelay);
    if (val === 0 && ctx.tracksApi?.resetSubDelay) {
      ctx.tracksApi.resetSubDelay();
    } else {
      ctx.tracksApi?.adjustSubDelay?.(val);
    }
    refreshActivePopover();
    return;
  }

  const audioTrackBtn = e.target.closest?.('[data-m-audio-track]');
  if (audioTrackBtn) {
    haptic('light');
    const raw = audioTrackBtn.dataset.mAudioTrack;
    const id = /^-?\d+$/.test(raw) ? Number(raw) : raw;
    ctx.tracksApi?.selectAudio?.(id);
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
  } else if (key === 'vol_boost') {
    const el = $('#toggleVolumeBoost');
    if (el) {
      el.checked = input.checked;
      el.dispatchEvent(new Event('change', { bubbles: true }));
    }
  } else if (key === 'auto_skip') {
    const el = $('#toggleSkipIntroOutro');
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
  $('#mQuickDecodeBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    ctx?.bumpHud?.();
    renderDecodePopover(e.currentTarget);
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
