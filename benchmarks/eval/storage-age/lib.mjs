// Shared parts of the storage-adapter measurement (ADR 0042 section 9): the PostgreSQL client, the docker helper, the loaders,
// the seeded change plans. Evaluation only. The graph and the seeds are those of benchmarks/eval/oracle-stores/lib.mjs.
import {createRequire} from 'node:module';
import {execFileSync} from 'node:child_process';
import {readFileSync, mkdirSync, rmSync} from 'node:fs';
import {join} from 'node:path';
import {EDGE_KINDS, NODE_KINDS, WRITE_SEED, lcg, makeGraph, writeLines} from '../oracle-stores/lib.mjs';

export {EDGE_KINDS, NODE_KINDS, WRITE_SEED, lcg, makeGraph};
export * from '../oracle-stores/lib.mjs';

const root = join(import.meta.dirname, '../../..');
export const dataRoot = join(root, 'target/age-eval/data');
const require = createRequire(join(root, 'target/age-eval/'));
export const pg = require('pg');
export const pgVersion = require('pg/package.json');

export const SINCE_SEED = 13;
export const SINCE_RANGE = 1000; // since is uniform over 0..999: one value is 0.1 % of the edges
export const CONN = {host: '127.0.0.1', port: 5455, user: 'postgres', password: 'arqlet-age-eval'};
export const CONTAINER = 'arqlet-age';
export const GRAPH = 'arq';

export const sqlFile = (name, vars = {}) =>
  readFileSync(join(import.meta.dirname, name), 'utf8').replace(/\{\{(\w+)\}\}/g, (_, k) => String(vars[k]));

export function docker(...args) {
  return execFileSync('docker', args, {encoding: 'utf8', maxBuffer: 1 << 28});
}

/** A connected client; `age` loads the AGE library and puts ag_catalog on the search path. */
export async function connect(database, {age = false} = {}) {
  const client = new pg.Client({...CONN, database});
  await client.connect();
  if (age) await client.query(`LOAD 'age'; SET search_path = ag_catalog, "$user", public;`);
  return client;
}

/** The edge property since of every edge, from its own generator (seed 13), so the graph's generator is not disturbed. */
export function sinceValues(m) {
  const next = lcg(SINCE_SEED);
  const v = new Int32Array(m);
  for (let i = 0; i < m; i++) v[i] = Math.floor(next() * SINCE_RANGE);
  return v;
}

/** Copies a generated file into the container and COPYs it server-side (text format, tab separated). */
export async function copyFile(client, table, columns, lines, name) {
  const dir = join(dataRoot, 'tmp');
  mkdirSync(dir, {recursive: true});
  const local = join(dir, name);
  await writeLines(local, lines);
  docker('exec', CONTAINER, 'mkdir', '-p', '/tmp/arqlet-eval');
  docker('cp', local, `${CONTAINER}:/tmp/arqlet-eval/${name}`);
  const r = await client.query(`COPY ${table} (${columns}) FROM '/tmp/arqlet-eval/${name}'`);
  docker('exec', CONTAINER, 'rm', '-f', `/tmp/arqlet-eval/${name}`);
  rmSync(local, {force: true});
  return r.rowCount;
}

/**
 * A seeded change of `count` elements against a universe (candidate nodes and edges). Round robin over twelve slots:
 * 2 add node, 4 add edge, 2 set node label, 2 set edge since, 1 remove edge, 1 remove node (which removes its edges, so the
 * store's change rows can exceed `count`). The state keeps what is dead, so successive plans do not touch removed elements.
 */
export function makePlanner(graph) {
  const next = lcg(WRITE_SEED);
  const deadNodes = new Set();
  const deadEdges = new Set();
  const incident = new Map(); // node id -> edge ids (of the original graph)
  for (const e of graph.edges) {
    for (const x of [e.source, e.target]) {
      if (!incident.has(x)) incident.set(x, []);
      incident.get(x).push(e.id);
    }
  }
  const slots = ['addNode', 'addNode', 'addEdge', 'addEdge', 'addEdge', 'addEdge', 'setNode', 'setNode', 'setEdge', 'setEdge', 'removeEdge', 'removeNode'];
  return function plan(universe, count, tag) {
    const out = {addNodes: [], addEdges: [], setNodes: [], setEdges: [], removeEdges: [], removeNodes: []};
    const touched = new Set();
    const pick = list => list[Math.floor(next() * list.length)];
    const liveNode = () => { for (let t = 0; t < 200; t++) { const x = pick(universe.nodes); if (!deadNodes.has(x)) return x; } return null; };
    const liveEdge = () => { for (let t = 0; t < 200; t++) { const x = pick(universe.edges); if (!deadEdges.has(x) && !touched.has(x)) return x; } return null; };
    // Removals first, so that the other slots can avoid what they take along.
    const nRemoveNodes = Math.floor(count / 12) + (count % 12 > 11 ? 1 : 0);
    for (let i = 0; i < nRemoveNodes; i++) {
      const x = liveNode();
      if (x === null) break;
      deadNodes.add(x);
      out.removeNodes.push(x);
      for (const eid of incident.get(x) ?? []) deadEdges.add(eid);
    }
    for (let i = 0; i < count; i++) {
      const slot = slots[i % 12];
      switch (slot) {
        case 'addNode': out.addNodes.push({id: `w${tag}n${i}`, kind: NODE_KINDS[i % 4], label: `Added ${i}`}); break;
        case 'addEdge': {
          const a = liveNode(), b = liveNode();
          if (a !== null && b !== null) out.addEdges.push({id: `w${tag}e${i}`, kind: EDGE_KINDS[i % 3], src: a, dst: b, since: i % SINCE_RANGE});
          break;
        }
        case 'setNode': { const x = liveNode(); if (x !== null && !touched.has(x)) { touched.add(x); out.setNodes.push({id: x, label: `Set ${tag} ${i}`}); } break; }
        case 'setEdge': { const x = liveEdge(); if (x !== null) { touched.add(x); out.setEdges.push({id: x, since: (i * 7) % SINCE_RANGE}); } break; }
        case 'removeEdge': { const x = liveEdge(); if (x !== null) { touched.add(x); deadEdges.add(x); out.removeEdges.push(x); } break; }
        default: break;
      }
    }
    return out;
  };
}

export const planElements = p => p.addNodes.length + p.addEdges.length + p.setNodes.length + p.setEdges.length + p.removeEdges.length + p.removeNodes.length;

/** The Cypher statements of a plan (for the AGE writes): one statement per element. The ids are generated and safe. */
export function planCypher(plan, kinds) {
  const out = [];
  const q = (text) => out.push(text);
  for (const n of plan.addNodes) q(`CREATE (:${n.kind} {id: '${n.id}', label: '${n.label}'})`);
  for (const e of plan.addEdges) q(`MATCH (a), (b) WHERE a.id = '${e.src}' AND b.id = '${e.dst}' CREATE (a)-[:${e.kind} {id: '${e.id}', since: ${e.since}}]->(b)`);
  for (const n of plan.setNodes) q(`MATCH (n) WHERE n.id = '${n.id}' SET n.label = '${n.label}'`);
  for (const e of plan.setEdges) q(`MATCH ()-[e]->() WHERE e.id = '${e.id}' SET e.since = ${e.since}`);
  for (const id of plan.removeEdges) q(`MATCH ()-[e]->() WHERE e.id = '${id}' DELETE e`);
  for (const id of plan.removeNodes) q(`MATCH (n) WHERE n.id = '${id}' DETACH DELETE n`);
  return out;
}

export const cypherSql = (text, columns) => `SELECT * FROM cypher('${GRAPH}', $$ ${text} $$) AS (${columns.map(c => `${c} agtype`).join(', ')})`;
/** Agtype text of a scalar to a JS value (the driver returns scalars only). */
export const unag = v => (v === null ? null : JSON.parse(v));
