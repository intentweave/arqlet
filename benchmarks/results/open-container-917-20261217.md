# Opening a large collapsed container (#917): before

Status: BEFORE numbers only. The fix (reuse of the area layout's routes in `crates/layout/src/make_room.rs`) and its acceptance tests
(`crates/runtime/tests/open_container.rs`) are written but were not built or run: the machine was too loaded (load average 40 to 75)
for the `--profile fast` test build to finish. After numbers, the fingerprint gate and the parity run are open.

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
