// #295: a standalone SVG string from a scene, without a DOM. One painter: the same drawing as renderSvg.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {renderSvg} from './svg.js';
import {sceneToSvg} from './svg-export.js';
import {STYLE_PRESETS} from './style.js';

const scene = name => JSON.parse(readFileSync(new URL(`fixtures/${name}.scene.json`, import.meta.url), 'utf8'));

// The drawing of renderSvg on a minimal DOM, serialised on its own (an independent route to the same markup).
class Element {
  constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; this.textContent = ''; }
  append(...items) { this.children.push(...items); }
  replaceChildren() { this.children = []; }
  setAttribute(k, v) { this.attrs[k] = v; }
}
const esc = s => String(s).replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
const markup = n => {
  const attrs = Object.entries(n.attrs).map(([k, v]) => ` ${k}="${esc(v)}"`).join('');
  const inner = (n.textContent ? esc(n.textContent) : '') + n.children.map(markup).join('');
  return inner ? `<${n.tag}${attrs}>${inner}</${n.tag}>` : `<${n.tag}${attrs}/>`;
};
const viaRenderSvg = (s, options = {}) => {
  const svg = new Element('svg');
  renderSvg(svg, s, {document: {createElementNS: (_, t) => new Element(t)}, ...options});
  svg.setAttribute('xmlns', 'http://www.w3.org/2000/svg');
  return markup(svg).replace(/lw-arrow-\d+/g, 'lw-arrow');
};

test('a standalone document: xmlns, viewBox, size, embedded marker, no handlers', () => {
  const s = scene('state-tcp'), out = sceneToSvg(s);
  assert.ok(out.startsWith('<svg '), 'the root is the svg element, no XML prolog or DOM');
  assert.match(out, /xmlns="http:\/\/www\.w3\.org\/2000\/svg"/);
  const b = s.bounds;
  assert.ok(out.includes(`viewBox="${b.x} ${b.y} ${b.width} ${b.height}"`));
  assert.ok(out.includes(`width="${b.width}"`) && out.includes(`height="${b.height}"`));
  assert.ok(out.includes('<marker id="lw-arrow"'), 'the arrowhead is inside the file');
  assert.ok(!/\bon[a-z]+=/.test(out), 'no event attributes');
});

test('the drawing is the one renderSvg makes', () => {
  for (const name of ['state-tcp', 'bpmn-pools']) assert.equal(sceneToSvg(scene(name)), viaRenderSvg(scene(name)), name);
  const metro = {style: STYLE_PRESETS.metro, scale: 2};
  assert.equal(sceneToSvg(scene('state-tcp'), metro), viaRenderSvg(scene('state-tcp'), metro), 'a style and a scale');
});

test('the output is deterministic and several files in one page do not share ids by accident', () => {
  const s = scene('state-tcp');
  assert.equal(sceneToSvg(s), sceneToSvg(s), 'same input, same bytes');
  const a = sceneToSvg(s, {idPrefix: 'a'}), b = sceneToSvg(s, {idPrefix: 'b'});
  assert.ok(a.includes('id="a"') && a.includes('url(#a)') && !a.includes('lw-arrow'));
  assert.ok(b.includes('id="b"') && !b.includes('id="a"'));
});

test('title, background and theme', () => {
  const s = scene('state-tcp'), b = s.bounds;
  const out = sceneToSvg(s, {title: 'A <state> & "machine"', background: '#0f1824'});
  assert.ok(out.includes('role="img"'));
  assert.ok(out.includes('<title>A &lt;state&gt; &amp; &quot;machine&quot;</title>'));
  assert.ok(out.includes(`<rect x="${b.x}" y="${b.y}" width="${b.width}" height="${b.height}" fill="#0f1824"/>`));
  assert.ok(out.indexOf('<title>') < out.indexOf('fill="#0f1824"') && out.indexOf('fill="#0f1824"') < out.indexOf('<defs>'), 'title, background, then the drawing');
  assert.ok(!sceneToSvg(s).includes('role="img"') && !sceneToSvg(s).includes('<title>A'));
  const light = sceneToSvg(s, {style: STYLE_PRESETS.sketch});
  assert.notEqual(light, sceneToSvg(s), 'a style changes the drawing');
});

test('text is escaped and control characters cannot break the XML', () => {
  const s = scene('state-tcp');
  s.nodes.find(n => !n.container).label = 'a<b>&"c\u0001d';
  const out = sceneToSvg(s);
  assert.ok(out.includes('a&lt;b&gt;&amp;&quot;cd'));
  assert.ok(!/[\u0000-\u0008\u000b\u000c\u000e-\u001f]/.test(out));
});

test('ports, bus lines and partly shown containers come out', () => {
  const s = scene('state-tcp');
  const leaf = s.nodes.find(n => !n.container);
  s.showPorts = true;
  s.ports = [{id: 'p1', nodeId: leaf.id, side: 'east', position: {x: 5, y: 6}, edgeId: 'e', endpoint: 'source'}];
  s.busLines = [{id: 'bus', label: 'main bus', kind: 'bus', bounds: {x: 0, y: -60, width: 200, height: 6}, taps: [{edge: 'in0', node: leaf.id, points: [{x: 10, y: -20}, {x: 10, y: -54}]}]}];
  s.nodes.push({...leaf, id: 'rest:x', kind: 'rest', label: '+3 more'});
  const out = sceneToSvg(s);
  assert.ok(out.includes('data-port-id="p1"'));
  assert.ok(out.includes('class="node lw-bus-line"') && out.includes('main bus'));
  const rest = out.match(/<g [^>]*data-node-id="rest:x"[^>]*>(.*?)<\/g>/)[1];
  assert.ok(rest.includes('stroke-dasharray="6 4"'), 'a rest is dashed in the file as in the browser');
});

test('metro ticks and station names', () => {
  const s = scene('state-tcp');
  const out = sceneToSvg(s, {style: STYLE_PRESETS.metro});
  assert.equal(out, viaRenderSvg(s, {style: STYLE_PRESETS.metro}));
});

test('a scene with another schema is refused, as renderSvg does', () => {
  assert.throws(() => sceneToSvg({...scene('state-tcp'), schemaVersion: 2}), /schema/);
});
