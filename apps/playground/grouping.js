// The groupings of the cluster overview's panel (ADR 0034 sections 1 and 13, issue #530): lenses of the overview session. The default is
// no lens: the engine's default lens, the containment (`options.containment` absent: `{split: 120}`). The others change the picture
// on the same graph: a finer split of the containment, and three that ignore the containment (communities of the call graph, one
// group per top-level container, one per kind). Those run on the leaves as a graph of their own (`flatGraph`), because the engine
// reads `parentId` as containment. A lens gives only what the panel's layout options do not (a key both give is refused by the
// engine). Provisional.

/** The default lens's split (the engine's `DEFAULT_CONTAINMENT_SPLIT`): a container with more children is divided into communities. */
export const DEFAULT_SPLIT = 120;
/** The split of the finer containment lens. */
export const FINE_SPLIT = 20;

/** The kind of a node as a group name (a node without one is in `(none)`). */
const kindOf = n => (n.kind === undefined || n.kind === null ? '(none)' : String(n.kind));

const flats = new WeakMap();
/**
 * The nodes without children as a graph of their own: no containers, no `parentId`, and the edges between them (an edge with a
 * container at an end is left out: `containerEdges` lists them, and the page says so). The ids are the graph's, so places carry
 * over by id. The containment that is dropped stays as a membership dimension (`topDimension`: one group per top-level container)
 * next to the graph's own, so that `colorBy: "dimension:<id>"` still tells where a leaf came from. Built once per graph.
 */
export function flatGraph(graph) {
  if (!flats.has(graph)) {
    const parents = new Set(graph.nodes.map(n => n.parentId).filter(Boolean));
    const nodes = graph.nodes.filter(n => !parents.has(n.id)).map(({parentId: _parent, ...node}) => node);
    const ids = new Set(nodes.map(n => n.id));
    const top = topOf(graph), groups = new Map();
    if (parents.size) for (const n of nodes) { const t = top(n.id); if (!groups.has(t)) groups.set(t, []); groups.get(t).push(n.id); }
    const own = graph.memberships?.dimensions ?? [];
    const dimensions = groups.size ? [...own, {id: topDimension(graph), label: 'Top-level container', groups: [...groups].map(([id, members]) => ({id, members}))}] : own;
    flats.set(graph, {...graph, ...(dimensions.length ? {memberships: {...graph.memberships, dimensions}} : {}), nodes, edges: graph.edges.filter(e => ids.has(e.source) && ids.has(e.target))});
  }
  return flats.get(graph);
}

/** The id of the membership dimension that holds the top-level containers in the flat graph: `top`, or `top-container` (then more dashes) where the graph's own dimension has that id. */
export function topDimension(graph) {
  const taken = new Set((graph.memberships?.dimensions ?? []).map(d => d.id));
  let id = 'top';
  while (taken.has(id)) id = id === 'top' ? 'top-container' : `${id}-`;
  return id;
}

/** The edges the flat graph leaves out because an end is a container (there is no leaf to draw them between). */
export function containerEdges(graph) {
  const parents = new Set(graph.nodes.map(n => n.parentId).filter(Boolean));
  return graph.edges.filter(e => parents.has(e.source) || parents.has(e.target));
}

/** The top-level container of a node of `graph` (the node itself when it has no container). */
export function topOf(graph) {
  const parent = new Map(graph.nodes.map(n => [n.id, n.parentId ?? null]));
  return id => { let at = id, hops = 0; while (parent.get(at) && hops++ < 10000) at = parent.get(at); return at; };
}

/** The lens definitions by name: built from the graph they run on (`graph`, see `lensGraph`) and the graph they were made from (`source`). */
export const GROUPINGS = {
  // The containment, divided finer: a container with more than 20 children is divided into communities, so that a large file or
  // directory visibly breaks up (the default divides above 120).
  fine: () => ({options: {containment: {split: FINE_SPLIT}}}),
  // The call graph's own communities (Leiden) across the containers, which are not followed; a community is named after its most
  // connected member that is not a hub (ADR 0034 section 16).
  communities: () => ({options: {communityAlgorithm: 'leiden', naming: 'hubs-excluded'}}),
  // One group per top-level container over its leaves: the directories and files below it are left out.
  top: (graph, source) => {
    const top = topOf(source);
    return {groups: Object.fromEntries(graph.nodes.map(n => [n.id, [top(n.id)]]))};
  },
  // One group per kind of leaf over the whole graph.
  kind: graph => ({groups: Object.fromEntries(graph.nodes.map(n => [n.id, [kindOf(n)]]))}),
};

/** The groupings that run on the leaves without their containers. */
export const FLAT = new Set(['communities', 'top', 'kind']);

/** The graph the grouping `name` runs on: the graph itself, or its leaves without containment. */
export function lensGraph(name, graph) {
  return name && FLAT.has(name) ? flatGraph(graph) : graph;
}

export const GROUPING_HINTS = {
  '': `The containment of the data first; a container with more than ${DEFAULT_SPLIT} children is divided into communities. Switching keeps the places of what stays.`,
  fine: `The containment, divided finer: a container with more than ${FINE_SPLIT} children is divided into communities, so large files and directories break up.`,
  communities: "The call graph's own communities (Leiden) across the containers, which are not followed (leaves only); a community is named after its most connected member that is not a hub.",
  top: 'One group per top-level container over its leaves only: the directories and files below it are left out.',
  kind: 'One group per kind of leaf over the whole graph, containers ignored. It tells something where the leaves have several kinds (the vehicle examples), not on a code index.',
};

const requests = new WeakMap();

/**
 * The request fields of a grouping (`{}` for the default): the lens, registered with the request. Built once per graph and name
 * (the groups cost a pass over the graph), so the same object comes back for every request.
 */
export function groupingRequest(name, graph) {
  if (!name || !graph) return {};
  let byName = requests.get(graph);
  if (!byName) requests.set(graph, byName = new Map());
  if (!byName.has(name)) byName.set(name, {lenses: {[name]: GROUPINGS[name](lensGraph(name, graph), graph)}, lens: name});
  return byName.get(name);
}

/**
 * What the page records as given to the session after an answer: the lens `name` (with its session and graph) when the answer is ok
 * and the select still names it, else `null` when the select names none, else the record as it was. An answer for a grouping the
 * user has left meanwhile (a quick switch from A to B) changes nothing, so B is never marked as given by A's answer.
 */
export function lensGivenAfter(state, {session, graph, name, selected, ok}) {
  if (selected !== name) return state;
  return name && ok ? {session, graph, name} : null;
}

/** The places of an overview by node id, as `start.nodes` takes them: what a new session continues from (a carry across a mode switch). */
export function carryPlaces(o) {
  return Object.fromEntries(Array.from(o.ids, (id, i) => [id, {x: o.x[i], y: o.y[i], r: o.r[i], ...(o.parent[i] >= 0 ? {parent: o.ids[o.parent[i]]} : {})}]));
}

/** The ids of the nodes without a container: the roots of the containment lens. */
export function containmentRoots(graph) {
  return graph.nodes.filter(n => !n.parentId).map(n => n.id).sort();
}

/** The ids of the groups the `top` or `kind` grouping makes (`group:#:<name>`), sorted, from the graph. */
export function flatGroups(name, graph) {
  const top = topOf(graph), of = name === 'top' ? n => top(n.id) : kindOf;
  return [...new Set(flatGraph(graph).nodes.map(n => `group:#:${of(n)}`))].sort();
}
