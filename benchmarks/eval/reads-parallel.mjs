#!/usr/bin/env node
// Provisional (#491): latency of reads beside a slow read on one native session, and of mixed reads in parallel.
//
//   node packages/node/build.mjs --profile fast --features query
//   node benchmarks/eval/reads-parallel.mjs [--nodes 200000] [--state cold|warm] [--scenario slow|mix|all] > out.jsonl
//
// Scenario `slow`: one slow read (every id of a large reach set) is sent, and right after it a count and a `details`; each answer's
// latency (from its own send) and `exclusiveReads` are recorded. Scenario `mix`: 16 reads sent at once (cheap and expensive).
// `--state cold` sends them right after an import (no read structure built); `warm` after one small read of each kind.
// Synthetic graph (mulberry32 seed 7, 1.5 edges per node). Set UV_THREADPOOL_SIZE before starting node to size libuv's pool.
import {loadNativeEngine} from '../../packages/node/index.js';

const args = process.argv.slice(2);
const option = (name, fallback) => (args.includes(name) ? args[args.indexOf(name) + 1] : fallback);
const nodes = Number(option('--nodes', 200000));
const state = option('--state', 'cold');
const scenario = option('--scenario', 'all');
const repeat = Number(option('--repeat', 3));

function graph(n) {
  // mulberry32, seed 7 (the LCG of the older drivers loses bits in doubles and makes few edges leave the first nodes).
  let s = 7;
  const next = () => {
    s = (s + 0x6d2b79f5) >>> 0;
    let t = Math.imul(s ^ (s >>> 15), 1 | s);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const ns = Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'service', label: `Node ${i}`}));
  const es = Array.from({length: Math.round(n * 1.5)}, (_, i) => ({
    id: `e${i}`, kind: 'calls', source: `n${Math.floor(next() * n)}`, target: `n${Math.floor(next() * n)}`,
  }));
  return {nodes: ns, edges: es};
}
const q = (query, limit) => JSON.stringify({op: 'query', query, ...(limit ? {limit} : {})});
// A start node in the giant component: the source of edge e0's target's first out-edge chain is not needed, any node with out-edges
// and a large reach will do; `start` is found once, on a throwaway session, as the node with the largest reach among a few.
let start = 'n0';
const requests = {
  get reachIds() { return q(`MATCH (a {id: '${start}'})-[:calls*1..40]->(b) RETURN DISTINCT b.id AS id`, 1000000); },
  get reachCount() { return q(`MATCH (a {id: '${start}'})-[:calls*1..40]->(b) RETURN count(DISTINCT b) AS c`); },
  count: q('MATCH (n) RETURN count(n) AS c'),
  degree: q("MATCH (a {id: 'n7'})-[:calls]->(b) RETURN count(b) AS c"),
  details: i => `{"op":"details","nodeId":"n${(i * 104729) % nodes}"}`,
  neighbourhood: i => `{"op":"neighbourhood","nodeId":"n${(i * 7919) % nodes}","hops":3}`,
  find: i => `{"op":"find","query":"node ${i}"}`,
};

async function fresh() {
  const engine = loadNativeEngine();
  const session = await engine.openSession();
  const imported = await session.run({op: 'import', graph: graph(nodes), limit: 400});
  if (!imported.ok) throw Error(imported.error);
  if (state === 'warm') {
    await session.text(requests.count); await session.text(requests.details(1)); await session.text(requests.neighbourhood(1));
  }
  return {engine, session};
}

// Sends every [name, text] at once; answers each one's latency (ms from its own send) and answer size.
async function burst({engine, session}, list, label) {
  const before = engine.exclusiveReads();
  const t0 = performance.now();
  const out = await Promise.all(list.map(async ([name, text]) => {
    const t = performance.now();
    const answer = await session.text(text);
    return {name, ms: +(performance.now() - t).toFixed(1), bytes: answer.length, ok: !answer.includes('"ok":false'), ...(args.includes('--head') ? {head: answer.slice(0, 160)} : {})};
  }));
  const total = +(performance.now() - t0).toFixed(1);
  console.log(JSON.stringify({scenario: label, state, nodes, pool: process.env.UV_THREADPOOL_SIZE ?? 'default(4)', exclusiveReads: engine.exclusiveReads() - before, totalMs: total, answers: out}));
}

{
  const {session} = await fresh();
  let best = -1;
  for (let i = 0; i < 12; i++) {
    const id = `n${i * 17}`;
    const a = JSON.parse(await session.text(q(`MATCH (a {id: '${id}'})-[:calls*1..40]->(b) RETURN count(DISTINCT b) AS c`)));
    const c = a.rows?.[0]?.[0] ?? 0;
    if (c > best) { best = c; start = id; }
  }
  console.error(JSON.stringify({start, reach: best}));
}
for (let r = 0; r < repeat; r++) {
  if (scenario === 'slow' || scenario === 'all') {
    const s = await fresh();
    await burst(s, [['reachIds', requests.reachIds], ['count', requests.count], ['details', requests.details(3)], ['reachCount', requests.reachCount]], 'slow-then-fast');
  }
  if (scenario === 'mix' || scenario === 'all') {
    const s = await fresh();
    const list = [['reachIds', requests.reachIds], ['reachCount', requests.reachCount], ['count', requests.count]];
    for (let i = 0; list.length < 16; i++) list.push([['details', requests.details(i)], ['neighbourhood', requests.neighbourhood(i)], ['find', requests.find(i)], ['degree', requests.degree]][i % 4]);
    await burst(s, list, 'mix16');
  }
}
