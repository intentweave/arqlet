// Tests of the live view (#986): text to patch to drawing, through the engine module in Node. The module is the one `build.sh` built
// (the built folder's, or the wasm-size build's); without one the engine tests are skipped, the pure ones run.
// `node --test apps/demo/live.test.mjs`
import assert from 'node:assert/strict';
import {existsSync} from 'node:fs';
import {join} from 'node:path';
import {test} from 'node:test';
import {pathToFileURL} from 'node:url';
import {parseFlowchart, writeFlowchart} from '../../packages/mermaid/flowchart.js';
import {diffGraphs, createLiveView, effectiveGraph, measureText} from './live.js';
import {EXAMPLES, CYPHER_EXAMPLE} from './examples.js';
import {loadEngine} from '../../packages/engine-client/engine.js';

const root = join(import.meta.dirname, '..', '..');
const wasm = [process.env.ARQLET_WASM, join(root, 'target', 'wasm32-unknown-unknown', 'wasm-size', 'arqlet_wasm.wasm')].find(f => f && existsSync(f));
const skip = wasm ? false : 'no engine module: run apps/demo/build.sh';
const engine = () => loadEngine({url: pathToFileURL(wasm)});
const input = text => { const {graph, edgeLabels} = parseFlowchart(text); return {graph, edgeLabels}; };
const place = scene => Object.fromEntries(scene.nodes.map(n => [n.id, [n.bounds.x, n.bounds.y, n.bounds.width, n.bounds.height]]));

test('effectiveGraph: the options over the graph; another strategy than layered frees the direction', () => {
  const {graph} = input('flowchart LR\nA --> B');
  assert.equal(effectiveGraph(graph).defaultDirection, 'lr');
  assert.equal(effectiveGraph(graph, {direction: 'bt'}).defaultDirection, 'bt');
  const organic = effectiveGraph(graph, {strategy: 'organic', direction: 'bt'});
  assert.deepEqual([organic.defaultDirection, organic.defaultStrategy], ['auto', 'organic']);
  assert.equal(effectiveGraph(graph, {strategy: 'layered'}).defaultStrategy, undefined);
  assert.throws(() => effectiveGraph(graph, {strategy: 'zigzag'}), /unknown strategy/);
});

test('diffGraphs: added, removed and changed elements, and what no patch carries', () => {
  const a = input('flowchart TB\nA --> B\nB --> C\nsubgraph s\n  D\nend').graph;
  const b = input('flowchart TB\nA --> B\nB --> E\nsubgraph s\n  D\n  C[Renamed]\nend').graph;
  const d = diffGraphs(a, b);
  assert.deepEqual(d.patch.nodes.map(n => n.id), ['E']);
  assert.deepEqual(d.patch.edges.map(e => e.id), ['B>E']);
  assert.deepEqual(d.patch.removeEdges, ['B>C']);
  assert.deepEqual(d.patch.changeNodes, [{id: 'C', label: 'Renamed', parentId: 's'}]);
  assert.equal(diffGraphs(a, a).patch, null);
  // an edge of a removed node goes with it; a removed container's children are not named
  const c = input('flowchart TB\nA --> B').graph;
  const e = diffGraphs(a, c);
  assert.deepEqual(e.patch.removeNodes.sort(), ['C', 'D', 's'].filter(id => id !== 'D'));
  assert.deepEqual(e.patch.removeEdges ?? [], []);
  // a buses field is not in the patch format
  assert.equal(diffGraphs(a, {...a, buses: [{id: 'x', nodes: ['A']}]}), null);
  // a parent comes before its child among the added nodes, whatever the order of the text
  const f = diffGraphs(c, {...c, nodes: [{id: 'k', kind: 'node', label: 'k', parentId: 'g'}, {id: 'g', kind: 'group', label: 'g', parentId: null}, ...c.nodes], edges: c.edges});
  assert.deepEqual(f.patch.nodes.map(n => n.id), ['g', 'k']);
});

test('measureText: a box for the text, wider for more characters', () => {
  assert.ok(measureText('abcdef').width > measureText('ab').width);
  assert.ok(measureText('a\nb').height > measureText('a').height);
});

test('the first render is an import, a later edit is a patch, and boxes the edit did not touch stay in place', { skip }, async () => {
  const live = createLiveView(await engine());
  const base = EXAMPLES.find(e => e.id === 'services').text;
  const steps = [base, `${base}  web --> extra[Extra]\n`, `${base}  web --> extra[Extra]\n  extra --> more\n`, `${base}  web --> extra[Extra]\n  extra --> more\n  extra[Extra service]\n`,
    `${base}  web --> extra[Extra service]\n  extra --> more\n  more --> tail[Tail]\n`];
  let before = null;
  const vias = [];
  for (const text of steps) {
    const answer = await live.update(input(text));
    assert.equal(answer.ok, true, answer.error);
    vias.push(answer.via);
    const now = place(answer.scene);
    if (before) {
      const common = Object.keys(now).filter(id => id in before);
      const stayed = common.filter(id => JSON.stringify(now[id]) === JSON.stringify(before[id]));
      assert.ok(stayed.length * 2 >= common.length, `step ${vias.length}: only ${stayed.length} of ${common.length} boxes stayed`);
      assert.equal(answer.kept, stayed.length);
      assert.equal(answer.kept + answer.moved, common.length);
    }
    before = now;
  }
  assert.deepEqual(vias, ['import', 'patch', 'patch', 'patch', 'patch']);
  assert.equal(live.stats.imports, 1);
  assert.equal(live.stats.patches, 4);
});

test('a label-only edit changes the label and nothing else', { skip }, async () => {
  const live = createLiveView(await engine());
  const first = await live.update(input('flowchart TB\nA --> B --> C\nB --> D'));
  const second = await live.update(input('flowchart TB\nA --> B --> C\nB --> D\nA[Alpha]'));
  assert.equal(second.via, 'patch');
  assert.equal(second.scene.nodes.find(n => n.id === 'A').label, 'Alpha');
  assert.deepEqual(Object.fromEntries(Object.entries(place(second.scene)).filter(([id]) => id !== 'A')), Object.fromEntries(Object.entries(place(first.scene)).filter(([id]) => id !== 'A')));
});

test('a changed shape is a shape request, not an import', { skip }, async () => {
  const live = createLiveView(await engine());
  await live.update(input('flowchart TB\nA[Box] --> B[Other]'));
  const answer = await live.update(input('flowchart TB\nA{Box} --> B[Other]'));
  assert.equal(answer.via, 'patch');
  assert.equal(answer.scene.nodes.find(n => n.id === 'A').shape, 'polygon');
});

test('options: strategy and direction are requests on the held snapshot, not imports', { skip }, async () => {
  const live = createLiveView(await engine());
  const text = input('flowchart TB\nA --> B --> C\nA --> D');
  const tb = await live.update(text, {});
  const lr = await live.update(text, {direction: 'lr'});
  assert.equal(lr.via, 'patch');
  assert.ok(lr.scene.bounds.width > tb.scene.bounds.width, 'left to right is wider than top to bottom for a chain');
  const organic = await live.update(text, {strategy: 'organic'});
  assert.equal(organic.via, 'patch');
  assert.equal(organic.ok, true);
  const back = await live.update(text, {strategy: 'layered', direction: 'lr'});
  assert.equal(back.via, 'patch');
  assert.equal(live.stats.imports, 1);
});

test('edge texts are laid out, and a changed text is a configure request', { skip }, async () => {
  const live = createLiveView(await engine());
  const a = await live.update(input('flowchart LR\nA -->|first| B\nB --> C'));
  assert.equal(a.scene.labels.length, 1);
  const b = await live.update(input('flowchart LR\nA -->|first| B\nB -->|second| C'));
  assert.equal(b.via, 'patch');
  assert.equal(b.scene.labels.length, 2);
});

test('the same graph typed as text and given as JSON gives the same answer', { skip }, async () => {
  for (const example of EXAMPLES) {
    const typed = input(example.text);
    const json = JSON.parse(JSON.stringify({graph: typed.graph, edgeLabels: typed.edgeLabels}));
    for (const view of [{}, {strategy: example.strategy}]) {
      const a = await createLiveView(await engine()).update(typed, view);
      const b = await createLiveView(await engine()).update(json, view);
      assert.equal(a.ok && b.ok, true, `${example.id}: ${a.error ?? b.error}`);
      assert.equal(JSON.stringify(a.scene), JSON.stringify(b.scene), `${example.id}: the drawings differ`);
      // and the text written back from the graph gives it again
      const again = input(writeFlowchart(typed.graph, typed.edgeLabels));
      const c = await createLiveView(await engine()).update(again, view);
      assert.deepEqual(Object.keys(place(c.scene)).sort(), Object.keys(place(a.scene)).sort(), `${example.id}: the boxes of the written text`);
    }
  }
});

test('every example is laid out in every strategy without a refusal', { skip }, async () => {
  const run = await engine();
  for (const example of EXAMPLES) for (const strategy of ['layered', 'organic', 'octilinear']) {
    const answer = await createLiveView(run).update(input(example.text), {strategy});
    assert.equal(answer.ok, true, `${example.id} as ${strategy}: ${answer.error}`);
    assert.ok(answer.scene.nodes.length >= 4);
  }
});

test('subgraphs collapse and expand by toggle, and a patch keeps them collapsed', { skip }, async () => {
  const live = createLiveView(await engine());
  const text = 'flowchart TB\nsubgraph s [Group]\n  A --> B\nend\nX --> A';
  const open = await live.update(input(text));
  const closed = await live.toggle('s');
  assert.equal(closed.ok, true);
  assert.ok(closed.scene.nodes.length < open.scene.nodes.length, 'a collapsed subgraph hides its members');
  assert.deepEqual(live.collapsed, ['s']);
  const edited = await live.update(input(`${text}\nX --> Y`));
  assert.equal(edited.via, 'patch');
  assert.ok(edited.scene.nodes.find(n => n.id === 's').collapsed);
  const reopened = await live.toggle('s');
  assert.ok(reopened.scene.nodes.some(n => n.id === 'A'));
});

test('collapsed subgraphs stay collapsed through a full import (a difference no patch carries)', { skip }, async () => {
  const live = createLiveView(await engine());
  const g = input('flowchart TB\nsubgraph s\n  A --> B\nend\nX --> A');
  await live.update(g);
  await live.toggle('s');
  const withBus = {graph: {...g.graph, buses: []}, edgeLabels: {}};
  const imported = await live.update({...withBus, graph: {...withBus.graph, containerStrategies: {s: 'none'}}});
  assert.equal(imported.via, 'import');
  assert.ok(imported.scene.nodes.find(n => n.id === 's').collapsed);
});

test('a patch the engine refuses falls back to a full import', { skip }, async () => {
  const live = createLiveView(await engine());
  const g = input('flowchart TB\nsubgraph s\n  A\nend\nB');
  await live.update(g);
  // A moved into its own descendant's place: s inside A, which is inside s.
  const cyclic = {graph: {...g.graph, nodes: g.graph.nodes.map(n => n.id === 's' ? {...n, parentId: 'A'} : n)}, edgeLabels: {}};
  const answer = await live.update(cyclic);
  assert.equal(answer.ok, false, 'the engine refuses a graph with a parent cycle');
  const back = await live.update(g);
  assert.equal(back.ok, true);
  assert.equal(live.scene !== null, true);
});

test('typing fast: an update overtaken by a newer one is not run and answers stale', { skip }, async () => {
  const live = createLiveView(await engine());
  const first = live.update(input('flowchart TB\nA --> B'));
  const second = live.update(input('flowchart TB\nA --> B --> C'));
  const third = live.update(input('flowchart TB\nA --> B --> C --> D'));
  const [a, b, c] = await Promise.all([first, second, third]);
  assert.equal(a.stale, true);
  assert.equal(b.stale, true);
  assert.equal(c.ok && !c.stale, true);
  assert.equal(c.scene.nodes.length, 4);
  assert.equal(live.stats.imports, 1, 'only the newest ran');
  assert.equal(live.stats.patches, 0);
});

test('a slow engine: an answer overtaken while it ran is stale, and the next update builds on it', async () => {
  // A fake engine that answers one request at a time and can be held.
  const log = [];
  let release;
  const gate = new Promise(r => { release = r; });
  const run = async request => {
    log.push(request.op);
    if (request.op === 'import' && log.length === 1) await gate;
    const snapshot = {revision: 0, layoutVersion: 0, collapsedIds: []};
    if (request.op === 'scene') return {ok: true, scene: {nodes: request.snapshot.n.map(id => ({id, bounds: {x: 0, y: 0, width: 1, height: 1}})), routes: []}};
    if (request.op === 'import') return {ok: true, snapshot: {...snapshot, n: request.graph.nodes.map(n => n.id)}};
    if (request.op === 'patch') return {ok: true, snapshot: {...snapshot, revision: request.snapshot.revision + 1, n: [...request.snapshot.n, ...(request.patch.nodes ?? []).map(n => n.id)]}};
    return {ok: true, snapshot: request.snapshot};
  };
  const live = createLiveView(run);
  const slow = live.update(input('flowchart TB\nA --> B'));
  await new Promise(r => setTimeout(r, 5)); // the first update has started and waits for the engine
  const newer = live.update(input('flowchart TB\nA --> B --> C'));
  release();
  const [a, b] = await Promise.all([slow, newer]);
  assert.equal(a.stale, true);
  assert.equal(b.via, 'patch');
  assert.deepEqual(b.scene.nodes.map(n => n.id), ['A', 'B', 'C']);
  assert.deepEqual(log, ['import', 'scene', 'patch', 'scene']);
});

test('more boxes than the page lays out is an answer with an error, not a hang', { skip }, async () => {
  const live = createLiveView(await engine(), {limit: 5});
  const answer = await live.update(input('flowchart TB\nA --> B --> C --> D --> E --> F --> G'));
  assert.equal(answer.ok, false);
  assert.match(answer.error, /at most 5 boxes/);
});

test('the Cypher tab (#988): CREATE patterns are read by the engine, drawn as the same graph as its JSON, and refused with a place', { skip }, async () => {
  const run = await engine();
  const read = await run({op: 'cypherGraph', text: CYPHER_EXAMPLE});
  assert.equal(read.ok, true, read.error);
  assert.deepEqual(read.graph.nodes.map(n => n.id), ['web', 'api', 'jobs', 'store', 'back']);
  assert.equal(read.graph.nodes.find(n => n.id === 'api').parentId, 'back');
  assert.deepEqual(read.edgeLabels, {'web>api': 'sync', 'api>jobs': 'queue'});
  const fromText = await createLiveView(run).update({graph: read.graph, edgeLabels: read.edgeLabels});
  const fromJson = await createLiveView(run).update(JSON.parse(JSON.stringify({graph: read.graph, edgeLabels: read.edgeLabels})));
  assert.equal(fromText.ok, true, fromText.error);
  assert.deepEqual(place(fromText.scene), place(fromJson.scene), 'the same graph as text and as JSON is drawn the same');
  const refused = await run({op: 'cypherGraph', text: 'CREATE (a)\nMATCH (b)'});
  assert.equal(refused.ok, false);
  assert.deepEqual([refused.line, refused.column], [2, 1]);
  assert.match(refused.error, /MATCH/);
});
