// Provisional (#1008): the findings overlay and the `ruleDependencies` preset, on a synthetic rule set laid out by the engine
// (fixtures/rule-dependencies.graph.json, scene from `layout-command` with the default options: `import`, then `scene`).
// Expected answers are written by hand from the graph: R4 and R6 both write Ledger.balance (a conflict), Invoice.state is
// written (by R4) and read by nothing (unchecked), and R2 -> R3 -> R5 -> R2 is a cycle through Invoice.amount, Order.status
// and Order.total. With the default options the drawing has 14 crossings, 40 bends and 0 line-node hits (the `metrics` op).
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {renderSvg} from './svg.js';
import {sceneBuffers, SEGMENT_STRIDE} from './scene-buffers.js';
import {createStyle, STYLE_PRESETS} from './style.js';
import {findingsOverlay, FINDING_LOOKS} from './findings.js';

const read = name => JSON.parse(readFileSync(new URL(`fixtures/${name}`, import.meta.url), 'utf8'));
const graph = read('rule-dependencies.graph.json'), scene = read('rule-dependencies.scene.json');
class El { constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; } append(...c) { this.children.push(...c); } replaceChildren() { this.children = []; } setAttribute(k, v) { this.attrs[k] = v; } }
const document = {createElementNS: (_, t) => new El(t)};
const walk = (e, f) => { f(e); for (const c of e.children ?? []) walk(c, f); };
const draw = (s, style) => { const svg = new El('svg'); renderSvg(svg, s, {document, style, idPrefix: 'f'}); return svg; };

const FINDINGS = [
  {kind: 'conflict', elements: ['Ledger.balance', 'wr:R4:Ledger.balance', 'wr:R6:Ledger.balance'], text: 'R4 and R6 write Ledger.balance'},
  {kind: 'unchecked', elements: ['Invoice.state'], text: 'Invoice.state is written and never read'},
  {kind: 'cycle', elements: ['R2', 'R3', 'R5', 'wr:R2:Invoice.amount', 'rd:R3:Invoice.amount', 'wr:R3:Order.status', 'rd:R5:Order.status', 'wr:R5:Order.total', 'rd:R2:Order.total'], text: 'R2, R3 and R5 trigger each other'},
];
const NAMED = new Set(FINDINGS.flatMap(f => f.elements));
const sheet = STYLE_PRESETS.ruleDependencies;

test('the example drawing: every edge complete and in logical direction, 0 line-node hits, a cycle edge runs back', () => {
  assert.equal(scene.routes.length, graph.edges.length);
  for (const e of graph.edges) {
    const r = scene.routes.find(r => r.id === e.id);
    assert.ok(r && r.points.length >= 2, e.id);
    assert.deepEqual([r.source, r.target], [e.source, e.target], `${e.id} keeps its direction`);
    assert.equal(r.kind, e.kind);
  }
  // No segment passes through the inside of a leaf (own ends included).
  const leaves = scene.nodes.filter(n => !n.container);
  const inside = (a, b, r) => {
    // Liang-Barsky over the box shrunk by 0.5.
    const [x0, y0, x1, y1] = [r.x + 0.5, r.y + 0.5, r.x + r.width - 0.5, r.y + r.height - 0.5];
    let [t0, t1] = [0, 1]; const dx = b.x - a.x, dy = b.y - a.y;
    for (const [p, q] of [[-dx, a.x - x0], [dx, x1 - a.x], [-dy, a.y - y0], [dy, y1 - a.y]]) {
      if (p === 0) { if (q < 0) return false; } else { const t = q / p; if (p < 0) t0 = Math.max(t0, t); else t1 = Math.min(t1, t); }
    }
    return t0 < t1;
  };
  let hits = 0;
  for (const r of scene.routes) for (let i = 1; i < r.points.length; i++) for (const n of leaves) if (inside(r.points[i - 1], r.points[i], n.bounds)) hits++;
  assert.equal(hits, 0, 'line-node hits');
  // The layering runs along the axis most edges advance on; a route against it is a back edge.
  const along = r => { const [a, b] = [r.points[0], r.points.at(-1)]; return {x: b.x - a.x, y: b.y - a.y}; };
  const sum = scene.routes.reduce((s, r) => ({x: s.x + along(r).x, y: s.y + along(r).y}), {x: 0, y: 0});
  const axis = Math.abs(sum.x) >= Math.abs(sum.y) ? 'x' : 'y', sign = Math.sign(sum[axis]);
  const back = scene.routes.filter(r => Math.sign(along(r)[axis]) === -sign).map(r => r.id);
  const cycleEdges = FINDINGS[2].elements.filter(id => scene.routes.some(r => r.id === id));
  assert.ok(back.some(id => cycleEdges.includes(id)), `a cycle edge is a back edge (back edges: ${back})`);
});

test('the overlay leaves the layout byte-identical and adds only the labels of conflicts', () => {
  const before = JSON.stringify(scene);
  const overlay = findingsOverlay(scene, FINDINGS, {base: sheet});
  assert.equal(JSON.stringify(scene), before, 'the input scene is not touched');
  assert.equal(JSON.stringify(overlay.scene.nodes), JSON.stringify(scene.nodes));
  assert.equal(JSON.stringify(overlay.scene.routes), JSON.stringify(scene.routes));
  assert.equal(overlay.scene.bounds, scene.bounds);
  assert.deepEqual(overlay.scene.labels.map(l => l.id).sort(), ['finding:wr:R4:Ledger.balance', 'finding:wr:R6:Ledger.balance']);
  for (const l of overlay.scene.labels) assert.equal(l.text, FINDINGS[0].text);
  assert.deepEqual(overlay.unknown, []);
  assert.deepEqual([...overlay.marked].sort(), [...NAMED].sort());
  // No findings: the very same scene object.
  assert.equal(findingsOverlay(scene, []).scene, scene);
});

test('SVG: exactly the named elements change, with the looks of their kinds', () => {
  const plain = draw(scene, sheet), over = findingsOverlay(scene, FINDINGS, {base: sheet}), marked = draw(over.scene, over.style);
  // A leaf is a group with its shape; a container its frame; a route its polyline.
  const attrsOf = svg => { const out = new Map(); walk(svg, e => { const id = e.attrs['data-route-id'] ?? e.attrs['data-node-id'] ?? (e.tag === 'rect' ? e.attrs['data-container-id'] : undefined); if (id && ['polyline', 'rect', 'g'].includes(e.tag)) out.set(id, e.tag === 'g' ? {...e.attrs, shape: e.children.map(c => ({...c.attrs}))} : {...e.attrs}); }); return out; };
  const [a, b] = [attrsOf(plain), attrsOf(marked)];
  assert.equal(a.size, b.size);
  assert.equal(a.size, scene.nodes.length + scene.routes.length, 'every element is compared');
  const changed = [...b.keys()].filter(id => JSON.stringify(a.get(id)) !== JSON.stringify(b.get(id)));
  assert.deepEqual(changed.sort(), [...NAMED].sort());
  const L = FINDING_LOOKS;
  for (const id of ['wr:R4:Ledger.balance', 'wr:R6:Ledger.balance']) { assert.equal(b.get(id).stroke, L.conflict.stroke); assert.equal(b.get(id)['stroke-width'], 3); }
  assert.equal(b.get('Ledger.balance').shape[1].stroke, L.conflict.stroke);
  assert.equal(b.get('Invoice.state').shape[1].fill, L.unchecked.fill);
  for (const id of FINDINGS[2].elements.filter(i => i.includes(':'))) { assert.equal(b.get(id)['stroke-dasharray'], L.cycle.dash, id); assert.equal(b.get(id).stroke, L.cycle.stroke, id); }
  // A conflict's text is drawn at its edges.
  const labelled = []; walk(marked, e => { if (e.tag === 'text' && JSON.stringify(e).includes('R4 and R6 write')) labelled.push(e); });
  assert.ok(labelled.length >= 2, 'a label at each of the two write edges');
});

test('GPU buffers: exactly the named routes get another colour or dash', () => {
  const over = findingsOverlay(scene, FINDINGS, {base: sheet});
  const rows = (s, style) => { const seg = sceneBuffers(s, {style}).layers[2].segments; const out = new Map(); let at = 0; for (const r of s.routes) { const n = r.points.length - 1; out.set(r.id, [...seg.slice(at * SEGMENT_STRIDE, (at + n) * SEGMENT_STRIDE)].join()); at += n; } return out; };
  const [a, b] = [rows(scene, sheet), rows(over.scene, over.style)];
  const changed = scene.routes.map(r => r.id).filter(id => a.get(id) !== b.get(id));
  assert.deepEqual(changed.sort(), [...NAMED].filter(id => scene.routes.some(r => r.id === id)).sort());
});

test('an element in several findings takes the strongest look; unknown ids are reported, odd ids refused', () => {
  const o = findingsOverlay(scene, [{kind: 'cycle', elements: ['R2', 'nope']}, {kind: 'conflict', elements: ['R2']}, {kind: 'other', elements: ['R1']}]);
  assert.deepEqual(o.unknown, ['nope']);
  assert.equal(createStyle(o.style).node({id: 'R2', kind: 'rule'}).stroke, FINDING_LOOKS.conflict.stroke);
  assert.deepEqual(createStyle(o.style).node({id: 'R1', kind: 'rule'}), {}, 'a kind without a look marks nothing');
  assert.throws(() => findingsOverlay({...scene, nodes: [{id: 'a b', bounds: {x: 0, y: 0, width: 1, height: 1}}], routes: []}, [{kind: 'conflict', elements: ['a b']}]), /cannot be a selector/);
  const custom = findingsOverlay(scene, [{kind: 'unreachable', elements: ['R1'], text: 'x'}], {looks: {unreachable: {fill: '#000000'}}, labelKinds: []});
  assert.equal(createStyle(custom.style).node({id: 'R1'}).fill, '#000000');
});

test('the findings of arqlet-rule-analysis (#1203) are taken as they are', () => {
  // The hand-written answer the crate is tested against (examples/rule-analysis/hand.json), without texts.
  const answer = JSON.parse(readFileSync(new URL('../../examples/rule-analysis/hand.json', import.meta.url), 'utf8'))[0].findings;
  const o = findingsOverlay(scene, answer, {base: sheet});
  assert.deepEqual(o.unknown, []);
  assert.deepEqual([...o.marked].sort(), [...NAMED].sort());
});

test('the bundled edge of a member is marked', () => {
  const r = scene.routes[0], bundled = {...scene, routes: [{...r, id: 'bundle:1', members: [r.id, 'other']}, ...scene.routes.slice(1)]};
  const o = findingsOverlay(bundled, [{kind: 'cycle', elements: [r.id]}]);
  assert.deepEqual([...o.marked], ['bundle:1']);
});

test('the preset styles the kinds and the default stays as it was', () => {
  const style = createStyle(sheet);
  assert.equal(style.edge({id: 'x', kind: 'writes'}).stroke, '#e6a560');
  assert.equal(style.edge({id: 'x', kind: 'reads'}).stroke, '#7aa7d9');
  assert.equal(style.node({id: 'r', kind: 'rule'}).radius, 'pill');
  assert.equal(style.node({id: 'o', kind: 'businessObject', container: true}).stroke, '#8a9bb0');
  assert.deepEqual(style.node({id: 'o', kind: 'field', container: true}), {}, 'a container is not a field');
  assert.equal(createStyle().isDefault, true);
  assert.equal(createStyle(STYLE_PRESETS.default).isDefault, true);
  // The preset's drawing differs from the default's only in colours: the same elements.
  const count = svg => { let n = 0; walk(svg, () => n++); return n; };
  assert.equal(count(draw(scene, sheet)), count(draw(scene, undefined)));
});

// #1008, back edges: with `markBackEdges` exactly the `writes` edges (`wr:*`) are marked, because the fields sit left of the rules,
// so the writes run against the flow. The preset therefore has no `edge[back]` rule: it colours by the kind of the edge.
test('with markBackEdges exactly the writes edges are marked back, and the preset has no edge[back] rule', () => {
  const marked = read('rule-dependencies.marked.scene.json');
  const kind = new Map(graph.edges.map(e => [e.id, e.kind]));
  const back = marked.routes.filter(r => r.back).map(r => r.id).sort();
  assert.deepEqual(back, graph.edges.filter(e => e.kind === 'writes').map(e => e.id).sort());
  assert.ok(back.every(id => id.startsWith('wr:') && kind.get(id) === 'writes'));
  assert.ok(marked.routes.filter(r => !r.back).every(r => kind.get(r.id) === 'reads'));
  assert.ok(!sheet.rules.some(r => r.selector.includes('[back')), 'no back rule in the preset');
});

const labelsOverlap = (a, b) => a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height;
const noOverlaps = labels => { for (let i = 0; i < labels.length; i++) for (let j = i + 1; j < labels.length; j++) assert.ok(!labelsOverlap(labels[i].bounds, labels[j].bounds), `${labels[i].id} overlaps ${labels[j].id}`); };

test('finding labels do not overlap each other: on the example scene', () => {
  const o = findingsOverlay(scene, FINDINGS);
  const found = o.scene.labels.filter(l => l.id.startsWith('finding:'));
  assert.equal(found.length, 2, 'the two writes routes of the conflict');
  noOverlaps(found);
  noOverlaps(findingsOverlay(scene, FINDINGS, {labelKinds: ['conflict', 'cycle', 'unchecked']}).scene.labels);
});

test('two routes with the same middle get labels one height apart, and a label meeting another label of the scene moves too', () => {
  const route = id => ({id, kind: 'writes', source: 'a', target: 'b', invalid: false, weight: 1, points: [{x: 0, y: 100}, {x: 200, y: 100}]});
  const small = {bounds: {x: 0, y: 0, width: 200, height: 200}, nodes: [], routes: [route('r1'), route('r2'), route('r3')],
    labels: [{id: 'existing', kind: 'edge', text: 'x', bounds: {x: 90, y: 85, width: 20, height: 18}}]};
  const o = findingsOverlay(small, [{kind: 'conflict', elements: ['r1', 'r2', 'r3'], text: 'same place'}]);
  const found = o.scene.labels.filter(l => l.id.startsWith('finding:'));
  assert.equal(found.length, 3);
  noOverlaps(o.scene.labels);
  assert.deepEqual(found.map(l => l.bounds.y), [109, 127, 145], 'the first moves below the scene label (85 to 103), then one height each');
  assert.equal(found[0].bounds.x, found[1].bounds.x, 'only down, never sideways');
});
