// Random sequences of patch / payload / change group / diff on resident sessions, native and WASM in lockstep. After the
// sequence every answer is checked against PGlite (rows the harness wrote itself, step by step, as a writer would), against a
// twin session that imports the final graph fresh, and native against WASM.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createSession} from '@arqlet/engine-client/session.js';
import {Model, dumpPg, pgGraph} from './lib/model.mjs';
import {connectPg, load, publish} from './lib/pg.mjs';
import {rng, seeds, size, LARGE} from './lib/rng.mjs';
import {check, same, suite} from './lib/queries.mjs';
import {openNative, openWasm, skipReason, checkQuery} from './lib/engines.mjs';
import {scenario, ok} from './lib/scenario.mjs';

const SOURCE = 'g';
const STEPS = LARGE ? 120 : 40;
const CHECK_EVERY = LARGE ? 20 : 10;

async function startSession(run, model) {
  const session = createSession(run, {resident: true});
  ok(await session.import(model.graph(), {layout: 'defer'}), `${run.kind} import`);
  ok(await session.payload({set: model.properties()}), `${run.kind} payload`);
  return session;
}

async function apply(session, kind, strategy, step, model) {
  const label = `${kind} ${strategy} ${step.what}`;
  if (strategy === 'separate') {
    if (Object.keys(step.patch).length) ok(await session.patch(step.patch, {layout: 'defer'}), `${label}: patch`);
    if (step.payload) ok(await session.payload(step.payload), `${label}: payload`);
  } else if (strategy === 'change') {
    ok(await session.change({patch: Object.keys(step.patch).length ? step.patch : undefined, payload: step.payload ?? undefined, layout: 'defer'}), `${label}: change`);
  } else {
    const answer = ok(await session.diff(model.graph(), {payload: model.properties(), apply: true, layout: 'defer'}), `${label}: diff`);
    assert.equal(answer.expressible, true, `${label}: diff not expressible: ${answer.reasons}`);
    assert.equal(answer.applied || answer.empty, true, `${label}: diff neither applied nor empty`);
  }
}

test('random change sequences: PGlite, twin and native vs WASM agree', {skip: skipReason, timeout: 600_000}, async t => {
  const native = openNative();
  const wasm = await openWasm();
  await checkQuery(native);
  await checkQuery(wasm);
  for (const seed of seeds()) {
    await t.test(`seed ${seed}`, () => scenario('sequence', seed, async () => {
      const model = Model.generate({modules: size(), seed});
      const random = rng(seed * 7919 + 1);
      const db = await connectPg();
      try {
        await load(db, SOURCE, pgGraph(model));
        const sessions = {native: await startSession(native, model), wasm: await startSession(wasm, model)};
        const compare = async (stepNo, what) => {
          const items = suite(SOURCE, rng(seed + stepNo), model);
          const per = {};
          for (const [kind, session] of Object.entries(sessions)) {
            const result = await check({items, ask: (text, init) => session.query(text, init), db, context: `after step ${stepNo} (${what}) on ${kind}`});
            assert.equal(result.failure, null, result.failure);
            per[kind] = result.answers;
          }
          items.forEach((item, i) => assert.ok(same(per.native[i], per.wasm[i]), `after step ${stepNo} (${what}): native and WASM differ on ${item.name}\n  native: ${JSON.stringify(per.native[i]).slice(0, 300)}\n  wasm: ${JSON.stringify(per.wasm[i]).slice(0, 300)}`));
        };
        await compare(0, 'import');
        let structural = false;
        for (let i = 1; i <= STEPS; i++) {
          const step = model.step(random);
          const strategy = random.pick(['separate', 'change', 'diff']);
          step.what += `/${strategy}`;
          for (const [kind, session] of Object.entries(sessions)) await apply(session, kind, strategy, step, model);
          await publish(db, SOURCE, step.pg);
          // The engine keeps the key of the content as the host names it; a diff by key is answered from the session.
          const key = model.key();
          // Until a change of structure has been applied, a session that was imported with a deferred layout cannot record a key
          // (found by #384, see the `todo` test below).
          structural ||= Object.keys(step.patch).length > 0;
          if (structural) for (const [kind, session] of Object.entries(sessions)) {
            const set = await session.revisionKey(key);
            assert.equal(set.revisionKey, key, `step ${i} (${step.what}): ${kind} did not keep the revision key: ${JSON.stringify(set)}`);
            const byKey = await session.diff(undefined, {revisionKey: key});
            assert.equal(byKey.ok && byKey.empty, true, `step ${i} (${step.what}): ${kind} diff by the held key is not empty: ${JSON.stringify(byKey).slice(0, 200)}`);
            const unknown = await session.diff(undefined, {revisionKey: `${key}-other`});
            assert.equal(unknown.ok, false, `step ${i}: ${kind} accepted an unknown revisionKey`);
          }
          if (i % CHECK_EVERY === 0) await compare(i, step.what);
        }
        await compare(STEPS + 1, 'final');

        // The harness's own writer and model agree (a mismatch here is a harness bug, not an engine bug).
        const dumped = await dumpPg(db, SOURCE);
        assert.ok(same(dumped.graph, model.graph()), 'harness: PGlite rows differ from the model graph');
        assert.ok(same(dumped.properties, model.properties()), 'harness: PGlite properties differ from the model');

        // The twin: a fresh import of the final graph with its properties, on each engine.
        const items = suite(SOURCE, rng(seed + 99), model);
        for (const [kind, run] of [['native', native], ['wasm', wasm]]) {
          const twin = await startSession(run, model);
          const fresh = await check({items, ask: (text, init) => twin.query(text, init), context: `twin on ${kind}`});
          const evolved = await check({items, ask: (text, init) => sessions[kind].query(text, init), context: `evolved on ${kind}`});
          assert.equal(fresh.failure, null, fresh.failure);
          items.forEach((item, j) => assert.ok(same(fresh.answers[j], evolved.answers[j]),
            `${kind}: the evolved session differs from a fresh import of the same final graph on ${item.name}\n  query: ${item.text} ${JSON.stringify(item.params ?? {})}\n  evolved: ${JSON.stringify(evolved.answers[j]).slice(0, 300)}\n  twin: ${JSON.stringify(fresh.answers[j]).slice(0, 300)}`));
          // Content: what the session holds for the ids of the final graph is the model's.
          const content = await sessions[kind].content();
          const live = {nodes: {}, edges: {}};
          for (const id of Object.keys(content.nodes)) if (model.nodes.has(id) && Object.keys(content.nodes[id]).length) live.nodes[id] = content.nodes[id];
          for (const id of Object.keys(content.edges)) if (model.edges.has(id) && Object.keys(content.edges[id]).length) live.edges[id] = content.edges[id];
          assert.ok(same(live, model.properties()), `${kind}: the session's content differs from the model's properties`);
          await twin.close();
        }
        for (const session of Object.values(sessions)) await session.close();
      } finally {
        await db.close();
      }
    }));
  }
});

// Found by this suite (#384), not fixed here: a session imported with `layout: 'defer'` does not record a revision key until its
// layout is made or a structural change was applied: `revisionKey(key)` answers `null` where the doc says it records the key for
// the source graph as it is, and `diff(undefined, {revisionKey})` is then refused as unknown.
test('revisionKey records a key right after a deferred import', {skip: skipReason, todo: 'found by #384: import(g, {layout: "defer"}); revisionKey("k1") answers {ok: true, revisionKey: null}; with an eager import it answers "k1"'}, async () => {
  const graph = {nodes: [{id: 'a', kind: 'm', label: 'a'}, {id: 'b', kind: 'm', label: 'b'}], edges: [{id: 'e', kind: 'k', source: 'a', target: 'b'}]};
  for (const run of [openNative(), await openWasm()]) {
    const session = createSession(run, {resident: true});
    ok(await session.import(graph, {layout: 'defer'}), 'import');
    assert.equal((await session.revisionKey('k1')).revisionKey, 'k1', `${run.kind}: the key was not recorded`);
    await session.close();
  }
});
