// Provisional (ADR 0057, D1 and D2): a read that names a hold pins the held revision when it is sent and answers as the serial read at
// it, while a write and a `release` that follow pass it. Needs the native module.
import test from 'node:test';
import assert from 'node:assert/strict';
import {loadNativeEngine, nativeAvailable} from './index.js';

const skip = !nativeAvailable() ? 'no native module' : false;
const graph = n => ({
  nodes: Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'service', label: `Node ${i}`})),
  edges: Array.from({length: n - 1}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `n${i}`, target: `n${i + 1}`})),
});
const write = id => ({op: 'patch', scene: false, layout: 'defer', patch: {nodes: [{id, kind: 'service', label: id}], edges: [{id: `e-${id}`, kind: 'calls', source: 'n1', target: id}]}});

test('a read of a hold answers as serially at it while a write and a release pass; a third hold is over the budget', {skip}, async () => {
  const engine = loadNativeEngine();
  engine.setRevisionBudget({count: 2});
  const session = await engine.openSession();
  assert.ok((await session.run({op: 'import', graph: graph(3000), limit: 10000, scene: false})).ok);
  const held = await session.run({op: 'hold'});
  assert.equal(held.ok, true, JSON.stringify(held));
  const serial = await session.text(JSON.stringify({op: 'exportRows', limit: 50}));
  const read = session.text(JSON.stringify({op: 'exportRows', limit: 50, hold: held.hold}));
  assert.ok((await session.run(write('w1'))).ok);
  assert.deepEqual(await session.run({op: 'release', hold: held.hold}), {ok: true, released: true});
  assert.equal(await read, serial);
  const gone = await session.run({op: 'exportRows', hold: held.hold});
  assert.deepEqual([gone.error, gone.reason], ['gone', 'released']);
  // one hold and one kept revision fill the budget of two
  assert.equal((await session.run({op: 'hold'})).ok, true);
  assert.ok((await session.run(write('w2'))).ok);
  assert.ok((await session.run(write('w3'))).ok);
  assert.equal((await session.run({op: 'hold'})).error, 'overBudget');
  await session.close();
});
