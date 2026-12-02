// The source cache over PGlite as a database (the adapter of examples/graph-postgres): a writer publishes revisions between
// reads, the cache brings its session up to date by diff (or by a held revision key), properties arrive by demand. Every answer
// is checked against SQL over the same rows, against a twin session that imports the final graph, and native against WASM.
// Then recovery: a native engine with a tiny `sessionBytes` drops sessions between requests; the answers must not change.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createSession} from '@arqlet/engine-client/session.js';
import {createSourceCache} from '@arqlet/engine-client/source-cache.js';
import {Model, pgGraph} from './lib/model.mjs';
import {connectPg, load, publish} from './lib/pg.mjs';
import {createPostgresSource} from '../../examples/graph-postgres/source.mjs';
import {rng, seeds, size, LARGE} from './lib/rng.mjs';
import {check, same, suite} from './lib/queries.mjs';
import {openNative, openWasm, skipReason, checkQuery} from './lib/engines.mjs';
import {scenario, ok} from './lib/scenario.mjs';

const STEPS = LARGE ? 40 : 14;
const viewOptions = {levelOfDetail: {nodes: 300}};

test('source cache over PGlite: writers, diffs, held keys, demand-loaded properties, twin and native vs WASM', {skip: skipReason, timeout: 600_000}, async t => {
  const engines = {native: openNative(), wasm: await openWasm()};
  for (const run of Object.values(engines)) await checkQuery(run);
  for (const seed of seeds([21, 22])) {
    await t.test(`seed ${seed}`, () => scenario('source-cache', seed, async () => {
      const model = Model.generate({modules: Math.min(size(), 4000), seed});
      const random = rng(seed * 31 + 5);
      const db = await connectPg();
      const caches = {};
      try {
        await load(db, 'g', pgGraph(model));
        const sources = {};
        for (const [kind, run] of Object.entries(engines)) {
          sources[kind] = createPostgresSource(db);
          caches[kind] = createSourceCache({source: sources[kind], engine: run, importOptions: viewOptions});
        }
        const compare = async (stepNo, what) => {
          const items = suite('g', rng(seed + stepNo), model);
          const per = {};
          for (const [kind, cache] of Object.entries(caches)) {
            const result = await check({items, ask: (text, init) => cache.query('g', text, init), db, context: `after step ${stepNo} (${what}) on ${kind}`});
            assert.equal(result.failure, null, result.failure);
            per[kind] = result.answers;
          }
          items.forEach((item, i) => assert.ok(same(per.native[i], per.wasm[i]), `after step ${stepNo}: native and WASM differ on ${item.name}`));
        };
        const how = async (cache, expected, what) => {
          const info = await cache.use('g', (session, i) => i);
          assert.equal(info.how, expected, `${what}: the cache found the source '${info.how}', expected '${expected}'`);
          return info;
        };
        for (const cache of Object.values(caches)) assert.equal((await how(cache, 'load', 'first use')).revision, 1);
        await compare(0, 'load');

        let revision = 1;
        for (let i = 1; i <= STEPS; i++) {
          // Writers publish one or two revisions between reads (a race the cache must see through: it reads the latest).
          const writes = random.chance(0.3) ? 2 : 1;
          let last;
          for (let w = 0; w < writes; w++) {
            const step = model.step(random);
            last = step.what;
            await publish(db, 'g', step.pg);
            revision++;
          }
          for (const [kind, cache] of Object.entries(caches)) {
            const info = await how(cache, 'diff', `step ${i} (${last}) on ${kind}`);
            assert.equal(info.revision, revision, `step ${i}: ${kind} holds revision ${info.revision}, the database is at ${revision}`);
          }
          // An empty revision moves the number and keeps the key: no structure read.
          if (random.chance(0.25)) {
            await publish(db, 'g', {});
            revision++;
            for (const [kind, cache] of Object.entries(caches)) {
              const before = sources[kind].reads.structure;
              await how(cache, 'unchanged', `step ${i} empty revision on ${kind}`);
              assert.equal(sources[kind].reads.structure, before, `${kind}: an unchanged key must not read the structure`);
            }
          }
          if (i % 4 === 0 || i === STEPS) await compare(i, last);
        }
        for (const [kind, cache] of Object.entries(caches)) {
          const stats = cache.stats();
          assert.equal(stats.failures, 0, `${kind}: the cache counted failures`);
          assert.equal(stats.refreshes.import, 0, `${kind}: a diff was expected each time, the cache imported ${stats.refreshes.import} times`);
        }

        // The twin: a fresh session on the final graph with all its properties.
        const items = suite('g', rng(seed + 77), model);
        for (const [kind, run] of Object.entries(engines)) {
          const twin = createSession(run, {resident: true});
          ok(await twin.import(model.graph(), {layout: 'defer'}), 'twin import');
          ok(await twin.payload({set: model.properties()}), 'twin payload');
          const fresh = await check({items, ask: (text, init) => twin.query(text, init), context: `twin on ${kind}`});
          const cached = await check({items, ask: (text, init) => caches[kind].query('g', text, init), context: `cache on ${kind}`});
          assert.equal(cached.failure, null, cached.failure);
          items.forEach((item, i) => assert.ok(same(fresh.answers[i], cached.answers[i]), `${kind}: the cache differs from a fresh import of the final graph on ${item.name}\n  cache: ${JSON.stringify(cached.answers[i]).slice(0, 300)}\n  twin: ${JSON.stringify(fresh.answers[i]).slice(0, 300)}`));
          await twin.close();
        }
      } finally {
        for (const cache of Object.values(caches)) await cache.close();
        await db.close();
      }
    }));
  }
});

test('recovery after eviction: a session dropped for sessionBytes is rebuilt and answers as before', {skip: skipReason, timeout: 600_000}, async t => {
  await checkQuery(openNative());
  for (const seed of seeds([31])) {
    await t.test(`seed ${seed}`, () => scenario('recovery', seed, async () => {
      const models = {a: Model.generate({modules: 1500, seed}), b: Model.generate({modules: 1500, seed: seed + 1})};
      const random = rng(seed);
      const db = await connectPg();
      // A limit of 1 byte: whenever another source's session runs, this one is dropped (the native store's byte limit).
      const run = openNative({sessionBytes: 1});
      const source = createPostgresSource(db);
      const cache = createSourceCache({source, engine: run, importOptions: viewOptions});
      try {
        for (const id of ['a', 'b']) await load(db, id, pgGraph(models[id]));
        const probe = async (id, stepNo) => {
          const items = suite(id, rng(seed + stepNo), models[id]);
          const result = await check({items, ask: (text, init) => cache.query(id, text, init), db, context: `source ${id}, round ${stepNo}`});
          assert.equal(result.failure, null, result.failure);
        };
        await probe('a', 0);
        await probe('b', 0);
        // Phase 1, no writes: each probe finds its session dropped (the other source ran last) and the source at the revision
        // the session was imported from, so the engine session is reopened from its checkpoint and journal, not imported again.
        for (let i = 1; i <= 4; i++) await probe(i % 2 ? 'a' : 'b', i);
        const quiet = cache.stats();
        assert.equal(quiet.failures, 0, 'failures');
        assert.ok(quiet.recoveries >= 3, `sessions dropped at an unchanged revision must be recovered (recoveries ${quiet.recoveries}, recovery failures ${quiet.recoveryFailures}, loads ${quiet.loads})`);
        assert.equal(quiet.recoveryFailures, 0, `recovery failures at an unchanged revision: ${quiet.recoveryFailures}`);
        assert.ok(run.sessions().evicted > 0, 'the native store dropped no session: the byte limit did not take effect');
        // Phase 2, with writes: a dropped session of a changed source is brought up to date (diff or a new load); answers hold.
        for (let i = 5; i <= 10; i++) {
          const id = random.pick(['a', 'b']);
          const step = models[id].step(random);
          await publish(db, id, step.pg);
          await probe(id === 'a' ? 'b' : 'a', i);
          await probe(id, i);
        }
        assert.equal(cache.stats().failures, 0, 'failures after writes');
      } finally {
        await cache.close();
        await db.close();
      }
    }));
  }
});
