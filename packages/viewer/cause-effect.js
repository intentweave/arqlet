// Provisional (#1006, part a): cause-effect graphs and their decision table, in the viewer only. The engine lays the graph out as
// an ordinary layered graph (direction `lr`, `layerHints` first for the causes and last for the effects); what follows is
// drawing: constraint brackets laid over the finished scene, a decision table as data and as DOM, and the looks of a combination's
// path. Evaluation (which combination triggers which effect, gaps, conflicts) is the host's: a table comes in, nothing is computed.
import {findingsOverlay} from './findings.js';

/** The node kinds of a cause-effect graph (the `causeEffect` preset styles them): `cause`, `gate` (label `AND`, `OR` or `NOT`, shape `circle`) and `effect`. */
export const CAUSE_EFFECT_KINDS = Object.freeze({cause: 'cause', gate: 'gate', effect: 'effect'});

/**
 * The options that put causes in the first layer and effects in the last (`layerHints`), for the nodes of `graph` of those kinds.
 * With `options.orderBy` (a field name: `node[field]`, else `node.properties[field]`) the causes also stand top to bottom in the order of that
 * field, and the effects likewise (`orderHints`: the engine's own option for an order chosen by the user; numbers by value, text by `localeCompare`,
 * a node without the field last, ties in the input order). The engine alone does not keep the input order of a layer: it orders it by crossings.
 */
export function causeEffectOptions(graph, options = {}) {
  const layerHints = {}, out = {layerHints};
  for (const n of graph.nodes) if (n.kind === 'cause') layerHints[n.id] = 'first'; else if (n.kind === 'effect') layerHints[n.id] = 'last';
  if (options.orderBy === undefined) return out;
  const field = options.orderBy, value = n => n[field] ?? n.properties?.[field], none = v => v === undefined || v === null;
  const compare = (a, b) => {
    const [x, y] = [value(a), value(b)];
    if (none(x)) return none(y) ? 0 : 1;
    if (none(y)) return -1;
    return typeof x === 'number' && typeof y === 'number' ? x - y : String(x).localeCompare(String(y));
  };
  const orderHints = {};
  for (const kind of ['cause', 'effect']) {
    const sorted = graph.nodes.filter(n => n.kind === kind).sort(compare);   // stable
    sorted.forEach((n, i) => { orderHints[n.id] = {after: i === 0 ? null : sorted[i - 1].id}; });
  }
  if (Object.keys(orderHints).length) out.orderHints = orderHints;
  return out;
}

/** The looks of the kinds a decision table and its graph use, for `findingsOverlay`'s `looks`: `gap` (dashed amber), `path` (the combination's elements, bright), `conflict` as in findings.js. */
export const CAUSE_EFFECT_LOOKS = Object.freeze({
  gap: Object.freeze({stroke: '#e0a030', strokeWidth: 3, width: 3, dash: '6 4', opacity: 1}),
  path: Object.freeze({stroke: '#ffc861', strokeWidth: 3, width: 3.2, opacity: 1}),
});

const LABELS = {E: 'E', I: 'I', O: 'O', R: 'R', M: 'M'};
const TRACK_GAP = 14, LABEL_HEIGHT = 18, CHAR_WIDTH = 6.6;

/**
 * Lays constraint edges over a laid-out scene. `constraints` are `{id, type: 'E'|'I'|'O'|'R'|'M', members: [node ids], text?}`:
 * exclusive, at least one, exactly one and requires between causes (drawn left of the first layer), masks between effects (right of the
 * last). Each is one dashed bracket route (`kind: 'constraint'`, from the first to the last member in vertical order, stubs to
 * the members between) and a label (`text`, else the type letter). They are not edges of the graph: the engine never sees them, so the ranks,
 * the order and the routes of the flow edges are the very same objects. A bracket runs outside the column of its members, so it meets
 * no node; nested brackets take tracks further out. Members that are not in the scene are listed in `unknown`.
 */
export function constraintEdges(scene, constraints) {
  const nodes = new Map(scene.nodes.map(n => [n.id, n])), routes = [], labels = [], unknown = [];
  const left = Math.min(...scene.nodes.map(n => n.bounds.x)), right = Math.max(...scene.nodes.map(n => n.bounds.x + n.bounds.width));
  let bounds = scene.bounds, leftTracks = 0, rightTracks = 0;
  for (const c of constraints) {
    const members = c.members.map(id => { if (!nodes.has(id)) unknown.push(id); return nodes.get(id); }).filter(Boolean);
    if (members.length < 2) continue;
    const onRight = c.type === 'M', sorted = [...members].sort((a, b) => a.bounds.y - b.bounds.y || a.id.localeCompare(b.id));
    const track = onRight ? right + TRACK_GAP * (++rightTracks) : left - TRACK_GAP * (++leftTracks);
    const at = n => ({x: onRight ? n.bounds.x + n.bounds.width : n.bounds.x, y: n.bounds.y + n.bounds.height / 2});
    const [first, last] = [sorted[0], sorted.at(-1)], [a, b] = [at(first), at(last)];
    routes.push({id: c.id, kind: 'constraint', source: first.id, target: last.id, invalid: false, weight: 1,
      points: [a, {x: track, y: a.y}, {x: track, y: b.y}, b]});
    sorted.slice(1, -1).forEach(m => routes.push({id: `${c.id}:${m.id}`, kind: 'constraint', source: m.id, target: m.id, invalid: false, weight: 1,
      points: [at(m), {x: track, y: at(m).y}]}));
    const text = c.text ?? LABELS[c.type] ?? String(c.type), width = Math.round(text.length * CHAR_WIDTH + 10), mid = (a.y + b.y) / 2;
    labels.push({id: `constraint:${c.id}`, kind: 'edge', text, bounds: {x: Math.round(track - width / 2), y: Math.round(mid - LABEL_HEIGHT / 2), width, height: LABEL_HEIGHT}});
    const [x0, x1] = [Math.min(bounds.x, track - width / 2 - 4), Math.max(bounds.x + bounds.width, track + width / 2 + 4)];
    bounds = {...bounds, x: x0, width: x1 - x0};
  }
  return {scene: routes.length ? {...scene, bounds, routes: [...scene.routes, ...routes], labels: [...(scene.labels ?? []), ...labels]} : scene, unknown};
}

/** The graph of a combination: its `path` elements (node and route ids the host found lit) laid over the scene as the `path` kind. */
export function combinationOverlay(scene, column, options = {}) {
  return findingsOverlay(scene, [{kind: 'path', elements: column?.path ?? []}], {...options, looks: {...CAUSE_EFFECT_LOOKS, ...(options.looks ?? {})}});
}

/**
 * The `onHover` of `renderDecisionTable` coupled to a drawing: a hovered column lights its `path` in `scene` (`combinationOverlay`), a hovered
 * row lights that node (`findingsOverlay`, kind `path`), and leaving calls `show(null)`. `show(overlay | null)` is the host's: it draws
 * `overlay.scene` with `overlay.style` (the sheet; `options.base` is laid under it) or, for `null`, the plain drawing. `model` is `decisionTable`'s.
 */
export function hoverCoupling(scene, model, show, options = {}) {
  return hover => {
    const column = hover?.column === undefined ? undefined : model.columns.find(c => c.id === hover.column);
    if (column) return show(combinationOverlay(scene, column, options));
    if (hover?.row !== undefined) return show(combinationOverlay(scene, {path: [hover.row]}, options));
    return show(null);
  };
}

const CAUSE_TEXT = new Map([[true, 'T'], [false, 'F'], [null, '-'], [undefined, '-']]);
const EFFECT_TEXT = new Map([[true, 'X'], [false, '0'], [null, ''], [undefined, ''], ['both', 'X/0']]);

/**
 * The decision table as data. `table` is the host's: `{causes: [{id, label?}], effects: [{id, label?}], columns: [{id, causes: {C1: true|false|null}, effects: {E1: true|false|'both'|null}, path?: [ids]}]}`
 * (a cause is true, false or any, an effect set, not set, set both ways, or untouched). `findings` are the overlay's `{kind, elements, text?}`
 * with column ids, row ids (cause or effect ids) and `column/row` cell ids as elements, kinds `gap` and `conflict` (or any). Returns
 * `{rows: [{id, label, group: 'cause'|'effect', kinds}], columns: [{id, kinds, text}], cells: [[{text, value, kinds}]]}`, cells by row then column.
 * Nothing is derived: a column is a gap or a conflict only because a finding says so.
 */
export function decisionTable(table, findings = []) {
  const kindsOf = id => [...new Set(findings.filter(f => (f.elements ?? []).includes(id)).map(f => f.kind))];
  const textOf = id => findings.find(f => (f.elements ?? []).includes(id) && f.text)?.text;
  const rows = [...table.causes.map(r => ({...r, group: 'cause'})), ...table.effects.map(r => ({...r, group: 'effect'}))]
    .map(r => ({id: r.id, label: r.label ?? r.id, group: r.group, kinds: kindsOf(r.id)}));
  const columns = table.columns.map(c => ({id: c.id, kinds: kindsOf(c.id), text: textOf(c.id), path: c.path ?? []}));
  const cells = rows.map(r => table.columns.map(c => {
    const value = (r.group === 'cause' ? c.causes : c.effects)?.[r.id], map = r.group === 'cause' ? CAUSE_TEXT : EFFECT_TEXT;
    return {text: map.get(value) ?? String(value), value: value ?? null, kinds: [...new Set([...kindsOf(`${c.id}/${r.id}`), ...kindsOf(c.id)])]};
  }));
  return {rows, columns, cells};
}

const TINT = {conflict: '#5b2327', gap: '#4d3b12'};

/**
 * Draws a model of `decisionTable` into `host` as a table (`options.document`, default the global one). A column header or a row header
 * under the pointer or focus calls `options.onHover({column})` or `{row}` (and `null` on leaving), which is how a host lights the
 * path of a combination (`combinationOverlay`) or the row of a node. Returns `{highlight({row?, column?})}`, which marks that row and
 * column with `data-lit`. Cells of a finding kind carry `data-kind` and a tint.
 */
export function renderDecisionTable(host, model, options = {}) {
  const doc = options.document ?? globalThis.document, onHover = options.onHover ?? (() => {});
  const el = (tag, attrs = {}, text) => { const e = doc.createElement(tag); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v); if (text !== undefined) e.textContent = text; return e; };
  const table = el('table', {class: 'lw-decision-table'}), head = el('tr'), lit = [];
  head.append(el('th', {scope: 'col'}, ''));
  const tint = kinds => { const k = kinds.find(x => TINT[x]); return k ? {'data-kind': kinds.join(' '), style: `background:${TINT[k]}`} : kinds.length ? {'data-kind': kinds.join(' ')} : {}; };
  for (const c of model.columns) {
    const th = el('th', {scope: 'col', 'data-column': c.id, tabindex: '0', ...tint(c.kinds), ...(c.text ? {title: c.text} : {})}, c.id);
    th.onmouseenter = th.onfocus = () => onHover({column: c.id}); th.onmouseleave = th.onblur = () => onHover(null);
    head.append(th); lit.push(th);
  }
  table.append(head);
  model.rows.forEach((r, i) => {
    const tr = el('tr', {'data-row': r.id, 'data-group': r.group}), th = el('th', {scope: 'row', tabindex: '0', ...tint(r.kinds)}, r.label);
    th.onmouseenter = th.onfocus = () => onHover({row: r.id}); th.onmouseleave = th.onblur = () => onHover(null);
    tr.append(th);
    model.cells[i].forEach((cell, j) => { const td = el('td', {'data-column': model.columns[j].id, ...tint(cell.kinds)}, cell.text); tr.append(td); lit.push(td); });
    table.append(tr); lit.push(tr);
  });
  host.replaceChildren(table);
  return {highlight({row, column} = {}) {
    for (const e of lit) { const on = (row !== undefined && e.getAttribute('data-row') === row) || (column !== undefined && e.getAttribute('data-column') === column); if (on) e.setAttribute('data-lit', 'true'); else e.removeAttribute?.('data-lit'); }
  }};
}
