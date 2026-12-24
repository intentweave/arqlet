// #1081 (provisional): the `memory` answer of the native Node module against `layout-command --sessions` right after a stretch of
// deferred writes. A plain session of `layout-command` always edits in place; a session of the module writes in place only when it
// was opened with `writes: 'inPlace'` (the default `copy` builds beside the published revision, so that readers never wait, and holds
// the chunked form of the lists, the content's id tables and no patch cache). The two answers are the same where the state is the same,
// and the module's answer says which write mode its parts describe (`writes`).
import test from 'node:test';
import assert from 'node:assert/strict';
import {existsSync} from 'node:fs';
import {execFileSync} from 'node:child_process';
import {join} from 'node:path';
import {loadEngine, nativeAvailable} from './index.js';

const root = join(import.meta.dirname, '../..');
const command = ['fast', 'release', 'debug'].map(p => join(root, 'target', p, 'layout-command')).find(existsSync);
const skip = !nativeAvailable() ? 'no native module' : !command && 'no layout-command build in target/';

const script = [
  {op: 'import', graph: {
    nodes: ['fa', 'fb', 'fc'].map(id => ({id, kind: 'fn', label: id, parentId: null})),
    edges: [{id: 'fe1', kind: 'calls', source: 'fa', target: 'fb'}, {id: 'fe2', kind: 'calls', source: 'fb', target: 'fc'}],
  }, limit: 100, scene: false, options: {levelOfDetail: {depth: 1}}},
  {op: 'patch', layout: 'now', scene: false, patch: {nodes: [{id: 'fwarm', kind: 'fn', label: 'warm', parentId: 'fa'}]}},
  ...Array.from({length: 7}, (_, k) => ({op: 'patch', layout: 'defer', scene: false, patch: {
    nodes: [{id: `fn${k}`, kind: 'fn', label: `n${k}`, parentId: k % 2 ? 'fb' : 'fa'}],
    edges: [{id: `fx${k}`, kind: 'calls', source: `fn${k}`, target: k ? `fn${k - 1}` : 'fc'}, {id: `fs${k}`, kind: 'calls', source: `fn${k}`, target: `fn${k}`}]}})),
  {op: 'patch', layout: 'defer', scene: false, patch: {removeEdges: ['fx3']}},
  {op: 'patch', layout: 'defer', scene: false, patch: {removeNodes: ['fn5']}},
];

// What belongs to the adapter or to the host's write mode, not to the session's state.
const portable = answer => {
  const {heapBytes, heapPeakBytes, writes, ...rest} = answer;
  return rest;
};

async function nodeMemory(options) {
  const run = await loadEngine({engine: 'native'});
  const session = await run.openSession(options);
  try {
    for (const request of script) assert.equal((await session.run(request)).ok, true, JSON.stringify(request));
    return await session.run({op: 'memory'});
  } finally {
    await session.close();
  }
}

function commandMemory() {
  const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request})), {session: 1, request: {op: 'memory'}}];
  const out = execFileSync(command, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30});
  return JSON.parse(out.toString().trim().split('\n').at(-1));
}

test('memory after in-place deferred writes: a session opened with writes inPlace answers what layout-command answers', {skip}, async () => {
  const mine = await nodeMemory({writes: 'inPlace'});
  assert.equal(mine.writes, 'inPlace');
  assert.deepEqual(portable(mine), commandMemory());
});

test('memory after deferred writes: the default (copy) session says it holds the form of its write mode', {skip}, async () => {
  const mine = await nodeMemory();
  assert.equal(mine.writes, 'copy');
  // The cause of #1081: the copy path holds the whole graph as chunks and no patch cache; layout-command's session edits in place.
  const other = commandMemory();
  assert.ok(mine.parts.fullGraph > 0 && other.parts.fullGraph === undefined, JSON.stringify(mine.parts));
  assert.ok(mine.parts.patchCache === undefined && other.parts.patchCache > 0, JSON.stringify(mine.parts));
  assert.deepEqual(mine.nodes, other.nodes);
  assert.deepEqual(mine.pendingPatches, other.pendingPatches);
});

// #528: reads (`details`, `intent`, `payload`, `content`) before a deferred write. The reads leave the content's id tables and its
// count of unknown ids holding the source graph by a `Weak`; the module's store asked whether the writer was unshared before the
// write let go of them, so it copied where layout-command wrote in place.
const readsThenWrites = [
  {op: 'import', graph: {
    nodes: ['ra', 'rb', 'rc'].map(id => ({id, kind: 'fn', label: id, parentId: null})),
    edges: [{id: 're1', kind: 'calls', source: 'ra', target: 'rb'}, {id: 're2', kind: 'calls', source: 'rb', target: 'rc'}],
  }, limit: 100, scene: false, options: {levelOfDetail: {depth: 1}}},
  {op: 'patch', layout: 'now', scene: false, patch: {nodes: [{id: 'rwarm', kind: 'fn', label: 'warm', parentId: 'ra'}]}},
  {op: 'details', nodeId: 'ra'},
  {op: 'intent', set: {nodes: {ra: {role: 'entry'}}}},
  {op: 'patch', layout: 'defer', scene: false, patch: {nodes: [{id: 'rn0', kind: 'fn', label: 'n0', parentId: 'rb'}]}},
  {op: 'payload', set: {nodes: {rb: {owner: 'bob'}}}},
  {op: 'patch', layout: 'defer', scene: false, patch: {nodes: [{id: 'rn1', kind: 'fn', label: 'n1', parentId: 'ra'}]}},
  {op: 'content', nodeId: 'rb'},
  {op: 'patch', layout: 'defer', scene: false, patch: {removeNodes: ['rn0']}},
];

test('memory after reads between deferred writes: an inPlace session writes in place as layout-command does', {skip}, async () => {
  const run = await loadEngine({engine: 'native'});
  const session = await run.openSession({writes: 'inPlace'});
  let mine;
  try {
    for (const request of readsThenWrites) await session.run(request);
    mine = await session.run({op: 'memory'});
  } finally {
    await session.close();
  }
  const lines = [{session: 'open'}, ...readsThenWrites.map(request => ({session: 1, request})), {session: 1, request: {op: 'memory'}}];
  const out = execFileSync(command, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30});
  assert.deepEqual(portable(mine), JSON.parse(out.toString().trim().split('\n').at(-1)));
});
