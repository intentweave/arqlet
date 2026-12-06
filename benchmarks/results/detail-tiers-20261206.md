# Detail tiers: the estimate and what `auto` chooses (#460 step 2, 2026-12-06)

Options `levelOfDetail.detail` (`"auto"` | `"full"`) and `detailTargetMs` (default 250), provisional, off. Raw rows:
[detail-tiers-20261206.jsonl](detail-tiers-20261206.jsonl). Driver: `crates/runtime/examples/dense_view.rs`
(`dense_view lay synthetic:N OPTIONS SAMPLES LABEL`, now also printing `Snapshot.detail`), seed 1.

Machine and method: Apple M3 (8 cores), macOS 26, **shared** (1-minute load 2.7 to 4.4), rustc 1.99.0, `cargo build --release`
(thin LTO) of origin/main `bd71b51` plus this change. Single-threaded layout. "layout" is `timings.layout` (median of 3 samples,
1 for the 500k and the two `depth0` rows); "import wall" is the whole import (parsing, structure, the search over divisions, the
first view, layout). Times carry the 2 to 3 times uncertainty of a loaded machine.

## The estimate

**T̂ = 30 µs · B + 1 µs · R^1.81**, B the boxes (leaves and collapsed containers) and R the routes (one per pair of ends) of the
candidate view; integer microseconds, the power through `libm` (`PortableMath::p_powf`), saturating `u64`; a pure function of
B and R (`arqlet_model::detail::estimate_us`).

Fit: least squares in log space over the 71 rows with R of at least 50 of `dense-view-layout-20261205.jsonl` (without the
noisier pass-1 rows the dense family is 0.5 to 1.6 times the measurement), `edges-budget-20261206.jsonl` and its `-v2` file
(`fit.py` in the job folder, reproducible from those files): free fit B coefficient 20 µs, exponent 1.9, rms of ln 0.72; the
rounder constants above have rms of ln 0.79, ratio estimate/measured 0.41 to 10.2 over all 71 rows (the over-estimates are the
structured code-index graph, 3 to 10 times, and the two views drawn partly as stubs). The model of #459 (0.37 ms · B + 0.14 µs ·
R²) has rms of ln 0.94 and ratios 0.30 to 16 over the same rows; its box coefficient was fitted on dense views where the box
term absorbs crossing cost, while flat graphs measure 9 to 30 µs a box (edges-budget, box-only series), hence 30 µs.

Ratio estimate / measured layout on the new runs (the estimate of the view as drawn, `detail.estimateMs`):

| label | options | boxes | routes | T̂ | layout | ratio |
|---|---|---|---|---|---|---|
| full-depth0-100k | `depth 0` | 432 | 17,682 | 48.8 s | 49.0 s | 1.0 |
| full-depth0-19k | `depth 0` | 83 | 2,279 | 1.20 s | 1.36 s | 0.88 |
| full-n100-e1000-100k | `{nodes 100, edges 1000}` | 97 | 514 | 84 ms | 91 ms | 0.93 |
| full-n200-e1500-100k | `{nodes 200, edges 1500}` | 196 | 1,359 | 475 ms | 262 ms | 1.8 |
| full-n300-e3000-100k | `{nodes 300, edges 3000}` | 299 | 2,034 | 982 ms | 421 ms | 2.3 |
| full-bind-100k | `{nodes 1000, edges 3000, bind}` | 559 | 3,000 | 1.98 s | 610 ms | 3.3 |
| auto-100k | `auto` | 221 | 913 | 235 ms | 146 ms | 1.6 |
| auto60-100k | `auto`, 60 ms | 98 | 413 | 57 ms | 69 ms | 0.83 |
| auto1000-100k | `auto`, 1000 ms | 374 | 2,034 | 984 ms | 424 ms | 2.3 |
| auto-500k | `auto` | 656 | 902 | 240 ms | 128 ms | 1.9 |
| auto-19k | `auto` | 938 | 909 | 250 ms | 102 ms | 2.4 |
| auto5000-19k | `auto`, 5000 ms | 4,109 | 4,960 | 4.99 s | 2.37 s | 2.1 |

Ratio 0.83 to 3.3 on these 12 runs (1 for the dense 100k core; the over-estimate is on views with fewer crossings per R², as in
#459). Dense views are not under-estimated by more than a factor of 1.2 here; under load add up to 2 to 3 times, which is why the
target is "about 250 ms".

## What `auto` chooses (default target 250 ms, `synthetic`, seed 1)

| source | tier result | boxes | routes drawn | source edges | communities | hub stubs | T̂ | layout | import wall |
|---|---|---|---|---|---|---|---|---|---|
| 100k (99,792 nodes) | within target | 221 | 913 | 118,168 | 16 | 46 | 235 ms | 0.15 s | 1.7 s |
| 500k (499,884 nodes) | within target | 656 | 902 | 591,920 | 7 | 57 | 240 ms | 0.13 s | 12.6 s |
| 19.2k | within target | 938 | 909 | 22,679 | 10 | 50 | 250 ms | 0.10 s | 0.37 s |

Without the tier the 100k first view under `{nodes 1000, edges 3000}` has 432 boxes and 17,682 routes and takes 49 to 51 s (T̂ 48.8 s
by the model, reported by `full-depth0-100k` with `warning: slow`). Every row of `auto` is within its target by the estimate; the
measured layout is at most the estimate times 1.2 and mostly 0.4 to 0.6 of it. `hubRefs` stages in here: on these graphs the search found no division whose view fits (the cheapest candidate stays over the target by the estimate), so the edges of the hubs of that view are drawn as stubs. They are listed in `Snapshot.hubRefs`, counted in `detail.hubRefs`, and the routes drawn are the others. I did not measure why no division fits (the communities of the code are Louvain's, not tuned to the target); a finer search is an open point.

The cost of the search is in the import wall: 12.6 s at 500k against 3.9 s of `edgesBindCommunities` at `{nodes 1000, edges 3000}`,
because the estimate target is tighter, so more thresholds are prepared (each is a selection, a structure and a first view).
A cheaper search (bisection over thresholds, or counting before preparing) is an open point.

## Byte identity of the default path

The option is omitted when off and the snapshot field too (test `the_options_off_leave_the_snapshot_without_a_trace`;
`full_keeps_the_view_and_reports_the_estimate` shows the tier `full` changes nothing but the report and the option itself).
Release `bench` with `benchmark-timings`, the 15 views of `fingerprints-20261202-default-0.13.0.jsonl` at threads 1 and 4 (`--limit 100 --reps 1 --threads 1,4`): `fingerprint_compare.py` says `summary: identical 14, input changed 1` (`layerweave-code`, the known dataset drift). Native and WASM answers of an `auto` import (150 packages, 2,100 edges) are byte-identical. The estimate depends only on B and R.

## Re-measure after the review fixes

`auto-100k-v2` (last row of the jsonl): 913 routes, T-hat 235 ms, layout 0.147 s, import wall 1.76 s, 16 communities, 46 stubs: the same view as `auto-100k` (0.146 s, 1.74 s). Fingerprints again 14 of 15 identical (layerweave-code: known dataset drift). The report now counts `boxes` as the view shows them (199 in `detail`; the snapshot has 221 boxes with the frames of open containers).
