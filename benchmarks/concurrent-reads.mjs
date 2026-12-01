#!/usr/bin/env node
// Provisional (#353): reads on one native session, held by 1, 4 or 8 callers at once, with and without one slow call running
// in the background. `--exclusive` sends every call of the session through one queue (what the loader did before: one call at
// a time per session) for the baseline; without it the loader lets reads run together.
//
//   node packages/node/build.mjs --profile fast --features query
//   UV_THREADPOOL_SIZE=16 node benchmarks/concurrent-reads.mjs --nodes 200000 [--exclusive] [--calls 400] > results.jsonl
//
// Each line: nodes, mode, callers, slow (a slow query looping beside the callers), throughput (calls per second over the callers'
// calls), p50 and p95 latency in ms of the callers' calls by kind. The calls are the same for every setting (a fixed list per
// caller), so the answers can be compared; `--check` compares every answer with that of a serial run.
import {loadNativeEngine} from '../packages/node/index.js';

const args = process.argv.slice(2);
const option = (name, fallback) => (args.includes(name) ? args[args.indexOf(name) + 1] : fallback);
const nodes = Number(option('--nodes', 200000));
const calls = Number(option('--calls', 400));
const slowCalls = Number(option('--slow-calls', 40)); // calls per caller while a slow call loops (the exclusive way waits ~one slow call for each)
const exclusive = args.includes('--exclusive');
const check = args.includes('--check');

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
const session = await engine.openSession();
// The baseline: one call at a time, as a queue in front of the session.
let tail = Promise.resolve();
const send = exclusive
  ? body => { const r = tail.then(() => session.text(body)); tail = r.catch(() => {}); return r; }
  : body => session.text(body);

const t0 = performance.now();
const imported = await session.run({op: 'import', graph: graph(nodes), limit: 400});
if (!imported.ok) throw Error(imported.error);
const importMs = performance.now() - t0;

const at = (caller, i) => `n${(caller * 7919 + i * 104729) % nodes}`;
const kinds = ['count', 'neighbourhood', 'details'];
const request = (caller, i) => {
  const a = at(caller, i);
  switch (kinds[i % 3]) {
    case 'count': return `{"op":"query","query":"MATCH (a {id: '${a}'})-[:calls*1..6]->(b) RETURN count(DISTINCT b) AS c"}`;
    case 'neighbourhood': return `{"op":"neighbourhood","nodeId":"${a}","hops":5}`;
    default: return `{"op":"details","nodeId":"${a}"}`;
  }
};
// A slow call: every node's out-degree grouped (a pass over all the edges).
const slow = `{"op":"query","query":"MATCH (a)-[:calls]->(b) RETURN a.id AS id, count(b) AS c ORDER BY c DESC LIMIT 5"}`;

// Warm: the first read builds the structures.
await send(request(0, 0)); await send(request(0, 1)); await send(request(0, 2));
const s0 = performance.now(); await send(slow); const slowMs = performance.now() - s0;

const quantile = (xs, q) => [...xs].sort((a, b) => a - b)[Math.min(xs.length - 1, Math.floor(xs.length * q))];
const expected = new Map();
if (check) for (let c = 0; c < 8; c++) for (let i = 0; i < calls; i++) expected.set(`${c}:${i}`, await send(request(c, i)));

for (const withSlow of [false, true]) {
  for (const callers of [1, 4, 8]) {
    let stop = false;
    let slowDone = 0;
    const background = withSlow ? (async () => { while (!stop) { await send(slow); slowDone++; } })() : null;
    const perCaller = withSlow ? Math.min(calls, slowCalls) : calls;
    const lat = {count: [], neighbourhood: [], details: []};
    const started = performance.now();
    await Promise.all(Array.from({length: callers}, async (_, c) => {
      for (let i = 0; i < perCaller; i++) {
        const t = performance.now();
        const answer = await send(request(c, i));
        lat[kinds[i % 3]].push(performance.now() - t);
        if (check && answer !== expected.get(`${c}:${i}`)) throw Error(`answer differs: caller ${c} call ${i}`);
      }
    }));
    const seconds = (performance.now() - started) / 1000;
    stop = true;
    await background;
    const all = Object.values(lat).flat();
    console.log(JSON.stringify({
      nodes, mode: exclusive ? 'exclusive' : 'shared', callers, slow: withSlow, calls: callers * perCaller, seconds: +seconds.toFixed(3),
      throughput: +(callers * perCaller / seconds).toFixed(1), p50: +quantile(all, 0.5).toFixed(3), p95: +quantile(all, 0.95).toFixed(3),
      byKind: Object.fromEntries(Object.entries(lat).map(([k, v]) => [k, {p50: +quantile(v, 0.5).toFixed(3), p95: +quantile(v, 0.95).toFixed(3)}])),
      slowCallsDuring: slowDone, slowCallMsAlone: +slowMs.toFixed(1), importMs: +importMs.toFixed(0), checked: check,
    }));
  }
}
