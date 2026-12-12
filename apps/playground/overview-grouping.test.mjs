// The grouping selector of the cluster overview (issue #530, ADR 0034 sections 1 and 13): the default lens is the containment, and
// four lenses change the picture on the playground's own default example (the synthetic code index `code-10000`: `benchmarks/overview/
// generate.py --nodes 10000 --seed 1`): the containment split at 20, the call graph's communities across the containers, one group per
// top-level container, one per kind. The expected values come from the graph (its containers, their children, its kinds), not from
// the engine. Run in two of the deployment modes: the WASM engine with a resident session (browser mode) and the native
// `layout-command`, one process per request (backend mode). The page itself needs a browser: `browser-checks/overview-grouping.mjs`.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {existsSync, readFileSync, mkdtempSync, rmSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import {fileURLToPath} from 'node:url';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createEngine} from '@arqlet/engine-client/wasm-client.js';
import {createOverviewSession} from '@arqlet/engine-client/session.js';
import {groupingRequest, lensGraph, lensGivenAfter, carryPlaces, containmentRoots, containerEdges, topDimension, flatGroups, flatGraph, topOf, GROUPINGS, FLAT, FINE_SPLIT, DEFAULT_SPLIT} from './grouping.js';

/** The playground's default overview example, generated as `build.sh` does (never a private graph). */
function codeIndex() {
  const dir = mkdtempSync(join(tmpdir(), 'arqlet-grouping-'));
  const out = join(dir, 'code-10000.json');
  const made = spawnSync('python3', [fileURLToPath(new URL('../../benchmarks/overview/generate.py', import.meta.url)), '--nodes', '10000', '--seed', '1', '--out', out], {encoding: 'utf8'});
  try {
    assert.equal(made.status, 0, made.stderr);
    return JSON.parse(readFileSync(out, 'utf8'));
  } finally {
    rmSync(dir, {recursive: true, force: true});
  }
}

const engine = existsSync(new URL('./generated/arqlet.wasm', import.meta.url))
  ? await createEngine(readFileSync(new URL('./generated/arqlet.wasm', import.meta.url))) : null;
const native = new URL('../../target/fast/layout-command', import.meta.url);

/** The engines to run in: the browser's (WASM, resident session) and the backend's (the native command per request). */
const modes = [
  engine && {name: 'browser (WASM)', run: engine},
  existsSync(native) && {
    name: 'backend (native command)',
    run: async request => {
      const out = spawnSync(fileURLToPath(native), {input: JSON.stringify(request), encoding: 'utf8', maxBuffer: 1 << 28});
      assert.equal(out.status, 0, `layout-command ended with ${out.status ?? out.signal} ${out.error ?? ''}: ${out.stderr}`);
      assert.equal(out.stderr, '', 'nothing on stderr');
      return JSON.parse(out.stdout);
    },
  },
].filter(Boolean);
test('some deployment mode is available', () => assert.ok(modes.length > 0, 'neither generated/arqlet.wasm nor target/fast/layout-command exists: run apps/playground/build.sh'));

const ids = overview => Array.from(overview.ids);
const clustersOf = overview => { const parents = new Set(Array.from(overview.parent)); return ids(overview).filter((_, i) => parents.has(i)); };
const rootsOf = overview => ids(overview).filter((_, i) => overview.parent[i] < 0).sort();
const options = {nodeRadius: 4, gap: 2, padding: 6, charge: 0.05, gravity: 0.1, communities: 120};

/** Lays `name` out as the page does: on the lens's graph, the lens given, the places carried over from `previous` by id. */
async function lay(session, g, name, previous) {
  const start = previous ? {start: {nodes: carryPlaces(previous)}} : {};
  const answer = await session.open(lensGraph(name, g), {options, ...groupingRequest(name, g), ...start});
  assert.equal(answer.ok, true, answer.error);
  return answer.overview;
}

const g = codeIndex();
const parents = new Set(g.nodes.map(n => n.parentId).filter(Boolean));
const leaves = g.nodes.filter(n => !parents.has(n.id));
const childCount = new Map();
for (const n of g.nodes) if (n.parentId) childCount.set(n.parentId, (childCount.get(n.parentId) ?? 0) + 1);

test('the example has what the lenses need: containers above and below both splits, and leaves of one kind', () => {
  const counts = [...childCount.values()];
  assert.ok(counts.some(c => c > DEFAULT_SPLIT), 'a container above the default split');
  assert.ok(counts.some(c => c > FINE_SPLIT && c <= DEFAULT_SPLIT), 'a container the finer split divides and the default does not');
  assert.ok(leaves.filter(n => n.kind === 'symbol').length > 0.9 * leaves.length, 'almost all leaves are symbols (why the old kind lens looked like containment)');
});

for (const {name: mode, run} of modes) {
  test(`${mode}: every lens gives another hierarchy than the default on the example, and the places carry by id`, async () => {
    const session = createOverviewSession(run);
    const base = await lay(session, g, '');
    // The default: the containment, divided above 120 only.
    assert.deepEqual(rootsOf(base), containmentRoots(g));
    const baseClusters = new Set(clustersOf(base));
    const dividedIn = o => { const of = new Set(ids(o).filter(i => i.startsWith('community:')).map(i => i.split(':')[1])); return [...childCount].filter(([id]) => of.has(id)); };
    const baseDivided = new Set(dividedIn(base).map(([id]) => id));
    for (const [id, c] of childCount) assert.equal(baseDivided.has(id) || c <= DEFAULT_SPLIT, true, `${id} (${c} children) is divided`);
    for (const [id, c] of childCount) if (c <= DEFAULT_SPLIT) assert.ok(!baseDivided.has(id), `${id} (${c} children) is not`);

    // Containment, split at 20: the same roots, every container above 20 children divided, so more communities than the default.
    const fine = await lay(session, g, 'fine', base);
    assert.deepEqual(rootsOf(fine), containmentRoots(g));
    // (Above 20 a container is divided where its calls fall into several communities; a container of 20 or fewer never is.)
    for (const [id, c] of childCount) if (c <= FINE_SPLIT) assert.ok(!dividedIn(fine).some(([d]) => d === id), `${id}: ${c} children`);
    for (const [id, c] of childCount) if (c > DEFAULT_SPLIT) assert.ok(dividedIn(fine).some(([d]) => d === id), `${id}: ${c} children`);
    assert.ok(dividedIn(fine).length > dividedIn(base).length, `${dividedIn(fine).length} containers divided against ${dividedIn(base).length}`);
    const count = o => ids(o).filter(i => i.startsWith('community:')).length;
    assert.ok(count(fine) > count(base), `${count(fine)} communities against ${count(base)}`);
    assert.notDeepEqual(new Set(clustersOf(fine)), baseClusters);

    // Communities across the containers: no container of the graph is in the answer, every leaf is, and the roots are communities.
    const communities = await lay(session, g, 'communities', fine);
    const asked = new Set(g.nodes.filter(n => parents.has(n.id)).map(n => n.id));
    assert.ok(ids(communities).every(i => !asked.has(i)), 'the containers (directories, files) are gone');
    const here = new Set(ids(communities));
    assert.ok(leaves.every(n => here.has(n.id)), 'every leaf is drawn');
    assert.ok(rootsOf(communities).some(i => i.startsWith('community:')), 'communities are at the top');
    assert.notDeepEqual(rootsOf(communities), containmentRoots(g));
    // One community of the call graph holds leaves of several containers (that is the point of ignoring the containment).
    const parentOf = new Map(g.nodes.map(n => [n.id, n.parentId]));
    const byCommunity = new Map();
    communities.ids.forEach((id, i) => { if (communities.parent[i] >= 0 && !asked.has(id) && !id.startsWith('community:')) { const c = communities.ids[communities.parent[i]]; { if (!byCommunity.has(c)) byCommunity.set(c, new Set()); byCommunity.get(c).add(parentOf.get(id)); } } });
    assert.ok([...byCommunity.values()].some(files => files.size > 1), 'a community holds leaves of several files');

    // One group per top-level container, over the leaves.
    const top = await lay(session, g, 'top', communities);
    assert.deepEqual(rootsOf(top), flatGroups('top', g));
    assert.deepEqual(rootsOf(top), [...new Set(leaves.map(n => `group:#:${topOf(g)(n.id)}`))].sort());
    assert.notDeepEqual(rootsOf(top), containmentRoots(g));

    // One group per kind of leaf.
    const kind = await lay(session, g, 'kind', top);
    assert.deepEqual(rootsOf(kind), flatGroups('kind', g));
    assert.deepEqual(rootsOf(kind), [...new Set(leaves.map(n => `group:#:${n.kind}`))].sort());

    // Every lens differs from the default by its set of clusters.
    for (const other of [fine, communities, top, kind]) assert.notDeepEqual(new Set(clustersOf(other)), baseClusters);

    // Places carry by id: every lens was laid out from the places of the one before (`start.nodes`), and the leaves are the same
    // ids in all of them (the lenses regroup, they never rename), so a leaf continues from where it was.
    for (const other of [base, fine, communities, top, kind]) { const have = new Set(ids(other)); assert.ok(leaves.every(n => have.has(n.id)), 'every leaf keeps its id'); }
    await session.close();
  });
}

test('the lens definitions give no key the panel sends (a key both give is refused)', () => {
  for (const name of Object.keys(GROUPINGS)) {
    const lens = GROUPINGS[name](lensGraph(name, g), g);
    for (const key of Object.keys(lens.options ?? {})) assert.ok(!['communities', 'satellites', 'hubs', 'chains', 'busRows', 'nodeRadius', 'gap', 'padding', 'charge', 'gravity'].includes(key), `${name}: ${key}`);
  }
});

test('the flat lenses run on the leaves without containment, keep the containers as the dimension `top` and say which edges they leave out', () => {
  const flat = flatGraph(g);
  assert.equal(flat.nodes.length, leaves.length);
  assert.ok(flat.nodes.every(n => !('parentId' in n)), 'no parentId at all');
  // The kept edges are exactly those with a leaf at both ends; the others are the ones with a container at an end.
  const isLeaf = new Set(leaves.map(n => n.id));
  const kept = g.edges.filter(e => isLeaf.has(e.source) && isLeaf.has(e.target)).map(e => e.id);
  assert.deepEqual(flat.edges.map(e => e.id), kept);
  const isContainer = new Set(g.nodes.filter(n => parents.has(n.id)).map(n => n.id));
  const toContainers = g.edges.filter(e => isContainer.has(e.source) || isContainer.has(e.target)).map(e => e.id);
  assert.deepEqual(containerEdges(g).map(e => e.id), toContainers);
  const unresolved = g.edges.filter(e => !e.source || !e.target).length;
  assert.equal(kept.length + toContainers.length + unresolved, g.edges.length, 'every edge is kept, counted or unresolved');
  // The exact figures of this example (generate.py --nodes 10000 --seed 1): the leaf edges all stay, none ends in a container.
  assert.equal(toContainers.length, 0);
  assert.equal(flatGraph(g), flat, 'built once');
  assert.equal(lensGraph('', g), g);
  assert.equal(lensGraph('fine', g), g);
  for (const name of FLAT) assert.equal(lensGraph(name, g), flat);
  const members = flat.memberships.dimensions[0];
  assert.equal(members.id, 'top');
  assert.equal(members.groups.reduce((n, x) => n + x.members.length, 0), leaves.length);
});

test('an edge with a container at an end is left out of the flat graph and counted, never turned around', () => {
  const small = {
    nodes: [{id: 'c', kind: 'dir', label: 'c'}, {id: 'a', kind: 'fn', label: 'a', parentId: 'c'}, {id: 'b', kind: 'fn', label: 'b', parentId: 'c'}],
    edges: [{id: 'ab', kind: 'call', source: 'a', target: 'b'}, {id: 'ca', kind: 'call', source: 'c', target: 'a'}, {id: 'bc', kind: 'call', source: 'b', target: 'c'}],
  };
  assert.deepEqual(flatGraph(small).edges, [small.edges[0]], 'only a to b stays, in its direction');
  assert.deepEqual(containerEdges(small).map(e => e.id), ['ca', 'bc']);
});

test('the flat graph keeps the graph\'s own membership dimensions and does not clash with them', () => {
  const own = {dimensions: [{id: 'top', label: 'Teams', groups: [{id: 'red', members: ['f0/s0']}]}, {id: 'owner', groups: []}]};
  const withOwn = {...g, memberships: own};
  const flat = flatGraph(withOwn);
  assert.deepEqual(flat.memberships.dimensions.slice(0, 2), own.dimensions, 'the input dimensions come first, unchanged');
  assert.equal(topDimension(withOwn), 'top-container');
  assert.equal(flat.memberships.dimensions[2].id, 'top-container');
  assert.equal(flat.memberships.dimensions.length, 3);
  assert.equal(topDimension(g), 'top');
  // A graph without containers keeps its own dimensions and gains none.
  const plain = {nodes: [{id: 'a', kind: 'k', label: 'a'}], edges: [], memberships: own};
  assert.deepEqual(flatGraph(plain).memberships.dimensions, own.dimensions);
});

test('a quick switch from one grouping to another does not mark the second as given by the first one\'s answer', () => {
  const session = {}, graph = {};
  // Open on A; the user switches to B before A's answer arrives (select now names B), then B's answer arrives, then A's late one.
  let state = null;
  state = lensGivenAfter(state, {session, graph, name: 'top', selected: 'communities', ok: true});
  assert.equal(state, null, 'the answer for A (the select says B) records nothing');
  state = lensGivenAfter(state, {session, graph, name: 'communities', selected: 'communities', ok: true});
  assert.deepEqual(state, {session, graph, name: 'communities'});
  state = lensGivenAfter(state, {session, graph, name: 'top', selected: 'communities', ok: true});
  assert.deepEqual(state, {session, graph, name: 'communities'}, 'a late answer for A leaves B as it was');
  assert.equal(lensGivenAfter(state, {session, graph, name: '', selected: '', ok: true}), null, 'the default lens gives none');
  assert.equal(lensGivenAfter(state, {session, graph, name: 'communities', selected: 'communities', ok: false}), null, 'a refused request gave none');
});

test('the default answer is the old default (containment: false) answer for the example: same roots and containers', {skip: !engine}, () => {
  const old = engine({op: 'overview', graph: g, options: {...options, containment: false}});
  const plain = engine({op: 'overview', graph: g, options});
  assert.equal(old.ok, true, old.error);
  assert.deepEqual({...plain.overview, version: 0}, {...old.overview, version: 0}, 'the default is the old default for this graph');
});
