// The query suite: each entry is an openCypher query for the engine and the SQL that must give the same answer over the
// harness's rows in PGlite. Ids are compared sorted in JavaScript (the databases' collations differ from the engine's order).
const cell = v => (v && typeof v === 'object' && 'node' in v ? v.node : v && typeof v === 'object' && 'edge' in v ? v.edge : v);
const byText = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
const sortedIds = rows => rows.map(r => r.id).sort(byText);

/** `pick(random, model)` supplies the parameters that depend on the graph (a start node, a tier). */
export function suite(source, random, model) {
  const modules = model.modules();
  const start = () => random.pick(modules.length ? modules : ['m0']);
  const starts = [start(), start(), start()];
  const tier = random.pick(['core', 'service', 'adapter', 'tool']);
  const lo = random.int(2000);
  const hi = lo + 1 + random.int(2000);
  const items = [
    {
      name: 'count of a node kind',
      text: 'MATCH (n:module) RETURN count(n)',
      got: a => a.rows[0][0],
      want: async db => (await db.query(`SELECT count(*)::int AS c FROM nodes WHERE source = $1 AND kind = 'module'`, [source]))[0].c,
    },
    {
      name: 'count of an edge kind',
      text: 'MATCH (a)-[r:imports]->(b) RETURN count(r)',
      got: a => a.rows[0][0],
      want: async db => (await db.query(`SELECT count(*)::int AS c FROM edges WHERE source = $1 AND kind = 'imports'`, [source]))[0].c,
    },
    {
      name: 'count of all nodes and edges',
      text: 'MATCH (n) RETURN count(n)',
      got: a => a.rows[0][0],
      want: async db => (await db.query(`SELECT count(*)::int AS c FROM nodes WHERE source = $1`, [source]))[0].c,
    },
    {
      name: `equality n.tier = ${tier}`,
      text: 'MATCH (n:module) WHERE n.tier = $t RETURN id(n) AS i', params: {t: tier},
      got: a => a.rows.map(r => cell(r[0])).sort(byText),
      want: async db => sortedIds(await db.query(`SELECT id FROM nodes WHERE source = $1 AND kind = 'module' AND props->>'tier' = $2`, [source, tier])),
    },
    {
      name: `range ${lo} <= n.loc < ${hi}`,
      text: 'MATCH (n:module) WHERE n.loc >= $lo AND n.loc < $hi RETURN count(n)', params: {lo, hi},
      got: a => a.rows[0][0],
      want: async db => (await db.query(`SELECT count(*)::int AS c FROM nodes WHERE source = $1 AND kind = 'module' AND (props->>'loc')::int >= $2 AND (props->>'loc')::int < $3`, [source, lo, hi]))[0].c,
    },
    {
      name: 'ORDER BY loc DESC, id LIMIT 7',
      text: 'MATCH (n:module) WHERE n.loc IS NOT NULL RETURN id(n) AS i, n.loc AS l ORDER BY l DESC, i LIMIT 7',
      got: a => a.rows.map(r => [cell(r[0]), r[1]]),
      want: async db => (await db.query(`SELECT id, (props->>'loc')::int AS loc FROM nodes WHERE source = $1 AND kind = 'module' AND props ? 'loc'`, [source]))
        .sort((x, y) => y.loc - x.loc || byText(x.id, y.id)).slice(0, 7).map(r => [r.id, r.loc]),
    },
    {
      name: 'out-degree by import edges, top 5',
      text: 'MATCH (a:module)-[r:imports]->(b) RETURN id(a) AS i, count(r) AS c ORDER BY c DESC, i LIMIT 5',
      got: a => a.rows.map(r => [cell(r[0]), r[1]]),
      want: async db => (await db.query(`SELECT src AS id, count(*)::int AS c FROM edges e JOIN nodes n ON n.source = e.source AND n.id = e.src WHERE e.source = $1 AND e.kind = 'imports' AND n.kind = 'module' GROUP BY src`, [source]))
        .sort((x, y) => y.c - x.c || byText(x.id, y.id)).slice(0, 5).map(r => [r.id, r.c]),
    },
    ...starts.map(s => ({
      name: `traversal 1..3 from ${s}`,
      text: 'MATCH (a) WHERE id(a) = $s MATCH (a)-[:imports*1..3]->(b) RETURN DISTINCT id(b) AS i ORDER BY i', params: {s},
      got: a => a.rows.map(r => cell(r[0])),
      want: async db => reachableSql(db, source, s, 3),
    })),
  ];
  return items;
}

export async function reachableSql(db, source, start, hops, kind = 'imports') {
  const rows = await db.query(
    `WITH RECURSIVE walk(id, depth) AS (
       SELECT dst, 1 FROM edges WHERE source = $1 AND src = $2 AND kind = $4
       UNION
       SELECT e.dst, w.depth + 1 FROM walk w JOIN edges e ON e.source = $1 AND e.src = w.id AND e.kind = $4 WHERE w.depth < $3
     ) SELECT DISTINCT id FROM walk`, [source, start, hops, kind]);
  return rows.map(r => r.id).sort(byText);
}

export const canonical = v => (Array.isArray(v) ? v.map(canonical) : v && typeof v === 'object' ? Object.fromEntries(Object.keys(v).sort().map(k => [k, canonical(v[k])])) : v);
export const same = (a, b) => JSON.stringify(canonical(a)) === JSON.stringify(canonical(b));

/**
 * Runs the suite on `ask(text, init)` (any session, cache or view) and compares each answer with PGlite's. Returns the
 * projected answers (for comparing engines with each other) and the first difference, as text with its context.
 */
export async function check({items, ask, db, context}) {
  const answers = [];
  for (const item of items) {
    const answer = await ask(item.text, item.params ? {params: item.params} : undefined);
    if (!answer.ok) return {answers, failure: `${context}: ${item.name}: the engine refused: ${answer.error}\n  query: ${item.text} ${JSON.stringify(item.params ?? {})}`};
    const got = item.got(answer);
    answers.push(got);
    if (db) {
      const want = await item.want(db);
      if (!same(got, want)) return {answers, failure: `${context}: ${item.name}: differs from PGlite\n  query: ${item.text} ${JSON.stringify(item.params ?? {})}\n  engine: ${JSON.stringify(got).slice(0, 400)}\n  pglite: ${JSON.stringify(want).slice(0, 400)}`};
    }
  }
  return {answers, failure: null};
}
