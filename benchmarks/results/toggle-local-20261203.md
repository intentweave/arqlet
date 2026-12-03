# Toggle in a large layered view: `localToggle` (2026-12-03)

Apple M3 (8 cores), Darwin 25.0.0, rustc 1.99.0, release build, revision 45e5db5 plus the `localToggle` work (branch
`local-toggle`). The machine was loaded by other agents (load 7 to 35 during the runs, see
`toggle-local-20261203.jsonl.load`); every figure is the minimum of 5 repetitions. Rows: `toggle-local-20261203.jsonl`
(`mode` off = before, on = after). Commands:

    cargo build --release -p arqlet-runtime --example toggle_baseline
    target/release/examples/toggle_baseline N 5 '{}'                      # before
    target/release/examples/toggle_baseline N 5 '{"localToggle":true}'    # after     (N = 3000, 12000)

Graph: package > dir (5) > file (5) > symbol (8), 231 nodes per package, 1.5 edges per leaf (70 % in a file, 15 % in a
package, 15 % across), generated as in `border_contract.rs` (2 772 and 11 781 nodes). Imported fully collapsed
(`levelOfDetail: {depth: 0}`, edges lifted, as the playground's "level of detail: all"). Cases: `expand-top` p0 from the
collapsed state; `expand-deep` p1d1f1 with p1 and p1d1 open; `collapse-*` the same containers closed again;
`expand-top-second` p2 with p1 and p1d1 open. "After" runs are a chain of toggles on each other's results, "before" lays the
toggled view out from scratch.

## Today's toggle (step 1)

`toggle_container` -> `relayout_collapsed` projects the view and, **without a node budget, lays the whole view out again**
(`compute(&graph, None, ...)`): no local edit, and no `fixedBlocks` (that is for graph patches and needs `stableOrder`). Only a
`visibleNodeBudget` made an expand local, and toggle-layout-20261112.md removed that for groups and communities. A collapse is
always a full layout. At 11 781 nodes (51 visible boxes, about 1 050 lifted routes) the phases of an expand of p0 are: placement
192 ms, port resolution 24, routing 213 (abstract plan 61, channel growth 56, construction 81), total 438 ms. At 2 772 nodes:
placement 3.4, ports 0.3, routing 3.6, total 7.8 ms. The cost follows the lifted edges between the visible boxes (the root area),
not the size of the opened container. In a lifted view every edge joins two siblings, so an area is self-contained and the opened
container needs no ports at its border (outer edges end at its frame).

## Result

| nodes | case | before ms | after ms | factor | crossings before / after | bends before / after | area before / after (x1e6) | line-node hits |
|---|---|---|---|---|---|---|---|---|
| 2772 | expand-top | 7.8 | 1.2 | 6.5x | 160 / 167 | 226 / 230 | 2.6 / 3.4 | 0 / 0 |
| 2772 | expand-deep | 8.7 | 1.3 | 6.7x | 168 / 181 | 244 / 250 | 4.4 / 7.2 | 0 / 0 |
| 2772 | collapse-top | 6.7 | 0.7 | 9.6x | 167 / 167 | 212 / 212 | 1.7 / 3.4 | 0 / 0 |
| 2772 | collapse-deep | 7.9 | 0.8 | 9.9x | 168 / 181 | 232 / 240 | 2.9 / 7.2 | 0 / 0 |
| 2772 | expand-top-second | 8.8 | 1.3 | 6.8x | 169 / 182 | 248 / 256 | 4.2 / 7.0 | 0 / 0 |
| 11781 | expand-top | 438.0 | 17.9 | 24.5x | 75478 / 75478 | 3938 / 3936 | 218.1 / 225.7 | 0 / 0 |
| 11781 | expand-deep | 452.7 | 21.7 | 20.9x | 75480 / 75480 | 3942 / 3948 | 228.1 / 244.3 | 0 / 0 |
| 11781 | collapse-top | 450.5 | 13.4 | 33.6x | 75478 / 75478 | 3916 / 3916 | 196.5 / 225.7 | 0 / 0 |
| 11781 | collapse-deep | 449.4 | 13.2 | 34.0x | 75479 / 75479 | 3934 / 3938 | 224.0 / 244.3 | 0 / 0 |
| 11781 | expand-top-second | 448.9 | 26.9 | 16.7x | 75480 / 77147 | 3956 / 3952 | 240.7 / 259.1 | 0 / 0 |

The area of "after" is path dependent: a collapse leaves the room of the container, and the next expand pushes by its full
growth (the room is not re-used). Crossings and bends: at 11 781 nodes equal within 0.2 %, except `expand-top-second`, where
47 routes were repaired (+2.2 % crossings); at 2 772 nodes up to +8 % crossings (13 of 168) and +3 % bends. No line-node hits and
no geometry issues in any row. The expected extra bends at borders did not show: ports of boxes that keep their size are the
earlier ports, and a route is only re-attached at its end (one jog).

Phases after, 11 781 nodes: placement 0.1 to 0.5 ms, ports 1.1 to 1.2, routing 5 to 10 (carry 2 to 5, construction of the new
inside, repair), the rest (snapshot, projection, finalization) 8 to 10 ms. At 2 772 nodes 0.7 to 1.3 ms in all, of which about
0.5 ms is fixed cost (view projection, `GraphIndex`, scene decoration), which is why 3k reaches 6.5 to 10x and not more.

Payload (`snapshotBytes`, JSON of the whole snapshot): equal within 1 % before and after (4.3 MB at 11 781 nodes). Re-expanding
with the inner drawing of the earlier revision was not built.

## Closing up on collapse (follow-up, same day)

`push_grown` under `localToggle` now closes up after a collapse: a child that got no larger moves the boxes right of and below
it back by its change (the inverse of the push), when that overlaps no box of the area (`any_overlap`, sorted along x); else it
leaves its room. A child that grew in one direction and shrank in the other pushes by its growth only. The area follows its
content (it may shrink). The carry map folds where a box closed up; a route with a bend in a fold is built again, not carried.
Rows: `toggle-local-closeup-20261203.jsonl` (same command as above, minimum of 5, load 6 to 10), cycles
`toggle-local-cycles-3000-20261203.jsonl` and `...-12000-...` (`toggle_baseline N 10 '{"localToggle":true}' cycles`: p0 open,
p0d0 open, p0d0 closed, p0 closed, ten times on one drawing).

| nodes | case | before ms | after ms | factor | crossings before / after | bends before / after | area before / after (x1e6) | line-node hits |
|---|---|---|---|---|---|---|---|---|
| 2772 | expand-top | 7.4 | 1.1 | 6.7x | 160 / 167 | 226 / 230 | 2.6 / 3.4 | 0 / 0 |
| 2772 | expand-deep | 8.0 | 1.3 | 6.2x | 168 / 181 | 244 / 250 | 4.4 / 7.2 | 0 / 0 |
| 2772 | collapse-top | 6.4 | 0.7 | 9.1x | 167 / 167 | 212 / 212 | 1.7 / 1.7 | 0 / 0 |
| 2772 | collapse-deep | 7.6 | 0.9 | 8.4x | 168 / 181 | 232 / 240 | 2.9 / 4.8 | 0 / 0 |
| 2772 | expand-top-second | 8.5 | 1.3 | 6.5x | 169 / 182 | 248 / 256 | 4.2 / 7.0 | 0 / 0 |
| 11781 | expand-top | 448.5 | 17.6 | 25.5x | 75478 / 75478 | 3938 / 3936 | 218.1 / 225.7 | 0 / 0 |
| 11781 | expand-deep | 462.5 | 21.3 | 21.7x | 75480 / 75480 | 3942 / 3948 | 228.1 / 244.3 | 0 / 0 |
| 11781 | collapse-top | 447.1 | 13.1 | 34.1x | 75478 / 75478 | 3916 / 3916 | 196.5 / 196.5 | 0 / 0 |
| 11781 | collapse-deep | 456.3 | 20.6 | 22.2x | 75479 / 75479 | 3934 / 3938 | 224.0 / 231.8 | 0 / 0 |
| 11781 | expand-top-second | 462.1 | 26.3 | 17.6x | 75480 / 77147 | 3956 / 3952 | 240.7 / 259.1 | 0 / 0 |

Collapse of the top container now gives exactly the area of the full layout (3k: 1.7 against 3.4 million before the close-up; 12k:
196.5 against 225.7). The deeper rows stay above the full layout (3k 4.8 against 2.9; 12k 231.8 against 224.0) because the
expands before them pushed by the full growth of a box that had shrunk in one direction (the open containers are not laid
out again). Times are not changed by the close-up (collapse 0.7 to 0.9 ms at 2 772, 13 to 21 ms at 11 781).

Ten cycles (4 toggles each), all toggles local: the drawing after every cycle is box for box the drawing before the first
(0 of 12 / 0 of 51 boxes moved from the start), area constant (1 670 166 at 2 772; 196 481 988 at 11 781), crossings 167 and
75 478, bends 212 and 3 916, 0 line-node hits, 0 geometry issues; time per cycle 3.4 to 4.8 ms (2 772) and 59.5 to 61.6 ms (11 781).
Before the close-up one collapse already left 2.0 (3k) and 1.15 (12k) times the area (rows above of the first run); cycles
were not run on that version, so its drift over ten cycles is not measured.

## Fix after the review of PR 421 (ports off the border)

Fuzzing found toggles after which a port lay far outside its box (a lane of a container's border node, plan geometry that a
push moved with the boxes but not with the container's size). Fix: a toggle no longer takes lanes for the ports of containers
(the order is the plan's keys, the ports are spread along the side), and `complete` declines when a route end is not on the
border of its box on its port's side or the route does not leave the box there. Fuzz (`review421/fuzz.py` over random
three-level graphs, 10 toggles each, `levelOfDetail` depth 0): 3 090 and 3 570 toggles, 99.6 % and 99.8 % local, 0 hits
(ports off the border, slanted routes, routes through boxes, overlaps, children outside their parent). Re-measurement at 11 781
nodes (min of 5, load 8 with two other jobs running): expand-top 24.5 ms, collapse-top 17.4, expand-deep 29.7, collapse-deep
28.8, expand-top-second 34.3, all local; crossings and bends as in the tables above (75 478 / 3 936 for expand-top).
