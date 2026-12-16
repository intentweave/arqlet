// Provisional (#788 step 1, ADR 0054 S0): acceptance tests of "writes do not wait for reads pinned to a revision". A read takes
// its revision when it is sent (`sessionRead` pins it on the calling thread, an `Arc` clone) and answers from it whatever is
// published meanwhile; the loader lets a write pass the reads before it once they have pinned (`orderedCalls`). A read that needs a
// structure only the writer can build is answered the usual way while its revision is the published one and refused as
// `superseded` (with its number) when it is not: never answered from a newer revision. Needs the native module.
import test from 'node:test';
import assert from 'node:assert/strict';
import {loadNativeEngine, nativeAvailable} from './index.js';

const skip = !nativeAvailable() ? 'no native module' : false;

function graph(n) {
  let s = 1;
  const next = () => (s = (s * 1103515245 + 12345) % 2147483648) / 2147483648;
  const nodes = Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'service', label: `Node ${i}`}));
  const edges = Array.from({length: Math.round(n * 1.5)}, (_, i) => ({
    id: `e${i}`, kind: 'calls', source: `n${Math.floor(next() * n)}`, target: `n${Math.floor(next() * n)}`,
  }));
  return {nodes, edges};
}
const write = {op: 'patch', scene: false, layout: 'defer', patch: {nodes: [{id: 'extra', kind: 'service', label: 'Extra'}], edges: [{id: 'ex', kind: 'calls', source: 'n1', target: 'extra'}]}};
const open = async (engine, n) => {
  const session = await engine.openSession();
  await session.run({op: 'import', graph: graph(n), limit: 10000, scene: false});
  return session;
};
const SLOW = {op: 'query', query: 'MATCH (a)-[*1..4]-(b) RETURN count(b) AS n', maxSteps: 4_000_000_000, maxRows: 1_000_000_000};

test('a write does not wait for a slow read sent before it, and the read answers at its revision', {skip}, async () => {
  const engine = loadNativeEngine();
  const serial = await open(engine, 8000);
  const expected = await serial.text(JSON.stringify(SLOW));
  const session = await open(engine, 8000);
  let readDone = false;
  const read = session.text(JSON.stringify(SLOW)).then(a => { readDone = true; return a; });
  const written = await session.run(write);
  assert.ok(written.ok);
  assert.equal(readDone, false, 'the write finished while the read still ran');
  assert.equal(await read, expected, 'byte-identical to the serial read at its revision');
});

test('a read sent after the write sees it, and one pinned to a superseded revision is refused', {skip}, async () => {
  const engine = loadNativeEngine();
  const session = await open(engine, 2000);
  const rows = JSON.parse(await session.text(JSON.stringify({op: 'exportRows', limit: 50})));
  const revision = rows.revision;
  const early = session.text(JSON.stringify({op: 'exportRows', limit: 50, expectedRevision: revision}));
  assert.ok((await session.run(write)).ok);
  assert.equal(JSON.parse(await early).ok, true);
  const late = JSON.parse(await session.text(JSON.stringify({op: 'exportRows', limit: 10000})));
  assert.ok(JSON.stringify(late).includes('extra'));
  const stale = JSON.parse(await session.text(JSON.stringify({op: 'exportRows', limit: 50, expectedRevision: revision})));
  assert.equal(stale.ok, false);
  assert.match(stale.error, /revision/i);
});

test('revisions held by readers stay within the revision budget and are counted in memory', {skip}, async () => {
  const engine = loadNativeEngine();
  const session = await open(engine, 8000);
  const base = (await session.run({op: 'memory'})).heapBytes;
  const held = Array.from({length: 4}, () => session.text(JSON.stringify(SLOW)));
  for (let i = 0; i < 6; i++) {
    const patch = {...write, patch: {nodes: [{id: `x${i}`, kind: 'service', label: 'X'}], edges: []}};
    assert.ok((await session.run(patch)).ok);
  }
  const during = await session.run({op: 'memory'});
  assert.ok(during.heapBytes >= base, 'held revisions are in the count');
  assert.ok((during.revisionsHeld ?? 0) <= 5, 'bounded by the revision budget (the field name is provisional; with no budget the readers alone hold their revision)');
  await Promise.all(held);
});

test('a read the engine does not pin (timings) keeps the write behind it: it answers at its own revision', {skip}, async () => {
  const engine = loadNativeEngine();
  const session = await open(engine, 2000);
  const ask = JSON.stringify({op: 'neighbourhood', nodeId: 'n1', hops: 1, direction: 'both', timings: true});
  for (let i = 0; i < 20; i++) {
    const read = session.text(ask);
    const patch = {nodes: [{id: `t${i}`, kind: 'service', label: 'T'}], edges: [{id: `te${i}`, kind: 'calls', source: 'n1', target: `t${i}`}]};
    assert.ok((await session.run({...write, patch})).ok);
    assert.ok(!(await read).includes(`"t${i}"`), 'the read must not see the write sent after it');
  }
});

test('with a revision budget a read naming a kept revision is answered from it, not refused', {skip}, async () => {
  const engine = loadNativeEngine();
  engine.setRevisionBudget({count: 4});
  const session = await open(engine, 2000);
  const first = JSON.parse(await session.text(JSON.stringify({op: 'exportRows', limit: 5})));
  const ask = JSON.stringify({op: 'exportRows', limit: 5, expectedRevision: first.revision});
  const serial = await session.text(ask);
  assert.ok((await session.run(write)).ok);
  const named = session.text(ask);
  assert.ok((await session.run({...write, patch: {nodes: [{id: 'extra2', kind: 'service', label: 'E'}], edges: []}})).ok);
  assert.equal(await named, serial, 'answered from the kept revision, byte for byte');
  assert.equal(await session.text(ask), serial, 'still, after the writes');
});

test('stress: reads (pinned or not, some cancelled) mixed with writes always settle', {skip, timeout: 60000}, async () => {
  const engine = loadNativeEngine();
  const session = await open(engine, 300);
  const kinds = [
    {op: 'exportRows', limit: 20},
    {op: 'neighbourhood', nodeId: 'n1', hops: 1, direction: 'both'},
    {op: 'neighbourhood', nodeId: 'n1', hops: 1, direction: 'both', timings: true},
    {op: 'query', query: 'MATCH (a)-[:calls]->(b) RETURN count(b) AS n'},
  ];
  const pending = [];
  for (let i = 0; i < 150; i++) {
    const ask = JSON.stringify(kinds[i % kinds.length]);
    if (i % 7 === 0) {
      const abort = new AbortController();
      pending.push(session.text(ask, {signal: abort.signal}));
      abort.abort();
    } else {
      pending.push(session.text(ask));
    }
    if (i % 3 === 0) {
      const patch = {nodes: [{id: `s${i}`, kind: 'service', label: 'S'}], edges: [{id: `se${i}`, kind: 'calls', source: 'n1', target: `s${i}`}]};
      assert.ok((await session.run({...write, patch})).ok);
    }
  }
  await Promise.all(pending);
  assert.ok((await session.run({op: 'exportRows', limit: 10})).ok);
});
