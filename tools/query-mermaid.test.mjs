// node --test tools/query-mermaid.test.mjs
// #1185, form 1: the text of `format: "mermaid"` read back with the Mermaid reader of #1183 (packages/mermaid) and compared
// with the query's rows and the graph, over the fixtures of examples/cypher and over random graphs with hostile texts. It
// needs the query-only module (as tools/query-wasm.test.mjs); without the build the tests are skipped.
import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import test from 'node:test';
import {readMermaid} from '../packages/mermaid/index.js';
import {createQueryEngine} from '../packages/query/index.js';

const root = new URL('../', import.meta.url);
const wasmFile = new URL(process.env.ARQLET_QUERY_WASM ?? 'target/wasm32-unknown-unknown/release/arqlet_query_wasm.wasm', root);
const skip = !existsSync(wasmFile) && 'the query module is not built';
const read = path => readFileSync(new URL(path, root), 'utf8');

// The zero-width spaces that break `$$`, `\n` and icons are left out on both sides.
const plain = text => text.replaceAll('\u200b', '');
const decode = text => plain(text.replace(/#(\d+);/g, (_, code) => String.fromCodePoint(Number(code))));
// The only forms of a line: a box, a relationship, the box of a cut. Nothing from the data can add another.
const LINE = /^(flowchart LR|  n\d+\["(?:[^"<>%|`\\{}$\n]|<br\/>)*"\]|  n\d+ -->(\|"[^"<>%|`\\{}$\n]*"\|)? n\d+|  cut\["[^"\n]*"\])$/;

/** The ids of the nodes and relationships the rows hold, a relationship bringing its two ends. */
function elements(rows, edgesById) {
  const nodes = new Set();
  const edges = new Set();
  const edge = id => { edges.add(id); nodes.add(edgesById.get(id).source); nodes.add(edgesById.get(id).target); };
  const walk = value => {
    if (Array.isArray(value)) value.forEach(walk);
    else if (value && typeof value === 'object') {
      if ('node' in value) nodes.add(value.node);
      else if ('edge' in value) edge(value.edge);
      else if ('path' in value) walk([value.path.nodes, value.path.relationships]);
      else Object.values(value.map).forEach(walk);
    }
  };
  walk(rows);
  return {nodes, edges};
}

/** Reads the text of `answer` back and compares it with the rows and the graph. Returns what was read. */
function check(answer, graph, where) {
  const {mermaid} = answer;
  for (const line of mermaid.text.trimEnd().split('\n')) assert.match(line, LINE, where);
  const nodesById = new Map(graph.nodes.map(n => [n.id, n]));
  const edgesById = new Map(graph.edges.map(e => [e.id, e]));
  const read = readMermaid(mermaid.text);
  const boxes = read.graph.nodes.filter(n => n.id !== 'cut');
  assert.deepEqual(boxes.map(n => n.id), Object.keys(mermaid.nodes).sort((a, b) => a.slice(1) - b.slice(1)), where);
  for (const box of boxes) {
    const id = mermaid.nodes[box.id];
    const {label} = nodesById.get(id);
    // The reader reads the `<br/>` between label and id as a space.
    assert.equal(decode(box.label), plain(label && label !== id ? `${label} ${id}` : id), where);
    assert.equal(box.kind, 'node', where);
  }
  assert.equal(read.graph.edges.length, mermaid.edges.length, where);
  read.graph.edges.forEach((drawn, i) => {
    const edge = edgesById.get(mermaid.edges[i]);
    assert.deepEqual([mermaid.nodes[drawn.source], mermaid.nodes[drawn.target]], [edge.source, edge.target], `${where}: ${edge.id}`);
    assert.equal(decode(read.model.edges[drawn.id]?.text ?? ''), plain(edge.kind), `${where}: ${edge.id}`);
  });
  const expected = elements(answer.rows, edgesById);
  assert.deepEqual(mermaid.total, {nodes: expected.nodes.size, edges: expected.edges.size}, where);
  assert.deepEqual(mermaid.shown, {nodes: boxes.length, edges: mermaid.edges.length}, where);
  assert.equal(new Set(mermaid.edges).size, mermaid.edges.length, where);
  for (const id of Object.values(mermaid.nodes)) assert.ok(expected.nodes.has(id), where);
  for (const id of mermaid.edges) assert.ok(expected.edges.has(id), where);
  if (!mermaid.cut) {
    assert.equal(boxes.length, expected.nodes.size, where);
    assert.equal(mermaid.edges.length, expected.edges.size, where);
  }
  return read;
}

const engine = async () => createQueryEngine(readFileSync(wasmFile));
const LARGE = {format: 'mermaid', maxNodes: 500, maxChars: 50000};

test('the fixtures of examples/cypher: the text reads back to the rows', {skip}, async () => {
  const lines = read('examples/cypher/cases.jsonl').trim().split('\n').map(line => JSON.parse(line));
  const one = await engine();
  let drawn = 0;
  let refused = 0;
  for (const c of lines.filter(c => c.status === 'supported')) {
    const graph = JSON.parse(read(`examples/cypher/graphs/${c.graph}.json`));
    const payload = c.payload && JSON.parse(read(`examples/cypher/payloads/${c.payload}.json`));
    assert.equal(one.load(graph, {payload}).ok, true);
    const plain = one.query(c.query);
    const answer = one.query(c.query, LARGE);
    const {nodes} = elements(plain.rows, new Map(graph.edges.map(e => [e.id, e])));
    if (answer.ok) {
      drawn++;
      const {mermaid, ...rest} = answer;
      assert.deepEqual(rest, plain, `${c.id}: the rest is the default answer`);
      check(answer, graph, c.id);
    } else {
      refused++;
      assert.match(answer.error, /needs a node, relationship or path/, `${c.id}: ${answer.error}`);
      assert.equal(nodes.size, 0, c.id);
    }
  }
  assert.ok(drawn >= 20 && refused >= 20, `${drawn} drawn, ${refused} refused`);
});

const PIECES = ['a', 'B', ' ', '  ', 'é', '🙂', '_', ':', ';', ',', '.', '-', '-->', '"', "'", '[', ']', '(', ')', '{', '}', '|', '&', '#', '#35;',
  '#quot;', '%', '%%', '%%{init: {"securityLevel": "loose"}}%%', '<', '>', '<br/>', '<img src=x onerror=alert(1)>', '`', '**', '$$', '\\', '\n',
  '\r\n', '\t', '\u0000', '\u00a0', '\u2028', '\u202e', '\ufeff', 'end', 'subgraph', 'click n1 "javascript:alert(1)"', 'style n1 fill:#f00;',
  'classDef x fill:#f00;', 'fa:fa-user', '$', '\\n', '@{', '---', '===', 'n1', 'cut'];

/** A seeded graph with hostile ids, labels and kinds, cycles, self-loops and parallel edges. */
function randomGraph(seed) {
  let state = seed;
  const next = n => { state = (state * 48271) % 2147483647; return state % n; };
  const text = () => Array.from({length: next(5)}, () => PIECES[next(PIECES.length)]).join('');
  const nodes = Array.from({length: 1 + next(8)}, (_, i) => ({id: `${text()}${i}`, kind: 'k', label: text(), parentId: null}));
  nodes[0].id = ['end', 'click', '"]', '%%{init}%%', 'subgraph'][seed % 5];
  nodes[0].label = nodes[0].id;
  const edges = Array.from({length: next(14)}, (_, i) => ({id: `e${i}`, kind: text(),
    source: nodes[next(nodes.length)].id, target: nodes[next(nodes.length)].id}));
  if (edges.length) edges.push({...edges[0], id: 'parallel'}, {id: 'loop', kind: 'calls', source: nodes[0].id, target: nodes[0].id});
  return {nodes, edges};
}

const QUERIES = ['MATCH (n) OPTIONAL MATCH (n)-[r]->(m) RETURN n, r', 'MATCH (a)<-[r]-(b) RETURN r',
  'MATCH p = (a)-[*1..2]->(b) RETURN p', 'MATCH (a)-[r]-(b) RETURN {from: a, over: [r]} AS m'];

test('random graphs with hostile texts read back, whole and cut', {skip}, async () => {
  const one = await engine();
  let cuts = 0;
  for (let seed = 1; seed <= 200; seed++) {
    const graph = randomGraph(seed);
    assert.equal(one.load(graph).ok, true, `seed ${seed}`);
    const query = QUERIES[seed % QUERIES.length];
    const answer = one.query(query, {...LARGE, maxSteps: 2000000});
    assert.equal(answer.ok, true, `seed ${seed}: ${answer.error}`);
    check(answer, graph, `seed ${seed}`);
    assert.deepEqual(one.query(query, {...LARGE, maxSteps: 2000000}), answer, 'deterministic');
    const bounds = {format: 'mermaid', maxNodes: 1 + (seed % 4), maxChars: 200 + (seed % 7) * 60};
    const small = one.query(query, bounds);
    check(small, graph, `seed ${seed} cut`);
    assert.ok([...small.mermaid.text].length <= bounds.maxChars, `seed ${seed}`);
    assert.ok(small.mermaid.shown.nodes <= bounds.maxNodes, `seed ${seed}`);
    assert.equal(small.mermaid.cut !== undefined, small.mermaid.text.includes('cut["Cut ('), `seed ${seed}`);
    if (small.mermaid.cut) cuts++;
  }
  assert.ok(cuts > 50, `${cuts} cut`);
});

test('the bounds: the defaults, the relationship bound and rows cut by the budget', {skip}, async () => {
  const one = await engine();
  const nodes = Array.from({length: 60}, (_, i) => ({id: `n${i}`, kind: 'k', label: '', parentId: null}));
  one.load({nodes, edges: []});
  const all = one.query('MATCH (n) RETURN n', {format: 'mermaid'});
  assert.deepEqual([all.mermaid.shown.nodes, all.mermaid.total.nodes, all.mermaid.cut], [50, 60, ['maxNodes']]);
  assert.match(all.mermaid.text, /cut\["Cut \(maxNodes\): shown 50 of 60 nodes, 0 of 0 relationships"\]\n$/);
  const edges = Array.from({length: 600}, (_, i) => ({id: `e${i}`, kind: 'k', source: 'n0', target: 'n1'}));
  one.load({nodes, edges});
  const many = one.query('MATCH ()-[r]->() RETURN r', LARGE);
  assert.deepEqual([many.mermaid.shown.edges, many.mermaid.total.edges, many.mermaid.cut], [500, 600, ['maxEdges']]);
  const chars = one.query('MATCH ()-[r]->() RETURN r', {format: 'mermaid'});
  assert.ok(chars.mermaid.text.length <= 8000);
  assert.deepEqual(chars.mermaid.cut, ['maxChars']);
  const partial = one.query('MATCH (a)-[*1..3]-(b) WHERE b.id <> "" RETURN b', {format: 'mermaid', maxSteps: 700, overBudget: 'answer'});
  assert.equal(partial.truncated, true, JSON.stringify(partial));
  assert.match(partial.mermaid.text, /cut\["The rows are incomplete"\]\n$/);
});
