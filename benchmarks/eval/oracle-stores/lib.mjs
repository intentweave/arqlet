// Shared parts of the store baseline (#452 step 3): the synthetic graph, the case list, the seeded write plan, the
// metrics writer and small statistics. Evaluation only; external stores are pinned in benchmarks/eval/oracle-stores/package.json.
//
// Graph: N nodes (kinds service, database, queue, function) and 1.5 N edges (kinds calls, reads, writes), endpoints uniform
// random from mulberry32 with seed 7. Flat, no containment: containment is
// not comparable across stores. Self-loops and parallel edges occur (a few per 100k edges).
import {appendFileSync, writeFileSync} from 'node:fs';
import {createHash} from 'node:crypto';
import {execFileSync} from 'node:child_process';
import os from 'node:os';

export const NODE_KINDS = ['service', 'database', 'queue', 'function'];
export const EDGE_KINDS = ['calls', 'reads', 'writes'];
export const GRAPH_SEED = 7;
export const WRITE_SEED = 11;
export const SEED_NODE_SEED = 5;

/** mulberry32: a 32-bit generator with integer arithmetic only (an LCG over doubles loses its low bits above 2^53). */
export function lcg(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export function makeGraph(n) {
  const next = lcg(GRAPH_SEED);
  const nodes = new Array(n);
  for (let i = 0; i < n; i++) nodes[i] = {id: `n${i}`, kind: NODE_KINDS[i % 4], label: `Node ${i}`};
  const m = Math.round(n * 1.5);
  const edges = new Array(m);
  for (let i = 0; i < m; i++) {
    edges[i] = {id: `e${i}`, kind: EDGE_KINDS[Math.floor(next() * 3)], source: `n${Math.floor(next() * n)}`, target: `n${Math.floor(next() * n)}`};
  }
  return {nodes, edges};
}

/** Seed nodes for the traversal cases and the expands: fixed by SEED_NODE_SEED, so every store gets the same ones. */
export function seedNodes(n, count = 8) {
  const next = lcg(SEED_NODE_SEED);
  return Array.from({length: count}, () => `n${Math.floor(next() * n)}`);
}

/** The scale cases. `cypher(s)` is the text for the stores that read Cypher; SQL stores have their own text per id. */
export const CASES = [
  {id: 'point', group: 'lookup', seeded: true, cypher: s => `MATCH (n {id: '${s}'}) RETURN n.id, n.kind, n.label`},
  {id: 'hop1', group: 'traversal', seeded: true, cypher: s => `MATCH (s {id: '${s}'})-[]-(m) WHERE m.id <> '${s}' RETURN count(DISTINCT m)`},
  {id: 'hop2', group: 'traversal', seeded: true, cypher: s => `MATCH (s {id: '${s}'})-[*1..2]-(m) WHERE m.id <> '${s}' RETURN count(DISTINCT m)`},
  {id: 'hop3', group: 'traversal', seeded: true, cypher: s => `MATCH (s {id: '${s}'})-[*1..3]-(m) WHERE m.id <> '${s}' RETURN count(DISTINCT m)`},
  {id: 'typed2', group: 'traversal', seeded: true, cypher: s => `MATCH (a {id: '${s}'})-[r1]->(b)-[r2]->(c) WHERE r1.kind = 'calls' AND r2.kind = 'reads' RETURN count(*)`},
  {id: 'scan-filter', group: 'scan', cypher: () => `MATCH (n) WHERE n.kind = 'database' AND n.label ENDS WITH '7' RETURN count(n)`},
  {id: 'agg-node-kind', group: 'aggregation', cypher: () => `MATCH (n) RETURN n.kind AS k, count(*) AS c ORDER BY k`},
  {id: 'agg-edge-kind', group: 'aggregation', cypher: () => `MATCH (a)-[r]->(b) RETURN r.kind AS k, count(*) AS c ORDER BY k`},
  {id: 'agg-degree-top', group: 'aggregation', cypher: () => `MATCH (a)-[]->(b) RETURN a.id AS id, count(*) AS d ORDER BY d DESC, id LIMIT 5`},
];

export function hashRows(rows) {
  return createHash('sha1').update(JSON.stringify(rows)).digest('hex').slice(0, 12);
}

/** Rows as arrays of plain numbers and strings (bigint to number), so hashes can be compared across stores. */
export function normalizeRows(rows) {
  return rows.map(r => r.map(v => (typeof v === 'bigint' ? Number(v) : v)));
}

/**
 * The seeded write plan: `count` writes, round-robin add node, add edge, set property, delete edge, against the nodes and edges
 * of one context (so the writes touch what the context session holds). Ids of added elements: wN (node), weN (edge).
 */
export function writePlan(ctx, count = 40) {
  const next = lcg(WRITE_SEED);
  const pick = list => list[Math.floor(next() * list.length)];
  const nodeIds = ctx.nodes.map(n => n.id);
  const liveEdges = ctx.edges.map(e => e.id);
  const ends = new Map(ctx.edges.map(e => [e.id, e]));
  const plan = [];
  for (let i = 0; i < count; i++) {
    switch (i % 4) {
      case 0: plan.push({type: 'addNode', id: `w${i}`, kind: 'service', label: `Added ${i}`}); break;
      case 1: plan.push({type: 'addEdge', id: `we${i}`, kind: 'calls', source: pick(nodeIds), target: pick(nodeIds)}); break;
      case 2: plan.push({type: 'setProp', id: pick(nodeIds), key: 'owner', value: `o${i}`}); break;
      default: {
        if (!liveEdges.length) { plan.push({type: 'addNode', id: `w${i}`, kind: 'queue', label: `Added ${i}`}); break; }
        const at = Math.floor(next() * liveEdges.length);
        const id = liveEdges.splice(at, 1)[0];
        plan.push({type: 'deleteEdge', id, source: ends.get(id).source, target: ends.get(id).target});
      }
    }
  }
  return plan;
}

/** The Cypher an Arqlet `queryWrite` takes for one write (the change extraction of ADR 0039). */
export function writeCypher(w) {
  switch (w.type) {
    case 'addNode': return `CREATE (:${w.kind} {id: '${w.id}', label: '${w.label}'})`;
    case 'addEdge': return `MATCH (a {id: '${w.source}'}), (b {id: '${w.target}'}) CREATE (a)-[:${w.kind} {id: '${w.id}'}]->(b)`;
    case 'setProp': return `MATCH (n {id: '${w.id}'}) SET n.${w.key} = '${w.value}'`;
    case 'deleteEdge': return `MATCH ()-[r {id: '${w.id}'}]->() DELETE r`;
    default: throw new Error(`unknown write ${w.type}`);
  }
}

export function stats(values) {
  const v = [...values].sort((a, b) => a - b);
  if (!v.length) return null;
  const q = p => v[Math.min(v.length - 1, Math.floor(p * v.length))];
  const r = x => Math.round(x * 1000) / 1000;
  return {n: v.length, median: r(v.length % 2 ? v[(v.length - 1) / 2] : (v[v.length / 2 - 1] + v[v.length / 2]) / 2), min: r(v[0]), max: r(v[v.length - 1]), p90: r(q(0.9))};
}

export const ms = () => performance.now();
export const rssMB = () => Math.round(process.memoryUsage().rss / 1048576 * 10) / 10;

/** Time `fn` once; returns [result, milliseconds]. */
export async function timed(fn) {
  const t = performance.now();
  const r = await fn();
  return [r, performance.now() - t];
}

function git(args) {
  try { return execFileSync('git', args, {encoding: 'utf8', cwd: import.meta.dirname}).trim(); } catch { return null; }
}

export function machineInfo() {
  const status = git(['status', '--porcelain', '--', ':!benchmarks/results']) ?? '';
  return {
    machine: `${os.cpus()[0]?.model ?? '?'}, ${os.cpus().length} cores, ${Math.round(os.totalmem() / 2 ** 30)} GB, ${os.platform()} ${os.release()}`,
    node: process.version,
    revision: git(['rev-parse', '--short', 'HEAD']),
    treeClean: status === '',
    loadavgAtStart: os.loadavg().map(x => Math.round(x * 100) / 100),
  };
}

/** Appends one JSON object per line to the file; every line is flushed at once, so a killed run keeps what it measured. */
export class Sink {
  constructor(path, base) {
    this.path = path;
    this.base = base;
    if (path) writeFileSync(path, '');
  }
  put(row) {
    const line = JSON.stringify({...this.base, ...row, loadavg: os.loadavg().map(x => Math.round(x * 100) / 100)});
    if (this.path) appendFileSync(this.path, line + '\n');
    else console.log(line);
  }
}

import {statSync, readdirSync, existsSync} from "node:fs";
import {join} from "node:path";

/** Bytes of a file or of a directory tree (null when missing). */
export function dirSize(path) {
  if (!existsSync(path)) return null;
  const s = statSync(path);
  if (!s.isDirectory()) return s.size;
  return readdirSync(path).reduce((sum, f) => sum + (dirSize(join(path, f)) ?? 0), 0);
}

import {createWriteStream} from 'node:fs';
import {once} from 'node:events';

/** Writes the lines (an iterable of strings) to a file, in chunks. */
export async function writeLines(path, lines) {
  const out = createWriteStream(path);
  let buf = [];
  for (const r of lines) {
    buf.push(r);
    if (buf.length >= 20000) { if (!out.write(buf.join('\n') + '\n')) await once(out, 'drain'); buf = []; }
  }
  if (buf.length) out.write(buf.join('\n') + '\n');
  out.end();
  await once(out, 'finish');
}
