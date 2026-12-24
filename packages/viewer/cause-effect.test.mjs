// Provisional (#1006): the cause-effect drawing and the decision table, on a synthetic rule set laid out by the engine
// (fixtures/cause-effect.graph.json; the scene is `layout-command` with `causeEffectOptions(graph)` as options: `import`, then `scene`,
// fast profile). Expected answers are written by hand from the graph: six causes, five gates (A1 AND of C1 and C2, shared by O1 and
// E3; O1 OR of A1 and the negated C3; N1 NOT of C4; A2 AND of N1 and C5, shared by E2 and O2; O2 OR of C6 and A2) and four effects.
// Crossings and bends of the example are recorded in docs/specification.md (section 8).
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import {renderSvg} from './svg.js';
import {sceneBuffers, TRIANGLE_STRIDE} from './scene-buffers.js';
import {headTriangles} from './arrowheads.js';
import {STYLE_PRESETS} from './style.js';
import {findingsOverlay} from './findings.js';
import {causeEffectOptions, hoverCoupling, constraintEdges, combinationOverlay, decisionTable, renderDecisionTable} from './cause-effect.js';

const ROOT = new URL('../../', import.meta.url).pathname;
const command = process.env.ARQLET_LAYOUT_COMMAND ?? ['release', 'fast', 'debug'].map(p => `${ROOT}target/${p}/layout-command`).find(existsSync);
const read = name => JSON.parse(readFileSync(new URL(`fixtures/${name}`, import.meta.url), 'utf8'));
const graph = read('cause-effect.graph.json'), scene = read('cause-effect.scene.json');
class El { constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; } append(...c) { this.children.push(...c); } replaceChildren(...c) { this.children = c; } setAttribute(k, v) { this.attrs[k] = String(v); } getAttribute(k) { return this.attrs[k] ?? null; } removeAttribute(k) { delete this.attrs[k]; } set textContent(t) { this.text = t; } }
const document = {createElementNS: (_, t) => new El(t), createElement: t => new El(t)};
const walk = (e, f) => { f(e); for (const c of e.children ?? []) walk(c, f); };
const draw = (s, style) => { const svg = new El('svg'); renderSvg(svg, s, {document, style, idPrefix: 'c'}); return svg; };
const node = id => scene.nodes.find(n => n.id === id);
const ids = kind => graph.nodes.filter(n => n.kind === kind).map(n => n.id);

const round = new Set(graph.nodes.filter(n => n.shape === 'circle').map(n => n.id));
// Segments through the inside of a leaf (the ends of the route's own nodes included).
function hits(s) {
  const inside = (a, b, r) => {
    const [x0, y0, x1, y1] = [r.x + 0.5, r.y + 0.5, r.x + r.width - 0.5, r.y + r.height - 0.5];
    let [t0, t1] = [0, 1]; const dx = b.x - a.x, dy = b.y - a.y;
    for (const [p, q] of [[-dx, a.x - x0], [dx, x1 - a.x], [-dy, a.y - y0], [dy, y1 - a.y]]) {
      if (p === 0) { if (q < 0) return false; } else { const t = q / p; if (p < 0) t0 = Math.max(t0, t); else t1 = Math.min(t1, t); }
    }
    return t0 < t1;
  };
  // A gate is a disc inscribed in its box (shape `circle`): a route that ends on the disc does not enter it.
  const disc = (a, b, r) => {
    const [cx, cy, rad] = [r.x + r.width / 2, r.y + r.height / 2, Math.min(r.width, r.height) / 2 - 0.5], dx = b.x - a.x, dy = b.y - a.y, len2 = dx * dx + dy * dy;
    const t = len2 ? Math.max(0, Math.min(1, ((cx - a.x) * dx + (cy - a.y) * dy) / len2)) : 0;
    return Math.hypot(a.x + t * dx - cx, a.y + t * dy - cy) < rad;
  };
  let n = 0;
  for (const r of s.routes) for (let i = 1; i < r.points.length; i++) for (const l of s.nodes.filter(x => !x.container)) if ((round.has(l.id) ? disc : inside)(r.points[i - 1], r.points[i], l.bounds)) n++;
  return n;
}

test('causes stand in the first layer, effects in the last, gates between; flow edges run left to right, complete and in logical direction', () => {
  assert.deepEqual(causeEffectOptions(graph).layerHints, Object.fromEntries([...ids('cause').map(i => [i, 'first']), ...ids('effect').map(i => [i, 'last'])]));
  const left = id => node(id).bounds.x, right = id => node(id).bounds.x + node(id).bounds.width;
  const first = new Set(ids('cause').map(left)), last = new Set(ids('effect').map(left));
  assert.equal(first.size, 1, 'one first layer');
  assert.equal(last.size, 1, 'one last layer');
  for (const g of ids('gate')) assert.ok(left(g) > Math.max(...ids('cause').map(right)) - 1 && right(g) < [...last][0] + 1, `${g} lies between`);
  assert.equal(scene.routes.length, graph.edges.length);
  for (const e of graph.edges) {
    const r = scene.routes.find(r => r.id === e.id);
    assert.ok(r && r.points.length >= 2, e.id);
    assert.deepEqual([r.source, r.target, r.kind], [e.source, e.target, e.kind]);
    assert.ok(r.points.at(-1).x > r.points[0].x, `${e.id} runs left to right`);
  }
  assert.equal(hits(scene), 0, 'line-node hits');
});

test('a shared intermediate result is one node with several outgoing edges (a DAG, not a tree)', () => {
  for (const shared of ['A1', 'A2']) assert.equal(graph.edges.filter(e => e.source === shared).length, 2, shared);
  assert.equal(graph.nodes.filter(n => n.id === 'A1').length, 1);
});

const CONSTRAINTS = [
  {id: 'k1', type: 'E', members: ['C1', 'C2', 'C3']},
  {id: 'k2', type: 'R', members: ['C6', 'C5'], text: 'C5 requires C6'},
  {id: 'k3', type: 'M', members: ['E1', 'E3']},
];

test('constraint edges leave every flow route, node and rank as it was, and meet no node', () => {
  const before = JSON.stringify(scene), {scene: shown, unknown} = constraintEdges(scene, CONSTRAINTS);
  assert.equal(JSON.stringify(scene), before, 'the input is not touched');
  assert.deepEqual(unknown, []);
  assert.equal(JSON.stringify(shown.nodes), JSON.stringify(scene.nodes));
  assert.equal(JSON.stringify(shown.routes.slice(0, scene.routes.length)), JSON.stringify(scene.routes), 'flow routes byte-identical');
  const extra = shown.routes.slice(scene.routes.length);
  assert.deepEqual(extra.map(r => r.id), ['k1', 'k1:C2', 'k2', 'k3']);
  assert.ok(extra.every(r => r.kind === 'constraint'));
  assert.equal(hits({...shown, routes: extra}), 0, 'constraint routes: line-node hits');
  assert.deepEqual(shown.labels.map(l => l.text), ['E', 'C5 requires C6', 'M']);
  // The brackets lie inside the bounds, and the causes' brackets left of the causes, the mask right of the effects.
  for (const r of extra) for (const p of r.points) assert.ok(p.x >= shown.bounds.x && p.x <= shown.bounds.x + shown.bounds.width);
  assert.ok(extra[0].points[1].x < node('C1').bounds.x && extra.at(-1).points[1].x > node('E1').bounds.x + node('E1').bounds.width);
  assert.equal(constraintEdges(scene, []).scene, scene, 'none: the same scene');
  assert.deepEqual(constraintEdges(scene, [{id: 'x', type: 'E', members: ['C1', 'nope']}]).unknown, ['nope']);
});

test('SVG: the constraint is dashed and has no arrowhead, the negated edge carries a red arrowhead at its gate end', () => {
  const {scene: shown} = constraintEdges(scene, CONSTRAINTS), svg = draw(shown, STYLE_PRESETS.causeEffect), polys = new Map();
  walk(svg, e => { if (e.tag === 'polyline' && e.attrs['data-route-id']) polys.set(e.attrs['data-route-id'], e.attrs); });
  assert.equal(polys.size, shown.routes.length);
  assert.ok(polys.get('k1')['stroke-dasharray'] && !polys.get('k1')['marker-end'] && polys.get('k1').stroke === '#c99af0');
  const neg = polys.get('neg:C3:O1'), flow = polys.get('f:C1:A1');
  assert.equal(neg.stroke, '#e5484d');
  assert.ok(neg['marker-end'] && flow['marker-end'] && neg['marker-end'] !== flow['marker-end'], 'own arrowhead colour');
  const shapes = []; walk(svg, e => { if (e.tag === 'circle' || e.tag === 'ellipse') shapes.push(e); });
  assert.ok(shapes.length >= ids('gate').length, 'the gates are circles');
});

test('a negated edge ends in a circle at its gate end, in SVG and on the GPU path; flow edges keep the triangle', () => {
  const svg = draw(scene, STYLE_PRESETS.causeEffect), lines = new Map(), markers = new Map();
  walk(svg, e => {
    if (e.tag === 'polyline' && e.attrs['data-route-id'] && e.attrs.class !== 'route-hit') lines.set(e.attrs['data-route-id'], e.attrs);
    if (e.tag === 'marker') markers.set(e.attrs.id, e);
  });
  const head = id => markers.get(/url\(#(.+)\)/.exec(lines.get(id)['marker-end'])[1]).children[0].tag;
  assert.equal(head('neg:C3:O1'), 'circle');
  assert.equal(head('f:C1:A1'), 'path');
  // GPU: each negated route's head is the circle's triangles instead of one.
  const negated = scene.routes.filter(r => r.id.startsWith('neg:')).length, plain = JSON.parse(JSON.stringify(STYLE_PRESETS.causeEffect));
  for (const r of plain.rules) delete r.style.arrowHead;
  const count = style => sceneBuffers(scene, {style}).layers[2].triangles.length / TRIANGLE_STRIDE / 3;
  const circle = headTriangles('circle', {x: 0, y: 0}, 1, 0).length;
  assert.ok(negated >= 1);
  assert.equal(count(STYLE_PRESETS.causeEffect) - count(plain), negated * (circle - 1));
});

const TABLE = {
  causes: ['C1', 'C2', 'C3', 'C4', 'C5', 'C6'].map(id => ({id})),
  effects: ['E1', 'E2', 'E3', 'E4'].map(id => ({id})),
  columns: [
    {id: 'K1', causes: {C1: true, C2: true, C3: true}, effects: {E1: true, E3: true}, path: ['C1', 'C2', 'A1', 'O1', 'E1', 'E3', 'f:C1:A1', 'f:C2:A1', 'f:A1:O1', 'f:O1:E1', 'f:A1:E3']},
    {id: 'K2', causes: {C1: true, C2: false, C3: false}, effects: {E1: true, E3: false}},
    {id: 'K3', causes: {C1: false, C2: false, C3: true}, effects: {E1: false, E3: false}},
    {id: 'K4', causes: {C4: false, C5: true}, effects: {E2: 'both'}},
  ],
};
const FINDINGS = [
  {kind: 'gap', elements: ['K3'], text: 'no effect for C1 false, C2 false, C3 true'},
  {kind: 'conflict', elements: ['K4', 'K4/E2', 'E2', 'f:A2:E2'], text: 'E2 is set and not set'},
];

test('decision table: a gap and a conflict come from the findings, cells keep the host values', () => {
  const m = decisionTable(TABLE, FINDINGS);
  assert.deepEqual(m.rows.map(r => r.id), [...'C1 C2 C3 C4 C5 C6 E1 E2 E3 E4'.split(' ')]);
  assert.deepEqual(m.columns.map(c => [c.id, c.kinds]), [['K1', []], ['K2', []], ['K3', ['gap']], ['K4', ['conflict']]]);
  assert.equal(m.columns[2].text, FINDINGS[0].text);
  const cell = (row, column) => m.cells[m.rows.findIndex(r => r.id === row)][m.columns.findIndex(c => c.id === column)];
  assert.deepEqual([cell('C1', 'K1').text, cell('C2', 'K2').text, cell('C6', 'K1').text, cell('E1', 'K1').text, cell('E3', 'K2').text, cell('E2', 'K4').text, cell('E4', 'K1').text], ['T', 'F', '-', 'X', '0', 'X/0', '']);
  assert.deepEqual(cell('E2', 'K4').kinds, ['conflict']);
  assert.deepEqual(cell('E1', 'K3').kinds, ['gap']);
  assert.deepEqual(m.rows.find(r => r.id === 'E2').kinds, ['conflict']);
  assert.equal(decisionTable(TABLE).columns.every(c => c.kinds.length === 0), true, 'no findings, nothing marked: it evaluates nothing');
});

test('decision table view: hovering a column or a row reports it, and highlight marks that column and row only', () => {
  const m = decisionTable(TABLE, FINDINGS), host = new El('div'), seen = [];
  const handle = renderDecisionTable(host, m, {document, onHover: h => seen.push(h)});
  const cells = []; walk(host, e => cells.push(e));
  const th = cells.filter(e => e.tag === 'th' && e.attrs['data-column']), k3 = th.find(e => e.attrs['data-column'] === 'K3');
  assert.equal(th.length, 4);
  assert.match(k3.attrs['data-kind'], /gap/);
  assert.equal(cells.filter(e => e.tag === 'tr').length, 11);
  k3.onmouseenter(); k3.onmouseleave();
  const row = cells.find(e => e.tag === 'th' && e.text === 'E2'); row.onfocus();
  assert.deepEqual(seen, [{column: 'K3'}, null, {row: 'E2'}]);
  handle.highlight({column: 'K1'});
  const lit = () => cells.filter(e => e.attrs['data-lit']);
  assert.ok(lit().length > 0 && lit().every(e => e.attrs['data-column'] === 'K1'));
  handle.highlight({row: 'E1'}); assert.deepEqual(lit().map(e => e.tag), ['tr']);
  handle.highlight(); assert.equal(lit().length, 0);
});

test('a column lights exactly the nodes and routes of its combination, in SVG style; the layout is untouched', () => {
  const overlay = combinationOverlay(scene, TABLE.columns[0], {base: STYLE_PRESETS.causeEffect});
  assert.deepEqual([...overlay.marked].sort(), [...TABLE.columns[0].path].sort());
  assert.equal(overlay.scene, scene);
  const rules = overlay.style.rules.filter(r => r.style.stroke === '#ffc861');
  assert.equal(rules.length, TABLE.columns[0].path.length);
  assert.equal(combinationOverlay(scene, null).marked.size, 0);
});

test('the table findings and the graph findings go through the one overlay: the conflict labels E2\'s edge', () => {
  const o = findingsOverlay(scene, FINDINGS, {base: STYLE_PRESETS.causeEffect, looks: {gap: {stroke: '#e0a030'}}});
  assert.deepEqual(o.scene.labels.map(l => l.id), ['finding:f:A2:E2']);
  assert.deepEqual(o.unknown.sort(), ['K3', 'K4', 'K4/E2']);
});

test('hover coupling: the table\'s onHover lights the column\'s path through show(), a row lights its node, leaving shows the plain drawing', () => {
  const m = decisionTable(TABLE, FINDINGS), host = new El('div'), shown = [];
  const onHover = hoverCoupling(scene, m, overlay => shown.push(overlay), {base: STYLE_PRESETS.causeEffect});
  renderDecisionTable(host, m, {document, onHover});
  const cells = []; walk(host, e => cells.push(e));
  const k1 = cells.find(e => e.tag === 'th' && e.attrs['data-column'] === 'K1'), row = cells.find(e => e.tag === 'th' && e.text === 'E2');
  k1.onmouseenter(); k1.onmouseleave(); row.onfocus(); row.onblur();
  assert.equal(shown.length, 4);
  assert.deepEqual([...shown[0].marked].sort(), [...TABLE.columns[0].path].sort());
  assert.equal(shown[0].scene, scene, 'the scene itself: nothing moves');
  assert.equal(shown[1], null);
  assert.deepEqual([...shown[2].marked], ['E2']);
  assert.equal(shown[3], null);
  assert.equal(shown[0].style.rules.length, STYLE_PRESETS.causeEffect.rules.length + TABLE.columns[0].path.length);
});

test('causeEffectOptions orderBy: orderHints chain the causes, and the effects, by the field (stable, missing last, input untouched)', () => {
  const g = {nodes: [
    {id: 'C1', kind: 'cause', properties: {no: 3}}, {id: 'C2', kind: 'cause', properties: {no: 1}}, {id: 'G', kind: 'gate'},
    {id: 'C3', kind: 'cause', no: 1}, {id: 'C4', kind: 'cause'}, {id: 'C5', kind: 'cause', properties: {no: 2}},
    {id: 'E1', kind: 'effect', no: 'b'}, {id: 'E2', kind: 'effect', no: 'a'}], edges: []};
  const copy = JSON.stringify(g), o = causeEffectOptions(g, {orderBy: 'no'});
  assert.deepEqual(o.orderHints, {C2: {after: null}, C3: {after: 'C2'}, C5: {after: 'C3'}, C1: {after: 'C5'}, C4: {after: 'C1'}, E2: {after: null}, E1: {after: 'E2'}});
  assert.equal(JSON.stringify(g), copy);
  assert.deepEqual(causeEffectOptions(g), {layerHints: o.layerHints}, 'without orderBy nothing else');
});

// The engine alone orders a layer by crossings and does not keep the input order (checked by hand: reversed input, same order out);
// with the hints the causes stand top to bottom in the order of the field, in the same scene as without them.
test('through the engine: the hinted order of the causes is what the scene shows', {skip: !command && 'no layout-command built'}, () => {
  const call = r => JSON.parse(spawnSync(command, [], {input: JSON.stringify(r), encoding: 'utf8', maxBuffer: 1 << 30}).stdout);
  const reversed = {...graph, nodes: graph.nodes.map(n => n.kind === 'cause' || n.kind === 'effect' ? {...n, rank: -Number(n.id.slice(1))} : n)};
  const options = causeEffectOptions(reversed, {orderBy: 'rank'});
  const {snapshot} = call({op: 'import', graph: reversed, limit: reversed.nodes.length, options});
  const {scene: s} = call({op: 'scene', snapshot});
  const column = kind => s.nodes.filter(n => n.kind === kind).sort((a, b) => a.bounds.y - b.bounds.y).map(n => n.id);
  assert.deepEqual(column('cause'), ids('cause').reverse());
  assert.deepEqual(column('effect'), ids('effect').reverse());
});
