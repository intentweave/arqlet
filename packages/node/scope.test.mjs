// Provisional (#448, ADR 0043): the typed scope methods of a session over the native module and over the WASM fallback of
// `loadEngine`, with the reference adapter (`referenceBlocks`) as the host's `loadBlocks`. Both must answer the same.
// The native cases need the native module (see index.test.mjs).
import test from 'node:test';
import {existsSync} from 'node:fs';
import {join} from 'node:path';
import assert from 'node:assert/strict';
import {loadEngine, nativeAvailable, nativeLoadError} from './index.js';
import {createSession} from '@arqlet/engine-client/session.js';

const native = nativeAvailable();
if (!native && (process.env.CI || process.env.ARQLET_REQUIRE_NATIVE)) throw nativeLoadError();
// The WASM fallback needs the engine-client's WASM build (`apps/playground/build.sh` copies it); without it the cases skip,
// as in index.test.mjs.
const skipWasm = existsSync(join(import.meta.dirname, '../engine-client/arqlet.wasm')) ? false : 'no WASM build in packages/engine-client/';

const ids = ['a', 'b', 'c', 'd', 'e', 'f'];
const graph = {
  nodes: ids.map(id => ({id, kind: 'fn', label: id})),
  edges: [['a', 'b'], ['b', 'c'], ['c', 'd'], ['d', 'e'], ['e', 'f'], ['c', 'c'], ['b', 'c']].map(([source, target], i) =>
    ({id: `e${i}`, kind: 'calls', source, target})),
};
const revision = 3;
const scope = {kind: 'neighbourhood', anchors: ['c'], hops: 1};
const options = {appearance: {openEnds: 'all'}};

// Opens the scope, reads it, expands it twice; everything the host sees, for comparison across engines.
async function flow(engine) {
  const session = createSession(engine);
  try {
    const loadBlocks = demand => engine({op: 'referenceBlocks', graph, revision, demands: demand.blocks});
    const opened = await session.openScopeWith(scope, loadBlocks, {revision, options});
    const out = {opened: {...opened, snapshot: undefined}, scene: (await session.scene()).stubs, find: (await session.find('b')).completeness};
    const grown = await session.expandScopeWith({}, loadBlocks, {revision});
    out.grown = {...grown, snapshot: undefined};
    out.nodes = (await session.scene()).nodes.map(n => n.id).sort();
    out.last = (await session.expandScopeWith({moreHops: 3}, loadBlocks, {revision})).completeness;
    return out;
  } finally {
    await session.close?.();
  }
}

test('scope methods on the WASM fallback open, read and expand', {skip: skipWasm}, async () => {
  const engine = await loadEngine({engine: 'wasm'});
  assert.equal(engine.kind, 'wasm');
  const out = await flow(engine);
  assert.equal(out.opened.ok, true);
  assert.equal(out.opened.completeness.complete, false);
  assert.equal(out.scene.length, 2);
  assert.equal(out.find.complete, false);
  assert.deepEqual(out.nodes, ['a', 'b', 'c', 'd', 'e', 'f']);
  assert.equal(out.last.complete, true);
});

test('scope methods on the native module answer as the WASM engine does', {skip: native ? skipWasm : 'no native module'}, async () => {
  const nativeEngine = await loadEngine({engine: 'native'});
  assert.equal(nativeEngine.kind, 'native');
  const wasm = await loadEngine({engine: 'wasm'});
  assert.deepEqual(await flow(nativeEngine), await flow(wasm));
});

test('a refused or demanding scope call leaves a native session as it was', {skip: native ? false : 'no native module'}, async () => {
  const engine = await loadEngine({engine: 'native'});
  const session = createSession(engine);
  const first = await session.openScope(scope, {revision});
  assert.deepEqual([first.ok, first.error], [false, 'demand']);
  assert.equal(session.snapshot, null);
  const stale = await session.openScopeWith(scope, demand => engine({op: 'referenceBlocks', graph, revision, demands: demand.blocks}), {revision: revision + 1});
  assert.deepEqual([stale.ok, stale.error], [false, 'stale']);
});
