# Partial-graph operations and the memory of a structure-only session, on a synthetic graph of the shape named in #586 (#586, #583, 2026-12-11)

Measurements only: no change to engine behaviour, answers, snapshots or fingerprints; no accounting helper was added to the
library (the accounting is in the example). Everything below comes from one driver,
`crates/runtime/examples/scopes_memory.rs`, which generates the graph at run time (nothing is committed or written to disk).

## Machine, build, inputs, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 27.2.1 (Darwin 27.2.0), rustc 1.99.0. **Shared and loaded** by other agents'
  builds and tests (see "Load" below).
- **Build:** `--release` (workspace profile: thin LTO), cargo feature `query` (for the one read that is a query).
- **Revision:** main `b7f1bcc0` (merge of #581) plus the driver as committed in this PR's first commit, `c0b22f85`. The driver was
  not changed by the review fixes except for comments, the usage text and one fictional organisation name replaced by another of the same length (id lengths, so all byte counts, are unchanged).
- **Seed:** 586 (`SEED=586`, the default). The generator uses integer and basic floating-point arithmetic only (no libm), so
  the graph is the same on every platform.
- **Dates:** the runs were made on 2026-12-11 (evening) and 2026-12-12 (early morning); the file carries the first date.
- **Units:** memory values are MiB (2^20 bytes; the driver's `mb()` divides by 1,048,576), sizes of text and blocks in KiB or MiB,
  GiB is 2^30 bytes; per-element bytes are MiB x 1,048,576 / elements. The per-element figures were corrected on review (the first
  draft divided by 10^6, about 4.9 % too low). Memory figures are the counting allocator's *requested* bytes unless the column says "16 B
  granule" (each block rounded up to the 16 bytes the platform malloc hands out). "Element" is a node or an edge.

Commands (from the repository root; `CARGO_BUILD_JOBS=3` was set):

```sh
cargo build --release --locked -p arqlet-runtime --features query --example scopes_memory
E=target/release/examples/scopes_memory
$E shape                                   # the generated graph's statistics (below)
$E ops 15 host,open                        # #586: the reference host; subtree opens (3 to 15 repetitions, see "n")
$E ops 3 limit                             # #586: a subtree over the 10 000-member view limit
$E ops 15 nb                               # #586: neighbourhood opens                     (run B, load 7 to 15)
$E ops 15 expand,evict,exportload,reads    # #586: expansion, eviction, export/load, reads (runs A and B)
for v in typed session-nodes-l1000 session-l1000 session-deferred session-l10000 scope-structure scope-layout; do
  $E memory $v                             # #583: one variant per process (its own heap and resident set)
done
```

### The graph

176,000 nodes and 385,605 edges (the issue says about 400k; this is the seed's outcome of the degree distribution below).

**Containment.** This model has no containment edges: containment is `parentId` on the node (and a scope's "children" are
certified by the block's `childCounts`). So the 151,000 nodes with a parent *are* the containment relation, and all 385,605
edges are the other relations (26 types, weights 1/(rank+1): `calls` 98,449 down to a tail of about 4,000). If the issue's
396k edges include the 151k containment links, this graph has about 2.5 times as many non-containment edges as the issue's graph.

| property | asked | generated |
|---|---|---|
| nodes / roots / with a parent | 176k / about 25k / | 176,000 / 25,000 / 151,000 |
| edge types | 26 | 26 |
| containment depth (roots are depth 0) | up to 19, most nodes at 3 to 10 | max 19; 62.5 % of the nodes at depth 3 to 10 |
| degree (in plus out, a self-loop counts twice) | p50 about 3, p99 about 37, max about 2,600 | p50 3, p90 8, p99 37, max 2,600, mean 4.38 |
| hubs | a few, one direction, one or two types | five in-degree-only hubs (2,600, 1,701, 1,100, 700, 450 edges), types `depends_on` and `references` |
| id | `<source>::<type>:<path>`, 60 to 200 characters | 60 to 183 characters, p50 108, p99 147, mean 103 (12 sources, 21 node types, a path of nested segments) |
| cycles, self-loops, parallel edges | must work | 3,447 self-loops, 698 repeated (source, target, type) triples; cycles by the random edges |

Trees: two of 9,500 nodes, one of 12,000, thirteen of 3,000, sixty of 500, six hundred of 60 and a long tail of small ones
(17,000 roots are single nodes). Within a tree the shape is a uniform random recursive tree (depth capped at 19), so the
depths come out as asked; real code or data trees have wider fan-out. About a third of the edges (131,324) join two nodes of one
tree, the rest cross trees. Nodes carry no label and no properties (structure only); edge ids are `<source>::edge:<base 36
counter>`.

### Load

The 1-minute load average varied from 2 to 89 during the runs (other agents). Wall times are therefore **not stable**: the
same case at the same instruction count took 4.2 s and 8.1 s (and 81 s and 176 s) in two places of one run. **Instructions
retired** (`proc_pid_rusage`, whole process, in millions: "Minstr") are reported beside every engine time and do not move with
load. Where the issue's targets are judged, the table says which run and load the number is from. Runs "A" and "B" are two
passes over the same cases (the subtree rows were taken once, before them). Loads by part: subtree rows 2 to 6; run A:
`expandScope` and `evictScope` 6.7 to 10, reads 31, neighbourhoods 35 to 89 (not used: run B replaces them); run B: 7.0 to 15
(`expandScope` 7.0 to 7.4, reads 7, neighbourhoods 6.7 to 15). In B the same instruction counts took up to twice as long as in A.

## Part 1 (#586): `openScope`, `expandScope`, `evictScope`, `export`, `load`, reads

### How it was measured

- **Host.** The demand protocol's host is `referenceBlocks` semantics. The operation itself takes the graph in each request, so
  it costs a parse of the whole graph and a scan of all edges per demand, whatever the demand's size (first table). The driver
  therefore answers the demands with `Host::block`, an indexed twin that builds the same block (checked equal to
  `referenceBlocks` for four demands, `equal` column) and times it **separately** (`host ms` columns); `engine ms` is the time
  of `EngineSession::run_value` over all rounds. The engine is given blocks as JSON values, not text, so reading the request text
  is not in the engine times; the JSON cost is measured once in the export/load table (about 2 to 3 ms per MiB of text), and
  each round resends **all** blocks (the final request is the `blocks MiB` column).
- **Modes.** `perRound`: the host answers what is demanded (one level of containment, or one hop, per round).
  `oneRound`: the host sends the blocks of the whole closure with the first request (pre-sent), so there is one engine call.
- **Variants.** `openScope` with `open: true` imports the members and **lays them out** and builds the scene. `structure` is
  the same request with `"layout": "defer", "scene": false` (the scope is resolved, imported, the layout is deferred); it
  isolates the protocol and the import. `layout` is the default request. Where one repetition takes tens of seconds the
  repetitions are fewer (`n`).
- **Statistics.** p50 and p95 by nearest rank over `n` repetitions; with `n` of 3 to 5, p95 is the maximum. Each repetition
  opens a fresh session (untimed). For neighbourhoods each repetition uses a different anchor (random nodes of degree 3 to 6).

### Block building by the reference host

| demand | referenceBlocks ms p50 / p95 (n) | indexed host ms p50 / p95 | block KiB | equal |
|---|---|---|---|---|
| 1 id | 179 / 211 | 0.0 / 0.1 | 6 | True |
| 1 hub (2600 edges) | 177 / 178 | 7.1 / 7.9 | 2848 | True |
| a level of the 9.5k tree | 175 / 176 | 0.2 / 0.3 | 83 | True |
| 3000 ids (whole subtree) | 289 / 299 | 28 / 30 | 9868 | True |

`referenceBlocks` costs 175 to 290 ms per demand at this graph size, **independent of the demand**: a traversal of 20 levels
would spend 3.5 to 6 s there and none in the engine. A real adapter does not do this; the indexed twin (0.0 to 30 ms) is what
the engine tables use. Block sizes: a hub's block is 2.8 MiB, the whole 3,000-node subtree's 9.6 MiB.

### `openScope`, subtree (`open: true`)

Roots of trees of 60, 500, 3,000 and 9,500 nodes (depth 19, 20 levels), a 3,000-node root cut at depth 2, and two inner nodes of
the 9,500-node tree. Loads of these rows: 2 to 6.

| case | variant | mode | n | members | rounds | engine ms p50 / p95 | host ms p50 / p95 | engine+host p95 | engine Minstr p50 | blocks MiB | ok |
|---|---|---|---|---|---|---|---|---|---|---|---|
| root of 60 | structure | perRound | 15 | 60 | 8.0 | 5.9 / 8.3 | 0.6 / 1.2 | 9.5 | 94 | 0.3 | yes |
| root of 60 | structure | oneRound | 15 | 60 | 1.0 | 3.0 / 3.2 | 0.5 / 0.6 | 3.7 | 52 | 0.2 | yes |
| root of 60 | layout | perRound | 15 | 60 | 8.0 | 10 / 14 | 0.7 / 0.7 | 15 | 150 | 0.3 | yes |
| root of 500 | structure | perRound | 15 | 500 | 14 | 92 / 97 | 6.2 / 6.7 | 104 | 1216 | 2.5 | yes |
| root of 500 | structure | oneRound | 15 | 500 | 1.0 | 24 / 25 | 4.5 / 4.9 | 30 | 360 | 1.7 | yes |
| root of 500 | layout | perRound | 10 | 500 | 14 | 357 / 362 | 6.3 / 6.7 | 368 | 4912 | 2.5 | yes |
| root of 3000 | structure | perRound | 15 | 3000 | 19 | 1043 / 1058 | 44 / 45 | 1101 | 13757 | 16.3 | yes |
| root of 3000 | structure | oneRound | 15 | 3000 | 1.0 | 205 / 211 | 27 / 28 | 238 | 2840 | 9.6 | yes |
| root of 3000 | layout | perRound | 5 | 3000 | 19 | 10644 / 10676 | 45 / 52 | 10720 | 156674 | 16.3 | yes |
| root of 3000, depth 2 | structure | perRound | 15 | 41 | 4.0 | 17 / 17 | 3.0 / 3.9 | 21 | 262 | 1.1 | yes |
| root of 3000, depth 2 | structure | oneRound | 15 | 41 | 1.0 | 16 / 16 | 3.0 / 3.3 | 20 | 257 | 1.1 | yes |
| root of 3000, depth 2 | layout | perRound | 15 | 41 | 4.0 | 17 / 18 | 3.1 / 3.6 | 21 | 269 | 1.1 | yes |
| inner depth 3 of the 9.5k tree (441 nodes) | structure | perRound | 15 | 441 | 15 | 134 / 140 | 8.3 / 8.4 | 148 | 1822 | 3.1 | yes |
| inner depth 3 of the 9.5k tree (441 nodes) | structure | oneRound | 15 | 441 | 1.0 | 34 / 34 | 6.0 / 6.3 | 40 | 520 | 2.1 | yes |
| inner depth 3 of the 9.5k tree (441 nodes) | layout | perRound | 10 | 441 | 15 | 160 / 170 | 8.3 / 8.5 | 178 | 2157 | 3.1 | yes |
| inner depth 7 of the 9.5k tree (164 nodes) | structure | perRound | 15 | 164 | 12 | 50 / 55 | 3.7 / 4.4 | 60 | 704 | 1.4 | yes |
| inner depth 7 of the 9.5k tree (164 nodes) | structure | oneRound | 15 | 164 | 1.0 | 16 / 16 | 2.7 / 3.2 | 19 | 248 | 1.1 | yes |
| inner depth 7 of the 9.5k tree (164 nodes) | layout | perRound | 15 | 164 | 12 | 57 / 58 | 3.7 / 3.8 | 62 | 782 | 1.4 | yes |
| root of 9500 | structure | perRound | 15 | 9500 | 21 | 4226 / 4251 | 134 / 136 | 4386 | 55088 | 49.3 | yes |
| root of 9500 | structure | oneRound | 15 | 9500 | 1.0 | 1002 / 1142 | 73 / 86 | 1226 | 12751 | 26.0 | yes |
| root of 9500 | layout | perRound | 3 | 9500 | 21 | 81089 / 88611 | 136 / 148 | 88748 | 1237174 | 49.3 | yes |

(`members` is the scope's member count; `rounds` counts engine calls: one per level and one to finish.)

Findings:

- **Layout, not traversal, dominates the default open.** At 3,000 members the scope is resolved and imported in 1.0 s
  (`perRound`; 0.2 s pre-sent) and the open takes 10.6 s; at 9,500 members 4.2 s against 81 s (1.24 trillion instructions, counted
  peak 4.9 GiB, RSS 4.3 GiB). At 500 members 92 ms against 357 ms. A scope of 164 members opens with layout in 57 ms, 441 members in 160 ms, 500 in 357 ms.
- **One level per round costs about 4 to 5 times the pre-sent form** from 3,000 members up (3.4–3.9× at about 500; 3,000: 1,043 ms
  against 205 ms; 9,500: 4,226 ms against 1,002 ms), because every round resends all blocks and the engine re-validates all of them
  (Minstr 13,757 against 2,840): the volume is quadratic in the levels, as ADR 0043 notes. In JSON text the final request of
  the 9,500-node subtree is 49 MiB (26 MiB pre-sent), about 100 to 150 ms of parsing per round that the table does not include.
- **The 1 s traversal target** (p95, no layout) is met for subtrees up to about 3,000 members when pre-sent (211 ms) and
  *marginally missed* one level per round (1,058 ms); it is missed at 9,500 members in both forms (4.25 s and 1.14 s). With the
  layout of the default open it is under 1 s only up to the measured 500 members (357 / 362 ms); nothing was measured between 500
  and 3,000 members.
- **The view limit.** `open: true` refuses more than 10,000 members (`View limit must be between 1 and 10000`): a 12,000-node
  subtree is resolved completely (21 rounds, 65,000 Minstr: 6.3 to 8.2 s at a load of 35 to 50) and **only then** refused, in both
  variants. Nothing refuses it early, and the host does not learn the size before paying for it.

### `openScope`, neighbourhood (`open: true`), run B (load 6.7 to 15)

Anchors: 15 random nodes of degree 3 to 6 and the largest hub (2,600 edges), 1 to 3 hops, both directions, all edge types.

| case | variant | mode | n | members | rounds | engine ms p50 / p95 | host ms p50 / p95 | engine+host p95 | engine Minstr p50 | blocks MiB | ok |
|---|---|---|---|---|---|---|---|---|---|---|---|
| ordinary node, 1 hops | structure | perRound | 15 | 4 (p95 6) | 3.0 | 0.8 / 2.7 | 0.2 / 0.5 | 3.2 | 12 | 0.1 | yes |
| ordinary node, 1 hops | structure | oneRound | 15 | 4 (p95 6) | 1.0 | 0.7 / 1.9 | 0.1 / 0.4 | 2.2 | 11 | 0.1 | yes |
| ordinary node, 1 hops | layout | perRound | 15 | 4 (p95 6) | 3.0 | 0.9 / 3.7 | 0.2 / 0.4 | 3.9 | 13 | 0.1 | yes |
| hub (degree max), 1 hops | structure | perRound | 15 | 2582 (p95 2582) | 3.0 | 336 / 380 | 46 / 57 | 436 | 4488 | 15.2 | yes |
| hub (degree max), 1 hops | structure | oneRound | 15 | 2582 (p95 2582) | 1.0 | 348 / 1096 | 41 / 136 | 1136 | 4099 | 12.4 | yes |
| hub (degree max), 1 hops | layout | perRound | 5 | 2582 (p95 2582) | 3.0 | 1504 / 1521 | 57 / 62 | 1577 | 20746 | 15.2 | yes |
| ordinary node, 2 hops | structure | perRound | 15 | 36 (p95 116) | 4.0 | 9.4 / 25 | 2.1 / 5.5 | 31 | 129 | 1.5 | yes |
| ordinary node, 2 hops | structure | oneRound | 15 | 36 (p95 116) | 1.0 | 8.9 / 24 | 2.0 / 4.9 | 29 | 124 | 1.3 | yes |
| ordinary node, 2 hops | layout | perRound | 15 | 36 (p95 116) | 4.0 | 13 / 39 | 2.1 / 5.3 | 43 | 166 | 1.5 | yes |
| hub (degree max), 2 hops | structure | perRound | 15 | 0 (p95 0) | 4.0 | 11357 / 11590 | 331 / 417 | 11993 | 47798 | 74.6 | NO: {"error":"View limit must be between 1 and 10000","ok":false} |
| hub (degree max), 2 hops | structure | oneRound | 15 | 0 (p95 0) | 1.0 | 13206 / 13444 | 348 / 370 | 13815 | 51175 | 60.6 | NO: {"error":"View limit must be between 1 and 10000","ok":false} |
| hub (degree max), 2 hops | layout | perRound | 3 | 0 (p95 0) | 4.0 | 11786 / 11865 | 431 / 450 | 12296 | 47846 | 74.6 | NO: {"error":"View limit must be between 1 and 10000","ok":false} |
| ordinary node, 3 hops | structure | perRound | 15 | 424 (p95 1187) | 5.0 | 174 / 675 | 31 / 95 | 770 | 1311 | 14.8 | yes |
| ordinary node, 3 hops | structure | oneRound | 15 | 424 (p95 1187) | 1.0 | 191 / 703 | 32 / 94 | 797 | 1257 | 13.4 | yes |
| ordinary node, 3 hops | layout | perRound | 10 | 424 (p95 1187) | 5.0 | 472 / 1471 | 38 / 102 | 1573 | 2940 | 14.8 | yes |
| hub (degree max), 3 hops | | | | | | | | | | | 77627 members: not run |

- Ordinary anchors: 1 hop is 4 members (p95 6) and 0.8 / 2.7 ms; 2 hops 36 members (p95 116) and 9 / 25 ms (13 / 39 ms with
  layout); 3 hops 424 members (p95 1,187) and 174 / 675 ms without layout (**472 / 1,471 ms with**: over 1 s at p95).
- The hub at 1 hop is 2,582 members: 336 / 380 ms resolved and imported, **1.5 s with layout** (p50 and p95). Pre-sent
  was slower at p95 (1,096 ms, one slow repetition at the end of the run: the same 4,100 Minstr, so it is load).
- The hub at 2 hops is more than 10,000 members and **refused after resolving** (4 rounds, 47,800 Minstr, 11.4 s at B's load;
  75 MiB of blocks): the same late refusal as above. 3 hops from the hub would be 77,627 members (not run).

### `expandScope`

Run A at loads of 6.7 to 10, run B at 7.0 to 7.4 (see "Load"). Same instruction counts, wall times about 1.5 to 2 times higher in B.
"Ordinary stub" is a boundary stub of a 1-hop neighbourhood of an ordinary node; "hub, 0 hops" turns the hub (a stub) into a
member (the demand is its adjacency of 2,600 edges, one round); "hub, 1 hop" also brings in its 2,581 neighbours.

| case | n | rounds | engine ms p50 / p95, run A | engine ms p50 / p95, run B | engine Minstr p50 | host ms p50 (A) | extra |
|---|---|---|---|---|---|---|---|
| ordinary stub, 0 hops (the stub becomes a member) | 15 | 2.0 | 1.0 / 7.4 | 2.3 / 6.9 | 15 | 0.0 | adds 1 nodes (p50), 1 (max) |
| ordinary stub, 1 hop | 15 | 3.0 | 5.2 / 101 | 11 / 208 | 70 | 0.8 | adds 14 nodes (p50), 148 (max) |
| hub #1 (degree 2600), 0 hops | 10 | 2.0 | 37 / 39 | 71 / 87 | 539 | 8.8 | adds 1 nodes (p50), 1 (max) |
| hub #1 (degree 2600), 1 hops | 5 | 3.0 | 1063 / 1750 | 1558 / 1592 | 11239 | 52 | adds 2581 nodes (p50), 2581 (max) |
| hub #2 (degree 1701), 0 hops | 10 | 2.0 | 33 / 40 | 38 / 49 | 364 | 8.0 | adds 1 nodes (p50), 1 (max) |
| hub #3 (degree 1100), 0 hops | 10 | 2.0 | 22 / 31 | 34 / 36 | 239 | 5.4 | adds 1 nodes (p50), 1 (max) |
| subtree stub, 1 level | 15 | 3.0 | 24 / 36 | 33 / 38 | 205 | 0.1 | adds 2 nodes (p50), 12 (max) |
| subtree: all child stubs, 1 level | 15 | 3.0 | 149 / 233 | 146 / 165 | 956 | 11 | adds 272 nodes (p50), 272 (max) |

- **Target (300 ms at p95): met** by the stubs of ordinary nodes (p95 7 to 208 ms; the 208 ms is one expansion of 148 nodes),
  the hub as a member (p95 31 to 87 ms), a subtree stub (36 to 38 ms) and a whole level of child stubs (272 nodes, 165 to 233 ms).
- **Not met:** expanding the hub's **neighbours** (2,581 members in one step): p95 1.6 to 1.75 s, over even the 1 s limit; it
  is the hub rule of ADR 0043 (section 3: expand by page or filter) that this would need, and nothing in `expandScope` applies it.

### `evictScope` and the budget

- `evictScope keep []`: the session was grown to a whole tree (3,000 or 9,500 members) from a declared root, then everything but
  the declared scope is evicted (2,991 and 9,482 nodes).
- *Under a budget*: the root alone is declared with `budget {nodes: 400}`; child stubs are expanded two levels at a time until
  the first expansion that has to make room; that expansion (it evicts 1 to 25 nodes) is measured.

| case | n | rounds | engine ms p50 / p95, run A | engine ms p50 / p95, run B | engine Minstr p50 | host ms p50 (A) | extra |
|---|---|---|---|---|---|---|---|
| evictScope keep [] after growing a 3000-node tree | 10 | 1.0 | 73 / 136 | 136 / 149 | 990 | 0.0 |  |
| expandScope under budget {nodes: 400} on the 3000-node tree (the first expansion that evicts) | 10 | 4.0 | 254 / 328 | 516 / 654 | 3357 | 0.3 | evicts 2 nodes |
| evictScope keep [] after growing a 9500-node tree | 5 | 1.0 | 270 / 393 | 442 / 687 | 3262 | 0.0 |  |
| expandScope under budget {nodes: 400} on the 9500-node tree (the first expansion that evicts) | 5 | 4.0 | 182 / 196 | 421 / 447 | 2382 | 0.3 | evicts 4 nodes |

- `evictScope` of 9,482 members is **270 to 442 ms at p50** and up to 687 ms at p95: over the 300 ms target for sessions of
  that size (it is 73 to 136 ms for 2,991). It is linear in the members evicted (about 25 to 45 µs per member at these loads).
- The expansion under a budget takes **254 to 516 ms at p50** (p95 328 to 654 ms) for a change of about 100 nodes that evicts a
  handful: 3,357 Minstr, against 205 to 956 for subtree expansions of similar size without a budget. By inference from the code (not measured separately), the budget path recomputes the scope state of the whole session (sizes
  by the portable model, the pinned set, the farthest-first order) on each expansion; if so it is the most expensive per node
  changed of the interactive operations, and over the 300 ms target at p95 in both runs on the 3,000-node tree.

### `export` and `load` of a scope session

Sessions opened with the default request (layout and scene), so the snapshot carries the layout. Run A and run B, p50.

| scope session | export JSON | export ms p50 (A / B) | JSON to_string ms (A / B) | JSON parse ms (A / B) | load from Value ms (A / B) | load from text ms (A / B) |
|---|---|---|---|---|---|---|
| scope session of 500-node subtree | 5.8 MiB (11.8 KiB per member) | 7.9 / 15 | 7.9 / 16 | 9.1 / 17 | 14 / 27 | 16 / 31 |
| scope session of 3000-node subtree | 52.3 MiB (17.9 KiB per member) | 66 / 127 | 70 / 141 | 82 / 166 | 174 / 345 | 201 / 409 |
| scope session of 9500-node subtree | 219.2 MiB (23.6 KiB per member) | 519 / 731 | 411 / 644 | 533 / 850 | 2172 / 3121 | 1898 / 2668 |

A scope session's snapshot is **12 to 24 KiB per member**: the layout state dominates (`layeredPlans` and the rest of the
snapshot, see part 2), so `export` of a large scope is a large document (219 MiB at 9,500 members) and `load` takes 2.2 to 3.1 s.
`load` from text is about the same as from a value plus the parse.

### Reads on a scope session

| read on a 3000-member scope session (20 reps) | ms p50 / p95, run A (load 31) | ms p50 / p95, run B (load 7) |
|---|---|---|
| scene | 250 / 379 | 263 / 280 |
| find (id fragment, limit 20) | 0.8 / 1.3 | 1.3 / 1.7 |
| neighbourhood (2 hops) | 4.4 / 6.3 | 5.9 / 8.3 |
| details (node) | 0.4 / 0.5 | 0.6 / 0.9 |
| query: MATCH (a)-[r:calls]->(b) RETURN count(r) | 0.6 / 1.1 | 0.9 / 1.4 |
| query: one node and its neighbours (id equality) | 0.2 / 0.2 | 0.3 / 0.4 |

All reads on a 3,000-member scope session are well inside the targets; the scene is the only one in the hundreds of
milliseconds (it is rebuilt from the snapshot on each call).

### Against the targets

| target (p95) | result |
|---|---|
| expansion below 300 ms (1 s at worst) | met for stubs of ordinary nodes, a hub as a member, a subtree stub and one level of children (7 to 233 ms); **not met** for a hub's neighbours (1.6 to 1.75 s), for an expansion that evicts (328 to 654 ms) and for `evictScope` of thousands of members (up to 687 ms) |
| traversal below 1 s | met without layout for 1 to 3 hops from an ordinary node (p95 up to 703 ms), a hub at 1 hop (380 ms) and a subtree of up to 3,000 members when pre-sent (211 ms; 1.06 s one level per round); **not met** for 9,500 members (1.1 s pre-sent, 4.3 s per round), a hub at 2 hops (refused after 11 s), and **not met with the default layout**, which is under 1 s only up to the measured 500 members (nothing measured between 500 and 3,000; 3 hops, p95 1,187 members, 1.5 s; hub at 1 hop 1.5 s; 3,000 members 10.7 s; 9,500 members 89 s) |

### The largest costs

1. **Layout inside `openScope`** (and the scene): 10 s at 3,000 members, 81 s and 4.9 GiB (counted peak) at 9,500, for scopes whose resolution
   takes 1 and 4 s. A host that wants interactive opens has to open without layout (`layout: "defer"`) or cap the scope far
   below the 10,000-member limit.
2. **Block volume of the one-level-per-round protocol**: about 4 to 5 times the pre-sent form from 3,000 members up (3.4–3.9× at about 500); it grows with
   the square of the depth. Letting the host send the closure (subtree) in one round is the cheap fix on the host side.
3. **Hubs**: a hub's neighbourhood (2,600) is 0.35 s to resolve and 1.5 s to lay out; two hops are refused after 11 s.
4. **Late refusal** at the 10,000-member limit: the cost of resolving is paid in full first.
5. **The budget path** of `expandScope`: 3,357 Minstr per call for a 400-member session.
6. **`referenceBlocks` as a host**: 175 to 290 ms per demand (graph in the request); it cannot stand in for a store's timing.

## Part 2 (#583): where the memory of a structure-only session goes

### Sessions measured (one process per variant)

Each variant was run in its own process (the counting allocator's live bytes above the start of the process, taken after the
request and the answer are dropped and the engine's release thread has had 0.6 s; RSS by `ps` after
`malloc_zone_pressure_relief`). The import request is the graph as text with `limit` 1,000 or 10,000 and `scene: false`.
`session-l1000` is the main variant: an ordinary session that holds the whole structure and a view of 1,000 nodes
(laid out).

| what | live heap (requested) | memory() | RSS | per element (live) |
|---|---|---|---|---|
| typed graph alone (`arqlet_model::Graph` from the JSON, what a session keeps as source graph) | 205.6 MiB (222.3 MiB at 16 B granule) | 205.6 MiB (`memory::graph`) | | 384 B |
| `GraphIndex::of_shared` of it (id table, parents, container flags, edge ends) | 19.5 MiB | 19.5 MiB | | 36 B |
| ordinary session, limit 1,000, after the import | 388.0 MiB (423.2 granule) | 383.7 MiB | 974 MiB above the start (peak live 665 MiB) | 724 B |
| the same after a one-node write | 400.8 MiB | 396.3 MiB | 992 MiB | 748 B |
| the same after a `find` and a `neighbourhood` read | **433.4 MiB** | 396.6 MiB | 861 MiB at the end | **809 B** |
| the nodes only (no edges), same steps, after the reads | 121.7 MiB | 111.8 MiB | 285 MiB | 725 B per node |
| ordinary session, limit 10,000, `levelOfDetail` depth 0, layout deferred, after the import | 630.7 MiB | 586.4 MiB | 757 to 1,198 MiB | 1,178 B |
| the same after a one-node write | 846.1 MiB | 598.3 MiB | | 1,580 B |
| ordinary session, limit 10,000, layout now, after the import | 812.5 MiB | 752.7 MiB | 7,771 MiB (one run; counted peak 33.4 GiB, not repeated) | 1,517 B |
| scope session, 9,500-member subtree (21,801 elements), structure (layout deferred, no scene) | **96.9 MiB** | **16.9 MiB** | 1,178 MiB (peak live 894 MiB, includes the host's blocks) | **4,661 B** |
| the same with layout (scene not built) | 315.6 MiB | 206.7 MiB | 4,384 MiB (peak live 4,982 MiB) | 15,180 B |

What this says about `memory()` and RSS:

- For an **ordinary session `memory()` is accurate** (within 1 to 9 % of the live heap) except for two things it does not
  see: the query index that the first `find` or `neighbourhood` builds (**+32.6 MiB**, 8 % of the session; `structureIndex` in the
  answer is 0.18 MiB) and the old revision a write leaves while a reader holds it (see "revision copies").
- For a **scope session `memory()` is 5.7 times too small** (16.9 MiB against 96.9 MiB): it does not count the scope record
  (`PartialScope`: the stubs, the boundary entries, `reparented`, expansions, evictions), which are JSON values. Estimated
  with `memory::value` over the answer's lists it is 85.2 MiB: 39,022 stubs and 19,724 boundary entries, about 1.5 KB (1,521 B) each. A
  host that weighs sessions by `memory()` (the session store does) would under-count scope sessions by that factor.
- **RSS is 2 to 12 times the live heap** (macOS, after pressure relief): 2.0 times for the ordinary session in the end, 2.5 after
  the import (the import's peak of 665 MiB, text and request and parse, leaves pages the allocator keeps), 12 times for the
  scope session whose peak, in this driver, includes the host's blocks and request copies. `memory()` is the right
  budget quantity; RSS must be bounded by the import peak, not by the steady heap.
- Per element the ordinary session costs **809 B** (741 B by `memory()`), and the scope session **4.7 KB** (4,661 B) per member or inner
  edge (813 B by `memory()`). The target is well under 100 B.

### Where the 433.4 MiB of the ordinary session go (limit 1,000, after the reads)

The whole structure is held **twice**: `fullGraph` (364.6 MiB by `memory()`) is two copies of 182.3 MiB, a chunked copy
(`SourceGraph`, structural sharing of revisions, #521) and the flat `Arc<Graph>` it was made from (`SourceGraph::from_arc`
clones every node and edge and every string; the flat form is kept as the revision's flat form). One copy is 123.9 MiB of
strings and 58.4 MiB of node and edge structs (104 bytes each, strings' headers included). The typed graph straight from the JSON is
larger (205.6 MiB) because its lists have 23.4 MiB of spare capacity; the session's copies are trimmed.

Caveat found on review: the string and struct lines of this table (and of the lever arithmetic below) were derived from the
byte counts of the driver's `strings` line, and 104 B x 561,605 elements is 58.4 x 10^6 bytes, that is 55.7 MiB, not 58.4 MiB.
They were not re-derived (the raw lines of the runs are not kept), so those lines may be about 4.9 % high against the other
rows in MiB, and "unattributed" is correspondingly low. The totals, the measured rows above and the percentages (ratios) are not affected.

| component | MiB | share | note |
|---|---|---|---|
| id strings, copy 1 | 120.1 | 27.7 % | node ids 18.2; `parentId` copies 15.6; edge `source`/`target` copies 79.5; edge ids 6.9 |
| kind strings, copy 1 | 3.7 | 0.9 % | 21 node kinds in 176,000 strings, 26 edge kinds in 385,605 (at 16 B granule: 9.0 MiB) |
| node and edge structs, copy 1 | 58.4 | 13.5 % | 104 B each; most of it the three `String` headers and `Option` |
| copy 2 (the other form of the same graph) | 182.3 | 42.1 % | the same three lines again |
| id index | 12.6 | 2.9 % | `contentIds`, appears with the first write (24 B per element) |
| adjacency | 32.6 | 7.5 % | the query index, built by the first `find`/`neighbourhood` (62 B per edge, 58 B per node); nodes only: 9.7 MiB |
| containment index | in copy 1/2 | | there is none beside `parentId`: 15.6 MiB of parent-id copies per copy; `GraphIndex.parent` is 16 B a node when it is built |
| view projection (`sourceGraph`, `viewGraph` of the 1,000-node view) | 3.5 | 0.8 % | |
| layout state (`layeredPlans` 9.0, `snapshotRest` 5.5, `boxes` 0.7, `routes` 0.4) | 15.6 | 3.6 % | for a 1,000-node view |
| unattributed | 4.6 | 1.1 % | |
| **total** | **433.4** | | |

Other shapes:

- **Layout deferred, limit 10,000, `levelOfDetail` depth 0** (the shape of `regress_551`): 630.7 MiB after the import: the two
  copies (364.6), a third structure for the view (`sourceGraph` 165.1, `viewGraph` 44.1) and 12.6 of snapshot. **One write
  adds 215 MiB** to the live heap while `memory()` grows by 12 MiB: that is the **revision copy** (the store keeps the replaced
  revision for readers and the patch copies the view's source graph; 209 MiB is the size of `sourceGraph` plus `viewGraph`). At limit 1,000 the same write
  adds 12.8 MiB (the id table).
- **Layout at limit 10,000** (layout now): 812.5 MiB, of which the layout state is 388 MiB (`layeredPlans` 248.5, `snapshotRest`
  89.3, view 36.2, routes 8.9, boxes 5.2): 48 % of the session; the layout of 10,000 nodes peaked at 33 GiB counted heap in the one run
  (RSS 7.6 GiB). Not repeated; it is a finding about the layout, not about the structure.
- **Scope session of 9,500 members (21,801 elements)**: 96.9 MiB structure only, of which the scope record is about 85 MiB (88 %)
  and the graph about 8.5 MiB (409 B per element, as the typed graph); with the layout 315.6 MiB: **layout state 218.8 MiB, 23 KiB
  per member** (`layeredPlans` 130.2, `snapshotRest` 52.5, routes 5.1, boxes 2.0). Its `export` is the same state in text.

### Bytes per element, by component (one copy, requested bytes)

| per element | B | where |
|---|---|---|
| node: struct 104 + id (103 avg) + parent-id copy (89 avg over all nodes) + kind (6.6) | about 303 | 176,000 nodes |
| edge: struct 104 + `source` and `target` copies (206) + id (17.8) + kind (6.7) | about 335 | 385,605 edges |
| typed graph overall (slack included; 205.6 MiB / 561,605) | 384 | |
| session, two copies, index and view (433.4 MiB / 561,605) | 809 | the table above |

## Estimates (not implemented: from the breakdown above)

Baseline: the ordinary session, 433.4 MiB, 809 B per element. Each line is an estimate from the measured byte counts of the
table above; the compact layout assumes ids interned to `u32`, `source`, `target` and `parent` as `u32`, kinds as `u8`, node-id
text prefix-shared along the containment path (path text of the nodes: 15.26 MiB, of which 2.01 MiB is new segment text once a
child's path is its parent's plus a segment; the head `source::type:` 2.91 MiB interned to two bytes), and an arena for the text.

| lever | arithmetic (per copy unless said) | estimated gain | session after |
|---|---|---|---|
| **Hold the whole graph once** (flat or chunked, not both) | copy 2 is 182.3 MiB | **-182.3 MiB (-42 % of the 433.4 MiB session)** | 251.1 MiB, 469 B |
| **Id interning and prefix sharing**, edges and parents by index | edge ends and parent ids as `u32`: -79.5 -15.6 text and about -18 MiB of struct; node ids prefix-shared: -15.8; kinds as `u8`: -16.6 (text 3.7 and 24-byte headers, 12.9 MiB); and the remaining struct shrink (Node 104 to about 16 B, Edge 104 to about 20 B): the compact whole-structure layout is 5.9 MiB for nodes (35 B each: 13 B text, 8 B reference, 4 parent, 2 kind/source, 8 hash slot) and 8.1 MiB for edges (22 B each: 4 + 4 + 1 + 5 text + 8 reference) = 14.0 MiB (26 B per element) | **-168.3 MiB per copy (-92 % of the 182.3 MiB copy)**; with both copies -336.6 MiB (-78 % of the 433.4 MiB session) | 82.8 MiB (155 B) after the single copy |
| **Compact adjacency** (CSR, 4-byte indices; replaces the query index, `contentIds` and `GraphIndex.ends`, which is 32 B per edge) | CSR 8 B per edge and 8 per node = 4.3 MiB plus an id table of 8 B a node, 1.3 MiB, against 32.6 + 12.6 MiB | **-39.6 MiB (-9 % of the 433.4 MiB session)** | 43.2 MiB, 81 B |
| **No layout state until a view is opened** | 15.6 + 3.5 MiB at a 1,000-node view; 388 MiB at a 10,000-node view | -19.1 MiB (-4 % of the 433.4 MiB session at a 1,000-node view); **-388 MiB (-48 % of the 812.5 MiB session at a 10,000-node view)**; **-218.8 MiB (-69 % of the 315.6 MiB scope session)** for the 9,500-member scope session | 24.1 MiB, **45 B per element** |
| (scope sessions) **typed scope record** instead of JSON values | stubs and boundary as records of indices: about 12 B per stub and 16 B per boundary entry = 0.75 MiB against 85.2 MiB | **-84.5 MiB (-87 % of the 96.9 MiB structure-only scope session)** | 12.4 MiB, 599 B per element, then -218.8 MiB lazy layout |

The four levers together, on the ordinary session: 433.4 -> about 24 MiB, **about 45 B per element** (an upper estimate: the 4.6
MiB that is unattributed is kept; the string and struct lines carry the caveat above). Any one of "hold once" or "intern ids" alone does not reach 100 B: once is 469 B, interning
both copies is 96.8 MiB (181 B); together with the single copy they give 155 B, and the adjacency and the lazy view bring it under
100. A budget of 1 to 2 GiB per process would hold about 1.3 to 2.7 million elements of this shape at the present 809 B, and 24 to 48 million at 45 B (estimate). These counts are of the live heap only; RSS is about 2 times
that (see above), so a limit on RSS holds about half as many.

The three largest by estimated gain on the ordinary session: **(1) id interning and prefix sharing (-92 % of the structure)**,
**(2) holding the graph once (-42 %)**, **(3) no layout state until a view opens (-48 % at a 10,000-node view; -4 % at 1,000)**;
compact adjacency is fourth (-9 %). On a scope session the order is: typed scope record (-87 %), lazy layout (-69 % when
laid out), interning (-7 MiB of 8.5 MiB graph).

## What was not done, and limits

- Timings are of one process on a loaded machine; use the instruction counts to compare, the walls only for the order of
  magnitude. `n` is 3 to 15 (p95 of 3 to 5 is the maximum).
- The engine was given JSON values, not text. The transport (parse and write of text) is measured only in the export/load table.
- Neighbourhood rows are run B; the subtree, host and limit rows are run A. The `12000` rows that appear twice in raw
  files of run A (a duplicate of the 9,500-node case caused by a driver error, corrected and run again under "limit") are
  not used; their identical instruction counts (55,143 against 55,088 M) are what the load note above refers to.
- The one-write steps of `session-l10000` and the reads of `session-deferred` were not completed: the first read after a
  deferred layout of a 10,000-node view ran for more than nine minutes at 5.7 GiB RSS before it was stopped.
- Not measured: Linux, WASM, concurrent sessions, a real store adapter, scope by query or labels (not built yet), the
  `packages/node` adapter.
