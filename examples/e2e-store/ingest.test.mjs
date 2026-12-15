// Acceptance scenarios of the ingest path and the delta write (#607, ADR 0045 I1, I2, S2), from the host's view: a host that builds a
// revision of its SQLite source through the build buffer, writes it back as rows (`exportRows`), writes only what changed (`diffRows`
// against the stored hashes), and brings a live session to the new revision (`rowsToChange`, then `change`).
//
// The expected rows are never read from the engine or from the code under test:
//  - the graph the generator made (`world.graph`, seeded), edited by hand with the same edits the source store gets;
//  - the delta's size: the number of ids whose resolved row differs between the old and the new generator graph (the engine leaves
//    unresolved edges and edges with no target out of its source graph, so they are not rows);
//  - for the live session: the engine's own export of the new revision, built from scratch.
//
//   node --test examples/e2e-store/ingest.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import {createSession} from '../../packages/engine-client/session.js';
import {openEngine, World} from './host.mjs';
import {GraphStore} from './store.mjs';
import {buildFromStore, readRows, RowStore} from './ingest.mjs';

const engine = await openEngine();
const byId = (a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
const options = {seed: 7, modules: 4, fnsPerModule: 12, hubDegree: 30, tags: 40, properties: true};

// The rows of a graph as one flat record per entity (the columns and the properties together), the resolved ones only.
function flatOfGraph(graph) {
  const ids = new Set(graph.nodes.map(n => n.id));
  return {
    nodes: graph.nodes.map(n => ({...n, parentId: n.parentId ?? null})).sort(byId),
    edges: graph.edges.filter(e => e.target != null && ids.has(e.source) && ids.has(e.target)).sort(byId),
  };
}
function flatOfStore(store) {
  const read = (sql, columns) => store.db.prepare(sql).all().map(({properties, ...r}) => ({...columns(r), ...JSON.parse(properties)})).sort(byId);
  return {
    nodes: read('SELECT id, kind, label, parent, properties FROM entities', ({parent, ...r}) => ({...r, parentId: parent})),
    edges: read('SELECT id, kind, source, target, properties FROM relationships', r => r),
  };
}
// How many ids differ between two flat graphs: added, removed and changed rows.
function differing(before, after) {
  let count = 0;
  for (const side of ['nodes', 'edges']) {
    const was = new Map(before[side].map(r => [r.id, JSON.stringify(Object.entries(r).sort())]));
    const now = new Map(after[side].map(r => [r.id, JSON.stringify(Object.entries(r).sort())]));
    for (const [id, row] of now) if (was.get(id) !== row) count++;
    for (const id of was.keys()) if (!now.has(id)) count++;
  }
  return count;
}

// A session built from the rows of `store`; `body` gets it. The session is closed afterwards unless the body takes it over.
async function built(store, body, init) {
  const session = createSession(engine);
  try {
    const sealed = await buildFromStore(session, store, init);
    assert.equal(sealed.ok, true, JSON.stringify(sealed).slice(0, 300));
    return await body(session);
  } finally { await session.close(); }
}

// The edits of the host to its source, to the store and by hand to the generator graph (the oracle): an add, a removal (the node's
// edges stay in the store as unresolved ones), a property change, a label change and a re-parent.
function edit(world) {
  const {graph, store} = world;
  const fns = graph.nodes.filter(n => n.kind === 'fn' && n.parentId === 'mod00').map(n => n.id);
  const [moved, relabelled, removed] = [fns[1], fns[2], fns[3]];
  const withProperty = graph.nodes.find(n => n.owner !== undefined && n.id !== moved && n.id !== relabelled && n.id !== removed);
  world.insertNode({id: 'n-new', kind: 'fn', label: 'new', parentId: 'mod01'});
  world.insertEdge({id: 'e-new', kind: 'calls', source: 'n-new', target: fns[0]});
  world.insertEdge({id: 'e-new-loop', kind: 'calls', source: 'n-new', target: 'n-new'});
  world.removeNode(removed);
  world.setLabel(relabelled, 'renamed');
  store.setParent(moved, 'mod01');
  graph.nodes.find(n => n.id === moved).parentId = 'mod01';
  store.db.prepare('UPDATE entities SET properties = ? WHERE id = ?').run(JSON.stringify({owner: 'omega'}), withProperty.id);
  graph.nodes.find(n => n.id === withProperty.id).owner = 'omega';
  delete graph.nodes.find(n => n.id === withProperty.id).loc;
  return {moved, relabelled, removed, withProperty: withProperty.id};
}

const scenario = (name, body) => test(name, async () => {
  const world = new World(options);
  const target = new GraphStore();
  try { await body(world, target, new RowStore(target)); } finally { target.close(); world.close(); }
});

scenario('ingest: build from the source rows in batches, seal, write back by pages: the stored rows are the source rows', async (world, target, rows) => {
  await built(world.store, async session => {
    // Batches of 37 and pages of 50: neither is a divisor of the sizes, so the last of each is a partial one.
    const read = await readRows(session, 'exportRows', {}, 50);
    assert.equal(read.ok, true, JSON.stringify(read).slice(0, 300));
    assert.equal(rows.writeDelta(read.rows), read.rows.length);
    assert.ok(read.rows.length > 100);
  }, {batchSize: 37});
  assert.deepEqual(flatOfStore(target), flatOfGraph(world.graph), 'the target equals the generator\'s resolved rows');
  assert.equal(rows.base().rows.length, flatOfGraph(world.graph).nodes.length + flatOfGraph(world.graph).edges.length);
  // The same build in other batch sizes is the same revision: every row hash agrees.
  const hashes = async batchSize => built(world.store, async s => (await readRows(s, 'exportRows')).rows.map(r => r.hash), {batchSize});
  assert.deepEqual(await hashes(5), await hashes(1000));
});

scenario('delta: change the source, build, diff against the stored hashes, write only the delta rows', async (world, target, rows) => {
  const old = flatOfGraph(world.graph);
  await built(world.store, async s => rows.writeDelta((await readRows(s, 'exportRows')).rows));
  assert.deepEqual(flatOfStore(target), old);

  const touched = edit(world);
  const expected = flatOfGraph(world.graph);
  const size = differing(old, expected);
  assert.ok(size >= 8 && size < old.nodes.length / 4, `the delta is small against the source: ${size}`);

  const before = rows.written;
  await built(world.store, async s => {
    const diff = await readRows(s, 'diffRows', {base: rows.base()});
    assert.equal(diff.ok, true, JSON.stringify(diff).slice(0, 300));
    const op = id => diff.rows.find(r => r.id === id)?.op;
    assert.deepEqual([op('n-new'), op('e-new'), op('e-new-loop'), op(touched.removed), op(touched.relabelled), op(touched.moved), op(touched.withProperty)],
      ['add', 'add', 'add', 'remove', 'change', 'change', 'change']);
    assert.equal(rows.writeDelta(diff.rows), size, 'the rows written are the delta, no more');
  });
  assert.equal(rows.written - before, size);
  assert.deepEqual(flatOfStore(target), expected, 'the target equals the new source');
  // Nothing more changed: a diff of the new revision against the new hashes is empty, so a second write writes nothing.
  await built(world.store, async s => assert.deepEqual((await readRows(s, 'diffRows', {base: rows.base()})).rows, []));
});

scenario('live session: rowsToChange brings the session holding the old revision to the new one', async (world, target, rows) => {
  const old = createSession(engine);
  try {
    assert.equal((await buildFromStore(old, world.store)).ok, true);
    rows.writeDelta((await readRows(old, 'exportRows')).rows);
    const staleCursor = (await old.exportRows({limit: 10})).next;
    edit(world);
    await built(world.store, async fresh => {
      const diff = await readRows(fresh, 'diffRows', {base: rows.base()});
      const {ok, change} = await old.rowsToChange({rows: diff.rows});
      assert.equal(ok, true);
      const applied = await old.change({...change, layout: 'defer'});
      assert.equal(applied.ok, true, JSON.stringify(applied).slice(0, 300));
      assert.deepEqual((await readRows(old, 'exportRows')).rows, (await readRows(fresh, 'exportRows')).rows, 'rows and hashes equal the new revision\'s');
      // The refusals the host sees, and what it does: a cursor of the revision before is stale, so it reads again from the start.
      const stale = await old.exportRows({limit: 10, cursor: staleCursor});
      assert.equal(stale.ok, false);
      assert.match(stale.error, /Stale cursor/);
      const late = await old.exportRows({expectedRevision: 0});
      assert.equal(late.ok, false, 'a read pinned to a revision the session left is refused');
      assert.equal((await readRows(old, 'exportRows')).ok, true);
      // The same change again is refused by the session's sequence: the host that lost the answer learns it was applied.
      const again = await old.change({...change, expectedSequence: applied.sequence - 1});
      assert.equal(again.ok, false, 'a change made against a sequence the session left is refused');
    });
    // The store's own side: the delta is written once, and the session and the store hold the same rows.
    rows.writeDelta((await readRows(old, 'diffRows', {base: rows.base()})).rows);
    assert.deepEqual(flatOfStore(target), flatOfGraph(world.graph));
  } finally { await old.close(); }
});

scenario('the build cap refuses with tooLarge, aborts the buffer, and the host builds again with a larger budget', async (world, target, rows) => {
  const session = createSession(engine);
  try {
    const refused = await buildFromStore(session, world.store, {budget: 2000, batchSize: 50});
    assert.equal(refused.ok, false);
    assert.equal(refused.error, 'tooLarge');
    assert.equal(refused.scope, 'build');
    // The buffer is gone (the host aborted it): a read is not refused for an open build, and a new build starts.
    const none = await session.exportRows();
    assert.doesNotMatch(String(none.error), /build/i);
    const sealed = await buildFromStore(session, world.store, {budget: 10_000_000, batchSize: 50});
    assert.equal(sealed.ok, true, JSON.stringify(sealed).slice(0, 300));
    rows.writeDelta((await readRows(session, 'exportRows')).rows);
    assert.deepEqual(flatOfStore(target), flatOfGraph(world.graph));
  } finally { await session.close(); }
});
