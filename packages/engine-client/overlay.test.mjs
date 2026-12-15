// Provisional (#650): the demand loop of `openOverlay` on the WASM engine, with `referenceBlocks` as the host's store.
// Skipped without `arqlet.wasm` (`sh apps/playground/build.sh`).
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import {openOverlayWith} from './overlay.js';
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
  links: [{source: 'A', target: 'B', count: 1}],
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
