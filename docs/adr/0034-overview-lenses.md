# ADR 0034: Overview lenses: several viewpoints on the same model

Date: 2026-12-02.
Status: proposed. Provisional (section 13, the containment mode, is proposed until the default is decided); step 1 (named lenses and switching), step 2 (focus), step 3 (cut depth), multiple membership (#376) and lenses as views over a source with a snapshot each (section 7, #430) are built, the rest is not. Builds on the overview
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
the cut (so `[[A,x],[A,y]]` at depth 1 is one membership); `focus` takes the node id or a reference's id (mapped to the node);
`details` and `find` are operations on the graph and take the node id (a reference is not a graph node: map it with `references.of`); `compressGroups` and `start.carry` (ids are stable) work as for other groups.

**Refused** (nothing changes): the same group twice for one node, a further path without a group, a first path without a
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
- **Not decided here:** an incremental carry over structural patches (above); sharing the per-node arrays of the answer (11 to 24 % of a first picture, a second floor); a storage adapter's own persistence of the index (#446).

### 13. Containment as a lens mode (addendum, #530; provisional, status proposed until the default is decided)

The containment (`parentId` of the canonical graph) is the hierarchy most graphs already have, and the overview always started from it: every
hierarchy is the containment first, and communities then divide each container with more than `communities` children (120). That threshold
is a screen heuristic and splits containers a reader knows by name; the `containment` mode keeps the containment and divides only where it
cannot be followed.

- **The option.** `options.containment: true` or `{split: N}` (a lens's `options` or a request's; `OverviewLayoutOptions.containment`; default `false`, omitted
  from every key, snapshot and answer, so a request without it is byte for byte what it was). It is an option of the lens, not a new lens kind,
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
- **Not decided here:** whether this is the default of a view (the issue's open question: for every view, or above a size threshold), how the
  communities inside a container are ordered and named (#296), and whether "flat" should also mean a single container of leaves under the budget.
  The default is unchanged; the mode is opt-in until it is decided with measurements on real graphs.
- **Measured** (`benchmarks/results/lens-containment-20261210.md`; single runs, native `fast` build, machine load 9 to 14 on 8 cores, no WASM): at
  200k and 1M nodes, `nodeBudget: 2000` (run before the owner decision, with the budget as the threshold, which is `split: 2000` now), the mode does about the same work as the as-is containment (instructions retired within 4 %), and
  communities appear only in a container above the budget. Wall times of the runs are not comparable between modes (a factor of two between runs of
  the same work); no speed-up is claimed.

## Provisional and open

- All of it is provisional: names (`lenses`, `lens`), the replace-on-give rule of the registry, and the keys of a lens.
- Built (step 1): `lenses`, `lens`, switching in a session and without one, `start.carry` across a switch as today
  (unchanged: it keeps what it kept), typed in `@arqlet/contracts` and `session.d.ts`.
- Built (#430): lenses at the source, lens views, a snapshot per lens view, the lens set (section 7). Built (#376, #356): the shared hierarchy, reads on a lens view, focus and depth per view, `carryFrom` (section 7).
- Next steps: (a) a size bound for the cut and anchoring the focus's group; (b) reference edges for multiple membership (not built); (c) a per-lens cache keyed by the source revision (#376; a session's switch back is
  measured in `benchmarks/results/lenses-as-views-20261204.md`: a new overview each time); (d) built (#356, section 7): focus and depth are view state, `carryFrom` continues from another view; (e) built (#376, section 7): `find`, `details` and `query` on a lens view. Still open: multiple membership as reference edges with an explicit primary marker (#376 item 1), the drawing text a lens view keeps for its snapshot (8 to 62 MB, the largest part of what remains), a hierarchy that is not built on a copy of the graph with its groups even transiently.
- No performance claim is made.
