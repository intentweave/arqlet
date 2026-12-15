// The ingest and delta side of the reference adapter (#607, ADR 0045; provisional): what a host does around a session to move rows
// between SQLite and the engine, with the engine's own row operations and nothing else.
//  - `batchesOfStore` and `buildFromStore`: a revision from a store's rows through the build buffer (`build.begin/append/seal`);
//  - `readRows`: all pages of `exportRows` or `diffRows` (a refusal comes back as it is; the host decides, e.g. restarts on a stale cursor);
//  - `RowStore`: a store whose rows are kept with their content hashes (`row_hashes`), written only as a delta (`writeDelta`), in ONE transaction.
// The hashes are the engine's (`hashVersion` 1); the host never computes one, it keeps what `exportRows` gave.

const tableOf = {node: 'entities', edge: 'relationships'};

/**
 * The rows of `store` as build batches of at most `batchSize` entities: nodes then edges in id order, properties in `payload`.
 * Only resolved edges: unlike `import`, the seal refuses an edge with a missing end (`Missing target`), so the host leaves them out, as the engine's source graph does. */
export function* batchesOfStore(store, batchSize = 200) {
  const fresh = seq => ({seq, nodes: [], edges: [], payload: {nodes: {}, edges: {}}});
  let batch = fresh(0);
  const size = () => batch.nodes.length + batch.edges.length;
  const rows = [
    ...store.db.prepare('SELECT id, kind, label, parent, properties FROM entities ORDER BY id').all().map(r => ['nodes', r]),
    ...store.db.prepare('SELECT id, kind, source, target, properties FROM relationships WHERE target IN (SELECT id FROM entities) AND source IN (SELECT id FROM entities) ORDER BY id').all().map(r => ['edges', r]),
  ];
  for (const [side, r] of rows) {
    const {weight, ...properties} = JSON.parse(r.properties);
    if (side === 'nodes') batch.nodes.push({id: r.id, kind: r.kind, label: r.label, parentId: r.parent});
    else batch.edges.push({id: r.id, kind: r.kind, source: r.source, target: r.target, ...(weight ? {weight} : {})});
    if (Object.keys(properties).length) batch.payload[side][r.id] = properties;
    if (size() >= batchSize) { const done = batch; batch = fresh(done.seq + 1); yield done; }
  }
  if (size()) yield batch;
}

/**
 * Builds the session's first revision from the rows of `store`. Returns the seal's answer, or the first refusal: then the buffer is
 * aborted and the session is usable again (the host retries with a larger `budget`).
 */
export async function buildFromStore(session, store, {batchSize = 200, budget, limit = 1000} = {}) {
  const begun = await session.build.begin(budget ? {budget: {bytes: budget}} : {});
  if (!begun.ok) return begun;
  for (const batch of batchesOfStore(store, batchSize)) {
    const answer = await session.build.append(batch);
    if (!answer.ok) { await session.build.abort(); return answer; }
  }
  return session.build.seal({limit, layout: 'defer'});
}

/** Every page of `exportRows` or `diffRows` (`init` carries `base` for a diff). The first refusal is returned as it is. */
export async function readRows(session, method, init = {}, limit = 1000) {
  const rows = [];
  let cursor = null;
  do {
    const page = await session[method]({...init, limit, cursor});
    if (!page.ok) return page;
    rows.push(...page.rows);
    cursor = page.next;
    init = {...init, expectedRevision: page.revision, expectedContentRevision: page.contentRevision};
  } while (cursor);
  return {ok: true, rows};
}

/** A store with the hash of every row it holds: the host's side of `diffRows`' `base`. `written` counts the rows written so far. */
export class RowStore {
  constructor(store) {
    this.store = store;
    store.db.exec('CREATE TABLE IF NOT EXISTS row_hashes (kind TEXT NOT NULL, id TEXT NOT NULL, hash TEXT NOT NULL, PRIMARY KEY (kind, id)) WITHOUT ROWID');
    this.written = 0;
  }

  /** The `base` of `diffRows`: what the store holds, `null` when it holds nothing. */
  base() {
    const rows = this.store.db.prepare('SELECT kind, id, hash FROM row_hashes').all();
    return rows.length ? {rows, hashVersion: 1} : null;
  }

  /** Writes the rows of an export (each an add) or of a diff (add, change, remove): these rows and no others, all or nothing. */
  writeDelta(rows) {
    const {db} = this.store;
    db.exec('BEGIN');
    try {
      for (const r of rows) {
        this.store.prepare(`DELETE FROM ${tableOf[r.kind]} WHERE id = ?`).run(r.id);
        this.store.prepare('DELETE FROM row_hashes WHERE kind = ? AND id = ?').run(r.kind, r.id);
        if (r.op === 'remove') continue;
        const {properties = {}, id, kind, label, parentId, source, target, ...rest} = r.row;
        // A field that is no column of the store (an edge's `weight`) goes with the properties, as `load` does.
        const extra = {...rest, ...properties};
        if (r.kind === 'node') this.store.insertNode({id, kind, label, parentId: parentId ?? null, ...extra});
        else this.store.insertEdge({id, kind, source, target: target ?? null, ...extra});
        this.store.prepare('INSERT INTO row_hashes VALUES (?, ?, ?)').run(r.kind, r.id, r.hash);
      }
      db.exec('COMMIT');
    } catch (error) { db.exec('ROLLBACK'); throw error; }
    this.written += rows.length;
    return rows.length;
  }
}
