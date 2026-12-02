// A GraphSource (packages/engine-client/source-cache.d.ts) over the tables of db.mjs: one `source` value per graph.
// A revision is one counter row; the structure is read in one REPEATABLE READ transaction together with that row.
// Properties are in a jsonb column and arrive by demand. As of a revision: only the latest is kept, so asking for another
// throws (the cache's next `use` refreshes the source), the contract of `loadProperties`.
export function createPostgresSource(db) {
  const reads = {latest: 0, key: 0, structure: 0, properties: 0, column: 0};
  const asNumber = v => Number(v);
  const pick = (rows, keys) => Object.fromEntries(rows.map(r =>
    [r.id, keys ? Object.fromEntries(keys.filter(k => k in r.props).map(k => [k, r.props[k]])) : r.props]));
  return {
    reads,
    async latestRevision(source) {
      reads.latest++;
      const rows = await db.query(`SELECT revision FROM revisions WHERE source = $1`, [source]);
      if (!rows.length) throw Error(`Unknown source ${source}`);
      return asNumber(rows[0].revision);
    },
    async latestKey(source) {
      reads.key++;
      const rows = await db.query(`SELECT revision, key FROM revisions WHERE source = $1`, [source]);
      if (!rows.length) throw Error(`Unknown source ${source}`);
      return {key: rows[0].key, revision: asNumber(rows[0].revision)};
    },
    async loadRevision(source) {
      reads.structure++;
      return db.tx(async t => {
        const [row] = await t.query(`SELECT revision, key FROM revisions WHERE source = $1`, [source]);
        if (!row) throw Error(`Unknown source ${source}`);
        const nodes = await t.query(`SELECT id, kind, label, parent_id FROM nodes WHERE source = $1 ORDER BY id`, [source]);
        const edges = await t.query(`SELECT id, src, dst, kind FROM edges WHERE source = $1 ORDER BY id`, [source]);
        return {
          revision: asNumber(row.revision),
          key: row.key,
          graph: {
            nodes: nodes.map(n => ({id: n.id, kind: n.kind, label: n.label, parentId: n.parent_id})),
            edges: edges.map(e => ({id: e.id, source: e.src, target: e.dst, kind: e.kind})),
          },
        };
      });
    },
    async loadProperties(source, revision, ids, keys) {
      reads.properties++;
      const [row] = await db.query(`SELECT revision FROM revisions WHERE source = $1`, [source]);
      if (!row || asNumber(row.revision) !== Number(revision)) throw Error(`Revision ${revision} of ${source} is gone`);
      const nodes = ids.nodes.length ? await db.query(`SELECT id, props FROM nodes WHERE source = $1 AND id = ANY($2)`, [source, ids.nodes]) : [];
      const edges = ids.edges.length ? await db.query(`SELECT id, props FROM edges WHERE source = $1 AND id = ANY($2)`, [source, ids.edges]) : [];
      return {nodes: pick(nodes, keys), edges: pick(edges, keys)};
    },
    // One key of every element of the kinds in one query (a demand for a whole column, e.g. a property-index query).
    async loadColumn(source, revision, {on, key, kinds}) {
      reads.column++;
      const [row] = await db.query(`SELECT revision FROM revisions WHERE source = $1`, [source]);
      if (!row || asNumber(row.revision) !== Number(revision)) throw Error(`Revision ${revision} of ${source} is gone`);
      const table = on === 'edges' ? 'edges' : 'nodes';
      const rows = await db.query(
        `SELECT id, props -> $2 AS v FROM ${table} WHERE source = $1 AND jsonb_exists(props, $2) AND ($3::text[] IS NULL OR kind = ANY($3))`,
        [source, key, kinds?.length ? kinds : null]);
      return Object.fromEntries(rows.map(r => [r.id, {[key]: r.v}]));
    },
    async listKeys(source) {
      const rows = await db.query(
        `SELECT 'nodes' AS t, kind, array_agg(DISTINCT k) AS keys FROM nodes, jsonb_object_keys(props) k WHERE source = $1 GROUP BY kind
         UNION ALL
         SELECT 'edges', kind, array_agg(DISTINCT k) FROM edges, jsonb_object_keys(props) k WHERE source = $1 GROUP BY kind`, [source]);
      const out = {nodes: {}, edges: {}};
      for (const r of rows) out[r.t][r.kind] = r.keys;
      return out;
    },
  };
}

/**
 * The traversal the engine answers with `MATCH (a)-[:imports*1..H]->(b) WHERE id(a) = $start RETURN DISTINCT id(b)`, in SQL:
 * a recursive CTE over the edge table. Ids sorted in JavaScript (the databases' collations differ from the engine's order).
 */
export async function reachable(db, source, start, hops, kind = 'imports') {
  const rows = await db.query(
    `WITH RECURSIVE walk(id, depth) AS (
       SELECT dst, 1 FROM edges WHERE source = $1 AND src = $2 AND kind = $4
       UNION
       SELECT e.dst, w.depth + 1 FROM walk w JOIN edges e ON e.source = $1 AND e.src = w.id AND e.kind = $4 WHERE w.depth < $3
     ) SELECT DISTINCT id FROM walk`, [source, start, hops, kind]);
  return rows.map(r => r.id).sort();
}
