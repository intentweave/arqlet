// The explorer's part of the smoke test (ADR 0047, section 9): every view's requests through the shipped engine module, with the
// expected answers computed from the dataset by code that does not use the engine (a second reading of the same file). Called by
// smoke.mjs with the built folder, so the page and the test send the same requests (explorer-model.js). Provisional.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';

export async function explorerSmoke({dist, run}) {
  const model = await import(pathToFileURL(join(dist, 'explorer-model.js')));
  const config = JSON.parse(readFileSync(join(dist, 'explorer.json'), 'utf8'));
  const datasets = JSON.parse(readFileSync(join(dist, 'datasets.json'), 'utf8'));
  const record = datasets.find(d => d.id === config.dataset);
  const graph = JSON.parse(readFileSync(join(dist, 'data', record.file), 'utf8'));
  const kind = new Map(graph.nodes.map(n => [n.id, n.kind]));
  const label = new Map(graph.nodes.map(n => [n.id, n.label]));
  const persons = graph.nodes.filter(n => n.kind === 'person').map(n => n.id);

  // The record matches the file: counts per kind (the page states them).
  const count = (list, f) => Object.fromEntries([...new Set(list.map(f))].sort().map(k => [k, list.filter(x => f(x) === k).length]));
  assert.deepEqual(record.nodeKinds, count(graph.nodes, n => n.kind), 'datasets.json: node kinds');
  assert.deepEqual(record.edgeKinds, count(graph.edges, e => e.kind), 'datasets.json: edge kinds');
  for (const a of config.aspects) for (const k of a.edgeKinds) assert.ok(record.edgeKinds[k], `aspect ${a.id}: the data has no edge kind ${k}`);

  // --- Network: the aspects. Each aspect on shows exactly its edge kinds and its node kinds (the people always).
  const base = await run(model.importRequest(graph));
  assert.ok(base.ok, `network import: ${base.error}`);
  const on = new Set();
  const chain = {true: base.snapshot, false: base.snapshot};   // by `compact`: each kind of change continues its own chain
  let previous = null;
  for (const aspect of [null, ...config.aspects]) {
    if (aspect) on.add(aspect.id);
    for (const compact of [true, false]) {
      const hide = model.hideSet(config.aspects, on, compact);
      const filtered = await run(model.filterRequest(chain[compact], hide));
      assert.ok(filtered.ok, `filter ${[...on]}: ${filtered.error}`);
      const scene = (await run({op: 'scene', snapshot: filtered.snapshot})).scene;
      const shownEdgeKinds = new Set(config.aspects.filter(a => on.has(a.id)).flatMap(a => a.edgeKinds));
      const shownNodeKinds = new Set(['person', ...config.aspects.filter(a => on.has(a.id)).flatMap(a => a.nodeKinds)]);
      const expectedNodes = graph.nodes.filter(n => shownNodeKinds.has(n.kind)).length;
      const expectedEdges = graph.edges.filter(e => shownEdgeKinds.has(e.kind) && shownNodeKinds.has(kind.get(e.source)) && shownNodeKinds.has(kind.get(e.target))).length;
      assert.equal(scene.nodes.length, expectedNodes, `aspects ${[...on]} (compact ${compact}): boxes`);
      assert.equal(scene.routes.length, expectedEdges, `aspects ${[...on]} (compact ${compact}): edges`);
      assert.ok(scene.routes.every(r => shownEdgeKinds.has(r.kind)), 'a route of a switched-off kind is drawn');
      // The same request again gives the same answer.
      const again = await run(model.filterRequest(chain[compact], hide));
      assert.equal(JSON.stringify(again), JSON.stringify(filtered), `aspects ${[...on]} (compact ${compact}): output differs on a second run`);
      if (!compact && previous) {
        // Keeping every position: a box on screen before and now has not moved.
        const was = new Map(previous.nodes.map(n => [n.id, n.bounds]));
        for (const n of scene.nodes) if (was.has(n.id)) assert.deepEqual(n.bounds, was.get(n.id), `${n.id} moved although every position was to be kept`);
      }
      if (!compact) previous = scene;
      chain[compact] = filtered.snapshot;
    }
  }
  // A change asked of a layout that is not the current one is refused, never applied silently.
  const stale = await run({...model.filterRequest(base.snapshot, model.hideSet(config.aspects, new Set(), true)), expectedLayoutVersion: base.snapshot.layoutVersion + 1});
  assert.equal(stale.ok, false);
  assert.match(stale.error, /stale/i, `a stale filter's refusal: ${stale.error}`);
  // A toggle changes the drawing: with no aspect on there are only people; with all on, every node.
  const none = await run(model.filterRequest(base.snapshot, model.hideSet(config.aspects, new Set(), true)));
  const noneScene = (await run({op: 'scene', snapshot: none.snapshot})).scene;
  assert.equal(noneScene.routes.length, 0);
  assert.equal(noneScene.nodes.length, persons.length);

  // --- Questions, against an independent reading of the dataset.
  const incident = (id, k) => graph.edges.filter(e => e.kind === k && e.source === id).map(e => e.target);
  const expected = {
    nobel: new Set(persons.filter(p => incident(p, 'award received').some(a => label.get(a) === 'Nobel Prize in Physics'))),
    'advised-two': new Set(persons.filter(p => incident(p, 'doctoral advisor').some(m => incident(m, 'doctoral advisor').some(r => label.get(r) === 'Arnold Sommerfeld')))),
    'worked-and-studied': new Set(persons.filter(p => incident(p, 'employer').some(i => incident(p, 'educated at').includes(i)))),
  };
  for (const q of config.queries) {
    const answer = await run({op: 'query', snapshot: base.snapshot, query: q.query, view: true});
    assert.ok(answer.ok, `${q.id}: ${answer.error ?? answer.message}`);
    const got = new Set(answer.nodes.filter(id => kind.get(id) === 'person'));
    assert.ok(got.size >= 1, `${q.id}: no rows`);
    assert.deepEqual([...got].sort(), [...expected[q.id]].sort(), `${q.id}: the engine's rows differ from the reading of the dataset`);
  }

  // --- Lineages: the advisor edges as lines.
  const metro = await run(model.lineageImport(graph));
  assert.ok(metro.ok, `lineage import: ${metro.error}`);
  const advisorOnly = {...model.hideSet(config.aspects, new Set(['advisor']), true)};
  const lines = await run(model.filterRequest(metro.snapshot, advisorOnly));
  const lineScene = (await run({op: 'scene', snapshot: lines.snapshot})).scene;
  assert.equal(lineScene.routes.length, graph.edges.filter(e => e.kind === 'doctoral advisor').length, 'lineages: advisor edges');
  assert.equal(lineScene.buses.length, graph.buses.length, 'lineages: lines');
  const direction = new Map(lineScene.routes.map(r => [r.id, [r.source, r.target]]));
  for (const e of graph.edges.filter(x => x.kind === 'doctoral advisor')) assert.deepEqual(direction.get(e.id), [e.source, e.target], `${e.id}: logical direction`);

  // --- Lenses: groups from each relation; a person in several groups is one box and references; the held person stays.
  const session = run.openSession();
  let last = null;
  for (const lens of config.lenses) {
    const request = model.lensRequest(graph, lens, last ? {carry: true, focus: 'q40904'} : {});
    const answer = session.run(request);
    assert.ok(answer.ok, `lens ${lens.id}: ${answer.error}`);
    const o = answer.overview;
    const kindOf = i => o.kinds[o.kind[i]];
    const boxes = o.ids.filter((_, i) => kindOf(i) === 'person');
    const groups = model.lensGroups(graph, lens);
    const withPlace = Object.keys(groups).length;
    assert.equal(boxes.length, persons.length, `lens ${lens.id}: every person is one box`);
    assert.equal(new Set(boxes).size, boxes.length, `lens ${lens.id}: a person appears twice as a box`);
    if (lens.relation !== 'doctoral advisor') {
      const extra = Object.values(groups).reduce((s, paths) => s + paths.length - 1, 0);
      assert.equal(o.stats.references ?? 0, extra, `lens ${lens.id}: references`);
      // Independent count: the person's edges of that relation to a target of its own kind.
      const want = graph.edges.filter(e => e.kind === lens.relation && kind.get(e.source) === 'person').length - withPlace;
      assert.equal(extra, want, `lens ${lens.id}: references against the edges of the data`);
    }
    if (last) {
      const a = last.ids.indexOf('q40904'), b = o.ids.indexOf('q40904');
      assert.deepEqual([o.x[b], o.y[b]], [last.x[a], last.y[a]], `lens ${lens.id}: the held person moved`);
    }
    // The same lens in a fresh session gives the same overview (without carry).
    if (!last) {
      const other = run.openSession().run(request);
      // `overview.version.epoch` counts the sessions of the module; it is the one field that is not the lens's answer.
      const bare = a => JSON.stringify({...a, overview: {...a.overview, version: undefined}});
      assert.equal(bare(other), bare(answer), `lens ${lens.id}: output differs on a second run`);
    }
    last = o;
  }

  // --- Around a person: a scope session with the demand loop, open ends, and opening a neighbour.
  const around = async () => {
    const s = run.openSession();
    const drive = async request => {
      const blocks = [];
      let round, a;
      for (let n = 0; n < 20; n++) {
        a = s.run({...request, revision: 1, ...(blocks.length ? {blocks: [...blocks]} : {}), ...(round === undefined ? {} : {round})});
        if (a.ok || a.error !== 'demand') return a;
        const more = await run({op: 'referenceBlocks', graph, revision: 1, demands: a.demand.blocks});
        blocks.push(...more.blocks); round = a.demand.round;
      }
      return a;
    };
    const opened = await drive(model.aroundRequest(config.around.anchor, config.around.hops, ['doctoral advisor', 'influenced by']));
    assert.ok(opened.ok, `around: ${opened.error}`);
    const first = s.run({op: 'scene'}).scene;
    const grown = await drive({op: 'expandScope', at: [config.around.anchor], hops: 1, edgeTypes: ['employer']});
    assert.ok(grown.ok, `expandScope: ${grown.error} ${grown.message ?? ''}`);
    const second = s.run({op: 'scene'}).scene;
    return {first, second};
  };
  const one = await around();
  assert.ok(one.first.nodes.some(n => n.id === config.around.anchor));
  assert.ok((one.first.openEnds ?? []).length > 0, 'around: a partial graph has open ends');
  assert.ok(one.second.nodes.length > one.first.nodes.length, 'around: opening a neighbourhood adds nodes');
  const two = await around();
  assert.equal(JSON.stringify(two), JSON.stringify(one), 'around: output differs on a second run');
  console.log('explorer: aspects, questions, lineages, lenses and the partial graph checked against the dataset');
}
