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

## Step 2: flat sessions (no communities): in place or in chunks

Decision: **in place.** A flat session's deferred writes take the in-place path from the first write of a stretch; the chunked state
(ADR 0053 slice 4, `enter_chunks`) now serves only what the in-place path declines (removals, moves, `changeEdges`, memberships, a
snapshot that something else holds) and starts as before after four such writes.

Raw lines: `inplace-flat-528-20261221.jsonl`. Driver as above with the stretch mode (`NODES EDGES REPS COMMUNITIES STRETCHES`):
W deferred writes (10 nodes and 10 edges each) and then one `layout`, 3 repetitions each (p50), `communities` 0 (the view is the
source), `limit` 10000 with `levelOfDetail.depth` 0. "Chunks" is the step-1 commit (`ec5eb0b0`) built in a second worktree with its own
target directory (the same driver source), "place" this branch. Fast profile, Apple M3, load 93 to 130 (shared machine: allocator
bytes and calls, and instructions retired, are the figures; the milliseconds are not comparable between rows).

180k nodes, 400k edges, writes of a stretch (all W writes together):

| W | alloc bytes chunks | place | alloc calls chunks | place | Minstr chunks | place |
|---|---|---|---|---|---|---|
| 1 | 21 471 714 | 3 989 154 | 57 172 | 57 167 | 98 | 39 |
| 2 | 42 952 323 | 7 984 143 | 114 359 | 114 349 | 182 | 79 |
| 4 | 85 940 327 | 15 985 615 | 228 894 | 228 869 | 364 | 159 |
| 5 (the chunks start) | 321 086 212 | 20 008 466 | 4 934 898 | 286 143 | 1 889 | 199 |
| 10 | 343 806 941 | 40 094 115 | 5 255 898 | 572 855 | 2 107 | 400 |
| 50 | 525 009 617 | 202 884 039 | 7 775 098 | 2 888 062 | 3 785 | 2 020 |

The layout after the stretch: 722 to 730 Minstr (and 80.7 MB) after 1 to 4 writes on both builds; after 5 or more writes the chunks
make the flat lists again in it: 2 021 to 2 045 Minstr and 176 MB against 726 and 80.8 MB in place. (The calls that remain per write are
the answer's list of collapsed ids, 5.7k per write at this size, on both paths.)

1M nodes, 2.2M edges:

| W | alloc bytes chunks | place | alloc calls chunks | place | Minstr chunks | place | layout Minstr chunks | place |
|---|---|---|---|---|---|---|---|---|
| 1 | 124 561 990 | 28 159 430 | 310 230 | 310 225 | 821 | 222 | 9 658 | 9 991 |
| 10 | 1 959 602 599 | 281 695 627 | 28 740 625 | 3 103 427 | 12 147 | 2 220 | 17 117 | 9 832 |

Why in place wins at every W: a write costs what it changes from the first one (the flat copy is gone, 98 against 39 Minstr at W 1, and
the chunks' entry, 1 889 Minstr at the fifth write, is not paid), and the next layout reads flat lists that were never taken apart. The
one O(N) of the in-place path is the first write's cache (`ensure_cache`, once per structure; it is inside the W 1 figure).

Output: the digest of every answer and of the state after the stretches (`export`, `content`) is the same on both builds, `9629b496cfe378db`
at 180k and `85bae02b0fa7f37d` at 1M.

## Step 3 (#1046): what a removal costs today, and the floor of one in place (measurement only; nothing implemented)

Raw lines: `inplace-removals-1046-20261221.jsonl` (driver mode `removals`: `NODES EDGES REPS 0 removals`, 5 repetitions, p50, flat session,
`communities` 0, `--profile fast`, Apple M3, load 66 to 130). Removals were not made in place (see the report of the branch for why).

| graph | request | alloc bytes | alloc calls | Minstr | ms |
|---|---|---|---|---|---|
| 180k nodes, 400k edges | `removeEdges` of 10 edges, copying path (the first of a stretch) | 124 355 000 | 1 655 770 | 737 | 40 to 88 |
| 180k nodes, 400k edges | floor in place: 10 edges out of the edge list and of `ends`, order kept | 0 | 0 | | 1.9 |
| 1M nodes, 2.2M edges | `removeEdges` of 10 edges, copying path | 694 850 546 | 9 108 828 | 4 096 | 212 to 351 |
| 1M nodes, 2.2M edges | floor in place: the same | 0 | 0 | | 10.5 |
| 180k / 1M | `removeEdges` and `removeNodes` of 10 edges and 10 leaves, after four removals (the chunks serve it as tombstones) | 3 894 099 / 28 077 815 | 55 980 / 309 038 | 39 / 219 | 2.3 / 14.0 |

The floor is two `Vec::retain` passes (the 104-byte `Edge` list and the 16-byte `ends` list), so it leaves out what else an
order-preserving removal renumbers: the positions in `cache.edge_table` (a pass over its slots), and for nodes `parent`, `container`,
`children`, `degree`, `node_table` and every end in `ends`.
