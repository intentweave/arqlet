// Provisional (#1065, ADR 0047 section 9.8): theme sheets, line drawing, highlight and dim, labels by drawn size, opacity of frames.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {renderSvg} from './svg.js';
import {sceneToSvg} from './svg-export.js';
import {sceneTransition} from './scene-transition.js';
import {createStyle, themeSheet, sheetFromCss, contrastRatio, MONO_LIGHT, MONO_DARK, CANDIDATE_SHEETS, DEFAULT_THEME, STYLE_PRESETS} from './style.js';

const scene = name => JSON.parse(readFileSync(new URL(`fixtures/${name}.scene.json`, import.meta.url), 'utf8'));

class Element {
  constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; this.textContent = ''; }
  append(...items) { this.children.push(...items); }
  replaceChildren() { this.children = []; }
  setAttribute(k, v) { this.attrs[k] = v; }
}
const document = {createElementNS: (_, tag) => new Element(tag)};
const draw = (s, options = {}) => { const svg = new Element('svg'); renderSvg(svg, s, {document, idPrefix: 'a', ...options}); return svg; };
const all = (e, out = []) => { out.push(e); for (const c of e.children) all(c, out); return out; };
const esc = s => String(s).replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
const markup = n => {
  const attrs = Object.entries(n.attrs).map(([k, v]) => ` ${k}="${esc(v)}"`).join('');
  const inner = (n.textContent ? esc(n.textContent) : '') + n.children.map(markup).join('');
  return inner ? `<${n.tag}${attrs}>${inner}</${n.tag}>` : `<${n.tag}${attrs}/>`;
};
const nodeGroups = svg => all(svg).filter(e => e.tag === 'g' && e.attrs['data-node-id']);
const frames = svg => all(svg).filter(e => e.attrs['data-container-id'] && (e.tag === 'rect' || e.tag === 'circle'));
const texts = svg => all(svg).filter(e => e.tag === 'text').map(e => e.textContent);
const routes = svg => all(svg).filter(e => e.tag === 'polyline' && e.attrs['data-route-id'] && e.attrs.fill === 'none' && e.attrs['stroke-width'] !== 10);

test('without the new options the drawing is the same, byte for byte', () => {
  for (const name of ['state-tcp', 'bpmn-pools']) {
    const plain = markup(draw(scene(name)));
    assert.equal(markup(draw(scene(name), {highlight: undefined, labels: undefined, style: undefined})), plain, name);
    assert.equal(markup(draw(scene(name), {style: {}})), plain, name);
    // A sheet with only a theme set to the default and no new field changes nothing either.
    assert.equal(markup(draw(scene(name), {style: {theme: {...DEFAULT_THEME}}})), plain, name);
  }
});

test('line drawing: no fills, hairlines that do not scale, arrowheads stay filled', () => {
  const s = scene('bpmn-pools'), svg = draw(s, {style: {lineDrawing: true}});
  const shapes = [...frames(svg), ...nodeGroups(svg).map(g => g.children.find(c => ['rect', 'circle', 'polygon'].includes(c.tag) && c.attrs.class !== 'lw-hit'))];
  assert.ok(frames(svg).length >= 5 && nodeGroups(svg).length > 10);
  for (const shape of shapes) {
    assert.equal(shape.attrs.fill, 'none');
    assert.equal(shape.attrs['stroke-width'], 1);
    assert.equal(shape.attrs['vector-effect'], 'non-scaling-stroke');
  }
  for (const line of routes(svg)) { assert.equal(line.attrs['stroke-width'], 1); assert.equal(line.attrs['vector-effect'], 'non-scaling-stroke'); }
  const marker = all(svg).find(e => e.tag === 'marker');
  assert.notEqual(marker.children[0].attrs.fill, 'none', 'a hollow arrowhead is unreadable');
  // The page sets no fill anywhere on a node's outline in the file either.
  assert.ok(!/<(rect|circle|polygon)[^>]*data-container-id[^>]*fill="(?!none)/.test(sceneToSvg(s, {style: {lineDrawing: true}})));
  // The plain drawing is unchanged: it still has fills.
  assert.notEqual(frames(draw(s))[0].attrs.fill, 'none');
});

test('a selected node in line drawing keeps no fill', () => {
  const s = scene('state-tcp'), svg = draw(s, {style: {lineDrawing: true}, selected: s.nodes[0].id});
  const shape = nodeGroups(svg).find(g => g.attrs['data-node-id'] === s.nodes[0].id).children.find(c => c.tag === 'rect' && c.attrs.class !== 'lw-hit');
  assert.equal(shape.attrs.fill, 'none');
});

test('highlight: the listed ids at full strength, the others dim; routes follow their ends', () => {
  const s = scene('state-tcp'), lit = new Set(['CLOSED', 'LISTEN']);
  const svg = draw(s, {highlight: lit, style: {dimOpacity: 0.2}});
  for (const g of nodeGroups(svg)) assert.equal(g.attrs.opacity, lit.has(g.attrs['data-node-id']) ? undefined : 0.2, g.attrs['data-node-id']);
  for (const r of routes(svg)) {
    const route = s.routes.find(x => x.id === r.attrs['data-route-id']);
    assert.equal(r.attrs.opacity, lit.has(route.source) && lit.has(route.target) ? undefined : 0.2, route.id);
  }
  assert.ok(routes(svg).some(r => r.attrs.opacity === undefined) && routes(svg).some(r => r.attrs.opacity === 0.2));
  // Default dimming without a sheet value, and a list of ids works as well as a set.
  assert.equal(nodeGroups(draw(s, {highlight: ['CLOSED']})).filter(g => g.attrs.opacity !== undefined).length, s.nodes.length - 1);
  assert.equal(createStyle({dimOpacity: 0.3}).dimOpacity, 0.3);
});

test('containers are dim unless listed; an empty highlight dims everything', () => {
  const s = scene('bpmn-pools'), svg = draw(s, {highlight: ['pool:shop']});
  for (const f of frames(svg)) assert.equal(f.attrs.opacity, f.attrs['data-container-id'] === 'pool:shop' ? undefined : 0.25);
  assert.ok(nodeGroups(draw(s, {highlight: []})).every(g => g.attrs.opacity === 0.25));
});

test('faded nodes of a focus scene dim only when the sheet says how much', () => {
  const s = scene('state-tcp');
  s.nodes[1].faded = true;
  assert.equal(markup(draw(s)), markup(draw({...s, nodes: s.nodes.map(({faded, ...n}) => n)})), 'unchanged without dimOpacity');
  const svg = draw(s, {style: {dimOpacity: 0.3}});
  assert.deepEqual(nodeGroups(svg).filter(g => g.attrs.opacity !== undefined).map(g => [g.attrs['data-node-id'], g.attrs.opacity]), [[s.nodes[1].id, 0.3]]);
});

test('highlight draws in the sheet\'s highlight colour, a gradient where the sheet has one', () => {
  const s = scene('state-tcp'), id = s.nodes[0].id;
  const flat = draw(s, {highlight: [id], style: MONO_DARK});
  const shape = svg => nodeGroups(svg).find(g => g.attrs['data-node-id'] === id).children.find(c => c.tag === 'rect' && c.attrs.class !== 'lw-hit');
  assert.equal(shape(flat).attrs.stroke, MONO_DARK.page.highlight);
  const grad = draw(s, {highlight: [id], style: CANDIDATE_SHEETS.tide});
  assert.match(shape(grad).attrs.stroke, /^url\(#a-gradient\)$/);
  const def = all(grad).find(e => e.tag === 'linearGradient');
  assert.equal(def.attrs.id, 'a-gradient');
  assert.deepEqual(def.children.map(c => c.attrs['stop-color']), [CANDIDATE_SHEETS.tide.page.gradient.from, CANDIDATE_SHEETS.tide.page.gradient.to]);
  assert.ok(!all(flat).some(e => e.tag === 'linearGradient'));
  // Without a highlight option the sheet's gradient is not drawn at all.
  assert.ok(!all(draw(s, {style: CANDIDATE_SHEETS.tide})).some(e => e.tag === 'linearGradient'));
});

test('labels below the drawn size are left out; container titles stay longer', () => {
  const s = scene('bpmn-pools');
  const full = texts(draw(s, {scale: 0.5}));
  const none = texts(draw(s, {scale: 0.5, labels: {minSize: 8}}));
  // Leaf text is 13 units: 6.5 px at scale .5, below 8; a container title is 14 units: 7 px, at or above 0.6 * 8 = 4.8.
  const leaf = s.nodes.find(n => !n.container && !n.rows?.length), pool = s.nodes.find(n => n.id === 'pool:shop');
  assert.ok(full.includes(leaf.label) && !none.includes(leaf.label));
  assert.ok(full.some(t => t.endsWith(pool.label)) && none.some(t => t.endsWith(pool.label)));
  assert.equal(texts(draw(s, {scale: 0.5, labels: {minSize: 20}})).some(t => t.endsWith(pool.label)), false);
  // At a scale where they are large enough everything is drawn, as without the option.
  assert.equal(markup(draw(s, {scale: 2, labels: {minSize: 8}})), markup(draw(s, {scale: 2})));
  // The names stay in the accessible name and the hint.
  assert.equal(nodeGroups(draw(s, {scale: 0.5, labels: {minSize: 8}})).find(g => g.attrs['data-node-id'] === leaf.id).attrs['aria-label'], leaf.label);
});

test('opacity of frames from sceneTransition is drawn, nodes and routes', () => {
  const to = scene('state-tcp'), from = {...to, nodes: to.nodes.slice(1), routes: to.routes.filter(r => r.source !== to.nodes[0].id && r.target !== to.nodes[0].id)};
  const frame = sceneTransition(from, to, {align: 'none'}).at(0.5);
  const entering = frame.nodes.find(n => n.id === to.nodes[0].id);
  assert.ok(entering.opacity > 0 && entering.opacity < 1);
  const svg = draw(frame);
  assert.equal(nodeGroups(svg).find(g => g.attrs['data-node-id'] === entering.id).attrs.opacity, entering.opacity);
  assert.ok(nodeGroups(svg).filter(g => g.attrs.opacity === undefined).length >= 1, 'matched nodes stay opaque');
  const withRoute = {...to, routes: to.routes.map((r, i) => (i === 0 ? {...r, opacity: 0.4} : r))};
  const r = routes(draw(withRoute));
  assert.equal(r[0].attrs.opacity, 0.4);
  assert.equal(r[1].attrs.opacity, undefined);
  // A container's frame and its title.
  const pools = scene('bpmn-pools');
  pools.nodes.find(n => n.id === 'pool:shop').opacity = 0.5;
  assert.equal(frames(draw(pools)).find(f => f.attrs['data-container-id'] === 'pool:shop').attrs.opacity, 0.5);
  // Opacity combines with dimming.
  const both = draw({...to, nodes: to.nodes.map((n, i) => (i === 0 ? {...n, opacity: 0.5} : n))}, {highlight: [], style: {dimOpacity: 0.4}});
  assert.equal(nodeGroups(both)[0].attrs.opacity, 0.2);
});

// WCAG relative luminance contrast, computed here independently of the module.
const lum = hex => {
  const [r, g, b] = [1, 3, 5].map(i => parseInt(hex.slice(i, i + 2), 16) / 255).map(c => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const ratio = (a, b) => { const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x); return (hi + 0.05) / (lo + 0.05); };

test('the contrast of every sheet\'s ink against its surfaces is at least 4.5:1 for text', () => {
  const sheets = {MONO_LIGHT, MONO_DARK, ...Object.fromEntries(Object.entries(CANDIDATE_SHEETS).map(([k, v]) => [`candidate ${k}`, v]))};
  assert.ok(Object.keys(sheets).length >= 4);
  for (const [name, sheet] of Object.entries(sheets)) {
    const t = createStyle(sheet).theme, p = sheet.page;
    for (const [fg, bg] of [[p.ink, p.surface], [t.text, t.leafFill], [t.text, t.selectedFill], [t.title, t.frameFill], [t.row, t.leafFill], [t.labelText, t.labelFill], [t.busText, t.frameFill], [t.controlIcon, t.frameFill]]) {
      assert.ok(ratio(fg, bg) >= 4.5, `${name}: ${fg} on ${bg} is ${ratio(fg, bg).toFixed(2)}`);
    }
    // Strokes and the highlight are not text: 3:1 against the surface.
    for (const fg of [p.highlight, p.accent, t.route, t.leafStroke]) assert.ok(ratio(fg, p.surface) >= 3, `${name}: ${fg} on the surface is ${ratio(fg, p.surface).toFixed(2)}`);
    if (p.gradient) for (const fg of [p.gradient.from, p.gradient.to]) assert.ok(ratio(fg, p.surface) >= 3, `${name}: gradient ${fg}`);
    // Text stays readable over the whole surface gradient.
    if (p.surfaceGradient) for (const bg of [p.surfaceGradient.from, p.surfaceGradient.to]) assert.ok(ratio(p.ink, bg) >= 4.5 && ratio(t.row, bg) >= 4.5, `${name}: ink on ${bg}`);
    // The module's own measure agrees with the test's.
    assert.ok(Math.abs(contrastRatio(p.ink, p.surface) - ratio(p.ink, p.surface)) < 1e-9);
  }
});

test('the monochrome pair is neutral: no hue in any token', () => {
  for (const sheet of [MONO_LIGHT, MONO_DARK]) {
    for (const v of [...Object.values(createStyle(sheet).theme), ...Object.values(sheet.page)].filter(v => typeof v === 'string')) {
      const [r, g, b] = [1, 3, 5].map(i => parseInt(v.slice(i, i + 2), 16));
      assert.ok(r === g && g === b, `${v} is not a grey`);
    }
  }
  assert.notEqual(MONO_LIGHT.page.surface, MONO_DARK.page.surface);
  assert.ok(lum(MONO_LIGHT.page.surface) > lum(MONO_LIGHT.page.ink) && lum(MONO_DARK.page.surface) < lum(MONO_DARK.page.ink));
});

test('a sheet from page tokens: every theme token is set, the sheets resolve and draw', () => {
  for (const sheet of [MONO_LIGHT, MONO_DARK, ...Object.values(CANDIDATE_SHEETS)]) {
    assert.deepEqual(Object.keys(createStyle(sheet).theme).sort(), Object.keys(DEFAULT_THEME).sort());
    assert.ok(markup(draw(scene('bpmn-pools'), {style: sheet})).includes(sheet.page.ink));
  }
  const custom = themeSheet({surface: '#102030', ink: '#f0f0f0', accent: '#ffcc00', highlight: '#ffee88'});
  assert.equal(custom.theme.leafFill, '#102030');
  assert.equal(custom.page.gradient, undefined);
  assert.throws(() => themeSheet({surface: 'blue', ink: '#fff', accent: '#fff', highlight: '#fff'}), /colour/);
  assert.equal(themeSheet({surface: 'rgb(16, 32, 48)', ink: '#fff', accent: '#fff', highlight: '#fff'}).page.surface, '#102030');
  assert.ok(STYLE_PRESETS.default && Object.isFrozen(CANDIDATE_SHEETS));
});

test('sheetFromCss reads custom properties into a sheet; the mode and the switches are options', () => {
  const props = {'--arqlet-surface': '#202428', '--arqlet-ink': ' #eef0f2 ', '--arqlet-accent': '#7fd1b9', '--arqlet-highlight': '#aaf0dc', '--arqlet-gradient-from': '#7fd1b9', '--arqlet-gradient-to': '#7fa8e0', '--arqlet-route': '#abcdef'};
  const view = {getComputedStyle: () => ({getPropertyValue: name => props[name] ?? ''})};
  const sheet = sheetFromCss({}, {mode: 'dark', lineDrawing: true, dimOpacity: 0.15}, view);
  assert.equal(sheet.page.surface, '#202428');
  assert.equal(sheet.page.ink, '#eef0f2');
  assert.deepEqual(sheet.page.gradient, {from: '#7fd1b9', to: '#7fa8e0'});
  assert.equal(sheet.theme.route, '#abcdef', 'a theme token set directly wins');
  assert.equal(sheet.lineDrawing, true);
  assert.equal(sheet.dimOpacity, 0.15);
  // What the page does not set comes from the mode's monochrome sheet.
  const none = sheetFromCss({}, {mode: 'light'}, {getComputedStyle: () => ({getPropertyValue: () => ''})});
  assert.deepEqual(none, MONO_LIGHT);
  assert.deepEqual(sheetFromCss({}, {}, {getComputedStyle: () => null}), MONO_DARK);
  assert.throws(() => sheetFromCss({}, {mode: 'sepia'}, view), /mode/);
});

test('the export draws the sheet\'s surface as the background, a gradient where there is one', () => {
  const s = scene('state-tcp');
  const flat = sceneToSvg(s, {style: MONO_LIGHT, background: true});
  assert.match(flat, new RegExp(`<rect [^>]*fill="${MONO_LIGHT.page.surface}"`));
  const grad = sceneToSvg(s, {style: CANDIDATE_SHEETS.clay, background: true});
  assert.match(grad, /<linearGradient id="lw-arrow-gradient-background"/);
  assert.match(grad, /<rect [^>]*fill="url\(#lw-arrow-gradient-background\)"/);
  assert.equal(sceneToSvg(s, {background: '#000'}), sceneToSvg(s, {background: '#000'}));
  assert.match(sceneToSvg(s, {background: '#000'}), /fill="#000"/);
});
