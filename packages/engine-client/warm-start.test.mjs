// Warm start of the source cache from a stored snapshot (provisional, #305) on the real WASM engine, with a fake source
// and an in-memory snapshot store. node --test warm-start.test.mjs   (needs arqlet.wasm or a release build of the workspace)
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {createSourceCache} from './source-cache.js';

const shipped = new URL('./arqlet.wasm', import.meta.url);
const built = new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url);
const wasm = existsSync(shipped) ? shipped : built;
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;
const skip = !engine;

// A graph of `files` files with 6 symbols each in a ring, plus calls between neighbouring files; revision 2 adds a symbol.
function graphOf(files, extra = 0) {
  const nodes = [];
  const edges = [];
  for (let f = 0; f < files; f++) {
    nodes.push({id: `f${f}`, kind: 'file', label: `f${f}`});
    for (let s = 0; s < 6; s++) {
      nodes.push({id: `f${f}/s${s}`, kind: 'symbol', label: `s${s}`, parentId: `f${f}`});
      edges.push({id: `f${f}/e${s}`, kind: 'call', source: `f${f}/s${s}`, target: `f${f}/s${(s + 1) % 6}`});
    }
    edges.push({id: `x${f}`, kind: 'call', source: `f${f}/s0`, target: `f${(f + 1) % files}/s3`});
  }
  for (let k = 0; k < extra; k++) {
    nodes.push({id: `f0/new${k}`, kind: 'symbol', label: `new${k}`, parentId: 'f0'});
    edges.push({id: `f0/newe${k}`, kind: 'call', source: `f0/new${k}`, target: 'f0/s1'});
  }
  return {nodes, edges};
}

// A source of revisions and a store of snapshots; `reads` counts what the "database" was asked.
function fakeSource({files = 12, revision = 1, extra = 0, snapshots = true, properties = true} = {}) {
  const state = {revision, files, extra};
  const stored = new Map();
  const reads = {latest: 0, load: 0, props: 0, saved: 0};
  const source = {
    reads, stored, state,
    latestRevision: async () => { reads.latest++; return state.revision; },
    loadRevision: async () => { reads.load++; return {revision: state.revision, graph: graphOf(state.files, state.extra)}; },
  };
  if (properties) {
    source.loadProperties = async (id, rev, ids, keys) => {
      reads.props++;
      return {nodes: Object.fromEntries(ids.nodes.map(n => [n, Object.fromEntries((keys ?? ['owner']).map(k => [k, `${n}.${k}@${rev}`]))]))};
    };
  }
  if (snapshots) {
    source.loadSnapshot = async id => { const r = stored.get(id); return r === undefined ? null : structuredClone(r); };
    source.saveSnapshot = async (id, record) => { reads.saved++; stored.set(id, structuredClone(record)); };
  }
  return source;
}

const open = (source, options = {}) => createSourceCache({source, engine, ...options});
// What a host compares: the snapshot's JSON, the scene, and the scene after one more change.
const answers = (cache, id) => cache.use(id, async session => {
  const snapshot = JSON.stringify(await session.exportSnapshot());
  const scene = JSON.stringify(await session.scene());
  const opened = session.snapshot.collapsedIds.length ? await session.toggle(session.snapshot.collapsedIds[0]) : null;
  return {snapshot, scene, afterToggle: JSON.stringify(opened?.ok ? await session.scene() : null), found: JSON.stringify(await session.find('s1', {limit: 5}))};
}, {refresh: 'never'});

// A cache that imported and stored a snapshot of revision 1, with its answers; the stored record is in `source.stored`.
async function precomputed(source, options = {}) {
  const writer = open(source, {saveSnapshotAfterImport: true, ...options});
  const first = await writer.use('a', (s, info) => info);
  assert.equal(first.how, 'load');
  const reference = await answers(writer, 'a');
  assert.equal(writer.stats().snapshots.saved, 1);
  await writer.close();
  return reference;
}

test('a cold start from a stored snapshot reads no revision and answers byte for byte as the exporting session', {skip}, async () => {
  const source = fakeSource();
  const reference = await precomputed(source);
  assert.equal(source.reads.load, 1);
  const record = source.stored.get('a');
  assert.equal(record.revision, 1);
  assert.equal(typeof record.digest, 'string');
  assert.ok(record.bytes > 0);

  const cold = open(source);
  const info = await cold.use('a', (s, i) => i);
  assert.deepEqual(info, {revision: 1, how: 'snapshot'});
  assert.equal(source.reads.load, 1, 'the graph is not read again: the revision is current');
  assert.equal(cold.stats().loads, 1);
  assert.deepEqual(cold.stats().snapshots, {started: 1, diffed: 0, saved: 0, saveFailures: 0, rejected: {}});
  assert.deepEqual(await answers(cold, 'a'), reference);
  assert.equal(cold.stats().sources[0].bytes > 0, true);
  assert.equal((await cold.use('a', (s, i) => i)).how, 'unchanged');
  await cold.close();
});

test('a newer revision is applied to the loaded snapshot by diff, as to a session that was imported', {skip}, async () => {
  const source = fakeSource();
  await precomputed(source);
  source.state.revision = 2;
  source.state.extra = 2;

  // The control: a session imported at revision 1 and moved to revision 2 by diff.
  const live = fakeSource({snapshots: false});
  const control = open(live);
  await control.use('a', () => {});
  live.state.revision = 2;
  live.state.extra = 2;
  assert.equal((await control.use('a', (s, i) => i)).how, 'diff');
  const expected = await answers(control, 'a');

  const cold = open(source);
  const info = await cold.use('a', (s, i) => i);
  assert.deepEqual(info, {revision: 2, how: 'snapshot'});
  assert.equal(source.reads.load, 2, 'one read of the latest revision, for the diff');
  assert.equal(cold.stats().snapshots.diffed, 1);
  assert.deepEqual(await answers(cold, 'a'), expected);
  await cold.close();
  await control.close();
});

test('properties come on demand after a warm start', {skip}, async () => {
  const source = fakeSource();
  await precomputed(source);
  const cold = open(source);
  assert.equal(await cold.properties('a', {nodes: ['f1/s2']}, ['owner']), 1);
  assert.equal(source.reads.props, 1);
  assert.equal(await cold.properties('a', {nodes: ['f1/s2']}, ['owner']), 0);
  await cold.close();
});

// A stored record the cache must not use: the source is imported, the answers are right, and the reason is counted.
async function rejected(reason, damage, {options, source = fakeSource(), setup} = {}) {
  await precomputed(source, options);
  const record = source.stored.get('a');
  const reference = await answers(open(fakeSource({snapshots: false}), options), 'a').catch(() => null);
  await damage?.(record, source);
  const cache = open(source, options);
  const info = await cache.use('a', (s, i) => i);
  assert.equal(info.how, 'load', reason);
  assert.deepEqual(cache.stats().snapshots.rejected, {[reason]: 1}, reason);
  assert.equal(cache.stats().snapshots.started, 0);
  if (reference && !damage) assert.deepEqual(await answers(cache, 'a'), reference);
  assert.equal((await cache.find?.('a', 's1', {limit: 3}))?.ok, true);
  await cache.close();
  return source;
}

test('a stored snapshot that cannot be used falls back to an import, with the reason in the stats', {skip}, async () => {
  await rejected('engineVersion', r => { r.snapshot.engineVersion = '0.0.1'; });
  await rejected('engineVersion', r => { r.snapshot.schemaVersion = 2; });
  await rejected('lean', r => { r.snapshot.sourceDigest = 'abcd'; delete r.snapshot.sourceGraph; });
  await rejected('invalid', r => { delete r.snapshot.sourceGraph; });
  await rejected('invalid', r => { r.snapshot = 'garbage'; });
  await rejected('invalid', r => { r.snapshot.graph = {nodes: 7}; });
  await rejected('digest', r => { r.digest = '0000000000000000'; });
  await rejected('options', r => { r.options = {liftEdges: true}; });
  await rejected('options', r => { r.limit = 3; });
  // Revision 1 stored, the source went back to a lower number (a restored database): not applied from a newer snapshot.
  await rejected('ahead', (r, source) => { r.revision = 5; source.state.revision = 2; });
  // The source's view is bounded (fewer nodes than the graph): a diff cannot continue it, so it is imported again.
  const source = fakeSource();
  await precomputed(source, {importLimit: 20});
  source.state.revision = 2;
  source.state.extra = 1;
  const cache = open(source, {importLimit: 20});
  assert.equal((await cache.use('a', (s, i) => i)).how, 'load');
  assert.deepEqual(cache.stats().snapshots.rejected, {bounded: 1});
  await cache.close();
});

test('a store that throws, or has nothing, is an import', {skip}, async () => {
  const none = open(fakeSource());
  assert.equal((await none.use('a', (s, i) => i)).how, 'load');
  assert.deepEqual(none.stats().snapshots.rejected, {absent: 1});
  await none.close();
  const broken = fakeSource();
  broken.loadSnapshot = async () => { throw Error('storage down'); };
  const cache = open(broken);
  assert.equal((await cache.use('a', (s, i) => i)).how, 'load');
  assert.deepEqual(cache.stats().snapshots.rejected, {error: 1});
  await cache.close();
  // Storing fails: the use that caused it succeeds.
  const full = fakeSource();
  full.saveSnapshot = async () => { throw Error('disk full'); };
  const writer = open(full, {saveSnapshotAfterImport: true});
  assert.equal((await writer.use('a', (s, i) => i)).how, 'load');
  assert.equal(writer.stats().snapshots.saveFailures, 1);
  await writer.close();
});

test('minRevision is checked before the snapshot is loaded, and a snapshot ahead of it is used', {skip}, async () => {
  const source = fakeSource();
  await precomputed(source);
  const cache = open(source);
  await assert.rejects(cache.use('a', () => {}, {minRevision: 3}), {code: 'stale'});
  assert.deepEqual(cache.stats().sources, []);
  assert.equal((await cache.use('a', (s, i) => i, {minRevision: 1})).how, 'snapshot');
  await cache.close();
});

test('the budget admits a warm start by the size its record names', {skip}, async () => {
  const source = fakeSource();
  await precomputed(source);
  const bytes = source.stored.get('a').bytes;
  const tight = open(source, {budgetBytes: bytes - 1});
  await assert.rejects(tight.use('a', () => {}), {code: 'tooLarge', need: bytes});
  await tight.close();
  const fits = open(source, {budgetBytes: bytes * 2});
  assert.equal((await fits.use('a', (s, i) => i)).how, 'snapshot');
  assert.ok(fits.stats().heldBytes > 0);
  await fits.close();
});

test('saveSnapshot stores the snapshot of the revision held, and a source without storage says no', {skip}, async () => {
  const source = fakeSource();
  const cache = open(source);
  assert.equal(await cache.saveSnapshot('a'), true);
  assert.equal(source.stored.get('a').revision, 1);
  source.state.revision = 2;
  source.state.extra = 1;
  assert.equal(await cache.saveSnapshot('a'), true);
  assert.equal(source.stored.get('a').revision, 2);
  await cache.close();
  const warm = open(source);
  assert.equal((await warm.use('a', (s, i) => i)).how, 'snapshot');
  await warm.close();
  const plain = open(fakeSource({snapshots: false}));
  assert.equal(await plain.saveSnapshot('a'), false);
  await plain.close();
});

test('a source without loadProperties carries its payload in the record', {skip}, async () => {
  const source = fakeSource({properties: false});
  source.loadRevision = async () => { source.reads.load++; return {revision: 1, graph: graphOf(12), payload: {nodes: {'f1/s2': {owner: 'ann'}}}}; };
  const writer = open(source, {saveSnapshotAfterImport: true});
  await writer.use('a', () => {});
  await writer.close();
  assert.deepEqual(source.stored.get('a').payload, {nodes: {'f1/s2': {owner: 'ann'}}});
  const cold = open(source);
  assert.equal((await cold.use('a', (s, i) => i)).how, 'snapshot');
  await cold.close();
});
