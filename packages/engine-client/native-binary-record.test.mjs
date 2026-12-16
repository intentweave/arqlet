// A binary snapshot record (provisional, #902): the engine client finds the framed call of a native session (`framed`) as it
// finds the one of a WASM session (`runFramed`), so a record made with `createSnapshotRecord(..., {binary: true})` loads with
// `loadSnapshot` on the native engine, and answers as it does on the WASM engine. node --test native-binary-record.test.mjs
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {createSession} from './session.js';
import {createSnapshotRecord} from './snapshot-record.js';
import {createSourceCache} from './source-cache.js';
import {loadEngine, nativeAvailable} from '../node/index.js';

const wasm = [new URL('./arqlet.wasm', import.meta.url), new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url)].find(u => existsSync(u));
const skip = !wasm || !nativeAvailable();
const wasmEngine = skip ? null : await createEngine(readFileSync(wasm));
const nativeEngine = skip ? null : await loadEngine({engine: 'native'});

const graph = {
  nodes: [
    {id: 'root', kind: 'dir', label: 'root'},
    ...Array.from({length: 12}, (_, i) => ({id: `n${i}`, kind: 'fn', label: `n${i}`, parentId: 'root'})),
  ],
  edges: Array.from({length: 12}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `n${i}`, target: `n${(i + 1) % 12}`})),
};

const recordOf = async engine => {
  const session = createSession(engine, {resident: true});
  assert.equal((await session.import(graph, {limit: 50})).ok, true);
  const record = await createSnapshotRecord(session, {revision: 1, limit: 50, binary: true});
  await session.close();
  return record;
};

const loaded = async (engine, record) => {
  const stored = new Map([['a', record]]);
  const source = {
    latestRevision: async () => 1,
    loadRevision: async () => { throw Error('the graph must not be read again'); },
    loadSnapshot: async id => stored.get(id) ?? null,
  };
  const cache = createSourceCache({source, engine, importLimit: 50});
  const answer = await cache.use('a', async (s, info) => ({info, scene: JSON.stringify(await s.scene()), snapshot: JSON.stringify(await s.exportSnapshot())}), {refresh: 'never'});
  assert.deepEqual(cache.stats().snapshots.rejected, {});
  await cache.close();
  return answer;
};

test('a binary record is made and loaded on the native engine, answering as the WASM engine does', {skip}, async () => {
  const record = await recordOf(nativeEngine);
  assert.ok(record.binary instanceof Uint8Array);
  const onNative = await loaded(nativeEngine, record);
  assert.equal(onNative.info.how, 'snapshot');
  assert.deepEqual(onNative, await loaded(wasmEngine, await recordOf(wasmEngine)));
  assert.deepEqual(await loaded(wasmEngine, record), onNative);
});
