// The demo page (ADR 0047). Browser only: the engine runs in a worker as WebAssembly; the tour is data (tour.json).
// Rendering uses @arqlet/viewer's SVG renderer (copied beside this file by build.mjs); the small UI below is written for this page
// and, where it takes a pattern from apps/playground, says so. Provisional.
import {createEngineWorker} from './vendor/engine-client/engine.js';
import {renderSvg} from './vendor/viewer/svg.js';
import {hoverPath, markHoverPath} from './vendor/viewer/hover-path.js';
import {STYLE_PRESETS} from './vendor/viewer/style.js';
import {overviewModel, nameOf, clusterColour} from './vendor/viewer/overview.js';
import {runStep, checkStep, scopeModel} from './tour.js';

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

// A session of the worker holds a graph between requests (the steps that say `"session": true`).
const openSession = async () => {
  const opened = await new Promise(settle => {
    const requestId = ++nextId;
    waiting.set(requestId, settle);
    worker.postMessage({requestId, session: 'open'});
  });
  if (!opened.ok) throw Error(opened.error ?? 'The engine worker could not open a session');
  const send = message => new Promise(settle => {
    const requestId = ++nextId;
    waiting.set(requestId, settle);
    worker.postMessage({requestId, session: opened.session, ...message});
  });
  return {run: request => send({request}), close: () => send({close: true})};
};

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
    got = await runStep({run, openSession}, step, await graphOf(record));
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
  drawn = {step, record};
  const view = step.view;
  const controls = $('controls');
  controls.replaceChildren();
  if (view.type === 'scene') drawScene(step, view, record);
  else if (view.type === 'overview') await drawOverview(step, view, record);
  else drawScope(step, view, record);
}

// --- A scene (import, edit, query) ----------------------------------------------------------------------------------------
let clearHover = null;
function drawScene(step, view, record) {
  const scene = answers[view.scene].scene;
  const canvas = $('canvas');
  // Hover path (#984, stage 1): what comes before and after the box or line under the pointer, from this scene alone.
  clearHover?.(); clearHover = null; canvas.classList.remove('lw-hp-on');
  const onHover = target => {
    clearHover?.(); clearHover = null;
    const path = target && hoverPath(scene, target);
    if (path) clearHover = markHoverPath(canvas, scene, path, {document, colour: isDark() ? '#ffc861' : '#d98a00', inject: false});
  };
  renderSvg(canvas, scene, {document, style: isDark() ? undefined : STYLE_PRESETS.light, onHover});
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
  const sub = view.subgraph ? overview.subgraph : null;
  $('summary').textContent = sub ? `The lens expression selected ${sub.members} of ${record.nodes.toLocaleString('en')} nodes and the ${sub.edges} edges among them${sub.bound?.reached ? `; the expansion stopped at its limit of ${sub.bound.limit} added nodes (${sub.bound.left} candidates were left out)` : ''}. The graph stayed in the engine session between the two requests.` : `Showing ${stats.nodes} of ${record.nodes.toLocaleString('en')} nodes (the node budget of the request); ${stats.containers} containers, ${stats.communities} communities, ${stats.edges} edges between the shown discs.${view.expandable ? ' Click a disc with a count, or use the buttons below, to open it.' : ''}`;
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
  if (sub) text.append(el('p', {text: `Seed query: ${step.requests[0].lenses[step.requests[Math.max(choice, 0)].lens].subgraph.seeds.query}`}),
    el('p', {text: `Expansion: ${JSON.stringify(step.requests[Math.max(choice, 0)].lenses[step.requests[Math.max(choice, 0)].lens].subgraph.expand)}`}));
  text.append(el('p', {text: `Discs (${overview.ids.length}): ${overview.ids.slice(0, 60).join(', ')}${overview.ids.length > 60 ? ', ...' : ''}.`}));
}
function openCluster(step, view, record, id) {
  if (!opened.includes(id)) opened = [...opened, id];
  choice = -1;
  draw(step, record);
}

// --- A scope (partial graph) ----------------------------------------------------------------------------------------------
// Members on an inner ring, stubs on an outer ring; every edge is drawn between its real ends (solid inside the scope, dashed
// across the frontier), with its direction. The text list below names the same things (scopeModel in tour.js).
function drawScope(step, view, record) {
  const a = answers[view.answer];
  const m = scopeModel(a);
  const canvas = $('canvas');
  canvas.replaceChildren();
  canvas.setAttribute('viewBox', '-330 -250 660 500');
  canvas.setAttribute('aria-label', `${step.title}: ${m.members.length} members and ${m.stubs.length} stubs`);
  const defs = svgEl('defs');
  const marker = svgEl('marker', {id: 'arrow', viewBox: '0 0 10 10', refX: 9, refY: 5, markerWidth: 8, markerHeight: 8, orient: 'auto-start-reverse'});
  marker.append(svgEl('path', {d: 'M 0 0 L 10 5 L 0 10 z', class: 'scope-arrow'}));
  defs.append(marker);
  canvas.append(defs);
  const at = new Map();
  const ring = (ids, radius, phase) => ids.forEach((id, k) => { const t = phase + 2 * Math.PI * k / ids.length; at.set(id, [radius * Math.cos(t), radius * Math.sin(t)]); });
  ring(m.members, 110, -Math.PI / 2);
  ring(m.stubs, 215, -Math.PI / 2 + Math.PI / m.stubs.length);
  const line = (source, target, dashed) => {
    const [x1, y1] = at.get(source), [x2, y2] = at.get(target);
    const d = Math.hypot(x2 - x1, y2 - y1) || 1, k = 30 / d;
    canvas.append(svgEl('line', {x1: x1 + (x2 - x1) * k, y1: y1 + (y2 - y1) * k, x2: x2 - (x2 - x1) * k, y2: y2 - (y2 - y1) * k, class: 'scope-edge',
      'stroke-width': 1.5, 'marker-end': 'url(#arrow)', ...(dashed ? {'stroke-dasharray': '5 4'} : {})}));
  };
  for (const e of m.inner) if (e.source !== e.target) line(e.source, e.target, false);
  for (const e of m.across) line(e.source, e.target, true);
  const box = (id, stub) => {
    const [x, y] = at.get(id);
    canvas.append(svgEl('rect', {x: x - 52, y: y - 15, width: 104, height: 30, rx: 6, class: stub ? 'scope-stub' : 'scope-member', ...(stub ? {'stroke-dasharray': '5 4'} : {})}));
    canvas.append(svgEl('text', {x, y: y + 5, 'text-anchor': 'middle', 'font-size': 13, class: 'scope-label'}, id));
  };
  m.stubs.forEach(id => box(id, true));
  m.members.forEach(id => box(id, false));
  $('summary').textContent = `The scope holds ${m.members.length} nodes after ${a.rounds} rounds of demand. It is ${a.completeness.complete ? 'complete' : 'not complete'}: ${m.stubs.length} stubs at the frontier (dashed boxes), ${m.across.length} edges cross it (dashed lines).`;
  $('text').replaceChildren(el('p', {text: `Anchor: ${step.requests[view.answer].scope.anchors[0]}, one hop.`}),
    el('p', {text: `Members (${m.members.length}): ${m.members.join(', ')}.`}),
    el('p', {text: `Edges inside the scope: ${m.inner.map(e => `${e.source} to ${e.target}`).join('; ')}.`}),
    el('p', {text: `Stubs (${m.stubs.length}): ${m.stubs.join(', ')}.`}),
    el('p', {text: `Edges across the frontier: ${m.across.map(b => `${b.source} to ${b.target}`).join('; ')}.`}));
}

document.addEventListener('themechange', () => { if (drawn) draw(drawn.step, drawn.record); });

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
