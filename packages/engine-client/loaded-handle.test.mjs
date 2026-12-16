// A session wrapper over a handle that was loaded outside it (provisional, #903): `batch` and `diff` answer as the raw requests on
// the same handle do, not "Nothing imported yet." (the wrapper did not see the load). node --test loaded-handle.test.mjs
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {createSession} from './session.js';
import {createSnapshotRecord} from './snapshot-record.js';

const wasm = [new URL('./arqlet.wasm', import.meta.url), new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url)].find(u => existsSync(u));
const skip = !wasm;
const engine = skip ? null : await createEngine(readFileSync(wasm));

const graph = {
  nodes: [
    {id: 'root', kind: 'dir', label: 'root'},
    ...Array.from({length: 8}, (_, i) => ({id: `n${i}`, kind: 'fn', label: `n${i}`, parentId: 'root'})),
  ],
  edges: Array.from({length: 8}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `n${i}`, target: `n${(i + 1) % 8}`})),
};
const newer = {nodes: [...graph.nodes, {id: 'n8', kind: 'fn', label: 'n8', parentId: 'root'}], edges: [...graph.edges, {id: 'e8', kind: 'calls', source: 'n8', target: 'n0'}]};
const added = {nodes: [{id: 'n9', kind: 'fn', label: 'n9', parentId: 'root'}], edges: [{id: 'e9', kind: 'calls', source: 'n9', target: 'n1'}]};

const record = async () => {
  const writer = createSession(engine, {resident: true});
  assert.equal((await writer.import(graph, {limit: 50})).ok, true);
  const made = await createSnapshotRecord(writer, {revision: 1, limit: 50, binary: true});
  await writer.close();
  return made.binary;
};
// A handle loaded from the file by a raw request, as a host does that holds the engine session itself.
const loadedHandle = async file => {
  const handle = engine.openSession();
  const loaded = handle.runFramed({op: 'load', bytes: true, scene: false}, file);
  assert.equal(loaded.answer.ok, true, JSON.stringify(loaded.answer));
  return handle;
};
const wrapped = handle => createSession(Object.assign(() => { throw Error('resident only'); }, {openSession: () => handle}), {resident: true});
const answerOf = ({ok, error, patch, applied, revision, nodes, edges}) => ({ok, error, patch, applied, revision, nodes, edges});

test('batch and diff through the wrapper answer as the raw requests on a loaded handle do', {skip}, async () => {
  const file = await record();
  const raw = await loadedHandle(file);
  const through = wrapped(await loadedHandle(file));

  assert.deepEqual(answerOf(await through.diff(newer)), answerOf(raw.run({op: 'diff', graph: newer, apply: false})));
  assert.equal((await through.diff(newer)).ok, true);

  const begun = await through.batch.begin();
  assert.deepEqual(begun, raw.run({op: 'batch', action: 'begin'}));
  assert.equal(begun.ok, true, JSON.stringify(begun));
  assert.deepEqual(await through.batch.write({patch: added}), raw.run({op: 'batch', action: 'write', patch: added}));
  const committed = await through.batch.commit({scene: false});
  const rawCommitted = raw.run({op: 'batch', action: 'commit', scene: false});
  assert.equal(committed.ok, true, JSON.stringify(committed));
  assert.equal(committed.snapshot.revision, rawCommitted.revision);
  assert.deepEqual(answerOf(await through.diff(newer)), answerOf(raw.run({op: 'diff', graph: newer, apply: false})));
  await through.close();
  raw.close();
});
