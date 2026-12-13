// Provisional (#448, ADR 0043): the typed scope methods of a session (`openScope`, `openScopeWith`, `expandScope`,
// `expandScopeWith`) on the WASM engine, with the reference adapter (`referenceBlocks`) as the host's `loadBlocks`.
// Needs `arqlet.wasm` beside this module (`sh apps/playground/build.sh`), else the tests are skipped.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {existsSync} from 'node:fs';
import {defaultWasmUrl, queryWasmUrl, loadEngine} from './engine.js';
import {createSession} from './session.js';

const has = existsSync(defaultWasmUrl);
const skip = has ? false : 'no arqlet.wasm';

// A path a-b-c-d-e-f, a self-loop on c and a second edge b-c: cycles, loops and parallel edges are in the scope.
const ids = ['a', 'b', 'c', 'd', 'e', 'f'];
const graph = {
  nodes: ids.map(id => ({id, kind: 'fn', label: id})),
  edges: [['a', 'b'], ['b', 'c'], ['c', 'd'], ['d', 'e'], ['e', 'f'], ['c', 'c'], ['b', 'c']].map(([source, target], i) =>
    ({id: `e${i}`, kind: 'calls', source, target})),
};
const revision = 3;
const scope = {kind: 'neighbourhood', anchors: ['c'], hops: 1};
const options = {appearance: {openEnds: 'all'}};

// The host's adapter: the demand answered from the whole graph, counting what was asked.
function host(engine) {
  const asked = [];
  const loadBlocks = async (demand, context) => {
    asked.push({demand, context});
    return engine({op: 'referenceBlocks', graph, revision, demands: demand.blocks});
  };
  return {asked, loadBlocks};
}

const sorted = list => [...list].sort();

test('openScopeWith drives the demand loop and opens the scope as the session', {skip}, async () => {
  const engine = await loadEngine();
  const session = createSession(engine);
  const {asked, loadBlocks} = host(engine);
  const answer = await session.openScopeWith(scope, loadBlocks, {revision, options});
  assert.equal(answer.ok, true, JSON.stringify(answer));
  // A scope of one hop takes two rounds with a host that answers exactly what is asked.
  assert.equal(asked.length, 2);
  assert.deepEqual(asked.map(a => a.context.round), [1, 2]);
  assert.equal(answer.storeRevision, revision);
  assert.equal(answer.completeness.complete, false);
  assert.deepEqual(sorted(answer.stubs.map(s => s.id)), ['a', 'e']);
  assert.equal(answer.boundary.length, 2);
  assert.ok(answer.snapshot);
  const scene = await session.scene();
  // At the level "all" the stubs are nodes of the scene, listed in `stubs`; their edges are no open-end segments.
  assert.deepEqual(sorted(scene.nodes.map(n => n.id)), ['a', 'b', 'c', 'd', 'e']);
  assert.deepEqual(scene.stubs, ['a', 'e']);
});

test('the reads of a scope session say whether they are complete', {skip}, async () => {
  const engine = await loadEngine();
  const session = createSession(engine);
  await session.openScopeWith(scope, host(engine).loadBlocks, {revision});
  const found = await session.find('b');
  assert.equal(found.ok, true);
  assert.equal(found.completeness.complete, false);
  assert.equal(found.completeness.storeRevision, revision);
  assert.equal(found.completeness.openEnds, 1);
  const near = await session.neighbourhood('c', {hops: 1});
  assert.equal(near.ok, true);
  assert.equal(near.completeness.complete, true);
  // A full session has no completeness.
  const full = createSession(engine);
  await full.import(graph);
  assert.equal((await full.find('b')).completeness, undefined);
});

test('manual rounds: a demand, then the blocks, with the round', {skip}, async () => {
  const engine = await loadEngine();
  const session = createSession(engine);
  const first = await session.openScope(scope, {revision});
  assert.equal(first.ok, false);
  assert.equal(first.error, 'demand');
  assert.deepEqual(first.demand.blocks[0].ids, ['c']);
  assert.equal(session.snapshot, null);
  const blocks = (await engine({op: 'referenceBlocks', graph, revision, demands: first.demand.blocks})).blocks;
  const second = await session.openScope(scope, {revision, blocks, round: first.demand.round});
  assert.equal(second.ok, false);
  assert.equal(second.error, 'demand');
  assert.deepEqual(sorted(second.demand.blocks[0].ids), ['b', 'd']);
});

test('maxRounds caps the loop, and loadBlocks failures are reported', {skip}, async () => {
  const engine = await loadEngine();
  const session = createSession(engine);
  const capped = await session.openScopeWith({...scope, hops: 4}, host(engine).loadBlocks, {revision, maxRounds: 2});
  assert.equal(capped.ok, false);
  assert.equal(capped.error, 'demandRounds');
  assert.equal(capped.maxRounds, 2);
  assert.equal(session.snapshot, null);
  const failing = await session.openScopeWith(scope, async () => ({ok: false, error: 'store down'}), {revision});
  assert.deepEqual([failing.ok, failing.error], [false, 'store down']);
  await assert.rejects(() => session.openScopeWith(scope, null), TypeError);
  await assert.rejects(() => session.openScopeWith(scope, async () => [], {maxRounds: 0}), TypeError);
  // A list of blocks is as good as the adapter's answer.
  const plain = await session.openScopeWith(scope, async demand =>
    (await engine({op: 'referenceBlocks', graph, revision, demands: demand.blocks})).blocks, {revision});
  assert.equal(plain.ok, true);
});

test('a block of another revision is refused as stale and changes nothing', {skip}, async () => {
  const engine = await loadEngine();
  const session = createSession(engine);
  const answer = await session.openScopeWith(scope, host(engine).loadBlocks, {revision: revision + 1});
  assert.equal(answer.ok, false);
  assert.equal(answer.error, 'stale');
  assert.equal(session.snapshot, null);
});

test('expandScopeWith grows the frontier by one hop, as a scope opened at once', {skip}, async () => {
  const engine = await loadEngine();
  const session = createSession(engine);
  const {asked, loadBlocks} = host(engine);
  await session.openScopeWith(scope, loadBlocks, {revision, options});
  const before = session.snapshot.revision;
  asked.length = 0;
  const grown = await session.expandScopeWith({}, loadBlocks, {revision});
  assert.equal(grown.ok, true, JSON.stringify(grown));
  assert.equal(grown.expanded, true);
  assert.deepEqual(grown.added, {nodes: 2, edges: 2});
  assert.deepEqual(asked[0].demand.blocks[0].ids, ['a', 'e']);
  assert.ok(session.snapshot.revision > before);
  // The stub f beyond the frontier is drawn as a node at the level "all".
  assert.deepEqual(sorted((await session.scene()).nodes.map(n => n.id)), ['a', 'b', 'c', 'd', 'e', 'f']);

  // Equal to the scope of two hops opened at once: members, stubs, boundary and completeness.
  const at2 = createSession(engine);
  const direct = await at2.openScopeWith({...scope, hops: 2}, loadBlocks, {revision, options});
  assert.deepEqual(grown.stubs, direct.stubs);
  assert.deepEqual(grown.boundary, direct.boundary);
  assert.deepEqual(grown.completeness, direct.completeness);
  assert.deepEqual((await session.scene()).stubs, (await at2.scene()).stubs);

  // The frontier reaches the rest of the graph; nothing left is complete, and a further expansion reaches nothing.
  const last = await session.expandScopeWith({moreHops: 3}, loadBlocks, {revision});
  assert.equal(last.ok, true);
  assert.deepEqual(sorted((await session.scene()).nodes.map(n => n.id)), ids);
  assert.equal((await session.find('f')).completeness.complete, true);
  const none = await session.expandScopeWith({}, loadBlocks, {revision});
  assert.equal(none.ok, true);
  assert.equal(none.expanded, false);
});

test('expandScope: an expansion at a clicked id, a refusal and the guards', {skip}, async () => {
  const engine = await loadEngine();
  const session = createSession(engine);
  const {loadBlocks} = host(engine);
  await session.openScopeWith(scope, loadBlocks, {revision});
  // A write is refused on a scope session.
  assert.equal((await session.patch({nodes: [{id: 'z', kind: 'fn', label: 'z'}]})).ok, false);
  const unknown = await session.expandScopeWith({at: ['nope']}, loadBlocks, {revision});
  assert.deepEqual([unknown.ok, unknown.error], [false, 'unknownAnchor']);
  const one = await session.expandScopeWith({at: ['e']}, loadBlocks, {revision});
  assert.equal(one.ok, true);
  assert.equal(one.expanded, true);
  assert.deepEqual(sorted((await session.scene()).nodes.map(n => n.id)), ['b', 'c', 'd', 'e']);
  // A newer store revision is never applied silently.
  const stale = await session.expandScopeWith({}, loadBlocks, {revision, storeRevision: revision + 1});
  assert.deepEqual([stale.ok, stale.error], [false, 'stale']);
  // Expanding a session that is not on a scope is an error; `layout: 'fresh'` lays the union out anew.
  const full = createSession(engine);
  await full.import(graph);
  assert.equal((await full.expandScopeWith({}, loadBlocks)).ok, false);
  const fresh = await session.expandScopeWith({moreHops: 1, layout: 'fresh'}, loadBlocks, {revision});
  assert.equal(fresh.ok, true, JSON.stringify(fresh));
});

test('a session without a resident engine session refuses scopes plainly', {skip}, async () => {
  const engine = await loadEngine();
  const session = createSession(engine, {resident: false});
  const answer = await session.openScope(scope, {revision});
  assert.deepEqual([answer.ok, answer.error], [false, 'openScope needs a resident session']);
});

test('a throwing loadBlocks is an answer, not a rejection; the signal reaches it and is rechecked', {skip}, async () => {
  const engine = await loadEngine();
  const session = createSession(engine);
  const thrown = await session.openScopeWith(scope, async () => { throw Error('store down'); }, {revision});
  assert.equal(thrown.ok, false);
  assert.match(thrown.error, /store down/);
  assert.equal(session.snapshot, null);
  const controller = new AbortController();
  let seen;
  const aborted = await session.openScopeWith(scope, async (demand, context) => {
    seen = context.signal;
    controller.abort();
    return engine({op: 'referenceBlocks', graph, revision, demands: demand.blocks});
  }, {revision, signal: controller.signal});
  assert.equal(seen, controller.signal);
  assert.equal(aborted.ok, false);
  assert.equal(aborted.cancelled, true);
  assert.equal(session.snapshot, null);
});

test('refreshScopeWith brings the session to a newer store revision, as a scope opened there', {skip}, async () => {
  const engine = await loadEngine();
  const session = createSession(engine);
  const {loadBlocks} = host(engine);
  assert.equal((await session.openScopeWith(scope, loadBlocks, {revision, options})).ok, true);
  // At revision 4 the store has a new edge d-f (f becomes a stub) and one edge b-c less.
  const next = {...graph, edges: [...graph.edges.filter(e => e.id !== 'e6'), {id: 'e7', kind: 'calls', source: 'd', target: 'f'}]};
  const nextBlocks = async demand => engine({op: 'referenceBlocks', graph: next, revision: 4, demands: demand.blocks});
  // Blocks of the old revision are refused as stale and change nothing.
  const stale = await session.refreshScopeWith(4, undefined, loadBlocks);
  assert.deepEqual([stale.ok, stale.error], [false, 'stale']);
  const refreshed = await session.refreshScopeWith(4, undefined, nextBlocks);
  assert.equal(refreshed.ok, true, JSON.stringify(refreshed));
  assert.equal(refreshed.refreshed, true);
  assert.equal(refreshed.previousStoreRevision, revision);
  assert.equal(refreshed.storeRevision, 4);
  assert.deepEqual(sorted(refreshed.stubs.map(s => s.id)), ['a', 'e', 'f']);
  const again = await session.refreshScope(4);
  assert.deepEqual([again.ok, again.refreshed, again.changed], [true, false, false]);
  const stateless = await engine({op: 'refreshScope', storeRevision: 5});
  assert.equal(stateless.error, 'session');
});

test('refreshScopeWith: the store revision is the argument, an init.revision does not override it, and layout defer is accepted', {skip}, async () => {
  const engine = await loadEngine();
  const session = createSession(engine);
  const {loadBlocks} = host(engine);
  assert.equal((await session.openScopeWith(scope, loadBlocks, {revision, options})).ok, true);
  const next = {...graph, edges: [...graph.edges.filter(e => e.id !== 'e6'), {id: 'e7', kind: 'calls', source: 'd', target: 'f'}]};
  const seen = [];
  const nextBlocks = async (demand, context) => {
    seen.push(context.revision);
    return engine({op: 'referenceBlocks', graph: next, revision: 4, demands: demand.blocks});
  };
  // `init.revision: 3` would make the loader read at the old revision (and the blocks stale) if it won.
  const refreshed = await session.refreshScopeWith(4, {layout: 'defer'}, nextBlocks, {revision: 3});
  assert.equal(refreshed.ok, true, JSON.stringify(refreshed));
  assert.deepEqual([...new Set(seen)], [4]);
  assert.equal(refreshed.storeRevision, 4);
  assert.equal(refreshed.snapshot.layoutPending, true);
  assert.equal(session.snapshot.layoutPending, true);
});

// Provisional (#618): `budget` goes through `openScope`, `evictScope` is typed, and the answers keep `budget`, `scopeSize`, `evicted`.
// Expected values by hand: the path a-b-c-d-e-f, scope c with 1 hop = {b, c, d}; a budget of 4 nodes holds one more.
test('openScope carries a budget; expansion past it evicts the farthest member, and the answers keep budget, scopeSize and evicted', {skip}, async () => {
  const engine = await loadEngine();
  const session = createSession(engine);
  const {loadBlocks} = host(engine);
  const opened = await session.openScopeWith(scope, loadBlocks, {revision, options, budget: {nodes: 4}});
  assert.equal(opened.ok, true, JSON.stringify(opened));
  assert.deepEqual(opened.budget, {nodes: 4});
  assert.equal(opened.scopeSize.nodes, 3);
  // e joins: 4 members, within the budget, nothing evicted.
  const e = await session.expandScopeWith({at: ['e']}, loadBlocks, {storeRevision: revision});
  assert.equal(e.ok, true, JSON.stringify(e));
  assert.equal(e.scopeSize.nodes, 4);
  assert.deepEqual(e.budget, {nodes: 4});
  // f joins: 5 would be over the budget of 4. Pinned are the declared b, c, d and f (the `at` of this expansion), so the only member
  // that can go is e.
  const f = await session.expandScopeWith({at: ['f']}, loadBlocks, {storeRevision: revision});
  assert.equal(f.ok, true, JSON.stringify(f));
  assert.deepEqual(f.evicted, ['e']);
  assert.equal(f.scopeSize.nodes, 4);
  assert.deepEqual(sorted((await session.exportSnapshot()).sourceGraph.nodes.map(n => n.id)), ['b', 'c', 'd', 'f']);
});

test('evictScope: drop and keep, absent ids, a pinned member and a nothing-to-do answer', {skip}, async () => {
  const engine = await loadEngine();
  const session = createSession(engine);
  const {loadBlocks} = host(engine);
  assert.equal((await session.openScopeWith(scope, loadBlocks, {revision, options})).ok, true);
  assert.equal((await session.expandScopeWith({at: ['e', 'a']}, loadBlocks, {storeRevision: revision})).ok, true);
  const members = async () => sorted((await session.exportSnapshot()).sourceGraph.nodes.map(n => n.id));
  assert.deepEqual(await members(), ['a', 'b', 'c', 'd', 'e']);
  // The declared scope is pinned: refused, nothing changes.
  const pinned = await session.evictScope({drop: ['c']}, {storeRevision: revision});
  assert.deepEqual([pinned.ok, pinned.error], [false, 'pinned']);
  assert.deepEqual(await members(), ['a', 'b', 'c', 'd', 'e']);
  // Drop one member and name one that is none.
  const dropped = await session.evictScope({drop: ['e', 'f']}, {storeRevision: revision});
  assert.equal(dropped.ok, true, JSON.stringify(dropped));
  assert.deepEqual([dropped.changed, dropped.evicted, dropped.absent], [true, ['e'], ['f']]);
  assert.deepEqual(await members(), ['a', 'b', 'c', 'd']);
  assert.ok(dropped.stubs.some(s => s.id === 'e'));
  // Nothing to evict: the answer says so and keeps the evicted list.
  const nothing = await session.evictScope({drop: ['e']}, {storeRevision: revision});
  assert.deepEqual([nothing.ok, nothing.changed, nothing.evicted, nothing.absent], [true, false, [], ['e']]);
  // The answer has the session's state (the engine answers the revision) and the scope fields, so it is the typed shape and not the raw answer.
  assert.equal(nothing.snapshot.revision, session.snapshot.revision);
  assert.equal(nothing.storeRevision, revision);
  assert.equal(nothing.completeness.complete, false);
  // keep: everything outside the declared scope that is not kept (or an ancestor of a kept one) goes.
  const kept = await session.evictScope({keep: []}, {storeRevision: revision});
  assert.equal(kept.ok, true, JSON.stringify(kept));
  assert.deepEqual(kept.evicted, ['a']);
  assert.deepEqual(await members(), ['b', 'c', 'd']);
  // A stateless engine has no session for it.
  assert.equal((await engine({op: 'evictScope', drop: ['a']})).error, 'session');
});

// Provisional (ADR 0044, stage 8a): a query with `demand: {structure: true}` on a scope session asks for the adjacency of the stubs
// it reads and, with the blocks, answers what the full graph answers. Needs the engine built with the cargo feature `query`.
test('a query that demands its frontier is answered after the host loads the blocks it names', {skip: existsSync(queryWasmUrl) ? false : 'no arqlet-engine-query.wasm'}, async () => {
  const engine = await loadEngine({query: true});
  const full = createSession(engine);
  await full.import(graph);
  const text = "MATCH (n {id: 'c'})-[*]->(m) RETURN DISTINCT m.id ORDER BY m.id";
  const want = await full.query(text);
  assert.equal(want.ok, true, JSON.stringify(want));
  const session = createSession(engine);
  await session.openScopeWith(scope, host(engine).loadBlocks, {revision});
  let blocks = [];
  const demanded = [];
  let answer;
  for (let round = 0; round < 12; round++) {
    answer = await session.query(text, {demand: {structure: true}, blocks, round, storeRevision: revision});
    if (answer.error !== 'demand') break;
    assert.equal(answer.demand.round, round + 1);
    demanded.push(answer.demand.blocks[0].ids);
    const loaded = await engine({op: 'referenceBlocks', graph, revision, demands: answer.demand.blocks});
    blocks = [...blocks, ...loaded.blocks];
  }
  assert.equal(answer.ok, true, JSON.stringify(answer));
  assert.deepEqual(answer.rows, want.rows);
  assert.equal(answer.completeness.complete, true);
  assert.ok(demanded.length >= 1, 'the walk leaves the scope');
  assert.deepEqual(demanded[0], ['e']);
});

test('openScope passes autoPage through: an expansion over the threshold answers the first page', {skip}, async () => {
  const engine = await loadEngine();
  const {loadBlocks} = host(engine);
  const open = async init => {
    const session = createSession(engine);
    const opened = await session.openScopeWith({kind: 'neighbourhood', anchors: ['c'], hops: 0}, loadBlocks, {revision, ...init});
    assert.equal(opened.ok, true, JSON.stringify(opened));
    return session;
  };
  // c has two new neighbours (b, d). Above 1 the first page is one of them; without the option, both.
  const paged = await (await open({autoPage: {above: 1, page: 1}})).expandScopeWith({at: ['c'], hops: 1}, loadBlocks, {revision});
  assert.equal(paged.ok, true, JSON.stringify(paged));
  assert.equal(paged.page?.limit, 1);
  assert.equal(paged.added.nodes, 1);
  const plain = await (await open({})).expandScopeWith({at: ['c'], hops: 1}, loadBlocks, {revision});
  assert.equal(plain.page, undefined);
  assert.equal(plain.added.nodes, 2);
});

// Provisional (ADR 0049 section 3): display fields of a lens on a scope session whose payload loads on demand (`payloadBudget`).
// The scope answers `ok` with the fields missing in the scene and a demand for them; the host loads them with `payload` and asks again.
test('openScope with fields: missing and demanded, then loaded with payload and asked again', {skip}, async () => {
  const engine = await loadEngine();
  const session = createSession(engine);
  const fields = {nodes: {fn: ['owner']}, edges: {calls: ['cost']}};
  const opened = await session.openScopeWith(scope, host(engine).loadBlocks, {revision, fields, payloadBudget: 1_000_000});
  assert.equal(opened.ok, true, JSON.stringify(opened));
  const scene = await session.scene();
  assert.ok(scene.nodes.length > 0 && scene.routes.length > 0);
  assert.deepEqual(scene.nodes.map(n => n.fields?.missing), scene.nodes.map(() => ['owner']));
  assert.ok(scene.routes.every(r => r.fields.missing.length === 1 && r.fields.missing[0] === 'cost'));
  assert.ok(scene.nodes.every(n => Object.keys(n.fields.values).length === 0));
  // The same ok answer demands what is missing, in the payload's shape.
  const keys = opened.demand.columns.map(column => `${column.on}:${column.key}`).sort();
  assert.deepEqual(keys, ['edges:cost', 'nodes:owner']);
  assert.equal(typeof opened.demand.round, 'number');
  assert.ok(opened.demandSize > 0);
  // The host loads it, with the marks that say so, and asks the scene again.
  const nodes = Object.fromEntries(scene.nodes.map(n => [n.id, {owner: `o-${n.id}`}]));
  const edges = Object.fromEntries(scene.routes.map(r => [r.id, {cost: 7}]));
  const loaded = await session.payload({set: {nodes, edges}, loaded: {columns: opened.demand.columns}});
  assert.equal(loaded.ok, true, JSON.stringify(loaded));
  const again = await session.scene({fields});
  for (const node of again.nodes) assert.deepEqual(node.fields, {values: {owner: `o-${node.id}`}, missing: []});
  for (const route of again.routes) assert.deepEqual(route.fields, {values: {cost: 7}, missing: []});
  // Without fields, nothing is added to the scene.
  const plain = createSession(engine);
  await plain.openScopeWith(scope, host(engine).loadBlocks, {revision});
  assert.ok((await plain.scene()).nodes.every(n => !('fields' in n)));
});
