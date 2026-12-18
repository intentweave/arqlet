// #845 (ADR 0058, first slice, provisional): the keyed join across sources through the session of the client: `join` over the indexes
// `openIndex` opened. The WASM tests are skipped without `arqlet.wasm` (`sh apps/playground/build.sh`). The expected answers are a
// plain nested scan over the rows the test made. node --test join.test.mjs
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {createSession} from './session.js';

const wasm = new URL('./arqlet.wasm', import.meta.url);
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;
const skip = !engine;

const targets = tag => Array.from({length: 40}, (_, i) => ({
  id: `${tag}-${String(i).padStart(2, '0')}`, kind: i % 2 ? 'column' : 'table', label: `label ${tag} ${i}`,
  name: i < 18 ? 'hub' : `svc${i % 5}`, qualified: `pkg.${tag}.m${i}`,
}));
const [tb, tc] = [targets('b'), targets('c')];
const referrers = Array.from({length: 24}, (_, i) => ({
  id: `r-${String(i).padStart(2, '0')}`, kind: i % 3 ? 'svc' : 'doc', label: `svc${i % 5}`,
  uses: [['b-03', 'svc1', 'pkg.c.m7', 'nothing', 'hub', 'hub'], 'c-09', 'svc2', ['pkg.zz.m1', 7, null, ''], ' svc1', undefined][i % 6],
}));

const sealed = async (rows, source) => {
  const s = createSession(engine, {resident: true});
  assert.equal((await s.build.begin()).ok, true);
  const payload = {nodes: Object.fromEntries(rows.map(r => [r.id, {...(r.name ? {nm: r.name} : {}), ...(r.qualified ? {qn: r.qualified} : {}), ...(r.uses === undefined ? {} : {uses: r.uses})}]))};
  assert.equal((await s.build.append({seq: 0, nodes: rows.map(r => ({id: r.id, kind: r.kind, label: r.label, parentId: null})), edges: [], payload})).ok, true);
  const answer = await s.build.seal({limit: 200, layout: 'defer', scene: false, index: {source, name: 'payload:nm', qualified: 'payload:qn'}});
  assert.equal(answer.ok, true, JSON.stringify(answer));
  return s;
};

const scan = (text, by) => [['b', tb], ['c', tc]].flatMap(([source, rows]) => rows
  .filter(t => (by.includes('id') && t.id === text) || (by.includes('name') && t.name === text) || (by.includes('qualifiedName') && t.qualified === text))
  .map(t => ({source, id: t.id})));

test('join gives the edges, ambiguities and unresolved references of a scan, in any opening order', {skip}, async () => {
  const [sb, sc] = [await sealed(tb, 'b'), await sealed(tc, 'c')];
  const files = [(await sb.exportIndex()).file, (await sc.exportIndex()).file];
  const open = async order => {
    const s = await sealed(referrers, 'self');
    for (const i of order) assert.equal((await s.openIndex(files[i], {source: 'bc'[i]})).ok, true);
    return s;
  };
  const [first, second] = [await open([0, 1]), await open([1, 0])];
  try {
    const by = ['id', 'name', 'qualifiedName'];
    const answer = await first.join({reference: 'payload:uses'});
    assert.equal(answer.ok, true, JSON.stringify(answer));
    const want = [];
    const unresolved = [];
    let dropped = 0;
    for (const r of [...referrers].sort((a, b) => (a.id < b.id ? -1 : 1))) {
      for (const text of new Set([].concat(r.uses ?? []).filter(x => typeof x === 'string' && x))) {
        const m = scan(text, by);
        if (m.length > 16) dropped++;
        else if (!m.length) unresolved.push({from: r.id, ref: text});
        else for (const t of m) want.push({from: r.id, ref: text, source: t.source, id: t.id, ambiguity: m.length});
      }
    }

    assert.deepEqual(answer.edges.map(e => ({from: e.from, ref: e.ref, source: e.to.source, id: e.to.id, ambiguity: e.ambiguity})), want);
    assert.deepEqual(answer.unresolved, unresolved);
    assert.equal(answer.droppedKeys, 1);
    assert.deepEqual(answer.sources, ['b', 'c']);
    assert.ok(dropped >= 1 && answer.ambiguousReferences > 0);
    // The order the indexes were opened in does not show.
    assert.deepEqual(await second.join({reference: 'payload:uses'}), answer);
    // `kinds` and `by` restrict, a label is a reference, the limit refuses with its name.
    const docs = await first.join({reference: 'payload:uses', kinds: ['doc'], by: ['id']});
    assert.ok(docs.edges.every(e => e.by.length === 1 && e.by[0] === 'id' && referrers.find(r => r.id === e.from).kind === 'doc'));
    const labels = await first.join({reference: 'label', by: ['name'], maxCandidatesPerKey: 100});
    assert.ok(labels.edges.length > 0);
    const refused = await first.join({reference: 'payload:uses', maxRows: 3});
    assert.deepEqual([refused.ok, refused.error, refused.limit, refused.maxRows], [false, 'overBudget', 'maxRows', 3]);
    assert.equal((await first.join({reference: 'nothing'})).ok, false);
    // The answer names the indexes it read; their keys handed back are answered, another key is refused stale naming the source.
    assert.deepEqual(Object.keys(answer.indexes), ['b', 'c']);
    const keys = Object.fromEntries(Object.entries(answer.indexes).map(([n, i]) => [n, i.key]));
    assert.deepEqual(await first.join({reference: 'payload:uses', expectedIndexes: keys}), answer);
    const stale = await first.join({reference: 'payload:uses', expectedIndexes: {...keys, c: '0'.repeat(16)}});
    assert.equal(stale.sources?.length, 1, JSON.stringify(stale));
    assert.deepEqual([stale.ok, stale.error, stale.sources.map(s => s.source)], [false, 'stale', ['c']]);
    // Read only: the rows of the session are as they were.
    const before = await first.exportRows({});
    await first.join({reference: 'payload:uses'});
    assert.deepEqual(await first.exportRows({}), before);
  } finally { for (const s of [sb, sc, first, second]) await s.close(); }
});
