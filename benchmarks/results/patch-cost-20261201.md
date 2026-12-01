# Cost of a small patch on a resident session (#262, step 3, first part)

Indicative: the machine was not idle (load average 7 to 10 during the runs, other builds and agents possible). Hardware: Apple M3
(macOS, Darwin 25.0.0), release build (thin LTO). Revisions: "before" is origin/main at e27db45 with the driver added; "after" is
branch patch-262 (the driver, `project_merged_indexed`, containers by the index, no copy of the view's nodes without communities).
Driver: `crates/runtime/tests/query_store_bench.rs`, test `patch_cost_bench`, seed 318 (the graph of `query_store_bench`, 2.2 edges
per node, 10 kinds, imported with `levelOfDetail: {depth: 0}`, limit 1000, no query index), `PB_SIZES=200000,1000000 PB_RUNS=5`,
`PB_MODE=immediate,onDemand` (`layoutMode`, #297). Both binaries were run one after the other, twice (run 1 and run 2), the same
command. A patch of k adds k nodes with one edge each and changes the kind of k nodes; p50 of 5 runs, ms.

| nodes | mode | k | run 1 before | run 1 after | run 2 before | run 2 after |
|---|---|---|---|---|---|---|
| 200 000 | immediate | 1 | 345.5 | 108.4 | 362.5 | 95.2 |
| 200 000 | immediate | 100 | 431.4 | 124.0 | 354.8 | 101.5 |
| 200 000 | immediate | 1000 | 418.8 | 133.7 | 359.7 | 109.8 |
| 200 000 | onDemand | 1 | 120.9 | 100.3 | 103.4 | 81.5 |
| 200 000 | onDemand | 100 | 117.2 | 104.6 | 104.4 | 81.0 |
| 200 000 | onDemand | 1000 | 130.4 | 117.0 | 109.1 | 84.6 |
| 1 000 000 | immediate | 1 | 2131.8 | 616.7 | 1989.2 | 503.4 |
| 1 000 000 | immediate | 100 | 2509.9 | 614.9 | 1987.2 | 502.0 |
| 1 000 000 | immediate | 1000 | 2454.7 | 628.1 | 1990.5 | 530.9 |
| 1 000 000 | onDemand | 1 | 722.3 | 457.7 | 529.2 | 459.3 |
| 1 000 000 | onDemand | 100 | 1005.4 | 499.4 | 497.1 | 436.3 |
| 1 000 000 | onDemand | 1000 | 924.6 | 473.3 | 514.1 | 437.0 |

The layout that an onDemand session owes after the 15 deferred patches (`layout`, all pending at once): 200k 309 / 260 ms before,
22 / 21 ms after; 1M 2999 / 1539 ms before, 103 / 92 ms after. The import is not changed by this work apart from the same
projection code (its times vary with the load: 200k 0.8 to 1.5 s, 1M 6 to 14 s in both builds, no separable difference).

Profile before (macOS `sample`, 1M, 8 to 10 s, one patch after another), shares of the patch operation:

- layout immediate: the projection of the view (`project_view_on`) 68 % (`merge_aggregated_pairs` with `originals` and the
  copy of every edge of the view in `project_indexed` 35 %, `validate` of that copy 6 %, `lift_edges` 5 %, the set of all
  node parents built twice 9 %), the staged graph (`apply` and `restructure`: copy of the node and edge lists) 20 %, freeing the
  old structure 6 %.
- layout deferred: the staged graph 77 % (the edge list copied on the first append, the node list cloned for the new source
  graph and a second time for the view that has no communities), freeing the old structure 23 %.

Profile after (1M, immediate): the staged graph 58 % (edge list 31 %, node list 13 %), freeing the old structure 24 %, the
projection 14 %. What remains is two copies of the lists and the free of the old ones: the old snapshot has to stay alive until
the patch is accepted, so the first append copies the shared edge list. Not done here: owning the snapshot through the patch with
an undo for a layout that fails (or lists that share a prefix).

Byte identity: the default fingerprints of the 15 views at threads 1 and 4 (`--limit 100 --reps 1`, engine 0.12.0 build) are
identical between the two binaries (`fingerprint_compare.py`: identical 15); against
`fingerprints-20261130-default-0.12.0.jsonl` 14 views are identical and layerweave-code reports "input changed" (the generated
dataset of this checkout is 1881 nodes, 4370 edges, not the 0.12.0 file's; both binaries agree on it). Twin tests: the one-walk
projection against the three steps on 400 random graphs with and without lifted edges, and on the code graph under level of detail
and communities (`crates/view` and `crates/runtime` tests).

Reproduce: `PB_SIZES=200000,1000000 PB_RUNS=5 cargo test --release -p arqlet-runtime --features query --test all patch_cost_bench -- --ignored --nocapture`.
