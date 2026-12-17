// Provisional (ADR 0057, D1 and D4): held revisions through the session of the engine client, on the WASM engine. The expected
// answers are the serial reads taken at the revision (before the writes that follow) and the rows exported at it as a list base.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {createSession} from './session.js';
const wasm = new URL('./arqlet.wasm', import.meta.url);
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;
const graph = {
  nodes: Array.from({length: 6}, (_, i) => ({id: `n${i}`, kind: 'service', label: `N${i}`})),
  edges: Array.from({length: 5}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `n${i}`, target: `n${i + 1}`})),
};
const add = k => ({patch: {nodes: [{id: `x${k}`, kind: 'service', label: `X${k}`}], edges: [{id: `ex${k}`, kind: 'calls', source: 'n1', target: `x${k}`}]}, scene: false, layout: 'defer'});

async function opened() {
  const s = createSession(engine, {resident: true});
  await s.import(graph);
  return s;
}
const list = rows => ({hashVersion: 1, rows: rows.map(({kind, id, hash}) => ({kind, id, hash}))});

test('a hold answers as the serial read at its revision until it is released; without a budget it is refused', {skip: !engine}, async () => {
  const s = await opened();
  try {
    const refused = await s.hold();
    assert.equal(refused.error, 'overBudget');
    assert.ok((await s.holdBudget({count: 2})).ok);
    const serial = await s.exportRows({limit: 4});
    const held = await s.hold();
    assert.equal(held.ok, true);
    await s.change(add(1));
    await s.change(add(2));
    assert.notDeepEqual(await s.exportRows({limit: 4}), serial);
    assert.deepEqual(await s.exportRows({limit: 4, hold: held.hold}), serial);
    // a second hold fits, a third does not
    assert.equal((await s.hold()).ok, true);
    assert.equal((await s.hold()).error, 'overBudget');
    assert.deepEqual(await s.releaseHold(held.hold), {ok: true, released: true});
    const gone = await s.exportRows({hold: held.hold});
    assert.deepEqual([gone.ok, gone.error, gone.reason], [false, 'gone', 'released']);
    assert.equal((await s.memory()).holds.length, 1);
  } finally { await s.close(); }
});

test('a held base gives the diff of the rows exported at that revision', {skip: !engine}, async () => {
  const s = await opened();
  try {
    await s.holdBudget({count: 1});
    const rows = [];
    for (let page = await s.exportRows({limit: 3}); ; page = await s.exportRows({limit: 3, cursor: page.next})) {
      rows.push(...page.rows);
      if (!page.next) break;
    }
    const held = await s.hold();
    await s.change(add(1));
    await s.change({patch: {removeEdges: ['e4'], removeNodes: ['n5']}, scene: false, layout: 'defer'});
    const byList = await s.diffRows({base: list(rows)});
    const byHold = await s.diffRows({base: {hold: held.hold}});
    assert.ok(byList.rows.length >= 4);
    assert.deepEqual(byHold, byList);
    assert.deepEqual((await s.diffRows({base: {hold: held.hold}, limit: 2})).rows, byList.rows.slice(0, 2));
  } finally { await s.close(); }
});

test('a session that lost its engine answers a hold gone, never another revision', {skip: !engine}, async () => {
  const s = await opened();
  try {
    await s.holdBudget({count: 1});
    const {hold} = await s.hold();
    // the same graph imported again is another session as far as holds are concerned
    await s.import(graph);
    const gone = await s.exportRows({hold});
    assert.deepEqual([gone.error, gone.reason], ['gone', 'restarted']);
  } finally { await s.close(); }
});
