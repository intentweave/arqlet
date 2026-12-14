# ADR 0053 slices 1 and 2: the source as a `Whole` (no change expected), 2026-12-14

Driver: `crates/runtime/examples/regress_551.rs`, `regress_551 180000 400000 7` (all operations), session in the default `copy` mode, synthetic graph of #551
(180 000 nodes, 400 000 edges, seed 551), default options. `cargo build --release --locked -p arqlet-runtime --example regress_551`.
Base = 666fa1a8 (#521 slice 1, node list shared); new = base plus `ViewStructure.source` and `Applied.source` as `Whole` (`Flat`).
Three rounds, binaries alternated, p50 of 7 repetitions.

Machine: Apple M3, macOS (Darwin 27.2), `release` profile, shared and loaded (1-minute load 9 to 30). Wall time is not claimed; the figure is instructions
retired of the process (`proc_pid_rusage`, millions per call), which agrees between rounds to within 0.5 %.

| Operation | base Minstr (3 rounds) | new Minstr (3 rounds) |
|---|---|---|
| import | 3056 / 3055 / 3055 | 3056 / 3056 / 3062 |
| layout | 601 / 599 / 599 | 600 / 601 / 601 |
| `patch` add 10 nodes, `now` | 907 / 907 / 908 | 908 / 909 / 909 |
| `patch` add 1 000 nodes, `now` | 959 / 957 / 960 | 957 / 960 / 955 |
| `patch` add 10 nodes, `defer` | 329 / 329 / 329 | 328 / 328 / 328 |
| `patch` add 1 000 nodes, `defer` | 373 / 380 / 375 | 378 / 378 / 378 |
| `changeNodes` 10 labels, `now` | 917 / 917 / 917 | 917 / 917 / 916 |
| `changeNodes` 10 labels, `defer` | 333 / 334 / 333 | 333 / 334 / 333 |
| `patch` add 10 edges, `now` | 1244 / 1245 / 1246 | 1245 / 1245 / 1244 |
| `patch` add 10 edges, `defer` | 660 / 660 / 661 | 660 / 660 / 661 |
| diff, 1 000 edges removed and back | 5899 / 5894 / 5898 | 5894 / 5899 / 5890 |

Every operation agrees to within 1 % (the largest spread, add 1 000 nodes `defer`, 373 to 380, is inside the base's own rounds): no regression. The source is
still the flat `Graph` (`Whole::Flat`), so none is expected; this is the base for slice 3 of ADR 0053.
