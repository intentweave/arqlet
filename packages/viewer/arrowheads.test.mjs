// Provisional (#1152): arrowheads and line styles, one look in every renderer.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {renderSvg} from './svg.js';
import {sceneBuffers, TRIANGLE_STRIDE, SEGMENT_STRIDE} from './scene-buffers.js';
import {toReactFlow} from './react-flow.js';
import {createStyle} from './style.js';
import {ARROW_SHAPES, arrowShapeOf, trimOf, trimPoints, headTriangles} from './arrowheads.js';

class El { constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; } append(...c) { this.children.push(...c); } replaceChildren() { this.children = []; } setAttribute(k, v) { this.attrs[k] = v; } }
const walk = (e, f) => { f(e); for (const c of e.children ?? []) walk(c, f); };
const box = (id, x, w = 60) => ({id, kind: 'leaf', label: id, parentId: null, bounds: {x, y: 40, width: w, height: 40}, container: false});
const scene = (extra = {}) => ({
  schemaVersion: 1, revision: 1, layoutVersion: 1, bounds: {x: 0, y: 0, width: 300, height: 120}, showPorts: false,
  nodes: [box('a', 20), box('b', 200)],
  routes: [{id: 'a->b', source: 'a', target: 'b', points: [{x: 80, y: 60}, {x: 200, y: 60}], weight: 1, ...extra}],
  ports: [], labels: [], crossings: [],
});
const sheet = style => ({rules: [{selector: 'edge', style}]});
const svgOf = (s, style) => { const host = new El('svg'); renderSvg(host, s, {document: {createElementNS: (_, t) => new El(t)}, style: style && sheet(style)}); return host; };
const lineOf = host => { let l; walk(host, e => { if (e.tag === 'polyline' && e.attrs['data-route-id'] && e.attrs.class !== 'route-hit') l = e; }); return l; };
const markerById = (host, url) => { let m; const id = /url\(#(.+)\)/.exec(url)[1]; walk(host, e => { if (e.tag === 'marker' && e.attrs.id === id) m = e; }); return m; };
const tris = (s, style) => sceneBuffers(s, {style: style && sheet(style)}).layers[2].triangles.length / TRIANGLE_STRIDE / 3;

test('every kind of head is emitted by renderSvg (a marker of that shape) and by the GPU buffers (its triangles)', () => {
  const expected = {triangle: 'path', hollowTriangle: 'path', open: 'path', diamond: 'path', filledDiamond: 'path', circle: 'circle'};
  for (const shape of ARROW_SHAPES) {
    const host = svgOf(scene(), {arrowHead: shape}), line = lineOf(host);
    if (shape === 'none') {
      assert.equal(line.attrs['marker-end'], undefined, 'none: no marker');
      assert.equal(tris(scene(), {arrowHead: shape}), 0, 'none: no triangles');
      continue;
    }
    const m = markerById(host, line.attrs['marker-end']);
    assert.equal(m.children[0].tag, expected[shape], shape);
    const hollow = ['hollowTriangle', 'open', 'diamond'].includes(shape);
    assert.equal(m.children[0].attrs.fill === 'none', hollow, `${shape}: outline or filled`);
    assert.ok(tris(scene(), {arrowHead: shape}) >= 1, `${shape}: triangles on the GPU`);
  }
  assert.equal(tris(scene(), {arrowHead: 'triangle'}), 1);
  assert.equal(tris(scene(), {arrowHead: 'filledDiamond'}), 2);
  assert.equal(tris(scene(), {arrowHead: 'open'}), 4, 'two strokes of two triangles');
  assert.equal(tris(scene(), {arrowHead: 'hollowTriangle'}), 6);
  assert.equal(tris(scene(), {arrowHead: 'diamond'}), 8);
});

test('the default head is unchanged: marker, triangle and corners', () => {
  const plain = svgOf(scene()), line = lineOf(plain);
  assert.match(line.attrs['marker-end'], /^url\(#lw-arrow-\d+\)$/);
  assert.equal(tris(scene()), 1);
  const [a, tip, c] = headTriangles('triangle', {x: 100, y: 50}, 1, 0)[0];
  assert.deepEqual([a, tip, c].map(p => p.map(v => +v.toFixed(6))), [[92.8, 46], [100.8, 50], [92.8, 54]]);
});

test('a hollow head hides no line: the route ends at the head base, the tip stays at the target', () => {
  const host = svgOf(scene(), {arrowHead: 'hollowTriangle'}), line = lineOf(host);
  assert.equal(line.attrs.points, '80,60 192,60', 'cut by the head size (8)');
  assert.equal(markerById(host, line.attrs['marker-end']).attrs.refX, 0, 'the marker starts at the cut end');
  const [v] = sceneBuffers(scene(), {style: sheet({arrowHead: 'hollowTriangle'})}).layers[2].segments.slice(0, SEGMENT_STRIDE).slice(2, 3);
  assert.equal(v, 192, 'the GPU line is cut as well');
  const t = sceneBuffers(scene(), {style: sheet({arrowHead: 'hollowTriangle'})}).layers[2].triangles;
  const xs = []; for (let i = 0; i < t.length; i += TRIANGLE_STRIDE) xs.push(t[i]);
  assert.ok(Math.abs(Math.max(...xs) - 200) < 1.2, 'the tip lies at the end of the route');
  // A filled head cuts nothing.
  assert.equal(lineOf(svgOf(scene(), {arrowHead: 'filledDiamond'})).attrs.points, '80,60 200,60');
  // A last segment shorter than the head is not cut.
  assert.deepEqual(trimPoints([{x: 0, y: 0}, {x: 5, y: 0}], 0, 8).map(p => p.x), [0, 5]);
});

test('arrowStart draws a head at the source as well, in every renderer', () => {
  const style = {arrowHead: 'open', arrowStart: 'diamond'};
  const host = svgOf(scene(), style), line = lineOf(host);
  assert.ok(markerById(host, line.attrs['marker-start']) && markerById(host, line.attrs['marker-end']));
  assert.equal(line.attrs.points, '88,60 200,60', 'cut at the source by the diamond');
  assert.equal(tris(scene(), style), 4 + 8);
  assert.equal(tris(scene(), {arrowStart: 'none'}), 1, 'none at the source: the target head only');
  assert.equal(lineOf(svgOf(scene(), {arrowStart: 'circle'})).attrs['marker-start'] !== undefined, true);
  assert.equal(lineOf(svgOf(scene())).attrs['marker-start'], undefined, 'no head at the source by default');
});

test('arrow: none draws no head or tail; a colour colours every shape', () => {
  assert.equal(tris(scene(), {arrow: 'none', arrowHead: 'diamond', arrowStart: 'diamond'}), 0);
  const host = svgOf(scene(), {arrow: '#ccdd00', arrowHead: 'circle'});
  assert.equal(markerById(host, lineOf(host).attrs['marker-end']).children[0].attrs.fill, '#ccdd00');
  const t = sceneBuffers(scene(), {style: sheet({arrow: '#ccdd00', arrowHead: 'circle'})}).layers[2].triangles;
  assert.deepEqual([...t.slice(3, 6)].map(v => Math.round(v * 255)), [0xcc, 0xdd, 0x00]);
});

test('line styles by name: solid, dashed, dotted, and a raw pattern as before', () => {
  const dash = name => createStyle(sheet({dash: name})).edge({id: 'e'}).dash;
  assert.equal(dash('dashed'), '6 4');
  assert.equal(dash('dotted'), '1.5 3.5');
  assert.equal(dash('solid'), '');
  assert.equal(dash('4 2'), '4 2');
  assert.equal(lineOf(svgOf(scene(), {dash: 'dashed'})).attrs['stroke-dasharray'], '6 4');
  assert.equal(lineOf(svgOf(scene(), {dash: 'solid'})).attrs['stroke-dasharray'], undefined);
  const seg = name => sceneBuffers(scene(), {style: sheet({dash: name})}).layers[2].segments.slice(6, 8);
  assert.deepEqual([...seg('dashed')], [6, 4]);
  assert.deepEqual([...seg('dotted')], [1.5, 3.5]);
  assert.deepEqual([...seg('solid')], [0, 0]);
  const flow = toReactFlow(scene(), {style: sheet({dash: 'dotted', arrowHead: 'diamond', arrowStart: 'open'})}).edges[0].data.look;
  assert.deepEqual([flow.dash, flow.arrowHead, flow.arrowStart], ['1.5 3.5', 'diamond', 'open']);
});

test('shape names: unknown is the default, none is null, the cut of filled heads is zero', () => {
  assert.equal(arrowShapeOf('lollipop'), 'triangle');
  assert.equal(arrowShapeOf(undefined), 'triangle');
  assert.equal(arrowShapeOf('none'), null);
  assert.deepEqual(ARROW_SHAPES.map(trimOf), [0, 8, 0, 8, 0, 0, 0]);
});
