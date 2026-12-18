// #838 (ADR 0042 section 5, ADR 0045 S2, provisional): `storeChangesSince` is the storage adapter's feed, not an engine operation: the
// engine has what a host needs to serve it and to apply it, `changesSince` (the change log's groups, `resync` when the log no longer
// holds the history) and `change` (a group, applied only at the sequence before it). This test is the reference for a host: an adapter
// whose feed is made from a writer session's log (the store's revision is the log's sequence here; a real store maps its own), and a
// read session that catches up through the feed and ends equal to a reload (rows, hashes and content). Skipped without `arqlet.wasm`
// (`sh apps/playground/build.sh`). node --test store-changes-since.test.mjs
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {createSession} from './session.js';

const wasm = new URL('./arqlet.wasm', import.meta.url);
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;
const skip = !engine;

const graph = {
  nodes: [
    {id: 'pkg', kind: 'dir', label: 'pkg'},
    ...Array.from({length: 20}, (_, i) => ({id: `f${String(i).padStart(2, '0')}`, kind: 'fn', label: `fn ${i}`, parentId: 'pkg'})),
  ],
  edges: Array.from({length: 20}, (_, i) => ({id: `e${String(i).padStart(2, '0')}`, kind: 'calls', source: `f${String(i).padStart(2, '0')}`, target: `f${String((i + 1) % 20).padStart(2, '0')}`})),
};
const properties = {nodes: {f00: {owner: 'ann', loc: 3}, f05: {owner: 'bob'}}};

/** The adapter's feed (ADR 0042 section 5), over a writer session. `origins` maps a sequence to the requestId that wrote it. */
const storeOver = (writer, origins = new Map()) => ({
  latestRevision: async () => (await writer.content()).sequence,
  async storeChangesSince(_sourceId, revision, {limit = 100} = {}) {
    const log = await writer.changesSince(revision);
    // A revision the log does not hold, or one from the future: the host reads the scope again (`resync`).
    if (!log.ok || log.resync) return {revision: log.sequence ?? revision, resync: true};
    const page = log.changes.slice(0, limit);
    return {
      revision: page.length ? page[page.length - 1].sequence : log.sequence,
      changes: page.map(({sequence, ...change}) => ({revision: sequence, ...(origins.has(sequence) ? {origin: origins.get(sequence)} : {}), change})),
      ...(log.changes.length > limit ? {more: true} : {}),
    };
  },
});

/** The host's catch-up (ADR 0042 section 5): pages until `more` ends, each change applied at the revision the session holds; entries whose origin the host wrote itself are skipped. */
const catchUp = async (reader, store, held, {limit, own = new Set()} = {}) => {
  let revision = held;
  for (;;) {
    const feed = await store.storeChangesSince('s', revision, {limit});
    if (feed.resync) return {resync: true, revision: feed.revision};
    for (const {revision: at, origin, change} of feed.changes ?? []) {
      if (origin === undefined || !own.has(origin)) {
        const applied = await reader.change({...change, expectedSequence: at - 1});
        assert.equal(applied.ok, true, JSON.stringify(applied));
      }
    }
    revision = feed.revision;
    if (!feed.more) return {resync: false, revision};
  }
};

const rowsOf = async session => {
  const rows = [];
  for (let page = await session.exportRows({limit: 7}); ; page = await session.exportRows({limit: 7, cursor: page.next})) {
    assert.equal(page.ok, true, JSON.stringify(page));
    rows.push(...page.rows.map(({kind, id, hash}) => ({kind, id, hash})));
    if (!page.next) return rows;
  }
};
const state = async session => ({rows: await rowsOf(session), content: (({nodes, edges}) => ({nodes, edges}))(await session.content())});

const opened = async () => {
  const writer = createSession(engine, {resident: true});
  assert.equal((await writer.import(graph, {limit: 100})).ok, true);
  await writer.payload({set: properties});
  const base = await writer.exportBinary({content: true});
  const reader = createSession(engine, {resident: true});
  assert.equal((await reader.restoreBinary(base.file)).ok, true);
  return {writer, reader, held: (await writer.content()).sequence};
};

const writes = [
  {patch: {nodes: [{id: 'f20', kind: 'fn', label: 'new', parentId: 'pkg'}], edges: [{id: 'e20', kind: 'calls', source: 'f20', target: 'f00'}]}, payload: {set: {nodes: {f20: {owner: 'cy'}}}}},
  {patch: {changeNodes: [{id: 'f03', label: 'renamed'}], removeEdges: ['e07']}},
  {payload: {set: {nodes: {f00: {loc: 9}}}, unset: {nodes: {f05: ['owner']}}}},
  {patch: {removeNodes: ['f10']}},
];

test('a read session that catches up through the feed equals the reload of the head, in one page and in pages of one', {skip}, async () => {
  for (const limit of [100, 1]) {
    const {writer, reader, held} = await opened();
    try {
      const store = storeOver(writer);
      for (const group of writes) assert.equal((await writer.change(group)).ok, true);
      const feed = await store.storeChangesSince('s', held, {limit: 100});
      assert.equal(feed.changes.length, writes.length);
      assert.deepEqual(feed.changes.map(c => c.revision), feed.changes.map((_, i) => held + i + 1));
      const caught = await catchUp(reader, store, held, {limit});
      assert.deepEqual(caught, {resync: false, revision: held + writes.length});
      const reload = createSession(engine, {resident: true});
      await reload.restoreBinary((await writer.exportBinary({content: true})).file);
      assert.deepEqual(await state(reader), await state(reload), `limit ${limit}`);
      assert.deepEqual(await state(reader), await state(writer));
      await reload.close();
      // Nothing new: an empty feed that names the revision.
      assert.deepEqual(await store.storeChangesSince('s', caught.revision), {revision: caught.revision, changes: []});
    } finally { await writer.close(); await reader.close(); }
  }
});

test('the changes a host wrote itself come back in the feed and are skipped', {skip}, async () => {
  const {writer, reader, held} = await opened();
  try {
    const origins = new Map();
    const store = storeOver(writer, origins);
    // The host commits `writes[0]` through its own session (same group, applied at once), the store records it with its requestId.
    assert.equal((await reader.change({...writes[0], expectedSequence: held})).ok, true);
    assert.equal((await writer.change(writes[0])).ok, true);
    origins.set(held + 1, 'req-1');
    assert.equal((await writer.change(writes[1])).ok, true);
    const caught = await catchUp(reader, store, held + 1, {own: new Set(['req-1'])});
    assert.equal(caught.resync, false);
    assert.deepEqual(await state(reader), await state(writer));
    // Without the skip the own commit would be applied twice: the session refuses it as stale.
    const again = await reader.change({...writes[0], expectedSequence: held});
    assert.equal(again.ok, false);
    assert.match(again.error, /Stale change/);
  } finally { await writer.close(); await reader.close(); }
});

test('history that is gone is `resync`, and the host reloads', {skip}, async () => {
  const {writer, reader, held} = await opened();
  try {
    const store = storeOver(writer);
    // A revision from the future, and a writer that started again (an import clears the log): the feed says to read the scope again.
    assert.equal((await store.storeChangesSince('s', held + 50)).resync, true);
    assert.equal((await writer.import({...graph, nodes: graph.nodes.slice(0, 15), edges: []}, {limit: 100})).ok, true);
    await writer.payload({set: properties});
    for (const group of writes.slice(2, 3)) assert.equal((await writer.change(group)).ok, true);
    const caught = await catchUp(reader, store, held);
    // The import cleared the log: the history from the revision the reader holds is gone, and it reloads the head.
    assert.equal(caught.resync, true);
    assert.equal((await reader.restoreBinary((await writer.exportBinary({content: true})).file)).ok, true);
    assert.deepEqual(await state(reader), await state(writer));
  } finally { await writer.close(); await reader.close(); }
});
