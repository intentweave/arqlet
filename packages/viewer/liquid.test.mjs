// Tests of the liquid bridges (liquid.js, #1097): tangent at both circles, closed, no self-intersection, neck monotone and capped,
// no bridge for discs far apart, touching and overlapping discs, blocked bridges, the plan of an overview.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {bridge, neckHalfWidth, bridgeBlocked, liquidPlan, sampleCurve, BRIDGE_REACH, NECK_CAP} from './liquid.js';

const A = {x: 0, y: 0, r: 10}, B = {x: 30, y: 0, r: 10};
const dist = (p, c) => Math.hypot(p.x - c.x, p.y - c.y);
const rotate = (c, a) => ({x: c.x * Math.cos(a) - c.y * Math.sin(a), y: c.x * Math.sin(a) + c.y * Math.cos(a), r: c.r});

test('a bridge is tangent to both circles at its four attach points', () => {
  for (const [a, b, count] of [[A, B, 1], [A, B, 9], [A, {x: 14, y: 10, r: 4}, 3], [{x: 5, y: -3, r: 3}, {x: 20, y: 7, r: 12}, 20], [A, {x: 20.5, y: 0, r: 10}, 2]]) {
    const s = bridge(a, b, count);
    assert.ok(s, 'a bridge');
    const [up, down] = s.curves;
    for (const [p, q, circle] of [[up[0], up[1], a], [up[3], up[2], b], [down[0], down[1], b], [down[3], down[2], a]]) {
      assert.ok(Math.abs(dist(p, circle) - circle.r) < 1e-9, 'the attach point is on the circle');
      const tangent = {x: q.x - p.x, y: q.y - p.y};
      const radius = {x: p.x - circle.x, y: p.y - circle.y};
      const cos = (tangent.x * radius.x + tangent.y * radius.y) / Math.hypot(tangent.x, tangent.y) / circle.r;
      assert.ok(Math.abs(cos) < 1e-9, `the handle is perpendicular to the radius (${cos})`);
    }
  }
});

test('the path is closed, has two arcs and two cubic curves, and starts and ends where it should', () => {
  const s = bridge(A, B, 4);
  assert.match(s.path, /^M [-\d.]+ [-\d.]+ C .+ A 10 10 0 1 \d [-\d.]+ [-\d.]+ C .+ A 10 10 0 1 \d [-\d.]+ [-\d.]+ Z$/);
  assert.equal((s.path.match(/ C /g) ?? []).length, 2);
  assert.equal((s.path.match(/ A /g) ?? []).length, 2);
  const first = s.path.match(/^M (\S+) (\S+)/);
  assert.ok(Math.abs(Number(first[1]) - s.curves[0][0].x) < 1e-3);
});

test('the boundary does not intersect itself and stays outside both discs; the neck is where it says', () => {
  for (const [a, b, count] of [[A, B, 1], [A, B, 50], [{x: 0, y: 0, r: 20}, {x: 20, y: 12, r: 3}, 5], [{x: 0, y: 0, r: 5}, {x: 11, y: 0, r: 5}, 3]]) {
    const s = bridge(a, b, count);
    assert.ok(s);
    const [up, down] = s.curves.map(c => sampleCurve(c, 80));
    // The curves are mirror images about the axis between the centres, so the two do not meet while the upper one stays on its side.
    const ux = (b.x - a.x) / Math.hypot(b.x - a.x, b.y - a.y), uy = (b.y - a.y) / Math.hypot(b.x - a.x, b.y - a.y);
    const side = p => (p.x - a.x) * -uy + (p.y - a.y) * ux;
    for (const p of up) assert.ok(side(p) > 0, 'the upper curve stays on its side of the axis');
    for (const p of down) assert.ok(side(p) < 0, 'the lower curve stays on its side of the axis');
    for (const p of [...up, ...down]) { assert.ok(dist(p, a) >= a.r - 1e-6); assert.ok(dist(p, b) >= b.r - 1e-6); }
    // No edge of the sampled polygon crosses another (two curves, joined by the arcs outside both discs).
    const poly = [...up, ...down];
    for (let i = 0; i + 1 < poly.length; i++) for (let j = i + 2; j + 1 < poly.length; j++) {
      if (i === 0 && j + 2 === poly.length) continue; // the closing chord, next to the first
      assert.ok(!segmentsCross(poly[i], poly[i + 1], poly[j], poly[j + 1]), `segments ${i} and ${j} cross`);
    }
    const mid = sampleCurve(s.curves[0], 2)[1];
    assert.ok(Math.abs(Math.abs(side(mid)) - s.neck) < 1e-9, 'neck is the half width at the middle of the curve');
  }
});
function segmentsCross(p, q, r, s) {
  const o = (a, b, c) => Math.sign((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x));
  return o(p, q, r) !== o(p, q, s) && o(r, s, p) !== o(r, s, q);
}

test('the result does not depend on the rotation of the pair', () => {
  const s0 = bridge(A, B, 6);
  for (const angle of [0.3, 1.7, -2.4]) {
    const s = bridge(rotate(A, angle), rotate(B, angle), 6);
    assert.ok(Math.abs(s.neck - s0.neck) < 1e-9);
  }
});

test('the neck width grows with the count, never shrinks, and is capped by the smaller disc', () => {
  let last = 0;
  for (const count of [1, 2, 3, 5, 8, 13, 40, 100, 1000, 1e6]) {
    const w = neckHalfWidth(count, 10);
    assert.ok(w >= last, `${count}`);
    assert.ok(w <= NECK_CAP * 10 + 1e-12);
    last = w;
  }
  assert.ok(neckHalfWidth(4, 10) > neckHalfWidth(1, 10));
  assert.equal(neckHalfWidth(1e9, 10), NECK_CAP * 10);
  assert.equal(neckHalfWidth(0, 10), 0);
  let before = 0;
  for (const count of [1, 2, 4, 9, 16, 30, 60]) { const s = bridge(A, B, count); assert.ok(s.neck >= before - 1e-12, `drawn neck at ${count}`); before = s.neck; }
  assert.ok(bridge(A, B, 30).neck > bridge(A, B, 1).neck);
  assert.ok(bridge(A, B, 1e9).neck <= 10);
});

test('no bridge for discs farther apart than the reach, relative to their radii', () => {
  const reach = BRIDGE_REACH * 10;
  assert.ok(bridge(A, {x: 20 + reach - 0.01, y: 0, r: 10}, 3));
  assert.equal(bridge(A, {x: 20 + reach + 0.01, y: 0, r: 10}, 3), null);
  // The reach is relative to the smaller disc: a large disc with a small one far away has none.
  assert.equal(bridge({x: 0, y: 0, r: 100}, {x: 150, y: 0, r: 2}, 3), null);
  assert.equal(bridge(A, B, 0), null);
});

test('touching discs get a bridge; overlapping and nested discs get none', () => {
  const touch = bridge(A, {x: 20, y: 0, r: 10}, 4);
  assert.ok(touch);
  for (const p of [...sampleCurve(touch.curves[0], 40), ...sampleCurve(touch.curves[1], 40)]) assert.ok(dist(p, A) >= 10 - 1e-6 && dist(p, {x: 20, y: 0}) >= 10 - 1e-6);
  assert.equal(bridge(A, {x: 15, y: 0, r: 10}, 4), null);
  assert.equal(bridge(A, {x: 2, y: 0, r: 3}, 4), null);
  assert.equal(bridge(A, A, 4), null);
});

test('a third disc in the way blocks a bridge; one off to the side, or around both ends, does not', () => {
  const s = bridge(A, B, 3);
  assert.ok(bridgeBlocked(s, A, B, [{x: 15, y: 0, r: 2}]));
  assert.ok(bridgeBlocked(s, A, B, [{x: 15, y: 6, r: 4}]));
  assert.ok(!bridgeBlocked(s, A, B, [{x: 15, y: 30, r: 3}]));
  assert.ok(!bridgeBlocked(s, A, B, [A, B]));
  // A disc that holds both discs (a parent) and a disc held by one of them (a child) are not in the way.
  assert.ok(!bridgeBlocked(s, A, B, [{x: 15, y: 0, r: 60}, {x: 1, y: 1, r: 3}]));
});

test('the plan: a bridge per connected pair, counted by edge weight, direction kept, every other pair is faint (along the route if there is one)', () => {
  const overview = {
    x: [0, 30, 15, 70], y: [0, 0, 0, 0], r: [10, 10, 2, 10],
    edges: [0, 1, 1, 0, 0, 1, 0, 3, 2, 2], edgeWeight: [1, 1, 2, 1, 1],
    routes: {edges: {starts: [0, 2, 2, 2, 2, 2], points: [0, 0, 30, 0]}},
  };
  const plan = liquidPlan(overview);
  assert.equal(plan.length, 2);
  const [p01, p03] = plan;
  assert.deepEqual([p01.a, p01.b, p01.count, p01.forward, p01.backward], [0, 1, 4, true, true]);
  assert.equal(p01.kind, 'faint', 'the small disc between them blocks the bridge');
  assert.deepEqual(p01.route, [0, 0, 30, 0], 'the engine route is kept for the faint line');
  assert.deepEqual([p03.a, p03.b, p03.count, p03.forward, p03.backward], [0, 3, 1, true, false]);
  assert.equal(p03.kind, 'faint', 'too far apart');
  assert.equal(p03.route, undefined, 'and no route of the engine: a straight line');
  assert.ok(plan.every(e => e.kind === 'bridge' || e.kind === 'faint') && plan.every(e => !('width' in e)), 'no thick bands');
  const free = liquidPlan({x: [0, 30], y: [0, 0], r: [10, 10], edges: [1, 0, 0, 1]});
  assert.equal(free[0].kind, 'bridge');
  assert.deepEqual([free[0].a, free[0].b, free[0].forward, free[0].backward], [0, 1, true, true]);
  assert.ok(free[0].bridge.path.endsWith('Z'));
});

test('many pairs (fixed seed): every bridge is valid, outside the discs and on its side of the axis', () => {
  let seed = 12345;
  const rnd = () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648;
  let made = 0;
  for (let n = 0; n < 2000; n++) {
    const a = {x: rnd() * 50, y: rnd() * 50, r: 1 + rnd() * 20}, b = {x: rnd() * 50, y: rnd() * 50, r: 1 + rnd() * 20};
    const s = bridge(a, b, 1 + Math.floor(rnd() * 40));
    if (!s) continue;
    made++;
    const d = Math.hypot(b.x - a.x, b.y - a.y), ux = (b.x - a.x) / d, uy = (b.y - a.y) / d;
    assert.ok(s.neck > 0 && s.neck <= Math.min(a.r, b.r));
    for (const [i, c] of s.curves.entries()) for (const p of sampleCurve(c, 30)) {
      assert.ok(dist(p, a) >= a.r - 1e-6 && dist(p, b) >= b.r - 1e-6);
      const side = (p.x - a.x) * -uy + (p.y - a.y) * ux;
      assert.ok(i === 0 ? side > -1e-9 : side < 1e-9);
    }
  }
  assert.ok(made > 100);
});
