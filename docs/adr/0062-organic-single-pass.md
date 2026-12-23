# ADR 0062: Organic and bus views, single pass: what the measurement leaves to plan

Date: 2026-12-23.
Status: accepted (owner, 2026-12-23) as the plan; provisional, nothing here is built or changes an answer, and the default stays with the gates (the check of `organicMethod: auto` as the default comes first). Every option name is a sketch.
Issue [#398](https://github.com/intentweave/arqlet/issues/398). Follows [ADR 0056](0056-organic-single-pass.md) (options A to D, `organicMethod: constructive` and `auto`, the owner's decisions of 2026-12-19), which this ADR does not repeat; relates to [ADR 0016](0016-single-pass-default-gate.md) (the gate), [ADR 0020](0020-single-pass-for-every-area.md) (the C1 outcome on planned corridors) and [ADR 0055](0055-lens-with-chosen-rendering.md) section 9 (organic and pack as one family; placement per level by stress).

## 1. Context: the measurement

Record: [organic-bus-phases-398-20261223.md](../../benchmarks/results/organic-bus-phases-398-20261223.md) (Apple M3, release build, origin/main `ba96907a`, machine loaded, so instructions retired are the figure and milliseconds only give shares; one run per cell; provisional).

- **Organic, up to a few hundred children with many links:** the repair and its port resolution are 90 to 96 % of the import (n200/380 22.6e9 instructions, 93 % repair; n200/2000 180e9, 96 %; the eight imports 316.7e9, 92 %). Stress, separation and routing together are 3 to 8 % of the layout.
- **Organic, 500 children and more:** the repair is not run to its budget (0 to 0.4 %). The cost is the stress (up to 70 % on sparse input) and the grid router (62 to 85 % from 3 edges per child). Separation is 1 to 11 % everywhere, never the cost.
- **What the repair buys:** on the eight imports it clears 15 % of the line-node hits and 36 % of the overlaps (55,092 to 46,697 hits; 252 to 162 overlaps) for 12 times the instructions (25.8e9 to 316.7e9). On the 68 other views `organicRepair: false` has the same 0 issues, 0 overlaps, 0 hits; the repair's gain is 6 % fewer bends (4,215 against 4,501), at 4 times the instructions (63.7e9 against 15.4e9), and crossings are 2.8 % higher with it.
- **`organicMethod: auto`** (ADR 0056) already removes the dense case: imports 6.2e9, 0 hits, 0 overlaps, crossings 178k against 344k, bends 24,292 against 31,222. On the 68 views it is the default path and costs the same (63.6e9).
- **Bus:** for bus bars (#885 inputs, organic strategy, 8 to 128 buses) the repair is under 1 %; stress and separation are 64 to 83 % of the layout at 128 buses, routing 9 %, bar and tap drawing 6 %. Layered and octilinear have no stress or repair (routing and bus drawing). Only metro-style lines are repair-bound (84 % of instructions at 10 lines, 56 % at 50, 9 % at 100), and there the repair is what gives 0 bends (13, 7 and 14 bends without it against 0, 0 and 12).

So the issue's premise (space planned before placement, no repair rounds) is right for organic dense input and is already met there by `auto`; it is not needed for bus bars; and for the ordinary views the repair is a quality step (bends) that costs most of the import.

## 2. Decision

1. **Plan the space from the size of the groups, not from link demand.** The coarse level of ADR 0056 option D (groups on grid rectangles, packed) is the plan; this ADR adds the channel width between neighbouring rectangles from the count of links between the two groups (the 1.5-gap channel of the pack and bends record lowered bends 26,266 to 24,794 on the five dense imports). A corridor plan from the demand of single edges is not built: [ADR 0020 C1](0020-single-pass-for-every-area.md) measured that planned demand does not predict the routes that cross boxes (437 of 461 had a free way the router did not search).
2. **Stress inside each group's rectangle, the rectangle as a hard bound** (ADR 0056 answer 9: D's groups are the coarse level; ADR 0055 section 9: placement per level by stress). Overlap freedom inside a group then holds by projection onto the bound, not by a global separation pass. This is for correctness and for incremental use (a group is an independent job, `parallel_map`, merged in fixed order), not for speed: separation is 1 to 11 %.
3. **The repair becomes a bounded last stage that runs only if the planned pass leaves issues**, with its budget bounded by the changed set (#907) and not by the area. For views where `organicRepair: false` already has 0 issues, its only gain is the 6 % bends; replacing it needs a cheaper bend step (the straightening of D, measured at 3.7 % bends and 10.6 % crossings on the dense imports), not more repair. The default stays until the gates decide.
4. **Routing stays the grid router.** It is the dominant cost from 500 children up (62 to 85 %), but a planned channel graph is the C2 of ADR 0020, deferred on measurement; the router's search bound and heap cost are #722's. Out of scope here.
5. **Bus: no bus-specific single pass.** Bar views are stress-bound and are served by item 2 through the family of ADR 0055 section 9 (and by `scalableStress` above 300 children). Metro-style lines keep the repair (it is the straightening); a planned pass must match its 0 bends there before it replaces it.

## 3. Alternatives considered

- **Reserve channel width per edge before the stress** (the idea of the issue). Not taken: ADR 0020 C1 (no predictive power at the default route cost), and the stress is 3 % of the cost where the repair is the problem.
- **Separation as a constraint inside the stress step (projection every iteration, as in constrained stress).** Kept only as the group bound of item 2. Global, it would add cost to the part that is 1 to 11 % and does not touch the repair, which is the cost.
- **Drop the repair (`organicRepair: false`) as the default.** 10 times faster on the imports, but leaves 55,092 hits and 252 overlaps there (default 46,697 and 162; both bad). Only `auto` reaches 0. Not taken: not a quality gate.
- **First-improvement repair.** Rejected by the owner (ADR 0056 section 1): bends +62 to +277 %.
- **A single new option `organicPlan`** (ADR 0056 section 3). Not needed: the work extends `organicMethod` (a new value, for example `grouped`), so no second switch exists.

## 4. Acceptance and steps

Acceptance by the gates of CLAUDE.md "Benchmarks" and ADR 0056 section 2, on the 76-request corpus and the synthetic inputs of the record (200 to 2000 children), against the default and `auto`, and against the libraries of the comparison record (elk-rs) where comparable: valid geometry, 0 overlaps, 0 line-node hits, every edge complete in logical direction, crossings and bends not worse than `auto` on dense input and not worse than the default on the other views (`DEFAULT_OBJECTIVES` order, no bends traded for length or area), area within the bound the owner sets, identical output for any `threads`, native and WASM parity, instructions retired with machine and revision.

1. Acceptance tests through `dispatch` first (dense and bus fixtures: 0 overlaps, routes complete, identical for threads 1 and 4, option omitted when off, import without it byte-identical).
2. Stress in the group rectangles behind `organicMethod: grouped`; channel width from link counts. Check: record as above; fingerprints of the default unchanged.
3. Bound the repair by the changed set and skip it when the plan leaves no issue. Check: counters of what is left.
4. Warm start (#723): held groups keep rectangle and place.
5. Default decision by the owner on the recorded gates, in an amendment; engine version raised with it.

## 5. Out of scope

Routing speed (#722, the grid router); a planned channel graph (ADR 0020 C2); the naming of presets and axes of the family (ADR 0055 section 9.3); bus drawing cost of layered and octilinear (#885); 3D; any default change; any claim beyond the record.

## 6. Open questions

1. The 68 ordinary views spend 76 % of their instructions in a repair that gains 6 % bends. Is 4 times the instructions for that acceptable, or should `organicRepair: false` plus a cheaper bend step be the target?
2. Is stress inside rectangles worth building before the bends of D on dense input (+3 % to +26 % over the default on three of five inputs) are brought under the default's by other means?
3. The corpus the constants of `auto` were fitted on is also the corpus of this measurement; which held-out views make the gate?
4. Does the metro-line case (repair gives 0 bends at small size) need its own check in the gate corpus, or is it covered by the 68 views?
