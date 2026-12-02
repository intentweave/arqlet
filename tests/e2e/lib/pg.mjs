// The independent reference: PostgreSQL in WASM (PGlite), in memory, with the tables and the writer of examples/graph-postgres
// (#378). The reference answers are plain SQL over rows the harness wrote itself, never anything the engine produced.
import {PGlite} from '@electric-sql/pglite';
import {createSchema} from '../../../examples/graph-postgres/db.mjs';
import {load, publish} from '../../../examples/graph-postgres/generate.mjs';
import {reachable} from '../../../examples/graph-postgres/source.mjs';

export {load, publish, reachable};

export async function connectPg() {
  const pg = new PGlite();
  const run = (target, text, params) => target.query(text, params).then(r => r.rows);
  const db = {
    kind: 'pglite',
    query: (text, params = []) => run(pg, text, params),
    tx: fn => pg.transaction(t => fn({query: (text, params = []) => run(t, text, params)})),
    close: () => pg.close(),
  };
  await createSchema(db);
  return db;
}
