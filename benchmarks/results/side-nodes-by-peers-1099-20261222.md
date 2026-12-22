# Side nodes in the first rank of a container across the flow (`sideNodesByPeers`, #1099), 2026-12-22

Machine: Apple M3, macOS. Builds: `fast` profile for the gate (`target/fast/layout-command`, the optimisation level of release without LTO), release `bench` for the fingerprint check; revision 73bb1daa (main) plus this change. Load: the machine was shared, the 1-minute load average was 30 to 180 during the runs (130 to 180 while the gate ran), so the times in the `.jsonl` are not comparable; crossings, bends, hits and length do not depend on load. Seed: none (deterministic). Inputs: `apps/demo/data/arqlet-object.json` (limit 100; `object-folded` is the toggle of all containers to collapsed on that snapshot) and the 15 views of `benchmarks/eval/ports-tracks-gate.mjs` (limit 100, the refined drawing; the object has no refine stage). Gate: `node benchmarks/eval/ports-tracks-gate.mjs --object --arm side=... --arm p1072u=... --arm p1072u+side=...`, rows in `side-nodes-by-peers-1099-20261222.jsonl`. Arms: `off` (defaults); `side` = `sideNodesByPeers`; `p1072u` = `alignPorts`, `orderPortsByApproach`, `spreadPorts`, `separateTracks`, `uncrossTracks`; `p1072u+side` both. `keepPortsOffCorners` (#1094, PR #1103) is not merged, so it is not an arm. "Crossings" below are the metric's crossings plus shared-endpoint crossings.

## What the option does

In a container whose flow runs across its parent's flow, the side node of an edge that enters or leaves it stands in the first rank of the container (the last for leaving edges), not in the rank of its leaf; `lateral_sides` (ADR 0017 A) is skipped under the option (it moves a side node beside its leaf, which is the opposite), and the inner leg becomes a long edge. The layout is then made twice (with and without the option) and the better published key is kept, the plain drawing when the first rank has more crossings, shared-endpoint ones included, or when the keys tie. The second layout is the cost of the option.

## Result

The object (open): crossings 136 to 102 (crossings 121 to 76, shared-endpoint 15 to 26), bends 239 to 311, length 93,500 to 123,554. With the five #1072 options: 131 to 89, bends 223 to 305. The folded object does not change (3 crossings, 52 bends; there are no side nodes in a drawing of boxes).

**Bends rise on the object, and so the acceptance "bends do not rise" does not hold.** The test `crates/runtime/tests/side_nodes.rs` asserts the fall of the crossings and bounds the bends (at most a third more).

### Arm `side` against `off`

| view | crossings+shared off | side | bends off | side | length off | side | hits | issues |
|---|---|---|---|---|---|---|---|---|
| object-open | 136 | 102 | 239 | 311 | 93500 | 123554 | 0 | 0 |
| object-folded | 3 | 3 | 52 | 52 | 8990 | 8990 | 0 | 0 |
| cloud-architecture | 30 | 30 | 108 | 108 | 33963 | 33963 | 0 | 0 |
| activity-order | 91 | 52 | 79 | 140 | 21858 | 36234 | 0 | 0 |
| deployment-cluster | 109 | 102 | 227 | 221 | 68598 | 78721 | 0 | 0 |
| state-order | 0 | 0 | 19 | 19 | 2374 | 2374 | 0 | 0 |
| state-tcp | 0 | 0 | 26 | 26 | 5286 | 5286 | 0 | 0 |
| workflow-dag | 529 | 529 | 798 | 798 | 307223 | 307223 | 0 | 0 |
| arqlet-pipeline | 22 | 14 | 76 | 96 | 20110 | 32627 | 0 | 0 |
| org-chart | 47 | 47 | 335 | 335 | 88170 | 88170 | 0 | 0 |
| uml-class | 6 | 6 | 49 | 49 | 13873 | 13873 | 0 | 0 |
| er-diagram | 0 | 0 | 23 | 23 | 3084 | 3084 | 0 | 0 |
| bpmn-pools | 12 | 3 | 59 | 62 | 14449 | 15036 | 0 | 0 |
| network-vlan | 23 | 23 | 106 | 106 | 31332 | 31332 | 0 | 0 |
| petri-net | 32 | 32 | 84 | 84 | 24174 | 24174 | 0 | 0 |
| layerweave-code | 94 | 94 | 676 | 676 | 498778 | 498778 | 0 | 0 |
| synthetic-2k | 2191 | 2191 | 1230 | 1230 | 550259 | 550259 | 0 | 0 |
| **15 views** | 3186 | 3123 | 3895 | 3973 | 1683531 | 1721134 | 0 | 0 |

### Arm `p1072u+side` against `p1072u`

| view | crossings+shared p1072u | p1072u+side | bends p1072u | p1072u+side | length p1072u | p1072u+side | hits | issues |
|---|---|---|---|---|---|---|---|---|
| object-open | 131 | 89 | 223 | 305 | 93286 | 120301 | 0 | 0 |
| object-folded | 3 | 3 | 52 | 52 | 8986 | 8986 | 0 | 0 |
| cloud-architecture | 30 | 30 | 98 | 98 | 33893 | 33893 | 0 | 0 |
| activity-order | 81 | 52 | 79 | 134 | 21770 | 36168 | 0 | 0 |
| deployment-cluster | 106 | 97 | 211 | 209 | 68437 | 76276 | 0 | 0 |
| state-order | 0 | 0 | 19 | 19 | 2354 | 2354 | 0 | 0 |
| state-tcp | 0 | 0 | 26 | 26 | 5226 | 5226 | 0 | 0 |
| workflow-dag | 504 | 504 | 570 | 570 | 306539 | 306539 | 0 | 0 |
| arqlet-pipeline | 21 | 14 | 74 | 88 | 20068 | 32566 | 0 | 0 |
| org-chart | 41 | 41 | 313 | 313 | 87957 | 87957 | 0 | 0 |
| uml-class | 6 | 6 | 49 | 49 | 13869 | 13869 | 0 | 0 |
| er-diagram | 0 | 0 | 23 | 23 | 3084 | 3084 | 0 | 0 |
| bpmn-pools | 12 | 3 | 51 | 54 | 14407 | 14994 | 0 | 0 |
| network-vlan | 23 | 23 | 106 | 106 | 31256 | 31256 | 0 | 0 |
| petri-net | 32 | 32 | 84 | 84 | 24046 | 24046 | 0 | 0 |
| layerweave-code | 84 | 84 | 672 | 672 | 498509 | 498509 | 0 | 0 |
| synthetic-2k | 2165 | 2165 | 1196 | 1196 | 549142 | 549142 | 0 | 0 |
| **15 views** | 3105 | 3051 | 3571 | 3641 | 1680557 | 1715879 | 0 | 0 |

Crossings rise on no view; hits and geometry issues are 0 everywhere. Bends rise on four rows: the object (+72, +82 with the #1072 options), `activity-order` (79 to 140, 79 to 134), `arqlet-pipeline` (76 to 96, 74 to 88) and `bpmn-pools` (59 to 62; with the #1072 options 51 to 54). Length rises on the same views (activity-order +66 %, arqlet-pipeline +62 %, the object +32 %). On the views whose rows do not change (cloud-architecture, state-order, state-tcp, workflow-dag, org-chart, uml-class, er-diagram, network-vlan, petri-net, layerweave-code, synthetic-2k, with and without the #1072 options) the plain drawing was kept: either no container across the flow has side nodes, or the first rank cost crossings (not told apart here). On the 15 views the totals are crossings 3186 to 3123 and bends 3895 to 3973 (with #1072: 3105 to 3051 and 3571 to 3641).

### Why bends and length rise

An edge into a leaf in rank r leaves the frame in the first rank and runs down the container beside the leaves as a long edge: port, a bend into the column of the long edge, a bend out of it at rank r, the leaf. Before, the port stood in the leaf's rank and the leg was one straight segment. That is two bends per leg whose leaf is not in the first rank, and the columns of the long edges widen the container (length). It cannot be avoided in this proposal; the guard only decides per drawing, not per edge.

## What did not work (measured while building it)

- **Ordering the side nodes by their peers outside alone** (the order the issue proposes): the object's 121 crossings stay 121 (+24 shared-endpoint), but they move: between the groups 98 to 34, inside the groups 23 to 87 (`platform` 36). The legs inside the container cross in the order the peers give. Bends 239 to 367, length 93,500 to 139,779. By reasoning (not proved): a pair of legs whose inner order (the leaf's rank) and outer order (the peer's place) disagree crosses once, inside or outside, so with one order per frame the count of such pairs is a floor; moving the first rank changes where they cross, not whether.
- **The order of the inner legs first, the peers among equal legs** (the form built): crossings 98 between groups to 65, inside groups 23 to 11, shared-endpoint 15 to 26. The ports stand together in the first rank, so the channel plan of the root sees them side by side, which is where the gain is.
- **Without the guard** (the option alone, the first rank always): the 15 views gave crossings 3186 to 3298, shared-endpoint 333 to 528, bends 3895 to 4047; crossings rose on `cloud-architecture` (30 to 43), `org-chart` (47 to 86), `workflow-dag` (529 to 542), `uml-class` (6 to 8) and `synthetic-2k` (2191 to 2299), bends on `network-vlan` (106 to 162). Hence the guard. Guarding by the published key alone was not enough either (`workflow-dag` 529 to 542 and `synthetic-2k` 2191 to 2299 won on an earlier objective, shared route pairs): the guard also requires that crossings plus shared-endpoint crossings do not rise.
- **A threshold on the number of side nodes** (the option only for containers with 4 or 8 and more side nodes): no threshold kept every view; dropped.

## Identity of the default path

Release `bench` (`--limit 100 --reps 1 --threads 1,4`, the 15 views) against `fingerprints-20261221-default-0.20.0-border-order.jsonl`: `benchmarks/fingerprint_compare.py` reports 14 views "metadata only" (geometry fingerprint equal, `candidatesEvaluated 1 -> 1`, `strategy keep-existing -> keep-existing`) and `layerweave-code` "input changed" (the local input drifted). The stored file was recorded at revision 31a70e53; the full-fingerprint difference was not traced to a commit between it and 73bb1daa (not run on a clean main build). With the option off the code path is the one of main: the new code runs only when `sideNodesByPeers` is set, and the option is omitted from the serialized options when off.

## Not done

- **The plan's channel crossing count with the drawn frame-port order** (the "if cheap" item): not built. The abstract plan counts 45 crossings where 121 are drawn; the change reaches into the plan's slot keys (`layered_plan`, `abstract_routing`) and was not cheap.
- `keepPortsOffCorners` arm (PR #1103 open).
