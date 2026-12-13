# Subgraph lens cache in an overview session (#740)

Machine: Apple M3 (arm64, macOS), shared with other agents' builds and tests: load averages 11 / 19 / 21 (1, 5, 15 min) at the
start of the runs and 6.7 / 16 / 20 at the end, so the timings are noisy. Build: `cargo build --release --locked` (thin LTO).
Threads: 1. Revisions: before = d037da65 (origin/main, detached scratch worktree); after = 3d0b9571 (branch `subgraph-cache-740`).
The benchmark file is the same in both builds (copied into the base worktree).

Input: `benchmarks/datasets/code-100000.json` (100 000 nodes, 151 865 edges; hash in `benchmarks/manifest.json`; generated, no
random choice in this run). Lens: `subgraph: {seeds: {subtree: "d0"}, expand: {hops: 1}}` (17 193 members), `options.communities: 0`.
The lens "g" is the same subgraph with `groups: {d0: ["x"]}`.

Command: `cargo build --release -p arqlet-runtime --example subgraph_cache_bench`, then
`target/release/examples/subgraph_cache_bench benchmarks/datasets/code-100000.json 1`, three runs each, before and after interleaved.

One `OverviewSession`; the first request gives the graph and the lenses, the later ones only the lens name. Wall time of `run`
in ms, three runs (min to max).

| Request | Before (ms) | After (ms) |
| --- | ---: | ---: |
| 1st: graph and lens "a" | 3432 to 3470 | 3453 to 3484 |
| 2nd: lens "a" again | 3423 to 3544 | 2.4 to 3.0 |
| 3rd: lens "a" again | 3383 to 3407 | 2.3 to 2.6 |
| 4th: lens "g" (grouping switched) | 3467 to 5828 (one outlier under load) | 2058 to 2215 |

The answers (`overview`) are the same before and after for every request (the tests of `crates/runtime/tests/lens_subgraph.rs`
compare them with the stateless request). The 2nd and 3rd request are served from the result cache (the restriction and its
derived data are kept); the 4th reuses the restriction and builds the hierarchy and the layout of the grouped members. Before, each
request evaluated the expression and rebuilt the hierarchy and layout; the difference of the 4th request (about 1.4 s) is the
evaluation of the expression and the restriction that the kept one saves.

Earlier run with `--profile fast` (no LTO, same revisions): 2nd request 3409 ms before, 2.6 ms after; 4th 3479 ms before, 2043 to
2103 ms after. Release figures above replace it.

Memory held by the kept restriction (one members graph and its derived data per session): not measured.
Not measured: other graphs, other expressions, thread counts.
