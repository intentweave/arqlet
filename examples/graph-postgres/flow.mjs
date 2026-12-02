// The flow of the example (dogfooding of the 0.13 features): the tables of db.mjs -> a session per source in the cache ->
// property queries, traversals with a budget, reads, a new revision, parallel reads, cancel, a view with a lens.
// Used by run.mjs (prints it) and graph-postgres.test.mjs (asserts it). Every answer from the engine that has a twin in SQL
// is compared with the SQL answer; a mismatch is recorded in `steps` (`same: false`), never hidden.
import {createSourceCache} from '../../packages/engine-client/source-cache.js';
import {createSession} from '../../packages/engine-client/session.js';
import {createViewController} from '../../packages/engine-client/view-controller.js';
import {createPostgresSource, reachable} from './source.mjs';
import {createSchema} from './db.mjs';
import {generate, load, publish} from './generate.mjs';

const SOURCE = 'code';
const canonical = v => (Array.isArray(v) ? v.map(canonical) : v && typeof v === 'object' ? Object.fromEntries(Object.keys(v).sort().map(k => [k, canonical(v[k])])) : v);
const same = (a, b) => JSON.stringify(canonical(a)) === JSON.stringify(canonical(b));
const ids = answer => answer.rows.map(r => r[0]);
// A node in a row is `{node: id}` (id(n) answers the text).
const cell = v => (v && typeof v === 'object' && 'node' in v ? v.node : v);
const timed = async fn => {
  const t = performance.now();
  const value = await fn();
  return {value, ms: Math.round(performance.now() - t)};
};

// `viewNodes` bounds the view (levelOfDetail: the whole structure stays in the session, containers beyond the bound are
// collapsed). The layout of a view grows steeply with its size (about 14 s for 10 000 visible nodes on the development
// machine, not a measurement), so a large source needs a small view; queries and reads use the whole graph either way.
export async function flow({db, run, modules = 2000, hops = 3, viewNodes = 1000, log = () => {}} = {}) {
  const steps = [];
  const step = (what, fields) => {
    steps.push({what, ...fields});
    log(`${what.padEnd(34)} ${JSON.stringify(fields)}`);
    return fields;
  };

  await createSchema(db);
  const generated = generate({modules});
  const {ms: loadMs} = await timed(() => load(db, SOURCE, generated));
  step('generated and loaded into tables', {nodes: generated.nodes.length, edges: generated.edges.length, ms: loadMs});

  const source = createPostgresSource(db);
  const cache = createSourceCache({source, engine: run, importOptions: {levelOfDetail: {nodes: viewNodes}}});
  try {
    // 1. Load: the structure complete, the properties not (they arrive by demand).
    const first = await timed(() => cache.use(SOURCE, (s, info) => ({how: info.how, revision: info.revision, pending: s.snapshot?.layoutPending === true})));
    step('first use', {...first.value, ms: first.ms, reads: {...source.reads}});

    // 2. An import with `layout: 'defer'` on a session of its own: the graph and structure at once, the layout pending.
    const direct = createSession(run, {resident: true});
    try {
      const revision = await source.loadRevision(SOURCE);
      const imported = await timed(() => direct.import(revision.graph, {layout: 'defer'}));
      const details = await direct.details({nodeId: 'm1'});
      step('import with layout defer', {ok: imported.value.ok, pending: direct.snapshot?.layoutPending === true, detailsPending: details.layoutPending === true, ms: imported.ms});
    } finally {
      await direct.close();
    }

    // 3. Property-index queries over a key that is not loaded yet: the cache loads the column on demand (one `loadColumn`).
    const eq = await cache.query(SOURCE, 'MATCH (n:module) WHERE n.tier = $t RETURN id(n) AS i ORDER BY i', {params: {t: 'core'}});
    const sqlEq = (await db.query(`SELECT id FROM nodes WHERE source = $1 AND props->>'tier' = 'core' ORDER BY id`, [SOURCE])).map(r => r.id);
    step('equality on n.tier', {ok: eq.ok, rows: eq.rowCount, same: same(ids(eq).map(cell).slice().sort(), sqlEq), columnReads: source.reads.column});
    const range = await cache.query(SOURCE, 'MATCH (n:module) WHERE n.loc >= $lo AND n.loc < $hi RETURN count(n)', {params: {lo: 1000, hi: 2000}});
    const [{c}] = await db.query(`SELECT count(*)::int AS c FROM nodes WHERE source = $1 AND kind = 'module' AND (props->>'loc')::int >= 1000 AND (props->>'loc')::int < 2000`, [SOURCE]);
    step('range on n.loc', {ok: range.ok, count: range.rows[0][0], sql: c, same: range.rows[0][0] === c});
    const top = await cache.query(SOURCE, 'MATCH (n:module) RETURN id(n) AS i, n.loc AS loc ORDER BY n.loc DESC, i LIMIT 5');
    const sqlTop = await db.query(`SELECT id, (props->>'loc')::int AS loc FROM nodes WHERE source = $1 AND kind = 'module' ORDER BY loc DESC, id LIMIT 5`, [SOURCE]);
    step('ORDER BY loc DESC LIMIT 5', {ok: top.ok, ids: top.rows.map(r => cell(r[0])), loc: top.rows.map(r => r[1]), same: same(top.rows.map(r => [cell(r[0]), r[1]]), sqlTop.map(r => [r.id, r.loc]))});
    const before = source.reads.column;
    await cache.query(SOURCE, 'MATCH (n:module) WHERE n.tier = $t RETURN count(n)', {params: {t: 'tool'}});
    step('same key again', {columnReadsAdded: source.reads.column - before});

    // 4. A traversal returning ids, with a budget that answers instead of failing.
    // The last module (in id order, which is the order of the session's nodes) that imports something: see the inline form below.
    const [{src: start}] = await db.query(`SELECT max(src) AS src FROM edges WHERE source = $1 AND kind = 'imports'`, [SOURCE]);
    // The start is matched in a stage of its own: with `MATCH (a)-[:imports*1..H]->(b) WHERE id(a) = $s` the engine expands
    // from every node before the filter, which a work budget cuts off before it reaches a late start (the next step shows it).
    const text = `MATCH (a) WHERE id(a) = $s MATCH (a)-[:imports*1..${hops}]->(b) RETURN DISTINCT id(b) AS i ORDER BY i`;
    const inlineText = `MATCH (a)-[:imports*1..${hops}]->(b) WHERE id(a) = $s RETURN DISTINCT id(b) AS i ORDER BY i`;
    const walk = await cache.query(SOURCE, text, {params: {s: start}, overBudget: 'answer', maxSteps: 1_000_000});
    const sqlWalk = await timed(() => reachable(db, SOURCE, start, hops));
    step('traversal vs recursive CTE', {ok: walk.ok, rows: walk.ok ? walk.rowCount : null, sql: sqlWalk.value.length, truncated: walk.truncated === true, same: walk.ok && same(ids(walk).map(cell), sqlWalk.value), sqlMs: sqlWalk.ms});
    const inline = await cache.query(SOURCE, inlineText, {params: {s: start}, overBudget: 'answer', maxSteps: 10 * generated.nodes.length});
    step('inline start under a budget', {ok: inline.ok, rows: inline.ok ? inline.rowCount : null, truncated: inline.truncated === true, sql: sqlWalk.value.length});
    // The start `WHERE id(a) = $s` is found by a scan (one step per node), so a budget below the node count fails
    // inside the scan, where `overBudget: 'answer'` does not apply; one above it cuts the expansion and answers.
    const deep = `MATCH (a) WHERE id(a) = $s MATCH (a)-[:imports*1..8]->(b) RETURN DISTINCT id(b) AS i ORDER BY i`;
    const scan = await cache.query(SOURCE, deep, {params: {s: start}, overBudget: 'answer', maxSteps: 100});
    step('budget below the start scan', {ok: scan.ok, error: scan.ok ? undefined : scan.error});
    // The smallest budget (in multiples of the node count) that gets past the scan and cuts the expansion.
    let cut;
    for (const factor of [1.2, 1.5, 2, 3, 5]) {
      cut = await cache.query(SOURCE, deep, {params: {s: start}, overBudget: 'answer', maxSteps: Math.round(factor * generated.nodes.length)});
      if (cut.ok) break;
    }
    const whole = await cache.query(SOURCE, deep, {params: {s: start}, overBudget: 'answer', maxSteps: 100_000_000});
    step('traversal over budget (answer)', {ok: cut.ok, truncated: cut.truncated === true, rows: cut.ok ? cut.rowCount : null, wholeRows: whole.ok ? whole.rowCount : null, subset: cut.ok && whole.ok && ids(cut).every(i => ids(whole).includes(i))});

    // 5. Reads of one element.
    const hood = await cache.use(SOURCE, s => s.neighbourhood(start, {hops: 2, direction: 'out', edgeKinds: ['imports']}));
    const sqlHood = await reachable(db, SOURCE, start, 2);
    step('neighbourhood', {ok: hood.ok, nodes: hood.ok ? hood.nodes.length : null, same: hood.ok && same(hood.nodes.filter(n => n !== start).sort(), sqlHood.filter(n => n !== start))});
    const details = await cache.details(SOURCE, {nodeId: start});
    const [{props}] = await db.query(`SELECT props FROM nodes WHERE source = $1 AND id = $2`, [SOURCE, start]);
    step('details (properties by demand)', {ok: details.ok, same: details.ok && same(details.node.properties, props), propertyReads: source.reads.properties});
    const found = await cache.find(SOURCE, 'team-7', {limit: 3, key: 'owner'});
    const [{c: teamCount}] = await db.query(`SELECT count(*)::int AS c FROM nodes WHERE source = $1 AND props->>'owner' LIKE '%team-7%'`, [SOURCE]);
    step('find by key', {ok: found.ok, total: found.total, sql: teamCount, same: found.ok && found.total === teamCount});

    // 6. A new revision in the database: the next use diffs it against the session; an empty one only moves the number.
    const touched = await publish(db, SOURCE, {});
    const afterTouch = await cache.use(SOURCE, (s, info) => ({how: info.how, revision: info.revision}));
    step('revision without change', {published: touched.revision, ...afterTouch, structureReads: source.reads.structure, keyReads: source.reads.key});
    const startNode = generated.nodes.find(n => n.id === start);
    const change = await publish(db, SOURCE, {
      nodes: [
        {id: 'mNew', kind: 'module', label: 'module new', parentId: 'p0', props: {tier: 'core', loc: 1500, owner: 'team-new'}},
        {id: start, kind: 'module', label: `${start} renamed`, parentId: startNode.parentId, props: {...startNode.props, tier: 'tool'}},
      ],
      edges: [{id: 'eNew', source: start, target: 'mNew', kind: 'imports', props: {weight: 1}}],
      deleteEdges: ['e0'],
    });
    const diffed = await cache.use(SOURCE, (s, info) => ({how: info.how, revision: info.revision}));
    const afterWalk = await cache.query(SOURCE, text, {params: {s: start}, overBudget: 'answer'});
    const sqlAfter = await reachable(db, SOURCE, start, hops);
    const reload = await cache.query(SOURCE, "MATCH (n) WHERE n.owner = 'team-new' RETURN id(n) AS i");
    step('revision with change (diff)', {published: change.revision, ...diffed, same: afterWalk.ok && same(ids(afterWalk).map(cell), sqlAfter), newNodeFound: reload.ok && reload.rowCount === 1, refreshes: cache.stats().refreshes});

    // The engine keeps the key of the revision it holds: a diff by key is answered from the session, an unknown key is refused.
    const held = await cache.use(SOURCE, async s => {
      const key = (await s.revisionKey()).revisionKey;
      return {key, byKey: await s.diff(undefined, {revisionKey: key}), unknown: await s.diff(undefined, {revisionKey: 'no-such-key'})};
    });
    step('diff by revisionKey', {keyHeld: held.key === change.key, byKeyOk: held.byKey.ok, unknownRefused: held.unknown.ok === false, unknownError: held.unknown.error});

    // 7. Reads in parallel on one session (a native session overlaps them; WASM runs them one after the other).
    const batch = [start, 'm1', 'm20', 'm99', 'm150', 'm400'];
    const parallel = await timed(() => cache.use(SOURCE, s => Promise.all(batch.map(b =>
      s.query(text, {params: {s: b}, overBudget: 'answer'})))));
    const sequential = await cache.use(SOURCE, async s => {
      const out = [];
      for (const b of batch) out.push(await s.query(text, {params: {s: b}, overBudget: 'answer'}));
      return out;
    });
    step('parallel reads', {count: batch.length, ok: parallel.value.every(a => a.ok), same: same(parallel.value.map(a => a.rows), sequential.map(a => a.rows)), ms: parallel.ms});

    // 8. Cancel: a signal aborted before the call, and one aborted while a wide traversal runs.
    const pre = new AbortController();
    pre.abort();
    const cancelledBefore = await cache.use(SOURCE, s => s.query(text, {params: {s: start}, signal: pre.signal}));
    const during = new AbortController();
    const wide = cache.use(SOURCE, s => s.query('MATCH (a)-[:imports*1..8]->(b) RETURN count(b)', {signal: during.signal, maxSteps: 100_000_000, maxRows: 100_000_000, maxHops: 8}));
    setTimeout(() => during.abort(), 5);
    const wideAnswer = await wide;
    step('cancel by AbortSignal', {beforeSend: cancelledBefore.cancelled === true, midFlight: wideAnswer.cancelled === true, midFlightOk: wideAnswer.ok, error: wideAnswer.error});

    // 9. A lens: a view controller on the session shows one kind of edge, then the other, and focuses a node.
    // The controller is made outside `use` (its demand resolver calls `cache.resolve`, which from inside `use` would be
    // `nested`); the session stays valid because nothing evicts it here.
    const session = await cache.use(SOURCE, s => s);
    const view = createViewController(session, {resolveDemand: demand => cache.resolve(SOURCE, demand)});
    const lensStart = performance.now();
    const imports = await view.filter({edgeKinds: ['tests']});
    const importsMs = Math.round(performance.now() - lensStart);
    const importsRoutes = view.getState().scene?.routes?.length ?? null;
    const tests = await view.filter({edgeKinds: ['imports']});
    const testsRoutes = view.getState().scene?.routes?.length ?? null;
    const focus = await view.focus(start, {reveal: true});
    const state = view.getState();
    step('lens switch with focus', {importsOk: imports.ok, testsOk: tests.ok, focusOk: focus.ok, importsRoutes, testsRoutes, importsMs, ms: Math.round(performance.now() - lensStart), focused: state.focus?.nodeId === start, shown: state.focus?.shownAs === start, error: state.error});

    const stats = cache.stats();
    step('stats', {loads: stats.loads, refreshes: stats.refreshes, failures: stats.failures, estimateFailures: stats.estimateFailures});
  } finally {
    await cache.close();
  }
  return {steps};
}
