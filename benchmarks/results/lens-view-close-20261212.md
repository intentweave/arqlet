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

## Addendum: `phys_footprint` from `task_info` (owner request, same day)

The question: RSS counts pages that `malloc_zone_pressure_relief` marked reusable, `phys_footprint` (Activity Monitor, jetsam) does not, so was RSS the wrong metric? The driver `crates/runtime/examples/lens_memory.rs` now reads `task_info(mach_task_self_, TASK_VM_INFO)` directly (a `#[cfg(target_os = "macos")]` extern block, no crate; `null` elsewhere) and prints `taskResidentMB`, `physFootprintMB` (differences to the baseline taken after the example's own graph is gone) and `reusableMB` (absolute). Same machine, Apple M3, macOS 27.2.1, but the load average was 45 to 66 (other agents; the machine was compressing memory), revision 4043844b plus the driver change, `fast` build, 40,000 nodes, 3 runs (raw lines: `lens-view-close-20261212-phys-run{1,2,3}.jsonl`).

| step | heap | phys_footprint run 1 / 2 / 3 | task resident run 1 / 2 / 3 |
|---|---|---|---|
| source opened | 32.8 | 56.3 / 57.4 / 54.7 | 58.9 / 60.0 / 57.4 |
| 3 lens views laid out | 78.1 | 158.0 / 203.0 / 204.5 | 162.4 / below baseline / below baseline |
| views closed | 32.8 | 158.0 / 203.0 / 204.5 | same |
| source closed | 0 | 158.0 / 203.0 / 204.5 | same |
| after the trim | 0 | 158.0 / 203.0 / 204.5 | same |

- `phys_footprint` does not drop after the trim in any of the 3 runs, nor after the views close or the source closes. So by the metric that Activity Monitor and jetsam use, this measurement does not show macOS giving the memory back. RSS was not the misleading metric here: `phys_footprint` agrees with it (and with the `footprint` tool of the first table).
- `reusableMB` (absolute) is 214 to 216 MB at the first step (pages the example's own graph build freed and the baseline trim marked reusable), and 0 to 0.3 MB at every later step in the runs shown (57.5 MB in an earlier run of 3 that was not kept). So the trim at the end did not turn the freed pages of the views into reusable pages, which is what would lower `phys_footprint`; it stays at its peak. Why `malloc_zone_pressure_relief` finds nothing to release after the close is not established here.
- "Task resident below baseline" (shown as 0.0) means the resident set fell under the starting value: the system was compressing or paging under the load, so RSS figures from this load are not comparable with the first table (taken at load 11 to 23). `phys_footprint` stayed stable across the steps.
- Not measured: a run on an idle machine, which is what would settle whether the system reclaims reusable pages when it is not under pressure.
