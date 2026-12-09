// Setup A: Arqlet's own store (the model store with the Cypher layer, ADR 0021) in a native session (@arqlet/node).
import {loadNativeEngine} from '../../../packages/node/index.js';
import {CASES, normalizeRows, writeCypher} from './lib.mjs';

export const info = {
  name: 'arqlet',
  setup: 'A',
  version: () => `arqlet-node ${process.env.ARQLET_VERSION ?? '0.14.1'} (native module, query feature)`,
  license: 'MIT OR Apache-2.0',
  source: 'this repository, crates/node and crates/query*',
  isArqlet: true,
};

export async function open() {
  const engine = loadNativeEngine();
  let session;
  const q = async text => {
    const r = await session.run({op: 'query', query: text});
    if (!r.ok) throw new Error(`${r.error} in ${text}`);
    return r.rows;
  };
  return {
    engine,
    supports: () => true,
    async load(graph, {limit = 400} = {}) {
      session = await engine.openSession();
      const r = await session.run({op: 'import', graph: {nodes: graph.nodes, edges: graph.edges}, limit, scene: true});
      if (!r.ok) throw new Error(r.error);
      return {firstViewNodes: r.scene?.nodes?.length ?? null, dropped: r.dropped};
    },
    diskBytes: () => null,
    async heapBytes() {
      return (await session.run({op: 'memory'})).heapBytes;
    },
    async query(c, seed) {
      return normalizeRows(await q(c.cypher(seed)));
    },
    async expand(seed, k) {
      const rows = await q(`MATCH (s {id: '${seed}'})-[*1..${k}]-(m) RETURN DISTINCT m.id, m.kind, m.label`);
      const own = await q(`MATCH (n {id: '${seed}'}) RETURN n.id, n.kind, n.label`);
      const nodes = new Map();
      for (const [id, kind, label] of [...own, ...rows]) nodes.set(id, {id, kind, label});
      const ids = [...nodes.keys()];
      const list = JSON.stringify(ids);
      const edges = await q(`MATCH (a)-[r]->(b) WHERE a.id IN ${list} AND b.id IN ${list} RETURN r.id, r.kind, a.id, b.id`);
      return {nodes: [...nodes.values()], edges: edges.map(([id, kind, source, target]) => ({id, kind, source, target}))};
    },
    /** The in-engine write (setup A): describe and apply in one exclusive hold, scene of the bounded view returned. */
    async write(w) {
      const r = await session.run({op: 'queryWrite', query: writeCypher(w), apply: true, scene: true});
      if (!r.ok) throw new Error(r.error);
      return r;
    },
    async close() {
      await session?.close();
    },
  };
}
