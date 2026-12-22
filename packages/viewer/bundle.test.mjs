// Tests of the hierarchical edge bundling (bundle.js, #1109): endpoints at the discs, beta 0 straight, deterministic, finite, shared ancestors.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {bundleEdges, bundlePath, trimSegments, splitCubic, treePath, straighten, splineSegments, segmentsPath, DEFAULT_BETA} from './bundle.js';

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

test('endpoints are the centres of the source and the target discs without trimming', () => {
  for (const e of bundleEdges(ov, {trim: false}).filter(e => !e.bothWays)) {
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
  const dev = beta => { const {segments} = bundlePath(ov, 3, 5, beta, {trim: false}); const a = {x: -70, y: 20}, b = {x: 30, y: 30}, len = Math.hypot(b.x - a.x, b.y - a.y);
    return Math.max(...segments.flat().map(p => Math.abs((b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)) / len)); };
  assert.ok(dev(0.25) < dev(0.5) && dev(0.5) < dev(0.85) && dev(0.85) < dev(1));
  assert.deepEqual(straighten(treePath(ov, 3, 5), 1), treePath(ov, 3, 5));
  assert.deepEqual(bundlePath(ov, 3, 5, 7).controls, bundlePath(ov, 3, 5, 1).controls, 'beta is clamped');
});

test('the curve is continuous: segments join, and the tangent is continuous (C1)', () => {
  const {segments} = bundlePath(ov, 3, 5, 1, {trim: false});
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
  assert.ok(edges.every(e => e.bothWays));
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

const onCircle = (p, c, r) => Math.abs(Math.hypot(p.x - c.x, p.y - c.y) - r) < 2e-3;
test('trimmed strands start on the source disc and end on the target disc (decision of 2026-12-22)', () => {
  let trimmed = 0;
  for (const e of bundleEdges(ov, {beta: 0.85})) {
    const v = pts(e.path), s = {x: ov.x[e.source], y: ov.y[e.source]}, t = {x: ov.x[e.target], y: ov.y[e.target]};
    if (e.trimmed) { trimmed++; assert.ok(onCircle({x: v[0], y: v[1]}, s, ov.r[e.source]), `start of ${e.source}>${e.target}`); assert.ok(onCircle({x: v.at(-2), y: v.at(-1)}, t, ov.r[e.target]), `end of ${e.source}>${e.target}`); }
    assert.ok(v.every(Number.isFinite));
  }
  assert.ok(trimmed >= 4, `${trimmed} trimmed`);
  // A strand from a disc to its ancestor stays inside the target: its end is kept, the start is cut.
  const up = bundleEdges({...ov, edges: [3, 0]})[0], v = pts(up.path);
  assert.equal(up.trimmed, false);
  assert.ok(onCircle({x: v[0], y: v[1]}, {x: -70, y: 20}, 8));
  assert.deepEqual([v.at(-2), v.at(-1)], [0, 0]);
});

test('trimSegments cuts a straight strand at the radii and splitCubic keeps the curve', () => {
  const line = [[{x: 0, y: 0}, {x: 10, y: 0}, {x: 20, y: 0}, {x: 30, y: 0}], [{x: 30, y: 0}, {x: 40, y: 0}, {x: 50, y: 0}, {x: 60, y: 0}]];
  const cut = trimSegments(line, {x: 0, y: 0}, 5, {x: 60, y: 0}, 8);
  assert.ok(cut.from && cut.to);
  assert.ok(Math.abs(cut.segments[0][0].x - 5) < 1e-6 && Math.abs(cut.segments.at(-1)[3].x - 52) < 1e-6);
  const [a, b] = splitCubic(line[0], 0.5);
  assert.deepEqual(a[3], b[0]);
  assert.ok(Math.abs(a[3].x - 15) < 1e-9);
});

test('a pair with edges both ways has two strands, one per direction, offset to opposite sides', () => {
  const both = {...ov, edges: [3, 5, 5, 3, 4, 6]};
  const [ab, ba, other] = bundleEdges(both, {trim: false});
  assert.equal(ab.bothWays, true); assert.equal(ba.bothWays, true); assert.equal(other.bothWays, false);
  assert.notEqual(ab.path, ba.path);
  // The strand of 5 -> 3 is the strand of 3 -> 5 reversed and moved by twice the offset: every point is 2 * 0.12 * 8 = 1.92 from its partner.
  const [va, vb] = [pts(ab.path), pts(ba.path)], n = va.length / 2;
  for (let i = 0; i < n; i++) assert.ok(Math.abs(Math.hypot(va[2 * i] - vb[2 * (n - 1 - i)], va[2 * i + 1] - vb[2 * (n - 1 - i) + 1]) - 1.92) < 0.01, `point ${i}`);
  // Without both ways the one-way strand is the plain path.
  assert.equal(other.path, bundlePath(both, 4, 6, DEFAULT_BETA, {trim: false}).path);
  const sep = bundleEdges(both, {trim: false, separation: 5});
  assert.notEqual(sep[0].path, ab.path);
  assert.deepEqual(bundleEdges(both), bundleEdges(both), 'deterministic');
});
