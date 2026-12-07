// Provisional (ADR 0033 step 4, #368): the view cache through `source.cache` on the native module and on the WASM engine: both give
// the same answers (apart from the cache's own counters), a key hit shares, an edit works on a copy, a lease follows the host's time.
import test from 'node:test';
import assert from 'node:assert/strict';
import {existsSync} from 'node:fs';
import {loadEngine, nativeAvailable, nativeLoadError} from './index.js';

if (!nativeAvailable() && (process.env.CI || process.env.ARQLET_REQUIRE_NATIVE)) throw nativeLoadError();

function graph(n) {
  const nodes = [];
  for (let d = 0; d < 6; d++) nodes.push({id: `d${d}`, kind: 'directory', label: `Dir ${d}`});
  for (let i = 0; i < n; i++) nodes.push({id: `f${i}`, kind: 'file', label: `file-${i}.rs`, parentId: `d${i % 6}`});
  const edges = Array.from({length: n}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `f${i}`, target: `f${(i * 7 + 3) % n}`}));
  return {nodes, edges};
}

// The WASM engine: the one engine-client ships (`prepack`, the playground build), else the cargo build of the workflows
// (`node-binaries.yml` and `platforms.yml` build `arqlet-wasm` for wasm32 in release, the engine-client copy is not made there).
const wasmUrl = [
  new URL('../engine-client/arqlet.wasm', import.meta.url),
  new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url),
].find((url) => existsSync(url));

async function flow(kind) {
  const run = await loadEngine({engine: kind, wasmUrl: kind === 'wasm' ? wasmUrl : undefined});
  const source = await run.openSource(graph(60));
  const out = [];
  const first = await source.cache({now: 0, limit: 20, request: {op: 'scene'}});
  out.push(first);
  const key = first.viewKey;
  out.push(await source.cache({now: 1, viewKey: key, request: {op: 'scene'}}));
  const edited = await source.cache({now: 2, viewKey: key, request: {op: 'toggle', nodeId: 'd0'}});
  out.push(edited);
  out.push(await source.cache({now: 3, viewKey: key, request: {op: 'neighbourhood', nodeId: 'f1', hops: 2}}));
  const leased = await source.cache({now: 1000, viewKey: key, lease: {ttlMs: 100, token: 'tok'}, request: {op: 'toggle', nodeId: 'd1'}});
  out.push(leased);
  out.push(await source.cache({now: 1090, leaseToken: 'tok', request: {op: 'descriptor'}}));
  out.push(await source.cache({now: 1500, leaseToken: 'tok'}));
  await source.write({op: 'patch', patch: {nodes: [{id: 'fnew', kind: 'file', label: 'new', parentId: 'd1'}], edges: []}});
  out.push(await source.cache({now: 1600, viewKey: key, request: {op: 'details', nodeId: 'fnew'}}));
  const stats = run.cacheStats();
  await source.close();
  return {out, stats};
}

test('the cache answers the same on the native module and on WASM, and keeps its promises', {skip: wasmUrl ? false : 'no WASM engine built (packages/engine-client/arqlet.wasm or target/wasm32-unknown-unknown/release/arqlet_wasm.wasm)'}, async () => {
  const wasm = await flow('wasm');
  const [first, hit, edited, read, leased, extended, ended, caught] = wasm.out;
  assert.equal(first.cache.hit, false);
  assert.equal(hit.cache.hit, true);
  assert.equal(edited.cache.forked, true);
  assert.notEqual(edited.viewKey, first.viewKey);
  assert.equal(read.sourceRevision, 1);
  assert.equal(leased.lease.expiresAt, 1100);
  assert.equal(extended.lease.expiresAt, 1190);
  assert.equal(ended.unknown, 'lease');
  assert.equal(caught.sourceRevision, 2);
  assert.equal(caught.caughtUp.from, 1);
  assert.equal(wasm.stats.expiredLeases, 1);
  if (!nativeAvailable()) return;
  const native = await flow('native');
  assert.deepEqual(native.out, wasm.out);
  // The weight is an estimate from the platform's sizes (64-bit pointers natively, 32-bit in WASM): not compared.
  const {bytes: _a, ...ns} = native.stats, {bytes: _b, ...ws} = wasm.stats;
  assert.deepEqual(ns, ws);
});
