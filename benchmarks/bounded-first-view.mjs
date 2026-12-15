#!/usr/bin/env node
// Provisional (#310): a bounded first view (`import`, `limit`) of a large synthetic hierarchical graph, by the native layout-command.
//
//   cargo build --profile fast -p arqlet-runtime --bin layout-command
//   node benchmarks/bounded-first-view.mjs --nodes 80000 [--limit 1000] [--seed 1] [--out answer.json]
//
// The graph: leaves in containers of ten, containers in containers of ten (up to the roots), 1.3 edges per leaf between random
// leaves (seeded LCG). Prints one JSON line: sizes, wall ms, byte count and FNV-1a hash of the response, the 1-minute load.
import {spawnSync} from 'node:child_process';
import {writeFileSync} from 'node:fs';
import os from 'node:os';

const args = process.argv.slice(2);
const option = (name, fallback) => (args.includes(name) ? args[args.indexOf(name) + 1] : fallback);
const nodes = Number(option('--nodes', 40000));
const limit = Number(option('--limit', 1000));
let seed = Number(option('--seed', 1));
const command = process.env.LAYOUT_COMMAND ?? new URL('../target/fast/layout-command', import.meta.url).pathname;
const next = () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648;

const gnodes = [];
let level = Array.from({length: nodes}, (_, i) => `n${i}`);
const leaves = level.length;
const parents = {};
for (let depth = 0; level.length > 10; depth++) {
  const up = [];
  for (let i = 0; i < level.length; i += 10) {
    const id = `c${depth}-${i / 10}`;
    up.push(id);
    for (const child of level.slice(i, i + 10)) parents[child] = id;
  }
  level = up;
}
for (let i = 0; i < leaves; i++) gnodes.push({id: `n${i}`, kind: 'symbol', label: `Node ${i}`, parentId: parents[`n${i}`] ?? null});
for (const [child, parent] of Object.entries(parents)) if (child.startsWith('c')) gnodes.push({id: child, kind: 'folder', label: child, parentId: parent});
for (const id of level) if (id.startsWith('c')) gnodes.push({id, kind: 'folder', label: id, parentId: null});
const edges = Array.from({length: Math.round(leaves * 1.3)}, (_, i) => ({
  id: `e${i}`, kind: 'calls', source: `n${Math.floor(next() * leaves)}`, target: `n${Math.floor(next() * leaves)}`}));
const input = JSON.stringify({op: 'import', graph: {nodes: gnodes, edges}, limit, scene: false});
const started = performance.now();
const out = spawnSync(command, {input, maxBuffer: 2 ** 31});
const ms = performance.now() - started;
if (out.status !== 0) throw Error(`layout-command: ${out.status ?? out.signal} ${out.stderr}`);
let hash = 0xcbf29ce484222325n;
for (const b of out.stdout) hash = ((hash ^ BigInt(b)) * 0x100000001b3n) & 0xffffffffffffffffn;
if (option('--out', '')) writeFileSync(option('--out', ''), out.stdout);
console.log(JSON.stringify({nodes, edges: edges.length, limit, ms: Math.round(ms), bytes: out.stdout.length, fnv: hash.toString(16), load1: os.loadavg()[0]}));
