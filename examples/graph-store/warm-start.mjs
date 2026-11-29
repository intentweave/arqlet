// Warm start from a stored snapshot (provisional, #305): the precompute job stores a snapshot per source; a cold cache starts
// from it instead of importing, catches up to a newer revision by `diff`, and a cache can store snapshots by itself after an
// import. On a copy of the folder, like `run.mjs`.
//   node generate.mjs && node warm-start.mjs
import {cpSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createSourceCache} from '../../packages/engine-client/source-cache.js';
import {createFileSource} from './file-source.mjs';
import {createSnapshotStore, withSnapshots} from './snapshot-store.mjs';
import {precompute} from './precompute.mjs';
import {openEngine} from './run.mjs';

export async function flow({folder, log = console.log, engine} = {}) {
  const copy = mkdtempSync(join(tmpdir(), 'graph-store-warm-'));
  try {
    cpSync(folder, copy, {recursive: true});
    return await flowOn(copy, log, engine);
  } finally {
    rmSync(copy, {recursive: true, force: true});
  }
}

async function flowOn(folder, log, engine) {
  const {run, name} = engine ?? await openEngine();
  const plain = createFileSource(folder);
  const store = createSnapshotStore(join(folder, '.snapshots'));
  const source = withSnapshots(plain, store);
  const out = {engine: name, steps: []};
  const step = (what, data) => { out.steps.push({what, ...data}); log(`${what}: ${JSON.stringify(data)}`); };
  // What a client sees of a source: the scene of its first view, as text (byte for byte comparable).
  const view = (cache, id) => cache.use(id, async (session, info) => ({how: info.how, revision: info.revision, scene: JSON.stringify(await session.scene())}));

  // 1. Precompute (the writer's job): import, export, compress, store.
  step('precompute', await precompute({source: plain, store, run, sourceId: 'orders'}));

  // 2. A cold cache starts from the snapshot: no import, and the structure is not read from the "database" at all.
  const structureBefore = plain.reads.structure;
  const imported = await view(createSourceCache({source: plain, engine: run}), 'orders');
  const cold = createSourceCache({source, engine: run});
  const warm = await view(cold, 'orders');
  step('cold start from the snapshot', {how: warm.how, revision: warm.revision, sameScene: warm.scene === imported.scene,
    structureReads: plain.reads.structure - structureBefore - 1 /* the control's import */, stats: cold.stats().snapshots});
  await cold.close();

  // 3. A newer revision is in the database: the cold cache loads the (older) snapshot, then catches up by diff.
  const latest = await plain.latestRevision('orders');
  const graph = structuredClone((await plain.loadRevision('orders')).graph);
  graph.nodes.push({id: 'orders:s-new', kind: 'service', label: 'service added by hand', parentId: 'orders:m0'});
  graph.edges.push({id: 'orders:e-new', kind: 'calls', source: 'orders:s-new', target: 'orders:s1'});
  await plain.publish('orders', latest + 1, graph);
  const behind = createSourceCache({source, engine: run});
  const caught = await view(behind, 'orders');
  step('snapshot older than the database', {how: caught.how, revision: caught.revision, diffed: behind.stats().snapshots.diffed});
  await behind.close();

  // 4. No snapshot yet ('billing'): the first cache imports and stores one (`saveSnapshotAfterImport`); the next starts from it.
  const writer = createSourceCache({source, engine: run, saveSnapshotAfterImport: true});
  const first = await view(writer, 'billing');
  const saved = writer.stats().snapshots.saved;
  await writer.close();
  const next = createSourceCache({source, engine: run});
  const second = await view(next, 'billing');
  step('snapshot stored by the first import', {first: first.how, saved, next: second.how, sameScene: second.scene === first.scene});
  await next.close();

  // 5. A snapshot that does not fit (another engine version, other options) is ignored: the cache imports, with the reason in its stats.
  const options = createSourceCache({source, engine: run, importOptions: {liftEdges: true}});
  const refused = await view(options, 'orders');
  step('other options', {how: refused.how, rejected: options.stats().snapshots.rejected});
  await options.close();
  return out;
}

if (import.meta.main) {
  await flow({folder: process.argv[2] ?? new URL('./data', import.meta.url).pathname});
}
