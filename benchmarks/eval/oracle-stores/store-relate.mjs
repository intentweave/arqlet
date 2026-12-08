// Relate 1.6.0 (Neo4j Labs, Apache-2.0): embedded in-memory Cypher engine in Rust. The driver is a separate crate
// (relate-driver, outside the workspace) that this adapter runs as a child process and talks to in JSON lines; every call
// therefore includes a pipe round trip (measured by `ping` and recorded at load). One label N, one type E, index on N(id).
import {spawn, execFileSync} from 'node:child_process';
import {mkdirSync, rmSync, writeFileSync} from 'node:fs';
import {createInterface} from 'node:readline';
import {join} from 'node:path';
import {normalizeRows} from './lib.mjs';

export const info = {
  name: 'relate',
  setup: 'B/C',
  version: () => 'relate 1.6.0 (crates.io, Rust 1.99, release build, driver in a child process)',
  license: 'Apache-2.0',
  source: 'https://github.com/relatedb/relate (crate relate 1.6.0)',
  isArqlet: false,
};

const binary = join(import.meta.dirname, '../../../target/relate-driver/release/oracle-stores-relate-driver');

export async function open({dataDir}) {
  rmSync(dataDir, {recursive: true, force: true});
  mkdirSync(dataDir, {recursive: true});
  const child = spawn(binary, [], {stdio: ['pipe', 'pipe', 'inherit']});
  const lines = createInterface({input: child.stdout});
  const waiting = [];
  lines.on('line', line => waiting.shift()?.(JSON.parse(line)));
  const call = req => new Promise(resolve => {
    waiting.push(resolve);
    child.stdin.write(JSON.stringify(req) + '\n');
  });
  const q = async text => {
    const a = await call({cmd: 'query', text});
    if (!a.ok) throw new Error(`${a.error} in ${text}`);
    return normalizeRows(a.rows);
  };
  const s = v => `'${String(v).replaceAll("'", "\\'")}'`;
  return {
    supports: () => true,
    async load(graph) {
      writeFileSync(join(dataDir, 'nodes.json'), JSON.stringify(graph.nodes));
      writeFileSync(join(dataDir, 'edges.json'), JSON.stringify(graph.edges));
      const t = performance.now();
      const a = await call({cmd: 'load', nodes: join(dataDir, 'nodes.json'), edges: join(dataDir, 'edges.json')});
      if (!a.ok) throw new Error(a.error);
      const loadMs = performance.now() - t;
      rmSync(join(dataDir, 'nodes.json'));
      rmSync(join(dataDir, 'edges.json'));
      const pings = [];
      for (let i = 0; i < 200; i++) { const p = performance.now(); await call({cmd: 'ping'}); pings.push(performance.now() - p); }
      pings.sort((x, y) => x - y);
      return {durability: 'in-memory (none)', importPath: 'UNWIND batches of 10000 with list parameters; index on N(id) created first', engineLoadMs: Math.round(a.ms), pipeRoundTripMedianMs: Math.round(pings[100] * 1000) / 1000};
    },
    diskBytes: () => null,
    childRssMB: () => Math.round(Number(execFileSync('ps', ['-o', 'rss=', '-p', String(child.pid)]).toString()) / 1024 * 10) / 10,
    // Relate's property index is scoped to a label: an unlabelled `(n {id: ...})` scans every node, so the anchor patterns of the shared
    // case texts get the label N here (the answers are identical, checked by hash).
    async query(c, seed) {
      return q(c.cypher(seed).replace(/\((\w+) \{id:/g, '($1:N {id:'));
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
      child.stdin.end();
      child.kill();
    },
  };
}
