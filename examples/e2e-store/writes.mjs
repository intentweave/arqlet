// The commit side of the reference adapter (#607, ADR 0042 sections 3 and 5, ADR 0039; provisional): `createWriter(store).commit(change, ...)`
// applies one change (a `GraphPatch` and an optional property `payload`, the parts `change` and `queryWrite` with `apply: false` give) to
// the store in ONE transaction, and moves the store's revision by exactly one. The rules, from ADR 0042:
//  - `expectedRevision` is not the store's: `{ok: false, reason: 'conflict', current}`, nothing written (the writer reads again and
//    describes the change again; the store never merges);
//  - a store constraint fails (a duplicate id, an unknown id, a parent that is no node, a parent cycle): `{ok: false, reason: 'rejected',
//    violations}`, nothing written;
//  - every commit has a `requestId`; the store keeps `requestId -> revision` in the same transaction as the rows, so a retry of a commit whose
//    answer was lost is answered `{ok: true, replayed: true}` without writing again, and `commitStatus(requestId)` tells a host that
//    timed out whether its commit happened (a timeout is `unknownOutcome` for the host, never `refused`);
//  - a change with no net effect writes nothing and moves no revision;
//  - `within` (ADR 0043, "writes through a partial session"): a change whose every touched element is not a member or a stub of the
//    part is refused BEFORE it is applied: `{ok: false, reason: 'outsideScope', outside}`, nothing written;
//  - the store keeps the change of every commit by revision (`changes`), which is the feed of ADR 0042 section 5 (`changesSince`):
//    the entries after a revision, in order, each with the `requestId` that wrote it (the host skips its own); `resync: true` when the
//    log does not hold the history from that revision (a write that did not go through `commit`, or a revision of the future).
// The patch is applied in the engine's order (changes, removals, additions); removing a node removes its subtree and every edge that
// names a removed node. It is the same change that `patch` gives a full session, which is how the scenarios check it.
import {RESERVED} from './adapter.mjs';

const own = Object.hasOwn;

export function createWriter(store) {
  const {db} = store;
  // The tables are made under the write lock, so that several processes opening one file cannot race on them.
  db.exec('BEGIN IMMEDIATE');
  try {
    db.exec('CREATE TABLE IF NOT EXISTS commits (request_id TEXT PRIMARY KEY, revision INTEGER NOT NULL) WITHOUT ROWID');
    db.exec('CREATE TABLE IF NOT EXISTS changes (revision INTEGER PRIMARY KEY, request_id TEXT NOT NULL, change TEXT NOT NULL)');
    db.exec('COMMIT');
  } catch (error) { db.exec('ROLLBACK'); throw error; }
  const q = sql => store.prepare(sql);

  const node = id => q('SELECT id, kind, label, parent, properties FROM entities WHERE id = ?').get(id);
  const edge = id => q('SELECT id, source, target, kind, properties FROM relationships WHERE id = ?').get(id);

  // The ids of a node and all its descendants (a recursive query, by the (parent, id) index).
  const subtree = id => q(`WITH RECURSIVE t(id) AS (SELECT ? UNION SELECT e.id FROM entities e JOIN t ON e.parent = t.id) SELECT id FROM t`).all(id).map(r => r.id);

  // The ids of every element a change touches (ADR 0043): the nodes it adds, changes, removes with their subtrees and sets properties of, and the
  // ends of every edge it adds, changes (before and after), removes, or that goes with a removed node. Read before the change is applied.
  function touched({patch = {}, payload = {}}) {
    const ids = new Set();
    const add = (...list) => { for (const id of list) if (id !== undefined && id !== null) ids.add(id); };
    const ends = id => { const row = edge(id); if (row) add(row.source, row.target); };
    for (const n of patch.nodes ?? []) add(n.id, n.parentId);
    for (const e of patch.edges ?? []) add(e.source, e.target);
    for (const c of patch.changeNodes ?? []) {
      add(c.id, c.parentId);
      // A move touches the node's current parent as well as the new one, and every node of the moved subtree.
      if (c.parentId !== undefined && node(c.id)) { add(node(c.id).parent); for (const inside of subtree(c.id)) add(inside); }
    }
    for (const c of patch.changeEdges ?? []) { ends(c.id); add(c.source, c.target); }
    for (const id of patch.removeEdges ?? []) ends(id);
    for (const id of patch.removeNodes ?? []) {
      add(node(id)?.parent);
      for (const gone of subtree(id)) {
        add(gone);
        for (const r of q('SELECT source, target FROM relationships WHERE source = ? OR target = ?').all(gone, gone)) add(r.source, r.target);
      }
    }
    for (const side of ['nodes', 'edges']) {
      const keys = [...Object.keys(payload.set?.[side] ?? {}), ...Object.keys(payload.unset?.[side] ?? {})];
      for (const id of keys) { if (side === 'nodes') add(id); else ends(id); }
    }
    // A node the change creates is not an element of the part yet: only what it joins to is touched.
    // (Only an id that is no node now: a node removed and added again under its id is removed, and stays touched.)
    for (const n of patch.nodes ?? []) if (!node(n.id)) ids.delete(n.id);
    return ids;
  }

  function apply({patch = {}, payload = {}}, violations) {
    const bad = (id, message) => violations.push({id, message});
    for (const c of patch.changeNodes ?? []) {
      const row = node(c.id);
      if (!row) { bad(c.id, 'changeNodes: no such node'); continue; }
      if (c.parentId !== undefined && c.parentId !== null && (!node(c.parentId) || subtree(c.id).includes(c.parentId))) { bad(c.id, `changeNodes: parent ${c.parentId} is no node, or inside the subtree`); continue; }
      if (c.kind !== undefined) q('UPDATE entities SET kind = ? WHERE id = ?').run(c.kind, c.id);
      if (c.label !== undefined) q('UPDATE entities SET label = ? WHERE id = ?').run(c.label, c.id);
      if (c.parentId !== undefined) q('UPDATE entities SET parent = ? WHERE id = ?').run(c.parentId, c.id);
    }
    for (const c of patch.changeEdges ?? []) {
      const row = edge(c.id);
      if (!row) { bad(c.id, 'changeEdges: no such edge'); continue; }
      if (c.kind !== undefined) q('UPDATE relationships SET kind = ? WHERE id = ?').run(c.kind, c.id);
      if (c.source !== undefined) q('UPDATE relationships SET source = ? WHERE id = ?').run(c.source, c.id);
      if (c.target !== undefined) q('UPDATE relationships SET target = ? WHERE id = ?').run(c.target, c.id);
      if (c.weight !== undefined) {
        const properties = JSON.parse(row.properties);
        if (c.weight === null) delete properties.weight; else properties.weight = c.weight;
        q('UPDATE relationships SET properties = ? WHERE id = ?').run(JSON.stringify(properties), c.id);
      }
    }
    for (const id of patch.removeEdges ?? []) {
      if (!edge(id)) bad(id, 'removeEdges: no such edge'); else q('DELETE FROM relationships WHERE id = ?').run(id);
    }
    for (const id of patch.removeNodes ?? []) {
      if (!node(id)) { bad(id, 'removeNodes: no such node'); continue; }
      for (const gone of subtree(id)) {
        q('DELETE FROM relationships WHERE source = ? OR target = ?').run(gone, gone);
        q('DELETE FROM entities WHERE id = ?').run(gone);
      }
    }
    for (const n of patch.nodes ?? []) {
      if (node(n.id)) { bad(n.id, 'nodes: the id exists'); continue; }
      if (n.parentId && !node(n.parentId)) { bad(n.id, `nodes: parent ${n.parentId} is no node`); continue; }
      store.insertNode(n);
    }
    for (const e of patch.edges ?? []) {
      if (edge(e.id)) { bad(e.id, 'edges: the id exists'); continue; }
      store.insertEdge(e);
    }
    // Properties: a key set is a JSON value; `unset` removes keys; the keys the payload reserves are refused.
    for (const [table, side, find] of [['entities', 'nodes', node], ['relationships', 'edges', edge]]) {
      const ids = new Set([...Object.keys(payload.set?.[side] ?? {}), ...Object.keys(payload.unset?.[side] ?? {})]);
      for (const id of ids) {
        const row = find(id);
        if (!row) { bad(id, `payload ${side}: no such element`); continue; }
        const set = payload.set?.[side]?.[id] ?? {};
        const reserved = Object.keys(set).filter(k => RESERVED.includes(k) || (side === 'edges' && k === 'weight'));
        if (reserved.length) { bad(id, `payload ${side}: reserved key ${reserved.join(', ')}`); continue; }
        const properties = {...JSON.parse(row.properties), ...set};
        for (const key of payload.unset?.[side]?.[id] ?? []) delete properties[key];
        q(`UPDATE ${table} SET properties = ? WHERE id = ?`).run(JSON.stringify(properties), id);
      }
    }
  }

  return {
    /** @returns {{ok: true, revision: number, replayed?: true, unchanged?: true} | {ok: false, reason: 'conflict', current: number} | {ok: false, reason: 'rejected', violations: object[]}} */
    commit(change, {expectedRevision, requestId, within}) {
      if (typeof requestId !== 'string' || !requestId) throw new TypeError('commit: a requestId is required');
      db.exec('BEGIN IMMEDIATE');
      try {
        const done = q('SELECT revision FROM commits WHERE request_id = ?').get(requestId);
        if (done) { db.exec('ROLLBACK'); return {ok: true, revision: done.revision, replayed: true}; }
        const before = store.revision();
        if (expectedRevision !== before) { db.exec('ROLLBACK'); return {ok: false, reason: 'conflict', current: before}; }
        if (within) {
          const outside = [...touched(change)].filter(id => !within.has(id)).sort();
          if (outside.length) { db.exec('ROLLBACK'); return {ok: false, reason: 'outsideScope', outside}; }
        }
        const violations = [];
        apply(change, violations);
        if (violations.length) { db.exec('ROLLBACK'); return {ok: false, reason: 'rejected', violations}; }
        // The row triggers moved the revision once per row. A commit is one revision: set it back to `before + 1`, or leave it when no row changed.
        const written = store.revision() !== before;
        if (!written) { db.exec('ROLLBACK'); return {ok: true, revision: before, unchanged: true}; }
        db.exec(`UPDATE meta SET value = ${before + 1} WHERE key = 'revision'`);
        q('INSERT INTO commits (request_id, revision) VALUES (?, ?)').run(requestId, before + 1);
        q('INSERT INTO changes (revision, request_id, change) VALUES (?, ?, ?)').run(before + 1, requestId, JSON.stringify(change));
        db.exec('COMMIT');
        return {ok: true, revision: before + 1};
      } catch (error) {
        try { db.exec('ROLLBACK'); } catch { /* no transaction left */ }
        throw error;
      }
    },
    /**
     * The feed (ADR 0042 section 5, `storeChangesSince`): the commits after `revision`, in order, `{revision, origin, change}`, at most `limit`
     * (`more: true` when there are more); `revision` is the last entry's, or the given one when nothing is new. `resync: true` when the log does
     * not hold every revision from `revision + 1` to the store's (or `revision` is ahead of the store): the host reads its scope again.
     */
    changesSince(revision, {limit = 100} = {}) {
      if (!Number.isInteger(limit) || limit < 1) throw new RangeError('changesSince: limit is an integer of at least 1');
      // One read transaction (a snapshot in WAL mode): the head and the log are of the same revision, whatever other connections commit meanwhile.
      db.exec('BEGIN');
      let head, rows;
      try {
        head = store.revision();
        rows = revision > head ? [] : q('SELECT revision, request_id, change FROM changes WHERE revision > ? ORDER BY revision LIMIT ?').all(revision, limit + 1);
      } finally { db.exec('COMMIT'); }
      if (revision > head) return {revision: head, resync: true};
      // The page must be whole from `revision + 1` (a later hole is found by the page that reaches it).
      if (rows.length !== Math.min(limit + 1, head - revision) || rows.some((r, i) => r.revision !== revision + i + 1)) return {revision: head, resync: true};
      const page = rows.slice(0, limit);
      return {
        revision: page.length ? page[page.length - 1].revision : revision,
        changes: page.map(r => ({revision: r.revision, origin: r.request_id, change: JSON.parse(r.change)})),
        ...(rows.length > limit ? {more: true} : {}),
      };
    },
    /** The ids a change touches, as `within` judges them (a read; nothing is written). */
    touched(change) { return touched(change); },
    /** Whether a commit with this request id happened, and at which revision: the answer to a host that timed out. */
    commitStatus(requestId) {
      const row = q('SELECT revision FROM commits WHERE request_id = ?').get(requestId);
      return row ? {known: true, revision: row.revision} : {known: false};
    },
  };
}
