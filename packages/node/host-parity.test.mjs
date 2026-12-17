// Provisional (#932): the cases of examples/fixtures/host-parity.json against the native module. The same file is run by
// crates/arqlet/tests/host.rs through `arqlet::runtime::host`, so a Rust host and `@arqlet/node` answer alike
// (timings present, byte cap and cancel honoured). Needs the native module (see index.test.mjs).
import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {join} from 'node:path';
import {loadEngine, nativeAvailable, nativeLoadError} from './index.js';

const native = nativeAvailable();
if (!native && (process.env.CI || process.env.ARQLET_REQUIRE_NATIVE)) throw nativeLoadError();

const {cases} = JSON.parse(readFileSync(join(import.meta.dirname, '../../examples/fixtures/host-parity.json'), 'utf8'));

for (const c of cases) {
  test(`host parity: ${c.name}`, {skip: !native && 'no native module'}, async () => {
    const run = await loadEngine({engine: 'native'});
    const session = await run.openSession(c.session);
    try {
      for (const step of c.steps) {
        const answer = await session.run(step.request, step.cancel ? {signal: AbortSignal.abort()} : undefined);
        for (const [key, want] of Object.entries(step.expect)) assert.deepEqual(answer[key], want, `${key} in ${JSON.stringify(answer)}`);
        for (const key of step.has ?? []) assert.ok(key in answer, key);
        for (const key of step.lacks ?? []) assert.ok(!(key in answer), key);
      }
    } finally {
      await session.close();
    }
  });
}

// A call already running on the pool when its signal is aborted: the answer is the native module's own (not the loader's text for
// a signal aborted before the call), and it must be the one the fixture expects of a cancelled read.
test('host parity: a read aborted while it runs answers what the fixture expects of a cancelled read', {skip: !native && 'no native module'}, async t => {
  const expect = cases.flatMap(c => c.steps).find(s => s.cancel).expect;
  const run = await loadEngine({engine: 'native'});
  const session = await run.openSession();
  try {
    const n = 3000;
    const graph = {
      nodes: Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'fn', label: `n${i}`})),
      edges: Array.from({length: n * 2}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `n${i % n}`, target: `n${(i * 7 + 1) % n}`})),
    };
    assert.equal((await session.run({op: 'import', graph, limit: 500, scene: false})).ok, true);
    if ((await session.run({op: 'query', query: 'MATCH (n) RETURN n LIMIT 1'})).ok !== true) { t.skip('the module was built without the feature query'); return; }
    const slow = {op: 'query', query: 'MATCH (a)-[*1..8]-(b) RETURN count(b) AS n', maxSteps: 4_000_000_000, maxRows: 1_000_000_000};
    const controller = new AbortController();
    const running = session.run(slow, {signal: controller.signal});
    setTimeout(() => controller.abort(), 50);
    const answer = await running;
    for (const [key, want] of Object.entries(expect)) assert.deepEqual(answer[key], want, `${key} in ${JSON.stringify(answer)}`);
  } finally {
    await session.close();
  }
});
