// Streamed snapshot records (provisional, #1133): `createSnapshotRecord(session, {binary: true, chunkBytes})` gives the file as an async
// iterable of chunks and `loadSnapshot` may give one back; the bytes equal the one-buffer form, on the WASM engine and on the native
// one, and a cut or wrong stream is refused with a message and never loaded half. node --test snapshot-chunks.test.mjs
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {createSession} from './session.js';
import {createSnapshotRecord} from './snapshot-record.js';
import {createSourceCache} from './source-cache.js';
import {loadEngine, nativeAvailable} from '../node/index.js';

const wasm = [new URL('./arqlet.wasm', import.meta.url), new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url)].find(u => existsSync(u));
// The WASM engine is required in CI; the native module is optional here (the engine-client tests run before it is built in CI),
// and its cases run where it is present (`packages/node` tests run this file again once it is).
if (!wasm && process.env.CI) throw Error('needs the WASM engine');
const engines = {
  ...(wasm ? {wasm: await createEngine(readFileSync(wasm))} : {}),
  ...(wasm && nativeAvailable() ? {native: await loadEngine({engine: 'native'})} : {}),
};
const skip = !engines.wasm;

const graph = {
  nodes: [
    {id: 'root', kind: 'dir', label: 'root'},
    ...Array.from({length: 40}, (_, i) => ({id: `n${i}`, kind: 'fn', label: `Ärger ${i} é€`, parentId: 'root'})),
  ],
  edges: [
    ...Array.from({length: 40}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `n${i}`, target: `n${(i + 1) % 40}`})),
    {id: 'loop', kind: 'calls', source: 'n1', target: 'n1'},
    {id: 'p1', kind: 'uses', source: 'n0', target: 'n2'},
    {id: 'p2', kind: 'uses', source: 'n0', target: 'n2'},
  ],
};
const started = async engine => {
  const session = createSession(engine, {resident: true});
  assert.equal((await session.import(graph, {limit: 100})).ok, true);
  return session;
};
const read = async chunks => {
  const parts = [];
  for await (const chunk of chunks) parts.push(Buffer.from(chunk));
  return parts;
};
const rechunk = async function* (bytes, size) {
  for (let at = 0; at < bytes.length; at += size) yield bytes.subarray(at, at + size);
};

for (const kind of ['wasm', 'native']) {
  const engine = engines[kind];
  const skip = !engine;

  test(`${kind}: the chunks of a record are the bytes of the one-buffer record, for any chunk size`, {skip}, async () => {
    const session = await started(engine);
    const whole = (await createSnapshotRecord(session, {revision: 1, limit: 100, binary: true})).binary;
    // One byte per chunk puts a boundary inside every section of the file.
    for (const chunkBytes of [1, 7, 997, 65536, whole.length + 1]) {
      const record = await createSnapshotRecord(session, {revision: 1, limit: 100, binary: true, chunkBytes});
      assert.equal(typeof record.binary[Symbol.asyncIterator], 'function');
      assert.equal(record.size, whole.length);
      assert.equal(record.digest, (await createSnapshotRecord(session, {revision: 1, binary: true})).digest);
      const parts = await read(record.binary);
      assert.ok(parts.every(p => p.length >= 1 && p.length <= chunkBytes));
      assert.ok(Buffer.concat(parts).equals(Buffer.from(whole)), `chunkBytes ${chunkBytes}`);
    }
    // Not read to its end: closed, and another export still works.
    const early = await createSnapshotRecord(session, {revision: 1, limit: 100, binary: true, chunkBytes: 50});
    for await (const _ of early.binary) break;
    early.close();
    assert.equal((await createSnapshotRecord(session, {revision: 1, binary: true, chunkBytes: 50})).size, whole.length);
    await assert.rejects(createSnapshotRecord(session, {revision: 1, chunkBytes: 5}), /binary/);
    await session.close();
  });

  test(`${kind}: a record in chunks loads with loadSnapshot and answers as the one-buffer record`, {skip}, async () => {
    const session = await started(engine);
    const whole = (await createSnapshotRecord(session, {revision: 1, limit: 100, binary: true})).binary;
    await session.close();
    const use = async binary => {
      const source = {
        latestRevision: async () => 1,
        loadRevision: async () => { throw Error('the graph must not be read again'); },
        loadSnapshot: async () => ({revision: 1, limit: 100, binary}),
      };
      const cache = createSourceCache({source, engine, importLimit: 100});
      const answer = await cache.use('a', async (s, info) => ({how: info.how, scene: JSON.stringify(await s.scene()), snapshot: JSON.stringify(await s.exportSnapshot())}), {refresh: 'never'});
      assert.deepEqual(cache.stats().snapshots.rejected, {});
      await cache.close();
      return answer;
    };
    const expected = await use(whole);
    assert.equal(expected.how, 'snapshot');
    for (const size of [1, 4096, whole.length]) assert.deepEqual(await use(rechunk(whole, size)), expected, `chunks of ${size}`);
    assert.deepEqual(await use([whole.subarray(0, 100), whole.subarray(100)]), expected, 'a sync iterable');
    // A record made in chunks on this engine loads on the other one (where both are present).
    const other = engines[kind === 'wasm' ? 'native' : 'wasm'];
    if (!other) return;
    const made = await started(other);
    const record = await createSnapshotRecord(made, {revision: 1, limit: 100, binary: true, chunkBytes: 3000});
    assert.deepEqual(await use(record.binary), expected);
    await made.close();
  });

  test(`${kind}: a cut or wrong stream is refused with a message and never loaded half`, {skip}, async () => {
    const session = await started(engine);
    const whole = Buffer.from((await createSnapshotRecord(session, {revision: 1, limit: 100, binary: true})).binary);
    await session.close();
    const flipped = Buffer.from(whole);
    flipped[Math.floor(whole.length / 2)] ^= 0x40;
    const streams = {
      cut: rechunk(whole.subarray(0, whole.length - 9), 512),
      empty: rechunk(Buffer.alloc(0), 512),
      garbage: rechunk(Buffer.alloc(300, 7), 50),
      flipped: rechunk(flipped, 512),
      notBytes: (async function* () { yield whole.subarray(0, 100); yield 'text'; })(),
    };
    for (const [name, stream] of Object.entries(streams)) {
      // Through the session: the message of the refusal, and the session as it was.
      const target = await started(engine);
      const before = await target.exportSnapshot();
      const refused = await target.restoreBinary(stream);
      assert.equal(refused.ok, false, name);
      assert.match(refused.error, /badBinary|not a Uint8Array/, `${name}: ${refused.error}`);
      assert.deepEqual(await target.exportSnapshot(), before, name);
      await target.close();
    }
    // Through the cache: not loaded, imported instead.
    const source = {
      latestRevision: async () => 1,
      loadRevision: async () => ({revision: 1, graph}),
      loadSnapshot: async () => ({revision: 1, limit: 100, binary: rechunk(whole.subarray(0, whole.length - 9), 512)}),
    };
    const cache = createSourceCache({source, engine, importLimit: 100});
    const how = await cache.use('a', async (s, info) => info.how, {refresh: 'never'});
    assert.notEqual(how, 'snapshot');
    assert.equal(cache.stats().snapshots.rejected.invalid, 1);
    await cache.close();
  });
}

test('a streamed record is gathered for a session with recovery', {skip}, async () => {
  const session = await started(engines.wasm);
  const record = await createSnapshotRecord(session, {revision: 1, limit: 100, binary: true, chunkBytes: 2000});
  const target = createSession(engines.wasm, {resident: true, recovery: true});
  assert.equal((await target.restoreBinary(record.binary)).ok, true);
  assert.deepEqual(await target.exportSnapshot(), await session.exportSnapshot());
  await target.close();
  await session.close();
});
