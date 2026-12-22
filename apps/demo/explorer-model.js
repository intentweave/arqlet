// The requests of the explorer (ADR 0047, section 9), built from explorer.json and the dataset. Shared by the page (an engine in a
// worker) and by smoke.mjs (the module in Node), so that both send the same requests. Pure: nothing here lays anything out; every
// position in a view comes from an engine answer. Where the engine lacks what a view needs, ADR 0047 section 9.5 lists it and the code
// that stands in for it is marked WORKAROUND. Organic drawing is not offered (#722, #724). Provisional.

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
// The plain network keeps the extract's own direction (`auto`): routes end on their boxes with it since #720. A grouped view still needs
// `lr` (nested containers left route ends 3 to 180 units off their boxes with `auto`; found in #1058, ADR 0047 9.9).
// The extract's `buses` (the lines of the Lineages view) are left out here: `overlayAdd` is built for plain layered views and refuses buses.
export const importRequest = (graph, extra = {}) => ({op: 'import', graph: {...graph, buses: []}, limit: graph.nodes.length, ...extra});
const groupedRequest = (graph, extra) => importRequest({...graph, defaultDirection: 'lr'}, extra);
/** `overlayAdd` (#1037): shows what the earlier hide set hid, without moving a box. Null when nothing is to be shown. Not used by the page (ADR 0047 9.9); the smoke test calls it. */
export function overlayRequest(snapshot, before, after) {
  const show = {nodeKinds: (before.nodeKinds ?? []).filter(k => !(after.nodeKinds ?? []).includes(k)), edgeKinds: (before.edgeKinds ?? []).filter(k => !(after.edgeKinds ?? []).includes(k))};
  if (!show.nodeKinds.length && !show.edgeKinds.length) return null;
  return {op: 'overlayAdd', snapshot, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion, show: {...(show.nodeKinds.length ? {nodeKinds: show.nodeKinds} : {}), ...(show.edgeKinds.length ? {edgeKinds: show.edgeKinds} : {})}};
}
export const filterRequest = (snapshot, hide) => ({op: 'filter', snapshot, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion, hide});

// WORKAROUND (ADR 0047 9.5, "Groups by a relation are computed by the host"): the memberships of a grouping are data the host sends in the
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
  const labels = edgeLabels ? {edgeLabels, bundleLabels: true} : {};
  if (!second?.relation) {
    const dimension = membershipsOf(graph, relation);
    return groupedRequest({...graph, memberships: {dimensions: [dimension]}}, {options: {groupingPriority: [{by: dimension.id, as}, {by: 'parent'}], ...labels}});
  }
  if (second.mode === 'nested') {
    const dimension = nestedMemberships(graph, relation, second.relation);
    return groupedRequest({...graph, memberships: {dimensions: [dimension]}}, {options: {groupingPriority: [{by: dimension.id, as: 'containers'}, {by: 'parent'}], ...labels}});
  }
  const first = membershipsOf(graph, relation), other = membershipsOf(graph, second.relation);
  return groupedRequest({...graph, memberships: {dimensions: [first, other]}},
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

/** The lineage view: the metro style, the advisor edges as lines (the buses of the extract), everything else hidden. */
export const lineageImport = graph => ({op: 'import', graph: {...graph, defaultStrategy: 'octilinear', defaultRouting: 'straight'}, limit: graph.nodes.length, options: {busStyle: 'lines', octilinearRefine: true}});

// WORKAROUND (ADR 0047 9.5, "A lens cannot select what it shows"): the lens requests are sent the people and the edges among them
// only. The engine's lens has no subgraph (ADR 0050 is proposed), and a node of the graph cannot be the group, so the
// institutions, awards and fields would be loose leaves beside the groups that stand for them.
export function peopleGraph(graph) {
  const people = new Set(graph.nodes.filter(n => n.kind === 'person').map(n => n.id));
  return {defaultDirection: graph.defaultDirection, containerDirections: {}, nodes: graph.nodes.filter(n => people.has(n.id)),
    edges: graph.edges.filter(e => people.has(e.source) && people.has(e.target))};
}

// WORKAROUND (ADR 0047 9.5, "Groups are computed by the host"): the groups of a lens are data the host sends (ADR 0034); the page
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
  options: {appearance: {openEnds: 'all'}}});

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
