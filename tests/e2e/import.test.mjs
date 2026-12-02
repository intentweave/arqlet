// Bounded and deferred imports -> payload -> queries (property filters, ORDER BY..LIMIT, traversal, counts) against PGlite,
// then work budgets, `overBudget: 'answer'` and cancel; each on native and WASM, with identical answers across all four
// kinds of import (a bounded or deferred import must not change what a query sees).
import test from 'node:test';
import assert from 'node:assert/strict';
import {createSession} from '@arqlet/engine-client/session.js';
import {Model, pgGraph} from './lib/model.mjs';
import {connectPg, load} from './lib/pg.mjs';
import {rng, seeds, size} from './lib/rng.mjs';
import {check, reachableSql, same, suite} from './lib/queries.mjs';
import {openNative, openWasm, skipReason, checkQuery} from './lib/engines.mjs';
import {scenario, ok} from './lib/scenario.mjs';

const SOURCE = 'g';
const ids = answer => answer.rows.map(r => r[0].node ?? r[0]);
const VARIANTS = {
  deferred: {layout: 'defer'},
  bounded: {limit: 150},
  'deferred and bounded': {limit: 150, layout: 'defer'},
};

test('import variants answer queries as PGlite does; budgets, partial answers and cancel', {skip: skipReason, timeout: 600_000}, async t => {
  const engines = {native: openNative(), wasm: await openWasm()};
  for (const run of Object.values(engines)) await checkQuery(run);
  for (const seed of seeds([11, 12])) {
    await t.test(`seed ${seed}`, () => scenario('import', seed, async () => {
      const model = Model.generate({modules: size(), seed});
      const db = await connectPg();
      try {
        await load(db, SOURCE, pgGraph(model));
        const items = suite(SOURCE, rng(seed), model);
        const reference = new Map(); // variant -> answers of the first engine, for comparing the rest
        // An eager, unbounded import lays out the whole graph (seconds at thousands of nodes): on a small graph of its own.
        {
          const small = Model.generate({modules: 600, seed});
          const smallDb = await connectPg();
          try {
            await load(smallDb, 's', pgGraph(small));
            const smallItems = suite('s', rng(seed), small);
            let first;
            for (const [kind, run] of Object.entries(engines)) {
              const session = createSession(run, {resident: true});
              ok(await session.import(small.graph()), `${kind}/eager: import`);
              assert.notEqual(session.snapshot?.layoutPending, true, `${kind}/eager: an eager import leaves no layout pending`);
              ok(await session.payload({set: small.properties()}), `${kind}/eager: payload`);
              const result = await check({items: smallItems, ask: (text, i) => session.query(text, i), db: smallDb, context: `${kind}/eager`});
              assert.equal(result.failure, null, result.failure);
              if (first) assert.ok(same(first, result.answers), `${kind}/eager: differs from the other engine`);
              first = result.answers;
              await session.close();
            }
          } finally {
            await smallDb.close();
          }
        }
        const graph = model.graph();
        const sessions = [];
        for (const [kind, run] of Object.entries(engines)) {
          for (const [variant, init] of Object.entries(VARIANTS)) {
            const label = `${kind}/${variant}`;
            const session = createSession(run, {resident: true});
            sessions.push(session);
            const imported = ok(await session.import(graph, init), `${label}: import`);
            if (init.layout === 'defer') assert.equal(session.snapshot?.layoutPending, true, `${label}: the layout is not pending after a deferred import`);
            if (init.limit) {
              assert.ok(imported.dropped && imported.dropped.nodes > 0, `${label}: a bounded import must say what it leaves out: ${JSON.stringify(imported.kept)} ${JSON.stringify(imported.dropped)}`);
              assert.equal(imported.kept.nodes + imported.dropped.nodes, graph.nodes.length, `${label}: kept + dropped nodes`);
            }
            ok(await session.payload({set: model.properties()}), `${label}: payload`);
            const result = await check({items, ask: (text, i) => session.query(text, i), db, context: label});
            assert.equal(result.failure, null, result.failure);
            const first = reference.get('first');
            if (!first) reference.set('first', result.answers);
            else items.forEach((item, i) => assert.ok(same(first[i], result.answers[i]), `${label}: differs from the first engine/variant on ${item.name}`));
            // A deferred layout is made by the first request that needs the drawing; the answers do not move.
            if (init.layout === 'defer' && init.limit) {
              ok(await session.scene(), `${label}: scene`);
              assert.notEqual(session.snapshot?.layoutPending, true, `${label}: the layout is still pending after scene()`);
              const again = await check({items, ask: (text, i) => session.query(text, i), db, context: `${label} after the layout`});
              assert.equal(again.failure, null, again.failure);
            }
          }
        }

        // Budgets, on one session per engine (the bounded one: the whole graph is still queried).
        const start = model.modules().find(id => model.edges.size && [...model.edges.values()].some(e => e.source === id && e.kind === 'imports')) ?? 'm0';
        const deep = 'MATCH (a) WHERE id(a) = $s MATCH (a)-[:imports*1..8]->(b) RETURN DISTINCT id(b) AS i ORDER BY i';
        const whole = await reachableSql(db, SOURCE, start, 8);
        const partials = {};
        for (const [kind, run] of Object.entries(engines)) {
          const session = createSession(run, {resident: true});
          sessions.push(session);
          ok(await session.import(graph, {limit: 150, layout: 'defer'}), `${kind}: import for budgets`);
          ok(await session.payload({set: model.properties()}), `${kind}: payload`);
          const full = ok(await session.query(deep, {params: {s: start}, maxSteps: 1e9, maxRows: 1e9, maxHops: 8}), `${kind}: unbounded traversal`);
          assert.ok(same(ids(full), whole), `${kind}: traversal 1..8 from ${start} differs from the recursive CTE\n  engine: ${ids(full).length} ids\n  pglite: ${whole.length} ids`);
          assert.notEqual(full.truncated, true, `${kind}: an unbounded answer is not truncated`);

          // Without `overBudget` a budget that runs out is an error naming the budget.
          const refused = await session.query(deep, {params: {s: start}, maxSteps: 50});
          assert.equal(refused.ok, false, `${kind}: a budget of 50 steps must stop the traversal`);
          assert.match(refused.error, /50|budget|step/i, `${kind}: the error names the budget: ${refused.error}`);
          // With `overBudget: 'answer'`: a budget above the start's scan cuts the expansion and answers what it reached.
          let cut;
          for (const factor of [1.2, 1.5, 2, 3, 5, 10, 30]) {
            cut = await session.query(deep, {params: {s: start}, overBudget: 'answer', maxSteps: Math.round(factor * graph.nodes.length)});
            if (cut.ok && cut.truncated) break;
          }
          if (whole.length > 50) {
            assert.ok(cut.ok && cut.truncated === true, `${kind}: some budget up to 30x the node count must cut a traversal of ${whole.length} ids: ${JSON.stringify(cut).slice(0, 200)}`);
            assert.ok(ids(cut).every(i => whole.includes(i)), `${kind}: a partial answer contains an id the traversal does not reach`);
            assert.ok(ids(cut).length < whole.length, `${kind}: a truncated answer has fewer ids than the whole`);
          }
          // The same budget gives the same answer (deterministic), here and on the other engine.
          const budget = Math.round((cut.ok ? 1 : 1) * 3 * graph.nodes.length);
          const a = await session.query(deep, {params: {s: start}, overBudget: 'answer', maxSteps: budget});
          const b = await session.query(deep, {params: {s: start}, overBudget: 'answer', maxSteps: budget});
          assert.ok(same(a, b), `${kind}: the same budget gave two answers`);
          partials[kind] = {rows: a.rows, truncated: a.truncated, ok: a.ok};

          // Cancel: a signal aborted before the call, then the session is as it was.
          const before = ok(await session.query('MATCH (n:module) RETURN count(n)'), 'count');
          const pre = new AbortController();
          pre.abort();
          const cancelled = await session.query(deep, {params: {s: start}, signal: pre.signal});
          assert.equal(cancelled.cancelled, true, `${kind}: an aborted signal must answer cancelled: ${JSON.stringify(cancelled).slice(0, 200)}`);
          assert.equal(cancelled.ok, false);
          const after = ok(await session.query('MATCH (n:module) RETURN count(n)'), 'count after cancel');
          assert.ok(same(before.rows, after.rows), `${kind}: the session changed after a cancel`);
          // Aborted while it runs: cancelled, or (if it was done first) the right answer; never a wrong one.
          const controller = new AbortController();
          const running = session.query(deep, {params: {s: start}, signal: controller.signal, maxSteps: 1e9, maxRows: 1e9, maxHops: 8});
          setTimeout(() => controller.abort(), 1);
          const late = await running;
          assert.ok(late.cancelled === true || (late.ok && same(ids(late), whole)), `${kind}: an abort in flight gave neither a cancel nor the right answer: ${JSON.stringify(late).slice(0, 200)}`);
          const recovered = await session.query(deep, {params: {s: start}, maxSteps: 1e9, maxRows: 1e9, maxHops: 8});
          assert.ok(recovered.ok && same(ids(recovered), whole), `${kind}: the session answers wrongly after an abort in flight`);

          // Reads with a budget: neighbourhood within two hops against the CTE, and a partial one.
          const hood = ok(await session.neighbourhood(start, {hops: 2, direction: 'out', edgeKinds: ['imports']}), `${kind}: neighbourhood`);
          const sqlHood = await reachableSql(db, SOURCE, start, 2);
          assert.ok(same(hood.nodes.filter(n => n !== start).sort(), sqlHood.filter(n => n !== start)), `${kind}: neighbourhood of ${start} (2 hops) differs from the CTE`);
          const small = await session.neighbourhood(start, {hops: 3, direction: 'out', edgeKinds: ['imports'], maxSteps: 1, overBudget: 'answer'});
          assert.ok(small.ok && small.truncated === true || (small.ok && small.truncated === false), `${kind}: a one-step neighbourhood budget answers or says truncated: ${JSON.stringify(small).slice(0, 200)}`);
        }
        assert.ok(same(partials.native, partials.wasm), `native and WASM differ on the same budget\n  native: ${JSON.stringify(partials.native).slice(0, 300)}\n  wasm: ${JSON.stringify(partials.wasm).slice(0, 300)}`);
        for (const session of sessions) await session.close();
      } finally {
        await db.close();
      }
    }));
  }
});
