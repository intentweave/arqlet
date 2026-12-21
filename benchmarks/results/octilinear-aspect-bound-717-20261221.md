# octilinearAspect as a bound the request sets (#717), 2026-12-21

Machine: Apple M3, macOS 27.2.1 (machine loaded), `--profile fast`, base `origin/main` d3674c04 plus this branch (`metro-717`,
change at `0fb430ee`). Script: `octilinear-aspect-bound-717-20261221/measure.py` (`python3 -I measure.py REPO_ROOT`; the
earlier script of #858 with the variants default, 1.0, 4:3, 16:9 and the case *stars 12 x 4 leaves*). One run each, the
drawings are deterministic. Provisional.

Change: with `octilinearAspect` set, the shelf width is searched (at most 65 candidates, from the widest group to one row)
for the drawing whose width to height, boxes included, is nearest (log) to the value; omitted, the built-in 3:2 aim in
lattice cells applies and the drawing is unchanged. Each group is only translated. The strategy switch is the existing
operation `strategy` (no new code; acceptance tests `metro_components::a_strategy_switch_keeps_the_members_and_the_option`,
`strategy_switch::`).

Default fingerprints against `fingerprints-20261218-default-0.19.0.jsonl` (13 views at limit 100, threads 1 and 4):
13 of 13 identical (`layerweave-code`, `synthetic-2k` not run).

Measured (width / height of all boxes; "edges" routed / resolved; hits, crossings, bends as in the 20261216 file):

| input | variant | aspect | area | overlaps | edges | wrong dir | line-node hits | crossings | bends |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| stars 12 x 4 leaves | default | 1.43 | 5048064 | 0 | 48/48 | 0 | 0 | 0 | 0 |
| stars 12 x 4 leaves | aspect 1.0 | 0.78 | 5134248 | 0 | 48/48 | 0 | 0 | 0 | 0 |
| stars 12 x 4 leaves | aspect 1.33 | 1.43 | 5048064 | 0 | 48/48 | 0 | 0 | 0 | 0 |
| stars 12 x 4 leaves | aspect 1.78 | 1.8 | 6332616 | 0 | 48/48 | 0 | 0 | 0 | 0 |
| bus-bar 12 comps x 2 buses | default | 1.11 | 11685600 | 0 | 0/0 | 0 | 0 | 0 | 0 |
| bus-bar 12 comps x 2 buses | aspect 1.0 | 1.04 | 10945512 | 0 | 0/0 | 0 | 0 | 0 | 0 |
| bus-bar 12 comps x 2 buses | aspect 1.33 | 1.58 | 10391472 | 0 | 0/0 | 0 | 0 | 0 | 0 |
| bus-bar 12 comps x 2 buses | aspect 1.78 | 1.76 | 11559744 | 0 | 0/0 | 0 | 0 | 0 | 0 |
| bus-bar 6 comps x 4 buses | default | 0.66 | 12789576 | 0 | 0/0 | 0 | 0 | 0 | 0 |
| bus-bar 6 comps x 4 buses | aspect 1.0 | 1.22 | 16703424 | 0 | 0/0 | 0 | 0 | 0 | 0 |
| bus-bar 6 comps x 4 buses | aspect 1.33 | 1.28 | 17547480 | 0 | 0/0 | 0 | 0 | 0 | 0 |
| bus-bar 6 comps x 4 buses | aspect 1.78 | 1.72 | 15681528 | 0 | 0/0 | 0 | 0 | 0 | 0 |
| bus-lines 12 comps x 2 buses | default | 1.15 | 17732160 | 0 | 119/119 | 0 | 0 | 5 | 6 |
| bus-lines 12 comps x 2 buses | aspect 1.0 | 0.88 | 20743128 | 0 | 119/119 | 0 | 0 | 5 | 6 |
| bus-lines 12 comps x 2 buses | aspect 1.33 | 1.32 | 20420280 | 0 | 119/119 | 0 | 0 | 5 | 6 |
| bus-lines 12 comps x 2 buses | aspect 1.78 | 1.63 | 19635048 | 0 | 119/119 | 0 | 0 | 5 | 6 |
| bus-lines 6 comps x 4 buses | default | 0.88 | 18714384 | 0 | 116/116 | 0 | 0 | 33 | 16 |
| bus-lines 6 comps x 4 buses | aspect 1.0 | 0.88 | 18714384 | 0 | 116/116 | 0 | 0 | 33 | 16 |
| bus-lines 6 comps x 4 buses | aspect 1.33 | 1.34 | 25789680 | 0 | 116/116 | 0 | 0 | 33 | 16 |
| bus-lines 6 comps x 4 buses | aspect 1.78 | 2.1 | 19122048 | 0 | 116/116 | 0 | 0 | 33 | 16 |
| metro-map (octilinear) | default | 1.09 | 2201256 | 0 | 21/21 | 0 | 0 | 2 | 24 |
| metro-map (octilinear) | aspect 1.0 | 1.09 | 2201256 | 0 | 21/21 | 0 | 0 | 2 | 24 |
| metro-map (octilinear) | aspect 1.33 | 1.09 | 2201256 | 0 | 21/21 | 0 | 0 | 2 | 24 |
| metro-map (octilinear) | aspect 1.78 | 1.09 | 2201256 | 0 | 21/21 | 0 | 0 | 2 | 24 |
| vehicle-metro (octilinear) | default | 1.63 | 4435200 | 0 | 24/24 | 0 | 0 | 0 | 0 |
| vehicle-metro (octilinear) | aspect 1.0 | 1.63 | 4435200 | 0 | 24/24 | 0 | 0 | 0 | 0 |
| vehicle-metro (octilinear) | aspect 1.33 | 1.63 | 4435200 | 0 | 24/24 | 0 | 0 | 0 | 0 |
| vehicle-metro (octilinear) | aspect 1.78 | 1.63 | 4435200 | 0 | 24/24 | 0 | 0 | 0 | 0 |

Fixtures of `examples/fixtures` (single groups or small) are not repeated here; single-group inputs (*Metro map*, *Vehicle
metro*) are identical for every value, as they must be. `can-bus` is refused under `octilinear` (fixed directions), as before.

## Reading

- Whole shelves give discrete aspects: 12 equal stars reach 0.78, 1.43, 1.80, 3.40 and nothing between, so a request takes
  the nearest (1.0 gives 0.78; 4:3 gives 1.43; 16:9 gives 1.80). The bound holds to what the groups allow: a few large groups
  (6 buses x 4 comps, `bar`) or one wide group leave no choice, and the aspect can miss (1.78 gave 2.1 on 6 x 4 lines).
- The default (no option) is already 1.43 on 12 stars (inside 4:3 to 16:9) and 1.1 on 12 small bus networks (below it); a
  host that wants 16:9 sets 1.78. Whether the default drawing changes is an owner decision; not taken here.
- Overlaps, wrong directions and line-node hits are 0 everywhere; crossings and bends do not depend on the option on these
  inputs (components only move).
