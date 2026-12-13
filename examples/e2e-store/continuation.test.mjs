// Query continuation in the store (ADR 0052, proposed, #651). The store side is tested now: the reference adapter's `continue` runs a
// "reach" step plan as one recursive SQL query, and its rows must equal `reachOracle`, a plain walk over the graph the store was loaded
// from. The engine side (the demand answer `demand.continue`, `continued`, the checks of the token) is not built: its scenarios are
// `test.todo`, with the request and the expected answer in ADR 0052 section 5.
//
//   node --test examples/e2e-store/continuation.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import {World} from './host.mjs';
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

// ---- the engine's part (not built): requests and expected answers are in ADR 0052 section 5 ----

const engineTodo = 'engine part of ADR 0052 not built (query demand `continue`, `continued`, token checks)';
test.todo(`continuing a query: the engine answers demand.continue, the host's rows give the full-graph rows, blocks only for the rows (ADR 0052 acceptance 6; ${engineTodo})`);
test.todo(`the same host without the capability, or with "unsupported": same rows by block loading, continuation.used false (acceptance 7; ${engineTodo})`);
test.todo(`a continued token of an older revision answers stale, one of another query or plan is refused, neither changes the session (acceptance 8; ${engineTodo})`);
test.todo(`a query outside the subset (-[*2..3]->, a path returned) demands blocks only, no continue (acceptance 9; ${engineTodo})`);

// The progress record (ADR 0052 section 6): what a UI shows without reading the internals of a demand.
test.todo(`progress while blocks load: phase "blocks", reason "frontier", round and pending.blocks equal demandSize on each demand, "done" on the last; the same on native and WASM (acceptance 10; ${engineTodo})`);
test.todo(`progress while the store continues: phase "store", reason "continuation", no pending.rows and no estimate; then blocks for the row ids and store as the store reported it (acceptance 11; ${engineTodo})`);
test.todo(`progress of a page: reason "page", estimate {kind: "blocks", bound: "atLeast", exact: false} and never exact: true, no field holds a time (acceptance 12; ${engineTodo})`);
test.todo(`progress without the capability: the same record with reason "frontier"; continuation.used false (acceptance 13; ${engineTodo})`);
