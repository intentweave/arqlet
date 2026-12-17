// Provisional (#931): the binary record between the crate (`arqlet`) and `@arqlet/node`. A record made by the crate loads in the Node
// package (native and WASM) and a record made by the package loads in the crate; the answers are the same. The Rust side is the
// example `crates/arqlet/examples/record_handoff.rs`, built with cargo (`ARQLET_RECORD_HANDOFF` names a built binary instead).
// A refused record names why: another engine version is `engineMismatch`, a newer format `unsupportedFormat`.
import test from 'node:test';
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createEngine} from '../engine-client/wasm-client.js';
import {createSession} from '../engine-client/session.js';
import {loadEngine, nativeAvailable, nativeLoadError} from './index.js';

const native = nativeAvailable();
if (!native && (process.env.CI || process.env.ARQLET_REQUIRE_NATIVE)) throw nativeLoadError();
const wasmFile = [new URL('../engine-client/arqlet.wasm', import.meta.url), new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url)].find(u => existsSync(u));
const skip = !native || !wasmFile ? 'needs the native module and the WASM engine' : false;
if (skip && process.env.CI) throw Error(skip);

// Nested, with a cycle, a self-loop and parallel edges.
const graph = {
  nodes: [
    {id: 'root', kind: 'dir', label: 'root'},
    {id: 'sub', kind: 'dir', label: 'sub', parentId: 'root'},
    ...Array.from({length: 10}, (_, i) => ({id: `n${i}`, kind: 'fn', label: `n${i}`, parentId: i % 2 ? 'sub' : 'root'})),
  ],
  edges: [
    ...Array.from({length: 10}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `n${i}`, target: `n${(i + 1) % 10}`})),
    {id: 'loop', kind: 'calls', source: 'n3', target: 'n3'},
    {id: 'p1', kind: 'uses', source: 'n0', target: 'n5', weight: 2},
    {id: 'p2', kind: 'uses', source: 'n0', target: 'n5'},
  ],
};

const dir = mkdtempSync(join(tmpdir(), 'arqlet-handoff-'));
test.after(() => rmSync(dir, {recursive: true, force: true}));
const rust = (...args) => {
  const binary = process.env.ARQLET_RECORD_HANDOFF;
  const [command, prefix] = binary ? [binary, []] : ['cargo', ['run', '--quiet', '--locked', '--profile', 'fast', '-p', 'arqlet', '--example', 'record_handoff', '--']];
  const result = spawnSync(command, [...prefix, ...args], {encoding: 'utf8', maxBuffer: 1 << 28});
  assert.equal(result.status, 0, result.stderr);
  return JSON.parse(result.stdout);
};

const engines = skip ? {} : {native: await loadEngine({engine: 'native'}), wasm: await createEngine(readFileSync(wasmFile))};
// What the session holds, as the JSON snapshot says it (the rust side prints the same answer of `export`).
const held = session => session.exportSnapshot();
async function recordOf(engine) {
  const session = createSession(engine, {resident: true});
  assert.equal((await session.import(graph, {limit: 50, scene: false})).ok, true);
  const made = await session.exportBinary();
  assert.equal(made.ok, true, JSON.stringify(made));
  const answer = await held(session);
  await session.close();
  return {record: Buffer.from(made.file), answer};
}
async function load(engine, record) {
  const session = createSession(engine, {resident: true});
  const loaded = await session.restoreBinary(record);
  const answer = loaded.ok ? await held(session) : loaded;
  await session.close();
  return answer;
}

for (const kind of ['native', 'wasm']) {
  test(`a record made by the crate loads in @arqlet/node (${kind}) and answers the same`, {skip}, async () => {
    const file = join(dir, `graph-${kind}.json`);
    writeFileSync(file, JSON.stringify(graph));
    const made = join(dir, `crate-${kind}.arqb`);
    const answer = rust('write', file, made);
    assert.equal(answer.ok, true);
    const loaded = await load(engines[kind], readFileSync(made));
    assert.deepEqual(loaded, answer.snapshot);
  });

  test(`a record made by @arqlet/node (${kind}) loads in the crate and answers the same`, {skip}, async () => {
    const {record, answer} = await recordOf(engines[kind]);
    const file = join(dir, `node-${kind}.arqb`);
    writeFileSync(file, record);
    assert.deepEqual(rust('read', file).snapshot, answer);
  });

  test(`a record of another engine version or format is refused with its own error (${kind})`, {skip}, async () => {
    const {record} = await recordOf(engines[kind]);
    // The format's major version (header bytes 8..10) is newer than the reader's: unsupportedFormat. The header is checksummed,
    // so the checksum (bytes 44..48) is made again: CRC-32C of the header with that field zero.
    const bump = (bytes, at, value) => bytes.subarray(at, at + 2).set([value, 0]);
    const newer = Buffer.from(record);
    bump(newer, 8, 2);
    resum(newer);
    const refusedFormat = await load(engines[kind], newer);
    assert.equal(refusedFormat.error, 'unsupportedFormat', JSON.stringify(refusedFormat));
    // Another engine version in the string table (META names it): "0.17.0" made "0.17.1" keeps every length; the section's CRC and
    // the table's are made again.
    const text = record.toString('latin1');
    const at = text.indexOf(readEngine(record));
    assert.ok(at > 0);
    const other = Buffer.from(record);
    other[at + readEngine(record).length - 1] = '9'.charCodeAt(0);
    resumSections(other);
    const refused = await load(engines[kind], other);
    assert.equal(refused.error, 'engineMismatch', JSON.stringify(refused));
    assert.match(refused.reason, /Incompatible snapshot/);
  });
}

// The engine version the record names: the first dotted number in the string table.
function readEngine(record) {
  const match = /\d+\.\d+\.\d+/.exec(record.toString('latin1'));
  assert.ok(match, 'no engine version in the record');
  return match[0];
}

function crc32c(bytes) {
  let crc = ~0;
  for (const byte of bytes) {
    crc ^= byte;
    for (let k = 0; k < 8; k++) crc = crc & 1 ? (crc >>> 1) ^ 0x82f63b78 : crc >>> 1;
  }
  return ~crc >>> 0;
}
// Header checksum (bytes 44..48): CRC-32C of the 64 header bytes with the field zero.
function resum(file) {
  file.writeUInt32LE(0, 44);
  file.writeUInt32LE(crc32c(file.subarray(0, 64)), 44);
}
// Section checksums (table entries at 64 + 40 * i, CRC at +32) and the table's (header 40, trailer): after a change inside a section.
function resumSections(file) {
  const count = file.readUInt32LE(28);
  for (let i = 0; i < count; i++) {
    const entry = 64 + 40 * i;
    const offset = Number(file.readBigUInt64LE(entry + 8));
    const length = Number(file.readBigUInt64LE(entry + 16));
    file.writeUInt32LE(crc32c(file.subarray(offset, offset + length)), entry + 32);
  }
  const table = crc32c(file.subarray(64, 64 + 40 * count));
  file.writeUInt32LE(table, 40);
  file.writeUInt32LE(table, file.length - 8);
  resum(file);
}
