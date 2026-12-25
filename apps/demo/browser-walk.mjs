#!/usr/bin/env node
// Browser walk of the demo page (ADR 0047, section 7): opens the built folder in a real headless Chrome through the DevTools
// protocol (the client of apps/playground/browser-checks, no npm dependency), once under `serve.mjs` and once under a plain
// static server (`python3 -m http.server`), in both themes, and walks every tour step. It fails on any console error or warning,
// uncaught exception, CSP violation, failed or 4xx/5xx request, on a step whose result area says it failed or whose drawing is
// empty, and when a step's controls (lens buttons, drill-down) do not work. Screenshots go to $OUT when it is set.
// The try-it page is walked by tryit-walk.mjs, once per server.
// usage: node apps/demo/browser-walk.mjs      (CHROME=path to the browser when it is not found)
import {spawn} from 'node:child_process';
import {existsSync, mkdirSync, mkdtempSync, readdirSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {connect} from '../playground/browser-checks/cdp.mjs';
import {walkTryIt} from './tryit-walk.mjs';
import {walkExplorer} from './explorer-walk.mjs';
import {walkSections} from './scroll-walk.mjs';
import {FOOTER_LINKS} from './check-links.mjs';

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
// WALK_PORT moves the walk's two servers (and Chrome's debugging port) when another walk's servers still hold the default ports.
const base = Number(process.env.WALK_PORT ?? 8771);
const servers = [
  {name: 'serve.mjs', port: base, command: ['node', [join(here, 'serve.mjs'), String(base)]]},
  // The standard library's static server, with a listen backlog of 128: its default of 5 resets connections when the page asks for its twenty
  // modules at once (found in #1058 on a loaded machine; a host with a real web server has no such limit).
  {name: 'python http.server', port: base + 1, command: ['python3', ['-c', `import functools, http.server, sys
class S(http.server.ThreadingHTTPServer): request_queue_size = 128
S(('127.0.0.1', int(sys.argv[2])), functools.partial(http.server.SimpleHTTPRequestHandler, directory=sys.argv[1])).serve_forever()`, dist, String(base + 1)]]},
].slice(0, process.env.WALK_FAST ? 1 : 2); // WALK_FAST=1: one server, light theme, while developing
const debugPort = base + 620;
const chrome = spawn(chromePath, ['--headless=new', `--remote-debugging-port=${debugPort}`, `--user-data-dir=${mkdtempSync(join(tmpdir(), 'demo-walk-'))}`,
  '--window-size=1400,1000', '--no-first-run', '--enable-unsafe-swiftshader', 'about:blank'], {stdio: ['ignore', 'ignore', 'inherit']});
const started = servers.map(s => spawn(s.command[0], s.command[1], {stdio: 'ignore'}));
const closeAll = () => { chrome.kill(); started.forEach(p => p.kill()); };
process.on('exit', closeAll);

try {
  await until(async () => (await fetch(`http://127.0.0.1:${debugPort}/json/list`)).ok, 'Chrome');
  for (const s of servers) await until(async () => (await fetch(`http://127.0.0.1:${s.port}/`)).ok, s.name);
  const page = await connect(debugPort);
  const {send, evaluate} = page;
  let problems = [];
  // Every URL the page asks for, over the whole walk: the privacy note says all of them are the page's own (#1211).
  const requested = new Set();
  page.ws.addEventListener('message', event => {
    const msg = JSON.parse(event.data), p = msg.params;
    if (msg.method === 'Network.requestWillBeSent') requested.add(p.request.url);
    if (msg.method === 'Runtime.exceptionThrown') problems.push(`exception: ${p.exceptionDetails.exception?.description ?? p.exceptionDetails.text}`);
    if (msg.method === 'Runtime.consoleAPICalled' && (p.type === 'error' || p.type === 'warning')) problems.push(`console.${p.type}: ${p.args.map(a => a.value ?? a.description).join(' ')}`);
    // A GPU driver's performance notes (software GL on CI: "GPU stall due to ReadPixels") are not faults of the page.
    if (msg.method === 'Log.entryAdded' && (p.entry.level === 'error' || p.entry.level === 'warning') && !/GL Driver Message \([^)]*, Performance,/.test(p.entry.text)) problems.push(`log ${p.entry.level}: ${p.entry.text} ${p.entry.url ?? ''}`);
    if (msg.method === 'Network.loadingFailed' && !p.canceled) problems.push(`request failed: ${p.errorText} ${p.blockedReason ?? ''} (${p.requestId})`);
    if (msg.method === 'Network.responseReceived' && p.response.status >= 400) problems.push(`HTTP ${p.response.status}: ${p.response.url}`);
  });
  for (const domain of ['Runtime', 'Page', 'Log', 'Network']) await send(`${domain}.enable`);
  await send('Emulation.setDeviceMetricsOverride', {width: 1400, height: 1000, deviceScaleFactor: 1, mobile: false});
  const shot = async name => {
    if (!out) return;
    const {data} = await send('Page.captureScreenshot', {format: 'png', captureBeyondViewport: !process.env.SHOT_VIEWPORT});
    writeFileSync(join(out, `${name}.png`), Buffer.from(data, 'base64'));
  };
  // Contrast (WCAG ratio) between a colour property of an element and the background colour of another, as the browser computes them.
  const contrast = (selector, property, backgroundSelector) => evaluate(`(() => {
    const parse = c => { const m = /rgba?\\(([^)]+)\\)/.exec(c) ?? /color\\(srgb ([^)]+)\\)/.exec(c); const v = m[1].split(/[ ,\\/]+/).map(Number); return m[0].startsWith('color(') ? v.slice(0, 3).map(x => x * 255) : v.slice(0, 3); };
    const lum = c => { const [r, g, b] = c.map(x => { x /= 255; return x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
    const fg = parse(getComputedStyle(document.querySelector(${JSON.stringify(selector)}))[${JSON.stringify(property)}]);
    const at = document.querySelector(${JSON.stringify(selector)}); const bg = parse(getComputedStyle(at.closest('[data-tone]') ?? document.querySelector(${JSON.stringify(backgroundSelector)})).backgroundColor);
    const [a, b] = [lum(fg), lum(bg)].sort((x, y) => y - x);
    return (a + 0.05) / (b + 0.05);
  })()`);
  const needContrast = async (label, selector, property, backgroundSelector, least) => {
    const ratio = await contrast(selector, property, backgroundSelector);
    if (ratio < least) fail(`${label}: contrast of ${selector} (${property}) is ${ratio.toFixed(2)}, below ${least}`);
  };

  for (const server of servers) {
    for (const theme of process.env.WALK_FAST ? ['light'] : ['light', 'dark']) {
      const label = `${server.name}, ${theme}`;
      problems = [];
      await send('Emulation.setEmulatedMedia', {features: [{name: 'prefers-color-scheme', value: theme}]});
      await send('Page.navigate', {url: `http://127.0.0.1:${server.port}/`});
      await until(async () => evaluate(`document.readyState === 'complete' && document.documentElement.dataset.ready === 'true' && document.querySelectorAll('#x-views button').length > 0`), `${label}: the page loads`);
      // The intro and the hero image: present, drawn by the engine, with alt text; the theme follows the setting.
      const intro = await evaluate(`JSON.stringify({theme: document.documentElement.dataset.theme, hero: [...document.querySelectorAll('#hero svg.hero-svg')].filter(v => v.getClientRects().length).map(v => ({sheet: v.dataset.sheet, drawn: v.querySelectorAll('polyline').length, nodes: v.querySelectorAll('g[data-node-id]').length})),
        title: document.querySelector('#hero svg title')?.textContent ?? '', caption: document.querySelector('#top figcaption')?.textContent.length ?? 0, items: document.querySelectorAll('#capabilities li').length,
        links: [...document.querySelectorAll('#capabilities a')].length})`);
      const info = JSON.parse(intro);
      if (info.theme !== theme) fail(`${label}: the page shows the ${info.theme} theme, the system asks for ${theme}`);
      const [hero, ...extra] = info.hero;
      if (!hero || extra.length) fail(`${label}: ${info.hero.length} hero drawings are visible, one expected`);
      else if (hero.sheet !== (theme === 'dark' ? 'volt' : 'signal')) fail(`${label}: the hero shows the sheet ${hero.sheet}`);
      else if (hero.drawn < 74 || hero.nodes < 40) fail(`${label}: the hero image has ${hero.drawn} routes and ${hero.nodes} boxes`); else if (!info.title || !info.caption) fail(`${label}: the hero image has no alt text or caption`);
      else if (info.items < 6 || info.links < 6) fail(`${label}: the intro lists ${info.items} capabilities with ${info.links} links`);
      else pass(`${label}: hero image (${hero.sheet} sheet, ${hero.drawn} routes, ${hero.nodes} boxes, alt text, caption) and intro (${info.items} capabilities)`);
      await shot(`walk-${server.name.split(' ')[0].replace('.mjs', '')}-${theme}-top`);
      await needContrast(label, 'body', 'color', 'body', 4.5);
      await needContrast(label, '#about .note', 'color', 'body', 4.5);
      await needContrast(label, '.badge', 'color', 'body', 4.5);
      await needContrast(label, '#top figcaption', 'color', 'body', 4.5);
      await needContrast(label, '.beat .caption', 'color', 'body', 4.5);
      // The sections: each loaded by its fragment, its beats scrolled through, the requests counted at the worker.
      try {
        await walkSections({base: `http://127.0.0.1:${server.port}`, tour, send, evaluate, until, fail, pass, label: `${label}, sections`, shot: name => shot(`walk-${server.name.split(' ')[0].replace('.mjs', '')}-${theme}-${name}`)});
      } catch (error) {
        fail(`${label}, sections: ${error.message}`);
      }
      await send('Page.navigate', {url: `http://127.0.0.1:${server.port}/`});
      await until(() => evaluate(`document.documentElement.dataset.ready === 'true' && document.querySelectorAll('#x-views button').length > 0`), `${label}: the page loads again`, 60000);
      // Keyboard order: Tab reaches the skip list, then (further on) a beat button and the graphic of a section.
      {
        await evaluate(`scrollTo(0, 0); document.activeElement?.blur()`);
        const tabs = async (test, most) => { for (let k = 0; k < most; k++) { await send('Input.dispatchKeyEvent', {type: 'keyDown', key: 'Tab', code: 'Tab', windowsVirtualKeyCode: 9}); await send('Input.dispatchKeyEvent', {type: 'keyUp', key: 'Tab', code: 'Tab', windowsVirtualKeyCode: 9}); if (await evaluate(test)) return k + 1; } return 0; };
        const skip = await tabs(`!!document.activeElement.closest('#skip')`, 8);
        const beat = skip && await tabs(`document.activeElement.matches('.beat-nav button')`, 40);
        const graphic = beat && await tabs(`document.activeElement.matches('.stage svg')`, 40);
        if (!skip || !beat || !graphic) fail(`${label}: Tab does not reach the skip list (${skip}), a beat button (${beat}) and a graphic (${graphic}) in that order`);
        else pass(`${label}: Tab reaches the skip list, a beat button and a graphic in that order`);
        await evaluate(`document.activeElement.blur(); scrollTo(0, 0)`);
      }
      // The explorer (#706, taken over in #1058): its four views and controls.
      try {
        await walkExplorer({send, evaluate, until, fail, pass, label: `${label}, explorer`, shot: name => shot(`walk-${server.name.split(' ')[0].replace('.mjs', '')}-${theme}-${name}`)});
      } catch (error) {
        fail(`${label}, explorer: ${error.message}`);
      }
      // The toggle: flips the theme, remembers it, and the step on screen is drawn again in the new theme.
      const other = theme === 'light' ? 'dark' : 'light';
      await evaluate(`document.getElementById('theme-toggle').click()`);
      const toggled = JSON.parse(await evaluate(`JSON.stringify({theme: document.documentElement.dataset.theme, stored: localStorage.getItem('arqlet-demo-theme'), canvas: document.getElementById('x-canvas').children.length})`));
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
  // The second pass of the sections: prefers-reduced-motion emulated (no interpolation of the camera, cross-fades are cuts).
  for (const server of servers) {
    await send('Emulation.setEmulatedMedia', {features: [{name: 'prefers-color-scheme', value: 'light'}, {name: 'prefers-reduced-motion', value: 'reduce'}]});
    problems = [];
    const label = `${server.name}, reduced motion`;
    try {
      await walkSections({base: `http://127.0.0.1:${server.port}`, tour, send, evaluate, until, fail, pass, label, reduced: true, shot: () => {}});
    } catch (error) {
      fail(`${label}: ${error.message}`);
    }
    const unique = [...new Set(problems)];
    if (unique.length) unique.forEach(p => fail(`${label}: ${p}`)); else pass(`${label}: no console error, failed request or CSP violation`);
    await send('Emulation.setEmulatedMedia', {features: [{name: 'prefers-color-scheme', value: 'light'}, {name: 'prefers-reduced-motion', value: 'no-preference'}]});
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
  // Every page (#1211): the footer shows the links to the imprint (not followed: no request leaves this machine) and to the privacy
  // note; then what the privacy
  // note says about the browser's storage, after everything above was walked.
  for (const server of servers) {
    const label = `${server.name}, footer`;
    problems = [];
    try {
      for (const file of readdirSync(dist).filter(f => f.endsWith('.html')).sort()) {
        const url = `http://127.0.0.1:${server.port}/${file}`;
        await send('Page.navigate', {url});
        await until(() => evaluate(`location.href.split('#')[0] === ${JSON.stringify(url)} && document.readyState === 'complete'`), `${label}: ${file} loads`);
        const bad = JSON.parse(await evaluate(`(async () => { const bad = [];
          for (const name of ${JSON.stringify(FOOTER_LINKS)}) {
            const a = document.querySelector('footer a[href="' + name + '"]');
            if (!a || !a.getClientRects().length) bad.push(name);
          }
          return JSON.stringify(bad); })()`));
        if (bad.length) fail(`${label}: ${file} shows no footer link to ${bad.join(', ')}`); else pass(`${label}: ${file} links the imprint and the privacy note`);
      }
      const stored = JSON.parse(await evaluate(`(async () => JSON.stringify({cookie: document.cookie, local: Object.keys(localStorage).filter(k => k !== 'arqlet-demo-theme'),
        session: sessionStorage.length, databases: (await indexedDB.databases()).length, caches: (await caches.keys()).length,
        workers: (await navigator.serviceWorker.getRegistrations()).length}))()`));
      if (stored.cookie || stored.local.length || stored.session || stored.databases || stored.caches || stored.workers) fail(`${label}: the page stored something the privacy note does not name: ${JSON.stringify(stored)}`);
      else pass(`${label}: no cookie and no storage beyond the theme choice`);
    } catch (error) {
      fail(`${label}: ${error.message}`);
    }
    const unique = [...new Set(problems)];
    if (unique.length) unique.forEach(p => fail(`${label}: ${p}`));
  }
  const own = new Set(servers.map(s => `http://127.0.0.1:${s.port}`));
  const foreign = [...requested].filter(u => /^(https?|wss?):/.test(u) && !own.has(new URL(u).origin));
  if (foreign.length) foreign.forEach(u => fail(`a request to another origin: ${u}`)); else pass(`${requested.size} distinct URLs requested by the page, none of another origin`);
  page.close();
} finally {
  closeAll();
}
if (failures.length) { console.log(`${failures.length} check(s) failed`); process.exit(1); }
console.log('browser walk passed');
