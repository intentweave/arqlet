#!/usr/bin/env node
// Provisional (#488): what lens views cost in memory per structure, and what closing them gives back.
//
//   node packages/node/build.mjs --profile fast
//   node --expose-gc benchmarks/lens-memory.mjs --nodes 40000 --lenses tree,kind,both [--no-layout] > results.jsonl
//
// A synthetic graph with containment (three levels of containers, leaves below, 1.5 edges per node, seed fixed) is opened as a source
// of the native module with its lenses; then the lens views are opened (`peakMB`: the highest live heap since the step before) one after the other (and laid out unless `--no-layout`), and
// then closed. After each step one line: the live heap of the module (its counting allocator, a `memory` request on a probe session)
// and the process's resident set (ps), both as differences to the state before the source was opened. The lens view's own parts come
// from its `memory` request (`parts`, estimated from capacities). Synthetic data only.
import {execFileSync} from 'node:child_process';
import {loadNativeEngine} from '../packages/node/index.js';

const args = process.argv.slice(2);
const option = (name, fallback) => (args.includes(name) ? args[args.indexOf(name) + 1] : fallback);
const nodes = Number(option('--nodes', 40000));
const names = option('--lenses', 'tree').split(',');
const layout = !args.includes('--no-layout');
import {readFileSync} from 'node:fs';
// Linux: the kernel's own count (`VmRSS` of /proc/self/status) and the process's `rss`; elsewhere 0.
const vmrss = () => { try { return Number(/VmRSS:\s*(\d+) kB/.exec(readFileSync('/proc/self/status', 'utf8'))[1]) * 1024; } catch { return 0; } };
const mb = b => Math.round(b / 104857.6) / 10;
const rss = () => Number(execFileSync('ps', ['-o', 'rss=', '-p', String(process.pid)]).toString()) * 1024;
// macOS keeps pages the allocator freed (and marked reusable) in `rss` until the system needs them; `footprint` (the physical
// footprint, which Activity Monitor shows) does not count them. Where the tool is missing, 0.
const footprint = () => {
  try {
    const [, n, unit] = /Footprint:\s*([\d.]+)\s*(KB|MB|GB)/.exec(execFileSync('footprint', ['-p', String(process.pid)]).toString());
    return Number(n) * {KB: 1024, MB: 1048576, GB: 1073741824}[unit];
  } catch { return 0; }
};

let seed = 7;
const next = () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648;
const kinds = ['service', 'module', 'function', 'type', 'table', 'queue', 'job', 'file'];
const tops = Math.max(1, Math.round(nodes / 2000));
const mids = Math.max(2, Math.round(nodes / 200));
const lows = Math.max(4, Math.round(nodes / 20));
const gnodes = [];
const path = new Map();
for (let i = 0; i < tops; i++) gnodes.push({id: `c0-${i}`, kind: 'folder', label: `Top ${i}`, parentId: null});
for (let i = 0; i < mids; i++) gnodes.push({id: `c1-${i}`, kind: 'folder', label: `Mid ${i}`, parentId: `c0-${i % tops}`});
for (let i = 0; i < lows; i++) gnodes.push({id: `c2-${i}`, kind: 'folder', label: `Low ${i}`, parentId: `c1-${i % mids}`});
const leaves = nodes - gnodes.length;
for (let i = 0; i < leaves; i++) {
  const low = i % lows;
  const p = [`c0-${(low % mids) % tops}`, `c1-${low % mids}`, `c2-${low}`];
  gnodes.push({id: `n${i}`, kind: kinds[i % kinds.length], label: `Node ${i}`, parentId: p[2]});
  path.set(`n${i}`, p);
}
const edges = Array.from({length: Math.round(nodes * 1.5)}, (_, i) => ({
  id: `e${i}`, kind: 'calls', source: `n${Math.floor(next() * leaves)}`, target: `n${Math.floor(next() * leaves)}`}));
const graph = {nodes: gnodes, edges};
const kindOf = new Map(gnodes.map(n => [n.id, n.kind]));
const lensDefs = {
  tree: () => ({groups: Object.fromEntries([...path].map(([id, p]) => [id, p]))}),
  kind: () => ({groups: Object.fromEntries([...path.keys()].map(id => [id, [`k:${kindOf.get(id)}`]]))}),
  both: () => ({groups: Object.fromEntries([...path].map(([id, p]) => [id, [`k:${kindOf.get(id)}`, ...p]]))}),
};
const lenses = Object.fromEntries(names.map(n => [n, lensDefs[n]()]));

const engine = loadNativeEngine();
const probe = await engine.openSession();
let peak = 0;
const live = async () => {
  const m = await probe.run({op: 'memory'});
  peak = m.heapPeakBytes ?? m.heapBytes;
  return m.heapBytes;
};
globalThis.gc?.();
const base = {vmrss: vmrss(), pm: process.memoryUsage().rss, heap: await live(), rss: rss(), foot: footprint(), js: process.memoryUsage().heapUsed};
const line = (what, extra = {}) => console.log(JSON.stringify({nodes, what, ...extra}));
const mark = async (what, extra = {}) => {
  globalThis.gc?.();
  const heap = await live();
  line(what, {heapMB: mb(heap - base.heap), peakMB: mb(peak - base.heap), rssMB: mb(rss() - base.rss), vmrssMB: mb(vmrss() - base.vmrss), procRssMB: mb(process.memoryUsage().rss - base.pm), footprintMB: mb(footprint() - base.foot), jsHeapMB: mb(process.memoryUsage().heapUsed - base.js), ...extra});
};
await mark('before opening');
const source = await engine.openSource(graph, {id: 'lens-memory', lenses});
await mark('source opened', {edges: edges.length});
const views = [];
for (const name of names) {
  const view = await source.openView({lens: name});
  await mark(`lens ${name} opened`);
  if (layout) {
    const t = performance.now();
    const answer = await view.overview({options: {communities: 0}});
    if (!answer.ok) throw Error(`${name}: ${answer.error}`);
    const memory = await view.run({op: 'memory'});
    await mark(`lens ${name} laid out`, {ms: Math.round(performance.now() - t), parts: memory.parts, estimated: memory.total});
  }
  views.push(view);
}
for (const view of views.reverse()) await view.close();
await mark('lens views closed');
await source.close();
await mark('source closed');
line('trimMemory()', {platformHasTrim: engine.trimMemory()});
await mark('after trimMemory');
