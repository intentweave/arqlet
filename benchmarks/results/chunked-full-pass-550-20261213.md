# Chunked source: cost of full passes (#550), 2026-12-13

Provisional (shared machine, load 5 to 7 at the start and not controlled), indicative. Raw lines (one per run, `bin` =
`before` or `final`, `n` = leaves) in `chunked-full-pass-550-20261213.jsonl`. Driver `crates/query-model/examples/chunked_access.rs`
(`cargo build --profile fast`, rustc 1.99.0, Apple M3, 8 cores, 16 GB, macOS). Native only. Primary figure: **instructions
retired per operation** (`proc_pid_rusage`), which does not depend on load. n = 3 runs per size, `before` and `final` interleaved;
the instruction counts agree to three digits between the runs. Times were not compared (load).

- **before:** `f80432ab` (origin/main) plus the driver additions below (two measures and the `whole` variant), built in the same
  worktree.
- **final:** the same, with the change to `ChunkedVec::get` (`crates/model/src/chunked.rs`).

## What the measurement showed

1. The scans of the d2 driver (`scan_nodes`, `scan_edges`) are not iterator passes: they read element `i` through the store
   (`node_label(NodeId(i))`, `edge_type`), so each element goes through `ChunkedVec::get`. The iterators (`node_iter`, `edge_iter`,
   `iter_from`) are not on that path.
2. The iterators are already near flat. Two measures added to the driver (`iter_nodes`, `iter_edges`: a pass over `node_iter()` and
   `edge_iter()`) cost 3.02 to 3.08 instructions per entry chunked (also through `Whole::Chunked`, with its two-`Option` chain)
   against 2.75 to 2.81 flat (+9 to +10 %). A rewritten iterator (a struct over chunk slices, `fold` per chunk; and an enum instead
   of the chain of `Option` iterators in `GraphRef`/`Whole`) gave **the same** counts (3.04 / 3.07), so it was dropped. Also
   observed: with that struct in the tree, the unrelated `seek_id` measure came out 2.4 times higher in instructions in every variant,
   flat included (code generation of the shared index code), another reason to leave it out.
3. The cost is in `get`: a comparison with `len` first, then `spine[...]` (a bounds check and a panic path) and the chunk's index.
   Every chunk but the last holds exactly `K` entries and the last holds the rest, so the chunk's own length already bounds the
   offset. `get` is now `self.spine.get(at >> SHIFT)?.get(at & (K - 1))`: the same results (a unit test covers positions around
   every chunk boundary and past the end), no separate `len` check, no `expect` path. Pure speedup, output unchanged.

## Instructions per operation (flat, then chunked K = 1 024 before and final; `whole` = `Whole::Chunked` over a `SourceGraph`)

| operation | n | flat | chunked before | chunked final | final vs flat | whole before | whole final |
|---|---|---|---|---|---|---|---|
| node scan (store, per index) | 100k | 23.06 | 18.06 | 16.06 | -30 % | 48.06 | 37.06 |
| node scan (store, per index) | 1M | 23.01 | 18.01 | 16.01 | -30 % | 48.01 | 37.01 |
| edge scan (store, per index) | 100k | 34.03 | 55.03 | 29.03 | -15 % | 57.03 | 46.03 |
| edge scan (store, per index) | 1M | 34.01 | 55.00 | 29.01 | -15 % | 57.00 | 46.00 |
| node iterator pass | 100k | 2.81 | 3.08 | 3.08 | +9 % | 3.07 | 3.07 |
| edge iterator pass | 100k | 2.78 | 3.04 | 3.04 | +9 % | 3.04 | 3.04 |
| label probe (random) | 100k | 22.06 | 17.06 | 15.06 | -32 % | 47.06 | 36.06 |
| property probe (random) | 100k | 290.64 | 332.69 | 295.64 | +2 % | 307.64 | 304.64 |
| id seek | 100k | 170.01 | 179.01 | 176.01 | +4 % | 187.01 | 184.01 |
| expansion | 100k | 1078.3 | 1062.5 | 1049.3 | -3 % | 1171.4 | 1123.0 |

(Chunked scans read below flat in instructions; the reason was not investigated (the edge list of the flat `Graph` is a
`SharedVec`). The question of #550 was the gap to flat, and it is closed for the store's per-index scans. The 1M lines of the other
rows are within 1 % of the 100k ones; see the raw lines.)

The `whole` column is what the runtime reads through; its higher base is the dispatch of `Whole` and `GraphRef` per access, not the
chunks (its `get` goes through the same function and gains 9 to 11 instructions).

## Not done, and what is left

- Item 3 of #550 (hot loops of layout, routing and `validate` on a chunked source against flat): not measured. The `node_iter`/`edge_iter`
  users in the runtime (`details`, `cap`, `content`, `find`, `reads`) are iterator passes, which cost +9 % in instructions; whether
  layout reads the chunks or the flat form was not checked.
- Item 4 (flat WASM scans slower than chunked): not run. WASM build and measurement are untouched.
- Item 5 (flatten before large passes in read-only sessions): no measurable gap is left in instructions, so not needed on this
  evidence.
- The remaining +9 % of the iterator pass is the per-chunk loop and the `flat_map` adapter; a hand-written iterator did not remove it.
