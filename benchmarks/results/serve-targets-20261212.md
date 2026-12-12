# Partial-graph operations against the interactive targets (#586, 2026-12-12)

Targets from the issue: an expansion under **300 ms at p95 (1 s at worst)**, a traversal under **1 s at p95**. Measured on the
synthetic graph of #586 (seed 586, 176,000 nodes, 385,605 edges, 26 edge types, 25,000 roots, depth up to 19, degree p99 37,
maximum 2,600), with the driver `crates/runtime/examples/scopes_memory.rs`. This run adds one part to it, `traverse` (below); the
operations and the breakdown were already in the driver.

## Machine, build, revisions, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 27.2.1, rustc 1.99.0, `--release` (thin LTO), cargo feature `query`. Shared with other
  agents, heavily loaded: the 1-minute load average is recorded per row by the driver and is quoted below as `L`.
- **Revisions:** the first pass ran on main `39722f33` (includes #598 lazy open and #604 paged expansion with budgets, but not #612 or
  #619). Main then merged **#612** (queries with demand, ADR 0044 stage 8a) and **#619** (eviction patch path), so `traverse`,
  `evict` and `expand` were measured again on `b261b732` plus this branch (merge `0c3ff007`; the engine is main's). Rows say which
  pass they come from. The `open`, `nb`, `host`, `exportload` and `reads` rows are from `39722f33`; none of #612 and #619 touches
  those paths (#619 changes eviction only; #612 adds the query demand), which I did not verify by a second run.
- **Rounds:** two interleaved rounds of the cheap parts (round 1 at load 10 to 70, round 2 at load 4 to 18), and one round of the
  subtree opens (3 repetitions, load 12 to 25; a second round was started and stopped after its first six rows, load 4, because the
  9,500-member layout takes about five minutes a repetition). Where two rounds exist the table gives the **quiet round (round 2)** and
  the loaded one in brackets. "p95" is the maximum for n below 20 (nearest rank), n is 3 to 7 (20 for the reads) and printed as is.
- **Times:** `engine` = `EngineSession::run_value` summed over all rounds; `host` = block building of the indexed twin of
  `referenceBlocks` (`Host::block`, checked equal to the operation's blocks on four demands at the start of every run), i.e. what a
  store adapter would cost with an index; the operation `referenceBlocks` itself scans all edges per demand (the graph travels in the
  request): **230 to 920 ms per demand** here (`host` part, 1 id to 3,000 ids, load 10 to 16), so a host that used it would miss
  the expansion target on its own. `Mi` = engine instructions retired (millions, user-mode counter), which does not move with load.
- **Traversal:** #612 is merged, so the traversal is a Cypher query with `demand: {structure: true}` on a scope session
  (the host answers each demand from the index, the query repeats with all blocks). The `neighbourhood` read at 1 to 3 hops (no
  demand, reads what the session holds) is reported beside it.

```sh
cargo build --release -p arqlet-runtime --features query --example scopes_memory
E=target/release/examples/scopes_memory
$E ops 7 host,nb,expand,evict,exportload,reads,traverse   # twice; also on b261b732+: ops 7 traverse,evict,expand
LAZY=1 $E ops 7 expand                                    # expansions opened and expanded with layout:"defer", then the first view
$E ops 3 open,limit                                       # subtree opens (and the refusal over the view limit)
```

## Against the targets

"Scene" below means the layout and drawing of the opened members; the structure (members, edges, stubs) is available as soon as the
open answers. Every operation here can be asked without layout (`layout: "defer"`, `scene: false`); the first view is then a
separate read and is listed on its own.

| operation (case) | p50 / p95 ms, engine + host, rounds | Mi (engine) | load | target | verdict |
|---|---|---|---|---|---|
| expandScope, ordinary stub, 0 hops | 0.7 / 2.1 (host 0.0), 2 | 10 | 13 | 300 | **met** |
| expandScope, ordinary stub, 1 hop | 2.1 / 20.9 (host 3.3), 3 | 24 / 238 | 13 | 300 | **met** |
| expandScope, subtree stub, 1 level | 11.5 / 12.0, 3 | 171 | 12 | 300 | **met** |
| expandScope, all child stubs of a 9.5k tree, 1 level | 66.9 / 67.6 (host 4.3), 3 | 890 | 12 | 300 | **met** |
| expandScope, hub (degree 2600), 0 hops | 38.9 / 41.5 (host 8.3), 2 | 456 | 13 | 300 | **met** |
| expandScope, hubs of degree 1700 / 1100, 0 hops | 26 / 29 and 16 / 18, 2 | 305, 197 | 13 | 300 | **met** |
| expandScope, hub, 1 hop, **unpaged** | 741 / 769 (host 54), 3 [round 1, load 8: 786 / 917] | 10,737 | 13 | 300 / 1 s | **missed** the 300 ms target; under the 1 s worst case |
| expandScope, hub, 1 hop, **first page of 250** (`limit`) | 91 / 94 (host 12), 3 | 1,162 | 12 | 300 | **met** |
| expandScope, hub, 1 hop, **first page of 500** | 131 / 133 (host 16), 3 | 1,677 | 12 | 300 | **met** |
| expandScope, hub, `maxNew 500` (refusal with its size) | 24 / 24 (host 8), 2 | 243 | 12 | 300 | **met** (the answer is the refusal) |
| expandScope, hub, 1 hop, unpaged, `layout: "defer"` | 322 / 334 (host 54), 3; first view 453 | 3,590 | 4 | 300 | **missed** (just), 1 s met; the view is a second 0.45 s |
| openScope, neighbourhood, ordinary node, 1 hop | 1.4 / 2.6, 1 to 3 | 13 / 22 | 17 | 300 | **met** |
| openScope, neighbourhood, ordinary node, 2 hops | 13 / 21 (host 4.8), 4 | 136 / 217 | 16 | 300 | **met** |
| openScope, neighbourhood, ordinary node, 3 hops (about 4,000 members) | 122 / 281, 5 [round 1, load 23: 433 / 836] | 1,350 / 3,157 | 10 | 300 | **met when quiet** (p95 281 is under 300, the maximum of 7); **unclear under load** (836 ms at load 23, 3.2 GI is the same work) |
| openScope, neighbourhood, hub, 1 hop (2,600 members) | 1,074 / 1,136 (host 202), 3 [round 1: 741 / 851] | 4,480 | 18 | 300 / 1 s | **missed**; the first view is a further 2.7 s |
| openScope, neighbourhood, hub, 2 hops | 280 / 283, 3: this is the **refusal** over the view limit (`viewLimit`, from the blocks in hand) | 2,340 | 15 | 300 | refused in 0.28 s (**met** as a refusal); the 2-hop view itself is not served |
| openScope, subtree, root of 60 | 7.2 / 8.0 (one level per round, 8 rounds); 3.8 / 3.9 (one round) | 96 / 52 | 4 | 300 | **met** |
| openScope, subtree, 441 members (depth 3 of the 9.5k tree) | 591 / 603 per round (15 rounds); 147 / 170 one round [load 24] | 1,824 / 520 | 24 | 300 | **missed** one level per round; one round **met** (loaded) |
| openScope, subtree, 500 members | 98 / 98 per round (14 rounds), 28 / 28 one round [load 4]; loaded: 160 / 445 and 91 / 91 | 1,225 / 361 | 4 | 300 | **met** quiet; per round **unclear under load** (445 ms) |
| openScope, subtree, 3,000 members | 3,949 / 5,323 per round (19 rounds); 860 / 1,358 one round [load 20 to 22] | 13,880 / 2,858 | 20 | 1 s (not an expansion) | per round **missed**; one round about 1 s, **unclear** |
| openScope, subtree, 9,500 members | 16,639 / 20,662 per round (21 rounds); 1,424 / 2,335 one round [load 12 to 17] | 55,495 / 12,792 | 17 | 1 s | **missed** |
| first view (layout) after a deferred open, 3,000 / 9,500 members | 37,694 / 247,953 (per round) | not counted | 19 / 17 | 300 | **missed** (layout, see below) |
| openScope, subtree, 12,000 members (over the view limit) | 2,359 / 2,577 (the refusal) | 20,851 | 16 | 1 s | refused in 2.4 s; the early refusal needs the blocks of the levels first |
| evictScope (keep nothing) after growing 3,000 / 9,500 members | 29.6 / 30.5 and 101 / 196 | 346 / 1,192 | 10 / 8 | 300 | **met** |
| expandScope under a budget `{nodes: 400}` that evicts, 3,000 / 9,500-member tree | 77 / 87 and 107 / 150, 4 rounds | 970 / 728 | 8 / 9 | 300 | **met** |
| export, scope session of 500 / 3,000 / 9,500 members (5.9 / 54 / 224 MB JSON) | 8 / 65 / 278 | n/a | 4 to 8 | none stated | no target; grows linearly |
| load (from text), same sessions | 16 / 199 / 1,354 (parse 9 / 79 / 342) | n/a | 4 to 8 | none stated | no target; 224 MB takes 1.4 s |
| read: `find` (limit 20) | 0.6 / 0.9 | | 4 | 300 | **met** |
| read: `details` | 0.2 / 0.3 | | 4 | 300 | **met** |
| read: `neighbourhood` op, 2 hops (3,000-member session) | 2.7 / 4.0 | | 4 | 300 | **met** |
| read: `scene` of the 3,000-member session | 135 / 141 [round 1, load 37: 332 / 558] | | 4 | 300 | **met** quiet; **unclear** loaded |
| read: Cypher on the session (count of `calls`; id lookup with neighbours) | 0.4 / 0.4; 0.1 / 0.2 | | 4 | 1 s | **met** |
| **traversal** `neighbourhood` op, 1 / 2 / 3 hops on a 3,000-member session | 2.3 / 2.5; 2.5 / 2.9; 2.6 / 3.6 | 24 / 25 / 28 | 4 | 1 s | **met** (reads only what is loaded) |
| **traversal** Cypher one hop with demand, ordinary member | 26.8 / 28.5, 1 | 316 | 13 | 1 s | **met** |
| traversal, `[*1..2]` with demand, ordinary member | 53 / 86, 2 | 637 / 953 | 13 | 1 s | **met** |
| traversal, `[*1..3]` with demand, ordinary member | 82 / 354, 3 | 967 / 3,791 | 12 | 1 s | **met** (p95 354 ms of 10) |
| traversal, `shortestPath` with `[*..6]` to another member, ordinary member | 172 / 396 (host 54), 3 to 4 | 1,919 / 4,066 | 12 | 1 s | **met** |
| traversal, one hop / `[*1..2]` from the hub | 85 / 86 (2 rounds); 349 / 352 (3 rounds, 13,873 reached) | 945; 3,740 | 13 | 1 s | **met** |
| traversal, `shortestPath` from the hub | 190 / 194 (3 rounds) | 2,022 | 12 | 1 s | **met** |
| traversal, `[*1..3]` from the hub | 368 / 369 (round 1), 390 / 405 (round 2); the first repetition's **answer in round 2 is `demandTooLarge`** (refused), so these times include a refusal | 4,103 | 12 | 1 s | **refused**, not answered: a hub's 3-hop reach is 77,627 members, beyond the demand cap |

The traversal rows are from the pass on `b261b732`+ (round 2, load 12 to 13; round 1 at load 14 gave the same figures within 10 percent
except for the first rows of the ordinary member, 107 / 268 ms, where a cold first call shows). The expansion rows are the quiet round
of that pass; the first pass at `39722f33` agrees to 20 percent (instructions agree to 1 percent).

## Breakdown

Engine time dominates everywhere the host is an index (host p95 0 to 54 ms against the engine's 20 to 1,000). Rounds: 2 to 3 for
an expansion or a traversal, 4 for an eviction-causing expansion, and **one per level** for a subtree (8 for 60 members, 14 for
500, 19 for 3,000, 21 for 9,500), each round repeating the validation of every block sent so far.

- **Expansion at a hub:** 10.7 GI of engine work for the unpaged 1-hop expansion (about 700 ms quiet, 2.1 s at load 22 in the first
  pass), of which about two thirds is the layout of the new members: the same expansion with
  `layout: "defer"` is 3.6 GI (274 ms engine) and the view that follows is 0.45 s. Paged (250 or 500) it is 1.2 and 1.7 GI. The 0-hop
  expansion at a hub is 0.2 to 0.5 GI (14 to 39 ms).
- **Neighbourhood at a hub:** 4.5 GI for 2,600 members (1 hop); the first view after it is 2.7 s (layout). Two hops (77,627
  members) is refused from the blocks in hand, 2.3 GI, 0.28 s.
- **Subtree open, one level per round:** per-round cost rises with levels because each repeat re-reads all earlier blocks:
  3,000 members take 13.9 GI at 19 rounds against 2.9 GI when the host sends everything in one round (4.9 times the work, 4.6
  times the time). The first view then costs 38 s (3,000) and 248 s (9,500): the layout is the largest cost of the whole run.
- **Traversal with demand:** the cost is the demand rounds' revalidation plus the walk: 0.3 to 4.1 GI. `[*1..3]` from an ordinary
  member reaches about 85 nodes (p50) but up to several hundred (3.8 GI at p95).
- **Export and load:** linear in size, about 22 to 29 ms per 1,000 members for export and 66 to 142 ms for load; of the load, parse is 25 to 40 percent and the engine's import the rest. Not on the interactive path.

## Largest costs

1. **Layout of a view** (first view or default open): 38 s for 3,000 members, 248 s for 9,500, 2.7 s for a 2,600-neighbour hub. It
   is not part of an expansion at small sizes (an ordinary stub: 2 ms) but decides every case with more than about 400 members.
2. **Subtree open one level per round**: quadratic in the depth of the subtree (19 rounds of growing revalidation). The same open
   in one round is 4.6 times faster. At 441 members it already misses the target (0.6 s) per round.
3. **Unpaged expansion at a hub** (1 hop, 2,600 neighbours): 0.74 to 0.9 s quiet, 2 to 4 s loaded, missing the 300 ms target
   by two to three times (the layout of the new members is the bulk, see the deferred and paged rows).
4. **`referenceBlocks` as the host:** 230 to 920 ms per demand, from the scan of all edges; an indexed host is 0 to 80 ms. Not an engine
   cost, but with the reference adapter every operation with a demand misses 300 ms.
5. `[*1..3]` from a hub answered `demandTooLarge` in the one run whose answer was printed (round 2); the round 1 answer was not printed, so whether it also refused is unchecked. The hub's 3-hop neighbourhood scope (77,627 members) is not run.

## Proposed next steps (not implemented)

- **Hub expansion:** make the default expansion of a node above a degree threshold (about 500 neighbours) paged (`limit` 250 to 500) or
  deferred in the host's request, or default the page in the engine behind an option; both are already measured as met (94 / 133 ms).
  The unpaged form stays for explicit requests.
- **Subtree open:** send the levels the host already knows in one round (`oneRound`), or let the engine keep the validated blocks of
  earlier rounds between rounds (validate only the new block). The second removes the 4.6 times on the per-round path without a host
  change; it needs a change in the open's resume path in `crates/runtime`.
- **Layout:** the first view of more than about 400 members misses every target; needs the layout work of the roadmap (progressive or
  bounded layout of a partial view), not a tuning of these operations. The deferred open already lets the host show the structure at
  once.
- **Under load:** repeat the 3-hop neighbourhood open and the subtree rows on an idle machine (`sh benchmarks/run.sh` rules); the rows
  marked unclear moved by 2 to 4 times between loads 4 and 25 with unchanged instruction counts.

## Assumptions and limits

- The host is the indexed twin (verified equal to `referenceBlocks` on four demands); a real store adds its own latency per round.
- p95 is the maximum for n below 20; a statement "met" with n = 3 is a statement about three runs.
- Instruction counts are the process's user-mode instructions retired around each engine call (macOS counter); the layout work of
  worker threads, if any, is not in them (not verified for the layout path).
- The first pass (`39722f33`) rows for `open`, `nb`, `host`, `export`, `reads` were not repeated after merging #612 and #619.
- The 9,500-member default-layout open (280 s, 1.25 TI) and its `oneRound` first view (137 s) are in the run but are the layout's
  cost, not an operation target.
