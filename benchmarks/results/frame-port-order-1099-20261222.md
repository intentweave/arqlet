# Frame-port order and channel tracks on the demo object (#1099), 2026-12-22

No engine change came out of this measurement (see "Result"). The numbers locate the crossings of the object's open drawing.

Machine: Apple M3, macOS. Build: release (`cargo build --release -p arqlet-runtime --bins`), revision 71056363 (main, clean tree). Load: the machine was shared; the 1-minute load average was 60 to 210 during the runs, so the times in the `.jsonl` are not comparable (crossings, bends and hits do not depend on load). Seed: none (deterministic). Input: `apps/demo/data/arqlet-object.json` (49 nodes, 74 edges), `import` with limit 100; the folded drawing is `toggle` with `containers: "all", to: "collapsed"` on that snapshot. The 15 views are those of `benchmarks/eval/ports-tracks-gate.mjs` (limit 100, import and refine).

Arms: `off` (defaults); `p1072u` = `alignPorts`, `orderPortsByApproach`, `spreadPorts`, `separateTracks`, `uncrossTracks`; `bundles` = `p1072u` plus `trunks: "ports"` and `bundleLabels` (the options of #1036/#1040). Crossings are the metric's `crossings` (shared-endpoint crossings in the next column).

## The object

| arm | drawing | crossings | shared | bends | hits | issues | close port pairs | near-parallel runs |
|---|---|---|---|---|---|---|---|---|
| off | open | 121 | 15 | 239 | 0 | 0 | 70 | 91 |
| off | folded | 1 | 2 | 52 | 0 | 0 | 53 | 32 |
| p1072u | open | 121 | 10 | 223 | 0 | 0 | 19 | 49 |
| p1072u | folded | 1 | 2 | 52 | 0 | 0 | 48 | 33 |
| bundles | open | 121 | 10 | 227 | 0 | 0 | 14 | 44 |
| bundles | folded | 1 | 0 | 50 | 0 | 0 | 37 | 22 |

## The 15 views (sum of crossings plus shared-endpoint crossings, import = refine)

| arm | crossings + shared | shared | bends | hits | close | runs | jogs |
|---|---|---|---|---|---|---|---|
| off | 3186 | 333 | 3895 | 0 | 994 | 1605 | 242 |
| p1072u | 3105 | 269 | 3571 | 0 | 514 | 1045 | 79 |
| bundles | 4191 | 1336 | 3599 | 0 | 288 | 636 | 112 |

(`bundles` counts the lines that bundled edges share as shared-endpoint crossings.)

## Where the 121 crossings of the open drawing come from

Counted from the drawn routes (arm `p1072u`, same 121 in every arm), by where the crossing lies:

| kind | crossings |
|---|---|
| inside a group | 23 |
| in the channels between the top-level groups | 98 |
| at a group frame (within 24 units of the border) | 0 |

Of the 98 between groups, 75 are between two routes that leave or enter the same top-level group (50 at `platform`, 10 `orders`, 7 `money`, 6 `edge`, 2 `catalog`), 19 between two routes of the same pair of groups, and only 4 between routes of four different groups.

The abstract plan (`abstract_routing::build`, the channel's lanes in plan order) counts 45 crossings (root channels 35, inside groups 10). Taking the frame ports of a group in the order they are drawn (rank of the inner leaf first, then the place of the other end; a temporary change to the key of the port slots, not kept) the same plan counts 120, the drawn 121. The drawing is therefore faithful to the plan, and the track order of the channels is already the best for the ports as drawn: with that key the drawn crossings did not change at all (121 in every arm).

## Result

- The crossings are not caused by the track order of the channels nor by the order of the frame ports in a channel. They come from the order of the frame ports itself: in a container across the flow (every group of the object is vertical in a horizontal root) the side nodes of the edges that enter it sit in the rank of their leaf (`lib.rs`, side nodes at `ranks[child] - 1`), so the ports along its side are ordered by the inner rank first (`layered_plan`, rank-major) and by the peers outside only inside one rank (`borderOrderByPeers`). The root ordering sees one chain (a dummy per pair of elements) for all the edges of a pair of groups, so it cannot interleave them as the inner ranks require. At `platform`, 22 edges from `money`, `orders`, `edge` and `catalog` alternate along its left side (rank 0: `e52 e51 e62 e44 ...`, rank 3: `e57`), and every pair that alternates crosses (for instance `e52` ledger to audit against `e57` jobs to invoice).
- The folded drawing has 1 crossing and 2 shared-endpoint crossings in every arm, so on this build there is no crossing of two routes that leave one side of a box and could be exchanged to remove here. `portBundles` (`trunks: "ports"`) takes the shared ones to 0 and the close port pairs from 48 to 37.
- Next step (not built, it is a placement change): let the side nodes of a container across the flow take the first rank (the last for leaving edges) as the border nodes do with `sharedBorderRanks`, ordered by the places of their peers outside, so the frame order follows the other ends; the inner leg then runs as a long edge, which costs inner crossings and space. Gate it behind an option and judge it with the gate above (crossings before bends) and the abstract count of the plan, which now sees the crossings of the frame order before routing.
