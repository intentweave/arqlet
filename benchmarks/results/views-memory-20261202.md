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

A view is drawn from the shared graph, with no copy. After the first measurement the repeated validation was removed (the source
validated the graph at import; only an abstracting view that selects by what it shows resolves it again) and the connected selection
is kept per (graph, limit). Open time, same machine and graph, before and after: 200k 1.27 s to 1.07 to 1.21 s; 1M 15.7 s to 15.2
to 15.8 s. The validation was not where the time goes. At 1M the phases of an open are: select and prepare 0.57 s the first
time and 0.06 s with a kept selection, layout of the selection 15.0 s. That layout is of 400 nodes with 12 022 edges at 200k (the
benchmark's generator makes the most connected nodes dense among themselves), so its cost follows the selection's edges, not the
graph; a session's import pays the same layout. Remaining O(nodes) work in an open: the id table and the keep flags of the selection
(about 0.06 s at 1M).

One run at 200k took 254 s for one view open (the 7th) while others took 1.3 s; it did not repeat in later runs (about 20 opens,
a threaded stress test and several parity runs). No lock wait explains it (see the stress test `opens_edits_reads_writes_and_closes_from_many_threads_make_progress`,
with a watchdog); a pause of the machine is the likely cause, not proven.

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
