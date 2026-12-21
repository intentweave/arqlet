# Overview edge routes (#1042): straight lines against `edgeRoutes: "detour"`

Machine: Apple M3, macOS; build: `--profile fast` (release optimisation level, no LTO); revision: 2e03317e plus the change of #1042 (branch `overview-routes-1042`); `threads: 1`.
**Load: the machine was heavily loaded (1-minute load average 260 to 430 during the runs), so every time below is inflated by an unknown factor and only
the counts are reliable. Re-run on an idle machine before quoting a time.**

Tool: `cargo run --profile fast -p arqlet-runtime --example overview_routes -- GRAPH.json [NODE_BUDGET]` (one request without and one with the option;
the check of hits and crossings is written apart from the router). Graphs: `code-index-3000` is `benchmarks/overview/generate.py --nodes 3000 --seed 1`
(sha256 `a7f32ccd...7ab47595`, the demo's dataset) and `--nodes 600 --seed 2`; `overview-10000`, `org-chart`, `cloud-architecture` and `network-vlan` are
`benchmarks/generate.py` datasets (hashes in `benchmarks/manifest.json`). Overview of the containment of `parentId` (default lens), `nodeBudget` as listed.

"Hit edges": edges whose line enters a disc or box that is not theirs (an end, a shape above an end or one below an end are theirs). "Crossings":
pairs of segments of different edges that cross properly (not at a shared node). Routes are the shortest path around the inflated discs: crossings
are not minimised, bends are what the detours need (straight: 0). "Blocked": routes that still touch a shape (an end lying inside an overlapping sibling).

| graph | budget | nodes | edges | hit edges, straight | hit edges, routed (blocked) | crossings, straight | crossings, routed | bends, routed | length, straight | length, routed | overview ms | with routes ms |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| code-index-600 | none | 627 | 930 | 449 | 1 (1) | 10065 | 6497 | 3779 | 75136 | 92721 | 43 | 1204 |
| code-index-3000 | none | 3051 | 4501 | 2268 | 55 (55) | 101669 | 67506 | 19783 | 743747 | 840354 | 567 | 10766 |
| code-index-3000 | 1000 | 1000 | 1975 | 1114 | 22 (22) | 67250 | 42229 | 8757 | 543215 | 624263 | 132 | 2594 |
| overview-10000 | 2000 | 2000 | 5401 | 3729 | 15 (15) | 767781 | 646973 | 40826 | 3454542 | 4082853 | 303 | 8519 |
| org-chart | none | 104 | 82 | 38 | 2 (2) | 56 | 58 | 122 | 3782 | 4280 | 7 | 5 |
| cloud-architecture | none | 34 | 32 | 14 | 1 (1) | 39 | 23 | 41 | 1792 | 2123 | 3 | 3 |
| network-vlan | none | 37 | 47 | 13 | 0 (0) | 39 | 33 | 45 | 1150 | 1193 | 4 | 3 |

Reading: the routes remove 97 to 100 % of the hit edges; the rest are the blocked ones, which the answer counts. Crossings fall by 16 to 38 % on the
code indexes and overview-10000 (the detour avoids passing through a disc that other edges cross) but are not minimised: org-chart gains 2. Lines are 4 to 23 % longer.
The time of the routes (with the load above, one pass, the whole overview is laid out again in the same request, so "with routes ms" includes the
overview's own time) is dominated by the search around large discs; an index of the obstacles near a segment is the next step if it matters.
