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
            // The popup: focusing a box shows the facts of the data, Escape hides it.
            await evaluate(`document.querySelectorAll('#x-canvas g[data-node-id]')[1].focus()`);
            await until(() => evaluate(`!document.getElementById('x-tip').hidden && /relations? in the data/.test(document.getElementById('x-tip').textContent)`), `${label}, explorer network: a popup on focus`);
            if (!(await evaluate(`document.activeElement.getAttribute('aria-describedby') === 'x-tip'`))) fail(`${label}, explorer network: the focused box does not point to its popup`);
            await send('Input.dispatchKeyEvent', {type: 'keyDown', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27});
            if (!(await evaluate(`document.getElementById('x-tip').hidden`))) fail(`${label}, explorer network: Escape does not hide the popup`);
            else pass(`${label}, explorer network: a popup on focus, hidden by Escape`);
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
