/**
 * Biro Isolated Mobile & iPad Interaction Engine
 * Zero impact on PC Desktop — strictly operates when body.biro-mobile or body.biro-ipad is active.
 * Provides:
 *  - Q-Bounce Jelly Tab Bar Physics + Dynamic Touch Specular Highlight (Imitation Liquid Glass)
 *  - Hero Quick Action Sheet (查看详情 / 换一批 / 不感兴趣)
 *  - Unified 4-Tab Mobile Cinema Player Bottom Sheet (选集 / 画质 / 净化 / 更多) with rubber-band swipe dismiss
 *  - Mobile Center Transport Controls (-10s / Play-Pause / +10s) & Screen Lock Mode
 */

const TAB_ORDER = ['home', 'all', 'calendar', 'library', 'settings'];

let ctx = null;
let activeSheetKind = null; // 'player' | 'hero'
let playerSheetTab = 'quality'; // 'episodes' | 'quality' | 'purify' | 'more'
let heroActionItemId = null;
let heroActionKind = 'movie';
let isScreenLocked = false;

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

/* ==================== Dynamic Specular Highlight for Imitation Liquid Glass ==================== */
function bindLiquidSpecularTracking() {
  document.addEventListener(
    'pointermove',
    (e) => {
      if (!document.body.classList.contains('imitation-glass')) return;
      const target = e.target?.closest?.('.mobile-tab-bar, .m-sheet, .lg-surface');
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

/* ==================== Q-Bounce Jelly Bottom Tab Bar Physics ==================== */
export function syncMobileTabBarThumb(overrideIdx = null, { dragging = false, stretchX = 1.0, popIdx = -1 } = {}) {
  const bar = $('#mobileTabBar');
  const thumb = $('#mobileTabThumb');
  if (!bar || !thumb || !ctx) return;

  const activeTab = overrideIdx != null ? TAB_ORDER[overrideIdx] : ctx.mapViewToMobileTab(ctx.getView());
  const items = $$('.mobile-tab-item', bar);
  let activeIdx = 0;
  items.forEach((btn, idx) => {
    const isAct = btn.dataset.mtab === activeTab;
    btn.classList.toggle('active', isAct);
    if (isAct) activeIdx = idx;
    if (idx === popIdx) {
      btn.classList.remove('just-popped');
      void btn.offsetWidth;
      btn.classList.add('just-popped');
    }
  });

  const sx = dragging ? Math.min(1.14, Math.max(1.04, stretchX)) : 1.0;
  const sy = dragging ? Math.max(0.88, 1 / sx) : 1.0;
  const activeBtn = items[activeIdx];
  if (activeBtn && activeBtn.offsetWidth > 0) {
    thumb.style.left = '0px';
    thumb.style.width = `${activeBtn.offsetWidth}px`;
    thumb.style.transform = `translate3d(${activeBtn.offsetLeft}px, 0, 0) scaleX(${sx.toFixed(3)}) scaleY(${sy.toFixed(3)})`;
  } else {
    const count = Math.max(1, items.length);
    thumb.style.left = '5px';
    thumb.style.width = `calc((100% - 10px) / ${count})`;
    thumb.style.transform = `translate3d(${activeIdx * 100}%, 0, 0) scaleX(${sx.toFixed(3)}) scaleY(${sy.toFixed(3)})`;
  }
  bar.classList.toggle('is-scrubbing', dragging);
}

function bindJellyTabBar() {
  const bar = $('#mobileTabBar');
  if (!bar || bar.dataset.jellyBound) return;
  bar.dataset.jellyBound = '1';

  let active = false;
  let lastIdx = -1;
  let lastX = 0;

  const idxFromX = (clientX) => {
    const rect = bar.getBoundingClientRect();
    const rel = Math.max(0, Math.min(0.9999, (clientX - rect.left) / Math.max(1, rect.width)));
    return Math.min(TAB_ORDER.length - 1, Math.floor(rel * TAB_ORDER.length));
  };

  bar.addEventListener('pointerdown', (e) => {
    if (e.button !== 0 && e.pointerType === 'mouse') return;
    active = true;
    lastX = e.clientX;
    bar.setPointerCapture?.(e.pointerId);
    const idx = idxFromX(e.clientX);
    lastIdx = idx;
    syncMobileTabBarThumb(idx, { dragging: true, stretchX: 1.07 });
  });

  bar.addEventListener('pointermove', (e) => {
    if (!active) return;
    const vx = Math.abs(e.clientX - lastX);
    lastX = e.clientX;
    const stretch = 1.06 + Math.min(0.12, vx * 0.008);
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
    const idx = e && Number.isFinite(e.clientX) ? idxFromX(e.clientX) : lastIdx;
    const finalIdx = idx >= 0 ? idx : 0;
    const target = TAB_ORDER[finalIdx];
    syncMobileTabBarThumb(finalIdx, { dragging: false, popIdx: finalIdx });
    if (target && ctx) {
      haptic('light');
      ctx.navigate(target);
    }
    lastIdx = -1;
  };

  bar.addEventListener('pointerup', finish);
  bar.addEventListener('pointercancel', () => {
    active = false;
    lastIdx = -1;
    syncMobileTabBarThumb();
  });
}

/* ==================== Rubber-Band Swipe-to-Dismiss Bottom Sheet Container ==================== */
function ensureSheetDom() {
  if ($('#mobileSheet')) return;
  const backdrop = document.createElement('div');
  backdrop.id = 'mobileSheetBackdrop';
  backdrop.className = 'm-sheet-backdrop';
  backdrop.addEventListener('click', closeMobileSheet);

  const sheet = document.createElement('div');
  sheet.id = 'mobileSheet';
  sheet.className = 'm-sheet lg-surface';
  sheet.setAttribute('role', 'dialog');
  sheet.setAttribute('aria-modal', 'true');
  sheet.innerHTML = `
    <div class="m-sheet-handle-bar" id="mobileSheetHandle"><div class="m-sheet-handle"></div></div>
    <div class="m-sheet-tabs hidden" id="mobileSheetTabs">
      <button class="m-sheet-tab" data-ms-tab="episodes">选集</button>
      <button class="m-sheet-tab active" data-ms-tab="quality">画质</button>
      <button class="m-sheet-tab" data-ms-tab="purify">净化</button>
      <button class="m-sheet-tab" data-ms-tab="more">更多</button>
    </div>
    <div class="m-sheet-body" id="mobileSheetBody"></div>
  `;

  document.body.appendChild(backdrop);
  document.body.appendChild(sheet);

  // Stop click bubbling to player stage
  sheet.addEventListener('pointerdown', (e) => e.stopPropagation());
  sheet.addEventListener('click', (e) => e.stopPropagation());

  // Tab switcher
  $('#mobileSheetTabs')?.addEventListener('click', (e) => {
    const btn = e.target.closest?.('[data-ms-tab]');
    if (!btn) return;
    playerSheetTab = btn.dataset.msTab;
    haptic('light');
    renderPlayerSheetContent();
  });

  // Rubber-band drag-to-dismiss on handle bar
  const handle = $('#mobileSheetHandle');
  let dragStartY = null;
  let dragDeltaY = 0;

  handle?.addEventListener('pointerdown', (e) => {
    dragStartY = e.clientY;
    dragDeltaY = 0;
    sheet.classList.add('is-dragging');
    handle.setPointerCapture?.(e.pointerId);
  });
  handle?.addEventListener('pointermove', (e) => {
    if (dragStartY == null) return;
    const raw = e.clientY - dragStartY;
    // Elastic rubber-band resistance if pulled upward; 1:1 follow downward
    dragDeltaY = raw < 0 ? raw * 0.22 : raw;
    sheet.style.transform = `translate3d(0, ${dragDeltaY.toFixed(1)}px, 0)`;
  });
  const endDrag = () => {
    if (dragStartY == null) return;
    dragStartY = null;
    sheet.classList.remove('is-dragging');
    sheet.style.transform = '';
    if (dragDeltaY > 92) {
      closeMobileSheet();
    }
    dragDeltaY = 0;
  };
  handle?.addEventListener('pointerup', endDrag);
  handle?.addEventListener('pointercancel', endDrag);

  // Action delegation inside sheet body
  $('#mobileSheetBody')?.addEventListener('click', (e) => handleSheetBodyClick(e));
  $('#mobileSheetBody')?.addEventListener('change', (e) => handleSheetBodyChange(e));
  $('#mobileSheetBody')?.addEventListener('input', (e) => handleSheetBodyInput(e));
}

export function closeMobileSheet() {
  activeSheetKind = null;
  $('#mobileSheet')?.classList.remove('is-open');
  $('#mobileSheetBackdrop')?.classList.remove('is-open');
}

/* ==================== Hero Quick Action Sheet (⋯) ==================== */
export function openHeroActionSheet(itemId, kind = 'movie') {
  ensureSheetDom();
  activeSheetKind = 'hero';
  heroActionItemId = itemId;
  heroActionKind = kind || 'movie';

  $('#mobileSheetTabs')?.classList.add('hidden');
  const body = $('#mobileSheetBody');
  if (!body) return;
  body.innerHTML = `
    <button class="m-action-item" data-m-hero-act="detail">
      <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="9"></circle><path d="M12 16v-4M12 8h.01"></path></svg>
      <span>查看影片详情与选集</span>
    </button>
    <button class="m-action-item" data-m-hero-act="shuffle">
      <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M21 12a9 9 0 1 1-2.64-6.36L21 8"></path><path d="M21 3v5h-5"></path></svg>
      <span>换一批精选推荐</span>
    </button>
    <button class="m-action-item danger" data-m-hero-act="dislike">
      <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="9"></circle><path d="m4.9 4.9 14.2 14.2"></path></svg>
      <span>不感兴趣（减少此类推荐）</span>
    </button>
  `;
  $('#mobileSheetBackdrop')?.classList.add('is-open');
  $('#mobileSheet')?.classList.add('is-open');
  haptic('light');
}

/* ==================== Unified 4-Tab Mobile Player Bottom Sheet ==================== */
export function openMobilePlayerSheet(tab = 'quality') {
  if (!ctx) return;
  ensureSheetDom();
  const state = ctx.state;
  const eps = state.player.detail?.episodes || [];
  if (tab === 'episodes' && eps.length <= 1) tab = 'quality';
  playerSheetTab = tab;
  activeSheetKind = 'player';

  const tabsEl = $('#mobileSheetTabs');
  if (tabsEl) {
    tabsEl.classList.remove('hidden');
    const epTabBtn = $('[data-ms-tab="episodes"]', tabsEl);
    if (epTabBtn) epTabBtn.style.display = eps.length > 1 ? '' : 'none';
    tabsEl.style.gridTemplateColumns = eps.length > 1 ? 'repeat(4, minmax(0, 1fr))' : 'repeat(3, minmax(0, 1fr))';
  }
  renderPlayerSheetContent();
  $('#mobileSheetBackdrop')?.classList.add('is-open');
  $('#mobileSheet')?.classList.add('is-open');
  haptic('light');
}

export function refreshMobilePlayerUi() {
  if (!ctx) return;
  const s = ctx.state;
  const video = $('#cinemaVideo');
  const paused = Boolean(video?.paused);

  // Sync center play/pause button
  const centerPlay = $('#mCenterPlayBtn');
  if (centerPlay) centerPlay.classList.toggle('is-paused', paused);

  // Sync mobile quick bar time, episodes button, speed pill, purify dot
  const curEl = $('#mTimeCurrent');
  const totEl = $('#mTimeTotal');
  if (curEl) curEl.textContent = $('#timeCurrent')?.textContent || '00:00';
  if (totEl) totEl.textContent = $('#timeTotal')?.textContent || '00:00';

  const eps = s.player.detail?.episodes || [];
  const epPill = $('#mQuickEpBtn');
  if (epPill) epPill.classList.toggle('hidden', eps.length <= 1);

  const speedPill = $('#mQuickSpeedBtn');
  if (speedPill && video) {
    const r = Number(video.playbackRate || 1);
    speedPill.textContent = `${r === 1 ? '1.0' : r}×`;
  }

  const purActive =
    (s.player.enhancement?.purify?.watermark_mode || 'off') !== 'off' ||
    (s.player.enhancement?.purify?.fallback_rois?.length || 0) > 0;
  $('#mQuickEnhBtn')?.classList.toggle('accent', purActive || s.player.enhancement?.super_res !== 'off');

  if (activeSheetKind === 'player' && $('#mobileSheet')?.classList.contains('is-open')) {
    renderPlayerSheetContent();
  }
}

function renderPlayerSheetContent() {
  if (!ctx) return;
  const s = ctx.state;
  const enh = s.player.enhancement || {};
  const pur = enh.purify || {};
  const body = $('#mobileSheetBody');
  if (!body) return;

  $$('#mobileSheetTabs .m-sheet-tab').forEach((b) => {
    b.classList.toggle('active', b.dataset.msTab === playerSheetTab);
  });

  if (playerSheetTab === 'episodes') {
    const eps = s.player.detail?.episodes || [];
    const curIdx = s.player.episodeIdx || 0;
    body.innerHTML = `
      <div class="m-sheet-group-label">
        <span>共 ${eps.length} 集</span>
        <span>当前第 ${curIdx + 1} 集</span>
      </div>
      <div class="m-ep-grid">
        ${eps
          .map((ep, idx) => {
            const lbl = String(ep.episode ?? idx + 1).padStart(2, '0');
            return `<button class="m-chip ${idx === curIdx ? 'active' : ''}" data-m-play-ep="${idx}" style="text-align:center;padding:9px 4px">${esc(lbl)}</button>`;
          })
          .join('')}
      </div>
    `;
    return;
  }

  if (playerSheetTab === 'quality') {
    const streams = ctx.getActiveEpisodeStreams();
    const curStreamIdx = s.player.streamIdx || 0;
    body.innerHTML = `
      <div class="m-sheet-group-label"><span>高清线路 (${streams.length})</span></div>
      <div class="m-chip-grid">
        ${streams
          .map(
            (st, idx) =>
              `<button class="m-chip ${idx === curStreamIdx ? 'active' : ''}" data-m-line="${idx}">${esc(st.label || `线路 ${idx + 1}`)}</button>`
          )
          .join('')}
      </div>

      <div class="m-sheet-group-label"><span>AI 画质超分</span></div>
      <div class="m-chip-grid">
        ${[
          ['off', '关闭'],
          ['cas_light', '标准超分'],
          ['anime4k_medium', '动漫超分'],
          ['art_cnn_c4_f16', 'DLSS 细节'],
          ['art_cnn_c4_f32', '极致 4K'],
        ]
          .map(
            ([val, lbl]) =>
              `<button class="m-chip ${enh.super_res === val ? 'active' : ''}" data-m-enh="super_res" data-val="${val}">${lbl}</button>`
          )
          .join('')}
      </div>

      <div class="m-sheet-group-label"><span>运动补帧</span></div>
      <div class="m-chip-grid">
        ${[
          ['off', '原帧率'],
          ['temporal_smooth', '影院平滑'],
          ['rife_lite_half_scale', '高帧补帧'],
        ]
          .map(
            ([val, lbl]) =>
              `<button class="m-chip ${enh.interp === val ? 'active' : ''}" data-m-enh="interp" data-val="${val}">${lbl}</button>`
          )
          .join('')}
      </div>

      <div class="m-sheet-group-label"><span>臻彩与光影</span></div>
      <div class="m-chip-grid">
        ${[
          ['none', '原色'],
          ['cinema_vivid', '臻彩影院'],
          ['anime_clear', '通透动漫'],
          ['film_dark', '胶片暗调'],
          ['night_warm', '护眼暖光'],
        ]
          .map(
            ([val, lbl]) =>
              `<button class="m-chip ${enh.lut === val ? 'active' : ''}" data-m-enh="lut" data-val="${val}">${lbl}</button>`
          )
          .join('')}
      </div>

      <div class="m-sheet-row" style="margin-top:8px">
        <div><div>原画分屏对比</div><div class="m-sheet-row-sub">左右拖动中线实时对比增强效果</div></div>
        <label class="ios-switch sm"><input type="checkbox" data-m-toggle="split" ${enh.split_compare_ratio != null ? 'checked' : ''} /><i></i></label>
      </div>
    `;
    return;
  }

  if (playerSheetTab === 'purify') {
    const wmMode = pur.watermark_mode || 'off';
    const lookaheadText = $('#purifyLookaheadStatus')?.textContent || '智能守护待命';
    const adBadgeText = $('#purifyAdBadge')?.textContent || '切片层智能守护中';
    body.innerHTML = `
      <div class="m-sheet-row">
        <div><div>智能去插播广告</div><div class="m-sheet-row-sub">${esc(adBadgeText)}</div></div>
        <label class="ios-switch sm"><input type="checkbox" data-m-toggle="purify_hls" ${pur.clean_hls_ads !== false ? 'checked' : ''} /><i></i></label>
      </div>
      <div class="m-sheet-row">
        <div><div>黑边硬字无损净化</div><div class="m-sheet-row-sub">16:9 满屏自动休眠，零额外负载</div></div>
        <label class="ios-switch sm"><input type="checkbox" data-m-toggle="purify_lb" ${pur.clean_letterbox_ads !== false ? 'checked' : ''} /><i></i></label>
      </div>
      <div class="m-sheet-group-label"><span>广告条 / 跑马灯 / 角标消除</span></div>
      <div class="m-chip-grid">
        ${[
          ['off', '关闭'],
          ['auto_temporal', '自动无痕'],
          ['auto_ai_inpaint', 'AI 深度'],
        ]
          .map(
            ([val, lbl]) =>
              `<button class="m-chip ${wmMode === val ? 'active' : ''}" data-m-wm="${val}">${lbl}</button>`
          )
          .join('')}
      </div>
      <div class="m-sheet-row-sub" style="margin-top:8px">${esc(lookaheadText)}</div>
      <div class="m-chip-grid" style="margin-top:12px">
        <button class="m-chip" data-m-roi="draw">在画面框选水印</button>
        <button class="m-chip" data-m-roi="clear">清空手动框选 (${pur.fallback_rois?.length || 0}/2)</button>
      </div>
    `;
    return;
  }

  // 'more' tab: Speed, Danmaku, Audio, PiP/Cast
  const curRate = Number($('#cinemaVideo')?.playbackRate || 1);
  const dmOn = Boolean(s.settings?.danmakuEnabled);
  const dmOp = Math.round((s.settings?.danmakuOpacity ?? 0.8) * 100);
  body.innerHTML = `
    <div class="m-sheet-group-label"><span>播放倍速</span></div>
    <div class="m-chip-grid">
      ${[0.5, 0.75, 1, 1.25, 1.5, 2]
        .map(
          (r) =>
            `<button class="m-chip ${Math.abs(curRate - r) < 0.01 ? 'active' : ''}" data-m-rate="${r}">${r === 1 ? '1.0× 正常' : `${r}×`}</button>`
        )
        .join('')}
    </div>

    <div class="m-sheet-group-label"><span>影院声场</span></div>
    <div class="m-chip-grid">
      ${[
        ['native', '原声'],
        ['spatial_hrtf', '空间环绕'],
        ['night_dialogue_boost', '人声增强'],
        ['spatial_night_combo', '环绕+人声'],
      ]
        .map(
          ([val, lbl]) =>
            `<button class="m-chip ${enh.audio_dsp === val ? 'active' : ''}" data-m-enh="audio_dsp" data-val="${val}">${lbl}</button>`
        )
        .join('')}
    </div>

    <div class="m-sheet-row" style="margin-top:6px">
      <div><div>弹幕显示</div><div class="m-sheet-row-sub">不透明度 ${dmOp}%</div></div>
      <label class="ios-switch sm"><input type="checkbox" data-m-toggle="danmaku" ${dmOn ? 'checked' : ''} /><i></i></label>
    </div>
    <div class="m-sheet-row">
      <div><div>暗场去色带</div></div>
      <label class="ios-switch sm"><input type="checkbox" data-m-toggle="deband" ${enh.deband ? 'checked' : ''} /><i></i></label>
    </div>
    <div class="m-chip-grid" style="margin-top:10px">
      <button class="m-chip" data-m-action="pip">小窗画中画</button>
      <button class="m-chip" data-m-action="cast">投屏到电视</button>
    </div>
  `;
}

function handleSheetBodyClick(e) {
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

  const epBtn = e.target.closest?.('[data-m-play-ep]');
  if (epBtn) {
    const idx = Number(epBtn.dataset.mPlayEp);
    haptic('light');
    closeMobileSheet();
    ctx.switchEpisode(idx);
    return;
  }

  const lineBtn = e.target.closest?.('[data-m-line]');
  if (lineBtn) {
    const idx = Number(lineBtn.dataset.mLine);
    haptic('light');
    ctx.switchLine(idx);
    renderPlayerSheetContent();
    return;
  }

  const enhBtn = e.target.closest?.('[data-m-enh]');
  if (enhBtn) {
    haptic('light');
    ctx.setEnhancementField(enhBtn.dataset.mEnh, enhBtn.dataset.val);
    renderPlayerSheetContent();
    return;
  }

  const wmBtn = e.target.closest?.('[data-m-wm]');
  if (wmBtn) {
    haptic('light');
    ctx.setWatermarkMode(wmBtn.dataset.mWm);
    renderPlayerSheetContent();
    return;
  }

  const rateBtn = e.target.closest?.('[data-m-rate]');
  if (rateBtn) {
    const r = Number(rateBtn.dataset.mRate);
    haptic('light');
    ctx.setPlaybackRate(r);
    refreshMobilePlayerUi();
    return;
  }

  const roiBtn = e.target.closest?.('[data-m-roi]');
  if (roiBtn) {
    closeMobileSheet();
    if (roiBtn.dataset.mRoi === 'draw') $('#btnStartRoiDraw')?.click();
    else $('#btnClearRoiDraw')?.click();
    return;
  }

  const actBtn = e.target.closest?.('[data-m-action]');
  if (actBtn) {
    closeMobileSheet();
    if (actBtn.dataset.mAction === 'pip') $('#playerPipBtn')?.click();
    else if (actBtn.dataset.mAction === 'cast') $('#playerCastBtn')?.click();
  }
}

function handleSheetBodyChange(e) {
  const input = e.target;
  const key = input?.dataset?.mToggle;
  if (!key || !ctx) return;
  haptic('light');
  if (key === 'split') {
    const el = $('#toggleSplitCompare');
    if (el) {
      el.checked = input.checked;
      el.dispatchEvent(new Event('change', { bubbles: true }));
    }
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
  } else if (key === 'deband') {
    const el = $('#toggleDeband');
    if (el) {
      el.checked = input.checked;
      el.dispatchEvent(new Event('change', { bubbles: true }));
    }
  }
}

function handleSheetBodyInput() {
  // reserved for future mobile sliders
}

/* ==================== Mobile Player Lock Screen & Transport Controls ==================== */
function setPlayerLocked(locked) {
  isScreenLocked = Boolean(locked);
  const stage = $('#playerStage');
  stage?.classList.toggle('is-locked', isScreenLocked);
  $('#mPlayerLockBtn')?.classList.toggle('active', isScreenLocked);
  if (isScreenLocked) {
    closeMobileSheet();
    ctx?.showGestureToast?.('屏幕已锁定，点击左侧图标解锁', 1500);
  } else {
    ctx?.bumpHud?.();
    ctx?.showGestureToast?.('屏幕已解锁', 1200);
  }
}

export function isMobilePlayerLocked() {
  return isScreenLocked;
}

export function resetMobilePlayerState() {
  isScreenLocked = false;
  $('#playerStage')?.classList.remove('is-locked');
  $('#mPlayerLockBtn')?.classList.remove('active');
  closeMobileSheet();
}

function bindMobilePlayerButtons() {
  $('#mCenterBackBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    haptic('light');
    ctx?.seekBy(-10);
  });
  $('#mCenterPlayBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    haptic('light');
    ctx?.togglePlayPause(false);
    refreshMobilePlayerUi();
  });
  $('#mCenterFwdBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    haptic('light');
    ctx?.seekBy(10);
  });
  $('#mPlayerLockBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    haptic('medium');
    setPlayerLocked(!isScreenLocked);
  });
  $('#mUnlockBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    haptic('medium');
    setPlayerLocked(false);
  });
  $('#mPlayerCastBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    haptic('light');
    $('#playerCastBtn')?.click();
  });
  $('#mPlayerMoreBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    openMobilePlayerSheet('quality');
  });
  $('#mQuickEpBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    openMobilePlayerSheet('episodes');
  });
  $('#mQuickSpeedBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    openMobilePlayerSheet('more');
  });
  $('#mQuickEnhBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    openMobilePlayerSheet('quality');
  });
  $('#mQuickFsBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    haptic('light');
    ctx?.toggleFullscreen();
  });
}

export function initMobileUi(bridgeCtx) {
  ctx = bridgeCtx;
  bindLiquidSpecularTracking();
  bindJellyTabBar();
  bindMobilePlayerButtons();
  ensureSheetDom();

  // Delegate clicks on mobile Hero ⋯ quick actions button
  $('#appMain')?.addEventListener('click', (e) => {
    const moreBtn = e.target.closest?.('[data-hero-more]');
    if (moreBtn) {
      e.stopPropagation();
      openHeroActionSheet(moreBtn.dataset.heroMore, moreBtn.dataset.kind || 'movie');
    }
  });
}
