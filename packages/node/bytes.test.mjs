// Provisional (#614, ADR 0030 addendum): the `Buffer` entry points of the native module (`run.bytes`, `session.bytes`): the same
// requests and answers as the string calls, as UTF-8 bytes, so that they can pass V8's string limit. The cases here are small and
// always on; the cases above 512 MiB are `bytes-big.test.mjs` (opt-in).
import test from 'node:test';
import assert from 'node:assert/strict';
import {existsSync} from 'node:fs';
import {loadEngine, nativeAvailable, nativeLoadError} from './index.js';

const native = nativeAvailable();
if (!native && (process.env.CI || process.env.ARQLET_REQUIRE_NATIVE)) throw nativeLoadError();
const skip = !native && 'no native module';

const graph = n => ({
  nodes: Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'fn', label: `n${i} é€😀`})),
  edges: Array.from({length: n - 1}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `n${i}`, target: `n${i + 1}`})),
});
const importRequest = {op: 'import', graph: graph(20), limit: 100, scene: false};
const asBytes = value => Buffer.from(JSON.stringify(value));

test('session.bytes answers the bytes of session.text', {skip}, async () => {
  const run = await loadEngine({engine: 'native'});
  const a = await run.openSession();
  const b = await run.openSession();
  const viaText = await a.text(JSON.stringify(importRequest));
  const viaBytes = await b.bytes(asBytes(importRequest));
  assert.ok(Buffer.isBuffer(viaBytes));
  assert.equal(viaBytes.toString('utf8'), viaText);
  const exportText = await a.text('{"op":"export"}');
  const exportBytes = await b.bytes(new Uint8Array(Buffer.from('{"op":"export"}')));
  assert.equal(exportBytes.toString('utf8'), exportText);
  // The snapshot loads through bytes into a third session and exports the same.
  const c = await run.openSession();
  const snapshot = JSON.parse(exportText).snapshot;
  const loaded = await c.bytes(asBytes({op: 'load', snapshot}));
  assert.equal(JSON.parse(loaded).ok, true);
  assert.equal((await c.bytes(Buffer.from('{"op":"export"}'))).toString('utf8'), exportText);
  for (const s of [a, b, c]) await s.close();
});

test('run.bytes answers the bytes of run.text (stateless dispatch)', {skip}, async () => {
  const run = await loadEngine({engine: 'native'});
  const text = await run.text(JSON.stringify(importRequest));
  const bytes = await run.bytes(asBytes(importRequest));
  assert.equal(bytes.toString('utf8'), text);
});

test('bytes calls keep the order of a session with string calls', {skip}, async () => {
  const run = await loadEngine({engine: 'native'});
  const s = await run.openSession();
  const first = s.bytes(asBytes(importRequest));
  const second = s.text('{"op":"export"}');
  assert.equal(JSON.parse(await first).ok, true);
  assert.equal(JSON.parse(await second).ok, true);
  await s.close();
});

test('bytes that are not UTF-8 or not JSON answer an error, not a crash', {skip}, async () => {
  const run = await loadEngine({engine: 'native'});
  const s = await run.openSession();
  const notUtf8 = JSON.parse(await s.bytes(Buffer.from([0x7b, 0xff, 0xfe, 0x7d])));
  assert.equal(notUtf8.ok, false);
  assert.match(notUtf8.error, /UTF-8/);
  const notJson = JSON.parse(await s.bytes(Buffer.from('nonsense')));
  assert.equal(notJson.ok, false);
  assert.equal(JSON.parse(await s.bytes(asBytes(importRequest))).ok, true);
  await s.close();
  assert.throws(() => run.bytes('a string'), /Buffer|Uint8Array/);
});

test('bytes refuses a SharedArrayBuffer-backed request', {skip}, async () => {
  const run = await loadEngine({engine: 'native'});
  const session = await run.openSession();
  const shared = new Uint8Array(new SharedArrayBuffer(2));
  assert.throws(() => run.bytes(shared), TypeError);
  assert.throws(() => session.bytes(shared), TypeError);
  await session.close();
});

const wasmBuilt = existsSync(new URL('../engine-client/arqlet.wasm', import.meta.url));
test('the WASM fallback has bytes, through a string', {skip: !wasmBuilt && 'WASM engine not built (apps/playground/build.sh)'}, async () => {
  const run = await loadEngine({engine: 'wasm'});
  const request = asBytes({op: 'import', graph: graph(5), limit: 100, scene: false});
  const viaBytes = await run.bytes(request);
  assert.equal(JSON.parse(viaBytes.toString('utf8')).ok, true);
  if (run.openSession) {
    const session = run.openSession();
    const answer = await session.bytes(request);
    assert.equal(JSON.parse(answer.toString('utf8')).ok, true);
    session.close();
  }
});
