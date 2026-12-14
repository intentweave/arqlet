// Provisional (ADR 0033 step 2, #366): views over a shared source through the native module. A view answers what a session with
// the same steps answers (apart from `sourceRevision`), reads of several views run together, and a write to the source makes the
// views catch up. Needs the native module (see index.test.mjs).
import test from 'node:test';
import assert from 'node:assert/strict';
import {loadNativeEngine, nativeAvailable, nativeLoadError} from './index.js';

const native = nativeAvailable();
if (!native && (process.env.CI || process.env.ARQLET_REQUIRE_NATIVE)) throw nativeLoadError();
const skip = native ? false : 'no native module';

function graph(n) {
  const nodes = [];
  for (let d = 0; d < 6; d++) nodes.push({id: `d${d}`, kind: 'directory', label: `Dir ${d}`});
  for (let i = 0; i < n; i++) nodes.push({id: `f${i}`, kind: 'file', label: `file-${i}.rs`, parentId: `d${i % 6}`});
  const edges = Array.from({length: n}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `f${i}`, target: `f${(i * 7 + 3) % n}`}));
  return {nodes, edges};
}

const plain = ({sourceRevision, caughtUp, view, viewKey, ...rest}) => rest;

test('a view answers what a session with the same steps answers', {skip}, async () => {
  const engine = loadNativeEngine();
  const g = graph(60);
  const source = await engine.openSource(g);
  assert.equal(source.info.sourceRevision, 1);
  const view = await source.openView({limit: 20});
  const session = await engine.openSession();
  const imported = await session.run({op: 'import', graph: g, limit: 20});
  assert.deepEqual(plain(view.opened), plain(imported));
  for (const step of [
    {op: 'toggle', nodeId: 'd0'},
    {op: 'neighbourhood', nodeId: 'f1', hops: 2},
    {op: 'details', nodeId: 'f1'},
    {op: 'find', query: 'file-1'},
    {op: 'direction', direction: 'tb'},
    {op: 'scene'},
  ]) {
    const a = await view.run(step);
    assert.equal(a.sourceRevision, 1);
    assert.deepEqual(plain(a), plain(await session.run(step)), JSON.stringify(step));
  }
});

test('reads of several views run together and answer as one after the other', {skip}, async () => {
  const engine = loadNativeEngine();
  const source = await engine.openSource(graph(400));
  const views = await Promise.all([20, 20, 40].map(limit => source.openView({limit})));
  const requests = Array.from({length: 30}, (_, i) => ({op: 'neighbourhood', nodeId: `f${i * 7}`, hops: 2}));
  const expected = [];
  for (const v of views) expected.push(await Promise.all(requests.map(r => v.run(r))));
  const again = await Promise.all(views.map(v => Promise.all(requests.map(r => v.run(r)))));
  assert.deepEqual(again, expected);
  const list = engine.sourcesAndViews();
  assert.equal(list.sources.length, 1);
  assert.equal(list.views.length, 3);
});

test('a write to the source makes the views catch up, and a closed view or source is unknown', {skip}, async () => {
  const engine = loadNativeEngine();
  const source = await engine.openSource(graph(60));
  const a = await source.openView({limit: 20});
  const b = await source.openView({limit: 20, options: {direction: 'tb'}});
  await a.run({op: 'toggle', nodeId: 'd0'});
  const write = await source.write({op: 'patch', patch: {nodes: [{id: 'extra', kind: 'file', label: 'Extra', parentId: 'd1'}], edges: [{id: 'ex', kind: 'calls', source: 'f1', target: 'extra'}]}});
  assert.equal(write.ok, true, write.error);
  assert.equal(write.sourceRevision, 2);
  const answer = await a.run({op: 'details', nodeId: 'extra'});
  assert.equal(answer.ok, true, answer.error);
  assert.equal(answer.sourceRevision, 2);
  assert.equal(answer.caughtUp.rebuilt, true);
  assert.equal(answer.caughtUp.replayed, 1);
  const refused = await a.run({op: 'patch', patch: {}});
  assert.equal(refused.ok, false);
  assert.equal((await b.run({op: 'details', nodeId: 'extra'})).caughtUp.from, 1);
  assert.deepEqual(await a.close(), {ok: true});
  assert.equal((await a.run({op: 'scene'})).ok, false);
  assert.equal((await b.run({op: 'scene'})).ok, true);
  assert.deepEqual(await source.close(), {ok: true});
  assert.equal((await b.run({op: 'scene'})).ok, false);
  assert.equal(engine.sourcesAndViews().sources.length, 0);
});

test('a view read can be cancelled with an AbortSignal', {skip}, async () => {
  const engine = loadNativeEngine();
  const source = await engine.openSource(graph(60));
  const view = await source.openView({limit: 20});
  const controller = new AbortController();
  controller.abort();
  const answer = await view.run({op: 'details', nodeId: 'f1'}, {signal: controller.signal});
  assert.equal(answer.cancelled, true);
  assert.equal((await view.run({op: 'details', nodeId: 'f1'})).ok, true);
});

test('a source write can be refused as stale, and a view can open without a layout', {skip}, async () => {
  const engine = loadNativeEngine();
  const source = await engine.openSource(graph(60));
  const patch = id => ({op: 'patch', patch: {nodes: [{id, kind: 'file', label: id, parentId: 'd1'}], edges: []}});
  assert.equal((await source.write({...patch('w1'), expectedSourceRevision: 1})).sourceRevision, 2);
  const stale = await source.write({...patch('w2'), expectedSourceRevision: 1});
  assert.equal(stale.ok, false);
  assert.equal(stale.stale, true);
  const view = await source.openView({limit: 20, layout: 'defer'});
  assert.equal(view.opened.layoutPending, true);
  assert.equal((await view.run({op: 'details', nodeId: 'w1'})).ok, true);
  assert.equal((await view.run({op: 'content'})).ok, false);
});

test('a view descriptor rebuilds the view; a viewKey alone hits or misses; an old revision is stale (#367)', {skip}, async () => {
  const engine = loadNativeEngine();
  const source = await engine.openSource(graph(60), {id: 'code'});
  const view = await source.openView({limit: 20, options: {direction: 'tb'}});
  const edit = await view.run({op: 'toggle', nodeId: 'd0'});
  assert.match(edit.viewKey, /^[0-9a-f]{16}$/);
  const described = await view.descriptor({lens: {name: 'flow'}});
  assert.equal(described.ok, true, described.error);
  assert.equal(described.descriptor.source, 'code');
  assert.deepEqual(described.descriptor.lens, {name: 'flow'});
  assert.notEqual(described.viewKey, edit.viewKey);
  // Rebuilt from the descriptor: the same descriptor, the same key, the same answers.
  const rebuilt = await source.openView({descriptor: JSON.parse(JSON.stringify(described.descriptor)), viewKey: described.viewKey});
  assert.equal(rebuilt.opened.viewKey, described.viewKey);
  assert.deepEqual((await rebuilt.descriptor()).descriptor, described.descriptor);
  for (const step of [{op: 'scene'}, {op: 'details', nodeId: 'f1'}, {op: 'find', query: 'file-1'}]) {
    assert.deepEqual(await rebuilt.run(step), await view.run(step), JSON.stringify(step));
  }
  // A key alone: a hit answers from the held view, a miss says so.
  const hit = await source.openView({viewKey: described.viewKey});
  assert.equal(hit.opened.cached, true);
  const miss = await source.openView({viewKey: '0000000000000000'});
  assert.equal(miss.ok, false);
  assert.equal(miss.unknown, 'view');
  // A write: the old descriptor is stale (with the current revision), the view's new key is for the new revision.
  const write = await source.write({op: 'patch', patch: {nodes: [{id: 'extra', kind: 'file', label: 'Extra', parentId: 'd1'}], edges: []}});
  assert.equal(write.sourceRevision, 2);
  const stale = await source.openView({descriptor: described.descriptor});
  assert.equal(stale.ok, false);
  assert.equal(stale.stale, true);
  assert.equal(stale.sourceRevision, 2);
  const now = await view.descriptor();
  assert.equal(now.descriptor.sourceRevision, 2);
  assert.equal((await source.openView({descriptor: now.descriptor})).opened.sourceRevision, 2);
  await source.close();
});

test('a source answers a query without a view (#366)', {skip}, async () => {
  const engine = loadNativeEngine();
  const source = await engine.openSource(graph(30));
  assert.equal((await source.read({op: 'scene'})).ok, false, 'only a query is a read of the source');
  const q = {op: 'query', query: 'MATCH (n:file) RETURN count(n) AS c'};
  const answer = await source.read(q);
  if (!answer.ok && /nsupported|not built|feature/i.test(answer.error ?? '')) return; // module without the query feature
  assert.equal(answer.ok, true, JSON.stringify(answer));
  assert.equal(answer.sourceRevision, 1);
  assert.deepEqual(answer.rows, [[30]]);
  const [a, b] = await Promise.all([source.read(q), source.read(q)]);
  assert.deepEqual(a, answer);
  assert.deepEqual(b, answer);
  await source.close();
});

test('a source answers neighbourhood, details and find without a view, in parallel (#402)', {skip}, async () => {
  const engine = loadNativeEngine();
  const source = await engine.openSource(graph(30));
  const requests = [{op: 'neighbourhood', nodeId: 'f1', hops: 2}, {op: 'details', nodeId: 'f1'}, {op: 'find', query: 'file-1'}];
  const first = [];
  for (const request of requests) {
    const answer = await source.read(request);
    assert.equal(answer.ok, true, JSON.stringify(answer));
    assert.equal(answer.sourceRevision, 1);
    for (const field of ['shownAs', 'bounds', 'collapsed', 'visible', 'distance', 'route']) assert.equal(JSON.stringify(answer).includes(`"${field}"`), false, `${request.op}: ${field}`);
    first.push(answer);
  }
  const again = await Promise.all(Array.from({length: 6}, (_, i) => source.read(requests[i % 3])));
  again.forEach((answer, i) => assert.deepEqual(answer, first[i % 3]));
  assert.equal((await source.read({op: 'find', query: 'file', maxSteps: 3})).ok, false);
  assert.equal((await source.read({op: 'find', query: 'file', maxSteps: 3, overBudget: 'answer'})).truncated, true);
  await source.write({op: 'patch', patch: {nodes: [{id: 'extra', kind: 'file', label: 'Extra', parentId: 'd1'}], edges: []}});
  const found = await source.read({op: 'find', query: 'extra'});
  assert.equal(found.sourceRevision, 2);
  assert.equal(found.total, 1);
  await source.close();
});

test('a view opened with catchUp: "patch" says what its catch-up did (#366)', {skip}, async () => {
  const engine = loadNativeEngine();
  const source = await engine.openSource(graph(60));
  const patching = await source.openView({limit: 100, catchUp: 'patch'});
  const redrawing = await source.openView({limit: 100});
  assert.equal((await patching.descriptor()).descriptor.catchUp, 'patch');
  assert.equal((await redrawing.descriptor()).descriptor.catchUp, undefined, 'the default stays out of the descriptor');
  assert.notEqual(patching.opened.viewKey, redrawing.opened.viewKey);
  await source.write({op: 'patch', patch: {changeNodes: [{id: 'f3', label: 'renamed'}]}});
  const a = await patching.run({op: 'details', nodeId: 'f3'});
  assert.equal(a.sourceRevision, 2);
  assert.ok(['patch', 'redraw'].includes(a.caughtUp.catchUp), JSON.stringify(a.caughtUp));
  if (a.caughtUp.catchUp === 'redraw') assert.equal(typeof a.caughtUp.reason, 'string');
  const b = await redrawing.run({op: 'details', nodeId: 'f3'});
  assert.equal(b.caughtUp.catchUp, 'redraw');
  assert.equal(b.caughtUp.reason, undefined);
  await source.close();
});

test('layout on demand: layoutOn, ifBehind and the shared staging (#366)', {skip}, async () => {
  const engine = loadNativeEngine();
  const source = await engine.openSource(graph(60));
  const draw = await source.openView({limit: 100, catchUp: 'patch', layoutOn: 'draw'});
  const eager = await source.openView({limit: 100, catchUp: 'patch', layoutOn: 'write'});
  assert.equal((await draw.descriptor()).descriptor.layoutOn, 'draw');
  assert.equal((await eager.descriptor()).descriptor.layoutOn, 'write');
  const before = await draw.run({op: 'scene'});
  const written = await source.write({op: 'patch', patch: {nodes: [{id: 'g1', kind: 'file', label: 'g1', parentId: 'd1'}], edges: [{id: 'ge1', kind: 'calls', source: 'f2', target: 'g1'}]}});
  await source.write({op: 'patch', patch: {changeNodes: [{id: 'f3', label: 'renamed'}]}});
  assert.equal(written.laidOut.length, 1);
  const memory = await draw.run({op: 'memory'});
  assert.equal(memory.behind, true);
  assert.equal(memory.viewRevision, 1);
  assert.equal(memory.sourceRevision, 3);
  const old = await draw.run({op: 'scene', ifBehind: 'answer'});
  assert.equal(old.behind, true);
  assert.equal(old.scene.revision, before.scene.revision);
  const now = await draw.run({op: 'scene'});
  assert.equal(now.caughtUp.to, 3);
  assert.equal(now.caughtUp.patches, 2);
  assert.equal(now.caughtUp.sharedStagings, 2);
  assert.equal(now.behind, undefined);
  const eagerScene = await eager.run({op: 'scene'});
  assert.equal(eagerScene.caughtUp, undefined);
  // An eager view lays out per write, a lazy one once for both: the same nodes, the drawings may differ.
  assert.deepEqual(eagerScene.scene.nodes.map(n => n.id).sort(), now.scene.nodes.map(n => n.id).sort());
  await source.close();
  const unshared = await engine.openSource(graph(60), {sharedStaging: false});
  const view = await unshared.openView({limit: 100, catchUp: 'patch'});
  await unshared.write({op: 'patch', patch: {changeNodes: [{id: 'f3', label: 'renamed'}]}});
  const answer = await view.run({op: 'scene'});
  assert.equal(answer.caughtUp.sharedStagings, 0);
  await unshared.close();
});

// Provisional (#430): lenses as views over one source, a snapshot per lens view.
const lensGroups = mod => Object.fromEntries(Array.from({length: 60}, (_, i) => [`f${i}`, [`g${i % mod}`]]));
const lenses = {by3: {groups: lensGroups(3)}, by5: {groups: lensGroups(5), options: {compressGroups: true}}};
const overviewRequest = (extra = {}) => ({options: {communities: 0}, ...extra});

test('lens views over one source answer what sessions with the lens answer, and snapshots round-trip', {skip}, async () => {
  const engine = loadNativeEngine();
  const g = graph(60);
  const source = await engine.openSource(g, {id: 'g', lenses});
  const a = await source.openView({lens: 'by3'});
  const b = await source.openView({lens: 'by5', overview: overviewRequest()});
  for (const [view, lens] of [[a, 'by3'], [b, 'by5']]) {
    const session = await engine.openSession();
    const want = await session.run({op: 'overview', graph: g, lens, lenses, ...overviewRequest()});
    const got = await view.overview(overviewRequest());
    assert.deepEqual(plain(got), want, lens);
  }
  assert.deepEqual(b.opened.overview, (await b.overview(overviewRequest())).overview);
  // A snapshot names the source and restores byte for byte; another source refuses it.
  const exported = await a.exportLens();
  assert.equal(exported.ok, true);
  assert.equal(exported.snapshot.source.id, 'g');
  assert.equal(exported.snapshot.source.graph, undefined);
  await a.close();
  const restored = await source.openView({snapshot: exported.snapshot});
  assert.deepEqual((await restored.exportLens()).snapshot, exported.snapshot);
  const other = await engine.openSource(g, {id: 'other', lenses});
  await assert.rejects(other.openView({snapshot: exported.snapshot}), /names source/);
  // A write leaves the lens views behind; the next overview catches up.
  await source.write({op: 'patch', patch: {nodes: [{id: 'fresh', kind: 'file', label: 'fresh', parentId: 'd1'}], edges: [{id: 'fe', kind: 'calls', source: 'f2', target: 'fresh'}]}});
  assert.equal((await restored.exportLens()).ok, false);
  const caught = await restored.overview(overviewRequest({start: {carry: true}}));
  assert.equal(caught.ok, true);
  assert.ok(caught.overview.ids.includes('fresh'));
  // The full set opens a source of its own (a host without the shared source).
  await b.overview(overviewRequest({start: {carry: true}}));
  const set = await source.exportLenses({full: true});
  assert.equal(set.ok, true, JSON.stringify(set));
  const browser = await engine.openSource(null, {lensSet: set.snapshot});
  assert.equal(browser.views.length, 2);
  assert.deepEqual((await browser.exportLenses({full: true})).snapshot, set.snapshot);
});

// Provisional (#376): the lens travels in the view descriptor and the snapshot (`lensDef`); the source's registry is not needed.
test('a lens view opened with lensDef carries the lens in its descriptor and snapshot (#376)', {skip}, async () => {
  const engine = loadNativeEngine();
  const g = graph(60);
  const registered = await engine.openSource(g, {id: 'g', lenses});
  const bare = await engine.openSource(g, {id: 'g'});
  const view = await registered.openView({lens: 'by5', lensDef: lenses.by5});
  const described = await view.descriptor();
  assert.deepEqual(described.descriptor.lensDef.groups, lenses.by5.groups);
  const a = await view.overview(overviewRequest());
  // The descriptor opens on a source without the registry and draws the same.
  const again = await bare.openView({descriptor: described.descriptor});
  assert.equal(again.opened.viewKey, described.viewKey);
  assert.deepEqual(plain(await again.overview(overviewRequest())), plain(a));
  // The snapshot does too; a lens named by key alone is refused without the registry.
  const exported = await view.exportLens();
  const restored = await bare.openView({snapshot: exported.snapshot});
  assert.deepEqual((await restored.exportLens()).snapshot, exported.snapshot);
  const plainView = await registered.openView({lens: 'by5'});
  const named = await plainView.descriptor();
  assert.equal(named.descriptor.lensDef, undefined);
  await assert.rejects(bare.openView({descriptor: named.descriptor}), /not registered/);
  await assert.rejects(registered.openView({lens: 'by5', lensDef: {groups: {}, nonsense: 1}}));
  // `lensDef` next to a descriptor is refused, not dropped; `false` is no `lensDef`.
  await assert.rejects(bare.openView({descriptor: described.descriptor, lensDef: lenses.by3}), /lensDef/);
  const viaFalse = await registered.openView({lens: 'by5', lensDef: false});
  assert.equal((await viaFalse.descriptor()).descriptor.lensDef, undefined);
});

// Provisional (#376): find and details of a lens view are in the lens's terms; a query is answered by the source.
test('a lens view answers find and details in the lens terms and a query through the source (#376)', {skip}, async () => {
  const engine = loadNativeEngine();
  const source = await engine.openSource(graph(60), {id: 'g', lenses});
  const view = await source.openView({lens: 'by3'});
  const early = await view.find({query: 'file-4'});
  assert.equal(early.ok, false);
  assert.match(early.error, /overview/);
  await view.overview(overviewRequest());
  const found = await view.find({query: 'file-4.rs'});
  assert.equal(found.ok, true, JSON.stringify(found));
  assert.deepEqual(found.matches.map(m => m.id), ['f4']);
  assert.equal(found.matches[0].parents.length, 2, 'the source container d4, then the lens group in it');
  assert.equal(found.matches[0].shownAs, 'f4');
  const groups = await view.find({query: 'g', nodeKinds: ['group']});
  assert.equal(groups.total, 6, 'f(i) is in container i % 6 and group i % 3: six groups');
  const details = await view.details({nodeId: 'f4'});
  assert.equal(details.ok, true, JSON.stringify(details));
  assert.deepEqual(details.node.parents, found.matches[0].parents);
  const group = await view.details({nodeId: groups.matches[0].id});
  assert.equal(group.node.kind, 'group');
  assert.equal(group.node.children, 10);
  const edge = await view.details({edgeId: 'e4'});
  assert.equal(edge.edge.source, 'f4');
  assert.equal((await view.details({nodeId: 'nope'})).ok, false);
  const q = await view.query({query: 'MATCH (n:file) RETURN count(n) AS c'});
  if (!q.ok && /nsupported|not built|feature|unknown/i.test(q.error ?? '')) return; // engine without the query feature
  assert.equal(q.ok, true, JSON.stringify(q));
  assert.equal(q.answeredBy, 'source');
  assert.equal(q.rows[0][0], 60);
});

// Provisional (#356): a lens view opened with a focus from another view keeps the node's place; focus and depth are the view's state.
test('a lens view opened from another keeps the focus node where it stood; focus and depth stay with the view (#356)', {skip}, async () => {
  const engine = loadNativeEngine();
  const source = await engine.openSource(graph(60), {id: 'g', lenses});
  const from = await source.openView({lens: 'by3'});
  const first = await from.overview(overviewRequest());
  const at = (overview, id) => { const i = overview.ids.indexOf(id); return [overview.x[i], overview.y[i]]; };
  const to = await source.openView({lens: 'by5', carryFrom: from.id, overview: overviewRequest({focus: 'f7'})});
  // The same switch in a session (the next lens with a focus, continued from the last overview): the same answer; the focus is held, or
  // the answer says how far it moved (here the containers of the new lens differ, so the engine reports a displacement).
  const session = await engine.openSession();
  await session.run({op: 'overview', graph: graph(60), lens: 'by3', lenses, ...overviewRequest()});
  const want = await session.run({op: 'overview', lens: 'by5', lenses, ...overviewRequest({focus: 'f7'})});
  assert.deepEqual(to.opened.overview, want.overview);
  const {focusHeld, focusDisplacement} = to.opened.overview;
  assert.ok(focusHeld === true ? at(to.opened.overview, 'f7').every((x, k) => x === at(first.overview, 'f7')[k]) : focusDisplacement > 0);
  assert.equal((await source.openView({lens: 'by5', carryFrom: 9999})).unknown, 'view', 'an unknown view is answered, as for a descriptor');
  await assert.rejects(source.openView({lens: 'by5', carryFrom: from.id, overview: {start: {settle: 2}}}), /give one/);
  const d = (await to.descriptor()).descriptor;
  assert.equal(d.focus, 'f7', 'the focus the view was opened with is its own');
  await to.overview(overviewRequest({focus: 'f9', depth: 0}));
  const kept = (await to.descriptor()).descriptor;
  assert.equal(kept.focus, 'f9');
  assert.equal(kept.depth, 0);
  assert.equal(kept.overview.focus, undefined);
});

// Provisional (#767): the rows and the content describe the source, which a view does not hold: the engine refuses them on a view,
// also while a write to the view and one to the source are in flight. (The loader schedules them as reads of the view.)
test('rows and content are refused on a view, beside writes (#767)', {skip}, async () => {
  const engine = loadNativeEngine();
  const source = await engine.openSource(graph(120));
  const view = await source.openView({limit: 20});
  const reads = [{op: 'exportRows', limit: 30}, {op: 'diffRows', limit: 30}, {op: 'content'}];
  const write = {op: 'patch', scene: false, patch: {nodes: [{id: 'extra', kind: 'file', label: 'extra', parentId: 'd0'}]}};
  const early = reads.flatMap(r => [view.run(r), view.run(r)]);
  const toggled = view.run({op: 'toggle', nodeId: 'd0'});
  const written = source.write(write);
  const late = reads.flatMap(r => [view.run(r), view.run(r)]);
  for (const a of [...await Promise.all(early), ...await Promise.all(late)]) {
    assert.equal(a.ok, false);
    assert.match(a.error, /which a view does not hold$/);
  }
  assert.ok((await toggled).ok);
  assert.ok((await written).ok);
});

