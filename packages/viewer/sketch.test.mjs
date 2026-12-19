// Acceptance for the sketch theme (#1000): the criteria of the issue, then the pieces.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {renderSvg} from './svg.js';
import {markHoverPath} from './hover-path.js';
import {createStyle, STYLE_PRESETS, DEFAULT_THEME} from './style.js';
import {sceneBuffers} from './scene-buffers.js';
import {sketchBand, sketchSeed, sketchRoute, sketchOutline, rectOutline, sketchHatch} from './sketch.js';

const fixture = name => JSON.parse(readFileSync(new URL(`./fixtures/${name}.scene.json`, import.meta.url)));

// A small DOM: elements with attributes, classes, children, and the few selectors the viewer's helpers use.
class El {
  constructor(tag) {
    this.tag = tag; this.children = []; this.attrs = {}; this.textContent = '';
    const classes = new Set();
    this.classList = {add: c => classes.add(c), remove: c => classes.delete(c), contains: c => classes.has(c), all: () => [...classes]};
    this.style = {setProperty() {}};
  }
  append(...c) { this.children.push(...c); }
  appendChild(c) { this.children.push(c); return c; }
  removeChild(c) { this.children = this.children.filter(x => x !== c); }
  replaceChildren() { this.children = []; }
  setAttribute(k, v) { this.attrs[k] = String(v); if (k === 'class') for (const c of String(v).split(' ')) this.classList.add(c); }
  getAttribute(k) { return this.attrs[k] ?? null; }
  get parentNode() { return null; }
  all() { return this.children.flatMap(c => [c, ...c.all()]); }
  querySelectorAll(sel) { return this.all().filter(e => matches(e, sel)); }
  querySelector(sel) { return this.querySelectorAll(sel)[0] ?? null; }
}
// `tag`, `tag[attr]`, `tag[attr="v"]`, `[attr]`, with `:not(.c)` and `.c` parts; a comma separates alternatives.
function matches(e, sel) {
  return sel.split(',').some(part => {
    const m = /^\s*([a-z]*)((?:\[[^\]]+\])*)((?:\.[\w-]+|:not\(\.[\w-]+\))*)\s*$/.exec(part);
    if (!m) throw Error(`selector ${part}`);
    if (m[1] && m[1] !== e.tag) return false;
    for (const [, k, v] of m[2].matchAll(/\[([\w-]+)(?:="([^"]*)")?\]/g)) if (v === undefined ? !(k in e.attrs) : e.attrs[k] !== v) return false;
    for (const [, neg, c] of m[3].matchAll(/(:not\()?\.([\w-]+)/g)) if (e.classList.contains(c) === Boolean(neg)) return false;
    return true;
  });
}
const document = {createElementNS: (_, tag) => new El(tag)};
const draw = (scene, options = {}) => { const svg = new El('svg'); renderSvg(svg, scene, {document, ...options}); return svg; };
const escape = s => String(s).replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;');
const markup = e => `<${e.tag}${Object.entries(e.attrs).sort(([a], [b]) => (a < b ? -1 : 1)).map(([k, v]) => ` ${k}="${escape(v)}"`).join('')}>${escape(e.textContent)}${e.children.map(markup).join('')}</${e.tag}>`;
// Marker ids come from a process-wide counter; hosts are fresh each time.
const normal = s => s.replace(/lw-arrow-\d+/g, 'lw-arrow-N');
const SKETCH = createStyle(STYLE_PRESETS.sketch);

// A dense fixture: a grid of 8 x 6 boxes, every box joined to its right, lower and lower-right neighbours by routes with
// bends, and ports on the box sides.
function dense() {
  const nodes = [], routes = [], ports = [];
  const W = 60, H = 30, GX = 30, GY = 24, cols = 8, rows = 6;
  for (let j = 0; j < rows; j++) for (let i = 0; i < cols; i++) nodes.push({id: `n${i}_${j}`, label: `n${i}_${j}`, kind: (i + j) % 2 ? 'a' : 'b', bounds: {x: i * (W + GX), y: j * (H + GY), width: W, height: H}});
  const at = (i, j) => nodes[j * cols + i].bounds;
  let k = 0;
  for (let j = 0; j < rows; j++) for (let i = 0; i < cols; i++) {
    const a = at(i, j), id = `n${i}_${j}`;
    const to = [[i + 1, j], [i, j + 1], [i + 1, j + 1]].filter(([x, y]) => x < cols && y < rows);
    for (const [x, y] of to) {
      const b = at(x, y), pts = [{x: a.x + a.width, y: a.y + a.height / 2}];
      if (x !== i && y !== j) pts.push({x: a.x + a.width + GX / 2, y: a.y + a.height / 2}, {x: a.x + a.width + GX / 2, y: b.y + b.height / 2});
      if (x !== i && y !== j) pts.push({x: b.x, y: b.y + b.height / 2});
      else if (y !== j) { pts.length = 0; pts.push({x: a.x + a.width / 2, y: a.y + a.height}, {x: b.x + b.width / 2, y: b.y}); }
      else pts.push({x: b.x, y: b.y + b.height / 2});
      const rid = `e${k++}`;
      routes.push({id: rid, source: id, target: `n${x}_${y}`, points: pts});
      ports.push({id: `p${rid}s`, nodeId: id, edgeId: rid, endpoint: 'source', side: 'east', position: pts[0]});
      ports.push({id: `p${rid}t`, nodeId: `n${x}_${y}`, edgeId: rid, endpoint: 'target', side: 'west', position: pts[pts.length - 1]});
    }
  }
  const xs = nodes.map(n => n.bounds.x + n.bounds.width), ys = nodes.map(n => n.bounds.y + n.bounds.height);
  return {schemaVersion: 1, revision: 1, layoutVersion: 1, bounds: {x: -10, y: -10, width: Math.max(...xs) + 20, height: Math.max(...ys) + 20}, nodes, routes, ports, showPorts: true, crossings: [], labels: []};
}
const scenes = () => [['state-tcp', fixture('state-tcp')], ['bpmn-pools', fixture('bpmn-pools')], ['dense', dense()]];

// --- Criterion 1: the same elements, the right ones marked -------------------------------------------------------

test('1. the sketch preset keeps the structure, the ids and the route ids', () => {
  for (const [name, scene] of scenes()) {
    const plain = draw(scene), sketch = draw(scene, {style: STYLE_PRESETS.sketch});
    const idsOf = (svg, attr) => svg.all().filter(e => attr in e.attrs).map(e => `${e.tag === 'g' ? 'g' : ''}${e.attrs[attr]}`);
    for (const attr of ['data-node-id', 'data-container-id', 'data-route-id', 'data-port-id', 'data-label-id']) assert.deepEqual(idsOf(sketch, attr), idsOf(plain, attr), `${name}: ${attr}`);
    // The same number of elements, tag for tag, except that boxes and discs become paths.
    const count = svg => svg.all().length;
    assert.equal(count(sketch), count(plain), name);
    const tags = svg => svg.all().filter(e => !['rect', 'circle', 'path', 'polygon'].includes(e.tag)).map(e => e.tag);
    assert.deepEqual(tags(sketch), tags(plain), name);
    assert.ok(sketch.all().some(e => e.tag === 'path' && e.classList.contains('lw-sketch')), `${name}: some box is sketched`);
    // Routes are still polylines with the same id, and their first stroke ends where the route does.
    for (const route of scene.routes) {
      const line = sketch.querySelector(`polyline[data-route-id="${route.id}"]:not(.route-hit)`);
      assert.ok(line, `${name}: ${route.id}`);
      const pts = line.attrs.points.split(' ').map(p => p.split(',').map(Number)), end = route.points[route.points.length - 1];
      assert.deepEqual(pts[pts.length - 1], [end.x, end.y], `${name}: ${route.id} ends at the route's end`);
    }
  }
});

test('1. selection, trace and hover mark the same elements as the default drawing', () => {
  const scene = dense(), pick = 'n3_2', route = scene.routes.find(r => r.source === pick);
  const selected = draw(scene, {style: STYLE_PRESETS.sketch, selected: pick});
  const shapeOf = (svg, id) => svg.querySelector(`g[data-node-id="${id}"]`).children.find(c => c.tag === 'path' || c.tag === 'rect' && !c.classList.contains('lw-hit'));
  assert.equal(shapeOf(selected, pick).attrs.stroke, SKETCH.theme.selectedStroke);
  assert.notEqual(shapeOf(selected, 'n0_0').attrs.stroke, SKETCH.theme.selectedStroke);

  const traced = draw(scene, {style: STYLE_PRESETS.sketch, trace: {nodes: [pick], routes: [route.id]}});
  assert.equal(shapeOf(traced, pick).attrs.stroke, SKETCH.theme.trace);
  assert.equal(traced.querySelector(`polyline[data-route-id="${route.id}"]:not(.route-hit)`).attrs.stroke, SKETCH.theme.trace);
  const other = scene.routes.find(r => r.id !== route.id);
  assert.equal(traced.querySelector(`polyline[data-route-id="${other.id}"]:not(.route-hit)`).attrs['stroke-opacity'], '0.25');

  const active = draw(scene, {style: STYLE_PRESETS.sketch, selectedRoute: route.id});
  assert.equal(active.querySelector(`polyline[data-route-id="${route.id}"]:not(.route-hit)`).attrs.stroke, SKETCH.theme.activeRoute);

  const plainHover = draw(scene), sketchHover = draw(scene, {style: STYLE_PRESETS.sketch});
  const path = {nodes: new Set([pick, 'n4_2']), routes: new Set([route.id])};
  const marked = svg => { markHoverPath(svg, scene, path, {document, inject: false}); return svg.all().filter(e => e.classList.contains('lw-hp-route') || e.classList.contains('lw-hp-node')).map(e => e.attrs['data-route-id'] ?? e.attrs['data-node-id']).sort(); };
  assert.deepEqual(marked(sketchHover), marked(plainHover));
  assert.deepEqual(marked(sketchHover), [route.id, pick, 'n4_2'].sort());
});

test('1. the GPU buffers draw the sketch too: same ids, more segments, arrowheads at the route ends', () => {
  const scene = dense();
  const plain = sceneBuffers(scene), sketch = sceneBuffers(scene, {style: STYLE_PRESETS.sketch});
  for (const k of [1, 3]) assert.deepEqual(sketch.layers[k].ids.filter(id => id !== null && String(id).startsWith('n')), plain.layers[k].ids.filter(id => id !== null && String(id).startsWith('n')), `layer ${k} ids`);
  assert.ok(sketch.layers[2].segments.length > 2 * plain.layers[2].segments.length, 'both strokes');
  assert.equal(sketch.layers[2].triangles.length, plain.layers[2].triangles.length, 'one arrowhead per route');
  // The arrowhead's tip is the route's end: the triangle vertex farthest along the last segment.
  const tri = sketch.layers[2].triangles, T = 7, tips = [];
  for (let i = 0; i + 3 * T <= tri.length; i += 3 * T) tips.push({x: tri[i + T], y: tri[i + T + 1]});
  assert.equal(tips.length, scene.routes.length);
  for (const route of scene.routes) {
    const end = route.points[route.points.length - 1];
    assert.ok(tips.some(t => Math.hypot(t.x - end.x, t.y - end.y) <= 0.81), `${route.id}: an arrowhead tip at the end`);
  }
  const again = sceneBuffers(scene, {style: STYLE_PRESETS.sketch});
  for (const k of [0, 1, 2, 3, 4]) assert.deepEqual(again.layers[k].segments, sketch.layers[k].segments, `layer ${k} is deterministic`);
});

// --- Criterion 2: byte-identical ---------------------------------------------------------------------------------

test('2. drawing twice gives byte-identical SVG, also with another roughness and hatching', () => {
  const styles = [STYLE_PRESETS.sketch, {...STYLE_PRESETS.sketch, rules: [...STYLE_PRESETS.sketch.rules, {selector: 'leaf', style: {hatch: true, roughness: 2}}]}];
  for (const [name, scene] of scenes()) for (const style of styles) {
    const a = normal(markup(draw(scene, {style}))), b = normal(markup(draw(scene, {style})));
    assert.equal(a, b, name);
  }
  // A scene's elements do not depend on what else is drawn: the same id gets the same strokes in another scene.
  const alone = sketchRoute([{x: 0, y: 0}, {x: 90, y: 0}, {x: 90, y: 50}], 'e5', 1);
  assert.deepEqual(sketchRoute([{x: 0, y: 0}, {x: 90, y: 0}, {x: 90, y: 50}], 'e5', 1), alone);
  assert.notDeepEqual(sketchRoute([{x: 0, y: 0}, {x: 90, y: 0}, {x: 90, y: 50}], 'e6', 1), alone, 'another id, other strokes');
  // The hash is a fixed function of the id: pinned values keep the pictures stable across versions and platforms.
  assert.equal(sketchSeed('a'), sketchSeed('a'));
  assert.deepEqual(['a', 'b', 'node:1'].map(id => sketchSeed(id)), PINNED_SEEDS);
});
const PINNED_SEEDS = [3999464523, 263927850, 3399666996];

// --- Criterion 3: readable --------------------------------------------------------------------------------------

const distToSegment = (p, a, b) => {
  const dx = b.x - a.x, dy = b.y - a.y, l2 = dx * dx + dy * dy;
  const t = l2 === 0 ? 0 : Math.max(0, Math.min(1, ((p.x - a.x) * dx + (p.y - a.y) * dy) / l2));
  return Math.hypot(p.x - (a.x + t * dx), p.y - (a.y + t * dy));
};
const distToPath = (p, pts, closed = false) => {
  let best = Infinity;
  for (let i = 0; i + 1 < pts.length + (closed ? 1 : 0); i++) best = Math.min(best, distToSegment(p, pts[i], pts[(i + 1) % pts.length]));
  return best;
};
const parsePoints = text => text.split(' ').map(p => { const [x, y] = p.split(',').map(Number); return {x, y}; });
const parsePath = d => d.split('Z').map(s => s.trim()).filter(Boolean).map(s => s.replace(/^M/, '').split(/ ?L ?|(?<= )L/).join(' ').trim().split(/\s+/).map(Number)).map(n => { const out = []; for (let i = 0; i < n.length; i += 2) out.push({x: n[i], y: n[i + 1]}); return out; });

test('3. routes stay inside the stated band, ends fixed, on a dense scene', () => {
  const scene = dense();
  for (const roughness of [0.5, 1, 2]) {
    const style = {...STYLE_PRESETS.sketch, rules: [{selector: '*', style: {strokeStyle: 'sketch', roughness}}]};
    const svg = draw(scene, {style}), band = sketchBand(roughness);
    let worst = 0;
    for (const route of scene.routes) {
      const line = svg.querySelector(`polyline[data-route-id="${route.id}"]:not(.route-hit)`);
      const pts = parsePoints(line.attrs.points), end = route.points[route.points.length - 1];
      assert.deepEqual(pts[pts.length - 1], end, 'the arrowhead sits at the route end');
      assert.ok(line.attrs['marker-end'], 'and it is still a marker at the end of the element');
      for (let i = 0; i < pts.length; i++) {
        worst = Math.max(worst, distToPath(pts[i], route.points));
        // Between two drawn points the stroke is straight: the middle must stay in the band as well.
        if (i > 0) worst = Math.max(worst, distToPath({x: (pts[i].x + pts[i - 1].x) / 2, y: (pts[i].y + pts[i - 1].y) / 2}, route.points));
      }
    }
    assert.ok(worst <= band + 1e-9, `roughness ${roughness}: the farthest point is ${worst}, the band ${band}`);
    assert.ok(worst > 0.2 * roughness, 'and it does wobble');
  }
});

test('3. boxes stay in the band; ports stay on the outline; a route does not seem to cross boxes it misses', () => {
  const scene = dense(), svg = draw(scene, {style: STYLE_PRESETS.sketch}), band = sketchBand(1);
  const outlines = new Map();
  for (const n of scene.nodes) {
    const g = svg.querySelector(`g[data-node-id="${n.id}"]`), shape = g.children.find(c => c.tag === 'path');
    const [line, echo] = parsePath(shape.attrs.d), b = n.bounds, truth = rectOutline(b, 7);
    for (const p of [...line, ...echo]) assert.ok(distToPath(p, truth, true) <= band + 1e-9, `${n.id}: ${distToPath(p, truth, true)}`);
    outlines.set(n.id, line);
  }
  for (const port of scene.ports) {
    // The port is drawn at the engine's position, on the true outline; the drawn outline passes within the band of it.
    const dot = svg.querySelector(`circle[data-port-id="${port.id}"]`);
    assert.deepEqual([+dot.attrs.cx, +dot.attrs.cy], [port.position.x, port.position.y]);
    assert.ok(distToPath(port.position, outlines.get(port.nodeId), true) <= band + 1e-9, `${port.id} stays on the outline`);
  }
  // Every route runs at least 12 from the boxes it does not end at (the fixture's gaps are 24 and 30): the drawn route, one band
  // wide, never touches one.
  for (const route of scene.routes) {
    const line = parsePoints(svg.querySelector(`polyline[data-route-id="${route.id}"]:not(.route-hit)`).attrs.points);
    for (const n of scene.nodes) {
      if (n.id === route.source || n.id === route.target) continue;
      const b = n.bounds;
      const inside = p => p.x > b.x && p.x < b.x + b.width && p.y > b.y && p.y < b.y + b.height;
      assert.equal(line.some(inside) || [0, 1, 2, 3].some(k => line.some((p, i) => i && segmentCrosses(line[i - 1], p, b))), false, `${route.id} seems to cross ${n.id}`);
    }
  }
});
function segmentCrosses(a, b, r) {
  // Whether the open segment a-b meets the rectangle's interior (sampled: 20 steps are plenty for segments of 40).
  for (let t = 0.05; t < 1; t += 0.05) { const x = a.x + (b.x - a.x) * t, y = a.y + (b.y - a.y) * t; if (x > r.x && x < r.x + r.width && y > r.y && y < r.y + r.height) return true; }
  return false;
}

test('3. the pieces: both strokes of a route and an outline keep their promises for any id', () => {
  for (const id of ['a', 'b', 'c', 'e1', 'ü', 'x'.repeat(200)]) for (const r of [0, 0.3, 1, 3]) {
    const route = [{x: 0, y: 0}, {x: 120, y: 0}, {x: 120, y: 80}, {x: 200, y: 80}];
    const {line, echo} = sketchRoute(route, id, r);
    assert.deepEqual([line[0], line[line.length - 1]], [route[0], route[3]], 'the first stroke keeps both ends');
    for (const p of [...line, ...echo]) assert.ok(distToPath(p, route) <= sketchBand(r) + 1e-9);
    const o = rectOutline({x: 5, y: 5, width: 90, height: 40}, 8), s = sketchOutline(o, id, r);
    for (const p of [...s.line, ...s.echo]) assert.ok(distToPath(p, o, true) <= sketchBand(r) + 1e-9);
  }
  assert.deepEqual(sketchRoute([{x: 1, y: 1}], 'a').echo, null);
  // Hatching stays inside its box and its disc.
  for (const h of sketchHatch({x: 10, y: 10, width: 80, height: 30}, 'h', 1, 7)) for (const [x, y] of [[h[0], h[1]], [h[2], h[3]]]) assert.ok(x >= 10 && x <= 90 && y >= 10 && y <= 40, `${x},${y}`);
  for (const h of sketchHatch({cx: 50, cy: 50, r: 20}, 'h', 1, 7)) for (const [x, y] of [[h[0], h[1]], [h[2], h[3]]]) assert.ok(Math.hypot(x - 50, y - 50) <= 20, `${x},${y}`);
});

test('3. a dashed route and a hatched box keep their meaning', () => {
  const scene = dense();
  const style = {rules: [{selector: '*', style: {strokeStyle: 'sketch'}}, {selector: 'edge', style: {dash: '4 2'}}, {selector: 'leaf', style: {hatch: true}}]};
  const svg = draw(scene, {style});
  const line = svg.querySelector('polyline[data-route-id="e0"]:not(.route-hit)');
  assert.equal(line.attrs['stroke-dasharray'], '4 2');
  assert.ok(parsePoints(line.attrs.points).length < 12, 'a dashed route is drawn once');
  const g = svg.querySelector('g[data-node-id="n1_1"]');
  assert.ok(g.children.some(c => c.classList.contains('lw-sketch-hatch') && c.attrs['pointer-events'] === 'none'));
});

// --- Criterion 4: the default is unchanged -------------------------------------------------------------------------

test('4. without the preset nothing changes: no sketch classes, no extra attributes, the same markup as an explicit default', () => {
  for (const [name, scene] of scenes()) {
    const none = normal(markup(draw(scene))), explicit = normal(markup(draw(scene, {style: STYLE_PRESETS.default}))), light = markup(draw(scene, {style: STYLE_PRESETS.light}));
    assert.equal(none, explicit, name);
    assert.ok(!/lw-sketch|stroke-linejoin|font-family/.test(none + light), name);
    assert.deepEqual(sceneBuffers(scene).layers.map(l => l.segments.length), sceneBuffers(scene, {style: STYLE_PRESETS.default}).layers.map(l => l.segments.length));
  }
  assert.equal(createStyle().isDefault, true);
  assert.equal(createStyle(STYLE_PRESETS.sketch).isDefault, false);
  assert.equal(createStyle({theme: DEFAULT_THEME}).isDefault, true);
  assert.equal(Object.isFrozen(STYLE_PRESETS), true);
});

test('the stroke style is a style field: a rule sets it per kind; fonts are an opt-in hint', () => {
  const scene = dense();
  const style = {rules: [{selector: 'leaf[kind=a]', style: {strokeStyle: 'sketch', roughness: 2}}]};
  const svg = draw(scene, {style});
  const sketched = scene.nodes.filter(n => svg.querySelector(`g[data-node-id="${n.id}"]`).children.some(c => c.tag === 'path'));
  assert.deepEqual(sketched.map(n => n.kind).filter((k, i, all) => all.indexOf(k) === i), ['a']);
  assert.equal(svg.querySelector('polyline[data-route-id="e0"]:not(.route-hit)').attrs['stroke-linejoin'], undefined, 'routes of the plain rule are plain');
  assert.equal(createStyle(STYLE_PRESETS.sketch).font, undefined, 'the preset brings no font');
  const host = new El('svg');
  renderSvg(host, scene, {document, style: {...STYLE_PRESETS.sketch, font: "'Some Hand', system-ui, sans-serif"}});
  assert.equal(host.attrs['font-family'], "'Some Hand', system-ui, sans-serif");
  const plain = new El('svg');
  renderSvg(plain, scene, {document, style: STYLE_PRESETS.sketch});
  assert.equal(plain.attrs['font-family'], undefined);
});

// --- Criterion 5: types and README ------------------------------------------------------------------------------

test('5. the hand-written types cover the new fields and the README shows the preset', () => {
  const dts = readFileSync(new URL('./style.d.ts', import.meta.url), 'utf8');
  for (const word of ['strokeStyle', 'roughness', 'hatch', "'sketch'", 'font?: string']) assert.ok(dts.includes(word), `style.d.ts mentions ${word}`);
  assert.match(dts, /'default' \| 'byKind' \| 'metro' \| 'light' \| 'sketch'/);
  const sk = readFileSync(new URL('./sketch.d.ts', import.meta.url), 'utf8');
  for (const name of ['sketchBand', 'sketchRoute', 'sketchOutline', 'sketchHatch', 'sketchSeed', 'sketchOf']) assert.ok(sk.includes(name), name);
  const readme = readFileSync(new URL('./README.md', import.meta.url), 'utf8');
  assert.match(readme, /STYLE_PRESETS\.sketch/);
  const pkg = JSON.parse(readFileSync(new URL('./package.json', import.meta.url), 'utf8'));
  assert.ok(pkg.exports['./sketch.js'] && pkg.files.includes('sketch.js') && pkg.files.includes('sketch.d.ts'));
});
