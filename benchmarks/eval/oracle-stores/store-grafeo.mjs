// Grafeo (Rust, Apache-2.0), npm package @grafeo-db/js (native Node binding), in-memory, Cypher through executeLanguage('cypher').
// One label N (id, kind, label, owner), one edge type E (id, kind). Bulk load with batchCreateNodesWithProps / batchCreateEdges.
import {GrafeoDB} from '@grafeo-db/js';
import {normalizeRows} from './lib.mjs';
import pkg from './node_modules/@grafeo-db/js/package.json' with {type: 'json'};

export const info = {
  name: 'grafeo',
  setup: 'B/C',
  version: () => `@grafeo-db/js ${pkg.version} (Grafeo core ${pkg.version})`,
  license: 'Apache-2.0',
  source: 'https://github.com/GrafeoDB/grafeo (npm @grafeo-db/js)',
  isArqlet: false,
};

export async function open() {
  const db = GrafeoDB.create();
  const q = async text => normalizeRows((await db.executeLanguage('cypher', text)).rows());
  const s = v => `'${String(v).replaceAll("'", "\\'")}'`;
  return {
    supports: () => true,
    async load(graph) {
      const ids = [];
      const CHUNK = 50000;
      for (let i = 0; i < graph.nodes.length; i += CHUNK) {
        const part = await db.batchCreateNodesWithProps('N', graph.nodes.slice(i, i + CHUNK).map(x => ({id: x.id, kind: x.kind, label: x.label})));
        for (const id of part) ids.push(id);
      }
      const byId = new Map(graph.nodes.map((x, i) => [x.id, ids[i]]));
      for (let i = 0; i < graph.edges.length; i += CHUNK) {
        await db.batchCreateEdges(graph.edges.slice(i, i + CHUNK).map(x => ({src: byId.get(x.source), dst: byId.get(x.target), type: 'E', properties: {id: x.id, kind: x.kind}})));
      }
      let index = 'none';
      for (const stmt of ['CREATE INDEX ON :N(id)', 'CREATE INDEX FOR (n:N) ON (n.id)']) {
        try { await db.executeLanguage('cypher', stmt); index = stmt; break; } catch { /* try the next form */ }
      }
      return {durability: 'in-memory (none)', propertyIndexOnId: index};
    },
    diskBytes: () => null,
    async query(c, seed) {
      return q(c.cypher(seed));
    },
    async expand(seed, k) {
      const rows = await q(`MATCH (s:N {id: ${s(seed)}})-[*1..${k}]-(m:N) RETURN DISTINCT m.id, m.kind, m.label`);
      const own = await q(`MATCH (n:N {id: ${s(seed)}}) RETURN n.id, n.kind, n.label`);
      const nodes = new Map();
      for (const [id, kind, label] of [...own, ...rows]) nodes.set(id, {id, kind, label});
      const list = `[${[...nodes.keys()].map(s).join(',')}]`;
      const edges = await q(`MATCH (a:N)-[r:E]->(b:N) WHERE a.id IN ${list} AND b.id IN ${list} RETURN r.id, r.kind, a.id, b.id`);
      return {nodes: [...nodes.values()], edges: edges.map(([id, kind, source, target]) => ({id, kind, source, target}))};
    },
    async write(w) {
      switch (w.type) {
        case 'addNode': await q(`CREATE (:N {id: ${s(w.id)}, kind: ${s(w.kind)}, label: ${s(w.label)}})`); break;
        case 'addEdge': await q(`MATCH (a:N {id: ${s(w.source)}}), (b:N {id: ${s(w.target)}}) CREATE (a)-[:E {id: ${s(w.id)}, kind: ${s(w.kind)}}]->(b)`); break;
        case 'setProp': await q(`MATCH (n:N {id: ${s(w.id)}}) SET n.${w.key} = ${s(w.value)}`); break;
        case 'deleteEdge': await q(`MATCH (a:N {id: ${s(w.source)}})-[r:E {id: ${s(w.id)}}]->(b:N {id: ${s(w.target)}}) DELETE r`); break;
      }
    },
    async close() {
      db.close();
    },
  };
}
