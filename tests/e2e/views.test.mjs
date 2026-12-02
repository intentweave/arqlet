// Views over a shared source (#366, ADR 0033 step 2): one source with several views and writers in between. Activates when the
// engine has `openSource` (skipped before that lands): every view must answer what PGlite and a fresh twin session answer
// after each write, and the views among themselves; the source revision moves with each write; a cancelled read changes nothing.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createSession} from '@arqlet/engine-client/session.js';
import {Model, pgGraph} from './lib/model.mjs';
import {connectPg, load, publish} from './lib/pg.mjs';
import {rng, seeds} from './lib/rng.mjs';
import {check, same, suite} from './lib/queries.mjs';
import {openNative, openWasm, skipReason, checkQuery} from './lib/engines.mjs';
import {scenario, ok} from './lib/scenario.mjs';

const engines = skipReason ? {} : {native: openNative(), wasm: await openWasm()};
const hasViews = Object.values(engines).length > 0 && Object.values(engines).every(run => typeof run.openSource === 'function');
const skip = skipReason || (hasViews ? false : 'no openSource in the engine yet (views over a shared source, #382)');

test('several views on one source with writes in between', {skip, timeout: 600_000}, async t => {
  for (const run of Object.values(engines)) await checkQuery(run);
  for (const [kind, run] of Object.entries(engines)) {
    for (const seed of seeds([51, 52])) {
      await t.test(`${kind} seed ${seed}`, () => scenario(`views on ${kind}`, seed, async () => {
        const model = Model.generate({modules: 2500, seed});
        const random = rng(seed + 9);
        const db = await connectPg();
        try {
          await load(db, 'g', pgGraph(model));
          const source = await run.openSource(model.graph());
          ok(await source.write({op: 'payload', set: model.properties()}), 'source payload');
          const views = [];
          for (const open of [{limit: 100}, {limit: 150, options: {direction: 'tb'}}, {limit: 100, scene: false}]) views.push(await source.openView(open));
          let revision = source.info?.sourceRevision ?? 1;
          const ask = view => (text, init = {}) => view.run({op: 'query', query: text, ...(init.params ? {params: init.params} : {})});
          for (let i = 1; i <= 8; i++) {
            const step = model.step(random);
            await publish(db, 'g', step.pg);
            const write = ok(await source.write({op: 'change', ...(Object.keys(step.patch).length ? {patch: step.patch} : {}), ...(step.payload ? {payload: step.payload} : {})}), `step ${i} (${step.what}): write`);
            assert.ok(write.sourceRevision > revision, `step ${i}: the source revision did not move (${revision} -> ${write.sourceRevision})`);
            revision = write.sourceRevision;
            const items = suite('g', rng(seed + i), model);
            const per = [];
            for (const [v, view] of views.entries()) {
              const result = await check({items, ask: ask(view), db, context: `after write ${i} (${step.what}) on view ${v}`});
              assert.equal(result.failure, null, result.failure);
              per.push(result.answers);
              const answer = await view.run({op: 'details', nodeId: random.pick(model.modules())});
              assert.equal(answer.sourceRevision, revision, `view ${v} answers at source revision ${answer.sourceRevision}, the source is at ${revision}`);
            }
            per.slice(1).forEach((answers, v) => items.forEach((item, j) => assert.ok(same(per[0][j], answers[j]), `after write ${i}: view ${v + 1} differs from view 0 on ${item.name}`)));
          }
          // A twin: a fresh session on the final graph answers as every view does.
          const twin = createSession(run, {resident: true});
          ok(await twin.import(model.graph(), {layout: 'defer'}), 'twin import');
          ok(await twin.payload({set: model.properties()}), 'twin payload');
          const items = suite('g', rng(seed + 500), model);
          const fresh = await check({items, ask: (text, init) => twin.query(text, init), context: 'twin'});
          const viewAnswers = await check({items, ask: ask(views[1]), context: 'view 1'});
          items.forEach((item, j) => assert.ok(same(fresh.answers[j], viewAnswers.answers[j]), `view 1 differs from a fresh import of the final graph on ${item.name}`));
          // A cancelled read answers cancelled and changes nothing.
          // (A WASM engine on the calling thread cannot be interrupted: there the raw view call has no cancel; a session discards
          // the answer instead, see BudgetInit.)
          if (kind === 'native') {
            const controller = new AbortController();
            controller.abort();
            const cancelled = await views[0].run({op: 'query', query: 'MATCH (n) RETURN count(n)'}, {signal: controller.signal});
            assert.equal(cancelled.cancelled, true, `a cancelled view read: ${JSON.stringify(cancelled).slice(0, 200)}`);
          }
          assert.equal((await views[0].run({op: 'scene'})).ok, true, 'the view still draws after a cancel');
          await twin.close();
          for (const view of views) await view.close();
          await source.close();
        } finally {
          await db.close();
        }
      }));
    }
  }
});
