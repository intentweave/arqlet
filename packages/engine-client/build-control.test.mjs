// #838 (provisional): progress, the process-wide cap and cancel of the build buffer, through the session of the client. The WASM
// tests are skipped without `arqlet.wasm` (`sh apps/playground/build.sh`). node --test build-control.test.mjs
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {createSession} from './session.js';

const wasm = new URL('./arqlet.wasm', import.meta.url);
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;

const nodes = (from, to) => Array.from({length: to - from}, (_, i) => ({id: `n${String(from + i).padStart(4, '0')}`, kind: 'fn', label: `node ${from + i}`, parentId: null}));

test('status answers the counters of the open build, the same every time', {skip: !engine}, async () => {
  const s = createSession(engine, {resident: true});
  try {
    assert.equal((await s.build.status()).ok, false);
    await s.build.begin({budget: {bytes: 1_000_000}});
    const appended = await s.build.append({seq: 0, nodes: nodes(0, 10)});
    const first = await s.build.status();
    assert.deepEqual(first, appended);
    assert.deepEqual(await s.build.status(), first);
    assert.deepEqual([first.build.next, first.build.nodes, first.build.edges, first.build.cap], [1, 10, 0, 1_000_000]);
  } finally { await s.close(); }
});

test('the process cap refuses a batch beside another build, names the cap and the use, and is lifted by an abort', {skip: !engine}, async () => {
  const a = createSession(engine, {resident: true});
  const b = createSession(engine, {resident: true});
  try {
    await a.build.begin();
    await b.build.begin();
    const one = (await a.build.append({seq: 0, nodes: nodes(0, 20)})).build.bytes;
    await a.build.abort();
    await a.build.begin();
    assert.deepEqual((await a.build.limit()).build, {processBytes: null, held: 0});
    const cap = Math.floor(one * 1.5);
    assert.deepEqual((await a.build.limit({processBytes: cap})).build, {processBytes: cap, held: 0});
    assert.equal((await a.build.append({seq: 0, nodes: nodes(0, 20)})).ok, true);
    const refused = await b.build.append({seq: 0, nodes: nodes(100, 120)});
    assert.deepEqual([refused.ok, refused.error, refused.scope, refused.cap, refused.held], [false, 'tooLarge', 'process', cap, one]);
    assert.ok(refused.wanted >= one && one + refused.wanted > cap && refused.bytes === one + refused.wanted);
    assert.equal((await b.build.status()).build.next, 0);
    await a.build.abort();
    assert.equal((await b.build.append({seq: 0, nodes: nodes(100, 120)})).ok, true);
  } finally {
    await a.build.limit({processBytes: null});
    await a.close(); await b.close();
  }
});

test('an aborted signal cancels an append before it is sent; the same batch goes again', {skip: !engine}, async () => {
  const s = createSession(engine, {resident: true});
  try {
    await s.build.begin();
    const answer = await s.build.append({seq: 0, nodes: nodes(0, 5), signal: AbortSignal.abort()});
    assert.deepEqual(answer, {ok: false, cancelled: true, error: 'cancelled'});
    assert.equal((await s.build.status()).build.next, 0);
    assert.equal((await s.build.append({seq: 0, nodes: nodes(0, 5)})).build.nodes, 5);
    const sealed = await s.build.seal({limit: 100, scene: false});
    assert.equal(sealed.ok, true, JSON.stringify(sealed));
  } finally { await s.close(); }
});
