// Loads the generated graph (oracle-stores/lib.mjs, seed 7) into schema R and schema G, once per size.
import {readFileSync} from 'node:fs';
import {join} from 'node:path';
import {CONTAINER, EDGE_KINDS, GRAPH, NODE_KINDS, SINCE_RANGE, connect, copyFile, docker, makeGraph, sinceValues, sqlFile, timed} from './lib.mjs';

const sql = name => readFileSync(join(import.meta.dirname, 'sql', name), 'utf8');
export const dbName = (schema, n) => `arq_${schema}_${n}`;

async function createDatabase(admin, name) {
  await admin.query(`DROP DATABASE IF EXISTS ${name} WITH (FORCE)`);
  await admin.query(`CREATE DATABASE ${name}`);
}

const dbSize = async c => Number((await c.query('SELECT pg_database_size(current_database()) AS s')).rows[0].s);

/** Schema R. Returns the timings of the steps in ms. */
export async function loadR(admin, graph, since) {
  const n = graph.nodes.length;
  const name = dbName('r', n);
  await createDatabase(admin, name);
  const c = await connect(name);
  const steps = {};
  await c.query(sql('schema-r.sql') + sql('common.sql'));
  const nodeLines = function* () { for (const x of graph.nodes) yield `${x.id}\t${x.kind}\t${x.label}\t\\N`; };
  const edgeLines = function* () { let i = 0; for (const e of graph.edges) yield `${e.id}\t${e.kind}\t${e.source}\t${e.target}\t${since[i++]}`; };
  [, steps.copyNodesMs] = await timed(() => copyFile(c, 'nodes', 'id, kind, label, parent', nodeLines(), `r-nodes-${n}.tsv`));
  [, steps.copyEdgesMs] = await timed(() => copyFile(c, 'edges', 'id, kind, src, dst, since', edgeLines(), `r-edges-${n}.tsv`));
  [, steps.indexMs] = await timed(() => c.query(sql('indexes-r.sql')));
  [, steps.vacuumMs] = await timed(() => c.query('VACUUM ANALYZE'));
  steps.totalMs = Object.values(steps).reduce((a, b) => a + b, 0);
  steps.dbBytes = await dbSize(c);
  steps.tableBytes = Number((await c.query(`SELECT pg_table_size('nodes') + pg_table_size('edges') AS s`)).rows[0].s);
  steps.indexBytes = Number((await c.query(`SELECT pg_indexes_size('nodes') + pg_indexes_size('edges') AS s`)).rows[0].s);
  return {client: c, name, steps};
}

/**
 * Schema G. The vertex and edge tables are filled with COPY straight into the label tables (graphid, agtype text), because the
 * CSV loader functions of AGE 1.8 (load_labels_from_file) take numeric ids and keep every property as a string (since would not
 * be an integer) and read files only below /tmp/age. The indexes are the ones a Cypher lookup by property needs.
 */
export async function loadG(admin, graph, since) {
  const n = graph.nodes.length;
  const name = dbName('g', n);
  await createDatabase(admin, name);
  const c = await connect(name, {age: true});
  const steps = {};
  await c.query(`CREATE EXTENSION age`);
  await c.query(`SELECT create_graph('${GRAPH}')`);
  for (const k of NODE_KINDS) await c.query(`SELECT create_vlabel('${GRAPH}', '${k}')`);
  for (const k of EDGE_KINDS) await c.query(`SELECT create_elabel('${GRAPH}', '${k}')`);
  await c.query(sql('common.sql'));
  const labelIds = {};
  for (const r of (await c.query(`SELECT l.id, l.name FROM ag_label l JOIN ag_graph g ON g.graphid = l.graph WHERE g.name = '${GRAPH}'`)).rows) labelIds[r.name] = BigInt(r.id);
  const gid = (label, entry) => (labelIds[label] << 48n) + BigInt(entry);
  const nodeKind = i => NODE_KINDS[i % 4];
  // Per label files: the node of index i has entry i + 1 in its label table; the edge of index i has entry i + 1.
  const t0 = performance.now();
  for (const kind of NODE_KINDS) {
    const lines = function* () { for (let i = 0; i < n; i++) if (nodeKind(i) === kind) yield `${gid(kind, i + 1)}\t{"id": "n${i}", "label": "Node ${i}"}`; };
    await copyFile(c, `${GRAPH}."${kind}"`, 'id, properties', lines(), `g-v-${kind}-${n}.tsv`);
  }
  steps.copyNodesMs = performance.now() - t0;
  const t1 = performance.now();
  for (const kind of EDGE_KINDS) {
    const lines = function* () {
      let i = 0;
      for (const e of graph.edges) {
        const s = Number(e.source.slice(1)), t = Number(e.target.slice(1));
        if (e.kind === kind) yield `${gid(kind, i + 1)}\t${gid(nodeKind(s), s + 1)}\t${gid(nodeKind(t), t + 1)}\t{"id": "${e.id}", "since": ${since[i]}}`;
        i++;
      }
    };
    await copyFile(c, `${GRAPH}."${kind}"`, 'id, start_id, end_id, properties', lines(), `g-e-${kind}-${n}.tsv`);
  }
  steps.copyEdgesMs = performance.now() - t1;
  for (const k of NODE_KINDS) await c.query(`SELECT setval('${GRAPH}."${k}_id_seq"', ${n + 1})`);
  for (const k of EDGE_KINDS) await c.query(`SELECT setval('${GRAPH}."${k}_id_seq"', ${graph.edges.length + 1})`);
  const idExpr = `agtype_access_operator(VARIADIC ARRAY[properties, '"id"'::agtype])`;
  [, steps.indexMs] = await timed(async () => {
    for (const k of NODE_KINDS) await c.query(`CREATE INDEX ON ${GRAPH}."${k}" USING btree (${idExpr})`);
    for (const k of EDGE_KINDS) {
      await c.query(`CREATE INDEX ON ${GRAPH}."${k}" USING btree (start_id)`);
      await c.query(`CREATE INDEX ON ${GRAPH}."${k}" USING btree (end_id)`);
      await c.query(`CREATE INDEX ON ${GRAPH}."${k}" USING btree (${idExpr})`);
    }
  });
  [, steps.vacuumMs] = await timed(() => c.query('VACUUM ANALYZE'));
  steps.totalMs = Object.values(steps).reduce((a, b) => a + b, 0);
  steps.dbBytes = await dbSize(c);
  const tabs = [...NODE_KINDS, ...EDGE_KINDS].map(k => `pg_table_size('${GRAPH}."${k}"')`).join(' + ');
  const idxs = [...NODE_KINDS, ...EDGE_KINDS].map(k => `pg_indexes_size('${GRAPH}."${k}"')`).join(' + ');
  steps.tableBytes = Number((await c.query(`SELECT ${tabs} AS s`)).rows[0].s);
  steps.indexBytes = Number((await c.query(`SELECT ${idxs} AS s`)).rows[0].s);
  return {client: c, name, steps};
}

export {sqlFile, SINCE_RANGE, CONTAINER, docker, makeGraph, sinceValues};
