// LadybugDB (the Kuzu line), npm package @ladybugdb/core, embedded, persistent columnar storage, Cypher.
// One node table N(id, kind, label, owner) and one rel table E(FROM N TO N, id, kind), bulk-loaded with COPY from CSV files.
import {Database, Connection} from '@ladybugdb/core';
import {mkdirSync, rmSync, writeFileSync, createWriteStream} from 'node:fs';
import {join} from 'node:path';
import {once} from 'node:events';
import {CASES, dirSize, normalizeRows} from './lib.mjs';
import pkg from './node_modules/@ladybugdb/core/package.json' with {type: 'json'};

export const info = {
  name: 'ladybug',
  setup: 'B/C',
  version: () => `@ladybugdb/core ${pkg.version}`,
  license: 'MIT',
  source: 'https://github.com/LadybugDB/ladybug (npm @ladybugdb/core)',
  isArqlet: false,
};

async function csv(path, rows) {
  const out = createWriteStream(path);
  let buf = [];
  for (const r of rows) {
    buf.push(r);
    if (buf.length >= 20000) { if (!out.write(buf.join('\n') + '\n')) await once(out, 'drain'); buf = []; }
  }
  if (buf.length) out.write(buf.join('\n') + '\n');
  out.end();
  await once(out, 'finish');
}

export async function open({dataDir}) {
  rmSync(dataDir, {recursive: true, force: true});
  mkdirSync(dataDir, {recursive: true});
  const db = new Database(join(dataDir, 'db'));
  const conn = new Connection(db);
  const q = async text => {
    const r = await conn.query(text);
    const res = Array.isArray(r) ? r[r.length - 1] : r;
    const rows = await res.getAll();
    res.close?.();
    return rows.map(o => Object.values(o));
  };
  const s = v => `'${String(v).replaceAll("'", "\\'")}'`;
  return {
    supports: () => true,
    async load(graph) {
      await q('CREATE NODE TABLE N(id STRING PRIMARY KEY, kind STRING, label STRING, owner STRING)');
      await q('CREATE REL TABLE E(FROM N TO N, id STRING, kind STRING)');
      const t = performance.now();
      await csv(join(dataDir, 'nodes.csv'), graph.nodes.map(x => `${x.id},${x.kind},${x.label},`));
      await csv(join(dataDir, 'edges.csv'), graph.edges.map(x => `${x.source},${x.target},${x.id},${x.kind}`));
      const csvMs = performance.now() - t;
      await q(`COPY N FROM '${join(dataDir, 'nodes.csv')}' (HEADER=false)`);
      await q(`COPY E FROM '${join(dataDir, 'edges.csv')}' (HEADER=false)`);
      rmSync(join(dataDir, 'nodes.csv'));
      rmSync(join(dataDir, 'edges.csv'));
      return {csvWriteMs: Math.round(csvMs), importPath: 'COPY FROM csv (the csv write time is included in loadMs)'};
    },
    diskBytes: dir => dirSize(dir),
    async query(c, seed) {
      return normalizeRows(await q(c.cypher(seed)));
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
      await conn.close();
      await db.close();
    },
  };
}
