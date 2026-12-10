#!/usr/bin/env node
// Diagnostic: times the commit statement of schema J inside a transaction that is rolled back, on a kept database
// (run-j.mjs --phases load,commit --keep first). node atom-j.mjs --nodes N
import {connect, makeGraph, makePlanner, sqlFile} from './lib.mjs';
import {createViews, dbNameJ} from './j.mjs';

const n = Number(process.argv[3] ?? 100000);
const graph = makeGraph(n);
const c = await connect(dbNameJ(n));
const top = Number((await c.query(`SELECT max(id) AS m FROM overlay WHERE name = 'c1-L1'`)).rows[0].m);
const v = await createViews(c, 'lookup', [top], 'atom');
const part = new Set();
const edges = [];
for (let i = 0; i < 15000; i++) { part.add(graph.edges[i].source); part.add(graph.edges[i].target); edges.push(graph.edges[i].id); }
const pl = makePlanner(graph)({nodes: [...part], edges}, 100, 'atomtest');
const text = sqlFile('sql/commit-j.sql', {EV: v.E, XV: v.X});
for (let i = 0; i < 4; i++) {
  await c.query('BEGIN');
  const t = performance.now();
  const r = await c.query({text, values: [JSON.stringify(pl), 999999, top]});
  const dt = performance.now() - t;
  await c.query('ROLLBACK');
  console.log(`run ${i}: ${dt.toFixed(1)} ms`, JSON.stringify(r.rows[0]));
}
await c.query('BEGIN');
const ex = await c.query({text: `EXPLAIN (ANALYZE, COSTS OFF, TIMING OFF) ${text}`, values: [JSON.stringify(pl), 999999, top]});
await c.query('ROLLBACK');
console.log(ex.rows.map(x => x['QUERY PLAN']).filter(l => /Seq Scan|Hash|Execution|Planning|Trigger|rows=\d{4,}/.test(l)).join('\n'));
await c.end();
