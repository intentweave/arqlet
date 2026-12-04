#!/usr/bin/env node
// Provisional (#366, step 2 of the writes plan): what a write to a source costs with several open views, when the views are laid out
// by the write (`layoutOn: "write"`, eager) and when they are laid out on demand (`layoutOn: "draw"`), with the source's staging of a
// write shared by its views (the default) and not shared (`openSource(graph, {sharedStaging: false})`, what 0.13 did).
//
//   node packages/node/build.mjs --profile release
//   node benchmarks/view-layout-on-demand.mjs --dataset code-10000 --limit 1000 [--reps 3] [--out benchmarks/results/FILE.jsonl]
//
// Setup: one native engine; for each of the four combinations (eager/on demand x shared/unshared staging) one source on a generated
// graph (`benchmarks/datasets/<dataset>.json`, `generate.py`) with four views of `catchUp: "patch"` (the configurations of
// `view-catchup.mjs`; the first N are the "N views"). Each source gets the same writes. Scenario: K writes (a label change of a drawn
// symbol, a new symbol beside it and an edge to it), then one request that needs every view's drawing (`layout`, no scene in the
// answer). Timed: the K writes together (`writeMs`: for eager views it includes the layouts) and the read (`readMs`: for views laid
// out on demand it is the catch-up). K is 1, 8 and 32 (32 is more than the rule's 16 writes behind: the views redraw, on demand;
// eager views patch each write). The views' drawings after the scenario are compared between the four sources for the same K where the
// layout is the same by construction (shared against unshared staging: byte-identical; checked on the scene).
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
const writeCounts = option('--writes', '1,8,32').split(',').map(Number);

const graph = JSON.parse(readFileSync(new URL(`./datasets/${dataset}.json`, import.meta.url)));
const parent = new Map(graph.nodes.map(n => [n.id, n.parentId ?? null]));
const kindOf = new Map(graph.nodes.map(n => [n.id, n.kind]));
const configs = [
  {name: 'default', limit},
  {name: 'incrementalPatch', limit, options: {incrementalPatch: true}},
  {name: 'half', limit: Math.max(50, Math.round(limit / 2))},
  {name: 'incrementalPatch+fixedBlocks', limit, options: {incrementalPatch: true, fixedBlocks: true}},
];
const combos = [
  {name: 'eager, shared', layoutOn: 'write', shared: true},
  {name: 'eager, unshared', layoutOn: 'write', shared: false},
  {name: 'on demand, shared', layoutOn: 'draw', shared: true},
  {name: 'on demand, unshared', layoutOn: 'draw', shared: false},
];

const engine = loadNativeEngine();
const ms = t => Math.round(t * 10) / 10;
const lines = [];
const emit = row => { lines.push(row); console.log(JSON.stringify(row)); };
const loadAvgAtStart = os.loadavg().map(x => Math.round(x * 100) / 100);

let counter = 0;
const idOf = () => `w${++counter}`;
function smallWrite(symbol) {
  const node = idOf();
  const edge = idOf();
  return {
    changeNodes: [{id: symbol, label: `renamed ${node}`}],
    nodes: [{id: node, kind: kindOf.get(symbol) ?? 'symbol', label: `new ${node}`, parentId: parent.get(symbol)}],
    edges: [{id: edge, kind: 'call', source: symbol, target: node}],
  };
}

const states = [];
for (const combo of combos) {
  const source = await engine.openSource(graph, combo.shared ? {} : {sharedStaging: false});
  const views = [];
  for (const config of configs) {
    views.push(await source.openView({limit: config.limit, ...(config.options ? {options: config.options} : {}), catchUp: 'patch', layoutOn: combo.layoutOn, scene: false}));
  }
  states.push({combo, source, views});
}
const first = await states[0].views[2].run({op: 'scene'});
const symbols = first.scene.nodes.filter(n => !n.container && !n.aggregate).map(n => n.id);

const rows = [];
for (const writes of writeCounts) {
  for (let rep = 0; rep < reps; rep++) {
    // The same writes for every source in this repetition.
    const patches = Array.from({length: writes}, (_, i) => smallWrite(symbols[(rep * 37 + i * 101 + writes) % symbols.length]));
    const scenes = {};
    for (const {combo, source, views} of states) {
      let t = performance.now();
      const answers = [];
      for (const patch of patches) answers.push(await source.write({op: 'patch', patch}));
      const writeMs = performance.now() - t;
      if (answers.some(a => !a.ok)) throw Error(JSON.stringify(answers.find(a => !a.ok)));
      const perView = [];
      for (const view of views) {
        t = performance.now();
        const answer = await view.run({op: 'layout', scene: false});
        const elapsed = performance.now() - t;
        if (!answer.ok) throw Error(JSON.stringify(answer));
        perView.push({ms: ms(elapsed), path: answer.caughtUp?.catchUp ?? 'already', reason: answer.caughtUp?.reason, shared: answer.caughtUp?.sharedStagings});
      }
      for (const n of [1, 4]) {
        const readMs = perView.slice(0, n).reduce((s, x) => s + x.ms, 0);
        // The layout work of the views is not in the write for views laid out on demand, and is in it for eager views; the write has
        // always paid for the source's own staging.
        const row = {event: 'scenario', dataset, combo: combo.name, writes, rep, views: n, writeMs: ms(writeMs), readMs: ms(readMs), totalMs: ms(writeMs + readMs),
          paths: perView.slice(0, n).map(x => x.path), reasons: [...new Set(perView.slice(0, n).map(x => x.reason).filter(Boolean))]};
        rows.push(row);
        if (n === 1) emit({...row, perView});
      }
      scenes[combo.name] = JSON.stringify((await views[0].run({op: 'scene'})).scene);
    }
    // Shared against unshared staging: the same layout from the same writes.
    for (const mode of ['eager', 'on demand']) {
      const same = scenes[`${mode}, shared`] === scenes[`${mode}, unshared`];
      emit({event: 'identical', writes, rep, mode, sceneIdenticalSharedUnshared: same});
      if (!same) throw Error(`shared and unshared staging drew different scenes (${mode}, ${writes} writes)`);
    }
  }
}

const stats = xs => { xs = [...xs].sort((a, b) => a - b); return `${ms(xs[0])} / ${ms(xs[Math.floor(xs.length / 2)])} / ${ms(xs[xs.length - 1])}`; };
const when = new Date().toISOString().slice(0, 10);
const rev = execSync('git rev-parse --short HEAD').toString().trim();
const dirty = execSync('git status --porcelain --untracked-files=no').toString().trim() ? ' (working tree with changes)' : '';
const table = [`### ${dataset}: ${graph.nodes.length} nodes, ${graph.edges.length} edges, views of ${limit} nodes (${reps} repetitions)\n`,
  'Milliseconds, min / median / max of the repetitions. write = K writes together (eager views are laid out inside it); read = one `layout` request to each of the N views (on demand: the catch-up); total = write + read.\n',
  '| writes | views | combination | write ms | read ms | total ms | paths of the views |', '|---|---|---|---|---|---|---|'];
for (const writes of writeCounts) {
  for (const n of [1, 4]) {
    for (const combo of combos) {
      // Eager views are laid out inside the write whatever the number of views asked after it: all four are open, so only the 4-view row is that cost.
      if (combo.layoutOn === 'write' && n === 1) continue;
      const r = rows.filter(x => x.writes === writes && x.views === n && x.combo === combo.name);
      const paths = {};
      for (const x of r) for (const p of x.paths) paths[p] = (paths[p] ?? 0) + 1;
      const why = [...new Set(r.flatMap(x => x.reasons).map(s => s.replace(/\d+/g, 'N')))];
      table.push(`| ${writes} | ${n} | ${combo.name} | ${stats(r.map(x => x.writeMs))} | ${stats(r.map(x => x.readMs))} | ${stats(r.map(x => x.totalMs))} | ${Object.entries(paths).map(([k, v]) => `${k} ${v}`).join(', ')}${why.length ? ` (${why.join('; ')})` : ''} |`);
    }
  }
}
const header = {event: 'run', loadAvgAtStart, date: when, revision: rev + dirty, dataset, limit, reps, node: process.version, platform: `${os.platform()} ${os.arch()}`, cpu: os.cpus()[0].model, cpus: os.cpus().length, memoryGiB: Math.round(os.totalmem() / 2 ** 30), loadAvgAtEnd: os.loadavg().map(x => Math.round(x * 100) / 100), build: 'release (packages/node/build.mjs --profile release)', threadpool: process.env.UV_THREADPOOL_SIZE ?? 'default'};
console.log(JSON.stringify(header));
console.log(table.join('\n'));
if (out) writeFileSync(out, [header, ...lines].map(r => JSON.stringify(r)).join('\n') + '\n');
if (out) writeFileSync(out.replace(/\.jsonl$/, '.table.md'), `${JSON.stringify(header)}\n\n${table.join('\n')}\n`);
for (const {source} of states) await source.close();
