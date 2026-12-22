// #1064: scene transitions and the alignment of two layouts.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {sceneTransition, alignment, smoothstep} from './scene-transition.js';
import {sceneToSvg} from './svg-export.js';

const fixture = name => JSON.parse(readFileSync(new URL(`fixtures/${name}.scene.json`, import.meta.url), 'utf8'));
const clone = x => JSON.parse(JSON.stringify(x));
const box = (id, x, y, w, h, extra = {}) => ({id, kind: 'n', label: id, parentId: null, bounds: {x, y, width: w, height: h}, container: false, aggregate: false, collapsed: false, invalid: false, ...extra});
const route = (id, source, target, points, extra = {}) => ({id, source, target, points, weight: 1, invalid: false, ...extra});
const scene = (nodes, routes) => ({schemaVersion: 1, revision: 1, layoutVersion: 1, nodes, routes, ports: [], labels: [], crossings: [], showPorts: false, bounds: {x: 0, y: 0, width: 400, height: 300}});
const inside = (r, b) => r.x >= b.x - 1e-9 && r.y >= b.y - 1e-9 && r.x + r.width <= b.x + b.width + 1e-9 && r.y + r.height <= b.y + b.height + 1e-9;
const centre = r => ({x: r.x + r.width / 2, y: r.y + r.height / 2});

// A same-origin change of a real engine scene: a second drawing of the same graph (every box moved, one removed).
const moved = s => {
  const t = clone(s), gone = t.nodes[t.nodes.length - 1].id;
  t.nodes = t.nodes.filter(n => n.id !== gone);
  t.routes = t.routes.filter(r => r.source !== gone && r.target !== gone);
  t.nodes.forEach((n, i) => { n.bounds.x += 10 * i; n.bounds.y += 7; });
  return t;
};

test('t = 0 and t = 1 are the two scenes, deep-equal (real engine scene, no alignment needed)', () => {
  for (const name of ['state-tcp', 'bpmn-pools']) {
    const from = fixture(name), to = moved(from);
    const tr = sceneTransition(from, to, {align: 'none'});
    assert.deepEqual(tr.at(0), from);
    assert.deepEqual(tr.at(1), to);
    assert.deepEqual(tr.at(-3), from);
    assert.deepEqual(tr.at(7), to);
  }
});

test('ids and direction are kept in every frame; leaving and entering elements exist for 0 < t < 1', () => {
  const from = fixture('state-tcp'), to = moved(from);
  const tr = sceneTransition(from, to, {align: 'none'});
  const ids = new Set([...from.nodes, ...to.nodes].map(n => n.id)), routeIds = new Set([...from.routes, ...to.routes].map(r => r.id));
  for (const t of [0.1, 0.5, 0.9]) {
    const f = tr.at(t);
    assert.deepEqual(new Set(f.nodes.map(n => n.id)), ids);
    assert.deepEqual(new Set(f.routes.map(r => r.id)), routeIds);
    const all = new Map([...from.routes, ...to.routes].map(r => [r.id, r]));
    for (const r of f.routes) {
      assert.equal(r.source, all.get(r.id).source);
      assert.equal(r.target, all.get(r.id).target);
      assert.ok(r.points.length >= 2 && r.points.every(p => Number.isFinite(p.x) && Number.isFinite(p.y)));
    }
  }
  const leaving = from.nodes.find(n => !to.nodes.some(m => m.id === n.id));
  assert.ok(tr.at(0.25).nodes.find(n => n.id === leaving.id).opacity < 1, 'a leaving node fades');
});

test('the arrowhead end stays the logical target: a straight segment runs from the source box to the target box', () => {
  const from = scene([box('a', 0, 0, 20, 20), box('b', 100, 0, 20, 20)], [route('e', 'a', 'b', [{x: 20, y: 10}, {x: 100, y: 10}])]);
  const to = scene([box('a', 0, 100, 20, 20), box('b', 100, 100, 20, 20)], [route('e', 'a', 'b', [{x: 20, y: 110}, {x: 100, y: 110}])]);
  const f = sceneTransition(from, to, {align: 'none'}).at(0.5);
  const [p, q] = f.routes[0].points;
  assert.ok(p.x < q.x, 'first point at the source, last at the target');
  assert.deepEqual([p.x, p.y, q.x, q.y], [20, 60, 100, 60]);
});

test('entering children start inside the box of their nearest visible ancestor and grow with opacity', () => {
  const from = scene([box('g', 50, 50, 100, 80, {container: true, collapsed: true}), box('o', 300, 50, 30, 30)], []);
  const to = scene([
    box('g', 50, 50, 200, 160, {container: true}),
    box('c1', 70, 90, 40, 30, {parentId: 'g'}),
    box('c2', 130, 150, 40, 30, {parentId: 'g'}),
    box('deep', 80, 100, 10, 10, {parentId: 'c1'}),
    box('o', 300, 50, 30, 30),
  ], []);
  const tr = sceneTransition(from, to, {align: 'none'});
  for (const t of [0.02, 0.1, 0.3]) {
    const f = tr.at(t), g0 = from.nodes[0].bounds;
    for (const id of ['c1', 'c2', 'deep']) {
      const n = f.nodes.find(m => m.id === id);
      assert.ok(inside(n.bounds, g0), `${id} at ${t} lies in the collapsed container's from-box`);
      assert.ok(n.opacity > 0 && n.opacity < 1);
    }
    assert.equal(f.nodes.find(m => m.id === 'o').opacity, undefined, 'a matched node does not fade');
  }
  const mid = tr.at(0.5);
  assert.ok(mid.nodes.findIndex(n => n.id === 'g') < mid.nodes.findIndex(n => n.id === 'c1'), 'a container is drawn before its children');
  // folding is the mirror: the leaving children end in the same place
  const back = sceneTransition(to, from, {align: 'none'});
  for (const t of [0.02, 0.1]) {
    const a = tr.at(t), b = back.at(1 - t);
    for (const id of ['c1', 'c2']) {
      const x = a.nodes.find(n => n.id === id).bounds, y = b.nodes.find(n => n.id === id).bounds;
      for (const k of ['x', 'y', 'width', 'height']) assert.ok(Math.abs(x[k] - y[k]) < 1e-9, 'grow and fold are mirrored');
    }
  }
});

test('an entering node without a visible ancestor fades in place', () => {
  const from = scene([box('a', 0, 0, 20, 20)], []), to = scene([box('a', 0, 0, 20, 20), box('n', 200, 100, 40, 40)], []);
  const n = sceneTransition(from, to, {align: 'none'}).at(0.1).nodes.find(m => m.id === 'n');
  assert.deepEqual(centre(n.bounds), {x: 220, y: 120});
  assert.ok(n.bounds.width < 40 && n.opacity === 0.1);
});

test('aggregated routes fade like any route; a loop keeps its shape in the moving box', () => {
  const from = scene([box('g', 0, 0, 50, 50, {container: true, collapsed: true}), box('h', 200, 0, 50, 50)], [route('agg', 'g', 'h', [{x: 50, y: 25}, {x: 200, y: 25}], {weight: 4, members: ['x', 'y']})]);
  const to = scene([box('g', 0, 0, 50, 50, {container: true}), box('h', 200, 0, 50, 50)], [route('x', 'g', 'h', [{x: 50, y: 10}, {x: 200, y: 10}]), route('loop', 'h', 'h', [{x: 250, y: 10}, {x: 270, y: 10}, {x: 270, y: 40}, {x: 250, y: 40}])]);
  const f = sceneTransition(from, to, {align: 'none'}).at(0.25);
  assert.equal(f.routes.find(r => r.id === 'agg').opacity, 0.75);
  assert.equal(f.routes.find(r => r.id === 'x').opacity, 0.25);
  assert.equal(f.routes.find(r => r.id === 'loop').points.length, 4);
});

test('orthogonal routes: a curved loop takes the orthogonal loop of the other drawing, or a rectangle', () => {
  const diagonal = pts => pts.some((p, i) => i && p.x !== pts[i - 1].x && p.y !== pts[i - 1].y);
  const square = route('loop', 'h', 'h', [{x: 250, y: 10}, {x: 270, y: 10}, {x: 270, y: 40}, {x: 250, y: 40}]);
  const curved = route('loop', 'h', 'h', [{x: 250, y: 10}, {x: 265, y: 15}, {x: 270, y: 30}, {x: 250, y: 40}]);
  const at = (a, b, u) => sceneTransition(scene([box('h', 200, 0, 50, 50)], [a]), scene([box('h', 220, 0, 50, 50)], [b]), {align: 'none', routes: 'orthogonal'}).at(u).routes[0].points;
  for (const u of [0.25, 0.75]) {
    assert.ok(!diagonal(at(square, curved, u)), `square to curved at ${u}`);
    assert.ok(!diagonal(at(curved, curved, u)), `curved to curved at ${u}`);
  }
  assert.ok(diagonal(sceneTransition(scene([box('h', 200, 0, 50, 50)], [curved]), scene([box('h', 220, 0, 50, 50)], [curved]), {align: 'none'}).at(0.25).routes[0].points), 'other modes keep the curve');
});

test('determinism: the same t gives the same scene, in any order of calls; the inputs are not changed', () => {
  const from = fixture('bpmn-pools'), to = moved(from), keep = clone([from, to]);
  const tr = sceneTransition(from, to), again = sceneTransition(from, to);
  const a = tr.at(0.37);
  tr.at(0.9); tr.at(0.1);
  assert.deepEqual(tr.at(0.37), a);
  assert.deepEqual(again.at(0.37), a);
  assert.deepEqual([from, to], keep);
});

test('routes: "interpolate" moves the points of routes with as many points', () => {
  const from = scene([box('a', 0, 0, 20, 20), box('b', 100, 0, 20, 20)], [route('e', 'a', 'b', [{x: 20, y: 10}, {x: 60, y: 10}, {x: 100, y: 10}])]);
  const to = scene([box('a', 0, 0, 20, 20), box('b', 100, 0, 20, 20)], [route('e', 'a', 'b', [{x: 20, y: 10}, {x: 60, y: 50}, {x: 100, y: 10}])]);
  assert.equal(sceneTransition(from, to, {routes: 'interpolate'}).at(0.5).routes[0].points[1].y, 30);
  assert.equal(sceneTransition(from, to).at(0.5).routes[0].points.length, 2);
});

test('routes: "orthogonal" never draws a diagonal: interpolates equal shapes, else a two-bend route between the moving boxes', () => {
  const axis = pts => pts.every((p, i) => i === 0 || p.x === pts[i - 1].x || p.y === pts[i - 1].y);
  const a = [box('a', 0, 0, 20, 20), box('b', 100, 0, 20, 20)];
  const from = scene(a, [route('e', 'a', 'b', [{x: 20, y: 10}, {x: 60, y: 10}, {x: 60, y: 40}, {x: 100, y: 40}])]);
  // Same shape (H V H): interpolated, still axis-parallel.
  const same = scene([box('a', 0, 40, 20, 20), box('b', 100, 80, 20, 20)], [route('e', 'a', 'b', [{x: 20, y: 50}, {x: 70, y: 50}, {x: 70, y: 90}, {x: 100, y: 90}])]);
  const f1 = sceneTransition(from, same, {routes: 'orthogonal', align: 'none'}).at(0.5).routes[0].points;
  assert.equal(f1.length, 4); assert.ok(axis(f1));
  // Different point counts: a fresh two-bend route.
  const other = scene([box('a', 0, 40, 20, 20), box('b', 100, 80, 20, 20)], [route('e', 'a', 'b', [{x: 20, y: 50}, {x: 100, y: 90}])]);
  for (const t of [0.2, 0.5, 0.8]) {
    const pts = sceneTransition(from, other, {routes: 'orthogonal', align: 'none'}).at(t).routes[0].points;
    assert.ok(pts.length >= 3 && axis(pts), `t = ${t}`);
  }
  // A diagonal in either route: not interpolated.
  const pts = sceneTransition(other, from, {routes: 'orthogonal', align: 'none'}).at(0.5).routes[0].points;
  assert.ok(axis(pts));
  // Vertical case.
  const v = sceneTransition(scene([box('a', 0, 0, 20, 20), box('b', 10, 200, 20, 20)], [route('e', 'a', 'b', [{x: 10, y: 20}, {x: 20, y: 200}])]), scene([box('a', 0, 0, 20, 20), box('b', 50, 200, 20, 20)], []), {routes: 'orthogonal'}).at(0.5).routes[0].points;
  assert.ok(axis(v));
});

test('ease applies inside 0 < t < 1 only', () => {
  const from = scene([box('a', 0, 0, 20, 20)], []), to = scene([box('a', 100, 0, 20, 20)], []);
  const tr = sceneTransition(from, to, {align: 'none', ease: smoothstep});
  assert.equal(tr.at(0.25).nodes[0].bounds.x, 100 * smoothstep(0.25));
  assert.deepEqual(tr.at(1), to);
});

test('a frame is drawn by sceneToSvg unchanged', () => {
  const from = fixture('bpmn-pools'), to = moved(from);
  const svg = sceneToSvg(sceneTransition(from, to).at(0.5));
  assert.ok(svg.startsWith('<svg ') && svg.includes('data-route-id'));
  assert.equal(sceneToSvg(sceneTransition(from, to, {align: 'none'}).at(0)), sceneToSvg(from));
});

// ---- alignment ----

const similar = (s, k, dx, dy) => {
  const t = clone(s);
  for (const n of t.nodes) { n.bounds = {x: n.bounds.x * k + dx, y: n.bounds.y * k + dy, width: n.bounds.width * k, height: n.bounds.height * k}; }
  for (const r of t.routes) r.points = r.points.map(p => ({x: p.x * k + dx, y: p.y * k + dy}));
  t.bounds = {x: t.bounds.x * k + dx, y: t.bounds.y * k + dy, width: t.bounds.width * k, height: t.bounds.height * k};
  return t;
};

test('"shared" recovers a known offset and scale (real engine scene)', () => {
  const from = fixture('state-tcp'), to = similar(from, 2.5, -300, 120);
  const m = alignment(from, to);
  assert.ok(Math.abs(m.scale - 0.4) < 1e-9);
  const tr = sceneTransition(from, to);
  for (const n of from.nodes) {
    const b = tr.to.nodes.find(x => x.id === n.id).bounds;
    for (const k of ['x', 'y', 'width', 'height']) assert.ok(Math.abs(b[k] - n.bounds[k]) < 1e-6, `${n.id}.${k}`);
  }
  assert.deepEqual(tr.at(1), tr.to);
  assert.ok(Math.abs(tr.at(1).routes[0].points[0].x - from.routes[0].points[0].x) < 1e-6);
  const mid = tr.at(0.5), start = from.nodes[0].bounds;
  assert.ok(Math.abs(mid.nodes[0].bounds.x - start.x) < 1e-6, 'a pure similarity: nothing moves');
});

test('"shared" fits by least squares when the drawings differ, and the fit has no rotation', () => {
  const from = scene([box('a', 0, 0, 0, 0), box('b', 100, 0, 0, 0), box('c', 0, 100, 0, 0)], []);
  const to = scene([box('a', 10, 10, 0, 0), box('b', 30, 10, 0, 0), box('c', 10, 33, 0, 0)], []); // scale ~ 4.5 in the other direction, noisy
  const m = alignment(from, to);
  assert.ok(m.scale > 0);
  // the closed form minimises the squared distance: no other scale on the same centroids is better
  const err = s => from.nodes.reduce((e, n, i) => { const q = to.nodes[i].bounds, p = n.bounds, qm = {x: 50 / 3, y: 53 / 3}, pm = {x: 100 / 3, y: 100 / 3}; return e + (s * (q.x - qm.x) + pm.x - p.x) ** 2 + (s * (q.y - qm.y) + pm.y - p.y) ** 2; }, 0);
  assert.ok(err(m.scale) <= err(m.scale * 1.01) && err(m.scale) <= err(m.scale * 0.99));
});

test('fallback: fewer than two shared leaves aligns the centroids of the matched boxes; nothing shared is the identity', () => {
  const from = scene([box('g', 0, 0, 100, 100, {container: true}), box('x', 10, 10, 20, 20, {parentId: 'g'})], []);
  const to = scene([box('g', 500, 500, 100, 100, {container: true}), box('x', 510, 510, 20, 20, {parentId: 'g'}), box('y', 600, 600, 5, 5, {parentId: 'g'})], []);
  assert.deepEqual(alignment(from, to), {scale: 1, dx: -500, dy: -500});
  assert.deepEqual(alignment(from, scene([box('z', 3, 3, 1, 1)], [])), {scale: 1, dx: 0, dy: 0});
  const tr = sceneTransition(from, to);
  assert.deepEqual(tr.to.nodes[0].bounds, from.nodes[0].bounds);
  assert.deepEqual(sceneTransition(from, to, {align: 'none'}).to, to);
});

test('{anchor} puts the anchor node at the same centre; "none" and an identity map return `to` itself; a wrong anchor throws', () => {
  const from = scene([box('a', 0, 0, 20, 20), box('b', 100, 0, 20, 20)], []);
  const to = scene([box('a', 50, 50, 40, 40), box('b', 200, 50, 20, 20)], []);
  const tr = sceneTransition(from, to, {align: {anchor: 'a'}});
  assert.deepEqual(centre(tr.to.nodes[0].bounds), centre(from.nodes[0].bounds));
  assert.equal(tr.to.nodes[0].bounds.width, 40, 'an anchor only translates');
  assert.equal(sceneTransition(from, to, {align: 'none'}).to, to);
  assert.equal(sceneTransition(from, from).to, from);
  assert.throws(() => sceneTransition(from, to, {align: {anchor: 'nope'}}), /anchor/);
});

test('a frame keeps the order of `from`, so containers keep their colours in a multicolour sheet; parents still come first', () => {
  // `from` lists two containers depth first; a depth-sorted frame would swap the order of the second container and the first one's child.
  const from = scene([box('a', 0, 0, 200, 100, {container: true}), box('a1', 10, 10, 50, 30, {parentId: 'a'}), box('b', 0, 150, 200, 100, {container: true}), box('b1', 10, 160, 50, 30, {parentId: 'b'})], []);
  const to = clone(from);
  to.nodes.push(box('a2', 80, 10, 50, 30, {parentId: 'a'}));
  const ids = sceneTransition(from, to, {align: 'none'}).at(0.5).nodes.map(n => n.id);
  assert.deepEqual(ids, ['a', 'a1', 'b', 'b1', 'a2']);
});
