// Provisional (ADR 0061, #1154): the notation profile format: validation and `applyProfile`. A profile names the kinds an
// extractor writes (node kinds, edge kinds, rows) and says how to size, label and style them; `applyProfile` turns a graph, the
// profile and the host's overrides into the import request a host sends through `dispatch`, the style sheet for `createStyle`
// and the lenses. The engine never sees the profile: the request holds plain options. What neither the viewer nor the engine
// supports is refused, never ignored. No dependency, no DOM, no engine code.
import {LAYOUT_OPTIONS, ARROW_SHAPES, THEME_TOKENS, NODE_STYLE, EDGE_STYLE} from './supported.js';
export {LAYOUT_OPTIONS};

/** The highest profile version this reader knows. */
export const PROFILE_VERSION = 1;

export class ProfileError extends Error {
  constructor(faults) {
    super(faults.map(f => `${f.path}: ${f.message}`).join('\n'));
    this.name = 'ProfileError';
    /** Every fault found, `{path, message}`. */
    this.faults = faults;
  }
}

const isObject = v => v !== null && typeof v === 'object' && !Array.isArray(v);

// A checker is `(value, path, fail)`; `fail(path, message)` records a fault, so that all of them are reported.
const expect = (test, message) => (v, p, fail) => { if (!test(v)) fail(p, message); };
const str = expect(v => typeof v === 'string' && v !== '', 'a non-empty string is expected');
const anyString = expect(v => typeof v === 'string', 'a string is expected');
const num = expect(Number.isFinite, 'a finite number is expected');
const bool = expect(v => typeof v === 'boolean', 'a boolean is expected');
const oneOf = (...values) => expect(v => values.includes(v), `one of ${values.map(x => JSON.stringify(x)).join(', ')} is expected`);
const unsupported = message => (v, p, fail) => fail(p, message);

// An object with the keys of `keys` and no other; `required` must be there; `rule` checks what depends on several keys.
const object = (keys, {required = [], rule, refused = {}} = {}) => (v, p, fail) => {
  if (!isObject(v)) return fail(p, 'an object is expected');
  for (const k of Object.keys(v)) {
    if (Object.hasOwn(refused, k)) fail(`${p}.${k}`, refused[k]);
    else if (!Object.hasOwn(keys, k)) fail(`${p}.${k}`, `unknown key (allowed: ${Object.keys(keys).join(', ')})`);
  }
  for (const k of required) if (v[k] === undefined) fail(`${p}.${k}`, 'is missing');
  for (const [k, check] of Object.entries(keys)) if (Object.hasOwn(v, k) && v[k] !== undefined) check(v[k], `${p}.${k}`, fail);
  rule?.(v, p, fail);
};
const mapOf = check => (v, p, fail) => {
  if (!isObject(v)) return fail(p, 'an object is expected');
  for (const [k, x] of Object.entries(v)) if (k === '__proto__') fail(`${p}.${k}`, 'this name is not usable'); else check(x, `${p}.${k}`, fail);
};
const listOf = check => (v, p, fail) => { if (!Array.isArray(v)) return fail(p, 'an array is expected'); v.forEach((x, i) => check(x, `${p}[${i}]`, fail)); };
const pairOf = (check, message) => (v, p, fail) => { if (!Array.isArray(v) || v.length !== 2) return fail(p, message); v.forEach((x, i) => check(x, `${p}[${i}]`, fail)); };
const strings = listOf(str);

const DIRECTIONS = ['lr', 'rl', 'tb', 'bt', 'auto'];
const positive = expect(v => Number.isFinite(v) && v > 0, 'a positive number is expected');
const count = expect(v => Number.isInteger(v) && v >= 0, 'a whole number of 0 or more is expected');

// Engine options whose value is an object; the scalar ones are in `LAYOUT_OPTIONS` (supported.js).
const labelSpec = object({text: anyString, width: num, height: num, anchor: bool}, {required: ['text', 'width', 'height']});
const levelOfDetail = object({depth: count, kinds: strings, nodes: count, edges: count});
const OPTION_CHECKS = {
  levelOfDetail,
  swimlanes: object({containers: strings, kinds: strings, order: mapOf(strings)}),
  packComponents: object({aspect: num}),
  hidden: object({nodeKinds: strings, nodes: strings, edgeKinds: strings, compact: bool, dropOrphans: bool, closed: strings}),
  layerHints: mapOf(oneOf('first', 'last')),
  nodeSizes: mapOf(object({width: num, height: num}, {required: ['width', 'height']})),
  nodeRows: mapOf(listOf(object({id: str, label: anyString, width: num, height: num, compartment: str}, {required: ['id', 'label', 'width', 'height']}))),
  foldedCompartments: mapOf(strings),
  edgeLabels: mapOf(labelSpec),
  edgeEndLabels: mapOf(object({source: labelSpec, target: labelSpec})),
};
const layoutOptions = object(
  {...Object.fromEntries(Object.entries(LAYOUT_OPTIONS).map(([k, type]) => [k, type === 'number' ? num : type === 'boolean' ? bool : oneOf(...type)])), ...OPTION_CHECKS},
);

const part = object({field: str, before: anyString, after: anyString}, {required: ['field']});
const compartment = object({id: str, prefix: anyString, foldable: bool, folded: bool}, {
  required: ['id'],
  rule: (v, p, fail) => { if (v.folded === true && v.foldable !== true) fail(`${p}.folded`, 'only a foldable compartment can start folded'); },
});
const nodeKind = object({
  shape: oneOf('rect', 'circle', 'polygon', 'triangle'), points: listOf(pairOf(num, 'a pair [x, y] is expected')),
  size: pairOf(positive, 'a pair [width, height] is expected'), bar: bool, layer: oneOf('first', 'last'), lane: bool,
  // A leaf of this kind is sized from its label; with compartments its rows (the label first as `title`, then one row per
  // compartment the model gives text for; a `foldable` compartment names itself in its row, `compartment`, #1150).
  text: object({minWidth: num, minHeight: num, pad: num, compartments: listOf(compartment)}),
}, {
  refused: {icon: 'icons are not supported: neither the viewer nor the engine draws one', icons: 'icons are not supported: neither the viewer nor the engine draws one'},
  rule: (v, p, fail) => {
    if (v.size !== undefined && v.text !== undefined) fail(`${p}.text`, 'a kind has a size or a text, not both');
    if (v.bar !== undefined && v.size === undefined) fail(`${p}.bar`, 'a bar needs a size');
    if (v.points !== undefined && v.shape !== 'polygon') fail(`${p}.points`, 'points belong to the shape "polygon"');
  },
});
const dash = expect(v => typeof v === 'string' && /^(solid|dashed|dotted|\d+(\.\d+)?([ ,]+\d+(\.\d+)?)*)$/.test(v), 'solid, dashed, dotted or a stroke-dasharray is expected');
const edgeKind = object({
  head: oneOf(...ARROW_SHAPES), tail: oneOf(...ARROW_SHAPES), line: dash,
  setsDirection: expect(v => v === true, 'only true is supported: the engine takes every edge into the direction of the layout; false is not supported'),
  label: listOf(part), endLabels: object({source: listOf(part), target: listOf(part)}),
});

const lens = object({
  grouping: listOf(object({
    by: (v, p, fail) => {
      if (isObject(v)) return object({relation: str, container: oneOf('source', 'target')}, {required: ['relation']})(v, p, fail);
      oneOf('kind', 'query')(v, p, fail);
    },
    query: str,
  }, {required: ['by']})),
  filter: object({nodeKinds: strings, edgeKinds: strings, nodes: strings}),
  render: object({
    strategy: oneOf('layered', 'pack', 'overview', 'organic'), as: oneOf('containers', 'lanes', 'bus', 'scene'),
    busStyle: oneOf(...LAYOUT_OPTIONS.busStyle), trunks: oneOf('off', 'sourcePort'), members: oneOf('once', 'perGroup'),
  }, {required: ['strategy']}),
  subgraph: object({seeds: expect(isObject, 'an object is expected'), expand: object({hops: count, direction: oneOf('out', 'in', 'both'), edgeTypes: strings, nodeKinds: strings, order: expect(isObject, 'an object is expected'), limit: count})}, {required: ['seeds']}),
}, {required: ['render']});

const SELECTOR = /^\s*(node|container|leaf|edge|\*)?((?:\[[^\]=]+(?:=[^\]]*)?\])*)(#[^\s[]+)?\s*$/;
const rule = object({
  selector: expect(v => typeof v === 'string' && SELECTOR.test(v), 'a selector of createStyle is expected'),
  style: object(Object.fromEntries(Object.entries({...NODE_STYLE, ...EDGE_STYLE}).map(([k, type]) => [k, styleValue(type)]))),
}, {required: ['selector', 'style']});
function styleValue(type) {
  if (type === 'number') return num;
  if (type === 'string') return anyString;
  if (type === 'radius') return expect(v => v === 'pill' || Number.isFinite(v), 'a number or "pill" is expected');
  if (type === 'hatch') return expect(v => typeof v === 'boolean' || Number.isFinite(v), 'a boolean or a number is expected');
  return oneOf(...type);
}
const gradient = object({from: str, to: str}, {required: ['from', 'to']});
const colours = listOf(str);
const style = object({
  theme: object(Object.fromEntries(THEME_TOKENS.map(k => [k, str]))), rules: listOf(rule), palette: colours, lineDrawing: bool, dimOpacity: num, font: str,
  page: object({surface: str, ink: str, accent: str, highlight: str, hair: str, invalid: str, gradient, surfaceGradient: gradient, groups: colours, edge: str,
    strokes: object({frame: num, node: num, route: num}), glow: bool, labelWeight: num}),
});

const SCHEMA = object({
  profile: (v, p, fail) => { if (!Number.isInteger(v) || v < 1) fail(p, 'a version number (integer, at least 1) is expected'); else if (v > PROFILE_VERSION) fail(p, `version ${v} is newer than this reader (${PROFILE_VERSION})`); },
  name: str,
  title: str,
  // Where a host's model keeps the texts of nodes and edges (by id).
  model: object({nodes: str, edges: str}),
  nodeKinds: mapOf(nodeKind),
  edgeKinds: mapOf(edgeKind),
  layout: object({direction: oneOf(...DIRECTIONS), options: layoutOptions}),
  lenses: mapOf(lens),
  drillDown: listOf(object({id: str, levelOfDetail}, {required: ['id', 'levelOfDetail']})),
  style,
});

/** Checks `profile` against the format; returns it. Throws a `ProfileError` with every fault and its path. */
export function validateProfile(profile) {
  const faults = [], fail = (path, message) => faults.push({path: `profile${path}`, message});
  if (!isObject(profile)) fail('', 'an object is expected');
  else {
    if (profile.profile === undefined) fail('.profile', 'the version field is missing');
    if (profile.name === undefined) fail('.name', 'the name is missing');
    SCHEMA(profile, '', fail);
  }
  if (faults.length) throw new ProfileError(faults);
  return profile;
}

/** `base` with `over` merged in: objects key by key, deeply; anything else (arrays too) replaced. Neither argument changes. */
export function mergeDeep(base, over) {
  if (!isObject(base) || !isObject(over)) return structuredClone(over);
  const out = structuredClone(base);
  for (const [k, v] of Object.entries(over)) if (v !== undefined) out[k] = Object.hasOwn(out, k) ? mergeDeep(out[k], v) : structuredClone(v);
  return out;
}

const CHAR_WIDTH = 6.6, LINE_HEIGHT = 18;
const textBox = text => ({width: Math.ceil(Math.max(...text.split('\n').map(l => l.length)) * CHAR_WIDTH) + 10, height: LINE_HEIGHT * text.split('\n').length});

const joinParts = (parts, data = {}) => parts.filter(p => data[p.field]).map(p => `${p.before ?? ''}${data[p.field]}${p.after ?? ''}`).join(' ');

// The rules that the heads and lines of edge kinds stand for.
const kindRules = edgeKinds => Object.entries(edgeKinds ?? {}).flatMap(([kind, {head, tail, line} = {}]) => {
  const look = {...(tail ? {arrowStart: tail} : {}), ...(head ? {arrowHead: head} : {}), ...(line ? {dash: line} : {})};
  return Object.keys(look).length ? [{selector: `edge[kind=${kind}]`, style: look}] : [];
});
// `looks` into `rules`: into the rule of the same selector where there is one, else at the start (under the sheet's other
// rules, such as those for back edges) or at the end (over all of them).
function withKinds(rules, looks, {atEnd = false} = {}) {
  const out = [...rules], added = [];
  for (const look of looks) {
    const i = out.findLastIndex(r => r.selector === look.selector);
    if (i < 0) added.push(look);
    else out[i] = {selector: look.selector, style: {...out[i].style, ...look.style}};
  }
  return atEnd ? [...out, ...added] : [...added, ...out];
}
// The style sheet: the profile's rules with its kinds' heads and lines, the host's overrides over both.
function styleOf(profile, overrides) {
  const sheet = structuredClone(profile.style ?? {}), looks = kindRules(profile.edgeKinds);
  if (looks.length) sheet.rules = withKinds(sheet.rules ?? [], looks);
  const out = overrides.style ? mergeDeep(sheet, overrides.style) : sheet;
  // Rules the host gives replace the profile's; the kinds stay, under them.
  if (overrides.style?.rules && looks.length) out.rules = [...looks, ...out.rules];
  const own = kindRules(overrides.edgeKinds);
  if (own.length) out.rules = withKinds(out.rules ?? [], own, {atEnd: true});
  return out;
}

/**
 * The import request, the style sheet and the lenses of `profile` for `graph`. `overrides` is a partial profile merged over it
 * (the host wins, per key, deeply, also in `layout.options`; arrays are replaced); the result is validated again. `model` holds
 * the texts: `model[profile.model.nodes][nodeId]` (a compartment's text by its id) and `model[profile.model.edges][edgeId]` (the
 * parts of the labels). `level` names a drill-down level of the profile. Returns `{request, style, lenses, profile}`: `request` is
 * `{op: 'import', graph, limit, options}` (the graph gets the `shape` and `points` of its kinds where it has none and the
 * direction of the profile where it has none, a direction of the host always; nothing else changes).
 */
export function applyProfile(graph, profile, {overrides = {}, model = {}, measure = textBox, direction, level, limit = graph.nodes.length} = {}) {
  const p = validateProfile(mergeDeep(validateProfile(profile), overrides));
  const kind = (kinds, name) => (kinds && Object.hasOwn(kinds, name) ? kinds[name] : undefined);
  const drill = level === undefined ? undefined : p.drillDown?.find(l => l.id === level);
  if (level !== undefined && !drill) throw new ProfileError([{path: 'profile.drillDown', message: `no level ${JSON.stringify(level)} (${(p.drillDown ?? []).map(l => l.id).join(', ')})`}]);
  // The host's direction, else the graph's, else the profile's.
  const set = direction ?? overrides.layout?.direction ?? (graph.defaultDirection === undefined ? p.layout?.direction : undefined);
  const flow = set ?? graph.defaultDirection ?? 'lr';
  const texts = p.model ?? {nodes: 'states', edges: 'transitions'};
  const nodeSizes = {}, nodeRows = {}, edgeLabels = {}, layerHints = {}, foldedCompartments = {}, edgeEndLabels = {};
  const containers = new Set(graph.nodes.map(n => n.parentId).filter(Boolean));
  const nodes = graph.nodes.map(n => {
    const k = kind(p.nodeKinds, n.kind);
    if (!k) return n;
    if (k.layer) layerHints[n.id] = k.layer;
    if (k.size) {
      const [w, h] = k.bar && flow === 'tb' ? [k.size[1], k.size[0]] : k.size;
      nodeSizes[n.id] = {width: w, height: h};
    } else if (k.text) {
      const {minWidth = 0, minHeight = 0, pad = 0, compartments = []} = k.text, t = measure(n.label);
      // A compartment's text is one action or a list of them (one row each: `entry`, `entry.2`, ...).
      const rows = compartments.flatMap(c => [model[texts.nodes]?.[n.id]?.[c.id] ?? []].flat().filter(Boolean).map((action, i) => {
        const label = `${c.prefix ?? ''}${action}`;
        return {id: i ? `${c.id}.${i + 1}` : c.id, label, ...(c.foldable ? {compartment: c.id} : {}), ...measure(label)};
      }));
      const folded = compartments.filter(c => c.folded && rows.some(r => r.compartment === c.id)).map(c => c.id);
      if (folded.length) foldedCompartments[n.id] = folded;
      // A container of this kind takes its compartments as rows under its title; its size comes from its members.
      if (containers.has(n.id)) { if (rows.length) nodeRows[n.id] = rows; return k.shape && !n.shape ? {...n, shape: k.shape} : n; }
      const width = Math.max(minWidth, t.width + pad);
      if (rows.length) nodeRows[n.id] = [{id: 'title', label: n.label, width, height: Math.max(minHeight, t.height)}, ...rows];
      else nodeSizes[n.id] = {width, height: minHeight};
    }
    return k.shape && !n.shape ? {...n, shape: k.shape, ...(k.points ? {points: structuredClone(k.points)} : {})} : n;
  });
  const textOf = (parts, id) => (parts ? joinParts(parts, model[texts.edges]?.[id]) : '');
  for (const e of graph.edges) {
    const k = kind(p.edgeKinds, e.kind), text = textOf(k?.label, e.id);
    if (text) edgeLabels[e.id] = {text, ...measure(text)};
    for (const end of ['source', 'target']) {
      const t = textOf(k?.endLabels?.[end], e.id);
      if (t) (edgeEndLabels[e.id] ??= {})[end] = {text: t, ...measure(t)};
    }
  }
  const lanes = [...new Set(graph.nodes.filter(n => kind(p.nodeKinds, n.kind)?.lane).map(n => n.kind))];
  const derived = {layerHints, ...(lanes.length ? {swimlanes: {kinds: lanes}} : {}), nodeSizes, nodeRows, edgeLabels,
    ...(Object.keys(foldedCompartments).length ? {foldedCompartments} : {}), ...(Object.keys(edgeEndLabels).length ? {edgeEndLabels} : {})};
  let options = mergeDeep(derived, p.layout?.options ?? {});
  // A chosen level stands over the profile's options, the host's own options over the level.
  if (drill) options = mergeDeep({...options, levelOfDetail: drill.levelOfDetail}, overrides.layout?.options ?? {});
  return {
    request: {op: 'import', graph: {...graph, ...(set ? {defaultDirection: set} : {}), nodes}, limit, options},
    style: styleOf(profile, overrides),
    lenses: structuredClone(p.lenses ?? {}),
    profile: p,
  };
}
