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
//  - a change with no net effect writes nothing and moves no revision.
// The patch is applied in the engine's order (changes, removals, additions); removing a node removes its subtree and every edge that
// names a removed node. It is the same change that `patch` gives a full session, which is how the scenarios check it.
import {RESERVED} from './adapter.mjs';

const own = Object.hasOwn;

export function createWriter(store) {
  const {db} = store;
  db.exec('CREATE TABLE IF NOT EXISTS commits (request_id TEXT PRIMARY KEY, revision INTEGER NOT NULL) WITHOUT ROWID');
  const q = sql => store.prepare(sql);

  const node = id => q('SELECT id, kind, label, parent, properties FROM entities WHERE id = ?').get(id);
  const edge = id => q('SELECT id, source, target, kind, properties FROM relationships WHERE id = ?').get(id);

  // The ids of a node and all its descendants (a recursive query, by the (parent, id) index).
  const subtree = id => q(`WITH RECURSIVE t(id) AS (SELECT ? UNION SELECT e.id FROM entities e JOIN t ON e.parent = t.id) SELECT id FROM t`).all(id).map(r => r.id);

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
    commit(change, {expectedRevision, requestId}) {
      if (typeof requestId !== 'string' || !requestId) throw new TypeError('commit: a requestId is required');
      db.exec('BEGIN IMMEDIATE');
      try {
        const done = q('SELECT revision FROM commits WHERE request_id = ?').get(requestId);
        if (done) { db.exec('ROLLBACK'); return {ok: true, revision: done.revision, replayed: true}; }
        const before = store.revision();
        if (expectedRevision !== before) { db.exec('ROLLBACK'); return {ok: false, reason: 'conflict', current: before}; }
        const violations = [];
        apply(change, violations);
        if (violations.length) { db.exec('ROLLBACK'); return {ok: false, reason: 'rejected', violations}; }
        // The row triggers moved the revision once per row. A commit is one revision: set it back to `before + 1`, or leave it when no row changed.
        const written = store.revision() !== before;
        if (!written) { db.exec('ROLLBACK'); return {ok: true, revision: before, unchanged: true}; }
        db.exec(`UPDATE meta SET value = ${before + 1} WHERE key = 'revision'`);
        q('INSERT INTO commits (request_id, revision) VALUES (?, ?)').run(requestId, before + 1);
        db.exec('COMMIT');
        return {ok: true, revision: before + 1};
      } catch (error) {
        try { db.exec('ROLLBACK'); } catch { /* no transaction left */ }
        throw error;
      }
    },
    /** Whether a commit with this request id happened, and at which revision: the answer to a host that timed out. */
    commitStatus(requestId) {
      const row = q('SELECT revision FROM commits WHERE request_id = ?').get(requestId);
      return row ? {known: true, revision: row.revision} : {known: false};
    },
  };
}
