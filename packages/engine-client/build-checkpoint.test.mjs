// #838 (provisional, ADR 0045 I7): a checkpoint of an open build is a file; a resume reads it and goes on. The expected answer is the
// straight build of the same batches. WASM tests are skipped without `arqlet.wasm` (`sh apps/playground/build.sh`).
// node --test build-checkpoint.test.mjs
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {createSession} from './session.js';

const wasm = new URL('./arqlet.wasm', import.meta.url);
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;

const node = (i, parent = null) => ({id: `n${String(i).padStart(4, '0')}`, kind: 'fn', label: `node ${i}`, parentId: parent});
const edge = (j, a, b) => ({id: `e${String(j).padStart(4, '0')}`, kind: 'calls', source: `n${String(a).padStart(4, '0')}`, target: `n${String(b).padStart(4, '0')}`});
const batch = (from, to) => ({
  nodes: Array.from({length: to - from}, (_, i) => node(from + i, i % 3 === 0 ? null : `n${String(from).padStart(4, '0')}`)),
  edges: Array.from({length: to - from}, (_, i) => edge(from + i, from + i, (from + i * 7 + 1) % 60)),
  payload: {nodes: {[node(from).id]: {owner: `o${from}`}}},
});
const batches = [batch(0, 20), batch(20, 40), batch(40, 60)];

async function fingerprint(s) {
  const exported = await s.exportBinary();
  const rows = await s.exportRows({limit: 1000});
  return {file: Buffer.from(exported.file).toString('base64'), rows: JSON.stringify(rows.rows), content: JSON.stringify(await s.content())};
}

test('a build checkpointed after any batch and resumed in another session seals to the straight build', {skip: !engine}, async () => {
  const straight = createSession(engine, {resident: true});
  await straight.build.begin();
  for (const [seq, b] of batches.entries()) await straight.build.append({seq, ...b});
  assert.equal((await straight.build.seal({limit: 100, scene: false})).ok, true);
  const reference = await fingerprint(straight);
  await straight.close();

  for (let split = 0; split <= batches.length; split++) {
    const first = createSession(engine, {resident: true});
    await first.build.begin();
    for (let seq = 0; seq < split; seq++) assert.equal((await first.build.append({seq, ...batches[seq]})).ok, true);
    const written = await first.build.checkpoint({meta: `after ${split}`});
    assert.equal(written.ok, true, JSON.stringify(written));
    assert.ok(written.file instanceof Uint8Array && written.file.length === written.size);
    await first.close();

    const second = createSession(engine, {resident: true});
    const resumed = await second.build.resume(written.file);
    assert.equal(resumed.ok, true, JSON.stringify(resumed));
    assert.deepEqual([resumed.build.resumed, resumed.build.meta, resumed.build.next], [true, `after ${split}`, 0]);
    for (let seq = split; seq < batches.length; seq++) assert.equal((await second.build.append({seq: seq - split, ...batches[seq]})).ok, true);
    assert.equal((await second.build.seal({limit: 100, scene: false})).ok, true);
    assert.deepEqual(await fingerprint(second), reference, `split ${split}`);
    await second.close();
  }
});

test('the file is the same for the same content and a damaged one is refused and opens nothing', {skip: !engine}, async () => {
  const a = createSession(engine, {resident: true});
  const b = createSession(engine, {resident: true});
  try {
    await a.build.begin();
    await b.build.begin();
    for (const [seq, x] of batches.entries()) await a.build.append({seq, ...x});
    // One batch, in reverse order of its entities: the same content.
    const all = {nodes: batches.flatMap(x => x.nodes).reverse(), edges: batches.flatMap(x => x.edges).reverse(),
      payload: {nodes: Object.assign({}, ...batches.map(x => x.payload.nodes))}};
    await b.build.append({seq: 0, ...all});
    const fa = await a.build.checkpoint();
    const fb = await b.build.checkpoint();
    assert.deepEqual(Buffer.from(fa.file), Buffer.from(fb.file));
    // The build is still open.
    assert.equal((await a.build.status()).build.next, 3);
    const damaged = Uint8Array.from(fa.file);
    damaged[damaged.length >> 1] ^= 0xff;
    const c = createSession(engine, {resident: true});
    const refused = await c.build.resume(damaged);
    assert.deepEqual([refused.ok, refused.error], [false, 'badBinary']);
    assert.equal((await c.build.begin()).ok, true);
    await c.close();
  } finally { await a.close(); await b.close(); }
});
