// Provisional (ADR 0033 step 2, #366): a source with views in the WASM engine, directly and through the worker protocol
// (`worker.js` and `workerRun`, run in this process with a stand-in for the worker's globals).
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {workerRun} from './session.js';

const shipped = new URL('./arqlet.wasm', import.meta.url);
const built = new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url);
const wasm = existsSync(shipped) ? shipped : built;
const bytes = existsSync(wasm) ? readFileSync(wasm) : null;
const engine = bytes ? await createEngine(bytes) : null;
const skip = engine?.openSource ? false : 'no WASM engine with sources';

function graph(n) {
  const nodes = [];
  for (let d = 0; d < 6; d++) nodes.push({id: `d${d}`, kind: 'directory', label: `Dir ${d}`});
  for (let i = 0; i < n; i++) nodes.push({id: `f${i}`, kind: 'file', label: `file-${i}.rs`, parentId: `d${i % 6}`});
  const edges = Array.from({length: n}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `f${i}`, target: `f${(i * 7 + 3) % n}`}));
  return {nodes, edges};
}
const plain = ({sourceRevision, caughtUp, view, viewKey, ...rest}) => rest;
const steps = [
  {op: 'toggle', nodeId: 'd0'},
  {op: 'neighbourhood', nodeId: 'f1', hops: 2},
  {op: 'details', nodeId: 'f1'},
  {op: 'find', query: 'file-1'},
  {op: 'direction', direction: 'tb'},
  {op: 'scene'},
];

test('a WASM view answers what a session with the same steps answers', {skip}, () => {
  const g = graph(60);
  const source = engine.openSource(g);
  const a = source.openView({limit: 20});
  const b = source.openView({limit: 20, options: {direction: 'tb'}});
  const session = engine.openSession();
  const imported = session.run({op: 'import', graph: g, limit: 20});
  assert.deepEqual(plain(a.opened), plain(imported));
  for (const step of steps) {
    const got = a.run(step);
    assert.equal(got.sourceRevision, 1);
    assert.deepEqual(plain(got), plain(session.run(step)), JSON.stringify(step));
  }
  // The second view is untouched by the first one's edits.
  assert.notDeepEqual(b.run({op: 'scene'}).scene, a.run({op: 'scene'}).scene);
});

test('a write to a WASM source makes its views catch up', {skip}, () => {
  const source = engine.openSource(graph(60));
  const view = source.openView({limit: 20});
  view.run({op: 'toggle', nodeId: 'd0'});
  const write = source.write({op: 'patch', patch: {nodes: [{id: 'extra', kind: 'file', label: 'Extra', parentId: 'd1'}], edges: []}});
  assert.equal(write.ok, true, write.error);
  assert.equal(write.sourceRevision, 2);
  const answer = view.run({op: 'details', nodeId: 'extra'});
  assert.equal(answer.ok, true, answer.error);
  assert.equal(answer.sourceRevision, 2);
  assert.equal(answer.caughtUp.replayed, 1);
  assert.equal(view.run({op: 'patch', patch: {}}).ok, false);
  assert.equal(view.close(), true);
  assert.equal(view.run({op: 'scene'}).ok, false);
  assert.equal(source.close(), true);
  assert.throws(() => engine.openSource({nodes: 5}));
});


test('a view descriptor rebuilds the view; a viewKey alone hits or misses; an old revision is stale (#367)', {skip},  () => {
  
  const source =  engine.openSource(graph(60), {id: 'code'});
  const view =  source.openView({limit: 20, options: {direction: 'tb'}});
  const edit =  view.run({op: 'toggle', nodeId: 'd0'});
  assert.match(edit.viewKey, /^[0-9a-f]{16}$/);
  const described =  view.descriptor({lens: {name: 'flow'}});
  assert.equal(described.ok, true, described.error);
  assert.equal(described.descriptor.source, 'code');
  assert.deepEqual(described.descriptor.lens, {name: 'flow'});
  assert.notEqual(described.viewKey, edit.viewKey);
  // Rebuilt from the descriptor: the same descriptor, the same key, the same answers.
  const rebuilt =  source.openView({descriptor: JSON.parse(JSON.stringify(described.descriptor)), viewKey: described.viewKey});
  assert.equal(rebuilt.opened.viewKey, described.viewKey);
  assert.deepEqual(( rebuilt.descriptor()).descriptor, described.descriptor);
  for (const step of [{op: 'scene'}, {op: 'details', nodeId: 'f1'}, {op: 'find', query: 'file-1'}]) {
    assert.deepEqual( rebuilt.run(step),  view.run(step), JSON.stringify(step));
  }
  // A key alone: a hit answers from the held view, a miss says so.
  const hit =  source.openView({viewKey: described.viewKey});
  assert.equal(hit.opened.cached, true);
  const miss =  source.openView({viewKey: '0000000000000000'});
  assert.equal(miss.ok, false);
  assert.equal(miss.unknown, 'view');
  // A write: the old descriptor is stale (with the current revision), the view's new key is for the new revision.
  const write =  source.write({op: 'patch', patch: {nodes: [{id: 'extra', kind: 'file', label: 'Extra', parentId: 'd1'}], edges: []}});
  assert.equal(write.sourceRevision, 2);
  const stale =  source.openView({descriptor: described.descriptor});
  assert.equal(stale.ok, false);
  assert.equal(stale.stale, true);
  assert.equal(stale.sourceRevision, 2);
  const now =  view.descriptor();
  assert.equal(now.descriptor.sourceRevision, 2);
  assert.equal(( source.openView({descriptor: now.descriptor})).opened.sourceRevision, 2);
   source.close();
});

test('sources and views work through the worker protocol', {skip}, async () => {
  // The worker's own script, with the globals it expects: `self`, and `fetch` for its module.
  const listeners = [];
  const fakeSelf = {
    location: {href: 'http://localhost/worker.js?wasm=http://localhost/arqlet.wasm'},
    postMessage: data => queueMicrotask(() => listeners.forEach(l => l({data}))),
    onmessage: null,
  };
  globalThis.self = fakeSelf;
  globalThis.fetch = async () => ({ok: true, arrayBuffer: async () => bytes});
  await import('./worker.js?views-test');
  const worker = {
    postMessage: data => fakeSelf.onmessage({data: structuredClone(data)}),
    addEventListener: (type, listener) => listeners.push(listener),
  };
  const run = workerRun(worker);
  const g = graph(60);
  const source = await run.openSource(g);
  const view = await source.openView({limit: 20});
  const direct = engine.openSource(g).openView({limit: 20});
  assert.deepEqual(plain(view.opened), plain(direct.opened));
  for (const step of steps) assert.deepEqual(await view.run(step), direct.run(step), JSON.stringify(step));
  const write = await source.write({op: 'patch', patch: {nodes: [{id: 'extra', kind: 'file', label: 'Extra', parentId: 'd1'}], edges: []}});
  assert.equal(write.sourceRevision, 2);
  assert.equal((await view.run({op: 'details', nodeId: 'extra'})).caughtUp.from, 1);
  assert.equal((await view.close()).ok, true);
  assert.equal((await view.run({op: 'scene'})).ok, false);
  assert.equal((await source.close()).ok, true);
  // Lens views through the worker (#430): the same answers as the module's own, and a full set opened in the worker.
  const lensed = await run.openSource(g, {id: 'g', lenses});
  const lensView = await lensed.openView({lens: 'by3'});
  const directLens = engine.openSource(g, {id: 'g', lenses}).openView({lens: 'by3'});
  assert.deepEqual(await lensView.overview(overviewRequest()), directLens.overview(overviewRequest()));
  const set = await lensed.exportLenses({full: true});
  assert.equal(set.ok, true, JSON.stringify(set));
  const opened = await run.openSource(null, {lensSet: set.snapshot});
  assert.equal(opened.views.length, 1);
  assert.deepEqual((await opened.exportLenses({full: true})).snapshot, set.snapshot);
});

const lenses = {by3: {groups: Object.fromEntries(Array.from({length: 60}, (_, i) => [`f${i}`, [`g${i % 3}`]]))}};
const overviewRequest = (extra = {}) => ({options: {communities: 0}, ...extra});

test('WASM lens views answer what sessions with the lens answer; a snapshot restores and a full set reopens (#430)', {skip}, () => {
  const g = graph(60);
  const source = engine.openSource(g, {id: 'g', lenses});
  const view = source.openView({lens: 'by3'});
  const session = engine.openSession();
  const want = session.run({op: 'overview', graph: g, lens: 'by3', lenses, ...overviewRequest()});
  assert.deepEqual(plain(view.overview(overviewRequest())), want);
  const exported = view.exportLens();
  assert.equal(exported.ok, true);
  view.close();
  const restored = source.openView({snapshot: exported.snapshot});
  assert.deepEqual(restored.exportLens().snapshot, exported.snapshot);
  const other = engine.openSource(g, {id: 'other', lenses});
  assert.throws(() => other.openView({snapshot: exported.snapshot}), /names source/);
  const set = source.exportLenses({full: true});
  const browser = engine.openSource(null, {lensSet: set.snapshot});
  assert.equal(browser.views.length, 1);
  assert.deepEqual(browser.exportLenses({full: true}).snapshot, set.snapshot);
});

test('a WASM source answers a query without a view (#366)', {skip}, () => {
  const source = engine.openSource(graph(30));
  assert.equal(source.read({op: 'scene'}).ok, false, 'only a query is a read of the source');
  const q = {op: 'query', query: 'MATCH (n:file) RETURN count(n) AS c'};
  const answer = source.read(q);
  if (!answer.ok && /nsupported|not built|feature/i.test(answer.error ?? '')) return; // engine without the query feature
  assert.equal(answer.ok, true, JSON.stringify(answer));
  assert.equal(answer.sourceRevision, 1);
  assert.deepEqual(answer.rows, [[30]]);
  assert.deepEqual(source.openView({limit: 100}).run(q).rows, answer.rows);
  source.close();
});

// #402: the three structure reads on a source, directly and through the worker protocol; no drawn state; the same as a view's answer otherwise.
const structure = [{op: 'neighbourhood', nodeId: 'f1', hops: 2}, {op: 'details', nodeId: 'f1'}, {op: 'find', query: 'file-1'}];
const undrawn = answer => {
  const {sourceRevision, visible, distance, route, ...rest} = answer;
  if (rest.node) { const {shownAs, bounds, collapsed, ...node} = rest.node; rest.node = node; }
  if (rest.matches) rest.matches = rest.matches.map(({shownAs, ...m}) => m);
  return rest;
};

test('a WASM source answers neighbourhood, details and find without a view (#402)', {skip}, () => {
  const source = engine.openSource(graph(30));
  const view = source.openView({limit: 100});
  for (const request of structure) {
    const answer = source.read(request);
    assert.equal(answer.ok, true, JSON.stringify(answer));
    assert.equal(answer.sourceRevision, 1);
    for (const field of ['shownAs', 'bounds', 'collapsed', 'visible', 'distance', 'route']) assert.equal(JSON.stringify(answer).includes(`"${field}"`), false, `${request.op}: ${field}`);
    const {sourceRevision, caughtUp, layoutState, laidOut, ...viewed} = view.run(request);
    assert.deepEqual(answer, {...undrawn(viewed), sourceRevision: 1}, request.op);
  }
  const budget = source.read({op: 'find', query: 'file', maxSteps: 3, overBudget: 'answer'});
  assert.equal(budget.truncated, true);
  assert.equal(source.read({op: 'find', query: 'file', maxSteps: 3}).ok, false);
  assert.equal(source.read({op: 'trace', from: 'f1', to: 'f2'}).ok, false);
  source.close();
});

test('a worker source answers neighbourhood, details and find without a view (#402)', {skip}, async () => {
  const listeners = [];
  const fakeSelf = {
    location: {href: 'http://localhost/worker.js?wasm=http://localhost/arqlet.wasm'},
    postMessage: data => queueMicrotask(() => listeners.forEach(l => l({data}))),
    onmessage: null,
  };
  globalThis.self = fakeSelf;
  globalThis.fetch = async () => ({ok: true, arrayBuffer: async () => bytes});
  await import('./worker.js?source-reads-test');
  const worker = {
    postMessage: data => fakeSelf.onmessage({data: structuredClone(data)}),
    addEventListener: (type, listener) => listeners.push(listener),
  };
  const run = workerRun(worker);
  const g = graph(30);
  const source = await run.openSource(g);
  const direct = engine.openSource(g);
  for (const request of structure) assert.deepEqual(await source.read(request), direct.read(request), request.op);
  assert.equal((await source.read({op: 'scene'})).ok, false);
  await source.write({op: 'patch', patch: {nodes: [{id: 'extra', kind: 'file', label: 'Extra', parentId: 'd1'}], edges: []}});
  const found = await source.read({op: 'find', query: 'extra'});
  assert.equal(found.sourceRevision, 2);
  assert.equal(found.total, 1);
  await source.close();
});

test('WASM lens views answer find and details in the lens terms (#376)', {skip}, () => {
  const source = engine.openSource(graph(60), {id: 'g', lenses});
  const view = source.openView({lens: 'by3'});
  assert.equal(view.find({query: 'file-4'}).ok, false, 'no overview yet');
  view.overview(overviewRequest());
  const found = view.find({query: 'file-4.rs'});
  assert.equal(found.ok, true, JSON.stringify(found));
  assert.deepEqual(found.matches.map(m => m.id), ['f4']);
  assert.equal(found.matches[0].parents.length, 2, 'the source container d4, then the lens group in it');
  const groups = view.find({query: 'g', nodeKinds: ['group']});
  assert.equal(groups.total, 6, 'f(i) is in container i % 6 and group i % 3: six groups');
  const group = view.details({nodeId: groups.matches[0].id});
  assert.equal(group.node.kind, 'group');
  assert.equal(group.node.children, 10);
  assert.deepEqual(view.details({nodeId: 'f4'}).node.parents, found.matches[0].parents);
  assert.equal(view.details({edgeId: 'e4'}).edge.source, 'f4');
  const q = view.query({query: 'MATCH (n:file) RETURN count(n) AS c'});
  if (!q.ok && /nsupported|not built|feature|unknown/i.test(q.error ?? '')) return; // engine without the query feature
  assert.equal(q.answeredBy, 'source');
});
