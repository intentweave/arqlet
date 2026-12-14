// Provisional (#353): reads of one native session run at the same time and answer as one after the other; the calls keep
// their order against writes. Needs the native module (see index.test.mjs).
import test from 'node:test';
import assert from 'node:assert/strict';
import {loadNativeEngine, nativeAvailable, nativeLoadError} from './index.js';

const native = nativeAvailable();
if (!native && (process.env.CI || process.env.ARQLET_REQUIRE_NATIVE)) throw nativeLoadError();
const skip = native ? false : 'no native module';

function graph(n, seed = 1) {
  let s = seed;
  const next = () => (s = (s * 1103515245 + 12345) % 2147483648) / 2147483648;
  const nodes = Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'service', label: `Node ${i}`}));
  const edges = Array.from({length: Math.round(n * 1.5)}, (_, i) => ({
    id: `e${i}`, kind: 'calls', source: `n${Math.floor(next() * n)}`, target: `n${Math.floor(next() * n)}`,
  }));
  return {nodes, edges};
}

const reads = n => Array.from({length: 40}, (_, i) => {
  const a = `n${(i * 37 + 5) % n}`;
  return [
    {op: 'neighbourhood', nodeId: a, hops: 3},
    {op: 'details', nodeId: a},
    {op: 'find', query: `node ${i}`},
    {op: 'neighbourhood', nodeId: 'missing'},
  ];
}).flat();

test('reads in flight together answer as one after the other', {skip}, async () => {
  const engine = loadNativeEngine();
  const n = 3000;
  const import_ = {op: 'import', graph: graph(n), limit: 300};
  const one = await engine.openSession();
  const many = await engine.openSession();
  await one.run(import_);
  await many.run(import_);
  const requests = reads(n);
  const expected = [];
  for (const r of requests) expected.push(await one.text(JSON.stringify(r)));
  const got = await Promise.all(requests.map(r => many.text(JSON.stringify(r))));
  assert.deepEqual(got, expected);
});

test('a write waits for the reads before it, and the reads after it see it', {skip}, async () => {
  const engine = loadNativeEngine();
  const session = await engine.openSession();
  await session.run({op: 'import', graph: graph(500), limit: 200});
  const ask = {op: 'neighbourhood', nodeId: 'n1', hops: 1};
  const before = await session.text(JSON.stringify(ask));
  const patch = {op: 'patch', scene: false, patch: {nodes: [{id: 'extra', kind: 'service', label: 'Extra'}], edges: [{id: 'ex', kind: 'calls', source: 'n1', target: 'extra'}]}};
  const early = Array.from({length: 20}, () => session.text(JSON.stringify(ask)));
  const written = session.run(patch);
  const late = Array.from({length: 20}, () => session.text(JSON.stringify(ask)));
  const [e, w, l] = [await Promise.all(early), await written, await Promise.all(late)];
  assert.ok(w.ok);
  assert.ok(e.every(a => a === before));
  assert.ok(l.every(a => a !== before && a === l[0]));
  assert.ok(JSON.parse(l[0]).nodes.includes('extra'));
});

// Provisional (#353): the budget of a read, and cancel with an AbortSignal.
const withQuery = async session => (await session.run({op: 'query', query: 'MATCH (n) RETURN n LIMIT 1'})).ok;
const SLOW = {op: 'query', query: 'MATCH (a)-[*1..8]-(b) RETURN count(b) AS n', maxSteps: 4_000_000_000, maxRows: 1_000_000_000};

test('maxSteps and overBudget bound neighbourhood, find and details', {skip}, async () => {
  const engine = loadNativeEngine();
  const session = await engine.openSession();
  await session.run({op: 'import', graph: graph(2000), limit: 500});
  const full = await session.run({op: 'neighbourhood', nodeId: 'n1', hops: 6});
  assert.equal(full.truncated, undefined);
  const cut = await session.run({op: 'neighbourhood', nodeId: 'n1', hops: 6, maxSteps: 12, overBudget: 'answer'});
  assert.equal(cut.truncated, true);
  assert.ok(cut.nodes.length < full.nodes.length);
  assert.deepEqual(await session.run({op: 'neighbourhood', nodeId: 'n1', hops: 6, maxSteps: 12, overBudget: 'answer'}), cut);
  const refused = await session.run({op: 'neighbourhood', nodeId: 'n1', hops: 6, maxSteps: 12});
  assert.match(refused.error, /^Neighbourhood stopped after \d+ steps \(the work budget is 12\)$/);
  const found = await session.run({op: 'find', query: 'node', maxSteps: 50, overBudget: 'answer', limit: 1000});
  assert.equal(found.truncated, true);
  assert.ok(found.total <= 50);
  const details = await session.run({op: 'details', nodeId: 'n1', maxSteps: 0, overBudget: 'answer'});
  assert.equal(details.ok, true);
});

test('maxSteps and overBudget bound trace, and a signal cancels it', {skip}, async () => {
  const engine = loadNativeEngine();
  const session = await engine.openSession();
  await session.run({op: 'import', graph: graph(2000), limit: 500});
  const ask = {op: 'trace', from: 'n1', to: 'n300', mode: 'all'};
  const full = await session.run(ask);
  assert.equal(full.ok, true);
  assert.equal(full.truncated, undefined);
  const cut = await session.run({...ask, maxSteps: 3, overBudget: 'answer'});
  assert.equal(cut.truncated, true);
  assert.equal(cut.found, false);
  assert.deepEqual(await session.run({...ask, maxSteps: 3, overBudget: 'answer'}), cut);
  const refused = await session.run({...ask, maxSteps: 3});
  assert.match(refused.error, /^Trace stopped after \d+ steps \(the work budget is 3\)$/);
  const roomy = await session.run({...ask, maxSteps: 1e9, overBudget: 'answer'});
  assert.equal(roomy.truncated, false);
  assert.deepEqual({...roomy, truncated: undefined}, {...full, truncated: undefined});
  assert.deepEqual(await session.run(ask, {signal: AbortSignal.abort()}), {ok: false, cancelled: true, error: 'cancelled'});
});

test('a signal aborted before the call, or while it waits behind a write, answers cancelled without running it', {skip}, async () => {
  const engine = loadNativeEngine();
  const session = await engine.openSession();
  await session.run({op: 'import', graph: graph(500), limit: 200});
  const ask = {op: 'neighbourhood', nodeId: 'n1', hops: 1};
  const before = await session.text(JSON.stringify(ask));
  const gone = AbortSignal.abort();
  assert.deepEqual(await session.run(ask, {signal: gone}), {ok: false, cancelled: true, error: 'cancelled'});
  assert.equal(await session.text(JSON.stringify(ask), {signal: gone}), '{"cancelled":true,"error":"cancelled","ok":false}');
  // Behind a write: the abort answers at once, and the order of the other calls is kept.
  const controller = new AbortController();
  const patch = {op: 'patch', scene: false, patch: {nodes: [{id: 'extra', kind: 'service', label: 'Extra'}], edges: [{id: 'ex', kind: 'calls', source: 'n1', target: 'extra'}]}};
  const written = session.run(patch);
  const waiting = session.run(ask, {signal: controller.signal});
  controller.abort();
  assert.equal((await waiting).cancelled, true);
  assert.ok((await written).ok);
  const after = await session.text(JSON.stringify(ask));
  assert.notEqual(after, before);
  assert.ok(JSON.parse(after).nodes.includes('extra'));
});

test('a read running on the pool stops when its signal is aborted, and the session is as it was', {skip}, async t => {
  const engine = loadNativeEngine();
  const session = await engine.openSession();
  await session.run({op: 'import', graph: graph(3000), limit: 500});
  if (!await withQuery(session)) { t.skip('the module was built without the feature query'); return; }
  const quick = {op: 'query', query: 'MATCH (n) RETURN count(n) AS n'};
  const before = await session.text(JSON.stringify(quick));
  const controller = new AbortController();
  const started = performance.now();
  const slow = session.run(SLOW, {signal: controller.signal});
  setTimeout(() => controller.abort(), 30);
  const answer = await slow;
  const took = performance.now() - started;
  assert.deepEqual(answer, {ok: false, cancelled: true, error: 'cancelled'});
  // Not a measurement: only that it did not run the query to its end (which takes far longer at this size).
  assert.ok(took < 3000, `took ${took} ms`);
  assert.equal(await session.text(JSON.stringify(quick)), before);
  // Reads of the same session beside a cancelled one are not affected by it.
  const other = new AbortController();
  const [a, b] = await Promise.all([session.run(SLOW, {signal: other.signal}), session.run(quick)]);
  other.abort();
  assert.equal(b.ok, true);
  assert.ok(a.cancelled === undefined || a.cancelled === true);
});

test('cold reads in flight together after a change answer as one after the other and take no exclusive way (#491)', {skip}, async () => {
  const engine = loadNativeEngine();
  const n = 3000;
  const session = await engine.openSession();
  const serial = await engine.openSession();
  const import_ = {op: 'import', graph: graph(n), limit: 300};
  await session.run(import_);
  await serial.run(import_);
  const patch = {op: 'patch', scene: false, patch: {nodes: [{id: 'extra', kind: 'service', label: 'Extra'}], edges: [{id: 'ex', kind: 'calls', source: 'n1', target: 'extra'}]}};
  await session.run(patch);
  await serial.run(patch);
  const requests = [
    ...reads(n).slice(0, 40),
    {op: 'query', query: "MATCH (a {id: 'n1'})-[:calls*1..4]->(b) RETURN count(DISTINCT b) AS c"},
    {op: 'query', query: 'MATCH (n) RETURN count(n) AS c'},
  ];
  // The counter is the engine's, so the serial session's reads are in it too: note which request moved it, so that a failure
  // says whether it was a read of the serial run or one of the reads in flight together (and which).
  const expected = [];
  const moved = [];
  let seen = engine.exclusiveReads();
  for (const [i, r] of requests.entries()) {
    expected.push(await serial.text(JSON.stringify(r)));
    const now = engine.exclusiveReads();
    if (now !== seen) moved.push(`serial #${i} ${JSON.stringify(r)}`);
    seen = now;
  }
  const before = engine.exclusiveReads();
  // The first reads after the change find the structures missing; all are sent at once.
  const got = await Promise.all(requests.map(r => session.text(JSON.stringify(r))));
  assert.deepEqual(got, expected);
  const after = engine.exclusiveReads();
  assert.equal(after, before, `${after - before} of the reads in flight together took the exclusive way; before them: ${moved.join('; ') || 'none'}`);
});

test('a request that is long in bytes but short in characters is not taken for a short read', {skip}, async () => {
  const engine = loadNativeEngine();
  const session = await engine.openSession();
  await session.run({op: 'import', graph: graph(100), limit: 100});
  // 17000 characters of 4 bytes: 34000 UTF-16 units, 68000 bytes (past the engine's limit for a shared read).
  const query = '😀'.repeat(17000);
  const answer = await session.run({op: 'find', query});
  assert.equal(answer.ok, true);
  assert.equal(answer.total, 0);
});

// Provisional (#553): reads run on the engine's own read threads, not libuv's pool of four: more slow reads of one session
// than the pool has threads leave a short read of that session free to answer at once.
test('a short read answers while more slow reads than libuv has threads run on the same session (#553)', {skip}, async t => {
  const engine = loadNativeEngine();
  const session = await engine.openSession();
  await session.run({op: 'import', graph: graph(3000), limit: 500});
  if (!await withQuery(session)) { t.skip('the module was built without the feature query'); return; }
  const quick = {op: 'query', query: 'MATCH (n) RETURN count(n) AS n'};
  const alone = await session.text(JSON.stringify(quick));
  const controller = new AbortController();
  let slowSettled = 0;
  const slows = Array.from({length: 8}, () => session.run(SLOW, {signal: controller.signal}).finally(() => { slowSettled++; }));
  await new Promise(r => setTimeout(r, 50));
  const started = performance.now();
  const beside = await session.text(JSON.stringify(quick));
  const took = performance.now() - started;
  // The slow reads were still running when the short one answered (with libuv's pool it waited for one of them), with its answer.
  assert.equal(slowSettled, 0);
  assert.equal(beside, alone);
  assert.ok(JSON.parse(beside).ok);
  assert.ok(took < 5000, `took ${took} ms`);
  controller.abort();
  const answers = await Promise.all(slows);
  assert.ok(answers.every(a => a.cancelled === true));
  assert.equal(await session.text(JSON.stringify(quick)), alone);
});

// Provisional (#553): a read that needs no drawing answers shared while the first layout of an import is deferred (`layout:
// 'defer'`); it used to take the exclusive way, so a short read waited for a slow one even on a single slow read.
test('a short read answers beside one slow read of a session whose first layout is deferred (#553)', {skip}, async t => {
  const engine = loadNativeEngine();
  const session = await engine.openSession();
  const imported = await session.run({op: 'import', graph: graph(3000), limit: 500, layout: 'defer'});
  assert.equal(imported.layoutPending, true);
  if (!await withQuery(session)) { t.skip('the module was built without the feature query'); return; }
  const quick = {op: 'query', query: 'MATCH (n) RETURN count(n) AS n'};
  const alone = await session.text(JSON.stringify(quick));
  const controller = new AbortController();
  let settled = false;
  const slow = session.run(SLOW, {signal: controller.signal}).finally(() => { settled = true; });
  await new Promise(r => setTimeout(r, 50));
  const beside = await session.text(JSON.stringify(quick));
  assert.equal(settled, false);
  assert.equal(beside, alone);
  // A node's neighbourhood and details are read from the placeholder too, and the layout stays pending.
  const near = await session.run({op: 'neighbourhood', nodeId: 'n1', hops: 2});
  assert.equal(near.ok, true);
  assert.equal(settled, false);
  controller.abort();
  assert.equal((await slow).cancelled, true);
  assert.equal((await session.run({op: 'details', nodeId: 'n1'})).layoutPending, true);
});

// Provisional (#767): the rows and the content are reads too: they run beside the other reads, each against the revision it was sent at,
// and a write sent after them does not change what they answer.
test('rows, content and queries in flight with a write answer as serial reads at their revision (#767)', {skip}, async () => {
  const engine = loadNativeEngine();
  const n = 1500;
  const open = async () => {
    const session = await engine.openSession();
    await session.run({op: 'import', graph: graph(n), limit: 10000, scene: false});
    await session.run({op: 'payload', set: {nodes: {n1: {owner: 'Ada'}, n2: {owner: 'Bob'}}}});
    return session;
  };
  const serial = await open();
  const reads = [
    {op: 'exportRows', limit: 50},
    {op: 'exportRows', limit: 100000},
    {op: 'diffRows', limit: 80},
    {op: 'content'},
    {op: 'exportRows', expectedRevision: 0},
  ];
  if (await withQuery(serial)) reads.push({op: 'query', query: 'MATCH (a {id: "n1"})-[:calls*1..3]->(b) RETURN count(DISTINCT b) AS c'});
  const texts = reads.map(r => JSON.stringify(r));
  const write = {op: 'patch', scene: false, layout: 'defer', patch: {nodes: [{id: 'extra', kind: 'service', label: 'Extra'}], edges: [{id: 'ex', kind: 'calls', source: 'n1', target: 'extra'}]}};
  const expected = {before: [], after: []};
  for (const r of texts) expected.before.push(await serial.text(r));
  assert.ok((await serial.run(write)).ok);
  for (const r of texts) expected.after.push(await serial.text(r));
  assert.notDeepEqual(expected.after, expected.before);

  const session = await open();
  const exclusive = engine.exclusiveReads();
  const early = texts.flatMap(r => [session.text(r), session.text(r), session.text(r)]);
  const written = session.run(write);
  const late = texts.flatMap(r => [session.text(r), session.text(r)]);
  const [e, w, l] = [await Promise.all(early), await written, await Promise.all(late)];
  assert.ok(w.ok);
  // Every read sent before the write answers at the revision it was sent at, every read sent after it at the next one.
  assert.deepEqual(e, texts.flatMap((_, i) => Array(3).fill(expected.before[i])));
  assert.deepEqual(l, texts.flatMap((_, i) => Array(2).fill(expected.after[i])));
  assert.equal(engine.exclusiveReads(), exclusive, 'no read took the exclusive way');
  // A refusal is explicit: the cursor of the older revision is stale now.
  const page = JSON.parse(expected.before[0]);
  const stale = JSON.parse(await session.text(JSON.stringify({op: 'exportRows', limit: 50, cursor: page.next})));
  assert.equal(stale.ok, false);
  assert.match(stale.error, /^Stale cursor/);
});

// Provisional (#767): while a build is open every read is refused, as the exclusive way refuses it; a shared read must not answer
// from the committed revision.
test('an open build refuses the rows, the content and the queries of the shared reads (#767)', {skip}, async () => {
  const engine = loadNativeEngine();
  const session = await engine.openSession();
  await session.run({op: 'import', graph: graph(200), limit: 100, scene: false});
  const reads = [{op: 'exportRows', limit: 5}, {op: 'diffRows'}, {op: 'content'}];
  if (await withQuery(session)) reads.push({op: 'query', query: 'MATCH (n) RETURN count(n) AS c'});
  const texts = reads.map(r => JSON.stringify(r));
  const plain = await Promise.all(texts.map(t => session.text(t)));
  assert.ok(plain.every(a => JSON.parse(a).ok === true));
  const opened = await session.run({op: 'build', action: 'begin'});
  assert.ok(opened.ok);
  for (const a of await Promise.all(texts.map(t => session.text(t)))) {
    assert.equal(JSON.parse(a).ok, false);
    assert.match(JSON.parse(a).error, /^A build is open/);
  }
  assert.ok((await session.run({op: 'build', action: 'abort', buildId: opened.build.buildId})).ok);
  assert.deepEqual(await Promise.all(texts.map(t => session.text(t))), plain);
});
