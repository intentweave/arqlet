#!/usr/bin/env node
// Store baseline driver (#452 step 3). One process per store and size; lines go to --out as they are measured.
//
//   node --expose-gc benchmarks/eval/oracle-stores/run.mjs --store arqlet --nodes 100000 --out benchmarks/results/oracle-stores-YYYYMMDD.jsonl
//
// Phases: load (cold start, size, memory), cases (latency, warm, median of runs over seed nodes), expand (read-through: store part,
// hand-over, Arqlet layout, kept apart), write (write-through: describe, commit, apply, kept apart; for setup A the in-engine
// write), memory (resident size, Arqlet heap, double holding).
import {join} from 'node:path';
import {loadNativeEngine} from '../../../packages/node/index.js';
import {CASES, Sink, hashRows, machineInfo, makeGraph, rssMB, seedNodes, stats, timed, writeCypher, writePlan} from './lib.mjs';

const argv = process.argv.slice(2);
const opt = (name, fallback) => (argv.includes(name) ? argv[argv.indexOf(name) + 1] : fallback);
const storeName = opt('--store');
const n = Number(opt('--nodes', 100000));
const out = opt('--out', null);
const runs = Number(opt('--runs', 7));
const phases = opt('--phases', 'cases,expand,write,memory').split(',');
const tag = opt('--tag', 'full');
const dataDir = opt('--data', join(import.meta.dirname, '../../../target/oracle-stores-data', `${storeName}-${n}`));
const limit = 400;

const gc = () => globalThis.gc?.();
const mod = await import(`./store-${storeName}.mjs`);
const info = mod.info;
const engine = loadNativeEngine();
const meta = machineInfo();
const baseRss = (gc(), rssMB());
const sink = new Sink(out, {store: info.name, setup: info.setup, nodes: n, run: tag});
sink.put({metric: 'meta', ...meta, version: info.version(), license: info.license, source: info.source, graphSeed: 7, writeSeed: 11, seedNodes: seedNodes(n), runs, limit, baselineRssMB: baseRss, argv});

const fail = (phase, e) => sink.put({metric: 'failure', phase, error: String(e?.message ?? e).slice(0, 400)});
const seeds = seedNodes(n);

let store;
let graph = makeGraph(n);
try {
  store = await mod.open({dataDir, nodes: n});
  const [extra, loadMs] = await timed(() => store.load(graph, {limit}));
  graph = null;
  gc();
  sink.put({metric: 'load', loadMs: Math.round(loadMs), diskBytes: store.diskBytes?.(dataDir) ?? null, rssMB: rssMB(), rssDeltaMB: Math.round((rssMB() - baseRss) * 10) / 10, peakRssMB: Math.round(process.resourceUsage().maxRSS / 1024 * 10) / 10, storeProcessRssMB: store.childRssMB?.() ?? null, ...extra});
} catch (e) {
  fail('load', e);
  process.exit(0);
}

const arqletHeap = async s => Math.round((await s.run({op: 'memory'})).heapBytes / 1048576 * 10) / 10;

async function phaseCases() {
  for (const c of CASES) {
    if (!store.supports(c.id)) { sink.put({metric: 'case', id: c.id, group: c.group, status: 'not run', reason: 'not expressible in this store'}); continue; }
    try {
      const [rows, firstMs] = await timed(() => store.query(c, seeds[0]));
      const times = [];
      const count = firstMs > 30000 ? 3 : runs;
      for (let i = 0; i < count; i++) {
        const seed = c.seeded ? seeds[1 + (i % (seeds.length - 1))] : seeds[0];
        const [, t] = await timed(() => store.query(c, seed));
        times.push(t);
      }
      sink.put({metric: 'case', id: c.id, group: c.group, status: 'ok', firstMs: Math.round(firstMs * 1000) / 1000, ...stats(times), resultHash: hashRows(rows), rowCount: rows.length, rows: rows.length <= 5 ? rows : undefined});
    } catch (e) {
      sink.put({metric: 'case', id: c.id, group: c.group, status: 'failed', reason: String(e?.message ?? e).slice(0, 300)});
    }
  }
}

/** The hand-over: rows of the store to the request an Arqlet session takes (normalized, sorted, stringified). */
function handOver(ctx) {
  const nodes = ctx.nodes.map(({id, kind, label}) => ({id, kind, label})).sort((a, b) => (a.id < b.id ? -1 : 1));
  const edges = ctx.edges.map(({id, kind, source, target}) => ({id, kind, source, target})).sort((a, b) => (a.id < b.id ? -1 : 1));
  return JSON.stringify({op: 'import', graph: {nodes, edges}, limit, scene: true});
}

async function layout(request) {
  const session = await engine.openSession();
  const [text, ms] = await timed(() => session.text(request));
  const a = JSON.parse(text);
  if (!a.ok) throw new Error(a.error);
  return {session, ms, scene: a.scene};
}

async function phaseExpand() {
  for (const k of [1, 2, 3, 4, 5]) {
    try {
      // warm-up
      const w = await store.expand(seeds[7], k);
      (await layout(handOver(w))).session.close();
      const parts = [];
      for (let i = 0; i < 5; i++) {
        const seed = seeds[i];
        const [ctx, storeMs] = await timed(() => store.expand(seed, k));
        const [request, handMs] = await timed(() => handOver(ctx));
        const t = performance.now();
        const l = await layout(request);
        const layoutMs = performance.now() - t;
        await l.session.close();
        const row = {k, seed, ctxNodes: ctx.nodes.length, ctxEdges: ctx.edges.length, storeMs, handOverMs: handMs, layoutMs, totalMs: storeMs + handMs + layoutMs};
        parts.push(row);
        sink.put({metric: 'expand-run', ...row});
      }
      const agg = key => stats(parts.map(p => p[key]));
      sink.put({metric: 'expand', k, runs: parts.length, ctxNodesMedian: stats(parts.map(p => p.ctxNodes)).median, ctxEdgesMedian: stats(parts.map(p => p.ctxEdges)).median, storePart: agg('storeMs'), handOverPart: agg('handOverMs'), layoutPart: agg('layoutMs'), totalPart: agg('totalMs')});
    } catch (e) {
      fail(`expand k=${k}`, e);
    }
  }
}

async function phaseWrite() {
  try {
    const ctx = await store.expand(seeds[0], 2);
    const plan = writePlan(ctx, 40);
    if (info.isArqlet) {
      const rows = [];
      for (const w of plan) {
        const [, t] = await timed(() => store.write(w));
        rows.push({type: w.type, inEngineMs: t});
        sink.put({metric: 'write-run', type: w.type, inEngineMs: t, totalMs: t});
      }
      for (const type of ['addNode', 'addEdge', 'setProp', 'deleteEdge']) {
        const of = rows.filter(r => r.type === type);
        sink.put({metric: 'write', type, runs: of.length, inEngine: stats(of.map(r => r.inEngineMs)), total: stats(of.map(r => r.inEngineMs))});
      }
      return;
    }
    // Setup C: a context session of the 2-hop context; describe (apply: false), commit in the store, apply with the token.
    const l = await layout(handOver(ctx));
    const session = l.session;
    const rows = [];
    for (const w of plan) {
      const row = {type: w.type};
      const [d, describeMs] = await timed(() => session.run({op: 'queryWrite', query: writeCypher(w), apply: false, scene: false}));
      if (!d.ok) { sink.put({metric: 'write-run', type: w.type, error: d.error}); continue; }
      row.describeMs = describeMs;
      const [, commitMs] = await timed(() => store.write(w));
      row.commitMs = commitMs;
      const [a, applyMs] = await timed(() => session.run({op: 'change', patch: d.change.patch, payload: d.change.payload, expectedSequence: d.sequence, scene: true}));
      if (!a.ok) { sink.put({metric: 'write-run', type: w.type, error: `apply: ${a.error}`}); continue; }
      row.applyMs = applyMs;
      row.totalMs = describeMs + commitMs + applyMs;
      rows.push(row);
      sink.put({metric: 'write-run', ...row});
    }
    for (const type of ['addNode', 'addEdge', 'setProp', 'deleteEdge']) {
      const of = rows.filter(r => r.type === type);
      if (!of.length) continue;
      sink.put({metric: 'write', type, runs: of.length, commit: stats(of.map(r => r.commitMs)), describe: stats(of.map(r => r.describeMs)), apply: stats(of.map(r => r.applyMs)), total: stats(of.map(r => r.totalMs))});
    }
    sink.put({metric: 'write-context', ctxNodes: ctx.nodes.length, ctxEdges: ctx.edges.length, heapMB: await arqletHeap(session)});
    await session.close();
  } catch (e) {
    fail('write', e);
  }
}

async function phaseMemory() {
  try {
    gc();
    const row = {metric: 'memory', rssMB: rssMB(), rssDeltaMB: Math.round((rssMB() - baseRss) * 10) / 10, baselineRssMB: baseRss, peakRssMB: Math.round(process.resourceUsage().maxRSS / 1024 * 10) / 10};
    row.storeProcessRssMB = store.childRssMB?.() ?? null;
    if (info.isArqlet) row.arqletHeapMB = Math.round((await store.heapBytes()) / 1048576 * 10) / 10;
    sink.put(row);
  } catch (e) {
    fail('memory', e);
  }
}

for (const p of phases) {
  if (p === 'cases') await phaseCases();
  else if (p === 'expand') await phaseExpand();
  else if (p === 'write') await phaseWrite();
  else if (p === 'memory') await phaseMemory();
}
await store.close();
process.exit(0);
