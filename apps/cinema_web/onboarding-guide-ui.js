// ==========================================================================
// Biro Step-by-Step Interactive Onboarding Guide (Source Setup Focused)
// ==========================================================================

const STORAGE_KEY = 'biro_onboarding_guide_v1';

let guideCtx = null;
let guideOpen = false;
let currentIndex = 0;
let activeSteps = [];
let rootEl = null;
let spotlightEl = null;
let cardEl = null;
let keydownBound = false;
let repositionTimer = null;
let stepSeq = 0;

function isCompactViewport() {
  return window.innerWidth <= 760 || document.body.classList.contains('biro-mobile');
}

function getVisibleTarget(selectors) {
  const list = Array.isArray(selectors) ? selectors : [selectors];
  for (const sel of list) {
    if (!sel) continue;
    const el = document.querySelector(sel);
    if (!el) continue;
    const rect = el.getBoundingClientRect();
    const style = getComputedStyle(el);
    if (rect.width > 4 && rect.height > 4 && style.visibility !== 'hidden' && style.display !== 'none') {
      return el;
    }
  }
  return null;
}

function isTouchMobileGuide() {
  return (
    document.body.classList.contains('biro-mobile') ||
    document.body.classList.contains('biro-ipad') ||
    Boolean(window.__BIRO_NATIVE__?.platform)
  );
}

function isNativeIosTabBarActive() {
  return (
    document.body.classList.contains('biro-ios-native-tabbar') ||
    document.body.classList.contains('has-native-tabbar') ||
    document.body.classList.contains('has-native-ipad-nav') ||
    document.body.classList.contains('has-native-ipad-bottom-dock')
  );
}

function buildSteps({ sourceOnly = false } = {}) {
  if (isTouchMobileGuide()) {
    const nativeTabBar = isNativeIosTabBarActive();
    const isNonNativeIpad = document.body.classList.contains('biro-ipad') && !nativeTabBar;
    const mobileSteps = [
      {
        id: 'welcome',
        badge: '快速上手',
        title: '欢迎来到 Biro 影院',
        desc: nativeTabBar
          ? '底部原生导航栏可快速切换发现、分类、AI 短剧、片库与我的。'
          : '底部导航栏可快速切换发现、分类、AI 短剧、片库与我的。',
        tips: [
          '支持深色 / 浅色外观自适应，专注清爽流畅观影',
          '随时可点「跳过」，之后可在「我的」顶部再次打开本引导',
        ],
        selectors: nativeTabBar ? [] : isNonNativeIpad ? ['#navPill'] : ['.mobile-tab-bar'],
        highlightDock: true,
        anchorBottom: nativeTabBar,
        dockHint: nativeTabBar ? '↓ 底部原生导航栏：发现 · 分类 · AI短剧 · 片库 · 我的' : '',
        prepare: async (ctx) => {
          if (ctx.getView?.() !== 'home') ctx.goHome?.();
        },
      },
      {
        id: 'global-search',
        badge: '全局搜索',
        title: '全局聚合搜索',
        desc: '全局聚合搜索：一键检索在线高清、AI短剧与 4K 网盘',
        tips: [
          '点击右上角放大镜随时搜片，自动排重并拦截低清源',
          '配置 PanSou 盘搜节点后，4K 网盘通道将自动异步呈现结果',
        ],
        selectors: ['#openSearchBtn'],
        prepare: async (ctx) => {
          if (ctx.getView?.() !== 'home') ctx.goHome?.();
        },
      },
      {
        id: 'source-overview',
        badge: '在线影视源',
        title: '配置在线影视源',
        desc: '进入「我的 → 在线影视源」，一键同步健康站或导入 JSON / MacCMS 订阅：',
        tips: [
          '最快方式：点「一键同步」自动拉取高速清晰站点',
          '自定义订阅：支持粘贴 MoonTV / LibreTV / TVBox 订阅链接导入',
        ],
        selectors: ['#profilePageShell .biro-list-group', '#profilePageShell'],
        prepare: async (ctx) => {
          await ctx.openProfile?.(null);
        },
      },
      {
        id: 'cloud-local',
        badge: '网盘与片库',
        title: '接入 4K 网盘与私人媒体服',
        desc: '在同一页面按需开启 4K 网盘直链、Emby / Jellyfin、WebDAV 或 Stremio 插件：',
        tips: [
          '网盘 4K 直链：配置 PanSou 盘搜并绑定夸克 / 阿里等网盘，播完自动清理',
          '媒体服务器：连接 Emby / Jellyfin、WebDAV / AList 私人片库原画直连',
        ],
        selectors: ['#profilePageShell .biro-list-group', '#profilePageShell'],
        prepare: async (ctx) => {
          await ctx.openProfile?.(null);
        },
      },
      {
        id: 'ready-to-watch',
        badge: '准备就绪',
        title: '一切就绪，开始观影',
        desc: '进入任意影片即可播放，横竖屏均支持手势拖动进度、调节色彩与倍速。',
        tips: [
          '横屏播放时点击右下角菜单可切换选集、线路、色彩与画面比例',
          '如需再次查看指南，随时在「我的」页面点击「使用引导」',
        ],
        selectors: [],
        prepare: async (ctx) => {
          ctx.closeSubpage?.();
          if (!sourceOnly) ctx.goHome?.();
        },
      },
    ];
    return sourceOnly ? mobileSteps.slice(2) : mobileSteps;
  }

  const fullSteps = [
    {
      id: 'welcome',
      badge: '快速上手',
      title: '欢迎来到 Biro 影院',
      desc: '顶部导航可快速切换发现、分类、AI 短剧与片库；按快捷键 / 可随时全局搜片。接下来用 1 分钟带你完成视频源配置。',
      tips: [
        '所有界面与弹窗均支持深色 / 浅色主题自适应',
        '你可以随时点击「跳过」，之后在设置页右上角图标重新打开引导',
      ],
      selectors: ['#navPill', '#mobileTabBar'],
      prepare: async (ctx) => {
        if (ctx.getView?.() !== 'home') ctx.goHome?.();
      },
    },
    {
      id: 'profile-entry',
      badge: '视频源入口',
      title: '打开个人中心与片源管理',
      desc: '所有在线影视源、网盘直链、Emby / Jellyfin、WebDAV 和本地硬盘片库都在这里统一添加与管理。',
      tips: [
        isCompactViewport()
          ? '点击底部导航栏最右侧的「我的」进入片源中心'
          : '点击右上角头像图标即可进入片源与服务管理页',
      ],
      selectors: ['#openProfileBtn', '[data-mtab="profile"]'],
      prepare: async () => {},
    },
    {
      id: 'source-overview',
      badge: '视频源总览',
      title: '选择你要接入的视频源类型',
      desc: 'Biro 支持 4 种片源渠道并存，可按网络环境与个人片库自由组合：',
      tips: [
        '在线影视源：支持一键同步健康站，或导入 JSON 订阅 / MacCMS 接口',
        '网盘 4K 直链：接入 PanSou 与夸克 / 阿里等网盘临时转存',
        '媒体服务器与本地库：连接 Emby / Jellyfin、WebDAV / AList 或扫描本地 / NAS 目录',
        '扩展源与磁力：安装 Stremio 插件或启用桌面磁力流式播放',
      ],
      selectors: ['#profilePageShell .biro-list-group', '#profilePageShell'],
      prepare: async (ctx) => {
        await ctx.openProfile?.(null);
      },
    },
    {
      id: 'add-vod-source',
      badge: '在线影视源',
      title: '添加在线影视源（推荐）',
      desc: '点进「在线影视源」后，你可以用任意一种方式立刻扩充片源：',
      tips: [
        '最快方式：直接点击上方「一键同步」自动拉取健康高速站点',
        '订阅导入：在输入框粘贴 MoonTV / LibreTV / TVBox 的 JSON 订阅链接后点「导入」',
        '单个接口：展开下方「粘贴原始 JSON 或添加单个接口」，填名称和接口地址点「添加」',
      ],
      selectors: ['#hubVodSubUrl', '#hubSyncZyzBtn', '#hubSheetBody .hub-sheet-section'],
      prepare: async (ctx) => {
        await ctx.openProfile?.('vod');
      },
    },
    {
      id: 'add-local-server',
      badge: '本地与服务器',
      title: '添加本地片库 / NAS / Emby / WebDAV',
      desc: '如果你有自己的影视收藏或自建服务器，可在「媒体服务器与本地库」中直接挂载：',
      tips: [
        'Emby / Jellyfin：填写服务器地址与 API Key，点「测试」后再点「添加服务器」',
        '本地硬盘 / NAS：在下方填写文件夹路径（Windows 可点「浏览」），点击「扫描」入库',
        'WebDAV / AList：选择协议类型并填地址与账号密码，点击「挂载」即可刮削海报墙',
      ],
      selectors: ['#srcLocalPath', '#hubEmbyUrl', '#hubSheetBody .hub-card-fold', '#hubSheetBody'],
      prepare: async (ctx) => {
        await ctx.openProfile?.('servers');
        const fold = document.querySelector('#hubSheetBody .hub-card-fold');
        if (fold && !fold.open) fold.open = true;
      },
    },
    {
      id: 'ready-to-watch',
      badge: '准备就绪',
      title: '配置完成，随时开始观影',
      desc: '添加完视频源后，回到首页或点击搜索即可选片播放。播放页底部音量按钮已改为向上弹出调节，不再挤动其他功能键。',
      tips: [
        '播放器内支持鼠标滚轮或悬停喇叭图标向上拖动调音量',
        '如需再次查看本指南，随时可在个人中心顶部点击「使用引导」',
      ],
      selectors: ['#openSearchBtn', '[data-mtab="home"]', '#navPill'],
      prepare: async (ctx) => {
        ctx.closeSubpage?.();
        if (!sourceOnly) ctx.goHome?.();
      },
    },
  ];
  return sourceOnly ? fullSteps.slice(2) : fullSteps;
}

function ensureDom() {
  if (rootEl) return;
  rootEl = document.createElement('div');
  rootEl.id = 'biroOnboardingGuide';
  rootEl.className = 'biro-guide-root hidden';
  rootEl.setAttribute('role', 'dialog');
  rootEl.setAttribute('aria-modal', 'true');
  rootEl.setAttribute('aria-labelledby', 'biroGuideTitle');
  rootEl.innerHTML = `
    <div class="biro-guide-backdrop" id="biroGuideBackdrop"></div>
    <div class="biro-guide-spotlight" id="biroGuideSpotlight" aria-hidden="true"></div>
    <div class="biro-guide-card frosted-deep" id="biroGuideCard">
      <div class="biro-guide-top">
        <span class="biro-guide-badge"><i class="biro-guide-badge-dot"></i><span id="biroGuideBadge">快速上手</span></span>
      </div>
      <h3 class="biro-guide-title" id="biroGuideTitle"></h3>
      <p class="biro-guide-desc" id="biroGuideDesc"></p>
      <div class="biro-guide-tips" id="biroGuideTips"></div>
      <div class="biro-guide-dock-pointer hidden" id="biroGuideDockPointer"></div>
      <div class="biro-guide-footer">
        <div class="biro-guide-dots" id="biroGuideDots" aria-hidden="true"></div>
        <div class="biro-guide-actions">
          <button class="biro-guide-btn ghost" id="biroGuideSkip" type="button">跳过</button>
          <button class="biro-guide-btn" id="biroGuidePrev" type="button">上一步</button>
          <button class="biro-guide-btn primary" id="biroGuideNext" type="button">下一步</button>
        </div>
      </div>
    </div>
  `;
  document.body.appendChild(rootEl);
  spotlightEl = rootEl.querySelector('#biroGuideSpotlight');
  cardEl = rootEl.querySelector('#biroGuideCard');

  rootEl.querySelector('#biroGuideSkip')?.addEventListener('click', () => closeOnboardingGuide({ markDone: true }));
  rootEl.querySelector('#biroGuideBackdrop')?.addEventListener('click', () => closeOnboardingGuide({ markDone: true }));
  rootEl.querySelector('#biroGuidePrev')?.addEventListener('click', () => {
    if (currentIndex > 0) goToStep(currentIndex - 1);
  });
  rootEl.querySelector('#biroGuideNext')?.addEventListener('click', () => {
    if (currentIndex + 1 < activeSteps.length) goToStep(currentIndex + 1);
    else closeOnboardingGuide({ markDone: true });
  });

  if (!keydownBound) {
    keydownBound = true;
    window.addEventListener('keydown', (e) => {
      if (!guideOpen) return;
      const activeTag = document.activeElement?.tagName;
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        closeOnboardingGuide({ markDone: true });
      } else if (e.key === 'ArrowRight' || (e.key === 'Enter' && activeTag !== 'BUTTON')) {
        if (activeTag === 'INPUT' || activeTag === 'TEXTAREA') return;
        e.preventDefault();
        if (currentIndex + 1 < activeSteps.length) goToStep(currentIndex + 1);
        else closeOnboardingGuide({ markDone: true });
      } else if (e.key === 'ArrowLeft') {
        if (activeTag === 'INPUT' || activeTag === 'TEXTAREA') return;
        if (currentIndex > 0) {
          e.preventDefault();
          goToStep(currentIndex - 1);
        }
      }
    });
    window.addEventListener('resize', () => {
      if (guideOpen) positionStepCard();
    }, { passive: true });
    window.addEventListener('scroll', () => {
      if (guideOpen) positionStepCard();
    }, { passive: true, capture: true });
  }
}

function positionStepCard() {
  if (!guideOpen || !rootEl || !cardEl) return;
  const step = activeSteps[currentIndex];
  if (!step) return;
  const target = getVisibleTarget(step.selectors);
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const pad = 8;
  const cardRect = cardEl.getBoundingClientRect();
  const cw = Math.min(cardRect.width || 380, vw - 24);
  const ch = Math.min(cardRect.height || 260, vh - 32);

  if (target) {
    const r = target.getBoundingClientRect();
    const sx = Math.max(6, r.left - pad);
    const sy = Math.max(6, r.top - pad);
    const sw = Math.min(vw - 12 - sx, r.width + pad * 2);
    const sh = Math.min(vh - 12 - sy, r.height + pad * 2);
    rootEl.classList.add('has-target');
    spotlightEl.style.left = `${Math.round(sx)}px`;
    spotlightEl.style.top = `${Math.round(sy)}px`;
    spotlightEl.style.width = `${Math.round(Math.max(24, sw))}px`;
    spotlightEl.style.height = `${Math.round(Math.max(24, sh))}px`;

    // Prefer placing below target; if insufficient room, place above; then side; else clamped
    const gap = 14;
    let top;
    let left = sx + sw / 2 - cw / 2;
    if (sy + sh + gap + ch <= vh - 14) {
      top = sy + sh + gap;
    } else if (sy - gap - ch >= 14) {
      top = sy - gap - ch;
    } else if (sx + sw + gap + cw <= vw - 14) {
      left = sx + sw + gap;
      top = Math.max(14, Math.min(vh - ch - 14, sy + sh / 2 - ch / 2));
    } else if (sx - gap - cw >= 14) {
      left = sx - gap - cw;
      top = Math.max(14, Math.min(vh - ch - 14, sy + sh / 2 - ch / 2));
    } else {
      top = Math.max(14, vh - ch - 14);
    }
    left = Math.max(12, Math.min(vw - cw - 12, left));
    cardEl.style.left = `${Math.round(left)}px`;
    cardEl.style.top = `${Math.round(top)}px`;
    cardEl.style.transform = 'none';
  } else {
    rootEl.classList.remove('has-target');
    cardEl.style.left = `${Math.round(Math.max(12, (vw - cw) / 2))}px`;
    if (step.anchorBottom) {
      const bottomGap = step.dockHint ? 108 : 24;
      cardEl.style.top = `${Math.round(Math.max(16, vh - ch - bottomGap))}px`;
    } else {
      cardEl.style.top = `${Math.round(Math.max(16, (vh - ch) / 2))}px`;
    }
    cardEl.style.transform = 'none';
  }
}

async function goToStep(index) {
  if (!activeSteps.length) return;
  const seq = ++stepSeq;
  currentIndex = Math.max(0, Math.min(activeSteps.length - 1, index));
  const step = activeSteps[currentIndex];
  ensureDom();

  if (typeof step.prepare === 'function' && guideCtx) {
    try {
      await step.prepare(guideCtx);
    } catch {
      // keep guide resilient even if target view cannot switch
    }
  }
  if (seq !== stepSeq) return;

  const prevHighlightDock = document.body.classList.contains('onboarding-highlight-dock');
  const nextHighlightDock = Boolean(step.highlightDock);
  document.body.classList.toggle('onboarding-highlight-dock', nextHighlightDock);
  if (prevHighlightDock !== nextHighlightDock) {
    guideCtx?.onToggle?.(true);
  }

  // Wait two frames for DOM render after view switch
  await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  if (seq !== stepSeq) return;

  const target = getVisibleTarget(step.selectors);
  if (target) {
    let fixedOrSticky = false;
    for (let cur = target; cur && cur !== document.body; cur = cur.parentElement) {
      const pos = getComputedStyle(cur).position;
      if (pos === 'fixed' || pos === 'sticky') {
        fixedOrSticky = true;
        break;
      }
    }
    if (!fixedOrSticky) {
      const r = target.getBoundingClientRect();
      if (r.top < 72 || r.bottom > window.innerHeight - 90) {
        target.scrollIntoView({ behavior: 'instant', block: 'center' });
      }
    }
  }

  rootEl.querySelector('#biroGuideBadge').textContent = `${step.badge} · ${currentIndex + 1}/${activeSteps.length}`;
  rootEl.querySelector('#biroGuideTitle').textContent = step.title;
  rootEl.querySelector('#biroGuideDesc').textContent = step.desc;

  const tipsEl = rootEl.querySelector('#biroGuideTips');
  const tips = Array.isArray(step.tips) ? step.tips : [];
  tipsEl.innerHTML = tips
    .map(
      (t, i) =>
        `<div class="biro-guide-tip-item"><span class="biro-guide-tip-num">${i + 1}</span><span>${String(t)
          .replace(/&/g, '&amp;')
          .replace(/</g, '&lt;')
          .replace(/>/g, '&gt;')}</span></div>`
    )
    .join('');
  tipsEl.classList.toggle('hidden', tips.length === 0);

  const dockPtrEl = rootEl.querySelector('#biroGuideDockPointer');
  if (dockPtrEl) {
    dockPtrEl.textContent = step.dockHint || '';
    dockPtrEl.classList.toggle('hidden', !step.dockHint);
  }

  const dotsEl = rootEl.querySelector('#biroGuideDots');
  dotsEl.innerHTML = activeSteps
    .map((_, i) => `<span class="biro-guide-dot ${i === currentIndex ? 'is-active' : ''}"></span>`)
    .join('');

  const prevBtn = rootEl.querySelector('#biroGuidePrev');
  const nextBtn = rootEl.querySelector('#biroGuideNext');
  if (prevBtn) prevBtn.classList.toggle('hidden', currentIndex === 0);
  if (nextBtn) nextBtn.textContent = currentIndex + 1 >= activeSteps.length ? '完成体验' : '下一步';

  rootEl.classList.remove('hidden');
  guideOpen = true;
  positionStepCard();
  clearTimeout(repositionTimer);
  repositionTimer = setTimeout(positionStepCard, 180);
}

export function isOnboardingGuideOpen() {
  return guideOpen;
}

export async function openOnboardingGuide({ sourceOnly = false, startStep = 0 } = {}) {
  if (!guideCtx) return false;
  activeSteps = buildSteps({ sourceOnly });
  ensureDom();
  guideOpen = true;
  const initialIdx = Math.max(0, Math.min(activeSteps.length - 1, startStep));
  document.body.classList.toggle('onboarding-highlight-dock', Boolean(activeSteps[initialIdx]?.highlightDock));
  document.body.classList.add('onboarding-open');
  guideCtx?.onToggle?.(true);
  await goToStep(startStep);
  return true;
}

function persistOnboardingSeen() {
  try {
    localStorage.setItem(STORAGE_KEY, 'done');
  } catch {
    // ignore storage restrictions
  }
  try {
    guideCtx?.markSeen?.();
  } catch {
    // ignore persistence errors
  }
}

export function closeOnboardingGuide({ markDone = true } = {}) {
  stepSeq++;
  guideOpen = false;
  clearTimeout(repositionTimer);
  document.body.classList.remove('onboarding-open', 'onboarding-highlight-dock');
  if (rootEl) {
    rootEl.classList.add('hidden');
    rootEl.classList.remove('has-target');
  }
  guideCtx?.onToggle?.(false);
  if (markDone) {
    persistOnboardingSeen();
  }
}

export function initOnboardingGuide(ctx) {
  guideCtx = ctx;
  window.__biroOpenGuide = (opts) => openOnboardingGuide(opts || {});
}

export function maybeAutoStartOnboardingGuide() {
  if (!guideCtx || guideOpen) return;
  if (window.location.search.includes('mode=player')) return;
  if (navigator.webdriver) return;
  if (guideCtx.isPlayerOpen?.()) return;
  // Strictly first-ever run only: check persisted SQLite backend state, existing user data
  // (so updates for existing users never re-trigger), and localStorage.
  if (guideCtx.isAlreadySeen?.()) {
    persistOnboardingSeen();
    return;
  }
  let done = false;
  try {
    done = localStorage.getItem(STORAGE_KEY) === 'done';
  } catch {
    done = true;
  }
  if (done) {
    persistOnboardingSeen();
    return;
  }
  setTimeout(() => {
    if (!guideOpen && !guideCtx?.isPlayerOpen?.() && !guideCtx?.isAlreadySeen?.()) {
      // Mark seen immediately when first-run guide opens so restarts/updates never repeat it.
      persistOnboardingSeen();
      openOnboardingGuide({ sourceOnly: false, startStep: 0 }).catch(() => {});
    }
  }, 850);
}
