// A small parser for a subset of Mermaid `flowchart` syntax, written for the demo's try-it page (#986) and part of the format
// adapter since #1183 (see README.md). It is pure (no DOM, no
// engine) and turns text into the engine's graph form; nothing outside the subset is guessed at: every unsupported construct is an
// error with its line and column (both counted from 1). Provisional (ADR 0047).
//
// Supported: `flowchart`/`graph` with `TB`, `TD`, `BT`, `LR` or `RL`; nodes `A`, `A[text]`, `A(text)`, `A([text])`, `A[[text]]`,
// `A[(text)]`, `A((text))`, `A(((text)))`, `A>text]`, `A{text}`, `A{{text}}`, `A[/text/]`, `A[\text\]`, `A[/text\]`, `A[\text/]`,
// text bare or in double quotes; edges `-->`, `---`, `-.->`, `-.-`, `==>`, `===` (longer runs of the same character are the same
// edge), with text as `-- text -->`, `-. text .->`, `== text ==>` or `-->|text|`; chains; `&` on either side of an edge; `;` between
// statements; `subgraph id [title]` (or `subgraph title`) ... `end`, nested, with `direction` inside; `%%` comment lines.
// What the engine's graph form gets: a node `{id, kind, label, parentId, shape?, points?}` (kind `node`, or `group` for a subgraph);
// an edge `{id, kind, source, target}` (kind `arrow`, `open`, `dotted`, `dotted-open`, `thick` or `thick-open`); the text of an
// edge is returned beside the graph, as `edgeLabels` (the engine takes it as an option).

import {ParseError} from './error.js';

export {ParseError};

const DIRECTIONS = {TB: 'tb', TD: 'tb', BT: 'bt', LR: 'lr', RL: 'rl'};
// Not supported, named so that the error says what the construct is.
const UNSUPPORTED_WORDS = {classDef: 'styling with classDef', class: 'styling with class', style: 'styling with style', linkStyle: 'styling with linkStyle',
  click: 'click events', accTitle: 'accessibility titles', accDescr: 'accessibility descriptions'};
const DIAMOND = [[0.5, 0], [1, 0.5], [0.5, 1], [0, 0.5]];
const HEXAGON = [[0.2, 0], [0.8, 0], [1, 0.5], [0.8, 1], [0.2, 1], [0, 0.5]];
const SLANT_RIGHT = [[0.2, 0], [1, 0], [0.8, 1], [0, 1]];
const SLANT_LEFT = [[0, 0], [0.8, 0], [1, 1], [0.2, 1]];

// Openers, longest first: [opener, closers, shape].
const OPENERS = [
  ['(((', [')))'], {shape: 'circle'}],
  ['[[', [']]'], {}],
  ['[(', [')]'], {}],
  ['([', ['])'], {}],
  ['((', ['))'], {shape: 'circle'}],
  ['{{', ['}}'], {shape: 'polygon', points: HEXAGON}],
  ['[/', ['/]', '\\]'], null], // decided by the closer: a parallelogram or a trapezoid (a box)
  ['[\\', ['\\]', '/]'], null],
  ['[', [']'], {}],
  ['(', [')'], {}],
  ['{', ['}'], {shape: 'polygon', points: DIAMOND}],
  ['>', [']'], {}],
];

const isIdChar = c => /[\p{L}\p{N}_]/u.test(c);

/**
 * Parses `text`. Returns `{graph, edgeLabels, direction}`: `graph` in the engine's form (with `defaultDirection` and, for
 * subgraphs that say `direction`, `containerDirections`), `edgeLabels` as an object (edge id to text), `direction` the header's
 * (`tb`, `bt`, `lr` or `rl`). Throws a `ParseError`.
 */
export function parseFlowchart(text) {
  const lines = String(text).replace(/\r\n?/g, '\n').split('\n');
  const nodes = new Map(); // id -> node, in order of first mention
  const edges = [];
  const edgeLabels = {};
  const seen = new Map(); // "source>target" -> how many edges so far
  const containerDirections = {};
  const stack = []; // the open subgraphs: {id, line, column}
  let direction = null;
  let header = false;

  const node = (id, at) => {
    let n = nodes.get(id);
    if (!n) { n = {id, kind: 'node', label: id, parentId: null}; nodes.set(id, n); }
    // A node belongs to the first subgraph that mentions it; a mention outside any subgraph does not move it.
    if (stack.length && n.parentId === null && n.kind !== 'group' && id !== stack.at(-1).id) n.parentId = stack.at(-1).id;
    return n;
  };

  for (let index = 0; index < lines.length; index++) {
    const line = lines[index];
    const lineNo = index + 1;
    const fail = (message, at) => { throw new ParseError(message, lineNo, at + 1); };
    // `;` separates statements outside brackets and quotes; each statement keeps its column.
    const statements = splitStatements(line);
    if (line.startsWith('%%{', statements.at(-1).end)) fail('a directive "%%{...}%%" is not supported', statements.at(-1).end);
    for (const {start, end} of statements) {
      let pos = start;
      const skip = () => { while (pos < end && /\s/.test(line[pos])) pos++; };
      skip();
      if (pos >= end) continue;
      const rest = () => line.slice(pos, end);

      if (!header) {
        const m = /^(flowchart|graph)(?:-elk)?\b/.exec(rest());
        if (!m) fail(`a diagram starts with "flowchart" or "graph" (found "${rest().split(/\s/)[0]}"); other diagram types are not supported`, pos);
        pos += m[0].length;
        skip();
        const d = /^[A-Za-z]+/.exec(rest());
        if (d) {
          if (!(d[0] in DIRECTIONS)) fail(`unknown direction "${d[0]}": use TB, TD, BT, LR or RL`, pos);
          direction = DIRECTIONS[d[0]];
          pos += d[0].length;
          skip();
        }
        if (pos < end) fail(`unexpected "${rest()}" after the direction`, pos);
        header = true;
        continue;
      }

      const word = /^[A-Za-z]+(?![\p{L}\p{N}_-])/u.exec(rest())?.[0];
      if (word === 'end' && /^end\s*$/.test(rest())) {
        if (!stack.length) fail('"end" without an open "subgraph"', pos);
        stack.pop();
        continue;
      }
      if (word === 'subgraph') {
        pos += word.length;
        skip();
        const m = /^([\p{L}\p{N}_]+)\s*(?:\[\s*("([^"]*)"|[^\]]*?)\s*\])?\s*$/u.exec(rest());
        if (!m) fail('a subgraph is "subgraph id" or "subgraph id [title]" (the id is letters, digits and underscores)', pos);
        const id = m[1];
        const title = m[3] ?? m[2] ?? id;
        const n = nodes.get(id);
        if (n && n.kind === 'group') fail(`the subgraph "${id}" is already declared`, pos);
        if (n && (n.shape || n.label !== id)) fail(`"${id}" is already a node with a text or a shape: a subgraph needs an id of its own`, pos);
        const group = n ?? {id, kind: 'group', label: id, parentId: null};
        group.kind = 'group';
        group.label = title === '' ? id : title;
        delete group.shape; delete group.points;
        if (!n) nodes.set(id, group);
        // The subgraph sits inside the open one (unless it was mentioned as a node before and already has a place).
        if (stack.length && group.parentId === null && stack.at(-1).id !== id) group.parentId = stack.at(-1).id;
        stack.push({id, line: lineNo, column: start + 1});
        continue;
      }
      if (word === 'direction') {
        pos += word.length;
        skip();
        const m = /^(TB|TD|BT|LR|RL)\s*$/.exec(rest());
        if (!stack.length) fail('"direction" belongs inside a subgraph', start);
        if (!m) fail('"direction" takes TB, TD, BT, LR or RL', pos);
        containerDirections[stack.at(-1).id] = DIRECTIONS[m[1]];
        continue;
      }
      if (word && Object.hasOwn(UNSUPPORTED_WORDS, word)) fail(`${UNSUPPORTED_WORDS[word]} is not supported`, pos);

      // A statement: group (edge group)*.
      let previous = null;
      for (;;) {
        const group = readGroup();
        if (previous) {
          for (const from of previous.nodes) for (const to of group.nodes) {
            const key = `${from.id}>${to.id}`;
            const k = seen.get(key) ?? 0;
            seen.set(key, k + 1);
            const id = k === 0 ? `${from.id}>${to.id}` : `${from.id}>${to.id}#${k + 1}`;
            edges.push({id, kind: previous.op.kind, source: from.id, target: to.id});
            if (previous.op.text) edgeLabels[id] = previous.op.text;
          }
        }
        skip();
        if (pos >= end) break;
        const op = readOperator();
        previous = {nodes: group.nodes, op};
        skip();
        if (pos >= end) fail('an edge needs a node after it', pos);
      }

      function readGroup() {
        const members = [];
        for (;;) {
          skip();
          members.push(readNode());
          skip();
          if (line[pos] === '&' && pos < end) { pos++; continue; }
          return {nodes: members};
        }
      }

      function readNode() {
        const startAt = pos;
        while (pos < end && isIdChar(line[pos])) pos++;
        if (pos === startAt) {
          fail(line[pos] === undefined || pos >= end ? 'a node is missing' : `unexpected "${line[pos]}": a node id is letters, digits and underscores`, pos);
        }
        const id = line.slice(startAt, pos);
        if (line.startsWith(':::', pos)) fail('class shorthand ":::" is not supported', pos);
        if (line[pos] === '@' && line[pos + 1] === '{') fail('the node attribute syntax "@{...}" is not supported', pos);
        let label = null;
        let look = null;
        for (const [open, closers, shape] of OPENERS) {
          if (!line.startsWith(open, pos) || pos + open.length > end) continue;
          // `>` opens a shape only straight after the id and when a `]` closes it (it is also part of the edge `-->`).
          const from = pos + open.length;
          let text, close;
          let q = from;
          while (q < end && line[q] === ' ') q++;
          if (line[q] === '"') {
            const stop = line.indexOf('"', q + 1);
            if (stop < 0 || stop >= end) fail('a quoted text is not closed', q);
            text = line.slice(q + 1, stop);
            let r = stop + 1;
            while (r < end && line[r] === ' ') r++;
            close = closers.find(c => line.startsWith(c, r));
            if (!close) fail(`expected "${closers[0]}" after the quoted text`, r);
            pos = r + close.length;
          } else {
            let best = -1;
            for (const c of closers) {
              const at = line.indexOf(c, from);
              if (at >= 0 && at < end && (best < 0 || at < best)) { best = at; close = c; }
            }
            if (best < 0) fail(`the text of "${id}${open}" is not closed: expected "${closers[0]}"`, pos);
            text = line.slice(from, best);
            pos = best + close.length;
          }
          label = text.trim().replace(/<br\s*\/?>/gi, ' ');
          look = shape ?? (open === '[/' ? (close === '/]' ? {shape: 'polygon', points: SLANT_RIGHT} : {}) : (close === '\\]' ? {shape: 'polygon', points: SLANT_LEFT} : {}));
          break;
        }
        const n = node(id, startAt);
        if (label !== null) {
          if (n.kind === 'group') fail(`"${id}" is a subgraph: its title belongs in the subgraph line`, startAt);
          if (label === '') fail(`the text of "${id}" is empty`, startAt);
          n.label = label;
          delete n.shape; delete n.points;
          Object.assign(n, look);
        }
        return n;
      }

      function readOperator() {
        const at = pos;
        const s = rest();
        // Unsupported arrow forms, named.
        if (s.startsWith('<')) fail('an arrow with a head at its start ("<-->") is not supported', pos);
        if (/^~{3,}/.test(s)) fail('an invisible link ("~~~") is not supported', pos);
        // Mermaid reads an `o` or `x` straight after a link as its end, also without a space behind it.
        if (/^(?:-{2,}|={2,}|-\.+-)[xo]/.test(s)) fail('an arrow with a cross or a circle end ("--x", "--o") is not supported', pos);
        let m;
        let kind, advance, text = null;
        if ((m = /^-{2,}>/.exec(s))) { kind = 'arrow'; advance = m[0].length; }
        else if ((m = /^-{3,}/.exec(s))) { kind = 'open'; advance = m[0].length; }
        else if ((m = /^={2,}>/.exec(s))) { kind = 'thick'; advance = m[0].length; }
        else if ((m = /^={3,}/.exec(s))) { kind = 'thick-open'; advance = m[0].length; }
        else if ((m = /^-\.+->/.exec(s))) { kind = 'dotted'; advance = m[0].length; }
        else if ((m = /^-\.+-/.exec(s))) { kind = 'dotted-open'; advance = m[0].length; }
        else if ((m = /^(--|==|-\.)\s+(?=\S)/.exec(s))) {
          // The text between the two halves: `-- text -->`, `== text ==>`, `-. text .->`.
          const dashes = m[1];
          const tail = dashes === '--' ? /\s-{2,}>|\s-{3,}/ : dashes === '==' ? /\s={2,}>|\s={3,}/ : /\s\.+->|\s\.+-/;
          const rest2 = s.slice(m[0].length - 1);
          const t = tail.exec(rest2);
          if (!t) fail(`the edge text after "${dashes}" has no closing arrow ("${dashes === '--' ? '-->' : dashes === '==' ? '==>' : '.->'}")`, pos);
          text = rest2.slice(0, t.index).trim();
          const head = t[0].trim();
          kind = dashes === '--' ? (head.endsWith('>') ? 'arrow' : 'open') : dashes === '==' ? (head.endsWith('>') ? 'thick' : 'thick-open') : (head.endsWith('>') ? 'dotted' : 'dotted-open');
          advance = m[0].length - 1 + t.index + t[0].length;
        } else {
          fail(`expected an edge ("-->", "---", "-.->", "==>") or "&" after the node, found "${s.split(/\s/)[0]}"`, pos);
        }
        if (kind.endsWith('open') && /^[xo]/.test(s.slice(advance))) fail('an arrow with a cross or a circle end ("--x", "--o") is not supported', at);
        pos += advance;
        if (text === null) {
          let r = pos;
          while (r < end && line[r] === ' ') r++;
          if (line[r] === '|') {
            let from = r + 1;
            while (line[from] === ' ') from++;
            // A quoted text may hold a bar; it ends at its closing quote and the bar after it.
            const quote = line[from] === '"' ? line.indexOf('"', from + 1) : -1;
            const stop = line.indexOf('|', quote >= 0 ? quote + 1 : r + 1);
            if (stop < 0 || stop >= end) fail('the edge text after "|" is not closed', r);
            text = line.slice(r + 1, stop).trim().replace(/^"(.*)"$/, '$1');
            pos = stop + 1;
          }
        } else {
          text = text.replace(/^"(.*)"$/, '$1');
        }
        if (text === '') text = null;
        return {kind, text, at};
      }
    }
  }
  if (!header) throw new ParseError('the diagram is empty: it starts with "flowchart TB" (or LR, BT, RL)', 1, 1);
  if (stack.length) {
    const open = stack.at(-1);
    throw new ParseError(`the subgraph "${open.id}" is never closed: add "end"`, open.line, open.column);
  }
  const graph = {defaultDirection: direction ?? 'tb', nodes: [...nodes.values()], edges};
  if (Object.keys(containerDirections).length) graph.containerDirections = containerDirections;
  return {graph, edgeLabels, direction: direction ?? 'tb'};
}

// The statements of a line: separated by `;` outside brackets and quotes. A comment (`%%` outside them) ends the line.
function splitStatements(line) {
  const out = [];
  let start = 0;
  let depth = 0;
  let quoted = false;
  for (let i = 0; i < line.length; i++) {
    const c = line[i];
    if (quoted) { if (c === '"') quoted = false; continue; }
    if (c === '"') quoted = true;
    else if (c === '[' || c === '(' || c === '{') depth++;
    else if (c === ']' || c === ')' || c === '}') depth = Math.max(0, depth - 1);
    else if (c === '%' && line[i + 1] === '%' && depth === 0) { out.push({start, end: i}); return out; }
    else if (c === ';' && depth === 0) { out.push({start, end: i}); start = i + 1; }
  }
  out.push({start, end: line.length});
  return out;
}

/**
 * The text of a graph in the engine's form, as this parser reads it back to the same graph (a round trip). It writes what the
 * subset can say (nodes, shapes `rect`, `circle` and the diamond, hexagon and parallelogram polygons, subgraphs, edge kinds, texts);
 * it throws for what it cannot: an edge text is taken from `edgeLabels`.
 */
export function writeFlowchart(graph, edgeLabels = {}) {
  const arrows = {arrow: ['-->', '--'], open: ['---', '--'], dotted: ['-.->', '-.'], 'dotted-open': ['-.-', '-.'], thick: ['==>', '=='], 'thick-open': ['===', '==']};
  const dir = {tb: 'TB', bt: 'BT', lr: 'LR', rl: 'RL'};
  const text = s => /^[^"\n]*$/.test(s) ? `"${s}"` : (() => { throw Error(`the text ${JSON.stringify(s)} cannot be written`); })();
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  const form = n => {
    const t = text(n.label);
    if (n.shape === 'circle') return `${n.id}((${t}))`;
    if (n.shape === 'polygon') {
      if (same(n.points, DIAMOND)) return `${n.id}{${t}}`;
      if (same(n.points, HEXAGON)) return `${n.id}{{${t}}}`;
      if (same(n.points, SLANT_RIGHT)) return `${n.id}[/${t}/]`;
      if (same(n.points, SLANT_LEFT)) return `${n.id}[\\${t}\\]`;
      throw Error(`the polygon of "${n.id}" cannot be written`);
    }
    return n.label === n.id ? n.id : `${n.id}[${t}]`;
  };
  const children = new Map();
  for (const n of graph.nodes) children.set(n.parentId ?? null, [...(children.get(n.parentId ?? null) ?? []), n]);
  const out = [`flowchart ${dir[graph.defaultDirection ?? 'tb']}`];
  const edgeOf = new Map();
  for (const e of graph.edges) edgeOf.set(e.source, [...(edgeOf.get(e.source) ?? []), e]);
  const writeLevel = (parent, indent) => {
    for (const n of children.get(parent) ?? []) {
      if (n.kind === 'group') {
        out.push(`${indent}subgraph ${n.id} [${text(n.label)}]`);
        if (graph.containerDirections?.[n.id]) out.push(`${indent}  direction ${dir[graph.containerDirections[n.id]]}`);
        writeLevel(n.id, `${indent}  `);
        out.push(`${indent}end`);
      } else out.push(`${indent}${form(n)}`);
    }
  };
  writeLevel(null, '  ');
  for (const e of graph.edges) {
    const [op, , ] = arrows[e.kind] ?? arrows.arrow;
    const label = edgeLabels[e.id];
    out.push(`  ${e.source} ${op}${label ? `|${label}|` : ''} ${e.target}`);
  }
  return out.join('\n') + '\n';
}
