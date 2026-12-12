// The groupings of the cluster overview's panel (ADR 0034 section 1, issue #530): lenses of the overview session. The default is
// no lens: the engine's default lens, the containment (`options.containment` absent: `{split: 120}`). The two others are
// examples of what a lens changes on the same graph. A lens gives only what the panel's layout options do not (a key both give is
// refused by the engine). Provisional.

/** The default lens's split (the engine's `DEFAULT_CONTAINMENT_SPLIT`): a container with more children is divided into communities. */
export const DEFAULT_SPLIT = 120;

/** The kind of a node as a group name (a node without one is in `(none)`). */
const kindOf = n => (n.kind === undefined || n.kind === null ? '(none)' : String(n.kind));

/** The lens definitions by name; each is built from the graph. */
export const GROUPINGS = {
  // The old default: communities (Leiden) divide every container above the threshold, a community is named after its most
  // connected member that is not a hub (ADR 0034 section 16).
  communities: () => ({options: {containment: false, communityAlgorithm: 'leiden', naming: 'hubs-excluded'}}),
  // A domain grouping: every node without children in a group of its kind; the groups are the kinds that occur.
  kind: graph => {
    const parents = new Set(graph.nodes.map(n => n.parentId).filter(Boolean));
    return {groups: Object.fromEntries(graph.nodes.filter(n => !parents.has(n.id)).map(n => [n.id, [kindOf(n)]]))};
  },
};

export const GROUPING_HINTS = {
  '': `The containment of the data first; a container with more than ${DEFAULT_SPLIT} children is divided into communities. Switching keeps the places of what stays.`,
  communities: 'The old default: communities (Leiden) divide every container above the threshold; a community is named after its most connected member that is not a hub.',
  kind: 'A domain grouping: the nodes without children grouped by their kind.',
};

const requests = new WeakMap();

/**
 * The request fields of a grouping (`{}` for the default): the lens, registered with the request. Built once per graph and name
 * (the `kind` groups cost a pass over the graph), so the same object comes back for every request.
 */
export function groupingRequest(name, graph) {
  if (!name || !graph) return {};
  let byName = requests.get(graph);
  if (!byName) requests.set(graph, byName = new Map());
  if (!byName.has(name)) byName.set(name, {lenses: {[name]: GROUPINGS[name](graph)}, lens: name});
  return byName.get(name);
}

/** The places of an overview by node id, as `start.nodes` takes them: what a new session continues from (a carry across a mode switch). */
export function carryPlaces(o) {
  return Object.fromEntries(Array.from(o.ids, (id, i) => [id, {x: o.x[i], y: o.y[i], r: o.r[i], ...(o.parent[i] >= 0 ? {parent: o.ids[o.parent[i]]} : {})}]));
}

/** The kinds of the nodes without children, sorted: the groups of the `kind` grouping (`group:#:<kind>`). */
export function leafKinds(graph) {
  const parents = new Set(graph.nodes.map(n => n.parentId).filter(Boolean));
  return [...new Set(graph.nodes.filter(n => !parents.has(n.id)).map(kindOf))].sort();
}

/** The ids of the nodes without a container: the roots of the containment lens. */
export function containmentRoots(graph) {
  return graph.nodes.filter(n => !n.parentId).map(n => n.id).sort();
}

/** The ids of the groups the `kind` grouping makes: one per kind in each container (`group:<container>:<kind>`, `#` for the top level), sorted. */
export function leafGroups(graph) {
  const parents = new Set(graph.nodes.map(n => n.parentId).filter(Boolean));
  return [...new Set(graph.nodes.filter(n => !parents.has(n.id)).map(n => `group:${n.parentId ?? '#'}:${kindOf(n)}`))].sort();
}
