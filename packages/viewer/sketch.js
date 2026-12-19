// Provisional (#1000): the geometry of the `sketch` look, one model for every renderer (renderSvg, the GPU far layer).
// Pure, no DOM, no dependency; our own small algorithm.
//
// A hand-drawn line is drawn twice, a little differently: the first stroke runs through the true points (the ends
// stay where they are, so arrowheads sit at the route's end and ports stay on the outline), with a seeded jitter on
// the points between; the second stroke is offset and jittered again. The jitter comes from the element's id, so a
// redraw, a hover or a pan gives the same picture, on every platform: a 32-bit FNV-1a hash of the id, a mulberry32
// stream (`Math.imul`), and only additions, multiplications and one division (exact in IEEE 754). No `sin`, `cos`
// or `Math.random`: arcs are sampled with a rational parametrisation.
//
// The band: with roughness r (clamped to 0..10), every point of the first stroke lies at most r from the true point on
// each axis, every point of the second at most 2r; so a drawn point is never farther than 3r from the sampled outline or
// route, and `sketchBand(r)` adds the error of sampling arcs and of rounding.

/** The largest roughness: anything above it (and Infinity) is drawn as this. */
export const MAX_ROUGHNESS = 10;
// A usable roughness: a number in 0..MAX_ROUGHNESS; NaN and negative values are 0 (no wobble), Infinity the maximum, anything
// that is not a number the default 1.
const clampRoughness = r => (typeof r !== 'number' ? 1 : r >= 0 ? Math.min(r, MAX_ROUGHNESS) : 0);
/** The most an arc of the true outline is cut by when it is sampled (the sagitta of its chords), in units. */
export const SAMPLING_ERROR = 0.25;
/**
 * The farthest a drawn point (and the middle of a drawn stroke) is from the true route or outline: 3 times the
 * roughness (clamped to 0..10), plus the sampling error of arcs (0.25) and of the two decimals the drawing is written
 * with (0.01).
 */
export const sketchBand = (roughness = 1) => 3 * clampRoughness(roughness) + SAMPLING_ERROR + 0.01;

// FNV-1a over the text (code units), mixed with a salt.
function hash(text, salt) {
  let h = 0x811c9dc5 ^ Math.imul(salt, 0x9e3779b1);
  for (let i = 0; i < text.length; i++) { h ^= text.charCodeAt(i); h = Math.imul(h, 0x01000193); }
  h ^= h >>> 15; h = Math.imul(h, 0x2c1b3c6d); h ^= h >>> 12; h = Math.imul(h, 0x297a2d39); h ^= h >>> 15;
  return h >>> 0;
}
/** The seed of an element's strokes: a 32-bit hash of its id. */
export const sketchSeed = (id, salt = 0) => hash(String(id ?? ''), salt);

// mulberry32: a float in [0, 1) per call.
function stream(seed) {
  let s = seed >>> 0;
  return () => {
    s = (s + 0x6d2b79f5) >>> 0;
    let t = Math.imul(s ^ (s >>> 15), s | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
// A jitter in [-amount, amount], rounded to 1/1000 and never beyond the amount, so the band holds exactly.
const shake = (next, amount) => Math.max(-amount, Math.min(amount, Math.round((next() * 2 - 1) * amount * 1000) / 1000));
// Drawn numbers: two decimals (points that stay exactly where the true route is are written as they are).
const fmt = v => String(Math.round(v * 100) / 100);
const STEP = 40; // the longest stretch drawn without an extra point
const length = (a, b) => Math.sqrt((b.x - a.x) * (b.x - a.x) + (b.y - a.y) * (b.y - a.y)); // a square root, as it decides point counts and must be exact everywhere

// A polyline with extra points along its long segments (and one in the middle of the others), so that a straight line
// can wobble. Segments shorter than 10 stay as they are. A point keeps `exact` when the input had it.
function densify(points, closed) {
  const out = [];
  const n = points.length, last = closed ? n : n - 1;
  for (let i = 0; i < last; i++) {
    const a = points[i], b = points[(i + 1) % n];
    out.push({x: a.x, y: a.y, ...(a.exact ? {exact: true} : {})});
    const len = length(a, b);
    const parts = len < 10 ? 1 : Math.max(2, Math.ceil(len / STEP));
    for (let k = 1; k < parts; k++) out.push({x: a.x + (b.x - a.x) * k / parts, y: a.y + (b.y - a.y) * k / parts});
  }
  if (!closed) out.push({x: points[n - 1].x, y: points[n - 1].y, ...(points[n - 1].exact ? {exact: true} : {})});
  return out;
}

// The route with a stub on its first and its last segment: a point on the true segment, 6 units (a third of a short
// segment) from the end. Those four points stay exactly where they are, so the last stretch into an end runs along the
// true segment: an arrowhead (or a start marker) points the way the route does.
function withStubs(points) {
  const n = points.length, out = points.map(p => ({x: p.x, y: p.y}));
  const stub = (end, from, at) => {
    const len = length(end, from);
    if (!(len > 1e-9)) return null;
    const d = Math.min(6, len / 3);
    return {x: end.x + (from.x - end.x) * d / len, y: end.y + (from.y - end.y) * d / len, exact: true, at};
  };
  const first = stub(points[0], points[1]), lastStub = stub(points[n - 1], points[n - 2]);
  out[0].exact = true; out[n - 1].exact = true;
  const result = [];
  out.forEach((p, i) => {
    result.push(p);
    if (i === 0 && first) result.push({x: first.x, y: first.y, exact: true});
    if (i === n - 2 && lastStub) result.push({x: lastStub.x, y: lastStub.y, exact: true});
  });
  return result;
}

/**
 * The two strokes of an open route. `line` runs through the true points: its first and last points, and a stub on each
 * end segment, are exact (so an arrowhead points the way the route does); the points between move by at most
 * `roughness` on each axis. `echo` lies beside it: it starts and ends where the route does, and between moves by at most
 * twice `roughness`. `roughness` is clamped to 0..10 (negative and NaN: 0). `echo` is null for fewer than two points.
 */
export function sketchRoute(points, id, roughness = 1) {
  if (!points || points.length < 2) return {line: points ? points.map(p => ({x: p.x, y: p.y})) : [], echo: null};
  const r = clampRoughness(roughness);
  const base = densify(withStubs(points), false), last = base.length - 1;
  const a = stream(sketchSeed(id, 1)), b = stream(sketchSeed(id, 2));
  const line = base.map(p => (p.exact ? p : {x: p.x + shake(a, r), y: p.y + shake(a, r)}));
  // The second stroke leans to one side for its whole length, and shakes a little on top of that.
  const lean = {x: shake(b, r), y: shake(b, r)};
  const echo = base.map((p, i) => (i === 0 || i === last ? {x: p.x, y: p.y, exact: true} : {x: p.x + lean.x + shake(b, r), y: p.y + lean.y + shake(b, r)}));
  return {line: line.map((p, i) => (i === 0 || i === last ? {x: p.x, y: p.y, exact: true} : p)), echo};
}

/**
 * The points a polyline element draws for a sketched route: the first stroke, the second back, the first again: one
 * element holds both strokes, starts at the route's start along its true first segment and ends at its end along its
 * true last segment (the markers sit there, and nothing else carries one). With `single` (a dashed route) only the
 * first stroke.
 */
export function sketchPoints(points, id, roughness = 1, single = false) {
  const {line, echo} = sketchRoute(points, id, roughness);
  const all = !echo || single ? line : [...line, ...[...echo].reverse(), ...line];
  return all.map(p => (p.exact ? `${p.x},${p.y}` : `${fmt(p.x)},${fmt(p.y)}`)).join(' ');
}

/** The two strokes of a closed outline (points in order, not repeated at the end): same winding, same size of wobble. `roughness` is clamped as in `sketchRoute`. */
export function sketchOutline(points, id, roughness = 1) {
  const r = clampRoughness(roughness);
  const base = densify(points, true);
  const a = stream(sketchSeed(id, 3)), b = stream(sketchSeed(id, 4));
  const line = base.map(p => ({x: p.x + shake(a, r), y: p.y + shake(a, r)}));
  const lean = {x: shake(b, r), y: shake(b, r)};
  const echo = base.map(p => ({x: p.x + lean.x + shake(b, r), y: p.y + lean.y + shake(b, r)}));
  return {line, echo};
}

// A quarter of a unit circle from (0, -1) clockwise to (1, 0) in `n` steps, by the rational parametrisation
// ((1 - t^2) / (1 + t^2), 2t / (1 + t^2)): only additions, multiplications and divisions, so the same on every platform.
// Its chords are at most c / (2 n^2) from the arc for radius c, so n comes from the radius: the sampling error stays
// below SAMPLING_ERROR (up to a radius of about 2000; beyond that the steps are capped at 128).
const arcSteps = c => Math.min(128, Math.max(4, Math.ceil(Math.sqrt(2 * c / SAMPLING_ERROR) / 2 + 1e-9)));
function quarter(c) {
  const n = arcSteps(c), out = [];
  for (let k = 0; k <= n; k++) { const t = k / n, d = 1 + t * t; out.push([2 * t / d, (1 - t * t) / d]); }
  return out; // (sin-like, cos-like): from the top (0, 1) to the right (1, 0)
}

/**
 * The corners of a (rounded) rectangle in order, clockwise on screen, starting at the top right corner's arc (at its top
 * end, on the top side) and ending on the top side's left end. A corner is an arc sampled so that its chords are at most
 * 0.25 from the true arc.
 */
export function rectOutline(r, radius = 0) {
  const c = Math.max(0, Math.min(radius, r.width / 2, r.height / 2));
  const x0 = r.x, y0 = r.y, x1 = r.x + r.width, y1 = r.y + r.height;
  if (c < 0.5) return [{x: x0, y: y0}, {x: x1, y: y0}, {x: x1, y: y1}, {x: x0, y: y1}];
  const out = [], q = quarter(c);
  // Each corner runs from one side to the next: (u, v) from the quarter, as the arc's direction vector from the centre.
  const arcs = [[x1 - c, y0 + c, ([s, t]) => [s, -t]], [x1 - c, y1 - c, ([s, t]) => [t, s]], [x0 + c, y1 - c, ([s, t]) => [-s, t]], [x0 + c, y0 + c, ([s, t]) => [-t, -s]]];
  for (const [cx, cy, at] of arcs) for (const p of q) { const [u, v] = at(p); out.push({x: cx + u * c, y: cy + v * c}); }
  return out;
}

/** The points of a circle, from the top, clockwise on screen, sampled like the arcs of `rectOutline`. */
export function circleOutline(cx, cy, radius) {
  const q = quarter(radius), out = [];
  // Four quarters from the top: top -> right, right -> bottom, bottom -> left, left -> top; each without its last point.
  const turn = [([s, t]) => [s, -t], ([s, t]) => [t, s], ([s, t]) => [-s, t], ([s, t]) => [-t, -s]];
  for (const at of turn) for (let k = 0; k < q.length - 1; k++) { const [u, v] = at(q[k]); out.push({x: cx + u * radius, y: cy + v * radius}); }
  return out;
}

/**
 * Hatching inside a `rect` ({x, y, width, height}) or a circle ({cx, cy, r}): diagonal strokes `spacing` apart, drawn
 * 3 inside the outline, each end moved by at most `roughness` along the stroke. Segments `[x0, y0, x1, y1]`.
 */
export function sketchHatch(shape, id, roughness = 1, spacing = 7) {
  roughness = clampRoughness(roughness);
  const next = stream(sketchSeed(id, 5)), gap = Math.max(2, spacing), inset = 3, out = [];
  if (shape.r !== undefined) {
    const R = shape.r - inset;
    if (R <= 0) return out;
    // Lines x + y = c; the chord's half length along x is sqrt(R^2 - d^2) / sqrt(2) with d the distance from the centre.
    const mid = shape.cx + shape.cy;
    for (let c = mid - R * Math.SQRT2 + gap / 2; c < mid + R * Math.SQRT2; c += gap) {
      const d = (c - mid) * Math.SQRT1_2, h = Math.sqrt(Math.max(0, R * R - d * d)) * Math.SQRT1_2, xm = (c + shape.cx - shape.cy) / 2;
      out.push(stroke(xm - h, c - (xm - h), xm + h, c - (xm + h), next, roughness));
    }
    return out;
  }
  const x0 = shape.x + inset, y0 = shape.y + inset, x1 = shape.x + shape.width - inset, y1 = shape.y + shape.height - inset;
  if (x1 <= x0 || y1 <= y0) return out;
  for (let c = x0 + y0 + gap / 2; c < x1 + y1; c += gap) {
    const xa = Math.max(x0, c - y1), xb = Math.min(x1, c - y0);
    if (xb - xa < 1) continue;
    out.push(stroke(xa, c - xa, xb, c - xb, next, roughness));
  }
  return out;
}
function stroke(ax, ay, bx, by, next, roughness) {
  // Moved along the stroke only, so a hatch stays inside the shape it fills (the ends were 3 inside).
  const along = () => shake(next, roughness * 0.5 * Math.SQRT1_2);
  const ta = along(), tb = along();
  return [ax + ta, ay - ta, bx + tb, by - tb];
}

/** The path data of closed outlines: `M x y L … Z` for each. */
export const sketchPath = polygons => polygons.map(p => `M${p.map(q => `${fmt(q.x)} ${fmt(q.y)}`).join(' L')} Z`).join(' ');
/** The path data of hatch segments. */
export const hatchPath = segments => segments.map(([a, b, c, d]) => `M${fmt(a)} ${fmt(b)} L${fmt(c)} ${fmt(d)}`).join(' ');

/**
 * What a resolved look asks for: `{roughness, hatch}` when its `strokeStyle` is `'sketch'`, else null. `roughness` is a
 * number clamped to 0..10 (default 1; negative and NaN: 0, no wobble; Infinity: 10); `hatch` is a spacing (true: 7) or 0
 * for none.
 */
export function sketchOf(look) {
  if (look?.strokeStyle !== 'sketch') return null;
  const hatch = look.hatch === true ? 7 : typeof look.hatch === 'number' && look.hatch > 0 && look.hatch < Infinity ? look.hatch : 0;
  return {roughness: look.roughness === undefined ? 1 : clampRoughness(look.roughness), hatch};
}

/** The true outline of a node's shape: a box (rounded by `radius`), a disc, or a polygon given as points. */
export function shapeOutline(kind, geometry) {
  return kind === 'circle' ? circleOutline(geometry.cx, geometry.cy, geometry.r) : kind === 'polygon' ? geometry.points : rectOutline(geometry.rect, geometry.radius ?? 0);
}

/** The two strokes of a node's outline: a box (rounded by `radius`), a disc, or a polygon outline given as points. */
export function sketchShape(kind, geometry, id, roughness = 1) {
  return sketchOutline(shapeOutline(kind, geometry), id, roughness);
}
