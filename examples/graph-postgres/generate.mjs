// A generated code-dependency-like graph (no real data): packages contain modules, modules import modules (mostly inside
// the package, some across), with properties on every module. Deterministic for a seed. Also a writer that loads it into
// the tables and publishes later revisions as the database's own transactions would.
import {createHash} from 'node:crypto';

function rng(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const TIERS = ['core', 'service', 'adapter', 'tool'];

/** `{nodes: [{id, kind, label, parentId, props}], edges: [{id, source, target, kind, props}]}` with `modules` modules. */
export function generate({modules = 50_000, seed = 1} = {}) {
  const random = rng(seed);
  const packages = Math.max(2, Math.round(modules / 40));
  const nodes = [];
  const edges = [];
  for (let p = 0; p < packages; p++) nodes.push({id: `p${p}`, kind: 'package', label: `package ${p}`, parentId: null, props: {}});
  const members = Array.from({length: packages}, () => []);
  for (let i = 0; i < modules; i++) {
    const p = Math.floor(random() * packages);
    members[p].push(i);
    nodes.push({
      id: `m${i}`, kind: 'module', label: `module ${i}`, parentId: `p${p}`,
      props: {tier: TIERS[Math.floor(random() * TIERS.length)], loc: 20 + Math.floor(random() ** 3 * 4000), owner: `team-${Math.floor(random() * 40)}`},
    });
  }
  const packageOf = i => nodes[packages + i].parentId.slice(1);
  let e = 0;
  for (let i = 0; i < modules; i++) {
    const out = 1 + Math.floor(random() * 3);
    for (let k = 0; k < out; k++) {
      const local = random() < 0.8 ? members[packageOf(i)] : null;
      const to = local ? local[Math.floor(random() * local.length)] : Math.floor(random() * modules);
      edges.push({id: `e${e++}`, source: `m${i}`, target: `m${to}`, kind: random() < 0.06 ? 'tests' : 'imports', props: {weight: 1 + Math.floor(random() * 5)}});
    }
  }
  return {nodes, edges};
}

const chunks = (list, size) => Array.from({length: Math.ceil(list.length / size)}, (_, i) => list.slice(i * size, (i + 1) * size));
const digest = text => createHash('md5').update(text).digest('hex');

async function upsertRows(t, source, data) {
  for (const part of chunks(data.nodes ?? [], 5000)) {
    await t.query(
      `INSERT INTO nodes (source, id, kind, label, parent_id, props)
       SELECT $1, id, kind, label, parent_id, props FROM jsonb_to_recordset($2::jsonb)
         AS r(id text, kind text, label text, parent_id text, props jsonb)
       ON CONFLICT (source, id) DO UPDATE SET kind = EXCLUDED.kind, label = EXCLUDED.label,
         parent_id = EXCLUDED.parent_id, props = EXCLUDED.props`,
      [source, JSON.stringify(part.map(n => ({id: n.id, kind: n.kind, label: n.label, parent_id: n.parentId, props: n.props})))]);
  }
  for (const part of chunks(data.edges ?? [], 5000)) {
    await t.query(
      `INSERT INTO edges (source, id, src, dst, kind, props)
       SELECT $1, id, src, dst, kind, props FROM jsonb_to_recordset($2::jsonb)
         AS r(id text, src text, dst text, kind text, props jsonb)
       ON CONFLICT (source, id) DO UPDATE SET src = EXCLUDED.src, dst = EXCLUDED.dst, kind = EXCLUDED.kind, props = EXCLUDED.props`,
      [source, JSON.stringify(part.map(x => ({id: x.id, src: x.source, dst: x.target, kind: x.kind, props: x.props})))]);
  }
}

/** Replaces the source with `graph` as revision 1. */
export async function load(db, source, graph) {
  await db.tx(async t => {
    for (const table of ['edges', 'nodes', 'revisions']) await t.query(`DELETE FROM ${table} WHERE source = $1`, [source]);
    await upsertRows(t, source, graph);
    await t.query(`INSERT INTO revisions (source, revision, key) VALUES ($1, 1, $2)`, [source, digest(`${source}:1:${graph.nodes.length}:${graph.edges.length}`)]);
  }, {isolation: 'READ COMMITTED'});
}

/**
 * One writer transaction: a revision that upserts and deletes rows. An empty change still moves the revision number but keeps
 * the content key (the case `latestKey` serves without a read); any other change moves the key.
 */
export async function publish(db, source, {nodes = [], edges = [], deleteNodes = [], deleteEdges = []} = {}) {
  return db.tx(async t => {
    const [{revision, key}] = await t.query(`SELECT revision, key FROM revisions WHERE source = $1 FOR UPDATE`, [source]);
    await upsertRows(t, source, {nodes, edges});
    if (deleteEdges.length) await t.query(`DELETE FROM edges WHERE source = $1 AND id = ANY($2)`, [source, deleteEdges]);
    if (deleteNodes.length) await t.query(`DELETE FROM nodes WHERE source = $1 AND id = ANY($2)`, [source, deleteNodes]);
    const changed = nodes.length + edges.length + deleteNodes.length + deleteEdges.length > 0;
    const next = Number(revision) + 1;
    const nextKey = changed ? digest(`${key}:${JSON.stringify({nodes, edges, deleteNodes, deleteEdges})}`) : key;
    await t.query(`UPDATE revisions SET revision = $2, key = $3 WHERE source = $1`, [source, next, nextKey]);
    return {revision: next, key: nextKey};
  }, {isolation: 'READ COMMITTED'});
}
