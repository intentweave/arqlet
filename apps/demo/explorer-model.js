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

/** The network with its people grouped by a relation, as containers or as swimlanes (`as`: `containers` or `lanes`): the whole extract, one import.
 *  `second` = {relation, mode} adds a second grouping (ADR 0022): `nested` makes its groups containers inside the first's (one dimension with
 *  parent groups), `hulls` is a second dimension of lower priority (its groups held softly, drawn as outlines), `lanes` is a second dimension
 *  as swimlanes (at most two lane criteria). */
export function groupedImport(graph, relation, as, edgeLabels, second) {
  const labels = edgeLabels ? {edgeLabels} : {};
  if (!second?.relation) {
    const dimension = membershipsOf(graph, relation);
    return importRequest({...graph, memberships: {dimensions: [dimension]}}, {options: {groupingPriority: [{by: dimension.id, as}, {by: 'parent'}], ...labels}});
  }
  if (second.mode === 'nested') {
    const dimension = nestedMemberships(graph, relation, second.relation);
    return importRequest({...graph, memberships: {dimensions: [dimension]}}, {options: {groupingPriority: [{by: dimension.id, as: 'containers'}, {by: 'parent'}], ...labels}});
  }
  const first = membershipsOf(graph, relation), other = membershipsOf(graph, second.relation);
  return importRequest({...graph, memberships: {dimensions: [first, other]}},
    {options: {groupingPriority: [{by: first.id, as}, {by: other.id, as: second.mode === 'lanes' ? 'lanes' : 'containers'}, {by: 'parent'}], ...labels}});
}

// One dimension with parent groups: the groups of the first relation, and inside each the groups of the second relation among its members.
// A person without a second-relation group stays in the first group itself; one without a first-relation group is not grouped.
export function nestedMemberships(graph, relation, inner) {
  const label = new Map(graph.nodes.map(n => [n.id, n.label]));
  const innerOf = new Map();
  for (const e of graph.edges.filter(x => x.kind === inner)) innerOf.set(e.source, [...new Set([...(innerOf.get(e.source) ?? []), e.target])]);
  const outer = membershipsOf(graph, relation);
  const groups = [];
  for (const g of outer.groups) {
    groups.push({id: g.id, label: g.label, members: g.members.filter(p => !innerOf.get(p)?.length)});
    const children = new Map();
    for (const p of g.members) for (const f of innerOf.get(p) ?? []) children.set(f, [...(children.get(f) ?? []), p]);
    for (const [f, members] of [...children].sort((a, b) => b[1].length - a[1].length || (a[0] < b[0] ? -1 : 1))) groups.push({id: `${g.id}/${f}`, label: label.get(f), parent: g.id, members: members.sort()});
  }
  return {id: `${relation}-then-${inner}`.replace(/ /g, '-'), label: `${relation}, then ${inner}`, groups};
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
export function lensRequest(graph, lens, {carry, focus, measure} = {}) {
  const people = peopleGraph(graph), groups = lensGroups(graph, lens);
  return {op: 'overview', graph: people, nodeBudget: 400, ...(measure ? boxSizes(people.nodes, groups, measure) : {}),
    options: {communities: 0, groups, referenceEdges: 'attributed', ...(measure ? {boxHeight: 36, boxWidth: referenceWidth(people.nodes, groups, measure)} : {})},
    ...(carry ? {start: {carry: true}} : {}), ...(focus ? {focus} : {})};
}

/** The people near one person: a scope session's first request (the engine asks for blocks until it can answer). */
export const aroundRequest = (anchor, hops, edgeTypes) => ({op: 'openScope', open: true, scope: {kind: 'neighbourhood', anchors: [anchor], hops, ...(edgeTypes.length ? {edgeTypes} : {})},
  options: {appearance: {openEnds: true}}});

// WORKAROUND (GAPS.md, 15 and 18): an organic drawing with groups is the engine's overview, as the Lenses view draws it. The groups of the
// relation are paths the host sends (`lensGroups`); `nodeBudget` is the number of roots (one per group and one per person without a group)
// and `expand` names the groups that are open, so every other group is one shut disc with the count of the people it holds and the edges
// lifted onto it. The aspects that are on decide the edge kinds of the people graph (the overview draws people and the edges among them).
// `inner` (optional) is a second lens: its groups become paths inside the first's (the overview nests groups by path).
export function nestedPaths(graph, lens, inner) {
  const base = lensGroups(graph, lens);
  if (!inner) return base;
  const label = new Map(graph.nodes.map(n => [n.id, n.label]));
  const innerOf = new Map();
  for (const e of graph.edges.filter(x => x.kind === inner.relation)) innerOf.set(e.source, [...new Set([...(innerOf.get(e.source) ?? []), e.target])].sort());
  const groups = {};
  for (const [person, paths] of Object.entries(base)) {
    const fields = innerOf.get(person) ?? [];
    groups[person] = fields.length ? paths.flatMap(([top]) => fields.map(f => [top, {id: `${top.id}/${f}`, label: label.get(f)}])) : paths;
  }
  return groups;
}
// The overview's graph: the people and the nodes of the other aspects that are on (award, field, work, discovery, institution), with the
// edges of the aspects that are on. The nodes that are not in a group are roots beside the groups.
export function overviewGraph(graph, aspects, on) {
  const hidden = new Set(hideSet(aspects, on, true).edgeKinds);
  const kinds = new Set(['person', ...aspects.filter(a => on.has(a.id)).flatMap(a => a.nodeKinds)]);
  const nodes = graph.nodes.filter(n => kinds.has(n.kind));
  const ids = new Set(nodes.map(n => n.id));
  return {defaultDirection: graph.defaultDirection, containerDirections: {}, nodes, edges: graph.edges.filter(e => !hidden.has(e.kind) && ids.has(e.source) && ids.has(e.target))};
}
export function organicGroupIds(graph, lens, aspects, on, inner) {
  const groups = nestedPaths(graph, lens, inner);
  const ids = [...new Set(Object.values(groups).flat().flat().map(step => step.id))].sort();
  const tops = new Set(Object.values(groups).flat().map(path => path[0].id));
  const shown = overviewGraph(graph, aspects, on).nodes;
  return {ids, roots: tops.size + shown.filter(n => !groups[n.id]).length};
}
export function organicGroupRequest(graph, lens, aspects, on, {open, roots, carry, inner, measure}) {
  const shown = overviewGraph(graph, aspects, on), groups = nestedPaths(graph, lens, inner);
  return {op: 'overview', graph: shown, nodeBudget: roots, expand: [...open].sort(), edgeData: true, ...boxSizes(shown.nodes, groups, measure),
    options: {communities: 0, groups, referenceEdges: 'attributed', ...(measure ? {} : {boxWidth: 130, boxHeight: 24}), ...(measure ? {boxHeight: 36, boxWidth: referenceWidth(shown.nodes, groups, measure)} : {})},
    ...(carry ? {start: {carry: true}} : {})};
}

// The size of a box is the engine's: a leaf with one row (its label, measured by the host) is sized by it (`leafShape: "ports"` with `nodeRows`, ADR 0034
// section 14, level 3): the width of the row plus the engine's padding, so the text fits. A reference (a person's place in another group) is not a
// node of the graph and has no row: it gets the option `boxWidth`, the widest of the people who have references. Without a measure the boxes are 130 by 24.
const ROW_HEIGHT = 16, PADDING = 20;
export const rowWidth = (label, measure) => Math.ceil(measure(label)) + PADDING;
function boxSizes(nodes, groups, measure) {
  if (!measure) return {leafShape: 'box'};
  return {leafShape: 'ports', nodeRows: Object.fromEntries(nodes.map(n => [n.id, [{id: 'title', width: Math.ceil(measure(n.label)), height: ROW_HEIGHT}]]))};
}
function referenceWidth(nodes, groups, measure) {
  const several = nodes.filter(n => (groups[n.id]?.length ?? 0) > 1);
  return Math.max(60, ...several.map(n => rowWidth(n.label, measure)));
}
