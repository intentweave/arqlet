// Runs the harness: the unit tests of the generator, the store and the adapter, then the acceptance scenarios (structure, payload, writes, ingest).
//   node examples/e2e-store/run.mjs
// The engine is `@arqlet/node` (native when it loads, else the WASM engine built by `sh apps/playground/build.sh`);
// `ARQLET_ENGINE=wasm|native` chooses. Exit code 0 when everything passes.
import {spawnSync} from 'node:child_process';
import {join} from 'node:path';

const here = import.meta.dirname;
const files = ['adapter.test.mjs', 'continuation.test.mjs', 'scenarios.test.mjs', 'payload.test.mjs', 'writes.test.mjs', 'ingest.test.mjs', 'concurrent.test.mjs'].map(f => join(here, f));
const result = spawnSync(process.execPath, ['--test', ...files], {stdio: 'inherit'});
process.exit(result.status ?? 1);
