# ADR 0037: `localToggle` as the default for expand and collapse, and the lifting rule

Status: **accepted** (2026-12-06, owner decision) for `localToggleAuto`, the rule of the sixth measurement below: it is the default for `toggle` and `reveal` in views that lift their edges (`false` opts out). `localToggle` itself (always try) stays off and provisional. History: proposed 2026-12-04 (third measurement the same day: shared-line gate holds, the local share of the large views with everything open 65 %, below the condition of 90 %, so no unconditional default); the rule of 2026-12-06 meets the conditions where it tries. Provisional throughout.

## Context

A diagram that starts fully collapsed (`levelOfDetail`, the playground's "Level of detail: all") is worked with by expanding and
collapsing containers. Today a toggle lays the whole view out again (about 440 ms at 11 800 nodes, 2.7 s at 23 800). The option
`localToggle` (ADR 0035 addendum, code and tests under the number 0037) continues the earlier drawing instead: the opened
container is laid out as an area of its own, the areas above grow and push their neighbours, and only the routes at the container
and those a push cut are built again. It needs lifted edges (`liftEdges`): every edge joins two siblings, so an area is
self-contained. With edges between containers every toggle is declined (622 of 622 in `toggle-declines-20261203.md`).

The decision of the owner on edges: far (zoomed out, many edges) lifted edges by default; near, or few nodes and edges, individual
edges; both stay explicitly selectable with all their drawbacks; the rule depends on graph and view state, never on zoom or viewport.

## Measurement

`benchmarks/results/local-toggle-default-20261204.md` (rows in the `.jsonl` files beside it, driver
`crates/runtime/examples/toggle_default.rs`): 13 benchmark views and synthetic graphs of 3k, 12k and 24k nodes; scenarios
collapsed, top level open, everything open; chains of toggles against the fresh layout of the same view state; configurations
today, `localToggle` + `liftEdges`, and `localToggle` + `liftEdges: "auto"` with three thresholds; import time and quality.
Machine and load are recorded there; times are single measurements on a loaded machine.

Gates (fixed before the run): no line-node hit, geometry issue, missing or reversed route above the fresh layout; no hard violation
of the published metric above the fresh layout; crossings and bends over all local toggles of a class at most 1.05 of the fresh layout.

Results:

1. Without a gate on shared segments the speed is large: median toggle 25 ms against 420 ms at 12k and 24k (collapsed, 24x), 101
   against 674 ms (top level open, 11x), 1.1 against 3.0 s (everything open, 3x); 2 to 6 times in the 2k to 3k views. Line-node
   hits, geometry issues and edge completeness hold in every toggle.
2. **The hard-violation gate fails**: 232 of 664 local toggles in the small views, 261 of 498 in the medium and 55 of 78 in the large
   views leave two or three route pairs on a common line of 340 to 950 units that the fresh layout does not have (new routes run over
   carried routes; they are not assigned tracks together). Earlier results did not measure this.
3. A gate that declines these (`localToggleStrict`, added here, off by default) makes the result valid but removes most of the
   speed: local share 72 to 76 % (small), 50 to 61 % (medium), 34 to 55 % (large); at 12k and 24k the median toggle is not faster than
   the full layout any more.
4. **The bends gate fails in small views** (bends 1.11 of the fresh layout over all local toggles; single views up to 1.8). A full
   layout there takes 0.4 to 1.5 ms, so a local toggle gains 0.2 to 1 ms and is not worth any loss.
5. The lifting rule below behaves as intended; `liftEdges` unset already lifts every view that starts abstract, so the customer's
   use is unaffected by the rule.

## Second measurement (carried and new routes given tracks together)

Cause (`benchmarks/results/local-toggle-default-20261204.md`, second section): the map that carries routes along a push is not one to one,
so carried routes could overlap each other, and the repair (`repair_subset_counted`) knows no other route (its seeds take the middle track).
Fix: `local_toggle.rs` looks at the routes of every moved area for shared lines (`shared_pairs`), draws the later route of a carried pair again,
builds new routes that share a line again around the others (then the carried partners too) and declines what is left ("could not separate").
Views below `liftEdgesFrom` edges between non-siblings take the full layout.

Result: G4 0 of 57 (large, before 55 of 78), 37 of 466 (medium, before 261 of 498), 3 of 643 (small with the local path); local share
58 to 81 % (large), 88 to 96 % (medium); median toggle 3.2 to 3.5 times faster (medium), 2.3 times (large, two scenarios). **G4 is not
at 0 and the large views are below 90 % local: the default stays.** Open: two new routes whose port slots moved end on one line (jog at
the end of one route over the last run of the other), the cause of most remaining declines at 24k.

## Third measurement (the router's routes step aside)

Cause of the declines that were left: the routes that stayed on a shared line were not built by the construction (`TrackTaken`: the channel next to the port has no free track) but drawn by the router, which knows no other route.
`local_toggle.rs` now moves the segments of one route of such a pair aside by whole tracks (the segment, the corner next to it, or a jog around the shared stretch), under the checks of ends, area box, boxes, hug margin, nodes hit
and no new shared line; the default import and the full layout are untouched. Result (`local-toggle-default-20261204.md`, third section): G1 to G3 0; G4 net-new 0 (17 of 482 medium toggles are above the fresh layout, all pairs
inherited from the drawing before; the 2k import has 22 shared pairs of its own); local share large 93.8 % (collapsed), 90.6 % (top level open), 65.0 % (everything open, 20 toggles; five of the seven declines are routes the router could not
lead around a box), medium 94 to 97 %; median toggle 2.4 to 2.8 times faster in the large views (collapsed, top level open), 3.2 to 3.4 times in the medium views, no gain with everything open at 12k and 24k. **Not switched**:
the large views with everything open are below 90 %. Open: the router's routes through boxes (a local toggle cannot widen a channel), and shared pairs the drawing before already had.

## Sixth measurement and the rule `localToggleAuto` (#440, 2026-12-06)

The idle round (`idle-round-20261206.md`) put `localToggle` + `localToggleWiden` at 96.7 to 98.8 % local in collapsed and one-level-open views (12.8 to 17.8
times faster), 91 to 98 % in the medium views, but 67 to 78 % with everything open at 12k and 24k (a decline costs about one more full layout), and a net loss in
layerweave-code with everything open (chain 1.27 times the full layouts). Raising the work budget does not help. Owner decision: make the local toggle the default
only where it clearly wins.

Provisional option `localToggleAuto` (off, omitted when off; `crates/model/src/detail.rs` `local_toggle_rule`, `crates/runtime/src/lib.rs`): before the attempt, from the
new view alone, the toggle tries the local path (as `localToggle` + `localToggleWiden`) when the estimated full layout (`estimate_us` of its boxes and routes) is
**200 ms to 2.2 s**, in a view that lifts its edges with at least `liftEdgesFrom` edges between non-siblings. Elsewhere the toggle is the full layout of today, byte
for byte; where it tries, the output is that of `localToggle` + `localToggleWiden`; the snapshot keeps the options as asked. Deterministic (integers in), the same for
any thread count and platform. The rule keeps its own copy of the estimate (30 µs per box + R^1.81, the constants the window was measured with), so a recalibration of `estimate_us` (#468) does not move it; the window edges are pinned in microseconds by a test. The attempt is also skipped where the local path declines anyway (`hubRefs`, `bundling`, `pins`, `fixedBlocks`). Thresholds and evidence: `benchmarks/results/local-toggle-auto-20261206.md`.

- Below 200 ms the full layout is cheap (the views of layerweave-code and synthetic-2k/3k collapsed and one level open: 5 to 73 ms), the local toggle saves 1 to 60 ms and
  the first measurement found bends 1.11 of the fresh layout in such views.
- Above 2.2 s are the dense views with everything open (3 700 to 11 400 routes): 9 to 33 % declined, each decline a full layout more, or no gain (layerweave-code). The
  bound lies between 24k collapsed (estimate 2.09 s, in: 95.0 % local, chain 0.14) and layerweave-code open-all (2.39 s, out); it is thin on both sides and a bound
  on the estimate, which over-estimates structured views.
- Simulated on the 1220 recorded toggles of the idle round: 596 attempted, 97.5 % local, 70 of the 85 declines avoided, chain at most 1.00 of the full layouts in
  every scenario. Measured with the driver (loaded machine): attempted scenarios 95.0 to 98.8 % local, chain 0.07 (12k collapsed), 0.24 (12k open1), 0.14 (24k
  collapsed), 0.62 (synthetic-2k open-all), 0.41 (synthetic-3k open-all); every other scenario is the full layout (chain 1.00, load noise 0.93 to 1.08).
- Cost of the rule: with everything open at 12k and 24k, the 0.85 and 0.78 chain of always trying is given up (the full layout stays); the small views give up 1 to 60 ms
  a toggle. No cheap fact known before the attempt separated the declining containers from the others inside one dense view.

Recommendation: `localToggleAuto` can become the default for views that lift their edges (it meets the three conditions of the owner decision: chain at most the full layout
in every measured scenario, no scenario worse than today, at least 95 % local where tried), after the owner accepts it; the open items are views estimated between 2.2 and
2.4 s (not measured) and views of 3 to 8 thousand routes with few boxes at depths between collapsed and open1 (24k open1 was skipped by the rule and not measured). The default switch
changes no import fingerprint (the option acts on `toggle` only; the 15 default fingerprints were checked: 14 identical, layerweave-code is the known dataset drift).

**Accepted 2026-12-06 (owner).** `localToggleAuto` defaults to `true` (`LayoutOptions::default()`, omitted when `true`; an explicit `false` is serialized and opts out). It acts on `toggle` and `reveal` only: **imports are byte-identical** (the 14 reference fingerprints, layerweave-code the known dataset drift). A snapshot or request without the field now gets `true`, so toggles of restored snapshots may be local where they were full layouts before (output differs in the quality-gated way of `localToggle`, not in bytes). Outside the window (cheap views, dense views with everything open), with `hubRefs`, `bundling`, `pins`, `separateContainers` or edges that are not lifted, a toggle is the full layout as before.

## Decision (proposed)

1. **Do not change the default of `localToggle` yet.** Condition for the switch: the new routes of a local toggle share no line with
   the carried routes (tracks assigned together for the routes in the changed channels, or the carried routes of the changed
   channels built again), measured with this driver: G4 at 0 and the local share of the large views back above 90 %, with
   `localToggleStrict` as the default or removed. Then flip `localToggle` (default true, `localToggle: false` serialized, the default
   import fingerprints do not change: the option acts on `toggle` only) and record new reference fingerprints.
2. **Local toggle only where it pays**, when it is switched: not in views whose full layout is small. Proposed rule: attempt it
   when the view has at least `liftEdgesFrom` edges between non-siblings (below the cost of a full layout is a few milliseconds
   and the bends gate fails).
3. **Lifting rule `liftEdges: "auto"`** (implemented, provisional, not the default): decided once at import from the source graph:
   lifted when at least `liftEdgesFrom` (default 1000, `DEFAULT_LIFT_EDGES_FROM`) edges join nodes that have different parents,
   individual otherwise; the snapshot stores the resolved `true` or `false`, so toggle, patch and details use one answer; `true` and
   `false` keep their meaning; unset keeps today's rule (lifted when the view starts abstract). Thresholds measured: 50, 1000, 3000.
   1000 keeps every view above the line local and costs nothing where a full layout is cheap; 3000 would take the local toggle
   from layerweave-code (2 713) and synthetic-3k (1 044) (163 ms median against 4 ms in the top-level-open scenario) and is rejected.
   The rule is a function of the graph and the options. Limit: a graph that grows by patches across the threshold keeps the answer
   of its import until it is imported again.
4. Making `auto` the default for views that do not start abstract changes the import of those views (the 15 reference
   fingerprints) and needs its own measurement of crossings, bends, line-node hits and time against the default and elk-rs; not done.

## Consequences

- Provisional options added: `liftEdges: "auto"`, `liftEdgesFrom`, `localToggleStrict` (`docs/configuration.md`). The type of
  `liftEdges` is `boolean | "auto"`; unset and booleans are unchanged on the wire.
- No default changed; the reference fingerprints stay (`fingerprints-20261202-default-0.13.0.jsonl`).
- Edges between containers remain a non-local class (`toggle-declines-20261203.md`, "Recommended order of the next exceptions").
- The decline harness `toggle_declines.rs` and its results are part of the repository now; `toggle_default.rs` measures this decision.
