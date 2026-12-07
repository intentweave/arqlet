# ADR 0040: A local patch path for layered views: re-lay out only the containers a write touches

Date: 2026-12-05.
Status: proposed; steps 1 to 4 are built behind `localPatch` (off; see *Implementation status* at the end). Provisional throughout.
Issues: [#431](https://github.com/intentweave/arqlet/issues/431) and [#257](https://github.com/intentweave/arqlet/issues/257), one topic since
2026-12-05 (milestone 0.14): a local patch path for visible changes, needed for read-through (changes to the source inside the visible view,
arriving as `patch`, `payload` or `change` from a database or a change stream). Starts after #440 (channel widening in `localToggle`).

Related: [ADR 0012](0012-local-edits.md) (local edits), [ADR 0029](0029-patch-into-bus-views.md) (patch; option B `incrementalPatch`),
[ADR 0035](0035-border-contracts-incremental-layout.md) (border contracts; `stableOrder`, `fixedBlocks`; the `localToggle` addendum),
[ADR 0037](0037-local-toggle-default.md) (gates G1 to G5, shared lines, lifting rule), [ADR 0033](0033-shared-source-many-views.md) and its addenda
(views over a source, `catchUp: "patch"`, #366), [ADR 0038](0038-separate-containers.md) (per-container layout spike). Baseline:
[local-patch-baseline-20261205.md](../../benchmarks/results/local-patch-baseline-20261205.md); driver
`crates/runtime/examples/patch_stream.rs`.

## Context

A write that reaches the visible view lays the view out again. Every path that exists today does that, for layered views:

- the default `patch` places every node again from the earlier places (a warm full layout) and routes everything;
- `incrementalPatch` (ADR 0029 B) declines for every view with a layered area, root included: `incrementalPatch: full layout: the area <root>
  is layered; an import is cheaper there` (`incremental_patch`, `crates/runtime/src/patch.rs`), and for every abstracting view before that
  (`the view abstracts`);
- `stableOrder` plus `fixedBlocks` (ADR 0035) keep the plan and the placement of untouched containers but still run the completion
  (plan, growth, construction, finalization) over the whole view, so the time is that of an import or more.

`localToggle` (ADR 0035 addendum, ADR 0037) shows the other way for expand and collapse: continue the earlier drawing, lay out the one
changed area, let the areas above grow and push, carry the routes along the push, build only the routes the change touches, decline with a
reason when it cannot. It needs lifted edges (every edge joins two siblings), because only then is an area self-contained. A patch has the
same shape as a toggle (a container's content changes, its box may change size, the areas above absorb the size change) but adds three
things a toggle does not have: the change is arbitrary (a node in the middle of a rank, an edge between two siblings, a node that moves
between containers), edges across containers are ordinary in views that do not lift, and the content of the changed container is mostly
*the same* as before (a toggle lays out new content).

#257 (route reuse) failed on the global coupling of the joint track assignment, which is the reason for the border contract: reuse is
sound only where a block's boundary is a contract that the change does not alter.

## Measurement baseline

See the results file for machine, revision, build and load. The shape of the result (numbers there):

Synthetic nested graphs of 2.1k to 23.8k nodes (the 11.8k and 23.8k views are bounded imports of 10 000 nodes) and a 100k source, nine
kinds of small write, today's patch with and without `incrementalPatch` + `stableOrder` + `fixedBlocks`, against a fresh layout of the same
patched view (shared, loaded machine; single runs; indicative):

- No write is local. The default patch is a warm full layout: 0.82 to 0.87 of a fresh layout's time, 99 to 100 % of the untouched boxes
  move (a property-only change included). Absolute 0.5 s at 2.1k, 4.6 to 10.5 s at 11.8k, 6.2 to 13.3 s at 23.8k.
- `incrementalPatch` declines in 71 of 71 plain writes (`the area <root> is layered`) and in 43 of 43 writes of abstracting views (`the view
  abstracts`). With `stableOrder` + `fixedBlocks` the time is 1.2 to 1.8 times a fresh layout (blocks in placement, whole-view routing).
- Quality is not the problem: crossings 0.975 to 1.017 and bends 0.97 to 1.003 of a fresh layout, 0 line-node hits, 0 missing or
  misdirected routes. Stability and cost are; and shared lines: 14 of 142 plain rows have more hard violations (shared line
  segments) than the fresh layout, because a warm patch inherits them. The gate G4 of this ADR therefore compares with the fresh layout
  *and* the drawing before.
- A write the view does not project costs as much as one inside through the direct `patch` (5 to 12 s at 12k to 24k); only the
  views layer (#433) skips it. With a uniformly random write 15 to 49 % fall outside the bounded 12k and 24k views, about 90 % at a 100k
  source with a 10k view (arithmetic).
- Abstracting views with a small visible part (`open1`) are cheap (16 ms at 2.8k); the 100k source takes 55 s for one patch, the
  same as a fresh layout of its view, so projection and layout of the abstract view dominate there, not placement.

Details and the per-kind tables: [local-patch-baseline-20261205.md](../../benchmarks/results/local-patch-baseline-20261205.md).

## Decision (proposed)

### 1. A new unit of work: the touched area, not the touched container

A patch is read as a set of *touched areas* (an area is a container's children, or the root), found on the graph difference before any
plan exists (as `fixed_block_dirty` does for blocks):

| change | touched area(s) |
|---|---|
| node added, removed, resized (label of a circle, shape) | the area that holds it (and its former one) |
| node moved to another parent | its former and its new area |
| edge added, removed, re-ended between siblings | the area both ends are children of |
| edge added, removed, re-ended across containers, not lifted | every area on the path from one end up to the lowest common ancestor and down to the other (each gains or loses a border port); **declines in the first version** |
| edge added, removed, re-ended across containers, lifted | the lowest common ancestor's area (the lifted edge joins two siblings there); the lifting already exists |
| property only (label, kind), no size or edge change | none: the routes and boxes stay, the scene takes the new properties; **no layout at all** if the node's box does not change |

Everything not in a touched area, below it, is a *block* (a rigid box with its inner drawing, ADR 0035); everything above is pushed. The
unit is the whole touched area (all of its children's boxes and routes may change), not one box, because a layered area is ranked as a
whole; the saving comes from the area being small next to the view (a file of 8 symbols in a view of 10 000) and from nothing outside it being
laid out or routed again.

### 2. What is kept fixed

- The boxes and inner drawings of every block (translated, never recomputed: exact differences of the same `f64`, as in ADR 0035).
- The border contract of every container on the path above a touched area: port sides, order and lanes at its border for edges that
  cross it and did not change. A touched area keeps the contract of its own border (the edges that cross it stay as they were; the
  ports on its border move with the border and are re-attached with the existing jog, `attach`).
- Routes of every other area: carried along the push of the areas above (`Shift` map of `local_toggle.rs`, which is already a
  property of a push, not of a toggle).
- The abstract plan of every untouched area (`placementPlans`, written with `stableOrder`/`fixedBlocks`, or kept by the session).

What is laid out again: the touched area's plan (ranks and order, warm from the earlier plan: `stableOrder`'s order warm start applied
to one area, new elements after their predecessors), its placement (children's boxes in the area's frame), its routes (all edges of the
area, built from the plan's sections around the carried routes at the border, the existing `build_subset`; repaired only as the last
resort), and the size of the container, which `push_grown` carries upward.

A touched area is not laid out when a cheaper step suffices (an order of increasing cost, each a deterministic function of the
change): (a) no geometry change (property), (b) a new node placed in a free slot next to the siblings it links to (`free_place`, from
ADR 0029 B) and only its edges built, when the area's size does not grow, (c) the area re-planned and re-placed.

### 3. When it declines to the full layout, and what it says

Always as a diagnostic `Local patch declined: REASON` (as `Local toggle declined:`), the runtime then lays the view out as it does today and
the result says so; never a silent partial result. Reasons, each countable by the driver:

1. the touched area is the root and holds more than a share of the view's nodes (cost model below), or the touched areas hold more than
   half of it (the 20 % and half rules of ADR 0029 B kept);
2. an edge across containers in a view that does not lift (first version);
3. pins, bundles, buses, hubs, straight edges, explicit ports, `fixedBlocks` state missing, a touched area without a plan (the list of
   `local_toggle::applies`; buses stay ADR 0029 C);
4. a new container with content (as today), or a node that changes parent into a container that has no plan;
5. after the local layout, a gate fails (below): geometry issues, an edge without a route or not at its ports, a line-node hit, a new
   shared line the drawing before and the fresh area did not have, more than a quarter of the area's routes repaired;
6. the router finds no route in a closed channel: widen it (the channel widening of #440, below), else decline `no route`.

Cost model for 1 (to be fitted by the measurement plan, not by intuition): decline when the routes of the touched area plus the routes
cut by the push exceed a quarter of the view's routes, the localToggle rule (`counts.repaired * 4 > counts.routes`), because a local path
that rebuilds a large part of the view costs about an import and is worse than the warm full layout in quality (ADR 0029 measured 5 to 14
times).

### 4. Option, defaults, determinism

`LayoutOptions::localPatch` (provisional, default false, omitted when off, so default output and the 15 reference fingerprints
`fingerprints-20261202-default-0.13.0.jsonl` stay byte-identical; `localPatch: false` is the default and need not be serialized). It acts on
`patch` only (and `change`/`diff` with `apply` and the view catch-up `catchUp: "patch"`, which call `patch_snapshot`), through an internal,
unserialized `continue_local` (the runtime sets it for the one layout, as `continue_patch` and `continue_toggle` are set); other
operations never read it. It composes with `stableOrder` and `fixedBlocks` rather than replacing them: the plan of the untouched areas
comes from the placement state they write, and with `localPatch` the snapshot carries that state (`placementBoxes`, `placementPlans`) by
default for the views where it is on. Pure function of snapshot, patch and options; one view is laid out serially, so any `threads` gives
the same output; `PortableMath` for trigonometry, `u64` for hashes; patch chains are added to `tools/platform-parity.mjs`. Revisions and the
stale rules of `patch_snapshot` are unchanged (result is revision + 1, `baseRevision`, layout version + 1).

### 5. Quality gates (fixed before building; measured with the driver of this ADR)

As ADR 0037, against a fresh layout of the same patched view, per local patch (G1 to G4) and per class (G5):

- G1 line-node hits not above the fresh layout; G2 geometry issues not above it (sibling overlaps included); G3 every edge has a route
  with its ends at its source and target, in logical direction (cycles, self-loops and parallel edges in the sample); G4 hard violations of
  the published metric (`hard_violations`, shared line segments included) not above the fresh layout, and **no new shared line** against
  the drawing before; G5 crossings and bends over all local patches of a class at most 1.05 of the fresh layout (bends before length,
  never traded for area).
- Time: median local patch at most a third of the fresh layout of the same view (ADR 0029's gate), per size class, with a results file
  naming machine, build, revision, load and seed.
- Displacement (reported, not gated, as ADR 0035): the share of untouched boxes that move. The baseline shows today's patch moves almost
  all of them, so any local path is an improvement there; the rule is "untouched blocks do not move relative to their container".

## What of `local_toggle.rs` it reuses and what must be generalised

Read-only survey (the file is being changed on branch `local-toggle-widen`; this list names functions, which #440 may reshape):

Reused as they are (they carry no toggle assumption):

- `Shift`, `samples_of`, `sorted`: the push as a map of the plane and the carried-route rule (`attach`, `attach_end`, orthogonality and
  box-clearance check, fold detection).
- `shared_pairs` and the G4 loop in `complete` (carried and new routes of touched areas share no new line), `nudge_apart` (aside by whole
  tracks), `check_ends` and `runs_through` (end and box checks), `trimmed`.
- `build_subset` (routes of chosen edges from the plan's sections around fixed routes) and `repair_subset_counted` as the last resort.
- `changed_nodes`, `reduced_graph`, `kept_ports`: the ports of unchanged boxes move with the box, the changed ones are resolved on a
  reduced graph.

Needs generalising:

1. `applies` is a toggle precondition ("every edge joins two siblings"); for a patch it becomes a per-touched-area test (the area is
   self-contained *after* the lifting rule, or its crossing edges are unchanged contracts). It also forbids `fixed_blocks`, which the patch
   path needs (the placement state); the two must be made compatible (the local path reads `placementBoxes`/`placementPlans`, never the grown
   boxes).
2. `complete` is entered once per layout with `changed` = nodes whose box or edges changed; it assumes the change is the opened
   container and its children. A patch has several touched areas at different depths and an *unchanged* size most of the time
   (the shift is then the identity and all routes are carried).
3. The ports of an area's *changed* nodes are resolved without lanes from plans (`lanes.retain` in `compute`'s toggle branch: border nodes of containers take no lane,
   ports are spread along the side). For a patch inside a block-like container whose crossing edges are unchanged the *earlier* lanes are the
   contract and must be kept, not respread: needs a variant of `kept_ports` that keeps ports of a touched container's border edges.
4. `Counts`/diagnostics and the `LOCAL_TOGGLE_DECLINED` prefix: a second prefix and the same decline plumbing in `compute_counted` (the
   quality check that takes the complete layout when the local result runs more routes through nodes is shared and already handles
   `continue_patch`).
5. `push_grown` is shared with `incrementalPatch`; its `close_up` rule is toggle-specific, the patch needs it for removed nodes
   (a removed node frees a slot; the area may shrink) with the same overlap check.
6. The channel widening of #440 (router finds no route: widen the channel) is needed more by a patch than by a toggle: the added node and
   its edges land in channels sized for the earlier content. The patch path should call the same widening and, like it, widen only channels
   in the touched area; the widening must not shift carried routes outside the area (it is another push map).
7. Edges across containers (not lifted): new. Out of the first version; the path forward is the lifting of ADR 0037 applied per area on the
   way (each area on the path sees a lifted edge to its child), with border ports taken from the plan.

New code: the touched-area analysis on the graph difference (generalising `fixed_block_dirty`), the per-area warm re-plan (the order
warm start of `stableOrder` limited to one area, `AreaPlan` re-derived for one area), the decline plumbing in the runtime and the option.

## Measurement plan

1. Gate by gate with the driver `patch_stream` (this ADR's baseline is its first run): add `local` rows next to `default` and `opts`; the
   same seeds and views, so the rows pair.
2. Views: synthetic nested graphs (2.1k, 2.8k, 11.8k, 23.8k, and the 100k source with a bounded 10k view), `plain` and `open1`/`open-all`
   (lifted); the benchmark fingerprint views for the small cases; a real export kept outside the repository for the owner's use.
3. Kinds: the nine of the driver; plus chains of 10 and 100 writes (drift of quality), batches of 5 and 50 writes in one patch (what the
   deferred layout, #294, coalesces), and the three deployment modes through `dispatch`.
4. Acceptance: G1 to G5 and the time gate above per class; the local share (share of patches that do not decline) per class with the
   reasons; declines are findings, not failures, until the share is below the target set by the owner (ADR 0037 used 90 %).
5. Idle machine for the time numbers (the baseline was taken under load, see the results file).

## Consequences

- No code, option or default changes with this ADR. The baseline driver is an example (`crates/runtime/examples/patch_stream.rs`) and
  a results file.
- Build order after #440 merges: (1) property-only patch without layout (no geometry change; independent of everything else, easy win),
  (2) touched-area analysis and decline reasons only, measuring the local share without a local layout, (3) single-area patches between
  siblings with a free slot or the area re-planned, (4) removal and reparent, (5) edges across containers.

## Open questions for the owner

1. **Which views matter first.** The measured views split in two: plain layered views with edges across containers (the border contract
   problem, 5 to 13 s at 12k to 24k, where a local path pays) and abstracting views with lifted edges (the `localToggle` case; small
   when the visible part is small, an abstract projection cost at 100k). Is the first target the plain bounded view, or the lifted view
   that the read-through customer uses? The design covers lifted views first (it reuses `local_toggle` as is) and plain views with
   sibling-only edits second.
2. **Edges across containers in plain views.** Declined in the first version (tier 2). How common are they in real change streams?
   If most writes add edges across containers, the first version declines most of the time and tier 2 is the real work.
3. **The cost rule.** A quarter of the routes (as `localToggle`) or a different share per area size; the root area of a large view holds
   all cross-package edges and will often exceed it.
4. **Property-only and no-geometry writes** (label, kind): a separate, independent step with its own gate (the scene must take the new
   properties without layout). Do it first, outside the option? It changes no default output geometry, but it changes revision and
   layout-version semantics for such a patch (today they advance with a new layout).
5. **Option name and its relation to `incrementalPatch`.** `localPatch` as proposed, or extend `incrementalPatch` (whose layered decline it
   would replace)? The ADR keeps both so that `incrementalPatch` stays exactly as measured in ADR 0029.
6. **Placement state.** `placementBoxes` and `placementPlans` double the payload of a snapshot (ADR 0035). Acceptable for views that get patched
   (read-through), not for one-shot imports: written only with the option on, or recomputed for the touched area from the grown boxes?
7. **100k source.** The patch path at a 100k source costs 55 s today whatever the layout does (staging, structure and projection
   of the whole source plus the abstract projection). Is that in scope here, or does the incremental structure at that size
   (ADR 0029, "Not covered") need its own issue first? One data point only; no bounded plain 100k run.
8. **Timing.** All baseline times were taken on a loaded machine; acceptance numbers must come from an idle one. Who runs them?

## Implementation status (2026-12-05, steps 1 and 2 of the build order)

Built behind `LayoutOptions::localPatch` (provisional, off, omitted when off; separate from `incrementalPatch`, as decided by the owner),
`crates/runtime/src/patch.rs` and `patch/local.rs`, tests `crates/runtime/tests/local_patch.rs`:

1. **Property-only patch without layout** (`property_only_applies`, `property_only`): a patch of `changeNodes` that only sets `label` or
   `kind` of plain rectangular nodes, in a view with no filter, communities, groups, rests, node budget or rows, and with no kind the view
   derives containers from, keeps boxes, routes and plans and takes the new properties (diagnostic `Local patch: no geometry change
   (properties only), the drawing is kept`). **Revision and layout version both advance** as for every accepted patch (the stale rules are
   unchanged; the precedent is the membership-only patch); a consumer that wants to know that the geometry is the same reads the diagnostic.
   A session that defers layouts answers it at once (`needs_no_layout`). An edge kind or weight change is not covered (a lifted edge may
   stand for it).
2. **Local layout of a patch in a view that lifts its edges** (`local_patch_layout`): the view the patch leaves (`projected`) is compared
   with the view the drawing shows (`touched_areas`): nodes and edges added, removed or re-ended, boxes whose size source changed. The
   *touched areas* are the containers that hold a change and the containers above them; the root is always laid out and is not named. The
   set is the `dirty` input of `arqlet_layout::compute`, run with `continue_toggle` and `localToggleWiden` (the machinery of `localToggle`:
   areas laid out again or pushed, routes carried by `Shift`, routes at the change built from the plans, gates G1 to G3 and G4 over the
   touched and moved areas, the work budget of #457). `local_toggle::complete` learned the *rebuilt* areas (an area with a node the
   drawing did not have or one that came from another container: its boxes are placed again, not pushed, so none of its routes is carried,
   and its children's ports are resolved again); toggles are unaffected (their new children have no earlier routes).
   `Touched::Unchanged` (a write below a collapsed container that changes no node, edge or size of the view, or joins containers that are
   joined already) keeps the drawing. The decline threshold is relative to the touched area: the repair share is judged against the routes
   of the areas touched (`Counts::area_routes`), not those of the view. Declines (`Local patch declined: REASON`, then the layout of
   today, byte for byte): the view does not lift its edges or abstract, a node moved to another container, a closed container got content,
   and every reason `localToggle` declines with (gates, work budget, routes repaired).
   Edges across containers in a view that does not lift stay declined (the view does not lift its edges).

(Superseded in part by step 3 below: reparent is built.) Not built: edges across containers in plain views, local routing of a changed `weight`, chains of
patches with drift measurements, the three deployment modes through `dispatch` (the operation goes through `patch_snapshot`, so it runs
in all three). Measurements: [local-patch-lp-20261205.md](../../benchmarks/results/local-patch-lp-20261205.md).

## Implementation status, step 3 (2026-12-06)

Branch `local-patch-431c`, tests `crates/runtime/tests/local_patch.rs`, results
[local-patch-lp-20261206.md](../../benchmarks/results/local-patch-lp-20261206.md).

1. **Views with communities and detail tiers.** No decline for `communities > 0` or `levelOfDetail.detail: auto` by itself. A patch
   never decides the division again: the options of the snapshot carry the tier's choice (`communities`, `hubRefs`, `detailChosen`),
   and the view of the patched source (`projected`) comes from the structure of the new source, which every patch derives
   (communities by the incremental structure, #260; at a 100k source the whole patch of a write the view does not show took 28 to
   38 ms in a `communities: 200` view, so recomputing the partition is no cost of the local path: it is paid by the default path
   too). The partition check is the comparison of the view the patch leaves with the drawing (`local::touched_areas`, the same
   comparison that names the touched areas): a community or group that appeared or went, or a node that changed only its derived
   container (the first ancestor of the source that is no community, group or rest is the same before and after), is a change of
   the partition and declines with `the partition changed: ...` (the lines of the default path follow, byte for byte). Community
   containers are areas like any other. The tier's report (`Snapshot::detail`: estimate, drawn routes of the *first* view) is kept
   as it is by the local path and, since this step, by the default path of a patch (it was dropped there); it is not recomputed:
   it describes the import, as for every edit. A view whose tier set `hubRefs` (the drawing holds hub stubs) declines for the hubs
   (`pins, bundles, buses, hubs or straight edges`), now before any layout work and only when the patch changes the view.
   Finding: at the default target (250 ms) the tier's views are small (221 boxes, 913 routes at a 100k source) and always
   carry `hubRefs` there, so the local path does not apply to them, and their full layout is already about the target (153 ms).
   Local `hubRefs` would be the next step if that matters.
2. **A smaller work budget.** `local_toggle::patch_budget`: 20 million steps plus 50 000 per route of the touched areas, at most a
   quarter of the estimated layout cost of the view (`detail::estimate_us(boxes, routes) / 4`, 100 steps per microsecond; a
   step took 3.4 to 8 ns on the reference host) per attempt, at least 2 million (so for views of a few dozen boxes the floor is
   above a quarter of the estimate, and a retry after widening has a budget of its own: up to four attempts). Integers only, the same everywhere. Toggles keep 600 million
   plus 50 000. At the 100k source (`open1`, 17.7k routes in the touched root area) the budget is 904 million steps instead of 1 485
   million; a patch that declines for it spent 3.1 to 7.1 s in the local attempt against 83 to 96 s for the full layout after it (7 %
   or less of the layout it falls back to; the premise that the budget cost as much as the layout did not hold on this machine).
   The cap binds for views whose touched areas are large against the view's estimate; for the 100k view it does not bind.
3. **Reparent.** A node whose source container changed touches the area it left and the area it joined (and the containers above
   them); the joined area is rebuilt (`rebuilt_areas`: its boxes placed again, none of its routes carried). A closed container
   that gets content declines as before. In the property test's streams reparents were local in 19 writes (16 at depth 1, 1 with communities, 2 with `auto`), the others declined by a gate or the partition.
   A reparent at 100k declines for the work budget (a moved leaf re-ends many lifted edges).

Gate added: a new or changed route of a patch keeps `requiredClearance` to the leaf boxes of its area (the published metric's
`hug_pairs`, a hard violation); the first random reparent stream found a repaired route hugging a box (hard violation 1 against 0).

Not built: edges across containers in plain views, `hubRefs`, a local patch that changes the partition (a reparent between communities
would use the same machinery), chains with drift measurements.

## Implementation status, step 4 (2026-12-07)

Branch `local-patch-plain-431`, tests `crates/runtime/tests/local_patch_plain.rs`, driver `crates/runtime/examples/patch_chain.rs`, results
[local-patch-plain-20261207.md](../../benchmarks/results/local-patch-plain-20261207.md).

1. **Plain views, edges across containers: laid out in place.** In a view that does not lift its edges (the default layered view) a
   patch that moves, adds or removes no box (edges added, removed or re-ended, also across containers, self-loops, parallel edges,
   cycles, a removed leaf or a removed container with its content) now continues the drawing: `local_toggle::patch_in_place`. The
   border contract is kept by construction rather than by re-planning: no box, no port order and no plan changes, the plans and the
   boxes are those of the drawing before (a container that lost all its children drops its plan), the ports of the new or re-ended
   edges are resolved on the view's reduced graph with the lanes and order keys of the drawing, and `complete` (the machinery of
   `localToggle`, with `in_place`) carries every route that is as it was and draws the changed ones with the router around the
   routes that stay. A route across containers runs in several areas (`path_of`: the lowest common area first, then each area
   down to the ends); the shared-line, through-box, hug and widening checks use all boxes along the path, and a carried route is
   kept only where no area of its path was pushed. Nothing is built from the plans' sections in place: the construction around
   thousands of fixed routes spent 46 million steps in a 2.8k view where the router needed tens of thousands.
2. **Weights.** A write that changes only a `weight`, `kind` or `label` of an edge (the ends are as they were) keeps the drawing and
   applies the weights to the routes (`kept_drawing`; the weight only reaches `Route.weight` and the communities, never the geometry).
   The step-2 branch of the lifted view uses the same function.
3. **Declines** (`Local patch declined: REASON`, then the default layout byte for byte; each is a test): a node was added, a node moved
   to another container, a node changed its size (shape, label-sized shape, size source), a node changed a kind the view derives from,
   `pins, bundles, buses, hubs or straight edges`, a patch that makes a hub, options that are not a single pass layered drawing with
   abstract routing and hierarchical order (`region_child_ports`, `separate_containers`, `region_ports` and `single_pass_reversed`
   only where they apply to this graph: `region_ports::split` and `mirror::uniform_reversal`), a view that abstracts without lifting,
   the gates of `localToggle` (shared lines, through-box, hugs, line-node hits, geometry issues, ends at their ports), the work
   budget (`patch_budget`, its message names router, construction and nudge steps), and `N of M routes had to be repaired` when more
   than a quarter of the routes of the touched areas (at least 8) needed the router.
4. **Review fixes (2026-12-07).** (a) A write that keeps the drawing (a weight, kind or label change) asks the same gates as the in-place
   layout first: `in_place_options_apply` (single pass, abstract routing, layered construction, hierarchical order, no
   `separateContainers`, `regionChildPorts`, octilinear, force directed or `edgeRouting`, `regionPorts` and `singlePassReversed`
   only where they apply) and the view gate of `property_only_applies` (no communities, groups, `partial`, `hidden`, node budget or
   `nodeRows`); otherwise it declines, because an edge's kind and weight feed `octilinear_arrange` and `separate.rs`. Hidden kinds
   decline for the same reason. (b) The stored plans are pruned after an in-place patch (`prune_plans`): nodes that went leave the
   ranks, border and side nodes of removed edges go with their dummies, chains and reversed links of links no edge joins any more go;
   empty ranks stay so that the rank numbers do not change. Test `the_plans_after_an_in_place_removal_hold_nothing_that_went` checks
   the plans, then a toggle, a `localToggle`, a refine and a full patch against the same operation on a fresh layout of the same
   graph (G1 to G4; refine and the full patch stay within 12 % of the drawing they start from in crossings and bends). (c) The
   share of repaired routes that declines (a quarter, at least 8) is counted over the areas on the path of the new routes, not only
   their home area (`too_many_repairs`, unit test at the threshold). (d) The clearance shortcut for a route that is as it was holds
   only because no box moves in place: `debug_assert!` at the top of `complete_within`.
5. **Not built, scope of the next step (D).** A node that is added, moved or resized in a plain view changes the size of its container
   and the order of the whole border contract, so it needs the area re-planned with the global hierarchical order of the view,
   free-slot placement among fixed boxes (step b of the ADR) and the widening of #440 for routes across areas (`widen` skips them
   now). Bus views stay declined by `applies`: they need `local_routes` for the view after `bars_to_lines` and a redraw of the bus
   lines of every affected bus (ADR 0029 C). Hubs (`hubRefs`) are still declined.

Platform parity: `tools/platform-parity.mjs` has a chain of six patches in a plain view (across, self-loop, removed edge, weight,
re-ended edge, removed node), each required to give the same answer natively and in WASM (a decline counts as an answer).
