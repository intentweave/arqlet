// Provisional (#614, ADR 0030 addendum, criteria 1, 2 and 4): requests and answers above V8's string limit (512 MiB) through the
// `Buffer` calls. Opt-in: `ARQLET_BIG_NODE_TESTS=1` (about 6 GiB of memory and a minute or more). The graph is generated here (labels
// of 1 MiB, so that no single JavaScript string passes the limit); nothing is written to disk. The comparison with the native binary
// needs `target/fast/layout-command` (`cargo build --profile fast -p arqlet-runtime --bin layout-command`).
import test from 'node:test';
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {existsSync} from 'node:fs';
import {join} from 'node:path';
import {createHash} from 'node:crypto';
import {loadEngine, nativeAvailable} from './index.js';

const LIMIT = 536870888;
const skip = !process.env.ARQLET_BIG_NODE_TESTS ? 'set ARQLET_BIG_NODE_TESTS=1' : !nativeAvailable() && 'no native module';
const sha = b => createHash('sha256').update(b).digest('hex');

function bigImport(minBytes) {
  const head = Buffer.from('{"op":"import","limit":1000,"scene":false,"layout":"defer","graph":{"nodes":[');
  const parts = [head];
  let size = head.length;
  let nodes = 0;
  const pad = 'p'.repeat(1 << 20);
  while (size < minBytes) {
    const piece = Buffer.from(`${nodes ? ',' : ''}{"id":"n${nodes}","kind":"fn","label":"n${nodes} ${pad}"}`);
    parts.push(piece);
    size += piece.length;
    nodes++;
  }
  parts.push(Buffer.from('],"edges":['));
  for (let i = 0; i + 1 < nodes; i++) parts.push(Buffer.from(`${i ? ',' : ''}{"id":"e${i}","kind":"calls","source":"n${i}","target":"n${i + 1}"}`));
  parts.push(Buffer.from(']}}'));
  return Buffer.concat(parts);
}

// The native binary's session process (`--sessions`: one JSON message per line): opens session 1 and runs the request on it.
const viaNativeBinary = (command, request) => new Promise((resolve, reject) => {
  const child = spawn(command, ['--sessions'], {stdio: ['pipe', 'pipe', 'inherit']});
  const out = [];
  child.stdout.on('data', c => out.push(c));
  child.on('error', reject);
  child.on('close', () => {
    // Two answer lines: the open, then the request's.
    const all = Buffer.concat(out);
    const cut = all.indexOf(10);
    resolve(all.subarray(cut + 1, all.length - 1));
  });
  child.stdin.write('{"session":"open"}\n{"session":1,"request":');
  child.stdin.write(request);
  child.stdin.end('}\n');
});

test('import, export and load above 512 MiB round-trip through bytes', {skip, timeout: 900000}, async () => {
  const run = await loadEngine({engine: 'native'});
  const request = bigImport(LIMIT + (8 << 20));
  assert.ok(request.length > LIMIT);
  // The string API cannot be called with it: the text is not constructible.
  assert.throws(() => request.toString('utf8'), {code: 'ERR_STRING_TOO_LONG'});

  const first = await run.openSession();
  const imported = await first.bytes(request);
  assert.equal(JSON.parse(imported).ok, true);

  // Criterion 2: the native binary answers the same bytes to the same request (when it is built).
  const command = join(import.meta.dirname, '../../target/fast/layout-command');
  // With ARQLET_BIG_NODE_TESTS=1 a missing binary fails the test instead of skipping criterion 2 silently.
  assert.ok(existsSync(command), `${command} is missing: cargo build --profile fast -p arqlet-runtime --bin layout-command`);
  const expected = await viaNativeBinary(command, request);
  assert.equal(sha(expected), sha(imported));

  // Criterion 1: export answers above the limit, load takes it, the second export is the first.
  const exported = await first.bytes(Buffer.from('{"op":"export"}'));
  assert.ok(exported.length > LIMIT, `export answer ${exported.length} bytes`);
  // Criterion 4: the string API refuses it clearly and the session is as it was.
  const refused = await first.run({op: 'export'});
  assert.equal(refused.error, 'tooLargeForString');
  const marker = Buffer.from('"snapshot":');
  const at = exported.indexOf(marker) + marker.length;
  const snapshot = exported.subarray(at, exported.length - 1);
  const loadRequest = Buffer.concat([Buffer.from('{"op":"load","snapshot":'), snapshot, Buffer.from('}')]);
  assert.ok(loadRequest.length > LIMIT);
  const second = await run.openSession();
  // The load's answer may itself be above the limit (it carries the view), so it is not parsed whole.
  const loaded = await second.bytes(loadRequest);
  assert.ok(loaded.subarray(0, 4096).includes('"ok":true') || loaded.includes('"ok":true'), 'load answered ok');
  assert.ok(!loaded.subarray(0, 4096).includes('"ok":false'));
  const again = await second.bytes(Buffer.from('{"op":"export"}'));
  // The snapshot is the same bytes; the fields beside it (`laidOut`, `layoutState`) say whether a layout was pending, which differs
  // between the imported session and the loaded one, as for the string API.
  const again_ = again.subarray(again.indexOf(marker) + marker.length);
  assert.equal(again_.length, snapshot.length + 1);
  assert.equal(sha(again_.subarray(0, snapshot.length)), sha(snapshot));
  await first.close();
  await second.close();
});
