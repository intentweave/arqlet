# fixedBlocks: a patch that keeps the untouched containers as blocks in the placement (#257 step 3, ADR 0035, measurement)

Date: 2026-12-03. Machine: Apple M3, macOS (Darwin 25.0.0), rustc 1.99.0. Revision: 4bbbc47 (merge of origin/main into
fixed-blocks-257) plus the uncommitted changes that this file is committed with. Single process, native, threads 1 (the
layout's own).

Load: the machine was shared with other agents. Load average 16 at the start of the release run, 50 to 85 during its second half,
so the release table below has rows inflated by a factor 2 to 3 (see the notes); the first runs of each series (3000 nodes,
`OneInFile` and `OneAcross`) ran at a load of 5 to 16 and are the usable ones. The three variants of a sample run one after
the other in one process, so the ratios inside a row are better than the absolute times. No speed claim beyond "the placement
is 3 to 4 times faster, the whole patch 20 to 25 % faster than today's `stableOrder` patch, routing unchanged" rests on this.

## What was measured

`target/release/examples/border_contract patchtime synthetic N SAMPLES` (`BC_PATCH` = patch kind, default `OneInFile`), built with
`cargo build --release -p arqlet-runtime --example border_contract --features benchmark-timings --locked`. The synthetic nested
graph of the driver (2772 and 11 781 nodes drawn, seed of the driver fixed). The earlier drawing is an import with
`stableOrder` and `fixedBlocks`. The patched graph is laid out three ways, in one process:

- `import`: `compute(patched, None)` with default options (the reference for quality).
- `stable`: `compute(patched, Some(earlier), all nodes)` with `stableOrder` (today's patch with that option: every node placed
  again).
- `fixed`: the same with `fixedBlocks` too.

Commands (raw lines: `fixed-blocks-20261203.jsonl`, one JSON line per variant and sample):

    for k in OneInFile OneAcross TenSpread RemoveAcross; do BC_PATCH=$k target/release/examples/border_contract patchtime synthetic 3000 3; done
    BC_PATCH=OneInFile target/release/examples/border_contract patchtime synthetic 12000 3
    BC_PATCH=OneAcross target/release/examples/border_contract patchtime synthetic 12000 2

`ms` is the whole `compute_counted` call, `placementMs` and `routingMs` the engine's phase timers (routing: plan, growth,
construction, finalization), crossings, bends and line-node hits `published_metrics` of the result.

## Results (means over the samples; ms, crossings, bends)

| graph | patch | variant | ms | placement | routing | crossings | bends | line-node hits |
|---|---|---|---|---|---|---|---|---|
| 2773 | OneInFile | import | 1114 | 421 | 512 | 29973 | 11144 | 0 |
| 2773 | OneInFile | stable | 1228 | 417 | 501 | 29845 | 11087 | 0 |
| 2773 | OneInFile | **fixed** | **919** | **116** | 491 | 29845 | 11045 | 0 |
| 2773 | OneAcross | import | 1053 | 368 | 482 | 29943 | 11145 | 0 |
| 2773 | OneAcross | stable | 1170 | 399 | 471 | 29961 | 11097 | 0 |
| 2773 | OneAcross | **fixed** | **874** | **111** | 464 | 29960 | 11055 | 0 |
| 2782 | TenSpread (load 40 to 80, inflated) | import | 1050 | 383 | 522 | 29814 | 11185 | 0 |
| 2782 | TenSpread | stable | 3581 | 940 | 2007 | 29891 | 11137 | 0 |
| 2782 | TenSpread | fixed | 1692 | 267 | 898 | 29891 | 11114 | 0 |
| 2772 | RemoveAcross (load 40 to 80, inflated) | import | 2622 | 952 | 1283 | 29913 | 11135 | 0 |
| 2772 | RemoveAcross | stable | 4647 | 1466 | 1872 | 29789 | 11070 | 0 |
| 2772 | RemoveAcross | fixed | 2878 | 382 | 1554 | 29789 | 11029 | 0 |
| 11782 | OneInFile (load 50 to 85, inflated) | import | 19238 | 5328 | 5099 | 463900 | 48747 | 0 |
| 11782 | OneInFile | stable | 39568 | 22917 | 7127 | 463901 | 48755 | 0 |
| 11782 | OneInFile | **fixed** | 16641 | 1488 | 8385 | 463900 | 48575 | 0 |
| 11782 | OneAcross (load 50 to 85, inflated) | import | 40258 | 14844 | 13171 | 471714 | 48852 | 0.5 |
| 11782 | OneAcross | stable | 38079 | 15061 | 11604 | 464514 | 49001 | 0 |
| 11782 | OneAcross | fixed | 42092 | 4122 | 21209 | 464509 | 48825 | 0 |

The release table's 12 000 rows are too disturbed by the load to give a time (the `stable` row's placement of 22.9 s against 5.8 s in
the other rows is such an artefact); only the placement ratio of `fixed` to `import` (about 1:4 to 1:3.6) is usable. A quiet
rerun at 12 000 nodes is open.

Reading, without over-reading the noisy rows:

- Placement: 3000 nodes 416 to 116 ms (0.28 of `stable`) for a patch inside one file or with one cross edge; 12 000 nodes 5.3 s (import) to 1.5 s (`fixed`) under load. It stays above zero for the hierarchical sweep over all plans (about 30 ms at 2772
  nodes), the second placement pass for the touched containers, and `border_alignment` (14 ms), which are global.
- Whole patch, quiet series (3000, load 5 to 16): 919 and 874 ms against 1228 and 1170 ms for `stable` (about 25 % less) and
  1114 and 1053 ms for an import (about 17 % less). Not the goal of "a small patch is much faster than an import": routing is
  about half of it and unchanged.
- Quality: line-node hits 0 everywhere (the import has 0.5 on one 12 000 row). Crossings of `fixed` equal those of `stable`
  in 4 of 6 series and are within 0.0 to 0.3 % of the import's (OneAcross 3000: 29960 against 29943, +0.06 %; TenSpread: 29891
  against 29814, +0.26 %). Bends are 0.4 to 0.9 % below the import's and 0.4 to 0.5 % below `stable`'s. An edge across
  containers raises the crossings by up to 0.7 % in the other single runs of the first measurement (fast profile, 3 samples).
  So "never above the import" holds for hits and bends and not strictly for crossings; the runtime's gate compares with the
  earlier drawing (2 % plus room per changed edge), not with an import, which the engine does not compute.

## Where the time went on the way (explains the design)

- Without the earlier plans' port offsets, lane offsets and lanes (not kept in `layeredPlans`) a patch drew 18 % more bends
  (13 100 against 11 100): `placementPlans` stores them.
- Reusing the grown `boxes` as the start of the placement gave the same numbers, so the growth is not the cause there; the
  pre-growth boxes are kept anyway (`placementBoxes`) because the growth is additive on the grown geometry.
- A backward-edge rebuild (`backward_between`), which the synthetic graph has, placed the whole view again with
  `full = true`, which made the first partial pass pointless: it is partial now (the plans of the blocks hold the border ranks).
- The hierarchical sweep copied all plans before it ran (120 ms at 2772 nodes); it now copies the ranks only.

## Defaults unchanged

Fingerprints: the 15 views of `benchmarks/run.sh` (limit 100, `bench --reps 1 --threads 1,4`, release with `benchmark-timings`,
the datasets of the main checkout copied into the worktree), compared with
`benchmarks/results/fingerprints-20261202-default-0.13.0.jsonl` by `benchmarks/fingerprint_compare.py`: `summary: identical 15`.
This includes the sweep change (the rank copy instead of the plan clone).

## Not measured

Routing reuse (not built); a real-world or mixed-axes view (the option follows `stableOrder`'s guard); WASM and the other
platforms (`tools/platform-parity.mjs`; the new code uses ids, ordinals and integer counts only, no floats beyond copied
geometry); the payload growth of a snapshot with `placementBoxes` and `placementPlans`; an idle machine.
