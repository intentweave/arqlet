// The reference storage adapter (provisional, ADR 0042 and ADR 0043): answers the engine's block demands from SQL, the way
// `referenceBlocks` answers them from a whole graph. It certifies each block (every id and far end is in `nodes` or `missing`,
// counts for every id, children and kind lists with their counts), because the engine checks that and refuses what it cannot.
//
//   const adapter = createAdapter(store);
//   adapter.answer(demand.blocks, {revision})   // -> {ok: true, revision, blocks} or {ok: false, error: 'stale', storeRevision}
//   adapter.answerPayload(demand, {revision})   // -> {ok: true, revision, set, loaded}: what `session.payload({set, loaded})` takes
//
// `answerPayload` serves the payload demand of the engine (ADR 0049 section 3: display fields of a lens, a query on a session with
// `payloadBudget`): the columns (a key of the elements of some kinds or ids) and the rows (every property of some elements), from the
// JSON `properties` of `entities` and `relationships`. A key with no value is left out of `set` and marked loaded: the engine reads it
// as null. Properties the engine's model owns (`id`, `kind`, `label`, `parentId`, `weight`) are not payload: the payload refuses them.
//
// Not here: refresh by diff (#585), writes through the engine, ingest. Sessions of the engine hold
// no connection to this store; every call reads under one transaction, so the blocks of a call are of one revision.

import {createContinuation} from './continuation.mjs';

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
  // The ids of a subtree (#765): the root and all its descendants, or the ones down to a level: one recursive query.
  subtree: `WITH RECURSIVE down(id) AS (
      SELECT ?
      UNION
      SELECT e.id FROM entities e JOIN down ON e.parent = down.id)
    SELECT id FROM down`,
  subtreeTo: `WITH RECURSIVE down(id, level) AS (
      SELECT ?, 0
      UNION
      SELECT e.id, down.level + 1 FROM entities e JOIN down ON e.parent = down.id WHERE down.level < ?)
    SELECT DISTINCT id FROM down`,
  kindCount: 'SELECT COUNT(*) AS n FROM entities WHERE kind = ?',
  kindPage: 'SELECT id FROM entities WHERE kind = ? AND id > ? ORDER BY id LIMIT ?',
  // The payload demand: one key (a JSON path) of the nodes (edges) of some kinds or ids, and every property of some ids.
  payloadNodesByKind: 'SELECT id, json_type(properties, ?) AS t, json_extract(properties, ?) AS v FROM entities WHERE kind IN (SELECT value FROM json_each(?))',
  payloadNodesById: 'SELECT id, json_type(properties, ?) AS t, json_extract(properties, ?) AS v FROM entities WHERE id IN (SELECT value FROM json_each(?))',
  payloadEdgesByKind: 'SELECT id, json_type(properties, ?) AS t, json_extract(properties, ?) AS v FROM relationships WHERE kind IN (SELECT value FROM json_each(?))',
  payloadEdgesById: 'SELECT id, json_type(properties, ?) AS t, json_extract(properties, ?) AS v FROM relationships WHERE id IN (SELECT value FROM json_each(?))',
  payloadNodeRows: 'SELECT id, properties FROM entities WHERE id IN (SELECT value FROM json_each(?))',
  payloadEdgeRows: 'SELECT id, properties FROM relationships WHERE id IN (SELECT value FROM json_each(?))',
};

/** The keys the engine's model owns: a payload may not carry them (the engine refuses the key), so the adapter never serves them. */
export const RESERVED = ['id', 'kind', 'label', 'parentId', 'weight'];

// The value of a JSON path from `json_type` and `json_extract`: absent and null are no value; objects and arrays come back as text.
function valueOf({t, v}) {
  if (t === null || t === 'null') return undefined;
  if (t === 'true' || t === 'false') return t === 'true';
  if (t === 'object' || t === 'array') return JSON.parse(v);
  return v;
}

/** The order of ids the engine's cursors use: UTF-8 bytes (a JavaScript string compare orders by UTF-16 code units). */
export const byteOrder = (a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b));
const sortedIds = list => [...new Set(list)].sort(byteOrder);

const nodeOf = r => ({id: r.id, kind: r.kind, label: r.label, parentId: r.parent, ...JSON.parse(r.properties)});
const edgeOf = r => ({id: r.id, kind: r.kind, source: r.source, target: r.target, ...JSON.parse(r.properties)});

/** A subtree over the demand's `limit` (#765): the call answers `{ok: false, error: 'tooLarge'}`. */
class TooLarge extends Error {}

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

  // A block `on: 'subtree'` (#765): the adjacency block with children of the root and its descendants, the ids from one recursive query.
  function subtree(d) {
    if (typeof d.root !== 'string') throw Error('a subtree demand names its root');
    if (d.depth !== undefined && !(Number.isInteger(d.depth) && d.depth >= 0)) throw Error(`depth must be a whole number, got ${JSON.stringify(d.depth)}`);
    const rows = d.depth === undefined ? all(SQL.subtree, d.root) : all(SQL.subtreeTo, d.root, d.depth);
    // The demand's `limit` binds the host: a subtree over it is not answered (the engine would refuse the block, after it was loaded).
    if (d.limit !== undefined && rows.length > d.limit) throw new TooLarge(`the subtree of ${d.root} has ${rows.length} nodes, over the limit of ${d.limit}`);
    const block = adjacency({ids: rows.map(r => r.id), children: true});
    return {...block, on: 'subtree', root: d.root, ...(d.depth === undefined ? {} : {depth: d.depth})};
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

  // `set` and `loaded` for one payload demand, from the rows the statements above give.
  function payload(demand) {
    const set = {nodes: {}, edges: {}};
    const put = (on, id, key, value) => { (set[on][id] ??= {})[key] = value; };
    for (const column of demand.columns ?? []) {
      const {on, key} = column;
      if (on !== 'nodes' && on !== 'edges') throw Error(`unknown column side ${JSON.stringify(on)}`);
      if (RESERVED.includes(key)) throw Error(`the key ${JSON.stringify(key)} is reserved by the payload`);
      const by = column.ids ? 'Id' : column.kinds ? 'Kind' : null;
      if (!by) throw Error('a column demand names ids or kinds');
      const sql = SQL[`payload${on === 'nodes' ? 'Nodes' : 'Edges'}By${by}`];
      const path = `$.${JSON.stringify(key)}`;
      for (const r of all(sql, path, path, JSON.stringify(column.ids ?? column.kinds))) {
        const value = valueOf(r);
        if (value !== undefined) put(on, r.id, key, value);
      }
    }
    for (const on of ['nodes', 'edges']) {
      const ids = demand.rows?.[on] ?? [];
      if (!ids.length) continue;
      for (const r of all(on === 'nodes' ? SQL.payloadNodeRows : SQL.payloadEdgeRows, JSON.stringify(ids))) {
        const properties = Object.fromEntries(Object.entries(JSON.parse(r.properties)).filter(([key]) => !RESERVED.includes(key)));
        if (Object.keys(properties).length) set[on][r.id] = properties;
      }
    }
    return {set, loaded: {columns: demand.columns ?? [], rows: {nodes: demand.rows?.nodes ?? [], edges: demand.rows?.edges ?? []}}};
  }

  // One transaction, so that what a call reads is of one revision; a host that expects another revision gets nothing.
  function inTransaction(revision, work) {
    let began = false;
    try {
      store.db.exec('BEGIN');
      began = true;
      const current = store.revision();
      if (revision !== undefined && revision !== current) return {ok: false, error: 'stale', storeRevision: current};
      return {ok: true, revision: current, ...work(current)};
    } catch (error) {
      if (error instanceof TooLarge) return {ok: false, error: 'tooLarge', message: error.message};
      return {ok: false, error: `adapter: ${error.message}`};
    } finally {
      if (began) store.db.exec('COMMIT');
    }
  }

  return {
    /**
     * The optional capability of ADR 0052 (proposed): runs a "reach" step plan in the store and answers its rows (`continuation.mjs`).
     * A host whose adapter lacks the method loads blocks instead.
     */
    continue: createContinuation(store),

    /**
     * The payload for a demand of the engine (`demand` of a scope or scene answer, `{columns, rows, round}`): `{ok, revision, set, loaded}`,
     * to be given to `session.payload`. A stale `revision` is refused as for blocks.
     */
    answerPayload(demand, {revision} = {}) {
      return inTransaction(revision, () => payload(demand));
    },

    /**
     * The blocks for a list of demands (`demand.blocks` of the engine's answer). `revision` is the store revision the host
     * expects (the one of the session it serves): when the store has moved, nothing is answered and the host says so to the
     * engine, which refuses blocks of another revision itself.
     */
    answer(demands, {revision} = {}) {
      return inTransaction(revision, current => {
        const blocks = demands.map(d => {
          if (d.on === 'adjacency') return adjacency(d);
          if (d.on === 'kind') return kinds(d);
          if (d.on === 'subtree') return subtree(d);
          throw Error(`unknown demand ${JSON.stringify(d.on)}`);
        });
        for (const block of blocks) block.revision = current;
        return {blocks};
      });
    },
  };
}
