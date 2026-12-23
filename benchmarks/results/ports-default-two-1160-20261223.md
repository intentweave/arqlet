# `spreadPorts` and `keepPortsOffCorners` on by default (#1160)

Machine: Apple M3, macOS, release builds (`cargo build --release -p arqlet-runtime --bins --features benchmark-timings`). Revision: `ports-cheap-1160` (b0f11667, PR #1172 still open when measured; it holds the local move check) plus the change of this branch. Load average 50 to 210 while measuring (other jobs on the machine): instruction counts do not depend on it, wall times are not used. `layerweave-code` is the local input of the day (not comparable to earlier files).

## Quality gate (15 views, limit 100, import; refine gives the same totals)

`node benchmarks/eval/ports-tracks-gate.mjs --arm spread='{"spreadPorts":true}' --arm corners='{"keepPortsOffCorners":true}' --arm both='{"spreadPorts":true,"keepPortsOffCorners":true}'`, rows in `ports-default-two-1160-20261223.jsonl`. Arm `off` = the default before this change (`alignPorts` on).

| arm | crossings | shared-endpoint | bends | hits | close port pairs | near-parallel runs | jogs | corner ports | geometry issues |
|---|---|---|---|---|---|---|---|---|---|
| align only (current default) | 2836 | 309 | 3567 | 0 | 874 | 1597 | 80 | 199 | 0 |
| spread | 2836 | 309 | 3567 | 0 | 513 | 1486 | 80 | 280 | 0 |
| corners | 2836 | 308 | 3567 | 0 | 821 | 1547 | 80 | 30 | 0 |
| both | 2836 | 308 | 3567 | 0 | 490 | 1458 | 80 | 36 | 0 |

Per view and stage (import and refine, 30 rows per arm): no arm has more crossings (with or without a shared end node) or more bends than the default on any view; 0 line-node hits and 0 geometry issues everywhere. `spreadPorts` alone raises the corner ports (199 to 280) and `keepPortsOffCorners` alone leaves most close pairs (874 to 821); together they pass the gate and are better on close pairs (490), near-parallel runs (1458) and corner ports (36) than either alone, so both are switched.

## Cost (import instructions, `/usr/bin/time -l target/release/layout-command`, one `import` request; median of 3, view 1000 one run)

Base = `alignPorts` only (the default before), new = `alignPorts` + `spreadPorts` + `keepPortsOffCorners` (the new default).

| view | base (M instr.) | new (M instr.) |
|---|---|---|
| cloud-architecture | 98 | 108 |
| activity-order | 74 | 83 |
| deployment-cluster | 141 | 155 |
| state-order | 31 | 33 |
| state-tcp | 35 | 38 |
| workflow-dag | 476 | 500 |
| arqlet-pipeline | 67 | 75 |
| org-chart | 177 | 203 |
| uml-class | 68 | 70 |
| er-diagram | 38 | 39 |
| bpmn-pools | 55 | 60 |
| network-vlan | 72 | 82 |
| petri-net | 64 | 71 |
| layerweave-code | 748 | 808 |
| synthetic-2k | 1234 | 1332 |
| sum | 3378 | 3657 |

Ratio over the 15 views: 1.083.

| synthetic-2k view | base | new | ratio |
|---|---|---|---|
| 100 | 1233 | 1331 | 1.08 |
| 300 | 3244 | 3640 | 1.12 |
| 1000 | 17237 | 20181 | 1.17 |

The target was at most 1.15 times at view 1000: it is 1.17 (one run; the ratio grows with the view, 1.08, 1.12, 1.17). Slightly over, reported and switched on the owner's decision.

## Fingerprints (release `bench`, 15 views, limit 100, threads 1 and 4, `threadsIdentical` on every view)

- `fingerprints-20261223-default-0.21-ports-default-two.jsonl`: the new default. Against `fingerprints-20261223-default-0.21-align-ports.jsonl`: 13 views geometry changed, er-diagram and uml-class identical.
- `fingerprints-20261223-spread-corners-false-0.21.jsonl`: `spreadPorts: false, keepPortsOffCorners: false`. Against the align-ports file: 15 of 15 "metadata only".

## Tests

Recorded output re-recorded (the intended change): `incremental_patch::without_the_option_the_answer_is_the_one_main_gives` (first and second golden fingerprints), `evict_patch_path::removals_answer_as_with_the_whole_previous_drawing` ("evict default" export hash only; the answer hash is unchanged, the export carries the options). Rewritten for the new default: `port_tracks` (`three_options_are_on_by_default_and_off_is_written`, `import` helper), `port_corners` (`on_is_the_default_and_off_is_written`, the quality test compares default against `keepPortsOffCorners: false`). Tests about other behaviour got `spreadPorts` and `keepPortsOffCorners` false next to `alignPorts` false: runtime lib (`components`, publication tests), `holding`, `layered_construction`, `octilinear_nested`, `organic_fallback`, `port_bundles`, `side_nodes`, `region_ports`, `single_pass`. Parity case `import bpmn-pools, spread ports and corners off`.

Findings, not fixed here: `region_ports::edges_leave_a_region_through_ports_on_the_sides_of_the_flow` (strategy tree: "out0 passes the left side", no route vertex on the region's side line) and `single_pass::rounded_orthogonal_routing_is_drawn_by_single_pass_on_the_same_routes` (plain and rounded routing no longer give the same routes: e1 first segment y 167 vs 171) fail with the new default; both pin other behaviour and run with the options off. The second shows the two options act differently on a rounded-routing graph than on the plain one.
