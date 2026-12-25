# Architecture draft

See [Recursive, score-driven optimization](recursive-optimization.md) for the proposed regional strategy portfolio, shared quality model, routing/port/label catalogue and migration plan. This is a target architecture; existing acceptance behavior remains unchanged until the documented migration.

The target decisions are [ADR 0007: recursive strategy orchestration](adr/0007-recursive-strategy-orchestration.md), [ADR 0006: reactive sessions](adr/0006-reactive-layout-session.md), and [ADR 0008: engine/client/viewer boundaries](adr/0008-engine-client-viewer-boundaries.md). They define the target beyond older prototype descriptions below; implementation completion is tracked separately.

[ADR 0009](adr/0009-unified-interactive-playground.md) defines the next browser milestone: reliable pointer interaction, current configuration and generated models, one editing mode, container/resize support and engine-backed port/edge authoring.

## Execution model

Canonical graph + view options -> projected graph -> constraints -> layout phases
-> routing -> scene. A Rust core is shared by browser WASM and native backend.
The renderer and UI framework are independent clients of the scene.

The provisional `LayoutOptions.abstract_routing` opt-in now connects complete
abstract routing at the placement/routing boundary of `compute_once`, before
the legacy channel-count/probe/reroute loop. The shared completion module returns
a snapshot with grown local boxes, grown stored plans, resolved absolute ports,
complete logical routes, boundaries, labels and diagnostics. Native import,
ordering candidates and subsequent supported edits all reach that same code
through dispatch; no host-specific graph semantics or cache is added.
Strict track conflicts make abstract ordering candidates ineligible. Existing
routing-only jobs retain their acceptance rules. The incumbent
and existing strategy list remain; the alternative changes candidate geometry,
not default behavior. Routing-only improvements retain their existing algorithm.
Unsupported capabilities fail explicitly. See
[configuration](configuration.md#provisional-abstract-routing-execution) for scope.

## Graph and views

Containment is a forest; logical edges may be cyclic. IDs remain stable across
snapshots, projection and edits. Ports can constrain side, order and position.
Container boundary ports map to internal endpoints. Routes crossing boundaries
retain the original logical edge identity. Container coordinates are local.

LOD simplifies rendering; LOA reduces the actual layout graph. Drill-down and
cut-out offer position-preserving and compact-relayout modes. View-specific
collapse state never mutates the canonical graph. Bundles retain member IDs.

## Incremental-first pipeline

Validation -> projection -> cycle handling -> rank assignment -> ordering ->
coordinate assignment -> bounded container coordination -> routing and labels.
Grid and flexible placement share earlier phases. Long edges need a compact
representation rather than uncontrolled dummy-node expansion.

The hierarchical prototype separates coordinate-free regional ordering from
coordinate realization. Within one complete layout, each region can reuse its
last ordering only when the incoming ranks, links, components, ordering mode
and earlier-plan ranks/fixed flag match exactly. This ordering memo does not
cache geometry or share mutable state between candidates. Coordinate-dependent border feedback
still invalidates ordering, and placement/repair passes still run.

Region projection, deterministic cycle breaking/ranking, long-edge/border
structure and component grouping have their own run-local memo. Its immutable
graph/options context is one `compute_once`; global-flattening scratch calls
use a separate memo. The key includes ordered children, structural options and,
where border placement depends on them, ancestor reversal decisions. Node
sizes, channel gaps and earlier order are not structural inputs. Port-capacity
growth still reads current leaf sizes after structure reuse.

For non-flattened hierarchical regions, cross-flow placement is a separate
plan: free sliding, dummy sizing/slots, lane alignment, border reordering and
channel track counts. A run-local memo per region and axis compares ranks,
links, chains, edge membership, incoming lane offsets, initial cross geometry,
extent, spacing and sliding mode exactly (including floating-point bits).
Changes along the flow axis alone do not invalidate this plan. The coordinate
realization still reads current child sizes, flow positions and requested
channel gaps, then applies the same cumulative rank shifts as a fresh run.
Child-border changes invalidate incoming lanes; border-order feedback still
invalidates ranks. Global flattening retains the uncached path. Tree, radial
and organic placement are unchanged.

After realizing children and ordering, a full-view non-flattened hierarchical
area can also reuse its complete local realization. Its exact key includes
structure, ordered ranks, current child/virtual sizes, locally read gaps,
child border ranks/geometry, the fixed-order flag and ordering mode. Reuse
restores local boxes, the complete area plan and any chosen orientation,
without replacing the freshly realized child interiors. A grown child
invalidates its parent; changed border geometry also invalidates it even when
the child's outer size is unchanged. Unrelated channel growth does not
invalidate a region. This cache is not used for partial/warm-start placement
or flattened areas. The hierarchy is still traversed to check dependencies:
this is selective coordinate realization, not a persistent graph scheduler.

Channel-width preparation precedes construction. If the last bounded probe
already proves that the existing late-widening step will discard every route,
the complete routing pass is deferred until after widening. This applies only
to full-view hierarchical construction, not local edits or the channel router.
The final routing and validation remain unchanged. Deterministic work counters
separate order reuse, deferred passes and constructor-internal dynamic-programme
search from delegated fallback; optional native benchmark timers are nested,
not additive stage partitions.

A provisional `layout::abstract_routing` shadow planner reads only ordered
ranks, chains, reversal decisions, containment and border identities. Its
hierarchical edge traversal is shared with the constructive router; coordinates,
dummy rectangles and physical port/lane offsets are not inputs. It keeps logical
edge IDs/direction and expands long edges and nested border crossings into
channel sections. Discrete incident-port order, parallel lanes, pairwise
channel-order preferences, deterministic cycle breaking and conservative
ordinal interval slots are reported. Broken preferences are diagnostics, not
proofs of infeasibility. Ordinal positions on different ranks are not aligned
physical coordinates; slot counts are neither physical widths nor lower bounds.

With opt-in `abstractRouting`, placement also measures ordinal interval overlap
for each region's local chains before assigning coordinates. This demand seeds
the flow-axis rank gaps; the subsequent geometry-based width check remains
authoritative and can still shift ranks or trigger growth. This brings a
structural capacity estimate into placement, but does not make the complete
shadow plan or physical routing coordinate-free, nor does it prove clearance.

The shadow API partitions every edge into a complete structural path or an
explicit unsupported reason (including self-loops and constrained ports).
It does not replace the router, change candidate admission or apply geometry.
Benchmark `--abstract-plan 1` analyzes initial, final and materialized candidate
snapshots **after** the timed engine calls. These ordered ranks currently come
from placement: this is not yet a complete pre-coordinate planning pipeline.
Benchmark-only constructor events identify each DP call's logical edge, phase, cells,
transitions and failure, plus planned obstacle/track failures. They can be
joined to the shadow sections by edge ID; cumulative events span all routing
passes, whereas the shadow describes the candidate's final rank order.
Recording those events adds benchmark-only overhead inside the timed engine
calls; it is absent from ordinary and WASM builds.
`constructive::abstract_realization` now provides a separate physical trial:
it preserves resolved endpoint positions, gives a shared dummy/border junction
one absolute lane on both sides, projects abstract channel order onto actual
lane intervals, and uses the existing exact track-spacing recurrence. Missing
lane capacity and channel width are explicit failures; tracks are never
compressed to fit. Monotonicity, inflated obstacles and accepted-route
occupancy are checked before a trial route is admitted. Every graph edge
remains accounted for, including unsupported ones.

A bounded `growth::widen` trial reads demand from those exact inputs, realizes
flow-axis gaps in fixed rank order and propagates child extent changes to
parents bottom-up. Moving a container translates its subtree; dummy geometry
stays in the owning area's frame. Existing gaps, cross coordinates/extents and
rank/port order are preserved. Demand is recomputed from the current drawing,
not reused from a potentially stale report. Pins, fixed container sizes,
placement grids, maximum extents, flattened membership and non-uniform/non-positive flow are explicitly
unsupported by this first growth prototype; authored constraints are never
silently overridden.

`realize_coordinated` adds a separate longitudinal trial on the widened drawing.
Existing channel bend coordinates are frozen first. Each endpoint/dummy/border
junction reserves its full longitudinal interval between those bends; one
absolute cross coordinate is used through a container transition. Endpoints
have fixed bounds, while virtual junctions may move only inside their supplied
rectangles. A global sweep finds overlapping intervals across area boundaries.
A total order by preferred cross coordinate and identity turns separation
constraints into a DAG. Forward minimum values detect order-specific capacity
failures, then backward upper bounds and a final forward pass keep feasible
lanes near their preferred values. Failed edges are explicitly delegated;
there is no reordering, offset probing, path search or candidate pruning.
Failure is not a proof of unroutability, and removing failed reservations does
not trigger a retry to maximize the accepted subset. Newly non-straight
sections use an existing channel track or the centre of an otherwise straight
channel; final monotonicity, obstacle and full accepted-occupancy checks remain
authoritative, including cross-flow conflicts introduced by lane changes.

`realize_joint` adds endpoint-aware bend ordering before lane compaction.
When nominal longitudinal intervals overlap and their cross-coordinate
domains cannot realize the preferred separation, the selected disjunction
orders the first interval's end before the other's start along flow instead.
This adds a bend precedence or tightens a bound against a fixed endpoint.
Along-edge bend order is retained. A stable topological order prioritizes
original bend coordinates; within each channel, overlapping nominal cross
spans receive track-separation constraints in that order. Forward minimums,
backward upper bounds and a final forward pass compact bends on each channel's
track grid, bounded by rank clearance and the unchanged resolved endpoints.
These bends then feed the existing global longitudinal lane compaction.
There is one selected order, no disjunctive search or iterative repair.
Cycles and their downstream blocked edges, and selected-order capacity
failures, are explicitly delegated without claiming graph infeasibility.
Lane reversal, changed port positions, full conflict-chain reasoning and
pre-placement scheduling remain open. Cross spans used for bend constraints
are nominal; final full-route occupancy remains authoritative after lane moves.

Longitudinal compaction records the propagated longest predecessor path when
a selected-order domain overflows: reservation identities, lower/upper
bounds, required track distance and the deficit. This is a historical
propagation witness; prior edge removal may already have relaxed part of
that path. It is not a graph-infeasibility or active-subset-minimum proof.
`realize_chains` performs exactly two planning passes: probe the joint plan on
private clones, then select at most one temporal cut per witness and replan
once from the original lane preferences and channel assignments. Both
directions of every adjacent path link are checked against the probe's bend
bounds and fixed endpoints. Least nominal movement wins, then most slack,
with stable path order for ties. Duplicate temporal orders are deduplicated.
An uncut witness remains explicit. The final pass adds these selected orders
before topological bend compaction and reruns longitudinal compaction; no
routes are materialized during the probe and no best-result selection occurs.
The cuts may introduce cycles, capacity failures or lose routes. They are
locally feasible bound choices, not a simultaneous feasibility proof.
No retry loop, alternative order search, endpoint change or extra widening
is hidden in this trial. Fully coordinated conflict-chain/order selection,
pre-placement scheduling and quality-aware selection remain open.

The separate provisional `abstract_realization::completion::run` diagnostic
completes either the chain trial or the existing constructor on identical
freshly widened node geometry. It returns a detached scene, not a publishable
snapshot or runtime operation. Supplied endpoints stay fixed in the chain
trial; the existing constructor's automatic slot changes are reflected in
its fallback seeds and ports. Every resolved edge appears once, fixed routes
remain byte-identical, and missing routes or changed endpoints are errors.
Both use the same legacy fallback. Its improvement passes receive fixed
occupancy, but its final repair/separation stages do not; strict constructor
track conflicts are therefore enumerated after completion, independently
of shared metric hard violations. Neither zero hard violations nor route
completeness implies that track spacing holds.

The third completion variant, `ChainsFixedTracks`, adds a final provisional
`arqlet_routing::fixed_tracks::repair` after every legacy routing stage.
Only delegated routes can move. Interior segments can shift to exact track,
interval-end or corridor events; a blocked span can receive a local orthogonal
bypass bounded by its occupancy endpoints and track distance. This is not a
new grid/path search or an arbitrary-offset retry policy. Candidate enumeration
and accepted moves are counted explicitly. Every accepted move removes at
least one conflicting partner and adds none, preserves exact route endpoints
and their directions, and adds no obstacle or required-own-clearance hit.
Thus successful moves are bounded by the initial moving/moving plus
moving/fixed conflict-pair count. Ties prefer fewer points, then less
displacement, then deterministic segment/event order. Fixed routes remain
immutable, perpendicular crossings remain allowed, and unresolved pairs are
returned explicitly rather than claimed infeasible. Shared endpoint legs get
no spacing exemption; some such conflicts cannot be repaired without changing
authored ports. This final diagnostic repair does not alter production legacy
routing, repair-only callers or candidate acceptance.

This is not quality-aware abstract order selection: local bypasses can add
bends/crossings and worsen the published key even while repairing strict track
spacing, which that key does not encode completely. The detached experiment
reports both, without automatically accepting either variant.

The opt-in `ChainsAligned` variant adds two fixed ordinal pair-cost sweeps and
maximal common-domain lane runs before channel growth. Demand is planned
without constructing disposable routes; bottom-up growth then fixes flow
coordinates and the existing chain materialization/fallback/repair follows.
Cross geometry and endpoint domains remain inputs, so this is not a complete
pre-coordinate scheduler. Its geometry may differ from the first three
completion variants. Shared metrics and strict spacing are checked in full;
the ordinal heuristic is not an infeasibility proof or a pruning criterion.

`abstract_realization::planning::Session` reuses exact ordinal assignments,
edge lane domains and ordered channel cross spans/spacing within a candidate
sequence. Each current key has one replaceable entry, and removed keys are
pruned. By default no route, obstacle result, final coordinate or score is cached. Graph
validation and fresh realization remain mandatory. A main-axis translation
therefore reuses plans but changes all output coordinates; a single endpoint
cross change invalidates only its edge's domains and dependent channels.
Global ordering candidates still change almost every cross domain. This is
local **planning** reuse, not local routing/placement/scoring or production
refinement integration. `bench --routing-planning 1` measures cold/warm trials
and explicitly reports ineligible full candidates and a non-publishing
diagnostic choice against the prior baseline. See
[planning measurements and limits](performance-review-20261104.md#20-quality-aware-lane-planning-demand-handoff-and-exact-subplan-reuse).

`abstract_realization::regional` now provides detached adjacent real-sibling
rank swaps. Its opaque candidate borrows its immutable source and keeps the
placement-only snapshot private; it cannot be published with stale routes.
Only the selected frame runs placement, with its requested real-node order
fixed. Derived border ordering may change. Existing frame extents are not
shrunk. Positive growth uses the existing `push_grown` helper to move dependent
siblings/dummies and propagate to ancestors, without rerunning ancestor
ordering or cross placement. Unaffected local frames and plans remain exact;
absolute movement may still spread through a resized ancestor. Port refresh
depends on moved node/peer geometry, changed order keys, newly placed lanes
and changed border geometry. By default every route and quality metric is then
computed afresh; a local placement is not evidence that routing influence is local.

The explicit diagnostic `bench --regional-routing 1` samples at most eight
moves (first adjacent pair per non-root area, stable area/rank order). It does
not modify the production candidate portfolio or infer infeasibility from a
crossing proxy. Each candidate forks the common base planning session so one
trial cannot evict another trial's unchanged dependencies; cloning cost is
included in wall totals. Cold/forked complete scenes, keys and strict conflict
reports must match. Full eligibility and the published key decide diagnostic
improvement only, never automatic publication. Unsupported growth constraints,
flattening and visible-node budgets are explicit errors. Regional route
and metric reuse remain separate work; see
[regional findings](performance-review-20261104.md#21-regional-order-trials-with-anchored-size-propagation).

`planning::Session::with_repair_reuse()` additionally opts into provisional
run-local fixed-track **decision** certificates; ordinary layout and the
planning-only diagnostic remain unchanged. `bench --regional-repair 1` measures
it separately. Each decision freshly generates occupancy/corridor events and
compares the exact ordered admissible proposal operations, current route,
parameters and logical endpoints. A sorted segment-influence index covers the
current route and every geometrically valid proposal, including conservative
coverage for tiny and near-orthogonal segments. The certificate compares all
potentially conflicting occupied segments grouped by route and all relevant
outline/clearance geometry, shapes and exclusions. Remote projected tracks and
corridor limiters cannot be ignored merely because they lie outside the old
route: changed admissible proposals invalidate the decision. Unchanged
operations may survive changes to irrelevant raw event sources.

Both a chosen move and an unsuccessful bounded decision may replay, without
claiming repair completeness. Multiple occupancy states of one input route
are retained because earlier moving routes change later passes. Successful
calls replace the session with only visited decisions; errors/cancellation
retain the prior session. Candidate branches fork the immutable base cache.
Graph/input validation, current partners, initial/final conflict checks,
construction, fallback, labels and quality evaluation stay fresh. Work records
computed/reused decisions and actually avoided candidate trials separately;
the cold count must equal executed plus avoided trials. Complete cold/forked
scenes and keys remain mandatory. The frozen regional sample yields one small
cross-candidate hit, not a general refinement speedup; miss-time certificate
overhead is reported rather than hidden. See
[repair certificates and costs](performance-review-20261104.md#22-exact-fixed-track-repair-certificates-and-their-limits).

The separate provisional `planning::Session::with_construction_reuse()` opts
into fixed-path construction reuse instead of repair reuse. Endpoint/flow
preparation remains fresh but omits per-edge search obstacles and indexes,
including during demand planning. Only the final materialization builds one
shared inflated-box index. Its geometric keys contain exact resolved endpoints,
axis, logical reversal and ordered corners. Current segment/box queries
recollect all potentially intersecting obstacles after current endpoint/ancestor
exclusions; their identities and inflated rectangles must match before a
clearance decision (including rejection) can replay. This deliberately preserves
the constructor's rectangular clearance rules, not the fallback router's
separate outline rules. Both paths use the same endpoint-exclusion and point/
straightening helpers.

Only geometry and clearance are cached: current graph-order occupancy acceptance
always reruns, even on a hit. Unattempted entries are pruned after each complete
construction; candidates fork the common base session independently.
Coordination, growth, fallback, final repair, labels and quality stay fresh.
`bench --regional-construction 1` measures original eager preparation, a cold
shared-index session and the primed fork in rotated order. All three must keep
the same complete scene, fixed/delegated partition, key, conflicts and
deterministic constructor counters. The historical `plannedAttempts` counter
still counts acceptance attempts; separate actual geometry/clearance counters
prevent hits from being mistaken for eliminated occupancy checks. Nested
constructor clocks distinguish endpoint preparation, channel assignment,
global coordination and final materialization. The frozen `reference` move
reuses 334 of 346 geometries/clearance decisions, but the measured wall saving
is mostly shared preparation, not cache replay; roughly 29 ms of coordination
still reruns. This is not a general route cache or production default change.
See [construction reuse and its control](performance-review-20261104.md#23-shared-fixed-path-preparation-and-certified-construction-reuse).

The separate provisional `planning::Session::with_coordination_reuse()` also
shares immutable rank-span and interior-junction geometry between the chain
probe and final joint/continuity passes. Its context borrows exactly one grown
drawing, memoizes exact results or explicit failures, and is never retained in
the session or copied into candidate forks. Endpoint domains read current
trial lanes and rectangle projection uses the current trial axis. Placement,
growth or plan changes always get a new context. All constraint discovery,
solvers, cuts, witnesses and occupancy decisions remain fresh.
`bench --regional-coordination 1` compares the previous shared-construction
cold path, a fresh path with within-drawing sharing and an independent primed
fork with a new context. This isolates projection sharing from earlier
obstacle preparation and cross-candidate cache effects. Actual/reused-work
counts and complete outputs must match across orderings and all three arms.
No repair-decision reuse or production-default change is implied. See
[coordination geometry and its limits](performance-review-20261104.md#24-sharing-immutable-coordination-geometry-within-one-drawing).

Labels, boundary crossings, geometry issues, scene conflicts and the shared
published metric/key are rebuilt on the grown drawing. The diagnostic
rejects non-legacy engines, bundling and explicit routing styles, and retains
the growth capability restrictions. Native benchmark-only phase clocks
cover abstract planning, growth, construction, seeds, fallback, fixed-track
repair, finalization and evaluation;
default/WASM builds do not read a host clock. `bench --routing-completion 1`
is a separate opt-in mode, with warmups, alternating repeated pairs and
separate wall totals including all phases. This is not a full pipeline or
refinement timing, acceptance rule or router default change.

The common scene metric now prepares segment boxes once per normalized route
and combines overlap/parallel/crossing work into one ordered pass. This applies
to all engines and per-route conflict queries; floating accumulation order,
touch checks, exemptions and metric definitions remain unchanged. It is not
a cross-candidate score cache. The former evaluator and a conservative spatial
route-pair index remain benchmark controls under `benchmark-pairs`. Production
retains exhaustive route-pair generation: the tree helps sparse controls but
does not consistently help the frozen broad-envelope layouts. See
[shared metric work and the index limit](performance-review-20261104.md#25-shared-segment-evaluation-and-a-measured-spatial-index-limit).

Benchmark `--abstract-realization 1` includes fixed-geometry, independently
widened, coordinated-lane, joint-bend and chain-cut trial geometry/routes for initial, final and materialized candidate
snapshots, outside engine timing. These trials do not alter any snapshot,
router choice, candidate admission or acceptance. Labels and full-layout
quality are not evaluated. Exported lane bounds, coordinates, interval
reservations, bend bounds, temporal orders, capacity witnesses/cuts and separation constraints allow
independent verification. Remaining selected-order capacity failures require
conflict-chain/ordering decisions before this can replace routing search.
Early heuristic pruning remains a separate explicit quality/budget decision.

An edit first repairs a small region with boundary anchors. If infeasible or
insufficient, expand to its container, dependent neighbors, then broader scope.
Expansion follows dependencies, not only spatial distance. Stop when adequate;
a global recomputation is not mandatory. New cycles may force wider invalidation.

Hard constraints are enforced or diagnosed. Soft objectives include crossings,
route length, area and movement from the previous layout. Local repair cannot
guarantee that all existing positions remain fixed.

## Reactive consumer feedback

A logical layout session accepts typed graph/configuration deltas, measured content geometry, resize intent, drag updates and pins. It invalidates dependent phases and regions, retains compatible analysis/solver state, and publishes complete current-input results. Rendering measurements, authored size requirements and derived layout geometry are separate to avoid feedback loops. Force/Stress warmstart and exact solver resume are distinct capabilities; explicit fixed options remain binding during continued optimization. See [ADR 0006](adr/0006-reactive-layout-session.md) for delta detection, interaction ownership, dependency expansion and publication semantics. This is a target contract, not a claim that the current host publication Session already implements persistent incremental computation.

## Snapshots and patches

A portable versioned snapshot includes graph/view revision, stable IDs, ranks,
ordering, geometry, ports, constraints, routes, options and engine version.
Optional caches may accelerate resumption but must not be required for correctness.
Host-supplied node and label measurements ensure consistent geometry.

Patches identify graph revision, base layout version, scope, dependencies and
changed geometry. Initially reject stale patches; later consider dependency-aware
merging. Apply related geometry atomically. Reject incompatible snapshots with
an explicit diagnostic. Transport serialization remains to be selected.

The runtime coalesces edits, cancels obsolete jobs and publishes only consistent
checkpoints. Browser and backend share computation semantics, not mutable memory.
Moving computation to the backend is scheduling, not a change of graph semantics.

## Engine, host client and visualization

The shared Rust core owns graph/view semantics, resolved constraints, geometry, regional layout, ports, routes, labels and evaluation. The runtime owns candidate planning and the target persistent computation session. Its algorithms are shared by native and WASM execution; core geometry has no browser or renderer dependency. The regional plan and reactive lifecycle are one computation model, as defined by ADRs 0007 and 0006.

The default browser integration is a framework-independent TypeScript/JavaScript client and viewer. The client transports updates to a worker or backend, batches measurements and guards publication identities. The viewer owns painting, pan/zoom, selection, accessibility and gesture preview. It emits typed intent and measured geometry through the client instead of recomputing canonical layout. React and other UI frameworks are optional adapters. See ADR 0008 for the responsibility matrix and feedback contract.

Rust builds the renderer-neutral scene. SVG is the reference renderer; Canvas/GPU backends may follow based on measured workloads. Optional Rust/WASM rendering helpers remain possible for heavy geometry work. A browser renderer can use GPU APIs from JS; source language alone is not a performance decision.

## Execution and concurrency

Pure computation can expose bounded synchronous steps while host adapters manage asynchronous scheduling, clocks, transport and worker lifecycle. Existing one-shot JSON dispatch remains an adapter; the reactive target can retain explicit Rust session/solver state. No async runtime is required inside geometry algorithms.

One runtime resource budget covers regional and alternative jobs. The native parallel map and serial WASM path are existing mechanisms, not a restriction on future host-managed workers. Deterministic work-budget mode specifies ordering and tie-breaking; adaptive time-budget execution need not explore identical candidates across machines.

Cooperative stop checks and publication revision gates serve different purposes. Preserve both; host messages alone cannot interrupt synchronous WASM without an interruptible stepping/shared signal mechanism. Backend process termination remains a host capability. Browser/backend handoff transfers versioned logical state and optional compatible checkpoints, not shared mutable authority.

Proposed (not built): [ADR 0041](adr/0041-revisions-as-versions.md) makes every write a new immutable revision. Readers take the published `Arc<Revision>` and never wait for a writer or for each other; one writer builds the next revision with structural sharing (chunked copy-on-write for the large tables) and publishes it by a pointer swap; a refused write is simply not published. It would replace the session's `RwLock` and the rollback clone of `change`.

## Routing and rendering

No quadratic or cubic path segment type exists in `crates/scene` or the model yet (see [recursive-optimization.md](recursive-optimization.md) §6 for the required versioned curve representation). First implement orthogonal
routing, then rounded corners, straight connections and free curves. Straight
connections are not always obstacle-free. Preserve port tangents. Route bundles
are shared segments with branches and individually identifiable members.

Animation belongs to the renderer: accepted target geometry is distinct from
interpolated display geometry. Preserve focus and protect actively dragged nodes.
Repeated optimization should not oscillate; acceptance considers movement as well
as geometric quality. Use viewport culling and spatial queries independently of
layout scheduling.

## Selected dependencies of the core

- `serde`, `serde_json`: serialization.
- `libm` 0.2.16 (exact; MIT OR Apache-2.0; https://github.com/rust-lang/libm, a Rust port of musl's libm, no
  dependencies): the transcendental functions (`sin`, `cos`, `atan2`, `pow`, `hypot`), called through
  `arqlet_model::math::PortableMath` on every platform, so that native builds and WASM compute the same. Added
  2026-11-11 for 0.2.1 after organic layouts and the cluster overview were found to differ between a native build and
  the browser. Used as a dependency, no code copied.

## The kept query index (#314, provisional)

`ModelIndex` (`crates/query-model`) keeps, per source graph: the resolved edges as `(graph position, source, target)`, a CSR
per direction (`Rows`: offsets into one array of edge ids, ascending within a node, so `edges_of` yields the order it always
did) with an overlay of whole rows for the nodes a patch touched, the id tables of `arqlet_model::ids`, label lists, and the
positions of unresolved edges. `apply_patch(old, new, patch)` carries it over a patch: additions extend the tables
(`Table::extended`), removals renumber them (`Table::renumbered`) after a walk over the old and new id lists, kind changes
move a node between label lists, moved ends edit two rows. Added edges and node/kind changes cost what they touch; the overlay
is folded into a fresh CSR (two counting sorts) when it holds more than an eighth of the nodes (64 to 65 536 rows) or
when something is removed. `Err` means "cannot say it equals a fresh index": the session (`QueryCache::carry`) drops it. The
session keeps the `Arc` of the source graph the index describes (so its address cannot be reused) and the snapshot revision, and
uses the index only when both still match; the content revision is checked as before.

## Memory of a structure-only session (#583, provisional)

Measured on the 176,000-node, 385,605-edge graph of `benchmarks/results/scopes-memory-20261211.md` (units there: MB, 10^6 bytes; the figures below are MiB, 2^20 bytes, as in `session-memory-levers-20261212.md`). What
is built: the whole graph is held once (`SourceGraph::from_arc` lends the shared `Arc<Graph>`; `flat()` takes it while it lives, else
makes it from the chunks and keeps it; `restrict` reads the chunks). A reader that really needs the flat form (the writer of a `Source`
that shares one object with its views, the copying write path) still makes and keeps it for the revision (decision F of #521).
A bounded write that falls back to the whole graph (`staged.whole` is `None`: port bindings, buses, deep removals) hands its staged
`Arc<Graph>` to `from_arc`, which only lends it: when the write ends the graph is dropped, so the next such write makes the flat form
again from the chunks (O(N)). Keeping it alive would hold the second copy again; the cost is accepted and not measured. The
`cfg(test)` check of a refreshed view compares it with `restrict(full, ..)` on the chunks. `memory` names the query index by its
unshared figure (`heap_bytes_unshared`, as `heap_estimate`), since `structureIndex` counts what a view shares.

What is left, in the order of the estimated gain, each to be measured before it is built:

1. **Id interning and prefix sharing (about -92 % of one copy; built behind `graphForm: "compact"`, PR 5 of ADR 0048: the compact
   base serves `memory` only, 371 to 37 B per element measured, `benchmarks/results/graph-form-20261215.md`).** A node or edge is 104 bytes of struct and about 300 bytes of
   strings, because `parentId`, `source` and `target` are copies of the ids they name (75.8 + 14.9 MiB of 173.9 MiB). The design:
   an interned table of node ids in one arena (the path of a node is its parent's path plus a segment: `<source>::<type>:<path>`
   shares the head and the parent's path), `u32` positions for `parent`, `source` and `target`, `u8` kinds from a table of at most
   256 kinds (more fall back to a wider index), an edge id as a base-36 counter when the host's ids are such. All indices are
   `u32` (never `usize` arithmetic: WASM is 32-bit), hashes in `u64`. The public `Node` and `Edge` types, the serde forms and the
   answers stay as they are; the compact form is a second representation of `SourceGraph`'s chunks behind a read API
   (ADR 0048: a `u32` column API, so `restrict`, the query index and the id tables read it without a copy; a reader that asks for a `Node`
   gets a value, a copy, because `GraphRead`'s `&Node` cannot be lent from columns). It touches every reader of
   `Node::parent_id` and `Edge::source`, so it needs its own change with the fingerprints checked.
2. **No layout and view state until a view is opened (-48 % at a 10,000-node view, -69 % on a scope session).** The layout
   state (`layeredPlans`, `snapshotRest`, the view's graph) is not needed to answer a structure read. A deferred import still keeps the
   prepared import (and with it the shared graph) until its layout is made. When a view is opened is the business of #598; a
   session that holds state without layout is a change of how the state is held, to be done with it.
3. **A typed scope record** (stubs and boundary entries as records of indices instead of JSON values: 81.3 of the 92.4 MiB of the
   9,500-member scope session).
4. **Compact adjacency**: the query index (29.9 MiB counted at limit 1,000) and the id table (`contentIds`, 12.0 MiB) in one CSR.

## Dependency of the query layer (ADR 0021)

A dependency of `arqlet-query-cypher` since stage M1 began (ADR 0021 accepted 2026-11-21). It was recorded here first, as
the project rules ask before third-party code is taken in. The `Cargo.lock` pins the crates below.

- `decypher` 0.5.0 (exact; `EUPL-1.2 OR MIT OR Apache-2.0`, used under `MIT OR Apache-2.0`;
  https://github.com/sunsided/decypher), a Rust parser for openCypher with a lossless syntax tree, a typed AST and a
  scope-resolved HIR. Upstream revision `eecb87c0aa87556c41628042f1ed121e8bad6f78` (tag `v0.5.0`, 2026-12-01; the revision
  is what the crate's `.cargo_vcs_info.json` names). crates.io checksum
  `29517062670db678a73304d9372ff84ece52d72775e493d09cef12d69192fbf3`. Before it: 0.4.2, revision
  `f7b864fbf5fe26b34d8699e283180e9ee429d08d`, checksum `cf8195e2f9210a42664a14868c18f71580158a2bdbbdd9bf521a0b5e1be815e8`;
  0.4.1, revision
  `1a6e02625fc23b91777f99a75c0ff47aee047f15`, checksum `f67fafc43c4107ba8b9cfc28e318ef6ae39aad1178d1082b36604b4256b10772`;
  0.4.0, revision
  `88c74b064fc73aa0a567e4ce8e504c9f96f4d09c`, checksum `f921cb0f868e9a961613782974cc4a60a76648a3e4f7719991cbdd53d35eaeed`;
  0.3.0, revision
  `6b4d0e48c384ae824a3aaed240e7c3b38bba9ee1`, checksum `ecc716d11c4e78ddf6c7c11d350a9b55d3ca440b88fe71f86ce491f09110a4ba`;
  and (recorded 2026-11-21) 0.2.0,
  revision `8b40b52a787a599e0d0e8d23ec78e41fb7cb9850`, checksum
  `76d97d5e8591358e7aa4be91d531cbdccd0bad9f24dc48455087b7fe7f941e76`. A fork and complete re-implementation of
  https://github.com/a-poor/open-cypher. It is a dependency of `arqlet-query-cypher` only, with default features
  (`hir`; `serde` and `miette` stay off). Declares edition 2024 and `rust-version = "1.94"`, which is why the workspace
  minimum is raised to 1.94. No code is copied.
- Its runtime dependencies with default features, with their license expressions as `cargo tree` printed them on
  2026-11-21: `rowan` 0.17.0 (`MIT OR Apache-2.0`), `countme` 3.0.1 (`MIT OR Apache-2.0`), `hashbrown` 0.14.5
  (`MIT OR Apache-2.0`), `memoffset` 0.9.1 (`MIT`), `rustc-hash` 1.1.0 (`Apache-2.0/MIT`), `ryu` 1.0.23
  (`Apache-2.0 OR BSL-1.0`; no longer a dependency since decypher 0.5.0), `text-size` 1.1.1 (`MIT OR Apache-2.0`) and `unicode-ident` 1.0.27
  (`(MIT OR Apache-2.0) AND Unicode-3.0`). Check the `Unicode-3.0` notice of `unicode-ident` at adoption.
- Notices: the MIT and Apache-2.0 licenses these crates are used under require their copyright and license notices to
  accompany a distribution (confirm per crate at adoption, as some offer other options). For the npm package of the
  engine this is done: `tools/npm-prepack.mjs` writes `THIRD_PARTY_NOTICES.md` from the crates the WASM links
  (`tools/third-party-notices.mjs`), so decypher and its crates are picked up when they are linked, and a test fails when
  a linked crate ships no license file (the `Unicode-3.0` file of `unicode-ident` is then the thing to look at). The
  npm package `@arqlet/query` links these crates and gets its notices the same way; every one of them ships its license
  files (checked 2026-11-25). The project distributes no native binaries today; if it does, they need the same.
- The defects that shaped its use (upstream issues #132 to #134: constructs dropped between the syntax tree and the HIR)
  are fixed in 0.3.0, 0.4.0 gives the column order in the HIR, 0.4.1 orders a `WITH`'s `WHERE` after its `ORDER BY`, `SKIP` and `LIMIT`, and 0.5.0 reads `list[..]` (#213) and adds Cypher 25 syntax (match and path modes and query options, which the guard refuses); ADR 0021 records them and how the guard changed. The fallback front end is https://github.com/a-poor/open-cypher (0.5.0, Apache-2.0); it is not a
  dependency, and the same record is made before it would become one.

## Dependency of the native Node adapter (ADR 0030)

A dependency of `crates/node` (`arqlet-node`, `publish = false`) only, recorded here before it was added (2026-11-27, issue
#223). No other crate depends on it; the engine's crates stay free of Node. The `Cargo.lock` pins the crates below.

- **napi-rs** (https://github.com/napi-rs/napi-rs, MIT; no code copied, used as a dependency): `napi` =3.16.1 (upstream
  revision `417375ad5ef1d8cb4c49edf13d2cc6c0204bb5b1` as its `.cargo_vcs_info.json` names it; crates.io checksum
  `907ff7366fb7182e28edd0f08ef8ac5d6b13b8d65a3c0b3a10bf3ac092437d6b`), `napi-derive` =3.7.0 (proc-macro; revision
  `f89400d99b136c5c8a27818654b91256832b5bd6`; checksum `d32eb00f92f84cf462fc328f49082b29c2a7d2eebeb1d447d19c1f9fdd9f89ee`),
  `napi-derive-backend` 7.0.0 (its code generator, same revision; checksum
  `d1fe28c64d8fc12e69f9b817d0febdbe7914555760f1e353106281b8ff99cc90`; held at 7.0.0 in the lock file, since 7.0.1 emits
  code that needs napi 3.16.2), `napi-sys` 3.4.1 (revision `d9cb526c15e63ba30e06b4d169068c9854180595`; checksum
  `d153beb7d5c973f4b9395be8a83054a28968b61188f1dd1a2cc2321af22daea2`) and the build dependency `napi-build` =2.6.0
  (revision `a94cef33f62e74682963dd085e283f52dcec2600`; checksum
  `b899b545d3aa6dca985939059f258c5488d34e4ecf39c274e20009748f4b846d`). Features of `napi`: `napi4`, `dyn-symbols`
  (default features off; the tokio-based `async` feature stays off). The newest releases at least two weeks old on
  2026-11-27; MSRV 1.88, below the workspace's 1.94.
- Runtime crates it adds to the module, with their license expressions as `cargo tree` printed them on 2026-11-27:
  `bitflags` 2.13.2, `ctor` 1.0.14, `futures` 0.3.34 with `futures-channel`, `-core`, `-executor`, `-io`, `-sink`,
  `-task`, `-util` (all `MIT OR Apache-2.0`), `nohash-hasher` 0.2.0, `pin-project-lite` 0.2.18, `rustc-hash` 2.1.3 (all
  `Apache-2.0 OR MIT`), `slab` 0.4.12 (`MIT`), `libloading` 0.9.1 (`ISC`; it loads the Node-API symbols from the host
  process) and on Windows `windows-link` 0.2.1 (`MIT OR Apache-2.0`). Build time only, not in the module: `napi-derive`,
  `napi-derive-backend`, `napi-build`, `futures-macro` 0.3.34 (`MIT OR Apache-2.0`), `convert_case` 0.12.0 (`MIT`), `syn` 2
  and 3, `quote`, `proc-macro2`, `unicode-segmentation`, `unicode-ident`. `napi-derive`, `napi-derive-backend` and
  `napi-build` ship no license file either (checked 2026-11-27); they are not distributed, and their license is the same
  MIT text of the napi-rs repository.
- Notices: MIT and ISC require the copyright and license notice to accompany a distribution, and a native module
  contains these crates. `tools/third-party-notices.mjs --package arqlet-node --target <triple>` collects them. `napi`
  and `napi-sys` ship no license file in their crates, so their MIT text is supplied from the upstream repository:
  `LICENSE` of https://github.com/napi-rs/napi-rs at revision `417375ad5ef1d8cb4c49edf13d2cc6c0204bb5b1` (napi 3.16.1)
  and at `d9cb526c15e63ba30e06b4d169068c9854180595` (napi-sys 3.4.1). The two are identical ("Copyright (c)
  2020-present LongYinan" and "Copyright (c) 2018 GitHub"; SHA-256 `3f1ce66533302df3a32edbfdfc0b78f0dd34659e4c1f5817162e5ea3c2297215`),
  fetched on 2026-11-27 and kept byte for byte in `tools/third-party-licenses/napi-rs-LICENSE`. The tool uses a supplied
  text only for a crate without its own, keyed by exact version. `--check` passes for `arqlet-node` on the four targets of
  `platforms.yml` (tested in `tools/third-party-notices.test.mjs`). Nothing is distributed yet: `@arqlet/node` is
  `private`, and publishing is a separate issue (ADR 0030, section 9).

## Tools and dependencies of the fuzz targets (#982)

Used by `fuzz/` (`arqlet-fuzz`, `publish = false`, not a workspace member, its own `Cargo.lock`) only, recorded on
2026-12-25. Nothing of it is in a published crate or package; no code is copied. `sh fuzz/run.sh` needs a nightly toolchain
(CI and the recorded runs: `nightly-2026-10-25`).

- `cargo-fuzz` 0.13.2 (the tool, installed, not linked; `MIT OR Apache-2.0`; https://github.com/rust-fuzz/cargo-fuzz,
  revision `984c861c8dfea28055254c5f1d2659ab2cd63f76`; crates.io checksum
  `5acfd01930e49823e58c30dd8012d3338a620377d7c7d4cc140ca4b2169400e2`).
- `libfuzzer-sys` =0.4.13 (`(MIT OR Apache-2.0) AND NCSA`: it builds LLVM's libFuzzer, which is NCSA-licensed;
  https://github.com/rust-fuzz/libfuzzer, revision `719e4efb9b8857ebaa782ae59376c8cbb78fed0f`; checksum
  `a9fd2f41a1cba099f79a0b6b6c35656cf7c03351a7bae8ff0f28f25270f929d2`).
- `arbitrary` =1.4.2 with `derive_arbitrary` 1.4.2 (`MIT OR Apache-2.0`; https://github.com/rust-fuzz/arbitrary, revision
  `dc22fdefd5456a0f4d2f190c6d3e017e3c7ddd8e`; checksums
  `c3d036a3c4ab069c7b410a2ce876bd74808d2d0888a82667669f8e783a898bf1` and
  `1e567bd82dcff979e4b03460c307b3cdc9e96fde3d73bed1496d2bc75d9dd62a`).

## Dependency of the end-to-end suite (#384)

A development dependency of the private package `tests/e2e` (`arqlet-e2e`, not published, in the pnpm workspace) only, recorded
here before it was added (2026-12-02). Nothing of it is linked into an engine, a crate or a published package.

- **PGlite** (https://github.com/electric-sql/pglite, `Apache-2.0`; no code copied, used as a dependency): `@electric-sql/pglite`
  =0.6.1 (exact; npm integrity `sha512-vdKk6mgzw8uqouCyPa20eNhPafF1OI5LXTvdWBj2plJhDHT2j5ohDdVdZUClJrWwU5MZZB018z68qZec/JmjRw==`,
  pinned in `pnpm-lock.yaml`; its package carries `LICENSE`). PostgreSQL in WASM, in memory: the independent reference of the suite
  (plain SQL over rows the harness wrote itself), run on Linux in CI without Docker. `examples/graph-postgres` (#378) lists the same
  version as an optional dependency of the example. No notices are distributed: the suite is a test tool.

## Dependency of the demo build and the viewer size report (#1166)

A development dependency of the pnpm workspace root, used at build time only, recorded 2026-12-23 (owner decision: esbuild). No
Arqlet runtime code, crate or published npm package depends on it, and the published packages stay unminified. CLAUDE.md asks to
avoid new dependencies unless clearly needed: it is needed because the demo shipped 42 unbundled module files and the size report
had no figure for what a host ships; a hand-written minifier would be larger and less trusted.

- **esbuild** (https://github.com/evanw/esbuild, `MIT`; no code copied): `esbuild` 0.28.2 (exact; npm integrity
  `sha512-HKVLS8dvII+xoKW9kmqxbRKrnWEXfJJr/FZhhJmiqIB0e053QNYFqOBouTMO/k5sID4MvCiUCvv8b9M4h32wIA==`, pinned in `pnpm-lock.yaml`
  with its platform binary packages `@esbuild/*` as optional dependencies, so `pnpm install --frozen-lockfile --ignore-scripts`
  works). `apps/demo/build.mjs` bundles and minifies the page's entries and the engine worker into `apps/demo/generated` (`--no-minify`
  keeps them readable); `packages/viewer/size-report.mjs` bundles each entry in memory to report minified and gzip sizes. Its output
  carries no esbuild runtime beyond small inlined helpers, so no notice is distributed.

## Reuse candidates, not selected dependencies

- https://github.com/paddison/rust-sugiyama
- https://github.com/nadavrot/layout
- https://docs.rs/mermaid-dagre/latest/dagre_rust/
- https://github.com/eclipse-elk/elk (behavior and quality reference)
- https://github.com/coldteadotai/pr-lens (presentation and interaction reference)
- https://github.com/GrafeoDB/grafeo (0.6.2, Apache-2.0): a graph database with a Cypher engine, used only as an
  independent oracle for differential tests of the query layer (ADR 0021); evaluation only, its version pinned exactly,
  no code copied.

Evaluate individual phases behind an adapter before adopting a whole engine.
Audit exact source and license before copying. No 100K scaling claim is inferred
from a candidate's language or project description.

## Regional routing and shared geometry

Direction, layout strategy, routing style and ports resolve independently through root/container inheritance. Authored constraints, resolved values and legacy fallbacks are distinct. Mixed route styles belong to one scene and one validation path; style-specific routing jobs must account for the geometry of retained routes of other styles. See [ADR 0005](adr/0005-routing-constraints.md) for ownership, presence, compatibility and contour-aware routing requirements.

The shared outline contract is specified in ADR 0005 §5: containment, full-segment/clearance tests, contour attachments, admissible anchors and exits, and conservative bounds. Spatial indexes accelerate broad-phase queries; contour predicates decide narrow-phase validity. Grid, visibility and corridor representations may reuse search infrastructure. Curves and rounded corners require validation after realization. Bus membership/topology remains separate from path geometry.
