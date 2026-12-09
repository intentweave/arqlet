// #403: the controller takes a new revision from the session's change log instead of the whole snapshot (`cache.view`, `resync`).
// node --test cache-view-resync.test.mjs   (needs arqlet.wasm or a release build of the workspace)
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {createSourceCache} from './source-cache.js';
import {createSession} from './session.js';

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
  edges: [{id: 'ab', kind: 'calls', source: 'a', target: 'b'}, {id: 'bc', kind: 'calls', source: 'b', target: 'c'},
    ...Array.from({length: extra}, (_, i) => ({id: `xe${i}`, kind: 'calls', source: 'c', target: `x${i}`}))],
});

const open = async (mode, makeSession) => {
  const state = {revision: 1, extra: 0};
  const source = {
    latestRevision: async () => state.revision,
    loadRevision: async () => ({revision: state.revision, graph: graphOf(state.extra)}),
  };
  const cache = createSourceCache({source, engine, ...(makeSession ? {createSession: makeSession} : {})});
  const view = await cache.view('d1', {resync: mode});
  return {state, cache, view};
};
const shown = view => {
  const s = view.controller.getState();
  return JSON.stringify({scene: s.scene, revision: s.snapshot?.revision, layoutVersion: s.snapshot?.layoutVersion, collapsed: s.snapshot?.collapsedIds,
    selection: s.selection, canBack: s.canBack});
};
const close = async (...opened) => { for (const {view, cache} of opened) { await view.release(); await cache.close(); } };

test('a resync from the change log gives the state the full snapshot gives', {skip}, async () => {
  const log = await open('log');
  const full = await open('snapshot');
  for (const {view} of [log, full]) {
    assert.equal((await view.controller.select({nodeId: 'a'})).ok, true);
    assert.equal((await view.controller.focus('b')).ok, true);
  }
  for (const {state} of [log, full]) { state.revision = 2; state.extra = 3; }
  const taken = await log.view.refresh();
  const handed = await full.view.refresh();
  assert.equal(taken.resync, 'log');
  assert.equal(handed.resync, 'snapshot');
  assert.equal(shown(log.view), shown(full.view));
  const ids = (log.view.controller.getState().scene?.nodes ?? []).map(n => n.id);
  assert.ok(ids.includes('x0') && ids.includes('x2'), `the scene follows the revision: ${ids}`);
  // The next write is taken from the log as well; when nothing moved, nothing is handed over.
  for (const {state} of [log, full]) { state.revision = 3; state.extra = 4; }
  assert.equal((await log.view.refresh()).resync, 'log');
  await full.view.refresh();
  assert.equal(shown(log.view), shown(full.view));
  assert.equal((await log.view.refresh()).resync, undefined, 'unchanged: no hand-over');
  await close(log, full);
});

test('a gap in the change log falls back to the whole snapshot', {skip}, async () => {
  const log = await open('log');
  const full = await open('snapshot');
  for (const {view} of [log, full]) await view.controller.select({nodeId: 'a'});
  for (const {state} of [log, full]) { state.revision = 2; state.extra = 2; }
  // Another user takes the revision into the session and the log is released: the controller's point is not in the log any more.
  for (const {cache} of [log, full]) {
    await cache.use('d1', () => 1);
    const released = await cache.use('d1', session => session.release(['changeLog']));
    assert.equal(released.ok, true, JSON.stringify(released));
  }
  const taken = await log.view.refresh();
  assert.equal(taken.resync, 'snapshot', 'the log does not cover the gap');
  await full.view.refresh();
  assert.equal(shown(log.view), shown(full.view));
  assert.ok((log.view.controller.getState().scene?.nodes ?? []).some(n => n.id === 'x1'));
  // After the fallback the next revision is covered again.
  for (const {state} of [log, full]) { state.revision = 3; state.extra = 3; }
  assert.equal((await log.view.refresh()).resync, 'log');
  await close(log, full);
});

test('after a resync the steps of the older revision stay stale, as after a snapshot hand-over', {skip}, async () => {
  const results = {};
  for (const mode of ['log', 'snapshot']) {
    const {state, cache, view} = await open(mode);
    await view.controller.select({nodeId: 'a'});
    assert.equal((await view.controller.focus('b')).ok, true);
    state.revision = 2;
    state.extra = 2;
    // A step queued before the refresh and cancelled with it answers cancelled; going back to the older revision does not apply it silently.
    const queued = view.controller.select({nodeId: 'c'});
    view.controller.cancel();
    const refreshed = await view.refresh();
    const old = await queued;
    const back = await view.controller.back();
    const now = view.controller.getState();
    results[mode] = {queued: old, back: {ok: back.ok, stale: back.stale, changed: back.changed, cancelled: back.cancelled},
      revision: now.snapshot?.revision, how: refreshed.how, resync: refreshed.resync};
    assert.ok((now.scene?.nodes ?? []).some(n => n.id === 'x1'), 'the revision of the source stays shown');
    await view.release();
    await cache.close();
  }
  assert.equal(results.log.resync, 'log');
  assert.equal(results.snapshot.resync, 'snapshot');
  const {resync: _a, ...log} = results.log;
  const {resync: _b, ...snapshot} = results.snapshot;
  assert.deepEqual(log, snapshot);
});

test('a resync draws the view from the session without exporting or loading the snapshot', {skip}, async () => {
  const calls = [];
  const spying = (eng, opts) => {
    const session = createSession(eng, opts);
    return new Proxy(session, {get(target, name) {
      const member = target[name];
      return typeof member === 'function' && ['exportSnapshot', 'load', 'changesSince'].includes(name) ? (...a) => { calls.push(name); return member.apply(target, a); } : member;
    }});
  };
  const opened = await open('log', spying);
  await opened.view.controller.select({nodeId: 'a'});
  opened.state.revision = 2;
  opened.state.extra = 1;
  calls.length = 0;
  assert.equal((await opened.view.refresh()).resync, 'log');
  assert.deepEqual(calls.filter(c => c !== 'changesSince'), [], `no export, no load: ${calls}`);
  assert.ok(calls.includes('changesSince'));
  await close(opened);
  const other = createSourceCache({source: {latestRevision: async () => 1, loadRevision: async () => ({revision: 1, graph: graphOf(0)})}, engine});
  await assert.rejects(() => other.view('d1', {resync: 'nothing'}), TypeError);
  await other.close();
});

test('an import through use() that leaves the log head where it was is a gap, not "no changes"', {skip}, async () => {
  const log = await open('log');
  const full = await open('snapshot');
  for (const {view} of [log, full]) await view.controller.select({nodeId: 'a'});
  // Another user imports a different graph into the shared session; the revision of the source does not move.
  for (const {cache} of [log, full]) {
    const imported = await cache.use('d1', session => session.import(graphOf(4), {limit: 100}));
    assert.equal(imported.ok, true, JSON.stringify(imported));
  }
  const taken = await log.view.refresh();
  await full.view.refresh();
  assert.equal(shown(log.view), shown(full.view));
  const ids = (log.view.controller.getState().scene?.nodes ?? []).map(n => n.id);
  assert.ok(ids.includes('x3'), `the controller shows the imported graph: ${ids}`);
  assert.equal(taken.resync, 'snapshot', 'the clear of the import is a gap');
  await close(log, full);
});
