// The drawings of the story sections (ADR 0047, section 9): a scene (import, edit, query, partial), an overview of discs (lenses,
// drill-down, lens from a query) and the text that goes with each. Each draw function fills an SVG element with the engine's answer
// (in the answer's own coordinates; the camera of story.js sets the viewBox afterwards) and returns the geometry the camera aims at:
// `{all, node(id), edge(source, target), hits}` with boxes `{x, y, width, height}`. Nothing is placed here. Provisional.
import {renderSvg} from './vendor/viewer/svg.js';
import {hoverPath, markHoverPath} from './vendor/viewer/hover-path.js';
import {overviewModel, nameOf, clusterColour} from './vendor/viewer/overview.js';
import {scopeModel} from './tour.js';
import {roundedPath} from './round.js';
import {liquidPlan} from './vendor/viewer/liquid.js';

const SVG = 'http://www.w3.org/2000/svg';
export const el = (tag, props = {}, ...children) => {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) k === 'text' ? e.textContent = v : e.setAttribute(k, v);
  e.append(...children);
  return e;
};
const svgEl = (tag, attrs = {}, text) => {
  const e = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  if (text !== undefined) e.textContent = text;
  return e;
};
// The tone is the section's (look.js), not the page's choice: sections alternate.
const isDark = element => (element?.closest?.('[data-tone]')?.dataset.tone ?? document.documentElement.dataset.theme) === 'dark';
const cell = value => value === null || typeof value !== 'object' ? String(value) : (value.id ?? JSON.stringify(value));
const table = (columns, rows) => el('table', {}, el('thead', {}, el('tr', {}, ...columns.map(c => el('th', {text: c})))),
  el('tbody', {}, ...rows.map(r => el('tr', {}, ...r.map(c => el('td', {text: c}))))));

const sceneBounds = scene => scene.bounds ?? {x: 0, y: 0, width: 100, height: 100};
const nodeBoxOf = scene => id => scene.nodes.find(n => n.id === id)?.bounds ?? null;
const edgeBoxOf = scene => (source, target) => {
  const route = scene.routes.find(r => r.source === source && r.target === target);
  const pts = route?.points ?? [];
  if (!pts.length) return null;
  const xs = pts.map(p => p.x), ys = pts.map(p => p.y);
  const x = Math.min(...xs), y = Math.min(...ys);
  return {x, y, width: Math.max(...xs) - x, height: Math.max(...ys) - y};
};

let clearHover = null;
/**
 * A scene. `view` = {before (an earlier scene, to count the boxes that kept their place), refused (the refusal's answer), hits (node ids)}.
 * Returns `{geometry, summary, text}`.
 */
export function drawScene(canvas, scene, {title, nodeCount, before, refused, query, hits = [], revision, sheet}) {
  // Hover path (#984, stage 1): what comes before and after the box or line under the pointer, from this scene alone.
  clearHover?.(); clearHover = null; canvas.classList.remove('lw-hp-on');
  const onHover = target => {
    clearHover?.(); clearHover = null;
    const path = target && hoverPath(scene, target);
    if (path) clearHover = markHoverPath(canvas, scene, path, {document, colour: isDark(canvas) ? '#ffc861' : '#d98a00', inject: false});
  };
  // The query section's sheet is a line drawing in which only the hits stay bright (`highlight`); the others are dimmed, not hidden.
  renderSvg(canvas, scene, {document, style: sheet, onHover, ...(hits.length ? {highlight: hits} : {})});
  canvas.removeAttribute('width'); canvas.removeAttribute('height');
  canvas.setAttribute('aria-label', `${title}: ${scene.nodes.length} boxes and ${scene.routes.length} edges`);
  for (const id of hits) canvas.querySelector(`g[data-node-id="${CSS.escape(id)}"]`)?.classList.add('hit');
  const parts = [`Showing ${scene.nodes.length} of ${nodeCount} nodes in the bounded view.`];
  const text = [];
  if (before) {
    const was = new Map(before.nodes.map(n => [n.id, n]));
    const same = scene.nodes.filter(n => { const b = was.get(n.id); return b && b.x === n.x && b.y === n.y && b.width === n.width && b.height === n.height; }).length;
    parts.push(`${same} of ${was.size} boxes that existed before the edit kept their position and size (the edit made revision ${revision}).`);
  }
  if (refused) parts.push(`A second edit made on the old revision was ${refused.ok ? 'applied (unexpected)' : 'refused, not applied silently'}: ${refused.error ?? ''}`);
  if (query) {
    parts.push(`The query returned ${query.answer.rowCount} rows; ${hits.length} nodes are highlighted.`);
    text.push(el('p', {text: `Query: ${query.text}`}), table(query.answer.columns, query.answer.rows.map(r => r.map(cell))));
  }
  text.push(el('p', {text: `Boxes (${scene.nodes.length}): ${scene.nodes.map(n => n.label ?? n.id).join(', ')}.`}),
    el('p', {text: `Edges (${scene.routes.length}, direction as in the data): ${scene.routes.map(r => `${r.source} to ${r.target}`).join('; ')}.`}));
  return {geometry: {all: sceneBounds(scene), node: nodeBoxOf(scene), edge: edgeBoxOf(scene), ids: scene.nodes.map(n => n.id)}, summary: parts.join(' '), text};
}

/**
 * An overview as discs. With `options.edgeRoutes: "detour"` (#1042, provisional) the answer holds a route per edge (`overview.routes.edges`:
 * `starts` and `points`, x y pairs) around the discs in the way, and the edge is drawn along it; an edge without a route is a straight line
 * between its two discs.
 */
let gradients = 0;
// The arrow of a direction at (x, y): a small triangle pointing along (dx, dy).
const arrowPath = (x, y, dx, dy, size) => {
  const l = Math.hypot(dx, dy) || 1, ux = dx / l, uy = dy / l, f = v => Math.round(v * 1000) / 1000;
  return `M ${f(x + ux * size)} ${f(y + uy * size)} L ${f(x - ux * size * 0.7 - uy * size * 0.8)} ${f(y - uy * size * 0.7 + ux * size * 0.8)} L ${f(x - ux * size * 0.7 + uy * size * 0.8)} ${f(y - uy * size * 0.7 - ux * size * 0.8)} Z`;
};
// The point at half the length of a flat route, and the direction of the segment there.
function routeMiddle(points) {
  let total = 0;
  for (let i = 2; i < points.length; i += 2) total += Math.hypot(points[i] - points[i - 2], points[i + 1] - points[i - 1]);
  let at = total / 2;
  for (let i = 2; i < points.length; i += 2) {
    const l = Math.hypot(points[i] - points[i - 2], points[i + 1] - points[i - 1]);
    if (at <= l || i + 2 >= points.length) { const t = l ? Math.min(1, at / l) : 0; return {x: points[i - 2] + t * (points[i] - points[i - 2]), y: points[i - 1] + t * (points[i + 1] - points[i - 1]), dx: points[i] - points[i - 2], dy: points[i + 1] - points[i - 1]}; }
    at -= l;
  }
  return {x: points[0], y: points[1], dx: 1, dy: 0};
}

/**
 * The liquid style (#1097, provisional): per connected pair of discs one bridge (viewer `liquid.js`, tangent to both discs, thicker with the number of
 * edges), or where the bridge would be far or a third disc is in the way the engine's route as a thick rounded band, or a thin line without a route.
 * Fill: a gradient from the colour of the source disc to that of the target. Direction: a small arrow at the middle of the bridge (two, one each way, for a
 * pair with edges in both directions) in the ink of the section, and the connection list of the text view. Returns the pairs for the text.
 */
function liquidEdges(canvas, overview, model, colour, R) {
  const plan = liquidPlan(overview, {margin: R / 800});
  const group = svgEl('g', {class: 'overview-liquid'});
  const defs = svgEl('defs');
  const ink = isDark(canvas) ? 'rgba(255,255,255,0.92)' : 'rgba(17,17,17,0.92)';
  const arrows = svgEl('g', {class: 'overview-arrows', fill: ink, stroke: 'none', 'pointer-events': 'none'});
  for (const e of plan) {
    const from = e.forward || !e.backward ? e.a : e.b, to = from === e.a ? e.b : e.a;
    const id = `liquid-${++gradients}`;
    const gradient = svgEl('linearGradient', {id, gradientUnits: 'userSpaceOnUse', x1: overview.x[from], y1: overview.y[from], x2: overview.x[to], y2: overview.y[to]});
    gradient.append(svgEl('stop', {offset: 0, 'stop-color': colour(from, 0.85)}), svgEl('stop', {offset: 1, 'stop-color': colour(to, 0.85)}));
    defs.append(gradient);
    const common = {'data-a': overview.ids[e.a], 'data-b': overview.ids[e.b], 'data-count': e.count, 'data-kind': e.kind, class: `liquid ${e.kind}`};
    let mid;
    if (e.kind === 'bridge') {
      group.append(svgEl('path', {...common, d: e.bridge.path, fill: `url(#${id})`, stroke: 'none'}));
      const [u, d] = e.bridge.curves, m = c => ({x: (c[0].x + 3 * c[1].x + 3 * c[2].x + c[3].x) / 8, y: (c[0].y + 3 * c[1].y + 3 * c[2].y + c[3].y) / 8});
      const mu = m(u), md = m(d);
      mid = {x: (mu.x + md.x) / 2, y: (mu.y + md.y) / 2, dx: overview.x[e.b] - overview.x[e.a], dy: overview.y[e.b] - overview.y[e.a]};
    } else if (e.kind === 'band') {
      group.append(svgEl('path', {...common, d: roundedPath(e.route, R / 25), fill: 'none', stroke: `url(#${id})`, 'stroke-width': e.width, 'stroke-linecap': 'round', 'stroke-linejoin': 'round'}));
      mid = routeMiddle(e.route);
    } else {
      group.append(svgEl('line', {...common, x1: overview.x[e.a], y1: overview.y[e.a], x2: overview.x[e.b], y2: overview.y[e.b], stroke: `url(#${id})`, 'stroke-width': e.width, 'stroke-linecap': 'round'}));
      mid = {x: (overview.x[e.a] + overview.x[e.b]) / 2, y: (overview.y[e.a] + overview.y[e.b]) / 2, dx: overview.x[e.b] - overview.x[e.a], dy: overview.y[e.b] - overview.y[e.a]};
    }
    const size = Math.max(R / 260, e.width * 0.45), l = Math.hypot(mid.dx, mid.dy) || 1, off = e.forward && e.backward ? size * 0.9 : 0;
    if (e.forward) arrows.append(svgEl('path', {d: arrowPath(mid.x + mid.dx / l * off, mid.y + mid.dy / l * off, mid.dx, mid.dy, size), 'data-direction': 'forward'}));
    if (e.backward) arrows.append(svgEl('path', {d: arrowPath(mid.x - mid.dx / l * off, mid.y - mid.dy / l * off, -mid.dx, -mid.dy, size), 'data-direction': 'backward'}));
  }
  canvas.append(defs, group, arrows);
  return plan;
}

export function drawOverview(canvas, overview, {title, record, subgraph, step, request, liquid}) {
  const model = overviewModel(overview);
  const R = overview.rootRadius * 1.04;
  canvas.replaceChildren();
  canvas.removeAttribute('width'); canvas.removeAttribute('height');
  canvas.setAttribute('aria-label', `${title}: ${overview.ids.length} discs`);
  const collapsed = new Map((overview.cut?.collapsed ?? []).map((index, k) => [index, overview.cut.hidden[k]]));
  const colour = (i, alpha) => { const [r, g, b] = clusterColour(Math.max(0, model.tops.indexOf(model.cluster[i]))); return `rgba(${Math.round(r * 255)},${Math.round(g * 255)},${Math.round(b * 255)},${alpha})`; };
  const order = [...overview.ids.keys()].sort((a, b) => model.depth[a] - model.depth[b]);
  // The routes go first, so the discs are drawn over them (#1089): rounded at the corners, in the colour of the disc they start at, and thicker than a hairline.
  let routed = 0;
  const plan = liquid ? liquidEdges(canvas, overview, model, colour, R) : null;
  const edges = svgEl('g', {class: 'overview-edges', 'stroke-width': R / 380, fill: 'none', 'stroke-linecap': 'round', 'stroke-linejoin': 'round'});
  for (let k = 0; !plan && k + 1 < overview.edges.length; k += 2) {
    const a = overview.edges[k], b = overview.edges[k + 1];
    if (a === b) continue;
    const set = overview.routes?.edges, pair = k / 2;
    const stroke = colour(a, 0.85);
    if (set && set.starts[pair + 1] - set.starts[pair] >= 2) {
      const points = set.points.slice(2 * set.starts[pair], 2 * set.starts[pair + 1]);
      routed++;
      edges.append(svgEl('path', {d: roundedPath(points, R / 25), stroke}));
    } else edges.append(svgEl('line', {x1: overview.x[a], y1: overview.y[a], x2: overview.x[b], y2: overview.y[b], stroke}));
  }
  if (!plan) canvas.append(edges);
  for (const i of order) {
    const leaf = model.children[i].length === 0;
    const disc = svgEl('circle', {cx: overview.x[i], cy: overview.y[i], r: overview.r[i], fill: colour(i, leaf ? 0.8 : 0.16),
      stroke: colour(i, 0.9), 'stroke-width': R / 600, class: 'disc', 'data-node-id': overview.ids[i]});
    disc.append(svgEl('title', {}, `${nameOf(model, i)}${collapsed.has(i) ? ` (${collapsed.get(i)} more inside)` : ''}`));
    canvas.append(disc);
  }
  const labelled = order.filter(i => model.depth[i] === 0 || collapsed.has(i)).slice(0, 40);
  for (const i of labelled) canvas.append(svgEl('text', {x: overview.x[i], y: overview.y[i], 'text-anchor': 'middle', 'font-size': R / 40, class: 'overview-label', 'pointer-events': 'none'},
    nameOf(model, i) + (collapsed.has(i) ? ` +${collapsed.get(i)}` : '')));
  const kinds = plan ? {bridge: 0, band: 0, line: 0} : null;
  for (const e of plan ?? []) kinds[e.kind]++;
  const stats = overview.stats, sub = subgraph ? overview.subgraph : null;
  const summary = sub
    ? `The lens expression selected ${sub.members} of ${record.nodes.toLocaleString('en')} nodes and the ${sub.edges} edges among them${sub.bound?.reached ? `; the expansion stopped at its limit of ${sub.bound.limit} added nodes (${sub.bound.left} candidates were left out)` : ''}. The graph stayed in the engine session between the two requests.`
    : plan ? `Showing ${stats.nodes} of ${record.nodes.toLocaleString('en')} nodes (the node budget of the request); ${stats.containers} containers, ${stats.communities} communities, ${stats.edges} edges between the shown discs, drawn as liquid bridges (provisional): ${plan.length} connected pairs, ${kinds.bridge} joined by a bridge that is thicker the more edges the pair has, ${kinds.band} by a band around the discs in the way and ${kinds.line} by a line; the arrow on each shows the direction of the edges.`
    : `Showing ${stats.nodes} of ${record.nodes.toLocaleString('en')} nodes (the node budget of the request); ${stats.containers} containers, ${stats.communities} communities, ${stats.edges} edges between the shown discs, ${routed ? `${routed} of them drawn around the discs in their way (the engine's routes, provisional) and the rest as straight lines` : 'drawn as straight lines'}.`;
  const text = [];
  if (sub) text.push(el('p', {text: `Seed query: ${request.lenses[request.lens].subgraph.seeds.query}`}), el('p', {text: `Expansion: ${JSON.stringify(request.lenses[request.lens].subgraph.expand)}`}));
  if (collapsed.size) text.push(el('p', {text: `Containers that are shut (the count inside): ${[...collapsed].map(([i, hidden]) => `${nameOf(model, i)} (${hidden})`).join(', ')}.`}));
  if (plan) text.push(el('p', {text: `Connections (${plan.length} pairs, direction as in the data, the count of edges in brackets): ${plan.slice(0, 60).map(e => {
    const x = nameOf(model, e.a), y = nameOf(model, e.b);
    return `${e.forward ? `${x} to ${y}` : ''}${e.forward && e.backward ? ' and ' : ''}${e.backward ? `${y} to ${x}` : ''} (${e.count})`;
  }).join('; ')}${plan.length > 60 ? '; ...' : ''}.`}));
  text.push(el('p', {text: `Discs (${overview.ids.length}): ${overview.ids.slice(0, 60).join(', ')}${overview.ids.length > 60 ? ', ...' : ''}.`}));
  const box = i => ({x: overview.x[i] - overview.r[i], y: overview.y[i] - overview.r[i], width: 2 * overview.r[i], height: 2 * overview.r[i]});
  return {geometry: {all: {x: -R, y: -R, width: 2 * R, height: 2 * R}, node: id => { const i = overview.ids.indexOf(id); return i < 0 ? null : box(i); }, edge: () => null, ids: [...overview.ids]}, summary, text};
}

/** A scope: the engine's scene with open ends (#447). `answer` is the openScope or expandScope answer, `scene` the scene after it. */
export function drawScope(canvas, scene, answer, {title, anchor, before, sheet}) {
  renderSvg(canvas, scene, {document, style: sheet});
  canvas.removeAttribute('width'); canvas.removeAttribute('height');
  const m = answer.stubs && answer.boundary ? scopeModel(answer) : null;
  const stubs = scene.stubs ?? [];
  canvas.setAttribute('aria-label', `${title}: ${scene.nodes.length - stubs.length} members and ${stubs.length} stubs`);
  const summary = `The scope holds ${scene.nodes.length - stubs.length} nodes after ${answer.rounds ?? 1} rounds of demand. It is ${answer.completeness?.complete ? 'complete' : 'not complete'}: ${stubs.length} stubs (greyed boxes) stand for nodes in the data that are not loaded, and ${m?.across.length ?? '?'} edges cross the frontier.`;
  const members = m?.members ?? scene.nodes.filter(n => !stubs.includes(n.id)).map(n => n.id);
  let kept = '';
  if (before) {
    const was = new Map(before.nodes.filter(n => !(before.stubs ?? []).includes(n.id)).map(n => [n.id, n.bounds]));
    const same = [...was].filter(([id, b]) => { const c = scene.nodes.find(n => n.id === id)?.bounds; return c && c.x === b.x && c.y === b.y; }).length;
    kept = ` Of ${was.size} members before the opening, ${same} kept their position (the engine lays the scope out again when an end is opened).`;
  }
  const text = [el('p', {text: `Anchor: ${anchor}, one hop.`}), el('p', {text: `Members (${members.length}): ${members.join(', ')}.`}),
    el('p', {text: `Edges inside the scope: ${scene.routes.map(r => `${r.source} to ${r.target}`).join('; ')}.`}),
    ...(m ? [el('p', {text: `Stubs (${m.stubs.length}): ${m.stubs.join(', ')}.`}), el('p', {text: `Edges across the frontier: ${m.across.map(b => `${b.source} to ${b.target}`).join('; ')}.`})] : []),
    el('p', {text: `Stubs in the drawing: ${stubs.join(', ') || 'none'}.`})];
  return {geometry: {all: sceneBounds(scene), node: nodeBoxOf(scene), edge: edgeBoxOf(scene), ids: scene.nodes.map(n => n.id)}, summary: summary + kept, text};
}
