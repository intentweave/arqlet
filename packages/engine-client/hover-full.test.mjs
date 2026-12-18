import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createSession} from './session.js';
import {createViewController} from './view-controller.js';
import {createEngine} from './wasm-client.js';
import {hoverPath, foldedPath} from '../viewer/hover-path.js';

const shipped = new URL('./arqlet.wasm', import.meta.url);
const built = new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url);
const wasm = existsSync(shipped) ? shipped : built;
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;

// A pipeline: fetch -> (build in the group `matrix`: m1 -> m2 -> m3) -> package -> (deploy, notify); the group is collapsed
// at the start, so the edges into and out of it, and the chain inside it, are folded into one box.
function pipeline() {
  const nodes = ['fetch', 'package', 'deploy', 'notify'].map(id => ({id, kind: 'job', label: id}));
  nodes.push({id: 'matrix', kind: 'group', label: 'matrix'});
  for (const m of ['m1', 'm2', 'm3']) nodes.push({id: m, kind: 'job', label: m, parentId: 'matrix'});
  const e = (id, source, target) => ({id, kind: 'needs', source, target});
  return {nodes, edges: [e('f-m1', 'fetch', 'm1'), e('m1-m2', 'm1', 'm2'), e('m2-m3', 'm2', 'm3'), e('m3-p', 'm3', 'package'), e('p-d', 'package', 'deploy'), e('p-n', 'package', 'notify')]};
}
const sorted = a => [...a].sort();
const parentsOf = graph => { const m = new Map(graph.nodes.map(n => [n.id, n.parentId ?? null])); return id => m.get(id) ?? null; };

test('the engine path through a node equals the same request on the expanded graph; the collapsed box carries a count', {skip: !engine}, async () => {
  const view = createViewController(createSession(engine), {hoverPath});
  assert.equal((await view.import(pipeline(), {limit: 100, options: {levelOfDetail: {depth: 0}}})).ok, true);
  const scene = view.getState().scene;
  assert.equal(scene.nodes.find(n => n.id === 'matrix').collapsed, true);
  assert.equal(scene.nodes.some(n => n.id === 'm2'), false, 'm2 is folded into the box');

  // Stage 1 sees only the folded lines: from `package` the scene's path runs to the box and through its one line to fetch.
  view.hover({nodeId: 'package'});
  assert.deepEqual(sorted(view.getState().hoverPath.nodes.keys()), ['deploy', 'fetch', 'matrix', 'notify', 'package']);

  const folded = await view.hoverFull({nodeId: 'package'}, {depth: 4});
  assert.equal(folded.ok, true);
  assert.deepEqual(sorted(folded.nodes), ['deploy', 'fetch', 'm1', 'm2', 'm3', 'notify', 'package']);
  assert.equal(view.getState().fullPath, folded);
  const over = foldedPath(scene, folded, parentsOf(pipeline()));
  assert.deepEqual([...over.folded], [['matrix', 3]], 'three nodes of the path sit inside the collapsed box');
  assert.ok(over.nodes.has('matrix') && over.nodes.has('fetch'));

  assert.equal((await view.expandAll()).ok, true);
  assert.equal(view.getState().fullPath, null, 'a new scene clears the full path');
  const expanded = await view.hoverFull({nodeId: 'package'}, {depth: 4});
  assert.deepEqual(sorted(expanded.nodes), sorted(folded.nodes));
  assert.deepEqual(sorted(expanded.edges), sorted(folded.edges));
  assert.deepEqual(expanded.hops, folded.hops);
  assert.deepEqual([...foldedPath(view.getState().scene, expanded, parentsOf(pipeline())).folded], [], 'nothing is folded when everything is shown');
});

test('the depth limit holds, and a line that stands for folded edges asks the ends of those edges', {skip: !engine}, async () => {
  const view = createViewController(createSession(engine), {hoverPath});
  await view.import(pipeline(), {limit: 100, options: {levelOfDetail: {depth: 0}}});
  const near = await view.hoverFull({nodeId: 'package'}, {depth: 1});
  assert.deepEqual(sorted(near.nodes), ['deploy', 'm3', 'notify', 'package']);
  const route = view.getState().scene.routes.find(r => r.target === 'package' || r.source === 'package' && r.target === 'matrix');
  assert.ok(route, 'a drawn line between the box and package');
  const line = await view.hoverFull({edgeId: route.id}, {depth: 4});
  assert.equal(line.ok, true, JSON.stringify(line));
  assert.deepEqual(sorted(line.nodes), ['deploy', 'fetch', 'm1', 'm2', 'm3', 'notify', 'package'], JSON.stringify([route, line.nodes]));
});

test('an answer that comes after the view changed is discarded', {skip: !engine}, async () => {
  const session = createSession(engine);
  // The engine answers a moment late, so that the view changes first.
  const asked = session.neighbourhood;
  session.neighbourhood = async (...args) => { const answer = await asked(...args); await new Promise(resolve => setImmediate(resolve)); return answer; };
  const view = createViewController(session, {hoverPath});
  await view.import(pipeline(), {limit: 100, options: {levelOfDetail: {depth: 0}}});
  const first = view.hoverFull({nodeId: 'package'});
  assert.equal((await view.expandAll()).ok, true);
  const result = await first;
  assert.deepEqual([result.ok, result.cancelled], [false, true]);
  assert.equal(view.getState().fullPath, null, 'nothing of the old view is published');
  // Asking twice: only the last answer is published.
  const a = view.hoverFull({nodeId: 'fetch'}), b = view.hoverFull({nodeId: 'deploy'});
  assert.equal((await a).cancelled, true);
  assert.equal((await b).ok, true);
  assert.deepEqual(view.getState().fullPath.target, {nodeId: 'deploy'});
  view.clearFullPath();
  assert.equal(view.getState().fullPath, null);
});

test('a held hover on a line of many folded edges sends a bounded number of requests', {skip: !engine}, async () => {
  const graph = {nodes: [{id: 'src', kind: 'job', label: 'src'}, {id: 'group', kind: 'group', label: 'group'}], edges: []};
  for (let i = 0; i < 30; i++) {
    graph.nodes.push({id: `m${i}`, kind: 'job', label: `m${i}`, parentId: 'group'});
    graph.edges.push({id: `e${i}`, kind: 'needs', source: 'src', target: `m${i}`});
  }
  const session = createSession(engine);
  const counts = {details: 0, neighbourhood: 0};
  for (const name of Object.keys(counts)) { const real = session[name]; session[name] = (...args) => { counts[name] += 1; return real(...args); }; }
  const view = createViewController(session, {hoverPath});
  await view.import(graph, {limit: 100, options: {levelOfDetail: {depth: 0}}});
  const lines = view.getState().scene.routes;
  assert.ok(lines.length >= 1);
  const line = lines[0];
  const answer = await view.hoverFull({edgeId: line.id}, {depth: 2});
  assert.equal(answer.ok, true, JSON.stringify(answer));
  assert.ok(counts.details <= 9 && counts.neighbourhood === 2, JSON.stringify(counts));
  const standsFor = (await session.details({edgeId: line.id})).route.edgeCount;
  assert.equal(answer.moreEdges ?? 0, Math.max(0, standsFor - 8), `the edges not asked are counted (the line stands for ${standsFor})`);
});
