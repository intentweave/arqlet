// Provisional (ADR 0046, stage 1): the binary snapshot through the loader's `session.framed(request, bytes)`: `export` with
// `format: 'binary'` answers the file as a Buffer beside the JSON, `load` with `bytes: true` reads it. The native module and the WASM
// fallback write the same bytes, and a loaded file exports the JSON it came from.
import test from 'node:test';
import assert from 'node:assert/strict';
import {existsSync} from 'node:fs';
import {loadEngine, nativeAvailable, nativeBinding, nativeLoadError} from './index.js';

const native = nativeAvailable();
// The WASM engine as in `cache.test.mjs`: the engine-client copy, else the release build the platform workflows make.
const wasmUrl = [
  new URL('../engine-client/arqlet.wasm', import.meta.url),
  new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url),
].find((url) => existsSync(url));
if (!native && (process.env.CI || process.env.ARQLET_REQUIRE_NATIVE)) throw nativeLoadError();

const graph = n => ({
  nodes: [
    {id: 'root', kind: 'dir', label: 'root'},
    ...Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'fn', label: `n${i} é€😀`, parentId: 'root'})),
  ],
  edges: Array.from({length: n}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `n${i}`, target: `n${(i + 1) % n}`, ...(i % 3 ? {weight: i} : {})})),
});

async function roundTrip(engine) {
  const run = await loadEngine({engine, wasmUrl: engine === 'wasm' ? wasmUrl : undefined});
  const a = await run.openSession();
  const b = await run.openSession();
  assert.equal((await a.run({op: 'import', graph: graph(30), limit: 200, scene: false})).ok, true);
  const json = await a.run({op: 'export'});
  const {answer, bytes} = await a.framed({op: 'export', format: 'binary'});
  assert.equal(answer.ok, true);
  assert.equal(answer.bytes, true);
  assert.ok(bytes.length > 0 && bytes.length < JSON.stringify(json).length);
  const loaded = await b.framed({op: 'load', bytes: true, scene: false}, bytes);
  assert.equal(loaded.answer.ok, true, JSON.stringify(loaded.answer));
  assert.deepEqual(await b.run({op: 'export'}), json);
  assert.deepEqual(await b.run({op: 'scene'}), await a.run({op: 'scene'}));
  // One encoding: the restored session writes the same file.
  const again = await b.framed({op: 'export', format: 'binary'});
  assert.ok(Buffer.from(again.bytes).equals(Buffer.from(bytes)));
  // A refused file names its error and leaves the session as it was.
  const bad = Buffer.from(bytes);
  bad[bad.length - 100] ^= 1;
  const refused = await b.framed({op: 'load', bytes: true}, bad);
  assert.equal(refused.answer.ok, false);
  assert.equal(refused.answer.error, 'badBinary');
  assert.deepEqual(await b.run({op: 'export'}), json);
  assert.equal((await b.framed({op: 'scene'}, bytes)).answer.error, 'unexpectedBytes');
  await a.close();
  await b.close();
  return Buffer.from(bytes);
}

// Stage 2 (ADR 0046, provisional): the graph file (kind 1). `export` with format 'binary' and `graph` (an object: that graph as it
// is; true: the session's source graph) writes it, `import` with `bytes: true` reads it instead of `graph`.
async function graphFile(engine) {
  const run = await loadEngine({engine, wasmUrl: engine === 'wasm' ? wasmUrl : undefined});
  const a = await run.openSession();
  const b = await run.openSession();
  const g = graph(40);
  g.edges.push({id: 'open', kind: 'calls', source: 'n0', target: null});
  const request = {op: 'import', limit: 200, scene: false};
  const jsonAnswer = await a.run({...request, graph: g});
  assert.equal(jsonAnswer.ok, true);
  const {answer, bytes} = await b.framed({op: 'export', format: 'binary', graph: g});
  assert.equal(answer.ok, true);
  assert.ok(bytes.length < JSON.stringify(g).length);
  // The file imports to the answer, the export and the scene of the JSON import.
  const imported = await b.framed({...request, bytes: true}, bytes);
  assert.deepEqual(imported.answer, jsonAnswer);
  assert.deepEqual(await b.run({op: 'export'}), await a.run({op: 'export'}));
  assert.deepEqual(await b.run({op: 'scene'}), await a.run({op: 'scene'}));
  // A snapshot file is not a graph: refused, naming the kind; the session stays.
  const snapshot = await b.framed({op: 'export', format: 'binary'});
  const wrong = await b.framed({...request, bytes: true}, snapshot.bytes);
  assert.equal(wrong.answer.error, 'badBinary');
  assert.match(wrong.answer.reason, /kind 2 is a snapshot/);
  const bad = Buffer.from(bytes);
  bad[bad.length - 100] ^= 1;
  assert.equal((await b.framed({...request, bytes: true}, bad)).answer.error, 'badBinary');
  assert.deepEqual(await b.run({op: 'export'}), await a.run({op: 'export'}));
  await a.close();
  await b.close();
  return Buffer.from(bytes);
}

test('the native module writes and reads the graph file', {skip: !native && 'no native module'}, async () => {
  await graphFile('native');
});

test('the WASM engine writes and reads the graph file, the same bytes as the native module', {skip: wasmUrl ? false : 'no WASM engine built (packages/engine-client/arqlet.wasm or target/wasm32-unknown-unknown/release/arqlet_wasm.wasm)'}, async () => {
  const wasm = await graphFile('wasm');
  if (native) assert.ok((await graphFile('native')).equals(wasm));
});

test('the native module writes and reads the snapshot file', {skip: !native && 'no native module'}, async () => {
  await roundTrip('native');
});

test('the WASM engine writes and reads the snapshot file, the same bytes as the native module', {skip: wasmUrl ? false : 'no WASM engine built (packages/engine-client/arqlet.wasm or target/wasm32-unknown-unknown/release/arqlet_wasm.wasm)'}, async () => {
  const wasm = await roundTrip('wasm');
  if (native) assert.ok((await roundTrip('native')).equals(wasm));
});

test('framed rejects with a clear message when the engine build has no framed requests', {skip: !native && 'no native module'}, async () => {
  const {NativeEngine} = nativeBinding();
  const own = Object.getOwnPropertyDescriptor(NativeEngine.prototype, 'sessionRunFramed');
  assert.ok(own, 'the module has sessionRunFramed');
  delete NativeEngine.prototype.sessionRunFramed;
  try {
    const run = await loadEngine({engine: 'native'});
    const session = await run.openSession();
    await assert.rejects(session.framed({op: 'export', format: 'binary'}), {message: 'this engine build has no framed requests'});
    await session.close();
  } finally {
    Object.defineProperty(NativeEngine.prototype, 'sessionRunFramed', own);
  }
});
