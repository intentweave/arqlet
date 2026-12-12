// The grouping selector of the cluster overview (issue #530, ADR 0034): the default lens is the containment, and two example lenses
// (communities, by kind) switch on the same graph through the overview session, with the places carried over. The expected values
// come from the graph below (its containers and its kinds), not from the engine. Run in two of the deployment modes: the WASM
// engine with a resident session (browser mode) and the native `layout-command`, one process per request, no session (backend
// mode; the playground's backend runs the same command). The page itself needs a browser: `browser-checks/overview-grouping.mjs`.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import {fileURLToPath} from 'node:url';
import {createEngine} from '@arqlet/engine-client/wasm-client.js';
import {createOverviewSession} from '@arqlet/engine-client/session.js';
import {groupingRequest, carryPlaces, leafKinds, leafGroups, containmentRoots, GROUPINGS} from './grouping.js';

// Three top containers; `big` has 150 leaves (above the default split of 120) in two dense halves, the others hold one of each kind.
function graph() {
  const nodes = [], edges = [];
  for (const id of ['front', 'back', 'big']) nodes.push({id, kind: 'deployment', label: id, parentId: null});
  for (const top of ['front', 'back']) {
    for (const kind of ['service', 'queue', 'database']) nodes.push({id: `${top}/${kind}`, kind, label: `${top} ${kind}`, parentId: top});
    edges.push({id: `${top}-sq`, kind: 'call', source: `${top}/service`, target: `${top}/queue`});
  }
  edges.push({id: 'cross', kind: 'call', source: 'front/service', target: 'back/service'});
  for (let i = 0; i < 150; i++) {
    nodes.push({id: `big/${i}`, kind: i % 2 ? 'service' : 'job', label: `big ${i}`, parentId: 'big'});
    // Two halves of 75 that call within themselves, one edge between them.
    const half = i < 75 ? 0 : 75;
    for (const step of [1, 7, 13]) edges.push({id: `big-${i}-${step}`, kind: 'call', source: `big/${i}`, target: `big/${half + ((i - half + step) % 75)}`});
  }
  edges.push({id: 'big-bridge', kind: 'call', source: 'big/0', target: 'big/75'});
  return {nodes, edges};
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
const clusters = overview => ids(overview).filter((_, i) => Array.from(overview.parent).includes(i));
const rootsOf = overview => ids(overview).filter((_, i) => overview.parent[i] < 0).sort();

for (const {name, run} of modes) for (const options of [{communities: 120}, {}]) {
  const given = Object.keys(options).length ? 'with communities' : 'without communities (the default path)';
  test(`${name}, ${given}: containment is the default grouping, communities and kinds switch on the same graph`, async () => {
    const g = graph();
    const session = createOverviewSession(run);
    const opened = await session.open(g, {options});
    assert.equal(opened.ok, true, opened.error);

    // 1. Containment (no lens): the top clusters are the graph's top containers; only `big` (150 > 120) is divided.
    const a = opened.overview;
    assert.ok(clusters(a).length > 0);
    assert.deepEqual(rootsOf(a), containmentRoots(g));
    assert.ok(ids(a).some(id => id.startsWith('community:big:')), 'the container above the split is divided');
    assert.ok(!ids(a).some(id => id.startsWith('community:front')), 'a container under the split is not');
    for (const known of ['front', 'back', 'big', 'front/service']) assert.ok(ids(a).includes(known), `${known} keeps its identity`);

    // 2. Communities (the old default, `containment: false`): the same graph, communities nest in `big` as before.
    const b = (await session.layOut({options, ...groupingRequest('communities', g), start: {carry: true}}));
    assert.equal(b.ok, true, b.error);
    assert.ok(clusters(b.overview).length > 0);
    assert.deepEqual(rootsOf(b.overview), containmentRoots(g));
    assert.ok(ids(b.overview).some(id => id.startsWith('community:big:')));
    assert.ok(b.overview.labels.every(l => typeof l === 'string' && l.length > 0), 'every cluster is named');

    // 3. A domain grouping: the groups are the kinds of the leaves (the expected set comes from the graph).
    const c = await session.layOut({options, ...groupingRequest('kind', g), start: {carry: true}});
    assert.equal(c.ok, true, c.error);
    assert.ok(clusters(c.overview).length > 0);
    // The groups lie inside each container (`group:<container>:<kind>`): one per kind that occurs in it.
    const groups = ids(c.overview).filter(id => id.startsWith('group:')).sort();
    assert.deepEqual(groups, leafGroups(g));
    assert.deepEqual([...new Set(groups.map(id => id.slice(id.lastIndexOf(':') + 1)))].sort(), leafKinds(g));
    assert.deepEqual(leafKinds(g), ['database', 'job', 'queue', 'service']);

    // 4. Back to the default: the answer of a fresh default request (the places differ with the carry, the hierarchy does not).
    const d = await session.layOut({options, start: {carry: true}});
    assert.equal(d.ok, true, d.error);
    assert.deepEqual(ids(d.overview).sort(), ids(a).sort());

    // 5. A switch of mode is a new session (the page opens the graph there): it continues from the places of the model by id, with
    // the lens given in full, and then switches grouping again on that session, the lens named only.
    const other = createOverviewSession(run);
    const moved = await other.open(g, {options, ...groupingRequest('kind', g), start: {nodes: carryPlaces(c.overview)}});
    assert.equal(moved.ok, true, moved.error);
    assert.deepEqual(ids(moved.overview).filter(id => id.startsWith('group:')).sort(), leafGroups(g));
    const back = await other.layOut({options, ...groupingRequest('communities', g), start: {carry: true}});
    assert.equal(back.ok, true, back.error);
    assert.deepEqual(rootsOf(back.overview), containmentRoots(g));
    // The session has the lens already (it keeps the last set given): a request that names it only is answered as one that carries it.
    const named = await other.layOut({options, lens: 'communities', start: {carry: true}});
    assert.equal(named.ok, true, named.error);
    assert.deepEqual(rootsOf(named.overview), containmentRoots(g));
    await other.close();
    await session.close();
  });
}

test('the lens definitions give no key the panel sends (a key both give is refused)', () => {
  const g = graph();
  for (const name of Object.keys(GROUPINGS)) {
    const lens = GROUPINGS[name](g);
    for (const key of Object.keys(lens.options ?? {})) assert.ok(!['communities', 'satellites', 'hubs', 'chains', 'busRows', 'nodeRadius', 'gap', 'padding', 'charge', 'gravity'].includes(key), `${name}: ${key}`);
  }
});

test('the default answer is the old default (containment: false) answer, whole; the communities lens keeps its hierarchy', {skip: !engine}, () => {
  const g = graph();
  const old = engine({op: 'overview', graph: g, options: {containment: false}});
  const lens = engine({op: 'overview', graph: g, options: GROUPINGS.communities(g).options, });
  assert.equal(old.ok, true, old.error);
  assert.equal(lens.ok, true, lens.error);
  // The lens also says Leiden and hubs-excluded names: the names may differ, the containers are the graph's under both.
  assert.ok(ids(old.overview).some(id => id.startsWith('community:big:')));
  assert.deepEqual(rootsOf(old.overview), rootsOf(lens.overview));
  const plain = engine({op: 'overview', graph: g, options: {}});
  assert.deepEqual({...plain.overview, version: 0}, {...old.overview, version: 0}, 'the default is the old default for this graph');
});
