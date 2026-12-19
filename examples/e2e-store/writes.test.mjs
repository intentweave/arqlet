// Acceptance scenarios of the write path (#607, ADR 0042 section 5, ADR 0043 "writes"), from the host's view: a host that commits a change to
// the store (`writes.mjs`: one transaction, one revision, `expectedRevision`, `requestId`) and brings its scope session to the new
// revision with `refreshScope`. The scope session itself refuses graph edits (ADR 0043), so the store is the only way in.
//
// The expected state is never read from the writer:
//  - the structure: the same patch given to a session over the WHOLE graph (`session.patch`), whose graph is what the store's rows must equal;
//  - the scope: the independent walk of `oracle.mjs` over that graph;
//  - facts stated by hand (a node is gone, an edge is there, the revision moved by one).
//
//   node --test examples/e2e-store/writes.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import {createSession} from '../../packages/engine-client/session.js';
import {openEngine, World, Pair, demandOfScene} from './host.mjs';
import {createWriter} from './writes.mjs';
import {expectedScope, assertScope} from './oracle.mjs';

const engine = await openEngine();
const openEnds = {options: {appearance: {openEnds: 'unresolved'}}};
const byId = (a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);

// The graph the engine gives after `patch` on a session over `graph`: the independent expectation of a change's structure.
async function patchedByEngine(graph, patch) {
  const session = createSession(engine);
  try {
    // The engine imports resolved edges only (an edge with no target or a missing end is excluded before selection).
    const ids = new Set(graph.nodes.map(n => n.id));
    const resolved = {nodes: graph.nodes, edges: graph.edges.filter(e => e.target != null && ids.has(e.target) && ids.has(e.source))};
    const imported = await session.import(structuredClone(resolved));
    assert.equal(imported.ok, true, JSON.stringify(imported).slice(0, 300));
    const answer = await session.patch(structuredClone(patch));
    assert.equal(answer.ok, true, JSON.stringify(answer).slice(0, 300));
    const snapshot = await session.exportSnapshot();
    return snapshot.sourceGraph ?? snapshot.graph;
  } finally { await session.close(); }
}

// The store's rows as the engine's graph: nodes and the edges that resolve (the engine leaves unresolved edges out of a graph).
function dump(world) {
  const {db} = world.store;
  const nodes = db.prepare('SELECT id, kind, label, parent FROM entities').all().map(r => ({id: r.id, kind: r.kind, label: r.label, parentId: r.parent})).sort(byId);
  const ids = new Set(nodes.map(n => n.id));
  const edges = db.prepare('SELECT id, kind, source, target FROM relationships').all().filter(r => r.target !== null && ids.has(r.source) && ids.has(r.target)).sort(byId);
  return {nodes, edges: edges.map(r => ({id: r.id, kind: r.kind, source: r.source, target: r.target}))};
}
const normal = graph => ({
  nodes: graph.nodes.map(n => ({id: n.id, kind: n.kind, label: n.label, parentId: n.parentId ?? null})).sort(byId),
  edges: graph.edges.map(e => ({id: e.id, kind: e.kind, source: e.source, target: e.target})).sort(byId),
});

// A host that writes: `commit` goes to the store, and on success the graph held beside it (what the oracle reads) takes the engine's result
// of the same patch (and the payload by hand: the engine's graph carries no properties).
class Host {
  constructor(world) { this.world = world; this.writer = createWriter(world.store); this.n = 0; }
  async mirror(change) {
    const before = this.world.graph;
    const graph = await patchedByEngine(before, change.patch ?? {});
    // The unresolved edges the engine never saw stay, unless the patch removed them or their source.
    const ids = new Set(before.nodes.map(n => n.id));
    const nodes = new Set(graph.nodes.map(n => n.id));
    const removed = new Set(change.patch?.removeEdges ?? []);
    const unresolved = before.edges.filter(e => !(e.target != null && ids.has(e.target) && ids.has(e.source)) && !removed.has(e.id) && (nodes.has(e.source) || !ids.has(e.source)));
    this.world.graph = {nodes: graph.nodes.map(n => ({...n})), edges: [...graph.edges.map(e => ({...e})), ...unresolved]};
    for (const side of ['nodes', 'edges']) {
      for (const [id, set] of Object.entries(change.payload?.set?.[side] ?? {})) Object.assign(this.world.graph[side].find(e => e.id === id), set);
      for (const [id, keys] of Object.entries(change.payload?.unset?.[side] ?? {})) for (const k of keys) delete this.world.graph[side].find(e => e.id === id)[k];
    }
  }
  async commit(change, {expectedRevision = this.world.revision(), requestId = `req-${++this.n}`} = {}) {
    const result = this.writer.commit(change, {expectedRevision, requestId});
    if (result.ok && !result.replayed && !result.unchanged) await this.mirror(change);
    return result;
  }
}

const scenario = (name, body, options) => test(name, async () => {
  const world = new World(options);
  const pair = await Pair.open(engine, world);
  try { await body(world, pair, new Host(world)); } finally { await pair.close(); world.close(); }
});

async function assertOracle(world, pair, scope, answer, label) {
  assert.equal(answer.ok, true, `${label}: ${JSON.stringify(answer).slice(0, 200)}`);
  const exported = await pair.exportStore();
  assertScope(expectedScope(world.graph, scope), {graph: exported.sourceGraph, boundary: answer.boundary, boundaryCounts: answer.boundaryCounts, stubs: answer.stubs}, label);
}

// A node with at least two resolved edges and no children, and its scope of one hop.
function start(world) {
  const parents = new Set(world.graph.nodes.map(n => n.parentId));
  const anchor = world.graph.nodes.find(n => !parents.has(n.id) && world.graph.edges.filter(e => e.target !== null && (e.source === n.id || e.target === n.id) && e.source !== e.target).length >= 2).id;
  return {anchor, scope: {kind: 'neighbourhood', anchors: [anchor], hops: 1}};
}

scenario('a commit equals the same patch on the whole graph, and is one revision', async (world, pair, host) => {
  const g = world.graph;
  const container = 'mod01';
  const [fa, fb] = g.nodes.filter(n => n.parentId === 'mod00' && n.kind === 'fn').map(n => n.id);
  const outside = e => e.target !== null && ![e.source, e.target].some(id => id.startsWith('mod01'));
  const removedEdge = g.edges.find(e => outside(e) && e.source !== fa).id;
  const moved = g.edges.find(e => outside(e) && e.source === fa && e.target !== fa && e.id !== removedEdge);
  const patch = {
    changeNodes: [{id: fa, label: 'renamed'}, {id: fb, parentId: 'mod02'}],
    changeEdges: moved ? [{id: moved.id, target: fb}] : [],
    removeEdges: [removedEdge],
    removeNodes: [container],
    nodes: [{id: 'n-new', kind: 'fn', label: 'new', parentId: 'mod00'}],
    edges: [{id: 'e-new', kind: 'calls', source: 'n-new', target: fa}, {id: 'e-new-loop', kind: 'calls', source: 'n-new', target: 'n-new'}],
  };
  const expected = normal(await patchedByEngine(g, patch));
  const before = world.revision();
  const result = await host.commit({patch});
  assert.deepEqual(result, {ok: true, revision: before + 1}, 'many rows, one revision');
  assert.equal(world.revision(), before + 1);
  assert.deepEqual(dump(world), expected, 'the store\'s rows equal the engine\'s graph after the same patch');
  // By hand: the container and its subtree are gone with every edge that named them; the new node and its self-loop are there.
  const rows = dump(world);
  assert.ok(!rows.nodes.some(n => n.id === container || n.id.startsWith('mod01/')));
  assert.ok(!rows.edges.some(e => e.source.startsWith('mod01') || e.target.startsWith('mod01')));
  assert.ok(rows.edges.some(e => e.id === 'e-new-loop' && e.source === e.target));
  assert.ok(!rows.edges.some(e => e.id === removedEdge));
});

scenario('write-through: commit, then refreshScope gives the oracle\'s scope; the scope session refuses edits itself', async (world, pair, host) => {
  const {anchor, scope} = start(world);
  const {store: opened} = await pair.open(scope, openEnds);
  await assertOracle(world, pair, scope, opened, 'before the commit');
  const neighbour = expectedScope(world.graph, scope).members.find(id => id !== anchor);

  // The engine's own door is shut: a patch on the scope session is refused and nothing changes.
  const snapshot = await pair.exportStore();
  const direct = await pair.store.patch({nodes: [{id: 'n-direct', kind: 'fn', label: 'direct'}]});
  assert.equal(direct.ok, false, 'a scope session refuses a patch');
  assert.deepEqual(await pair.exportStore(), snapshot);

  const before = world.revision();
  const result = await host.commit({patch: {
    nodes: [{id: 'n-written', kind: 'fn', label: 'written', parentId: null}],
    edges: [{id: 'e-written', kind: 'calls', source: anchor, target: 'n-written'}],
    changeNodes: [{id: neighbour, label: 'written label'}],
  }});
  assert.deepEqual(result, {ok: true, revision: before + 1});

  // A host that knows the store moved gets `stale` from the session until it refreshes.
  const stale = await pair.store.expandScopeWith({moreHops: 1}, world.storeLoader(), {storeRevision: world.revision()});
  assert.equal(stale.ok, false);
  assert.equal(stale.error, 'stale');

  const {store: refreshed} = await pair.refresh();
  assert.equal(refreshed.ok, true, JSON.stringify(refreshed).slice(0, 300));
  assert.deepEqual([refreshed.refreshed, refreshed.changed, refreshed.previousStoreRevision, refreshed.storeRevision], [true, true, before, before + 1]);
  await assertOracle(world, pair, scope, refreshed, 'after the commit');
  const labels = new Map((await pair.exportStore()).sourceGraph.nodes.map(n => [n.id, n.label]));
  assert.equal(labels.get('n-written'), 'written');
  assert.equal(labels.get(neighbour), 'written label');
  assert.ok(expectedScope(world.graph, scope).edges.includes('e-written'));
});

scenario('a commit outside the scope moves only the revision the session reads at', async (world, pair, host) => {
  const {scope} = start(world);
  await pair.open(scope, openEnds);
  const members = new Set(expectedScope(world.graph, scope).members);
  const far = world.graph.nodes.find(n => !members.has(n.id) && n.parentId === 'mod05' && n.kind === 'fn').id;
  const before = await pair.exportStore();
  assert.equal((await host.commit({patch: {changeNodes: [{id: far, label: 'far away'}]}})).ok, true);
  const {store: refreshed} = await pair.refresh();
  assert.equal(refreshed.ok, true);
  assert.equal(refreshed.changed, false);
  assert.equal(refreshed.storeRevision, world.revision());
  assert.deepEqual((await pair.exportStore()).sourceGraph, before.sourceGraph);
  await assertOracle(world, pair, scope, refreshed, 'outside');
});

scenario('two writers: the second is refused as a conflict, nothing changes, and it succeeds after reading again', async (world, pair, host) => {
  const {anchor, scope} = start(world);
  await pair.open(scope, openEnds);
  const read = world.revision(); // both writers read here
  const a = await host.commit({patch: {nodes: [{id: 'n-a', kind: 'fn', label: 'a'}], edges: [{id: 'e-a', kind: 'calls', source: anchor, target: 'n-a'}]}}, {expectedRevision: read});
  assert.deepEqual(a, {ok: true, revision: read + 1});
  const rows = dump(world);
  const b = await host.commit({patch: {nodes: [{id: 'n-b', kind: 'fn', label: 'b'}]}}, {expectedRevision: read});
  assert.deepEqual(b, {ok: false, reason: 'conflict', current: read + 1});
  assert.deepEqual(dump(world), rows, 'a refused commit writes nothing');
  assert.equal(world.revision(), read + 1);
  // The writer refreshes its scope, describes the change again and commits at the new revision.
  const {store: refreshed} = await pair.refresh();
  await assertOracle(world, pair, scope, refreshed, 'after the first writer');
  const again = await host.commit({patch: {nodes: [{id: 'n-b', kind: 'fn', label: 'b'}], edges: [{id: 'e-b', kind: 'calls', source: anchor, target: 'n-b'}]}}, {expectedRevision: refreshed.storeRevision});
  assert.deepEqual(again, {ok: true, revision: read + 2});
  const {store: last} = await pair.refresh();
  await assertOracle(world, pair, scope, last, 'after the second writer');
  const edges = expectedScope(world.graph, scope).edges;
  assert.ok(edges.includes('e-a') && edges.includes('e-b'));
});

scenario('a store constraint rejects the whole change: nothing is written, the revision stays', async (world, pair, host) => {
  const rows = dump(world);
  const before = world.revision();
  const bad = [
    [{nodes: [{id: 'n-ok', kind: 'fn', label: 'ok'}, {id: 'app', kind: 'fn', label: 'duplicate'}]}, 'app'],
    [{changeNodes: [{id: 'n-nowhere', label: 'x'}]}, 'n-nowhere'],
    [{changeNodes: [{id: 'mod00', parentId: 'mod00/f000'}]}, 'mod00'],
    [{removeEdges: ['e-nowhere']}, 'e-nowhere'],
    [{nodes: [{id: 'n-orphan', kind: 'fn', label: 'o', parentId: 'nobody'}]}, 'n-orphan'],
  ];
  for (const [patch, id] of bad) {
    const result = await host.commit({patch});
    assert.equal(result.ok, false);
    assert.equal(result.reason, 'rejected');
    assert.ok(result.violations.some(v => v.id === id), JSON.stringify(result));
    assert.equal(world.revision(), before);
    assert.deepEqual(dump(world), rows);
  }
  // The first change had a valid part: it is not applied either (all or nothing).
  assert.ok(!dump(world).nodes.some(n => n.id === 'n-ok'));
});

scenario('a lost answer: the retry with the same requestId does not write twice, and commitStatus tells', async (world, pair, host) => {
  const {anchor, scope} = start(world);
  await pair.open(scope, openEnds);
  const change = {patch: {nodes: [{id: 'n-once', kind: 'fn', label: 'once'}], edges: [{id: 'e-once', kind: 'calls', source: anchor, target: 'n-once'}]}};
  const before = world.revision();
  // The commit happens, the answer is lost (the host's call timed out: unknownOutcome, not refused).
  assert.equal(host.writer.commit(change, {expectedRevision: before, requestId: 'req-lost'}).ok, true);
  await host.mirror(change);
  assert.deepEqual(host.writer.commitStatus('req-never-sent'), {known: false});
  assert.deepEqual(host.writer.commitStatus('req-lost'), {known: true, revision: before + 1});
  // The retry carries the old expectedRevision: it is the same request, so it is answered from the record, not as a conflict.
  const rows = dump(world);
  assert.deepEqual(host.writer.commit(change, {expectedRevision: before, requestId: 'req-lost'}), {ok: true, revision: before + 1, replayed: true});
  assert.equal(world.revision(), before + 1);
  assert.deepEqual(dump(world), rows);
  // Another request at the old revision is a conflict, as it should be.
  assert.equal(host.writer.commit(change, {expectedRevision: before, requestId: 'req-other'}).reason, 'conflict');
  const {store: refreshed} = await pair.refresh();
  await assertOracle(world, pair, scope, refreshed, 'after the retry');
});

scenario('a change that writes no row moves no revision', async (world, pair, host) => {
  const before = world.revision();
  assert.deepEqual(await host.commit({patch: {}}), {ok: true, revision: before, unchanged: true});
  assert.equal(world.revision(), before);
});

scenario('a property change commits as JSON; the scope session loads it after a refresh', async (world, pair, host) => {
  const fn = world.graph.nodes.filter(n => n.kind === 'fn' && n.owner !== undefined && n.loc !== undefined);
  assert.ok(fn.length >= 2, 'the generator gave owners');
  const edge = world.graph.edges.find(e => e.kind === 'calls' && e.since !== undefined && e.target !== null);
  const anchor = edge.source;
  const scope = {kind: 'neighbourhood', anchors: [anchor], hops: 1};
  const FIELDS = {nodes: {fn: ['owner', 'loc']}, edges: {calls: ['since']}};
  const session = createSession(engine);
  try {
    const opened = await session.openScopeWith(scope, world.storeLoader(), {revision: world.revision(), fields: FIELDS, payloadBudget: 1 << 20});
    assert.equal(opened.ok, true, JSON.stringify(opened).slice(0, 300));
    const before = world.revision();
    const change = {payload: {set: {nodes: {[anchor]: {owner: 'omega'}}, edges: {[edge.id]: {since: 1999}}}, unset: {nodes: {[anchor]: ['loc']}}}};
    assert.deepEqual(await host.commit(change), {ok: true, revision: before + 1});
    const props = id => JSON.parse(world.store.db.prepare('SELECT properties FROM entities WHERE id = ?').get(id).properties);
    assert.equal(props(anchor).owner, 'omega');
    assert.equal('loc' in props(anchor), false);
    // A reserved key is the model's: refused as a violation, nothing written.
    const reserved = await host.commit({payload: {set: {edges: {[edge.id]: {weight: 3}}}}});
    assert.deepEqual([reserved.ok, reserved.reason], [false, 'rejected']);
    assert.equal(world.revision(), before + 1);
    const refreshed = await session.refreshScopeWith(world.revision(), undefined, world.storeLoader(), {fields: FIELDS});
    assert.equal(refreshed.ok, true, JSON.stringify(refreshed).slice(0, 300));
    // The fields load at the new revision, from SQL; the expected values are what the commit set.
    let scene;
    for (let round = 0; round < 6; round++) {
      scene = await session.scene({fields: FIELDS});
      const demand = demandOfScene(scene, round);
      if (!demand) break;
      const answer = world.servePayload(demand, {revision: world.revision()});
      assert.equal((await session.payload({set: answer.set, loaded: answer.loaded})).ok, true);
    }
    assert.equal(demandOfScene(scene, 0), null, 'the fields finished loading');
    const shown = scene.nodes.find(n => n.id === anchor).fields.values;
    assert.equal(shown.owner, 'omega');
    assert.equal(shown.loc, null, 'a key unset in the store is null and loaded');
    assert.equal(scene.routes.find(r => r.id === edge.id).fields.values.since, 1999);
  } finally { await session.close(); }
}, {properties: true});

// ADR 0043 "writes through a partial session": every element a change touches must be a member or a stub of the part, or the change is
// refused before `commit` and nothing is written. The allowed set is the oracle's (members and far ends of the cut), the touched ids are stated by hand.
scenario('a change that touches an element outside the part is refused before it is applied; inside it commits', async (world, pair, host) => {
  const {anchor, scope} = start(world);
  const expected = expectedScope(world.graph, scope);
  const within = new Set([...expected.members, ...expected.stubs]);
  const inside = new Set(world.graph.nodes.map(n => n.id).filter(id => !within.has(id)));
  const [far, far2] = [...inside].filter(id => world.graph.nodes.find(n => n.id === id).kind === 'fn');
  const member = expected.members.find(id => id !== anchor);
  const memberEdge = expected.edges[0];
  const rows = dump(world);
  const before = world.revision();
  const refused = [
    [{patch: {changeNodes: [{id: far, label: 'x'}]}}, [far]],
    [{patch: {nodes: [{id: 'n-new', kind: 'fn', label: 'n'}], edges: [{id: 'e-out', kind: 'calls', source: member, target: far}]}}, [far]],
    [{patch: {changeEdges: [{id: memberEdge, target: far}]}}, [far]],
    // A move touches the old parent too (read from the graph).
    [{patch: {changeNodes: [{id: member, parentId: far2}]}}, [far2, world.graph.nodes.find(n => n.id === member).parentId].filter(id => id && !within.has(id)).sort()],
    [{payload: {set: {nodes: {[far]: {owner: 'x'}}}}}, [far]],
    // A removal touches the node, its subtree and the other end of every edge that goes with it (read here from the graph, not from the writer).
    [{patch: {removeNodes: [far, far2]}}, [...new Set([far, far2, ...[far, far2].map(id => world.graph.nodes.find(n => n.id === id).parentId), ...world.graph.edges.filter(e => [far, far2].includes(e.source) || [far, far2].includes(e.target)).flatMap(e => [e.source, e.target])])]
      .filter(id => id !== null && !within.has(id) && world.graph.nodes.some(n => n.id === id)).sort()],
    // A valid part does not save a change with an outside part: all or nothing.
    [{patch: {changeNodes: [{id: member, label: 'ok'}, {id: far, label: 'x'}]}}, [far]],
  ];
  for (const [change, outside] of refused) {
    const result = host.writer.commit(change, {expectedRevision: before, requestId: `r-${outside.join('')}`, within});
    assert.deepEqual(result, {ok: false, reason: 'outsideScope', outside}, JSON.stringify(change));
    assert.equal(world.revision(), before, 'refused before commit: no revision moves');
    assert.deepEqual(dump(world), rows, 'nothing written');
  }
  assert.deepEqual(host.writer.changesSince(before), {revision: before, changes: []}, 'a refusal leaves no entry in the feed');
  assert.equal(host.writer.commitStatus('r-' + far).known, false, 'a refused request is not recorded');
  // The same change without the check is applied: the refusal is the part's, not the store's.
  assert.equal(host.writer.commit({patch: {changeNodes: [{id: far, label: 'x'}]}}, {expectedRevision: before, requestId: 'free'}).ok, true);

  // Inside the part: members and stubs (an edge from a member to a stub, a removal of the anchor's edge, a property of a stub).
  const stub = expected.stubs[0];
  const now = world.revision();
  const ok = host.writer.commit({
    patch: {edges: [{id: 'e-in', kind: 'calls', source: member, target: stub}], removeEdges: [memberEdge]},
    payload: {set: {nodes: {[stub]: {owner: 'in'}}}},
  }, {expectedRevision: now, requestId: 'in', within});
  assert.deepEqual(ok, {ok: true, revision: now + 1});
  // The touched set is what ADR 0043 says, by hand: both ends of the new edge and the removed one, and the stub.
  assert.deepEqual([...host.writer.touched({patch: {edges: [{id: 'e-x', kind: 'k', source: member, target: stub}]}})].sort(), [member, stub].sort());
}, {properties: true});

// `changesSince` over the store (ADR 0042 section 5): the feed is the log of the commits, and a replica that applies it equals the store's rows.
scenario('the store feed: a replica that catches up through changesSince equals the store, in pages and with resync', async (world, pair, host) => {
  const {anchor, scope} = start(world);
  const held = world.revision();
  // The replica: a session over the rows the store held at `held` (the engine imports resolved edges only).
  const replica = createSession(engine);
  const ids = new Set(world.graph.nodes.map(n => n.id));
  const base = {nodes: structuredClone(world.graph.nodes), edges: world.graph.edges.filter(e => e.target != null && ids.has(e.target) && ids.has(e.source)).map(e => ({...e}))};
  assert.equal((await replica.import(base)).ok, true);
  const catchUp = async (from, limit) => {
    let revision = from, pages = 0;
    for (;;) {
      const feed = host.writer.changesSince(revision, {limit});
      if (feed.resync) return {resync: true, revision: feed.revision, pages};
      pages++;
      for (const {revision: at, change} of feed.changes) {
        const applied = await replica.change({...change, expectedSequence: (await replica.content()).sequence});
        assert.equal(applied.ok, true, `revision ${at}: ${JSON.stringify(applied).slice(0, 200)}`);
      }
      revision = feed.revision;
      if (!feed.more) return {resync: false, revision, pages};
    }
  };
  try {
    const {anchor: a} = start(world);
    const changes = [
      {patch: {nodes: [{id: 'n-f1', kind: 'fn', label: 'one'}], edges: [{id: 'e-f1', kind: 'calls', source: a, target: 'n-f1'}]}},
      {patch: {changeNodes: [{id: 'mod03', label: 'far away'}]}},
      {patch: {removeNodes: ['mod02']}},
      {patch: {nodes: [{id: 'n-f2', kind: 'fn', label: 'two'}], edges: [{id: 'e-f2', kind: 'calls', source: 'n-f2', target: 'n-f2'}]}},
    ];
    for (const [i, change] of changes.entries()) assert.equal((await host.commit(change, {requestId: `feed-${i}`})).ok, true);
    // The feed by hand: one entry per commit, contiguous revisions, the writer's request ids, the changes as given.
    const feed = host.writer.changesSince(held);
    assert.deepEqual(feed.changes.map(c => [c.revision, c.origin]), changes.map((_, i) => [held + i + 1, `feed-${i}`]));
    assert.deepEqual(feed.changes.map(c => c.change), changes);
    assert.equal(feed.revision, world.revision());
    assert.equal(feed.more, undefined);
    assert.deepEqual(host.writer.changesSince(world.revision()), {revision: world.revision(), changes: []}, 'nothing new: an empty feed');
    // Pages of one: four pages, `more` on all but the last.
    const paged = host.writer.changesSince(held, {limit: 1});
    assert.deepEqual([paged.more, paged.revision, paged.changes.length], [true, held + 1, 1]);

    const caught = await catchUp(held, 1);
    assert.deepEqual(caught, {resync: false, revision: world.revision(), pages: 4});
    // The replica equals the store's rows (the independent side), and the scope session refreshed after the feed equals the oracle.
    const exported = (await replica.exportSnapshot()).sourceGraph;
    assert.deepEqual(normal(exported), dump(world));
    const {store: opened} = await pair.open(scope, openEnds);
    await assertOracle(world, pair, scope, opened, 'at the head');

    // History the log does not hold: a write that bypassed `commit` leaves a gap, a revision of the future is ahead of the store: `resync`.
    world.store.setLabel('mod04', 'direct write');
    assert.deepEqual(host.writer.changesSince(held), {revision: world.revision(), resync: true});
    assert.equal(host.writer.changesSince(world.revision() + 5).resync, true);
    // A commit after the gap is logged, but the history from before the gap is still not whole; from the gap on it is.
    assert.equal((await host.commit({patch: {changeNodes: [{id: 'mod05', label: 'after the gap'}]}}, {requestId: 'feed-after'})).ok, true);
    assert.equal(host.writer.changesSince(held).resync, true);
    assert.deepEqual(host.writer.changesSince(world.revision() - 1).changes.map(c => c.origin), ['feed-after']);
  } finally { await replica.close(); }
});

// Review of #1014: what a change touches, stated by hand from the graph (never from the writer).
const descendantsOf = (graph, id) => {
  const out = [];
  for (const n of graph.nodes.filter(n => n.parentId === id)) out.push(n.id, ...descendantsOf(graph, n.id));
  return out;
};
const endsOfEdges = (graph, ids) => graph.edges.filter(e => ids.includes(e.source) || ids.includes(e.target)).flatMap(e => [e.source, e.target]).filter(id => id !== null);

scenario('touched: a removal re-added in the same patch, old parents and moved subtrees are all touched', async (world, pair, host) => {
  const g = world.graph;
  const [a, b] = g.nodes.filter(n => n.parentId === 'mod00' && n.kind === 'fn').map(n => n.id);
  const before = world.revision();
  const rows = dump(world);
  const refuse = (change, within, outside) => {
    const result = host.writer.commit(change, {expectedRevision: before, requestId: `t-${Math.random()}`, within: new Set(within)});
    assert.deepEqual(result, {ok: false, reason: 'outsideScope', outside: [...new Set(outside)].sort()}, JSON.stringify(change));
    assert.equal(world.revision(), before);
    assert.deepEqual(dump(world), rows);
  };
  // A node removed and added again under the same id is still removed: a node outside the part cannot be replaced.
  const gone = [a, ...descendantsOf(g, a)];
  refuse({patch: {removeNodes: [a], nodes: [{id: a, kind: 'fn', label: 'again'}]}}, [b], [...gone, 'mod00', ...endsOfEdges(g, gone)].filter(id => id !== b));
  // A node moved from a parent outside the part touches the old parent as well as the new one.
  refuse({patch: {changeNodes: [{id: a, parentId: b}]}}, [a, b], ['mod00']);
  // A moved subtree touches every node in it.
  const parentOf = id => g.nodes.find(n => n.id === id).parentId;
  refuse({patch: {changeNodes: [{id: 'mod03', parentId: 'mod04'}]}}, ['mod03', 'mod04'], [parentOf('mod03'), ...descendantsOf(g, 'mod03')]);
  // A removal touches the removed node's parent, and its whole subtree and their edges' ends.
  refuse({patch: {removeNodes: [a]}}, [a], ['mod00', ...descendantsOf(g, a), ...endsOfEdges(g, gone)].filter(id => id !== a));
  const tree = ['mod03', ...descendantsOf(g, 'mod03')];
  refuse({patch: {removeNodes: ['mod03']}}, ['mod03'], [parentOf('mod03'), ...tree.slice(1), ...endsOfEdges(g, tree)].filter(id => id !== 'mod03'));
});

scenario('changesSince reads head and rows in one snapshot: a commit by another connection in between is not a false resync', async (world, pair, host) => {
  const {GraphStore} = await import('./store.mjs');
  const {mkdirSync, rmSync} = await import('node:fs');
  const dir = new URL('../../target/e2e-store-snapshot/', import.meta.url).pathname;
  mkdirSync(dir, {recursive: true});
  const file = `${dir}s-${process.pid}.sqlite`;
  const store = new GraphStore(file, {timeout: 5000}).load({nodes: [{id: 'a', kind: 'k', label: 'a'}], edges: []});
  const other = new GraphStore(file, {timeout: 5000});
  try {
    const writer = createWriter(store), otherWriter = createWriter(other);
    const start = store.revision();
    assert.equal(writer.commit({patch: {nodes: [{id: 'b', kind: 'k', label: 'b'}]}}, {expectedRevision: start, requestId: 'one'}).ok, true);
    // After the feed has read the store's revision and before it reads the log, another connection commits.
    const prepare = store.prepare.bind(store);
    let fired = false;
    store.prepare = sql => {
      if (!fired && sql.includes('FROM changes WHERE')) {
        fired = true;
        assert.equal(otherWriter.commit({patch: {nodes: [{id: 'c', kind: 'k', label: 'c'}]}}, {expectedRevision: start + 1, requestId: 'two'}).ok, true);
      }
      return prepare(sql);
    };
    const feed = writer.changesSince(start);
    store.prepare = prepare;
    assert.ok(fired, 'the other commit happened inside the call');
    assert.deepEqual([feed.resync, feed.revision, feed.changes.map(c => c.origin)], [undefined, start + 1, ['one']], 'one snapshot: the feed is of the revision it read');
    assert.deepEqual(writer.changesSince(start).changes.map(c => c.origin), ['one', 'two'], 'the next call sees the other commit');
    // A page limit is an integer of at least one; a page is cut in SQL and `more` is true only when there is more.
    assert.throws(() => writer.changesSince(start, {limit: 0}), RangeError);
    assert.deepEqual([writer.changesSince(start, {limit: 2}).more, writer.changesSince(start, {limit: 1}).more], [undefined, true]);
  } finally {
    store.close(); other.close();
    for (const suffix of ['', '-wal', '-shm']) rmSync(file + suffix, {force: true});
  }
});
