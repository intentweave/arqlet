# Several components of an octilinear drawing: the aspect option (#717), 2026-12-16

Machine: Apple M3, macOS 27.2.1, rustc 1.99.0, Node v24.21.0 (machine not idle). Base revision: origin/main `5176f1a3`
plus the change of this branch (`octilinear-components-717`). Build: `--profile fast`, `layout-command` import requests
with `scene: true`; the script is `octilinear-components-717-20261216/measure.py` (`python3 -I measure.py REPO_ROOT`,
`DATASETS=a,b` adds datasets). Provisional; one run each (the drawings are deterministic).

## What was already merged and what this adds

PR #858 (`f3b2568c`) packs the connected groups of an `octilinear` area in shelves, as wide as a 3:2 drawing, each group
only translated (aspect 16 to 1.43 on 12 components). Open in #717: `targetAspect` and the strategy switch on a snapshot.
This change adds the option `octilinearAspect` (provisional; 0 or absent: the built-in 1.5, **the default drawing is
unchanged**; 0.1 to 100). The strategy switch (`relayout` with `strategy`) is **not** done: a snapshot's strategy is a
property of the imported graph, a switch is a second import, and an operation that re-imports with another strategy needs
an owner decision on where it lives (ADR). Criterion 4 therefore stays open.

## Acceptance (through `dispatch`, `crates/runtime/tests/metro_components.rs`)

- 12 components, aspect 4 / 1.5 / 0.5 give widths to heights ordered tall < default < wide; 1.5 is byte-identical to no
  option; the 0.5 drawing has aspect below 1.2; every component is only translated (same relative boxes as alone); no two
  boxes overlap; the same answer for `threads` 1 and 4. All pass (fast profile).
- Default fingerprints against `fingerprints-20261216-default-0.18.0.jsonl` (`bench --limit 100 --threads 1,4`, 13 views):
  **13 of 13 identical** (`synthetic-2k`, `layerweave-code` not run).

## Measured (width / height of all boxes; `limit` = nodes, or 100)

Generated components: `benchmarks/bus_network.py` networks (seed 717 + index), k copies with prefixed ids, strategy
`octilinear`, direction `auto`. "edges" = routed / resolved edges (`bar` networks have no edge routes, the bars are drawn
by the bus lines). Hits: a route segment through a box that is no end of the edge (sampled); crossings: proper crossings
of segments of different routes; bends: direction changes along routes; wrong dir: a route whose ends are swapped.

| input | option | aspect | area | overlaps | edges | wrong dir | line-node hits | crossings | bends |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| bar, 12 components x 2 buses | default (1.5) | 1.11 | 11,685,600 | 0 | 0/0 | 0 | 0 | 0 | 0 |
| | 1.0 | 0.68 | 10,563,840 | 0 | 0/0 | 0 | 0 | 0 | 0 |
| | 1.78 | 1.58 | 10,391,472 | 0 | 0/0 | 0 | 0 | 0 | 0 |
| lines, 12 components x 2 buses | default (1.5) | 1.15 | 17,732,160 | 0 | 119/119 | 0 | 0 | 5 | 6 |
| | 1.0 | 0.80 | 20,563,920 | 0 | 119/119 | 0 | 0 | 5 | 6 |
| | 1.78 | 1.32 | 20,420,280 | 0 | 119/119 | 0 | 0 | 5 | 6 |
| bar, 6 components x 4 buses | default / 1.0 | 0.66 | 12,789,576 | 0 | 0/0 | 0 | 0 | 0 | 0 |
| | 1.78 | 1.28 | 17,547,480 | 0 | 0/0 | 0 | 0 | 0 | 0 |
| lines, 6 components x 4 buses | default, 1.0, 1.78 | 0.88 | 18,714,384 | 0 | 116/116 | 0 | 0 | 33 | 16 |
| *Organic advisor 200* (fixture) | default (1.5) | 1.55 | 5,476,248 | 0 | 40/40 | 0 | 0 | 1 | 10 |
| | 1.0 | 1.05 | 5,741,640 | 0 | 40/40 | 0 | 0 | 1 | 10 |
| | 1.78 | 1.67 | 5,904,432 | 0 | 40/40 | 0 | 0 | 1 | 10 |
| *Phase-width feedback* (fixture) | default (1.5) | 1.03 | 144,142,614 | 1062 | 228/228 | 0 | 1,336 | 2,660 | 1,027 |
| | 1.0 | 1.00 | 144,864,396 | 1097 | 228/228 | 0 | 1,303 | 2,622 | 999 |
| | 1.78 | 1.01 | 146,924,442 | 1052 | 228/228 | 0 | 1,246 | 2,703 | 939 |

Single-group inputs (*Metro map*, *Vehicle metro*, *Petri net*, the fixtures *small*, *congestion trap*, *mixed layouts*,
*petri-net shapes*) are identical for every value of the option, as they must be. `can-bus`, `workflow-dag` and
`org-chart` are refused when forced to `octilinear` (fixed or allowed directions), as before.

## Reading

- The option moves the aspect the right way on every input with several groups small enough to shelve (0.66 to 1.58
  here). It is an aim in lattice cells, not an exact ratio: margins, tallest-first shelves and the widest group change it
  (an aim of 1.0 gave 0.68 and 0.80 on the generated inputs). A group wider than the row sets the row, so a few large
  groups stay as they are (6 components x 4 buses: no change below 1.78).
- The built-in 1.5 gives 1.1 to 1.2 on 12 small components (it counts lattice cells; the boxes are wider than tall), below
  the issue's 16:9 to 4:3 band; a host that wants about 16:9 sets about 2. Whether the default changes is an owner decision
  and is not taken here: the default is unchanged.
- Overlaps, wrong directions and line-node hits are 0 and unchanged by the option on the generated inputs. On the dense
  *Phase-width feedback* fixture the counts differ by a few percent either way (hits 1,336 to 1,246 at 1.78); that is
  not a claim of improvement.
