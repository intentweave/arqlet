// #770: the SVG renderer draws a net (the edges of one source port: a trunk, branches, junction points) once, not once per edge.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {renderSvg} from './svg.js';

class Element {
  constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; this.textContent = ''; }
  append(...items) { this.children.push(...items); }
  replaceChildren() { this.children = []; }
  setAttribute(k, v) { this.attrs[k] = v; }
}
const document = {createElementNS: (_, tag) => new Element(tag)};
const find = (e, pred, out = []) => { if (pred(e)) out.push(e); for (const c of e.children ?? []) find(c, pred, out); return out; };

const at = (x, y) => ({x, y});
// A fan of three edges from one source (the engine's answer for `trunks: "sourcePort"` on a one-source, three-target graph).
function fan(kinds = ['s', 's', 's']) {
  const scene = JSON.parse(readFileSync(new URL('fixtures/state-tcp.scene.json', import.meta.url), 'utf8'));
  const [a, t0, t1, t2] = scene.nodes.map(n => n.id);
  const routes = [
    ['e0', t0, [at(204, 153), at(222, 153), at(222, 75), at(240, 75)]],
    ['e1', t1, [at(204, 153), at(240, 153)]],
    ['e2', t2, [at(204, 153), at(222, 153), at(222, 231), at(240, 231)]],
  ];
  scene.routes = routes.map(([id, target, points], i) => ({id, kind: kinds[i], source: a, target, points, weight: 1, invalid: false}));
  scene.junctions = [at(222, 153)];
  scene.nets = [{
    id: `net:${a}`, source: a, trunk: [at(204, 153), at(222, 153)],
    branches: [
      {points: [at(222, 153), at(222, 75), at(240, 75)], edges: ['e0']},
      {points: [at(222, 153), at(240, 153)], edges: ['e1']},
      {points: [at(222, 153), at(222, 231), at(240, 231)], edges: ['e2']},
    ],
    junctions: [at(222, 153)],
    edges: [{edge: 'e0', branches: [0]}, {edge: 'e1', branches: [1]}, {edge: 'e2', branches: [2]}],
  }];
  return scene;
}
const draw = (scene, options = {}) => { const svg = new Element('svg'); renderSvg(svg, scene, {document, ...options}); return svg; };
const lines = svg => find(svg, e => e.tag === 'polyline' && e.attrs.class !== 'route-hit');

test('a net is drawn once: the trunk and one branch per edge, an arrow at the end of each branch only', () => {
  const svg = draw(fan());
  const drawn = lines(svg);
  assert.equal(drawn.length, 4, 'a trunk and three branches, not three whole routes');
  const trunk = drawn.find(e => e.attrs['data-net-part'] === 'trunk');
  assert.equal(trunk.attrs.points, '204,153 222,153');
  assert.equal(trunk.attrs['marker-end'], undefined, 'no arrow where the lines still part');
  assert.equal(trunk.attrs['data-route-ids'], 'e0 e1 e2');
  const branches = drawn.filter(e => e.attrs['data-net-part'] !== 'trunk');
  assert.deepEqual(branches.map(e => e.attrs['data-route-id']), ['e0', 'e1', 'e2']);
  assert.ok(branches.every(e => e.attrs['marker-end']), 'an arrow at each target');
  assert.equal(branches[0].attrs.points, '222,153 222,75 240,75');
  // Together they cover every line of the routes, none twice.
  assert.equal(drawn.map(e => e.attrs.points).join('|').split('222,153').length - 1, 4);
});

test('the junction of a net is drawn as a dot', () => {
  const dots = find(draw(fan()), e => e.tag === 'circle' && e.attrs.class === 'lw-junction');
  assert.deepEqual(dots.map(e => [e.attrs.cx, e.attrs.cy]), [[222, 153]]);
});

test('without nets every edge is drawn on its own, as before', () => {
  const scene = fan();
  delete scene.nets;
  scene.junctions = [];
  const drawn = lines(draw(scene));
  assert.deepEqual(drawn.map(e => e.attrs['data-route-id']), ['e0', 'e1', 'e2']);
  assert.equal(drawn[0].attrs.points, '204,153 222,153 222,75 240,75');
});

test('a net whose edges differ in look is drawn per edge, with its junction dots', () => {
  const style = {rules: [{selector: 'edge[kind=other]', style: {stroke: '#ff0000'}}]};
  const svg = draw(fan(['s', 'other', 's']), {style});
  assert.deepEqual(lines(svg).map(e => e.attrs['data-route-id']), ['e0', 'e1', 'e2']);
  assert.equal(find(svg, e => e.attrs.class === 'lw-junction').length, 1);
});

test('a selected edge lights its branch and the trunk, the other branches stay dim', () => {
  const drawn = lines(draw(fan(), {selectedRoute: 'e1'}));
  const opacity = part => drawn.find(e => e.attrs['data-net-part'] === part).attrs['stroke-opacity'];
  assert.equal(opacity('trunk'), 1);
  assert.equal(opacity('1'), 1);
  assert.ok(opacity('0') < 1);
});

test('a press on a net edge is reported by its route id', () => {
  const pressed = [];
  const svg = draw(fan(), {onSelectRoute: id => pressed.push(id)});
  const hits = find(svg, e => e.tag === 'polyline' && e.attrs.class === 'route-hit');
  assert.deepEqual(hits.map(e => e.attrs['data-route-id']), ['e0', 'e1', 'e2']);
  hits[1].onclick();
  assert.deepEqual(pressed, ['e1']);
});
