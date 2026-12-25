// Acceptance of the Mermaid adapter (#1183, ADR 0061), written before the code: Mermaid texts with the graph expected by hand
// (ids, kinds, the direction of every edge, containers, labels), refusals with their position, and the result through
// `applyProfile` and the engine (WASM module or native `layout-command`; skipped without).
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import {readMermaid, ParseError} from './index.js';
import {PROFILES, applyProfile} from '../profiles/index.js';
import {createStyle} from '../viewer/style.js';
import {createEngine} from '../engine-client/wasm-client.js';

// [id, kind, label, parentId] and [id, kind, source, target].
const nodes = g => g.nodes.map(n => [n.id, n.kind, n.label, n.parentId]);
const edges = g => g.edges.map(e => [e.id, e.kind, e.source, e.target]);
const refused = (text, line, column, pattern) => assert.throws(() => readMermaid(text), e => {
  assert.ok(e instanceof ParseError, `${e}`);
  assert.deepEqual([e.line, e.column], [line, column], `${JSON.stringify(text)}: ${e.message}`);
  assert.match(e.detail, pattern, JSON.stringify(text));
  return true;
}, JSON.stringify(text));

const FLOW = `%% a dependency picture
flowchart LR
  subgraph core [Core]
    direction TB
    a[Parser] --> b{Valid?}
    subgraph inner
      c((Store))
    end
  end
  b -->|yes| c
  b -- no --> a
  c -.-> c
  a ==> d
  a ==> d
  d --- core
  d -.- a
  d === b
`;

test('flowchart: the graph and the texts, by hand', () => {
  const out = readMermaid(FLOW);
  assert.deepEqual([out.diagram, out.profile], ['flowchart', 'flowchart']);
  assert.equal(out.graph.defaultDirection, 'lr');
  assert.deepEqual(out.graph.containerDirections, {core: 'tb'});
  assert.deepEqual(nodes(out.graph), [
    ['core', 'group', 'Core', null], ['a', 'node', 'Parser', 'core'], ['b', 'node', 'Valid?', 'core'],
    ['inner', 'group', 'inner', 'core'], ['c', 'node', 'Store', 'inner'], ['d', 'node', 'd', null]]);
  assert.deepEqual(out.graph.nodes.map(n => n.shape), [undefined, undefined, 'polygon', undefined, 'circle', undefined]);
  assert.deepEqual(edges(out.graph), [
    ['a>b', 'arrow', 'a', 'b'], ['b>c', 'arrow', 'b', 'c'], ['b>a', 'arrow', 'b', 'a'], ['c>c', 'dotted', 'c', 'c'],
    ['a>d', 'thick', 'a', 'd'], ['a>d#2', 'thick', 'a', 'd'], ['d>core', 'open', 'd', 'core'], ['d>a', 'dotted-open', 'd', 'a'],
    ['d>b', 'thick-open', 'd', 'b']]);
  assert.deepEqual(out.model, {edges: {'b>c': {text: 'yes'}, 'b>a': {text: 'no'}}});
});

test('flowchart: the profile gives arrowheads, line styles and label boxes', () => {
  const {graph, model, profile} = readMermaid(FLOW);
  const {request, style} = applyProfile(graph, PROFILES[profile], {model});
  assert.deepEqual(Object.keys(request.options.edgeLabels), ['b>c', 'b>a']);
  assert.equal(request.options.edgeLabels['b>c'].text, 'yes');
  assert.equal(request.options.markBackEdges, true);
  const sheet = createStyle(style);
  const look = kind => { const s = sheet.edge({id: 'e', kind}); return [s.arrowHead, s.dash, s.width]; };
  const plain = sheet.edge({id: 'e', kind: 'other'});
  assert.deepEqual(look('arrow'), ['triangle', plain.dash, plain.width]);
  assert.deepEqual(look('open'), ['none', plain.dash, plain.width]);
  assert.deepEqual(look('dotted'), ['triangle', '1.5 3.5', plain.width]);
  assert.deepEqual(look('dotted-open'), ['none', '1.5 3.5', plain.width]);
  assert.deepEqual(look('thick'), ['triangle', plain.dash, 3.5]);
  assert.deepEqual(look('thick-open'), ['none', plain.dash, 3.5]);
});

const STATE = `stateDiagram-v2
  direction LR
  %% an order
  state "Waiting for payment" as Waiting
  [*] --> Waiting
  Waiting --> Waiting : remind
  Waiting --> Processing : paid [amount ok] / book %% trailing comment
  state Processing {
    direction TB
    state pick <<choice>>
    [*] --> pick
    pick --> Ship : in stock
    pick --> Wait : else
    Wait --> pick
    Ship --> [*]
  }
  Processing --> Waiting : retry
  Processing --> Waiting : retry
  Processing --> [*]
  Done : All done
  Waiting --> Done
`;

test('state diagram: the graph and the texts, by hand', () => {
  const out = readMermaid(STATE);
  assert.deepEqual([out.diagram, out.profile], ['state', 'state-machine']);
  assert.equal(out.graph.defaultDirection, 'lr');
  assert.deepEqual(out.graph.containerDirections, {Processing: 'tb'});
  assert.deepEqual(nodes(out.graph), [
    ['Waiting', 'state', 'Waiting for payment', null], ['.initial', 'initial', '', null], ['Processing', 'state', 'Processing', null],
    ['pick', 'decision', '', 'Processing'], ['Processing.initial', 'initial', '', 'Processing'], ['Ship', 'state', 'Ship', 'Processing'],
    ['Wait', 'state', 'Wait', 'Processing'], ['Processing.final', 'final', '', 'Processing'], ['.final', 'final', '', null],
    ['Done', 'state', 'All done', null]]);
  assert.deepEqual(edges(out.graph), [
    ['.initial>Waiting', 'transition', '.initial', 'Waiting'], ['Waiting>Waiting', 'transition', 'Waiting', 'Waiting'],
    ['Waiting>Processing', 'transition', 'Waiting', 'Processing'], ['Processing.initial>pick', 'transition', 'Processing.initial', 'pick'],
    ['pick>Ship', 'transition', 'pick', 'Ship'], ['pick>Wait', 'transition', 'pick', 'Wait'], ['Wait>pick', 'transition', 'Wait', 'pick'],
    ['Ship>Processing.final', 'transition', 'Ship', 'Processing.final'], ['Processing>Waiting', 'transition', 'Processing', 'Waiting'],
    ['Processing>Waiting#2', 'transition', 'Processing', 'Waiting'], ['Processing>.final', 'transition', 'Processing', '.final'],
    ['Waiting>Done', 'transition', 'Waiting', 'Done']]);
  // The text of a transition is kept whole, never split into trigger, guard and effect by guessing.
  assert.deepEqual(out.model, {transitions: {
    'Waiting>Waiting': {trigger: 'remind'}, 'Waiting>Processing': {trigger: 'paid [amount ok] / book'}, 'pick>Ship': {trigger: 'in stock'},
    'pick>Wait': {trigger: 'else'}, 'Processing>Waiting': {trigger: 'retry'}, 'Processing>Waiting#2': {trigger: 'retry'}}});
});

const REGIONS = `stateDiagram
  state split <<fork>>
  state meet <<join>>
  [*] --> split
  split --> Active
  state Active {
    direction LR
    [*] --> NumOff
    NumOff --> NumOn : press
    --
    [*] --> CapsOff
    state CapsOn
  }
  Active --> meet
  meet --> [*]
`;

test('state diagram: forks, joins and concurrent regions as containers', () => {
  const {graph} = readMermaid(REGIONS);
  assert.equal(graph.defaultDirection, 'tb');
  assert.deepEqual(graph.containerDirections, {Active: 'lr', 'Active.1': 'lr', 'Active.2': 'lr'});
  assert.deepEqual(nodes(graph), [
    ['split', 'fork', '', null], ['meet', 'join', '', null], ['.initial', 'initial', '', null], ['Active', 'state', 'Active', null],
    ['Active.1', 'region', '', 'Active'], ['Active.2', 'region', '', 'Active'], ['Active.initial', 'initial', '', 'Active.1'],
    ['NumOff', 'state', 'NumOff', 'Active.1'], ['NumOn', 'state', 'NumOn', 'Active.1'], ['Active.2.initial', 'initial', '', 'Active.2'],
    ['CapsOff', 'state', 'CapsOff', 'Active.2'], ['CapsOn', 'state', 'CapsOn', 'Active.2'], ['.final', 'final', '', null]]);
  assert.deepEqual(graph.edges.map(e => [e.source, e.target]), [
    ['.initial', 'split'], ['split', 'Active'], ['Active.initial', 'NumOff'], ['NumOff', 'NumOn'], ['Active.2.initial', 'CapsOff'],
    ['Active', 'meet'], ['meet', '.final']]);
});

test('state diagram: nested composites, cycles and forward declarations', () => {
  const {graph} = readMermaid(`stateDiagram-v2
    state A {
      state B {
        x --> y
        y --> x
        y --> out
      }
      out --> B
    }
    state x <<choice>>`);
  assert.deepEqual(nodes(graph), [['A', 'state', 'A', null], ['B', 'state', 'B', 'A'], ['x', 'decision', '', 'B'],
    ['y', 'state', 'y', 'B'], ['out', 'state', 'out', 'B']]);
  assert.equal(graph.edges.length, 4);
});

test('state diagram: a composite declared at the top stays there when an inner state points to it', () => {
  const {graph} = readMermaid('stateDiagram-v2\n state X {\n a\n }\n state Y {\n b --> X\n }');
  assert.deepEqual(nodes(graph), [['X', 'state', 'X', null], ['a', 'state', 'a', 'X'], ['Y', 'state', 'Y', null], ['b', 'state', 'b', 'Y']]);
});

test('refusals: every unsupported construct with its position, nothing dropped', () => {
  const s = body => `stateDiagram-v2\n${body}`;
  refused('', 1, 1, /empty/);
  refused('classDiagram\n  A <|-- B', 1, 1, /classDiagram.*not supported/);
  refused('%% c\n  sequenceDiagram', 2, 3, /sequenceDiagram.*not supported/);
  refused('---\ntitle: x\n---\nflowchart TB', 1, 1, /frontmatter/);
  refused('%%{init: {"theme": "dark"}}%%\nflowchart TB', 1, 1, /directive/);
  refused('flowchart TB\n  A --> B %%{init: {}}%%', 2, 11, /directive/);
  refused(s('  %%{init: {}}%%'), 2, 3, /directive/);
  refused('stateDiagram TB', 1, 14, /unexpected/);
  refused(s('  note right of A\n  end note'), 2, 3, /notes/);
  refused(s('  classDef bad fill:#f00'), 2, 3, /classDef/);
  refused(s('  class A bad'), 2, 3, /styling/);
  refused(s('  accTitle: x'), 2, 3, /accessibility/);
  refused(s('  scale 350 width'), 2, 3, /scale/);
  refused(s('  hide empty description'), 2, 3, /hide/);
  refused(s('  A:::bad --> B'), 2, 4, /:::/);
  refused(s('  state A <<history>>'), 2, 11, /<<choice>>/);
  refused(s('  state A [[fork]]'), 2, 11, /expected/);
  refused(s('  A -> B'), 2, 5, /-->/);
  refused(s('  A --> '), 2, 8, /state is missing/);
  refused(s('  A --> B C'), 2, 11, /unexpected/);
  refused(s('  A --> B :'), 2, 12, /empty/);
  refused(s('  A B'), 2, 5, /-->/);
  refused(s('  A-B --> C'), 2, 4, /-->/);
  refused(s('  [H] --> C'), 2, 3, /state is missing/);
  refused(s('  --'), 2, 3, /inside a composite/);
  refused(s('  state C {\n  --\n  a\n  }'), 3, 3, /region is empty/);
  refused(s('  state C {\n  a\n  --\n  }'), 5, 3, /region is empty/);
  refused(s('  state C {\n  a\n  --\n  a --> b\n  }'), 5, 3, /two places/);
  refused(s('  state C {\n  a\n  }\n  state D {\n  a\n  }'), 6, 3, /two places/);
  refused(s('  state C {\n  a\n  }\n  state D {\n  b\n  }\n  a --> b'), 8, 3, /different composite states/);
  refused(s('  state Y {\n  a --> X\n  }\n  state X {\n  }'), 5, 9, /two places/);
  refused(s('  }'), 2, 3, /without/);
  refused(s('  state C {'), 2, 3, /never closed/);
  refused(s('  state C {\n  }\n  state C {\n  }'), 4, 9, /already/);
  refused(s('  state C {\n  state C {\n  }\n  }'), 3, 9, /already|itself/);
  refused(s('  a : one\n  a : two'), 3, 3, /second description/);
  refused(s('  state c <<choice>>\n  c : text'), 3, 3, /no description/);
  refused(s('  state c <<choice>>\n  state c {\n  }'), 3, 9, /choice.*composite|composite/);
  refused(s('  c : text\n  state c <<fork>>'), 3, 9, /description/);
  refused(s('  direction XY'), 2, 13, /direction/);
  refused(s('  state "open as A'), 2, 9, /quoted|expected/);
  refused('flowchart TB\n  A <--> B', 2, 5, /<-->/);
  refused('flowchart TB\n  A --x B', 2, 5, /cross/);
  // Mermaid reads an `o` or `x` straight after a link as its end: never a node named "ops".
  refused('flowchart TB\n  A---ops', 2, 4, /cross or a circle/);
  refused('flowchart TB\n  A -.-ox', 2, 5, /cross or a circle/);
  refused('flowchart TB\n  A[Text]\n  subgraph A\n  end', 3, 12, /already a node/);
  refused('flowchart TB\n  subgraph s\n  end\n  s{Other}', 4, 3, /subgraph line/);
});

const wasmPath = process.env.LW_WASM ?? new URL('../../apps/playground/generated/arqlet.wasm', import.meta.url).pathname;
const native = process.env.ARQLET_LAYOUT_COMMAND ?? new URL('../../target/fast/layout-command', import.meta.url).pathname;
const engine = async () => existsSync(wasmPath) ? await createEngine(readFileSync(wasmPath)) : existsSync(native) ? r => JSON.parse(spawnSync(native, {input: JSON.stringify(r), maxBuffer: 1 << 28}).stdout.toString()) : null;

test('the engine takes what the adapter and the profile give, every edge in its direction', async t => {
  const run = await engine();
  if (!run) return t.skip('run apps/playground/build.sh or cargo build --profile fast -p arqlet-runtime --bin layout-command first');
  for (const text of [FLOW, STATE, REGIONS]) {
    const {graph, model, profile} = readMermaid(text);
    const imported = await run(applyProfile(graph, PROFILES[profile], {model}).request);
    assert.equal(imported.ok, true, imported.error);
    const out = await run({op: 'scene', snapshot: imported.snapshot});
    assert.equal(out.ok, true, out.error);
    const ends = list => list.map(e => `${e.id} ${e.source}>${e.target}`).sort();
    assert.deepEqual(ends(imported.snapshot.graph.edges), ends(graph.edges));
    // Concurrent regions are drawn as bands inside their state (`swimlanes`), everything else as boxes.
    const regions = graph.nodes.filter(n => n.kind === 'region').map(n => n.id);
    assert.deepEqual(out.scene.nodes.map(n => n.id).sort(), graph.nodes.filter(n => n.kind !== 'region').map(n => n.id).sort());
    assert.deepEqual((out.scene.membershipLanes ?? []).map(l => l.group).sort(), regions);
  }
});
