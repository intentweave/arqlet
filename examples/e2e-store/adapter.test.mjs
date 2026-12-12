// Unit tests of the harness's parts: the generator, the store's revision and indexes, and the adapter's blocks against the
// blocks of `referenceBlocks` (the engine's own reference adapter, over the whole graph), demand by demand.
//
//   node --test examples/e2e-store/adapter.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import {openEngine, World} from './host.mjs';
import {generateGraph} from './generate.mjs';
import {GraphStore} from './store.mjs';
import {SQL, byteOrder} from './adapter.mjs';

const engine = await openEngine();

test('the generator is deterministic for a seed and differs for another', () => {
  const a = generateGraph({seed: 7});
  assert.deepEqual(generateGraph({seed: 7}), a);
  assert.notDeepEqual(generateGraph({seed: 8}).graph, a.graph);
});

test('the generated graph has what an adapter must answer for', () => {
  const {graph, landmarks} = generateGraph({seed: 1});
  const ids = new Set(graph.nodes.map(n => n.id));
  assert.equal(ids.size, graph.nodes.length, 'node ids are unique');
  assert.equal(new Set(graph.edges.map(e => e.id)).size, graph.edges.length, 'edge ids are unique');
  const pair = e => `${e.source}\0${e.target}`;
  const seen = new Map();
  for (const e of graph.edges) seen.set(pair(e), (seen.get(pair(e)) ?? 0) + 1);
  assert.ok([...seen.values()].some(n => n > 1), 'parallel edges');
  assert.ok(graph.edges.some(e => e.source === e.target), 'a self-loop');
  assert.ok(graph.edges.some(e => e.target !== null && !ids.has(e.target)), 'an unresolved edge');
  assert.ok(graph.edges.some(e => e.target === null), 'an edge with no target');
  // A cycle: the triangle is a directed cycle.
  const [a, b, c] = landmarks.triangle;
  for (const [s, t] of [[a, b], [b, c], [c, a]]) assert.ok(graph.edges.some(e => e.source === s && e.target === t));
  // Deep containment: the leaf is thirteen levels below no parent.
  const parentOf = new Map(graph.nodes.map(n => [n.id, n.parentId]));
  let depth = 0;
  for (let at = landmarks.deepLeaf; parentOf.get(at); at = parentOf.get(at)) depth++;
  assert.equal(depth, 12);
  assert.equal(graph.nodes.filter(n => n.kind === 'tag').length, 154, 'a kind with 154 members');
  assert.ok(graph.edges.filter(e => e.source === 'hub' || e.target === 'hub').length >= 100, 'a hub');
});

test('every write moves the store revision', () => {
  const store = new GraphStore().load({nodes: [{id: 'a', kind: 'k', label: 'a'}, {id: 'b', kind: 'k', label: 'b'}], edges: []});
  const seen = [store.revision()];
  const step = write => { write(); seen.push(store.revision()); };
  step(() => store.insertNode({id: 'c', kind: 'k', label: 'c'}));
  step(() => store.insertEdge({id: 'e1', kind: 'x', source: 'a', target: 'b'}));
  step(() => store.setParent('c', 'a'));
  step(() => store.removeEdge('e1'));
  step(() => store.removeNode('c'));
  assert.deepEqual(seen, [...seen].sort((x, y) => x - y));
  assert.equal(new Set(seen).size, seen.length, 'each write gave a revision not seen before');
  const unchanged = store.revision();
  store.removeEdge('no-such-edge');
  assert.equal(store.revision(), unchanged, 'a delete that deletes nothing is no write');
  store.close();
});

test('every statement of the adapter is answered from an index, not by a scan of a table', () => {
  const store = new GraphStore();
  try {
    for (const [name, sql] of Object.entries(SQL)) {
      const parameters = (sql.match(/\?/g) ?? []).map((_, i) => (name === 'kindPage' && i === 2 ? 5 : name.startsWith('kind') ? 'k' : '[]'));
      const plan = store.db.prepare(`EXPLAIN QUERY PLAN ${sql}`).all(...parameters).map(r => r.detail);
      // The only scans allowed: the list of ids (`json_each`) and the recursive CTE `up`; no sort on a base table.
      const scans = plan.filter(d => /^SCAN\b/.test(d) && !/^SCAN (json_each|up)\b/.test(d));
      assert.deepEqual(scans, [], `${name} scans: ${plan.join(' | ')}`);
      assert.ok(!plan.some(d => /USE TEMP B-TREE/.test(d) && /\b(entities|relationships)\b/.test(d)), `${name} sorts a base table: ${plan.join(' | ')}`);
    }
  } finally { store.close(); }
});

// ---- the blocks, against referenceBlocks over the whole graph ----

// The order of the edges of a block is the store's order of edge ids here and the graph's order there; every other field is compared as it is.
const normalized = block => ({...block, edges: [...block.edges ?? []].sort((x, y) => byteOrder(x.id, y.id))});
const sameBlocks = (world, demands, label) => {
  const reference = engine({op: 'referenceBlocks', graph: world.graph, revision: world.revision(), demands});
  return Promise.resolve(reference).then(expected => {
    assert.equal(expected.ok, true, label);
    const answered = world.adapter.answer(demands);
    assert.equal(answered.ok, true, label);
    assert.deepEqual(answered.blocks.map(normalized), expected.blocks.map(normalized), label);
  });
};

test('adjacency blocks equal the reference blocks', async () => {
  const world = new World({seed: 3});
  try {
    const {landmarks, graph} = world;
    const pickIds = [
      [landmarks.triangle[0]], landmarks.triangle, landmarks.ring, [landmarks.selfLoop], landmarks.parallel, ['hub'], landmarks.hubNeighbours.slice(0, 20),
      ['no-such-node'], ['no-such-node', 'hub', 'ghost/g00'], ['app'], ['mod00', 'mod01'], [landmarks.deepRoot, landmarks.deepLeaf], ['tag/😀', 'tag/ｚ'],
    ];
    for (const ids of pickIds) await sameBlocks(world, [{on: 'adjacency', ids, direction: 'both'}], `adjacency of ${ids.slice(0, 3)}`);
    // With children (a subtree level), for containers, leaves and ids that do not exist.
    for (const ids of [['app'], ['mod03'], [landmarks.deepRoot], ['deep/d05', 'deep/leaf'], ['mod00/f000'], ['no-such-node']]) {
      await sameBlocks(world, [{on: 'adjacency', ids, direction: 'both', children: true}], `children of ${ids}`);
    }
    // Several demands in one call, and an edge with an end that is a container.
    await sameBlocks(world, [{on: 'adjacency', ids: ['mod00'], direction: 'both'}, {on: 'adjacency', ids: [graph.nodes[40].id], direction: 'both'}], 'two demands');
  } finally { world.close(); }
});

test('kind blocks equal the reference blocks, whole and by page', async () => {
  const world = new World({seed: 3});
  try {
    await sameBlocks(world, [{on: 'kind', kinds: ['module']}], 'a small kind');
    await sameBlocks(world, [{on: 'kind', kinds: ['type', 'layer', 'no-such-kind'], limit: 1000}], 'several kinds and one that does not exist');
    // Pages of 40 through the tags in byte order, each with the cursor the page before ended at.
    let after;
    for (let page = 0; page < 5; page++) {
      const demand = {on: 'kind', kinds: ['tag'], limit: 40, ...(after ? {after: {tag: after}} : {})};
      await sameBlocks(world, [demand], `page ${page}`);
      const block = world.adapter.answer([demand]).blocks[0];
      after = block.byKind.tag.at(-1);
      assert.equal(block.more?.includes('tag') ?? false, page < 3, 'more to come until the last page');
    }
  } finally { world.close(); }
});

test('a host that expects another revision gets nothing, not blocks of the wrong revision', () => {
  const world = new World({seed: 3});
  try {
    const old = world.revision();
    world.insertEdge({id: 'e-new', kind: 'calls', source: 'hub', target: 'app'});
    const answer = world.adapter.answer([{on: 'adjacency', ids: ['hub'], direction: 'both'}], {revision: old});
    assert.deepEqual(answer, {ok: false, error: 'stale', storeRevision: world.revision()});
    assert.equal(world.adapter.answer([{on: 'adjacency', ids: ['hub'], direction: 'both'}], {revision: world.revision()}).ok, true);
  } finally { world.close(); }
});
