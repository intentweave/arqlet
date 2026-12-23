#!/usr/bin/env node
// Peak memory of writing and loading a large binary snapshot record, as one buffer and as chunks (#1133, provisional). One process
// runs one step; wrap it in `/usr/bin/time -l` for the peak (see snapshot-chunks.sh).
//
//   node benchmarks/snapshot-chunks.mjs write ENGINE one|chunks DIR   # imports DIR/graph.json (first layout pending), writes the record to DIR/record-FORMAT.bin
//   node benchmarks/snapshot-chunks.mjs load ENGINE one|chunks DIR    # a cold cache starts from DIR/record-one.bin through loadSnapshot
//
// ENGINE is `native` (`@arqlet/node`) or `wasm` (needs `cargo build -p arqlet-wasm --target wasm32-unknown-unknown --release --locked`).
// `one` reads and writes the file as one buffer (`binary: true`); `chunks` as an iterable of 1 MiB chunks (`chunkBytes`), written to
// and read from the file as a stream. The graph is the generated `synthetic` one of benchmarks/generate.py, outside the repository.
import {createReadStream, createWriteStream, readFileSync, writeFileSync, statSync} from 'node:fs';
import {once} from 'node:events';
import {loadavg} from 'node:os';
import {join} from 'node:path';
import {createEngine} from '../packages/engine-client/wasm-client.js';
import {loadEngine} from '../packages/node/index.js';
import {createSourceCache} from '../packages/engine-client/source-cache.js';
import {createSnapshotRecord} from '../packages/engine-client/snapshot-record.js';
import {createSession} from '../packages/engine-client/session.js';

const [step, kind, mode, dir] = process.argv.slice(2);
const importLimit = 10000;
const options = {levelOfDetail: {nodes: importLimit}};
const chunkBytes = 1 << 20;
const engine = kind === 'native'
  ? await loadEngine({engine: 'native'})
  : await createEngine(readFileSync(join(import.meta.dirname, '../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm')));
const emit = o => console.log(JSON.stringify({step, engine: kind, mode, load: Math.round(loadavg()[0] * 10) / 10, ...o}));
const ms = start => Math.round(performance.now() - start);
const file = join(dir, 'record-one.bin');

if (step === 'write') {
  const graph = JSON.parse(readFileSync(join(dir, 'graph.json')));
  const session = createSession(engine, {resident: true});
  await session.layoutMode('onDemand');
  const imported = await session.import(graph, {limit: importLimit, options, layout: 'defer'});
  if (!imported.ok) throw Error(imported.error);
  const afterImport = process.memoryUsage().rss;
  const t = performance.now();
  const record = await createSnapshotRecord(session, {revision: 1, options, limit: importLimit, binary: true, pending: true, ...(mode === 'chunks' ? {chunkBytes} : {})});
  if (mode === 'chunks') {
    const out = createWriteStream(join(dir, 'record-chunks.bin'));
    for await (const chunk of record.binary) if (!out.write(chunk)) await once(out, 'drain');
    out.end();
    await once(out, 'finish');
  } else writeFileSync(file, record.binary);
  const recordMs = ms(t);
  const {binary: _b, close: _c, ...meta} = record;
  writeFileSync(join(dir, `record-${mode}.meta.json`), JSON.stringify(meta));
  emit({nodes: graph.nodes.length, edges: graph.edges.length, recordMs, bytes: statSync(join(dir, mode === 'chunks' ? 'record-chunks.bin' : 'record-one.bin')).size, rssAfterImportMiB: Math.round(afterImport / 1048576)});
} else if (step === 'load') {
  const meta = JSON.parse(readFileSync(join(dir, 'record-one.meta.json')));
  const before = process.memoryUsage().rss;
  const source = {
    latestRevision: async () => 1,
    loadRevision: async () => { throw Error('the graph must not be read again'); },
    loadSnapshot: async () => ({...meta, binary: mode === 'chunks' ? createReadStream(file, {highWaterMark: chunkBytes}) : new Uint8Array(readFileSync(file))}),
  };
  const cache = createSourceCache({source, engine, importLimit});
  const t = performance.now();
  const how = await cache.use('a', (s, info) => info.how);
  emit({how, startMs: ms(t), rejected: cache.stats().snapshots.rejected, rssBeforeMiB: Math.round(before / 1048576)});
  await cache.close();
}
