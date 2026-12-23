// node gen.mjs OUTDIR : the held-out organic corpus for the check of `organicMethod: auto` as the default (#398, ADR 0056/0062).
// Seeded (mulberry32; the seeds are in the file names' table below and in manifest.json written next to the requests), none of them
// the generator or seed (722, LCG) the constants of `auto` were fitted on. Every request: op import, defaultStrategy organic,
// scene false, timings off, limit = node count. Writes OUTDIR/*.json (requests) and OUTDIR/manifest.json (seed, nodes, edges, sha256).
// Pinned / warm-start views are two-step (import, then `pin` or a drag on the answer) and are listed in manifest.json with `followUp`.
// Dataset views (fingerprint set) are read from $ARQLET_ROOT/benchmarks/datasets and are recorded with their hash.
import {writeFileSync, mkdirSync, readFileSync, existsSync} from 'node:fs';
import {createHash} from 'node:crypto';
const out = process.argv[2];
mkdirSync(out, {recursive: true});
function rng(seed) {
  let a = seed >>> 0;
  return () => { a = (a + 0x6D2B79F5) >>> 0; let t = a; t = Math.imul(t ^ (t >>> 15), t | 1); t ^= t + Math.imul(t ^ (t >>> 7), t | 61); return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
}
const KINDS = ['calls', 'owns', 'reads', 'writes', 'links', 'uses'];
const manifest = [];
const nodesOf = (n, p = 'n') => Array.from({length: n}, (_, i) => ({id: `${p}${i}`, kind: 'entity', label: `${p}${i}`}));
const E = (es, a, b, k) => es.push({id: `e${es.length}`, kind: KINDS[k % KINDS.length], source: a, target: b});
function put(name, cat, seed, g, extra = {}) {
  const req = {op: 'import', graph: {...g, defaultStrategy: 'organic'}, scene: false, limit: g.nodes.length, ...extra.req};
  const s = JSON.stringify(req);
  writeFileSync(`${out}/${name}.json`, s);
  manifest.push({name, cat, seed, nodes: g.nodes.filter(n => n.kind !== 'container').length, edges: g.edges.length, sha256: createHash('sha256').update(s).digest('hex'), ...(extra.followUp ? {followUp: extra.followUp} : {})});
}
// random graph: n nodes, m edges; `pairs` mode picks uniformly; optional loops and parallel edges
function random(n, m, seed, {loops = 0, parallel = 0, reverse = 0.3} = {}) {
  const r = rng(seed), es = [], ns = nodesOf(n);
  const seen = new Set();
  let guard = 0;
  while (es.length < m && guard++ < m * 50) {
    const a = Math.floor(r() * n), b = Math.floor(r() * n);
    if (a === b || seen.has(a < b ? `${a},${b}` : `${b},${a}`)) continue;
    seen.add(a < b ? `${a},${b}` : `${b},${a}`);
    r() < reverse ? E(es, `n${b}`, `n${a}`, es.length) : E(es, `n${a}`, `n${b}`, es.length);
  }
  for (let i = 0; i < loops; i++) { const a = Math.floor(r() * n); E(es, `n${a}`, `n${a}`, i); }
  for (let i = 0; i < parallel && es.length; i++) { const e = es[Math.floor(r() * es.length)]; E(es, e.source, e.target, i + 3); }
  return {nodes: ns, edges: es};
}
// random tree: node i hangs on a random earlier node (`bushy` = pick among the last few for deeper trees)
function tree(n, seed, extra = 0, deep = false) {
  const r = rng(seed), es = [], ns = nodesOf(n);
  for (let i = 1; i < n; i++) { const p = deep ? Math.max(0, i - 1 - Math.floor(r() * 4)) : Math.floor(r() * i); E(es, `n${p}`, `n${i}`, i); }
  for (let k = 0; k < extra; k++) { const a = Math.floor(r() * n), b = Math.floor(r() * n); if (a !== b) E(es, `n${a}`, `n${b}`, k); }
  return {nodes: ns, edges: es};
}
// near-planar: w x h lattice, drop edges with probability `drop`, add one diagonal per cell with probability `diag`
function lattice(w, h, drop, diag, seed) {
  const r = rng(seed), es = [], ns = nodesOf(w * h), id = (x, y) => `n${y * w + x}`;
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    if (x + 1 < w && r() >= drop) E(es, id(x, y), id(x + 1, y), x);
    if (y + 1 < h && r() >= drop) E(es, id(x, y), id(x, y + 1), y);
    if (x + 1 < w && y + 1 < h && r() < diag) r() < 0.5 ? E(es, id(x, y), id(x + 1, y + 1), 2) : E(es, id(x + 1, y), id(x, y + 1), 2);
  }
  return {nodes: ns, edges: es};
}
// k components, sizes spread, density d (edges per node, spanning tree first)
function components(sizes, d, seed) {
  const r = rng(seed), es = [], ns = []; let base = 0;
  for (const s of sizes) {
    for (let i = 0; i < s; i++) ns.push({id: `n${base + i}`, kind: 'entity', label: `n${base + i}`});
    for (let i = 1; i < s; i++) E(es, `n${base + Math.floor(r() * i)}`, `n${base + i}`, i);
    for (let k = 0; k < Math.round((d - 1) * s); k++) { const a = Math.floor(r() * s), b = Math.floor(r() * s); if (a !== b) E(es, `n${base + a}`, `n${base + b}`, k); }
    base += s;
  }
  return {nodes: ns, edges: es};
}
// nested: g groups (optionally with a subgroup layer), `per` leaves each, inner density din (edges per leaf), outer links `cross`
function nested(g, per, din, cross, seed, sub = 0) {
  const r = rng(seed), es = [], ns = [];
  const leavesOf = [];
  for (let k = 0; k < g; k++) {
    ns.push({id: `g${k}`, kind: 'container', label: `g${k}`});
    const parents = sub ? Array.from({length: sub}, (_, j) => { ns.push({id: `g${k}s${j}`, kind: 'container', label: `g${k}s${j}`, parentId: `g${k}`}); return `g${k}s${j}`; }) : [`g${k}`];
    const ids = [];
    for (let i = 0; i < per; i++) { const id = `g${k}n${i}`; ns.push({id, kind: 'entity', label: id, parentId: parents[i % parents.length]}); ids.push(id); }
    for (let i = 1; i < per; i++) E(es, ids[Math.floor(r() * i)], ids[i], i);
    for (let q = 0; q < Math.round((din - 1) * per); q++) { const a = Math.floor(r() * per), b = Math.floor(r() * per); if (a !== b) E(es, ids[a], ids[b], q); }
    leavesOf.push(ids);
  }
  for (let q = 0; q < cross; q++) { const a = Math.floor(r() * g); let b = Math.floor(r() * g); if (a === b) b = (a + 1) % g; E(es, leavesOf[a][Math.floor(r() * per)], leavesOf[b][Math.floor(r() * per)], q); }
  return {nodes: ns, edges: es};
}

// A sparse: n, edges per node
[[60, 0.6, 9101], [150, 0.9, 9102], [300, 1.1, 9103], [450, 0.5, 9104], [150, 1.2, 9105]].forEach(([n, d, s]) => put(`sparse-n${n}-d${d}-s${s}`, 'sparse', s, random(n, Math.round(n * d), s)));
// B near-planar
[[10, 10, 0.1, 0.2, 9201], [15, 15, 0.05, 0.6, 9202], [20, 20, 0.15, 0.5, 9203], [8, 14, 0.0, 1.0, 9204]].forEach(([w, h, dr, dg, s]) => put(`planar-${w}x${h}-s${s}`, 'near-planar', s, lattice(w, h, dr, dg, s)));
// C trees
[[100, 9301, 0, false], [300, 9302, 0, false], [500, 9303, 0, true], [200, 9304, 15, false]].forEach(([n, s, x, d]) => put(`tree-n${n}-x${x}-s${s}`, 'tree', s, tree(n, s, x, d)));
// D dense, straddling the 100-child and 1.5-links-per-child thresholds
[[100, 1.3, 9401], [100, 1.5, 9402], [99, 3.0, 9403], [100, 2.0, 9404], [120, 1.4, 9405], [150, 1.7, 9406], [200, 2.5, 9407], [250, 4.0, 9408], [300, 3.0, 9409], [400, 2.0, 9410], [500, 1.6, 9411], [500, 5.0, 9412], [160, 8.0, 9413]]
  .forEach(([n, d, s]) => put(`dense-n${n}-d${d}-s${s}`, 'dense', s, random(n, Math.round(n * d), s, s % 2 ? {loops: 3, parallel: 10} : {})));
// E several components
put('comp-5x40-d1.0', 'components', 9501, components([40, 40, 40, 40, 40], 1.0, 9501));
put('comp-20x15-d1.5', 'components', 9502, components(Array(20).fill(15), 1.5, 9502));
put('comp-mixed-d2.0', 'components', 9503, components([120, 60, 30, 20, 10, 5, 5, 3, 2, 2, 1, 1, 1], 2.0, 9503));
put('comp-40x8-d1.0', 'components', 9504, components(Array(40).fill(8), 1.0, 9504));
put('comp-3x80-d2.5', 'components', 9505, components([80, 80, 80], 2.5, 9505));
// F nested groups
put('nested-6x40-d2.0', 'nested', 9601, nested(6, 40, 2.0, 20, 9601));
put('nested-4x60-d3.0', 'nested', 9602, nested(4, 60, 3.0, 30, 9602));
put('nested-10x15-d1.2', 'nested', 9603, nested(10, 15, 1.2, 25, 9603));
put('nested-3x2x50-d2.2', 'nested', 9604, nested(3, 100, 2.2, 15, 9604, 2));
// G pinned / warm start: import, then a follow-up operation on the answer; default and auto must agree
const g1 = random(150, 400, 9701), g2 = nested(3, 70, 2.5, 12, 9702);
put('pinned-dense-n150', 'pinned', 9701, g1, {followUp: {op: 'pin', nodeId: 'n7', position: {x: 40, y: 40}}});
put('pinned-nested', 'pinned', 9702, g2, {followUp: {op: 'pin', nodeId: 'g1n3', position: {x: 60, y: 60}}});
put('warm-dense-n200-drag', 'warm-start', 9703, random(200, 520, 9703), {followUp: {op: 'drag', node: 'n11', position: {x: 1500, y: 40}}});
// H datasets of the fingerprint set not in the fitting corpus
const root = process.env.ARQLET_ROOT;
for (const d of ['tree-200', 'tree-300', 'synthetic-2k', 'synthetic-5k', 'full-1000', 'layerweave-code']) {
  const f = `${root}/benchmarks/datasets/${d}.json`;
  if (!existsSync(f)) { console.error('missing', d); continue; }
  const g = JSON.parse(readFileSync(f, 'utf8'));
  const lim = Math.min(g.nodes.length, 400);
  const s = JSON.stringify({op: 'import', graph: {...g, defaultStrategy: 'organic'}, scene: false, limit: lim});
  writeFileSync(`${out}/ds-${d}.json`, s);
  manifest.push({name: `ds-${d}`, cat: 'fingerprint-set', seed: null, nodes: g.nodes.length, edges: g.edges.length, limit: lim, inputSha256: createHash('sha256').update(readFileSync(f)).digest('hex'), sha256: createHash('sha256').update(s).digest('hex')});
}
writeFileSync(`${out}/manifest.json`, JSON.stringify(manifest, null, 1));
console.log(manifest.length, 'requests');
