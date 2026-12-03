#!/usr/bin/env node
// Provisional (#407, #408): two measurements on one native session (@arqlet/node).
//
//   node packages/node/build.mjs --profile fast --features query
//   UV_THREADPOOL_SIZE=16 node benchmarks/reads-407-408.mjs --part trace --nodes 200000 > trace.jsonl
//   UV_THREADPOOL_SIZE=16 node benchmarks/reads-407-408.mjs --part mix --nodes 200000 > mix.jsonl
//
// `trace`: the latency (p50, min over `--runs`, ms) of `trace` for a path of one hop and of many hops (a chain of `--chain` nodes
// beside the random graph, forward and against its direction, mode shortest and all), next to `neighbourhood` of one node as the
// reference that answers from kept structures. Every call is repeated `--runs` times after one warm-up.
// `mix`: the latency of small reads (details, neighbourhood, a count query) from `--callers` callers at once,
// alone and beside a background loop of a slow call: a count over all edges (`count`), and an id list with a large result
// (`idlist`: every edge's two ids, `--rows` rows). p50 and p95 in ms per run, then the median and the minimum over `--repeat` runs.
import {loadNativeEngine} from '../packages/node/index.js';
import os from 'node:os';

const args = process.argv.slice(2);
const option = (name, fallback) => (args.includes(name) ? args[args.indexOf(name) + 1] : fallback);
const part = option('--part', 'trace');
const nodes = Number(option('--nodes', 200000));
const chain = Number(option('--chain', 2000));
const runs = Number(option('--runs', 15));
const callers = Number(option('--callers', 4));
const repeat = Number(option('--repeat', 3));
const rows = Number(option('--rows', 300000));
const parseSlow = args.includes('--parse-slow'); // the slow call through `run` (the answer is parsed on the main thread), not `text`
const smallCalls = Number(option('--calls', 300));
const idQuery = option('--idlist', `MATCH (a)-[:calls]->(b) RETURN a.id AS a, b.id AS b LIMIT ${rows}`);

function graph(n) {
  let s = 7;
  const next = () => (s = (s * 1103515245 + 12345) % 2147483648) / 2147483648;
  const ns = Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'service', label: `Node ${i}`}));
  const es = Array.from({length: Math.round(n * 1.5)}, (_, i) => ({
    id: `e${i}`, kind: 'calls', source: `n${Math.floor(next() * n)}`, target: `n${Math.floor(next() * n)}`,
  }));
  // A chain beside the random graph (no edge joins them): a path of many hops, and the same path asked the other way round.
  for (let i = 0; i < chain; i++) ns.push({id: `c${i}`, kind: 'service', label: `Chain ${i}`});
  for (let i = 0; i + 1 < chain; i++) es.push({id: `ce${i}`, kind: 'calls', source: `c${i}`, target: `c${i + 1}`});
  return {nodes: ns, edges: es};
}

const quantile = (xs, q) => [...xs].sort((a, b) => a - b)[Math.min(xs.length - 1, Math.floor(xs.length * q))];
const machine = {cpu: os.cpus()[0].model, cores: os.cpus().length, load: os.loadavg().map(x => +x.toFixed(1)), threadpool: process.env.UV_THREADPOOL_SIZE ?? '4'};

const engine = loadNativeEngine();
const session = await engine.openSession();
const t0 = performance.now();
const imported = await session.run({op: 'import', graph: graph(nodes), limit: 400});
if (!imported.ok) throw Error(imported.error);
const importMs = +(performance.now() - t0).toFixed(0);
if (args.includes('--payload')) {
  // Properties of every node (`name`, `uid`), as a session with content has, for queries that read them.
  for (let from = 0; from < nodes; from += 20000) {
    const set = {};
    for (let i = from; i < Math.min(nodes, from + 20000); i++) set[`n${i}`] = {name: `name${(i * 7919) % nodes}`, uid: i};
    const a = await session.run({op: 'payload', set: {nodes: set}, scene: false});
    if (!a.ok) throw Error(a.error);
  }
}

if (part === 'trace') {
  const cases = {
    'trace 1 hop': '{"op":"trace","from":"c10","to":"c11"}',
    'trace 1 hop, reversed': '{"op":"trace","from":"c11","to":"c10"}',
    [`trace ${chain - 1} hops`]: `{"op":"trace","from":"c0","to":"c${chain - 1}"}`,
    [`trace ${chain - 1} hops, reversed`]: `{"op":"trace","from":"c${chain - 1}","to":"c0"}`,
    'trace 1 hop, mode all': '{"op":"trace","from":"c10","to":"c11","mode":"all"}',
    'trace random pair': `{"op":"trace","from":"n1","to":"n${Math.floor(nodes / 2)}"}`,
    'neighbourhood 1 hop (reference)': '{"op":"neighbourhood","nodeId":"c10"}',
  };
  const first = performance.now();
  await session.text(cases['trace 1 hop']);
  const firstMs = +(performance.now() - first).toFixed(1);
  for (const [name, body] of Object.entries(cases)) {
    await session.text(body);
    const ms = [];
    let answer;
    for (let i = 0; i < runs; i++) {
      const t = performance.now();
      answer = await session.text(body);
      ms.push(performance.now() - t);
    }
    const a = JSON.parse(answer);
    console.log(JSON.stringify({part, name, nodes, chain, p50: +quantile(ms, 0.5).toFixed(3), min: +Math.min(...ms).toFixed(3),
      found: a.found, reversed: a.reversed, length: a.length, pathNodes: (a.nodes ?? []).length, first: (a.nodes ?? []).slice(0, 2),
      last: (a.nodes ?? []).slice(-2), firstCallMs: firstMs, importMs, machine}));
  }
} else {
  const at = (caller, i) => `n${(caller * 7919 + i * 104729) % nodes}`;
  const kinds = ['details', 'neighbourhood', 'count'];
  const request = (caller, i) => {
    const a = at(caller, i);
    switch (kinds[i % 3]) {
      case 'details': return `{"op":"details","nodeId":"${a}"}`;
      case 'neighbourhood': return `{"op":"neighbourhood","nodeId":"${a}","hops":2}`;
      default: return `{"op":"query","query":"MATCH (a {id: '${a}'})-[:calls*1..3]->(b) RETURN count(DISTINCT b) AS c"}`;
    }
  };
  const slows = {
    none: null,
    count: `{"op":"query","query":"MATCH (a)-[:calls]->(b) RETURN count(b) AS c"}`,
    idlist: JSON.stringify({op: 'query', query: idQuery, limit: rows}),
  };
  for (const body of Object.values(slows)) if (body) { await session.text(body); }
  for (let i = 0; i < 8; i++) await session.text(request(0, i));
  for (const [name, body] of Object.entries(slows)) {
    if (body) {
      const t = performance.now();
      const answer = await session.text(body);
      console.error(name, 'alone ms', (performance.now() - t).toFixed(0), 'bytes', answer.length, answer.slice(0, 120));
    }
  }
  const results = {};
  for (let r = 0; r < repeat; r++) {
    for (const [name, body] of Object.entries(slows)) {
      let stop = false;
      let slowDone = 0;
      const slowMs = [];
      const background = body ? (async () => { while (!stop) { const t = performance.now(); await (parseSlow ? session.run(JSON.parse(body)) : session.text(body)); slowMs.push(performance.now() - t); slowDone++; } })() : null;
      const lat = [];
      await Promise.all(Array.from({length: callers}, async (_, c) => {
        for (let i = 0; i < smallCalls; i++) {
          const t = performance.now();
          await session.text(request(c, i));
          lat.push(performance.now() - t);
        }
      }));
      stop = true;
      await background;
      (results[name] ??= []).push({p50: quantile(lat, 0.5), p95: quantile(lat, 0.95), max: Math.max(...lat), slowDone,
        slowMedianMs: slowMs.length ? quantile(slowMs, 0.5) : null});
    }
  }
  for (const [name, list] of Object.entries(results)) {
    const f = key => list.map(x => x[key]);
    console.log(JSON.stringify({part, slow: name, nodes, callers, calls: smallCalls, rows, repeat,
      p50Median: +quantile(f('p50'), 0.5).toFixed(3), p50Min: +Math.min(...f('p50')).toFixed(3),
      p95Median: +quantile(f('p95'), 0.5).toFixed(3), p95Min: +Math.min(...f('p95')).toFixed(3),
      maxMedian: +quantile(f('max'), 0.5).toFixed(1), slowCallsPerRun: f('slowDone'),
      slowMedianMs: list[0].slowMedianMs === null ? null : +quantile(f('slowMedianMs'), 0.5).toFixed(1), importMs, machine,
      perRun: list.map(x => ({p50: +x.p50.toFixed(3), p95: +x.p95.toFixed(3)}))}));
  }
}
await session.close?.();
