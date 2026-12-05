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
            // #402: the source answers details and neighbourhood on the whole graph without a view, at its own revision: what a view
            // answers, without the drawn state.
            const probe = random.pick(model.modules());
            const read = ok(await source.read({op: 'details', nodeId: probe}), `step ${i}: source details`);
            assert.equal(read.sourceRevision, revision, `step ${i}: a source read names the source's revision`);
            const viewed = await views[0].run({op: 'details', nodeId: probe});
            const {shownAs, bounds, collapsed, ...facts} = viewed.node;
            assert.deepEqual(read.node, facts, `step ${i}: source details of ${probe} differ from a view's`);
            const around = ok(await source.read({op: 'neighbourhood', nodeId: probe, hops: 2}), `step ${i}: source neighbourhood`);
            const aroundView = await views[0].run({op: 'neighbourhood', nodeId: probe, hops: 2});
            for (const field of ['nodes', 'edges', 'hops']) assert.deepEqual(around[field], aroundView[field], `step ${i}: source neighbourhood ${field} of ${probe}`);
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
          // #367: the descriptor of a view that went through the writes and an edit rebuilds a view that answers alike (queries and
          // scene), a viewKey alone finds the held view, an unknown one says so, and the descriptor goes stale with the next write.
          const edit = ok(await views[1].run({op: 'direction', direction: 'lr'}), 'edit before the descriptor');
          const described = await views[1].descriptor();
          ok(described, 'descriptor');
          assert.equal(described.viewKey, edit.viewKey, 'the edit answered the key of the descriptor');
          const rebuilt = await source.openView({descriptor: JSON.parse(JSON.stringify(described.descriptor)), viewKey: described.viewKey});
          ok(rebuilt.opened, 'rebuilt from the descriptor');
          assert.deepEqual((await rebuilt.descriptor()).descriptor, described.descriptor, 'the rebuilt view describes itself the same');
          const again = await check({items, ask: ask(rebuilt), context: 'rebuilt view'});
          const original = await check({items, ask: ask(views[1]), context: 'original view'});
          items.forEach((item, j) => assert.ok(same(original.answers[j], again.answers[j]), `rebuilt view differs from the original on ${item.name}`));
          // (The counters `revision` and `layoutVersion` go on counting from the drawings a view replaced; a rebuilt view starts again.)
          const drawn = async view => { const {scene: {revision, layoutVersion, ...scene}, ...rest} = await view.run({op: 'scene'}); return {...rest, scene}; };
          assert.deepEqual(await drawn(rebuilt), await drawn(views[1]), 'the rebuilt view draws what the original draws');
          assert.equal((await source.openView({viewKey: described.viewKey})).opened.cached, true, 'a viewKey alone finds the held view');
          assert.equal((await source.openView({viewKey: '0123456789abcdef'})).unknown, 'view');
          const next = model.step(random);
          ok(await source.write({op: 'change', ...(Object.keys(next.patch).length ? {patch: next.patch} : {}), ...(next.payload ? {payload: next.payload} : {})}), 'write after the descriptor');
          const stale = await source.openView({descriptor: described.descriptor});
          assert.equal(stale.stale, true, 'a descriptor of an older source revision is stale');
          assert.equal(stale.sourceRevision, revision + 1);
          await rebuilt.close();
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
