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

## 7. Addendum (2026-12-23): progressive organic picture

Status: approved by the owner as the plan (2026-12-23); provisional; nothing is built. Every request, option and field name below is a sketch (`organicProgressive`, `organicStress`, `better`).

### 7.1 Why not a rule

`organicMethod: auto` has to guess before the layout which path draws the area better. Three records show that a rule fails: [organic-auto-default-20261223.md](../../benchmarks/results/organic-auto-default-20261223.md) (4 of 44 held-out views fail; the default draws near-planar lattices with 0 to 19 crossings, `auto` with 157 to 1,128), [organic-auto-planar-20261223.md](../../benchmarks/results/organic-auto-planar-20261223.md) (plain planarity keeps planar lattices on the stress: 44 of 44), and [organic-auto-nearplanar-20261223.md](../../benchmarks/results/organic-auto-nearplanar-20261223.md) (one extra non-planar link flips the branch: `lat-25x25+1` 12 against 838 crossings; 12 of 27 views fail). A rule "planar after removing at most k links" needs a fitted k and a planarity test that is quadratic (the embedding was not run above 400 children on a planar area), and it would be fitted on the corpus it is judged on. Section 6 question 3 already named that risk.

So the choice is not made in advance. Both pictures are computed; the host sees the cheap one first and the better one when it is ready.

### 7.2 What happens

1. **Import answers at once with the constructive picture** (option D of ADR 0056: valid, 0 overlaps, 0 line-node hits; `organicMethod: constructive` for every organic area that D can place). The answer is an ordinary import answer: snapshot, revision R, layout version V, scene as asked. It carries `organicPicture: "constructive"` and `organicStressPending: true` in its diagnostics when at least one organic area has a stress alternative (areas under the thresholds of D, pinned or warm-started areas have none; see 7.5).
2. **The stress path runs afterwards as its own request through `dispatch`**, on the snapshot of that answer: `{op: "refine", snapshot, organicStress: true, expectedRevision: R, expectedLayoutVersion: V}` (a new value of the existing `refine` is the smaller change; a separate operation `organicStress` is the alternative if `refine`'s candidate archive does not fit; open, 7.8). The engine lays out the organic areas with the default stress path (`organicMethod: none`), on the same graph and view, and compares per area and for the whole view.
3. **The answer is a candidate, not an edit.** It returns `{ok, revision: R, layoutVersion: V or V+1, applied, better, picture, report}`. `better` is decided by the gates in this order, lexicographically (CLAUDE.md "Benchmarks", `DEFAULT_OBJECTIVES`): the stress picture must be valid (0 geometry issues, 0 overlaps, 0 line-node hits, every edge complete in logical direction); then fewer hits and overlaps; then fewer crossings; then fewer bends. Bends are never traded for length or area; equal on all four keeps the constructive picture (no replacement for nothing). `applied: true` only if `better`; then the layout version advances (V+1) and the graph revision stays R, as `structuredRefine` does. `report` names both pictures' figures (issues, hits, crossings, bends), so the host can show why.
4. **The decision is per organic area when the areas are independent** (nested organic areas are decided bottom up, a parent area only after its children, as the layered pipeline composes areas). The first slice may decide for the whole view only and say so (open, 7.8).

### 7.3 What the host sees

- **Which answer.** Always the constructive picture first, at the import's revision R and layout version V. After the second request: either the same picture (`applied: false`, `better: false`, V unchanged) or the stress picture (`applied: true`, V+1, same R). The host never has to ask which path was chosen: `organicPicture` is in the diagnostics of every scene answer after that.
- **Which revision.** The graph revision R does not change (the graph is the same). The layout version carries the replacement, as for refinement. A request that names `expectedRevision` or `expectedLayoutVersion` that no longer matches is refused (`stale`), not applied and not merged.
- **How the replacement is signalled.** By the answer of the second request (`applied`), by the publication of the session (the same publication path as progressive refinement: `onPublication`, view controller `refined` state with `final` and `shown`), and by `organicStressPending` turning false. A host that never sends the second request stays correct on the constructive picture (valid, 0 overlaps, 0 hits).
- **Threads.** `threads` 1 and 4 give identical answers for both requests (areas are `parallel_map` jobs merged in fixed order).

### 7.4 The three deployment modes (CLAUDE.md "Deployment modes")

The second request is one more operation through `dispatch`, so it needs no new graph semantics and goes through `execute()` of `apps/playground/app.js` like `refine`, on the refinement lane of the mode (the `placement` table):

| mode | import (constructive) | stress request |
|---|---|---|
| split | backend `snapshot` import | backend, own process (the `refine` lane is `backend` in split) |
| browser-only | interactive worker (WASM) | background worker (WASM), so an edit is never blocked |
| backend-only | backend | backend, own process |

Backend: one process per request with timeout and concurrency limit, or the session process of ADR 0019 (`layout-command --sessions`) with its time limit per message; a restart loses the sessions, so the host keeps the constructive picture and may ask again. Browser: the background worker, the same lifecycle as refinement (`cancelRefinement`, stale results discarded by revision and layout-version checks in `revisions.js`). An edit that arrives while the stress request runs advances the revision or layout version; the late answer is then stale and discarded; the edit continues from the picture that is current (7.6).

Core crates stay synchronous: the two layouts are two requests, there is no thread or async code in the engine, and no result depends on scheduling.

### 7.5 Pins and warm start

Pins, warm start (`organicWarmStart`, `import` with `start`) and `patch` continuations take the default path today (ADR 0056 section 4, #723), and keep doing so: the constructive picture of D has no held-box mode, so there is no first picture to replace. For these imports the progressive option is a no-op (`organicStressPending: false`, no second request). Whether D grows a held-box mode is the same question as step 4 of section 4 (held groups keep rectangle and place) and is not decided here.

### 7.6 Incremental patches continue from the current picture

A `patch`, `toggle` or `filter` is applied to the snapshot that the host holds, with `expectedRevision` and `expectedLayoutVersion`. If the stress picture has been applied, the snapshot is the stress picture and the edit continues by the default path (warm start, #723, which holds boxes of the stress drawing). If not, the snapshot is the constructive picture and the edit continues from it as it does today after `organicMethod: constructive` (the area is laid out again by the same method, or by the default if the patch leaves D's thresholds; open, 7.8). A stress request issued before the edit and answered after it is stale and discarded; the host may send it again on the new snapshot. The engine never switches a picture under an edit.

### 7.7 Acceptance first (requests and answers through `dispatch`, before code)

Written as tests in `crates/runtime/tests/` (a module of `all.rs`), run in debug once and in the `fast` profile; the same requests run in `tools/platform-parity.mjs` (native against WASM), in `server_test.py` (backend) and in the engine-client tests (browser worker). The expected answers come from the stored records and from the same request with `organicMethod: none`, not from the implementation.

1. Import with `organicProgressive: true` on a dense view of the held-out corpus (`dense-n250-d4`): answer equals the import with `organicMethod: constructive` (same geometry hash), 0 issues, 0 overlaps, 0 hits, `organicPicture: "constructive"`, `organicStressPending: true`, revision R, layout version V.
2. Follow-up `refine` with `organicStress: true` and `expectedRevision: R`, `expectedLayoutVersion: V` on that view: `applied: false`, `better: false` (the default there is invalid: 4,486 or more hits), the snapshot unchanged, V unchanged.
3. Same on `lat-10x10+1` (and the other near-planar views that failed in the record): `applied: true`, `better: true`, V+1, R unchanged; the scene equals the import with `organicMethod: none` (same geometry hash), crossings equal to the default's (32 on `lat-10x10+1`); the report gives constructive 184 against stress 32.
4. On the two views where both are valid and the constructive one wins (`lat-10x10+20`, `lat-8x14+20`: the default has 171 and 185 hits): `applied: false`.
5. A planar lattice (`lat-15x15+0`): the second request returns the default's drawing (0 crossings); `better` follows the gates, and the final picture is the default's.
6. Stale: the second request with `expectedRevision: R-1` or `expectedLayoutVersion: V-1` is refused (`stale`) and applies nothing; an edit between the two requests makes the late stress answer stale.
7. Threads 1 and 4: both requests give identical answers (hash of scene and report).
8. Native equals WASM (`platform-parity.mjs`), including `better` and the report.
9. Option omitted when off: an import without `organicProgressive` is byte-identical to today's and the default fingerprints of CLAUDE.md "Layout options" are unchanged.
10. Pinned and warm-start imports: `organicStressPending: false`; a stress request is refused or returns `applied: false` with the reason; the answer is the default path as today.
11. Idempotent and re-askable: the second request on the already replaced snapshot returns `applied: false`.
12. An area with a stress path that is not valid (hits) never replaces a valid constructive picture, whatever its crossings.

### 7.8 Measurements that accept it

On both corpora, release build, machine and revision recorded, instructions retired as the firm figure (`/usr/bin/time -l`, summed over the two requests of a view), one run per cell as in the records, with their tools: `benchmarks/results/organic-auto-default-20261223/` (`gen.mjs`, `run.mjs`, `table.py`; 44 views) and `benchmarks/results/organic-auto-nearplanar-20261223/` (27 views), the driver extended to send the second request and to take the final picture. The gates:

- **Final picture, per view, lexicographic (validity, hits and overlaps, crossings, bends): never worse than the default where the default is valid, and never worse than the constructive picture.** That is 0 failures on both corpora (the default records show 4 and 12 failures for `auto`).
- The near-planar lattices that failed (`lat-*+1`, `+5`, `+20` on 15x15 and 20x20, `disc-r10+5`, `lat-25x25+1`, `lat-30x30+1`): the final picture has the default's crossings.
- The views where the default is invalid (22 in the first corpus; `lat-10x10+20`, `lat-8x14+20`): the final picture is valid and equals `auto`'s on them (the constructive one stays).
- The dense views: the first picture (before the second request) has `auto`'s figures (for example 0 hits, 0 overlaps on the eight imports) and stays.
- The first answer of an import is no slower than `organicMethod: constructive` (instructions retired, same views).
- Fingerprints of the default unchanged (15 views at threads 1 and 4, `fingerprint_compare.py`); threads 1 and 4 identical; native against WASM (`platform-parity.mjs`).

**Cost.** Where both paths run, the two layouts' instructions add up: the constructive layout (the first answer) plus the default layout (the second). From the records: the default is 878.5e9 and `auto` 350.8e9 over the 44 views, 45.0e9 against 32.1e9 over the 27, so running both costs about the default's plus `auto`'s share on the views where the stress is run: roughly 1.3 to 1.4 times the default for the whole corpus, with the two requests in different workers or processes so the first answer waits for the constructive layout only. Views below D's thresholds run one layout. This is an estimate from stored records, to be replaced by the measurement above; no figure here is a result. A host that does not need the better picture saves the second layout by not sending the request.

### 7.9 Open questions

1. `refine` with `organicStress: true` or a separate operation; the name of the diagnostics and of the option.
2. Whole view or per area decision in the first slice.
3. A patch after the constructive picture: laid out again by D, or by the default when it leaves D's thresholds.
4. Whether the stress request should skip areas where the constructive picture is already 0 crossings (a cheap bound), saving instructions on views where the stress cannot win.
5. Whether the default of `organicProgressive` is ever on; decided by the owner on the measurement of 7.8, as in section 4 step 5.
6. Whether `organicMethod: auto` stays as a one-answer option for hosts that cannot send a second request, with its known failures documented.
