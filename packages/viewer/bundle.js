// Provisional (#1109): hierarchical edge bundling for an overview. Each edge runs from its source disc up the container hierarchy to the
// lowest common ancestor and down to its target disc, as a smooth curve through the centres of the discs on that path; edges that share
// ancestors share part of the way and so bundle into strands. Pure (no DOM, no engine call); the page draws the paths. The curve is derived
// here from the uniform cubic B-spline; no third-party code.
//
// The math:
// - The control polygon of an edge is P_0 .. P_n, the centres on the tree path (source, its ancestors up to the common ancestor, the ancestors
//   of the target down to it, target). Two roots have no common ancestor: the path passes through a virtual root at the mean of the root centres.
// - The strength beta in [0, 1] pulls the polygon straight: P'_i = beta P_i + (1 - beta) (P_0 + i / n (P_n - P_0)). With beta = 0 every point
//   lies on the chord from source to target, so the curve is that straight line; with beta = 1 it follows the hierarchy fully.
// - The curve is the uniform cubic B-spline over the polygon with its end points tripled (so it starts at P_0 and ends at P_n). A window of
//   four consecutive points Q0 Q1 Q2 Q3 of a uniform cubic B-spline is the cubic Bezier from (Q0 + 4 Q1 + Q2) / 6 to (Q1 + 4 Q2 + Q3) / 6 with
//   the handles (2 Q1 + Q2) / 3 and (Q1 + 2 Q2) / 3; consecutive windows join with a continuous second derivative.

/** The default bundling strength: Holten's value, strongly bundled and still readable. */
export const DEFAULT_BETA = 0.85;
const f = v => Math.round(v * 1000) / 1000;

/** The chain of node `i` and its ancestors, `i` first (a cycle in `parent` ends the chain). */
function chainUp(parent, i) {
  const out = [];
  for (let p = i; p >= 0 && out.length <= parent.length; p = parent[p]) out.push(p);
  return out;
}

/** The control polygon (centres) of an edge from disc `s` to disc `t`: `[{x, y}, ...]`, `s` first and `t` last. */
export function treePath(overview, s, t) {
  const {x, y, parent} = overview;
  const up = chainUp(parent, s), down = chainUp(parent, t);
  const inDown = new Map(down.map((n, k) => [n, k]));
  const at = n => ({x: x[n], y: y[n]});
  let k = up.findIndex(n => inDown.has(n));
  if (k >= 0) return [...up.slice(0, k + 1), ...down.slice(0, inDown.get(up[k])).reverse()].map(at);
  const roots = [up[up.length - 1], down[down.length - 1]];
  const virtual = {x: (x[roots[0]] + x[roots[1]]) / 2, y: (y[roots[0]] + y[roots[1]]) / 2};
  return [...up.map(at), virtual, ...down.slice().reverse().map(at)];
}

/** The polygon pulled towards the chord by `1 - beta` (`beta` is clamped to [0, 1]). */
export function straighten(points, beta) {
  const b = Math.min(1, Math.max(0, Number.isFinite(beta) ? beta : DEFAULT_BETA)), n = points.length - 1;
  const a = points[0], z = points[n];
  return points.map((p, i) => ({x: b * p.x + (1 - b) * (a.x + i / n * (z.x - a.x)), y: b * p.y + (1 - b) * (a.y + i / n * (z.y - a.y))}));
}

/** The cubic Bezier segments `[P0, C1, C2, P3]` of the clamped uniform cubic B-spline over `points` (at least two). */
export function splineSegments(points) {
  const n = points.length;
  const q = [points[0], points[0], ...points, points[n - 1], points[n - 1]];
  const mix = (w, ...p) => ({x: p.reduce((s, c, i) => s + w[i] * c.x, 0), y: p.reduce((s, c, i) => s + w[i] * c.y, 0)});
  const out = [];
  for (let i = 0; i + 3 < q.length; i++) {
    const [q0, q1, q2, q3] = [q[i], q[i + 1], q[i + 2], q[i + 3]];
    out.push([mix([1 / 6, 4 / 6, 1 / 6], q0, q1, q2), mix([0, 2 / 3, 1 / 3], q0, q1, q2), mix([0, 1 / 3, 2 / 3], q0, q1, q2), mix([1 / 6, 4 / 6, 1 / 6], q1, q2, q3)]);
  }
  return out;
}

/** SVG path data of `segments` (cubic Bezier segments that join end to start). */
export function segmentsPath(segments) {
  const p = c => `${f(c.x)} ${f(c.y)}`;
  return `M ${p(segments[0][0])}` + segments.map(([, c1, c2, e]) => ` C ${p(c1)} ${p(c2)} ${p(e)}`).join('');
}

const TRIM_SAMPLES = 48;      // samples per Bezier segment when looking for where the strand leaves the source disc and enters the target disc
const lerp = (a, b, t) => ({x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t});
/** The point of a cubic Bezier segment at `t`. */
function cubicAt([p0, c1, c2, p3], t) {
  const u = 1 - t, a = u * u * u, b = 3 * u * u * t, c = 3 * u * t * t, d = t * t * t;
  return {x: a * p0.x + b * c1.x + c * c2.x + d * p3.x, y: a * p0.y + b * c1.y + c * c2.y + d * p3.y};
}
/** The cubic Bezier segment split at `t` (de Casteljau): `[left, right]`. */
export function splitCubic([p0, c1, c2, p3], t) {
  const a = lerp(p0, c1, t), b = lerp(c1, c2, t), c = lerp(c2, p3, t), d = lerp(a, b, t), e = lerp(b, c, t), m = lerp(d, e, t);
  return [[p0, a, d, m], [m, e, c, p3]];
}
/**
 * The strand cut where it leaves the disc (`cs`, radius `rs`) and where it enters the disc (`ct`, `rt`): the part of the chain of segments from
 * the first point at distance `rs` from `cs` (the first time it is that far out) to the last point at distance `rt` from `ct`. The distance is
 * found on a fine sampling and refined by bisection. A strand that never leaves the source disc, or never enters the target disc (an edge to an
 * ancestor: the strand stays inside it), keeps that end as it is. Returns `{segments, from, to}`; `from` and `to` tell which ends were cut.
 */
export function trimSegments(segments, cs, rs, ct, rt) {
  const n = segments.length, dist = (c, p) => Math.hypot(p.x - c.x, p.y - c.y);
  const at = u => { const k = Math.min(n - 1, Math.floor(u)); return cubicAt(segments[k], u - k); };
  const steps = n * TRIM_SAMPLES, par = i => (i * n) / steps;
  // The point between `inside` and `outside` (parameters) where `isOut` turns true, found by bisection; returns the parameter on the outside.
  const bisect = (inside, outside, isOut) => { let a = inside, b = outside; for (let k = 0; k < 40; k++) { const m = (a + b) / 2; if (isOut(at(m))) b = m; else a = m; } return b; };
  let start = 0, end = n, from = false, to = false;
  if (rs > 0) for (let i = 0; i <= steps; i++) if (dist(cs, at(par(i))) >= rs) { if (i > 0) { start = bisect(par(i - 1), par(i), p => dist(cs, p) >= rs); from = true; } break; }
  if (rt > 0) for (let i = steps; i >= 0; i--) if (dist(ct, at(par(i))) >= rt) { if (i < steps) { end = bisect(par(i + 1), par(i), p => dist(ct, p) >= rt); to = true; } break; }
  if (end <= start) return {segments, from: false, to: false};
  const out = [];
  for (let k = Math.floor(start); k < Math.ceil(end) && k < n; k++) {
    let seg = segments[k], lo = Math.max(start, k) - k, hi = Math.min(end, k + 1) - k;
    if (hi - lo < 1e-12) continue;
    if (hi < 1) seg = splitCubic(seg, hi)[0];
    if (lo > 0) seg = splitCubic(seg, hi < 1 ? lo / hi : lo)[1];
    out.push(seg);
  }
  return out.length ? {segments: out, from, to} : {segments, from: false, to: false};
}

/**
 * The bundled path of one edge between discs `s` and `t`: `{path, segments, controls, trimmed}`. `beta` in [0, 1] is the strength (default `DEFAULT_BETA`;
 * 0 gives the straight line). `trim` (default on, needs `overview.r`) cuts the strand where it leaves the source disc and enters the target disc,
 * so it starts and ends on the discs' boundaries; without it the path runs from centre to centre. `offset` moves every control point by that
 * vector (the two strands of a pair with edges both ways are offset to opposite sides).
 */
export function bundlePath(overview, s, t, beta = DEFAULT_BETA, {trim = true, offset = null} = {}) {
  let controls = straighten(treePath(overview, s, t), beta);
  if (offset) controls = controls.map(p => ({x: p.x + offset.x, y: p.y + offset.y}));
  let segments = splineSegments(controls), trimmed = false;
  if (trim && overview.r) {
    const cut = trimSegments(segments, {x: overview.x[s], y: overview.y[s]}, overview.r[s], {x: overview.x[t], y: overview.y[t]}, overview.r[t]);
    segments = cut.segments; trimmed = cut.from && cut.to;
  }
  return {path: segmentsPath(segments), segments, controls, trimmed};
}

/**
 * One bundled path per edge of an overview answer (`edges` as flat source target index pairs; `parent`, `x`, `y`, `r`): a list of
 * `{edge, source, target, weight, path, trimmed, bothWays}` in the order of the edges, edges of a disc to itself left out. The direction is the edge's: the path
 * runs from the source to the target. Where a pair has edges both ways (`bothWays`) each direction is its own strand, offset to its own side of the
 * pair's chord by `max(0.12 * the smaller radius, separation)`; options: `beta`, `trim` (default true), `separation` (units, default 0).
 */
export function bundleEdges(overview, {beta = DEFAULT_BETA, trim = true, separation = 0} = {}) {
  const out = [];
  const {edges, edgeWeight, x, y, r} = overview;
  const directed = new Set();
  for (let k = 0; k + 1 < edges.length; k += 2) if (edges[k] !== edges[k + 1]) directed.add(`${edges[k]}>${edges[k + 1]}`);
  for (let k = 0; k + 1 < edges.length; k += 2) {
    const source = edges[k], target = edges[k + 1];
    if (source === target) continue;
    const bothWays = directed.has(`${target}>${source}`);
    let offset = null;
    if (bothWays) {
      const a = Math.min(source, target), b = Math.max(source, target), dx = x[b] - x[a], dy = y[b] - y[a], len = Math.hypot(dx, dy) || 1;
      const d = Math.max(0.12 * Math.min(r?.[source] ?? 0, r?.[target] ?? 0), separation) * (source === a ? 1 : -1);
      offset = {x: (-dy / len) * d, y: (dx / len) * d};
    }
    const b = bundlePath(overview, source, target, beta, {trim, offset});
    out.push({edge: k / 2, source, target, weight: edgeWeight?.[k / 2] ?? 1, path: b.path, trimmed: b.trimmed, bothWays});
  }
  return out;
}
