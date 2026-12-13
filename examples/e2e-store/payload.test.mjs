// Acceptance scenarios for payload on demand and display fields over SQLite (#607, ADR 0049 section 3), from the host's view.
// A scope session is opened with `payloadBudget` (its payload loads on demand) and `fields` (the keys a lens shows per kind, stored as
// JSON properties in `entities` and `relationships`). The engine answers with the keys `missing` in the scene and a `demand` for the
// columns; the host answers them from SQL (`adapter.answerPayload`), loads them with `payload {set, loaded}` and asks again.
// The expected values come from the graph the store was loaded from (`oracle.expectedFields`, the members from `expectedScope`),
// never from the adapter; a session over the whole graph (`referenceBlocks`, payload served from the graph) is the second witness.
//
//   node --test examples/e2e-store/payload.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import {createSession} from '../../packages/engine-client/session.js';
import {openEngine, queryCapable, World, demandOfScene} from './host.mjs';
import {expectedScope, expectedFields} from './oracle.mjs';

const engine = await openEngine({query: true});
const canQuery = await queryCapable(engine);
const requireQuery = process.env.E2E_REQUIRE_QUERY === '1';
const queryReason = 'the engine has no operation `query` (needs the cargo feature `query`: sh apps/playground/build.sh builds arqlet-engine-query.wasm); E2E_REQUIRE_QUERY=1 makes this a failure';

// The lens: nodes of kind fn show `owner` and `loc`, nodes of kind type `owner`, calls edges `since`, uses edges `note`.
// Other kinds have no fields. The generator gives these keys to some elements only.
const FIELDS = {nodes: {fn: ['owner', 'loc'], type: ['owner']}, edges: {calls: ['since'], uses: ['note']}};
const SCOPE = {kind: 'neighbourhood', anchors: ['mod00/f000', 'mod00/f001', 'mod01/f003'], hops: 2};

const worldWithProperties = () => new World({properties: true});

// A scope session over the store (adapter) and one over the whole graph (reference), both opened with the fields and a payload budget.
async function openBoth(world, init = {}) {
  const store = createSession(engine);
  const ref = createSession(engine);
  const revision = world.revision();
  const a = await store.openScopeWith(SCOPE, world.storeLoader(), {revision, fields: FIELDS, ...init});
  const b = await ref.openScopeWith(SCOPE, world.referenceLoader(engine), {revision, fields: FIELDS, ...init});
  assert.equal(a.ok, true, JSON.stringify(a).slice(0, 300));
  assert.equal(b.ok, true, JSON.stringify(b).slice(0, 300));
  return {store, ref, a, b, close: async () => { await store.close(); await ref.close(); }};
}

const scenario = (name, body, {skip = false} = {}) => test(name, {skip}, async () => {
  const world = worldWithProperties();
  try { await body(world); } finally { world.close(); }
});

// What a host does with an answer of the adapter: loads it, and the engine says it is loaded.
async function load(session, answer) {
  assert.equal(answer.ok, true, JSON.stringify(answer).slice(0, 300));
  const loaded = await session.payload({set: answer.set, loaded: answer.loaded});
  assert.equal(loaded.ok, true, JSON.stringify(loaded).slice(0, 300));
}

// Asks the scene with the fields and loads what it misses until nothing is: the scene, and how many demands the host served.
async function sceneLoaded(session, serve, revision) {
  for (let demands = 0; demands < 6; demands++) {
    const scene = await session.scene({fields: FIELDS});
    const demand = demandOfScene(scene, demands);
    if (!demand) return {scene, demands};
    await load(session, serve(demand, {revision}));
  }
  assert.fail('the fields never finished loading');
}

// The scene's fields are what the oracle says, from the graph (null where a key has no value; no fields on other kinds).
function assertFields(world, scene, label) {
  const expected = expectedFields(world.graph, FIELDS, scene);
  for (const [part, list] of [['nodes', 'nodes'], ['routes', 'routes']]) {
    for (const e of scene[part]) assert.deepEqual(e.fields, expected[list][e.id], `${label}: ${part} ${e.id}`);
  }
}

const sizes = scene => ({nodes: scene.nodes.length, routes: scene.routes.length});

// Both witnesses over the same scope: the demand comes with the open answer, SQL answers it, and the values are the graph's.
scenario('fields: missing and demanded, answered from SQL, loaded, and the scene carries the graph\'s values', async world => {
  const both = await openBoth(world, {payloadBudget: 1 << 30});
  try {
    const scene = await both.store.scene({fields: FIELDS});
    assert.ok(scene.nodes.some(n => n.kind === 'fn') && scene.nodes.some(n => n.kind === 'type'), JSON.stringify(sizes(scene)));
    assert.ok(scene.routes.some(r => r.kind === 'calls') && scene.routes.some(r => r.kind === 'uses'));
    // Nothing is loaded: every element of a lens kind has its keys missing, with no value (not an empty one); the others have no fields.
    for (const e of [...scene.nodes, ...scene.routes]) {
      const keys = (e.fields === undefined ? null : e.fields.missing);
      const named = (scene.nodes.includes(e) ? FIELDS.nodes : FIELDS.edges)[e.kind];
      assert.deepEqual(keys && [...keys].sort(), named ? [...named].sort() : null, `${e.id}`);
      if (e.fields) assert.deepEqual(e.fields.values, {});
    }
    // The answer of the open demands exactly that, in the payload's shape, and the host derives the same demand from the scene.
    assert.ok(both.a.demandSize > 0);
    assert.deepEqual(both.a.demand.columns, demandOfScene(scene).columns);
    assert.deepEqual(both.a.demand.rows, {nodes: [], edges: []});
    // The adapter answers from SQL, under one transaction at the revision of the session; the graph answers the same.
    const answer = world.servePayload(both.a.demand, {revision: world.revision()});
    assert.equal(answer.ok, true);
    assert.deepEqual({set: answer.set, loaded: answer.loaded}, (({set, loaded}) => ({set, loaded}))(world.referencePayload(both.a.demand)));
    await load(both.store, answer);
    await load(both.ref, world.referencePayload(both.b.demand));
    const loaded = await both.store.scene({fields: FIELDS});
    assertFields(world, loaded, 'store');
    // Not vacuous: some elements have a value, some have none (null, and loaded: not missing).
    const values = [...loaded.nodes, ...loaded.routes].flatMap(e => Object.values(e.fields?.values ?? {}));
    assert.ok(values.some(v => v !== null) && values.some(v => v === null), 'values and nulls');
    assert.ok(loaded.nodes.some(n => n.fields?.values.owner === null) && loaded.routes.some(r => r.fields?.values.since === null));
    assert.ok([...loaded.nodes, ...loaded.routes].every(e => (e.fields?.missing ?? []).length === 0));
    // The session over the whole graph draws the same scene, and nothing more is demanded.
    assert.deepEqual(loaded, await both.ref.scene({fields: FIELDS}));
    assert.equal(demandOfScene(loaded), null);
    // The members are the oracle's: the fields are of the scope the store opened.
    assert.deepEqual(loaded.nodes.map(n => n.id).sort(), expectedScope(world.graph, SCOPE).members);
    assert.equal(world.payloadDemands.length, 1);
  } finally { await both.close(); }
});

scenario('fields: the host asks until nothing is missing, with a lens that names several kinds', async world => {
  const both = await openBoth(world, {payloadBudget: 1 << 30});
  try {
    const {scene, demands} = await sceneLoaded(both.store, (d, o) => world.servePayload(d, o), world.revision());
    assert.equal(demands, 1, 'one demand loads every column of the lens');
    assertFields(world, scene, 'store');
    const ref = await sceneLoaded(both.ref, d => world.referencePayload(d), world.revision());
    assert.deepEqual(scene, ref.scene);
  } finally { await both.close(); }
});

// Like blocks: a payload read at another revision than the session's is refused, and nothing is loaded.
scenario('fields: a stale revision is refused by the adapter and loads nothing; after a refresh the fields load at the new revision', async world => {
  const both = await openBoth(world, {payloadBudget: 1 << 30});
  try {
    const old = world.revision();
    const demand = both.a.demand;
    world.insertEdge({id: 'e-new', kind: 'calls', source: 'mod00/f000', target: 'mod00/f001', since: 1999});
    assert.deepEqual(world.servePayload(demand, {revision: old}), {ok: false, error: 'stale', storeRevision: world.revision()});
    const scene = await both.store.scene({fields: FIELDS});
    assert.ok(scene.nodes.every(n => n.fields === undefined || n.fields.missing.length > 0), 'nothing was loaded');
    // The host refreshes the scope (the store moved), and the fields of the new revision load: the new edge is in the scene with its `since`.
    const refreshed = await both.store.refreshScopeWith(world.revision(), undefined, world.storeLoader(), {fields: FIELDS});
    assert.equal(refreshed.ok, true, JSON.stringify(refreshed).slice(0, 300));
    const {scene: after} = await sceneLoaded(both.store, (d, o) => world.servePayload(d, o), world.revision());
    assertFields(world, after, 'after refresh');
    assert.equal(after.routes.find(r => r.id === 'e-new')?.fields.values.since, 1999);
  } finally { await both.close(); }
});

scenario('fields: under a budget smaller than the loaded payload, evicted fields are demanded again on the next scene', async world => {
  const wide = await openBoth(world, {payloadBudget: 1 << 30});
  let bytes;
  try {
    await sceneLoaded(wide.store, (d, o) => world.servePayload(d, o), world.revision());
    bytes = (await wide.store.memory()).payload.bytes;
  } finally { await wide.close(); }
  assert.ok(bytes > 0);
  const budget = Math.floor(bytes / 3);
  world.payloadDemands.length = 0;
  const both = await openBoth(world, {payloadBudget: budget});
  try {
    // The scene that reads the fields carries every value; right after it the payload is within the budget, so something was evicted.
    const first = await sceneLoaded(both.store, (d, o) => world.servePayload(d, o), world.revision());
    assertFields(world, first.scene, 'first scene');
    const memory = (await both.store.memory()).payload;
    assert.ok(memory.bytes <= budget, `${JSON.stringify(memory)} over ${budget}`);
    assert.ok(memory.evicted.nodes + memory.evicted.edges > 0, JSON.stringify(memory));
    // The next scene misses what was evicted (marked missing, never empty), demands it again, and the host answers from SQL again.
    const next = await both.store.scene({fields: FIELDS});
    const demand = demandOfScene(next);
    assert.ok(demand, 'evicted fields are missing again');
    for (const e of [...next.nodes, ...next.routes]) if (e.fields?.missing.length) assert.deepEqual(Object.keys(e.fields.values).filter(k => e.fields.missing.includes(k)), []);
    const before = world.payloadDemands.length;
    const again = await sceneLoaded(both.store, (d, o) => world.servePayload(d, o), world.revision());
    assert.ok(world.payloadDemands.length > before, 'the store was asked again');
    assertFields(world, again.scene, 'second scene');
    // The structure was not touched: the same members and routes as the first scene.
    assert.deepEqual(again.scene.nodes.map(n => n.id), first.scene.nodes.map(n => n.id));
    assert.deepEqual(again.scene.routes.map(r => r.id), first.scene.routes.map(r => r.id));
  } finally { await both.close(); }
});

// ---- a query with rows over a scope with a payload budget ----

// Asks a query until it answers: a demand is answered from the store and loaded, and the query is asked again with its round.
async function ask(session, serve, revision, text) {
  let round;
  for (let demands = 0; demands < 8; demands++) {
    const answer = await session.query(text, round === undefined ? {} : {round});
    if (answer.ok) return {rows: answer.rows, demands};
    assert.ok(answer.demand?.columns, `no demand: ${JSON.stringify(answer).slice(0, 300)}`);
    round = answer.demand.round;
    await load(session, serve(answer.demand, {revision}));
  }
  assert.fail('the query never answered');
}

const nodeRows = (world, test) => {
  const members = new Set(expectedScope(world.graph, SCOPE).members);
  return world.graph.nodes.filter(n => members.has(n.id) && test(n)).map(n => [n.id, n.loc]).sort((a, b) => (a[0] < b[0] ? -1 : 1));
};
const edgeRows = (world, test) => {
  const edges = new Set(expectedScope(world.graph, SCOPE).edges);
  return world.graph.edges.filter(e => edges.has(e.id) && test(e)).map(e => [e.id, e.since]).sort((a, b) => (a[0] < b[0] ? -1 : 1));
};
const NODE_QUERY = 'MATCH (n) WHERE n.loc >= 50 RETURN n.id, n.loc ORDER BY n.id';
const EDGE_QUERY = 'MATCH ()-[r]->() WHERE r.since >= 2012 RETURN r.id, r.since ORDER BY r.id';

scenario('query: a query with rows over a scope with a payload budget demands its columns, answered from SQL', async world => {
  const both = await openBoth(world, {payloadBudget: 1 << 30});
  try {
    const revision = world.revision();
    const nodes = await ask(both.store, (d, o) => world.servePayload(d, o), revision, NODE_QUERY);
    assert.ok(nodes.demands > 0, 'the query demanded its column');
    const expectedNodes = nodeRows(world, n => n.loc >= 50);
    assert.ok(expectedNodes.length > 0);
    assert.deepEqual(nodes.rows, expectedNodes);
    const edges = await ask(both.store, (d, o) => world.servePayload(d, o), revision, EDGE_QUERY);
    assert.ok(edges.demands > 0);
    const expectedEdges = edgeRows(world, e => e.since >= 2012);
    assert.ok(expectedEdges.length > 0);
    assert.deepEqual(edges.rows, expectedEdges);
    // Loaded, a second ask needs nothing. The session over the whole graph answers the same rows.
    assert.equal((await ask(both.store, (d, o) => world.servePayload(d, o), revision, NODE_QUERY)).demands, 0);
    assert.deepEqual((await ask(both.ref, d => world.referencePayload(d), revision, NODE_QUERY)).rows, expectedNodes);
  } finally { await both.close(); }
}, {skip: canQuery || requireQuery ? false : queryReason});

scenario('query: under a small budget the rows are the same and the columns are demanded again', async world => {
  const wide = await openBoth(world, {payloadBudget: 1 << 30});
  let bytes;
  try {
    const revision = world.revision();
    await ask(wide.store, (d, o) => world.servePayload(d, o), revision, NODE_QUERY);
    await ask(wide.store, (d, o) => world.servePayload(d, o), revision, EDGE_QUERY);
    bytes = (await wide.store.memory()).payload.bytes;
  } finally { await wide.close(); }
  const budget = Math.floor(bytes / 3);
  const both = await openBoth(world, {payloadBudget: budget});
  try {
    const revision = world.revision();
    const asked = [];
    for (const [text, expected] of [[NODE_QUERY, nodeRows(world, n => n.loc >= 50)], [EDGE_QUERY, edgeRows(world, e => e.since >= 2012)],
      [NODE_QUERY, nodeRows(world, n => n.loc >= 50)], [EDGE_QUERY, edgeRows(world, e => e.since >= 2012)]]) {
      const answer = await ask(both.store, (d, o) => world.servePayload(d, o), revision, text);
      assert.deepEqual(answer.rows, expected, text);
      asked.push(answer.demands);
      assert.ok((await both.store.memory()).payload.bytes <= budget);
    }
    assert.ok(asked[2] > 0 && asked[3] > 0, `evicted columns are demanded again: ${asked}`);
    assert.ok((await both.store.memory()).payload.evicted.nodes > 0);
  } finally { await both.close(); }
}, {skip: canQuery || requireQuery ? false : queryReason});

// ---- keys the payload owns ----

scenario('reserved keys: `weight` is the payload\'s, so the adapter never serves it and the engine refuses it as a key', async world => {
  const ring = world.graph.edges.find(e => e.weight !== undefined);
  assert.ok(ring, 'the generated graph has edges with a weight');
  // A row demand for an edge with a weight: the store holds `weight` among its properties; the adapter leaves the model's own keys out.
  const row = world.servePayload({columns: [], rows: {nodes: [], edges: [ring.id]}, round: 0});
  assert.equal(row.ok, true);
  assert.ok(!(ring.id in row.set.edges) || !('weight' in row.set.edges[ring.id]));
  assert.deepEqual(row.loaded.rows.edges, [ring.id]);
  // A column for a reserved key is refused by the adapter, and the engine refuses the key in a payload.
  const refused = world.servePayload({columns: [{on: 'edges', key: 'weight', kinds: ['calls']}], rows: {nodes: [], edges: []}, round: 0});
  assert.equal(refused.ok, false);
  assert.match(refused.error, /reserved/);
  const session = createSession(engine);
  try {
    await session.import({nodes: [{id: 'a', kind: 'k', label: 'a'}, {id: 'b', kind: 'k', label: 'b'}], edges: [{id: 'e', kind: 'x', source: 'a', target: 'b'}]});
    const answer = await session.payload({set: {edges: {e: {weight: 3}}}});
    assert.equal(answer.ok, false);
    assert.match(answer.error, /weight/);
    // The same row, as the adapter serves it, loads.
    assert.equal((await session.payload({set: row.set, loaded: row.loaded})).ok, true);
  } finally { await session.close(); }
});
