// Warm start of the source cache from the binary file as a record, and from a file made with the layout pending (provisional, #827),
// on the real WASM engine, with a fake source and an in-memory snapshot store. node --test warm-start-binary.test.mjs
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

// `files` files with 6 symbols each in a ring (more nodes than the view limit below), calls between neighbours; `extra` adds symbols.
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

const importLimit = 20;

function fakeSource({files = 12, revision = 1, extra = 0} = {}) {
  const state = {revision, files, extra};
  const stored = new Map();
  const reads = {load: 0, saved: 0};
  return {
    reads, stored, state,
    latestRevision: async () => state.revision,
    loadRevision: async () => { reads.load++; return {revision: state.revision, graph: graphOf(state.files, state.extra)}; },
    loadProperties: async (id, rev, ids, keys) => ({nodes: Object.fromEntries(ids.nodes.map(n => [n, Object.fromEntries((keys ?? ['owner']).map(k => [k, `${n}.${k}@${rev}`]))]))}),
    loadSnapshot: async id => { const r = stored.get(id); return r === undefined ? null : structuredClone(r); },
    saveSnapshot: async (id, record) => { reads.saved++; stored.set(id, structuredClone(record)); },
  };
}

const open = (source, options = {}) => createSourceCache({source, engine, importLimit, ...options});
// What a host compares: the snapshot's JSON, the scene, a search and the scene after one more change.
const answers = (cache, id) => cache.use(id, async session => {
  const snapshot = JSON.stringify(await session.exportSnapshot());
  const scene = JSON.stringify(await session.scene());
  const found = JSON.stringify(await session.find('s1', {limit: 5}));
  const opened = session.snapshot.collapsedIds.length ? await session.toggle(session.snapshot.collapsedIds[0]) : null;
  return {snapshot, scene, found, afterToggle: JSON.stringify(opened?.ok ? await session.scene() : null)};
}, {refresh: 'never'});

// The writer imports (the layout stays pending, the cache's default mode) and stores a record of `format`.
async function written(snapshotFormat) {
  const source = fakeSource();
  const writer = open(source, {saveSnapshotAfterImport: true, snapshotFormat});
  const pendingAtSave = await writer.use('a', session => session.snapshot.layoutPending === true);
  assert.equal(source.reads.saved, 1);
  const reference = await answers(writer, 'a');
  await writer.close();
  return {source, reference, record: source.stored.get('a'), pendingAtSave};
}

test('the record of the binary file is accepted and answers as the JSON record does', {skip}, async () => {
  const json = await written('json');
  const binary = await written('binary');
  assert.ok(binary.record.binary instanceof Uint8Array && binary.record.snapshot === undefined);
  assert.equal(binary.record.digest, json.record.digest);
  assert.ok(binary.record.bytes > 0);
  assert.deepEqual(binary.reference, json.reference);

  for (const {source, reference} of [json, binary]) {
    const cold = open(source);
    assert.deepEqual(await cold.use('a', (s, i) => i), {revision: 1, how: 'snapshot'});
    assert.equal(source.reads.load, 1, 'the graph is not read again');
    assert.deepEqual(cold.stats().snapshots.rejected, {});
    assert.deepEqual(await answers(cold, 'a'), reference);
    await cold.close();
  }
});

test('a record of a file made with the layout pending is written without laying it out, and read as one that was', {skip}, async () => {
  const json = await written('json');
  const pending = await written('pending');
  assert.equal(pending.pendingAtSave, true, 'the session was layout-pending when the record was made');
  assert.ok(pending.record.binary instanceof Uint8Array);
  assert.equal(pending.record.bytes, undefined, 'the size once laid out is not known');
  assert.equal(pending.record.digest, json.record.digest);
  assert.deepEqual(pending.reference, json.reference);

  const cold = open(pending.source);
  const laidOut = await cold.use('a', session => session.snapshot.layoutPending === true);
  assert.equal(laidOut, true, 'the loaded session lays out on first use');
  assert.deepEqual(cold.stats().snapshots.rejected, {});
  assert.equal(cold.stats().snapshots.started, 1);
  assert.deepEqual(await answers(cold, 'a'), json.reference);
  await cold.close();
});

test('a newer revision is applied to a loaded file by diff, with the same reads as from the JSON record', {skip}, async () => {
  const results = {};
  for (const format of ['json', 'binary', 'pending']) {
    const {source} = await written(format);
    source.state.revision = 2;
    source.state.extra = 2;
    const cold = open(source);
    assert.deepEqual(await cold.use('a', (s, i) => i), {revision: 2, how: 'snapshot'}, format);
    assert.equal(cold.stats().snapshots.diffed, 1, format);
    results[format] = await answers(cold, 'a');
    await cold.close();
  }
  assert.deepEqual(results.binary, results.json);
  assert.deepEqual(results.pending, results.json);
});

test('a file the engine refuses, or one made with other options, is imported instead', {skip}, async () => {
  const {source} = await written('binary');
  source.stored.get('a').binary = new Uint8Array([1, 2, 3]);
  const damaged = open(source);
  assert.equal((await damaged.use('a', (s, i) => i)).how, 'load');
  assert.deepEqual(damaged.stats().snapshots.rejected, {invalid: 1});
  await damaged.close();

  const other = await written('binary');
  const cache = open(other.source, {importLimit: 30});
  assert.equal((await cache.use('a', (s, i) => i)).how, 'load');
  assert.deepEqual(cache.stats().snapshots.rejected, {options: 1});
  await cache.close();

  const wrongDigest = await written('pending');
  wrongDigest.source.stored.get('a').digest = 'not-the-digest';
  const checked = open(wrongDigest.source);
  assert.equal((await checked.use('a', (s, i) => i)).how, 'load');
  assert.deepEqual(checked.stats().snapshots.rejected, {digest: 1});
  await checked.close();
});

import {createSession} from './session.js';

// The WASM engine with sessions that can be evicted (the handle answers as the engine does for a session it does not have).
function evictable() {
  const handles = [];
  const wrapped = request => engine(request);
  wrapped.openSession = () => {
    const inner = engine.openSession();
    const handle = {run: r => inner.run(r), runFramed: (r, b) => inner.runFramed(r, b), close: () => inner.close(), columns: inner.columns};
    handles.push(handle);
    return handle;
  };
  wrapped.evict = () => { for (const h of handles) h.close(); };
  return wrapped;
}

test('a session restored from a binary file is recovered after an eviction, with the edits made since', {skip}, async () => {
  const writer = createSession(engine, {resident: true});
  await writer.layoutMode('onDemand');
  await writer.import(graphOf(12), {limit: importLimit, options: {levelOfDetail: {nodes: importLimit}}, layout: 'defer'});
  const file = (await writer.exportBinary({layout: 'pending'})).file;
  await writer.close();
  const edit = {nodes: [{id: 'f0/added', kind: 'symbol', label: 'added', parentId: 'f0'}], edges: [{id: 'f0/adde', kind: 'call', source: 'f0/added', target: 'f0/s1'}]};
  const run = async evictIt => {
    const eng = evictable();
    const session = createSession(eng, {resident: true, recovery: {}});
    assert.equal((await session.restoreBinary(file)).ok, true);
    assert.equal((await session.patch(edit)).ok, true);
    if (evictIt) eng.evict();
    const scene = JSON.stringify([await session.exportSnapshot(), await session.find('added', {limit: 5})]);
    return {scene, recoveries: session.recovery.recoveries};
  };
  const plain = await run(false);
  const recovered = await run(true);
  assert.equal(recovered.recoveries, 1);
  assert.equal(recovered.scene, plain.scene);
  assert.ok(recovered.scene.includes('f0/added'));
});

test('the cache refuses a file that the engine says was made with another view limit than the record names', {skip}, async () => {
  for (const format of ['binary', 'pending']) {
    const {source} = await written(format);
    source.stored.get('a').limit = 30; // the record claims the limit the cache imports with; the file was made with 20
    const cache = open(source, {importLimit: 30});
    assert.equal((await cache.use('a', (s, i) => i)).how, 'load', format);
    assert.deepEqual(cache.stats().snapshots.rejected, {options: 1}, format);
    await cache.close();
  }
});

test('an overview on a session loaded from a binary file needs no graph and answers as one sent the graph (#905)', {skip}, async () => {
  const graph = graphOf(12);
  const writer = engine.openSession();
  assert.ok(writer.run({op: 'import', graph, limit: 1000, scene: false}).ok);
  const file = writer.runFramed({op: 'export', format: 'binary'}).bytes;
  writer.close();
  const reader = engine.openSession();
  assert.ok(reader.runFramed({op: 'load', bytes: true, scene: false}, file).answer.ok);
  const fromFile = JSON.stringify(reader.run({op: 'overview'}));
  reader.close();
  const sent = engine.openSession();
  const reference = JSON.stringify(sent.run({op: 'overview', graph}));
  sent.close();
  assert.ok(JSON.parse(fromFile).ok, fromFile.slice(0, 200));
  assert.equal(fromFile, reference);
});

test('a source opened from a binary record with lenses answers as one opened from the graph, and refuses a lean record (#905)', {skip}, async () => {
  const graph = graphOf(12);
  const lenses = {by: {groups: Object.fromEntries(graph.nodes.filter(n => n.parentId).map((n, i) => [n.id, [`g${i % 4}`]]))}};
  const writer = engine.openSession();
  assert.ok(writer.run({op: 'import', graph, limit: 1000, scene: false}).ok);
  const file = writer.runFramed({op: 'export', format: 'binary'}).bytes;
  const lean = writer.runFramed({op: 'export', format: 'binary', omitSource: true}).bytes;
  writer.close();
  const answersOf = source => {
    const view = source.openView({lens: 'by'});
    return JSON.stringify({info: source.info, opened: view.opened, overview: view.overview({options: {communities: 0}}), plain: source.openView({limit: 20}).opened});
  };
  const fromGraph = engine.openSource(graph, {lenses});
  const fromRecord = engine.openSource(null, {lenses, record: file});
  assert.equal(answersOf(fromRecord), answersOf(fromGraph));
  assert.ok(JSON.parse(answersOf(fromRecord)).overview.ok);
  const fromBuffer = engine.openSource(null, {lenses, record: file.slice().buffer});
  assert.equal(answersOf(fromBuffer), answersOf(fromGraph));
  fromBuffer.close();
  assert.throws(() => engine.openSource(null, {record: 'bytes'}), /Uint8Array or an ArrayBuffer/);
  assert.throws(() => engine.openSource(null, {record: lean}), /sourceDigest/);
  assert.throws(() => engine.openSource(graph, {record: file}), /not both/);
  fromGraph.close();
  fromRecord.close();
});
