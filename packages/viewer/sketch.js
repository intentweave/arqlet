// Provisional (#1000): the geometry of the `sketch` look, one model for every renderer (renderSvg, the GPU far layer).
// Pure, no DOM, no dependency; our own small algorithm.
//
// A hand-drawn line is drawn twice, a little differently: the first stroke runs through the true points (the ends
// stay where they are, so arrowheads sit at the route's end and ports stay on the outline), with a seeded jitter on
// the points between; the second stroke is offset and jittered again. The jitter comes from the element's id, so a
// redraw, a hover or a pan gives the same picture, on every platform: a 32-bit FNV-1a hash of the id, a mulberry32
// stream (`Math.imul`), and only additions, multiplications and one division (exact in IEEE 754). No `sin`, `cos`
// or `Math.random`: the unit circle is a table.
//
// The band: with roughness r, every point of the first stroke lies at most r from the true point on each axis, every
// point of the second at most 2r; so a drawn point is never farther than `sketchBand(r)` (3r) from the true outline
// or route.

/** The farthest a drawn point is from the true route or outline, for a roughness. */
export const sketchBand = (roughness = 1) => 3 * roughness;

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
// Drawn numbers: two decimals (the ends of a route are written as they are).
const fmt = v => String(Math.round(v * 100) / 100);
const STEP = 40; // the longest stretch drawn without an extra point

// A polyline with extra points along its long segments (and one in the middle of the others), so that a straight line
// can wobble. Segments shorter than 10 stay as they are.
function densify(points, closed) {
  const out = [];
  const n = points.length, last = closed ? n : n - 1;
  for (let i = 0; i < last; i++) {
    const a = points[i], b = points[(i + 1) % n];
    out.push({x: a.x, y: a.y});
    const len = Math.hypot(b.x - a.x, b.y - a.y);
    const parts = len < 10 ? 1 : Math.max(2, Math.ceil(len / STEP));
    for (let k = 1; k < parts; k++) out.push({x: a.x + (b.x - a.x) * k / parts, y: a.y + (b.y - a.y) * k / parts});
  }
  if (!closed) out.push({x: points[n - 1].x, y: points[n - 1].y});
  return out;
}

/**
 * The two strokes of an open route: `line` through the true points (first and last exactly, the points between moved by
 * at most `roughness` on each axis) and `echo` beside it (at most twice that, its ends too). `echo` is null for fewer
 * than two points.
 */
export function sketchRoute(points, id, roughness = 1) {
  if (!points || points.length < 2) return {line: points ? points.map(p => ({x: p.x, y: p.y})) : [], echo: null};
  const base = densify(points, false), last = base.length - 1;
  const a = stream(sketchSeed(id, 1)), b = stream(sketchSeed(id, 2));
  const line = base.map((p, i) => (i === 0 || i === last ? {x: p.x, y: p.y} : {x: p.x + shake(a, roughness), y: p.y + shake(a, roughness)}));
  // The second stroke leans to one side for its whole length, and shakes a little on top of that.
  const lean = {x: shake(b, roughness), y: shake(b, roughness)};
  const echo = base.map(p => ({x: p.x + lean.x + shake(b, roughness), y: p.y + lean.y + shake(b, roughness)}));
  return {line, echo};
}

/**
 * The points a polyline element draws for a sketched route: the second stroke forward, then the first back and forth
 * again, so that one element holds both strokes and ends at the route's end (its arrowhead). With `single` (a dashed
 * route) only the first stroke.
 */
export function sketchPoints(points, id, roughness = 1, single = false) {
  const {line, echo} = sketchRoute(points, id, roughness);
  const all = !echo || single ? line : [...echo, ...[...line].reverse(), ...line];
  const ends = new Set([line[0], line[line.length - 1]]);
  return all.map(p => (ends.has(p) ? `${p.x},${p.y}` : `${fmt(p.x)},${fmt(p.y)}`)).join(' ');
}

/** The two strokes of a closed outline (points in order, not repeated at the end): same winding, same size of wobble. */
export function sketchOutline(points, id, roughness = 1) {
  const base = densify(points, true);
  const a = stream(sketchSeed(id, 3)), b = stream(sketchSeed(id, 4));
  const line = base.map(p => ({x: p.x + shake(a, roughness), y: p.y + shake(a, roughness)}));
  const lean = {x: shake(b, roughness), y: shake(b, roughness)};
  const echo = base.map(p => ({x: p.x + lean.x + shake(b, roughness), y: p.y + lean.y + shake(b, roughness)}));
  return {line, echo};
}

// A quarter of a unit circle in 22.5 degree steps, and the whole circle in 32 steps, as constants (no trigonometry).
const QUARTER = [[1, 0], [0.92388, 0.382683], [0.707107, 0.707107], [0.382683, 0.92388], [0, 1]];
const CIRCLE = (() => {
  const out = [];
  // First quadrant counted from the right going down (y grows downwards), then mirrored: 4 x 8 points.
  const q = [[1, 0], [0.980785, 0.19509], [0.92388, 0.382683], [0.83147, 0.55557], [0.707107, 0.707107], [0.55557, 0.83147], [0.382683, 0.92388], [0.19509, 0.980785]];
  for (const [x, y] of q) out.push([x, y]);
  for (const [x, y] of q) out.push([-y, x]);
  for (const [x, y] of q) out.push([-x, -y]);
  for (const [x, y] of q) out.push([y, -x]);
  return out;
})();

/** The corners of a (rounded) rectangle in order, clockwise on screen from the top left; corners are arcs of 5 points. */
export function rectOutline(r, radius = 0) {
  const c = Math.max(0, Math.min(radius, r.width / 2, r.height / 2));
  const x0 = r.x, y0 = r.y, x1 = r.x + r.width, y1 = r.y + r.height;
  if (c < 0.5) return [{x: x0, y: y0}, {x: x1, y: y0}, {x: x1, y: y1}, {x: x0, y: y1}];
  const out = [];
  // Clockwise from the top right: each corner is a quarter arc from one side to the next, centre and direction per corner.
  const arcs = [[x1 - c, y0 + c, ([cs, sn]) => [sn, -cs]], [x1 - c, y1 - c, ([cs, sn]) => [cs, sn]], [x0 + c, y1 - c, ([cs, sn]) => [-sn, cs]], [x0 + c, y0 + c, ([cs, sn]) => [-cs, -sn]]];
  for (const [cx, cy, at] of arcs) for (const q of QUARTER) { const [u, v] = at(q); out.push({x: cx + u * c, y: cy + v * c}); }
  return out;
}

/** The points of a circle (32 of them, from the right, clockwise on screen). */
export const circleOutline = (cx, cy, radius) => CIRCLE.map(([u, v]) => ({x: cx + u * radius, y: cy + v * radius}));

/**
 * Hatching inside a `rect` ({x, y, width, height}) or a circle ({cx, cy, r}): diagonal strokes `spacing` apart, drawn
 * 3 inside the outline, each end moved by at most `roughness` along the stroke. Segments `[x0, y0, x1, y1]`.
 */
export function sketchHatch(shape, id, roughness = 1, spacing = 7) {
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
 * What a resolved look asks for: `{roughness, hatch}` when its `strokeStyle` is `'sketch'`, else null. `roughness`
 * defaults to 1; `hatch` is a spacing (true: 7) or 0 for none.
 */
export function sketchOf(look) {
  if (look?.strokeStyle !== 'sketch') return null;
  const roughness = typeof look.roughness === 'number' && look.roughness >= 0 ? look.roughness : 1;
  const hatch = look.hatch === true ? 7 : typeof look.hatch === 'number' && look.hatch > 0 ? look.hatch : 0;
  return {roughness, hatch};
}

/** The two strokes of a node's outline: a box (rounded by `radius`), a disc, or a polygon outline given as points. */
export function sketchShape(kind, geometry, id, roughness = 1) {
  const base = kind === 'circle' ? circleOutline(geometry.cx, geometry.cy, geometry.r) : kind === 'polygon' ? geometry.points : rectOutline(geometry.rect, geometry.radius ?? 0);
  return sketchOutline(base, id, roughness);
}
