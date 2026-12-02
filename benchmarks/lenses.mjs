// Lens switch with and without a focus (ADR 0034, step 2): displacement of the focus node and movement of the nodes,
// against plain `start.carry`, on a generated graph with two hierarchies. Usage: node benchmarks/lenses.mjs [nodes] [foci]
// Needs target/release/layout-command. Seeded; prints a markdown table.
import {execFileSync} from 'node:child_process';
const N = Number(process.argv[2] ?? 2000), FOCI = Number(process.argv[3] ?? 10), BLOCK = 50, SEED = 7;
let state = SEED;
const rnd = () => { state = (state + 0x6D2B79F5) >>> 0; let t = state; t = Math.imul(t ^ (t >>> 15), t | 1); t ^= t + Math.imul(t ^ (t >>> 7), t | 61); return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
const ids = Array.from({length: N}, (_, i) => `n${i}`);
const edges = [];
for (let i = 0; i < N; i++) for (let k = 0; k < 3; k++) {
  const block = Math.floor(i / BLOCK);
  const j = rnd() < 0.85 ? block * BLOCK + Math.floor(rnd() * BLOCK) : Math.floor(rnd() * N);
  if (j !== i) edges.push({id: `e${edges.length}`, kind: 'call', source: ids[i], target: ids[j]});
}
const graph = {nodes: ids.map(id => ({id, kind: 'fn', label: id, parentId: null})), edges};
// Lens A: the planted blocks. Lens B: blocks merged in pairs, a third of the nodes moved to a random group.
const groups = f => Object.fromEntries(ids.map((id, i) => [id, [f(i)]]));
const lenses = {
  a: groups(i => `a${Math.floor(i / BLOCK)}`),
  b: groups(i => (rnd() < 0.33 ? `b${Math.floor(rnd() * N / BLOCK / 2)}` : `b${Math.floor(i / BLOCK / 2)}`)),
};
for (const k of Object.keys(lenses)) lenses[k] = {groups: lenses[k]};
const run = request => JSON.parse(execFileSync('target/release/layout-command', {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
const options = {communities: 0};
const first = run({op: 'overview', graph, options, lenses, lens: 'a'}).overview;
const nodes = Object.fromEntries(first.ids.map((id, i) => [id, {x: first.x[i], y: first.y[i], r: first.r[i], ...(first.parent[i] >= 0 ? {parent: first.ids[first.parent[i]]} : {})}]));
const stats = (o, focus) => {
  const at = new Map(o.ids.map((id, i) => [id, i]));
  const moves = ids.map(id => Math.hypot(o.x[at.get(id)] - nodes[id].x, o.y[at.get(id)] - nodes[id].y));
  const near = new Set(edges.flatMap(e => e.source === focus ? [e.target] : e.target === focus ? [e.source] : []));
  const nearMoves = [...near].map(id => Math.hypot(o.x[at.get(id)] - nodes[id].x, o.y[at.get(id)] - nodes[id].y));
  const mean = a => a.length ? a.reduce((s, x) => s + x, 0) / a.length : 0;
  return {focus: moves[ids.indexOf(focus)], mean: mean(moves), near: mean(nearMoves)};
};
const rows = {carry: [], rigid: [], focus: []};
const chosen = Array.from({length: FOCI}, () => ids[Math.floor(rnd() * N)]);
for (const f of chosen) {
  const base = {op: 'overview', graph, options, lenses, lens: 'b', start: {nodes, carry: true}};
  const plainAnswer = run(base).overview;
  rows.carry.push(stats(plainAnswer, f));
  // The first version of the focus: the plain answer shifted rigidly so that the focus node stands where it stood.
  const at = plainAnswer.ids.indexOf(f);
  const [dx, dy] = [nodes[f].x - plainAnswer.x[at], nodes[f].y - plainAnswer.y[at]];
  rows.rigid.push(stats({...plainAnswer, x: plainAnswer.x.map(v => v + dx), y: plainAnswer.y.map(v => v + dy)}, f));
  rows.focus.push(stats(run({...base, focus: f}).overview, f));
}
const avg = (a, k) => (a.reduce((s, x) => s + x[k], 0) / a.length).toFixed(2);
console.log(`nodes ${N}, edges ${edges.length}, root radius ${first.rootRadius}, ${FOCI} foci, seed ${SEED}\n`);
console.log('| switch A to B | focus displacement | mean movement, all nodes | mean movement, focus neighbours |\n|---|---|---|---|');
const names = {carry: 'plain start.carry', rigid: 'carry, then a rigid shift (first version)', focus: 'carry + anchored focus'};
for (const k of ['carry', 'rigid', 'focus']) console.log(`| ${names[k]} | ${avg(rows[k], 'focus')} | ${avg(rows[k], 'mean')} | ${avg(rows[k], 'near')} |`);
