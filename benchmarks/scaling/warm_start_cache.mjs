#!/usr/bin/env node
// Warm start through the source cache, end to end in a Node host (#305, step 1): the cost a host pays on its first request
// for a source, from "nothing resident" to the session answering. Native engine (`@arqlet/node`, built with
// `node packages/node/build.mjs`), a file source over the `throughput.py` dataset, one fresh `node` process per measurement
// (`/usr/bin/time -l`: the process's peak resident memory, engine included).
//
//   node benchmarks/scaling/warm_start_cache.mjs OUT.jsonl REPS SIZE...
//
// Per size: `prepare` imports the dataset, writes the stored record (`createSnapshotRecord`, zstd level 3 and gzip level 6)
// under target/warm-start/, then per repetition and variant:
//
//   import           loadRevision (read the graph file, JSON.parse) + cache.use: the cache imports
//   warm-zstd        loadSnapshot (read, zstd decompress, JSON.parse) + cache.use: the cache loads the snapshot, verifies the digest
//   warm-zstd-nodigest   the same with verifyDigest: false
//   warm-gzip        the same with the gzip file (digest verified)
//
// Row: milliseconds for the whole `use`, of them the source's own read (`readMs`: file, decompress, parse), `how`, the
// resident peak, and the 1-minute load. The snapshot answers are not compared here (`warm-start.test.mjs` and
// `warm_start.py --verify` do).
import {spawnSync} from 'node:child_process';
import {appendFileSync, mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {loadavg} from 'node:os';
import {gunzipSync, gzipSync, zstdCompressSync, zstdDecompressSync} from 'node:zlib';
import {createSourceCache} from '../../packages/engine-client/source-cache.js';
import {createSession} from '../../packages/engine-client/session.js';
import {createSnapshotRecord} from '../../packages/engine-client/snapshot-record.js';

const FIRST_VIEW = {levelOfDetail: {nodes: 1000, edges: 3000}, liftEdges: true};
const LIMIT = 10000;
const root = new URL('../../', import.meta.url).pathname;
const work = `${root}target/warm-start/`;
const dataset = n => `${root}benchmarks/datasets/throughput-${n}-s1.json`;
const ms = t0 => Math.round(Number(process.hrtime.bigint() - t0) / 1e5) / 10;

async function engine() {
  const {loadEngine} = await import('../../packages/node/index.js');
  const run = await loadEngine({engine: 'native'});
  if (run.kind !== 'native') throw Error(`native engine expected, got ${run.kind}`);
  return run;
}

async function prepare(n) {
  mkdirSync(work, {recursive: true});
  const run = await engine();
  const graph = JSON.parse(readFileSync(dataset(n), 'utf8'));
  const session = createSession(run, {resident: true});
  const t0 = process.hrtime.bigint();
  await session.import(graph, {limit: LIMIT, options: FIRST_VIEW});
  const importMs = ms(t0);
  const t1 = process.hrtime.bigint();
  const record = await createSnapshotRecord(session, {revision: 1, options: FIRST_VIEW, limit: LIMIT});
  const recordMs = ms(t1);
  await session.close();
  const raw = Buffer.from(JSON.stringify(record));
  const t2 = process.hrtime.bigint();
  const zst = zstdCompressSync(raw);
  const zstMs = ms(t2);
  const gz = gzipSync(raw, {level: 6});
  writeFileSync(`${work}${n}.record.json.zst`, zst);
  writeFileSync(`${work}${n}.record.json.gz`, gz);
  return {size: n, prepare: {importMs, createSnapshotRecordMs: recordMs, zstdMs: zstMs, rawBytes: raw.length, zstdBytes: zst.length, gzipBytes: gz.length, bytesInMemory: record.bytes}};
}

async function child(n, variant) {
  const run = await engine();
  const timing = {readMs: 0};
  const source = {latestRevision: async () => 1};
  if (variant === 'import') {
    source.loadRevision = async () => {
      const t = process.hrtime.bigint();
      const graph = JSON.parse(readFileSync(dataset(n), 'utf8'));
      timing.readMs += ms(t);
      return {revision: 1, graph};
    };
  } else {
    const gzip = variant === 'warm-gzip';
    source.loadRevision = async () => { throw Error('loadRevision must not be called'); };
    source.loadSnapshot = async () => {
      const t = process.hrtime.bigint();
      const packed = readFileSync(`${work}${n}.record.json.${gzip ? 'gz' : 'zst'}`);
      const raw = gzip ? gunzipSync(packed) : zstdDecompressSync(packed);
      const record = JSON.parse(raw.toString('utf8'));
      timing.readMs += ms(t);
      return record;
    };
  }
  const cache = createSourceCache({source, engine: run, importLimit: LIMIT, importOptions: FIRST_VIEW, verifyDigest: variant !== 'warm-zstd-nodigest'});
  const t0 = process.hrtime.bigint();
  const info = await cache.use('s', async (session, i) => i);
  const totalMs = ms(t0);
  const stats = cache.stats();
  await cache.close();
  return {totalMs, ...timing, how: info.how, bytesHeld: stats.sources[0]?.bytes ?? null, rejected: stats.snapshots.rejected};
}

if (process.argv[2] === '--child') {
  console.log(JSON.stringify(await child(Number(process.argv[3]), process.argv[4])));
} else {
  const [out, reps, ...sizes] = process.argv.slice(2);
  const write = row => { appendFileSync(out, JSON.stringify(row) + '\n'); console.log(JSON.stringify(row)); };
  write({node: process.version, platform: `${process.platform}-${process.arch}`, reps: Number(reps), engine: 'native (@arqlet/node, release)'});
  for (const n of sizes.map(Number)) {
    write(await prepare(n));
    for (let rep = 0; rep < Number(reps); rep++) {
      for (const variant of ['import', 'warm-zstd', 'warm-zstd-nodigest', 'warm-gzip']) {
        const load = loadavg().map(x => +x.toFixed(2));
        const done = spawnSync('/usr/bin/time', ['-l', process.execPath, '--max-old-space-size=8192', new URL(import.meta.url).pathname, '--child', String(n), variant],
          {encoding: 'utf8', maxBuffer: 1 << 26, timeout: 900_000});
        const peak = /(\d+)\s+maximum resident set size/.exec(done.stderr)?.[1];
        let row;
        try { row = JSON.parse(done.stdout.trim().split('\n').pop()); } catch { row = {error: (done.stderr || '').slice(0, 400)}; }
        write({size: n, rep, variant, ...row, peakResident: peak ? Number(peak) : null, load});
      }
    }
  }
}
