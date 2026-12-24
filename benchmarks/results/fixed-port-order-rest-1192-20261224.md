# Fixed port order, the rest (#1192), 2026-12-24

Option `orderByFixedPorts` (off by default), follow-up of `fixed-port-order-1136-20261222.md`. Machine: Apple M3, macOS, loaded while measuring (1-minute load 10 to 20); crossings, bends and hits do not depend on load. Build: `fast` profile, base revision ae6a0322 plus this change. No seed (deterministic). Numbers are `shared-endpoint crossings / crossings / bends` of `published_metrics`, from the tests in `crates/runtime/tests/fixed_port_order.rs` (requests through `dispatch`, 12 sources or 5 sources x 3 ports, scrambled port offsets).

| case | off | on |
|---|---|---|
| back edges into the trailing ports (`orientationBackEdges`), plain box | 0 / 0 / 22 | 0 / 0 / 22 |
| back edges into the trailing ports, open container | 30 / 0 / 24 | 0 / 0 / 24 |
| turned plain box (mirror, rotate 90, 180, 270) | 0 / 0 / 22 | 0 / 0 / 22 |
| row ports (12 rows), plain box | 0 / 0 / 22 | 0 / 0 / 22 |
| row ports (12 rows), open container | 30 / 0 / 24 | 0 / 0 / 24 |
| 1 source into 3 ports (reverse order) of an open container | 3 / 0 / 6 | 0 / 0 / 6 |
| 5 sources x 3 ports, open container | 45 / 0 / 30 | 10 / 0 / 30 |

Findings:

- Back edges already followed the fixed order (the cycle break stores the link the other way round, which `fixed_ends` handles). A turned box needs nothing: a container refuses `nodeOrientation`, and a plain box with ports already has its column in their order by default, so no graph exists where the order alone decides. Both are kept as regression tests.
- Row ports: the offset is the middle of the row within the stacked rows (the node's height is not known at that point; only the order counts). 30 crossings at the container fall to 0.
- Fan-out: the order of the ports at one source came from the plan's border nodes of the container, which link to nothing inside and so were in id order, and from `plan_port_offsets` (ties by edge id). Border nodes of edges that end at the container itself now take the order of the declared offsets, and edges that reach the same element leave in the order of the declared ports at the other end. One source: 3 to 0. Five sources: 45 to 10 as before; the remaining 10 are the vertical tracks of one channel: in one source group (e00) the tracks run 228, 252, 246 where the ports need decreasing x, because the track assignment of the shared channel weighs the other groups' conflicts first. That is a routing building block (track order for edges of one source against a shared channel), not rank or port order, and is not done.
- Reversed flows (right to left, bottom to top) are not read: they need single pass for reversed flows with ports, #1212. The test `reversed_flows_follow_the_fixed_ports_too` stays as `#[ignore = "#1212"]`.

Default fingerprints: the 15 views declare no ports and the option is off by default; every changed code path is behind `order_by_fixed_ports`. `GOLDEN` in `crates/runtime/tests/incremental_patch.rs` stays green (see the test run of the change). The benchmark fingerprint run was not repeated.
