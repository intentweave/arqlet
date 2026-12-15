#!/usr/bin/env node
// Record time and warm-start time of the JSON record and the binary record (#827, provisional), on the WASM engine in this process.
// One process runs one step; wrap it in `/usr/bin/time -l` for the peak footprint (see warm-start-binary.sh).
//
//   node benchmarks/warm-start-binary.mjs write json|binary|pending DIR [FILES]   # imports (layout pending), stores the record
//   node benchmarks/warm-start-binary.mjs warm json|binary|pending DIR [FILES]    # cold cache from the record, first read
//
// The graph is generated (FILES files of 60 symbols each, a ring per file, a call between neighbours; default 1000 files =
// 61 000 nodes, hierarchical, so the default level of detail of the cache applies at the view limit 10 000). The record is
// written to DIR/record-FORMAT.bin (the binary file) or DIR/record-json.json. Needs the module built with
// `cargo build -p arqlet-wasm --target wasm32-unknown-unknown --release --locked`.
import {readFileSync, writeFileSync} from 'node:fs';
import {loadavg} from 'node:os';
import {join} from 'node:path';
import {createEngine} from '../packages/engine-client/wasm-client.js';
import {createSourceCache} from '../packages/engine-client/source-cache.js';
import {createSnapshotRecord} from '../packages/engine-client/snapshot-record.js';
import {createSession} from '../packages/engine-client/session.js';

const [step, format, dir, filesArg] = process.argv.slice(2);
const files = Number(filesArg ?? 1000);
const importLimit = 10000;
const wasm = join(import.meta.dirname, '../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm');
const engine = await createEngine(readFileSync(wasm));

function graphOf(n) {
  const nodes = [];
  const edges = [];
  for (let f = 0; f < n; f++) {
    nodes.push({id: `f${f}`, kind: 'file', label: `f${f}`});
    for (let s = 0; s < 60; s++) {
      nodes.push({id: `f${f}/s${s}`, kind: 'symbol', label: `s${s}`, parentId: `f${f}`});
      edges.push({id: `f${f}/e${s}`, kind: 'call', source: `f${f}/s${s}`, target: `f${f}/s${(s + 1) % 60}`});
    }
    edges.push({id: `x${f}`, kind: 'call', source: `f${f}/s0`, target: `f${(f + 1) % n}/s30`});
  }
  return {nodes, edges};
}
const emit = o => console.log(JSON.stringify({step, format, files, load: Math.round(loadavg()[0] * 10) / 10, ...o}));
const options = {levelOfDetail: {nodes: importLimit}};
const ms = start => Math.round(performance.now() - start);

if (step === 'write') {
  const graph = graphOf(files);
  const session = createSession(engine, {resident: true});
  await session.layoutMode('onDemand');
  let t = performance.now();
  const imported = await session.import(graph, {limit: importLimit, options, layout: 'defer'});
  if (!imported.ok) throw Error(imported.error);
  const importMs = ms(t);
  t = performance.now();
  const record = await createSnapshotRecord(session, {revision: 1, options, limit: importLimit,
    ...(format === 'json' ? {} : {binary: true, pending: format === 'pending'})});
  const recordMs = ms(t);
  if (format === 'json') writeFileSync(join(dir, 'record-json.json'), JSON.stringify(record));
  else writeFileSync(join(dir, `record-${format}.bin`), record.binary);
  writeFileSync(join(dir, `record-${format}.meta.json`), JSON.stringify({...record, binary: undefined, snapshot: undefined}));
  emit({nodes: graph.nodes.length, importMs, recordMs, bytes: format === 'json' ? JSON.stringify(record).length : record.binary.length});
} else if (step === 'warm') {
  const graph = graphOf(files);
  const meta = JSON.parse(readFileSync(join(dir, `record-${format}.meta.json`)));
  let t = performance.now();
  const record = format === 'json' ? JSON.parse(readFileSync(join(dir, 'record-json.json'))) : {...meta, binary: new Uint8Array(readFileSync(join(dir, `record-${format}.bin`)))};
  const readMs = ms(t);
  const source = {
    latestRevision: async () => 1,
    loadRevision: async () => ({revision: 1, graph}),
    loadSnapshot: async () => record,
  };
  const cache = createSourceCache({source, engine, importLimit});
  t = performance.now();
  const how = await cache.use('a', (s, info) => info.how);
  const startMs = ms(t);
  t = performance.now();
  const scene = await cache.use('a', session => session.scene(), {refresh: 'never'});
  const firstReadMs = ms(t);
  emit({how, readMs, startMs, firstReadMs, nodesInScene: scene.nodes?.length ?? null, rejected: cache.stats().snapshots.rejected});
  await cache.close();
}
