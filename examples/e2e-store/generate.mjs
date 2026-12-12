// A deterministic synthetic graph for the harness: the same `seed` and sizes give the same graph, byte for byte.
// It is built to hit what a store adapter must answer correctly: cycles, self-loops, parallel edges, unresolved and
// target-less edges, deep containment, a hub with hundreds of edges, and ids whose UTF-8 byte order differs from the
// UTF-16 order of a JavaScript string compare.
//
// The graph has the shape of the engine's `Graph` ({nodes: [{id, kind, label, parentId}], edges: [{id, kind, source,
// target, weight?}]}); `landmarks` names the places the scenarios start from. Plain Node, no dependencies.

// mulberry32: a small seeded generator (32-bit integer arithmetic only).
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

const pad = (n, width) => String(n).padStart(width, '0');

/**
 * @param {{seed?: number, modules?: number, fnsPerModule?: number, hubDegree?: number, tags?: number, wide?: number}} [options]
 *   `wide`: that many extra leaf nodes under one container `wide` (for the view limit; 0 leaves it out).
 */
export function generateGraph({seed = 1, modules = 8, fnsPerModule = 30, hubDegree = 120, tags = 150, wide = 0} = {}) {
  const random = rng(seed);
  const pick = list => list[Math.floor(random() * list.length)];
  const nodes = [];
  const node = (id, kind, parentId = null) => { nodes.push({id, kind, label: id, parentId}); return id; };

  // Containment: app > module > fn / type; and a deep chain of 12 layers with one leaf below it.
  node('app', 'module');
  const fns = [];
  const types = [];
  for (let m = 0; m < modules; m++) {
    const mod = node(`mod${pad(m, 2)}`, 'module', 'app');
    for (let i = 0; i < fnsPerModule; i++) fns.push(node(`${mod}/f${pad(i, 3)}`, 'fn', mod));
    for (let i = 0; i < 4; i++) types.push(node(`${mod}/t${pad(i, 2)}`, 'type', mod));
  }
  let deepParent = null;
  for (let d = 0; d < 12; d++) deepParent = node(`deep/d${pad(d, 2)}`, 'layer', deepParent);
  const deepLeaf = node('deep/leaf', 'fn', deepParent);
  fns.push(deepLeaf);

  // Tags: a kind with many members, listed and paged by id. Four ids sort differently as UTF-8 bytes than as UTF-16 code units
  // ('😀' is the surrogate pair D83D DE00, below U+FF5A in UTF-16, and the bytes F0 9F 98 80, above EF BD 9A in UTF-8).
  for (const id of ['tag/a', 'tag/é', 'tag/ｚ', 'tag/😀']) node(id, 'tag');
  for (let i = 0; i < tags; i++) node(`tag/t${pad(i, 4)}`, 'tag');

  // The hub, and a wide container when asked for.
  node('hub', 'fn', 'app');
  if (wide > 0) {
    node('wide', 'module');
    for (let i = 0; i < wide; i++) node(`wide/w${pad(i, 6)}`, 'leaf', 'wide');
  }

  // Edges are collected without ids, then shuffled and numbered, so that the edges of one node are spread over the id order.
  const raw = [];
  const edge = (source, target, kind = 'calls', weight) => raw.push({kind, source, target, ...(weight ? {weight} : {})});
  for (let i = 0; i < fns.length * 2; i++) edge(pick(fns), pick(fns));
  for (let i = 0; i < fns.length / 2; i++) edge(pick(fns), pick(types), 'uses');
  for (let i = 0; i < tags / 3; i++) edge(pick(fns), `tag/t${pad(i, 4)}`, 'tagged');
  // Cycles: a triangle, and a ring across the modules (a back edge makes it a cycle).
  const triangle = ['mod00/f000', 'mod00/f001', 'mod00/f002'];
  triangle.forEach((id, i) => edge(id, triangle[(i + 1) % 3]));
  const ring = Array.from({length: Math.min(modules, 6)}, (_, m) => `mod${pad(m, 2)}/f010`);
  ring.forEach((id, i) => edge(id, ring[(i + 1) % ring.length], 'calls', 2));
  // Self-loops, and parallel edges (same ends, same kind, and same ends with another kind, and in both directions).
  for (const id of ['mod01/f003', 'mod02/f004', 'mod00/f001']) edge(id, id, 'recurses');
  for (const [a, b] of [['mod03/f005', 'mod03/f006'], ['mod04/f007', 'mod05/f008']]) {
    edge(a, b); edge(a, b); edge(a, b, 'owns'); edge(b, a);
  }
  // Unresolved edges (the target is not in the store), and edges with no target at all.
  for (let i = 0; i < 6; i++) edge(pick(fns), `ghost/g${pad(i, 2)}`);
  for (let i = 0; i < 4; i++) edge(pick(fns), null, 'dangling');
  // Containers and the deep chain take part in edges as well.
  edge('mod00', 'mod01', 'depends'); edge('deep/leaf', 'mod02/f001'); edge('mod02/f002', 'deep/d05', 'uses');
  // The hub: many neighbours, in both directions, with parallel edges, a self-loop, an unresolved edge, a target-less edge and an
  // edge between two neighbours.
  const neighbours = [...new Set(Array.from({length: hubDegree}, () => pick(fns)))];
  neighbours.forEach((n, i) => {
    if (i % 3 === 0) edge('hub', n);
    else if (i % 3 === 1) edge(n, 'hub');
    else { edge('hub', n); edge(n, 'hub', 'owns'); }
    if (i % 10 === 0) edge('hub', n);
  });
  edge('hub', 'hub', 'recurses');
  edge('hub', 'ghost/hub-1');
  edge('ghost/hub-2', 'hub');
  edge('hub', null, 'dangling');
  edge(neighbours[0], neighbours[1]);

  for (let i = raw.length - 1; i > 0; i--) { const j = Math.floor(random() * (i + 1)); [raw[i], raw[j]] = [raw[j], raw[i]]; }
  const edges = raw.map((e, i) => ({id: `e${pad(i, 6)}`, kind: e.kind, source: e.source, target: e.target, ...(e.weight ? {weight: e.weight} : {})}));

  return {
    graph: {nodes, edges},
    landmarks: {
      hub: 'hub', hubNeighbours: neighbours.sort(), triangle, ring, deepRoot: 'deep/d00', deepLeaf, selfLoop: 'mod01/f003',
      parallel: ['mod03/f005', 'mod03/f006'], app: 'app', modules: Array.from({length: modules}, (_, m) => `mod${pad(m, 2)}`),
      tagKind: 'tag', wide: wide > 0 ? 'wide' : null,
    },
  };
}
