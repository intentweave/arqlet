// Provisional (#447, ADR 0043 step 3): the renderer draws the open ends of a scope session as dashed stubs with a thick end
// point and the count beside them, in the edge's direction, and takes no pointer events on them.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {renderSvg} from './svg.js';

class Element {
  constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; this.text = undefined; }
  append(...items) { this.children.push(...items); }
  replaceChildren() { this.children = []; }
  setAttribute(k, v) { this.attrs[k] = v; }
  set textContent(v) { this.text = v; }
  get textContent() { return this.text; }
  find(tag) { return this.children.flatMap(c => [...(c.tag === tag ? [c] : []), ...c.find(tag)]); }
}
const document = {createElementNS: (_, tag) => new Element(tag)};
const node = (id, bounds) => ({id, label: id, kind: 'node', parentId: null, bounds, container: false, aggregate: false, collapsed: false, invalid: false});

const end = (direction, count, points) => ({
  id: `open:a:${direction}:stub`, node: 'a', direction, end: 'stub', count, kinds: ['calls'], farEnds: ['x', 'y'], farEndCount: 2,
  points, label: {x: 150, y: 20, width: 14.5, height: 14},
});

const sceneWith = openEnds => ({
  schemaVersion: 1,
  bounds: {x: -40, y: -40, width: 400, height: 240},
  nodes: [node('a', {x: 10, y: 10, width: 80, height: 40})],
  routes: [], ports: [], crossings: [], labels: [], showPorts: false,
  openEnds,
});

test('an open end is a dashed stub with an end point, a count and a tooltip, and takes no pointer events', () => {
  const svg = new Element('svg');
  renderSvg(svg, sceneWith([end('out', 3, [{x: 90, y: 30}, {x: 114, y: 30}])]), {document});
  const group = svg.find('g').find(g => g.attrs.class === 'lw-open-end');
  assert.ok(group, 'drawn');
  assert.equal(group.attrs['pointer-events'], 'none');
  const line = group.find('polyline')[0];
  assert.equal(line.attrs.points, '90,30 114,30');
  assert.ok(line.attrs['stroke-dasharray']);
  const dot = group.find('circle')[0];
  assert.deepEqual([dot.attrs.cx, dot.attrs.cy], [114, 30], 'the thick end point is at the free end of an outgoing end');
  assert.equal(group.find('text')[0].text, '3');
  assert.match(group.find('title')[0].text, /3 edges out of a .*x, y/);
});

test('an incoming end has its end point at the first point, and a single edge needs no count', () => {
  const svg = new Element('svg');
  renderSvg(svg, sceneWith([end('in', 1, [{x: -14, y: 30}, {x: 10, y: 30}])]), {document});
  const group = svg.find('g').find(g => g.attrs.class === 'lw-open-end');
  const dot = group.find('circle')[0];
  assert.deepEqual([dot.attrs.cx, dot.attrs.cy], [-14, 30]);
  assert.equal(group.find('text').length, 0);
});

test('a scene without open ends draws none', () => {
  const svg = new Element('svg');
  renderSvg(svg, sceneWith(undefined), {document});
  assert.equal(svg.find('g').filter(g => g.attrs.class === 'lw-open-end').length, 0);
});

test('with onOpenEnd a press on the stub reports the end; without it nothing is pressable', () => {
  const svg = new Element('svg');
  const pressed = [];
  renderSvg(svg, sceneWith([end('out', 2, [{x: 90, y: 30}, {x: 120, y: 30}])]), {document, onOpenEnd: e => pressed.push(e.id)});
  const group = svg.find('g').find(g => g.attrs.class === 'lw-open-end');
  assert.equal(group.attrs['pointer-events'], 'all');
  group.onclick({});
  assert.deepEqual(pressed, ['open:a:out:stub']);
});

test('a pressable open end is focusable and answers Enter and Space, not other keys', () => {
  const svg = new Element('svg');
  const pressed = [];
  renderSvg(svg, sceneWith([end('out', 2, [{x: 90, y: 30}, {x: 120, y: 30}])]), {document, onOpenEnd: e => pressed.push(e.id)});
  const group = svg.find('g').find(g => g.attrs.class === 'lw-open-end');
  assert.equal(group.attrs.role, 'button');
  assert.equal(group.attrs.tabindex, '0');
  group.onkeydown({key: 'Enter'});
  group.onkeydown({key: ' '});
  group.onkeydown({key: 'a'});
  assert.equal(pressed.length, 2);
});

test('a stub of a scope (openEnds "all") is drawn greyed with a tooltip, and only the nodes listed in `stubs`', () => {
  const svg = new Element('svg');
  const scene = {...sceneWith(undefined), nodes: [node('a', {x: 10, y: 10, width: 80, height: 40}), node('s', {x: 150, y: 10, width: 80, height: 40})], stubs: ['s']};
  renderSvg(svg, scene, {document});
  const groups = svg.find('g').filter(g => g.attrs['data-node-id']);
  const stub = groups.find(g => g.attrs['data-node-id'] === 's');
  assert.equal(stub.attrs['data-stub'], 'true');
  assert.equal(stub.attrs.opacity, '.45');
  assert.match(stub.find('title')[0].text, /not loaded/);
  assert.equal(groups.find(g => g.attrs['data-node-id'] === 'a').attrs['data-stub'], undefined);
});
