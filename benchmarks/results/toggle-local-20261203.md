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
