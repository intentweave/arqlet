# `localToggleAuto`: the rule that decides per toggle (#440, ADR 0037, sixth measurement), 2026-12-06

Machine: Apple M3 (8 cores, 16 GB), macOS, rustc 1.99.0, `cargo build --release` (thin LTO), base origin/main `ea69213` plus the change of this
branch. **The machine was loaded**: another process (a 1M import) ran at the same time and the 1-minute load average was 3 to 70 (per-run lines in
`local-toggle-auto-20261206.jsonl.load`), so times are noisy; outcomes (local, declined, not attempted) are deterministic. Driver:
`crates/runtime/examples/toggle_default.rs`, configuration `rule-lift` (`localToggleAuto`, `liftEdges: true`; the fresh layout of the same view state is the
reference), sampled containers every k-th by id (offset 0; 24k open-all offset 1), two toggles per container (expand, collapse). Rows:
`local-toggle-auto-20261206.jsonl` (status `not-attempted` = the rule said no and the toggle is the full layout). The rows of the small views and of 12k were
measured with the upper bound at 2.0 s; the bound was then set to 2.2 s to take in 24k collapsed (no row of the other scenarios has an estimate between 2.0 and
2.2 s, so their outcome is the same), and 24k collapsed was measured with 2.2 s.

## The rule

`arqlet_model::detail::local_toggle_rule(boxes, routes)`: attempt the local path (as `localToggle` + `localToggleWiden`) when the estimated full layout of the
new view, `estimate_us(boxes, routes)` = 30 us * B + R^1.81, lies in `[200 ms, 2.2 s]`; plus the conditions the local path has anyway (view lifts its
edges, at least `liftEdgesFrom` edges between non-siblings). Above and below the window the toggle is the full layout of today, byte for byte.

Evidence per threshold (estimate computed from the recorded rows of `idle-round-20261206-a.jsonl`, boxes = `visible`, routes = `edges`):

| scenario | estimate | outcome of the idle round (always trying) |
|---|---|---|
| synthetic-2k/3k collapsed, open1, layerweave-code collapsed, open1 | 0 to 150 ms (full layout 5 to 73 ms) | local 93 to 98 %, saves 1 to 60 ms a toggle; below the window |
| synthetic-12k collapsed | 293 to 306 ms | 98.8 % local, 17.8x faster, chain 0.07 |
| synthetic-12k open1 | 590 to 610 ms | 96.7 % local, 12.8x, chain 0.25 |
| synthetic-24k collapsed | 2.06 to 2.09 s | (not in the idle round) this run: 95.0 % local, chain 0.14 |
| layerweave-code open-all | 2.39 to 2.90 s | 91.4 % local, chain **1.27**, 30 % of the local toggles slower than full |
| synthetic-2k open-all | 0.84 to 0.91 s | 96.6 % local, chain 0.71 |
| synthetic-3k open-all | 1.33 to 1.52 s | 96.6 % local, chain 0.43 |
| synthetic-12k open-all | 21 to 22 s (estimate; measured full 2.9 s) | 78.1 % local, 35 declines of 160, each about one more full layout; chain 0.85 |
| synthetic-24k open-all | 26 s (measured full 5.0 s) | 67.2 % local, 19 declines of 58; chain 0.73 |

- Lower bound 200 ms: "a few hundred ms" of the owner; the smallest scenario that pays clearly (12k collapsed) is estimated at 293 ms; the views below save at most
  60 ms a toggle and had bends 1.11 of the fresh layout in small views (ADR 0037, first measurement).
- Upper bound 2.2 s: lies between 24k collapsed (2.09 s, in) and layerweave-code open-all (2.39 s, out). It is **thin on both sides**: nothing was measured
  between 2.2 and 2.4 s, and it is a bound on the estimate (which over-estimates structured views by 3 to 10 times, `idle-round-20261206.md`), not on the
  real time. The views above it that were measured (everything open, 3 700 to 11 400 routes) decline 9 to 33 % of their toggles at a cost of one full layout
  each, or gain nothing.
- Not used: share of open containers or depth (the estimate separates the same cases with one number); the touched area's routes (in every measured view
  the touched areas hold nearly all routes; the cost of a decline is the work budget, which is fixed, not the area). No cheap fact known before the
  attempt separated the declining containers from the others inside one dense view (the declines depend on the container: both expand and collapse, depth 0 to 2).

## Simulation on the recorded rows (idle round, 1220 toggles, 13 scenarios)

Rule attempts 596 of 1220 toggles; of these 97.5 % are local. Of the 85 declines of the always-trying configuration 70 are not attempted any more.
Chain time = sum of `msOn` (attempted) or `msOff` (not attempted), over the sum of `msOff`; "always" is the idle-round configuration.

| scenario | toggles | attempted | local of attempted | declines avoided | chain, rule | chain, always |
|---|---|---|---|---|---|---|
| synthetic-12k collapsed | 240 | 240 | 98.8 % | 0 | 0.07 | 0.07 |
| synthetic-12k open1 | 240 | 240 | 96.7 % | 0 | 0.25 | 0.25 |
| synthetic-12k open-all | 160 | 0 | - | 35 | 1.00 | 0.85 |
| synthetic-24k open-all | 58 | 0 | - | 19 | 1.00 | 0.78 |
| layerweave-code collapsed / open1 | 58 + 58 | 0 | - | 3 + 4 | 1.00 | 0.37 / 0.30 |
| layerweave-code open-all | 58 | 0 | - | 5 | 1.00 | 1.27 |
| synthetic-2k collapsed / open1 | 58 + 58 | 0 | - | 1 + 1 | 1.00 | 0.32 / 0.25 |
| synthetic-3k collapsed / open1 | 58 + 58 | 0 | - | 1 + 1 | 1.00 | 0.23 / 0.28 |
| synthetic-2k open-all | 58 | 58 | 96.6 % | 0 | 0.71 | 0.71 |
| synthetic-3k open-all | 58 | 58 | 96.6 % | 0 | 0.43 | 0.43 |

## Measured with the driver (`rule-lift`, loaded machine)

Chain = total time of all toggles of the scenario with the rule over the fresh layouts of the same view states (two runs of the same code on a loaded machine
differ by several percent: the not-attempted rows, which are the same work as the reference, read 0.93 to 1.08).

| scenario | toggles | attempted | local of attempted | declined | chain | local toggles slower than full |
|---|---|---|---|---|---|---|
| synthetic-12k collapsed | 80 | 80 | 98.8 % | 1 | 0.07 | 0 |
| synthetic-12k open1 | 80 | 80 | 97.5 % | 2 | 0.24 | 2 of 78 |
| synthetic-12k open-all | 40 | 0 | - | 0 | 0.98 | - |
| synthetic-24k collapsed | 40 | 40 | 95.0 % | 2 | 0.14 | 0 |
| synthetic-24k open1 (first 2 toggles; run stopped) | 2 | 0 | - | 0 | 0.99 | - |
| synthetic-24k open-all (3 toggles; run stopped) | 3 | 0 | - | 0 | 1.04 | - |
| layerweave-code collapsed / open1 / open-all | 58 each | 0 | - | 0 | 1.00 / 1.00 / 1.00 | - |
| synthetic-2k collapsed / open1 | 58 each | 0 | - | 0 | 1.01 / 1.00 | - |
| synthetic-2k open-all | 58 | 58 | 96.6 % | 2 | 0.62 | 5 of 56 |
| synthetic-3k collapsed / open1 | 58 each | 0 | - | 0 | 1.00 / 1.00 | - |
| synthetic-3k open-all | 58 | 58 | 96.6 % | 2 | 0.41 | 0 |

The 24k open1 and open-all runs were stopped after a few toggles (the machine was at load 20 to 70 and the rule skips them, so the toggle is the
full layout and its output is the default's, which the runtime test pins); 12k open-all ran 40 toggles (20 containers).

## Against the targets

- Chain time at most the full layout in every scenario: yes (0.07 to 0.62 where attempted, 1.00 where not; the 0.93 to 1.08 readings of the not-attempted
  rows are load noise, the work is the same).
- No scenario worse than today's default: yes (not attempted = the default's output and work).
- Local share of attempted toggles at least 90 %: 95.0 to 98.8 % in every attempted scenario (97.5 % over the 596 attempted toggles of the recorded rows).
- Price: the dense open-all views (12k 22 % declined, 24k 33 %) keep the full layout instead of the 0.85 and 0.78 chain of always trying, and the small
  views give up 1 to 60 ms a toggle.
