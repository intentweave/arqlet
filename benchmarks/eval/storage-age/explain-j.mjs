#!/usr/bin/env node
// Plans of the loadScope query through an overlay view on a kept database (schema J): node explain-j.mjs --nodes N [--depth 1] [--pct 1] [--style lookup]
// Creates a variant in arq_j_N (run-j.mjs --phases load --keep first), prints EXPLAIN (ANALYZE, BUFFERS) of the k = 2 query for one seed.
import {connect, makeGraph, seedNodes, sinceValues, sqlFile} from './lib.mjs';
import {createViews, dbNameJ, makeVariant} from './j.mjs';

const argv = process.argv.slice(2);
const opt = (name, fallback) => (argv.includes(name) ? argv[argv.indexOf(name) + 1] : fallback);
const n = Number(opt('--nodes', 100000)), depth = Number(opt('--depth', 1)), pct = Number(opt('--pct', 1)), style = opt('--style', 'lookup');
const graph = makeGraph(n);
const c = await connect(dbNameJ(n));
await c.query('DELETE FROM overlay_entity; DELETE FROM overlay_relationship; DELETE FROM overlay');
const v = await makeVariant(c, graph, sinceValues(graph.edges.length), {depth, pct, tag: 'x', seed: 999});
const views = await createViews(c, style, v.chain, 'x');
const text = sqlFile(opt('--form', 'lateral') === 'lateral' ? 'sql/scope-j-lateral.sql' : 'sql/scope-j.sql', {seed: seedNodes(n, 24)[3], k: 2, E: views.E, X: views.X});
const plan = await c.query(`EXPLAIN (ANALYZE, BUFFERS, COSTS OFF, TIMING OFF) ${text.replace(/;\s*$/, '')}`);
console.log(plan.rows.map(r => r['QUERY PLAN']).join('\n'));
await c.end();
