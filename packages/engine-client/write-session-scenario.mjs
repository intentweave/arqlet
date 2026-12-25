// The writer's scenario and its expected answers, shared by the WASM test and the native parity test (#252).
import assert from 'node:assert/strict';

// Nested, with a cycle, a self-loop and parallel edges.
export const graph = {
  nodes: [
    {id: 'root', kind: 'dir', label: 'root'},
    {id: 'sub', kind: 'dir', label: 'sub', parentId: 'root'},
    ...Array.from({length: 10}, (_, i) => ({id: `n${i}`, kind: 'fn', label: `n${i}`, parentId: i % 2 ? 'sub' : 'root'})),
  ],
  edges: [
    ...Array.from({length: 10}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `n${i}`, target: `n${(i + 1) % 10}`})),
    {id: 'loop', kind: 'calls', source: 'n3', target: 'n3'},
    {id: 'p1', kind: 'uses', source: 'n0', target: 'n5'},
    {id: 'p2', kind: 'uses', source: 'n0', target: 'n5'},
    {id: 'dangling', kind: 'uses', source: 'n0', target: null},
  ],
};

export const views = [
  {name: 'all'},
  {name: 'closed', setup: [{op: 'toggle', nodeId: 'sub'}]},
  // Bounded: the view selects, so its snapshots are whole.
  {name: 'bounded', limit: 8},
];

const node = (id, parentId) => ({id, kind: 'fn', label: id, parentId});
const edge = (id, source, target) => ({id, kind: 'calls', source, target});
export const groups = [
  {nodes: [node('x', 'sub'), node('y', 'root')], edges: [edge('xy', 'x', 'y'), edge('nx', 'n1', 'x')]},
  {edges: [edge('yx', 'y', 'x'), edge('xx', 'x', 'x'), edge('xy2', 'x', 'y'), {id: 'lost', kind: 'calls', source: 'x', target: null}]},
  {changeNodes: [{id: 'x', label: 'a much longer label than before'}], changeEdges: [{id: 'xy2', target: 'n2'}]},
  {removeEdges: ['p1', 'loop']},
  {removeNodes: ['n4']},
  {nodes: [{id: 'box', kind: 'dir', label: 'box'}, node('z', 'box')], edges: [edge('zz', 'z', 'n0'), edge('zz2', 'n0', 'z')]},
  {removeNodes: ['box'], removeEdges: ['yx']},
].map((patch, i) => ({revision: i + 1, baseRevision: i, patch}));

const ok = answer => {
  assert.equal(answer.ok, true, answer.error);
  return answer;
};

// Per version, per view: `{snapshot, scene}` from the stateless operations alone, each snapshot from the one before and
// each scene from the operation `scene`.
export const expecting = snapshot => ({snapshot, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion});
export function chain(run) {
  const first = views.map(({limit = 10000, setup = []}) => setup.reduce(
    (answer, request) => ok(run({...request, ...expecting(answer.snapshot)})),
    ok(run({op: 'import', graph, limit}))));
  const versions = [first];
  for (const {patch} of groups) {
    versions.push(versions.at(-1).map(({snapshot}) => ok(run({op: 'patch', ...expecting(snapshot), patch}))));
  }
  return versions.map(version => version.map(({snapshot}) => ({snapshot, scene: ok(run({op: 'scene', snapshot})).scene})));
}

// A stored version against the chain: the same bytes, the source graph apart (a lean record carries its digest instead).
export function expectVersion(run, version, expected, source, what) {
  assert.deepEqual(version.views.map(v => v.view), views.map(v => v.name), what);
  for (const [i, {view, snapshot, scene}] of version.views.entries()) {
    const {snapshot: whole, scene: drawn} = expected[i];
    assert.equal(JSON.stringify(scene), JSON.stringify(drawn), `${what} ${view}: scene`);
    const lean = snapshot.sourceGraph === null;
    assert.equal(lean, view !== 'bounded', `${what} ${view}: lean`);
    const {sourceDigest: digest, ...held} = snapshot;
    const {sourceGraph, ...rest} = whole;
    assert.equal(JSON.stringify(lean ? {...held, sourceGraph: undefined} : snapshot), JSON.stringify(lean ? rest : whole), `${what} ${view}: snapshot`);
    if (lean) {
      assert.equal(digest, ok(run({op: 'digest', snapshot: whole})).digest, `${what} ${view}: digest`);
      assert.equal(version.digest, digest, `${what} ${view}: version digest`);
      assert.equal(JSON.stringify(source), JSON.stringify(sourceGraph), `${what} ${view}: source`);
    }
  }
}

// Properties (#1221). The expected content comes from `merged` below, plain JavaScript, not from the engine.
export const opening = {set: {nodes: {n1: {owner: 'cy'}, n4: {owner: 'di', tags: ['a', 'b']}}}};
export const propertyGroups = [
  {patch: groups[0].patch, payload: {set: {nodes: {x: {owner: 'ann', rank: 1}}, edges: {xy: {via: 'rpc'}}}}},
  {patch: groups[1].patch},
  // Properties only: no view changes.
  {payload: {set: {nodes: {y: {owner: 'bo'}, n1: {rank: 7}}}}},
  {patch: groups[2].patch, payload: {set: {nodes: {x: {rank: 2}}}, unset: {nodes: {x: ['owner']}}}},
  {payload: {unset: {edges: {xy: ['via']}}}},
  {patch: groups[3].patch},
  // Removes n4: what was said about it is kept (ADR 0023 section 1).
  {patch: groups[4].patch},
].map((group, i) => ({revision: i + 1, baseRevision: i, ...group}));

export function merged(content, {set = {}, unset = {}} = {}) {
  const next = structuredClone(content);
  for (const side of ['nodes', 'edges']) {
    for (const [id, row] of Object.entries(set[side] ?? {})) next[side][id] = {...next[side][id], ...row};
    for (const [id, keys] of Object.entries(unset[side] ?? {})) {
      for (const key of keys) delete next[side][id]?.[key];
      if (next[side][id] && !Object.keys(next[side][id]).length) delete next[side][id];
    }
  }
  return next;
}
