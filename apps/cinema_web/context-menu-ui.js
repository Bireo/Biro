// App-Wide Native Right-Click Block + Custom Apple Input Context Menu extracted from app.js.

export function bindCustomContextMenu({ $, $$, showToast, expandSearchIsland }) {
  const menu = $('#cinemaContextMenu');
  let activeCtxInput = null;

  const isEditableInputTarget = (el) => {
    if (!el || el.disabled || el.readOnly) return false;
    if (el.isContentEditable) return true;
    if (el.tagName === 'TEXTAREA') return true;
    if (el.tagName === 'INPUT') {
      const t = (el.type || 'text').toLowerCase();
      return ['text', 'search', 'url', 'email', 'password', 'tel', 'number'].includes(t);
    }
    return false;
  };

  const closeCustomContextMenu = () => {
    if (!menu) return;
    menu.classList.remove('is-open');
    activeCtxInput = null;
  };

  const openCustomContextMenu = (inputEl, clientX, clientY) => {
    if (!menu || !inputEl) return;
    activeCtxInput = inputEl;

    const isPwd = inputEl.tagName === 'INPUT' && (inputEl.type || '').toLowerCase() === 'password';
    const start = typeof inputEl.selectionStart === 'number' ? inputEl.selectionStart : 0;
    const end = typeof inputEl.selectionEnd === 'number' ? inputEl.selectionEnd : 0;
    const hasSelection = !isPwd && end > start;
    const hasValue = String(inputEl.value ?? '').length > 0;
    const isSearchInput = inputEl.id === 'searchInput';

    const setDisabled = (action, disabled) => {
      const btn = menu.querySelector(`[data-ctx-action="${action}"]`);
      if (btn) btn.disabled = Boolean(disabled);
    };
    setDisabled('cut', !hasSelection);
    setDisabled('copy', !hasSelection);
    setDisabled('paste', false);
    setDisabled('select-all', !hasValue);
    setDisabled('clear', !hasValue);

    $$('.ctx-search-only', menu).forEach((el) => {
      el.classList.toggle('hidden', !isSearchInput || !hasValue);
    });

    menu.style.left = '0px';
    menu.style.top = '0px';
    menu.classList.add('is-open');
    const rect = menu.getBoundingClientRect();
    const pad = 10;
    const x = Math.max(pad, Math.min(window.innerWidth - rect.width - pad, clientX));
    const y = Math.max(pad, Math.min(window.innerHeight - rect.height - pad, clientY));
    menu.style.left = `${Math.round(x)}px`;
    menu.style.top = `${Math.round(y)}px`;
  };

  const dispatchInputChange = (el) => {
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
  };

  const runCustomContextAction = async (action) => {
    const el = activeCtxInput;
    closeCustomContextMenu();
    if (!el) return;
    el.focus();

    const val = String(el.value ?? '');
    const start = typeof el.selectionStart === 'number' ? el.selectionStart : val.length;
    const end = typeof el.selectionEnd === 'number' ? el.selectionEnd : val.length;
    const selected = val.slice(start, end);

    if (action === 'copy') {
      if (!selected) return;
      try {
        await navigator.clipboard.writeText(selected);
      } catch {
        document.execCommand?.('copy');
      }
      showToast('已复制到剪贴板', 1200);
      return;
    }

    if (action === 'cut') {
      if (!selected) return;
      try {
        await navigator.clipboard.writeText(selected);
      } catch {
        document.execCommand?.('copy');
      }
      if (typeof el.setRangeText === 'function') {
        el.setRangeText('', start, end, 'end');
      } else {
        el.value = val.slice(0, start) + val.slice(end);
      }
      dispatchInputChange(el);
      showToast('已剪切', 1100);
      return;
    }

    if (action === 'paste') {
      let text = '';
      try {
        text = await navigator.clipboard.readText();
      } catch {
        const ok = document.execCommand?.('paste');
        if (!ok) showToast('浏览器限制读取剪贴板，请直接按 Ctrl+V 粘贴', 1800);
        return;
      }
      if (typeof text === 'string') {
        if (typeof el.setRangeText === 'function') {
          el.setRangeText(text, start, end, 'end');
        } else {
          el.value = val.slice(0, start) + text + val.slice(end);
        }
        dispatchInputChange(el);
      }
      return;
    }

    if (action === 'select-all') {
      el.select?.();
      return;
    }

    if (action === 'clear') {
      el.value = '';
      dispatchInputChange(el);
      return;
    }

    if (action === 'search-now') {
      const q = String(el.value ?? '').trim();
      if (q) expandSearchIsland(q, true);
    }
  };

  document.addEventListener(
    'contextmenu',
    (e) => {
      e.preventDefault();
      e.stopPropagation();

      const editable = e.target?.closest?.('input, textarea, [contenteditable="true"]');
      if (editable && isEditableInputTarget(editable)) {
        editable.focus();
        openCustomContextMenu(editable, e.clientX, e.clientY);
      } else {
        closeCustomContextMenu();
      }
    },
    true,
  );

  menu?.addEventListener('mousedown', (e) => {
    e.preventDefault();
    e.stopPropagation();
  });

  menu?.addEventListener('click', (e) => {
    e.stopPropagation();
    const btn = e.target.closest('[data-ctx-action]');
    if (!btn || btn.disabled) return;
    runCustomContextAction(btn.dataset.ctxAction);
  });

  document.addEventListener(
    'pointerdown',
    (e) => {
      if (menu?.classList.contains('is-open') && !e.target.closest('#cinemaContextMenu')) {
        closeCustomContextMenu();
      }
    },
    true,
  );
  window.addEventListener('blur', closeCustomContextMenu);
  window.addEventListener('resize', closeCustomContextMenu, { passive: true });
  window.addEventListener('scroll', closeCustomContextMenu, { passive: true, capture: true });
  document.addEventListener(
    'keydown',
    (e) => {
      if (e.key === 'Escape' && menu?.classList.contains('is-open')) {
        e.preventDefault();
        e.stopPropagation();
        closeCustomContextMenu();
      }
    },
    true,
  );
}
