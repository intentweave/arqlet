// Tests of the hierarchical edge bundling (bundle.js, #1109): endpoints at the discs, beta 0 straight, deterministic, finite, shared ancestors.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {bundleEdges, bundlePath, treePath, straighten, splineSegments, segmentsPath, DEFAULT_BETA} from './bundle.js';

// 0 root (0,0); 1 and 2 its children; 3, 4 under 1; 5, 6 under 2; 7 a second root.
const ov = {
  x: [0, -50, 50, -70, -30, 30, 70, 200], y: [0, 0, 0, 20, -20, 30, -10, 10],
  r: [100, 25, 25, 8, 8, 8, 8, 10], parent: [-1, 0, 0, 1, 1, 2, 2, -1],
  edges: [3, 5, 4, 6, 3, 4, 5, 5, 3, 1, 0, 6, 6, 7, 5, 3],
};
const pts = path => [...path.matchAll(/-?\d+(?:\.\d+)?/g)].map(m => Number(m[0]));

test('the tree path goes up to the lowest common ancestor and down', () => {
  assert.deepEqual(treePath(ov, 3, 5).map(p => [p.x, p.y]), [[-70, 20], [-50, 0], [0, 0], [50, 0], [30, 30]]);
  assert.deepEqual(treePath(ov, 3, 4).map(p => [p.x, p.y]), [[-70, 20], [-50, 0], [-30, -20]]);
  assert.deepEqual(treePath(ov, 3, 1).map(p => [p.x, p.y]), [[-70, 20], [-50, 0]], 'an ancestor is the common ancestor');
  assert.deepEqual(treePath(ov, 0, 6).map(p => [p.x, p.y]), [[0, 0], [50, 0], [70, -10]]);
  const two = treePath(ov, 6, 7);
  assert.deepEqual([two[0], two.at(-1)], [{x: 70, y: -10}, {x: 200, y: 10}]);
  assert.ok(two.some(p => p.x === 100 && p.y === 5), 'two roots: through the mean of the roots');
});

test('endpoints are the centres of the source and the target discs', () => {
  for (const e of bundleEdges(ov)) {
    const v = pts(e.path);
    assert.deepEqual([v[0], v[1]], [ov.x[e.source], ov.y[e.source]]);
    assert.deepEqual([v.at(-2), v.at(-1)], [ov.x[e.target], ov.y[e.target]]);
  }
});

test('beta 0 gives a straight line: every control point of every segment is on the chord', () => {
  for (const [s, t] of [[3, 5], [3, 4], [4, 6], [6, 7], [3, 1]]) {
    const {segments} = bundlePath(ov, s, t, 0);
    const a = {x: ov.x[s], y: ov.y[s]}, b = {x: ov.x[t], y: ov.y[t]};
    const len = Math.hypot(b.x - a.x, b.y - a.y);
    for (const seg of segments) for (const p of seg) {
      assert.ok(Math.abs((b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)) / len < 1e-9, 'on the line');
      const along = ((p.x - a.x) * (b.x - a.x) + (p.y - a.y) * (b.y - a.y)) / len ** 2;
      assert.ok(along > -1e-9 && along < 1 + 1e-9, 'between the ends');
    }
  }
});

test('a stronger beta bends the curve further from the chord, and beta 1 follows the hierarchy', () => {
  const dev = beta => { const {segments} = bundlePath(ov, 3, 5, beta); const a = {x: -70, y: 20}, b = {x: 30, y: 30}, len = Math.hypot(b.x - a.x, b.y - a.y);
    return Math.max(...segments.flat().map(p => Math.abs((b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)) / len)); };
  assert.ok(dev(0.25) < dev(0.5) && dev(0.5) < dev(0.85) && dev(0.85) < dev(1));
  assert.deepEqual(straighten(treePath(ov, 3, 5), 1), treePath(ov, 3, 5));
  assert.deepEqual(bundlePath(ov, 3, 5, 7).controls, bundlePath(ov, 3, 5, 1).controls, 'beta is clamped');
});

test('the curve is continuous: segments join, and the tangent is continuous (C1)', () => {
  const {segments} = bundlePath(ov, 3, 5, 1);
  for (let i = 0; i + 1 < segments.length; i++) {
    const [, , c2, e] = segments[i], [s, c1] = segments[i + 1];
    assert.ok(Math.hypot(e.x - s.x, e.y - s.y) < 1e-9);
    assert.ok(Math.abs((e.x - c2.x) - (c1.x - s.x)) < 1e-9 && Math.abs((e.y - c2.y) - (c1.y - s.y)) < 1e-9, 'equal handles');
  }
});

test('deterministic and finite, also for degenerate input', () => {
  assert.deepEqual(bundleEdges(ov, {beta: 0.7}), bundleEdges(ov, {beta: 0.7}));
  for (const e of bundleEdges(ov)) assert.ok(pts(e.path).every(Number.isFinite));
  const same = {x: [5, 5, 5], y: [5, 5, 5], r: [1, 1, 1], parent: [-1, 0, 0], edges: [1, 2, 0, 1]};
  for (const e of bundleEdges(same)) assert.ok(pts(e.path).every(Number.isFinite));
  const loop = {x: [0, 1], y: [0, 1], r: [1, 1], parent: [1, 0], edges: [0, 1]};
  assert.ok(pts(bundleEdges(loop)[0].path).every(Number.isFinite), 'a cycle in parent does not hang');
  assert.deepEqual(bundleEdges({...ov, edges: []}), []);
});

test('self-loops are left out, direction and weight are kept, the default strength is used', () => {
  const edges = bundleEdges({...ov, edges: [3, 3, 5, 3, 3, 5], edgeWeight: [1, 4, 2]});
  assert.deepEqual(edges.map(e => [e.edge, e.source, e.target, e.weight]), [[1, 5, 3, 4], [2, 3, 5, 2]]);
  assert.equal(edges[1].path, bundlePath(ov, 3, 5, DEFAULT_BETA).path);
  assert.notEqual(edges[0].path, edges[1].path, 'the reverse edge runs the other way');
});

test('edges that share ancestors share their way: the middle control points coincide', () => {
  const a = bundlePath(ov, 3, 5, 1).controls, b = bundlePath(ov, 4, 6, 1).controls;
  assert.deepEqual(a.slice(1, -1).map(p => p.x), b.slice(1, -1).map(p => p.x));
});

test('segmentsPath and splineSegments: n points make n + 1 segments, an SVG path of cubic curves', () => {
  const segs = splineSegments([{x: 0, y: 0}, {x: 1, y: 1}, {x: 2, y: 0}]);
  assert.equal(segs.length, 4);
  assert.match(segmentsPath(segs), /^M 0 0( C [-\d. ]+){4}$/);
});
