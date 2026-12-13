// Provisional (#353): the budget and the AbortSignal of a session's reads, against engines that are stubs (no WASM needed).
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {createSession, workerRun, httpRun} from './session.js';

const CANCELLED = {ok: false, cancelled: true, error: 'cancelled'};
const state = {revision: 0, layoutVersion: 0, collapsedIds: []};

/** A resident engine whose reads wait for `release()`; it records what it was given. */
function stub() {
  const seen = [];
  let release = () => {};
  const gate = new Promise(resolve => { release = resolve; });
  const run = () => { throw Error('plain run is not used by a resident session'); };
  run.openSession = async () => ({
    run: async (request, options) => {
      seen.push({request, options});
      if (request.op === 'import') return {ok: true, ...state};
      await gate;
      return {ok: true, echo: request.op};
    },
    close: async () => ({ok: true}),
  });
  return {run, seen, release};
}

test('the budget of a read goes into the request, the signal goes beside it', async () => {
  const {run, seen, release} = stub();
  release();
  const session = createSession(run);
  await session.import({nodes: [], edges: []});
  const controller = new AbortController();
  const signal = controller.signal;
  await session.neighbourhood('a', {hops: 2, maxSteps: 7, overBudget: 'answer', signal});
  await session.find('x', {maxSteps: 8, overBudget: 'answer', signal});
  await session.details({nodeId: 'a'}, {maxSteps: 9, signal});
  await session.query('MATCH (n) RETURN n', {maxSteps: 10, signal});
  await session.trace('a', 'b', {maxSteps: 11, overBudget: 'answer', signal});
  const reads = seen.slice(1);
  assert.deepEqual(reads.map(r => [r.request.op, r.request.maxSteps, r.request.overBudget]),
    [['neighbourhood', 7, 'answer'], ['find', 8, 'answer'], ['details', 9, undefined], ['query', 10, undefined], ['trace', 11, 'answer']]);
  assert.ok(reads.every(r => r.options?.signal === signal && !('signal' in r.request)));
  // Without them the request is what it was.
  await session.find('x');
  const plain = seen.at(-1);
  assert.equal('maxSteps' in plain.request || 'overBudget' in plain.request, false);
  assert.equal(plain.options, undefined);
  await session.trace('a', 'b');
  const plainTrace = seen.at(-1);
  assert.equal('maxSteps' in plainTrace.request || 'overBudget' in plainTrace.request, false);
  assert.equal(plainTrace.options, undefined);
});

test('a signal aborted before the call: nothing is sent', async () => {
  const {run, seen, release} = stub();
  release();
  const session = createSession(run);
  await session.import({nodes: [], edges: []});
  const before = seen.length;
  assert.deepEqual(await session.find('x', {signal: AbortSignal.abort()}), CANCELLED);
  assert.deepEqual(await session.neighbourhood('a', {signal: AbortSignal.abort()}), CANCELLED);
  assert.deepEqual(await session.trace('a', 'b', {signal: AbortSignal.abort()}), CANCELLED);
  assert.equal(seen.length, before);
});

test('a signal aborted while the engine runs the call: cancelled, even from an engine that cannot stop', async () => {
  const {run, release} = stub();
  const session = createSession(run);
  // The import answers at once; the reads wait for the gate.
  await session.import({nodes: [], edges: []});
  const controller = new AbortController();
  const call = session.find('x', {signal: controller.signal});
  controller.abort();
  release();
  assert.deepEqual(await call, CANCELLED);
  // The session is usable after it.
  assert.equal((await session.find('x')).ok, true);
});

test('workerRun answers an aborted call at once and drops the worker answer when it comes', async () => {
  const listeners = [];
  const posted = [];
  const worker = {addEventListener: (type, f) => listeners.push(f), postMessage: m => posted.push(m)};
  const reply = (m, answer) => listeners.forEach(f => f({data: {requestId: m.requestId, ...answer}}));
  const run = workerRun(worker);
  const opening = run.openSession();
  reply(posted[0], {ok: true, session: 3});
  const handle = await opening;
  const controller = new AbortController();
  const call = handle.run({op: 'find', query: 'x'}, {signal: controller.signal});
  assert.equal(posted.length, 2, 'the call is sent');
  controller.abort();
  assert.deepEqual(await call, CANCELLED);
  reply(posted[1], {ok: true, late: true});
  // A later call is not confused with the dropped one.
  const next = handle.run({op: 'find', query: 'y'});
  reply(posted[2], {ok: true, second: true});
  assert.deepEqual(await next, {ok: true, second: true});
  assert.deepEqual(await handle.run({op: 'find'}, {signal: AbortSignal.abort()}), CANCELLED);
  assert.equal(posted.length, 3, 'an aborted signal sends nothing');
});

test('httpRun passes the signal to fetch and answers cancelled when fetch is aborted', async () => {
  const signals = [];
  const fetchImpl = (url, init) => new Promise((resolve, reject) => {
    const body = JSON.parse(init.body);
    if (body.session === 'open') { resolve({status: 200, json: async () => ({ok: true, session: 'k'})}); return; }
    signals.push(init.signal);
    init.signal.addEventListener('abort', () => reject(Object.assign(Error('aborted'), {name: 'AbortError'})), {once: true});
  });
  const run = httpRun('/api', {fetchImpl});
  const handle = await run.openSession();
  const controller = new AbortController();
  const call = handle.run({op: 'find', query: 'x'}, {signal: controller.signal});
  controller.abort();
  assert.deepEqual(await call, CANCELLED);
  assert.equal(signals[0], controller.signal);
  assert.deepEqual(await handle.run({op: 'find'}, {signal: AbortSignal.abort()}), CANCELLED);
  assert.equal(signals.length, 1, 'an aborted signal sends nothing');
});

test('openScope passes the payload budget on', async () => {
  const {run, seen, release} = stub();
  release();
  const session = createSession(run);
  await session.import({nodes: [], edges: []});
  await session.openScope({kind: 'subtree', root: 'a'}, {payloadBudget: 4096, budget: {nodes: 10}});
  const open = seen.find(r => r.request.op === 'openScope').request;
  assert.equal(open.payloadBudget, 4096);
  assert.deepEqual(open.budget, {nodes: 10});
  await session.openScope({kind: 'subtree', root: 'a'});
  assert.equal(seen.filter(r => r.request.op === 'openScope')[1].request.payloadBudget, undefined);
});

test('the scope methods pass the display fields on, and only when given', async () => {
  const {run, seen, release} = stub();
  release();
  const session = createSession(run);
  await session.import({nodes: [], edges: []});
  const fields = {nodes: {fn: ['owner']}, edges: {calls: ['weight']}};
  await session.openScope({kind: 'subtree', root: 'a'}, {fields});
  await session.expandScope({}, {fields});
  await session.refreshScope(2, {}, {fields});
  for (const op of ['openScope', 'expandScope', 'refreshScope']) {
    assert.deepEqual(seen.find(r => r.request.op === op).request.fields, fields, op);
  }
  seen.length = 0;
  await session.openScope({kind: 'subtree', root: 'a'});
  await session.expandScope();
  await session.refreshScope(3);
  assert.equal(seen.length, 3);
  for (const {request} of seen) assert.ok(!('fields' in request), request.op);
});

test('scene passes the display fields on, is not cached with them, and sends none otherwise', async () => {
  const {run, seen, release} = stub();
  release();
  const session = createSession(run);
  await session.import({nodes: [], edges: []});
  const fields = {nodes: {fn: ['owner']}};
  await session.scene({fields});
  await session.scene({fields});
  await session.scene();
  const scenes = seen.filter(r => r.request.op === 'scene').map(r => r.request);
  assert.equal(scenes.length, 3);
  assert.deepEqual(scenes[0].fields, fields);
  assert.deepEqual(scenes[1].fields, fields);
  assert.ok(!('fields' in scenes[2]));
});

test('a scope answer keeps the payload budget it was opened with', async () => {
  const seen = [];
  const run = () => { throw Error('plain run is not used by a resident session'); };
  run.openSession = async () => ({
    run: async request => {
      seen.push(request);
      if (request.op === 'import') return {ok: true, ...state};
      return {ok: true, ...state, scopeKey: 'k', payloadBudget: request.payloadBudget};
    },
    close: async () => ({ok: true}),
  });
  const session = createSession(run);
  await session.import({nodes: [], edges: []});
  const answer = await session.openScope({kind: 'subtree', root: 'a'}, {payloadBudget: 4096});
  assert.equal(answer.payloadBudget, 4096);
});

// Decision of 2026-12-13: the scene together with the engine's demand for display fields; `scene()` stays as it was.
test('sceneWithDemand gives the scene and the demand of an ok answer, asks afresh, and passes the round', async () => {
  const seen = [];
  const demand = {columns: [{on: 'nodes', key: 'owner', ids: ['a']}], rows: [], round: 1};
  const run = () => { throw Error('plain run is not used by a resident session'); };
  run.openSession = async () => ({
    run: async request => {
      seen.push(request);
      if (request.op === 'import') return {ok: true, ...state};
      if (request.fields && request.round === undefined) return {ok: true, scene: {nodes: []}, demand, demandSize: 1};
      return {ok: true, scene: {nodes: []}};
    },
    close: async () => ({ok: true}),
  });
  const session = createSession(run);
  await session.import({nodes: [], edges: []});
  const fields = {nodes: {fn: ['owner']}};
  assert.deepEqual(await session.sceneWithDemand({fields}), {scene: {nodes: []}, demand, demandSize: 1});
  // Without a demand the keys are left out; the round of the demand goes into the request.
  assert.deepEqual(await session.sceneWithDemand({fields, round: 1}), {scene: {nodes: []}});
  assert.equal(seen.filter(r => r.op === 'scene').at(-1).round, 1);
  // `scene()` is unchanged: the scene alone.
  assert.deepEqual(await session.scene({fields}), {nodes: []});
});
