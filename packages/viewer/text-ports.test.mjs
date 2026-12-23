// #772: host text on nodes and edges (multi-line, anchors), declared ports without an edge, and label measurement.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {renderSvg} from './svg.js';
import {createMeasurer, measureText, measureLabels, LINE_HEIGHT} from './measure.js';

class Element {
  constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; this.textContent = ''; }
  append(...items) { this.children.push(...items); }
  replaceChildren() { this.children = []; }
  setAttribute(k, v) { this.attrs[k] = v; }
}
const document = {createElementNS: (_, tag) => new Element(tag)};
const find = (e, pred, out = []) => { if (pred(e)) out.push(e); for (const c of e.children ?? []) find(c, pred, out); return out; };
const fixture = () => JSON.parse(readFileSync(new URL('fixtures/state-tcp.scene.json', import.meta.url), 'utf8'));
const draw = scene => { const svg = new Element('svg'); renderSvg(svg, scene, {document}); return svg; };

test('a node text block is drawn whole, line by line, without a box of its own', () => {
  const scene = fixture();
  const n = scene.nodes[0];
  const text = 'gain = 2\nbias = 0.5\nunit = V and a rather long last line that no cut may shorten';
  scene.labels = [{id: n.id, kind: 'node', text, bounds: {x: n.bounds.x + 8, y: n.bounds.y + 40, width: 400, height: 45}}];
  const svg = draw(scene);
  assert.equal(find(svg, e => e.tag === 'rect' && e.attrs['data-label-id'] === n.id).length, 0);
  const [block] = find(svg, e => e.tag === 'text' && e.attrs.class === 'lw-node-text');
  assert.deepEqual(block.children.map(t => t.textContent), text.split('\n'));
  // The lines are centred on the block, one line height apart.
  const ys = block.children.map(t => t.attrs.y);
  assert.equal(ys[1] - ys[0], LINE_HEIGHT);
  assert.equal(ys[1], n.bounds.y + 40 + 45 / 2);
});

test('the details of a box (#725): every line is drawn, a long value is neither cut nor marked as cut, and the title may still be', () => {
  const scene = fixture();
  const n = scene.nodes.find(m => !m.container);
  const lines = ['years: 1815-1852', `field: ${'mathematics and logic, '.repeat(4)}end`, 'note: third line'];
  scene.labels = [{id: n.id, kind: 'node', text: lines.join('\n'), bounds: {x: n.bounds.x + 4, y: n.bounds.y + 30, width: 600, height: 53}}];
  const [block] = find(draw(scene), e => e.tag === 'text' && e.attrs.class === 'lw-node-text');
  assert.deepEqual(block.children.map(t => t.textContent), lines);
  assert.ok(block.children.every(t => !t.textContent.includes('…')));
  assert.ok(lines[1].length > 23);
});

test('an edge label with an anchor is tied to its route; one without is drawn as before', () => {
  const scene = fixture();
  const bounds = {x: 100, y: 100, width: 60, height: 30};
  scene.labels = [
    {id: 'e1', kind: 'edge', text: 'u\n[V]', bounds, anchor: {x: 40, y: 115}},
    {id: 'e2', kind: 'edge', text: 'plain', bounds: {x: 300, y: 300, width: 40, height: 15}},
  ];
  const svg = draw(scene);
  const [leader] = find(svg, e => e.attrs.class === 'lw-label-leader');
  assert.deepEqual([leader.attrs.x1, leader.attrs.y1, leader.attrs.x2, leader.attrs.y2], [40, 115, 100, 115]);
  assert.equal(find(svg, e => e.attrs.class === 'lw-label-leader').length, 1);
  const texts = find(svg, e => e.tag === 'text' && (e.textContent === 'plain' || e.children.some(c => c.tag === 'tspan')));
  const multi = texts.find(t => t.children.length);
  assert.deepEqual(multi.children.map(t => t.textContent), ['u', '[V]']);
  assert.ok(texts.some(t => t.textContent === 'plain' && !t.children.length));
});

test('a declared port with no edge is drawn hollow and says so', () => {
  const scene = fixture();
  scene.showPorts = true;
  const n = scene.nodes[0];
  scene.ports = [{id: 'spare', nodeId: n.id, edgeId: '', endpoint: '', side: 'top', position: {x: n.bounds.x + 10, y: n.bounds.y}, explicit: true}];
  const svg = draw(scene);
  const [dot] = find(svg, e => e.attrs['data-port-id'] === 'spare');
  assert.equal(dot.attrs.class, 'lw-port-unbound');
  assert.equal(dot.attrs.cx, n.bounds.x + 10);
  assert.match(dot.children[0].textContent, /spare · top \(no edge\)/);
  // A port of an edge keeps its drawing.
  scene.ports = [{...scene.ports[0], id: 'p', edgeId: 'e', endpoint: 'source'}];
  const [bound] = find(draw(scene), e => e.attrs['data-port-id'] === 'p');
  assert.equal(bound.attrs.class, undefined);
});

test('the table measurer is deterministic and sizes one or several lines', () => {
  const m = createMeasurer({document: null});
  assert.equal(m.kind, 'table');
  assert.equal(m.width('', 12), 0);
  assert.equal(m.width('ab\r\t', 12), m.width('ab', 12));
  assert.equal(m.width('iii', 10), 3 * 2.22);
  const one = measureText('Hello', m);
  const two = measureText('Hello\nHello, world', m);
  assert.equal(one.height, LINE_HEIGHT + 8);
  assert.equal(two.height, 2 * LINE_HEIGHT + 8);
  assert.ok(two.width > one.width);
  assert.equal(one.anchor, undefined);
  assert.deepEqual(measureText('x', m, {anchor: true}).anchor, true);
  assert.deepEqual(measureText('Hello', m), measureText('Hello', createMeasurer({document: null})));
});

test('a canvas measurer is used when the document has one, the table when it has not', () => {
  const calls = [];
  const canvasDoc = {createElement: () => ({getContext: () => ({set font(v) { calls.push(v); }, measureText: t => ({width: 7 * t.length})})})};
  const m = createMeasurer({document: canvasDoc, font: 'Inter'});
  assert.equal(m.kind, 'canvas');
  assert.equal(m.width('abcd', 12), 28);
  assert.deepEqual(calls, ['12px Inter']);
  assert.equal(createMeasurer({document: {createElement: () => ({getContext: () => null})}}).kind, 'table');
});

test('an svg measurer reads getBBox when there is no canvas', () => {
  const text = {textContent: '', setAttribute() {}, getBBox() { return {width: this.textContent.length * 6}; }};
  const svg = {setAttribute() {}, append() {}, remove() {}};
  const doc = {createElement: () => ({getContext: () => null}), createElementNS: (_, tag) => (tag === 'svg' ? svg : text), body: {append() {}}};
  const m = createMeasurer({document: doc});
  assert.equal(m.kind, 'svg');
  assert.equal(m.width('abc', 12), 18);
});

test('measureLabels gives the maps the engine takes, edge labels with an anchor', () => {
  const m = createMeasurer({document: null});
  const out = measureLabels({edges: {ab: 'u\n[V]'}, nodes: {a: 'gain = 2'}}, m);
  assert.deepEqual(Object.keys(out).sort(), ['edgeLabels', 'nodeText']);
  assert.equal(out.edgeLabels.ab.anchor, true);
  assert.equal(out.edgeLabels.ab.height, 2 * LINE_HEIGHT + 8);
  assert.equal(out.nodeText.a.anchor, undefined);
  assert.deepEqual(measureLabels({}, m), {});
});

test('a columnar scene keeps the anchors of its labels', async () => {
  const {columnsOfScene} = await import('../engine-client/columns.js');
  const {sceneOfColumns} = await import('./scene-columns.js');
  const scene = fixture();
  scene.labels = [{id: 'e1', kind: 'edge', text: 'u', bounds: {x: 1, y: 2, width: 3, height: 4}, anchor: {x: 5, y: 6}},
    {id: 'e2', kind: 'edge', text: 'v', bounds: {x: 1, y: 2, width: 3, height: 4}}];
  const back = sceneOfColumns(columnsOfScene(scene));
  assert.deepEqual(back.labels[0].anchor, {x: 5, y: 6});
  assert.equal(back.labels[1].anchor, undefined);
});

test('the name of a block outside its box (#1138) is drawn centred where the engine kept the room, without a box of its own', () => {
  const scene = fixture();
  const n = scene.nodes.find(m => !m.container);
  const bounds = {x: n.bounds.x - 10, y: n.bounds.y + n.bounds.height + 4, width: n.bounds.width + 20, height: 32};
  scene.labels = [{id: n.id, kind: 'name', text: 'Integrator\nsecond line', bounds}];
  const svg = draw(scene);
  assert.equal(find(svg, e => e.tag === 'rect' && e.attrs['data-label-id'] === n.id).length, 0);
  const [name] = find(svg, e => e.tag === 'text' && e.attrs.class === 'lw-node-name');
  assert.equal(name.attrs['text-anchor'], 'middle');
  assert.deepEqual(name.children.map(t => t.textContent), ['Integrator', 'second line']);
  // Two lines, 15 units apart, centred on the middle of the bounds.
  assert.deepEqual(name.children.map(t => t.attrs.x), [bounds.x + bounds.width / 2, bounds.x + bounds.width / 2]);
  assert.deepEqual(name.children.map(t => t.attrs.y), [bounds.y + 16 - 7.5, bounds.y + 16 + 7.5]);
});
