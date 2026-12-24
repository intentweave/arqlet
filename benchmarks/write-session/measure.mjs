// Cost per change group of a write session (#252) against a full layout of the same version.
//
//   node benchmarks/write-session/measure.mjs [NODES ...]     (default 2000 8000; prints markdown)
//
// Needs the release builds: `node packages/node/build.mjs` and `packages/engine-client/arqlet.wasm`
// (`cargo build -p arqlet-wasm --target wasm32-unknown-unknown --release`, copied there).
// "Full layout" is `open` of the writer on the version's graph: import, setup and record of every view.
// Instructions (macOS, `/usr/bin/time -l`, native module): one process per figure; the engine-free part of the process is
// subtracted. Bytes (WASM engine): the peak heap of the module during the call above the live heap before it.
import {spawnSync} from 'node:child_process';
import {execFileSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import os from 'node:os';
import {createWriteSession} from '../../packages/engine-client/write-session.js';

const GROUPS = 5;
const views = [{name: 'all'}, {name: 'closed', setup: [{op: 'toggle', nodeId: 'm1'}]}];

// Modules of 20 symbols in packages of 10 modules; most edges stay in their module.
function graph(size) {
  let s = 7;
  const next = () => (s = (s * 1103515245 + 12345) % 2147483648) / 2147483648;
  const modules = Math.floor(size / 21);
  const nodes = [], edges = [];
  for (let p = 0; p * 10 < modules; p++) nodes.push({id: `p${p}`, kind: 'package', label: `package ${p}`});
  for (let m = 0; m < modules; m++) {
    nodes.push({id: `m${m}`, kind: 'module', label: `module ${m}`, parentId: `p${Math.floor(m / 10)}`});
    for (let k = 0; k < 20; k++) nodes.push({id: `s${m}_${k}`, kind: 'symbol', label: `symbol ${k}`, parentId: `m${m}`});
  }
  for (let m = 0; m < modules; m++) {
    for (let k = 0; k < 24; k++) {
      const far = k >= 22;
      edges.push({id: `e${m}_${k}`, kind: 'calls', source: `s${m}_${Math.floor(next() * 20)}`,
        target: `s${far ? Math.floor(next() * modules) : m}_${Math.floor(next() * 20)}`});
    }
  }
  return {nodes, edges};
}

// Group `i`: two symbols with edges (a cycle and a parallel edge), one relabelled, one symbol and one edge removed.
const patch = i => ({
  nodes: [0, 1].map(k => ({id: `new${i}_${k}`, kind: 'symbol', label: `new ${k}`, parentId: `m${i + 2}`})),
  edges: [[`new${i}_0`, `new${i}_1`], [`new${i}_1`, `new${i}_0`], [`new${i}_0`, `new${i}_1`], [`s${i + 2}_0`, `new${i}_0`]]
    .map(([source, target], k) => ({id: `ne${i}_${k}`, kind: 'calls', source, target})),
  changeNodes: [{id: `s${i + 2}_1`, label: `changed in group ${i}`}],
  removeNodes: [`s${i + 2}_19`],
  removeEdges: [`e${i + 3}_23`],
});

// The graph after the first `count` groups, without the engine.
function versionOf(size, count) {
  const g = graph(size);
  for (let i = 0; i < count; i++) {
    const p = patch(i);
    const gone = new Set(p.removeNodes), dropped = new Set(p.removeEdges);
    for (const c of p.changeNodes) Object.assign(g.nodes.find(n => n.id === c.id), c);
    g.nodes = [...g.nodes.filter(n => !gone.has(n.id)), ...p.nodes];
    g.edges = [...g.edges.filter(e => !dropped.has(e.id) && !gone.has(e.source) && !gone.has(e.target)), ...p.edges];
  }
  return g;
}

const ok = answer => {
  if (!answer.ok) throw Error(answer.error);
  return answer;
};
const nativeEngine = async () => (await import('../../packages/node/index.js')).loadEngine({engine: 'native'});
const wasmEngine = async () => (await import('../../packages/engine-client/wasm-client.js'))
  .createEngine(readFileSync(new URL('../../packages/engine-client/arqlet.wasm', import.meta.url)));
const writerOn = engine => createWriteSession(engine, {views, store: () => {}});
const group = i => ({revision: i + 1, baseRevision: i, patch: patch(i)});

// One process of the instruction count: `base` and `first` are the parts to subtract.
async function child(mode, size) {
  const engine = await nativeEngine();
  const data = versionOf(size, mode === 'base' || mode === 'full' ? GROUPS : 0);
  if (mode === 'base') return;
  const writer = writerOn(engine);
  let t = performance.now();
  ok(await writer.open(data, {revision: 0}));
  const ms = [performance.now() - t];
  if (mode === 'groups') {
    ms.length = 0;
    for (let i = 0; i < GROUPS; i++) {
      t = performance.now();
      ok(await writer.apply(group(i)));
      ms.push(performance.now() - t);
    }
  }
  console.log(JSON.stringify(ms));
}

async function bytes(size) {
  const engine = await wasmEngine();
  const probe = engine.openSession();
  const measure = async step => {
    const before = ok(probe.run({op: 'memory'})).heapBytes;
    await step();
    const after = ok(probe.run({op: 'memory'}));
    return {peak: after.heapPeakBytes - before, kept: after.heapBytes - before};
  };
  probe.run({op: 'import', graph: {nodes: [{id: 'a', kind: 'k', label: 'a'}], edges: []}, limit: 1});
  const full = writerOn(engine);
  const fullBytes = await measure(async () => ok(await full.open(versionOf(size, GROUPS), {revision: 0})));
  await full.close();
  const writer = writerOn(engine);
  ok(await writer.open(graph(size), {revision: 0}));
  const groups = [];
  for (let i = 0; i < GROUPS; i++) groups.push(await measure(async () => ok(await writer.apply(group(i)))));
  console.log(JSON.stringify({full: fullBytes, groups}));
}

const self = new URL(import.meta.url).pathname;
function run(args, timed) {
  const r = spawnSync(timed ? '/usr/bin/time' : process.execPath, timed ? ['-l', process.execPath, self, ...args] : [self, ...args],
    {encoding: 'utf8', maxBuffer: 1 << 26});
  if (r.status !== 0) throw Error(`${args.join(' ')}: ${r.stderr}`);
  return {out: r.stdout.trim(), instructions: Number(/(\d+)\s+instructions retired/.exec(r.stderr)?.[1])};
}

const [first, second] = process.argv.slice(2);
if (first === 'bytes') await bytes(Number(second));
else if (['base', 'open', 'groups', 'full'].includes(first)) await child(first, Number(second));
else {
  const sizes = process.argv.slice(2).length ? process.argv.slice(2).map(Number) : [2000, 8000];
  const git = (...a) => execFileSync('git', a, {encoding: 'utf8'}).trim();
  const load = () => os.loadavg().map(n => n.toFixed(1)).join(' ');
  console.log(`Revision ${git('rev-parse', '--short', 'HEAD')}${git('status', '--porcelain', '--', 'crates', 'packages') ? ' (modified)' : ''}; ` +
    `${os.cpus()[0].model}, ${os.cpus().length} cores, ${os.platform()} ${os.release()}; Node ${process.version}; release builds; ` +
    `load at start ${load()}. ${GROUPS} groups, views ${views.map(v => v.name).join(' and ')}.\n`);
  console.log('| nodes | edges | instructions per group (1e9) | full layout (1e9) | ratio | peak heap per group (MiB) | full layout peak (MiB) | wall ms per group, median | full layout wall ms |');
  console.log('|---|---|---|---|---|---|---|---|---|');
  for (const size of sizes) {
    const g = graph(size);
    const counted = mode => run([mode, size], true);
    const base = counted('base'), open = counted('open'), groups = counted('groups'), full = counted('full');
    const perGroup = (groups.instructions - open.instructions) / GROUPS;
    const fullCost = full.instructions - base.instructions;
    const heap = JSON.parse(run(['bytes', size]).out);
    const median = list => [...list].sort((a, b) => a - b)[Math.floor(list.length / 2)];
    const mib = n => (n / 2 ** 20).toFixed(1);
    console.log(`| ${g.nodes.length} | ${g.edges.length} | ${(perGroup / 1e9).toFixed(2)} | ${(fullCost / 1e9).toFixed(2)} | ${(perGroup / fullCost).toFixed(2)} | ` +
      `${mib(median(heap.groups.map(x => x.peak)))} | ${mib(heap.full.peak)} | ${median(JSON.parse(groups.out)).toFixed(0)} | ${JSON.parse(full.out)[0].toFixed(0)} |`);
  }
  console.log(`\nLoad at end ${load()}.`);
}
