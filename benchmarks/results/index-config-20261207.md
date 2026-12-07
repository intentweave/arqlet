# Explicit property index configuration (#344 item 7)

`{op: "index", keys: [...]}` builds the property indexes of the named node keys by that request only. A request that drops the
query store (toggle, reveal, refine, release, import, load) builds nothing; the next `query` makes the configured indexes
through the lazy path's code. This measures when the work is done, not how much: the answers are those of the lazy path, byte
for byte (tests `index_config::`).

Machine: Apple M3 (arm64), macOS 25.0.0, rustc 1.99.0, build `--release` (thin LTO), base revision `6f9f0fd` plus the rework
of this branch (`index-config-344`). The machine was shared with other builds (load average 20 to 30 at the start of the
run, lower during it): treat absolute times as noisy; the first version of this file, taken under heavier load, measured a
first query of 118 ms at 100k nodes where this run measured 28.7 ms. Single process, one thread, p50 of 7 runs
(`IC_RUNS=7`).

Driver: `IC_SIZES=10000,100000 IC_RUNS=7 cargo test --release -p arqlet-runtime --features query --test all index_config_bench -- --ignored --nocapture`
(`crates/runtime/tests/index_config.rs`). Synthetic graph (fixed arithmetic, no seed): 20 containers, n leaf nodes, 2n edges,
three properties per node (`loc` int, `tag` string, `ratio` float), imported with `{levelOfDetail: {depth: 0}}` and a view
limit of 1000, content by one `payload`. Query: `MATCH (m) RETURN m.id ORDER BY m.loc DESC LIMIT 3` with `plan: true`.
Configured: `index(["loc"])` (only the key the query reads). Every answer of the two sessions, including the step counts, was
compared as text in every run: identical.

First query after import and payload:

| nodes | first query, lazy | `index` op | first query after it |
| ---: | ---: | ---: | ---: |
| 10,000 | 1.5 ms | 1.5 ms | 0.2 ms |
| 100,000 | 28.7 ms | 25.1 ms | 4.3 ms |

Cost per interaction afterwards (same sessions; the toggle of a container, the query after it, a one-node patch, the query
after it), p50 ms:

| nodes | variant | toggle | query after | patch | query after |
| ---: | --- | ---: | ---: | ---: | ---: |
| 10,000 | lazy | 6.9 | 1.5 | 9.0 | 0.0 |
| 10,000 | configured | 7.0 | 1.6 | 8.9 | 0.0 |
| 100,000 | lazy | 115.1 | 29.1 | 140.0 | 0.1 |
| 100,000 | configured | 114.8 | 29.6 | 139.9 | 0.1 |

Reading: the work moves from the first query to the `index` call; the sum (29.6 ms at 100k) is not below the lazy first query
(28.7 ms). A toggle and a patch cost the same with and without the setting (they build nothing; a toggle drops the store, so
the query after it rebuilds it, as the lazy session's does, and the configured keys with it: here the one key the query reads,
so no difference shows). With configured keys the query does not read, the query after a toggle also builds them: that is the
extra cost the setting chooses, proportional to nodes times keys, not measured apart here.

Not measured: memory of the indexes of unqueried keys, the cost of several keys, WASM, an idle machine (repeat before
quoting more than this).
