// The explorer's part of the smoke test (ADR 0047, section 9): every view's requests through the shipped engine module, with the
// expected answers computed from the dataset by code that does not use the engine (a second reading of the same file). Called by
// smoke.mjs with the built folder, so the page and the test send the same requests (explorer-model.js). Provisional.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';

/** Every end of a route lies on the border of its node's box (a bus drawing: inside or on it). Returns the ends that do not. */
export function looseEnds(scene, tol = 1.5) {
  const box = new Map(scene.nodes.map(n => [n.id, n.bounds]));
  const bad = [];
  for (const r of scene.routes) {
    const p = r.points ?? [];
    if (!p.length) continue;
    for (const [pt, id] of [[p[0], r.source], [p[p.length - 1], r.target]]) {
      const b = box.get(id);
      if (!b) { bad.push(`${r.id}: no box for ${id}`); continue; }
      const inside = pt.x >= b.x - tol && pt.x <= b.x + b.width + tol && pt.y >= b.y - tol && pt.y <= b.y + b.height + tol;
      if (!inside) bad.push(`${r.id}: ${id} at (${pt.x}, ${pt.y}) outside ${b.x},${b.y} ${b.width}x${b.height}`);
    }
  }
  return bad;
}

export async function explorerSmoke({dist, mods, run}) {
  const model = await import(pathToFileURL(join(mods, 'explorer-model.js')));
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
  // Each aspect on shows exactly its edge kinds and node kinds (the people always): `filter` lays the view out again without what is hidden.
  const on = new Set();
  for (const aspect of [null, ...config.aspects]) {
    if (aspect) on.add(aspect.id);
    const hide = model.hideSet(config.aspects, on, true);
    // Always from the import: a `filter` continued from a filtered snapshot leaves route ends 3 units off their boxes with the free direction (ADR 0047 9.9).
    const answer = await run(model.filterRequest(base.snapshot, hide));
    assert.ok(answer.ok, `filter ${[...on]}: ${answer.error}`);
    const scene = (await run({op: 'scene', snapshot: answer.snapshot})).scene;
    const shownEdgeKinds = new Set(config.aspects.filter(a => on.has(a.id)).flatMap(a => a.edgeKinds));
    const shownNodeKinds = new Set(['person', ...config.aspects.filter(a => on.has(a.id)).flatMap(a => a.nodeKinds)]);
    const expectedNodes = graph.nodes.filter(n => shownNodeKinds.has(n.kind)).length;
    const expectedEdges = graph.edges.filter(e => shownEdgeKinds.has(e.kind) && shownNodeKinds.has(kind.get(e.source)) && shownNodeKinds.has(kind.get(e.target))).length;
    assert.deepEqual(looseEnds(scene), [], `aspects ${[...on]}: a route ends off its box`);
    assert.equal(scene.nodes.length, expectedNodes, `aspects ${[...on]}: boxes`);
    assert.equal(scene.routes.length, expectedEdges, `aspects ${[...on]}: edges`);
    assert.ok(scene.routes.every(r => shownEdgeKinds.has(r.kind)), 'a route of a switched-off kind is drawn');
    const again = await run(model.filterRequest(base.snapshot, hide));
    assert.equal(JSON.stringify(again), JSON.stringify(answer), `aspects ${[...on]}: output differs on a second run`);
  }
  // #1037: an aspect added with `overlayAdd` to a view whose hidden kept their room moves no box (tolerance 0). The page does not use it:
  // on a view laid out without what is hidden (`compact`) the add did not finish within 30 s of CPU time in this module (ADR 0047 9.9).
  {
    const open = new Set();
    let snap = base.snapshot, hideNow = null, previous = null;
    for (const aspect of [null, config.aspects[0], config.aspects[1], config.aspects[2]]) {
      if (aspect) open.add(aspect.id);
      const hide = model.hideSet(config.aspects, open, false);
      const add = hideNow && model.overlayRequest(snap, hideNow, hide);
      const answer = await run(add ?? model.filterRequest(snap, hide));
      assert.ok(answer.ok, `loose ${add ? 'overlayAdd' : 'filter'} ${[...open]}: ${answer.error}`);
      const scene = (await run({op: 'scene', snapshot: answer.snapshot})).scene;
      assert.deepEqual(looseEnds(scene), [], `loose ${[...open]}: a route ends off its box`);
      if (add && previous) {
        const was = new Map(previous.nodes.map(n => [n.id, n.bounds]));
        for (const n of scene.nodes) if (was.has(n.id)) assert.deepEqual(n.bounds, was.get(n.id), `${n.id} moved although an aspect was only added`);
        assert.ok(scene.nodes.length >= previous.nodes.length);
      }
      previous = scene; hideNow = hide; snap = answer.snapshot;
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

  // --- Relation labels (`edgeLabels`) and collapsing groups (`toggle` in a session): the engine's answers, not the page's.
  const labelHide = model.hideSet(config.aspects, new Set(['advisor', 'influence']), true);
  const specs = model.edgeLabelSpecs(graph, text => text.length * 7);
  assert.equal(Object.keys(specs).length, graph.edges.length, 'one label spec per edge');
  const labelled = await run(model.importRequest(graph, {options: {edgeLabels: specs}}));
  assert.ok(labelled.ok, `labelled import: ${labelled.error}`);
  const labelledScene = (await run({op: 'scene', snapshot: (await run(model.filterRequest(labelled.snapshot, labelHide))).snapshot})).scene;
  assert.ok(labelledScene.labels.length >= labelledScene.routes.length * 0.8, `labels: ${labelledScene.labels.length} for ${labelledScene.routes.length} routes`);
  const byEdge = new Map(graph.edges.map(e => [e.id, e]));
  for (const l of labelledScene.labels) { assert.equal(l.text, byEdge.get(l.id).kind, 'a label says its relation'); assert.equal(l.bounds.width, specs[l.id].width); }
  assert.deepEqual(looseEnds(labelledScene), [], 'labels: a route ends off its box');
  const grp = await run.openSession();
  const grpOpened = await grp.run(model.groupedImport(graph, 'employer', 'containers', specs));
  assert.ok(grpOpened.ok, `grp import: ${grpOpened.error}`);
  const grpShown = await grp.run({op: 'filter', hide: labelHide});
  const grpGroups = grpShown.scene.nodes.filter(n => n.container);
  assert.ok(grpGroups.length > 5);
  const grpOne = await grp.run({op: 'toggle', nodeId: grpGroups[0].id});
  assert.ok(grpOne.ok, `toggle: ${grpOne.error}`);
  const box = grpOne.scene.nodes.find(n => n.id === grpGroups[0].id);
  assert.equal(box.collapsed, true);
  assert.equal(box.hiddenCount, grpGroups[0].childCount, 'a collapsed box says how many it holds');
  assert.deepEqual(looseEnds(grpOne.scene), [], 'one group collapsed: a route ends off its box');
  let lastAnswer = grpOne;
  for (const g of grpGroups.slice(1)) { lastAnswer = await grp.run({op: 'toggle', nodeId: g.id}); assert.ok(lastAnswer.ok); }
  assert.equal(lastAnswer.scene.nodes.filter(n => n.collapsed).length, grpGroups.length);
  assert.ok(lastAnswer.scene.routes.some(r => r.weight > 1), 'edges between collapsed boxes are aggregated');
  assert.deepEqual(looseEnds(lastAnswer.scene), [], 'every group collapsed: a route ends off its box');
  const staleToggle = await grp.run({op: 'toggle', nodeId: grpGroups[0].id, expectedLayoutVersion: 0});
  assert.equal(staleToggle.ok, false); assert.match(staleToggle.error, /stale/i);
  for (const g of grpGroups) lastAnswer = await grp.run({op: 'toggle', nodeId: g.id});
  assert.equal(lastAnswer.collapsedIds.length, 0);
  assert.equal(lastAnswer.scene.nodes.filter(n => n.container).length, grpGroups.length, 'expanded again');
  // Swimlanes: since #727 the engine collapses a lane too (it refused "Container is not visible" before); the page offers no control for it.
  const lanes = await run.openSession();
  await lanes.run(model.groupedImport(graph, 'employer', 'lanes'));
  const laneToggle = await lanes.run({op: 'toggle', nodeId: `membership:employer/${model.membershipsOf(graph, 'employer').groups[0].id}`});
  assert.ok(laneToggle.ok, `a lane toggle: ${laneToggle.error}`);

  {
    // Layered second groupings: nested containers, outlines (soft second dimension), lanes; award nodes beside; every route end on a box.
    const onAwards = model.hideSet(config.aspects, new Set(['advisor', 'influence', 'awards']), true);
    for (const mode of ['nested', 'hulls', 'lanes']) {
      const g = await run(model.groupedImport(graph, 'employer', 'containers', undefined, {relation: 'field of work', mode}));
      assert.ok(g.ok, `second grouping ${mode}: ${g.error ?? g.message}`);
      const f = await run(model.filterRequest(g.snapshot, onAwards));
      const sc = (await run({op: 'scene', snapshot: f.snapshot})).scene;
      assert.equal(sc.nodes.filter(n => n.kind === 'award').length, 30, `${mode}: award nodes beside the groups`);
      assert.deepEqual(looseEnds(sc), [], `${mode}: a route ends off its box`);
      if (mode === 'nested') assert.ok(sc.nodes.filter(n => n.container).length > 15, 'nested: containers inside containers');
      if (mode === 'hulls') assert.ok((sc.membershipHulls ?? []).length > 5, 'hulls: outlines of the second dimension');
      if (mode === 'lanes') assert.ok((sc.membershipLanes ?? []).length > 5, 'lanes: lanes of the second dimension');
    }
  }

  const incident = (id, k) => graph.edges.filter(e => e.kind === k && e.source === id).map(e => e.target);
  // --- Groupings: the people grouped by each relation, as containers and as swimlanes; every person is still one box, routes meet boxes.
  const advisorInfluence = model.hideSet(config.aspects, new Set(['advisor', 'influence']), true);
  for (const relation of config.lenses.map(l => l.relation).filter(r => r !== 'doctoral advisor')) {
    for (const as of ['containers', 'lanes']) {
      const grouped = await run(model.groupedImport(graph, relation, as));
      assert.ok(grouped.ok, `grouping ${relation} as ${as}: ${grouped.error ?? grouped.message}`);
      const filtered = await run(model.filterRequest(grouped.snapshot, advisorInfluence));
      assert.ok(filtered.ok, `grouping ${relation} as ${as}, filter: ${filtered.error}`);
      const sc = (await run({op: 'scene', snapshot: filtered.snapshot})).scene;
      assert.deepEqual(looseEnds(sc), [], `grouping ${relation} as ${as}: a route ends off its box`);
      assert.equal(sc.nodes.filter(n => !n.container).length, persons.length, `grouping ${relation} as ${as}: every person is one box`);
      if (as === 'containers') {
        const groups = sc.nodes.filter(n => n.container);
        assert.ok(groups.length > 1, `grouping ${relation}: containers`);
        // Independent reading: a container holds a person only if the person has that relation to the group's node.
        for (const c of groups) for (const n of sc.nodes.filter(x => x.parentId === c.id)) assert.ok(incident(n.id, relation).includes(c.id.split('/').pop()), `${n.id} is in ${c.id} without the relation`);
      } else assert.ok((sc.membershipLanes ?? []).length > 1, `grouping ${relation}: lanes`);
    }
  }

  // --- Questions, against an independent reading of the dataset.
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
  assert.deepEqual(looseEnds(lineScene), [], 'lineages: a route ends off its box');
  assert.equal(lineScene.routes.length, graph.edges.filter(e => e.kind === 'doctoral advisor').length, 'lineages: advisor edges');
  assert.equal(lineScene.buses.length, graph.buses.length, 'lineages: lines');
  const direction = new Map(lineScene.routes.map(r => [r.id, [r.source, r.target]]));
  for (const e of graph.edges.filter(x => x.kind === 'doctoral advisor')) assert.deepEqual(direction.get(e.id), [e.source, e.target], `${e.id}: logical direction`);

  // --- Lenses: groups from each relation; a person in several groups is one box and references; the held person stays.
  const session = run.openSession();
  let last = null;
  for (const lens of config.lenses) {
    const request = model.lensRequest(graph, lens, {...(last ? {carry: true, focus: 'q40904'} : {}), measure: t => t.length * 7});
    const answer = session.run(request);
    assert.ok(answer.ok, `lens ${lens.id}: ${answer.error}`);
    const o = answer.overview;
    const kindOf = i => o.kinds[o.kind[i]];
    o.ids.forEach((_, i) => { if (kindOf(i) !== 'group') assert.ok(o.boxWidth[i] >= o.labels[i].length * 7 + 12, `lens ${lens.id}: the box of "${o.labels[i]}" is ${o.boxWidth[i]} wide`); });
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
    // What the page does when a stub is pressed: open the neighbours at that stub.
    const grown = await drive({op: 'expandScope', at: [first.stubs[0]], hops: 1});
    assert.ok(grown.ok, `expandScope: ${grown.error} ${grown.message ?? ''}`);
    const second = s.run({op: 'scene'}).scene;
    return {first, second};
  };
  const one = await around();
  assert.ok(one.first.nodes.some(n => n.id === config.around.anchor));
  assert.ok((one.first.stubs ?? []).length > 0, 'around: a partial graph has stubs at its edge');
  for (const sc of [one.first, one.second]) assert.deepEqual(looseEnds(sc), [], 'around: a route ends off its box');
  const members = sc => sc.nodes.filter(n => !(sc.stubs ?? []).includes(n.id)).length;
  console.log(`explorer around: ${members(one.first)} members and ${one.first.stubs.length} stubs, then ${members(one.second)} members and ${(one.second.stubs ?? []).length} stubs`);
  assert.ok(members(one.second) > members(one.first), 'around: opening a neighbourhood adds members');
  const two = await around();
  assert.equal(JSON.stringify(two), JSON.stringify(one), 'around: output differs on a second run');
  console.log('explorer: aspects, questions, lineages, lenses and the partial graph checked against the dataset');
}
