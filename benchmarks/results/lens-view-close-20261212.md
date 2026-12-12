# Lens views: what stays after close (#554), acceptance test and RSS on this machine, 2026-12-12

Provisional; single runs, synthetic data only. Live heap is load independent; RSS and footprint are not.

- Machine: Apple M3, 16 GB, macOS 27.2.1, rustc 1.99.0, load average 11 to 23 during the runs (other agents compiling and testing), so RSS and footprint are indicative.
- Revision: 85f10f41 (`lens-view-rss`, on origin/main 676987c5, which already holds the #554 fix of PR #561: `close_view` drops what the source derived when the last lens view closes). This change adds only the test below (test at 85f10f41, tightened afterwards in the commit that follows it).
- n = 3 runs of `target/fast/examples/lens_memory 40000 tree,kind,both` (fast profile, its own counting allocator, 40,000 nodes, 60,000 edges, seed fixed, three lens views). Figures are differences to the state before opening, in MB.

## Breakdown of what stays after the last lens view closes

- (a) Live and not needed: nothing is left. After the close the live heap equals the source alone (32.8 MB at 40k nodes, three lenses); after `closeSource` it is 0. The source's derived data (hierarchy index, layout-phase results of #513) was the one structure held with no view to use it; it was fixed in PR #561 (before: 66.1 MB after close, after: 32.8 MB). Nothing else was found: the shared `Arc`s (graph, lens definition) are covered by `a_closed_lens_view_and_source_leave_no_strong_references`, a lens view holds no snapshot, `PatchCache` or `QueryCache`.
- (c) Cache by design: the source's derived data while a lens view is open (counted in the source's estimate, `sourcesAndViews`, and dropped when the last lens view closes; the next lens view's first overview is cold), and the source's graph and lens definitions until `closeSource`.
- (b) Freed but not returned to the OS: the rest of RSS. The allocator keeps the pages of the first overview's peak.

## Acceptance test

`crates/runtime/tests/lens_close_heap.rs` (a test binary of its own with a counting global allocator; requests through `SharedViewStore`, the layer behind the Node adapter's `openSource`, `openView`, `view.overview`, `closeView`): 4,000 leaf nodes, 6,000 edges, three lens views laid out and closed, three rounds. Bound: live heap after close within 2 % of the source alone, each further round within 4 KB of the one before, and after `closeSource` not above the baseline plus 8 KB. The baseline is taken after a warm-up source (open, draw, close), with the request text subtracted. Run in the fast, `ci-test` (as CI) and debug profiles: all pass, the same figures (to 3 B).

| step | live heap (bytes) |
|---|---|
| source alone | 3,306,069 |
| three lens views laid out | 7,411,397 |
| after close, with the fix | 3,307,493 (+1,424) |
| after close, `release_derived` disabled | 6,344,887 (test fails) |
| after `closeSource` | 22,750 (settled baseline after the warm-up: 20,742, +2,008) |

The test passes in the fast and the debug profile.

## RSS before and after trim (40k nodes, 3 runs)

| step | heap | RSS run 1 / 2 / 3 | footprint run 1 / 2 / 3 |
|---|---|---|---|
| source opened | 32.8 | 65.3 / 64.1 / 64.3 | 62 / 61 / 61 |
| 3 lens views laid out | 78.1 | 163.6 / 162.3 / 171.4 | 159 / 157 / 167 |
| views closed | 32.8 | 163.6 / 162.3 / 171.4 | 159 / 157 / 167 |
| source closed | 0 | 163.6 / 162.3 / 171.4 | 159 / 157 / 167 |
| after `malloc_zone_pressure_relief` (the macOS trim of `trimMemory`) | 0 | 163.6 / 162.3 / 171.4 | 159 / 157 / 167 |

On this machine, in this measurement, macOS does not give the memory back: with the heap at 0, RSS and footprint are unchanged by the trim. Read `heapBytes`, not RSS. On Linux glibc `trimMemory()` (`malloc_trim`) returns it: about 190 to 200 MB to 15 to 27 MB (`rss-554-linux-20261211.md`, measured there, not here). The engine does not trim by itself; the host calls `trimMemory()`.
