import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createSession} from './session.js';
import {createEngine} from './wasm-client.js';

// #727: a resident session passes the report of `toggle` with `carry` on (`kept`, `moved`, `added`, `removed`, `declined`).
const candidates = ['./arqlet.wasm', '../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', '../../target/wasm32-unknown-unknown/fast/arqlet_wasm.wasm']
  .map(p => new URL(p, import.meta.url)).filter(existsSync);
let engine = null;
for (const wasm of candidates) {
  const e = await createEngine(readFileSync(wasm));
  if (e.openSession) { engine = e; break; }
}

const graph = (() => {
  const nodes = [], edges = [];
  for (let p = 0; p < 4; p++) {
    nodes.push({id: `p${p}`, kind: 'package', label: `p${p}`});
    for (let f = 0; f < 2; f++) {
      const file = `p${p}f${f}`;
      nodes.push({id: file, kind: 'file', label: file, parentId: `p${p}`});
      for (let s = 0; s < 3; s++) {
        nodes.push({id: `${file}s${s}`, kind: 'fn', label: `s${s}`, parentId: file});
        if (s) edges.push({id: `${file}e${s}`, kind: 'calls', source: `${file}s${s - 1}`, target: `${file}s${s}`});
      }
    }
    edges.push({id: `x${p}`, kind: 'calls', source: `p${p}f0s1`, target: `p${(p + 1) % 4}f1s2`});
  }
  return {nodes, edges};
})();
const options = {levelOfDetail: {depth: 0}, liftEdgesFrom: 0};

test('toggle with carry answers kept, moved, added and removed', {skip: !engine}, async () => {
  const session = createSession(engine);
  await session.import(graph, {options});
  const a = await session.toggle('p0', {carry: true});
  assert.equal(a.ok, true, JSON.stringify(a));
  assert.ok(Array.isArray(a.kept) && Array.isArray(a.moved) && Array.isArray(a.added) && Array.isArray(a.removed), JSON.stringify(a));
  assert.ok(a.added.includes('p0f0'));
  assert.equal('dropped' in a, false);
  // Without the option the answer has none of the keys.
  const b = await session.toggle('p0');
  for (const k of ['kept', 'moved', 'added', 'removed', 'declined']) assert.equal(k in b, false, k);
});

test('toggleContainers with carry answers the report and sets many containers', {skip: !engine}, async () => {
  const session = createSession(engine);
  await session.import(graph, {options});
  const a = await session.toggleContainers(['p0', 'p2'], 'expanded', {carry: true});
  assert.equal(a.ok, true, JSON.stringify(a));
  assert.ok(Array.isArray(a.kept) && Array.isArray(a.moved), JSON.stringify(a));
  assert.ok(a.added.includes('p2f0'));
  assert.equal(session.isCollapsed('p0'), false);
  const all = await session.toggleContainers('all', 'collapsed');
  assert.equal(all.ok, true);
  assert.equal(session.isCollapsed('p1'), true);
});
