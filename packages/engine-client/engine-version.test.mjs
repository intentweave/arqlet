import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {engineVersion} from './engine-version.js';
import * as engineModule from './engine.js';
import {createSession} from './session.js';
import {createEngine} from './wasm-client.js';

const shipped = new URL('./arqlet.wasm', import.meta.url);
const built = new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url);
const wasm = existsSync(shipped) ? shipped : built;

test('engineVersion is the ENGINE_VERSION of crates/model, exported by the module and by engine.js', () => {
  const rust = readFileSync(new URL('../../crates/model/src/lib.rs', import.meta.url), 'utf8').match(/pub const ENGINE_VERSION: &str = "([^"]+)";/)[1];
  assert.equal(engineVersion, rust);
  assert.equal(engineModule.engineVersion, engineVersion);
});

test('engineVersion is the version an exported snapshot carries (WASM engine)', {skip: !existsSync(wasm) && 'no WASM build'}, async () => {
  const session = createSession(await createEngine(readFileSync(wasm)), {resident: true});
  try {
    assert.equal((await session.import({nodes: [{id: 'a', kind: 'k', label: 'a'}], edges: []}, {limit: 1})).ok, true);
    assert.equal((await session.exportSnapshot()).engineVersion, engineVersion);
  } finally { await session.close(); }
});
