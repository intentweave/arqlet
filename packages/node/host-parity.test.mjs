// Provisional (#932): the cases of examples/fixtures/host-parity.json against the native module. The same file is run by
// crates/arqlet/tests/host.rs through `arqlet::runtime::host`, so a Rust host and `@arqlet/node` answer alike
// (timings present, byte cap and cancel honoured). Needs the native module (see index.test.mjs).
import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {join} from 'node:path';
import {loadEngine, nativeAvailable, nativeLoadError} from './index.js';

const native = nativeAvailable();
if (!native && (process.env.CI || process.env.ARQLET_REQUIRE_NATIVE)) throw nativeLoadError();

const {cases} = JSON.parse(readFileSync(join(import.meta.dirname, '../../examples/fixtures/host-parity.json'), 'utf8'));

for (const c of cases) {
  test(`host parity: ${c.name}`, {skip: !native && 'no native module'}, async () => {
    const run = await loadEngine({engine: 'native'});
    const session = await run.openSession(c.session);
    try {
      for (const step of c.steps) {
        const answer = await session.run(step.request, step.cancel ? {signal: AbortSignal.abort()} : undefined);
        for (const [key, want] of Object.entries(step.expect)) assert.deepEqual(answer[key], want, `${key} in ${JSON.stringify(answer)}`);
        for (const key of step.has ?? []) assert.ok(key in answer, key);
        for (const key of step.lacks ?? []) assert.ok(!(key in answer), key);
      }
    } finally {
      await session.close();
    }
  });
}
