// Lens latency against the store (#837 acceptance 1, ADR 0049 section 7, #646; provisional): the phases of `scopes_memory ops lens`
// (`benchmarks/results/lens-latency-20261213.md`), with the demand rounds answered by the SQLite adapter of this example instead of an in-memory host.
// One process runs one case on one graph; a wrapper (`/usr/bin/time -l`) records instructions retired for the whole process.
//
//   node examples/e2e-store/lens-latency.mjs GRAPH.json CASE [--reps 5] [--db file|memory] [--host store|reference] [--dir DIR]
//   --host reference: the rounds are answered by `referenceBlocks` of the engine over the whole graph in memory (the same scope, the same engine: what the store's answers are compared with;
//   its host time includes sending the whole graph with every round, so read its engine ms, not its host ms).
//   CASE: `subtree` (the largest tree of at most --max members, default 3000), `subtree-small` (a sixth of it), `neighbourhood` (2 hops)
//
// Per repetition (a fresh session over the same store): `openScope` (`layout: 'defer'`, no scene), `firstScene` (the layout), `expandScope` at one
// stub, `evictScope` of what it added. For the open and the expansion the time is split into engine and host: the host's time is what the adapter
// took to answer the rounds (SQL, in this process), the engine's is the rest of the call. Prints one JSON line per repetition, and a `meta` line first.
// The graph is a file, never part of the repository. No performance claim is made here: the results file records machine, build and load.
import {mkdirSync, rmSync} from 'node:fs';
import {join, resolve} from 'node:path';
import {readFileSync} from 'node:fs';
import {createSession} from '../../packages/engine-client/session.js';
import {openEngine} from './host.mjs';
import {GraphStore} from './store.mjs';
import {createAdapter} from './adapter.mjs';
import {membersOf} from './oracle.mjs';

const [file, caseName, ...rest] = process.argv.slice(2);
const option = (name, fallback) => { const i = rest.indexOf(name); return i >= 0 ? rest[i + 1] : fallback; };
const reps = Number(option('--reps', 5));
const dbKind = option('--db', 'file');
const hostKind = option('--host', 'store');
const max = Number(option('--max', 3000));
if (!file || !['subtree', 'subtree-small', 'neighbourhood'].includes(caseName)) throw Error('usage: lens-latency.mjs GRAPH.json subtree|subtree-small|neighbourhood [--reps n] [--db file|memory]');

const graph = JSON.parse(readFileSync(resolve(file), 'utf8'));
const nodes = graph.nodes.map(({id, kind, label, parentId = null}) => ({id, kind, label: label ?? id, parentId}));
const edges = graph.edges.map(({id, kind, source, target}) => ({id, kind, source, target: target ?? null}));
const whole = {nodes, edges};

// The case, chosen from the graph alone (the same rule as the in-memory driver): the largest tree of at most `max` members, one of a sixth of that, a 2-hop neighbourhood.
const children = new Map();
for (const n of nodes) if (n.parentId) children.set(n.parentId, [...children.get(n.parentId) ?? [], n.id]);
const sizes = new Map();
const size = id => { if (!sizes.has(id)) sizes.set(id, 1 + (children.get(id) ?? []).reduce((a, c) => a + size(c), 0)); return sizes.get(id); };
function pickScope() {
  if (caseName !== 'neighbourhood') {
    const target = caseName === 'subtree' ? max : Math.floor(max / 6);
    let best = null;
    for (const n of nodes) {
      const s = size(n.id);
      if (s >= 20 && s <= target && (!best || s > best.size || (s === best.size && n.id < best.id))) best = {id: n.id, size: s};
    }
    return {scope: {kind: 'subtree', root: best.id}, label: `${caseName}, ${best.size} members`};
  }
  const degree = new Map();
  for (const e of edges) if (e.target !== null && e.source !== e.target) { degree.set(e.source, (degree.get(e.source) ?? 0) + 1); degree.set(e.target, (degree.get(e.target) ?? 0) + 1); }
  for (const n of [...nodes].sort((a, b) => (a.id < b.id ? -1 : 1))) {
    const d = degree.get(n.id) ?? 0;
    if (d < 3 || d > 6) continue;
    const scope = {kind: 'neighbourhood', anchors: [n.id], hops: 2};
    const m = membersOf(whole, scope).size;
    if (m >= 30 && m <= max) return {scope, label: `neighbourhood 2 hops, ${m} members`};
  }
  throw Error('no neighbourhood case');
}
const {scope, label} = pickScope();

const dir = resolve(option('--dir', join(import.meta.dirname, '../../target/e2e-lens-latency')));
mkdirSync(dir, {recursive: true});
const dbFile = dbKind === 'file' ? join(dir, `${caseName}-${process.pid}.sqlite`) : ':memory:';
let t = performance.now();
const store = new GraphStore(dbFile).load(whole);
const loadMs = performance.now() - t;
const adapter = createAdapter(store);
const engine = await openEngine();
console.log(JSON.stringify({meta: {case: label, host: hostKind, scope, db: dbKind, engine: engine.kind, nodes: nodes.length, edges: edges.length, reps, storeLoadMs: Math.round(loadMs), revision: store.revision()}}));

const ms = x => Math.round(x * 100) / 100;
// The adapter as the host's `loadBlocks`, timed (host ms) and counted (rounds).
const timedLoader = () => {
  const state = {hostMs: 0, hostCpuMs: 0, rounds: 0};
  const load = async (demand, {revision}) => {
    const start = performance.now();
    const cpu = process.cpuUsage();
    const answer = hostKind === 'store' ? adapter.answer(demand.blocks, {revision}) : await engine({op: 'referenceBlocks', graph: whole, revision: revision ?? store.revision(), demands: demand.blocks});
    state.hostMs += performance.now() - start;
    const used = process.cpuUsage(cpu);
    state.hostCpuMs += (used.user + used.system) / 1000; // CPU time of the process in the call: it does not grow when the machine is busy and the call is not scheduled
    state.rounds++;
    if (!answer.ok) throw Error(`host: ${JSON.stringify(answer).slice(0, 200)}`);
    return answer;
  };
  return {load, state};
};
async function timed(call, loader) {
  loader.state.hostMs = 0; loader.state.hostCpuMs = 0; loader.state.rounds = 0;
  const start = performance.now();
  const answer = await call();
  const total = performance.now() - start;
  if (!answer.ok) throw Error(JSON.stringify(answer).slice(0, 300));
  return {answer, total, host: loader.state.hostMs, hostCpu: loader.state.hostCpuMs, rounds: loader.state.rounds};
}

for (let rep = 0; rep < reps; rep++) {
  const session = createSession(engine, {resident: true});
  const loader = timedLoader();
  const revision = store.revision();
  const line = {rep};
  try {
    const opened = await timed(() => session.openScopeWith(scope, loader.load, {revision, layout: 'defer', scene: false, maxDemand: 1_000_000}), loader);
    line.openScope = {ms: ms(opened.total - opened.host), hostMs: ms(opened.host), hostCpuMs: ms(opened.hostCpu), rounds: opened.rounds, members: opened.answer.members ?? opened.answer.snapshot?.partial?.members?.length};
    t = performance.now();
    const scene = await session.scene();
    line.firstScene = {ms: ms(performance.now() - t), nodes: scene.nodes.length, routes: scene.routes.length};
    line.firstLensMs = ms(opened.total + line.firstScene.ms);
    const stubs = (await session.exportSnapshot()).partial?.stubs ?? [];
    const stub = stubs.find(s => scope.kind === 'subtree' || s.reasons?.includes('boundary'));
    if (stub) {
      const request = scope.kind === 'subtree' ? {at: [stub.id], depth: 1} : {at: [stub.id], hops: 1};
      const expanded = await timed(() => session.expandScopeWith({...request, layout: 'defer', scene: false, maxDemand: 1_000_000}, loader.load, {storeRevision: revision}), loader);
      line.expandScope = {ms: ms(expanded.total - expanded.host), hostMs: ms(expanded.host), hostCpuMs: ms(expanded.hostCpu), rounds: expanded.rounds};
      t = performance.now();
      const evicted = await session.evictScope({keep: [], layout: 'defer', scene: false}, {storeRevision: revision});
      line.evictScope = {ms: ms(performance.now() - t), ok: evicted.ok};
    }
  } finally { await session.close(); }
  console.log(JSON.stringify(line));
}
store.close();
if (dbKind === 'file') for (const suffix of ['', '-wal', '-shm']) rmSync(dbFile + suffix, {force: true});
