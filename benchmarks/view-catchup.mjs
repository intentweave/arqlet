#!/usr/bin/env node
// Provisional (#366, step 1 of the writes plan): what a view costs to catch up after a write to its source, by a redraw (the
// default) and by a patch (`catchUp: "patch"`), and whether the patched drawing is as good as the redrawn one.
//
//   node packages/node/build.mjs --profile release
//   node benchmarks/view-catchup.mjs --dataset code-10000 --limit 1000 [--reps 3] [--out benchmarks/results/FILE.jsonl]
//
// Setup: one native engine, two sources on a generated graph (`benchmarks/datasets/<dataset>.json`, see `generate.py`; one source
// per catch-up mode, given the same writes, so that the two always sit on the same revision and neither profits from what the other
// cached), and four view configurations on each. Scenarios (each repeated `--reps` times, in this order, on the same sources):
//   small    one write: a label change of a drawn symbol, a new symbol beside it and an edge to it
//   batch    eight such writes, then one catch-up
//   outside  one write that no view shows: a new symbol under a directory the views do not draw, with an edge to a node they do not draw
// A catch-up is timed as the first request after the write (`descriptor`, which needs no scene). "1 view" is the first
// configuration; "4 views" is the four catch-ups one after the other. Quality is measured after each catch-up on the scene of
// both views of a configuration (the engine's `metrics` op on the drawn boxes and routes): line-node hits, crossings, bends, and
// the routes that run against the edge's logical direction or are invalid. The two drawings may show different nodes (a patch
// keeps its selection, a redraw selects again), so the counts are beside each other, not equal.
import {readFileSync, writeFileSync} from 'node:fs';
import os from 'node:os';
import {execSync} from 'node:child_process';
import {loadNativeEngine} from '../packages/node/index.js';

const args = process.argv.slice(2);
const option = (name, fallback) => (args.includes(name) ? args[args.indexOf(name) + 1] : fallback);
const dataset = option('--dataset', 'code-10000');
const limit = Number(option('--limit', 1000));
const reps = Number(option('--reps', 3));
const out = option('--out', null);

const graph = JSON.parse(readFileSync(new URL(`./datasets/${dataset}.json`, import.meta.url)));
const parent = new Map(graph.nodes.map(n => [n.id, n.parentId ?? null]));
const kindOf = new Map(graph.nodes.map(n => [n.id, n.kind]));
const configs = [
  {name: 'default', limit},
  {name: 'incrementalPatch', limit, options: {incrementalPatch: true}},
  {name: 'half', limit: Math.max(50, Math.round(limit / 2))},
  {name: 'incrementalPatch+fixedBlocks', limit, options: {incrementalPatch: true, fixedBlocks: true}},
];

const engine = loadNativeEngine();
const ms = t => Math.round(t * 10) / 10;
const lines = [];
const emit = row => { lines.push(row); console.log(JSON.stringify(row)); };

const loadAvgAtStart = os.loadavg().map(x => Math.round(x * 100) / 100);
let t0 = performance.now();
// Two sources on the same graph, one per catch-up mode, so that neither mode profits from what the other one cached (the source
// keeps the selection of a limit for the views that follow).
const sources = {redraw: await engine.openSource(graph), patch: await engine.openSource(graph)};
emit({event: 'source', dataset, nodes: graph.nodes.length, edges: graph.edges.length, openMs: ms(performance.now() - t0)});

const views = [];
for (const config of configs) {
  const pair = {config};
  for (const mode of ['redraw', 'patch']) {
    t0 = performance.now();
    const request = {limit: config.limit, ...(config.options ? {options: config.options} : {}), ...(mode === 'patch' ? {catchUp: 'patch'} : {}), scene: false};
    const view = await sources[mode].openView(request);
    pair[mode] = view;
    emit({event: 'view', config: config.name, mode, openMs: ms(performance.now() - t0)});
  }
  views.push(pair);
}

/** The nodes a view draws that are symbols (leaves), from its scene. */
async function drawnSymbols(view) {
  const answer = await view.run({op: 'scene'});
  return answer.scene.nodes.filter(n => !n.container && !n.aggregate).map(n => n.id);
}

let counter = 0;
const idOf = () => `w${++counter}`;
const edgeEnds = new Map(graph.edges.map(e => [e.id, [e.source, e.target]]));

function smallWrite(symbol) {
  const node = idOf();
  const edge = idOf();
  edgeEnds.set(edge, [symbol, node]);
  return {
    changeNodes: [{id: symbol, label: `renamed ${node}`}],
    nodes: [{id: node, kind: kindOf.get(symbol) ?? 'symbol', label: `new ${node}`, parentId: parent.get(symbol)}],
    edges: [{id: edge, kind: 'call', source: symbol, target: node}],
  };
}

async function quality(view) {
  const answer = await view.run({op: 'scene'});
  const scene = answer.scene;
  const nodes = scene.nodes.map(n => ({id: n.id, parentId: n.parentId ?? null, container: !!n.container, x: n.bounds.x, y: n.bounds.y, width: n.bounds.width, height: n.bounds.height}));
  const edges = scene.routes.map(r => ({id: r.id, source: r.source, target: r.target, points: r.points, sourcePort: null, targetPort: null}));
  const result = await engine({op: 'metrics', drawing: {nodes, edges}});
  if (!result.ok) throw Error(result.error);
  const m = result.metrics;
  let reversed = 0;
  for (const r of scene.routes) {
    const ends = edgeEnds.get(r.id);
    if (ends && ends[0] !== ends[1] && r.source === ends[1] && r.target === ends[0]) reversed++;
  }
  return {
    nodes: scene.nodes.length, routes: scene.routes.length,
    invalidRoutes: scene.routes.filter(r => r.invalid).length, invalidNodes: scene.nodes.filter(n => n.invalid).length,
    reversedRoutes: reversed,
    lineNodeHits: m.lineNodeHits, crossings: m.crossings, bends: m.bends, length: Math.round(m.length), area: Math.round(m.area),
  };
}

/** Catches every view of the given mode up, timing each; answers the rows. */
async function catchUp(scenario, rep, mode, count) {
  const rows = [];
  for (const pair of views.slice(0, count)) {
    const t = performance.now();
    const answer = await pair[mode].run({op: 'descriptor'});
    const elapsed = performance.now() - t;
    if (!answer.ok) throw Error(JSON.stringify(answer));
    const done = answer.caughtUp ?? {};
    rows.push({config: pair.config.name, ms: ms(elapsed), path: done.catchUp, reason: done.reason, patches: done.patches, layout: done.layout, revision: answer.sourceRevision});
  }
  return rows;
}

const summary = [];
for (const scenario of ['small', 'outside', 'batch']) {
  for (let rep = 0; rep < reps; rep++) {
    const symbols = await drawnSymbols(views[2].patch);
    const pick = i => symbols[(rep * 37 + i * 101) % symbols.length];
    const writes = [];
    if (scenario === 'small') writes.push(smallWrite(pick(0)));
    else if (scenario === 'batch') for (let i = 0; i < 8; i++) writes.push(smallWrite(pick(i)));
    else {
      const shown = new Set(symbols);
      const hidden = graph.nodes.filter(n => n.id.includes('/') && !shown.has(n.id));
      const a = hidden[(rep * 7919) % hidden.length].id;
      const node = idOf();
      const edge = idOf();
      edgeEnds.set(edge, [a, node]);
      writes.push({nodes: [{id: node, kind: kindOf.get(a) ?? 'symbol', label: `outside ${node}`, parentId: parent.get(a)}], edges: [{id: edge, kind: 'call', source: a, target: node}]});
    }
    t0 = performance.now();
    for (const patch of writes) {
      for (const mode of ['redraw', 'patch']) {
        const answer = await sources[mode].write({op: 'patch', patch});
        if (!answer.ok) throw Error(JSON.stringify(answer));
      }
    }
    const writeMs = ms((performance.now() - t0) / 2); // per source
    const redraw = await catchUp(scenario, rep, 'redraw', configs.length);
    const patch = await catchUp(scenario, rep, 'patch', configs.length);
    const gate = [];
    for (const pair of views) {
      gate.push({config: pair.config.name, redraw: await quality(pair.redraw), patch: await quality(pair.patch)});
    }
    const row = {event: 'catchUp', dataset, scenario, rep, writes: writes.length, writeMs, redraw, patch, gate};
    emit(row);
    summary.push(row);
  }
}

const stats = (rows, pick) => {
  const xs = rows.map(pick).sort((a, b) => a - b);
  return {min: xs[0], median: xs[Math.floor(xs.length / 2)], max: xs[xs.length - 1]};
};
const table = [];
const when = new Date().toISOString().slice(0, 10);
const rev = execSync('git rev-parse --short HEAD').toString().trim();
const dirty = execSync('git status --porcelain --untracked-files=no').toString().trim() ? ' (working tree with changes)' : '';
table.push(`### ${dataset}: ${graph.nodes.length} nodes, ${graph.edges.length} edges, views of ${limit} nodes (${reps} repetitions)\n`);
table.push('| scenario | views | redraw ms (min / median / max) | patch ms (min / median / max) | paths taken by the patch views |');
table.push('|---|---|---|---|---|');
for (const scenario of ['small', 'outside', 'batch']) {
  const rows = summary.filter(r => r.scenario === scenario);
  for (const count of [1, 4]) {
    const total = (r, mode) => r[mode].slice(0, count).reduce((s, x) => s + x.ms, 0);
    const a = stats(rows, r => total(r, 'redraw'));
    const b = stats(rows, r => total(r, 'patch'));
    const paths = {};
    for (const r of rows) for (const x of r.patch.slice(0, count)) paths[x.path] = (paths[x.path] ?? 0) + 1;
    const why = new Set(rows.flatMap(r => r.patch.slice(0, count)).filter(x => x.path === 'redraw').map(x => x.reason.replace(/\d+/g, 'N')));
    table.push(`| ${scenario} (${rows[0].writes} write${rows[0].writes > 1 ? 's' : ''}) | ${count} | ${ms(a.min)} / ${ms(a.median)} / ${ms(a.max)} | ${ms(b.min)} / ${ms(b.median)} / ${ms(b.max)} | ${Object.entries(paths).map(([k, v]) => `${k} ${v}`).join(', ')}${why.size ? ` (redraw: ${[...why].join('; ')})` : ''} |`);
  }
}
table.push('\nQuality after each catch-up, patch against redraw of the same configuration and revision (sums over the repetitions; hits = line-node hits):\n');
table.push('| scenario | configuration | hits redraw / patch | crossings redraw / patch | bends redraw / patch | reversed routes patch | invalid routes patch | nodes redraw / patch | routes redraw / patch |');
table.push('|---|---|---|---|---|---|---|---|---|');
for (const scenario of ['small', 'outside', 'batch']) {
  for (const config of configs) {
    const cells = summary.filter(r => r.scenario === scenario).map(r => r.gate.find(g => g.config === config.name));
    const sum = (side, key) => cells.reduce((s, c) => s + c[side][key], 0);
    table.push(`| ${scenario} | ${config.name} | ${sum('redraw', 'lineNodeHits')} / ${sum('patch', 'lineNodeHits')} | ${sum('redraw', 'crossings')} / ${sum('patch', 'crossings')} | ${sum('redraw', 'bends')} / ${sum('patch', 'bends')} | ${sum('patch', 'reversedRoutes')} | ${sum('patch', 'invalidRoutes') + sum('patch', 'invalidNodes')} | ${sum('redraw', 'nodes')} / ${sum('patch', 'nodes')} | ${sum('redraw', 'routes')} / ${sum('patch', 'routes')} |`);
  }
}
const header = {event: 'run', loadAvgAtStart, date: when, revision: rev + dirty, dataset, limit, reps, node: process.version, platform: `${os.platform()} ${os.arch()}`, cpu: os.cpus()[0].model, cpus: os.cpus().length, memoryGiB: Math.round(os.totalmem() / 2 ** 30), loadAvgAtEnd: os.loadavg().map(x => Math.round(x * 100) / 100), build: 'release (packages/node/build.mjs --profile release)', threadpool: process.env.UV_THREADPOOL_SIZE ?? 'default'};
console.log(JSON.stringify(header));
console.log(table.join('\n'));
if (out) writeFileSync(out, [header, ...lines].map(r => JSON.stringify(r)).join('\n') + '\n');
if (out) writeFileSync(out.replace(/\.jsonl$/, '.table.md'), `${JSON.stringify(header)}\n\n${table.join('\n')}\n`);
