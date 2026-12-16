// Cluster overview page (ADR 0018): the `overview` operation in the browser (WASM worker) or the backend, drawn with
// WebGL. Every cluster is shown collapsed, organic or structured. The representation follows the user's decisions first
// (the panel's buttons, shift-click), then the rules of the data (by node kind, from the data's config set), then the
// zoom (`representationsOf`). Only a decision of the user makes a structured cluster grow and its neighbours make room;
// what the zoom or a rule structures is fitted into the disc it has, so that zooming never makes the drawing jump.
// Stale replies are dropped.
import {overviewModel, viewOf, viewOfNodes, pathOf, revealPathDecisions, structuredExcerpt, resolvedEdgeIds, frameOf, representationsOf, flowDirectionOf, nameOf, OUTLINES} from '@arqlet/viewer/overview.js';
import {openZoomViewer} from '@arqlet/viewer/zoom-viewer.js';
import {coarseGraph, bloomStart} from './progressive.js';
import {createEngineWorker} from '@arqlet/engine-client/engine.js';
import {createOverviewSession, workerRun, httpRun} from '@arqlet/engine-client/session.js';
import {groupingRequest as groupingRequestOf, lensGivenAfter, topDimension, containerEdges, carryPlaces, lensGraph, FLAT, GROUPING_HINTS} from './grouping.js';
import {layoutOptionsFor, leafShapeRequest, colorByOption, legendOf, cssColour, partitionText} from './appearance.js';

const $ = id => document.getElementById(id);
/** Milliseconds of a move to a new layout, and of a blend between representations. */
const MORPH = 480, FADE = 240;
const status = text => { $('status').textContent = text; };
let workerEngine = null, backendEngine = null;
// The overview, the scene views of its structured clusters and the hand-over between them are one component
// (`@arqlet/viewer`, ADR 0025 O4, #306); the page keeps the UI. Backend (ADR 0025 O2): WebGPU where the browser offers
// it, else WebGL 2, else WebGL 1; `?backend=webgl` keeps WebGL.
let revision = 0;
const zoom = await openZoomViewer($('canvas'), {
  prefer: new URLSearchParams(globalThis.location?.search ?? '').get('backend') === 'webgl' ? 'webgl2' : undefined,
  revision,
  // The clusters drawn structured now; their layered layouts are the scenes the scene view draws.
  candidates: () => shown.keys(),
  sceneFor: id => scenes.get(sceneKey(id)),
  enabled: () => $('continuous').checked,
  near: {svg: true},
  scene: {hostId: 'scene-zoom', hostBackground: 'rgb(12,16,24)', background: [0.047, 0.063, 0.094, 1]},
  onSelect: (_, i, e) => select(i, e),
  onHover: (_, i, e) => hover(i, e),
  onEnter: (id, {backend}) => status(`${nameOf(model, model.index.get(id))}: scene view (${backend}); zoom out to return to the overview`),
  onLeave: id => status(`${nameOf(model, model.index.get(id))}: back in the overview`),
});
let graph = null, model = null, renderer = null, focus = -1, selected = -1;
// `epoch` changes with every new overview: replies for an older one are dropped.
let epoch = 0;
/** The user's decisions (node id → collapsed, organic or structured) and flow directions (node id → lr, rl, tb, bt). */
const decisions = new Map(), directions = new Map();
/** The outline per node kind (drawing only), kept across graphs of the same kinds. */
const shapes = {};
/** Layered layouts by `id|direction`, and the keys whose layout failed. */
const scenes = new Map(), failed = new Set();
/** Clusters drawn structured now (id → layout key), clusters the overview gave the room of their layout (ids), clusters
 * collapsed now (indices). */
let shown = new Map(), grown = new Set(), collapsed = new Set();
/** The data's config set (its `overview` part holds the rules), the rules now, and the undo and redo stacks. */
let baseConfig = null, rules = {};
const undo = [], redo = [];

// Settings of the panel, remembered in this browser (a convenience; the page works without).
const LAYOUT = ['node-radius', 'gap', 'padding', 'charge', 'gravity', 'communities', 'satellites', 'hub-links'];
const ZOOM = ['levels', 'collapse-px', 'structure-share', 'limit', 'scene-unit'];
const DEFAULTS = {'node-radius': 4, gap: 2, padding: 6, charge: 0.05, gravity: 0.1, communities: 120, satellites: 0, 'hub-links': 0,
  levels: '', 'collapse-px': 14, 'structure-share': 35, limit: 300, 'scene-unit': 0.2};
const STORE = 'arqlet-overview-settings';
function loadSettings() {
  try {
    const saved = JSON.parse(localStorage.getItem(STORE) ?? '{}');
    for (const id of [...LAYOUT, ...ZOOM]) if (saved[id] !== undefined) $(id).value = saved[id];
    if (saved.auto !== undefined) $('auto').checked = saved.auto;
    if (saved.chains !== undefined) $('chains').checked = saved.chains;
    if (saved.busRows !== undefined) $('bus-rows').checked = saved.busRows;
    if (saved.columns !== undefined) $('columns').checked = saved.columns;
  } catch { /* no storage: the defaults */ }
}
function saveSettings() {
  try {
    const out = {auto: $('auto').checked, chains: $('chains').checked, busRows: $('bus-rows').checked, columns: $('columns').checked};
    for (const id of [...LAYOUT, ...ZOOM]) out[id] = $(id).value;
    localStorage.setItem(STORE, JSON.stringify(out));
  } catch { /* no storage */ }
}
const number = id => Number($(id).value);
const limit = () => number('limit');

/** The graph the grouping runs on: the loaded graph, or its leaves without containers (`lensGraph`). Same object for the same grouping. */
const viewGraph = () => lensGraph($('grouping').value, graph);

/** The engine where the mode says: the WASM worker or the backend. */
function engine() {
  if ($('mode').value === 'backend') return backendEngine ??= httpRun('/api');
  return workerEngine ??= workerRun(createEngineWorker('/generated/arqlet.wasm'));
}

/** Runs one engine request where the mode says. */
const execute = request => engine()(request);

// The overview session of the mode (ADR 0019 for the overview): the graph is sent once and stays in the engine; a
// relayout and a change of room send only what changed.
let overviews = null, overviewsMode = null, overviewsGraph = null;
// The lens the session was last given (`lenses` travel once: the client resends them itself when a request names the lens only).
let lensesGiven = null;
// The numbers as typed arrays (provisional, ADR 0019 step 4): only where the engine keeps columns, the WASM worker; the
// backend answers JSON arrays, so the box does nothing there.
const columnar = () => $('mode').value === 'browser' && $('columns').checked;
function overviewSession() {
  const mode = `${$('mode').value}${columnar() ? ':columns' : ''}`;
  if (overviews && overviewsMode === mode) return overviews;
  overviews?.close().catch(() => {});
  overviews = createOverviewSession(engine(), {columns: columnar()});
  overviewsMode = mode;
  overviewsGraph = null;
  return overviews;
}

/** An overview of `graph`: on the graph the session has, else opening it (a continuation then sends the positions). */
async function overviewOf(extra = {}) {
  const session = overviewSession();
  // The grouping the request was made for: the answer says the session has this lens only while the select still names it (a quick
  // switch from A to B must not mark B as given because A's answer arrived last).
  const name = $('grouping').value;
  const given = result => { lensesGiven = lensGivenAfter(lensesGiven, {session, graph, name, selected: $('grouping').value, ok: result.ok}); };
  if (overviewsGraph === viewGraph()) {
    const result = await session.layOut(request(extra));
    given(result);
    return result;
  }
  overviewsGraph = viewGraph();
  const o = model?.overview;
  // A new session has no earlier overview: a carry continues from the places of the model by id (`start.nodes`), other
  // continuations (settle, moved) from its positions; never both.
  const start = !extra.start || !o ? undefined : extra.start.carry ? {nodes: carryPlaces(o)} : {...extra.start, x: o.x, y: o.y, r: o.r};
  const result = await session.open(viewGraph(), request({...extra, ...(start ? {start} : {})}));
  given(result);
  if (!result.ok && overviewsGraph === viewGraph()) overviewsGraph = null;
  return result;
}

async function sources() {
  const list = [{label: 'Demo graph', url: '/generated/graph.json'}];
  try {
    const index = await (await fetch('/generated/overview/index.json')).json();
    for (const d of index) {
      list.push({label: `${d.title} (${d.nodes.toLocaleString()} nodes)`, url: `/generated/overview/${d.file}`,
        config: d.configSet ? `/generated/overview/${d.configSet}` : null});
    }
  } catch { /* no generated datasets: the demo graph only */ }
  try {
    // Local examples (server.py --local-examples, data kept outside the repository) that ask for the overview.
    const local = await (await fetch('/local/index.json')).json();
    for (const d of local.filter(d => d.overview).reverse()) list.splice(1, 0, {label: `${d.title} (${d.nodes.toLocaleString()} nodes)`, url: d.url});
  } catch { /* no local examples */ }
  $('source').replaceChildren(...list.map(s => {
    const option = new Option(s.label, s.url);
    option.dataset.config = s.config ?? '';
    return option;
  }));
  if (list.length > 1) $('source').selectedIndex = 1;
}

/** The data's config set: the one the dataset names, else the shipped preset `auto`. Its rules fill the rules table. */
async function loadConfig(url = $('source').selectedOptions[0]?.dataset.config) {
  try {
    baseConfig = url ? await (await fetch(url)).json()
      : (await (await fetch('/generated/presets/index.json')).json()).find(p => p.id === 'auto')?.configSet ?? null;
  } catch { baseConfig = null; }
  rules = {...(baseConfig?.overview?.rules ?? {})};
  if (baseConfig?.overview?.auto !== undefined) $('auto').checked = baseConfig.overview.auto;
}

/** The layout options, the config set and the intent a request carries; the engine checks them (ADR 0015). */
function request(extra = {}) {
  const options = {nodeRadius: number('node-radius'), gap: number('gap'), padding: number('padding'),
    charge: number('charge'), gravity: number('gravity'), communities: number('communities'),
    ...(number('satellites') > 0 ? {satellites: Math.min(1, number('satellites'))} : {}),
    ...(number('hub-links') > 0 ? {hubs: {minLinks: Math.round(number('hub-links'))}} : {}),
    ...($('chains').checked ? {chains: true} : {}),
    ...($('bus-rows').checked ? {busRows: true} : {})};
  // Leaf shape and colouring (ADR 0034 sections 14 and 17): a box gives the leaf's radius, so a disc's `nodeRadius` is not sent with it.
  const shape = $('leaf-shape').value, colorBy = colorByOption($('color-by').value, FLAT.has($('grouping').value), graph ? topDimension(graph) : 'top');
  const values = {threads: 4, options: {...layoutOptionsFor(options, shape), ...(colorBy ? {colorBy} : {})}, ...leafShapeRequest(shape), intent: {decisions: Object.fromEntries(decisions)}, ...groupingRequest(), ...extra};
  // The level of detail travels in the config set, so that the engine checks it (a config set needs its base: without
  // one it acts in the viewer only).
  const levelOfDetail = levelOfDetailOf();
  if (baseConfig) values.configSet = {...baseConfig, overview: {rules, auto: $('auto').checked, ...(levelOfDetail ? {levelOfDetail} : {})}};
  return values;
}

/** The grouping's request fields: the lens, and its definition only when this session has not been given it for this graph. */
function groupingRequest() {
  const name = $('grouping').value, fields = groupingRequestOf(name, graph);
  const given = lensesGiven && lensesGiven.session === overviews && lensesGiven.graph === graph && lensesGiven.name === name;
  return given ? {lens: fields.lens} : fields;
}

/** What the page shows, as `data-*` attributes of the body: read by the browser checks (`browser-checks/overview-grouping.mjs`) only: the grouping, the roots and the groups of the drawing. */
function publish(overview) {
  const ids = Array.from(overview.ids);
  document.body.dataset.grouping = $('grouping').value || 'containment';
  document.body.dataset.clusters = String(ids.filter((_, i) => model.children[i].length).length);
  document.body.dataset.roots = JSON.stringify(ids.filter((_, i) => overview.parent[i] < 0));
  document.body.dataset.groups = JSON.stringify(ids.filter(id => id.startsWith('group:')));
  $('grouping-info').textContent = GROUPING_HINTS[$('grouping').value];
  renderAppearance(overview);
}

/** The legend of the colouring and the `data-*` attributes of the appearance (read by the browser checks). */
function renderAppearance(overview) {
  const legend = legendOf(overview), d = document.body.dataset;
  d.leafShape = $('leaf-shape').value;
  d.boxes = String(overview.boxWidth ? Array.from(overview.boxWidth).filter(w => w > 0).length : 0);
  d.edgeWeights = String(overview.edgeWeight ? Array.from(overview.edgeWeight).filter(w => w > 1).length : 0);
  d.ports = String(overview.ports?.ids?.length ?? 0);
  d.colorBy = overview.colors?.source ?? '';
  d.legend = JSON.stringify(legend ? legend.map(e => e.value) : []);
  d.purity = JSON.stringify(overview.purity ? Array.from(overview.purity.share).filter(x => x >= 0).length : 0);
  $('legend').replaceChildren(...(legend ?? []).slice(0, 40).map(({value, colour, nodes}) => {
    const item = document.createElement('span'), swatch = document.createElement('i');
    item.className = 'k';
    swatch.style.background = cssColour(colour);
    item.append(swatch, `${value} (${nodes.toLocaleString()})`);
    return item;
  }), ...(legend && legend.length > 40 ? [`… and ${legend.length - 40} more values`] : []));
}

/** A new layout of the graph. The user's decisions are kept unless `fresh` (a new graph). `extra` joins the request. */
async function layOut(fresh = true, extra = {}) {
  const ticket = ++epoch;
  $('run').disabled = $('relayout').disabled = true;
  scenes.clear(); zoom.setRevision(++revision); failed.clear(); shown = new Map(); grown = new Set(); collapsed = new Set(); roomKey = '';
  if (fresh) { decisions.clear(); directions.clear(); undo.length = 0; redo.length = 0; selected = -1; }
  try {
    if (!graph) { graph = await (await fetch($('source').value)).json(); await loadConfig(); }
    status(`Laying out ${graph.nodes.length.toLocaleString()} nodes, ${graph.edges.length.toLocaleString()} edges …`);
    const started = performance.now();
    if (fresh) overviewsGraph = null;
    // Built in steps: a rough overview of the top levels first, shown at once, while the whole one is laid out.
    let rough = null;
    // The rough first picture is for the plain disc view: it is skipped when a grouping, a leaf shape or a colouring is chosen.
    const cut = fresh && $('progressive').checked && !$('grouping').value && $('leaf-shape').value === 'disc' && !$('color-by').value ? coarseGraph(graph, {limit: 600, radius: number('node-radius')}) : null;
    if (cut) {
      const quick = await execute({op: 'overview', graph: cut.graph, options: request().options, radii: cut.radii, threads: 4});
      if (ticket !== epoch) return;
      if (quick.ok) {
        rough = quick.overview;
        showRough(rough, cut.graph, cut.radii);
        status(`Rough overview of the top ${cut.cut + 1} levels (${cut.graph.nodes.length.toLocaleString()} nodes) in ${((performance.now() - started) / 1000).toFixed(2)} s; the whole one follows …`);
      }
    }
    const result = await overviewOf(extra);
    if (ticket !== epoch || result.stale) return;
    if (!result.ok) throw Error(result.error);
    const elapsed = performance.now() - started;
    if (rough) bloom(result.overview, rough);
    else show(result.overview, !fresh && !!extra.start?.carry && !!renderer);
    publish(result.overview);
    const s = result.overview.stats;
    const left = FLAT.has($('grouping').value) ? containerEdges(graph).length : 0;
    status(`${s.nodes.toLocaleString()} nodes in ${s.containers.toLocaleString()} clusters` +
      (left ? `, ${left.toLocaleString()} edges to containers left out` : '') +
      (s.communities ? ` (${s.communities} found as communities)` : '') + `, ${s.edges.toLocaleString()} edges` +
      ` (${s.unresolvedEdges} unresolved left out) · ${(elapsed / 1000).toFixed(2)} s in this browser, including transfer`);
    const unknown = result.overview.representation?.unknownKinds ?? [];
    if (unknown.length) status(`Rules for kinds this graph does not have: ${unknown.join(', ')}`);
  } catch (e) {
    if (ticket === epoch) status(e.message);
  } finally {
    if (ticket === epoch) $('run').disabled = $('relayout').disabled = false;
  }
}

/**
 * Draws an overview. A continuation (`keep`) of the same graph is animated: the drawing moves to its new places, and the
 * view moves with `anchor` (a node index), so that this cluster stays where it is on screen; the zoom stays as the user
 * set it.
 */
function show(overview, keep = false, anchor = -1, showWhole = -1) {
  const next = overviewModel(overview, resolvedEdgeIds(viewGraph()));
  // What the numbers of the model are (`Float64Array` with typed arrays, `Array` with JSON), for the browser checks.
  document.body.dataset.numbers = overview.x.constructor.name;
  if (keep && renderer) {
    const view = renderer.view, o = model.overview, c = $('canvas');
    // One move: to the new layout and, for a cluster the user just structured, to the view that shows it whole.
    const target = showWhole >= 0 ? viewOf(next, showWhole, c.clientWidth, c.clientHeight)
      : anchor >= 0
        ? {...view, centreX: view.centreX + overview.x[anchor] - o.x[anchor], centreY: view.centreY + overview.y[anchor] - o.y[anchor]}
        : view;
    model = next;
    renderer.morph(next, {duration: MORPH, view: target});
    renderRules();
    renderPanel();
    crumbs();
    return;
  }
  model = next;
  renderer = zoom.setOverview(model, {
    renderer: {labels: $('labels'), onView: () => schedule(), shapes, background: canvasBackground(), edgeFade: edgeFade(), galaxy: $('galaxy').checked, structured: $('scene-look').checked ? 'scene' : 'cluster'},
    navigation: {onDoubleClick: zoomInto, onNodeDrag: dragNode, draggable, lens: lensSettings, idle: idleSettings()},
  });
  if ($('orbit').checked) renderer.setOrbit({yaw: 0.35, pitch: 0.25});
  renderer.setNames({nodes: $('node-names').checked, details: $('node-details').checked});
  focus = -1;
  zoomTo(-1);
  renderRules();
  renderPanel();
  crumbs();
}

/** The rough overview (`coarseGraph`), drawn while the whole one is laid out; it takes no clicks. */
function showRough(overview, roughGraph, cut) {
  model = overviewModel(overview, resolvedEdgeIds(roughGraph));
  renderer = zoom.setOverview(model, {
    renderer: {labels: $('labels'), onView: () => {}, shapes, background: canvasBackground(), edgeFade: edgeFade(), galaxy: $('galaxy').checked, structured: $('scene-look').checked ? 'scene' : 'cluster', edgeAlpha: 0.5},
    navigation: {}, handOver: false, interactive: false,
  });
  // The view that holds every disc (the extent of the places, not the root's radius: the radii a host set for the cut
  // containers can reach past it).
  const c = $('canvas'), o = model.overview;
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  for (let i = 0; i < o.ids.length; i++) {
    x0 = Math.min(x0, o.x[i] - o.r[i]); x1 = Math.max(x1, o.x[i] + o.r[i]);
    y0 = Math.min(y0, o.y[i] - o.r[i]); y1 = Math.max(y1, o.y[i] + o.r[i]);
  }
  const scale = 0.92 * Math.min(c.clientWidth / Math.max(x1 - x0, 1), c.clientHeight / Math.max(y1 - y0, 1));
  renderer.setView({centreX: (x0 + x1) / 2, centreY: (y0 + y1) / 2, scale});
  // A cut container stands for what it holds: drawn as a collapsed cluster (a glow, a filled disc), not as a leaf.
  renderer.setState({collapsed: new Set(Object.keys(cut).map(id => model.index.get(id)).filter(i => i !== undefined))});
}

/** The whole overview after the rough one: every node starts at its rough ancestor's place and moves to its own. */
function bloom(overview, rough) {
  const from = renderer.view;
  show(overview);
  const to = renderer.view;
  renderer.morph(overviewModel(bloomStart(overview, rough), resolvedEdgeIds(viewGraph())), {duration: 0, view: from});
  renderer.morph(model, {duration: 1400, view: to});
}

/** The key of a cluster's layered layout: its id and the flow it is laid out in. */
function sceneKey(id) {
  const direction = directions.get(id) ?? flowDirectionOf(model, model.index.get(id)) ?? '';
  return `${id}|${direction}`;
}

/** The overview's radius for a cluster the user structured: its layered layout's box at the panel's size. */
function radiusOf(id, key) {
  const frame = frameOf(model, model.index.get(id), scenes.get(key));
  return (Math.hypot(frame.width, frame.height) / 2) * number('scene-unit') / 0.94 + 2;
}

// The policy runs after the view has rested for a moment, and one change at a time; a change meanwhile runs it again.
let timer = 0, busy = false, dirty = false, pointer = null, zoomAfter = null, roomKey = '';
function schedule() { clearTimeout(timer); timer = setTimeout(evaluate, 140); }

// Continuous zoom (ADR 0025 O4): the zoom viewer hands over to the scene view of a structured cluster that covers the view
// and back (`zoomViewer`, `candidates`, `sceneFor` above); the page keeps the switch in the panel.

async function evaluate() {
  if (!model) return;
  if (busy) { dirty = true; return; }
  const c = $('canvas');
  const current = new Set([...shown.keys()].map(id => model.index.get(id)));
  // The focus is where the pointer was when the view last changed under it; else the view's centre.
  const focusPoint = pointer ? renderer.world(...pointer) : null;
  const wanted = representationsOf(model, renderer.view, c.clientWidth, c.clientHeight, {
    decisions, rules, auto: $('auto').checked, limit: limit(), current, focus: focusPoint,
    collapsePixels: number('collapse-px'), structureShare: number('structure-share') / 100, levelOfDetail: levelOfDetailOf(),
  });
  if (!sameSet(wanted.collapsed, collapsed)) { collapsed = wanted.collapsed; redraw(FADE); }
  const want = new Map([...wanted.structured].map(i => [model.overview.ids[i], sceneKey(model.overview.ids[i])]));
  const add = [...want].filter(([id, key]) => shown.get(id) !== key && !failed.has(key)).map(([id]) => id);
  const remove = [...shown.keys()].filter(id => !want.has(id));
  // Only what the user structured gets the room of its layout; the key records which layouts and at which size.
  const user = id => decisions.get(id) === 'structured';
  const growKey = () => [...shown].filter(([id]) => user(id)).map(([id, key]) => `${key}@${number('scene-unit')}`).sort().join(',');
  if (!add.length && !remove.length && growKey() === roomKey) { renderPanel(); return; }
  busy = true;
  try {
    const ticket = epoch;
    const next = new Map([...shown].filter(([id]) => want.has(id) && !add.includes(id)));
    // At most four new layered layouts per step; the next evaluation takes the rest.
    for (const id of add.slice(0, 4)) {
      const key = want.get(id);
      if (!scenes.has(key)) {
        status(`${nameOf(model, model.index.get(id))}: layered layout …`);
        const scene = await layered(id, key);
        if (ticket !== epoch) return;
        if (!scene) { failed.add(key); continue; }
        scenes.set(key, scene);
        zoom.invalidate(id);
      }
      next.set(id, key);
    }
    if (add.length > 4) dirty = true;
    shown = next;
    // The change of representation blends in first (a new layout in the disc it has), then the room changes, moving.
    redraw(FADE);
    const nextRoom = growKey();
    if (nextRoom !== roomKey) {
      // A decision of the user changed the room a cluster needs: the overview makes room, nothing else moves.
      const anchor = model.index.get([...shown.keys()].find(user) ?? add[0] ?? remove[0]);
      const radii = Object.fromEntries([...shown].filter(([id]) => user(id)).map(([id, key]) => [id, radiusOf(id, key)]));
      // A cluster that gives room back lets its neighbours settle into it; the move is animated, so they may.
      const settle = [...grown].some(id => !(id in radii) || radii[id] < model.overview.r[model.index.get(id)] - 0.01);
      const result = await overviewOf({radii, start: {settle}});
      if (ticket !== epoch || result.stale) return;
      if (!result.ok) { status(result.error); return; }
      roomKey = nextRoom;
      grown = new Set(Object.keys(radii));
      const into = zoomAfter && grown.has(zoomAfter) ? model.index.get(zoomAfter) : -1;
      if (into >= 0) { focus = into; pointer = null; }
      show(result.overview, true, anchor, into);
    }
    zoomAfter = null;
    const changes = [...add.slice(0, 4).map(id => `${nameOf(model, model.index.get(id))}: structured`), ...remove.map(id => `${nameOf(model, model.index.get(id))}: open`)];
    if (changes.length) status(changes.join(' · '));
    renderPanel();
  } finally {
    busy = false;
    if (dirty) { dirty = false; schedule(); }
  }
}

/** The layered layout of a cluster's excerpt (with border ports, in its flow), or null with the error in the status line. */
async function layered(id, key) {
  const direction = key.split('|').at(-1) || null;
  const {graph: excerpt, options} = structuredExcerpt(viewGraph(), model, id, {direction});
  const imported = await execute({op: 'import', graph: excerpt, limit: excerpt.nodes.length, options});
  const scene = imported.ok ? await execute({op: 'scene', snapshot: imported.snapshot}) : imported;
  if (!scene.ok) { status(`${nameOf(model, model.index.get(id))}: ${scene.error}`); return null; }
  return scene.scene;
}

function sameSet(a, b) { return a.size === b.size && [...a].every(x => b.has(x)); }

/** Draws the representations now; with `fade` (milliseconds) the change blends in. */
function redraw(fade = 0) {
  const expanded = new Map();
  for (const [id, key] of shown) if (scenes.has(key)) expanded.set(model.index.get(id), {scene: scenes.get(key)});
  renderer.setState({expanded, collapsed, selected, trace: pathAnswer ? pathOf(model, pathAnswer, {fade: $('path-fade').checked}) : null}, {fade});
}

// Path (provisional): a trace or neighbourhood on the whole graph, from the overview session; drawn in amber over the
// discs that show it now, and revealed by opening the clusters on the way.
let pathAnswer = null;
async function runPath(request) {
  const session = overviewSession();
  if (overviewsGraph !== viewGraph()) { $('path-info').textContent = 'Lay the graph out first.'; return; }
  const answer = request.op === 'trace'
    ? await session.trace(request.from, request.to, {mode: request.mode})
    : await session.neighbourhood(request.nodeId, {hops: request.hops, direction: request.direction});
  if (!answer.ok) { $('path-info').textContent = `Not traced: ${answer.error}`; return; }
  const found = request.op !== 'trace' || answer.found;
  pathAnswer = found ? answer : null;
  $('path-info').textContent = !found ? 'No path between these nodes, in either direction.'
    : request.op === 'trace'
      ? `${answer.length} step${answer.length === 1 ? '' : 's'}${answer.reversed ? ' (from To to From)' : ''} · ${answer.nodes.length} nodes, ${answer.edges.length} edges.`
      : `${answer.nodes.length} nodes and ${answer.edges.length} edges within ${request.hops} hop${request.hops === 1 ? '' : 's'}.`;
  $('path-reveal').disabled = !pathAnswer; $('path-clear').disabled = false;
  redraw(FADE);
  if (pathAnswer) {
    const path = pathOf(model, pathAnswer);
    const c = $('canvas');
    renderer.morph(model, {duration: MORPH, view: viewOfNodes(model, path.nodes, c.clientWidth, c.clientHeight)});
  }
}
$('path-trace').onclick = () => {
  const from = $('path-from').value.trim(), to = $('path-to').value.trim();
  if (!from || !to) { $('path-info').textContent = 'Choose a node for From and for To.'; return; }
  runPath({op: 'trace', from, to, mode: $('path-mode').value});
};
$('path-near').onclick = () => {
  const nodeId = $('path-from').value.trim();
  if (!nodeId) { $('path-info').textContent = 'Choose a node for From.'; return; }
  runPath({op: 'neighbourhood', nodeId, hops: Math.max(0, Math.min(20, Math.round(Number($('path-hops').value) || 0))), direction: $('path-direction').value});
};
$('path-from-selected').onclick = () => { if (selected >= 0) $('path-from').value = label(selected); };
$('path-to-selected').onclick = () => { if (selected >= 0) $('path-to').value = label(selected); };
$('path-fade').onchange = () => { if (pathAnswer) redraw(); };
$('path-clear').onclick = () => { pathAnswer = null; $('path-info').textContent = ''; $('path-reveal').disabled = $('path-clear').disabled = true; redraw(FADE); };
// Reveal: every cluster that holds a node of the path is opened (the user's decision, with undo), then the view follows.
$('path-reveal').onclick = () => {
  if (!pathAnswer) return;
  remember();
  for (const [id, representation] of revealPathDecisions(model, pathOf(model, pathAnswer))) decisions.set(id, representation);
  schedule();
  renderPanel();
};

/** Shows cluster `i` (-1: everything); `smooth` moves there over the morph's time. */
function zoomTo(i, smooth = false) {
  // A zoom to a cluster focuses its centre, not where the pointer last was.
  pointer = null;
  const c = $('canvas');
  const view = viewOf(model, i, c.clientWidth, c.clientHeight);
  if (smooth) renderer.morph(model, {duration: MORPH, view});
  else { renderer.view = view; renderer.resize(); }
  schedule();
}

function label(i) { return model.overview.ids[i]; }
function kindOf(i) { const o = model.overview; return o.kinds && o.kind ? o.kinds[o.kind[i]] : null; }
/** The cluster a click on node `i` means: the node if it is a cluster (else its parent), as the top of its chain. */
function clusterOf(i) {
  const c = i < 0 ? -1 : model.children[i].length ? i : model.overview.parent[i];
  return c < 0 ? -1 : model.chainTop[c];
}

/** The depth from which clusters are collapsed until opened, or null. */
function levelOfDetail() {
  const value = $('levels').value.trim();
  return value === '' || !(Number(value) >= 0) ? null : Math.floor(Number(value));
}
/** The level of detail as the engine and `representationsOf` take it, or null. */
function levelOfDetailOf() {
  const depth = levelOfDetail();
  return depth === null ? null : {depth};
}

/** How cluster `i` is shown now, and why. */
function representationOf(i) {
  const id = label(i);
  const now = shown.has(id) ? 'structured' : collapsed.has(i) ? 'collapsed' : 'open';
  const level = levelOfDetail();
  const why = decisions.has(id) ? 'your choice' : rules[kindOf(i)] ? `rule for ${kindOf(i)}`
    : level !== null && model.depth[i] >= level ? `level of detail ${level}` : $('auto').checked ? 'by zoom' : 'default';
  return {now, why};
}

function hover(i, e) {
  const tip = $('tip');
  const scene = renderer.pickScene(e.clientX, e.clientY);
  let text = null;
  if (scene?.node) text = `${scene.node.label || scene.node.id} · ${scene.node.kind}`;
  else if (i >= 0) {
    const kids = model.children[i].length;
    const name = nameOf(model, i);
    const {now, why} = kids ? representationOf(i) : {};
    const part = kids ? partitionText(model.overview, i) : '';
    text = kids ? `${name} · ${model.size[i].toLocaleString()} nodes · ${now}, ${why}${part ? ` · ${part}` : ''}` : nameOf(model, i);
  }
  if (!text) { tip.style.display = 'none'; return; }
  tip.textContent = text;
  const rect = $('stage').getBoundingClientRect();
  tip.style.left = `${e.clientX - rect.left + 12}px`; tip.style.top = `${e.clientY - rect.top + 12}px`;
  tip.style.display = 'block';
}

/** A click selects a cluster (a leaf: its cluster); shift-click collapses it or opens it again. */
function select(i, event) {
  const cluster = clusterOf(i);
  if (event?.shiftKey && cluster >= 0) {
    decide(cluster, collapsed.has(cluster) || decisions.get(label(cluster)) === 'collapsed' ? 'organic' : 'collapsed');
    return;
  }
  // A click on the empty background (not a pan: the renderer sends no click for those) deselects.
  selected = cluster;
  redraw();
  renderPanel();
}

/**
 * What a drag that starts over node `i` moves: inside the selected cluster, that cluster with all it holds (click a
 * cluster first to move it); a collapsed cluster as a whole; else a leaf itself; else nothing, and the drag pans.
 */
function draggable(i) {
  if (i < 0) return -1;
  for (let k = i; k >= 0; k = model.overview.parent[k]) if (k === selected) return selected;
  // A collapsed cluster is one thing on the screen (one disc, one glow): it moves as a whole.
  for (let k = i; k >= 0; k = model.overview.parent[k]) if (renderer?.collapsed.has(k)) return k;
  return model.children[i].length ? -1 : i;
}

/**
 * Dragging a node (a leaf, or the selected cluster with what it holds): it follows the pointer; at the release the
 * overview is laid out again from where everything is, with the node held where it was put, so that its cluster settles
 * around it (`start.moved`).
 */
let dragFrame = 0;
// Live while dragging: the latest pointer place not yet sent, whether a request is out, and the gesture's number (an
// answer of an earlier gesture, or one that arrives after the release, is dropped).
let dragAt = null, dragBusy = false, dragGesture = 0, dragging = false;
async function dragNode(i, x, y, phase) {
  if (phase === 'move') {
    if (!dragging) { dragging = true; dragGesture++; }
    dragAt = {i, x, y};
    preview();
    if ($('live-drag').checked) follow(dragGesture);
    return;
  }
  dragging = false;
  dragAt = null;
  cancelAnimationFrame(dragFrame);
  const id = model.overview.ids[i];
  const result = await overviewOf({start: {moved: {[id]: {x, y}}}});
  if (!result.ok) { status(result.error); return; }
  show(result.overview, true);
  status(`${nameOf(model, i)} moved; its cluster settled around it`);
}

/** Draws the dragged node (with what it holds) under the pointer on the latest positions, at the next frame. */
function preview() {
  cancelAnimationFrame(dragFrame);
  dragFrame = requestAnimationFrame(() => {
    if (!dragAt) return;
    const {i, x, y} = dragAt, o = model.overview, xs = Array.from(o.x), ys = Array.from(o.y);
    const dx = x - o.x[i], dy = y - o.y[i];
    for (const k of [i, ...descendantsOf(i)]) { xs[k] += dx; ys[k] += dy; }
    renderer.morph(overviewModel({...o, x: xs, y: ys}, resolvedEdgeIds(viewGraph())), {duration: 0});
  });
}

/**
 * The neighbours follow while dragging: one request at a time, each with the latest pointer place; its answer becomes
 * the model (the next request settles on from there), and the dragged node is drawn under the pointer again.
 */
async function follow(gesture) {
  if (dragBusy) return;
  dragBusy = true;
  try {
    while (dragging && gesture === dragGesture && dragAt) {
      const {i, x, y} = dragAt, id = model.overview.ids[i];
      const result = await overviewOf({start: {moved: {[id]: {x, y}}}});
      if (!dragging || gesture !== dragGesture) break;
      if (!result.ok) { status(result.error); break; }
      model = overviewModel(result.overview, resolvedEdgeIds(viewGraph()));
      preview();
      // The pointer did not move since: nothing more to send until it does.
      if (dragAt && dragAt.x === x && dragAt.y === y) break;
    }
  } finally {
    dragBusy = false;
  }
}

/** The indices below node `i`. */
function descendantsOf(i) {
  const out = [], stack = [...model.children[i]];
  while (stack.length) { const k = stack.pop(); out.push(k); stack.push(...model.children[k]); }
  return out;
}

/** A double-click zooms into a cluster, and opens it when it is collapsed (one level more). */
function zoomInto(i) {
  const cluster = clusterOf(i);
  if (cluster < 0) return;
  if (collapsed.has(cluster)) decide(cluster, 'organic');
  selected = focus = cluster;
  redraw();
  zoomTo(cluster, true);
  crumbs();
  renderPanel();
}

/** Records the decisions before a change, for undo. */
function remember() {
  undo.push({decisions: new Map(decisions), directions: new Map(directions)});
  if (undo.length > 50) undo.shift();
  redo.length = 0;
  updateHistory();
}

function updateHistory() { $('undo').disabled = !undo.length; $('redo').disabled = !redo.length; }

/** The user's decision for cluster `i` ('': automatic again). */
function decide(i, representation) {
  const id = label(i);
  if ((decisions.get(id) ?? '') === representation) return;
  remember();
  if (representation) decisions.set(id, representation); else decisions.delete(id);
  // A cluster the user structures is shown whole once it has made its room.
  if (representation === 'structured') zoomAfter = id;
  selected = i;
  schedule();
  renderPanel();
}

function renderPanel() {
  const i = selected, buttons = [...document.querySelectorAll('[data-rep]')];
  document.body.dataset.selected = i >= 0 ? label(i) : '';
  $('zoom-cluster').disabled = $('direction').disabled = i < 0 || !model;
  updateHistory();
  if (i < 0 || !model) {
    $('cluster-name').textContent = 'Click a cluster to select it.';
    $('cluster-info').textContent = 'Double-click zooms into it (and opens it when collapsed). Shift-click collapses or opens it.';
    for (const b of buttons) { b.disabled = true; b.setAttribute('aria-pressed', 'false'); }
    return;
  }
  const id = label(i), {now, why} = representationOf(i), decided = decisions.get(id) ?? '';
  $('cluster-name').textContent = nameOf(model, i);
  $('cluster-name').title = id;
  $('cluster-info').textContent = `${model.size[i].toLocaleString()} nodes, ${model.children[i].length} children` +
    (kindOf(i) ? `, kind ${kindOf(i)}` : '') + ` · now ${now}, ${why}`;
  for (const b of buttons) {
    b.setAttribute('aria-pressed', String(b.dataset.rep === decided));
    b.disabled = b.dataset.rep === 'structured' && model.size[i] > limit();
  }
  $('direction').value = directions.get(id) ?? '';
}

/** One row per kind of container in the graph: automatic, or a representation for every cluster of that kind. */
function renderRules() {
  const o = model.overview, kinds = new Set(), containers = new Set();
  for (let i = 0; i < model.n; i++) {
    if (!o.kinds) break;
    kinds.add(o.kinds[o.kind[i]]);
    if (model.children[i].length) containers.add(o.kinds[o.kind[i]]);
  }
  for (const kind of Object.keys(rules)) kinds.add(kind);
  $('rules').replaceChildren(...[...kinds].sort().map(kind => {
    const row = document.createElement('tr'), name = document.createElement('td'), cell = document.createElement('td');
    const form = document.createElement('td');
    name.textContent = kind;
    // The outline of this kind's discs: drawing only, the layout stays the same.
    const outline = document.createElement('select');
    outline.setAttribute('aria-label', `Shape of ${kind}`);
    for (const value of OUTLINES) outline.add(new Option(value, value));
    outline.value = shapes[kind] ?? 'circle';
    outline.onchange = () => {
      if (outline.value === 'circle') delete shapes[kind]; else shapes[kind] = outline.value;
      renderer?.setShapes(shapes);
    };
    form.append(outline);
    const choice = document.createElement('select');
    choice.disabled = !containers.has(kind);
    choice.setAttribute('aria-label', `Rule for ${kind}`);
    for (const [value, text] of [['', 'automatic'], ['collapsed', 'collapsed'], ['organic', 'open'], ['structured', 'structured']]) choice.add(new Option(text, value));
    choice.value = rules[kind] ?? '';
    choice.onchange = () => { if (choice.value) rules[kind] = choice.value; else delete rules[kind]; schedule(); renderPanel(); };
    cell.append(choice);
    row.append(name, cell, form);
    return row;
  }));
}

function crumbs() {
  const path = [];
  // A chain is one step, named by its top.
  for (let i = focus; i >= 0; i = model.overview.parent[i]) if (model.chainTop[i] === i) path.unshift(i);
  const button = (text, i) => { const b = document.createElement('button'); b.textContent = text; b.onclick = () => { focus = i; zoomTo(i, true); crumbs(); }; return b; };
  $('crumbs').replaceChildren(button('All', -1), ...path.map(i => button(nameOf(model, i), i)));
}

function step(from, to) {
  if (!from.length || !model) return;
  to.push({decisions: new Map(decisions), directions: new Map(directions)});
  const back = from.pop();
  decisions.clear(); directions.clear();
  for (const [id, value] of back.decisions) decisions.set(id, value);
  for (const [id, value] of back.directions) directions.set(id, value);
  schedule();
  renderPanel();
}

$('run').onclick = () => layOut(true);
// A switch of the grouping lays the same graph out again under another lens; the places carry over by id.
$('grouping').onchange = () => { if (graph) layOut(false, {start: {carry: true}}); };
// The same for the leaf shape and the colouring: a new layout of the same hierarchy, the places carried over by id.
$('leaf-shape').onchange = $('color-by').onchange = () => { if (graph) layOut(false, {start: {carry: true}}); };
$('relayout').onclick = () => { saveSettings(); layOut(false); };
$('defaults').onclick = () => {
  for (const [id, value] of Object.entries(DEFAULTS)) $(id).value = value;
  $('chains').checked = false;
  $('bus-rows').checked = false;
  saveSettings();
  schedule();
};
for (const id of ZOOM) $(id).onchange = () => { saveSettings(); schedule(); renderPanel(); };
$('auto').onchange = () => { saveSettings(); schedule(); renderPanel(); };
for (const b of document.querySelectorAll('[data-rep]')) b.onclick = () => { if (selected >= 0) decide(selected, b.dataset.rep); };
$('direction').onchange = () => {
  if (selected < 0) return;
  remember();
  const id = label(selected);
  if ($('direction').value) directions.set(id, $('direction').value); else directions.delete(id);
  schedule();
};
$('zoom-cluster').onclick = () => { if (selected >= 0) zoomInto(selected); };
$('reset').onclick = () => { remember(); decisions.clear(); directions.clear(); schedule(); renderPanel(); };
$('undo').onclick = () => step(undo, redo);
$('redo').onclick = () => step(redo, undo);
$('toggle-panel').onclick = () => {
  const hidden = document.body.classList.toggle('hide-panel');
  $('toggle-panel').setAttribute('aria-pressed', String(!hidden));
  renderer?.resize();
};
$('source').onchange = () => { graph = null; };
$('file').onchange = async e => {
  const f = e.target.files?.[0];
  if (!f) return;
  graph = JSON.parse(await f.text());
  // A file brings no config set of its own: the shipped preset's.
  await loadConfig(null);
  layOut(true);
};
$('canvas').addEventListener('wheel', e => { pointer = [e.clientX, e.clientY]; });
$('canvas').addEventListener('pointerleave', () => { pointer = null; });
addEventListener('keydown', e => {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z') { e.preventDefault(); if (e.shiftKey) step(redo, undo); else step(undo, redo); return; }
  if (e.key === 'Escape' && model && selected >= 0) { selected = -1; redraw(); renderPanel(); return; }
  if (e.key === 'Escape' && model && focus >= 0) { focus = model.overview.parent[focus]; zoomTo(focus); crumbs(); }
});
addEventListener('resize', () => { renderer?.resize(); schedule(); });
loadSettings();
await sources();
renderPanel();
status('Choose a graph and lay it out.');

/** The lens of the panel (radius in CSS pixels, magnification), or null when it is off. */
function lensSettings() {
  if (!$('lens').checked) return null;
  return {radius: Number($('lens-radius').value) || 180, magnification: Math.max(Number($('lens-magnification').value) || 3, 1.01)};
}
$('lens').addEventListener('change', () => { if (!$('lens').checked) renderer?.setLens(null); });
// L switches the lens, unless a field has the keyboard.
document.addEventListener('keydown', e => {
  if (e.key.toLowerCase() !== 'l' || e.metaKey || e.ctrlKey || e.altKey || /INPUT|SELECT|TEXTAREA/.test(document.activeElement?.tagName ?? '')) return;
  $('lens').checked = !$('lens').checked;
  if (!$('lens').checked) renderer?.setLens(null);
});

/** Breathing when idle, from the panel; null when it is off. */
function idleSettings() {
  if (!$('breathe').checked) return null;
  return {after: 1000 * (Number($('breathe-after').value) || 8), breathe: {amplitude: (Number($('breathe-amplitude').value) || 6) / 100}};
}
// A change of the idle settings takes effect at once: the navigation is bound again with them.
for (const id of ['breathe', 'breathe-after', 'breathe-amplitude']) {
  $(id).addEventListener('change', () => {
    if (!renderer) return;
    zoom.setNavigation({idle: idleSettings()});
  });
}

// The galaxy style with looser forces: less gravity, more repulsion and a wider gap let the clusters fray out into clouds
// instead of round discs. Fields the user changed are left alone; turning the style off gives the defaults back.
const GALAXY_FORCES = {gravity: 0.05, charge: 0.1, gap: 3};
$('scene-look').onchange = () => zoom.setLook($('scene-look').checked ? 'scene' : 'cluster');
// A light host theme: the canvas takes a light clear colour (the renderer then draws texts dark and the galaxy in ink).
function canvasBackground() { return $('light-canvas').checked ? [0.965, 0.973, 0.984, 1] : undefined; }
$('light-canvas').onchange = () => renderer?.setBackground(canvasBackground());
// A light host page around the dark drawing: the stage shows the page's colour, the canvas fades into it at its edges.
function edgeFade() { return $('edge-fade').checked ? 96 : 0; }
function showEdgeFade() { $('stage').style.background = edgeFade() ? '#f6f8fb' : ''; }
$('edge-fade').onchange = () => { showEdgeFade(); renderer?.setEdgeFade(edgeFade()); };

$('galaxy').onchange = () => {
  const on = $('galaxy').checked;
  renderer?.setGalaxy(on);
  let changed = false;
  for (const [id, value] of Object.entries(GALAXY_FORCES)) {
    const [from, to] = on ? [DEFAULTS[id], value] : [value, DEFAULTS[id]];
    if (Number($(id).value) === from) { $(id).value = to; changed = true; }
  }
  if (changed && graph) { saveSettings(); layOut(false); }
};

// Provisional: the orbit (pseudo-3D). A slight tilt to start with, so that the depth shows at once.
$('orbit').onchange = () => { renderer?.setOrbit($('orbit').checked ? {yaw: 0.35, pitch: 0.25} : null); };

// Provisional: names of nodes when they are large enough on the screen, optionally with their kind and links.
$('node-names').onchange = $('node-details').onchange = () => renderer?.setNames({nodes: $('node-names').checked, details: $('node-details').checked});
