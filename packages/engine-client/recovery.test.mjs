// Session recovery (#250, ADR 0023 S2): a resident session the engine no longer has is reopened from what the client kept
// (a lean checkpoint, the journal of changes since) and the request is repeated once. The evidence is byte equality with a
// session that was never evicted, on the real WASM engine: the engine answers "Unknown session" for a closed handle exactly
// as the worker, the native module and the backend do for an evicted one.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createSession} from './session.js';
import {createEngine} from './wasm-client.js';
import {createSourceCache} from './source-cache.js';
import {makeGraph, json, steps, runSteps} from './recovery-scenario.mjs';

const shipped = new URL('./arqlet.wasm', import.meta.url);
const built = new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url);
const wasm = existsSync(shipped) ? shipped : built;
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;
const skip = !engine;

// The WASM engine with sessions that can be evicted: `evict()` ends them in the engine (their handles then answer as the
// engine does for a session it does not have); `dieAfter[i]` makes the i-th session opened lose itself after that many requests.
function evictable({dieAfter = {}, map, failOps} = {}) {
  const handles = [];
  const wrapped = request => engine(request);
  wrapped.opened = 0;
  wrapped.openSession = () => {
    const index = wrapped.opened++;
    const inner = engine.openSession();
    let count = 0;
    const handle = {
      index,
      run: request => {
        count++;
        if (dieAfter[index] !== undefined && count > dieAfter[index]) inner.close();
        if (failOps?.has(request.op)) { wrapped.failed = (wrapped.failed ?? 0) + 1; return {ok: false, error: 'refused for the test'}; }
        return inner.run(map ? map(request) : request);
      },
      close: () => inner.close(),
      columns: inner.columns,
    };
    handles.push(handle);
    return handle;
  };
  wrapped.evict = () => { for (const h of handles) h.close(); };
  return wrapped;
}

test('a session evicted between two requests answers byte for byte as one that never was, at every point of the scenario', {skip}, async () => {
  const baseline = await runSteps(createSession(evictable(), {recovery: {checkpoint: 'journal', maxJournal: 3}}));
  // Without recovery nothing differs either: the baseline is the plain session.
  assert.deepEqual(baseline, await runSteps(createSession(evictable())));
  for (const checkpoint of ['auto', 'journal', 'change', 'manual']) {
    for (let at = 1; at < steps.length; at++) {
      const eng = evictable();
      const session = createSession(eng, {recovery: {checkpoint, maxJournal: 3}});
      const seen = await runSteps(session, {evictBefore: [at], evict: () => eng.evict()});
      assert.deepEqual(seen, baseline, `${checkpoint}, evicted before step ${at}`);
      assert.equal(session.recovery.recoveries, 1, `${checkpoint} ${at}: one recovery`);
    }
  }
});

test("the policy 'auto' renews the checkpoint when a replay would cost more than the checkpoint, and not before", {skip}, async () => {
  const cheap = createSession(evictable(), {recovery: {overhead: 1e9}});
  await cheap.import(makeGraph(), {limit: 100});
  await cheap.collapse('g1');
  await cheap.collapse('g2');
  await cheap.settled();
  assert.equal(cheap.recovery.journal, 0, 'every change is already in a checkpoint');
  assert.ok(cheap.recovery.checkpoints >= 2);
  const frugal = createSession(evictable(), {recovery: {overhead: 1e-9}});
  await frugal.import(makeGraph(), {limit: 100});
  await frugal.collapse('g1');
  await frugal.collapse('g2');
  await frugal.settled();
  assert.equal(frugal.recovery.checkpoints, 0, 'the replay is cheap against the checkpoint: none is taken');
  assert.equal(frugal.recovery.journal, 2);
  assert.equal(frugal.recovery.base, 'import');
});

test('the first checkpoint is lazy: an imported session that is only read exports nothing (#826)', {skip}, async () => {
  const seen = [];
  const eng = evictable({map: request => { seen.push(request.op); return request; }});
  // The most eager policy: a checkpoint as soon as a replay would cost anything.
  const session = createSession(eng, {recovery: {overhead: 1e9}});
  await session.import(makeGraph(), {limit: 100});
  await session.query('MATCH (n) RETURN count(n) AS c');
  await session.settled();
  assert.equal(seen.includes('export'), false, 'no hidden full export before the first change');
  assert.equal(session.recovery.checkpoints, 0);
  await session.collapse('g1');
  await session.settled();
  assert.equal(session.recovery.checkpoints, 1, 'the first change renews the checkpoint');
});

test('an eviction before every step recovers every time with the same answers', {skip}, async () => {
  const baseline = await runSteps(createSession(evictable(), {recovery: true}));
  const eng = evictable();
  const session = createSession(eng, {recovery: {checkpoint: 'journal', maxJournal: 4}});
  const seen = await runSteps(session, {evictBefore: steps.map((_, i) => i).slice(1), evict: () => eng.evict()});
  assert.deepEqual(seen, baseline);
  assert.ok(session.recovery.recoveries >= steps.length - 1);
});

test('recovery is off by default: an evicted session is answered as unknown, as before', {skip}, async () => {
  const eng = evictable();
  const session = createSession(eng);
  await session.import(makeGraph());
  eng.evict();
  const answer = await session.toggle('g0');
  assert.equal(answer.ok, false);
  assert.equal(answer.error, 'Unknown session');
  assert.equal(session.recovery.enabled, false);
});

test('the checkpoint is lean while the client holds the graph and whole once the source changed', {skip}, async () => {
  const eng = evictable();
  const session = createSession(eng, {recovery: {checkpoint: 'manual'}});
  await session.import(makeGraph(), {limit: 100});
  await session.collapse('g1');
  const first = await session.checkpoint();
  assert.equal(first.ok, true, first.error);
  assert.equal(first.lean, true, 'the imported graph is held here: only the view state crosses');
  assert.equal(session.recovery.base, 'checkpoint');
  assert.equal(session.recovery.journal, 0);
  const second = await session.checkpoint();
  assert.equal(second.lean, true, 'the digest is checked on the second one');
  await session.patch({nodes: [{id: 'extra', kind: 'symbol', label: 'Extra', parentId: 'g0'}]});
  assert.equal(session.recovery.journal, 1);
  const third = await session.checkpoint();
  assert.equal(third.lean, false, 'the source graph changed: the new graph comes whole, once');
  const fourth = await session.checkpoint();
  assert.equal(fourth.lean, true, 'and the next one is lean again');
  eng.evict();
  const answer = await session.toggle('g0');
  assert.equal(answer.ok, true, answer.error);
  const found = await session.find('Extra');
  assert.equal(found.total, 1, 'the node added after the checkpoint is there after the recovery');
});

test('a bounded import (the source graph is its selection) is checkpointed whole and recovers', {skip}, async () => {
  const graph = makeGraph(4);
  const base = createSession(evictable(), {recovery: {checkpoint: 'manual'}});
  await base.import(graph, {limit: 12});
  await base.collapse('g0');
  const expected = json(await base.exportSnapshot());
  const eng = evictable();
  const session = createSession(eng, {recovery: {checkpoint: 'manual'}});
  await session.import(graph, {limit: 12});
  await session.collapse('g0');
  const taken = await session.checkpoint();
  assert.equal(taken.ok, true, taken.error);
  assert.equal(taken.lean, false);
  eng.evict();
  assert.equal(json(await session.exportSnapshot()), expected);
});

test('stale expectations across a recovery are refused exactly as without an eviction', {skip}, async () => {
  const run = async (evictIt) => {
    const eng = evictable();
    const session = createSession(eng, {recovery: {checkpoint: 'change'}});
    await session.import(makeGraph(), {limit: 100});
    await session.collapse('g1');
    const before = {...session.snapshot};
    await session.expand('g1');
    if (evictIt) eng.evict();
    // The host acts on an older state: the engine refuses it, recovered or not.
    const stale = session.snapshot;
    const saved = {revision: stale.revision, layoutVersion: stale.layoutVersion};
    stale.layoutVersion = before.layoutVersion;
    const refused = await session.toggle('g0');
    stale.layoutVersion = saved.layoutVersion;
    stale.revision = before.revision;
    const refusedRevision = await session.toggle('g0');
    stale.revision = saved.revision;
    const fine = await session.toggle('g0');
    return json([refused, refusedRevision, fine, session.snapshot]);
  };
  const never = await run(false);
  assert.ok(JSON.parse(never)[0].ok === false, 'the stale request is refused');
  assert.equal(await run(true), never);
});

test('a deferred layout pending at eviction is pending after it, with the same patches; reads make it as before', {skip}, async () => {
  const play = async (eng, evictIt) => {
    const session = createSession(eng, {recovery: {checkpoint: 'journal', maxJournal: 2}});
    await session.import(makeGraph(), {limit: 100});
    await session.layoutMode('onDemand');
    const out = [];
    out.push(await session.patch({changeNodes: [{id: 'g0n1', label: 'One'}]}, {layout: 'defer'}));
    out.push(await session.patch({changeNodes: [{id: 'g0n2', label: 'Two'}]}, {layout: 'defer'}));
    out.push(await session.patch({changeNodes: [{id: 'g0n3', label: 'Three'}]}, {layout: 'defer'}));
    assert.equal(session.snapshot.layoutPending, true);
    // The checkpoint is not taken while the layout is pending: it would make it.
    assert.equal(session.recovery.base, 'import', 'no checkpoint while pending');
    if (evictIt) eng.evict();
    out.push(await session.patch({changeNodes: [{id: 'g0n4', label: 'Four'}]}, {layout: 'defer'}));
    out.push(session.snapshot);
    out.push(await session.scene());
    out.push(session.snapshot);
    out.push(await session.exportSnapshot());
    return json(out);
  };
  const never = await play(evictable(), false);
  const eng = evictable();
  assert.equal(await play(eng, true), never);
  assert.equal(eng.opened, 2);
});

test('content, the change log and its number survive: payload, change and the content answer as without eviction', {skip}, async () => {
  const play = async (evictAt) => {
    const eng = evictable();
    const session = createSession(eng, {recovery: {checkpoint: 'manual'}});
    await session.import(makeGraph(), {limit: 100});
    const out = [];
    out.push(await session.payload({set: {nodes: {g0n0: {a: 1}, g0n1: {a: 2}}}}));
    out.push(await session.checkpoint().then(r => r.ok));
    out.push(await session.payload({set: {nodes: {g0n2: {a: 3}}}, unset: {nodes: {g0n0: ['a']}}}));
    out.push(await session.change({patch: {changeNodes: [{id: 'g1n1', label: 'Changed'}]}, payload: {set: {nodes: {g1n1: {b: 1}}}}}));
    if (evictAt) eng.evict();
    out.push(await session.content());
    out.push(await session.changesSince(1));
    out.push(await session.payload({set: {edges: {x1: {w: 9}}}, expectedContentRevision: (await session.content()).contentRevision}));
    out.push(await session.details({nodeId: 'g0n2'}));
    return json(out);
  };
  assert.equal(await play(true), await play(false));
});

test('a session lost again and again right after recovery is reported after a few attempts', {skip}, async () => {
  // Every session opened after the first loses itself after its import: the repeated request fails each time.
  const eng = evictable({dieAfter: {1: 1, 2: 1, 3: 1, 4: 1}});
  const session = createSession(eng, {recovery: {checkpoint: 'manual'}});
  await session.import(makeGraph(), {limit: 100});
  eng.evict();
  const answer = await session.toggle('g0');
  assert.equal(answer.ok, false);
  assert.equal(answer.recoveryFailed, true);
  assert.equal(answer.evicted, true);
  assert.match(answer.error, /lost again/);
  assert.equal(eng.opened, 4, 'three new sessions, no more');
});

test('a session dropped once more while its replay runs (#328) is rebuilt again and answers as a never-evicted one', {skip}, async () => {
  const run = async eng => {
    const session = createSession(eng, {recovery: {checkpoint: 'manual'}});
    await session.import(makeGraph(), {limit: 100});
    const out = [json(await session.toggle('g0'))];
    eng.evict();
    out.push(json(await session.toggle('g0')), json(await session.toggle('g1')));
    return {out, recoveries: session.recovery.recoveries};
  };
  // The second session opened is dropped by the engine at its first replayed request, the third is not.
  const eng = evictable({dieAfter: {1: 1}});
  const got = await run(eng);
  const baseline = await run(evictable());
  assert.deepEqual(got.out, baseline.out);
  assert.equal(eng.opened, 3, 'the rebuild started again once');
  assert.equal(got.recoveries, 1);
});

test('a recovery that fails is reported once and not tried again for every request', {skip}, async () => {
  const eng = evictable();
  // The graph is not kept and nothing supplies it: recovery cannot start from the import.
  const session = createSession(eng, {recovery: {keepSource: false}});
  await session.import(makeGraph(), {limit: 100});
  eng.evict();
  const first = await session.toggle('g0');
  assert.equal(first.ok, false);
  assert.equal(first.recoveryFailed, true);
  assert.match(first.error, /not kept/);
  const opened = eng.opened;
  const second = await session.toggle('g0');
  assert.equal(second.recoveryFailed, true);
  assert.equal(eng.opened, opened, 'no second attempt');
  assert.ok(session.recovery.failed);
});

test('recovery.source supplies the graph of a lean checkpoint, which the engine checks against its digest', {skip}, async () => {
  const graph = makeGraph();
  let asked = 0;
  const eng = evictable();
  const session = createSession(eng, {recovery: {checkpoint: 'manual', keepSource: false, source: ({reason}) => { asked++; return reason ? graph : null; }}});
  await session.import(graph, {limit: 100});
  await session.collapse('g1');
  const taken = await session.checkpoint();
  assert.equal(taken.lean, true);
  const expected = json(await session.exportSnapshot());
  eng.evict();
  assert.equal(json(await session.exportSnapshot()), expected);
  assert.equal(asked, 1);
  // Another graph under the same digest is refused by the engine; the session reports it.
  const wrong = createSession(eng, {recovery: {checkpoint: 'manual', keepSource: false, source: () => makeGraph(1)}});
  await wrong.import(graph, {limit: 100});
  assert.equal((await wrong.checkpoint()).lean, true);
  eng.evict();
  const refused = await wrong.toggle('g0');
  assert.equal(refused.ok, false);
  assert.match(refused.error, /does not match/);
});

test('calls that all find the session gone recover it once', {skip}, async () => {
  const eng = evictable();
  const session = createSession(eng, {recovery: {checkpoint: 'journal', maxJournal: 2}});
  await session.import(makeGraph(), {limit: 100});
  await session.collapse('g1');
  await session.collapse('g2');
  eng.evict();
  const before = eng.opened;
  const answers = await Promise.all([session.toggle('g0'), session.find('Group'), session.details({nodeId: 'g0'}), session.toggle('g0')]);
  assert.deepEqual(answers.map(a => a.ok), [true, true, true, true]);
  assert.equal(eng.opened, before + 1);
  assert.equal(session.recovery.recoveries, 1);
});

test('ping finds out whether the engine has the session and recovers it', {skip}, async () => {
  const eng = evictable();
  const session = createSession(eng, {recovery: true});
  await session.import(makeGraph(), {limit: 100});
  assert.deepEqual(await session.ping(), {ok: true, recovered: false});
  eng.evict();
  assert.equal((await session.ping()).recovered, true);
  assert.equal((await session.ping()).recovered, false);
});

test('the journal is bounded while a layout stays pending: past the limit the session says it cannot be recovered', {skip}, async () => {
  const eng = evictable();
  const session = createSession(eng, {recovery: {maxJournalBytes: 100}});
  await session.import(makeGraph(), {limit: 100});
  await session.layoutMode('onDemand');
  for (let i = 0; i < 12; i++) await session.patch({changeNodes: [{id: 'g0n1', label: `Label number ${i} with some text`}]}, {layout: 'defer'});
  assert.equal(session.recovery.base, null);
  eng.evict();
  const answer = await session.toggle('g0');
  assert.equal(answer.recoveryFailed, true);
  assert.match(answer.error, /journal outgrew/);
});

test('a recycled session (a new engine) keeps its recovery state', {skip}, async () => {
  const first = evictable();
  const session = createSession(first, {recovery: {checkpoint: 'journal', maxJournal: 2}});
  await session.import(makeGraph(), {limit: 100});
  await session.collapse('g1');
  const second = evictable();
  assert.equal((await session.recycle(second)).ok, true);
  await session.collapse('g2');
  second.evict();
  const reference = createSession(evictable(), {recovery: true});
  await reference.import(makeGraph(), {limit: 100});
  await reference.collapse('g1');
  await reference.collapse('g2');
  assert.equal(json(await session.exportSnapshot()), json(await reference.exportSnapshot()));
  assert.equal(second.opened, 2, 'recovered on the second engine');
});

test('the source cache recovers an evicted source instead of loading it again (how: recovered)', {skip}, async () => {
  const graph = makeGraph();
  const reads = {latest: 0, load: 0};
  const source = {
    latestRevision: async () => { reads.latest++; return 1; },
    loadRevision: async () => { reads.load++; return {revision: 1, graph}; },
  };
  const eng = evictable();
  const cache = createSourceCache({source, engine: eng});
  const first = await cache.use('s', async (session, info) => {
    await session.collapse('g1');
    return info.how;
  });
  assert.equal(first, 'load');
  assert.equal(reads.load, 1);
  eng.evict();
  const how = await cache.use('s', async (session, info) => {
    const scene = await session.scene();
    assert.ok(scene.nodes.length > 0);
    assert.equal(session.isCollapsed('g1'), true);
    return info.how;
  });
  assert.equal(how, 'recovered');
  // The revision is read once more: recovery asks the source for the graph of the checkpoint. It is not imported again.
  assert.equal(reads.load, 2);
  assert.equal(cache.stats().loads, 1, 'no new import');
  assert.equal(cache.stats().recoveries, 1);
  await cache.close();
});

test('the source cache loads again when recovery is not possible (the source moved on)', {skip}, async () => {
  const graph = makeGraph();
  let revision = 1;
  let current = graph;
  const reads = {load: 0};
  const source = {
    latestRevision: async () => revision,
    loadRevision: async () => { reads.load++; return {revision, graph: current}; },
  };
  const eng = evictable();
  const cache = createSourceCache({source, engine: eng});
  await cache.use('s', async s => { await s.collapse('g1'); });
  eng.evict();
  // The source moved on while the session was gone, and the graph of the checkpoint is not the latest any more.
  revision = 2;
  current = {...graph, nodes: [...graph.nodes, {id: 'late', kind: 'symbol', label: 'Late', parentId: 'g0'}]};
  const how = await cache.use('s', async (s, info) => info.how);
  assert.equal(how, 'load');
  assert.equal(cache.stats().recoveryFailures, 1);
  assert.equal(cache.stats().loads, 2);
  await cache.close();
});

test('demand marks (what the host loaded) survive a recovery, from the checkpoint and from the journal', {skip}, async () => {
  const play = async (evictAt, checkpointAt) => {
    const eng = evictable();
    const session = createSession(eng, {recovery: {checkpoint: 'manual'}});
    await session.import(makeGraph(), {limit: 100});
    const out = [await session.payload({loaded: {}})];
    out.push(await session.details({nodeId: 'g0n0'}));
    out.push(await session.payload({set: {nodes: {g0n0: {loc: 3}}}, loaded: {nodes: {keys: ['loc'], ids: ['g0n0']}}}));
    if (checkpointAt) out.push((await session.checkpoint()).ok);
    out.push(await session.payload({set: {nodes: {g0n1: {loc: 4}}}}));
    if (evictAt) eng.evict();
    out.push(await session.content());
    out.push(await session.details({nodeId: 'g0n0'}));
    out.push(await session.details({nodeId: 'g0n2'}));
    return json(out);
  };
  const withMarks = await play(false, true);
  assert.ok(/"loaded"/.test(withMarks), 'the content carries marks');
  assert.equal(await play(true, true), withMarks, 'from a checkpoint');
  assert.equal(await play(true, false), await play(false, false), 'from the journal');
});

// ---- Review findings of #308 ----

test('a diff that only completes the payload marks is journaled: a recovery ends the mode as the live session did', {skip}, async () => {
  const play = async evict => {
    const eng = evictable();
    const session = createSession(eng, {recovery: {checkpoint: 'manual'}});
    const graph = makeGraph();
    await session.import(graph, {limit: 100});
    const out = [await session.payload({loaded: {}})];
    const before = session.recovery.journal;
    const diff = await session.diff(graph, {payload: {nodes: {}, edges: {}}, apply: true});
    assert.equal(diff.applied, false, 'no patch, no new revision');
    assert.equal(diff.changed, true, 'but the session changed');
    assert.equal(session.recovery.journal, before + 1, 'the diff is in the journal');
    if (evict) eng.evict();
    out.push(await session.content());
    out.push(await session.change({payload: {set: {nodes: {g0n0: {a: 1}}}}}).then(a => a.sequence));
    return json(out);
  };
  const live = await play(false);
  assert.ok(!/"loaded"/.test(live), 'the live session is complete');
  assert.equal(await play(true), live);
});

test('marks of keep are never reused after a recovery from a checkpoint: an older mark is evicted, not another snapshot', {skip}, async () => {
  const eng = evictable();
  const session = createSession(eng, {recovery: {checkpoint: 'manual'}});
  await session.import(makeGraph(), {limit: 100});
  const m1 = (await session.keep()).mark;
  await session.collapse('g1');
  const m2 = (await session.keep()).mark;
  assert.deepEqual([m1, m2], [1, 2]);
  assert.equal((await session.checkpoint()).ok, true);
  eng.evict();
  await session.collapse('g2');
  const m3 = (await session.keep()).mark;
  assert.equal(m3, 3, 'the count goes on');
  const old = await session.recall(m1);
  assert.equal(old.ok, false);
  assert.equal(old.evicted, true, 'kept snapshots are lost on a recovery from a checkpoint; their marks are not reused');
  assert.equal((await session.recall(m3)).ok, true);
});

test('marks are not reused either when the base is an import that replaced an earlier one', {skip}, async () => {
  const eng = evictable();
  const session = createSession(eng, {recovery: {checkpoint: 'manual'}});
  await session.import(makeGraph(), {limit: 100});
  assert.equal((await session.keep()).mark, 1);
  await session.import(makeGraph(), {limit: 100});
  eng.evict();
  await session.collapse('g1');
  assert.equal((await session.keep()).mark, 2);
  assert.equal((await session.recall(1)).evicted, true);
});

test('a wall-clock refine is not byte-recoverable: refused until a checkpoint, which follows by itself', {skip}, async () => {
  // The WASM engine has no clock: the budget by time is run as a budget of work, the session sees `budgetMs`.
  const map = request => (request.budgetMs !== undefined ? {...request, budgetMs: undefined, workBudget: 4} : request);
  const manual = evictable({map});
  const a = createSession(manual, {recovery: {checkpoint: 'manual'}});
  await a.import(makeGraph(), {limit: 100});
  const refined = await a.apply({op: 'refine', budgetMs: 50});
  assert.equal(refined.ok, true, refined.error);
  assert.ok(a.recovery.unreplayable, 'flagged');
  manual.evict();
  const lost = await a.collapse('g1');
  assert.equal(lost.recoveryFailed, true);
  assert.match(lost.error, /budgetMs/);
  // With the policy 'auto' a checkpoint is taken after it, which makes the session recoverable again.
  const eng = evictable({map});
  const b = createSession(eng, {recovery: {checkpoint: 'auto'}});
  await b.import(makeGraph(), {limit: 100});
  await b.apply({op: 'refine', budgetMs: 50});
  await b.settled();
  assert.equal(b.recovery.unreplayable, null);
  const before = json(await b.exportSnapshot());
  eng.evict();
  assert.equal(json(await b.exportSnapshot()), before, 'the refined layout, not a replay of it');
  assert.equal(b.recovery.recoveries, 1);
  // A refine by work budget is replayed and needs no checkpoint.
  const c = createSession(evictable(), {recovery: {checkpoint: 'manual'}});
  await c.import(makeGraph(), {limit: 100});
  await c.apply({op: 'refine', workBudget: 4});
  assert.equal(c.recovery.unreplayable, null);
});

test('a loaded snapshot is the base of a recovery, with its content and sequence, also when it came through restore', {skip}, async () => {
  const source = createSession(evictable(), {});
  await source.import(makeGraph(), {limit: 100});
  await source.payload({set: {nodes: {g0n0: {a: 1}}}});
  await source.collapse('g1');
  const stored = (await source.exportSnapshot());
  const content = await source.content();
  const {ok: _ok, sequence, ...table} = content;
  const play = async evict => {
    const eng = evictable();
    const session = createSession(eng, {recovery: {checkpoint: 'manual'}});
    const restored = await session.restore(stored, {content: table, sequence});
    assert.equal(restored.ok, true, restored.error);
    assert.equal(session.recovery.base, 'checkpoint');
    await session.payload({set: {nodes: {g0n1: {b: 2}}}});
    if (evict) eng.evict();
    return json([await session.content(), await session.expand('g1'), await session.scene()]);
  };
  const live = await play(false);
  assert.equal(await play(true), live);
});

test('a failing checkpoint is not tried again at every step', {skip}, async () => {
  const eng = evictable({failOps: new Set(['export'])});
  const session = createSession(eng, {recovery: {checkpoint: 'change'}});
  await session.import(makeGraph(), {limit: 100});
  for (let i = 0; i < 40; i++) await session.toggle('g1');
  await session.settled();
  assert.ok(eng.failed >= 1);
  assert.ok(eng.failed <= 8, `tried ${eng.failed} times in 40 steps`);
});

test('a source refreshed by diff is loaded again after an eviction (the base graph is no longer the latest); a checkpoint taken since recovers', {skip}, async () => {
  const first = makeGraph();
  const second = {...first, nodes: [...first.nodes, {id: 'late', kind: 'symbol', label: 'Late', parentId: 'g0'}]};
  let revision = 1;
  const source = {
    latestRevision: async () => revision,
    loadRevision: async () => ({revision, graph: revision === 1 ? first : second}),
  };
  const eng = evictable();
  const cache = createSourceCache({source, engine: eng});
  await cache.use('s', async s => { await s.collapse('g1'); });
  revision = 2;
  const how = await cache.use('s', async (s, info) => { await s.scene(); await s.settled(); return info.how; });
  assert.equal(how, 'diff');
  eng.evict();
  const after = await cache.use('s', async (s, info) => ({how: info.how, found: (await s.find('Late')).ok}));
  assert.equal(after.how, 'load', 'no checkpoint since the source changed: loaded again');
  assert.equal(after.found, true);
  assert.equal(cache.stats().recoveryFailures, 1);
  // A checkpoint taken at the new revision makes the next eviction recoverable.
  await cache.use('s', async s => { await s.checkpoint(); });
  eng.evict();
  const again = await cache.use('s', async (s, info) => info.how);
  assert.equal(again, 'recovered');
  await cache.close();
});
