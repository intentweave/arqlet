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

const flatGraph = n => ({nodes: Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'k', label: `n${i}`})),
  edges: Array.from({length: n}, (_, i) => ({id: `e${i}`, kind: 'call', source: `n${i}`, target: `n${(i + 1) % n}`}))});

// A source of revisions and a store of snapshots; `reads` counts what the "database" was asked.
function fakeSource({files = 12, revision = 1, extra = 0, snapshots = true, properties = true, flat = 0} = {}) {
  const state = {revision, files, extra, flat};
  const stored = new Map();
  const reads = {latest: 0, load: 0, props: 0, saved: 0};
  const source = {
    reads, stored, state,
    latestRevision: async () => { reads.latest++; return state.revision; },
    loadRevision: async () => { reads.load++; return {revision: state.revision, graph: state.flat ? flatGraph(state.flat) : graphOf(state.files, state.extra)}; },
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

  // The control: a session imported at revision 1 (laid out at once: a session in the on-demand mode lays out the import of
  // revision 1 only when it is first drawn, #350, after the diff) and moved to revision 2 by diff.
  const live = fakeSource({snapshots: false});
  const control = open(live, {layoutMode: 'immediate'});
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
  // A hierarchical graph over the import limit with a level of detail collapses containers and keeps the whole source graph
  // (84 nodes at limit 20): no `sourceBounded`, so the catch-up is a diff, with and without a stored snapshot (#293).
  const lod = {importLimit: 20, importOptions: {levelOfDetail: {nodes: 20, edges: 60}}};
  const big = fakeSource();
  await precomputed(big, lod);
  assert.equal(big.stored.get('a').snapshot.sourceBounded, undefined);
  assert.ok(big.stored.get('a').snapshot.sourceGraph.nodes.length > 20);
  big.state.revision = 2;
  big.state.extra = 1;
  const over = open(big, lod);
  assert.deepEqual(await over.use('a', (s, i) => ({how: i.how, revision: i.revision})), {how: 'snapshot', revision: 2});
  assert.deepEqual(over.stats().snapshots, {started: 1, diffed: 1, saved: 0, saveFailures: 0, rejected: {}});
  await over.close();
  const plain = fakeSource({snapshots: false});
  const resident = open(plain, lod);
  await resident.use('a', () => {});
  plain.state.revision = 2;
  plain.state.extra = 1;
  assert.equal((await resident.use('a', (s, i) => i)).how, 'diff');
  await resident.close();
});

test('a snapshot of a bounded import carries its whole graph and is continued by diff (#349)', {skip}, async () => {
  // A flat graph of 60 nodes at limit 20: the snapshot's source graph is the 20 nodes kept (`sourceBounded`), and the whole
  // graph is beside it (`fullGraph`).
  const source = fakeSource({flat: 60});
  await precomputed(source, {importLimit: 20});
  const record = source.stored.get('a');
  assert.equal(record.snapshot.sourceBounded, 60);
  assert.equal(record.snapshot.sourceGraph.nodes.length, 20);
  assert.equal(record.snapshot.fullGraph.nodes.length, 60);
  // Current: the snapshot is used as it is.
  const same = open(source, {importLimit: 20});
  assert.equal((await same.use('a', (s, i) => i)).how, 'snapshot');
  await same.close();
  // A newer revision of 15 nodes: the snapshot is brought there by diff against the whole graph.
  source.state.flat = 15;
  source.state.revision = 2;
  const newer = open(source, {importLimit: 20});
  const info = await newer.use('a', (s, i) => i);
  assert.deepEqual([info.how, info.revision], ['snapshot', 2]);
  assert.equal(newer.stats().snapshots.diffed, 1);
  assert.equal((await newer.use('a', s => s.exportSnapshot())).fullGraph.nodes.length, 15, 'the whole graph is the new revision');
  await newer.close();
  // A stored snapshot of an engine before #349 has only the selection: it is never continued by diff.
  const old = fakeSource({flat: 60});
  await precomputed(old, {importLimit: 20});
  delete old.stored.get('a').snapshot.fullGraph;
  old.state.flat = 15;
  old.state.revision = 2;
  const earlier = open(old, {importLimit: 20});
  const loaded = await earlier.use('a', (s, i) => i);
  assert.deepEqual([loaded.how, loaded.revision], ['load', 2]);
  assert.deepEqual(earlier.stats().snapshots.rejected, {bounded: 1});
  assert.equal((await earlier.use('a', s => s.exportSnapshot())).sourceGraph.nodes.length, 15);
  await earlier.close();
  // A resident session that imported the graph keeps it whole: the engine takes the diff.
  const live = fakeSource({flat: 60, snapshots: false});
  const resident = open(live, {importLimit: 20});
  await resident.use('a', () => {});
  live.state.flat = 15;
  live.state.revision = 2;
  assert.equal((await resident.use('a', (s, i) => i)).how, 'diff');
  await resident.close();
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

test('a payload source: the content and the log number survive a save after a diff, and a warm start equals the saver', {skip}, async () => {
  const source = fakeSource({properties: false});
  const payloadAt = rev => ({nodes: {'f1/s2': {owner: `ann@${rev}`}, 'f2/s1': {owner: `bob@${rev}`}}});
  source.loadRevision = async () => { source.reads.load++; return {revision: source.state.revision, graph: graphOf(12, source.state.extra), payload: payloadAt(source.state.revision)}; };
  const writer = open(source);
  await writer.use('a', () => {});
  source.state.revision = 2;
  source.state.extra = 1;
  assert.equal((await writer.use('a', (s, i) => i)).how, 'diff');
  assert.equal(await writer.saveSnapshot('a'), true);
  const saved = source.stored.get('a');
  assert.equal(saved.revision, 2);
  assert.equal(saved.content.nodes['f1/s2'].owner, 'ann@2');
  assert.equal(typeof saved.sequence, 'number');
  const expected = await writer.use('a', s => s.content(), {refresh: 'never'});
  await writer.close();
  const cold = open(source);
  assert.equal((await cold.use('a', (s, i) => i)).how, 'snapshot');
  assert.deepEqual(await cold.use('a', s => s.content(), {refresh: 'never'}), expected);
  await cold.close();
});

test('a loadProperties source restores its loaded properties, marks and log number', {skip}, async () => {
  const source = fakeSource();
  const writer = open(source);
  await writer.properties('a', {nodes: ['f1/s2']}, ['owner']);
  await writer.saveSnapshot('a');
  const expected = await writer.use('a', s => s.content(), {refresh: 'never'});
  assert.equal(expected.nodes['f1/s2'].owner, '' + 'f1/s2.owner@1');
  await writer.close();
  const cold = open(source);
  assert.deepEqual(await cold.use('a', s => s.content()), expected);
  await cold.close();
});

test('session.load on a resident session sends its snapshot, and restore carries content and sequence', {skip}, async () => {
  const {createSession} = await import('./session.js');
  const a = createSession(engine, {resident: true});
  await a.import(graphOf(6), {limit: 100});
  await a.payload({set: {nodes: {'f0/s1': {owner: 'x'}}}});
  const snapshot = await a.exportSnapshot();
  const content = await a.content();
  const b = createSession(engine, {resident: true});
  const loaded = await b.load(snapshot);
  assert.equal(loaded.ok, true, loaded.error);
  assert.equal(JSON.stringify(await b.exportSnapshot()), JSON.stringify(snapshot));
  const {ok, sequence, ...held} = content;
  const c = createSession(engine, {resident: true});
  assert.equal((await c.restore(snapshot, {content: held, sequence})).ok, true);
  assert.deepEqual(await c.content(), content);
  for (const x of [a, b, c]) await x.close();
});

test('a bounded record stored before #826 (the digest of the selection) is refused with the reason digest and imported', {skip}, async () => {
  const {createSession} = await import('./session.js');
  const source = fakeSource({flat: 60});
  await precomputed(source, {importLimit: 20});
  const record = source.stored.get('a');
  // The digest an earlier engine gave: of the selection (the snapshot without what says it is bounded).
  const {fullGraph: _whole, sourceBounded: _bounded, ...selection} = record.snapshot;
  const old = createSession(engine, {resident: true});
  assert.equal((await old.restore(selection)).ok, true);
  const legacy = (await old.apply({op: 'digest'})).digest;
  assert.notEqual(legacy, record.digest, 'the digest of a bounded import is now the whole graph\'s');
  record.digest = legacy;
  const cache = open(source, {importLimit: 20});
  assert.equal((await cache.use('a', (s, i) => i)).how, 'load');
  assert.deepEqual(cache.stats().snapshots.rejected, {digest: 1});
  await cache.close();
  // A record made now has the same digest at another limit.
  const other = fakeSource({flat: 60});
  await precomputed(other, {importLimit: 50});
  const again = fakeSource({flat: 60});
  await precomputed(again, {importLimit: 20});
  assert.equal(again.stored.get('a').digest, other.stored.get('a').digest);
});
