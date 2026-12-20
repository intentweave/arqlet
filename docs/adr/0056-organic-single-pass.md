# ADR 0056: Organic layout in one pass: plan the space before placing

Date: 2026-12-16.
Status: proposed. Nothing is the default. `organicMethod: constructive` (D) and `organicMethod: auto` (D for dense areas, the stress path for the rest) are on main behind the option (#940; spike and hybrid records 2026-12-17); option B was dropped (section 3); C is pursued as a growth of D. Every option and option name is a sketch (provisional).
Owner decisions 2026-12-19: see the end of section 4.
Issue [#398](https://github.com/intentweave/arqlet/issues/398) (organic import time on dense input).
Relates to: [ADR 0016](0016-single-pass-default-gate.md) (the gate for a default; the layered single pass), #723 (warm start), #907 (settle bounded by the change).

## 1. Context

The organic pipeline places, checks and repairs: pivot MDS and stress (SMACOF, 300 iterations; sparse `scalableStress` above 300
children), separation by box size, a force continuation, a geometric repair (`repair::greedy`), a second layout without forces
if issues remain, port resolution, routing. Source: `crates/layout/src/organic.rs`, `repair.rs`, `lib.rs`.

Where the time goes ([organic-comparison-722-20261216.md](../../benchmarks/results/organic-comparison-722-20261216.md), instructions
retired, machine not idle):

- On dense inputs stress, separation, placement and routing are 1 to 6 % of the layout. Nearly all the rest is the repair and its
  port resolution (63 to 81 % of the repair timer). Whole process: `a4` (200 nodes, 380 edges) 42.7e9, `d1000` 124.9e9, `d2000` 345.1e9.
- The repair makes about one accepted move per 10,000 to 15,000 scans (`a4`: 17 moves in 200,084 scans), each move the best of
  192 trials over all nodes in conflict. It stops on the 200,000-scan budget, not on a dead end. The second layout repeats it.
- Left in the default answer after that: geometry issues `a4` 44, `a8` 108, `d1000` 172, `d2000` 238.

What was done and rejected (the owner, 2026-12-16):

- A first-improvement repair (take the first node with an improving trial) reaches 0 conflicts in 8,495 to 18,531 scans and is
  12 to 13 times faster, but gives +13 to +87 % crossings and +62 to +277 % bends (same record, section 2 and the follow-up).
  Rejected: bends before length.
- `scalableStress` as the default ([organic-stress-default-722-20261216.md](../../benchmarks/results/organic-stress-default-722-20261216.md),
  [organic-722-cba-20261216.md](../../benchmarks/results/organic-722-cba-20261216.md)): 0 overlaps and fewer line-node hits than every
  library, 0.56x to 0.66x the instructions in the fallback, but 2 to 10 times the area (up to 26 times in other rows of the records),
  and more crossings on the dense inputs (`d2000`: 275k against 61k). Rejected as a default. It stays the option
  `organicFallback`.

Already built, no change of answers on a fresh import: the skip of the second layout when no force continuation was taken (2x
fewer instructions on the five dense inputs, 76 of 76 answers identical), and `organicWarmStart` (#723, off by default; a patch
keeps at least 90 % of the boxes in the acceptance test). A grid-router speedup of the legacy router gained 1 to 5 % and was not
built (cba record, section c).

Therefore the speed is to come from avoiding the conflicts the repair has to fix, not from fixing them faster or differently.

## 2. Decision drivers

Quality gates, as in ADR 0016, measured against the default organic pipeline and the external engines of the comparison record, on
the same views:

1. 0 overlaps; geometry valid where the default is valid.
2. Every edge complete, in logical direction; cycles, self-loops, parallel edges work.
3. Line-node hits: not worse than the default; 0 is the target.
4. Crossings and bends not worse than the default (lexicographic by `DEFAULT_OBJECTIVES`; no trading of bends for length or area).
5. Area per node box: not worse than the default by more than a bound the owner sets (open question 1).
6. Output identical for any `threads`; same on native and WASM 32-bit (`u64` for hashes, `PortableMath` for `sin`, `cos`, `atan2`,
   `powf`, `hypot`); the core stays pure.
7. Defaults stay fingerprint-identical until a new default is accepted; the option is omitted when off.
8. Speed is reported as instructions retired with machine and revision, as in the records; no claim beyond them.

## 3. Options

Common to all: the new path is chosen by one provisional option, `organicPlan` (`none` default, omitted when off). The repair stays
as the last stage with a small bound, and reports what is left, as today.

### Option A: reserved slots per component and cluster, stress inside the slots

Estimate the room each connected component (or each cluster of a coarse partition) needs from its node sizes, degree and edge
count (a size model fitted on the records' views: area per node box against density). Pack the slots first (rank-space or shelf
packing, as the layered pack, memory "pack in rank space"), then run the stress of each component inside its slot, with the slot
border as a hard bound in separation.

- Pros: simple; components run independently (parallel by `parallel_map`, merged in fixed order); few new moving parts; keeps
  the existing stress and separation code.
- Cons: helps only if the input has several components or a clear clustering; one dense component of 200 nodes is a single slot, so
  nothing is planned inside it. The dense inputs of the records are single components.
- Risk: medium. Wrong size estimates give either wasted area or slot overflow, which falls back to today's repair.
- Expected cost: small (about 1 week), low benefit on the hard inputs.

### Option B: occupancy reservation during the stress (planned edge corridors)

Keep one stress, but give it a coarse grid of occupancy. Each node reserves its box plus clearance; each edge reserves a
corridor along the straight port-to-port segment (the geometry the repair tests). When a stress iteration moves a node, the
move is checked against reserved cells of foreign boxes and corridors, and the push is a batch step along the blocker's normal
(`directed::segment_push` already computes this per conflict). After a fixed small number of sweeps the drawing has few or no
line-node hits, and the repair gets a bound near the 20,000 scans in the record.

- Pros: attacks the actual cost (line-node hits and overlaps on a single dense component); needs no clustering; the sweep costs
  about one scan, so 50 to 100 sweeps replace 200,000 trials (an estimate in the comparison record, not measured); deterministic
  by a fixed node order.
- Cons: a new inner loop on top of stress; the order of the batch pushes decides the result and can oscillate (needs a damped
  step and a fixed sweep limit); dense inputs may have no hit-free straight drawing at a given area, so some conflicts remain.
- Risk: medium to high. Crossings are not planned by it; the first-improvement experiment shows that fast moves can raise crossings
  and bends, so the gate on bends is the main risk.
- Expected cost: medium (2 to 3 weeks with measurements).

### Option C: hierarchical coarsening with reserved areas

Coarsen the graph (matching of linked nodes, as in multilevel force layouts) to a few hundred super nodes whose size is the sum
of the member boxes plus a gap. Lay out the coarse level (stress plus separation: cheap and conflict-free at that size), which
reserves an area for each super node. Then expand level by level: members are placed by stress inside the parent's area, edges
between areas run between the area borders. The repair works per area, so its search space is a few nodes, not all of them.

- Pros: plans space at every scale; fits incremental use (a change touches one area; #907 bounds the settle to it; #723 holds the
  rest); the repair per area is small, and areas are independent jobs.
- Cons: the largest change (new coarsening, expansion, inter-area edge handling); quality of edges that cross area borders is
  unknown; cluster areas inflate the total area; the fixed order of matching must be portable.
- Risk: high. Crossings between areas and bends may rise; needs the most measurement.
- Expected cost: large (4 to 6 weeks).

### Option D: constructive, no simulation (spiked 2026-12-17)

No stress and no force step. A coarse picture by pivot MDS on hop distances (farthest-point pivots; Brandes and Pich 2006, Harel
and Koren 2002), communities by label propagation (Raghavan, Albert and Kumara 2007) split by position above `max(12, 2 sqrt n)`
members, each group's boxes on grid cells at their coarse positions, the group rectangles packed by area (twice the rectangles'
area for the centroids' bounding box, then separated), the existing routing, and a repair of 1,500 scans. Built as the
provisional option `organicMethod: constructive` (about 280 lines, `organic/spike.rs`; on main since #940, together with `organicMethod: auto`, the hybrid that takes D for dense areas, [organic-hybrid-0056-20261217.md](../../benchmarks/results/organic-hybrid-0056-20261217.md)).

- Pros (measured, see section 4): on the eight import inputs 0 geometry issues, 0 overlaps and 0 line-node hits (default: 592
  issues, 46,718 hits), 24.6e9 instructions in total against 301.9e9 (d2000 172e9 to 2.3e9, a4 21e9 to 0.5e9); on d500, d1000
  and d2000, and the other two dense inputs, fewer crossings than the default (37k/24k/124k against 58k/51k/219k).
- Cons (measured): on views where the default is clean and near-planar it is worse: `organic-100/200/300` 54 to 424 crossings
  and 45 to 373 bends against 1 to 12 and 0; `tree-50/100` leave 2 and 3 line-node hits; bends on d1000/d2000 are 20 to 40 % higher
  than the default's; area 5 to 8 against 3 on the dense 200-node inputs, and 17 to 24 on inputs with many components
  (the component rectangles are not shelf-packed yet); nested `mixed-large` 609 against 32. Label propagation merges two
  cliques joined by one link (a failing test), so the group split is by position, not structure.
- Risk: the sparse and clean views, which are most of the organic use, regress in quality; it is no replacement for the stress
  there. Incremental use (pins, warm start) is not covered: the spike takes the default path for them.
- Expected cost to bring it to the gates: medium to large. Missing: a shelf or rank-space pack of components, a better
  within-group assignment (so that sparse groups keep their picture), nested areas, parallel groups, a WASM parity run.

Option B was spiked too and is dropped (owner, 2026-12-19: the cheap B lost on crossings, bends and area). Its cheapest form (`organicMethod: reserved`: sweeps of batch pushes off straight edges after the
default stress, repair of 20,000 scans; no occupancy grid inside the stress). Result: 0 geometry issues and 0 hits on the
four dense 200-node inputs, but crossings 1.3 to 1.8 times and bends 2.3 to 2.5 times the default's on a8, d1000 and d2000,
2 to 6.5 times the area, 62 hits left on d500 (default 33), and more instructions than the default on the clean and mid-size views
(advisor 26e9 against 7e9; d500 46e9 against 8e9); 165e9 in total over the eight inputs against 302e9.

## 4. Recommendation

**Update 2026-12-17 (spike, [organic-spike-0056-20261217.md](../../benchmarks/results/organic-spike-0056-20261217.md); one run
per cell, instructions retired, machine not idle, tuned on the same 76 requests, no held-out set).** The owner's question: can a
constructive single pass lay the final organic picture out right, without an iterative simulation? **On dense inputs, yes**:
option D has 0 overlaps, 0 hits and 0 issues where the default has hundreds to thousands, at 1/2.3 to 1/75 of the instructions,
with fewer crossings on all five dense inputs (bends higher on three of them). **On sparse and clean views, no, not as built**: the stress picture is
near-planar with 0 bends and D's is not. Option B in its cheap form reaches 0 hits on the dense inputs but pays in crossings,
bends and area, and costs more on mid-size views. Both measured numbers are for prototypes and bound what each approach can do
only loosely.

Recommendation (for the owner to decide): do not build either as the default. The measured picture favours a **choice by
input, not one path**: a constructive path (D) for inputs where today's repair is the cost (dense: high edge to node ratio,
or the default leaving issues after its budget), and the stress path as it is for the rest. This is `organicFallback`'s idea
with a better fallback: `organicFallback: scalableStress` also reaches 0 issues, but at 2 to 10 times the area; D has 0 issues at
about 1.5 to 2.5 times the default's area on the dense inputs (5 to 8 against 3), and, on d500, less area than the default
(5.6 against 12.1). If the owner wants one path, the earlier recommendation stays: B grown into C, with the spike's numbers as
the first reading that the cheap B is not enough.

Earlier text of this section (2026-12-16, before the spike):

Option B, built so that it can grow into C. Reason: the measured cost is the repair of line-node hits and overlaps inside one dense
component (63 to 81 % port resolution of the repair, 0.9e6 instructions per scan on `a4`), which A does not touch and C only
reaches through a large rewrite. B plans the space the repair now searches for: reservation of node and corridor space before
the final positions are fixed, so that little is left to repair. It reuses `segment_push`, the straight-edge geometry the repair
already tests, and the existing stress. If B's gates fail on crossings or bends, C is the next step, and B's reservation grid
becomes the per-area structure of C. A is useful as a cheap pre-step for multi-component inputs and may be added later on its own.

**Update 2026-12-19 (step 1 and 2 of the owner's order, branch `organic-pack-398`, record
[organic-pack-bends-398-20261219.md](../../benchmarks/results/organic-pack-bends-398-20261219.md); one run per cell, instructions
retired, same 76 requests the constants are fitted on).** (1) Components of an area are placed on their own and packed on
shelves (tallest first). The three sparse imports with many components (161, 95 and 34 components) go from 17 to 24 times the
area to 2.4, 4.9 and 5.8 per node box (default 2.8, 4.4, 7.8), with 0 issues and 0 hits where the default has 30 issues and 77 hits,
1 hit, 121 hits. `auto` takes an area of at least 100 children with at least one component per 10 children as well; this
threshold is fitted on the corpus, and one of the three (workplace) is worse than the default on crossings (38 against 3),
bends (+9 %) and area (+11 %), because component count does not order the three inputs. (2) Wider channels (1.5 gaps) between the
grid cells of a dense component: bends on the five dense inputs 26,266 to 24,794 (default 30,262), crossings 169,201 to 163,625,
area 5.2 to 5.7 to 6.3 to 6.7. **The target (bends not worse than the default on every dense input) is not met**: works and d500
are below the default, `all` +0.8 %, d1000 +8 %, d2000 +26 %. Totals over the 76 requests: 0 issues, 0 overlaps, 0 hits, 168,115
crossings (default 348,447), 30,604 bends (default 36,220), 67e9 instructions (default 365e9). Port sides by grid direction (cells in
the same or the next row use top and bottom faces, in the same or next column left and right) lowered bends by a further 10 %
(23,686) and, with the channels, 14 % (22,520: d1000 below the default, d2000 +14 %); it is not built because a port context cannot tell
D's grids from stress pictures, and needs a per-area marker in the snapshot (a design decision). Bend estimates in the
straightening cost, and channels of 2 to 8 gaps, did not help or cost too much area (d2000 8,008 bends at 19.7 area).

**Owner decisions 2026-12-19.**

- Option B is dropped.
- C is pursued as a growth of D (answer to question 9): D's groups are the coarse level, with the stress inside each group later.
- One path per input is acceptable, via `organicMethod: auto` (answer to question 6).
- The next steps, in this order: (1) component packing in D, (2) bend reduction in D, then a decision on `auto` as the default.
- The area of D was earlier judged not to be a blocker.
- The other questions stay open.

## 5. Migration

1. Behind `organicPlan` (provisional, off by default, omitted when off). A fresh import without the option is byte-identical
   (the 76 requests of `organic-stress-default-722-20261216/mkall.mjs`; default fingerprints against the stored file).
2. Gates of section 2 on the 76-request corpus and the five dense inputs, against the default and the libraries of the comparison
   record, five seeds, recorded with machine and revision in `benchmarks/results/`. A view where it is worse than the default is
   listed with its reason, as in ADR 0016.
3. The option may be offered as an explicit choice before it is a default (as `organicFallback` is).
4. Default decision: by the owner, on the recorded gate, in a later ADR amendment. The engine version is raised with the switch so
   old snapshots are rejected, not reinterpreted (ADR 0016, Consequences). Until then the default fingerprints stay.

## 6. Incremental behaviour

- Warm start (#723): with `previous` given, held boxes keep their place and their reservation; only new nodes are planned into free
  cells next to their linked held nodes (the existing golden-angle start, now checked against the occupancy grid). The grid is
  rebuilt from the held boxes in a fixed order, so it is not part of the snapshot.
- Note (2026-12-19, #723): an `import` with `start` (`start.snapshot` with `expectedRevision`, or `start.nodes`) continues from earlier places by the same warm start, with `organicWarmStart` forced on for that layout (`runtime/src/warm_import.rs`). Where a held drawing has conflicts left, the repair moves boxes (2 of 60 in the acceptance case), by design. Measured on the 76-request corpus (`benchmarks/results/organic-start-723-20261219.md`): shared boxes stay (median displacement 0, order of pairs 0.99), but the continued drawing has more bends (+29 %), crossings (+6 %) and area (+27 %) than a fresh import of the same graph, and fewer overlaps and hits; the constructive path is not used for it (default path, as stated above). Follow-up 2026-12-20 (same file, section "Where the extra bends come from"): +1.6 % bends on 34 of the 38 views; the +29 % sits in four dense views whose fresh import leaves 46k line-node hits unrepaired, and bends and hits trade through the router (three placements of the new nodes lowered hits and raised bends); no engine change.
- Settle bounded by the change (#907): the sweeps and the repair look only at nodes in the changed set and the reserved cells they
  touch; their neighbours' corridors count as obstacles. The scan count of a settle is bounded by the size of that set, not of the
  area.
- Stale results stay rejected by revision as before; a plan is not cached across revisions.

## 7. Step plan and checks

1. Acceptance tests first, through `dispatch` (`crates/runtime/tests`): with the option on, the dense fixtures give 0 overlaps,
   complete routes in logical direction, identical answers for `threads` 1 and 4, the option omitted when off, and the import without
   it unchanged. Check: tests fail, then pass after step 3.
2. Measure the headroom before building more: count conflicts after separation on the five dense inputs and the scans the repair
   needs with a batch-pushed start (a local, uncommitted experiment). Check: conflicts after the planned pass are well below
   the 56 (`a4`) and 113 (`d1000`) at the start of the repair in the trace; if not, stop and take C.
3. Occupancy grid and batch push in the stress stage, fixed order, `PortableMath`, `u64` mixing. Check: debug build tests (overflow),
   native against WASM parity (`tools/platform-parity.mjs`).
4. Bound the repair (about 20,000 scans) and skip the second layout when the planned pass left no issue. Check: answers for
   `threads` 1 and 4 identical; the repair counters report what is left.
5. Gate sweep (section 5, step 2). Check: crossings, bends, hits, area, instructions against the default and the libraries; the
   result file records machine, build, seeds and options.
6. Warm start and settle (section 6). Check: the acceptance tests of #723 still pass with the option; a one-node patch moves at most
   the nodes of its changed set (a new test).
7. Owner reviews the record and decides on the default.

## 8. Open questions for the owner

1. Area bound: how much more area than the default is acceptable (the default wins on area everywhere; `scalableStress` costs 2 to
   10 times)? Without a bound, gate 5 cannot decide.
2. Is a result that leaves some line-node hits at the highest densities acceptable, if reported (the records say 2000 edges between
   200 boxes may have no hit-free straight drawing at the default area)?
3. Is the first-improvement repair acceptable as a bounded last stage after the planned pass (fast, but it changed crossings and
   bends when it was the whole repair), or must the last stage stay the best-of-all search with a small bound?
4. Should option A (slots for components) be built first as a cheap step for multi-component inputs?
5. Which views make up the gate corpus for organic besides the 76 requests (the organic area of mixed views is not covered by the
   dense inputs)?
6. (Spike, 2026-12-17.) Is one path per input acceptable (a constructive path for dense inputs, the stress path for the rest),
   chosen by a measure such as edges per node or by the default's leftover issues, or must one method serve all views? The
   spike cannot say where the switch lies: its constructive path was tuned on the same 76 requests.
7. Is a constructive picture (grid cells, community rectangles) acceptable as the organic look on dense inputs, where it has 5 to
   8 times the node-box area and a visible grid, but 0 issues and fewer crossings than today's picture with its leftover issues?
8. Should bends on dense inputs be traded for 0 issues (D has 20 to 40 % more bends than the default on a8, d1000 and d2000, and
   fewer on d500)? The gate order (bends before length) says no without a further step; a per-edge bend reduction after the
   placement is a possible one and not built.
9. Option C remains the larger rewrite. Given D's result, should its coarse level (reserved areas per cluster) be built as D's
   grown form (D's groups as the coarse level, the stress inside each group's rectangle) rather than from a matching?
10. Topology-first placement (`crates/topology`, planar embedding for near-planar views) was not tried; worth a spike only if
    near-planar views are the target, which is the case where D is weakest.
