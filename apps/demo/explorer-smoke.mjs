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
      assert.deepEqual(looseEnds(scene), [], `aspects ${[...on]} (compact ${compact}): a route ends off its box`);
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
  // Swimlanes cannot be collapsed: the engine refuses (the page offers no control for it).
  const lanes = await run.openSession();
  await lanes.run(model.groupedImport(graph, 'employer', 'lanes'));
  const refused = await lanes.run({op: 'toggle', nodeId: `membership:employer/${model.membershipsOf(graph, 'employer').groups[0].id}`});
  assert.equal(refused.ok, false, 'a lane toggle is refused');

  // --- Organic with groups = the engine's overview: groups open or shut, aggregated edges with counts, every edge end on a box or disc.
  for (const relation of ['employer', 'field of work']) {
    const lens = config.lenses.find(l => l.relation === relation);
    const orgOn = new Set(['advisor', 'influence']);
    const {ids: groupIds, roots} = model.organicGroupIds(graph, lens, config.aspects, orgOn);
    const sess = await run.openSession();
    const all = await sess.run(model.organicGroupRequest(graph, lens, config.aspects, orgOn, {open: groupIds, roots, carry: false}));
    assert.ok(all.ok, `organic grouping ${relation}: ${all.error}`);
    const o = all.overview, kindOf = i => o.kinds[o.kind[i]];
    assert.equal(o.ids.filter((_, i) => kindOf(i) === 'person').length + (o.references?.reference?.length ?? 0), o.ids.filter((_, i) => kindOf(i) !== 'group').length);
    assert.equal(o.ids.filter((_, i) => kindOf(i) === 'group').length >= groupIds.length, true, `${relation}: groups present`);
    assert.deepEqual(o.cut.collapsed, [], `${relation}: all open`);
    const ends = ov => { const bad = []; for (let k = 0; k < ov.edges.length; k++) { const i = ov.edges[k]; if (!(i >= 0 && i < ov.ids.length)) bad.push(k); } return bad; };
    assert.deepEqual(ends(o), [], `${relation}: an edge end names no entry`);
    // Every person drawn once has its box inside its group's disc; the edges' ends are those entries (centres lie in their box or disc).
    const first = await sess.run(model.organicGroupRequest(graph, lens, config.aspects, orgOn, {open: [], roots, carry: true}));
    assert.ok(first.ok, first.error);
    const c = first.overview;
    assert.equal(c.cut.collapsed.length, groupIds.length, `${relation}: every group shut`);
    assert.deepEqual(ends(c), [], `${relation}: shut: an edge end names no entry`);
    assert.ok(c.edgeWeight && c.edgeWeight.length === c.edges.length / 2, 'edge weights, one per edge');
    assert.ok(c.edgeWeight.every(w => w >= 1));
    // Opening one group keeps the places of the others (the overview carries them).
    const one = groupIds[0];
    const opened = await sess.run(model.organicGroupRequest(graph, lens, config.aspects, orgOn, {open: [one], roots, carry: true}));
    assert.ok(opened.ok, opened.error);
    const q = opened.overview, where = new Map(c.ids.map((id, i) => [id, [c.x[i], c.y[i], c.r[i]]]));
    let kept = 0, total = 0;
    q.ids.forEach((id, i) => { if (id !== one && where.has(id)) { total++; if (where.get(id)[0] === q.x[i] && where.get(id)[1] === q.y[i]) kept++; } });
    assert.equal(kept, total, `${relation}: opening one group moved others`);
    assert.ok(!q.cut.collapsed.includes(q.ids.indexOf(one)) && q.cut.collapsed.length === groupIds.length - 1, `${relation}: one group open`);
    // Same request again: identical places.
    const again = await sess.run(model.organicGroupRequest(graph, lens, config.aspects, orgOn, {open: [one], roots, carry: true}));
    assert.deepEqual([...again.overview.x], [...q.x], `${relation}: second run differs`);
  }

  // --- Other aspects' nodes beside groups, and second groupings.
  {
    const lens = config.lenses.find(l => l.relation === 'employer'), inner = config.lenses.find(l => l.relation === 'field of work');
    const kindsOf = o => { const k = {}; o.ids.forEach((_, i) => { const n = o.kinds[o.kind[i]]; k[n] = (k[n] ?? 0) + 1; }); return k; };
    for (const [name, aspectIds, innerLens] of [['awards', ['advisor', 'influence', 'awards'], null], ['all aspects', config.aspects.map(a => a.id), null], ['nested field, awards', ['advisor', 'influence', 'awards'], inner]]) {
      const on = new Set(aspectIds);
      const {ids, roots} = model.organicGroupIds(graph, lens, config.aspects, on, innerLens);
      const sess = await run.openSession();
      const measure = t => t.length * 7;
      const req = model.organicGroupRequest(graph, lens, config.aspects, on, {open: ids, roots, carry: false, inner: innerLens, measure});
      const o = (await sess.run(req)).overview, k = kindsOf(o);
      // Every box is as wide as its label needs (the engine sizes it from the row the page measured; a reference gets the widest of the referenced people).
      o.ids.forEach((id, i) => { if (o.kinds[o.kind[i]] === 'group') return; assert.ok(o.boxWidth[i] >= measure(o.labels[i]) + 12, `${name}: the box of "${o.labels[i]}" is ${o.boxWidth[i]} wide, its text ${measure(o.labels[i])}`); });
      for (const kind of config.aspects.filter(a => on.has(a.id)).flatMap(a => a.nodeKinds)) assert.equal(k[kind], graph.nodes.filter(n => n.kind === kind).length, `${name}: ${kind} nodes beside the groups`);
      assert.equal(k.person, persons.length, `${name}: every person once`);
      const drawn = o.edges.length / 2;
      // The overview keeps one line per ordered pair of nodes and adds the counts in `edgeWeight`: edges of different kinds between the same two nodes
      // (an employer that is also where the person studied; a work that is also the field) are one line. Lines = distinct pairs, weights = edges (GAPS 18).
      const pairs = new Set(req.graph.edges.map(x => `${x.source}>${x.target}`));
      assert.equal(drawn, pairs.size, `${name}: edges wanted ${req.graph.edges.length}, distinct pairs ${pairs.size}, drawn ${drawn}`);
      assert.equal(o.edgeWeight ? [...o.edgeWeight].reduce((a, b) => a + b, 0) : drawn, req.graph.edges.length, `${name}: the counts add up to every edge`);
      const shut = await sess.run(model.organicGroupRequest(graph, lens, config.aspects, on, {open: [], roots, carry: true, inner: innerLens}));
      assert.equal(kindsOf(shut.overview).award ?? 0, k.award ?? 0, `${name}: shut: awards still beside the groups`);
      assert.ok(shut.overview.cut.collapsed.length > 10, `${name}: groups shut`);
    }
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

  // --- The organic drawing of the aspects that are on: a graph of those kinds, routes meet boxes, the same twice.
  const organicOn = new Set(['advisor', 'influence']);
  const organic = await run(model.organicImport(graph, config.aspects, organicOn));
  assert.ok(organic.ok, `organic: ${organic.error}`);
  const organicScene = (await run({op: 'scene', snapshot: organic.snapshot})).scene;
  assert.deepEqual(looseEnds(organicScene), [], 'organic: a route ends off its box');
  assert.equal(organicScene.nodes.length, persons.length);
  assert.equal(organicScene.routes.length, graph.edges.filter(e => ['doctoral advisor', 'influenced by'].includes(e.kind)).length, 'organic: edges');
  assert.equal(JSON.stringify(await run(model.organicImport(graph, config.aspects, organicOn))), JSON.stringify(organic), 'organic: output differs on a second run');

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
    const grown = await drive({op: 'expandScope', at: [config.around.anchor], hops: 1, edgeTypes: ['employer']});
    assert.ok(grown.ok, `expandScope: ${grown.error} ${grown.message ?? ''}`);
    const second = s.run({op: 'scene'}).scene;
    return {first, second};
  };
  const one = await around();
  assert.ok(one.first.nodes.some(n => n.id === config.around.anchor));
  assert.ok((one.first.openEnds ?? []).length > 0, 'around: a partial graph has open ends');
  for (const sc of [one.first, one.second]) assert.deepEqual(looseEnds(sc), [], 'around: a route ends off its box');
  assert.ok(one.second.nodes.length > one.first.nodes.length, 'around: opening a neighbourhood adds nodes');
  const two = await around();
  assert.equal(JSON.stringify(two), JSON.stringify(one), 'around: output differs on a second run');
  console.log('explorer: aspects, questions, lineages, lenses and the partial graph checked against the dataset');
}
