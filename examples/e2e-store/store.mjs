// The store of the harness: entities and relationships in SQLite (`node:sqlite`, in memory or a file), with the indexes that
// answer the engine's block demands, and a revision that counts every write. Provisional, an example and not a product.
//
// Ids sort by their UTF-8 bytes (SQLite's BINARY collation), which is the order the engine's cursors use.
import {DatabaseSync} from 'node:sqlite';

const SCHEMA = `
CREATE TABLE entities (
  id         TEXT PRIMARY KEY,
  kind       TEXT NOT NULL,
  label      TEXT NOT NULL,
  parent     TEXT,
  properties TEXT NOT NULL DEFAULT '{}'
) WITHOUT ROWID;
CREATE TABLE relationships (
  id         TEXT PRIMARY KEY,
  source     TEXT NOT NULL,
  target     TEXT,
  kind       TEXT NOT NULL,
  properties TEXT NOT NULL DEFAULT '{}'
) WITHOUT ROWID;
CREATE TABLE meta (key TEXT PRIMARY KEY, value INTEGER NOT NULL) WITHOUT ROWID;
INSERT INTO meta VALUES ('revision', 1);

-- The indexes the block demands read: the children of a node (by parent, in id order), a kind's nodes in id order (kind
-- lists and their cursor), and the adjacency of a node (an edge by its source, by its target, in id order).
CREATE INDEX entities_by_parent ON entities (parent, id);
CREATE INDEX entities_by_kind ON entities (kind, id);
CREATE INDEX relationships_by_source ON relationships (source, id);
CREATE INDEX relationships_by_target ON relationships (target, id);
-- The edges of a kind: the columns of the payload demand (a key of the edges of some kinds).
CREATE INDEX relationships_by_kind ON relationships (kind, id);

-- Every write to either table moves the revision by one: a cursor or a block of an older revision can be told from a current one.
CREATE TRIGGER entities_insert AFTER INSERT ON entities BEGIN UPDATE meta SET value = value + 1 WHERE key = 'revision'; END;
CREATE TRIGGER entities_update AFTER UPDATE ON entities BEGIN UPDATE meta SET value = value + 1 WHERE key = 'revision'; END;
CREATE TRIGGER entities_delete AFTER DELETE ON entities BEGIN UPDATE meta SET value = value + 1 WHERE key = 'revision'; END;
CREATE TRIGGER relationships_insert AFTER INSERT ON relationships BEGIN UPDATE meta SET value = value + 1 WHERE key = 'revision'; END;
CREATE TRIGGER relationships_update AFTER UPDATE ON relationships BEGIN UPDATE meta SET value = value + 1 WHERE key = 'revision'; END;
CREATE TRIGGER relationships_delete AFTER DELETE ON relationships BEGIN UPDATE meta SET value = value + 1 WHERE key = 'revision'; END;
`;

export class GraphStore {
  /**
   * @param {string} [path] a file, or `:memory:` (default).
   * @param {{timeout?: number}} [options] `timeout`: milliseconds a statement waits for another process's lock (SQLite's busy timeout). With the default 0 a
   * statement that meets a lock throws SQLITE_BUSY at once, so give a timeout when several processes open or write one file.
   * An existing file keeps its tables: the schema is made only when the file has none, under the write lock.
   */
  constructor(path = ':memory:', {timeout = 0} = {}) {
    this.db = new DatabaseSync(path, {timeout});
    if (path !== ':memory:') {
      // Switching to WAL needs a lock the busy timeout does not always wait for (another process opening the file first): retry until the timeout ends.
      const deadline = Date.now() + timeout;
      for (;;) {
        try { this.db.exec('PRAGMA journal_mode = WAL'); break; } catch (error) {
          if (!/locked|busy/i.test(String(error.message)) || Date.now() >= deadline) throw error;
          Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 5);
        }
      }
    }
    this.db.exec('BEGIN IMMEDIATE');
    try {
      if (!this.db.prepare("SELECT 1 FROM sqlite_master WHERE name = 'meta'").get()) this.db.exec(SCHEMA);
      this.db.exec('COMMIT');
    } catch (error) { this.db.exec('ROLLBACK'); throw error; }
    this.statements = new Map();
  }

  /** A prepared statement, kept by its text. */
  prepare(sql) {
    let statement = this.statements.get(sql);
    if (!statement) { statement = this.db.prepare(sql); this.statements.set(sql, statement); }
    return statement;
  }

  /** The revision of the store: it changes with every insert, update and delete of either table. */
  revision() {
    return this.prepare("SELECT value FROM meta WHERE key = 'revision'").get().value;
  }

  /** Loads a graph (`{nodes, edges}`) in one transaction. A property that the engine's node or edge has beside the columns (`weight`) goes into `properties`. */
  load({nodes, edges}) {
    this.db.exec('BEGIN');
    try {
      for (const n of nodes) this.insertNode(n);
      for (const e of edges) this.insertEdge(e);
      this.db.exec('COMMIT');
    } catch (error) {
      this.db.exec('ROLLBACK');
      throw error;
    }
    return this;
  }

  insertNode({id, kind, label, parentId = null, ...properties}) {
    this.prepare('INSERT INTO entities (id, kind, label, parent, properties) VALUES (?, ?, ?, ?, ?)')
      .run(id, kind, label, parentId, JSON.stringify(properties));
  }

  insertEdge({id, kind, source, target = null, ...properties}) {
    this.prepare('INSERT INTO relationships (id, source, target, kind, properties) VALUES (?, ?, ?, ?, ?)')
      .run(id, source, target, kind, JSON.stringify(properties));
  }

  removeEdge(id) {
    this.prepare('DELETE FROM relationships WHERE id = ?').run(id);
  }

  removeNode(id) {
    this.prepare('DELETE FROM entities WHERE id = ?').run(id);
  }

  setLabel(id, label) {
    this.prepare('UPDATE entities SET label = ? WHERE id = ?').run(label, id);
  }

  /** Moves the target end of a relationship (an unresolved or target-less one is `target` set or `null`). */
  setTarget(id, target) {
    this.prepare('UPDATE relationships SET target = ? WHERE id = ?').run(target, id);
  }

  setParent(id, parent) {
    this.prepare('UPDATE entities SET parent = ? WHERE id = ?').run(parent, id);
  }

  close() {
    this.db.close();
  }
}
