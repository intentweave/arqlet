# Explicit property index configuration (#344 item 7)

`{op: "index", keys: [...]}` builds the property indexes of the named node keys before the first query. This measures when
the work is done, not how much: the answers are those of the lazy path, byte for byte (tests `index_config::`).

Machine: Apple M3 (arm64), macOS 25.0.0, rustc 1.99.0, build `--release` (thin LTO), base revision `3cbf746` plus the
change of this branch (`index-config-344`). **The machine was loaded** (load average 24 to 29 during the run, other agents
building): absolute times are inflated and noisy; only the split between the two phases is of use. Single process, one
thread, p50 of 7 runs (`IC_RUNS=7`).

Driver: `IC_SIZES=10000,100000 IC_RUNS=7 cargo test --release -p arqlet-runtime --features query --test all index_config_bench -- --ignored --nocapture`
(`crates/runtime/tests/index_config.rs`). Synthetic graph (fixed arithmetic, no seed): 20 containers, n leaf nodes, 2n edges,
three properties per node (`loc` int, `tag` string, `ratio` float), imported with `{levelOfDetail: {depth: 0}}` and a view
limit of 1000, content by one `payload`. Query: `MATCH (m) RETURN m.id ORDER BY m.loc DESC LIMIT 3` with `plan: true`, the
first one after import and payload. Lazy: the query builds the structure (index, tree, row maps) and the index of `loc`.
Configured: `index(["loc"])` builds the same before the query. The two answers were compared as text in every run: identical
(steps included).

| nodes | first query, lazy | `index` op | first query after it |
| ---: | ---: | ---: | ---: |
| 10,000 | 2.4 ms | 3.5 ms | 0.4 ms |
| 100,000 | 118.4 ms | 105.2 ms | 22.0 ms |

Reading: the work moves from the first query to the `index` call (about 105 of 118 ms at 100k nodes); the first query then
takes 22 ms instead of 118 ms. The sum of the two (127 ms) is not below the lazy first query (118 ms) within the noise of a
loaded machine, so nothing is saved overall: the option only lets a host choose when the cost falls (for example while a
session is opened, before the user's first question). What remains in the first query after the build is not measured
apart (the query's own plan, the count of ignored content). A repeat on an idle machine is needed before the figures are
quoted as more than this.

Not measured: memory of the extra indexes (the same indexes the lazy path builds once the key is queried), the cost of `index` called again after a payload (the lazy path builds only when the key is queried), WASM.
</content>
