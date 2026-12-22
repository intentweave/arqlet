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

/**
 * The bundled path of one edge between discs `s` and `t`: `{path, segments, controls}`, from the centre of `s` to the centre of `t`.
 * `beta` in [0, 1] is the strength (default `DEFAULT_BETA`; 0 gives the straight line).
 */
export function bundlePath(overview, s, t, beta = DEFAULT_BETA) {
  const controls = straighten(treePath(overview, s, t), beta);
  const segments = splineSegments(controls);
  return {path: segmentsPath(segments), segments, controls};
}

/**
 * One bundled path per edge of an overview answer (`edges` as flat source target index pairs; `parent`, `x`, `y`): a list of
 * `{edge, source, target, weight, path}` in the order of the edges, edges of a disc to itself left out. The direction is the edge's: the path
 * runs from the source to the target.
 */
export function bundleEdges(overview, {beta = DEFAULT_BETA} = {}) {
  const out = [];
  const {edges, edgeWeight} = overview;
  for (let k = 0; k + 1 < edges.length; k += 2) {
    const source = edges[k], target = edges[k + 1];
    if (source === target) continue;
    out.push({edge: k / 2, source, target, weight: edgeWeight?.[k / 2] ?? 1, path: bundlePath(overview, source, target, beta).path});
  }
  return out;
}
