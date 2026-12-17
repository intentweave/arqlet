// Session recovery (#250, ADR 0023 S2) on the native module: a session the store dropped for its byte limit (`sessionBytes`) is
// answered `Unknown session` and recovered by `createSession(run, {recovery})`; the answers equal those of a never-evicted
// session on the WASM engine (native and WASM give identical answers). Skipped where no native module loads (build it with
// `node packages/node/build.mjs --profile fast`).
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import {join} from 'node:path';
import {loadNativeEngine, nativeAvailable} from './index.js';
import {createSession} from '@arqlet/engine-client/session.js';
import {createEngine} from '@arqlet/engine-client/wasm-client.js';
import {makeGraph, json, steps, runSteps} from '../engine-client/recovery-scenario.mjs';

// The WASM baseline is the build in `target/` (as in index.test.mjs): the release workflow builds that one, not the
// package's copy (`packages/engine-client/arqlet.wasm`, made by apps/playground/build.sh).
const wasmFile = join(import.meta.dirname, '../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm');
const skip = !nativeAvailable();
const skipWasm = skip || (existsSync(wasmFile) ? false : 'no WASM build in target/');

test('native: a session dropped for the byte limit between every two requests answers as a never-evicted one', {skip: skipWasm}, async () => {
  const wasm = await createEngine(readFileSync(wasmFile));
  const baseline = await runSteps(createSession(wasm, {recovery: true}));
  // A limit of 1 byte: whenever another session runs, this one is dropped.
  const run = loadNativeEngine({sessionBytes: 1});
  const session = createSession(run, {recovery: {checkpoint: 'journal', maxJournal: 3}});
  const other = createSession(run, {recovery: true});
  await other.import(makeGraph(), {limit: 100});
  const seen = [];
  for (const step of steps) {
    seen.push(json(await step(session)));
    // The session's own background work (a checkpoint queued behind the step) would run beside the other session's recovery
    // and drop its rebuilt session for the limit in the middle of the replay (#328): the test means one request at a time.
    await session.settled();
    const answer = await other.toggle('g0');
    assert.equal(answer.ok, true, `other: ${answer.error}`);
    // The other session's own checkpoint (policy 'auto', due by wall clock: on a slow runner it falls due) would likewise run
    // beside this session's next recovery and drop the rebuilt session.
    await other.settled();
  }
  assert.deepEqual(seen, baseline);
  assert.ok(session.recovery.recoveries >= steps.length - 2, `recoveries: ${session.recovery.recoveries}`);
  assert.equal(session.recovery.failed, null);
  await session.close();
  await other.close();
});

test('native: without recovery the dropped session is answered as unknown, as before', {skip}, async () => {
  const run = loadNativeEngine({sessionBytes: 1});
  const session = createSession(run);
  const other = createSession(run);
  await session.import(makeGraph(), {limit: 100});
  await other.import(makeGraph(), {limit: 100});
  const answer = await session.toggle('g0');
  assert.equal(answer.ok, false);
  assert.equal(answer.error, 'Unknown session');
});
