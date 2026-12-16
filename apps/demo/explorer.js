// The explorer at the top of the demo page (ADR 0047, section 9): the Wikidata extract of apps/demo/data, in four views. Every view
// is an answer of the engine, which runs in a worker (engine-host.js): a layered scene whose aspects are switched with `filter`, a
// metro drawing of the advisor lines, lenses as an overview with multiple membership, and a partial graph around one person.
// Nothing is placed by this file: it sends requests (explorer-model.js), draws the geometry that comes back with
// @arqlet/viewer's SVG renderer (or, for the overview, one circle or box per answer entry), and keeps the state of the controls.
// Where the engine cannot do what a view needs, GAPS.md says so and the page labels the workaround. Provisional.
import {renderSvg} from './vendor/viewer/svg.js';
import {run, openSession} from './engine-host.js';
import {bindNavigation} from './vendor/viewer/navigation.js';
import {hideSet, importRequest, filterRequest, lineageImport, lensRequest, aroundRequest, groupedImport, organicImport, edgeLabelSpecs, organicGroupIds, organicGroupRequest} from './explorer-model.js';
import {networkSheet, metroSheet, nodeFill, nodeStroke, edgeStroke, NODE_KINDS} from './explorer-style.js';

const $ = id => document.getElementById(id);
const SVG = 'http://www.w3.org/2000/svg';
const GITHUB = 'https://github.com/intentweave/arqlet/blob/main/';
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

const [config, datasets] = await Promise.all(['explorer.json', 'datasets.json'].map(f => fetch(f).then(r => r.json())));
const record = datasets.find(d => d.id === config.dataset);
const graph = await fetch(`data/${record.file}`).then(r => {
  if (!r.ok) throw Error(`the dataset file data/${record.file} could not be loaded (HTTP ${r.status})`);
  return r.json();
});
const years = await fetch(`data/${datasets.find(d => d.id === `${config.dataset}-years`).file}`).then(r => {
  if (!r.ok) throw Error(`the years file could not be loaded (HTTP ${r.status})`);
  return r.json();
});
const nodeById = new Map(graph.nodes.map(n => [n.id, n]));
const edgeById = new Map(graph.edges.map(e => [e.id, e]));
const people = graph.nodes.filter(n => n.kind === 'person');
// The facts of a box, from the file the page holds (counted by the page; the engine's `query` gives the relations in the panel): what
// the popup and the panel say. Only data of the extract and of the years file; nothing is added.
const incident = new Map();
for (const e of graph.edges) for (const id of [e.source, e.target]) incident.set(id, [...(incident.get(id) ?? []), e]);
function facts(id) {
  const n = nodeById.get(id);
  const edges = incident.get(id) ?? [];
  const perKind = new Map();
  for (const e of edges) perKind.set(e.kind, (perKind.get(e.kind) ?? 0) + 1);
  const of = kind => edges.filter(e => e.kind === kind && e.source === id).map(e => nodeById.get(e.target)?.label).filter(Boolean);
  const lines = [];
  if (n.kind === 'person') {
    const b = years.born[id], d = years.died[id];
    lines.push(b === undefined && d === undefined ? 'Years: none in the data' : `${b ?? '?'} to ${d ?? (b !== undefined ? 'living or unknown' : '?')}`);
    const f = of('field of work');
    if (f.length) lines.push(`Field: ${f.join(', ')}`);
  } else lines.push(`A ${n.kind}`);
  lines.push(`${edges.length} relation${edges.length === 1 ? '' : 's'} in the data${perKind.size ? `: ${[...perKind].map(([k, c]) => `${c} ${k}`).join(', ')}` : ''}`);
  return {title: n.label, kind: n.kind, lines};
}
const labelOf = id => nodeById.get(id)?.label ?? id;

// --- State ---------------------------------------------------------------------------------------------------------------
const state = {
  view: 'network',
  on: new Set(config.aspects.filter(a => a.on).map(a => a.id)),
  draw: 'layered',      // network: `layered` or `organic` (the engine's force-directed strategy)
  group: '',            // network: the relation (a lens relation) that groups the people, '' for none
  groupAs: 'containers', // network: `containers` or `lanes` (swimlanes)
  group2: '',            // network: a second grouping (a relation) or ''
  group2As: 'nested',    // network: `nested` (inside the first), `hulls` (second dimension, held softly) or `lanes`
  labels: false,         // network: the relation's name on every edge (the engine's `edgeLabels`)
  keep: false,           // network: keep the positions (what is hidden keeps its room) or close the gaps (the layout runs again)
  lens: 0,               // lenses: the index in config.lenses
  hold: 'q40904',        // lenses: the person that keeps its place when the lens changes ('' for none)
  anchor: config.around.anchor, hops: config.around.hops,   // around
  selected: null,        // a node id (a person, or an institution and so on)
  query: null,           // the id of the prepared query whose result is highlighted
  zoom: 1,
};
let token = 0;           // a newer request overtakes an older one; its answer is dropped, never drawn
let drawn = null;        // what the canvas shows, to mark it again after a selection

// --- The base: the whole extract imported once ----------------------------------------------------------------------------
let basePromise;
const base = () => basePromise ??= run(importRequest(graph));
const groupedBases = new Map();   // one import of the whole extract per grouping (the memberships are part of the graph)
// The second grouping of the state: nested only with containers first (nested lanes do not exist), and only nested in the organic drawing.
function secondOf() {
  if (state.group === '' || state.group2 === '' || state.group2 === state.group) return undefined;
  const mode = state.draw === 'organic' || (state.groupAs === 'lanes' && state.group2As === 'nested') ? (state.draw === 'organic' ? 'nested' : 'hulls') : state.group2As;
  return {relation: state.group2, mode};
}
const secondKey = second => second ? `${second.relation}:${second.mode}` : '-';
const groupedBase = (relation, as, labels, second) => { const key = `${relation}|${as}|${labels}|${secondKey(second)}`; if (!groupedBases.has(key)) groupedBases.set(key, run(groupedImport(graph, relation, as, labels && edgeLabels(), second))); return groupedBases.get(key); };
// The sizes of the edge labels: the engine reserves room for them in the layout, so they are measured in the font the viewer draws them in.
const measureContext = document.createElement('canvas').getContext('2d');
let labelSpecs = null;
function edgeLabels() {
  measureContext.font = `12px ${getComputedStyle($('x-canvas')).fontFamily}`;
  return labelSpecs ??= edgeLabelSpecs(graph, text => measureContext.measureText(text).width);
}
// The text of a box in the overview drawings is 13 px in the page's font: its width is measured on a canvas and sent to the engine, which sizes the box.
const boxContext = document.createElement('canvas').getContext('2d');
function measureBoxLabel(text) {
  boxContext.font = `13px ${getComputedStyle($('x-canvas')).fontFamily}`;
  return boxContext.measureText(text).width;
}
// A label that still does not fit its box (a reference, which the engine does not size by its label) is cut with an ellipsis; the full name is the box's title.
function fitLabel(text, width) {
  if (measureBoxLabel(text) <= width) return text;
  let lo = 0, hi = text.length;
  while (lo < hi) { const mid = (lo + hi + 1) >> 1; measureBoxLabel(`${text.slice(0, mid)}…`) <= width ? lo = mid : hi = mid - 1; }
  return `${text.slice(0, lo)}…`;
}
let labelledBase;
const baseFor = labels => labels ? (labelledBase ??= run(importRequest(graph, {options: {edgeLabels: edgeLabels()}}))) : base();
// The group boxes' own session in the worker: its snapshot stays in the engine, and `toggle` is asked of it (ADR 0019). A session per
// grouping (one at a time); requests go one after the other, each naming the revision and layout version of the last answer.
let groupSessionOpen = null;   // {key, promise} of the session that is open
function openGroupSession(key, request) {
  if (groupSessionOpen?.key === key) return groupSessionOpen.promise;
  groupSessionOpen?.promise.then(g => g.ok && g.session.close());
  const promise = (async () => {
    const opened = await openSession();
    if (!opened.ok) return {ok: false, error: `the engine could not open a session: ${opened.error}`};
    const answer = await opened.run(request);
    if (!answer.ok) { opened.close(); return {ok: false, error: answer.error ?? answer.message}; }
    return {ok: true, session: opened, revision: answer.revision, layoutVersion: answer.layoutVersion, chain: Promise.resolve()};
  })();
  groupSessionOpen = {key, promise};
  return promise;
}
function groupRun(g, request) {
  const next = g.chain.then(async () => {
    const answer = await g.session.run({...request, expectedRevision: g.revision, expectedLayoutVersion: g.layoutVersion});
    if (answer.ok) { g.revision = answer.revision; g.layoutVersion = answer.layoutVersion; }
    return answer;
  });
  g.chain = next.catch(() => {});
  return next;
}

// --- Shared drawing helpers --------------------------------------------------------------------------------------------------
const canvas = $('x-canvas');
function setBusy(busy, message) {
  $('x-view').setAttribute('aria-busy', String(busy));
  if (message !== undefined) $('x-status').textContent = message;
}
function fit(box) {
  canvas.setAttribute('viewBox', `${box.x} ${box.y} ${box.width} ${box.height}`);
  const wide = Math.max(1, $('x-view').clientWidth - 4);
  canvas.style.width = `${Math.round(wide * state.zoom)}px`;
  canvas.removeAttribute('height'); canvas.removeAttribute('width');
}
function sceneBox(scene, onlyNodes) {
  if (!onlyNodes) return scene.bounds;
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  const take = (x, y) => { x0 = Math.min(x0, x); y0 = Math.min(y0, y); x1 = Math.max(x1, x); y1 = Math.max(y1, y); };
  for (const n of scene.nodes) { take(n.bounds.x, n.bounds.y); take(n.bounds.x + n.bounds.width, n.bounds.y + n.bounds.height); }
  for (const r of scene.routes) for (const p of r.points ?? []) take(p.x, p.y);
  return {x: x0 - 30, y: y0 - 30, width: x1 - x0 + 60, height: y1 - y0 + 60};
}
function drawScene(scene, sheet, {tight = false} = {}) {
  renderSvg(canvas, scene, {document, style: sheet, onSelect: id => select(id)});
  fit(sceneBox(scene, tight));
  drawn = {type: 'scene'};
  mark();
}
// The selection, its neighbours and the result of a query, as classes on what is drawn.
let neighbours = new Set();
let hits = new Set();
function mark() {
  for (const g of canvas.querySelectorAll('g[data-node-id]')) {
    const id = g.getAttribute('data-node-id');
    g.classList.toggle('sel', id === state.selected);
    g.classList.toggle('near', neighbours.has(id) && id !== state.selected);
    g.classList.toggle('hit', hits.has(id));
  }
  for (const c of canvas.querySelectorAll('[data-place]')) {
    const id = c.getAttribute('data-place');
    c.classList.toggle('sel', id === state.selected);
    c.classList.toggle('hit', hits.has(id));
  }
}
const textList = (...nodes) => $('x-text').replaceChildren(...nodes);

async function select(id) {
  state.selected = id;
  neighbours = new Set();
  mark();
  const detail = $('x-detail');
  const node = nodeById.get(id);
  if (!node) { detail.replaceChildren(el('p', {text: 'Nothing selected.'})); return; }
  const mine = ++detailToken;
  const f = facts(id);
  const factsList = () => el('ul', {class: 'facts'}, ...f.lines.map(t => el('li', {text: t})));
  detail.replaceChildren(el('h4', {text: node.label}), el('p', {class: 'note', text: `${node.kind}, ${id.toUpperCase()}`}), factsList(), el('p', {text: 'Asking the engine for the relations of this entity.'}));
  const snapshot = (await base()).snapshot;
  const answer = await run({op: 'query', snapshot, query: `MATCH (a)-[r]-(b) WHERE a.id = '${id.replace(/'/g, '')}' RETURN r, b`});
  if (mine !== detailToken) return;
  if (!answer.ok) { detail.replaceChildren(el('p', {text: `The engine refused: ${answer.error ?? answer.message}`})); return; }
  const byKind = new Map();
  for (const [r, b] of answer.rows) {
    const e = edgeById.get(r.edge);
    const other = b.node;
    const outgoing = e.source === id;
    byKind.set(e.kind, [...(byKind.get(e.kind) ?? []), {other, outgoing}]);
  }
  neighbours = new Set([...byKind.values()].flat().map(x => x.other));
  mark();
  detail.replaceChildren(el('h4', {text: node.label}),
    factsList(),
    el('p', {class: 'note'}, `${node.kind}, `, el('a', {href: `https://www.wikidata.org/wiki/${id.toUpperCase()}`, text: id.toUpperCase()}), ` (a link, not a request of this page). ${answer.rowCount} relations in the data.`),
    ...[...byKind].map(([kind, list]) => el('div', {}, el('strong', {text: `${kind} (${list.length})`}),
      el('ul', {}, ...list.slice(0, 12).map(x => el('li', {text: `${x.outgoing ? '' : 'from '}${labelOf(x.other)}`})), ...(list.length > 12 ? [el('li', {text: `and ${list.length - 12} more`})] : [])))));
}
let detailToken = 0;

// --- A popup with the facts of a box, on hover and on focus (a tooltip that the keyboard reaches too) ------------------------------
const tip = el('div', {id: 'x-tip', role: 'tooltip', hidden: ''});
document.body.append(tip);
let tipFor = null;
const idOf = g => g.getAttribute('data-node-id') ?? g.querySelector('[data-place]')?.getAttribute('data-place');
function showTip(g) {
  const id = idOf(g);
  if (!id || !nodeById.has(id)) return;
  const f = facts(id);
  tip.replaceChildren(el('strong', {text: f.title}), ...f.lines.map(t => el('div', {text: t})));
  tip.hidden = false;
  tipFor = g;
  g.setAttribute('aria-describedby', 'x-tip');
  const r = g.getBoundingClientRect(), t = tip.getBoundingClientRect();
  const left = Math.max(4, Math.min(innerWidth - t.width - 4, r.left + r.width / 2 - t.width / 2));
  const top = r.bottom + 6 + t.height > innerHeight ? Math.max(4, r.top - t.height - 6) : r.bottom + 6;
  tip.style.left = `${left}px`; tip.style.top = `${top}px`;
}
function hideTip() { tip.hidden = true; tipFor?.removeAttribute('aria-describedby'); tipFor = null; }
const tipTarget = e => e.target.closest?.('g[data-node-id]:not(.lw-bus-line), g[role=button]');
canvas.addEventListener('mouseover', e => { const g = tipTarget(e); if (g && g !== tipFor) showTip(g); });
canvas.addEventListener('mouseout', e => { if (!e.relatedTarget || !tipTarget({target: e.relatedTarget})) hideTip(); });
canvas.addEventListener('focusin', e => { const g = tipTarget(e); if (g) showTip(g); });
canvas.addEventListener('focusout', hideTip);
document.addEventListener('keydown', e => { if (e.key === 'Escape') { hideTip(); if (state.selected) select(null); } });

// --- The aspects and the legend -----------------------------------------------------------------------------------------------
function aspectBoxes(onChange) {
  const box = el('fieldset', {}, el('legend', {text: 'Aspects (overlays)'}));
  for (const a of config.aspects) {
    const input = el('input', {type: 'checkbox', id: `x-aspect-${a.id}`});
    input.checked = state.on.has(a.id);
    input.addEventListener('change', () => { input.checked ? state.on.add(a.id) : state.on.delete(a.id); onChange(); });
    const kind = a.nodeKinds[0] ?? 'person';
    box.append(el('label', {}, input, el('span', {class: `swatch k-${kind}`}), el('span', {text: `${a.label} (${a.property})`})));
  }
  return box;
}
function legend() {
  $('x-legend').replaceChildren(el('ul', {class: 'legend'}, ...NODE_KINDS.map(k => el('li', {}, el('span', {class: `swatch k-${k}`}), ` ${k}`))),
    el('p', {class: 'note', text: 'Edges point as the Wikidata statement does (subject to object); a doctoral student points to the advisor.'}));
}

// --- View 1: the network, with overlays -------------------------------------------------------------------------------------
let net = {snapshot: null, key: null, scene: null};
async function showNetwork() {
  if (state.draw === 'organic' && state.group !== '') return showOrganicGroups();
  const mine = ++token;
  const organic = state.draw === 'organic';
  const grouped = !organic && state.group !== '';
  const labels = state.labels;
  const asSession = grouped && state.groupAs === 'containers';
  const second = grouped ? secondOf() : undefined;
  const key = `${organic ? 'organic' : grouped ? `${state.group}|${state.groupAs}|${secondKey(second)}` : 'layered'}|${labels}`;
  setBusy(true, organic ? 'The engine is drawing the aspects that are on as a force-directed (organic) layout.' : 'The engine is laying out the aspects that are on.');
  const compact = !state.keep || organic;
  const hide = hideSet(config.aspects, state.on, compact);
  let snapshot, sessionScene, session = null;
  if (asSession) {
    session = await openGroupSession(key, groupedImport(graph, state.group, state.groupAs, labels && edgeLabels(), second));
    if (mine !== token) return;
    if (!session.ok) { setBusy(false, `The engine refused: ${session.error}`); return; }
    const answer = await groupRun(session, {op: 'filter', hide});
    if (mine !== token) return;
    if (!answer.ok) { setBusy(false, `The engine refused: ${answer.error}`); return; }
    sessionScene = answer.scene;
  } else if (organic) {
    // WORKAROUND: the aspects that are on are sent as a graph (explorer-model.js, `aspectGraph`); a new import for every change.
    const t = performance.now();
    const imported = await run(organicImport(graph, config.aspects, state.on, labels && edgeLabels()));
    if (mine !== token) return;
    if (!imported.ok) { setBusy(false, `The engine refused: ${imported.error}`); return; }
    snapshot = imported.snapshot;
    net.organicMs = Math.round(performance.now() - t);
  } else {
    const root = grouped ? (await groupedBase(state.group, state.groupAs, labels, second)) : (await baseFor(labels));
    if (mine !== token) return;
    if (!root.ok) { setBusy(false, `The engine refused: ${root.error}`); return; }
    const answer = await run(filterRequest(net.key === key && net.snapshot ? net.snapshot : root.snapshot, hide));
    if (mine !== token) return;
    if (!answer.ok) { setBusy(false, `The engine refused: ${answer.error}`); return; }
    snapshot = answer.snapshot;
  }
  const scene = sessionScene ? {ok: true, scene: sessionScene} : (await run({op: 'scene', snapshot}));
  if (mine !== token) return;
  if (!scene.ok) { setBusy(false, `The engine refused: ${scene.error}`); return; }
  const before = net.key === key ? net.scene : null;
  net = {snapshot, key, scene: scene.scene, organicMs: net.organicMs, session};
  presentNetwork(scene.scene, {before, organic, grouped, compact});
  if (state.query) await runQuery(state.query);
}
// What the engine answered for the network (a scene from `filter`, `scene` or, in a group session, `toggle`), drawn and described.
const isGroup = n => n.container || n.kind === 'membership';   // a collapsed group box is a leaf of kind `membership`
function presentNetwork(scene, {before, organic, grouped, compact, toggled}) {
  const second = grouped ? secondOf() : undefined;
  drawScene(scene, networkSheet(), {tight: !compact});
  decorateGroups(scene);
  const nodes = scene.nodes.filter(n => !isGroup(n)), routes = scene.routes;
  const name = new Map(scene.nodes.map(n => [n.id, n.label]));
  const kinds = [...nodes.reduce((m, n) => m.set(n.kind, (m.get(n.kind) ?? 0) + 1), new Map())].map(([k, c]) => `${c} ${k}`).join(', ');
  let stability = '';
  if (before) {
    const was = new Map(before.nodes.map(n => [n.id, n.bounds]));
    const both = nodes.filter(n => was.has(n.id));
    const same = both.filter(n => { const b = was.get(n.id), c = n.bounds; return b.x === c.x && b.y === c.y && b.width === c.width && b.height === c.height; }).length;
    stability = ` Of ${both.length} boxes that were on screen before and still are, ${same} kept their place${organic ? ' (a new organic drawing of what is on)' : toggled ? ' (the engine laid the view out again after the toggle)' : compact ? ' (the layout ran again without what is hidden)' : ' (what is hidden keeps its room, so nothing moves)'}.`;
  }
  const groupBoxes = scene.nodes.filter(isGroup), shut = groupBoxes.filter(n => n.collapsed), lanes = scene.membershipLanes?.length ?? 0;
  const how = organic ? ` Organic drawing, ${net.organicMs} ms in this browser (one run, not a measurement).` : grouped ? ` People grouped by ${state.group} as ${state.groupAs === 'lanes' ? `${lanes} swimlanes` : `${groupBoxes.length} containers, ${shut.length} collapsed`}${second ? `, then by ${second.relation} ${second.mode === 'nested' ? 'as containers inside them' : second.mode === 'lanes' ? `as swimlanes (${lanes} lanes)` : `as outlines held softly (${scene.membershipHulls?.length ?? 0} outlines; the first grouping owns each person)`}` : ''}; a person in several groups sits in the first.` : '';
  const aggregated = shut.length ? ` A collapsed box stands for the people it holds; an edge between boxes stands for the edges between their people.` : '';
  const shown = state.labels ? ` ${scene.labels?.length ?? 0} relation labels placed by the engine${(scene.labels?.length ?? 0) < routes.length ? `, ${routes.length - (scene.labels?.length ?? 0)} without one (the engine found no clear place)` : ''}.` : '';
  setBusy(false, `Showing ${nodes.length} of ${record.nodes} nodes and ${routes.length} of ${record.edges} edges (${kinds}).${how}${aggregated}${shown}${stability}`);
  textList(el('p', {text: `Boxes (${nodes.length}): ${nodes.map(n => n.label).join(', ')}.`}),
    ...(shut.length ? [el('p', {text: `Collapsed groups (${shut.length}): ${shut.map(n => `${n.label} (${n.hiddenCount ?? n.childCount ?? '?'} hidden)`).join(', ')}.`})] : []),
    el('p', {text: `Edges (${routes.length}, direction as in the data): ${routes.map(r => `${name.get(r.source) ?? labelOf(r.source)} to ${name.get(r.target) ?? labelOf(r.target)} (${r.kind}${r.weight > 1 ? `, ${r.weight} edges` : ''})`).slice(0, 80).join('; ')}${routes.length > 80 ? '; ...' : ''}.`}));
}
// The group boxes as controls (a `toggle` of the engine's, asked of the group session): the header and a collapsed box are buttons with
// `aria-expanded`, on click and on Enter or Space; the viewer's own control stays. WORKAROUND (GAPS.md, "Groups can be collapsed"): the
// page adds the roles, the keys and the count of a collapsed box to what the viewer drew, which draws none of them.
function decorateGroups(scene) {
  if (!net.session && !(state.group && state.groupAs === 'containers' && state.draw === 'layered')) return;
  const label = new Map(scene.nodes.map(n => [n.id, n.label]));
  for (const h of canvas.querySelectorAll('text[data-container-id]')) {
    const id = h.getAttribute('data-container-id');
    h.setAttribute('aria-expanded', 'true');
    h.setAttribute('aria-label', `${label.get(id)}, group, expanded. Press Enter or Space to collapse.`);
    bindToggle(h, id);
  }
  for (const n of scene.nodes.filter(n => n.collapsed)) {
    const g = canvas.querySelector(`g[data-node-id="${CSS.escape(n.id)}"]`);
    if (!g) continue;
    g.setAttribute('role', 'button'); g.setAttribute('tabindex', '0'); g.setAttribute('aria-expanded', 'false');
    g.setAttribute('aria-label', `${n.label}, group, collapsed, ${n.hiddenCount ?? n.childCount ?? 'some'} hidden. Press Enter or Space to expand.`);
    g.classList.add('x-collapsed');
    g.append(svgEl('text', {x: n.bounds.x + n.bounds.width - 8, y: n.bounds.y + n.bounds.height - 8, 'text-anchor': 'end', class: 'x-count', 'pointer-events': 'none'}, `${n.hiddenCount ?? n.childCount ?? '?'} hidden`));
    bindToggle(g, n.id);
  }
}
function bindToggle(node, id) {
  node.onclick = e => { e.stopPropagation(); toggleGroups([id], id); };
  node.onkeydown = e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); e.stopPropagation(); toggleGroups([id], id); } };
}
// `toggle` for these ids (one request each, in order), then the last scene is drawn; `ids` of 'collapse' and 'expand' mean every group.
// A newer request of the page overtakes it (`token`): its answer is dropped, never drawn. The engine refuses a change to an older
// revision or layout version, and the page says so.
async function toggleGroups(what, focusId) {
  if (state.draw === 'organic' && state.group !== '' && org) {
    // The overview takes the open groups as one list: all at once, in one request.
    if (what === 'collapse') org.open.clear(); else if (what === 'expand') org.open = new Set(org.groupIds);
    return showOrganicGroups(focusId);
  }
  const g = net.session;
  if (!g) return;
  const mine = ++token;
  const all = typeof what === 'string';
  setBusy(true, all ? `The engine is ${what === 'collapse' ? 'collapsing' : 'expanding'} every group.` : 'The engine is toggling a group.');
  const before = net.scene;
  let answer = null;
  let ids = !all ? what : what === 'collapse' ? before.nodes.filter(n => n.container).map(n => n.id) : before.nodes.filter(n => n.collapsed).map(n => n.id);
  // Expanding a group can show a collapsed one inside it, so "expand all" goes on until the engine lists none.
  for (let round = 0; round < 6 && ids.length; round++) {
    for (const id of ids) {
      const next = await groupRun(g, {op: 'toggle', nodeId: id});
      if (next.ok) { answer = next; continue; }
      if (/stale/i.test(next.error ?? '')) { if (mine === token) setBusy(false, `The engine refused the change as stale (${next.error}); nothing more was applied.`); return; }
      // A group inside a collapsed one is not visible, and the engine refuses it ("Container is not visible"): it needs no toggle.
    }
    ids = what === 'expand' ? (answer?.collapsedIds ?? []) : [];
  }
  if (mine !== token) return;
  if (!answer) { setBusy(false, 'Nothing changed.'); return; }
  net.scene = answer.scene;
  presentNetwork(answer.scene, {before, organic: false, grouped: true, compact: !state.keep, toggled: true});
  if (focusId) (canvas.querySelector(`text[data-container-id="${CSS.escape(focusId)}"]`) ?? canvas.querySelector(`g[data-node-id="${CSS.escape(focusId)}"]`))?.focus();
  if (state.query) await runQuery(state.query);
}
// --- The network, organic with groups: the engine's overview (ADR 0034) ----------------------------------------------------------
// WORKAROUND (GAPS.md, 15 and 18): the layered drawing has no organic variant with containers, so this is the overview of the people grouped
// by the relation, the same drawing as the Lenses view, with the aspects that are on deciding which edges between people are drawn.
let org = null;   // {key, session, open: the ids of the open groups, groupIds, roots, last: the last overview}
async function showOrganicGroups(focusId) {
  const mine = ++token;
  setBusy(true, 'The engine is drawing the groups as an organic overview.');
  const lens = config.lenses.find(l => l.relation === state.group);
  const inner = secondOf() ? config.lenses.find(l => l.relation === state.group2) : undefined;
  const orgKey = `${state.group}|${inner?.relation ?? '-'}`;
  if (org?.key !== orgKey) {
    org?.session.close();
    const opened = await openSession();
    if (mine !== token) { if (opened.ok) opened.close(); return; }
    if (!opened.ok) { setBusy(false, `The engine could not open a session: ${opened.error}`); return; }
    const {ids} = organicGroupIds(graph, lens, config.aspects, state.on, inner);
    org = {key: orgKey, session: opened, open: new Set(ids), groupIds: ids, last: null};
  }
  const {roots} = organicGroupIds(graph, lens, config.aspects, state.on, inner);
  const request = organicGroupRequest(graph, lens, config.aspects, state.on, {open: org.open, roots, carry: !!org.last, inner, measure: measureBoxLabel});
  const answer = await org.session.run(request);
  if (mine !== token) return;
  if (!answer.ok) { setBusy(false, `The engine refused: ${answer.error ?? answer.message}`); return; }
  const o = answer.overview, before = org.last;
  org.last = o;
  net = {snapshot: null, key: `org|${state.group}`, scene: null, session: null, organicMs: net.organicMs};
  drawOverview(o, {toggle: id => toggleOrganicGroup(id)});
  const kind = i => o.kinds[o.kind[i]];
  const people = o.ids.filter((_, i) => kind(i) === 'person').length, shutCount = o.cut?.collapsed?.length ?? 0;
  const groups = o.ids.filter((_, i) => kind(i) === 'group').length, edges = o.edges.length / 2;
  const heavy = [...(o.edgeWeight ?? [])].filter(w => w > 1).length;
  const others = o.ids.filter((_, i) => !['person', 'reference', 'group'].includes(kind(i))).length;
  // Edges: those of the aspects that are on (between the nodes drawn) against what the overview draws. A line may stand for several edges
  // between shut groups (`edgeWeight`), edges inside a shut group are not drawn (`cut.edgesInside`), and the overview keeps one edge per pair.
  const wanted = request.graph.edges.length, represented = Array.from({length: edges}, (_, k) => o.edgeWeight?.[k] ?? 1).reduce((a, b) => a + b, 0);
  const inside = o.cut?.edgesInside ?? 0, merged = wanted - represented - inside;
  let kept = '';
  if (before) {
    const was = new Map(before.ids.map((id, i) => [id, [before.x[i], before.y[i]]]));
    const both = o.ids.map((id, i) => [id, i]).filter(([id, i]) => kind(i) === 'person' && was.has(id));
    const same = both.filter(([id, i]) => was.get(id)[0] === o.x[i] && was.get(id)[1] === o.y[i]).length;
    kept = ` Of ${both.length} people that were on screen before and still are, ${same} kept their place (the overview carries the earlier places).`;
  }
  setBusy(false, `Organic grouping via the overview (the engine's overview, not a layered drawing): ${people} people drawn, ${groups} groups by ${state.group}${inner ? `, then ${inner.relation} nested inside` : ''}, ${shutCount} of them collapsed (a collapsed group's people are not drawn); ${others ? `${others} nodes of the other aspects beside the groups (not in any group); ` : ''}${wanted} edges of the aspects that are on: ${edges} lines drawn${heavy ? ` (${heavy} stand for several edges, with their counts: between collapsed groups, or parallel edges of different kinds, which the overview merges into one line of the first kind)` : ''}, ${inside} inside collapsed groups (not drawn)${merged ? `, ${merged} not accounted for` : ''}; ${o.stats.references ?? 0} references stand for people who are in more than one group.${kept}`);
  const names = new Map(o.ids.map((id, i) => [i, o.labels[i]]));
  textList(el('p', {text: `Groups (${groups}): ${o.ids.map((_, i) => i).filter(i => kind(i) === 'group').map(i => `${o.labels[i]}${(o.cut?.collapsed ?? []).includes(i) ? ` (collapsed, ${o.cut.hidden[o.cut.collapsed.indexOf(i)]} people)` : ''}`).join(', ')}.`}),
    el('p', {text: `Edges (${edges}, direction as in the data): ${Array.from({length: edges}, (_, k) => `${names.get(o.edges[2 * k])} to ${names.get(o.edges[2 * k + 1])} (${o.edgeKinds[o.edgeKind[k]]}${o.edgeWeight?.[k] > 1 ? `, ${o.edgeWeight[k]} edges` : ''})`).slice(0, 80).join('; ')}.`}));
  if (focusId) canvas.querySelector(`[data-group="${CSS.escape(focusId)}"]`)?.focus();
  if (state.query) await runQuery(state.query);
}
function toggleOrganicGroup(id) {
  if (!org) return;
  org.open.has(id) ? org.open.delete(id) : org.open.add(id);
  return showOrganicGroups(id);
}
function controlsNetwork(host) {
  const keep = el('input', {type: 'checkbox', id: 'x-keep'});
  keep.checked = state.keep;
  keep.addEventListener('change', () => { state.keep = keep.checked; showNetwork(); });
  const select = el('select', {id: 'x-query', 'aria-label': 'Prepared question'}, el('option', {value: '', text: 'None'}), ...config.queries.map(q => el('option', {value: q.id, text: q.label})));
  select.value = state.query ?? '';
  queueMicrotask(() => syncDisabled());
  select.addEventListener('change', () => { state.query = select.value || null; state.query ? runQuery(state.query) : clearQuery(); });
  const syncDisabled = () => {
    const organic = state.draw === 'organic';
    const overview = organic && state.group !== '';
    keep.disabled = organic; $('x-group-as').disabled = organic || state.group === '';
    $('x-organic-note').hidden = !organic;
    $('x-organic-note').textContent = overview ? 'Organic with a grouping is the engine\'s overview: groups as discs with their people inside, aggregated edges with counts; the nodes of the other aspects stand beside the groups, outside every group; no relation labels (see GAPS.md).' : 'Organic: every aspect change is a new drawing, and the drawing has no groups until one is chosen (see GAPS.md).';
    const containers = overview || (!organic && state.group !== '' && state.groupAs === 'containers');
    $('x-collapse-all').disabled = $('x-expand-all').disabled = !containers;
    $('x-labels').disabled = overview;
    $('x-lanes-note').hidden = organic || state.group === '' || state.groupAs !== 'lanes';
    // The second grouping: a different relation than the first; in the organic drawing only nested; nested needs containers first.
    const two = state.group !== '';
    $('x-group2').disabled = !two;
    for (const o of $('x-group2').options) o.disabled = o.value !== '' && o.value === state.group;
    if (two && state.group2 === state.group) { state.group2 = ''; $('x-group2').value = ''; }
    $('x-group2-as').disabled = !two || state.group2 === '' || organic;
    $('x-group2-as').querySelector('[value=nested]').disabled = state.groupAs === 'lanes' && !organic;
    if (!organic && state.groupAs === 'lanes' && state.group2As === 'nested') { state.group2As = 'hulls'; $('x-group2-as').value = 'hulls'; }
    $('x-group2-note').textContent = state.group2 === '' || !two ? '' : organic ? 'Organic: the second grouping is nested inside the first (the overview nests groups by path); outlines and lanes are only in the layered drawing.'
      : state.group2As === 'nested' ? 'Nested: one dimension with parent groups; a person without a group of the second relation stays in the first group.'
      : state.group2As === 'hulls' ? 'Outlines: the second grouping is a lower-priority dimension; the first owns every person and the second is drawn as outlines, in pieces where its people are far apart (ADR 0022).'
      : 'Two swimlane dimensions form a grid (at most two lane criteria).';
  };
  const draw = el('fieldset', {}, el('legend', {text: 'Drawing'}));
  for (const [value, text] of [['layered', 'Layered'], ['organic', 'Organic (force-directed)']]) {
    const r = el('input', {type: 'radio', name: 'x-draw', value});
    r.checked = state.draw === value;
    r.addEventListener('change', () => { state.draw = value; syncDisabled(); showNetwork(); });
    draw.append(el('label', {}, r, el('span', {text})));
  }
  draw.append(el('p', {id: 'x-organic-note', class: 'note', hidden: '', text: ''}));
  const by = el('select', {id: 'x-group', 'aria-label': 'Group the people by'}, el('option', {value: '', text: 'No grouping'}),
    ...config.lenses.filter(l => l.relation !== 'doctoral advisor').map(l => el('option', {value: l.relation, text: l.label })));
  by.value = state.group;
  const as = el('select', {id: 'x-group-as', 'aria-label': 'Show a grouping as'}, el('option', {value: 'containers', text: 'Containers (nested boxes)'}), el('option', {value: 'lanes', text: 'Swimlanes (bands)'}));
  as.value = state.groupAs; as.disabled = state.group === '';
  const by2 = el('select', {id: 'x-group2', 'aria-label': 'Then group the people by'}, el('option', {value: '', text: 'No second grouping'}),
    ...config.lenses.filter(l => l.relation !== 'doctoral advisor').map(l => el('option', {value: l.relation, text: `then ${l.label}`})));
  by2.value = state.group2;
  const as2 = el('select', {id: 'x-group2-as', 'aria-label': 'Show the second grouping as'}, el('option', {value: 'nested', text: 'Nested inside the first (containers)'}),
    el('option', {value: 'hulls', text: 'Second dimension, outlines (held softly)'}), el('option', {value: 'lanes', text: 'Second dimension, swimlanes'}));
  as2.value = state.group2As;
  by2.addEventListener('change', () => { state.group2 = by2.value; syncDisabled(); showNetwork(); });
  as2.addEventListener('change', () => { state.group2As = as2.value; syncDisabled(); showNetwork(); });
  const second2Note = el('p', {id: 'x-group2-note', class: 'note'});
  by.addEventListener('change', () => { state.group = by.value; as.disabled = state.group === ''; syncDisabled(); showNetwork(); });
  as.addEventListener('change', () => { state.groupAs = as.value; syncDisabled(); showNetwork(); });
  const collapseAll = el('button', {type: 'button', id: 'x-collapse-all', text: 'Collapse all'});
  const expandAll = el('button', {type: 'button', id: 'x-expand-all', text: 'Expand all'});
  collapseAll.addEventListener('click', () => toggleGroups('collapse'));
  expandAll.addEventListener('click', () => toggleGroups('expand'));
  const lanesNote = el('p', {id: 'x-lanes-note', class: 'note', hidden: '', text: 'Swimlanes cannot be collapsed: the engine refuses a toggle of a lane ("Container is not visible"). Use containers to collapse (see GAPS.md).'});
  const labelBox = el('input', {type: 'checkbox', id: 'x-labels'});
  labelBox.checked = state.labels;
  labelBox.addEventListener('change', () => { state.labels = labelBox.checked; showNetwork(); });
  host.append(aspectBoxes(showNetwork), draw,
    el('fieldset', {}, el('legend', {text: 'Grouping (an aspect as containers or lanes)'}), by, as, by2, as2, second2Note,
      el('div', {class: 'row'}, collapseAll, expandAll), lanesNote,
      el('p', {class: 'note', text: 'Containers: click a group header, or press Enter or Space on it, to collapse or expand it.'})),
    el('fieldset', {}, el('legend', {text: 'Labels'}), el('label', {}, labelBox, el('span', {text: 'Show relation labels'})),
      el('p', {class: 'note', text: 'The engine places a label with the relation\'s name on each edge and makes room for it; a new layout when switched.'})),
    el('fieldset', {}, el('legend', {text: 'When an aspect changes'}), el('label', {}, keep, el('span', {text: 'Keep every position (leave the gaps)'}))),
    el('fieldset', {}, el('legend', {text: 'Ask a question (Cypher, read-only)'}), select, el('p', {id: 'x-query-text', class: 'note'})));
}
function clearQuery() { hits = new Set(); const t = $('x-query-text'); if (t) t.textContent = ''; mark(); }
async function runQuery(id) {
  const q = config.queries.find(x => x.id === id);
  const answer = net.session ? await net.session.session.run({op: 'query', query: q.query, view: true}) : await run({op: 'query', snapshot: (net.snapshot ?? (await base()).snapshot), query: q.query, view: true});
  if (!answer.ok) { $('x-status').textContent = `The query was refused: ${answer.error ?? answer.message}`; return; }
  hits = new Set(answer.nodes);
  const visible = new Set([...(net.scene?.nodes ?? []).map(n => n.id), ...[...canvas.querySelectorAll('[data-place]')].map(e => e.getAttribute('data-place'))]);
  $('x-query-text').textContent = `${q.query} Returned ${answer.rowCount} rows naming ${hits.size} nodes; ${[...hits].filter(i => visible.has(i)).length} are on screen (outlined).`;
  mark();
  textList(...$('x-text').children, el('p', {text: `Query result (${answer.rowCount} rows): ${answer.rows.slice(0, 40).map(r => r.map(c => labelOf(c.node ?? c.edge)).join(' / ')).join('; ')}${answer.rowCount > 40 ? '; ...' : ''}.`}));
}

// --- View 2: the lineages as lines -------------------------------------------------------------------------------------------
let metro = {snapshot: null};
// WORKAROUND (GAPS.md, "Hiding what has no visible edge"): the people without an advisor edge are hidden by id; the engine hides no
// node because its last visible edge is gone.
const unconnected = new Set(people.filter(p => !graph.edges.some(e => e.kind === 'doctoral advisor' && (e.source === p.id || e.target === p.id))).map(p => p.id));
async function showLineages() {
  const mine = ++token;
  setBusy(true, 'The engine is laying out the lineages as lines.');
  if (!metro.snapshot) {
    const imported = await run(lineageImport(graph));
    if (mine !== token) return;
    if (!imported.ok) { setBusy(false, `The engine refused: ${imported.error}`); return; }
    metro.snapshot = imported.snapshot;
  }
  const hide = {...hideSet(config.aspects, new Set(['advisor']), true), nodes: [...unconnected].sort()};
  const answer = await run(filterRequest(metro.snapshot, hide));
  if (mine !== token) return;
  if (!answer.ok) { setBusy(false, `The engine refused: ${answer.error}`); return; }
  const scene = await run({op: 'scene', snapshot: answer.snapshot});
  if (mine !== token) return;
  if (!scene.ok) { setBusy(false, `The engine refused: ${scene.error}`); return; }
  drawScene(scene.scene, metroSheet());
  const buses = scene.scene.buses ?? [];
  const names = new Map((graph.buses ?? []).map(b => [b.edges.join(), b.label]));
  setBusy(false, `Showing ${scene.scene.nodes.length} people on ${buses.length} lines. A person on several lines is an interchange.`);
  textList(el('p', {text: `Lines (${buses.length}): ${buses.map(b => names.get(b.join()) ?? b.join(', ')).join('; ')}.`}),
    el('p', {text: `People (${scene.scene.nodes.length}): ${scene.scene.nodes.map(n => n.label).join(', ')}.`}));
}
function controlsLineages(host) {
  host.append(el('fieldset', {}, el('legend', {text: 'Aspect'}), el('label', {}, el('input', {type: 'checkbox', checked: '', disabled: ''}), el('span', {text: 'Advisor and student (P184)'}))),
    el('p', {class: 'note', text: 'Each line is a chain of doctoral-advisor relations from a student up through advisors; a person on several chains is an interchange.'}));
}

// --- View 3: lenses ---------------------------------------------------------------------------------------------------------
let lensSession = null;
let lensLast = null;
async function showLenses() {
  const mine = ++token;
  setBusy(true, 'The engine is grouping the people with this lens.');
  lensSession ??= await openSession();
  if (!lensSession.ok) { setBusy(false, `The engine could not open a session: ${lensSession.error}`); return; }
  const lens = config.lenses[state.lens];
  const hold = state.hold || undefined;
  const request = {...lensRequest(graph, lens, {carry: lensLast ? true : false, focus: lensLast ? hold : undefined, measure: measureBoxLabel}), edgeData: true};
  const answer = await lensSession.run(request);
  if (mine !== token) return;
  if (!answer.ok) { setBusy(false, `The engine refused: ${answer.error}`); return; }
  const o = answer.overview;
  let held = '';
  if (lensLast && hold) {
    const a = lensLast.ids.indexOf(hold), b = o.ids.indexOf(hold);
    if (a >= 0 && b >= 0) held = ` ${labelOf(hold)} stood at (${lensLast.x[a].toFixed(0)}, ${lensLast.y[a].toFixed(0)}) in the lens before and stands at (${o.x[b].toFixed(0)}, ${o.y[b].toFixed(0)}) now.`;
  }
  lensLast = o;
  drawOverview(o);
  const s = o.stats;
  setBusy(false, `${config.lenses[state.lens].caption} ${o.ids.filter((_, i) => o.kinds[o.kind[i]] === 'person').length} people in ${s.containers} groups; ${s.references ?? 0} references stand for people who are in more than one group.${held}`);
  const groups = o.ids.map((id, i) => [id, i]).filter(([, i]) => o.kinds[o.kind[i]] === 'group');
  textList(el('p', {text: `Groups (${groups.length}): ${groups.map(([, i]) => `${o.labels[i]} (${o.ids.filter((_, j) => o.parent[j] === i).length})`).join(', ')}.`}),
    el('p', {text: `A person who is in several groups is drawn once in the first and as a dashed reference in each of the others.`}));
}
// The overview as a picture: discs for groups, boxes for people, a dashed box for a person's reference in another group. With `grouping`
// (an organic drawing with groups in the Network view) a group is a button: an open group's name, a shut group's disc, which says how many
// people it holds; `grouping.toggle(id)` asks the engine to open or shut it.
function drawOverview(o, grouping = null) {
  canvas.replaceChildren();
  const R = o.rootRadius * 1.03;
  const kindOf = i => o.kinds[o.kind[i]];
  const depth = new Int32Array(o.ids.length);
  const order = [...o.ids.keys()];
  const depthOf = i => { let d = 0; for (let p = o.parent[i]; p >= 0; p = o.parent[p]) d++; return d; };
  order.forEach(i => { depth[i] = depthOf(i); });
  const top = i => { let at = i; while (o.parent[at] >= 0) at = o.parent[at]; return at; };
  const tops = [...new Set(order.filter(i => kindOf(i) === 'group').map(top))];
  const colour = i => `var(--line-${(tops.indexOf(top(i)) % 6) + 1})`;
  const of = new Map((o.references?.reference ?? []).map((r, k) => [r, o.references.of[k]]));
  canvas.setAttribute('viewBox', `${-R} ${-R} ${2 * R} ${2 * R}`);
  canvas.removeAttribute('width'); canvas.removeAttribute('height');
  const groupsFirst = order.filter(i => kindOf(i) === 'group').sort((a, b) => depth[a] - depth[b]);
  const shut = new Map((o.cut?.collapsed ?? []).map((i, k) => [i, o.cut.hidden[k]]));
  const press = (node, id, name) => {
    node.setAttribute('role', 'button'); node.setAttribute('tabindex', '0');
    node.onclick = e => { e.stopPropagation(); grouping.toggle(id); };
    node.onkeydown = e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); e.stopPropagation(); grouping.toggle(id); } };
  };
  for (const i of groupsFirst) {
    if (grouping && shut.has(i)) {
      const g = svgEl('g', {class: 'x-shut', 'data-group': o.ids[i], 'aria-expanded': 'false', 'aria-label': `${o.labels[i]}, group, collapsed, ${shut.get(i)} people. Press Enter or Space to expand.`});
      g.append(svgEl('circle', {cx: o.x[i], cy: o.y[i], r: o.r[i], fill: colour(i), 'fill-opacity': 0.22, stroke: colour(i), 'stroke-width': 3, 'stroke-dasharray': '8 5'}),
        svgEl('text', {x: o.x[i], y: o.y[i] - 2, class: 'x-label', 'font-size': Math.max(11, Math.min(15, o.r[i] / 3.2))}, o.labels[i].slice(0, 26)),
        svgEl('text', {x: o.x[i], y: o.y[i] + Math.max(14, Math.min(18, o.r[i] / 2.6)), class: 'x-label x-group', 'font-size': 12}, `${shut.get(i)} people`));
      press(g, o.ids[i]);
      canvas.append(g);
      continue;
    }
    const circle = svgEl('circle', {cx: o.x[i], cy: o.y[i], r: o.r[i], fill: colour(i), 'fill-opacity': 0.09, stroke: colour(i), 'stroke-width': 3});
    circle.append(svgEl('title', {}, o.labels[i]));
    canvas.append(circle);
  }
  // Edges between people (advisor and influence), drawn as the engine lists them.
  const links = svgEl('g', {class: 'x-links'});
  for (let k = 0; k + 1 < o.edges.length; k += 2) {
    const a = o.edges[k], b = o.edges[k + 1];
    if (a === b) continue;
    const kind = o.edgeKinds[o.edgeKind[k / 2]];
    links.append(svgEl('line', {x1: o.x[a], y1: o.y[a], x2: o.x[b], y2: o.y[b], class: 'x-link', stroke: edgeStroke(kind), 'stroke-dasharray': kind === 'influenced by' ? '9 6' : 'none', 'stroke-width': kind === 'doctoral advisor' ? 3 : 1.6}));
    // An edge between shut groups stands for several: the engine's weight is its count.
    const w = o.edgeWeight?.[k / 2];
    if (grouping && w > 1) links.append(svgEl('text', {x: (o.x[a] + o.x[b]) / 2, y: (o.y[a] + o.y[b]) / 2, class: 'x-label x-weight', 'font-size': 13}, `${w} edges`));
  }
  canvas.append(links);
  for (const i of order.filter(j => kindOf(j) !== 'group')) {
    const person = kindOf(i) === 'reference' ? o.ids[of.get(i)] : o.ids[i];
    const own = kindOf(i) === 'reference' ? 'person' : kindOf(i);
    const w = o.boxWidth?.[i] ?? 130, h = o.boxHeight?.[i] ?? 24;
    const g = svgEl('g', {tabindex: 0, role: 'button', 'aria-label': `${o.labels[i]}${kindOf(i) === 'reference' ? ' (reference)' : ''}`});
    const box = svgEl('rect', {x: o.x[i] - w / 2, y: o.y[i] - h / 2, width: w, height: h, rx: 5, 'data-place': person, class: `x-disc${kindOf(i) === 'reference' ? ' ref' : ''}`, fill: nodeFill(NODE_KINDS.includes(own) ? own : 'person'), stroke: nodeStroke(NODE_KINDS.includes(own) ? own : 'person')});
    // The highlight of a selected or focused box is this ring, a few px outside the box (never the extent of the text, which is fitted to the box).
    const ring = svgEl('rect', {x: o.x[i] - w / 2 - 3, y: o.y[i] - h / 2 - 3, width: w + 6, height: h + 6, rx: 8, class: 'x-ring'});
    g.append(box, ring, svgEl('text', {x: o.x[i], y: o.y[i] + 5, class: 'x-label', 'font-size': 13}, fitLabel(o.labels[i], w - 12)), svgEl('title', {}, o.labels[i]));
    g.addEventListener('click', () => select(person));
    g.addEventListener('keydown', e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); select(person); } });
    canvas.append(g);
  }
  for (const i of groupsFirst) {
    if (grouping && shut.has(i)) continue;
    const t = svgEl('text', {x: o.x[i], y: o.y[i] - o.r[i] + 20, class: 'x-label x-group', 'font-size': Math.max(16, Math.min(34, o.r[i] / 5))}, o.labels[i]);
    if (grouping) {
      t.classList.add('x-header'); t.setAttribute('aria-expanded', 'true'); t.setAttribute('data-group', o.ids[i]);
      t.setAttribute('aria-label', `${o.labels[i]}, group, expanded. Press Enter or Space to collapse.`);
      press(t, o.ids[i]);
    }
    canvas.append(t);
  }
  canvas.setAttribute('aria-label', grouping ? `Organic grouping by ${state.group}: ${o.ids.length} entries` : `Lens ${config.lenses[state.lens].label}: ${o.ids.length} entries`);
  const wide = Math.max(1, $('x-view').clientWidth - 4);
  canvas.style.width = `${Math.round(wide * state.zoom)}px`;
  drawn = {type: 'lens'};
  mark();
}

function controlsLenses(host) {
  const group = el('fieldset', {}, el('legend', {text: 'Group the people'}));
  config.lenses.forEach((lens, i) => {
    const b = el('button', {type: 'button', text: lens.label, 'aria-pressed': String(i === state.lens)});
    b.addEventListener('click', () => { state.lens = i; group.querySelectorAll('button').forEach((x, k) => x.setAttribute('aria-pressed', String(k === i))); showLenses(); });
    group.append(b, document.createTextNode(' '));
  });
  const hold = el('select', {id: 'x-hold', 'aria-label': 'Person that keeps its place'}, el('option', {value: '', text: 'No one'}), ...[...people].sort((a, b) => (a.label < b.label ? -1 : 1)).map(p => el('option', {value: p.id, text: p.label})));
  hold.value = state.hold;
  hold.addEventListener('change', () => { state.hold = hold.value; });
  host.append(group, el('fieldset', {}, el('legend', {text: 'Keep in place when the lens changes'}), hold,
    el('p', {class: 'note', text: 'The engine holds this person where they were (focus) and carries the others from their earlier places.'})));
}

// --- View 4: a partial graph around one person ---------------------------------------------------------------------------------
let aroundSession = null;
async function showAround() {
  const mine = ++token;
  setBusy(true, 'The engine is opening a scope around this person.');
  if (aroundSession) { aroundSession.close(); aroundSession = null; }
  const opened = await openSession();
  if (!opened.ok) { setBusy(false, `The engine could not open a session: ${opened.error}`); return; }
  aroundSession = opened;
  const types = config.aspects.filter(a => state.on.has(a.id)).flatMap(a => a.edgeKinds);
  const answer = await demandLoop(opened, aroundRequest(state.anchor, state.hops, types));
  if (mine !== token) return;
  if (!answer.ok) { setBusy(false, `The engine refused: ${answer.error}${answer.message ? ` (${answer.message})` : ''}`); return; }
  await drawAround(mine, answer);
}
// The page plays the store: the engine names the blocks it needs (`demand`), the page answers with `referenceBlocks` over the extract it holds.
async function demandLoop(session, request, maxRounds = 20) {
  const blocks = [];
  let round, answer;
  for (let n = 0; n < maxRounds; n++) {
    answer = await session.run({...request, revision: 1, ...(blocks.length ? {blocks: [...blocks]} : {}), ...(round === undefined ? {} : {round})});
    if (answer.ok || answer.error !== 'demand') return answer;
    const more = await run({op: 'referenceBlocks', graph, revision: 1, demands: answer.demand.blocks});
    if (!more.ok) return more;
    blocks.push(...more.blocks);
    round = answer.demand.round;
  }
  return answer;
}
async function drawAround(mine, answer) {
  const scene = await aroundSession.run({op: 'scene'});
  if (mine !== token) return;
  if (!scene.ok) { setBusy(false, `The engine refused: ${scene.error}`); return; }
  renderSvg(canvas, scene.scene, {document, style: networkSheet(), onSelect: id => select(id), onOpenEnd: end => expandAt(end.node)});
  fit(scene.scene.bounds);
  drawn = {type: 'scene'};
  mark();
  const ends = scene.scene.openEnds ?? [];
  setBusy(false, `The scope holds ${scene.scene.nodes.length} nodes and ${scene.scene.routes.length} edges around ${labelOf(state.anchor)}. It is ${answer.completeness?.complete ? 'complete' : 'not complete'}: ${ends.length} open ends (dashed stubs) stand for ${ends.reduce((s, e) => s + e.count, 0)} edges that leave it. Press an open end, or use the list below, to open the neighbours there.`);
  const list = el('ul', {}, ...ends.filter(e => e.end === 'stub').map(e => {
    const b = el('button', {type: 'button', text: `Open ${labelOf(e.node)} (${e.count} edge${e.count === 1 ? '' : 's'} ${e.direction === 'out' ? 'out' : 'in'})`});
    b.addEventListener('click', () => expandAt(e.node));
    return el('li', {}, b);
  }));
  textList(el('p', {text: `Nodes (${scene.scene.nodes.length}): ${scene.scene.nodes.map(n => n.label).join(', ')}.`}), el('p', {text: 'Open ends:'}), list);
}
async function expandAt(node) {
  const mine = ++token;
  setBusy(true, `The engine is opening the neighbours of ${labelOf(node)}.`);
  const types = config.aspects.filter(a => state.on.has(a.id)).flatMap(a => a.edgeKinds);
  const answer = await demandLoop(aroundSession, {op: 'expandScope', at: [node], hops: 1, ...(types.length ? {edgeTypes: types} : {})});
  if (mine !== token) return;
  if (!answer.ok) { setBusy(false, `The engine refused: ${answer.error}${answer.message ? ` (${answer.message})` : ''}`); return; }
  await drawAround(mine, answer);
}
function controlsAround(host) {
  const who = el('select', {id: 'x-anchor', 'aria-label': 'Person'}, ...[...people].sort((a, b) => (a.label < b.label ? -1 : 1)).map(p => el('option', {value: p.id, text: p.label})));
  who.value = state.anchor;
  who.addEventListener('change', () => { state.anchor = who.value; showAround(); });
  const hops = el('select', {id: 'x-hops', 'aria-label': 'Hops'}, ...[1, 2].map(h => el('option', {value: String(h), text: `${h} hop${h > 1 ? 's' : ''}`})));
  hops.value = String(state.hops);
  hops.addEventListener('change', () => { state.hops = Number(hops.value); showAround(); });
  host.append(el('fieldset', {}, el('legend', {text: 'Open the neighbourhood of'}), who, hops), aspectBoxes(showAround));
}

// --- The views ---------------------------------------------------------------------------------------------------------------
const WORKAROUNDS = {
  network: ['Switching an aspect asks the engine to hide edge kinds and node kinds (`filter`); the page chooses which node kinds go with which edge kind (an aspect lists them). The engine hides no node because its last visible edge is gone.',
    'The aspects are all in the one layout: an overlay does not add an aspect to a layout that is on screen without moving it. Either the layout runs again (the gaps close) or every position stays and the hidden keep their room.',
    'The graph is sent with the direction left to right: with the extract\'s own free direction (`auto`) the engine\'s scene has edges that end below their boxes (GAPS.md, "Free direction").',
    'A grouping (containers or swimlanes) sends the people of each institution, field or award as the graph\'s memberships, which the page reads from the relation\'s edges; a person in several groups is owned by the first. The organic drawing is an import of the aspects that are on, because filtering the organic drawing of everything was slow; every change of aspect is a new drawing.',
    'A second grouping is host data too: nested is one dimension with parent groups that the page builds (a person without a group of the second relation stays in the first); outlines and swimlanes are a second dimension of lower priority (ADR 0022).',
    'Organic with a grouping is not a layered drawing: it is the engine\'s overview of the people grouped by the relation (the same drawing as the Lenses view), with the groups the page computes; the aspects that are on add their nodes and edges beside the groups (an institution of the grouping is both a group and a loose node when workplace is on; GAPS.md).',
    'The popup and the panel give the facts of the data file (years from a second Wikidata file, relations counted by the page); a box cannot hold more than its label (GAPS.md).'],
  lineages: ['The lines are not Wikidata\'s: the fetch script covers the advisor edges with chains and the engine draws each chain as one line (buses).',
    'The people without an advisor edge are hidden by id: the engine hides no node because its last visible edge is gone.'],
  lenses: ['The page sends the people and the edges among them only, and computes the groups from the relation (the engine\'s lens has no subgraph and no group by relation; a node of the graph cannot be the group).',
    'The groups of a person are a list of paths: the first is the primary place, the rest become references.'],
  around: ['The page plays the store: it answers the engine\'s demands for blocks from the extract it holds. The scope is partial, the page\'s data is not.'],
};
const VIEWS = {
  network: {label: 'Network', title: 'The network, one aspect at a time', caption: 'Everything in the extract is one graph. Switch aspects on and off; each change is a request to the engine, which hides what is switched off and lays out what is left. Select a box for its relations; ask a question to outline its answer.', show: showNetwork, controls: controlsNetwork, doc: 'docs/integration-guide.md', zoom: 1},
  lineages: {label: 'Lineages', title: 'Doctoral lineages as lines', caption: 'The advisor relation drawn as metro lines by the engine\'s octilinear strategy (provisional): one line per chain of advisors, an interchange where a person is on several.', show: showLineages, controls: controlsLineages, doc: 'docs/adr/0047-public-demo-page.md', zoom: 2.5},
  lenses: {label: 'Lenses', title: 'One set of people, five lenses', caption: 'The same people grouped by where they worked, studied, their field, awards or advisors. Switching the lens keeps the chosen person in place. Select a person to see all their places.', show: showLenses, controls: controlsLenses, doc: 'docs/adr/0034-overview-lenses.md', zoom: 1, provisional: true},
  around: {label: 'Around a person', title: 'A partial graph around one person', caption: 'The engine opens a scope around one person, reports the edges that leave it as open ends, and opens neighbours on request. The aspects that are on decide which edges are followed.', show: showAround, controls: controlsAround, doc: 'docs/adr/0043-partial-graph-sessions.md', zoom: 1, provisional: true},
};
function switchView(name) {
  ++token;
  state.view = name;
  state.zoom = VIEWS[name].zoom;
  history.replaceState(null, '', `#explorer-${name}`);
  const v = VIEWS[name];
  [...$('x-views').querySelectorAll('button')].forEach(b => b.setAttribute('aria-pressed', String(b.dataset.view === name)));
  $('x-title').textContent = v.title;
  $('x-badge').hidden = !v.provisional;
  $('x-caption').textContent = v.caption;
  $('x-doc').replaceChildren('Defined in ', el('a', {href: GITHUB + v.doc, text: v.doc}), v.provisional ? ' (provisional, opt-in).' : '.');
  $('x-workarounds').replaceChildren(...WORKAROUNDS[name].map(t => el('p', {class: 'workaround'}, el('strong', {text: 'Workaround on this page. '}), t)),
    el('p', {class: 'note'}, 'What the engine cannot do here, and what stands in for it: ', el('a', {href: GITHUB + 'apps/demo/GAPS.md', text: 'apps/demo/GAPS.md'}), '.'));
  const controls = $('x-controls');
  controls.replaceChildren();
  v.controls(controls);
  hits = new Set(); neighbours = new Set();
  canvas.replaceChildren();
  canvas.removeAttribute('viewBox');
  drawn = null;
  $('x-title').focus({preventScroll: true});
  return v.show();
}
for (const [name, v] of Object.entries(VIEWS)) {
  const b = el('button', {type: 'button', text: v.label, 'data-view': name, 'aria-pressed': 'false'});
  b.addEventListener('click', () => switchView(name));
  $('x-views').append(b);
}
$('x-zoom-in').addEventListener('click', () => { state.zoom = Math.min(6, state.zoom * 1.5); rezoom(); });
$('x-zoom-out').addEventListener('click', () => { state.zoom = Math.max(1, state.zoom / 1.5); rezoom(); });
$('x-zoom-fit').addEventListener('click', () => { state.zoom = 1; rezoom(); });
function rezoom() {
  const wide = Math.max(1, $('x-view').clientWidth - 4);
  canvas.style.width = `${Math.round(wide * state.zoom)}px`;
}
// Pan and zoom of the drawing: the viewer's `bindNavigation` (shared with the playground) on the scrolling frame. Drag pans unless the press is on
// a focusable box, header or button; ctrl or meta with the wheel (a touchpad pinch) zooms at the cursor, a plain wheel scrolls (pans); Safari's
// gesture events and the keys (+, -, 0, arrows) work too. The scale is `state.zoom`, as for the buttons.
bindNavigation($('x-view'), () => state.zoom, value => { state.zoom = value; rezoom(); },
  {wheel: 'modifier', limits: [1, 6], keys: true, gestures: true, skip: t => { const f = t.closest?.('[tabindex], [role=button], a, button'); return !!f && f !== $('x-view'); }});
// A click on the empty background clears the selection. A press that moved (a pan) is not a click; a box, a group header or a button
// handles its own click and does not count as background.
{
  let down = null;
  $('x-view').addEventListener('pointerdown', e => { down = {x: e.clientX, y: e.clientY}; });
  $('x-view').addEventListener('click', e => {
    const moved = down && Math.hypot(e.clientX - down.x, e.clientY - down.y) > 4;
    down = null;
    const hit = e.target.closest?.('[tabindex], [role=button], [data-node-id], [data-group], [data-container-id], [data-place], a, button, select, input');
    if (moved || !state.selected || (hit && hit !== $('x-view'))) return;
    select(null);
  });
}
$('x-record').replaceChildren(el('a', {href: GITHUB + 'apps/demo/datasets.json', text: 'the record'}),
  ` (source, query texts, licence CC0, SHA-256): retrieved ${record.retrieved}, ${record.nodes} nodes and ${record.edges} edges in the file, node and edge kinds from the Wikidata properties.`);
legend();
const wanted = /^#explorer-(\w+)/.exec(location.hash)?.[1];
await switchView(VIEWS[wanted] ? wanted : 'network');
// Colours are CSS variables: a theme change needs no new request and no new drawing.
