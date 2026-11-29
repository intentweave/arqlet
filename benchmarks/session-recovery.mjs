#!/usr/bin/env node
// What session recovery costs (#250, ADR 0023 S2), on generated graphs: the checkpoint (lean export of the view with the source's
// digest, the content), a whole export (what a checkpoint costs after the source changed), a recovery from a checkpoint (open,
// load the lean snapshot with the graph as `source`, replay a journal) against a recovery from the import (lay out again), and
// the journal's replay per change. Each engine and size runs in a fresh child process (peak memory is per process).
//
//   cargo build -p arqlet-wasm --target wasm32-unknown-unknown --release --locked
//   cargo build -p arqlet-runtime --bin layout-command --profile fast --locked
//   node benchmarks/session-recovery.mjs [--sizes 1000:1000,3000:3000,100000:1000,1000000:1000] [--engines native,wasm] [--repeat 3] > results.jsonl
//
// A size is `nodes:limit`: the import's view limit. A limit below the node count is a bounded import: the engine keeps only the
// selection as the source graph, so its checkpoint is whole (and small); at or above it the whole graph stays in the engine and
// the checkpoint is lean.
//
// `native` talks to `layout-command --sessions` as the playground's backend does (one JSON message per line); `wasm` is the
// engine of `@arqlet/engine-client` in this process. Times are wall-clock round trips as a host sees them (JSON included).
import {spawn, execFileSync} from 'node:child_process';
import {readFileSync, existsSync} from 'node:fs';
import {createInterface} from 'node:readline';
import {join} from 'node:path';
import {createSession} from '../packages/engine-client/session.js';
import {createEngine} from '../packages/engine-client/wasm-client.js';

const root = join(import.meta.dirname, '..');
const args = process.argv.slice(2);
const option = (name, fallback) => (args.includes(name) ? args[args.indexOf(name) + 1] : fallback);
const repeat = Number(option('--repeat', 3));

// The generator of benchmarks/node-adapter.mjs: `n` nodes in containers of ten, cycles and parallel edges, seeded.
function graph(n, seed = 1) {
  let s = seed;
  const next = () => (s = (s * 1103515245 + 12345) % 2147483648) / 2147483648;
  const groups = Math.ceil(n / 10);
  const nodes = [
    ...Array.from({length: groups}, (_, g) => ({id: `g${g}`, kind: 'group', label: `Group ${g}`})),
    ...Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'service', label: `Node ${i}`, parentId: `g${Math.floor(i / 10)}`})),
  ];
  const edges = Array.from({length: Math.round(n * 1.3)}, (_, i) => ({
    id: `e${i}`, kind: 'calls', source: `n${Math.floor(next() * n)}`, target: `n${Math.floor(next() * n)}`,
  }));
  return {nodes, edges};
}

const median = xs => [...xs].sort((a, b) => a - b)[Math.floor(xs.length / 2)];
const time = async fn => { const t = performance.now(); const value = await fn(); return [performance.now() - t, value]; };
const round = x => Math.round(x * 10) / 10;

// `layout-command --sessions` as an engine with `openSession` (handles by number); `evict` closes them in the process.
function nativeEngine() {
  const binary = process.env.ARQLET_LAYOUT_COMMAND ?? ['fast', 'release'].map(p => join(root, 'target', p, 'layout-command')).find(existsSync);
  if (!binary) throw Error('No layout-command binary: cargo build -p arqlet-runtime --bin layout-command --profile fast');
  const child = spawn(binary, ['--sessions'], {stdio: ['pipe', 'pipe', 'inherit']});
  const lines = createInterface({input: child.stdout});
  const waiting = [];
  lines.on('line', line => waiting.shift()(line));
  const ask = message => new Promise(resolve => { waiting.push(resolve); child.stdin.write(`${JSON.stringify(message)}\n`); });
  const handles = [];
  const run = async () => ({ok: false, error: 'sessions only'});
  run.openSession = async () => {
    const opened = JSON.parse(await ask({session: 'open'}));
    const handle = {
      run: async request => JSON.parse(await ask({session: opened.session, request})),
      close: async () => JSON.parse(await ask({session: opened.session, close: true})),
    };
    handles.push(handle);
    return handle;
  };
  run.evict = async () => { for (const h of handles) await h.close(); };
  run.stop = () => child.kill();
  return run;
}

async function wasmEngine() {
  const wasm = ['packages/engine-client/arqlet.wasm', 'target/wasm32-unknown-unknown/release/arqlet_wasm.wasm'].map(p => join(root, p)).find(existsSync);
  const engine = await createEngine(readFileSync(wasm));
  const handles = [];
  const run = request => engine(request);
  run.openSession = () => { const h = engine.openSession(); handles.push(h); return h; };
  run.evict = () => { for (const h of handles) h.close(); };
  run.stop = () => {};
  return run;
}

async function measure(kind, n, limit) {
  const engine = kind === 'native' ? nativeEngine() : await wasmEngine();
  const g = graph(n);
  const out = {engine: kind, nodes: g.nodes.length, edges: g.edges.length, limit, repeat};
  const session = createSession(engine, {resident: true, recovery: {checkpoint: 'manual'}});
  [out.importMs] = await time(() => session.import(g, {limit}));
  // A typical change, for scale.
  const toggles = [];
  for (let i = 0; i < repeat; i++) toggles.push((await time(() => session.toggle(`g${i}`)))[0]);
  out.toggleMs = round(median(toggles));
  // Raw requests on the session the engine keeps, for sizes.
  const raw = await engine.openSession();
  await raw.run({op: 'import', graph: g, limit, scene: false});
  const sizes = {};
  const [leanMs, lean] = await time(() => raw.run({op: 'export', omitSource: true}));
  sizes.leanExportBytes = JSON.stringify(lean.snapshot).length;
  out.leanExportMs = round(leanMs);
  out.lean = lean.lean;
  const [wholeMs, whole] = await time(() => raw.run({op: 'export', omitSource: true, haveDigest: ''}));
  sizes.wholeExportBytes = JSON.stringify(whole.snapshot).length;
  out.wholeExportMs = round(wholeMs);
  sizes.graphJsonBytes = JSON.stringify(g).length;
  out.sizes = sizes;
  // The checkpoint as the session takes it (export + content), lean then whole after a source change.
  const lean1 = [];
  for (let i = 0; i < repeat; i++) lean1.push((await time(() => session.checkpoint()))[1].ms);
  out.checkpointLeanMs = round(median(lean1));
  out.checkpointLean = session.recovery.lastCheckpoint?.lean;
  await session.patch({changeNodes: [{id: 'n1', label: 'Renamed'}]});
  const [wholeCheckpointMs, whole1] = await time(() => session.checkpoint());
  out.checkpointAfterSourceChangeMs = round(wholeCheckpointMs);
  out.checkpointAfterSourceChangeLean = whole1.lean;
  await session.checkpoint();
  // Recovery from a checkpoint with nothing to replay: the load alone (open, load the snapshot, give the graph back).
  await session.checkpoint();
  await engine.evict();
  const [loadMs, loaded] = await time(() => session.ping());
  out.recoverLoadOnlyMs = round(loadMs);
  out.recoverLoadOnly = {ok: loaded.ok, recovered: loaded.recovered, ...session.recovery.last};
  // Recovery from the checkpoint with a journal of three changes, against recovery from the import (no checkpoint).
  for (const j of ['g3', 'g4', 'g5']) await session.toggle(j);
  const before = JSON.stringify(await session.exportSnapshot());
  await engine.evict();
  const [recoverMs, pinged] = await time(() => session.ping());
  out.recoverFromCheckpointMs = round(recoverMs);
  out.recoverFromCheckpoint = {ok: pinged.ok, recovered: pinged.recovered, ...session.recovery.last};
  out.recoveredEqual = JSON.stringify(await session.exportSnapshot()) === before;
  const fresh = createSession(engine, {resident: true, recovery: {checkpoint: 'manual'}});
  await fresh.import(g, {limit});
  for (const j of ['g3', 'g4', 'g5']) await fresh.toggle(j);
  await engine.evict();
  const [reimportMs, p2] = await time(() => fresh.ping());
  out.recoverFromImportMs = round(reimportMs);
  out.recoverFromImport = {ok: p2.ok, ...fresh.recovery.last};
  out.peakRssMb = Math.round(process.resourceUsage().maxRSS / 1024);
  engine.stop();
  return out;
}

if (args.includes('--child')) {
  console.log(JSON.stringify(await measure(option('--engine'), Number(option('--size')), Number(option('--limit')))));
  process.exit(0);
}
const sizes = option('--sizes', '1000:1000,3000:3000,100000:1000').split(',').map(x => x.split(':').map(Number));
for (const kind of option('--engines', 'native,wasm').split(',')) {
  for (const [n, limit] of sizes) {
    try {
      const text = execFileSync(process.execPath, ['--max-old-space-size=8192', ...process.execArgv, import.meta.filename, '--child', '--engine', kind, '--size', String(n),
        '--repeat', String(repeat), '--limit', String(limit)], {encoding: 'utf8', timeout: 1_800_000, maxBuffer: 1 << 26});
      process.stdout.write(text);
    } catch (error) {
      console.log(JSON.stringify({engine: kind, nodes: n, limit, error: String(error.message).split('\n')[0]}));
    }
  }
}
