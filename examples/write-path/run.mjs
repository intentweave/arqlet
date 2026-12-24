// A layout session in the write path (#252, ADR 0023 step W1; example, provisional): a writer keeps one session per view,
// applies change groups and stores each version; a reader takes the drawing of any revision without a layout; a restarted
// writer goes on from the last stored version.
//
//   node examples/write-path/run.mjs        (needs packages/engine-client/arqlet.wasm, or ARQLET_ENGINE=native)
import assert from 'node:assert/strict';
import {mkdtemp, readFile, rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createWriteSession} from '../../packages/engine-client/write-session.js';
import {createEngine} from '../../packages/engine-client/wasm-client.js';
import {directoryStore} from './store.mjs';

const engine = process.env.ARQLET_ENGINE === 'native'
  ? await (await import('../../packages/node/index.js')).loadEngine({engine: 'native'})
  : await createEngine(await readFile(new URL('../../packages/engine-client/arqlet.wasm', import.meta.url)));
const graph = JSON.parse(await readFile(new URL('../fixtures/small.json', import.meta.url), 'utf8'));
const views = [{name: 'open'}, {name: 'closed', setup: [{op: 'toggle', nodeId: 'root'}]}];
const ok = answer => {
  assert.equal(answer.ok, true, answer.error);
  return answer;
};

const root = await mkdtemp(join(tmpdir(), 'arqlet-write-path-'));
try {
  const store = directoryStore(root);
  let writer = createWriteSession(engine, {views, store});
  ok(await writer.open(graph, {revision: 0}));
  ok(await writer.apply({revision: 1, baseRevision: 0, patch: {nodes: [{id: 'c', kind: 'symbol', label: 'Report', parentId: 'root'}], edges: [{id: 'bc', kind: 'calls', source: 'b', target: 'c'}]}}));
  assert.equal((await writer.apply({revision: 2, baseRevision: 0, patch: {removeNodes: ['c']}})).stale, true);
  await writer.close();

  // Restart: the last stored version and its source graph; no layout.
  const last = await store.latest();
  writer = createWriteSession(engine, {views, store});
  ok(await writer.resume(await store.version(last), {source: await store.source(last)}));
  ok(await writer.apply({revision: 2, baseRevision: 1, patch: {edges: [{id: 'ca', kind: 'calls', source: 'c', target: 'a'}]}}));
  await writer.close();

  // A reader: the drawing of any revision is in its record.
  for (const revision of [0, 1, 2]) {
    const version = await store.version(revision);
    for (const {view, scene} of version.views) {
      console.log(`revision ${revision} view ${view}: ${scene.nodes.length} nodes, ${scene.routes.length} routes drawn, digest ${version.digest}`);
    }
  }
} finally {
  await rm(root, {recursive: true, force: true});
}
