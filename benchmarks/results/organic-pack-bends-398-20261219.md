# Component packing and fewer bends in the constructive organic placement (ADR 0056, #398), 2026-12-19

Machine: Apple M3, macOS, rustc 1.99.0, Node v24.21.0. Base: origin/main `28ece987`; code at branch `organic-pack-398`, commit
`bb7ebf57` (part 1: component packing and the `auto` rule) and `85565563` (part 2: wider channels in dense components).
Build: release (thin LTO), `layout-command` without `benchmark-timings`, `CARGO_BUILD_JOBS=3`. The machine was **not idle**
(other agents running), so the figure is **instructions retired** (`/usr/bin/time -l`, whole process, one run per cell; the
count is deterministic; no timing claim). Requests: the 76 requests of `organic-stress-default-722-20261216/mkall.mjs` (seed
722, engine `metrics` through `score2.mjs`, `corpus.sh`), written with no options (default) and with `{"organicMethod":"auto"}`.
Tables from `organic-hybrid-0056-20261217/compare.mjs` (all 76 rows in `organic-pack-bends-398-20261219/table.txt`; columns
default | auto before (origin/main) | auto after part 1 | auto after part 2). Cell: instructions e9, geometry issues `g`,
overlaps `o`, line-node hits `h`, crossings `x`, bends `b`, area per node box `a`. The baseline columns were re-run with a
build of origin/main and reproduce the stored 2026-12-17 record cell for cell.

## What was built

1. **Component packing in D** (`organic/spike.rs`, `constructive_positions`). An area of several connected components has
   each component placed on its own (the former pipeline: pivot MDS, communities, grid cells, straightening) and the component
   rectangles packed on shelves, tallest first, `GAP` apart, rows about `sqrt(1.4 * total area)` wide (`pack_components`:
   rank space, every offset fixed before a box is placed, no box moved afterwards). One component: unchanged code path.
2. **The `auto` rule** (`organic::auto_dense`): an area of at least 100 children that has at least 1.5 links per child **or** at
   least one connected component per 10 children (union-find over the distinct pairs; isolated children count). The component
   threshold is **fitted on this corpus only** (advisor 161, workplace 95, awards 34 components in 200 children are in; all
   other areas of the corpus have fewer than 100 children or one or two components, and 1.4 or fewer links per child); no
   held-out set.
3. **Wider channels** (part 2): in a component with at least 1.5 links per node the cell pitch of the grid is box plus
   `1.5 * GAP`, not box plus `GAP` (`DENSE_CHANNEL`). Fitted on the five dense inputs (below).

## Part 1: the three sparse imports with many components

| input (components) | default | auto before | auto after part 1 |
|---|---|---|---|
| advisor 200/40 (161) | 7.33 g30 o0 h77 x42 b236 a2.8 | same as default (stress path) | 0.07 g0 o0 h0 x2 b116 a2.4 |
| workplace 200/110 (95) | 0.97 g0 o0 h1 x3 b254 a4.4 | same as default | 0.10 g0 o0 h0 x38 b276 a4.9 |
| awards 200/220 (34) | 2.54 g0 o0 h121 x164 b846 a7.8 | same as default | 0.25 g0 o0 h0 x246 b796 a5.8 |

The constructive path before this change took 17 to 24 times the area on these inputs (the 2026-12-17 record); packed, it
takes 2.4, 4.9 and 5.8. Against the default: **advisor is better on every column** (30 issues and 77 hits to 0, area 2.8 to 2.4,
crossings 42 to 2, bends 236 to 116). **Awards**: hits 121 to 0, bends and area lower, crossings 164 to 246 (higher).
**Workplace is a loss on three columns**: the default is nearly clean there (0 issues, 1 hit), and D has 0 hits but 38
crossings against 3, 276 bends against 254 and area 4.9 against 4.4. By the gate order (overlaps, hits, shared, crossings,
bends) D wins on hits (1 to 0), but a component-count rule cannot leave workplace out and keep awards (95 components against
34): the three inputs are not ordered by component count. Not met, stated plainly: "area not worse than about the default's"
holds for advisor and awards, and is 11 % above for workplace. Instructions: 0.07, 0.10 and 0.25e9 against 7.1, 0.95 and 2.5e9
(`auto` before; the default is within 3 % of those).

Totals over the 76 requests (instructions e9; geometry issues, overlaps, hits, crossings, bends):

| | instr | g | o | h | x | b |
|---|---:|---:|---:|---:|---:|---:|
| default | 365.2 | 592 | 162 | 46,718 | 348,447 | 36,220 |
| auto before | 78.8 | 30 | 0 | 199 | 176,444 | 33,268 |
| auto after part 1 | 68.6 | 0 | 0 | 0 | 173,691 | 32,076 |
| auto after part 2 | 67.4 | 0 | 0 | 0 | 168,115 | 30,604 |

The other 68 requests are identical in geometry in all four columns (68 of 76 "same"; the eight that differ are the eight
imports).

## Part 2: bends in D on the five dense inputs

| input | default | auto before | after part 1 | after part 2 (channels 1.5) |
|---|---|---|---|---|
| works 200/380 | 21.70 g44 o3 h1534 x5892 b2056 a3.8 | 0.44 g0 o0 h0 x2533 b2140 a8.1 | 0.33 x2008 b1560 a5.4 | 0.30 g0 o0 h0 x1639 b1524 a6.5 |
| all 200/506 | 27.74 g108 o26 h4092 x9520 b2042 a3.4 | 0.41 x4048 b2258 a5.5 | 0.40 x4531 b2166 a5.6 | 0.36 g0 o0 h0 x3714 b2058 a6.5 |
| d1000 200/1000 | 63.06 g172 o60 h12166 x51371 b3978 a2.9 | 0.82 x20746 b4600 a5.2 | 0.82 x20746 b4600 a5.2 | 0.70 g0 o0 h0 x20357 b4312 a6.3 |
| d2000 200/2000 | 172.36 g238 o73 h28694 x219419 b7216 a3.0 | 1.97 x110826 b9848 a5.6 | 1.99 x110826 b9848 a5.6 | 1.31 g0 o0 h0 x108573 b9060 a6.3 |
| d500 500/1500 | 7.09 g0 o0 h33 x57832 b14970 a12.1 | 2.53 x33878 b8464 a5.6 | 2.44 x31090 b8092 a5.7 | 2.10 g0 o0 h0 x29342 b7840 a6.7 |

(Part 1 also changes `works` and d500, which have 12 and 2 components, by packing them.) Bends against the default: works and
d500 lower (1,524 against 2,056; 7,840 against 14,970); **all 2,058 against 2,042 (+0.8 %), d1000 4,312 against 3,978 (+8 %),
d2000 9,060 against 7,216 (+26 %)**. Over the five: 24,794 against 30,262 (default), 26,266 after part 1, 27,310 earlier
(2026-12-17). **The target, bends not worse than the default on every dense input, is met on two of five** (works, d500) and
nearly on `all`; it is not met on d1000 and d2000. 0 overlaps and 0 hits kept on all five; crossings fall too (163,625 against
169,201 after part 1; the default has 344,034); area per node box rises from 5.2 to 5.7 to 6.3 to 6.7 (the default's 2.9 to 3.8
comes with its 46,519 hits).

What the bends are (a diagnosis on d1000, after part 1, edges classed by the grid distance of their ends): 159 edges
between neighbouring cells draw 2.75 bends on average (14 of them none), 426 edges one row or column away 4.8 and 415 further
apart 5.1. The default draws 771 of 1,000 edges with two bends, but 12,166 of its routes cross a box; the router has to go
around the grid of boxes through the gaps between the cells, and port sides come from `facing_sides` (the axis with the larger
gap), which sends an edge to a cell one row away but many columns along out of a side face into a column gap.

**Tried, in this order (five dense inputs, release-equivalent geometry from the `fast` profile; local, uncommitted
experiments with environment switches that are removed from the code):**

| variant | bends | crossings | area per node box |
|---|---:|---:|---|
| part 1 (cell pitch box + 1 gap) | 26,266 | 169,201 | 5.2 to 5.7 |
| channels 1.5 gaps (built) | 24,790 | 163,618 | 6.3 to 6.7 |
| channels 2 gaps | 26,094 | 170,099 | 7.4 to 7.9 |
| channels 3 gaps | 26,102 | 176,679 | 10 to 10.7 |
| d2000 alone, channels 4, 6, 8 | 9,076; 8,008; 8,338 | 111,876; 115,033; 121,432 | 12.9; 19.7; 28 |
| bend estimate in the straightening cost (a cell pair costs the bends of its route in a grid: 0 adjacent, 2 within one row or column, 4 else, plus Manhattan distance, weights 1/2/4/8 and Manhattan 0 to 1) | 26,010 to 26,078 (about -1 %) | 168,667 to 177,358 (up to +5 %) | unchanged |
| **port sides by grid direction** (`facing_sides` in an organic area: cells in the same or the next row use top and bottom faces, in the same or the next column left and right, so the route runs in the gap row or column; both ends on the same face when the cells share a row or column; 2 bends at best) | **23,686** (-10 %) | 172,993 | 5.2 to 5.7 |
| port sides by grid direction with channels 1.5 | 22,520 (-14 %); d1000 3,932 (below the default), d2000 8,258 (+14 %), all 1,772 | 183,934 | 6.3 to 6.7 |

Channels alone do not reach the default on d2000 (8,008 at 19.7 area). The port-side rule has the largest effect and with
1.5 channels brings four of five inputs to or below the default (works, all, d1000, d500); d2000 stays 14 % above. **It is not
built**: `facing_sides` is called from 12 places that build a port context, and the rule must apply only to boxes that D
placed on a grid. The decision `auto` makes (children and links of the area, after the lifting of links in `lib.rs`) and the
geometry of a pinned or warm-started area are not visible to a port context; a geometric test cannot tell a grid of one
group from a stress picture, and a wrong guess changes the default path's ports (fingerprints). It needs a per-area marker
that the snapshot carries (a design decision for the owner; ADR 0056 section 4). The same experiment is the evidence for it.

## Checks

- Default fingerprints: **13 of 13 identical** against `fingerprints-20261218-default-0.19.0.jsonl` (`target/release/bench`,
  13 small datasets, `--limit 100 --threads 1,4`, `benchmarks/fingerprint_compare.py`); `synthetic-2k` and `layerweave-code`
  not run. Also the 71 default answers of the corpus except the five dense inputs, byte for byte equal to the answers of
  origin/main's build (cmp).
- `threads` 1 against 4: identical (tests `many_components_give_the_same_answer_for_any_thread_count`,
  `auto_is_identical_for_any_thread_count`; the organic placement uses no threads) and in the parity run.
- Native against WASM and the native Node module: `ARQLET_PARITY_PROFILE=fast node tools/platform-parity.mjs --node`: **274 of 274 identical** on darwin-arm64, with three new cases (many components with `constructive`; many components with `auto` on 4 threads; the advisor fixture with `auto`); the dense `constructive` and `auto` cases there exercise the wider channels.
- Tests: `cargo test --profile fast -p arqlet-layout -p arqlet-runtime`: all pass (365, 348 and 1,856 tests, 0 failed); the new
  tests also pass in the debug profile (overflow checks). New tests: through `dispatch` (`crates/runtime/tests/organic_hybrid.rs`):
  many components, no overlaps or hits, every edge routed from its source to its target (reversed link, parallel link and loop
  included), area per node box at most 4.0 (the packed placement; the bound is stated, not a measurement), the same for 1 and 4 threads;
  advisor taken by `auto`, 0 issues, area within 125 % of the default's; a connected sparse ring stays with the stress and
  equals the default; the option is written only when set. Unit tests in `organic/spike.rs`: packing (150 boxes of two sizes,
  40 chains and 30 singles, no overlap, area below 4), the component rule's edges (10 components per 100 children in, 5 out),
  channels 1.5 gaps for a dense component and 1 for a sparse one.

## Caveats

- One run per cell, instructions only; no wall-clock claim; the corpus is the one the rule and the constants are fitted on.
- The `auto` component threshold and the channel factor are fitted on this corpus alone. On other inputs the area and the
  crossings may differ.
- The bend target is not met on d1000 (+8 %) and d2000 (+26 %), and `all` is +0.8 %. Workplace is worse than the default on
  crossings, bends and area under the new rule.
- Pinned areas, continuations and warm starts still use the default path.

## Part 3: port sides by grid direction (branch `organic-ports-398`, stacked on `organic-pack-398`)

Built after the owner's approval (2026-12-19). Code at `organic-ports-398`; the same 76 requests, release build, instructions
retired, one run per cell; full table in `organic-pack-bends-398-20261219/table-ports.txt` (columns default | auto before |
after part 2 | grid sides with channels 1.5 | grid sides with channels 2.0, the built variant).

**What it does.** The constructive placement records the cell (group, row, column) of every child it places. The snapshot carries
them as `organicGrids` (provisional, a map from node id to `[group, row, column]`, omitted when empty; a snapshot without it
loads). The ports of an edge between two cells **of one group** take the sides that face along the grid: top and bottom when
the cells are in the same or the next row and two or more columns apart (a face on each side when the rows differ, both ends
on one face, chosen by the parity of the cells, when they share a row), left and right likewise for the same or the next
column; neighbours in a line, diagonal neighbours and cells far apart in both directions keep `facing_sides`. Where the cells
come from: the area's arrangement (`organic_arrange_inner` reports a fresh constructive placement; a fresh stress picture
removes the cells of its children; a held area, a warm start or a pin keeps what it had). Where they are used: the layout's
port context (set after the placement, so the repair and the routing see them) and every later resolution that has the
snapshot (reroute, finishing, previews, styles). A stress area never gets cells: nothing sets them there (test
`only_children_placed_on_a_grid_carry_cells_and_the_field_is_omitted_otherwise`: the default, the stress under `auto` and the
sparse side of a nested pair have none, and the key is not written). Explicit ports and edge ports keep their sides (the rule
is only in the automatic ports). The per-node orientation of #967 is refused in an organic area ("not laid out in ranks"), so
an oriented block never lies on a grid; the placement also leaves a node with an orientation out of the cells.

| five dense inputs | default | after part 2 | grid sides, channels 1.5 | grid sides, channels 2.0 (built) |
|---|---:|---:|---:|---:|
| works bends | 2,056 | 1,524 | 1,360 | 1,370 |
| all bends | 2,042 | 2,058 | 1,844 | **1,758** |
| d1000 bends | 3,978 | 4,312 | 4,012 | **3,812** |
| d2000 bends | 7,216 | 9,060 | 8,502 | 8,788 (+22 %) |
| d500 bends | 14,970 | 7,840 | 7,398 | 8,358 |
| sum of bends | 30,262 | 24,794 | 23,116 | 24,086 |
| crossings | 344,034 | 163,625 | 178,337 | 177,794 |
| area per node box | 2.9 to 3.8 (12.1 on d500) | 6.3 to 6.7 | 6.3 to 6.7 | 7.4 to 7.9 |

Bends against the default: **four of five inputs are at or below it** (works, all, d1000, d500; with channels 1.5 d1000 was
+0.9 %); **d2000 is not (+22 %)**. 0 overlaps, 0 hits and 0 geometry issues on all five. Channels 1.5 gave 23,116 bends in
sum, 2.0 gives 24,086 and brings d1000 and all below the default; 2.5 and 3.0 did not help (23,778; 23,974; area 9 to 10.7; the
effect of the channel is not monotone). Totals over the 76 requests (instructions e9, g, o, h, crossings, bends): default 365.2
592 162 46,718 348,447 36,220; after part 2 67.4 0 0 0 168,115 30,604; **grid sides with channels 2.0: 67.3, 0, 0, 0, 182,250
crossings, 29,806 bends** (crossings 8 % above part 2, half the default's; bends 2.6 % below part 2 and 18 % below the default's).
The three sparse imports: workplace x38 b276 to x18 b256 (default x3 b254), awards x246 b796 to x232 b726 (default x164 b846),
advisor unchanged; the other 68 requests are identical in geometry in all columns (68 of 76 "same"; the eight imports differ).
The crossings are the price: the grid sides send more routes through the gap rows and columns.

**After the review of the grid sides** (cells keyed per area, a symmetric parity, grid sides ahead of the flow sides, cells
dropped where an arrangement does not hold them exactly, cells carried through the local toggle and patch): the same 76
requests, release build, instructions retired: 67.3 e9, 0 geometry issues, 0 overlaps, 0 hits, **182,338 crossings, 29,828
bends** (before the review fixes 182,250 and 29,806). Seven imports differ by a few bends or crossings (the symmetric parity
changes the face of half the same-row pairs); d2000 is 8,796 bends (+22 % over the default, unchanged in kind), d500 8,338,
d1000 3,822, all 1,760, works 1,380.

**Shapes the review asked for** (tests through `dispatch` in `organic_hybrid.rs`, no overlaps, no hits, every edge routed):
a container inside an area of many components, under `constructive` and `auto`; a path of 150 nodes next to 30 chains and 30
isolated nodes (area bounded; and `a_very_wide_and_a_very_tall_component_are_packed_apart` in `spike.rs` for the packing of
3000 by 60 and 60 by 3000 rectangles); one large sparse component with a tenth of the children isolated.

**One large sparse component with about a tenth isolated children, measured against the stress path** (fast-profile geometry
of four local shapes, 200 to 400 children: a ring with a chord every `c` places plus isolated nodes; `auto` takes all of them
through the many-components rule; D against the default, hits h, crossings x, bends b, area a):

| shape | default (stress) | D |
|---|---|---|
| 180 ring, chord every 10, 20 isolated | h0 x34 b632 a14.5 | h0 x144 b518 a6.2 |
| 180 ring, chord every 5, 20 isolated | h28 x129 b852 a8.1 | h0 x244 b646 a6.2 |
| 360 ring, chord every 10, 40 isolated | h0 x153 b868 a35.2 | h0 x400 b1100 a4.5 |
| 280 ring, chord every 7, 20 isolated | h1 x92 b1030 a11.5 | h0 x313 b884 a4.8 |

Mixed: D wins on hits where the stress leaves some (rows 2 and 4, and the awards input of the corpus, which is this shape: a
component of 163 of 200 children, 29 isolated ones), and on area throughout (2.4 to 8 times smaller); it loses on crossings
where the stress picture is clean (2.6 to 4 times) and on bends in row 3. The shape cannot be told from the density before the
placement (rows 1 and 2 differ only in the chords), and "no component dominates" would also drop awards (121 hits to 0) from
`auto`. **The rule is not tightened**; by the gate order (hits before crossings) D is better in three of the four shapes and
on awards, worse in two clean ones. The alternatives, for the owner: require the largest component to be at most 60 % of the
children (loses the awards fix, keeps the stress on all four shapes), or count only components of two or more children
(advisor 26, workplace 28, awards 5 such components against 161, 95, 34 in all: the awards input would drop out too).

## Checks of part 3

- `cargo fmt --all -- --check` and `cargo check --workspace --locked`: pass. `cargo test --profile fast -p arqlet-layout -p arqlet-runtime`:
  all pass (1,875 tests in the runtime's integration binary, 0 failed); the new tests (`organic_hybrid::` 16, `spike::` 11) also pass
  in the debug profile.
- Default fingerprints: **13 of 13 identical** against `fingerprints-20261218-default-0.19.0.jsonl` (`target/release/bench`,
  `--limit 100 --threads 1,4`); `synthetic-2k` and `layerweave-code` not run. The option off writes no `organicGrids` (test).
- Parity: `ARQLET_PARITY_PROFILE=fast node tools/platform-parity.mjs --node`: **275 of 275 identical** between native, WASM and the
  native Node module (one new case: dense constructive on 4 threads, whose answer carries the cells and the grid sides; the
  other constructive, `auto` and many-component cases carry them too).
- `threads` 1 against 4: identical cells and resolved ports (test `the_grid_sides_are_the_same_for_one_and_four_threads`).
- Acceptance tests through `dispatch` (`organic_hybrid.rs`): cells only on grid-placed children and the key omitted otherwise (default,
  stress under `auto`, the sparse side of a nested pair); the sides follow the cells (vertical, horizontal and kept edges all
  present; 0 hits; 0 issues); snapshot round trip, an older snapshot without the field loads, and a patch that adds a node
  lays the area out again with 121 cells and sides that follow; a declared port keeps its side; an oriented block in an organic
  area is refused.
