import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createSession} from './session.js';
import {createEngine} from './wasm-client.js';

// #1153: `liftRow` and `dropRow` of the client, on a resident session and on stateless requests.
const candidates = ['./arqlet.wasm', '../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', '../../target/wasm32-unknown-unknown/fast/arqlet_wasm.wasm']
  .map(p => new URL(p, import.meta.url)).filter(existsSync);
const engine = candidates.length ? await createEngine(readFileSync(candidates[0])) : null;

const graph = {nodes: ['Order', 'Line'].map(id => ({id, kind: 'class', label: id})), edges: []};
const options = {nodeRows: {Order: [{id: 'lines', label: 'lines', width: 120, height: 20, target: 'Line'}]}};

test('liftRow draws the edge and dropRow takes it away, the boxes in place', {skip: !engine}, async () => {
  const session = createSession(engine);
  await session.import(graph, {options});
  const a = await session.liftRow('Order', 'lines', {id: 'has', kind: 'has'});
  assert.equal(a.ok, true, JSON.stringify(a));
  assert.deepEqual(a.moved, []);
  assert.ok((await session.scene()).routes.some(r => r.id === 'has'));
  const b = await session.dropRow('Order', 'lines');
  assert.equal(b.ok, true, JSON.stringify(b));
  assert.equal((await session.scene()).routes.length, 0);
  assert.equal((await session.dropRow('Order', 'lines')).ok, false);
});
