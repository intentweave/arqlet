# Force simulation: `rest` with straight routing (#1086)

Follows `simulate-20261222.md` (slices 4 and 5), which refused `rest` for straight routing. Driver: `crates/runtime/examples/simulate_cost.rs` (views `ladder-N` from its own seeded generator, with `defaultRouting: straight`; `organic-300` is `benchmarks/datasets/organic-300.json`, straight). One session per view: import (organic import is the reference), a simulation cooled for 56 steps, `rest`.

## Setup

- **Machine:** Apple M3, 8 cores, 16 GiB, macOS (Darwin 27.2.0), rustc 1.99.0. `--profile fast`, native only. WASM and `--release` not run.
- **Revision:** f6db874b (origin/main) plus the working tree of branch `force-rest-straight-1086`, committed with this file.
- **Load:** the machine was shared by many agents; the 1-minute load average was 40 to 90 during the runs below (up to 700 later). Milliseconds are therefore upper bounds and noisy; hits, crossings and bends do not depend on the load.
- **Seed and options:** simulation seed 1, default `SimOptions::organic`; the view's options are the defaults.

## Cause (evidence)

1. **Ports.** On ladder-100 the repair reported 0 conflicts for a pass while the routes of the same boxes passed through two nodes. For edge e29 the repair's ends were the bottom centre of its source and a point of the top side of its target; the routes were drawn from the left centre to the right centre. The repair resolves ports with `options.layeredConstruction` of the pipeline the layout selected (off: a view without a ranked area does not use the layered pipeline), the routes of straight edges (`styles::apply_straight_edges`) with the snapshot's options (on, the default). Two port rules, two sets of segments. Organic import has the same mismatch (its 3 and 4 hits on the ladders); `rest` now keeps the option off in its result for such a view.
2. **Budget.** An organic area above the dense bound is placed by the scalable stress, and the repair of that gets 1,500 scans (it assumes the refinement pushed the boxes off the lines). A held warm start runs no refinement: at 400 boxes the repair stopped after 1 move with 13 to 184 conflicts left (`exhausted`). With the full budget (200,000 scans) it made 5 moves per pass.
3. **Density.** The frame has 186 conflicts at 400 boxes (organic import: 14), more than one-node trial moves clear in a scan budget (each move tries up to 96 positions of each node of the conflicts). Pushing the boxes off the lines first (`clear_lines`: the refinement's edge push and collision, no springs) leaves the repair 0 to 5 conflicts at 400. In the denser frame of 500 boxes the push does not come to rest (it moves a box into the way of another line), so the drawing is spread out about its centre (1.1 to 2 times) until it does.

## Result (straight routing, one `rest`, same views)

| view | rest ms | passes | farthest move | lines through nodes (organic / rest, before this change) | crossings (organic / rest, before) | bends (organic / rest, before) | overlaps | issues |
|---|---|---|---|---|---|---|---|---|
| ladder-100 | 10 | 1 | 53 | 0 / 0 (before 1 after 4 passes) | 2 / 1 | 0 / 0 | 0 | 0 |
| ladder-200 | 191 | 1 | 456 | 1 / 0 (before 3) | 8 / 7 | 0 / 0 | 0 | 0 |
| ladder-400 | 3,452 | 1 | 1,078 | 3 / 0 (before 108) | 35 / 44 (before 40) | 7 / 0 (before 29) | 0 | 0 |
| ladder-500 | 8,017 | 1 | 3,221 | 4 / 0 (before 293) | 60 / 81 (before 61) | 1 / 0 (before 42) | 0 | 0 |
| organic-300 | 5,240 | 1 | 630 | 0 / 0 | 12 / 21 (before 32) | 0 / 1 (before 73) | 0 | 0 |

Rows are the last full run of the final algorithm (load 71 to 77 at 300 to 500 boxes; ladder-100 and 200 at load 76, hence 10 and 191 ms; at load 24 they took 14 and 67 ms in an earlier run of the same code). "Before" is `simulate-20261222.md` (taken before the refusal). `farthestMove` is measured from the frame, so it includes the spread of the push (3,221 at 500 boxes).

## Findings

- **Hard gates met:** 0 lines through nodes, 0 overlaps, 0 issues, complete routes from source to target on all five views (the acceptance test also runs the 30-box view with cycles, a self-loop and parallel edges, and checks thread-count identity).
- **Crossings are not at organic import's from 300 boxes** (21 against 12 at organic-300, 44 against 35 at 400, 81 against 60 at 500), though below the earlier rest numbers. The frame itself is the main part: its straight chords cross 51 times at 400 boxes against 37 in organic import's drawing (chord count, measured in the repair before it ran), and the repair kept it there (51 after) once crossings count as a move's second key (104 without). So the remaining excess is the simulation's drawing, not the finish; closing it needs the simulation to account for crossings, which is not part of this change. At 100 and 200 boxes rest has equal or fewer crossings than organic import.
- **Time.** Before: 3.1 s at one 300-box view and 220 to 362 ms on the ladders (the repair stopped early). The 3.1 s was the repair: scans of the trial moves (the budget `exhausted`), not the finish's own code. Now 3.5 to 8 s at 300 to 500 boxes under load 70 (one pass; the push and the repair were not timed apart), most likely the repair's scans of the conflicts the push leaves (the same code took 14 ms at 100 and 67 ms at 200 boxes at load 24). No instruction counts were taken (no idle machine); the time of `rest` at 300 and more boxes remains a number to bring down. A frame of 500 boxes with straight routes is not interactive.
- **Orthogonal routing is unchanged** (the push, `directedRepair` and the pass limit apply only when the view's routes are not laid out orthogonally; the full-budget rule applies to `organicWarmStart` with `scalableStress`, both off by default).
- **Not run:** WASM, `--release`, an idle machine, the benchmark views other than organic-300, the default fingerprints (no shared default path changed: `directedRepair`, `organicWarmStart` and `scalableStress` are off by default, the new chord key is used only with `directedRepair`).
