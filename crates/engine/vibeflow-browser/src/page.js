(globalThis.__vibeflow ??= (() => {
  const refs = new Map(), names = new WeakMap();
  let last = 0;
  const NO = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'HEAD', 'META', 'LINK']);
  const ROLES = { A: 'link', BUTTON: 'button', SELECT: 'combobox', TEXTAREA: 'textbox', IMG: 'img', NAV: 'navigation', MAIN: 'main', HEADER: 'banner', FOOTER: 'contentinfo', ASIDE: 'complementary', FORM: 'form', UL: 'list', OL: 'list', LI: 'listitem', TABLE: 'table', TR: 'row', TD: 'cell', TH: 'columnheader', DIALOG: 'dialog', H1: 'heading', H2: 'heading', H3: 'heading', H4: 'heading', H5: 'heading', H6: 'heading', P: 'paragraph', IFRAME: 'iframe', SUMMARY: 'button', OPTION: 'option', PROGRESS: 'progressbar', VIDEO: 'video', AUDIO: 'audio', CANVAS: 'canvas', LABEL: 'label' };
  const INPUTS = { checkbox: 'checkbox', radio: 'radio', button: 'button', submit: 'button', reset: 'button', image: 'button', range: 'slider', number: 'spinbutton', search: 'searchbox', file: 'button' };
  const clean = (s, n = 200) => { s = (s ?? '').replace(/\s+/g, ' ').trim(); return s.length > n ? s.slice(0, n) + '…' : s; };
  const visible = e => {
    if (e.closest('[aria-hidden="true"]') && !e.matches('input,button,a,select,textarea')) return false;
    const s = e.ownerDocument.defaultView.getComputedStyle(e);
    return s.display !== 'none' && s.visibility !== 'hidden';
  };
  const role = e => {
    const r = e.getAttribute('role');
    if (r && r !== 'presentation' && r !== 'none') return r;
    if (e.tagName === 'INPUT') return INPUTS[e.type] ?? 'textbox';
    if (e.tagName === 'A' && !e.hasAttribute('href')) return '';
    if (e.isContentEditable && !e.parentElement?.isContentEditable) return 'textbox';
    return ROLES[e.tagName] ?? '';
  };
  const label = e => {
    const by = e.getAttribute('aria-labelledby');
    if (by) { const t = by.split(/\s+/).map(i => e.ownerDocument.getElementById(i)?.textContent).join(' '); if (t.trim()) return clean(t); }
    const own = e.getAttribute('aria-label'); if (own) return clean(own);
    if (e.labels?.length) return clean([...e.labels].map(l => l.innerText).join(' '));
    if (e.tagName === 'IMG') return clean(e.alt);
    if (e.tagName === 'INPUT' && ['submit', 'button', 'reset'].includes(e.type)) return clean(e.value || e.type);
    return clean(e.getAttribute('placeholder') || e.getAttribute('title') || '');
  };
  const NAMED = new Set(['link', 'button', 'heading', 'tab', 'menuitem', 'option', 'cell', 'columnheader', 'checkbox', 'radio', 'switch', 'treeitem', 'label', 'paragraph']);
  const ref = e => { let r = names.get(e); if (!r) { r = 'e' + ++last; names.set(e, r); refs.set(r, new WeakRef(e)); } return r; };
  const acts = (e, r) => ['link', 'button', 'textbox', 'searchbox', 'combobox', 'checkbox', 'radio', 'switch', 'slider', 'spinbutton', 'tab', 'menuitem', 'option', 'treeitem', 'img', 'iframe'].includes(r)
    || e.hasAttribute('onclick') || e.hasAttribute('tabindex') || e.ownerDocument.defaultView.getComputedStyle(e).cursor === 'pointer';
  const find = what => {
    const id = String(what).trim().replace(/^\[?ref=/, '').replace(/\]$/, '');
    if (/^e\d+$/.test(id)) {
      const e = refs.get(id)?.deref();
      if (!e?.isConnected) throw `The element ${id} is no longer in the page: take a new snapshot`;
      return e;
    }
    let e = null;
    try { e = document.querySelector(id); } catch { throw `"${id}" is neither a reference of the snapshot nor a CSS selector`; }
    if (!e) throw `No element matches ${id}`;
    return e;
  };
  // Position in the window, through the frames of the same site.
  const box = e => {
    const r = e.getBoundingClientRect(); let { left, top } = r;
    for (let w = e.ownerDocument.defaultView; w !== window && w.frameElement; w = w.parent) { const f = w.frameElement.getBoundingClientRect(); left += f.left + w.frameElement.clientLeft; top += f.top + w.frameElement.clientTop; }
    return { left, top, width: r.width, height: r.height };
  };
  const safe = f => (...a) => { try { return f(...a); } catch (e) { return { error: typeof e === 'string' ? e : String(e?.message ?? e) }; } };
  const all = {
    snapshot() {
      const out = []; let size = 0, full = false;
      const add = (d, t) => { if (full) return; size += t.length; if (size > 60000 || out.length > 3000) { full = true; out.push('- (the rest of the page is not shown)'); return; } out.push('  '.repeat(Math.min(d, 20)) + '- ' + t); };
      const walk = (e, d) => {
        if (full || NO.has(e.tagName) || !visible(e)) return;
        const r = role(e), can = acts(e, r);
        let name = label(e), inner = false;
        if (!name && NAMED.has(r) && !e.querySelector('a[href],button,input,select,textarea,[role=button]')) { name = clean(e.innerText ?? e.textContent); inner = !!name; }
        let next = d;
        if (r || can) {
          let t = (r || 'generic') + (name ? ' ' + JSON.stringify(name) : '');
          if (r === 'heading') t += ` [level=${e.getAttribute('aria-level') ?? e.tagName[1] ?? 2}]`;
          if (e.checked || e.getAttribute('aria-checked') === 'true') t += ' [checked]';
          if (e.disabled || e.getAttribute('aria-disabled') === 'true') t += ' [disabled]';
          if (e.getAttribute('aria-expanded')) t += e.getAttribute('aria-expanded') === 'true' ? ' [expanded]' : ' [collapsed]';
          if (e.getAttribute('aria-selected') === 'true') t += ' [selected]';
          if (e.ownerDocument.activeElement === e) t += ' [active]';
          if (can) t += ` [ref=${ref(e)}]`;
          if (e.tagName === 'A') t += ' → ' + clean(e.getAttribute('href'), 150);
          if (e.tagName === 'SELECT') t += ': ' + JSON.stringify([...e.options].slice(0, 40).map(o => (o.selected ? '*' : '') + clean(o.text, 60)));
          else if (r === 'textbox' || r === 'searchbox' || r === 'spinbutton' || r === 'slider') { const v = e.type === 'password' ? (e.value ? '(hidden)' : '') : e.value ?? (inner ? '' : e.innerText); if (v) t += ': ' + JSON.stringify(clean(v)); }
          add(d, t); next = d + 1;
        }
        if (inner || ['SELECT', 'TEXTAREA', 'svg', 'SVG'].includes(e.tagName)) return;
        if (e.tagName === 'IFRAME') { try { if (e.contentDocument?.body) walk(e.contentDocument.body, next); } catch { } return; }
        for (const n of (e.shadowRoot ?? e).childNodes) {
          if (n.nodeType === 1) walk(n, next);
          else if (n.nodeType === 3) { const t = clean(n.data, 1000); if (t && t !== name) add(next, 'text: ' + t); }
        }
      };
      if (document.body) walk(document.body, 0);
      return { url: location.href, title: document.title, tree: out.join('\n') || '- (empty page)' };
    },
    box(w) { const e = find(w), b = box(e); if (!b.width || !b.height) throw 'This element has no size'; return { ...b, left: b.left + scrollX, top: b.top + scrollY }; },
    point(w) {
      const e = find(w);
      e.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
      const b = box(e);
      if (!b.width || !b.height) throw 'This element is not visible';
      if (e.disabled) throw 'This element is disabled';
      const x = b.left + b.width / 2, y = b.top + b.height / 2;
      if (e.ownerDocument === document && !e.getRootNode().host) {
        const top = document.elementFromPoint(x, y);
        if (top && !e.contains(top) && !top.contains(e) && !(e.labels && [...e.labels].some(l => l.contains(top)))) throw `Another element covers it: ${top.tagName.toLowerCase()} "${clean(top.innerText, 60)}"`;
      }
      return { x, y };
    },
    focus(w) { const e = find(w); e.scrollIntoView({ block: 'center', behavior: 'instant' }); e.focus(); return {}; },
    fill(w, v) {
      const e = find(w);
      if (e.disabled || e.readOnly) throw 'This field cannot be changed';
      if (e.type === 'checkbox' || e.type === 'radio' || ['checkbox', 'switch'].includes(e.getAttribute('role'))) { const on = e.checked ?? e.getAttribute('aria-checked') === 'true'; return { click: on !== (v === 'true') }; }
      if (e.tagName === 'SELECT') return all.select(w, [v]);
      if (e.type === 'file') throw 'A file cannot be chosen from here';
      e.scrollIntoView({ block: 'center', behavior: 'instant' }); e.focus();
      if (['date', 'time', 'datetime-local', 'month', 'week', 'color', 'range'].includes(e.type)) {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(e, v);
        if (e.value !== v) throw `This field of type ${e.type} refuses the value ${v}`;
        e.dispatchEvent(new Event('input', { bubbles: true })); e.dispatchEvent(new Event('change', { bubbles: true })); return {};
      }
      if (e.select) e.select();
      else if (e.isContentEditable) getSelection().selectAllChildren(e);
      else throw 'This element is not a field';
      return { type: true };
    },
    select(w, vs) {
      const e = find(w);
      if (e.tagName !== 'SELECT') throw 'This element is not a list of choices';
      const found = vs.map(v => [...e.options].find(o => o.value === v || clean(o.text) === clean(v)) ?? (() => { throw `No choice "${v}". Choices: ${[...e.options].slice(0, 40).map(o => clean(o.text, 60)).join(', ')}`; })());
      for (const o of e.options) o.selected = found.includes(o);
      e.dispatchEvent(new Event('input', { bubbles: true })); e.dispatchEvent(new Event('change', { bubbles: true }));
      return {};
    },
    mark(w) { find(w).setAttribute('data-vibeflow-mark', ''); return {}; },
    has(t) { return { found: !!document.body?.innerText.includes(t) }; },
    selection() { const a = document.activeElement; return { text: (a && a.selectionStart != null && a.type !== 'password' ? a.value.slice(a.selectionStart, a.selectionEnd) : '') || String(getSelection()) }; },
    vitals() {
      const n = performance.getEntriesByType('navigation')[0] ?? {}, last = t => { const o = new PerformanceObserver(() => { }); try { o.observe({ type: t, buffered: true }); } catch { return []; } const r = o.takeRecords(); o.disconnect(); return r; };
      const ms = v => v == null ? null : Math.round(v), lcp = last('largest-contentful-paint').at(-1);
      return {
        url: location.href, timeToFirstByteMs: ms(n.responseStart), domContentLoadedMs: ms(n.domContentLoadedEventEnd), loadMs: ms(n.loadEventEnd),
        firstContentfulPaintMs: ms(performance.getEntriesByName('first-contentful-paint')[0]?.startTime), largestContentfulPaintMs: ms(lcp?.startTime),
        largestContentfulPaintElement: lcp?.element ? lcp.element.tagName.toLowerCase() + ' ' + clean(lcp.element.innerText || lcp.url, 80) : null,
        cumulativeLayoutShift: +last('layout-shift').filter(s => !s.hadRecentInput).reduce((a, s) => a + s.value, 0).toFixed(4),
        longTasks: last('longtask').length, transferredBytes: performance.getEntriesByType('resource').reduce((a, r) => a + r.transferSize, n.transferSize ?? 0),
        slowestResources: performance.getEntriesByType('resource').sort((a, b) => b.duration - a.duration).slice(0, 5).map(r => ({ url: clean(r.name, 150), ms: ms(r.duration), bytes: r.transferSize })),
      };
    },
  };
  return Object.fromEntries(Object.entries(all).map(([k, f]) => [k, safe(f)]));
})())
