// Acceptance 3 of #837 (ADR 0042 section 5, #607; provisional): two PROCESSES write one database file through the reference writer.
// The expected answers do not come from the writer: the number of commits each process made and the counter they all incremented
// (a lost update would leave it short), the rows the processes created (counted by hand), and the revision (one per commit).
//   node --test examples/e2e-store/concurrent.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import {join} from 'node:path';
import {GraphStore} from './store.mjs';
import {createWriter} from './writes.mjs';

const worker = join(import.meta.dirname, 'concurrent-worker.mjs');
const tmp = join(import.meta.dirname, '../../target/e2e-store-concurrent');
mkdirSync(tmp, {recursive: true});

// The children alive: a failing test must not leave them running.
const children = new Set();
const kill = () => { for (const child of children) child.kill(); children.clear(); };

// Starts a worker. With `barrier`, the worker says it is ready and waits for `go()`, so that several begin together.
const start = (file, name, mode, arg, barrier = false) => {
  const child = spawn(process.execPath, [worker, file, name, mode, String(arg), barrier ? 'ipc' : ''], {stdio: ['ignore', 'pipe', 'inherit', 'ipc']});
  children.add(child);
  let out = '';
  child.stdout.on('data', d => { out += d; });
  const ready = barrier ? new Promise((resolve, reject) => { child.once('message', resolve); child.once('close', () => reject(Error(`${name} ended before it was ready`))); }) : Promise.resolve();
  const done = new Promise((resolve, reject) => {
    child.on('error', reject);
    child.on('close', code => { children.delete(child); code === 0 ? resolve(JSON.parse(out)) : reject(Error(`${name} exited with ${code}`)); });
  });
  return {ready, done, go: () => child.send('go')};
};
const run = (file, name, mode, arg) => start(file, name, mode, arg).done;

function fresh() {
  const dir = mkdtempSync(join(tmp, 'db-'));
  const file = join(dir, 'graph.sqlite');
  const store = new GraphStore(file, {timeout: 30000}).load({
    nodes: [{id: 'ctr', kind: 'counter', label: 'counter', count: 0}],
    edges: [],
  });
  return {dir, file, store};
}

const limit = {timeout: 120000};
test.afterEach(kill);

test('two processes with the same expectedRevision: exactly one commits, the other is a conflict, and nothing is lost', limit, async () => {
  const {dir, file, store} = fresh();
  try {
    const base = store.revision();
    const [a, b] = await Promise.all([run(file, 'a', 'once', base), run(file, 'b', 'once', base)]);
    const answers = [a.answers[0], b.answers[0]];
    assert.equal(answers.filter(x => x.ok).length, 1, JSON.stringify(answers));
    const loser = answers.find(x => !x.ok);
    assert.deepEqual([loser.reason, loser.current], ['conflict', base + 1]);
    assert.equal(store.revision(), base + 1);
    // Only the winner's node is there; the loser wrote nothing.
    const ids = store.db.prepare("SELECT id FROM entities WHERE id LIKE 'n-%'").all().map(r => r.id);
    assert.deepEqual(ids, [a.answers[0].ok ? 'n-a' : 'n-b']);
    // The loser reads again and commits at the new revision.
    const retry = createWriter(store).commit({patch: {nodes: [{id: 'n-late', kind: 'fn', label: 'late'}]}}, {expectedRevision: store.revision(), requestId: 'late'});
    assert.deepEqual(retry, {ok: true, revision: base + 2});
  } finally { store.close(); rmSync(dir, {recursive: true, force: true}); }
});

test('two processes race on a counter: every commit is one revision, none is lost, conflicts are retried', limit, async () => {
  const {dir, file, store} = fresh();
  try {
    const N = 100;
    const base = store.revision();
    // Both processes are up and ready before either begins: then the parent lets them go.
    const workers = ['a', 'b'].map(name => start(file, name, 'race', N, true));
    await Promise.all(workers.map(w => w.ready));
    workers.forEach(w => w.go());
    const [a, b] = await Promise.all(workers.map(w => w.done));
    assert.deepEqual([a.committed, b.committed], [N, N]);
    // No lost update: each commit read the count at its revision and wrote count + 1, so the counter is the number of commits, whatever the interleaving.
    const props = JSON.parse(store.db.prepare("SELECT properties FROM entities WHERE id = 'ctr'").get().properties);
    assert.equal(props.count, 2 * N);
    assert.equal(store.revision(), base + 2 * N, 'one revision per commit, for both processes');
    // The rows the processes made, by hand: 2N nodes and 2N edges, each process's own.
    const nodes = store.db.prepare("SELECT id FROM entities WHERE id LIKE 'n-%'").all().map(r => r.id).sort();
    const expected = ['a', 'b'].flatMap(w => Array.from({length: N}, (_, i) => `n-${w}-${i}`)).sort();
    assert.deepEqual(nodes, expected);
    assert.equal(store.db.prepare('SELECT COUNT(*) AS n FROM relationships').get().n, 2 * N);
    // The feed holds every commit once, in revision order, with the request id of the process that wrote it, and its own order within a process.
    const feed = createWriter(store).changesSince(base, {limit: 1000});
    assert.equal(feed.resync, undefined);
    assert.deepEqual(feed.changes.map(c => c.revision), Array.from({length: 2 * N}, (_, i) => base + i + 1));
    for (const w of ['a', 'b']) assert.deepEqual(feed.changes.filter(c => c.origin.startsWith(`${w}-`)).map(c => c.origin), Array.from({length: N}, (_, i) => `${w}-${i}`));
    // The counter values in the log are 1..2N in revision order: each commit saw the one before it.
    assert.deepEqual(feed.changes.map(c => c.change.payload.set.nodes.ctr.count), Array.from({length: 2 * N}, (_, i) => i + 1));
    // The processes overlapped (both started at the same instant and think between reading and committing), so conflicts were detected and retried.
    // The invariants above hold for any interleaving; that conflicts happened is what makes them a test of the protocol.
    assert.ok(a.conflicts + b.conflicts > 0, 'the processes did not overlap');
    console.log(`  conflicts: a ${a.conflicts}, b ${b.conflicts}`);
  } finally { store.close(); rmSync(dir, {recursive: true, force: true}); }
});
