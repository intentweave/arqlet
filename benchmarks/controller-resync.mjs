#!/usr/bin/env node
// Provisional (#403): what `cache.view(...).refresh()` costs when the source moved on, and which part of it is the hand-over of the
// whole snapshot to the controller (`exportSnapshot()` then `controller.adopt()`, which loads it back into the engine and settles),
// against the lighter hand-over from the session's change log (`cache.view(id, {resync: 'log'})`).
//
//   node packages/node/build.mjs --profile release
//   node benchmarks/controller-resync.mjs --nodes 10000,100000 [--reps 3] [--writes 5] [--limit 1000] [--out FILE.jsonl]
//
// Setup: a generated hierarchical graph (a quaternary containment tree, 2.2 random edges per node, fixed seed), a source cache on the
// native engine (resident sessions, on-demand layout), and two `cache.view` handles on the one entry: `snapshot` (the whole snapshot
// is handed over, the behaviour before #403) and `log` (the controller draws again from the session). Each repetition makes
// `--writes` writes at the host (new leaves with an edge each, one new revision); the source's revision is taken into the session
// (`diff`) and the layout the diff leaves pending is made (`layout`), both on their own, so that each handle then times its own
// hand-over alone, `refresh()` from the call to the controller's published scene. The `log` handle goes first (see the comment at `order`). The
// session's calls are timed by name inside the refresh (`exportSnapshot`, `load`, `scene`, the log's `content` and `changesSince`);
// `snapshotBytes` is the length of the exported snapshot as JSON text. `--limit` is the view's node budget (the cache's import limit).
// Synthetic data only.
import {execFileSync} from 'node:child_process';
import {writeFileSync} from 'node:fs';
import os from 'node:os';
import {loadNativeEngine} from '../packages/node/index.js';
import {createSourceCache} from '../packages/engine-client/source-cache.js';
import {createSession} from '../packages/engine-client/session.js';

const args = process.argv.slice(2);
const option = (name, fallback) => (args.includes(name) ? args[args.indexOf(name) + 1] : fallback);
const sizes = option('--nodes', '10000,100000').split(',').map(Number);
const reps = Number(option('--reps', 3));
const writes = Number(option('--writes', 5));
const out = option('--out', null);
const limit = Number(option('--limit', 1000));
const git = what => { try { return execFileSync('git', what, {encoding: 'utf8'}).trim(); } catch { return ''; } };
const ms = t => Math.round(t * 10) / 10;

function generate(n) {
  let s = 7;
  const next = () => (s = (s * 1103515245 + 12345) % 2147483648) / 2147483648;
  const containers = Math.floor(n / 20);
  const nodes = [];
  for (let i = 0; i < n; i++) nodes.push({id: `n${i}`, kind: i < containers ? 'folder' : 'leaf', label: `Node ${i}`, ...(i > 0 ? {parentId: `n${Math.floor((i - 1) / 4)}`} : {})});
  const leaves = n - containers;
  const edges = Array.from({length: Math.round(n * 2.2)}, (_, i) => ({
    id: `e${i}`, kind: 'calls', source: `n${containers + Math.floor(next() * leaves)}`, target: `n${containers + Math.floor(next() * leaves)}`}));
  return {nodes, edges};
}

const engine = loadNativeEngine();
const lines = [];
const emit = row => { lines.push(row); console.log(JSON.stringify(row)); };
emit({header: true, issue: 403, sizes, reps, writes, limit, revision: git(['rev-parse', '--short', 'HEAD']),
  dirty: git(['status', '--porcelain', '--untracked-files=no']) !== '', node: process.version, cpus: os.cpus().length, cpu: os.cpus()[0]?.model,
  loadavg: os.loadavg().map(x => Math.round(x * 100) / 100), engine: engine.kind});

for (const n of sizes) {
  const base = generate(n);
  const added = {nodes: [], edges: []};
  const state = {revision: 1};
  const times = new Map();
  const timed = async (name, f) => { const t = performance.now(); try { return await f(); } finally { times.set(name, (times.get(name) ?? 0) + performance.now() - t); } };
  const source = {
    latestRevision: async () => state.revision,
    loadRevision: async () => ({revision: state.revision, graph: {nodes: base.nodes.concat(added.nodes), edges: base.edges.concat(added.edges)}}),
  };
  const wrapped = (eng, opts) => {
    const session = createSession(eng, opts);
    return new Proxy(session, {get(target, name) {
      const member = target[name];
      return ['exportSnapshot', 'load', 'scene', 'content', 'changesSince'].includes(name) ? (...a) => timed(name, () => member.apply(target, a)) : member;
    }});
  };
  const cache = createSourceCache({source, engine, createSession: wrapped, importLimit: limit});
  let t = performance.now();
  const handles = {snapshot: await cache.view('d', {resync: 'snapshot'}), log: await cache.view('d', {resync: 'log'})};
  const openMs = performance.now() - t;
  const openParts = {contentMs: ms(times.get('content') ?? 0)};
  t = performance.now();
  const first = await handles.snapshot.session.exportSnapshot();
  const firstExportMs = performance.now() - t;
  for (const handle of Object.values(handles)) await handle.controller.adopt(first, {forget: true});
  const snapshotBytes = Buffer.byteLength(JSON.stringify(first));
  emit({event: 'open', nodes: n, edges: base.edges.length, openMs: ms(openMs), ...openParts, firstExportMs: ms(firstExportMs), snapshotBytes, snapshotNodes: first.graph?.nodes?.length});
  let counter = 0;
  for (let rep = 0; rep < reps; rep++) {
    for (let w = 0; w < writes; w++) {
      const id = `w${++counter}`;
      added.nodes.push({id, kind: 'leaf', label: `Written ${id}`, parentId: `n${Math.floor(n / 40) + (counter % 50)}`});
      added.edges.push({id: `we${counter}`, kind: 'calls', source: id, target: `n${n - 1 - (counter % 997)}`});
    }
    state.revision += 1;
    t = performance.now();
    await cache.use('d', () => 0);                       // the source's revision into the session: the diff
    const diffMs = performance.now() - t;
    t = performance.now();
    await cache.use('d', session => session.scene());    // the layout the diff left pending
    const layoutMs = performance.now() - t;
    // `log` first: handing the whole snapshot over loads it into the shared session, which clears the session's change log at that
    // point, and a handle behind that point then falls back to the snapshot too (correct, but not what is measured here).
    const order = ['log', 'snapshot'];
    for (const mode of order) {
      times.clear();
      t = performance.now();
      const info = await handles[mode].refresh();
      const total = performance.now() - t;
      const part = name => ms(times.get(name) ?? 0);
      const named = ['exportSnapshot', 'load', 'scene', 'content', 'changesSince'].reduce((a, k) => a + (times.get(k) ?? 0), 0);
      emit({event: 'refresh', nodes: n, rep, mode, took: info.resync, how: info.how, diffMs: ms(diffMs), layoutMs: ms(layoutMs), handOverMs: ms(total),
        exportMs: part('exportSnapshot'), loadMs: part('load'), logMs: ms((times.get('content') ?? 0) + (times.get('changesSince') ?? 0)),
        sceneMs: part('scene'), restMs: ms(total - named), sceneNodes: handles[mode].controller.getState().scene?.nodes?.length,
        revision: handles[mode].controller.getState().snapshot?.revision});
    }
  }
  for (const handle of Object.values(handles)) await handle.release();
  await cache.close();
}
if (out) writeFileSync(out, lines.map(l => JSON.stringify(l)).join('\n') + '\n');
