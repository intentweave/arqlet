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
import {bundleEdges} from './vendor/viewer/bundle.js';
import {flowAttributes, FLOW_DASH} from './vendor/viewer/flow.js';
import {bubbleHulls, hullOverlaps, titlePlacements} from './vendor/viewer/bubble-hulls.js';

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

/**
 * Soft group hulls (#1107, provisional) in place of the frames of the containers: one hull per container around its leaves (viewer `bubble-hulls.js`),
 * under the edges and the boxes, in the colour of the frame it replaces; the frame's rectangle is not drawn, its title stays and moves to the top of the hull.
 * Returns the counts the summary reports (members inside, boxes of other groups inside a hull) and the hulls.
 */
function drawHulls(canvas, scene) {
  const nodes = new Map(scene.nodes.map(n => [n.id, n]));
  const kids = new Map();
  for (const n of scene.nodes) if (n.parentId && nodes.has(n.parentId)) (kids.get(n.parentId) ?? kids.set(n.parentId, []).get(n.parentId)).push(n.id);
  const leaves = id => (kids.get(id) ?? []).flatMap(k => nodes.get(k).container ? leaves(k) : [k]);
  const containers = scene.nodes.filter(n => n.container && leaves(n.id).length);
  const boxes = scene.nodes.filter(n => !n.container).map(n => ({id: n.id, ...n.bounds}));
  const guides = scene.routes.map(r => ({source: r.source, target: r.target, points: r.points}));
  const result = bubbleHulls({boxes, groups: containers.map(c => ({id: c.id, members: leaves(c.id)})), guides});
  const layer = svgEl('g', {class: 'bubble-hulls', 'aria-hidden': 'true'});
  let inside = 0, members = 0, strays = 0;
  const depthOf = n => (n.parentId && nodes.has(n.parentId) ? 1 + depthOf(nodes.get(n.parentId)) : 0);
  const titles = [];
  result.forEach((hull, k) => {
    const id = containers[k].id, depth = depthOf(containers[k]);
    const frame = canvas.querySelector(`[data-container-id="${CSS.escape(id)}"]:not(text):not(.lw-header)`);
    const colour = frame?.getAttribute('stroke') ?? '#888';
    members += hull.members; inside += hull.members - hull.outside.length; strays += hull.nonMembers.filter(s => !leaves(id).includes(s)).length;
    layer.append(svgEl('path', {d: hull.path, 'fill-rule': 'evenodd', fill: colour, 'fill-opacity': depth ? 0.1 : 0.16, stroke: colour, 'stroke-opacity': 0.8, 'stroke-width': 1.5,
      'vector-effect': 'non-scaling-stroke', 'stroke-linejoin': 'round', class: 'bubble-hull', 'data-hull-id': id, 'data-depth': depth, 'data-members': leaves(id).join(' '), 'data-outside': hull.outside.length, 'data-strays': hull.nonMembers.length}));
    frame?.setAttribute('fill', 'none'); frame?.setAttribute('stroke', 'none');
    const title = canvas.querySelector(`text[data-container-id="${CSS.escape(id)}"]`);
    if (title && hull.outline.length) titles.push({id, depth, title, width: Math.ceil((title.textContent.length * 8.8 + 8)), height: 20});
  });
  // The titles (decision of 2026-12-22): each in free space at the top of its own hull, none over another title or a box; the outer group first.
  const groupsOf = containers.map(c => ({id: c.id, members: leaves(c.id)}));
  const placed = titlePlacements({hulls: result, groups: groupsOf, boxes, titles: titles.sort((a, b) => a.depth - b.depth).map(t => ({id: t.id, width: t.width, height: t.height}))});
  for (const place of placed) {
    const t = titles.find(x => x.id === place.id).title;
    t.setAttribute('x', String(Math.round(place.x + place.width / 2))); t.setAttribute('y', String(Math.round(place.y + 15))); t.setAttribute('text-anchor', 'middle');
    t.setAttribute('data-title-free', String(place.free));
  }
  const overlaps = hullOverlaps(result, groupsOf).length;
  // Under the edges and the boxes: before the first drawn element that is not a definition.
  const first = [...canvas.children].find(c => !['defs', 'title', 'desc'].includes(c.localName));
  canvas.insertBefore(layer, first ?? null);
  return {inside, members, strays, overlaps, hulls: result};
}

let clearHover = null;
/**
 * A scene. `view` = {before (an earlier scene, to count the boxes that kept their place), refused (the refusal's answer), hits (node ids)}.
 * Returns `{geometry, summary, text}`.
 */
export function drawScene(canvas, scene, {title, nodeCount, before, refused, query, hits = [], revision, sheet, hulls = false, note, grouped, onCompartment}) {
  // Hover path (#984, stage 1): what comes before and after the box or line under the pointer, from this scene alone.
  clearHover?.(); clearHover = null; canvas.classList.remove('lw-hp-on');
  const onHover = target => {
    clearHover?.(); clearHover = null;
    const path = target && hoverPath(scene, target);
    if (path) clearHover = markHoverPath(canvas, scene, path, {document, colour: isDark(canvas) ? '#ffc861' : '#d98a00', inject: false});
  };
  // The query section's sheet is a line drawing in which only the hits stay bright (`highlight`); the others are dimmed, not hidden.
  renderSvg(canvas, scene, {document, style: sheet, onHover, ...(onCompartment ? {onCompartment} : {}), ...(hits.length ? {highlight: hits} : {})});
  canvas.removeAttribute('width'); canvas.removeAttribute('height');
  canvas.setAttribute('aria-label', `${title}: ${scene.nodes.length} boxes and ${scene.routes.length} edges`);
  const hullInfo = hulls ? drawHulls(canvas, scene) : null;
  for (const id of hits) canvas.querySelector(`g[data-node-id="${CSS.escape(id)}"]`)?.classList.add('hit');
  // Lanes (`swimlanes`) are stripes in the view, not boxes: the source graph's lane containers are not among the scene's nodes.
  const stripes = new Set((scene.membershipLanes ?? []).filter(l => l.area).map(l => l.group)).size;
  const parts = [`Showing ${scene.nodes.length} of ${nodeCount - stripes} nodes in the bounded view${stripes ? `, and ${stripes} lanes as stripes` : ''}.`];
  const text = [];
  // A view with groups (the option groups or communities): the boxes that hold others, by kind, and the routes that stand for several edges.
  const holders = scene.nodes.filter(n => scene.nodes.some(m => m.parentId === n.id));
  if (grouped) {
    const kinds = [...new Set(holders.map(n => n.kind))];
    const leaves = scene.nodes.length - holders.length, weighted = scene.routes.filter(r => r.weight > 1).length;
    parts.length = 0;
    parts.push(holders.length === 0 ? `Showing ${leaves} nodes and ${scene.routes.length} edges, with no groups.`
      : `Showing ${leaves} nodes in ${holders.length} boxes of kind ${kinds.join(' and ')} (groups that exist in this view only; the data has none), and ${scene.routes.length} edge routes${weighted ? `, ${weighted} of them one route for several edges between two communities` : ''}.`);
    for (const h of holders) text.push(el('p', {text: `${h.kind === 'community' ? 'Community' : 'Group'} ${h.label ?? h.id}: ${scene.nodes.filter(m => m.parentId === h.id).map(m => m.label ?? m.id).join(', ')}.`}));
  }
  if (hullInfo) parts.push(`Each group is a soft hull around its members, joined by narrow necks along the edges between them; ${hullInfo.inside} of ${hullInfo.members} members lie inside their hull and ${hullInfo.strays} boxes of other groups lie inside a hull. ${hullInfo.overlaps} pairs of hulls of different groups overlap; a nested group keeps its own lighter hull inside the outer one, with its title at the top.`);
  if (note && !hullInfo) parts.push(note);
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
/**
 * Flowing edges (#1108, provisional) for the thin lines of the overview styles: the attributes that make the dashes of a line drawn from its source to its
 * target move along it (viewer `flow.js`, speed capped; the rules are in demo.css, as the page's content security policy has no inline style element). With
 * reduced motion nothing moves: the dashes stand still and a small arrowhead at the target carries the direction. `forward` false (a pair with edges both
 * ways is drawn as two strands, one per direction.
 */
function flowing(arrow, {weight, forward, reduced}) {
  if (!forward) return {};
  return reduced ? {'stroke-dasharray': FLOW_DASH, 'marker-end': `url(#${arrow})`} : flowAttributes({weight});
}
function arrowMarker(defs, R) {
  const id = `flow-arrow-${++gradients}`;
  const size = R / 45;
  const marker = svgEl('marker', {id, viewBox: '0 0 10 10', refX: 9, refY: 5, markerUnits: 'userSpaceOnUse', markerWidth: size, markerHeight: size, orient: 'auto'});
  marker.append(svgEl('path', {d: 'M 0 0 L 10 5 L 0 10 z', fill: 'context-stroke'}));
  defs.append(marker);
  return id;
}
/**
 * The liquid style (#1097, provisional): per connected pair of discs near each other and not blocked one bridge (viewer `liquid.js`, tangent to both
 * discs, thicker with the number of edges); every other connected pair is a thin, faint line (about 1 px on screen, low opacity), along the engine's
 * route when it has one. No thick bands, no arrows. Direction: the bridge fill is a gradient from the colour of the source disc to that of the target
 * (for a pair with edges both ways the gradient runs from the lower index to the higher one: two stops, symmetric in meaning, it names no direction, as
 * the pair has both) and the connection list of the text view says it in words. Returns the pairs for the text.
 */
function liquidEdges(canvas, overview, model, colour, R, reduced) {
  const plan = liquidPlan(overview, {margin: R / 800});
  const group = svgEl('g', {class: 'overview-liquid'});
  const defs = svgEl('defs');
  const arrow = arrowMarker(defs, R);
  for (const e of plan) {
    const common = {'data-a': overview.ids[e.a], 'data-b': overview.ids[e.b], 'data-count': e.count, 'data-kind': e.kind, class: `liquid ${e.kind}`};
    if (e.kind === 'bridge') {
      const from = e.forward || !e.backward ? e.a : e.b, to = from === e.a ? e.b : e.a;
      const id = `liquid-${++gradients}`;
      const gradient = svgEl('linearGradient', {id, gradientUnits: 'userSpaceOnUse', x1: overview.x[from], y1: overview.y[from], x2: overview.x[to], y2: overview.y[to]});
      gradient.append(svgEl('stop', {offset: 0, 'stop-color': colour(from, 0.85)}), svgEl('stop', {offset: 1, 'stop-color': colour(to, 0.85)}));
      defs.append(gradient);
      group.append(svgEl('path', {...common, d: e.bridge.path, fill: `url(#${id})`, stroke: 'none'}));
    } else {
      // One strand per direction (decision of 2026-12-22): a pair with edges both ways is two slightly offset lines, one flowing each way, offset to opposite sides of
      // the pair's chord. Each line is drawn from its source to its target, so the dashes move that way.
      const both = e.forward && e.backward, base = e.route ?? [overview.x[e.a], overview.y[e.a], overview.x[e.b], overview.y[e.b]];
      const dx = overview.x[e.b] - overview.x[e.a], dy = overview.y[e.b] - overview.y[e.a], len = Math.hypot(dx, dy) || 1;
      const d = Math.max(0.12 * Math.min(overview.r[e.a], overview.r[e.b]), R / 300);
      const strands = both ? [{from: e.a, flip: false, side: 1}, {from: e.b, flip: true, side: -1}] : [{from: e.forward || !e.backward ? e.a : e.b, flip: !!e.backward && !e.forward, side: 0}];
      for (const st of strands) {
        let points = base;
        if (st.flip) { const flipped = []; for (let i = base.length - 2; i >= 0; i -= 2) flipped.push(base[i], base[i + 1]); points = flipped; }
        if (st.side) points = points.map((v, i) => v + (i % 2 ? dx : -dy) / len * d * st.side);
        const faint = {...common, fill: 'none', stroke: colour(st.from, 0.3), 'stroke-width': 1, 'vector-effect': 'non-scaling-stroke', 'stroke-linecap': 'round', 'stroke-linejoin': 'round',
          ...flowing(arrow, {weight: e.count, forward: true, reduced})};
        faint.class = `${common.class}${faint.class ? ` ${faint.class}` : ''}`; faint['data-way'] = both ? 'both' : 'one';
        faint['data-from'] = overview.ids[st.from];
        group.append(svgEl('path', {...faint, d: e.route ? roundedPath(points, R / 25) : `M ${points[0]} ${points[1]} L ${points[2]} ${points[3]}`}));
      }
    }
  }
  canvas.append(defs, group);
  return plan;
}

/**
 * Hierarchical edge bundling (#1109, provisional): one smooth strand per edge (viewer `bundle.js`: from the source up through the containers to the common
 * container and down to the target, strength 0.85), in the colour of its source disc, about 1.5 px on screen at moderate opacity, drawn under the discs
 * (they may pass over them). The strands flow from the source to the target (#1108), or with reduced motion stand still with a small arrowhead.
 */
function bundledEdges(canvas, overview, colour, R, reduced) {
  const strands = bundleEdges(overview, {separation: R / 300});
  const group = svgEl('g', {class: 'overview-bundled', fill: 'none', 'stroke-width': 1.5, 'vector-effect': 'non-scaling-stroke', 'stroke-linecap': 'round', 'stroke-linejoin': 'round'});
  const defs = svgEl('defs');
  const arrow = arrowMarker(defs, R);
  for (const e of strands) {
    group.append(svgEl('path', {d: e.path, class: 'strand', 'data-trimmed': e.trimmed, 'data-both-ways': e.bothWays, 'data-source': overview.ids[e.source], 'data-target': overview.ids[e.target], stroke: colour(e.source, 0.45), 'vector-effect': 'non-scaling-stroke',
      ...flowing(arrow, {weight: e.weight, forward: true, reduced})}));
  }
  canvas.append(defs, group);
  return strands;
}

export function drawOverview(canvas, overview, {title, record, subgraph, step, request, edgeStyle = 'rounded', reduced = false}) {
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
  const plan = edgeStyle === 'liquid' ? liquidEdges(canvas, overview, model, colour, R, reduced) : null;
  const strands = edgeStyle === 'bundled' ? bundledEdges(canvas, overview, colour, R, reduced) : null;
  const edges = svgEl('g', {class: 'overview-edges', 'stroke-width': R / 380, fill: 'none', 'stroke-linecap': 'round', 'stroke-linejoin': 'round'});
  for (let k = 0; !plan && !strands && k + 1 < overview.edges.length; k += 2) {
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
  if (!plan && !strands) canvas.append(edges);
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
  const kinds = plan ? {bridge: 0, faint: 0} : null;
  for (const e of plan ?? []) kinds[e.kind]++;
  const stats = overview.stats, sub = subgraph ? overview.subgraph : null;
  const summary = sub
    ? `The lens expression selected ${sub.members} of ${record.nodes.toLocaleString('en')} nodes and the ${sub.edges} edges among them${sub.bound?.reached ? `; the expansion stopped at its limit of ${sub.bound.limit} added nodes (${sub.bound.left} candidates were left out)` : ''}. The graph stayed in the engine session between the two requests.`
    : strands ? `Showing ${stats.nodes} of ${record.nodes.toLocaleString('en')} nodes (the node budget of the request); ${stats.containers} containers, ${stats.communities} communities, ${stats.edges} edges between the shown discs, drawn bundled along the container hierarchy (provisional): ${strands.length} strands (${strands.filter(e => e.trimmed).length} cut at the boundaries of their source and target discs, which they leave and enter; ${strands.filter(e => e.bothWays).length / 2} pairs with edges both ways have one offset strand per direction), each from its source disc up through the containers and down to its target, in the colour of the source, flowing from the source to the target${reduced ? ' (with reduced motion the dashes stand still and a small arrowhead marks the target)' : ''}; the list of connections in the text view gives the directions in words.`
    : plan ? `Showing ${stats.nodes} of ${record.nodes.toLocaleString('en')} nodes (the node budget of the request); ${stats.containers} containers, ${stats.communities} communities, ${stats.edges} edges between the shown discs, drawn in the liquid style (provisional): ${plan.length} connected pairs, ${kinds.bridge} joined by a bridge between neighbouring discs (thicker the more edges the pair has; its colour runs from the source disc to the target disc) and ${kinds.faint} by a thin, faint line (${plan.filter(e => e.kind !== 'bridge' && e.forward && e.backward).length} of these pairs have edges both ways: two slightly offset lines, one per direction); the list of connections in the text view gives the directions in words.`
    : `Showing ${stats.nodes} of ${record.nodes.toLocaleString('en')} nodes (the node budget of the request); ${stats.containers} containers, ${stats.communities} communities, ${stats.edges} edges between the shown discs, ${routed ? `${routed} of them drawn around the discs in their way (the engine's routes, provisional) and the rest as straight lines` : 'drawn as straight lines'}.`;
  const text = [];
  if (sub) text.push(el('p', {text: `Seed query: ${request.lenses[request.lens].subgraph.seeds.query}`}), el('p', {text: `Expansion: ${JSON.stringify(request.lenses[request.lens].subgraph.expand)}`}));
  if (collapsed.size) text.push(el('p', {text: `Containers that are shut (the count inside): ${[...collapsed].map(([i, hidden]) => `${nameOf(model, i)} (${hidden})`).join(', ')}.`}));
  if (plan) text.push(el('p', {text: `Connections (${plan.length} pairs, direction as in the data, the count of edges in brackets): ${plan.slice(0, 60).map(e => {
    const x = nameOf(model, e.a), y = nameOf(model, e.b);
    return `${e.forward ? `${x} to ${y}` : ''}${e.forward && e.backward ? ' and ' : ''}${e.backward ? `${y} to ${x}` : ''} (${e.count})`;
  }).join('; ')}${plan.length > 60 ? '; ...' : ''}.`}));
  if (strands) text.push(el('p', {text: `Connections (${strands.length} edges, each from its source to its target): ${strands.slice(0, 60).map(e => `${nameOf(model, e.source)} to ${nameOf(model, e.target)}`).join('; ')}${strands.length > 60 ? '; ...' : ''}.`}));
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
