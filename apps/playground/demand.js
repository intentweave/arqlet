// Details on demand (#336, provisional): a resident session in demand mode (#278) behind a source cache whose synthetic
// `loadProperties` waits. Clicking a node shows the structure at once and the description when it arrives; hovering a node
// loads it ahead (debounced). Browser-only mode: the WASM engine runs on this page.
import {loadEngine} from '@arqlet/engine-client/engine.js';
import {createSession} from '@arqlet/engine-client/session.js';
import {createSourceCache} from '@arqlet/engine-client/source-cache.js';
import {createViewController} from '@arqlet/engine-client/view-controller.js';
import {describeDetails, detailsLine} from './details-text.js';

const $ = id => document.getElementById(id);
const graph = {
  nodes: [
    {id: 'core', kind: 'package', label: 'core'},
    ...['parse', 'plan', 'run', 'store'].map(id => ({id, kind: 'fn', label: id, parentId: 'core'})),
    {id: 'cli', kind: 'fn', label: 'cli'},
  ],
  edges: [['cli', 'parse'], ['parse', 'plan'], ['plan', 'run'], ['run', 'store']].map(([source, target], i) => ({id: `e${i}`, kind: 'calls', source, target})),
};
const describe = id => `The ${id} step of the pipeline. Its description lives in the database and is loaded when needed.`;
let loads = 0;
const source = {
  latestRevision: async () => 1,
  loadRevision: async () => ({revision: 1, graph}),
  loadProperties: async (_id, _revision, ids) => {
    loads += 1;
    $('loads').textContent = `Source reads: ${loads}`;
    await new Promise(resolve => setTimeout(resolve, Number($('delay').value) || 0));
    if ($('fail').checked) throw Error('the synthetic source is down');
    const row = id => ({description: describe(id), owner: 'team-' + (id.length % 3)});
    return {nodes: Object.fromEntries(ids.nodes.map(id => [id, row(id)])), edges: Object.fromEntries(ids.edges.map(id => [id, {description: `Edge ${id}`}]))};
  },
};
const engine = await loadEngine();
const cache = createSourceCache({source, engine});
const session = await cache.use('demo', s => s);
const view = createViewController(session, {resolveDemand: demand => cache.resolve('demo', demand), prefetchDelay: 200});
await view.import(graph);
await view.payload({loaded: {}});

const SVG = 'http://www.w3.org/2000/svg';
const el = (name, attrs, parent) => { const e = document.createElementNS(SVG, name); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v); parent?.append(e); return e; };
function draw() {
  const s = view.getState();
  const svg = $('view');
  svg.replaceChildren();
  if (!s.scene) return;
  const b = s.scene.bounds;
  svg.setAttribute('viewBox', `${b.x} ${b.y} ${b.width} ${b.height}`);
  for (const r of s.scene.routes) el('path', {d: r.points.map((p, i) => `${i ? 'L' : 'M'}${p.x} ${p.y}`).join(' ')}, svg);
  for (const n of s.scene.nodes) {
    const g = el('g', {}, svg);
    el('rect', {x: n.bounds.x, y: n.bounds.y, width: n.bounds.width, height: n.bounds.height, class: s.selection?.nodeId === n.id ? 'sel' : ''}, g);
    el('text', {x: n.bounds.x + 6, y: n.bounds.y + 16}, g).textContent = n.label;
    g.addEventListener('click', () => view.select({nodeId: n.id}));
    g.addEventListener('pointerenter', e => { view.hover({nodeId: n.id}); tip(e); });
    g.addEventListener('pointermove', tip);
    g.addEventListener('pointerleave', () => { view.hover(null); clearTimeout(tipTimer); $('tip').style.display = 'none'; delete $('tip').dataset.id; });
  }
}
// The tooltip: the id at once, then the element's facts and description (`cache.details` reads what the hover loaded ahead:
// no second read of the source).
let tipTimer;
const tip = e => {
  const t = $('tip'), h = view.getState().hover;
  t.style.cssText = `display:${h ? 'block' : 'none'};left:${e.clientX + 12}px;top:${e.clientY + 12}px`;
  if (!h || t.dataset.id === h.nodeId) return;
  t.dataset.id = h.nodeId;
  t.textContent = `${h.nodeId} · loading properties …`;
  clearTimeout(tipTimer);
  tipTimer = setTimeout(() => cache.details('demo', {nodeId: h.nodeId}).then(d => {
    if (view.getState().hover?.nodeId === h.nodeId && d.ok) t.textContent = detailsLine(d);
  }, error => { if (view.getState().hover?.nodeId === h.nodeId) t.textContent = `${h.nodeId} · properties failed: ${error.message}`; }), 250);
};
function showDetails() {
  const p = describeDetails(view.getState().details), box = $('details');
  box.replaceChildren();
  if (!p) { box.textContent = 'Click a node.'; return; }
  const add = (tag, text, cls) => { const e = document.createElement(tag); e.textContent = text; if (cls) e.className = cls; box.append(e); };
  add('strong', p.facts.join(' · '));
  if (p.state === 'loading') add('p', 'Loading properties …', 'muted');
  if (p.state === 'error') add('p', `Properties failed: ${p.error}`);
  if (p.description) add('p', p.description);
  for (const [k, v] of p.properties) add('div', `${k}: ${v}`, 'muted');
}
view.subscribe(() => { draw(); showDetails(); });
draw();
