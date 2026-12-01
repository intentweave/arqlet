// Pods (#279): the router, the shared snapshot store and the flow on the real engine.
// node --test examples/graph-store/pods.test.mjs   (the engine tests need packages/engine-client/arqlet.wasm or @arqlet/node)
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, truncateSync, utimesSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createSourceCache} from '../../packages/engine-client/source-cache.js';
import {createFileSource} from './file-source.mjs';
import {createFileSnapshotStore, createMemorySnapshotStore, withSharedSnapshots} from './shared-snapshot-store.mjs';
import {precompute} from './precompute.mjs';
import {rankPods, routeSource} from './pod-router.mjs';
import {createFleet, flow} from './pods.mjs';
import {openEngine} from './run.mjs';

const wasm = new URL('../../packages/engine-client/arqlet.wasm', import.meta.url);
const engine = await openEngine().catch(() => null);
const skip = !engine && !existsSync(wasm);
const readFileSyncCopy = file => readFileSync(file);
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

test('file store: older revisions are swept, a source id is encoded into a directory name', async () => {
  const {store, folder, done} = stores.file();
  try {
    await store.put('s', 1, {revision: 1});
    await store.put('s', 2, {revision: 2});
    const dirs = readdirSync(folder);
    assert.deepEqual(dirs, ['s-73']);
    assert.deepEqual(readdirSync(join(folder, dirs[0])), ['rev-0000000000000002.json.gz']);
    // Ids that a case-insensitive file system or a reserved name would merge, or a path would escape, are separate and safe.
    for (const id of ['Orders', 'orders', 'CON', 'con', 'NUL', '../x', 'a/b', 'ü']) await store.put(id, 1, {id});
    for (const id of ['Orders', 'orders', 'CON', 'con', 'NUL', '../x', 'a/b', 'ü']) assert.deepEqual((await store.get(id)).record, {id});
    assert.equal(new Set(readdirSync(folder).map(d => d.toLowerCase())).size, readdirSync(folder).length);
    await assert.rejects(() => store.put('', 1, {}), /usable source id/);
  } finally { done(); }
});

test('file store: a corrupt or truncated newest file falls back to the next older revision, which stays until the newer one is whole', async () => {
  const {store, folder, done} = stores.file();
  try {
    await store.put('s', 1, {revision: 1, v: 'one'});
    const dir = join(folder, 's-73');
    // A newer revision that a crashed pod left truncated, and another that is not gzip at all.
    const good = join(dir, 'rev-0000000000000001.json.gz');
    const bad = join(dir, 'rev-0000000000000002.json.gz');
    writeFileSync(bad, readFileSyncCopy(good));
    truncateSync(bad, 10);
    assert.equal((await store.get('s')).revision, 1);
    writeFileSync(join(dir, 'rev-0000000000000003.json.gz'), 'not gzip');
    assert.deepEqual(await store.get('s'), {revision: 1, record: {revision: 1, v: 'one'}});
    assert.equal(await store.get('s', {revision: 3}), null);
  } finally { done(); }
});

test('file store: a file filed for another source is not used, and stale temporary files are removed by a put', async () => {
  const {store, folder, done} = stores.file();
  try {
    await store.put('a', 1, {revision: 1});
    // Source b's directory holds a's file: refused on get.
    await store.put('b', 1, {revision: 1});
    const {copyFileSync} = await import('node:fs');
    copyFileSync(join(folder, 's-61', 'rev-0000000000000001.json.gz'), join(folder, 's-62', 'rev-0000000000000001.json.gz'));
    assert.equal(await store.get('b'), null);
    // A temporary file from a dead pod: kept while young, removed once old.
    const young = join(folder, 's-61', 'rev-0000000000000009.json.gz.1.young.tmp');
    const old = join(folder, 's-61', 'rev-0000000000000009.json.gz.1.old.tmp');
    writeFileSync(young, 'x');
    writeFileSync(old, 'x');
    const longAgo = new Date(Date.now() - 2 * 3_600_000);
    utimesSync(old, longAgo, longAgo);
    await store.put('a', 2, {revision: 2});
    assert.deepEqual(readdirSync(join(folder, 's-61')).sort(), ['rev-0000000000000002.json.gz', 'rev-0000000000000009.json.gz.1.young.tmp']);
  } finally { done(); }
});

// A database restored to a lower revision: the store is ahead; the refused save is visible and reset or replaceNewer recovers.
for (const [kind, make] of Object.entries(stores)) {
  test(`${kind} store: after a restore to a lower revision the save is refused visibly, and reset or replaceNewer recovers`, async () => {
    const {store, done} = make();
    try {
      await store.put('s', 50, {revision: 50});
      const adapter = withSharedSnapshots({latestRevision: async () => 40}, store);
      await assert.rejects(() => adapter.saveSnapshot('s', {revision: 40}), error => error.code === 'refused' && error.stored === 50);
      assert.equal((await store.get('s')).revision, 50);
      // Explicit recovery 1: replace the newer record.
      assert.deepEqual(await store.put('s', 40, {revision: 40}, {replaceNewer: true}), {stored: true, revision: 40});
      assert.equal((await store.get('s')).revision, 40);
      assert.equal(await store.get('s', {revision: 50}), null);
      await adapter.saveSnapshot('s', {revision: 41});   // and it moves forward again
      // Explicit recovery 2: forget the source, then the first save is accepted.
      await store.put('t', 50, {revision: 50});
      await store.reset('t');
      assert.equal(await store.get('t'), null);
      await adapter.saveSnapshot('t', {revision: 40});
      assert.equal((await store.get('t')).revision, 40);
    } finally { done(); }
  });
}

test('the cache counts a refused save as a save failure, not as saved', {skip}, async () => {
  const {folder, source, store, run} = await prepared();
  try {
    const stored = (await store.get('orders')).record;
    await store.put('orders', stored.revision + 10, {...structuredClone(stored), revision: stored.revision + 10});
    // allowRollback is off and the database is behind the store; the save of the freshly imported record is refused.
    const cache = createSourceCache({source: withSharedSnapshots(source, store), engine: run, saveSnapshotAfterImport: true});
    await cache.use('orders', () => {});
    assert.deepEqual([cache.stats().snapshots.saved, cache.stats().snapshots.saveFailures], [0, 1]);
    await cache.close();
  } finally { rmSync(folder, {recursive: true, force: true}); }
});

test('fleet: removing an unknown pod or adding a live one changes nothing', async () => {
  const fleet = createFleet({source: {latestRevision: async () => 1, loadRevision: async () => ({revision: 1, graph: {nodes: [], edges: []}})}, store: createMemorySnapshotStore(), run: {}, names: ['a', 'b']});
  const cacheA = fleet.pods.get('a');
  assert.equal(await fleet.remove('nope'), false);
  assert.equal(fleet.add('a'), false);
  assert.equal(fleet.pods.get('a'), cacheA);
  assert.deepEqual(fleet.up(), ['a', 'b']);
  assert.equal(fleet.add('c'), true);
  assert.equal(await fleet.remove('c'), true);
  assert.deepEqual(fleet.up(), ['a', 'b']);
  await fleet.close();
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
    await assert.rejects(() => adapter.saveSnapshot('orders', stored), {code: 'refused'});
    assert.equal((await store.get('orders')).revision, newer.revision);
  } finally { rmSync(folder, {recursive: true, force: true}); }
});
