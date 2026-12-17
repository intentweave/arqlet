# Hybrid organic placement for ADR 0056: `organicMethod: "auto"`, 2026-12-17

Machine: Apple M3, macOS, rustc 1.99.0, Node v24.21.0. Revision: origin/main `b9fe6471` plus branch `organic-hybrid-0056`
(the spike of `organic-spike-0056`, then this change). Build: release (thin LTO), `layout-command` without
`benchmark-timings`, `CARGO_BUILD_JOBS=3`. The machine was **not idle** (other agents running), so the figure is
**instructions retired** (`/usr/bin/time -l`, whole process, one run per cell; instructions are deterministic; no timing claim).
Requests: the 76 requests of `organic-stress-default-722-20261216/mkall.mjs` (same `corpus.sh`, `score2.mjs`; engine
`metrics`; seed 722), written with no options (default), with `{"organicMethod":"auto"}`, and with `constructive` before and
after the straightening below. Sources here: `compare.mjs` (per-view table and totals), `table.txt` (all 76 rows; columns
default | auto | D before straightening | D after straightening). Cell format: instructions e9, geometry issues `g`, overlaps
`o`, line-node hits `h` (the engine's own routes), crossings `x`, bends `b`, area per node box `a`.

## The rule

`auto` decides per fresh organic area (no pins, no complete warm start; else the default path): the constructive placement (D of
the spike) when the area has **at least 100 children and at least 1.5 links per child** (distinct pairs, loops not counted),
else the default stress path, unchanged, with the default repair budget (`organic::auto_dense`). Fitted on the 76 requests: the
five dense inputs (a4 1.9, a8 2.5, d500 3.0, d1000 5.0, d2000 10.0 links per child; 200 and 500 children) are in; all other
areas of the corpus have fewer than 100 children or at most 1.2 links per child (the `organic-*` and `tree-*` views, 1.0 to 1.2;
the three sparse imports 0.2 to 1.1) and stay with the stress. The gap between 1.2 and 1.9 is wide, but the rule has been fitted on
this corpus and nothing else (no held-out set). The answer says `organicMethod auto (final attempt): N organic areas placed constructively, M
with the stress` in its layout diagnostics. Not the default.

## Result: `auto` against the default, 76 requests

71 of 76 answers are identical to the default (same geometry issues, overlaps, hits, crossings, bends, area; instructions within
noise). The five that differ are the five dense inputs.

| 8 import inputs | default | auto |
|---|---|---|
| advisor 200/40 | 7.16 g30 o0 h77 x42 b236 a2.8 | same (stress; residual) |
| workplace 200/110 | 0.97 g0 o0 h1 x3 b254 a4.4 | same (stress; residual) |
| awards 200/220 | 2.55 g0 o0 h121 x164 b846 a7.8 | same (stress; residual) |
| a4 200/380 | 21.50 g44 o3 h1534 x5892 b2056 a3.8 | 0.49 g0 o0 h0 x2533 b2140 a8.1 |
| a8 200/506 | 27.48 g108 o26 h4092 x9520 b2042 a3.4 | 0.47 g0 o0 h0 x4048 b2258 a5.5 |
| d1000 200/1000 | 62.89 g172 o60 h12166 x51371 b3978 a2.9 | 0.94 g0 o0 h0 x20746 b4600 a5.2 |
| d2000 200/2000 | 174.63 g238 o73 h28694 x219419 b7216 a3.0 | 2.26 g0 o0 h0 x110826 b9848 a5.6 |
| d500 500/1500 | 7.62 g0 o0 h33 x57832 b14970 a12.1 | 3.05 g0 o0 h0 x33878 b8464 a5.6 |

Totals over all 76 requests (instructions e9; geometry issues, overlaps, hits, crossings, bends):

| | instr | g | o | h | x | b |
|---|---:|---:|---:|---:|---:|---:|
| default | 370.1 | 592 | 162 | 46,718 | 348,447 | 36,220 |
| auto | 83.2 | 30 | 0 | 199 | 176,444 | 33,268 |

Acceptance: 0 overlaps and 0 hits on every dense input where the default has them (a4, a8, d1000, d2000 and d500's 33 hits): met.
Crossings (49.4 % fewer) and instructions (4.4 times fewer) not worse in total: met. Sparse views identical to the default: met
(the stress path runs unchanged). **Not met: the three sparse imports with many components** (advisor 161 components, workplace
95, awards 34) keep the default's 30 geometry issues and 77 hits, 1 hit, and 121 hits (199 hits, 30 issues in the table totals).
Their defect is the placement of many small components, not density; the constructive placement clears them (0 hits) but takes
17 to 24 times the area on advisor and workplace and 7.2 against 1.0e9 instructions on workplace, so the rule does not take them.
A component pack (shelf or rank-space) in D, or a fallback on an exhausted repair (`organicFallback`), would be the next step;
neither is done here. Bends are not worse in total (33,268 against 36,220) but higher than the default on four of the five dense
inputs (a4 +4 %, a8 +11 %, d1000 +16 %, d2000 +36 %); d500 has 43 % fewer. Area per node box is 5.2 to 8.1 against 2.9 to 3.8
on the four 200-node dense inputs (the default's small area comes with its 238 left issues and 28,694 hits) and below the default
on d500 (5.6 against 12.1). By the owner's decision this is not a blocker.

## Bends of D: before and after

Step: after the cells of a group are assigned (nearest free cell to the coarse position), moves and swaps of cells in index
order, up to 8 passes, while the cost falls (`organic::spike::straighten`). Cost of a link between two members: Manhattan distance
of their cells plus 1.5 when they share neither row nor column (an orthogonal route between them bends); a link to another group
counts the distance to a point outside the grid in that group's direction. Deterministic, no transcendental calls.

| five dense inputs | bends | crossings | hits | overlaps |
|---|---:|---:|---:|---:|
| default | 30,262 | 344,034 | 46,519 | 162 |
| D before straightening | 28,358 | 192,422 | 0 | 0 |
| D after straightening | 27,310 | 172,031 | 0 | 0 |

Bends fall 3.7 % and crossings 10.6 % on the five inputs, 0 hits and 0 overlaps kept; four inputs gain (d500 8,752 to 8,464;
d2000 10,144 to 9,848; d1000 4,926 to 4,600; a8 2,442 to 2,258), a4 loses 2 % (2,094 to 2,140). Over the 76 requests with
`constructive` forced: bends 36,026 to 34,205, crossings 198,145 to 176,641, geometry issues 9 to 5, hits 5 to 1 (the forced
method is not what `auto` runs on the sparse views). The reduction is small: the bends are made mostly by the router around the
grid of boxes, which this step does not change. Not tried: choosing the port side by the grid direction, fewer detours in the
router; the 7-minute release builds limited this record to one variant.

## Checks

- Default fingerprints: **13 of 13 identical** against `fingerprints-20261216-default-0.18.0.jsonl` (`target/release/bench`, 13
  small datasets, `--limit 100 --threads 1,4`, `benchmarks/fingerprint_compare.py`); `synthetic-2k` and `layerweave-code` not run.
- `threads` 1 against 4: identical on `auto` (test `organic_hybrid::auto_is_identical_for_any_thread_count`, boxes and routes; the
  organic placement uses no threads) and as two cases of the parity run.
- WASM parity: `ARQLET_PARITY_PROFILE=fast node tools/platform-parity.mjs </dev/null`: **243 of 243 identical** (after the review fixes and the merge of main; 240 of 240 before) between native and
  WASM on darwin-arm64, with four new cases (auto on a dense view on 1 and 4 threads, `constructive`, `auto` on a sparse view).
- Tests (`--profile fast`, `-p arqlet-layout -p arqlet-runtime -p arqlet-model -p arqlet-routing`): all pass; the new tests
  (`crates/runtime/tests/organic_hybrid.rs`, `auto_dense` and `constructive` in `organic/spike.rs`) also pass in the debug profile.
- Contracts regenerated (`OrganicMethod` has `auto`); `docs/configuration.md`, `docs/specification.md` and a changelog fragment
  updated. The code uses `sqrt` and total orders only, `u64` for the density test, `BTreeMap`/`BTreeSet` throughout.

## Caveats

- The rule is fitted on one corpus; one request per cell; instructions only; no wall-clock claim; no WASM timing.
- The repair budget under `auto` is the default's 200,000 scans also on the dense areas (the spike's `constructive` used 1,500): the
  dense inputs use 0.5 to 3.1e9 instructions, so the repair is not the cost there. `reserved` is not part of `auto`.
- Pinned areas, continuations and warm starts use the default path.

## Review fixes (PR #940), same day

Numbers above are from the build after these changes; the 76-corpus run was repeated (auto, and `constructive` forced).

1. **Group separation.** `place_groups`: up to 30 rounds of pairwise separation of the group rectangles, then a sweep for
   overlaps, then, if any remain, a shelf pack of the rectangles (rows about `sqrt(2 * area)` wide, `GAP` apart): disjoint by
   construction. Inside a group the cell pitch is the largest box plus `GAP`, so boxes cannot overlap there either; the leaf
   `separate_overlaps` that follows then has nothing to move. Tests: 5, 12, 30 and 50 groups, boxes of three sizes, no overlap
   after snapping to grids of 0, 8 and 24; the fallback alone (40 rectangles on one centre, 0 rounds); loops, a link and its
   reverse, components, isolated nodes, one node.
2. **`auto_dense`** now counts distinct undirected pairs (a link and its reverse once); test: a ring written in both directions
   (200 directed, 100 distinct pairs) is not dense. The rule decisions on the 76 requests are unchanged (the same five areas
   are constructive; 71 answers identical to the default).
3. **Bound of `straighten`.** A member tries only the cells within 3 cells of its own (work per group at most
   `8 * members * 49 * degree`). Measured (ignored test `bound_at_ten_thousand_nodes`, `--profile fast`, one run, machine under
   load, wall time): 10,000 nodes with 38,450 distinct links (mean degree 7.7): the whole constructive placement 1.2 s; one
   group of 200 members with mean degree 20, the worst case: 52 ms (at most 50 such groups at 10,000 nodes). No instruction
   count (the harness counts whole processes). The bound changed the answers of the five dense inputs slightly (crossings
   174,811 to 176,444 in total over the 76, bends 33,244 to 33,268). Areas are bounded to 2,000 children by
   `check_organic_areas`, so 10,000 is a bound of the function, not reachable through a view.
4. **Tests added:** constructive and `auto` on a pinned area and on a warm-started area give the default's answer; `auto` on a
   grid equals `constructive` for a dense area and the default for a sparse one; nested containers (two dense containers in an
   organic root: 2 constructive, 1 stress, no geometry issue). Default byte-identity beyond fixtures: the 13 fingerprints
   (`bench`, `--limit 100 --threads 1,4`, 13 of 13 identical) and the 71 identical answers of the corpus.
5. **Diagnostic** says `organicMethod auto (final attempt): N ... M ...`: counted in the layout that is returned, not in the
   attempts abandoned by `organicForces` or `organicFallback`.
