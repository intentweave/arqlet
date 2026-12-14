// Adapter invariants on engine scenes. Geometry itself is tested in Rust (crates/scene); these tests
// check that the React Flow mapping and the SVG viewer consume scenes faithfully.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {checkScene, routePath} from './scene.js';
import {toReactFlow} from './react-flow.js';
import {renderSvg} from './svg.js';

const scene = name => checkScene(JSON.parse(readFileSync(new URL(`fixtures/${name}.scene.json`, import.meta.url), 'utf8')));
class Element {
  constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; }
  append(...items) { this.children.push(...items); }
  replaceChildren() { this.children = []; }
  setAttribute(k, v) { this.attrs[k] = v; }
}
const document = {createElementNS: (_, tag) => new Element(tag)};

test('React Flow positions are parent-relative and parents precede children', () => {
  const s = scene('bpmn-pools');
  const mapped = toReactFlow(s);
  const byId = new Map(mapped.nodes.map((n, i) => [n.id, i]));
  for (const node of s.nodes.filter(n => n.parentId)) {
    assert.ok(byId.get(node.parentId) < byId.get(node.id), `${node.parentId} must precede ${node.id}`);
    const parent = s.nodes.find(n => n.id === node.parentId).bounds;
    const mappedNode = mapped.nodes[byId.get(node.id)];
    assert.equal(mappedNode.position.x, node.bounds.x - parent.x);
    assert.equal(mappedNode.position.y, node.bounds.y - parent.y);
    assert.equal(mappedNode.parentId, node.parentId);
  }
  assert.deepEqual(mapped.labels, s.labels);
});

test('React Flow edges carry the engine route points exactly and expose endpoint handles', () => {
  const s = scene('state-tcp');
  const mapped = toReactFlow(s);
  assert.equal(mapped.edges.length, s.routes.filter(r => r.points.length >= 2).length);
  for (const edge of mapped.edges) {
    const route = s.routes.find(r => r.id === edge.id);
    assert.deepEqual(edge.data.points, route.points);
    assert.equal(routePath(edge.data.points).split(' ')[0], 'M');
  }
  const source = mapped.nodes.find(n => n.id === s.routes[0].source);
  assert.ok(source.data.handles.some(h => h.id === `source:${s.routes[0].id}`));
});

test('hidden markers keep React Flow endpoint handles; SVG marker IDs are isolated per viewer', () => {
  const s = scene('state-tcp');
  const hidden = {...s, showPorts: false};
  const a = new Element('svg'), b = new Element('svg');
  renderSvg(a, hidden, {document});
  renderSvg(b, s, {document});
  assert.equal(a.children.filter(e => e.tag === 'circle').length, 0);
  assert.notEqual(
    a.children.find(e => e.tag === 'polyline').attrs['marker-end'],
    b.children.find(e => e.tag === 'polyline').attrs['marker-end']);
  assert.ok(toReactFlow(hidden).nodes.every(n => n.data.handles.length >= 0));
  assert.ok(toReactFlow(hidden).edges.length > 0);
});

test('a conflicted route is highlighted in both viewers', () => {
  const s = scene('state-tcp');
  const flagged = {...s, routes: s.routes.map((r, i) => i === 0 ? {...r, invalid: true} : r)};
  const svg = new Element('svg');
  renderSvg(svg, flagged, {document});
  const lines = svg.children.filter(e => e.tag === 'polyline');
  assert.equal(lines[0].attrs.stroke, '#f08f80');
  assert.equal(toReactFlow(flagged).edges[0].data.invalid, true);
});

test('unsupported scene schemas fail explicitly', () => {
  assert.throws(() => checkScene({schemaVersion: 2}), /Unsupported scene schema/);
});


test('React Flow returns bus bars, junctions and hub references as overlays, optionally as one node', () => {
  const base = scene('state-tcp');
  // Without them nothing is added.
  const plain = toReactFlow(base, {overlayNode: true});
  assert.deepEqual([plain.busLines, plain.junctions, plain.hubRefs, plain.hulls], [[], [], [], []]);
  assert.ok(!plain.nodes.some(n => n.id === 'arqlet:overlay'));
  // A scene that has them: they come back in flow coordinates, unchanged.
  const busLines = [{id: 'can', label: 'CAN', kind: 'bus', bounds: {x: 10, y: 20, width: 200, height: 8},
    taps: [{edge: 't0', node: base.nodes[0].id, points: [{x: 30, y: 60}, {x: 30, y: 28}]}]}];
  const junctions = [{x: 50, y: 24}];
  const hubRefs = [{edge: 'h0', node: base.nodes[0].id, hub: 'gw', outgoing: true, text: 'Gateway',
    points: [{x: 0, y: 0}, {x: 18, y: 0}], label: {x: 21, y: -7, width: 60, height: 14}}];
  const s = {...base, busLines, junctions, hubRefs};
  const mapped = toReactFlow(s);
  assert.deepEqual(mapped.busLines, busLines);
  assert.deepEqual(mapped.junctions, junctions);
  assert.deepEqual(mapped.hubRefs, hubRefs);
  assert.ok(!mapped.nodes.some(n => n.id === 'arqlet:overlay'), 'no overlay node unless asked');
  assert.equal(mapped.edges.length, toReactFlow(base).edges.length, 'the edges stay those between nodes');
  // With `overlayNode`: one inert node over the scene's bounds carries them, with the origin to draw them inside it.
  const withNode = toReactFlow(s, {overlayNode: true});
  const overlay = withNode.nodes.find(n => n.id === 'arqlet:overlay');
  assert.equal(overlay.type, 'arqletOverlay');
  assert.deepEqual(overlay.position, {x: s.bounds.x, y: s.bounds.y});
  assert.deepEqual(overlay.data.origin, overlay.position);
  assert.equal(overlay.draggable, false);
  assert.equal(overlay.style.pointerEvents, 'none');
  assert.deepEqual(overlay.data.busLines, busLines);
  assert.equal(withNode.nodes.at(-1), overlay, 'after every scene node');
  // Hulls alone are reason enough for the overlay node.
  const hulls = [{dimension: 'zone', group: 'z1', label: 'Zone 1', points: [{x: 0, y: 0}, {x: 40, y: 0}, {x: 40, y: 30}]}];
  const hulled = toReactFlow({...base, membershipHulls: hulls}, {overlayNode: true});
  assert.deepEqual(hulled.hulls, hulls);
  assert.deepEqual(hulled.nodes.at(-1).data.hulls, hulls);
});

test('React Flow marks leaves draggable on request, never containers', () => {
  const s = scene('bpmn-pools');
  assert.ok(toReactFlow(s).nodes.every(n => n.draggable === false));
  const mapped = toReactFlow(s, {draggable: true});
  const container = new Set(s.nodes.filter(n => n.container).map(n => n.id));
  assert.ok(container.size > 0);
  for (const n of mapped.nodes) assert.equal(n.draggable, !container.has(n.id), n.id);
});

test('a collapsed container draws its declared ports with id and side, and names the member ports an end stands for (#769)', () => {
  const s = scene('state-tcp');
  const node = s.nodes[0];
  const at = {x: node.bounds.x, y: node.bounds.y + 10};
  const ports = [
    {id: 'm.in', nodeId: node.id, edgeId: 'e1', endpoint: 'target', side: 'left', position: at, explicit: true, standsFor: ['a.in']},
    {id: 'auto:e2:target', nodeId: node.id, edgeId: 'e2', endpoint: 'target', side: 'top', position: at, explicit: false, standsFor: ['c.p', 'c.q']},
    {id: 'm.out', nodeId: node.id, edgeId: 'e3', endpoint: 'source', side: 'right', position: at, explicit: true},
  ];
  const svg = new Element('svg');
  renderSvg(svg, {...s, showPorts: true, ports}, {document});
  const dots = new Map(svg.children.filter(e => e.attrs['data-port-id']).map(e => [e.attrs['data-port-id'], e]));
  assert.equal(dots.get('m.in').children[0].textContent, 'm.in · left · stands for a.in');
  assert.equal(dots.get('m.in').attrs['data-stands-for'], 'a.in');
  assert.equal(dots.get('auto:e2:target').attrs['data-stands-for'], 'c.p c.q');
  assert.equal(dots.get('auto:e2:target').children[0].textContent, 'auto:e2:target · top · stands for c.p, c.q');
  assert.equal('data-stands-for' in dots.get('m.out').attrs, false);
  assert.equal(dots.get('m.out').children[0].textContent, 'm.out · right');
});
