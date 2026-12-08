// The relational floor: plain SQLite (node:sqlite of Node 24, SQLite 3.53) with two tables and recursive CTEs. No graph extension,
// no Cypher: the cases are hand-written SQL with the same meaning. Persistent file, WAL, synchronous=NORMAL.
import {DatabaseSync} from 'node:sqlite';
import {mkdirSync, rmSync} from 'node:fs';
import {join} from 'node:path';
import {dirSize, normalizeRows} from './lib.mjs';

export const info = {
  name: 'sqlite',
  setup: 'B/C',
  version: () => `SQLite ${new DatabaseSync(':memory:').prepare('select sqlite_version() v').get().v} (node:sqlite, ${process.version})`,
  license: 'public domain (SQLite); MIT (Node.js)',
  source: 'bundled with Node.js 24 (node:sqlite)',
  isArqlet: false,
};

const hops = k => `WITH RECURSIVE r(id, d) AS (SELECT :s, 0
  UNION SELECT e.target, r.d + 1 FROM r JOIN edges e ON e.source = r.id WHERE r.d < ${k}
  UNION SELECT e.source, r.d + 1 FROM r JOIN edges e ON e.target = r.id WHERE r.d < ${k})`;

const SQL = {
  point: 'SELECT id, kind, label FROM nodes WHERE id = :s',
  hop1: `${hops(1)} SELECT count(DISTINCT id) FROM r WHERE id <> :s`,
  hop2: `${hops(2)} SELECT count(DISTINCT id) FROM r WHERE id <> :s`,
  hop3: `${hops(3)} SELECT count(DISTINCT id) FROM r WHERE id <> :s`,
  typed2: `SELECT count(*) FROM edges e1 JOIN edges e2 ON e2.source = e1.target WHERE e1.source = :s AND e1.kind = 'calls' AND e2.kind = 'reads'`,
  'scan-filter': `SELECT count(*) FROM nodes WHERE kind = 'database' AND substr(label, -1) = '7'`,
  'agg-node-kind': 'SELECT kind AS k, count(*) AS c FROM nodes GROUP BY kind ORDER BY k',
  'agg-edge-kind': 'SELECT kind AS k, count(*) AS c FROM edges GROUP BY kind ORDER BY k',
  'agg-degree-top': 'SELECT source AS id, count(*) AS d FROM edges GROUP BY source ORDER BY d DESC, id LIMIT 5',
};

export async function open({dataDir}) {
  rmSync(dataDir, {recursive: true, force: true});
  mkdirSync(dataDir, {recursive: true});
  const db = new DatabaseSync(join(dataDir, 'graph.sqlite'));
  db.exec('PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;');
  const stmts = new Map();
  const prepared = text => stmts.get(text) ?? (stmts.set(text, db.prepare(text)), stmts.get(text));
  return {
    supports: id => id in SQL,
    async load(graph) {
      db.exec('CREATE TABLE nodes (id TEXT PRIMARY KEY, kind TEXT, label TEXT, owner TEXT); CREATE TABLE edges (id TEXT PRIMARY KEY, kind TEXT, source TEXT, target TEXT);');
      db.exec('BEGIN');
      const n = db.prepare('INSERT INTO nodes (id, kind, label) VALUES (?, ?, ?)');
      for (const x of graph.nodes) n.run(x.id, x.kind, x.label);
      const e = db.prepare('INSERT INTO edges (id, kind, source, target) VALUES (?, ?, ?, ?)');
      for (const x of graph.edges) e.run(x.id, x.kind, x.source, x.target);
      db.exec('COMMIT');
      db.exec('CREATE INDEX edges_source ON edges (source); CREATE INDEX edges_target ON edges (target); ANALYZE;');
      db.exec('PRAGMA wal_checkpoint(TRUNCATE)');
      return {durability: 'WAL, synchronous=NORMAL', indexes: 'primary keys, edges(source), edges(target)'};
    },
    diskBytes: dir => dirSize(dir),
    async query(c, seed) {
      const st = prepared(SQL[c.id]);
      return normalizeRows(st.all(...(SQL[c.id].includes(':s') ? [{s: seed}] : [])).map(r => Object.values(r)));
    },
    async expand(seed, k) {
      const nodes = prepared(`${hops(k)} SELECT n.id, n.kind, n.label FROM nodes n WHERE n.id IN (SELECT id FROM r)`).all({s: seed});
      const list = nodes.map(x => `'${x.id}'`).join(',');
      const edges = db.prepare(`SELECT id, kind, source, target FROM edges WHERE source IN (${list}) AND target IN (${list})`).all();
      return {nodes: nodes.map(x => ({...x})), edges: edges.map(x => ({...x}))};
    },
    async write(w) {
      switch (w.type) {
        case 'addNode': prepared('INSERT INTO nodes (id, kind, label) VALUES (?, ?, ?)').run(w.id, w.kind, w.label); break;
        case 'addEdge': prepared('INSERT INTO edges (id, kind, source, target) VALUES (?, ?, ?, ?)').run(w.id, w.kind, w.source, w.target); break;
        case 'setProp': prepared('UPDATE nodes SET owner = ? WHERE id = ?').run(w.value, w.id); break;
        case 'deleteEdge': prepared('DELETE FROM edges WHERE id = ?').run(w.id); break;
      }
    },
    async close() {
      db.close();
    },
  };
}
