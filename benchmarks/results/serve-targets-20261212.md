# Partial-graph operations against the interactive targets (#586, 2026-12-12)

Targets from the issue: an expansion under **300 ms at p95 (1 s at worst)**, a traversal under **1 s at p95**. Measured on the
synthetic graph of #586 (seed 586, 176,000 nodes, 385,605 edges, 26 edge types, 25,000 roots, depth up to 19, degree p99 37,
maximum 2,600), with the driver `crates/runtime/examples/scopes_memory.rs`. This run added two parts to it, `part_traverse` (the
`neighbourhood` read at 1 to 3 hops) and `part_traverse_query` (Cypher with demand); the other operations and the breakdown were
already in the driver. #586 states targets for expansions and traversals only; the other rows are compared against 300 ms / 1 s for
orientation and say so.

## Machine, build, revisions, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 27.2.1, rustc 1.99.0, `--release` (thin LTO), cargo feature `query`. Shared with other
  agents; the 1-minute load average is recorded per row by the driver and is given as `L` in every row (at the start of the row's part).
- **Measurement passes** (named "passes" so they are not confused with the protocol's rounds, which are the demand and resume rounds
  of one operation):
  - **A**: main `39722f33` (has #598 lazy open and #604 paged expansion with budgets, not #612 or #619). Two passes of the cheap parts
    (A1 at load 10 to 70, A2 at load 4 to 18) and one pass of the subtree opens (3 repetitions, load 12 to 25; a second pass was stopped
    after six rows, load 4, because the 9,500-member layout takes about five minutes a repetition). Rows of `open`, `nb`, `host`,
    `exportload` and `reads` are from A, and the first view / `layout: "defer"` row.
  - **B**: `b261b732` (main after #612 queries with demand and #619 eviction patch path) plus this branch at `0c3ff007` (the engine
    is main's): `traverse`, `evict` and `expand`, two passes (B1 at load 8 to 14, B2 at load 8 to 13). Expansion, eviction and the
    traversal rows are from B.
  - **C**: the same engine and the driver of the review fixes (a non-answer now panics), `traverse` only, two passes at **load 30 to 40**.
    It is given only where it contradicts B.
  - A did not run on the code after #612 and #619; those two do not change the open, neighbourhood, export, load or read paths as far as
    I know (#619 is eviction, #612 the query demand), which I did not verify by a second run. The expansion rows of A and B agree to
    20 percent, and instruction counts to 1 percent.
- **Statistics:** the table gives p50 / p95 by nearest rank; "p95" is the maximum for n ≤ 19. n is 3 to 7 per row (10 for the traversal
  rows of an ordinary member, 20 for reads) and is in the verdict where it is 3.
- **Times:** `engine` = `EngineSession::run_value` summed over all rounds; `host` = block building of the indexed twin of
  `referenceBlocks` (`Host::block`, checked equal to the operation's blocks on four demands at the start of every run), i.e. what a
  store adapter would cost with an index. The operation `referenceBlocks` itself scans all edges per demand (the graph travels in the
  request): **230 to 920 ms per demand** here (`host` part, 1 id to 3,000 ids, load 10 to 16), so a host that used it would miss the
  expansion target on its own. `Mi` = engine instructions retired (millions, user-mode counter), which does not move with load.
- **Traversal:** #612 is merged, so the traversal is a Cypher query with `demand: {structure: true}` on a scope session of a
  3,000-member subtree (opened with `layout: "defer"`; the host answers each demand from the index and the query repeats with all
  blocks). The `neighbourhood` read at 1 to 3 hops (no demand, reads what the session holds) is reported beside it. The ordinary
  members are chosen from the session's members; their adjacency is already loaded by the open, so a one-hop query on them needs **no
  demand round (1 round)**. The hub (`h.hubs[0]`, degree 2,600) is **not** a member of the session (`hubInSession: false`), so its queries
  demand its adjacency (2 or more rounds).

```sh
cargo build --release -p arqlet-runtime --features query --example scopes_memory
E=target/release/examples/scopes_memory
$E ops 7 host,nb,expand,evict,exportload,reads,traverse   # pass A (twice) on 39722f33
LAZY=1 $E ops 7 expand                                    # expansions opened and expanded with layout:"defer", then the first view
$E ops 3 open,limit                                       # subtree opens (and the refusal over the view limit)
$E ops 7 traverse,evict,expand                            # pass B (twice) on b261b732+
$E ops 7 traverse                                         # pass C (twice), at load 30 to 40
```

## Against the targets

"First view" is the layout and drawing of the opened members; the structure (members, edges, stubs) is available as soon as the open
answers. Every operation here can be asked without layout (`layout: "defer"`, `scene: false`); the first view is then a separate read
and is listed on its own. Where a row has two loads, the better is given and the other is in the verdict. `Pass` is the pass the
row comes from; the load is the driver's value for that row.

| operation (case) | pass | p50 / p95 ms, engine + host, rounds | Mi (engine) | load | target | verdict |
|---|---|---|---|---|---|---|
| expandScope, ordinary stub, 0 hops | B2 | 0.7 / 2.1 (host 0.0), 2 | 10 | 13 | 300 | **met** |
| expandScope, ordinary stub, 1 hop | B2 | 2.1 / 20.9 (host 3.3), 3 | 24 / 238 | 13 | 300 | **met** |
| expandScope, subtree stub, 1 level | B2 | 11.5 / 12.0, 3 | 171 | 12 | 300 | **met** |
| expandScope, all child stubs of a 9.5k tree, 1 level | B2 | 66.9 / 67.6 (host 4.3), 3 | 890 | 12 | 300 | **met** |
| expandScope, hub (degree 2600), 0 hops | B2 | 38.9 / 41.5 (host 8.3), 2 | 456 | 13 | 300 | **met** |
| expandScope, hubs of degree 1700 / 1100, 0 hops | B2 | 26 / 29 and 16 / 18, 2 | 305, 197 | 13 | 300 | **met** |
| expandScope, hub, 1 hop, **unpaged** | B2 (A1: 2,269 / 2,337 at load 21) | 741 / 769 (host 54), 3 (n=5) | 10,737 | 13 | 300 / 1 s | **missed 300 ms**; 1 s met only at load 13 (769), not at load 21 (2.3 s): not reliable |
| expandScope, hub, 1 hop, **first page of 250** (`limit`) | B2 | 91 / 94 (host 12), 3 (n=5) | 1,162 | 12 | 300 | **met** (A1 at load 21: 437) |
| expandScope, hub, 1 hop, **first page of 500** | B2 | 131 / 133 (host 16), 3 (n=5) | 1,677 | 12 | 300 | **met** (A1 at load 21: 642: unclear loaded) |
| expandScope, hub, `maxNew 500` (refusal with its size) | B2 | 24 / 24 (host 8), 2 (n=5) | 243 | 12 | 300 | **met** (the answer is the refusal) |
| expandScope, hub, 1 hop, unpaged, `layout: "defer"` | A2 | 322 / 334 (host 54), 3; first view 453 (n=5) | 3,590 | 4 | 300 | **missed** 300 ms (334); 1 s met; the view is another 0.45 s |
| openScope, neighbourhood, ordinary node, 1 hop | A2 | 1.4 / 2.6, 1 to 3 | 13 / 22 | 17 | 300 | **met** |
| openScope, neighbourhood, ordinary node, 2 hops | A2 | 13 / 21 (host 4.8), 4 | 136 / 217 | 16 | 300 | **met** |
| openScope, neighbourhood, ordinary node, 3 hops (about 4,000 members) | A2 (A1: 433 / 836 at load 23) | 122 / 281, 5 | 1,350 / 3,157 | 10 | 300 | **met at load 10, marginal** (281 vs 300, n=7); **unclear under load** (836 ms at load 23, same instruction count) |
| openScope, neighbourhood, hub, 1 hop (2,600 members) | A2 (A1: 741 / 851 at load 11 to 17) | 1,074 / 1,136 (host 202), 3 (n=7) | 4,480 | 18 | 300 / 1 s | **missed 300 ms**; **over the 1 s worst case at load 18** (1.14 s), under it at the lower load (0.85 s); the first view is a further 2.7 s |
| openScope, neighbourhood, hub, 2 hops | A2 | 280 / 283, 3: the **refusal** over the view limit (`viewLimit`, from the blocks in hand) (n=7) | 2,340 | 15 | 300 | refused in 0.28 s; the 2-hop view itself is not served |
| openScope, subtree, root of 60 (no stated target; 300 ms for orientation) | A (second pass) | 7.2 / 8.0 per level (8 rounds); 3.8 / 3.9 in one round (n=3) | 96 / 52 | 4 | none | within 300 ms |
| openScope, subtree, 441 members (no stated target) | A | 591 / 603 per level (15 rounds); 147 / 170 in one round (n=3) | 1,824 / 520 | 24 | none | **unclear** (taken at load 24). At the 0.08 ms per Mi that the 500-member row shows at load 4 it would be about 150 ms per level and 40 ms in one round: an estimate, not a measurement |
| openScope, subtree, 500 members (no stated target) | A (second pass; first pass in brackets) | 98 / 98 per level (14 rounds), 28 / 28 in one round [160 / 445 and 91 / 91 at load 24] (n=3) | 1,225 / 361 | 4 | none | within 300 ms at load 4; unclear under load |
| openScope, subtree, 3,000 members (no stated target; 1 s for orientation) | A | 3,949 / 5,323 per level (19 rounds); 860 / 1,358 in one round (n=3) | 13,880 / 2,858 | 20 | none | per level far above 1 s; one round about 1 s, unclear |
| openScope, subtree, 9,500 members (no stated target) | A | 16,639 / 20,662 per level (21 rounds); 1,424 / 2,335 in one round (n=3) | 55,495 / 12,792 | 17 | none | above 1 s both ways |
| first view (layout) after a deferred open, 3,000 / 9,500 members (no stated target) | A | 37,694 / 247,953 (per level) (n=3) | not counted | 19 / 17 | none | far above any target |
| openScope, subtree, 12,000 members (over the view limit) | A | 2,359 / 2,577 (the refusal) (n=3) | 20,851 | 16 | none | refused in 2.4 s; the early refusal needs the blocks of the levels first |
| evictScope (keep nothing) after growing 3,000 / 9,500 members | B2 | 29.6 / 30.5 and 101 / 196 (n=7 / 5) | 346 / 1,192 | 10 / 8 | 300 (orientation) | within 300 ms |
| expandScope under a budget `{nodes: 400}` that evicts, 3,000 / 9,500-member tree | B2 | 77 / 87 and 107 / 150, 4 rounds | 970 / 728 | 8 / 9 | 300 | **met** |
| export, scope session of 500 / 3,000 / 9,500 members (5.9 / 54 / 224 MB JSON) | A2 | 8 / 65 / 278 | n/a | 4 to 8 | none stated | grows linearly |
| load (from text), same sessions | A2 | 16 / 199 / 1,354 (parse 9 / 79 / 342) | n/a | 4 to 8 | none stated | 224 MB takes 1.4 s |
| read: `find` (limit 20) | A2 | 0.6 / 0.9 | | 4 | 300 (orientation) | within |
| read: `details` | A2 | 0.2 / 0.3 | | 4 | 300 (orientation) | within |
| read: `neighbourhood` op, 2 hops (3,000-member session) | A2 | 2.7 / 4.0 | | 4 | 300 (orientation) | within |
| read: `scene` of the 3,000-member session | A2 (A1: 332 / 558 at load 37) | 135 / 141 | | 4 | 300 (orientation) | within at load 4; unclear loaded |
| read: Cypher on the session (count of `calls`; id lookup with neighbours) | A2 | 0.4 / 0.4; 0.1 / 0.2 | | 4 | 1 s | **met** |
| **traversal** `neighbourhood` op, 1 / 2 / 3 hops on a 3,000-member session | B2 | 2.3 / 2.5; 2.5 / 2.9; 2.6 / 3.6 (n=20) | 24 / 25 / 28 | 4 | 1 s | **met** (reads only what is loaded; it does not demand) |
| **traversal** `neighbourhood` op, 1 / 2 / 3 hops on a 2-hop neighbourhood scope (29 members) | B2 | 0.0 / 0.0 for all three (n=20) | 0.2 to 0.6 | 4 | 1 s | **met** (trivially small) |
| **traversal** Cypher one hop with demand, ordinary member (1 round: its adjacency is in the session) | B2 (C: 83 / 108 at load 33) | 26.8 / 28.5 (n=10) | 316 | 13 | 1 s | **met** |
| traversal, `[*1..2]` with demand, ordinary member | B2 (C: 187 / 381 at load 32) | 53 / 86, 2 (n=10) | 637 / 953 | 13 | 1 s | **met** |
| traversal, `[*1..3]` with demand, ordinary member | B2 (C: 310 / 846 at load 36) | 82 / 354, 3 (n=10) | 967 / 3,791 | 12 | 1 s | **met at load 12; unclear under load** (p95 846 ms and 1.47 s in two passes at load 30 to 36) |
| traversal, `shortestPath` with `[*..6]` to another member, ordinary member | B2 (C: 865 / 1,763 at load 38) | 172 / 396 (host 54), 3 to 4 (n=10) | 1,919 / 4,066 | 12 | 1 s | **met at load 12; unclear under load** (p95 1.0 s and 1.76 s in two passes at load 34 to 38) |
| traversal, one hop from the hub | B2 | 85 / 86, 2 (n=3) | 945 | 13 | 1 s | **met** (n=3) |
| traversal, `[*1..2]` from the hub (13,873 reached) | B2 (C: 1,887 / 2,188 at load 37) | 349 / 352, 3 (n=3) | 3,740 | 13 | 1 s | **met at load 13 (n=3); missed under load** (1.2 to 2.2 s at load 31 to 37) |
| traversal, `shortestPath` from the hub | B2 (C: 692 / 793 at load 37) | 190 / 194, 3 (n=3) | 2,022 | 12 | 1 s | **met** (n=3) |
| traversal, `[*1..3]` from the hub | B2, C (two passes each) | 390 / 405 and 1,541 / 2,456 (n=3), these times include the refusal | 4,100 | 12 to 40 | 1 s | **not met: no answer.** `demandTooLarge` in all 6 repetitions of each of the 4 passes (B1, B2, C1, C2). It is not counted among the met rows |

Traversal tally: the ordinary-member and hub traversals in B were answered within 1 s at p95 (load 12 to 13), except that the hub
`[*1..3]` traversal was refused and is **not met**. Under load 30 to 40 (C) the `[*1..3]` and `shortestPath` rows of an ordinary member and
the hub `[*1..2]` row exceeded 1 s at p95 in at least one pass; their instruction counts are unchanged.

## Breakdown

Engine time dominates everywhere the host is an index (host p95 0 to 54 ms against the engine's 20 to 1,000). Protocol rounds: 2 to 3
for an expansion or a traversal that demands, 1 for one that needs no demand, 4 for an eviction-causing expansion, and **one per level**
for a subtree (8 for 60 members, 14 for 500, 19 for 3,000, 21 for 9,500), each round repeating the validation of every block sent so far.

- **Expansion at a hub:** 10.7 GI of engine work for the unpaged 1-hop expansion (about 750 ms at load 13, 2.3 s at load 21), of which
  about two thirds is the layout of the new members: the same expansion with `layout: "defer"` is 3.6 GI (274 ms engine) and the view
  that follows is 0.45 s. Paged (250 or 500) it is 1.2 and 1.7 GI. The 0-hop expansion at a hub is 0.2 to 0.5 GI (14 to 39 ms).
- **Neighbourhood at a hub:** 4.5 GI for 2,600 members (1 hop); the first view after it is 2.7 s (layout). Two hops (77,627
  members) is refused from the blocks in hand, 2.3 GI, 0.28 s.
- **Subtree open, one level per round:** per-round cost rises with levels because each repeat re-reads all earlier blocks:
  3,000 members take 13.9 GI at 19 rounds against 2.9 GI when the host sends everything in one round (4.9 times the work, 4.6
  times the time). The first view then costs 38 s (3,000) and 248 s (9,500): the layout is the largest cost of the whole run.
- **Traversal with demand:** the cost is the demand rounds' revalidation plus the walk: 0.3 to 4.1 GI. `[*1..3]` from an ordinary
  member reaches 85 nodes at p50 but up to several hundred (3.8 GI at p95).
- **Export and load:** linear in size, about 22 to 29 ms per 1,000 members for export and 66 to 142 ms for load; of the load, parse is
  25 to 40 percent and the engine's import the rest. Not on the interactive path.

## Largest costs

1. **Layout of a view** (first view or default open): 38 s for 3,000 members, 248 s for 9,500, 2.7 s for a 2,600-neighbour hub. It
   is not part of an expansion at small sizes (an ordinary stub: 2 ms) but decides every case with more than about 400 members.
2. **Subtree open one level per round:** the per-round work grows with the depth (19 rounds of growing revalidation); the same open
   in one round is 4.6 times faster at 3,000 members. At 441 members the per-level open was 0.6 s at load 24 (about 0.15 s estimated at
   a low load: unclear).
3. **Unpaged expansion at a hub** (1 hop, 2,600 neighbours): 0.74 to 0.92 s at load 8 to 13, 2.3 s at load 21, missing the 300 ms
   target by two to three times or more (the layout of the new members is the bulk; see the deferred and paged rows).
4. **`referenceBlocks` as the host:** 230 to 920 ms per demand, from the scan of all edges; an indexed host is 0 to 80 ms. Not an engine
   cost, but with the reference adapter every operation with a demand misses 300 ms.
5. **`[*1..3]` from a hub** is refused (`demandTooLarge`); the hub traversal target is not met for that query. The hub's 3-hop
   neighbourhood scope (77,627 members) is not run.

## Proposed next steps (not implemented)

- **Hub expansion:** make the default expansion of a node above a degree threshold (about 500 neighbours) paged (`limit` 250 to 500) or
  deferred in the host's request, or default the page in the engine behind an option; both are measured as met (94 / 133 ms at load 12).
  The unpaged form stays for explicit requests.
- **Subtree open:** send the levels the host already knows in one round (`oneRound`), or let the engine keep the validated blocks of
  earlier rounds between rounds (validate only the new block). The second removes the 4.6 times on the per-round path without a host
  change; it needs a change in the open's resume path in `crates/runtime`.
- **Layout:** the first view of more than about 400 members misses every target; needs the layout work of the roadmap (progressive or
  bounded layout of a partial view), not a tuning of these operations. The deferred open already lets the host show the structure at
  once.
- **Hub traversals:** decide what a 3-hop traversal from a hub should do beyond refusing (page the frontier, or answer with a
  partial result and an open end); today the answer is an error.
- **Under load:** repeat the 3-hop neighbourhood open, the subtree rows and the traversal rows on an idle machine
  (`sh benchmarks/run.sh` rules); the rows marked unclear moved by 2 to 4 times between loads 4 and 38 with unchanged instruction counts.

## Assumptions and limits

- The host is the indexed twin (verified equal to `referenceBlocks` on four demands); a real store adds its own latency per round.
- **Timing scope:** the timings are `run_value` on an in-process `serde_json::Value` request. They exclude the JSON parse and serialize
  of the request and the answer, the clone of the accumulated blocks and the build of the request (all of which grow with the blocks
  sent in each round, so a per-level open pays them on every round); a real adapter (WASM boundary, Node, a backend) pays them on top.
- p95 is the maximum for n ≤ 19; a statement "met" with n = 3 is a statement about three runs.
- Instruction counts are the process's user-mode instructions retired around each engine call (macOS counter); the layout work of
  worker threads, if any, is not in them (not verified for the layout path).
- The pass A rows for `open`, `nb`, `host`, `export` and `reads` were not repeated after merging #612 and #619.
- The 9,500-member default-layout open (280 s, 1.25 TI) and its one-round first view (137 s) are in the run but are the layout's
  cost, not an operation target.
