// Progressive details (#336): the view controller on a session in demand mode (the engine through the source cache, whose
// `loadProperties` the test delays and fails on demand), and on a session with full content (nothing changes).
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createSession} from './session.js';
import {createViewController} from './view-controller.js';
import {createSourceCache} from './source-cache.js';
import {createEngine} from './wasm-client.js';

const shipped = new URL('./arqlet.wasm', import.meta.url);
const built = new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url);
const wasm = existsSync(shipped) ? shipped : built;
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;

const graph = {
  nodes: [{id: 'a', kind: 'fn', label: 'Alpha'}, {id: 'b', kind: 'fn', label: 'Beta'}, {id: 'c', kind: 'fn', label: 'Gamma'}],
  edges: [{id: 'ab', kind: 'calls', source: 'a', target: 'b'}, {id: 'bc', kind: 'calls', source: 'b', target: 'c'}],
};
const props = {a: {description: 'first'}, b: {description: 'second'}, c: {description: 'third'}};
// Lets every load that waits go on, until none is left.
const drain = async src => { for (let i = 0; i < 6; i++) { src.release(); await settled(); } };
const settled = () => new Promise(resolve => setTimeout(resolve, 5));

// A source whose loads wait for `release()` (when `gated`), count their ids and can be made to fail.
function source({gated = false} = {}) {
  const loads = [];
  const waiting = [];
  const src = {
    loads, fail: false,
    release() { while (waiting.length) waiting.shift()(); },
    latestRevision: async () => 1,
    loadRevision: async () => ({revision: 1, graph}),
    loadProperties: async (_id, _rev, ids) => {
      loads.push([...ids.nodes, ...ids.edges]);
      if (gated) await new Promise(resolve => waiting.push(resolve));
      if (src.fail) throw Error('database down');
      return {nodes: Object.fromEntries(ids.nodes.filter(id => props[id]).map(id => [id, props[id]])), edges: {}};
    },
  };
  return src;
}

async function demandView(options = {}, sourceOptions) {
  const src = source(sourceOptions);
  const cache = createSourceCache({source: src, engine});
  const session = await cache.use('s', s => s);
  const view = createViewController(session, {resolveDemand: demand => cache.resolve('s', demand), ...options});
  assert.equal((await view.import(graph)).ok, true);
  // The import starts the session's content again: demand mode (#278) is switched on after it.
  assert.equal((await view.payload({loaded: {}})).ok, true);
  return {src, cache, session, view};
}

const skip = !engine;

test('a demand-mode session: select publishes the structure at once, then the full details', {skip}, async () => {
  const {src, view, cache} = await demandView({}, {gated: true});
  const states = [];
  view.subscribe(() => states.push(view.getState().details));
  const early0 = await view.select({nodeId: 'b'});
  assert.equal(early0.properties, 'loading', 'select resolves with the structure, not after the network');
  assert.equal(early0.structural, true);
  const done = view.whenLoaded();
  await settled();
  const early = view.getState();
  assert.deepEqual(early.selection, {nodeId: 'b'});
  assert.equal(early.details.properties, 'loading');
  assert.equal(early.details.node.label, 'Beta');
  assert.equal(early.details.node.kind, 'fn');
  assert.ok(early.details.node.bounds, 'the box comes from the scene');
  assert.equal(early.error, null);
  src.release();
  const full = await done;
  assert.equal(full.ok, true);
  assert.equal(view.getState().details.properties, undefined);
  assert.deepEqual(view.getState().details.node.properties, {description: 'second'});
  assert.deepEqual(src.loads, [['b']]);
  // A second selection of the same node reads what is loaded: no further load.
  await view.select({nodeId: 'a'});
  await drain(src);
  await view.whenLoaded();
  await view.select({nodeId: 'b'});
  await view.whenLoaded();
  assert.equal(src.loads.filter(l => l[0] === 'b').length, 1);
  assert.ok(states.length >= 2);
  await cache.close();
});

test('an edge selection loads the edge row', {skip}, async () => {
  const {view, cache} = await demandView();
  const result = await view.select({edgeId: 'ab'});
  assert.equal(result.ok, true);
  await view.whenLoaded();
  assert.equal(view.getState().details.properties, undefined);
  assert.equal(view.getState().details.edge.source, 'a');
  await cache.close();
});

test('changing the selection while loading drops the old result (cancelled, not an error)', {skip}, async () => {
  const {src, view, cache} = await demandView({}, {gated: true});
  await view.select({nodeId: 'a'});
  const one = view.whenLoaded();
  await settled();
  await view.select({nodeId: 'c'});
  const two = view.whenLoaded();
  await settled();
  assert.deepEqual(view.getState().selection, {nodeId: 'c'});
  await drain(src);
  assert.equal((await one).cancelled, true);
  assert.equal((await two).ok, true);
  assert.deepEqual(view.getState().selection, {nodeId: 'c'});
  assert.deepEqual(view.getState().details.node.properties, {description: 'third'});
  assert.equal(view.getState().error, null);
  // Clearing the selection while loading publishes nothing afterwards.
  await view.select({nodeId: 'b'});
  const third = view.whenLoaded();
  await settled();
  view.select(null);
  await drain(src);
  assert.equal((await third).cancelled, true);
  assert.deepEqual([view.getState().selection, view.getState().details], [null, null]);
  await cache.close();
});

test('focus resolves with the structure while the properties load', {skip}, async () => {
  const {src, view, cache} = await demandView({}, {gated: true});
  const result = await Promise.race([view.focus('b'), new Promise(resolve => setTimeout(() => resolve('waited'), 500))]);
  assert.notEqual(result, 'waited', 'focus does not wait for the source');
  assert.equal(result.ok, true);
  assert.equal(view.getState().focus.nodeId, 'b');
  await drain(src);
  await view.whenLoaded();
  assert.equal(view.getState().details.node.properties.description, 'second');
  await cache.close();
});

test('a view step while loading supersedes the load: the structure again, then the full details', {skip}, async () => {
  const {src, view, cache} = await demandView({}, {gated: true});
  await view.select({nodeId: 'a'});
  const first = view.whenLoaded();
  await settled();
  const step = view.apply({op: 'settle'}, 'settle', {remember: false});
  await settled();
  assert.equal(view.getState().details.properties, 'loading');
  await drain(src);
  await step;
  assert.equal((await first).cancelled, true, 'the first load was superseded');
  await view.whenLoaded();
  assert.equal(view.getState().details.properties, undefined);
  assert.deepEqual(view.getState().details.node.properties, {description: 'first'});
  await cache.close();
});

test('a revision that moves during the load asks again: the panel never stays loading', {skip}, async () => {
  const src = source();
  const cache = createSourceCache({source: src, engine});
  const real = await cache.use('s', s => s);
  let bump = 0;
  const session = new Proxy(real, {get: (t, k) => (k === 'snapshot' ? t.snapshot && {...t.snapshot, revision: `${t.snapshot.revision}+${bump}`}
    : typeof t[k] === 'function' ? t[k].bind(t) : t[k])});
  const view = createViewController(session, {resolveDemand: async demand => { await cache.resolve('s', demand); bump = 1; }});
  await view.import(graph);
  await view.payload({loaded: {}});
  await view.select({nodeId: 'a'});
  await view.whenLoaded();
  assert.equal(view.getState().details.properties, undefined);
  assert.equal(view.getState().details.node.properties.description, 'first');
  await cache.close();
});

test('an error in loadProperties publishes the structure with an error state and keeps the selection', {skip}, async () => {
  const {src, view, cache} = await demandView();
  src.fail = true;
  await view.select({nodeId: 'a'});
  const result = await view.whenLoaded();
  assert.equal(result.properties, 'error');
  const s = view.getState();
  assert.deepEqual(s.selection, {nodeId: 'a'});
  assert.equal(s.details.properties, 'error');
  assert.match(s.details.propertiesError, /database down/);
  assert.equal(s.details.node.label, 'Alpha');
  assert.equal(s.error, null);
  // Selecting again after the source recovered loads them.
  src.fail = false;
  await view.select({nodeId: 'a'});
  await view.whenLoaded();
  assert.equal(view.getState().details.properties, undefined);
  assert.deepEqual(view.getState().details.node.properties, {description: 'first'});
  await cache.close();
});

test('hover prefetches once, debounced, so that the selection loads nothing more', {skip}, async () => {
  const {src, view, cache} = await demandView({prefetchDelay: 10});
  view.hover({nodeId: 'a'});
  view.hover({nodeId: 'b'});
  view.hover({nodeId: 'c'});
  await new Promise(resolve => setTimeout(resolve, 60));
  assert.deepEqual(src.loads, [['c']], 'only the element the pointer rests on');
  view.hover({edgeId: 'not-in-the-graph'});
  view.hover(null);
  await new Promise(resolve => setTimeout(resolve, 40));
  assert.equal(src.loads.length, 1);
  await view.select({nodeId: 'c'});
  assert.equal(view.getState().details.node.properties.description, 'third');
  assert.equal(src.loads.length, 1, 'selection reads what the hover loaded');
  assert.deepEqual(await view.prefetch({nodeIds: ['c']}), {ok: true, loaded: 0}, 'once per revision');
  await cache.close();
});

test('prefetchVisible loads the visible nodes in bounded batches, off by default', {skip}, async () => {
  const off = await demandView();
  await settled();
  assert.deepEqual(off.src.loads, []);
  await off.cache.close();
  const {src, cache, view} = await demandView({prefetchVisible: {maxNodes: 2, batchSize: 1}});
  await view.apply({op: 'settle'}, 'settle', {remember: false}); // a scene after demand mode is on
  await new Promise(resolve => setTimeout(resolve, 60));
  assert.equal(src.loads.length, 2);
  assert.ok(src.loads.every(l => l.length === 1));
  await cache.close();
});

test('without resolveDemand a demand answer drops the selection, as before', {skip}, async () => {
  const src = source();
  const cache = createSourceCache({source: src, engine});
  const session = await cache.use('s', s => s);
  const view = createViewController(session);
  await view.import(graph);
  await view.payload({loaded: {}});
  const result = await view.select({nodeId: 'a'});
  assert.equal(result.ok, false);
  assert.equal(view.getState().selection, null);
  assert.deepEqual(await view.prefetch({nodeIds: ['a']}), {ok: false, unsupported: true});
  await cache.close();
});

test('a session with full content: resolveDemand is never called, the same published states', {skip: skip || !engine.openSession}, async () => {
  let resolved = 0;
  const run = async options => {
    const session = createSession(engine, {resident: true});
    const view = createViewController(session, options);
    const published = [];
    view.subscribe(() => published.push(JSON.stringify(view.getState().details)));
    await view.import(graph);
    await session.payload({set: {nodes: props}});
    await view.select({nodeId: 'b'});
    view.hover({nodeId: 'a'});
    await view.prefetch({nodeIds: ['a', 'b', 'c'], edgeIds: ['ab']});
    await new Promise(resolve => setTimeout(resolve, 50));
    return {published, details: view.getState().details};
  };
  const plain = await run({});
  const wired = await run({resolveDemand: async () => { resolved += 1; }, prefetchDelay: 1, prefetchVisible: true});
  assert.equal(resolved, 0);
  assert.deepEqual(wired.published, plain.published);
  assert.equal(wired.details.properties, undefined);
  assert.equal(wired.details.node.properties.description, 'second');
});

test('a fresh import clears what was prefetched (revision numbers start again)', {skip}, async () => {
  const {src, view, cache} = await demandView();
  await view.prefetch({nodeIds: ['a']});
  assert.equal(src.loads.length, 1);
  await view.import(graph);
  await view.payload({loaded: {}});
  await view.prefetch({nodeIds: ['a']});
  assert.equal(src.loads.length, 2, 'asked again for the new content');
  await cache.close();
});

test('cache.resolve refuses a demand over maxIds', {skip}, async () => {
  const src = source();
  const cache = createSourceCache({source: src, engine});
  await cache.use('s', s => s);
  await assert.rejects(cache.resolve('s', {columns: [], rows: {nodes: ['a', 'b', 'c'], edges: []}, round: 0}, {maxIds: 2}), {code: 'demand'});
  assert.deepEqual(src.loads, []);
  await cache.close();
});
