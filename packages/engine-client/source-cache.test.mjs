// The source cache (provisional, #276) with a fake engine and a fake source: no WASM needed.
// node --test source-cache.test.mjs
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {createSession} from './session.js';
import {createSourceCache as createNew} from './source-cache.js';

// SOURCE_CACHE_FILE=./old.mjs runs the tests against another copy (to see them fail on an earlier version).
const {createSourceCache: createRaw} = process.env.SOURCE_CACHE_FILE ? await import(process.env.SOURCE_CACHE_FILE) : {createSourceCache: createNew};

// The engine-client's sessions have `diff` since #277; a test that wants a session without it strips it.
const withoutDiff = (engine, options) => { const session = createSession(engine, options); delete session.diff; return session; };
const createSourceCache = options => createRaw({createSession: withoutDiff, ...options});

const BYTES_PER_NODE = 100;

// An engine with resident sessions that keeps ids only; `log` records what it was asked.
function fakeEngine(log = []) {
  const engine = () => ({ok: false, error: 'no stateless requests'});
  let sessions = 0;
  engine.openSession = () => {
    const id = ++sessions;
    let graph = null;
    let revision = 0;
    let content = {nodes: {}, edges: {}};
    const state = () => ({revision, layoutVersion: revision, collapsedIds: []});
    return {
      close: () => { log.push(['close', id]); },
      run(request) {
        log.push([request.op, id]);
        switch (request.op) {
          case 'estimate':
            if (request.request.op === 'import' && request.request.limit === undefined) return {ok: false, error: 'Missing limit'};
            return {ok: true, estimate: {bytes: BYTES_PER_NODE * request.request.graph.nodes.length}};
          case 'memory': return {ok: true, total: BYTES_PER_NODE * (graph?.nodes.length ?? 0)};
          case 'import': graph = request.graph; revision++; content = {nodes: {}, edges: {}}; return {ok: true, ...state()};
          case 'payload':
            for (const [id, props] of Object.entries(request.set?.nodes ?? {})) content.nodes[id] = {...content.nodes[id], ...props};
            return {ok: true, contentRevision: 1};
          case 'release': content = {nodes: {}, edges: {}}; return {ok: true};
          case 'content': return {ok: true, ...content};
          case 'diff': {
            if (request.graph.inexpressible) return {ok: true, empty: false, expressible: false, applied: false, reasons: ['ports']};
            const before = graph.nodes.map(n => n.id).join();
            const after = request.graph.nodes.map(n => n.id).join();
            if (before === after && request.payload === undefined) return {ok: true, empty: true, expressible: true, applied: false};
            graph = request.graph; revision++;
            return {ok: true, empty: false, expressible: true, applied: true, ...state()};
          }
          case 'layoutMode': return {ok: false, error: 'Unsupported operation: layoutMode'};
          default: return {ok: false, error: `unknown ${request.op}`};
        }
      },
    };
  };
  return engine;
}

// A source of revisions of several graphs; `reads` counts what the "database" was asked.
function fakeSource(graphs) {
  const reads = {latest: 0, load: 0, props: 0};
  return {
    reads,
    set: (id, revision, ids, extra = {}) => { graphs[id] = {revision, ids, ...extra}; },
    latestRevision: async id => { reads.latest++; return graphs[id].revision; },
    loadRevision: async id => {
      reads.load++;
      const g = graphs[id];
      return {revision: g.revision, graph: {nodes: g.ids.map(n => ({id: n, kind: 'x', label: n})), edges: [], ...(g.inexpressible ? {inexpressible: true} : {})}, ...(g.payload ? {payload: g.payload} : {})};
    },
    loadProperties: async (id, revision, ids, keys) => {
      reads.props++;
      return {nodes: Object.fromEntries(ids.nodes.map(n => [n, Object.fromEntries(keys.map(k => [k, `${n}.${k}@${revision}`]))]))};
    },
  };
}

// A session with `diff`, like the engine-client's after #277: the cache feature-detects it.
const withDiff = (engine, options) => {
  const session = createSession(engine, options);
  session.diff = async (graph, {payload, apply}) => (await engine.openSessionLast.run({op: 'diff', graph, payload, apply}));
  return session;
};
// The fake's session handle for the diff above: the session API of this branch has no `diff`, so the test calls the engine.
function diffEngine(log) {
  const engine = fakeEngine(log);
  const open = engine.openSession;
  engine.openSession = () => { const s = open(); engine.openSessionLast = s; return s; };
  return engine;
}

const nodes = n => Array.from({length: n}, (_, i) => `n${i}`);

test('loads on first use, serializes calls per source, reuses the session', async () => {
  const log = [];
  const source = fakeSource({a: {revision: 1, ids: nodes(5)}});
  const cache = createSourceCache({source, engine: fakeEngine(log)});
  const order = [];
  const results = await Promise.all([1, 2, 3].map(i => cache.use('a', async (session, info) => {
    order.push(`start${i}`);
    await new Promise(r => setTimeout(r, 5));
    order.push(`end${i}`);
    return [i, info.how, info.revision];
  })));
  assert.deepEqual(order, ['start1', 'end1', 'start2', 'end2', 'start3', 'end3']);
  assert.deepEqual(results.map(r => r[1]), ['load', 'unchanged', 'unchanged']);
  assert.equal(log.filter(([op]) => op === 'import').length, 1);
  assert.equal(cache.stats().loads, 1);
  await cache.close();
});

test('a new revision is applied by diff where the session has it, and by import where it does not', async () => {
  for (const hasDiff of [true, false]) {
    const log = [];
    const source = fakeSource({a: {revision: 1, ids: nodes(3)}});
    const engine = diffEngine(log);
    const cache = createSourceCache({source, engine, createSession: hasDiff ? (e, o) => withDiff(e, o) : withoutDiff});
    await cache.use('a', () => {});
    source.set('a', 2, nodes(4));
    const info = await cache.use('a', (session, i) => i);
    assert.equal(info.how, hasDiff ? 'diff' : 'import');
    assert.equal(info.revision, 2);
    assert.equal(log.filter(([op]) => op === 'import').length, hasDiff ? 1 : 2);
    assert.equal(cache.stats().sources[0].bytes, 4 * BYTES_PER_NODE);
    // Nothing changed: no refresh work.
    assert.equal((await cache.use('a', (s, i) => i)).how, 'unchanged');
    await cache.close();
  }
});

test('a change the diff cannot carry is imported again', async () => {
  const engine = diffEngine([]);
  const source = fakeSource({a: {revision: 1, ids: nodes(3)}});
  const cache = createSourceCache({source, engine, createSession: (e, o) => withDiff(e, o)});
  await cache.use('a', () => {});
  source.set('a', 2, nodes(3), {inexpressible: true});
  assert.equal((await cache.use('a', (s, i) => i)).how, 'import');
  assert.equal(cache.stats().refreshes.import, 1);
});

test('the budget evicts the least recently used idle source, and a source is reloaded after eviction', async () => {
  const log = [];
  const source = fakeSource({a: {revision: 1, ids: nodes(5)}, b: {revision: 1, ids: nodes(5)}, c: {revision: 1, ids: nodes(5)}});
  const cache = createSourceCache({source, engine: fakeEngine(log), budgetBytes: 1200});
  await cache.use('a', () => {});
  await cache.use('b', () => {});
  await cache.use('a', () => {});   // a is more recent than b
  await cache.use('c', () => {});   // 3 x 500 > 1200 once estimates add up: b goes first
  assert.deepEqual(cache.stats().sources.map(s => s.sourceId).sort(), ['a', 'c']);
  assert.equal(cache.stats().evictions, 1);
  assert.ok(cache.stats().heldBytes <= 1200);
  const loads = source.reads.load;
  assert.equal((await cache.use('b', (s, i) => i)).how, 'load');
  assert.equal(source.reads.load, loads + 1);
  await cache.close();
  assert.equal(cache.stats().sources.length, 0);
});

test('a source alone over the budget is refused, and one in use is never evicted', async () => {
  const source = fakeSource({big: {revision: 1, ids: nodes(50)}, a: {revision: 1, ids: nodes(5)}, b: {revision: 1, ids: nodes(5)}});
  const cache = createSourceCache({source, engine: fakeEngine(), budgetBytes: 800});
  await assert.rejects(cache.use('big', () => {}), {code: 'tooLarge'});
  assert.equal(cache.stats().sources.length, 0);
  assert.equal(cache.stats().heldBytes, 0);
  // `a` is busy while `b` needs its room: `b` finds nothing idle to evict.
  let release;
  const busy = cache.use('a', () => new Promise(r => { release = r; }));
  await new Promise(r => setTimeout(r, 5));
  await assert.rejects(cache.use('b', () => {}), {code: 'budget'});
  release();
  await busy;
  assert.equal((await cache.use('b', (s, i) => i)).how, 'load');   // now `a` is idle and goes
  assert.deepEqual(cache.stats().sources.map(s => s.sourceId), ['b']);
});

test('minRevision refuses a source that is behind (stale), and accepts one that is not', async () => {
  const source = fakeSource({a: {revision: 3, ids: nodes(2)}});
  const cache = createSourceCache({source, engine: fakeEngine()});
  await assert.rejects(cache.use('a', () => {}, {minRevision: 4}), {code: 'stale', revision: 3});
  await cache.use('a', () => {}, {minRevision: 3});
  await assert.rejects(cache.use('a', () => {}, {minRevision: 5}), {code: 'stale'});
});

test('a refresh that throws drops the session and the next use loads again; a refused diff leaves it', async () => {
  const engine = diffEngine([]);
  const source = fakeSource({a: {revision: 1, ids: nodes(2)}});
  let mode = 'throw';
  const cache = createSourceCache({source, engine, createSession: (e, o) => {
    const s = withDiff(e, o);
    s.diff = async () => { if (mode === 'throw') throw new Error('trap'); return {ok: false, error: 'refused: validation'}; };
    return s;
  }});
  await cache.use('a', () => {});
  source.set('a', 2, nodes(3));
  await assert.rejects(cache.use('a', () => {}), /trap/);
  assert.equal(cache.stats().sources.length, 0);
  assert.equal((await cache.use('a', (s, i) => i)).how, 'load');   // loaded at revision 2 now
  mode = 'refuse';
  source.set('a', 3, nodes(4));
  await assert.rejects(cache.use('a', () => {}), {code: 'engine', refused: true});
  assert.deepEqual(cache.stats().sources.map(s => s.revision), [2]);   // intact, at the revision it had
  assert.equal(cache.stats().failures, 1);   // only the trap
});

test('close waits for a load under way and ends its engine; calls after close are refused', async () => {
  const closed = [];
  let openedEngines = 0;
  let unblock;
  const gate = new Promise(r => { unblock = r; });
  const source = fakeSource({a: {revision: 1, ids: nodes(2)}});
  const slow = {...source, loadRevision: async id => { await gate; return source.loadRevision(id); }};
  const cache = createSourceCache({source: slow, openEngine: () => { openedEngines++; return fakeEngine(); }, closeEngine: e => closed.push(e)});
  const use = cache.use('a', () => 'done');
  await new Promise(r => setTimeout(r, 5));
  const closing = cache.close();
  await assert.rejects(cache.use('a', () => {}), {code: 'closed'});
  await assert.rejects(cache.properties('a', {nodes: ['n0']}, ['k']), {code: 'closed'});
  unblock();
  assert.equal(await use, 'done');
  await closing;
  assert.equal(openedEngines, 1);
  assert.equal(closed.length, 1);
  assert.equal(cache.stats().sources.length, 0);
});

test('a refused minRevision never changes the session; a lagging source is not applied unless allowed', async () => {
  const log = [];
  const source = fakeSource({a: {revision: 5, ids: nodes(3)}});
  const cache = createSourceCache({source, engine: fakeEngine(log)});
  await cache.use('a', () => {});
  const imports = () => log.filter(([op]) => op === 'import').length;
  // The database is at 6, the caller wants 7: refused before any refresh.
  source.set('a', 6, nodes(4));
  await assert.rejects(cache.use('a', () => {}, {minRevision: 7}), {code: 'stale'});
  assert.equal(imports(), 1);
  assert.equal(cache.stats().sources[0].revision, 5);
  // A replica behind (revision 4 < held 5): served as held, flagged, not applied.
  source.set('a', 4, nodes(2));
  const info = await cache.use('a', (s, i) => i);
  assert.deepEqual([info.how, info.revision, info.behind], ['behind', 5, true]);
  assert.equal(imports(), 1);
  assert.equal(cache.stats().refreshes.behind, 1);
  // ... and refused when the caller needs more than what is held.
  await assert.rejects(cache.use('a', () => {}, {minRevision: 6}), {code: 'stale'});
  // Rollback is opt-in.
  const back = createSourceCache({source, engine: fakeEngine(), allowRollback: true});
  await back.use('a', () => {});
  source.set('a', 3, nodes(5));
  assert.equal((await back.use('a', (s, i) => i)).how, 'import');
  assert.equal(back.stats().sources[0].revision, 3);
  // Text revisions: equality only, and minRevision with them is a type error.
  source.set('a', 'v1', nodes(2));
  const text = createSourceCache({source, engine: fakeEngine()});
  await text.use('a', () => {});
  source.set('a', 'v2', nodes(3));
  assert.equal((await text.use('a', (s, i) => i)).how, 'import');
  await assert.rejects(text.use('a', () => {}, {minRevision: 1}), {code: 'type'});
});

test('properties loaded on demand are asked for again after a diff with a payload', async () => {
  const engine = diffEngine([]);
  const source = fakeSource({a: {revision: 1, ids: nodes(3)}});
  const cache = createSourceCache({source, engine, createSession: (e, o) => withDiff(e, o)});
  await cache.properties('a', {nodes: ['n0']}, ['color']);
  source.set('a', 2, nodes(4), {payload: {nodes: {n1: {size: 1}}}});
  assert.equal(await cache.properties('a', {nodes: ['n0']}, ['color']), 1);
  assert.equal(source.reads.props, 2);
});

test('an engine whose session cannot be created does not leak the engine it opened', async () => {
  const closed = [];
  const source = fakeSource({a: {revision: 1, ids: nodes(2)}});
  const cache = createSourceCache({source, openEngine: () => fakeEngine(), closeEngine: e => closed.push(e),
    createSession: () => { throw new Error('no resident sessions'); }});
  await assert.rejects(cache.use('a', () => {}), /no resident/);
  assert.equal(closed.length, 1);
});

test('evict and use of the same source from inside a callback do not deadlock', async () => {
  const log = [];
  const source = fakeSource({a: {revision: 1, ids: nodes(2)}});
  const cache = createSourceCache({source, engine: fakeEngine(log)});
  const timeout = (p, ms = 500) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error('deadlock')), ms))]);
  await timeout(cache.use('a', async () => { assert.equal(await cache.evict('a'), true); }));
  assert.equal(cache.stats().sources.length, 0);
  await timeout(cache.use('a', async () => {
    await assert.rejects(cache.use('a', () => {}), {code: 'nested'});
  }));
  assert.equal(cache.stats().sources.length, 1);
});

test('growth inside a callback is counted and evicts idle sources', async () => {
  const source = fakeSource({a: {revision: 1, ids: nodes(5)}, b: {revision: 1, ids: nodes(5)}});
  let grown = 0;
  const engine = fakeEngine();
  const open = engine.openSession;
  engine.openSession = () => { const s = open(); const run = s.run; s.run = r => (r.op === 'memory' ? {ok: true, total: 500 + grown} : run(r)); return s; };
  const cache = createSourceCache({source, engine, budgetBytes: 1200});
  await cache.use('b', () => {});
  await cache.use('a', () => { grown = 700; });
  assert.deepEqual(cache.stats().sources.map(s => s.sourceId), ['a']);
  assert.ok(cache.stats().heldBytes >= 1200);   // `a` alone stays although it is over: nothing else to give
});

test('an older engine without diff is remembered: one try, then imports', async () => {
  const engine = diffEngine([]);
  const source = fakeSource({a: {revision: 1, ids: nodes(2)}});
  let tries = 0;
  const cache = createSourceCache({source, engine, createSession: (e, o) => {
    const s = withDiff(e, o);
    s.diff = async () => { tries++; return {ok: false, error: 'Unsupported operation'}; };
    return s;
  }});
  await cache.use('a', () => {});
  for (const r of [2, 3]) {
    source.set('a', r, nodes(2 + r));
    assert.equal((await cache.use('a', (s, i) => i)).how, 'import');
  }
  assert.equal(tries, 1);
  assert.equal(cache.stats().failures, 0);
});

test('queued calls keep their source from being evicted', async () => {
  const log = [];
  const source = fakeSource({a: {revision: 1, ids: nodes(5)}, b: {revision: 1, ids: nodes(5)}, c: {revision: 1, ids: nodes(5)}});
  const cache = createSourceCache({source, engine: fakeEngine(log), budgetBytes: 1200});
  await cache.use('a', () => {});
  await cache.use('b', () => {});
  // `a` is the least recently used, but a call for it is queued behind a long one on the same source.
  let release;
  const first = cache.use('a', () => new Promise(r => { release = r; }));
  const queued = cache.use('a', () => 'second');
  await new Promise(r => setTimeout(r, 5));
  const c = cache.use('c', () => {});   // needs room: `a` is pending, so `b` goes
  await new Promise(r => setTimeout(r, 5));
  release();
  await Promise.all([first, queued, c]);
  assert.deepEqual(cache.stats().sources.map(s => s.sourceId).sort(), ['a', 'c']);
  assert.equal(log.filter(([op]) => op === 'import').length, 3);   // no reload of `a`
});

test('an import without importLimit is estimated with the default limit and no failure is counted (#380)', async () => {
  const engine = fakeEngine();
  const source = fakeSource({a: {revision: 1, ids: nodes(5)}});
  const cache = createSourceCache({source, engine, budgetBytes: 100000});
  await cache.use('a', () => {});
  assert.equal(cache.stats().estimateFailures, 0);
});

test('a failed estimate admits a conservative size and is counted', async () => {
  const engine = fakeEngine();
  const open = engine.openSession;
  engine.openSession = () => { const s = open(); const run = s.run; s.run = r => (r.op === 'estimate' ? {ok: false, error: 'no'} : run(r)); return s; };
  const source = fakeSource({a: {revision: 1, ids: nodes(5)}});
  const cache = createSourceCache({source, engine, budgetBytes: 1000});
  await assert.rejects(cache.use('a', () => {}), {code: 'tooLarge'});   // 5 x 2048 > 1000
  assert.equal(cache.stats().estimateFailures, 1);
});
test('per-source engines are closed on eviction', async () => {
  const closed = [];
  const source = fakeSource({a: {revision: 1, ids: nodes(2)}});
  const cache = createSourceCache({source, openEngine: () => fakeEngine(), closeEngine: e => closed.push(e)});
  await cache.use('a', () => {});
  assert.equal(await cache.evict('a'), true);
  assert.equal(await cache.evict('a'), false);
  assert.equal(closed.length, 1);
});

test('properties are loaded on demand, only what is missing, and belong to their revision', async () => {
  const engine = diffEngine([]);
  const source = fakeSource({a: {revision: 1, ids: nodes(3)}});
  const cache = createSourceCache({source, engine, createSession: (e, o) => withDiff(e, o)});
  assert.equal(await cache.properties('a', {nodes: ['n0', 'n1']}, ['color']), 2);
  assert.equal(await cache.properties('a', {nodes: ['n0', 'n1']}, ['color']), 0);
  assert.equal(await cache.properties('a', {nodes: ['n1', 'n2']}, ['color']), 1);
  assert.equal(source.reads.props, 2);
  const content = await cache.use('a', async () => (await engine.openSessionLast.run({op: 'content'})).nodes);
  assert.deepEqual(Object.keys(content).sort(), ['n0', 'n1', 'n2']);
  // A new revision without payload: the earlier properties are released and loaded again when asked for.
  source.set('a', 2, [...nodes(3), 'n3']);
  assert.equal(await cache.properties('a', {nodes: ['n0']}, ['color']), 1);
  const after = await cache.use('a', async () => (await engine.openSessionLast.run({op: 'content'})).nodes);
  assert.deepEqual(after, {n0: {color: 'n0.color@2'}});
});

test('the engine decides whether a diff can carry a revision, not a node count (#293)', async () => {
  const engine = diffEngine([]);
  const source = fakeSource({a: {revision: 1, ids: nodes(3)}});
  let diffs = 0;
  // A session that imported a selection answers every diff as not expressible; one that did not, applies it.
  let bounded = false;
  const cache = createSourceCache({source, engine, importLimit: 5, createSession: (e, o) => {
    const s = withDiff(e, o);
    s.diff = async () => { diffs++; return bounded ? {ok: true, empty: false, expressible: false, applied: false, reasons: ['bounded import']} : {ok: true, empty: false, expressible: true, applied: true}; };
    return s;
  }});
  await cache.use('a', () => {});
  // Over the limit, but the session holds the whole graph: diff.
  source.set('a', 2, nodes(8));
  assert.equal((await cache.use('a', (s, i) => i)).how, 'diff');
  // The session says it cannot: import.
  bounded = true;
  source.set('a', 3, nodes(9));
  assert.equal((await cache.use('a', (s, i) => i)).how, 'import');
  assert.equal(diffs, 2);
});

test('sources finishing at once under a tight budget do not wait for each other', async () => {
  const ids = ['a', 'b', 'c'];
  const source = fakeSource(Object.fromEntries(ids.map(i => [i, {revision: 1, ids: nodes(5)}])));
  let grown = 0;
  const engine = fakeEngine();
  const open = engine.openSession;
  engine.openSession = () => { const s = open(); const run = s.run; s.run = r => (r.op === 'memory' ? {ok: true, total: 500 + grown} : run(r)); return s; };
  const cache = createSourceCache({source, engine, budgetBytes: 1200});
  const timeout = (p, ms = 2000) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error('stuck')), ms))]);
  for (let round = 0; round < 5; round++) {
    grown = round * 100;
    await timeout(Promise.allSettled(ids.map(id => cache.use(id, () => new Promise(r => setTimeout(r, 3))))));
  }
  await timeout(cache.close());
  assert.equal(cache.stats().sources.length, 0);
});

test('the estimate fallback counts the view, not the whole graph', async () => {
  const engine = fakeEngine();
  const open = engine.openSession;
  engine.openSession = () => { const s = open(); const run = s.run; s.run = r => (r.op === 'estimate' ? {ok: false, error: 'no'} : run(r)); return s; };
  const source = fakeSource({a: {revision: 1, ids: nodes(100)}});
  const cache = createSourceCache({source, engine, importLimit: 10, budgetBytes: 30_000});
  await cache.use('a', () => {});   // 10 x 2048 fits; 100 x 2048 would not
  assert.equal(cache.stats().estimateFailures, 1);
});

// #294: the layout mode of the cache's sessions (on demand by default).
test('sessions are put in the on-demand layout mode by default; immediate opts out; an engine without it is detected', async () => {
  const modes = [];
  const engineWith = supported => {
    const log = [];
    const engine = diffEngine(log);
    const open = engine.openSession;
    engine.openSession = () => {
      const session = open();
      const run = session.run.bind(session);
      session.run = request => {
        if (request.op === 'layoutMode') {
          modes.push([supported, request.mode]);
          return supported ? {ok: true, layoutMode: request.mode, layoutPending: false} : {ok: false, error: 'Unsupported operation: layoutMode'};
        }
        return run(request);
      };
      return session;
    };
    return engine;
  };
  for (const supported of [true, false]) {
    const graphs = {a: {revision: 1, ids: ['x', 'y']}};
    const source = fakeSource(graphs);
    const cache = createSourceCache({source, engine: engineWith(supported), createSession: (e, o) => withDiff(e, o)});
    const first = await cache.use('a', async (session, info) => { assert.ok(session); return info.how; });
    assert.equal(first, 'load');
    source.set('a', 2, ['x', 'y', 'z']);
    assert.equal(await cache.use('a', (session, info) => info.how), 'diff', 'the refresh still works in either case');
    await cache.close();
  }
  assert.deepEqual(modes, [[true, 'onDemand'], [false, 'onDemand']], 'asked once per session; an engine that refused is not asked again');
  // Opt out: the mode is not touched.
  modes.length = 0;
  const source = fakeSource({a: {revision: 1, ids: ['x']}});
  const cache = createSourceCache({source, engine: engineWith(true), layoutMode: 'immediate', createSession: (e, o) => withDiff(e, o)});
  await cache.use('a', () => {});
  assert.deepEqual(modes, []);
  await cache.close();
  assert.throws(() => createSourceCache({source, engine: engineWith(true), layoutMode: 'later'}), TypeError);
  // Any other refusal is an error of the load (and the source is not left half loaded), not "unsupported".
  const refusing = engineWith(true);
  const open = refusing.openSession;
  refusing.openSession = () => {
    const session = open();
    const run = session.run.bind(session);
    session.run = request => (request.op === 'layoutMode' ? {ok: false, error: 'out of memory'} : run(request));
    return session;
  };
  const broken = createSourceCache({source: fakeSource({a: {revision: 1, ids: ['x']}}), engine: refusing, createSession: (e, o) => withDiff(e, o)});
  await assert.rejects(broken.use('a', () => {}), /layoutMode failed: out of memory/);
  await broken.close();
});

// An older engine answers an unknown session operation with a serde error on the snapshot it expected, not "unsupported operation".
test('an engine that answers layoutMode with its snapshot serde error is treated as lacking the operation', async () => {
  for (const error of ['invalid type: null, expected struct Snapshot', 'unknown variant `layoutMode`, expected one of `import`']) {
    const engine = diffEngine([]);
    const open = engine.openSession;
    engine.openSession = () => {
      const session = open();
      const run = session.run.bind(session);
      session.run = request => (request.op === 'layoutMode' ? {ok: false, error} : run(request));
      return session;
    };
    const cache = createSourceCache({source: fakeSource({a: {revision: 1, ids: ['x', 'y']}}), engine, createSession: (e, o) => withDiff(e, o)});
    assert.equal(await cache.use('a', (session, info) => info.how), 'load', error);
    await cache.close();
  }
});

// The demand protocol (#278) with a fake engine that answers what `demands` lists, one per call, then rows.
function demandEngine(log, demands, structure = {}) {
  const engine = fakeEngine(log);
  const open = engine.openSession;
  engine.openSession = () => {
    const s = open();
    const run = s.run.bind(s);
    let asked = 0;
    s.run = request => {
      if (request.op === 'payload') { log.push(['payload-request', request]); return run(request); }
      if (request.op === 'query' && /RETURN [nr]\.id$/.test(request.query)) {
        log.push(['structure', request.query]);
        return {ok: true, rows: (structure[request.query] ?? []).map(id => [id])};
      }
      if (request.op === 'query' || request.op === 'details' || request.op === 'find') {
        log.push([request.op, request.round]);
        const demand = demands[asked++];
        return demand ? (demand.demand ? {ok: false, error: 'demand', ...demand} : demand) : {ok: true, rows: [['done']]};
      }
      return run(request);
    };
    return s;
  };
  return engine;
}

test('a source with loadProperties is imported in on-demand mode and a demand is satisfied by the cache', async () => {
  const log = [];
  const demands = [{demand: {columns: [{on: 'nodes', key: 'status', ids: ['n0', 'n2']}], rows: {nodes: [], edges: []}, round: 1}}];
  const source = fakeSource({a: {revision: 1, ids: nodes(3)}});
  const cache = createSourceCache({source, engine: demandEngine(log, demands)});
  const answer = await cache.query('a', 'MATCH (n) RETURN n.status', {params: {x: 1}});
  assert.deepEqual(answer, {ok: true, rows: [['done']]});
  // The import is followed by `loaded: {}`: nothing is loaded yet, and the engine knows.
  const payloads = log.filter(([op]) => op === 'payload-request').map(([, r]) => r);
  assert.deepEqual(payloads[0], {op: 'payload', loaded: {}});
  // The load names the ids the engine asked for and the key; the session is told what was loaded.
  assert.equal(source.reads.props, 1);
  assert.deepEqual(payloads[1].loaded, {columns: [{on: 'nodes', key: 'status', ids: ['n0', 'n2']}]});
  assert.deepEqual(Object.keys(payloads[1].set.nodes), ['n0', 'n2']);
  // The repeat carries the round the engine named.
  assert.deepEqual(log.filter(([op]) => op === 'query').map(([, round]) => round), [0, 1]);
  await cache.close();
});

test('a whole-kind demand is loaded with loadColumn, or by listing the ids with a structure query', async () => {
  const demand = {demand: {columns: [{on: 'nodes', key: 'color', kinds: ['we`ird']}, {on: 'edges', key: 'w'}], rows: {nodes: [], edges: []}, round: 1}};
  // Without loadColumn: the ids come from the engine's structure, one query per kind.
  let log = [];
  let source = fakeSource({a: {revision: 1, ids: nodes(3)}});
  const loads = [];
  const load = source.loadProperties;
  source.loadProperties = async (id, revision, ids, keys) => { loads.push({ids, keys}); return load(id, revision, ids, keys); };
  let cache = createSourceCache({source, engine: demandEngine(log, [demand], {
    'MATCH (n:`we``ird`) RETURN n.id': ['n0', 'n1'], 'MATCH ()-[r]->() RETURN r.id': ['e0']})});
  await cache.query('a', 'q');
  assert.deepEqual(loads, [{ids: {nodes: ['n0', 'n1'], edges: []}, keys: ['color']}, {ids: {nodes: [], edges: ['e0']}, keys: ['w']}]);
  await cache.close();
  // With loadColumn: one call per column, no listing.
  log = [];
  source = fakeSource({a: {revision: 1, ids: nodes(3)}});
  const columns = [];
  source.loadColumn = async (id, revision, column) => { columns.push([revision, column]); return {n1: {color: 'red'}}; };
  cache = createSourceCache({source, engine: demandEngine(log, [demand])});
  await cache.query('a', 'q');
  assert.deepEqual(columns, [[1, {on: 'nodes', key: 'color', kinds: ['we`ird']}], [1, {on: 'edges', key: 'w'}]]);
  assert.equal(source.reads.props, 0);
  assert.equal(log.some(([op]) => op === 'structure'), false);
  const marked = log.filter(([op]) => op === 'payload-request').map(([, r]) => r.loaded).filter(l => l?.columns);
  assert.deepEqual(marked[0].columns, [{on: 'nodes', key: 'color', kinds: ['we`ird']}]);
  await cache.close();
});

test('a row demand loads every key of the ids, details and find ask the same way', async () => {
  const log = [];
  const rows = {demand: {columns: [], rows: {nodes: ['n1'], edges: ['e1']}, round: 1}};
  const source = fakeSource({a: {revision: 1, ids: nodes(3)}});
  const seen = [];
  const load = source.loadProperties;
  source.loadProperties = async (id, revision, ids, keys) => { seen.push(keys); return load(id, revision, ids, keys ?? ['all']); };
  const cache = createSourceCache({source, engine: demandEngine(log, [rows, rows])});
  assert.equal((await cache.details('a', {nodeId: 'n1'})).ok, true);
  assert.equal((await cache.find('a', 'x', {key: 'k'})).ok, true);
  assert.deepEqual(seen, [null, null]);
  const marks = log.filter(([op]) => op === 'payload-request').map(([, r]) => r.loaded).filter(l => l?.rows);
  assert.deepEqual(marks[0], {rows: {nodes: ['n1'], edges: ['e1']}});
  await cache.close();
});

test('the cache gives up after maxRounds, and a demand refused for its size is the answer', async () => {
  const again = {demand: {columns: [{on: 'nodes', key: 'k', ids: ['n0']}], rows: {nodes: [], edges: []}, round: 1}};
  const source = fakeSource({a: {revision: 1, ids: nodes(3)}});
  let cache = createSourceCache({source, engine: demandEngine([], [again, again, again, again]), maxRounds: 2});
  await assert.rejects(cache.query('a', 'q'), e => e.code === 'demand' && e.demand.columns[0].key === 'k');
  assert.equal(source.reads.props, 2);
  await cache.close();
  const refused = {ok: false, error: 'query demand refused', demandSize: 9, maxDemand: 5};
  cache = createSourceCache({source, engine: demandEngine([], [refused])});
  assert.deepEqual(await cache.query('a', 'q', {maxDemand: 5}), {ok: false, error: 'query demand refused', demandSize: 9, maxDemand: 5});
  await cache.close();
});

test('a new revision without a payload releases what was loaded; with a payload the source is complete', async () => {
  const log = [];
  const demands = [{demand: {columns: [{on: 'nodes', key: 'k', ids: ['n0']}], rows: {nodes: [], edges: []}, round: 1}}];
  const engine = demandEngine(log, demands);
  const source = fakeSource({a: {revision: 1, ids: nodes(3)}});
  const cache = createSourceCache({source, engine, createSession: (e, o) => {
    const s = createSession(e, o);
    s.diff = async () => ({ok: true, empty: false, expressible: true, applied: true});
    return s;
  }});
  await cache.query('a', 'q');
  source.set('a', 2, [...nodes(3), 'n3']);
  await cache.use('a', () => {});
  assert.equal(log.filter(([op]) => op === 'release').length, 1);
  // Nothing loaded since: the next revision releases nothing.
  source.set('a', 3, [...nodes(3), 'n4']);
  await cache.use('a', () => {});
  assert.equal(log.filter(([op]) => op === 'release').length, 1);
  await cache.close();
  // A source that brings its payload is not put in on-demand mode.
  const log2 = [];
  const complete = fakeSource({a: {revision: 1, ids: nodes(2), payload: {nodes: {n0: {k: 1}}}}});
  const cache2 = createSourceCache({source: complete, engine: demandEngine(log2, [])});
  await cache2.use('a', () => {});
  assert.equal(log2.filter(([op, r]) => op === 'payload-request' && r.loaded).length, 0);
  await cache2.close();
  // A source without loadProperties is not either.
  const log3 = [];
  const plain = fakeSource({a: {revision: 1, ids: nodes(2)}});
  delete plain.loadProperties;
  const cache3 = createSourceCache({source: plain, engine: demandEngine(log3, [])});
  await cache3.use('a', () => {});
  assert.equal(log3.filter(([op, r]) => op === 'payload-request').length, 0);
  await cache3.close();
});

test('a revision whose key is the held one is not compared or sent (#354)', async () => {
  for (const latestKey of [false, true]) {
    const log = [];
    const graphs = {a: {revision: 1, ids: nodes(3)}};
    const base = fakeSource(graphs);
    const keyOf = id => graphs[id].ids.join();
    const source = {...base, loadRevision: async id => ({...(await base.loadRevision(id)), key: keyOf(id)}),
      ...(latestKey ? {latestKey: async id => keyOf(id)} : {})};
    const cache = createSourceCache({source, engine: diffEngine(log), createSession: (e, o) => withDiff(e, o)});
    await cache.use('a', () => {});
    const loads = base.reads.load;
    // A new revision number with the same content: no read of the graph with a latest key, and no diff either way.
    base.set('a', 2, nodes(3));
    const same = await cache.use('a', (s, i) => i);
    assert.equal(same.how, 'unchanged');
    assert.equal(same.revision, 2);
    assert.equal(log.filter(([op]) => op === 'diff').length, 0);
    if (latestKey) assert.equal(base.reads.load, loads);
    assert.equal(cache.stats().refreshes.unchanged >= 1, true);
    // Another content: diffed as before, and the new key is the held one afterwards.
    base.set('a', 3, nodes(4));
    const changed = await cache.use('a', (s, i) => i);
    assert.equal(changed.how, 'diff');
    base.set('a', 4, nodes(4));
    assert.equal((await cache.use('a', (s, i) => i)).how, 'unchanged');
    assert.equal(log.filter(([op]) => op === 'diff').length, 1);
    await cache.close();
  }
});

test('a commit between the key read and the revision read never labels old content with the new revision (#354)', async () => {
  for (const pair of [false, true]) {
    const log = [];
    const graphs = {a: {revision: 1, ids: nodes(3)}};
    const base = fakeSource(graphs);
    const keyOf = id => graphs[id].ids.join();
    let commit = false;
    const source = {...base, loadRevision: async id => ({...(await base.loadRevision(id)), key: keyOf(id)}),
      latestKey: async id => {
        const key = keyOf(id);
        const revision = graphs[id].revision;
        // The commit lands right after the key was read.
        if (commit) { commit = false; base.set('a', 3, nodes(4)); }
        return pair ? {key, revision} : key;
      }};
    const cache = createSourceCache({source, engine: diffEngine(log), createSession: (e, o) => withDiff(e, o)});
    await cache.use('a', () => {});
    base.set('a', 2, nodes(3));
    commit = true;
    const first = await cache.use('a', (s, i) => i);
    if (pair) {
      // The pair is one read: old content with the old revision, repaired by the next refresh.
      assert.equal(first.how, 'unchanged');
      assert.equal(first.revision, 2);
      const next = await cache.use('a', (s, i) => i);
      assert.equal(next.how, 'diff');
      assert.equal(next.revision, 3);
    } else {
      // A bare key is not trusted when the revision moved: the revision is loaded and compared.
      assert.equal(first.how, 'diff');
      assert.equal(first.revision, 3);
    }
    await cache.close();
  }
});

test('reads through the cache with recovery on cost one cheap ping each and no export or checkpoint (#824, #826)', async () => {
  const N = 20;
  const log = [];
  const source = fakeSource({a: {revision: 1, ids: nodes(5)}});
  const cache = createSourceCache({source, engine: fakeEngine(log)});
  await cache.use('a', () => {});
  const before = log.length;
  for (let i = 0; i < N; i++) await cache.use('a', session => session.memory?.());
  const ops = log.slice(before).map(([op]) => op);
  // The ping is `changesSince` of a change the log cannot have: answered from the log's counter, no scan (the engine's test:
  // `changes_since_does_not_end_a_chunk_stretch`). Nothing else is added to the reads.
  assert.equal(ops.filter(op => op === 'changesSince').length, N);
  assert.deepEqual(ops.filter(op => op !== 'changesSince' && op !== 'memory'), []);
  await cache.close();
});
