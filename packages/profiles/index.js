// Provisional (ADR 0061, #1154, first profile #1007): notation profiles as data. A profile names the kinds an extractor writes
// (node kinds, edge kinds, rows) and says how to size, label and style them; `applyProfile` turns a graph, the profile and the
// host's overrides into the import request a host sends through `dispatch` and the style sheet for `createStyle`. The engine
// never sees the profile: the request holds plain options (`nodeSizes`, `nodeRows`, `edgeLabels`, `layerHints`, `swimlanes`, ...).
// No dependency, no DOM, no engine code.
import stateMachine from './profiles/state-machine.json' with {type: 'json'};

/** The highest profile version this reader knows. */
export const PROFILE_VERSION = 1;

/** The profiles Arqlet ships, by name. Frozen. */
export const PROFILES = Object.freeze({'state-machine': Object.freeze(stateMachine)});

export class ProfileError extends Error {
  constructor(message) { super(message); this.name = 'ProfileError'; }
}

const isObject = v => v !== null && typeof v === 'object' && !Array.isArray(v);
const fail = (path, text) => { throw new ProfileError(`profile${path}: ${text}`); };
const str = (v, p) => { if (typeof v !== 'string' || v === '') fail(p, 'a non-empty string is expected'); };
const num = (v, p) => { if (typeof v !== 'number' || !Number.isFinite(v)) fail(p, 'a finite number is expected'); };
const size = (v, p) => { if (!Array.isArray(v) || v.length !== 2) fail(p, 'a pair [width, height] is expected'); v.forEach((x, i) => { num(x, `${p}[${i}]`); if (x <= 0) fail(`${p}[${i}]`, 'a positive number is expected'); }); };

// A node of the schema: `keys` maps each allowed key to a checker `(value, path)`; any other key is refused with its path.
const object = keys => (v, p) => {
  if (!isObject(v)) fail(p, 'an object is expected');
  for (const k of Object.keys(v)) if (!(k in keys)) fail(`${p}.${k}`, `unknown key (allowed: ${Object.keys(keys).join(', ')})`);
  for (const [k, check] of Object.entries(keys)) if (v[k] !== undefined) check(v[k], `${p}.${k}`);
};
const mapOf = check => (v, p) => { if (!isObject(v)) fail(p, 'an object is expected'); for (const [k, x] of Object.entries(v)) check(x, `${p}.${k}`); };
const listOf = check => (v, p) => { if (!Array.isArray(v)) fail(p, 'an array is expected'); v.forEach((x, i) => check(x, `${p}[${i}]`)); };
const oneOf = (...values) => (v, p) => { if (!values.includes(v)) fail(p, `one of ${values.map(x => JSON.stringify(x)).join(', ')} is expected`); };
const bool = (v, p) => { if (typeof v !== 'boolean') fail(p, 'a boolean is expected'); };
const free = (v, p) => { if (!isObject(v)) fail(p, 'an object is expected'); };

const part = object({field: str, before: str, after: str});
const SCHEMA = object({
  profile: (v, p) => { if (!Number.isInteger(v) || v < 1) fail(p, 'a version number (integer, at least 1) is expected'); if (v > PROFILE_VERSION) fail(p, `version ${v} is newer than this reader (${PROFILE_VERSION})`); },
  name: str,
  title: str,
  // Where a host's model keeps the texts of nodes and edges (by id).
  model: object({nodes: str, edges: str}),
  nodeKinds: mapOf(object({
    shape: oneOf('rect', 'circle', 'polygon', 'triangle'), points: listOf((v, p) => { if (!Array.isArray(v) || v.length !== 2) fail(p, 'a pair [x, y] is expected'); v.forEach((x, i) => num(x, `${p}[${i}]`)); }),
    size: size, bar: bool, layer: oneOf('first', 'last'), lane: bool,
    // A leaf of this kind is sized from its label; with compartments its rows (the label first as `title`, then one row per
    // compartment the model gives text for; a `foldable` compartment names itself in its row, `compartment`, #1150, provisional).
    text: object({minWidth: num, minHeight: num, pad: num, compartments: listOf(object({id: str, prefix: str, foldable: bool}))}),
  })),
  edgeKinds: mapOf(object({label: listOf(part)})),
  layout: object({options: free}),
  style: free,
});

/** Checks `profile` against the format; returns it. Throws a `ProfileError` naming the path of the first fault (an unknown key, a wrong type, a version above `PROFILE_VERSION`). */
export function validateProfile(profile) {
  if (!isObject(profile)) fail('', 'an object is expected');
  if (profile.profile === undefined) fail('.profile', 'the version field is missing');
  if (profile.name === undefined) fail('.name', 'the name is missing');
  SCHEMA(profile, '');
  if (profile.style !== undefined) object({theme: free, rules: listOf(object({selector: str, style: free})), palette: listOf(str), lineDrawing: bool, dimOpacity: num, page: free, font: str})(profile.style, '.style');
  return profile;
}

/** `base` with `over` merged in: objects key by key, deeply; anything else (arrays too) replaced. Neither argument changes. */
export function mergeDeep(base, over) {
  if (!isObject(base) || !isObject(over)) return structuredClone(over);
  const out = structuredClone(base);
  for (const [k, v] of Object.entries(over)) out[k] = k in out ? mergeDeep(out[k], v) : structuredClone(v);
  return out;
}

const CHAR_WIDTH = 6.6, LINE_HEIGHT = 18;
const textBox = text => ({width: Math.ceil(Math.max(...text.split('\n').map(l => l.length)) * CHAR_WIDTH) + 10, height: LINE_HEIGHT * text.split('\n').length});

const joinParts = (parts, data = {}) => parts.filter(p => data[p.field]).map(p => `${p.before ?? ''}${data[p.field]}${p.after ?? ''}`).join(' ');

/**
 * The import request and the style sheet of `profile` for `graph`. `overrides` is a partial profile merged over it (the host wins, per key, deeply, also
 * in `layout.options`); the result is validated again. `model` holds the texts: `model[profile.model.nodes][nodeId]` (a compartment's text by its
 * id) and `model[profile.model.edges][edgeId]` (the parts of the label). Returns `{request, style, profile}`: `request` is `{op: 'import', graph, limit, options}`
 * (the graph gets the `shape` and `points` of its kinds where it has none; nothing else changes), `style` the sheet for `createStyle`.
 */
export function applyProfile(graph, profile, {overrides = {}, model = {}, measure = textBox, direction = graph.defaultDirection ?? 'lr', limit = graph.nodes.length} = {}) {
  const p = validateProfile(mergeDeep(validateProfile(profile), overrides));
  const nodeKinds = p.nodeKinds ?? {}, edgeKinds = p.edgeKinds ?? {};
  const texts = p.model ?? {nodes: 'states', edges: 'transitions'};
  const nodeSizes = {}, nodeRows = {}, edgeLabels = {}, layerHints = {};
  const containers = new Set(graph.nodes.map(n => n.parentId).filter(Boolean));
  const nodes = graph.nodes.map(n => {
    const k = nodeKinds[n.kind];
    if (!k) return n;
    if (k.size) {
      const [w, h] = k.bar && direction === 'tb' ? [k.size[1], k.size[0]] : k.size;
      nodeSizes[n.id] = {width: w, height: h};
      if (k.layer) layerHints[n.id] = k.layer;
    } else if (k.text) {
      const {minWidth = 0, minHeight = 0, pad = 0, compartments = []} = k.text, t = measure(n.label);
      // A compartment's text is one action or a list of them (one row each: `entry`, `entry.2`, ...).
      const rows = compartments.flatMap(c => [model[texts.nodes]?.[n.id]?.[c.id] ?? []].flat().filter(Boolean).map((action, i) => {
        const label = `${c.prefix ?? ''}${action}`;
        return {id: i ? `${c.id}.${i + 1}` : c.id, label, ...(c.foldable ? {compartment: c.id} : {}), ...measure(label)};
      }));
      // A container of this kind takes its compartments as rows under its title; its size comes from its members.
      if (containers.has(n.id)) { if (rows.length) nodeRows[n.id] = rows; return k.shape && !n.shape ? {...n, shape: k.shape} : n; }
      const width = Math.max(minWidth, t.width + pad);
      if (rows.length) nodeRows[n.id] = [{id: 'title', label: n.label, width, height: Math.max(minHeight, t.height)}, ...rows];
      else nodeSizes[n.id] = {width, height: minHeight};
    }
    return k.shape && !n.shape ? {...n, shape: k.shape, ...(k.points ? {points: structuredClone(k.points)} : {})} : n;
  });
  for (const e of graph.edges) {
    const label = edgeKinds[e.kind]?.label;
    const text = label ? joinParts(label, model[texts.edges]?.[e.id]) : '';
    if (text) edgeLabels[e.id] = {text, ...measure(text)};
  }
  const lanes = [...new Set(graph.nodes.filter(n => nodeKinds[n.kind]?.lane).map(n => n.kind))];
  const derived = {layerHints, ...(lanes.length ? {swimlanes: {kinds: lanes}} : {}), nodeSizes, nodeRows, edgeLabels};
  const options = mergeDeep(derived, p.layout?.options ?? {});
  return {request: {op: 'import', graph: {...graph, nodes}, limit, options}, style: structuredClone(p.style ?? {}), profile: p};
}
