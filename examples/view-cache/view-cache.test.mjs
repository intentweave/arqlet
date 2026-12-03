// The stateless HTTP host on the real WASM engine: QUERY and POST, a hit, copy on write, a lease with the host's clock, a new
// source revision, and the keys of the native flow (`crates/runtime/tests/view_cache.rs`, the last test).
// node --test examples/view-cache/view-cache.test.mjs   (needs packages/engine-client/arqlet.wasm: sh apps/playground/build.sh)
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import {createViewServer} from './server.mjs';
import {nativeAvailable} from '../../packages/node/index.js';

const wasm = new URL('../../packages/engine-client/arqlet.wasm', import.meta.url);
const graph = JSON.parse(readFileSync(new URL('../fixtures/small.json', import.meta.url), 'utf8'));

for (const kind of ['native', 'wasm']) test(`stateless HTTP over the view cache (${kind})`, {skip: kind === 'native' ? !nativeAvailable() : !existsSync(wasm)}, async () => {
  let time = 1000;
  const {server, engine} = await createViewServer({graphs: {g: graph}, now: () => time, engineKind: kind});
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const base = `http://127.0.0.1:${server.address().port}/sources/g`;
  const ask = async (body, method = 'QUERY') => {
    const response = await fetch(`${base}/view`, {method, body: JSON.stringify(body), headers: {'content-type': 'application/json'}});
    return {status: response.status, ...(await response.json())};
  };
  try {
    const first = await ask({limit: 3});
    assert.equal(first.status, 200);
    assert.equal(first.cache.hit, false);
    // POST is the same request; the key alone is a hit and answers the same.
    const again = await ask({viewKey: first.viewKey, request: {op: 'scene'}}, 'POST');
    assert.equal(again.cache.hit, true);
    assert.equal(again.sourceRevision, 1);
    assert.equal((await ask({viewKey: '0000000000000000'})).status, 404);

    // Copy on write: the edit makes another key; the first key still answers the first state.
    const edited = await ask({viewKey: first.viewKey, request: {op: 'toggle', nodeId: 'root'}});
    assert.equal(edited.cache.forked, true);
    assert.notEqual(edited.viewKey, first.viewKey);
    assert.equal((await ask({viewKey: first.viewKey, request: {op: 'descriptor'}})).viewKey, first.viewKey);

    // A lease lives by the host's clock (the engine reads none) and is extended on use.
    const leased = await ask({viewKey: first.viewKey, lease: {ttlMs: 100}});
    time = 1090;
    assert.equal((await ask({leaseToken: leased.lease.token})).lease.expiresAt, 1190);
    time = 1150;
    assert.equal((await ask({leaseToken: leased.lease.token})).status, 200);
    time = 1500;
    assert.equal((await ask({leaseToken: leased.lease.token})).status, 404);

    // A new revision: the old key catches up and the answer names revision 2; the old descriptor is stale (409).
    const descriptor = (await ask({viewKey: first.viewKey})).descriptor;
    const patch = {nodes: [{id: 'z', kind: 'symbol', label: 'Z', parentId: 'root'}], edges: []};
    const written = await fetch(`${base}/write`, {method: 'POST', body: JSON.stringify({op: 'patch', patch})});
    assert.equal((await written.json()).sourceRevision, 2);
    const caught = await ask({viewKey: first.viewKey, request: {op: 'scene'}});
    assert.equal(caught.sourceRevision, 2);
    assert.equal(caught.caughtUp.from, 1);
    assert.equal((await ask({descriptor})).status, 409);

    // The same keys as the native flow: descriptors and their hashes are the same on every platform.
    assert.deepEqual([first.viewKey, edited.viewKey, caught.viewKey], ['5e0b7d6d2e80f3f7', 'a88272b35a571bba', '5e0d107588eb2bb5']);
    assert.ok((await engine.stats()).hits >= 2);
  } finally {
    server.close();
  }
});
