# Build buffer: `seal` against `import`, peak memory and CPU (#588, ADR 0045), 2026-12-14

Provisional, indicative, one graph. Raw lines: `ingest-build-20261214.jsonl` (one per run; driver `benchmarks/ingest_build.py`).

**Correction (same day).** The first version of this file (rows of a run in which both modes were refused with "View limit must be between 1
and 10000", so that their equal answers meant nothing) is replaced. The driver now checks that both answers are `ok` and the same bytes.

**Setup.** Apple M3 (8 cores, 16 GB), macOS 27.2.1, rustc 1.99.0, `cargo build --release -p arqlet-runtime --bin layout-command --locked`
(thin LTO). Revision: base `b3608eed` (main after #760) plus branch `ingest-buffer-588` after the review fixes (the `buildId`, the hash per batch,
the checks before the buffer is taken). One `layout-command --sessions` process per run, requests read from a file as lines (the driver's own
memory is not in the figure), figures from `/usr/bin/time -l`. Order alternated, 3 runs each.

**Graph.** `benchmarks/datasets/synthetic-100k.json` from `benchmarks/generate.py` (git-ignored; sha256
`2f929159244a0bd53e3c2e8d2bc6bee559e51d62c38b85bd78b611a1d38cfade`): 114196 nodes, 305650 edges (15128 of them unresolved: no target).
No properties. **Import** is one request with the whole graph sorted by id (what a seal produces), `limit` 10000 (the most an import
takes, so the session is a bounded one: its first view has 10000 nodes), `layout: "defer"` (the layout is not in the figure), `scene: false`;
**build** is `begin`, 31 `append`s of at most 10000 rows (nodes first, then edges), `seal` with the same options. The answer of `import` and
that of `seal` (without its `build` field) are `ok` and byte-identical in all six runs (sha256 prefix `d53fc4f5697754d3`).

**Load.** The machine was shared: 1-minute load average 15 to 18 during the runs (recorded in each line; `time -l` has a whole-second clock,
so wall and user times are coarse and were not used). **Instructions retired** do not depend on the load and are the figure to compare.

| | peak RSS (MB, 3 runs) | instructions retired (billions, 3 runs) |
|---|---|---|
| `import` of the whole graph | 281.8, 281.8, 279.5 | 8.377, 8.361, 8.360 |
| `build` (31 appends) and `seal` | 244.1, 245.9, 245.3 | 11.989, 11.987, 12.009 |
| build / import | 0.87 | 1.43 |

**What it says.** At this size and for this first slice, the peak is **13 % lower** than import's (the request text of the whole graph is
not held, a batch is) and the CPU work is **43 % higher** in instructions. The saving is small because the buffer is plain vectors and `seal`
moves them into one graph that `import` then builds the revision from (ADR 0045 I1 names this limit: the peak is the buffer plus what the import
makes of it, not `O(batch)`). The extra instructions are not attributed by a profile; what the code does that `import` does not is parse each batch
as a JSON value before reading it into its types (the one-pass reading of `import` is not used), hash each batch, sort both lists, and validate
the graph twice (once in `seal` so that a refused seal leaves the buffer open, once in `import`). The ADR's stage 2 gate (peak at most 60 % of the
baseline at 500 thousand entities with payload) is **not met** by this slice, and was not tested at that size or with payload.
