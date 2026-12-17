import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createSession, createOverviewSession, workerRun, workerRefineRun, httpRun} from './session.js';
import {createEngine} from './wasm-client.js';
import {syntheticGraph} from './synthetic-graph.mjs';

// The engine shipped beside this module, or a release build of the workspace.
const shipped = new URL('./arqlet.wasm', import.meta.url);
const built = new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url);
const wasm = existsSync(shipped) ? shipped : built;
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;
// The engine with the operation `query` (the second module of the package; `build.sh` and `pnpm pack` put it there).
const queryWasm = new URL('./arqlet-engine-query.wasm', import.meta.url);
const queryEngine = existsSync(queryWasm) ? await createEngine(readFileSync(queryWasm)) : null;
const graph = JSON.parse(readFileSync(new URL('../../examples/fixtures/small.json', import.meta.url), 'utf8'));

test('a session imports, collapses and expands a container, each time on the newest snapshot', {skip: !engine}, async () => {
  const seen = [];
  const session = createSession(engine, {onChange: s => seen.push(s.layoutVersion)});
  assert.equal((await session.import(graph)).ok, true);
  assert.equal(session.isCollapsed('root'), false);
  const closed = await session.collapse('root');
  assert.equal(closed.ok, true, closed.error);
  assert.equal(session.isCollapsed('root'), true);
  assert.equal((await session.collapse('root')).unchanged, true, 'collapsed already: no engine call');
  const open = await session.expand('root');
  assert.equal(open.ok, true, open.error);
  assert.equal(session.isCollapsed('root'), false);
  assert.deepEqual(seen, [0, 1, 2], 'one change per applied answer');
  const scene = await session.scene();
  assert.ok(scene.nodes.some(n => n.id === 'a'), 'the expanded container shows its children');
  assert.equal(await session.scene(), scene, 'one scene per snapshot');
});

test('changes sent at once run one after the other, each on the snapshot the previous one returned', {skip: !engine}, async () => {
  const session = createSession(engine);
  await session.import(graph);
  const results = await Promise.all([session.toggle('root'), session.toggle('root'), session.toggle('root')]);
  assert.deepEqual(results.map(r => r.ok), [true, true, true], 'none is refused as stale');
  assert.equal(session.isCollapsed('root'), true);
});

test('a change overtaken by a new import is reported stale and not applied', async () => {
  let release;
  const gate = new Promise(r => { release = r; });
  // A fake engine whose toggle answers late.
  const run = async request => {
    if (request.op === 'import') return {ok: true, snapshot: {revision: 0, layoutVersion: 0, collapsedIds: [], marker: request.graph.name}};
    await gate;
    return {ok: true, snapshot: {...request.snapshot, layoutVersion: 1, marker: 'toggled'}};
  };
  const session = createSession(run);
  await session.import({name: 'first', nodes: [], edges: []});
  const toggled = session.toggle('x');
  const second = session.import({name: 'second', nodes: [], edges: []});
  release();
  assert.deepEqual(await toggled, {ok: false, stale: true, error: 'The session was reset.'});
  assert.equal((await second).ok, true);
  assert.equal(session.snapshot.marker, 'second', 'the old toggle did not overwrite the new import');
});

test('every change carries the snapshot and its expected versions', async () => {
  const requests = [];
  const run = request => {
    requests.push(request);
    return {ok: true, snapshot: {revision: 3, layoutVersion: requests.length, collapsedIds: []}};
  };
  const session = createSession(run);
  assert.equal((await session.toggle('x')).error, 'Nothing imported yet.');
  await session.import({nodes: [], edges: []}, {limit: 7, options: {isolatedGrid: true}});
  assert.equal(requests[0].limit, 7);
  assert.deepEqual(requests[0].options, {isolatedGrid: true});
  await session.apply({op: 'direction', nodeId: null, direction: 'tb'});
  const [, direction] = requests;
  assert.equal(direction.op, 'direction');
  assert.equal(direction.expectedRevision, 3);
  assert.equal(direction.expectedLayoutVersion, 1);
  assert.equal(direction.snapshot.layoutVersion, 1);
});

test('workerRun matches answers to requests by id and passes publications on', async () => {
  const listeners = [];
  const posted = [];
  const worker = {
    addEventListener: (type, f) => listeners.push(f),
    postMessage: message => posted.push(message),
  };
  const publications = [];
  const run = workerRun(worker, {onPublication: (id, m) => publications.push([id, m.publication])});
  const a = run({op: 'scene'});
  const b = run({op: 'import'});
  const emit = data => listeners.forEach(f => f({data}));
  emit({requestId: posted[1].requestId, ok: true, which: 'b'});
  emit({requestId: posted[0].requestId, publication: 1, emittedAt: 0, bytes: 3});
  emit({requestId: posted[0].requestId, ok: true, which: 'a'});
  assert.deepEqual(await a, {ok: true, which: 'a'});
  assert.deepEqual(await b, {ok: true, which: 'b'});
  assert.deepEqual(publications, [[posted[0].requestId, 1]]);
});

test('a session traces a path and reveals it', {skip: !engine}, async () => {
  const session = createSession(engine);
  await session.import(graph);
  await session.collapse('root');
  const path = await session.trace('a', 'b');
  assert.equal(path.ok, true, path.error);
  assert.equal(path.found, true);
  assert.deepEqual(path.visible.nodes, ['root'], 'both ends are inside the collapsed root');
  const shown = await session.reveal(path.nodes);
  assert.equal(shown.ok, true, shown.error);
  assert.equal(session.isCollapsed('root'), false);
  const again = await session.trace('a', 'b');
  assert.ok(again.visible.nodes.includes('a') && again.visible.nodes.includes('b'));
});

test('a session traces a set of nodes in one call (#844)', {skip: !engine}, async () => {
  const session = createSession(engine);
  await session.import(graph);
  const pair = await session.trace('a', 'b', {mode: 'all'});
  const set = await session.traceSet(['a', 'b']);
  assert.equal(set.ok, true, set.error);
  assert.deepEqual([...set.nodes].sort(), [...pair.nodes].sort());
  assert.deepEqual([...set.edges].sort(), [...pair.edges].sort());
  const refused = await session.traceSet(['a']);
  assert.equal(refused.ok, false);
  assert.match(refused.error, /at least two/);
});

test('a session hides by id and kind and keeps the place of the rest', {skip: !engine}, async () => {
  for (const resident of [false, true]) {
    const session = createSession(engine, {resident});
    await session.import(graph);
    const before = await session.scene();
    const box = scene => Object.fromEntries(scene.nodes.map(n => [n.id, n.bounds]));
    const hidden = await session.filter({nodes: ['b']});
    assert.equal(hidden.ok, true, hidden.error);
    const after = await session.scene();
    assert.ok(!after.nodes.some(n => n.id === 'b'), 'b is hidden');
    for (const [id, bounds] of Object.entries(box(after))) assert.deepEqual(bounds, box(before)[id], `${id} keeps its place`);
    assert.equal((await session.filter({})).ok, true);
    assert.deepEqual(box(await session.scene()), box(before), 'an empty filter shows everything again');
  }
});

test('a resident session gives the same scenes and snapshot as one that sends the snapshot', {skip: !engine}, async () => {
  const sent = createSession(engine, {resident: false});
  const kept = createSession(engine);
  assert.equal(kept.resident, true, 'resident by default where the engine can');
  assert.equal(sent.resident, false);
  for (const session of [sent, kept]) {
    assert.equal((await session.import(graph)).ok, true);
  }
  assert.deepEqual(await kept.scene(), await sent.scene(), 'after the import');
  for (const step of [s => s.collapse('root'), s => s.expand('root'), s => s.apply({op: 'direction', nodeId: null, direction: 'tb'})]) {
    const a = await step(sent), b = await step(kept);
    assert.equal(a.ok, true, a.error);
    assert.equal(b.ok, true, b.error);
    assert.deepEqual(await kept.scene(), await sent.scene());
    assert.equal(kept.snapshot.layoutVersion, sent.snapshot.layoutVersion);
    assert.deepEqual(kept.snapshot.collapsedIds, sent.snapshot.collapsedIds);
  }
  assert.equal(kept.snapshot.graph, undefined, 'the state only: the snapshot stays in the engine');
  assert.deepEqual(await kept.exportSnapshot(), sent.snapshot);
  const [ta, tb] = [await sent.trace('a', 'b'), await kept.trace('a', 'b')];
  assert.deepEqual(tb, ta);
  await kept.close();
});

test('a resident session refuses a stale change and keeps its view', {skip: !engine}, async () => {
  const session = engine.openSession();
  const imported = session.run({op: 'import', graph, limit: 100, scene: false});
  assert.equal(imported.ok, true);
  assert.equal(imported.scene, undefined, 'scene: false leaves it out');
  const stale = session.run({op: 'toggle', nodeId: 'root', expectedLayoutVersion: 5});
  assert.deepEqual(stale, {ok: false, error: 'Stale view request'});
  const fine = session.run({op: 'toggle', nodeId: 'root'});
  assert.equal(fine.ok, true);
  assert.deepEqual(fine.collapsedIds, ['root']);
  session.close();
  assert.deepEqual(session.run({op: 'export'}), {ok: false, error: 'Unknown session'});
});

test('workerRun opens a session in the worker and sends its requests with the handle', async () => {
  const listeners = [];
  const posted = [];
  const worker = {addEventListener: (type, f) => listeners.push(f), postMessage: m => { posted.push(m); queueMicrotask(() => answer(m)); }};
  const answer = m => {
    const reply = m.session === 'open' ? {ok: true, session: 7} : m.close ? {ok: true} : {ok: true, echo: m.request, session: m.session};
    listeners.forEach(f => f({data: {requestId: m.requestId, ...reply}}));
  };
  const run = workerRun(worker);
  const session = await run.openSession();
  assert.deepEqual(await session.run({op: 'scene'}), {ok: true, echo: {op: 'scene'}, session: 7});
  await session.close();
  assert.deepEqual(posted.map(m => [m.session, m.request?.op ?? null, m.close ?? false]), [['open', null, false], [7, 'scene', false], [7, null, true]]);
});

test('two sessions over one workerRun get their own answers, in request order (#881)', async () => {
  const listeners = [];
  const posted = [];
  // A worker that runs messages one after the other, in the order they arrive (as worker.js does), and numbers each session's requests.
  const counts = new Map();
  let nextHandle = 0;
  const worker = {addEventListener: (type, f) => listeners.push(f), postMessage: m => {
    posted.push(m);
    queueMicrotask(() => {
      let reply;
      if (m.session === 'open') reply = {ok: true, session: ++nextHandle};
      else if (m.close) reply = {ok: true};
      else { counts.set(m.session, (counts.get(m.session) ?? 0) + 1); reply = {ok: true, session: m.session, op: m.request.op, nth: counts.get(m.session)}; }
      listeners.forEach(f => f({data: {requestId: m.requestId, ...reply}}));
    });
  }};
  const run = workerRun(worker);
  const [a, b] = await Promise.all([run.openSession(), run.openSession()]);
  const answers = await Promise.all([a.run({op: 'x'}), b.run({op: 'y'}), a.run({op: 'z'}), b.run({op: 'w'})]);
  assert.deepEqual(answers.map(r => [r.session, r.op, r.nth]), [[1, 'x', 1], [2, 'y', 1], [1, 'z', 2], [2, 'w', 2]]);
  assert.deepEqual(posted.filter(m => m.request).map(m => m.requestId), [3, 4, 5, 6], 'request ids increase in the order of the calls');
  await Promise.all([a.close(), b.close()]);
});

test('a second workerRun on one worker is refused, and the first keeps working (#881)', async () => {
  const listeners = [];
  const worker = {addEventListener: (type, f) => listeners.push(f), postMessage: m => queueMicrotask(() => listeners.forEach(f => f({data: {requestId: m.requestId, ok: true}})))};
  const run = workerRun(worker);
  assert.throws(() => workerRun(worker), /already has a workerRun/);
  assert.throws(() => workerRefineRun(worker), /already has a workerRun/);
  assert.equal(listeners.length, 1, 'the refused calls added no listener');
  assert.deepEqual(await run({op: 'scene'}), {ok: true});
  const other = {addEventListener() {}, postMessage() {}};
  assert.doesNotThrow(() => workerRun(other), 'another worker is not affected');
});

test('without sessions in the engine, a session sends the snapshot; resident: true then refuses', () => {
  const run = request => ({ok: true, snapshot: {revision: 0, layoutVersion: 0, collapsedIds: []}, request});
  assert.equal(createSession(run).resident, false);
  assert.throws(() => createSession(run, {resident: true}), /no resident sessions/);
});

test('httpRun sends operations and session messages to the backend', async () => {
  const sent = [];
  const fetchImpl = async (url, init) => {
    const body = JSON.parse(init.body);
    sent.push([url, body]);
    const answer = url.endsWith('/op') ? {ok: true, echo: body.op}
      : body.session === 'open' ? {ok: true, session: 'k1'} : body.close ? {ok: true} : {ok: true, ran: body.request.op, in: body.session};
    return {status: 200, json: async () => answer};
  };
  const run = httpRun('/api', {fetchImpl});
  assert.deepEqual(await run({op: 'optionDefaults'}), {ok: true, echo: 'optionDefaults'});
  const session = await run.openSession();
  assert.deepEqual(await session.run({op: 'toggle', nodeId: 'a'}), {ok: true, ran: 'toggle', in: 'k1'});
  await session.close();
  assert.deepEqual(sent.map(([u, b]) => [u, b.session ?? null, b.close ?? false]),
    [['/api/op', null, false], ['/api/session', 'open', false], ['/api/session', 'k1', false], ['/api/session', 'k1', true]]);
  assert.equal(createSession(run).resident, true, 'a backend with sessions is resident by default');
});

test('an engine can be created from a module compiled by the host', {skip: !engine}, async () => {
  const module = await WebAssembly.compile(readFileSync(wasm));
  const run = await createEngine(module);
  assert.equal(run({op: 'optionDefaults'}).ok, true);
});


test('an overview session keeps the graph in the engine and answers as one that sends it', {skip: !engine}, async () => {
  const kept = createOverviewSession(engine);
  const sent = createOverviewSession(engine, {resident: false});
  assert.equal(kept.resident, true);
  assert.equal((await kept.layOut()).ok, false, 'nothing to lay out before open');
  const options = {communities: 0};
  const first = [await kept.open(graph, {options}), await sent.open(graph, {options})];
  assert.equal(first[0].ok, true, first[0].error);
  assert.deepEqual(first[0], first[1]);
  const id = first[0].overview.ids.find(i => i === 'root') ?? first[0].overview.ids[0];
  const r = first[0].overview.r[first[0].overview.ids.indexOf(id)];
  const request = {options, radii: {[id]: r * 2}, start: {settle: true}};
  const grown = [await kept.layOut(request), await sent.layOut(request)];
  assert.equal(grown[0].ok, true, grown[0].error);
  assert.deepEqual(grown[0], grown[1], 'a continuation from the last positions, the same either way');
  assert.equal(kept.overview, grown[0].overview);
  const other = {options: {communities: 3}, start: {}};
  const refused = [await kept.layOut(other), await sent.layOut(other)];
  assert.equal(refused[0].ok, false);
  assert.equal(refused[0].error, refused[1].error, 'other clusters cannot continue');
  // A new open overtakes a layout still under way.
  const overtaken = kept.layOut({options});
  const reopened = kept.open(graph, {options});
  assert.equal((await overtaken).stale, true);
  assert.equal((await reopened).ok, true);
  await kept.close();
});

test('an overview session switches between lenses without a new graph (ADR 0034)', {skip: !engine}, async () => {
  const ids = graph.nodes.map(n => n.id);
  const lenses = {
    parity: {groups: Object.fromEntries(ids.map((id, i) => [id, [`p${i % 2}`]]))},
    thirds: {groups: Object.fromEntries(ids.map((id, i) => [id, [{id: `t:${i % 3}`, label: `third ${i % 3}`}]]))},
  };
  const options = {communities: 0};
  const fresh = async name => {
    const s = createOverviewSession(engine, {resident: false});
    const a = await s.open(graph, {options: {...options, groups: lenses[name].groups}});
    await s.close();
    return a;
  };
  for (const resident of [true, false]) {
    const s = createOverviewSession(engine, {resident});
    assert.deepEqual(await s.open(graph, {options, lenses, lens: 'parity'}), await fresh('parity'));
    assert.deepEqual(await s.layOut({options, lens: 'thirds'}), await fresh('thirds'));
    assert.deepEqual(await s.layOut({options, lens: 'parity'}), await fresh('parity'));
    const carried = await s.layOut({options, lens: 'thirds', start: {carry: true}});
    assert.equal(carried.ok, true, carried.error);
    const refused = await s.layOut({options, lens: 'nope'});
    assert.equal(refused.ok, false);
    await s.close();
  }
});

test('a node in two groups has a primary box and a reference, and a switch A, B, A is stable (ADR 0034, #376)', {skip: !engine}, async () => {
  const ids = graph.nodes.map(n => n.id);
  const shared = Object.fromEntries(ids.map((id, i) => [id, i === 0 ? [['g0'], ['g1']] : [`g${i % 2}`]]));
  const lenses = {shared: {groups: shared}, parity: {groups: Object.fromEntries(ids.map((id, i) => [id, [`p${i % 2}`]]))}};
  const options = {communities: 0};
  for (const resident of [true, false]) {
    const s = createOverviewSession(engine, {resident});
    const a = await s.open(graph, {options, lenses, lens: 'shared', shownBy: true});
    assert.equal(a.ok, true, a.error);
    const o = a.overview;
    const primary = o.ids.indexOf(ids[0]);
    const ref = o.ids.findIndex(id => id.startsWith('ref:') && id.endsWith(`:${ids[0]}`));
    assert.ok(primary >= 0 && ref >= 0);
    assert.equal(o.ids.filter(id => id === ids[0]).length, 1);
    assert.deepEqual(o.references, {reference: [ref], of: [primary]});
    assert.equal(o.shownBy[primary], primary);
    assert.equal((await s.layOut({options, lens: 'parity'})).overview.references, undefined);
    assert.deepEqual(await s.layOut({options, lens: 'shared', shownBy: true}), a);
    await s.close();
  }
});

test('lenses survive a release of the engine session\'s overview (resent with the lens)', {skip: !engine}, async () => {
  const ids = graph.nodes.map(n => n.id);
  const lenses = {a: {groups: Object.fromEntries(ids.map((id, i) => [id, [`a${i % 2}`]]))}, b: {groups: Object.fromEntries(ids.map((id, i) => [id, [`b${i % 3}`]]))}};
  const options = {communities: 0};
  let kept;
  const run = Object.assign((...args) => engine(...args), {openSession: () => (kept = engine.openSession())});
  const s = createOverviewSession(run);
  assert.equal((await s.open(graph, {options, lenses, lens: 'a'})).ok, true);
  const released = await kept.run({op: 'release', parts: ['overview']});
  assert.equal(released.ok, true, released.error);
  const again = await s.open(graph, {options, lens: 'b'});
  assert.equal(again.ok, true, again.error);
  const plain = createOverviewSession(engine, {resident: false});
  assert.deepEqual(again, await plain.open(graph, {options: {...options, groups: lenses.b.groups}}));
  await s.close();
});

test('a continuation without a graph is refused when only the detection options changed (#265)', {skip: !engine}, async () => {
  for (const changed of [{communityResolution: 2}, {communityAlgorithm: 'leiden'}]) {
    const s = createOverviewSession(engine, {resident: false});
    assert.equal((await s.open(graph, {options: {communities: 0}})).ok, true);
    const same = await s.layOut({options: {communities: 0, communityAlgorithm: 'louvain', communityResolution: 1}, start: {}});
    assert.equal(same.ok, true, 'the defaults written out are the same clusters');
    const other = await s.layOut({options: {communities: 0, ...changed}, start: {}});
    assert.equal(other.ok, false, JSON.stringify(changed));
    assert.match(other.error, /clusters changed/);
    await s.close();
  }
});

test('a focus keeps its node in place across a lens switch', {skip: !engine}, async () => {
  const ids = graph.nodes.map(n => n.id);
  const lenses = {a: {groups: Object.fromEntries(ids.map((id, i) => [id, [`a${i % 2}`]]))}, b: {groups: Object.fromEntries(ids.map((id, i) => [id, [`b${i % 3}`]]))}};
  const options = {communities: 0};
  for (const resident of [true, false]) {
    const s = createOverviewSession(engine, {resident});
    const first = await s.open(graph, {options, lenses, lens: 'a'});
    const focus = ids[1];
    const at = o => [o.x[o.ids.indexOf(focus)], o.y[o.ids.indexOf(focus)]];
    const switched = await s.layOut({options, lens: 'b', focus});
    assert.equal(switched.ok, true, switched.error);
    assert.deepEqual(at(switched.overview), at(first.overview));
    assert.equal(switched.overview.focusHeld, true);
    const missing = await s.layOut({options, lens: 'a', focus: 'nope'});
    assert.equal(missing.ok, false);
    await s.close();
  }
});

test('a lens depth cuts the paths, in both kinds of session', {skip: !engine}, async () => {
  const ids = graph.nodes.map(n => n.id);
  const deep = Object.fromEntries(ids.map((id, i) => [id, [`a${i % 2}`, `b${i % 3}`]]));
  const cut = Object.fromEntries(ids.map((id, i) => [id, [`a${i % 2}`]]));
  const options = {communities: 0};
  const plain = createOverviewSession(engine, {resident: false});
  const expected = await plain.open(graph, {options: {...options, groups: cut}});
  for (const resident of [true, false]) {
    const s = createOverviewSession(engine, {resident});
    assert.deepEqual(await s.open(graph, {options, lenses: {deep: {groups: deep, depth: 1}}, lens: 'deep'}), expected);
    // The same lens again continues on its clusters (the cut is part of the client's cluster key).
    const again = await s.layOut({options, lens: 'deep', start: {}});
    assert.equal(again.ok, true, again.error);
    const nulled = createOverviewSession(engine, {resident});
    assert.deepEqual(await nulled.open(graph, {options, lenses: {n: {groups: cut, depth: null}}, lens: 'n'}), expected);
    await nulled.close();
    await s.close();
  }
});

test('a trace follows only the edge kinds asked for', {skip: !engine}, async () => {
  const kinds = {nodes: ['a', 'b', 'c'].map(id => ({id, kind: 'file', label: id})), edges: [
    {id: 'ab', kind: 'calls', source: 'a', target: 'b'}, {id: 'bc', kind: 'imports', source: 'b', target: 'c'}]};
  for (const resident of [true, false]) {
    const session = createSession(engine, {resident});
    await session.import(kinds);
    assert.deepEqual((await session.trace('a', 'c')).edges, ['ab', 'bc']);
    assert.equal((await session.trace('a', 'c', {edgeKinds: ['calls']})).found, false);
    assert.deepEqual((await session.trace('a', 'b', {edgeKinds: ['calls']})).edges, ['ab']);
    await session.close();
  }
});

test('a neighbourhood is read in both kinds of session alike', {skip: !engine}, async () => {
  const g = {nodes: ['a', 'b', 'c', 'd'].map(id => ({id, kind: 'file', label: id})), edges: [
    {id: 'ab', kind: 'calls', source: 'a', target: 'b'}, {id: 'bc', kind: 'imports', source: 'b', target: 'c'},
    {id: 'db', kind: 'calls', source: 'd', target: 'b'}]};
  const answers = [];
  for (const resident of [true, false]) {
    const session = createSession(engine, {resident});
    await session.import(g);
    const n = await session.neighbourhood('b', {direction: 'out', hops: 2});
    assert.deepEqual(n.nodes, ['b', 'c']);
    assert.deepEqual((await session.neighbourhood(['a', 'd'], {hops: 1, edgeKinds: ['calls']})).nodes, ['a', 'b', 'd']);
    assert.equal((await session.neighbourhood('b', {direction: 'sideways'})).ok, false);
    answers.push(n);
    await session.close();
  }
  assert.deepEqual(answers[0], answers[1]);
});

test('an overview session that keeps the graph gets only the positions back and still answers whole overviews', {skip: !engine}, async () => {
  const sent = [];
  const counting = Object.assign(request => engine(request), {
    openSession: () => {
      const inner = engine.openSession();
      return {run: request => { const answer = inner.run(request); sent.push({asked: !!request.positionsOnly, whole: !!answer.overview?.ids}); return answer; }, close: () => inner.close()};
    },
  });
  const kept = createOverviewSession(counting);
  const plain = createOverviewSession(engine, {resident: false});
  const options = {communities: 0};
  await kept.open(graph, {options}); await plain.open(graph, {options});
  const id = kept.overview.ids[0];
  const request = {options, radii: {[id]: kept.overview.r[0] * 2}, start: {}};
  const a = await kept.layOut(request), b = await plain.layOut(request);
  assert.deepEqual(a, b, 'the same whole overview either way');
  assert.deepEqual(sent.at(-1), {asked: true, whole: false}, 'only the positions crossed');
});

test('an overview session passes edge data and places by id on, the same in both kinds', {skip: !engine}, async () => {
  const kept = createOverviewSession(engine);
  const sent = createOverviewSession(engine, {resident: false});
  const both = async step => {
    const [a, b] = [await step(kept), await step(sent)];
    assert.equal(a.ok, true, a.error);
    assert.deepEqual(a, b);
    return a.overview;
  };
  const options = {communities: 0};
  const first = await both(s => s.open(graph, {options}));
  assert.equal(first.edgeKind, undefined);
  const places = Object.fromEntries(first.ids.map((id, i) => [id, {x: first.x[i], y: first.y[i], r: first.r[i]}]));
  // Asked for later, the edges' data come with a whole answer; then positions alone keep them.
  const withData = await both(s => s.layOut({options, edgeData: true, start: {}}));
  assert.equal(withData.edgeKind.length, withData.edges.length / 2);
  const continued = await both(s => s.layOut({options, edgeData: true, start: {nodes: places}}));
  assert.deepEqual(continued.edgeKind, withData.edgeKind);
  assert.deepEqual(continued.continuation, {continued: graph.nodes.length, anew: 0, ignored: []});
  // What became of places belongs to the request that gave them; edge data to the requests that ask.
  const plain = await both(s => s.layOut({options, edgeData: true, start: {}}));
  assert.equal(plain.continuation, undefined);
  const without = await both(s => s.layOut({options, start: {}}));
  assert.equal(without.edgeKind, undefined);
  // A changed graph continues from places by id, in a session of either kind.
  const gone = graph.nodes.at(-1).id;
  const changed = {...graph, nodes: graph.nodes.slice(0, -1),
    edges: graph.edges.filter(e => e.source !== gone && e.target !== gone)};
  const next = await both(s => s.open(changed, {options, start: {nodes: places}}));
  assert.deepEqual(next.continuation.ignored, [gone]);
  await kept.close();
});

test('an overview session passes a work budget on and reports the work only to the request that asked', {skip: !engine}, async () => {
  const kept = createOverviewSession(engine);
  const sent = createOverviewSession(engine, {resident: false});
  const both = async step => {
    const [a, b] = [await step(kept), await step(sent)];
    assert.equal(a.ok, true, a.error);
    assert.deepEqual(a, b);
    return a.overview;
  };
  const options = {communities: 0};
  const first = await both(s => s.open(graph, {options}));
  assert.equal(first.work, undefined);
  const counted = await both(s => s.layOut({options, start: {}, workBudget: Number.MAX_SAFE_INTEGER}));
  assert.equal(counted.work.limited, false);
  assert.ok(counted.work.used > 0);
  // No work at all: valid discs, the containers packed; refusing instead leaves the session as it was.
  const packed = await both(s => s.layOut({options, workBudget: 0}));
  assert.equal(packed.work.limited, true);
  assert.equal(packed.stats.overlaps, 0);
  const refused = await kept.layOut({options, workBudget: 0, overBudget: 'refuse'});
  assert.equal(refused.ok, false);
  assert.match(refused.error, /^Overview work budget exhausted: /);
  // A later request without a budget has no report, also when only the positions came back.
  const plain = await both(s => s.layOut({options, start: {}}));
  assert.equal(plain.work, undefined);
  await kept.close();
});

test('an overview session fills packed containers one by one and reports the fill only to the request that asked', {skip: !engine}, async () => {
  const kept = createOverviewSession(engine);
  const sent = createOverviewSession(engine, {resident: false});
  const both = async step => {
    const [a, b] = [await step(kept), await step(sent)];
    assert.equal(a.ok, true, a.error);
    assert.deepEqual(a, b);
    return a.overview;
  };
  const options = {communities: 0};
  let o = await both(s => s.open(graph, {options, workBudget: 0}));
  const packed = o.work.packed.filter(c => c >= 0);
  assert.ok(packed.length > 0, JSON.stringify(o.work));
  for (const c of packed) {
    const next = await both(s => s.layOut({options, start: {fill: [o.ids[c]]}}));
    assert.deepEqual(next.fill.filled, [c]);
    assert.equal(next.stats.overlaps, 0);
    // Nothing outside the filled container moved.
    const inside = i => { for (let p = o.parent[i]; p >= 0; p = o.parent[p]) if (p === c) return true; return false; };
    for (let i = 0; i < o.ids.length; i++) {
      if (!inside(i)) assert.deepEqual([next.x[i], next.y[i], next.r[i]], [o.x[i], o.y[i], o.r[i]], o.ids[i]);
    }
    o = next;
  }
  const plain = await both(s => s.layOut({options, start: {}}));
  assert.equal(plain.fill, undefined);
  await kept.close();
});

test('an overview session switches partitions with carry, as a request with the places by id does', {skip: !engine}, async () => {
  const ids = Array.from({length: 160}, (_, i) => `r${Math.floor(i / 40)}n${i % 40}`);
  const rings = {nodes: ids.map(id => ({id, kind: 'fn', label: id})), edges: ids.flatMap((id, i) => [1, 2, 3].map(d => (
    {id: `${id}-${d}`, kind: 'call', source: id, target: ids[i - i % 40 + (i + d) % 40]})))};
  const by = path => Object.fromEntries(ids.map((id, i) => [id, path(Math.floor(i / 40), i % 40)]));
  const a = {communities: 0, groups: by(r => [`p${r % 2}`, `ring${r}`])};
  const c = {communities: 0, groups: by((_, i) => ['all', `mod${i % 4}`])};
  const kept = createOverviewSession(engine);
  const sent = createOverviewSession(engine, {resident: false});
  const both = async step => {
    const [x, y] = [await step(kept), await step(sent)];
    assert.equal(x.ok, true, x.error);
    assert.deepEqual(x, y);
    return x.overview;
  };
  const first = await both(s => s.open(rings, {options: a}));
  const switched = await both(s => s.layOut({options: c, start: {carry: true}}));
  const places = Object.fromEntries(first.ids.map((id, i) => [id,
    {x: first.x[i], y: first.y[i], r: first.r[i], ...(first.parent[i] >= 0 ? {parent: first.ids[first.parent[i]]} : {})}]));
  const direct = engine({op: 'overview', graph: rings, options: c, start: {nodes: places, carry: true}});
  assert.deepEqual(switched, direct.overview);
  assert.equal(switched.continuation.carried, 165);
  assert.equal(switched.movement.nodes, 160);
  assert.equal(switched.stats.overlaps, 0);
  // A later layout without carry has no movement report.
  const plain = await both(s => s.layOut({options: c, start: {}}));
  assert.equal(plain.movement, undefined);
  await kept.close();
});

test('an overview continued by id keeps its clusters over later layouts, in both kinds of session', {skip: !engine}, async () => {
  // Four dense rings without containers: communities. With the first ring last, clustering anew names them otherwise.
  const ids = Array.from({length: 160}, (_, i) => `r${Math.floor(i / 40)}n${i % 40}`);
  const rings = {nodes: ids.map(id => ({id, kind: 'fn', label: id})), edges: ids.flatMap((id, i) => [1, 2, 3].map(d => (
    {id: `${id}-${d}`, kind: 'call', source: id, target: ids[i - i % 40 + (i + d) % 40]})))};
  const turned = {...rings, nodes: [...rings.nodes.slice(40), ...rings.nodes.slice(0, 40)]};
  const kept = createOverviewSession(engine);
  const sent = createOverviewSession(engine, {resident: false});
  const both = async step => {
    const [a, b] = [await step(kept), await step(sent)];
    assert.equal(a.ok, true, a.error);
    assert.deepEqual(a, b);
    return a.overview;
  };
  const options = {communities: 60};
  const first = await both(s => s.open(rings, {options}));
  const places = Object.fromEntries(first.ids.map((id, i) => [id, {x: first.x[i], y: first.y[i], r: first.r[i]}]));
  const continued = await both(s => s.open(turned, {options, start: {nodes: places}}));
  const later = await both(s => s.layOut({options, start: {}}));
  assert.deepEqual(later.ids, continued.ids);
  assert.deepEqual(later.parent, continued.parent);
  const again = await both(s => s.layOut({options, start: {settle: true}}));
  assert.deepEqual(again.parent, continued.parent);
  // A cluster set smaller than its content keeps its members, in both kinds: the parents go with the places.
  const community = again.ids[again.parent[0]];
  const radii = {[community]: again.r[again.parent[0]] / 3};
  await both(s => s.layOut({options, radii, start: {}}));
  const clipped = await both(s => s.layOut({options, radii, start: {}}));
  assert.deepEqual(clipped.parent, continued.parent);
  const anew = await both(s => s.layOut({options}));
  assert.notDeepEqual(anew.parent, continued.parent);
  await kept.close();
});

test('a compacting filter lays the view out again without the hidden, in both kinds of session', {skip: !engine}, async () => {
  const g = {nodes: [{id: 'p', kind: 'package', label: 'p'}, {id: 'q', kind: 'package', label: 'q'},
    ...['a', 'b'].map(id => ({id, kind: 'file', label: id, parentId: 'p'})),
    ...['c', 'd'].map(id => ({id, kind: 'file', label: id, parentId: 'q'}))],
  edges: [{id: 'ab', kind: 'calls', source: 'a', target: 'b'}, {id: 'cd', kind: 'calls', source: 'c', target: 'd'}]};
  const scenes = [];
  for (const resident of [true, false]) {
    const session = createSession(engine, {resident});
    await session.import(g);
    const full = await session.scene();
    assert.equal((await session.filter({nodes: ['q'], compact: true})).ok, true);
    const compact = await session.scene();
    assert.ok(!compact.nodes.some(n => n.id === 'q' || n.id === 'c'));
    assert.ok(compact.bounds.width * compact.bounds.height < full.bounds.width * full.bounds.height);
    await session.filter({});
    assert.ok((await session.scene()).nodes.some(n => n.id === 'd'), 'everything back');
    scenes.push(compact);
    await session.close();
  }
  assert.deepEqual(scenes[0], scenes[1]);
});

test('an overview session traces on its graph, resident or sending it', {skip: !engine}, async () => {
  const g = {nodes: [{id: 'p', kind: 'package', label: 'p'}, ...['a', 'b', 'c'].map(id => ({id, kind: 'file', label: id, parentId: 'p'}))],
    edges: [{id: 'ab', kind: 'calls', source: 'a', target: 'b'}, {id: 'bc', kind: 'imports', source: 'b', target: 'c'}]};
  const answers = [];
  for (const resident of [true, false]) {
    const o = createOverviewSession(engine, {resident});
    assert.equal((await o.trace('a', 'c')).ok, false, 'nothing opened yet');
    await o.open(g);
    const t = await o.trace('a', 'c');
    assert.equal(t.ok, true, t.error);
    assert.deepEqual(t.edges, ['ab', 'bc']);
    assert.equal((await o.trace('a', 'c', {edgeKinds: ['calls']})).found, false);
    const n = await o.neighbourhood('b', {hops: 1, direction: 'out'});
    assert.deepEqual(n.nodes, ['b', 'c']);
    answers.push([t, n]);
    await o.close();
  }
  assert.deepEqual(answers[0], answers[1]);
});

test('a session patches the graph without a new import and keeps its view', {skip: !engine}, async () => {
  const g = {nodes: [{id: 'p', kind: 'package', label: 'p'}, {id: 'q', kind: 'package', label: 'q'},
    ...['a', 'b'].map(id => ({id, kind: 'file', label: id, parentId: 'p'})), {id: 'c', kind: 'file', label: 'c', parentId: 'q'}],
  edges: [{id: 'pq', kind: 'calls', source: 'p', target: 'q', weight: 2}]};
  const states = [];
  for (const resident of [true, false]) {
    const session = createSession(engine, {resident});
    await session.import(g, {options: {levelOfDetail: {depth: 0}}});
    await session.expand('p');
    const r = await session.patch({edges: [{id: 'ac', kind: 'calls', source: 'a', target: 'c'}], removeEdges: ['pq']});
    assert.equal(r.ok, true, r.error);
    assert.equal(session.isCollapsed('q'), true, 'q stays collapsed');
    assert.ok((await session.scene()).routes.some(x => x.id === 'ac'));
    assert.equal((await session.patch({removeEdges: ['nowhere']})).ok, false);
    states.push(session.snapshot.collapsedIds);
    await session.close();
  }
  assert.deepEqual(states[0], states[1]);
});

for (const resident of [false, true]) {
  test(`a drag moves a node step by step, drops it pinned, and pin/unpin work (resident ${resident})`, {skip: !engine || (resident && !engine.openSession)}, async () => {
    const changes = [];
    const session = createSession(engine, {resident, onChange: s => changes.push(s.layoutVersion)});
    assert.equal((await session.import(graph)).ok, true);
    const boundsOf = async id => (await session.scene()).nodes.find(n => n.id === id).bounds;
    const parent = await boundsOf('root');
    const start = await boundsOf('a');
    const rel = {x: start.x - parent.x, y: start.y - parent.y};
    const handle = session.drag('a', rel);
    assert.equal((await handle.begun).ok, true, (await handle.begun).error);
    // Three positions at once: the ones overtaken before they were sent are dropped, the newest is applied.
    const moves = [1, 2, 3].map(k => handle.move({x: rel.x + 40 * k, y: rel.y + 10 * k}));
    for (const m of await Promise.all(moves)) assert.equal(m.ok, true, m.error);
    assert.ok(handle.stats.coalesced >= 1, JSON.stringify(handle.stats));
    const dropped = await handle.drop();
    assert.equal(dropped.ok, true, dropped.error);
    assert.equal(handle.active, false);
    const exported = await session.exportSnapshot();
    assert.deepEqual(exported.options.pins.a, {x: rel.x + 120, y: rel.y + 30}, 'pinned where it was dropped');
    // The drawing follows the pin within the parent's frame.
    const now = await boundsOf('a'), p2 = await boundsOf('root');
    assert.deepEqual({x: now.x - p2.x, y: now.y - p2.y}, {x: rel.x + 120, y: rel.y + 30});
    // Unpin, then pin where it is.
    assert.equal((await session.unpin('a')).ok, true);
    assert.equal((await session.exportSnapshot()).options.pins?.a, undefined);
    assert.equal((await session.pin('a')).ok, true);
    assert.ok((await session.exportSnapshot()).options.pins.a);
    // After a drop the handle takes nothing more; a cancelled drag puts the node back.
    assert.equal((await handle.move({x: 0, y: 0})).ok, false);
    const before = await boundsOf('b');
    const pb = await boundsOf('root');
    const other = session.drag('b', {x: before.x - pb.x + 60, y: before.y - pb.y});
    await other.begun;
    assert.equal((await other.cancel()).ok, true);
    const after = await boundsOf('b'), pa = await boundsOf('root');
    assert.deepEqual({x: after.x - pa.x, y: after.y - pa.y}, {x: before.x - pb.x, y: before.y - pb.y});
    assert.ok(changes.length >= 6);
    await session.close();
  });
}

test('query: rows over the source graph and the content, in a resident and a plain session', {skip: !queryEngine}, async () => {
  const resident = createSession(queryEngine, {resident: true});
  await resident.import(graph);
  const first = await resident.query('MATCH (n) RETURN count(*)');
  assert.equal(first.ok, true, first.error);
  assert.equal(first.rows[0][0], first.graph.nodes);
  assert.equal(typeof queryEngine.openSession, 'function');
  {
    assert.equal((await resident.payload({set: {nodes: {a: {loc: 5}}}})).ok, true);
    const q = await resident.query('MATCH (n) WHERE n.loc > $min RETURN n', {params: {min: 1}, view: true});
    assert.deepEqual(q.rows, [[{node: 'a'}]]);
    assert.equal(q.contentRevision, 1);
    assert.deepEqual(Object.keys(q.shown.nodes), ['a']);
  }
  const bad = await resident.query('MATCH (n RETURN n');
  assert.equal(bad.ok, false);
  assert.match(bad.error, /^query syntax:/);
  assert.equal((await createSession(queryEngine).query('RETURN 1')).ok, false, 'nothing imported yet');
});

test('an estimate of an import without limit applies the limit import defaults to (#380)', async () => {
  const sent = [];
  const session = createSession(async request => { sent.push(request); return {ok: true, estimate: {bytes: 1}}; });
  await session.estimate({op: 'import', graph});
  assert.equal(sent[0].request.limit, Math.min(graph.nodes.length, 10000));
  await session.estimate({op: 'import', graph, limit: 7});
  assert.equal(sent[1].request.limit, 7);
});

test('a session estimates a request before it runs, on its current view, resident or not (ADR 0024, C3)', {skip: !engine}, async () => {
  for (const resident of [true, false]) {
    const session = createSession(engine, {resident});
    const before = await session.estimate({op: 'import', graph, limit: 100});
    assert.equal(before.ok, true, before.error);
    assert.ok(before.estimate.bytes > 0);
    assert.equal(before.estimate.target, 'wasm32');
    assert.equal((await session.import(graph)).ok, true);
    const collapse = await session.estimate({op: 'toggle', nodeId: 'root'});
    assert.equal(collapse.ok, true, collapse.error);
    assert.equal(collapse.estimate.kind, 'open');
    assert.ok(collapse.estimate.view.nodes > 0);
    const refine = await session.estimate({op: 'refine', threads: 4, workBudget: 8});
    assert.equal(refine.estimate.jobs, 4);
    // Nothing changed: the next edit applies to the same revision.
    assert.equal((await session.collapse('root')).ok, true);
  }
});

test('a session estimates the memory of an import from counts, before any import (#912)', async () => {
  const sent = [];
  const stub = async request => { sent.push(request); return {ok: true, estimate: {kind: 'counts', residentBytes: 1}}; };
  const session = createSession(stub, {resident: false});
  const answer = await session.estimateCounts({nodes: 10, edges: 20, columns: 1});
  assert.equal(answer.ok, true);
  assert.deepEqual(sent, [{op: 'estimate', counts: {nodes: 10, edges: 20, columns: 1}}]);
});

test('the engine estimates the memory of an import from counts, resident or not (#912)', {skip: !engine}, async () => {
  for (const resident of [true, false]) {
    const session = createSession(engine, {resident});
    const answer = await session.estimateCounts({nodes: 1000, edges: 2000});
    assert.equal(answer.ok, true, answer.error);
    assert.ok(answer.estimate.peakBytes > answer.estimate.residentBytes);
    assert.ok(answer.estimate.residentBytesHigh > answer.estimate.residentBytes);
    assert.equal((await session.estimateCounts({nodes: 'many'})).ok, false);
  }
});

// #241: a session given a new graph with `start: {}`, and a start by index after a continuation by id.
test('an overview session continues a new graph with an empty start by id, and a start by index after it, resident or not', {skip: !engine}, async () => {
  const ids = Array.from({length: 160}, (_, i) => `r${Math.floor(i / 40)}n${i % 40}`);
  const rings = {nodes: ids.map(id => ({id, kind: 'fn', label: id})), edges: ids.flatMap((id, i) => [1, 2, 3].map(d => (
    {id: `${id}-${d}`, kind: 'call', source: id, target: ids[i - i % 40 + (i + d) % 40]})))};
  const grown = {nodes: [...rings.nodes, {id: 'r0new', kind: 'fn', label: 'new'}],
    edges: [...rings.edges, {id: 'new-edge', kind: 'call', source: 'r0new', target: 'r0n1'}]};
  const kept = createOverviewSession(engine);
  const sent = createOverviewSession(engine, {resident: false});
  const both = async step => {
    const [a, b] = [await step(kept), await step(sent)];
    assert.equal(a.ok, true, a.error);
    assert.deepEqual(a, b);
    return a.overview;
  };
  const first = await both(s => s.open(rings, {edgeIds: true}));
  assert.deepEqual(first.edgeIds, rings.edges.map(e => e.id));
  // The same graph, then a changed one, with `start: {}`: by id, which reports what became of the places.
  const second = await both(s => s.open(grown, {edgeIds: true, start: {}}));
  assert.equal(second.continuation.anew, 1);
  assert.equal(second.ids.length, first.ids.length + 1);
  // As the engine without a session answers for the places by id.
  const places = Object.fromEntries(first.ids.map((id, i) => [id, {x: first.x[i], y: first.y[i], r: first.r[i], ...(first.parent[i] >= 0 ? {parent: first.ids[first.parent[i]]} : {})}]));
  const direct = engine({op: 'overview', graph: grown, edgeIds: true, start: {nodes: places}});
  assert.deepEqual(direct.overview, second);
  // After it, positions by index are those of that answer's clusters, not of a fresh clustering: converted or refused alike.
  const same = await both(s => s.layOut({edgeIds: true, start: {x: second.x, y: second.y, r: second.r}}));
  assert.deepEqual(same.ids, second.ids);
  assert.deepEqual(same.x, second.x);
  const wrong = [await kept.layOut({start: {x: first.x, y: first.y, r: first.r}}), await sent.layOut({start: {x: first.x, y: first.y, r: first.r}})];
  assert.equal(wrong[0].ok, false);
  assert.equal(wrong[0].error, wrong[1].error);
  assert.match(wrong[0].error, /values for \d+ nodes; it must come from the same graph/);
  // Without a last overview there is nothing to continue from.
  for (const fresh of [createOverviewSession(engine), createOverviewSession(engine, {resident: false})]) {
    const refused = await fresh.open(rings, {start: {}});
    assert.equal(refused.ok, false);
    assert.match(refused.error, /No overview to continue from/);
    await fresh.close();
  }
  await kept.close();
  await sent.close();
});

test('diff returns the patch without a change, applies it as one change, and refuses properties without a resident session', async () => {
  const sent = [];
  let imported = false;
  const open = () => ({
    run: async request => {
      sent.push(request);
      if (request.op === 'import') { imported = true; return {ok: true, revision: 0, layoutVersion: 0, collapsedIds: []}; }
      if (!imported) return {ok: false, error: 'The session has no view yet: import or load one first.'};
      if (!request.apply) return {ok: true, applied: false, patch: {nodes: [{id: 'z'}]}, expressible: true, empty: false};
      return {ok: true, applied: true, patch: {nodes: [{id: 'z'}]}, expressible: true, revision: 1, layoutVersion: 1,
        collapsedIds: [], sequence: 3, contentRevision: 2, scene: {nodes: []}};
    },
  });
  const run = async () => ({ok: false});
  run.openSession = open;
  const session = createSession(run, {resident: true});
  assert.match((await session.diff({nodes: []})).error, /no view yet/);
  await session.import(graph);
  const peek = await session.diff({nodes: []}, {payload: {nodes: {a: {k: 1}}}});
  assert.equal(peek.applied, false);
  assert.deepEqual(peek.patch, {nodes: [{id: 'z'}]});
  assert.equal(session.snapshot.revision, 0, 'a diff alone changes nothing');
  const request = sent.at(-1);
  assert.deepEqual([request.op, request.apply, request.expectedRevision, request.expectedLayoutVersion], ['diff', false, 0, 0]);
  assert.deepEqual(request.payload, {nodes: {a: {k: 1}}});
  const done = await session.diff({nodes: []}, {apply: true});
  assert.equal(done.applied, true);
  assert.deepEqual([done.sequence, done.contentRevision, done.snapshot.revision], [3, 2, 1]);
  assert.equal(session.snapshot.revision, 1, 'an applied diff is the new state');
  assert.equal(await session.scene(), (await session.scene()), 'its scene is remembered for that state');
  // Without a resident session the properties have no place.
  const plain = createSession(async () => ({ok: true, snapshot: {revision: 0, layoutVersion: 0, collapsedIds: []}}), {resident: false});
  assert.match((await plain.diff({nodes: []}, {payload: {}})).error, /resident session/);
});

test('a deferred patch leaves the state pending; scene() and columns() make the layout first (#294)', async () => {
  const sent = [];
  let layoutVersion = 0;
  let pending = false;
  const revision = {n: 0};
  const sceneOf = () => ({nodes: [{id: `at-${layoutVersion}`}], edges: [], routes: []});
  const run = () => {};
  run.openSession = async () => ({
    run: async request => {
      sent.push(request);
      const state = () => ({ok: true, revision: revision.n, layoutVersion, collapsedIds: []});
      if (request.op === 'import') return {...state(), scene: sceneOf()};
      if (request.op === 'patch') {
        revision.n++;
        if (request.layout === 'defer') { pending = true; return {...state(), layoutPending: true, layoutRevision: 0, pendingPatches: revision.n, sequence: revision.n}; }
      }
      if (request.op === 'layout') {
        if (request.compute === false) return {...state(), layoutPending: pending};
        if (pending) { pending = false; layoutVersion++; }
        return {...state(), layoutPending: false, scene: sceneOf()};
      }
      return {...state(), scene: sceneOf()};
    },
    close: async () => {},
  });
  const session = createSession(run);
  await session.import(graph);
  const answer = await session.patch({nodes: []}, {layout: 'defer'});
  assert.equal(answer.ok, true);
  assert.equal(session.snapshot.layoutPending, true);
  assert.equal(session.snapshot.layoutVersion, 0);
  assert.equal(sent.at(-1).layout, 'defer');
  assert.equal(sent.at(-1).expectedLayoutVersion, 0);
  await session.patch({nodes: []}, {layout: 'defer'});
  assert.equal(session.snapshot.pendingPatches, 2);
  const scene = await session.scene();
  assert.equal(scene.nodes[0].id, 'at-1', 'the scene of the new layout, not of the earlier one');
  assert.equal(session.snapshot.layoutPending, undefined);
  assert.equal(sent.filter(r => r.op === 'layout').length, 1, 'one layout for both patches');
  const status = await session.layout({compute: false});
  assert.equal(status.layoutPending, false);
  // A patch without the option sends no `layout` field.
  await session.patch({nodes: []});
  assert.equal('layout' in sent.at(-1), false);
});

test('a deferred layout needs a resident session (#294)', async () => {
  const session = createSession(() => ({ok: true}), {resident: false});
  assert.equal((await session.patch({nodes: []}, {layout: 'defer'})).ok, false);
  assert.equal((await session.layout()).ok, false);
  assert.equal((await session.layoutMode('onDemand')).ok, false);
});

test('a read that made the layout moves the session state on, so the next change is not stale (#294)', async () => {
  let layoutVersion = 0;
  let pending = false;
  let revision = 0;
  const seen = [];
  const run = () => {};
  run.openSession = async () => ({
    run: async request => {
      const state = () => ({ok: true, revision, layoutVersion, collapsedIds: []});
      if (request.op === 'import') return state();
      if (request.op === 'patch') { revision++; pending = true; return {...state(), layoutPending: true, layoutRevision: 0, pendingPatches: 1}; }
      // As the engine: a read that needs the drawing makes the layout and says what the state is now.
      let laid = {};
      if (request.op === 'find' || request.op === 'export' || request.op === 'keep') {
        if (pending) {
          pending = false; layoutVersion++;
          laid = {laidOut: true, layoutState: {revision, layoutVersion, collapsedIds: []}};
        }
        if (request.op === 'export') return {ok: true, snapshot: {revision, layoutVersion}, ...laid};
        return {ok: true, matches: [], mark: 1, ...laid};
      }
      if (request.op === 'toggle') {
        // The engine refuses a change whose expected layout version is not its own.
        if (request.expectedRevision !== revision || request.expectedLayoutVersion !== layoutVersion) return {ok: false, error: 'Stale edit revision'};
        layoutVersion++;
        return state();
      }
      return {ok: false, error: `unknown ${request.op}`};
    },
    close: async () => {},
  });
  for (const read of [s => s.find('x'), s => s.keep(), s => s.exportSnapshot()]) {
    layoutVersion = 0; pending = false; revision = 0; seen.length = 0;
    const session = createSession(run, {onChange: s => seen.push({...s})});
    await session.import(graph);
    await session.patch({nodes: []}, {layout: 'defer'});
    assert.equal(session.snapshot.layoutPending, true);
    await read(session);
    assert.equal(session.snapshot.layoutPending, undefined, 'the state is the engine\'s now');
    assert.equal(session.snapshot.layoutVersion, 1);
    const toggled = await session.toggle('root');
    assert.equal(toggled.ok, true, toggled.error);
  }
});

// #319: a resident session always asks the engine for its snapshot; null only before any graph; export then load round-trips.
async function roundTrip(run, n) {
  const {graph: big, payload} = syntheticGraph(n);
  const session = createSession(run);
  assert.equal(await session.exportSnapshot(), null, 'no graph yet');
  const imported = await session.import(big, {limit: 400, options: {levelOfDetail: {depth: 0}}});
  assert.equal(imported.ok, true, imported.error);
  assert.equal((await session.payload({set: payload})).ok, true);
  const exported = await session.exportSnapshot();
  assert.ok(exported && exported.schemaVersion !== undefined, 'a whole snapshot');
  const other = createSession(run);
  const loaded = await other.load(exported, {reset: true});
  assert.equal(loaded.ok, true, loaded.error);
  assert.deepEqual(await other.exportSnapshot(), exported, 'the same snapshot after the round trip');
  assert.deepEqual(await other.scene(), await session.scene(), 'the same drawing');
  await session.close();
  await other.close();
}

test('exportSnapshot of a resident session asks the engine, and its answer loads again (#319)', {skip: !engine}, async () => {
  await roundTrip(engine, 2000);
});

test('a resident session exports a snapshot the client does not hold (#319)', {skip: !engine}, async () => {
  const session = createSession(engine);
  await session.import(graph);
  // The engine's session is taken over by a load that the client side never saw: the client's own state cannot be judged by.
  const exported = await session.exportSnapshot();
  const fresh = createSession(engine);
  assert.equal(await fresh.exportSnapshot(), null);
  await fresh.load(exported, {reset: true});
  assert.deepEqual(await fresh.exportSnapshot(), exported);
});

test('load without a snapshot says what is missing (#319)', {skip: !engine}, async () => {
  const raw = engine.openSession();
  for (const request of [{op: 'load'}, {op: 'load', snapshot: null}]) {
    const answer = raw.run(request);
    assert.equal(answer.ok, false);
    assert.match(answer.error, /load needs `snapshot`/);
  }
  raw.close();
});

test('reserved content keys are refused with the whole list (#319)', {skip: !engine}, async () => {
  const session = createSession(engine);
  await session.import(graph);
  const answer = await session.payload({set: {nodes: {a: {parentId: 'x'}}}});
  assert.equal(answer.ok, false);
  assert.match(answer.error, /property of the model itself/);
  assert.match(answer.error, /reserved keys: id, kind, label, parentId, weight/);
});

// The large case (about 200k nodes, 45 MB of snapshot): opt-in, `ARQLET_LARGE=1`.
test('export and load at 200000 nodes (#319)', {skip: !engine || !process.env.ARQLET_LARGE, timeout: 600000}, async () => {
  await roundTrip(engine, 200000);
});
