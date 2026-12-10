#!/usr/bin/env node
// Storage adapter measurement (ADR 0042 section 9) against PostgreSQL + Apache AGE in a local container.
//
//   node --expose-gc benchmarks/eval/storage-age/run.mjs --nodes 100000 --out benchmarks/results/storage-age-YYYYMMDD.jsonl
//
// One process per size. Phases (--phases): load, scope, blocks, filter, commit (with the feed and the diff comparison), arqlet
// (the query-layer baseline of #539). The databases arq_r_N (schema R) and arq_g_N (schema G) are created by `load` and dropped at
// the end unless --keep. Every timing is the client-side wall time of the round trips over the loopback socket to the container.
import {readFileSync} from 'node:fs';
import {join} from 'node:path';
import os from 'node:os';
import {loadNativeEngine} from '../../../packages/node/index.js';
import {
  CONTAINER, GRAPH, SINCE_RANGE, Sink, connect, cypherSql, docker, lcg, machineInfo, makeGraph, makePlanner, planCypher, planElements,
  pgVersion, seedNodes, sinceValues, sqlFile, stats, timed, unag, EDGE_KINDS, NODE_KINDS,
} from './lib.mjs';
import {dbName, loadG, loadR} from './load.mjs';

const argv = process.argv.slice(2);
const opt = (name, fallback) => (argv.includes(name) ? argv[argv.indexOf(name) + 1] : fallback);
const n = Number(opt('--nodes', 100000));
const out = opt('--out', null);
const phases = opt('--phases', 'load,scope,blocks,filter,commit,arqlet').split(',');
const keep = argv.includes('--keep');
const R = (x, d = 3) => Math.round(x * 10 ** d) / 10 ** d;
const st = xs => stats(xs);

const sink = new Sink(out, {nodes: n});
const admin = await connect('postgres');
const settings = Object.fromEntries((await admin.query(`SELECT name, current_setting(name) AS setting FROM pg_settings WHERE name IN ('shared_buffers','synchronous_commit','fsync','max_wal_size','work_mem','effective_cache_size','wal_level','full_page_writes','max_connections','jit','max_parallel_workers_per_gather')`)).rows.map(r => [r.name, r.setting]));
const version = (await admin.query('SELECT version() AS v')).rows[0].v;
let vmInfo = null;
try { vmInfo = docker('info', '--format', '{{.NCPU}} CPUs, {{.MemTotal}} bytes, {{.OperatingSystem}}, {{.Architecture}}').trim(); } catch { /* ignored */ }
let imageDigest = null;
try { imageDigest = docker('inspect', '--format', '{{.Image}}', CONTAINER).trim(); } catch { /* ignored */ }
sink.put({metric: 'meta', ...machineInfo(), argv, pg: pgVersion.version, pgLicense: pgVersion.license, server: version, settings, vm: vmInfo, containerImage: imageDigest, graphSeed: 7, writeSeed: 11, seedNodeSeed: 5, sinceSeed: 13, sinceRange: SINCE_RANGE});

const graph = makeGraph(n);
const m = graph.edges.length;
const since = sinceValues(m);
let r, g; // clients
let loadInfo = {};

if (phases.includes('load')) {
  const lr = await loadR(admin, graph, since);
  r = lr.client;
  sink.put({metric: 'load', schema: 'R', ...lr.steps});
  const lg = await loadG(admin, graph, since);
  g = lg.client;
  sink.put({metric: 'load', schema: 'G', ...lg.steps});
} else {
  r = await connect(dbName('r', n));
  g = await connect(dbName('g', n), {age: true});
}
sink.put({metric: 'versions', age: (await g.query(`SELECT extversion FROM pg_extension WHERE extname = 'age'`)).rows[0].extversion});

// ---- helpers ---------------------------------------------------------------------------------------------------------------

/** The named statements of a .cypher or .sql file: `-- name (columns)` lines start one; `//` lines are comments. */
function named(file, vars = {}) {
  const text = sqlFile(file, vars);
  const stmts = {};
  let cur = null;
  for (const line of text.split('\n')) {
    const h = /^-- (\w+)(?: \(([^)]*)\))?/.exec(line);
    if (h) { cur = stmts[h[1]] = {text: '', cols: h[2] ? h[2].split(',').length : 1}; continue; }
    if (line.startsWith('//') || !line.trim() || !cur) continue;
    cur.text += (cur.text ? ' ' : '') + line.trim();
  }
  return stmts;
}
const cy = s => cypherSql(s.text, Array.from({length: s.cols}, (_, i) => `c${i}`));
const list = ids => `[${ids.map(i => `'${i}'`).join(', ')}]`;
const parse = res => res.rows.map(row => row.map(unag));
const ms = x => R(x, 3);
const uniqueDraw = (count, seed, bound) => {
  const next = lcg(seed);
  const s = new Set();
  while (s.size < count) s.add(`n${Math.floor(next() * bound)}`);
  return [...s];
};
const lsn = async c => (await c.query('SELECT pg_current_wal_lsn() AS l')).rows[0].l;
const walDiff = async (c, a, b) => Number((await c.query(`SELECT pg_wal_lsn_diff('${b}', '${a}') AS d`)).rows[0].d);

// ---- loadScope -------------------------------------------------------------------------------------------------------------

async function scopeR(seed, k) {
  const text = sqlFile('sql/scope-r.sql', {seed, k});
  const t = performance.now();
  let res;
  try {
    res = await r.query(`BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY; ${text} COMMIT`);
  } catch (e) { await r.query('ROLLBACK'); throw e; }
  const a = res[1].rows[0].answer;
  const dt = performance.now() - t;
  const counts = {members: a.members.length, edges: a.edges.length, openEnds: a.openEnds.length, stubs: a.stubs.length, boundary: a.boundary.length};
  return {ms: dt, trips: 1, revision: Number(a.revision), counts, rows: Object.values(counts).reduce((x, y) => x + y, 0)};
}

async function scopeG(seed, k) {
  const S = named('cypher/scope.cypher', {seed, k});
  const t = performance.now();
  let revision;
  const members = new Map();
  let res2;
  try {
    const res1 = await g.query({rowMode: 'array', text: `BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY; SELECT n FROM revision; ${cy(S.seed)}; ${cy(S.members)}`});
    revision = Number(res1[1].rows[0][0]);
    for (const row of [...parse(res1[2]), ...parse(res1[3])]) members.set(row[0], row);
    const L = list([...members.keys()]);
    const T = named('cypher/scope.cypher', {seed, k, L});
    res2 = await g.query({rowMode: 'array', text: [T.inner, T.openOut, T.openIn, T.boundaryOut, T.boundaryIn].map(cy).join('; ') + '; COMMIT'});
  } catch (e) { await g.query('ROLLBACK'); throw e; }
  const inner = parse(res2[0]), oo = parse(res2[1]), oi = parse(res2[2]);
  const stubs = new Set([...oo, ...oi].map(x => x[3]));
  const boundary = res2[3].rows.length + res2[4].rows.length;
  const dt = performance.now() - t;
  const counts = {members: members.size, edges: inner.length, openEnds: oo.length + oi.length, stubs: stubs.size, boundary};
  return {ms: dt, trips: 2, revision, counts, rows: Object.values(counts).reduce((x, y) => x + y, 0)};
}

async function phaseScope() {
  const seeds = seedNodes(n, 24);
  for (const k of [1, 2, 3]) {
    const perSchema = {};
    for (const [schema, fn] of [['R', scopeR], ['G', scopeG]]) {
      const passes = [];
      const sample = [];
      try {
        for (let pass = 0; pass < 2; pass++) {
          const times = [];
          for (const seed of seeds) {
            const a = await fn(seed, k);
            times.push(a.ms);
            if (pass === 1) sample.push(a);
          }
          passes.push(times);
        }
      } catch (e) {
        sink.put({metric: 'scope', schema, k, status: 'failed', error: String(e.message).slice(0, 300)});
        continue;
      }
      perSchema[schema] = sample;
      const rows = sample.map(a => a.rows);
      sink.put({
        metric: 'scope', schema, k, status: 'ok', seeds: seeds.length, trips: sample[0].trips,
        first: st(passes[0]), warm: st(passes[1]), rows: st(rows),
        members: st(sample.map(a => a.counts.members)), edges: st(sample.map(a => a.counts.edges)), openEnds: st(sample.map(a => a.counts.openEnds)),
        stubs: st(sample.map(a => a.counts.stubs)), boundary: st(sample.map(a => a.counts.boundary)), revision: sample[0].revision,
      });
    }
    if (perSchema.R && perSchema.G) {
      let diff = 0;
      for (let i = 0; i < seeds.length; i++) {
        const a = perSchema.R[i].counts, b = perSchema.G[i].counts;
        if (a.members !== b.members || a.edges !== b.edges || a.openEnds !== b.openEnds || a.boundary !== b.boundary) diff++;
      }
      sink.put({metric: 'scope-agreement', k, seeds: seeds.length, differing: diff});
    }
  }
}

// ---- loadBlocks ------------------------------------------------------------------------------------------------------------

async function phaseBlocks() {
  const reps = 7;
  for (const size of [10, 100, 1000]) {
    for (const schema of ['R', 'G']) {
      const passes = [[], []];
      let rows = [];
      try {
        for (let pass = 0; pass < 2; pass++) {
          for (let rep = 0; rep < reps; rep++) {
            const ids = uniqueDraw(size, 9000 + size * 10 + rep, n);
            const t = performance.now();
            let cnt;
            if (schema === 'R') {
              const text = sqlFile('sql/blocks-r.sql', {ids: `ARRAY[${ids.map(i => `'${i}'`).join(',')}]`});
              cnt = (await r.query({text, rowMode: 'array'})).rows.length;
            } else {
              const S = named('cypher/blocks.cypher', {L: list(ids)});
              cnt = (await g.query({text: cy(S.blocks), rowMode: 'array'})).rows.map(x => x.map(unag)).length;
            }
            passes[pass].push(performance.now() - t);
            if (pass === 1) rows.push(cnt);
          }
        }
      } catch (e) {
        sink.put({metric: 'blocks', schema, ids: size, status: 'failed', error: String(e.message).slice(0, 300)});
        continue;
      }
      sink.put({metric: 'blocks', schema, ids: size, status: 'ok', reps, first: st(passes[0]), warm: st(passes[1]), rows: st(rows)});
    }
  }
}

// ---- edge-property filter (#539) ------------------------------------------------------------------------------------------

async function phaseFilter() {
  const x = 500, y = SINCE_RANGE - 2; // since > 998 matches the value 999 only
  const expectEq = since.reduce((c, v) => c + (v === x ? 1 : 0), 0);
  const expectRange = since.reduce((c, v) => c + (v > y ? 1 : 0), 0);
  sink.put({metric: 'filter-expect', x, y, eq: expectEq, range: expectRange, edges: m, selectivityEq: R(expectEq / m, 5), selectivityRange: R(expectRange / m, 5)});
  const runs = 7;
  const time = async fn => {
    const [first, firstMs] = await timed(fn);
    const ts = [];
    for (let i = 0; i < runs; i++) ts.push((await timed(fn))[1]);
    return {count: first, firstMs: ms(firstMs), ...st(ts)};
  };
  const RS = named('sql/filter-r.sql', {x, y});
  const GS = named('cypher/filter.cypher', {x, y});
  const rcount = async s => Number((await r.query(s.text)).rows[0].count);
  const gcount = async s => Number(unag((await g.query(cypherSql(s.text, ['c']))).rows[0].c));
  const plans = async (c, text) => (await c.query(`EXPLAIN ${text}`)).rows.map(row => row['QUERY PLAN']).join('\n');
  for (const indexed of [false, true]) {
    let buildMs = null;
    if (indexed) {
      buildMs = (await timed(() => r.query('CREATE INDEX edges_since ON edges (since); ANALYZE edges')))[1];
      sink.put({metric: 'filter-index', schema: 'R', buildMs: ms(buildMs)});
      const sinceExpr = `agtype_access_operator(VARIADIC ARRAY[properties, '"since"'::agtype])`;
      const [, gms] = await timed(async () => {
        for (const k of EDGE_KINDS) await g.query(`CREATE INDEX ${k}_since ON ${GRAPH}."${k}" USING btree (${sinceExpr})`);
        await g.query('ANALYZE');
      });
      sink.put({metric: 'filter-index', schema: 'G', buildMs: ms(gms)});
    }
    for (const [id, rs, gs] of [['eq', RS.eq, GS.eq], ['range', RS.range, GS.range], ['eqmap', null, GS.eqmap]]) {
      if (rs) {
        const t = await time(() => rcount(rs));
        const usesIndex = /edges_since/.test(await plans(r, rs.text));
        sink.put({metric: 'filter', schema: 'R', case: id, indexed, usesIndex, ...t});
      }
      const t = await time(() => gcount(gs));
      let usesIndex = null;
      try { usesIndex = /(calls|reads|writes)_since/.test(await plans(g, cypherSql(gs.text, ['c']))); } catch { /* ignored */ }
      sink.put({metric: 'filter', schema: 'G', case: id, indexed, usesIndex, ...t});
    }
  }
  await r.query('DROP INDEX edges_since');
  for (const k of EDGE_KINDS) await g.query(`DROP INDEX ${GRAPH}."${k}_since"`);
}

// ---- commit, feed and the comparison with diff -----------------------------------------------------------------------------

const PART_EDGES = 15000;
const requestIdOf = (schema, size) => `req-${schema}-${n}-${size}`;

function buildPart() {
  const nodes = new Map();
  const edges = new Map();
  for (let i = 0; i < PART_EDGES; i++) {
    const e = graph.edges[i];
    for (const id of [e.source, e.target]) if (!nodes.has(id)) nodes.set(id, {id, kind: NODE_KINDS[Number(id.slice(1)) % 4], label: `Node ${id.slice(1)}`});
    edges.set(e.id, {id: e.id, kind: e.kind, source: e.source, target: e.target, weight: since[i] + 1}); // the engine's weight is at least 1: weight = since + 1
  }
  return {nodes, edges};
}
const partJson = part => ({nodes: [...part.nodes.values()].map(x => ({...x})), edges: [...part.edges.values()].map(x => ({...x}))});
function applyToPart(part, plan) {
  for (const id of plan.removeNodes) {
    part.nodes.delete(id);
    for (const [eid, e] of part.edges) if (e.source === id || e.target === id) part.edges.delete(eid);
  }
  for (const id of plan.removeEdges) part.edges.delete(id);
  for (const c of plan.setNodes) if (part.nodes.has(c.id)) part.nodes.get(c.id).label = c.label;
  for (const c of plan.setEdges) if (part.edges.has(c.id)) part.edges.get(c.id).weight = c.since + 1;
  for (const a of plan.addNodes) part.nodes.set(a.id, {id: a.id, kind: a.kind, label: a.label});
  for (const a of plan.addEdges) part.edges.set(a.id, {id: a.id, kind: a.kind, source: a.src, target: a.dst, weight: a.since + 1});
}
const planPatch = plan => ({
  nodes: plan.addNodes, edges: plan.addEdges.map(a => ({id: a.id, kind: a.kind, source: a.src, target: a.dst, weight: a.since + 1})),
  removeNodes: plan.removeNodes, removeEdges: plan.removeEdges,
  changeNodes: plan.setNodes, changeEdges: plan.setEdges.map(c => ({id: c.id, weight: c.since + 1})),
});

async function commitR(plan, expected, requestId, c = r) {
  const w0 = await lsn(c);
  const t0 = performance.now();
  let stage = 'begin';
  try {
    const a = await c.query(`BEGIN; UPDATE revision SET n = n + 1 WHERE n = ${expected}; INSERT INTO requests (request_id, revision) VALUES ('${requestId}', ${expected + 1})`);
    const t1 = performance.now();
    if (a[1].rowCount !== 1) { await c.query('ROLLBACK'); return {ok: false, reason: 'conflict', ms: performance.now() - t0}; }
    stage = 'data';
    const body = JSON.stringify(plan);
    const tb = performance.now();
    const d = await c.query({text: sqlFile('sql/commit-r.sql'), values: [body, expected + 1]});
    const t2 = performance.now();
    stage = 'commit';
    await c.query('COMMIT');
    const t3 = performance.now();
    return {ok: true, ms: t3 - t0, beginMs: t1 - t0, dataMs: t2 - tb, commitMs: t3 - t2, bytes: body.length, row: d.rows[0], walBytes: await walDiff(c, w0, await lsn(c))};
  } catch (e) {
    await c.query('ROLLBACK').catch(() => {});
    return {ok: false, reason: 'error', stage, error: String(e.message).slice(0, 200), ms: performance.now() - t0};
  }
}

async function commitG(plan, expected, requestId) {
  const w0 = await lsn(g);
  const t0 = performance.now();
  try {
    const a = await g.query(`BEGIN; UPDATE revision SET n = n + 1 WHERE n = ${expected}; INSERT INTO requests (request_id, revision) VALUES ('${requestId}', ${expected + 1})`);
    const t1 = performance.now();
    if (a[1].rowCount !== 1) { await g.query('ROLLBACK'); return {ok: false, reason: 'conflict', ms: performance.now() - t0}; }
    const cyphers = planCypher(plan).map(t => `SELECT * FROM cypher('${GRAPH}', $$ ${t} $$) AS (r agtype)`);
    const rows = [];
    let seq = 1;
    for (const x of plan.addNodes) rows.push(`(${expected + 1}, ${seq++}, 'add', 'node', '${x.id}', '${x.kind}', NULL, NULL, '${x.label}', NULL)`);
    for (const x of plan.addEdges) rows.push(`(${expected + 1}, ${seq++}, 'add', 'edge', '${x.id}', '${x.kind}', '${x.src}', '${x.dst}', NULL, ${x.since})`);
    for (const x of plan.setNodes) rows.push(`(${expected + 1}, ${seq++}, 'set', 'node', '${x.id}', NULL, NULL, NULL, '${x.label}', NULL)`);
    for (const x of plan.setEdges) rows.push(`(${expected + 1}, ${seq++}, 'set', 'edge', '${x.id}', NULL, NULL, NULL, NULL, ${x.since})`);
    for (const x of plan.removeEdges) rows.push(`(${expected + 1}, ${seq++}, 'remove', 'edge', '${x}', NULL, NULL, NULL, NULL, NULL)`);
    for (const x of plan.removeNodes) rows.push(`(${expected + 1}, ${seq++}, 'remove', 'node', '${x}', NULL, NULL, NULL, NULL, NULL)`);
    const body = [...cyphers, `INSERT INTO changes (revision, seq, op, kind, id, ekind, src, dst, label, since) VALUES ${rows.join(', ')}`].join('; ');
    const tb = performance.now();
    await g.query(body);
    const t2 = performance.now();
    await g.query('COMMIT');
    const t3 = performance.now();
    return {ok: true, ms: t3 - t0, beginMs: t1 - t0, dataMs: t2 - tb, commitMs: t3 - t2, bytes: body.length, walBytes: await walDiff(g, w0, await lsn(g))};
  } catch (e) {
    await g.query('ROLLBACK').catch(() => {});
    return {ok: false, reason: 'error', error: String(e.message).slice(0, 200), ms: performance.now() - t0};
  }
}

const countsR = async () => (await r.query(`SELECT (SELECT count(*) FROM nodes)::int AS nodes, (SELECT count(*) FROM edges)::int AS edges, (SELECT count(*) FROM changes)::int AS changes, (SELECT count(*) FROM requests)::int AS requests, (SELECT n FROM revision)::int AS revision`)).rows[0];
const countsG = async () => (await g.query(`SELECT (SELECT count(*) FROM ${GRAPH}._ag_label_vertex)::int AS nodes, (SELECT count(*) FROM ${GRAPH}._ag_label_edge)::int AS edges, (SELECT count(*) FROM changes)::int AS changes, (SELECT count(*) FROM requests)::int AS requests, (SELECT n FROM revision)::int AS revision`)).rows[0];

async function phaseCommit() {
  const engine = loadNativeEngine();
  const part = buildPart();
  const partUniverse = {nodes: [...part.nodes.keys()], edges: [...part.edges.keys()]};
  const wholeUniverse = {nodes: graph.nodes.map(x => x.id), edges: graph.edges.map(x => x.id)};
  const planR = makePlanner(graph);
  const planG = makePlanner(graph);
  const sizes = [1, 100, 10000, 100000];
  const firstReq = {};
  for (const size of sizes) {
    const universe = size <= 10000 ? partUniverse : wholeUniverse;
    const plan = planR(universe, size, `r${size}`);
    const expected = (await countsR()).revision;
    const before = size <= 10000 ? partJson(part) : null;
    const res = await commitR(plan, expected, requestIdOf('R', size));
    firstReq.R ??= requestIdOf('R', size);
    sink.put({metric: 'commit', schema: 'R', size, elements: planElements(plan), expectedRevision: expected, ...round(res)});
    if (!res.ok) continue;
    if (size <= 10000) applyToPart(part, plan);
    // storeChangesSince: the feed from the held revision, after this commit
    const feed = [];
    let feedRows = 0, feedBytes = 0;
    for (let i = 0; i < 6; i++) {
      const [fr, fms] = await timed(() => r.query({text: 'SELECT revision, seq, op, kind, id, ekind, src, dst, label, since FROM changes WHERE revision > $1 ORDER BY revision, seq', values: [expected]}));
      feed.push(fms);
      feedRows = fr.rows.length;
      if (i === 0) feedBytes = JSON.stringify(fr.rows).length;
    }
    sink.put({metric: 'feed', schema: 'R', size, elements: planElements(plan), rows: feedRows, bytes: feedBytes, firstMs: ms(feed[0]), warm: st(feed.slice(1))});
    if (size <= 10000) await diffComparison(engine, before, part, plan, size);
    // G for 1 and 100
    if (size <= 100) {
      const planOfG = planG(universe, size, `r${size}`);
      const expG = (await countsG()).revision;
      const resG = await commitG(planOfG, expG, requestIdOf('G', size));
      firstReq.G ??= requestIdOf('G', size);
      sink.put({metric: 'commit', schema: 'G', size, elements: planElements(planOfG), expectedRevision: expG, ...round(resG)});
      if (resG.ok) {
        const feedG = [];
        let rowsG = 0;
        for (let i = 0; i < 6; i++) {
          const [fr, fms] = await timed(() => g.query({text: 'SELECT revision, seq, op, kind, id, ekind, src, dst, label, since FROM changes WHERE revision > $1 ORDER BY revision, seq', values: [expG]}));
          feedG.push(fms);
          rowsG = fr.rows.length;
        }
        sink.put({metric: 'feed', schema: 'G', size, rows: rowsG, firstMs: ms(feedG[0]), warm: st(feedG.slice(1))});
      }
    }
  }
  // Repeats of the small commits (whole-graph universe; the part is not tracked from here on).
  const rev = async c => Number((await c.query('SELECT n FROM revision')).rows[0].n);
  for (const schema of ['R', 'G']) {
    for (const size of [1, 100]) {
      const c = schema === 'R' ? r : g;
      const times = [], wal = [], data = [];
      let failed = 0;
      for (let i = 0; i < 20; i++) {
        const pl = (schema === 'R' ? planR : planG)(wholeUniverse, size, `q${size}_${i}`);
        const exp = await rev(c);
        const res = await (schema === 'R' ? commitR(pl, exp, `req-rep-${schema}-${size}-${i}`) : commitG(pl, exp, `req-rep-${schema}-${size}-${i}`));
        if (res.ok) { times.push(res.ms); wal.push(res.walBytes); data.push(res.dataMs); } else failed++;
      }
      sink.put({metric: 'commit-repeat', schema, size, runs: times.length, failed, total: st(times), data: st(data), walBytes: st(wal)});
    }
  }
  // Concurrency (R): a long commit holds the revision row; a second writer with the same expected revision waits and then
  // conflicts; a reader is not blocked.
  {
    const r2 = await connect(dbName('r', n)), r3 = await connect(dbName('r', n));
    const exp = await rev(r);
    const big = planR(wholeUniverse, 10000, 'cc');
    const small = planR(wholeUniverse, 1, 'cd');
    const t0 = performance.now();
    const a = commitR(big, exp, 'req-cc-A', r);
    await new Promise(res => setTimeout(res, 15));
    const readTimes = [];
    for (let i = 0; i < 5; i++) readTimes.push((await timed(() => r3.query(`SELECT count(*) FROM edges WHERE src = 'n5'`)))[1]);
    const tb = performance.now();
    const b = await commitR(small, exp, 'req-cc-B', r2);
    const bWait = performance.now() - tb;
    const ares = await a;
    sink.put({metric: 'concurrency', schema: 'R', first: {ok: ares.ok, ms: ms(ares.ms)}, second: {ok: b.ok, reason: b.reason ?? null, waitedMs: ms(bWait)}, readsDuringFirstCommitMs: readTimes.map(ms), elapsedMs: ms(performance.now() - t0)});
    await r2.end();
    await r3.end();
  }
  // A deliberate conflict, and a failure after the data statement: nothing may be left behind.
  for (const schema of ['R', 'G']) {
    const c = schema === 'R' ? r : g;
    const counts = schema === 'R' ? countsR : countsG;
    const commit = schema === 'R' ? commitR : commitG;
    const pl = (schema === 'R' ? planR : planG)(partUniverse, 100, `x${schema}`);
    const b = await counts();
    const cms = [];
    let res;
    for (let i = 0; i < 7; i++) { res = await commit(pl, b.revision - 1, `req-conflict-${schema}-${n}-${i}`); cms.push(res.ms); }
    const a = await counts();
    sink.put({metric: 'conflict', schema, wrongExpected: b.revision - 1, result: res.ok ? 'ok' : res.reason, runs: st(cms), before: b, after: a, unchanged: JSON.stringify(a) === JSON.stringify(b)});
    // failure after the data statement: a request id that exists already (unique violation at the last statement)
    const b2 = await counts();
    let err = null;
    const t = performance.now();
    try {
      await c.query('BEGIN');
      await c.query('UPDATE revision SET n = n + 1 WHERE n = ' + b2.revision);
      if (schema === 'R') await c.query({text: sqlFile('sql/commit-r.sql'), values: [JSON.stringify(pl), b2.revision + 1]});
      else await c.query(planCypher(pl).map(q => `SELECT * FROM cypher('${GRAPH}', $$ ${q} $$) AS (r agtype)`).join('; '));
      await c.query(`INSERT INTO requests (request_id, revision) VALUES ('${firstReq[schema]}', ${b2.revision + 1})`);
      await c.query('COMMIT');
    } catch (e) { err = String(e.message).slice(0, 120); await c.query('ROLLBACK'); }
    const a2 = await counts();
    sink.put({metric: 'atomicity', schema, error: err, ms: ms(performance.now() - t), before: b2, after: a2, unchanged: JSON.stringify(a2) === JSON.stringify(b2)});
  }
}

const round = o => Object.fromEntries(Object.entries(o).map(([k, v]) => [k, typeof v === 'number' ? R(v) : v]));

/** The engine's diff of the part against the part after the same change, and the cost of reading the part again. */
async function diffComparison(engine, beforePart, partAfter, plan, size) {
  const before = beforePart;
  const after = partJson(partAfter);
  const open = async () => {
    const s = await engine.openSession();
    const a = await s.run({op: 'import', graph: before, limit: 400, scene: false});
    if (!a.ok) throw new Error(a.error);
    return s;
  };
  try {
    const s = await open();
    const times = [];
    let answer;
    for (let i = 0; i < 5; i++) {
      const [a, t] = await timed(() => s.run({op: 'diff', graph: after, apply: false, scene: false}));
      times.push(t);
      answer = a;
    }
    await s.close();
    const applyTimes = [];
    for (let i = 0; i < 3; i++) {
      const s2 = await open();
      const [a, t] = await timed(() => s2.run({op: 'diff', graph: after, apply: true, scene: false}));
      if (!a.ok) throw new Error(a.error);
      applyTimes.push(t);
      await s2.close();
    }
    const patchTimes = [];
    let patchOk = null;
    for (let i = 0; i < 3; i++) {
      const s3 = await open();
      const [a, t] = await timed(() => s3.run({op: 'patch', patch: planPatch(plan), scene: false}));
      patchOk = a.ok ? true : String(a.error).slice(0, 120);
      patchTimes.push(t);
      await s3.close();
    }
    // The reload of the part from store R: nodes and edges of the part by id (what a diff path must read).
    const nodeIds = after.nodes.map(x => x.id), edgeIds = after.edges.map(x => x.id);
    const reload = [];
    let reloaded = 0;
    for (let i = 0; i < 4; i++) {
      const [rr, t] = await timed(async () => {
        const a = await r.query({text: 'SELECT id, kind, label FROM nodes WHERE id = ANY($1::text[])', values: [nodeIds], rowMode: 'array'});
        const b = await r.query({text: 'SELECT id, kind, src, dst, since FROM edges WHERE id = ANY($1::text[])', values: [edgeIds], rowMode: 'array'});
        return a.rows.length + b.rows.length;
      });
      reload.push(t);
      reloaded = rr;
    }
    sink.put({
      metric: 'diff', size, partNodes: before.nodes.length, partEdges: before.edges.length, partAfterNodes: after.nodes.length, partAfterEdges: after.edges.length,
      expressible: answer.expressible, diffNodes: answer.nodes, diffEdges: answer.edges, diffMs: st(times), diffApplyMs: st(applyTimes), patchApplyMs: st(patchTimes), patchOk,
      reloadRows: reloaded, reloadFirstMs: ms(reload[0]), reloadWarm: st(reload.slice(1)),
    });
  } catch (e) {
    sink.put({metric: 'diff', size, status: 'failed', error: String(e.message).slice(0, 300)});
  }
}

// ---- Arqlet query layer on the same graph (baseline for #539) -------------------------------------------------------------

async function phaseArqlet() {
  const engine = loadNativeEngine();
  const s = await engine.openSession();
  const [a, loadMs] = await timed(() => s.run({op: 'import', graph: {nodes: graph.nodes, edges: graph.edges}, limit: 400, scene: false}));
  if (!a.ok) { sink.put({metric: 'arqlet-filter', status: 'failed', error: a.error}); return; }
  const chunk = 200000;
  const [, payloadMs] = await timed(async () => {
    for (let i = 0; i < m; i += chunk) {
      const edges = {};
      for (let j = i; j < Math.min(m, i + chunk); j++) edges[graph.edges[j].id] = {since: since[j]};
      const b = await s.run({op: 'payload', set: {edges}});
      if (!b.ok) throw new Error(b.error);
    }
  });
  sink.put({metric: 'arqlet-load', importMs: ms(loadMs), payloadMs: ms(payloadMs)});
  const x = 500, y = SINCE_RANGE - 2;
  const cases = {
    eq: `MATCH ()-[r {since: ${x}}]->() RETURN count(r)`,
    eqwhere: `MATCH ()-[r]->() WHERE r.since = ${x} RETURN count(r)`,
    range: `MATCH ()-[r]->() WHERE r.since > ${y} RETURN count(r)`,
  };
  for (const [id, q] of Object.entries(cases)) {
    const [first, firstMs] = await timed(() => s.run({op: 'query', query: q}));
    if (!first.ok) { sink.put({metric: 'arqlet-filter', case: id, status: 'failed', error: String(first.error).slice(0, 200)}); continue; }
    const ts = [];
    for (let i = 0; i < 7; i++) ts.push((await timed(() => s.run({op: 'query', query: q})))[1]);
    sink.put({metric: 'arqlet-filter', case: id, status: 'ok', query: q, count: first.rows[0][0], firstMs: ms(firstMs), ...st(ts)});
  }
  await s.close();
}

for (const p of phases) {
  if (p === 'scope') await phaseScope();
  else if (p === 'blocks') await phaseBlocks();
  else if (p === 'filter') await phaseFilter();
  else if (p === 'commit') await phaseCommit();
  else if (p === 'arqlet') await phaseArqlet();
}
sink.put({metric: 'sizes', R: Number((await r.query('SELECT pg_database_size(current_database()) AS s')).rows[0].s), G: Number((await g.query('SELECT pg_database_size(current_database()) AS s')).rows[0].s), rssMB: R(process.memoryUsage().rss / 1048576, 1), maxRssMB: R(process.resourceUsage().maxRSS / 1024, 1)});
await r.end();
await g.end();
if (!keep) {
  await admin.query(`DROP DATABASE IF EXISTS ${dbName('r', n)} WITH (FORCE)`);
  await admin.query(`DROP DATABASE IF EXISTS ${dbName('g', n)} WITH (FORCE)`);
}
await admin.end();
process.exit(0);
