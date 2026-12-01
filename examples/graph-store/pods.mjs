// Several pods (provisional, #279), in one process for the example: each pod is a source cache under its own byte budget, a
// router sends every request for a source to the pod that owns it (`pod-router.mjs`), and a shared store of snapshots lets a
// pod that takes over a source start it without importing (`shared-snapshot-store.mjs`). In production the pods are processes,
// the router is the ingress (a header or path with the source id, hashed the same way) and the store is on shared storage.
//   node generate.mjs && node pods.mjs
import {cpSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createSourceCache} from '../../packages/engine-client/source-cache.js';
import {createFileSource} from './file-source.mjs';
import {createFileSnapshotStore, withSharedSnapshots} from './shared-snapshot-store.mjs';
import {precompute} from './precompute.mjs';
import {routeSource} from './pod-router.mjs';
import {openEngine} from './run.mjs';

/**
 * A fleet of pods over one source and one shared store. `budgetBytes` is per pod: a pod admits a source by the engine's
 * `estimate` (or the record's measured bytes on a warm start) and evicts the least recently used idle source by bytes, as one cache does.
 */
export function createFleet({source, store, run, names, budgetBytes, exact = false}) {
  const pods = new Map();
  const up = [...names];
  const open = name => {
    // A pod's own GraphSource: the same database and the same store, its own reads counted.
    pods.set(name, createSourceCache({source: withSharedSnapshots(source, store, {exact}), engine: run, ...(budgetBytes ? {budgetBytes} : {})}));
  };
  names.forEach(open);
  return {
    up: () => [...up],
    pods,
    /** The pod that owns the source now. */
    owner: sourceId => routeSource(sourceId, up),
    /** Runs `fn(session, info)` on the owner. */
    async use(sourceId, fn) {
      const pod = routeSource(sourceId, up);
      return {pod, result: await pods.get(pod).use(sourceId, fn)};
    },
    /** A pod leaves (scaled in, crashed): its memory is gone; its sources go to the others at their next request. */
    async remove(name) {
      const at = up.indexOf(name);
      if (at < 0) return false;   // not a pod that is up: nothing to do
      up.splice(at, 1);
      const cache = pods.get(name);
      pods.delete(name);
      await cache.close();
      return true;
    },
    /** A pod joins (scaled out, restarted): it owns about 1/n of the sources from now on and starts them from the store. */
    add(name) {
      if (up.includes(name)) return false;   // already up: the live cache is kept, not replaced
      up.push(name);
      open(name);
      return true;
    },
    async close() { await Promise.all([...pods.values()].map(c => c.close())); },
  };
}

export async function flow({folder, log = console.log, engine} = {}) {
  const copy = mkdtempSync(join(tmpdir(), 'graph-store-pods-'));
  try {
    cpSync(folder, copy, {recursive: true});
    return await flowOn(copy, log, engine);
  } finally {
    rmSync(copy, {recursive: true, force: true});
  }
}

async function flowOn(folder, log, engine) {
  const {run, name} = engine ?? await openEngine();
  const source = createFileSource(folder);
  const store = createFileSnapshotStore(join(folder, '.shared-snapshots'));
  const out = {engine: name, steps: []};
  const step = (what, data) => { out.steps.push({what, ...data}); log(`${what}: ${JSON.stringify(data)}`); };
  const scene = async (session, info) => ({how: info.how, revision: info.revision, scene: JSON.stringify(await session.scene())});

  // The control: what a fresh import answers.
  const control = createSourceCache({source, engine: run});
  const fresh = await control.use('orders', scene);
  await control.close();

  // 1. A writer stores the snapshot of the latest revision in the shared store.
  const wrote = await precompute({source, store: {save: (id, record) => store.put(id, record.revision, record)}, run, sourceId: 'orders'});
  step('snapshot stored', {revision: wrote.revision, stored: wrote.stored});

  // 2. Three pods; every request for a source goes to its owner, which starts it from the store.
  const fleet = createFleet({source, store, run, names: ['pod-a', 'pod-b', 'pod-c']});
  const before = source.reads.structure;
  const first = await fleet.use('orders', scene);
  const again = await fleet.use('orders', scene);
  step('request on the owner', {pod: first.pod, same: again.pod === first.pod, how: first.result.how, sameScene: first.result.scene === fresh.scene,
    structureReads: source.reads.structure - before, resident: Object.fromEntries([...fleet.pods].map(([n, c]) => [n, c.stats().sources.map(s => s.sourceId)]))});

  // 3. The owner goes away. The next request lands on another pod, which warm-starts from the store: no import, same answers.
  const lost = first.pod;
  await fleet.remove(lost);
  const readsBefore = source.reads.structure;
  const moved = await fleet.use('orders', scene);
  step('owner removed', {from: lost, to: moved.pod, how: moved.result.how, sameScene: moved.result.scene === fresh.scene,
    structureReads: source.reads.structure - readsBefore});

  // 4. The owner comes back (restarted, empty): it owns the source again and starts it from the store too.
  fleet.add(lost);
  const back = await fleet.use('orders', scene);
  step('owner back', {pod: back.pod, how: back.result.how, sameScene: back.result.scene === fresh.scene});
  await fleet.close();
  return out;
}

if (import.meta.main) {
  await flow({folder: process.argv[2] ?? new URL('./data', import.meta.url).pathname});
}
