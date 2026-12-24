// Provisional (#252): the writer stores the same bytes on the native module as on the WASM engine, and each engine
// continues from the other's stored version.
import test from 'node:test';
import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import {createEngine} from '../engine-client/wasm-client.js';
import {createWriteSession} from '../engine-client/write-session.js';
import {graph, groups, opening, propertyGroups, views} from '../engine-client/write-session-scenario.mjs';
import {loadEngine, nativeAvailable, nativeLoadError} from './index.js';

const native = nativeAvailable();
if (!native && (process.env.CI || process.env.ARQLET_REQUIRE_NATIVE)) throw nativeLoadError();
const wasmFile = [new URL('../engine-client/arqlet.wasm', import.meta.url), new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url)].find(u => existsSync(u));
const skip = !native || !wasmFile ? 'needs the native module and the WASM engine' : false;
if (skip && process.env.CI) throw Error(skip);

const run = async (writer, list) => {
  for (const group of list) {
    const answer = await writer.apply(group);
    assert.equal(answer.ok, true, answer.error);
  }
};

test('the stored versions are the same bytes in WASM and native, and either continues the other', {skip}, async () => {
  const engines = [await createEngine(readFileSync(wasmFile)), await loadEngine({engine: 'native'})];
  const results = [];
  for (const engine of engines) {
    const versions = [], sources = [];
    const writer = createWriteSession(engine, {views, store: async (version, {source}) => {
      sources.push(JSON.stringify(await source()));
      versions.push(JSON.stringify(version));
    }});
    const opened = await writer.open(graph, {revision: 0});
    assert.equal(opened.ok, true, opened.error);
    await run(writer, groups);
    await writer.close();
    results.push({versions, sources});
  }
  assert.deepEqual(results[1], results[0]);
  for (const [i, engine] of engines.entries()) {
    const other = results[1 - i];
    const versions = [];
    const writer = createWriteSession(engine, {views, store: version => { versions.push(JSON.stringify(version)); }});
    const resumed = await writer.resume(JSON.parse(other.versions[3]), {source: JSON.parse(other.sources[3])});
    assert.equal(resumed.ok, true, resumed.error);
    await run(writer, groups.slice(3));
    await writer.close();
    assert.deepEqual(versions, results[0].versions.slice(4));
  }
});

test('versions with properties and their content are the same bytes in WASM and native', {skip}, async () => {
  const results = [];
  for (const engine of [await createEngine(readFileSync(wasmFile)), await loadEngine({engine: 'native'})]) {
    const stored = [];
    const writer = createWriteSession(engine, {views, store: async (version, {content}) => {
      stored.push(JSON.stringify(version), JSON.stringify(await content()));
    }});
    const opened = await writer.open(graph, {revision: 0, payload: opening});
    assert.equal(opened.ok, true, opened.error);
    await run(writer, propertyGroups);
    await writer.close();
    results.push(stored);
  }
  assert.deepEqual(results[1], results[0]);
});
