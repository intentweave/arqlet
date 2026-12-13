# Functional gaps found by building the Wikidata explorer

Found while building the explorer of the demo page (ADR 0047, section 9), engine 0.16.0, 2026-12-13. Each entry says what the
explorer wanted, what the engine does today (as checked in the shipped module, in Node and in headless Chrome), what stands in for
it on the page (every stand-in is labelled "Workaround on this page" next to the view), and the open issue where one exists. No
issue was filed for this list. Nothing here is a measurement of speed; where a duration is mentioned it is an observation of one run
and is not a result. Provisional, like the page.

The extract is `apps/demo/data/wikidata-physicists.json` (200 nodes, 506 edges; see `datasets.json`).

## 1. Overlays: an aspect on or off without moving the rest

- **Wanted.** Switch "where they worked" on over the advisor graph and have the new boxes and edges appear while everything on screen
  stays where it is; switch it off again and be back at the picture before.
- **Engine today.** `filter` hides by edge kind, node kind and node id. There are two behaviours. With `compact: true` the layout runs
  again without what is hidden: the picture closes up, and almost everything moves (the page reports it: in one run 3 of 96 boxes
  that stayed on screen kept their place). Without `compact` what is hidden keeps its room: every position stays (the smoke test
  checks that all of them do), but the picture is the layout of all eight aspects at once, so with only the advisor and influence
  edges on, 51 boxes sit in a drawing as large as the whole extract (about 3,200 by 13,200 units against 1,240 by 2,310 after
  closing the gaps), and the page must fit the view to the boxes itself. There is no request that adds an aspect to the layout that is on
  screen without moving it, and none that closes only the gaps the user chooses.
- **On the page.** The Network view offers both ("Keep every position (leave the gaps)") and says which one ran and how many boxes
  kept their place. First import lays out the whole extract once.
- **Issue.** None found for this. Near it: #650 (overlays in the sense of ADR 0049 section 5, a precomputed layer of the whole model;
  not the same), #480 (localPatch for plain views: nodes added or moved).

## 2. Hiding an edge kind leaves the nodes that only it reached, and hiding nodes leaves their edges' other ends

- **Wanted.** "Awards off" removes the awards, and "advisor only" shows the people on the advisor lines and no one else.
- **Engine today.** `hide` takes `nodeKinds`, `nodes` and `edgeKinds` independently. A node does not go because its last visible edge
  went; with every aspect off the 51 people stay as 51 boxes with no edges.
- **On the page.** Each aspect in `explorer.json` lists the node kinds only it shows, and the page hides a node kind when no aspect that
  is on uses it. The Lineages view hides the nine people without an advisor edge by id, computed from the data by the page.
- **Issue.** None found.

## 3. `hide` ignores keys it does not know

- **Wanted.** A refusal when a request names something the engine cannot do.
- **Engine today.** `filter` with `hide: {edgeKinds: [...], where: {since: 1930}}` is answered `ok: true` and the `where` has no effect.
  (A hide by property or by time does not exist; see 9. The silent acceptance is the finding.) The request parser for `hide` reads
  `{nodeKinds?, nodes?, edgeKinds?, compact?}` and does not refuse another key.
- **On the page.** Not used.
- **Issue.** None found. A refusal of unknown keys would also fit the project's rule that nothing is applied silently.

## 4. A lens cannot select what it shows, and a node cannot be the group

- **Wanted.** "People by institution", where the institution nodes of the graph are the groups and the awards, fields and works are
  not drawn at all. "By field", "by award", the same way.
- **Engine today.** A lens is `{groups, options, configSet, intent, depth}`. It has no subgraph (ADR 0050 is proposed, #657) and no
  filter by kind (`levelOfDetail.kinds` collapses, it does not drop). The `groups` are names the host sends, one path per node; a
  group id that a node of the graph already has is refused, so the institution node cannot be its own group: it would be both a
  group and a loose leaf. Every other kind of node would appear as a loose leaf beside the groups.
- **On the page.** The Lenses view sends the people and the edges among them only (`peopleGraph` in `explorer-model.js`) and computes
  each person's groups from the relation's edges (`lensGroups`). The view says so.
- **Issue.** #657 (lens expression step 1: `subgraph {seeds, expand}`), ADR 0050.

## 5. Multiple membership (#464): what works, what the explorer ran into

What works and is used: a person in several groups is one box in the first and a reference in each other group (`references.of`
names the node, so selecting a person marks every place), and `referenceEdges: "attributed"` moves an edge's end to the reference
that sits in the other end's group. In the extract 27 of 42 people with an employer, 20 of 41 with a university, 12 of 39 with a field
and 36 of 41 with an award are in more than one group.

What the explorer ran into:

- **A group id under two parents is refused** ("the group ... is used with another container, parent group or label"). The lineage
  lens nests people under their advisors, so "students of Heisenberg" is a different group under every chain of ancestors that leads to
  him; the page makes the id the whole chain. A graph in which a person has two advisors (a directed acyclic graph) is a tree here, with
  the shared part repeated.
- **A place in a group and in one of its ancestors is refused** (ADR 0034 section 15, accepted by the owner on 2026-12-10). A person
  advised by A (who is advised by S) and by S has the chains [S, A] and [S]; the page drops the shorter one before sending, so that
  advisor relation is not visible in the nesting (in the extract: 7 of 36 people with an advisor have several chains).
- **References have no routing.** The overview draws no edge routes: the page draws a straight line between box centres, through
  the discs.
- **Issue.** #464 (open). ADR 0034 sections 2 and 15.

## 6. The overview carries no label geometry

- **Wanted.** Names of people on their boxes and names of groups on their discs, placed by the engine so they do not collide.
- **Engine today.** `leafShape: "box"` (#532, a top-level request key; the option name `leafShape` inside `options` is refused) gives
  leaf boxes of a size the host sets (`boxWidth`, `boxHeight`), and the answer has `labels` per entry, but no place for a label. A
  disc leaf is a fixed small radius.
- **On the page.** Person names are drawn in their boxes; a group's name is drawn by the page at the top inside its disc, and the
  names of neighbouring groups overlap where discs touch (visible in the workplace lens).
- **Box size by label (owner feedback 2026-12-13; #725 box size by content).** `boxWidth` and `boxHeight` are one size for every leaf, so a long name overflowed its
  box (7 of 106 boxes in the workplace lens, e.g. "Carl Friedrich von Weizsäcker" 180 wide in a 130 box). What the engine has: `leafShape: "ports"` with
  `nodeRows` (one row `{id, width, height}` per leaf node): the box is the row's width plus 20 and its height plus 20, as the layered engine sizes a node
  with rows (ADR 0034 section 14 level 3). The page measures each name on a canvas (13 px, its font) and sends one row per node; every leaf box now fits its name
  (smoke: width at least the text plus 12 for every entry, in the lens and in the organic grouping). Not there: a **reference** (a person's place in another group) is not
  a node of the graph and cannot carry a row; it gets the option `boxWidth`, which is one value, so the page sends the widest name among the people who
  have references (the boxes of references are as wide as the widest) and cuts a label that still does not fit with an ellipsis (the full name is the box's `title`).
  The highlight of a focused or selected box is a ring a few px outside the box (the browser's outline of a focused `g` followed the text extent, which overflowed).
  The metro drawing names a station beside its dot by design.
- **Issue.** #532 (closed: boxes), #641 (open: level 4).

## 7. Labels are cut at 23 characters by the viewer

- **Wanted.** "Great Cross with Star and Sash of the Order of Merit of the Federal Republic of Germany", whole.
- **Engine today.** The engine's `measure` sizes a box to the width the host measured (tested: asked for a width, the scene box has
  it; the height may grow to fit ports). `@arqlet/viewer`'s `renderSvg` draws a leaf's label as `label.slice(0, 23)`
  (`packages/viewer/svg.js`), so a wider box does not show more text. This is the viewer, not the Rust engine.
- **On the page.** The boxes keep the engine's default size; the full label is the box's `aria-label` and is in "Result as text".
  Not worked around: the page does not rewrite the renderer's output.
- **Issue.** None found.

## 8. Edge labels: what the engine gives, and where it stops

- **Wanted.** The relation's name on each edge, placed so that it does not collide.
- **Engine today.** The option `edgeLabels` (an import option; per edge id `{text?, width, height}`, `portLabels` the same for ports) makes the
  layout reserve room, and the scene's `labels` list the placed boxes (`id` is the edge id, `text`, `bounds`); `@arqlet/viewer` draws them.
  Checked on the extract: in a layered drawing, grouped as containers, and organic, 41 of 45 routes get a label (the rest are omitted when
  the bounded search finds no clear place, with no message in the scene; the page counts them), and the metro (octilinear) import accepts the
  option too (45 of 45). A collapsed group's aggregated edge gets a label as well (25 of 34 with every group collapsed). The width is the
  host's measure: the page measures in the font the viewer draws (12 px, the page's font) on a canvas.
- **Not there.** (a) The `overview` operation (lenses) refuses `edgeLabels` ("Unknown overview option"), and draws no routes anyway; the
  partial graph (`openScope`) answered the first request with a demand, and the page did not try labels there. (b) The label is a
  box with a text: no label on an aggregated edge that says how many edges it stands for (the route has `weight`; the page lists it in
  "Result as text" only). (c) A label is placed per edge, so a hundred parallel edges would carry a hundred labels; there is no
  "label once per bundle". (d) Switching the labels on is a new import (the sizes shape the layout), so nothing keeps its place.
  (e) The metro view is not wired to the option (its lines have the buses' names in the data, not labels per edge). #303 (several labels
  per edge) is still open.
- **On the page.** Network, "Labels: Show relation labels" (layered, grouped as containers or lanes, organic). The text is the relation's name.

## 9. Time on edges

- **Wanted.** The employer and education relations carry start and end (Wikidata's P580 and P582); show "who worked where in 1930",
  fade by period, or order a lineage by time.
- **Engine today.** Edge properties exist as content, kept beside the snapshot in a resident session with `payload`; Cypher reads
  them (`WHERE r.since >= 1930` returned the right rows in a test on five edges) and a scene can show them as `fields`. What does not
  exist: an edge property in the graph file (the extract's format has `id`, `kind`, `source`, `target`, `weight` only, so the host
  must send a second file through `payload` into a session); `filter` by a property (see 3); a layout that uses time as an axis or an
  order.
- **On the page.** Nothing. The fetch script does not read qualifiers, and the page has no time control. This is a gap in the
  engine's reach for this use, not a fake.
- **Issue.** #539 (closed: seek on edge properties in queries). None for time.

## 10. Open ends do not follow the edge types of the scope

- **Wanted.** Around a person, with only advisor and influence edges followed, open ends only for those edges.
- **Engine today.** `openScope` with `edgeTypes` follows only those kinds, but the open ends of the scene count and list every edge
  that leaves the scope, of any kind (Heisenberg's neighbourhood along advisor and influence edges shows open ends totalling 95 edges;
  opening Felix Bloch, whose end says 14 edges out, adds one box). `expandScope` takes `at` as a list.
- **On the page.** The numbers are shown as the engine gives them, with the count of edges per end.
- **Issue.** #447 (open ends in the scene, open).

## 11. A metro drawing of several components is one wide row

- **Wanted.** The advisor lines of 42 people as one readable map.
- **Engine today.** The `octilinear` strategy lays each connected group out as a star and places the groups side by side: 24 lines
  over several components came out 5,508 by 1,758 units, so at the width of the page the text is unreadable until zoomed. The
  strategy is a property of the graph at import (`defaultStrategy`), so the Network and the Lineages views are two imports; a view
  cannot switch strategy on a snapshot. The `organic` strategy on the whole extract (200 nodes) took about 18 seconds in Node on one
  run on this machine, and a `compact` filter afterwards did not change the drawing's size; the page does not use it. These are
  observations of single runs, not measurements.
- **On the page.** The Lineages view starts zoomed in (the page's zoom buttons scale the drawing; nothing is placed by the page).
  The lineage lines are the fetch script's chains (labelled on the page), not Wikidata's.
- **Issue.** None found for the component row. Near it: #398 (single pass for organic and bus views), #310 (layout time and the edges
  entering a bounded view).

## 12. A dense overlay is a hairball

Not a missing request but the limit of the picture: with workplace and awards on (126 boxes, 316 edges), the layered drawing
(portrait, many long edges crossing) is hard to read at the width of the page, and selection plus the highlight of neighbours is what
makes it usable. There is no bundling for such a layered drawing (#133 is open for organic, radial and circular views) and no way to
route one edge kind apart from another. The `octilinear` strategy on the same graph was worse (tried and dropped).

## 13. Free direction: routes end off their boxes (an engine bug, found 2026-12-13)

- **Wanted.** Every edge of the scene ends on the box of its node.
- **Engine today.** With the graph's `defaultDirection: "auto"` (the extract's own) the scene's boxes and its route ends do not
  agree: in a node with three out-edges the routes start 63 units below the box (end ports at a height that no box has), on the
  200-node extract 734 of 1,012 route ends lie vertically outside their box, up to 57 units. The same graph with `lr` or `tb` has none,
  and `crates/runtime/tests/scene_route_ends.rs` (`routes_end_on_boxes_with_a_free_direction`) fails today, the fixed-direction control passes. It is
  in the engine's answer (`scene` right after `import`), not in the viewer, and it is independent of `filter`. In the page it showed
  as arrows ending in empty space and dashed lines ending beside a box. Not fixed in this branch.
- **On the page.** The network is imported with `defaultDirection: "lr"` (`importRequest` in `explorer-model.js`, labelled). The lineage
  view needs `auto` (octilinear refuses a fixed direction) and the partial graph is a session; their scenes were checked and have
  no such ends. `smoke.mjs` (`looseEnds`) and `browser-walk.mjs` check that every route end touches a box, in every view that draws a scene.
- **Issue.** None found; to be filed.

## 14. Groupings as containers and swimlanes (what works, what does not)

- **Wanted.** "People by institution, field or award" in the network, as boxes around the people or as one lane per group, with the
  aspects still switching.
- **Engine today.** Memberships (ADR 0022) do it: the graph carries `memberships.dimensions`, the options `groupingPriority`
  (`as: containers` or `lanes`); a `filter` on such a snapshot works, the scene has `membershipLanes` and container nodes
  of kind `membership`, and the viewer draws both. Limits found: the groups are data the host sends (the page reads them from the
  relation's edges, labelled); a person in several groups is owned by one (the first by the declared order; in the extract 27 of 42
  people with an employer are in several), the others are only held softly and not drawn as references (the Lenses view has references); the
  institution nodes of the graph cannot be the group (a separate group node is made, so with the aspect "where they worked" on an
  institution shows twice, as a box and as a container); a grouping is a property of the import, so switching one is a new layout
  (no box keeps its place) and each grouping costs one more import of the whole extract; the 15 employer lanes are 3,700 units
  tall; people without a group sit at the root outside every lane or container.
- **On the page.** Network, "Grouping": by workplace, education, field or award, as containers or swimlanes; the nodes of the other aspects (awards, fields,
  works, discoveries) stand beside the containers and lanes, outside every group (30 award boxes with awards on, tested layered and organic); a second
  grouping (GAPS 19). With the organic drawing see GAPS 18.
- **Issue.** ADR 0022; #464 (multiple membership in lenses).

## 15. The organic drawing of the network

- **Wanted.** The same aspects as a force-directed picture, switching without a long wait, positions mostly kept.
- **Engine today.** `defaultStrategy: "organic"` at import. Observed (Node, the shipped module, single runs on this machine, not a
  measurement) for an import of the aspects that are on: advisor 25 ms, with workplace 0.35 s, with awards 4.8 s, with works 18 s, all eight (200 nodes, 506 edges) 28 s,
  while the worker is busy and cannot be interrupted. A `filter` after one organic import of everything takes 24 ms and leaves the
  other boxes where they were (27 of 51 kept), but the import itself costs 19 s. Every change of aspect as a new import keeps no
  box in place (0 of 51 in each of the eight steps). Edges are drawn as orthogonal routes, not straight lines or bundles; the drawing
  is tall (1,900 by 1,800 to 3,300 units); the labels are cut by the viewer (see 7); no seed or `start` continues an organic drawing from the last one.
- **On the page.** Network, "Drawing": layered or organic. Organic imports only the nodes and edges of the aspects that are on
  (labelled: it is what `filter` shows, without the import's cost), says how long it took in the browser, and disables the grouping and
  the keep-positions switch.
- **Organic with groups.** The page's organic drawing is the import of the aspects that are on, without memberships (I did not try the
  organic strategy together with memberships, which costs seconds per import), so a grouping with the organic drawing is the engine's overview (GAPS 18). A real
  organic-in-containers layout (#724) would add: the layered view's routes and ports (the overview draws straight lines between
  centres), edge labels (the overview refuses `edgeLabels`), the other aspects' nodes (the overview takes people and the edges among
  them only), the engine's `toggle` on groups with the same routes, and one drawing for both strategies instead of a second renderer on the page.
- **Issue.** #133 (bundling for organic views, open), #398.

## 16. Details inside a box, and the properties of a node

- **Wanted.** Birth and death years, field and number of relations on the box (a second line), or in a popup.
- **Engine today.** The extract's nodes carry `id`, `kind`, `label`, `parentId`; other keys are not part of the format. Display
  `fields` (ADR 0049 section 3) need a resident session with a content payload, and the viewer's `renderSvg` draws the label only, cut at
  23 characters, on one line: no multi-line label, no box height by content (`measure` sizes a box to a width the host measured, not
  to lines of text), no `fields` text. The scene of a stateless `scene` request has no per-node properties.
- **On the page.** The facts (years, fields, relations by kind) come from the data file and from a second CC0 Wikidata file
  (`wikidata-physicists-years.json`: P569 and P570, year only, 51 births and 36 deaths for the 51 people; a living person has no death
  year), are counted by the page and are shown in an accessible popup (hover and focus, Escape hides it) and in the panel. Nothing is drawn inside a box.
- **Issue.** None found for a multi-line label or a box by content; #303 (several labels per node) is near it.

## 17. Groups can be collapsed (containers), lanes cannot

- **Wanted.** Collapse and expand each group box of "Grouping", a collapsed box says how many it holds, the edges between collapsed
  boxes are routed, and "collapse all" and "expand all".
- **Engine today.** In a worker session, `toggle {nodeId}` collapses or expands a membership container (`filter` and `toggle` mix: the
  collapsed state survives a `filter`). The answer carries `revision`, `layoutVersion`, `collapsedIds` and the scene; a collapsed group is a
  scene node with `collapsed: true`, `container: false`, `kind: "membership"` and `hiddenCount` (7 for a group of 7 people). The
  edges between collapsed boxes come back as routes between the boxes, aggregated (`weight` is the number of edges they stand for), ending
  on the boxes. A toggle that names an old layout version is refused as stale (tested). Not there: (a) **no position is kept**: every
  toggle lays the view out again, and of 44 boxes on screen 0 kept their place (observed; the same for the first collapse and for the
  last expand), so the picture jumps; (b) **no collapse-all or expand-all request**: `configure` with `levelOfDetail: {depth: 0}`
  collapsed none of the membership containers, so the page sends one `toggle` per group (15 groups, about 0.3 s in Node, one run, not a
  measurement), and a group inside a collapsed one is refused ("Container is not visible"), which the page ignores; (c) **swimlanes cannot be
  collapsed**: a lane is not a node of the scene (`membershipLanes` only), and `toggle` on its id, on the group id and on the
  membership id is refused with "Container is not visible"; (d) the viewer draws a collapsed group as a plain box with a "▸" and
  its label (cut at 23 characters, see 7), and no count and no control roles.
- **On the page.** Containers only. The header and a collapsed box are buttons (click, Enter, Space, `aria-expanded`, a label that says
  what it will do); the page adds the roles, the keys and the "N hidden" text from `hiddenCount` to the viewer's output (labelled in
  the code, WORKAROUND), keeps the focus on the box after the toggle, and says in the status how many boxes kept their place. For lanes the buttons
  are disabled and the note says why. Answers that arrive after a newer request are dropped (`token`), and the session's requests run one
  after the other, each naming the revision and layout version of the last answer.
- **Issue.** None found.

## 18. Organic with groups is the overview (what works, what does not)

- **Wanted.** The organic drawing with the people grouped by workplace, field or award, as in the Lenses view, with the same aspects,
  popup and details, and groups that collapse.
- **Engine today.** `overview` with the groups the host sends (`options.groups`, ADR 0034, a person's groups as paths, so a second grouping nests
  by path), `leafShape: "box"`, `nodeBudget` and `expand`: with the budget set to the number of roots (one per top group, one per node without a
  group) every group not named in `expand` is one shut disc, and `cut.collapsed` and `cut.hidden` say which and how many people each holds; the edges
  are lifted onto shut discs and `edgeWeight` is the count of the edges one stands for. With `start: {carry: true}` in a session the places of what
  stays are kept (opening one group: 47 of 47 other places identical, tested). A person in several groups is drawn once and as a reference in each
  other group. Nodes that are in no group (the award, field, work and discovery nodes of the aspects that are on) are roots beside the groups, with
  the edges to the people inside the groups (checked: awards on adds 30 boxes and 219 of 219 edges; all aspects 478 of 506 lines).
- **Edges "missing" (owner report, checked on the live page and in Node).** With advisor and influence on, 45 of 45 edges are drawn (11 end on a
  reference box in the other end's group). What looked missing was: (a) before this fix, every edge of another aspect, because the page sent the
  overview a people-only graph (a page filter, GAPS 4); (b) **edges inside a shut group** are not drawn (`cut.edgesInside`; the status now says how
  many); (c) **parallel edges are merged into one line**: the overview keeps one line per ordered pair of nodes and adds the counts in `edgeWeight` (documented, #532), so an `employer`
  and an `educated at` edge between a person and the same institution, or a `notable work` and a `field of work` edge to the same work, are one line labelled
  "2 edges" that has the kind (colour, dash) of the first (28 of 506 edges with all aspects on: 478 lines whose weights add up to 506; 20 employer and 8 notable
  work). The count is kept, the second kind is lost on screen. The layered scene draws every edge as its own route (506 of 506). The status says so.
- **Not there.** No routes (straight lines between centres, through discs); no relation labels (`edgeLabels` is refused); a node of the grouping
  relation is both a group and, with "where they worked" on, a loose node beside it (GAPS 4); collapse is a budget trick (`nodeBudget` + `expand`),
  not a toggle: the page names the open groups in every request, and a budget smaller than the roots would gather groups into an aggregate. The
  hide set of the aspects does not apply to the overview: the page builds the graph of the aspects that are on itself.
- **On the page.** Network, Drawing organic, a grouping chosen: the status and the controls say "Organic grouping via the overview". Group headers and shut
  discs are buttons (Enter, Space, `aria-expanded`); collapse all and expand all; labels are disabled. Provisional, like the overview.
- **Issue.** #724 (organic in containers). A real organic-in-containers layout would also give routes, labels and one drawing for both strategies.

## 19. A second grouping (what the engine supports)

- **Wanted.** Two groupings at once, for example workplace and field: nested (workplace, then field inside), or two dimensions with a priority.
- **Engine today (layered, ADR 0022).** `memberships.dimensions` takes several dimensions and `groupingPriority` ranks them: the first criterion that
  assigns a person owns it; later criteria hold it softly. Tried on the extract (employer, then field of work), all with 0 route ends off a box:
  (a) **nested**: one dimension whose groups have a `parent` (host data): 15 workplace containers with 24 field containers inside them; a person
  in several fields is in several children (soft, only the first holds the box); (b) **outlines**: employer as containers and field of work as a second dimension
  `as: containers` gives `membershipHulls` outlines in pieces (18 outlines on 51 people), drawn by the viewer without fill; (c) **lanes**:
  field of work as lanes next to employer containers (26 lanes), or two lane dimensions (a grid; at most two lane criteria); lanes first with
  containers second also works (12 lanes, 5 containers). `holdMemberships: true` gave the same counts in one trial (not examined further).
- **Not there.** (a) Nested containers are not a priority of two dimensions: the first dimension's containers do not contain the second's;
  the page makes one dimension with parent groups (a person without a field stays in the workplace group, one without a workplace is not
  grouped). (b) Lanes cannot be collapsed (GAPS 17), and nested groups collapse one by one. (c) Organic: the overview nests groups by path, so only
  "nested" is offered there; no outlines and no lanes. (d) A person in several groups is owned by the first only (#464, multiple membership, open
  for the layered drawing). (e) The groups themselves are host data (#711, group by relation: the engine does not group by a relation), and
  an organic-in-containers layout is #724. The page offers nested, outlines and lanes for the second grouping in the layered drawing, nested in the organic one.
- **Issue.** ADR 0022; #464, #711, #724. (#721 and #726 are named by the owner; I did not read them, so no claim is made about them.)

## What worked as wanted (for the record)

Lens switching that keeps one person where they were (`start: {carry: true}` with `focus`, in a resident session: the held person's
place is identical before and after in every switch; with a stateless `start.nodes` the focus is not held). Cypher questions
over the whole graph with answers checked against an independent reading of the file. A stale `filter` refused. A scope session with the
demand loop, open ends in the scene, and `expandScope`. `measure` sizing boxes. Identical output on a second run for every view (the
one field that differs between sessions is `overview.version.epoch`, which counts the module's sessions).
