// The batch writer through the session (#497): begin, writes, commit, abort; a stale commit is refused; the journal records a
// commit as one change, so a session evicted after it recovers to the same state; a batch open at an eviction is reported lost.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createSession} from './session.js';
import {createEngine} from './wasm-client.js';
import {makeGraph, json} from './recovery-scenario.mjs';

const shipped = new URL('./arqlet.wasm', import.meta.url);
const built = new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url);
const wasm = existsSync(shipped) ? shipped : built;
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;
const skip = !engine;

// The WASM engine whose sessions can be ended, as in the recovery tests; it also records the requests the sessions got.
function evictable() {
  const handles = [];
  const wrapped = request => engine(request);
  wrapped.requests = [];
  wrapped.openSession = () => {
    const inner = engine.openSession();
    const handle = {
      run: request => { wrapped.requests.push(request); return inner.run(request); },
      close: () => inner.close(),
      columns: inner.columns,
    };
    handles.push(handle);
    return handle;
  };
  wrapped.evict = () => { for (const h of handles) h.close(); };
  return wrapped;
}

const edits = [
  {patch: {nodes: [{id: 'b1', kind: 'symbol', label: 'B1', parentId: 'g0'}], edges: [{id: 'be1', kind: 'calls', source: 'b1', target: 'g0n1'}]},
    payload: {nodes: {b1: {owner: 'x', n: 1}}}},
  {patch: {changeNodes: [{id: 'g2n2', label: 'Renamed'}]}, payload: {nodes: {g0n0: {owner: 'a'}}, edges: {x1: {w: 3}}}},
  {patch: {removeEdges: ['x3']}, payload: {nodes: {b1: {n: 2}}}},
];

async function commitBatch(session) {
  assert.equal((await session.batch.begin()).ok, true);
  for (const e of edits) {
    const w = await session.batch.write(e);
    assert.equal(w.ok, true, w.error);
  }
  return session.batch.commit();
}

async function observe(session) {
  return json([await session.content(), (await session.exportSnapshot()), await session.scene(), await session.find('Renamed')]);
}

test('a batch commits its writes as one revision and answers the net change', {skip}, async () => {
  const session = createSession(engine);
  await session.import(makeGraph(), {limit: 100});
  const before = session.snapshot.revision;
  const begun = await session.batch.begin();
  assert.equal(begun.batch.open, true);
  assert.equal(begun.batch.startRevision, before);
  assert.equal((await session.batch.write(edits[0])).batch.writes, 1);
  assert.equal(session.snapshot.revision, before, 'nothing is applied before the commit');
  await session.batch.write(edits[1]);
  const done = await session.batch.commit();
  assert.equal(done.ok, true, done.error);
  assert.equal(done.batch.committed, true);
  assert.equal(done.batch.writes, 2);
  assert.equal(done.batch.net.counts.nodesCreated, 1);
  assert.equal(done.snapshot.revision, before + 1, 'one revision for all writes');
  assert.equal(session.snapshot.revision, before + 1);
  assert.equal(done.batch.replay, undefined, 'the journal entry is not part of the answer');
  const details = await session.details({nodeId: 'b1'});
  assert.equal(details.node.properties.owner, 'x');
});

test('an aborted batch leaves the session as it was; a second begin is refused; no batch open is refused', {skip}, async () => {
  const session = createSession(engine);
  await session.import(makeGraph(), {limit: 100});
  const was = await observe(session);
  await session.batch.begin();
  assert.equal((await session.batch.begin()).ok, false, 'one batch at a time');
  await session.batch.write(edits[0]);
  const aborted = await session.batch.abort();
  assert.equal(aborted.batch.aborted, true);
  assert.equal(await observe(session), was);
  assert.equal((await session.batch.commit()).ok, false);
  assert.equal((await session.batch.write(edits[0])).ok, false);
});

test('a commit against another revision is refused as stale and the batch stays open', async () => {
  const seen = [];
  const run = async request => {
    seen.push(request);
    if (request.op === 'import') return {ok: true, snapshot: {revision: 0, layoutVersion: 0, collapsedIds: []}};
    if (request.action === 'commit') return {ok: false, error: 'Stale batch: begun at revision 0 (content 0), the session is at revision 1 (content 0)'};
    return {ok: true, batch: {open: true}};
  };
  run.openSession = () => ({run: (request, ...rest) => run(request, ...rest), close() {}, columns() { return null; }});
  const session = createSession(run);
  await session.import({nodes: [], edges: []});
  await session.batch.begin();
  const answer = await session.batch.commit();
  assert.equal(answer.ok, false);
  assert.equal(answer.stale, true);
  assert.deepEqual(seen.filter(r => r.op === 'batch').map(r => r.action), ['begin', 'commit']);
  assert.equal(seen.find(r => r.action === 'begin').expectedRevision, 0, 'begins at the revision the session holds');
});

test('a begin at an old revision is refused', {skip}, async () => {
  const session = createSession(engine);
  await session.import(makeGraph(), {limit: 100});
  const answer = await session.batch.begin({expectedRevision: session.snapshot.revision + 5});
  assert.equal(answer.ok, false);
  assert.equal(answer.stale, true, answer.error);
  assert.equal((await session.batch.begin()).ok, true, 'the refused begin opened nothing');
});

test('a batch limit refuses a write and leaves the batch open (#509)', {skip}, async () => {
  const session = createSession(engine);
  await session.import(makeGraph(), {limit: 100});
  assert.equal((await session.batch.begin({maxWrites: 1})).batch.maxWrites, 1);
  const node = id => ({patch: {nodes: [{id, kind: 'fn', label: id}]}});
  assert.equal((await session.batch.write(node('lim1'))).ok, true);
  const refused = await session.batch.write(node('lim2'));
  assert.equal(refused.ok, false);
  assert.equal(refused.error, 'batchTooLarge');
  assert.equal(refused.limit, 'maxWrites');
  const done = await session.batch.commit({scene: false});
  assert.equal(done.ok, true);
  assert.equal(done.batch.writes, 1);
});

test('the journal holds a commit as one change; an evicted session recovers to the state of one that was not', {skip}, async () => {
  const run = async session => {
    await session.import(makeGraph(), {limit: 100});
    await session.collapse('g1');
    await commitBatch(session);
    await session.batch.properties({nodes: {g0n3: {tag: 'p'}}});
    return session;
  };
  const plain = await run(createSession(evictable()));
  const eng = evictable();
  const session = await run(createSession(eng, {recovery: {checkpoint: 'journal', maxJournal: 50}}));
  const journal = session.recovery.journal;
  // import is the base; collapse, the commit and properties are the entries (not begin, writes or abort).
  assert.equal(journal, 3, 'one entry per commit');
  const sent = eng.requests.length;
  eng.evict();
  const recovered = await observe(session);
  assert.equal(session.recovery.recoveries, 1);
  assert.equal(recovered, await observe(plain));
  assert.equal(session.snapshot.revision, plain.snapshot.revision);
  // The replayed requests are changes, never the writes.
  const replayed = eng.requests.slice(sent).filter(r => r.op === 'batch').map(r => r.action);
  assert.ok(!replayed.includes('write') && !replayed.includes('commit'), JSON.stringify(replayed));
  // A lean checkpoint after a commit holds the new source graph.
  const cp = await session.checkpoint();
  assert.equal(cp.ok, true);
  eng.evict();
  assert.equal(await observe(session), await observe(plain));
});

test('a batch open when the engine session is rebuilt is lost, with an explicit answer, and nothing of it is applied', {skip}, async () => {
  const eng = evictable();
  const session = createSession(eng, {recovery: {checkpoint: 'journal', maxJournal: 50}});
  await session.import(makeGraph(), {limit: 100});
  const was = await observe(session);
  await session.batch.begin();
  await session.batch.write(edits[0]);
  eng.evict();
  const answer = await session.batch.commit();
  assert.equal(answer.ok, false);
  assert.equal(answer.lost, true);
  assert.match(answer.error, /batch was lost/);
  assert.equal(await observe(session), was, 'nothing of the batch was applied');
  assert.equal((await session.batch.begin()).ok, true, 'a new batch can begin');
});

const strip = async s => json([(await s.content()).nodes, (await s.content()).edges, (await s.details({nodeId: 'b1'})).node,
  (await s.details({nodeId: 'g2n2'})).node.label]);

test('split: the commit is one change-log group that a second session (the browser) applies and ends up the same', {skip}, async () => {
  const primary = createSession(engine);
  await primary.import(makeGraph(), {limit: 100});
  const start = (await primary.content()).sequence;
  const done = await commitBatch(primary);
  assert.equal(done.sequence, start + 1, 'one change-log group for the three writes');
  const log = await primary.changesSince(start);
  assert.equal(log.changes.length, 1);
  const replica = createSession(engine);
  await replica.import(makeGraph(), {limit: 100});
  const {sequence, ...group} = log.changes[0];
  // The replica applies a group only at the sequence before it: a stale or out-of-order group is refused.
  const before = await strip(replica);
  const again = {...group, expectedSequence: sequence + 5};
  const early = await replica.change(again);
  assert.equal(early.ok, false, 'a group from the future is refused');
  assert.match(early.error, /Stale change/);
  assert.equal(await strip(replica), before, 'the replica is unchanged');
  assert.equal((await replica.change({...group, expectedSequence: sequence - 1})).ok, true);
  const twice = await replica.change({...group, expectedSequence: sequence - 1});
  assert.equal(twice.ok, false, 'the same group again is stale');
  assert.match(twice.error, /Stale change/);
  assert.equal(await strip(replica), await strip(primary));
  assert.equal(replica.snapshot.revision, primary.snapshot.revision);
});

test('a batch open when the engine session is gone, without recovery, is lost too', {skip}, async () => {
  const eng = evictable();
  const session = createSession(eng);
  await session.import(makeGraph(), {limit: 100});
  await session.batch.begin();
  await session.batch.write(edits[0]);
  eng.evict();
  const answer = await session.batch.commit();
  assert.equal(answer.ok, false);
  assert.equal(answer.lost, true);
  assert.equal((await session.batch.abort()).ok, false, 'nothing is open any more');
});

test('a batch needs a resident session', async () => {
  const session = createSession(async () => ({ok: true, snapshot: {revision: 0, layoutVersion: 0, collapsedIds: []}}));
  const answer = await session.batch.begin();
  assert.equal(answer.ok, false);
  assert.match(answer.error, /resident/);
});
