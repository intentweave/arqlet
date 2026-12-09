# Lens views: memory per structure, and what closing gives back (#488), 2026-12-09

Provisional; single runs, synthetic data only. The live heap figures do not depend on load; RSS and footprint can (the allocator and the system's compression), and so can times (the machine was loaded, load average 16 to 23, and cargo tests ran beside the "after" runs), so no time claim is made.

- Machine: Apple M3, 8 cores, 16 GB, macOS (Darwin 25.0), Node 24.21, rustc 1.99.0.
- Build: `node packages/node/build.mjs --profile fast` (native module), before = origin/main 7c00e6c, after = branch `lens-memory-488` on 7c00e6c.
- Driver: `node --expose-gc benchmarks/lens-memory.mjs --nodes N --lenses tree,kind,both` (raw lines below); in-process: `cargo run --profile fast -p arqlet-runtime --example lens_memory -- N tree,both` (its own counting global allocator, in the example only).
- Data: a synthetic graph with containment (3 container levels, N/20 leaf containers, leaves below, 1.5 edges per node, fixed seed; `benchmarks/lens-memory.mjs`). Lenses (groups, `{communities: 0}` for the overview): `tree` (the containment path of 3 levels), `kind` (one group per node kind), `both` (kind, then the 3 levels).
- Live heap: the counting allocator of `crates/node` (`memory` request, `heapBytes`; the new `heapPeakBytes` is the highest live heap since the previous `memory` answer). RSS: `ps`. Footprint: macOS `footprint` (physical footprint; excludes pages libmalloc marked reusable). All three are differences to the state before the source was opened and include the JS side of the driver (the graph and lens objects, the parsed answers), which does not shrink with the engine.

## 1. Where the memory is

Live heap held by one laid-out lens view (estimated from capacities by the new `parts` of a lens view's `memory`, 40k nodes; the live difference measured by the counting allocator in brackets):

| structure | tree | kind | both |
|---|---|---|---|
| hierarchy (clusters: ids by index, parents, children, edges, links) | 5.55 MB | 4.97 MB | 5.88 MB |
| last drawing as text (kept for `exportLens`) | 3.07 MB | 2.79 MB | 3.25 MB |
| groups of the lens and references (`groupedSource`, positions of resolved edges) | 1.17 MB | 0.53 MB | 1.57 MB |
| places (`x`, `y`, `r` of the last layout) | 1.10 MB | 1.01 MB | 1.15 MB |
| hierarchy key, last options, overview request | < 0.01 MB | < 0.01 MB | < 0.01 MB |
| snapshots, `PatchCache`, `QueryCache`, copied graph, overview graph | 0 | 0 | 0 |
| estimated total (live difference) | 10.9 MB (10.4) | 9.3 (8.8) | 11.9 (11.3) |

The source graph is shared (the overview session holds the source's `Arc`), no snapshot, patch cache or query cache exists in a lens view, and no string is copied: the earlier work (#376) had removed those. What was left that nobody counted:

- **The lens definition in the source's registry** as a JSON value of its groups: about 4.7 MB per lens at 40k nodes (3 lenses: 14.2 MB), about 28 MB per lens at 200k (before: source 159.3 MB with two lenses, after 103.6 MB). As much as the lens view's own structures.
- **The transient peak of the first overview**: the request carried the lens's groups as a JSON value several times at once (a clone for `lenses`, ones in `resolve_lens`, for `options.groups`, for the layout's request and in `hierarchy_of`), plus the digest's text. It is released afterwards, but the allocator keeps the pages (section 3).
- **Opening a source** parsed all `lenses` as one value (the peak), and opening a lens view computed the key of its definition (a text of the whole definition) on every open.

## 2. Before and after (live heap in MB; `peak` is the highest live heap during the step, `rss` and `footprint` as above)

40k nodes, lenses tree, kind, both (one run each, `before-40k` and `after-40k` lines below):

| step | before heap | before peak | before rss | after heap | after peak | after rss | after footprint |
|---|---|---|---|---|---|---|---|
| source opened (3 lens definitions) | 34.5 | 114.6 | 171.7 | 20.3 | 59.7 | 85.7 | 63 |
| lens `tree` laid out | 44.9 | 104.6 | 236.0 | 30.8 | 51.2 | 109.2 | 59 |
| lens `kind` laid out | 53.7 | 94.3 | 218.6 | 39.6 | 57.5 | 67.9 | 97 |
| lens `both` laid out | 65.1 | 135.5 | 231.8 | 50.9 | 73.4 | 112.0 | 139 |
| all lens views closed | 34.5 | 65.1 | 232.5 | 20.3 | 50.9 | 112.1 | 139 |
| source closed | 0 | 34.5 | 232.6 | 0 | 20.3 | 112.3 | 139 |

200k nodes, lenses tree and both (`before-200k`, `after-200k`):

| step | before heap | before peak | before rss | after heap | after peak | after rss | after footprint |
|---|---|---|---|---|---|---|---|
| source opened (2 lens definitions) | 159.3 | 537.0 | 745.5 | 103.6 | 306.4 | 372.8 | 246 |
| lens `tree` laid out | 217.0 | 519.8 | 505.1 | 161.3 | 258.1 | 510.6 | 284 |
| lens `both` laid out | 279.3 | 635.0 | 698.7 | 223.6 | 333.8 | 669.7 | 444 |
| all lens views closed | 159.3 | 279.3 | 719.7 | 103.6 | 223.6 | 669.7 | 444 |
| source closed | 0 | 159.3 | 674.5 | 0 | 103.6 | 669.8 | 444 |

What changed (all answers byte-identical: the existing lens tests, `lens_views::`, `overview_lenses`, the e2e lens tests and the snapshot keys pass unchanged; the default fingerprints are not touched, no layout code changed):

1. A lens definition is kept as its canonical text and key (`LensDef`), parsed when a request needs the value. Source at 200k with two lenses: 159.3 to 103.6 MB (-35 %); the lens view's `lensDef` descriptor and snapshots read it back as the same value.
2. The overview of a lens view gets its lens by value (parsed once from the text, moved into the request, never cloned), strips `lenses` from the resolved request and `groups` from the layout's request, reads `groups` from the value in place and drops the group tables once they are in the graph. The first overview's peak above the steady state at 200k: 303 MB (tree) and 356 MB (both) before, 97 MB and 110 MB after.
3. `openSource` reads `lenses` as text and keeps one definition's value at a time (the peak of opening: 537 to 306 MB at 200k).
4. Opening a lens view no longer computes a key from the whole definition (it is kept with the definition).

Not changed: a lens view's steady cost is still about 55 to 60 MB at 200k (0.28 of the 200k source): the hierarchy and the last drawing text dominate (section 1). Both are what the view's answers need (`find`, `details`, `exportLens`); making them smaller changes representation across crates (`arqlet-layout`'s `Hierarchy`) and was left for a measured change of its own.

## 3. Does closing give memory back

- **Live heap: yes, completely.** After closing the lens views the live heap is the source's alone (34.5 to 34.5 before, 20.3 after, at 40k; 159.3 and 103.6 at 200k) and after closing the source it is 0 (the `LIVE` counter of the native module, `heapBytes`). So there is no leak and nothing held back by a cache, a snapshot or a `PatchCache`. The test `shared_views::lenses::tests::a_closed_lens_view_and_source_leave_no_strong_references` (weak pointers to the views, the source, the source's graph and the lens definition) shows that two lens views share the source's graph and its definition (strong counts 3 for the definition while open), that closing each leaves no reference to the view and brings both counts back to the source's alone, and that closing the source leaves none at all and `bytes()` 0.
- **RSS stays: allocator retention.** The resident set does not fall after the close (40k: 232.5 MB before and 112.1 after, both unchanged by the close; 200k: 719.7 and 669.7). The allocator keeps the pages: the high-water mark of the first overview (the transient copies above) and of opening is in them, and small blocks of the hierarchy are spread over many pages. Reducing the peaks (section 2) lowers what is kept: RSS at the end, 40k: 232.6 to 112.3 MB, 200k: 674.5 to 669.8 MB (this one is dominated by the JS side of the driver, the 200k graph and lens objects and the parsed answers).
- **Trim:** `crates/node` offers `engine.trimMemory()` (`NativeEngine.trimMemory`, `index.d.ts`): glibc `malloc_trim(0)` and macOS `malloc_zone_pressure_relief(NULL, 0)`, nothing elsewhere (no new dependency: two `extern "C"` declarations; the core has no platform call). **Measured on macOS: it does not lower the footprint** (a standalone program that allocates 2 million small blocks and 50 blocks of 2 MB and frees them keeps 178 MB of 289 MB after `malloc_zone_pressure_relief`, which returns 0; `after trimMemory` in the lines below is unchanged from `source closed`). libmalloc keeps the freed pages dirty until the system is under pressure; on this platform only a lower peak helps. **glibc's `malloc_trim` is not measured** (no Linux machine here); it is expected to return free pages from the arenas' tops and, since glibc 2.8, from the middle of the heap, but that is not a claim. A session-level `release` op through `dispatch` was not needed (the live heap already falls on close; `release` of parts exists for sessions).
- To see the retention without the JS side use the example: `cargo run --profile fast -p arqlet-runtime --example lens_memory -- 40000 tree,both` (set `LENS_MEMORY_FOOTPRINT=1` to print the footprint's categories at the end): after closing everything and a trim, the live heap is 0 and the footprint is still 158 MB (relative to the state before opening; an earlier run with a different baseline listed 132 MB `MALLOC_SMALL` and 49 MB `MALLOC_LARGE` dirty and 206 MB more marked reclaimable).

## 4. What is left

- Reading a kept definition back as a value (once per overview of a lens view): `LensDef::to_value` of the `both` lens at 200k nodes (9.1 MB of text) took 50 ms in one run (`LENS_MEMORY_PARSE=1 cargo run --profile fast -p arqlet-runtime --example lens_memory -- 200000 tree`), against 13 s for the first overview there.
- The steady cost of a laid-out lens view (hierarchy 5 to 6 MB and drawing text 3 MB per 40k nodes) and the peak of opening a source (60 MB above 20 MB at 40k: the graph is read as text and as its type) are untouched.
- Dropping the last drawing text (it is for `exportLens` and `ifBehind: "answer"`) and rebuilding it on demand would save 3 MB per 40k per view but changes when work is done; not done.
- The trim on glibc is unmeasured; a Linux run of `benchmarks/lens-memory.mjs` (it prints `rssMB`) would show it.
- ADR 0041 (revisions as versions): a lens view's structures will belong to a revision; `LensDef` is immutable and shared by `Arc`, so a revision can hold it as it holds the graph.

Raw lines: `lens-memory-20261209-before-40k.jsonl`, `-after-40k.jsonl`, `-before-200k.jsonl`, `-after-200k.jsonl` (the "before" lines have no `footprintMB`: the driver learned it after the first runs; the before binary is origin/main 7c00e6c plus the `heapPeakBytes` counter and the lens view's `memory` parts, which are diagnostics and change no answer).
