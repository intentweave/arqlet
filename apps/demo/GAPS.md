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
- **Issue.** #532 (closed: boxes), #641 (open: level 4).

## 7. Labels are cut at 23 characters by the viewer

- **Wanted.** "Great Cross with Star and Sash of the Order of Merit of the Federal Republic of Germany", whole.
- **Engine today.** The engine's `measure` sizes a box to the width the host measured (tested: asked for a width, the scene box has
  it; the height may grow to fit ports). `@arqlet/viewer`'s `renderSvg` draws a leaf's label as `label.slice(0, 23)`
  (`packages/viewer/svg.js`), so a wider box does not show more text. This is the viewer, not the Rust engine.
- **On the page.** The boxes keep the engine's default size; the full label is the box's `aria-label` and is in "Result as text".
  Not worked around: the page does not rewrite the renderer's output.
- **Issue.** None found.

## 8. Edges have no label

Edges carry a kind and no label, so the kind of a relation is told by colour and dash and the legend, not on the edge. #303 (multiple
labels per node and per edge) is open and is about sets of labels; a single drawn edge label is not an engine feature today.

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

## What worked as wanted (for the record)

Lens switching that keeps one person where they were (`start: {carry: true}` with `focus`, in a resident session: the held person's
place is identical before and after in every switch; with a stateless `start.nodes` the focus is not held). Cypher questions
over the whole graph with answers checked against an independent reading of the file. A stale `filter` refused. A scope session with the
demand loop, open ends in the scene, and `expandScope`. `measure` sizing boxes. Identical output on a second run for every view (the
one field that differs between sessions is `overview.version.epoch`, which counts the module's sessions).
