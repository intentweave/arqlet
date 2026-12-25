// Provisional (#908, #909): a lens defined by parent rows (host containers that are not nodes of the graph) and the `parentsDelta` entry of
// `setLenses`, in the WASM engine: the answers are those of the same hierarchy given as full paths, a delta is the full new definition,
// open views keep their definition until an overview asks to follow (#1134) or the lens is opened again.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';

const shipped = new URL('./arqlet.wasm', import.meta.url);
const built = new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url);
const wasm = existsSync(shipped) ? shipped : built;
const bytes = existsSync(wasm) ? readFileSync(wasm) : null;
const engine = bytes ? await createEngine(bytes) : null;
const skip = engine?.openSource ? false : 'no WASM engine with sources';

const N = 40;
const graph = {
  nodes: Array.from({length: N}, (_, i) => ({id: `n${i}`, kind: 'fn', label: `n${i}`, parentId: null})),
  edges: [...Array.from({length: N}, (_, i) => ({id: `e${i}`, kind: 'call', source: `n${i}`, target: `n${(i * 7 + 1) % N}`})),
    {id: 'loop', kind: 'call', source: 'n0', target: 'n0'}, {id: 'p1', kind: 'call', source: 'n1', target: 'n2'}, {id: 'p2', kind: 'call', source: 'n1', target: 'n2'}],
};
const containers = [['A', null, 'Alpha'], ['B', null, 'Beta'], ['A1', 'A', 'Alpha one'], ['A2', 'A', 'Alpha two'], ['B1', 'B', 'Beta one']];
const label = Object.fromEntries(containers.map(([id, , l]) => [id, l]));
const up = Object.fromEntries(containers.map(([id, p]) => [id, p]));
const parentOf = i => (i < 2 ? null : ['A1', 'A2', 'B1', 'A', 'B'][i % 5]);
const pathOf = c => (up[c] ? [...pathOf(up[c]), {id: c, label: label[c]}] : [{id: c, label: label[c]}]);
const rows = f => ({nodes: graph.nodes.map((n, i) => [n.id, f(i)]), containers});
const paths = f => Object.fromEntries(graph.nodes.flatMap((n, i) => (f(i) ? [[n.id, pathOf(f(i))]] : [])));
const draw = view => {
  const {sourceRevision, viewKey, caughtUp, ...rest} = view.run({op: 'overview', options: {communities: 0}});
  assert.equal(rest.ok, true, rest.error);
  return rest;
};

test('a lens of parent rows answers what the same hierarchy as full paths answers', {skip}, () => {
  const source = engine.openSource(graph, {lenses: {rows: {parents: rows(parentOf)}, paths: {groups: paths(parentOf)}}});
  const a = source.openView({lens: 'rows'});
  const b = source.openView({lens: 'paths'});
  assert.deepEqual(draw(a), draw(b));
  assert.ok(draw(a).overview.ids.includes('A1'), 'the host containers are nodes of the overview');
});

test('a parentsDelta is the full new definition; open views keep theirs and a view opened later follows', {skip}, () => {
  const moved = i => (i === 3 ? 'B1' : i === 4 ? null : parentOf(i));
  const source = engine.openSource(graph, {lenses: {l: {parents: rows(parentOf)}}});
  const open = source.openView({lens: 'l'});
  const before = draw(open);
  const answer = source.setLenses({l: {parentsDelta: {nodes: [['n3', 'B1'], ['n4', null]]}}});
  assert.equal(answer.ok, true, answer.error);
  const full = engine.openSource(graph, {lenses: {l: {parents: rows(moved)}}});
  assert.equal(answer.lenses.l, full.setLenses({}).lenses.l, 'the same key as the full definition');
  assert.deepEqual(draw(open), before, 'an open view keeps the definition it was opened with');
  assert.deepEqual(draw(source.openView({lens: 'l'})), draw(full.openView({lens: 'l'})));
  const refused = source.setLenses({l: {parentsDelta: {nodes: [['n3', 'nowhere']]}}});
  assert.equal(refused.ok, false);
  assert.match(refused.error, /nowhere/);
});

test('an open view follows a parentsDelta with followLens and answers what a view opened then answers', {skip}, () => {
  const source = engine.openSource(graph, {lenses: {l: {parents: rows(parentOf)}}});
  const open = source.openView({lens: 'l'});
  draw(open);
  const answer = source.setLenses({l: {parentsDelta: {nodes: [['n3', 'B1'], ['n4', null]]}}});
  assert.equal(answer.ok, true, answer.error);
  const {sourceRevision, viewKey, caughtUp, lensKey, ...followed} = open.run({op: 'overview', options: {communities: 0}, followLens: true});
  assert.equal(lensKey, answer.lenses.l);
  assert.deepEqual(followed, draw(source.openView({lens: 'l'})));
});

test('parent rows are refused by name when they clash, and replace a graph\'s parentId in their lens', {skip}, () => {
  const source = engine.openSource(graph);
  const clash = source.setLenses({x: {parents: {nodes: [], containers: [['A', null, 'a'], ['A', null, 'b']]}}});
  assert.equal(clash.ok, false);
  assert.match(clash.error, /container A has two rows/);
  const nested = engine.openSource({...graph, nodes: graph.nodes.map((n, i) => (i === 3 ? {...n, parentId: 'n2'} : n))},
    {lenses: {l: {parents: rows(parentOf)}}});
  const flat = engine.openSource(graph, {lenses: {l: {parents: rows(parentOf)}}});
  assert.deepEqual(draw(nested.openView({lens: 'l'})), draw(flat.openView({lens: 'l'})));
});
