// Injected at document start into every frame's page world. It gives the host
// what CDP gives the Electron browser: console capture (Runtime.consoleAPICalled
// / exceptionThrown), an accessibility snapshot with stable element refs
// (Accessibility.getFullAXTree + DOM.resolveNode) and element geometry for
// native input (Input.dispatchMouseEvent).
(() => {
  if (window.__cb) return;
  const post = (m) => {
    try { window.webkit.messageHandlers.cb.postMessage(JSON.stringify(m)); } catch (_) {}
  };
  const fmt = (args) => args.map((x) => {
    if (typeof x === 'string') return x;
    if (x instanceof Error) return x.stack || String(x);
    try { return JSON.stringify(x); } catch (_) { return String(x); }
  }).join(' ');

  for (const level of ['log', 'info', 'warn', 'error', 'debug']) {
    const orig = console[level];
    console[level] = function (...args) {
      post({ kind: 'console', level, text: fmt(args), ts: Date.now() });
      return orig.apply(this, args);
    };
  }
  addEventListener('error', (e) => post({
    kind: 'console', level: 'exception', ts: Date.now(),
    text: e.message || 'Error', url: e.filename || undefined, line: e.lineno || undefined,
  }));
  addEventListener('unhandledrejection', (e) => post({
    kind: 'console', level: 'exception', ts: Date.now(), text: 'Unhandled rejection: ' + fmt([e.reason]),
  }));

  // Resource Timing sees what the load delegate does not: responses served
  // straight from the HTTP cache. The host merges both by URL.
  try {
    const send = (e) => post({
      kind: 'resource',
      url: e.name,
      initiator: e.initiatorType || (e.entryType === 'navigation' ? 'navigation' : 'other'),
      transferSize: e.transferSize ?? null,
      status: e.responseStatus || null,
    });
    new PerformanceObserver((list) => list.getEntries().forEach(send))
      .observe({ entryTypes: ['resource', 'navigation'] });
  } catch (_) {}

  // Capture request & response bodies for Fetch/XHR so the Network inspector's
  // Payload / Preview / Response tabs show real bodies (capped at 160 KB).
  try {
    const MAX_BODY = 160 * 1024;
    const trimBody = (s) => (typeof s === 'string' ? (s.length > MAX_BODY ? s.slice(0, MAX_BODY) + '\n…(truncated)' : s) : null);
    const bodyToStr = (b) => {
      if (b == null) return null;
      if (typeof b === 'string') return trimBody(b);
      if (b instanceof URLSearchParams) return trimBody(b.toString());
      if (b instanceof FormData) {
        const parts = [];
        b.forEach((v, k) => parts.push(`${k}=${typeof v === 'string' ? v : `[File: ${v.name || 'blob'}]`}`));
        return trimBody(parts.join('&'));
      }
      return null;
    };
    const resolveUrl = (u) => { try { return new URL(String(u), location.href).href; } catch (_) { return String(u); } };
    const isTextMime = (ct) => !ct || /json|text|xml|javascript|html|css|form-urlencoded|graphql/i.test(ct);

    if (typeof window.fetch === 'function') {
      const origFetch = window.fetch.bind(window);
      window.fetch = function (input, init) {
        let url = '';
        let method = 'GET';
        let reqBody = null;
        try {
          url = resolveUrl(typeof input === 'string' || input instanceof URL ? input : input?.url || '');
          method = String((init && init.method) || (input && input.method) || 'GET').toUpperCase();
          reqBody = bodyToStr(init && init.body);
          if (reqBody) post({ kind: 'net_body', url, method, requestBody: reqBody });
        } catch (_) {}
        return origFetch(input, init).then((res) => {
          try {
            const ct = res.headers && res.headers.get('content-type');
            if (isTextMime(ct)) {
              res.clone().text().then((txt) => {
                post({ kind: 'net_body', url: res.url || url, method, requestBody: reqBody, responseBody: trimBody(txt) });
              }).catch(() => {});
            }
          } catch (_) {}
          return res;
        });
      };
    }

    if (typeof XMLHttpRequest === 'function') {
      const origOpen = XMLHttpRequest.prototype.open;
      const origSend = XMLHttpRequest.prototype.send;
      XMLHttpRequest.prototype.open = function (method, url) {
        this.__cb_m = String(method || 'GET').toUpperCase();
        this.__cb_u = resolveUrl(url);
        return origOpen.apply(this, arguments);
      };
      XMLHttpRequest.prototype.send = function (body) {
        const method = this.__cb_m || 'GET';
        const url = this.__cb_u || '';
        const reqBody = bodyToStr(body);
        if (reqBody) post({ kind: 'net_body', url, method, requestBody: reqBody });
        this.addEventListener('loadend', () => {
          try {
            const ct = this.getResponseHeader && this.getResponseHeader('content-type');
            if ((this.responseType === '' || this.responseType === 'text') && isTextMime(ct)) {
              post({ kind: 'net_body', url: this.responseURL || url, method, requestBody: reqBody, responseBody: trimBody(this.responseText) });
            }
          } catch (_) {}
        });
        return origSend.apply(this, arguments);
      };
    }
  } catch (_) {}

  // ── Refs ──────────────────────────────────────────────────────────────
  let seq = 0;
  const refs = new Map();
  const ids = new WeakMap();
  const refOf = (el) => {
    let r = ids.get(el);
    if (!r) { r = 'e' + (++seq); ids.set(el, r); refs.set(r, new WeakRef(el)); }
    return r;
  };
  const byRef = (r) => {
    const el = refs.get(r)?.deref();
    if (!el || !el.isConnected) throw new Error(`unknown ref "${r}" — call browser_snapshot first to refresh refs`);
    return el;
  };

  // ── Roles and names (ARIA in HTML / accname, the parts that matter) ─────
  const INPUT_ROLES = {
    checkbox: 'checkbox', radio: 'radio', range: 'slider', search: 'searchbox',
    button: 'button', submit: 'button', reset: 'button', image: 'button', number: 'spinbutton',
  };
  const TAG_ROLES = {
    BUTTON: 'button', TEXTAREA: 'textbox', NAV: 'navigation', MAIN: 'main', ASIDE: 'complementary',
    FORM: 'form', TABLE: 'table', THEAD: 'rowgroup', TBODY: 'rowgroup', TR: 'row', TD: 'cell',
    TH: 'columnheader', UL: 'list', OL: 'list', LI: 'listitem', P: 'paragraph', DIALOG: 'dialog',
    OPTION: 'option', ARTICLE: 'article', HR: 'separator', SUMMARY: 'button', IFRAME: 'iframe',
    H1: 'heading', H2: 'heading', H3: 'heading', H4: 'heading', H5: 'heading', H6: 'heading',
  };
  const NAME_FROM_CONTENT = new Set([
    'button', 'link', 'heading', 'cell', 'columnheader', 'option', 'tab', 'menuitem',
    'checkbox', 'radio', 'treeitem', 'switch', 'tooltip',
  ]);
  const roleOf = (el) => {
    const explicit = el.getAttribute('role');
    if (explicit) return explicit.split(/\s+/)[0];
    const tag = el.tagName;
    if (tag === 'A' && el.hasAttribute('href')) return 'link';
    if (tag === 'INPUT') return INPUT_ROLES[(el.type || 'text').toLowerCase()] || (el.type === 'hidden' ? null : 'textbox');
    if (tag === 'SELECT') return el.multiple || el.size > 1 ? 'listbox' : 'combobox';
    if (tag === 'IMG') return el.getAttribute('alt') === '' ? null : 'img';
    if (tag === 'SECTION') return el.hasAttribute('aria-label') || el.hasAttribute('aria-labelledby') ? 'region' : null;
    if (tag === 'HEADER') return el.closest('article,aside,main,nav,section') ? null : 'banner';
    if (tag === 'FOOTER') return el.closest('article,aside,main,nav,section') ? null : 'contentinfo';
    return TAG_ROLES[tag] || null;
  };
  const norm = (s) => (s || '').replace(/\s+/g, ' ').trim();
  const clip = (s, n = 200) => (s.length > n ? s.slice(0, n - 1) + '…' : s);
  const textOf = (el) => norm(el.innerText ?? el.textContent);
  const nameOf = (el, role) => {
    const lb = el.getAttribute('aria-labelledby');
    if (lb) {
      const t = lb.split(/\s+/).map((id) => document.getElementById(id)).filter(Boolean).map(textOf).join(' ');
      if (t) return t;
    }
    const al = norm(el.getAttribute('aria-label'));
    if (al) return al;
    if (['INPUT', 'TEXTAREA', 'SELECT'].includes(el.tagName)) {
      const label = (el.id && document.querySelector(`label[for="${CSS.escape(el.id)}"]`)) || el.closest('label');
      if (label) return textOf(label);
      if (el.type === 'submit' || el.type === 'button' || el.type === 'reset') return norm(el.value);
      return norm(el.getAttribute('placeholder')) || norm(el.getAttribute('title'));
    }
    if (el.tagName === 'IMG') return norm(el.getAttribute('alt')) || norm(el.getAttribute('title'));
    if (NAME_FROM_CONTENT.has(role)) return textOf(el) || norm(el.getAttribute('title'));
    return norm(el.getAttribute('title'));
  };
  const hidden = (el) => {
    if (el.hidden || el.getAttribute('aria-hidden') === 'true') return true;
    if (el.checkVisibility) return !el.checkVisibility({ visibilityProperty: true });
    const cs = getComputedStyle(el);
    return cs.display === 'none' || cs.visibility === 'hidden';
  };
  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'HEAD', 'META', 'LINK']);

  const snapshot = () => {
    const lines = [];
    const q = (s) => JSON.stringify(clip(s));
    const walk = (node, depth) => {
      for (const child of node.childNodes) {
        if (child.nodeType === Node.TEXT_NODE) {
          const t = norm(child.textContent);
          if (t) lines.push(`${'  '.repeat(depth)}- text: ${q(t)}`);
          continue;
        }
        if (child.nodeType !== Node.ELEMENT_NODE || SKIP.has(child.tagName) || hidden(child)) continue;
        const role = roleOf(child);
        if (!role || role === 'none' || role === 'presentation' || role === 'generic') {
          walk(child.shadowRoot || child, depth);
          continue;
        }
        const name = nameOf(child, role);
        let line = `${'  '.repeat(depth)}- ${role}${name ? ' ' + q(name) : ''}`;
        if (role === 'heading') line += ` [level=${child.getAttribute('aria-level') || child.tagName.slice(1)}]`;
        if (child.checked || child.getAttribute('aria-checked') === 'true') line += ' [checked]';
        if (child.disabled || child.getAttribute('aria-disabled') === 'true') line += ' [disabled]';
        if (child.getAttribute('aria-expanded')) line += ` [expanded=${child.getAttribute('aria-expanded')}]`;
        if (child.selected || child.getAttribute('aria-selected') === 'true') line += ' [selected]';
        if (document.activeElement === child) line += ' [active]';
        line += ` [ref=${refOf(child)}]`;
        if (role === 'textbox' || role === 'searchbox' || role === 'combobox' || role === 'spinbutton') {
          if (child.value) line += `: ${q(child.value)}`;
          lines.push(line);
          continue;
        }
        if (role === 'link' && child.getAttribute('href')) line += ` [url=${q(child.href)}]`;
        lines.push(line);
        // Name-from-content roles already carry their text.
        if (!NAME_FROM_CONTENT.has(role) || child.querySelector('a,button,input,select,textarea')) {
          walk(child.shadowRoot || child, depth + 1);
        }
      }
    };
    walk(document.body || document.documentElement, 0);
    return `- document ${JSON.stringify(document.title)} [url=${JSON.stringify(location.href)}]\n` + lines.join('\n');
  };

  /** Scrolls the element into view and returns its centre in viewport CSS px. */
  const point = (r) => {
    const el = byRef(r);
    el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
    const b = el.getBoundingClientRect();
    if (!b.width || !b.height) throw new Error(`ref ${r} has no box`);
    return { x: b.left + b.width / 2, y: b.top + b.height / 2 };
  };

  /** `browser_select_option`, as `cdp.ts` does it. */
  const selectOption = (r, values) => {
    const el = byRef(r);
    if (el.tagName !== 'SELECT') throw new Error(`ref ${r} is not a <select>`);
    let changed = false;
    for (const opt of el.options) {
      const hit = values.some((v) => v === opt.value || v === opt.label || v === opt.text);
      if (hit && !opt.selected) { opt.selected = true; changed = true; }
      if (hit && !el.multiple) break;
    }
    if (changed) { el.dispatchEvent(new Event('input', { bubbles: true })); el.dispatchEvent(new Event('change', { bubbles: true })); }
    return changed;
  };

  window.__cb = { snapshot, point, el: byRef, selectOption };
})();
