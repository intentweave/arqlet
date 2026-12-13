// The store side of query continuation (ADR 0052, proposed; provisional): runs a "reach" step plan in SQL, with one recursive query,
// and answers the rows the engine would otherwise find by loading blocks and repeating its walk. Not wired to the engine (the engine
// part is not built); the meaning of the plan is defined by `reachOracle` in `oracle.mjs`, a plain walk over the graph.
//
//   adapter.continue(plan, {revision, limit, after, maxNew})
//     -> {ok: true, revision, rows: [{id, level, kind}], more?: {after: {level, id}}, ran: {statements, levels}}
//      | {ok: false, error: 'stale', storeRevision} | {ok: false, error: 'unsupported', reason} | {ok: false, error: 'tooLarge', size}
//
// The plan: {op: 'reach', from: [{id, level}], direction: 'out' | 'in', types: [kind] | null, hops, endKinds?: [kind]}.
// Rows: the nodes reached by at least one hop within `hops` (a hop: an edge of an allowed type, in `direction`, to a node the store has),
// each once at its least level, in (level, id by UTF-8 bytes) order. The statement is one recursive query; `levels` is the deepest level
// of the whole result (before `endKinds`, `after` and `limit`) beyond the least level of `from`.

export const MAX_HOPS = 64;

/** The statement for a direction, by the column the walk leaves from and the one it arrives at; the harness checks that it reads indexes. */
export const SQL = Object.fromEntries([['out', 'source', 'target'], ['in', 'target', 'source']].map(([direction, from, to]) => [direction, `
WITH RECURSIVE reach(id, level, hopped) AS (
  SELECT e.id, json_extract(s.value, '$.level'), 0 FROM json_each(?) s JOIN entities e ON e.id = json_extract(s.value, '$.id')
  UNION
  SELECT r.${to}, reach.level + 1, 1
    FROM reach JOIN relationships r ON r.${from} = reach.id JOIN entities t ON t.id = r.${to}
    WHERE reach.level < ? AND (? IS NULL OR r.kind IN (SELECT value FROM json_each(?)))),
found(id, level, kind, deepest) AS (
  SELECT reach.id, MIN(reach.level), e.kind, MAX(MIN(reach.level)) OVER () FROM reach JOIN entities e ON e.id = reach.id
  WHERE reach.hopped = 1 GROUP BY reach.id)
SELECT id, level, kind, deepest FROM found
WHERE (? IS NULL OR kind IN (SELECT value FROM json_each(?))) AND (level > ? OR (level = ? AND id > ?))
ORDER BY level, id LIMIT ?`]));

const refuse = reason => ({ok: false, error: 'unsupported', reason});

/** Why `plan` is not one this store runs, or null. */
export function unsupported(plan) {
  if (plan?.op !== 'reach') return `unknown op ${JSON.stringify(plan?.op)}`;
  if (plan.direction !== 'out' && plan.direction !== 'in') return `direction ${JSON.stringify(plan.direction)}`;
  if (!Number.isInteger(plan.hops) || plan.hops < 1 || plan.hops > MAX_HOPS) return `hops must be 1 to ${MAX_HOPS}`;
  if (!Array.isArray(plan.from) || plan.from.length === 0) return 'from must be a non-empty list';
  if (!plan.from.every(f => typeof f?.id === 'string' && Number.isInteger(f.level) && f.level >= 0 && f.level < plan.hops)) return 'from: {id, level < hops}';
  for (const key of ['types', 'endKinds']) {
    const list = plan[key];
    if (list !== undefined && list !== null && !(Array.isArray(list) && list.every(k => typeof k === 'string'))) return `${key} must be a list of kinds`;
  }
  return null;
}

/** @param {import('./store.mjs').GraphStore} store */
export function createContinuation(store) {
  return function run(plan, {revision, limit, after, maxNew} = {}) {
    const why = unsupported(plan);
    if (why) return refuse(why);
    if (limit !== undefined && !(Number.isInteger(limit) && limit > 0)) return refuse('limit must be a positive integer');
    let began = false;
    try {
      store.db.exec('BEGIN');
      began = true;
      const current = store.revision();
      if (revision !== undefined && revision !== current) return {ok: false, error: 'stale', storeRevision: current};
      const kinds = plan.endKinds ? JSON.stringify(plan.endKinds) : null;
      const types = plan.types ? JSON.stringify(plan.types) : null;
      const least = Math.min(...plan.from.map(f => f.level));
      // A cursor of level -1 is "from the start": no level sorts below it.
      const found = store.prepare(SQL[plan.direction]).all(
        JSON.stringify(plan.from), plan.hops, types, types, kinds, kinds,
        after?.level ?? -1, after?.level ?? -1, after?.id ?? '', limit === undefined ? -1 : limit + 1);
      let more;
      if (limit !== undefined && found.length > limit) {
        found.length = limit;
        more = {after: {level: found[limit - 1].level, id: found[limit - 1].id}};
      }
      if (maxNew !== undefined && found.length > maxNew) return {ok: false, error: 'tooLarge', size: found.length};
      // `deepest` is the same on every row; a page with no row (a cursor past the end) reports no levels, which is that page's and not the walk's.
      const rows = found.map(({id, level, kind}) => ({id, level, kind}));
      return {ok: true, revision: current, rows, ...(more && {more}), ran: {statements: 1, levels: found.length ? found[0].deepest - least : 0}};
    } catch (error) {
      return {ok: false, error: `adapter: ${error.message}`};
    } finally {
      if (began) store.db.exec('COMMIT');
    }
  };
}
