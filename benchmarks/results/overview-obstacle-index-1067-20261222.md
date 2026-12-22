# Overview routes (#1067): blocker-first visibility test (and a grid that was dropped)

Machine: Apple M3, macOS; build: `--profile fast` (release optimisation level, no LTO); revision: e10f25fd plus the change of #1067 (branch `overview-index-1067`); `threads: 1`; one process, 3 requests per graph, the median is listed.
**Load: shared machine, 1-minute load average 56 to 103 during the "after" runs and 74 to 103 during the "before" runs (the two were run one after the other in one script), so the times are inflated by an unknown factor and are only an indication. Allocator calls, bytes and instructions do not depend on the load: quote those.**

Tool: `cargo run --profile fast -p arqlet-runtime --example overview_routes_cost -- GRAPH.json NODE_BUDGET REPS` (new; counting allocator, `proc_pid_rusage` instructions on macOS, FNV-1a hash of the answer's `routes`). "Before" is the binary of e10f25fd, "after" the changed one. Graphs: `code-index-3000` is `benchmarks/overview/generate.py --nodes 3000 --seed 1`, `code-index-600` is `--nodes 600 --seed 2`, `overview-10000` is the `benchmarks/generate.py` dataset (hashes in `benchmarks/manifest.json`). Instructions, calls and bytes are for the whole request with routes (the overview is laid out in the same request); "plain" is the request without the option.

| graph | budget | routes hash (before = after) | plain ms | routes ms before | routes ms after | alloc calls before | after | alloc MB before | after | instructions before | after |
|---|---|---|---|---|---|---|---|---|---|---|---|
| code-index-600 | none | f38cf3ba6a57357d | 169 / 109 | 2001 | 964 | 237794 | 261822 | 133.2 | 149.5 | 3.490 G | 2.740 G (-21.5 %) |
| code-index-3000 | none | bba4748bc3f54876 | 1043 / 721 | 12427 | 4137 | 1131117 | 1252303 | 659.7 | 802.1 | 22.923 G | 16.744 G (-27.0 %) |
| code-index-3000 | 1000 | 58fc02c42d89d2e5 | 321 / 180 | 3222 | 2252 | 619190 | 674967 | 240.1 | 293.2 | 7.123 G | 5.493 G (-22.9 %) |
| overview-10000 | 2000 | 2eb22b26fe2c8a06 | 821 / 873 | 20145 | 14764 | 1735432 | 1935700 | 618.7 | 902.1 | 36.089 G | 28.650 G (-20.6 %) |

(plain ms is before / after.) The routes are byte-identical on all four, and on the three graphs of `the_routes_are_byte_identical_to_those_before_the_obstacle_index`.

Reading, and what did not work:

- The grid over the obstacles of a route (candidate scan, "run into" checks, blocked count) alone changed nothing measurable: instructions on code-index-600 went from 3.49 G to 3.54 G, on code-index-3000 from 22.9 G to 23.5 G, allocator calls rose 10 to 15 % (the sorted candidate lists). A flat top level of 4000 nodes with 6000 random edges (tmp, not stored) gave 15.4 G instructions before and 14.4 G with the grid and the blocker-first test, and 35 % more allocator bytes.
- The cost is in the search itself. On code-index-3000 the searches (about 8400 rounds) expanded 78 million pairs of corners, 70 million visibility tests, 0.78 million of them visible (counters in a throw-away build): the quadratic pair loop of the A*, not the lookup of obstacles. A second grid over the discs of one search made it worse (8.6 G instead of 3.5 G on code-index-600): a search holds 13 discs on average (at most 102), so a bounding-box comparison per disc is cheaper than walking cells.
- What gave the 21 to 27 %: the visibility test remembers the disc that blocked the last segment and tests it first (`all` over the discs, so the answer is the same). It brought the discs tested per visibility test down to about 2.7.
- Remaining and not done: the pair loop of the search (an angular sweep from each corner, or pruning corners that cannot lie on a shortest path) would change the structure of the search and its tie-breaks; it needs its own acceptance by hash.

## Three-way comparison (decides what stays)

Same driver, `--profile fast`, `threads: 1`, 3 requests per graph, the three binaries run back to back (base, blocker-first only, grid + blocker-first). Base is the router of e10f25fd; "blocker-first" is the base plus only the change to the visibility test (`clear`), with the old `children` candidate search; "grid + blocker-first" is 8d12c3e8. 1-minute load average 129 to 171 during the runs (shared machine): times are not quoted, counts do not depend on load.

| graph | budget | routes hash (all three) | instructions base | blocker-first only | grid + blocker-first | alloc calls base = blocker-first | grid + blocker-first | alloc MB base = blocker-first | grid + blocker-first |
|---|---|---|---|---|---|---|---|---|---|
| code-index-600 | none | f38cf3ba6a57357d | 3.497 G | 2.674 G (-23.5 %) | 2.735 G (-21.8 %) | 237794 | 261822 | 133.2 | 149.5 |
| code-index-3000 | none | bba4748bc3f54876 | 22.908 G | 16.121 G (-29.6 %) | 16.733 G (-27.0 %) | 1131117 | 1252303 | 659.7 | 802.1 |
| code-index-3000 | 1000 | 58fc02c42d89d2e5 | 7.117 G | 5.220 G (-26.7 %) | 5.472 G (-23.1 %) | 619190 | 674967 | 240.1 | 293.2 |
| overview-10000 | 2000 | 2eb22b26fe2c8a06 | 36.094 G | 27.383 G (-24.1 %) | 28.590 G (-20.8 %) | 1735432 | 1935700 | 618.7 | 902.1 |

The blocker-first test alone gives the whole drop, and a bit more (the grid costs 1 to 4 % of the instructions), with the allocator calls and bytes of the base. The grid is removed; the routes stay byte-identical (`the_routes_are_byte_identical_to_those_before_the_obstacle_index`). The first table and the "Reading" above describe the grid + blocker-first build (8d12c3e8, parent of the commit that removes the grid).
