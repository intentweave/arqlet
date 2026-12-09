// Tests of the pure parts of shortest-semantics.mjs: the reference, the signatures and the classes. No store is started.
import test from 'node:test';
import assert from 'node:assert/strict';
import {adjacency, classify, errorClass, expectedSignature, pathKey, randomGraph, shortestTrails, signature, normalize} from './shortest-semantics.mjs';

const ds = {
  nodes: ['a', 'b', 'c', 'd'].map(id => ({id, label: 'A', props: {id}})),
  edges: [['e0', 'a', 'b'], ['e1', 'a', 'b'], ['e2', 'b', 'd'], ['e3', 'a', 'c'], ['e4', 'c', 'd'], ['e5', 'a', 'a']].map(([id, source, target]) => ({id, source, target, type: 'A', props: {id}})),
};

test('all shortest trails: parallel edges and two routes', () => {
  const r = shortestTrails(ds, adjacency(ds), {a: 'a', b: 'd', dir: 'out', lo: 1, hi: Infinity});
  assert.equal(r.min, 2);
  assert.deepEqual(r.paths.map(p => pathKey(p.nodes, p.edges)).sort(), ['a,b,d|e0,e2', 'a,b,d|e1,e2', 'a,c,d|e3,e4']);
});

test('direction, bounds and zero length', () => {
  const adj = adjacency(ds);
  assert.equal(shortestTrails(ds, adj, {a: 'd', b: 'a', dir: 'out', lo: 1, hi: Infinity}).min, null);
  assert.equal(shortestTrails(ds, adj, {a: 'd', b: 'a', dir: 'in', lo: 1, hi: Infinity}).min, 2);
  assert.equal(shortestTrails(ds, adj, {a: 'a', b: 'd', dir: 'out', lo: 1, hi: 1}).min, null);
  assert.equal(shortestTrails(ds, adj, {a: 'a', b: 'a', dir: 'out', lo: 0, hi: Infinity}).min, 0);
  // min 2 from a to b: the self-loop then either parallel edge (trails, not node-simple paths).
  const two = shortestTrails(ds, adj, {a: 'a', b: 'b', dir: 'out', lo: 2, hi: 4});
  assert.deepEqual(two.paths.map(p => pathKey(p.nodes, p.edges)).sort(), ['a,a,b|e5,e0', 'a,a,b|e5,e1']);
});

test('a self-loop is one step in either direction', () => {
  const adj = adjacency(ds);
  assert.equal(adj.both.get('a').filter(s => s.e.id === 'e5').length, 1);
});

test('signatures', () => {
  const ref = shortestTrails(ds, adjacency(ds), {a: 'a', b: 'd', dir: 'out', lo: 1, hi: Infinity});
  const valid = new Set(ref.paths.map(p => pathKey(p.nodes, p.edges)));
  assert.equal(signature('shortest', [[['a', 'c', 'd'], ['e3', 'e4']]], valid), expectedSignature('shortest', ref, false));
  assert.notEqual(signature('shortest', [[['a', 'c', 'd'], ['e3', 'e9']]], valid), expectedSignature('shortest', ref, false));
  const all = ref.paths.map(p => [p.nodes, p.edges]);
  assert.equal(signature('all', all.slice().reverse(), valid), expectedSignature('all', ref, false));
  assert.equal(signature('all', [], valid), '0:');
  assert.equal(signature('shortest', [[null, null]], valid), expectedSignature('shortest', {min: null, paths: []}, true));
});

test('classes', () => {
  assert.equal(classify({arqlet: 'x', relate: 'x', grafeo: 'x'}), 'agree');
  assert.equal(classify({arqlet: 'y', relate: 'x', grafeo: 'x'}), 'arqlet-deviates');
  assert.equal(classify({arqlet: 'refused:unsupported', relate: 'x', grafeo: 'y'}), 'support-gap');
  assert.equal(classify({arqlet: 'refused:unsupported', relate: 'x', grafeo: 'refused:syntax'}), 'implementation-defined');
  assert.equal(classify({arqlet: 'x', relate: 'y', grafeo: 'z'}), 'implementation-defined');
  assert.equal(classify({arqlet: 'refused:a', relate: 'refused:b', grafeo: 'timeout'}), 'agree-refused');
});

test('error classes and values', () => {
  assert.equal(errorClass('unsupported: the function `all` is not in the function table'), 'unsupported');
  assert.equal(errorClass('ShortestPathCommonEndNodes: The shortest path algorithm does not work when the start and end nodes are the same.'), 'same-end-nodes');
  assert.deepEqual(normalize({path: {nodes: [{node: 'a'}], relationships: []}}), {nodes: ['a'], edges: []});
});

test('the random graphs are fixed by the seed and have an isolated node', () => {
  const g = randomGraph(3);
  assert.deepEqual(g, randomGraph(3));
  assert.ok(!g.edges.some(e => e.source === g.isolated || e.target === g.isolated));
});
