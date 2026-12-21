#!/usr/bin/env node
// Browser walk of the demo page (ADR 0047, section 7): opens the built folder in a real headless Chrome through the DevTools
// protocol (the client of apps/playground/browser-checks, no npm dependency), once under `serve.mjs` and once under a plain
// static server (`python3 -m http.server`), in both themes, and walks every tour step. It fails on any console error or warning,
// uncaught exception, CSP violation, failed or 4xx/5xx request, on a step whose result area says it failed or whose drawing is
// empty, and when a step's controls (lens buttons, drill-down) do not work. Screenshots go to $OUT when it is set.
// The try-it page is walked by tryit-walk.mjs, once per server.
// usage: node apps/demo/browser-walk.mjs      (CHROME=path to the browser when it is not found)
import {spawn} from 'node:child_process';
import {existsSync, mkdirSync, mkdtempSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {connect} from '../playground/browser-checks/cdp.mjs';
import {walkTryIt} from './tryit-walk.mjs';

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
      await until(async () => evaluate(`document.readyState === 'complete' && document.querySelectorAll('#steps button').length > 0`), `${label}: the page loads`);
      // The intro and the hero image: present, drawn by the engine, with alt text; the theme follows the setting.
      const intro = await evaluate(`JSON.stringify({theme: document.documentElement.dataset.theme, hero: document.querySelectorAll('#hero svg.hero-svg path, #hero svg.hero-svg line, #hero svg.hero-svg polyline').length,
        title: document.querySelector('#hero svg title')?.textContent ?? '', caption: document.querySelector('#hero figcaption')?.textContent.length ?? 0, items: document.querySelectorAll('#capabilities li').length,
        links: [...document.querySelectorAll('#capabilities a')].length})`);
      const info = JSON.parse(intro);
      if (info.theme !== theme) fail(`${label}: the page shows the ${info.theme} theme, the system asks for ${theme}`);
      if (info.hero < 5) fail(`${label}: the hero image has ${info.hero} lines`); else if (!info.title || !info.caption) fail(`${label}: the hero image has no alt text or caption`);
      else if (info.items < 6 || info.links < 6) fail(`${label}: the intro lists ${info.items} capabilities with ${info.links} links`);
      else pass(`${label}: hero image (${info.hero} lines, alt text, caption) and intro (${info.items} capabilities)`);
      await shot(`walk-${server.name.split(' ')[0].replace('.mjs', '')}-${theme}-top`);
      await needContrast(label, 'body', 'color', 'body', 4.5);
      await needContrast(label, '#about .note', 'color', 'body', 4.5);
      await needContrast(label, '.badge', 'color', '#stage', 4.5);
      await needContrast(label, '#hero figcaption', 'color', 'body', 4.5);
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
          if (step.view.type === 'scope') {
            await needContrast(label, '#canvas .scope-label', 'fill', '#view', 4.5);
            await needContrast(label, '#canvas .scope-edge', 'stroke', '#view', 3);
            await needContrast(label, '#canvas .scope-stub', 'stroke', '#view', 3);
          }
          // Hover path (#984): the pointer over a box that has an edge lights it and what comes before and after it, in the real
          // browser (and under the page's content security policy: a violation is a problem above); leaving takes it away.
          if (step.view.type === 'scene') {
            const hover = JSON.parse(await evaluate(`(() => {
              const canvas = document.getElementById('canvas');
              const g = [...canvas.querySelectorAll('g[data-node-id]')][0];
              if (!g) return JSON.stringify({skipped: true});
              g.dispatchEvent(new PointerEvent('pointerenter'));
              const lit = canvas.querySelectorAll('.lw-hp-node').length, on = canvas.classList.contains('lw-hp-on');
              const dimmed = [...canvas.querySelectorAll('g[data-node-id]:not(.lw-hp-node)')].map(n => getComputedStyle(n).opacity);
              g.dispatchEvent(new PointerEvent('pointerleave'));
              return JSON.stringify({lit, on, dimmed: dimmed.every(o => Number(o) < 0.5), left: !canvas.classList.contains('lw-hp-on') && canvas.querySelectorAll('.lw-hp-node, .lw-hp-marker, .lw-hp-ring').length === 0});
            })()`));
            if (hover.skipped) pass(`${label}, step ${name}: hover path skipped (no box)`);
            else if (!hover.on || hover.lit < 1) fail(`${label}, step ${name}: hovering a box lit ${hover.lit} boxes`);
            else if (!hover.dimmed) fail(`${label}, step ${name}: the boxes off the path are not dimmed`);
            else if (!hover.left) fail(`${label}, step ${name}: leaving a box left the path drawn`);
            else pass(`${label}, step ${name}: hover path lit ${hover.lit} boxes and left clean`);
          }
          // The controls of the step: every lens button, and the drill-down when the step has one.
          if (step.view.type === 'overview') {
            const count = await evaluate(`document.querySelectorAll('#controls button').length`);
            for (let k = 0; k < count; k++) {
              await evaluate(`document.querySelectorAll('#controls button')[${k}].click()`);
              await until(() => evaluate(`document.getElementById('view').getAttribute('aria-busy') === 'false' && document.getElementById('summary').textContent.length > 0`), `${label}, step ${name}: lens ${k}`);
              const s = await evaluate(`document.getElementById('summary').textContent`);
              if (s.startsWith('The engine refused') || (await drawn()) < 3) fail(`${label}, step ${name}, lens ${k}: ${s}`);
            }
            if (step.view.subgraph) {
              // A lens from a query (follow-up of #608): the last lens clicked is the bounded one; its summary names the limit, and the seed query is listed.
              const s = await evaluate(`document.getElementById('summary').textContent`);
              const t = await evaluate(`document.getElementById('text').textContent`);
              if (!/lens expression selected \d+ of [\d,]+ nodes/.test(s) || !/stopped at its limit of 30/.test(s)) fail(`${label}, step ${name}: the lens summary is "${s}"`);
              else if (!/Seed query: MATCH/.test(t)) fail(`${label}, step ${name}: the seed query is not shown`);
              else pass(`${label}, step ${name}: lens from a query, bounded at 30`);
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
  // The try-it page (#986), once per server.
  for (const server of servers) {
    await send('Emulation.setEmulatedMedia', {features: [{name: 'prefers-color-scheme', value: 'light'}]});
    const label = `${server.name}, try-it`;
    const tag = server.name.split(' ')[0].replace('.mjs', '');
    try {
      await walkTryIt({base: `http://127.0.0.1:${server.port}`, send, evaluate, until, fail, pass, label, shot: name => shot(`walk-${tag}-${name}`),
        takeProblems: () => { const taken = problems; problems = []; return taken; }});
    } catch (error) {
      fail(`${label}: ${error.message}`);
    }
  }
  page.close();
} finally {
  closeAll();
}
if (failures.length) { console.log(`${failures.length} check(s) failed`); process.exit(1); }
console.log('browser walk passed');
