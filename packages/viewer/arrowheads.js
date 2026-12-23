// Provisional (#1152): the shapes of the ends of a route, one description for every renderer. A head is drawn in a box of
// 10 by 10 units (the tip at x = 10, the route arrives from the left along y = 5) that is scaled to `HEAD_SIZE` world
// units: renderSvg turns it into a marker, the GPU buffers into triangles. A hollow head (hollowTriangle, diamond) shows
// nothing of the route inside it: the route ends at the head's base (`trim`), the tip stays where the route ends.

/** The names of the shapes. `triangle` (filled) is the default. */
export const ARROW_SHAPES = Object.freeze(['triangle', 'hollowTriangle', 'open', 'diamond', 'filledDiamond', 'circle', 'none']);
/** The size of a head in world units. */
export const HEAD_SIZE = 8;
/** The width of the strokes of an outlined head, in box units. */
export const HEAD_STROKE = 1.5;

const TRI = [[0, 0], [10, 5], [0, 10]], DIAMOND = [[0, 5], [5, 0], [10, 5], [5, 10]];
// `fill`: filled polygon; `stroke`: outline, `closed` or not; `circle`: a filled disc; `tip`: where the route's end lies in the
// box (the default triangle keeps its first look: 9); `trim`: box units of the route that the head's inside hides.
const SHAPES = {
  triangle: {fill: TRI, tip: 9, trim: 0},
  hollowTriangle: {stroke: TRI, closed: true, tip: 10, trim: 10},
  open: {stroke: TRI, closed: false, tip: 10, trim: 0},
  diamond: {stroke: DIAMOND, closed: true, tip: 10, trim: 10},
  filledDiamond: {fill: DIAMOND, tip: 10, trim: 0},
  circle: {circle: [5, 5, 5], tip: 10, trim: 0},
};

/** The shape for a style value: `null` for `'none'`, a known name as it is, anything else (unset, unknown) the default `'triangle'`. */
export function arrowShapeOf(name) {
  if (name === 'none') return null;
  return SHAPES[name] ? name : 'triangle';
}

/** The description of a shape (see above), or undefined for `none`. */
export const shapeSpec = name => SHAPES[name];

/** How much of the route's end a head hides, in world units (0 for filled heads and the open arrow). */
export const trimOf = name => (SHAPES[name] ? SHAPES[name].trim * HEAD_SIZE / 10 : 0);

/**
 * `points` shortened by `start` at the first and `end` at the last point (world units), along the route. Not shortened at an end
 * whose last segment is shorter than the cut (the route keeps its direction there).
 */
export function trimPoints(points, start, end) {
  if (points.length < 2 || (!start && !end)) return points;
  const out = points.map(p => ({...p}));
  const cut = (a, b, by) => {
    const l = Math.hypot(out[b].x - out[a].x, out[b].y - out[a].y);
    if (by <= 0 || l <= by) return false;
    out[a] = {...out[a], x: out[a].x + (out[b].x - out[a].x) * by / l, y: out[a].y + (out[b].y - out[a].y) * by / l};
    return true;
  };
  // A zero-length end segment (a repeated point) is skipped to find the direction.
  const last = out.length - 1;
  let j = last - 1; while (j > 0 && out[j].x === out[last].x && out[j].y === out[last].y) j--;
  let s = 1; while (s < last && out[s].x === out[0].x && out[s].y === out[0].y) s++;
  if (end) cut(last, j, end);
  if (start) cut(0, s, start);
  return out;
}

/** Whether the head's trim applies at the end of `points` (the last segment is longer than the cut). */
export function trimFits(points, name, atStart = false) {
  const by = trimOf(name);
  if (!by || points.length < 2) return false;
  const [a, b] = atStart ? [points[0], points[1]] : [points.at(-1), points.at(-2)];
  return Math.hypot(a.x - b.x, a.y - b.y) > by;
}

/**
 * The triangles of a head of `name` at `end`, the end of a route that arrives in the direction (dx, dy) (before a hollow head
 * cut it short), as lists of three corners `[[x, y], ...]`; the tip lies at `end` (the default triangle 0.8 units beyond, as before).
 */
export function headTriangles(name, end, dx, dy) {
  const spec = SHAPES[name];
  if (!spec) return [];
  const len = Math.hypot(dx, dy) || 1, ux = dx / len, uy = dy / len, k = HEAD_SIZE / 10;
  const ref = spec.tip;
  const at = ([mx, my]) => { const u = (mx - ref) * k, v = (my - 5) * k; return [end.x + ux * u - uy * v, end.y + uy * u + ux * v]; };
  if (spec.fill) return spec.fill.length === 3 ? [spec.fill.map(at)] : [[spec.fill[0], spec.fill[1], spec.fill[2]].map(at), [spec.fill[0], spec.fill[2], spec.fill[3]].map(at)];
  if (spec.circle) {
    const [cx, cy, r] = spec.circle, n = 16, ring = [];
    for (let i = 0; i < n; i++) ring.push(at([cx + r * Math.cos(2 * Math.PI * i / n), cy + r * Math.sin(2 * Math.PI * i / n)]));
    const c = at([cx, cy]);
    return ring.map((p, i) => [c, p, ring[(i + 1) % n]]);
  }
  // An outline: every side a quad of `HEAD_STROKE` (box units) wide, as two triangles.
  const pts = spec.stroke, sides = [];
  for (let i = 0; i + 1 < pts.length; i++) sides.push([pts[i], pts[i + 1]]);
  if (spec.closed) sides.push([pts.at(-1), pts[0]]);
  const out = [];
  for (const [p, q] of sides) {
    const sx = q[0] - p[0], sy = q[1] - p[1], sl = Math.hypot(sx, sy), nx = -sy / sl * HEAD_STROKE / 2, ny = sx / sl * HEAD_STROKE / 2;
    const a = at([p[0] + nx, p[1] + ny]), b = at([p[0] - nx, p[1] - ny]), c = at([q[0] - nx, q[1] - ny]), d = at([q[0] + nx, q[1] + ny]);
    out.push([a, b, c], [a, c, d]);
  }
  return out;
}

/** The SVG markup of a head as `{tag, attrs}` children of a marker (viewBox 0 0 10 10), `colour` the ink. */
export function headElements(name, colour) {
  const spec = SHAPES[name];
  const d = pts => 'M ' + pts.map(p => p.join(' ')).join(' L ');
  if (spec.fill) return [{tag: 'path', attrs: {d: d(spec.fill) + ' z', fill: colour}}];
  if (spec.circle) return [{tag: 'circle', attrs: {cx: spec.circle[0], cy: spec.circle[1], r: spec.circle[2], fill: colour}}];
  return [{tag: 'path', attrs: {d: d(spec.stroke) + (spec.closed ? ' z' : ''), fill: 'none', stroke: colour, 'stroke-width': HEAD_STROKE, 'stroke-linejoin': 'miter'}}];
}
