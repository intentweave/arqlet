# `localToggle` as the default for expand/collapse, and an automatic lifting rule (2026-12-04)

Apple M3 (8 cores), Darwin 25.0.0, rustc 1.99.0, release build, base revision 7750115 (main) plus the changes of branch
`local-toggle-default` (the decline harness of branch `toggle-declines`, the `liftEdges: "auto"` rule, the shared-line gate G4 in
`crates/layout/src/local_toggle.rs`). The machine was shared with other agents: load 6 to 8 at the start of the first run and
18 at the end of the second (`local-toggle-default-20261204.jsonl.load`, `...-before-g4.jsonl.load`), so every time is a single
measurement (not a minimum) and absolute milliseconds are noisy; ratios between a toggle and its fresh layout of the same state
were taken back to back.

Rows: `local-toggle-default-20261204.jsonl` (with gate G4; the `today` rows are copied from the first run, the code path of `today`
did not change), `local-toggle-default-20261204-before-g4.jsonl` (first run, without G4), and
`local-toggle-default-20261204-shared-segments.jsonl` (the four-view diagnosis of G4, made with the build before the gate). Driver
`crates/runtime/examples/toggle_default.rs`:

    cargo build --release -p arqlet-runtime --example toggle_default
    target/release/examples/toggle_default NAME GRAPH.json|synthetic:N VARIANT MAX CONFIG     # one line per toggle

## What was measured

Views: 13 of the 15 fingerprint views (petri-net and state-tcp have no container), plus the synthetic package > dir > file > symbol
graph at 2 772 (3k), 11 781 (12k) and 23 793 (24k) nodes (`synthetic:N` of the driver). All start with `levelOfDetail` (the
playground's "Level of detail: all" is depth 0). Scenarios: `collapsed` (depth 0, so a sampled container is opened with all others
closed, then closed again), `open1` (top level open), `open-all` (everything open). Per view the sample is every k-th container by
id (at most 100 for the small views, 30 for layerweave-code, synthetic-2k and 3k, 10 and 6 for 12k, 6 and 4 for 24k open-all); each
container is toggled twice in a chain, once with the configuration and once as a fresh layout of the same view state (the same
options without `localToggle`). The toggle counts as local when the diagnostic is `Local toggle:`.

Configurations: (a) `today` (nothing set; edges lifted because the view starts abstract), (b) `lift` (`localToggle: true`,
`liftEdges: true`), (c) `auto:T` (`localToggle: true`, `liftEdges: "auto"`, `liftEdgesFrom: T`) with T = 50, 1000 and 3000
(3000 only in the first run). Edges between non-siblings per view (the quantity the rule counts): 0 to 125 in the 11 small
views, layerweave-code 2 713, synthetic-3k 1 044, synthetic-2k 4 590, 12k 4 505, 24k 9 110. So T = 50 lifts org-chart (82) and
workflow-dag (125) and every larger view, T = 1000 additionally keeps 3k, layerweave-code, 2k, 12k and 24k lifted and draws all
small views with individual edges, T = 3000 would draw layerweave-code and synthetic-3k with individual edges.

Quality gates (set before the run, derived from CLAUDE.md "valid geometry, complete edges in logical direction, 0 line-node hits,
crossings and bends against the fresh layout"): G1 line-node hits above the fresh layout; G2 geometry issues above it; G3 an edge
without a route or a route whose ends are not at its source and target; G4 hard violations of the published metric
(`hard_violations`: overlaps, hits, container traversals, shared line segments) above the fresh layout; G5 crossings and bends over
all local toggles of a class not above 1.05 of the fresh layout (bends before length, so no trade of bends for anything).

## Verdict

**The gate fails; the default is not switched.**

- G1, G2, G3 hold everywhere (0 violations in all runs). Every import with the options is valid (the import quality tables below are
  identical for `today` and `lift`; the ER diagram's 11 wrong-direction ends and 8 hard violations are in `today` too).
- **G4 fails in the first run: 232 of 664 local toggles of the small views, 261 of 498 of the medium views and 55 of 78 of the
  large views left two or three route pairs sharing a line segment of 340 to 950 units that the fresh layout does not have**
  (`-shared-segments.jsonl`: the only hard component that differs is `sharedLinePairs`). Earlier results (toggle-declines,
  toggle-local) counted line-node hits and geometry issues only and so did not see it: the carried routes and the new routes are not
  given tracks together.
- A gate for it (declines when the route pairs sharing a line grow against the drawing before) is in this branch as the provisional option `localToggleStrict` (off by default: the tests of ADR 0037 require 99.5 % local in the fuzz walk, and the gate takes that away; the driver measured with it on, `loose-` in front of a configuration is the run without it, rows of the first run say `lift` and `auto:T` for what the driver now calls `loose-lift` and `loose-auto:T`). With it G4 holds
  to 3 of 511 (small), 17 of 285 (medium) and 0 of 35 (large) toggles (the remainder compare with the fresh layout, which can have
  fewer shared lines than the drawing before), but **the local share drops to 72 to 76 % (small), 50 to 61 % (medium) and 34 to
  55 % (large), and at 12k and 24k the median toggle is no longer faster than the full layout** (586 against 434 ms collapsed, 746
  against 535 ms open1; the declined toggles pay for the local attempt and for the metric of the check, on a machine at load 18).
  The speed of the first run (24x at 12k/24k collapsed, 11x open1, 3.3x open-all) was with overlapping routes.
- G5 fails on small views even with G4: bends of local results over the fresh layout 1.11 (all lifted small views), single views
  worse (cloud-architecture 1 676 against 952 bends and 58 crossings against 0, bpmn-pools 182 against 80, deployment-cluster 730
  against 528). In views whose full layout takes 0.4 to 1.5 ms (the small views) the local toggle gains 0.2 to 1 ms.
  For the medium and large classes G5 holds (crossings 0.98 to 1.00, bends 1.00).

## The lifting rule

`liftEdges: "auto"` (provisional, implemented, not the default): at import the number of edges whose ends have different parents in
the source graph is compared with `liftEdgesFrom` (default `DEFAULT_LIFT_EDGES_FROM` = 1000); at or above it the edges are lifted,
below they are drawn individually; the snapshot's options store the resolved `true` or `false`, so every later operation of the
view uses the same answer. It depends on the graph and the options only (no viewport, no zoom), is deterministic, and `true` and
`false` keep their meaning. Measured thresholds:

| T | views drawn with individual edges | local share of the toggles (collapsed, small / medium) | what it costs |
|---|---|---|---|
| 50 | 9 of the 11 small views | 31 % / 58 % | small views as individual edges: 7 to 95 crossings in the open views (import table below), a toggle is a full layout of 1 to 5 ms |
| 1000 | all 11 small views | 11 % / 58 % | as 50, plus nothing lost in the medium and large views |
| 3000 | the small views and layerweave-code, synthetic-3k | 14 % / 38 % (first run) | layerweave-code and 3k lose the local toggle: 163 ms median against 4 ms (open1, medium) |

Recommendation: T = 1000 (it keeps every view above 1 000 edges between non-siblings lifted and local, and costs nothing where a
full layout is cheap). 3000 is rejected by the measurement. Because the lifted view is also what draws without millions of
crossings (lift-edges-20261118.md), the rule applies the other way round, to few edges, where the drawing is small anyway.
The resolved value does not follow later growth of the graph by patches (stated in the ADR).

A limit of the measurement: a view that starts abstract is lifted today without a rule, so for the customer's use (collapsed,
levelOfDetail) `lift` and `auto:1000` are the same for every graph above 1 000 non-sibling edges; the 15 import fingerprints do not
change under any of the options measured here (the imports of `today` and `lift` are identical in the import table).

## Tables with gate G4 (this branch)

#### Per scenario, configuration and view class

Time columns are medians of single measurements per toggle (ms); `fresh` is the full layout of the same view state with the same lifting; `local` is the share of toggles that ran `Local toggle:`; `x` is the median of fresh/time per toggle. Quality columns compare the toggle result with the fresh layout of that state: ratio of crossings and of bends as median / 95th percentile / maximum over the toggles that ran locally (declined toggles are the full layout and equal it by construction).

| scenario | class | config | toggles | local | median ms | median fresh ms | x | crossings on/fresh med / p95 / max | bends on/fresh med / p95 / max |
|---|---|---|---|---|---|---|---|---|---|
| collapsed | small (<=104 nodes) | today | 234 | 0.0 % | 0.49 | 0.47 | 0.9 | - / - / - | - / - / - |
| collapsed | small (<=104 nodes) | lift | 234 | 70.5 % | 0.32 | 0.49 | 1.8 | 1.000 / inf / inf | 1.125 / 2.375 / inf |
| collapsed | small (<=104 nodes) | auto:50 | 234 | 31.2 % | 0.63 | 0.48 | 0.8 | 1.000 / 1.000 / 1.000 | 1.100 / 3.000 / inf |
| collapsed | small (<=104 nodes) | auto:1000 | 234 | 11.1 % | 0.80 | 0.57 | 0.8 | 1.000 / inf / inf | 1.464 / inf / inf |
| collapsed | medium (2k-3k) | today | 168 | 0.0 % | 8.72 | 8.76 | 1.0 | - / - / - | - / - / - |
| collapsed | medium (2k-3k) | lift | 168 | 57.7 % | 3.41 | 7.42 | 2.6 | 1.000 / 1.125 / 1.286 | 1.009 / 1.053 / 1.115 |
| collapsed | medium (2k-3k) | auto:50 | 168 | 57.7 % | 3.30 | 7.38 | 2.7 | 1.000 / 1.125 / 1.286 | 1.009 / 1.053 / 1.115 |
| collapsed | medium (2k-3k) | auto:1000 | 168 | 57.7 % | 3.29 | 7.33 | 2.6 | 1.000 / 1.125 / 1.286 | 1.009 / 1.053 / 1.115 |
| collapsed | large (12k, 24k) | today | 32 | 0.0 % | 568.87 | 572.60 | 1.0 | - / - / - | - / - / - |
| collapsed | large (12k, 24k) | lift | 32 | 40.6 % | 586.16 | 434.08 | 0.8 | 1.000 / 1.000 / 1.000 | 1.000 / 1.002 / 1.002 |
| open1 | small (<=104 nodes) | today | 234 | 0.0 % | 1.02 | 0.96 | 0.9 | - / - / - | - / - / - |
| open1 | small (<=104 nodes) | lift | 234 | 75.6 % | 0.51 | 0.99 | 2.0 | 1.000 / inf / inf | 1.050 / inf / inf |
| open1 | small (<=104 nodes) | auto:50 | 234 | 32.1 % | 1.40 | 1.14 | 0.9 | 1.000 / 1.000 / 1.000 | 1.000 / 1.182 / 2.000 |
| open1 | small (<=104 nodes) | auto:1000 | 234 | 7.3 % | 1.96 | 1.59 | 0.9 | 1.000 / 1.000 / 1.000 | 1.000 / 2.000 / 2.000 |
| open1 | medium (2k-3k) | today | 168 | 0.0 % | 19.45 | 19.24 | 1.0 | - / - / - | - / - / - |
| open1 | medium (2k-3k) | lift | 168 | 50.6 % | 13.56 | 15.52 | 2.0 | 1.000 / 1.017 / 1.071 | 1.002 / 1.025 / 1.046 |
| open1 | medium (2k-3k) | auto:50 | 168 | 50.6 % | 13.11 | 15.56 | 2.0 | 1.000 / 1.017 / 1.071 | 1.002 / 1.025 / 1.046 |
| open1 | medium (2k-3k) | auto:1000 | 168 | 50.6 % | 13.22 | 15.54 | 2.0 | 1.000 / 1.017 / 1.071 | 1.002 / 1.025 / 1.046 |
| open1 | large (12k, 24k) | today | 32 | 0.0 % | 731.89 | 731.89 | 1.0 | - / - / - | - / - / - |
| open1 | large (12k, 24k) | lift | 32 | 34.4 % | 746.30 | 534.67 | 0.7 | 1.000 / 1.001 / 1.001 | 1.000 / 1.004 / 1.004 |
| open-all | small (<=104 nodes) | today | 234 | 0.0 % | 1.91 | 1.90 | 1.0 | - / - / - | - / - / - |
| open-all | small (<=104 nodes) | lift | 234 | 72.2 % | 0.93 | 1.73 | 1.9 | 1.000 / 1.000 / inf | 1.062 / 1.500 / inf |
| open-all | small (<=104 nodes) | auto:50 | 234 | 29.9 % | 2.96 | 2.81 | 0.9 | 1.000 / 1.000 / inf | 1.000 / 1.182 / 2.000 |
| open-all | small (<=104 nodes) | auto:1000 | 234 | 7.3 % | 4.53 | 4.11 | 0.9 | 1.000 / 1.000 / 1.000 | 1.000 / 2.000 / 2.000 |
| open-all | medium (2k-3k) | today | 168 | 0.0 % | 382.40 | 380.19 | 1.0 | - / - / - | - / - / - |
| open-all | medium (2k-3k) | lift | 168 | 61.3 % | 316.26 | 308.22 | 1.2 | 0.987 / 1.021 / 1.094 | 1.000 / 1.014 / 1.032 |
| open-all | medium (2k-3k) | auto:50 | 168 | 61.3 % | 319.46 | 310.12 | 1.2 | 0.987 / 1.021 / 1.094 | 1.000 / 1.014 / 1.032 |
| open-all | medium (2k-3k) | auto:1000 | 168 | 61.3 % | 316.17 | 309.32 | 1.2 | 0.987 / 1.021 / 1.094 | 1.000 / 1.014 / 1.032 |
| open-all | large (12k, 24k) | today | 20 | 0.0 % | 4136.98 | 4117.24 | 1.0 | - / - / - | - / - / - |
| open-all | large (12k, 24k) | lift | 20 | 55.0 % | 3094.76 | 2968.01 | 0.9 | 1.000 / 1.001 / 1.001 | 1.000 / 1.011 / 1.011 |

#### Gates over the local toggles (count of toggles that break the gate, of those that ran locally)

G1 line-node hits above the fresh layout; G2 geometry issues above the fresh layout; G3 an edge without a route, or a route whose ends are not at its source and target (more than the fresh layout); G4 hard violations (overlaps, hits, container traversals, shared segments) above the fresh layout; G5a crossings sum over fresh sum; G5b bends sum over fresh sum.

| config | class | local toggles | G1 | G2 | G3 | G4 | G5a crossings sum ratio | G5b bends sum ratio |
|---|---|---|---|---|---|---|---|---|
| lift | small (<=104 nodes) | 511 | 0 | 0 | 0 | 3 | 1.132 | 1.112 |
| lift | medium (2k-3k) | 285 | 0 | 0 | 0 | 17 | 0.978 | 1.001 |
| lift | large (12k, 24k) | 35 | 0 | 0 | 0 | 0 | 1.000 | 1.001 |
| auto:50 | small (<=104 nodes) | 218 | 0 | 0 | 0 | 3 | inf | 1.037 |
| auto:50 | medium (2k-3k) | 285 | 0 | 0 | 0 | 17 | 0.978 | 1.001 |
| auto:1000 | small (<=104 nodes) | 60 | 0 | 0 | 0 | 0 | inf | 1.113 |
| auto:1000 | medium (2k-3k) | 285 | 0 | 0 | 0 | 17 | 0.978 | 1.001 |

#### Declines by reason (all toggles)

| config | variant | declined | by reason |
|---|---|---|---|
| today | collapsed | 434 of 434 | : 434 |
| today | open1 | 434 of 434 | : 434 |
| today | open-all | 422 of 422 | : 422 |
| lift | collapsed | 159 of 434 | route pairs share a line (gate): 135; other: 22; a new route runs through a box of its area (gate): 2 |
| lift | open1 | 161 of 434 | route pairs share a line (gate): 156; more than a quarter of the routes repaired: 2; a new route runs through a box of its area (gate): 2; more geometry issues than before (gate): 1 |
| lift | open-all | 139 of 422 | route pairs share a line (gate): 114; a new route runs through a box of its area (gate): 20; more geometry issues than before (gate): 2; more than a quarter of the routes repaired: 2; other: 1 |
| auto:50 | collapsed | 232 of 402 | an edge between containers: 108; route pairs share a line (gate): 100; other: 22; a new route runs through a box of its area (gate): 2 |
| auto:50 | open1 | 242 of 402 | an edge between containers: 124; route pairs share a line (gate): 115; more than a quarter of the routes repaired: 2; more geometry issues than before (gate): 1 |
| auto:50 | open-all | 229 of 402 | an edge between containers: 124; route pairs share a line (gate): 90; a new route runs through a box of its area (gate): 11; more geometry issues than before (gate): 2; more than a quarter of the routes repaired: 2 |
| auto:1000 | collapsed | 279 of 402 | an edge between containers: 178; route pairs share a line (gate): 77; other: 22; a new route runs through a box of its area (gate): 2 |
| auto:1000 | open1 | 300 of 402 | an edge between containers: 206; route pairs share a line (gate): 92; more than a quarter of the routes repaired: 2 |
| auto:1000 | open-all | 282 of 402 | an edge between containers: 206; route pairs share a line (gate): 63; a new route runs through a box of its area (gate): 11; more than a quarter of the routes repaired: 2 |

#### Import (initial layout with the options of the configuration)

| view | nodes | non-sibling edges | config | lifted | import ms | crossings | bends | hits | hard | geometry issues | missing / wrong direction |
|---|---|---|---|---|---|---|---|---|---|---|---|
| activity-order | 31 | 20 | today | True | 0.76 | 0 | 4 | 0 | 0 | 0 | 0 / 0 |
| activity-order | 31 | 20 | lift | True | 0.75 | 0 | 4 | 0 | 0 | 0 | 0 / 0 |
| activity-order | 31 | 20 | auto:50 | False | 0.67 | 0 | 4 | 0 | 0 | 0 | 0 / 0 |
| activity-order | 31 | 20 | auto:1000 | False | 0.73 | 0 | 4 | 0 | 0 | 0 | 0 / 0 |
| arqlet-pipeline | 32 | 13 | today | True | 1.1 | 0 | 12 | 0 | 0 | 0 | 0 / 0 |
| arqlet-pipeline | 32 | 13 | lift | True | 1.09 | 0 | 12 | 0 | 0 | 0 | 0 / 0 |
| arqlet-pipeline | 32 | 13 | auto:50 | False | 0.95 | 0 | 12 | 0 | 0 | 0 | 0 / 0 |
| arqlet-pipeline | 32 | 13 | auto:1000 | False | 1.03 | 0 | 12 | 0 | 0 | 0 | 0 / 0 |
| bpmn-pools | 26 | 8 | today | True | 1.01 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |
| bpmn-pools | 26 | 8 | lift | True | 0.62 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |
| bpmn-pools | 26 | 8 | auto:50 | False | 0.56 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |
| bpmn-pools | 26 | 8 | auto:1000 | False | 0.58 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |
| cloud-architecture | 34 | 24 | today | True | 0.66 | 0 | 2 | 0 | 0 | 0 | 0 / 0 |
| cloud-architecture | 34 | 24 | lift | True | 2.44 | 0 | 2 | 0 | 0 | 0 | 0 / 0 |
| cloud-architecture | 34 | 24 | auto:50 | False | 0.66 | 0 | 2 | 0 | 0 | 0 | 0 / 0 |
| cloud-architecture | 34 | 24 | auto:1000 | False | 0.68 | 0 | 2 | 0 | 0 | 0 | 0 / 0 |
| deployment-cluster | 33 | 49 | today | True | 0.84 | 0 | 4 | 0 | 0 | 0 | 0 / 0 |
| deployment-cluster | 33 | 49 | lift | True | 1.02 | 0 | 4 | 0 | 0 | 0 | 0 / 0 |
| deployment-cluster | 33 | 49 | auto:50 | False | 0.7 | 0 | 4 | 0 | 0 | 0 | 0 / 0 |
| deployment-cluster | 33 | 49 | auto:1000 | False | 0.77 | 0 | 4 | 0 | 0 | 0 | 0 / 0 |
| er-diagram | 44 | 0 | today | True | 1.38 | 3 | 17 | 0 | 8 | 0 | 0 / 11 |
| er-diagram | 44 | 0 | lift | True | 1.09 | 3 | 17 | 0 | 8 | 0 | 0 / 11 |
| er-diagram | 44 | 0 | auto:50 | False | 1.03 | 3 | 17 | 0 | 8 | 0 | 0 / 11 |
| er-diagram | 44 | 0 | auto:1000 | False | 1.12 | 3 | 17 | 0 | 8 | 0 | 0 / 11 |
| layerweave-code | 2263 | 2713 | today | True | 21.77 | 246 | 212 | 0 | 0 | 0 | 0 / 0 |
| layerweave-code | 2263 | 2713 | lift | True | 16.98 | 246 | 212 | 0 | 0 | 0 | 0 / 0 |
| layerweave-code | 2263 | 2713 | auto:50 | True | 16.87 | 246 | 212 | 0 | 0 | 0 | 0 / 0 |
| layerweave-code | 2263 | 2713 | auto:1000 | True | 17.41 | 246 | 212 | 0 | 0 | 0 | 0 / 0 |
| network-vlan | 37 | 21 | today | True | 0.65 | 0 | 2 | 0 | 0 | 0 | 0 / 0 |
| network-vlan | 37 | 21 | lift | True | 0.6 | 0 | 2 | 0 | 0 | 0 | 0 / 0 |
| network-vlan | 37 | 21 | auto:50 | False | 0.56 | 0 | 2 | 0 | 0 | 0 | 0 / 0 |
| network-vlan | 37 | 21 | auto:1000 | False | 0.58 | 0 | 2 | 0 | 0 | 0 | 0 / 0 |
| org-chart | 104 | 82 | today | True | 1.09 | 0 | 14 | 0 | 0 | 0 | 0 / 0 |
| org-chart | 104 | 82 | lift | True | 1.12 | 0 | 14 | 0 | 0 | 0 | 0 / 0 |
| org-chart | 104 | 82 | auto:50 | True | 1.01 | 0 | 14 | 0 | 0 | 0 | 0 / 0 |
| org-chart | 104 | 82 | auto:1000 | False | 1.02 | 0 | 14 | 0 | 0 | 0 | 0 / 0 |
| state-order | 11 | 1 | today | True | 1.08 | 0 | 12 | 0 | 0 | 0 | 0 / 0 |
| state-order | 11 | 1 | lift | True | 0.99 | 0 | 12 | 0 | 0 | 0 | 0 / 0 |
| state-order | 11 | 1 | auto:50 | False | 0.91 | 0 | 12 | 0 | 0 | 0 | 0 / 0 |
| state-order | 11 | 1 | auto:1000 | False | 0.95 | 0 | 12 | 0 | 0 | 0 | 0 / 0 |
| synthetic-12k | 11781 | 4505 | today | True | 465.49 | 75478 | 3916 | 0 | 0 | 0 | 0 / 0 |
| synthetic-12k | 11781 | 4505 | lift | True | 422.75 | 75478 | 3916 | 0 | 0 | 0 | 0 / 0 |
| synthetic-24k | 23793 | 9110 | today | True | 2710.02 | 719769 | 11832 | 0 | 0 | 0 | 0 / 0 |
| synthetic-24k | 23793 | 9110 | lift | True | 2527.98 | 719769 | 11832 | 0 | 0 | 0 | 0 / 0 |
| synthetic-2k | 2286 | 4590 | today | True | 13.23 | 0 | 4 | 0 | 0 | 0 | 0 / 0 |
| synthetic-2k | 2286 | 4590 | lift | True | 8.8 | 0 | 4 | 0 | 0 | 0 | 0 / 0 |
| synthetic-2k | 2286 | 4590 | auto:50 | True | 8.67 | 0 | 4 | 0 | 0 | 0 | 0 / 0 |
| synthetic-2k | 2286 | 4590 | auto:1000 | True | 8.97 | 0 | 4 | 0 | 0 | 0 | 0 / 0 |
| synthetic-3k | 2772 | 1044 | today | True | 14.77 | 167 | 212 | 0 | 0 | 0 | 0 / 0 |
| synthetic-3k | 2772 | 1044 | lift | True | 12.99 | 167 | 212 | 0 | 0 | 0 | 0 / 0 |
| synthetic-3k | 2772 | 1044 | auto:50 | True | 13.64 | 167 | 212 | 0 | 0 | 0 | 0 / 0 |
| synthetic-3k | 2772 | 1044 | auto:1000 | True | 13.04 | 167 | 212 | 0 | 0 | 0 | 0 / 0 |
| uml-class | 43 | 5 | today | True | 0.65 | 0 | 2 | 0 | 0 | 0 | 0 / 0 |
| uml-class | 43 | 5 | lift | True | 0.64 | 0 | 2 | 0 | 0 | 0 | 0 / 0 |
| uml-class | 43 | 5 | auto:50 | False | 0.57 | 0 | 2 | 0 | 0 | 0 | 0 / 0 |
| uml-class | 43 | 5 | auto:1000 | False | 0.61 | 0 | 2 | 0 | 0 | 0 | 0 / 0 |
| workflow-dag | 72 | 125 | today | True | 1.32 | 0 | 16 | 0 | 0 | 0 | 0 / 0 |
| workflow-dag | 72 | 125 | lift | True | 1.19 | 0 | 16 | 0 | 0 | 0 | 0 / 0 |
| workflow-dag | 72 | 125 | auto:50 | True | 1.13 | 0 | 16 | 0 | 0 | 0 | 0 / 0 |
| workflow-dag | 72 | 125 | auto:1000 | False | 1.16 | 0 | 16 | 0 | 0 | 0 | 0 / 0 |

#### Import, open1 and open-all variants (fully open views, lifted vs individual edges as the configuration decides)

| view | variant | config | lifted | import ms | crossings | bends | hits | hard |
|---|---|---|---|---|---|---|---|---|
| activity-order | open-all | today | True | 2.0 | 0 | 12 | 0 | 0 |
| activity-order | open-all | auto:50 | False | 3.71 | 69 | 79 | 0 | 0 |
| activity-order | open-all | auto:1000 | False | 3.85 | 69 | 79 | 0 | 0 |
| activity-order | open1 | today | True | 2.05 | 0 | 12 | 0 | 0 |
| activity-order | open1 | auto:50 | False | 3.74 | 69 | 79 | 0 | 0 |
| activity-order | open1 | auto:1000 | False | 3.85 | 69 | 79 | 0 | 0 |
| arqlet-pipeline | open-all | today | True | 4.28 | 1 | 32 | 0 | 0 |
| arqlet-pipeline | open-all | auto:50 | False | 3.64 | 22 | 78 | 0 | 0 |
| arqlet-pipeline | open-all | auto:1000 | False | 3.81 | 22 | 78 | 0 | 0 |
| arqlet-pipeline | open1 | today | True | 3.77 | 1 | 32 | 0 | 0 |
| arqlet-pipeline | open1 | auto:50 | False | 3.63 | 22 | 78 | 0 | 0 |
| arqlet-pipeline | open1 | auto:1000 | False | 3.79 | 22 | 78 | 0 | 0 |
| bpmn-pools | open-all | today | True | 2.69 | 0 | 8 | 0 | 0 |
| bpmn-pools | open-all | auto:50 | False | 2.94 | 10 | 59 | 0 | 0 |
| bpmn-pools | open-all | auto:1000 | False | 2.96 | 10 | 59 | 0 | 0 |
| bpmn-pools | open1 | today | True | 1.86 | 0 | 0 | 0 | 0 |
| bpmn-pools | open1 | auto:50 | False | 1.55 | 2 | 23 | 0 | 0 |
| bpmn-pools | open1 | auto:1000 | False | 1.68 | 2 | 23 | 0 | 0 |
| cloud-architecture | open-all | today | True | 2.71 | 0 | 16 | 0 | 0 |
| cloud-architecture | open-all | auto:50 | False | 5.58 | 22 | 108 | 0 | 0 |
| cloud-architecture | open-all | auto:1000 | False | 5.69 | 22 | 108 | 0 | 0 |
| cloud-architecture | open1 | today | True | 1.2 | 0 | 10 | 0 | 0 |
| cloud-architecture | open1 | auto:50 | False | 1.27 | 0 | 16 | 0 | 0 |
| cloud-architecture | open1 | auto:1000 | False | 1.34 | 0 | 16 | 0 | 0 |
| deployment-cluster | open-all | today | True | 2.48 | 0 | 20 | 0 | 0 |
| deployment-cluster | open-all | auto:50 | False | 7.99 | 95 | 227 | 0 | 0 |
| deployment-cluster | open-all | auto:1000 | False | 8.19 | 95 | 227 | 0 | 0 |
| deployment-cluster | open1 | today | True | 1.67 | 0 | 8 | 0 | 0 |
| deployment-cluster | open1 | auto:50 | False | 1.11 | 1 | 13 | 0 | 0 |
| deployment-cluster | open1 | auto:1000 | False | 1.31 | 1 | 13 | 0 | 0 |
| er-diagram | open-all | today | True | 2.12 | 0 | 23 | 0 | 0 |
| er-diagram | open-all | auto:50 | False | 1.65 | 0 | 23 | 0 | 0 |
| er-diagram | open-all | auto:1000 | False | 1.8 | 0 | 23 | 0 | 0 |
| er-diagram | open1 | today | True | 1.9 | 0 | 23 | 0 | 0 |
| er-diagram | open1 | auto:50 | False | 1.7 | 0 | 23 | 0 | 0 |
| er-diagram | open1 | auto:1000 | False | 1.78 | 0 | 23 | 0 | 0 |
| layerweave-code | open-all | today | True | 606.52 | 5974 | 6471 | 0 | 4 |
| layerweave-code | open-all | auto:50 | True | 469.83 | 5974 | 6471 | 0 | 4 |
| layerweave-code | open-all | auto:1000 | True | 471.71 | 5974 | 6471 | 0 | 4 |
| layerweave-code | open1 | today | True | 89.92 | 1441 | 894 | 0 | 0 |
| layerweave-code | open1 | auto:50 | True | 72.54 | 1441 | 894 | 0 | 0 |
| layerweave-code | open1 | auto:1000 | True | 71.27 | 1441 | 894 | 0 | 0 |
| network-vlan | open-all | today | True | 5.88 | 18 | 98 | 0 | 0 |
| network-vlan | open-all | auto:50 | False | 3.89 | 23 | 106 | 0 | 0 |
| network-vlan | open-all | auto:1000 | False | 4.01 | 23 | 106 | 0 | 0 |
| network-vlan | open1 | today | True | 2.51 | 18 | 66 | 0 | 0 |
| network-vlan | open1 | auto:50 | False | 2.35 | 21 | 60 | 0 | 0 |
| network-vlan | open1 | auto:1000 | False | 2.33 | 21 | 60 | 0 | 0 |
| org-chart | open-all | today | True | 8.07 | 0 | 64 | 0 | 0 |
| org-chart | open-all | auto:50 | True | 4.58 | 0 | 64 | 0 | 0 |
| org-chart | open-all | auto:1000 | False | 11.11 | 37 | 335 | 0 | 0 |
| org-chart | open1 | today | True | 3.44 | 0 | 40 | 0 | 0 |
| org-chart | open1 | auto:50 | True | 1.9 | 0 | 40 | 0 | 0 |
| org-chart | open1 | auto:1000 | False | 2.65 | 4 | 58 | 0 | 0 |
| state-order | open-all | today | True | 1.89 | 0 | 19 | 0 | 0 |
| state-order | open-all | auto:50 | False | 1.14 | 0 | 19 | 0 | 0 |
| state-order | open-all | auto:1000 | False | 1.21 | 0 | 19 | 0 | 0 |
| state-order | open1 | today | True | 1.95 | 0 | 19 | 0 | 0 |
| state-order | open1 | auto:50 | False | 1.15 | 0 | 19 | 0 | 0 |
| state-order | open1 | auto:1000 | False | 1.19 | 0 | 19 | 0 | 0 |
| synthetic-12k | open-all | today | True | 4069.86 | 76816 | 15846 | 0 | 1 |
| synthetic-12k | open1 | today | True | 734.4 | 76396 | 4938 | 0 | 0 |
| synthetic-24k | open-all | today | True | 6897.56 | 300002 | 19368 | 0 | 0 |
| synthetic-24k | open1 | today | True | 3362.33 | 717431 | 13636 | 0 | 1 |
| synthetic-2k | open-all | today | True | 249.13 | 240 | 3272 | 0 | 22 |
| synthetic-2k | open-all | auto:50 | True | 253.72 | 240 | 3272 | 0 | 22 |
| synthetic-2k | open-all | auto:1000 | True | 254.11 | 240 | 3272 | 0 | 22 |
| synthetic-2k | open1 | today | True | 25.77 | 134 | 332 | 0 | 0 |
| synthetic-2k | open1 | auto:50 | True | 19.36 | 134 | 332 | 0 | 0 |
| synthetic-2k | open1 | auto:1000 | True | 19.81 | 134 | 332 | 0 | 0 |
| synthetic-3k | open-all | today | True | 381.6 | 233 | 3010 | 0 | 1 |
| synthetic-3k | open-all | auto:50 | True | 321.75 | 233 | 3010 | 0 | 1 |
| synthetic-3k | open-all | auto:1000 | True | 340.45 | 233 | 3010 | 0 | 1 |
| synthetic-3k | open1 | today | True | 29.91 | 176 | 450 | 0 | 0 |
| synthetic-3k | open1 | auto:50 | True | 23.15 | 176 | 450 | 0 | 0 |
| synthetic-3k | open1 | auto:1000 | True | 23.03 | 176 | 450 | 0 | 0 |
| uml-class | open-all | today | True | 3.39 | 0 | 23 | 0 | 0 |
| uml-class | open-all | auto:50 | False | 3.82 | 3 | 49 | 0 | 0 |
| uml-class | open-all | auto:1000 | False | 3.98 | 3 | 49 | 0 | 0 |
| uml-class | open1 | today | True | 3.05 | 0 | 23 | 0 | 0 |
| uml-class | open1 | auto:50 | False | 2.32 | 5 | 46 | 0 | 0 |
| uml-class | open1 | auto:1000 | False | 2.4 | 5 | 46 | 0 | 0 |
| workflow-dag | open-all | today | True | 3.87 | 0 | 24 | 0 | 0 |
| workflow-dag | open-all | auto:50 | True | 2.02 | 0 | 24 | 0 | 0 |
| workflow-dag | open-all | auto:1000 | False | 17.28 | 433 | 785 | 0 | 1 |
| workflow-dag | open1 | today | True | 2.2 | 0 | 24 | 0 | 0 |
| workflow-dag | open1 | auto:50 | True | 1.99 | 0 | 24 | 0 | 0 |
| workflow-dag | open1 | auto:1000 | False | 17.23 | 433 | 785 | 0 | 1 |

#### Per view, local toggles: time and quality (config lift, all scenarios)

| view | toggles | local | median ms | median fresh ms | crossings sum on / fresh | bends sum on / fresh |
|---|---|---|---|---|---|---|
| activity-order | 24 | 14 | 0.65 | 0.96 | 0 / 0 | 122 / 108 |
| arqlet-pipeline | 36 | 28 | 0.64 | 1.65 | 24 / 21 | 760 / 758 |
| bpmn-pools | 30 | 30 | 0.23 | 0.42 | 0 / 0 | 182 / 80 |
| cloud-architecture | 84 | 64 | 0.53 | 0.80 | 58 / 0 | 1676 / 952 |
| deployment-cluster | 54 | 37 | 0.52 | 0.61 | 5 / 0 | 730 / 528 |
| er-diagram | 72 | 28 | 0.71 | 0.86 | 0 / 0 | 672 / 656 |
| layerweave-code | 156 | 90 | 67.28 | 59.81 | 253799 / 260359 | 259088 / 258738 |
| network-vlan | 30 | 29 | 0.64 | 1.56 | 468 / 472 | 2050 / 1990 |
| org-chart | 198 | 133 | 0.88 | 1.15 | 3 / 0 | 5824 / 5680 |
| state-order | 6 | 4 | 0.48 | 0.43 | 0 / 0 | 77 / 69 |
| synthetic-12k | 52 | 20 | 639.36 | 519.95 | 1524334 / 1524287 | 168072 / 167910 |
| synthetic-24k | 32 | 15 | 3717.64 | 3434.07 | 9104158 / 9106333 | 216912 / 216614 |
| synthetic-2k | 174 | 86 | 13.67 | 11.81 | 12496 / 12459 | 117787 / 117633 |
| synthetic-3k | 174 | 109 | 9.96 | 15.57 | 21026 / 20928 | 133630 / 133780 |
| uml-class | 120 | 111 | 0.39 | 0.96 | 0 / 0 | 2188 / 1988 |
| workflow-dag | 48 | 33 | 0.59 | 0.99 | 0 / 0 | 730 / 686 |

Errors / timeouts: 0

#### Gate failures (examples)

- G4 lift org-chart open-all team-1-0-0 collapse 1 0 0 0
- G4 lift org-chart open-all team-3-0-0 collapse 2 0 0 0
- G4 lift org-chart open-all team-3-1-0 collapse 2 0 0 0
- G4 lift synthetic-2k open-all g0-0 collapse 21 20 0 0
- G4 lift synthetic-2k open-all g0-125 collapse 22 17 0 0
- G4 lift synthetic-2k open-all g0-143 expand 31 22 0 0
- G4 lift synthetic-2k open-all g0-18 expand 31 22 0 0
- G4 lift synthetic-2k open-all g0-198 collapse 22 13 0 0
- G4 lift synthetic-2k open-all g0-215 expand 30 22 0 0
- G4 lift synthetic-2k open-all g0-52 collapse 22 15 0 0
- G4 lift synthetic-2k open-all g0-8 collapse 22 14 0 0
- G4 lift synthetic-3k open-all p0d4f0 collapse 1 0 0 0
- G4 lift synthetic-3k open-all p10d1 collapse 1 0 0 0
- G4 lift synthetic-3k open-all p10d3f0 collapse 1 0 0 0
- G4 lift synthetic-3k open-all p11d0f0 collapse 1 0 0 0
- G4 lift synthetic-3k open-all p11d4f2 collapse 1 0 0 0
- G4 lift synthetic-3k open-all p2d0f4 collapse 1 0 0 0
- G4 lift synthetic-3k open-all p2d3 collapse 1 0 0 0
- G4 lift synthetic-3k open-all p4d1f1 expand 2 1 0 0
- G4 lift synthetic-3k open-all p9d3f3 collapse 1 0 0 0
- G4 auto:50 org-chart open-all team-1-0-0 collapse 1 0 0 0
- G4 auto:50 org-chart open-all team-3-0-0 collapse 2 0 0 0
- G4 auto:50 org-chart open-all team-3-1-0 collapse 2 0 0 0
- G4 auto:50 synthetic-2k open-all g0-0 collapse 21 20 0 0
- G4 auto:50 synthetic-2k open-all g0-125 collapse 22 17 0 0
- G4 auto:50 synthetic-2k open-all g0-143 expand 31 22 0 0
- G4 auto:50 synthetic-2k open-all g0-18 expand 31 22 0 0
- G4 auto:50 synthetic-2k open-all g0-198 collapse 22 13 0 0
- G4 auto:50 synthetic-2k open-all g0-215 expand 30 22 0 0
- G4 auto:50 synthetic-2k open-all g0-52 collapse 22 15 0 0
- G4 auto:50 synthetic-2k open-all g0-8 collapse 22 14 0 0
- G4 auto:50 synthetic-3k open-all p0d4f0 collapse 1 0 0 0
- G4 auto:50 synthetic-3k open-all p10d1 collapse 1 0 0 0
- G4 auto:50 synthetic-3k open-all p10d3f0 collapse 1 0 0 0
- G4 auto:50 synthetic-3k open-all p11d0f0 collapse 1 0 0 0
- G4 auto:50 synthetic-3k open-all p11d4f2 collapse 1 0 0 0
- G4 auto:50 synthetic-3k open-all p2d0f4 collapse 1 0 0 0
- G4 auto:50 synthetic-3k open-all p2d3 collapse 1 0 0 0
- G4 auto:50 synthetic-3k open-all p4d1f1 expand 2 1 0 0
- G4 auto:50 synthetic-3k open-all p9d3f3 collapse 1 0 0 0
- G4 auto:1000 synthetic-2k open-all g0-0 collapse 21 20 0 0
- G4 auto:1000 synthetic-2k open-all g0-125 collapse 22 17 0 0
- G4 auto:1000 synthetic-2k open-all g0-143 expand 31 22 0 0
- G4 auto:1000 synthetic-2k open-all g0-18 expand 31 22 0 0
- G4 auto:1000 synthetic-2k open-all g0-198 collapse 22 13 0 0
- G4 auto:1000 synthetic-2k open-all g0-215 expand 30 22 0 0
- G4 auto:1000 synthetic-2k open-all g0-52 collapse 22 15 0 0
- G4 auto:1000 synthetic-2k open-all g0-8 collapse 22 14 0 0
- G4 auto:1000 synthetic-3k open-all p0d4f0 collapse 1 0 0 0
- G4 auto:1000 synthetic-3k open-all p10d1 collapse 1 0 0 0
- G4 auto:1000 synthetic-3k open-all p10d3f0 collapse 1 0 0 0
- G4 auto:1000 synthetic-3k open-all p11d0f0 collapse 1 0 0 0
- G4 auto:1000 synthetic-3k open-all p11d4f2 collapse 1 0 0 0
- G4 auto:1000 synthetic-3k open-all p2d0f4 collapse 1 0 0 0
- G4 auto:1000 synthetic-3k open-all p2d3 collapse 1 0 0 0
- G4 auto:1000 synthetic-3k open-all p4d1f1 expand 2 1 0 0
- G4 auto:1000 synthetic-3k open-all p9d3f3 collapse 1 0 0 0
(57 in total)

## Tables of the first run, before gate G4

Rows `local-toggle-default-20261204-before-g4.jsonl`; scenario and gate tables (the import tables are the ones above).

#### Per scenario, configuration and view class

Time columns are medians of single measurements per toggle (ms); `fresh` is the full layout of the same view state with the same lifting; `local` is the share of toggles that ran `Local toggle:`; `x` is the median of fresh/time per toggle. Quality columns compare the toggle result with the fresh layout of that state: ratio of crossings and of bends as median / 95th percentile / maximum over the toggles that ran locally (declined toggles are the full layout and equal it by construction).

| scenario | class | config | toggles | local | median ms | median fresh ms | x | crossings on/fresh med / p95 / max | bends on/fresh med / p95 / max |
|---|---|---|---|---|---|---|---|---|---|
| collapsed | small (<=104 nodes) | today | 234 | 0.0 % | 0.49 | 0.47 | 0.9 | - / - / - | - / - / - |
| collapsed | small (<=104 nodes) | lift | 234 | 89.7 % | 0.29 | 0.61 | 2.5 | 1.000 / inf / inf | 1.167 / 2.286 / inf |
| collapsed | small (<=104 nodes) | auto:50 | 234 | 43.6 % | 0.48 | 0.49 | 0.9 | 1.000 / inf / inf | 1.100 / 2.000 / inf |
| collapsed | small (<=104 nodes) | auto:1000 | 234 | 13.7 % | 0.85 | 0.61 | 0.8 | 1.000 / inf / inf | 1.333 / inf / inf |
| collapsed | small (<=104 nodes) | auto:3000 | 234 | 13.7 % | 1.01 | 0.76 | 0.8 | 1.000 / inf / inf | 1.333 / inf / inf |
| collapsed | medium (2k-3k) | today | 168 | 0.0 % | 8.72 | 8.76 | 1.0 | - / - / - | - / - / - |
| collapsed | medium (2k-3k) | lift | 168 | 100.0 % | 1.98 | 9.80 | 4.9 | 1.014 / 1.250 / 1.645 | 1.011 / 1.067 / 1.129 |
| collapsed | medium (2k-3k) | auto:50 | 168 | 100.0 % | 1.38 | 7.31 | 5.4 | 1.014 / 1.250 / 1.645 | 1.011 / 1.067 / 1.129 |
| collapsed | medium (2k-3k) | auto:1000 | 168 | 100.0 % | 1.69 | 8.88 | 5.3 | 1.014 / 1.250 / 1.645 | 1.011 / 1.067 / 1.129 |
| collapsed | medium (2k-3k) | auto:3000 | 168 | 38.1 % | 18.30 | 16.77 | 1.0 | 1.087 / 1.368 / 1.647 | 1.016 / 1.089 / 1.129 |
| collapsed | large (12k, 24k) | today | 32 | 0.0 % | 568.87 | 572.60 | 1.0 | - / - / - | - / - / - |
| collapsed | large (12k, 24k) | lift | 32 | 100.0 % | 24.70 | 419.30 | 24.3 | 1.000 / 1.050 / 1.059 | 1.000 / 1.003 / 1.003 |
| open1 | small (<=104 nodes) | today | 234 | 0.0 % | 1.02 | 0.96 | 0.9 | - / - / - | - / - / - |
| open1 | small (<=104 nodes) | lift | 234 | 98.3 % | 0.51 | 1.25 | 2.5 | 1.000 / 1.000 / inf | 1.050 / 2.286 / inf |
| open1 | small (<=104 nodes) | auto:50 | 234 | 45.3 % | 0.73 | 1.15 | 0.9 | 1.000 / 1.000 / inf | 1.000 / 1.348 / 2.000 |
| open1 | small (<=104 nodes) | auto:1000 | 234 | 10.7 % | 2.03 | 1.73 | 0.9 | 1.000 / inf / inf | 1.000 / 2.000 / 2.000 |
| open1 | small (<=104 nodes) | auto:3000 | 234 | 10.7 % | 2.29 | 2.00 | 0.9 | 1.000 / inf / inf | 1.000 / 2.000 / 2.000 |
| open1 | medium (2k-3k) | today | 168 | 0.0 % | 19.45 | 19.24 | 1.0 | - / - / - | - / - / - |
| open1 | medium (2k-3k) | lift | 168 | 100.0 % | 4.38 | 23.01 | 5.8 | 1.000 / 1.095 / 1.311 | 1.004 / 1.025 / 1.052 |
| open1 | medium (2k-3k) | auto:50 | 168 | 100.0 % | 3.08 | 15.77 | 5.6 | 1.000 / 1.095 / 1.311 | 1.004 / 1.025 / 1.052 |
| open1 | medium (2k-3k) | auto:1000 | 168 | 100.0 % | 3.75 | 19.65 | 5.9 | 1.000 / 1.095 / 1.311 | 1.004 / 1.025 / 1.052 |
| open1 | medium (2k-3k) | auto:3000 | 168 | 34.5 % | 163.53 | 155.88 | 1.0 | 1.000 / 1.052 / 1.311 | 1.005 / 1.033 / 1.052 |
| open1 | large (12k, 24k) | today | 32 | 0.0 % | 731.89 | 731.89 | 1.0 | - / - / - | - / - / - |
| open1 | large (12k, 24k) | lift | 32 | 96.9 % | 100.79 | 674.15 | 11.2 | 1.000 / 1.060 / 1.061 | 1.001 / 1.038 / 1.056 |
| open-all | small (<=104 nodes) | today | 234 | 0.0 % | 1.91 | 1.90 | 1.0 | - / - / - | - / - / - |
| open-all | small (<=104 nodes) | lift | 234 | 95.7 % | 0.96 | 2.49 | 2.5 | 1.000 / 1.056 / inf | 1.062 / 1.500 / inf |
| open-all | small (<=104 nodes) | auto:50 | 234 | 44.9 % | 2.02 | 2.77 | 0.9 | 1.000 / inf / inf | 1.000 / 1.348 / 2.000 |
| open-all | small (<=104 nodes) | auto:1000 | 234 | 10.7 % | 4.72 | 4.29 | 0.9 | 1.000 / inf / inf | 1.000 / 2.000 / 2.000 |
| open-all | small (<=104 nodes) | auto:3000 | 234 | 10.7 % | 5.30 | 4.65 | 0.9 | 1.000 / inf / inf | 1.000 / 2.000 / 2.000 |
| open-all | medium (2k-3k) | today | 168 | 0.0 % | 382.40 | 380.19 | 1.0 | - / - / - | - / - / - |
| open-all | medium (2k-3k) | lift | 168 | 96.4 % | 101.05 | 306.62 | 3.4 | 0.991 / 1.017 / 1.094 | 1.001 / 1.010 / 1.032 |
| open-all | medium (2k-3k) | auto:50 | 168 | 96.4 % | 95.16 | 300.83 | 3.4 | 0.991 / 1.017 / 1.094 | 1.001 / 1.010 / 1.032 |
| open-all | medium (2k-3k) | auto:1000 | 168 | 96.4 % | 95.61 | 303.54 | 3.4 | 0.991 / 1.017 / 1.094 | 1.001 / 1.010 / 1.032 |
| open-all | medium (2k-3k) | auto:3000 | 168 | 34.5 % | 863.16 | 814.92 | 1.0 | 1.000 / 1.017 / 1.025 | 1.001 / 1.009 / 1.010 |
| open-all | large (12k, 24k) | today | 20 | 0.0 % | 4136.98 | 4117.24 | 1.0 | - / - / - | - / - / - |
| open-all | large (12k, 24k) | lift | 20 | 75.0 % | 1118.60 | 2994.32 | 3.3 | 1.000 / 1.001 / 1.001 | 1.000 / 1.011 / 1.011 |

#### Gates over the local toggles (count of toggles that break the gate, of those that ran locally)

G1 line-node hits above the fresh layout; G2 geometry issues above the fresh layout; G3 an edge without a route, or a route whose ends are not at its source and target (more than the fresh layout); G4 hard violations (overlaps, hits, container traversals, shared segments) above the fresh layout; G5a crossings sum over fresh sum; G5b bends sum over fresh sum.

| config | class | local toggles | G1 | G2 | G3 | G4 | G5a crossings sum ratio | G5b bends sum ratio |
|---|---|---|---|---|---|---|---|---|
| lift | small (<=104 nodes) | 664 | 0 | 0 | 0 | 232 | 1.154 | 1.118 |
| lift | medium (2k-3k) | 498 | 0 | 0 | 0 | 261 | 0.986 | 1.001 |
| lift | large (12k, 24k) | 78 | 0 | 0 | 0 | 55 | 1.005 | 1.002 |
| auto:50 | small (<=104 nodes) | 313 | 0 | 0 | 0 | 124 | inf | 1.045 |
| auto:50 | medium (2k-3k) | 498 | 0 | 0 | 0 | 261 | 0.986 | 1.001 |
| auto:1000 | small (<=104 nodes) | 82 | 0 | 0 | 0 | 24 | inf | 1.143 |
| auto:1000 | medium (2k-3k) | 498 | 0 | 0 | 0 | 261 | 0.986 | 1.001 |
| auto:3000 | small (<=104 nodes) | 82 | 0 | 0 | 0 | 24 | inf | 1.143 |
| auto:3000 | medium (2k-3k) | 180 | 0 | 0 | 0 | 103 | 1.021 | 1.003 |



# Second measurement: carried and new routes given tracks together (branch `local-toggle-default`, 2026-12-04)

Apple M3 (8 cores), Darwin 25.0.0, rustc 1.99.0, release build, base revision 51db6c2 (the measurement above) plus the changes described here
(uncommitted at the time of the run; they are the commit after 51db6c2 that adds this section). Load: `18:57  up 9 days, 18:58, 4 users, load averages: 35,25 136,52 111,50; 19:27  up 9 days, 19:29, 4 users, load averages: 17,36 18,09 28,09` (shared machine: other agents,
load averages between 17 and 300 during the work), so every time is a single measurement and only ratios taken back to back are meaningful.
Rows: `local-toggle-default-20261204-tracks.jsonl` (configurations `lift` = `localToggle` + `liftEdges: true` with the threshold rule, `lift0` = the same with
`liftEdgesFrom: 0`, i.e. the local path in small views too; the `today` rows are copied from the first run, the path did not change). Same driver, views, scenarios and samples as above
(`toggle_default`; since this run `localToggleStrict` is off in every configuration, `strict-` before a configuration turns it on; `lift0` is new).
The open-all scenario of the large class has 12 toggles in this run against 20 before (the run of `lift` for 24k open-all ended early; not repeated).

## Why new routes shared lines with carried ones

Diagnosed on synthetic-3k (top level open, 58 toggles, 87 route pairs on a shared line over the chain) by listing the pairs of every result and whether each
route was carried, built or repaired, and whether the pair was on a line before the toggle:

1. **Carried routes with carried routes (32 of 38 new pairs there): the map of the push is not one to one.** The carried routes are moved by a map of the plane that
   is read from the push of the area's boxes (`Shift::map`: x and y shifted separately by the shift of the nearest box edge at or before the coordinate). The shift of
   a box edge is the push of that box alone, so two coordinates that are near each other can lie in the shadow of different pushes: a vertical line was mapped
   from x = 8362 to 8622 for one route and, by the same map, its neighbour's end 100 units below was mapped by a smaller shift, so two segments of different routes
   that did not touch before overlap after the push (checked on pairs such as `(8362,1394)-(8362,1493)` and `(8362,1580)-(8362,1505)` that become `(8622,1700)-(8622,1493)` and
   `(8622,1886)-(8622,1505)`). The check "ends meet the ports, clear of the boxes" never compared carried routes with each other.
2. **Repaired seeds (6 of 38): the repair knows no other route.** `arqlet_routing::repair_subset_counted` takes the carried routes as `kept` only to hand them back; `repair_raw` repairs a route that
   hits a node by a grid search around the *nodes* and returns every other seed unchanged. The seeds are `route_from_ports`' naive routes (a Z through the middle track `(depart.x + arrive.x) / 2`), so
   several repaired edges of one channel take the same middle track, and none takes into account the carried routes on it. Only the construction (`construct_planned_subset`) registers the carried routes
   as occupants (`assigned`) and keeps its tracks apart from them; with more than 24 changed edges only the edges without an earlier route were constructed, the others went to the repair.
3. Pairs that were on a line before (49 of 87) came from earlier toggles of the chain (the first run's local results) and are not counted as new.

## The fix (`crates/layout/src/local_toggle.rs`)

- After the carried routes are chosen, the carried routes of every area that the push moved are looked at together (`shared_pairs`: one sweep per line, collinear segments overlapping by
  more than 1e-6, which is the pair the shared-line metric counts; no ports or bundles are in these views, so no stub is exempt). Of two that share a line the later edge is drawn again, with the others as occupants.
- After the construction and the repair, the routes of every area that was moved or has a new route are checked the same way, against the pairs the drawing before had (`was`). Round 1: the new routes of a pair are built again
  by the plans' sections with all other routes fixed (`build_subset`, the construction that already existed). Round 2: every route of a pair, the carried ones too. What is left declines with the reason
  "N route pairs share a line that the tracks of the changed channels could not separate". Deterministic (sorted sweeps, edge order), no threads, so identical for any `threads`.
- The check is part of `localToggle`; it costs one sweep over the changed areas, not the whole metric. `localToggleStrict` (the whole published metric over the result) stays as a safety check and should now rarely fire.
- Views below the lifting threshold do not take the local path (`edges_between_non_siblings` of the source graph below `liftEdgesFrom`, default 1000): the toggle is the full layout, as proposed.
- Regression tests (`crates/runtime/tests/local_toggle.rs`): `a_local_toggle_adds_no_shared_line_the_full_layout_lacks` (150 fuzz graphs, 16 toggles each, the same toggles in full beside; fails on seed 2, step 13 without the fix: 1 shared pair against 0),
  `below_the_lifting_threshold_a_toggle_is_a_full_layout`.
- A third attempt, building the routes of a pair one at a time, was worse (1187 of 1250 local in the fuzz walk against 1214) and was dropped. What remains declined: two new routes whose port slots the construction moved end on one line (a
  6-unit jog at the end of one route lies on the last run of the other). That is a defect of the construction's slot handling, not of the joint assignment; not fixed here.

## Verdict (second measurement)

**The gates still fail; the default is not switched.**

- G1, G2, G3: 0 everywhere.
- **G4: 0 of 57 local toggles in the large views (before: 55 of 78), 37 of 466 in the medium views (before: 261 of 498), 3 of 643 in the small views with the local path (before: 232 of 664).** Without the full metric as a gate. The remaining ones
  in synthetic-2k/3k are one to ten route pairs that the fresh layout does not have; their cause was not investigated (candidates: pairs outside the areas the new check looks at; 16 of the 37 have equal five measured components, so the difference is in a component the driver does not print). Not zero, so G4 fails.
- **Local share: large views 58 to 81 % (before with the strict gate 34 to 55 %), medium 88 to 96 %, small (with `lift0`) 86 to 96 %; the condition of the ADR (large views above 90 %) is not met.** The declines are the "could not separate" pairs
  (synthetic-24k: 2 to 3 pairs) and a few "new route runs through a box" and "more than a quarter repaired".
- Speed where it is local: median toggle faster than the full layout by 3.2 to 3.5 times (medium, collapsed and top level open), 1.8 times (everything open), 2.3 times (large, collapsed and top level open), 1.0 times (large, everything open; load 33 to 300, noisy).
  The strict gate of the first run made the large views no faster than the full layout; this run they are 2.3 times faster in two of three scenarios.
- G5: crossings 0.98 to 1.00 and bends 1.00 over the local toggles of medium and large views; small views with `lift0`: crossings 1.23 and bends 1.105 (up to 1.8 in single views), so they keep the full layout (threshold rule).

#### Per scenario, configuration and view class

Time columns are medians of single measurements per toggle (ms); `fresh` is the full layout of the same view state with the same lifting; `local` is the share of toggles that ran `Local toggle:`; `x` is the median of fresh/time per toggle. Quality columns compare the toggle result with the fresh layout of that state: ratio of crossings and of bends as median / 95th percentile / maximum over the toggles that ran locally (declined toggles are the full layout and equal it by construction).

| scenario | class | config | toggles | local | median ms | median fresh ms | x | crossings on/fresh med / p95 / max | bends on/fresh med / p95 / max |
|---|---|---|---|---|---|---|---|---|---|
| collapsed | small (<=104 nodes) | today | 234 | 0.0 % | 0.49 | 0.47 | 0.9 | - / - / - | - / - / - |
| collapsed | small (<=104 nodes) | lift | 234 | 0.0 % | 0.46 | 0.43 | 0.9 | - / - / - | - / - / - |
| collapsed | small (<=104 nodes) | lift0 | 234 | 85.5 % | 0.30 | 0.46 | 1.8 | 1.000 / inf / inf | 1.143 / 2.375 / inf |
| collapsed | medium (2k-3k) | today | 168 | 0.0 % | 8.72 | 8.76 | 1.0 | - / - / - | - / - / - |
| collapsed | medium (2k-3k) | lift | 168 | 94.0 % | 2.09 | 7.21 | 3.2 | 1.018 / 1.177 / 1.286 | 1.007 / 1.056 / 1.115 |
| collapsed | medium (2k-3k) | lift0 | 168 | 94.0 % | 2.01 | 7.19 | 3.3 | 1.018 / 1.177 / 1.286 | 1.007 / 1.056 / 1.115 |
| collapsed | large (12k, 24k) | today | 32 | 0.0 % | 568.87 | 572.60 | 1.0 | - / - / - | - / - / - |
| collapsed | large (12k, 24k) | lift | 32 | 81.2 % | 325.55 | 446.74 | 2.3 | 1.000 / 1.013 / 1.013 | 1.000 / 1.003 / 1.003 |
| open1 | small (<=104 nodes) | today | 234 | 0.0 % | 1.02 | 0.96 | 0.9 | - / - / - | - / - / - |
| open1 | small (<=104 nodes) | lift | 234 | 0.0 % | 0.92 | 0.86 | 0.9 | - / - / - | - / - / - |
| open1 | small (<=104 nodes) | lift0 | 234 | 95.7 % | 0.46 | 0.93 | 2.1 | 1.000 / inf / inf | 1.049 / 2.375 / inf |
| open1 | medium (2k-3k) | today | 168 | 0.0 % | 19.45 | 19.24 | 1.0 | - / - / - | - / - / - |
| open1 | medium (2k-3k) | lift | 168 | 95.8 % | 4.78 | 15.24 | 3.4 | 1.000 / 1.067 / 1.112 | 1.004 / 1.022 / 1.046 |
| open1 | medium (2k-3k) | lift0 | 168 | 95.8 % | 4.51 | 15.07 | 3.5 | 1.000 / 1.067 / 1.112 | 1.004 / 1.022 / 1.046 |
| open1 | large (12k, 24k) | today | 32 | 0.0 % | 731.89 | 731.89 | 1.0 | - / - / - | - / - / - |
| open1 | large (12k, 24k) | lift | 32 | 75.0 % | 751.90 | 556.06 | 2.3 | 1.000 / 1.004 / 1.004 | 1.000 / 1.004 / 1.010 |
| open-all | small (<=104 nodes) | today | 234 | 0.0 % | 1.91 | 1.90 | 1.0 | - / - / - | - / - / - |
| open-all | small (<=104 nodes) | lift | 234 | 0.0 % | 1.56 | 1.51 | 1.0 | - / - / - | - / - / - |
| open-all | small (<=104 nodes) | lift0 | 234 | 93.6 % | 0.74 | 1.58 | 2.0 | 1.000 / 1.000 / inf | 1.031 / 1.500 / inf |
| open-all | medium (2k-3k) | today | 168 | 0.0 % | 382.40 | 380.19 | 1.0 | - / - / - | - / - / - |
| open-all | medium (2k-3k) | lift | 168 | 87.5 % | 171.22 | 305.40 | 1.8 | 0.988 / 1.017 / 1.094 | 1.001 / 1.011 / 1.032 |
| open-all | medium (2k-3k) | lift0 | 168 | 87.5 % | 168.37 | 307.99 | 1.8 | 0.988 / 1.017 / 1.094 | 1.001 / 1.011 / 1.032 |
| open-all | large (12k, 24k) | today | 20 | 0.0 % | 4136.98 | 4117.24 | 1.0 | - / - / - | - / - / - |
| open-all | large (12k, 24k) | lift | 12 | 58.3 % | 3063.08 | 2986.71 | 1.0 | 1.000 / 1.001 / 1.001 | 1.001 / 1.004 / 1.004 |

#### Gates over the local toggles (count of toggles that break the gate, of those that ran locally)

G1 line-node hits above the fresh layout; G2 geometry issues above the fresh layout; G3 an edge without a route, or a route whose ends are not at its source and target (more than the fresh layout); G4 hard violations (overlaps, hits, container traversals, shared segments) above the fresh layout; G5a crossings sum over fresh sum; G5b bends sum over fresh sum.

| config | class | local toggles | G1 | G2 | G3 | G4 | G5a crossings sum ratio | G5b bends sum ratio |
|---|---|---|---|---|---|---|---|---|
| lift | medium (2k-3k) | 466 | 0 | 0 | 0 | 37 | 0.983 | 1.001 |
| lift | large (12k, 24k) | 57 | 0 | 0 | 0 | 0 | 1.001 | 1.000 |
| lift0 | small (<=104 nodes) | 643 | 0 | 0 | 0 | 3 | 1.228 | 1.105 |
| lift0 | medium (2k-3k) | 466 | 0 | 0 | 0 | 37 | 0.983 | 1.001 |

#### Declines by reason (all toggles)

| config | variant | declined | by reason |
|---|---|---|---|
| today | collapsed | 434 of 434 | : 434 |
| today | open1 | 434 of 434 | : 434 |
| today | open-all | 422 of 422 | : 422 |
| lift | collapsed | 250 of 434 | : 234; other: 16 |
| lift | open1 | 249 of 434 | : 234; other: 14; a new route runs through a box of its area (gate): 1 |
| lift | open-all | 260 of 414 | : 234; other: 18; a new route runs through a box of its area (gate): 8 |
| lift0 | collapsed | 44 of 402 | other: 44 |
| lift0 | open1 | 17 of 402 | other: 14; more than a quarter of the routes repaired: 2; more geometry issues than before (gate): 1 |
| lift0 | open-all | 36 of 402 | other: 27; a new route runs through a box of its area (gate): 7; more than a quarter of the routes repaired: 2 |



# Third measurement: the router's routes step aside (branch `local-toggle-slots`, 2026-12-04)

Apple M3 (8 cores), Darwin 25.0.0, rustc 1.99.0, release build, revision 84a81ee (on top of `local-toggle-default` 87c0993; the merge brings the review fix for the lifting threshold in derived-group views). Load
(`uptime` before and after the sweep, shared machine): `21:27 load averages: 5,94 22,84 36,01`; `22:38 load averages: 5,13 8,02 7,66`; every time is a single measurement.
Rows: `local-toggle-default-20261204-slots.jsonl` (configurations `lift` = `localToggle` + `liftEdges: true` with the threshold rule, `lift0` = the same with `liftEdgesFrom: 0`; the `today` rows below are the first run's, the
path did not change; `localToggleStrict` off). Same driver, views, scenarios and samples as the second measurement; the harness now also prints `hardBefore` (the hard violations of the drawing before the toggle) and the hug pairs among the hard parts.
No run ended early: the open-all scenario of synthetic-24k ran its 4 toggles per variant completely (20 toggles in the open-all large class, 12 before).

## What the remaining declines were (cause found)

For the "two new routes whose port slots moved" the diagnosis is different from the second measurement's guess. Listing every declined pair of synthetic-3k and what built it: the routes that stayed on a shared line were never built by the
construction (`construct_planned_subset` delegated them as `TrackTaken`: the channel next to the port has no free track, the full layout would have made it wider) but drawn by the router from the moved port slots (`moved_ends`), and the router
knows no other route (`repair_subset_counted`). The staircase of 6-unit jogs at the end of such a route (`(116382,..)`, `(116376,..)`, `(116352,..)`) is the router's track search around the slot, not a defect of the slot handling in the construction.
So the construction cannot be fixed to make room (it would have to widen a channel, which a local toggle does not do); the router's routes are moved instead.

## The fix (`crates/layout/src/local_toggle.rs`, `nudge_apart`)

After the two rebuilds (round 0 and 1) a pair that still shares a line is separated by moving segments of one route (the later one, else the other), by whole tracks, nearest first: (1) the shared segment itself if it is an inner segment, or the
segment next to it (the corner of a Z route, which frees an end run); (2) a jog around the stretch it shares (also for end segments and where the next leg lies on the same line). A move is taken only when the ends stay at their ports, the
route stays orthogonal and inside the box of its area, it runs through no box of its siblings, no box comes closer than the hug margin that the route was not already that close to (stubs exempt, as in the metric), no more nodes are hit
(obstacles with the repair's clearance) than before, and no shared line appears that the drawing before did not have. Pairs the drawing before had are separated the same way where possible (best effort, never a decline). Smaller offsets (halves,
sixths of a track) were tried and rejected: they hug (8 to 20 hug pairs among the hard violations in synthetic-2k). Only whole tracks remain. Two Z routes that cross between the same two columns in opposite directions cannot be separated by moving segments (any corner position puts one end run or the corner on a line of the other): they stay declined.
The path is in `local_toggle.rs` only, so the full layout and the default import are not affected (no change to the construction or the router). Regression tests (`local_toggle::tests`): `a_leg_on_the_last_run_of_another_route_steps_aside_in_a_jog` (the measured case, e816 and e515 of synthetic-3k),
`the_corner_of_a_z_route_moves_to_free_its_end_run`, `opposite_z_routes_cannot_be_separated_by_moving_segments`.

## Classification of the G4 pairs on synthetic-2k and synthetic-3k

`G4 vs fresh` is the second measurement's definition (hard violations above the fresh layout of the same view state). Split with `hardBefore`:

- synthetic-3k (open-all, 6 toggles): one shared pair of 27 units that the import (full layout) of the open-all view itself has (`importHard` 1); the local toggle carries it over (the drawing before had 1), the fresh layout after a collapse happens not to have it.
  Not new. Net-new: 0.
- synthetic-2k (open-all): the import has 22 shared pairs itself (`importHard`), and the fresh layouts of the toggled states have between 12 and 23, depending on the state. The local result keeps the pairs of the drawing before (22) minus those it separates (3 to 21 left);
  where the fresh layout of that state has fewer, the local one is "above" it. Not new either: net-new 0 of 482 local toggles in the medium views. The 16 of 37 second-measurement cases with five equal printed components differed in the hug pairs, which the harness did not print then (it does now).
- Real new overlaps (shared pairs that neither the drawing before nor the fresh layout has): 0 after the fix. A first version with offsets of one sixth of a track traded shared lines for hug pairs; it is not in the numbers below.
- Small views with `lift0` (not the default path): 3 toggles with net-new pairs, bends 1.11 of the fresh layout, as before; they keep the full layout by the threshold rule.


## Verdict (third measurement)

**Gates: G1, G2, G3 0; G4 net-new 0 (G4 vs the fresh layout: 17 of 482 in the medium views, all inherited from the drawing before, 0 of 72 in the large views); G5 crossings 0.98 to 1.00 and bends 1.00 in medium and large views; speed kept (see `x`). The local share of the large views is
93.8 % (collapsed), 90.6 % (top level open) and 65.0 % (everything open: 13 of 20 toggles; the 7 declines are 5 times "a new route runs through a box" (the router found no way, the full layout makes room) and 2 times "could not separate"),
85.7 % over all large toggles (72 of 84); the condition of the ADR (large views above 90 %) is met in two of three scenarios, not in the third. The default is not switched.**
Against the second measurement: large 58 to 81 % to 65 to 94 %, medium 88 to 96 % to 94 to 97 %, G4 vs fresh 37 to 17 (net-new 0), median speed gain medium 3.2 to 3.4 (collapsed, top level open) and 1.7 (everything open), large 2.8, 2.4 and 1.0.

### Per scenario, configuration and view class

Time columns are medians of single measurements per toggle (ms); `fresh` is the full layout of the same view state with the same lifting; `local` is the share of toggles that ran `Local toggle:`; `x` is the median of fresh/time per toggle. Quality columns compare the toggle result with the fresh layout of that state: ratio of crossings and of bends as median / 95th percentile / maximum over the toggles that ran locally (declined toggles are the full layout and equal it by construction).

| scenario | class | config | toggles | local | median ms | median fresh ms | x | crossings on/fresh med / p95 / max | bends on/fresh med / p95 / max |
|---|---|---|---|---|---|---|---|---|---|
| collapsed | small (<=104 nodes) | today | 234 | 0.0 % | 0.49 | 0.47 | 0.9 | - / - / - | - / - / - |
| collapsed | small (<=104 nodes) | lift | 234 | 0.0 % | 0.47 | 0.44 | 0.9 | - / - / - | - / - / - |
| collapsed | small (<=104 nodes) | lift0 | 234 | 88.9 % | 0.26 | 0.45 | 1.9 | 1.000 / inf / inf | 1.160 / 2.375 / inf |
| collapsed | medium (2k-3k) | today | 168 | 0.0 % | 8.72 | 8.76 | 1.0 | - / - / - | - / - / - |
| collapsed | medium (2k-3k) | lift | 168 | 95.8 % | 2.21 | 7.55 | 3.2 | 1.018 / 1.158 / 1.286 | 1.006 / 1.056 / 1.115 |
| collapsed | medium (2k-3k) | lift0 | 168 | 95.8 % | 2.00 | 7.16 | 3.3 | 1.018 / 1.158 / 1.286 | 1.006 / 1.056 / 1.115 |
| collapsed | large (12k, 24k) | today | 32 | 0.0 % | 568.87 | 572.60 | 1.0 | - / - / - | - / - / - |
| collapsed | large (12k, 24k) | lift | 32 | 93.8 % | 151.66 | 420.19 | 2.8 | 1.000 / 1.013 / 1.013 | 1.000 / 1.003 / 1.004 |
| open1 | small (<=104 nodes) | today | 234 | 0.0 % | 1.02 | 0.96 | 0.9 | - / - / - | - / - / - |
| open1 | small (<=104 nodes) | lift | 234 | 0.0 % | 0.94 | 0.89 | 0.9 | - / - / - | - / - / - |
| open1 | small (<=104 nodes) | lift0 | 234 | 97.0 % | 0.46 | 0.94 | 2.1 | 1.000 / inf / inf | 1.050 / 2.375 / inf |
| open1 | medium (2k-3k) | today | 168 | 0.0 % | 19.45 | 19.24 | 1.0 | - / - / - | - / - / - |
| open1 | medium (2k-3k) | lift | 168 | 97.0 % | 4.88 | 15.92 | 3.4 | 1.001 / 1.071 / 1.119 | 1.004 / 1.022 / 1.046 |
| open1 | medium (2k-3k) | lift0 | 168 | 97.0 % | 4.54 | 15.08 | 3.5 | 1.001 / 1.071 / 1.119 | 1.004 / 1.022 / 1.046 |
| open1 | large (12k, 24k) | today | 32 | 0.0 % | 731.89 | 731.89 | 1.0 | - / - / - | - / - / - |
| open1 | large (12k, 24k) | lift | 32 | 90.6 % | 279.15 | 527.50 | 2.4 | 1.000 / 1.004 / 1.004 | 1.001 / 1.004 / 1.010 |
| open-all | small (<=104 nodes) | today | 234 | 0.0 % | 1.91 | 1.90 | 1.0 | - / - / - | - / - / - |
| open-all | small (<=104 nodes) | lift | 234 | 0.0 % | 1.62 | 1.56 | 1.0 | - / - / - | - / - / - |
| open-all | small (<=104 nodes) | lift0 | 234 | 94.9 % | 0.74 | 1.55 | 2.0 | 1.000 / 1.000 / inf | 1.034 / 1.500 / inf |
| open-all | medium (2k-3k) | today | 168 | 0.0 % | 382.40 | 380.19 | 1.0 | - / - / - | - / - / - |
| open-all | medium (2k-3k) | lift | 168 | 94.0 % | 163.13 | 300.28 | 1.7 | 0.992 / 1.021 / 1.094 | 1.001 / 1.011 / 1.032 |
| open-all | medium (2k-3k) | lift0 | 168 | 94.0 % | 163.48 | 301.43 | 1.8 | 0.992 / 1.021 / 1.094 | 1.001 / 1.011 / 1.032 |
| open-all | large (12k, 24k) | today | 20 | 0.0 % | 4136.98 | 4117.24 | 1.0 | - / - / - | - / - / - |
| open-all | large (12k, 24k) | lift | 20 | 65.0 % | 3189.53 | 3088.00 | 1.0 | 1.000 / 1.001 / 1.001 | 1.000 / 1.011 / 1.011 |

### Gates over the local toggles (count of toggles that break the gate, of those that ran locally)

G1 line-node hits above the fresh layout; G2 geometry issues above the fresh layout; G3 an edge without a route, or a route whose ends are not at its source and target (more than the fresh layout); G4 hard violations (overlaps, hits, container traversals, shared segments) above the fresh layout; G5a crossings sum over fresh sum; G5b bends sum over fresh sum.

| config | class | local toggles | G1 | G2 | G3 | G4 vs fresh | G4 net-new | G5a crossings sum ratio | G5b bends sum ratio |
|---|---|---|---|---|---|---|---|---|---|
| lift | medium (2k-3k) | 482 | 0 | 0 | 0 | 17 | 0 | 0.983 | 1.001 |
| lift | large (12k, 24k) | 72 | 0 | 0 | 0 | 0 | 0 | 1.000 | 1.001 |
| lift0 | small (<=104 nodes) | 657 | 0 | 0 | 0 | 3 | 3 | 1.271 | 1.111 |
| lift0 | medium (2k-3k) | 482 | 0 | 0 | 0 | 17 | 0 | 0.983 | 1.001 |

### Declines by reason (all toggles)

| config | variant | declined | by reason |
|---|---|---|---|
| today | collapsed | 434 of 434 | : 434 |
| today | open1 | 434 of 434 | : 434 |
| today | open-all | 422 of 422 | : 422 |
| lift | collapsed | 243 of 434 | : 234; other: 9 |
| lift | open1 | 242 of 434 | : 234; other: 7; a new route runs through a box of its area (gate): 1 |
| lift | open-all | 251 of 422 | : 234; a new route runs through a box of its area (gate): 9; other: 8 |
| lift0 | collapsed | 33 of 402 | other: 31; a new route runs through a box of its area (gate): 2 |
| lift0 | open1 | 12 of 402 | other: 8; more than a quarter of the routes repaired: 3; more geometry issues than before (gate): 1 |
| lift0 | open-all | 22 of 402 | other: 10; a new route runs through a box of its area (gate): 7; more than a quarter of the routes repaired: 3; more geometry issues than before (gate): 2 |

### Per view, local toggles: time and quality (config lift, all scenarios)

| view | toggles | local | median ms | median fresh ms | crossings sum on / fresh | bends sum on / fresh |
|---|---|---|---|---|---|---|
| activity-order | 24 | 0 | 0.94 | 0.89 | 0 / 0 | 0 / 0 |
| arqlet-pipeline | 36 | 0 | 1.48 | 1.42 | 0 / 0 | 0 / 0 |
| bpmn-pools | 30 | 0 | 0.39 | 0.35 | 0 / 0 | 0 / 0 |
| cloud-architecture | 84 | 0 | 0.79 | 0.75 | 0 / 0 | 0 / 0 |
| deployment-cluster | 54 | 0 | 0.60 | 0.58 | 0 / 0 | 0 / 0 |
| er-diagram | 72 | 0 | 0.80 | 0.77 | 0 / 0 | 0 / 0 |
| layerweave-code | 156 | 145 | 18.27 | 58.78 | 388682 / 397099 | 381906 / 381442 |
| network-vlan | 30 | 0 | 1.74 | 1.61 | 0 / 0 | 0 / 0 |
| org-chart | 198 | 0 | 1.08 | 1.02 | 0 / 0 | 0 / 0 |
| state-order | 6 | 0 | 0.46 | 0.41 | 0 / 0 | 0 / 0 |
| synthetic-12k | 52 | 45 | 198.10 | 514.20 | 3421746 / 3422225 | 278566 / 278312 |
| synthetic-24k | 32 | 27 | 1475.99 | 3343.05 | 16869061 / 16867047 | 384792 / 384608 |
| synthetic-2k | 174 | 170 | 3.53 | 11.74 | 24619 / 24328 | 213168 / 212622 |
| synthetic-3k | 174 | 167 | 5.08 | 15.96 | 32448 / 31965 | 199050 / 199436 |
| uml-class | 120 | 0 | 0.91 | 0.84 | 0 / 0 | 0 / 0 |
| workflow-dag | 48 | 0 | 0.97 | 0.93 | 0 / 0 | 0 / 0 |

Errors / timeouts: 0

## Review fix of `nudge_apart` (PR #438), re-run

The nudge now edits a copy of the mover and writes it back only on success (a failed nudge no longer leaves jogs behind), jogs need fewer overlaps with the other route like the segment moves, the checks run cheapest first and a candidate meets only the routes whose bounds meet its own, and the hit counter (`arqlet_routing::NodeHitCounter`) builds its edge and parent maps once. Re-run on the same machine (Apple M3, release, `lift`, medium views and synthetic-12k, load averages 29 / 31 on the shared machine, single measurements): local shares unchanged in every scenario (medium 95.8 / 97.0 / 94.0 %, 12k 100 / 90 / 58.3 %), G4 net-new 0 (17 of the medium toggles above the fresh layout, all inherited), medians of the local time within noise of the run above (medium collapsed 2.13 against 2.18 ms, 12k collapsed 143.2 against 143.5 ms, 12k open-all 2665 against 2615 ms). No change of the numbers above.

# Fourth measurement: `localToggleWiden` (branch `local-toggle-widen`, 2026-12-05)

Apple M3 (8 cores), Darwin 25.0.0, rustc 1.99.0, release build of `toggle_default` on top of #438 (be9e0ce). The machine was shared and heavily loaded (load averages 29 to 90 at the start, two or three sweeps running at once), every time is a single measurement; compare
the two configurations inside one table, not across runs. Configurations: `lift` (the baseline, `localToggle` with the review fix) and `widen-lift` (the same with `localToggleWiden`). Driver, views, scenarios as before; new harness knobs `TOGGLE_OFFSET=n`
(another sample of the same view: the sample is every step-th container from n) and `TOGGLE_CONTAINERS=a,b`. Sample: synthetic-12k open-all, three samples (offsets 1, 2, 3; 20 containers each, collapse and expand: 120 toggles; the first containers p0 and p25 are not in it), synthetic-24k open-all offset 1
(10 containers asked, 12 toggles ran before the sweep was stopped), the medium views with the usual 30 containers per scenario. Rows are kept outside the repository.

## What the declines were (cause found, again different from the guess)

The 12k declines "a new route runs through a box" are not channels without room. The routes that run through boxes are 3-segment routes (stub, one long run, one vertical, one long run) over 100 to 250 thousand units, across dozens of boxes: the router
(`repair_subset_counted`) found no way for them (it gave up on long routes among 11 000 carried routes) and left the seed, and the toggle took more than 20 routes at once to the router (`CONSTRUCT_AT_MOST`: more than 24 affected routes are not constructed). Widening the gaps of the failing
routes' areas (a track for every failing route at every gap that touches the span of its ends, three attempts, the areas above grown and the neighbours pushed on) changed nothing for them (the same 61 routes failed after two attempts, 12 and 60 units wider per gap); the width was not what they lacked.
What helps is building the routes that run through a box from the plans' sections around the other routes after the router (as the construction does for the few brand-new ones): 77 of 77 and 3 of 3 routes in the two p0 toggles. The widening is kept as the retry for the few routes that
still run through a box, behind the same option; in this sample it was not what turned a decline into a local toggle (the retry rarely fires: the remaining declines are the cases below).

## Result

| sample | config | toggles | local | G4 net-new | crossings on/fresh med / max | bends on/fresh med / max | on/off time med / p95 / max |
|---|---|---|---|---|---|---|---|
| 12k open-all, 3 samples | lift | 120 | 106 (88.3 %) | 0 | 1.000 / 1.013 | 1.000 / 1.008 | 0.77 / 1.48 / 12.8 |
| 12k open-all, 3 samples | widen-lift | 120 | 111 (92.5 %) | 0 | 1.000 / 1.013 | 1.000 / 1.008 | 0.83 / 1.85 / 12.8 |
| 24k open-all, offset 1 | lift / widen-lift | 11 / 12 | 10 (91 %) / 11 (92 %) | 0 | - | - | the one decline is p0d0 collapse in both: "could not separate", 2 110 s before the decline |
| medium (2k to 3k), 9 scenarios | lift | 52 to 58 each | 90.4 to 98.3 % | 0 | | | |
| medium (2k to 3k), 9 scenarios | widen-lift | 52 to 58 each | 90.4 to 98.3 %; synthetic-3k open-all 91.4 -> 96.6 %, layerweave-code open-all 94.2 -> 96.2 % | 0 | | | medians as before |

Declines that remain at 12k (9 of 120, all also declined by the baseline): 4 times "runs through a box" with more than 12 such routes (p32d4 collapse, p38 collapse, p38d0 collapse, p47d1f3 expand, p47d1f1 expand: the construction of that many long routes around 11 000
carried routes costs more than the full layout, see below), 3 times "could not separate" (p47d1f1 collapse, p26d0f1 expand, p20d4f4 collapse: the nudge cannot separate a pair; widening does not apply and is not tried), once "more geometry issues than before".

## Cost found (not fixed)

- The first version of the retry (no limit on the routes to build again, all affected routes constructed) reached 95.0 % (114 of 120) but with outliers: p38 collapse 1 094 s (baseline: declined after 16 s), p38d0 collapse 378 s (8 s), p20d4f4 collapse 312 s (94 s). Building more than a dozen long
  routes among the carried ones costs seconds to minutes each. The version measured above builds at most 12 routes again (`REBUILD_AT_MOST`) and constructs as before (`CONSTRUCT_AT_MOST`); the share is 92.5 %, the time distribution is the baseline's (p95 1.85 against 1.48, same maximum 12.8).
- Some collapses are slow with and without the option: p47d1f1 collapse 1 000 to 1 290 s and p20d4f4 collapse 94 to 113 s at 12k (declined after that), p0d0 collapse in synthetic-24k 2 110 s (declined). They are the construction or the router around the carried routes, not the nudge or the widening. A deterministic work budget in the construction
  (a decline when it is exceeded) would turn these into the full layout's 3 to 6 s; not done (the construction has no budget; a wall clock would make the result depend on the machine).

## Verdict (fourth measurement)

12k open-all: 92.5 % local over 120 toggles in three samples (baseline 88.3 %), above the ADR's 90 %; 24k: 91 to 92 % of 12 toggles (too few to say more); G4 net-new 0, crossings and bends unchanged. The condition holds for the samples measured, not for every container: the largest containers (p0, p25 and
the like) still decline or take minutes, with or without the option. The default is not switched; the option is off.


# Fifth measurement: deterministic work budget of the local completion (branch `local-toggle-budget`, 2026-12-05)

Apple M3, Darwin 25.0.0, release build of `toggle_default`, configuration `widen-lift`, shared and loaded machine (load 6 to 11), single measurements; rows kept outside the repository. Before: the fourth measurement above (same views, same samples, same machine, earlier the same day). After: the completion counts its steps and declines with "work budget" when it passes `BUDGET_BASE` (600 000 000) plus `BUDGET_PER_ROUTE` (50 000) for every route of the touched areas (moved, or with a route to draw). A step: a heap pop or candidate of the router, a cell, a lane transition or a tie looked at again by the construction's lane sweep (`ConstructionCounters::tie_work`), and for the nudge a route of the touched areas per call. The construction refuses a search that would pass the limit and stops inside it; the router stops its searches. The count is of work, not of time, so the same input declines at the same point for any thread count; the default path is untouched (the 15 reference fingerprints are identical, threads 1 and 4).

Calibration (a build with an unlimited budget, 336 local toggles): without the ties the steps are 0.2 to 4 million, but the lane sweep's ties (a quadratic scan of equal-cost lanes, the hot spot of the slow cases in a profile: 5 115 of 6 670 samples in `change_lanes_sweep`) were not counted and the first budget (5 million plus 1 000 per route) declined 51 of 52 layerweave-code open-all toggles once they were. With the ties: local successes need up to 5.0e8 steps (synthetic-2k, 173 touched routes) and 3.6e8 at 12k (11 000 touched routes), 0.8 to 5 ms per 10^6... roughly 1e5 to 3e5 steps per ms.

| case (12k, open-all) | before | after |
|---|---|---|
| p47d1f1 collapse | declined after 1 447 s | declined after 5.5 s (full layout 3.1 s) |
| p0 collapse / expand | 1 000 to 2 100 s class (p0d0 24k: 2 109 s) | declined after 7.3 / 7.6 s (full 3.1 / 3.8 s) |
| p25 collapse / expand | minutes | declined after 7.2 / 10.9 s |
| p38 collapse | local after 1 094 s | declined after 5.7 to 7.1 s |
| p38d0 collapse | local after 378 s | declined after 5.8 s |
| p20d4f4 collapse | declined after 312 s | declined after 5.3 s |
| p32d4 collapse | local after 41 s | declined after 5.8 s |
| p0d0 24k collapse | declined after 2 109 s | declined after 11.2 s (full 6.8 s) |

Local share: synthetic-12k open-all, three samples (120 toggles): 106 (88.3 %) against 111 (92.5 %); 10 declines by budget, of which 9 were local before at 16 to 1 094 s (full layout 3 to 5 s) and one (p14d1 expand, 2.2 s before, 7.8 s declined now) is a real loss. synthetic-24k open-all, offsets 1 and 2 (36 toggles): 25 local (69 %) against 11 of 12 (92 %) at offset 1 before; the 10 budget declines cost 8 to 15.6 s, the full layout 5 to 10 s, and the local toggles of that view that were before already slower than the full layout (p0d0 expand 16 s, p25d3f0 collapse 19 s, p34d4f4 collapse 8.4 s against 5.7 s) are among them. The medium views (layerweave-code, synthetic-2k, synthetic-3k, 52 to 58 toggles per scenario, nine scenarios): identical local shares to the fourth measurement (90.4 to 98.3 %), no budget decline. The ADR's 90 % at 12k is no longer reached (88.3 %); what remains local is local at a cost below the budget, and a toggle that cannot be local costs about twice the full layout instead of minutes.

Limits: the budget is calibrated on these views (constants in `local_toggle.rs`, provisional); a decline still costs the steps taken (5 to 15 s at 12k to 24k, up to 4 times the full layout at the worst); the router's per-route preparation and the nudge are counted coarsely.
