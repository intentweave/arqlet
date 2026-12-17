// #913 (provisional): a full reload as column batches through the session's build buffer, on the real WASM engine (skipped without
// `arqlet.wasm`): `build.appendColumns` (a binary frame) and `build.append({columns})` (JSON) seal to the session `import` of the same
// graph makes, for batches of 1, 1000 and everything. node --test build-columns.test.mjs
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {createSession, encodeColumnBatch} from './session.js';

const wasm = new URL('./arqlet.wasm', import.meta.url);
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;

// Containers, a cycle, a self-loop, parallel edges, weights, unresolved edges, a non-ASCII id and label, an empty label.
function table(nodes, edges) {
  const c = {nodeIds: [], nodeKinds: [], nodeLabels: [], nodeParents: [], edgeIds: [], edgeKinds: [], edgeSources: [], edgeTargets: [], edgeWeights: []};
  for (let g = 0; g < 5; g++) { c.nodeIds.push(`g${g}`); c.nodeKinds.push('group'); c.nodeLabels.push(`Gruppe ${g}`); c.nodeParents.push(null); }
  for (let i = 0; i < nodes; i++) {
    c.nodeIds.push(`n${String(i).padStart(5, '0')}`); c.nodeKinds.push('fn');
    c.nodeLabels.push(i % 7 === 0 ? '' : i % 7 === 1 ? `Ärger \u{1f600} ${i}` : `node ${i}`);
    c.nodeParents.push(i % 3 === 0 ? `g${i % 5}` : null);
  }
  c.nodeIds.push('é'); c.nodeKinds.push('fn'); c.nodeLabels.push('accent'); c.nodeParents.push(null);
  const name = i => `n${String(i).padStart(5, '0')}`;
  for (let j = 0; j < edges; j++) {
    c.edgeIds.push(`e${String(j).padStart(5, '0')}`); c.edgeKinds.push(j % 4 === 0 ? 'owns' : 'calls');
    c.edgeSources.push(name(j % nodes));
    c.edgeTargets.push(j % 97 === 0 ? null : j % 50 === 0 ? name(j % nodes) : name((j * 7 + 1) % nodes));
    c.edgeWeights.push(j % 5 === 0 ? (j % 9) + 1 : null);
  }
  return c;
}

const bytewise = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
const slice = (c, at, size) => Object.fromEntries(Object.entries(c).map(([k, v]) => [k, v.slice(at, at + size)]));

function graphOf(c) {
  const nodes = c.nodeIds.map((id, i) => ({id, kind: c.nodeKinds[i], label: c.nodeLabels[i], parentId: c.nodeParents[i]}));
  const edges = c.edgeIds.map((id, j) => ({id, kind: c.edgeKinds[j], source: c.edgeSources[j], target: c.edgeTargets[j],
    ...(c.edgeWeights[j] === null ? {} : {weight: c.edgeWeights[j]})}));
  const byId = (a, b) => bytewise(Buffer.from(a.id), Buffer.from(b.id)) || 0;
  return {nodes: nodes.sort((a, b) => Buffer.compare(Buffer.from(a.id), Buffer.from(b.id))), edges: edges.sort(byId)};
}

async function viaColumns(c, size, how) {
  const s = createSession(engine, {resident: true});
  assert.equal((await s.build.begin()).ok, true);
  const batches = Math.ceil(Math.max(c.nodeIds.length, c.edgeIds.length) / size);
  for (let k = 0; k < batches; k++) {
    const columns = slice(c, k * size, size);
    const answer = how === 'frame' ? await s.build.appendColumns({seq: k, columns}) : await s.build.append({seq: k, columns});
    assert.equal(answer.ok, true, JSON.stringify(answer));
  }
  const sealed = await s.build.seal({limit: 100, scene: false});
  assert.equal(sealed.ok, true, JSON.stringify(sealed));
  return {s, sealed};
}

test('a frame has the layout the contract says, and a damaged input is refused when it is written', () => {
  const frame = encodeColumnBatch({nodeIds: ['a', 'b'], nodeKinds: ['k', 'k'], nodeLabels: ['é', ''], nodeParents: [null, 'a'],
    edgeIds: ['e'], edgeKinds: ['calls'], edgeSources: ['a'], edgeTargets: [null], edgeWeights: [3]});
  const w = new DataView(frame.buffer, frame.byteOffset, frame.byteLength);
  // version, strings (a, b, k, é, '', e, calls = 7), text bytes, nodes, edges, flags, 0, 0
  assert.deepEqual([...Array(8).keys()].map(i => w.getUint32(i * 4, true)), [1, 7, 1 + 1 + 1 + 2 + 0 + 1 + 5, 2, 1, 1, 0, 0]);
  assert.equal(frame.byteLength, 32 + 4 * 8 + 4 * (8 + 5) + 11);
  assert.throws(() => encodeColumnBatch({nodeIds: ['a'], nodeKinds: []}), /Column length mismatch: column nodeKinds has 0 entries, nodeIds has 1/);
  assert.throws(() => encodeColumnBatch({nodeIds: [1], nodeKinds: ['k'], nodeLabels: [''], nodeParents: [null]}), /nodeIds must hold strings/);
});

test('column batches (frame and JSON) of 1, 1000 and all rows seal to the session import makes', {skip: !engine}, async () => {
  const c = table(600, 1500);
  const whole = createSession(engine, {resident: true});
  await whole.import(graphOf(c), {limit: 100});
  const expected = await whole.exportSnapshot();
  try {
    for (const how of ['frame', 'json']) {
      for (const size of [1, 1000, 1e9]) {
        const {s, sealed} = await viaColumns(c, size, how);
        try {
          assert.equal(sealed.build.nodes, c.nodeIds.length, `${how} ${size}`);
          assert.equal(sealed.build.edges, c.edgeIds.length, `${how} ${size}`);
          assert.equal(JSON.stringify(await s.exportSnapshot()), JSON.stringify(expected), `${how} ${size}`);
        } finally { await s.close(); }
      }
    }
  } finally { await whole.close(); }
});

test('a wrong column length and a damaged frame are refused by name; a retry is taken once', {skip: !engine}, async () => {
  const s = createSession(engine, {resident: true});
  try {
    await s.build.begin();
    const bad = await s.build.appendColumns({seq: 0, columns: {nodeIds: ['a'], nodeKinds: ['k'], nodeLabels: ['A'], nodeParents: [null]}});
    assert.equal(bad.ok, true);
    const retry = await s.build.appendColumns({seq: 0, columns: {nodeIds: ['a'], nodeKinds: ['k'], nodeLabels: ['A'], nodeParents: [null]}});
    assert.equal(retry.build.duplicate, true);
    const json = await s.build.append({seq: 1, columns: {nodeIds: ['b'], nodeKinds: []}});
    assert.match(json.error, /Column length mismatch: column nodeKinds has 0 entries, nodeIds has 1/);
    const damaged = await s.build.append({seq: 1, bytes: true});
    assert.equal(damaged.ok, false);
  } finally { await s.close(); }
});

test('a string with a lone surrogate is refused by column and row, a pair is taken', () => {
  const base = {nodeIds: ['a', 'b\ud800'], nodeKinds: ['k', 'k'], nodeLabels: ['', ''], nodeParents: [null, null]};
  assert.throws(() => encodeColumnBatch(base), /column nodeIds row 1: .*lone surrogate/);
  assert.throws(() => encodeColumnBatch({...base, nodeIds: ['a', 'b'], nodeLabels: ['\udc00', '']}), /column nodeLabels row 0/);
  assert.ok(encodeColumnBatch({...base, nodeIds: ['a', '\u{1f600}']}).length > 32);
});

test('a weight of 4294967295 is refused by the encoder and by the JSON columns', {skip: !engine}, async () => {
  const columns = {nodeIds: ['a'], nodeKinds: ['k'], nodeLabels: [''], nodeParents: [null], edgeIds: ['e'], edgeKinds: ['k'], edgeSources: ['a'], edgeTargets: ['a'], edgeWeights: [4294967295]};
  assert.throws(() => encodeColumnBatch(columns), /below 4294967295/);
  const s = createSession(engine, {resident: true});
  try {
    await s.build.begin();
    assert.match((await s.build.append({seq: 0, columns})).error, /below 2\^32 - 1/);
  } finally { await s.close(); }
});
