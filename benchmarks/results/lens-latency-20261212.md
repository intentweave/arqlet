# Lens latency baseline (#646, ADR 0049 section 7), 2026-12-12

**Provisional baseline, machine not idle (load average recorded).** The machine was shared with other agents: load average (1 / 5 / 15 min)
from `uptime` before the synthetic run 8.39 / 7.88 / 6.48, after it 5.99 / 7.23 / 6.33; before the code-10000 run 5.99 / 7.23 / 6.33, after it
5.75 / 7.16 / 6.31 (8 cores). The load at the start of each case is in the raw files (5.8 to 6.2). No performance claim is made beyond
this file; it is the reference for later budgets, not a result. Native only, no WASM.

## Setup

- **Machine:** Apple M3, 8 cores, 16 GB, macOS 27.2, rustc 1.99.0. **Build:** `--release` (thin LTO), cargo feature `query`, run under `nice`.
- **Revision:** main `5305cea7` plus the driver of this branch (`lens-latency-baseline`: the part `lens` of
  `crates/runtime/examples/scopes_memory.rs`, `benchmarks/README.md` "Lens latency"). The commit with the driver was made after the run;
  between the run and the commit only `cargo fmt` changed the source.
- **Commands:** `scopes_memory ops 6 lens` (synthetic fixture, seed 586, scale 1.0: 176,000 nodes, 385,605 edges, the #586 graph) and
  `GRAPH_FILE=benchmarks/datasets/code-10000.json scopes_memory ops 6 lens` (`python3 benchmarks/overview/generate.py --nodes 10000 --seed 1 --out benchmarks/datasets/code-10000.json`, sha-256 `2fe8e1c65fd4a909c26f1bd3bb486a87847191b6781b9b89836c84830afd233b`, confirmed by regenerating: 10,000 nodes,
  15,111 resolved edges of 15,205; 94 unresolved ones left out). 6 repetitions per case, one fresh session per repetition (n per row: see Tables); the order of the
  three groupings rotates by repetition, so each grouping is first, second and third twice. Columns: median, min, max of 6.
- **Through:** `EngineSession::run_value` (the session's `dispatch`), one request after the other. The host is the reference store
  (`Synth::block`, in memory, indexed): it answers the demand rounds and its time is `hostMs`, outside the engine's `ms`.
- **Cases:** a subtree of 3,000 members (the largest tree up to `LENS_MAX`), a subtree of 500 (synthetic only: the code graph has no tree
  of that size), and a 2-hop neighbourhood of a node of degree 3 to 6 (91 members synthetic, 37 code-10000), anchors chosen with a fixed seed.

## What each phase is

- `openScope`: the scope is declared and its structure demanded (rounds served by the host), **no layout, no scene** (`layout: "defer"`).
- `firstScene`: `{"op":"scene"}` on that session: the layout and the scene of the scope. **First lens = openScope + hostMs + firstScene** (noted after the row).
- `overviewFirst(g)`: the first `overview` request on the session, which **carries the member graph in the request** as a `serde_json::Value` through `run_value` (graph ingestion and grouping; no JSON text parse is timed, a host sending JSON text would see more), with grouping g.
  The overview takes its graph from the request, not from the scope: a lens over a scope is not built (ADR 0049 section 1, part 1 is new). So
  "switch" below is the overview's switch of grouping on a graph the session holds, not a switch on the scope's structure.
- `switch(g, first time)`: a following overview request without graph, grouping g not computed before in this session. `switch(g, back, cached)`: g again after it was computed.
- `expandScope`: one stub of the scope (a boundary stub, or any stub for a subtree), 1 hop (subtree: depth 1), no layout. `evictScope`: `keep: []`, after the expansion, no layout.
- `queryPivot`: one query `MATCH (n {id: ...})-[r]-(m) RETURN m.id` on a member, demanding structure (the result is not used as the next seed).
- Memory: the session's `memory` answer after the phase: total bytes and its `nodes` (members resident). It includes the layout, scene and overview the session holds at that point, so bytes per node grow with the phases; it is not the structure alone.

## Tables

Columns: engine ms (median, min, max of n runs), host ms, demand rounds, total memory, bytes per resident node. n is 6 per row, except `switch(g, first time)` n=4 and `switch(g, back, cached)` n=2 per grouping (the grouping order rotates over the 6 repetitions).

### Synthetic fixture (`lens-latency-20261212-synthetic.jsonl`)

#### subtree, 3000 members (load average at start: 6.16)
| phase | ms median | min | max | host ms median | rounds | total MiB | B/node |
|---|--:|--:|--:|--:|--:|--:|--:|
| evictScope | 52.0 | 51.3 | 171.2 |  |  | 83.6 | 29208 |
| expandScope | 71.0 | 69.8 | 92.1 | 0.0 | 2.0 | 83.6 | 29209 |
| firstScene | 6224.9 | 6205.1 | 8935.6 |  |  | 80.9 | 28260 | first lens (open+host+scene) 7403.4 (7350.3-10076.6)
| openScope | 1116.8 | 1085.9 | 1760.4 | 41.6 | 21.0 | 35.1 | 12252 |
| overviewFirst(communities) | 75.9 | 75.9 | 76.2 |  |  | 84.2 | 29429 |
| overviewFirst(containment) | 75.3 | 75.3 | 77.1 |  |  | 84.2 | 29429 |
| overviewFirst(flat) | 97.9 | 97.9 | 137.2 |  |  | 84.2 | 29429 |
| queryPivot | 24.2 | 23.9 | 44.0 | 0.0 | 1.0 | 83.6 | 29208 |
| switch(communities, back, cached) | 0.9 | 0.9 | 0.9 |  |  | 85.5 | 29872 |
| switch(communities, first time) | 71.3 | 70.4 | 192.6 |  |  | 84.8 | 29650 |
| switch(containment, back, cached) | 0.9 | 0.9 | 0.9 |  |  | 85.5 | 29872 |
| switch(containment, first time) | 72.0 | 70.6 | 105.5 |  |  | 84.8 | 29650 |
| switch(flat, back, cached) | 0.9 | 0.9 | 0.9 |  |  | 85.5 | 29872 |
| switch(flat, first time) | 71.0 | 70.6 | 72.1 |  |  | 84.8 | 29650 |

#### subtree small, 500 members (load average at start: 5.99)
| phase | ms median | min | max | host ms median | rounds | total MiB | B/node |
|---|--:|--:|--:|--:|--:|--:|--:|
| evictScope | 11.8 | 11.2 | 12.8 |  |  | 12.5 | 26170 |
| expandScope | 17.4 | 17.0 | 18.5 | 0.1 | 3.0 | 12.7 | 26383 |
| firstScene | 354.3 | 344.8 | 375.4 |  |  | 12.1 | 25331 | first lens (open+host+scene) 460.8 (445.8-486.9)
| openScope | 98.2 | 93.4 | 103.7 | 7.8 | 13.0 | 8.0 | 16861 |
| overviewFirst(communities) | 13.4 | 13.4 | 13.7 |  |  | 12.6 | 26379 |
| overviewFirst(containment) | 13.4 | 13.4 | 14.1 |  |  | 12.6 | 26379 |
| overviewFirst(flat) | 13.3 | 13.3 | 13.6 |  |  | 12.6 | 26379 |
| queryPivot | 5.1 | 5.0 | 5.7 | 0.0 | 1.0 | 12.5 | 26170 |
| switch(communities, back, cached) | 0.2 | 0.2 | 0.2 |  |  | 12.8 | 26808 |
| switch(communities, first time) | 12.7 | 12.6 | 14.1 |  |  | 12.7 | 26593 |
| switch(containment, back, cached) | 0.2 | 0.2 | 0.2 |  |  | 12.8 | 26808 |
| switch(containment, first time) | 12.7 | 12.5 | 13.6 |  |  | 12.7 | 26593 |
| switch(flat, back, cached) | 0.2 | 0.2 | 0.2 |  |  | 12.8 | 26808 |
| switch(flat, first time) | 13.2 | 13.0 | 13.7 |  |  | 12.7 | 26593 |

#### neighbourhood 2 hops, 91 members (load average at start: 5.99)
| phase | ms median | min | max | host ms median | rounds | total MiB | B/node |
|---|--:|--:|--:|--:|--:|--:|--:|
| evictScope | 6.6 | 6.5 | 6.9 |  |  | 5.7 | 65708 |
| expandScope | 12.0 | 12.0 | 12.3 | 0.5 | 3.0 | 6.5 | 68480 |
| firstScene | 9.9 | 9.8 | 10.4 |  |  | 5.6 | 64763 | first lens (open+host+scene) 30.2 (29.7-31.1)
| openScope | 16.7 | 16.4 | 17.2 | 3.4 | 4.0 | 5.4 | 61821 |
| overviewFirst(communities) | 9.1 | 9.1 | 9.3 |  |  | 5.7 | 65930 |
| overviewFirst(containment) | 9.2 | 9.2 | 9.3 |  |  | 5.7 | 65930 |
| overviewFirst(flat) | 9.3 | 9.3 | 9.4 |  |  | 5.7 | 65930 |
| queryPivot | 3.4 | 3.2 | 3.5 | 0.0 | 1.0 | 5.7 | 65708 |
| switch(communities, back, cached) | 0.1 | 0.1 | 0.1 |  |  | 5.8 | 66457 |
| switch(communities, first time) | 8.9 | 8.8 | 9.1 |  |  | 5.7 | 66194 |
| switch(containment, back, cached) | 0.1 | 0.1 | 0.1 |  |  | 5.8 | 66457 |
| switch(containment, first time) | 9.0 | 8.8 | 9.4 |  |  | 5.7 | 66194 |
| switch(flat, back, cached) | 0.0 | 0.0 | 0.0 |  |  | 5.8 | 66457 |
| switch(flat, first time) | 9.2 | 8.8 | 9.4 |  |  | 5.7 | 66194 |
### code-10000 (`lens-latency-20261212-code-10000.jsonl`)

#### subtree, 2373 members (load average at start: 5.75)
| phase | ms median | min | max | host ms median | rounds | total MiB | B/node |
|---|--:|--:|--:|--:|--:|--:|--:|
| evictScope | 6.4 | 6.1 | 7.4 |  |  | 8.5 | 3777 |
| expandScope | 10.6 | 9.9 | 11.8 | 0.2 | 3.0 | 8.8 | 3876 |
| firstScene | 625.9 | 584.8 | 643.4 |  |  | 7.1 | 3158 | first lens (open+host+scene) 703.8 (662.1-735.7)
| openScope | 72.3 | 70.6 | 84.7 | 7.0 | 7.0 | 3.1 | 1355 |
| overviewFirst(communities) | 118.6 | 118.6 | 128.3 |  |  | 8.8 | 3910 |
| overviewFirst(containment) | 131.3 | 131.3 | 173.0 |  |  | 8.5 | 3758 |
| overviewFirst(flat) | 129.5 | 129.5 | 139.5 |  |  | 8.5 | 3758 |
| queryPivot | 4.5 | 4.1 | 4.9 | 0.0 | 1.0 | 8.5 | 3777 |
| switch(communities, back, cached) | 0.3 | 0.3 | 0.4 |  |  | 9.4 | 4175 |
| switch(communities, first time) | 118.3 | 116.5 | 221.5 |  |  | 9.1 | 4042 |
| switch(containment, back, cached) | 0.3 | 0.3 | 0.4 |  |  | 9.4 | 4174 |
| switch(containment, first time) | 126.7 | 126.5 | 137.0 |  |  | 8.8 | 3891 |
| switch(flat, back, cached) | 0.3 | 0.3 | 0.4 |  |  | 9.4 | 4174 |
| switch(flat, first time) | 128.4 | 126.2 | 302.1 |  |  | 9.1 | 4042 |

#### neighbourhood 2 hops, 37 members (load average at start: 5.75)
| phase | ms median | min | max | host ms median | rounds | total MiB | B/node |
|---|--:|--:|--:|--:|--:|--:|--:|
| evictScope | 0.5 | 0.5 | 0.6 |  |  | 0.5 | 13391 |
| expandScope | 1.2 | 1.2 | 1.2 | 0.1 | 3.0 | 0.6 | 12802 |
| firstScene | 2.3 | 2.2 | 2.8 |  |  | 0.5 | 12797 | first lens (open+host+scene) 4.2 (4.0-4.7)
| openScope | 1.6 | 1.5 | 1.6 | 0.3 | 4.0 | 0.4 | 12012 |
| overviewFirst(communities) | 2.4 | 2.4 | 2.4 |  |  | 0.5 | 13483 |
| overviewFirst(containment) | 2.5 | 2.5 | 2.5 |  |  | 0.5 | 13483 |
| overviewFirst(flat) | 2.5 | 2.5 | 2.6 |  |  | 0.5 | 13483 |
| queryPivot | 0.4 | 0.4 | 0.4 | 0.0 | 1.0 | 0.5 | 13391 |
| switch(communities, back, cached) | 0.0 | 0.0 | 0.0 |  |  | 0.5 | 13800 |
| switch(communities, first time) | 2.2 | 2.2 | 2.3 |  |  | 0.5 | 13641 |
| switch(containment, back, cached) | 0.0 | 0.0 | 0.0 |  |  | 0.5 | 13800 |
| switch(containment, first time) | 2.2 | 2.2 | 2.4 |  |  | 0.5 | 13641 |
| switch(flat, back, cached) | 0.0 | 0.0 | 0.0 |  |  | 0.5 | 13800 |
| switch(flat, first time) | 2.2 | 2.2 | 2.3 |  |  | 0.5 | 13641 |

## Reading (this file's numbers only)

- First lens on the 3,000-member subtree is dominated by the layout of the scene (6.2 s median of 7.4 s), not by the structure (open 1.1 s, 21 rounds); the
  500-member subtree takes 0.46 s, the 91-member neighbourhood 30 ms. The 2,373-member subtree of code-10000: 0.70 s (layout 0.63 s). The layout is the
  load-sensitive part (max 10.1 s against min 7.4 s over 6 runs).
- Switching the grouping costs about as much as the overview's first request (71 to 98 ms for 3,000 members, 9 ms for 91), (the reason is not verified); a grouping already in the session returns in under 1 ms. That is a cache hit, not a switch of lens.
- Expand, evict and a query pivot on a resident scope are small beside the first lens: 71 / 52 / 24 ms for the 3,000-member subtree, 12 / 7 / 3 ms for the neighbourhood.
- Memory per resident member is 12 to 29 KB on the synthetic graph (ids of 60 to 200 characters) and 1.4 to 4 KB on code-10000 (ids of 7 characters), with the
  rest of the session in it; the small neighbourhoods show 13 to 68 KB because fixed session parts are spread over few members.

## Not measured

- **WASM:** needs the browser or worker build and its host; not run (native only).
- **Backend and browser transport:** only the in-process session; no JSON transport between processes.
- **Switch of rendering or of subgraph alone:** no operation switches only the rendering of a scope, and a lens does not own a scope yet (ADR 0049).
  Not invented here; the overview's grouping switch is the nearest thing.
- **Payload cache memory:** not built (ADR 0049 section 3).
- **#607 reference store:** does not exist yet; the driver's in-memory host is the store. Its `hostMs` (0 to 42 ms) is not a store's latency.
- **A switch that reuses the scope's structure without the member graph in the request:** the member graph is built host-side (untimed) from the reference graph.
- **An idle machine:** not available; repeat on one before any budget is set.

Raw lines: `lens-latency-20261212-synthetic.jsonl`, `lens-latency-20261212-code-10000.jsonl`.
