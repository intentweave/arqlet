// The reference storage adapter (provisional, ADR 0042 and ADR 0043): answers the engine's block demands from SQL, the way
// `referenceBlocks` answers them from a whole graph. It certifies each block (every id and far end is in `nodes` or `missing`,
// counts for every id, children and kind lists with their counts), because the engine checks that and refuses what it cannot.
//
//   const adapter = createAdapter(store);
//   adapter.answer(demand.blocks, {revision})   // -> {ok: true, revision, blocks} or {ok: false, error: 'stale', storeRevision}
//
// Not here: refresh by diff (#585), queries with demand (#582), writes through the engine, ingest. Sessions of the engine hold
// no connection to this store; every call reads under one transaction, so the blocks of a call are of one revision.

/** The statements of the adapter, by the demand they serve; the harness checks that each is answered from an index. */
export const SQL = {
  nodes: 'SELECT id, kind, label, parent, properties FROM entities WHERE id IN (SELECT value FROM json_each(?))',
  ancestors: `WITH RECURSIVE up(id) AS (
      SELECT value FROM json_each(?)
      UNION
      SELECT e.parent FROM entities e JOIN up ON e.id = up.id WHERE e.parent IS NOT NULL)
    SELECT id, kind, label, parent, properties FROM entities WHERE id IN (SELECT id FROM up)`,
  edges: `SELECT id, kind, source, target, properties FROM relationships WHERE source IN (SELECT value FROM json_each(?))
    UNION
    SELECT id, kind, source, target, properties FROM relationships WHERE target IN (SELECT value FROM json_each(?))
    ORDER BY id`,
  outCounts: 'SELECT source AS id, COUNT(*) AS n FROM relationships WHERE source IN (SELECT value FROM json_each(?)) GROUP BY source',
  inCounts: 'SELECT target AS id, COUNT(*) AS n FROM relationships WHERE target IN (SELECT value FROM json_each(?)) GROUP BY target',
  children: 'SELECT parent, id FROM entities WHERE parent IN (SELECT value FROM json_each(?)) ORDER BY parent, id',
  kindCount: 'SELECT COUNT(*) AS n FROM entities WHERE kind = ?',
  kindPage: 'SELECT id FROM entities WHERE kind = ? AND id > ? ORDER BY id LIMIT ?',
};

/** The order of ids the engine's cursors use: UTF-8 bytes (a JavaScript string compare orders by UTF-16 code units). */
export const byteOrder = (a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b));
const sortedIds = list => [...new Set(list)].sort(byteOrder);

const nodeOf = r => ({id: r.id, kind: r.kind, label: r.label, parentId: r.parent, ...JSON.parse(r.properties)});
const edgeOf = r => ({id: r.id, kind: r.kind, source: r.source, target: r.target, ...JSON.parse(r.properties)});

/** @param {import('./store.mjs').GraphStore} store */
export function createAdapter(store) {
  const all = (sql, ...args) => store.prepare(sql).all(...args);

  // The nodes of `ids` that exist, and all their ancestors, by id.
  function withAncestors(ids) {
    return new Map(all(SQL.ancestors, JSON.stringify(ids)).map(r => [r.id, nodeOf(r)]));
  }
  const listOf = (map, ids) => sortedIds(ids).filter(id => map.has(id)).map(id => map.get(id));

  function adjacency(d) {
    const ids = sortedIds(d.ids ?? []);
    const json = JSON.stringify(ids);
    const edges = all(SQL.edges, json, json).map(edgeOf);
    const counts = Object.fromEntries(ids.map(id => [id, {out: 0, in: 0}]));
    for (const r of all(SQL.outCounts, json)) counts[r.id].out = r.n;
    for (const r of all(SQL.inCounts, json)) counts[r.id].in = r.n;
    const ends = new Set(ids);
    for (const e of edges) { ends.add(e.source); if (e.target !== null) ends.add(e.target); }
    const found = new Set(all(SQL.nodes, JSON.stringify([...ends])).map(r => r.id));
    const wanted = new Set([...ends].filter(id => found.has(id)));
    // Always 'both': a block certifies the complete adjacency of an id; the traversal's direction filter is the engine's, never the store's.
    const block = {on: 'adjacency', ids, direction: 'both', complete: true};
    let children = null;
    if (d.children === true) {
      children = Object.fromEntries(ids.filter(id => found.has(id)).map(id => [id, []]));
      for (const r of all(SQL.children, json)) { children[r.parent].push(r.id); wanted.add(r.id); }
    }
    const nodes = withAncestors([...wanted]);
    block.missing = sortedIds([...ends].filter(id => !found.has(id)));
    block.nodes = listOf(nodes, nodes.keys());
    block.edges = edges;
    block.counts = counts;
    if (children) {
      block.childCounts = Object.fromEntries(Object.entries(children).map(([id, list]) => [id, list.length]));
      block.children = children;
    }
    return block;
  }

  function kinds(d) {
    const kindList = sortedIds(d.kinds ?? []);
    const limit = d.limit === undefined || d.limit === null ? -1 : d.limit;
    if (limit !== -1 && !(Number.isInteger(limit) && limit > 0)) throw Error(`limit must be a positive integer, got ${JSON.stringify(d.limit)}`);
    const kindCounts = {};
    const byKind = {};
    const more = [];
    const listed = [];
    for (const kind of kindList) {
      kindCounts[kind] = store.prepare(SQL.kindCount).get(kind).n;
      const after = d.after?.[kind] ?? '';
      // One more than the limit says whether there is more to come. A cursor of '' is "from the start": no id sorts below it.
      const rows = all(SQL.kindPage, kind, after, limit < 0 ? -1 : limit + 1).map(r => r.id);
      if (limit >= 0 && rows.length > limit) { more.push(kind); rows.length = limit; }
      byKind[kind] = rows;
      listed.push(...rows);
    }
    const nodes = withAncestors(listed);
    const block = {on: 'kind', kinds: kindList, complete: true, nodes: listOf(nodes, nodes.keys()), kindCounts, byKind};
    if (more.length) block.more = more;
    return block;
  }

  return {
    /**
     * The blocks for a list of demands (`demand.blocks` of the engine's answer). `revision` is the store revision the host
     * expects (the one of the session it serves): when the store has moved, nothing is answered and the host says so to the
     * engine, which refuses blocks of another revision itself.
     */
    answer(demands, {revision} = {}) {
      let began = false;
      try {
        store.db.exec('BEGIN');
        began = true;
        const current = store.revision();
        if (revision !== undefined && revision !== current) return {ok: false, error: 'stale', storeRevision: current};
        const blocks = demands.map(d => {
          if (d.on === 'adjacency') return adjacency(d);
          if (d.on === 'kind') return kinds(d);
          throw Error(`unknown demand ${JSON.stringify(d.on)}`);
        });
        for (const block of blocks) block.revision = current;
        return {ok: true, revision: current, blocks};
      } catch (error) {
        return {ok: false, error: `adapter: ${error.message}`};
      } finally {
        if (began) store.db.exec('COMMIT');
      }
    },
  };
}
