// The source cache's default level of detail for a source over the import limit (ADR 0031) on the real WASM engine.
// node --test source-cache-lod.test.mjs   (needs arqlet.wasm or a release build of the workspace)
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {createSourceCache} from './source-cache.js';

const shipped = new URL('./arqlet.wasm', import.meta.url);
const built = new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url);
const wasm = existsSync(shipped) ? shipped : built;
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;
const skip = !engine;

// `files` files with 6 symbols each (7 nodes per file) and a ring of calls in each; `extra` symbols added in f0.
function graphOf(files, extra = 0) {
  const nodes = [];
  const edges = [];
  for (let f = 0; f < files; f++) {
    nodes.push({id: `f${f}`, kind: 'file', label: `f${f}`});
    for (let s = 0; s < 6; s++) {
      nodes.push({id: `f${f}/s${s}`, kind: 'symbol', label: `s${s}`, parentId: `f${f}`});
      edges.push({id: `f${f}/e${s}`, kind: 'call', source: `f${f}/s${s}`, target: `f${f}/s${(s + 1) % 6}`});
    }
    edges.push({id: `x${f}`, kind: 'call', source: `f${f}/s0`, target: `f${(f + 1) % files}/s3`});
  }
  for (let k = 0; k < extra; k++) {
    nodes.push({id: `f0/new${k}`, kind: 'symbol', label: `new${k}`, parentId: 'f0'});
    edges.push({id: `f0/newe${k}`, kind: 'call', source: `f0/new${k}`, target: 'f0/s1'});
  }
  return {nodes, edges};
}

const fakeSource = state => ({
  latestRevision: async () => state.revision,
  loadRevision: async () => ({revision: state.revision, graph: graphOf(state.files, state.extra)}),
});
const open = (state, options = {}) => createSourceCache({source: fakeSource(state), engine, ...options});
const sourceNodes = session => session.exportSnapshot().then(s => s.sourceGraph.nodes.length);
const shownNodes = async session => (await session.scene()).nodes.length;

test('a hierarchical source over the limit keeps all nodes, imported with a level of detail', {skip}, async () => {
  const cache = open({revision: 1, files: 12}, {importLimit: 20});
  const seen = await cache.use('a', async session => ({
    source: await sourceNodes(session),
    bounded: (await session.exportSnapshot()).sourceBounded,
    shown: await shownNodes(session),
    collapsed: session.snapshot.collapsedIds.length,
  }));
  assert.equal(seen.source, 84);
  assert.equal(seen.bounded, undefined);
  assert.ok(seen.shown <= 20 && seen.collapsed > 0, JSON.stringify(seen));
  await cache.close();
});

test('diff and changeNodes work on such a source', {skip}, async () => {
  const state = {revision: 1, files: 12, extra: 0};
  const cache = open(state, {importLimit: 20});
  await cache.use('a', () => {});
  state.revision = 2;
  state.extra = 1;
  const info = await cache.use('a', async (session, i) => ({how: i.how, nodes: await sourceNodes(session)}));
  assert.deepEqual(info, {how: 'diff', nodes: 85});
  const changed = await cache.use('a', async session => {
    const r = await session.patch({changeNodes: [{id: 'f0/s1', label: 'renamed'}]});
    return {ok: r.ok, nodes: await sourceNodes(session), label: (await session.exportSnapshot()).sourceGraph.nodes.find(n => n.id === 'f0/s1').label};
  }, {refresh: 'never'});
  assert.deepEqual(changed, {ok: true, nodes: 85, label: 'renamed'});
  await cache.close();
});

test('importOptions override the default, `{}` opts out, and the default limit applies without importLimit', {skip}, async () => {
  const bounded = open({revision: 1, files: 12}, {importLimit: 20, importOptions: {}});
  const out = await bounded.use('a', async session => ({source: await sourceNodes(session), shown: await shownNodes(session)}));
  assert.ok(out.source < 84 && out.shown < 84, `opted out: the engine limit drops nodes (${JSON.stringify(out)})`);
  await bounded.close();
  const own = open({revision: 1, files: 12}, {importLimit: 20, importOptions: {levelOfDetail: {depth: 0}}});
  const mine = await own.use('a', async session => ({source: await sourceNodes(session), collapsed: session.snapshot.collapsedIds.length}));
  assert.deepEqual(mine, {source: 84, collapsed: 12});
  await own.close();
  const wide = open({revision: 1, files: 12});
  assert.equal(await wide.use('a', sourceNodes), 84, 'within the default limit of 10000');
  await wide.close();
});

test('a source within the limit is unchanged byte for byte', {skip}, async () => {
  const small = {revision: 1, files: 12};
  const a = open(small, {importLimit: 100});
  const b = open(small, {importLimit: 100, importOptions: {}});
  const c = open(small);
  const shot = cache => cache.use('a', async session => JSON.stringify([await session.exportSnapshot(), await session.scene()]));
  const [x, y, z] = [await shot(a), await shot(b), await shot(c)];
  assert.equal(x, y);
  assert.equal(x, z);
  assert.equal(JSON.parse(x)[0].options?.levelOfDetail, undefined);
  for (const cache of [a, b, c]) await cache.close();
});
