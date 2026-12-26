# ADR 0055: A lens with a chosen rendering: the union scope, rendering as a request key, carry between lenses

Date: 2026-12-16.
Status: accepted 2026-12-16 (owner): the five decisions of section 2, and the proposed answers of section 6 as the answers (6.1 is confirmed by the L3 measurement). L1, L2 and L3 are built; nothing beyond that is. Provisional throughout: every request shape is a sketch.
Issue [#726](https://github.com/intentweave/arqlet/issues/726) (grouping plus filter as a lens, rendered with every layout).
Amends: [ADR 0049](0049-lenses-over-partial-graphs.md) (the addendum "A lens rendered with any layout": A2 decision 4, A8, A14 item 8, and A5 for carry), [ADR 0034](0034-overview-lenses.md) (section 7: "a lens view has no layered drawing"), [ADR 0050](0050-lens-expression.md) (section 4 and decision 4: the lens references the session's one scope).
Relates to: [ADR 0037](0037-local-toggle-default.md) (local toggle), [ADR 0044](0044-scope-demand-queries.md) (demand), [ADR 0053](0053-view-source-split-unbounded.md) (chunked source), [ADR 0054](0054-one-write-model-for-sessions.md) (revisions as an immutable base plus a chunked delta; accepted 2026-12-16, on its own branch until merged).

## Why

#726 asks for a lens defined as a subgraph (ADR 0050) plus a grouping (`grouping`, by kind or by relation, #711) plus a filter, with a rendering the host can choose, and for a regroup without a new import. The addendum of ADR 0049 already accepted most of the design (2026-12-13), and its steps 1 to 3 are built in part. Five points were open or are now answered differently:

- who owns the resident members when several lens views exist (A8 said "one scope per session"; a layered rendering needs its members resident, so the answer decides memory);
- where the rendering is stated (A14 item 8: no request-level override);
- what carry does across lenses for groups that exist in one lens only (A5, #749);
- how a write reaches the lens views, now that ADR 0054 fixes what a revision is;
- which operations a layered lens view takes (A6, built in part).

This ADR decides these and leaves the rest of the addendum as it is. It builds nothing.

## 1. What exists today (checked on main, 2026-12-16)

| Part | State | Where |
|---|---|---|
| Operation `lens` with `grouping` (`kind`; `relation` with `container` source or target), `filter`, `render {strategy, as}` | built in part, provisional | `crates/runtime/src/lens_render.rs`, tests `lens_render::`, oracle `examples/lens/oracle.py` |
| Layered containers, lanes, `toggle` (one id, or `containers: all / depth / list`), `start.carry` on toggle | built in part; lanes cannot collapse (#727) | same |
| `pack`, `overview` (alias), `organic` (pack with organic forces inside; `form` says so) | built in part (#803) | `lens_renderings::` |
| A group that is a node: drawn once as a container with the node's label, never also a leaf | built | `lens_render.rs` header |
| Carry on a switch of grouping or filter | built in part: append (#833) and removal (#866) keep every shared box; other switches use pins and keep few boxes | `lens-carry-20261215.md`, `lens-carry-removals-20261216.md`, `lens-switch-20261213.md` |
| Carry across strategies | refused, naming #749 | addendum step 3 notes |
| `subgraph` as a key of a lens | a key exists (ADR 0050 step 1b); `lens` does not render it | `specification.md` row "Lens expression, step 1b" |
| Lens view over a shared source (`openView`) | overview form only; a layered lens view lives in an `EngineSession` | ADR 0034 section 7 |
| Scope | one per session (ADR 0043); a lens references it | ADR 0049 A8, ADR 0050 decision log 5 |

Measured so far (loaded Apple M3, read as orders of magnitude): a switch that only removes keeps 127 of 127 and 376 of 376 boxes at 100 and 300 persons and costs 6 to 32 ms against a fresh 4 to 58 ms (`lens-carry-removals-20261216.md`); an add-only switch at 100 persons costs 13 to 22 ms against a fresh 17 to 21 ms, and at 300 and 1,000 persons the pins path keeps 20 of 376 and 25 of 1,247 boxes at 1.2 to 2.6 times a fresh request (`lens-carry-20261215.md`). An overview lens view that shares the graph costs about a third of the source when laid out (`lenses-shared-20261205.md`).

**Not measured:** the memory of one layered lens view beside another; the union scope against one scope per view; a regroup against a fresh import on a lens with `subgraph`; re-derivation after a write on a chunked or compact base; carry across strategies.

## 2. Decisions at a glance

| # | Question | Decision (owner, 2026-12-16) |
|---|---|---|
| 1 | Scope | The session holds the **union of the members** resident for its lens views, each counted once and reference-counted by the lenses that need it. A lens is a filter over the union. |
| 2 | Where is the rendering stated | A **key of the request**, with a **default in the lens**. |
| 3 | Carry between lenses | By node id; containers that exist in only one lens are placed new and reported. |
| 4 | Operations of a layered lens view | `scene`, `toggle`, `refine`. `patch` goes to the source and the lens re-derives. No direct lens edits. |
| 5 | A group that is a node of the graph | Drawn as a container carrying the node's label. |

## 3. Decisions

### 3.1 Scope: a union, counted once

The session holds one set of resident members: the union over its open lens views of each view's members (after `subgraph`, before `filter`). Each member and its adjacency are held once; a count says how many lens views need it. A lens view is a **filter and a grouping over the union**; it owns no members.

- Several lens views side by side are possible, in any renderings. Memory holds each member once; what a view adds is its own groups, references, places and drawing.
- Opening a view adds the members it needs that are not resident (a demand, ADR 0044, on a partial graph) and raises their counts. Closing or re-defining a view lowers them; a member whose count reaches zero is released (`evictScope`, ADR 0043). Re-definition adds first and releases after, so a switch never drops a member the new lens needs.
- This **amends** ADR 0049 A8 and ADR 0050 decision log 5 ("the session holds one scope; a lens references it"): the session's scope is the union. A lens without `subgraph` still uses the session's whole resident graph (unchanged). The answer to "one scope per lens view" stays no: the cost ADR 0034 section 9 removed does not return, because the union is not multiplied by the number of views.
- **A write** (ADR 0054) publishes a new revision: an immutable base plus a chunked delta. Every lens view holds the revision it was derived from. A view does not edit anything. After a write each lens view **re-derives from the new revision** (members, groups, references, drawing), on its next request or when the host asks (`catchUp`, provisional). Until then it answers as ADR 0034 section 7 says: reads in the source's terms with `behind` and `viewRevision`; `lens`, `scene` and `toggle` refused naming both revisions. A request that carries an older `revision` or `lensVersion` is refused naming the old and the current value; nothing is applied silently (ADR 0049 A7, unchanged). The union is recomputed from the views' new member sets, so a member a write removed leaves every view that held it.
- A view pinned to an older revision (ADR 0054 section 4) reads that revision's base and delta, does not delay the write, and is released with the revision.

### 3.2 Rendering is a key of the request, with a default in the lens

`render: {strategy, as}` stays a key of the lens, as the default for views of that lens (ADR 0050: the parts are independently switchable). A `lens` request may carry `render` too; its value is then used for that answer and for the view it opens or switches. A switch of rendering does not change the lens definition; it advances `lensVersion` of the view.

- This **amends** ADR 0049 A2 decision 4 and A14 item 8 ("a switch is another definition under another name; no request-level override"). Reason: the same lens rendered three ways side by side would need three names, and the members, groups and references would still be the one resolved lens (A2 decision 5).
- The resolved lens is computed once and read by every rendering, so members, group ids and reference ids are identical in every answer (unchanged). `render.form` still says the form drawn.
- A `render` the strategy does not allow (`lanes` with `organic`) is refused naming both, as today.

### 3.3 Carry between lenses, by node id

A switch of grouping, filter or rendering within the layered strategy carries by id: node ids, group ids and reference ids (ADR 0049 A5, with the paths of #833 and #866 where they apply). The answer lists `kept`, `moved` (with `cause`), `added` and `removed`.

- A **container that exists in only one lens** is not carried. If it is new, it is placed new: around the carried places of its members when it has some, fresh when it has none; the answer lists it in `added` with `placed: "new"` (provisional name). If it existed only in the lens before, it is dropped, its members keep their places, and it is listed in `removed`.
- A box present in both lenses under a different parent is a move between containers; it keeps its place only where the layout allows, and is listed as `moved` with the cause.
- Where the local paths do not apply, the pins path runs and the answer says so (`carriedBy`, `declined`); `start.carry: "required"` refuses (unchanged, #749).
- The path that lays the lens out from the old order (#749, `carriedBy: "order"`) reads each area's old ranks in one row, rank after rank (#1025). A layout takes the order within a new rank from a box's share of its old rank, so ranks that merged were interleaved. Where no box stays in its group (a regrouping of everything) there is nothing to keep, and the lens is laid out as a fresh request lays it out (#1025).
- Across strategies the carry is by centres as seeds, a weaker guarantee that the answer states (ADR 0049 A14 item 5, unchanged). It is not built.

### 3.4 Operations on a layered lens view

| Operation | Layered lens view |
|---|---|
| `lens`, `scene`, `toggle` (also `containers`), `refine` | allowed. `refine` works on the derived graph and writes nothing |
| `find`, `details`, `query` | allowed as today; `query` reads the whole graph at the source's revision |
| `patch`, `add`, `change`, direction, route edits | refused naming the operation and the lens: the edit goes to the **source**; the lens view falls behind and re-derives (3.1) |
| `filter` operation | refused naming the lens: its `filter` is the filter |

There are no direct lens edits: a lens is a derived graph, and a lens whose groups come from edges has other groups after a patch of an edge, which only a re-derivation gives. Pack and organic lens views keep the refusal of `scene` and `toggle` until a step builds them. This **amends** ADR 0034 section 7 ("a lens view has no layered drawing") for the layered strategy, as ADR 0049 A6 already stated.

### 3.5 A group that is a node of the graph

With `by: {relation, container}` the node at the container end is the group: drawn once, as a **container carrying the node's own label**, never also as a leaf. Its group id is the node id (nested `parentId/id`), and `groups[].of` in the answer names the node (built; ADR 0049 A2 decision 3). In the union scope the group node is demanded as a group, not added as a member (A8).

## 4. Steps

Each step lands behind the existing options. Acceptance is written first, as requests and answers through `dispatch`, to hold in split, browser-only and backend-only mode and for any `threads` value. The expected answer comes from outside the implementation: `examples/lens/oracle.py` and, for the subgraph, the same lens as a Cypher query on the full graph. The smallest step (groups by kind as containers in a layered rendering) exists already (L0); the steps below are what remains.

| Step | What | Acceptance (#726 criteria as request and answer) | Measure |
|---|---|---|---|
| L0 | **Built, for the record:** groups by kind or relation as containers, layered, `toggle`, node as group | criteria 1, 2 and 6 in part; the existing `lens_render::` tests | none new |
| L1 | `render` as a key of the request with a default in the lens | the same stored lens with `render` layered, organic, pack, layered: members, group ids and reference ids equal in all four and equal the oracle's; the second layered answer equals a fresh request's (criterion 4); `lensVersion` advances; `lanes` with `organic` refused naming both | none |
| L2 | Carry report for containers: `added` with `placed` for a container in one lens only, `removed` for one that left | switch `grouping` from kind to a relation with `start: {carry: true}`: shared leaves keep their places or are listed as `moved` with a cause; every new container is in `added`, every dropped one in `removed`; the counts equal the difference of the oracle's two group trees (criterion 5) | regroup against a fresh import at 100, 300 and 1,000 persons, same machine, interleaved, as `lens-carry-removals-20261216.md`; no figure for criterion 5 before it |
| L3 | Union scope with reference counts; two layered lens views side by side in one session | views A and B over overlapping subgraphs: a `memory` request names members, counts and bytes, each shared member once; closing A releases only members B does not need; re-defining B adds before it releases; each view's members and scene equal those of the same lens alone | memory of the union against the sum of two single-lens sessions, 10k and 100k members, overlap 0, 50 and 100 %; decides question 6.1 |
| L4 | A write reaches the lens views on ADR 0054 revisions | after a `patch` that adds a `worksAt` edge, view A (`catchUp`) shows the member in its new group and `lensVersion` advanced; view B, not caught up, answers `find` with `behind` and refuses `scene` naming both revisions; `lens` with `revision` 6 on a source at 7 is refused naming both; `patch` sent to a lens view is refused naming `patch` and the lens (criteria 6 and 7); the same over a chunked and a compact base | re-derivation after a one-node patch against a fresh `lens`, 100k and 1M members, chunked base; depends on ADR 0054 step S0 |
| L5 | `subgraph` inside the lens, partial graphs and demand over the union | criterion 8: with only p1 resident, `lens` answers a demand for the relation's adjacency and the group nodes; after the blocks the answer equals the full-graph answer; while blocks are missing it says what it did not cover | demand rounds against a fresh scope session; waits for ADR 0050 step 1 (#657) |
| L6 | Carry across strategies by centres; `toggle` of a pack as a shut disc; `refine` on a layered lens view tested | A, B, A of criterion 4 with `start.carry`: centres of shared nodes are the seeds and the answer states what was kept; `toggle` of `i1` in the pack form shuts disc `i1` | carry across strategies on the 300-person fixture |
| L7 | Container levels 3 and 4 of ADR 0034 as a lens with `subgraph: {seeds: {subtree: id}}` and carry from the lens above | ADR 0049 criterion 11 | none |

L3 status (2026-12-16, provisional): built in an `EngineSession` (not the shared store, so 6.9 stays open): `lens` takes `view: name` and a lens takes `subgraph`; `memory` answers `lensUnion` (members, counts, bytes held once and apart); `{op: "lens", close: name}` releases what no other view needs; a view over `maxBytes` is refused as `tooLarge`. The measurement (`benchmarks/results/lens-union-scope-20261216.md`) confirms 6.1: the members are the source graph's and count there, what a view adds is its drawing, which is not shared between views yet (the drawings of two views equal those of two sessions), so the budget counts drawings and union together. After a write the views are not re-derived (that is L4): each keeps the members it recorded when drawn, and `lensUnion.perView` names its `sourceRevision` and `behind: true`, so the counts, `released` and `kept` agree with `union.members` and describe the views as drawn. Not measured: 100,000 members (a layered view stops at 10,000 members and a `subgraph` at its demand limit).

Sharing between views (2026-12-25, provisional; #1132): the lists of a view's derived graph that equal the source's or another view's are shared, not copied (`lens_share`), the cached structure of a view is dropped, and `memory` and `maxBytes` count a view's derived graph, each shared list once. A further view of the same lens then adds its own boxes, routes and plans (`benchmarks/results/lens-share-members-20261225.md`). Not shared: node lists that differ in `parentId` (other groupings; node strings would need a shared string type), edge lists that leave out more than an eighth (`SharedVec` copies them) or are in another order, and the overview of a pack or organic view. 6.9 stays open.

L5 status (2026-12-24, provisional, #1028): built. `lens` on a scope session demands the group nodes of a relation grouping and the levels of its `subgraph` with the blocks of ADR 0043 and `round`, naming only ids that neither the session nor a block holds completely; after that the answer equals the full-graph answer, with `completeness`. Demand rounds against a fresh scope session (the graph of `lens_partial::`): relation grouping 1 (the group nodes); a `subgraph` seeded by a subtree (one leaf) with `hops` 0 to 3 takes 1 to 4 rounds (`hops` + 1: the seed's children are certified first), whether the session was opened on the seed or elsewhere. **This departs from 3.1 in one point:** the blocks are read for the request only, as for a query (ADR 0044 section 3); the members a lens loads are not merged into the session's scope, so the host keeps the blocks and sends them again, `lensUnion.bytes` does not count them, and `evictScope` releases nothing of them. A host that wants them resident expands the scope. The owner accepted this departure on 2026-12-24; merging them is a follow-up issue. Without `subgraph` the lens covers the session's members and group nodes only. Refused by name: a query seed, a grouping by query with a `subgraph` or on an incomplete scope, and a relation grouping or `subgraph` on a scope that follows some edge kinds only.

L5 follow-up (2026-12-25, provisional, #1218): `retain: true` on `lens` closes the departure from 3.1 as an opt-in. The lens is drawn as without it, then the ids its blocks resolve join the scope as by `expandScope` (the same certification and the same patch path; nothing evicted for them). So retaining changes the session: revision, drawing and change log, and the other lens views are behind until asked again. Two facts that members alone do not say are kept in the expansion record (`lens`): the containment children a block certified, and the group ends of a relation grouping, whose own groups the same grouping does not read (as without `retain`). Without `retain` nothing changes.

Order: L1 and L2 are independent and small; L3 before L4; L5 after L3; L6 and L7 last. When L1 or L3 is built, `docs/specification.md` section 8 gets its row.

## 5. What must be measured

| Question | How | Until then |
|---|---|---|
| Memory of the union scope, one view beside another | `memory` request on a session with one, two and three views; overlap 0, 50, 100 %; native and WASM; 10k, 100k, 1M members | no claim that the union is cheaper than one scope per view |
| Cost of a regroup against a fresh import | the interleaved rounds of `lens_switch` (fresh, fresh with snapshot, carried), with and without `subgraph`; 100, 300, 1,000 persons and a 100k graph | no claim that a regroup is below a fresh import (criterion 5 stays open; the pins path costs 1.2 to 2.6 times a fresh request at 300 persons or more) |
| Cost of re-deriving after a write | one-node patch, then `lens` on each view, against a fresh `lens`; chunked and compact base (ADR 0054) | no claim that views follow a write cheaply |
| Boxes kept by carry | `kept` of total on removals, appends and regroups, tolerance 0 | the tolerance of `start.carry` stays open (ADR 0049 A10) |

Every figure goes into `benchmarks/results/` with machine, build, seed and request, on an idle machine. A lens without the new keys answers byte for byte as before; the stored fingerprints are checked after any change.

## 6. Open questions, each with a proposed answer

| # | Question | Proposed answer |
|---|---|---|
| 6.1 | Does the union count against the session's memory budget, and what happens at the cap? | Yes, together with the views' drawings. Over it, the open of the view that would exceed it is refused naming the budget, or the view opens collapsed (ADR 0049 A14 item 6); no view is evicted silently. Decided after the L3 measurement. |
| 6.2 | Is the reference count a count of views or of lens definitions? | Of open views: two views of one lens count twice, so closing one does not release what the other shows. |
| 6.3 | Are communities computed on the union or on a view's members? | On the view's members (after `subgraph` and `filter`), so a view's groups do not depend on the other views; ADR 0050 section 4 left it open. |
| 6.4 | Does a stale lens view re-derive on its own? | No. On its next request or on `catchUp`; the engine does no work unasked (as ADR 0054 for folds). The answer recommends a catch-up when a view is behind. |
| 6.5 | Restoring places when a group is expanded again | Out of scope here; a re-expansion keeps the places of the collapsed drawing. Revisit after L2. |
| 6.6 | Multiple membership and overlap as regions (#733) | Unchanged: a primary place plus references in every rendering; overlap is its own option and out of scope. |
| 6.7 | Same mechanism for levels 3 and 4 of ADR 0034? | Yes: a lens with a subtree `subgraph`, rendered layered, with carry from the lens above (ADR 0049 A2 decision 15); step L7. |
| 6.8 | A `patch` of a group node's label | An edit of the source; the lens re-derives and the container shows the new label. No lens-side rename. |
| 6.9 | Where do several layered lens views live: an `EngineSession` or the shared store (`openView`)? | The layered lens view moves into the shared store with L3 so the union has one owner; until then a union exists per `EngineSession`. |

## 7. Consequences

- The addendum's text is not rewritten. This ADR is the amendment; where they differ, this ADR holds. A later edit of the addendum should point here at A2 decision 4, A8 and A14 item 8.
- Defaults and fingerprints stay: every new key is optional.
- Provisional names: `render` on the request, `catchUp`, `placed`, the union's `memory` fields.
- Not claimed: any speed or memory figure for the union or for a regroup. None exists.

## 8. Amendment (2026-12-19, provisional): organic and pack drawn as containers with a scene (#726)

Until now `render.strategy` `organic` and `pack` answer with the overview (section 1, row "pack, overview, organic"; ADR 0049 A2 decision 7): groups as packed discs, edges as counts in `overview.links`, no routes. The owner decided on 2026-12-19 that the organic and the pack rendering of a lens must be built in 0.20 as containers with a scene, as the layered one is. Nothing here changes what exists: the overview form stays, and a request without the new key answers byte for byte as before.

- **Request.** `render: {strategy: "organic" | "pack", as: "scene"}` (a key of the lens or of the request, as 3.2). `as: "scene"` with `layered` is refused (the layered rendering draws `containers` or `lanes`); `as: "scene"` with `overview` is the pack. `busStyle`, `trunks`, `edgeLabels` and `members` stay refused with these strategies, naming key and strategy.
- **Drawing.** The resolved lens is the same for every rendering: the derived graph holds the members as leaves, the groups as containers and a reference as a leaf, with the edges between members lifted to siblings. It is imported with `liftEdges`, so a lens drawn as a scene is an ordinary snapshot with a scene, routes and `geometryIssues`. Organic sets the strategy `organic` on every area and `organicMethod: constructive` (ADR 0056; `auto` was measured and rejected for this rendering: it takes the stress path in the small areas of a lens, whose routes between groups then cross other groups, 117 line-node hits on 300 persons against 0, `benchmarks/results/lens-scene-726-20261219.md`). Pack sets `packComponents` (the engine's packing of the connected components of a layered area in rank space). This pack is not the overview's disc packing: the discs have no routes, and a drawing of routes around placed discs does not exist; it is a layered drawing whose components are packed. A lens that needs the disc form keeps `as: "containers"` with `pack`.
- **Answer.** The layered answer (`scene`, `groups`, `references`, `dropped`, `collapsedIds`, `snapshot` in the stateless form, the versions) with `render: {strategy, as: "scene", form: "scene"}`, and for organic `method: "constructive"`. Members, group ids and reference ids are those of every other rendering.
- **Refused on such a lens, naming the operation and the strategy:** `toggle` and `containers` (they open and shut groups of the layered pipeline), statelessly, on a snapshot of a scene lens and in a session; `start.carry` to or from a scene (places across strategies are #749's later step; a switch within one scene strategy without `start.carry` is a fresh drawing). `lanes` and bus lines with these strategies stay refused as in 3.4. Operations of a snapshot (`patch`, `refine`) are not routed through the lens view and are unchanged.
- **Not claimed:** speed or quality beyond `benchmarks/results/lens-scene-726-20261219.md`. Provisional names: `as: "scene"`, `form: "scene"`, `method`.

## 9. Amendment (2026-12-23, accepted by the owner 2026-12-23, provisional; nothing is built): organic and pack as one strategy family

From a discussion with the owner on 2026-12-23. This is a proposal; nothing in it is built, and nothing here changes what exists. Why this ADR and not a new one: the amendment is of the size of section 8 (a decision on the renderings of a lens, with steps and open questions), it changes what A2 decisions 4 and 7 of ADR 0049 say about `pack` and `organic`, and this ADR already holds the amendments of those decisions (section 7). A new ADR is for a new subject.

**Context.** Today the lens renderings `pack` (alias `overview`) and `organic` are the overview's form: groups as packed discs, edges as counts, no routes (section 8 above and ADR 0049 A2 decision 7). `organic` there is the fallback of decision 7: the same disc packing with looser forces (`ORGANIC_CHARGE` 0.6, `ORGANIC_GRAVITY` 0.03 in `crates/runtime/src/lens_render.rs`), "until organic inside containers exists (#724)". Since then organic with a grouping exists as a layout (#724, #1146; the spec row "Organic drawing with a grouping": containers as organic areas, routes, built in part), and section 8 draws a lens with it as `as: "scene"`. So two drawings of "groups placed organically" exist, with different code, different outputs and different limits. Galaxy and orbit are styles of the overview's page only, although they are drawing styles, not layouts.

### 9.1 Decision

1. **One family, three axes.** Organic and pack are one strategy family: organic with a hierarchical grouping. The axes are:
   - **Grouping:** containment (default), communities, a lens grouping (ADR 0049 A2 decision 2), or a Cypher grouping (#753).
   - **Placement per level:** by forces, packed, as today's overview; or by stress, as the organic layout.
   - **Form:** discs with aggregated links and no routing (overview scale), or boxes with routed edges (exact; small to medium views).

   `pack` and `overview` are the preset "hierarchical grouping, forces, discs". `organic` is the preset "grouping, stress, boxes". Other combinations are named in 9.3 and are not promised.
2. **The fallback goes when the real organic is measured.** The organic fallback of the lens rendering (the loose-forces disc form) is replaced by the organic with containers (#724) once the measurement of #1178 exists. Until then it stays, with its answer (`form: "pack"`, `inside: "organic"`) unchanged.
3. **Galaxy and orbit are renderer styles.** They work on a 2D layout and apply to any scene with groups, not only the overview's page (#1177). A true 3D layout is not decided; it is looked at only if the pseudo-3D is not enough.
4. **What stays different, and why.**
   - *Scale.* The disc form goes to 100K nodes with budgets and progressive steps (ADR 0051). Stress with repair works at a few thousand nodes, until the single pass for organic (#398) and the import time on dense inputs (#722) are done.
   - *Output.* Joining the code paths changes the overview's output. That happens only behind an option, and only after #1178.
   - *Stability.* The continuations of the overview (arranging the interior of given clusters later without moving anything else, #235; keeping nodes near their old places when the partition changes, #239) must hold in the joined form. A joined form that cannot keep them stays a separate form.
5. **Steps and checks.**
   1. Measure first (#1178): pack against organic with forces and discs, on the same views, with machine, build, seed and request recorded in `benchmarks/results/`.
   2. Then an option (default off), so that a request without it answers byte for byte as before.
   3. Then the default decision by the quality gates of CLAUDE.md "Benchmarks" (valid geometry, complete edges in logical direction, 0 line-node hits, crossings and bends against the existing drawings on the same views, recorded timing), never by intuition; the stored fingerprints are checked after any change.

### 9.2 Consequences

- ADR 0049 A2 decision 7 is amended by 9.1 item 2 (it points here). The text of section 8 stays: `as: "scene"` is the boxes preset of this family.
- Naming and presets are provisional. No speed, memory or quality figure is claimed; none exists for the joined form.
- No default changes, no request shape changes, no output changes by this amendment.

### 9.3 Open questions (not decided)

| # | Question |
|---|---|
| 9.3.1 | Naming in the request: `strategy` plus a preset name (`pack`, `organic`), or explicit axes (`grouping`, `placement`, `form`)? |
| 9.3.2 | May forces per level and stress per level mix in one drawing (for example forces for the upper levels, stress inside a group)? |
| 9.3.3 | How do communities interact with containment in the boxes form (a community across containers, a container holding several)? |
