#!/usr/bin/env node
// Provisional (#481): the `flat` graph of `crates/runtime/tests/detail_tiers.rs` and `detail_second_gate.rs` as a file for
// `dense_view lay` (`benchmarks/second-gate.sh`): PACKAGES flat nodes in groups of eight with DEGREE links each (80 % inside the
// group), a self-loop, a parallel edge and an unresolved edge. Same generator, so the same graph.
//
//   node benchmarks/flat-graph.mjs PACKAGES DEGREE SEED OUT.json
import {writeFileSync} from 'node:fs';

const [packages, degree, seed, out] = [Number(process.argv[2]), Number(process.argv[3]), BigInt(process.argv[4]), process.argv[5]];
let state = seed;
const M = (1n << 64n) - 1n;
const next = bound => { state = (state * 6364136223846793005n + 1442695040888963407n) & M; return Number(((state >> 33n) & ((1n << 31n) - 1n)) % BigInt(Math.max(bound, 1))); };
const pad = n => String(n).padStart(3, '0');
const nodes = Array.from({length: packages}, (_, p) => ({id: `p${pad(p)}`, kind: 'package', label: `p${p}`}));
const edges = [];
for (let p = 0; p < packages; p++) for (let k = 0; k < degree; k++) {
  const q = (next(100) < 80 ? Math.floor(p / 8) * 8 + next(8) : next(packages)) % packages;
  edges.push({id: `e${p}-${k}`, kind: 'calls', source: `p${pad(p)}`, target: `p${pad(q)}`});
}
edges.push({id: 'loop', kind: 'calls', source: 'p000', target: 'p000'});
edges.push({id: 'twin', kind: 'calls', source: 'p001', target: 'p002'});
edges.push({id: 'twin2', kind: 'calls', source: 'p001', target: 'p002'});
edges.push({id: 'loose', kind: 'calls', source: 'p003', target: null});
writeFileSync(out, JSON.stringify({nodes, edges}));
