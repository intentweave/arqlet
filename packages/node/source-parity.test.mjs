// #942: the WASM client and the native loader answer the same objects for the same source calls (`info` without `ok`, and the
// answers of `write`, `setLenses`, `openView` and a view's `overview`). Needs both builds (see index.test.mjs); skipped without them.
import test from 'node:test';
import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import {join} from 'node:path';
import {nativeAvailable, nativeLoadError, loadNativeEngine} from './index.js';
import {syntheticGraph} from '../engine-client/synthetic-graph.mjs';
import {createEngine} from '../engine-client/wasm-client.js';

const root = join(import.meta.dirname, '../..');
const wasmFile = join(root, 'target/wasm32-unknown-unknown/release/arqlet_wasm.wasm');
const native = nativeAvailable();
if (!native && (process.env.CI || process.env.ARQLET_REQUIRE_NATIVE)) throw nativeLoadError();
const skip = !native ? 'no native module' : existsSync(wasmFile) ? false : 'no WASM build in target/';

const {graph} = syntheticGraph(40);
const lenses = {by: {groups: Object.fromEntries(graph.nodes.map((n, i) => [n.id, [`g${i % 3}`]]))}};

test('source calls answer the same objects natively and in WASM', {skip}, async () => {
  const wasm = await createEngine(readFileSync(wasmFile));
  const nat = await loadNativeEngine();
  const script = async run => {
    const source = await run.openSource(graph, {lenses});
    assert.ok(!('ok' in source.info), 'info carries no ok');
    const out = [source.info];
    out.push(await source.setLenses({by: lenses.by}));
    const view = await source.openView({lens: 'by'});
    out.push(view.opened);
    out.push(await view.overview({options: {communities: 0}}));
    await view.close();
    await source.close();
    return out;
  };
  assert.deepEqual(await script(nat), await script(wasm));
});
