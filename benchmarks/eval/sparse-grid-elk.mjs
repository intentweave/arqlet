#!/usr/bin/env node
// #203: `sparseRepairGrid` against elk-rs on the same generated views (no buses: elk-rs has none), scored by the same
// `metrics` operation. Arqlet runs once with the option off and once on; elk-rs gets the graph as `compare.mjs` gives it
// (layered, orthogonal, hierarchy included, uniform direction).
//
// Usage: LAYOUT_COMMAND=path/to/layout-command node sparse-grid-elk.mjs [--out FILE.jsonl] UNITS,CHILDREN,EDGES,SEED ...
// A view is `bus-mesh.mjs UNITS 0 organic lines CHILDREN EDGES SEED`. Needs `npm ci` in this folder.
import {execFileSync} from 'node:child_process';
import {appendFileSync} from 'node:fs';
import {cpus, loadavg} from 'node:os';
import ElkRs from '@openedges/elk-layout';
import {ROOT, arqlet, normalizeArqlet, metrics, round} from './lib.mjs';
import {elkLayout} from './elk-adapter.mjs';

const args = process.argv.slice(2);
const at = args.indexOf('--out');
const out = at >= 0 ? args.splice(at, 2)[1] : null;
const KEYS = ['lineNodeHits', 'containerTraversals', 'crossings', 'sharedEndpointCrossings', 'bends', 'length', 'sharedLinePairs', 'hugPairs', 'siblingOverlaps', 'area'];
const elkRs = new ElkRs();

for (const spec of args) {
  const [units, children, edges, seed] = spec.split(',');
  const request = JSON.parse(execFileSync('node', [`${ROOT}benchmarks/experiments/bus-mesh.mjs`, units, '0', 'organic', 'lines', children, edges, seed], {encoding: 'utf8', maxBuffer: 1 << 28}));
  const rows = [];
  for (const [engine, sparse] of [['arqlet', false], ['arqlet sparseRepairGrid', true]]) {
    const options = {...request.options, ...(sparse ? {sparseRepairGrid: true} : {})};
    const {snapshot, ms} = arqlet({...request, options});
    rows.push({engine, ms, out: normalizeArqlet(snapshot)});
  }
  const view = rows[0].out && {nodes: request.graph.nodes, edges: request.graph.edges, defaultDirection: 'lr'};
  try {
    const elk = await elkLayout(view, elkRs);
    rows.push({engine: 'elk-rs', ms: elk.ms, out: elk});
  } catch (error) {
    rows.push({engine: 'elk-rs', failed: String(error).slice(0, 200)});
  }
  for (const row of rows) {
    const record = {view: spec, engine: row.engine, ms: row.ms === undefined ? null : round(row.ms), failed: row.failed,
      machine: cpus()[0].model, load: loadavg().map(round), ...(row.out ? Object.fromEntries(Object.entries(metrics(row.out)).filter(([k]) => KEYS.includes(k))) : {})};
    console.log(JSON.stringify(record));
    if (out) appendFileSync(out, JSON.stringify(record) + '\n');
  }
}
