// Provisional (#1071): the multicolour sheets volt and signal: group colours per container, an edge colour, stroke widths
// (and a bold variant), a glow filter, label weight.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {renderSvg} from './svg.js';
import {sceneToSvg} from './svg-export.js';
import {createStyle, themeSheet, contrastRatio, CANDIDATE_SHEETS, MONO_DARK} from './style.js';

const scene = JSON.parse(readFileSync(new URL('fixtures/bpmn-pools.scene.json', import.meta.url), 'utf8'));
class Element {
  constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; this.textContent = ''; }
  append(...items) { this.children.push(...items); }
  replaceChildren() { this.children = []; }
  setAttribute(k, v) { this.attrs[k] = v; }
}
const document = {createElementNS: (_, tag) => new Element(tag)};
const draw = (options = {}) => { const svg = new Element('svg'); renderSvg(svg, scene, {document, idPrefix: 'a', ...options}); return svg; };
const all = (e, out = []) => { out.push(e); for (const c of e.children) all(c, out); return out; };
const frame = (svg, id) => all(svg).find(e => e.attrs['data-container-id'] === id && e.tag === 'rect');
const shape = (svg, id) => all(svg).find(e => e.attrs['data-node-id'] === id).children.find(c => c.tag === 'rect' && c.attrs.class !== 'lw-hit');
const route = (svg, id) => all(svg).find(e => e.tag === 'polyline' && e.attrs['data-route-id'] === id && e.attrs.fill === 'none' && e.attrs['stroke-width'] !== 10);
const four = ['s-msg', 's-validate', 's-split', 'f-pick'];
const {volt, signal, voltBold, signalBold} = CANDIDATE_SHEETS;

test('the sheets carry the colours of the issue', () => {
  assert.deepEqual(volt.page.groups, ['#3ad6ff', '#5cf2a8', '#ff5fa2', '#ffb21f', '#a58cff']);
  assert.deepEqual(signal.page.groups, ['#ff4a1c', '#b8860b', '#2f4cff', '#00a18a', '#d6237a']);
  assert.equal(volt.page.edge, '#c4ff3a');
  assert.equal(signal.page.edge, '#2b2838');
  assert.equal(volt.page.surface, '#0b0f1f');
  assert.deepEqual(volt.page.gradient, {from: '#7d5cff', to: '#c4ff3a'});
  assert.deepEqual(signal.page.surfaceGradient, {from: '#fbf8f2', to: '#f0e9ff'});
  assert.equal(volt.page.glow, true);
  assert.equal(signal.page.glow, undefined);
  assert.deepEqual(volt.page.strokes, {frame: 2, node: 2.6, route: 2.6});
  assert.deepEqual(voltBold.page.strokes, {frame: 4, node: 4, route: 3.5});
  assert.deepEqual(signalBold.page.groups, signal.page.groups);
  assert.equal(volt.page.labelWeight, 600);
  assert.ok(Object.isFrozen(voltBold));
});

test('contrast: ink 7:1 against both surfaces, groups and edge 3:1 (graphics)', () => {
  for (const sheet of [volt, signal, voltBold, signalBold]) {
    const p = sheet.page;
    for (const bg of [p.surface, p.surfaceGradient.from, p.surfaceGradient.to]) assert.ok(contrastRatio(p.ink, bg) >= 7, `ink on ${bg}`);
    for (const fg of [...p.groups, p.edge]) assert.ok(contrastRatio(fg, p.surface) >= 3, `${fg} on the surface: ${contrastRatio(fg, p.surface).toFixed(2)}`);
  }
});

test('each container takes a colour of its own, in order of appearance; leaves follow their container', () => {
  const svg = draw({style: volt}), g = volt.page.groups;
  assert.equal(frame(svg, 'pool:customer').attrs.stroke, g[0]);
  assert.equal(frame(svg, 'pool:shop').attrs.stroke, g[1]);
  assert.equal(frame(svg, 'lane:sales').attrs.stroke, g[2], 'a lane has a colour of its own, not its pool\'s');
  assert.equal(frame(svg, 'lane:fulfilment').attrs.stroke, g[3]);
  assert.equal(frame(svg, 'pool:logistics').attrs.stroke, g[4]);
  assert.equal(frame(svg, 'pool:shop').attrs['stroke-width'], 2);
  assert.equal(frame(draw({style: voltBold}), 'pool:shop').attrs['stroke-width'], 4);
  // Stable: the same colours with a highlight.
  assert.equal(frame(draw({style: volt, highlight: four}), 'pool:logistics').attrs.stroke, g[4]);
});

test('highlighted leaves in their group colour, routes between them in the edge colour, round, with widths', () => {
  const svg = draw({style: volt, highlight: four}), g = volt.page.groups;
  assert.equal(shape(svg, 's-msg').attrs.stroke, g[2], 'a leaf in lane:sales');
  assert.equal(shape(svg, 'f-pick').attrs.stroke, g[3], 'a leaf in lane:fulfilment');
  assert.equal(shape(svg, 's-msg').attrs['stroke-width'], 2.6);
  assert.equal(shape(svg, 's-msg').attrs.filter, 'url(#a-glow)');
  assert.notEqual(shape(svg, 'c-start').attrs.stroke, g[0], 'a dimmed leaf keeps today\'s look');
  assert.equal(shape(svg, 'c-start').attrs['stroke-width'], undefined);
  assert.equal(shape(svg, 'c-start').attrs.filter, undefined);
  for (const id of ['e3', 'e9']) {
    const r = route(svg, id);
    assert.equal(r.attrs.stroke, '#c4ff3a');
    assert.equal(r.attrs['stroke-width'], 2.6);
    assert.equal(r.attrs.filter, 'url(#a-glow)');
  }
  assert.equal(route(svg, 'e1').attrs.stroke, createStyle(volt).theme.route);
  assert.ok(all(svg).filter(e => e.tag === 'polyline' && e.attrs['data-route-id']).every(e => e.attrs['stroke-linecap'] === 'round' && e.attrs['stroke-linejoin'] === 'round'));
  const bold = draw({style: voltBold, highlight: four});
  assert.equal(shape(bold, 's-msg').attrs['stroke-width'], 4);
  assert.equal(route(bold, 'e3').attrs['stroke-width'], 3.5);
});

test('glow is a filter in defs under the id prefix, only where the sheet says so', () => {
  const svg = draw({style: volt, highlight: four});
  const filter = all(svg).find(e => e.tag === 'filter');
  assert.equal(filter.attrs.id, 'a-glow');
  assert.ok(all(filter).some(e => e.tag === 'feGaussianBlur') && all(filter).some(e => e.tag === 'feMerge'));
  assert.ok(!all(draw({style: signal, highlight: four})).some(e => e.tag === 'filter'));
  assert.equal(shape(draw({style: signal, highlight: four}), 's-msg').attrs.filter, undefined);
  assert.ok(!all(draw({style: volt})).some(e => e.tag === 'filter'), 'no highlight, no glow');
  // Two scenes on one page stay apart.
  const a = sceneToSvg(scene, {style: volt, highlight: four, idPrefix: 'one'}), b = sceneToSvg(scene, {style: volt, highlight: four, idPrefix: 'two', background: true});
  assert.match(a, /id="one-glow"/); assert.match(a, /filter="url\(#one-glow\)"/); assert.ok(!a.includes('two-'));
  assert.match(b, /id="two-glow"/); assert.ok(!b.includes('one-'));
});

test('ports are filled with the ink, and labels take the sheet\'s weight', () => {
  const svg = draw({style: signal, highlight: four});
  const ports = all(svg).filter(e => e.attrs['data-port-id'] && e.tag === 'circle');
  assert.ok(ports.length > 0 && ports.every(p => p.attrs.fill === '#14121a'));
  const texts = all(svg).filter(e => e.tag === 'text' && e.textContent);
  assert.ok(texts.length > 20 && texts.every(t => t.attrs['font-weight'] === 600 || t.attrs['font-weight'] === '600'));
  assert.ok(!all(draw({style: MONO_DARK})).some(e => e.attrs['font-weight'] === 600));
});

test('a custom sheet with groups works; a sheet without them draws as before', () => {
  const custom = themeSheet({surface: '#101010', ink: '#f0f0f0', accent: '#ff0000', highlight: '#00ff00', groups: ['#ff0000', 'rgb(0, 255, 0)'], edge: '#ffffff', strokes: {frame: 3}});
  assert.deepEqual(custom.page.groups, ['#ff0000', '#00ff00']);
  const svg = draw({style: custom});
  assert.equal(frame(svg, 'pool:logistics').attrs.stroke, '#ff0000', 'colours wrap');
  assert.equal(frame(svg, 'pool:logistics').attrs['stroke-width'], 3);
  assert.throws(() => themeSheet({surface: '#101010', ink: '#f0f0f0', accent: '#ff0000', highlight: '#00ff00', groups: []}), /groups/);
  assert.equal(frame(draw({style: MONO_DARK}), 'pool:shop').attrs['stroke-width'], undefined);
});
