// The warm-start flow on the real engine, on a generated folder in a temporary directory.
// node --test examples/graph-store/warm-start.test.mjs   (needs packages/engine-client/arqlet.wasm or @arqlet/node)
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {flow} from './warm-start.mjs';
import {openEngine} from './run.mjs';

const wasm = new URL('../../packages/engine-client/arqlet.wasm', import.meta.url);
const engine = await openEngine().catch(() => null);

test('precompute, cold start, catch-up by diff, store after import, and a record that does not fit', {skip: !engine && !existsSync(wasm)}, async () => {
  const folder = mkdtempSync(join(tmpdir(), 'graph-store-'));
  try {
    execFileSync(process.execPath, [new URL('./generate.mjs', import.meta.url).pathname, folder, '120'], {timeout: 30_000});
    const {steps} = await flow({folder, log: () => {}, engine});
    const by = what => steps.find(s => s.what === what);
    assert.ok(by('precompute').storedBytes < by('precompute').rawBytes);
    const cold = by('cold start from the snapshot');
    assert.equal(cold.how, 'snapshot');
    assert.equal(cold.sameScene, true);
    assert.equal(cold.structureReads, 0);
    assert.equal(cold.stats.started, 1);
    const caught = by('snapshot older than the database');
    assert.equal(caught.how, 'snapshot');
    assert.equal(caught.revision, 4);
    assert.equal(caught.diffed, 1);
    const stored = by('snapshot stored by the first import');
    assert.deepEqual([stored.first, stored.saved, stored.next, stored.sameScene], ['load', 1, 'snapshot', true]);
    const other = by('other options');
    assert.equal(other.how, 'load');
    assert.deepEqual(other.rejected, {options: 1});
  } finally {
    rmSync(folder, {recursive: true, force: true});
  }
});
