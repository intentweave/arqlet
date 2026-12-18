// #838 (ADR 0045 I10, provisional): the lookup index through the session of the client: `build.seal({index})`, `lookup`, `exportIndex`,
// `openIndex`, `closeIndex`, and the index in the binary record. The WASM tests are skipped without `arqlet.wasm`
// (`sh apps/playground/build.sh`). The expected answers are a plain scan over the rows the test made. node --test lookup-index.test.mjs
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {createSession} from './session.js';

const wasm = new URL('./arqlet.wasm', import.meta.url);
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;
const skip = !engine;

// 90 entities: names repeat (five names), qualified names are unique except two, ids are `tag-<i>`.
const rowsOf = tag => Array.from({length: 90}, (_, i) => ({
  id: `${tag}-${String(i).padStart(3, '0')}`,
  kind: i % 2 ? 'fn' : 'type',
  label: `label ${i}`,
  name: i % 8 === 7 ? null : `run${i % 5}`,
  qualified: i % 30 === 0 ? 'pkg.dup' : `pkg.${tag}.m${i % 9}.f${i}`,
}));

const sealed = async (rows, index) => {
  const s = createSession(engine, {resident: true});
  assert.equal((await s.build.begin()).ok, true);
  const payload = {nodes: Object.fromEntries(rows.map(r => [r.id, {...(r.name ? {nm: r.name} : {}), qn: r.qualified}]))};
  assert.equal((await s.build.append({seq: 0, nodes: rows.map(r => ({id: r.id, kind: r.kind, label: r.label, parentId: null})), edges: [], payload})).ok, true);
  const answer = await s.build.seal({limit: 200, layout: 'defer', scene: false, index});
  assert.equal(answer.ok, true, JSON.stringify(answer));
  return {s, answer};
};

const spec = source => ({...(source ? {source} : {}), name: 'payload:nm', qualified: 'payload:qn'});
const scan = (rows, text, by = ['id', 'name', 'qualifiedName']) => rows
  .map(r => ({id: r.id, by: [by.includes('id') && r.id === text && 'id', by.includes('name') && r.name === text && 'name', by.includes('qualifiedName') && r.qualified === text && 'qualifiedName'].filter(Boolean)}))
  .filter(m => m.by.length)
  .sort((a, b) => (a.id < b.id ? -1 : 1));

test('lookup gives what a scan of the rows gives, with the ambiguity count', {skip}, async () => {
  const rows = rowsOf('a');
  const {s, answer} = await sealed(rows, spec());
  try {
    assert.equal(answer.build.index.entries, 90);
    for (const text of ['run0', 'run4', 'pkg.dup', 'a-007', 'pkg.a.m3.f12', 'RUN0', 'run', 'nothing']) {
      const found = await s.lookup({text, limit: 1000});
      const want = scan(rows, text);
      assert.deepEqual(found.matches.map(m => ({id: m.id, by: m.by})), want, text);
      assert.equal(found.count, want.length);
      assert.equal(found.ambiguity, want.length);
      assert.deepEqual(found.perSource, {self: want.length});
    }
    const restricted = await s.lookup({text: 'run1', by: ['name']});
    assert.deepEqual(restricted.matches.map(m => m.id), scan(rows, 'run1', ['name']).map(m => m.id).slice(0, 100));
    const cut = await s.lookup({text: 'run1', limit: 2});
    assert.equal(cut.matches.length, 2);
    assert.equal(cut.truncated, true);
    assert.equal(cut.count, scan(rows, 'run1').length);
    assert.equal((await s.lookup({text: ''})).ok, false);
  } finally { await s.close(); }
});

test('the index file opens in a session that holds nothing else, beside another source', {skip}, async () => {
  const [a, b] = [rowsOf('a'), rowsOf('b')];
  const first = await sealed(a, spec());
  const second = await sealed(b, spec('second'));
  const pass = createSession(engine, {resident: true});
  try {
    const fileA = await first.s.exportIndex();
    const fileB = await second.s.exportIndex();
    assert.equal(fileA.ok, true, JSON.stringify(fileA));
    assert.ok(fileA.file instanceof Uint8Array && fileA.entries === 90);
    assert.equal(fileB.source, 'second');
    assert.deepEqual((await pass.openIndex(fileA.file, {source: 'A'})).sources, ['A']);
    assert.deepEqual((await pass.openIndex(fileB.file, {source: 'B'})).sources, ['A', 'B']);
    for (const text of ['run2', 'pkg.dup', 'a-010', 'b-010', 'pkg.b.m1.f10']) {
      const found = await pass.lookup({text, limit: 1000});
      const want = scan(a, text).map(m => ({source: 'A', ...m})).concat(scan(b, text).map(m => ({source: 'B', ...m})));
      assert.deepEqual(found.matches.map(m => ({source: m.source, id: m.id, by: m.by})), want, text);
      assert.equal(found.ambiguity, want.length);
    }
    assert.equal((await pass.closeIndex('A')).ok, true);
    assert.deepEqual(Object.keys((await pass.lookup({text: 'run2'})).perSource), ['B']);
    assert.equal((await pass.openIndex(new Uint8Array([1, 2, 3]), {source: 'junk'})).error, 'badBinary');
  } finally { await first.s.close(); await second.s.close(); await pass.close(); }
});

test('the binary record carries the index, loads it back, and gives it alone; without one it is unchanged', {skip}, async () => {
  const rows = rowsOf('a');
  const {s} = await sealed(rows, spec());
  const plain = await sealed(rows);
  const reader = createSession(engine, {resident: true});
  const pass = createSession(engine, {resident: true});
  try {
    const record = await s.exportBinary({content: true});
    const without = await plain.s.exportBinary({content: true});
    assert.ok(record.file.length > without.file.length);
    assert.equal((await reader.restoreBinary(record.file)).ok, true);
    assert.deepEqual((await reader.lookup({text: 'run3', limit: 1000})).matches.map(m => m.id), scan(rows, 'run3').map(m => m.id));
    assert.equal((await pass.openIndex(record.file, {source: 'R'})).ok, true);
    assert.equal((await pass.lookup({text: 'pkg.dup'})).perSource.R, 3);
    assert.equal((await pass.openIndex(without.file, {source: 'N'})).error, 'noIndex');
    // The index of an earlier state is not written: after a write the record is the record of a session that never had one.
    const write = {set: {nodes: {[rows[0].id]: {nm: 'changed'}}}};
    await s.payload(write);
    await plain.s.payload(write);
    assert.deepEqual(Buffer.from((await s.exportBinary({content: true})).file), Buffer.from((await plain.s.exportBinary({content: true})).file));
    assert.deepEqual((await s.lookup({text: 'run3'})).stale, ['self']);
  } finally { await s.close(); await plain.s.close(); await reader.close(); await pass.close(); }
});
