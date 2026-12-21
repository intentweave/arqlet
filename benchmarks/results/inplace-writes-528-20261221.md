# Writes in place on the unbounded path (#528, slices 2 to 4 of the issue's list; #1046), 2026-12-21

Provisional. Driver `crates/runtime/examples/inplace_unbounded_528.rs`; build `cargo build --profile fast -p arqlet-runtime --example
inplace_unbounded_528`, rustc 1.99.0, Apple M3 (8 cores), macOS, branch `inplace-writes-1046`. Allocator bytes and calls are the primary
figures (a counting `GlobalAlloc`; they do not depend on the load); the 1-minute load is recorded next to the times (10 to 13 during
these runs: shared machine).

## Step 1: writes after the first `payload` (the id tables are kept across the edit)

Graph of `regress_551`, unbounded, `communities` 40, 5 repetitions (p50), request `change` with `layout: "defer"` that adds a node with a
payload (`{"set": {"nodes": {id: {"owner": "ann"}}}}`). "Before" is the figure of the same driver on the copying path, from
`inplace-unbounded-528-20261221.md` (same machine; at that revision the payload row was the copying path's on both builds).

| graph | alloc bytes before | after | alloc calls before | after | Minstr before | after |
|---|---|---|---|---|---|---|
| 180k nodes, 400k edges | 120 266 662 | 6 521 717 | 776 544 | 56 066 | 549 | 51 |
| 1M nodes, 2.2M edges | 672 805 542 | 38 565 362 | 4 310 827 | 309 405 | 3 077 | 275 |

Digest of every answer and of the state after the layout (`export`, `content`): `348e986c86f06661` at 180k and `2e93dad3502483a6` at 1M,
equal to the digests of the earlier file (output unchanged). The three other rows are unchanged from the earlier file.
