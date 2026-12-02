// node examples/graph-postgres/run.mjs [modules [viewNodes]]
// ARQLET_PG_URL=postgres://... (docker compose up), or unset: PGlite in memory (no server; `pglite:` is the url).
import {existsSync} from 'node:fs';
import {connect} from './db.mjs';
import {flow} from './flow.mjs';
import {queryWasmUrl, defaultWasmUrl} from '../../packages/engine-client/engine.js';

export async function openEngine() {
  const {loadEngine} = await import('../../packages/node/index.js');
  return loadEngine({engine: process.env.ARQLET_ENGINE ?? 'auto', ...(!existsSync(defaultWasmUrl) && existsSync(queryWasmUrl) ? {wasmUrl: queryWasmUrl} : {})});
}

if (import.meta.main) {
  const url = process.env.ARQLET_PG_URL ?? 'pglite:';
  const db = await connect(url);
  const run = await openEngine();
  console.log(`database: ${db.kind}; engine: ${run.kind}${run.fallbackReason ? ` (fallback: ${run.fallbackReason})` : ''}`);
  try {
    await flow({db, run, modules: Number(process.argv[2] ?? 2000), viewNodes: Number(process.argv[3] ?? 1000), log: console.log});
  } finally {
    await db.close();
  }
}
