# Layout configuration: option catalog and strategy analysis

Status: historical option catalogue and measurements. Current regional configuration semantics are defined by [ADR 0003](adr/0003-container-direction-constraints.md) and [ADR 0005](adr/0005-routing-constraints.md). The old hybrid/shortest rows below describe the measured historical implementation, not current authoring choices. Requirements: [specification.md](specification.md) section 10.

## Option catalog

The historical execution options below live in `LayoutOptions`. Authored regional constraints are separate: an explicit value equal to the engine default must retain its presence. In particular, explicitly authored root routing `orthogonal` cannot be treated as absent. Legacy `edgeRouting` is only a compatibility fallback; see ADR 0005.

| option | values | default | effect |
|---|---|---|---|
| `candidates` | ordering modes 1–4 | `[1,2,3,4]` | which ordering strategies refinement evaluates |
| `routingCandidate` | bool | `true` | whether the routing-only candidate is evaluated |
| `abstractRouting` | bool | `true` (omitted; since engine 0.2, ADR 0016) | complete abstract routing after placement, in import and every ordering candidate; placement derives channel tracks from actual cross-axis lane positions and span occupancy, widens rank gaps for clearance, then retains the geometric width check and growth safety net. Replaces the old constructor/probe loop, not the refinement strategy list. See restrictions below. |
| `singlePass` | bool | `true` (omitted; since engine 0.2, ADR 0016) | requires `abstractRouting`: construct once without later correction (no fallback search or track repair, no refinement candidates or rerouting rounds); the reversed links are known before the first placement, which only orders; the hierarchical order (five sweep runs, each ending at its first sweep without improvement) comes next, and one placement computes geometry, keeping the border ranks and placing across the flow by Brandes–Köpf blocks. Channels are widened for the joint bend compaction, and self-loops on adjacent sides go around the corner, so no route is rerouted afterwards on the measured views. Accepted by quality gates against default and elk-rs, not by fingerprints. See [results](../benchmarks/results/single-pass-blocks-20261106.md), [timing](../benchmarks/results/single-pass-timing-20261106.md) [phase work](../benchmarks/results/single-pass-phase-20261107.md), [no reroute](../benchmarks/results/single-pass-construct-20261107.md) and [levers](../benchmarks/results/single-pass-levers-20261106.md). |
| `singlePassAuto` | bool | `true` (omitted; since engine 0.2, ADR 0016; `false` keeps the pipeline before single pass) | an import or a `configure` with it on turns on `abstractRouting` and `singlePass` (which take orthogonal and `roundedOrthogonal` routing and, since 2026-11-08, containers of mixed `lr`/`tb` axes); a layout that fails with them is computed with the other pipeline and reported as `Single pass was not used: <reason>`. The two options then say which pipeline made the drawing. An edit does not return to single pass. See [results](../benchmarks/results/single-pass-auto-20261107.md) and [mixed axes](../benchmarks/results/single-pass-auto-mixed-20261108.md). |
| `singlePassMixed` | bool | `false` (omitted) | provisional: graphs with areas of no fixed flow (organic, tree, radial) or straight routing stay in single pass instead of falling back; those areas keep their own placement, their edges go to the completing router, and channel growth moves their overlapping children apart. Better on `can-bus`, equal on two views, worse on `mixed-large`; off. See [results](../benchmarks/results/single-pass-mixed-20261109.md). |
| `orderSeed` | integer | `0` (omitted) | provisional, for measurement: the seed of the shuffled starts of the hierarchical order (its runs from the fourth on). 0 keeps the order used before the option existed. `benchmarks/eval/single-pass.mjs --seeds N` averages each metric over seeds 0..N-1, as the gate of ADR 0016 asks. |
| `orderHints` | map node → `{after}` | empty (omitted) | provisional: the node stands after the named sibling in its rank, or first with `after: null`; set by a released drag on a single-pass drawing. See [results](../benchmarks/results/single-pass-drag-20261107.md). |
| `layerHints` | map node → `"first"` or `"last"` | empty (omitted) | provisional (#773): a leaf stands in the first or the last layer of its container in a layered area, in every direction (`first` follows the flow: left for `lr`, bottom for `bt`). Several nodes with a hint share a layer. The nodes taken first or last are ranked ahead of or behind all others, so an edge into a `first` node or out of a `last` node is turned for the ranking (a back edge) and keeps its logical direction in the output; cycles, parallel edges and self-loops work as before. A link between two nodes with the same hint puts the later one in the next layer. `last` nodes stand in the deepest layer of the container, or one after a node that links to them. In an area with hints the options `simplexRanks`, `packComponents`, `isolatedGrid` and pins do not shape the ranks, and a flattened area (global layering) or a container with phases ignores them. A hint on a container, an unknown node, or a value other than `first`/`last` is refused by `configure`; a hint in a container that is not laid out in layers (tree, radial, organic, ...) is ignored and named in `layoutDiagnostics`. A node can have only one hint, so `first` and `last` together cannot be written. Local patch and toggle paths decline while hints are set and take the full layout. |
| `holdMemberships` | boolean | `false` (omitted) | provisional (ADR 0022 M3b): keep soft membership groups inside one container together within a budget; needs `groupingPriority`. See [results](../benchmarks/results/memberships-20261125-hold.md) |
| `pinsInSinglePass` | bool | `false` (omitted) | provisional (ADR 0016 amendment, steps P1 and P2): a pinned node, leaf or container, of a layered area that flows `lr` or `tb` no longer takes the view off single pass or off the hierarchical pipeline it falls back to. The pin chooses the node's rank (the rank whose band holds it along the flow, or the nearest) and its order there, and holds its place across the flow; along the flow the node stands in its rank's band, and `layoutDiagnostics` says how far from the pin (`Pin x: held across the flow, N along it`). A pinned container is one element of its parent's area; its inside is laid out as without the pin. Pins in areas of other strategies or of reversed flows, global layering and a view budget: as without the option, for all pins of the view. A pin set before there is a drawing costs a second layout (the one that gives the bands). Measured: [leaves](../benchmarks/results/pins-single-pass-20261125.md), [containers](../benchmarks/results/pins-containers-20261125.md). |
| `focusBlock` | bool | `false` (omitted) | provisional (#855, ADR 0016 amendment): with `focusSet`, the set is one container of the root area (`focus:block`), so single pass reserves its space before placement and nothing else stands in its area; graphs with bus lines are accepted. Growth holds members across the flow, not along it (`moved`). A host pin on a member or on `focus:block`, a member that is not held (nested, in `groups`, selected out, fewer than two) and an id `focus:block` in the graph are refused by name. Measured: [results](../benchmarks/results/focus-block-20261216.md). |
| `importOrder` | list of node ids | `[]` (omitted) | provisional (#919): on an import with a `limit` below the node count, the view keeps the first `limit` distinct ids of the list (the host's order, best first) instead of the engine's most connected neighbourhoods; when the list is shorter, the engine's selection fills the rest by id. Ancestors of the chosen nodes come along, as for any selection. A node that `hidden` hides (by id or by kind) is passed over and does not count against the `limit`; a container in the list is one node (its members are not implied). The list is applied to views of a shared source and to a sealed build as to an import. An id that is no node of the graph is refused by name (a sealed build: at the seal, against the whole graph, and the build stays open), and so is a list with a view that abstracts (`groups`, `levelOfDetail`, lifted edges) under a limit below the node count. A request input: never written to the snapshot. Without the list the import is byte-identical. |
| `nodeSpacing` | number ≥ 0 | 24 (omitted) | provisional: the base gap between neighbours of a rank, across the flow; label room and the clearance minimum are added as before. The ELK adapter maps `elk.spacing.nodeNode` to it. 16 measured: 10 % less area, fewer crossings, a few more bends on the layered views in one direction, but lines through nodes on views with mixed directions or organic areas (see *Spacing and area* below), so the default stays 24. |
| `layerSpacing` | number ≥ 0 | 64 (omitted) | provisional: the base gap between ranks, along the flow; label room, the clearance minimum and channel widening are added as before. The ELK adapter maps `elk.spacing.nodeNodeBetweenLayers` to it. With `channelsByDemand` (the default) the channels take what their tracks need, and this gap mostly sets the positions the lanes are planned on: smaller values save little area and cost bends (see *Spacing and area* below). |
| `isolatedGrid` | bool | `false` (omitted) | provisional: the children of a layered area without an edge to another child (a file of unrelated functions) stand in a grid of their own ranks after the connected children, instead of all in the first rank (one long column). The grid takes about √(k·pitch) ranks for k children (`pitch`: the gap of two neighbours over that of two ranks), so it comes out about square; the connected children are placed exactly as without them. The cluster overview's structured clusters use it. See [results](../benchmarks/results/isolated-grid-20261111.md). |
| `isolatedGridFrom` | integer | unset (omitted) | provisional: `isolatedGrid` only in the areas with at least this many children that no edge joins to a sibling (a container opened with hundreds of unlinked members stands as one long column otherwise); the other areas are laid out as by default. At 50, every dataset of the benchmark set keeps its metrics; at 20, `layerweave-code` changes (fewer crossings and bends, less area). |
| `singlePassReversed` | bool | `true` (omitted; written `false` when off) | on by default since S1-4 (ADR 0020, S1-0 and S1-0b): a graph whose areas all flow right to left (`rl`) or bottom to top (`bt`) is laid out with the positive flow, where single pass runs, and mirrored area by area (a container keeps its header at its top); logical edge direction is kept, the drawing equals the mirror of `lr` / `tb`. Not for graphs with pins, label places, explicit ports or buses (those keep the earlier pipeline). Measured: [reversed-flows-20261114.md](../benchmarks/results/reversed-flows-20261114.md). |
| `straightDetours` | bool | `true` (omitted; written `false` when off) | on by default since S1-4 (ADR 0020, S1-1b): a straight edge (organic, radial or straight routing) that would pass through a node it does not end at is drawn around it, on its orthogonal route pulled taut around the nodes it does not lie in; edges with a free line stay one segment, the placement does not change, and the `straight-through-node` findings follow the drawn routes. Measured: [straight-detours-20261114.md](../benchmarks/results/straight-detours-20261114.md). |
| `regionPorts` | bool | `true` (omitted; written `false` when off) | on by default since S1-4 (ADR 0020, S1-2): an edge that leaves a region of another strategy (organic, tree, radial) in a layered parent is routed by the parent to a port on the region's border on the side its flow uses, and drawn inside the region from that port to its node (straight, or axis-parallel in a tree, around the region's nodes where needed). Two layouts (automatic ports, ports at the nodes' places in their order) and the better by the published key, so about twice the time; the parent's order sees a region at its ports and keeps that order. Not for graphs with buses or explicit edge ports. Measured: [region-ports-20261114.md](../benchmarks/results/region-ports-20261114.md). |
| `regionChildPorts` | bool | `false` (omitted) | experimental (ADR 0020, S1-3): a container with a fixed flow inside an organic or radial area gets border nodes in its own flow (on the side that faces the other end in the area's abstract placement); its edges to the outside run inside it along its ranks and leave it there, and the area draws them on straight or around the container's corner. Keeps the border contract; more bends (about sevenfold on the measured graphs). Measured: [region-child-ports-20261114.md](../benchmarks/results/region-child-ports-20261114.md). |
| `channelsByDemand` | bool | `true` (omitted; written `false` when off) | on by default (single pass): every channel between two ranks is as wide as its tracks need (at least the margin on both sides and a track) instead of at least the layer gap; the order and the places across the flow are chosen on the layer gap as before; only in areas with a fixed flow along their parent's axis below fixed flows. On the 15 layered views the same crossings and bends with 3 to 17 % less area; on every dataset no change in lines through nodes, crossings or bends. Measured: [channels-by-demand-20261114.md](../benchmarks/results/channels-by-demand-20261114.md). |
| `nestedEdgesByDetour` | bool | `true` (omitted; written `false` when off) | on by default: with `straightDetours`, a repair of an organic area that cannot clear every straight line within a bounded budget clears the lines between children of organic areas first and those into its containers within a bounded budget of their own; their detours draw what remains around the nodes in its way. A repair that finishes within the bounded budget is as without the option. 31 of 32 datasets identical; mixed-large: valid geometry, import 7× and refinement 6× faster, 42 % of the area, more crossings and bends. Measured: [nested-edges-by-detour-20261114.md](../benchmarks/results/nested-edges-by-detour-20261114.md). |
| `directionsFirst` | bool | `false` (omitted) | experimental: free directions (`auto`) are laid out with their orientations fixed under single pass — every free area left to right, and every free area top to bottom — and the drawing with the best published key wins, so single pass builds the edges instead of delegating them and the result is never worse than left to right by that key; the snapshot keeps the free directions and `areaOrientations`. About twice the layout time of a fixed direction. Measured: [free-directions-20261113.md](../benchmarks/results/free-directions-20261113.md). |
| `packComponents` | `{aspect?}` | unset (omitted) | experimental: the weakly connected components of a layered container's children (a lone child is one) keep their own ranks and are packed in rank space towards `aspect` (width over height on the drawing, default 1): components stand across the flow in columns of rank ranges, the deepest first, so the arrangement, ordering and routing stay one layered drawing. Replaces `isolatedGrid` where both are set. Fewer than two components: unchanged. Measured on synthetic shapes: [pack-components-20261113.md](../benchmarks/results/pack-components-20261113.md). |
| `communities` | integer ≥ 0 | `0` (omitted) | provisional: containers with more children than this (the root included) are divided into communities of their children (the cluster overview's Louvain), shown as containers of kind `community` named after their best connected member, collapsed at first and opened with `toggle`. View only: `sourceGraph` is unchanged. See [results](../benchmarks/results/structured-communities-20261111.md). |
| `communityHubs` | `{minLinks?, nodes?}` | empty (omitted) | provisional: children that `communities` leaves out of Louvain, so that one hub does not pull its container into one community named after it: those with at least `minLinks` links in their container (by edge weight) and those named in `nodes`. A hub stays a direct child of its container, shown as itself. The overview takes the same value as option `hubs`. Ids the graph lacks are ignored. |
| `communityAlgorithm` | `louvain`, `leiden` | `louvain` (omitted) | provisional (#237, ADR 0018 addendum of 2026-11-28): the algorithm `communities` finds them with. Leiden (Traag, Waltman and van Eck 2019, greedy refinement, deterministic) guarantees connected communities; Louvain may leave a community whose parts no link joins. The overview takes the same option. See [results](../benchmarks/results/communities-20261128.md). |
| `communityResolution` | number > 0 | 1 (omitted) | provisional (#237): the resolution γ of the modularity both algorithms optimise; larger gives smaller communities. Another value is refused when the view is structured. The overview takes the same option. |
| `canonicalOrder` | bool | false (omitted) | provisional (#906), overview only: the engine orders the graph's nodes and edges by id before it makes the overview, so the same graph and start give the same overview whatever the session's history (a source patched from an earlier graph, or opened at this one). Without it the overview follows the lists' order, which a patch changes. Costs one copy and sort of the graph per lens; layout and import answers do not read it. |
| `communityLinks` | integer | unset (omitted) | provisional (#469): the most links (pairs of members, as opening a cluster would draw them) a cluster of `communities` may hold; a cluster with more is divided again into communities nested in it, recursively, until each holds at most that many or Louvain finds no community of 8 members. Set by the engine from `levelOfDetail.edges` (`edgesBindCommunities`) or from the routes the target allows (`detail: auto`) when its search chooses the division, and kept in the snapshot's options (with `auto` also in `detailChosen.communityLinks`, so a re-import decides again), so that the structure is derived again the same; you can also set it. It is written only where the search derives the division (no `communities` of your own: a division you chose stays flat unless you set `communityLinks` yourself) and is part of the stored choice like `communities`: a re-import with the snapshot's options keeps it (with `edgesBindCommunities` even under another `edges`; clear `communities` and `communityLinks` to derive both again), and with `auto` it is taken back with `detailChosen`. A link is one pair of distinct members, once for both directions and however many edges it stands for, as the budget counts routes; self-loops do not count; when the work budget does not fit the nesting the clusters of Louvain stay; members directly in a mid-level cluster are not divided, and nesting stops at 8 levels or when a division makes no smaller cluster. It reads only the cluster's own members and links, so it is the same for every threshold the search tries. Unset: clusters are not divided again. A 1M source (`synthetic:1000000`) gives 301 boxes and 1,037 routes with `auto` instead of 5 and 10 ([results](../benchmarks/results/dense-clusters-20261206.md)). |
| `groups` | map node → path of names | empty (omitted) | provisional: groups the data or its domain gives (`["Billing", "Invoices"]` inside the node's container), shown as containers of kind `group`, nested along the path, collapsed at first; Louvain (`communities`) divides only what is still large. View only; ids the graph lacks are ignored. A host can compute them once with the `communities` operation (`arqlet::community_groups`, npm `communityGroups`): it answers the view's groups and communities in this form, so a view given them needs no Louvain. |
| `levelOfDetail` | `{depth?, kinds?, nodes?, edges?, edgesBindCommunities?, detail?, detailTargetMs?, detailSecondGate?, detailChosen?}` | unset (omitted) | provisional (named `initialCollapse` before engine 0.4, which is now refused): the containers an import shows collapsed: at `depth` or deeper (0: all; the top level is 0) and of the `kinds` listed. Unset: none, except added groups and communities. With it, edges between collapsed containers are drawn by one weighted route per pair, and an import's `limit` counts what the first view shows (a collapsed container once, with all it holds; a container an edge reaches comes whole and collapsed). Budget (`nodes`, `edges`, provisional, layered view only): every container starts collapsed and is opened level by level, the outermost first, while the first view stays within `nodes` (leaves and collapsed containers; open frames do not count) and `edges` (as drawn: one per pair of collapsed ends, none inside one); those `depth` and `kinds` name stay collapsed. When the top level alone exceeds a budget, nothing opens. With `nodes` and no `communities`, `communities` is set to `nodes`, so a container with more children than the budget (a flat graph) is divided. `edgesBindCommunities` (bool, provisional, #460, off and omitted by default; needs `edges`, ignored with `communities` of your own): makes `edges` bind a flat level too. If the first view still draws more edges than `edges` (the top level alone is over it, so nothing opens), the level is divided into communities: thresholds from `nodes` (or just under the widest container) halved down to 2 are tried in that order, the first whose view fits is kept, else the one with the fewest drawn edges (the larger threshold among equals), which can be threshold 2, the finest division, with the view still over `edges`, or no division at all. Each candidate is prepared as the import would prepare it (selection within `limit`, the selection's own partition, the first view), so the edges counted are those the view draws; a candidate that divides like the one before is skipped, and the chosen candidate's view is the import's own. The snapshot keeps the threshold in `communities`; a choice of no division is stored as the size of the widest container (a threshold that divides nothing yet), so an import of a changed graph with the snapshot's options does not search again, and a local patch declines there as for every view with `communities`. A cluster too dense to open within `edges` (its links alone exceed it) is divided again into nested communities (`communityLinks`, #469), recursively, so the first view of a 1M source is 301 to 879 boxes instead of 5 ([results](../benchmarks/results/dense-clusters-20261206.md); before: [results](../benchmarks/results/detail-1m-20261206.md)). Edges between communities are drawn once per pair with their weights, inside one they are counted in its box, so none is dropped. Measured on `synthetic:100000` with `{nodes 1000, edges 3000}`: 432 boxes and 17,682 routes in 51 s become 559 boxes and 3,000 routes in 0.61 s ([results](../benchmarks/results/edges-budget-20261206.md)). See [results](../benchmarks/results/first-view-budget-20261118.md). `detail` (`"auto"` or `"full"`, provisional, #460 step 2, off and omitted by default; layered view only) is the detail tier. Before the layout the engine estimates its cost from what it knows then, the boxes B and routes R of the candidate view: **T̂ = 21 µs · B + 0.84 µs · R^1.81** (integer microseconds, `libm` power through `PortableMath`, no clock, identical natively and in WASM; `arqlet_model::detail::estimate_us`). It is the time of a reference host (Apple M3, release, one thread, idle or lightly loaded), not of the machine at hand: a slower host sets a smaller `detailTargetMs`. Fitted on the idle round of 2026-12-06 ([results](../benchmarks/results/idle-round-20261206.md), block C; until then 30 µs and 1 µs, fitted on 71 views under load, [results](../benchmarks/results/detail-tiers-20261206.md)): on the 13 dense points (2,592 boxes with 500 to 21,902 routes, 498 to 4,986 boxes with 1,245 to 43,671 routes) 0.69 to 1.35 times the measured time (rms of ln 0.198), on the box-only series 0.93 to 1.62, on structured (code-index) views 2.9 to 9, so it errs on the safe side there and under-predicts a dense view by up to 31 % (the lowest point is 4,986 boxes with 43,671 routes, 0.69). `auto`: the engine coarsens the first view until T̂ is within `detailTargetMs` (default 250, the interactive tier): unset `nodes` and `edges` budgets are the ones the target allows, then the search of `edgesBindCommunities` divides the level (thresholds of `communities` from just under the widest container, halved down to 2; the first view whose T̂ fits is kept, else the cheapest), then, only where no division fits, `hubRefs` is set to the largest threshold that fits, so that the edges of the hubs are drawn as named stubs (`hubRefs` of the snapshot). Nothing is dropped: aggregated routes carry weights, edges inside a community are counted in its box, stubs are listed. `edgesBindCommunities` is not used with `auto`; `communities` of your own are kept (only budgets and hub references then). `full`: no coarsening beyond the other options; the report carries T̂. With either, `snapshot.detail` reports the first view: `{tier, estimateMs, targetMs, withinTarget, boxes, drawnRoutes, sourceEdges, communities, hubRefs, simplified, warning?, warnSlowMs: 5000, warnMinutesMs: 60000}`, so that a UI can say "3,000 of 21,902 edges drawn" and offer full detail; `warning` is `slow` from T̂ of 5 s and `minutes` from 60 s (the constants are in the report and as `arqlet_model::detail::WARN_SLOW_MS` and `WARN_MINUTES_MS`). `simplified` is true only for what the tier itself added: communities it chose, `hubRefs` it set, and, when it derived the budgets (no `nodes` and no `edges` of your own), containers it collapsed that no `depth` or `kinds` of yours names; parallel edges merged into one route, your own `communities`, `hubRefs`, `depth` and `kinds` do not count. `sourceEdges` counts the edges of the imported selection: with a `limit` below the node count it is the selection's, and `sourceBounded` of the snapshot says it is smaller than the graph. `detailTargetMs` is capped at 10^12 ms (`MAX_TARGET_US`) for the search; the report echoes what you gave. `detailSecondGate` (itself provisional, as is its estimate; `"warn"` or `"simplify"`, #481 step 3 of #460, off and omitted by default; needs `detail`; a first layout only, so a toggle or a patch does not ask it): a second estimate after the ordering, before the plan and the channel growth, from what is known by then: **T = 2.8 µs · X + 0.37 ms · B**, X the crossings of the order (the bilayer crossings of every layered area's plan, long-edge dummies included) and B the boxes of the view (`arqlet_model::detail::second_estimate_us`: integer microseconds from the two counts, no clock, the same natively and in WASM and for any thread count). The constants are those of the dense-view fit of 2026-12-05 and are **provisional and not calibrated**: an idle-machine calibration for native and WASM is open, and the box term, fitted where it absorbed crossing cost, probably over-estimates flat views with many boxes and no crossings ([results](../benchmarks/results/second-gate-20261210.md): 800 boxes, no crossing: 169 ms first, 296 ms second). Over `detailTargetMs`: `warn` lays the view out as it is and reports `detail.second` (`{crossings, boxes, estimateMs, firstEstimateMs, underPredicted, action: "within" | "warned" | "simplified", stoppedEstimateMs?, stoppedCrossings?}`) and a `layoutDiagnostics` note; `simplify`, with the tier `auto`, stops the layout there and prepares the view again once with the target tightened by the ratio the first estimate was under (`target · first / second`, below the target), then lays that out (the second try only warns): `action` is `simplified` when its second estimate fits your target, `warned` when it does not, and `stopped*` say what the first try found. With the tier `full` it only warns, without a tier it is ignored. The snapshot's options keep your target and gate, not the tightened ones. Off, nothing changes: the default results and the 15 default fingerprints are identical. Your own `hubRefs` count in the cost (their stubs are not routes). The snapshot's options keep your budgets, not the ones the tier derived, and record the tier's `communities` and `hubRefs` in `levelOfDetail.detailChosen`: an import with those options (a re-import, a restore, another view of the same source) takes the tier's values back and decides again with the target it finds, so a changed `detailTargetMs` is honoured; an edit keeps the stored choice and the first view's report, and a graph that grows by edits can end with `withinTarget: false` until the next import. A session's answer to `import` carries the report as `detail` (it has no snapshot). A view that does not abstract (none with `levelOfDetail` set) would get the report without a search. A patch in a view with `auto` lays out in full with the stored division (`localPatch` declines). |
| `liftEdges` | bool or `"auto"` | `false` (omitted) | provisional: an edge whose ends are not siblings is drawn between the outermost containers its ends differ in, and the edges of one pair of containers as one route with their weights in both directions (as between collapsed containers); edges between siblings and between a container and its own content stay. A first budget counts the edges lifted. On synthetic-20k: no line–node hits instead of 10 000 and more, crossings from millions to about 34 000, import 1 to 2 s instead of 7 to 13 s. See [results](../benchmarks/results/lift-edges-20261118.md). |
| `liftEdgesFrom` | number | `1000` (omitted) | provisional (ADR 0037): the threshold of `liftEdges: "auto"`: the import lifts the edges when at least this many edges of the source graph join nodes with different parents, and draws them individually below; the snapshot then stores `true` or `false`. `"auto"` depends on the graph and the options only, never on zoom or viewport; explicit `true` and `false` keep their meaning. Not the default (unset: lifted when the view starts abstract). Measured: [results](../benchmarks/results/local-toggle-default-20261204.md). |
| `hidden` | `{nodeKinds?, nodes?, edgeKinds?, compact?, dropOrphans?}` | empty (omitted) | provisional view state, set by `filter`: what the view hides (a node with everything below it); the layout keeps its room, so the rest keeps its place, and a route for collapsed content counts only the edges still shown; `compact: true` lays the view out without them instead (the rest closes up); `dropOrphans: true` (#709) also hides the nodes that had an edge and lost their last visible one through the hide. |
| `partial` | map container → shown children | empty (omitted) | provisional view state, set by `reveal`: the container shows the children listed; the others wait in a collapsed container `rest:<id>` of kind `rest` (`+N more`), which a `toggle` dissolves. |
| `portSides` | bool | `false` (omitted) | provisional, single pass: an edge end whose explicit port lies across the flow or on the side against it is constructed through a lead around its node instead of the fallback router; the placement aligns the other end with the lead's lane and widens gaps for the leads, and the channel planning keeps its bends a track from them. The ELK adapter turns it on for graphs with explicit ports. See [results](../benchmarks/results/elk-port-sides-20261108.md). |
| `routeSearchWindow` | bool | `false` (omitted) | provisional: a constructed layered route searches the lanes across the flow only near its ends (as far across as the edge reaches along the flow, at least 16 tracks), and over the whole width only when it finds no way there; a search over the whole width is quadratic in the boxes across the drawing. Same metrics on the benchmark datasets, half the import time on large views of synthetic-20k. See [results](../benchmarks/results/route-search-window-20261118.md). |
| `objectives` | priority list | node overlaps, lines through nodes, overlapping lines, border hugging (margin 12), crossings, bends, `cost` (length) last | lexicographic order of quality criteria |
| `bundling` | `none`, `complete` | `none` | edges with the same source and target share one drawn route |
| `hybridBy` | `compact`, `endToEnd` | `compact` | criterion of the Hybrid direction |
| `nodeSizes` | measured leaf sizes | empty | sizes reported by the visualization (default 180 × 54) |
| `vpscOverlapRemoval` | bool | `false` | experimental; replace organic box separation with minimum-displacement constraints and add a constraint pre-pass to geometry repair |
| `nodeEdgeRepulsion` | bool | `false` | experimental; after organic stress, move free nodes off projected edge chords found by the spatial broad phase, with a bounded step. Repair stays authoritative. |
| `organicGap` | number | 24 (omitted) | provisional (#156): the gap between two boxes of an organic area. The router needs its clearance on both sides of a route and a stub at a port, so a wider gap lets a route leave a node that faces a neighbour instead of crossing it. On generated bus views with containers (`bus-mesh.mjs`) 36 or 48 left far fewer routes through boxes and often took much less time, at more area (up to 2.5 times the width); the effect varies with the view, so the default stays 24. Measured: [organic-gap-20261123.md](../benchmarks/results/organic-gap-20261123.md). |
| `trunks` | `"off"` \| `"sourcePort"` | `"off"` (omitted) | provisional (#770): the edges that leave one source port are drawn as one net, a trunk from the port with branches and junction points, as a block diagram draws a line to several inputs. A net is the edges of one source that name the same explicit source port (`edgePorts[].sourcePort`), or, among the edges that name none, all edges of one source (the node's implicit output), each from two edges up; edges in an explicit bus (`buses[].edges`, which stay as they are), self-loops and edges without a target stay out. Drawn by `bus::draw_buses` on the orthogonal routes of the areas routed `orthogonal`, `roundedOrthogonal` or by default, so placement and routing are unchanged; an edge whose shared way would enter a node or share a line with an edge outside the net keeps its own route, reported in the `Bus ...` diagnostics. Every edge keeps its own route in `routes` (a path along the tree, in the logical direction). The scene adds `nets` (per net: `id` `net:<source>[:<port>]`, `source`, `port`, the `trunk`, the `branches` with the edges on each, the `junctions` as coordinates, and for each edge the indices of its branches) and lists the junctions also in `junctions`; `@arqlet/viewer`'s SVG renderer draws the trunk and every branch once and the junctions as dots (a net whose edges differ in look is drawn per edge). Not in the scene columns (`nets` is JSON only) and not for rounded corners (a net of rounded routes carries no `nets` entry). Measured on the ten frozen inputs ([nets-20261214.md](../benchmarks/results/nets-20261214.md)): no line-node hit, ink (shared lines once) 4.6 % less, crossings 2299 to 2282 and bends 2787 to 2725 in sum, but crossings up on four views and bends up on one, so it stays opt-in; not free: import 1.0 to 1.5 times as long on the ten inputs (4 to 59 ms) and 1.7 times on a random graph of 1500 nodes and 4435 edges (1.9 s to 3.2 s, 1001 nets; release build, Apple M3, loaded machine, [timings](../benchmarks/results/nets-20261214.md)); a toggle or patch with the option takes the full layout; the default output is unchanged. |
| `sparseRepairGrid` | bool | `false` (omitted) | provisional (#203), default router: when the grid of the whole view is over the repair search's bound of 120 000 cells, first search a sparse grid of the whole view (a line only in the gaps between box edges that offer a way no neighbouring gap offers; 24 units per bend; at most 480 000 cells), then the windows as before. It holds a way whenever the boxes leave one (channels of no width between touching boxes apart). On generated views with containers and bus meshes: far fewer routes through boxes, fewer crossings, bends and shared lines in sum, longer routes; per view shared lines and crossings can rise, and a view that now gets the layout's second routing pass imports several times slower (up to 13.7). Views within the bound are drawn as without it; bus taps are not routed by it. Since #203 (second round): a route with no other way runs along the edge that two touching boxes share (a channel of no width, only after the first search found none), and a port closer to a neighbour's clearance than 3 units gets a stub shorter than the gap or none; on the generated views the router's routes through boxes fall to the count in the results file, with more shared lines where such channels are used. Measured: [router-sparse-grid-20261126.md](../benchmarks/results/router-sparse-grid-20261126.md), [sparse-repair-grid-20261215.md](../benchmarks/results/sparse-repair-grid-20261215.md). |
| `incrementalPatch` | bool | `false` (omitted) | provisional (#257, ADR 0029 B): a `patch` into a view that does not abstract keeps the places of what the patch does not touch, places new nodes inside the container they go to (next to the siblings they link to, else in a free slot of its content, else below it), lets grown containers push the siblings right of and below them (`push_grown`), routes the new edges and the routes whose two ends moved apart, and routes again only new routes that share a segment or are in conflict. Full layout (today's patch) when more than 20 % of the nodes or of the edges change, when the containers it changes hold more than half of the view, when a node changes parent or shape, when it adds a container with content, when a layered area (the root included) would be placed again, or when the local result runs more routes or bus taps through nodes than the drawing before or overlaps boxes. The snapshot's `layoutDiagnostics` says `incrementalPatch: local` or `incrementalPatch: full layout: REASON`. Measured: [incremental-patch-20261128.md](../benchmarks/results/incremental-patch-20261128.md); the issue's gate (line-node hits not above a fresh import, time at most a third of it) is not met on every view. Read by the `patch` operation only; `add` and other edits ignore it. On organic bus meshes a small patch has more line-node hits than today's patch (a fresh import there). |
| `stableOrder` | bool | `false` (omitted) | provisional (#257, ADR 0035): a layout that continues an earlier drawing with every node placed again (the `patch` operation's layout) starts every area from the earlier orders as they are (new elements after their predecessors), runs the hierarchical order of all areas from them, and lets the other runs (reversed, shuffled) take over only when they draw 2 % fewer crossings. The order of what the patch does not touch then stays; an import's restarts otherwise re-draw the order of every area when one wins by a hair. Only where all areas of the earlier drawing flow along one axis; an import is not affected, and without the option nothing changes (the 15 default fingerprints are identical). Measured: [stable-order-20261203.md](../benchmarks/results/stable-order-20261203.md); on small mixed views a patch can draw more crossings than an import. |
| `fixedBlocks` | bool | `false` (omitted) | provisional (#257, ADR 0035 step 3): with `stableOrder`, a patch into a view whose earlier drawing was laid out with this option keeps the containers the patch does not touch (no changed node or edge inside, none of their edges changed) as blocks: their placement is taken over from the earlier snapshot, and only the touched containers and the root are placed again (routing still covers the whole view). The snapshot then carries `placementBoxes` and `placementPlans` (the placement before the channels were grown). Falls back to the whole placement when more than half of the containers are touched, when the options or the graph differ beyond nodes and edges, or when the result has more geometry issues or line-node hits than the drawing before or more than 2 % above its crossings or bends (the patch says so in `layoutDiagnostics`). Without `stableOrder` it does nothing. Measured: [fixed-blocks-20261203.md](../benchmarks/results/fixed-blocks-20261203.md). |
| `separateContainers` | bool | `false` (omitted) | provisional spike ([ADR 0038](adr/0038-separate-containers.md)): an import lays out every container on its own, bottom-up. An edge across a container border gets its own port on the border; a container is laid out from its children with the far ends of those edges outside it (the layout places the border ports, in the order of a cheap plan), cut at the border; the level above places it as a block of fixed size with explicit ports and routes port to port. The containers of one level are independent jobs (`parallel_map` natively, serial on WASM); the drawing is identical for any thread count. Falls back to the whole layout, with a line in `layoutDiagnostics`, for mixed axes or free directions, strategies other than layered, buses, pins, order hints, explicit ports, rows, labels, bundling, lifted edges, memberships, and edges at containers; a patch is laid out as a whole. Measured: [separate-containers-20261203.md](../benchmarks/results/separate-containers-20261203.md). |
| `localToggle` | bool | `false` (omitted) | provisional (ADR 0037): `toggle` in a view that lifts its edges (`levelOfDetail`, `communities`) continues the earlier drawing instead of laying the view out again: the opened container is laid out as a new area, the areas above it grow and push their neighbours (`pushGrown`; a closed container lets them close up again, the inverse push, when that overlaps nothing), the routes of the unchanged edges are carried along by the same push (a map of the plane that keeps orthogonal routes orthogonal and every crossing), and only the routes at the container and those the push cut are built again. Ports of boxes that kept their size and edges are the earlier ports, moved with the box. Falls back to the full layout (the `toggle` says so in `layoutDiagnostics`: `Local toggle declined: ...`) with pins, bundles, buses, hubs, straight edges, explicit ports, an edge between containers (no `liftEdges`), an area without a layered plan, or more than a quarter of the routes to repair. Straightness at container borders is not a target. Omitted when off. |
| `crossingEdges` | `lifted` \| `individual` \| `bundled` \| `auto` | unset (omitted) | provisional ([ADR 0038](adr/0038-separate-containers.md), round 3): how edges between nodes of different containers are drawn. `lifted`: as `liftEdges` (one aggregated edge per pair of the outermost differing containers). `individual`: every edge on its own at every level. `bundled`: with `separateContainers`, one trunk per pair of containers at the level where the ends part, and inside each container every edge from a shared border port of its bundle (through a junction node) to its own node; the whole edge is inner piece, trunk, inner piece, in logical direction. `auto`: `bundled` for a pair with at least `bundleFrom` edges, `individual` below (a number of the graph and the view state, never of the zoom). `bundled` and `auto` act only in `separateContainers` layouts (elsewhere every edge is drawn on its own). When set it replaces `liftEdges` and the default of views that start abstract. With `separateContainers` and `localToggle` a toggle lays out again only the containers whose input changed (the others come from `Snapshot.separate_cache`, never serialized; a loaded snapshot lays the view out whole). |
| `carryToggle` | bool | `false` (omitted) | provisional ([ADR 0038](adr/0038-separate-containers.md), round 4): with `separateContainers`, `localToggle` and `crossingEdges` `bundled` or `auto`, a `toggle` carries a container whose edges and ports are those of the earlier layout and in which only one child changed its size (the containers above the toggled one) instead of laying it out again: the boxes right of and below the child move on by its growth (a smaller child lets them close up when nothing overlaps and no route folds, else it leaves its room), the routes follow by the same map of the plane as in `localToggle`, and the ends at the child are attached to its new ports. The container is laid out when a route would run through a box, an end does not meet its port, or more than one child changed. The drawing is then not the one a layout of the new view draws (its quality is gated, not its bytes); the toggle's diagnostic says how many containers were laid out, taken over and carried. Omitted when off. |
| `bundleFrom` | number | 4 (omitted) | provisional: the number of edges of a pair of containers from which `crossingEdges: auto` bundles them. |
| `localToggleStrict` | bool | `false` (omitted) | provisional (ADR 0037, gate G4): with `localToggle`, a toggle is also declined when the whole published metric of its result has more route pairs sharing a line segment than the drawing before. A local toggle already checks the areas it moved and builds shared routes again (or declines), so this is a safety check over the whole drawing that should rarely fire; it costs the metric over all routes ([results](../benchmarks/results/local-toggle-default-20261204.md)). `localToggle` is not attempted in a view below `liftEdgesFrom` edges between non-siblings (the toggle is the full layout). |
| `localToggleWiden` | bool | `false` (omitted) | provisional (ADR 0037): with `localToggle`, routes the router left running through a box of their area are built again from the plans' sections around the other routes (at most 12 of them), and when some still run through a box the channels around them are widened inside their areas (the boxes beyond a gap move on by a track for every failing route, the areas above grow like for an opened container) and the toggle is tried again, up to three times; declines stay declines (the full layout). Needs `localToggle`; the default path does not change. Costs a second to minutes in large views for the toggles it saves ([results](../benchmarks/results/local-toggle-default-20261204.md)). |
| `localToggleAuto` | bool | `true` (omitted); `false` is serialized and opts out | provisional, **on by default since 2026-12-06** ([ADR 0037](adr/0037-local-toggle-default.md), accepted; #440): a rule decides per toggle, before the attempt, whether to try the local path (`localToggle` with `localToggleWiden`): when the estimated full layout of the new view (the rule's own frozen copy of the estimate, 30 µs per box + R^1.81, so a recalibration of `detail` does not move it) lies between 200 ms and 2.2 s, in a view that lifts its edges with at least `liftEdgesFrom` of them between non-siblings. Below the window a full layout is cheap; above it (everything open at 3 700 routes and more) a decline costs about one more full layout and the chain gains little or loses. Where the rule says no the toggle is the full layout of today, byte for byte; where it says yes it is the output of `localToggle` + `localToggleWiden`. The snapshot keeps the options as asked. Skipped with `hubRefs`, `bundling` or `pins` (the local path declines there). Does nothing with `localToggle` set (that always tries) or `separateContainers`. Pure and deterministic (a function of the new view's counts), the same for any thread count and platform. Thresholds and measurements: [ADR 0037](adr/0037-local-toggle-default.md), "Sixth measurement". Acts on `toggle` and `reveal` only; an import is the same with either value. A snapshot without the field (stored before) gets `true`, so its toggles may now be local. |
| `localPatch` | bool | `false` (omitted) | provisional ([ADR 0040](adr/0040-local-patch-path.md), #431): `patch` (and `change`, `diff` with `apply`) in a view continues the earlier drawing. Step 1: a patch that only changes the `label` or `kind` of plain rectangular nodes (no filter, communities, groups or node budget in the view, no kind the view derives containers from) keeps boxes, routes and plans as they are (diagnostic `Local patch: no geometry change (properties only), the drawing is kept`); the revision and the layout version advance as for every accepted patch. Step 2: in a view that lifts its edges (`levelOfDetail`, `communities`) the patch compares the view it leaves with the one the drawing shows, names the touched areas and continues the drawing with the layout of `localToggle` (gates, work budget); a write the view does not show keeps the drawing (`Local patch: ...`); what it cannot continue says `Local patch declined: REASON` and is laid out as without the option. Step 3 (#431c): views with `communities` and the detail tier `levelOfDetail.detail: auto` continue too, when the patch leaves the community partition as it was (the partition of the patched source is derived for every patch; a community or group that appears or goes, or a node that moves between communities of one source container, declines with `the partition changed: ...`); the tier's report (`detail`) describes the first view and is kept as for every edit, and views whose tier set `hubRefs` decline (`pins, bundles, buses, hubs or straight edges`). A node that changes its source container (`changeNodes.parentId`) is a local patch: the area it left and the one it joined are laid out again (a closed container that gets content declines). The work budget of a patch is smaller than a toggle's: 20 million steps plus 50 000 per route of the touched areas, at most a quarter of the estimated layout cost of the view per attempt (`detail::estimate_us`, 100 steps per microsecond), at least 2 million (a retry after widening has a budget of its own). A patch that would create a hub (`hubRefs` set, no hub in the drawing) declines. New routes of a patch also keep the required clearance to the leaf boxes of their area. Separate from `incrementalPatch`; the default path does not change. |
| `sparseStress` | bool | `false` | experimental; organic stress uses graph neighbours and 50 pivots instead of the full distance matrix, and an area may hold up to 500 children (default bound 300). The repair stage still keeps an n² pair table. |
| `scalableStress` | bool | `false` | experimental; organic placement for large areas: pivot start, sparse stress with pivot terms weighted by their regions, terms for children two steps apart, then a force refinement (springs, Barnes–Hut repulsion, box collision, and in its second half a push of nodes off the edges that cross them). An area may hold up to 2000 children. The repair runs with the local scan budget, the conflicting routes are not routed again as a whole, and when every edge is straight-only no orthogonal routes are computed; remaining conflicts are reported. Takes precedence over `sparseStress`. Measured against d3-force and CoSE in `benchmarks/results/organic-scalable-20261109.md` and `organic-scalable-speed-20261109.md`. |
| `organicRepair` | bool | `true` (omitted; written `false` when off) | provisional (#722): the repair of organic areas, which moves boxes until no box overlaps another and no straight edge passes through a box. Off: the placement stands as drawn, and the overlaps and lines over nodes that remain are reported as geometry issues and counted by `metrics` (`lineNodeHits`), not resolved. With `scalableStress` the placement separates the boxes (0 overlaps on the five dense inputs measured; not guaranteed), so the pair `scalableStress` + `edgeRouting: "straight"` + `straightDetours: false` + `organicRepair: false` draws straight centre lines over nodes deliberately, at 1.0 to 5.1e9 instructions on the five dense inputs against 1.4 to 10.8e9 with the repair (`benchmarks/results/organic-722-cba-20261216.md`). Measured on all-organic views only; views that mix organic and layered areas are not covered. |
| `organicWarmStart` | bool | `false` (omitted) | provisional (#723): a layout that continues an earlier drawing (`patch`, a compacting `filter`) keeps the boxes of the children of an organic area that the earlier drawing had, as if pinned, and puts each new child next to the earlier boxes of its neighbours (golden-angle direction by index); no stress runs and the pivots do not seed again. Only the repair may move a kept box, to resolve a conflict. A fresh import is byte-identical (76 organic views). Views that are laid out from scratch on every edit (buses, abstraction, trunks) and areas that are not organic are not affected. Measured: `benchmarks/results/organic-warm-start-723-20261216.md`. |
| `organicFallback` | `none` \| `scalableStress` | `none` (omitted) | provisional (#722): a fresh organic layout whose repair used its whole scan budget (200,000 scans) is laid out again with `scalableStress`; the answer keeps `scalableStress` in its options and says `organicFallback: the repair used its whole budget; ...` in its layout diagnostics. The whole layout is made again (the budget is shared by the areas of a layout), so only for a view whose areas are all organic (the scalable stress also stops the whole-drawing re-routing of layered areas): a mixed view, or one over the scalable bound, keeps the answer without the option and says in its layout diagnostics why there was no fallback. Continuations (patch, toggle, refine) keep `scalableStress` and do not run it again. the first attempt gets a budget of 100,000 scans instead of 200,000 (the 71 views that stay within their repair used at most 83,540), so the fallback costs 0.56x to 0.66x the default's instructions on the five inputs where it fires. On the five of eight dense inputs where it fires it removes every geometry issue and line-node hit, at 2.9 to 26 times the area per node box (`benchmarks/results/organic-722-cba-20261216.md`); where the repair stays within its budget the answer is the one without the option. |
| `layoutWorkBudget` | integer | none (omitted) | provisional (#884; named apart from the `workBudget` of refine, estimate and overview requests, which bounds that operation's own work): a work budget for a layout in deterministic units, never wall time. Counted per phase, each in its own unit against the same number: the repair's scans, the steps of the channel router and of the layered constructor (`routing`) and, with `octilinearRefine`, the refinement's work units (built-in bound 40,000,000 per layout). The other placement code is not counted, and the layered pipeline's work only as far as the router and constructor steps show it (the default layered layout of a small view counts almost nothing). A layout that reaches the budget in a phase is refused, never answered with a partial drawing: `{"ok": false, "error": "layoutWorkBudget: reached in repair: N scans of M", "code": "workBudget", "phase": "repair", "work": N, "budget": M}` (phase `repair`, `placement` or `routing`; the repair may pass the budget by a few scans); the snapshot or session of the request is as it was, so the host can fall back early to a cheaper strategy. A budget the layout meets gives the answer of no budget (the options carry it). One budget per layout: the work of a failed single-pass attempt and of the layout after it, of the areas of an octilinear layout (in order) and, with `separateContainers`, of the containers (added per level in the order of the level, so any thread count refuses alike; a container is also bound by the whole budget on its own) count together; the work of the reference layout of `pinsInSinglePass` counts too. The sum over containers and the carry over a single-pass fallback are code paths without a counted-work test yet: the containers of `separateContainers` are layered, whose work is almost not counted, and no fixture of ours does counted work in a failed single-pass attempt. Honoured by every operation that lays a view out with these options (import, patch, toggle, reveal, configure, ...), also when the options of a snapshot carry it; not by `refine`, `estimate` and `elkLayout` (their own budgets), the local-toggle completion (it has its own budget and declines to a full layout, which is counted), the overview (its options refuse the name) or the lens render. On 200-node organic input the repair took 1634 of 1808 ms (placement 61), a refusal at budget 1000 came after 66 ms; on a 400-node octilinear input with `octilinearRefine` placement took most of 4.5 s (fast profile, loaded machine, one run). With `organicFallback` the refusal comes first. |
| `organicMethod` | `none` \| `reserved` \| `constructive` \| `auto` | `none` (omitted) | provisional (ADR 0056, `benchmarks/results/organic-hybrid-0056-20261217.md`): how a fresh organic area is placed (a continuation, a pinned area and a warm start use the default path). `constructive`: no simulation (pivot MDS, label-propagation communities, grid cells per community, straightened by moves and swaps of cells, community boxes packed by area; the connected components of an area are placed on their own and their rectangles packed on shelves, tallest first; a component with at least 1.5 links per node has channels twice the gap between its cells; the ports of an edge between two cells of one group take the sides that face along the grid: top and bottom for cells in the same or the next row, left and right for the same or the next column, the facing sides otherwise; the snapshot carries the cell of every such child as `organicGrids`, omitted when none; explicit ports and edge ports keep their sides; repair of 1,500 scans). `reserved`: the default stress, then sweeps that push boxes off straight edges (repair of 20,000 scans), a spike. `auto`: per organic area, `constructive` when the area has at least 100 children and either at least 1.5 links per child or at least one connected component per 10 children (distinct pairs, loops not counted; both thresholds fitted on the 76 requests of `benchmarks/results/organic-stress-default-722-20261216/mkall.mjs` and on nothing else, where the rule selects the five dense inputs and the three sparse imports with 34 to 161 components, and no other area; `benchmarks/results/organic-pack-bends-398-20261219.md`), else the default stress path unchanged with the default repair budget; the layout diagnostics say `organicMethod auto (final attempt): N organic areas placed constructively, M with the stress` (counted in the layout that is returned, not in abandoned attempts of `organicForces` or `organicFallback`). Not the default. |
| `sizeAwareStress` | bool | `false` | experimental; organic stress targets add both children's half-extents to the pair length. Measured on the organic ladder (25–200): larger areas, mixed routed crossings. Not recommended. |
| `octilinearRefine` | bool | `false` | provisional; only for the strategy `octilinear`: after the star placement a local search on its lattice moves stations and branches; the cost is compared in rank order (line–node hits, crossings and overlaps, links not octilinear, bends where a line passes a station with exactly two of its links, length), so links outside the spanning tree become octilinear and bends count before length. On the made-up city of the example *Metro map* placed as an octilinear star (the example itself is laid out layered; numbers from `tree::tests::the_octilinear_refinement_schematises_a_metro_map`): 1 skewed link, 3 crossings, 1 station on a link, 8 bends and 22 lattice steps before, 0, 0, 0, 3 and 24 after; a tree already straight (*Vehicle buses as metro lines*) stays as it is. Cost: a deterministic work budget per group stops the search part way on large or dense groups; groups above 400 nodes are left as placed; measured 0.10–0.24 s for 200–400 nodes on one line against 5.5–66 s without the budget (indicative, loaded Apple M3, `benchmarks/results/octilinear-refine-20261128.md`). It runs on every re-arrangement of the area (import, `configure`, the start of a move). |
| `octilinearAspect` | number | `0` (omitted; the built-in 1.5) | provisional; only for the strategy `octilinear` in an area of several connected groups: the groups are packed in shelves (rows) as wide as a drawing of this width to height would be (about, counted in lattice cells; a group wider than the row sets it), tallest group first; each group's drawing is only translated. Values are limited to 0.1 to 100. The first row is not wrapped when the groups fit one row. A local toggle is refused for a view that sets it (the drawing is re-arranged). Measurements: `benchmarks/results/octilinear-components-717-20261216.md`. |
| `directedRepair` | bool | `false` | experimental; organic repair tries overlap translations and perpendicular moves away from through-conflicts first, and runs the exhaustive search only when they do not improve the drawing |
| `incrementalClearanceWidening` | bool | `false` | experimental; re-layout only widened areas and re-route affected edges during clearance widening. This can change the candidate geometry; common validation and published-key selection still apply. |
| direction | `lr`, `tb`, `hybrid`, `shortest` | per graph | `shortest` picks, per area, the direction with the smallest endpoint-distance sum |

The preset files are benchmark and test inputs in `benchmarks/presets/` (Preview, Grid, Readable, Quality, Auto), not user presets; `presetState`/`applyPreset` are deprecated (#499), and the playground no longer offers presets: it starts from the engine defaults and takes a `configSet` through its Advanced (JSON) section; see `docs/config-sets.md`.
`LayoutOptions::default()` is the engine default and is not itself a preset. A preset applies its
`configSet` and names the snapshot with `configId`; any other option change clears the name.

### Provisional abstract-routing execution

Pass `{"abstractRouting":true}` as the `options` of `import` or `configure`.
The option travels in the snapshot through the existing native/WASM dispatch.
An unsupported request is an explicit error, not a silent legacy fallback; `singlePassAuto` is the opt-in for a reported fallback.
Current support: unflattened hierarchical placement with one positive flow axis
(`lr` or `tb`), default orthogonal routing and no bundling. Pins, fixed container
sizes, placement grids/search, extent bounds, view budgets, reversed/mixed axes,
explicit routing overrides, and tree/radial/organic areas are not supported.
Node-size feedback, explicit ports, labels, cycles, self-loops and parallel
edges remain supported.

The path resolves ports on placed geometry, plans demand, grows flow coordinates,
constructs chains with within-drawing coordination reuse, routes delegated edges
with the existing fallback, repairs strict track spacing, and finalizes a complete
snapshot. Grown plans and local boxes are handed off together. It does not first
compute and discard legacy routes. Layout diagnostics expose constructed/delegated
counts and unresolved strict spacing; refinement rejects abstract ordering candidates with
strict track conflicts as well as applying its usual geometry/clearance/key gates.
Initial imports report unresolved conflicts; they do not prove feasibility.
During completion, fixed-track repair reuses each route's segment projection
while checking other routes, refreshing it only after an accepted move. A
conflict-free repair returns unchanged routes after honoring cancellation. This
preserves outputs and does not change candidate or quality rules; the
[phase-2 comparison](../benchmarks/results/abstract-phase2-20261106.md) records
the single-sample timing limits and the still-open crossing-quality gap.

During coordinate placement, each local rank-channel's required tracks are
derived from the actual cross-axis port/lane positions and occupied spans;
non-overlapping spans can share a track. The placement widens the rank gap
from this geometric demand before route completion. This replaces the tested
ordinal slot-count estimate, which over-widened layouts without reducing
placement passes or improving crossings. The geometric count is specific to
the current placement, not a prediction independent of coordinates; final
physical checks and growth remain authoritative. The old ordinal trials are
documented as historical comparisons in the
[capacity-seeding results](../benchmarks/results/abstract-capacity-seeding-20261105.md)
and [exact-slot trial](../benchmarks/results/abstract-capacity-exact-slots-20261105.md).
The current one-sample integrated comparison is recorded in the
[geometry-aware capacity report](../benchmarks/results/abstract-capacity-geometry-aware-20261106.md);
it does not isolate a capacity-only speedup.
For abstract-enabled layered layouts, the backward-edge border correction
and hierarchical-order rebuild are combined into one placement rebuild. This
reduces root placement passes for the four frozen codegraph ordering
candidates from three to two, but changes abstract geometry and has mixed
crossing/bend results; the default path is unchanged, and no timing improvement
is claimed. See the [placement-reuse prototype](../benchmarks/results/abstract-phase1-20261106.md).
Abstract-routing snapshots report per-channel physical track demand, computed
width, post-placement/pre-completion availability, actual later gap shift, and
remaining shortfall/surplus diagnostics where physical realization has a
channel. Channels without a matching measurement are explicitly marked
`seed=unavailable`; the frozen-view audit found complete coverage after adding
records to reused region realizations. See the
[coverage audit](../benchmarks/results/abstract-capacity-diagnostics-audit-20261105.md).

All four configured ordering strategies, the routing-only strategy and global
rounds remain in the portfolio. Routing-only improvements and Optimize crossing
relief still use their existing algorithms and acceptance rules; not every routing call becomes an
abstract construction. The incumbent is retained under the shared key, but the
alternative ordering drawings are not identical to the default portfolio's
drawings. This is a strategy comparison, not an output-equivalent speedup.
Geometry/reuse contexts are local to each drawing, not a persistent or shared
cross-candidate cache. Cancellation is checked between phases and during fallback
and track repair; an interrupted drawing is never published.

For paired measurement, including a common incumbent, run:

```sh
cargo build --release --locked -p arqlet-runtime --bins --features benchmark-timings
node benchmarks/eval/abstract-pipeline.mjs --repeat 5 --out benchmarks/results/abstract-public-YYYYMMDD.jsonl
```

The harness replays the frozen views from the focused comparison and records
source/binary/input hashes, native import/core-refinement/Optimize clocks,
public two-process calls, full quality and actual abstract-pass/search counts.
`bench --pipeline-only 1` omits ancillary interaction probes (such as pins) and
marks their results as `null`; it does not skip candidates or routing rounds.

## Spacing and area (measured 2026-11-14)

The base gaps are options, so a host can trade area against crossings and bends for its own drawings. Measured with
`node benchmarks/eval/area-breakdown.mjs --options JSON` on the 15 layered datasets (the default's views, every area in the
view's default direction, bounded to 150 nodes), with `channelsByDemand` on (the default), in sum over the 15 views; elk-rs
(`@openedges/elk-layout`) on the same views for reference
([breakdown](../benchmarks/results/area-breakdown-20261114.md),
[channels by demand](../benchmarks/results/channels-by-demand-20261114.md)):

| options | lines through nodes | crossings | bends | area (millions) |
|---|---|---|---|---|
| default (`nodeSpacing` 24, `layerSpacing` 64) | 0 | 2730 | 3734 | 223.7 |
| `nodeSpacing` 16 | 0 | 2706 | 3740 | 200.7 (−10 %) |
| `nodeSpacing` 12 | 0 | 2706 | 3740 | 200.7 (a minimum holds below 16) |
| `layerSpacing` 40 | 0 | 2755 | 4144 (+11 %) | 219.9 (−2 %) |
| `layerSpacing` 32 | 0 | 2757 | 4146 (+11 %) | 218.5 (−2 %) |
| `layerSpacing` 32, `nodeSpacing` 16 | 1 | 2707 | 4152 (+11 %) | 196.0 (−12 %) |
| `channelsByDemand: false` | 0 | 2730 | 3734 | 234.1 (+5 %) |
| elk-rs (reference) | 0 | 4621 | 4078 | 146.5 |

Reading:

- **`nodeSpacing`** is the cheap lever on layered views in one direction: at 16 the area drops by a tenth at fewer crossings
  and six more bends in sum. On the default's own views of every dataset (32, per-container directions and organic areas
  included) it also draws lines through nodes (synthetic-2k 8, mixed-large 21, can-bus 1) and more bends on uml-class
  and workflow-dag, so it is not the default: a host whose drawings are layered in one direction can set it.
- **`layerSpacing`** below 64 does not pay since `channelsByDemand`: the channels take what their tracks need anyway, and
  the lanes are planned on the positions this gap gives, so a smaller gap lays border nodes off their ports' lines and
  costs a tenth more bends for 2 % of area.
- What remains of the gap to elk-rs (about 1.4 times its area at the default) is in the gaps within ranks (the minimum
  distances the block placement keeps for long-edge dummies, port leads and corridors between siblings), container margins
  (header 36, padding 12 per side, a rank of border nodes 36 per side) and channels wider than elk-rs' for the same
  tracks; crossings stay well below elk-rs' at every setting above.

## Measurements

`benchmarks/eval/grid.mjs` runs each variant on the same 15 views (up to 150 nodes) through the same
operations the browser uses. Metrics come from the shared harness; bundled members are not drawn and
are excluded. Raw results: `benchmarks/results/grid-*.jsonl`.

| variant | crossings | node hits | length | area | refine ms (total) | better crossings than default | zero-hit views |
|---|---|---|---|---|---|---|---|
| default | 378.6 | 3.4 | 64,801 | 3.81 M | 1,557 | — | 11/15 |
| fast (one ordering) | 388.3 | 3.3 | 66,230 | 3.81 M | 664 | 1/15 | 11/15 |
| no routing candidate | 378.6 | 3.4 | 64,801 | 3.81 M | 1,283 | 0/15 | 11/15 |
| bundling complete | 343.8 | 3.2 | 63,309 | 3.81 M | 1,551 | 3/15 | 11/15 |
| end-to-end as second-order | 378.6 | 3.4 | 64,802 | 3.81 M | 1,569 | 0/15 | 11/15 |
| direction lr (all views) | 370.9 | 3.8 | 71,054 | 4.19 M | 1,541 | 6/15 | 10/15 |
| direction tb (all views) | 381.6 | 3.4 | 56,212 | 3.94 M | 1,613 | 2/15 | 11/15 |
| direction hybrid (all views) | 382.5 | 3.3 | 56,145 | 3.71 M | 1,614 | 2/15 | 11/15 |
| direction shortest (all views) | 382.5 | 3.4 | 56,005 | 3.92 M | 1,610 | 1/15 | 11/15 |
| hybrid, end-to-end criterion | 382.5 | 3.4 | 56,005 | 3.92 M | 1,611 | 1/15 | 11/15 |

## What the numbers show

**Dominance (one option is better and not more expensive):** none found. Every change trades one
metric for another.

**Cost without measured benefit:**
- The routing-only candidate is never selected on these 15 views. Removing it keeps crossings and node
  hits identical and saves about 18% of refinement time.
- The end-to-end criterion as second-order objective changes nothing measurable: the earlier objectives
  already decide almost every comparison.

**Trade-offs that depend on intent (not dominance):**
- Fewer orderings are cheaper but worse on some views. "Fast" is 2.3× cheaper, costs 2.6% more crossings
  on average, and is clearly worse on the code graph (+94 crossings on `layerweave-code`). It is therefore
  a cheap preview, not a free switch.
- Directions trade crossings against edge length and area. LR has the fewest crossings (6 of 15 views
  better than the default). TB, hybrid and shortest give shorter edges and smaller areas. No direction
  is better on every criterion, so the choice belongs to the user.
- Bundling lowers the drawn crossings by design, because identical routes are drawn once. It is a visual
  change, not a better routing.

**Strategy search cost:** the four orderings are the only axis with a measurable quality effect that is
not intent-dependent. Searching across directions, objective orders and bundling would multiply
refinement time (roughly 4× for directions alone) for trade-offs that the user has to judge anyway.

## Decision needed

Two positions are possible. The measurements point towards the first, but the choice is yours.

1. **One default strategy (recommended by the data).** Four orderings, without the routing-only
   candidate. Direction, bundling, and objective order are explicit user options with the defaults
   above. "Fast" stays as an explicit cheaper choice for interactive preview. No automatic search across
   directions or objective orders.
2. **Optimize against all combinations.** Evaluate directions and bundling per view and keep the best
   result under the objective order. This is roughly four times more expensive for refinement, and it
   needs an explicit rule for which trade-off wins, because the measurements show no single winner.

Open questions to settle with the measurements:
- Is the routing-only candidate needed for inputs that the 15 views do not cover (dense multi-container
  graphs, the 100K target)? If not, drop it from the default.
- Should "best" exist at all, or should the default be the only named strategy?

## Limits of this analysis

- 15 views up to 150 nodes, one machine, one build. The 100K target is not covered.
- Crossings and hits are the harness metrics, not a human judgement of readability.
- Direction variants override the view's default direction; containers with explicit directions keep
  them, so "direction lr (all views)" changes only views whose default was different.
- Bundling changes what is drawn. Its crossing reduction is a visual effect, not a routing improvement.

## Measured edge and port labels

`options.edgeLabels` maps edge IDs to `{text, width, height}`; `options.portLabels`
maps resolved port IDs (explicit IDs or `auto:<edge-id>:source/target`) to the same
shape. Dimensions include text padding and must be positive finite values up to
10,000 units. Empty maps disable the corresponding labels. Configuration replaces
these maps; the separate `measure` operation merges node-size updates into existing
measurements.

Example partial `configure` options:

```json
{
  "edgeLabels": {"ab": {"text": "calls", "width": 48, "height": 22}},
  "portLabels": {"auto:ab:target": {"text": "input", "width": 42, "height": 22}}
}
```

Label sizes increase layer and sibling spacing before routing. Each computed
snapshot contains `labels` with absolute bounds and `routingIssues`. Labels are
placed clear of node bodies, container headers, routes and previously placed
labels. If the bounded search finds no space, the label is omitted with an
explicit diagnostic. Labels for hidden edges/ports remain configured and return
when visible. This is a conservative spacing heuristic, not a global joint
label/route optimization. Custom texts are supplied through the options API;
the demo toggles generate edge-kind and input/output captions with measured widths.

Provisional (#714): a label the search cannot place is also named in the scene, `scene.labelsOmitted` (ids of the edges, buses and
ports whose label was asked for, whose element is in the drawing, and that are not in `scene.labels`; ascending; absent when none).
The same holds in a scope session (`openScope` with `open: true`, `expandScope`, `evictScope`, `refreshScope`): `options.edgeLabels` is
kept with the session, a label for an edge that is not resident is kept and ignored until the edge is (it joins by an expansion or a
refresh, and its label is placed then), and an id the graph never has is ignored. The columnar scene (`columns`) describes `labelsOmitted` too (only when
non-empty), and the scene filter (`filter`) narrows it to what is drawn. The list holds ids only: an edge, a bus and a port that
share an id are told apart when it is built (the label's kind and id), but appear as one id in it. Without any label option
(`edgeLabels`, `portLabels`, bus labels) nothing is asked for and an answer is as it was; with `portLabels` or a bus label a
default answer may now carry `labelsOmitted` when one of them is not placed.

### Edge labels in an overview

Provisional (#714): `overview` accepts `options.edgeLabels` (the same map, sizes up to 10,000). The answer then has `placedLabels`
(`{id, kind: "edge", text, bounds}`, bounds absolute like `x`, `y`, `r`; in the order of the edges) and, when some found no place,
`labelsOmitted` (edge ids, ascending). An edge is drawn as a straight line between its two discs. The box is centred on the middle of
the visible segment (disc border to disc border); if that is taken it tries other points of the segment and then both sides of the
line. A place is free when the box touches neither end's disc nor a label placed before it (edges in input order). Only the two
ends' discs are checked, so a box may lie over a third node, as the line may. A self-loop's box goes above its disc, then below,
right and left. A label with no visible segment (discs touching) or no free place is omitted. Labels of edges that are not drawn
(unknown, unresolved, or folded into a collapsed container by `nodeBudget`) are neither placed nor listed. An aggregated edge of the
overview has no label of its own yet (`edgeWeight` has the count). A request without
`edgeLabels` is answered as before; with `edgeLabels` a `positionsOnly` request is answered whole.

### Count labels on aggregated routes

Provisional (#714): `options.edgeLabels["aggregate:count"]` (the size of the box, `text` a template with `{n}`, empty for `{n} edges`)
labels every drawn route that stands for several edges: a collapsed container with lifted edges, a route of a lens, a bundle leader,
an edge with a `weight`. `n` is the route's `weight` plus its `backWeight` (the edges it stands for both ways). The label has kind
`aggregate` and the id of the route; it is placed beside the route's longest segments first, clear of nodes, routes and other
labels. A label the host gave under that route's edge id gives way to the count, except for a bundle whose edges all have a label with
the same text: that text labels the bundle as before. Members of collapsed or lens aggregations are not kept in the drawing, so
those routes always get the count. A count label without a place is named in `labelsOmitted` like the others. The `lens` operation
takes the same map as `render.edgeLabels` (layered rendering; organic and pack are refused by name). Without the key nothing changes.

### Block diagrams: node text, anchors, declared ports

Provisional (#772). Three opt-in additions for diagrams whose boxes carry parameters and whose ports matter even without an edge.
All default to nothing, and a request without them is answered byte for byte as before.

- `options.nodeText` maps node IDs to `{text, width, height}` (`text` of one or more lines separated by `\n`; `width` and `height`
  the host's measured block, up to 10,000, like the label sizes). The box of a leaf grows to hold the block under its title (at
  least `width + 16` wide and `40 + height + 8` high; `NODE_TEXT_TOP`, `NODE_TEXT_PAD` in `arqlet-model`). The scene lists the block
  in `labels` as `{id: <node id>, kind: "node", text, bounds}` inside the box (absolute bounds). A node the graph lacks is ignored;
  an open container or a circle gets none (a collapsed container is a leaf in the view and holds a block), and a box a layout did not size for it (only the layered placement does) gets none; a routing
  issue says so, never an overlap. A node with `nodeRows` gets the block below its last row. Entries for unknown ids are ignored, as for
  `edgeLabels`; removing a node drops its entry. Not for the separate-containers pipeline (it falls back, like for other labels).
- `edgeLabels[id].anchor: true` (an edge label asks for it): the placed label has `anchor`, the point of its route nearest to the
  middle of the label, which a renderer joins to the label with a leader line. Labels without it have no `anchor`. The text may have
  several lines, as above. The columnar scene (`columns`) carries them as `labelAnchors` (`[x, y]` or null per label; absent when no label has one).
- `options.appearance.declaredPorts: true`: the scene's `ports` also lists every port the graph declares (`ports` of the graph)
  that no drawn edge is bound to, in the order of the declaration, at its declared side and offset (a row port at the middle of its
  row, a port of a circle on the arc of its side). Such a port has an empty `edgeId` and `endpoint` (the columnar scene marks it with
  the flag `unbound`, 4), and it can take a `portLabels` entry by its id like any port. These ports take no room in a layout, and `configure` with `appearance.declaredPorts` renews them without a relayout, so the option at import or by `configure` gives the same drawing. Unbound ports on one row and side are spread evenly over the row. Ports are drawn when `showPorts` is on.

The viewer (`@arqlet/viewer`) draws all three: node text without a cut, edge labels at their anchor with a leader line, unbound ports
as hollow dots with the label placed beside them. `@arqlet/viewer/measure.js` measures text so a host need not: `createMeasurer()`
(canvas text metrics, else SVG `getBBox`, else a deterministic width table that gives the same size on every machine) and
`measureLabels({edges, ports, nodes})`, which returns `{edgeLabels, portLabels, nodeText}` to pass as options. The engine never
measures; it reads only the sizes it is given.

Explicitly bound edges are excluded from complete bundling, preserving their
individual port contracts. Default automatic parallel edges may still bundle.

## Placement search: gate and move types (measured)

`placementSearch` is opt-in and off by default. Moves are: a leaf to a position next to a linked node,
and a swap with a nearby sibling. Each candidate is re-routed locally; the final result is re-routed in
full and kept only if better. Results over the 15 datasets (`grid-placement-search-swap-*.jsonl`):

| variant | median Δ crossings | mean Δ crossings | views improved | refine time |
|---|---|---|---|---|
| local moves only, budget 200 | 0% | −7.6% | 7/15 | ×5.0 |
| local + swap, budget 200 | −4.2% | −22.8% | 8/15 | ×5.5 |
| local + swap, budget 600 | −4.9% | −27.3% | 10/15 | ×11.7 |

Gains are concentrated in views of about 11–56 nodes (for example activity-order −57%, petri-net
−29%, arqlet-pipeline −83%). Views above about 70 nodes gain little at these budgets.
One view gets worse in crossings (bpmn-pools 2 → 3): the search optimizes the objectives in priority
order, so it may trade a crossing for fewer shared route segments.

Decision: the search stays off by default. The readable profile enables it (budget 200), since that
profile is aimed at small views. On the exported view it moves the refined result from 71 to 21
crossings, with no node hits, no geometry issues and all boxes on the placement grid.

## Global rounds and route cleanup

Refinement now runs in global rounds after the candidates: the routing pass (and the placement search,
when its budget is set) is repeated on the current best, and a round keeps its single best result only
when the objective list improves. At most three rounds. Routes are also cleaned of spikes, a stub that
doubles back onto its own segment; the cleanup never changes a crossing count.

Measured on the uploaded `state-tcp` view (revision-0 (2)), single thread:

| variant | crossings | hugging | bends | length | refine |
|---|---|---|---|---|---|
| default | 6 | 5 | 43 | 5,890 | 11 ms |
| `placementSearch` 200 | 5 | 0 | 42 | 7,739 | 85 ms |

Over seven views plus this file, `placementSearch` 200 gives fewer crossings in total (1,590 vs 1,655),
fewer hugging segments (739 vs 873), fewer shared pairs (55 vs 85) and shorter total length (420,512
vs 439,116). It costs about 19× the refinement time on these views (0.6 s → 11.6 s total). It is not the
default yet; see `benchmarks/results/quality-search-20261021T063000Z.json`.

## Port placement

`portPlacement` (`symmetric`, `optimized`, `angular` or `peers`, default `symmetric`) decides where automatic ports sit along their
node side. `symmetric` spaces them evenly, in the order of their peers. `optimized` moves each port to its peer's
position along the side, so the route can run straight, and keeps the minimum port spacing (`minPortSpacing`, at
least 8). A side without room falls back to symmetric.

`optimized` is a preference, not a rule. In refinement, the symmetric pipeline for the same view (recomputed from the
source graph, then refined the same way) is a candidate, and the shared conflict key picks the result. So an optimized
view is never published worse than the symmetric one under the priority order. The snapshot's `portPlacement` names the
placement actually used. The default is unchanged: default snapshots are byte-identical to before this option.

`peers` (provisional, #1021) acts on the single-pass default, where the layered plan fixes the order and the places of the
ports of a side and the three values above change nothing. After the drawing is complete, it reads from the routes
which port of a side each route should leave by (the routes that go to smaller places along the side first, the nearer
their run to the node the earlier; the ones that go to larger places, the farther the run the earlier), hands out the same
places again in that order, and completes the drawing again for each side where two routes cross (at most 8 sides). A
side is kept only when the conflict key improves and the bends do not grow. Explicit ports and self-loops keep their
places. The cost is one more completion per tried side. It removes few crossings today (see
`benchmarks/results/ports-1021-20261220.md`).

Measured on the frozen inputs (`benchmarks/results/ports-candidate-20261021T140000Z.json`; default options and Raster):
the optimized view is better in 12 of 16 cases, equal in 4 (where the symmetric pipeline won), and worse in none.
Bends drop in most cases. Plain optimized placement without the candidate, which had been worse in four cases, is no longer
the published result.

## Overview: leaves as boxes (#532, ADR 0034 section 14; provisional, opt-in)

These are keys of an `overview` request (a lens view takes them too), not layout options of a snapshot.

| Key | Values | Default | Meaning |
|---|---|---|---|
| `leafShape` | `"disc"`, `"box"`, `"ports"` | `"disc"` (omitted) | `"box"` draws the leaves of the overview as boxes without ports, rows or routed bends, a level between the clusters and the full layered view. The answer has `boxWidth` and `boxHeight` (indexed as `ids`; 0 for a container, which stays a disc), a leaf's `r` is the half diagonal of its box (so the arrangement is that of discs of that radius), and the edges stay index pairs, straight between the places: parallel edges of one direction become one with their count in `edgeWeight`, the two directions stay two edges, a self-loop stays one. `edgeData` is on unless the request sets it (an explicit `false` gives merged edges without a count). Not combined with `edgeIds` or the option `nodeRadius`. `"ports"` (level 3, provisional) does everything `"box"` does and sizes a leaf by its rows (`nodeRows`), draws the graph's declared ports on the box sides and attaches the edges between two shown leaves to them (the answer's `ports`: `ids`, `node`, `side`, `x`, `y`, `edgeSource`, `edgeTarget`; -1 for no port); edges that differ in their ports stay apart. Ports the layered engine would assign, the spreading of several row ports on one row, routes and bends are not drawn; an edge with an end lifted to a cluster has no port. The answer is whole (`positionsOnly` is not honoured). Unset or `"disc"`: answers are byte-identical to before. |
| `options.boxWidth`, `options.boxHeight` | number > 0 | 40 and 24 | The size of a leaf's box; refused without `leafShape: "box"`. One size for all leaves: the graph carries no node size the overview reads. |
| `nodeRows` | `{nodeId: [{id, label?, width, height}]}` | none | The rows of leaves (as `LayoutOptions.node_rows`, ADR 0011), for `leafShape: "ports"`; refused without it. A leaf with rows is `max(width) + 20` wide and `sum(height) + 4 (n - 1) + 20` high and its radius is the half diagonal of that box; a leaf without rows is the default box. Refused: an unknown node, a node with children, a row id repeated, a size not above 0, a row port on the top or bottom side or to a row the node does not have. |

The boxes do not overlap (the separation sees the enclosing disc), so the packing is looser than a rectangle packing would give; rectangle-aware separation is a separate step. Not measured for speed.

## Overview grouping default (ADR 0034 section 13, #530)

The `overview` operation (and a lens view's overview) opens on the **containment lens** unless told otherwise: `options.containment` absent means `{split: 120}`.
The hierarchy is the graph's containment (`parentId`); a container with more than 120 children is divided into communities that nest under it, and a graph
without any containment is divided as `options.communities` says. This is the answer the old default gave (measured, byte for byte, on the graphs in
[results](../benchmarks/results/lens-default-20261212.md)); it is now stated and independent of the request's `nodeBudget`.

| `options.containment` | Reading |
|---|---|
| absent | `{split: 120}`, or `{split: N}` when the request gives `communities: N` (0: never divide) |
| `{split: N}` | divide a container with more than N children (N at least 1) |
| `true`, `{}` | divide none: the containment as it stands |
| `false` | the communities mode: `options.communities` divides every container above it (the default before 2026-12-12), `communityAlgorithm`, `naming` and the other community options as before |

An explicit `containment` is part of the lens's key. The playground's overview page offers the grouping as a selector (containment, communities, by kind).

## Overview `start.settle` (#907, provisional)

`start.settle` is a request key, not a layout option, read with `start.nodes`. `true` settles every container whose children changed, with the full simulation (as costly as a fresh layout, and it moves unchanged siblings). `"changed"` settles only the containers that gained, lost or moved nodes and their ancestors: children that kept their radius are held, the others settle among them with at most 60 ticks, and the container is centred again. The root radius then stays near a fresh layout's over several revisions, and the work follows the changed containers (`benchmarks/results/overview-bounded-settle-907-20261217.md`). Absent or `false`: the changed children only make room, as before. Expected time of a restart from the previous revision against a fresh layout (#915): [integration guide](integration-guide.md), `benchmarks/results/overview-restart-915-20261217.md`.
