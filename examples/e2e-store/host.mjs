// The host of the harness: a Node program that plays the role of a backend next to a store. It opens the engine
// (`@arqlet/node`: the native module when it loads, else its WASM fallback; `ARQLET_ENGINE=wasm|native` chooses), keeps the
// canonical graph the scenarios compare against, and runs the demand loop with `openScopeWith` / `expandScopeWith` of
// `@arqlet/engine-client`, once over the store's adapter and once over `referenceBlocks` on the whole graph.
import assert from 'node:assert/strict';
import {createSession} from '../../packages/engine-client/session.js';
import {queryWasmUrl} from '../../packages/engine-client/engine.js';
import {generateGraph} from './generate.mjs';
import {GraphStore} from './store.mjs';
import {createAdapter, RESERVED} from './adapter.mjs';

/**
 * The engine in hand. `query: true` asks for one with the operation `query` (a cargo feature, off by default): with
 * `ARQLET_ENGINE=native` the native module as it is (it has the operation only when built with the feature), else the WASM module
 * built with it (`arqlet-engine-query.wasm`, which `sh apps/playground/build.sh` builds). `queryCapable` says whether it runs queries.
 */
export async function openEngine({query = false} = {}) {
  const {loadEngine} = await import('../../packages/node/index.js');
  const engine = process.env.ARQLET_ENGINE ?? 'auto';
  if (!query || engine === 'native') return loadEngine({engine});
  return loadEngine({engine: 'wasm', wasmUrl: queryWasmUrl});
}

/** Whether `engine` answers the operation `query` on a session (it was built with the cargo feature `query`). */
export async function queryCapable(engine) {
  const session = createSession(engine);
  try {
    await session.import({nodes: [{id: 'a', kind: 'k', label: 'a'}], edges: []});
    return (await session.query('MATCH (n) RETURN n.id')).ok === true;
  } catch { return false; } finally { await session.close(); }
}

/** The store, the adapter and the graph the store was loaded from (what a scenario compares against, never read back from the store). */
export class World {
  constructor(options) {
    const {graph, landmarks} = generateGraph(options);
    this.graph = structuredClone(graph);
    this.landmarks = landmarks;
    this.store = new GraphStore().load(graph);
    this.adapter = createAdapter(this.store);
    this.demands = [];
    this.answers = [];
    this.payloadDemands = [];
  }

  revision() { return this.store.revision(); }

  /** A write: to the store and to the graph held beside it. */
  insertEdge(edge) { this.graph.edges.push(edge); this.store.insertEdge(edge); }
  removeEdge(id) { this.graph.edges = this.graph.edges.filter(e => e.id !== id); this.store.removeEdge(id); }
  insertNode(node) { this.graph.nodes.push({parentId: null, ...node}); this.store.insertNode(node); }
  /** The row goes; the edges that named it stay (their end is unresolved from now on), as in a store without foreign keys. */
  removeNode(id) { this.graph.nodes = this.graph.nodes.filter(n => n.id !== id); this.store.removeNode(id); }
  setLabel(id, label) { this.graph.nodes.find(n => n.id === id).label = label; this.store.setLabel(id, label); }
  /** An edge moved: its target is another node now. */
  moveEdge(id, target) { this.graph.edges.find(e => e.id === id).target = target; this.store.setTarget(id, target); }

  /** `loadBlocks` over the store. `tamper(answer, demand)` may change what the adapter answered (a faulty host). */
  storeLoader({tamper} = {}) {
    return (demand, {revision}) => {
      this.demands.push(demand);
      const answer = this.adapter.answer(demand.blocks, {revision});
      if (answer.ok) this.answers.push(...answer.blocks);
      return tamper && answer.ok ? (tamper(answer, demand) ?? answer) : answer;
    };
  }

  /**
   * What the host answers a payload demand with, from the store (`answerPayload`, under one transaction): `{ok, revision, set, loaded}`.
   * Every demand is kept in `payloadDemands`.
   */
  servePayload(demand, {revision} = {}) {
    this.payloadDemands.push(demand);
    return this.adapter.answerPayload(demand, {revision});
  }

  /**
   * The same answer from the graph the store was loaded from, without SQL: what `servePayload` must equal. A column is a key of the
   * elements of its kinds or ids (an element without the key has no value and the key is not set); a row is every property that is
   * not the model's own.
   */
  referencePayload(demand) {
    const set = {nodes: {}, edges: {}};
    for (const {on, key, kinds, ids} of demand.columns ?? []) {
      for (const e of this.graph[on]) {
        if (!(ids ? ids.includes(e.id) : kinds.includes(e.kind)) || e[key] === undefined) continue;
        (set[on][e.id] ??= {})[key] = e[key];
      }
    }
    const own = [...RESERVED, 'source', 'target'];
    for (const on of ['nodes', 'edges']) {
      for (const e of this.graph[on]) {
        if (!(demand.rows?.[on] ?? []).includes(e.id)) continue;
        const properties = Object.fromEntries(Object.entries(e).filter(([key]) => !own.includes(key)));
        if (Object.keys(properties).length) set[on][e.id] = properties;
      }
    }
    return {ok: true, revision: this.revision(), set, loaded: {columns: demand.columns ?? [], rows: {nodes: demand.rows?.nodes ?? [], edges: demand.rows?.edges ?? []}}};
  }

  /** `loadBlocks` over `referenceBlocks` of the whole graph at the store's revision. */
  referenceLoader(engine) {
    return (demand, {revision}) => engine({op: 'referenceBlocks', graph: this.graph, revision: revision ?? this.revision(), demands: demand.blocks});
  }

  close() { this.store.close(); }
}

// Everything the host can see of one step: the answer (without the session's own state, kept apart), the exported snapshot
// (members, edges, the partial record, the drawing) and the scene.
async function observe(session, answer) {
  const exported = await session.exportSnapshot();
  return {answer: JSON.parse(JSON.stringify(answer)), exported: exported && JSON.parse(JSON.stringify(exported)),
    scene: exported ? JSON.parse(JSON.stringify(await session.scene())) : null};
}

/**
 * Two sessions that get the same requests: one over the store's adapter, one over `referenceBlocks` on the whole graph. Every step
 * is run on both, and the observations must be equal: that the reference answers the same is the acceptance of the adapter.
 * A step returns the store side's answer (and the reference's, for what a scenario wants to read from both).
 */
export class Pair {
  static async open(engine, world, {tamper} = {}) {
    const pair = new Pair(engine, world, {tamper});
    pair.store = createSession(engine);
    pair.ref = createSession(engine);
    return pair;
  }

  constructor(engine, world, {tamper} = {}) {
    this.engine = engine;
    this.world = world;
    this.loadStore = world.storeLoader({tamper});
    this.loadRef = world.referenceLoader(engine);
  }

  async both(step, label) {
    const store = await step(this.store, this.loadStore);
    const ref = await step(this.ref, this.loadRef);
    assert.deepStrictEqual(await observe(this.store, store), await observe(this.ref, ref), `${label}: the store's session differs from the reference's`);
    return {store, ref};
  }

  /** `openScopeWith` on both; the host pins the store revision it reads. */
  open(scope, init = {}, label = 'open') {
    return this.both((session, load) => session.openScopeWith(scope, load, {revision: this.world.revision(), ...init}), label);
  }

  /** `expandScopeWith` on both; the host says which store revision it knows to be current. */
  expand(request, init = {}, label = 'expand') {
    return this.both((session, load) => session.expandScopeWith(request, load, {storeRevision: this.world.revision(), ...init}), label);
  }

  /** `refreshScopeWith` on both: the engine demands the declared scope again at the store's current revision. */
  refresh(options = undefined, init = {}, label = 'refresh') {
    return this.both((session, load) => session.refreshScopeWith(this.world.revision(), options, load, init), label);
  }

  /** `evictScope` on both (typed, #618): `{keep}` or `{drop}`, with the store revision the host knows to be current. */
  evict(request, init = {}, label = 'evict') {
    return this.both(session => session.evictScope(request, {storeRevision: this.world.revision(), ...init}), label);
  }

  /** The snapshot of the store side's session, as the host holds it (to see that a refusal changed nothing). */
  async exportStore() { return JSON.parse(JSON.stringify(await this.store.exportSnapshot())); }

  /** The scope opened afresh on the whole graph, on a session of its own: what an expansion must equal where the ADR says so. */
  async openedAtOnce(scope, init = {}) {
    const session = createSession(this.engine);
    const answer = await session.openScopeWith(scope, this.loadRef, {revision: this.world.revision(), ...init});
    const seen = await observe(session, answer);
    await session.close();
    return seen;
  }

  async close() {
    await this.store.close?.();
    await this.ref.close?.();
  }
}

/**
 * What the engine in hand can do beyond what every scenario needs. `earlyRefusal`: #609 (open when this was written) adds the
 * structured `viewLimit` refusal before the blocks of a level are loaded, and `layout: 'defer'` for expansions; an engine
 * without it refuses `defer`, which is how it is told apart. The scenario that needs it is skipped, with the reason, on one without,
 * unless `E2E_REQUIRE_VIEW_LIMIT=1` is set: then it runs and fails when the capability is missing (CI sets it once #609 is merged).
 */
export async function capabilities(engine) {
  const graph = {nodes: ['a', 'b'].map(id => ({id, kind: 'k', label: id, parentId: null})), edges: [{id: 'e1', kind: 'x', source: 'a', target: 'b'}]};
  const load = demand => engine({op: 'referenceBlocks', graph, revision: 1, demands: demand.blocks});
  const session = createSession(engine);
  try {
    await session.openScopeWith({kind: 'neighbourhood', anchors: ['a'], hops: 0}, load, {revision: 1});
    return {earlyRefusal: (await session.expandScopeWith({at: ['a'], hops: 1, layout: 'defer'}, load, {storeRevision: 1})).ok === true};
  } finally { await session.close(); }
}

/**
 * What the scene marks missing, as the engine's demand for it (`{columns, rows, round}`): per side and key, the elements that lack the
 * key. The typed `session.scene({fields})` returns the scene only, so a host that asks the scene again after an eviction asks
 * this way; the scope answers carry the engine's own demand (the scenarios check that the two agree).
 */
export function demandOfScene(scene, round = 0) {
  const columns = new Map();
  for (const [part, on] of [['nodes', 'nodes'], ['routes', 'edges']]) {
    for (const e of scene[part]) for (const key of e.fields?.missing ?? []) {
      const column = columns.get(`${on}\0${key}`) ?? {on, key, ids: []};
      column.ids.push(e.id);
      columns.set(`${on}\0${key}`, column);
    }
  }
  const sorted = [...columns.values()].map(c => ({...c, ids: [...new Set(c.ids)].sort()})).sort((a, b) => (a.on + a.key < b.on + b.key ? -1 : 1));
  return sorted.length ? {columns: sorted, rows: {nodes: [], edges: []}, round} : null;
}

/**
 * The host's loop for a query with `demand: {structure: true, continuation: true}` (ADR 0052, provisional): the engine answers a demand;
 * a host with the capability (`capability`) runs `demand.continue` in the store (`world.adapter.continue`, page by page when the engine
 * names a `limit`: each page is sent back with `more`, and the engine asks for the next one) and repeats the query with `continued`;
 * every other demand is answered by loading its blocks from the store, as before. An `unsupported` or a stale answer of the store sends
 * the host to the blocks (a stale one is returned as it is: the host starts again at the new revision).
 * Returns the final answer (or the first answer that is neither a demand nor...), and what the host saw: `answers`, the plans it ran
 * (`ran`, with the store's answers) and the block demands it served after the rows were given (`blocksAfterRows`, the ids).
 */
export async function queryContinued(session, world, text, {params, capability = true, demand = {}, revision = world.revision(), maxRounds = 40} = {}) {
  const log = {answers: [], ran: [], blocksAfterRows: []};
  const loadBlocks = world.storeLoader();
  const blocks = [];
  let round = 0;
  let continued;
  for (let i = 0; i < maxRounds; i++) {
    const answer = await session.query(text, {params, demand: {structure: true, continuation: true, ...demand}, blocks, round, storeRevision: revision, ...(continued ? {continued} : {})});
    log.answers.push(answer);
    if (answer.error !== 'demand') return {answer, log};
    round = answer.demand.round;
    const step = answer.demand.continue;
    if (capability && step && (!continued || continued.more)) {
      const page = world.adapter.continue(step.plan, {revision: step.token.storeRevision, limit: step.limit, after: step.after});
      log.ran.push({plan: step.plan, after: step.after, answer: page});
      if (page.ok) {
        continued = {token: step.token, rows: [...(continued?.rows ?? []), ...page.rows], ran: page.ran, ...(page.more ? {more: page.more} : {})};
        continue;
      }
      if (page.error === 'stale') return {answer: page, log};
      // `unsupported`: the blocks below.
    }
    const loaded = loadBlocks(answer.demand, {revision});
    assert.equal(loaded.ok, true, JSON.stringify(loaded).slice(0, 200));
    if (continued && !continued.more) log.blocksAfterRows.push(...answer.demand.blocks.flatMap(b => b.ids));
    blocks.push(...loaded.blocks);
  }
  assert.fail('the query never answered');
}

/** The ids of the members and of the edges of a session, from an observation. */
export function membersOf({exported}) {
  const graph = exported.graph;
  return {nodes: graph.nodes.map(n => n.id).sort(), edges: graph.edges.map(e => e.id).sort()};
}
