// Acceptance scenarios of the harness (#607), from the host's view. Each is a sequence of host steps (open, expand, page, evict,
// write to the store); the expected result is never read from the adapter. It is what the same request gives over
// `referenceBlocks` on the whole graph (the `Pair` runs every step on both and compares answers, snapshot and scene), and, where
// ADR 0043 says an expansion equals opening the larger scope at once, the larger scope opened on the whole graph.
//
//   node --test examples/e2e-store/scenarios.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import {createSession} from '../../packages/engine-client/session.js';
import {openEngine, capabilities, World, Pair} from './host.mjs';
import {byteOrder} from './adapter.mjs';
import {expectedScope, assertScope} from './oracle.mjs';

const engine = await openEngine();
const {earlyRefusal} = await capabilities(engine);
const requireViewLimit = process.env.E2E_REQUIRE_VIEW_LIMIT === '1';
const openEnds = {options: {appearance: {openEnds: 'unresolved'}}};

// Runs `body(world, pair)` on a fresh world, and closes what it opened.
const scenario = (name, body, options, skip = false) => test(name, {skip}, async () => {
  const world = new World(options);
  const pair = await Pair.open(engine, world);
  try { await body(world, pair); } finally { await pair.close(); world.close(); }
});

// The members, edges and open ends a scope session states: what "equal to opening the larger scope at once" compares.
const state = ({answer, exported, scene}) => ({
  graph: exported.graph, scene, stubs: answer.stubs, boundary: answer.boundary, boundaryCounts: answer.boundaryCounts,
  reparented: answer.reparented, completeness: answer.completeness,
});

// What the session states (members and internal edges from its exported snapshot, the cut from the answer) equals the independent
// walk of the oracle over the graph the store was loaded from. The oracle never reads the engine or the adapter.
async function assertOracle(world, pair, scope, answer, label) {
  assert.equal(answer.ok, true, `${label}: ${JSON.stringify(answer).slice(0, 200)}`);
  const exported = await pair.exportStore();
  assertScope(expectedScope(world.graph, scope), {graph: exported.sourceGraph, boundary: answer.boundary, boundaryCounts: answer.boundaryCounts, stubs: answer.stubs}, label);
}

// The counts of the kind blocks the store answered equal the graph's and SQL's own COUNT(*).
function assertKindCounts(world, kinds) {
  const blocks = world.answers.filter(b => b.on === 'kind');
  assert.ok(blocks.length > 0, 'the store answered kind blocks');
  for (const kind of kinds) {
    const expected = world.graph.nodes.filter(n => n.kind === kind).length;
    assert.equal(world.store.prepare('SELECT COUNT(*) AS n FROM entities WHERE kind = ?').get(kind).n, expected, `SQL count of ${kind}`);
    for (const b of blocks.filter(b => kind in b.kindCounts)) assert.equal(b.kindCounts[kind], expected, `kindCounts of ${kind}`);
  }
}

// A node of modest degree with an edge of the given kind of end, to start a small scope from.
function nodeWith(world, test) {
  const degree = new Map();
  for (const e of world.graph.edges) for (const end of [e.source, e.target]) if (end !== null) degree.set(end, (degree.get(end) ?? 0) + 1);
  const ids = new Set(world.graph.nodes.map(n => n.id));
  const found = world.graph.edges.find(e => test(e, ids) && ids.has(e.source) && e.source !== 'hub' && degree.get(e.source) <= 14);
  assert.ok(found, 'the generated graph has such a node');
  return found.source;
}

// A fresh session on the whole graph for the expected state of an unpaged expansion.
async function onWholeGraph(world, scope, expansion) {
  const session = createSession(engine);
  const load = world.referenceLoader(engine);
  const opened = await session.openScopeWith(scope, load, {revision: world.revision()});
  assert.equal(opened.ok, true);
  const expanded = await session.expandScopeWith(expansion, load, {storeRevision: world.revision()});
  const exported = await session.exportSnapshot();
  await session.close();
  return {answer: expanded, exported};
}

// ---- neighbourhood scopes ----

scenario('neighbourhood: open, expand the frontier, and the result equals the larger scope opened at once', async (world, pair) => {
  const unresolved = nodeWith(world, (e, ids) => e.target !== null && !ids.has(e.target));
  const noTarget = nodeWith(world, e => e.target === null);
  const scope = {kind: 'neighbourhood', anchors: [world.landmarks.selfLoop, unresolved, noTarget], hops: 1};
  const {store: opened} = await pair.open(scope);
  await assertOracle(world, pair, scope, opened, 'neighbourhood');
  assert.equal(opened.completeness.complete, false);
  // The cut has every kind of end: a stub, an edge to a node the store does not have, an edge with no target.
  assert.deepEqual([...new Set(opened.boundary.map(b => b.end))].sort(), ['noTarget', 'stub', 'unresolved']);

  // Expanding the frontier by 0 hops is the scope of one hop more; with a fresh layout the drawing is that of opening it at once.
  const {store: grown} = await pair.expand({layout: 'fresh'});
  assert.equal(grown.expanded, true);
  const seen = {answer: grown, exported: await pair.exportStore(), scene: await pair.store.scene()};
  const atOnce = await pair.openedAtOnce({...scope, hops: 2});
  assert.deepEqual(JSON.parse(JSON.stringify(state(seen))), state(atOnce));
  await assertOracle(world, pair, {...scope, hops: 2}, grown, 'neighbourhood, expanded');

  // A second step, by the patch path, from a node the walk has not reached.
  assert.equal((await pair.expand({at: [world.landmarks.triangle[2]], hops: 1})).store.ok, true);
});

scenario('neighbourhood: direction and edge kinds filter the walk; the cut holds the followed kinds only (#716)', async (world, pair) => {
  const scope = {kind: 'neighbourhood', anchors: [world.landmarks.triangle[1]], hops: 2, direction: 'out', edgeTypes: ['calls']};
  const {store: opened} = await pair.open(scope);
  await assertOracle(world, pair, scope, opened, 'direction out, kind calls');
  assert.ok(opened.boundary.length > 0);
  const grown = (await pair.expand({at: [world.landmarks.ring[0]], hops: 1, direction: 'in'})).store;
  // The expansion's walk is one hop from the ring node, against the edges coming in; the session is the union with the first scope,
  // and its cut keeps following the declared scope's edge kinds (an expansion does not extend them, #716).
  const union = expectedScope(world.graph, {kind: 'neighbourhood', anchors: [world.landmarks.ring[0]], hops: 1, direction: 'in'});
  const first = expectedScope(world.graph, scope);
  await assertOracle(world, pair, {kind: 'neighbourhood', anchors: [...new Set([...first.members, ...union.members])].sort(), hops: 0, edgeTypes: scope.edgeTypes}, grown, 'direction, expanded');

});

scenario('cycles, self-loops and parallel edges across the cut', async (world, pair) => {
  const [a, b] = world.landmarks.parallel;
  const {store: opened} = await pair.open({kind: 'neighbourhood', anchors: [a, world.landmarks.selfLoop, ...world.landmarks.ring], hops: 0}, openEnds);
  await assertOracle(world, pair, {kind: 'neighbourhood', anchors: [a, world.landmarks.selfLoop, ...world.landmarks.ring], hops: 0}, opened, 'cycle, self-loop, parallel');
  const edges = (await pair.exportStore()).sourceGraph.edges;
  assert.ok(edges.some(e => e.source === e.target), 'a self-loop is an internal edge');
  assert.ok(opened.boundary.filter(x => x.member === a && x.other === b).length >= 2, 'parallel edges across the cut are listed once each');
  const grown = (await pair.expand({at: [b], hops: 0})).store;
  await assertOracle(world, pair, {kind: 'neighbourhood', anchors: [a, b, world.landmarks.selfLoop, ...world.landmarks.ring], hops: 0}, grown, 'parallel edges become internal');
});

// Anchors on the cycles, self-loops and parallel edges, with every direction and edge-kind filter, equal the oracle's walk.
scenario('oracle: neighbourhoods around cycles, self-loops and parallel edges, every direction and kind filter', async (world, pair) => {
  const {triangle, ring, selfLoop, parallel} = world.landmarks;
  const scopes = [];
  for (const anchors of [[triangle[0]], ring, [selfLoop], parallel, [world.landmarks.hub]]) {
    for (const hops of [0, 1, 2]) {
      for (const direction of ['out', 'in', 'both']) {
        for (const edgeTypes of [undefined, ['calls'], ['owns', 'recurses']]) scopes.push({kind: 'neighbourhood', anchors, hops, direction, ...(edgeTypes ? {edgeTypes} : {})});
      }
    }
  }
  for (const [i, scope] of scopes.entries()) {
    const {store: answer} = await pair.open(scope, {maxDemand: 20000}, `open ${i}`);
    await assertOracle(world, pair, scope, answer, `neighbourhood ${JSON.stringify(scope)}`);
  }
});

// ---- subtree scopes ----

scenario('subtree: one level per round, the cut by depth, expansion by containment', async (world, pair) => {
  const scope = {kind: 'subtree', root: world.landmarks.deepRoot, depth: 4};
  const {store: opened} = await pair.open(scope);
  await assertOracle(world, pair, scope, opened, 'subtree');
  assert.ok(opened.rounds >= 5, 'a level per round');
  assert.ok(opened.stubs.some(s => s.reasons.includes('child')), 'the cut by depth leaves child stubs');
  const {store: grown} = await pair.expand({layout: 'fresh'});
  assert.equal(grown.expanded, true);
  const seen = {answer: grown, exported: await pair.exportStore(), scene: await pair.store.scene()};
  assert.deepEqual(JSON.parse(JSON.stringify(state(seen))), state(await pair.openedAtOnce({...scope, depth: 5})));
  await assertOracle(world, pair, {...scope, depth: 5}, grown, 'subtree, expanded');
  const {store: whole} = await pair.expand({moreDepth: 20});
  await assertOracle(world, pair, {kind: 'subtree', root: world.landmarks.deepRoot}, whole, 'subtree, whole');
  assert.ok((await pair.exportStore()).sourceGraph.nodes.some(n => n.id === world.landmarks.deepLeaf), 'the leaf of the deep chain is a member');
});

scenario('subtree: a container with edges across its border', async (world, pair) => {
  const {store: opened} = await pair.open({kind: 'subtree', root: world.landmarks.modules[3]}, openEnds);
  await assertOracle(world, pair, {kind: 'subtree', root: world.landmarks.modules[3]}, opened, 'subtree of a module');
  assert.ok(opened.boundary.length > 0);
  assert.ok(opened.stubs.some(s => s.reasons.includes('ancestor')), 'the chain above the root is stubs');
  assert.deepEqual(opened.reparented.map(r => r.id), [world.landmarks.modules[3]]);
});

scenario('oracle: subtrees at several roots and depths', async (world, pair) => {
  for (const root of ['app', ...world.landmarks.modules.slice(0, 4), 'hub', world.landmarks.deepRoot, 'deep/d06']) {
    for (const depth of [undefined, 0, 1, 2]) {
      const scope = {kind: 'subtree', root, ...(depth === undefined ? {} : {depth})};
      const {store: answer} = await pair.open(scope, {}, `open ${root} ${depth}`);
      await assertOracle(world, pair, scope, answer, JSON.stringify(scope));
    }
  }
});

// ---- subtree blocks (#765): the whole subtree in one demand round ----

// The demand rounds a scope takes over the store's adapter, with or without the host's announcement of subtree blocks.
async function roundsOf(world, scope, init = {}) {
  const session = createSession(engine);
  try {
    const before = world.demands.length;
    const answer = await session.openScopeWith(scope, world.storeLoader(), {revision: world.revision(), ...init});
    return {answer, rounds: world.demands.length - before, blocks: world.demands.slice(before).flatMap(d => d.blocks.map(b => b.on))};
  } finally { await session.close(); }
}

scenario('subtree blocks: a deep chain in one round, equal to the level-by-level protocol and to the oracle', async (world, pair) => {
  for (const depth of [undefined, 0, 1, 7, 19]) {
    const scope = {kind: 'subtree', root: world.landmarks.deepRoot, ...(depth === undefined ? {} : {depth})};
    const levels = await roundsOf(world, scope, {maxRounds: 40});
    // The level-by-level protocol of a chain this deep uses up the default of 20 rounds; the one block does not.
    if (depth === undefined || depth >= 19) assert.equal((await roundsOf(world, scope)).answer.error, 'demandRounds', `the default rounds, depth ${depth}`);
    const once = await roundsOf(world, scope, {subtreeBlocks: true});
    assert.equal(levels.rounds, Math.min(depth ?? 19, 19) + 1, `levels, depth ${depth}`);
    assert.equal(once.rounds, 1, `one round, depth ${depth}`);
    assert.deepEqual(once.blocks, ['subtree']);
    assert.ok(levels.blocks.every(b => b === 'adjacency'));
    // The store's session equals the reference's (referenceBlocks answers the same block) and the level-by-level one.
    const {store: opened} = await pair.open(scope, {subtreeBlocks: true}, `open ${depth}`);
    await assertOracle(world, pair, scope, opened, `subtree block, depth ${depth}`);
    assert.deepEqual({...levels.answer, rounds: 0}, {...JSON.parse(JSON.stringify(opened)), rounds: 0}, `answer, depth ${depth}`);
  }
}, {layers: 19});

scenario('subtree blocks: a container with edges across its border, and moreDepth and at by one block', async (world, pair) => {
  const root = world.landmarks.deepRoot;
  const scope = {kind: 'subtree', root, depth: 4};
  const {store: opened} = await pair.open(scope, {subtreeBlocks: true});
  await assertOracle(world, pair, scope, opened, 'depth 4');
  const before = world.demands.length;
  const {store: grown} = await pair.expand({moreDepth: 30}, {subtreeBlocks: true});
  assert.equal(world.demands.length - before, 1, 'the expansion asked for one block');
  await assertOracle(world, pair, {kind: 'subtree', root}, grown, 'moreDepth');
  const mod = world.landmarks.modules[3];
  const {store: module} = await pair.open({kind: 'subtree', root: mod}, {subtreeBlocks: true, ...openEnds});
  await assertOracle(world, pair, {kind: 'subtree', root: mod}, module, 'module');
  assert.ok(module.boundary.length > 0);
}, {layers: 19});

scenario('subtree blocks: a block that is stale or incomplete is refused and nothing is applied', async world => {
  const scope = {kind: 'subtree', root: world.landmarks.modules[3]};
  const cases = {
    stale: [answer => { for (const b of answer.blocks) b.revision = answer.revision + 1; }, 'stale'],
    'a descendant left out': [answer => { for (const b of answer.blocks) { b.ids.pop(); } }, 'blockMismatch'],
    'a child dropped': [answer => { for (const b of answer.blocks) { const k = Object.keys(b.children).find(id => b.children[id].length); b.children[k].pop(); b.childCounts[k] -= 1; } }, 'blockMismatch'],
  };
  for (const [name, [tamper, error]] of Object.entries(cases)) {
    const session = createSession(engine);
    try {
      const refused = await session.openScopeWith(scope, world.storeLoader({tamper}), {revision: world.revision(), subtreeBlocks: true});
      assert.equal(refused.error, error, `${name}: ${JSON.stringify(refused).slice(0, 200)}`);
      assert.equal(await session.exportSnapshot(), null, `${name}: nothing was applied`);
    } finally { await session.close(); }
  }
});

scenario('subtree blocks: the demand carries the size bound and the adapter refuses a subtree over it', async world => {
  const session = createSession(engine);
  try {
    const refused = await session.openScopeWith({kind: 'subtree', root: world.landmarks.deepRoot}, world.storeLoader(),
      {revision: world.revision(), subtreeBlocks: true, budget: {nodes: 5}});
    assert.equal(refused.ok, false);
    assert.equal(refused.error, 'tooLarge', JSON.stringify(refused).slice(0, 200));
    assert.equal(world.demands.at(-1).blocks[0].limit, 5);
    assert.equal(await session.exportSnapshot(), null, 'nothing was applied');
  } finally { await session.close(); }
}, {layers: 19});

scenario('subtree blocks: the adapter answers one recursive query for the subtree', async world => {
  const queries = [];
  const original = world.store.prepare.bind(world.store);
  world.store.prepare = sql => { queries.push(sql); return original(sql); };
  const {rounds} = await roundsOf(world, {kind: 'subtree', root: world.landmarks.deepRoot}, {subtreeBlocks: true});
  assert.equal(rounds, 1);
  assert.equal(queries.filter(q => /WITH RECURSIVE down/.test(q)).length, 1, 'one query walks the containment');
  assert.equal(queries.filter(q => q.includes('FROM entities WHERE parent IN')).length, 1, 'the children come from one query too');
}, {layers: 19});

// ---- labels scopes and kind paging ----

scenario('labels: a kind, anchored with hops, and moreKinds', async (world, pair) => {
  const {store: modules} = await pair.open({kind: 'labels', kinds: ['module']}, openEnds);
  await assertOracle(world, pair, {kind: 'labels', kinds: ['module']}, modules, 'labels: module');
  assertKindCounts(world, ['module']);
  assert.equal((await pair.exportStore()).sourceGraph.nodes.length, world.landmarks.modules.length + 1, 'every module, and the app');
  const scope = {kind: 'labels', kinds: ['fn'], anchors: [world.landmarks.triangle[0]], hops: 2};
  const {store: anchored} = await pair.open(scope);
  await assertOracle(world, pair, scope, anchored, 'labels: fn around an anchor');
  const {store: more} = await pair.expand({moreKinds: ['type'], layout: 'fresh'});
  assert.equal(more.ok, true);
  const seen = {answer: more, exported: await pair.exportStore(), scene: await pair.store.scene()};
  assert.deepEqual(JSON.parse(JSON.stringify(state(seen))), state(await pair.openedAtOnce({...scope, kinds: ['fn', 'type']})));
  await assertOracle(world, pair, {...scope, kinds: ['fn', 'type']}, more, 'labels: moreKinds');
});

scenario('kind paging: pages by byte order of the ids, and the cursor is the last id of the page before', async (world, pair) => {
  const tags = world.graph.nodes.filter(n => n.kind === 'tag').map(n => n.id);
  const odd = ['tag/ｚ', 'tag/😀'];
  assert.notDeepEqual([...odd].sort(), [...odd].sort(byteOrder), 'the fixture has ids that a string compare orders differently from UTF-8');
  const expected = [...tags].sort(byteOrder);
  world.demands.length = 0;
  const {store: opened} = await pair.open({kind: 'labels', kinds: ['tag']}, {maxDemand: 40, ...openEnds});
  await assertOracle(world, pair, {kind: 'labels', kinds: ['tag']}, opened, 'labels: tag');
  assertKindCounts(world, ['tag']);
  assert.equal(tags.length, 154, 'the fixture: a kind with 154 members');
  assert.equal((await pair.exportStore()).sourceGraph.nodes.length, tags.length, 'every tag is a member');
  // The kind demands the store saw: the first has no cursor, each next one the last id of the page before, in byte order.
  const kindDemands = world.demands.flatMap(d => d.blocks).filter(b => b.on === 'kind' && b.after);
  assert.ok(kindDemands.length >= 3, 'a kind of 154 ids at 40 a page takes several pages');
  kindDemands.forEach((d, i) => { assert.equal(d.after.tag, expected[40 * (i + 1) - 1]); assert.equal(d.limit, 40); });
});

// ---- hubs: paged expansion ----

const hubPages = (world, pair, anchor, limit) => async () => {
  const {store: opened} = await pair.open({kind: 'neighbourhood', anchors: [anchor], hops: 0});
  assert.equal(opened.ok, true);
  let after;
  let pages = 0;
  do {
    const {store: page} = await pair.expand({at: [world.landmarks.hub], hops: 1, limit, maxNew: limit + 20, ...(after ? {after} : {})});
    assert.equal(page.ok, true, JSON.stringify(page));
    assert.ok(page.page.limit === limit && page.added.nodes <= limit + 1, 'a page brings at most `limit` members (and the hub when it was a stub)');
    pages++;
    after = page.page.next ?? undefined;
    if (after) assert.equal(page.page.storeRevision, world.revision());
  } while (after && pages < 50);
  assert.ok(pages >= 3, 'the hub takes several pages');
  // The pages together are the unpaged expansion of the hub.
  const joined = await pair.exportStore();
  const whole = await onWholeGraph(world, {kind: 'neighbourhood', anchors: [anchor], hops: 0}, {at: [world.landmarks.hub], hops: 1});
  assert.deepEqual(joined.graph.nodes.map(n => n.id).sort(), whole.exported.graph.nodes.map(n => n.id).sort());
  assert.deepEqual(joined.graph.edges.map(e => e.id).sort(), whole.exported.graph.edges.map(e => e.id).sort());
  assert.deepEqual(joined.partial.stubs, whole.exported.partial.stubs);
  assert.deepEqual(joined.partial.boundary, whole.exported.partial.boundary);
};
scenario('hub paging: the hub is a stub, and pages of 40 join to the unpaged expansion', (world, pair) => hubPages(world, pair, world.landmarks.hubNeighbours[0], 40)());
scenario('hub paging: the hub is a member', (world, pair) => hubPages(world, pair, 'hub', 40)());

scenario('hub paging: a step over maxNew is refused with its size and changes nothing', async (world, pair) => {
  await pair.open({kind: 'neighbourhood', anchors: [world.landmarks.hubNeighbours[0]], hops: 0});
  const before = await pair.exportStore();
  const {store: refused} = await pair.expand({at: [world.landmarks.hub], hops: 1, maxNew: 20});
  assert.equal(refused.ok, false);
  assert.equal(refused.error, 'expansionTooLarge');
  assert.ok(refused.wanted > 20 && refused.limit === 20 && refused.boundaryCounts.length > 0);
  assert.deepEqual(await pair.exportStore(), before);
});

scenario('hub paging: a store that moved between pages gives a stale cursor, never a skipped edge', async (world, pair) => {
  const hub = world.landmarks.hub;
  const scope = {kind: 'neighbourhood', anchors: [world.landmarks.hubNeighbours[0]], hops: 0};
  await pair.open(scope);
  const {store: first} = await pair.expand({at: [hub], hops: 1, limit: 40});
  assert.equal(first.ok, true);
  const cursor = first.page.next;
  const before = await pair.exportStore();

  // A write lands below the cursor (an edge id that sorts first), to a node that is not a neighbour yet.
  const stranger = world.graph.nodes.find(n => n.kind === 'type').id;
  const oldRevision = world.revision();
  world.insertEdge({id: 'e00000', kind: 'calls', source: hub, target: stranger});
  assert.notEqual(world.revision(), oldRevision, 'a write moves the store revision');
  assert.ok(byteOrder('e00000', cursor) < 0);

  // The host that does not know the store moved sends the revision of its session: the adapter itself sees that the store
  // has moved past it and answers `stale` (no blocks), and the engine passes that on.
  const page = {at: [hub], hops: 1, limit: 40, after: cursor};
  const blind = await pair.expand(page, {storeRevision: oldRevision}, 'blind page');
  assert.equal(blind.store.error, 'stale');
  // A host that knows it moved says so, and the engine refuses the cursor.
  const aware = await pair.expand(page, {storeRevision: world.revision()}, 'aware page');
  assert.equal(aware.store.error, 'stale');
  assert.equal(aware.store.storeRevision, oldRevision);
  // A cursor without a revision is refused too.
  const none = await pair.expand(page, {storeRevision: undefined}, 'page without a revision');
  assert.equal(none.store.error, 'scope');
  assert.deepEqual(await pair.exportStore(), before, 'every refusal left the session as it was');

  // The host opens the scope again at the new revision and starts the pages over: the new edge is on the first page.
  await pair.open(scope);
  const {store: again} = await pair.expand({at: [hub], hops: 1, limit: 40});
  assert.equal(again.ok, true);
  assert.ok((await pair.exportStore()).sourceGraph.edges.some(e => e.id === 'e00000'), 'the edge below the old cursor is in the first page');
});

// ---- eviction ----

scenario('eviction: a node budget evicts what is far from the declared scope, and expanding it again restores the state', async (world, pair) => {
  const anchor = world.landmarks.triangle[0];
  const scope = {kind: 'neighbourhood', anchors: [anchor], hops: 1};
  await pair.open(scope);
  const size = (await pair.exportStore()).sourceGraph.nodes.length;
  const budget = size + 2;
  const {store: opened} = await pair.open(scope, {budget: {nodes: budget}});
  assert.equal(opened.ok, true);
  assert.deepEqual([opened.budget, opened.scopeSize.nodes], [{nodes: budget}, size]);
  assert.equal((await pair.exportStore()).sourceGraph.nodes.length, size);

  // One stub after the other joins: the budget has room for two, then the farthest members that are not pinned go.
  const stubs = opened.stubs.filter(s => s.reasons.includes('boundary')).map(s => s.id);
  assert.ok(stubs.length >= 4);
  // The typed answers carry `evicted` and `scopeSize` (#618); the snapshot's eviction record says the same.
  const evictedIds = async () => ((await pair.exportStore()).partial.evictions ?? []).flatMap(e => e.ids);
  const evictedByAnswers = [];
  for (const id of stubs.slice(0, 4)) {
    const {store: step} = await pair.expand({at: [id]});
    assert.equal(step.ok, true, JSON.stringify(step).slice(0, 300));
    assert.ok((await pair.exportStore()).sourceGraph.nodes.length <= budget, 'the budget holds');
    assert.equal(step.scopeSize.nodes, (await pair.exportStore()).sourceGraph.nodes.length);
    evictedByAnswers.push(...(step.evicted ?? []));
  }
  assert.ok((await evictedIds()).length >= 1, 'a budget that is exceeded evicts');
  assert.deepEqual(evictedByAnswers.sort(), (await evictedIds()).sort());

  // Evict one on purpose and bring it back: the state is the one before (members, edges, cut), the drawing laid out afresh.
  const last = stubs[3];
  const before = await pair.exportStore();
  const {store: dropped} = await pair.evict({drop: [last], layout: 'fresh'});
  assert.equal(dropped.ok, true);
  assert.deepEqual(dropped.evicted, [last]);
  assert.deepEqual((await evictedIds()).slice(-1), [last]);
  const {store: back} = await pair.expand({at: [last], layout: 'fresh'});
  assert.equal(back.ok, true);
  const after = await pair.exportStore();
  assert.deepEqual(after.sourceGraph.nodes.map(n => n.id).sort(), before.sourceGraph.nodes.map(n => n.id).sort());
  assert.deepEqual(after.partial.stubs, before.partial.stubs);
  assert.deepEqual(after.partial.boundary, before.partial.boundary);
});

// A pinned scope and `keep`: members of the declared scope are never evicted, even on request.
scenario('eviction: the declared scope is never evicted', async (world, pair) => {
  const anchor = world.landmarks.triangle[0];
  await pair.open({kind: 'neighbourhood', anchors: [anchor], hops: 1});
  const {store: refused} = await pair.evict({drop: [anchor]});
  assert.equal(refused.ok, false);
  assert.deepEqual(refused.pinned, [anchor]);
});

scenario('eviction: a budget the declared scope does not fit in is refused', async (world, pair) => {
  const {store: refused} = await pair.open({kind: 'neighbourhood', anchors: [world.landmarks.triangle[0]], hops: 2}, {budget: {nodes: 2}});
  assert.equal(refused.ok, false);
  assert.equal(refused.error, 'budget');
});

// ---- refusals ----

scenario('refusal: viewLimit, the scope is over the view limit before its blocks are all loaded', async (world, pair) => {
  assert.ok(earlyRefusal, 'E2E_REQUIRE_VIEW_LIMIT=1: this engine lacks the early viewLimit refusal and `layout: defer` (#609)');
  const {store: subtree} = await pair.open({kind: 'subtree', root: 'wide'});
  assert.equal(subtree.error, 'viewLimit');
  assert.equal(subtree.limit, 10000);
  assert.equal(subtree.atLeast, true);
  const {store: labels} = await pair.open({kind: 'labels', kinds: ['leaf']});
  assert.equal(labels.error, 'viewLimit');
  assert.equal(await pair.store.exportSnapshot(), null, 'nothing was opened');
}, {wide: 10100}, !earlyRefusal && !requireViewLimit && 'needs the early viewLimit refusal of #609 (not in this engine)');

scenario('refusal: an unknown anchor, a demand over maxDemand, the host\'s cap on rounds', async (world, pair) => {
  assert.equal((await pair.open({kind: 'neighbourhood', anchors: ['no-such-node'], hops: 1})).store.error, 'unknownAnchor');
  assert.equal((await pair.open({kind: 'neighbourhood', anchors: world.landmarks.ring, hops: 1}, {maxDemand: 2})).store.error, 'demandTooLarge');
  assert.equal((await pair.open({kind: 'subtree', root: world.landmarks.deepRoot}, {maxRounds: 3})).store.error, 'demandRounds');
});

// A faulty host: the adapter's answer is changed on its way to the engine. The engine must refuse it, apply nothing, and the
// session must stay as it was.
const tampers = {
  'an edge dropped from an adjacency block': {scope: {kind: 'neighbourhood', anchors: ['mod03/f005'], hops: 1}, tamper: answer => {
    for (const b of answer.blocks) if (b.on === 'adjacency' && b.edges.length) b.edges.pop();
  }},
  'a count that is not the list': {scope: {kind: 'neighbourhood', anchors: ['mod03/f005'], hops: 1}, tamper: answer => {
    for (const b of answer.blocks) if (b.on === 'adjacency') for (const id of Object.keys(b.counts)) b.counts[id].out += 1;
  }},
  'a child dropped from a subtree block': {scope: {kind: 'subtree', root: 'mod03'}, tamper: answer => {
    for (const b of answer.blocks) if (b.children?.mod03) { b.children.mod03.pop(); b.childCounts.mod03 -= 1; }
  }},
  'an id dropped from a kind list': {scope: {kind: 'labels', kinds: ['module']}, tamper: answer => {
    for (const b of answer.blocks) if (b.on === 'kind') b.byKind.module.pop();
  }},
  'a node that is neither present nor missing': {scope: {kind: 'neighbourhood', anchors: ['mod03/f005'], hops: 1}, tamper: answer => {
    for (const b of answer.blocks) if (b.on === 'adjacency') b.nodes = b.nodes.filter(n => n.id !== 'mod03/f006');
  }},
};
for (const [name, {scope, tamper}] of Object.entries(tampers)) {
  scenario(`refusal: blockMismatch, ${name}`, async world => {
    const session = createSession(engine);
    try {
      const refused = await session.openScopeWith(scope, world.storeLoader({tamper}), {revision: world.revision()});
      assert.equal(refused.ok, false);
      assert.equal(refused.error, 'blockMismatch', JSON.stringify(refused).slice(0, 300));
      assert.equal(await session.exportSnapshot(), null, 'nothing was applied');
      // The same request with the untampered adapter opens.
      assert.equal((await session.openScopeWith(scope, world.storeLoader(), {revision: world.revision()})).ok, true);
    } finally { await session.close(); }
  });
}

scenario('refusal: a tampered expansion and blocks of another revision leave the session as it was', async (world, pair) => {
  const scope = {kind: 'neighbourhood', anchors: ['mod03/f005'], hops: 1};
  await pair.open(scope);
  const before = await pair.exportStore();
  const tampered = await pair.store.expandScopeWith({}, world.storeLoader({tamper: answer => { for (const b of answer.blocks) b.counts && Object.values(b.counts).forEach(c => { c.in += 1; }); }}),
    {storeRevision: world.revision()});
  assert.equal(tampered.error, 'blockMismatch');
  const old = world.revision();
  const stale = await pair.store.expandScopeWith({}, world.storeLoader({tamper: answer => { for (const b of answer.blocks) b.revision = old - 1; }}), {storeRevision: old});
  assert.equal(stale.error, 'stale');
  assert.deepEqual(await pair.exportStore(), before);
});

// ---- not in 0.16 ----

// ---- refresh by diff (#585, ADR 0043) ----

scenario('refresh by diff: after store writes, refreshScope brings the session to the new revision and equals a scope opened there', async (world, pair) => {
  const anchor = nodeWith(world, e => e.target !== null);
  const scope = {kind: 'neighbourhood', anchors: [anchor], hops: 1};
  const {store: opened} = await pair.open(scope, openEnds);
  await assertOracle(world, pair, scope, opened, 'before the writes');
  const before = expectedScope(world.graph, scope);
  assert.ok(before.edges.length > 0, 'the scope has an internal edge to remove');
  const stranger = world.graph.nodes.map(n => n.id).find(id => !before.members.includes(id));

  // Nothing written: the store has not moved, there is nothing to do.
  const idle = await pair.store.refreshScopeWith(world.revision(), undefined, world.storeLoader());
  assert.deepEqual([idle.ok, idle.refreshed, idle.changed], [true, false, false]);

  // The store moves twice: an internal edge goes, and a node outside the scope gets an edge to the anchor (it joins).
  const oldRevision = world.revision();
  world.removeEdge(before.edges[0]);
  world.insertEdge({id: 'e-refresh-1', kind: 'calls', source: anchor, target: stranger});
  assert.ok(world.revision() > oldRevision);

  // The patch path: the members, the cut and the counts are the oracle's at the new revision.
  const {store: refreshed} = await pair.refresh();
  assert.equal(refreshed.ok, true, JSON.stringify(refreshed).slice(0, 300));
  assert.deepEqual([refreshed.refreshed, refreshed.changed, refreshed.previousStoreRevision, refreshed.storeRevision],
    [true, true, oldRevision, world.revision()]);
  await assertOracle(world, pair, scope, refreshed, 'refreshed');
  const after = expectedScope(world.graph, scope);
  assert.ok(after.members.includes(stranger) && !after.edges.includes(before.edges[0]), 'the writes changed the scope');
  // It equals the scope opened afresh at the new revision (the drawing aside: the patch path keeps its own).
  const fresh = await pair.openedAtOnce(scope, openEnds);
  const record = ({answer, exported}) => ({
    nodes: exported.graph.nodes.map(n => n.id).sort(), edges: exported.graph.edges.map(e => e.id).sort(),
    stubs: answer.stubs, boundary: answer.boundary, boundaryCounts: answer.boundaryCounts, completeness: answer.completeness,
    reparented: answer.reparented, storeRevision: answer.storeRevision, partial: exported.partial,
  });
  const mine = {answer: refreshed, exported: await pair.exportStore()};
  assert.deepEqual(record({answer: mine.answer, exported: {graph: mine.exported.sourceGraph ?? mine.exported.graph, partial: mine.exported.partial}}),
    record({answer: fresh.answer, exported: {graph: fresh.exported.sourceGraph ?? fresh.exported.graph, partial: fresh.exported.partial}}));
  // The session reads at the new revision now: blocks of the old one are refused.
  const stale = await pair.store.refreshScopeWith(oldRevision, undefined, (demand, context) => world.adapter.answer(demand.blocks, {revision: oldRevision}));
  assert.equal(stale.error, 'stale');

  // A fresh layout: the scene is the scope opened afresh, byte for byte.
  world.insertEdge({id: 'e-refresh-2', kind: 'calls', source: stranger, target: anchor});
  const {store: again} = await pair.refresh({layout: 'fresh', options: openEnds.options});
  assert.equal(again.ok, true, JSON.stringify(again).slice(0, 300));
  await assertOracle(world, pair, scope, again, 'refreshed fresh');
  assert.deepStrictEqual(state(await pair.openedAtOnce(scope, openEnds)).scene, JSON.parse(JSON.stringify(await pair.store.scene())));
});

// ---- refresh by diff, the harness's own cases (#607): rows added, removed and changed, an edge moved, a stale scope, torn blocks,
// layout defer, a change outside the scope. The expected state is the oracle's walk over the graph the store was loaded from
// (never the engine's answer); the pair also checks that the adapter's session equals the reference's.

// The scope a refresh scenario starts from: one hop around a node with resolved edges.
async function refreshStart(world, pair) {
  const anchor = nodeWith(world, e => e.target !== null);
  const scope = {kind: 'neighbourhood', anchors: [anchor], hops: 1};
  const {store: opened} = await pair.open(scope, openEnds);
  await assertOracle(world, pair, scope, opened, 'before the writes');
  return {anchor, scope, before: expectedScope(world.graph, scope), opened};
}

const labelsOf = async pair => new Map((await pair.exportStore()).sourceGraph.nodes.map(n => [n.id, n.label]));

scenario('refresh by diff: rows added, removed and changed and an edge moved give the oracle\'s scope', async (world, pair) => {
  const {anchor, scope, before} = await refreshStart(world, pair);
  const rowsBefore = new Map(world.graph.edges.map(e => [e.id, JSON.stringify(e)]));
  const parents = new Set(world.graph.nodes.map(n => n.parentId));
  const others = before.members.filter(id => id !== anchor && !parents.has(id));
  assert.ok(others.length >= 2, 'the scope has two members to remove and rename');
  const [gone, renamed] = others;
  const moved = before.edges.map(id => world.graph.edges.find(e => e.id === id))
    .find(e => e.source === anchor && e.source !== e.target && ![e.source, e.target].includes(gone) && ![e.source, e.target].includes(renamed));
  assert.ok(moved, 'the scope has an internal edge of the anchor to move (its new end joins the scope)');
  const stranger = world.graph.nodes.map(n => n.id).find(id => !before.members.includes(id) && !parents.has(id));

  // The store changes: a row is added (with an edge from the anchor), one removed (its edges stay and no longer resolve), one
  // changed, and an edge moved to a node outside the scope.
  const oldRevision = world.revision();
  world.insertNode({id: 'n-added', kind: 'fn', label: 'added row'});
  world.insertEdge({id: 'e-added', kind: 'calls', source: anchor, target: 'n-added'});
  world.removeNode(gone);
  world.setLabel(renamed, 'renamed row');
  world.moveEdge(moved.id, stranger);

  const {store: refreshed} = await pair.refresh();
  assert.equal(refreshed.ok, true, JSON.stringify(refreshed).slice(0, 300));
  assert.deepEqual([refreshed.refreshed, refreshed.changed, refreshed.previousStoreRevision, refreshed.storeRevision],
    [true, true, oldRevision, world.revision()]);
  await assertOracle(world, pair, scope, refreshed, 'refreshed');
  const after = expectedScope(world.graph, scope);
  // What the writes did to the scope, from the oracle's two states: the row is a member, the removed one is not, and the moved edge
  // (from the anchor, to a node the anchor now reaches) brought its new end in.
  assert.ok(after.members.includes('n-added') && !after.members.includes(gone));
  assert.ok(after.edges.includes('e-added'));
  assert.ok(after.members.includes(stranger) && after.edges.includes(moved.id), 'the moved edge leads to its new end, which joined');
  const labels = await labelsOf(pair);
  assert.equal(labels.get('n-added'), 'added row');
  assert.equal(labels.get(renamed), 'renamed row');
  assert.ok(!labels.has(gone));
  // The counts of the change, from the oracle's two states (the label is the one change by hand): nodes that joined, nodes that left
  // (the removed row, and the old end of the moved edge if nothing else keeps it), edges likewise.
  const left = before.members.filter(id => !after.members.includes(id));
  const joined = after.members.filter(id => !before.members.includes(id));
  assert.ok(left.includes(gone) && joined.includes('n-added') && joined.includes(stranger));
  assert.deepEqual(refreshed.diff.nodes, {added: joined.length, removed: left.length, changed: 1});
  const keptEdges = after.edges.filter(id => before.edges.includes(id));
  const rowsAfter = new Map(world.graph.edges.map(e => [e.id, JSON.stringify(e)]));
  assert.equal(refreshed.diff.edges.changed, keptEdges.filter(id => rowsBefore.get(id) !== rowsAfter.get(id)).length);
  assert.equal(refreshed.diff.edges.added, after.edges.filter(id => !before.edges.includes(id)).length);
  assert.equal(refreshed.diff.edges.removed, before.edges.filter(id => !after.edges.includes(id)).length);
  assert.deepEqual(refreshed.released, left);
});

scenario('refresh by diff: a scope is stale after the store changed, until it is refreshed', async (world, pair) => {
  const {anchor, scope, before} = await refreshStart(world, pair);
  // A node two hops away: an edge from a neighbour to it makes it a stub of the scope, not a member.
  const stranger = world.graph.nodes.map(n => n.id).find(id => !before.members.includes(id) && !before.stubs.includes(id));
  const neighbour = before.members.find(id => id !== anchor);
  const oldRevision = world.revision();
  world.insertEdge({id: 'e-stale', kind: 'calls', source: neighbour, target: stranger});
  const kept = await pair.exportStore();

  // The host knows the store moved: the session still reads at the old revision and refuses to expand on the new one.
  const aware = await pair.expand({}, {storeRevision: world.revision()}, 'aware expand');
  assert.deepEqual([aware.store.ok, aware.store.error, aware.store.storeRevision], [false, 'stale', oldRevision]);
  // A host that does not know reads old blocks from a store that has moved: the adapter refuses them.
  const blind = await pair.expand({}, {storeRevision: oldRevision}, 'blind expand');
  assert.equal(blind.store.error, 'stale');
  assert.deepEqual(await pair.exportStore(), kept, 'the refusals left the session as it was');

  // The refresh brings the new edge in (the stranger is a stub now) and the session reads at the new revision.
  const {store: refreshed} = await pair.refresh();
  assert.equal(refreshed.ok, true, JSON.stringify(refreshed).slice(0, 300));
  await assertOracle(world, pair, scope, refreshed, 'refreshed');
  assert.ok(refreshed.stubs.some(s => s.id === stranger));
  const grown = await pair.expand({at: [stranger]});
  assert.equal(grown.store.ok, true, JSON.stringify(grown.store).slice(0, 300));
  // Blocks of the old revision are stale now, whoever sends them.
  const old = await pair.store.expandScopeWith({at: [stranger]}, world.storeLoader(), {storeRevision: oldRevision});
  assert.equal(old.error, 'stale');
});

scenario('refresh by diff: a torn block is refused as blockMismatch and the session keeps its revision', async (world, pair) => {
  const {anchor, scope} = await refreshStart(world, pair);
  const kept = await pair.exportStore();
  world.insertEdge({id: 'e-torn', kind: 'calls', source: anchor, target: anchor});
  const tears = {
    'an edge dropped': answer => { for (const b of answer.blocks) if (b.on === 'adjacency' && b.edges.length) b.edges.pop(); },
    'a count that is not the list': answer => { for (const b of answer.blocks) if (b.on === 'adjacency') for (const id of Object.keys(b.counts)) b.counts[id].out += 1; },
  };
  for (const [name, tamper] of Object.entries(tears)) {
    const refused = await pair.store.refreshScopeWith(world.revision(), undefined, world.storeLoader({tamper}));
    assert.equal(refused.ok, false, name);
    assert.equal(refused.error, 'blockMismatch', `${name}: ${JSON.stringify(refused).slice(0, 300)}`);
    assert.deepEqual(await pair.exportStore(), kept, `${name}: nothing was applied`);
  }
  // The untampered refresh of the same store works, and equals the oracle.
  const {store: refreshed} = await pair.refresh();
  await assertOracle(world, pair, scope, refreshed, 'refreshed after the refusals');
  assert.equal(refreshed.storeRevision, world.revision());
});

// `Pair.both` reads the exported snapshot and the scene after every step, which lays the drawing out: the deferral is tested on a
// session of its own that nothing has read since the refresh.
scenario('refresh by diff: layout defer leaves the drawing pending until the first read, which gives the oracle\'s members', async (world, pair) => {
  const {anchor, scope, before} = await refreshStart(world, pair);
  const stranger = world.graph.nodes.map(n => n.id).find(id => !before.members.includes(id));
  const session = pair.store;
  const versionBefore = session.snapshot.layoutVersion;
  assert.notEqual(session.snapshot.layoutPending, true);
  world.insertNode({id: 'n-deferred', kind: 'fn', label: 'deferred'});
  world.insertEdge({id: 'e-deferred', kind: 'calls', source: anchor, target: 'n-deferred'});
  world.insertEdge({id: 'e-deferred-2', kind: 'calls', source: stranger, target: anchor});
  const refreshed = await session.refreshScopeWith(world.revision(), {layout: 'defer'}, world.storeLoader());
  assert.equal(refreshed.ok, true, JSON.stringify(refreshed).slice(0, 300));
  assert.equal(session.snapshot.layoutPending, true, 'the drawing is pending after the refresh');
  assert.equal(refreshed.snapshot.layoutPending, true);
  assert.equal(session.snapshot.layoutVersion, versionBefore, 'no layout ran');
  // The first read that needs the drawing lays it out: the layout version moves and the scene has the oracle's members.
  const expected = expectedScope(world.graph, scope);
  assert.ok(expected.members.includes('n-deferred'));
  const scene = await session.scene();
  assert.ok(session.snapshot.layoutPending !== true, 'the read laid the drawing out');
  assert.ok(session.snapshot.layoutVersion > versionBefore);
  assert.deepEqual(scene.nodes.map(n => n.id).sort(), expected.members);
  await assertOracle(world, pair, scope, refreshed, 'deferred, then read');
});

scenario('refresh by diff: a change outside the scope moves only the store revision the session reads at', async (world, pair) => {
  const {anchor, scope, opened, before} = await refreshStart(world, pair);
  // Two nodes that are neither members nor ends of the cut: an edge between them is out of the scope's sight.
  const near = new Set([...before.members, ...before.stubs]);
  // A block's `nodes` carries the ancestors of every id it names (ADR 0043, "Step 1 as built", the Block contract), so an ancestor's
  // label is part of what the scope reads; the far nodes are chosen outside that closure.
  const byId = new Map(world.graph.nodes.map(n => [n.id, n]));
  const seen = new Set(near);
  for (const id of near) for (let p = byId.get(id)?.parentId; p && !seen.has(p); p = byId.get(p)?.parentId) seen.add(p);
  const far = world.graph.nodes.filter(n => !seen.has(n.id) && !world.graph.nodes.some(c => c.parentId === n.id)).map(n => n.id).slice(0, 2);
  assert.equal(far.length, 2);
  const kept = await pair.exportStore();
  const sceneBefore = JSON.parse(JSON.stringify(await pair.store.scene()));
  const oldRevision = world.revision();
  world.insertEdge({id: 'e-far', kind: 'calls', source: far[0], target: far[1]});
  world.setLabel(far[0], 'changed far away');

  const {store: refreshed} = await pair.refresh();
  assert.equal(refreshed.ok, true, JSON.stringify(refreshed).slice(0, 300));
  assert.deepEqual([refreshed.refreshed, refreshed.changed, refreshed.previousStoreRevision, refreshed.storeRevision],
    [true, false, oldRevision, world.revision()]);
  assert.equal(refreshed.released, undefined);
  await assertOracle(world, pair, scope, refreshed, 'outside change');
  // The session is as it was but for the revision it reads at.
  const after = await pair.exportStore();
  assert.deepEqual(after.sourceGraph, kept.sourceGraph);
  assert.deepEqual({...after.partial, storeRevision: undefined}, {...kept.partial, storeRevision: undefined});
  assert.deepEqual(JSON.parse(JSON.stringify(await pair.store.scene())), sceneBefore);
  assert.deepEqual(refreshed.stubs, opened.stubs);
  // It reads at the new revision now: an expansion with the new one is answered, with the old one it is stale.
  assert.equal((await pair.expand({at: [anchor]}, {storeRevision: world.revision()})).store.ok, true);
  assert.equal((await pair.store.expandScopeWith({at: [anchor]}, world.storeLoader(), {storeRevision: oldRevision})).error, 'stale');
});

// Merged (#612) but not a small step here: the operation `query` needs an engine built with the cargo feature `query` (a second WASM
// module or a native addon built with it), which the harness's engine and CI do not build; the engine-client test has the loop on the reference adapter.
test.todo('queries with demand: a query on a scope session loads its frontier from the store (#582, ADR 0044)');
