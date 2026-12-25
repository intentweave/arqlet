// Smoke test of the built demo page (ADR 0047, section 7). Node 24+. Run `sh apps/demo/build.sh` (or `node apps/demo/build.mjs`) first.
// It loads the built folder, runs every tour step's requests through the shipped module, checks each answer and that a second
// run gives identical output, and checks the folder: no cross-origin isolation, notices, links, figures, size budget.
// Provisional.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {existsSync, readFileSync, readdirSync, statSync} from 'node:fs';
import {join, relative} from 'node:path';
import {pathToFileURL} from 'node:url';
import {explorerSmoke} from './explorer-smoke.mjs';
import {missingFooterLinks} from './check-links.mjs';

const root = join(import.meta.dirname, '..', '..');
const dist = join(import.meta.dirname, 'generated');
// The unbundled modules (build.mjs stages them); what the browser loads is the bundles in `dist`.
const mods = join(root, 'target', 'demo-modules');
if (!existsSync(join(dist, 'meta.json'))) throw Error('apps/demo/generated is missing: run `sh apps/demo/build.sh` first');
const read = (...p) => readFileSync(join(dist, ...p), 'utf8');
const readJson = (...p) => JSON.parse(read(...p));

const meta = readJson('meta.json');
const tour = readJson('tour.json');
const datasets = readJson('datasets.json');
const figures = readJson('figures.json');

// The engine the page ships, loaded as the page loads it (`loadEngine({query: true})` beside its loader).
const {loadEngine} = await import(pathToFileURL(join(mods, 'vendor', 'engine-client', 'engine.js')));
const {runStep, checkStep, scopeModel, drawnIds, closure} = await import(pathToFileURL(join(mods, 'tour.js')));
const run = await loadEngine({query: true});
// The engine as the tour runner takes it: plain requests, and sessions that hold a graph between requests.
const engine = {run, openSession: () => { const s = run.openSession(); return {run: r => s.run(r), close: () => s.close()}; }};

// 1. Every step: its requests through the module, its checks, and the same output twice.
assert.ok(tour.steps.length >= 1);
for (const step of tour.steps) {
  const record = datasets.find(d => d.id === step.dataset);
  assert.ok(record, `${step.id}: dataset ${step.dataset} has no record`);
  const bytes = readFileSync(join(dist, 'data', record.file));
  assert.equal(createHash('sha256').update(bytes).digest('hex'), record.sha256, `${step.id}: dataset hash`);
  const graph = JSON.parse(bytes);
  const first = await runStep(engine, step, graph);
  assert.deepEqual(checkStep(step, first), [], `${step.id}: checks`);
  if (step.id === 'edit') {
    // The boxes the edit did not touch keep their place: every box that is not an ancestor of the node the edit hung the new one on.
    const [, before, , after, stale] = first;
    const parent = new Map(graph.nodes.map(n => [n.id, n.parentId]));
    const touched = new Set();
    for (let at = step.requests[2].sourceId; at; at = parent.get(at)) touched.add(at);
    const was = new Map(before.scene.nodes.map(n => [n.id, n]));
    const kept = after.scene.nodes.filter(n => was.has(n.id) && !touched.has(n.id));
    assert.ok(kept.length >= 20, 'the edit step compares too few boxes');
    for (const n of kept) {
      const b = was.get(n.id);
      assert.deepEqual([n.x, n.y, n.width, n.height], [b.x, b.y, b.width, b.height], `${n.id} moved although the edit did not touch it`);
    }
    assert.equal(after.scene.nodes.length, before.scene.nodes.length + 1);
    assert.equal(stale.ok, false);
    assert.match(stale.error, /stale/i, `the stale edit's refusal: ${stale.error}`);
  }
  if (step.dataset === 'arqlet-object' && step.id === 'import') {
    // The shared object (ADR 0047, 9.8): about 50 nodes and 70 edges, three levels, a cycle, a self-loop and parallel edges, as the record says.
    const parent = new Map(graph.nodes.map(n => [n.id, n.parentId]));
    const depth = id => { let d = 0; for (let at = parent.get(id); at; at = parent.get(at)) d++; return d; };
    assert.equal(Math.max(...graph.nodes.map(n => depth(n.id))), 2, 'the object is nested three levels');
    assert.ok(graph.edges.some(e => e.source === e.target), 'the object has a self-loop');
    const pairs = new Map();
    for (const e of graph.edges) pairs.set(`${e.source}>${e.target}`, (pairs.get(`${e.source}>${e.target}`) ?? 0) + 1);
    assert.ok([...pairs.values()].some(n => n > 1), 'the object has parallel edges');
    assert.ok(graph.edges.some(e => pairs.has(`${e.target}>${e.source}`)) || graph.edges.length > graph.nodes.length, 'the object has cycles');
    // Every edge is routed once, from its source to its target.
    const routes = first[1].scene.routes;
    assert.equal(routes.length, graph.edges.length);
    for (const e of graph.edges) assert.ok(routes.some(r => r.id === e.id && r.source === e.source && r.target === e.target), `${e.id}: no route in its logical direction`);
  }
  if (step.id === 'strategies') {
    // Three layouts of one graph: the same boxes and edges in each, and three different drawings.
    const [, layered, , organic, , octilinear] = first;
    const ids = a => a.scene.nodes.map(n => n.id).sort().join();
    assert.equal(ids(organic), ids(layered)); assert.equal(ids(octilinear), ids(layered));
    for (const a of [organic, octilinear]) assert.equal(a.scene.routes.length, layered.scene.routes.length);
    const sig = a => JSON.stringify(a.scene.nodes.map(n => n.bounds));
    assert.notEqual(sig(organic), sig(layered)); assert.notEqual(sig(octilinear), sig(layered)); assert.notEqual(sig(octilinear), sig(organic));
    // The requests differ only in the strategy: the graph of the second is the dataset with a free direction and the strategy set.
    assert.equal(step.requests[2].graph.with.defaultStrategy, 'organic'); assert.equal(step.requests[4].graph.with.defaultStrategy, 'octilinear');
    // The organic drawing has curved edges (#1110) and soft group hulls (#1107): the edges are valid and none is orthogonal, and every leaf of a group lies inside its hull.
    assert.equal(step.requests[2].graph.with.defaultRouting, 'curve');
    assert.ok(organic.scene.routes.every(r => !r.invalid), 'the curved routes are valid');
    assert.ok(organic.scene.routes.some(r => r.points.some((p, i, all) => i && Math.abs(p.x - all[i - 1].x) > 0.5 && Math.abs(p.y - all[i - 1].y) > 0.5)), 'the organic routes are curves');
    const {bubbleHulls} = await import(pathToFileURL(join(mods, 'vendor', 'viewer', 'bubble-hulls.js')));
    const nodes = new Map(organic.scene.nodes.map(n => [n.id, n]));
    const leaves = id => organic.scene.nodes.filter(n => n.parentId === id).flatMap(n => (n.container ? leaves(n.id) : [n.id]));
    const containers = organic.scene.nodes.filter(n => n.container);
    const hulls = bubbleHulls({boxes: organic.scene.nodes.filter(n => !n.container).map(n => ({id: n.id, ...n.bounds})),
      groups: containers.map(c => ({id: c.id, members: leaves(c.id)})), guides: organic.scene.routes.map(r => ({source: r.source, target: r.target, points: r.points}))});
    assert.equal(hulls.length, containers.length); assert.ok(nodes.size > 0);
    for (const h of hulls) assert.deepEqual(h.outside, [], `${h.id}: every member inside its hull`);
    assert.ok(hulls.reduce((a, h) => a + h.nonMembers.length, 0) <= 3, 'boxes of other groups inside a hull are few');
  }
  if (step.id === 'grouping') {
    // One graph, three views: the same 40 nodes and the same edge ids in each; the groups option gives nine group boxes named by the domain, the communities
    // are found by the engine (kind community) and carry weighted routes between them; the nodes are the same, the boxes are not.
    const [, flat, , , groupedBy, , , communities] = first;
    const leafIds = a => a.scene.nodes.filter(n => !a.scene.nodes.some(m => m.parentId === n.id) && !n.collapsed).map(n => n.id).sort().join();
    assert.equal(leafIds(groupedBy), leafIds(flat), 'the groups view draws the nodes of the flat view'); assert.equal(leafIds(communities), leafIds(flat), 'the communities view draws the nodes of the flat view');
    const kinds = a => [...new Set(a.scene.nodes.filter(n => a.scene.nodes.some(m => m.parentId === n.id)).map(n => n.kind))];
    assert.deepEqual(kinds(groupedBy), ['group']); assert.deepEqual(kinds(communities), ['community']);
    assert.equal(groupedBy.scene.nodes.filter(n => n.kind === 'group').length, 9, 'nine groups');
    assert.ok(communities.scene.routes.some(r => r.weight > 1), 'the communities view lifts the edges between communities into weighted routes');
    assert.ok(Object.keys(step.requests[2].options.groups).length === graph.nodes.length, 'every node has a path in the groups option');
  }
  if (step.id === 'swimlanes') {
    // Plain: pools and lanes are containers. With the option: the lanes of the shop are stripes (membershipLanes with the pool as area), no lane box is in the view,
    // the stripes have one extent along the flow and do not overlap, and every edge is routed from its source to its target in both drawings.
    const [, plain, , lanes] = first;
    for (const id of ['pool:customer', 'pool:shop', 'pool:logistics']) assert.ok(plain.scene.nodes.some(n => n.id === id && !n.parentId), `${id} is a pool`);
    for (const id of ['lane:sales', 'lane:fulfilment']) assert.equal(plain.scene.nodes.find(n => n.id === id)?.parentId, 'pool:shop', `${id} is a lane box of the shop in the plain drawing`);
    const stripes = lanes.scene.membershipLanes ?? [];
    assert.equal(stripes.length, 2, 'two stripes');
    assert.ok(stripes.every(l => l.area === 'pool:shop'), 'the pool is the area of both stripes');
    assert.ok(!lanes.scene.nodes.some(n => n.id.startsWith('lane:')), 'no lane is a box in the view');
    for (const scene of [plain.scene, lanes.scene]) for (const e of graph.edges) assert.ok(scene.routes.some(r => r.id === e.id && r.source === e.source && r.target === e.target), `${e.id}: no route in its logical direction`);
  }
  if (step.id === 'diagram-types') {
    // Four graphs of one file, each laid out by the engine: every edge routed once from its source to its target, every node drawn, whatever the diagram type adds is drawing only.
    const {decorate, ruleFindings} = await import(pathToFileURL(join(mods, 'diagrams.js')));
    const {transitionLabel} = await import(pathToFileURL(join(mods, 'vendor', 'viewer', 'state-machine.js')));
    const parts = graph.graphs;
    for (const [i, name] of [[1, 'calls'], [3, 'rules'], [7, 'cause-effect'], [9, 'state-machine']]) {
      const g = parts[name], scene = first[i].scene;
      assert.equal(scene.routes.length, g.edges.length, `${name}: one route for each edge`);
      for (const e of g.edges) assert.equal(scene.routes.filter(r => r.id === e.id && r.source === e.source && r.target === e.target).length, 1, `${name}: ${e.id} is routed once, in its logical direction`);
      // The regions of the state machine are the engine's lanes (bands, below), not boxes.
      assert.deepEqual(scene.nodes.map(n => n.id).sort(), g.nodes.filter(n => n.kind !== 'region').map(n => n.id).sort(), `${name}: every node is drawn`);
      assert.deepEqual(step.requests[i - 1].graph, {$ref: `graph.graphs.${name}`});
    }
    // 1. Call graph: the back calls are marked, and are a feedback set (the graph without them has no cycle); the recursion of walk and visit and the self-call are among them; calls keep their count.
    const calls = parts.calls, callScene = first[1].scene, back = callScene.routes.filter(r => r.back);
    assert.equal(step.requests[0].options.markBackEdges, true);
    assert.ok(back.length >= 2, 'back calls are marked');
    assert.ok(back.some(r => r.source === 'visit' && r.target === 'visit'), 'the self-call is a back call');
    assert.ok(back.some(r => ['walk', 'visit'].includes(r.source) && ['walk', 'visit'].includes(r.target) && r.source !== r.target), 'one call of the mutual recursion is a back call');
    const kept = calls.edges.filter(e => !back.some(r => r.id === e.id)), indegree = new Map(calls.nodes.map(n => [n.id, 0]));
    for (const e of kept) indegree.set(e.target, indegree.get(e.target) + 1);
    const queue = [...indegree].filter(([, d]) => d === 0).map(([id]) => id); let removed = 0;
    while (queue.length) { const id = queue.pop(); removed++; for (const e of kept.filter(e => e.source === id)) { indegree.set(e.target, indegree.get(e.target) - 1); if (indegree.get(e.target) === 0) queue.push(e.target); } }
    assert.equal(removed, calls.nodes.length, 'without the marked calls the graph has no cycle');
    for (const e of calls.edges) assert.equal(callScene.routes.find(r => r.id === e.id).weight, e.weight, `${e.id}: the route carries the call count`);
    assert.ok(!first[3].scene.routes.some(r => r.back) && !first[7].scene.routes.some(r => r.back), 'only the call graph and the state machine ask for back edges');
    const ctx = (i, extra = {}) => ({scene: first[i].scene, sheet: {}, dataset: graph, answers: first, ...extra});
    const callDecor = decorate('callGraph', ctx(1));
    assert.equal(callDecor.preset, 'callGraph'); assert.equal(callDecor.scene, callScene, 'the decoration does not touch the scene');
    // The meta information of the functions: parameters with types, async flag, namespace and the calls received (the sum of the incoming counts, 1 for the entry) are in the data,
    // the request's rows say them (the same labels as the page's callRows), the async functions have their own kind, and the scene holds every row of every box and a label per call.
    const {callRows} = await import(pathToFileURL(join(mods, 'diagrams.js')));
    const incoming = id => calls.edges.filter(e => e.target === id).reduce((sum, e) => sum + e.weight, 0) || 1;
    const sent = step.requests[0].options.nodeRows, labelled = step.requests[0].options.edgeLabels;
    for (const n of calls.nodes) {
      assert.equal(n.calls, incoming(n.id), `${n.id}: the call count is the sum of its incoming calls`);
      assert.ok(n.module && n.params.length > 0 && typeof n.async === 'boolean', `${n.id}: namespace, parameters and async flag`);
      assert.ok(n.params.every(p => p.name && p.type), `${n.id}: every parameter has a type`);
      assert.equal(n.kind, n.async ? 'asyncFunction' : 'function', `${n.id}: the kind says async`);
      assert.deepEqual(sent[n.id].map(r => [r.id, r.label]), callRows(n).map(r => [r.id, r.label]), `${n.id}: the rows of the request are the data's`);
      const box = callScene.nodes.find(b => b.id === n.id);
      assert.deepEqual(box.rows.map(r => r.label), callRows(n).map(r => r.label), `${n.id}: the scene has every row of the box`);
      for (const r of box.rows) assert.ok(r.bounds.x >= box.bounds.x && r.bounds.x + r.bounds.width <= box.bounds.x + box.bounds.width + 0.5 && r.bounds.y >= box.bounds.y && r.bounds.y + r.bounds.height <= box.bounds.y + box.bounds.height + 0.5, `${n.id}: row ${r.id} is inside its box`);
    }
    for (const e of calls.edges) assert.equal(labelled[e.id].text, String(e.weight), `${e.id}: the label is the count`);
    assert.equal(callScene.labels.filter(l => l.kind !== 'node').length, calls.edges.length, 'every call has its label');
    assert.equal(callScene.routes.filter(r => r.source === 'visit' && r.target === 'visit').length, 1, 'the self-call is routed once');
    assert.ok(callDecor.text.some(t => t.includes('Function load: (path: str, strict: bool), ingest, async, called 1 time')), 'the text view lists the meta information');
    // 2. Rule graph: the findings the two queries give are what the graph says (computed here from its edges), and the overlay names elements that exist.
    const rules = parts.rules, writers = id => rules.edges.filter(e => e.kind === 'writes' && e.target === id);
    const conflictOracle = rules.nodes.filter(n => n.kind === 'field' && writers(n.id).length > 1).map(n => n.id).sort();
    const uncheckedOracle = rules.nodes.filter(n => n.kind === 'rule' && !rules.edges.some(e => e.kind === 'reads' && e.target === n.id)).map(n => n.id).sort();
    assert.deepEqual(first[4].rows.map(r => r[0]), conflictOracle); assert.equal(conflictOracle.length, 1, 'one conflict');
    assert.deepEqual(first[5].rows.map(r => r[0]), uncheckedOracle); assert.equal(uncheckedOracle.length, 1, 'one unchecked rule');
    const findings = ruleFindings(rules, first[4].rows, first[5].rows);
    assert.deepEqual(findings.map(f => f.kind), ['conflict', 'unchecked']);
    const ruleDecor = decorate('ruleDependencies', ctx(3, {show: {scene: 3, with: [4, 5]}}));
    assert.deepEqual(ruleDecor.unknown, [], 'every element a finding names is in the drawing');
    assert.deepEqual([...ruleDecor.marked].sort(), [...new Set(findings.flatMap(f => f.elements))].sort());
    assert.equal(JSON.stringify(ruleDecor.scene.nodes), JSON.stringify(first[3].scene.nodes), 'the overlay moves no box');
    assert.equal(JSON.stringify(ruleDecor.scene.routes), JSON.stringify(first[3].scene.routes), 'the overlay moves no route');
    assert.ok(ruleDecor.scene.labels.some(l => l.id === `finding:${findings[0].elements[1]}`), 'the conflict is labelled at its writing edge');
    // 3. Cause-effect graph: the causes are in the first layer and the effects in the last (the option the preset expects), and every column of the decision table agrees with the
    // gates (an evaluation of the graph written here, over every completion of the causes the column leaves open), the constraint holds, and every valid combination has a column.
    const ce = parts['cause-effect'], hints = step.requests[6].options.layerHints, ceScene = first[7].scene;
    assert.deepEqual(hints, Object.fromEntries(ce.nodes.filter(n => n.kind !== 'gate').map(n => [n.id, n.kind === 'cause' ? 'first' : 'last'])), 'layerHints as the preset expects');
    const left = id => ceScene.nodes.find(n => n.id === id).bounds.x;
    assert.equal(new Set(ce.nodes.filter(n => n.kind === 'cause').map(n => left(n.id))).size, 1, 'one layer of causes');
    assert.equal(new Set(ce.nodes.filter(n => n.kind === 'effect').map(n => left(n.id))).size, 1, 'one layer of effects');
    const valueOf = (id, at) => {
      const n = ce.nodes.find(n => n.id === id);
      if (n.kind === 'cause') return at[id];
      const inputs = ce.edges.filter(e => e.target === id).map(e => valueOf(e.source, at));
      return n.kind === 'effect' ? inputs[0] : n.label === 'AND' ? inputs.every(Boolean) : n.label === 'OR' ? inputs.some(Boolean) : !inputs[0];
    };
    const causes = ce.nodes.filter(n => n.kind === 'cause').map(n => n.id), effects = ce.nodes.filter(n => n.kind === 'effect').map(n => n.id);
    const table = graph.decisionTable, assignments = [...Array(1 << causes.length).keys()].map(k => Object.fromEntries(causes.map((c, j) => [c, !!(k >> j & 1)])));
    assert.deepEqual(table.causes.map(c => c.id), causes); assert.deepEqual(table.effects.map(e => e.id), effects);
    const valid = at => graph.constraints.every(c => c.type !== 'R' || !at[c.members[0]] || at[c.members[1]]);   // R: the first member requires the second
    const matches = (col, at) => Object.entries(col.causes).every(([c, v]) => v === null || at[c] === v);
    for (const col of table.columns) {
      const open = assignments.filter(at => matches(col, at) && valid(at));
      assert.ok(open.length > 0, `${col.id}: some valid combination fits`);
      for (const [e, v] of Object.entries(col.effects)) for (const at of open) assert.equal(valueOf(e, at), v, `${col.id}: ${e} is ${v} for ${JSON.stringify(at)}`);
    }
    for (const at of assignments.filter(valid)) for (const e of effects) assert.ok(table.columns.some(col => matches(col, at) && e in col.effects), `${e} has a column for ${JSON.stringify(at)}`);
    const ceDecor = decorate('causeEffect', ctx(7));
    assert.deepEqual(ceDecor.unknown, []); assert.equal(ceDecor.table.columns.length, table.columns.length); assert.equal(ceDecor.table.rows.length, causes.length + effects.length);
    assert.equal(JSON.stringify(ceDecor.scene.nodes), JSON.stringify(ceScene.nodes), 'the bracket moves no box');
    assert.equal(JSON.stringify(ceDecor.scene.routes.slice(0, ceScene.routes.length)), JSON.stringify(ceScene.routes), 'the flow routes stay the engine\'s');
    assert.deepEqual(ceDecor.scene.routes.slice(ceScene.routes.length).map(r => [r.id, r.kind]), graph.constraints.map(c => [c.id, 'constraint']));
    // 4. State machine (#1007): every transition is routed once in its logical direction (checked above for all four graphs), the transitions marked as back edges are a feedback set
    // (the rest is acyclic) and include the self-transition and the return from Rejected, the members of each region lie inside its band, and every transition with a text has its label.
    const sm = parts['state-machine'], smScene = first[9].scene, smBack = smScene.routes.filter(r => r.back), model = graph.stateMachine;
    assert.ok(step.requests[8].options.markBackEdges && step.requests[8].options.swimlanes.kinds.includes('region'));
    assert.ok(smBack.some(r => r.source === 'draft' && r.target === 'draft'), 'the self-transition is marked');
    assert.ok(smBack.length >= 2 && smBack.length < sm.edges.length / 2, `${smBack.length} back transitions`);
    const keptSm = sm.edges.filter(e => e.source !== e.target && !smBack.some(r => r.id === e.id)), degree = new Map(sm.nodes.filter(n => n.kind !== 'region').map(n => [n.id, 0]));
    for (const e of keptSm) degree.set(e.target, degree.get(e.target) + 1);
    const ready = [...degree].filter(([, d]) => d === 0).map(([id]) => id); let done = 0;
    while (ready.length) { const id = ready.pop(); done++; for (const e of keptSm.filter(e => e.source === id)) { degree.set(e.target, degree.get(e.target) - 1); if (degree.get(e.target) === 0) ready.push(e.target); } }
    assert.equal(done, degree.size, 'without the marked transitions the state machine has no cycle');
    assert.equal(smScene.membershipLanes.length, sm.nodes.filter(n => n.kind === 'region').length, 'one band for each region');
    for (const lane of smScene.membershipLanes) {
      const members = sm.nodes.filter(n => n.parentId === lane.group);
      assert.ok(members.length > 0);
      for (const n of members) {
        const b = smScene.nodes.find(x => x.id === n.id).bounds;
        assert.ok(b.x >= lane.rect.x - 0.5 && b.x + b.width <= lane.rect.x + lane.rect.width + 0.5 && b.y >= lane.rect.y - 0.5 && b.y + b.height <= lane.rect.y + lane.rect.height + 0.5, `${n.id} lies inside the band ${lane.label}`);
      }
    }
    for (const [id, rows] of Object.entries(step.requests[8].options.nodeRows)) {   // the first row of a box is its title: the name of the state, then its actions
      const actions = ['entry', 'do', 'exit'].flatMap(k => [model.states[id][k] ?? []].flat().map((_, i) => [i ? `${k}.${i + 1}` : k, k]));
      assert.deepEqual(rows.map(r => r.id), ['title', ...actions.map(a => a[0])], `${id}: title, then its actions`);
      assert.deepEqual(rows.slice(1).map(r => r.compartment), actions.map(a => a[1]), `${id}: each action row names its compartment`);
      assert.equal(rows[0].label, sm.nodes.find(n => n.id === id).label);
      assert.deepEqual(smScene.nodes.find(n => n.id === id).rows.map(r => r.label).slice(1), rows.slice(1).map(r => r.label), `${id}: the scene has the rows`);
    }
    const texted = sm.edges.filter(e => transitionLabel(model.transitions[e.id]) !== '');
    assert.ok(texted.length >= 15, 'transitions have texts');
    for (const e of texted) assert.equal(smScene.labels.filter(l => l.id === e.id).map(l => l.text).join(), transitionLabel(model.transitions[e.id]), `${e.id}: the label is trigger [guard] / effect`);
    assert.equal(smScene.labels.filter(l => l.kind === 'edge').length, texted.length, 'no other transition has a label');
    assert.equal(sm.nodes.filter(n => n.kind === 'final').length, 1);
    // The fold (#1150, provisional): request 10 folds the entry of Capture on the snapshot of request 8; only that box changes (smaller, its two entry rows become the header
    // `entry (2)`), no edge loses its direction, and the page's click does the same request: the same request on a stale revision is refused.
    {
      const folded = first[11].scene, was = smScene.nodes.find(n => n.id === 'capture'), now = folded.nodes.find(n => n.id === 'capture');
      assert.deepEqual(was.rows.map(r => r.id), ['title', 'entry', 'entry.2', 'exit']);
      assert.deepEqual(now.rows.map(r => [r.id, r.label, r.folded ?? false]), [['title', 'Capture', false], ['compartment:entry', 'entry (2)', true], ['exit', 'exit / releaseHold', false]]);
      assert.ok(now.bounds.height < was.bounds.height, `the box of Capture gets smaller (${was.bounds.height} to ${now.bounds.height})`);
      assert.equal(folded.routes.length, smScene.routes.length);
      for (const e of sm.edges) assert.equal(folded.routes.filter(r => r.id === e.id && r.source === e.source && r.target === e.target).length, 1, `${e.id}: still routed once, in its logical direction`);
      assert.deepEqual(folded.nodes.map(n => n.id).sort(), smScene.nodes.map(n => n.id).sort());
      const at = first[8].snapshot, stale = await run({op: 'measure', snapshot: at, expectedRevision: at.revision + 1, expectedLayoutVersion: at.layoutVersion, foldCompartments: {capture: {entry: true}}});
      assert.equal(stale.ok, false, 'a stale revision is refused');
      const unfolded = await run({op: 'measure', snapshot: first[10].snapshot, expectedRevision: first[10].snapshot.revision, expectedLayoutVersion: first[10].snapshot.layoutVersion, foldCompartments: {capture: {entry: false}}});
      assert.equal(unfolded.ok, true, unfolded.error);
      const back = (await run({op: 'scene', snapshot: unfolded.snapshot})).scene.nodes.find(n => n.id === 'capture');
      assert.deepEqual(back.rows.map(r => r.id), was.rows.map(r => r.id)); assert.equal(back.bounds.height, was.bounds.height, 'unfolding restores the size');
      assert.ok(decorate('stateMachine', ctx(11)).text.some(t => t.startsWith('State Capture in Payment: entry (2), exit / releaseHold')), 'the text view lists the folded header');
    }
    const smDecor = decorate('stateMachine', ctx(9));
    assert.equal(smDecor.preset, 'stateMachine'); assert.equal(smDecor.scene, smScene, 'the decoration does not touch the scene');
    assert.ok(smDecor.text.some(t => t.startsWith('State Draft in Order: entry / openCart, do / autosave, exit / lockCart')), 'the text view lists the states with their actions');
    assert.ok(smDecor.text.at(-1).includes('Rejected to Draft: revise (against the flow)'), 'the text view lists the transitions');
  }
  // The section's drawings of the layered views (ports, side nodes, groups, lanes): no line crosses a box that is not one of its ends (0 line-node hits, the engine's metrics).
  if (['import', 'edit', 'query', 'drill-down', 'grouping', 'swimlanes', 'diagram-types'].includes(step.id)) {
    for (const [k, a] of first.entries()) {
      if (!a.scene || step.requests[k].op !== 'scene') continue;
      const drawing = {nodes: a.scene.nodes.map(n => ({id: n.id, parentId: n.parentId ?? null, container: n.container, ...n.bounds})),
        edges: a.scene.routes.map(r => ({id: r.id, source: r.source, target: r.target, points: r.points}))};
      const m = await run({op: 'metrics', drawing});
      assert.equal(m.ok, true, `${step.id} answer ${k}: metrics: ${m.error}`);
      // The gates of a cause-effect graph are discs inscribed in their boxes (shape circle): a route that ends on the disc may pass the corner of the box, which the
      // engine's metric counts. For that drawing the hits are counted against the disc, as the viewer's own test does (packages/viewer/cause-effect.test.mjs).
      const round = new Set((graph.graphs?.['cause-effect']?.nodes ?? []).filter(n => n.shape === 'circle').map(n => n.id));
      if (step.id === 'diagram-types' && k === 7) {
        const hits = (a, b, r, disc) => {
          if (disc) {
            const [cx, cy, rad] = [r.x + r.width / 2, r.y + r.height / 2, Math.min(r.width, r.height) / 2 - 0.5], dx = b.x - a.x, dy = b.y - a.y, len2 = dx * dx + dy * dy;
            const t = len2 ? Math.max(0, Math.min(1, ((cx - a.x) * dx + (cy - a.y) * dy) / len2)) : 0;
            return Math.hypot(a.x + t * dx - cx, a.y + t * dy - cy) < rad;
          }
          let [t0, t1] = [0, 1]; const dx = b.x - a.x, dy = b.y - a.y;
          for (const [p, q] of [[-dx, a.x - r.x - 0.5], [dx, r.x + r.width - 0.5 - a.x], [-dy, a.y - r.y - 0.5], [dy, r.y + r.height - 0.5 - a.y]]) {
            if (p === 0) { if (q < 0) return false; } else { const t = q / p; if (p < 0) t0 = Math.max(t0, t); else t1 = Math.min(t1, t); }
          }
          return t0 < t1;
        };
        let count = 0;
        for (const r of a.scene.routes) for (let i = 1; i < r.points.length; i++) for (const n of a.scene.nodes.filter(x => !x.container)) if (hits(r.points[i - 1], r.points[i], n.bounds, round.has(n.id))) count++;
        assert.equal(count, 0, `${step.id} answer ${k}: ${count} line-node hits (gates as discs)`);
        continue;
      }
      // The state machine's pseudostates are discs and diamonds in their boxes (shapes of the graph): the hits are counted against the outline, as for the gates above.
      if (step.id === 'diagram-types' && (k === 9 || k === 11)) {
        const shapes = new Map(graph.graphs['state-machine'].nodes.map(n => [n.id, n.shape]));
        const hits = (a, b, n) => {
          const r = n.bounds, shape = shapes.get(n.id), [cx, cy] = [r.x + r.width / 2, r.y + r.height / 2], dx = b.x - a.x, dy = b.y - a.y;
          if (shape === 'circle') {
            const len2 = dx * dx + dy * dy, t = len2 ? Math.max(0, Math.min(1, ((cx - a.x) * dx + (cy - a.y) * dy) / len2)) : 0;
            return Math.hypot(a.x + t * dx - cx, a.y + t * dy - cy) < Math.min(r.width, r.height) / 2 - 0.5;
          }
          if (shape === 'polygon') {   // the diamond: |x| / (w / 2) + |y| / (h / 2) is convex along the segment, smallest at an end or where it crosses an axis through the centre
            const f = t => Math.abs(a.x + t * dx - cx) / (r.width / 2) + Math.abs(a.y + t * dy - cy) / (r.height / 2);
            return [0, 1, dx ? (cx - a.x) / dx : 0, dy ? (cy - a.y) / dy : 0].filter(t => t >= 0 && t <= 1).some(t => f(t) < 0.96);
          }
          let [t0, t1] = [0, 1];
          for (const [p, q] of [[-dx, a.x - r.x - 0.5], [dx, r.x + r.width - 0.5 - a.x], [-dy, a.y - r.y - 0.5], [dy, r.y + r.height - 0.5 - a.y]]) {
            if (p === 0) { if (q < 0) return false; } else { const t = q / p; if (p < 0) t0 = Math.max(t0, t); else t1 = Math.min(t1, t); }
          }
          return t0 < t1;
        };
        let count = 0;
        for (const r of a.scene.routes) for (let i = 1; i < r.points.length; i++) for (const n of a.scene.nodes.filter(x => !x.container)) if (hits(r.points[i - 1], r.points[i], n)) count++;
        assert.equal(count, 0, `${step.id} answer ${k}: ${count} line-node hits (pseudostates by outline)`);
        continue;
      }
      assert.equal(m.metrics.lineNodeHits, 0, `${step.id} answer ${k}: ${m.metrics.lineNodeHits} line-node hits`);
    }
  }
  if (step.id === 'drill-down') {
    // Folded, every group is one box (six); opened, Orders shows its own children and the others stay folded; nothing is lost on the way.
    const [, whole, , folded, , opened] = first;
    const tops = whole.scene.nodes.filter(n => !n.parentId).map(n => n.id);
    assert.equal(folded.scene.nodes.length, tops.length);
    assert.ok(folded.scene.nodes.every(n => n.collapsed));
    const inside = opened.scene.nodes.filter(n => n.parentId === 'orders').map(n => n.id);
    assert.ok(inside.includes('order-svc') && inside.includes('checkout'), 'Orders opened shows its children');
    assert.ok(opened.scene.nodes.filter(n => n.id !== 'orders' && tops.includes(n.id)).every(n => n.collapsed), 'the other groups stay folded');
  }
  if (step.id === 'partial') {
    // The picture and the text list come from scopeModel: every edge across the frontier has its member end among the members and its other end among the stubs.
    const m = scopeModel(first[0]);
    assert.ok(m.members.length > 1 && m.stubs.length > 0 && m.across.length > 0);
    for (const b of m.across) {
      assert.ok(m.members.includes(b.member), `${b.id}: member end ${b.member} is not a member`);
      assert.ok(m.stubs.includes(b.other), `${b.id}: other end ${b.other} is not a stub`);
      assert.ok([b.source, b.target].includes(b.member) && [b.source, b.target].includes(b.other), `${b.id}: ends do not match its source and target`);
    }
    for (const e of m.inner) assert.ok(m.members.includes(e.source) && m.members.includes(e.target), `${e.id}: an inner edge leaves the members`);
    // The scene of the scope has open ends, and after `expandScope` every earlier member is still there, where it was.
    assert.ok((first[0].scene.stubs ?? []).length > 0 && first[0].scene.stubs.every(id => m.stubs.includes(id)), 'the scope scene shows no stubs, or one that the answer does not name');
    // Members only: a stub that was opened is a member afterwards. Every earlier member is still there; whether it kept its place is a finding of
    // #1058 (the engine lays the scope out again on `expandScope`): the page counts it and says so, the test records the count.
    const was = new Map(first[0].scene.nodes.filter(n => !first[0].scene.stubs.includes(n.id)).map(n => [n.id, n.bounds]));
    const after = new Map(first[1].scene.nodes.map(n => [n.id, n.bounds]));
    assert.ok(after.size > was.size, 'expandScope added no members');
    for (const id of was.keys()) assert.ok(after.has(id), `${id} left the scope when an end was opened`);
    const kept = [...was].filter(([id, b]) => JSON.stringify(after.get(id)) === JSON.stringify(b)).length;
    console.log(`step partial: ${kept} of ${was.size} earlier members kept their position after expandScope`);
  }
  if (step.id === 'lens-expression') {
    // The step runs in a session that holds the graph: the first request gives it, no later one does.
    assert.equal(step.session, true);
    assert.ok(step.requests[0].graph && step.requests.slice(1).every(r => !('graph' in r)), 'only the first request of a session step carries the graph');
    // The seed is a query; the expected members come from a breadth-first walk over the dataset itself (not the engine's code).
    const seed = 'f0/s0';
    assert.match(step.requests[0].lenses.around.subgraph.seeds.query, /f0\/s0/);
    const near = new Map(graph.nodes.map(n => [n.id, new Set()]));
    for (const e of graph.edges) if (near.has(e.source) && near.has(e.target)) { near.get(e.source).add(e.target); near.get(e.target).add(e.source); }
    const within = hops => { let level = new Set([seed]); const seen = new Set(level); for (let h = 0; h < hops; h++) { const next = new Set(); for (const id of level) for (const o of near.get(id)) if (!seen.has(o)) { seen.add(o); next.add(o); } level = next; } return seen; };
    const induced = ids => graph.edges.filter(e => ids.has(e.source) && ids.has(e.target)).length;
    const [one, two] = first.map(a => a.overview);
    assert.deepEqual([...one.ids].sort(), [...within(1)].sort(), 'lens one hop: members differ from the walk over the dataset');
    assert.equal(one.subgraph.edges, induced(within(1)), 'lens one hop: edges differ from the induced edges');
    const members = new Set(two.ids);
    assert.ok(members.has(seed) && [...members].every(id => within(2).has(id)), 'lens two hops: a member is more than two calls from the seed');
    assert.equal(members.size, 1 + 30, 'lens two hops: the seed and the 30 added');
    assert.equal(two.subgraph.edges, induced(members), 'lens two hops: edges differ from the induced edges');
    // The same two lenses on a stateless engine (the graph in each request) give the same members: the session changes nothing but where the graph lives.
    for (const [k, a] of first.entries()) {
      const alone = await run({...step.requests[k], graph});
      assert.deepEqual(alone.overview.ids, a.overview.ids, 'a session and a stateless request must give the same members');
    }
  }
  if (step.id === 'force') {
    // The simulation the section drives (ADR 0060, #888): a scattered start cools monotonically, `rest` finishes it with every edge routed in its logical direction and no
    // box moved by the finish of a settled drawing beyond a conflict, a held box stays where it is pinned while alpha is held up, and an old id or layout version is refused.
    const {sequence, clampInto} = await import(pathToFileURL(join(mods, 'force-math.js')));
    const session = engine.openSession();
    try {
      const imported = await session.run({...step.requests[0], graph: {...graph, ...step.requests[0].graph.with}});
      assert.equal(imported.ok, true);
      const base = (await session.run({op: 'scene'})).scene;
      const expect = {expectedRevision: imported.revision, expectedLayoutVersion: imported.layoutVersion};
      const frame0 = await session.run({op: 'simulate', action: 'start', ...expect});
      assert.equal(frame0.ok, true, JSON.stringify(frame0));
      const centres = new Map(base.nodes.map(n => [n.id, [n.bounds.x + n.bounds.width / 2, n.bounds.y + n.bounds.height / 2]]));
      frame0.ids.forEach((id, k) => { assert.ok(Math.abs(frame0.x[k] - centres.get(id)[0]) < 1e-6 && Math.abs(frame0.y[k] - centres.get(id)[1]) < 1e-6, `${id}: the first frame is the drawing`); });
      const next = sequence(20261222), b = base.bounds, inputs = [];
      for (const id of frame0.ids) { const at = clampInto({x: b.x + next() * b.width, y: b.y + next() * b.height}, b); inputs.push({pin: {node: id, x: at.x, y: at.y}}, {release: id}); }
      let alpha = 1, frame = null;
      for (let calls = 0; calls < 60 && frame?.state !== 'cooled'; calls++) {
        frame = await session.run({op: 'simulate', action: 'step', id: frame0.id, steps: 14, inputs: calls === 0 ? inputs : undefined, ...expect});
        assert.equal(frame.ok, true, JSON.stringify(frame));
        assert.ok(frame.alpha <= alpha, 'alpha rose'); alpha = frame.alpha;
      }
      assert.equal(frame.state, 'cooled', 'the simulation cooled');
      const rest = await session.run({op: 'simulate', action: 'rest', id: frame0.id, ...expect});
      assert.equal(rest.ok, true, JSON.stringify(rest));
      assert.equal(rest.scene.routes.length, graph.edges.length, 'every edge is routed after the finish');
      for (const e of graph.edges) assert.ok(rest.scene.routes.some(r => r.id === e.id && r.source === e.source && r.target === e.target), `${e.id}: no route in its logical direction`);
      // The old simulation and the old layout version are refused, never applied.
      const old = await session.run({op: 'simulate', action: 'step', id: frame0.id, steps: 1, ...expect});
      assert.equal(old.ok, false);
      assert.ok(['unknownSimulation', 'stale'].includes(old.error), `an ended simulation is refused (${old.error})`);
      const now = {expectedRevision: rest.revision, expectedLayoutVersion: rest.layoutVersion};
      const again = await session.run({op: 'simulate', action: 'start', replace: true, ...now});
      assert.equal(again.ok, true);
      const stale = await session.run({op: 'simulate', action: 'step', id: again.id, steps: 1, ...expect});
      assert.equal(stale.ok, false); assert.equal(stale.error, 'stale', 'a request on the old layout version is stale');
      // A held box stays where it is pinned while alpha is held up, and the others move.
      const held = frame0.ids[0], at = {x: b.x + b.width / 2, y: b.y + b.height / 2};
      const drag = await session.run({op: 'simulate', action: 'step', id: again.id, steps: 5, inputs: [{options: {alphaTarget: 0.3}}, {reheat: 0.3}, {pin: {node: held, x: at.x, y: at.y}}], ...now});
      assert.equal(drag.ok, true, JSON.stringify(drag));
      assert.ok(Math.abs(drag.x[0] - at.x) < 1e-6 && Math.abs(drag.y[0] - at.y) < 1e-6, 'the held box stays pinned');
      assert.ok(drag.alpha >= 0.29, `alpha is held up (${drag.alpha})`);
      const stopped = await session.run({op: 'simulate', action: 'stop', id: again.id, ...now});
      assert.equal(stopped.ok, true);
    } finally { session.close(); }
    console.log('step force: the simulation cools, rest routes every edge, held boxes stay pinned, stale requests are refused');
  }
  // The beats (ADR 0047, 9.1): every index and every named node exists in the answers, and each beat's drawing is one of the step's answers.
  assert.ok(step.beats.length >= 2 && step.beats.length <= 6, `${step.id}: two to six beats`);
  for (const [k, beat] of step.beats.entries()) {
    const at = `${step.id} beat ${k}`;
    for (const i of [...beat.needs, ...(beat.prefetch ?? []), ...(beat.switch?.needs ?? [])]) assert.ok(i >= 0 && i < step.requests.length, `${at}: request ${i} does not exist`);
    for (const i of beat.needs) assert.deepEqual(closure(step, i).filter(j => !beat.needs.includes(j) && j > i), [], `${at}: a request refers to a later one`);
    const shows = [beat.show, ...(beat.switch ? [beat.switch.show] : [])];
    for (const show of shows) {
      const drawn = show.scene ?? show.overview ?? show.scope;
      assert.ok(drawn >= 0 && drawn < first.length, `${at}: draws answer ${drawn}, which does not exist`);
      const ids = drawnIds(first[drawn]);
      if (beat.camera.galaxy?.at && beat.camera.galaxy.at !== 'centre') assert.ok(ids.has(beat.camera.galaxy.at), `${at}: the camera names ${beat.camera.galaxy.at}, which answer ${drawn} does not draw`);
      for (const id of beat.camera.nodes ?? []) assert.ok(ids.has(id), `${at}: the camera names ${id}, which answer ${drawn} does not draw`);
      if (beat.camera.edge) {
        const route = first[drawn].scene.routes.find(r => r.source === beat.camera.edge[0] && r.target === beat.camera.edge[1]);
        assert.ok(route && route.points.length >= 2, `${at}: the camera names the edge ${beat.camera.edge}, which the scene does not route`);
      }
      if (beat.camera.hits) assert.ok(Object.values(first[show.highlight].shown?.nodes ?? {}).filter(Boolean).length >= 2, `${at}: the query's hits`);
    }
  }
  const second = await runStep(engine, step, graph);
  // A session's overview carries `version.epoch`, a counter of the module's sessions (it differs between two runs in one process, by design); nothing else may.
  const same = value => JSON.stringify(value, (key, v) => step.session && key === 'version' && v && 'epoch' in v ? {...v, epoch: 0} : v);
  assert.equal(same(second), same(first), `${step.id}: the same requests must give identical output`);
  console.log(`step ${step.id}: ${step.requests.length} requests, ${step.checks.length} checks passed, output identical on a second run`);
}

// 1b. The explorer's views, against the dataset.
await explorerSmoke({dist, mods, run});

// 1c. The hero image (9.10): the shared object laid out by the engine, once per sheet (signal, volt) with the same boxes and routes, every route in
// its logical direction, no id shared between the two drawings, and no placeholder left.
{
  const page = read('index.html');
  assert.ok(!page.includes('<!--hero-->'), 'the hero placeholder is still in the built page');
  const object = readJson('data', 'arqlet-object.json');
  const drawings = [...page.matchAll(/<svg[^>]*class="hero-svg"[^>]*>[\s\S]*?<\/svg>/g)].map(m => m[0]);
  assert.deepEqual(drawings.map(d => /data-sheet="(\w+)"/.exec(d)[1]), ['signal', 'volt'], 'the hero has one drawing per sheet');
  const leaves = new Set(object.nodes.filter(n => !object.nodes.some(c => c.parentId === n.id)).map(n => n.id));
  for (const d of drawings) {
    const nodes = [...d.matchAll(/data-node-id="([^"]+)"/g)].map(m => m[1]);
    assert.equal(new Set(nodes).size, leaves.size, 'the hero draws every leaf of the object');
    assert.equal([...d.matchAll(/data-container-id="orders"/g)].length > 0, true, 'the hero draws the group Orders (its camera target)');
    assert.equal(new Set([...d.matchAll(/data-route-id="([^"]+)"/g)].map(m => m[1])).size, object.edges.length, 'the hero routes every edge once');
  }
  const ids = drawings.map(d => new Set([...d.matchAll(/(?<![\w-])id="([^"]+)"/g)].map(m => m[1])));
  assert.equal([...ids[0]].filter(i => ids[1].has(i)).length, 0, 'the two hero drawings share an id');
  console.log(`hero: ${drawings.length} drawings (signal, volt), ${leaves.size} leaves and ${object.edges.length} routes each`);
}

// 2. No cross-origin isolation and no SharedArrayBuffer (CLAUDE.md; ADR 0019).
const files = dir => readdirSync(dir).flatMap(f => statSync(join(dir, f)).isDirectory() ? files(join(dir, f)) : [join(dir, f)]);
const own = files(dist).filter(f => /\.(js|html|css|json)$/.test(f));
for (const file of own) {
  const text = readFileSync(file, 'utf8');
  assert.ok(!/SharedArrayBuffer|crossOriginIsolated|Cross-Origin-(Opener|Embedder)-Policy/.test(text), `${relative(dist, file)} needs cross-origin isolation`);
}
assert.ok(!existsSync(join(dist, '_headers')));

// 3. Third-party notices ship with the module; the licences too; the module's size is within its budget.
for (const f of ['THIRD_PARTY_NOTICES.md', 'LICENSE-MIT', 'LICENSE-APACHE']) assert.ok(existsSync(join(dist, f)), `${f} is missing`);
const wasmFile = join(dist, 'arqlet-engine-query.wasm');
assert.equal(statSync(wasmFile).size, meta.rawBytes);
assert.ok(meta.rawBytes <= figures.budgetBytes, `the module is ${meta.rawBytes} bytes, over the budget of ${figures.budgetBytes}`);
// The scripts the pages load (bundled; minified unless `build.mjs --no-minify`): every .js file beside the pages, within their budget.
const scripts = readdirSync(dist).filter(f => f.endsWith('.js')).map(f => readFileSync(join(dist, f)));
const scriptBytes = scripts.reduce((n, b) => n + b.length, 0);
assert.equal(scriptBytes, meta.js.rawBytes);
assert.ok(!scripts.some(b => b.includes('/Users/')), 'a bundle names a local path');
// What the privacy note states about storage and requests (privacy.html, #1211): no bundle uses these, and only the theme uses localStorage.
for (const f of readdirSync(dist).filter(f => f.endsWith('.js'))) {
  const text = read(f);
  assert.ok(!/document\.cookie|sessionStorage|indexedDB|\bcaches\.|serviceWorker|sendBeacon|XMLHttpRequest|WebSocket|EventSource/.test(text), `${f} uses storage or a request the privacy note does not name`);
  assert.ok(f === 'theme.js' || !text.includes('localStorage'), `${f} uses localStorage`);
}
if (meta.minified) assert.ok(scriptBytes <= figures.scriptBudgetBytes, `the scripts are ${scriptBytes} bytes, over the budget of ${figures.scriptBudgetBytes}`);
console.log(`scripts: ${scripts.length} files, ${meta.js.rawBytes} bytes raw, ${meta.js.gzipBytes} gzip${meta.minified ? ` (minified, budget ${figures.scriptBudgetBytes})` : ' (not minified)'}`);
console.log(`module: ${meta.rawBytes} bytes raw, ${meta.gzipBytes} gzip (budget ${figures.budgetBytes}), engine ${meta.engineVersion}`);

// 4. Links: every document a step names, and every link into docs/ or benchmarks/results/ in the page, exists in the repository.
const repoLink = /(?:blob\/main\/|\.\.\/)((?:docs|benchmarks\/results|apps\/demo)\/[^"'#)\s]+)/g;
const named = new Set([...tour.steps.map(s => s.doc)]);
const pages = readdirSync(dist).filter(f => f.endsWith('.html')).sort();
for (const page of ['index.html', 'tryit.html', 'notices.html', 'privacy.html']) assert.ok(pages.includes(page), `${page} is missing from the built folder`);
// Every page links the imprint and the privacy note from its footer (#1211); the imprint link is only read, never requested.
for (const page of pages) assert.deepEqual(missingFooterLinks(read(page)), [], `${page}: links missing in the footer`);
for (const f of pages) for (const m of read(f).matchAll(repoLink)) named.add(m[1]);
for (const f of ['demo.js', 'story.js', 'explorer.js']) for (const m of readFileSync(join(mods, f), 'utf8').matchAll(repoLink)) named.add(m[1]);
for (const doc of named) assert.ok(existsSync(join(root, doc)), `a link names ${doc}, which does not exist`);
for (const id of pages) {
  for (const m of read(id).matchAll(/(?:href|src)="(?!https?:|data:|#|mailto:)([^"]+)"/g)) {
    assert.ok(existsSync(join(dist, m[1].split('#')[0])), `${id}: the link ${m[1]} does not resolve`);
  }
}

// 5. Figures: a number with a unit in the page's text must be on the allowlist (rule 7).
const text = [...pages.map(p => read(p)), ...tour.steps.flatMap(s => [s.title, s.caption, s.limits, ...s.beats.map(b => b.caption)])].join('\n').replace(/<[^>]+>/g, ' ');
const unit = /\b\d[\d.,]*\s?(?:ms|s|MB|KB|kB|GB|nodes|edges)\b/g;
const allowed = new Set(figures.allow.map(a => a.text));
for (const m of text.matchAll(unit)) assert.ok(allowed.has(m[0].trim()), `a figure in the page text is not on the allowlist: "${m[0]}"`);

// 6. The try-it page (#986): its files are built, it makes no figure and no claim of speed, its links resolve, and every example is laid
// out by the shipped module in every strategy, twice with the same drawing.
{
  for (const f of ['tryit.html', 'tryit.js', 'tryit.css']) assert.ok(existsSync(join(dist, f)), `${f} is missing from the built folder`);
  const page = read('tryit.html');
  assert.ok(!page.match(unit), 'the try-it page states a figure with a unit');
  assert.ok(!/\b(fast|faster|fastest|instant|instantly|scales?|real-time|milliseconds?)\b/i.test(page.replace(/<[^>]+>/g, ' ')), 'the try-it page makes a claim of speed');
  for (const m of page.matchAll(/(?:href|src)="(?!https?:|data:|#|mailto:)([^"]+)"/g)) assert.ok(existsSync(join(dist, m[1].split('#')[0])), `tryit.html: the link ${m[1]} does not resolve`);
  const {parseFlowchart} = await import(pathToFileURL(join(mods, 'vendor', 'mermaid', 'flowchart.js')));
  const {createLiveView} = await import(pathToFileURL(join(mods, 'live.js')));
  const {EXAMPLES} = await import(pathToFileURL(join(mods, 'examples.js')));
  for (const example of EXAMPLES) for (const strategy of ['layered', 'organic', 'octilinear']) {
    const input = parseFlowchart(example.text);
    const a = await createLiveView(run).update(input, {strategy});
    const b = await createLiveView(run).update(input, {strategy});
    assert.equal(a.ok, true, `${example.id} as ${strategy}: ${a.error}`);
    assert.equal(JSON.stringify(a.scene), JSON.stringify(b.scene), `${example.id} as ${strategy}: the same text must give the same drawing`);
  }
  console.log(`try-it page: ${EXAMPLES.length} examples in 3 strategies, identical on a second run`);
}

console.log('demo smoke test passed');
