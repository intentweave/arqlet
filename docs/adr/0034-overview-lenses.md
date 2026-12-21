# ADR 0034: Overview lenses: several viewpoints on the same model

Date: 2026-12-02.
Status: proposed. Provisional (section 13, the containment mode, is proposed until the default is decided); step 1 (named lenses and switching), step 2 (focus), step 3 (cut depth), multiple membership (#376), lenses as views over a source with a snapshot each (section 7, #430) and the boxes level of section 14 (`leafShape: "box"`, #532, opt-in) are built, the rest is not. Builds on the overview
(`groups`, `start.carry`, #239), group ids (`GroupStep`, `compressGroups`, `shownBy`, #355) and
[ADR 0033](0033-shared-source-many-views.md) (shared source, many views).

Issue: #356. Relates to #296.

## Context

The same nodes can be grouped in several ways: by folder path, by module, by containment, by detected community. A host
that wants to show these gets one overview per hierarchy, today by sending a new `groups` each time. That works, but:

- Each hierarchy is a request of its own with its own `groups` object; the host keeps the definitions and resends them.
- Two overviews of one source share almost no nodes: the group nodes differ, and every container's disc is measured from
  its own arrangement. `start.carry` starts the leaves from their earlier places, but the forces, the new padding and
  the re-centring of each container move them again, so little of the earlier picture is left.
- A node that belongs to two modules could be in only one group of a hierarchy (now: a primary place and references, section 2).
- A deep hierarchy has to be cut by the host before it is sent.

## Terminology: model, lens, view

| Term | Meaning here | ISO 42010 (MBSE) |
|---|---|---|
| **Model** | The whole graph (the source, ADR 0033). A lens never changes it. | the system's model / architecture description |
| **Lens** | A named, reusable definition of how to show the model: a grouping, what to hide, layout options. No per-user state. | viewpoint (the conventions for constructing a view) |
| **View** | The state of one user on one lens: which lens, what is expanded or collapsed, focus, pinned positions. ADR 0033's view descriptor. | view (a representation of the model governed by a viewpoint) |

A lens only **hides and groups**: it adds group nodes and chooses what the representation collapses, and the graph under
it is the same. Per-user state (focus, positions, open containers) stays out of the lens; it is the view's.

## Decision

### 1. A lens is groups, representation and options

`lenses: {name: {groups?, options?, configSet?, intent?, depth?}}`, nothing else (a bare `groups` definition is refused: the
feature is unreleased):

- `groups`: node id to a path of steps, each a name or `{id, label?}`, exactly `options.groups` (#355 ids).
- `configSet` and `intent`: the overview's existing way to hide: the representation rules by kind (`collapsed`,
  `structured`, `organic`), the level of detail, and per-node decisions. **There is no separate filter in the overview
  and none is added**; what a lens hides is what its representation collapses. A node a lens must drop altogether from
  the model is outside this ADR (the model stays whole).
- `options`: layout options (`communities`, `satellites`, `hubs`, `compressGroups`, `gap`, ...).

Group ids are those of #355, so a lens's groups keep their ids in every request and the host can name them in `intent`,
`radii` and `start`.

Request (provisional):

- `lenses` registers lenses. A session keeps the last `lenses` it was given (a request that gives them again replaces
  the set; one that gives none leaves it). A request without a session carries them itself.
- `lens: name` applies the lens: the request is read as if its `groups` and `options` were in `options`, and its
  `configSet` and `intent` at the request's top level. **Merging is by key and never silent**: the request's own
  `options` merge with the lens's, and a key both give (`groups` included), or a `configSet` or `intent` both give, is
  refused ("give it in one place"). A name that is not registered, or a lens with another key, is refused; a refused
  request changes nothing.
- Example: `lenses: {folders: {groups: byFolder}, modules: {groups: byModule, options: {compressGroups: true},
  intent: {decisions: {'m:legacy': 'collapsed'}}}}`, then `lens: 'modules'`.

The session's registry is a **stopgap**; a lens view's descriptor can carry the lens itself (section 8, #376). Until then a host
resends `lenses` whenever the engine may have forgotten them (after `release` of the overview, a restart, recovery);
`createOverviewSession` does it with every request that names a lens. `options.groups: null` together with `lens` is
refused (any `groups` key is), and `options` that is not an object gives the usual "options must be an object" error.

Because the lens's groups and options become the request's, the session's hierarchy key (`groups`, `compressGroups`, `communities`, ...)
already tells whether its clusters hold. Switching builds the other hierarchy from the graph the session has: no import,
no new graph on the wire. Switching back builds it again (no per-lens cache in step 1), and the answer is the one a fresh
request with that `groups` gives, byte for byte.

### 2. Multiple membership (built, #376; provisional, opt-in)

**Data model.** In `groups` (a lens's or a request's), `groups[node]` is one path of steps (as before) or a **list of
paths**: `{"svc/a": [[{"id": "m:1"}, "core"], [{"id": "m:2"}]]}`. (`GroupPaths` in `crates/model`.) A list of lists was refused before, except that a list of one or two
names, such as `[["a"]]`, was read by accident as one identified step `{id, label}`; it now means a list of paths. Nothing
documented changes meaning, but that degenerate input does. A list whose paths are all given as lists is read as several paths
even when each path has one or two names; a path is a list of steps, never a list of lists.

**Primary rule.** The **first path of the list is the primary place**: the node's box, which every edge attaches to, and
which is the node's place in `shownBy`, `details`, `find`, `focus` and selection (they use the node id and so name the
primary only). There is no separate `primary` marker: a host that wants another primary reorders the list, so the choice
is deterministic and the same for any thread count. (An explicit marker can be added if a host needs to keep the list order
for another purpose.)

**Drawing rule.** Every other path gets a **reference**: a leaf disc of kind `reference` in the path's last group, with
the id `ref:<group id>:<node id>` (each part with `\` and `:` escaped by `\`, so the id names one pair; `ref:` is refused as an
own group id) and the node's label, built by `with_group_references` after the graph's nodes and
before the groups. A reference has **no edges**: the graph stays a tree and the node's edges stay at the primary, so
layout, routing and the columnar answer keep their shape. A reference is an ordinary leaf for the layout (it takes a
disc's room in its group and counts in `stats.nodes` and the group's size); the answer names it:
`references: {reference: [i...], of: [j...]}` (indices into `ids`; absent without references), so a host draws the marker
and maps a click on `ids[i]` to the node `ids[j]` and can highlight all places of a node. Optional lightweight reference
edges (a faint link from the reference to the primary, as hub references are drawn) are not built. `shownBy` of a
reference entry is that entry's own place (itself, or its collapsed ancestor), because it is drawn there; its node is
`of`. `depth` cuts every path of a list, drops emptied paths (`depth: 0`: no groups) and keeps the first of paths that are equal after
the cut (so `[[A,x],[A,y]]` at depth 1 is one membership); `focus` takes a node id (the primary) or a reference's id (that reference's place; section 15, changed from "mapped to the node");
`details` and `find` on a lens view answer for the node of a reference id, with `place` naming the reference (section 15, changed from "take the node id only"); `compressGroups` and `start.carry` (ids are stable) work as for other groups.

**Refused** (nothing changes): the same group twice for one node, a place in an ancestor or a descendant group of another place of the node (section 15), a further path without a group, a first path without a
group, and a graph node whose id starts with `ref:` (only when a list is used). Not changed: a lens or request whose groups
give every node one path (a list of steps) is answered byte for byte as before (tests `overview_lenses::`). Tests: a node in two groups
(one box, one reference, `shownBy`), A, B, A equals fresh requests, `focus` on a multi-member node, identical answers for
threads 1 and 4, `depth` on a list, refusals.

### 3. Switching with a focus (step 2, built; anchored)

`start.carry` places new leaves at their earlier absolute places, then arranges each container with the forces from
those places and centres it again, passing the shift up. Containers of the new lens have no earlier disc, so their radii
are measured anew, and the forces and separation move every leaf; nothing is pinned, so even the leaf the user looks at
moves with the rest.

`focus: nodeId` (provisional) is view state, so it is a request field and not part of a lens. It continues from the last
overview by id (as `start: {carry: true}`, or from `start.nodes`) and makes the focus node an **anchor**: in every
container with carried children, the child that is or holds the focus (and, in the focus node's new group, the children
linked to it that have an earlier place) is held where it started, as the drag mechanism holds a moved node
(`simulate_held` with several held children, `anchored`), while the others settle around it; the holder of the focus keeps
its absolute place through every level, so the focus node stands exactly where it stood and the overview stays centred on
the origin. A first version shifted the finished overview rigidly instead; it kept the node but moved every other node
more (see the results). Deterministic (no randomness; the same for any thread count). A focus that is not a node of the
overview, or has no earlier place, is refused. Not done: anchoring the focus's neighbours in other groups (tried: it
moved every node more, see the results) and the focus's group when both lenses show it under one id.

Measured (`benchmarks/results/lenses-20261202.md`, one generated graph, 2000 nodes, 10 foci): the focus node moves 0
instead of 227 units; its direct neighbours move 194 instead of 246; the mean movement of all nodes is 278 against 233 for
plain carry and 329 for the rigid shift. An anchor gives a fixed point and a steadier neighbourhood at some cost in
movement elsewhere.

### 4. Cut depth (step 3, built)

`depth: n` in a lens (one more key beside `groups`, `options`, `configSet`, `intent`): every path of the lens's groups is
cut to its first `n` steps, so groups deeper than `n` fold into their ancestor and a node stays a direct child of the
group at the cut (`depth: 0`: no groups). A depth beyond the deepest path changes nothing, and `depth: null` is the same as no depth (engine and client). The cut runs before the groups
are read, so `compressGroups` composes with it, and it is deterministic. This is what a host did before sending a deep
hierarchy; it now lives in the lens, so the cut and the lens switch together. A size bound (a group with fewer than `n`
nodes is not split further) is not built; it needs a rule for which groups fold and is left for later.

### 5. Fit with ADR 0033

The **source** is the shared graph (the model). A lens is a reusable definition that many views name; a view of ADR 0033
holds the chosen lens name next to its own state (collapsed set, direction, focus, pinned positions). The lens
definitions are small data kept beside the views, not in the source, and part of the descriptor's content address. Many views of one source may use
different lenses at the same time without a copy of the graph. Today's single overview session is the one-view case.

### 6. Determinism and byte identity

- A request without `lenses` and `lens` is answered exactly as before: the test `overview_lenses::` and the stored
  fingerprints cover it. The new request fields are omitted when unset.
- A lens is resolved into the request before anything else reads the request, so every later step (hierarchy, carry,
  columns, `positionsOnly`) sees what a request with those `groups` would give. A switch A, B, A equals a fresh request
  for A and for B (tested in `crates/runtime/tests/overview_lenses.rs` and `packages/engine-client/session.test.mjs`).
- Lenses are looked up by name only, so the answer does not depend on the order in which they were given, nor on the
  thread count.

### 7. Lenses as views over a source, a snapshot per lens view (built, #430)

Section 5 said that many views of one source may use different lenses at the same time. That is built, provisional:

- **The source holds the lenses** (`openSource({lenses})`, the source operation `lenses`; `null` removes a name), checked as an overview checks them. A lens is copied into a view
  when the view opens (as an `Arc` of the registry's, not a copy), so registering another definition under a name leaves open views as they are; a descriptor names the lens by
  `lensKey` (the content address of its canonical definition) and is refused for another definition.
- **A lens view** is `openView({lens: name, overview?})`: a view of the source whose drawing is that lens's overview. It shares the graph (`OverviewSession` holds the source's `Arc<Graph>`
  and does not copy it; `run_arc`), the read structures and the content with every other view. It holds what its lens adds to them (#376): the groups and references as nodes after the source's, the hierarchy (parents, children, the
  links per container, the resolved edges as index pairs) whose ids name the source's nodes by index (`Ids`: the graph's `Arc` and the view's own tail), the positions of the resolved edges in the source's edge list (`Grouped::Shared`; the nodes' kinds, labels and
  shapes and the edges' ids and kinds are read from the source's graph), the places of the last overview as numbers and that answer as text. The hierarchy key holds a digest of the groups, not the groups. It is built on the graph with its groups
  (a transient copy that is dropped after the build: the peak is as before) and a hierarchy that does not start with the graph's nodes (a graph whose buses were expanded) keeps its copy. Measured: a laid-out lens view costs about a third of the source
  (100k nodes: 30 to 40 MB, was 97 to 119 MB; 500k: 142 to 197 MB, was 478 to 593 MB; `benchmarks/results/lenses-shared-20261205.md`).
  Its `overview` is, byte for byte, the answer of a session given the same graph, `lenses` and `lens` and the same requests (tests `lens_views::`); the lens and the graph are the view's and
  the source's and are refused in the request. A lens view has no layered drawing and says so for the operations that need one. Opening another lens lays out only that view; the views
  are all open, so there is no switch to pay for. A session that shows one lens at a time pays a new overview per switch (`benchmarks/results/lenses-as-views-20261204.md`).
- **The snapshot** (`exportLens`, `openView({snapshot})`, section "Lenses" of the integration guide) is lean: it names the source (`id`, `origin`, `digest`, `revision`) and holds the view's
  descriptor, the lens definition, the overview's state and the drawing. Source identity is the id and the origin (the digest of the graph the source was opened with, kept across revisions),
  the revision orders the snapshot against the source, and at the same revision the digest says the graph is the same. A snapshot of an older revision restores *behind*; a newer one, another
  origin or id, or a lens name with another definition is refused with the reason. **Patched or fresh:** the descriptor describes a fresh drawing, a snapshot carries the drawing itself, and what an
  import restores is what was exported; the next request continues from the restored places. The full form (`exportLenses({full: true})`, `openSource({lensSet})`) adds the graph for a host without a
  shared source and refuses a graph that is not the one its digest names.
- **Reads (#376).** `find` and `details` of a lens view are answered in the lens's terms (`FindAnswer`, `DetailsAnswer`), from the hierarchy of its last overview, the source's graph and the content: the items are the source's nodes, the lens's groups (their ids
  are the clusters' ids), references and communities; `parents` are the lens's containers, `shownAs` is the item itself, `children`/`descendants` count in the lens's hierarchy, `incoming`/`outgoing` are the source's edges at the item, `bounds` is its
  disc, `route` is null. Before an overview, or while the overview is of an older graph, they are refused with the reason. A `query` is a read of the whole graph and is answered by the source at its revision (`answeredBy: "source"`,
  `behind` and `viewRevision` when the view is behind), as `sourceRead` answers it. `scene`, `toggle` and the other operations that need a layered drawing keep their refusal.
- **Focus and depth (#356).** `focus` and `depth` of an `overview` request are state of the view (the last one given, `null` clears), part of the descriptor and the snapshot, and no longer fields of the kept request (a descriptor that held a focus could not
  be opened again). `depth` cuts every later request (the smaller of the view's and the lens's own cut); `focus` anchors the request that gives it. `openView({lens, carryFrom, overview: {focus}})` opens a view that continues from another lens view's places as a
  session's `start: {carry: true}` does, with the answer of that session byte for byte.
- **Writes.** A write leaves a lens view behind (`caughtUp`); the next `overview` carries the new graph as a session given a new graph does (fresh without `start`, from the places with
  `start: {carry: true}`); the answers that read the old graph are refused until then; `layoutOn: "write"` lays the view out right after the write from its last request. There is no per-lens cache keyed by
  the source revision: the host's copy of the drawing is the cache, and the question belongs with #376.

### 8. The lens in the view descriptor (built, #376; provisional, opt-in)

Until now a lens view's descriptor named its lens (`lens`, `lensKey`) and the definition came from the source's registry, so a descriptor opened only
where the registry held that definition. Now the lens can travel with the descriptor:

- `openView({lens: name, lensDef: definition})` opens a lens view whose definition is the one given (checked as the registry checks one; `name` is a label,
  the registry is not asked and may hold another definition under it). `lensDef: true` embeds the registered definition. The view's descriptor then holds
  `lensDef` (canonical) beside `lens` and `lensKey`, so `viewKey` addresses the definition too, and `openView({descriptor})` and `openView({snapshot})` open it on a source
  without the registry, never consulting it (a registered lens of another key under the name is no conflict: the view's own lens is what it was made with).
- **Compatibility.** Without `lensDef` everything is as before: the descriptor has no new field, so descriptors, `viewKey`s and snapshots of existing requests are
  byte-identical, and a lens named by key still needs the source's registry (`lenses`, `openSource({lenses})`) and is refused with the reason when the registry lacks
  it or holds another key. The registry (source and session) is **kept, not deprecated yet**: it is the cheap way to name a lens once for many views, and the
  session's `lenses` and `lens` are unchanged. A host that wants no registry state gives `lensDef` and keeps only descriptors; later the registry may become a
  helper that fills `lensDef`.
- **Errors, never a fallback.** A `lensDef` that is not a lens, one whose key is not `lensKey`, `lensDef` or `lensKey` without a `lens` name, and a `lensDef` that is neither
  a definition nor `true` are refused; a descriptor without `lensDef` whose lens the registry lacks or holds under another key is refused as before.
- **`lensDef: null` and `lensDef: false` mean no `lensDef`** (the registry is used), in the engine and in the JS clients alike; `lensDef` next to a `descriptor` is refused
  (the descriptor holds it). A snapshot's `descriptor.lensDef` must equal the snapshot's lens definition (canonical forms, so key order does not matter) and be an object, else it is refused.
- **Embedded lenses are per view, not shared.** A registered lens is one `Arc` that every view of it shares; a `lensDef` is a copy per view (memory), and each open of a descriptor,
  snapshot or `lensDef` checks and hashes the definition again. A per-lens cache waits for a measured need.
- Tests (`lens_views::`): a view given its definition answers what the registered lens answers (threads 1 and 4), the descriptor and the snapshot round trip on a source
  with an empty or a different registry, A, B, A by descriptor equals fresh views, the refusals above.
- Not part of it: the per-lens cache (needs a measured need) and a session-level `lens` that is a definition (the session keeps its registry).

### 9. Memory (built, #488; provisional)

A lens definition is kept as its canonical text and key (`LensDef`, an `Arc` shared by the registry and the views of it) and parsed when a request needs the value; a lens view's overview
takes it by value, so the request never holds a second copy of the groups, and `openSource` reads `lenses` one definition at a time. A lens view's `memory` answers its parts (`parts`).
Closing a view or a source frees its structures (the live heap returns to the source's); the resident set may not follow without the allocator giving pages back, which `crates/node`
offers on request, never on its own (`trimMemory`: glibc `malloc_trim`, macOS `malloc_zone_pressure_relief`; the core has no platform call). Measurements: `benchmarks/results/lens-memory-20261209.md`.

### 10. First picture: a node budget and pictures in steps (built, #490; provisional)

The first overview of a large graph (a lens overview, or an as-is view with many roots) costs time in proportion to every node: measured
(`benchmarks/results/first-overview-20261209.md`) the arrangement of the lowest containers is about nine tenths of it, the hierarchy and
the answer's arrays the rest. Two opt-in request fields change that; a request without them is answered as before.

- **`nodeBudget: N`.** At most `N` nodes are laid out and answered. The rule is a function of the hierarchy alone (so the same for any thread
  count and on every host): containers named in `expand` are open, with their ancestors; the rest open level by level from the top, largest
  first (most nodes below, then index), while their children still fit; a container that stays shut is one disc, sized for what it would hold
  (`(nodeRadius + gap/2) * sqrt((below + 1) / 0.6)`), and nothing below it is arranged. With more roots than `N` the `N - 1` largest stay and the
  others are gathered in one container `cut:rest` (label `+k more`, kind `aggregate`). The answer holds the shown nodes only. Edges between shown
  nodes are unchanged; an edge with an end below a shut container goes to that container (several of the same direction become one, with their sum in
  `edgeWeight` when `edgeData` is on; the way back stays a separate edge); edges inside one shut container are counted. `links` keep the pairs of shown
  siblings. `cut` says what was left out: `budget`, `total`, `shown`, `collapsed` (indices) with `hidden` (nodes below each), `edgesInside`, `rest`,
  `expandIgnored`. `expand: [ids]` is the drill-down: it opens those containers whatever the budget says (so a client expands what `hidden` shows to
  be small). Refused together with `workBudget`, `start.fill`, `containerStats`, `edgeIds`, `shownBy` and `busRows`; bus lines are left out of a cut
  answer (counted in `cut.busLinesLeftOut`).
- **Pictures and versions.** A session counts its accepted overviews (`version: {epoch, n}`, in the answer to a request with `nodeBudget`, `expand` or
  `refines`). The epoch is a deterministic counter of session lives (a new session, a session given another graph, a restore start a new one), so a version of an earlier life is never taken for this one. A refinement names the version it refines (`refines: {epoch, n}`); if another overview was accepted since (or the epoch differs), it is refused with `stale: true` and
  nothing is applied. A refinement continues the shown picture by id (`start: {carry: true}`; nodes a budget left out carry no place, and a session
  keeps -1 as their radius). The client helper `overviewProgressively(layOut, request, {budgets, onPicture, isCurrent})` and the overview session's
  `openProgressively` / `layOutProgressively` (`@arqlet/engine-client`, typed in `session.d.ts`) run the ladder: a picture within each budget, then the whole
  overview; a newer request of the session, `isCurrent() === false` or a stale answer end it. It goes through `dispatch` and the session only, so it is the
  same on the WASM engine, the native adapter and a backend session (`/api/session`); a client without an engine-side session (it sends the graph with every
  request) leaves `refines` out and relies on its own request counter.
- **Not done** (the floor is measured in section 11). The hierarchy and the answer's per-node arrays are still built for every node before the cut (about 0.3 to 0.5 s at 40k and 1 to 2 s at 200k nodes, in the
  measurement), so the first picture has a floor in the size of the graph; cancellation inside a running arrangement (between containers) is not added; a
  cut answer has no `positionsOnly` form; the layered view of an import has its own tiers (#460, #481) and is not changed here.

### 11. First-picture floor and a result cache for identical requests (built, #513, #489; provisional)

**The floor, measured** (`benchmarks/results/overview-floor-20261209.md`, `crates/runtime/examples/overview_floor.rs`, phase marks `arqlet_model::clock::mark`). Of a first picture
(`nodeBudget: 2000`) of a lens overview, the hierarchy is 30 %, 47 % and 47 % at 40k, 200k and 1M nodes (74 ms, 0.42 s, 2.8 s), the per-node arrays 11 to 18 %, the graph check 2 to 6 %,
and the arrangement of what is shown 16 to 45 %; what grows with the whole graph is 67 to 71 % at 200k and 1M. For an as-is overview the hierarchy is 7 %, 23 % and 28 %. For a whole overview the
arrangement is 89 to 97 % and the hierarchy 0.6 to 6 %. A request that continues from carried places (`focus`, `start.carry`) rebuilds the hierarchy from them every time (70 to 98 % of
such a request when it is answered from the cache, 4 s at 1M for a lens). Times are from a loaded machine (load 11 to 58 on 8 cores). The hierarchy index of #513 step 3 is **not built**; the figures
are the input to the owner's decision.

**The cache.** An `OverviewSession` (an engine session's, and each lens view's own) keeps the result of the layout phase (`lay_out`: the `Overview` before its version is set, and the places of a
cut answer) under a 128-bit key of everything that phase reads: the request as the layout sees it (the start places are in it, so the state a request continues from is part of the key), the
lens's groups in full, the hierarchy key and the hierarchy's shape. Only the 128-bit hash is compared, not the full key: a collision (about 2^-64 per pair of requests) would serve a wrong result. The key hashes the request, the groups in full, the hierarchy's cluster ids, parents and edges (not only their counts), so a hierarchy built from places never shares a key with other clusters. Not in the key: `threads` and `refines` (the output does not depend on them). A request with `workBudget` is not cached.
- A hit is byte for byte the answer a recomputation gives, and leaves the session in the state a miss leaves (the hierarchy, `last` places, the layout version counter), because everything the
  session keeps is set by the code after the layout phase. The layout is deterministic and the same for any thread count, so the result is a function of the key.
- **Stale and revisions.** The version check (`refines`) runs before the cache is asked: a stale refinement is refused and neither reads nor fills it. The results belong to the session's graph:
  a graph given to the session, a restore, `release` of `overview`, and, for an engine session, `import`, `load`, `diff`, `patch`, `change`, `payload`, `queryWrite` and a `batch` that opens or
  commits drop them; a lens view drops them when it catches up with another source revision (a content-only revision too, though the overview reads no content: a needless eviction, left as it is). An engine session keeps them through a content-only `payload` and a `release` of other parts. Nothing is served across a
  revision, and a view that is behind answers only as before (`ifBehind`).
- **Marks.** `arqlet_model::clock::mark` collects only after `clock::collect_marks(true)` (the measurement example does; the WASM module and the bins install a clock but never turn it on), so a request adds nothing to the marks table otherwise.
- **Bounded and counted.** At most 4 results and an estimated 256 MiB per session (the bound is on the estimate, not on counted bytes), least recently used out first (a deterministic use counter, no clock); a result above the byte bound is not kept
  (a whole 1M overview is about 130 to 150 MB, 112 to 117 bytes a node; at 128 MiB it was not kept). The estimate is part of the session's `overview` part and of a lens view's `parts`
  (`resultCache`); `memory` answers `overviewCache: {entries, hits, misses}` once the cache was used. `release` of `overview` drops it. **Peak memory:** storing a result clones it (the miss keeps one copy for the answer and one in the cache), and a hit clones it out again, so beside the answer text a session's peak can be 2 to 3 times the stored result, up to about three times the bound for the largest entry; a hit does not avoid the clone because the answer's version and compaction are set on an owned `Overview`. Not avoided yet (an `Arc` would need the answer builders to take it by reference).
- **What it saves.** The layout phase and nothing else. Measured: a repeated request is answered in 11 to 17 % of the miss for a 2000-node picture of a lens view and 1 to 3 % of
  an engine session's as-is overview (1M nodes: 0.71 s against 5.9 s, and 0.06 s against 4.5 s), and in 0.4 to 2 % for a whole overview (1M lens: 2.2 s against 109 s); a repeated focus becomes a hit at its third request (the second moves the places again) and saves 20 to 45 % of the request,
  because the hierarchy is built again from the carried places. Per-lens switching (A, B, A in one view) is not a hit: the view's key differs and the hierarchy is rebuilt.
- Tests: `crates/runtime/tests/overview_cache.rs` (hit identical to recomputing, in a session that drops its results before every request; the key ignores `threads`; the LRU bound; the estimate;
  new graph, writes, batch, import and lens-view source revisions drop the results; a stale `refines` is refused and leaves the cache as it was). Run once in the debug profile.
- **Open.** The cache does not save the hierarchy (above); a hit that skipped it would need the session to hold the clusters of the cached answer without a hierarchy (`restore` has that form) and the
  reads of a lens view to work from it. Not done: a result key by content (a graph sent again is a new graph and misses); a hit across lens views of one source; caching for `positionsOnly`
  separately (it shares the entry).

### 12. Derived data per revision: the hierarchy index and the shared result cache (addendum, #513 step 2; provisional)

Measured in section 11: the hierarchy is 30 to 47 % of a lens's first picture, and `focus`/`carry` build it again on every request (about 4 s of 6 s at 1M). Section 11's result cache
is per session, so two views of one lens each build and each cache. Decided by the owner (2026-12-09): the hierarchy index is **derived data attached to the revision** of the canonical
graph, the result cache moves there, and the snapshot may carry both. This section is the design; [ADR 0041](0041-revisions-as-versions.md) (section 4: caches belong to the revision, readers never wait,
the `Arc` is the sharing) is the frame it follows.

- **Where it lives.** One `RevisionDerived` per revision of the graph, behind an `Arc`, beside the `Arc<Graph>` it describes and never inside `Graph` (layout must never change the canonical graph; `Graph`, `Snapshot`
  and their bytes are untouched). A `Source` holds the one of its current graph (made lazily, replaced when the graph changes, `graph_version`) and hands it to its lens views with the graph; an overview session
  that is given a graph of its own (an engine session, a one-off request) makes its own. Two parts, each behind its own lock that is held for a lookup or an insert, never across a build or a layout (readers never wait for a build; two readers
  that want the same entry may both build it, the first insert wins, and the results are identical because the build is a pure function of its key):
  1. the **hierarchy index**: per lens, the graph with its groups (`Grouped`), the *base* hierarchy (`overview::hierarchy` of that graph: parents, children, links, edges, before communities, satellites and places) and the *fresh* hierarchy (the base after communities and satellites,
     the same `Arc` when both are off). A request that continues from places (`focus`, `carry`, `expand`) clones the base and gives it to `clusters_by_id`, instead of reading the graph, adding the groups, hashing every id and counting every link again; a request without places
     takes the fresh hierarchy as it is. Not in the index: anything that depends on places, the work budget (a hierarchy whose clustering was not complete is not stored) or the request.
  2. the **result cache** of section 11, unchanged in its key, bound (4 entries, 256 MiB estimated, least recently used first), `refines` and version behaviour: it moves from the session to the revision, so that views of one lens (and views of different lenses whose requests are
     the same to the layout) share a result. The version check still runs before the cache is asked, and the session's own state after a hit is still the one after a miss.
- **The key.** The revision (the object itself: another graph is another `RevisionDerived`, so a result or a hierarchy can never be served for a graph it was not made on) and, inside it, the lens in canonical form (#475): the hierarchy key, which holds the digest (length and hash of the canonical text) of the lens's
  groups, `compressGroups`, `hubs` and the cluster options; the base is keyed by the groups and `compressGroups` alone. The result cache's key is as in section 11. Only a digest of the groups is compared, of 128 bits (two independent 64-bit lanes, as the result cache's key): the index is shared by every client of a source, so a collision between two lenses (about 2^-128 per pair) would serve one client a hierarchy of another's groups.
- **Sharing and memory.** The views hold the index by `Arc` clone, so a lens opened by ten views is held once, and a view's `memory` leaves out what it shares: the derived data is counted once, with the source (`memory`: `sharedDerived: {hierarchyIndex, resultCache}`; a view's `parts` show 0 for what it shares), and in a session that owns its derived data, in the session's `overview` part as before.
  The index is bounded (4 lenses and 8 hierarchies of cluster options, least recently used first; constants, no host option yet); the results by section 11's bound.
- **A patch, and a revision that moves.** A *content-only* revision (the graph is the same object: `graph_version` unchanged) keeps the index and **drops the results** (section 11 drops them for any revision, and that guarantee is kept; the overview reads no content, so the results would still be right, which a
  later step may use). A revision that *changes the graph* (`patch`, `payload` of structure, `diff`, `import`, `load`, a write through `queryWrite`) makes a new `RevisionDerived`: the index is rebuilt lazily by the next request that needs it (on its first use, at the cost of today's build, once for all views). **Not built:**
  carrying the index over a structural patch (an incremental update of parents, children, links and subtree sizes for the changed nodes). It is cheap only for appends of leaves into an existing container; every other patch moves links, and an update would have to prove byte identity with a rebuild for every patch kind
  (ADR 0041's `carry` rule: where the carry cannot be shown exact, the cache stays empty and the first reader builds it). So the rule today is "rebuild lazily"; a leaf-append carry is a later step with its own tests. A view that is behind its source keeps the old revision's `Arc` (and so the old index) until it catches up; it never reads the new one.
- **The snapshot.** `exportLenses({full: true, derived: {...}})` puts an optional `derived` object beside `source`, `lenses` and `views` of the lens set; without the option the set is byte-identical to today's. `derived` holds
  `engine` (`ENGINE_VERSION`), `digest` (the source's `source_digest`), `revision`, `index` (per lens: its key, the groups' nodes, the positions of the resolved edges, the parents, the links, the cluster ids: columns, not objects, and no ids of the graph) and `pictures` (cache entries: the key of
  section 11, the result of the layout phase of a request with a **node budget** (default 2000 nodes; a whole large overview only when `pictures: {whole: true}` asks)). `openSource({lensSet})` checks `derived.engine` against the engine's and `derived.digest` against the digest of the graph it just opened, and each index against its own
  key's shape (counts of nodes and edges); if any check fails it **discards the derived data and says so** (`derived: {discarded: {reason}}` in the answer, `derived: {taken}` otherwise; the views are still restored from their drawings, which the existing checks cover), never applying it, and a set with no `derived` opens as before. The `derived` object is **untrusted input** (the checksum is not keyed, so a crafted set can carry a valid one): a load never hangs, panics, overflows (`usize` is 32-bit in WASM) or allocates beyond the text it was given. Besides the checksum it checks that every parent chain ends at a root (no cycle), that the link counts add up (in `u64`, with a check) to the links there are, that every index names a node, that `real` and `given` are what the lens's graph gives, that a hierarchy's key names the base it is filed under (its groups and `compressGroups` are the base's) and that its edges are the base's, and that a picture's columns and places (`n`, strictly increasing positions below it) agree with its overview and the bound of an overview's nodes. What it cannot check is that clusters are the clusters the options would find: a set from a hostile source can make a view show other clusters of the same graph, not break the engine.
  A picture is served only when the request that arrives computes the key it was stored under, so a stale or foreign picture is a miss, not a wrong answer.
- **Measured** (`benchmarks/results/overview-index-20261210.md`; single runs on a loaded machine, load 22 to 58, native `fast` build, no WASM): a `focus` of a lens view takes 40 %, 47 to 54 % and 19 to 44 % less at 40k, 200k and 1M nodes than on the build before the index (the hierarchy share of it 112 to 27 ms at 40k and 5.2 and 3.9 s to 1.4 and 1.7 s at 1M); the cold first picture is not faster. A set with `derived` is 22 to 27 % larger and opens 8 to 14 % slower, and its first picture takes 44, 324 and 1,302 ms against 293, 982 and 10,145 ms from the plain set (40k, 200k, 1M).
- **Not decided here:** an incremental carry of the clustering and of the patch kinds other than adding nodes, appending edges and changing a node's kind, label or shape (those are carried from #531: the base of a plain lens, `overview/carry.rs`); sharing the per-node arrays of the answer (11 to 24 % of a first picture, a second floor); a storage adapter's own persistence of the index (#446).

### 13. Containment as a lens mode, and the default (addendum, #530; provisional; default decided 2026-12-12)

The containment (`parentId` of the canonical graph) is the hierarchy most graphs already have, and the overview always started from it: every
hierarchy is the containment first, and communities then divide each container with more than `communities` children (120). That threshold
is a screen heuristic and splits containers a reader knows by name; the `containment` mode keeps the containment and divides only where it
cannot be followed.

- **The option.** `options.containment: true`, `{split: N}` or `false` (a lens's `options` or a request's; `OverviewLayoutOptions.containment`). **Absent is the
  default since 2026-12-12 and means `{split: 120}`** (see "The default" below); `false` is the communities mode that was the default until then. It is an option of the lens, not a new lens kind,
  so it combines with `groups`: the groups are containers of the containment like any other.
- **The rule.** A container (the top level included) is divided into communities when it has more children than `split`. `true` and `{}` have
  no `split`: nothing is divided, the containment is the answer (the default of the shorthand, chosen because a threshold is a decision about a
  screen or a reader and the code has no better one: `communities` (120) is the very heuristic the mode replaces, and a number taken from the
  request's budget is what the owner decision of 2026-12-10 removed). `split` is a whole number of at least 1 (0, a fraction, a string and other
  keys are refused). The request's `nodeBudget` plays no part in the division, so one lens divides the same way for every budget. A graph without
  any containment (no node has a `parentId`, no group) is *flat*: it is divided as `communities` says, as today, because there is nothing to
  follow; a flat container under the threshold is not divided. Detected communities nest under their container
  (`community:<container>:<level>.<k>`, as always), so one hierarchy holds both; `hubs`, `satellites`, `communityAlgorithm` and
  `communityResolution` work inside them unchanged.
- **The key.** The base key of the hierarchy index gets `containment: true` and the hierarchy key `containment: true` and `split: <N or null>`;
  only a containment lens has them, so the keys of every other lens are unchanged and a containment lens can never be served the hierarchy of a
  plain one (or the other way round, or one with another split). The key does not hold the request's budget, so one index entry serves every
  budget. A container that no split exceeds is clustered with threshold 0 (the containment as it stands), so the mode costs nothing where it
  divides nothing. The client's own cluster key (`session.js`) includes the option.
- **Snapshot.** The lens set with `derived` validates the keys: a base key is `{groups, compressGroups}` plus `containment: true` when set, and an entry
  of a hierarchy names a base of the same containment; the hierarchy key's `split` is null or a whole number of at least 1; a key that does not fit makes the set discard its derived data with a reason, as before.
- **`focus`, `carry`, `expand`.** They work on the hierarchy as it is (carry by id, expand by container id), so they work unchanged; a `start`
  with places from a hierarchy of another budget continues by id, as across any lens switch.
- **The default (decided 2026-12-12, owner; `benchmarks/results/lens-default-20261212.md`).** A view or overview without `options.containment` opens on the
  containment lens with `split: 120` (`DEFAULT_CONTAINMENT_SPLIT`): the containment first, a container with more than 120 children divided into
  communities, a graph without any containment divided as `communities` says. Communities stay available as an explicit choice (`containment: false`, or a
  lens whose options say so). Where a request gives `communities: N` and no `containment`, the default lens divides at N (0: never), so such a request keeps
  its answer. **The measurement decides the split, not whether to switch:** on layerweave-code (3,101 nodes), an Intentweave export of this repository (2,851), the
  synthetic code graphs at 10,000 and 50,000 and the example graphs, `{split: 120}` has the cluster, community and largest-container counts of the old default and
  its whole answer is byte for byte the old default's (the old default already followed the containment first; every source container keeps its id and label
  in every mode, communities only nest under it). A smaller split divides more (code-10000: 338 communities at 60, 227 at 120, 107 at 250, none at 500 and for `true`), a larger one leaves
  containers of up to 164 (layerweave-code) and 400 (code-10000) children undivided. 120 is the threshold readers and the playground's panel already know, so it was chosen, and it changes no
  default answer. What changes: the hierarchy index keys of a default request now hold `containment` and `split` (so a lens set's `derived` data of an older
  engine for a default lens is a miss, never wrong), the client's cluster key tells an absent `containment` from `false`, and a host that wants the old reading of
  `communities` as the only knob sets `containment: false`. The layout fingerprints do not use the overview and are unchanged.
- **Not decided here:** how the communities inside a container are ordered and named (#296, section 16 has the naming rules), and whether "flat" should also mean a single
  container of leaves under the budget.
- **Measured** (`benchmarks/results/lens-containment-20261210.md`; single runs, native `fast` build, machine load 9 to 14 on 8 cores, no WASM): at
  200k and 1M nodes, `nodeBudget: 2000` (run before the owner decision, with the budget as the threshold, which is `split: 2000` now), the mode does about the same work as the as-is containment (instructions retired within 4 %), and
  communities appear only in a container above the budget. Wall times of the runs are not comparable between modes (a factor of two between runs of
  the same work); no speed-up is claimed.

### 14. Addendum: drill-down by abstraction levels, and domain rules (Proposed; #532; 0.16; provisional)

Status: *Proposed*. Built (2026-12-12, #532): the first implementable step below (`leafShape: "box"`, opt-in, provisional) with its acceptance criteria. The second step (level 3, `leafShape: "ports"`: rows and declared ports) is specified below, with its criteria, and built after them; levels per container, level 4 and the rules are not built. It adds no behaviour to a request that does not use it: the new keys are omitted when unset, so defaults stay byte-identical. It is written to follow section 13 (the containment lens, #530, `containment: {split: N}`), which lands first; where the two meet, the text says how.

**Why.** Today a drill-down jumps from a cluster (the overview, section 10's `expand`) straight to a full layered view of the members. In between there is nothing: the user sees either a disc or every port, row and routed bend. Communities are also
detected without knowing the domain, so a drill-down can split what the domain says belongs together. This addendum defines the steps in between and a way to state what the domain knows.

**The level model.** A level is what a container shows of its members. Levels are cumulative: each one shows everything the one above it shows, plus more. A view can hold different levels in different containers.

| Level | Shows | Hides | Edges | Data it needs |
|---|---|---|---|---|
| 1. Clusters | The container as one disc (today's shut container in a `nodeBudget` cut, or a group of a lens). | Its members, their edges, ports, rows. | Edges with an end below it go to the container; several of one direction become one, with the sum in `edgeWeight` (section 10). Edges inside it are counted (`edgesInside`). | Structure counts only (below, edges inside). |
| 2. Boxes | Each member as one box (its label and size), arranged by the overview's arrangement inside the container. | Ports and rows of every member. | Edges between members are drawn box to box, as straight lines between the places (no ports, no routing). Parallel edges of one direction between the same two boxes become one with a count; the two directions stay two edges; self-loops stay at the box with a count. An edge to a node outside is lifted to the outside node's visible place (a box, or its shut cluster at level 1). | The members and the edges among them and to them (ids, labels, kinds, sizes). |
| 3. Ports and rows | The boxes grow their rows and ports. | Routing, bends, bundles, edge ordering at ports. | An edge attaches to its port or row (a row with no port: the box). Still straight segments. Lifting as at level 2. | Content of the members (ports, rows): the property protocol. |
| 4. Full layout | The routed layered layout of the members: layers, order, ports, routed edges, bundles. | Nothing. | Routed, in logical direction. | Everything the layered view needs. |

Logical edge direction is kept at every level, including in lifted and aggregated edges. A lifted edge says what it holds (the count, and at level 1 the sum in `edgeWeight`); no level shows an edge that is not in the model, and a count is
never dropped.

**Positions carry between levels** (continuity, as `focus` and `carry` do):

- 1 to 2: the container's disc keeps its place and the members are arranged inside it by the arrangement the overview already runs for an open container (`expand`). The level packs again as `expand` does for discs, so places outside are not held exactly (the container may grow and push its neighbours); the direction from the container to a node outside is what continues (checked in the first step, criterion 4). Level 2 is then the same arrangement as today's open container; only the footprint of a leaf and the
  drawing of its edges differ (see the first step).
- 2 to 3: every box keeps its centre. A box that grows is held while the others give way, as the anchor of `focus` holds a node (`simulate_held`); a box that does not grow does not move unless a neighbour's growth overlaps it.
- 3 to 4: the layered layout orders by layers and crossings, not by earlier places, so there is no promise that members keep their places. What is carried is the anchor: the container's origin and the focus node stay where they stood (as `focus` today), and the host animates the rest. Whether the layered
  layout may use the carried places as its initial order is open (question 2).
- Going up is the same in reverse: a container that closes keeps the centre it had, and its members' places are kept in the session's `last` places so opening it again starts from them (`start.carry`).

**Where the levels live in the request** (provisional names). Levels 1 and 2 are the overview: `expand` already opens containers; a new `levels: {containerId: n}` (view state like `focus` and `depth`: the last one given, `null` clears, part of the descriptor and the snapshot) names the level of a container, and a container in `expand` and not in `levels` is level 2.
A container's level cannot be deeper than its ancestors' (a level 3 container inside a level 1 container is refused with the reason). Levels 3 and 4 are not overview drawings: they open a **layered view over the container's scope** (a view of the same source whose scope is the container's subtree, the existing layered operations, ADR 0033), with
`carryFrom` naming the overview view for the anchor. A lens view still has no layered drawing; this adds none to it.

**Deployment modes and `dispatch`.** Every level is an operation through `dispatch` and no level needs new graph semantics, so all three modes work by the same request:

- *Split:* the backend lays out level 1 (the first picture, `nodeBudget`, section 10) and ships the snapshot; the browser opens containers at level 2 locally with `levels`/`expand` on the received snapshot (the members and their edges are in it; the arrangement of one container is cheap). Levels 3 and 4 are the layered view of one container, which the browser runs
  locally or asks the backend for by the same operation, as refinement is routed today (`execute()`).
- *Browser-only:* the WASM engine runs all four.
- *Backend-only:* the backend runs all four and the browser sends the same requests and draws.
- *Stale results:* a level change is a request of the view, answered against a version (`refines`, section 10) like any overview; an answer for an older picture is refused with `stale: true`, never applied.
- *Partial graphs ([ADR 0043](0043-partial-graph-sessions.md)).* The levels line up with the demands: level 1 needs the boundary counts of a stub; level 2 needs the container's members and edges loaded (a demand for its block); level 3 needs the members' content (a property demand); level 4 needs
  both. A level that cannot be drawn yet is a demand or a refusal that says what is missing, never a drawing from what happens to be resident. Counts of what is not loaded are boundary counts and say so.

**Domain rules in the lens.** One more lens key, `rules`, beside `groups` (the keys of section 1 become `groups`, `options`, `configSet`, `intent`, `depth`, `rules`). A rule list is an ordered list of objects, one kind each:

- `{group: {id, label?, where}}`: every node that matches `where` forms one group `id` ("these kinds always form one group"). `where` is a small closed set: `kinds: [...]`, `ids: [...]`, `idPrefix`, `under: containerId` (several keys are all required to hold). No query language in the first version (question 5).
- `{keep: containerId}`: never split this container: community detection (`communities`, `satellites`) does not run inside it, and it is not dissolved by `compressGroups`. Its members stay the children the model or `groups` give.
- `{pin: {nodes: [ids], group: id}}`: put these nodes into the named group, which is created under the lens's top if no `groups` path names it. Without `add`, it replaces the node's place from the model's own containment (`parentId`): the node leaves its model container for the group. It cannot replace a path that `groups` names explicitly: a node that has a `groups` entry, with a `pin` that has no `add`, is refused (see the precedence below). With `add: true` it is a further path (a reference, section 2), never the primary; that does not conflict with the `groups` paths, but the same group twice for one node is refused as in section 2.

**Precedence (one rule).** Three tiers. (a) The lens's explicit `groups` paths: a rule never overrides them, and a rule that conflicts with one is **refused**. (b) Rules, which beat the model's own containment (`parentId`) and detected communities. (c) Detected communities, which yield to both. In detail:

1. A rule is resolved into paths before the hierarchy is built, as a pure function of the graph (its ids, kinds, containment) and the rule list, so everything after (hierarchy, communities, carry, columns) reads ordinary groups. Detected communities then run inside what the rules and `groups` leave, and never move a node that a rule placed.
2. Two rules that place one node in different groups, or a rule and an explicit `groups` path for the same node, are **refused** with both named ("give it in one place", as section 1). Nothing is overridden silently. Detected communities yield to a rule. So does the model's `parentId` containment: a `group` rule or a `pin` that places a node moves it out of its model container, and that is **not a conflict** (the containment is the default that domain rules exist to correct), but the answer says so: the `rules` counts (item 4) give the number of nodes that left a model container. A `keep` protects a container from communities, not from a `pin` (a `pin` moves a node out of it; a `pin` into it adds a member).
3. Rules apply in list order for the matches they leave; a `keep` is checked last and refuses a rule that would split what it keeps.
4. A rule that matches no node is not an error but is counted in the answer (`rules: [{matched, moved}]`, only when rules are given; `moved` is the number of nodes taken out of a model container), so a host sees a stale rule.

**Key in the hierarchy index (section 12).** The lens's canonical text holds `rules`, so `lensKey` changes with them and a lens without `rules` is byte-identical to today's. The index must not become wrong:

- *What the code does.* `compressGroups` **is** applied when the base hierarchy is built: `build_base` passes it to `with_group_references`, which runs `compress_chains` there, before `overview::hierarchy`; section 12 has it in the base key for that reason. It dissolves only the group containers that data added (a group that holds just one group); it never touches a container of the model's `parentId`. Communities and satellites run later, in the fresh hierarchy.
- *Rules are in the base key.* `group`, `pin` and `where` change the resolved groups, so the digest of the rules (the same 128-bit, two-lane form as the groups' digest, over the rules in canonical form and not over what they resolve to, so the key is computed without resolving) joins the **base** key. Resolution then happens once inside the build, per revision, like the rest of the index.
- *`keep` is in the base key too.* Because `keep` stops `compress_chains` from dissolving a group container, it changes the base hierarchy when `compressGroups` is on; a `keep` only in the fresh key would let a lens with `keep` be served the base of one without. `keep` is part of the one rules digest in the base key. The fresh hierarchies are filed under their base, so `keep`'s other effect (no communities or satellites inside the container) reaches them through it and needs no field of its own. Cost: two lenses that differ only in `keep` no longer share a base; accepted, since the base is built once per revision.
- *`keep` and section 13's `containment: {split: N}`.* `keep` wins over `split` and over `communities`: a kept container is never divided, whatever its number of children and whatever `N` is. The keys combine without overlap: base key = groups, `compressGroups`, the rules digest (and section 13's `containment: true`); fresh key = the cluster options, `containment` and `split` as section 13 gives them, filed under that base. A kept container is clustered with threshold 0, like a container that no split exceeds. Test: a kept container above `split` stays whole, the same one without `keep` is divided.
- *Canonical form of the rules.* The rule list keeps its order (rules apply in list order, so order is meaning). Inside a rule, sets are sorted before the digest: `kinds`, `ids` and `pin.nodes` as sorted lists without duplicates, and `keep` entries likewise when given as a list; objects write their keys sorted. Two spellings of one rule list give one key; another order gives another.
- *Revisions.* A patch that changes a node's `kind` or `parentId` is a structural change (rules read kinds and containment) and makes a new `RevisionDerived`. Section 12's rule already covers it: only a revision that leaves the graph the same object keeps the index, and a patch that changes a node's structure makes a new graph object, so the index is rebuilt. A content-only patch keeps the index, which stays right because rules read no content. No new rule is needed; a test pins both cases.
- The `derived` snapshot checks (section 12) add: a hierarchy's key names the base it is filed under including the rules' digest; a node a rule placed is under the group the rule names. As before, what cannot be checked is that detected clusters are what the options would find.

**The first implementable step: level 2, boxes without ports.** The smallest step that gives the user something between a disc and the full layout, and touches no routing:

- An opt-in request field (provisional: `leafShape: "box"`, default `"disc"`, omitted when default) on the overview: leaves of an opened container are drawn as boxes. The answer gains the boxes' width and height as columns (absent for discs): `boxWidth` and `boxHeight`, indexed as `ids`, the size of a leaf and 0 for a container (a disc). The graph carries no node size the overview could read, so the size is one default for all leaves, set by the options `boxWidth` and `boxHeight` (numbers above 0; 40 and 24 when left out; refused without `leafShape: "box"`), the "default size in the lens's options" of question 4. A leaf's `r` is the half diagonal of its box (the disc that encloses it), so a host that draws discs still gets a valid picture. `leafShape: "box"` does not combine with `nodeRadius` (the box gives the radius) nor with `edgeIds` (a merged edge has no single id): both are refused. Edges stay the resolved edges of the overview, straight between places; clipping them at a box's border is the host's, as it is for discs.
- The arrangement code is unchanged: a box enters the existing separation as the disc that encloses it (its half diagonal). The boxes cannot overlap, and the packing is looser than a rectangle packing would give. Rectangle-aware separation is a later, separate step (question 4); changing it would change the arrangement of defaults and is not part of this one.
- Parallel edges between two boxes are merged with a count in `edgeWeight` (the same field the cut uses). As in section 10, `edgeWeight` is set only when `edgeData` is on, so the count of a merged box edge is in the answer only then. Decided by the owner (2026-12-10): `leafShape: "box"` turns `edgeData` on when the request does not set it, so a merged edge arrives with its count by default; an explicit `edgeData: false` is honoured and gives box edges without a count (explicit configuration is always allowed). Defaults of every other request are unchanged, since the implied value applies only with `leafShape: "box"`.
- Tests: default requests byte-identical (stored fingerprints and `overview_lenses::`); box answers identical for threads 1 and 4; `focus`, `carry`, `carryFrom` and `expand` with boxes; and the same request answered the same by the runtime, the WASM engine client and a backend session (all three modes through `dispatch`). No performance claim; a measurement would come with the step.
- `levels` (a level per container), level 3 and level 4 as a layered view over a scope, and `rules` follow in that order. Rules can come first if a customer needs them first: they need no drawing change.

**Acceptance criteria of the first step (requests and answers).** Each is a request to `dispatch` (operation `overview`, alone or in a session, or through a lens view) and a property of the answer. The expected values come from the test's own graph (its node and edge lists, written by hand), never from a second run of the engine. A graph for all of them: a container `c` of four members `a`, `b`, `d`, `e`, a root node `o` outside, the edges `a->b` twice (two ids), `b->a`, `b->d`, `d->a` (a cycle `a, b, d`), `e->e` (self-loop) and `a->o`.

1. *No ports, rows or bends.* `{op: "overview", graph, leafShape: "box"}` answers with `boxWidth[i] = 40` and `boxHeight[i] = 24` for the four members and `o`, 0 for `c`; `r[i]` is `round(hypot(40, 24) / 2, 2)` (23.32) for them; and the answer has no key of a routed drawing (`routes`, `ports`, `rows`, `points`): its edges are the pairs of `edges`, drawn straight by the host. With `options: {boxWidth: 60, boxHeight: 10}` the columns say 60 and 10 and `r` is `round(hypot(60, 10) / 2, 2)`.
2. *Direction and counts.* The edges of the answer are, as pairs of ids and their `edgeWeight`: `(a, b)` 2, `(b, a)` 1, `(b, d)` 1, `(d, a)` 1, `(e, e)` 1, `(a, o)` 1; no pair appears twice, `(b, a)` stays a separate edge from `(a, b)`, and the weights add up to the 7 edges of the graph. `stats.edges` is 6. This holds with and without `nodeBudget`, and an edge to `o` while `c` is shut (`nodeBudget: 2`, `c` shown as a disc) goes from the disc `c`, as in section 10, still with its direction.
3. *Cycles, self-loops, parallel edges.* The same answer holds the three: the cycle `a, b, d` as three pairs, the self-loop as `(e, e)` once with its count, the parallel pair as one pair with weight 2. Nothing is dropped or reversed.
4. *Positions carry.* `nodeBudget: 2` (the discs), then in the same session `expand: ["c"]` with `leafShape: "box"` and `start: {carry: true}`: the answer has the same ids plus the four members, every member lies inside the disc of `c`, no two discs of one container overlap (`stats.overlaps` 0), and the direction from `c` to `o` is the one it was (within 0.05 rad). The level packs again as `expand` does for discs (measured: the container grows from 14.4 to 18.6 with discs and `c` and `o` move), so exact places outside are **not** promised, and an earlier text of this section that said nothing outside moves was too strong. A second request with `leafShape: "box"` and `start: {carry: true}` over the answer of a disc overview of the whole graph gives the same edges and `stats.overlaps` 0, and two sessions that did the same agree. Going on to the full layered view of `c`'s subtree is the layered view of a scope with `carryFrom` (levels 3 and 4, not built here): what the first step carries is the direction and the ids.
5. *Unset is unchanged.* A request without `leafShape`, with `"disc"` and with `null` answers byte for byte as before (the stored overview digests and the fingerprints; no `boxWidth`, `boxHeight` or `edgeWeight` appears that was not there). With `leafShape: "box"` an unset `edgeData` is on (`edgeWeight` present), and an explicit `edgeData: false` is honoured (the merged edges, no `edgeWeight`).
6. *Native equals WASM.* The same requests give the same answers on the native build and in the WASM engine (`tools/platform-parity.mjs`), and for `threads` 1 and 4. The same request is answered the same by `dispatch`, by an `EngineSession` (the backend's session and the WASM engine's) and through a lens view.
7. *Refusals say why.* `leafShape: "square"`, `options.boxWidth` of 0 or a string, `boxWidth` without `leafShape: "box"`, `nodeRadius` or `edgeIds` with `leafShape: "box"`: each is `ok: false` with an error naming the key.

**The second implementable step: level 3, rows and declared ports (amendment 2026-12-12; Proposed; provisional; opt-in).** Level 3 of the table is built here in the smallest honest form. The overview draws no content of its own; what it can draw without the layered pipeline is what the graph and the request already declare.

*Can the layered engine's port assignment be called without a layout?* Not for the overview. `arqlet_layout::ports::resolve_with` takes a map of boxes, but it builds a `PortContext` over the whole graph (a rectangle for every node, containers included, the edges as the layout resolves them), and it assigns the sides of undeclared ports from the geometry and the routing plan (flow sides, end sides, loop corners, spacing along a side). The overview has discs and an arrangement, no rectangle for a container, edges lifted to clusters, and a cost it must keep near its node count (the 1M-node goal). Running it would mean a second layout. So level 3 does not assign ports: it **draws the ports the graph declares** (`Graph::ports`, bound to edges by `Graph::edge_ports`), at the places the layered engine gives declared ports (the same formulas: `offset` along the side, and the middle of the row for a row port, with `arqlet_model::row_bounds`, `ROW_PADDING` and `ROW_GAP`, so a row port meets the row a viewer draws). Left out: ports the engine would assign (an edge end without a declared port attaches to the box, and the host clips the straight line at the border as at level 2); the `peer` spreading of several row ports on one row (all sit at the middle of the row, as `rowPortOrder: "middle"`); circle and square outlines (every box is a rectangle); bends, routes, bundles and the order of edges at a port. Level 4 is where those come from.

- *Request.* `leafShape: "ports"` (the values are now `"disc"`, `"box"`, `"ports"`; each level includes the one before). It does everything `"box"` does (box columns, merged parallel edges, `edgeData` implied) and adds what follows. A request key `nodeRows`: `{nodeId: [{id, label?, width, height}]}`, the same rows as `LayoutOptions.node_rows` (ADR 0011), because the overview reads no layout options; refused without `leafShape: "ports"`. The ports and their bindings are read from the graph in the request, as the layered operations read them.
- *Box size from rows.* A leaf with rows is `max(row.width) + 2 ROW_PADDING` wide and `sum(row.height) + ROW_GAP (n - 1) + 2 ROW_PADDING` high (the formula of the layered engine's leaf size); a leaf without rows has the default size of level 2 (`options.boxWidth`, `boxHeight`). `boxWidth` and `boxHeight` of the answer now differ per leaf. A leaf's `r` is the half diagonal of its own box, given to the arrangement as that leaf's radius (`OverviewHints::radius`, which the arrangement already honours per node); a radius the request gives for the same leaf in `radii` wins. Boxes cannot overlap (as at level 2), and the packing is as loose as discs of that size.
- *Ports in the answer.* One optional key `ports`, present only for level 3 when a shown leaf has a declared port: `{ids, node, side, x, y, edgeSource, edgeTarget}`. `ids`, `node` (an index into the answer's `ids`), `side` (`"left"`, `"right"`, `"top"`, `"bottom"`), `x` and `y` (absolute, 2 decimals) list the declared ports of the shown leaves, in the order of the graph's `ports`. `edgeSource` and `edgeTarget` are indexed as `edges` (entry `k` for the pair `edges[2k]`, `edges[2k + 1]`): the index into `ports.ids` of the port that end attaches to, or -1 (no declared port, or an end lifted to a cluster, which has no port). A row port on a leaf that `nodeRows` does not list (hidden, cut away, or not yet filled by the host) is not checked and, if the leaf is shown, is drawn as a plain port on its side at `offset`; a row port on a leaf that has rows must name one of them, on the left or right side. Ports attach to edges of the graph by node id, between two shown leaves; an edge drawn at a reference of a multiple membership (`ref:` ids) or lifted has no port (the limit of this step). A port bound to an edge whose end is another node is refused by the graph's validation. An `offset` is clamped to 0 to 1. Refused with the name: rows of a container or of an unknown node, a row with a width or height not above 0 or a repeated row id, a row port on the top or bottom side, a port bound to a row its node does not have.
- *Edges.* Edges between two shown leaves are merged as at level 2, but edges that differ in their ports stay apart: the merge key is (source, target, source port, target port), `edgeWeight` is the sum of the merged edges' counts, and the order is that of the first edge of each group. Direction, cycles, self-loops and parallel edges are kept as at level 2. An edge with an end lifted to a cluster (a closed container of a `nodeBudget` cut) merges as in section 10 and has no port at either end: it stands for edges whose ports differ, and the merge of section 10 does not look at ports.
- *Positions carry from level 2.* Level 3 is the level 2 arrangement with the radii of the grown boxes. With `start.carry` (or `start.nodes`) over a level 2 answer the existing continuation of the overview applies (places kept, the container packs again, so places outside are not held exactly, as in criterion 4 of the first step). What is promised is in criterion 4 below, no more. Going on to level 4 is unchanged (the layered view of a scope with `carryFrom`).
- *Not combined with* `edgeIds` and `options.nodeRadius` (as `"box"`). `positionsOnly` is answered whole at level 3 (the ports follow the places, so a positions-only answer would leave them stale).
- *Deployment and cost.* An operation through `dispatch`, no new graph semantics, so all three modes by the same request (split: the browser opens level 3 locally on the snapshot, which holds the ports; rows come with the request). With partial graphs (ADR 0043) level 3 needs the members' content, as the table says: `nodeRows` is the host's to fill from its demand, and a leaf missing from it is drawn as a default box. No performance claim; the extra work is a pass over the declared ports and the bound edges, and none when the graph has none.

**Acceptance criteria of the second step (requests and answers).** `dispatch`, operation `overview`, with `leafShape: "ports"`. The graph is that of the first step (container `c` with `a`, `b`, `d`, `e`; `o` outside; the edges `e1 a->b`, `e2 a->b`, `e3 b->a`, `e4 b->d`, `e5 d->a`, `e6 e->e`, `e7 a->o`) with these additions, written by hand: `nodeRows` for `a`: `r1` (width 80, height 20), `r2` (width 100, height 20); for `b`: `r3` (width 20, height 4); ports `pa1` (on `a`, right, row `r1`), `pa2` (on `a`, right, row `r2`), `pb1` (on `b`, left, offset 0.25), `pd1` (on `d`, top, offset 0.5, bound to no edge); bindings `e1` (source `pa1`, target `pb1`), `e2` (source `pa2`, target `pb1`), `e5` (target `pa1`), `e7` (source `pa2`). The expected values follow by hand from the formulas above and the model's constants (`ROW_PADDING` 10, `ROW_GAP` 4).

1. *Size from rows.* `boxWidth` / `boxHeight` are 120 / 64 for `a` (width 100 + 20; height 20 + 20 + 4 + 20), 40 / 24 for `b` (rows exactly the default: 20 + 20, 4 + 20), 40 / 24 for `d`, `e`, `o`, and 0 for `c`. `r` of `a` is `round(hypot(120, 64) / 2, 2)` = 68.0, of the others 23.32. With `options: {boxWidth: 60, boxHeight: 10}`, `d`, `e`, `o` are 60 by 10 and `a` stays 120 by 64.
2. *Ports on the sides.* `ports.ids` is `[pa1, pa2, pb1, pd1]`, `side` is `[right, right, left, top]`. With `(cx, cy)` the centre of a box in the answer: `pa1` is `(cx_a + 60, cy_a - 12)` (row `r1` starts at `top + 10` and is 20 high, its middle is `top + 20`), `pa2` is `(cx_a + 60, cy_a + 12)` (`r2` starts at `top + 10 + 20 + 4`, its middle is `top + 44`), `pb1` is `(cx_b - 20, cy_b - 6)` (a quarter of 24 below the top), `pd1` is `(cx_d, cy_d - 12)`; each to 0.01.
3. *Edges attach, direction kept.* The edges of the answer, as (source, target, source port, target port, weight): `(a, b, pa1, pb1, 1)`, `(a, b, pa2, pb1, 1)`, `(b, a, -, -, 1)`, `(b, d, -, -, 1)`, `(d, a, -, pa1, 1)`, `(e, e, -, -, 1)`, `(a, o, pa2, -, 1)`: seven edges, `stats.edges` 7, the weights add up to the 7 edges of the graph, none reversed; the cycle `a, b, d`, the self-loop and the two parallel edges (two edges here, since their ports differ) are present. Without `edgePorts` in the graph, `e1` and `e2` are one edge `(a, b)` with weight 2, as at level 2.
4. *Positions carry from boxes.* (a) The same graph with rows that give every box exactly the default size (each leaf one row of width 20 and height 4) answers at level 3 the same `x`, `y`, `r` as at level 2 for the same request without `start`: the arrangement is the level 2 arrangement. (b) In one session: level 2 (`leafShape: "box"`), then level 3 with `start: {carry: true}` and the rows of criterion 1: the ids are the same, `stats.overlaps` is 0, every leaf lies inside the disc of `c`, and the summed distance of the centres of `b`, `d`, `e` to their level 2 centres is no larger than in the same request without `start`. Places outside `c` are not promised.
5. *Unset is unchanged.* Requests without `leafShape`, with `"disc"` and with `"box"` answer byte for byte as before (the overview digests and fingerprints; a `"box"` answer has no `ports`, and `nodeRows` with `"box"` is refused). With `leafShape: "ports"` on a graph with no ports and no `nodeRows`, the answer is the `"box"` answer.
6. *Native equals WASM, threads, modes.* The same answers on the native build and in the WASM engine (`tools/platform-parity.mjs`: three lines), for `threads` 1 and 4, by `dispatch`, by an `EngineSession` and through a lens view.
7. *Refusals say why, cuts keep the rules.* `nodeRows` without `leafShape: "ports"`, rows for an unknown node, rows of a container, a row with a width or height not above 0, a repeated row id, a row port on the top side, a row port to a row the node does not have, `nodeRadius` or `edgeIds` with `"ports"`: each is `ok: false` and the error names the key or the id. With `nodeBudget: 2` (`c` shut) and, in the graph, a port `po` on `o` that `e7` targets: the edge from `c` to `o` has source and target port -1 (the lifted edge has no port at either end), `po` is listed (`o` is shown) with every edge at -1, and no port of `a`, `b`, `d` is listed (they are not shown).

**Open questions, each with a recommendation.**

1. *A level per request or per container?* Recommend per container (`levels`), because the user opens one container at a time; the first step may be request-wide.
2. *May the layered layout of level 4 use the carried places as its initial order?* Recommend not in the first version: keep only the anchor, because a layered layout that follows earlier places may give up crossing quality, and quality gates decide that, not intuition. Measure how far members move, before and after, if it is tried.
3. *Are levels 3 and 4 distinct enough to keep both?* Recommend keep four in the model and build level 2 first; decide level 3 after level 2 has been used, since it needs content and a place for rows.
4. *Where does a box's size come from?* Recommend the node's own size as the layered view reads it, else one default size in the lens's options, so level 2 and level 4 show the same box; and rectangle-aware separation later behind an option.
5. *Which rule language?* Recommend the closed set above (kinds, ids, prefix, containment), because it is deterministic, cheap to key and cannot read what a user may not see. A query as `where` (the Cypher layer) later, only if its result can be keyed by the revision.
6. *A rule against an explicit `groups` path: refuse or let the rule win?* Recommend refuse (the one precedence rule above). It is the rule of section 1, it keeps a lens readable, and a host that wants the override can drop the path.
7. *Does `keep` also stop the model's own containers from being flattened by `compressGroups`?* Answered by the code: `compressGroups` never touches the model's containers, only the group containers that data added. So `keep` stops it for the groups of `groups` and of rules, and there is nothing to stop for the model's containers. It needs a test against `compressGroups: true` for the first.
8. *Do levels 3 and 4 extend the lens view or open a layered view of a scope?* Recommend the layered view of a scope with `carryFrom`, so the lens view stays an overview and nothing in it needs a layered drawing.
9. *Does a rule's group have a stable id across lens switches?* Recommend the rule's `id` is the group id (the ids of #355), so `intent`, `radii`, `start` and `carry` name it as any group.

### 15. Addendum: multiple membership, references with edges (Proposed; the owner-accepted parts built, #464; 0.16; provisional)

Status: *Proposed*; built on 2026-12-10: `referenceEdges: "attributed"`, `stats.references`, `focus` on a reference id, `details` and `find` on a reference id and the refusal of a reference in an ancestor or a descendant group (the four changes the owner accepted). Not built: the one-path-list canonicalisation (open, question 6) and the partial-graph stubs (they wait for ADR 0043). Section 2 is built (a node's `groups` entry may be a list of paths; the first is the primary place; every other path gets a reference leaf `ref:<group id>:<node id>` that has no edges; the answer names `references: {reference, of}`). This addendum settles what section 2 left open: how edges, counts,
`focus`, selection and partial graphs treat references, and what the hierarchy index key holds. Nothing changes for a lens whose nodes have one path, and nothing is applied to a lens that does not ask for it: **a lens without lists, and a lens with lists but without the new option, is answered byte for byte as today.**

**Changes to built behaviour (need the owner's acceptance).** Everything else here is new keys or new answers. These change what a request does today, and are listed in one place:

- `focus` on a reference id anchors that reference's place, not the node's primary: **accepted by the owner, 2026-12-10**.
- A node with a reference in a group and in that group's ancestor or descendant is refused (a new refusal for an input accepted today): **accepted by the owner, 2026-12-10**.
- `details` and `find` accept a reference id and answer for its node (section 2 says they take node ids only and refuse a reference): **accepted by the owner, 2026-12-10** (by analogy with `focus`).
- A list of one path is canonicalised to a path in the key (`[[a, b]]` and `[a, b]`): **open, needs acceptance** (question 6).

**The primary-place rule (kept).** The first path of the list is the primary. It carries the node's identity in `shownBy`, `details`, `find` and selection, and it is the place to which an edge goes when nothing better is chosen (below). There is still no explicit marker; the order of the list decides. A rule `pin` with `add: true` (section 14) appends a path and so
never changes the primary. An explicit marker is added only if a host needs the list order for another purpose (question 2).

**Reference boxes (kept, one addition).** A reference is a leaf of kind `reference` in its group, drawn with the node's label and marked as a reference by `references.of`. At level 2 of section 14 it is a box like any member, but the host must draw it as a reference (it is not a second node). References are laid out like any leaf; they count in the group's room.

**Edge attribution per reference** (new, behind an option). Today every edge of the node goes to the primary. When a node is also a reference in group G, an edge whose other end lies in G is clearer drawn at the reference. The rule, a pure function of the graph and the lens's paths:

1. Every node has a list of **places**: its primary and its references, in list order.
2. An edge with ends `a` and `b` is drawn between one place of `a` and one place of `b`: the pair whose deepest common ancestor group is deepest. A pair with no common group (the two places share only the root) counts as depth zero.
3. Ties break by list order of `a`'s place, then `b`'s. So the choice is deterministic and the same for any thread count.
4. **Each edge is drawn exactly once.** Attribution moves an edge's end to a reference; it never copies it, so the total of edges, the weights lifted to containers and every `edgeWeight` sum are the same as without attribution. Logical direction is kept: only the place at the end changes, not which end is the source.
5. A self-loop stays at the primary. Parallel edges between the same two nodes choose the same pair of places (the choice depends on the nodes only), so they stay together.
6. An optional faint link from a reference to its primary, as hub references are drawn, is not an edge of the model and not counted. It is the host's to draw from `references.of`; the engine adds nothing for it.

The option (provisional name `referenceEdges: "attributed"` in the lens's `options`; default `"none"`, omitted) leaves today's drawing untouched when absent. Cost: the shared form of a lens view holds the positions of the resolved edges in the source's edge list; an attributed end adds a small list of
(edge position, end, reference index) beside it. That is memory proportional to the edges that move. No figure is claimed; it is to be measured before any claim.

**Counts.** There are two honest numbers, and the answer says which is which:

- *Places* (boxes drawn): references count as leaves in the group's size, in `stats.nodes` and in `nodeBudget`, as in section 2, because layout and budget cost follow what is drawn.
- *Distinct nodes*: each node once. The answer adds `stats.references` (the number of reference leaves; absent without references) so `stats.nodes - stats.references` is the distinct count, and a container's stats can say how many of its members are references. The edge counts are the same with and without attribution (rule 4).
- A group never counts one node's two places in it twice in the distinct count (`[[A,x],[A,y]]` puts the node twice below `A`; `A` counts it once as distinct and twice as places).

**`carryFrom` and `focus`.**

- Reference ids are `ref:<group id>:<node id>`, stable across requests, so `start.carry` and `carryFrom` carry a reference's place by id inside one lens. Across a lens switch the reference of A has no counterpart in B unless B has the same group id and node: a reference without an earlier place starts where a new leaf starts (its group's
  centre), and is **not** placed at the primary's place, because that would put it where its own group does not hold it. The primary carries by node id as today.
- `focus` today takes a node id or a reference's id and maps both to the node (section 2), so the anchor is the primary. Proposed change: a node id anchors the primary (as now), and a **reference id anchors that reference's place**, since that is the place the user is looking at. It affects only requests that name a reference id, it is accepted by the owner (2026-12-10; the list of changes above), and it is provisional (question 4).
- Anchoring the node's other places is not done: holding more than one place of a node would pull groups against each other, as anchoring the focus's neighbours in other groups did (section 3).

**Selection.** Selecting a reference selects the node. The host maps `ids[i]` to `ids[references.of]` and highlights every place of the node (its primary and all references, which the answer's `references` columns give). The engine adds one thing, which is a change of built behaviour, **accepted by the owner, 2026-12-10** (see the list above): `details` and `find` accept a reference id and answer for its node, with `place` naming the reference asked about; today they refuse and say to map it.

**Partial graphs ([ADR 0043](0043-partial-graph-sessions.md), [ADR 0032](0032-partial-graph-sessions.md)).** A session never answers silently from an incomplete graph; references add these cases:

- *Where the paths live.* Membership comes from the lens's `groups`, which is host data and does not need the node resident. A stub carries its **full path list** (small) so that a reference can be drawn, and attribution (above) can be computed, without loading the node. Attribution is then a function of two nodes' path lists, so loading more of the graph never changes where an already drawn edge
  ends: the picture is stable under demands. A path list is the names of groups, which is data a stub or a count may reveal: it falls under [ADR 0043](0043-partial-graph-sessions.md) question 9 (what a stub or a count may reveal; ADR 0042's Q8). Giving a stub its path list is an extension of the stub and **needs ADR 0043's agreement**; where 0043 and [ADR 0032](0032-partial-graph-sessions.md) differ, 0043 governs.
- *A reference whose node is a stub.* It is drawn as a reference marked `stub`, its edges are boundary counts at that reference (open ends counted, not dropped), and `stats.references`, group sizes and distinct counts carry the completeness record of ADR 0043 (a lower bound, said so). Opening the reference's group loads its members, including nodes whose primary lies outside the scope; the primary is then a stub, and
  the reference is where the loaded edges attach.
- *An edge whose attributed place is not resident* is not drawn at another place to look complete: it is a boundary count of the place it was attributed to. The scope of a demand for a group includes the references of that group (the paths are in the demand's answer), so a user opening a group sees its references as stubs at once.
- Loading is by node, not by place: a node loaded once serves all its places. Eviction (ADR 0043's budget rules) evicts a node's block, and with it all its references go back to stubs; what is on screen is not evicted.

**The hierarchy index (section 12).** The groups digest hashes the lens's groups in canonical form, so a list of paths already changes the key and a lens without lists is unchanged. What the addendum needs added or checked:

- *Canonical form of a one-path list.* `[[a, b]]` (a list of one path) and `[a, b]` (a path) are the same membership and the same hierarchy. `groups_digest` (`crates/runtime/src/overview.rs`) hashes the raw JSON text of the groups (`groups.to_string()`), so today the two spellings give **different** digests, `lensKey`s and index entries. The addendum canonicalises before hashing, so both share one entry, and a test shows the same key. Because the text of every list of one path changes, an old `derived` snapshot whose keys were made from the old text no longer passes the key check and is **discarded with a reason** (`derived: {discarded: {reason}}`, section 12); the views are still restored and the index is rebuilt. This is the only change that touches an existing key, and only for the degenerate list; it is in the list of changes above and needs the owner's acceptance (question 6).
- *The base key.* References are nodes of the `Grouped` graph (after the graph's nodes, before the groups), and attribution only decides which place an edge's end names, so both are a pure function of the graph and the groups and stay inside the **base** key (groups and `compressGroups`). `referenceEdges` changes the base's edges, so it joins the base key; the
  `depth` cut runs before the groups are read, so the key is of the cut paths, with paths that are equal after the cut already merged.
- *Rules (section 14).* A `pin` with `add: true` adds a path before the groups are read, so the rules' digest is in the base key with the other rules'.
- *The `derived` snapshot checks.* Every reference names a node (`of`) and a group that holds it; an attributed end names a reference of the node that edge has at that end (else refused); the links and counts add up with references counted as leaves. As before, the derived data is untrusted input and a crafted set can only show other clusters of the same graph, not break the engine.
- *Patches.* A structural patch is a new `RevisionDerived`, rebuilt lazily (section 12); nothing here changes that. Carrying the index across a patch (#531) must treat a change of a node's path list as a structural change, because it moves references and attributed edges.

**Refused (nothing changes):** as section 2 (the same group twice for one node, a path without a group, an id that starts with `ref:`), a reference in a group that is an ancestor or a descendant of another group that holds the node (question 7; a new refusal, accepted by the owner), and `referenceEdges` set without any list in `groups`, since it would do nothing and is likely a mistake.

**As built (2026-12-10).** The option is `options.referenceEdges: "none" | "attributed"` (a lens's or a request's; `OverviewLayoutOptions.reference_edges`); anything else, and `"attributed"` without a list of paths in `groups`, is refused. The places of an edge's ends are compared in `with_group_references` (`crates/layout/src/communities.rs`, `attribute_edges`), before groups are compressed, and the edge's `source`/`target` ids are moved onto the reference leaf (`ref:...`), so the rest of the overview (hierarchy, links, lifted weights, `edges` columns, `edgeIds`) reads an ordinary edge. Each edge is moved, never copied, so `stats.edges`, `edgeWeight` sums and the edge order are those of the lens without the option. `stats.references` is the number of reference leaves among `stats.nodes` (after a `nodeBudget` cut, among the shown ones); present only with `referenceEdges: "attributed"` and references, so that the answers of a lens without the option stay byte for byte as they were (section 15 above would add it for every lens with references; that is left to the owner). The key: `referenceEdges: "attributed"` is in the base key and the hierarchy key only when set (every other key is unchanged), and the `derived` check of the snapshot accepts it. Two shortcuts against the text above: the shared form of a lens view (`Grouped::Shared`, which reads edges by position in the source's list) is not used for an attributed lens, which holds its own graph with the moved edges (more memory, to be measured; the "small list of attributed ends" is not built); the snapshot check "an attributed end names a reference of the node" is not added because a lens set carries the lens's groups and the edges are derived from them.

**Changes to answers, as built.** Without `referenceEdges` and without a request of the kinds below, every answer is byte for byte as before (tests `overview_references::the_default_answers_are_byte_identical_without_the_option`, `overview_lenses::`). What changes, all accepted by the owner on 2026-12-10, (the new keys `stats.references` and `place` appear only with the option or on a reference id):
1. `focus` with a reference's id (`ref:...`) anchors that reference, so the earlier overview must have a place for that id (`start.nodes`, `start.carry`, the last overview of the session); before, it was read as its node and needed the node's place. A request that focused a reference from a lens that did not have it (another lens's overview) was answered and is now refused with "has no earlier place".
2. `details` with `nodeId` a reference's id and `find` on a lens view: `details` answered for the reference item (kind `reference`, no edges) and now answers for its node with `place`; `find` listed a match at a reference with the reference's id and kind `reference` and now lists it with the node's `id` and `kind` and `place` (and `shownAs` still the reference's own box); the `value` of a `key` search reads the node's property.
3. A node with a place in a group and in an ancestor or a descendant group of another of its places was accepted and is now refused ("... an ancestor or a descendant ...").
4. New optional keys only: `stats.references` (with the option), `place` of `NodeDetails` and `FindMatch` (on a reference id).

**Routes (#1042, provisional, opt-in).** The answer's `edges` are index pairs between the centres of discs and boxes, so a host that draws straight lines crosses discs that are not the edge's. `options.edgeRoutes: "detour"` (a lens's or a request's; default `"none"`, omitted, answers unchanged) adds `routes`: a polyline per edge (and, in `routes.references`, per reference, from the reference to its node, which the engine otherwise leaves to the host), computed after the cut and the merge of parallel lines, on the places of the answer. An obstacle is a child of a container that holds an end (or of the top level) that is not an end nor such a container; a route keeps `routes.margin` clear of it, and an obstacle that covers an end's centre is not searched and counted in `routes.blocked` if touched. The routing is named (`routes.routing: "detour"`). Edges attributed to references (above) are routed between the places they are drawn at. Not in the hierarchy key (routes follow the places), and a `positionsOnly` request is answered whole. Crossings and bends are measured, not optimised.

**Tests to ship with it:** attribution picks the deepest common group and breaks ties by list order; every edge once (the counts and `edgeWeight` sums equal those without the option); a node in two groups with edges to each; focus on a reference id anchors the reference; carry of a reference inside a lens and none across a switch; the same answers for threads 1 and 4 and for the runtime, WASM client and backend session;
refusals, including a node in a group and in that group's ancestor and in its descendant; a lens without lists byte-identical to today; both spellings of a one-path list give one key. For partial graphs, once ADR 0043 is built: the demand for a group lists its references; a stub reference draws a boundary count; attribution does not change after a load.

**Open questions, each with a recommendation.**

1. *Which place gets an edge: the deepest common group, or always the primary plus a faint link?* Recommend the deepest common group, since it is what makes a reference useful (an edge to the neighbours in that group), and the option stays off by default so nobody gets it unasked.
2. *An explicit primary marker?* Recommend not yet; list order has been enough and a marker is one more thing to key. Add it when a host cannot reorder.
3. *Do references count against `nodeBudget`?* Recommend yes (they cost layout), with `stats.references` so the host sees how many of the budget are references.
4. *Should `focus` on a reference id anchor the reference?* Recommend yes, because the user looks at that place, and it changes a built behaviour (see the list above); if the owner does not want to change it, keep the mapping to the node and add a separate `focusPlace`. **Decided by the owner (2026-12-10): yes.**
5. *Does a stub carry its path list?* Recommend yes. A stub that does not would make references and attribution depend on what is loaded, which is the unstable picture the partial-graph rules exist to avoid. The cost is a small list per stub, to be measured with the stub's other fields.
6. *Canonicalise a one-path list to a path in the key?* Recommend yes, with a test; it changes the key only for a spelling nobody documented.
7. *May a node have a reference in a group and in that group's ancestor or descendant?* Recommend refuse: the node is already visible at the ancestor through the group, and a reference there is noise. Section 2 refuses the same group twice; this extends it, and would be a new refusal for a currently accepted input, so it needs the owner's acceptance. **Decided by the owner (2026-12-10): refuse.**
8. *Hub references and membership references.* Both are leaves of kind `reference`; recommend one id scheme and one `references` column (as built) and a test that a node that is both a hub and a multi-member gets no duplicate reference in one group.
9. *Should `details` and `find` accept a reference id?* Recommend yes, answering for the node with `place` naming the reference, since a user who selects a reference should get the node's details without mapping the id first; it changes a built behaviour (they refuse a reference today). **Decided by the owner (2026-12-10): yes**, by analogy with `focus`.

**Addendum (2026-12-13, proposed):** [ADR 0049](0049-lenses-over-partial-graphs.md), addendum "A lens rendered with any layout" (#726), proposes that a lens carry a `grouping` (by kind, by a relation, nested; a node as its own group) and a `render` (layered, organic, overview), and lifts the "no layered drawing" refusal of section 7 for a layered lens view. It would make levels 3 and 4 of section 14 lenses whose `subgraph` is the container's subtree. Nothing here changes until it is accepted.

## Provisional and open

- All of it is provisional: names (`lenses`, `lens`), the replace-on-give rule of the registry, and the keys of a lens.
- Built (step 1): `lenses`, `lens`, switching in a session and without one, `start.carry` across a switch as today
  (unchanged: it keeps what it kept), typed in `@arqlet/contracts` and `session.d.ts`.
- Built (#430): lenses at the source, lens views, a snapshot per lens view, the lens set (section 7). Built (#376, #356): the shared hierarchy, reads on a lens view, focus and depth per view, `carryFrom` (section 7).
- Next steps: (a) a size bound for the cut and anchoring the focus's group; (b) reference edges for multiple membership (not built); (c) a per-lens cache keyed by the source revision (#376; a session's switch back is
  measured in `benchmarks/results/lenses-as-views-20261204.md`: a new overview each time); (d) built (#356, section 7): focus and depth are view state, `carryFrom` continues from another view; (e) built (#376, section 7): `find`, `details` and `query` on a lens view. Still open: multiple membership as reference edges with an explicit primary marker (#376 item 1), the drawing text a lens view keeps for its snapshot (8 to 62 MB, the largest part of what remains), a hierarchy that is not built on a copy of the graph with its groups even transiently.
- Proposed, not built: abstraction levels and domain rules (section 14, #532) and references with edges, counts and partial graphs for multiple membership (section 15, #464); both for 0.16. Section 13 (the containment lens, #530) is a separate addendum in its own change; sections 14 and 15 are written to follow it.
- No performance claim is made.

### 16. Naming of communities (addendum, #296; provisional, opt-in; 2026-12-10)

Status: *Proposed*, with the rest of this ADR. A community of an overview is named after its most connected member: the node below it
with the most edges leaving its subtree. On a code graph that is often a generic helper. The overview option `naming` chooses another
rule; unset, the answers are byte-identical to those without the option (test `overview_naming::an_answer_without_the_option_is_the_answer_with_it_null`).

- **`naming: "hubs-excluded"`**: the most connected member that is not a hub. Hubs are detected as `hubs` does (`minLinks`, `top`, `nodes`),
  by `arqlet_layout::overview::naming::hub_flags`, on the links of the container the member had before the clustering. The request's own
  `hubs` are used when it gives some (those are already left out of the clustering, so the names then rarely change); otherwise the 5 % most
  linked children of their container (`top: 0.05`, at least one). A community whose members are all hubs is named as by default.
- **`naming: "parent"`**: the most common container of the members in the source graph (`parentId`, by label, else id), with its share:
  `≈ layout · constructive (62 %)`. The share is the whole percent of the community's members (rounded half up, in `u64`); members without a value
  count in the total only.
- **`naming: "property:<key>"`**: the most common value of the key among the members, with its share. The keys the overview can read are
  `kind`, `label` and `parentId`: it reads the graph, not the host's payload (ADR 0023); another key is refused with that reason.
- **Ties** go to the smaller text for a value, to the smaller index for a member. A community with no value at all is named as by default.
  A hub with its satellites is named as before under every rule. Names only: clusters, places and every other field are the same under every rule.
- **Keys.** `naming` is part of the hierarchy key (only when given, so the key of a request without it is the key it was) and, through the
  request's options, of the result cache's key, so a cached result or a kept hierarchy of one rule is never served for another.
- **Limit of `parent` today.** A community is found among the children of one container, so under the containment hierarchy its members share
  their source container and the share is 100 %; the rule tells something where the hierarchy is not the source's containment (the lens of #530).
  Not built here, left in #296: colouring or grouping by a second partition (`colorBy`), purity per cluster, host-supplied properties
  (payload) and a label function.

### 17. Colouring by a second partition, and purity per cluster (addendum, #296; provisional, opt-in; 2026-12-12)

Status: *Proposed*, with the rest of this ADR. Section 16 named communities; this section labels the members of an overview with a group of a
second partition while the places keep coming from the clustering, and says how pure each cluster is in that partition. The engine only
labels: no colour, no palette and no legend are in the answer. A viewer maps a value to a colour and draws the legend from the value table.
Unset, the answers are byte-identical to those without the option (acceptance test `overview_colors::an_answer_without_the_option_is_the_answer_with_it_null`).

**Request.** `options.colorBy`, a string (null is unset), in a request or in a lens's `options` (as `naming` and `referenceEdges`):

- `"kind"`: the node's kind; an empty kind is no value (-1), not the value `""`.
- `"depth:<k>"`: the node's ancestor at depth `k` in the source graph's containment (`parentId`; a top-level node is at depth 0, `k` a whole number), the node itself when it is at depth `k`; the value is that ancestor's id. A node above depth `k` has no value. (`k` is plain digits: `+1`, `1.0`, ` 1` and a number too large for a count are refused. A cycle of `parentId` ends the walk up, so every node of it has a value or none, the same on every run.)
- `"dimension:<id>"`: the group of the membership dimension `<id>` (ADR 0022, `Graph::memberships`) that lists the node; the value is the group's id. A node listed by several groups of the dimension takes the first declared; a node no group lists has no value. A dimension the graph does not declare is refused (`Overview option colorBy dimension:<id> is not declared in the graph's memberships`), as is any other text (`... must be "kind", "depth:<k>" or "dimension:<id>"`).

**Answer.** Two optional objects, indexed as `ids` (so after a cut, as the shown nodes), arrays that stay in the JSON beside `ids` in a columnar answer (as `edgeIds`):

- `colors: {source, values, color}`: `source` is the request's text; `values` is the table of values in byte order of the text (deterministic, independent of node order); `color[i]` is the index into `values`, or -1 for none.
  - A source node has its own value (a collapsed container too: it keeps the value it has uncut).
  - A cluster the overview added (a community, a hub with its satellites) has the most common value among its members, the members being those `naming` counts (the real nodes below it, through nested clusters); a tie goes to the smaller text. A cluster with no member that has a value, a group the lens added and a reference have -1.
- `purity: {source, share}`: `share[i]` of a cluster is the number of its members with the most common value divided by all its members (members without a value count in the total only; a cluster none of whose members has a value has share 0 and colour -1), as a fraction rounded to hundredths; -1 for every node that is not a cluster. `source` is the value source: `colorBy` when given. A request that sets only `naming` is answered as before, **without** `purity` (byte identity): `options.purity: true` asks for the purity under the partition of a `naming` rule that is `parent` or `property:<key>` when there is no `colorBy` (`source` is then `naming:parent` or `naming:property:<key>`, and no `colors` is answered). `purity: true` with neither a `colorBy` nor such a rule is refused; with `colorBy` it changes nothing. The share of `naming` in a name (`≈ fn (75 %)`) is the same number, in whole percent.

**Interactions.**

- *`nodeBudget` and `expand` (cut).* Both columns are computed on the whole hierarchy, before the cut, and the cut answer picks the entries of the nodes it shows. So a shown node has the colour and the purity it has without the budget, by value text: a collapsed container or cluster keeps its uncut colour and purity and is not aggregated from what is shown. `values` of a cut answer holds only the values the shown nodes use, in byte order, with the indices renumbered (the table of `depth:k` or `dimension:` can be as large as the containers or groups, which a first picture must not carry); a host keys its palette by value text, not by index. Only the container that gathers the roots a budget left out (`cut:rest`) has -1, and the groups a lens added have none (-1) as in the uncut answer.
- *`positionsOnly`.* The answer to a request with `colorBy`, or with `purity: true`, is the whole overview, not positions only (as for `shownBy`): the mapping depends on the request, and the host's last whole answer may have been made with another source.
- *Keys.* `colorBy` and `purity` are not part of the hierarchy key: the clusters, the places and every other field are the same under every source. It is part of the result cache's key through the request's options, so a cached result of one source is never served for another (test). The memberships and the kinds are those of the graph the overview is made from, which the cache's revision already covers.
- *Lens views.* A lens's `options.colorBy` is read as a request's. All views of one source read the same graph's memberships; two lens views of one source may colour by different sources.
- *`leafShape: "box"` and `"ports"` (section 14).* No interaction: `colorBy` labels the nodes of `ids`, whatever shape they are drawn in. Anything section 14 adds to the answer that is not a node of `ids` (ports, rows) has no colour until a rule for it is decided.
- *Determinism.* Counts and a division of two whole numbers, rounded to hundredths; values in byte order. The answer is the same for any thread count and on every platform (`tools/platform-parity.mjs`).

**Criteria** (`crates/runtime/tests/overview_colors.rs`, on the graph of `overview_naming.rs`: crate `Alpha` with three rings of 20 functions, which the clustering finds as three communities `r0`, `r1`, `r2`; kinds: ring 0 has 15 `fn` and 5 `method`, ring 1 only `method`, ring 2 ten of each; the test adds the dimension `team` with two groups, in this order: `blue` = `r0n00` to `r0n09` and `r2n00` to `r2n04`; `green` = `r0n00` (also in `blue`, which is declared first), `r0n10` to `r0n19` and `r1n00` to `r1n19`). Expected values worked out by hand from this:

| Request (`options` added to `communities: 30`) | Answer |
|---|---|
| none, and `colorBy: null` | no `colors`, no `purity`; the two answers are equal |
| `colorBy: "kind"` | `values = ["crate", "fn", "method"]`; `Alpha` is 0; every leaf its kind's index; ring 0's cluster 1 (`fn`), ring 1's 2, ring 2's 1 (tie, smaller text); `purity.share` 0.75, 1, 0.5; -1 for the 61 nodes that are no cluster |
| `colorBy: "depth:0"` | `values = ["Alpha"]`; every node 0, clusters too; purity 1, 1, 1 |
| `colorBy: "depth:1"` | `values` the 60 ids of the functions; `Alpha` is -1; purity 0.05 for each cluster (one of twenty; the tie goes to the smallest id) |
| `colorBy: "dimension:team"` | `values = ["blue", "green"]`; unlisted nodes and `Alpha` -1; ring 0's cluster `blue` (ten each, tie), ring 1's `green`, ring 2's `blue`; purity 0.5, 1, 0.25 |
| `naming: "parent"` only | no `purity`, no `colors`: the answer is that of `purity: false` |
| `naming: "parent"`, `purity: true` | no `colors`; `purity.source = "naming:parent"`, shares 1, 1, 1 |
| `purity: true` alone, or with `naming: "hubs-excluded"`, or `purity: 1` | refused, the message names `purity` |
| `colorBy` and `naming: "property:kind"`, `purity: true` | `purity.source` is `colorBy`'s |
| every kind empty, `colorBy: "kind"` | `values = []`, every colour -1, purity 0, 0, 0 |
| `colorBy: "depth:5"` | no value anywhere; an empty graph has empty `values` and `color` |
| `depth:+1`, `1.0`, ` 1`, `99999999999999999999` | refused |
| `colorBy: "kind"`, `nodeBudget: 10` | every shown node has the colour (by text) and purity it has in the uncut answer (by id); the table is the values the shown nodes use; a collapsed cluster among them; five roots with a budget of three: `cut:rest` has -1 |
| `colorBy: "kind"`, or `purity: true`, with `positionsOnly: true` on a session's second request | the whole overview |
| `colorBy` of one source, then another, then the first, on one session | each answer its own colours; the third is served from the cache |
| `colorBy: "dimension:zone"` (not declared), `"size"`, `"depth:x"`, `3` | refused, the message names `colorBy` |
| the same through a lens view with `options.colorBy` | the answer of the session with the same option |
| every request above at 1, 2, 4 and 8 threads | identical answers |

**Left out, for follow-ups in #296:** hulls and outlines of the groups; a host label function; the playground switch; host-supplied properties (the payload does not reach the overview, as for `naming`); several memberships of one node at once (the first declared wins); colour and purity in typed columns of a columnar answer; a colour for ports and rows.
