// Provisional (#788, step 1): acceptance tests of "writes do not wait for reads pinned to a revision". Today the loader holds a
// write until every read in flight has finished (`orderedCalls`), and a read pins its revision only when a read thread starts it
// (`EngineSession::current` inside `session_read`), so a read waiting for a slot of `ARQLET_HEAVY_READS` has pinned nothing yet.
// These are skipped until the loader pins a read's revision when it is sent and lets a write pass the reads before it
// Plan: (1) `sessionRead` takes `Session::current()` on the calling thread (an `Arc` clone) and the read job answers from that
// revision; when a write builds in place (`p.building`) the loader falls back to today's wait. (2) The shared path's fallbacks
// that build on the writer (`prepare_read`, the exclusive way) cannot serve an older revision: such a read must build the cache
// into its own revision (`prepare_read_shared`) or be refused explicitly as superseded, never answered from the newer state.
// (3) `orderedCalls` lets a write pass reads that have pinned; the revisions held are counted in `memory` and bounded by the
// session's revision budget (a read over it waits). (4) Flip `pinned` below. Needs the native module.
import test from 'node:test';
import assert from 'node:assert/strict';
import {loadNativeEngine, nativeAvailable} from './index.js';

const pinned = false;
const skip = !nativeAvailable() ? 'no native module' : (pinned ? false : 'step 1 of #788 is not built: a write still waits for the reads before it');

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
  const serial = await open(engine, 20000);
  const expected = await serial.text(JSON.stringify(SLOW));
  const session = await open(engine, 20000);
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
  const late = JSON.parse(await session.text(JSON.stringify({op: 'exportRows', limit: 100000})));
  assert.ok(JSON.stringify(late).includes('extra'));
  const stale = JSON.parse(await session.text(JSON.stringify({op: 'exportRows', limit: 50, expectedRevision: revision})));
  assert.equal(stale.ok, false);
  assert.match(stale.error, /revision/i);
});

test('revisions held by readers stay within the revision budget and are counted in memory', {skip}, async () => {
  const engine = loadNativeEngine();
  const session = await open(engine, 20000);
  const base = (await session.run({op: 'memory'})).heapBytes;
  const held = Array.from({length: 4}, () => session.text(JSON.stringify(SLOW)));
  for (let i = 0; i < 6; i++) {
    const patch = {...write, patch: {nodes: [{id: `x${i}`, kind: 'service', label: 'X'}], edges: []}};
    assert.ok((await session.run(patch)).ok);
  }
  const during = await session.run({op: 'memory'});
  assert.ok(during.heapBytes >= base, 'held revisions are in the count');
  assert.ok(during.revisionsHeld <= 5, 'bounded by the revision budget (the field name is provisional)');
  await Promise.all(held);
});
