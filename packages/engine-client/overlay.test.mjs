// Provisional (#650): the demand loop of `openOverlay` on the WASM engine, with `referenceBlocks` as the host's store.
// Skipped without `arqlet.wasm` (`sh apps/playground/build.sh`).
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import {deliverOverlay, openOverlayWith, overlaySessionWith} from './overlay.js';
import {createEngine} from './wasm-client.js';

const wasmPath = process.env.LW_WASM ?? new URL('../../apps/playground/generated/arqlet.wasm', import.meta.url).pathname;
const skip = existsSync(wasmPath) ? false : 'run apps/playground/build.sh first';

const graph = {
  nodes: [{id: 'A', kind: 'g', label: 'A'}, {id: 'B', kind: 'g', label: 'B'}, {id: 'a1', kind: 'f', label: 'a1', parentId: 'A'}, {id: 'a2', kind: 'f', label: 'a2', parentId: 'A'}],
  edges: [{id: 'e0', kind: 'calls', source: 'a1', target: 'B'}, {id: 'e1', kind: 'calls', source: 'a1', target: 'a2'}],
};
const overlay = {
  revision: 1,
  nodes: [['A', null, 0, 0, 100, 60], ['B', null, 200, 0, 50, 30], ['a1', 'A', 10, 10, 20, 10], ['a2', 'A', 50, 10, 20, 10]]
    .map(([id, parentId, x, y, width, height]) => ({id, ...(parentId ? {parentId} : {}), x, y, width, height})),
  links: [{source: 'A', target: 'B', count: 1}, {source: 'a1', target: 'a2', count: 1}],
};

test('the top level, then one group, each after a demand for it only', {skip}, async () => {
  const engine = await createEngine(readFileSync(wasmPath));
  const asked = [];
  const loadBlocks = demand => {
    asked.push(demand.blocks.flatMap(b => b.ids).sort());
    return engine({op: 'referenceBlocks', graph, revision: 1, demands: demand.blocks});
  };
  const top = await openOverlayWith(engine, overlay, loadBlocks);
  assert.equal(top.ok, true, JSON.stringify(top));
  assert.deepEqual(asked, [['A', 'B']]);
  assert.deepEqual(top.nodes.map(n => n.id).sort(), ['A', 'B']);
  const group = await openOverlayWith(engine, overlay, loadBlocks, {expand: ['A'], blocks: top.blocks});
  assert.equal(group.ok, true, JSON.stringify(group));
  assert.deepEqual(asked, [['A', 'B'], ['a1', 'a2']]);
  const a1 = group.nodes.find(n => n.id === 'a1');
  assert.deepEqual([a1.x, a1.y], [10, 10]);
  const resident = await engine({op: 'openOverlay', overlay, expand: ['A'], graph, revision: 1});
  assert.deepEqual({nodes: group.nodes, edges: group.edges, detail: group.detail}, {nodes: resident.nodes, edges: resident.edges, detail: resident.detail});
  const stale = await openOverlayWith(engine, overlay, loadBlocks, {revision: 2});
  assert.equal(stale.error, 'stale');
});

test('a host that cannot load, or a loop that does not end, is reported', async () => {
  const run = () => ({ok: false, error: 'demand', demand: {blocks: [{on: 'adjacency', ids: ['A']}], round: 1}});
  assert.match((await openOverlayWith(run, overlay, () => { throw Error('down'); })).error, /loadBlocks failed: down/);
  assert.equal((await openOverlayWith(run, overlay, () => [], {maxRounds: 2})).error, 'demandRounds');
});

// #836: a session of the engine holds the overlay; the same scene as the stateless and the resident forms, in pieces and refreshed.
test('a session holds the overlay, takes it in pieces and refreshes it', {skip}, async () => {
  const engine = await createEngine(readFileSync(wasmPath));
  const held = engine.openSession();
  const session = request => held.run(request);
  const loadAt = revision => demand => engine({op: 'referenceBlocks', graph, revision, demands: demand.blocks});
  const delivered = await deliverOverlay(session, overlay, {pageSize: 3});
  assert.equal(delivered.done, true, JSON.stringify(delivered));
  const opened = await overlaySessionWith(session, {op: 'openOverlay', expand: ['A'], realEdges: true}, loadAt(1));
  assert.equal(opened.ok, true, JSON.stringify(opened));
  const resident = await engine({op: 'openOverlay', overlay, expand: ['A'], graph, revision: 1, realEdges: true});
  assert.deepEqual({nodes: opened.nodes, edges: opened.edges}, {nodes: resident.nodes, edges: resident.edges});
  assert.ok(opened.edges.some(e => e.source === 'a1' && e.target === 'B' && e.real === 1));
  const newer = {...overlay, revision: 2};
  const refreshed = await overlaySessionWith(session, {op: 'refreshOverlay', overlay: newer}, loadAt(2));
  assert.equal(refreshed.ok, true, JSON.stringify(refreshed));
  assert.deepEqual(refreshed.refreshed, {from: 1, to: 2});
  const stale = await session({op: 'refreshOverlay', overlay});
  assert.equal(stale.error, 'stale');
  assert.equal((await session({op: 'openOverlay', revision: 1})).error, 'stale');
});
