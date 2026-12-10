#!/usr/bin/env node
// Storage adapter measurement (ADR 0042 section 9), schema J: plain PostgreSQL, entity and relationship tables with jsonb
// properties, versions and variants as snapshot plus overlays. Beside run.mjs (schemas R and G); same graph, seeds and container.
//
//   node --expose-gc benchmarks/eval/storage-age/run-j.mjs --nodes 100000 --out benchmarks/results/storage-pg-jsonb-YYYYMMDD.jsonl
//
// One process per size. Phases (--phases): load, base (loadScope, loadBlocks, filters and the parent variant on the base),
// overlay (the same through overlays of chain depth 1 and 3 at sizes 0, 0.1, 1 and 10 %, the materialisation, the overlay as feed),
// commit (writes into an overlay, the change feed, conflict and atomicity). Database arq_j_N is dropped at the end unless --keep;
// schema R is loaded into arq_r_N as the reference for the agreement of the counts and dropped too.
import os from 'node:os';
import {
  CONTAINER, SINCE_RANGE, Sink, connect, docker, lcg, machineInfo, makeGraph, makePlanner, planElements, pgVersion, seedNodes, sinceValues,
  sqlFile, stats, timed,
} from './lib.mjs';
import {dbName, loadR} from './load.mjs';
import {chainSql, createViews, dbNameJ, dropSnapshot, dropViews, loadJ, makeVariant, materialise} from './j.mjs';

const argv = process.argv.slice(2);
const opt = (name, fallback) => (argv.includes(name) ? argv[argv.indexOf(name) + 1] : fallback);
const n = Number(opt('--nodes', 100000));
const out = opt('--out', null);
const phases = opt('--phases', 'load,base,overlay,commit').split(',');
const keep = argv.includes('--keep');
const R = (x, d = 3) => Math.round(x * 10 ** d) / 10 ** d;
const st = xs => stats(xs);

const sink = new Sink(out, {nodes: n, schema: 'J'});
const admin = await connect('postgres');
const settings = Object.fromEntries((await admin.query(`SELECT name, current_setting(name) AS setting FROM pg_settings WHERE name IN ('shared_buffers','synchronous_commit','fsync','max_wal_size','work_mem','effective_cache_size','wal_level','full_page_writes','max_connections','jit','max_parallel_workers_per_gather')`)).rows.map(r => [r.name, r.setting]));
const version = (await admin.query('SELECT version() AS v')).rows[0].v;
let vmInfo = null, imageDigest = null;
try { vmInfo = docker('info', '--format', '{{.NCPU}} CPUs, {{.MemTotal}} bytes, {{.OperatingSystem}}, {{.Architecture}}').trim(); } catch { /* ignored */ }
try { imageDigest = docker('inspect', '--format', '{{.Image}}', CONTAINER).trim(); } catch { /* ignored */ }
sink.put({metric: 'meta', ...machineInfo(), argv, pg: pgVersion.version, server: version, settings, vm: vmInfo, containerImage: imageDigest, graphSeed: 7, writeSeed: 11, seedNodeSeed: 5, sinceSeed: 13, sinceRange: SINCE_RANGE});

const graph = makeGraph(n);
const m = graph.edges.length;
const since = sinceValues(m);
const seeds = seedNodes(n, 24);
let c, rr; // J client; R reference client
const ms = x => R(x, 3);
const STATEMENT_TIMEOUT = 300000;

if (phases.includes('load')) {
  const lj = await loadJ(admin, graph, since);
  c = lj.client;
  sink.put({metric: 'load', ...lj.steps});
  const lr = await loadR(admin, graph, since);
  rr = lr.client;
} else {
  c = await connect(dbNameJ(n));
  rr = await connect(dbName('r', n));
}
await c.query(`SET statement_timeout = ${STATEMENT_TIMEOUT}`);

// ---- helpers ---------------------------------------------------------------------------------------------------------------

const uniqueDraw = (count, seed, bound) => {
  const next = lcg(seed);
  const s = new Set();
  while (s.size < count) s.add(`n${Math.floor(next() * bound)}`);
  return [...s];
};
const lsn = async cl => (await cl.query('SELECT pg_current_wal_lsn() AS l')).rows[0].l;
const walDiff = async (cl, a, b) => Number((await cl.query(`SELECT pg_wal_lsn_diff('${b}', '${a}') AS d`)).rows[0].d);
const countsOf = a => ({members: a.members.length, edges: a.edges.length, openEnds: a.openEnds.length, stubs: a.stubs.length, boundary: a.boundary.length});
const sameCounts = (a, b) => ['members', 'edges', 'openEnds', 'stubs', 'boundary'].every(k => a[k] === b[k]);

async function scopeWith(client, text) {
  const t = performance.now();
  let res;
  try { res = await client.query(`BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY; ${text} COMMIT`); } catch (e) { await client.query('ROLLBACK'); throw e; }
  const counts = countsOf(res[1].rows[0].answer);
  return {ms: performance.now() - t, counts, rows: Object.values(counts).reduce((x, y) => x + y, 0), revision: Number(res[1].rows[0].answer.revision)};
}
const FORMS = ['lateral', 'in'];
const scopeJ = (v, seed, k, form) => scopeWith(c, sqlFile(form === 'lateral' ? 'sql/scope-j-lateral.sql' : 'sql/scope-j.sql', {seed, k, E: v.E, X: v.X}));
const scopeR = (seed, k) => scopeWith(rr, sqlFile('sql/scope-r.sql', {seed, k}));

/**
 * Runs `fn(seed, k)` over the seeds in two passes (the first is the cold one). A slow first query shrinks the series: above 1.5 s
 * six seeds, above 8 s three seeds and one pass (recorded as `seeds` and `passes`). Returns the line fields and the per-seed counts.
 */
async function series(fn, k) {
  try {
    const first = await fn(seeds[0], k);
    let S = seeds.length, passes = 2;
    if (first.ms > 8000) { S = 3; passes = 1; } else if (first.ms > 1500) S = 6;
    const runs = [[first], []];
    for (let i = 1; i < S; i++) runs[0].push(await fn(seeds[i], k));
    if (passes === 2) for (let i = 0; i < S; i++) runs[1].push(await fn(seeds[i], k));
    const last = runs[passes - 1];
    return {
      status: 'ok', seeds: S, passes, trips: 1, first: st(runs[0].map(x => x.ms)), warm: passes === 2 ? st(runs[1].map(x => x.ms)) : null, rows: st(last.map(x => x.rows)),
      members: st(last.map(x => x.counts.members)), edges: st(last.map(x => x.counts.edges)), openEnds: st(last.map(x => x.counts.openEnds)),
      stubs: st(last.map(x => x.counts.stubs)), boundary: st(last.map(x => x.counts.boundary)), revision: last[0].revision, perSeed: last.map(x => x.counts),
    };
  } catch (e) {
    return {status: 'failed', error: String(e.message).slice(0, 300), perSeed: []};
  }
}
const strip = ({perSeed, ...rest}) => rest;
const agree = (a, b) => {
  const len = Math.min(a.length, b.length);
  let diff = 0;
  for (let i = 0; i < len; i++) if (!sameCounts(a[i], b[i])) diff++;
  return {compared: len, differing: diff};
};

async function blocksSeries(client, text, size, reps = 7) {
  const times = [[], []];
  const rows = [];
  try {
    for (let pass = 0; pass < 2; pass++) {
      for (let rep = 0; rep < reps; rep++) {
        const ids = uniqueDraw(size, 9000 + size * 10 + rep, n);
        const t = performance.now();
        const cnt = (await client.query({text: text(ids), rowMode: 'array'})).rows.length;
        times[pass].push(performance.now() - t);
        if (pass === 1) rows.push(cnt);
      }
    }
  } catch (e) { return {status: 'failed', error: String(e.message).slice(0, 300), rows: []}; }
  return {status: 'ok', reps, first: st(times[0]), warm: st(times[1]), rowsStats: st(rows), rows};
}
const blocksText = (v, form) => ids => sqlFile(form === 'lateral' ? 'sql/blocks-j-lateral.sql' : 'sql/blocks-j.sql', {E: v.E, X: v.X, ids: `ARRAY[${ids.map(i => `'${i}'`).join(',')}]`});
const blocksRText = ids => sqlFile('sql/blocks-r.sql', {ids: `ARRAY[${ids.map(i => `'${i}'`).join(',')}]`});

const FILTER_X = 500, FILTER_Y = SINCE_RANGE - 2;
const filterCases = X => ({
  eqGin: `SELECT count(*) FROM ${X} WHERE props @> '{"since": ${FILTER_X}}'`,
  eqExpr: `SELECT count(*) FROM ${X} WHERE (props->>'since')::int = ${FILTER_X}`,
  range: `SELECT count(*) FROM ${X} WHERE (props->>'since')::int > ${FILTER_Y}`,
  rangePath: `SELECT count(*) FROM ${X} WHERE props @@ '$.since > ${FILTER_Y}'`,
});
async function timeCount(text, runs = 7) {
  const [first, firstMs] = await timed(async () => Number((await c.query(text)).rows[0].count));
  const ts = [];
  for (let i = 0; i < runs; i++) ts.push((await timed(() => c.query(text)))[1]);
  return {count: first, firstMs: ms(firstMs), ...st(ts)};
}
const planUses = async (text, re) => re.test((await c.query(`EXPLAIN ${text}`)).rows.map(r => r['QUERY PLAN']).join('\n'));
const EXPR_INDEX = 'relationship_since_expr';

/** One filter series on a relation (a table or a view): which cases, with the index state recorded. Returns the counts. */
async function filterRun(X, label, cases, meta) {
  const texts = filterCases(X);
  const counts = {};
  for (const id of cases) {
    try {
      const t = await timeCount(texts[id]);
      const usesIndex = X === 'relationship' ? await planUses(texts[id], /relationship_props|relationship_since_expr/) : null;
      sink.put({metric: 'filter', where: label, case: id, usesIndex, ...meta, ...t});
      counts[id] = t.count;
    } catch (e) { sink.put({metric: 'filter', where: label, case: id, status: 'failed', error: String(e.message).slice(0, 200), ...meta}); }
  }
  return counts;
}

// ---- base ------------------------------------------------------------------------------------------------------------------

const BASE = {E: 'entity', X: 'relationship'};
let baseScope = {};

async function phaseBase() {
  // loadScope on the base, with agreement against R
  for (const k of [1, 2, 3]) {
    const rs = await series(scopeR, k);
    sink.put({metric: 'scope-R-reference', schema: 'R', k, ...strip(rs)});
    for (const form of FORMS) {
      const js = await series((s, kk) => scopeJ(BASE, s, kk, form), k);
      if (form === 'lateral') baseScope[k] = js;
      sink.put({metric: 'scope', variant: 'base', form, depth: 0, pct: 0, k, ...strip(js)});
      sink.put({metric: 'scope-agreement', variant: 'base', form, k, vs: 'R', ...agree(rs.perSeed, js.perSeed), rComparedMedianMs: rs.warm?.median ?? null});
    }
  }
  // loadBlocks on the base
  for (const size of [10, 100, 1000]) {
    const rb = await blocksSeries(rr, blocksRText, size);
    for (const form of FORMS) {
      const jb = await blocksSeries(c, blocksText(BASE, form), size);
      sink.put({metric: 'blocks', variant: 'base', form, depth: 0, pct: 0, ids: size, ...{...jb, rows: undefined}, rowsMedian: jb.rowsStats?.median, sameRowsAsR: JSON.stringify(rb.rows) === JSON.stringify(jb.rows)});
    }
  }
  // property filters on the base (#539)
  const expectEq = since.reduce((s, v) => s + (v === FILTER_X ? 1 : 0), 0);
  const expectRange = since.reduce((s, v) => s + (v > FILTER_Y ? 1 : 0), 0);
  sink.put({metric: 'filter-expect', x: FILTER_X, y: FILTER_Y, eq: expectEq, range: expectRange, edges: m});
  await filterRun('relationship', 'base', ['eqGin', 'eqExpr', 'range', 'rangePath'], {exprIndex: false});
  await c.query('SET enable_bitmapscan = off');
  await filterRun('relationship', 'base', ['eqGin'], {exprIndex: false, note: 'GIN not used (enable_bitmapscan off): a sequential scan', noGin: true});
  await c.query('SET enable_bitmapscan = on');
  const [, buildMs] = await timed(() => c.query(`CREATE INDEX ${EXPR_INDEX} ON relationship (((props->>'since')::int)); ANALYZE relationship`));
  sink.put({metric: 'filter-index', index: 'btree expression ((props->>\'since\')::int) on relationship', buildMs: ms(buildMs), bytes: Number((await c.query(`SELECT pg_relation_size('${EXPR_INDEX}') AS s`)).rows[0].s)});
  await filterRun('relationship', 'base', ['eqGin', 'eqExpr', 'range', 'rangePath'], {exprIndex: true});
  await c.query(`DROP INDEX ${EXPR_INDEX}`);
  await parentExperiment();
}

/** The parent as a column against props->>'parentId' (btree expression) and props @> (GIN), on a copy where 9 of 10 entities have a parent. */
async function parentExperiment() {
  const t = {};
  [, t.createMs] = await timed(() => c.query(`CREATE TABLE entity_p AS
    SELECT id, kind, CASE WHEN i % 10 = 0 THEN NULL ELSE 'n' || (i - i % 10) END AS parent,
           CASE WHEN i % 10 = 0 THEN props ELSE props || jsonb_build_object('parentId', 'n' || (i - i % 10)) END AS props
    FROM (SELECT e.*, substr(e.id, 2)::int AS i FROM entity e) q`));
  await c.query('ALTER TABLE entity_p ADD PRIMARY KEY (id)');
  const build = async (id, stmt) => {
    const [, b] = await timed(() => c.query(stmt));
    t[id] = ms(b);
    t[`${id}Bytes`] = Number((await c.query(`SELECT pg_relation_size('${id}') AS s`)).rows[0].s);
  };
  // the children of 100 parents (the containers are the ids n0, n10, ...; 9 children each)
  const queries = ids => ({
    seq: `SELECT id, kind, props FROM entity_p WHERE props->>'parentId' = ANY(ARRAY[${ids.map(i => `'${i}'`).join(',')}])`,
    column: `SELECT id, kind, props FROM entity_p WHERE parent = ANY(ARRAY[${ids.map(i => `'${i}'`).join(',')}])`,
    expr: `SELECT id, kind, props FROM entity_p WHERE props->>'parentId' = ANY(ARRAY[${ids.map(i => `'${i}'`).join(',')}])`,
    gin: `SELECT id, kind, props FROM entity_p WHERE props @> ANY(ARRAY[${ids.map(i => `'{"parentId": "${i}"}'::jsonb`).join(',')}])`,
  });
  const parents = Array.from({length: 100}, (_, j) => `n${(j * 997 % Math.floor(n / 10)) * 10}`);
  const run = async (id, text) => {
    const times = [];
    let rows = 0;
    for (let i = 0; i < 8; i++) { const [r, tm] = await timed(() => c.query({text, rowMode: 'array'})); times.push(tm); rows = r.rows.length; }
    sink.put({metric: 'parent', case: id, parents: parents.length, rows, firstMs: ms(times[0]), ...st(times.slice(1))});
  };
  await run('noindex-expr', queries(parents).seq);
  await build('entity_p_parent', 'CREATE INDEX entity_p_parent ON entity_p (parent)');
  await build('entity_p_parentid', `CREATE INDEX entity_p_parentid ON entity_p ((props->>'parentId'))`);
  await build('entity_p_props', 'CREATE INDEX entity_p_props ON entity_p USING gin (props jsonb_path_ops)');
  await c.query('ANALYZE entity_p');
  for (const [id, text] of Object.entries(queries(parents))) if (id !== 'seq') await run(id, text);
  t.tableBytes = Number((await c.query(`SELECT pg_table_size('entity_p') AS s`)).rows[0].s);
  sink.put({metric: 'parent-build', ...t});
  await c.query('DROP TABLE entity_p');
}

// ---- overlays --------------------------------------------------------------------------------------------------------------

const overlayBytes = async () => Number((await c.query(`SELECT pg_total_relation_size('overlay_entity') + pg_total_relation_size('overlay_relationship') AS s`)).rows[0].s);

async function phaseOverlay() {
  const pcts = [0, 0.1, 1, 10];
  for (const depth of [1, 3]) {
    for (const pct of pcts) {
      const tag = `d${depth}p${String(pct).replace('.', '_')}`;
      const b0 = await overlayBytes();
      const [variant, createMs] = await timed(() => makeVariant(c, graph, since, {depth, pct, tag, seed: 100 + depth * 10 + pcts.indexOf(pct)}));
      const bytes = (await overlayBytes()) - b0;
      const chainTimes = [];
      let resolved = [];
      for (let i = 0; i < 7; i++) { const [r, t] = await timed(() => c.query(chainSql(variant.top))); chainTimes.push(t); resolved = r.rows.map(x => x.id); }
      sink.put({metric: 'variant', depth, pct, chain: variant.chain, resolvedChain: resolved, rows: variant.rows, createMs: ms(createMs), overlayBytes: bytes, chainResolveMs: st(chainTimes)});
      const meta = {depth, pct, variant: 'overlay'};
      // the materialisation into a new snapshot (also the oracle for the checks below)
      const viewsL = await createViews(c, 'lookup', variant.chain, tag);
      const viewsD = await createViews(c, 'distinct', variant.chain, tag);
      let snap = BASE;
      let snapOwned = false;
      if (pct > 0) {
        snap = await materialise(c, viewsL, `${tag}l`);
        snapOwned = true;
        sink.put({metric: 'materialise', ...meta, style: 'lookup', withIndexes: true, ...round(snap)});
        const only = await materialise(c, viewsD, `${tag}d`, {indexes: false});
        sink.put({metric: 'materialise', ...meta, style: 'distinct', withIndexes: false, ...round(only)});
        await dropSnapshot(c, only);
        // the second timing of the lookup style without indexes (CTAS alone), for the comparison
        const only2 = await materialise(c, viewsL, `${tag}x`, {indexes: false});
        sink.put({metric: 'materialise', ...meta, style: 'lookup', withIndexes: false, ...round(only2)});
        await dropSnapshot(c, only2);
      }
      // the merged view must show the snapshot's rows
      for (const [style, v] of [['lookup', viewsL], ['distinct', viewsD]]) {
        const cnt = (await c.query(`SELECT (SELECT count(*) FROM ${v.E})::int AS e, (SELECT count(*) FROM ${v.X})::int AS x`)).rows[0];
        const ref = (await c.query(`SELECT (SELECT count(*) FROM ${snap.E})::int AS e, (SELECT count(*) FROM ${snap.X})::int AS x`)).rows[0];
        sink.put({metric: 'view-check', ...meta, style, entities: cnt.e, relationships: cnt.x, snapshotEntities: ref.e, snapshotRelationships: ref.x, agrees: cnt.e === ref.e && cnt.x === ref.x});
      }
      for (const [style, v] of [['lookup', viewsL], ['distinct', viewsD]]) {
        for (const form of style === 'lookup' ? FORMS : ['lateral']) {
          for (const k of [1, 2, 3]) {
            const s = await series((sd, kk) => scopeJ(v, sd, kk, form), k);
            sink.put({metric: 'scope', ...meta, style, form, k, ...strip(s)});
            if (s.status === 'ok') {
              const ref = pct > 0 ? await series((sd, kk) => scopeJ(snap, sd, kk, 'lateral'), k) : baseScope[k];
              sink.put({metric: 'scope-agreement', ...meta, style, form, k, vs: pct > 0 ? 'materialised snapshot' : 'base', ...agree(s.perSeed, ref.perSeed)});
            }
          }
          if (pct === 1) {
            for (const size of [10, 100, 1000]) {
              const bs = await blocksSeries(c, blocksText(v, form), size);
              const ref = await blocksSeries(c, blocksText(snap, 'lateral'), size);
              sink.put({metric: 'blocks', ...meta, style, form, ids: size, ...{...bs, rows: undefined}, rowsMedian: bs.rowsStats?.median, sameRowsAsSnapshot: JSON.stringify(bs.rows) === JSON.stringify(ref.rows)});
            }
          }
        }
      }
      if (pct === 1) {
        // filters through the overlay, without and with the btree expression index; counts against the snapshot
        const ref = await filterRun(snap.X, 'snapshot', ['eqGin', 'eqExpr', 'range'], {depth, pct, oracle: true});
        for (const exprIndex of [false, true]) {
          if (exprIndex) await c.query(`CREATE INDEX ${EXPR_INDEX} ON relationship (((props->>'since')::int)); ANALYZE relationship`);
          await filterRun('relationship', 'base', ['eqGin', 'eqExpr', 'range'], {depth, pct, exprIndex, baseOfOverlay: true});
          for (const [style, v] of [['lookup', viewsL], ['distinct', viewsD]]) {
            const got = await filterRun(v.X, `overlay-${style}`, ['eqGin', 'eqExpr', 'range'], {depth, pct, style, exprIndex});
            sink.put({metric: 'filter-check', depth, pct, style, exprIndex, agrees: ['eqGin', 'eqExpr', 'range'].every(x => got[x] === ref[x]), got, ref});
          }
        }
        await c.query(`DROP INDEX ${EXPR_INDEX}`);
      }
      // the overlay as a feed from the base revision: the whole overlay (net state, one row per element and overlay)
      let feedRows = 0, feedBytes = 0;
      const feedText = `SELECT 'node' AS k, entity_id AS id, op, kind, NULL AS src, NULL AS dst, props FROM overlay_entity WHERE overlay_id = ANY(ARRAY[${variant.chain.join(',')}])
        UNION ALL SELECT 'edge', relationship_id, op, kind, src, dst, props FROM overlay_relationship WHERE overlay_id = ANY(ARRAY[${variant.chain.join(',')}])`;
      const feedAllText = feedText;
      const feedAll = [];
      for (let i = 0; i < 6; i++) { const [r, t] = await timed(() => c.query({text: feedAllText, rowMode: 'array'})); feedAll.push(t); feedRows = r.rows.length; if (i === 0) feedBytes = JSON.stringify(r.rows).length; }
      sink.put({metric: 'feed-all', ...meta, source: 'all overlay rows of the chain, in the overlay as written (not coalesced across levels)', rows: feedRows, bytes: feedBytes, firstMs: ms(feedAll[0]), warm: st(feedAll.slice(1))});
      if (depth === 3 && pct > 0) {
        const unionAll = `SELECT k, id, op, kind, src, dst, props, ov FROM (
          SELECT 'node' AS k, entity_id AS id, op, kind, NULL AS src, NULL AS dst, props, overlay_id AS ov FROM overlay_entity WHERE overlay_id = ANY(ARRAY[${variant.chain.join(',')}])
          UNION ALL SELECT 'edge', relationship_id, op, kind, src, dst, props, overlay_id FROM overlay_relationship WHERE overlay_id = ANY(ARRAY[${variant.chain.join(',')}])) q`;
        const text = `SELECT DISTINCT ON (k, id) k, id, op, kind, src, dst, props FROM (${unionAll}) z ORDER BY k, id, ov DESC`;
        const tm = [];
        let rows = 0;
        for (let i = 0; i < 6; i++) { const [r, t] = await timed(() => c.query({text, rowMode: 'array'})); tm.push(t); rows = r.rows.length; }
        sink.put({metric: 'feed-coalesced', ...meta, source: 'newest row per element across the chain', rows, firstMs: ms(tm[0]), warm: st(tm.slice(1))});
      }
      if (snapOwned) await dropSnapshot(c, snap);
      await dropViews(c, viewsL);
      await dropViews(c, viewsD);
    }
  }
}

const round = o => Object.fromEntries(Object.entries(o).filter(([k]) => k !== 'E' && k !== 'X').map(([k, v]) => [k, typeof v === 'number' ? R(v) : v]));

// ---- commit ----------------------------------------------------------------------------------------------------------------

const PART_EDGES = 15000;

async function commitJ(client, plan, expected, requestId, ovId, v) {
  const w0 = await lsn(client);
  const t0 = performance.now();
  let stage = 'begin';
  try {
    const a = await client.query(`BEGIN; UPDATE revision SET n = n + 1 WHERE n = ${expected}; INSERT INTO requests (request_id, revision) VALUES ('${requestId}', ${expected + 1})`);
    const t1 = performance.now();
    if (a[1].rowCount !== 1) { await client.query('ROLLBACK'); return {ok: false, reason: 'conflict', ms: performance.now() - t0}; }
    stage = 'data';
    const body = JSON.stringify(plan);
    const tb = performance.now();
    const d = await client.query({text: sqlFile('sql/commit-j.sql', {EV: v.E, XV: v.X}), values: [body, expected + 1, ovId]});
    const t2 = performance.now();
    stage = 'commit';
    await client.query('COMMIT');
    const t3 = performance.now();
    return {ok: true, ms: t3 - t0, beginMs: t1 - t0, dataMs: t2 - tb, commitMs: t3 - t2, bytes: body.length, row: d.rows[0], walBytes: await walDiff(client, w0, await lsn(client))};
  } catch (e) {
    await client.query('ROLLBACK').catch(() => {});
    return {ok: false, reason: 'error', stage, error: String(e.message).slice(0, 200), ms: performance.now() - t0};
  }
}

const countsJ = async v => (await c.query(`SELECT (SELECT count(*) FROM ${v.E})::int AS entities, (SELECT count(*) FROM ${v.X})::int AS relationships, (SELECT count(*) FROM changes)::int AS changes, (SELECT count(*) FROM requests)::int AS requests, (SELECT n FROM revision)::int AS revision`)).rows[0];
const rev = async () => Number((await c.query('SELECT n FROM revision')).rows[0].n);

async function phaseCommit() {
  const partNodes = new Set();
  const partEdges = [];
  for (let i = 0; i < PART_EDGES; i++) { const e = graph.edges[i]; partNodes.add(e.source); partNodes.add(e.target); partEdges.push(e.id); }
  const partUniverse = {nodes: [...partNodes], edges: partEdges};
  const wholeUniverse = {nodes: graph.nodes.map(x => x.id), edges: graph.edges.map(x => x.id)};
  const variants = [
    await makeVariant(c, graph, since, {depth: 1, pct: 0, tag: 'c1', seed: 301}),
    await makeVariant(c, graph, since, {depth: 3, pct: 1, tag: 'c3', seed: 302}),
  ];
  const firstReq = {};
  for (const variant of variants) {
    const v = await createViews(c, 'lookup', variant.chain, `c${variant.depth}`);
    const planner = makePlanner(graph);
    const meta = {depth: variant.depth, pct: variant.pct, form: 'lateral'};
    let base = await countsJ(v);
    sink.put({metric: 'commit-baseline', ...meta, ...base});
    for (const size of [1, 100, 10000]) {
      const plan = planner(partUniverse, size, `j${variant.depth}_${size}`);
      const expected = await rev();
      const reqId = `req-J-${n}-${variant.depth}-${size}`;
      firstReq[variant.depth] ??= reqId;
      const res = await commitJ(c, plan, expected, reqId, variant.top, v);
      sink.put({metric: 'commit', ...meta, size, elements: planElements(plan), expectedRevision: expected, ...round2(res)});
      if (!res.ok) continue;
      // the merged view must show the change: the counts move by the adds and removals the statement reports
      const after = await countsJ(v);
      const wantE = base.entities + res.row.add_nodes - res.row.removed_nodes, wantX = base.relationships + res.row.add_edges - res.row.removed_edges;
      sink.put({metric: 'commit-check', ...meta, size, entities: after.entities, wantEntities: wantE, relationships: after.relationships, wantRelationships: wantX, agrees: after.entities === wantE && after.relationships === wantX});
      base = after;
      // storeChangesSince: the change table against the overlay itself
      const feedC = [], feedO = [];
      let rowsC = 0, bytesC = 0, rowsO = 0, bytesO = 0;
      for (let i = 0; i < 6; i++) {
        const [fr, t] = await timed(() => c.query({text: 'SELECT revision, seq, op, kind, id, ekind, src, dst, label, since FROM changes WHERE overlay_id = $2 AND revision > $1 ORDER BY revision, seq', values: [expected, variant.top], rowMode: 'array'}));
        feedC.push(t); rowsC = fr.rows.length; if (i === 0) bytesC = JSON.stringify(fr.rows).length;
        const [fo, to] = await timed(() => c.query({text: `SELECT 'node', entity_id, op, kind, NULL, NULL, props FROM overlay_entity WHERE overlay_id = $2 AND revision > $1
          UNION ALL SELECT 'edge', relationship_id, op, kind, src, dst, props FROM overlay_relationship WHERE overlay_id = $2 AND revision > $1`, values: [expected, variant.top], rowMode: 'array'}));
        feedO.push(to); rowsO = fo.rows.length; if (i === 0) bytesO = JSON.stringify(fo.rows).length;
      }
      sink.put({metric: 'feed', ...meta, source: 'change table', size, elements: planElements(plan), rows: rowsC, bytes: bytesC, firstMs: ms(feedC[0]), warm: st(feedC.slice(1))});
      sink.put({metric: 'feed', ...meta, source: 'overlay rows', size, elements: planElements(plan), rows: rowsO, bytes: bytesO, firstMs: ms(feedO[0]), warm: st(feedO.slice(1))});
    }
    // repeats of the small commits
    for (const size of [1, 100]) {
      const times = [], wal = [], data = [];
      let failed = 0;
      for (let i = 0; i < 20; i++) {
        const pl = planner(wholeUniverse, size, `jq${variant.depth}_${size}_${i}`);
        const res = await commitJ(c, pl, await rev(), `req-rep-J-${variant.depth}-${size}-${i}`, variant.top, v);
        if (res.ok) { times.push(res.ms); wal.push(res.walBytes); data.push(res.dataMs); } else failed++;
      }
      sink.put({metric: 'commit-repeat', ...meta, size, runs: times.length, failed, total: st(times), data: st(data), walBytes: st(wal)});
    }
    if (variant.depth === 1) {
      // a deliberate conflict, and a failure after the data statement: nothing may be left behind
      const pl = planner(partUniverse, 100, 'jx');
      const b = await countsJ(v);
      const cms = [];
      let res;
      for (let i = 0; i < 7; i++) { res = await commitJ(c, pl, b.revision - 1, `req-conflict-J-${n}-${i}`, variant.top, v); cms.push(res.ms); }
      const a = await countsJ(v);
      sink.put({metric: 'conflict', ...meta, wrongExpected: b.revision - 1, result: res.ok ? 'ok' : res.reason, runs: st(cms), unchanged: JSON.stringify(a) === JSON.stringify(b)});
      const b2 = await countsJ(v);
      const ob2 = Number((await c.query(`SELECT (SELECT count(*) FROM overlay_entity) + (SELECT count(*) FROM overlay_relationship) AS s`)).rows[0].s);
      let err = null;
      const stages = {};
      const t = performance.now();
      try {
        await c.query('BEGIN');
        await c.query(`UPDATE revision SET n = n + 1 WHERE n = ${b2.revision}`);
        stages.update = performance.now() - t;
        await c.query({text: sqlFile('sql/commit-j.sql', {EV: v.E, XV: v.X}), values: [JSON.stringify(pl), b2.revision + 1, variant.top]});
        stages.data = performance.now() - t;
        await c.query(`INSERT INTO requests (request_id, revision) VALUES ('${firstReq[1]}', ${b2.revision + 1})`);
        await c.query('COMMIT');
      } catch (e) { err = String(e.message).slice(0, 120); await c.query('ROLLBACK'); }
      const a2 = await countsJ(v);
      const oa2 = Number((await c.query(`SELECT (SELECT count(*) FROM overlay_entity) + (SELECT count(*) FROM overlay_relationship) AS s`)).rows[0].s);
      sink.put({metric: 'atomicity', ...meta, error: err, ms: ms(performance.now() - t), stagesMs: Object.fromEntries(Object.entries(stages).map(([k, x]) => [k, ms(x)])), unchanged: JSON.stringify(a2) === JSON.stringify(b2) && oa2 === ob2});
    }
  }
}
const round2 = o => Object.fromEntries(Object.entries(o).map(([k, v]) => [k, typeof v === 'number' ? R(v) : v]));

for (const p of phases) {
  if (p === 'base') await phaseBase();
  else if (p === 'overlay') await phaseOverlay();
  else if (p === 'commit') await phaseCommit();
}

// ---- sizes -----------------------------------------------------------------------------------------------------------------

const sizeOf = async name => ({table: Number((await c.query(`SELECT pg_table_size('${name}') AS s`)).rows[0].s), indexes: Number((await c.query(`SELECT pg_indexes_size('${name}') AS s`)).rows[0].s), rows: Number((await c.query(`SELECT count(*) AS s FROM ${name}`)).rows[0].s)});
const bySize = {};
for (const t of ['entity', 'relationship', 'overlay_entity', 'overlay_relationship', 'changes']) bySize[t] = await sizeOf(t);
const idxBy = Object.fromEntries((await c.query(`SELECT indexrelid::regclass::text AS name, pg_relation_size(indexrelid) AS b FROM pg_index WHERE indrelid::regclass::text IN ('entity','relationship','overlay_entity','overlay_relationship')`)).rows.map(r => [r.name, Number(r.b)]));
sink.put({metric: 'sizes', J: Number((await c.query('SELECT pg_database_size(current_database()) AS s')).rows[0].s), tables: bySize, indexesBy: idxBy, rssMB: R(process.memoryUsage().rss / 1048576, 1), maxRssMB: R(process.resourceUsage().maxRSS / 1024, 1)});
await c.end();
await rr.end();
if (!keep) {
  await admin.query(`DROP DATABASE IF EXISTS ${dbNameJ(n)} WITH (FORCE)`);
  await admin.query(`DROP DATABASE IF EXISTS ${dbName('r', n)} WITH (FORCE)`);
}
await admin.end();
void os;
process.exit(0);
