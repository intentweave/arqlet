// Session recovery against the backend's session API (#250): the playground's server (`apps/playground/server.py`) with the
// native `layout-command --sessions` behind it and a byte limit that drops a session whenever another one runs, so every
// request to the other session finds its own gone. The answers are compared with the WASM engine's never-evicted session
// (native and WASM give identical answers). Skipped without the native binary (`cargo build -p arqlet-runtime --bin
// layout-command`; `ARQLET_LAYOUT_COMMAND` names another) or Python 3.
import {test, after} from 'node:test';
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {readFileSync, existsSync} from 'node:fs';
import {createServer} from 'node:net';
import {createSession, httpRun} from './session.js';
import {createEngine} from './wasm-client.js';
import {makeGraph, json, steps, runSteps} from './recovery-scenario.mjs';

const root = new URL('../../', import.meta.url);
const binary = process.env.ARQLET_LAYOUT_COMMAND
  ?? ['target/fast/layout-command', 'target/release/layout-command', 'target/debug/layout-command']
    .map(p => new URL(p, root).pathname).find(existsSync);
const shipped = new URL('./arqlet.wasm', import.meta.url);
const built = new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url);
const wasm = existsSync(shipped) ? shipped : built;
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;
const skip = !binary || !engine;

const freePort = () => new Promise(resolve => {
  const server = createServer().listen(0, '127.0.0.1', () => { const {port} = server.address(); server.close(() => resolve(port)); });
});

let child = null;
const children = [];
async function startBackend(env, port) {
  port ??= await freePort();
  child = spawn('python3', [new URL('apps/playground/server.py', root).pathname, '--port', String(port)],
    {env: {...process.env, ARQLET_LAYOUT_COMMAND: binary, ...env}, stdio: 'ignore'});
  const base = `http://127.0.0.1:${port}/api`;
  child.port = port;
  children.push(child);
  // The server answers once it listens.
  for (let i = 0; i < 100; i++) {
    try { await fetch(`http://127.0.0.1:${port}/`, {method: 'GET'}); return base; } catch { await new Promise(r => setTimeout(r, 100)); }
  }
  throw Error('The backend did not start');
}
after(() => { for (const c of children) c.kill(); });

test('against the backend: a session dropped for the byte limit between every two requests answers as a never-evicted one', {skip, timeout: 120000}, async () => {
  const baseline = await runSteps(createSession(engine, {recovery: true}));
  // A byte limit of 1: whenever another session runs, this one is dropped and answered as unknown.
  const base = await startBackend({ARQLET_SESSION_BYTES: '1'});
  const run = httpRun(base);
  const session = createSession(run, {recovery: {checkpoint: 'journal', maxJournal: 3}});
  const other = createSession(run, {recovery: true});
  await other.import(makeGraph(), {limit: 100});
  // Each step of `session` is followed by a request of `other`, which drops `session`'s backend session.
  const seen = [];
  for (const step of steps) {
    seen.push(json(await step(session)));
    // The session's own background work (a checkpoint queued behind the step) would run beside the other session's recovery
    // and drop its rebuilt session for the limit in the middle of the replay (#328): the test means one request at a time.
    await session.settled();
    const answer = await other.toggle('g0');
    assert.equal(answer.ok, true, `other: ${answer.error}`);
  }
  assert.deepEqual(seen, baseline);
  assert.ok(session.recovery.recoveries >= steps.length - 2, `recoveries: ${session.recovery.recoveries}`);
  assert.ok(other.recovery.recoveries >= steps.length - 2);
  assert.equal(session.recovery.failed, null);
});

test('against the backend: a restarted server (every session and key lost) is recovered from the client\'s checkpoint', {skip, timeout: 120000}, async () => {
  const play = async session => {
    await session.import(makeGraph(), {limit: 100});
    await session.collapse('g1');
    return session;
  };
  const reference = await play(createSession(engine));
  await reference.collapse('g2');
  const expected = json(await reference.exportSnapshot());
  const first = await startBackend({});
  const port = child.port;
  const session = await play(createSession(httpRun(first), {recovery: {checkpoint: 'manual'}}));
  assert.equal((await session.checkpoint()).lean, true);
  // Killed and started again on the same port: the new process has never heard of the session's key.
  const old = child;
  old.kill();
  await new Promise(resolve => old.once('exit', resolve));
  await startBackend({}, port);
  assert.equal((await session.collapse('g2')).ok, true);
  assert.equal(session.recovery.recoveries, 1);
  assert.equal(json(await session.exportSnapshot()), expected);
});
