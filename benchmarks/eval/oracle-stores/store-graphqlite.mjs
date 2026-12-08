// GraphQLite (SQLite extension with Cypher, MIT) loaded into node:sqlite (SQLite 3.53) from the extension binary of the pip package
// graphqlite (installed in a venv under target/, used only for its binary: this machine's Python cannot load extensions).
// Bulk load as the package's own bulk path does it (python graphqlite/graph/bulk.py): direct inserts into its tables with
// ids chosen by us, no Cypher parsing. Queries and writes are Cypher through SELECT cypher(...). One label N, one type E,
// kind/id/label as properties.
import {DatabaseSync} from 'node:sqlite';
import {mkdirSync, rmSync} from 'node:fs';
import {join} from 'node:path';
import {dirSize} from './lib.mjs';

const extension = join(import.meta.dirname, '../../../target/oracle-venv/lib/python3.13/site-packages/graphqlite/graphqlite.dylib');

export const info = {
  name: 'graphqlite',
  setup: 'B/C',
  version: () => `graphqlite 0.12.0 (pip), SQLite ${new DatabaseSync(':memory:').prepare('select sqlite_version() v').get().v} (node:sqlite)`,
  license: 'MIT',
  source: 'https://github.com/colliery-io/graphqlite (pip graphqlite 0.12.0)',
  isArqlet: false,
};

export async function open({dataDir}) {
  rmSync(dataDir, {recursive: true, force: true});
  mkdirSync(dataDir, {recursive: true});
  const db = new DatabaseSync(join(dataDir, 'graph.sqlite'), {allowExtension: true});
  db.loadExtension(extension);
  db.exec('PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;');
  const cypher = db.prepare('SELECT cypher(?) AS r');
  const q = text => {
    const out = cypher.get(text).r;
    if (out == null || out === '') return [];
    const parsed = JSON.parse(out);
    return Array.isArray(parsed) ? parsed.map(o => Object.values(o)) : [];
  };
  const s = v => `'${String(v).replaceAll("'", "\\'")}'`;
  return {
    supports: () => true,
    async load(graph) {
      db.prepare("SELECT cypher('RETURN 1')").get(); // creates the schema
      db.exec('BEGIN');
      const key = new Map();
      for (const k of ['id', 'kind', 'label']) key.set(k, Number(db.prepare('INSERT INTO property_keys (key) VALUES (?)').run(k).lastInsertRowid));
      const node = db.prepare('INSERT INTO nodes (id) VALUES (?)');
      const label = db.prepare("INSERT INTO node_labels (node_id, label) VALUES (?, 'N')");
      const prop = db.prepare('INSERT INTO node_props_text (node_id, key_id, value) VALUES (?, ?, ?)');
      const nodeId = new Map();
      graph.nodes.forEach((x, i) => {
        const id = i + 1;
        nodeId.set(x.id, id);
        node.run(id);
        label.run(id);
        prop.run(id, key.get('id'), x.id);
        prop.run(id, key.get('kind'), x.kind);
        prop.run(id, key.get('label'), x.label);
      });
      const edge = db.prepare("INSERT INTO edges (id, source_id, target_id, type) VALUES (?, ?, ?, 'E')");
      const eprop = db.prepare('INSERT INTO edge_props_text (edge_id, key_id, value) VALUES (?, ?, ?)');
      graph.edges.forEach((x, i) => {
        const id = i + 1;
        edge.run(id, nodeId.get(x.source), nodeId.get(x.target));
        eprop.run(id, key.get('id'), x.id);
        eprop.run(id, key.get('kind'), x.kind);
      });
      db.exec('COMMIT');
      db.exec('ANALYZE');
      db.exec('PRAGMA wal_checkpoint(TRUNCATE)');
      return {durability: 'WAL, synchronous=NORMAL', importPath: 'direct inserts into the extension tables (as the package bulk path), no Cypher parsing'};
    },
    diskBytes: dir => dirSize(dir),
    async query(c, seed) {
      return q(c.cypher(seed));
    },
    async expand(seed, k) {
      const rows = q(`MATCH (s:N {id: ${s(seed)}})-[*1..${k}]-(m:N) RETURN DISTINCT m.id, m.kind, m.label`);
      const own = q(`MATCH (n:N {id: ${s(seed)}}) RETURN n.id, n.kind, n.label`);
      const nodes = new Map();
      for (const [id, kind, label] of [...own, ...rows]) nodes.set(id, {id, kind, label});
      const list = `[${[...nodes.keys()].map(s).join(',')}]`;
      const edges = q(`MATCH (a:N)-[r:E]->(b:N) WHERE a.id IN ${list} AND b.id IN ${list} RETURN r.id, r.kind, a.id, b.id`);
      return {nodes: [...nodes.values()], edges: edges.map(([id, kind, source, target]) => ({id, kind, source, target}))};
    },
    async write(w) {
      switch (w.type) {
        case 'addNode': q(`CREATE (:N {id: ${s(w.id)}, kind: ${s(w.kind)}, label: ${s(w.label)}})`); break;
        case 'addEdge': q(`MATCH (a:N {id: ${s(w.source)}}), (b:N {id: ${s(w.target)}}) CREATE (a)-[:E {id: ${s(w.id)}, kind: ${s(w.kind)}}]->(b)`); break;
        case 'setProp': q(`MATCH (n:N {id: ${s(w.id)}}) SET n.${w.key} = ${s(w.value)}`); break;
        case 'deleteEdge': q(`MATCH (a:N {id: ${s(w.source)}})-[r:E {id: ${s(w.id)}}]->(b:N {id: ${s(w.target)}}) DELETE r`); break;
      }
    },
    async close() {
      db.close();
    },
  };
}
