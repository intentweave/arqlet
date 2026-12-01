# ADR 0029: A patch into a bus view: lay it out as an import, make that faster, and keep an incremental patch for later

Date: 2026-11-27.
Status: option B built behind `incrementalPatch` (#257, 2026-11-28, provisional, off; gate not met and worse than today's patch on organic bus meshes, see
[Option B built](#option-b-built-257)); accepted for C ([#228](https://github.com/intentweave/arqlet/issues/228)) and A1
([#229](https://github.com/intentweave/arqlet/issues/229)) on 2026-11-27; the rest proposed. See
[Decisions of 2026-11-27](#decisions-of-2026-11-27).

Related: [ADR 0001](0001-incremental-first.md) (incremental first), [ADR 0006](0006-reactive-layout-session.md)
(delta-driven repair), [ADR 0012](0012-local-edits.md) (local edits), [ADR 0016](0016-single-pass-default-gate.md)
(gates), [ADR 0019](0019-engine-interface.md) (sessions), #156, #203 (`sparseRepairGrid`, #216), #219 (second routing
pass threshold), #220 (bus taps). Measurement: [bus-patch-20261127.md](../../benchmarks/results/bus-patch-20261127.md).

## Context

A `patch` that adds the children of some nodes and their edges to a bus view (an in-place drill-down) costs as much as a
fresh import of the whole graph. A host expects it to be much cheaper. The issue asks first where the time goes, then
for a choice between a faster layout of such views (A) and an incremental patch (B).

### What the measurement says

On the issue's public generated views (`bus-mesh.mjs`, Apple M3, release, load 4 to 11, see the results file):

| view (units/buses, children/edges) | patch | where the time goes |
|---|---|---|
| organic lines 100/30, 240/1 000 | 16.3 s | second routing pass 93 %, of it overlap resolution 74 % |
| organic lines 280/107, 480/2 100 | 3.4 s | placement 35 % (separation 23 %), first routing 37 %, bus-line drawing 26 %; no second pass (1 954 conflicts > 500) |
| organic lines 60/12, 60/250 | 2.1 s | second pass 86 %, overlap resolution 59 % |
| layered lines 100/30 and 280/107 | 0.17 s, 0.74 s | first layout; but the drawing is wrong (below) |
| organic bar 100/30, 240/1 000 | 2.0 s | first layout; drawing wrong (below) |

Why a patch equals a fresh import today: `patch_snapshot` lays out non-abstracting views with every node dirty from the
earlier positions. In an organic `lines` view that warm start never happens: an organic area starts warm only when every
child has an earlier box, and the bus nodes the layout adds get none back (`bus_line::expand_snapshot` restores the box
only of a bus that is still a bus line; `bars_to_lines` made each one an explicit bus with edges, its box sits in
`bus_boxes`). The root starts cold and every later step is deterministic, so the drawing is a fresh import's. No route
is ever kept (`routesKept` 0): `local_routes` refuses because the earlier graph is the view after `bars_to_lines`, and
the issue's patch adds every edge of the view anyway (the overview has only bus taps).

Where the warm start does happen, it is harmful: layered `lines` views end with 1 043 and 2 091 line–node hits where a
fresh import has 0 (earlier plans reused, no hierarchical-ordering rebuild), and an organic `bar` view with 1 374
against 36. Commit `771898d` (2026-11-13) already took abstracting views off this path for the same reason: a warm start
there made a container with 1 173 loaded member edges 45 times taller
([toggle-layout-20261112.md](../../benchmarks/results/toggle-layout-20261112.md) records the toggle side: the local layout
was the slowest and least clean in every case).

### Probes run for this ADR (probe build, not merged: `benchmarks/experiments/bus-patch-phases.patch`)

- **Incremental placement (B's placement without its routing):** only the added nodes and their containers dirty, bus
  boxes restored, so the unchanged nodes hold. With every edge new it gives 3 to 22 times the line–node hits of a
  fresh import (better only on the smallest view). Adding one more container to a view that has the others: 279 of 280
  units held; line–node hits 311 against 1 408 on the large view (better), 114 against 109 on the dense one (worse);
  shared lines 1.8 times and an eighth. Time: 2.5 s against 3.6 s on the large view, 13.4 s against 16.3 s on the dense
  one (the second pass still runs).
- **No second routing pass:** the dense view in 1.8 s instead of 16.8 s, with 10 more line–node hits and 4.2 times the
  shared line pairs. The pass is what keeps shared lines down.

## Options

### A. Make the layout of such views faster (helps the import too)

- **A1. A faster overlap resolution, output unchanged.** `resolve_overlaps` (`crates/routing/src/lib.rs`) is 59 to 74 %
  of the views that get the second pass. Per round and per overlapping route it builds the outlines of every obstacle
  the route may not cross and tests each candidate move against them and the segment index. Candidates: obstacles in a
  spatial index built once per call (the outlines filtered by the route's reach, `6 × track`), the per-route outline list
  cached across rounds while the route has not moved, a cheaper count of overlap changes per candidate. A pure speedup:
  byte-identical output, checked against every stored fingerprint file (CLAUDE.md, Layout options). Unknown before a
  profile: the factor it gives.
- **A2. The second-pass threshold (#219).** The 500-conflict switch decides both time and shared lines: views just under
  it pay 15 s, views over it nothing. Dropping the pass is not acceptable (above). A deterministic work budget
  proportional to the view (counted in candidate tests, not time) bounds the worst case; it changes output, so it goes
  behind an option and through the gates. #203 (`sparseRepairGrid`) moves views across the threshold and makes this more
  urgent, it does not save time by itself.
- **A3. The bus-line drawing (26 % of the large view).** `bus_line::collapse` searches taps (`tap_routed`); #220 changes
  how taps are found; a speedup belongs with it.
- **A4. Separation on the large view (23 %).** Not looked into; smaller than A1 to A3.

### B. An incremental patch

Keep the places of what the patch does not touch, lay out the new content inside its containers, let containers grow
and push their neighbours, route only the new edges and the routes the move affects, keep the bus lines.

- **Placement rule.** A grown container moves the siblings wholly right of its earlier box by its growth in width and
  those wholly below by its growth in height, up the tree (the rule `push_grown` in `crates/layout/src/lib.rs` already
  applies within a node budget); no stress on held nodes. Not the warm-started stress that gave drawings 45 times taller
  (`771898d`). New content inside a container is laid out as at an import (the container's own area, cold).
- **Routing.** Routes of edges whose ends moved together are carried along (as `local_routes` does, ADR 0012); new
  edges and carried routes that now meet a box are routed; the second pass and its overlap resolution are restricted to
  the routes in the region the change reaches. `local_routes` must first accept bus views (compare the earlier drawing
  on the graph the layout saw, before `bars_to_lines`).
- **Bus lines.** A bus whose members and their boxes did not move keeps its bar and taps; the others are drawn again
  (`bus_line::collapse` per bus).
- **Fallback.** As a local edit: when the result has more line–node hits than the drawing before (on the edges it had),
  the complete layout decides (`editReport.completeFallback`), so a patch is never worse there than an import.
- **Stale results and revisions.** Unchanged: `patch_snapshot` refuses a snapshot whose revision or layout version is not
  the expected one; the result has revision + 1, `baseRevision`, layout version + 1. The incremental path reads only the
  snapshot it is given; nothing is cached outside it.
- **Deployment modes.** The same `patch` operation through `dispatch`, so split, browser-only and backend-only (and
  sessions) run it alike; the option travels in the snapshot's `LayoutOptions`.
- **Determinism.** Pure function of snapshot, patch and options; the layout of one view runs serially, so any `threads`
  value gives the same output. Native and WASM: `PortableMath` for trigonometry, no `usize` overflow; add patch cases to
  `tools/platform-parity.mjs`.
- **Option.** `incrementalPatch` (provisional, off, omitted when off): the default output stays byte-identical until the
  gates accept it.
- **Gates.** Per view, against a fresh import of the patched graph with the same options: valid geometry (no geometry
  issue, no sibling overlap); every edge drawn, in logical direction; line–node hits not above the fresh import's; then
  the order of `DEFAULT_OBJECTIVES` (sibling overlaps, line–node hits, shared route pairs, routed crossings, near-node
  segments, projected crossings, bends, cost: bends before length and area, never traded the other way); units held
  reported, not gated; time with a results file (machine, revision, load). elk-rs is no reference for bus views (no
  buses or organic areas); it applies only to layered views without buses, on the uniform pose.

**What B can save here.** In the issue's patch every edge is new, so B routes everything anyway; the saving is the
placement (up to 35 %, large view) and part of the bus drawing. The probes say the held placement alone is not safe when
the patch brings most of the view (3 to 22 times the hits). B pays off for patches that add a small part to a drawing
that already has most of its routes, and only once the routing is local too.

### C. A patch lays the view out as an import

Extend what `771898d` did for abstracting views to every view whose warm start does not hold the measured quality (bus
views, and on the evidence of the layered result all layered views with reused plans): the patch is then exactly a fresh
import of the patched graph with the same view, which removes the line–node hits of layered and `bar` patches (1 043,
2 091 and 1 374 to 0, 0 and 36). Cost: layered patches take an import's time (0.23 s instead of 0.17 s); organic `lines`
patches are unchanged (they already are imports); organic `bar` patches take an import's time too, which on the dense view
is its second routing pass (16.5 s instead of 2.0 s: the warm start skipped the pass only because its first routing left
over 500 conflicts). Overlooked in the first draft; measured on #228 (`patch-as-import-20261127.md`), and A1 is what
brings it down. It changes the default output of patches (to the accepted import
drawing), so the owner decides whether it counts as a fix or goes behind an option.

## Recommendation

1. **C now** (small): a patch into a view with buses (or every non-abstracting view, the owner's choice) is laid out as
   an import. Effort: about a day with tests (`graph_patch.rs`: patch equals import for layered and `bar` bus views).
2. **A1 next**, with a cheap probe first: profile `resolve_overlaps` on 100/30/organic/lines/240/1000 and try an
   obstacle index and the outline cache. **Go** if the second pass gets at least 3 times faster with byte-identical
   output on every stored fingerprint file and the bus-mesh views; **no-go** otherwise (then A2 is the only lever for
   these views). Probe 2 to 3 days; the change itself a few days more. It makes import and patch faster together.
3. **A2 with #219** behind an option, measured on the generated bus meshes and the reference views; **A3 with #220**.
4. **B later, only behind a probe B1** on patches that add a small part (the `--partial` cases, and a container opened
   in a corpus view): local routing for bus views plus the push rule. **Go** if on those cases line–node hits are not
   above the fresh import on any view, no view is worse in the order of the objectives without a recorded reason, and
   the patch takes at most a third of the fresh import; **no-go** otherwise (C stays). Probe about a week; the full
   option two to three weeks (placement rule, local overlap resolution, bus lines per bus, fallback, parity, docs).

Why this order: the measured time is in routing that a patch has to do anyway when it brings most of the edges; A1 is the
only step that cuts it without a quality risk, and C removes a quality defect of today's patch at no cost to the views of
the issue. B's main risk (more line–node hits, an earlier 45 times taller drawing) is real on the evidence, and its
benefit on the issue's patches is bounded by the placement share.

## Risks

- A1 may give less than hoped: the candidate tests themselves, not the obstacle lists, may dominate. The probe settles it.
- C makes layered patches slower by an import's difference and organic `bar` patches much slower (an import's second
  routing pass), and changes their output; hosts that compare drawings across
  versions see the change (the import drawing).
- A2 changes shared lines and time per view in both directions (#216 showed up to 13.7 times on single views); it needs
  the full gate run.
- B: local overlap resolution may leave overlaps at the region's border; the push rule may give wide or tall drawings in
  organic areas; `bars_to_lines` makes the earlier graph differ from the layout's, which `local_routes` must learn to
  compare. Each is a reason for the probe gate.

## Decisions for the owner

1. C: for views with buses only, or for every non-abstracting view; a fix of the default or behind an option.
2. Whether A1 is taken on before #219, and the factor that counts as go (proposed: 3 times on the second pass).
3. #219: a work budget (output changes, behind an option) or keep the threshold until A1 is measured.
4. Whether B is pursued at all for 0.11, and on which patches it is measured (proposed: the `--partial` cases plus an
   opened container in a corpus view; the issue's all-edges-new patch is not a case where B can win).
5. The tolerance of "units held" (reported only, per ADR 0016) and whether a patch may move other nodes at all.

## Decisions of 2026-11-27

The owner accepted the recommendations (comment on #212):

1. **C for bus views only, as a fix of the default** (#228): a patch into a view with buses is laid out exactly as an
   import of the patched graph. Not behind an option; other non-abstracting views keep today's path.
2. **A1 before #219** (#229), with the gate proposed above: the second pass at least 3 times faster, output
   byte-identical on every stored fingerprint file and the bus-mesh views.
3. **#219 keeps its threshold** of 500 conflicts until A1 is measured.
4. **B is not in 0.11.** It stays proposed, behind the probe B1 described above.
5. **Units held stay report-only** (as in ADR 0016), not a gate.

## Not measured

elk-rs (no comparable task for bus views); WASM and other platforms (native probes only); repeated runs of the variants
(one run each, under load 6 to 11); views larger than 280 units and real exports.

## Option B built (#257)

Built on 2026-11-28 behind `LayoutOptions::incrementalPatch` (provisional, off, omitted when off), for every view that does
not abstract. Measurements: [incremental-patch-20261128.md](../../benchmarks/results/incremental-patch-20261128.md) (Apple M3,
release, commit 71f813a, medians of three, load per row).

**What runs.** `patch_snapshot` projects the patched view and, with the option, asks `incremental_patch` (`crates/runtime/src/patch.rs`):
the containers above a new node and those that held a removed node are placed again (`dirty`), everything else keeps its
box. The layout continues the earlier drawing only for this operation: an internal, unserialized flag
(`LayoutOptions::continue_patch`) is set by `patch_snapshot`; `add` and other edits never read `incrementalPatch`. In `place` (`crates/layout/src/lib.rs`) an area that has children from before (no pins, no order hints) is not
arranged again: `push_grown` moves the siblings right of and below a grown child by its growth, and a new child gets a
free slot next to the siblings it links to, else a free slot inside the content nearest to its middle (grid of 12 units),
else a row below it (`free_place`). Routes: `local_routes` (ADR 0012) carries routes whose two ends moved alike, routes
the rest (it now also accepts the bus views, where the earlier drawing names another end for the bus edges); the second
routing pass routes again only new routes that share a segment or are in conflict, around all others
(`reroute_touching`). The bus lines are drawn again by the existing `bus_line::collapse` for every bus (the draw is cheap
next to routing in the measured views; a per-bus redraw was not built).

**Fallback rule** (deterministic; the result's `layoutDiagnostics` has `incrementalPatch: local` or
`incrementalPatch: full layout: REASON`; the full layout is today's patch, option off for it):

1. more than 20 % of the nodes, or of the edges (source graphs), added or removed;
2. the containers the patch changes hold more than half of the view's nodes;
3. a node changes parent or shape, or the patch adds a container with content;
4. a layered area (the root included) would be placed again;
5. after the local layout: more sibling overlaps, more geometry issues, or more (route, leaf) hits plus bus taps through
   boxes than the drawing before (the engine's own check after a local edit may also take its complete layout, which is
   complete again and named in `layoutDiagnostics`).

**Result against the gate** (hits not above a fresh import, time at most a third): not met, and on the organic bus meshes
the option is worse than today's patch, which is a fresh import there. Small patches take 0.11 to 0.17 of a fresh import but
have more line-node hits: 167 against 109 (lines) and 136 against 48 (bar), 78 against 48 for 12 nodes. The drawing before
the patch had 198, 117 and 55, so the hits are not inherited: the post-check counts hits (`leaf_hits` plus bus taps through
boxes) in a way that does not agree with the published metric and admitted them. Views without buses: 0.35 and 0.66 of an
import, fewer hits than the import (820 and 194 against 1 296), more bends. Layered views and large patches take the
full layout (no win, no loss beyond the checks). A failed local attempt costs up to twice an import.

**Not covered.** Abstracting views (levelOfDetail, communities, groups) take today's path unchanged. A coordinator
measurement at 1M nodes shows that a patch there costs about an import because the structure, validation and projection of
the whole graph dominate (10.9 s of which 1.5 s layout); the incremental layout does not touch that, and an incremental
structure and validation need their own issue. Option B at 100k to 1M nodes (the driver of #249) was not measured.

**Decisions for the owner.** Whether the hits check should compare with a fresh import (an import per patch, which costs
what the patch saves) or stay with the drawing before; whether views without buses (#234) should take the incremental path
as a fix; the 20 % shares; per-bus redraw of bus lines.

## Addendum: deferred layout (#294, provisional)

**Problem.** A session lays out before it answers a `patch`, a `change` or an applied `diff`. A host that follows many
revisions of a source nobody looks at (the source cache, #276), or a burst of edits, pays a layout per patch although only
the last drawing is ever shown (at 1M nodes applying a small revision end to end took about 3.5 s, of which deriving the
patch 1.1 s; `benchmarks/results/graph-diff-20261129.md`).

**Interface (all provisional, all in the session; the core crates are untouched in their behaviour).**

- `layout: "defer"` on `patch`, `change` and `diff` (with `apply`), or the session mode `{op: "layoutMode", mode: "onDemand"}`
  (back with `"immediate"`, the default; without `mode` the op only says which). `layout: "now"` in a request overrides
  the mode. Anything else is refused.
- A deferred patch is validated as every patch, applied to the source graph (with its structure, so the next patch still
  takes the incremental structure path), the revision, the omitted count and the change log, and answers at once:
  `{ok, revision, layoutVersion, collapsedIds, sequence, layoutPending: true, layoutRevision, pendingPatches}`. `revision`
  advanced; `layoutVersion` is unchanged; there is no `scene`, whatever `scene` says. `layoutRevision` is the revision the
  drawing the session holds belongs to. Without the option no field is added and every answer is as before.
- `{op: "layout"}` makes the layout when one is pending and answers like a view operation (scene unless `scene: false`),
  with `layoutPending` (always), `laidOut` and `coalescedPatches` when it laid out. `compute: false` only reports.
- Memory: `memory` and `estimate` carry `layoutPending`, `layoutRevision`, `pendingPatches` while pending, and `memory`
  has the part `pendingLayout` (the ids kept, below).
- engine-client: `session.patch(p, {layout: 'defer'})`, `session.diff(g, {apply, layout})`, `session.change({..., layout})`,
  `session.layout({compute})`, `session.layoutMode(mode)`; the session state has `layoutPending`, `layoutRevision`,
  `pendingPatches` while pending, and `scene()` and `columns()` make a pending layout first (resident sessions only).

**What makes the layout.** Needs the drawing (lays out first, then runs): `scene`, `columns`, `export`, `keep`, `trace`,
`neighbourhood`, `details`, `find`, `peek`, `digest`, `compactBookmark`, `readBookmark`, `intent`, every view operation
(`toggle`, `reveal`, `direction`, `strategy`, `routing`, `move`, `add`, `filter`, `configure`, `port`, `settle`, `pin`,
`restore`, `shape`, `measure`, `refine`, `refineProgressive`), a `query` with `view: true`, `layout`. A patch, `change` or
`diff` without the option while one is pending finishes the layout for all patches together. Does not: `import` and `load`
(they replace the state; the pending layout is dropped with it), `patch`/`change`/`diff` with the option, `payload`,
`changesSince`, `content`, `memory`, `estimate`, `release`, `recall`, `layoutMode`, `layout` with `compute: false`, a
`query` on the graph (its answer is of the source graph, which is current), `diff` without apply (it compares with the
current source graph), and the overview (it works on a graph of its own and takes no patches). `estimate` while a layout is
pending sizes the view of the old drawing (and says `layoutPending`), not the view the pending graph will have.

**Coalescing.** Each patch is applied to the source graph at once. The session keeps only what the layout needs: the ids of
the removed and added nodes, the net change of the edge set (ids added and ids removed since the drawing; an id dropped
and added again cancels), the number of edges at the drawing, the revision of the drawing, and the number of patches. At the
layout the view of the final source graph is projected once and laid out from the earlier drawing as one patch that changed
all of that: `incrementalPatch` with the share limits of ADR 0029 B (20 % of nodes or edges, half the nodes in changed
containers, no layered area, no new container with content), above them from the start. The result carries one
`incrementalPatch` diagnostic. The edge share is counted from the kept ids, so the source graph of the drawing is not kept.
Patches that change no geometry (empty, only the omitted count, memberships that move nothing) run at once as always,
unless a layout is pending; then they are applied to the graph and wait with the rest. Whatever `GraphPatch` gains is
coalesced the same way as long as its application updates the source graph in `patch::stage` and reports the ids it touched.
For #292 (`changeNodes` and `changeEdges`, merged): `stage` reports what a change patch touched and the pending set keeps it:
the nodes named (`Staged::nodes_changed`, kept as `Pending::changed`), the nodes it moves to another parent
(`nodes_moved`, kept as `Pending::moved`: the layout forgets their pins and order hints, as a plain patch does) and the edges
it gives other ends (`edges_re_ended`, kept in the `EdgeDelta`: they count in the share of changed edges next to the net
change of the id set, unless the edge is new since the drawing; one dropped later leaves the count). Moves and resizes need no
hint for the placement itself: `incremental_patch` finds them by comparing the drawing's view with the new one, which is the
same whether one patch or ten came in between. A removed node drops out of the changed and moved sets.

**Equality (the contract).** The source graph (nodes, edges, memberships, omitted count, structure), the revision, the
content and the change log equal those of applying the patches one by one. The layout equals the layout of the coalesced patch
(one patch from the drawing before to the final graph); it is not the step-by-step layouts' result, and the layout version
advances once, not per patch. One deferred patch and then a scene is byte-equal to the patch without the option (test).
Differences from step by step that follow: a collapsed container that is removed and re-added across the stretch keeps its
collapsed state (step by step it is forgotten at the removal), and shares are those of the net change.

**Stale rules.** Every answer says which revision its drawing belongs to (`layoutRevision` while pending; otherwise the
drawing is of `revision`). No scene is given while pending, and a request for it makes the layout, so a scene is never
presented as current when it is of an older graph. `expectedRevision` is checked against the graph's revision, and
`expectedLayoutVersion` against the version the host was told (the drawing before), before the layout makes the next one,
so a host that holds the deferred answer's versions is not refused by its own layout; the versions of a deferred answer are
stale for a later patch as always. A request with the drawing's older revision is refused. A refused request changes
nothing (patches are staged before anything is touched; `change` puts back source graph, structure, revision and pending
set when its payload is refused, without copying the snapshot).

**What an answer says when a read made the layout.** A request that needs the drawing and finds a layout pending makes it, runs,
and its answer says so: `laidOut: true`, and for an answer that is not a state itself (`find`, `keep`, `export`, `peek`, …)
`layoutState: {revision, layoutVersion, collapsedIds}`, the state the session is in now (not top-level `revision`, which a
client reads as "this answer is a state"). A state answer (`toggle`) carries its state as always. Only when a layout was made,
so default answers are unchanged. The engine-client takes `layoutState` over, so the next change names the new
`layoutVersion` and is not refused as stale. If the request itself is then refused (a bad argument), the layout is undone
(the snapshot before it and the pending set are put back), so a refused request
changes nothing; a stale expectation is refused before any layout. The price is memory: the earlier drawing is kept until the
request has run, so the peak of a request that made the layout holds the old and the new drawing (at 1M nodes that matters,
#248); it is not dropped earlier because the engine has no validation phase before the run of an operation. `columns` answers
carry `layoutState` too (their own `revision` and `layoutVersion` are the scene's).

**Accessors and stateless requests.** `EngineSession::snapshot()` (now `&mut self`) makes a pending layout first and returns
`None` if that fails, so it is always one whole drawing; `layout_pending()` tells without making it. A request through
`dispatch` (a snapshot in the request, no session) has nothing to defer in: `layout: "defer"` there is refused ("needs a
resident session") instead of being ignored; `"now"` is accepted. A session reads and validates `layout` on `diff` without
`apply` too.

**Replicas, marks, undo.** The log holds patches, no layout flag: a replica applies them with `layout: "defer"` too and
arrives, after its layout, at the same snapshot as a primary that deferred the same stretch (test). A replica that replays
the patches one by one without deferring gets the same source graph, revision, content and log, but not the same geometry or
`layoutVersion` as a deferring primary (one layout against one per patch): geometry is not part of the replica contract, and a
replica that wants the primary's drawing defers the same stretch (or takes a snapshot). `keep` makes the layout
first, so a mark never holds a drawing of another graph; a mark kept before the deferred patches is refused by `recall`
(`changed: true`) as after any patch, without making a layout. Undo of a graph change is its inverse patch (deferred or not).

**Cost.** The memory of the change set is ids only (see the results file). The first deferred patch costs what the
incremental structure path costs (`stage`), not a layout; the layout cost moves to the first request that needs it.
**Measured:** `benchmarks/results/deferred-layout-20261129.md`.

**Decisions for the owner.** Whether the session mode should become the default of a source cache; whether `memory`'s
absent `layoutPending` should be an explicit `false`; whether the scene of the last drawing may be offered beside the
pending state (a `scene` with `allowStale`, labelled with its revision) for a host that draws something while the layout
runs; and a cap on the number of pending patches (today none: the set is as large as the net change).

### Addendum (#350, provisional): an import without its first layout

`import` takes the same option: `layout: "defer"`, or the session mode `onDemand` set before the import without `layout: "now"`,
validates the graph, makes the selection, the structure and the first view's projection (`prepare_import`) and leaves the
layout (`layout_prepared`). The session holds a **placeholder snapshot** (the graph the import would lay out, the source graph,
the options, collapsed containers, the counts of what was left out; no boxes or routes) and a pending first layout
(`Pending::initial`: the prepared import without the graph). Everything that reads the graph answers from the placeholder as it
would from an import's snapshot (`Snapshot::whole_graph`). `neighbourhood`, `trace` and `find` read only the graph and the
visible nodes and edges of the view's projection, so they answer from the placeholder too, with the answers they give after the
layout (not for a view with buses or hub references, whose lines and stubs come from the layout, and not once a patch is
pending, when the view is the earlier one); `details` of a node does the same but cannot give the node's bounds, so its answer
lacks `bounds` and says `layoutPending`. A request that needs the drawing makes the layout through `layout_prepared`, and the
snapshot is the immediate import's (revision 0, layout version 0); a refused layout hands the placeholder back unchanged. A
`patch`, `change` or `diff` before it is recorded like any deferred patch (`Pending::record`; the placeholder's source graph
moves on, its view graph is the import's): the first layout is made as the import's, then the patches are laid out from it as
one patch (`lay_out_first`, then the coalesced layout above), so with one patch the snapshot equals the immediate session's.
The pending layout does not hand an undo to a request that is refused after it (the layout is what an immediate import gave).
`dispatch` (stateless) refuses `layout: "defer"` on `import`.

**Bounded views (#349).** The whole graph is `Snapshot::full_graph`; patches change it, and the selection the view is drawn from
is kept as a set of node ids that every patch updates by one rule (`next_selection`): the nodes without the removed, plus the
added (in the patch's order, only while the selection has fewer than the view limit, `droppedFromView` counts the rest) and the
containers above the added and the moved nodes. A deferred patch updates the pending selection at record time and an immediate
patch the selection of the snapshot, by the same function, so coalescing does not change the view. The share limits above are
counted on the selection's edges.
