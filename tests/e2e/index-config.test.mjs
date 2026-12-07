// #344 item 7 (provisional): `session.index(keys)` builds property indexes ahead of the first query. Native and WASM answer
// every query the same with it and without it (rows, step counts, errors), through patches and payloads.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createSession} from '@arqlet/engine-client/session.js';
import {openNative, openWasm, skipReason, checkQuery} from './lib/engines.mjs';

const nodes = Array.from({length: 120}, (_, i) => ({id: `n${i}`, kind: 'fn', label: `l${i}`}));
const props = Object.fromEntries(nodes.map((n, i) => [n.id, {loc: i % 30, tag: `t${i % 9}`}]));
const queries = [
  'MATCH (m {loc: 7}) RETURN m.id',
  'MATCH (m) WHERE m.loc >= 28 RETURN m.id',
  'MATCH (m) WHERE m.tag STARTS WITH \'t1\' RETURN m.id',
  'MATCH (m) RETURN m.id ORDER BY m.loc DESC, m.id LIMIT 4',
];

async function play(run, configure) {
  const session = createSession(run, {resident: true});
  assert.equal((await session.import({nodes, edges: []}, {limit: 1000})).ok, true);
  assert.equal((await session.payload({set: {nodes: props}})).ok, true);
  if (configure) {
    const a = await session.index(['loc', {on: 'nodes', key: 'tag'}]);
    assert.deepEqual([a.ok, a.built], [true, ['loc', 'tag']]);
    const bad = await session.index(['nothere']);
    assert.equal(bad.ok, false);
    assert.match(bad.error, /no node has the property nothere/);
  }
  const out = [];
  const ask = async () => {
    for (const q of queries) {
      out.push(JSON.stringify(await session.query(q, {plan: true})));
      out.push(JSON.stringify(await session.query(q, {maxSteps: 12})));
    }
  };
  await ask();
  assert.equal((await session.patch({nodes: [{id: 'z', kind: 'fn', label: 'z'}], removeNodes: ['n3']})).ok, true);
  assert.equal((await session.payload({set: {nodes: {z: {loc: 7, tag: 't1'}}}})).ok, true);
  await ask();
  return out;
}

test('answers with configured indexes equal the lazy ones, native and WASM', {skip: skipReason}, async () => {
  const native = openNative();
  const wasm = await openWasm();
  await checkQuery(native);
  await checkQuery(wasm);
  const reference = await play(native, false);
  assert.deepEqual(await play(native, true), reference);
  assert.deepEqual(await play(wasm, false), reference);
  assert.deepEqual(await play(wasm, true), reference);
});

// The setting from `createSession({index})` is there from the start and again after the engine session was evicted and rebuilt.
test('createSession({index}) is configured from the start and again after an eviction', {skip: skipReason}, async () => {
  for (const [kind, open] of [['native', async () => openNative()], ['wasm', openWasm]]) {
    const run = await open();
    const handles = [];
    const wrapped = Object.assign((r, o) => run(r, o), {kind, openSession: async () => { const h = await run.openSession(); handles.push(h); return h; }});
    const session = createSession(wrapped, {resident: true, recovery: {checkpoint: 'journal'}, index: ['loc']});
    assert.equal((await session.import({nodes, edges: []}, {limit: 1000})).ok, true, kind);
    assert.equal((await session.payload({set: {nodes: props}})).ok, true, kind);
    assert.deepEqual((await session.index()).keys, ['loc'], kind);
    // A layout that is pending (the import deferred it) delays the build to the first query after it.
    await session.layout();
    assert.deepEqual((await session.index(['loc'])).built, ['loc'], kind);
    const before = JSON.stringify(await session.query(queries[0], {plan: true}));
    for (const h of handles) h.close();
    const after = JSON.stringify(await session.query(queries[0], {plan: true}));
    assert.equal(after, before, kind);
    assert.equal(handles.length, 2, `${kind}: the session was rebuilt`);
    assert.deepEqual((await session.index()).keys, ['loc'], `${kind}: the setting is there again`);
    assert.deepEqual((await session.index([])).keys, [], kind);
  }
});
