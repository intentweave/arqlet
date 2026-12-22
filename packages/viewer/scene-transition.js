// Provisional (#1064, ADR 0047 section 9.8): a transition between two scenes as a pure function of t.
// `sceneTransition(from, to, options).at(t)` is an ordinary scene that renderSvg / sceneToSvg draw unchanged.
// No clock, no state: the same t gives the same scene. Reduced motion is the caller never asking for an intermediate t.
//
// Per field of a scene (packages/contracts, Scene):
//  - t <= 0 returns `from` itself; t >= 1 returns `to` after the alignment (`to` itself when the alignment is the identity).
//  - nodes (containers included), matched by id: `bounds` interpolate linearly (container frames too); every other field
//    (label, kind, collapsed, childCount, rows, shape, ...) is `from`'s before u = .5 and `to`'s from there on.
//    Entering: the box grows from zero size at the centre of the nearest ancestor present in `from` (as that ancestor is drawn
//    at u; fade-in in place without one). Leaving: the mirror, folding into the nearest ancestor present in `to`.
//    `opacity` (0..1, only below 1) follows the growth: u entering, 1 - u leaving. renderSvg does not read it yet.
//  - routes, matched by route id: straight segment between the borders of the interpolated end boxes (`routes: "straight"`,
//    the default), or the polyline of interpolated points when both have as many points (`routes: "interpolate"`), or only
//    axis-parallel lines (`routes: "orthogonal"`): the interpolated polyline when both routes have as many points and every
//    segment runs the same way (horizontal or vertical) in both, else one horizontal-vertical-horizontal (or vertical-horizontal-
//    vertical) route between the moving boxes, so a route is never a diagonal while it moves. Source and
//    target are kept, so the arrowhead stays on the logical target. A self-loop keeps its shape, mapped into the moving box.
//    Aggregates (weight, members, kinds, backWeight) are routes like any: from's before u = .5, to's after; only on one side:
//    `opacity` u or 1 - u. They are never split into members.
//  - ports, labels, crossings: dropped while moving (the labels of nodes are the nodes' own `label`); `showPorts` false.
//  - bounds: interpolated. schemaVersion: `to`'s. `revision`, `layoutVersion` are left out: a frame is a drawing, not a contract value.
//  - every other optional field (conflicts, buses, junctions, nets, busLines, hubRefs, openEnds, stubs, previews, membership*,
//    labelsOmitted): left out while moving, present at the two ends.
// Alignment of `to` onto `from` (options.align): translation and one uniform scale, never a rotation. It maps every point of `to`
// (any object with numeric x and y, and a rect's width and height with the scale), so `at(1)` is the aligned `to`.

const clamp01 = t => (t < 0 ? 0 : t > 1 ? 1 : t);
export const smoothstep = t => t * t * (3 - 2 * t);
const lerp = (a, b, u) => a + (b - a) * u;
const lerpRect = (a, b, u) => ({x: lerp(a.x, b.x, u), y: lerp(a.y, b.y, u), width: lerp(a.width, b.width, u), height: lerp(a.height, b.height, u)});
const centre = r => ({x: r.x + r.width / 2, y: r.y + r.height / 2});
const atPoint = p => ({x: p.x, y: p.y, width: 0, height: 0});

// Where a point of the scene `to` goes under `{scale, dx, dy}`.
const mapGeometry = (value, k) => {
  if (Array.isArray(value)) return value.map(v => mapGeometry(v, k));
  if (value === null || typeof value !== 'object') return value;
  const out = {};
  for (const key of Object.keys(value)) out[key] = mapGeometry(value[key], k);
  if (typeof value.x === 'number' && typeof value.y === 'number') {
    out.x = value.x * k.scale + k.dx;
    out.y = value.y * k.scale + k.dy;
    if (typeof value.width === 'number') out.width = value.width * k.scale;
    if (typeof value.height === 'number') out.height = value.height * k.scale;
  }
  return out;
};

/** The map of `to` onto `from` for `align` (`{scale, dx, dy}`, p -> scale * p + d). */
export function alignment(from, to, align = 'shared') {
  const identity = {scale: 1, dx: 0, dy: 0};
  if (align === 'none') return identity;
  const fromById = new Map(from.nodes.map(n => [n.id, n]));
  const pairs = to.nodes.filter(n => fromById.has(n.id)).map(n => ({leaf: !n.container && !fromById.get(n.id).container, p: centre(fromById.get(n.id).bounds), q: centre(n.bounds)}));
  if (align && typeof align === 'object') {
    const a = fromById.get(align.anchor), b = to.nodes.find(n => n.id === align.anchor);
    if (!a || !b) throw new Error(`align.anchor "${align.anchor}" is not in both scenes`);
    const p = centre(a.bounds), q = centre(b.bounds);
    return {scale: 1, dx: p.x - q.x, dy: p.y - q.y};
  }
  if (align !== 'shared') throw new Error('align is {anchor: id}, "shared" or "none"');
  const mean = list => ({x: list.reduce((s, v) => s + v.x, 0) / list.length, y: list.reduce((s, v) => s + v.y, 0) / list.length});
  const leaves = pairs.filter(v => v.leaf);
  if (leaves.length >= 2) {
    const p0 = mean(leaves.map(v => v.p)), q0 = mean(leaves.map(v => v.q));
    let num = 0, den = 0;
    for (const v of leaves) {
      num += (v.q.x - q0.x) * (v.p.x - p0.x) + (v.q.y - q0.y) * (v.p.y - p0.y);
      den += (v.q.x - q0.x) ** 2 + (v.q.y - q0.y) ** 2;
    }
    if (den > 0 && num > 0) {
      const scale = num / den;
      return {scale, dx: p0.x - scale * q0.x, dy: p0.y - scale * q0.y};
    }
  }
  if (!pairs.length) return identity;
  const p0 = mean(pairs.map(v => v.p)), q0 = mean(pairs.map(v => v.q));
  return {scale: 1, dx: p0.x - q0.x, dy: p0.y - q0.y};
}

// The point where the ray from the centre of `r` towards `target` leaves `r`.
const border = (r, target) => {
  const c = centre(r), dx = target.x - c.x, dy = target.y - c.y;
  if ((dx === 0 && dy === 0) || r.width <= 0 || r.height <= 0) return c;
  const k = Math.min(dx === 0 ? Infinity : r.width / 2 / Math.abs(dx), dy === 0 ? Infinity : r.height / 2 / Math.abs(dy), 1);
  return {x: c.x + dx * k, y: c.y + dy * k};
};

// "h" or "v" for an axis-parallel segment, "." for a point, null for a diagonal.
const direction = (p, q) => (p.x === q.x && p.y === q.y ? '.' : p.y === q.y ? 'h' : p.x === q.x ? 'v' : null);
// True when every segment of a polyline is axis-parallel (or a point).
const axisParallel = points => points.every((p, i) => i === 0 || direction(points[i - 1], p) !== null);
// True when both polylines have as many points and every segment runs the same way in both (no diagonal in either): their interpolation is orthogonal.
const sameDirections = (a, b) => a.length === b.length && a.length >= 2 && a.every((p, i) => {
  if (i === 0) return true;
  const d = direction(a[i - 1], p);
  return d !== null && d === direction(b[i - 1], b[i]);
});
// A route of two bends (or a straight axis-parallel line) between two boxes: along the longer distance between their centres, the middle part across.
const orthogonal = (s, t) => {
  const c = centre(s), d = centre(t), dx = d.x - c.x, dy = d.y - c.y;
  if (Math.abs(dx) >= Math.abs(dy)) {
    const x0 = c.x + Math.sign(dx) * s.width / 2, x1 = d.x - Math.sign(dx) * t.width / 2, m = (x0 + x1) / 2;
    return [{x: x0, y: c.y}, {x: m, y: c.y}, {x: m, y: d.y}, {x: x1, y: d.y}];
  }
  const y0 = c.y + Math.sign(dy) * s.height / 2, y1 = d.y - Math.sign(dy) * t.height / 2, m = (y0 + y1) / 2;
  return [{x: c.x, y: y0}, {x: c.x, y: m}, {x: d.x, y: m}, {x: d.x, y: y1}];
};

/**
 * Provisional. A transition from `from` to `to` (scenes). Options: `ease` (t -> u, default linear; `smoothstep` is exported),
 * `routes` ("straight" | "interpolate" | "orthogonal", default "straight"), `align` ({anchor: id} | "shared" | "none", default "shared").
 */
export function sceneTransition(from, to, options = {}) {
  const ease = options.ease ?? (t => t), routeMode = options.routes ?? 'straight';
  const transform = alignment(from, to, options.align ?? 'shared');
  const same = transform.scale === 1 && transform.dx === 0 && transform.dy === 0;
  const target = same ? to : mapGeometry(to, transform);
  const fromNode = new Map(from.nodes.map(n => [n.id, n])), toNode = new Map(target.nodes.map(n => [n.id, n]));
  const fromRoute = new Map(from.routes.map(r => [r.id, r])), toRoute = new Map(target.routes.map(r => [r.id, r]));

  // The nearest ancestor of `node` (by parentId in its own scene) that exists in the other scene.
  const ancestorIn = (node, own, other) => {
    for (let id = node.parentId, guard = 0; id != null && guard < 1e6; guard++) {
      if (other.has(id)) return id;
      const up = own.get(id);
      id = up ? up.parentId : null;
    }
    return null;
  };

  // The box of any node of either scene at u.
  const boxAt = (id, u) => {
    const a = fromNode.get(id), b = toNode.get(id);
    if (a && b) return lerpRect(a.bounds, b.bounds, u);
    if (b) { // entering: grows from the ancestor's box
      const up = ancestorIn(b, toNode, fromNode);
      return lerpRect(atPoint(centre(up != null ? boxAt(up, u) : b.bounds)), b.bounds, u);
    }
    const up = ancestorIn(a, fromNode, toNode); // leaving: folds into the ancestor's box
    return lerpRect(a.bounds, atPoint(centre(up != null ? boxAt(up, u) : a.bounds)), u);
  };

  const opacityOf = (id, nodes, u) => (nodes === 'both' ? 1 : nodes === 'to' ? u : 1 - u);

  const routePoints = (route, u, side) => {
    const a = fromRoute.get(route.id), b = toRoute.get(route.id);
    const s = boxAt(route.source, u);
    if (route.source === route.target) { // a loop keeps its shape, mapped into the moving box
      let own = side === 'to' ? toNode.get(route.source) : fromNode.get(route.source), points = route.points;
      if (routeMode === 'orthogonal' && !axisParallel(points)) {
        // A curved loop: the other drawing's loop if that one is orthogonal, else a rectangle on the right side of the box.
        const other = side === 'to' ? a : b;
        if (other && axisParallel(other.points)) { own = side === 'to' ? fromNode.get(route.source) : toNode.get(route.source); points = other.points; }
        else return [{x: s.x + s.width, y: s.y + s.height * 0.3}, {x: s.x + s.width + 20, y: s.y + s.height * 0.3}, {x: s.x + s.width + 20, y: s.y + s.height * 0.7}, {x: s.x + s.width, y: s.y + s.height * 0.7}];
      }
      const home = own ? own.bounds : s;
      if (home.width <= 0 || home.height <= 0) return points;
      return points.map(p => ({x: s.x + (p.x - home.x) / home.width * s.width, y: s.y + (p.y - home.y) / home.height * s.height}));
    }
    if (routeMode === 'interpolate' && a && b && a.points.length === b.points.length) return a.points.map((p, i) => ({x: lerp(p.x, b.points[i].x, u), y: lerp(p.y, b.points[i].y, u)}));
    if (routeMode === 'orthogonal' && a && b && sameDirections(a.points, b.points)) return a.points.map((p, i) => ({x: lerp(p.x, b.points[i].x, u), y: lerp(p.y, b.points[i].y, u)}));
    const t = boxAt(route.target, u);
    if (routeMode === 'orthogonal') return orthogonal(s, t);
    return [border(s, centre(t)), border(t, centre(s))];
  };

  const frame = u => {
    const nodes = [];
    // The order of `from` first, then the entering nodes in the order of `to`: the order decides the colour a container takes in a multicolour
    // sheet (first appearance), so a frame keeps the colours of the drawing it comes from and no container changes colour on the way.
    const ids = [...from.nodes.map(n => n.id), ...to.nodes.filter(n => !fromNode.has(n.id)).map(n => n.id)];
    for (const id of ids) {
      const a = fromNode.get(id), b = toNode.get(id);
      const base = a && b ? (u < 0.5 ? a : b) : (b ?? a);
      const node = {...base, bounds: boxAt(id, u)};
      const opacity = opacityOf(id, a && b ? 'both' : b ? 'to' : 'from', u);
      if (opacity < 1) node.opacity = opacity;
      nodes.push(node);
    }
    const depth = new Map(), byId = new Map(nodes.map(n => [n.id, n]));
    const depthOf = n => { // the frame's own parent chain; parents are always in the frame
      if (!depth.has(n.id)) depth.set(n.id, n.parentId != null && byId.has(n.parentId) ? 1 + depthOf(byId.get(n.parentId)) : 0);
      return depth.get(n.id);
    };
    nodes.forEach(depthOf);
    // Parents are drawn before their children: the order above has that unless a node changed its parent, then the depth decides.
    const at = new Map(nodes.map((n, i) => [n.id, i]));
    const parentFirst = nodes.every(n => n.parentId == null || !at.has(n.parentId) || at.get(n.parentId) < at.get(n.id));
    const ordered = parentFirst ? nodes : nodes.map((n, i) => [n, i]).sort((x, y) => depth.get(x[0].id) - depth.get(y[0].id) || x[1] - y[1]).map(x => x[0]);

    const routes = [];
    const routeIds = [...toRoute.keys(), ...from.routes.filter(r => !toRoute.has(r.id)).map(r => r.id)];
    for (const id of routeIds) {
      const a = fromRoute.get(id), b = toRoute.get(id);
      const base = a && b ? (u < 0.5 ? a : b) : (b ?? a);
      const route = {...base, points: routePoints(base, u, a && b ? (u < 0.5 ? 'from' : 'to') : b ? 'to' : 'from')};
      const opacity = opacityOf(id, a && b ? 'both' : b ? 'to' : 'from', u);
      if (opacity < 1) route.opacity = opacity;
      routes.push(route);
    }
    return {schemaVersion: target.schemaVersion, nodes: ordered, routes, ports: [], labels: [], crossings: [], showPorts: false, bounds: lerpRect(from.bounds, target.bounds, u)};
  };

  return {
    from, to: target, transform,
    /** The scene at t (clamped to 0..1, then eased): `from` at 0, the aligned `to` at 1. */
    at(t) {
      const c = clamp01(Number.isNaN(t) ? 0 : t);
      if (c <= 0) return from;
      if (c >= 1) return target;
      return frame(clamp01(ease(c)));
    },
  };
}
