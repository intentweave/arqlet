#!/usr/bin/env node
// Browser walk of the demo page (ADR 0047, section 7): opens the built folder in a real headless Chrome through the DevTools
// protocol (the client of apps/playground/browser-checks, no npm dependency), once under `serve.mjs` and once under a plain
// static server (`python3 -m http.server`), in both themes, and walks every view of the explorer and every tour step. It fails on any console error or warning,
// uncaught exception, CSP violation, failed or 4xx/5xx request, on a step whose result area says it failed or whose drawing is
// empty, and when a step's controls (lens buttons, drill-down) do not work. Screenshots go to $OUT when it is set.
// usage: node apps/demo/browser-walk.mjs      (CHROME=path to the browser when it is not found)
import {spawn} from 'node:child_process';
import {existsSync, mkdirSync, mkdtempSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {connect} from '../playground/browser-checks/cdp.mjs';

const here = import.meta.dirname;
const dist = join(here, 'generated');
if (!existsSync(join(dist, 'index.html'))) throw Error('apps/demo/generated is missing: run apps/demo/build.sh');
const chromePath = process.env.CHROME ?? ['/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', '/Applications/Chromium.app/Contents/MacOS/Chromium',
  'google-chrome', 'google-chrome-stable', 'chromium', 'chromium-browser'].find(p => !p.includes('/') || existsSync(p));
const out = process.env.OUT;
if (out) mkdirSync(out, {recursive: true});
const sleep = ms => new Promise(r => setTimeout(r, ms));
const until = async (check, what, ms = 30000) => {
  let last; const start = Date.now();
  while (Date.now() - start < ms) { try { if (await check()) return; } catch (e) { last = e; } await sleep(150); }
  throw Error(`${what} did not happen within ${ms} ms (${last?.cause?.code ?? last?.message})`);
};

const failures = [];
const fail = message => { failures.push(message); console.log(`FAIL ${message}`); };
const pass = message => console.log(`PASS ${message}`);

const tour = JSON.parse(await (await import('node:fs/promises')).readFile(join(here, 'tour.json'), 'utf8'));
const servers = [
  {name: 'serve.mjs', port: 8771, command: ['node', [join(here, 'serve.mjs'), '8771']]},
  {name: 'python http.server', port: 8772, command: ['python3', ['-m', 'http.server', '8772', '--bind', '127.0.0.1', '--directory', dist]]},
];
const debugPort = 9391;
const chrome = spawn(chromePath, ['--headless=new', `--remote-debugging-port=${debugPort}`, `--user-data-dir=${mkdtempSync(join(tmpdir(), 'demo-walk-'))}`,
  '--window-size=1400,1000', '--no-first-run', 'about:blank'], {stdio: ['ignore', 'ignore', 'inherit']});
const started = servers.map(s => spawn(s.command[0], s.command[1], {stdio: 'ignore'}));
const closeAll = () => { chrome.kill(); started.forEach(p => p.kill()); };
process.on('exit', closeAll);

try {
  await until(async () => (await fetch(`http://127.0.0.1:${debugPort}/json/list`)).ok, 'Chrome');
  for (const s of servers) await until(async () => (await fetch(`http://127.0.0.1:${s.port}/`)).ok, s.name);
  const page = await connect(debugPort);
  const {send, evaluate} = page;
  let problems = [];
  page.ws.addEventListener('message', event => {
    const msg = JSON.parse(event.data), p = msg.params;
    if (msg.method === 'Runtime.exceptionThrown') problems.push(`exception: ${p.exceptionDetails.exception?.description ?? p.exceptionDetails.text}`);
    if (msg.method === 'Runtime.consoleAPICalled' && (p.type === 'error' || p.type === 'warning')) problems.push(`console.${p.type}: ${p.args.map(a => a.value ?? a.description).join(' ')}`);
    if (msg.method === 'Log.entryAdded' && (p.entry.level === 'error' || p.entry.level === 'warning')) problems.push(`log ${p.entry.level}: ${p.entry.text} ${p.entry.url ?? ''}`);
    if (msg.method === 'Network.loadingFailed' && !p.canceled) problems.push(`request failed: ${p.errorText} ${p.blockedReason ?? ''} (${p.requestId})`);
    if (msg.method === 'Network.responseReceived' && p.response.status >= 400) problems.push(`HTTP ${p.response.status}: ${p.response.url}`);
  });
  for (const domain of ['Runtime', 'Page', 'Log', 'Network']) await send(`${domain}.enable`);
  await send('Emulation.setDeviceMetricsOverride', {width: 1400, height: 1000, deviceScaleFactor: 1, mobile: false});
  const shot = async name => {
    if (!out) return;
    const {data} = await send('Page.captureScreenshot', {format: 'png', captureBeyondViewport: true});
    writeFileSync(join(out, `${name}.png`), Buffer.from(data, 'base64'));
  };
  // Contrast (WCAG ratio) between a colour property of an element and the background colour of another, as the browser computes them.
  const contrast = (selector, property, backgroundSelector) => evaluate(`(() => {
    const parse = c => { const m = /rgba?\\(([^)]+)\\)/.exec(c) ?? /color\\(srgb ([^)]+)\\)/.exec(c); const v = m[1].split(/[ ,\\/]+/).map(Number); return m[0].startsWith('color(') ? v.slice(0, 3).map(x => x * 255) : v.slice(0, 3); };
    const lum = c => { const [r, g, b] = c.map(x => { x /= 255; return x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
    const fg = parse(getComputedStyle(document.querySelector(${JSON.stringify(selector)}))[${JSON.stringify(property)}]);
    const bg = parse(getComputedStyle(document.querySelector(${JSON.stringify(backgroundSelector)})).backgroundColor);
    const [a, b] = [lum(fg), lum(bg)].sort((x, y) => y - x);
    return (a + 0.05) / (b + 0.05);
  })()`);
  const needContrast = async (label, selector, property, backgroundSelector, least) => {
    const ratio = await contrast(selector, property, backgroundSelector);
    if (ratio < least) fail(`${label}: contrast of ${selector} (${property}) is ${ratio.toFixed(2)}, below ${least}`);
  };
  const drawn = () => evaluate(`document.getElementById('canvas').querySelectorAll('rect,circle,line,path,ellipse,text').length`);

  for (const server of servers) {
    for (const theme of ['light', 'dark']) {
      const label = `${server.name}, ${theme}`;
      problems = [];
      await send('Emulation.setEmulatedMedia', {features: [{name: 'prefers-color-scheme', value: theme}]});
      await send('Page.navigate', {url: `http://127.0.0.1:${server.port}/`});
      await until(async () => evaluate(`document.readyState === 'complete' && document.querySelectorAll('#steps button').length > 0 && document.querySelectorAll('#x-views button').length > 0`), `${label}: the page loads`);
      // The intro and the explorer: present, with its four views and its capabilities list; the theme follows the setting.
      const intro = await evaluate(`JSON.stringify({theme: document.documentElement.dataset.theme, views: document.querySelectorAll('#x-views button').length,
        items: document.querySelectorAll('#capabilities li').length, links: [...document.querySelectorAll('#capabilities a')].length})`);
      const info = JSON.parse(intro);
      if (info.theme !== theme) fail(`${label}: the page shows the ${info.theme} theme, the system asks for ${theme}`);
      if (info.views !== 4) fail(`${label}: the explorer offers ${info.views} views, expected 4`);
      else if (info.items < 6 || info.links < 6) fail(`${label}: the intro lists ${info.items} capabilities with ${info.links} links`);
      else pass(`${label}: the explorer (${info.views} views) and the intro (${info.items} capabilities)`);
      await shot(`walk-${server.name.split(' ')[0].replace('.mjs', '')}-${theme}-top`);
      await needContrast(label, 'body', 'color', 'body', 4.5);
      await needContrast(label, '#about .note', 'color', 'body', 4.5);
      await needContrast(label, '.badge', 'color', '#stage', 4.5);
      await needContrast(label, '#explorer .note', 'color', 'body', 4.5);
      // --- The explorer: every view draws, and its controls change the drawing.
      const xShapes = () => evaluate(`document.getElementById('x-canvas').querySelectorAll('rect,circle,line,path,polyline,text').length`);
      const xNodes = () => evaluate(`document.querySelectorAll('#x-canvas g[data-node-id]').length`);
      const xReady = what => until(() => evaluate(`document.getElementById('x-view').getAttribute('aria-busy') === 'false' && document.getElementById('x-status').textContent.length > 0`), `${label}, explorer ${what}`, 90000);
      const xStatus = () => evaluate(`document.getElementById('x-status').textContent`);
      const tag = `${server.name.split(' ')[0].replace('.mjs', '')}-${theme}`;
      // Every end of a drawn route touches a drawn box (a node's rect or a container's frame).
      const looseEnds = () => evaluate(`(() => {
        const c = document.getElementById('x-canvas');
        const boxes = [...c.querySelectorAll('g[data-node-id] > rect, g[data-node-id] > ellipse, rect[data-container-id]')].map(r => ({x: +r.getAttribute('x'), y: +r.getAttribute('y'), w: +r.getAttribute('width'), h: +r.getAttribute('height')})).filter(b => b.w > 0);
        let bad = 0, total = 0;
        for (const p of c.querySelectorAll('polyline[data-route-id]:not(.route-hit)')) {
          const pts = p.getAttribute('points').trim().split(/\\s+/).map(q => q.split(',').map(Number));
          for (const q of [pts[0], pts[pts.length - 1]]) { total++; if (!boxes.some(b => q[0] >= b.x - 2 && q[0] <= b.x + b.w + 2 && q[1] >= b.y - 2 && q[1] <= b.y + b.h + 2)) bad++; }
        }
        return JSON.stringify({bad, total});
      })()`).then(JSON.parse);
      const needEnds = async what => { const e = await looseEnds(); if (e.total === 0 || e.bad > 0) fail(`${label}, explorer ${what}: ${e.bad} of ${e.total} route ends touch no box`); else pass(`${label}, explorer ${what}: all ${e.total} route ends touch a box`); };
      const setValue = (id, value) => evaluate(`(() => { const s = document.getElementById(${JSON.stringify(id)}); s.value = ${JSON.stringify(value)}; s.dispatchEvent(new Event('change')); })()`);
      const click = selector => evaluate(`document.querySelector(${JSON.stringify(selector)}).click()`);
      const rectOf = sel => evaluate(`JSON.stringify(document.querySelector(${JSON.stringify(sel)}).getBoundingClientRect())`).then(JSON.parse);
      const mouse = (type, x, y, extra = {}) => send('Input.dispatchMouseEvent', {type, x, y, ...extra});
      // Every drawn label fits its box (its text width within the box, or the text is ellipsised), and the highlight of the focused box is a ring (or a stroke)
      // around that box: no outline around the text, and within a few px of the box.
      const labelsFit = what => evaluate(`(() => {
        const c = document.getElementById('x-canvas');
        const bad = []; let n = 0;
        for (const g of c.querySelectorAll('g[data-node-id], g:has(> rect[data-place])')) {
          const t = [...g.children].find(x => x.tagName === 'text' && !x.classList.contains('x-count')), r = [...g.children].find(x => x.tagName === 'rect' && !x.classList.contains('lw-hit') && !x.classList.contains('x-ring'));
          if (!t || !r) continue;
          n++;
          const tw = t.getComputedTextLength(), rw = +r.getAttribute('width');
          if (tw > rw - 2) bad.push(t.textContent + ' ' + Math.round(tw) + '>' + Math.round(rw));
        }
        return JSON.stringify({n, bad});
      })()`).then(JSON.parse).then(r => { if (r.n === 0 || r.bad.length) fail(`${label}, explorer ${what}: ${r.bad.length} of ${r.n} labels wider than their box: ${r.bad.slice(0, 3)}`); else pass(`${label}, explorer ${what}: all ${r.n} labels fit their boxes`); });
      const highlightFollowsBox = async what => {
        const ok = await evaluate(`(() => {
          const c = document.getElementById('x-canvas');
          const g = c.querySelector('g[data-node-id], g:has(> rect[data-place])'); g.focus();
          const r = [...g.children].find(x => x.tagName === 'rect' && !x.classList.contains('lw-hit') && !x.classList.contains('x-ring'));
          const ring = g.querySelector('.x-ring'), box = r.getBBox();
          const outline = getComputedStyle(g).outlineStyle;
          let rect = box, stroke = +getComputedStyle(r).strokeWidth;
          if (ring) { rect = ring.getBBox(); stroke = 0; if (getComputedStyle(ring).display === 'none') return 'the ring is not shown on focus'; }
          if (outline !== 'none') return 'an outline (' + outline + ') is drawn around the group, which follows the text extent';
          const out = Math.max(box.x - rect.x, box.y - rect.y, rect.x + rect.width - box.x - box.width, rect.y + rect.height - box.y - box.height) + stroke / 2;
          if (rect.x > box.x + 0.5 || rect.y > box.y + 0.5 || rect.x + rect.width < box.x + box.width - 0.5 || rect.y + rect.height < box.y + box.height - 0.5) return 'the highlight does not contain the box';
          if (out > 8) return 'the highlight is ' + out + ' px outside the box';
          return 'ok';
        })()`);
        if (ok !== 'ok') fail(`${label}, explorer ${what}: ${ok}`); else pass(`${label}, explorer ${what}: the highlight follows the box`);
      };
      const navigationChecks = async (frame, drawing, what) => {
        await evaluate(`document.querySelector(${JSON.stringify(frame)}).scrollIntoView({block: 'center'})`);
        const state = () => evaluate(`(() => { const f = document.querySelector(${JSON.stringify(frame)}), c = document.querySelector(${JSON.stringify(drawing)}), b = c.getBoundingClientRect(), vb = c.viewBox.baseVal, w = vb && vb.height ? Math.min(b.width, b.height * vb.width / vb.height) : b.width, h = vb && vb.height ? w * vb.height / vb.width : b.height; return JSON.stringify({left: f.scrollLeft, top: f.scrollTop, width: w, height: h, cx: b.left + (b.width - w) / 2, cy: b.top + (b.height - h) / 2, page: window.scrollY}); })()`).then(JSON.parse);
        const r = await rectOf(frame);
        const at = {x: Math.round(r.left + r.width * 0.3), y: Math.round(r.top + Math.min(r.height * 0.3, 150))};
        const before = await state();
        await mouse('mouseMoved', at.x, at.y);
        // Ctrl with the wheel: zoom in at the cursor. The point of the drawing under the cursor stays under it.
        const worldBefore = {x: (at.x - before.cx) / before.width, y: (at.y - before.cy) / before.height};
        await mouse('mouseWheel', at.x, at.y, {deltaX: 0, deltaY: -120, modifiers: 2});
        await until(async () => (await state()).width > before.width * 1.2, `${label}, ${what}: ctrl+wheel zooms`);
        const zoomed = await state();
        const worldAfter = {x: (at.x - zoomed.cx) / zoomed.width, y: (at.y - zoomed.cy) / zoomed.height};
        // The point can only stay where the content is long enough to scroll to it (a short drawing in a taller frame cannot).
        const frameNow = await rectOf(frame);
        const needed = worldBefore.y * zoomed.height - (at.y - frameNow.top), room = zoomed.height - frameNow.height + 2;
        const yMatters = needed >= 0 && needed <= room;
        if (Math.abs(worldAfter.x - worldBefore.x) > 0.02 || (yMatters && Math.abs(worldAfter.y - worldBefore.y) > 0.02)) fail(`${label}, ${what}: the zoom did not keep the point under the cursor (${JSON.stringify(worldBefore)} to ${JSON.stringify(worldAfter)})`);
        else pass(`${label}, ${what}: ctrl+wheel zooms ${(zoomed.width / before.width).toFixed(2)}x around the cursor`);
        if (zoomed.page !== before.page) fail(`${label}, ${what}: the page scrolled while zooming over the drawing`); else pass(`${label}, ${what}: the page did not scroll while zooming`);
        // A drag on empty drawing pans (the scroll offsets move opposite to the drag).
        const p = await state();
        const from = {x: Math.round(r.left + 6), y: Math.round(r.top + 6)};
        await mouse('mouseMoved', from.x, from.y);
        await mouse('mousePressed', from.x, from.y, {button: 'left', buttons: 1, clickCount: 1});
        for (let k = 1; k <= 8; k++) await mouse('mouseMoved', from.x + k * 10, from.y + k * 8, {button: 'left', buttons: 1});
        await mouse('mouseReleased', from.x + 80, from.y + 64, {button: 'left', buttons: 0, clickCount: 1});
        const panned = await state();
        if (panned.left >= p.left && panned.top >= p.top) fail(`${label}, ${what}: a drag did not pan (${JSON.stringify(p)} to ${JSON.stringify(panned)})`); else pass(`${label}, ${what}: a drag pans`);
        // A plain wheel over the drawing scrolls it (pans) and does not zoom.
        await mouse('mouseWheel', at.x, at.y, {deltaX: 0, deltaY: 100, modifiers: 0});
        await until(async () => (await state()).top > panned.top || (await state()).page > panned.page, `${label}, ${what}: a plain wheel scrolls`);
        if (Math.abs((await state()).width - panned.width) > 1) fail(`${label}, ${what}: a plain wheel zoomed`);
        // Safari's pinch events, and the keys with the focus on the drawing.
        const w1 = (await state()).width;
        await evaluate(`(() => { const f = document.querySelector(${JSON.stringify(frame)}); const s = new Event('gesturestart', {cancelable: true}); f.dispatchEvent(s); const c = new Event('gesturechange', {cancelable: true}); c.scale = 1.5; c.clientX = ${at.x}; c.clientY = ${at.y}; f.dispatchEvent(c); })()`);
        const w2 = (await state()).width;
        if (w2 < w1 * 1.3) fail(`${label}, ${what}: gesturechange did not zoom (${w1} to ${w2})`); else pass(`${label}, ${what}: Safari gesture events zoom`);
        await evaluate(`document.querySelector(${JSON.stringify(frame)}).focus()`);
        const key = async k => { await send('Input.dispatchKeyEvent', {type: 'keyDown', key: k, text: k}); await send('Input.dispatchKeyEvent', {type: 'keyUp', key: k}); };
        await key('-');
        const w3 = (await state()).width;
        if (w3 >= w2) fail(`${label}, ${what}: the minus key did not zoom out`); else pass(`${label}, ${what}: the minus key zooms out`);
        const s0 = await state();
        await send('Input.dispatchKeyEvent', {type: 'rawKeyDown', key: 'ArrowRight', code: 'ArrowRight', windowsVirtualKeyCode: 39});
        await send('Input.dispatchKeyEvent', {type: 'keyUp', key: 'ArrowRight', code: 'ArrowRight', windowsVirtualKeyCode: 39});
        if ((await state()).left <= s0.left) fail(`${label}, ${what}: the arrow key did not pan`); else pass(`${label}, ${what}: arrow keys pan`);
        await key('0');
        if (Math.abs((await state()).width - before.width) > 2) fail(`${label}, ${what}: the 0 key did not return to the fitted drawing`);
      };
      for (const view of ['network', 'lineages', 'lenses', 'around']) {
        try {
          await click(`#x-views button[data-view=${view}]`);
          await xReady(`${view}`);
          const status = await xStatus();
          if (/refused|could not/i.test(status)) { fail(`${label}, explorer ${view}: ${status}`); continue; }
          const shapes = await xShapes();
          if (shapes < 10) { fail(`${label}, explorer ${view}: nothing was drawn (${shapes} shapes)`); continue; }
          if (!(await evaluate(`document.getElementById('x-text').textContent.length > 0`))) { fail(`${label}, explorer ${view}: the text view is empty`); continue; }
          pass(`${label}, explorer ${view}: ${shapes} shapes, "${status.slice(0, 60)}..."`);
          // (The metro drawing names a station beside its dot, by design: its labels are not inside boxes.)
          if (view !== 'lineages') await labelsFit(view);
          await highlightFollowsBox(view);
          await shot(`explorer-${view}-${tag}`);
          if (view === 'network') {
            await needContrast(label, '.workaround strong', 'color', '.workaround', 4.5);
            for (const kind of ['', '.k-institution', '.k-award', '.k-field', '.k-work', '.k-discovery']) await needContrast(label, `.swatch${kind}`, 'borderTopColor', '#x-view', 3);
            // An aspect on adds nodes and edges; off takes them away again; every position kept changes what moves; a box can be selected with the keyboard.
            await needEnds('network, advisor and influence');
            const before = await xNodes();
            await click('#x-aspect-workplace'); await xReady('workplace on');
            await needEnds('network, with workplaces');
            const during = await xNodes();
            if (!(during > before)) fail(`${label}, explorer network: switching on "where they worked" changed ${before} boxes to ${during}`);
            else pass(`${label}, explorer network: an aspect on, ${before} to ${during} boxes`);
            await shot(`explorer-network-workplace-${tag}`);
            await click('#x-keep'); await xReady('keep positions');
            await click('#x-aspect-awards'); await xReady('awards on');
            if (!/kept their place/.test(await xStatus()) || !/keeps its room/.test(await xStatus())) fail(`${label}, explorer network: the status does not report the kept positions: ${await xStatus()}`);
            const kept = /Of (\d+) boxes that were on screen before and still are, (\d+) kept/.exec(await xStatus());
            if (!kept || kept[1] !== kept[2]) fail(`${label}, explorer network: with every position kept, ${kept?.[2]} of ${kept?.[1]} boxes stayed`);
            else pass(`${label}, explorer network: every position kept (${kept[2]} of ${kept[1]} boxes stayed)`);
            await click('#x-keep'); await xReady('close the gaps');
            await click('#x-aspect-awards'); await xReady('awards off');
            await click('#x-aspect-workplace'); await xReady('workplace off');
            if ((await xNodes()) !== before) fail(`${label}, explorer network: with every aspect back to its start the drawing has ${await xNodes()} boxes, not ${before}`);
            // A prepared question outlines its answer.
            await evaluate(`(() => { const s = document.getElementById('x-query'); s.value = 'nobel'; s.dispatchEvent(new Event('change')); })()`);
            await until(() => evaluate(`document.querySelectorAll('#x-canvas g.hit').length > 0`), `${label}, explorer network: the question's answer is outlined`);
            pass(`${label}, explorer network: a question outlines ${await evaluate(`document.querySelectorAll('#x-canvas g.hit').length`)} boxes`);
            await evaluate(`(() => { const s = document.getElementById('x-query'); s.value = ''; s.dispatchEvent(new Event('change')); })()`);
            // Keyboard: focus a box, press Enter, the selection shows its relations.
            await evaluate(`document.querySelector('#x-canvas g[data-node-id]').focus()`);
            await send('Input.dispatchKeyEvent', {type: 'keyDown', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13});
            await send('Input.dispatchKeyEvent', {type: 'keyUp', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13});
            await until(() => evaluate(`document.querySelectorAll('#x-detail li').length > 0`), `${label}, explorer network: Enter selects a box`);
            pass(`${label}, explorer network: Enter on a focused box lists its relations`);
            // Deselecting: a drag on the empty background keeps the selection (and the neighbours marked), a click on it clears it, and so does Escape.
            {
              const marked = () => evaluate(`document.querySelectorAll('#x-canvas g.sel, #x-canvas g.near, #x-canvas .sel, #x-canvas .near').length`);
              const nothing = () => evaluate(`/Nothing selected/.test(document.getElementById('x-detail').textContent)`);
              const vr = await rectOf('#x-view');
              const at = {x: Math.round(vr.left + 6), y: Math.round(vr.top + 6)};
              if (!(await marked())) fail(`${label}, explorer network: nothing is marked after the selection`);
              await mouse('mouseMoved', at.x, at.y);
              await mouse('mousePressed', at.x, at.y, {button: 'left', buttons: 1, clickCount: 1});
              for (let k = 1; k <= 6; k++) await mouse('mouseMoved', at.x + k * 8, at.y + k * 6, {button: 'left', buttons: 1});
              await mouse('mouseReleased', at.x + 48, at.y + 36, {button: 'left', buttons: 0, clickCount: 1});
              if (!(await marked()) || (await nothing())) fail(`${label}, explorer network: a drag on the background cleared the selection`);
              else pass(`${label}, explorer network: a drag on the background keeps the selection`);
              await mouse('mousePressed', at.x, at.y, {button: 'left', buttons: 1, clickCount: 1});
              await mouse('mouseReleased', at.x, at.y, {button: 'left', buttons: 0, clickCount: 1});
              await until(async () => (await marked()) === 0 && (await nothing()), `${label}, explorer network: a click on the background clears the selection`);
              pass(`${label}, explorer network: a click on the background clears the selection and the panel says so`);
              await evaluate(`document.querySelector('#x-canvas g[data-node-id]').focus()`);
              await send('Input.dispatchKeyEvent', {type: 'keyDown', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13});
              await send('Input.dispatchKeyEvent', {type: 'keyUp', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13});
              await until(async () => (await marked()) > 0, `${label}, explorer network: selected again`);
              await send('Input.dispatchKeyEvent', {type: 'keyDown', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27});
              await send('Input.dispatchKeyEvent', {type: 'keyUp', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27});
              await until(async () => (await marked()) === 0 && (await nothing()), `${label}, explorer network: Escape clears the selection`);
              pass(`${label}, explorer network: Escape clears the selection`);
            }
            // The popup: focusing a box shows the facts of the data, Escape hides it.
            await evaluate(`document.querySelectorAll('#x-canvas g[data-node-id]')[1].focus()`);
            await until(() => evaluate(`!document.getElementById('x-tip').hidden && /relations? in the data/.test(document.getElementById('x-tip').textContent)`), `${label}, explorer network: a popup on focus`);
            if (!(await evaluate(`document.activeElement.getAttribute('aria-describedby') === 'x-tip'`))) fail(`${label}, explorer network: the focused box does not point to its popup`);
            await send('Input.dispatchKeyEvent', {type: 'keyDown', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27});
            if (!(await evaluate(`document.getElementById('x-tip').hidden`))) fail(`${label}, explorer network: Escape does not hide the popup`);
            else pass(`${label}, explorer network: a popup on focus, hidden by Escape`);
                        // Pan and zoom (the viewer's navigation): ctrl+wheel (a touchpad pinch) zooms at the cursor and the page does not scroll, a drag
            // on empty drawing pans, a plain wheel scrolls the drawing, Safari's gesture events and the keys work.
            await navigationChecks('#x-view', '#x-canvas', 'explorer network');
            // Groupings (containers, swimlanes) and the organic drawing: each draws, and its routes meet its boxes.
            await setValue('x-group', 'employer'); await xReady('grouping as containers');
            if (!(await evaluate(`document.querySelectorAll('#x-canvas rect[data-container-id]').length > 1`))) fail(`${label}, explorer network: no containers drawn`);
            await needEnds('network, grouped as containers');
            await shot(`explorer-network-containers-${tag}`);
            // Relation labels (the engine's edgeLabels) and collapsible groups (the engine's toggle in the worker session).
            await click('#x-labels'); await xReady('relation labels');
            const nLabels = await evaluate(`document.querySelectorAll('#x-canvas [data-label-id]').length`);
            if (nLabels < 10) fail(`${label}, explorer network: ${nLabels} relation labels drawn`); else pass(`${label}, explorer network: ${nLabels} relation labels placed by the engine`);
            await needEnds('network, grouped with labels');
            const header = `#x-canvas text[data-container-id][aria-expanded=true]`;
            const boxesBefore = await evaluate(`document.querySelectorAll('#x-canvas g[data-node-id]').length`);
            await evaluate(`document.querySelector(${JSON.stringify(header)}).focus()`);
            await send('Input.dispatchKeyEvent', {type: 'keyDown', key: ' ', code: 'Space', windowsVirtualKeyCode: 32});
            await send('Input.dispatchKeyEvent', {type: 'keyUp', key: ' ', code: 'Space', windowsVirtualKeyCode: 32});
            await until(() => evaluate(`document.querySelectorAll('#x-canvas g.x-collapsed[aria-expanded=false]').length === 1 && document.getElementById('x-view').getAttribute('aria-busy') === 'false'`), `${label}, explorer network: Space on a group header collapses it`);
            if (!(await evaluate(`document.activeElement?.getAttribute('aria-expanded') === 'false' && /hidden/.test(document.querySelector('#x-canvas g.x-collapsed .x-count').textContent)`))) fail(`${label}, explorer network: a collapsed box lacks focus or its count`);
            await needEnds('network, one group collapsed');
            await send('Input.dispatchKeyEvent', {type: 'keyDown', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13});
            await send('Input.dispatchKeyEvent', {type: 'keyUp', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13});
            await until(() => evaluate(`document.querySelectorAll('#x-canvas g.x-collapsed').length === 0 && document.getElementById('x-view').getAttribute('aria-busy') === 'false'`), `${label}, explorer network: Enter on a collapsed box expands it`);
            if ((await evaluate(`document.querySelectorAll('#x-canvas g[data-node-id]').length`)) !== boxesBefore) fail(`${label}, explorer network: expanding did not bring every box back`);
            await click('#x-collapse-all');
            await until(() => evaluate(`document.querySelectorAll('#x-canvas text[data-container-id][aria-expanded=true]').length === 0 && document.querySelectorAll('#x-canvas g.x-collapsed').length > 5 && document.getElementById('x-view').getAttribute('aria-busy') === 'false'`), `${label}, explorer network: collapse all`);
            await needEnds('network, every group collapsed');
            await shot(`explorer-network-collapsed-${tag}`);
            await click('#x-expand-all');
            await until(() => evaluate(`document.querySelectorAll('#x-canvas g.x-collapsed').length === 0 && document.querySelectorAll(${JSON.stringify(header)}).length > 5 && document.getElementById('x-view').getAttribute('aria-busy') === 'false'`), `${label}, explorer network: expand all`);
            await needEnds('network, every group expanded again');
            await click('#x-labels'); await xReady('labels off');
            // Other aspects' nodes beside a grouping, and a second grouping (nested, outlines, lanes): every route end still touches a box.
            await click('#x-aspect-awards'); await xReady('awards in a grouping');
            if (!/30 award/.test(await xStatus())) fail(`${label}, explorer network: awards on with a grouping show no award nodes: ${await xStatus()}`); else pass(`${label}, explorer network: award nodes beside the groups`);
            await needEnds('network, grouped with award nodes');
            const containersNow = () => evaluate(`document.querySelectorAll('#x-canvas text[data-container-id]').length`);
            const flat = await containersNow();
            await setValue('x-group2', 'field of work'); await xReady('nested second grouping');
            if ((await containersNow()) <= flat) fail(`${label}, explorer network: a nested second grouping adds no containers`); else pass(`${label}, explorer network: nested second grouping, ${await containersNow()} containers (${flat} before)`);
            await needEnds('network, nested second grouping');
            await shot(`explorer-network-nested-${tag}`);
            await setValue('x-group2-as', 'hulls'); await xReady('outlines');
            const hulls = await evaluate(`document.querySelectorAll('#x-canvas [class*=hull]').length`);
            if (hulls < 5 || !/outlines held softly/.test(await xStatus())) fail(`${label}, explorer network: no outlines of the second grouping (${hulls})`); else pass(`${label}, explorer network: ${hulls} outline shapes of the second grouping`);
            await needEnds('network, second grouping as outlines');
            await setValue('x-group2-as', 'lanes'); await xReady('second grouping lanes');
            if ((await evaluate(`document.querySelectorAll('#x-canvas .lw-lane').length`)) < 5) fail(`${label}, explorer network: no lanes for the second grouping`);
            await needEnds('network, second grouping as lanes');
            await setValue('x-group2-as', 'nested'); await setValue('x-group2', ''); await click('#x-aspect-awards'); await xReady('awards off');
            await setValue('x-group-as', 'lanes'); await xReady('grouping as swimlanes');
            if (!(await evaluate(`document.querySelectorAll('#x-canvas .lw-lane').length > 1`))) fail(`${label}, explorer network: no swimlanes drawn`);
            await needEnds('network, grouped as swimlanes');
            await shot(`explorer-network-lanes-${tag}`);
            if (!(await evaluate(`document.getElementById('x-collapse-all').disabled && !document.getElementById('x-lanes-note').hidden`))) fail(`${label}, explorer network: swimlanes offer collapse or lack the note that they cannot`);
            await setValue('x-group', ''); await xReady('no grouping');
            // Organic with a grouping: the engine's overview. Groups present, every edge end inside a box or a disc, collapse works.
            await evaluate(`(() => { const r = document.querySelector('input[name=x-draw][value=organic]'); r.checked = true; r.dispatchEvent(new Event('change')); })()`);
            await setValue('x-group', 'employer'); await xReady('organic grouping');
            if (!/Organic grouping via the overview/.test(await xStatus())) fail(`${label}, explorer network: the status does not say the grouping is the overview: ${await xStatus()}`);
            const orgEnds = () => evaluate(`(() => {
              const c = document.getElementById('x-canvas');
              const inside = (x, y) => [...c.querySelectorAll('rect[data-place]')].some(r => x >= +r.getAttribute('x') - 1 && x <= +r.getAttribute('x') + +r.getAttribute('width') + 1 && y >= +r.getAttribute('y') - 1 && y <= +r.getAttribute('y') + +r.getAttribute('height') + 1)
                || [...c.querySelectorAll('circle')].some(d => Math.hypot(x - +d.getAttribute('cx'), y - +d.getAttribute('cy')) <= +d.getAttribute('r') + 1);
              let bad = 0, total = 0;
              for (const l of c.querySelectorAll('line.x-link')) for (const [x, y] of [[+l.getAttribute('x1'), +l.getAttribute('y1')], [+l.getAttribute('x2'), +l.getAttribute('y2')]]) { total++; if (!inside(x, y)) bad++; }
              return JSON.stringify({bad, total, groups: c.querySelectorAll('circle[stroke-width="3"], g.x-shut circle').length});
            })()`).then(JSON.parse);
            let oe = await orgEnds();
            if (oe.total === 0 || oe.bad > 0 || oe.groups < 5) fail(`${label}, explorer network, organic grouping: ${JSON.stringify(oe)}`); else pass(`${label}, explorer network, organic grouping: ${oe.groups} groups, all ${oe.total} edge ends in a box or disc`);
            await shot(`explorer-network-organic-groups-${tag}`);
            await labelsFit('network, organic grouping'); await highlightFollowsBox('network, organic grouping');
            await click('#x-aspect-awards'); await xReady('awards in the organic grouping');
            if (!/30 nodes of the other aspects/.test(await xStatus())) fail(`${label}, explorer network, organic grouping: no award nodes: ${await xStatus()}`);
            oe = await orgEnds();
            if (oe.bad > 0 || oe.total < 200) fail(`${label}, explorer network, organic grouping with awards: ${JSON.stringify(oe)}`); else pass(`${label}, explorer network, organic grouping with award nodes: all ${oe.total} edge ends in a box or disc`);
            await setValue('x-group2', 'field of work'); await xReady('organic nested');
            const nestedHeaders = await evaluate(`document.querySelectorAll('#x-canvas text.x-header').length`);
            oe = await orgEnds();
            if (nestedHeaders < 100 || oe.bad > 0) fail(`${label}, explorer network, organic nested: ${nestedHeaders} group headers, ${JSON.stringify(oe)}`); else pass(`${label}, explorer network, organic grouping nested: ${nestedHeaders} groups, all ${oe.total} edge ends in a box or disc`);
            await labelsFit('network, organic nested with awards');
            await shot(`explorer-network-organic-nested-${tag}`);
            await setValue('x-group2', ''); await click('#x-aspect-awards'); await xReady('organic awards off');
            await evaluate(`document.querySelector('#x-canvas text.x-header').focus()`);
            await send('Input.dispatchKeyEvent', {type: 'keyDown', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13});
            await send('Input.dispatchKeyEvent', {type: 'keyUp', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13});
            await until(() => evaluate(`document.querySelectorAll('#x-canvas g.x-shut[aria-expanded=false]').length === 1 && document.getElementById('x-view').getAttribute('aria-busy') === 'false'`), `${label}, explorer network: Enter on an overview group header collapses it`);
            await click('#x-collapse-all');
            await until(() => evaluate(`document.querySelectorAll('#x-canvas text.x-header').length === 0 && document.querySelectorAll('#x-canvas g.x-shut').length > 5 && document.getElementById('x-view').getAttribute('aria-busy') === 'false'`), `${label}, explorer network: collapse all (organic)`);
            oe = await orgEnds();
            if (oe.bad > 0) fail(`${label}, explorer network, organic collapsed: ${JSON.stringify(oe)}`); else pass(`${label}, explorer network, organic grouping collapsed: all ${oe.total} edge ends on a disc or box`);
            await shot(`explorer-network-organic-collapsed-${tag}`);
            await click('#x-expand-all');
            await until(() => evaluate(`document.querySelectorAll('#x-canvas g.x-shut').length === 0 && document.getElementById('x-view').getAttribute('aria-busy') === 'false'`), `${label}, explorer network: expand all (organic)`);
            await setValue('x-group', ''); await xReady('organic without grouping');
            await xReady('organic');
            if (!/Organic drawing/.test(await xStatus())) fail(`${label}, explorer network: the status does not say the drawing is organic: ${await xStatus()}`);
            await needEnds('network, organic');
            await shot(`explorer-network-organic-${tag}`);
            await evaluate(`(() => { const r = document.querySelector('input[name=x-draw][value=layered]'); r.checked = true; r.dispatchEvent(new Event('change')); })()`);
            await xReady('layered again');
          }
          if (view === 'lenses') {
            const count = await evaluate(`document.querySelectorAll('#x-controls button').length`);
            for (let k = 0; k < count; k++) {
              await click(`#x-controls button:nth-of-type(${k + 1})`);
              await xReady(`lens ${k}`);
              const s = await xStatus();
              if (/refused|could not/i.test(s) || (await xShapes()) < 20) fail(`${label}, explorer lens ${k}: ${s}`);
              else if (k > 0 && !/stands at/.test(s)) fail(`${label}, explorer lens ${k}: the status does not say where the held person stands: ${s}`);
              else {
                const refs = await evaluate(`document.querySelectorAll('#x-canvas rect.ref').length`);
                pass(`${label}, explorer lens ${k}: ${await xShapes()} shapes, ${refs} references`);
                if (k === 0 && refs < 1) fail(`${label}, explorer lens 0: a person in several groups should have references`);
              }
            }
            await click('#x-controls button:nth-of-type(1)'); await xReady('lens back');
            await evaluate(`document.querySelector('#x-canvas g[role=button]').dispatchEvent(new MouseEvent('click', {bubbles: true}))`);
            await until(() => evaluate(`document.querySelectorAll('#x-canvas rect.sel').length > 0`), `${label}, explorer lens: a person is selected`);
            pass(`${label}, explorer lens: selecting a person marks ${await evaluate(`document.querySelectorAll('#x-canvas rect.sel').length`)} places`);
          }
          if (view === 'around') {
            const before = await xNodes();
            await click('#x-text ul button'); await xReady('open a neighbour');
            const after = await xNodes();
            if (!(after > before)) fail(`${label}, explorer around: opening an open end changed ${before} boxes to ${after}`);
            else pass(`${label}, explorer around: opening an open end, ${before} to ${after} boxes`);
            await shot(`explorer-around-opened-${tag}`);
          }
        } catch (error) {
          fail(`${label}, explorer ${view}: ${error.message}`);
        }
      }
      for (const [i, step] of tour.steps.entries()) {
        const name = `${i + 1} ${step.id}`;
        try {
          await evaluate(`(async () => { document.querySelectorAll('#steps button')[${i}].click(); })()`);
          await until(() => evaluate(`document.getElementById('view').getAttribute('aria-busy') === 'false' && document.getElementById('step-title').textContent === ${JSON.stringify(step.title)} && document.getElementById('summary').textContent.length > 0`),
            `${label}, step ${name}: the result`, 60000);
          const summary = await evaluate(`document.getElementById('summary').textContent`);
          if (/failed|refused by|could not|error/i.test(summary.split(':')[0]) || summary.startsWith('This step failed') || summary.startsWith('The engine refused')) fail(`${label}, step ${name}: ${summary}`);
          else if ((await drawn()) < 3) fail(`${label}, step ${name}: nothing was drawn`);
          else if (!(await evaluate(`document.getElementById('text').textContent.length > 0`))) fail(`${label}, step ${name}: the text view is empty`);
          else pass(`${label}, step ${name}: ${await drawn()} shapes, "${summary.slice(0, 70)}..."`);
          await shot(`walk-${server.name.split(' ')[0].replace('.mjs', '')}-${theme}-step${i + 1}-${step.id}`);
          if (i === 0) await navigationChecks('#view', '#canvas', 'tour drawing');
          // The controls of the step: every lens button, and the drill-down when the step has one.
          if (step.view.type === 'overview') {
            const count = await evaluate(`document.querySelectorAll('#controls button').length`);
            for (let k = 0; k < count; k++) {
              await evaluate(`document.querySelectorAll('#controls button')[${k}].click()`);
              await until(() => evaluate(`document.getElementById('view').getAttribute('aria-busy') === 'false' && document.getElementById('summary').textContent.length > 0`), `${label}, step ${name}: lens ${k}`);
              const s = await evaluate(`document.getElementById('summary').textContent`);
              if (s.startsWith('The engine refused') || (await drawn()) < 3) fail(`${label}, step ${name}, lens ${k}: ${s}`);
            }
            if (step.view.expandable) {
              const before = await evaluate(`document.querySelectorAll('#canvas circle').length`);
              await evaluate(`document.querySelector('#text ul button')?.click()`);
              await until(() => evaluate(`document.getElementById('summary').textContent.startsWith('Showing') && document.getElementById('view').getAttribute('aria-busy') === 'false'`), `${label}, step ${name}: drill-down`);
              const after = await evaluate(`document.querySelectorAll('#canvas circle').length`);
              if (after === before) fail(`${label}, step ${name}: opening a container changed nothing (${before} discs)`);
              else pass(`${label}, step ${name}: drill-down ${before} to ${after} discs`);
              await shot(`walk-${server.name.split(' ')[0].replace('.mjs', '')}-${theme}-step${i + 1}-${step.id}-opened`);
            }
          }
        } catch (error) {
          fail(`${label}, step ${name}: ${error.message}`);
        }
      }
      // The toggle: flips the theme, remembers it, and the step on screen is drawn again in the new theme.
      const other = theme === 'light' ? 'dark' : 'light';
      await evaluate(`document.getElementById('theme-toggle').click()`);
      const toggled = JSON.parse(await evaluate(`JSON.stringify({theme: document.documentElement.dataset.theme, stored: localStorage.getItem('arqlet-demo-theme'), canvas: document.getElementById('canvas').children.length})`));
      if (toggled.theme !== other || toggled.stored !== other) fail(`${label}: the toggle gave ${JSON.stringify(toggled)}, expected ${other}`);
      else if (toggled.canvas < 3) fail(`${label}: the drawing was lost on a theme change`);
      else pass(`${label}: the toggle switches to ${other} and remembers it`);
      await shot(`walk-${server.name.split(' ')[0].replace('.mjs', '')}-${theme}-toggled-to-${other}`);
      await evaluate(`localStorage.removeItem('arqlet-demo-theme')`);
      await shot(`walk-${server.name.split(' ')[0].replace('.mjs', '')}-${theme}-final`);
      const unique = [...new Set(problems)];
      if (unique.length) unique.forEach(p => fail(`${label}: ${p}`)); else pass(`${label}: no console error, failed request or CSP violation`);
    }
  }
  page.close();
} finally {
  closeAll();
}
if (failures.length) { console.log(`${failures.length} check(s) failed`); process.exit(1); }
console.log('browser walk passed');
