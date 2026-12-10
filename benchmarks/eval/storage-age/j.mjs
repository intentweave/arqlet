// Schema J of the storage-adapter measurement (ADR 0042 section 9): a customer-like schema (entity and relationship tables with
// jsonb properties) with versions and variants as a snapshot plus overlays. Loader, overlay generator and the merged views.
// Evaluation only. The graph and the seeds are those of lib.mjs.
import {readFileSync} from 'node:fs';
import {join} from 'node:path';
import {EDGE_KINDS, NODE_KINDS, SINCE_RANGE, connect, copyFile, lcg, makeGraph, timed} from './lib.mjs';

export const sql = name => readFileSync(join(import.meta.dirname, 'sql', name), 'utf8');
export const dbNameJ = n => `arq_j_${n}`;
const dbSize = async c => Number((await c.query('SELECT pg_database_size(current_database()) AS s')).rows[0].s);
const num = async (c, text) => Number((await c.query(text)).rows[0].s);

/** Schema J, base rows only (the rows of snapshot 1). Returns the client and the timings of the steps in ms. */
export async function loadJ(admin, graph, since) {
  const n = graph.nodes.length;
  const name = dbNameJ(n);
  await admin.query(`DROP DATABASE IF EXISTS ${name} WITH (FORCE)`);
  await admin.query(`CREATE DATABASE ${name}`);
  const c = await connect(name);
  await c.query('SET statement_timeout = 600000');
  const steps = {};
  await c.query(sql('schema-j.sql') + sql('common-j.sql'));
  const nodeLines = function* () { for (const x of graph.nodes) yield `${x.id}\t${x.kind}\t{"label": "${x.label}"}`; };
  const edgeLines = function* () { let i = 0; for (const e of graph.edges) yield `${e.id}\t${e.kind}\t${e.source}\t${e.target}\t{"since": ${since[i++]}}`; };
  [, steps.copyNodesMs] = await timed(() => copyFile(c, 'entity', 'id, kind, props', nodeLines(), `j-nodes-${n}.tsv`));
  [, steps.copyEdgesMs] = await timed(() => copyFile(c, 'relationship', 'id, kind, src, dst, props', edgeLines(), `j-edges-${n}.tsv`));
  const idx = {};
  for (const stmt of sql('indexes-j.sql').split('\n').filter(l => l.startsWith('CREATE INDEX'))) {
    const iname = /CREATE INDEX (\w+)/.exec(stmt)[1];
    idx[iname] = (await timed(() => c.query(stmt)))[1];
  }
  steps.indexMs = Object.values(idx).reduce((a, b) => a + b, 0);
  steps.indexBuildMs = idx;
  [, steps.vacuumMs] = await timed(() => c.query('VACUUM ANALYZE'));
  steps.totalMs = steps.copyNodesMs + steps.copyEdgesMs + steps.indexMs + steps.vacuumMs;
  steps.dbBytes = await dbSize(c);
  steps.tableBytes = await num(c, `SELECT pg_table_size('entity') + pg_table_size('relationship') AS s`);
  steps.indexBytes = await num(c, `SELECT pg_indexes_size('entity') + pg_indexes_size('relationship') AS s`);
  steps.indexBytesBy = Object.fromEntries((await c.query(`SELECT indexrelid::regclass::text AS name, pg_relation_size(indexrelid) AS b FROM pg_index WHERE indrelid IN ('entity'::regclass, 'relationship'::regclass)`)).rows.map(r => [r.name, Number(r.b)]));
  return {client: c, name, steps};
}

const OP_MIX = {modify: 0.7, del: 0.15, add: 0.15};
const NULL = '\\N';

/**
 * Rows of one overlay, as COPY lines. `ents` and `rels` are the row counts. Picks are drawn without replacement from the base ids
 * (mulberry32, `seed`); `overlap` of them (25 %) come from the previous overlay of the chain's picks, so that "newest wins" is
 * exercised. 70 % of the rows modify a base row (label, or since), 15 % delete one (a tombstone), 15 % add a new element (an entity,
 * or a relationship between two base entities). Returns lines and the picked base indexes (for the next overlay).
 */
export function genOverlay({graph, since, id, ents, rels, seed, revision = 1, prev = null}) {
  const next = lcg(seed);
  const n = graph.nodes.length, m = graph.edges.length;
  const out = {entLines: [], relLines: [], pickedEnts: [], pickedRels: []};
  const draw = (count, universe, prevPicks, picked) => {
    const nAdd = Math.round(count * OP_MIX.add), nDel = Math.round(count * OP_MIX.del), nMod = count - nAdd - nDel;
    const need = nMod + nDel;
    const seen = new Set();
    const overlapN = prevPicks ? Math.min(Math.floor(need * 0.25), prevPicks.length) : 0;
    for (let i = 0; i < overlapN; i++) {
      const x = prevPicks[Math.floor(next() * prevPicks.length)];
      if (!seen.has(x)) { seen.add(x); picked.push(x); }
    }
    let guard = 0;
    while (picked.length < need && guard++ < need * 50) {
      const x = Math.floor(next() * universe);
      if (!seen.has(x)) { seen.add(x); picked.push(x); }
    }
    return {nAdd, nDel, nMod};
  };
  const e = draw(ents, n, prev?.pickedEnts, out.pickedEnts);
  e.nMod = Math.min(e.nMod, out.pickedEnts.length);
  out.pickedEnts.forEach((i, j) => {
    const x = graph.nodes[i];
    out.entLines.push(j < e.nMod
      ? `${id}\t${x.id}\tupsert\t${x.kind}\t{"label": "Changed ${id} ${i}"}\t${revision}`
      : `${id}\t${x.id}\tdelete\t${NULL}\t${NULL}\t${revision}`);
  });
  for (let j = 0; j < e.nAdd; j++) out.entLines.push(`${id}\to${id}n${j}\tupsert\t${NODE_KINDS[j % 4]}\t{"label": "Overlay node ${j}"}\t${revision}`);
  const r = draw(rels, m, prev?.pickedRels, out.pickedRels);
  r.nMod = Math.min(r.nMod, out.pickedRels.length);
  out.pickedRels.forEach((i, j) => {
    const x = graph.edges[i];
    out.relLines.push(j < r.nMod
      ? `${id}\t${x.id}\tupsert\t${x.kind}\t${x.source}\t${x.target}\t{"since": ${Math.floor(next() * SINCE_RANGE)}}\t${revision}`
      : `${id}\t${x.id}\tdelete\t${NULL}\t${NULL}\t${NULL}\t${NULL}\t${revision}`);
  });
  for (let j = 0; j < r.nAdd; j++) {
    const a = `n${Math.floor(next() * n)}`, b = `n${Math.floor(next() * n)}`;
    out.relLines.push(`${id}\to${id}e${j}\tupsert\t${EDGE_KINDS[j % 3]}\t${a}\t${b}\t{"since": ${Math.floor(next() * SINCE_RANGE)}}\t${revision}`);
  }
  return out;
}

let nextOverlayId = 1;

/**
 * A variant of chain depth `depth` with `pct` percent of the entities and of the relationships changed in total (split evenly over
 * the levels, each level drawing 25 % of its picks from the level below). Returns {chain (ids, base first), top, rows}.
 */
export async function makeVariant(c, graph, since, {depth, pct, tag, seed}) {
  const n = graph.nodes.length, m = graph.edges.length;
  const chain = [];
  let prev = null, prevId = null;
  const rows = {entities: 0, relationships: 0};
  for (let level = 0; level < depth; level++) {
    const id = nextOverlayId++;
    await c.query({text: 'INSERT INTO overlay (id, snapshot_id, base_overlay, name, revision) VALUES ($1, 1, $2, $3, 1)', values: [id, prevId, `${tag}-L${level + 1}`]});
    const ents = Math.round(n * pct / 100 / depth), rels = Math.round(m * pct / 100 / depth);
    const o = genOverlay({graph, since, id, ents, rels, seed: seed * 10 + level, prev});
    if (o.entLines.length) await copyFile(c, 'overlay_entity', 'overlay_id, entity_id, op, kind, props, revision', o.entLines, `j-oe-${id}.tsv`);
    if (o.relLines.length) await copyFile(c, 'overlay_relationship', 'overlay_id, relationship_id, op, kind, src, dst, props, revision', o.relLines, `j-or-${id}.tsv`);
    rows.entities += o.entLines.length;
    rows.relationships += o.relLines.length;
    chain.push(id);
    prev = o;
    prevId = id;
  }
  await c.query('VACUUM ANALYZE overlay_entity');
  await c.query('VACUUM ANALYZE overlay_relationship');
  return {tag, depth, pct, chain, top: chain[chain.length - 1], rows};
}

/** The chain of an overlay by the recursive query an adapter would run once per opened variant (newest first). */
export const chainSql = top => `WITH RECURSIVE ch(id, base_overlay, depth) AS (
  SELECT id, base_overlay, 0 FROM overlay WHERE id = ${top}
  UNION ALL SELECT o.id, o.base_overlay, ch.depth + 1 FROM overlay o JOIN ch ON o.id = ch.base_overlay)
SELECT id FROM ch ORDER BY depth`;

const KINDS = {
  entity: {base: 'entity', ov: 'overlay_entity', idc: 'entity_id', cols: ['kind', 'props']},
  relationship: {base: 'relationship', ov: 'overlay_relationship', idc: 'relationship_id', cols: ['kind', 'src', 'dst', 'props']},
};

/**
 * The merged read of a base and an overlay chain as one view. Newest overlay wins (the largest overlay id of the chain, because
 * a variant's overlay is created after its base) and a tombstone hides the row. Both styles hide the base row by an anti-join on
 * the overlay; they differ in how the newest upsert per id is found:
 *   lookup:   NOT EXISTS a newer row for the same id (index on (id, overlay_id)); can be pushed down per id.
 *   distinct: DISTINCT ON (id) over the chain's overlay rows, ORDER BY id, overlay_id DESC; resolves the whole chain.
 */
export function viewSql(kind, style, chain, name) {
  const k = KINDS[kind];
  const c = `ARRAY[${chain.join(',')}]`;
  const cols = k.cols.join(', ');
  const bcols = k.cols.map(x => `b.${x}`).join(', ');
  const ocols = k.cols.map(x => `o.${x}`).join(', ');
  const hidden = `SELECT 1 FROM ${k.ov} h WHERE h.${k.idc} = b.id AND h.overlay_id = ANY(${c})`;
  const upserts = style === 'lookup'
    ? `SELECT o.${k.idc} AS id, ${ocols} FROM ${k.ov} o WHERE o.overlay_id = ANY(${c}) AND o.op = 'upsert'
       AND NOT EXISTS (SELECT 1 FROM ${k.ov} n WHERE n.${k.idc} = o.${k.idc} AND n.overlay_id = ANY(${c}) AND n.overlay_id > o.overlay_id)`
    : `SELECT ${k.idc} AS id, ${cols} FROM (SELECT DISTINCT ON (${k.idc}) ${k.idc}, op, ${cols} FROM ${k.ov} WHERE overlay_id = ANY(${c}) ORDER BY ${k.idc}, overlay_id DESC) n WHERE op = 'upsert'`;
  return `CREATE OR REPLACE VIEW ${name} AS SELECT b.id, ${bcols} FROM ${k.base} b WHERE NOT EXISTS (${hidden}) UNION ALL ${upserts}`;
}

export async function createViews(c, style, chain, tag) {
  const ev = `ev_${style}_${tag}`, xv = `xv_${style}_${tag}`;
  await c.query(viewSql('entity', style, chain, ev));
  await c.query(viewSql('relationship', style, chain, xv));
  return {E: ev, X: xv};
}

export async function dropViews(c, v) {
  await c.query(`DROP VIEW IF EXISTS ${v.E}; DROP VIEW IF EXISTS ${v.X}`);
}

/**
 * Materialises a merged read into a new snapshot (two tables with the indexes of the base). Returns timings in ms. `indexes: false`
 * stops after the CTAS (the read cost of the merge alone).
 */
export async function materialise(c, v, tag, {indexes = true} = {}) {
  const e = `entity_s${tag}`, x = `relationship_s${tag}`;
  const t = {};
  [, t.ctasEntityMs] = await timed(() => c.query(`CREATE TABLE ${e} AS SELECT id, kind, props FROM ${v.E}`));
  [, t.ctasRelationshipMs] = await timed(() => c.query(`CREATE TABLE ${x} AS SELECT id, kind, src, dst, props FROM ${v.X}`));
  t.ctasMs = t.ctasEntityMs + t.ctasRelationshipMs;
  if (indexes) {
    [, t.indexMs] = await timed(async () => {
      await c.query(`ALTER TABLE ${e} ADD PRIMARY KEY (id); CREATE INDEX ON ${e} (kind); CREATE INDEX ON ${e} USING gin (props jsonb_path_ops)`);
      await c.query(`ALTER TABLE ${x} ADD PRIMARY KEY (id); CREATE INDEX ON ${x} (kind); CREATE INDEX ON ${x} (src); CREATE INDEX ON ${x} (dst); CREATE INDEX ON ${x} USING gin (props jsonb_path_ops)`);
      await c.query(`ANALYZE ${e}; ANALYZE ${x}`);
    });
    t.totalMs = t.ctasMs + t.indexMs;
  }
  t.entities = await num(c, `SELECT count(*) AS s FROM ${e}`);
  t.relationships = await num(c, `SELECT count(*) AS s FROM ${x}`);
  t.bytes = await num(c, `SELECT pg_total_relation_size('${e}') + pg_total_relation_size('${x}') AS s`);
  return {E: e, X: x, ...t};
}

export const dropSnapshot = (c, s) => c.query(`DROP TABLE IF EXISTS ${s.E}; DROP TABLE IF EXISTS ${s.X}`);

export {makeGraph};
