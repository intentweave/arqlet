// A minimal SQL client over `pg` (a real server: `postgres://...`) or PGlite (PostgreSQL in WASM, in memory: `pglite:`),
// so the example runs and is tested without a server too. Both answer `query(text, params) -> rows` and `tx(fn)`.
// The adapter code (source.mjs) only uses this interface and plain SQL that both servers run.

export async function connect(url) {
  if (url.startsWith('pglite:')) {
    const {PGlite} = await import('@electric-sql/pglite');
    const db = new PGlite();
    const run = (target, text, params) => target.query(text, params).then(r => r.rows);
    return {
      kind: 'pglite',
      query: (text, params = []) => run(db, text, params),
      tx: fn => db.transaction(t => fn({query: (text, params = []) => run(t, text, params)})),
      close: () => db.close(),
    };
  }
  const {default: pg} = await import('pg');
  const pool = new pg.Pool({connectionString: url, max: 8});
  return {
    kind: 'pg',
    query: (text, params = []) => pool.query(text, params).then(r => r.rows),
    // One connection, a consistent snapshot: what a source revision is read in.
    async tx(fn, {isolation = 'REPEATABLE READ READ ONLY'} = {}) {
      const client = await pool.connect();
      try {
        await client.query(`BEGIN ISOLATION LEVEL ${isolation}`);
        const out = await fn({query: (text, params = []) => client.query(text, params).then(r => r.rows)});
        await client.query('COMMIT');
        return out;
      } catch (error) {
        await client.query('ROLLBACK').catch(() => {});
        throw error;
      } finally {
        client.release();
      }
    },
    close: () => pool.end(),
  };
}

export const schema = [
  `CREATE TABLE IF NOT EXISTS revisions (source text PRIMARY KEY, revision bigint NOT NULL, key text NOT NULL)`,
  `CREATE TABLE IF NOT EXISTS nodes (source text NOT NULL, id text NOT NULL, kind text NOT NULL, label text NOT NULL,
     parent_id text, props jsonb NOT NULL DEFAULT '{}', PRIMARY KEY (source, id))`,
  `CREATE TABLE IF NOT EXISTS edges (source text NOT NULL, id text NOT NULL, src text NOT NULL, dst text NOT NULL,
     kind text NOT NULL, props jsonb NOT NULL DEFAULT '{}', PRIMARY KEY (source, id))`,
  `CREATE INDEX IF NOT EXISTS edges_src ON edges (source, src)`,
];

export async function createSchema(db) {
  for (const statement of schema) await db.query(statement);
}

export async function dropSource(db, source) {
  for (const table of ['edges', 'nodes', 'revisions']) await db.query(`DELETE FROM ${table} WHERE source = $1`, [source]);
}
