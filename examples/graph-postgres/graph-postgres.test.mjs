// The flow on a real database: runs only when ARQLET_PG_URL is set (otherwise skipped, so CI needs no server).
//   docker compose -f examples/graph-postgres/docker-compose.yml up -d
//   ARQLET_PG_URL=postgres://arqlet:arqlet@127.0.0.1:55432/arqlet node --test examples/graph-postgres/graph-postgres.test.mjs
// ARQLET_PG_URL=pglite: runs it on PostgreSQL in WASM, in memory, without a server (needs `npm install` in this folder).
// Needs @arqlet/node (a native build: `node packages/node/build.mjs --profile fast --features query`) or the query WASM engine.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {connect} from './db.mjs';
import {flow} from './flow.mjs';
import {openEngine} from './run.mjs';

const url = process.env.ARQLET_PG_URL;
const engine = url ? await openEngine().catch(() => null) : null;

test('database tables to session: queries, traversal, diff, parallel reads, cancel, lens', {skip: !url ? 'ARQLET_PG_URL is not set' : !engine ? 'no engine' : false, timeout: 300_000}, async () => {
  const db = await connect(url);
  try {
    const {steps} = await flow({db, run: engine, modules: Number(process.env.ARQLET_PG_MODULES ?? 2000)});
    const by = what => steps.find(s => s.what === what);
    assert.equal(by('first use').how, 'load');
    assert.equal(by('import with layout defer').pending, true);
    assert.equal(by('import with layout defer').detailsPending, true);
    // Property-index queries: the answers equal SQL's, and the column is loaded once.
    assert.equal(by('equality on n.tier').same, true);
    assert.equal(by('equality on n.tier').columnReads, 1);
    assert.equal(by('range on n.loc').same, true);
    assert.equal(by('ORDER BY loc DESC LIMIT 5').same, true);
    assert.equal(by('same key again').columnReadsAdded, 0);
    // Traversal against the recursive CTE.
    assert.equal(by('traversal vs recursive CTE').ok, true);
    assert.equal(by('traversal vs recursive CTE').same, true);
    assert.equal(by('traversal over budget (answer)').ok, true);
    assert.equal(by('traversal over budget (answer)').subset, true);
    assert.equal(by('neighbourhood').same, true);
    assert.equal(by('details (properties by demand)').same, true);
    assert.equal(by('find by key').same, true);
    // Revisions.
    assert.equal(by('revision without change').how, 'unchanged');
    assert.equal(by('revision without change').structureReads, 2, 'no structure read for a revision whose key is unchanged');
    assert.equal(by('revision with change (diff)').how, 'diff');
    assert.equal(by('revision with change (diff)').same, true);
    assert.equal(by('revision with change (diff)').newNodeFound, true);
    assert.equal(by('diff by revisionKey').keyHeld, true);
    assert.equal(by('diff by revisionKey').byKeyOk, true);
    assert.equal(by('diff by revisionKey').unknownRefused, true);
    // Reads in parallel and cancel.
    assert.equal(by('parallel reads').ok, true);
    assert.equal(by('parallel reads').same, true);
    assert.equal(by('cancel by AbortSignal').beforeSend, true);
    assert.equal(by('cancel by AbortSignal').midFlight || by('cancel by AbortSignal').midFlightOk, true);
    // Lens.
    const lens = by('lens switch with focus');
    assert.deepEqual([lens.importsOk, lens.testsOk, lens.focusOk, lens.focused, lens.shown], [true, true, true, true, true]);
    assert.equal(lens.importsRoutes > lens.testsRoutes, true);
    assert.equal(by('stats').failures, 0);
  } finally {
    await db.close();
  }
});
