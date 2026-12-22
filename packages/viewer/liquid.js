// Provisional (#1097): liquid bridges between the connected discs of an overview. Two discs that share edges are joined by one closed
// shape: an arc of each circle and two cubic curves between them, as a drop of liquid pulled between the discs. Pure (no DOM, no engine
// call); the page draws the paths. The shape is derived here from circle tangents and cubic Bezier curves; no third-party code.
//
// The math, in the frame of the pair (x along the axis from the first centre to the second, y to the left of it):
// - The upper curve starts at P1 on circle 1 and ends at P2 on circle 2. Both lie at the same height h above the axis, so P1 =
//   (r1 cos f1, h) with sin f1 = h / r1, and P2 = (d - r2 cos f2, h) with sin f2 = h / r2.
// - The tangent of circle 1 at P1 that points towards the axis and the other disc is t1 = (sin f1, -cos f1); at P2 it is t2 = (-sin f2, -cos f2).
//   The control points are P1 + k t1 and P2 + k t2, so the curve leaves both circles along their tangent (it is G1 with the arcs).
// - The curve's middle is (P1 + 3 C1 + 3 C2 + P2) / 8, so its height, the neck's half width, is w = h - 3k (cos f1 + cos f2) / 8.
//   With the handle length k = KAPPA * g, g = d - r1 cos f1 - r2 cos f2 (the length of the bridge between the attach points), the
//   height h for a wanted neck w is found by bisection; the left side of w(h) = wanted grows with h.
// - The lower curve is the mirror image about the axis. Arcs close the shape the long way round each circle (large arc, sweep 0 in
//   the pair's frame, which is counter-clockwise on screen once the frame is rotated back).
// A wanted neck wider than the discs allow (h is at most HMAX of the smaller radius) gives a narrower, still positive neck. The neck must
// stay above zero: if it does not (discs too far apart for their size) there is no bridge.

/** Distance between the discs' circles, relative to the smaller radius, up to which a bridge is made. */
export const BRIDGE_REACH = 1.5;
/** The neck's half width never exceeds this share of the smaller radius. */
export const NECK_CAP = 0.6;
/** The neck's half width of one edge, as a share of the smaller radius; it grows with the square root of the count. */
export const NECK_BASE = 0.14;
const KAPPA = 0.4;
const HMAX = 0.95;
const f = v => Math.round(v * 1000) / 1000;

/** Half width of the neck for `count` connections between discs whose smaller radius is `rMin`: square-root scale, capped, 0 for no connection. */
export function neckHalfWidth(count, rMin) {
  return count > 0 ? Math.min(NECK_CAP, NECK_BASE * Math.sqrt(count)) * rMin : 0;
}

/**
 * The bridge between circles `a` and `b` (`{x, y, r}`) for `count` connections, or `null` when there is no bridge: no connection, one
 * disc holds the other or they overlap (they already merge), or they are farther apart than `BRIDGE_REACH` times the smaller radius.
 * Touching discs are bridged. Returns `{path, neck, curves}`: `path` (SVG path data, closed), `neck` the half width at the middle, `curves` the two
 * cubic curves as four points each `[P0, C1, C2, P3]` (the first from circle `a` to circle `b` on the left of the axis, the second from circle `b` back to `a`).
 */
export function bridge(a, b, count) {
  const dx = b.x - a.x, dy = b.y - a.y, d = Math.hypot(dx, dy);
  const rMin = Math.min(a.r, b.r);
  if (!(count > 0) || d < a.r + b.r - 1e-9 * (a.r + b.r) || d - a.r - b.r > BRIDGE_REACH * rMin) return null;
  const want = neckHalfWidth(count, rMin);
  const cos = (h, r) => Math.sqrt(Math.max(0, 1 - (h / r) ** 2));
  const gap = h => d - a.r * cos(h, a.r) - b.r * cos(h, b.r);
  const neck = h => h - 3 * KAPPA * gap(h) * (cos(h, a.r) + cos(h, b.r)) / 8;
  let lo = 0, hi = HMAX * rMin;
  if (neck(hi) < want) lo = hi; else for (let i = 0; i < 60; i++) { const mid = (lo + hi) / 2; if (neck(mid) < want) lo = mid; else hi = mid; }
  const h = lo > 0 ? lo : hi;
  const w = neck(h);
  if (!(w > 1e-6 * rMin)) return null;
  const ca = cos(h, a.r), cb = cos(h, b.r), k = KAPPA * gap(h);
  const ux = dx / d, uy = dy / d;
  const at = (x, y) => ({x: a.x + x * ux - y * uy, y: a.y + x * uy + y * ux});
  const P1 = [a.r * ca, h], P2 = [d - b.r * cb, h];
  const up = [at(...P1), at(P1[0] + k * h / a.r, h - k * ca), at(P2[0] - k * h / b.r, h - k * cb), at(...P2)];
  const flip = ([x, y]) => [x, -y];
  const down = [at(...flip(P2)), at(P2[0] - k * h / b.r, -(h - k * cb)), at(P1[0] + k * h / a.r, -(h - k * ca)), at(...flip(P1))];
  const p = q => `${f(q.x)} ${f(q.y)}`;
  const path = `M ${p(up[0])} C ${p(up[1])} ${p(up[2])} ${p(up[3])} A ${f(b.r)} ${f(b.r)} 0 1 0 ${p(down[0])} C ${p(down[1])} ${p(down[2])} ${p(down[3])} A ${f(a.r)} ${f(a.r)} 0 1 0 ${p(up[0])} Z`;
  return {path, neck: w, curves: [up, down]};
}

/** `n + 1` points along a cubic curve `[P0, C1, C2, P3]`. */
export function sampleCurve([p0, c1, c2, p3], n) {
  const out = [];
  for (let i = 0; i <= n; i++) {
    const t = i / n, s = 1 - t;
    out.push({x: s * s * s * p0.x + 3 * s * s * t * c1.x + 3 * s * t * t * c2.x + t * t * t * p3.x, y: s * s * s * p0.y + 3 * s * s * t * c1.y + 3 * s * t * t * c2.y + t * t * t * p3.y});
  }
  return out;
}

const segmentDistance = (p, a, b) => {
  const vx = b.x - a.x, vy = b.y - a.y, l = vx * vx + vy * vy;
  const t = l === 0 ? 0 : Math.max(0, Math.min(1, ((p.x - a.x) * vx + (p.y - a.y) * vy) / l));
  return Math.hypot(p.x - a.x - t * vx, p.y - a.y - t * vy);
};
const holds = (outer, inner) => Math.hypot(outer.x - inner.x, outer.y - inner.y) + inner.r <= outer.r + 1e-9;

/**
 * Whether a disc of `others` is in the way of `bridge` between `a` and `b`: it touches the shape (the boundary curves, sampled, or the
 * line of centres between the attach points). A disc that holds `a` or `b` (a parent) or is held by one of them (a child) is not in the
 * way, and neither are `a` and `b` themselves.
 */
export function bridgeBlocked(shape, a, b, others, margin = 0) {
  const samples = shape.curves.flatMap(c => sampleCurve(c, 24));
  const left = shape.curves[0][0], right = shape.curves[0][3];
  const l2 = shape.curves[1][3], r2 = shape.curves[1][0];
  const axisFrom = {x: (left.x + l2.x) / 2, y: (left.y + l2.y) / 2}, axisTo = {x: (right.x + r2.x) / 2, y: (right.y + r2.y) / 2};
  for (const o of others) {
    if (o === a || o === b || holds(o, a) || holds(o, b) || holds(a, o) || holds(b, o)) continue;
    if (segmentDistance(o, axisFrom, axisTo) < o.r + margin + shape.neck || samples.some(s => Math.hypot(s.x - o.x, s.y - o.y) < o.r + margin)) return true;
  }
  return false;
}

/**
 * The drawing plan of an overview answer, one entry per connected pair of discs, in the order the pairs first appear:
 * `{a, b, count, forward, backward, kind, width, bridge?, route?}`. `count` sums the pair's edges by weight (`edgeWeight`, else 1; edges
 * of a disc to itself are left out); `forward` is whether an edge goes from `a` to `b`, `backward` from `b` to `a` (a < b by index);
 * `kind` is `bridge` (a free bridge, with its `bridge` shape), `band` (a thick band along the engine's route, `route` the flat points)
 * or `line` (a straight line: far apart or blocked, and the answer has no route for it); `width` is the full width of a band or line.
 * `options.margin` keeps a bridge that far from a third disc.
 */
export function liquidPlan(overview, {margin = 0} = {}) {
  const {x, y, r, edges, edgeWeight} = overview;
  const discs = Array.from(r, (radius, i) => ({x: x[i], y: y[i], r: radius}));
  const byPair = new Map();
  for (let k = 0; k + 1 < edges.length; k += 2) {
    const s = edges[k], t = edges[k + 1];
    if (s === t) continue;
    const a = Math.min(s, t), b = Math.max(s, t), key = a * discs.length + b;
    let pair = byPair.get(key);
    if (!pair) byPair.set(key, pair = {a, b, count: 0, forward: false, backward: false, routes: []});
    pair.count += edgeWeight?.[k / 2] ?? 1;
    if (s === a) pair.forward = true; else pair.backward = true;
    const set = overview.routes?.edges, i = k / 2;
    if (set && set.starts[i + 1] - set.starts[i] >= 2) pair.routes.push({reverse: s !== a, points: set.points.slice(2 * set.starts[i], 2 * set.starts[i + 1])});
  }
  const plan = [];
  for (const {a, b, count, forward, backward, routes} of byPair.values()) {
    const rMin = Math.min(discs[a].r, discs[b].r);
    const width = 2 * Math.max(neckHalfWidth(count, rMin), 0.04 * rMin);
    const shape = bridge(discs[a], discs[b], count);
    const entry = {a, b, count, forward, backward, width};
    if (shape && !bridgeBlocked(shape, discs[a], discs[b], discs, margin)) plan.push({...entry, kind: 'bridge', bridge: shape});
    else if (routes.length) {
      const route = routes[0];
      let points = route.points;
      if (route.reverse) { const flipped = []; for (let i = points.length - 2; i >= 0; i -= 2) flipped.push(points[i], points[i + 1]); points = flipped; }
      plan.push({...entry, kind: 'band', route: points});
    } else plan.push({...entry, kind: 'line'});
  }
  return plan;
}
