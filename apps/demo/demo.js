// The demo page (ADR 0047). Browser only: the engine runs in a worker as WebAssembly; the tour is data (tour.json).
// Rendering uses @arqlet/viewer's SVG renderer (copied beside this file by build.mjs); the small UI below is written for this page
// and, where it takes a pattern from apps/playground, says so. Provisional.
import {renderSvg} from './vendor/viewer/svg.js';
import {bindNavigation} from './vendor/viewer/navigation.js';
import {STYLE_PRESETS} from './vendor/viewer/style.js';
import {overviewModel, nameOf, clusterColour} from './vendor/viewer/overview.js';
import {runRequests, checkStep} from './tour.js';
import {run} from './engine-host.js';

const $ = id => document.getElementById(id);
const SVG = 'http://www.w3.org/2000/svg';
const GITHUB = 'https://github.com/intentweave/arqlet/blob/main/';

const [meta, tour, datasets] = await Promise.all(['meta.json', 'tour.json', 'datasets.json'].map(f => fetch(f).then(r => r.json())));
const graphs = new Map();
const graphOf = async record => {
  if (!graphs.has(record.id)) {
    const response = await fetch(`data/${record.file}`).catch(() => {
      throw Error(`the dataset file data/${record.file} could not be fetched: is the server that serves this page still running?`);
    });
    if (!response.ok) throw Error(`the dataset file data/${record.file} could not be loaded (HTTP ${response.status})`);
    graphs.set(record.id, await response.json());
  }
  return graphs.get(record.id);
};

const el = (tag, props = {}, ...children) => {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) k === 'text' ? e.textContent = v : e.setAttribute(k, v);
  e.append(...children);
  return e;
};
const svgEl = (tag, attrs = {}, text) => {
  const e = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  if (text !== undefined) e.textContent = text;
  return e;
};
const isDark = () => document.documentElement.dataset.theme === 'dark';
const bytes = n => `${(n / 1e6).toFixed(1)} MB`;

$('engine-version').textContent = `${meta.engineVersion} (this page is pinned to that release)`;
$('module-name').textContent = meta.module;
$('module-size').textContent = `${bytes(meta.rawBytes)} raw, ${bytes(meta.gzipBytes)} gzip`;

// --- The tour -------------------------------------------------------------------------------------------------------------
let current = -1;
// A newer step or view overtakes an older computation; its answer is dropped, never drawn (the project's stale-result rule).
let token = 0;
let answers = [];
let choice = 0;
let opened = [];
// What is on screen, to draw it again when the theme changes (a failed or computing step has nothing to redraw).
let drawn = null;

const list = $('steps');
tour.steps.forEach((step, i) => {
  const button = el('button', {type: 'button', text: `${i + 1}. ${step.title}`});
  button.addEventListener('click', () => show(i));
  list.append(el('li', {}, button));
});

async function show(i) {
  if (i < 0 || i >= tour.steps.length) return;
  const mine = ++token;
  current = i; choice = 0; opened = [];
  const step = tour.steps[i];
  history.replaceState(null, '', `#${step.id}`);
  [...list.querySelectorAll('button')].forEach((b, k) => k === i ? b.setAttribute('aria-current', 'step') : b.removeAttribute('aria-current'));
  $('step-title').textContent = step.title;
  $('step-badge').hidden = !step.provisional;
  $('caption').textContent = step.caption;
  $('limits').textContent = `Limits: ${step.limits}`;
  $('doc').replaceChildren('Defined in ', el('a', {href: GITHUB + step.doc, text: step.doc}), step.provisional ? ' (provisional, opt-in).' : '.');
  $('prev').disabled = i === 0;
  $('next').disabled = i === tour.steps.length - 1;
  const record = datasets.find(d => d.id === step.dataset);
  showDataset(record);
  setBusy(true, 'Computing in the engine worker.');
  clearView();
  let got, failed;
  try {
    got = await runRequests(run, step, await graphOf(record));
    failed = checkStep(step, got);
  } catch (error) {
    failed = [`the step could not run: ${error?.message ?? error}`];
  }
  if (mine !== token) return;
  setBusy(false);
  if (failed.length) {
    $('summary').textContent = `This step failed: ${failed[0]}`;
    $('step-title').focus({preventScroll: true});
    return;
  }
  answers = got;
  await draw(step, record);
  $('step-title').focus({preventScroll: true});
}

// A step that failed, or one still computing, shows no drawing of an earlier step.
function clearView() {
  resetZoom();
  drawn = null;
  $('canvas').replaceChildren();
  $('canvas').removeAttribute('viewBox');
  $('controls').replaceChildren();
  $('text').replaceChildren();
}

function setBusy(busy, message = '') {
  $('view').setAttribute('aria-busy', String(busy));
  $('summary').textContent = message;
}

function showDataset(record) {
  const rows = [['Name', record.title], ['Kind', record.origin === 'generated' ? 'Generated (synthetic), seeded' : 'Hand-authored'],
    ['Source', record.source], ['Licence', record.licence], ['In the file', `${record.nodes.toLocaleString('en')} nodes, ${record.edges.toLocaleString('en')} edges`],
    ['SHA-256', record.sha256.slice(0, 16) + '...'], ['Note', record.note]];
  $('dataset').replaceChildren(...rows.flatMap(([k, v]) => [el('dt', {text: k}), el('dd', {text: v})]));
}

async function draw(step, record) {
  if (drawn?.step !== step) resetZoom();
  drawn = {step, record};
  const view = step.view;
  const controls = $('controls');
  controls.replaceChildren();
  if (view.type === 'scene') drawScene(step, view, record);
  else await drawOverview(step, view, record);
  fitCanvas();
}
// The fitted drawing gets the width its content has (the page's max-height may letterbox it in a wider box), so that a zoom around the cursor is exact.
function fitCanvas() {
  const c = $('canvas');
  if (zoom !== 1 || !c.viewBox.baseVal?.height) return;
  c.style.removeProperty('width');
  const b = c.getBoundingClientRect(), vb = c.viewBox.baseVal;
  c.style.width = `${Math.round(Math.min(b.width, b.height * vb.width / vb.height))}px`;
}

// --- A scene (import, edit) ----------------------------------------------------------------------------------------
function drawScene(step, view, record) {
  const scene = answers[view.scene].scene;
  const canvas = $('canvas');
  renderSvg(canvas, scene, {document, style: isDark() ? undefined : STYLE_PRESETS.light});
  canvas.removeAttribute('width'); canvas.removeAttribute('height');
  canvas.setAttribute('aria-label', `${step.title}: ${scene.nodes.length} boxes and ${scene.routes.length} edges`);
  const parts = [`Showing ${scene.nodes.length} of ${record.nodes + (view.before === undefined ? 0 : 1)} nodes in the bounded view.`];
  const text = $('text');
  text.replaceChildren();
  if (view.before !== undefined) {
    const before = new Map(answers[view.before].scene.nodes.map(n => [n.id, n]));
    const same = scene.nodes.filter(n => { const b = before.get(n.id); return b && b.x === n.x && b.y === n.y && b.width === n.width && b.height === n.height; }).length;
    parts.push(`${same} of ${before.size} boxes that existed before the edit kept their position and size (the edit made revision ${answers[view.scene - 1].snapshot.revision}).`);
    const refused = answers[view.refused];
    parts.push(`A second edit made on the old revision was ${refused.ok ? 'applied (unexpected)' : 'refused, not applied silently'}: ${refused.error ?? ''}`);
  }
  $('summary').textContent = parts.join(' ');
  text.append(el('p', {text: `Boxes (${scene.nodes.length}): ${scene.nodes.map(n => n.label ?? n.id).join(', ')}.`}),
    el('p', {text: `Edges (${scene.routes.length}, direction as in the data): ${scene.routes.map(r => `${r.source} to ${r.target}`).join('; ')}.`}));
}
// --- An overview with lenses and drill-down (copied in shape from apps/playground/overview.js's disc picture, as plain SVG) ---
async function drawOverview(step, view, record) {
  const controls = $('controls');
  const alternatives = [...view.alternatives];
  const buttons = alternatives.map((alt, k) => {
    const b = el('button', {type: 'button', text: alt.label, 'aria-pressed': String(k === choice)});
    b.addEventListener('click', () => { choice = k; opened = []; draw(step, record); });
    return b;
  });
  controls.replaceChildren(...buttons);
  let overview = answers[alternatives[Math.max(choice, 0)].request].overview;
  if (view.expandable && opened.length) {
    const mine = ++token;
    setBusy(true, 'Opening in the engine worker.');
    const graph = await graphOf(record);
    const answer = await run({...step.requests[view.expandable.request], graph, expand: opened});
    if (mine !== token) return;
    setBusy(false);
    if (!answer.ok) { $('summary').textContent = `The engine refused: ${answer.error}`; return; }
    overview = answer.overview;
  }
  const model = overviewModel(overview);
  const canvas = $('canvas');
  const R = overview.rootRadius * 1.04;
  canvas.replaceChildren();
  canvas.setAttribute('viewBox', `${-R} ${-R} ${2 * R} ${2 * R}`);
  canvas.removeAttribute('width'); canvas.removeAttribute('height');
  canvas.setAttribute('aria-label', `${step.title}: ${overview.ids.length} discs`);
  const collapsed = new Map((overview.cut?.collapsed ?? []).map((index, k) => [index, overview.cut.hidden[k]]));
  const colour = (i, alpha) => { const [r, g, b] = clusterColour(Math.max(0, model.tops.indexOf(model.cluster[i]))); return `rgba(${Math.round(r * 255)},${Math.round(g * 255)},${Math.round(b * 255)},${alpha})`; };
  const order = [...overview.ids.keys()].sort((a, b) => model.depth[a] - model.depth[b]);
  for (const i of order) {
    const leaf = model.children[i].length === 0;
    const open = view.expandable && collapsed.has(i);
    const disc = svgEl('circle', {cx: overview.x[i], cy: overview.y[i], r: overview.r[i], fill: colour(i, leaf ? 0.8 : 0.16),
      stroke: colour(i, 0.9), 'stroke-width': R / 600, class: open ? 'disc open' : 'disc'});
    disc.append(svgEl('title', {}, `${nameOf(model, i)}${collapsed.has(i) ? ` (${collapsed.get(i)} more inside)` : ''}`));
    if (open) disc.addEventListener('click', () => openCluster(step, view, record, overview.ids[i]));
    canvas.append(disc);
  }
  const edges = svgEl('g', {class: 'overview-edges', 'stroke-width': R / 900, fill: 'none'});
  for (let k = 0; k + 1 < overview.edges.length; k += 2) {
    const a = overview.edges[k], b = overview.edges[k + 1];
    if (a !== b) edges.append(svgEl('line', {x1: overview.x[a], y1: overview.y[a], x2: overview.x[b], y2: overview.y[b]}));
  }
  canvas.append(edges);
  const labelled = order.filter(i => model.depth[i] === 0 || collapsed.has(i)).slice(0, 40);
  for (const i of labelled) canvas.append(svgEl('text', {x: overview.x[i], y: overview.y[i], 'text-anchor': 'middle', 'font-size': R / 40, class: 'overview-label', 'pointer-events': 'none'},
    nameOf(model, i) + (collapsed.has(i) ? ` +${collapsed.get(i)}` : '')));
  const stats = overview.stats;
  $('summary').textContent = `Showing ${stats.nodes} of ${record.nodes.toLocaleString('en')} nodes (the node budget of the request); ${stats.containers} containers, ${stats.communities} communities, ${stats.edges} edges between the shown discs.${view.expandable ? ' Click a disc with a count, or use the buttons below, to open it.' : ''}`;
  const text = $('text');
  text.replaceChildren();
  if (view.expandable) {
    text.append(el('p', {text: 'Containers you can open (the engine closes others to stay within the budget):'}));
    const ul = el('ul');
    for (const [i, hidden] of collapsed) {
      const b = el('button', {type: 'button', text: `Open ${nameOf(model, i)} (${hidden} inside)`});
      b.addEventListener('click', () => openCluster(step, view, record, overview.ids[i]));
      ul.append(el('li', {}, b));
    }
    text.append(ul);
    if (opened.length) {
      const reset = el('button', {type: 'button', text: 'Close all again'});
      reset.addEventListener('click', () => { opened = []; draw(step, record); });
      text.append(reset);
    }
  }
  text.append(el('p', {text: `Discs (${overview.ids.length}): ${overview.ids.slice(0, 60).join(', ')}${overview.ids.length > 60 ? ', ...' : ''}.`}));
}
function openCluster(step, view, record, id) {
  if (!opened.includes(id)) opened = [...opened, id];
  choice = -1;
  draw(step, record);
}

document.addEventListener('themechange', () => { if (drawn) draw(drawn.step, drawn.record); });

// --- Pan and zoom of the drawing: the viewer's `bindNavigation` on the scrolling frame (drag pans off a focusable box, ctrl or meta with the
// wheel or a pinch zooms at the cursor, a plain wheel scrolls, Safari gestures, keys +, -, 0 and arrows). The drawing's width is its fitted
// width times the zoom; a new drawing starts fitted.
let zoom = 1, fitted = 0;
function resetZoom() {
  zoom = 1;
  const c = $('canvas');
  c.style.removeProperty('width'); c.style.removeProperty('max-width'); c.style.removeProperty('max-height');
  $('view').style.removeProperty('height');
}
bindNavigation($('view'), () => zoom, value => {
  const c = $('canvas');
  const frame = $('view');
  // A frame that grows with the drawing cannot scroll to keep a point in place: a zoomed drawing gets a frame of fixed height.
  if (zoom === 1) { fitted = c.getBoundingClientRect().width; frame.style.height = `${Math.round(Math.max(frame.offsetHeight, Math.min(innerHeight * 0.55, 480)))}px`; }
  zoom = value;
  if (zoom === 1) { resetZoom(); fitCanvas(); frame.style.removeProperty('height'); return; }
  c.style.maxWidth = 'none'; c.style.maxHeight = 'none'; c.style.width = `${Math.round(fitted * zoom)}px`;
}, {wheel: 'modifier', limits: [1, 6], keys: true, gestures: true, skip: t => { const f = t.closest?.('[tabindex], [role=button], a, button'); return !!f && f !== $('view'); }});

// --- Navigation: buttons and arrow keys ----------------------------------------------------------------------------------
$('prev').addEventListener('click', () => show(current - 1));
$('next').addEventListener('click', () => show(current + 1));
document.addEventListener('keydown', event => {
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  // Only from the page itself, the tour navigation or the pager: not inside the drawing or the text list, which own their keys.
  const t = event.target;
  if (t !== document.body && !t.closest?.('nav, .pager, .stage-head')) return;
  if (event.key === 'ArrowRight') { event.preventDefault(); show(current + 1); }
  if (event.key === 'ArrowLeft') { event.preventDefault(); show(current - 1); }
});
const first = tour.steps.findIndex(s => s.id === location.hash.slice(1));
show(first < 0 ? 0 : first);
