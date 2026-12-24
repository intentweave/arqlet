// node gen.mjs OUTDIR : held-out "near-planar" family for `organicMethod: auto` (#398, ADR 0056/0062), written to OUTDIR/*.json and
// OUTDIR/manifest.json (seed, nodes, edges, chords, sha256). Same request shape as ../organic-auto-default-20261223/gen.mjs.
// Seeds 9801 and up (mulberry32); the chord seed of a lattice is 9800 + a running number, listed per view in the manifest.
import {writeFileSync, mkdirSync} from 'node:fs';
import {createHash} from 'node:crypto';
const out = process.argv[2];
mkdirSync(out, {recursive: true});
function rng(seed) {
  let a = seed >>> 0;
  return () => { a = (a + 0x6D2B79F5) >>> 0; let t = a; t = Math.imul(t ^ (t >>> 15), t | 1); t ^= t + Math.imul(t ^ (t >>> 7), t | 61); return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
}
const KINDS = ['calls', 'owns', 'reads', 'writes', 'links', 'uses'];
const manifest = [];
const nodesOf = n => Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'entity', label: `n${i}`}));
function put(name, cat, seed, g, chords) {
  const req = {op: 'import', graph: {...g, defaultStrategy: 'organic'}, scene: false, limit: g.nodes.length};
  const s = JSON.stringify(req);
  writeFileSync(`${out}/${name}.json`, s);
  manifest.push({name, cat, seed, chords, nodes: g.nodes.length, edges: g.edges.length, sha256: createHash('sha256').update(s).digest('hex')});
}
// a graph builder: undirected pair set, random orientation of each edge by the seeded generator
function build(n, pairs, seed) {
  const r = rng(seed ^ 0x5bd1), es = [];
  pairs.forEach(([a, b], i) => r() < 0.3 ? es.push({id: `e${i}`, kind: KINDS[i % 6], source: `n${b}`, target: `n${a}`}) : es.push({id: `e${i}`, kind: KINDS[i % 6], source: `n${a}`, target: `n${b}`}));
  return {nodes: nodesOf(n), edges: es};
}
// k random extra links between distinct, not yet adjacent nodes
function chords(n, pairs, k, seed) {
  const r = rng(seed), have = new Set(pairs.map(([a, b]) => `${Math.min(a, b)},${Math.max(a, b)}`));
  let added = 0;
  while (added < k) {
    const a = Math.floor(r() * n), b = Math.floor(r() * n);
    const key = `${Math.min(a, b)},${Math.max(a, b)}`;
    if (a === b || have.has(key)) continue;
    have.add(key); pairs.push([a, b]); added++;
  }
}
let run = 0;
function latticeView(w, h, k) {
  const pairs = [], id = (x, y) => y * w + x;
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) { if (x + 1 < w) pairs.push([id(x, y), id(x + 1, y)]); if (y + 1 < h) pairs.push([id(x, y), id(x, y + 1)]); }
  const seed = 9801 + run++;
  chords(w * h, pairs, k, seed);
  put(`lat-${w}x${h}+${k}`, k ? 'lattice+chords' : 'lattice', seed, build(w * h, pairs, seed), k);
}
for (const [w, h] of [[10, 10], [15, 15], [20, 20], [8, 14]]) for (const k of [0, 1, 5, 20]) latticeView(w, h, k);
// triangulated disc: centre, rings 1..R with 6i nodes; ring cycle, spokes to the inner ring (each node to its nearest inner node(s) so faces are triangles)
function disc(R) {
  const pairs = [], ring = [[0]]; let n = 1;
  for (let i = 1; i <= R; i++) { const r = []; for (let j = 0; j < 6 * i; j++) r.push(n++); ring.push(r); }
  for (let i = 1; i <= R; i++) {
    const c = ring[i], p = ring[i - 1];
    for (let j = 0; j < c.length; j++) pairs.push([c[j], c[(j + 1) % c.length]]);
    for (let j = 0; j < c.length; j++) {
      const s = Math.floor(j / i), o = j % i; // sector s of 6, offset o in 0..i-1
      const a = i === 1 ? p[0] : p[(s * (i - 1) + o) % p.length];
      pairs.push([c[j], a]);
      if (o > 0 && i > 1) pairs.push([c[j], p[(s * (i - 1) + o - 1) % p.length]]);
    }
  }
  return {n, pairs};
}
function treeLinks(n, k, seed, deep) {
  const r = rng(seed), pairs = [];
  for (let i = 1; i < n; i++) pairs.push([deep ? Math.max(0, i - 1 - Math.floor(r() * 4)) : Math.floor(r() * i), i]);
  return pairs;
}
{
  const {n, pairs} = disc(10); // 331 nodes
  let seed = 9801 + run++; put('disc-r10', 'planar-other', seed, build(n, pairs, seed), 0);
  for (const k of [1, 5]) { const p = pairs.slice(); seed = 9801 + run++; chords(n, p, k, seed); put(`disc-r10+${k}`, 'planar-other', seed, build(n, p, seed), k); }
}
for (const [k, deep] of [[3, false], [12, false], [3, true]]) {
  const n = 300, seed = 9801 + run++, p = treeLinks(n, k, seed, deep);
  chords(n, p, k, seed + 1000);
  put(`tree-n300+${k}${deep ? '-deep' : ''}`, 'planar-other', seed, build(n, p, seed), k);
}
{ // circular ladder (prism) of 150 rungs: planar, 300 nodes, two rings
  const m = 150, pairs = [];
  for (let i = 0; i < m; i++) pairs.push([i, (i + 1) % m], [m + i, m + (i + 1) % m], [i, m + i]);
  const seed = 9801 + run++; put('prism-150', 'planar-other', seed, build(2 * m, pairs, seed), 0);
}
// large planar areas: cost of the embedding
for (const [w, h, ks] of [[25, 25, [0, 1]], [30, 30, [0, 1]]]) for (const k of ks) latticeView(w, h, k);
writeFileSync(`${out}/manifest.json`, JSON.stringify(manifest, null, 1));
console.log(manifest.length, 'requests');
