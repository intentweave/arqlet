// The demo page (ADR 0047, section 9): one page the visitor scrolls through. Browser only: the engine runs in one worker as WebAssembly
// (engine-host.js); the sections are data (tour.json). Section 0 is a static drawing made at build time; sections 1 to 7 are stories
// (story.js: beats, requests, camera) driven by the scroll controller (scroll.js); the explorer (explorer.js) is a tool, not scroll-driven.
// Position is the state: nothing here calls the engine on a scroll event. Provisional.
import {run, openSession} from './engine-host.js';
import {createScrollController, cameraAt, boundsOf, fitAspect, cameraMoved, viewBoxOf} from './scroll.js';
import {buildSection, createStory} from './story.js';
import {createGalaxyStory} from './galaxy.js';
import {createForceStory} from './force.js';
import {makeLook} from './look.js';
import {CANDIDATE_SHEETS, MONO_LIGHT, MONO_DARK} from './vendor/viewer/style.js';

const $ = id => document.getElementById(id);
const bytes = n => `${(n / 1e6).toFixed(1)} MB`;
const reducedQuery = matchMedia('(prefers-reduced-motion: reduce)');
const reduced = () => reducedQuery.matches;

const [meta, tour, datasets] = await Promise.all(['meta.json', 'tour.json', 'datasets.json'].map(f => fetch(f).then(r => r.json())));
const graphs = new Map();
const graphOf = async record => {
  if (!graphs.has(record.id)) {
    const response = await fetch(`data/${record.file}`).catch(() => {
      throw Error(`the dataset file data/${record.file} could not be fetched: is the server that serves this page still running?`);
    });
    if (!response.ok) throw Error(`the dataset file data/${record.file} could not be loaded (HTTP ${response.status})`);
    graphs.set(record.id, response.json());
  }
  return graphs.get(record.id);
};

$('engine-version').textContent = `${meta.engineVersion} (this page is pinned to that release)`;
$('module-name').textContent = meta.module;
$('module-size').textContent = `${bytes(meta.rawBytes)} raw, ${bytes(meta.gzipBytes)} gzip`;

// --- The sections ---------------------------------------------------------------------------------------------------------
const host = $('sections');
// The look (look.js, ADR 0047 section 9.8): the sections alternate in tone down the page, each with a sheet of the viewer.
const order = ['top', 'about', ...tour.steps.map(s => s.id), 'explorer'];
const look = makeLook({order, sheets: {...CANDIDATE_SHEETS, monoLight: MONO_LIGHT, monoDark: MONO_DARK}});
const stories = tour.steps.map((step, i) => {
  const record = datasets.find(d => d.id === step.dataset);
  const built = buildSection(step, i, record);
  host.append(built.section);
  return ({galaxy: createGalaxyStory, force: createForceStory}[step.view?.type] ?? createStory)({step, record, graph: () => graphOf(record), engine: {run, openSession}, reduced, built, look});
});

// Section 0: the shared object, a static drawing (one per sheet; the css shows the one of the tone). Its camera goes from the whole
// drawing to the group Orders.
const top = (() => {
  const section = $('top'), stage = section.querySelector('.stage'), svgs = [...section.querySelectorAll('svg.hero-svg')];
  const beats = [...section.querySelectorAll('.beat')];
  let frames = null, applied = null, position = 0;
  const frame = () => {
    const svg = svgs.find(s => s.getClientRects().length);
    if (frames || !svg) return frames;
    const vb = svg.viewBox.baseVal;
    const whole = {x: vb.x, y: vb.y, width: vb.width, height: vb.height};
    const orders = svg.querySelector('[data-container-id="orders"]');
    let box = null;
    try { const b = orders?.getBBox(); box = b && b.width + b.height > 0 ? {x: b.x, y: b.y, width: b.width, height: b.height} : null; } catch { /* not rendered yet */ }
    const aspect = svg.getBoundingClientRect().width / Math.max(1, svg.getBoundingClientRect().height) || 1.5;
    const near = box ? fitAspect(boundsOf([box], 0.12, 10), aspect) : null;
    frames = [whole, near ?? whole];
    stage.dataset.camera = viewBoxOf(whole);
    return frames;
  };
  const onPosition = p => {
    position = p;
    const k = frame();
    if (!k) return;
    const box = cameraAt(k, p, {reduced: reduced()});
    if (cameraMoved(applied, box)) { applied = box; for (const svg of svgs) svg.setAttribute('viewBox', viewBoxOf(box)); stage.dataset.camera = viewBoxOf(box); }
  };
  return {id: 'top', element: section, beats, onPosition, onBeat: b => { stage.dataset.beat = String(b); }, warm() {}, release() {}, get position() { return position; }};
})();

const all = [top, ...stories];
const explorer = $('explorer');
explorer.dataset.section = 'explorer';
// Tones and colours on the sections; the header goes with the first section and the footer takes the tone after the last. They change
// with the page's light/dark choice (which tone the first section has), without a request.
const applyLook = () => look.apply({...Object.fromEntries(order.map(id => [id, $(id)])), header: document.querySelector('header'), footer: document.querySelector('footer')},
  {header: ['top', false], footer: ['explorer', true]});
applyLook();
document.addEventListener('themechange', applyLook);

// --- Skip list and beat buttons --------------------------------------------------------------------------------------------
const list = $('section-list');
const names = [['top', 'The object'], ...tour.steps.map(s => [s.id, s.title]), ['explorer', 'Explore Wikidata']];
for (const [id, name] of names) { const a = document.createElement('a'); a.href = `#${id}`; a.textContent = name; const li = document.createElement('li'); li.append(a); list.append(li); }
const behavior = () => reduced() ? 'auto' : 'smooth';
const headingOf = id => $(id)?.querySelector('h2');
function go(sectionId, beat) {
  const at = all.findIndex(s => s.id === sectionId);
  if (beat < 0) { const prev = all[at - 1]; return prev ? go(prev.id, prev.beats.length - 1) : window.scrollTo({top: 0, behavior: behavior()}); }
  if (beat >= all[at].beats.length) { const next = all[at + 1]; return next ? go(next.id, 0) : $('explorer').scrollIntoView({behavior: behavior(), block: 'start'}); }
  all[at].beats[beat].scrollIntoView({behavior: behavior(), block: 'center'});
}
for (const s of all) for (const [k, article] of s.beats.entries()) {
  for (const b of article.querySelectorAll('[data-go]')) b.addEventListener('click', () => go(s.id, k + (b.dataset.go === 'next' ? 1 : -1)));
}

// --- The controller ------------------------------------------------------------------------------------------------------------
const byId = new Map(all.map(s => [s.id, s]));
let settledSection = null, settleTimer = 0;
function currentSection() {
  const line = innerHeight / 2;
  for (const s of [...all, {id: 'explorer', element: explorer}]) { const r = s.element.getBoundingClientRect(); if (r.top <= line && r.bottom > line) return s.id; }
  return null;
}
const controller = createScrollController({
  sections: all.map(s => ({id: s.id, element: s.element, beats: s.beats, onBeat: (b, p) => s.onBeat(b, p), onPosition: p => s.onPosition(p)})),
  reducedMotion: reduced,
  onNear: (id, near) => { const s = byId.get(id); near ? s.warm() : s.release(); },
});
// The section the page rests on goes into the address (no history entry, not on every scroll) and onto the body for the tests.
function settle() {
  const id = currentSection();
  document.body.dataset.section = id ?? '';
  if (id && id !== settledSection) { settledSection = id; history.replaceState(null, '', `#${id}`); }
}
addEventListener('scroll', () => { clearTimeout(settleTimer); settleTimer = setTimeout(settle, 200); }, {passive: true});
// Reduced motion changes how the camera moves at once.
reducedQuery.addEventListener?.('change', () => controller.refresh());
document.addEventListener('themechange', () => controller.refresh());

// A fragment link or a reload goes to the section start; the state follows from the position once the page has settled.
async function toFragment() {
  const id = decodeURIComponent(location.hash.slice(1));
  const target = id && $(id);
  if (!target) return;
  const at = all.findIndex(s => s.id === id);
  (at >= 0 ? headingOf(id) : target).scrollIntoView({block: 'start', behavior: 'instant'});
  controller.refresh();
}
addEventListener('hashchange', toFragment);
await toFragment();
settleTimer = setTimeout(settle, 200);
document.documentElement.dataset.ready = 'true';
