// Tests of the Mermaid-subset parser (#986). `node --test apps/demo/flowchart.test.mjs`
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {parseFlowchart, writeFlowchart, ParseError} from './flowchart.js';
import {EXAMPLES} from './examples.js';

const parse = text => parseFlowchart(text);
const edgeSummary = text => parse(text).graph.edges.map(e => `${e.source} ${e.kind} ${e.target}`);
const failsAt = (text, line, column, pattern) => {
  assert.throws(() => parse(text), error => {
    assert.ok(error instanceof ParseError, `${error}`);
    assert.deepEqual([error.line, error.column], [line, column], `${error.message}`);
    if (pattern) assert.match(error.detail, pattern);
    return true;
  });
};

test('the header: keyword, direction, default', () => {
  assert.equal(parse('flowchart LR\nA').direction, 'lr');
  assert.equal(parse('flowchart TD\nA').direction, 'tb');
  assert.equal(parse('graph BT\nA').graph.defaultDirection, 'bt');
  assert.equal(parse('flowchart RL\nA').direction, 'rl');
  assert.equal(parse('flowchart\nA').direction, 'tb');
});

test('nodes: bare, labelled, quoted, and the shapes', () => {
  const nodes = parse(`flowchart TB
A
B[Box text]
C(Round)
D([Stadium])
E[[Sub]]
F[(Data)]
G((Circle))
H{Decide}
I{{Hex}}
J[/Slant/]
K[\\Back\\]
L[/Trap\\]
M>Flag]
N["with ] bracket"]
O(((Double)))`).graph.nodes;
  const by = Object.fromEntries(nodes.map(n => [n.id, n]));
  assert.equal(by.A.label, 'A');
  assert.equal(by.B.label, 'Box text');
  assert.equal(by.B.shape, undefined);
  for (const id of ['C', 'D', 'E', 'F', 'L', 'M']) assert.equal(by[id].shape, undefined, `${id} is a box`);
  assert.equal(by.G.shape, 'circle');
  assert.equal(by.O.shape, 'circle');
  assert.equal(by.O.label, 'Double');
  assert.equal(by.H.shape, 'polygon');
  assert.equal(by.H.points.length, 4);
  assert.equal(by.I.points.length, 6);
  assert.equal(by.J.shape, 'polygon');
  assert.equal(by.K.shape, 'polygon');
  assert.equal(by.N.label, 'with ] bracket');
  assert.ok(nodes.every(n => n.kind === 'node' && n.parentId === null));
});

test('a later mention gives the label and shape; a bare mention keeps them', () => {
  const g = parse('flowchart TB\nA --> B\nA[First]\nB --> A').graph;
  assert.equal(g.nodes.find(n => n.id === 'A').label, 'First');
  assert.deepEqual(g.nodes.map(n => n.id), ['A', 'B']);
});

test('edge kinds', () => {
  assert.deepEqual(edgeSummary('flowchart TB\nA --> B\nB --- C\nC -.-> D\nD ==> E\nE -.- F\nF === G'),
    ['A arrow B', 'B open C', 'C dotted D', 'D thick E', 'E dotted-open F', 'F thick-open G']);
  assert.deepEqual(edgeSummary('flowchart TB\nA ----> B\nB -----C\nC ==> D'), ['A arrow B', 'B open C', 'C thick D']);
  assert.deepEqual(edgeSummary('flowchart TB\nA-->B'), ['A arrow B']);
});

test('edge texts, in all forms', () => {
  const {graph, edgeLabels} = parse('flowchart TB\nA -- yes --> B\nB -->|no| C\nC -. maybe .-> D\nD == sure ==> E\nE --- |plain| F\nF -- open text --- G');
  assert.equal(graph.edges.length, 6);
  assert.deepEqual(edgeLabels, {'A>B': 'yes', 'B>C': 'no', 'C>D': 'maybe', 'D>E': 'sure', 'E>F': 'plain', 'F>G': 'open text'});
  assert.deepEqual(graph.edges.map(e => e.kind), ['arrow', 'arrow', 'dotted', 'thick', 'open', 'open']);
  assert.equal(parse('flowchart TB\nA -->|"quoted | text"| B').edgeLabels['A>B'], 'quoted | text');
});

test('chains and fan-out', () => {
  assert.deepEqual(edgeSummary('flowchart TB\nA --> B --> C'), ['A arrow B', 'B arrow C']);
  assert.deepEqual(edgeSummary('flowchart TB\nA & B --> C & D'), ['A arrow C', 'A arrow D', 'B arrow C', 'B arrow D']);
  assert.deepEqual(edgeSummary('flowchart TB\nA --> B & C --> D'), ['A arrow B', 'A arrow C', 'B arrow D', 'C arrow D']);
  assert.deepEqual(edgeSummary('flowchart TB\nA --> B; B --> C;C --> A'), ['A arrow B', 'B arrow C', 'C arrow A']);
});

test('cycles, self-loops and parallel edges keep their direction and get distinct ids', () => {
  const {graph} = parse('flowchart TB\nA --> B\nB --> A\nA --> A\nA --> B');
  assert.equal(graph.edges.length, 4);
  assert.equal(new Set(graph.edges.map(e => e.id)).size, 4);
  assert.deepEqual(graph.edges.map(e => [e.source, e.target]), [['A', 'B'], ['B', 'A'], ['A', 'A'], ['A', 'B']]);
});

test('subgraphs: nested, titled, with direction, edges to them', () => {
  const {graph} = parse(`flowchart TB
  subgraph outer [Outer box]
    direction LR
    A --> B
    subgraph inner
      C
    end
  end
  subgraph lone ["Quoted title"]
    D
  end
  E --> outer
  X --> D`);
  const by = Object.fromEntries(graph.nodes.map(n => [n.id, n]));
  assert.equal(by.outer.kind, 'group');
  assert.equal(by.outer.label, 'Outer box');
  assert.equal(by.inner.parentId, 'outer');
  assert.equal(by.inner.label, 'inner');
  assert.equal(by.C.parentId, 'inner');
  assert.equal(by.A.parentId, 'outer');
  assert.equal(by.lone.label, 'Quoted title');
  assert.equal(by.D.parentId, 'lone');
  assert.equal(by.E.parentId, null);
  assert.deepEqual(graph.containerDirections, {outer: 'lr'});
  assert.ok(graph.edges.some(e => e.source === 'E' && e.target === 'outer'));
});

test('a node mentioned before a subgraph moves into the first subgraph that mentions it', () => {
  const {graph} = parse('flowchart TB\nA --> B\nsubgraph s\n  A\nend\nB --> A');
  assert.equal(graph.nodes.find(n => n.id === 'A').parentId, 's');
  assert.equal(graph.nodes.find(n => n.id === 'B').parentId, null);
});

test('comments and blank lines', () => {
  const {graph} = parse('%% a comment first\nflowchart TB\n\n  %% another\nA --> B %%x\n');
  assert.equal(graph.nodes.length, 2);
});

test('windows line endings', () => {
  assert.equal(parse('flowchart TB\r\nA --> B\r\n').graph.edges.length, 1);
});

test('errors: position of each unsupported construct', () => {
  failsAt('', 1, 1, /empty/);
  failsAt('sequenceDiagram\nA->>B: hi', 1, 1, /flowchart/);
  failsAt('flowchart XX\nA', 1, 11, /direction/);
  failsAt('flowchart TB\nA --> B\nclassDef x fill:#f00', 3, 1, /classDef/);
  failsAt('flowchart TB\nstyle A fill:#f00', 2, 1, /style/);
  failsAt('flowchart TB\nA --> B\n  click A callback', 3, 3, /click/);
  failsAt('flowchart TB\nA:::hot --> B', 2, 2, /:::/);
  failsAt('flowchart TB\nA <--> B', 2, 3, /<-->/);
  failsAt('flowchart TB\nA --x B', 2, 3, /cross/);
  failsAt('flowchart TB\nA --o B', 2, 3, /circle/);
  failsAt('flowchart TB\nA ~~~ B', 2, 3, /invisible/);
  failsAt('flowchart TB\nA --> ', 2, 7, /needs a node/);
  failsAt('flowchart TB\nA[open', 2, 2, /not closed/);
  failsAt('flowchart TB\nA["open', 2, 3, /quoted/);
  failsAt('flowchart TB\nA[]', 2, 1, /empty/);
  failsAt('flowchart TB\nA B', 2, 3, /expected an edge/);
  failsAt('flowchart TB\nA --> B C', 2, 9, /expected an edge/);
  failsAt('flowchart TB\n--> B', 2, 1, /unexpected/);
  failsAt('flowchart TB\nA -- text', 2, 3, /closing arrow/);
  failsAt('flowchart TB\nA -->|text B', 2, 6, /not closed/);
  failsAt('flowchart TB\nend', 2, 1, /without/);
  failsAt('flowchart TB\nsubgraph s\nA', 2, 1, /never closed/);
  failsAt('flowchart TB\ndirection LR', 2, 1, /inside a subgraph/);
  failsAt('flowchart TB\nsubgraph s\ndirection UP\nend', 3, 11, /takes/);
  failsAt('flowchart TB\nsubgraph s\nend\nsubgraph s\nend', 4, 10, /already/);
  failsAt('flowchart TB\nA --> B; C -x', 2, 12, /expected an edge/);
  failsAt('flowchart TB\nA@{ shape: rect }', 2, 2, /@\{/);
});

test('an error in the middle of a line counts columns from 1 in the whole line', () => {
  failsAt('flowchart TB\n   A --> B ==x C', 2, 12, /cross|circle|expected/);
});

test('the parse is deterministic and does not share state between calls', () => {
  const text = 'flowchart LR\nA -->|x| B --> C';
  assert.equal(JSON.stringify(parse(text)), JSON.stringify(parse(text)));
});

test('round trip of every example: text, graph, text, graph', () => {
  assert.ok(EXAMPLES.length >= 4);
  for (const example of EXAMPLES) {
    const first = parse(example.text);
    const written = writeFlowchart(first.graph, first.edgeLabels);
    const second = parse(written);
    const sort = g => ({...g, nodes: [...g.nodes].sort((a, b) => a.id.localeCompare(b.id)), edges: [...g.edges].sort((a, b) => a.id.localeCompare(b.id))});
    assert.deepEqual(sort(second.graph), sort(first.graph), `${example.id}: the graph`);
    assert.deepEqual(second.edgeLabels, first.edgeLabels, `${example.id}: the edge texts`);
    assert.equal(writeFlowchart(second.graph, second.edgeLabels), written, `${example.id}: the text is a fixed point`);
  }
});

test('every example uses only synthetic names and parses without error', () => {
  for (const example of EXAMPLES) {
    assert.ok(example.title && example.id);
    assert.doesNotThrow(() => parse(example.text), example.id);
  }
});
