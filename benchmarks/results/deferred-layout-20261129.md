# Deferred layout at 1M nodes (#294, 2026-11-29)

Revisions of a 1M-node graph applied to a resident session through `diff` with `apply`, with the layout per patch or deferred
(`layout: "defer"`), then one view request (`scene`).

## Machine, build, inputs, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 26.0, rustc 1.99.0. **Shared** with other agents' builds and tests: the 1-minute
  load was 3.4 to 8.4 during the rows (`load1` in every raw row); wall times are indicative. Three repetitions per row (one
  process each, 30 `diff-apply` rows per 10-round configuration); medians shown with the range of the three totals.
- **Revision:** the binary was built from commit `36769a8` (branch `deferred-layout`, on `graph-diff` `ca4ed83`; the raw header
  says `ca4ed83, dirty` because the commit came after the sweep started; the merge of main `a6d7512` came later and was not
  measured). **Build:** `CARGO_TARGET_DIR=target cargo build --release --offline --manifest-path
  benchmarks/session-memory/Cargo.toml --features line --bin deferred-layout` (release, thin LTO), native
  `EngineSession::run(text)`.
- **Inputs:** the #249 graphs, seed 1, first view `limit 10000`, level of detail 1000/3000, lifted edges (the view abstracts, so
  a patch lays the view out from the start, with or without deferral). Each revision changes 0.1 % of the nodes of the one
  before (500 nodes, about 1 500 edges; a relabel, a removal, an addition, an edge moved; ids and strides differ per round).
- **Tool and driver:** `benchmarks/session-memory/src/bin/deferred-layout.rs`, `benchmarks/scaling/deferred_layout.py`; raw
  rows `deferred-layout-20261129.jsonl`.

## Results (seconds, 1M nodes, three repetitions)

| Case | layout per patch | deferred |
|---|---:|---:|
| 10 revisions, `diff apply` each (median per revision) | 5.70 s | 2.35 s |
| 10 revisions, total of the ten (range of 3) | 47.8 / 61.2 / 66.6 s | 21.1 / 25.9 / 29.7 s |
| then one view request (`scene`) | 0.22 s | 2.77 s (the layout of all ten) |
| **10 revisions and the view request** | **48.0 / 61.4 / 66.8 s** | **23.6 / 28.7 / 32.7 s** |
| 1 revision, `diff apply` | 5.63 s | 3.15 s |
| 1 revision, then the view request | 0.24 s | 2.84 s |
| **1 revision and the view request** | **5.37 / 5.90 / 6.20 s** | **5.39 / 5.77 / 6.15 s** |

Peak heap above the request during one `diff apply`: 706 MB per patch, 589 MB deferred. Layout version after the ten:
10 against 1 (revisions 10 in both).

**Memory of the kept change set** (`memory`, part `pendingLayout`, estimated): 170 KB after one 0.1 % revision (about 500
node ids and 1 500 edge ids), 1.69 MB after ten (the net change: ids only, no copy of any graph; `memory-after` has none).

## Reading

- Ten revisions then a view: deferral takes 0.49, 0.47 and 0.49 of the time per repetition (23.6 against 48.0 s, 28.7 against 61.4,
  32.7 against 66.8; about half). The saving is nine layouts of the 10 000-node view and their projections; what stays per patch (2.3 s) is
  reading the revision, the diff (1.1 s at 1M) and the patch's update of the source graph and structure at 1M nodes, which
  deferral does not touch.
- One revision then a view: no regression within the noise (medians 5.77 against 5.90 s; the ranges overlap): the layout moves
  from the patch to the view request, and the work is the same.
- The first request that needs the drawing pays the layout (2.8 s here, as one patch of the view from the start, because the
  view abstracts). A host whose idle sources never get such a request never pays it.
- Not measured: a non-abstracting view (the local incremental layout would run there), WASM timings, 100k/300k sizes.
