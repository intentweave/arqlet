#!/usr/bin/env node
// Provisional (#430, ADR 0034 addendum): what lenses as views over one source cost: memory per extra lens view, and the time to open,
// lay out, switch, export and import them, against a session that holds the lens.
//
//   node packages/node/build.mjs --profile fast
//   UV_THREADPOOL_SIZE=16 node benchmarks/lenses-as-views.mjs --graph benchmarks/datasets/synthetic-100k.json [--memory-only] > results.jsonl
//
// The graph is read from a `generate.py` dataset and flattened: its leaves (`n*`) without containers, edges between them only
// (unresolved edges and edges to containers are left out). Three lenses group the leaves three ways (by the dataset's own
// containers, by a hash in two levels, by blocks of ids). Memory is the live heap of the native module (its counting allocator, read
// with a `memory` request on a probe session: bytes allocated and not freed, not the process's resident size), as a difference.
// Times are wall clock of one call, a single run.
import {readFileSync} from 'node:fs';
import {loadNativeEngine} from '../packages/node/index.js';

const args = process.argv.slice(2);
const option = (name, fallback) => (args.includes(name) ? args[args.indexOf(name) + 1] : fallback);
const path = option('--graph', 'benchmarks/datasets/synthetic-20k.json');
const label = option('--label', path.split('/').pop().replace('.json', ''));

const raw = JSON.parse(readFileSync(path, 'utf8'));
const parent = new Map(raw.nodes.map(n => [n.id, n.parentId]));
const leaves = raw.nodes.filter(n => n.id.startsWith('n')).map(n => ({id: n.id, kind: n.kind, label: n.label, parentId: null}));
const keep = new Set(leaves.map(n => n.id));
const edges = raw.edges.filter(e => e.target && keep.has(e.source) && keep.has(e.target));
const graph = {nodes: leaves, edges};
const nodes = leaves.length;

const containers = id => {
  const path = [];
  for (let at = parent.get(id); at; at = parent.get(at)) path.unshift(`c:${at}`);
  return path.slice(0, 3);
};
const lensOf = f => ({groups: Object.fromEntries(leaves.map((n, i) => [n.id, f(n.id, i)]))});
const lenses = {
  containers: lensOf(id => containers(id)),
  hashed: lensOf((_, i) => [`h${i % 16}`, `h${i % 16}-${(i >> 4) % 8}`]),
  blocks: lensOf((_, i) => [`b${Math.floor(i / 200)}`]),
};
const names = Object.keys(lenses);
const request = {options: {communities: 0}};

const engine = loadNativeEngine();
const probe = await engine.openSession();
const live = async () => (await probe.run({op: 'memory'})).heapBytes;
const mb = bytes => Math.round(bytes / 104857.6) / 10;
const ms = t => Math.round((performance.now() - t) * 10) / 10;
const line = row => console.log(JSON.stringify({graph: label, nodes, edges: edges.length, ...row}));
const size = value => Buffer.byteLength(JSON.stringify(value));

const base = await live();
let t = performance.now();
const source = await engine.openSource(graph, {id: label, lenses});
let heap = await live();
const afterSource = heap;
line({what: 'source', heapMB: mb(heap - base), ms: ms(t)});

const views = [];
for (const name of names) {
  t = performance.now();
  const view = await source.openView({lens: name});
  const opened = ms(t);
  const idle = await live();
  const openHeap = idle - heap;
  t = performance.now();
  const answer = await view.overview(request);
  if (!answer.ok) throw Error(`${name}: ${answer.error}`);
  const laid = ms(t);
  views.push(view);
  line({what: 'lens view', lens: name, views: views.length, openMs: opened, openHeapMB: mb(openHeap),
    firstOverviewMs: laid, heapAfterOverviewMB: mb((heap = await live()) - idle), drawingBytes: size(answer.overview), totalHeapMB: mb(heap - afterSource)});
}

// `--memory-only` stops here (the source and the lens views' memory and first overviews; for graphs of 500k and more, where the
// rest takes long).
if (args.includes('--memory-only')) process.exit(0);

// Switching: the host keeps the drawings it was given, so a switch between open lens views costs it nothing; asking the engine for the
// kept drawing of an open view is `exportLens`. A session holding one lens pays an overview to show another.
for (const [i, view] of views.entries()) {
  t = performance.now();
  const kept = await view.exportLens();
  line({what: 'switch to an open lens view (exportLens, kept drawing)', lens: names[i], ms: ms(t), ok: kept.ok, snapshotBytes: size(kept.snapshot)});
}
const session = await engine.openSession();
const beforeSession = await live();
t = performance.now();
let r = await session.run({op: 'overview', graph, lenses, lens: names[0], ...request});
if (!r.ok) throw Error(r.error);
line({what: 'session: first overview with its graph', lens: names[0], ms: ms(t), heapMB: mb((await live()) - beforeSession)});
for (const name of [names[1], names[2], names[0]]) {
  t = performance.now();
  r = await session.run({op: 'overview', lens: name, ...request});
  line({what: 'session: switch lens (new overview)', lens: name, ms: ms(t), ok: r.ok});
}
line({what: 'session: heap with the last lens', heapMB: mb((await live()) - beforeSession)});

// Snapshots of the first lens view.
const view = views[0];
t = performance.now();
const lean = await view.exportLens();
line({what: 'export lean', ms: ms(t), bytes: size(lean.snapshot), graphBytes: size(graph)});
await view.close();
t = performance.now();
const restored = await source.openView({snapshot: lean.snapshot});
line({what: 'import lean (same revision)', ms: ms(t)});
views[0] = restored;
t = performance.now();
const again = await restored.exportLens();
line({what: 'export again', ms: ms(t), identical: JSON.stringify(again.snapshot) === JSON.stringify(lean.snapshot)});

t = performance.now();
const set = await source.exportLenses({full: true});
if (!set.ok) throw Error(set.error);
line({what: 'export full set (graph, lenses, all lens views)', ms: ms(t), bytes: size(set.snapshot), views: set.views.length});
const before = await live();
t = performance.now();
const browser = await engine.openSource(null, {lensSet: set.snapshot});
const opened = ms(t);
line({what: 'open source from the full set', ms: opened, views: browser.views.length, heapMB: mb((await live()) - before)});

// A write: the views are behind; the next overview of each carries the new graph.
const written = await source.write({op: 'patch', patch: {nodes: [{id: 'n-fresh', kind: 'symbol', label: 'fresh', parentId: null}],
  edges: [{id: 'e-fresh', kind: 'calls', source: 'n-fresh', target: leaves[0].id}]}});
if (!written.ok) throw Error(written.error);
t = performance.now();
const caught = await views[1].overview({...request, start: {carry: true}});
line({what: 'catch-up of a lens view after a write (overview with carry)', ms: ms(t), ok: caught.ok});
