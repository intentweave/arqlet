# Organic and bus imports: share of each phase, and quality without repair (#398), 2026-12-23

Measurement only; no engine code changed. Machine: Apple M3 (8 cores), macOS 27.2.1, rustc 1.99.0, Node v24.21.0. Revision: origin/main
`ba96907a`. Build: release (thin LTO), `cargo build --release --locked -p arqlet-runtime --bin layout-command --features
benchmark-timings`, `CARGO_BUILD_JOBS=3`. The machine was **not idle**: 1-minute load average 41 to 174 (column `load` of the rows;
other agents), so the stable figure is **instructions retired** (`/usr/bin/time -l`, whole process, one run per cell, one process per
run, `scene: false`, `timings: true`). Milliseconds are single runs under that load: use them for **shares only**. No repeats, no
speed claim beyond these inputs; provisional.

Inputs (all three sets are `import` requests):

- **Synthetic organic**, `mk.mjs`: the seeded generator of `benchmarks/organic-import.mjs` (seed 722, 8 edge kinds), 200 nodes with
  200, 380, 1000, 2000 edges, and 500/1500, 1000/1000, 1000/5000, 2000/6000. (5000 nodes are refused by the bound of 2000 children.)
- **The 76-request corpus** of `organic-stress-default-722-20261216/mkall.mjs` (8 imports, then the datasets as `ds-*` and with
  `defaultStrategy: organic` as `org-*`), the one of #722 and ADR 0056.
- **Bus**: `benchmarks/bus_network.py` (seed 885), `--style bar` at 8, 32, 128 buses and `--style lines` at 10, 50, 100 lines, each
  in the strategies layered, octilinear, organic; plus the datasets `vehicle-buses(-organic)` and `can-bus`.

Variants: `default`; `norepair` = `options.organicRepair: false` (the placement stands; overlaps and line-node hits are reported);
`auto` = `options.organicMethod: "auto"` (ADR 0056). Quality from the engine's metrics (`benchmarks/eval/lib.mjs`, as `score2.mjs`):
`o` overlaps, `h` line-node hits, `x` crossings, `b` bends, `area` per node box, `g` geometry issues. Files here: `mk.mjs`, `run.mjs`
(driver), `table.py`, `totals.py`, `rows-synthetic.jsonl`, `rows-bus.jsonl`, `rows-corpus.jsonl` (raw rows). One row of the corpus
(`ds-organic-200`, default) was lost to a hung child process of the driver (stuck before reading its input, killed by pid) and
re-run alone; no other row was repeated.

## 1. Organic: where the import cost goes (default)

Share of the **layout timer** in the default (shares of single loaded runs; the instruction ratios in the last column are the firm
figure: `1 - norepair/default`, the part of the whole process the repair accounts for).

| input | instr e9 | stress | separation | repair (of it port res.) | routing | repair share of instructions |
|---|---:|---:|---:|---:|---:|---:|
| n200/200 | 2.55 | 3 % | 5 % | 28 % (15 %) | 21 % | 28 % |
| n200/380 | 22.6 | 0.4 % | 1.5 % | 93 % (62 %) | 4.6 % | 93 % |
| n200/1000 | 65.9 | 2.4 % | 0.8 % | 94 % (74 %) | 3.0 % | 94 % |
| n200/2000 | 180 | 2.0 % | 0.5 % | 94 % (78 %) | 2.7 % | 96 % |
| n500/1500 | 7.4 | 31 % | 4 % | 0.2 % | 62 % | 0 % |
| n1000/1000 | 6.1 | 70 % | 11 % | 1 % | 14 % | 0 % |
| n1000/5000 | 55.9 | 11 % | 0.8 % | 0.1 % | 85 % | 0 % |
| n2000/6000 | 79.0 | 29 % | 2.7 % | 0.2 % | 65 % | 0.4 % |
| 8 corpus imports, total | 316.7 | 3.5 % | 1.2 % | 90 % (68 %) | 5 % | 92 % |
| 68 corpus views (`ds-*`, `org-*`), total | 63.7 | 11 % | 1.5 % | 83 % (20 %) | 2.4 % | 76 % |

Reading:

- **Up to the bound of the repair (areas of up to about 300 children), the repair is the cost**: 93 to 96 % of the instructions on the
  dense 200-node inputs, 90 % on the eight imports, and still 76 % over the 68 other views of the corpus (`org-mixed-large`
  11.9e9 against 0.36e9 without it). Stress plus separation plus routing together are 3 to 8 % of the layout there.
- **From 500 children up the repair is not run to its budget** (0 to 0.4 %): the cost is the stress (up to 70 % on sparse input) and the
  grid router (62 to 85 % at 3 or more edges per child). Separation is 1 to 11 % everywhere.
- **The repair buys little on the dense inputs.** Without it (`norepair`) the eight imports keep 55,092 line-node hits and 252
  overlaps, against 46,697 hits and 162 overlaps after the repair: 15 % of the hits and 36 % of the overlaps are
  cleared for 12 times the instructions (316.7e9 against 25.8e9). On n200/2000 the default still has 28,675 hits and 73 overlaps (no
  repair: 32,808 and 100). Bends are 3 to 7 % lower without it on the imports (29,186 against 31,222), crossings 9 % lower (312k against 344k).
- On the 68 other views `norepair` has **0 geometry issues, 0 overlaps, 0 hits as the default has**; the repair's gain there is bends
  (4,215 against 4,501, 6 %) and crossings are 2.8 % higher with it (4,157 against 4,044). `org-mixed-large`: bends 150 against 219,
  crossings 1,030 against 948; `ds-organic-300`: 0 against 38 bends, 12 against 22 crossings, 12.5e9 against 2.5e9 instructions.
- The three small sparse imports with many components (advisor, workplace, awards): repair is 0 % (workplace), 13 % (awards) and 86 % (advisor) of the layout time and the default
  keeps their 30 geometry issues and 77 or 119 hits; without repair advisor has 9 overlaps.

## 2. Organic: default against `organicRepair: false` against `organicMethod: auto`

Totals over the 76 requests (instructions e9; geometry issues, overlaps, hits, crossings, bends):

| | instr | g | o | h | x | b |
|---|---:|---:|---:|---:|---:|---:|
| default | 380.4 | 592 | 162 | 46,697 | 347,926 | 35,437 |
| `organicRepair: false` | 41.2 | 902 | 252 | 55,092 | 316,186 | 33,687 |
| `organicMethod: auto` | 69.8 | 0 | 0 | 0 | 182,232 | 28,507 |

`auto` is the default path on the 68 views below the dense rule (identical answers, 63.6e9 against 63.7e9, so the repair stays 77 % of
its cost there) and the constructive placement on the dense ones (imports: 6.2e9 against 316.7e9, 0 hits, 0 overlaps, crossings 178k
against 344k, bends 24,292 against 31,222, area per node box 2.4 to 7.9 against 2.8 to 12.1). Per input see `rows-synthetic.jsonl` and
`rows-corpus.jsonl` (`python3 table.py FILE`). On the synthetic inputs `auto` has 0 hits where the default leaves 4,522 (n1000/5000)
and 9,259 (n2000/6000) with its repair not run; instructions 2.6 to 3.2 times fewer there; area 7.3 to 7.8 against 14.0 to 14.4.

## 3. Bus views

Strategy organic (the buses are drawn in the organic area; `busLine` bars plus taps), instructions e9 and phase share of the layout timer
(default):

| input | instr | stress | separation | repair | routing | bus drawing | repair share of instructions |
|---|---:|---:|---:|---:|---:|---:|---:|
| bar 8 | 0.45 | 50 % | 14 % | 0 % | 17 % | 19 % | 0 % |
| bar 32 | 2.46 | 70 % | 11 % | 1 % | 7 % | 10 % | 0 % |
| bar 128 | 6.56 | 64 % | 19 % | 0.8 % | 9 % | 6 % | 0 % |
| lines 10 | 1.65 | 9 % | 2 % | 87 % | 0 % | 0 % | 84 % |
| lines 50 | 5.40 | 36 % | 4 % | 54 % | 1 % | 2 % | 56 % |
| lines 100 | 3.24 | 47 % | 9 % | 16 % | 0 % | 9 % | 9 % |

- **Bus bars (the #885 inputs): the repair is not the expensive part.** Stress and separation are 64 to 83 % of the layout at 128
  buses, the routing 9 %, the bar and tap drawing 6 %, the repair under 1 %. `norepair` and `auto` give the same answer in instructions,
  0 hits, 0 overlaps in every variant.
- **Metro-style lines** (`--style lines`, chains of stations): the repair is 84 % of the instructions at 10 lines, 56 % at 50 and 9 % at
  100. Without it: 0 hits and 0 overlaps still, but crossings 6 against 2 (10 lines), 17 against 8 (50), 52 against 52 (100), bends 13
  against 0, 7 against 0, 14 against 12. Here the repair is the quality step that makes the lines straight, and it is cheap only because
  the view is small.
- **Layered and octilinear** have no stress and no repair: the cost is routing (45 to 49 %) and bus drawing (24 to 49 %) of 96 and 147 ms at
  128 bars; the three variants give the same answer. #885's third pass left these at exponent 1.1 and 1.5.
- `vehicle-buses`, `vehicle-buses-organic` and `can-bus` datasets: 0.04 to 0.10e9 instructions, 5 to 10 ms, all three variants identical in
  quality; nothing to plan.

## 4. Answers to the two questions

1. **Organic:** on the inputs where the import is slow (up to a few hundred children with many links), **repair plus its port resolution
   is 90 to 96 % of the cost; stress, separation and routing together are 3 to 8 %**. On larger inputs the repair is skipped and the cost
   is the stress (30 to 70 %) and the grid router (60 to 85 % above 3 edges per child), with separation under 11 %. The repair's benefit on
   the dense inputs is small (15 % of the hits, 36 % of the overlaps cleared at 12 times the instructions); on the other views it is a 6 %
   bend gain at 4 times the instructions, and 33 times the instructions on `org-mixed-large` for 69 fewer bends.
2. **Bus:** for bus bars the repair is not the cost (under 1 %); the stress is (64 %, 128 buses). Only small metro-line drawings spend most
   of their time in it, and there it does what the layout needs (0 bends). No bus-specific single pass is called for by these numbers.

## Checks

No code was changed (no fmt, test or fingerprint gate was run). Not measured: threads (the import does not use them for one area), WASM,
an idle machine, repeats, an input set held out from the one the constants of `auto` were fitted on.
