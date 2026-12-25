// Provisional (#1183): the parser of Mermaid's `stateDiagram` text, written from the syntax documentation (see README.md). Pure.
//
// Supported: `stateDiagram` and `stateDiagram-v2`; `direction TB|TD|BT|LR|RL` (top level or in a composite); `id`,
// `id : description`, `state id`, `state "description" as id`; `state id <<choice|fork|join>>`; `A --> B` and `A --> B : text`,
// `[*]` as the initial or final state of its composite or region; `state id { ... }` (nested) with `--` between concurrent
// regions; `%%` comments. Everything else is refused with line and column.
//
// Graph: kinds `state`, `region`, `initial`, `final`, `decision` (a choice), `fork`, `join`; edge kind `transition`.
// Ids of what the text does not name hold a dot, which no id of the text can: `.initial`, `.final` at the top, `C.initial` in
// the composite `C`, regions `C.1`, `C.2`, and `C.2.initial` in the second region.
import {ParseError} from './error.js';

const DIRECTIONS = {TB: 'tb', TD: 'tb', BT: 'bt', LR: 'lr', RL: 'rl'};
const PSEUDO = {choice: 'decision', fork: 'fork', join: 'join'};
const UNSUPPORTED = {note: 'notes', classDef: 'styling with classDef', class: 'styling with class', style: 'styling with style',
  linkStyle: 'styling with linkStyle', click: 'click events', accTitle: 'accessibility titles', accDescr: 'accessibility descriptions',
  scale: 'the "scale" statement', hide: 'the "hide" statement'};
const ID = /^[\p{L}\p{N}_]+/u;

/** Parses `text`. Returns `{graph, edgeTexts}` (`edgeTexts`: edge id to the text after `:`). Throws a `ParseError`. */
export function parseStateDiagram(text) {
  const lines = String(text).split(/\r\n?|\n/);
  const nodes = new Map(); // id -> node, in order of first mention
  const home = new Map(); // id -> {comp, region}: the composite (null at the top) and region that holds it
  const composites = new Map(); // id -> {regions, direction, line, column}
  const edges = [];
  const edgeTexts = {};
  const crossing = []; // the edges' positions, checked at the end
  const seen = new Map(); // "source>target" -> how many edges so far
  const described = new Set();
  const stack = []; // the open composites: {id, region, filled}
  let direction = null;
  let header = false;

  const scope = () => ({comp: stack.at(-1)?.id ?? null, region: stack.at(-1)?.region ?? 1});
  // Whether composite `a` is `id` or holds it.
  const holds = (a, id) => { for (let at = id; at !== null; at = home.get(at)?.comp ?? null) if (at === a) return true; return false; };

  for (let index = 0; index < lines.length; index++) {
    const line = lines[index];
    let pos = 0;
    let end = line.length;
    let quoted = false;
    for (let i = 0; i < line.length; i++) {
      if (line[i] === '"') quoted = !quoted;
      else if (!quoted && line.startsWith('%%', i)) { end = i; break; }
    }
    const fail = (message, at = pos) => { throw new ParseError(message, index + 1, at + 1); };
    if (line.startsWith('%%{', end)) fail('a directive "%%{...}%%" is not supported', end);
    while (end > 0 && /\s/.test(line[end - 1])) end--;
    const skip = () => { while (pos < end && /\s/.test(line[pos])) pos++; };
    const rest = () => line.slice(pos, end);
    const take = pattern => {
      const m = pattern.exec(rest());
      if (m) { pos += m[0].length; skip(); }
      return m;
    };
    skip();
    if (pos >= end) continue;
    const start = pos;

    if (!header) {
      if (!take(/^stateDiagram(-v2)?(?=\s|$)/)) fail('a state diagram starts with "stateDiagram-v2" or "stateDiagram"');
      if (pos < end) fail(`unexpected "${rest()}" after the header`);
      header = true;
      continue;
    }

    // A new node of this scope, or the one already there; a mention never moves a node out of its place.
    const mention = (id, at, kind = 'state') => {
      const here = scope();
      let n = nodes.get(id);
      if (!n) {
        n = {id, kind, label: kind === 'state' ? id : '', parentId: null};
        nodes.set(id, n);
        home.set(id, here);
      } else if (here.comp !== null && !holds(id, here.comp)) {
        const at0 = home.get(id);
        // A composite with its block at the top stays there; a state only mentioned at the top moves in.
        if (at0.comp === null) { if (!composites.has(id)) home.set(id, here); }
        else if (at0.comp === here.comp ? at0.region !== here.region : !holds(at0.comp, here.comp) && !holds(here.comp, at0.comp)) {
          fail(`the state "${id}" is in two places: one state belongs to one composite state and one region`, at);
        }
      }
      if (stack.length) stack.at(-1).filled = true;
      return n;
    };

    if (rest() === '}') {
      const open = stack.pop();
      if (!open) fail('"}" without an open composite state');
      if (open.region > 1 && !open.filled) fail('a concurrent region is empty');
      continue;
    }
    if (rest() === '--') {
      const open = stack.at(-1);
      if (!open) fail('"--" separates concurrent regions: it belongs inside a composite state');
      if (!open.filled) fail('a concurrent region is empty');
      composites.get(open.id).regions = ++open.region;
      open.filled = false;
      continue;
    }
    const word = /^[A-Za-z]+(?![\p{L}\p{N}_])/u.exec(rest())?.[0];
    if (word && Object.hasOwn(UNSUPPORTED, word)) fail(`${UNSUPPORTED[word]} is not supported`);
    if (word === 'direction') {
      take(/^direction/);
      const d = rest();
      if (!Object.hasOwn(DIRECTIONS, d)) fail('"direction" takes TB, TD, BT, LR or RL');
      if (stack.length) composites.get(stack.at(-1).id).direction = DIRECTIONS[d];
      else direction = DIRECTIONS[d];
      continue;
    }

    const describe = (n, label, at) => {
      if (n.kind !== 'state') fail(`"${n.id}" is a ${n.kind}: it takes no description`, at);
      if (label === '') fail(`the description of "${n.id}" is empty`, at);
      if (described.has(n.id) && n.label !== label) fail(`a second description of "${n.id}" is not supported`, at);
      described.add(n.id);
      n.label = label;
    };

    if (word === 'state') {
      take(/^state/);
      let label = null;
      if (rest().startsWith('"')) {
        const m = take(/^"([^"]*)"\s*as(?=\s)/);
        if (!m) fail('a quoted description is "state "text" as id"');
        label = m[1].trim();
      }
      const at = pos;
      const id = take(ID)?.[0];
      if (!id) fail('"state" needs an id of letters, digits and underscores');
      const stereotype = /^<<([^<>]*)>>/.exec(rest());
      if (stereotype) {
        const kind = Object.hasOwn(PSEUDO, stereotype[1]) ? PSEUDO[stereotype[1]] : null;
        if (!kind || label !== null) fail('a pseudostate is "state id <<choice>>", "<<fork>>" or "<<join>>"');
        take(/^<<[^<>]*>>/);
        if (pos < end) fail(`unexpected "${rest()}"`);
        const n = mention(id, at, kind);
        if (described.has(id) || composites.has(id) || (n.kind !== 'state' && n.kind !== kind)) {
          fail(`"${id}" has a description, members or another kind already`, at);
        }
        n.kind = kind;
        n.label = '';
        continue;
      }
      const opens = take(/^\{/) !== null;
      if (pos < end) fail(`expected "{", "<<choice>>" or the end of the line, found "${rest()}"`);
      let n = nodes.get(id);
      if (opens) {
        if (composites.has(id)) fail(`the composite state "${id}" is already declared`, at);
        if (n && n.kind !== 'state') fail(`"${id}" is a ${n.kind}: it cannot be a composite state`, at);
        // The block says where the composite sits, so it moves there from an outer mention.
        const here = scope();
        if (n) {
          if (holds(id, here.comp)) fail(`"${id}" cannot be inside itself`, at);
          const was = home.get(id);
          if (was.comp !== null && (was.comp === here.comp ? was.region !== here.region : !holds(was.comp, here.comp))) fail(`the state "${id}" is in two places`, at);
          home.set(id, here);
        }
      }
      n = mention(id, at);
      if (label !== null) describe(n, label, start);
      if (opens) {
        composites.set(id, {regions: 1, direction: null, line: index + 1, column: start + 1});
        stack.push({id, region: 1, filled: false});
      }
      continue;
    }

    // `id`, `id : description` or a transition.
    const endpoint = () => {
      const at = pos;
      const m = take(/^\[\*\]/) ?? take(ID);
      if (!m) fail(pos >= end ? 'a state is missing' : `a state is missing: "${rest()}" is no state id and not "[*]"`);
      if (rest().startsWith(':::')) fail('class shorthand ":::" is not supported');
      return {name: m[0], at};
    };
    const resolve = ({name, at}, role) => {
      if (name !== '[*]') return mention(name, at);
      const {comp, region} = scope();
      return mention(`${comp ?? ''}${region > 1 ? `.${region}` : ''}.${role}`, at, role);
    };
    const from = endpoint();
    if (!take(/^-->/)) {
      if (from.name === '[*]') fail('expected "-->" after "[*]"');
      const n = resolve(from);
      if (take(/^:/)) describe(n, rest(), start);
      else if (pos < end) fail(`expected "-->", ":" or the end of the line, found "${rest()}"`);
      continue;
    }
    const to = endpoint();
    let label = null;
    if (take(/^:/)) {
      label = rest();
      if (label === '') fail('the text after ":" is empty');
    } else if (pos < end) fail(`unexpected "${rest()}" after the transition`);
    const source = resolve(from, 'initial').id;
    const target = resolve(to, 'final').id;
    const key = `${source}>${target}`;
    const k = (seen.get(key) ?? 0) + 1;
    seen.set(key, k);
    const id = k === 1 ? key : `${key}#${k}`;
    edges.push({id, kind: 'transition', source, target});
    crossing.push({source, target, line: index + 1, column: start + 1});
    if (label !== null) edgeTexts[id] = label;
  }
  if (!header) throw new ParseError('the diagram is empty: it starts with "stateDiagram-v2"', 1, 1);
  if (stack.length) {
    const open = composites.get(stack.at(-1).id);
    throw new ParseError(`the composite state "${stack.at(-1).id}" is never closed: add "}"`, open.line, open.column);
  }
  // Mermaid draws no transition between the insides of two composite states.
  for (const {source, target, line, column} of crossing) {
    const a = home.get(source).comp;
    const b = home.get(target).comp;
    if (a !== null && b !== null && !holds(a, b) && !holds(b, a)) {
      throw new ParseError(`a transition between states inside different composite states is not supported ("${source}" and "${target}")`, line, column);
    }
  }

  // Containers: the composite, or its region where it has several.
  const containerDirections = {};
  const out = [];
  const children = new Map();
  for (const n of nodes.values()) {
    const {comp, region} = home.get(n.id);
    n.parentId = comp !== null && composites.get(comp).regions > 1 ? `${comp}.${region}` : comp;
    if (!children.has(n.parentId)) children.set(n.parentId, []);
    children.get(n.parentId).push(n);
  }
  // In order of first mention, the regions of a composite after it.
  for (const n of nodes.values()) {
    out.push(n);
    const c = composites.get(n.id);
    if (!c) continue;
    if (c.direction) containerDirections[n.id] = c.direction;
    if (c.regions === 1) continue;
    for (let r = 1; r <= c.regions; r++) {
      const id = `${n.id}.${r}`;
      out.push({id, kind: 'region', label: '', parentId: n.id});
      if (c.direction) containerDirections[id] = c.direction;
    }
  }
  const graph = {defaultDirection: direction ?? 'tb', nodes: out, edges};
  if (Object.keys(containerDirections).length) graph.containerDirections = containerDirections;
  return {graph, edgeTexts};
}
