# Opening a large collapsed container (#917): before and after

Status: before and after. The first table is the measurement before the fix on the generator network; the second compares main
and the fix on the network of the acceptance test, same machine, same session.

Machine: Apple Silicon Mac (macOS), heavily loaded (load average 40 to 75), single runs, wall time of the whole `layout-command` process.
Build: `cargo build --release -p arqlet-runtime --bin layout-command` at the revision of origin/main 0edb0c2b (engine 0.18.0).
Input: `benchmarks/bus_network.py` (style bar, 8 members, seed 885) with all nodes under one container `C`, imported collapsed
(`levelOfDetail: {depth: 0}`), then `toggle C`; the fresh import is the same graph without `levelOfDetail`. 400 buses = 3,178 nodes.

| request | wall time | layout phase |
|---|---|---|
| fresh import, 400 buses, opened | 0.37 s | 0.31 s |
| `toggle C`, default options | 0.37 s (same boxes and routes as fresh) | |
| `toggle C` with `start: {carry: true}` | 5.44 s | 0.27 s ("made room, 0 of 1 boxes moved, 3975 routes made again") |
| same with 12 neighbouring containers wired to C | 9.41 s | 0.31 s ("3987 routes made again") |

Finding: the plain toggle already costs about a fresh import (no local-toggle attempt on bus views, so it lays the view out whole). The
slow open is the carry path (`make_room`): the area layout is a full layout, then all its routes are discarded and routed again by the
channel router's local transaction (about 1.3 ms per route against about 0.1 ms per route in a fresh layout).

## After: main against the fix, same machine

Machine: Apple M3 (macOS), loaded (load average 26 to 44), release build (`cargo test --release`), best of three runs in one process,
wall time of `dispatch`. Input: the network of `crates/runtime/tests/open_container.rs` (400 buses, 3,601 nodes, all in container
`C`), imported collapsed (`levelOfDetail: {depth: 0}`), then `toggle C` with `start: {carry: true}`; the fresh import is the same
graph opened. Revisions: main 1d47a7e1 (engine 0.18.0 plus a test-only change) and branch `open-container-917` at 5761bd82.

| request | main | fix |
|---|---|---|
| `toggle C` with `start: {carry: true}`, 400 buses | 4.15 s | 0.50 s |
| same with four neighbouring containers wired to `C` | 4.13 s | 0.50 s |
| fresh import of the opened view, 400 buses | 0.28 s | 0.32 s |

Routes made again by the toggle (deterministic, acceptance test): 298 of 298 on main against 4 with the fix (30 buses), 302 against
the edges that cross the border with neighbours. The open with carry costs about 1.6 times a fresh import (it keeps every box the
container does not touch); the default toggle without `start` is unchanged and costs about a fresh import.

Gates: default fingerprints 14 identical, 1 input changed (layerweave-code drift), against
`fingerprints-20261216-default-0.18.0.jsonl`; parity 255 of 255 identical (fast profile); layout and runtime tests (fast; the new
tests also in debug).
