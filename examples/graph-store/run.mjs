// The flow of the example: load, a view request, a new revision applied, eviction and reload.
//   node generate.mjs && node run.mjs
// The engine is `@arqlet/node` (native, with a WASM fallback) when it loads, else the WASM engine of engine-client
// (`sh apps/playground/build.sh` builds `packages/engine-client/arqlet.wasm`). `ARQLET_ENGINE=wasm|native` chooses.
import {readFileSync, existsSync, cpSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createSourceCache} from '../../packages/engine-client/source-cache.js';
import {createEngine} from '../../packages/engine-client/wasm-client.js';
import {createSession} from '../../packages/engine-client/session.js';
import {defaultWasmUrl, queryWasmUrl} from '../../packages/engine-client/engine.js';
import {createFileSource} from './file-source.mjs';

// Whether the engine answers the operation `query` (a build with the cargo feature `query`): the demand step needs it.
async function canQuery(run) {
  const session = createSession(run, {resident: true});
  try {
    await session.import({nodes: [{id: 'n', kind: 'k', label: 'n'}], edges: []});
    return (await session.query('MATCH (n) RETURN count(*)')).ok === true;
  } finally {
    await session.close();
  }
}

export async function openEngine() {
  if ((process.env.ARQLET_ENGINE ?? 'auto') !== 'wasm') {
    try {
      const {loadEngine} = await import('../../packages/node/index.js');
      const run = await loadEngine({engine: process.env.ARQLET_ENGINE ?? 'auto'});
      // A native module built without the feature `query` cannot run the demand step: prefer the query module of the WASM engine.
      if (process.env.ARQLET_ENGINE === 'native' || await canQuery(run) || !existsSync(queryWasmUrl)) {
        return {run, name: run.fallbackReason ? 'wasm (fallback)' : 'native'};
      }
    } catch (error) {
      if (process.env.ARQLET_ENGINE === 'native') throw error;
    }
  }
  // The engine with the operation `query` where it is built (`sh apps/playground/build.sh`), else the default one.
  const file = existsSync(queryWasmUrl) ? queryWasmUrl : defaultWasmUrl;
  if (!existsSync(file)) throw Error('No engine: build packages/engine-client/arqlet.wasm (sh apps/playground/build.sh)');
  return {run: await createEngine(readFileSync(file)), name: file === queryWasmUrl ? 'wasm (query)' : 'wasm'};
}

// Runs on a copy of `folder`, so the step that publishes a revision leaves the generated files as they were.
export async function flow({folder, log = console.log, engine} = {}) {
  const copy = mkdtempSync(join(tmpdir(), 'graph-store-run-'));
  try {
    cpSync(folder, copy, {recursive: true});
    return await flowOn(copy, log, engine);
  } finally {
    rmSync(copy, {recursive: true, force: true});
  }
}

async function flowOn(folder, log, engine) {
  const source = createFileSource(folder);
  const {run, name} = engine ?? await openEngine();
  log(`engine: ${name}`);
  // Learn the size of one source first, to give the cache room for about one and a half of them.
  const probe = createSourceCache({source, engine: run});
  const oneSource = await probe.use('orders', async s => (await s.memory()).total);
  await probe.close();
  const cache = createSourceCache({source, engine: run, budgetBytes: Math.round(oneSource * 1.5)});
  const out = {engine: name, steps: []};
  const step = (what, data) => { out.steps.push({what, ...data}); log(`${what}: ${JSON.stringify(data)}`); };

  // 1. First use of 'orders': loaded from the files, laid out, kept.
  const view = async (id, query) => cache.use(id, async (session, info) => {
    const scene = await session.scene();
    const found = query ? (await session.find(query, {limit: 3})).matches?.length ?? 0 : undefined;
    return {revision: info.revision, how: info.how, boxes: scene.nodes?.length, ...(found !== undefined ? {found} : {})};
  });
  step('first request', await view('orders', 'service 1'));
  step('same request again', await view('orders'));

  // 2. Details on demand: the structure is there, the properties of two nodes are fetched when asked for.
  const ids = ['orders:s1', 'orders:s2'];
  step('properties on demand', {loaded: await cache.properties('orders', {nodes: ids}, ['owner']), reads: source.reads.properties});
  step('properties again', {loaded: await cache.properties('orders', {nodes: ids}, ['owner']), reads: source.reads.properties});

  // 2b. A query on a property that is not loaded (#278): the session answers a demand, the cache loads what it names with
  // `loadProperties` and asks again. Needs an engine built with the feature `query`.
  if (await canQuery(run)) {
    const before = source.reads.properties;
    const query = 'MATCH (s:service) WHERE s.owner = $owner RETURN s.id ORDER BY s.id';
    const answer = await cache.query('orders', query, {params: {owner: 'team-1'}});
    // The column was loaded once (`owner` of the services not loaded yet); the same query again reads nothing.
    const again = await cache.query('orders', query, {params: {owner: 'team-1'}});
    step('query on a property not loaded', {rows: answer.rowCount, reads: source.reads.properties - before,
      same: JSON.stringify(answer.rows) === JSON.stringify(again.rows), rereads: source.reads.properties - before - 1});
  } else {
    step('query on a property not loaded', {skipped: 'the engine has no operation query'});
  }

  // 3. A new revision arrives in the database: the next request finds it and applies it.
  const latest = await source.latestRevision('orders');
  const current = await source.loadRevision('orders');
  const graph = structuredClone(current.graph);
  graph.nodes.push({id: 'orders:s-new', kind: 'service', label: 'service added by hand', parentId: 'orders:m0'});
  graph.edges.push({id: 'orders:e-new', kind: 'calls', source: 'orders:s-new', target: 'orders:s1'});
  await source.publish('orders', latest + 1, graph);
  step('after a new revision', await view('orders', 'added by hand'));

  // 4. A second source needs room: the budget holds one and a half sources, so 'orders' (idle) is evicted.
  step('second source', await view('billing'));
  step('resident', {sources: cache.stats().sources.map(s => s.sourceId), evictions: cache.stats().evictions});

  // 5. 'orders' is asked for again: reloaded at its latest revision, evicting 'billing'.
  step('orders after eviction', await view('orders', 'added by hand'));
  step('stats', cache.stats());
  await cache.close();
  return out;
}

if (import.meta.main) {
  const folder = process.argv[2] ?? new URL('./data', import.meta.url).pathname;
  await flow({folder});
}
