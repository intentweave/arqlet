#!/usr/bin/env node
// Comparison oracle, step 1 (issue #452): stability under scripted, seeded toggle/reveal chains and patch chains.
//
// For one graph (the synthetic graph of ADR 0037, N source nodes), one chain kind and one seed, every Arqlet mode replays the same
// chain through `crates/runtime/examples/oracle_chain.rs` (in process, so times are the engine's, as in ADR 0037); the views of the
// control mode (full layout, the reference of what is on screen after each step) are then laid out by ELK (elk-rs), fresh at every
// step and in interactive mode (the drawing of the step before as input; elk-rs and elkjs), and by Graphviz dot when it is installed. Every
// consecutive pair of drawings is scored by one implementation (`oracle-lib.mjs`). Numbers, not a gate.
//
// Usage: node oracle-stability.mjs --kind toggle|patch --n 12000 [--state collapsed|open1] [--steps 50] [--seed 1]
//          [--reps 3] [--ext-reps 3] [--ext-budget 900] [--modes auto,widen,control] --out FILE.jsonl
// Requires: cargo build --release -p arqlet-runtime --example oracle_chain
import {spawn, spawnSync} from 'node:child_process';
import {mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createInterface} from 'node:readline';
import {appendFileSync, writeFileSync} from 'node:fs';
import {relative} from 'node:path';
import {createHash} from 'node:crypto';
import ElkRs from '@openedges/elk-layout';
import {ROOT} from './lib.mjs';
import {elkLayout} from './elk-adapter.mjs';
import {stability, fromChain, fromElk, median, load1, waitForLoad, machine, r2, r4} from './oracle-lib.mjs';

const args = process.argv.slice(2);
const opt = (name, fallback) => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : fallback; };
const KIND = opt('--kind', 'toggle');
const N = Number(opt('--n', 3000));
const STATE = opt('--state', 'collapsed');
const STEPS = Number(opt('--steps', 50));
const SEED = Number(opt('--seed', 1));
const REPS = Number(opt('--reps', 3));
const EXT_REPS = Number(opt('--ext-reps', 3));
const ELKJS_TIMEOUT_S = Number(opt('--elkjs-timeout', 120));
const EXT_BUDGET_S = Number(opt('--ext-budget', 900));
const MODES = opt('--modes', KIND === 'toggle' ? 'auto,widen,control' : 'localPatch,control').split(',');
const OUT = opt('--out', null);
const SKIP_EXT = args.includes('--skip-ext');
const BIN = process.env.ORACLE_CHAIN ?? `${ROOT}target/release/examples/oracle_chain`;
const label = `${KIND} n=${N}${KIND === 'toggle' ? ' ' + STATE : ''} seed=${SEED}`;

const emit = row => { const line = JSON.stringify({kind: KIND, n: N, state: KIND === 'toggle' ? STATE : 'plain', seed: SEED, ...row}); if (OUT) appendFileSync(OUT, line + '\n'); };

// One replay of a chain in one mode: returns {lines: [{ms, outcome, op, arg, hash, drawing}], importMs}. `keepView` keeps the
// view graph of every step (the control mode); `sink` gets each step's drawing as it arrives (memory stays one step wide).
function replay(mode, withView, sink) {
  const a = KIND === 'toggle' ? ['toggle', N, STATE, STEPS, SEED, mode] : ['patch', N, STEPS, SEED, mode];
  if (withView) a.push('view');
  return new Promise((resolve, reject) => {
    const child = spawn(BIN, a, {stdio: ['ignore', 'pipe', 'inherit']});
    const rl = createInterface({input: child.stdout, crlfDelay: Infinity});
    const steps = [];
    let importMs = null;
    rl.on('line', l => {
      const j = JSON.parse(l);
      const step = j.summary === 'import' ? 0 : j.step;
      if (step === 0) importMs = j.importMs;
      const rec = {step, ms: step === 0 ? j.importMs : j.ms, outcome: j.outcome ?? 'import', op: j.op ?? 'import', arg: j.arg ?? '', hash: j.view.graphHash,
        boxes: j.view.boxes, routes: j.view.routes,
        // Geometry of the whole drawing (boxes and routes) of this step, to compare repetitions of one chain.
        geom: createHash('md5').update(JSON.stringify([j.view.nodes, j.view.edges])).digest('hex')};
      sink?.(rec, j.view);
      steps.push(rec);
    });
    child.on('error', reject);
    child.on('close', code => code === 0 ? resolve({steps, importMs}) : reject(new Error(`${BIN} ${a.join(' ')} exited ${code}`)));
  });
}

const rows = [];
function score(engine, mode, step, rec, prevD, d, extra = {}) {
  const s = prevD ? stability(prevD, d, d.flow ?? prevD.flow ?? 'x') : {};
  const row = {engine, mode, step, op: rec.op, arg: String(rec.arg).slice(0, 120), ms: r2(rec.ms), outcome: rec.outcome, boxes: rec.boxes, routes: rec.routes, ...Object.fromEntries(Object.entries(s).map(([k, v]) => [k, typeof v === 'number' && !Number.isInteger(v) ? r4(v) : v])), ...extra};
  emit(row);
  return row;
}

const wait = await waitForLoad(4, Number(opt('--wait-min', 30)));
const loadStart = wait.load;
console.error(`${label}: start, load ${loadStart}`);
emit({summary: 'series-start', load1: loadStart, loadWaitTimedOut: wait.timedOut, machine: machine(), modes: MODES, steps: STEPS, reps: REPS, extReps: EXT_REPS, extBudgetS: EXT_BUDGET_S, bin: relative(ROOT, BIN)});

// 1. Control first, with the views.
const views = [];            // the view graph of every step (nodes id, parent; edges id, source, target)
const ctrlEnds = [];
let ctrlHashes = null, ctrlGeom = null, ctrlOutcomes = null;
let direction = 'lr';
{
  let prev = null;
  const reps = [];
  for (let r = 0; r < REPS; r++) {
    const loadA = load1();
    const res = await replay('control', true, r === 0 ? (rec, view) => {
      const d = fromChain(view);
      direction = view.direction ?? direction;
      views[rec.step] = {nodes: view.nodes.map(n => ({id: n[0], parentId: n[5]})), edges: view.edges.map(e => ({id: e[0], source: e[2], target: e[3]})), defaultDirection: view.direction ?? 'lr'};
      ctrlEnds[rec.step] = d.ends;
      rec.drawing = d;
      score('arqlet', 'control', rec.step, rec, prev, d, {drawingHash: createHash('md5').update(JSON.stringify(view.nodes)).digest('hex').slice(0, 12)});
      prev = d;
      delete rec.drawing;
    } : null);
    reps.push({loadA, loadB: load1(), ms: res.steps.map(s => s.ms)});
    if (r === 0) { ctrlHashes = res.steps.map(s => s.hash); ctrlGeom = res.steps.map(s => s.geom); ctrlOutcomes = res.steps.map(s => s.outcome); }
    else {
      // Every repetition must give the same graph, the same geometry and the same outcomes as repetition 0.
      res.steps.forEach((s, i) => { if (s.hash !== ctrlHashes[i] || s.geom !== ctrlGeom[i] || s.outcome !== ctrlOutcomes[i]) throw new Error(`control: repetition ${r} differs from repetition 0 at step ${i}`); });
    }
  }
  emit({summary: 'times', repetitionsIdentical: REPS > 1 ? `repetitions 1..${REPS - 1} equal repetition 0 in graph hash, geometry hash and outcome at every step` : 'single repetition', engine: 'arqlet', mode: 'control', loads: reps.map(r => [r.loadA, r.loadB]), medianMsByStep: reps[0].ms.map((_, i) => r2(median(reps.map(r => r.ms[i])))), repsMs: reps.map(r => reps.length ? r.ms.map(r2) : [])});
}

// 2. The other Arqlet modes.
for (const mode of MODES.filter(m => m !== 'control')) {
  let prev = null;
  const reps = [];
  let geom0 = null, outcomes0 = null;
  for (let r = 0; r < REPS; r++) {
    const loadA = load1();
    const res = await replay(mode, false, r === 0 ? (rec, view) => {
      const d = fromChain(view);
      d.ends = ctrlEnds[rec.step];
      if (rec.hash !== ctrlHashes[rec.step]) throw new Error(`${mode}: step ${rec.step} sees another graph than the control`);
      score('arqlet', mode, rec.step, rec, prev, d);
      prev = d;
    } : null);
    if (r === 0) { geom0 = res.steps.map(s => s.geom); outcomes0 = res.steps.map(s => s.outcome); }
    else res.steps.forEach((s, i) => { if (s.hash !== ctrlHashes[i] || s.geom !== geom0[i] || s.outcome !== outcomes0[i]) throw new Error(`${mode}: repetition ${r} differs from repetition 0 (graph, geometry or outcome) at step ${i}`); });
    reps.push({loadA, loadB: load1(), ms: res.steps.map(s => s.ms), outcomes: res.steps.map(s => s.outcome)});
  }
  emit({summary: 'times', repetitionsIdentical: REPS > 1 ? `repetitions 1..${REPS - 1} equal repetition 0 in graph hash, geometry hash and outcome at every step` : 'single repetition', engine: 'arqlet', mode, loads: reps.map(r => [r.loadA, r.loadB]), medianMsByStep: reps[0].ms.map((_, i) => r2(median(reps.map(r => r.ms[i])))), outcomeByStep: reps[0].outcomes});
}

// 3. External engines on the views of the control.
async function external(engineName, run, interactive) {
  const t0 = performance.now();
  let prevD = null;
  const times = [];
  for (let step = 0; step < views.length; step++) {
    if ((performance.now() - t0) / 1000 > EXT_BUDGET_S) { emit({summary: 'ext-stopped', engine: engineName, mode: interactive ? 'interactive' : 'fresh', afterStep: step - 1, reason: `budget ${EXT_BUDGET_S} s`}); break; }
    const view = views[step];
    let positions = null;
    if (interactive && prevD) {
      // Positions relative to the parent for the nodes of the drawing before; a new node starts at the first earlier neighbour.
      const rel = new Map();
      for (const [id, n] of prevD.nodes) { const p = n.parent && prevD.nodes.get(n.parent); rel.set(id, {x: n.x - (p?.x ?? 0), y: n.y - (p?.y ?? 0)}); }
      positions = new Map();
      const known = id => rel.get(id);
      const nb = new Map();
      for (const e of view.edges) { if (e.target === null) continue; (nb.get(e.source) ?? nb.set(e.source, []).get(e.source)).push(e.target); (nb.get(e.target) ?? nb.set(e.target, []).get(e.target)).push(e.source); }
      for (const n of view.nodes) {
        const k = known(n.id);
        if (k) { positions.set(n.id, k); continue; }
        const near = (nb.get(n.id) ?? []).find(known);
        positions.set(n.id, near ? known(near) : {x: 0, y: 0});
      }
    }
    const ts = [];
    let out = null;
    let failure = null;
    for (let r = 0; r < EXT_REPS; r++) {
      try { out = await run(view, positions); ts.push(out.ms); } catch (e) { failure = String(e.message ?? e).slice(0, 200); break; }
      if (ts[0] > 20000) break;   // a slow step is measured once
    }
    if (failure) { emit({summary: 'ext-failed', engine: engineName, mode: interactive ? 'interactive' : 'fresh', step, reason: failure}); break; }
    const d = fromElk(out, view);
    d.flow = view.defaultDirection === 'tb' ? 'y' : 'x';
    times.push(median(ts));
    const arq = {op: step === 0 ? 'import' : 'step', arg: '', ms: median(ts), outcome: 'full', boxes: d.nodes.size, routes: d.edges.size};
    score(engineName, interactive ? 'interactive' : 'fresh', step, arq, prevD, d, {runs: ts.length, load: load1()});
    prevD = d;
  }
}

if (!SKIP_EXT) {
  const elkRs = new ElkRs();
  const run = (view, positions) => elkLayout(view, elkRs, {interactive: positions});
  await external('elk-rs', run, false);
  await external('elk-rs', run, true);
  // elkjs (the reference ELK) in interactive mode too: elk-rs and elkjs agree on fresh layouts but not on interactive ones in nested views
  // (benchmarks/results/oracle-elk-identity-20261208.jsonl).
  // elkjs runs in a child process per layout under a timeout: its interactive mode can run for minutes on a step (one step of the 3k open1 chain did not return).
  const tmp = mkdtempSync(join(tmpdir(), 'oracle-elkjs-'));
  const runJs = async (view, positions) => {
    writeFileSync(join(tmp, 'view.json'), JSON.stringify(view));
    // Step 0 has no earlier drawing: a fresh layout.
    if (positions) writeFileSync(join(tmp, 'pos.json'), JSON.stringify(Object.fromEntries(positions)));
    const r = spawnSync('node', ['--max-old-space-size=8192', join(ROOT, 'benchmarks/eval/oracle-engine-run.mjs'), 'elkjs', join(tmp, 'view.json'), join(tmp, 'out.json'), ...(positions ? [join(tmp, 'pos.json')] : [])], {timeout: ELKJS_TIMEOUT_S * 1000, killSignal: 'SIGKILL', encoding: 'utf8'});
    if (r.error?.code === 'ETIMEDOUT' || r.signal === 'SIGKILL') throw new Error(`timeout after ${ELKJS_TIMEOUT_S} s`);
    if (r.status !== 0) throw new Error(String(r.stderr).slice(0, 200));
    return JSON.parse(readFileSync(join(tmp, 'out.json'), 'utf8'));
  };
  await external('elkjs', runJs, true);
  rmSync(tmp, {recursive: true, force: true});
  const dot = spawnSync('dot', ['-V'], {encoding: 'utf8'});
  emit({summary: 'dot', run: false, reason: dot.error ? 'dot is not installed on this machine (no system package installed)' : (dot.stderr || dot.stdout).trim()});
}
const loadEnd = load1();
emit({summary: 'series-end', load1: loadEnd});
console.error(`${label}: done, load ${loadStart} -> ${loadEnd}`);
