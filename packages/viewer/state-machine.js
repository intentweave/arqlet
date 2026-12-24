// Provisional (#1007, part a): state machines (statecharts) with SysML v2 names (`state`, owned entry, do and exit actions,
// transitions with trigger, guard and effect; initial and final nodes, fork, join, decision and merge). The engine sees an
// ordinary graph: states are leaves or containers, regions are lane containers (`swimlanes`), pseudostates are small nodes with a
// shape, entry/do/exit are the rows of a state (a composite state shows them under its title), a transition's text is its edge label. This module only derives the options
// (sizes, rows, labels, lanes, `markBackEdges`) from the graph and a model of the texts; ADR 0061 (notation profiles) will
// express the same data as the profile `state-machine`. Nothing is evaluated: no state is executed, no coverage is computed.

/** The node kinds of a state machine (the `stateMachine` preset styles them). `region` containers are the lanes of an orthogonal state. */
export const STATE_MACHINE_KINDS = Object.freeze({
  state: 'state', region: 'region', initial: 'initial', final: 'final', decision: 'decision', merge: 'merge',
  fork: 'fork', join: 'join', history: 'history', deepHistory: 'deepHistory',
});

const DIAMOND = [[0.5, 0], [1, 0.5], [0.5, 1], [0, 0.5]];
const PSEUDO = {
  initial: {shape: 'circle', size: [16, 16]},
  final: {shape: 'circle', size: [24, 24]},
  decision: {shape: 'polygon', points: DIAMOND, size: [28, 28]},
  merge: {shape: 'polygon', points: DIAMOND, size: [28, 28]},
  fork: {shape: 'rect', size: [8, 48]},
  join: {shape: 'rect', size: [8, 48]},
  history: {shape: 'circle', size: [26, 26]},
  deepHistory: {shape: 'circle', size: [30, 30]},
};

/** The shape fields (`shape`, `points` for a diamond) and the size `{width, height}` of a pseudostate kind, or `null` for any other kind. A fork or join is a bar across the flow of `lr`; with `tb` pass `{direction: 'tb'}` for the bar lying across it. */
export function pseudostate(kind, {direction = 'lr'} = {}) {
  const p = PSEUDO[kind];
  if (!p) return null;
  const bar = kind === 'fork' || kind === 'join';
  const [w, h] = bar && direction === 'tb' ? [p.size[1], p.size[0]] : p.size;
  return {shape: p.shape, ...(p.points ? {points: p.points.map(q => [...q])} : {}), size: {width: w, height: h}};
}

/** A transition's text: `trigger [guard] / effect`, each part when given; `''` when none is. */
export function transitionLabel(t = {}) {
  return [t.trigger, t.guard ? `[${t.guard}]` : '', t.effect ? `/ ${t.effect}` : ''].filter(Boolean).join(' ');
}

const CHAR_WIDTH = 6.6, LINE_HEIGHT = 18;
const textBox = text => ({width: Math.ceil(Math.max(...text.split('\n').map(l => l.length)) * CHAR_WIDTH) + 10, height: LINE_HEIGHT * text.split('\n').length});

/**
 * The rows of a state: its `entry`, `do` and `exit` actions, in that order, as `entry / action` (one row each, titled by the keyword; a compartment may list several actions, `['a', 'b']`: the rows `entry` and `entry.2`).
 * Each row names its compartment (`compartment`, #1150), so a host can fold it with `measure` `foldCompartments`. Only the compartments: the viewer draws the first row of a box as its title, so `stateMachineOptions` prepends the state's name
 * as a `title` row.
 */
export function stateRows(actions = {}, measure = textBox) {
  return ['entry', 'do', 'exit'].flatMap(k => [actions[k] ?? []].flat().filter(Boolean).map((action, i) => {
    const label = `${k} / ${action}`;
    return {id: i ? `${k}.${i + 1}` : k, label, compartment: k, ...measure(label)};
  }));
}

/**
 * The options of a state machine for `graph` and its `model`: `{states: {id: {entry?, do?, exit?}}, transitions: {id: {trigger?, guard?, effect?}}}`.
 * Pseudostates get their size, a state with actions its rows (a leaf: its name as the first row `title`, then entry, do, exit; a container: entry, do, exit under its title), a plain leaf state its
 * size from its name, a transition its label; an initial node is put in the first layer and a final one in the last (`layerHints`); `region` containers are the lanes (`swimlanes`), `labelRoom` widens a channel for the labels of its transitions and `markBackEdges` marks the transitions
 * against the flow. `measure(text)` gives `{width, height}` of a text (default: a character-width estimate; a host measures its font).
 * Returns the options object a host sends with the import; the graph is not changed.
 */
export function stateMachineOptions(graph, model = {}, {measure = textBox, direction = graph.defaultDirection ?? 'lr'} = {}) {
  const nodeSizes = {}, nodeRows = {}, edgeLabels = {}, layerHints = {};
  const containers = new Set(graph.nodes.map(n => n.parentId).filter(Boolean));
  for (const n of graph.nodes) {
    const p = pseudostate(n.kind, {direction});
    if (p) { nodeSizes[n.id] = p.size; if (n.kind === 'initial') layerHints[n.id] = 'first'; else if (n.kind === 'final') layerHints[n.id] = 'last'; continue; }
    if (n.kind !== 'state') continue;
    const rows = stateRows(model.states?.[n.id], measure), t = measure(n.label);
    if (containers.has(n.id)) { if (rows.length) nodeRows[n.id] = rows; continue; }
    if (rows.length) nodeRows[n.id] = [{id: 'title', label: n.label, width: Math.max(80, t.width + 20), height: Math.max(40, t.height)}, ...rows];
    else nodeSizes[n.id] = {width: Math.max(80, t.width + 20), height: 40};
  }
  for (const e of graph.edges) {
    const text = transitionLabel(model.transitions?.[e.id]);
    if (text) edgeLabels[e.id] = {text, ...measure(text)};
  }
  const regions = graph.nodes.some(n => n.kind === 'region');
  return {markBackEdges: true, labelRoom: true, layerHints, ...(regions ? {swimlanes: {kinds: ['region']}} : {}), nodeSizes, nodeRows, edgeLabels};
}
