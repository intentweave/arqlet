// The demand protocol (#278) on the real engine built with the cargo feature `query`: the session answers a demand, the source
// cache satisfies it through `loadProperties`, and the answers are those of a session with every property loaded up front.
// Needs `arqlet-engine-query.wasm` beside this module (`sh apps/playground/build.sh`), else the tests are skipped.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {existsSync} from 'node:fs';
import {queryWasmUrl, loadEngine} from './engine.js';
import {createSession} from './session.js';
import {createSourceCache} from './source-cache.js';

const has = existsSync(queryWasmUrl);
const graph = {
  nodes: [
    {id: 'pkg', kind: 'package', label: 'pkg'},
    ...['a', 'b', 'c', 'd'].map(id => ({id, kind: 'fn', label: `fn ${id}`, parentId: 'pkg'})),
  ],
  edges: [{id: 'ab', kind: 'calls', source: 'a', target: 'b'}, {id: 'bc', kind: 'calls', source: 'b', target: 'c'}, {id: 'cd', kind: 'calls', source: 'c', target: 'd'}],
};
const everything = {
  nodes: {a: {loc: 5, k: 'loc'}, b: {loc: 50, owner: 'x', k: 'owner'}, c: {loc: 500}, d: {owner: 'y', k: 'loc', loc: 9}},
  edges: {ab: {since: 1}, bc: {since: 2}, cd: {since: 3}},
};

// A source that counts what it was asked for.
function source(revision = 1) {
  const asked = [];
  return {
    asked,
    latestRevision: async () => revision,
    loadRevision: async () => ({revision, graph}),
    loadProperties: async (_id, rev, ids, keys) => {
      asked.push({ids, keys});
      const pick = (table, list) => Object.fromEntries(list.filter(id => table[id]).map(id =>
        [id, Object.fromEntries(Object.entries(table[id]).filter(([k]) => keys === null || keys.includes(k)))]));
      return {nodes: pick(everything.nodes, ids.nodes), edges: pick(everything.edges, ids.edges)};
    },
  };
}

const queries = [
  // First: the computed key asks for rows, which later queries then find loaded.
  ['MATCH (f:fn) WHERE f.k IS NOT NULL RETURN f.id, f[f.k] AS v ORDER BY f.id', {}],
  ['MATCH (f:fn) WHERE f.loc > 10 RETURN f.id ORDER BY f.id', {}],
  ['MATCH (x)-[r:calls]->(y) WHERE r.since >= 2 RETURN x.id, y.id, r.since ORDER BY r.since', {}],
  ['MATCH (f:fn) RETURN f.id, f[$key] AS v ORDER BY f.id', {params: {key: 'owner'}}],
];

test('the session answers a demand for a property that is not loaded, never null', {skip: !has}, async () => {
  const session = createSession(await loadEngine({query: true}), {resident: true});
  await session.import(graph);
  // Before `loaded` the session is complete and empty: a missing key is null, as always.
  assert.equal((await session.query('MATCH (f:fn) RETURN f.loc')).ok, true);
  assert.equal((await session.payload({loaded: {}})).ok, true);
  const answer = await session.query('MATCH (f:fn) WHERE f.loc > 10 RETURN f.id');
  assert.equal(answer.ok, false);
  assert.deepEqual(answer.demand, {columns: [{on: 'nodes', key: 'loc', ids: ['a', 'b', 'c', 'd']}], rows: {nodes: [], edges: []}, round: 1});
  assert.equal(answer.demandSize, 4);
  const refused = await session.query('MATCH (f:fn) WHERE f.loc > 10 RETURN f.id', {maxDemand: 3});
  assert.deepEqual([refused.ok, refused.demandSize, refused.maxDemand], [false, 4, 3]);
  const details = await session.details({nodeId: 'a'});
  assert.deepEqual(details.demand.rows, {nodes: ['a'], edges: []});
  await session.close();
});

test('the source cache satisfies demands: the same answers as with every property loaded', {skip: !has}, async () => {
  const engine = await loadEngine({query: true});
  const reference = createSession(engine, {resident: true});
  await reference.import(graph);
  await reference.payload({set: everything});
  const src = source();
  const cache = createSourceCache({source: src, engine});
  for (const [text, init] of queries) {
    const want = await reference.query(text, init);
    assert.equal(want.ok, true, text);
    const got = await cache.query('s', text, init);
    assert.deepEqual(got.rows, want.rows, text);
  }
  // A key loaded once is not loaded again: the second pass reads nothing.
  const reads = src.asked.length;
  assert.ok(reads > 0);
  for (const [text, init] of queries) assert.equal((await cache.query('s', text, init)).ok, true);
  assert.equal(src.asked.length, reads);
  // Rows were demanded for the computed key (every key of those ids), keys named in the query by column.
  assert.ok(src.asked.some(a => a.keys === null));
  assert.ok(src.asked.some(a => Array.isArray(a.keys) && a.keys.includes('since')));
  await cache.close();
  await reference.close();
});

test('a revision without a payload releases what was loaded: the next query asks again', {skip: !has}, async () => {
  const engine = await loadEngine({query: true});
  let revision = 1;
  const src = {...source(), latestRevision: async () => revision,
    loadRevision: async () => ({revision, graph: revision === 1 ? graph : {...graph, nodes: [...graph.nodes, {id: 'e', kind: 'fn', label: 'fn e', parentId: 'pkg'}]}})};
  const cache = createSourceCache({source: src, engine});
  const text = 'MATCH (f:fn) WHERE f.loc > 10 RETURN f.id ORDER BY f.id';
  assert.deepEqual((await cache.query('s', text)).rows, [['b'], ['c']]);
  const before = src.asked.length;
  revision = 2;
  const after = await cache.query('s', text);
  assert.deepEqual(after.rows, [['b'], ['c']]);
  assert.ok(src.asked.length > before, 'asked again for the new revision');
  await cache.close();
});
