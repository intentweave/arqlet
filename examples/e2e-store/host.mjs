// The host of the harness: a Node program that plays the role of a backend next to a store. It opens the engine
// (`@arqlet/node`: the native module when it loads, else its WASM fallback; `ARQLET_ENGINE=wasm|native` chooses), keeps the
// canonical graph the scenarios compare against, and runs the demand loop with `openScopeWith` / `expandScopeWith` of
// `@arqlet/engine-client`, once over the store's adapter and once over `referenceBlocks` on the whole graph.
import assert from 'node:assert/strict';
import {createSession} from '../../packages/engine-client/session.js';
import {generateGraph} from './generate.mjs';
import {GraphStore} from './store.mjs';
import {createAdapter} from './adapter.mjs';

export async function openEngine() {
  const {loadEngine} = await import('../../packages/node/index.js');
  return loadEngine({engine: process.env.ARQLET_ENGINE ?? 'auto'});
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
  }

  revision() { return this.store.revision(); }

  /** A write: to the store and to the graph held beside it. */
  insertEdge(edge) { this.graph.edges.push(edge); this.store.insertEdge(edge); }
  removeEdge(id) { this.graph.edges = this.graph.edges.filter(e => e.id !== id); this.store.removeEdge(id); }

  /** `loadBlocks` over the store. `tamper(answer, demand)` may change what the adapter answered (a faulty host). */
  storeLoader({tamper} = {}) {
    return (demand, {revision}) => {
      this.demands.push(demand);
      const answer = this.adapter.answer(demand.blocks, {revision});
      if (answer.ok) this.answers.push(...answer.blocks);
      return tamper && answer.ok ? (tamper(answer, demand) ?? answer) : answer;
    };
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

  // remove with #618 (the typed session methods will carry `evictScope` and `budget`).
  /** A scope operation the typed methods do not have (`evictScope`), as a session request. */
  apply(request, label = request.op) {
    return this.both(session => session.apply({storeRevision: this.world.revision(), ...request}), label);
  }

  // remove with #618
  /** `openScope` with a budget (the typed method does not carry it), through the session's generic request path and the same demand loop. */
  openWithBudget(scope, budget, init = {}, label = 'open with budget') {
    return this.both(async (session, load) => {
      // The session needs a snapshot to send from; the open replaces it.
      await session.import({nodes: [{id: 'placeholder', kind: 'k', label: 'placeholder'}], edges: []});
      const revision = this.world.revision();
      const blocks = [];
      let round;
      for (let n = 0; n < 20; n++) {
        const answer = await session.apply({op: 'openScope', open: true, scope, budget, revision, ...init, blocks: [...blocks], ...(round === undefined ? {} : {round})});
        if (answer.ok || answer.error !== 'demand') return answer;
        const loaded = await load(answer.demand, {round: answer.demand.round, revision});
        if (!loaded.ok) return loaded;
        blocks.push(...loaded.blocks);
        round = answer.demand.round;
      }
      return {ok: false, error: 'demandRounds'};
    }, label);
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

/** The ids of the members and of the edges of a session, from an observation. */
export function membersOf({exported}) {
  const graph = exported.graph;
  return {nodes: graph.nodes.map(n => n.id).sort(), edges: graph.edges.map(e => e.id).sort()};
}
