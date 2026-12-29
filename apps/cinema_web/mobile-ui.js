/**
 * Biro Isolated Mobile & iPad Interaction Engine v3
 * First-Principles Architecture:
 *  - Three distinct touch regimes (Phone Portrait, Phone Landscape, iPad) while PC Desktop stays 100% untouched
 *  - Phone Landscape uses a full-height right-edge floating Liquid Glass Sheet (zero vertical clipping on 360px screens)
 *  - Phone Portrait & iPad use crisp anchored floating Liquid Glass Popovers
 *  - Dedicated Quality & Audio panel + Slim More panel with sub-page navigation (< 返回)
 *  - Auto-fading Left-Edge Screen Lock Rail with orientation freeze & tap-to-reveal unlock pill
 *  - Q-Bounce Jelly Bottom Tab Bar Physics with pixel-exact offsetLeft/offsetWidth tracking
 */

import { playbackEvidence } from './player-runtime-ui.js';
import { formatSourceQuality } from './source-evidence-ui.js';
import { selectMobileEpisodeGroup,episodeIdentity,resolveEpisodeIndex,episodeDisplayLabel } from './player-episode-groups.js';

const TAB_ORDER = ['home', 'all', 'ai_short_drama', 'calendar', 'library', 'profile'];

let ctx = null;
let activePopoverKind = null; // 'hero' | 'speed' | 'lines' | 'episodes' | 'quality' | 'more' | 'decode' | 'tracks'
let activeAnchorEl = null;
let popoverBackTarget = null; // 'more' when navigating into decode/tracks from More
let activePopoverLayout = null;
let heroActionItemId = null;
let heroActionKind = 'movie';
let isScreenLocked = false;
let lastUnlockAt=-Infinity;
let lockHintTimer = null;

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

function isIpadShell() {
  return document.body.classList.contains('biro-ipad');
}

function isPhoneLandscape() {
  return (
    document.body.classList.contains('biro-mobile') &&
    document.body.classList.contains('is-landscape')
  );
}

function isPhonePortrait() {
  return (
    document.body.classList.contains('biro-mobile') &&
    !document.body.classList.contains('is-landscape')
  );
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

/* ==================== Orientation-Aware Floating Liquid Glass Popover & Sheet Engine ==================== */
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
  pop.inert = true;
  pop.setAttribute('aria-hidden','true');
  pop.addEventListener('pointerdown', (e) => {
    e.stopPropagation();
    const line=e.target.closest?.('[data-m-line]');
    if(activePopoverKind==='lines'&&line&&!line.disabled){
      clearMobileLinePress();
      mobileLinePress={pointerId:e.pointerId,key:mobileRenderedLines[Number(line.dataset.mLine)]};
    }
  });
  window.addEventListener('pointerup',(e)=>{
    if(!mobileLinePress||mobileLinePress.pointerId!==e.pointerId)return;
    // Actual compatibility click on mobile may arrive after pointer-up.
    // Keep the pressed identity/list until click (or an absent-click expiry).
    mobileLineReleaseTimer=setTimeout(()=>clearMobileLinePress(true),500);
  },{capture:true,passive:true});
  window.addEventListener('pointercancel',(e)=>{
    if(mobileLinePress?.pointerId===e.pointerId)clearMobileLinePress(true);
  },{capture:true,passive:true});
  pop.addEventListener('click', (e) => {
    e.stopPropagation();
    handlePopoverClick(e);
  });
  pop.addEventListener('input', (e) => {
    const input=e.target.closest?.('[data-m-brightness-range]');
    if (!input || activePopoverKind !== 'more') return;
    e.stopPropagation();
    if (ctx?.getPlayerBrightnessInfo?.()?.supported) ctx.setPlayerBrightness?.(Number(input.value));
    updateMobileMorePopover(pop);
  });
  pop.addEventListener('change', (e) => {
    e.stopPropagation();
    handlePopoverChange(e);
  });
  pop.addEventListener('keydown',(e)=>{
    const current=e.target.closest?.('[data-m-ep-page]');
    if(!current||!['ArrowLeft','ArrowRight','Home','End'].includes(e.key))return;
    const tabs=Array.from(pop.querySelectorAll('[data-m-ep-page]'));
    if(!tabs.length)return;
    e.preventDefault();e.stopPropagation();
    const i=tabs.indexOf(current);
    const next=e.key==='Home'?0:e.key==='End'?tabs.length-1:e.key==='ArrowRight'?Math.min(tabs.length-1,i+1):Math.max(0,i-1);
    mobileEpisodePageOverride=Number(tabs[next].dataset.mEpPage);
    renderEpisodesPopover(activeAnchorEl||$('#mQuickEpBtn'),{replace:true});
    requestAnimationFrame(()=>$('#mobileEpisodeRanges')?.querySelector('[aria-selected="true"]')?.focus({preventScroll:true}));
  });

  document.body.appendChild(layer);
  document.body.appendChild(pop);
}

function positionPopover(pop, anchorEl, { width = 248, prefer = 'above', kind = '' } = {}) {
  // Regime 1: Phone Landscape -> Full-Height Right-Edge Floating Liquid Glass Sheet (ZERO vertical clipping!)
  if (isPhoneLandscape() && kind !== 'hero') {
    pop.classList.add('is-side-sheet');
    pop.style.top = '';
    pop.style.bottom = '';
    pop.style.left = '';
    pop.style.right = '';
    pop.style.width = '';
    pop.style.transformOrigin = '';
    return;
  }

  pop.classList.remove('is-side-sheet');
  const vw = window.innerWidth || 393;
  const vh = window.innerHeight || 852;
  const isIpad = isIpadShell();
  const pad = isIpad ? 16 : 12;

  let targetW = width;
  if (isIpad && kind !== 'hero') {
    targetW = Math.min(340, Math.max(width, 280));
  }
  const w = Math.min(targetW, vw - pad * 2);

  pop.style.width = `${Math.round(w)}px`;
  pop.style.top = '';
  pop.style.bottom = '';
  pop.style.left = '';
  pop.style.right = '';

  if (!anchorEl) {
    pop.style.right = `${pad}px`;
    pop.style.top = isIpad ? '68px' : '58px';
    pop.style.transformOrigin = 'top right';
    return;
  }

  const r = anchorEl.getBoundingClientRect();
  let left = r.left + r.width * 0.5 - w * 0.5;
  if (r.right > vw * 0.6) left = r.right - w;
  if (left < pad) left = pad;
  if (left + w > vw - pad) left = vw - pad - w;
  pop.style.left = `${Math.round(left)}px`;

  const originX = Math.round(Math.max(18, Math.min(w - 18, r.left + r.width * 0.5 - left)));

  if (prefer === 'below' || r.top < vh * 0.40) {
    const top = Math.max(pad, Math.min(vh - 200, Math.round(r.bottom + 10)));
    pop.style.top = `${top}px`;
    pop.style.transformOrigin = `${originX}px top`;
  } else {
    const bottomBar = anchorEl.closest?.('#playerHudBottom');
    const anchorTop = bottomBar ? Math.min(r.top, bottomBar.getBoundingClientRect().top) : r.top;
    const gap = bottomBar ? (isIpad ? 12 : 10) : 10;
    const bottom = Math.max(pad, Math.min(vh - 160, Math.round(vh - anchorTop + gap)));
    pop.style.bottom = `${bottom}px`;
    pop.style.transformOrigin = `${originX}px bottom`;
  }
}

export function isMobilePopoverOpen() {
  return Boolean(activePopoverKind && $('#mobilePopover')?.classList.contains('is-open'));
}

export function closeMobileSheet() {
  const pop = $('#mobilePopover'), anchor = activeAnchorEl;
  const focused = document.activeElement;
  const returnKeyboardFocus = Boolean(pop?.contains(focused) && focused?.matches?.(':focus-visible'));
  activePopoverKind = null;
  activeAnchorEl = null;
  activePopoverLayout = null;
  popoverBackTarget = null;
  clearMobileLinePress();
  mobileLineRefreshPending=false;
  if (pop) {
    // Never focus a closed/removed anchor or invoke a touch keyboard.
    if(returnKeyboardFocus && anchor?.isConnected && !anchor.disabled && anchor.getClientRects().length) {
      anchor.focus({preventScroll:true});
    }
    if(pop.contains(document.activeElement)) document.activeElement?.blur?.();
    pop.inert = true;
    pop.setAttribute('aria-hidden','true');
    pop.classList.remove('is-open');
  }
  $('#mobilePopoverLayer')?.classList.remove('is-open');
  if (ctx?.state?.player?.open) ctx.bumpHud?.();
}

function openFloatingPopover(kind, anchorEl, html, { width = 248, prefer = 'above', replace = false } = {}) {
  ensurePopoverDom();
  const pop = $('#mobilePopover');
  if (!replace && activePopoverKind === kind && pop?.classList.contains('is-open')) {
    closeMobileSheet();
    return;
  }
  activePopoverKind = kind;
  activeAnchorEl = anchorEl;
  activePopoverLayout = { width, prefer, kind };
  pop.innerHTML = html;
  positionPopover(pop, anchorEl, activePopoverLayout);
  $('#mobilePopoverLayer')?.classList.add('is-open');
  const layout = activePopoverLayout;
  requestAnimationFrame(() => {
    if(activePopoverLayout !== layout || activePopoverKind !== kind) return;
    pop.inert = false;
    pop.removeAttribute('aria-hidden');
    pop.classList.add('is-open');
  });
}

/* ==================== Hero Compact ⋯ Context Menu ==================== */
export function openHeroActionSheet(itemId, kind = 'movie', anchorEl = null) {
  heroActionItemId = itemId;
  heroActionKind = kind || 'movie';
  popoverBackTarget = null;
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
    { width: 172, prefer: 'above' }
  );
}

/* ==================== Player Floating Popovers & Landscape Side Sheets ==================== */
function renderSpeedPopover(anchorEl) {
  popoverBackTarget = null;
  const curRate = Number($('#cinemaVideo')?.playbackRate || 1);
  const rates = [2.0, 1.5, 1.25, 1.0, 0.75, 0.5];
  openFloatingPopover(
    'speed',
    anchorEl,
    `<div class="m-pop-scroll" style="padding:6px 0">
      <div class="m-pop-header"><span>播放倍速</span></div>
      ${rates
        .map(
          (r) =>
            `<button class="m-menu-item ${Math.abs(curRate - r) < 0.01 ? 'active' : ''}" data-m-rate="${r}">
              <span>${r === 1 ? '1.0× 正常' : `${r}×`}</span>
              ${Math.abs(curRate - r) < 0.01 ? '<span>✓</span>' : ''}
            </button>`
        )
        .join('')}
    </div>`,
    { width: 148, prefer: 'above' }
  );
}

let mobileLinesExpanded = false;
let mobileRenderedLines = [];
let mobileLinePress=null;
let mobileLineReleaseTimer=null;
let mobileLineRefreshPending=false;

function clearMobileLinePress(refresh=false){
  clearTimeout(mobileLineReleaseTimer);mobileLineReleaseTimer=null;
  mobileLinePress=null;
  if(refresh&&mobileLineRefreshPending){
    mobileLineRefreshPending=false;refreshMobileLinePopover();
  }
}

function mobileStreamKey(stream){
  // The backend/app canonical key is private to JS; never put URLs/credentials
  // into data-attributes or use a visual list index as a stream identity.
  return typeof ctx?.getCanonicalStreamKey==='function' ? ctx.getCanonicalStreamKey(stream)||'' : '';
}
function mobileSelectedLineKey(streams){
  return ctx?.getSelectedStreamKey?.()||mobileStreamKey(streams[ctx?.state?.player?.streamIdx||0]);
}
function mobileLinePresentation(st,idx){
  const shared=ctx?.formatCompactLineDisplay?.(st,idx);
  return {
    title:String(shared?.title||st?.label||`线路 ${idx+1}`).replace(/^[✦★•]\s*/, ''),
    badge:shared?.badge||formatSourceQuality(st),
  };
}
function exactAiPlayerDetail(){
  const item=ctx?.state?.player?.detail?.item;
  return Boolean(ctx?.state?.player?.detail?._aiShortExact||item?.ai_short||String(item?.id||'').startsWith('ai-short:'));
}
function refreshMobileLinePopover(){
  if(activePopoverKind!=='lines')return;
  if(mobileLinePress){mobileLineRefreshPending=true;return;}
  const pop=$('#mobilePopover');
  const streams=ctx?.getActiveEpisodeStreams?.()||[];
  const selected=mobileSelectedLineKey(streams);
  const signature=streams.map(mobileStreamKey);
  const changed=signature.length!==mobileRenderedLines.length||signature.some((key,i)=>key!==mobileRenderedLines[i]);
  if(changed){
    const oldFocus=pop?.querySelector('[data-m-line]:focus');
    const focusKey=oldFocus?mobileRenderedLines[Number(oldFocus.dataset.mLine)]:null;
    const oldScroll=pop?.querySelector('.m-pop-scroll')?.scrollTop||0;
    renderLinesPopover(activeAnchorEl||$('#mQuickLineBtn'),{replace:true});
    const nextScroll=pop?.querySelector('.m-pop-scroll');if(nextScroll)nextScroll.scrollTop=oldScroll;
    if(focusKey)for(const button of pop?.querySelectorAll('[data-m-line]')||[]){if(mobileRenderedLines[Number(button.dataset.mLine)]===focusKey){button.focus({preventScroll:true});break;}}
    return;
  }
  for(const button of pop?.querySelectorAll('[data-m-line]')||[]){
    const i=Number(button.dataset.mLine);
    const st=streams[i],key=signature[i],active=Boolean(selected&&key&&selected===key);
    if(!st)continue;
    const {title,badge}=mobileLinePresentation(st,i);
    button.classList.toggle('active',active);
    if(active){button.setAttribute('aria-current','true');}else{button.removeAttribute('aria-current');}
    button.disabled=!key||signature.filter(k=>k===key).length!==1;
    const titleEl=button.querySelector('[data-m-line-label]'),badgeEl=button.querySelector('[data-m-line-badge]');
    if(titleEl&&titleEl.textContent!==title)titleEl.textContent=title;
    const text=active?'✓':badge;
    if(badgeEl&&badgeEl.textContent!==text)badgeEl.textContent=text;
    const a11y=title+(active?' · 当前线路':' · '+badge);
    if(button.getAttribute('aria-label')!==a11y)button.setAttribute('aria-label',a11y);
  }
  // If automatic failover selected a folded source, reveal just that row.
  if(selected&&!Array.from(pop?.querySelectorAll('[data-m-line]')||[]).some(b=>mobileRenderedLines[Number(b.dataset.mLine)]===selected)
      && signature.includes(selected))renderLinesPopover(activeAnchorEl||$('#mQuickLineBtn'),{replace:true});
}

function renderLinesPopover(anchorEl, { replace = false } = {}) {
  if (!ctx) return;
  popoverBackTarget = null;
  const streams = ctx.getActiveEpisodeStreams();
  mobileRenderedLines=streams.map(mobileStreamKey);
  const selected=mobileSelectedLineKey(streams);
  const curIdx=selected?mobileRenderedLines.indexOf(selected):-1;
  const limit = 8;
  const needsFold = streams.length > limit;
  const visibleIndices = [];
  if (!needsFold || mobileLinesExpanded) {
    for (let i = 0; i < streams.length; i++) visibleIndices.push(i);
  } else {
    for (let i = 0; i < Math.min(limit, streams.length); i++) visibleIndices.push(i);
    if (curIdx >= limit && curIdx < streams.length) visibleIndices.push(curIdx);
  }
  const hiddenCount = Math.max(0,streams.length-limit-(curIdx>=limit&&curIdx<streams.length?1:0));
  openFloatingPopover(
    'lines',
    anchorEl,
    `<div class="m-pop-scroll" style="padding:6px 0">
      <div class="m-pop-header"><span>播放线路</span><span class="m-pop-hint">${streams.length} 条</span></div>
      ${visibleIndices
        .map((idx) => {
          const st = streams[idx];
          const {title,badge}=mobileLinePresentation(st,idx);
          const key=mobileRenderedLines[idx],active=Boolean(key&&selected===key);
          const disabled=!key||mobileRenderedLines.filter(k=>k===key).length!==1;
          return `<button class="m-menu-item ${active?'active':''}" type="button" data-m-line="${idx}" ${active?'aria-current="true"':''} ${disabled?'disabled':''} aria-label="${esc(title+(active?' · 当前线路':' · '+badge))}">
              <span data-m-line-label style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${esc(title)}</span>
              <span data-m-line-badge style="font-size:10.5px;opacity:0.72;flex-shrink:0;margin-left:6px">${active?'✓':esc(badge)}</span>
            </button>`;
        })
        .join('')}
      ${
        needsFold
          ? `<button class="m-menu-item" data-m-line-toggle="1" style="justify-content:center;opacity:0.78;font-size:12px">${
              mobileLinesExpanded ? '收起备用源 ▴' : `展开全部 (+${hiddenCount}) ▾`
            }</button>`
          : ''
      }
      ${exactAiPlayerDetail()?'':'<button class="m-menu-item" data-m-enrich-lines="1" style="justify-content:center;color:#60a5fa;font-size:12px;font-weight:600">补充线路</button>'}
    </div>`,
    { width: 236, prefer: 'above', replace }
  );
}

let mobileEpCloudMode = false;
let mobileCloudFolder = '';
let mobileCloudVisibleFiles = [];
let mobileEpisodeSelection=null;
let mobileEpisodePageOverride=null;
let mobileEpisodeListRef=null;

function renderEpisodesPopover(anchorEl, { replace = false } = {}) {
  if (!ctx) return;
  popoverBackTarget = null;
  const eps = ctx.state.player.detail?.episodes || [];
  const hasCloud = Boolean(ctx.hasActiveCloudShare?.());
  if (!hasCloud) mobileEpCloudMode = false;
  const showCloud = hasCloud && (eps.length === 0 || mobileEpCloudMode);

  if (showCloud) {
    const cloudInfo = ctx.getCloudShareState?.();
    const cached = cloudInfo?.cached;
    const switchLink = eps.length > 0 ? `<button type="button" class="m-pop-link" data-m-ep-mode="episodes">切回剧集</button>` : '';
    if (!cached) {
      openFloatingPopover(
        'episodes',
        anchorEl,
        `<div class="m-pop-scroll">
          <div class="m-pop-label"><span>网盘目录</span>${switchLink}</div>
          <div style="padding:18px 4px;text-align:center;font-size:12px;opacity:0.7">正在读取目录…</div>
        </div>`,
        { width: 276, prefer: 'above', replace }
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
                    return `<button class="m-chip ${f.fid === selFid ? 'active' : ''}" data-m-cloud-file="${idx}" style="text-align:left;padding:7px 9px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${esc(epTag + f.name)}</button>`;
                  })
                  .join('')
              : `<div style="padding:10px 4px;text-align:center;font-size:12px;opacity:0.7">${esc(cached.error || '暂无视频文件')}</div>`
          }
        </div>
      </div>`,
      { width: 276, prefer: 'above', replace }
    );
    return;
  }

  const curIdx = ctx.state.player.episodeIdx || 0;
  const mediaId=String(ctx.state.player.detail?.item?.id || '');
  const reverse=Boolean(ctx.state.player.epReverse);
  mobileEpisodeSelection=selectMobileEpisodeGroup({episodes:eps,currentIndex:curIdx,mediaId,reverse,
    previous:mobileEpisodeSelection,reopen:!replace,pageOverride:mobileEpisodePageOverride,
    buildChunks:typeof ctx.buildEpisodeChunks==='function'?ctx.buildEpisodeChunks:undefined});
  mobileEpisodePageOverride=null;
  mobileEpisodeListRef=eps;
  const group=mobileEpisodeSelection;
  const cloudSwitch=hasCloud?`<button type="button" class="m-pop-link" data-m-ep-mode="cloud">网盘目录</button>`:'';
  openFloatingPopover(
    'episodes',
    anchorEl,
    `<div class="m-pop-scroll">
      <div class="m-pop-label"><span>选集 (${eps.length})</span><span class="m-ep-header-actions">${cloudSwitch}<button class="m-pop-link" type="button" data-m-ep-sort aria-label="切换分集顺序">${reverse?'倒序 ↓':'正序 ↑'}</button></span></div>
      ${group.chunks.length>1?`<div class="m-ep-ranges" id="mobileEpisodeRanges" role="tablist" aria-label="分集范围">
        ${group.chunks.map((ch,i)=>`<button type="button" class="m-chip ${i===group.page?'active':''}" data-m-ep-page="${i}" role="tab" aria-selected="${i===group.page}" tabindex="${i===group.page?0:-1}" aria-controls="mobileEpisodeGrid">${esc(ch.label)}</button>`).join('')}
      </div>`:''}
      <div class="m-ep-grid" id="mobileEpisodeGrid" aria-label="分集列表">
        ${group.selected.indices.map(idx=>{
          const ep=eps[idx];const key=episodeIdentity(ep);
          return `<button type="button" class="m-chip ${idx===curIdx?'active':''}" data-m-play-ep="${idx}" data-m-episode-id="${esc(key||'')}" aria-current="${idx===curIdx?'true':'false'}" ${key?'':'disabled'} title="${esc(ep?.title||'')}">${esc(episodeDisplayLabel(ep,idx))}</button>`;
        }).join('')}
      </div>
    </div>`,
    {width:262,prefer:'above',replace}
  );
  requestAnimationFrame(()=>{
    const ranges=$('#mobileEpisodeRanges');const active=ranges?.querySelector('.active');
    if(ranges&&active){const ar=active.getBoundingClientRect(),rr=ranges.getBoundingClientRect();ranges.scrollLeft=Math.max(0,ranges.scrollLeft+ar.left-rr.left+ar.width/2-ranges.clientWidth/2);}
  });
}

/* ==================== Dedicated Quality & Audio Panel (Phone FSR vs iPad Silicon) ==================== */
function getTouchSrKey(sr) {
  if (!sr || sr === 'off') return 'off';
  if (sr === 'fsr_easu') return sr;
  if (isIpadShell()&&sr==='anime4k_medium') return sr;
  // A precise advanced request cannot be shown as a different algorithm.
  return sr;
}

function applyTouchSuperRes(nextVal) {
  if(!ctx||typeof ctx.requestAdvancedMode!=='function')return false;
  const allowed=isIpadShell()?['off','fsr_easu','anime4k_medium']:['off','fsr_easu'];
  // Invalid/locked/pending requests cannot mutate enhancement, net purification
  // or interpolation; the shared dispatcher owns exact mode authorization.
  if(!allowed.includes(nextVal))return false;
  const choice=getMobileAdvancedMode('super_res',nextVal);
  if(!choice.enabled||choice.pending)return false;
  try{
    const result=ctx.requestAdvancedMode('super_res',nextVal);
    Promise.resolve(result).catch(()=>ctx.showGestureToast?.('切换失败，保留当前画面',1200)).finally(refreshMobilePlayerUi);
    return result;
  }catch{
    ctx.showGestureToast?.('切换失败，保留当前画面',1200);return false;
  }
}

function getMobilePlaybackEvidence() {
  const video = $('#cinemaVideo');
  let tel=null,route=null,quality=null;
  try { tel=window.__cinemaWebgl?.getTelemetry?.() || null; } catch {}
  try { route=ctx?.getDecodeRouteInfo?.()?.active; } catch {}
  try { quality=typeof video?.getVideoPlaybackQuality === 'function' ? video.getVideoPlaybackQuality() : null; } catch {}
  const mode = !ctx?.state?.player?.open ? 'idle' : route === 'webcodecs_hw' ? 'webcodecs' : tel?.webglActive === true ? 'webgl' : 'web';
  return playbackEvidence({mode, request:ctx?.state?.player?.enhancement || {}, webgl:tel, quality, packs:ctx?.state?.packsData?.packs});
}
function mobileEvidenceHtml() {
  const e=getMobilePlaybackEvidence();
  return `<details class="m-runtime-evidence" id="mobileRuntimeEvidence">
    <summary>本次播放诊断</summary>
    <dl>${[['播放','route'],['超分','sr'],['插帧','interp'],['输出','resolution'],['色彩','hdr'],['画帧','frames'],['耗时','timing']].map(([label,key])=>`<dt>${label}</dt><dd data-m-evidence="${key}">${esc(e[key])}</dd>`).join('')}</dl>
  </details>`;
}
const MOBILE_ADVANCED_MODES = Object.freeze({
  super_res: [["off", "关闭"], ["fsr_easu", "FSR EASU"], ["cas_light", "CAS"], ["art_cnn_c4_f16", "ArtCNN C4F16"], ["art_cnn_c4_f32", "ArtCNN C4F32"], ["anime4k_small", "Anime4K S"], ["anime4k_medium", "Anime4K M"], ["anime4k_large", "Anime4K L"], ["rtx_vsr", "RTX VSR"], ["real_esrgan_onnx", "APISR ×2"], ["span_onnx", "SPAN ×2"], ["animejanai_onnx", "AnimeJaNai"]],
  interp: [["off", "原帧率"], ["temporal_smooth", "引擎平滑"], ["rife_v4_25_lite", "RIFE 4.25 Lite"], ["rife_v4_26_heavy", "RIFE 4.26 Heavy"]],
});

function getMobileAdvancedMode(field,key) {
  try {
    const state=ctx?.getAdvancedModeState?.(field,key);
    if(state&&typeof state==='object')return {
      enabled:state.enabled===true&&typeof ctx?.requestAdvancedMode==='function',
      selected:state.selected===true,
      pending:state.pending===true,
      retryable:state.retryable===true,
      reason:String(state.reason||(!state.enabled?'当前设备或线路不可用':'')).slice(0,160),
    };
  }catch{}
  return {enabled:false,selected:false,pending:false,retryable:false,reason:'等待能力检测'};
}
function mobileAdvancedSummary() {
  const parts=[];
  for(const [field,options] of Object.entries(MOBILE_ADVANCED_MODES)){
    for(const [key,label] of options){
      const s=getMobileAdvancedMode(field,key);
      if(s.pending)parts.push(label+' · 切换中');
      else if(s.selected)parts.push(label+(s.enabled?' · 已请求':' · 不可用'));
    }
  }
  return parts.join(' / ')||'等待能力检测';
}
function mobileAdvancedRow(field,id,label,attribute) {
  return `<div class="m-pop-label"><span>${label}</span></div>
    <div class="m-pop-chips" id="${id}" role="group" aria-label="${label}">${MOBILE_ADVANCED_MODES[field].map(([key,name])=>{
      const s=getMobileAdvancedMode(field,key);
      const hint=s.pending?'切换中':s.enabled?'请求 '+name:s.reason;
      return `<button class="m-chip ${s.selected?'active':''}" type="button" data-${attribute}="${key}" aria-pressed="${s.selected}" aria-disabled="${!s.enabled||s.pending}" ${!s.enabled||s.pending?'disabled':''} aria-label="${esc(name+'：'+hint)}" title="${esc(hint)}">${name}</button>`;
    }).join('')}</div>`;
}
function canRetryMobileAdvancedModes() {
  return typeof ctx?.retryAdvancedModes==='function'&&Object.entries(MOBILE_ADVANCED_MODES)
    .some(([field,opts])=>opts.some(([key])=>getMobileAdvancedMode(field,key).retryable));
}
function mobileAdvancedModeHtml() {
  return `<details class="m-runtime-evidence" id="mobileAdvancedEngine">
    <summary>引擎微调</summary>
    ${mobileAdvancedRow('super_res','mobileAdvancedSrModeRow','超分算法','m-sr-mode')}
    ${mobileAdvancedRow('interp','mobileAdvancedInterpModeRow','插帧算法','m-interp-mode')}
    <div class="m-pop-hint" data-mobile-advanced-status role="status">${esc(mobileAdvancedSummary())}</div>
    <div data-mobile-advanced-retry-row ${canRetryMobileAdvancedModes()?'':'hidden'}><button class="m-chip" type="button" data-m-advanced-retry>重新检测</button></div>
  </details>`;
}
function updateMobileAdvancedModes(pop) {
  for(const [field,attr] of [['super_res','data-m-sr-mode'],['interp','data-m-interp-mode']]){
    for(const b of pop.querySelectorAll('['+attr+']')){
      const key=b.getAttribute(attr);
      const label=MOBILE_ADVANCED_MODES[field].find(([id])=>id===key)?.[1];
      if(!label)continue;
      const s=getMobileAdvancedMode(field,key);
      const hint=s.pending?'切换中':s.enabled?'请求 '+label:s.reason;
      b.classList.toggle('active',s.selected);
      const disabled=!s.enabled||s.pending;if(b.disabled!==disabled)b.disabled=disabled;
      for(const [name,value] of [['aria-pressed',String(s.selected)],['aria-disabled',String(!s.enabled||s.pending)],['aria-label',label+'：'+hint],['title',hint]]) {
        if(b.getAttribute(name)!==value)b.setAttribute(name,value);
      }
    }
  }
  const retryRow=pop.querySelector('[data-mobile-advanced-retry-row]');
  if(retryRow)retryRow.hidden=!canRetryMobileAdvancedModes();
  const status=pop.querySelector('[data-mobile-advanced-status]');
  const value=mobileAdvancedSummary();
  if(status&&status.textContent!==value)status.textContent=value;
}

function getMobileQualityRequestHint(srKey) {
  const key=ctx?.state?.player?.enhancement?.super_res||srKey;
  const label=MOBILE_ADVANCED_MODES.super_res.find(([id])=>id===key)?.[1];
  return key==='off'?'原画请求':label?'请求 '+label:'待检测';
}

function mobileTouchSrButton(val,label,selectedKey) {
  const s=getMobileAdvancedMode('super_res',val);
  const disabled=!s.enabled||s.pending;
  const hint=s.pending?'切换中':s.enabled?'请求 '+label:s.reason;
  return `<button class="m-chip ${selectedKey===val?'active':''}" type="button" data-m-sr="${val}" aria-pressed="${selectedKey===val}" aria-disabled="${disabled}" ${disabled?'disabled':''} aria-label="${esc(label+'：'+hint)}" title="${esc(hint)}">${esc(label)}</button>`;
}

function buildQualityPopoverHtml() {
  if (!ctx) return '';
  const enh = ctx.state.player.enhancement || {};
  const isIpad = isIpadShell();
  const srKey = getTouchSrKey(enh.super_res);
  const audioKey = enh.audio_dsp || 'native';
  const splitOn = enh.split_compare_ratio != null;

  const srOpts = isIpad
    ? [
        ['off', '关闭'],
        ['fsr_easu', 'FSR'],
        ['anime4k_medium', '影院超分'],
      ]
    : [
        ['off', '关闭'],
        ['fsr_easu', 'FSR'],
      ];

  const srHint=getMobileQualityRequestHint(srKey);

  return `
    <div class="m-pop-scroll">
      <div class="m-pop-top-bar">
        <span class="m-pop-title">画质与音效</span>
        ${
          isIpad
            ? `<label class="m-pop-inline-switch">
                <span>原画对比</span>
                <span class="ios-switch sm"><input type="checkbox" data-m-toggle="split_compare" ${splitOn ? 'checked' : ''} /><i></i></span>
              </label>`
            : `<span class="m-pop-hint" data-m-quality-request>${esc(srHint)}</span>`
        }
      </div>

      <div class="m-pop-label"><span>${isIpad ? '画质增强' : '清晰度'}</span>${isIpad ? `<span class="m-pop-hint" data-m-quality-request>${esc(srHint)}</span>` : ''}</div>
      <div class="m-pop-chips">
        ${srOpts
          .map(
            ([val, lbl]) =>
              mobileTouchSrButton(val,lbl,srKey)
          )
          .join('')}
      </div>

      <div class="m-pop-label"><span>画面色彩</span></div>
      <div class="m-pop-chips">
        ${[
          ['none', '原色'],
          ['cinema_vivid', '臻彩'],
          ['anime_clear', '动漫'],
          ['night_warm', '护眼'],
        ]
          .map(
            ([val, lbl]) =>
              `<button class="m-chip ${enh.lut === val ? 'active' : ''}" type="button" data-m-lut="${val}" aria-pressed="${enh.lut===val}">${lbl}</button>`
          )
          .join('')}
      </div>

      <div class="m-pop-label"><span>影院音效</span></div>
      <div class="m-pop-chips">
        ${[
          ['native', '原声'],
          ['spatial_hrtf', '环绕'],
          ['night_dialogue_boost', '人声'],
        ]
          .map(
            ([val, lbl]) =>
              `<button class="m-chip ${audioKey === val ? 'active' : ''}" type="button" data-m-audio-dsp="${val}" aria-pressed="${audioKey===val}">${lbl}</button>`
          )
          .join('')}
      </div>

      <div class="m-pop-label"><span>画面比例</span></div>
      <div class="m-pop-chips">
        ${[['contain','适应','等比完整'],['cover','填充','等比裁切'],['fill','铺满','拉伸画面']].map(([mode,label,hint])=>`<button class="m-chip ${getMobileVideoFitMode()===mode?'active':''}" type="button" data-m-fit="${mode}" aria-pressed="${getMobileVideoFitMode()===mode}" aria-label="${label}：${hint}">${label}</button>`).join('')}
      </div>
      ${mobileAdvancedModeHtml()}
      ${mobileEvidenceHtml()}
    </div>
  `;
}

function renderQualityPopover(anchorEl, { replace = false } = {}) {
  popoverBackTarget = null;
  openFloatingPopover('quality', anchorEl, buildQualityPopoverHtml(), {
    width: isIpadShell() ? 316 : 268,
    prefer: 'above',
    replace,
  });
}

/* ==================== Slim More (⋯) Panel with Sub-Page Navigation ==================== */
function getDecodeShortLabel(info) {
  const map = {
    auto: '智能最优',
    browser_native: '原生直解',
    hls_mse: 'Hls.js MSE',
    webcodecs_hw: 'WebCodecs',
    hls_compat: 'AAC 流畅流',
    remux_aac: '兼容封装',
    ffmpeg_transcode: '兼容转码',
  };
  return map[info?.route] || map[info?.active] || '智能最优';
}

function readMobileMoreState() {
  if (!ctx) return null;
  const s = ctx.state;
  const enh = s.player.enhancement || {};
  const pur = enh.purify || {};
  const wmMode = pur.watermark_mode || 'off';
  const wmActive = wmMode !== 'off';
  const roiCnt = pur.fallback_rois?.length || 0;
  const purifySummary = wmActive
    ? isIpadShell()
      ? '物理逆混合'
      : '局部校正'
    : roiCnt > 0
      ? `手动框选(${roiCnt})`
      : pur.clean_hls_ads !== false
        ? '守护中'
        : '关闭';
  const dInfo = ctx?.getDecodeRouteInfo?.() || {};
  const decodeSummary = getDecodeShortLabel(dInfo);

  const tState = ctx?.tracksApi?.getState?.() || ctx?.tracksApi || {};
  const subTracks = Array.isArray(tState.subTracks) ? tState.subTracks : [];
  const activeSub = tState.activeSub ?? 'off';
  const activeSubItem =
    activeSub !== 'off' && String(activeSub) !== '-1'
      ? subTracks.find((t, idx) => String(t.id ?? idx) === String(activeSub))
      : null;
  const tracksSummary = activeSubItem ? activeSubItem.label || activeSubItem.name || '已开启字幕' : '字幕关闭';

  const dmMeta = ctx?.getDanmakuMeta?.() || {};
  const dmCount = Number(dmMeta.count ?? 0);
  const dmBadgeText = dmMeta.source
    ? `${dmMeta.source}${dmCount > 0 ? ` · ${dmCount}条` : ''}`
    : dmCount > 0
      ? `${dmCount} 条弹幕`
      : '自动匹配';

  const rawBrightness=ctx.getPlayerBrightnessInfo?.() || { supported:false,pct:100 };
  const native=rawBrightness.mode==='native';
  const supported=rawBrightness.supported===true;
  const min=native?-50:50,max=native?30:130;
  const rawValue=Number(rawBrightness.value??rawBrightness.pct??(native?0:100));
  const value=Math.min(max,Math.max(min,Number.isFinite(rawValue)?Math.round(rawValue):(native?0:100)));
  const brightness={supported,min,max,value,display:rawBrightness.display??(supported?`${value}%`:'原生不可调'),hint:rawBrightness.hint??(supported?'仅调整播放画面，不改变系统亮度':'当前原生输出不支持软件亮度调节')};
  return { s, wmActive, roiCnt, purifySummary, decodeSummary, tracksSummary, dmBadgeText, brightness };
}
function escapeBrightnessText(s) {
  return String(s).replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'})[c]);
}
function buildMorePopoverHtml() {
  const info = readMobileMoreState();
  if (!info) return '';
  const { s, wmActive, roiCnt, purifySummary, decodeSummary, tracksSummary, dmBadgeText, brightness } = info;
  return `
    <div class="m-pop-scroll">
      <div class="m-pop-top-bar">
        <span class="m-pop-title">更多设置</span>
      </div>

      <div class="m-more-quick-strip" data-m-more-quick${isPhonePortrait() ? '' : ' hidden'}>
              <button class="m-quick-action-tile" type="button" data-m-action="pip">
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
                  <rect x="3" y="4" width="18" height="15" rx="2.5"></rect>
                  <rect x="11.5" y="10.5" width="7" height="5.5" rx="1.2" fill="currentColor" stroke="none"></rect>
                </svg>
                <span>画中画</span>
              </button>
              <button class="m-quick-action-tile" type="button" data-m-action="lock">
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
                  <rect x="4" y="11" width="16" height="10" rx="2.5"></rect>
                  <path d="M8 11V7a4 4 0 0 1 8 0v4"></path>
                </svg>
                <span>锁屏</span>
              </button>
      </div>

      <div class="m-settings-group">
        <button class="m-nav-row" type="button" data-m-open-purify="1">
          <span class="m-nav-row-title">画面净化<span class="m-purify-dot" data-m-more-purify-dot${wmActive || roiCnt > 0 ? '' : ' hidden'}></span></span>
          <span class="m-nav-row-val" data-m-more-summary="purify">${esc(purifySummary)} ›</span>
        </button>
        <button class="m-nav-row" type="button" data-m-open-decode="1">
          <span class="m-nav-row-title">解码与引擎</span>
          <span class="m-nav-row-val" data-m-more-summary="decode">${esc(decodeSummary)} ›</span>
        </button>
        <button class="m-nav-row" type="button" data-m-open-tracks="1">
          <span class="m-nav-row-title">字幕与音轨</span>
          <span class="m-nav-row-val" data-m-more-summary="tracks">${esc(tracksSummary)} ›</span>
        </button>
      </div>

      <div class="m-settings-group m-more-brightness-group">
        <div class="m-brightness-top"><label for="mMoreBrightnessRange">画面亮度</label><span id="mMoreBrightnessVal" data-m-brightness-val>${escapeBrightnessText(brightness.display)}</span></div>
        <input id="mMoreBrightnessRange" class="m-brightness-range" data-m-brightness-range type="range" min="${brightness.min}" max="${brightness.max}" step="1" value="${brightness.value}" aria-label="软件画面亮度" aria-valuetext="${escapeBrightnessText(brightness.display)}" aria-disabled="${!brightness.supported}" ${brightness.supported ? '' : 'disabled'} />
        <div class="m-pop-hint" data-m-brightness-hint>${escapeBrightnessText(brightness.hint)}</div>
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
              `<button class="m-chip ${String(s.player.sleepMode || '0') === val ? 'active' : ''}" type="button" data-m-sleep="${val}">${lbl}</button>`
          )
          .join('')}
      </div>

      <div class="m-settings-group" style="margin-top:10px">
        <div class="m-pop-row">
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
            <div>弹幕源</div>
            <div class="m-pop-hint" data-m-more-summary="danmaku">${esc(dmBadgeText)}</div>
          </div>
          <button class="m-chip" type="button" data-m-import-xml="1">导入 XML</button>
        </div>
      </div>
    </div>
  `;
}


const MOBILE_PURIFY_BUTTONS=new Set(['btnOwnedCardScan','btnOwnedCardKeepOriginal','btnPurifyCompatOriginal','btnPurifyReturnNative','btnReloadRawStream']);
const MOBILE_PURIFY_CHECKS=new Set(['ownedCardConsent','purifyHlsAuthorizedCurrent']);
const MOBILE_PURIFY_STATES=['idle','detecting','candidate','skipped','original','blocked','error','calibrating','armed'];
function buildMobileOwnedAutomationHtml(){
  return "<div class=\"purify-auto-stack\" id=\"mobilePurifyOwnedAutomation\" aria-label=\"本次片源自动净化\">\n  <div class=\"purify-auto-card\">\n    <div class=\"purify-auto-heading\"><span class=\"purify-auto-icon-box\"><svg class=\"purify-auto-icon\" viewBox=\"0 0 24 24\" aria-hidden=\"true\" focusable=\"false\"><rect x=\"3\" y=\"5\" width=\"18\" height=\"14\" rx=\"3\"/><path d=\"M9 9l4 3-4 3V9Zm7 0v6\"/></svg></span><div><strong>整屏插播卡</strong><span>只跳过有证片段</span></div></div>\n    <label class=\"purify-auto-consent\"><input type=\"checkbox\" data-m-purify-proxy-check=\"ownedCardConsent\" autocomplete=\"off\" aria-describedby=\"mobileOwnedCardScope\"/><span>授权处理当前本地片源</span></label>\n    <div class=\"purify-auto-actions\"><button class=\"m-chip\" data-m-purify-proxy-button=\"btnOwnedCardScan\" type=\"button\" disabled>检测并跳过</button><button class=\"m-chip\" data-m-purify-proxy-button=\"btnOwnedCardKeepOriginal\" type=\"button\" disabled>停止 · 原片</button></div>\n    <p class=\"purify-auto-status\" data-m-purify-mirror-status=\"ownedCardStatus\" data-state=\"idle\" role=\"status\" aria-live=\"polite\">未启用 · 保持原片</p>\n    <p class=\"purify-auto-note\" id=\"mobileOwnedCardScope\">整屏检测目前仅 Windows 已授权本地原片；手机/iPad 暂未验证，保留原片。</p>\n  </div>\n  <div class=\"purify-auto-card\">\n    <div class=\"purify-auto-heading\"><span class=\"purify-auto-icon-box\"><svg class=\"purify-auto-icon\" viewBox=\"0 0 24 24\" aria-hidden=\"true\" focusable=\"false\"><path d=\"M8 3H5a2 2 0 0 0-2 2v3m13-5h3a2 2 0 0 1 2 2v3M3 16v3a2 2 0 0 0 2 2h3m13-5v3a2 2 0 0 1-2 2h-3\"/><rect x=\"8\" y=\"8\" width=\"8\" height=\"8\" rx=\"2.5\"/></svg></span><div><strong>局部叠层校正</strong><span>复杂背景 · 最小有证区域</span></div></div>\n    <details class=\"m-runtime-evidence purify-auto-disclosure\"><summary><span>选择无叠层对照素材</span></summary><div class=\"purify-reference-form\">\n      <p class=\"purify-auto-note\" id=\"mobileOwnedMaskScope\">暂停短本地片段，选同场景干净视频与原色。仅限自有或获准编辑，非署名／版权／平台标识。</p>\n      <label class=\"purify-auto-field\"><span>干净对照视频</span><input type=\"file\" data-m-mask-field=\"reference\" accept=\"video/*\" aria-describedby=\"mobileOwnedMaskScope\"/></label>\n      <label class=\"purify-auto-field purify-auto-color\"><span>已知叠层原色</span><input type=\"color\" data-m-mask-field=\"color\" value=\"#d3398f\"/></label>\n      <label class=\"purify-auto-consent\"><input data-m-mask-field=\"consent\" type=\"checkbox\" autocomplete=\"off\" aria-describedby=\"mobileOwnedMaskScope\"/><span>确认当前片源及对照均获授权</span></label>\n      <button class=\"m-chip purify-auto-full\" data-m-mask-action=\"start\" type=\"button\" disabled>检测并预览</button>\n    </div></details>\n    <div class=\"purify-auto-footer\"><p class=\"purify-auto-status\" data-m-mask-status role=\"status\" aria-live=\"polite\">未启用 · 保持原画</p><button class=\"m-chip purify-auto-restore\" data-m-mask-action=\"original\" type=\"button\" disabled>恢复原画</button></div>\n  </div>\n  <details class=\"m-runtime-evidence purify-auto-disclosure\"><summary><span>播放通道</span></summary><div class=\"purify-reference-form\">\n    <div class=\"purify-auto-actions\"><button class=\"m-chip\" data-m-purify-proxy-button=\"btnPurifyCompatOriginal\" type=\"button\" disabled>兼容原画</button><button class=\"m-chip\" data-m-purify-proxy-button=\"btnPurifyReturnNative\" type=\"button\" disabled>原生原画</button></div>\n    <p class=\"purify-auto-status\" data-m-purify-mirror-status=\"purifyCompatRouteStatus\" role=\"status\" aria-live=\"polite\">播放通道待确认</p><p class=\"purify-auto-note\">切换后需重新确认本次净化授权。</p>\n  </div></details>\n</div>";
}
function currentMobilePurifyScope(){
  const p=ctx?.state?.player;
  return p?JSON.stringify([p.streamLoadId,p.activeSourceSnapshot?.key||'',p.detail?.item?.id||'',p.episodeIdx,p.streamIdx]):'';
}
function setMobilePurifyText(el,v){
  const text=String(v||'').trim();
  if(el&&el.textContent!==text)el.textContent=text;
}
function setMobilePurifyDisabled(el,disabled){
  if(!el)return;
  const v=Boolean(disabled);
  if(el.disabled!==v)el.disabled=v;
  if(el.getAttribute('aria-disabled')!==String(v))el.setAttribute('aria-disabled',String(v));
}
function readMobileMaskState(){
  try{return ctx?.getOwnedDynamicMaskPreviewState?.()||{available:false,status:'idle',message:'等待当前本地片源'};}
  catch{return {available:false,status:'error',message:'当前未获确认 · 保持原画'};}
}
function syncMobileOwnedAutomation(pop){
  if(!pop)return;
  const scope=currentMobilePurifyScope();
  if(pop._purifySourceScope!==scope){
    pop._purifySourceScope=scope;
    const ref=pop.querySelector('[data-m-mask-field=reference]');
    if(ref&&ref.value)ref.value='';
    const consent=pop.querySelector('[data-m-mask-field=consent]');
    if(consent)consent.checked=false;
  }
  for(const el of pop.querySelectorAll('[data-m-purify-proxy-button]')){
    const key=el.dataset.mPurifyProxyButton,src=MOBILE_PURIFY_BUTTONS.has(key)?$('#'+key):null;
    setMobilePurifyDisabled(el,!src||src.disabled||src.hidden||src.classList.contains('hidden'));
  }
  for(const el of pop.querySelectorAll('[data-m-purify-proxy-check]')){
    const key=el.dataset.mPurifyProxyCheck,src=MOBILE_PURIFY_CHECKS.has(key)?$('#'+key):null;
    const checked=Boolean(src?.checked);
    if(el.checked!==checked)el.checked=checked;
    setMobilePurifyDisabled(el,!src||src.disabled);
  }
  for(const el of pop.querySelectorAll('[data-m-purify-mirror-status]')){
    const id=el.dataset.mPurifyMirrorStatus;
    const src=['ownedCardStatus','purifyCompatRouteStatus','purifyAdBadge'].includes(id)?$('#'+id):null;
    setMobilePurifyText(el,src?.textContent||'等待当前片源 · 保持原画');
    const key=String(src?.dataset?.state||'idle');
    const state=MOBILE_PURIFY_STATES.includes(key)?key:'idle';if(el.dataset.state!==state)el.dataset.state=state;
  }
  const state=readMobileMaskState();
  const ref=pop.querySelector('[data-m-mask-field=reference]');
  const consent=pop.querySelector('[data-m-mask-field=consent]');
  const start=pop.querySelector('[data-m-mask-action=start]');
  const original=pop.querySelector('[data-m-mask-action=original]');
  setMobilePurifyDisabled(start,!state.available||state.status==='calibrating'||!ref?.files?.length||!consent?.checked||typeof ctx?.startOwnedDynamicMaskPreview!=='function');
  setMobilePurifyDisabled(original,typeof ctx?.clearOwnedDynamicMaskPreview!=='function'||state.status==='idle');
  const status=pop.querySelector('[data-m-mask-status]');
  if(status){
    // Only a detector-verified candidate can be stated here, not pixel effect.
    // The current implementation has no per-frame displayed-pixel readback.
    setMobilePurifyText(status,(!state.available&&state.status==='idle'&&state.unavailableReason)?state.unavailableReason+' · 保持原画':(state.message||'未启用 · 保持原画'));
    const phase=MOBILE_PURIFY_STATES.includes(state.status)?state.status:'idle';if(status.dataset.state!==phase)status.dataset.state=phase;
  }
  const hls=pop.querySelector('[data-m-toggle=purify_hls]');
  const lb=pop.querySelector('[data-m-toggle=purify_lb]');
  const compare=pop.querySelector('[data-m-toggle=split_compare]');
  if(hls){hls.checked=Boolean($('#togglePurifyHls')?.checked);setMobilePurifyDisabled(hls,!$('#togglePurifyHls')||$('#togglePurifyHls').disabled);}
  if(lb){lb.checked=Boolean($('#togglePurifyLetterbox')?.checked);setMobilePurifyDisabled(lb,!$('#togglePurifyLetterbox')||$('#togglePurifyLetterbox').disabled);}
  if(compare)compare.checked=ctx?.state?.player?.enhancement?.split_compare_ratio!=null;
}
function refreshMobilePurifyPopover(pop){
  const html=buildPurifyPopoverHtml();
  if(pop._purifyMarkup!==html){
    pop._purifyMarkup=html;
    const temp=document.createElement('template');
    temp.innerHTML=html;
    const current=pop.querySelector('#mobilePurifyLegacyContent');
    const next=temp.content.querySelector('#mobilePurifyLegacyContent');
    if(current&&next&&current.innerHTML!==next.innerHTML){
      // Only existing legacy summary/ROI controls may need replacement.
      // Never reconstruct the automatic form, file selection, consent, or folds.
      const focused=document.activeElement;
      const focusKey=focused&&current.contains(focused)&&focused.matches?.(':focus-visible')
        ?Array.from(focused.attributes).find(a=>a.name.startsWith('data-m-')):null;
      current.innerHTML=next.innerHTML;
      if(focusKey){
        const restore=Array.from(current.querySelectorAll('button,input')).find(el=>el.getAttribute(focusKey.name)===focusKey.value&&!el.disabled);
        if(restore?.getClientRects().length)restore.focus({preventScroll:true});
      }
    }
  }
  syncMobileOwnedAutomation(pop);
}
function handleMobilePurifyClick(e){
  if(activePopoverKind!=='purify')return false;
  const proxy=e.target.closest?.('[data-m-purify-proxy-button]');
  if(proxy){
    const key=proxy.dataset.mPurifyProxyButton,src=MOBILE_PURIFY_BUTTONS.has(key)?$('#'+key):null;
    if(!proxy.disabled&&src&&!src.disabled&&!src.hidden&&!src.classList.contains('hidden'))src.click();
    syncMobileOwnedAutomation($('#mobilePopover'));return true;
  }
  const action=e.target.closest?.('[data-m-mask-action]');
  if(!action)return false;
  const pop=$('#mobilePopover');
  if(action.disabled)return true;
  if(action.dataset.mMaskAction==='original'){
    ctx?.clearOwnedDynamicMaskPreview?.('已恢复原画');
    syncMobileOwnedAutomation(pop);
    return true;
  }
  if(action.dataset.mMaskAction==='start'){
    const ref=pop.querySelector('[data-m-mask-field=reference]'),color=pop.querySelector('[data-m-mask-field=color]'),consent=pop.querySelector('[data-m-mask-field=consent]');
    const state=readMobileMaskState();
    if(state.available&&ref?.files?.[0]&&consent?.checked&&typeof ctx?.startOwnedDynamicMaskPreview==='function'){
      try{
        const pending=ctx.startOwnedDynamicMaskPreview(ref.files[0], color.value, true);
        Promise.resolve(pending).catch(()=>ctx?.clearOwnedDynamicMaskPreview?.('本次未确认 · 保持原画')).finally(()=>{if(activePopoverKind==='purify')syncMobileOwnedAutomation($('#mobilePopover'));});
      }catch{ctx?.clearOwnedDynamicMaskPreview?.('本次未确认 · 保持原画');}
      syncMobileOwnedAutomation(pop);
    }
    return true;
  }
  return false;
}
function handleMobilePurifyChange(input){
  if(activePopoverKind!=='purify')return false;
  if(input?.dataset?.mPurifyProxyCheck){
    const key=input.dataset.mPurifyProxyCheck,src=MOBILE_PURIFY_CHECKS.has(key)?$('#'+key):null;
    if(src&&!src.disabled&&!input.disabled){
      src.checked=input.checked;src.dispatchEvent(new Event('change',{bubbles:true}));
    }
    syncMobileOwnedAutomation($('#mobilePopover'));return true;
  }
  if(input?.dataset?.mMaskField){
    ctx?.clearOwnedDynamicMaskPreview?.('对照或授权已变更 · 保持原画');
    syncMobileOwnedAutomation($('#mobilePopover'));return true;
  }
  return false;
}

function buildPurifyPopoverHtml() {
  if (!ctx) return '';
  const isIpad = isIpadShell();
  const s = ctx.state;
  const enh = s.player.enhancement || {};
  const pur = enh.purify || {};
  const wmMode = pur.watermark_mode || 'off';
  const wmActive = wmMode !== 'off';
  const splitOn = enh.split_compare_ratio != null;
  const rois = pur.fallback_rois || [];
  const tier = ctx.getPurifyTierInfo?.() || {
    label: isIpad ? 'iPad 物理去混合' : '手机局部校正',
    badge: isIpad ? '触控框选' : '性能以实测为准',
    allowManualRoi: isIpad,
  };
  const sum = ctx.getPurifyEngineSummary?.() || {
    active: wmActive,
    pill: wmActive ? '局部校正已请求' : '待命',
    detail: '仅处理有权修改的素材，效果请对比预览',
  };

  return `
    <div class="m-pop-scroll">
      <div class="m-pop-top-bar">
        ${
          popoverBackTarget === 'more'
            ? `<button class="m-pop-back-btn" type="button" data-m-pop-back="more">‹ 返回</button>`
            : ''
        }
        <span class="m-pop-title">画面净化</span>
        <label class="m-pop-inline-switch">
          <span>对比</span>
          <span class="ios-switch sm"><input type="checkbox" data-m-toggle="split_compare" ${splitOn ? 'checked' : ''} /><i></i></span>
        </label>
      </div>

      ${buildMobileOwnedAutomationHtml()}
      <details class="m-runtime-evidence" id="mobilePurifyManualFold"><summary>手动校正与区域</summary>
      <div id="mobilePurifyLegacyContent">
      <div class="m-purify-tier-pill">${esc(tier.label)} · ${esc(tier.badge)}</div>

      <div class="m-pop-label"><span>叠层校正</span><span class="m-nav-row-val">${wmActive ? (isIpad ? '物理逆混合' : '局部校正') : '关闭'}</span></div>
      <div class="m-pop-chips" style="margin-bottom:8px">
        <button class="m-chip ${!wmActive ? 'active' : ''}" type="button" data-m-wm-mode="off">关闭</button>
        <button class="m-chip ${wmActive ? 'active' : ''}" type="button" data-m-wm-mode="auto_temporal">${isIpad ? '物理逆混合' : '局部校正'}</button>
      </div>

      <div class="m-purify-status-card">
        <div class="m-purify-status-head">
          <span class="m-purify-status-pill ${sum.active ? 'active' : ''}">${esc(sum.pill)}</span>
          ${wmActive ? `<button class="m-chip" type="button" data-m-recal-alpha="1" style="padding:3px 8px;font-size:10.5px">重校准</button>` : ''}
        </div>
        <div class="m-pop-hint" style="margin-top:4px">${esc(sum.detail)}</div>
      </div>

      ${
        isIpad
          ? `<div class="m-settings-group" style="margin-top:8px">
              <div class="m-pop-row">
                <div>
                  <div>触控区域校正 (${rois.length}/2)</div>
                  <div class="m-pop-hint">支持手指 / Pencil 精准框选叠层</div>
                </div>
                <div style="display:flex;gap:6px">
                  <button class="m-chip" type="button" data-m-roi-draw="1">框选</button>
                  ${rois.length > 0 ? `<button class="m-chip" type="button" data-m-roi-clear="1">清空</button>` : ''}
                </div>
              </div>
              <div class="m-pop-row">
                <div>
                  <div>仅叠层出现时校正</div>
                  <div class="m-pop-hint">叠层消失自动停用 · 防误伤正片</div>
                </div>
                <label class="ios-switch sm"><input type="checkbox" data-m-toggle="manual_gate" ${s.player.manualPresenceGate !== false ? 'checked' : ''} /><i></i></label>
              </div>
            </div>`
          : ''
      }

      </div>
      </details>

      <div class="m-settings-group mobile-purify-hls" style="margin-top:8px">
        <div class="m-pop-row">
          <div>
            <div>按广告标记跳过</div>
            <div class="m-pop-hint">未标记片段可能保留</div>
          </div>
          <label class="ios-switch sm"><input type="checkbox" data-m-toggle="purify_hls" /><i></i></label>
        </div>
        <label class="purify-auto-consent"><input type="checkbox" data-m-purify-proxy-check="purifyHlsAuthorizedCurrent" autocomplete="off"/><span>授权处理当前自有线路</span></label>
        <p class="purify-auto-status" data-m-purify-mirror-status="purifyAdBadge" role="status" aria-live="polite">等待片单检测</p>
        <button class="m-chip purify-auto-full" data-m-purify-proxy-button="btnReloadRawStream" type="button" disabled>恢复原始流</button>
        <div class="m-pop-row">
          <div>
            <div>宽屏黑边净化</div>
            <div class="m-pop-hint">按识别区域处理，注意字幕</div>
          </div>
          <label class="ios-switch sm"><input type="checkbox" data-m-toggle="purify_lb" ${pur.clean_letterbox_ads !== false ? 'checked' : ''} /><i></i></label>
        </div>
      </div>
    </div>
  `;
}

function renderPurifyPopover(anchorEl, { fromMore = false, replace = false } = {}) {
  popoverBackTarget = fromMore ? 'more' : null;
  const html=buildPurifyPopoverHtml();
  openFloatingPopover('purify', anchorEl, html, {
    width: isIpadShell() ? 318 : 268,
    prefer: 'below',
    replace,
  });
  const pop=$('#mobilePopover');
  if(activePopoverKind==='purify'&&pop?.querySelector('#mobilePurifyOwnedAutomation')){
    pop._purifyMarkup=html;syncMobileOwnedAutomation(pop);
  }
}

function renderMorePopover(anchorEl, { replace = false } = {}) {
  popoverBackTarget = null;
  openFloatingPopover('more', anchorEl, buildMorePopoverHtml(), {
    width: isIpadShell() ? 306 : 264,
    prefer: 'below',
    replace,
  });
}

function buildTracksPopoverHtml() {
  const tState = ctx?.tracksApi?.getState?.() || ctx?.tracksApi || {};
  const subTracks = Array.isArray(tState.subTracks) ? tState.subTracks : [];
  const activeSub = tState.activeSub ?? 'off';
  const subSize = tState.subSize || 'md';
  const subDelay = Number(tState.subDelay ?? 0);
  const audioTracks =
    Array.isArray(tState.audioTracks) && tState.audioTracks.length
      ? tState.audioTracks
      : [{ id: 0, label: '默认音轨' }];
  const activeAudio = tState.activeAudio ?? 0;
  const delayLabel = `${subDelay > 0 ? '+' : ''}${subDelay.toFixed(1)}s`;
  const subOffActive =
    activeSub === 'off' ||
    String(activeSub) === '-1' ||
    activeSub === null ||
    activeSub === undefined ||
    activeSub === '';

  return `
    <div class="m-pop-scroll">
      <div class="m-pop-top-bar">
        ${
          popoverBackTarget === 'more'
            ? `<button class="m-pop-back-btn" type="button" data-m-pop-back="more">‹ 返回</button>`
            : ''
        }
        <span class="m-pop-title">字幕与音轨</span>
        <button class="m-chip" type="button" data-m-load-sub="1" style="padding:3px 8px;font-size:10.5px">+ 本地字幕</button>
      </div>

      <div class="m-pop-label"><span>字幕轨道</span></div>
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

function renderTracksPopover(anchorEl, { fromMore = false, replace = false } = {}) {
  popoverBackTarget = fromMore ? 'more' : null;
  openFloatingPopover('tracks', anchorEl, buildTracksPopoverHtml(), {
    width: isIpadShell() ? 308 : 264,
    prefer: fromMore ? 'below' : 'above',
    replace,
  });
}

function buildDecodePopoverHtml() {
  const info = ctx?.getDecodeRouteInfo?.() || {
    route: 'auto',
    active: 'browser_native',
    reason: '系统播放',
    telemetry: '',
    caps: null,
    ffmpegReady: false,
    hasHlsCompat: false,
  };
  const caps = info.caps;
  const badge = (label, c) => {
    const exactEstimate=c?.evidence==='media-capabilities-estimate'&&c.width===3840&&c.height===2160&&c.bitrate===25000000&&c.framerate===60;
    const predictedEfficient=exactEstimate&&c.configurationSupported===true&&c.supported===true&&c.smooth===true&&c.powerEfficient===true;
    const mark=!c?'未探测':exactEstimate&&c.configurationSupported===false?'该配置不支持':c.supported!==true?'未确认':predictedEfficient?'支持·预测高效':c.evidence==='mime-only'?'格式支持':exactEstimate&&c.configurationSupported===true&&c.smooth===false?'支持·预测不顺':'支持·待实测';
    const cls=predictedEfficient?'active':'';
    const detail=exactEstimate?'4K60 / 25 Mb/s 指定配置预测，非当前实际解码':c?.evidence==='mime-only'?'仅格式声明，当前解码器和码率未验证':'当前解码能力未验证';
    return `<span class="m-chip ${cls}" style="pointer-events:none;font-size:10px;padding:3px 6px" title="${esc(detail)}" aria-label="${esc(label+' '+mark+' '+detail)}">${esc(label)} ${esc(mark)}</span>`;
  };
  const webcodecsAvail = typeof VideoDecoder === 'function' && info.webcodecsSupported !== false;
  const opts = [
    { key: 'auto', label: '智能最优', hint: '能力探测与异常回退' },
    { key: 'browser_native', label: '原生直解', hint: '系统播放能力' },
    { key: 'hls_mse', label: 'Hls.js MSE', hint: 'HLS/MSE 播放' },
    {
      key: 'webcodecs_hw',
      label: webcodecsAvail ? 'WebCodecs' : 'WebCodecs (不可用)',
      hint: '解码设备以实测为准',
      disabled: !webcodecsAvail,
    },
  ];
  if (info.hasHlsCompat) {
    opts.push({ key: 'hls_compat', label: 'AAC HLS', hint: '有声兼容流畅流' });
  }
  if (info.ffmpegReady) {
    opts.push({ key: 'remux_aac', label: '兼容封装', hint: '视频直通 + AAC 音频' });
    opts.push({ key: 'ffmpeg_transcode', label: '兼容转码', hint: '请求 H.264 / AAC 兼容输出' });
  }
  const activeMap = {
    browser_native: '系统播放',
    hls_mse: 'Hls.js MSE',
    webcodecs_hw: 'WebCodecs',
    hls_compat: 'AAC HLS',
    remux_aac: 'Remux',
    ffmpeg_transcode: '软解转码',
  };
  const extraBits = [];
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
      <div class="m-pop-top-bar">
        ${
          popoverBackTarget === 'more'
            ? `<button class="m-pop-back-btn" type="button" data-m-pop-back="more">‹ 返回</button>`
            : ''
        }
        <span class="m-pop-title">解码与引擎</span>
      </div>

      <div class="m-pop-label"><span>4K60 / 25 Mb/s 能力探测</span><span class="m-pop-hint">非实际解码</span></div>
      <div class="m-pop-chips" style="margin-bottom:8px">
        ${badge('H.264', caps?.h264_4k)}
        ${badge('HEVC', caps?.hevc_4k)}
        ${badge('AV1', caps?.av1_4k)}
        ${badge('VP9', caps?.vp9_4k)}
      </div>

      <div class="m-pop-label"><span>解码路线</span><span class="m-pop-hint">${esc(activeMap[info.active] || '智能最优')}</span></div>
      <div class="m-pop-chips">
        ${opts
          .map(
            (o) =>
              `<button class="m-chip ${info.route === o.key ? 'active' : ''}" type="button" data-m-decode-route="${o.key}" title="${esc(o.hint)}"${o.disabled ? ' disabled style="opacity:0.42;cursor:not-allowed"' : ''}>${esc(o.label)}</button>`
          )
          .join('')}
      </div>
      <div class="m-pop-hint" style="margin-top:8px">${esc(info.reason)}</div>
      ${telemetryLine ? `<div class="m-pop-hint" style="margin-top:4px;opacity:0.78;white-space:nowrap;overflow:hidden;text-overflow:ellipsis">${esc(telemetryLine)}</div>` : ''}
    </div>
  `;
}

function renderDecodePopover(anchorEl, { fromMore = false, replace = false } = {}) {
  popoverBackTarget = fromMore ? 'more' : null;
  openFloatingPopover('decode', anchorEl, buildDecodePopoverHtml(), {
    width: isIpadShell() ? 306 : 264,
    prefer: 'below',
    replace,
  });
}

function getMobileVideoFitMode() {
  const mode=ctx?.getVideoFitMode?.() || ctx?.state?.player?.videoFitMode || 'contain';
  return ['contain','cover','fill'].includes(mode)?mode:'contain';
}


// Telemetry refreshes repeatedly while playing. Never replace the quality
// controls or native <details> while the user's pointer/focus is on them.
function updateMobileQualityPopover(pop) {
  const enhancement=ctx?.state?.player?.enhancement||{};
  const srKey=getTouchSrKey(enhancement.super_res);
  const selections=[
    ['mSr',srKey],['mLut',enhancement.lut||'none'],
    ['mAudioDsp',enhancement.audio_dsp||'native'],['mFit',getMobileVideoFitMode()]
  ];
  for(const [key,value] of selections){
    const attr=key.replace(/[A-Z]/g,m=>'-'+m.toLowerCase());
    for(const button of pop.querySelectorAll('[data-'+attr+']')){
      const active=button.dataset[key]===value;
      button.classList.toggle('active',active);
      const pressed=String(active);
      if(button.getAttribute('aria-pressed')!==pressed)button.setAttribute('aria-pressed',pressed);
      if(key==='mSr'){
        const next=button.dataset.mSr,choice=getMobileAdvancedMode('super_res',next),disabled=!choice.enabled||choice.pending;
        if(button.disabled!==disabled)button.disabled=disabled;
        if(button.getAttribute('aria-disabled')!==String(disabled))button.setAttribute('aria-disabled',String(disabled));
        const label=button.textContent?.trim()||next,hint=choice.pending?'切换中':choice.enabled?'请求 '+label:choice.reason;
        if(button.getAttribute('aria-label')!==label+'：'+hint)button.setAttribute('aria-label',label+'：'+hint);
        if(button.getAttribute('title')!==hint)button.setAttribute('title',hint);
      }
    }
  }
  updateMobileAdvancedModes(pop);
  const split=pop.querySelector('[data-m-toggle="split_compare"]');
  if(split && split.checked!==(enhancement.split_compare_ratio!=null))split.checked=enhancement.split_compare_ratio!=null;
  const hint=getMobileQualityRequestHint(srKey);
  for(const el of pop.querySelectorAll('[data-m-quality-request]'))if(el.textContent!==hint)el.textContent=hint;
  const evidence=getMobilePlaybackEvidence();
  for(const el of pop.querySelectorAll('[data-m-evidence]')){
    const value=String(evidence[el.dataset.mEvidence]??'');
    if(el.textContent!==value)el.textContent=value;
  }
}

function updateMobileMorePopover(pop) {
  const info = readMobileMoreState();
  if (!info || !pop) return;
  const { s, wmActive, roiCnt, purifySummary, decodeSummary, tracksSummary, dmBadgeText, brightness } = info;
  const quick = pop.querySelector('[data-m-more-quick]');
  if (quick) quick.hidden = !isPhonePortrait();
  const dot = pop.querySelector('[data-m-more-purify-dot]');
  if (dot) dot.hidden = !(wmActive || roiCnt > 0);
  const summaries = { purify: `${purifySummary} ›`, decode: `${decodeSummary} ›`, tracks: `${tracksSummary} ›`, danmaku: dmBadgeText };
  for (const node of pop.querySelectorAll('[data-m-more-summary]')) {
    const value = summaries[node.dataset.mMoreSummary];
    if (value !== undefined && node.textContent !== value) node.textContent = value;
  }
  for (const button of pop.querySelectorAll('[data-m-sleep]')) button.classList.toggle('active',String(s.player.sleepMode || '0')===button.dataset.mSleep);
  for (const [selector, checked] of [['[data-m-toggle="vol_boost"]',Boolean(s.player.volumeBoostOn)],['[data-m-toggle="auto_skip"]',Boolean(s.settings?.autoSkipIntro)]]) {
    const input = pop.querySelector(selector); if (input && input.checked !== checked) input.checked = checked;
  }
  const range=pop.querySelector('[data-m-brightness-range]');
  const value=brightness.display;
  if (range) {
    if(range.min!==String(brightness.min))range.min=String(brightness.min);
    if(range.max!==String(brightness.max))range.max=String(brightness.max);
    if (range.value !== String(brightness.value)) range.value = String(brightness.value);
    if (range.disabled !== !brightness.supported) range.disabled = !brightness.supported;
    if (range.getAttribute('aria-disabled') !== String(!brightness.supported)) range.setAttribute('aria-disabled',String(!brightness.supported));
    if (range.getAttribute('aria-valuetext') !== value) range.setAttribute('aria-valuetext',value);
  }
  const label=pop.querySelector('[data-m-brightness-val]');if (label && label.textContent !== value) label.textContent=value;
  const hint=pop.querySelector('[data-m-brightness-hint]');
  const hintText=brightness.hint;
  if (hint && hint.textContent !== hintText) hint.textContent=hintText;
}

function refreshActivePopover() {
  if (!isMobilePopoverOpen()) return;
  const pop = $('#mobilePopover');
  if (!pop) return;
  if (activePopoverKind === 'quality') {
    updateMobileQualityPopover(pop);
  } else if(activePopoverKind==='lines'){
    refreshMobileLinePopover();
  } else if (activePopoverKind === 'more') {
    updateMobileMorePopover(pop);
  } else if (activePopoverKind === 'purify') {
    refreshMobilePurifyPopover(pop);
  } else if (activePopoverKind === 'decode') {
    pop.innerHTML = buildDecodePopoverHtml();
  } else if (activePopoverKind === 'tracks') {
    pop.innerHTML = buildTracksPopoverHtml();
  } else if (activePopoverKind === 'episodes' && !mobileEpCloudMode) {
    const eps=ctx?.state.player.detail?.episodes||[];
    const id=String(ctx?.state.player.detail?.item?.id||'');
    const cur=ctx?.state.player.episodeIdx||0;
    if(mobileEpisodeListRef!==eps||mobileEpisodeSelection?.mediaId!==id||
       mobileEpisodeSelection?.currentKey!==episodeIdentity(eps[cur])||
       mobileEpisodeSelection?.reverse!==Boolean(ctx?.state.player.epReverse)){
      if(eps.length)renderEpisodesPopover(activeAnchorEl||$('#mQuickEpBtn'),{replace:true});
    }
  }
}

export function refreshMobilePlayerUi() {
  if (!ctx) return;
  const s = ctx.state;
  const video = $('#cinemaVideo');
  const paused = Boolean(video?.paused);
  const isIpad = isIpadShell();

  $('#mCenterPlayBtn')?.classList.toggle('is-paused', paused);
  $('#mQuickPlayBtn')?.classList.toggle('is-paused', paused);

  const curEl = $('#mTimeCurrent');
  const totEl = $('#mTimeTotal');
  if (curEl) curEl.textContent = $('#timeCurrent')?.textContent || '00:00';
  if (totEl) totEl.textContent = $('#timeTotal')?.textContent || '00:00';

  const dmOn = Boolean(s.settings?.danmakuEnabled);
  $('#mQuickDanmakuBtn')?.classList.toggle('active', dmOn);

  const muted = Boolean(video?.muted || (video?.volume ?? 1) <= 0.001);
  $('#mQuickMuteBtn')?.classList.toggle('is-muted', muted);

  const sideBtn = $('#mPlayerSideBtn');
  if (sideBtn) {
    sideBtn.classList.toggle('active', Boolean(s.player.theaterSideOpen));
  }

  const enh = s.player.enhancement || {};
  const srKey = getTouchSrKey(enh.super_res);
  const qualActive =
    srKey !== 'off' ||
    (enh.lut && enh.lut !== 'none') ||
    (enh.audio_dsp && enh.audio_dsp !== 'native') ||
    enh.split_compare_ratio != null;

  const qualBtn = $('#mQuickQualityBtn') || $('#mQuickSharpBtn');
  if (qualBtn) {
    qualBtn.classList.toggle('active', qualActive);
    const label=srKey==='fsr_easu'?'✦ FSR':srKey!=='off'?'✦ 超分':isIpad?'✦ 画质':'画质';
    if(qualBtn.textContent!==label)qualBtn.textContent=label;
  }

  const eps = s.player.detail?.episodes || [];
  const hasCloudShare = Boolean(ctx?.hasActiveCloudShare?.());
  const isMultiEp = eps.length > 1;
  $('#mQuickEpBtn')?.classList.toggle('hidden', !isMultiEp && !hasCloudShare);

  const nextBtn = $('#mQuickNextBtn');
  if (nextBtn) {
    const isLast = (s.player.episodeIdx || 0) + 1 >= eps.length;
    nextBtn.classList.toggle('hidden', !isMultiEp);
    nextBtn.disabled = isLast;
  }

  const speedPill = $('#mQuickSpeedBtn');
  if (speedPill && video) {
    const r = Number(video.playbackRate || 1);
    speedPill.textContent = `${r === 1 ? '1.0' : r}×`;
    speedPill.classList.toggle('active', Math.abs(r - 1) > 0.01);
  }

  const tracksPill = $('#mQuickTracksBtn');
  if (tracksPill) {
    const tState = ctx?.tracksApi?.getState?.();
    const subOn = Boolean(tState && tState.activeSub && tState.activeSub !== 'off' && String(tState.activeSub) !== '-1');
    tracksPill.classList.toggle('active', subOn);
  }

  refreshActivePopover();
}

/* ==================== Popover Action Handlers ==================== */
function handlePopoverClick(e) {
  if (!ctx) return;
  if(handleMobilePurifyClick(e))return;

  const backBtn = e.target.closest?.('[data-m-pop-back]');
  if (backBtn) {
    if (backBtn.dataset.mPopBack === 'more') {
      renderMorePopover(activeAnchorEl || $('#mPlayerMoreBtn'), { replace: true });
    }
    return;
  }

  const heroBtn = e.target.closest?.('[data-m-hero-act]');
  if (heroBtn) {
    const act = heroBtn.dataset.mHeroAct;
    closeMobileSheet();
    if (act === 'detail' && heroActionItemId) ctx.openDetail(heroActionKind, heroActionItemId);
    else if (act === 'shuffle') ctx.shuffleHero();
    else if (act === 'dislike' && heroActionItemId) ctx.dislikeHero(heroActionItemId);
    return;
  }

  const rateBtn = e.target.closest?.('[data-m-rate]');
  if (rateBtn) {
    ctx.setPlaybackRate(Number(rateBtn.dataset.mRate));
    closeMobileSheet();
    refreshMobilePlayerUi();
    return;
  }

  const lineToggleBtn = e.target.closest?.('[data-m-line-toggle]');
  if (lineToggleBtn) {
    mobileLinesExpanded = !mobileLinesExpanded;
    renderLinesPopover(activeAnchorEl || $('#mQuickLineBtn'), { replace: true });
    return;
  }

  const lineBtn = e.target.closest?.('[data-m-line]');
  if (lineBtn) {
    if(lineBtn.disabled)return;
    // Mouse/touch compatibility click resolves the press-time identity even
    // if a source response reordered rows; keyboard activation uses focus.
    const expectedKey=(e.detail!==0?mobileLinePress?.key:null)||mobileRenderedLines[Number(lineBtn.dataset.mLine)];
    clearMobileLinePress();mobileLineRefreshPending=false;
    const streams=ctx.getActiveEpisodeStreams();
    const matches=streams.map((st,idx)=>mobileStreamKey(st)===expectedKey?idx:-1).filter(idx=>idx>=0);
    if(!expectedKey||matches.length!==1){
      ctx.showGestureToast?.('线路已更新，请重选',1100);
      renderLinesPopover(activeAnchorEl||$('#mQuickLineBtn'),{replace:true});
      return;
    }
    mobileLinesExpanded=false;
    closeMobileSheet();
    ctx.switchLine(matches[0],expectedKey);
    return;
  }

  const enrichBtn = e.target.closest?.('[data-m-enrich-lines]');
  if (enrichBtn) {
    if(exactAiPlayerDetail()||enrichBtn.disabled)return;
    enrichBtn.disabled=true;
    enrichBtn.textContent = '正在补充线路…';
    const anchor = activeAnchorEl || $('#mQuickLineBtn');
    Promise.resolve().then(()=>ctx.enrichLines?.()).catch(()=>{
      ctx.showGestureToast?.('补充线路失败，请重试',1100);
    }).finally(()=>{
      if(activePopoverKind==='lines'&&anchor)renderLinesPopover(anchor,{replace:true});
    });
    return;
  }

  const decodeBtn = e.target.closest?.('[data-m-decode-route]');
  if (decodeBtn) {
    if (decodeBtn.disabled) return;
    ctx.setDecodeRoute?.(decodeBtn.dataset.mDecodeRoute);
    closeMobileSheet();
    refreshMobilePlayerUi();
    return;
  }

  const epPageBtn=e.target.closest?.('[data-m-ep-page]');
  if(epPageBtn){
    mobileEpisodePageOverride=Number(epPageBtn.dataset.mEpPage);
    renderEpisodesPopover(activeAnchorEl||$('#mQuickEpBtn'),{replace:true});return;
  }
  if(e.target.closest?.('[data-m-ep-sort]')){
    ctx.state.player.epReverse=!ctx.state.player.epReverse;
    mobileEpisodeSelection=null;
    renderEpisodesPopover(activeAnchorEl||$('#mQuickEpBtn'),{replace:true});return;
  }
  const epBtn = e.target.closest?.('[data-m-play-ep]');
  if (epBtn) {
    const eps=ctx.state.player.detail?.episodes||[];
    const idx=resolveEpisodeIndex(eps,epBtn.dataset.mEpisodeId);
    if(idx<0){ctx.showGestureToast?.('分集已更新，请重选',1100);renderEpisodesPopover(activeAnchorEl||$('#mQuickEpBtn'),{replace:true});return;}
    const expectedId=eps[idx]?.id??null;
    closeMobileSheet();
    ctx.switchEpisode(idx,expectedId);
    return;
  }

  const epModeBtn = e.target.closest?.('[data-m-ep-mode]');
  if (epModeBtn) {
    mobileEpCloudMode = epModeBtn.dataset.mEpMode === 'cloud';
    renderEpisodesPopover(activeAnchorEl || $('#mQuickEpBtn'), { replace: true });
    return;
  }

  const cloudFolderBtn = e.target.closest?.('[data-m-cloud-folder]');
  if (cloudFolderBtn) {
    mobileCloudFolder = cloudFolderBtn.dataset.mCloudFolder || '';
    renderEpisodesPopover(activeAnchorEl || $('#mQuickEpBtn'), { replace: true });
    return;
  }

  const cloudFileBtn = e.target.closest?.('[data-m-cloud-file]');
  if (cloudFileBtn) {
    const f = mobileCloudVisibleFiles[Number(cloudFileBtn.dataset.mCloudFile)];
    closeMobileSheet();
    if (f) ctx.playCloudShareFile?.(f);
    return;
  }

  const retryAdvancedBtn=e.target.closest?.('[data-m-advanced-retry]');
  if(retryAdvancedBtn){
    if(!canRetryMobileAdvancedModes())return;
    try{
      Promise.resolve(ctx.retryAdvancedModes()).catch(()=>ctx.showGestureToast?.('检测失败，请重试',1300)).finally(refreshActivePopover);
    }catch{ctx.showGestureToast?.('检测失败，请重试',1300);}
    return;
  }
  const advancedModeBtn=e.target.closest?.('[data-m-sr-mode],[data-m-interp-mode]');
  if(advancedModeBtn){
    if(advancedModeBtn.disabled)return;
    const field=advancedModeBtn.hasAttribute('data-m-sr-mode')?'super_res':'interp';
    const key=advancedModeBtn.getAttribute(field==='super_res'?'data-m-sr-mode':'data-m-interp-mode');
    if(!MOBILE_ADVANCED_MODES[field].some(([id])=>id===key))return;
    const choice=getMobileAdvancedMode(field,key);
    if(!choice.enabled||choice.pending){
      ctx.showGestureToast?.(choice.pending?'切换中':choice.reason,1300);
      return;
    }
    // Shared dispatcher owns the authoritative request and actual evidence.
    try{
      Promise.resolve(ctx.requestAdvancedMode?.(field,key)).catch(()=>{
        ctx.showGestureToast?.('切换失败，请重试',1200);
      }).finally(refreshActivePopover);
    }catch{ctx.showGestureToast?.('切换失败，请重试',1200);}
    return;
  }

  const srBtn = e.target.closest?.('[data-m-sr]');
  if (srBtn) {
    if(srBtn.disabled)return;
    applyTouchSuperRes(srBtn.dataset.mSr);
    return;
  }

  const lutBtn = e.target.closest?.('[data-m-lut]');
  if (lutBtn) {
    ctx.setEnhancementField('lut', lutBtn.dataset.mLut);
    refreshActivePopover();
    return;
  }

  const dspBtn = e.target.closest?.('[data-m-audio-dsp]');
  if (dspBtn) {
    const val = dspBtn.dataset.mAudioDsp;
    ctx.setEnhancementField('audio_dsp', val);
    const labelMap = { native: '原声直出', spatial_hrtf: '空间环绕音效', night_dialogue_boost: '影院人声增强' };
    ctx.showGestureToast(`音效：${labelMap[val] || val}`, 1200);
    refreshActivePopover();
    return;
  }

  const sleepBtn = e.target.closest?.('[data-m-sleep]');
  if (sleepBtn) {
    const desktopBtn = $(`#moreSleepRow [data-sleep="${sleepBtn.dataset.mSleep}"]`);
    if (desktopBtn) desktopBtn.click();
    refreshActivePopover();
    return;
  }

  const fitBtn = e.target.closest?.('[data-m-fit]');
  if (fitBtn) {
    const mode=fitBtn.dataset.mFit;
    if (!['contain','cover','fill'].includes(mode) || typeof ctx.setVideoFitMode!=='function') return;
    Promise.resolve().then(()=>ctx.setVideoFitMode(mode)).then(()=>refreshActivePopover())
      .catch(()=>ctx.showGestureToast?.('画面比例暂不可用',1100));
    return;
  }

  const openPurifyBtn = e.target.closest?.('[data-m-open-purify]');
  if (openPurifyBtn) {
    renderPurifyPopover(activeAnchorEl || $('#mPlayerMoreBtn'), { fromMore: true, replace: true });
    return;
  }

  const wmModeBtn = e.target.closest?.('[data-m-wm-mode]');
  if (wmModeBtn) {
    const targetMode = wmModeBtn.dataset.mWmMode || 'off';
    // Phone thermal guard: disable heavy super-res only on phones (iPad allows concurrent SR + P1 deblend!)
    if (targetMode !== 'off' && !isIpadShell() && ctx.state.player.enhancement?.super_res !== 'off') {
      ctx.setEnhancementField('super_res', 'off');
      ctx.showGestureToast('为减轻负载，已请求原画并暂停超分', 1800);
    }
    ctx.setWatermarkMode(targetMode);
    refreshActivePopover();
    return;
  }

  const recalBtn = e.target.closest?.('[data-m-recal-alpha]');
  if (recalBtn) {
    ctx.recalibrateAlphaMatte?.();
    refreshActivePopover();
    return;
  }

  const roiDrawBtn = e.target.closest?.('[data-m-roi-draw]');
  if (roiDrawBtn) {
    closeMobileSheet();
    ctx.enterManualRoiDraw?.();
    return;
  }

  const roiClearBtn = e.target.closest?.('[data-m-roi-clear]');
  if (roiClearBtn) {
    ctx.clearManualRois?.();
    refreshActivePopover();
    return;
  }

  const openDecodeBtn = e.target.closest?.('[data-m-open-decode]');
  if (openDecodeBtn) {
    renderDecodePopover(activeAnchorEl || $('#mPlayerMoreBtn'), { fromMore: true, replace: true });
    return;
  }

  const openTracksBtn = e.target.closest?.('[data-m-open-tracks]');
  if (openTracksBtn) {
    renderTracksPopover(activeAnchorEl || $('#mPlayerMoreBtn'), { fromMore: true, replace: true });
    return;
  }

  const loadSubBtn = e.target.closest?.('[data-m-load-sub]');
  if (loadSubBtn) {
    const input = $('#localSubFileInput');
    if (input) {
      input.value = '';
      input.click();
    }
    return;
  }

  const importXmlBtn = e.target.closest?.('[data-m-import-xml]');
  if (importXmlBtn) {
    const input = $('#danmakuXmlInput');
    if (input) {
      input.value = '';
      input.click();
    }
    return;
  }

  const subTrackBtn = e.target.closest?.('[data-m-sub-track]');
  if (subTrackBtn) {
    const raw = subTrackBtn.dataset.mSubTrack;
    const id = /^-?\d+$/.test(raw) ? Number(raw) : raw;
    ctx.tracksApi?.selectSubtitle?.(id);
    refreshMobilePlayerUi();
    return;
  }

  const subSizeBtn = e.target.closest?.('[data-m-sub-size]');
  if (subSizeBtn) {
    ctx.tracksApi?.setSubSize?.(subSizeBtn.dataset.mSubSize);
    refreshActivePopover();
    return;
  }

  const subDelayBtn = e.target.closest?.('[data-m-sub-delay]');
  if (subDelayBtn) {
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
  if(handleMobilePurifyChange(input))return;
  const key = input?.dataset?.mToggle;
  if (!key || !ctx) return;

  if (key === 'split_compare') {
    ctx.toggleSplitCompare?.(input.checked);
    refreshActivePopover();
  } else if (key === 'mobile_wm') {
    if (input.checked) {
      if (ctx.state.player.enhancement?.super_res !== 'off') {
        ctx.setEnhancementField('super_res', 'off');
        ctx.showGestureToast('为防发热掉帧，已切回原画省电以运行去水印', 1800);
      }
      ctx.setWatermarkMode('auto_temporal');
    } else {
      ctx.setWatermarkMode('off');
    }
    refreshActivePopover();
  } else if (key === 'manual_gate') {
    ctx.toggleManualPresenceGate?.(input.checked);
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

/* ==================== Screen Lock & Auto-Fading Left-Edge Unlock Pill ==================== */
export function revealMobileLockOverlay() {
  if (!isScreenLocked) return;
  const stage = $('#playerStage');
  if (!stage) return;
  stage.classList.add('lock-hint-visible');
  clearTimeout(lockHintTimer);
  lockHintTimer = setTimeout(() => {
    stage.classList.remove('lock-hint-visible');
  }, 2600);
}

function setPlayerLocked(locked) {
  const next=Boolean(locked);
  if(next===isScreenLocked){if(next)revealMobileLockOverlay();return;}
  isScreenLocked=next;
  haptic('lock');
  const stage = $('#playerStage');
  clearTimeout(lockHintTimer);
  stage?.classList.toggle('is-locked', isScreenLocked);
  if (isScreenLocked) {
    closeMobileSheet();
    // Input/HUD lock is NOT an orientation or fullscreen lock.
    revealMobileLockOverlay();
  } else {
    stage?.classList.remove('lock-hint-visible');
    lastUnlockAt=performance.now();
    // Keep the existing landscape/fullscreen/video state untouched.
    ctx?.bumpHud?.();
    ctx?.showGestureToast?.('屏幕已解锁', 1100);
  }
}

export function isMobilePlayerLocked() {
  return isScreenLocked;
}

export function isMobilePlayerUnlockGuarded(){return performance.now()-lastUnlockAt<360;}
export function resetMobilePlayerState() {
  isScreenLocked = false;lastUnlockAt=-Infinity;
  clearTimeout(lockHintTimer);
  // Fit preference and renderer state belong to the shared player, not a mobile reset.
  mobileEpisodeSelection=null;mobileEpisodePageOverride=null;mobileEpisodeListRef=null;
  const stage = $('#playerStage');
  stage?.classList.remove('is-locked', 'lock-hint-visible');
  closeMobileSheet();
}

function bindMobilePlayerButtons() {
  // Isolate trusted touch/pointer sequences from the player's double-tap, seek,
  // long-press and parent back handling. Click remains keyboard accessible.
  for(const id of ['#mSideLockBtn','#mUnlockBtn','#mPlayerLockBtn']){
    const btn=$(id);if(!btn)continue;
    for(const event of ['pointerdown','pointerup','pointercancel','dblclick'])
      btn.addEventListener(event,e=>e.stopPropagation());
  }
  $('#mCenterPlayBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    ctx?.togglePlayPause(false);
    refreshMobilePlayerUi();
  });
  $('#mCenterBack10Btn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    ctx?.seekBy(-10);
  });
  $('#mCenterFwd10Btn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    ctx?.seekBy(10);
  });
  $('#mSideLockBtn')?.addEventListener('click', (e) => {
    e.preventDefault();e.stopPropagation();
    setPlayerLocked(true);
  });
  $('#mUnlockBtn')?.addEventListener('click', (e) => {
    e.preventDefault();e.stopPropagation();
    setPlayerLocked(false);
  });
  $('#mPlayerLockBtn')?.addEventListener('click', (e) => {
    e.preventDefault();e.stopPropagation();
    setPlayerLocked(true);
  });
  $('#mPlayerPipBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    closeMobileSheet();
    $('#playerPipBtn')?.click();
  });
  $('#mPlayerCastBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    closeMobileSheet();
    $('#playerCastBtn')?.click();
  });
  $('#mPlayerSideBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    closeMobileSheet();
    ctx?.toggleTheaterSide?.();
  });
  $('#mPlayerMoreBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    ctx?.bumpHud?.();
    renderMorePopover(e.currentTarget);
  });
  $('#mQuickPlayBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    ctx?.togglePlayPause(false);
    refreshMobilePlayerUi();
  });
  $('#mQuickNextBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    closeMobileSheet();
    ctx?.playNextEpisode?.();
  });
  $('#mQuickMuteBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    ctx?.toggleMute?.();
  });
  $('#mQuickDanmakuBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    ctx?.bumpHud?.();
    const el = $('#toggleDanmakuChk');
    if (el) {
      el.checked = !el.checked;
      el.dispatchEvent(new Event('change', { bubbles: true }));
      ctx?.showGestureToast?.(el.checked ? '弹幕已开启' : '弹幕已关闭', 1100);
    }
    setTimeout(refreshMobilePlayerUi, 0);
  });
  $('#mQuickQualityBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    ctx?.bumpHud?.();
    renderQualityPopover(e.currentTarget);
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
  $('#mQuickTracksBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
    ctx?.bumpHud?.();
    renderTracksPopover(e.currentTarget, { fromMore: false });
  });
  $('#mQuickFsBtn')?.addEventListener('click', (e) => {
    e.stopPropagation();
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
      requestAnimationFrame(() => {
        syncMobileTabBarThumb();
        // Mobile browser chrome/rotation can resize the viewport; keep the
        // same actionable controls when their live anchor remains visible.
        if(!isMobilePopoverOpen())return;
        const pop=$('#mobilePopover');
        const bounds=activeAnchorEl?.getBoundingClientRect();
        if(pop && activePopoverLayout && ['quality','speed','lines','more'].includes(activePopoverKind)
          && ctx?.state?.player?.open && bounds?.width>0 && bounds.height>0){
          if (activePopoverKind === 'more') updateMobileMorePopover(pop);
          positionPopover(pop,activeAnchorEl,activePopoverLayout);
          return;
        }
        closeMobileSheet();
      });
    },
    { passive: true }
  );
}
