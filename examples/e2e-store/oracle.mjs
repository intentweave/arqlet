// An independent oracle for the scope semantics of ADR 0043 (steps 1, 5a and 5b): a plain walk over the canonical graph the
// store was loaded from, written without the engine and without the adapter. It computes the members of a scope, the edges among
// them, and the cut (every edge of a followed kind with exactly one member end, once, with the member's side and the kind of end).
//
//   const expected = expectedScope(world.graph, {kind: 'neighbourhood', anchors: ['a'], hops: 2});
//   assertScope(expected, answer)   // answer: {graph: {nodes, edges}, boundary, boundaryCounts} of an open or expand
import assert from 'node:assert/strict';

const MAX = Number.MAX_SAFE_INTEGER;

/** The ids of the members of `scope` in `graph` (a Set), by walks that share nothing with the engine. */
export function membersOf(graph, scope) {
  const ids = new Set(graph.nodes.map(n => n.id));
  const kindOf = new Map(graph.nodes.map(n => [n.id, n.kind]));
  // Resolved neighbours only: an edge to an id the store lacks, or with no target, is never walked.
  const incident = new Map();
  const add = (from, edge, other) => { if (!incident.has(from)) incident.set(from, []); incident.get(from).push({edge, other, out: edge.source === from}); };
  for (const e of graph.edges) {
    if (!ids.has(e.source) || e.target === null || !ids.has(e.target)) continue;
    add(e.source, e, e.target);
    if (e.target !== e.source) add(e.target, e, e.source);
  }
  const walk = (starts, hops, {direction = 'both', edgeTypes = null, only = () => true} = {}) => {
    const depth = new Map(starts.map(id => [id, 0]));
    let frontier = [...depth.keys()];
    for (let d = 0; d < hops && frontier.length; d++) {
      const next = [];
      for (const id of frontier) {
        for (const {edge, other, out} of incident.get(id) ?? []) {
          if (direction === 'out' && !out) continue;
          if (direction === 'in' && out && edge.source !== edge.target) continue;
          if (edgeTypes && !edgeTypes.includes(edge.kind)) continue;
          if (depth.has(other) || !only(other)) continue;
          depth.set(other, d + 1);
          next.push(other);
        }
      }
      frontier = next;
    }
    return depth;
  };

  if (scope.kind === 'neighbourhood') {
    for (const a of scope.anchors) assert.ok(ids.has(a), `oracle: unknown anchor ${a}`);
    return new Set(walk(scope.anchors, scope.hops, scope).keys());
  }
  if (scope.kind === 'subtree') {
    assert.ok(ids.has(scope.root), `oracle: unknown root ${scope.root}`);
    const children = new Map();
    for (const n of graph.nodes) if (n.parentId) children.set(n.parentId, [...children.get(n.parentId) ?? [], n.id]);
    const members = new Set([scope.root]);
    let level = [scope.root];
    for (let d = 0; d < (scope.depth ?? MAX) && level.length; d++) {
      level = level.flatMap(id => children.get(id) ?? []);
      for (const id of level) members.add(id);
    }
    return members;
  }
  if (scope.kind === 'labels') {
    const kinds = new Set(scope.kinds);
    if (!scope.anchors) return new Set(graph.nodes.filter(n => kinds.has(n.kind)).map(n => n.id));
    // A path runs over nodes of the kinds only; an anchor starts the walk whatever its kind and is a member only if it is of the kinds.
    const reached = walk(scope.anchors, scope.hops ?? 1, {only: id => kinds.has(kindOf.get(id))});
    return new Set([...reached.keys()].filter(id => kinds.has(kindOf.get(id))));
  }
  throw Error(`oracle: scope kind ${scope.kind}`);
}

/** The expected state of `scope`: members, internal edge ids, the cut as sorted keys, and the counts of the cut per member, side and end. */
export function expectedScope(graph, scope) {
  const members = membersOf(graph, scope);
  const ids = new Set(graph.nodes.map(n => n.id));
  const nodes = [...members].sort();
  const edges = [];
  const boundary = [];
  // The cut holds the edges of the kinds the scope follows (#716): with `edgeTypes`, an edge of another kind across the cut is no
  // open end; edges among members keep every kind.
  const followed = scope.edgeTypes ?? scope.expand?.edgeTypes ?? null;
  for (const e of graph.edges) {
    const source = members.has(e.source);
    const target = e.target !== null && members.has(e.target);
    if (source && target) { edges.push(e.id); continue; }
    if (!source && !target) continue;
    if (followed && !followed.includes(e.kind)) continue;
    const member = source ? e.source : e.target;
    const other = source ? e.target : e.source;
    const end = other === null ? 'noTarget' : ids.has(other) ? 'stub' : 'unresolved';
    boundary.push({edge: e.id, member, direction: source ? 'out' : 'in', end, other: end === 'noTarget' ? null : other});
  }
  const counts = new Map();
  for (const b of boundary) { const k = `${b.member}|${b.direction}|${b.end}`; counts.set(k, (counts.get(k) ?? 0) + 1); }
  return {
    members: nodes, edges: edges.sort(), boundary: boundary.map(keyOf).sort(),
    counts: [...counts].map(([k, count]) => ({k, count})).sort((a, b) => (a.k < b.k ? -1 : 1)),
    stubs: [...new Set(boundary.filter(b => b.end === 'stub').map(b => b.other))].sort(),
  };
}

const keyOf = b => `${b.edge}|${b.member}|${b.direction}|${b.end}|${b.other ?? ''}`;

/**
 * Compares what a session states with the oracle: members and internal edges, every cut edge once with its side and kind of end,
 * the counts that sum to the list, and the far ends (every stub the oracle names is a stub of the answer, with the reason `boundary`).
 */
export function assertScope(expected, {graph, boundary, boundaryCounts, stubs}, label = 'scope') {
  assert.deepEqual(graph.nodes.map(n => n.id).sort(), expected.members, `${label}: members`);
  assert.deepEqual(graph.edges.map(e => e.id).sort(), expected.edges, `${label}: internal edges`);
  assert.deepEqual(boundary.map(keyOf).sort(), expected.boundary, `${label}: cut edges`);
  assert.equal(new Set(boundary.map(b => b.edge)).size, boundary.length, `${label}: every cut edge once`);
  assert.deepEqual(boundaryCounts.map(c => ({k: `${c.node}|${c.direction}|${c.end}`, count: c.count})).sort((a, b) => (a.k < b.k ? -1 : 1)),
    expected.counts, `${label}: counts of the cut`);
  if (stubs) {
    const far = stubs.filter(s => s.reasons.includes('boundary')).map(s => s.id).sort();
    assert.deepEqual(far, expected.stubs, `${label}: far ends of the cut are stubs`);
  }
}

/**
 * The display fields (ADR 0049 section 3) a scene must carry once everything is loaded, from the graph the store was loaded from: per node and route
 * of a kind the lens names, the keys with the element's value, `null` where it has none, and nothing missing. Elements of other kinds have no `fields`.
 * Returns `{id: fields | undefined}` per side for the elements of `scene`.
 */
export function expectedFields(graph, fields, scene) {
  const side = (elements, on, list) => {
    const byId = new Map(graph[list].map(e => [e.id, e]));
    return Object.fromEntries(elements.map(e => {
      const keys = fields[on]?.[e.kind];
      const element = byId.get(e.id);
      return [e.id, keys && {values: Object.fromEntries(keys.map(key => [key, element[key] ?? null])), missing: []}];
    }));
  };
  return {nodes: side(scene.nodes, 'nodes', 'nodes'), routes: side(scene.routes, 'edges', 'edges')};
}

/**
 * The expected rows of a "reach" step plan (ADR 0052, proposed): a level-by-level walk over the graph the store was loaded from, written
 * without SQL and without the adapter. A hop follows an edge of an allowed kind in the plan's direction to a node that exists (an unresolved
 * or target-less edge is not walked). A node is a row at the least level a hop reaches it (a `from` node only if a hop reaches it); a node
 * is walked from at its least level, `from` level included. Rows come in (level, id by UTF-8 bytes) order, filtered by `endKinds`.
 * Returns `{rows: [{id, level, kind}], levels}`, `levels` being the deepest level before `endKinds` beyond the least `from` level.
 */
export function reachOracle(graph, plan) {
  const kindOf = new Map(graph.nodes.map(n => [n.id, n.kind]));
  const next = new Map();
  for (const e of graph.edges) {
    if (e.target === null || !kindOf.has(e.source) || !kindOf.has(e.target)) continue;
    if (plan.types && !plan.types.includes(e.kind)) continue;
    const [from, to] = plan.direction === 'out' ? [e.source, e.target] : [e.target, e.source];
    next.set(from, [...next.get(from) ?? [], to]);
  }
  const walkedAt = new Map();   // id -> the least level it is walked from
  for (const {id, level} of plan.from) if (kindOf.has(id)) walkedAt.set(id, Math.min(level, walkedAt.get(id) ?? level));
  const reached = new Map();    // id -> the least level a hop reaches it
  for (let level = 0; level < plan.hops; level++) {
    const here = [...walkedAt].filter(([, at]) => at === level).map(([id]) => id);
    for (const id of here) {
      for (const to of next.get(id) ?? []) {
        if (reached.has(to)) continue;           // reached at a level not above this one: levels go up
        reached.set(to, level + 1);
        if (!walkedAt.has(to) || walkedAt.get(to) > level + 1) walkedAt.set(to, level + 1);
      }
    }
  }
  const least = Math.min(...plan.from.map(f => f.level));
  const all = [...reached].map(([id, level]) => ({id, level, kind: kindOf.get(id)}))
    .sort((a, b) => a.level - b.level || Buffer.compare(Buffer.from(a.id), Buffer.from(b.id)));
  const rows = plan.endKinds ? all.filter(r => plan.endKinds.includes(r.kind)) : all;
  return {rows, levels: all.length ? all[all.length - 1].level - least : 0};
}
