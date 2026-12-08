// DuckDB (npm @duckdb/node-api, DuckDB 2.0.1), persistent file, two tables nodes and edges, bulk-loaded with COPY from CSV.
// mode 'sql': plain SQL (recursive CTEs, the columnar relational baseline). mode 'pgq': DuckPGQ (community extension, SQL/PGQ:
// CREATE PROPERTY GRAPH and GRAPH_TABLE ... MATCH) for every case; the expand reads through GRAPH_TABLE too.
import {DuckDBInstance} from '@duckdb/node-api';
import {mkdirSync, rmSync} from 'node:fs';
import {join} from 'node:path';
import {dirSize, normalizeRows, writeLines} from './lib.mjs';

const extensionDirectory = join(import.meta.dirname, '../../../target/oracle-ext');

// DuckDB allows one recursive reference, so the plain SQL mode walks an adjacency table with both directions of every edge
// (built at load, counted in the load time and the size on disk).
const sqlHops = k => `WITH RECURSIVE r(id, d) AS (SELECT '$S', 0
  UNION SELECT adj.b, r.d + 1 FROM r JOIN adj ON adj.a = r.id WHERE r.d < ${k})`;

const SQL = {
  point: `SELECT id, kind, label FROM nodes WHERE id = '$S'`,
  hop1: `${sqlHops(1)} SELECT count(DISTINCT id) FROM r WHERE id <> '$S'`,
  hop2: `${sqlHops(2)} SELECT count(DISTINCT id) FROM r WHERE id <> '$S'`,
  hop3: `${sqlHops(3)} SELECT count(DISTINCT id) FROM r WHERE id <> '$S'`,
  typed2: `SELECT count(*) FROM edges e1 JOIN edges e2 ON e2.source = e1.target WHERE e1.source = '$S' AND e1.kind = 'calls' AND e2.kind = 'reads'`,
  'scan-filter': `SELECT count(*) FROM nodes WHERE kind = 'database' AND label LIKE '%7'`,
  'agg-node-kind': 'SELECT kind AS k, count(*) AS c FROM nodes GROUP BY kind ORDER BY k',
  'agg-edge-kind': 'SELECT kind AS k, count(*) AS c FROM edges GROUP BY kind ORDER BY k',
  'agg-degree-top': 'SELECT source AS id, count(*) AS d FROM edges GROUP BY source ORDER BY d DESC, id LIMIT 5',
};

const gt = body => `GRAPH_TABLE (g MATCH ${body})`;
const PGQ = {
  point: `SELECT id, kind, label FROM ${gt(`(n:nodes WHERE n.id = '$S') COLUMNS (n.id AS id, n.kind AS kind, n.label AS label)`)}`,
  hop1: `SELECT count(DISTINCT b) FROM ${gt(`(a:nodes WHERE a.id = '$S')-[e:E]-(m:nodes) COLUMNS (m.id AS b)`)} WHERE b <> '$S'`,
  hop2: `SELECT count(DISTINCT b) FROM ${gt(`(a:nodes WHERE a.id = '$S')-[e:E]-{1,2}(m:nodes) COLUMNS (m.id AS b)`)} WHERE b <> '$S'`,
  hop3: `SELECT count(DISTINCT b) FROM ${gt(`(a:nodes WHERE a.id = '$S')-[e:E]-{1,3}(m:nodes) COLUMNS (m.id AS b)`)} WHERE b <> '$S'`,
  typed2: `SELECT count(*) FROM ${gt(`(a:nodes WHERE a.id = '$S')-[e1:E WHERE e1.kind = 'calls']->(b:nodes)-[e2:E WHERE e2.kind = 'reads']->(c:nodes) COLUMNS (c.id AS c)`)}`,
  'scan-filter': `SELECT count(*) FROM ${gt(`(n:nodes WHERE n.kind = 'database') COLUMNS (n.label AS l)`)} WHERE l LIKE '%7'`,
  'agg-node-kind': `SELECT k, count(*) AS c FROM ${gt(`(n:nodes) COLUMNS (n.kind AS k)`)} GROUP BY k ORDER BY k`,
  'agg-edge-kind': `SELECT k, count(*) AS c FROM ${gt(`(a:nodes)-[e:E]->(b:nodes) COLUMNS (e.kind AS k)`)} GROUP BY k ORDER BY k`,
  'agg-degree-top': `SELECT id, count(*) AS d FROM ${gt(`(a:nodes)-[e:E]->(b:nodes) COLUMNS (a.id AS id)`)} GROUP BY id ORDER BY d DESC, id LIMIT 5`,
};

export async function openDuck(mode, {dataDir}) {
  rmSync(dataDir, {recursive: true, force: true});
  mkdirSync(dataDir, {recursive: true});
  const instance = await DuckDBInstance.create(join(dataDir, 'graph.duckdb'));
  const conn = await instance.connect();
  const run = async text => normalizeRows((await conn.runAndReadAll(text)).getRows());
  const texts = mode === 'pgq' ? PGQ : SQL;
  const sub = (text, seed) => text.replaceAll('$S', seed);
  return {
    supports: id => id in texts,
    async load(graph) {
      let pgqVersion = null;
      if (mode === 'pgq') {
        await conn.run(`SET extension_directory='${extensionDirectory}'`);
        await conn.run('LOAD duckpgq');
        await conn.run("SET active_grammar_extensions = ['duckpgq']");
        pgqVersion = (await run("SELECT extension_version FROM duckdb_extensions() WHERE extension_name = 'duckpgq'"))[0][0];
      }
      await conn.run('CREATE TABLE nodes (id VARCHAR PRIMARY KEY, kind VARCHAR, label VARCHAR, owner VARCHAR)');
      await conn.run('CREATE TABLE edges (id VARCHAR PRIMARY KEY, kind VARCHAR, source VARCHAR, target VARCHAR)');
      await writeLines(join(dataDir, 'nodes.csv'), graph.nodes.map(x => `${x.id},${x.kind},${x.label},`));
      await writeLines(join(dataDir, 'edges.csv'), graph.edges.map(x => `${x.id},${x.kind},${x.source},${x.target}`));
      await conn.run(`COPY nodes FROM '${join(dataDir, 'nodes.csv')}' (HEADER false)`);
      await conn.run(`COPY edges FROM '${join(dataDir, 'edges.csv')}' (HEADER false)`);
      rmSync(join(dataDir, 'nodes.csv'));
      rmSync(join(dataDir, 'edges.csv'));
      if (mode === 'sql') await conn.run('CREATE TABLE adj AS SELECT source AS a, target AS b FROM edges UNION ALL SELECT target, source FROM edges');
      if (mode === 'pgq') {
        await conn.run('CREATE PROPERTY GRAPH g VERTEX TABLES (nodes) EDGE TABLES (edges SOURCE KEY (source) REFERENCES nodes (id) DESTINATION KEY (target) REFERENCES nodes (id) LABEL E)');
      }
      await conn.run('CHECKPOINT');
      return {durability: 'persistent file, WAL, checkpointed', importPath: 'COPY FROM csv (the csv write time is included in loadMs)', duckpgqExtensionVersion: pgqVersion, indexes: mode === 'sql' ? 'primary keys (ART); adjacency table adj(a, b), no secondary index' : 'primary keys (ART); no secondary index'};
    },
    diskBytes: dir => dirSize(dir),
    async query(c, seed) {
      return run(sub(texts[c.id], seed));
    },
    async expand(seed, k) {
      const hop = mode === 'pgq'
        ? `SELECT DISTINCT b FROM ${gt(`(a:nodes WHERE a.id = '${seed}')-[e:E]-{1,${k}}(m:nodes) COLUMNS (m.id AS b)`)}`
        : `${sqlHops(k).replaceAll('$S', seed)} SELECT DISTINCT id FROM r`;
      const ids = new Set([seed, ...(await run(hop)).map(r => r[0])]);
      const list = [...ids].map(x => `'${x}'`).join(',');
      const nodes = await run(`SELECT id, kind, label FROM nodes WHERE id IN (${list})`);
      const edges = await run(`SELECT id, kind, source, target FROM edges WHERE source IN (${list}) AND target IN (${list})`);
      return {nodes: nodes.map(([id, kind, label]) => ({id, kind, label})), edges: edges.map(([id, kind, source, target]) => ({id, kind, source, target}))};
    },
    async write(w) {
      switch (w.type) {
        case 'addNode': await conn.run(`INSERT INTO nodes (id, kind, label) VALUES ('${w.id}', '${w.kind}', '${w.label}')`); break;
        case 'addEdge': await conn.run(`INSERT INTO edges VALUES ('${w.id}', '${w.kind}', '${w.source}', '${w.target}')`); break;
        case 'setProp': await conn.run(`UPDATE nodes SET owner = '${w.value}' WHERE id = '${w.id}'`); break;
        case 'deleteEdge': await conn.run(`DELETE FROM edges WHERE id = '${w.id}'`); break;
      }
    },
    async close() {
      conn.closeSync?.();
      instance.closeSync?.();
    },
  };
}
