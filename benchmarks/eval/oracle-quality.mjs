#!/usr/bin/env node
// Comparison oracle, step 2 (issue #452): layout time, peak memory and quality by view size.
//
// Views: bounded views Arqlet selects (`import` with a node limit) from the synthetic graph (the generator of
// `crates/runtime/examples/oracle_chain.rs`, 24 000 source nodes, seeded) at several limits, plus the public benchmark datasets at
// the 150-node limit of the earlier grid. Every engine gets the same view graph (leaves 180 x 54, one direction, containers sized by
// the engine) and runs in its own process, REPS times, under a timeout; peak resident memory comes from `/usr/bin/time -l`. All
// outputs are scored by the one metric implementation of `lib.mjs` (the `metrics` operation), none skipped.
//
// Usage: node oracle-quality.mjs --out FILE.jsonl [--reps 3] [--timeout 120] [--limits 150,500,...] [--engines arqlet,elk-rs,elkjs]
//          [--source-n 24000] [--datasets] [--no-synthetic] [--only-datasets NAME,...]
import {spawnSync, execFileSync} from 'node:child_process';
import {appendFileSync, mkdtempSync, readFileSync, writeFileSync, readdirSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {LAYOUT_COMMAND, ROOT, normalizeArqlet, metrics} from './lib.mjs';
import {median, load1, waitForLoad, machine, r2} from './oracle-lib.mjs';

const args = process.argv.slice(2);
const opt = (name, fallback) => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : fallback; };
const OUT = opt('--out', null);
const REPS = Number(opt('--reps', 3));
const TIMEOUT_S = Number(opt('--timeout', 120));
const LIMITS = opt('--limits', '150,500,1500,3000,6000,10000').split(',').map(Number).filter(Boolean);
const ENGINES = opt('--engines', 'arqlet,elk-rs,elkjs').split(',');
const SOURCE_N = Number(opt('--source-n', 24000));
const DATASETS = args.includes('--datasets');
const ONLY = opt('--only-datasets', null)?.split(',');
const CHAIN = process.env.ORACLE_CHAIN ?? `${ROOT}target/release/examples/oracle_chain`;
const TIME = '/usr/bin/time';
const tmp = mkdtempSync(join(tmpdir(), 'oracle-quality-'));
const emit = row => { const line = JSON.stringify(row); if (OUT) appendFileSync(OUT, line + '\n'); console.error(line.slice(0, 260)); };

// `/usr/bin/time -l` prints "<bytes> maximum resident set size" on macOS.
const rssOf = file => { try { const m = readFileSync(file, 'utf8').match(/(\d+)\s+maximum resident set size/); return m ? Number(m[1]) : null; } catch { return null; } };
const killStragglers = tag => { try { execFileSync('pkill', ['-9', '-f', tag]); } catch {} };

// One timed run: returns {status: 'ok'|'timeout'|'error', wallMs, rssBytes, stdout, error}.
function timed(cmd, cmdArgs, {input, tag}) {
  const tf = join(tmp, `time-${tag}.txt`);
  const started = performance.now();
  const r = spawnSync(TIME, ['-l', '-o', tf, cmd, ...cmdArgs], {input, encoding: 'utf8', timeout: TIMEOUT_S * 1000, killSignal: 'SIGKILL', maxBuffer: 2 ** 30});
  const wallMs = performance.now() - started;
  const rssBytes = rssOf(tf);
  if (r.error?.code === 'ETIMEDOUT' || r.signal === 'SIGKILL') { killStragglers(tag); return {status: 'timeout', wallMs, rssBytes}; }
  if (r.status !== 0) return {status: 'error', wallMs, rssBytes, error: String(r.stderr ?? r.error).slice(0, 300)};
  return {status: 'ok', wallMs, rssBytes, stdout: r.stdout};
}

function runArqlet(view, tag) {
  const request = JSON.stringify({op: 'import', graph: view.graph, limit: view.limit});
  const t = timed(LAYOUT_COMMAND, [], {input: request, tag});
  if (t.status !== 'ok') return t;
  const response = JSON.parse(t.stdout);
  if (!response.ok) return {...t, status: 'error', error: response.error};
  if (response.snapshot.graph.nodes.length !== view.nodes) return {...t, status: 'error', error: `re-import of the view changed it: ${response.snapshot.graph.nodes.length} nodes instead of ${view.nodes}`};
  return {...t, ms: t.wallMs, out: normalizeArqlet(response.snapshot), layoutMs: null};
}
function runElk(engine, view, tag) {
  const viewFile = join(tmp, 'view.json'), outFile = join(tmp, `out-${tag}.json`);
  const t = timed('node', [`--max-old-space-size=8192`, join(ROOT, 'benchmarks/eval/oracle-engine-run.mjs'), engine, viewFile, outFile, tag], {tag});
  if (t.status !== 'ok') return t;
  const o = JSON.parse(readFileSync(outFile, 'utf8'));
  rmSync(outFile, {force: true});
  return {...t, ms: o.ms, layoutMs: o.ms, out: {nodes: o.nodes, edges: o.edges}};
}

function viewOf(graph, limit) {
  const r = spawnSync(LAYOUT_COMMAND, [], {input: JSON.stringify({op: 'import', graph, limit}), encoding: 'utf8', maxBuffer: 2 ** 30});
  const response = JSON.parse(r.stdout);
  if (!response.ok) throw new Error(response.error);
  const g = response.snapshot.graph;
  return {graph: g, limit, nodes: g.nodes.length, edges: g.edges.filter(e => e.target !== null).length};
}

async function series(name, view) {
  const elkView = {nodes: view.graph.nodes.map(n => ({id: n.id, parentId: n.parentId ?? null})), edges: view.graph.edges.map(e => ({id: e.id, source: e.source, target: e.target})), defaultDirection: view.graph.defaultDirection ?? 'lr'};
  writeFileSync(join(tmp, 'view.json'), JSON.stringify(elkView));
  for (const engine of ENGINES) {
    const runs = [];
    let first = null, failure = null;
    const loadA = load1();
    for (let r = 0; r < REPS; r++) {
      const tag = `oq${process.pid}x${name.replace(/\W/g, '')}${engine.replace(/\W/g, '')}x${r}`;
      const res = engine === 'arqlet' ? runArqlet(view, tag) : runElk(engine, view, tag);
      if (res.status !== 'ok') { failure = {status: res.status, error: res.error, wallMs: r2(res.wallMs), rssBytes: res.rssBytes}; break; }
      runs.push({ms: res.ms, wallMs: res.wallMs, rssBytes: res.rssBytes});
      first ??= res.out;
      if (res.wallMs > 30000) break;     // slow runs are measured fewer times (recorded as runs)
    }
    const row = {view: name, nodes: view.nodes, edges: view.edges, engine, timeoutS: TIMEOUT_S, load1Start: loadA, load1End: load1(), loadAbove4: Math.max(loadA, load1()) > 4};
    if (failure) {
      // A first-run failure is a result: timeout or error, with what was measured until then.
      emit({...row, ...failure, runs: runs.length, note: 'failed or timed out; reported, not hidden'});
      continue;
    }
    const m = metrics(first);
    emit({...row, status: 'ok', runs: runs.length, msMedian: r2(median(runs.map(r => r.ms))), msMin: r2(Math.min(...runs.map(r => r.ms))), msMax: r2(Math.max(...runs.map(r => r.ms))),
      wallMsMedian: r2(median(runs.map(r => r.wallMs))), peakRssMB: r2(Math.max(...runs.map(r => r.rssBytes ?? 0)) / 2 ** 20), timeBasis: engine === 'arqlet' ? 'wall of the process incl. JSON in and out' : 'in-process layout() call, after a warm-up on a small graph', drawnEdges: first.edges.length, metrics: m});
  }
}

const wait = await waitForLoad(4, Number(opt('--wait-min', 30)));
const start = wait.load;
emit({summary: 'start', load1: start, loadWaitTimedOut: wait.timedOut, machine: machine(), reps: REPS, timeoutS: TIMEOUT_S, limits: LIMITS, engines: ENGINES, sourceN: SOURCE_N,
  pins: {elkjs: '0.12.0', 'elk-rs': '@openedges/elk-layout 0.12.1'},
  dot: (() => { const d = spawnSync('dot', ['-V'], {encoding: 'utf8'}); return d.error ? 'not installed' : (d.stderr || d.stdout).trim(); })()});

if (!args.includes('--no-synthetic')) {
  const source = JSON.parse(execFileSync(CHAIN, ['graph', String(SOURCE_N)], {encoding: 'utf8', maxBuffer: 2 ** 30}));
  for (const limit of LIMITS) {
    const view = viewOf(source, limit);
    await series(`synthetic-${SOURCE_N / 1000}k limit ${limit}`, view);
  }
}
if (DATASETS) {
  const files = readdirSync(`${ROOT}benchmarks/datasets`).filter(f => f.endsWith('.json') && !/^synthetic-|intentweave|-(10000|50000|100000)\.json/.test(f)).map(f => f.slice(0, -5)).filter(n => !ONLY || ONLY.includes(n));
  for (const name of files) {
    const graph = JSON.parse(readFileSync(`${ROOT}benchmarks/datasets/${name}.json`, 'utf8'));
    await series(`${name} limit 150`, viewOf(graph, 150));
  }
}
emit({summary: 'end', load1: load1()});
rmSync(tmp, {recursive: true, force: true});
