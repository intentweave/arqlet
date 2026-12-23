// Provisional (#1007): the state-machine drawing, on an order lifecycle laid out by the engine (fixtures/state-machine.graph.json;
// the scene is `layout-command` with `stateMachineOptions(graph, model)` as the import options, then `scene`, fast profile; the engine
// side is crates/runtime/tests/statechart.rs). Expected answers are written from the model: texts, rows, shapes.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {renderSvg} from './svg.js';
import {STYLE_PRESETS, createStyle} from './style.js';
import {sceneBuffers} from './scene-buffers.js';
import {STATE_MACHINE_KINDS, pseudostate, transitionLabel, stateRows, stateMachineOptions} from './state-machine.js';

const read = name => JSON.parse(readFileSync(new URL(`fixtures/${name}`, import.meta.url), 'utf8'));
const {graph, model} = read('state-machine.graph.json'), stored = read('state-machine.options.json'), scene = read('state-machine.scene.json');
class El { constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; } append(...c) { this.children.push(...c); } replaceChildren(...c) { this.children = c; } setAttribute(k, v) { this.attrs[k] = String(v); } getAttribute(k) { return this.attrs[k] ?? null; } removeAttribute(k) { delete this.attrs[k]; } set textContent(t) { this.text = t; } }
const document = {createElementNS: (_, t) => new El(t), createElement: t => new El(t)};
const all = (e, f, out = []) => { if (f(e)) out.push(e); for (const c of e.children ?? []) all(c, f, out); return out; };
const draw = (s, style) => { const svg = new El('svg'); renderSvg(svg, s, {document, style, idPrefix: 's'}); return svg; };

test('the options are derived from the graph and the model, and the stored options are those', () => {
  assert.deepEqual(stateMachineOptions(graph, model), stored);
  assert.equal(stored.markBackEdges, true);
  assert.equal(stored.labelRoom, true);
  assert.deepEqual(stored.swimlanes, {kinds: ['region']});
  assert.equal(stored.layerHints['order.init'], 'first');
  assert.equal(stored.layerHints['order.final'], 'last');
  // No region: no lanes.
  assert.equal(stateMachineOptions({nodes: [{id: 'a', kind: 'state', label: 'A'}], edges: []}).swimlanes, undefined);
});

test('the graph uses only the kinds of the vocabulary, and every pseudostate has its shape and size', () => {
  const kinds = new Set(Object.values(STATE_MACHINE_KINDS));
  for (const n of graph.nodes) assert.ok(kinds.has(n.kind), n.kind);
  assert.deepEqual(pseudostate('decision').points, [[0.5, 0], [1, 0.5], [0.5, 1], [0, 0.5]]);
  assert.deepEqual(pseudostate('fork').size, {width: 8, height: 48});
  assert.deepEqual(pseudostate('fork', {direction: 'tb'}).size, {width: 48, height: 8});
  assert.equal(pseudostate('initial').shape, 'circle');
  assert.equal(pseudostate('state'), null);
  for (const n of graph.nodes.filter(n => pseudostate(n.kind))) {
    const p = pseudostate(n.kind), b = scene.nodes.find(x => x.id === n.id).bounds;
    assert.equal(n.shape, p.shape, n.id);
    assert.deepEqual({width: b.width, height: b.height}, p.size, n.id);
  }
});

test('a transition text is trigger [guard] / effect; the rows are entry, do, exit', () => {
  assert.equal(transitionLabel({trigger: 'cancel', guard: 'not shipped'}), 'cancel [not shipped]');
  assert.equal(transitionLabel({trigger: 'packed', effect: 'printLabel'}), 'packed / printLabel');
  assert.equal(transitionLabel({guard: 'else'}), '[else]');
  assert.equal(transitionLabel({}), '');
  assert.deepEqual(stateRows({exit: 'z', entry: 'x'}).map(r => r.label), ['entry / x', 'exit / z']);
  assert.deepEqual(stateRows({}), []);
  // A composite state has its rows too (#1161): the engine draws them under its title; its size is its children's.
  assert.deepEqual(stored.nodeRows.processing.map(r => r.label), ['entry / startBatch', 'exit / closeBatch']);
  assert.equal(stored.nodeSizes.processing, undefined);
  // A leaf state with actions keeps its name: its first row is the title (the node's label), then entry, do, exit.
  for (const [id, actions] of Object.entries(model.states ?? {})) {
    const n = graph.nodes.find(x => x.id === id);
    if (graph.nodes.some(c => c.parentId === id) || !['entry', 'do', 'exit'].some(k => actions[k])) continue;
    const rows = stored.nodeRows[id];
    assert.deepEqual(rows[0].id, 'title', id);
    assert.equal(rows[0].label, n.label, id);
    assert.ok(rows[0].width >= 80, id);
    assert.deepEqual(rows.slice(1).map(r => r.label), stateRows(actions).map(r => r.label), id);
  }
});

test('the preset draws states, a ringed final disc, bars and diamonds, and the back edges dashed', () => {
  const style = createStyle(STYLE_PRESETS.stateMachine);
  const svg = draw(scene, style);
  const dashed = all(svg, e => e.tag === 'polyline' && e.attrs['stroke-dasharray'] === '6 4');
  const marked = scene.routes.filter(r => r.back).length;
  assert.ok(marked >= 2, 'back edges are marked in the scene');
  assert.ok(dashed.length >= marked, `${dashed.length} dashed routes for ${marked} back edges`);
  // The final state: its disc and, inside it, the second disc (`ring`).
  const f = scene.nodes.find(n => n.id === 'order.final').bounds, cx = f.x + f.width / 2, cy = f.y + f.height / 2;
  const discs = all(svg, e => e.tag === 'circle' && Number(e.attrs.cx) === cx && Number(e.attrs.cy) === cy);
  assert.deepEqual(discs.map(d => Number(d.attrs.r)).sort((a, b) => b - a), [12, 9]);
  // The initial state is a single filled disc, the decision a polygon with four corners.
  const i = scene.nodes.find(n => n.id === 'order.init').bounds;
  assert.equal(all(svg, e => e.tag === 'circle' && Number(e.attrs.cx) === i.x + i.width / 2 && Number(e.attrs.cy) === i.y + i.height / 2).length, 1);
  const polygons = all(svg, e => e.tag === 'polygon');
  assert.equal(polygons.length, 2);
  for (const p of polygons) assert.equal(p.attrs.points.split(' ').length, 4);
  // The regions' separator is the dashed line between their bands, with the names of the regions.
  assert.equal(all(svg, e => e.attrs.class === 'lw-lane-border').length, 1);
  assert.deepEqual(all(svg, e => /lw-lane-label/.test(e.attrs.class ?? '')).map(e => e.text), ['Payment', 'Fulfilment']);
});

test('the GPU buffers draw the ringed disc too, and the default style draws no ring', () => {
  const ringed = style => sceneBuffers(scene, {style}).layers.flatMap(l => l.ids).filter(id => id === null).length;
  assert.equal(ringed(createStyle(STYLE_PRESETS.stateMachine)) - ringed(createStyle(STYLE_PRESETS.default)), 1, 'one inner disc, for the one final state');
});
