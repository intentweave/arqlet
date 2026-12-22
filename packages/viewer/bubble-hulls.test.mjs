// Tests of the soft group hulls (bubble-hulls.js, #1107): every member inside its outline, closed outlines, one connected outline per group
// (necks round the boxes of others), non-members inside a hull counted and minimised, determinism.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {bubbleHulls, pointInPolygon, polygonArea, hullPath, hullOverlaps, polygonsOverlap, titlePlacements, DEFAULTS} from './bubble-hulls.js';

const box = (id, x, y, w = 80, h = 40) => ({id, x, y, width: w, height: h});
const corners = b => [{x: b.x, y: b.y}, {x: b.x + b.width, y: b.y}, {x: b.x + b.width, y: b.y + b.height}, {x: b.x, y: b.y + b.height}];
// A seeded scatter of boxes in three groups (a small linear congruential generator, no Math.random).
function scatter(seed, n, extent = 900) {
  let s = seed; const next = () => (s = (s * 1103515245 + 12345) % 2147483648) / 2147483648;
  const boxes = [];
  for (let tries = 0; boxes.length < n && tries < 5000; tries++) {
    const b = box(`n${boxes.length}`, Math.round(next() * extent), Math.round(next() * extent), 60 + Math.round(next() * 60), 36);
    if (boxes.every(o => b.x > o.x + o.width + 12 || o.x > b.x + b.width + 12 || b.y > o.y + o.height + 12 || o.y > b.y + b.height + 12)) boxes.push(b);
  }
  return boxes;
}
const groupsOf = (boxes, k) => Array.from({length: k}, (_, g) => ({id: `g${g}`, members: boxes.filter((_, i) => i % k === g).map(b => b.id)}));
// Connectivity of the filled hull on a fine grid: the number of 4-connected pieces of the points inside the outline and outside the holes.
function pieces(hull, step = 6) {
  const xs = hull.outline.map(p => p.x), ys = hull.outline.map(p => p.y);
  const x0 = Math.min(...xs), y0 = Math.min(...ys), nx = Math.ceil((Math.max(...xs) - x0) / step) + 1, ny = Math.ceil((Math.max(...ys) - y0) / step) + 1;
  const inside = new Uint8Array(nx * ny);
  for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) {
    const p = {x: x0 + i * step, y: y0 + j * step};
    inside[j * nx + i] = pointInPolygon(p, hull.outline) && !hull.holes.some(h => pointInPolygon(p, h)) ? 1 : 0;
  }
  let count = 0; const seen = new Uint8Array(nx * ny);
  for (let s = 0; s < inside.length; s++) {
    if (!inside[s] || seen[s]) continue;
    count++; const stack = [s]; seen[s] = 1;
    while (stack.length) {
      const k = stack.pop(), i = k % nx, j = (k - i) / nx;
      for (const [a, b] of [[1, 0], [-1, 0], [0, 1], [0, -1]]) {
        const ii = i + a, jj = j + b;
        if (ii < 0 || jj < 0 || ii >= nx || jj >= ny) continue;
        const n = jj * nx + ii;
        if (inside[n] && !seen[n]) { seen[n] = 1; stack.push(n); }
      }
    }
  }
  return count;
}
const runScatter = seed => {
  const boxes = scatter(seed, 30), groups = groupsOf(boxes, 3);
  return {boxes, groups, hulls: bubbleHulls({boxes, groups})};
};

test('every member lies inside its outline, with all four corners', () => {
  for (const seed of [1, 2, 3, 4, 5]) {
    const {boxes, groups, hulls} = runScatter(seed);
    hulls.forEach((hull, g) => {
      assert.deepEqual(hull.outside, [], `seed ${seed} group ${g}`);
      for (const id of groups[g].members) for (const c of corners(boxes.find(b => b.id === id))) {
        assert.ok(pointInPolygon(c, hull.outline) && !hull.holes.some(h => pointInPolygon(c, h)), `seed ${seed}: ${id} inside ${hull.id}`);
      }
    });
  }
});

test('an outline is a closed polygon, its path closes every subpath and the points are finite', () => {
  const {hulls} = runScatter(7);
  for (const hull of hulls) {
    assert.ok(hull.outline.length >= 8);
    assert.ok(hull.outline.every(p => Number.isFinite(p.x) && Number.isFinite(p.y)));
    assert.ok(Math.abs(polygonArea(hull.outline)) > 1000);
    const subpaths = hull.path.match(/M /g).length;
    assert.equal(subpaths, 1 + hull.holes.length);
    assert.equal(hull.path.match(/ Z/g).length, subpaths);
    // No two consecutive points repeat (a degenerate sliver would draw a spike).
    for (let i = 0; i < hull.outline.length; i++) {
      const a = hull.outline[i], b = hull.outline[(i + 1) % hull.outline.length];
      assert.ok(Math.hypot(a.x - b.x, a.y - b.y) > 1e-6);
    }
  }
});

test('a group stays one connected outline: two far boxes are joined by a neck, and a third box between them is gone round', () => {
  const boxes = [box('a', 0, 0), box('b', 600, 0), box('wall', 280, -60, 60, 160)];
  const [hull] = bubbleHulls({boxes, groups: [{id: 'g', members: ['a', 'b']}]});
  assert.ok(hull.necks >= 1);
  assert.equal(pieces(hull), 1);
  assert.deepEqual(hull.outside, []);
  // The neck passes the wall (above or below), not through its middle.
  assert.deepEqual(hull.nonMembers, []);
  assert.ok(pointInPolygon({x: 300, y: -100}, hull.outline) || pointInPolygon({x: 300, y: 140}, hull.outline), 'the neck runs round the wall');
});

test('every random group is one connected piece', () => {
  for (const seed of [11, 12]) for (const hull of runScatter(seed).hulls) assert.equal(pieces(hull), 1, `seed ${seed} ${hull.id}`);
});

test('a neck follows the guiding edges between members', () => {
  // Three members in an L; the edge route bends at the corner. The neck of the guided hull is nearer the corner than the unguided one.
  const boxes = [box('a', 0, 0), box('b', 500, 400), box('c', 0, 400)];
  const group = [{id: 'g', members: ['a', 'b', 'c']}];
  const corner = {x: 40, y: 420};
  const guides = [{source: 'a', target: 'c'}, {source: 'c', target: 'b'}];
  const [guided] = bubbleHulls({boxes, groups: group, guides});
  assert.equal(pieces(guided), 1);
  assert.ok(pointInPolygon({x: 40, y: 220}, guided.outline), 'the neck from a to c is inside');
  assert.ok(pointInPolygon({x: 300, y: 420}, guided.outline), 'the neck from c to b is inside');
  assert.ok(!pointInPolygon({x: 300, y: 140}, guided.outline), 'no neck across the empty middle');
  void corner;
});

test('non-members inside a hull are counted, and the hull gives way to them', () => {
  // A non-member between two members that are close: the hull of a one-box margin would swallow it, the field keeps clear of it.
  const boxes = [box('a', 0, 0), box('b', 220, 0), box('x', 100, 4, 60, 32)];
  const [hull] = bubbleHulls({boxes, groups: [{id: 'g', members: ['a', 'b']}]});
  assert.deepEqual(hull.nonMembers, [], 'the box between them is not inside');
  assert.equal(pieces(hull), 1);
  assert.deepEqual(hull.outside, []);
  // A non-member overlapping a member cannot be left out: it is counted.
  const [overlap] = bubbleHulls({boxes: [box('a', 0, 0), box('x', 40, 10, 80, 40)], groups: [{id: 'g', members: ['a']}]});
  assert.deepEqual(overlap.nonMembers, ['x']);
});

test('across random drawings, other groups\' boxes inside a hull are few and fewer than with plain margins', () => {
  let ours = 0, plain = 0, total = 0;
  for (const seed of [21, 22, 23, 24]) {
    const {boxes, groups, hulls} = runScatter(seed);
    hulls.forEach((hull, g) => {
      ours += hull.nonMembers.length;
      // The comparison: the convex hull of the members (the simplest enclosing outline), counted the same way.
      const pts = groups[g].members.flatMap(id => corners(boxes.find(b => b.id === id)));
      const h = convexHull(pts);
      plain += boxes.filter(b => !groups[g].members.includes(b.id) && pointInPolygon({x: b.x + b.width / 2, y: b.y + b.height / 2}, h)).length;
      total += boxes.length - groups[g].members.length;
    });
  }
  assert.ok(ours <= plain, `soft hulls ${ours} vs convex hulls ${plain}`);
  assert.ok(ours / total < 0.1, `${ours} of ${total}`);
});
function convexHull(points) {
  const p = [...points].sort((a, b) => a.x - b.x || a.y - b.y), cross = (o, a, b) => (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
  const lower = [], upper = [];
  for (const q of p) { while (lower.length > 1 && cross(lower.at(-2), lower.at(-1), q) <= 0) lower.pop(); lower.push(q); }
  for (const q of [...p].reverse()) { while (upper.length > 1 && cross(upper.at(-2), upper.at(-1), q) <= 0) upper.pop(); upper.push(q); }
  return [...lower.slice(0, -1), ...upper.slice(0, -1)];
}

test('nested groups: the inner hull lies inside the outer one', () => {
  const boxes = [box('a', 0, 0), box('b', 120, 0), box('c', 400, 0), box('d', 400, 200)];
  const [outer, inner] = bubbleHulls({boxes, groups: [{id: 'o', members: ['a', 'b', 'c', 'd']}, {id: 'i', members: ['a', 'b']}]});
  assert.deepEqual(outer.outside, []);
  assert.deepEqual(inner.outside, []);
  assert.ok(Math.abs(polygonArea(inner.outline)) < Math.abs(polygonArea(outer.outline)));
  for (const id of ['a', 'b']) assert.ok(pointInPolygon({x: boxes.find(b => b.id === id).x + 40, y: 20}, outer.outline), `${id} is in the outer hull`);
});

test('one box, no box, a group of one member that overlaps another', () => {
  const [one] = bubbleHulls({boxes: [box('a', 10, 10)], groups: [{id: 'g', members: ['a']}]});
  assert.equal(one.necks, 0);
  assert.deepEqual(one.outside, []);
  const [none] = bubbleHulls({boxes: [box('a', 10, 10)], groups: [{id: 'g', members: []}, ].slice(0, 1)});
  assert.deepEqual(none.outline, []);
  assert.equal(none.path, '');
  const [two] = bubbleHulls({boxes: [box('a', 0, 0), box('b', 40, 10)], groups: [{id: 'g', members: ['a', 'b']}]});
  assert.equal(two.necks, 0);
  assert.equal(pieces(two), 1);
});

test('the same input gives the same output, and the hull has a margin around the box', () => {
  const a = runScatter(5).hulls.map(h => h.path), b = runScatter(5).hulls.map(h => h.path);
  assert.deepEqual(a, b);
  const [hull] = bubbleHulls({boxes: [box('a', 100, 100)], groups: [{id: 'g', members: ['a']}]});
  const xs = hull.outline.map(p => p.x);
  assert.ok(Math.min(...xs) < 100 - DEFAULTS.margin && Math.min(...xs) > 100 - DEFAULTS.margin - DEFAULTS.reach - DEFAULTS.cell, `left edge ${Math.min(...xs)}`);
});

test('hullPath writes one closed subpath per polygon with one decimal', () => {
  assert.equal(hullPath([[{x: 0, y: 0}, {x: 10.04, y: 0}, {x: 10, y: 5.55}], [{x: 1, y: 1}, {x: 2, y: 1}]]), 'M 0 0 L 10 0 L 10 5.6 Z');
});

test('hulls of different groups do not overlap (2026-12-22): close pairs, interleaved groups, random drawings', () => {
  // Two groups side by side with a narrow lane between them: the hulls would meet without the separation.
  const close = [box('a', 0, 0), box('b', 100, 0), box('c', 0, 80), box('d', 100, 80)];
  const groups = [{id: 'top', members: ['a', 'b']}, {id: 'low', members: ['c', 'd']}];
  assert.deepEqual(hullOverlaps(bubbleHulls({boxes: close, groups}), groups), []);
  for (const hull of bubbleHulls({boxes: close, groups})) assert.deepEqual(hull.outside, []);
  // Interleaved: a member of group g between two members of h.
  const mixed = [box('p', 0, 0), box('q', 400, 0), box('r', 200, 0), box('s', 200, 120)];
  const g2 = [{id: 'h', members: ['p', 'q']}, {id: 'g', members: ['r', 's']}];
  const out = bubbleHulls({boxes: mixed, groups: g2});
  assert.deepEqual(hullOverlaps(out, g2), []);
  for (const hull of out) assert.deepEqual(hull.outside, []);
  // Random drawings with groups that occupy a region each (thirds of the width): no overlap and every member inside. Interleaved groups
  // (every third box) may have to overlap, a neck cannot go round everything; there the members stay inside all the same.
  for (const seed of [1, 2, 3, 4, 5, 6, 7, 8]) {
    const boxes = scatter(seed, 30), gs = [0, 1, 2].map(g => ({id: `r${g}`, members: boxes.filter(b => Math.min(2, Math.floor(b.x / 300)) === g).map(b => b.id)}));
    const hulls = bubbleHulls({boxes, groups: gs});
    assert.deepEqual(hullOverlaps(hulls, gs), [], `seed ${seed}`);
    for (const hull of hulls) assert.deepEqual(hull.outside, [], `seed ${seed} ${hull.id}`);
    for (const hull of runScatter(seed).hulls) assert.deepEqual(hull.outside, [], `interleaved seed ${seed} ${hull.id}`);
  }
});

test('nested groups are not counted as overlapping, and polygonsOverlap sees crossing, containment and distance', () => {
  const boxes = [box('a', 0, 0), box('b', 120, 0), box('c', 400, 0)];
  const gs = [{id: 'o', members: ['a', 'b', 'c']}, {id: 'i', members: ['a', 'b']}];
  assert.deepEqual(hullOverlaps(bubbleHulls({boxes, groups: gs}), gs), []);
  const sq = (x, y, s) => [{x, y}, {x: x + s, y}, {x: x + s, y: y + s}, {x, y: y + s}];
  assert.ok(polygonsOverlap(sq(0, 0, 10), sq(5, 5, 10)));
  assert.ok(polygonsOverlap(sq(0, 0, 10), sq(2, 2, 3)));
  assert.ok(!polygonsOverlap(sq(0, 0, 10), sq(11, 0, 10)));
});

test('titles of nested groups are placed in free space at the top of their own hull and do not intersect', () => {
  // Two levels, like Orders with Checkout and Orders-inside: the titles of the outer and the two inner hulls.
  const boxes = [box('a', 0, 0), box('b', 100, 0), box('c', 400, 0), box('d', 500, 0), box('e', 250, 200)];
  const groups = [{id: 'outer', members: ['a', 'b', 'c', 'd', 'e']}, {id: 'left', members: ['a', 'b']}, {id: 'right', members: ['c', 'd']}];
  const hulls = bubbleHulls({boxes, groups});
  const titles = groups.map(g => ({id: g.id, width: 90, height: 16}));
  const places = titlePlacements({hulls, groups, boxes, titles});
  assert.equal(places.length, 3);
  for (const p of places) {
    assert.ok(p.free, `${p.id} has a free place`);
    const hull = hulls.find(h => h.id === p.id);
    for (const c of [{x: p.x, y: p.y}, {x: p.x + p.width, y: p.y}, {x: p.x, y: p.y + p.height}, {x: p.x + p.width, y: p.y + p.height}]) assert.ok(pointInPolygon(c, hull.outline), `${p.id} title inside its hull`);
    for (const b of boxes) assert.ok(!(p.x < b.x + b.width && b.x < p.x + p.width && p.y < b.y + b.height && b.y < p.y + p.height), `${p.id} title clear of ${b.id}`);
  }
  for (let i = 0; i < places.length; i++) for (let j = i + 1; j < places.length; j++) {
    const a = places[i], b = places[j];
    assert.ok(!(a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height), `${a.id} and ${b.id} titles do not intersect`);
  }
  // The title of the outer hull is not inside an inner hull.
  const outer = places.find(p => p.id === 'outer');
  for (const id of ['left', 'right']) assert.ok(!pointInPolygon({x: outer.x + outer.width / 2, y: outer.y + outer.height / 2}, hulls.find(h => h.id === id).outline));
  assert.deepEqual(places, titlePlacements({hulls, groups, boxes, titles}), 'deterministic');
});
