// Win31 Native website: windows, menus, a DOS prompt and Minesweeper.
// Without this script the page is an ordinary document with everything in it.
'use strict';

(() => {
  const $ = (id) => document.getElementById(id);
  const root = document.documentElement;
  const desk = $('desk');
  const wins = [...desk.querySelectorAll('.win')];
  const wide = matchMedia('(min-width: 1000px)');
  const REPO = 'https://github.com/toeeshchaudhary/win31-native';
  root.classList.add('js');

  function el(tag, props = {}, ...children) {
    const node = Object.assign(document.createElement(tag), props);
    node.append(...children);
    return node;
  }

  /** A small picture from rectangles: [x, y, width, height, colour]. */
  function pixels(w, h, rects, scale = 1) {
    const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    svg.setAttribute('viewBox', `0 0 ${w} ${h}`);
    svg.setAttribute('width', w * scale);
    svg.setAttribute('height', h * scale);
    svg.setAttribute('shape-rendering', 'crispEdges');
    svg.setAttribute('aria-hidden', 'true');
    for (const [x, y, rw, rh, fill = '#000'] of rects) {
      const r = document.createElementNS(svg.namespaceURI, 'rect');
      for (const [k, v] of Object.entries({ x, y, width: rw, height: rh, fill })) r.setAttribute(k, v);
      svg.append(r);
    }
    return svg;
  }
  const DOWN = [0, 1, 2, 3].map((i) => [i, i, 7 - 2 * i, 1]);
  const UP = [0, 1, 2, 3].map((i) => [3 - i, i, 1 + 2 * i, 1]);
  const BAR = [[1, 1, 13, 3, '#808080'], [0, 0, 13, 3], [1, 1, 11, 1, '#fff']];
  const glyph = {
    sys: () => pixels(14, 4, BAR),
    min: () => pixels(7, 4, DOWN),
    max: () => pixels(7, 4, UP),
    restore: () => pixels(7, 10, [...UP, ...DOWN.map(([x, y, w, h]) => [x, y + 6, w, h])]),
  };

  const live = el('div', { className: 'sr' });
  live.setAttribute('role', 'status');
  const tray = el('div', { className: 'tray' });
  document.body.append(live, tray);

  // --- Windows -------------------------------------------------------------------------

  const nameOf = (win) => win.querySelector('.title').textContent;
  const iconOf = (win) => `icons/${win.id}.svg`;
  const isFree = () => desk.classList.contains('free');
  const isMin = (win) => 'min' in win.dataset;
  let top = 10;

  function activate(win) {
    if (win.classList.contains('active')) return;
    for (const w of wins) w.classList.toggle('active', w === win);
    win.style.zIndex = ++top;
  }

  function activateNext() {
    const open = wins.filter((w) => !w.hidden);
    open.sort((a, b) => (b.style.zIndex || 0) - (a.style.zIndex || 0));
    if (!open.length) return;
    activate(open[0]);
    open[0].focus({ preventScroll: true });
  }

  /** Opens, restores or just raises a window, and brings it into view. */
  function show(win) {
    win.hidden = false;
    if (isMin(win)) {
      delete win.dataset.min;
      drawTray();
    }
    if (isFree()) {
      for (const w of wins) if (w !== win) maximise(w, false);
      place(win, rectOf(win));
      activate(win);
    }
    win.focus({ preventScroll: true });
    if (win.classList.contains('maxed')) return;
    const r = win.getBoundingClientRect();
    if (r.top < 0 || r.bottom > innerHeight) {
      const tall = !isFree() || r.height > innerHeight - 24;
      win.scrollIntoView({ block: tall ? 'start' : 'nearest' });
    }
  }

  function minimise(win) {
    maximise(win, false);
    win.dataset.min = '';
    win.hidden = true;
    drawTray();
    [...tray.children].at(-1).focus({ preventScroll: true });
    for (const w of wins) w.classList.remove('active');
    live.textContent = `${nameOf(win)} minimised`;
  }

  function close(win) {
    if (win === $('progman')) return;
    maximise(win, false);
    win.hidden = true;
    win.classList.remove('active');
    live.textContent = `${nameOf(win)} closed`;
    activateNext();
  }

  function maximise(win, on) {
    if (win.classList.contains('maxed') === on) return;
    win.classList.toggle('maxed', on);
    document.body.classList.toggle('has-max', on);
    const b = win.querySelector('.box.max');
    b.replaceChildren(on ? glyph.restore() : glyph.max());
    b.setAttribute('aria-label', `${on ? 'Restore' : 'Maximise'} ${nameOf(win)}`);
    b.title = on ? 'Restore' : 'Maximise';
    if (on) activate(win);
  }

  function drawTray() {
    tray.replaceChildren(...wins.filter(isMin).map((win) => {
      const b = el('button', { type: 'button', className: 'task' },
        el('img', { src: iconOf(win), width: 32, height: 32, alt: '' }), el('span', { textContent: nameOf(win) }));
      b.setAttribute('aria-label', `Restore ${nameOf(win)}`);
      b.addEventListener('click', () => show(win));
      return b;
    }));
  }

  // --- Positions -----------------------------------------------------------------------
  // The style sheet lays the windows out in a grid. On wide screens the places it gives them
  // are then fixed, so that each window can be moved without the others following.

  const rectOf = (win) => ({ x: win.offsetLeft, y: win.offsetTop, w: win.offsetWidth, h: win.offsetHeight });

  function place(win, r, sized = false) {
    const x = Math.round(Math.max(80 - r.w, Math.min(r.x, desk.clientWidth - 80)));
    const y = Math.round(Math.max(0, r.y));
    Object.assign(win.style, { left: `${x}px`, top: `${y}px`, width: `${r.w}px` });
    if (sized) Object.assign(win.style, { height: `${r.h}px`, minHeight: 0 });
    fitDesk();
  }

  function fitDesk() {
    const open = wins.filter((w) => !w.hidden && !w.classList.contains('maxed'));
    desk.style.height = `${Math.max(innerHeight - 90, ...open.map((w) => w.offsetTop + w.offsetHeight + 24))}px`;
  }

  function layout() {
    const wasHidden = new Map(wins.map((w) => [w, w.hidden]));
    for (const w of wins) {
      maximise(w, false);
      w.hidden = false;
      for (const p of ['left', 'top', 'width', 'height', 'minHeight', 'zIndex']) w.style[p] = '';
    }
    desk.classList.remove('free');
    desk.style.height = '';
    if (!wide.matches) {
      for (const w of wins) delete w.dataset.min;
      drawTray();
      return;
    }
    const rects = wins.map((w) => rectOf(w));
    desk.classList.add('free');
    wins.forEach((w, i) => {
      // The prompt keeps its height when text is added; the others fit their contents.
      place(w, rects[i], w.id === 'dos');
      w.style.zIndex = w.id === 'readme' ? 3 : 2;
    });
    top = 10;
    const active = wins.find((w) => w.classList.contains('active'));
    if (active) active.style.zIndex = ++top;
    for (const [w, h] of wasHidden) w.hidden = h;
    fitDesk();
  }

  function tile() {
    for (const w of wins) {
      w.hidden = false;
      delete w.dataset.min;
    }
    drawTray();
    layout();
    scrollTo({ top: 0 });
  }

  function cascade() {
    const y0 = Math.max(0, scrollY - desk.offsetTop) + 12;
    wins.filter((w) => !w.hidden).sort((a, b) => a.style.zIndex - b.style.zIndex).forEach((w, i) => {
      maximise(w, false);
      const width = Math.min(760, desk.clientWidth - 280);
      place(w, { x: 20 + i * 30, y: y0 + i * 29, w: w.id === 'mines' ? w.offsetWidth : width, h: 480 }, w.id !== 'mines');
      w.style.zIndex = ++top;
    });
  }

  // --- Moving and sizing -----------------------------------------------------------------
  // As in the program, an outline follows the mouse and the window follows at the end.

  let outline = null;

  function begin(win, edges) {
    outline?.cancel();
    const from = rectOf(win);
    let now = { ...from };
    const box = el('div', { className: 'outline' });
    const draw = () => Object.assign(box.style, { left: `${now.x}px`, top: `${now.y}px`, width: `${now.w}px`, height: `${now.h}px` });
    draw();
    desk.append(box);
    const end = () => { box.remove(); outline = null; };
    outline = {
      by(dx, dy) {
        now = { ...from };
        if (!edges) {
          now.x = Math.max(80 - from.w, Math.min(from.x + dx, desk.clientWidth - 80));
          now.y = Math.max(0, from.y + dy);
        } else {
          const minW = win.id === 'mines' ? 330 : 260;
          if (edges.e) now.w = Math.max(minW, from.w + dx);
          if (edges.w) { now.w = Math.max(minW, from.w - dx); now.x = from.x + from.w - now.w; }
          if (edges.s) now.h = Math.max(120, from.h + dy);
          if (edges.n) { now.h = Math.max(120, Math.min(from.h - dy, from.y + from.h)); now.y = from.y + from.h - now.h; }
        }
        draw();
      },
      done() { end(); place(win, now, !!edges); },
      cancel: end,
    };
    return outline;
  }

  /** Follows the pointer that went down in `e`. */
  function follow(win, e, edges) {
    const target = e.currentTarget;
    const start = [e.pageX, e.pageY];
    let op = null;
    target.setPointerCapture(e.pointerId);
    const stop = new AbortController();
    const on = (type, f) => target.addEventListener(type, f, { signal: stop.signal });
    on('pointermove', (m) => {
      const [dx, dy] = [m.pageX - start[0], m.pageY - start[1]];
      if (!op && Math.hypot(dx, dy) > 3) op = begin(win, edges);
      op?.by(dx, dy);
    });
    on('pointerup', () => { stop.abort(); if (op && outline === op) op.done(); });
    on('pointercancel', () => { stop.abort(); if (op && outline === op) op.cancel(); });
  }

  function edgesAt(win, e) {
    const r = win.getBoundingClientRect();
    const [x, y, c] = [e.clientX - r.left, e.clientY - r.top, 28];
    const side = { w: x < 5, e: x > r.width - 5, n: y < 5, s: y > r.height - 5 };
    const [h, v] = [side.w || side.e, side.n || side.s];
    return { w: side.w || (v && x < c), e: side.e || (v && x > r.width - c), n: side.n || (h && y < c), s: side.s || (h && y > r.height - c) };
  }

  /** Moves or sizes with the arrow keys; Enter accepts, Escape cancels. */
  function byKeyboard(win, edges) {
    const op = begin(win, edges);
    let [dx, dy] = [0, 0];
    win.focus({ preventScroll: true });
    live.textContent = `${edges ? 'Size' : 'Move'} ${nameOf(win)}: arrow keys, then Enter. Escape cancels.`;
    const stop = new AbortController();
    const finish = (keep) => {
      stop.abort();
      if (outline !== op) return;
      if (keep) op.done(); else op.cancel();
      live.textContent = keep ? 'Done' : 'Cancelled';
    };
    addEventListener('keydown', (e) => {
      const step = e.ctrlKey ? 1 : 16;
      const d = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[e.key];
      if (d) op.by((dx += d[0]), (dy += d[1]));
      else if (e.key === 'Enter') finish(true);
      else if (e.key === 'Escape') finish(false);
      else if (e.key === 'Tab') return finish(false);
      else return;
      e.preventDefault();
      e.stopPropagation();
    }, { capture: true, signal: stop.signal });
    addEventListener('pointerdown', () => finish(false), { capture: true, signal: stop.signal });
  }

  // --- Menus -----------------------------------------------------------------------------

  let menu = null;

  function closeMenu(refocus) {
    if (!menu) return;
    const { node, anchor } = menu;
    menu = null;
    node.remove();
    anchor.setAttribute('aria-expanded', 'false');
    if (refocus) anchor.focus({ preventScroll: true });
  }

  /** Text with "&" before the underlined letter. */
  function mnemonic(text) {
    const at = text.indexOf('&');
    if (at < 0) return [text];
    return [text.slice(0, at), el('u', { textContent: text[at + 1] }), text.slice(at + 2)];
  }

  /** `items`: null for a line, or { text, run, off, checked }. */
  function openMenu(anchor, items, sideways) {
    closeMenu();
    const node = el('div', { className: 'menu' });
    node.setAttribute('role', 'menu');
    node.setAttribute('aria-label', anchor.getAttribute('aria-label') || anchor.textContent);
    for (const item of items) {
      if (!item) { node.append(el('hr')); continue; }
      const b = el('button', { type: 'button', tabIndex: -1 }, ...mnemonic(item.text));
      b.setAttribute('role', 'checked' in item ? 'menuitemcheckbox' : 'menuitem');
      if ('checked' in item) b.setAttribute('aria-checked', item.checked);
      if (item.off) b.setAttribute('aria-disabled', 'true');
      b.addEventListener('click', () => {
        if (item.off) return;
        closeMenu(true);
        item.run();
      });
      node.append(b);
    }
    const buttons = [...node.querySelectorAll('button')];
    node.addEventListener('keydown', (e) => {
      const i = buttons.indexOf(document.activeElement);
      const go = (n) => buttons[(n + buttons.length) % buttons.length].focus();
      if (e.key === 'ArrowDown') go(i + 1);
      else if (e.key === 'ArrowUp') go(i - 1);
      else if (e.key === 'Home') go(0);
      else if (e.key === 'End') go(-1);
      else if (e.key === 'Escape') closeMenu(true);
      else if (e.key === 'Tab') return closeMenu(true);
      else if (e.key === 'ArrowLeft') sideways?.(-1);
      else if (e.key === 'ArrowRight') sideways?.(1);
      else if (e.key.length === 1 && e.key !== ' ' && !e.ctrlKey && !e.metaKey) {
        const b = buttons.find((x) => x.querySelector('u')?.textContent.toLowerCase() === e.key.toLowerCase());
        if (!b) return;
        b.click();
      } else return;
      e.preventDefault();
      e.stopPropagation();
    });
    const r = anchor.getBoundingClientRect();
    document.body.append(node);
    node.style.left = `${Math.max(0, Math.min(r.left, root.clientWidth - node.offsetWidth)) + scrollX}px`;
    const below = r.bottom + node.offsetHeight <= innerHeight || r.top < node.offsetHeight;
    node.style.top = `${(below ? r.bottom : r.top - node.offsetHeight) + scrollY}px`;
    anchor.setAttribute('aria-expanded', 'true');
    menu = { node, anchor };
    buttons[0].focus({ preventScroll: true });
  }

  addEventListener('pointerdown', (e) => {
    if (menu && !menu.node.contains(e.target) && !menu.anchor.contains(e.target)) closeMenu();
  }, true);

  function menuButton(b, items, sideways) {
    b.type = 'button';
    b.setAttribute('aria-haspopup', 'menu');
    b.setAttribute('aria-expanded', 'false');
    b.openIt = () => openMenu(b, items(), sideways);
    b.addEventListener('click', () => (menu?.anchor === b ? closeMenu(true) : b.openIt()));
    b.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowDown') { e.preventDefault(); b.openIt(); }
    });
    return b;
  }

  const systemMenu = (win) => () => {
    const max = win.classList.contains('maxed');
    return [
      { text: '&Restore', off: !max, run: () => maximise(win, false) },
      { text: '&Move', off: max, run: () => byKeyboard(win) },
      { text: '&Size', off: max, run: () => byKeyboard(win, { e: true, s: true }) },
      { text: 'Mi&nimise', run: () => minimise(win) },
      { text: 'Ma&ximise', off: max, run: () => maximise(win, true) },
      null,
      { text: '&Close', off: win === $('progman'), run: () => close(win) },
    ];
  };

  // --- Window furniture --------------------------------------------------------------------

  for (const win of wins) {
    const bar = win.querySelector('.bar');
    const button = (kind, label, run) => {
      const b = el('button', { type: 'button', className: `box ${kind}`, title: label }, glyph[kind]());
      b.setAttribute('aria-label', `${label} ${nameOf(win)}`);
      if (run) b.addEventListener('click', run);
      return b;
    };
    const sys = menuButton(button('sys', 'Window menu'), systemMenu(win));
    sys.setAttribute('aria-label', `${nameOf(win)} window menu`);
    if (win.id !== 'progman') sys.title = 'Window menu. Double-click to close.';
    sys.addEventListener('dblclick', () => { closeMenu(); close(win); });
    bar.prepend(sys);
    bar.append(
      button('min', 'Minimise', () => minimise(win)),
      button('max', 'Maximise', () => maximise(win, !win.classList.contains('maxed'))),
    );

    const usable = (e) => isFree() && e.button === 0 && !win.classList.contains('maxed');
    bar.addEventListener('pointerdown', (e) => {
      if (usable(e) && !e.target.closest('.box')) follow(win, e);
    });
    bar.addEventListener('dblclick', (e) => {
      if (isFree() && !e.target.closest('.box')) maximise(win, !win.classList.contains('maxed'));
    });
    win.addEventListener('pointerdown', (e) => {
      if (!isFree()) return;
      activate(win);
      if (e.target === win && usable(e)) { e.preventDefault(); follow(win, e, edgesAt(win, e)); }
    });
    win.addEventListener('pointermove', (e) => {
      if (e.target !== win || !isFree()) return;
      const s = edgesAt(win, e);
      win.style.cursor = win.classList.contains('maxed') ? '' : `${s.n ? 'n' : s.s ? 's' : ''}${s.w ? 'w' : s.e ? 'e' : ''}-resize`;
    });
    // The window's cursor is for its border only.
    win.querySelector('.frame').style.cursor = 'auto';
    win.addEventListener('focusin', () => { if (isFree() && !win.hidden) activate(win); });
  }

  // Links to a window open it.
  document.addEventListener('click', (e) => {
    const a = e.target.closest('a[href^="#"]');
    const win = a && wins.find((w) => `#${w.id}` === a.getAttribute('href'));
    if (!win || e.ctrlKey || e.metaKey || e.shiftKey) return;
    e.preventDefault();
    show(win);
  });

  // --- Program Manager -----------------------------------------------------------------------

  {
    const progman = $('progman');
    const bar = el('div', { className: 'menubar' });
    bar.setAttribute('role', 'group');
    bar.setAttribute('aria-label', 'Program Manager menus');
    const menus = {
      '&File': () => [
        { text: '&Open All Windows', run: () => { for (const w of wins) if (w.hidden) show(w); } },
        { text: '&Close All Windows', run: () => { for (const w of wins) if (w !== progman && !w.hidden) close(w); } },
        null,
        { text: '&Restart Windows', run: boot },
      ],
      '&Window': () => [
        { text: '&Cascade', run: cascade },
        { text: '&Tile', run: tile },
        null,
        ...wins.filter((w) => w !== progman).map((w, i) => ({ text: `&${i + 1} ${nameOf(w)}`, checked: !w.hidden, run: () => show(w) })),
      ],
      '&Help': () => [
        { text: '&Read Me', run: () => show($('readme')) },
        { text: '&Source on GitHub', run: () => location.assign(REPO) },
      ],
    };
    const buttons = Object.entries(menus).map(([text, items], i) =>
      menuButton(el('button', {}, ...mnemonic(text)), items, (d) => buttons[(i + d + 3) % 3].openIt()));
    bar.append(...buttons);
    progman.querySelector('.bar').after(bar);

    // A group becomes an icon at the bottom of the workspace.
    const groupTray = el('div', { className: 'grouptray' });
    progman.querySelector('.workspace').append(groupTray);
    for (const group of progman.querySelectorAll('.group')) {
      const name = group.querySelector('.title').textContent;
      const icon = el('button', { type: 'button', className: 'icon', hidden: true },
        el('img', { src: `icons/${group.id === 'group-games' ? 'games' : 'progman'}.svg`, width: 32, height: 32, alt: '' }),
        el('span', { textContent: name }));
      icon.setAttribute('aria-label', `Open group ${name}`);
      const min = el('button', { type: 'button', className: 'box min', title: 'Minimise' }, glyph.min());
      min.setAttribute('aria-label', `Minimise group ${name}`);
      const set = (closed) => { group.hidden = closed; icon.hidden = !closed; };
      min.addEventListener('click', (e) => { e.stopPropagation(); set(true); icon.focus({ preventScroll: true }); });
      icon.addEventListener('click', () => { set(false); group.querySelector('a').focus({ preventScroll: true }); if (isFree()) fitDesk(); });
      group.querySelector('.bar').append(min);
      groupTray.append(icon);
      if (group.id === 'group-games') set(true);
    }
  }

  // --- Setup: copy buttons ----------------------------------------------------------------------

  for (const pre of document.querySelectorAll('.steps pre')) {
    const b = el('button', { type: 'button', className: 'btn', textContent: 'Copy' });
    b.setAttribute('aria-label', `Copy: ${pre.textContent.split('\n')[0]}`);
    pre.replaceWith(el('div', { className: 'code' }, pre.cloneNode(true), b));
    b.addEventListener('click', async () => {
      const code = b.previousElementSibling;
      try {
        await navigator.clipboard.writeText(code.textContent);
        b.textContent = 'Copied';
        live.textContent = 'Copied';
      } catch {
        getSelection().selectAllChildren(code);
        b.textContent = 'Selected';
        live.textContent = 'Selected. Copy it with the keyboard.';
      }
      setTimeout(() => { b.textContent = 'Copy'; }, 1600);
    });
  }

  // --- DOS prompt ---------------------------------------------------------------------------------

  {
    const out = $('dos-out');
    const input = $('dos-in');
    const label = $('dos-prompt');
    const screen = out.parentElement;
    const textOf = (id) => [...$(id).querySelectorAll('.client > p:not(.buttons, .note), .client > h3, .client > ul:not([class]) > li, .steps p, .steps pre')]
      .map((n) => (n.matches('h3') ? `\n${n.textContent}\n` : n.matches('li') ? `- ${n.textContent}` : n.matches('pre') ? n.textContent.replace(/^/gm, '    ') : `\n${n.textContent}`))
      .join('\n').replace(/\u00a0/g, ' ').replace(/\n{3,}/g, '\n\n').trim().split('\n').map(wrap).join('\n');
    const dosText = out.textContent.split('DOS.TXT\n')[1].trimEnd();

    function wrap(line) {
      if (line.startsWith('    ')) return line;
      const rows = [''];
      for (const word of line.split(' ')) {
        if (rows.at(-1).length + word.length > 70) rows.push(line.startsWith('- ') ? ' ' : '');
        rows[rows.length - 1] += (rows.at(-1) ? ' ' : '') + word;
      }
      return rows.join('\n');
    }

    const file = (text) => ({ text });
    const opens = (id) => ({ opens: id });
    const disk = {
      '': {
        'README.TXT': file(`WIN31 NATIVE\n\n${textOf('readme')}`),
        'INSTALL.TXT': file(textOf('setup')),
        'DOS.TXT': file(dosText),
        'LIMITS.TXT': file(textOf('limits')),
        'LICENCE.TXT': file(textOf('licence')),
        GAMES: 'dir',
      },
      GAMES: { 'MINES.EXE': opens('mines') },
    };
    const programs = { MINES: 'mines', README: 'readme', SETUP: 'setup', FEATURES: 'features', LIMITS: 'limits', LICENCE: 'licence', LICENSE: 'licence', WIN: 'progman', PROGMAN: 'progman' };
    const elsewhere = 'BREAK CALL CHOICE COPY DEL ERASE FOR GOTO IF LH LOADHIGH MD MEM MKDIR MORE PATH PAUSE PROMPT RD REN RENAME RMDIR SET SHIFT TRUENAME VERIFY'.split(' ');
    const history = [];
    let at = 0;
    let dir = '';

    const prompt = () => `C:\\${dir}>`;
    const commas = (n) => n.toLocaleString('en-US');
    const two = (n) => String(n).padStart(2, '0');
    const BAD = 'Bad command or file name';

    /** Splits a path into its directory and name; null if there is no such directory. */
    function resolve(path) {
      let p = path.toUpperCase().replace(/\//g, '\\').replace(/^C:/, '');
      let d = p.startsWith('\\') ? '' : dir;
      const parts = p.split('\\').filter((x) => x && x !== '.');
      while (parts.length && (parts[0] === '..' || disk[d][parts[0]] === 'dir')) d = parts[0] === '..' ? (parts.shift(), '') : parts.shift();
      return parts.length > 1 ? null : { dir: d, name: parts[0] || '' };
    }

    function list(arg) {
      const p = resolve(arg);
      if (!p) return 'Path not found';
      const all = Object.entries(disk[p.dir]);
      let mask = p.name || '*.*';
      if (!mask.includes('.')) mask += '.*';
      const re = new RegExp(`^${mask.replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\?/g, '.?')}$`);
      const found = all.filter(([n]) => re.test(n.includes('.') ? n : `${n}.`));
      const head = `\n Volume in drive C is WIN31\n Directory of C:\\${p.dir}\n\n`;
      if (!found.length) return `${head}File not found`;
      let total = 0;
      const rows = found.map(([name, f]) => {
        const [stem, ext = ''] = name.split('.');
        const size = f === 'dir' ? 0 : f.text?.length ?? 0;
        total += size;
        return `${stem.padEnd(8)} ${ext.padEnd(3)} ${(f === 'dir' ? '<DIR>         ' : f.opens ? '(this page)' : commas(size)).padStart(14)}`;
      });
      return `${head}${rows.join('\n')}\n${String(found.length).padStart(9)} file(s) ${commas(total).padStart(14)} bytes`;
    }

    function run(line) {
      const m = /^([^\s\\/.]+(?:\.(?!\.)[^\s\\/]*)?)(.*)$/.exec(line.trim());
      if (!m) return line.trim() ? BAD : null;
      const [name, rest] = [m[1].toUpperCase(), m[2].trim()];
      if (/[<>|]/.test(line)) return 'Pipes and redirection work in the program, but not on this page.';
      const now = new Date();
      switch (name) {
        case 'HELP':
          return 'Commands on this page:\n\n'
            + '  DIR   list files         TYPE  show a text file\n'
            + '  CD    change directory   VER   version\n'
            + '  VOL   drive label        DATE  TIME  ECHO\n'
            + '  CLS   clear the screen   EXIT  close this window\n\n'
            + 'These open windows: README SETUP FEATURES LIMITS LICENCE MINES WIN\n\n'
            + 'This prompt is a small imitation for the page. The one in the program\nhas more commands and runs real DOS programs.';
        case 'DIR': return list(rest.replace(/\s*\/\S*/g, ''));
        case 'TYPE': {
          if (!rest) return 'Required parameter missing';
          const p = resolve(rest);
          const f = p && disk[p.dir][p.name];
          if (f?.text) return f.text;
          return f ? 'That is not a text file' : `File not found - ${rest.toUpperCase()}`;
        }
        case 'CD': case 'CHDIR': {
          if (!rest) return `C:\\${dir}`;
          const p = resolve(rest);
          if (!p || p.name) return 'Invalid directory';
          dir = p.dir;
          return null;
        }
        case 'VER': return '\nWin31 Native DOS, compatible with version 6.22\n';
        case 'VOL': return ' Volume in drive C is WIN31';
        case 'DATE': return `Current date is ${two(now.getMonth() + 1)}-${two(now.getDate())}-${now.getFullYear()}`;
        case 'TIME': return `Current time is ${now.getHours()}:${two(now.getMinutes())}:${two(now.getSeconds())}`;
        case 'ECHO': return rest || 'ECHO is on';
        case 'REM': return null;
        case 'CLS': return { clear: true };
        case 'EXIT': return isFree() ? { close: true } : 'On a narrow screen this window stays open.';
        case 'C:': return null;
      }
      if (/^[A-Z]:$/.test(name)) return 'Invalid drive specification';
      if (elsewhere.includes(name)) return `${name} works in the program, but not on this page.`;
      const id = disk[dir][name]?.opens || programs[name];
      return id ? { open: id } : BAD;
    }

    const bottom = () => { screen.scrollTop = screen.scrollHeight; };
    $('dos-form').addEventListener('submit', (e) => {
      e.preventDefault();
      const line = input.value;
      input.value = '';
      if (line.trim() && history.at(-1) !== line) history.push(line);
      at = history.length;
      const before = prompt();
      const r = run(line);
      if (r?.clear) out.textContent = '';
      else out.append(`${before}${line}\n${typeof r === 'string' ? `${r}\n\n` : ''}`);
      label.textContent = prompt();
      bottom();
      if (r?.close) close($('dos'));
      if (r?.open) show($(r.open));
    });
    input.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowUp' && at > 0) input.value = history[--at];
      else if (e.key === 'ArrowDown' && at < history.length) input.value = history[++at] ?? '';
      else if (e.key === 'Escape') input.value = '';
      else return;
      e.preventDefault();
    });
    screen.addEventListener('click', (e) => {
      if (e.target !== input && getSelection().isCollapsed) input.focus({ preventScroll: true });
    });
    out.append('\nThis is a small imitation of the prompt. Type HELP and press Enter.\n\n');
  }

  // --- Minesweeper -----------------------------------------------------------------------------------

  {
    const [W, H, MINES] = [9, 9, 10];
    const grid = $('mine-grid');
    const status = $('mine-status');
    const flagMode = $('mine-flag');
    const FLAG = [[9, 1, 1, 11], [6, 1, 3, 7, '#d00000'], [3, 2, 3, 5, '#d00000'], [1, 3, 2, 3, '#d00000'], [6, 12, 7, 2]];
    const MINE = [[4, 2, 6, 10], [2, 4, 10, 6], [3, 3, 8, 8], [6, 0, 2, 14], [0, 6, 14, 2], [5, 5, 2, 2, '#fff']];
    let cells, state, timer, seconds;

    const near = (i) => {
      const [x, y] = [i % W, Math.floor(i / W)];
      const r = [];
      for (let v = y - 1; v <= y + 1; v++) for (let u = x - 1; u <= x + 1; u++) if ((u !== x || v !== y) && u >= 0 && v >= 0 && u < W && v < H) r.push(v * W + u);
      return r;
    };
    const digits = (n) => String(Math.max(0, n)).padStart(3, '0');
    const count = (i) => near(i).filter((j) => cells[j].mine).length;

    function draw(i) {
      const c = cells[i];
      const b = c.node;
      let says = 'covered';
      b.className = `cell${c.open ? ' open' : ''}${c.boom ? ' boom' : ''}`;
      b.replaceChildren();
      if (c.open && c.mine) { b.append(pixels(14, 14, MINE)); says = 'mine'; }
      else if (c.open) {
        const n = count(i);
        if (n) { b.textContent = n; b.classList.add(`n${n}`); }
        says = n ? `${n}` : 'clear';
      } else if (c.flag) { b.append(pixels(14, 14, FLAG)); says = 'flag'; }
      b.setAttribute('aria-label', `Row ${Math.floor(i / W) + 1}, column ${(i % W) + 1}: ${says}`);
    }

    function finish(won) {
      state = 'over';
      clearInterval(timer);
      cells.forEach((c, i) => {
        if (c.mine && won) c.flag = true;
        else if (c.mine && !c.flag) c.open = true;
        draw(i);
      });
      $('mine-left').textContent = digits(won ? 0 : MINES - cells.filter((c) => c.flag).length);
      status.textContent = won ? `Cleared in ${seconds} seconds.` : 'That was a mine. Press New game to try again.';
    }

    function open(first) {
      if (state === 'over' || cells[first].flag) return;
      if (state === 'new') {
        // The first square and its neighbours are never mines.
        const safe = new Set([first, ...near(first)]);
        const pool = cells.map((_, i) => i).filter((i) => !safe.has(i));
        for (let n = 0; n < MINES; n++) cells[pool.splice(Math.floor(Math.random() * pool.length), 1)[0]].mine = true;
        state = 'on';
        timer = setInterval(() => { $('mine-time').textContent = digits(Math.min(999, ++seconds)); }, 1000);
      }
      const c = cells[first];
      let todo = [first];
      if (c.open) {
        // An open number with all its flags set opens the rest around it.
        if (!count(first) || near(first).filter((j) => cells[j].flag).length !== count(first)) return;
        todo = near(first).filter((j) => !cells[j].flag);
      }
      while (todo.length) {
        const i = todo.pop();
        const x = cells[i];
        if (x.open || x.flag) continue;
        x.open = true;
        if (x.mine) { x.boom = true; return finish(false); }
        draw(i);
        if (!count(i)) todo.push(...near(i));
      }
      if (cells.every((x) => x.open || x.mine)) finish(true);
    }

    function flag(i) {
      if (state === 'over' || cells[i].open) return;
      cells[i].flag = !cells[i].flag;
      draw(i);
      $('mine-left').textContent = digits(MINES - cells.filter((c) => c.flag).length);
    }

    function start() {
      clearInterval(timer);
      [state, seconds] = ['new', 0];
      $('mine-left').textContent = digits(MINES);
      $('mine-time').textContent = '000';
      status.textContent = 'Clear every square without a mine.';
      cells = Array.from({ length: W * H }, () => ({ mine: false, open: false, flag: false }));
      const rows = [];
      cells.forEach((c, i) => {
        c.node = el('button', { type: 'button', tabIndex: i ? -1 : 0 });
        c.node.dataset.i = i;
        c.node.setAttribute('role', 'gridcell');
        if (i % W === 0) {
          rows.push(el('div'));
          rows.at(-1).setAttribute('role', 'row');
        }
        rows.at(-1).append(c.node);
        draw(i);
      });
      grid.replaceChildren(...rows);
    }

    const index = (e) => { const b = e.target.closest('.cell'); return b ? Number(b.dataset.i) : -1; };
    const setFlagMode = (on) => {
      flagMode.setAttribute('aria-pressed', on);
    };
    grid.addEventListener('click', (e) => {
      const i = index(e);
      if (i < 0) return;
      // Enter and Space on the keyboard always open.
      if (flagMode.getAttribute('aria-pressed') === 'true' && e.detail > 0 && !cells[i].open) flag(i); else open(i);
    });
    grid.addEventListener('contextmenu', (e) => {
      const i = index(e);
      if (i < 0) return;
      e.preventDefault();
      flag(i);
    });
    grid.addEventListener('focusin', (e) => {
      const i = index(e);
      if (i >= 0) cells.forEach((c, j) => { c.node.tabIndex = i === j ? 0 : -1; });
    });
    grid.addEventListener('keydown', (e) => {
      const i = index(e);
      if (i < 0) return;
      const x = i % W;
      const to = { ArrowLeft: x > 0 ? i - 1 : i, ArrowRight: x < W - 1 ? i + 1 : i, ArrowUp: i >= W ? i - W : i, ArrowDown: i < W * (H - 1) ? i + W : i, Home: i - x, End: i - x + W - 1 }[e.key];
      if (to !== undefined) cells[to].node.focus();
      else if (e.key === 'f' || e.key === 'F') flag(i);
      else return;
      e.preventDefault();
    });
    flagMode.addEventListener('click', () => setFlagMode(flagMode.getAttribute('aria-pressed') !== 'true'));
    $('mine-new').addEventListener('click', () => { setFlagMode(false); start(); });
    start();
  }

  // --- Starting up ------------------------------------------------------------------------------------
  // What the program shows at its start: memory test, DOS, "win", logo. Any key or click skips it.

  function boot() {
    if ($('boot')) return;
    const text = el('pre');
    const logo = el('img', { className: 'boot-logo', src: 'boot-logo.png', width: 355, height: 425, alt: '', hidden: true });
    const skip = el('p', { className: 'boot-skip' }, 'Press any key to skip');
    const screen = el('div', { id: 'boot' }, text, logo, skip);
    // The page itself is what a screen reader should read.
    screen.setAttribute('aria-hidden', 'true');
    const from = document.activeElement;
    const timers = [];
    const at = (ms, run) => timers.push(setTimeout(run, ms));
    const end = (e) => {
      if (e && e.type === 'keydown') {
        if (e.ctrlKey || e.altKey || e.metaKey) return;
        e.preventDefault();
      }
      timers.forEach(clearTimeout);
      removeEventListener('keydown', end, true);
      root.classList.remove('booting');
      screen.remove();
      if (from && from !== document.body && from.isConnected) from.focus({ preventScroll: true });
    };
    const print = (ms, what) => at(ms, () => { text.textContent = `${what}_`; });
    for (let i = 0; i <= 10; i++) print(i * 80, `${String(i * 64).padStart(5, '0')} KB${i === 10 ? ' OK' : ''}`);
    const dos = 'Starting MS-DOS...\n\n';
    const driver = `${dos}\nHIMEM is testing extended memory...`;
    const prompt = `${driver}done.\n\nC:\\>`;
    print(1300, dos);
    print(2000, driver);
    print(2650, prompt);
    ['w', 'wi', 'win'].forEach((typed, i) => print(3200 + i * 160, prompt + typed));
    at(4000, () => { text.textContent = ''; });
    at(4200, () => { logo.hidden = false; });
    at(6900, () => { logo.hidden = skip.hidden = true; screen.classList.add('ready'); });
    at(7400, () => end());
    addEventListener('keydown', end, true);
    screen.addEventListener('click', end);
    root.classList.add('booting');
    document.body.append(screen);
  }

  // --- Start ------------------------------------------------------------------------------------------

  $('readme').classList.add('active');
  layout();
  const linked = wins.find((w) => `#${w.id}` === location.hash);
  if (linked) show(linked);
  // Once per visit, and not for those who came for one window or want no motion.
  let seen = true;
  try {
    seen = sessionStorage.getItem('booted') !== null;
    sessionStorage.setItem('booted', '1');
  } catch { /* No storage: no start-up screens. */ }
  if (!seen && !linked && !matchMedia('(prefers-reduced-motion: reduce)').matches) boot();
  let width = innerWidth;
  addEventListener('resize', () => {
    closeMenu();
    if (innerWidth === width) return;
    width = innerWidth;
    layout();
  });
})();
