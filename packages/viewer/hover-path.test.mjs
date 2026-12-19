import test from 'node:test';
import assert from 'node:assert/strict';
import {hoverPath, foldedPath} from './hover-path.js';

const box = (id, x, y, extra = {}) => ({id, label: id, bounds: {x, y, width: 40, height: 20}, ...extra});
const route = (id, source, target, extra = {}) => ({id, source, target, points: [{x: 0, y: 0}, {x: 10, y: 10}], ...extra});
const sceneOf = (nodes, routes, extra = {}) => ({schemaVersion: 1, nodes: nodes.map((id, i) => (typeof id === 'string' ? box(id, 50 * i, 0) : id)), routes, ...extra});
const ids = map => [...map.keys()].sort();
const hops = map => Object.fromEntries([...map].map(([id, v]) => [id, v.hop]));

// A CI workflow: checkout fans out to lint, scan and a matrix group (three jobs), which fan in to package, then deploy and release.
const pipeline = sceneOf(
  ['checkout', 'lint', 'scan', box('matrix', 0, 50, {container: true}), box('t1', 0, 60, {parentId: 'matrix'}), box('t2', 0, 70, {parentId: 'matrix'}),
    box('t3', 0, 80, {parentId: 'matrix'}), 'package', 'deploy', 'release'],
  [route('c-lint', 'checkout', 'lint'), route('c-scan', 'checkout', 'scan'), ...['t1', 't2', 't3'].flatMap(t => [route(`c-${t}`, 'checkout', t), route(`${t}-p`, t, 'package')]),
    route('lint-p', 'lint', 'package'), route('scan-p', 'scan', 'package'), route('p-d', 'package', 'deploy'), route('d-r', 'deploy', 'release')],
);

test('a middle job highlights exactly its ancestors and descendants, with hop distances', () => {
  const p = hoverPath(pipeline, {nodeId: 't2'}, {depth: 4});
  assert.deepEqual(hops(p.nodes), {t2: 0, checkout: 1, package: 1, deploy: 2, release: 3});
  assert.deepEqual(ids(p.routes), ['c-t2', 'd-r', 'p-d', 't2-p']);
  assert.deepEqual(hops(p.routes), {'c-t2': 1, 't2-p': 1, 'p-d': 2, 'd-r': 3});
  assert.equal(p.nodes.get('checkout').direction, 'up');
  assert.equal(p.nodes.get('deploy').direction, 'down');
  assert.equal(p.nodes.get('t2').direction, 'origin');
  for (const sibling of ['lint', 'scan', 't1', 't3', 'matrix']) assert.equal(p.nodes.has(sibling), false, `${sibling} is neither before nor after`);
  assert.deepEqual(p.limit, {nodes: [], routes: []});
  assert.equal(p.continues.nodes.size, 0);
});

test('the depth limit cuts the path and marks the elements at the limit where the path goes on', () => {
  const p = hoverPath(pipeline, {nodeId: 't2'}, {depth: 2});
  assert.deepEqual(ids(p.nodes), ['checkout', 'deploy', 'package', 't2']);
  assert.deepEqual(p.limit, {nodes: ['deploy'], routes: ['p-d']});
  assert.deepEqual([...p.continues.nodes], ['deploy'], 'release lies beyond; checkout has nothing before it');
  assert.deepEqual([...p.continues.routes], [['p-d', 'target']]);
  const one = hoverPath(pipeline, {nodeId: 't2'}, {depth: 1});
  assert.deepEqual(ids(one.nodes), ['checkout', 'package', 't2']);
  assert.deepEqual([...one.continues.nodes], ['package']);
  assert.deepEqual(hoverPath(pipeline, {nodeId: 't2'}, {depth: 0}).limit, {nodes: [], routes: []});
});

test('hovering a route reaches back from its source and on from its target', () => {
  const p = hoverPath(pipeline, {edgeId: 'p-d'}, {depth: 4});
  assert.equal(p.routes.get('p-d').direction, 'origin');
  assert.deepEqual(ids(p.nodes), ['checkout', 'deploy', 'lint', 'package', 'release', 'scan', 't1', 't2', 't3']);
  assert.deepEqual(hops(p.nodes), {package: 0, deploy: 0, release: 1, lint: 1, scan: 1, t1: 1, t2: 1, t3: 1, checkout: 2});
  assert.equal(hoverPath(pipeline, {nodeId: 'nobody'}), null);
  assert.equal(hoverPath(pipeline, {edgeId: 'nobody'}), null);
  assert.equal(hoverPath(pipeline, null), null);
});

test('a cycle ends and counts each element once, with its shortest hop', () => {
  const cycle = sceneOf(['a', 'b', 'c', 'd'], [route('ab', 'a', 'b'), route('bc', 'b', 'c'), route('ca', 'c', 'a'), route('cd', 'c', 'd')]);
  const p = hoverPath(cycle, {nodeId: 'a'}, {depth: 50});
  assert.deepEqual(hops(p.nodes), {a: 0, b: 1, c: 1, d: 3});
  assert.equal(p.nodes.get('b').direction, 'down');
  assert.equal(p.nodes.get('c').direction, 'up');
  assert.deepEqual(hops(p.routes), {ab: 1, ca: 1, bc: 2, cd: 3});
  assert.equal(p.routes.get('bc').direction, 'both', 'the same distance both ways');
  assert.equal(p.continues.nodes.size, 0);
  // At the limit: a route back to a node already on the path is not "more".
  const edge = hoverPath(cycle, {nodeId: 'a'}, {depth: 1});
  assert.deepEqual(ids(edge.nodes), ['a', 'b', 'c']);
  assert.deepEqual([...edge.continues.nodes], [], 'b leads on to c, which is on the path; c to d would be more, but c is reached backwards');
});

test('a self-loop is one route, counted once', () => {
  const loop = sceneOf(['a', 'b'], [route('aa', 'a', 'a'), route('ab', 'a', 'b')]);
  const p = hoverPath(loop, {nodeId: 'a'});
  assert.deepEqual(hops(p.routes), {aa: 1, ab: 1});
  assert.equal(p.routes.get('aa').direction, 'both');
  assert.deepEqual(hops(p.nodes), {a: 0, b: 1});
  const onLoop = hoverPath(loop, {edgeId: 'aa'});
  assert.deepEqual(hops(onLoop.routes), {aa: 0, ab: 1});
  assert.equal(onLoop.nodes.get('a').hop, 0);
});

test('a bundled route is one element, lit whole', () => {
  const bundled = sceneOf(['a', 'b', 'c'], [route('bundle', 'a', 'b', {weight: 3, members: ['e1', 'e2', 'e3']}), route('bc', 'b', 'c')]);
  const p = hoverPath(bundled, {nodeId: 'c'});
  assert.deepEqual(ids(p.routes), ['bc', 'bundle']);
  assert.deepEqual(hops(p.nodes), {c: 0, b: 1, a: 2});
});

test('a bus line is a node: the taps run to and from it in the edge direction', () => {
  const bar = {x: 0, y: 100, width: 200, height: 6};
  const bus = {id: 'bus', label: 'bus', kind: 'bus', bounds: bar, taps: [
    {edge: 'n1-bus', node: 'n1', points: [{x: 10, y: 20}, {x: 10, y: 100}]},
    {edge: 'n2-bus', node: 'n2', points: [{x: 90, y: 20}, {x: 90, y: 100}]},
    {edge: 'bus-n3', node: 'n3', points: [{x: 150, y: 106}, {x: 150, y: 180}]},
  ]};
  const scene = sceneOf(['n1', 'n2', 'n3'], [], {busLines: [bus]});
  const p = hoverPath(scene, {nodeId: 'n1'});
  assert.deepEqual(hops(p.nodes), {n1: 0, bus: 1, n3: 2});
  assert.deepEqual(ids(p.routes), ['bus-n3', 'n1-bus'], 'the other sender is not on the path');
  assert.deepEqual(hops(hoverPath(scene, {nodeId: 'bus'}).nodes), {bus: 0, n1: 1, n2: 1, n3: 1});
});

test('a bus tap whose direction the scene does not tell is lit both ways; a route between two nodes on the path is lit', () => {
  const bus = {id: 'bus', label: 'bus', kind: 'bus', bounds: {x: 0, y: 100, width: 200, height: 6}, taps: [
    {edge: 'one', node: 'n1', points: [{x: 10, y: 50}]},
    {edge: 'flat', node: 'n2', points: [{x: 90, y: 53}, {x: 90, y: 153}]},
  ]};
  const scene = sceneOf(['n1', 'n2'], [], {busLines: [bus]});
  const p = hoverPath(scene, {nodeId: 'n1'});
  assert.deepEqual(ids(p.routes), ['flat', 'one'], 'through the bus to the other tap, whichever way it runs');
  assert.deepEqual(hops(p.nodes), {n1: 0, bus: 1, n2: 2});
  assert.equal(hoverPath(scene, {edgeId: 'one'}).routes.get('one').direction, 'origin');
  // At the limit: b and c are both on the path, so the route between them is too.
  const tri = sceneOf(['a', 'b', 'c'], [route('ab', 'a', 'b'), route('ac', 'a', 'c'), route('bc', 'b', 'c')]);
  const q = hoverPath(tri, {nodeId: 'a'}, {depth: 1});
  assert.deepEqual(ids(q.routes), ['ab', 'ac', 'bc']);
  assert.equal(q.routes.get('bc').hop, 1);
});

test('a tap that lists several edges (#883) is walked with each edge in its own direction', () => {
  const bus = {id: 'bus', label: 'bus', kind: 'bus', bounds: {x: 0, y: 100, width: 200, height: 6}, taps: [
    {edge: 'n1-bus', node: 'n1', points: [{x: 10, y: 50}, {x: 10, y: 100}], edges: [{id: 'n1-bus', toBus: true, kind: 'c'}, {id: 'bus-n1', toBus: false, kind: 'c'}]},
    {edge: 'bus-n3', node: 'n3', points: [{x: 150, y: 106}, {x: 150, y: 180}]},
  ]};
  const scene = sceneOf(['n1', 'n3'], [], {busLines: [bus]});
  const p = hoverPath(scene, {nodeId: 'n1'});
  assert.deepEqual(ids(p.routes), ['bus-n1', 'bus-n3', 'n1-bus']);
});

test('the answer is cheap: a scene of a few thousand routes', () => {
  const n = 4000, nodes = Array.from({length: n + 1}, (_, i) => `n${i}`);
  const routes = Array.from({length: n * 2 - 1}, (_, i) => route(`e${i}`, `n${Math.floor(i / 2)}`, `n${Math.min(n, Math.floor(i / 2) + 1 + (i % 2) * 3)}`));
  const big = sceneOf(nodes, routes);
  hoverPath(big, {nodeId: 'n0'});
  const t0 = performance.now(), runs = 2000;
  for (let i = 0; i < runs; i++) hoverPath(big, {nodeId: `n${(i * 7) % n}`}, {depth: 4});
  const each = (performance.now() - t0) / runs;
  console.log(`hoverPath: ${routes.length} routes, ${each.toFixed(4)} ms per pointer move (node ${process.version}, ${process.platform}-${process.arch}, index cached)`);
  const fresh = sceneOf(nodes, routes), cold = performance.now();
  hoverPath(fresh, {nodeId: 'n5'});
  console.log(`hoverPath: first answer on a new scene (index built) ${(performance.now() - cold).toFixed(3)} ms`);
  assert.ok(each < 1, `${each} ms`);
});

test('stage 2: the engine answer is laid over the scene; collapsed boxes report how many nodes of the path they hold', () => {
  const scene = sceneOf([box('group', 0, 0, {container: true, collapsed: true}), 'out'], [route('g-out', 'group', 'out')]);
  const parents = {m1: 'group', m2: 'group', deep: 'm2', out: null, group: null};
  const answer = {ok: true, nodes: ['m1', 'deep', 'out'], edges: ['x', 'y'], visible: {nodes: ['group', 'out'], routes: ['g-out']}};
  const f = foldedPath(scene, answer, id => parents[id] ?? null);
  assert.deepEqual([...f.nodes].sort(), ['group', 'out']);
  assert.deepEqual([...f.routes], ['g-out']);
  assert.deepEqual([...f.folded], [['group', 2]]);
});
