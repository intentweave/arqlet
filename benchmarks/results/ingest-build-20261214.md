# Build buffer: `seal` against `import`, peak memory and CPU (#588, ADR 0045), 2026-12-14

Provisional, indicative, one graph. Raw lines: `ingest-build-20261214.jsonl` (one per run; driver `benchmarks/ingest_build.py`).

**Setup.** Apple M3 (8 cores, 16 GB), macOS 27.2.1, rustc 1.99.0, `cargo build --release -p arqlet-runtime --bin layout-command --locked`
(thin LTO). Revision: base `b3608eed` (main after #760) plus the first slice of `build` (branch `ingest-buffer-588`, the build measured is
the working tree that became the branch's commit). One `layout-command --sessions` process per run, requests read from a file as lines (the
driver's own memory is not in the figure), figures from `/usr/bin/time -l`. Order alternated, 3 runs each.

**Graph.** `benchmarks/datasets/synthetic-100k.json` from `benchmarks/generate.py` (git-ignored; sha256
`2f929159244a0bd53e3c2e8d2bc6bee559e51d62c38b85bd78b611a1d38cfade`): 114196 nodes, 305650 edges (15128 of them unresolved: no target).
No properties. **Import** is one request with the whole graph sorted by id (what a seal produces), `limit` = all nodes, `layout: "defer"` (so
the layout is not in the figure), `scene: false`; **build** is `begin`, 31 `append`s of at most 10000 rows (nodes first, then edges), `seal` with
the same options. Both end with `exportRows` (limit 50): the answer is byte-identical in all six runs (sha256 prefix `ffd95240d3ac44f2`), so
the two sessions agree on the first page of rows besides the whole-graph equality that `crates/runtime/tests/ingest_build.rs` checks.

**Load.** The machine was shared: 1-minute load average 14.8 at the start of the runs (recorded in each line; `time -l` has a whole-second
clock, so wall and user times are coarse and were not used). **Instructions retired** do not depend on the load and are the figure to compare.

| | peak RSS (MB, 3 runs) | instructions retired (billions, 3 runs) |
|---|---|---|
| `import` of the whole graph | 112.6, 110.9, 110.9 | 2.424, 2.420, 2.420 |
| `build` (31 appends) and `seal` | 103.9, 103.9, 104.0 | 4.464, 4.464, 4.463 |
| build / import | 0.94 | 1.84 |

**What it says.** At this size and for this first slice, the peak is **6 % lower** than import's (the request text of the whole graph is
not held, a batch is) and the CPU work is **84 % higher** in instructions. The saving is small because the buffer is plain vectors and `seal`
moves them into one graph that `import` then copies into the revision (ADR 0045 I1 names this limit: the peak is the buffer plus what
the import makes of it, not `O(batch)`); the engine process holds the revision once in both cases but the build also holds the buffer
until `seal` ends. The extra instructions are not attributed by a profile here; what the code does that `import` does not is parse each batch
as a JSON value before reading it into its types (the one-pass reading of `import` is not used), sort both lists, and validate the graph
twice (once in `seal` to keep the buffer open on a refusal, once in `import`). The ADR's stage 2 gate (peak at most 60 % of the baseline at
500 thousand entities with payload) is **not met** by this slice, and was not tested at that size or with payload.
