# Views over a shared source: memory per extra view and read throughput (#366), 2026-12-02

Provisional; single runs, not a claim for other hardware or graphs.

- Machine: Apple M3, 8 cores, 16 GB, macOS (Darwin 25.0). `UV_THREADPOOL_SIZE=16`. Load average at the runs: 2.6 to 3.0 (other work on the machine).
- Build: `node packages/node/build.mjs --profile fast --features query`, base revision 07e8000 plus the change of branch `views-366`.
- Driver: `benchmarks/views-memory.mjs --nodes N --views 1,2,4,8 --calls C` (raw lines: `views-memory-20261202-200k.jsonl`, `-1m.jsonl`). A flat graph of N nodes and 1.5 N edges (LCG seed 7), `limit: 400`, scene left out of the answers. Views alternate between the default options and `direction: tb`.
- Memory is the live heap of the native module (its counting allocator, read with a `memory` request on an empty session: bytes allocated and not freed; not the resident size of the process), as a difference from before the source or session was opened. "Extra view" is the cost of opening one more view of the source (before it answers any read); "extra session" is a session that imports the same graph with the same limit.
- Throughput: K callers, each with its own view (or its own session, or all on the one session), each sending the same mix of 3 reads one after the other (`query` `MATCH (a {id: X})-[:calls*1..6]->(b) RETURN count(DISTINCT b)`, `neighbourhood` 5 hops, `details`); calls per second over all callers. A session's reads run together too (#353).

## Memory

| nodes | source | extra view (open) | extra session (import) | view as share of a session |
|---|---|---|---|---|
| 200k | 86.3 MB | 7.1 MB | 68.2 MB | 10% |
| 1M | 415.4 MB | 29.5 MB | 338.3 MB | 9% |

The source holds the graph, the index, the tree and the content once; a view holds its own selection, drawing and state, and the
whole graph by reference (the graph, the index, the tree, the row maps and the property indexes are shared objects: checked by
`views::tests::views_share_the_graph_and_the_read_structures_of_their_source`). N views cost the source plus N times the extra view,
N sessions N times the session. At 200k, 8 views: 142.9 MB; 8 sessions would be 8 x 68.2 = 545 MB (4 measured: 273 MB in addition to the source).

What a view still costs that grows with the graph: after its first `neighbourhood` the view keeps its `ViewData`, which has arrays by
node of the whole graph (3.6 MB at 200k nodes, measured per view; about 18 bytes per node, so about 18 MB at 1M). After the first
reads (`views warm`) the 8 views at 200k weighed 172.3 MB together, 29 MB more than at open; at 1M, two views 517.4 MB, 43 MB more. The
row maps and property indexes a property read needs are built once: the first view builds them and hands them to the source, the
views that read afterwards take them (a view that was opened before takes them at its next read that must build).

## What a view costs to open

A view is drawn from the shared graph, so opening one validates the graph and selects from it again: O(nodes), no copy. 1.27 s at 200k
(an import of the same graph costs a first import's parse and index besides), 15.7 s at 1M. The validation (`validate_resolved`) is
repeated for every view and could be kept with the source: not done. One run at 200k took 254 s for one view open (the 7th) while
others took 1.3 s; the run was repeated and did not show it again (a pause of the machine during the first run is the likely cause;
not explained).

## Read throughput (calls per second)

| nodes | callers | views of one source | sessions | one session |
|---|---|---|---|---|
| 200k | 1 | 7427 | 7094 | 7228 |
| 200k | 2 | 13884 | 13362 | 12269 |
| 200k | 4 | 20230 | 18632 | 19883 |
| 200k | 8 | 14676 | not measured (4 sessions) | 14688 |
| 1M | 1 | 1879 | 1822 | 1892 |
| 1M | 2 | 2991 | 2498 | 2538 |

Reads of views run at the same rate as reads of sessions (the tolerance of single runs on a loaded machine is wider than the
differences here, apart from the 1M case with 2 callers, 2991 against about 2500, one run each). The point of the views is memory:
the same throughput with N clients on one source for one source's memory plus a small amount per view, and edits of different views
run at once without holding the source. Eight callers are limited by the machine's cores and the pool, as for sessions.
