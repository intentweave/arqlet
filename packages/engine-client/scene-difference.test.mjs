// ADR 0023 D1: applying the difference to the earlier scene gives the later one, byte for byte.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {columnsOfScene} from './columns.js';
import {applySceneDifference} from './scene-difference.js';

const shipped = new URL('./arqlet.wasm', import.meta.url);
const built = new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url);
const wasm = existsSync(shipped) ? shipped : built;
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;
const graph = JSON.parse(readFileSync(new URL('../../examples/fixtures/small.json', import.meta.url), 'utf8'));

const EDITS = [
  {op: 'toggle', nodeId: 'root'},
  {op: 'toggle', nodeId: 'root'},
  {op: 'patch', patch: {nodes: [{id: 'z', kind: 'service', label: 'Zulu'}], edges: [{id: 'ez', kind: 'calls', source: 'z', target: 'a'}]}},
  {op: 'direction', nodeId: null, direction: 'tb'},
  {op: 'filter', hide: {nodes: ['z']}},
  {op: 'filter', hide: {}},
  {op: 'patch', patch: {removeNodes: ['z'], removeEdges: ['ez']}},
];

test('a session answers differences that give the later scene byte for byte', {skip: !engine}, () => {
  const opened = engine.openSession();
  const session = opened.run;
  try {
    assert.equal(session({op: 'import', graph, limit: 100, scene: false}).ok, true);
    let held = applySceneDifference(null, session({op: 'sceneDifference'}));
    assert.equal(JSON.stringify(held.scene), JSON.stringify(session({op: 'scene'}).scene));
    let differences = 0;
    for (const edit of EDITS) {
      const edited = session({...edit, scene: false});
      assert.equal(edited.ok, true, `${edit.op}: ${edited.error}`);
      const answer = session({op: 'sceneDifference', from: held.version});
      assert.equal(answer.ok, true, answer.error);
      assert.equal(answer.scene, undefined, 'a difference, not the whole scene');
      const before = JSON.stringify(held.scene);
      const next = applySceneDifference(held, answer);
      assert.equal(JSON.stringify(held.scene), before, 'the held scene is not changed in place');
      const whole = session({op: 'scene'}).scene;
      assert.equal(JSON.stringify(next.scene), JSON.stringify(whole), edit.op);
      // Columns are made of the applied scene: the same as of the whole one.
      assert.deepEqual(columnsOfScene(next.scene), columnsOfScene(whole));
      assert.equal(next.version.layoutVersion, whole.layoutVersion);
      assert.equal(next.version.revision, whole.revision);
      held = next;
      differences++;
    }
    assert.equal(differences, EDITS.length);
    const same = session({op: 'sceneDifference', from: held.version});
    assert.deepEqual(same.difference, {});
  } finally {opened.close();}
});

test('a difference for another version is refused, by the engine and by the client', {skip: !engine}, () => {
  const opened = engine.openSession();
  const session = opened.run;
  try {
    session({op: 'import', graph, limit: 100, scene: false});
    const first = applySceneDifference(null, session({op: 'sceneDifference'}));
    session({op: 'toggle', nodeId: 'root', scene: false});
    const answer = session({op: 'sceneDifference', from: first.version});
    const second = applySceneDifference(first, answer);
    // The same difference again: the client holds another version now.
    assert.throws(() => applySceneDifference(second, answer), /another version/);
    assert.throws(() => applySceneDifference(null, answer), /another version/);
    // A request from the old version (a lost answer) is refused and names what is held; asking without `from` recovers.
    for (const from of [first.version, {...second.version, digest: '0000000000000000'}]) {
      const refused = session({op: 'sceneDifference', from});
      assert.equal(refused.ok, false);
      assert.equal(refused.reason, 'otherVersion');
      assert.match(refused.error, /another version/);
      assert.deepEqual(refused.held, second.version);
      assert.throws(() => applySceneDifference(second, refused), /another version/);
    }
    assert.equal(JSON.stringify(applySceneDifference(second, session({op: 'sceneDifference'})).scene), JSON.stringify(second.scene));
    // Released: nothing to take a difference from.
    assert.equal(session({op: 'release', parts: ['sceneHeld']}).ok, true);
    assert.equal(session({op: 'sceneDifference', from: second.version}).reason, 'otherVersion');
  } finally {opened.close();}
});

test('without a session the difference is between the scenes of two snapshots', {skip: !engine}, () => {
  let snapshot = engine({op: 'import', graph, limit: 100}).snapshot;
  let held = applySceneDifference(null, engine({op: 'sceneDifference', snapshot}));
  for (const nodeId of ['root', 'root']) {
    const next = engine({op: 'toggle', snapshot, nodeId, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion}).snapshot;
    const answer = engine({op: 'sceneDifference', base: snapshot, snapshot: next, from: held.version});
    assert.equal(answer.ok, true, answer.error);
    held = applySceneDifference(held, answer);
    assert.equal(JSON.stringify(held.scene), JSON.stringify(engine({op: 'scene', snapshot: next}).scene));
    snapshot = next;
  }
  const refused = engine({op: 'sceneDifference', snapshot, from: held.version});
  assert.equal(refused.reason, 'otherVersion', 'no base, so no version to take a difference from');
});

test('a moved, a changed and an unkeyed list are applied', () => {
  const held = {version: {revision: 1, layoutVersion: 0, digest: 'a'}, scene: {nodes: [{id: 'a'}, {id: 'b'}, {id: 'c'}], revision: 1}};
  const next = applySceneDifference(held, {ok: true, from: held.version, to: {revision: 2, layoutVersion: 0, digest: 'b'},
    difference: {lists: {nodes: {removed: ['b'], added: [{id: 'd'}], changed: [{id: 'a', x: 1}], order: [[2, 1], 1, [0, 1]]}}, set: {revision: 2, junctions: []}}});
  assert.equal(JSON.stringify(next.scene), '{"junctions":[],"nodes":[{"id":"c"},{"id":"d"},{"id":"a","x":1}],"revision":2}');
});
