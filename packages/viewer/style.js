// Provisional: the appearance of a scene, one model for every renderer (renderSvg, the GPU far layer, the React Flow
// mapping). Pure, no DOM except `themeFromCss`.
//
// Two parts, as graph viewers commonly split them (Cytoscape.js: a stylesheet of selectors; yFiles and React Flow:
// themes and CSS variables):
// - a theme: named colours (tokens) for every part a renderer draws and for the states (selected, invalid, trace,
//   hover). A host may set them from CSS custom properties (`--arqlet-leaf-fill: …`, `themeFromCss`), so a page's CSS
//   (dark and light, a brand) reaches the GPU layer too, which cannot read CSS per element;
// - rules: a selector over an element's data (`node`, `container`, `leaf`, `edge`, with `[kind=…]`, `[shape=…]`,
//   `#id`; `[key]` alone tests that the field is set) and properties. Later rules win over earlier ones, as in CSS. A
//   colour may be a token (`$route`), `auto` (a categorical colour from the element's kind, stable for a kind across
//   views) or `auto(field)` (from another field, for example `auto(bus)`).
// - data a scene derives for the rules (`bind(scene)`): an edge's `bus` (the index of the explicit bus it belongs to,
//   `scene.buses`), a node's `bus` (the bus it is on, when on one) and `interchange` (on more than one bus) and `buses`
//   (how many). So a bus can be drawn as a metro line and a node on several buses as an interchange.
//
// Rules decide by what an element is; states (selection, trace, hover) take the theme's colours in every renderer.
// The defaults are the colours renderSvg drew before, so a scene without a style draws exactly as before.

/** The default theme: the colours of the dark viewer. */
export const DEFAULT_THEME = Object.freeze({
  frameFill: '#142133', frameStroke: '#344961', title: '#9eb8d1',
  leafFill: '#24364b', leafStroke: '#4c6682', text: '#edf5ff', row: '#c4d6e8',
  selectedFill: '#245e50', selectedStroke: '#90e4c3', invalid: '#f08f80',
  route: '#73bba7', activeRoute: '#c8f5e4', arrow: '#73bba7',
  bus: '#6f93b8', busText: '#9fc3e6', hubFill: '#142133', hubStroke: '#3b5068',
  portSource: '#7ee1bc', portTarget: '#9dbaff', crossing: '#edc477', labelFill: '#142133', labelText: '#edf5ff',
  junctionFill: '#73bba7', junctionStroke: '#142133',
  pin: '#edc477', control: '#8aa2bb', controlIcon: '#c4d6e8', hover: '#7fb4ff', trace: '#ffc861',
});

/** Categorical colours for `auto`, readable on the dark theme (hue steps of a golden angle, fixed lightness). */
export const PALETTE = Object.freeze(['#73bba7', '#e6a560', '#8fb4f0', '#d98cb3', '#b5c96a', '#c99af0', '#6fc7d9', '#e88a7d', '#d4c06a', '#9aa7b8']);

// FNV-1a over the text, so that a kind keeps its colour whatever else the view holds.
function hash(text) {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) { h ^= text.charCodeAt(i); h = Math.imul(h, 0x01000193) >>> 0; }
  return h >>> 0;
}
/** The categorical colour of a kind (a number picks by index, so buses 0, 1, 2 … take distinct colours). */
export const autoColour = (kind, palette = PALETTE) => palette[(typeof kind === 'number' && Number.isInteger(kind) && kind >= 0 ? kind : hash(String(kind ?? ''))) % palette.length];

// A selector: `node`, `container`, `leaf`, `edge` (or `*`), then any of `[key=value]`, `[key]` and `#id`.
function parseSelector(text) {
  const m = /^\s*(node|container|leaf|edge|\*)?((?:\[[^\]=]+(?:=[^\]]*)?\])*)(#[^\s[]+)?\s*$/.exec(text);
  if (!m) throw Error(`Unsupported selector: ${text}`);
  const tests = [...(m[2] ?? '').matchAll(/\[([^\]=]+)(?:=([^\]]*))?\]/g)].map(([, k, v]) => [k.trim(), v === undefined ? undefined : v.trim().replace(/^["']|["']$/g, '')]);
  return {type: m[1] ?? '*', tests, id: m[3]?.slice(1) ?? null};
}
function matches(selector, type, item) {
  if (selector.type !== '*') {
    if (type === 'edge' ? selector.type !== 'edge' : selector.type === 'edge') return false;
    if (selector.type === 'container' && !item.container) return false;
    if (selector.type === 'leaf' && item.container) return false;
  }
  if (selector.id !== null && item.id !== selector.id) return false;
  return selector.tests.every(([k, v]) => (v === undefined ? item[k] !== undefined && item[k] !== null && item[k] !== false : String(item[k] ?? '') === v));
}

// `strokeStyle`, `roughness` and `hatch` (provisional, #1000): the hand-drawn look, see sketch.js.
const NODE_PROPERTIES = ['fill', 'stroke', 'strokeWidth', 'text', 'dash', 'radius', 'glyph', 'glyphSize', 'ring', 'strokeStyle', 'roughness', 'hatch'];
const EDGE_PROPERTIES = ['stroke', 'arrow', 'arrowHead', 'arrowStart', 'width', 'widthBy', 'count', 'opacity', 'dash', 'strokeStyle', 'roughness'];

// Provisional (#1152): the named dash patterns (world units: on, off).
const DASH_NAMES = {solid: '', dashed: '6 4', dotted: '1.5 3.5'};

// Provisional (#1003): `widthBy: 'weight'` draws a route as wide as its weight (a call count) says, on a logarithmic scale
// from 1.6 (one) to 9 (about 2000), so counts of 40 and 70 differ, which the default width (capped at 4 from a weight of 7)
// does not show. An explicit `width` wins.
function widthByWeight(route) {
  const total = (route.weight ?? 1) + (route.backWeight ?? 0);
  return Math.min(9, 1.6 + 0.65 * Math.log2(Math.max(1, total)));
}

/**
 * A resolved style from a sheet `{theme?, rules?}` (theme: tokens over the defaults; rules: `[{selector, style}]`), or
 * from an already resolved style (returned as it is). `node(n)` and `edge(r)` give the properties the rules set for an
 * element, with tokens and `auto` resolved; renderers fall back to the theme for what is not set.
 */
export function createStyle(sheet = {}) {
  if (sheet && sheet.resolved === true) return sheet;
  const theme = {...DEFAULT_THEME, ...(sheet?.theme ?? {})};
  const palette = sheet?.palette ?? PALETTE;
  const rules = (sheet?.rules ?? []).map(r => ({selector: parseSelector(r.selector), style: r.style ?? {}}));
  const colour = (value, item) => {
    if (typeof value !== 'string') return value;
    if (value === 'auto') return autoColour(item.kind, palette);
    const by = /^auto\((\w+)\)$/.exec(value);
    if (by) return autoColour(item[by[1]], palette);
    if (value.startsWith('$')) return theme[value.slice(1)] ?? value;
    return value;
  };
  const resolve = (type, item, allowed) => {
    const out = {};
    for (const r of rules) if (matches(r.selector, type, item)) for (const k of allowed) if (r.style[k] !== undefined) out[k] = colour(r.style[k], item);
    // Provisional (#1152): a dash by name; any other string is a stroke-dasharray as before. `solid` clears an earlier rule's dash.
    if (typeof out.dash === 'string' && out.dash in DASH_NAMES) out.dash = DASH_NAMES[out.dash];
    if (out.widthBy !== undefined) {
      if (out.widthBy === 'weight' && out.width === undefined) out.width = widthByWeight(item);
      delete out.widthBy;
    }
    return out;
  };
  const plain = !rules.length;
  const empty = Object.freeze({});
  const node = n => (plain ? empty : resolve('node', n, NODE_PROPERTIES)), edge = r => (plain ? empty : resolve('edge', r, EDGE_PROPERTIES));
  const bound = new WeakMap();
  return {
    resolved: true,
    theme,
    palette,
    /** Whether the sheet brings its own palette (the cluster overview then colours its clusters from it). */
    hasOwnPalette: Array.isArray(sheet?.palette),
    /** The CSS font-family hint of the sheet (provisional, #1000), or undefined: the host's font. */
    font: typeof sheet?.font === 'string' && sheet.font ? sheet.font : undefined,
    /** Provisional (#1065): no fills, hairlines that keep one pixel at any scale (renderSvg). */
    lineDrawing: sheet?.lineDrawing === true,
    /** Provisional (#1065): the opacity of dimmed nodes and routes (`highlight`, `faded`); undefined: not set by the sheet. */
    dimOpacity: typeof sheet?.dimOpacity === 'number' ? sheet.dimOpacity : undefined,
    /** Provisional (#1065): the page tokens of a theme sheet (surface, ink, accent, highlight, gradients), or undefined. */
    page: sheet?.page,
    /** Whether the sheet only has the default theme and no rules (renderers may take their fast paths). */
    isDefault: plain && !sheet?.font && Object.keys(theme).every(k => theme[k] === DEFAULT_THEME[k]),
    node,
    edge,
    /** `node` and `edge` for the elements of `scene`, with the data the scene derives (bus, interchange). */
    bind(scene) {
      if (plain) return {node, edge};
      if (bound.has(scene)) return bound.get(scene);
      const {routeBus, nodeBuses} = busData(scene);
      const out = {
        node: n => {
          const b = nodeBuses.get(n.id);
          if (!b) return node(n);
          // `branch`: a line branches at the node (one bus's routes lead from it to three or more other nodes; parallel
          // routes and loops count once), as at a gateway.
          const branch = [...b.values()].some(others => others.size >= 3);
          return node({...n, bus: b.size === 1 ? [...b.keys()][0] : undefined, buses: b.size, interchange: b.size > 1, ...(branch ? {branch} : {})});
        },
        edge: r => (routeBus.has(r.id) ? edge({...r, bus: routeBus.get(r.id)}) : edge(r)),
      };
      bound.set(scene, out);
      return out;
    },
  };
}

// The explicit buses of a scene: the bus of each route, and the buses each node is an end of (with the other nodes each
// bus's routes lead to from it).
function busData(scene) {
  const routeBus = new Map(), nodeBuses = new Map();
  (scene.buses ?? []).forEach((edges, b) => { for (const id of edges) if (!routeBus.has(id)) routeBus.set(id, b); });
  for (const r of scene.routes ?? []) {
    const b = routeBus.get(r.id);
    if (b === undefined) continue;
    for (const [end, far] of [[r.source, r.target], [r.target, r.source]]) {
      if (!nodeBuses.has(end)) nodeBuses.set(end, new Map());
      const m = nodeBuses.get(end);
      if (!m.has(b)) m.set(b, new Set());
      if (far !== end) m.get(b).add(far);
    }
  }
  return {routeBus, nodeBuses};
}

// The corners of a triangle by the side of its box the apex lies on, in unit space (as the engine's `Node::unit_outline`).
const TRIANGLES = {
  right: [[0, 0], [1, 0.5], [0, 1]],
  left: [[1, 0], [0, 0.5], [1, 1]],
  up: [[0, 1], [0.5, 0], [1, 1]],
  down: [[0, 0], [1, 0], [0.5, 1]],
};

/**
 * Provisional (#771): the outline of a node that is neither a box nor a disc, as absolute points: a `triangle` (its `apex`,
 * `right` when left out) or a `polygon` (its `points` in unit space over the box). `null` for any other node, and for a
 * polygon without at least three points.
 */
export function outlineOf(node, bounds = node.bounds) {
  const unit = node.shape === 'triangle' ? TRIANGLES[node.apex ?? 'right'] : node.shape === 'polygon' ? node.points : null;
  if (!unit || unit.length < 3 || !bounds) return null;
  return unit.map(([u, v]) => ({x: bounds.x + u * bounds.width, y: bounds.y + v * bounds.height}));
}

/**
 * Provisional: a node drawn as a glyph (`glyph: 'dot'`): a dot of radius `glyphSize` (default 7) in the middle of its box
 * instead of the box, its name outside, right of and below the dot (where lines running across or along do not cross
 * it). `null` for a node drawn as its box.
 */
export function glyphOf(look, bounds) {
  if (look?.glyph !== 'dot' && look?.glyph !== 'tick' && look?.glyph !== 'pill') return null;
  const cx = bounds.x + bounds.width / 2, cy = bounds.y + bounds.height / 2;
  if (look.glyph === 'tick') return placeGlyph({kind: 'tick', cx, cy, r: 0, length: look.glyphSize ?? 9, width: look.strokeWidth ?? 4}, 0, -1);
  if (look.glyph === 'pill') {
    const thickness = look.glyphSize ?? 11;
    return placeGlyph({kind: 'pill', cx, cy, r: thickness / 2, thickness, length: thickness * 2.4, width: look.strokeWidth ?? 3}, 0, -1);
  }
  const r = look.glyphSize ?? 7;
  return {kind: 'dot', cx, cy, r, labelX: cx + r + 3, labelY: cy + r + 11};
}

// A tick standing out from its middle along the unit normal (nx, ny), or a pill lying along it across its middle (x2,
// y2: the tip, or the pill's end). Its name goes in the unit direction (lx, ly), by default the normal, just beyond the
// glyph's outline: beside it (left- or right-aligned) when that points sideways, centred above or below when it points
// up or down, at a corner when it points diagonally.
function placeGlyph(g, nx, ny, lx = nx, ly = ny) {
  const pill = g.kind === 'pill', reach = pill ? g.length / 2 : g.length;
  const x2 = g.cx + nx * reach, y2 = g.cy + ny * reach, gap = 4;
  // How far the outline reaches in the name's direction: a pill's half length along its axis, half its thickness across.
  const along = lx * nx + ly * ny, out = (pill ? Math.abs(along) * g.length / 2 + Math.abs(lx * ny - ly * nx) * g.thickness / 2 : Math.max(0, along) * g.length) + gap;
  const sideways = Math.abs(lx) > 0.38, vertical = Math.abs(ly) > 0.38;
  return {...g, nx, ny, x2, y2, labelX: g.cx + lx * out, labelY: g.cy + ly * out,
    align: sideways ? (lx > 0 ? 'left' : 'right') : 'center', baseline: vertical ? (ly < 0 ? 'bottom' : 'top') : 'middle'};
}

// The eight compass directions in the order a name prefers them (right of and above first, as the glyphs point).
const R2 = Math.SQRT1_2;
const NAME_DIRECTIONS = [[R2, -R2], [1, 0], [0, -1], [R2, R2], [0, 1], [-R2, -R2], [-1, 0], [-R2, R2]];
const OCTANTS = [[1, 0], [R2, R2], [0, 1], [-R2, R2], [-1, 0], [-R2, -R2], [0, -1], [R2, -R2]];

/**
 * Provisional: turns every tick (`glyph: 'tick'`, a station on one line drawn as a short stub, as metro maps draw
 * stations without changes) and every pill (`glyph: 'pill'`, an interchange or a branching station lying across its
 * lines) across the lines at the station. Their direction comes from the station's routes as drawn (`routeToGlyphs`),
 * those of an explicit bus first: with two, the direction from one neighbour to the other; with one, that route; with
 * more, their main axis (a line running through counts once, whichever way). The glyph points to the side of the line
 * where fewer lines leave (on a tie, to the right, or up when the line runs across); a pill's name goes between its
 * lines when both sides have one. A station without routes keeps its glyph pointing up. Replaces them in `glyphs` (a map
 * of node id to glyph) and returns it.
 */
export function orientGlyphs(glyphs, scene) {
  const turned = g => g?.kind === 'tick' || g?.kind === 'pill';
  if (![...glyphs.values()].some(turned)) return glyphs;
  const {routeBus} = busData(scene);
  const away = new Map();
  for (const r of scene.routes ?? []) {
    const gs = glyphs.get(r.source), gt = glyphs.get(r.target);
    if (!turned(gs) && !turned(gt)) continue;
    const p = routeToGlyphs(r.points, gs, gt);
    if (!p?.length) continue;
    const onBus = routeBus.has(r.id);
    for (const [id, g, ordered] of [[r.source, gs, p], [r.target, gt, [...p].reverse()]]) {
      if (!turned(g)) continue;
      // The first point of the route that is not the station's middle: where the line leaves it.
      const next = ordered.find(q => Math.hypot(q.x - g.cx, q.y - g.cy) > 1e-6);
      if (!next) continue;
      const l = Math.hypot(next.x - g.cx, next.y - g.cy);
      if (!away.has(id)) away.set(id, {bus: [], other: []});
      away.get(id)[onBus ? 'bus' : 'other'].push([(next.x - g.cx) / l, (next.y - g.cy) / l]);
    }
  }
  for (const [id, {bus, other}] of away) {
    const v = bus.length ? bus : other, g = glyphs.get(id);
    // Along the line: from the second neighbour to the first, or the one route's direction; with more, the main axis of
    // their directions (summed with doubled angles, so opposite directions agree: (x² - y², 2xy) for a unit vector),
    // or the first one's when they balance out (a crossing), turned to the nearest multiple of 45°, as a metro map's
    // lines run.
    let [dx, dy] = v.length === 2 ? [v[0][0] - v[1][0], v[0][1] - v[1][1]] : v[0];
    if (v.length > 2) {
      const c = v.reduce((sum, [x, y]) => sum + x * x - y * y, 0), s2 = v.reduce((sum, [x, y]) => sum + 2 * x * y, 0), m = Math.hypot(c, s2);
      if (m > 1e-6) [dx, dy] = [Math.sqrt(Math.max(0, (1 + c / m) / 2)), (s2 < 0 ? -1 : 1) * Math.sqrt(Math.max(0, (1 - c / m) / 2))];
      [dx, dy] = OCTANTS[((Math.round(Math.atan2(dy, dx) / (Math.PI / 4)) % 8) + 8) % 8];
    }
    let l = Math.hypot(dx, dy);
    // Two neighbours on the same side (a line that turns back): across their middle instead.
    if (l < 1e-6) { [dx, dy] = [-v[0][1], v[0][0]]; l = 1; }
    let nx = -dy / l, ny = dx / l;
    if (Math.abs(nx) > 0.38 ? nx < 0 : ny > 0) { nx = -nx; ny = -ny; }
    // Where no line runs: how far a direction stays from every line leaving the station (0 along one, 2 opposite it).
    const all = [...bus, ...other], clear = (x, y) => Math.min(...all.map(([a, b]) => 1 - (a * x + b * y)));
    // The glyph points to the freer side (on a tie, as above); a pill's name, when even that side has a line within
    // 30°, goes to the freest of the eight compass directions instead (a crossing: between its lines).
    if (clear(-nx, -ny) > clear(nx, ny) + 1e-9) { nx = -nx; ny = -ny; }
    let [lx, ly] = [nx, ny];
    if (g.kind === 'pill' && clear(lx, ly) < 1 - Math.cos(Math.PI / 6)) {
      let best = -1;
      for (const [x, y] of NAME_DIRECTIONS) { const c = clear(x, y); if (c > best + 1e-9) { best = c; [lx, ly] = [x, y]; } }
    }
    glyphs.set(id, placeGlyph(g, nx + 0, ny + 0, lx + 0, ly + 0));
  }
  return glyphs;
}

/**
 * The points a route is drawn with when an end is a glyph: a straight route (two points) runs from the middle of one
 * dot to the middle of the other, so lines placed on a lattice stay octilinear; a longer route gets a connector from its
 * end to the dot's middle. Unchanged when neither end is a glyph.
 */
export function routeToGlyphs(points, sourceGlyph, targetGlyph) {
  if (!points?.length || (!sourceGlyph && !targetGlyph)) return points;
  const centre = g => ({x: g.cx, y: g.cy});
  if (points.length === 2) return [sourceGlyph ? centre(sourceGlyph) : points[0], targetGlyph ? centre(targetGlyph) : points[1]];
  return [...(sourceGlyph ? [centre(sourceGlyph)] : []), ...points, ...(targetGlyph ? [centre(targetGlyph)] : [])];
}

const kebab = name => name.replace(/[A-Z]/g, c => '-' + c.toLowerCase());
/**
 * The theme tokens a page sets as CSS custom properties on `element` (or inherits): `--arqlet-<token in kebab case>`,
 * for example `--arqlet-leaf-fill` or `--arqlet-route`. Returns only the tokens that are set, for `{theme}` of a sheet.
 */
export function themeFromCss(element, view = globalThis) {
  const computed = view.getComputedStyle?.(element);
  if (!computed) return {};
  const out = {};
  for (const token of Object.keys(DEFAULT_THEME)) {
    const value = computed.getPropertyValue(`--arqlet-${kebab(token)}`).trim();
    if (value) out[token] = value;
  }
  return out;
}

// Provisional (#1065, ADR 0047 section 9.8): theme sheets from a few page tokens.
const parseHex = text => {
  const t = String(text).trim().toLowerCase();
  let m = /^#([0-9a-f]{3})$/.exec(t);
  if (m) return [...m[1]].map(c => parseInt(c + c, 16));
  m = /^#([0-9a-f]{6})(?:[0-9a-f]{2})?$/.exec(t);
  if (m) return [0, 2, 4].map(i => parseInt(m[1].slice(i, i + 2), 16));
  m = /^rgba?\(\s*(\d{1,3})[\s,]+(\d{1,3})[\s,]+(\d{1,3})\s*(?:[,/]\s*[\d.]+%?\s*)?\)$/.exec(t);
  if (m) return [m[1], m[2], m[3]].map(v => Math.min(255, Number(v)));
  throw Error(`Unsupported colour: ${text} (use #rgb, #rrggbb or rgb())`);
};
const toHex = rgb => '#' + rgb.map(v => Math.round(v).toString(16).padStart(2, '0')).join('');
const normal = text => toHex(parseHex(text));
// `a` moved towards `b` by `k` (0 to 1), per channel.
const mix = (a, b, k) => { const x = parseHex(a), y = parseHex(b); return toHex(x.map((v, i) => v + (y[i] - v) * k)); };
const luminance = text => parseHex(text).map(v => v / 255).map(c => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4)).reduce((s, c, i) => s + c * [0.2126, 0.7152, 0.0722][i], 0);
/** The WCAG contrast ratio of two colours (1 to 21); text needs at least 4.5. */
export const contrastRatio = (a, b) => { const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x); return (hi + 0.05) / (lo + 0.05); };

const PAGE_COLOURS = ['surface', 'ink', 'accent', 'highlight', 'hair', 'invalid'];
const pair = (g, name) => {
  if (g === undefined || g === null) return undefined;
  if (typeof g !== 'object' || g.from === undefined || g.to === undefined) throw Error(`${name} is {from, to}`);
  return {from: normal(g.from), to: normal(g.to)};
};
/**
 * Provisional (#1065): a style sheet from the tokens a page has: `surface`, `ink`, `accent` (a shade in a monochrome sheet),
 * `highlight` (stroke of highlighted nodes and routes), optionally `hair` (frame strokes), `invalid` (default the accent), `gradient`
 * `{from, to}` (the highlight's, across the scene) and `surfaceGradient` `{from, to}` (the background of a file, top to bottom).
 * Colours are `#rgb`, `#rrggbb` or `rgb()`; every token of the theme is set (surfaces for fills, ink for text, shades between for
 * the strokes). Multicolour (#1071): `groups` (a list of colours: each container takes the next one and its leaves follow it, in
 * order of appearance; frames and highlighted nodes are drawn in it, the ports in the ink), `edge` (the colour of highlighted routes and
 * of arrowheads), `strokes` `{frame, node, route}` (widths of frames, highlighted nodes and highlighted routes), `glow` (a soft glow on
 * highlighted nodes and routes) and `labelWeight` (a font weight for labels). The result is a sheet with the tokens kept as `page`; the contrast of text is the page's to keep (the tests check the
 * built-in sheets).
 */
export function themeSheet(page) {
  const surface = normal(page.surface), ink = normal(page.ink), accent = normal(page.accent), highlight = normal(page.highlight);
  const shade = k => mix(surface, ink, k), soft = mix(ink, surface, 0.2);
  const hair = page.hair === undefined ? shade(0.4) : normal(page.hair), invalid = page.invalid === undefined ? accent : normal(page.invalid);
  const gradient = pair(page.gradient, 'gradient'), surfaceGradient = pair(page.surfaceGradient, 'surfaceGradient');
  if (page.groups !== undefined && !(Array.isArray(page.groups) && page.groups.length)) throw Error('groups is a list of colours, at least one');
  const groups = page.groups?.map(normal), edge = page.edge === undefined ? undefined : normal(page.edge);
  const strokes = page.strokes ? Object.fromEntries(['frame', 'node', 'route'].filter(k => page.strokes[k] !== undefined).map(k => [k, page.strokes[k]])) : undefined;
  const route = shade(0.65);
  return {
    page: {surface, ink, accent, highlight, hair, invalid, ...(gradient ? {gradient} : {}), ...(surfaceGradient ? {surfaceGradient} : {}),
      ...(groups ? {groups} : {}), ...(edge ? {edge} : {}), ...(strokes ? {strokes} : {}), ...(page.glow ? {glow: true} : {}), ...(page.labelWeight ? {labelWeight: page.labelWeight} : {})},
    theme: {
      frameFill: shade(0.05), frameStroke: hair, title: ink, leafFill: surface, leafStroke: shade(0.65), text: ink, row: soft,
      selectedFill: shade(0.14), selectedStroke: accent, invalid,
      route, activeRoute: highlight, arrow: edge ?? route,
      bus: shade(0.5), busText: soft, hubFill: surface, hubStroke: hair,
      portSource: groups ? ink : shade(0.8), portTarget: groups ? ink : shade(0.6), crossing: accent, labelFill: surface, labelText: ink,
      junctionFill: route, junctionStroke: surface,
      pin: accent, control: shade(0.6), controlIcon: ink, hover: highlight, trace: accent,
    },
  };
}
const freeze = sheet => Object.freeze({...sheet, page: Object.freeze(sheet.page), theme: Object.freeze(sheet.theme)});
/** Provisional (#1065): the monochrome pair: greys only, the accent a shade, the highlight the ink. */
export const MONO_LIGHT = freeze(themeSheet({surface: '#fafafa', ink: '#111111', accent: '#444444', highlight: '#000000'}));
export const MONO_DARK = freeze(themeSheet({surface: '#0a0a0a', ink: '#f2f2f2', accent: '#bbbbbb', highlight: '#ffffff'}));

const BOLD = {frame: 4, node: 4, route: 3.5};
const bold = sheet => freeze(themeSheet({...sheet.page, strokes: BOLD}));
const volt = freeze(themeSheet({surface: '#0b0f1f', ink: '#eef0ff', accent: '#8a6bff', highlight: '#c4ff3a',
  gradient: {from: '#7d5cff', to: '#c4ff3a'}, surfaceGradient: {from: '#0b0f1f', to: '#16123a'},
  groups: ['#3ad6ff', '#5cf2a8', '#ff5fa2', '#ffb21f', '#a58cff'], edge: '#c4ff3a', strokes: {frame: 2, node: 2.6, route: 2.6}, glow: true, labelWeight: 600}));
const signal = freeze(themeSheet({surface: '#fbf8f2', ink: '#14121a', accent: '#2f4cff', highlight: '#2f4cff',
  gradient: {from: '#2f4cff', to: '#ff4a1c'}, surfaceGradient: {from: '#fbf8f2', to: '#f0e9ff'},
  groups: ['#ff4a1c', '#b8860b', '#2f4cff', '#00a18a', '#d6237a'], edge: '#2b2838', strokes: {frame: 2, node: 2.6, route: 2.6}, labelWeight: 600}));
/**
 * Provisional (#1071): the multicolour sheets (the owner's choice from a preview), each with a `Bold` variant (frames 4, nodes 4, routes
 * 3.5). Added to `CANDIDATE_SHEETS` below: `volt` (dark, violet to lime, with glow) and `signal` (light, cobalt to vermilion).
 */
const MULTICOLOUR = {volt, voltBold: bold(volt), signal, signalBold: bold(signal)};

/**
 * Provisional (#1065): two candidate colour sheets of our own, for the owner to choose from on the built page (ADR 0047 section 9.8:
 * the palette is chosen there). Neither imitates a known brand's gradient. `tide`: a dark sea-green on deep teal slate; `clay`: a light
 * warm paper with a clay red running to ochre.
 */
export const CANDIDATE_SHEETS = Object.freeze({
  ...MULTICOLOUR,
  tide: freeze(themeSheet({surface: '#0d1b20', ink: '#e9f4f2', accent: '#5fd0b8', highlight: '#8ee6d0', invalid: '#ff9a8a',
    gradient: {from: '#5fd0b8', to: '#6aa9e6'}, surfaceGradient: {from: '#0d1b20', to: '#12283a'}})),
  clay: freeze(themeSheet({surface: '#f7f2e8', ink: '#1f1b16', accent: '#a24a1c', highlight: '#b4501a', invalid: '#b3261e',
    gradient: {from: '#b4501a', to: '#b8780f'}, surfaceGradient: {from: '#f7f2e8', to: '#eadfc8'}})),
});


/**
 * Provisional (#1065): a sheet from the CSS custom properties of `element` (or inherited): `--arqlet-surface`, `--arqlet-ink`,
 * `--arqlet-accent`, `--arqlet-highlight`, `--arqlet-hair`, `--arqlet-invalid`, `--arqlet-gradient-from` and `-to`,
 * `--arqlet-surface-gradient-from` and `-to`, and every theme token of `themeFromCss` (which wins over what the page tokens give).
 * What the page leaves out comes from the monochrome sheet of `mode` (`'dark'`, the default, or `'light'`). `lineDrawing` and
 * `dimOpacity` are options, not CSS: a set of ids or a switch cannot be expressed in a stylesheet.
 */
export function sheetFromCss(element, {mode = 'dark', lineDrawing, dimOpacity} = {}, view = globalThis) {
  if (mode !== 'dark' && mode !== 'light') throw Error(`mode is 'dark' or 'light', not ${mode}`);
  const base = mode === 'light' ? MONO_LIGHT : MONO_DARK, computed = view.getComputedStyle?.(element);
  const read = name => computed?.getPropertyValue(`--arqlet-${name}`).trim() || undefined;
  const set = {};
  for (const name of PAGE_COLOURS) { const v = read(name); if (v) set[name] = v; }
  for (const [key, name] of [['gradient', 'gradient'], ['surfaceGradient', 'surface-gradient']]) {
    const from = read(`${name}-from`), to = read(`${name}-to`);
    if (from && to) set[key] = {from, to};
  }
  const own = themeFromCss(element, view);
  let sheet = base;
  if (Object.keys(set).length) { const built = themeSheet({...base.page, ...set}); sheet = {page: built.page, theme: built.theme}; }
  if (Object.keys(own).length) sheet = {...sheet, theme: {...sheet.theme, ...own}};
  return {...sheet, ...(lineDrawing !== undefined ? {lineDrawing} : {}), ...(dimOpacity !== undefined ? {dimOpacity} : {})};
}

/** Built-in sheets for hosts and the playground. */
export const STYLE_PRESETS = Object.freeze({
  default: {},
  // Routes and arrowheads coloured by the edge's kind, leaf outlines by the node's kind.
  byKind: {rules: [{selector: 'edge', style: {stroke: 'auto', arrow: 'auto'}}, {selector: 'leaf', style: {stroke: 'auto'}}]},
  // Metro map (with explicit buses, busStyle 'lines'): every bus a coloured line without arrowheads, the nodes on one
  // line ticks across it in its colour, interchanges (on several buses) and branching stations white pills across their
  // lines; on a light background.
  metro: {
    palette: ['#e32017', '#0098d4', '#00782a', '#00a4a7', '#9b0056', '#ffd300', '#894e24', '#ee7c0e', '#6950a1', '#95cdba'],
    theme: {frameFill: '#f7f7f5', frameStroke: '#d0d0cc', title: '#55554f', leafFill: '#ffffff', leafStroke: '#9a9a94', text: '#1b1b1b', row: '#55554f',
      selectedFill: '#fff6d6', selectedStroke: '#1b1b1b', route: '#9a9a94', arrow: '#9a9a94', labelFill: '#ffffff', labelText: '#1b1b1b',
      junctionFill: '#ffffff', junctionStroke: '#1b1b1b', hover: '#0019a8', trace: '#e32017', pin: '#ee7c0e', crossing: '#ee7c0e'},
    rules: [
      {selector: 'edge[bus]', style: {stroke: 'auto(bus)', arrow: 'none', width: 5, opacity: 1}},
      {selector: 'leaf[bus]', style: {fill: '#ffffff', stroke: 'auto(bus)', strokeWidth: 4, text: '#1b1b1b', radius: 'pill', glyph: 'tick', glyphSize: 9}},
      // A station where its line branches, or a gateway, and an interchange: a white pill across the lines.
      {selector: 'leaf[branch]', style: {fill: '#ffffff', stroke: '#1b1b1b', strokeWidth: 3, text: '#1b1b1b', glyph: 'pill', glyphSize: 11}},
      {selector: 'leaf[bus][kind=gateway]', style: {fill: '#ffffff', stroke: '#1b1b1b', strokeWidth: 3, text: '#1b1b1b', glyph: 'pill', glyphSize: 11}},
      {selector: 'leaf[interchange]', style: {fill: '#ffffff', stroke: '#1b1b1b', strokeWidth: 3, text: '#1b1b1b', glyph: 'pill', glyphSize: 11}},
    ],
  },
  // Provisional (#1003): a call graph (with `markBackEdges`, laid out left to right or top to bottom): a call as wide as its
  // count says (`widthBy: 'weight'`), a call that runs against the flow (recursion, a cycle's back edge, a self-call) dashed
  // in the accent colour, with its arrowhead. Functions as pills.
  callGraph: {
    rules: [
      {selector: 'edge', style: {widthBy: 'weight', opacity: 0.8}},
      {selector: 'edge[back]', style: {stroke: '#e6a560', arrow: '#e6a560', dash: '6 4', opacity: 1}},
      {selector: 'leaf', style: {radius: 'pill'}},
    ],
  },
  // Provisional (#1008): a rule dependency graph (nodes of kind `rule` in a `ruleSet` container, `businessObject` containers with
  // `field` children, edges of kind `reads` (field to rule) and `writes` (rule to field)): reads thin and blue, writes thick and
  // orange, rules pills, fields plain boxes. Findings (findings.js) are laid over it as further rules.
  ruleDependencies: {
    rules: [
      {selector: 'container[kind=ruleSet]', style: {stroke: '#6f93b8', strokeWidth: 2}},
      {selector: 'container[kind=businessObject]', style: {stroke: '#8a9bb0'}},
      {selector: 'leaf[kind=rule]', style: {fill: '#2d4a6b', stroke: '#8fb4f0', radius: 'pill'}},
      {selector: 'leaf[kind=field]', style: {fill: '#24364b', stroke: '#4c6682'}},
      {selector: 'edge[kind=reads]', style: {stroke: '#7aa7d9', width: 1.4, opacity: 0.85}},
      {selector: 'edge[kind=writes]', style: {stroke: '#e6a560', width: 2.4, opacity: 0.95}},
    ],
  },
  // Provisional (#1006): a cause-effect graph (nodes of kind `cause`, `gate` with the shape `circle` and the label AND, OR or NOT,
  // and `effect`; edges of kind `flow` and `negated`; `constraint` routes come from cause-effect.js): causes blue pills, gates small
  // amber circles, effects green; a negated edge is red with a circle head at its gate end (`arrowHead: 'circle'`), a constraint a thin
  // dashed line without an arrowhead.
  causeEffect: {
    rules: [
      {selector: 'leaf[kind=cause]', style: {fill: '#2d4a6b', stroke: '#8fb4f0', radius: 'pill'}},
      {selector: 'leaf[kind=effect]', style: {fill: '#25503f', stroke: '#7ee1bc', radius: 'pill'}},
      {selector: 'leaf[kind=gate]', style: {fill: '#4a3a1c', stroke: '#e6a560', strokeWidth: 2, text: '#ffe3b8'}},
      {selector: 'edge[kind=flow]', style: {stroke: '#8aa2bb', width: 1.6}},
      {selector: 'edge[kind=negated]', style: {stroke: '#e5484d', arrow: '#e5484d', arrowHead: 'circle', width: 2.4, dash: '2 3'}},
      {selector: 'edge[kind=constraint]', style: {stroke: '#c99af0', arrow: 'none', width: 1.4, dash: '5 4', opacity: 0.95}},
    ],
  },
  // Provisional (#1007): a state machine (kinds in state-machine.js; laid out with `stateMachineOptions`): states as rounded boxes,
  // composite states as rounded frames (their regions are lane bands with dashed separators), an initial node a filled disc, a final
  // node a ringed disc (`ring`), a decision or merge a diamond, a fork or join a bar, a history node a disc with its name (H, H*). A
  // transition against the flow (a cycle's back edge, a self-transition) is dashed in the accent colour, as in `callGraph`.
  stateMachine: {
    rules: [
      {selector: 'container[kind=state]', style: {stroke: '#6f93b8', strokeWidth: 1.5, radius: 14}},
      {selector: 'leaf[kind=state]', style: {fill: '#24364b', stroke: '#8fb4f0', radius: 12}},
      {selector: 'leaf[kind=initial]', style: {fill: '#dbe6f3', stroke: '#dbe6f3'}},
      {selector: 'leaf[kind=final]', style: {fill: '#142133', stroke: '#dbe6f3', strokeWidth: 2, ring: 2}},
      {selector: 'leaf[kind=decision]', style: {fill: '#4a3a1c', stroke: '#e6a560', strokeWidth: 1.5}},
      {selector: 'leaf[kind=merge]', style: {fill: '#4a3a1c', stroke: '#e6a560', strokeWidth: 1.5}},
      {selector: 'leaf[kind=fork]', style: {fill: '#dbe6f3', stroke: '#dbe6f3', radius: 2}},
      {selector: 'leaf[kind=join]', style: {fill: '#dbe6f3', stroke: '#dbe6f3', radius: 2}},
      {selector: 'leaf[kind=history]', style: {fill: '#142133', stroke: '#c99af0', strokeWidth: 1.5}},
      {selector: 'leaf[kind=deepHistory]', style: {fill: '#142133', stroke: '#c99af0', strokeWidth: 1.5}},
      {selector: 'edge[kind=transition]', style: {stroke: '#8aa2bb', width: 1.4}},
      {selector: 'edge[back]', style: {stroke: '#e6a560', arrow: '#e6a560', dash: '6 4', opacity: 1}},
    ],
  },
  // A light theme (the host's background must be light too).
  light: {theme: {
    frameFill: '#f3f6fa', frameStroke: '#b8c4d2', title: '#3d5470', leafFill: '#ffffff', leafStroke: '#8a9bb0', text: '#1b2a3a', row: '#3d5470',
    selectedFill: '#dff3ea', selectedStroke: '#2f8f6b', invalid: '#c9473a', route: '#4f8f7e', activeRoute: '#1f5f4e', arrow: '#4f8f7e',
    bus: '#6f93b8', busText: '#3d5470', hubFill: '#ffffff', hubStroke: '#8a9bb0', labelFill: '#ffffff', labelText: '#1b2a3a',
    crossing: '#c9922a', pin: '#c9922a', control: '#6b7f96', controlIcon: '#3d5470', hover: '#2f6fd0', trace: '#d98a00'}},
  // Provisional (#1000): hand-drawn strokes on paper: every box and route is drawn twice, a little differently, with a
  // jitter seeded from the element's id (sketch.js). On a light background. Hatching is a rule away
  // (`{selector: 'leaf', style: {hatch: true}}`), a handwriting font the sheet's `font`.
  sketch: {
    theme: {frameFill: '#fbf8f1', frameStroke: '#4a4a48', title: '#33332f', leafFill: '#fffdf8', leafStroke: '#33332f', text: '#22221f', row: '#55554f',
      selectedFill: '#fff0b8', selectedStroke: '#22221f', invalid: '#c9473a', route: '#33332f', activeRoute: '#0b3d91', arrow: '#33332f',
      bus: '#9a9a94', busText: '#55554f', hubFill: '#fffdf8', hubStroke: '#33332f', labelFill: '#fbf8f1', labelText: '#22221f',
      crossing: '#c9922a', pin: '#c9922a', control: '#77776f', controlIcon: '#33332f', hover: '#0b5fd0', trace: '#d98a00'},
    rules: [{selector: '*', style: {strokeStyle: 'sketch', roughness: 1}}],
  },
});
