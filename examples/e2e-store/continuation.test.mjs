// Query continuation in the store (ADR 0052, accepted; provisional). The store side: the reference adapter's `continue` runs a
// "reach" step plan as one recursive SQL query, and its rows must equal `reachOracle`, a plain walk over the graph the store was loaded
// from. The engine side (acceptance 6 to 13: the demand answer `demand.continue`, `continued`, the checks of the token, the progress
// record) runs through the host loop `queryContinued` of host.mjs on a scope session; it needs an engine with the cargo feature `query`.
//
//   node --test examples/e2e-store/continuation.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import {createSession} from '../../packages/engine-client/session.js';
import {World, openEngine, queryCapable, queryContinued} from './host.mjs';
import {byteOrder} from './adapter.mjs';
import {GraphStore} from './store.mjs';
import {SQL, MAX_HOPS} from './continuation.mjs';
import {reachOracle} from './oracle.mjs';

const fresh = () => new World({seed: 3});

// Runs the plan in the store and in the oracle; the rows, their order and the reported levels are equal. Returns the store's answer.
function assertReach(world, plan, label) {
  const answer = world.adapter.continue(plan, {revision: world.revision()});
  assert.equal(answer.ok, true, `${label}: ${JSON.stringify(answer)}`);
  const expected = reachOracle(world.graph, plan);
  assert.deepEqual(answer.rows, expected.rows, `${label}: rows`);
  assert.deepEqual(answer.ran, {statements: 1, levels: expected.levels}, `${label}: the steps the store ran`);
  assert.equal(answer.revision, world.revision());
  return answer;
}

const from = (...ids) => ids.map(id => ({id, level: 0}));

test('the plans of the subset give the oracle\'s rows on the generated graph (cycles, self-loop, parallel edges, unresolved ends, a hub)', () => {
  const world = fresh();
  try {
    const {landmarks} = world;
    const anchors = [[landmarks.triangle[0]], landmarks.ring.slice(0, 2), [landmarks.selfLoop], landmarks.parallel, ['hub'], ['mod00'], ['mod00/f000', 'mod01/f000'], ['no-such-node']];
    let nonEmpty = 0;
    for (const ids of anchors) {
      for (const direction of ['out', 'in']) {
        for (const types of [null, ['calls'], ['calls', 'uses'], ['depends'], ['no-such-kind']]) {
          for (const hops of [1, 2, 4, MAX_HOPS]) {
            const answer = assertReach(world, {op: 'reach', from: from(...ids), direction, types, hops}, `${ids} ${direction} ${types} ${hops}`);
            if (answer.rows.length) nonEmpty++;
          }
        }
      }
    }
    assert.ok(nonEmpty > 50, `the plans find something (${nonEmpty})`);
  } finally { world.close(); }
});

test('a cycle brings the anchor back as a row; a self-loop is one hop; an unresolved and a target-less edge are not walked', () => {
  const world = fresh();
  try {
    const [a, b, c] = world.landmarks.triangle;
    const out = assertReach(world, {op: 'reach', from: from(a), direction: 'out', types: ['calls'], hops: 3}, 'triangle');
    assert.ok(out.rows.some(r => r.id === a && r.level === 3), 'the anchor again at level 3');
    assert.ok(out.rows.some(r => r.id === b) && out.rows.some(r => r.id === c));
    const loop = assertReach(world, {op: 'reach', from: from(world.landmarks.selfLoop), direction: 'out', types: null, hops: 1}, 'self-loop');
    assert.ok(loop.rows.some(r => r.id === world.landmarks.selfLoop && r.level === 1));
    const unresolved = world.graph.edges.find(e => e.target !== null && !world.graph.nodes.some(n => n.id === e.target));
    const noTarget = world.graph.edges.find(e => e.target === null);
    assert.ok(unresolved && noTarget);
    for (const e of [unresolved, noTarget]) {
      const rows = assertReach(world, {op: 'reach', from: from(e.source), direction: 'out', types: [e.kind], hops: 1}, `edge ${e.id}`).rows;
      assert.ok(!rows.some(r => r.id === e.target), 'the far end is not a row');
    }
  } finally { world.close(); }
});

test('endKinds filters the rows, not the walk; a frontier carries levels; both equal the oracle', () => {
  const world = fresh();
  try {
    const plan = {op: 'reach', from: from('hub'), direction: 'out', types: null, hops: 4};
    const all = assertReach(world, plan, 'all kinds');
    const kinds = [...new Set(all.rows.map(r => r.kind))];
    assert.ok(kinds.length > 1, `several kinds are reached (${kinds})`);
    const only = assertReach(world, {...plan, endKinds: [kinds[0]]}, 'one kind');
    assert.deepEqual(only.rows, all.rows.filter(r => r.kind === kinds[0]));
    assert.deepEqual(only.ran, all.ran, 'the walk is the same');
    // A frontier at depth 2 with a bound of 4: two more hops, levels are absolute. A node of the frontier reached by a hop is a row at that level.
    const [a, b] = world.landmarks.triangle;
    const deep = assertReach(world, {op: 'reach', from: [{id: a, level: 2}, {id: b, level: 0}], direction: 'out', types: ['calls'], hops: 4}, 'frontier with levels');
    assert.ok(deep.rows.every(r => r.level >= 1 && r.level <= 4));
  } finally { world.close(); }
});

test('pages by cursor are disjoint, in order, and their union is the whole answer', () => {
  const world = fresh();
  try {
    const plan = {op: 'reach', from: from('hub'), direction: 'out', types: null, hops: 3};
    const whole = assertReach(world, plan, 'whole');
    assert.ok(whole.rows.length > 20);
    const pages = [];
    let after;
    for (;;) {
      const page = world.adapter.continue(plan, {revision: world.revision(), limit: 7, after});
      assert.equal(page.ok, true);
      pages.push(page);
      assert.deepEqual(page.ran, whole.ran, 'every page reports the walk');
      if (!page.more) break;
      assert.equal(page.rows.length, 7);
      assert.deepEqual(page.more.after, {level: page.rows.at(-1).level, id: page.rows.at(-1).id});
      after = page.more.after;
    }
    assert.equal(pages.length, Math.ceil(whole.rows.length / 7));
    assert.deepEqual(pages.flatMap(p => p.rows), whole.rows);
    // A page of exactly the rest has no `more`.
    const last = world.adapter.continue(plan, {revision: world.revision(), limit: whole.rows.length});
    assert.equal(last.more, undefined);
  } finally { world.close(); }
});

test('a plan at an older revision answers stale and no rows; at the current one it is answered', () => {
  const world = fresh();
  try {
    const plan = {op: 'reach', from: from('hub'), direction: 'out', types: null, hops: 2};
    const old = world.revision();
    assert.equal(world.adapter.continue(plan, {revision: old}).ok, true);
    world.insertEdge({id: 'e-new', kind: 'calls', source: 'hub', target: 'app'});
    assert.deepEqual(world.adapter.continue(plan, {revision: old}), {ok: false, error: 'stale', storeRevision: world.revision()});
    // After the write the walk sees the new edge, and the oracle (over the graph beside the store) agrees.
    assert.ok(assertReach(world, plan, 'after the write').rows.some(r => r.id === 'app' && r.level === 1));
  } finally { world.close(); }
});

test('a plan outside the subset is refused as unsupported, so the host loads blocks; a result over maxNew is tooLarge, never cut', () => {
  const world = fresh();
  try {
    const ok = {op: 'reach', from: from('hub'), direction: 'out', types: null, hops: 2};
    const refused = plan => world.adapter.continue(plan, {revision: world.revision()});
    for (const bad of [
      {...ok, direction: 'both'}, {...ok, op: 'shortest'}, {...ok, hops: 0}, {...ok, hops: MAX_HOPS + 1}, {...ok, from: []},
      {...ok, from: [{id: 'hub', level: 2}]}, {...ok, types: 'calls'}, {...ok, endKinds: [1]},
    ]) {
      const answer = refused(bad);
      assert.deepEqual([answer.ok, answer.error], [false, 'unsupported'], JSON.stringify(bad));
      assert.ok(answer.reason);
    }
    assert.equal(world.adapter.continue(ok, {limit: 0}).error, 'unsupported');
    const whole = assertReach(world, ok, 'ok');
    assert.deepEqual(world.adapter.continue(ok, {maxNew: whole.rows.length - 1}), {ok: false, error: 'tooLarge', size: whole.rows.length});
    assert.equal(world.adapter.continue(ok, {maxNew: whole.rows.length}).ok, true);
  } finally { world.close(); }
});

test('the statements read indexes: no scan of a base table, no sort of one', () => {
  const store = new GraphStore();
  try {
    for (const [direction, sql] of Object.entries(SQL)) {
      // The parameters in order: from, hops, types (twice), endKinds (twice), cursor level (twice), cursor id, limit.
      const parameters = (sql.match(/\?/g) ?? []).map((_, i) => (i === 1 || i === 6 || i === 7 || i === 9 ? 1 : '[]'));
      const plan = store.db.prepare(`EXPLAIN QUERY PLAN ${sql}`).all(...parameters).map(r => r.detail);
      // The scans allowed: the lists of ids (`json_each`), the recursive table, and the subquery over it (the window of `deepest`).
      const scans = plan.filter(d => /^SCAN\b/.test(d) && !/^SCAN (json_each|s|reach|found|\(subquery-\d+\))/.test(d));
      assert.deepEqual(scans, [], `${direction} scans: ${plan.join(' | ')}`);
      assert.ok(plan.some(d => /relationships_by_(source|target)/.test(d)), `${direction} uses the adjacency index: ${plan.join(' | ')}`);
    }
  } finally { store.close(); }
});


// ---- the engine's part (ADR 0052 section 5, acceptance 6 to 13): the host's loop `queryContinued` over a scope session ----
// The expected rows never come from the engine or the adapter: `reachOracle` (a plain walk over the graph the store was loaded from) for
// the walks of the subset, and an enumeration of trails (`trailRows`) for the queries outside it.

const engine = await openEngine({query: true});
const canQuery = await queryCapable(engine);
const requireQuery = process.env.E2E_REQUIRE_QUERY === '1';
const queryReason = 'the engine has no operation `query` (needs the cargo feature `query`: sh apps/playground/build.sh builds arqlet-engine-query.wasm); E2E_REQUIRE_QUERY=1 makes this a failure';
const skip = canQuery || requireQuery ? false : queryReason;

const WALK = 'MATCH (a {id: $a})-[:calls*1..3]->(b) RETURN DISTINCT b.id ORDER BY b.id';

const scenario = (name, body) => test(name, {skip}, async () => {
  const world = fresh();
  try { await body(world); } finally { world.close(); }
});

// A scope session with the anchors as its only members (the neighbours are stubs).
async function openAt(world, anchors) {
  const session = createSession(engine);
  const opened = await session.openScopeWith({kind: 'neighbourhood', anchors, hops: 0}, world.storeLoader(), {revision: world.revision()});
  assert.equal(opened.ok, true, JSON.stringify(opened).slice(0, 300));
  return session;
}

const sorted = ids => [...new Set(ids)].sort(byteOrder);
const walkRows = (world, anchor, {direction = 'out', types = ['calls'], hops = 3} = {}) =>
  sorted(reachOracle(world.graph, {op: 'reach', from: [{id: anchor, level: 0}], direction, types, hops}).rows.map(r => r.id)).map(id => [id]);

// The trails (no edge twice) of `calls` edges out of `anchor` with `min` to `max` edges: [end id, length] per trail, in the order of the engine's `ORDER BY`.
function trailRows(world, anchor, min, max) {
  const known = new Set(world.graph.nodes.map(n => n.id));
  const out = new Map();
  for (const e of world.graph.edges) if (e.kind === 'calls' && e.target !== null && known.has(e.target) && known.has(e.source)) out.set(e.source, [...out.get(e.source) ?? [], e]);
  const rows = [];
  const walk = (at, used, length) => {
    if (length >= min) rows.push([at, length]);
    if (length === max) return;
    for (const e of out.get(at) ?? []) if (!used.has(e.id)) walk(e.target, new Set([...used, e.id]), length + 1);
  };
  walk(anchor, new Set(), 0);
  return rows;
}

const asked = (world, from) => world.demands.slice(from).flatMap(d => d.blocks.flatMap(b => b.ids));

scenario('acceptance 6: the engine answers demand.continue, the rows the store gives are the full graph\'s, blocks are loaded for the row ids only', async world => {
  const anchor = world.landmarks.triangle[0];
  const session = await openAt(world, [anchor]);
  const members = (await session.exportSnapshot()).graph.nodes.map(n => n.id);
  const before = world.demands.length;
  const {answer, log} = await queryContinued(session, world, WALK, {params: {a: anchor}});
  const expected = walkRows(world, anchor);
  assert.ok(expected.length >= 3, 'the walk finds something');
  assert.deepEqual(answer.rows, expected);
  assert.equal(answer.completeness.complete, true);
  // The demand named the plan and a token beside the blocks.
  const first = log.answers[0].demand;
  assert.deepEqual(first.continue.plan, {op: 'reach', from: [{id: anchor, level: 0}], direction: 'out', types: ['calls'], hops: 3});
  assert.equal(first.continue.token.storeRevision, world.revision());
  assert.ok(Array.isArray(first.blocks), 'the fallback stays');
  // One continue; its rows are the oracle's; the blocks loaded afterwards are for the row ids only.
  assert.equal(log.ran.length, 1);
  const wanted = reachOracle(world.graph, first.continue.plan);
  assert.deepEqual(log.ran[0].answer.rows, wanted.rows);
  assert.deepEqual(log.ran[0].answer.ran, {statements: 1, levels: wanted.levels});
  const rowIds = new Set(wanted.rows.map(r => r.id));
  const loaded = asked(world, before);
  assert.ok(loaded.length > 0 && loaded.every(id => rowIds.has(id)), `blocks for ${loaded} but rows ${[...rowIds]}`);
  assert.deepEqual(loaded, sorted(loaded), 'each id once, sorted');
  // The session's nodes are the anchor and its ancestors: within the rows, the anchor and their ancestors.
  const parent = new Map(world.graph.nodes.map(n => [n.id, n.parentId]));
  const allowed = new Set([...rowIds, anchor]);
  for (const id of [...allowed]) for (let p = parent.get(id); p; p = parent.get(p)) allowed.add(p);
  assert.ok(members.every(id => allowed.has(id)), 'the session holds no walked node');
  assert.deepEqual(answer.continuation, {used: true});
  await session.close();
});

scenario('acceptance 6: a walk against the direction, with an end label and a LIMIT, is lifted and equals the oracle', async world => {
  const anchor = world.landmarks.triangle[1];
  const session = await openAt(world, [anchor]);
  const query = 'MATCH (a {id: $a})<-[:calls|uses*1..2]-(b:fn) RETURN DISTINCT b.id ORDER BY b.id';
  const {answer, log} = await queryContinued(session, world, query, {params: {a: anchor}});
  const plan = log.answers[0].demand.continue.plan;
  assert.deepEqual([plan.direction, plan.types, plan.hops, plan.endKinds], ['in', ['calls', 'uses'], 2, ['fn']]);
  assert.deepEqual(answer.rows, sorted(reachOracle(world.graph, plan).rows.map(r => r.id)).map(id => [id]));
  await session.close();
});

scenario('acceptance 7: the same host without the capability (or with "unsupported") loads blocks and gets the same rows; continuation.used is false', async world => {
  const anchor = world.landmarks.triangle[0];
  const expected = walkRows(world, anchor);
  for (const [what, host] of [['no capability', world], ['unsupported', Object.assign(Object.create(world), {adapter: {...world.adapter, continue: () => ({ok: false, error: 'unsupported', reason: 'this store walks nothing'})}})]]) {
    const session = await openAt(world, [anchor]);
    const {answer, log} = await queryContinued(session, host, WALK, {params: {a: anchor}, capability: what !== 'no capability'});
    assert.deepEqual(answer.rows, expected, what);
    assert.deepEqual(answer.continuation, {used: false, reason: 'blocks'}, what);
    assert.ok(log.answers.slice(1, -1).every(a => a.demand.continue === undefined), 'the engine stops offering once the host chose blocks');
    await session.close();
  }
});

scenario('acceptance 8: a token of an older revision is stale, one of another query or plan is refused, neither changes the session', async world => {
  const anchor = world.landmarks.triangle[0];
  const session = await openAt(world, [anchor]);
  const first = await session.query(WALK, {params: {a: anchor}, demand: {structure: true, continuation: true}, round: 0, storeRevision: world.revision()});
  const {token, plan} = first.demand.continue;
  const rows = world.adapter.continue(plan, {revision: world.revision()});
  const continued = {token, rows: rows.rows, ran: rows.ran};
  const ask = (query, c, params = {a: anchor}) => session.query(query, {params, demand: {structure: true, continuation: true}, round: 1, storeRevision: world.revision(), continued: c});
  const before = JSON.parse(JSON.stringify(await session.exportSnapshot()));
  assert.equal((await ask(WALK, continued)).error, 'demand', 'the right token is answered');
  const stale = await ask(WALK, {...continued, token: {...token, storeRevision: world.revision() - 1}});
  assert.deepEqual([stale.ok, stale.error, stale.storeRevision, stale.rows], [false, 'stale', world.revision(), undefined]);
  const foreign = await ask('MATCH (a {id: $a})-[:calls*1..2]->(b) RETURN DISTINCT b.id', continued);
  assert.equal(foreign.ok, false);
  assert.match(foreign.error, /demand\.continued is of another query/);
  const forged = await ask(WALK, {...continued, token: {...token, p: '0000000000000000'}});
  assert.equal(forged.error, 'continuationMismatch');
  const unordered = await ask(WALK, {...continued, rows: [...continued.rows].reverse()});
  assert.equal(unordered.error, 'continuationMismatch');
  assert.deepEqual(JSON.parse(JSON.stringify(await session.exportSnapshot())), before);
  await session.close();
});

scenario('acceptance 8: a write between the plan and the rows makes the store answer stale; the host starts again at the new revision', async world => {
  const anchor = world.landmarks.triangle[0];
  const session = await openAt(world, [anchor]);
  const old = world.revision();
  const first = await session.query(WALK, {params: {a: anchor}, demand: {structure: true, continuation: true}, round: 0, storeRevision: old});
  world.insertEdge({id: 'e-late', kind: 'calls', source: anchor, target: 'app'});
  const answer = world.adapter.continue(first.demand.continue.plan, {revision: first.demand.continue.token.storeRevision});
  assert.deepEqual(answer, {ok: false, error: 'stale', storeRevision: world.revision()});
  // The session reads the old revision: the engine refuses the new one as stale, never merging.
  const again = await session.query(WALK, {params: {a: anchor}, demand: {structure: true, continuation: true}, round: 0, storeRevision: world.revision()});
  assert.equal(again.error, 'stale');
  await session.close();
});

scenario('acceptance 9: a query outside the subset demands blocks only and is answered as before', async world => {
  const anchor = world.landmarks.triangle[0];
  const cases = [
    ['a minimum above 1', 'MATCH (a {id: $a})-[:calls*2..3]->(b) RETURN DISTINCT b.id ORDER BY b.id',
      sorted(trailRows(world, anchor, 2, 3).map(r => r[0])).map(id => [id])],
    ['a path returned', 'MATCH p = (a {id: $a})-[:calls*1..3]->(b) RETURN b.id, length(p) AS n ORDER BY b.id, n',
      trailRows(world, anchor, 1, 3).sort((x, y) => byteOrder(x[0], y[0]) || x[1] - y[1])],
    ['one row per path', 'MATCH (a {id: $a})-[:calls*1..3]->(b) RETURN b.id ORDER BY b.id',
      trailRows(world, anchor, 1, 3).map(r => [r[0]]).sort((x, y) => byteOrder(x[0], y[0]))],
  ];
  for (const [what, query, expected] of cases) {
    const session = await openAt(world, [anchor]);
    const {answer, log} = await queryContinued(session, world, query, {params: {a: anchor}});
    assert.deepEqual(answer.rows, expected, what);
    assert.equal(log.ran.length, 0, what);
    assert.ok(log.answers.every(a => a.demand?.continue === undefined), what);
    assert.deepEqual(answer.continuation, {used: false, reason: 'notLifted'}, what);
    await session.close();
  }
});

// The progress record (section 6): the same values on the native and the WASM engine are checked by tools/platform-parity.mjs.
scenario('acceptance 10: progress while blocks load: phase, round and pending.blocks on each demand, done on the last', async world => {
  const anchor = world.landmarks.triangle[0];
  const session = await openAt(world, [anchor]);
  const {answer, log} = await queryContinued(session, world, 'MATCH (a {id: $a})-[:calls*1..4]->(b) RETURN DISTINCT b.id ORDER BY b.id', {params: {a: anchor}, capability: false});
  const demands = log.answers.filter(a => a.error === 'demand');
  assert.ok(demands.length >= 2, 'needs two rounds of blocks');
  demands.forEach((d, i) => {
    assert.equal(d.progress.round, i + 1);
    assert.equal(d.progress.pending.blocks, d.demandSize);
    assert.equal(d.progress.pending.rows, undefined);
    assert.equal(d.progress.estimate, undefined);
    assert.equal(d.progress.phase, i === 0 ? 'store' : 'blocks', 'the first demand offers the store; the host that ignores it then loads blocks');
    assert.equal(d.progress.reason, i === 0 ? 'continuation' : 'frontier');
  });
  assert.equal(answer.progress.phase, 'done');
  assert.equal(answer.progress.reason, undefined);
  assert.equal(answer.progress.round, demands.length);
  // The same request twice gives the same record.
  const again = await openAt(world, [anchor]);
  const second = await queryContinued(again, world, 'MATCH (a {id: $a})-[:calls*1..4]->(b) RETURN DISTINCT b.id ORDER BY b.id', {params: {a: anchor}, capability: false});
  assert.deepEqual(second.log.answers.map(a => a.progress), log.answers.map(a => a.progress));
  await session.close(); await again.close();
});

scenario('acceptance 11: progress while the store continues: phase store, no pending.rows or estimate; then blocks for the row ids and the store\'s report', async world => {
  const anchor = world.landmarks.triangle[0];
  const session = await openAt(world, [anchor]);
  const {answer, log} = await queryContinued(session, world, WALK, {params: {a: anchor}});
  const [first, second] = log.answers;
  assert.deepEqual(first.progress, {phase: 'store', reason: 'continuation', round: 1, pending: {blocks: first.demandSize}});
  assert.equal(second.progress.phase, 'blocks');
  assert.equal(second.progress.pending.blocks, second.demandSize);
  assert.equal(second.progress.pending.rows, undefined);
  assert.deepEqual(second.progress.store, log.ran[0].answer.ran);
  assert.equal(answer.progress.phase, 'done');
  assert.deepEqual(answer.progress.store, log.ran[0].answer.ran);
  await session.close();
});

scenario('acceptance 12: progress of a page: reason page, estimate atLeast and never exact, no time', async world => {
  const hub = world.landmarks.hub;
  const session = await openAt(world, [hub]);
  const answer = await session.query('MATCH (a {id: $a})-[*1..2]-(b) RETURN DISTINCT b.id ORDER BY b.id', {params: {a: hub},
    demand: {structure: true, continuation: true, maxDemand: 10, onTooLarge: 'page'}, round: 0, storeRevision: world.revision()});
  assert.equal(answer.error, 'demand');
  const left = answer.demand.leftOut.ids.length;
  assert.ok(left > 0);
  assert.deepEqual(answer.progress, {phase: 'blocks', reason: 'page', round: 1, pending: {blocks: 10},
    estimate: {kind: 'blocks', value: left, bound: 'atLeast', exact: false}});
  assert.ok(!/"(ms|seconds|duration|rate|eta)/.test(JSON.stringify(answer.progress)), 'no field is a time');
  await session.close();
});

scenario('acceptance 13: without the capability the record is the same and the path is told: continuation.used false', async world => {
  const anchor = world.landmarks.triangle[0];
  const withHost = await openAt(world, [anchor]);
  const withoutHost = await openAt(world, [anchor]);
  const a = await queryContinued(withHost, world, WALK, {params: {a: anchor}});
  const b = await queryContinued(withoutHost, world, WALK, {params: {a: anchor}, capability: false});
  assert.deepEqual(b.log.answers[0].progress, a.log.answers[0].progress, 'the first record is the same: the engine cannot know the host');
  assert.deepEqual(b.answer.rows, a.answer.rows);
  assert.equal(a.answer.continuation.used, true);
  assert.equal(b.answer.continuation.used, false);
  for (const later of b.log.answers.slice(1, -1)) assert.deepEqual([later.progress.phase, later.progress.reason], ['blocks', 'frontier']);
  await withHost.close(); await withoutHost.close();
});

scenario('without the opt-in nothing changes: no continue, no progress, no continuation', async world => {
  const anchor = world.landmarks.triangle[0];
  const session = await openAt(world, [anchor]);
  const plain = await session.query(WALK, {params: {a: anchor}, demand: {structure: true}, round: 0, storeRevision: world.revision()});
  assert.equal(plain.error, 'demand');
  assert.deepEqual([plain.demand.continue, plain.progress], [undefined, undefined]);
  await session.close();
});
