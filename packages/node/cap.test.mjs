// Provisional (#590): the byte cap of a session over the native module (`openSession({maxBytes})`) and through `createSession`
// (`maxBytes`, sent in band). The native cases need the native module (see index.test.mjs).
import test from 'node:test';
import assert from 'node:assert/strict';
import {loadEngine, nativeAvailable, nativeLoadError} from './index.js';
import {createSession} from '@arqlet/engine-client/session.js';

const native = nativeAvailable();
if (!native && (process.env.CI || process.env.ARQLET_REQUIRE_NATIVE)) throw nativeLoadError();

const graph = n => ({
  nodes: Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'fn', label: `n${i}`})),
  edges: Array.from({length: n - 1}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `n${i}`, target: `n${i + 1}`})),
});
const small = {op: 'import', graph: graph(10), limit: 100, scene: false};

test('a capped native session refuses with tooLarge and stays as it was', {skip: !native && 'no native module'}, async () => {
  const run = await loadEngine({engine: 'native'});
  const probe = await run.openSession();
  await probe.run(small);
  const held = (await probe.run({op: 'sessionLimit'})).bytes;
  await probe.close();
  const cap = held + 500;
  const session = await run.openSession({maxBytes: cap});
  assert.equal((await session.run({op: 'import', graph: graph(200), limit: 1000, scene: false})).error, 'tooLarge');
  assert.equal((await session.run(small)).ok, true);
  const before = await session.text(JSON.stringify({op: 'export'}));
  const refused = await session.run({op: 'payload', set: {nodes: {n1: {blob: 'x'.repeat(5000)}}}});
  assert.equal(refused.ok, false);
  assert.equal(refused.error, 'tooLarge');
  assert.equal(refused.cap, cap);
  assert.ok(refused.bytes > cap);
  assert.equal(await session.text(JSON.stringify({op: 'export'})), before);
  await session.close();
  await assert.rejects(run.openSession({maxBytes: 0}), /maxBytes/);
});

test('createSession takes maxBytes, in band, on any resident engine', {skip: !native && 'no native module'}, async () => {
  const run = await loadEngine({engine: 'native'});
  assert.throws(() => createSession(run, {maxBytes: 0}), /maxBytes/);
  const session = createSession(run, {maxBytes: 3000});
  try {
    const answer = await session.import(graph(300));
    assert.equal(answer.error, 'tooLarge');
  } finally {
    await session.close?.();
  }
});
