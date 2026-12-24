# Layered reveal with carry: kept places, crossings and bends against a fresh layout (#1135)

Status: quality and displacement measurement, not a timing result.

Machine: Apple M3, macOS, shared and heavily loaded (load average about 200; all figures are counts). Build: `--profile fast`,
engine of `9087f0dc` with the change of #1135, which changes the answer only (`notKept`, `carry: "exact"`), not the drawing.

Reproduce: `python3 benchmarks/generate.py`, then `cargo run --profile fast -p arqlet-runtime --example layered_reveal_quality`.
Input: the fingerprint views (`synthetic-20k` left out). Each is imported collapsed (`levelOfDetail.depth: 0`) and up to six hidden
leaves are revealed one by one with `start: {carry: true}`; "fresh" is the same request without `start` on the same snapshot.
Figures are sums over the reveals of a view, by `arqlet_layout::published_metrics`. "Moved" is by scene position, tolerance 0.
"Broken" counts edges without a route or with an end off the box of their source (first point) or target (last point). The view
limit does not matter for a collapsed import of these two graphs, so their three rows are equal. `layerweave-code` is generated
from the local source and is not comparable between revisions.

| view | limit | reveals | moved / shown (sum) | reveals that moved / declined | crossing pairs carried / fresh | bends carried / fresh | hits, shared lines, broken (carried; fresh) |
|---|---|---|---|---|---|---|---|
| cloud-architecture | 100 | 6 | 0 / 66 | 0 / 0 | 0 / 0 | 84 / 50 | 0, 0, 0; 0, 0, 0 |
| activity-order | 100 | 6 | 7 / 49 | 3 / 0 | 0 / 0 | 68 / 56 | 0, 0, 0; 0, 0, 0 |
| deployment-cluster | 100 | 6 | 6 / 76 | 6 / 0 | 0 / 0 | 106 / 46 | 0, 0, 0; 0, 0, 0 |
| state-order | 100 | 3 | 3 / 28 | 1 / 0 | 3 / 0 | 87 / 55 | 0, 0, 0; 0, 0, 0 |
| state-tcp | 100 | 0 (nothing hidden) | | | | | |
| workflow-dag | 100 | 6 | 13 / 78 | 4 / 0 | 0 / 0 | 148 / 112 | 0, 0, 0; 0, 0, 0 |
| arqlet-pipeline | 100 | 6 | 29 / 61 | 5 / 0 | 0 / 0 | 110 / 92 | 0, 0, 0; 0, 0, 0 |
| org-chart | 100 | 6 | 20 / 93 | 4 / 0 | 5 / 0 | 170 / 154 | 0, 0, 0; 0, 0, 0 |
| uml-class | 100 | 6 | 16 / 67 | 1 / 0 | 9 / 0 | 158 / 68 | 0, 6, 0; 0, 0, 0 |
| er-diagram | 100 | 6 | 29 / 102 | 5 / 1 | 4 / 0 | 182 / 112 | 0, 1, 0; 0, 0, 0 |
| bpmn-pools | 100 | 6 | 3 / 46 | 2 / 0 | 0 / 0 | 46 / 10 | 0, 0, 0; 0, 0, 0 |
| network-vlan | 100 | 6 | 0 / 52 | 0 / 0 | 0 / 2 | 100 / 82 | 0, 4, 0; 0, 0, 0 |
| petri-net | 100 | 0 (nothing hidden) | | | | | |
| layerweave-code | 25 | 6 | 86 / 168 | 6 / 0 | 1788 / 1768 | 1395 / 1373 | 0, 0, 0; 0, 1, 0 |
| layerweave-code | 50 | 6 | 86 / 168 | 6 / 0 | 1788 / 1768 | 1395 / 1373 | 0, 0, 0; 0, 1, 0 |
| layerweave-code | 100 | 6 | 86 / 168 | 6 / 0 | 1788 / 1768 | 1395 / 1373 | 0, 0, 0; 0, 1, 0 |
| synthetic-2k | 25 | 6 | 24 / 102 | 5 / 0 | 0 / 0 | 146 / 122 | 0, 0, 0; 0, 0, 0 |
| synthetic-2k | 50 | 6 | 24 / 102 | 5 / 0 | 0 / 0 | 146 / 122 | 0, 0, 0; 0, 0, 0 |
| synthetic-2k | 100 | 6 | 24 / 102 | 5 / 0 | 0 / 0 | 146 / 122 | 0, 0, 0; 0, 0, 0 |

## Findings

- A layered reveal with carry moves shown nodes on most views: only `cloud-architecture` and `network-vlan` keep every place in all
  six reveals. The answer now says so, and `carry: "exact"` refuses; the drawing itself is as before.
- Line-node hits and broken edges: 0 in every carried and fresh drawing.
- The quality cost of keeping the drawing is large on several views. Bends: `bpmn-pools` 4.6 times the fresh layout,
  `deployment-cluster` and `uml-class` 2.3 times, `cloud-architecture` 1.7 times. Crossing pairs: 9 against 0 (`uml-class`),
  5 against 0 (`org-chart`), 4 against 0 (`er-diagram`), 3 against 0 (`state-order`).
- Carried drawings of `uml-class`, `er-diagram` and `network-vlan` have routes that share a line (6, 1, 4 pairs); the fresh ones
  have none. Making room accepts that (`layered-reveal-918-20261217.md`).
