// The precompute path of a host (provisional, #305): what runs when a source is written, or on a schedule, in a worker or a
// job. Imports the latest revision with the engine (`@arqlet/node`: native, off the request path), exports the snapshot with
// the revision, the options and the digest, compresses it and stores it. A cold cache then starts from it (`warm-start.mjs`).
//
//   node precompute.mjs [dataFolder] [snapshotFolder]       (the snapshots go beside the data by default)
//
// The cache's `importLimit` and `importOptions` must be the ones used here, or it ignores the record (`rejected.options`).
import {createSession} from '../../packages/engine-client/session.js';
import {createSnapshotRecord} from '../../packages/engine-client/snapshot-record.js';
import {readdirSync} from 'node:fs';
import {createFileSource} from './file-source.mjs';
import {createSnapshotStore} from './snapshot-store.mjs';
import {openEngine} from './run.mjs';

export async function precompute({source, store, run, sourceId, importLimit, importOptions}) {
  const started = performance.now();
  const rev = await source.loadRevision(sourceId);
  const session = createSession(run, {resident: true});
  try {
    const imported = await session.import(rev.graph, {...(importLimit !== undefined ? {limit: importLimit} : {}), ...(importOptions ? {options: importOptions} : {})});
    if (!imported.ok) throw Error(`import failed: ${imported.error}`);
    if (rev.payload) {
      const answer = await session.payload({set: rev.payload});
      if (!answer.ok) throw Error(`payload failed: ${answer.error}`);
    }
    // Here a host could refine the layout (`session.apply({op: 'structuredRefine', ...})`): the stored drawing is the refined one.
    const record = await createSnapshotRecord(session, {revision: rev.revision, options: importOptions, limit: importLimit});
    const sizes = await store.save(sourceId, record);
    return {sourceId, revision: rev.revision, ...sizes, bytesInMemory: record.bytes, milliseconds: Math.round(performance.now() - started)};
  } finally {
    await session.close();
  }
}

if (import.meta.main) {
  const data = process.argv[2] ?? new URL('./data', import.meta.url).pathname;
  const store = createSnapshotStore(process.argv[3] ?? data);
  const source = createFileSource(data);
  const {run, name} = await openEngine();
  console.log(`engine: ${name}`);
  for (const sourceId of readdirSync(data, {withFileTypes: true}).filter(d => d.isDirectory()).map(d => d.name)) {
    console.log(JSON.stringify(await precompute({source, store, run, sourceId})));
  }
}
