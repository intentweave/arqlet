// Provisional (#984): the path through an element, from the scene alone (stage 1) and drawn over a rendered SVG scene.
// `hoverPath` is pure (no DOM, no engine call): it walks the scene's routes from a node or a route, forwards along their
// logical direction (source to target) and backwards, up to `depth` hops. `markHoverPath` draws the answer over an SVG
// that `renderSvg` made, with attributes and classes only, and returns the function that takes it away again.
// `foldedPath` (stage 2) maps the engine's `neighbourhood` answer, which covers the whole graph, onto the scene.

const DEFAULT_DEPTH = 4;
// Suffix of the key of the reverse of a tap whose direction the scene does not tell; never in an answer.
const REVERSE = '\u0000reverse';
const realId = id => (id.endsWith(REVERSE) ? id.slice(0, -REVERSE.length) : id);

// What a scene's walk needs, built once per scene: routes by end, and the taps of bus lines (a bus is a node; a tap is
// a route between it and the node at its other end, in the tap's direction).
const indexes = new WeakMap();
function indexOf(scene) {
  let index = indexes.get(scene);
  if (index) return index;
  const out = new Map(), into = new Map(), routes = new Map(), nodeIds = new Set((scene.nodes ?? []).map(n => n.id));
  const add = (id, source, target) => {
    if (routes.has(id)) return;
    routes.set(id, {source, target});
    (out.get(source) ?? out.set(source, []).get(source)).push(id);
    (into.get(target) ?? into.set(target, []).get(target)).push(id);
  };
  for (const r of scene.routes ?? []) add(r.id, r.source, r.target);
  for (const bus of scene.busLines ?? []) {
    nodeIds.add(bus.id);
    // The scene's tap has no direction field. Its points run in the edge's own direction, so with two or more distinct points
    // the tap runs to the bus when its last point is nearer the bar than its first. Otherwise (fewer points, or both ends
    // equally near) the direction is unknown and the tap is lit both ways: a second route, the reverse, stands for it.
    for (const tap of bus.taps ?? []) {
      const pts = tap.points ?? [], b = bus.bounds;
      const first = pts[0], last = pts[pts.length - 1];
      const away = p => Math.hypot(Math.max(b.x - p.x, 0, p.x - b.x - b.width), Math.max(b.y - p.y, 0, p.y - b.y - b.height));
      const known = b && pts.length >= 2 && (first.x !== last.x || first.y !== last.y) && away(first) !== away(last);
      // A tap that carries several edges (#883) lists each with its direction.
      if (tap.edges?.length) { for (const e of tap.edges) e.toBus ? add(e.id, tap.node, bus.id) : add(e.id, bus.id, tap.node); continue; }
      if (known && away(last) < away(first)) add(tap.edge, tap.node, bus.id);
      else if (known) add(tap.edge, bus.id, tap.node);
      else { add(tap.edge, tap.node, bus.id); add(tap.edge + REVERSE, bus.id, tap.node); }
    }
  }
  index = {out, into, routes, nodeIds};
  indexes.set(scene, index);
  return index;
}

// Breadth first from `starts` (node ids at hop `base`) along `next` (route -> the node it leads to). Returns the hops
// of the nodes and of the routes (a route has the hop of the node it leads to), and the routes cut at `depth`.
function walk(starts, base, depth, edgesOf, farEnd, routes) {
  const nodeHop = new Map(starts.map(id => [id, base])), routeHop = new Map(), cut = new Map();
  let frontier = [...starts];
  for (let hop = base + 1; frontier.length; hop++) {
    const next = [];
    for (const node of frontier) {
      for (const id of edgesOf.get(node) ?? []) {
        if (routeHop.has(id)) continue;
        const far = farEnd(routes.get(id));
        // Beyond the limit: the path goes on (unless it only leads back to a node on the path; decided with both walks).
        if (hop > depth) { (cut.get(node) ?? cut.set(node, []).get(node)).push(far); continue; }
        routeHop.set(id, hop);
        if (!nodeHop.has(far)) { nodeHop.set(far, hop); next.push(far); }
      }
    }
    frontier = next;
  }
  return {nodeHop, routeHop, cut};
}

/**
 * The path through a node (`{nodeId}`) or a route (`{edgeId}`) of `scene`, `depth` hops (default 4) before and after it.
 * Provisional. Hops count routes: a node reached over `k` routes has hop `k`, the origin 0; a route has the hop of the
 * node it leads to (a route between two nodes already on the path, at the limit, the larger hop of its ends); for a route as origin, its ends have hop 0 and the next routes hop 1. Each element once, with its
 * shortest hop (a cycle ends; a self-loop is one route). `direction` is `origin`, `up` (before it, along the logical
 * direction), `down` (after it) or `both`. `limit` holds the ids at the last hop; `continues` those of them whose path goes
 * on past the limit (`nodes`; `routes` with the end of the route where it goes on, `source` or `target`).
 * Returns `null` when the scene has no such element.
 */
export function hoverPath(scene, target, {depth = DEFAULT_DEPTH} = {}) {
  const {out, into, routes, nodeIds: known} = indexOf(scene);
  const nodeIds = target && 'nodeId' in target ? target.nodeId : null, routeId = target && 'edgeId' in target ? target.edgeId : null;
  let upStarts, downStarts, base, origin;
  if (nodeIds !== null) {
    if (!known.has(nodeIds) && !out.has(nodeIds) && !into.has(nodeIds)) return null;
    upStarts = downStarts = [nodeIds]; base = 0; origin = {nodeId: nodeIds};
  } else if (routeId !== null) {
    const r = routes.get(routeId);
    if (!r) return null;
    upStarts = [r.source]; downStarts = [r.target]; base = 0; origin = {edgeId: routeId};
  } else return null;
  const up = walk(upStarts, base, depth, into, r => r.source, routes);
  const down = walk(downStarts, base, depth, out, r => r.target, routes);
  const nodes = new Map(), routeHops = new Map();
  const merge = (into_, from, dir) => {
    for (const [id, hop] of from) {
      const had = into_.get(id);
      if (!had || hop < had.hop) into_.set(id, {hop, direction: dir});
      else if (hop === had.hop && had.direction !== dir) had.direction = 'both';
    }
  };
  merge(nodes, up.nodeHop, 'up'); merge(nodes, down.nodeHop, 'down');
  merge(routeHops, up.routeHop, 'up'); merge(routeHops, down.routeHop, 'down');
  if (nodeIds !== null) nodes.set(nodeIds, {hop: 0, direction: 'origin'});
  else routeHops.set(routeId, {hop: 0, direction: 'origin'});
  // A route between two nodes that are both on the path is on it too, also where the walks stopped at the limit.
  for (const [node, v] of [...nodes]) {
    for (const id of out.get(node) ?? []) {
      const to = nodes.get(routes.get(id).target);
      if (to && !routeHops.has(id)) routeHops.set(id, {hop: Math.max(v.hop, to.hop), direction: 'both'});
    }
  }
  const limitNodes = [], limitRoutes = [], contNodes = new Set(), contRoutes = new Map();
  for (const [id, v] of nodes) if (v.hop === depth && depth > 0) limitNodes.push(id);
  for (const [id, v] of routeHops) if (v.hop === depth && depth > 0) limitRoutes.push(id);
  const goesOn = (walked, end) => {
    const open = new Set();
    for (const [id, fars] of walked.cut) if (nodes.get(id)?.hop === depth && fars.some(far => !nodes.has(far))) open.add(id);
    for (const id of open) contNodes.add(id);
    for (const [id, hop] of walked.routeHop) {
      if (hop === depth && routeHops.get(id)?.hop === depth && open.has(end === 'source' ? routes.get(id).source : routes.get(id).target)) contRoutes.set(id, contRoutes.has(id) ? 'both' : end);
    }
  };
  goesOn(up, 'source'); goesOn(down, 'target');
  // The reverse of an undirected tap is the same tap: one entry, the nearer hop.
  const shown = new Map(), unique = ids => [...new Set(ids.map(realId))];
  for (const [id, v] of routeHops) {
    const key = realId(id), had = shown.get(key);
    if (!had || v.hop < had.hop) shown.set(key, v); else if (v.hop === had.hop && v.direction !== had.direction) shown.set(key, {...had, direction: 'both'});
  }
  const shownContinues = new Map();
  for (const [id, end] of contRoutes) shownContinues.set(realId(id), shownContinues.has(realId(id)) ? 'both' : end);
  return {origin, depth, nodes, routes: shown, limit: {nodes: limitNodes, routes: unique(limitRoutes)}, continues: {nodes: contNodes, routes: shownContinues}};
}

/**
 * Stage 2: the engine's `neighbourhood` or `trace` answer (over the whole graph) laid over the scene. `parentOf` maps a
 * node id of the source graph to its parent (or null). Returns the scene's nodes and routes on the path (`visible`
 * as the engine reports them) and, for each shown box that holds part of the path inside it, how many nodes of the path
 * it holds (`folded`: container id -> count).
 */
export function foldedPath(scene, answer, parentOf) {
  const shown = new Set(scene.nodes.map(n => n.id));
  const folded = new Map();
  for (const id of answer.nodes ?? []) {
    if (shown.has(id)) continue;
    for (let at = parentOf(id); at != null; at = parentOf(at)) {
      if (shown.has(at)) { folded.set(at, (folded.get(at) ?? 0) + 1); break; }
    }
  }
  return {nodes: new Set(answer.visible?.nodes ?? []), routes: new Set(answer.visible?.routes ?? []), folded};
}

/** The rules `markHoverPath` needs. It adds them to the SVG itself; a page whose policy forbids inline style elements puts this text in its stylesheet and passes `inject: false`. */
export const HOVER_PATH_CSS = `
.lw-hp-on polyline[data-route-id]:not(.route-hit):not(.lw-hp-route), .lw-hp-on polyline[data-route-ids]:not(.lw-hp-route) {stroke-opacity:.12}
.lw-hp-on g[data-node-id]:not(.lw-hp-node) {opacity:.35}
.lw-hp-on polyline.lw-hp-route {stroke:var(--lw-hp-colour,#ffc861);stroke-opacity:1}
.lw-hp-on g.lw-hp-node > :not(.lw-hit):not(.lw-sketch-hatch):not(text):not(title):not(g) {stroke:var(--lw-hp-colour,#ffc861);stroke-width:2.5}
.lw-hp-on .lw-hp-glow {filter:drop-shadow(0 0 5px var(--lw-hp-colour,#ffc861)) drop-shadow(0 0 10px var(--lw-hp-colour,#ffc861))}
.lw-hp-marker {fill:var(--lw-hp-colour,#ffc861);stroke:none;pointer-events:none}
.lw-hp-ring {fill:none;stroke:var(--lw-hp-colour,#ffc861);stroke-width:1.5;stroke-dasharray:4 3;pointer-events:none}
.lw-hp-count {fill:#10151c;font-size:10px;font-weight:600;text-anchor:middle;dominant-baseline:central;pointer-events:none}
.lw-hp-badge {fill:var(--lw-hp-colour,#ffc861);stroke:none;pointer-events:none}
`;

/**
 * Draws `path` (a `hoverPath` answer; or, for stage 2, `{nodes, routes, folded}` from `foldedPath`) over the SVG `host`
 * that `renderSvg` drew from `scene`. Only classes and added marker elements; the geometry does not change. Returns the
 * function that removes it (a new `renderSvg` also removes it). `colour` is the path's colour; `inject: false` leaves the
 * rules (`HOVER_PATH_CSS`) to the page's stylesheet.
 */
export function markHoverPath(host, scene, path, {colour = '#ffc861', inject = true, document: doc = host.ownerDocument} = {}) {
  const touched = [], added = [];
  const hops = v => (v instanceof Map ? v : null);
  const nodeInfo = id => (path.nodes instanceof Map ? path.nodes.get(id) : path.nodes.has(id) ? {hop: 0, direction: 'down'} : undefined);
  const routeInfo = id => (path.routes instanceof Map ? path.routes.get(id) : path.routes.has(id) ? {hop: 0, direction: 'down'} : undefined);
  const depth = path.depth ?? 0;
  // The last hop or two are an outer glow: the path goes on past what is shown.
  const nearLimit = info => hops(path.nodes) && depth >= 2 && info.hop >= depth - 1;
  const ns = 'http://www.w3.org/2000/svg';
  const make = (tag, attrs, text) => { const e = doc.createElementNS(ns, tag); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v); if (text !== undefined) e.textContent = text; return e; };
  const mark = (el, ...classes) => { for (const c of classes) el.classList.add(c); touched.push([el, classes]); };
  if (inject && !host.querySelector('style[data-lw-hover-path]')) { const s = make('style', {'data-lw-hover-path': ''}); s.textContent = HOVER_PATH_CSS; host.append(s); added.push(s); }
  host.style?.setProperty?.('--lw-hp-colour', colour);
  host.classList.add('lw-hp-on');
  const all = selector => [...host.querySelectorAll(selector)];
  for (const line of all('polyline[data-route-id]')) {
    if (line.classList.contains('route-hit')) continue;
    const info = routeInfo(line.getAttribute('data-route-id'));
    if (info) mark(line, 'lw-hp-route', ...(nearLimit(info) ? ['lw-hp-glow'] : []));
  }
  // A bundled or net line stands for several edges and is lit whole when any of them is on the path.
  for (const line of all('polyline[data-route-ids]')) {
    const infos = line.getAttribute('data-route-ids').split(' ').map(routeInfo).filter(Boolean);
    if (infos.length) mark(line, 'lw-hp-route', ...(infos.every(i => nearLimit(i)) ? ['lw-hp-glow'] : []));
  }
  for (const g of all('g[data-node-id]')) {
    const info = nodeInfo(g.getAttribute('data-node-id'));
    if (info) mark(g, 'lw-hp-node', ...(nearLimit(info) ? ['lw-hp-glow'] : []));
  }
  for (const frame of all('[data-container-id]')) {
    const info = nodeInfo(frame.getAttribute('data-container-id'));
    if (info) mark(frame, 'lw-hp-node');
  }
  // Where the path goes on past the limit: a dot at the far end of the route, a dashed ring round the box.
  const boxes = new Map((scene.nodes ?? []).map(n => [n.id, n]));
  for (const [id, end] of path.continues?.routes ?? []) {
    const route = (scene.routes ?? []).find(r => r.id === id);
    if (!route) continue;
    for (const p of end === 'both' ? [route.points[0], route.points[route.points.length - 1]] : [end === 'source' ? route.points[0] : route.points[route.points.length - 1]]) {
      added.push(host.appendChild(make('circle', {cx: p.x, cy: p.y, r: 4, class: 'lw-hp-marker lw-hp-glow'})));
    }
  }
  for (const id of path.continues?.nodes ?? []) {
    const b = boxes.get(id)?.bounds;
    if (b) added.push(host.appendChild(make('rect', {x: b.x - 5, y: b.y - 5, width: b.width + 10, height: b.height + 10, rx: 9, class: 'lw-hp-ring'})));
  }
  // Stage 2: a collapsed box that holds part of the path, with how many of its nodes are on it.
  for (const [id, count] of path.folded ?? []) {
    const b = boxes.get(id)?.bounds;
    if (!b) continue;
    const cx = b.x + b.width, cy = b.y, label = String(count);
    added.push(host.appendChild(make('circle', {cx, cy, r: 6 + 3 * label.length, class: 'lw-hp-badge lw-hp-glow'})));
    added.push(host.appendChild(make('text', {x: cx, y: cy, class: 'lw-hp-count'}, label)));
  }
  return function clear() {
    for (const [el, classes] of touched) for (const c of classes) el.classList.remove(c);
    for (const el of added) el.parentNode?.removeChild(el);
    host.classList.remove('lw-hp-on');
  };
}
