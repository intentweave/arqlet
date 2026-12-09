# Overview: the first-picture floor and the result cache (#513, provisional)

Driver: `crates/runtime/examples/overview_floor.rs` (`cargo build --profile fast -p arqlet-runtime --example overview_floor`; one run is
`overview_floor MODE NODES BUDGET FOCUS_REPEATS`). Raw lines: `overview-floor-20261209.jsonl` (a `run` line per process with the load
before it, instructions retired and the peak resident set from `/usr/bin/time -l`, then one line per request with its phase marks).
Phase marks are `arqlet_model::clock::mark` calls in `crates/runtime/src/overview.rs` (and `engine_session.rs`, `views/lens.rs` for the
text of the request and the answer); they read the host's clock, change nothing else, and cost nothing without a clock.

Machine: Apple M3, 8 cores, 16 GB, macOS (Darwin 25.0.0, arm64), Rust `fast` profile (target/fast, `lto` off), one thread (`threads: 1`).
Revisions: the main runs at `1618307`, the two runs of the whole 1M overview at `009c7b8` (it differs from `1618307` only in the cache's byte
bound, 128 MiB then 256 MiB, see the cache section; the runs of `1618307` for 1M whole are in the file too, they did not fit).
**The machine was not idle**: other agents were building and testing. Load average (1 minute) before each run: 11 to 22 for the runs up to 200k,
13 to 58 for the others (each `run` line has the three averages). Wall times are inflated, by about 2 to 3 times on the short runs, and a time is only
comparable inside one run. **Instructions retired** are load-independent but count the whole process (the example builds its graph and
opens the source too), so they are given as a size check, not as a phase cost. Single runs, no repeats: differences below about 20 % are noise.

Data: the graph of `benchmarks/first-overview.mjs --case lens` (three container levels, leaves below, 1.5 edges per node, seed fixed; `lens` mode
opens it as a source with one lens and a lens view, `asis` mode gives it to an engine session, the as-is overview of its containment). It is built in the
example, as in `lens_memory.rs`: `benchmarks/generate.py`'s `synthetic` has neither lens groups nor a 1M size. Nothing is written to disk. Nodes: 40,000,
200,000 and 1,000,000 (the whole lens overview has 15 % more, the lens's own groups: 46,000, 230,000, 1,150,000 shown).

## 1. Where the first picture goes (miss, `nodeBudget: 2000`, 2000 nodes shown), ms

| phase | lens 40k | lens 200k | lens 1M | as-is 40k | as-is 200k | as-is 1M |
|---|---|---|---|---|---|---|
| parse the request's graph | | | | 13.5 | 72.1 | 366.9 |
| check the graph (size, validity) | 4.1 | 30.5 | 329.3 | 4.0 | 36.0 | 498.7 |
| **hierarchy** | **73.9** | **421.8** | **2,781.2** | 13.6 | 126.9 | 1,270.6 |
| layout phase (all of the next four) | 139.8 | 307.2 | 2,043.2 | 137.2 | 252.3 | 2,043.9 |
| &nbsp; hints | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |
| &nbsp; arrangement (levels, radii, discs) | 111.6 | 150.4 | 913.3 | 115.6 | 147.2 | 930.6 |
| &nbsp; assemble | 0.1 | 0.1 | 0.5 | 0.1 | 0.1 | 0.8 |
| &nbsp; **per-node arrays and the cut** | **26.9** | **150.9** | **1,063.0** | 20.7 | 101.3 | 1,080.5 |
| cache key (hash of the request) | 4.7 | 23.6 | 123.2 | 0.5 | 2.3 | 11.7 |
| cache store | 0.1 | 0.5 | 1.6 | 0.1 | 0.2 | 4.2 |
| answer as a JSON value | 0.5 | 3.0 | 2.9 | 0.3 | 0.8 | 6.7 |
| answer as text | 2.3 | 7.6 | 30.8 | 2.2 | 7.7 | 34.0 |
| not attributed (reading the lens, its digest, the request) | 21.9 | 110.3 | 549.7 | 10.7 | 56.1 | 304.4 |
| **request total** | **247.3** | **904.5** | **5,861.9** | **182.1** | **554.4** | **4,541.1** |
| answer bytes | 654,033 | 2,445,459 | 8,470,868 | 653,858 | 2,445,371 | 8,470,713 |
| source import before it (`openSource`, lens only) | 197 | 1,397 | 9,713 | | | |
| instructions retired (whole process) | 17.4 G | 82.1 G | 432.2 G | 7.7 G | 29.8 G | 145.0 G |
| peak resident set (whole process), MB | 349 | 1,614 | 4,607 | 238 | 1,161 | 3,464 |

Shares of the request total: the **hierarchy is 30 %, 47 % and 47 %** of a lens's first picture at 40k, 200k and 1M and 7 %, 23 % and 28 % of an as-is one;
the per-node arrays another 11 %, 17 %, 18 % (lens) and 11 %, 18 %, 24 % (as-is). Hierarchy, arrays and the graph check together, which all grow with the
whole graph and not with the 2000 nodes shown, are 42 %, 67 % and 71 % of a lens picture (1M: 4.2 of 5.9 s) and 21 %, 48 % and 63 % of an as-is one.
The arrangement is the part that belongs to the picture, yet it also grows at a fixed 2000 shown (112, 150, 913 ms): some of it is per-node work
outside the discs (levels and radii over the hierarchy); it was not analysed.

## 2. The whole overview (miss, no budget), ms

| | lens 40k | lens 200k | lens 1M | as-is 40k | as-is 200k | as-is 1M |
|---|---|---|---|---|---|---|
| request total | 2,633.9 | 30,619.3 | 109,490.8 | 2,524.3 | 23,247.3 | 112,551.5 |
| hierarchy | 75.9 | 1,365.0 | 6,382.1 | 15.1 | 365.8 | 2,493.3 |
| arrangement | 2,485.8 | 28,397.7 | 97,580.0 | 2,449.7 | 22,138.6 | 106,460.1 |
| per-node arrays | 23.0 | 314.7 | 2,252.9 | 16.1 | 188.7 | 1,126.0 |
| answer value and text | 12.0 | 139.5 | 534.6 | 10.2 | 75.8 | 345.8 |
| answer bytes | 3,088,062 | 16,531,597 | 89,362,408 | 2,629,600 | 14,079,916 | 75,724,625 |
| load before the run (1 min) | 11.8 | 11.1 | 41.2 | 11.2 | 58.4 | 45.4 |

The whole overview is the arrangement (89 to 97 %, as #490 found), so the hierarchy is 0.6 to 6 % of it; it matters for the first picture only.
The 1M rows ran at load 41 to 58, the 200k lens row at load 11 (so 30.6 s at 200k against 109 s at 1M is not a measure of scaling).

## 3. The result cache: a repeated request, hit against miss, ms

The cache (`crates/runtime/src/overview/cache.rs`) keeps the result of the layout phase of a session (a lens view's, an engine session's); a hit skips the
layout phase and nothing else: the hierarchy is the session's own where it can be reused, the answer is still turned into text.

| request | size | lens miss | lens hit | as-is miss | as-is hit |
|---|---|---|---|---|---|
| `nodeBudget: 2000` | 40k | 247.3 | 28.3 | 182.1 | 3.3 |
| | 200k | 904.5 | 148.8 | 554.4 | 14.4 |
| | 1M | 5,861.9 | 712.1 | 4,541.1 | 62.4 |
| whole | 40k | 2,633.9 | 44.7 | 2,524.3 | 12.7 |
| | 200k | 30,619.3 | 493.9 | 23,247.3 | 106.4 |
| | 1M | 109,490.8 | 2,155.9 | 112,551.5 | 458.8 |

The answers are byte for byte the same (the tests; here the answer bytes of miss and hit are equal in every pair). What a hit costs: the answer as text (2 to 8 ms
at 40k, 33 to 500 ms at 1M), the cache key (lens 1M: 120 ms for the hash of the lens's 1M group entries; whole 1M: 195 ms), copying the stored answer, and,
for a lens view, what is done before the layout (reading the lens definition back as a value and its digest; about 0.55 s of the 0.71 s at 1M, not attributed
further). The whole 1M lens overview at `1618307` (cache of 128 MiB) was **not kept** (its estimate was above the bound), so the repeat took 166 s again; with 256 MiB
(`009c7b8`) it is kept and the repeat took 2.2 s against 109 s. Estimated bytes of one result: 112 to 117 per node of the whole answer (5.2 MB at 46,000 nodes, 26.3 MB at
230,000), 10 MB for a 2000-node picture of 200k nodes (it holds the places of every node for a later `carry`: 24 bytes a node).

## 4. A repeated focus (`nodeBudget: 2000`, `focus` the first shown node), ms

A request with `focus` continues from the places of the request before it (`start.carry`), and those places are part of the key (so that a hit is what recomputing
gives). The first request of a focus moves the places, the second moves them again, the third finds them where it left them and is a hit.

| request | lens 40k | lens 200k | lens 1M | as-is 40k | as-is 200k | as-is 1M |
|---|---|---|---|---|---|---|
| focus, first time (miss) | 173.0 | 987.4 | 6,580.8 | 63.9 | 370.3 | 3,776.2 |
| focus again (miss, places still move) | 168.3 | 955.5 | 6,629.1 | 63.6 | 358.5 | 3,753.5 |
| focus a third time (**hit**) | 130.7 | 750.1 | 5,350.3 | 34.7 | 210.6 | 2,133.4 |
| of which the hierarchy, built again from the carried places | 91.2 | 549.8 | 4,290.8 | 29.8 | 196.6 | 2,082.6 |
| hit as a share of the miss | 76 % | 76 % | 81 % | 54 % | 57 % | 56 % |

A focus request builds its hierarchy from the carried places (`start.nodes`: the clusters of those places), on a miss and on a hit alike, because the session's
hierarchy has to be the one the places belong to. So the cache saves the layout phase of a repeated focus (20 to 45 %), not its floor: the hierarchy is 70 to
98 % of a hit. (Whole overview, lens, 200k: focus first time 3,465 ms against the 30,619 ms miss: the carried layout is cheaper than a fresh one by itself.)

## 5. Does the hierarchy pay an index? (step 3 of #513, not built)

Numbers above, read once: the hierarchy is the **largest single share of the first picture of a lens overview** (47 % at 200k and 1M, 2.8 s at 1M), and with the arrays and the
graph check the part of a first picture that grows with the whole graph is 67 to 71 % (lens, 200k and 1M) and 48 to 63 % (as-is). It is **4 to 5 s of a 6 to 7 s request on every focus** at 1M (lens),
hit or miss, since carried places rebuild it. It is 0.6 to 6 % of a whole overview. An index per revision and lens (shared by `Arc`, updated by patches) would take
the hierarchy off every request of a lens view after the first, and off the carried requests too if it could be built from places; that is what these figures say about its worth. Whether it pays
for its memory (#501) and its incremental update under patches is the owner's decision, as asked. Not measured here: the per-node arrays (11 to 24 % of a first picture) are a second
floor that an index of the hierarchy would not remove (they are built from the graph's nodes and edges for the answer, then cut).

## Checked

- The new tests `overview_cache::` in `crates/runtime/tests/overview_cache.rs` (hit byte-identical to a recomputed answer in a session that drops its results before every
  request, including `focus`, `carry`, `expand`, `edgeData`, `containerStats`, a thread count of 4; invalidation; the LRU bound; the estimate; a stale `refines`), run in the `dev` profile
  (overflow checks) and in `fast`.
- No default changed: a request's answer is the same with and without the cache (the tests above). The refinement fingerprints
  (`fingerprints-20261207-default-0.14.0.jsonl`) were **not re-run**: they measure the layered refinement, which this change does not touch (the cache and the marks are in
  the overview path and `arqlet_model::clock`), and the benchmark sweep is for an idle machine.
