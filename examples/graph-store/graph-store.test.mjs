// The example's flow on the real engine, on a generated folder in a temporary directory.
// node --test examples/graph-store/graph-store.test.mjs   (needs packages/engine-client/arqlet.wasm or @arqlet/node)
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {flow, openEngine} from './run.mjs';

const wasm = new URL('../../packages/engine-client/arqlet.wasm', import.meta.url);
const engine = await openEngine().catch(() => null);

test('load, view, new revision, eviction and reload', {skip: !engine && !existsSync(wasm)}, async () => {
  const folder = mkdtempSync(join(tmpdir(), 'graph-store-'));
  try {
    execFileSync(process.execPath, [new URL('./generate.mjs', import.meta.url).pathname, folder, '120'], {timeout: 30_000});
    const {steps} = await flow({folder, log: () => {}, engine});
    const by = what => steps.find(s => s.what === what);
    assert.equal(by('first request').how, 'load');
    assert.equal(by('same request again').how, 'unchanged');
    assert.equal(by('properties on demand').loaded, 2);
    assert.equal(by('properties again').loaded, 0);
    assert.equal(by('properties again').reads, 1);
    // #278: a query on a key that is not loaded is answered after the cache loaded it, once; the engine needs the feature `query`.
    const demanded = by('query on a property not loaded');
    if (!demanded.skipped) {
      assert.equal(demanded.reads, 1);
      assert.equal(demanded.same, true);
      assert.equal(demanded.rereads, 0);
      assert.equal(demanded.rows > 0, true);
    }
    const updated = by('after a new revision');
    assert.equal(updated.revision, 4);
    assert.equal(updated.how, 'diff');
    assert.equal(updated.found, 1);
    assert.deepEqual(by('resident').sources, ['billing']);
    assert.equal(by('orders after eviction').how, 'load');
    assert.equal(by('stats').heldBytes <= by('stats').budgetBytes, true);
  } finally {
    rmSync(folder, {recursive: true, force: true});
  }
});
