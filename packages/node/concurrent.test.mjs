// Provisional (#353): reads of one native session run at the same time and answer as one after the other; the calls keep
// their order against writes. Needs the native module (see index.test.mjs).
import test from 'node:test';
import assert from 'node:assert/strict';
import {loadNativeEngine, nativeAvailable, nativeLoadError} from './index.js';

const native = nativeAvailable();
if (!native && (process.env.CI || process.env.ARQLET_REQUIRE_NATIVE)) throw nativeLoadError();
const skip = native ? false : 'no native module';

function graph(n, seed = 1) {
  let s = seed;
  const next = () => (s = (s * 1103515245 + 12345) % 2147483648) / 2147483648;
  const nodes = Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'service', label: `Node ${i}`}));
  const edges = Array.from({length: Math.round(n * 1.5)}, (_, i) => ({
    id: `e${i}`, kind: 'calls', source: `n${Math.floor(next() * n)}`, target: `n${Math.floor(next() * n)}`,
  }));
  return {nodes, edges};
}

const reads = n => Array.from({length: 40}, (_, i) => {
  const a = `n${(i * 37 + 5) % n}`;
  return [
    {op: 'neighbourhood', nodeId: a, hops: 3},
    {op: 'details', nodeId: a},
    {op: 'find', query: `node ${i}`},
    {op: 'neighbourhood', nodeId: 'missing'},
  ];
}).flat();

test('reads in flight together answer as one after the other', {skip}, async () => {
  const engine = loadNativeEngine();
  const n = 3000;
  const import_ = {op: 'import', graph: graph(n), limit: 300};
  const one = await engine.openSession();
  const many = await engine.openSession();
  await one.run(import_);
  await many.run(import_);
  const requests = reads(n);
  const expected = [];
  for (const r of requests) expected.push(await one.text(JSON.stringify(r)));
  const got = await Promise.all(requests.map(r => many.text(JSON.stringify(r))));
  assert.deepEqual(got, expected);
});

test('a write waits for the reads before it, and the reads after it see it', {skip}, async () => {
  const engine = loadNativeEngine();
  const session = await engine.openSession();
  await session.run({op: 'import', graph: graph(500), limit: 200});
  const ask = {op: 'neighbourhood', nodeId: 'n1', hops: 1};
  const before = await session.text(JSON.stringify(ask));
  const patch = {op: 'patch', scene: false, patch: {nodes: [{id: 'extra', kind: 'service', label: 'Extra'}], edges: [{id: 'ex', kind: 'calls', source: 'n1', target: 'extra'}]}};
  const early = Array.from({length: 20}, () => session.text(JSON.stringify(ask)));
  const written = session.run(patch);
  const late = Array.from({length: 20}, () => session.text(JSON.stringify(ask)));
  const [e, w, l] = [await Promise.all(early), await written, await Promise.all(late)];
  assert.ok(w.ok);
  assert.ok(e.every(a => a === before));
  assert.ok(l.every(a => a !== before && a === l[0]));
  assert.ok(JSON.parse(l[0]).nodes.includes('extra'));
});
