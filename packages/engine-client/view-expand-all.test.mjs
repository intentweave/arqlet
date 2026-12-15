import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createSession} from './session.js';
import {createViewController} from './view-controller.js';
import {createEngine} from './wasm-client.js';

const shipped = new URL('./arqlet.wasm', import.meta.url);
const built = new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url);
const wasm = existsSync(shipped) ? shipped : built;
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;

// Two top-level groups, each with an inner group of two leaves.
function graph() {
  const nodes = [];
  for (const g of ['A', 'B']) {
    nodes.push({id: g, kind: 'g', label: g}, {id: `${g}i`, kind: 'g', label: `${g}i`, parentId: g});
    for (const n of [1, 2]) nodes.push({id: `${g.toLowerCase()}${n}`, kind: 'n', label: `${g}${n}`, parentId: `${g}i`});
  }
  return {nodes, edges: [{id: 'x', kind: 'k', source: 'a1', target: 'b1'}]};
}
const IMPORT = {options: {levelOfDetail: {depth: 0}}};
// The layout version counts the layouts made, which differs by route; the drawing must not.
const scene = state => JSON.stringify({...state.scene, layoutVersion: 0});
const open = () => createViewController(createSession(engine, {resident: false}));

// The one-by-one twin: a controller that toggles the containers that are collapsed, in order.
async function oneByOne(ids) {
  const view = open();
  await view.import(graph(), IMPORT);
  for (const id of ids) {
    const node = view.getState().scene.nodes.find(n => n.id === id);
    if (node?.collapsed) await view.toggle(id);
  }
  return view.getState();
}

test('expandAll is one step, equals the toggles one by one, and back restores', {skip: !engine}, async () => {
  const view = open();
  await view.import(graph(), IMPORT);
  const start = view.getState();
  assert.ok(start.scene.nodes.some(n => n.collapsed));
  assert.equal((await view.expandAll()).ok, true);
  const state = view.getState();
  assert.equal(state.backDepth, 1, 'one back entry');
  assert.equal(state.scene.nodes.some(n => n.collapsed), false);
  assert.equal(scene(state), scene(await oneByOne(['A', 'Ai', 'B', 'Bi'])));
  assert.equal((await view.back()).ok, true);
  assert.equal(scene(view.getState()), scene(start));
});

test('expandAll with a depth opens the levels above it, also those a closed container hides', {skip: !engine}, async () => {
  const view = open();
  await view.import(graph(), IMPORT);
  assert.equal((await view.expandAll({depth: 1})).ok, true);
  assert.equal(view.getState().backDepth, 1);
  const first = view.getState();
  assert.ok(first.scene.nodes.find(n => n.id === 'Ai').collapsed, 'level 1 stays closed');
  assert.equal(scene(first), scene(await oneByOne(['A', 'B'])));
  // depth 2 opens levels 0 and 1, the inner ones that depth 1 left closed too.
  const view2 = open();
  await view2.import(graph(), IMPORT);
  assert.equal((await view2.expandAll({depth: 2})).ok, true);
  assert.equal(view2.getState().backDepth, 1);
  assert.equal(scene(view2.getState()), scene(await oneByOne(['A', 'B', 'Ai', 'Bi'])));
});

test('collapseAll is one step; back restores the open view', {skip: !engine}, async () => {
  const view = open();
  await view.import(graph(), IMPORT);
  await view.expandAll();
  const open1 = view.getState();
  assert.equal((await view.collapseAll()).ok, true);
  const state = view.getState();
  assert.equal(state.backDepth, 2);
  assert.ok(state.scene.nodes.every(n => !n.parentId));
  await view.back();
  assert.equal(scene(view.getState()), scene(open1));
});
