// The demo page (ADR 0047). Browser only: the engine runs in a worker as WebAssembly; the tour is data (tour.json).
// Rendering uses @arqlet/viewer's SVG renderer (copied beside this file by build.mjs); the small UI below is written for this page
// and, where it takes a pattern from apps/playground, says so. Provisional.
import {createEngineWorker} from './vendor/engine-client/engine.js';
import {renderSvg} from './vendor/viewer/svg.js';
import {overviewModel, nameOf, clusterColour} from './vendor/viewer/overview.js';
import {runRequests, checkStep} from './tour.js';

const $ = id => document.getElementById(id);
const SVG = 'http://www.w3.org/2000/svg';
const GITHUB = 'https://github.com/intentweave/arqlet/blob/main/';

// The engine in a worker: one request in flight at a time is enough here; answers are matched by id.
const worker = createEngineWorker({query: true});
let nextId = 0;
const waiting = new Map();
worker.onmessage = ({data}) => {
  const {requestId, ...answer} = data;
  waiting.get(requestId)?.(answer);
  waiting.delete(requestId);
};
worker.onerror = event => {
  for (const settle of waiting.values()) settle({ok: false, error: event.message ?? 'The engine worker failed'});
  waiting.clear();
};
const run = request => new Promise(settle => {
  const requestId = ++nextId;
  waiting.set(requestId, settle);
  worker.postMessage({requestId, request});
});

const [meta, tour, datasets] = await Promise.all(['meta.json', 'tour.json', 'datasets.json'].map(f => fetch(f).then(r => r.json())));
const graphs = new Map();
const graphOf = async record => {
  if (!graphs.has(record.id)) graphs.set(record.id, await fetch(`data/${record.file}`).then(r => r.json()));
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
  const graph = await graphOf(record);
  const got = await runRequests(run, step, graph);
  if (mine !== token) return;
  const failed = checkStep(step, got);
  setBusy(false);
  if (failed.length) { $('summary').textContent = `The engine answered, but a check failed: ${failed[0]}`; $('text').replaceChildren(); return; }
  answers = got;
  await draw(step, record);
  $('step-title').focus({preventScroll: true});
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
  const view = step.view;
  const controls = $('controls');
  controls.replaceChildren();
  if (view.type === 'scene') drawScene(step, view, record);
  else if (view.type === 'overview') await drawOverview(step, view, record);
  else drawScope(step, view, record);
}

// --- A scene (import, edit, query) ----------------------------------------------------------------------------------------
function drawScene(step, view, record) {
  const scene = answers[view.scene].scene;
  const canvas = $('canvas');
  renderSvg(canvas, scene, {document});
  canvas.removeAttribute('width'); canvas.removeAttribute('height');
  canvas.setAttribute('aria-label', `${step.title}: ${scene.nodes.length} boxes and ${scene.routes.length} edges`);
  const hits = view.highlight === undefined ? [] : Object.values(answers[view.highlight].shown?.nodes ?? {}).filter(Boolean);
  for (const id of hits) canvas.querySelector(`g[data-node-id="${CSS.escape(id)}"]`)?.classList.add('hit');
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
  if (view.highlight !== undefined) {
    const q = answers[view.highlight];
    parts.push(`The query returned ${q.rowCount} rows; ${hits.length} nodes are highlighted.`);
    text.append(el('p', {text: `Query: ${step.requests[view.highlight].query}`}), table(q.columns, q.rows.map(r => r.map(cell))));
  }
  $('summary').textContent = parts.join(' ');
  text.append(el('p', {text: `Boxes (${scene.nodes.length}): ${scene.nodes.map(n => n.label ?? n.id).join(', ')}.`}),
    el('p', {text: `Edges (${scene.routes.length}, direction as in the data): ${scene.routes.map(r => `${r.source} to ${r.target}`).join('; ')}.`}));
}
const cell = value => value === null || typeof value !== 'object' ? String(value) : (value.id ?? JSON.stringify(value));
function table(columns, rows) {
  return el('table', {}, el('thead', {}, el('tr', {}, ...columns.map(c => el('th', {text: c})))),
    el('tbody', {}, ...rows.map(r => el('tr', {}, ...r.map(c => el('td', {text: c}))))));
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
  const edges = svgEl('g', {stroke: 'rgba(255,255,255,0.18)', 'stroke-width': R / 900, fill: 'none'});
  for (let k = 0; k + 1 < overview.edges.length; k += 2) {
    const a = overview.edges[k], b = overview.edges[k + 1];
    if (a !== b) edges.append(svgEl('line', {x1: overview.x[a], y1: overview.y[a], x2: overview.x[b], y2: overview.y[b]}));
  }
  canvas.append(edges);
  const labelled = order.filter(i => model.depth[i] === 0 || collapsed.has(i)).slice(0, 40);
  for (const i of labelled) canvas.append(svgEl('text', {x: overview.x[i], y: overview.y[i], 'text-anchor': 'middle', 'font-size': R / 40, fill: '#e8edf4', 'pointer-events': 'none'},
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

// --- A scope (partial graph) ----------------------------------------------------------------------------------------------
function drawScope(step, view, record) {
  const a = answers[view.answer];
  const canvas = $('canvas');
  canvas.replaceChildren();
  canvas.setAttribute('viewBox', '0 0 560 220');
  canvas.setAttribute('aria-label', `${step.title}: ${Array.isArray(a.graph?.nodes) ? a.graph.nodes.length : a.graph?.nodes} nodes in scope`);
  const anchor = step.requests[view.answer].scope.anchors[0];
  const stubs = a.stubs.map(s => s.id);
  const put = (label, x, y, kind) => {
    canvas.append(svgEl('rect', {x: x - 55, y: y - 16, width: 110, height: 32, rx: 6, fill: kind === 'stub' ? 'none' : '#2b3a4f', stroke: kind === 'stub' ? '#aab4c3' : '#8cc4ff', 'stroke-dasharray': kind === 'stub' ? '5 4' : '0'}));
    canvas.append(svgEl('text', {x, y: y + 5, 'text-anchor': 'middle', 'font-size': 13, fill: '#e8edf4'}, label));
  };
  put(anchor, 280, 110, 'member');
  stubs.slice(0, 8).forEach((id, k) => { const x = 70 + (k % 4) * 140, y = k < 4 ? 30 : 190; put(id, x, y, 'stub'); canvas.append(svgEl('line', {x1: 280, y1: 110, x2: x, y2: y + (k < 4 ? 16 : -16), stroke: '#8a95a5', 'stroke-dasharray': '3 3'})); });
  $('summary').textContent = `The scope holds ${Array.isArray(a.graph?.nodes) ? a.graph.nodes.length : a.graph?.nodes} nodes after ${a.rounds} rounds of demand. It is ${a.completeness.complete ? 'complete' : 'not complete'}: ${a.stubs.length} stubs at the frontier (dashed), ${a.boundary.length} edges cross it.`;
  const text = $('text');
  text.replaceChildren(el('p', {text: `Anchor: ${anchor}, one hop.`}), el('p', {text: `Stubs: ${stubs.join(', ')}.`}),
    el('p', {text: `Edges across the frontier: ${a.boundary.map(b => `${b.source} to ${b.target}`).join('; ')}.`}));
}

// --- Navigation: buttons and arrow keys ----------------------------------------------------------------------------------
$('prev').addEventListener('click', () => show(current - 1));
$('next').addEventListener('click', () => show(current + 1));
document.addEventListener('keydown', event => {
  if (event.altKey || event.ctrlKey || event.metaKey || event.target.closest?.('input, textarea, select')) return;
  if (event.key === 'ArrowRight') { event.preventDefault(); show(current + 1); }
  if (event.key === 'ArrowLeft') { event.preventDefault(); show(current - 1); }
});
const first = tour.steps.findIndex(s => s.id === location.hash.slice(1));
show(first < 0 ? 0 : first);
