# ADR 0056: Organic layout in one pass: plan the space before placing

Date: 2026-12-16.
Status: proposed. Nothing is built. Every option and option name is a sketch (provisional).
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

## 4. Recommendation

Option B, built so that it can grow into C. Reason: the measured cost is the repair of line-node hits and overlaps inside one dense
component (63 to 81 % port resolution of the repair, 0.9e6 instructions per scan on `a4`), which A does not touch and C only
reaches through a large rewrite. B plans the space the repair now searches for: reservation of node and corridor space before
the final positions are fixed, so that little is left to repair. It reuses `segment_push`, the straight-edge geometry the repair
already tests, and the existing stress. If B's gates fail on crossings or bends, C is the next step, and B's reservation grid
becomes the per-area structure of C. A is useful as a cheap pre-step for multi-component inputs and may be added later on its own.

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
