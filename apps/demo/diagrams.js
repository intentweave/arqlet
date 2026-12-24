// The diagram types of the section diagram-types (ADR 0047, #1003, #1008, #1006): what the page lays over the engine's scene. The engine lays the graph
// out as any layered graph (with the options the request names); the style preset of the viewer, the findings of the host and the constraint brackets are
// drawing only, so no box and no route moves. Pure (no DOM): the smoke test calls it with the shipped viewer. Provisional.
import {STYLE_PRESETS} from './vendor/viewer/style.js';
import {findingsOverlay} from './vendor/viewer/findings.js';
import {constraintEdges, decisionTable} from './vendor/viewer/cause-effect.js';
import {transitionLabel} from './vendor/viewer/state-machine.js';

// The presets are drawn for a dark surface (dark fills); the sheet of a light section has dark text, so the nodes they fill keep a light text in both tones.
const LIGHT_TEXT = '#f4f7fb', MARK = '#6f8aa8';
const TEXT_ON_FILL = {
  // A function that is async has a heavier, blue border (its row also says "async"); the call counts are the engine's edge labels, so the viewer's own count text goes.
  callGraph: [{selector: 'leaf[kind=asyncFunction]', style: {stroke: '#7aa7d9', strokeWidth: 3}}, {selector: 'leaf', style: {radius: 6}}, {selector: 'edge', style: {count: 'none'}}],
  ruleDependencies: [{selector: 'leaf[kind=rule]', style: {text: LIGHT_TEXT}}, {selector: 'leaf[kind=field]', style: {text: LIGHT_TEXT}}],
  causeEffect: [{selector: 'leaf[kind=cause]', style: {text: LIGHT_TEXT}}, {selector: 'leaf[kind=effect]', style: {text: LIGHT_TEXT}}],
  // The text of a state and of a history node is light on their dark fills.
  // The start and end marks and the bars are pale in the preset (for a dark surface): on a light sheet they would vanish, so they take a mid tone that shows on both.
  stateMachine: [{selector: 'leaf[kind=initial]', style: {fill: MARK, stroke: MARK}}, {selector: 'leaf[kind=fork]', style: {fill: MARK, stroke: MARK}}, {selector: 'leaf[kind=join]', style: {fill: MARK, stroke: MARK}}, {selector: 'leaf[kind=final]', style: {stroke: MARK}},
    {selector: 'leaf[kind=state]', style: {text: LIGHT_TEXT}}, {selector: 'leaf[kind=history]', style: {text: LIGHT_TEXT}}, {selector: 'leaf[kind=deepHistory]', style: {text: LIGHT_TEXT}}],
};
// The rows of a state are drawn in the theme's row colour, which is dark on a light sheet; the boxes of the state machine are dark in both tones, so their rows are light.
const ROW_ON_DARK = {stateMachine: '#c4d6e8'};
const withPreset = (sheet, preset) => ({...sheet, ...(ROW_ON_DARK[preset] ? {theme: {...sheet.theme, row: ROW_ON_DARK[preset]}} : {}), rules: [...(sheet.rules ?? []), ...STYLE_PRESETS[preset].rules, ...TEXT_ON_FILL[preset]]});
const label = (graph, id) => graph.nodes.find(n => n.id === id)?.label ?? id;
const join = list => list.length < 3 ? list.join(' and ') : `${list.slice(0, -1).join(', ')} and ${list.at(-1)}`;

/** The rows of a function of the call graph in its box (#1003): its name, its parameters with their types, and its namespace, sync or async, and the calls it receives. */
export const callRows = node => [
  {id: 'title', label: node.label},
  {id: 'params', label: `(${node.params.map(p => `${p.name}: ${p.type}`).join(', ')})`},
  {id: 'meta', label: `${node.module} · ${node.async ? 'async' : 'sync'} · ${node.calls} ${node.calls === 1 ? 'call' : 'calls'}`},
];

/** The findings of the rule graph from the answers of the two queries (rows of ids): conflicts (the attribute and the edges that write it) and rules that check nothing. */
export function ruleFindings(graph, conflictRows, uncheckedRows) {
  const conflicts = conflictRows.map(([attribute]) => {
    const writes = graph.edges.filter(e => e.kind === 'writes' && e.target === attribute);
    return {kind: 'conflict', elements: [attribute, ...writes.map(e => e.id)], text: 'two writers', detail: `${join(writes.map(e => label(graph, e.source)))} both write ${label(graph, attribute)}`};
  });
  const unchecked = uncheckedRows.map(([rule]) => ({kind: 'unchecked', elements: [rule], text: 'checks nothing', detail: `${label(graph, rule)} checks no attribute`}));
  return [...conflicts, ...unchecked];
}

const DECOR = {
  // #1003: back edges (`back: true` from the option markBackEdges) dashed, a call as wide as its count.
  callGraph({scene, sheet, graph}) {
    const back = scene.routes.filter(r => r.back), edges = Object.fromEntries(graph.edges.map(e => [e.id, e]));
    const name = r => `${r.source} to ${r.target}`;
    return {scene, sheet: withPreset(sheet, 'callGraph'), nodeCount: graph.nodes.length, preset: 'callGraph',
      summary: `Preset callGraph: ${back.length} of ${scene.routes.length} calls run against the flow and are dashed (${back.map(name).join('; ')}); the width of a call follows its count (${Math.min(...graph.edges.map(e => e.weight))} to ${Math.max(...graph.edges.map(e => e.weight))} calls).`,
      text: [...graph.nodes.map(n => `Function ${n.label}: ${callRows(n)[1].label}, ${n.module}, ${n.async ? 'async' : 'sync'}, called ${n.calls} ${n.calls === 1 ? 'time' : 'times'}.`), `Calls with counts: ${scene.routes.map(r => `${name(r)} ${edges[r.id].weight}${r.back ? ' (back)' : ''}`).join('; ')}.`]};
  },
  // #1008: the findings of the host (here two Cypher queries on the snapshot) laid over the rule dependency graph.
  ruleDependencies({scene, sheet, graph, answers, show}) {
    const findings = ruleFindings(graph, answers[show.with[0]].rows, answers[show.with[1]].rows);
    const overlay = findingsOverlay(scene, findings, {base: withPreset(sheet, 'ruleDependencies')});
    return {scene: overlay.scene, sheet: overlay.style, nodeCount: graph.nodes.length, preset: 'ruleDependencies', findings, marked: overlay.marked, unknown: overlay.unknown,
      summary: `Preset ruleDependencies and the findings overlay: ${findings.length} findings from two queries, ${[...overlay.marked].length} elements marked (${findings.map(f => f.detail).join('; ')}).`,
      text: findings.map(f => `Finding ${f.kind}: ${f.detail} (${f.elements.join(', ')}).`)};
  },
  // #1006 part a: gates, the constraint bracket over the finished scene, and the decision table the host gives.
  causeEffect({scene, sheet, graph, dataset}) {
    const {scene: shown, unknown} = constraintEdges(scene, dataset.constraints);
    const model = decisionTable(dataset.decisionTable);
    const word = v => (v === true ? 'true' : v === false ? 'false' : 'any');
    return {scene: shown, sheet: withPreset(sheet, 'causeEffect'), nodeCount: graph.nodes.length, preset: 'causeEffect', unknown, table: model,
      tableLabel: 'Decision table: one column per combination of causes, T true, F false, - any; X the effect is set, 0 it is not',
      summary: `Preset causeEffect: ${dataset.constraints.length} constraint (${dataset.constraints.map(c => c.text).join('; ')}) as a dashed bracket, and a decision table of ${model.columns.length} combinations below the drawing.`,
      text: dataset.decisionTable.columns.map(c => `Combination ${c.id}: ${Object.entries(c.causes).map(([k, v]) => `${k} ${word(v)}`).join(', ')}; effects: ${Object.entries(c.effects).map(([k, v]) => `${k} ${v ? 'set' : 'not set'}`).join(', ')}.`)};
  },
  // #1007 part a: a state machine (the options come from the viewer's state-machine.js); the preset draws the pseudostates, the rings and the back transitions.
  stateMachine({scene, sheet, graph, dataset}) {
    const model = dataset.stateMachine, node = Object.fromEntries(graph.nodes.map(n => [n.id, n]));
    const name = id => { const n = node[id], p = node[n.parentId]; return n.label || (p ? `${n.kind} node of ${p.label}` : n.kind); };
    const back = scene.routes.filter(r => r.back), regions = graph.nodes.filter(n => n.kind === 'region');
    const states = graph.nodes.filter(n => n.kind === 'state' || n.kind === 'region' || !n.label);
    // The rows as the scene has them (a folded compartment is one header row, `entry (2)`); the model's texts where the box has none.
    const shownRows = Object.fromEntries(scene.nodes.map(n => [n.id, n.rows]));
    const rows = id => shownRows[id] ? shownRows[id].filter(r => r.id !== 'title').map(r => r.label)
      : ['entry', 'do', 'exit'].flatMap(k => [model.states[id]?.[k] ?? []].flat().map(a => `${k} / ${a}`));
    const transition = r => { const t = model.transitions[r.id], text = transitionLabel(t); return `${name(r.source)} to ${name(r.target)}${text ? `: ${text}` : ''}${r.back ? ' (against the flow)' : ''}`; };
    return {scene, sheet: withPreset(sheet, 'stateMachine'), nodeCount: graph.nodes.length, preset: 'stateMachine',
      summary: `Preset stateMachine: ${graph.nodes.filter(n => n.kind === 'state').length} states, ${regions.length} parallel regions (${regions.map(n => n.label).join(' and ')}), ${scene.routes.length} transitions of which ${back.length} run against the flow and are dashed (${back.map(r => `${name(r.source)} to ${name(r.target)}`).join('; ')}).`,
      text: [...states.map(n => `${n.kind === 'region' ? 'Region' : n.kind === 'state' ? 'State' : 'Pseudostate'} ${name(n.id)}${n.parentId ? ` in ${node[n.parentId].label}` : ''}${rows(n.id).length ? `: ${rows(n.id).join(', ')}` : ''}.`),
        `Transitions: ${scene.routes.map(r => transition(r)).join('; ')}.`]};
  },
};

/** What a diagram type adds to one scene: `{scene, sheet, nodeCount, preset, summary, text, table?, tableLabel?}`; `ctx` = {scene, sheet, dataset, answers, show}. */
export function decorate(name, ctx) {
  const graph = ctx.dataset.graphs[{callGraph: 'calls', ruleDependencies: 'rules', causeEffect: 'cause-effect', stateMachine: 'state-machine'}[name]];
  return DECOR[name]({...ctx, graph});
}
