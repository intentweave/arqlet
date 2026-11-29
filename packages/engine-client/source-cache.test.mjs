// The source cache (provisional, #276) with a fake engine and a fake source: no WASM needed.
// node --test source-cache.test.mjs
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {createSession} from './session.js';
import {createSourceCache} from './source-cache.js';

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
          case 'estimate': return {ok: true, estimate: {bytes: BYTES_PER_NODE * request.request.graph.nodes.length}};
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
    const cache = createSourceCache({source, engine, createSession: hasDiff ? (e, o) => withDiff(e, o) : createSession});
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

test('a failed refresh drops the session and the next use loads again', async () => {
  const engine = diffEngine([]);
  const source = fakeSource({a: {revision: 1, ids: nodes(2)}});
  const cache = createSourceCache({source, engine, createSession: (e, o) => {
    const s = withDiff(e, o);
    s.diff = async () => ({ok: false, error: 'boom'});
    return s;
  }});
  await cache.use('a', () => {});
  source.set('a', 2, nodes(3));
  await assert.rejects(cache.use('a', () => {}), {code: 'engine'});
  assert.equal(cache.stats().sources.length, 0);
  assert.equal((await cache.use('a', (s, i) => i)).how, 'load');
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
