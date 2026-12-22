# Organic import time on dense inputs (#722): re-check of the 2026-12-19 sweep at 8013ceee, 2026-12-22

Measurement only; no code changed. Machine: Apple M3 (8 cores), macOS 27.2.1, rustc 1.99.0, Node v24.21.0. Revision:
origin/main `8013ceee`. Build: release with `--features benchmark-timings` (thin LTO), `layout-command < request` under
`/usr/bin/time -l`, one process per run, `scene: false`, `timings: true`. Inputs: the seeded generator of
`organic-time-722-20261219/sweep.mjs` (seed 722, 8 edge kinds as aspects, `defaultStrategy: "organic"`), the stand-ins
n200/380 and n200/1000. One repeat each. The machine was **heavily loaded** (1-minute load 108 to 119 while measuring, other
agents), so only instructions retired and the answer hash are stable; real time (6 to 20 s) is not usable.

| input | threads | instr e9 | user CPU s | layout ms | repair ms | of that port res. ms | routing ms | stress ms | placement ms | separation ms | answer hash |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| n200/380 | 1 | 21.57 | 1.95 | 6625 | 6156 | 4017 | 348 | 31 | 116 | 82 | 52f3ff1a7a874a78 |
| n200/380 | 4 | 21.55 | 1.87 | | | | | | | | 52f3ff1a7a874a78 |
| n200/1000 | 1 | 63.08 | 5.56 | 19838 | 18578 | 13924 | 719 | 367 | 531 | 158 | 25d0be06d3cd170e |

(Phase milliseconds are inflated by load, about 3x the CPU time; the shares are what counts.)

## Phase shares

- n200/380: repair 93 % of the layout, port resolution 65 % of the repair (61 % of the layout); routing 5 %; stress 0.5 %;
  placement 1.8 %; separation 1.2 %.
- n200/1000: repair 94 %, port resolution 75 % of the repair (70 % of the layout); routing 3.6 %; stress 1.8 %; placement 2.7 %;
  separation 0.8 %.

Instructions agree with the sweep of 2026-12-19 (21.4e9 and 62.7e9) within 1 %; the answer is identical for threads 1 and 4.
The full sweep (16 inputs, instructions, phases up to n2000/20000) is `organic-time-722-20261219.md`; its table still holds.
Overlap removal (separation) is never the cost; routing dominates only from about 1000 nodes with 5 edges per node, where the
repair has nothing left to do.

## No speedup built

The dominant phase is the repair's port resolution on dense 200-node inputs (up to 70 % of the layout), already cut 2.2x to
2.6x on 2026-12-16 (`organic-dense-722-20261216.md`). What remains is the per-port strings of `ResolvedPort` (four allocations
a port) and the sort inside `PortContext::resolve_rest`, and the 200,000-scan budget that these inputs spend completely. A
byte-identical gain there needs a changed `ResolvedPort` (a model type, used in constructive, local_toggle and the snapshot),
too wide to verify here at load above 100 (a release build took 6 minutes); a symbol-level profile was not obtained (the
`sample` of the stripped binary ended after the run). Not built, so the fingerprints, workspace tests and parity were not run.

## Follow-up proposals (output would change, or a larger change; for the owner)

1. Fewer repair scans: stop the repair after a fixed number of rounds without progress, or weight the scan budget by cost
   (a scan costs about 5x more at 2000 edges than at 380). Share it would save: up to 90 % of the layout of the dense
   200-node inputs (repair is 93 to 94 %), changes output, so behind an option.
2. `organicMethod: auto` already answers dense 200-node inputs in 0.05 to 0.2 s (`organic-time-722-20261219.md` section 3); the
   open question is the default, not engineering.
3. Interned or index-based `ResolvedPort` (pure, port resolution is 61 to 70 % of the layout on these inputs; the share a
   zero-allocation resolution could save is not measured; first take a symbol-level profile on an idle machine).
4. Routing (grid router heap, 70 % from 1000 nodes with 5 edges per node): a pure speedup needs the Dijkstra tie order kept.

Not run: fmt, check, tests, parity, changelog (no code changed); the 5K inputs; an idle machine; Node and WASM.
