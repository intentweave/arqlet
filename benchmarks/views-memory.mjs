#!/usr/bin/env node
// Provisional (#366, ADR 0033 step 2): what an extra view of a shared source costs in memory, and what N views read per second
// against N sessions and against N callers on one session.
//
//   node packages/node/build.mjs --profile fast --features query
//   UV_THREADPOOL_SIZE=16 node benchmarks/views-memory.mjs --nodes 200000 [--views 1,2,4,8] [--calls 300] > results.jsonl
//
// Memory: the live heap of the native module (its counting allocator, read with a `memory` request on an empty session; bytes
// allocated and not freed, not the process's resident size) after opening the source, after each further view, and, as the
// baseline, after each further session that imports the same graph. Throughput: K callers, each with its own view (or its own
// session, or all on one session), each sending the same fixed mix of reads one after the other (`query`, `neighbourhood`,
// `details`, as `concurrent-reads.mjs`); calls per second over all callers.
import {loadNativeEngine} from '../packages/node/index.js';

const args = process.argv.slice(2);
const option = (name, fallback) => (args.includes(name) ? args[args.indexOf(name) + 1] : fallback);
const nodes = Number(option('--nodes', 200000));
const counts = option('--views', '1,2,4,8').split(',').map(Number);
const calls = Number(option('--calls', 300));
const limit = Number(option('--limit', 400));

function graph(n) {
  let s = 7;
  const next = () => (s = (s * 1103515245 + 12345) % 2147483648) / 2147483648;
  const ns = Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'service', label: `Node ${i}`}));
  const es = Array.from({length: Math.round(n * 1.5)}, (_, i) => ({
    id: `e${i}`, kind: 'calls', source: `n${Math.floor(next() * n)}`, target: `n${Math.floor(next() * n)}`,
  }));
  return {nodes: ns, edges: es};
}

const engine = loadNativeEngine();
const probe = await engine.openSession();
const live = async () => (await probe.run({op: 'memory'})).heapBytes;
const mb = bytes => Math.round(bytes / 1048576 * 10) / 10;
const line = row => console.log(JSON.stringify({nodes, limit, ...row}));

const g = graph(nodes);
const base = await live();
let t = performance.now();
const source = await engine.openSource(g);
const afterSource = await live();
line({what: 'source', heapMB: mb(afterSource - base), ms: Math.round(performance.now() - t)});
const views = [];
const wanted = Math.max(...counts);
for (let i = 0; i < wanted; i++) {
  t = performance.now();
  views.push(await source.openView({limit, options: i % 2 ? {direction: 'tb'} : undefined, scene: false}));
  const heap = await live();
  line({what: 'view', views: views.length, heapMB: mb(heap - base), extraViewMB: mb((heap - afterSource) / views.length), openMs: Math.round(performance.now() - t)});
}
// Warm every view's reads (the first read of a view may build row maps; the others share them).
const at = (caller, i) => `n${(caller * 7919 + i * 104729) % nodes}`;
const kinds = ['count', 'neighbourhood', 'details'];
const request = (caller, i) => {
  const a = at(caller, i);
  switch (kinds[i % 3]) {
    case 'count': return {op: 'query', query: `MATCH (a {id: '${a}'})-[:calls*1..6]->(b) RETURN count(DISTINCT b) AS c`};
    case 'neighbourhood': return {op: 'neighbourhood', nodeId: a, hops: 5};
    default: return {op: 'details', nodeId: a};
  }
};
// The first view builds the row maps and property indexes its reads need and hands them to the source; the others take them.
for (const v of views) for (let i = 0; i < 3; i++) await v.run(request(0, i));
line({what: 'views warm', views: views.length, heapMB: mb((await live()) - base)});

// The baseline: sessions that each import the graph.
const before = await live();
const sessions = [];
for (let i = 0; i < Math.min(4, wanted); i++) {
  const s = await engine.openSession();
  const r = await s.run({op: 'import', graph: g, limit, scene: false});
  if (!r.ok) throw Error(r.error);
  sessions.push(s);
  line({what: 'session', sessions: sessions.length, extraSessionMB: mb(((await live()) - before) / sessions.length)});
}
for (const s of sessions) for (let i = 0; i < 3; i++) await s.run(request(0, i));

async function run(callers, send) {
  const started = performance.now();
  await Promise.all(Array.from({length: callers}, async (_, c) => {
    for (let i = 0; i < calls; i++) await send(c, request(c, i));
  }));
  return Math.round((callers * calls) / ((performance.now() - started) / 1000));
}
for (const k of counts) {
  if (k > views.length) continue;
  const viewRate = await run(k, (c, r) => views[c].run(r));
  line({what: 'throughput', callers: k, mode: 'views of one source', callsPerSecond: viewRate});
  if (k <= sessions.length) {
    line({what: 'throughput', callers: k, mode: 'sessions', callsPerSecond: await run(k, (c, r) => sessions[c].run(r))});
  }
  // All callers on one session: reads of one session run together too (#353), the comparison with views is the memory.
  line({what: 'throughput', callers: k, mode: 'one session', callsPerSecond: await run(k, (c, r) => sessions[0].run(r))});
}
