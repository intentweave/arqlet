// The requests of the explorer (ADR 0047, section 9), built from explorer.json and the dataset. Shared by the page (an engine in a
// worker) and by smoke.mjs (the module in Node), so that both send the same requests. Pure: nothing here lays anything out; every
// position in a view comes from an engine answer. Where the engine lacks what a view needs, GAPS.md says so and the code that
// stands in for it is marked WORKAROUND. Provisional.

/** The edge and node kinds that the aspects switch, and the hide set of a state (the aspects that are on). */
export function hideSet(aspects, on, compact) {
  const edgeKinds = aspects.filter(a => !on.has(a.id)).flatMap(a => a.edgeKinds);
  const used = new Set(aspects.filter(a => on.has(a.id)).flatMap(a => a.nodeKinds));
  const nodeKinds = [...new Set(aspects.flatMap(a => a.nodeKinds))].filter(k => !used.has(k));
  // An edge kind that two aspects could share is hidden only when none of them is on (none does today).
  const shown = new Set(aspects.filter(a => on.has(a.id)).flatMap(a => a.edgeKinds));
  return {edgeKinds: [...new Set(edgeKinds)].filter(k => !shown.has(k)), nodeKinds, ...(compact ? {compact: true} : {})};
}

/** The network view: the whole extract imported once; `filter` then shows the aspects that are on. */
// WORKAROUND (GAPS.md, "Free direction: routes end off their boxes"): the extract says `auto`, and in a graph of `defaultDirection: "auto"`
// the engine's scene has routes whose ends lie below their boxes (63 units in a flat graph); the page sends the direction `lr`.
export const importRequest = (graph, extra = {}, direction = 'lr') => ({op: 'import', graph: {...graph, defaultDirection: direction}, limit: graph.nodes.length, ...extra});
export const filterRequest = (snapshot, hide) => ({op: 'filter', snapshot, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion, hide});

// WORKAROUND (GAPS.md, "Groups by a relation are computed by the host"): the memberships of a grouping are data the host sends in the
// graph (ADR 0022). The page reads them from one relation's edges: a group per target (an institution, a field, an award) that lists
// its people. A person in several groups is owned by the first (the order of the groups: the most people first).
export function membershipsOf(graph, relation) {
  const label = new Map(graph.nodes.map(n => [n.id, n.label]));
  const members = new Map();
  for (const e of graph.edges.filter(x => x.kind === relation)) members.set(e.target, [...(members.get(e.target) ?? []), e.source]);
  const groups = [...members].sort((a, b) => b[1].length - a[1].length || (a[0] < b[0] ? -1 : 1))
    .map(([id, who]) => ({id, label: label.get(id), members: [...new Set(who)].sort()}));
  return {id: relation.replace(/ /g, '-'), label: relation, groups};
}

/** The network with its people grouped by a relation, as containers or as swimlanes (`as`: `containers` or `lanes`): the whole extract, one import. */
export function groupedImport(graph, relation, as, edgeLabels) {
  const dimension = membershipsOf(graph, relation);
  return importRequest({...graph, memberships: {dimensions: [dimension]}}, {options: {groupingPriority: [{by: dimension.id, as}, {by: 'parent'}], ...(edgeLabels ? {edgeLabels} : {})}});
}

/** The labels of the edges for the engine's `edgeLabels` option: per edge id `{text, width, height}`, the text the relation's name, the
 *  width from `measure(text)` (the page measures it in its font, so the engine reserves room for what the viewer draws). */
export const edgeLabelSpecs = (graph, measure) => {
  const spec = new Map();
  return Object.fromEntries(graph.edges.map(e => {
    if (!spec.has(e.kind)) spec.set(e.kind, {text: e.kind, width: Math.ceil(measure(e.kind)) + 8, height: 22});
    return [e.id, spec.get(e.kind)];
  }));
};

// WORKAROUND (GAPS.md, "The organic drawing of the whole extract is slow"): an organic import of all 200 nodes took about 19 seconds
// in Node, and a `filter` afterwards does not lay it out again. The page sends the nodes and edges of the aspects that are on, which
// is what `filter` shows, so a change of aspect is a new import (and a new drawing).
export function aspectGraph(graph, aspects, on) {
  const edgeKinds = new Set(aspects.filter(a => on.has(a.id)).flatMap(a => a.edgeKinds));
  const nodeKinds = new Set(['person', ...aspects.filter(a => on.has(a.id)).flatMap(a => a.nodeKinds)]);
  const kind = new Map(graph.nodes.map(n => [n.id, n.kind]));
  return {...graph, buses: [], nodes: graph.nodes.filter(n => nodeKinds.has(n.kind)),
    edges: graph.edges.filter(e => edgeKinds.has(e.kind) && nodeKinds.has(kind.get(e.source)) && nodeKinds.has(kind.get(e.target)))};
}
/** The organic (force) drawing of the aspects that are on. */
export const organicImport = (graph, aspects, on, edgeLabels) => {
  const sub = aspectGraph(graph, aspects, on);
  const labels = edgeLabels && Object.fromEntries(sub.edges.map(e => [e.id, edgeLabels[e.id]]));
  return {op: 'import', graph: {...sub, defaultStrategy: 'organic', defaultDirection: 'auto'}, limit: sub.nodes.length, ...(labels ? {options: {edgeLabels: labels}} : {})};
};

/** The lineage view: the metro style, the advisor edges as lines (the buses of the extract), everything else hidden. */
export const lineageImport = graph => importRequest({...graph, defaultStrategy: 'octilinear', defaultRouting: 'straight'}, {options: {busStyle: 'lines', octilinearRefine: true}}, 'auto');

// WORKAROUND (GAPS.md, "A lens cannot select what it shows"): the lens requests are sent the people and the edges among them
// only. The engine's lens has no subgraph (ADR 0050 is proposed), and a node of the graph cannot be the group, so the
// institutions, awards and fields would be loose leaves beside the groups that stand for them.
export function peopleGraph(graph) {
  const people = new Set(graph.nodes.filter(n => n.kind === 'person').map(n => n.id));
  return {defaultDirection: graph.defaultDirection, containerDirections: {}, nodes: graph.nodes.filter(n => people.has(n.id)),
    edges: graph.edges.filter(e => people.has(e.source) && people.has(e.target))};
}

// WORKAROUND (GAPS.md, "Groups are computed by the host"): the groups of a lens are data the host sends (ADR 0034); the page
// reads them from the relation's edges. The first path of a person is its primary place; the others become references.
export function lensGroups(graph, lens) {
  const label = new Map(graph.nodes.map(n => [n.id, n.label]));
  const kind = new Map(graph.nodes.map(n => [n.id, n.kind]));
  const step = id => ({id: `g:${id}`, label: label.get(id)});
  const groups = {};
  const edges = graph.edges.filter(e => e.kind === lens.relation && kind.get(e.source) === 'person').sort((a, b) => (a.id < b.id ? -1 : 1));
  if (lens.relation !== 'doctoral advisor') {
    for (const e of edges) (groups[e.source] ??= []).push([step(e.target)]);
    return groups;
  }
  // The lineage: for a person, the chain of advisors from the oldest known ancestor down to the advisor (a cycle in the data
  // would stop at the first repeat). A person with several advisors has a chain for each; a chain that is the start of
  // another is dropped, because the engine refuses a place in a group and in one of its ancestors.
  const advisors = new Map();
  for (const e of edges) advisors.set(e.source, [...(advisors.get(e.source) ?? []), e.target]);
  const chains = (id, seen) => {
    const up = (advisors.get(id) ?? []).filter(a => !seen.has(a));
    return up.length === 0 ? [[]] : up.flatMap(a => chains(a, new Set([...seen, a])).map(c => [...c, a]));
  };
  for (const person of advisors.keys()) {
    const all = chains(person, new Set([person])).filter(c => c.length);
    const kept = all.filter(c => !all.some(o => o !== c && o.length > c.length && c.every((id, i) => o[i] === id)));
    // A group's id is its whole chain (the engine refuses one id under two parents), its label the advisor's name.
    groups[person] = kept.map(c => c.map((id, i) => ({id: `g:${c.slice(0, i + 1).join('/')}`, label: label.get(id)})));
  }
  return groups;
}

/** A lens: the overview of the people with their groups. In a session, `carry` continues from the places of its last overview and `focus` holds one person where they were. */
export function lensRequest(graph, lens, {carry, focus} = {}) {
  const people = peopleGraph(graph);
  return {op: 'overview', graph: people, nodeBudget: 400, options: {communities: 0, groups: lensGroups(graph, lens), referenceEdges: 'attributed'},
    ...(carry ? {start: {carry: true}} : {}), ...(focus ? {focus} : {})};
}

/** The people near one person: a scope session's first request (the engine asks for blocks until it can answer). */
export const aroundRequest = (anchor, hops, edgeTypes) => ({op: 'openScope', open: true, scope: {kind: 'neighbourhood', anchors: [anchor], hops, ...(edgeTypes.length ? {edgeTypes} : {})},
  options: {appearance: {openEnds: true}}});

// WORKAROUND (GAPS.md, 15 and 18): an organic drawing with groups is the engine's overview, as the Lenses view draws it. The groups of the
// relation are paths the host sends (`lensGroups`); `nodeBudget` is the number of roots (one per group and one per person without a group)
// and `expand` names the groups that are open, so every other group is one shut disc with the count of the people it holds and the edges
// lifted onto it. The aspects that are on decide the edge kinds of the people graph (the overview draws people and the edges among them).
export function organicGroupIds(graph, lens) {
  const groups = lensGroups(graph, lens);
  const ids = [...new Set(Object.values(groups).flat().map(path => path[0].id))].sort();
  const withoutGroup = graph.nodes.filter(n => n.kind === 'person' && !groups[n.id]).length;
  return {ids, roots: ids.length + withoutGroup};
}
export function organicGroupRequest(graph, lens, aspects, on, {open, roots, carry}) {
  const hidden = new Set(hideSet(aspects, on, true).edgeKinds);
  const people = peopleGraph({...graph, edges: graph.edges.filter(e => !hidden.has(e.kind))});
  return {op: 'overview', graph: people, nodeBudget: roots, expand: [...open].sort(), edgeData: true, leafShape: 'box',
    options: {communities: 0, groups: lensGroups(graph, lens), referenceEdges: 'attributed', boxWidth: 130, boxHeight: 24},
    ...(carry ? {start: {carry: true}} : {})};
}
