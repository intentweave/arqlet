// Provisional (#911): the binary record in chunks, in both directions, on the native engine and on the WASM engine of the same
// loader. The chunks are the bytes of the file that `framed` answers; a session loaded from chunks answers as one loaded from the
// whole file; a record loaded on one engine from the chunks of the other answers the same; a refusal ends the load and names why.
import test from 'node:test';
import assert from 'node:assert/strict';
import {existsSync} from 'node:fs';
import {loadEngine, nativeAvailable, nativeLoadError} from './index.js';

const native = nativeAvailable();
if (!native && (process.env.CI || process.env.ARQLET_REQUIRE_NATIVE)) throw nativeLoadError();
const wasmUrl = [new URL('../engine-client/arqlet.wasm', import.meta.url), new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url)].find(u => existsSync(u));
const skip = !native || !wasmUrl ? 'needs the native module and the WASM engine' : false;
if (skip && process.env.CI) throw Error(skip);

const graph = {
  nodes: [
    {id: 'root', kind: 'dir', label: 'root'},
    ...Array.from({length: 300}, (_, i) => ({id: `n${i}`, kind: 'fn', label: `Ärger ${i} é€`, parentId: i % 3 ? `n${i - (i % 3)}` : 'root'})),
  ],
  edges: [
    ...Array.from({length: 300}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `n${i}`, target: `n${(i + 1) % 300}`})),
    {id: 'loop', kind: 'calls', source: 'n1', target: 'n1', weight: 3},
    {id: 'p1', kind: 'uses', source: 'n0', target: 'n2'},
    {id: 'p2', kind: 'uses', source: 'n0', target: 'n2', weight: 2},
  ],
};

const engines = skip ? {} : {native: await loadEngine({engine: 'native'}), wasm: await loadEngine({engine: 'wasm', wasmUrl})};
const imported = async engine => {
  const session = await engine.openSession();
  const answer = await session.run({op: 'import', graph, limit: 500, scene: false});
  assert.equal(answer.ok, true, JSON.stringify(answer));
  return session;
};
const exportRequest = {op: 'export', format: 'binary'};
const loadRequest = {op: 'load', bytes: true, scene: false};
const read = async chunks => {
  const pieces = [];
  for await (const chunk of chunks) pieces.push(Buffer.from(chunk));
  return pieces;
};
const feedAll = async (loading, bytes, size) => {
  for (let at = 0; at < bytes.length; at += size) {
    const answer = await loading.feed(bytes.subarray(at, at + size));
    if (!answer.ok) return answer;
  }
  return {ok: true};
};

for (const kind of ['native', 'wasm']) {
  test(`${kind}: the chunks of an export are the bytes of the file`, {skip}, async () => {
    const session = await imported(engines[kind]);
    const whole = (await session.framed(exportRequest)).bytes;
    for (const chunkBytes of [1000, 4096, whole.length + 1]) {
      const opened = await session.exportChunks(exportRequest, {chunkBytes});
      assert.equal(opened.answer.ok, true, JSON.stringify(opened.answer));
      assert.equal(opened.size, whole.length);
      const pieces = await read(opened.chunks);
      assert.ok(pieces.every(p => p.length >= 1 && p.length <= chunkBytes));
      assert.ok(Buffer.concat(pieces).equals(Buffer.from(whole)), `chunk ${chunkBytes}`);
    }
    // Leaving the loop early frees the export; another one still works.
    const early = await session.exportChunks(exportRequest, {chunkBytes: 500});
    for await (const _ of early.chunks) break;
    const again = Buffer.concat(await read((await session.exportChunks(exportRequest)).chunks));
    assert.ok(again.equals(Buffer.from(whole)));
    // A request that is not an export of the snapshot file has nothing to read.
    const none = await session.exportChunks({op: 'export'});
    assert.equal(none.answer.ok, true);
    assert.equal(none.chunks, undefined);
    await session.close();
  });

  test(`${kind}: a session loaded from chunks answers as the one it was made from`, {skip}, async () => {
    const session = await imported(engines[kind]);
    const whole = Buffer.from((await session.framed(exportRequest)).bytes);
    const expected = await session.run({op: 'export'});
    for (const size of [64, 997, 65536, whole.length]) {
      const target = await engines[kind].openSession();
      const loading = target.loadChunks(loadRequest);
      assert.deepEqual(await feedAll(loading, whole, size), {ok: true}, `chunk ${size}`);
      const answer = await loading.finish();
      assert.equal(answer.ok, true, JSON.stringify(answer));
      assert.deepEqual(await target.run({op: 'export'}), expected, `chunk ${size}`);
      await target.close();
    }
    await session.close();
  });

  test(`${kind}: a record refused is refused with its error, and the session is as it was`, {skip}, async () => {
    const session = await imported(engines[kind]);
    const whole = Buffer.from((await session.framed(exportRequest)).bytes);
    const target = await imported(engines[kind]);
    const before = await target.run({op: 'export'});
    // Cut short: refused at the end.
    let loading = target.loadChunks(loadRequest);
    assert.deepEqual(await feedAll(loading, whole.subarray(0, whole.length - 9), 4096), {ok: true});
    assert.equal((await loading.finish()).error, 'badBinary');
    // Not a record at all: refused as soon as the header is in.
    loading = target.loadChunks(loadRequest);
    const answer = await feedAll(loading, Buffer.alloc(200, 7), 50);
    assert.equal(answer.error, 'badBinary', JSON.stringify(answer));
    // A flipped byte of a section.
    const damaged = Buffer.from(whole);
    damaged[Math.floor(whole.length / 2)] ^= 0x40;
    loading = target.loadChunks(loadRequest);
    const flipped = await feedAll(loading, damaged, 4096);
    const refused = flipped.ok ? await loading.finish() : flipped;
    assert.equal(refused.error, 'badBinary', JSON.stringify(refused));
    // The limit of the request applies to the header.
    loading = target.loadChunks({...loadRequest, maxFileBytes: 100});
    assert.equal((await feedAll(loading, whole, 4096)).error, 'tooLarge');
    // A loader that is not finished can be ended.
    loading = target.loadChunks(loadRequest);
    await feedAll(loading, whole.subarray(0, 100), 100);
    loading.abort();
    assert.deepEqual(await target.run({op: 'export'}), before);
    await session.close();
    await target.close();
  });
}

test('a record in chunks loads on the other engine and answers the same', {skip}, async () => {
  for (const [from, to] of [['native', 'wasm'], ['wasm', 'native']]) {
    const session = await imported(engines[from]);
    const expected = await session.run({op: 'export'});
    const pieces = await read((await session.exportChunks(exportRequest, {chunkBytes: 2048})).chunks);
    const target = await engines[to].openSession();
    const loading = target.loadChunks(loadRequest);
    for (const piece of pieces) assert.equal((await loading.feed(piece)).ok, true);
    assert.equal((await loading.finish()).ok, true);
    assert.deepEqual(await target.run({op: 'export'}), expected, `${from} to ${to}`);
    await session.close();
    await target.close();
  }
});
