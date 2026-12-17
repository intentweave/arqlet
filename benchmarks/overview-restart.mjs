#!/usr/bin/env node
// Provisional (#915): the time of an overview restarted from the previous revision (`start.nodes`) against a fresh overview of
// the same revision, on lens views of one source, for a change of about 1 % of the nodes.
//
//   node packages/node/build.mjs --profile fast
//   node benchmarks/overview-restart.mjs --graph benchmarks/datasets/synthetic-100k.json [--percent 1] > results.jsonl
//
// The graph is flattened as in `lenses-as-views.mjs` (leaves of a `generate.py` dataset, edges between them) and grouped by three
// lenses (by the dataset's containers, by a hash in two levels, by blocks of ids). Revision 1 removes half of the change's nodes
// and adds the other half (each new node with two edges to existing ones, and a place in every lens). Per lens, in a view that
// holds revision 0: `fresh` is an overview without `start`, `start` one with `start.nodes` (the places of revision 0), `changed`
// one with `settle: "changed"` too. `canonicalOrder` and `threads: 1`. Times are wall clock and process CPU time of one call, a single run each.
import {readFileSync} from 'node:fs';
import {loadNativeEngine} from '../packages/node/index.js';

const args = process.argv.slice(2);
const option = (name, fallback) => (args.includes(name) ? args[args.indexOf(name) + 1] : fallback);
const path = option('--graph', 'benchmarks/datasets/synthetic-100k.json');
const percent = Number(option('--percent', '1'));

const raw = JSON.parse(readFileSync(path, 'utf8'));
const parent = new Map(raw.nodes.map(n => [n.id, n.parentId]));
const leaves = raw.nodes.filter(n => n.id.startsWith('n')).map(n => ({id: n.id, kind: n.kind, label: n.label, parentId: null}));
const keep = new Set(leaves.map(n => n.id));
const edges = raw.edges.filter(e => e.target && keep.has(e.source) && keep.has(e.target));
const graph = {nodes: leaves, edges};
const changed = Math.round((leaves.length * percent) / 100);
const removed = Math.floor(changed / 2);
const added = changed - removed;
const fresh = Array.from({length: added}, (_, i) => `fresh${i}`);

const containers = id => {
  const out = [];
  for (let at = parent.get(id); at; at = parent.get(at)) out.unshift(`c:${at}`);
  return out.slice(0, 3);
};
// Lenses name the new nodes too (by their number), so the revision changes the graph and not the lenses.
const index = new Map([...leaves.map((n, i) => [n.id, i]), ...fresh.map((id, i) => [id, leaves.length + i])]);
const lensOf = f => ({groups: Object.fromEntries([...index].map(([id, i]) => [id, f(id, i)]))});
const lenses = {
  containers: lensOf((id, i) => (i < leaves.length ? containers(id) : ['c:fresh'])),
  hashed: lensOf((_, i) => [`h${i % 16}`, `h${i % 16}-${(i >> 4) % 8}`]),
  blocks: lensOf((_, i) => [`b${Math.floor(i / 200)}`]),
};
const names = Object.keys(lenses);
const base = {options: {communities: 0, canonicalOrder: true}, threads: 1};

const ms = t => Math.round((performance.now() - t) * 10) / 10;
// CPU time of the process (all threads) since `c`, in ms: on a loaded machine the wall clock of one call says little.
const cpu = c => {
  const d = process.cpuUsage(c);
  return Math.round((d.user + d.system) / 100) / 10;
};
const line = row => console.log(JSON.stringify({graph: path.split('/').pop(), nodes: leaves.length, edges: edges.length, changedNodes: changed, ...row}));
const places = o => Object.fromEntries(o.ids.map((id, i) => [id, {x: o.x[i], y: o.y[i], r: o.r[i], ...(o.parent[i] >= 0 ? {parent: o.ids[o.parent[i]]} : {})}]));

const engine = loadNativeEngine();
const source = await engine.openSource(graph, {id: 'restart', lenses});
const views = {};
const starts = {};
for (const name of names) {
  views[name] = await source.openView({lens: name});
  const t = performance.now();
  const c0 = process.cpuUsage();
  const a = await views[name].overview(base);
  if (!a.ok) throw Error(`${name}: ${a.error}`);
  line({what: 'revision 0', lens: name, ms: ms(t), cpuMs: cpu(c0), ...work(a.overview)});
  starts[name] = places(a.overview);
}

// Revision 1: every `step`-th leaf removed (with its edges), new leaves with two edges each to existing leaves.
const step = Math.floor(leaves.length / Math.max(removed, 1));
const gone = new Set(Array.from({length: removed}, (_, k) => leaves[k * step].id));
const kept = leaves.map(n => n.id).filter(id => !gone.has(id));
const patch = {
  removeNodes: [...gone],
  removeEdges: edges.filter(e => gone.has(e.source) || gone.has(e.target)).map(e => e.id),
  nodes: fresh.map(id => ({id, kind: 'symbol', label: id, parentId: null})),
  edges: fresh.flatMap((id, i) => [0, 1].map(k => ({id: `${id}-e${k}`, kind: 'calls', source: id, target: kept[(i * 7919 + k * 104729 + 1) % kept.length]}))),
};
const w = await source.write({op: 'patch', patch});
if (!w.ok) throw Error(w.error);

function work(o) {
  return {rootRadius: o.rootRadius, nodesInOverview: o.ids.length};
}

for (const name of names) {
  const view = views[name];
  const runs = [
    ['fresh', {}],
    ['start', {start: {nodes: starts[name]}}],
    ['start, settle changed', {start: {nodes: starts[name], settle: 'changed'}}],
  ];
  for (const [what, extra] of runs) {
    const t = performance.now();
    const c0 = process.cpuUsage();
    const a = await view.overview({...base, ...extra});
    const took = ms(t);
    const cpuMs = cpu(c0);
    if (!a.ok) throw Error(`${name} ${what}: ${a.error}`);
    const c = a.overview.continuation;
    line({what, lens: name, ms: took, cpuMs, ...work(a.overview), ...(c ? {continued: c.continued, anew: c.anew, ignored: c.ignored.length} : {})});
  }
}
