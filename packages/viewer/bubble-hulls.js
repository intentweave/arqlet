// Provisional (#1107): soft group hulls ("bubble sets") for organic drawings. A group of boxes is enclosed by one smooth, closed contour that
// keeps clear of the boxes of other groups where it can and stays connected: members far apart are joined by a narrow neck that follows the
// edges between them. Pure (no DOM, no engine call); the page draws the paths. The method is derived here from a scalar field on a grid
// thresholded with marching squares; no third-party code (the name "bubble sets" is the visual idea of grouping by a soft region, not a source).
//
// The steps, per group, on a grid of samples `cell` apart that covers the members and a border:
// 1. Core: a sample is core when its cell touches a member's box, or lies within `margin` of one and not near a non-member. The core is the
//    set the contour must enclose. Every member box lies inside the core by construction.
// 2. Necks: the core is made one 4-connected piece. While it has several pieces, a Dijkstra search from the first piece to the nearest other
//    one finds the cheapest way over the grid: a sample costs 1, 0.3 close to an edge between two members (so a neck follows the edges), and
//    a lot more inside a non-member's box (so it goes round). The way, widened to `neck`, becomes core.
// 3. Field: 1 on the core, falling to 0 over `reach` with the distance to the core (smoothstep; the distance is blurred over `blur` for a round outline), times a factor that falls to 0 over `reach`
//    towards the boxes of non-members (core exempt). The contour is the level 1/2 of the field: it lies about `reach / 2` outside the core.
// 4. Contour: marching squares with linear interpolation, the loops chained, the largest one the outline (others inside it are holes), two
//    rounds of corner cutting for softness. If the cutting would leave a member's box outside the outline, the uncut outline is kept.
// 5. Separation (decision of 2026-12-22): hulls of unrelated groups (no member in common) do not overlap. The groups are done in order; the samples
//    inside the outline of an earlier unrelated group (one sample more all round) are forbidden to a later one: its core does not grow into them, its
//    field is 0 there, and a neck pays a lot to cross them. Boxes of non-members keep `clearance` of every outline (the field is 0 nearer than that),
//    so the core of a later group never meets an earlier hull. Nested groups (a member in common) may overlap: the inner hull lies in the outer one.
// Cost: O(cells) per group plus one search per extra piece; deterministic (no random numbers, fixed order, integer-valued sort keys only).

/** Defaults of `bubbleHulls`, in the units of the boxes. */
export const DEFAULTS = {cell: 8, margin: 14, reach: 60, neck: 8, smooth: 2, blur: 24, clearance: 30};
const NEAR_NON_MEMBER = 3;      // core is not grown next to a non-member nearer than this
const COST_BLOCKED = 40;         // a sample inside a non-member's box costs this much for a neck
const COST_GUIDE = 0.3;          // a sample next to an edge between two members
const COST_CLEAR = 6;            // a sample nearer than `clearance` to a non-member's box (a neck keeps clear of boxes)
const COST_CLAIMED = 1000;       // a sample inside the hull of an unrelated group (a neck avoids it unless there is no other way)
const CLAIM_KEY = 1 << 20;       // global lattice index -> number key of the claims
const smooth01 = t => { const u = Math.min(1, Math.max(0, t)); return u * u * (3 - 2 * u); };

/** Whether `p` is inside the polygon `poly` (even-odd rule; points of the border count as outside or inside arbitrarily). */
export function pointInPolygon(p, poly) {
  let inside = false;
  for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
    const a = poly[i], b = poly[j];
    if ((a.y > p.y) !== (b.y > p.y) && p.x < ((b.x - a.x) * (p.y - a.y)) / (b.y - a.y) + a.x) inside = !inside;
  }
  return inside;
}
/** Signed area (positive when the points run clockwise on screen: y down). */
export function polygonArea(poly) {
  let a = 0;
  for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) a += (poly[j].x + poly[i].x) * (poly[i].y - poly[j].y);
  return a / 2;
}
/** SVG path data of closed polygons (one subpath each), one decimal; use `fill-rule: evenodd` when there are holes. */
export function hullPath(polygons) {
  const r = v => Math.round(v * 10) / 10;
  return polygons.filter(p => p.length > 2).map(p => `M ${p.map(q => `${r(q.x)} ${r(q.y)}`).join(' L ')} Z`).join(' ');
}

// Felzenszwalb's squared distance transform of a binary grid: for every sample the squared distance (in samples) to the nearest `on` sample.
function distanceTransform(on, nx, ny) {
  const INF = 1e12, g = new Float64Array(nx * ny);
  for (let k = 0; k < g.length; k++) g[k] = on[k] ? 0 : INF;
  const pass = (n, get, set) => {
    const v = new Int32Array(n), z = new Float64Array(n + 1), f = new Float64Array(n);
    for (let i = 0; i < n; i++) f[i] = get(i);
    let k = 0; v[0] = 0; z[0] = -INF; z[1] = INF;
    for (let q = 1; q < n; q++) {
      let s;
      for (;;) {
        s = ((f[q] + q * q) - (f[v[k]] + v[k] * v[k])) / (2 * q - 2 * v[k]);
        if (s <= z[k] && k > 0) k--; else break;
      }
      if (s <= z[k]) { v[k] = q; z[k] = -INF; z[k + 1] = INF; continue; }
      k++; v[k] = q; z[k] = s; z[k + 1] = INF;
    }
    k = 0;
    for (let q = 0; q < n; q++) { while (z[k + 1] < q) k++; set(q, (q - v[k]) ** 2 + f[v[k]]); }
  };
  for (let j = 0; j < ny; j++) pass(nx, i => g[j * nx + i], (i, d) => { g[j * nx + i] = d; });
  for (let i = 0; i < nx; i++) pass(ny, j => g[j * nx + i], (j, d) => { g[j * nx + i] = d; });
  return g;
}

// Box blur (three passes: close to a Gaussian) of the distance field (squared distances are turned to distances and back), for rounder outlines.
function softenDistance(d2, nx, ny, r) {
  const d = Float64Array.from(d2, Math.sqrt), t = new Float64Array(d.length);
  const pass = (src, dst, along, across, n, m) => {
    for (let a = 0; a < m; a++) for (let i = 0; i < n; i++) {
      let sum = 0, cnt = 0;
      for (let k = Math.max(0, i - r); k <= Math.min(n - 1, i + r); k++) { sum += src[along(k, a)]; cnt++; }
      dst[along(i, a)] = sum / cnt;
    }
  };
  const row = (i, j) => j * nx + i, col = (j, i) => j * nx + i;
  for (let round = 0; round < 3; round++) { pass(d, t, row, null, nx, ny); pass(t, d, col, null, ny, nx); }
  for (let k = 0; k < d.length; k++) d2[k] = d[k] * d[k];
}

// A binary heap of [priority, value] pairs, ties by value, so the search is deterministic.
class Heap {
  constructor() { this.a = []; }
  get size() { return this.a.length; }
  less(x, y) { return x[0] < y[0] || (x[0] === y[0] && x[1] < y[1]); }
  push(item) {
    const a = this.a; a.push(item);
    for (let i = a.length - 1; i > 0;) { const p = (i - 1) >> 1; if (!this.less(a[i], a[p])) break; [a[i], a[p]] = [a[p], a[i]]; i = p; }
  }
  pop() {
    const a = this.a, top = a[0], last = a.pop();
    if (a.length) {
      a[0] = last;
      for (let i = 0; ;) {
        const l = 2 * i + 1, r = l + 1; let m = i;
        if (l < a.length && this.less(a[l], a[m])) m = l;
        if (r < a.length && this.less(a[r], a[m])) m = r;
        if (m === i) break;
        [a[i], a[m]] = [a[m], a[i]]; i = m;
      }
    }
    return top;
  }
}

function components(core, nx, ny) {
  const label = new Int32Array(nx * ny).fill(-1); let count = 0;
  for (let s = 0; s < core.length; s++) {
    if (!core[s] || label[s] >= 0) continue;
    const stack = [s]; label[s] = count;
    while (stack.length) {
      const k = stack.pop(), i = k % nx, j = (k - i) / nx;
      for (const [di, dj] of [[1, 0], [-1, 0], [0, 1], [0, -1]]) {
        const a = i + di, b = j + dj;
        if (a < 0 || b < 0 || a >= nx || b >= ny) continue;
        const n = b * nx + a;
        if (core[n] && label[n] < 0) { label[n] = count; stack.push(n); }
      }
    }
    count++;
  }
  return {label, count};
}

// Marching squares at level `t`: the closed loops (arrays of points) of the region where `field >= t`. The grid has a border of zeros.
function contourLoops(field, nx, ny, x0, y0, cell, t) {
  const inside = (i, j) => field[j * nx + i] >= t;
  const point = new Map();                     // edge key -> point
  const at = (i1, j1, i2, j2) => {             // the point on the lattice edge between samples (i1, j1) and (i2, j2)
    const key = `${i1},${j1}:${i2},${j2}`;
    let p = point.get(key);
    if (!p) {
      const f1 = field[j1 * nx + i1], f2 = field[j2 * nx + i2], u = f1 === f2 ? 0.5 : (t - f1) / (f2 - f1);
      p = {x: x0 + (i1 + (i2 - i1) * u) * cell, y: y0 + (j1 + (j2 - j1) * u) * cell, key};
      point.set(key, p);
    }
    return p;
  };
  const links = new Map();
  const join = (p, q) => { for (const [a, b] of [[p, q], [q, p]]) { const l = links.get(a.key); if (l) l.push(b); else links.set(a.key, [b]); } };
  for (let j = 0; j + 1 < ny; j++) for (let i = 0; i + 1 < nx; i++) {
    const a = inside(i, j), b = inside(i + 1, j), c = inside(i + 1, j + 1), d = inside(i, j + 1);
    const top = () => at(i, j, i + 1, j), right = () => at(i + 1, j, i + 1, j + 1), bottom = () => at(i, j + 1, i + 1, j + 1), left = () => at(i, j, i, j + 1);
    const code = (a ? 1 : 0) | (b ? 2 : 0) | (c ? 4 : 0) | (d ? 8 : 0);
    if (code === 0 || code === 15) continue;
    const centre = (field[j * nx + i] + field[j * nx + i + 1] + field[(j + 1) * nx + i + 1] + field[(j + 1) * nx + i]) / 4 >= t;
    switch (code) {
      case 1: case 14: join(left(), top()); break;
      case 2: case 13: join(top(), right()); break;
      case 3: case 12: join(left(), right()); break;
      case 4: case 11: join(right(), bottom()); break;
      case 6: case 9: join(top(), bottom()); break;
      case 7: case 8: join(left(), bottom()); break;
      case 5: if (centre) { join(left(), bottom()); join(top(), right()); } else { join(left(), top()); join(right(), bottom()); } break;
      case 10: if (centre) { join(left(), top()); join(right(), bottom()); } else { join(left(), bottom()); join(top(), right()); } break;
      default: break;
    }
  }
  const loops = [], seen = new Set();
  for (const key of [...links.keys()].sort()) {
    if (seen.has(key)) continue;
    const loop = []; let prev = null, cur = point.get(key);
    while (cur && !seen.has(cur.key)) {
      seen.add(cur.key); loop.push({x: cur.x, y: cur.y});
      const next = links.get(cur.key).find(n => n !== prev && !seen.has(n.key)) ?? null;
      prev = cur; cur = next;
    }
    if (loop.length > 2) loops.push(loop);
  }
  return loops;
}

// Douglas-Peucker on a closed loop (split at the two points farthest apart), so straight stretches keep their ends only.
function simplify(poly, tol) {
  if (poly.length < 8) return poly;
  const dist = (p, a, b) => { const l = Math.hypot(b.x - a.x, b.y - a.y) || 1e-9; return Math.abs((b.x - a.x) * (a.y - p.y) - (a.x - p.x) * (b.y - a.y)) / l; };
  let b = 0, most = -1;
  for (let k = 1; k < poly.length; k++) { const d = Math.hypot(poly[k].x - poly[0].x, poly[k].y - poly[0].y); if (d > most) { most = d; b = k; } }
  const second = poly.slice(b).concat(poly.slice(0, 1));
  const kept = [];
  const half = (pts, tail) => {
    const mark = new Uint8Array(pts.length); mark[0] = mark[pts.length - 1] = 1;
    const go = (i, j) => {
      let far = -1, best = tol;
      for (let k = i + 1; k < j; k++) { const d = dist(pts[k], pts[i], pts[j]); if (d > best) { best = d; far = k; } }
      if (far >= 0) { mark[far] = 1; go(i, far); go(far, j); }
    };
    go(0, pts.length - 1);
    return pts.filter((_, k) => mark[k] && (tail || k < pts.length - 1));
  };
  kept.push(...half(poly.slice(0, b + 1), false), ...half(second, false));
  return kept;
}

// Corner cutting (Chaikin): each corner is replaced by two points a quarter of the way along its sides.
function chaikin(poly, rounds) {
  let p = poly;
  for (let r = 0; r < rounds; r++) {
    const q = [];
    for (let i = 0; i < p.length; i++) {
      const a = p[i], b = p[(i + 1) % p.length];
      q.push({x: 0.75 * a.x + 0.25 * b.x, y: 0.75 * a.y + 0.25 * b.y}, {x: 0.25 * a.x + 0.75 * b.x, y: 0.25 * a.y + 0.75 * b.y});
    }
    p = q;
  }
  return p;
}

const rectCorners = r => [{x: r.x, y: r.y}, {x: r.x + r.width, y: r.y}, {x: r.x + r.width, y: r.y + r.height}, {x: r.x, y: r.y + r.height}];
const segmentSamples = (pts, step) => {
  const out = [];
  for (let k = 0; k + 1 < pts.length; k++) {
    const a = pts[k], b = pts[k + 1], n = Math.max(1, Math.ceil(Math.hypot(b.x - a.x, b.y - a.y) / step));
    for (let s = 0; s <= n; s++) out.push({x: a.x + ((b.x - a.x) * s) / n, y: a.y + ((b.y - a.y) * s) / n});
  }
  return out;
};

/**
 * One soft hull per group. `boxes`: `{id, x, y, width, height}` (every box in the same coordinates; the members and the others, which the hull
 * avoids); `groups`: `{id, members: [box ids]}`; `guides`: edges, `{source, target, points?}` (box ids; the polyline of the edge's route, or the
 * line between the box centres), which the necks follow. Returns, in the groups' order, `{id, outline, holes, path, members, outside, nonMembers,
 * necks, smoothed}`: `outline` the closed polygon, `holes` the polygons cut out of it (a non-member surrounded), `path` the SVG path data of both
 * (draw it with `fill-rule: evenodd`), `outside` the members whose box is not wholly inside the outline (empty), `nonMembers` the other boxes whose
 * centre is inside it (to be minimised), `necks` the joins made, `smoothed` whether the corner cutting was kept.
 */
export function bubbleHulls({boxes, groups, guides = [], options = {}}) {
  const o = {...DEFAULTS, ...options};
  const byId = new Map(boxes.map(b => [b.id, b]));
  const memberSets = groups.map(g => new Set(g.members));
  const claims = [];                                         // per finished group: the global lattice samples inside its outline (and the ring round them)
  const rectDist = (b, x, y) => Math.hypot(Math.max(b.x - x, 0, x - (b.x + b.width)), Math.max(b.y - y, 0, y - (b.y + b.height)));
  return groups.map((group, index) => {
    const members = group.members.map(id => byId.get(id)).filter(Boolean);
    const memberIds = new Set(members.map(m => m.id));
    const others = boxes.filter(b => !memberIds.has(b.id));
    const unrelated = groups.map((_, h) => h).filter(h => h < index && claims[h] && !group.members.some(id => memberSets[h].has(id)));
    if (!members.length) return {id: group.id, outline: [], holes: [], path: '', members: 0, outside: [], nonMembers: [], necks: 0, smoothed: false};
    const pad = o.margin + o.reach + 2 * o.cell;
    let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
    for (const m of members) { minX = Math.min(minX, m.x); minY = Math.min(minY, m.y); maxX = Math.max(maxX, m.x + m.width); maxY = Math.max(maxY, m.y + m.height); }
    // The grid also holds the boxes of others that stand in the way (touch the members' extent), so that a neck can go round them.
    const [ex0, ey0, ex1, ey1] = [minX - pad, minY - pad, maxX + pad, maxY + pad];
    for (const b of others) if (b.x < ex1 && b.x + b.width > ex0 && b.y < ey1 && b.y + b.height > ey0) {
      minX = Math.min(minX, b.x); minY = Math.min(minY, b.y); maxX = Math.max(maxX, b.x + b.width); maxY = Math.max(maxY, b.y + b.height);
    }
    const x0 = Math.floor((minX - pad) / o.cell) * o.cell, y0 = Math.floor((minY - pad) / o.cell) * o.cell;
    const nx = Math.ceil((maxX + pad - x0) / o.cell) + 1, ny = Math.ceil((maxY + pad - y0) / o.cell) + 1;
    const px = i => x0 + i * o.cell, py = j => y0 + j * o.cell;
    const near = (b, x, y, d) => x >= b.x - d && x <= b.x + b.width + d && y >= b.y - d && y <= b.y + b.height + d;
    // Samples inside a non-member box (and the samples near one), the samples forbidden by earlier unrelated hulls, and the core.
    const blocked = new Uint8Array(nx * ny), nearOther = new Uint8Array(nx * ny), forbidden = new Uint8Array(nx * ny), core = new Uint8Array(nx * ny);
    const gi0 = Math.round(x0 / o.cell), gj0 = Math.round(y0 / o.cell);
    for (const h of unrelated) for (const key of claims[h]) {
      const gj = Math.floor(key / CLAIM_KEY), i = key - gj * CLAIM_KEY - CLAIM_KEY / 2 - gi0, j = gj - CLAIM_KEY / 2 - gj0;
      if (i >= 0 && j >= 0 && i < nx && j < ny) forbidden[j * nx + i] = 1;
    }
    for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) {
      const x = px(i), y = py(j), k = j * nx + i;
      let dn = Infinity, dm = Infinity;
      for (const b of others) { const d = rectDist(b, x, y); if (d < dn) dn = d; }
      for (const m of members) { const d = rectDist(m, x, y); if (d < dm) dm = d; }
      if (dn <= 0) blocked[k] = 1;
      if (dn < o.clearance) nearOther[k] = 1;
      if (dm <= o.cell / 2 || (dm <= o.margin && dm < dn - NEAR_NON_MEMBER && !forbidden[k])) core[k] = 1;
    }
    // The edges between two members guide the necks.
    const guide = new Uint8Array(nx * ny);
    for (const e of guides) {
      if (!memberIds.has(e.source) || !memberIds.has(e.target)) continue;
      const a = byId.get(e.source), b = byId.get(e.target);
      const pts = e.points?.length > 1 ? e.points : [{x: a.x + a.width / 2, y: a.y + a.height / 2}, {x: b.x + b.width / 2, y: b.y + b.height / 2}];
      for (const p of segmentSamples(pts, o.cell / 2)) {
        const i = Math.round((p.x - x0) / o.cell), j = Math.round((p.y - y0) / o.cell);
        if (i >= 0 && j >= 0 && i < nx && j < ny) guide[j * nx + i] = 1;
      }
    }
    // Necks: join the pieces of the core, one search at a time.
    let necks = 0;
    const radius = Math.max(1, Math.round(o.neck / o.cell));
    for (let {label, count} = components(core, nx, ny); count > 1; ({label, count} = components(core, nx, ny))) {
      const dist = new Float64Array(nx * ny).fill(Infinity), prev = new Int32Array(nx * ny).fill(-1), heap = new Heap();
      for (let k = 0; k < core.length; k++) if (label[k] === 0) { dist[k] = 0; heap.push([0, k]); }
      let hit = -1;
      while (heap.size) {
        const [d, k] = heap.pop();
        if (d > dist[k]) continue;
        if (core[k] && label[k] !== 0) { hit = k; break; }
        const i = k % nx, j = (k - i) / nx;
        for (const [di, dj] of [[1, 0], [-1, 0], [0, 1], [0, -1]]) {
          const a = i + di, b = j + dj;
          if (a < 0 || b < 0 || a >= nx || b >= ny) continue;
          const n = b * nx + a, step = blocked[n] ? COST_BLOCKED : forbidden[n] ? COST_CLAIMED : guide[n] ? COST_GUIDE : nearOther[n] ? COST_CLEAR : 1, nd = d + step;
          if (nd < dist[n]) { dist[n] = nd; prev[n] = k; heap.push([nd, n]); }
        }
      }
      if (hit < 0) break;
      for (let k = hit; k >= 0 && dist[k] > 0; k = prev[k]) {
        const i = k % nx, j = (k - i) / nx;
        core[k] = 1;
        for (let b = -radius; b <= radius; b++) for (let a = -radius; a <= radius; a++) {
          const ii = i + a, jj = j + b;
          if (ii >= 0 && jj >= 0 && ii < nx && jj < ny && !blocked[jj * nx + ii] && !forbidden[jj * nx + ii]) core[jj * nx + ii] = 1;
        }
      }
      necks++;
    }
    // The field.
    const dCore = distanceTransform(core, nx, ny);
    if (o.blur > 0) softenDistance(dCore, nx, ny, Math.max(1, Math.round(o.blur / o.cell)));
    const dOther = others.length ? distanceTransform(blocked, nx, ny) : null;
    const field = new Float64Array((nx + 2) * (ny + 2));      // one border sample of zeros all round, so every loop closes
    const W = nx + 2;
    for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) {
      const k = j * nx + i;
      let f = 1;
      if (!core[k]) {
        f = forbidden[k] ? 0 : smooth01(1 - (Math.sqrt(dCore[k]) * o.cell) / o.reach);
        if (dOther) f *= smooth01((Math.sqrt(dOther[k]) * o.cell - o.clearance) / Math.max(1, o.reach - o.clearance));
      }
      field[(j + 1) * W + i + 1] = f;
    }
    const loops = contourLoops(field, W, ny + 2, x0 - o.cell, y0 - o.cell, o.cell, 0.5).sort((a, b) => Math.abs(polygonArea(b)) - Math.abs(polygonArea(a)));
    const tidy = l => simplify(l, o.cell * 0.05);
    const outer = tidy(loops[0] ?? []);
    const holes = loops.slice(1).filter(l => pointInPolygon(l[0], outer)).map(tidy);
    const inside = (poly, holesOf) => p => pointInPolygon(p, poly) && !holesOf.some(h => pointInPolygon(p, h));
    const holds = (poly, holesOf) => members.filter(m => !rectCorners(m).every(inside(poly, holesOf))).map(m => m.id);
    let smoothed = true, outline = chaikin(outer, o.smooth), cut = holes.map(h => chaikin(h, o.smooth));
    if (holds(outline, cut).length) { smoothed = false; outline = outer; cut = holes; }
    const outside = holds(outline, cut);
    if (index < groups.length - 1 && outline.length) {         // claim the samples inside the outline, and the ring of one sample round them
      const claim = new Set(), at = inside(outline, cut);
      const xs = outline.map(p => p.x), ys = outline.map(p => p.y);
      const i0 = Math.floor(Math.min(...xs) / o.cell), i1 = Math.ceil(Math.max(...xs) / o.cell), j0 = Math.floor(Math.min(...ys) / o.cell), j1 = Math.ceil(Math.max(...ys) / o.cell);
      for (let j = j0; j <= j1; j++) for (let i = i0; i <= i1; i++) if (at({x: i * o.cell, y: j * o.cell})) {
        for (let b = -1; b <= 1; b++) for (let a = -1; a <= 1; a++) claim.add((j + b + CLAIM_KEY / 2) * CLAIM_KEY + (i + a + CLAIM_KEY / 2));
      }
      claims[index] = claim;
    }
    const nonMembers = others.filter(b => inside(outline, cut)({x: b.x + b.width / 2, y: b.y + b.height / 2})).map(b => b.id);
    return {id: group.id, outline, holes: cut, path: hullPath([outline, ...cut]), members: members.length, outside, nonMembers, necks, smoothed};
  });
}

const segmentsCross = (a, b, c, d) => {
  const o = (p, q, r) => Math.sign((q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x));
  return o(a, b, c) !== o(a, b, d) && o(c, d, a) !== o(c, d, b);
};
/** Whether two closed polygons overlap: an edge of one crosses an edge of the other, or one lies inside the other. */
export function polygonsOverlap(a, b) {
  if (a.length < 3 || b.length < 3) return false;
  for (let i = 0; i < a.length; i++) for (let j = 0; j < b.length; j++) if (segmentsCross(a[i], a[(i + 1) % a.length], b[j], b[(j + 1) % b.length])) return true;
  return pointInPolygon(a[0], b) || pointInPolygon(b[0], a);
}
/** The pairs of hulls (ids, in the groups' order) of groups with no member in common whose outlines overlap: always empty for the result of `bubbleHulls`, bar a neck with no other way. */
export function hullOverlaps(hulls, groups) {
  const sets = groups.map(g => new Set(g.members)), out = [];
  for (let a = 0; a < hulls.length; a++) for (let b = a + 1; b < hulls.length; b++) {
    if (groups[b].members.some(id => sets[a].has(id))) continue;
    if (polygonsOverlap(hulls[a].outline, hulls[b].outline)) out.push([hulls[a].id, hulls[b].id]);
  }
  return out;
}

/**
 * A place for the title of every hull (provisional, #1107): a box `width` by `height` in free space at the top of its own outline, wholly inside
 * the outline (and outside its holes), clear of the boxes of the drawing, of the titles placed before it and, for a group with nested groups, of
 * the outlines of these. The topmost free place is taken, and among those the one nearest the middle of the hull. `titles`: `{id, width, height}`
 * per group id, in the order of the placing (the outer group first). Returns `{id, x, y, width, height, free}` per title (`x`, `y` the top left
 * corner of the box); `free` is false when no free place exists and the box is put at the top of the outline.
 */
export function titlePlacements({hulls, groups, boxes, titles, step = 6, pad = 3}) {
  const sets = new Map(groups.map(g => [g.id, new Set(g.members)]));
  const hullOf = new Map(hulls.map(h => [h.id, h]));
  const placed = [], out = [];
  const hit = (a, b) => a.x < b.x + b.width + pad && b.x < a.x + a.width + pad && a.y < b.y + b.height + pad && b.y < a.y + a.height + pad;
  for (const t of titles) {
    const hull = hullOf.get(t.id);
    if (!hull || !hull.outline.length) continue;
    const mine = sets.get(t.id), inner = groups.filter(g => g.id !== t.id && g.members.every(m => mine.has(m)) && g.members.length < mine.size && hullOf.get(g.id)?.outline.length).map(g => hullOf.get(g.id));
    const xs = hull.outline.map(p => p.x), ys = hull.outline.map(p => p.y);
    const x0 = Math.min(...xs), x1 = Math.max(...xs), y0 = Math.min(...ys), y1 = Math.max(...ys), mid = (x0 + x1) / 2;
    const within = p => pointInPolygon(p, hull.outline) && !hull.holes.some(h => pointInPolygon(p, h));
    const fits = r => {
      const cs = [{x: r.x, y: r.y}, {x: r.x + r.width, y: r.y}, {x: r.x, y: r.y + r.height}, {x: r.x + r.width, y: r.y + r.height}, {x: r.x + r.width / 2, y: r.y}, {x: r.x + r.width / 2, y: r.y + r.height}];
      return cs.every(within) && !inner.some(h => cs.some(p => pointInPolygon(p, h.outline))) && !boxes.some(b => hit(r, b)) && !placed.some(q => hit(r, q));
    };
    let best = null;
    for (let y = y0; y + t.height <= y1 && !best; y += step) {
      for (let x = x0; x + t.width <= x1; x += step) {
        const r = {x, y, width: t.width, height: t.height};
        if (fits(r) && (!best || Math.abs(x + t.width / 2 - mid) < Math.abs(best.x + t.width / 2 - mid))) best = r;
      }
    }
    const top = hull.outline.reduce((a, p) => (p.y < a.y ? p : a));
    const r = best ?? {x: top.x - t.width / 2, y: top.y, width: t.width, height: t.height};
    placed.push(r); out.push({id: t.id, ...r, free: !!best});
  }
  return out;
}
