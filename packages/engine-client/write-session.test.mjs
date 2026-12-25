// Provisional (#252, ADR 0023 W1): the writer's acceptance, from the host's view. The expected records come from outside
// the writer: each version is computed with the stateless operations (`run`) from its predecessor's snapshot.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {createWriteSession} from './write-session.js';
import {chain, expecting, expectVersion, graph, groups, merged, opening, propertyGroups, views} from './write-session-scenario.mjs';

const shipped = new URL('./arqlet.wasm', import.meta.url);
const wasm = existsSync(shipped) ? shipped : new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url);
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;
if (!engine && process.env.CI) throw Error('needs the WASM engine');
const skip = engine ? false : 'needs the WASM engine';

// A store that keeps each version and its source graph as a host would (as text), and can be made to fail.
const memory = () => {
  const versions = [], sources = new Map();
  const store = async (version, {source}) => {
    if (store.fail) throw Error('disk full');
    sources.set(version.revision, JSON.stringify(await source()));
    versions.push(JSON.stringify(version));
  };
  return Object.assign(store, {
    versions, fail: false,
    last: () => JSON.parse(versions.at(-1)),
    source: revision => JSON.parse(sources.get(revision)),
  });
};

const written = async (store = memory(), upTo = groups.length, run = engine) => {
  const writer = createWriteSession(run, {views, store});
  const opened = await writer.open(graph, {revision: 0});
  assert.equal(opened.ok, true, opened.error);
  for (const group of groups.slice(0, upTo)) {
    const answer = await writer.apply(group);
    assert.equal(answer.ok, true, `${group.revision}: ${answer.error}`);
  }
  return {writer, store};
};

test('every stored version equals laying out each version from its predecessor’s snapshot, byte for byte', {skip}, async () => {
  const {writer, store} = await written();
  const expected = chain(engine);
  assert.equal(store.versions.length, groups.length + 1);
  for (const [i, text] of store.versions.entries()) {
    expectVersion(engine, JSON.parse(text), expected[i], store.source(i), `version ${i}`);
  }
  assert.equal(writer.revision, groups.length);
});

test('a reader has the drawing without a layout, and continues from any stored version', {skip}, async () => {
  const {store} = await written();
  const expected = chain(engine);
  for (const [i, text] of store.versions.slice(0, -1).entries()) {
    for (const [v, record] of JSON.parse(text).views.entries()) {
      // The drawing is in the record. `scene` of the loaded snapshot is the same picture, read and not laid out.
      const lean = record.snapshot.sourceGraph === null;
      const source = lean ? {source: store.source(i)} : {};
      const scene = engine({op: 'scene', snapshot: record.snapshot, ...source});
      assert.deepEqual(scene.scene, record.scene, `version ${i} view ${v}`);
      const next = engine({op: 'patch', ...expecting(record.snapshot), ...source, patch: groups[i].patch});
      assert.equal(next.ok, true, next.error);
      const drawn = engine({op: 'scene', snapshot: next.snapshot});
      assert.equal(JSON.stringify(drawn.scene), JSON.stringify(expected[i + 1][v].scene), `version ${i + 1} view ${v}`);
    }
  }
});

test('a refused group stores nothing and leaves the writer usable', {skip}, async () => {
  const {writer, store} = await written(memory(), 2);
  for (const patch of [{removeNodes: ['nope']}, {nodes: [{id: 'n0', kind: 'fn', label: 'again'}]}, {edges: [{id: 'e9', kind: 'calls', source: 'n1', target: 'gone'}]}]) {
    const answer = await writer.apply({revision: 99, baseRevision: 2, patch});
    assert.equal(answer.ok, false);
    assert.equal(answer.refused, true, answer.error);
  }
  assert.equal(store.versions.length, 3);
  const next = await writer.apply(groups[2]);
  assert.equal(next.ok, true, next.error);
  expectVersion(engine, store.last(), chain(engine)[3], store.source(3), 'after the refusals');
});

test('a group that a later view refuses changes none of the views', {skip}, async () => {
  // The second view's session refuses one group, as a view whose own options the group does not fit would.
  let opened = 0, refuse = false;
  const picky = Object.assign(request => engine(request), {openSession() {
    const session = engine.openSession(), mine = opened++;
    return {...session, run: request => (refuse && mine === 1 && request.op === 'patch' ? {ok: false, error: 'no'} : session.run(request))};
  }});
  const {writer, store} = await written(memory(), 2, picky);
  refuse = true;
  const answer = await writer.apply(groups[2]);
  assert.deepEqual([answer.ok, answer.refused, answer.view], [false, true, views[1].name]);
  assert.equal(store.versions.length, 3);
  refuse = false;
  for (const group of groups.slice(2)) assert.equal((await writer.apply(group)).ok, true);
  const expected = chain(engine);
  for (let i = 3; i <= groups.length; i++) expectVersion(engine, JSON.parse(store.versions[i]), expected[i], store.source(i), `version ${i}`);
});

test('a stale or out-of-order group is refused by name', {skip}, async () => {
  const {writer, store} = await written(memory(), 2);
  for (const group of [groups[0], groups[1], groups[3], {...groups[2], revision: 2}]) {
    const answer = await writer.apply(group);
    assert.deepEqual([answer.ok, answer.stale], [false, true], answer.error);
  }
  assert.equal(store.versions.length, 3);
  assert.equal((await writer.apply(groups[2])).ok, true);
});

test('a failing store leaves no version, and no later group passes it', {skip}, async () => {
  const {writer, store} = await written(memory(), 2);
  store.fail = true;
  const failed = await writer.apply(groups[2]);
  assert.deepEqual([failed.ok, failed.unstored, writer.revision], [false, true, 2]);
  assert.equal((await writer.apply(groups[3])).unstored, true);
  assert.equal((await writer.flush()).ok, false);
  assert.equal(store.versions.length, 3);
  store.fail = false;
  assert.equal((await writer.flush()).ok, true);
  assert.equal(writer.revision, 3);
  assert.equal((await writer.apply(groups[3])).ok, true);
  const expected = chain(engine);
  for (const i of [3, 4]) expectVersion(engine, JSON.parse(store.versions[i]), expected[i], store.source(i), `version ${i}`);
});

test('a writer restarted from its last stored version continues with identical results', {skip}, async () => {
  const whole = await written();
  for (const stop of [0, 3, 6]) {
    const {writer, store} = await written(memory(), stop);
    await writer.close();
    const next = createWriteSession(engine, {views, store});
    const resumed = await next.resume(store.last(), {source: store.source(stop)});
    assert.equal(resumed.ok, true, resumed.error);
    assert.equal(next.revision, stop);
    for (const group of groups.slice(stop)) assert.equal((await next.apply(group)).ok, true);
    assert.deepEqual(store.versions, whole.store.versions, `restart after ${stop}`);
  }
});

test('resume with another graph or other views is refused', {skip}, async () => {
  const {store} = await written(memory(), 3);
  const writer = createWriteSession(engine, {views, store});
  const wrong = await writer.resume(store.last(), {source: store.source(2)});
  assert.equal(wrong.ok, false);
  assert.match(wrong.error, /sourceDigest/);
  assert.equal((await writer.resume({...store.last(), views: []}, {source: store.source(3)})).ok, false);
  assert.equal((await writer.apply(groups[3])).ok, false);
});

// Properties (#1221).
const propertyStore = () => {
  const versions = [], sources = new Map(), contents = new Map();
  const store = async (version, {source, content}) => {
    sources.set(version.revision, JSON.stringify(await source()));
    contents.set(version.revision, JSON.stringify(await content()));
    versions.push(JSON.stringify(version));
  };
  return Object.assign(store, {
    versions,
    last: () => JSON.parse(versions.at(-1)),
    source: revision => JSON.parse(sources.get(revision)),
    content: revision => JSON.parse(contents.get(revision)),
  });
};

const withProperties = async (upTo = propertyGroups.length, run = engine) => {
  const store = propertyStore();
  const writer = createWriteSession(run, {views, store});
  const opened = await writer.open(graph, {revision: 0, payload: opening});
  assert.equal(opened.ok, true, opened.error);
  for (const group of propertyGroups.slice(0, upTo)) {
    const answer = await writer.apply(group);
    assert.equal(answer.ok, true, `${group.revision}: ${answer.error}`);
  }
  return {writer, store};
};

// Per revision, the content and the stateless views (each from its predecessor's snapshot; a group without a patch keeps them).
const expectedContent = () => propertyGroups.reduce((list, group) => [...list, merged(list.at(-1), group.payload)], [merged({nodes: {}, edges: {}}, opening)]);
const expectedViews = () => {
  const whole = chain(engine);
  let applied = 0;
  return [whole[0], ...propertyGroups.map(group => whole[group.patch ? ++applied : applied])];
};

test('a group carries properties: the store gets the change and the content of the version, the views are the stateless ones', {skip}, async () => {
  const {store} = await withProperties();
  const content = expectedContent(), drawn = expectedViews();
  assert.equal(store.versions.length, propertyGroups.length + 1);
  for (const [i, text] of store.versions.entries()) {
    const version = JSON.parse(text);
    expectVersion(engine, version, drawn[i], store.source(i), `version ${i}`);
    assert.deepEqual(version.payload, i ? propertyGroups[i - 1].payload : opening, `version ${i}: payload`);
    const {contentRevision, nodes, edges} = store.content(i);
    assert.deepEqual({nodes, edges}, content[i], `version ${i}: content`);
    assert.equal(version.contentRevision, contentRevision, `version ${i}: content revision`);
  }
});

test('a group of properties only reads and lays out no view', {skip}, async () => {
  const ops = [];
  const counted = Object.assign(request => engine(request), {openSession() {
    const session = engine.openSession();
    return {...session, run: request => (ops.push(request.op), session.run(request))};
  }});
  const {writer, store} = await withProperties(2, counted);
  ops.length = 0;
  assert.equal((await writer.apply(propertyGroups[2])).ok, true);
  // One change, and the reads the store asked for.
  assert.deepEqual(ops.filter(op => op !== 'export' && op !== 'content'), ['change']);
  assert.equal(ops.filter(op => op === 'export').length, 1, 'only source()');
  assert.equal(JSON.stringify(store.last().views), JSON.stringify(JSON.parse(store.versions.at(-2)).views));
});

test('refused properties store nothing and change neither the views nor the content', {skip}, async () => {
  const {writer, store} = await withProperties(2);
  const patch = {nodes: [{id: 'w', kind: 'fn', label: 'w', parentId: 'root'}]};
  const bad = [
    {payload: {set: {nodes: {x: {label: 'reserved'}}}}},
    {patch, payload: {set: {edges: {xy: {weight: 2}}}}},
    {patch, payload: {set: {nodes: {x: 'not a row'}}}},
    {patch: {removeNodes: ['nope']}, payload: {set: {nodes: {x: {rank: 9}}}}},
    {payload: {}},
  ];
  for (const group of bad) {
    const answer = await writer.apply({revision: 99, baseRevision: 2, ...group});
    assert.deepEqual([answer.ok, answer.refused], [false, true], `${JSON.stringify(group)}: ${answer.error}`);
  }
  const stale = await writer.apply({...propertyGroups[2], baseRevision: 1});
  assert.equal(stale.stale, true);
  assert.equal((await writer.apply({revision: 3, baseRevision: 2})).ok, false);
  assert.equal(store.versions.length, 3);
  for (const group of propertyGroups.slice(2)) assert.equal((await writer.apply(group)).ok, true);
  const last = propertyGroups.length;
  expectVersion(engine, store.last(), expectedViews()[last], store.source(last), 'after the refusals');
  const {nodes, edges} = store.content(last);
  assert.deepEqual({nodes, edges}, expectedContent()[last]);
});

test('a group with properties that a later view refuses changes none of the views and not the content', {skip}, async () => {
  let opened = 0, refuse = false;
  const picky = Object.assign(request => engine(request), {openSession() {
    const session = engine.openSession(), mine = opened++;
    return {...session, run: request => (refuse && mine === 1 && request.op === 'patch' ? {ok: false, error: 'no'} : session.run(request))};
  }});
  const {writer, store} = await withProperties(3, picky);
  refuse = true;
  const answer = await writer.apply(propertyGroups[3]);
  assert.deepEqual([answer.ok, answer.refused, answer.view], [false, true, views[1].name]);
  refuse = false;
  assert.equal((await writer.apply(propertyGroups[3])).ok, true);
  expectVersion(engine, store.last(), expectedViews()[4], store.source(4), 'after the refusal');
  const {nodes, edges} = store.content(4);
  assert.deepEqual({nodes, edges}, expectedContent()[4]);
});

test('a restarted writer goes on with the properties; without them or with others it is refused', {skip}, async () => {
  const whole = await withProperties();
  const {writer, store} = await withProperties(3);
  await writer.close();
  const next = createWriteSession(engine, {views, store});
  const source = store.source(3);
  const missing = await next.resume(store.last(), {source});
  assert.equal(missing.ok, false);
  assert.match(missing.error, /content/);
  assert.equal((await next.resume(store.last(), {source, content: store.content(2)})).ok, false);
  const resumed = await next.resume(store.last(), {source, content: store.content(3)});
  assert.equal(resumed.ok, true, resumed.error);
  for (const group of propertyGroups.slice(3)) assert.equal((await next.apply(group)).ok, true);
  assert.deepEqual(store.versions, whole.store.versions);
  assert.deepEqual(store.content(propertyGroups.length), whole.store.content(propertyGroups.length));
});
