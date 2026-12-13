# Subgraph lens cache in an overview session (#740)

Machine: Apple M3 (arm64, macOS), idle apart from one other agent's build. Revision: d037da65 (origin/main) as "before"; the
same plus the change of #740 as "after". Build: `--profile fast` (the optimisation level of release, no LTO). Threads: 1.

Input: `benchmarks/datasets/code-100000.json` (100 000 nodes, 151 865 edges; hash in `benchmarks/manifest.json`; generated, no
random choice in this run). Lens: `subgraph: {seeds: {subtree: "d0"}, expand: {hops: 1}}` (17 193 members), `options.communities: 0`.
The lens "g" is the same subgraph with `groups: {d0: ["x"]}`.

Command: `cargo run --profile fast -p arqlet-runtime --example subgraph_cache_bench -- benchmarks/datasets/code-100000.json 1`

One `OverviewSession`; the first request gives the graph and the lenses, the later ones only the lens name. Wall time of `run`,
one run per row (before) and three runs (after; the figures differ by less than 3 %).

| Request | Before (ms) | After (ms) |
| --- | ---: | ---: |
| 1st: graph and lens "a" | 3484 | 3481 to 3584 |
| 2nd: lens "a" again | 3409 | 2.6 |
| 3rd: lens "a" again | 3397 | 2.5 |
| 4th: lens "g" (grouping switched) | 3479 | 2043 to 2103 |

The answers (`overview`) are the same before and after for every request (the tests of `crates/runtime/tests/lens_subgraph.rs`
compare them with the stateless request). The 2nd and 3rd request are served from the result cache (the restriction and its
derived data are kept); the 4th reuses the restriction and builds the hierarchy and the layout of the grouped members. Before, each request evaluated the expression and rebuilt the hierarchy and layout; the difference of the 4th request (about 1.4 s) is the evaluation of the expression and the restriction that the kept one saves.

Not measured: other graphs, other expressions, thread counts, memory held by the kept restriction (one members graph per session).
