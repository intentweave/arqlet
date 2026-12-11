#!/usr/bin/env node
// Provisional (#490): the time to the first picture of a large overview, and to the whole one, with and without a node budget.
//
//   node packages/node/build.mjs --profile fast
//   node benchmarks/first-overview.mjs --nodes 200000 --case lens [--budgets 2000,20000] [--threads 1] [--repeat 1] > results.jsonl
//
// `--case lens`: a synthetic tree (three levels of containers, leaves below, 1.5 edges per node, seed fixed) opened as a source with
// one lens (its groups) and a lens view; the overview is the view's. `--case roots`: the same kind of graph as an as-is overview of a
// session, with `--roots` top-level folders (default 10000). Each line is one measurement: `what` is `whole` (no budget, today's
// answer), `first` (the first budget alone) or `ladder` (the pictures one after the other: `stepMs` per picture, `totalMs` to the whole
// one). A header line has the machine, the load, the revision and the options. Synthetic data only.
import {execFileSync} from 'node:child_process';
import os from 'node:os';
import {loadNativeEngine} from '../packages/node/index.js';
import {createOverviewSession, overviewProgressively} from '../packages/engine-client/session.js';

const args = process.argv.slice(2);
const option = (name, fallback) => (args.includes(name) ? args[args.indexOf(name) + 1] : fallback);
const nodes = Number(option('--nodes', 40000));
const kind = option('--case', 'lens');
const budgets = option('--budgets', '2000,20000').split(',').map(Number);
const threads = Number(option('--threads', 1));
const repeat = Number(option('--repeat', 1));
const roots = Number(option('--roots', 10000));
const skipWhole = args.includes('--skip-whole');
const onlyWhole = args.includes('--only-whole'); // #565: the whole picture alone (no first picture, no ladder)
const communities = option('--communities', undefined);
const git = what => { try { return execFileSync('git', what, {encoding: 'utf8'}).trim(); } catch { return ''; } };
const sh = (cmd, a) => { try { return execFileSync(cmd, a, {encoding: 'utf8'}).trim(); } catch { return ''; } };

let seed = 7;
const next = () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648;
const gnodes = [];
const path = {};
let leaves;
if (kind === 'lens') {
  const tops = Math.max(1, Math.round(nodes / 2000)), mids = Math.max(2, Math.round(nodes / 200)), lows = Math.max(4, Math.round(nodes / 20));
  for (let i = 0; i < tops; i++) gnodes.push({id: `c0-${i}`, kind: 'folder', label: `Top ${i}`, parentId: null});
  for (let i = 0; i < mids; i++) gnodes.push({id: `c1-${i}`, kind: 'folder', label: `Mid ${i}`, parentId: `c0-${i % tops}`});
  for (let i = 0; i < lows; i++) gnodes.push({id: `c2-${i}`, kind: 'folder', label: `Low ${i}`, parentId: `c1-${i % mids}`});
  leaves = nodes - gnodes.length;
  for (let i = 0; i < leaves; i++) {
    const low = i % lows;
    gnodes.push({id: `n${i}`, kind: `k${i % 8}`, label: `Node ${i}`, parentId: `c2-${low}`});
    path[`n${i}`] = [`c0-${(low % mids) % tops}`, `c1-${low % mids}`, `c2-${low}`];
  }
} else {
  for (let i = 0; i < roots; i++) gnodes.push({id: `r${i}`, kind: 'folder', label: `Root ${i}`, parentId: null});
  leaves = nodes - roots;
  for (let i = 0; i < leaves; i++) gnodes.push({id: `n${i}`, kind: `k${i % 8}`, label: `Node ${i}`, parentId: `r${i % roots}`});
}
const edges = Array.from({length: Math.round(nodes * 1.5)}, (_, i) => ({
  id: `e${i}`, kind: 'calls', source: `n${Math.floor(next() * leaves)}`, target: `n${Math.floor(next() * leaves)}`}));
const graph = {nodes: gnodes, edges};

const engine = loadNativeEngine();
const options = communities === undefined ? {} : {communities: Number(communities)};
const base = {options, threads, ...(process.env.TIMINGS ? {timings: true} : {})};
console.log(JSON.stringify({
  header: true, issue: 490, case: kind, nodes, edges: edges.length, roots: kind === 'roots' ? roots : undefined, budgets, threads, communities,
  revision: git(['rev-parse', '--short', 'HEAD']), dirty: git(['status', '--porcelain', '--untracked-files=no']) !== '',
  machine: sh('sysctl', ['-n', 'machdep.cpu.brand_string']) || os.cpus()[0]?.model, cores: os.cpus().length, os: `${os.type()} ${os.release()}`,
  loadAverage: os.loadavg().map(x => Math.round(x * 100) / 100), node: process.version, build: 'fast (target/fast, packages/node)',
}));

const timed = async f => { const t = performance.now(); const r = await f(); return [Math.round((performance.now() - t) * 10) / 10, r]; };
const line = (what, extra) => console.log(JSON.stringify({what, nodes, case: kind, load: os.loadavg()[0].toFixed(2), ...extra}));
const summary = answer => ({shown: answer.overview.ids.length, total: answer.overview.cut?.total ?? answer.overview.ids.length,
  collapsed: answer.overview.cut?.collapsed.length ?? 0, version: answer.overview.version, hint: answer.overview.hint});

// One way to lay out: a function opening a fresh overview of the graph (and the follow-ups of that session).
async function fresh() {
  if (kind === 'lens') {
    const source = await engine.openSource(graph, {id: 'first-overview', lenses: {tree: {groups: path}}});
    const view = await source.openView({lens: 'tree'});
    let opened = false;
    return {
      layOut: request => view.overview({...base, ...request}),
      close: async () => { await view.close(); await source.close(); },
      // A lens view continues from its own last overview; its versions come from the view's engine session.
      first: opened,
    };
  }
  const session = createOverviewSession(engine, {resident: true});
  let opened = false;
  return {
    layOut: request => {
      if (!opened) { opened = true; return session.open(graph, {...base, ...request}); }
      return session.layOut({...base, ...request});
    },
    close: () => session.close(),
  };
}

for (let round = 0; round < repeat; round++) {
  if (!skipWhole) {
    const w = await fresh();
    const [ms, answer] = await timed(() => w.layOut({}));
    if (!answer.ok) throw Error(answer.error);
    line('whole', {round, ms, ...summary(answer)});
    if (answer.timings) console.log(JSON.stringify(answer.timings));
    await w.close();
  }
  if (onlyWhole) continue;
  for (const budget of budgets.slice(0, 1)) {
    const f = await fresh();
    const [ms, answer] = await timed(() => f.layOut({nodeBudget: budget}));
    if (!answer.ok) throw Error(answer.error);
    line('first', {round, budget, ms, ...summary(answer)});
    await f.close();
  }
  {
    const l = await fresh();
    const steps = [];
    const t0 = performance.now();
    let last = t0;
    const answer = await overviewProgressively(l.layOut, {}, {budgets, onPicture: (a, info) => {
      const now = performance.now();
      steps.push({step: info.step, final: info.final, stepMs: Math.round((now - last) * 10) / 10, sinceStartMs: Math.round((now - t0) * 10) / 10, ...summary(a)});
      last = now;
    }});
    if (!answer.ok) throw Error(answer.error ?? JSON.stringify(answer));
    line('ladder', {round, budgets, firstMs: steps[0].sinceStartMs, totalMs: steps.at(-1).sinceStartMs, steps});
    await l.close();
  }
}
