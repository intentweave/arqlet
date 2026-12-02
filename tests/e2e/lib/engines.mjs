// The engines under test, opened through the public packages only: `@arqlet/node` (native module, and its WASM fallback) and
// the WASM engine of `@arqlet/engine-client`. Skipped where one is missing, except in CI (or with ARQLET_REQUIRE_NATIVE),
// where a missing engine is a failure, so that the suite cannot pass by testing nothing.
import {existsSync} from 'node:fs';
import {loadEngine, loadNativeEngine, nativeAvailable, nativeLoadError} from '@arqlet/node';
import {defaultWasmUrl, queryWasmUrl} from '@arqlet/engine-client/engine.js';

const required = Boolean(process.env.CI || process.env.ARQLET_REQUIRE_NATIVE);
const native = nativeAvailable();
const wasmUrl = existsSync(queryWasmUrl) ? queryWasmUrl : existsSync(defaultWasmUrl) ? defaultWasmUrl : null;
if (required && !native) throw nativeLoadError();
if (required && !wasmUrl) throw Error('no WASM engine (sh apps/playground/build.sh, or copy target/wasm32-unknown-unknown/release/arqlet_wasm.wasm to packages/engine-client/arqlet-engine-query.wasm)');

/** Why the suite cannot run (a string for `{skip}`), or false. */
export const skipReason = !native ? `no native module (${nativeLoadError().message}); node packages/node/build.mjs --profile fast --features query`
  : !wasmUrl ? 'no WASM engine in packages/engine-client' : false;

export const openNative = options => loadNativeEngine(options);
export const openWasm = async () => {
  const run = await loadEngine({engine: 'wasm', wasmUrl});
  return run;
};

/** The query operation must be built in; says so once, loudly. */
export async function checkQuery(run) {
  const session = (await import('@arqlet/engine-client/session.js')).createSession(run);
  await session.import({nodes: [{id: 'a', kind: 'k', label: 'a'}], edges: []});
  const answer = await session.query('MATCH (n) RETURN count(n)');
  await session.close?.();
  if (!answer.ok) throw Error(`engine ${run.kind} has no query operation: ${answer.error}`);
}
