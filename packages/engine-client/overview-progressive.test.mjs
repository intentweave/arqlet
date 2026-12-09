import {test} from 'node:test';
import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import {createOverviewSession, overviewProgressively} from './session.js';
import {createEngine} from './wasm-client.js';

// Provisional (#490): an overview in pictures: a first one within a node budget, refinements by layout version, the whole one last.

// A tree of folders with leaves, ring edges inside each folder and a few between them.
function tree(tops, mids, leaves) {
  const nodes = [], edges = [];
  for (let t = 0; t < tops; t++) {
    nodes.push({id: `t${t}`, kind: 'dir', label: `t${t}`});
    for (let m = 0; m < mids; m++) {
      const mid = `t${t}/m${m}`;
      nodes.push({id: mid, kind: 'dir', label: mid, parentId: `t${t}`});
      for (let l = 0; l < leaves; l++) {
        nodes.push({id: `${mid}/n${l}`, kind: 'fn', label: 'n', parentId: mid});
        edges.push({id: `${mid}/e${l}`, kind: 'call', source: `${mid}/n${l}`, target: `${mid}/n${(l + 1) % leaves}`});
      }
      if (m > 0) edges.push({id: `${mid}/up`, kind: 'call', source: `${mid}/n0`, target: `t${t}/m${m - 1}/n1`});
    }
    edges.push({id: `t${t}/x`, kind: 'call', source: `t${t}/m0/n0`, target: `t${(t + 1) % tops}/m0/n2`});
  }
  return {nodes, edges};
}

// Engines: the WASM module when built, and the native module when its binary is there.
const engines = [];
const wasm = [new URL('./arqlet.wasm', import.meta.url), new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url)].find(existsSync);
if (wasm) engines.push(['wasm', await createEngine(readFileSync(wasm))]);
try {
  const {loadNativeEngine, nativeAvailable} = await import('../node/index.js');
  if (nativeAvailable()) engines.push(['native', loadNativeEngine()]);
} catch { /* no native module here */ }

const options = {communities: 0};

for (const [name, engine] of engines) {
  for (const resident of [true, false]) {
    test(`${name}, ${resident ? 'resident' : 'sent'}: pictures end in the whole overview, each refinement names the version before`, async () => {
      const graph = tree(4, 3, 8);
      const session = createOverviewSession(engine, {resident});
      const seen = [];
      const answer = await session.openProgressively(graph, {options}, {budgets: [10, 60], onPicture: (a, info) => seen.push([a.overview.ids.length, info.step, info.final, a.overview.version])});
      assert.equal(answer.ok, true, answer.error);
      assert.deepEqual(seen.map(([, step, final]) => [step, final]), [[0, false], [1, false], [2, true]]);
      assert.equal(seen[0][0], 10, 'the first picture fits its budget');
      assert.ok(seen[1][0] > 10 && seen[1][0] <= 60);
      const whole = createOverviewSession(engine, {resident});
      const full = await whole.open(graph, {options});
      assert.deepEqual(answer.overview.ids, full.overview.ids, 'the last picture holds every node');
      assert.equal(answer.overview.cut, undefined);
      if (resident) assert.ok(seen[0][3].n < seen[1][3].n && seen[1][3].n < seen[2][3].n, 'every picture has a later layout version');
      // The first picture says what it cut, so a client can open a container.
      const first = await createOverviewSession(engine, {resident}).open(graph, {options, nodeBudget: 10});
      assert.equal(first.overview.cut.shown, 10);
      assert.ok(first.overview.cut.collapsed.length > 0);
      await session.close(); await whole.close();
    });

    test(`${name}, ${resident ? 'resident' : 'sent'}: a request that comes in between drops the picture in flight and the ones after it`, async () => {
      const graph = tree(4, 3, 8);
      const session = createOverviewSession(engine, {resident});
      const pictures = [];
      const run = session.openProgressively(graph, {options}, {budgets: [10, 60], onPicture: (a, info) => pictures.push(info.step)});
      // Asked while the first picture is being laid out: it goes in between the pictures.
      const other = session.layOut({options, start: {carry: true}, nodeBudget: 30});
      const [a, b] = await Promise.all([run, other]);
      assert.equal(b.ok, true, b.error);
      assert.equal(a.ok, false);
      assert.equal(a.stale, true, JSON.stringify(a));
      assert.deepEqual(pictures, [], 'the first picture came back after the newer request was asked for: dropped');
      await session.close();
    });
  }
}

test('the ladder is the same for any layOut that answers overviews, and a budget that shows everything ends it', async () => {
  const asked = [];
  const layOut = async request => {
    asked.push(request);
    const step = asked.length;
    return {ok: true, overview: {ids: ['a'], version: {epoch: 1, n: step}, ...(request.nodeBudget ? {cut: {shown: 1, total: 1, collapsed: [], hidden: []}} : {})}};
  };
  const pictures = [];
  await overviewProgressively(layOut, {options, expand: ['x']}, {budgets: [5, 50], onPicture: (a, info) => pictures.push(info)});
  assert.equal(asked.length, 1, 'the first picture showed everything: done');
  assert.deepEqual(asked[0], {options, nodeBudget: 5, expand: ['x']});
  assert.equal(pictures[0].final, true);
  // With something cut, the refinements continue by id and name the version before; the last one has no budget.
  asked.length = 0;
  const cutting = async request => {
    asked.push(request);
    return {ok: true, overview: {ids: ['a'], version: {epoch: 1, n: asked.length * 10}, ...(request.nodeBudget ? {cut: {shown: 1, total: 9, collapsed: [0], hidden: [8]}} : {})}};
  };
  await overviewProgressively(cutting, {options, expand: ['x']}, {budgets: [5, 50]});
  assert.deepEqual(asked, [
    {options, nodeBudget: 5, expand: ['x']},
    {options, nodeBudget: 50, expand: ['x'], start: {carry: true}, refines: {epoch: 1, n: 10}},
    {options, start: {carry: true}, refines: {epoch: 1, n: 20}},
  ]);
  // A refused refinement ends it with that answer.
  const refusing = async request => (request.refines ? {ok: false, stale: true, error: 'Stale refinement'} : cutting(request));
  const refused = await overviewProgressively(refusing, {options}, {budgets: [5]});
  assert.equal(refused.stale, true);
  // `isCurrent` false drops the rest.
  let calls = 0;
  const dropped = await overviewProgressively(cutting, {options}, {budgets: [5, 50], isCurrent: () => ++calls < 2});
  assert.equal(dropped.stale, true);
});

test('a picture still in flight when a newer request was asked for is dropped, not shown', async () => {
  let current = true;
  const shown = [];
  const layOut = async request => {
    // The host asks for something newer while this picture is being laid out.
    if (request.nodeBudget === 5) current = false;
    return {ok: true, overview: {ids: ['a'], version: {epoch: 1, n: 1}, cut: {shown: 1, total: 9, collapsed: [0], hidden: [8]}}};
  };
  const answer = await overviewProgressively(layOut, {options}, {budgets: [5], isCurrent: () => current, onPicture: a => shown.push(a)});
  assert.equal(answer.stale, true);
  assert.deepEqual(shown, []);
});
