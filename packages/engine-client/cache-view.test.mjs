// #381: a view controller driven from a source-cache entry (`cache.view`), on the real WASM engine.
// node --test cache-view.test.mjs   (needs arqlet.wasm or a release build of the workspace)
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {createSourceCache} from './source-cache.js';

const shipped = new URL('./arqlet.wasm', import.meta.url);
const built = new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url);
const wasm = existsSync(shipped) ? shipped : built;
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;
const skip = !engine;

const graphOf = extra => ({
  nodes: [
    {id: 'a', kind: 'fn', label: 'Alpha'}, {id: 'b', kind: 'fn', label: 'Beta'}, {id: 'c', kind: 'fn', label: 'Gamma'},
    ...Array.from({length: extra}, (_, i) => ({id: `x${i}`, kind: 'fn', label: `Extra${i}`})),
  ],
  edges: [{id: 'ab', kind: 'calls', source: 'a', target: 'b'}, {id: 'bc', kind: 'calls', source: 'b', target: 'c'}],
});
const props = {a: {description: 'first'}, b: {description: 'second'}, c: {description: 'third'}};

// A database with two data sets; `loads` records the rows the engine asked for.
function database() {
  const state = {revision: 1, extra: 0, loads: []};
  const source = {
    latestRevision: async () => state.revision,
    loadRevision: async () => ({revision: state.revision, graph: graphOf(state.extra)}),
    loadProperties: async (sourceId, revision, ids, keys) => {
      state.loads.push({sourceId, revision, ids});
      if (revision !== state.revision) throw new Error('no history');
      return {nodes: Object.fromEntries(ids.nodes.filter(id => props[id]).map(id => [id, props[id]]))};
    },
  };
  return {state, source};
}

test('a controller over a cache entry resolves demands without the host nesting calls', {skip}, async () => {
  const {state, source} = database();
  const cache = createSourceCache({source, engine});
  const view = await cache.view('d1');
  const shown = await view.controller.select({nodeId: 'b'});
  assert.equal(shown.ok, true, JSON.stringify(shown));
  const details = await view.controller.whenLoaded();
  assert.equal(details?.ok, true, JSON.stringify(details));
  assert.equal(details.node.properties.description, 'second');
  assert.ok(state.loads.length >= 1);
  const focused = await view.controller.focus('c');
  assert.equal(focused.ok, true, JSON.stringify(focused));
  await view.release();
  await cache.close();
});

test('a pinned entry is not evicted for the budget until the view is released', {skip}, async () => {
  const {source} = database();
  const cache = createSourceCache({source, engine, budgetBytes: 1});
  const need = await cache.view('d1').then(() => assert.fail('admitted'), e => { assert.equal(e.code, 'tooLarge'); return e.need; });
  assert.equal(cache.stats().sources.length, 0);
  await cache.close();
  const probe = createSourceCache({source, engine});
  await probe.use('d1', () => 1);
  const size = probe.stats().heldBytes;
  await probe.close();

  // Room for one source of this size, not for two.
  const tight = createSourceCache({source, engine, budgetBytes: Math.max(need, size + need - 1)});
  const pinned = await tight.view('d1');
  await assert.rejects(() => tight.use('d2', () => 1), e => e.code === 'budget', 'no idle source to evict for d2');
  assert.deepEqual(tight.stats().sources.map(s => s.sourceId), ['d1']);
  await pinned.release();
  await tight.use('d2', () => 1);
  assert.deepEqual(tight.stats().sources.map(s => s.sourceId), ['d2'], 'released: d1 was evicted for d2');
  await tight.close();
});

test('refresh brings the source to a new revision and the controller follows; a released view refuses', {skip}, async () => {
  const {state, source} = database();
  const cache = createSourceCache({source, engine});
  const view = await cache.view('d1');
  const before = await view.controller.select({nodeId: 'a'});
  assert.equal(before.ok, true);
  state.revision = 2;
  state.extra = 2;
  const info = await view.refresh();
  assert.notEqual(info.how, 'unchanged');
  const ids = (view.controller.getState().scene?.nodes ?? []).map(n => n.id);
  assert.ok(ids.includes('x0') && ids.includes('x1'), `scene follows the revision: ${ids}`);
  assert.equal((await view.refresh()).how, 'unchanged');
  await view.release();
  await assert.rejects(() => view.refresh(), e => e.code === 'released');
  await assert.rejects(() => view.session.scene(), e => e.code === 'released');
  await cache.close();
});

test('an older revision is the host\'s to serve: a loadProperties that has no history shows as a properties error, not as data', {skip}, async () => {
  const {state, source} = database();
  const cache = createSourceCache({source, engine});
  const view = await cache.view('d1');
  // The database moves on without the cache refreshing: the cache asks for the revision it holds, the database has no history.
  state.revision = 5;
  const answer = await view.controller.select({nodeId: 'a'});
  assert.equal(answer.ok, true);
  const details = await view.controller.whenLoaded();
  // The structure is shown, the properties report the failure, nothing is invented; a refresh makes them loadable again.
  assert.equal(details.structural, true);
  assert.equal(details.properties, 'error');
  assert.equal(details.propertiesError, 'no history');
  await view.refresh();
  await view.controller.select({nodeId: 'b'});
  assert.equal((await view.controller.whenLoaded()).node.properties.description, 'second');
  await view.release();
  await cache.close();
});

test('a revision another use brought to the session reaches the controller at the next refresh', {skip}, async () => {
  const {state, source} = database();
  const cache = createSourceCache({source, engine});
  const view = await cache.view('d1');
  await view.controller.select({nodeId: 'a'});
  state.revision = 2;
  state.extra = 1;
  // Another user of the source moves the shared session; this handle's own refresh then finds nothing to do.
  await cache.use('d1', () => 1);
  assert.equal((await view.refresh()).how, 'unchanged');
  const ids = (view.controller.getState().scene?.nodes ?? []).map(n => n.id);
  assert.ok(ids.includes('x0'), `the controller took the other user's revision: ${ids}`);
  await view.release();
  await cache.close();
});

test('an entry ended while pinned is a clear error until refresh binds the handle again', {skip}, async () => {
  const {source} = database();
  const cache = createSourceCache({source, engine});
  const view = await cache.view('d1');
  await view.controller.select({nodeId: 'a'});
  assert.equal(await cache.evict('d1'), true);
  const refused = await view.controller.select({nodeId: 'b'});
  assert.equal(refused.ok, false);
  await assert.rejects(() => view.session.scene(), e => e.code === 'evicted');
  assert.equal(typeof view.session.scene, 'function', 'never "not a function"');
  await view.refresh();
  assert.equal((await view.controller.select({nodeId: 'b'})).ok, true);
  assert.equal((await view.session.scene()).nodes.length > 0, true);
  assert.deepEqual(cache.stats().sources.map(s => s.sourceId), ['d1']);
  await view.release();
  await cache.close();
});

test('release unpins even when the controller throws on cancel', {skip}, async () => {
  const {source} = database();
  const small = createSourceCache({source, engine, budgetBytes: 1});
  const need = await small.view('d1').then(() => assert.fail('admitted'), e => e.need);
  await small.close();
  const probe = createSourceCache({source, engine});
  await probe.use('d1', () => 1);
  const size = probe.stats().heldBytes;
  await probe.close();
  const cache = createSourceCache({source, engine, budgetBytes: Math.max(need, size + need - 1)});
  const view = await cache.view('d1');
  view.controller.cancel = () => { throw new Error('boom'); };
  await assert.rejects(() => view.release(), /boom/);
  await view.release(); // idempotent
  await cache.use('d2', () => 1); // d1 is not pinned any more: it goes for d2
  assert.deepEqual(cache.stats().sources.map(s => s.sourceId), ['d2']);
  await cache.close();
});
