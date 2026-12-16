#!/usr/bin/env node
// Provisional (#722, measurement only): the time of an organic import (`defaultStrategy: "organic"`, the first layout at once) of
// seeded graphs shaped like the demo explorer's inputs (the issue's single runs: 200 nodes, up to 506 edges, edge kinds as "aspects":
// 25 ms with the advisor aspect alone, 0.35 s with workplace, 4.8 s with awards, 18 s with works, 28 s with all eight) and denser ones.
// The explorer's own data is not in this repository: these are seeded stand-ins of the same counts, so the figures are for the engine,
// not for that data. A graph of the host's own (JSON, outside the repository) can be added with `--file PATH`.
//
//   node packages/node/build.mjs --features query        # or ARQLET_NODE_ADDON=/path/to/arqlet.node
//   node benchmarks/organic-import.mjs --reps 5 [--timeout 300] [--only NAME] [--file PATH] > organic-import.jsonl
//
// One process per run (an import cannot be interrupted), killed after `--timeout` seconds and recorded as `timedOut`. One JSON line per
// run: input, counts, wall time of the import request, FNV-1a of the answer (the same in every repetition), the 1-minute load.
import {spawnSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {availableParallelism, loadavg} from 'node:os';
import {loadNativeEngine} from '../packages/node/index.js';

const args = process.argv.slice(2);
const option = (name, fallback) => (args.includes(name) ? args[args.indexOf(name) + 1] : fallback);

const ASPECTS = ['advisor', 'workplace', 'awards', 'works', 'studentOf', 'memberOf', 'influencedBy', 'collaboratedWith'];
// name, nodes, edges: the first five follow the issue's single runs (cumulative aspects, 200 nodes); the others are denser.
const INPUTS = [
  ['aspects-1-advisor', 200, 40, 1],
  ['aspects-2-workplace', 200, 110, 2],
  ['aspects-3-awards', 200, 220, 3],
  ['aspects-4-works', 200, 380, 4],
  ['aspects-8-all', 200, 506, 8],
  ['dense-200n-1000e', 200, 1000, 8],
  ['dense-200n-2000e', 200, 2000, 8],
  ['dense-500n-1500e', 500, 1500, 8],
];

function graph(nodes, edges, aspects, seed = 722) {
  let s = seed;
  const next = n => Math.floor(((s = (s * 1103515245 + 12345) % 2147483648) / 2147483648) * n);
  const ns = Array.from({length: nodes}, (_, i) => ({id: `q${i}`, kind: i % 3 === 0 ? 'person' : 'entity', label: `Q${i}`}));
  const es = Array.from({length: edges}, (_, i) => {
    const a = next(nodes);
    // Mostly neighbours in a ring of communities, a fifth anywhere: a graph with some structure, not a random one.
    const b = next(5) === 0 ? next(nodes) : (a + 1 + next(12)) % nodes;
    return {id: `r${i}`, kind: ASPECTS[i % aspects], source: `q${a}`, target: `q${b === a ? (a + 1) % nodes : b}`};
  });
  return {nodes: ns, edges: es, defaultStrategy: 'organic'};
}

const fnv = text => {
  let h = 0xcbf29ce484222325n;
  for (const b of Buffer.from(text)) h = ((h ^ BigInt(b)) * 0x100000001b3n) & 0xffffffffffffffffn;
  return h.toString(16).padStart(16, '0');
};

if (args.includes('--child')) {
  const [name, nodes, edges, aspects] = [option('--name'), Number(option('--nodes')), Number(option('--edges')), Number(option('--aspects'))];
  const file = option('--file');
  const g = file ? JSON.parse(readFileSync(file, 'utf8')) : graph(nodes, edges, aspects);
  if (file) g.defaultStrategy = 'organic';
  const engine = loadNativeEngine();
  const session = await engine.openSession();
  const request = JSON.stringify({op: 'import', graph: g, scene: false, limit: Math.min(g.nodes.length, 10000)});
  const t0 = performance.now();
  const text = await session.text(request);
  const ms = performance.now() - t0;
  const answer = JSON.parse(text);
  console.log(JSON.stringify({input: name, nodes: g.nodes.length, edges: g.edges.length, importMs: +ms.toFixed(1), ok: answer.ok === true,
    error: answer.ok === true ? undefined : answer.error, answerBytes: text.length, answerHash: fnv(text)}));
  process.exit(0);
}

const reps = Number(option('--reps', 5));
const timeoutS = Number(option('--timeout', 300));
const only = option('--only');
const runs = INPUTS.filter(([name]) => !only || name === only).map(([name, n, e, a]) => ['--name', name, '--nodes', n, '--edges', e, '--aspects', a]);
if (option('--file')) runs.push(['--name', `file:${option('--file')}`, '--file', option('--file')]);
console.log(JSON.stringify({measure: 'environment', reps, timeoutS, cores: availableParallelism(), node: process.version,
  addon: process.env.ARQLET_NODE_ADDON ?? 'packages/node', load1: loadavg()[0]}));
for (const run of runs) {
  for (let rep = 0; rep < reps; rep++) {
    const load1 = loadavg()[0];
    const r = spawnSync(process.execPath, [import.meta.filename, '--child', ...run.map(String)], {encoding: 'utf8', timeout: timeoutS * 1000, maxBuffer: 1 << 24});
    const row = r.error?.code === 'ETIMEDOUT' ? {input: run[1], timedOut: true, timeoutS} : r.status === 0 ? JSON.parse(r.stdout.trim().split('\n').pop()) : {input: run[1], failed: true, status: r.status, stderr: r.stderr.slice(0, 300)};
    console.log(JSON.stringify({measure: 'run', rep, load1: +load1.toFixed(2), ...row}));
    if (row.timedOut) break; // the next repetitions of the same input would take as long again
  }
}
