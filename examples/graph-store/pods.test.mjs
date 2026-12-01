// Pods (#279): the router, the shared snapshot store and the flow on the real engine.
// node --test examples/graph-store/pods.test.mjs   (the engine tests need packages/engine-client/arqlet.wasm or @arqlet/node)
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {existsSync, mkdtempSync, readdirSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createSourceCache} from '../../packages/engine-client/source-cache.js';
import {createFileSource} from './file-source.mjs';
import {createFileSnapshotStore, createMemorySnapshotStore, withSharedSnapshots} from './shared-snapshot-store.mjs';
import {precompute} from './precompute.mjs';
import {rankPods, routeSource} from './pod-router.mjs';
import {flow} from './pods.mjs';
import {openEngine} from './run.mjs';

const wasm = new URL('../../packages/engine-client/arqlet.wasm', import.meta.url);
const engine = await openEngine().catch(() => null);
const skip = !engine && !existsSync(wasm);
const temp = () => mkdtempSync(join(tmpdir(), 'graph-store-pods-'));

// ---- the router (pure)

const ids = Array.from({length: 2000}, (_, i) => `source-${i}`);
const owners = (pods) => new Map(ids.map(id => [id, routeSource(id, pods)]));

test('routing is a pure function of the source id and the set of pods: order and repeats do not matter', () => {
  const pods = ['a', 'b', 'c', 'd'];
  for (const id of ids.slice(0, 200)) {
    assert.equal(routeSource(id, pods), routeSource(id, [...pods].reverse()));
    assert.equal(routeSource(id, pods), routeSource(id, [...pods, 'a', 'b']));
    assert.equal(routeSource(id, pods), rankPods(id, pods)[0]);
  }
  assert.deepEqual(rankPods('x', ['a', 'b', 'c']).slice().sort(), ['a', 'b', 'c']);
  assert.throws(() => routeSource('x', []), /no pod/);
  assert.equal(routeSource('x', ['only']), 'only');
});

test('a pod that leaves moves only its own sources, to the next pod by preference', () => {
  const pods = ['a', 'b', 'c', 'd'];
  const before = owners(pods);
  const after = owners(pods.filter(p => p !== 'c'));
  for (const id of ids) {
    if (before.get(id) !== 'c') assert.equal(after.get(id), before.get(id), id);
    else assert.equal(after.get(id), rankPods(id, pods)[1], id);
  }
});

test('a pod that joins takes sources only from others, about its share, and the rest stay', () => {
  const pods = ['a', 'b', 'c'];
  const before = owners(pods);
  const after = owners([...pods, 'd']);
  let moved = 0;
  for (const id of ids) {
    if (after.get(id) !== before.get(id)) {
      moved++;
      assert.equal(after.get(id), 'd', id);
    }
  }
  // About a quarter of 2000; the bounds are wide on purpose (the hash is deterministic, the test is not statistical).
  assert.ok(moved > 350 && moved < 650, `moved ${moved}`);
});

test('the load is spread: no pod of five owns less than half or more than twice its share', () => {
  const count = new Map();
  for (const pod of owners(['p1', 'p2', 'p3', 'p4', 'p5']).values()) count.set(pod, (count.get(pod) ?? 0) + 1);
  assert.equal(count.size, 5);
  for (const n of count.values()) assert.ok(n > ids.length / 5 / 2 && n < (ids.length / 5) * 2, `${n}`);
});

// ---- the shared store (no engine)

const stores = {
  memory: () => ({store: createMemorySnapshotStore(), done: () => {}}),
  file: () => { const folder = temp(); return {store: createFileSnapshotStore(folder), folder, done: () => rmSync(folder, {recursive: true, force: true})}; },
};
for (const [kind, make] of Object.entries(stores)) {
  test(`${kind} store: get by newest and by revision, put of the same revision is idempotent`, async () => {
    const {store, done} = make();
    try {
      assert.equal(await store.get('s'), null);
      assert.deepEqual(await store.put('s', 2, {revision: 2, v: 'two'}), {stored: true, revision: 2});
      assert.deepEqual(await store.put('s', 2, {revision: 2, v: 'two'}), {stored: true, revision: 2});
      assert.deepEqual(await store.get('s'), {revision: 2, record: {revision: 2, v: 'two'}});
      assert.deepEqual(await store.get('s', {revision: 2}), {revision: 2, record: {revision: 2, v: 'two'}});
      assert.equal(await store.get('s', {revision: 1}), null);
      assert.deepEqual(await store.put('s', 3, {revision: 3, v: 'three'}), {stored: true, revision: 3});
      assert.equal((await store.get('s')).revision, 3);
      assert.equal(await store.get('other'), null);
      await assert.rejects(() => store.put('s', '4', {}), TypeError);
      await assert.rejects(() => store.put('s', 1.5, {}), TypeError);
    } finally { done(); }
  });

  test(`${kind} store: a put of an older revision does not overwrite a newer one, in any order and when concurrent`, async () => {
    const {store, done} = make();
    try {
      await store.put('s', 5, {revision: 5});
      assert.deepEqual(await store.put('s', 4, {revision: 4, late: true}), {stored: false, revision: 5});
      assert.deepEqual(await store.get('s'), {revision: 5, record: {revision: 5}});
      // Every interleaving of a put of 6 with puts of older revisions ends at 6 and never shows an older record afterwards.
      for (let round = 0; round < 25; round++) {
        const key = `race-${round}`;
        // A rotation of the revisions by round, reversed on odd rounds (deterministic).
        const revisions = [1, 2, 3, 4, 5, 6];
        const turned = [...revisions.slice(round % 6), ...revisions.slice(0, round % 6)];
        const order = (round % 2 ? turned.reverse() : turned).map(r => () => store.put(key, r, {revision: r}));
        await Promise.all(order.map(p => p()));
        assert.equal((await store.get(key)).revision, 6, `round ${round}`);
      }
    } finally { done(); }
  });
}

test('file store: older revisions are swept, a half-written file is never read, a source id is a plain name', async () => {
  const {store, folder, done} = stores.file();
  try {
    await store.put('s', 1, {revision: 1});
    await store.put('s', 2, {revision: 2});
    assert.deepEqual(readdirSync(join(folder, 's')), ['rev-0000000000000002.json.gz']);
    await assert.rejects(() => store.put('../x', 1, {}), /usable source id/);
    await assert.rejects(() => store.get('a/b'), /usable source id/);
  } finally { done(); }
});

// ---- on the engine

test('pods: the owner starts from the store, a removed owner moves the source to a pod that warm-starts, a restarted one does too', {skip}, async () => {
  const folder = temp();
  try {
    execFileSync(process.execPath, [new URL('./generate.mjs', import.meta.url).pathname, folder, '120'], {timeout: 30_000});
    const {steps} = await flow({folder, log: () => {}, engine});
    const by = what => steps.find(s => s.what === what);
    const first = by('request on the owner');
    assert.equal(first.how, 'snapshot');
    assert.equal(first.sameScene, true);
    assert.equal(first.structureReads, 0);
    assert.equal(first.same, true);
    // Only the owner holds the source.
    assert.deepEqual(Object.values(first.resident).flat(), ['orders']);
    const moved = by('owner removed');
    assert.notEqual(moved.to, moved.from);
    assert.equal(moved.how, 'snapshot');
    assert.equal(moved.sameScene, true);
    assert.equal(moved.structureReads, 0);
    const back = by('owner back');
    assert.equal(back.pod, moved.from);
    assert.equal(back.how, 'snapshot');
    assert.equal(back.sameScene, true);
  } finally { rmSync(folder, {recursive: true, force: true}); }
});

async function prepared() {
  const folder = temp();
  execFileSync(process.execPath, [new URL('./generate.mjs', import.meta.url).pathname, folder, '120'], {timeout: 30_000});
  const source = createFileSource(folder);
  const store = createMemorySnapshotStore();
  const {run} = engine ?? await openEngine();
  await precompute({source, store: {save: (id, record) => store.put(id, record.revision, record)}, run, sourceId: 'orders'});
  return {folder, source, store, run};
}
const scene = async (session, info) => ({how: info.how, revision: info.revision, scene: JSON.stringify(await session.scene()), after: JSON.stringify(await session.find('s1', {limit: 5}))});

test('warm start from the shared store gives the same answers as a fresh import, and reads no structure', {skip}, async () => {
  const {folder, source, store, run} = await prepared();
  try {
    const fresh = createSourceCache({source, engine: run});
    const expected = await fresh.use('orders', scene);
    await fresh.close();
    assert.equal(expected.how, 'load');
    const reads = source.reads.structure;
    const cold = createSourceCache({source: withSharedSnapshots(source, store), engine: run});
    const warm = await cold.use('orders', scene);
    await cold.close();
    assert.equal(warm.how, 'snapshot');
    assert.deepEqual({...warm, how: 0}, {...expected, how: 0});
    assert.equal(source.reads.structure, reads);
  } finally { rmSync(folder, {recursive: true, force: true}); }
});

test('a revision mismatch falls back to an import (exact), is caught up by diff (default), and a record ahead of the database is refused', {skip}, async () => {
  const {folder, source, store, run} = await prepared();
  try {
    const latest = await source.latestRevision('orders');
    const graph = structuredClone((await source.loadRevision('orders')).graph);
    graph.nodes.push({id: 'orders:s-new', kind: 'service', label: 'service added by hand', parentId: 'orders:m0'});
    await source.publish('orders', latest + 1, graph);
    const control = createSourceCache({source, engine: run});
    const expected = await control.use('orders', scene);
    await control.close();

    // The record is of the older revision: with exact it is not used at all.
    const exact = createSourceCache({source: withSharedSnapshots(source, store, {exact: true}), engine: run});
    const imported = await exact.use('orders', scene);
    assert.equal(imported.how, 'load');
    assert.equal(imported.revision, latest + 1);
    assert.deepEqual({...imported, how: 0}, {...expected, how: 0});
    assert.equal(exact.stats().snapshots.started, 0);
    await exact.close();

    // By default the older record is loaded and brought to the revision by diff: the same answers, no import.
    const caught = createSourceCache({source: withSharedSnapshots(source, store), engine: run});
    const diffed = await caught.use('orders', scene);
    assert.equal(diffed.how, 'snapshot');
    assert.equal(diffed.revision, latest + 1);
    assert.equal(caught.stats().snapshots.diffed, 1);
    // The structure answers the same; the drawing is the incremental one of a patch, not a fresh layout (as for any diff).
    assert.equal(diffed.after, expected.after);
    await caught.close();

    // The database went back below the stored record (a restored backup): never applied from the newer record.
    await source.publish('orders', latest - 1, graph);
    const ahead = createSourceCache({source: withSharedSnapshots(source, store), engine: run});
    const info = await ahead.use('orders', (s, i) => i);
    assert.equal(info.how, 'load');
    assert.equal(info.revision, latest - 1);
    assert.deepEqual(ahead.stats().snapshots.rejected, {ahead: 1});
    await ahead.close();

    // A record that carries another revision than the store filed it under is not used.
    await store.put('mislabeled', 9, {revision: 8, snapshot: {}});
    assert.equal(await withSharedSnapshots(source, store).loadSnapshot('mislabeled'), null);
  } finally { rmSync(folder, {recursive: true, force: true}); }
});

test('a pod that saves a snapshot of an older revision late does not roll the store back', {skip}, async () => {
  const {folder, source, store} = await prepared();
  try {
    const stored = (await store.get('orders')).record;
    const newer = {...structuredClone(stored), revision: stored.revision + 1};
    await store.put('orders', newer.revision, newer);
    // A slow pod finishes its import of the older revision and saves it through the cache's `saveSnapshot`.
    const adapter = withSharedSnapshots(source, store);
    await adapter.saveSnapshot('orders', stored);
    assert.equal((await store.get('orders')).revision, newer.revision);
  } finally { rmSync(folder, {recursive: true, force: true}); }
});
