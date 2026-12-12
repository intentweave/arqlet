# Cost of the session byte cap on a patch loop (#590, review of #594 item 2), 2026-12-12

Driver: `crates/runtime/examples/cap_cost.rs` (provisional, measures only), `cargo build --release -p arqlet-runtime --example cap_cost`,
run as `target/release/examples/cap_cost 100000 9`. Raw lines: `session-cap-cost-20261212.jsonl`.

Two resident sessions of one `SharedSessionStore` (`Writes::Copy`) hold the same synthetic graph: 100 000 nodes in containers (roots of
1 000 nodes, fan-out 8), 200 000 edges (mostly local), seed 590; `import` with `limit` 10 000 and `levelOfDetail.depth` 0, laid out.
One is uncapped, the other capped with a cap it never reaches (`u64::MAX / 4`), so that every growing request takes the capped path:
backup of the snapshot, content, change log and pending layout, `model_session()` over the whole session, undo not taken. Each
request is sent to both sessions in turn (the order alternates), 9 repetitions per operation, p50. The model of the capped path walks
the source graph, content and routes (O(graph)), as does the patch itself on the copying path.

Machine: Apple M3, release build (thin LTO, as `[profile.release]`), `CARGO_BUILD_JOBS=2`. The machine was heavily loaded (1-minute load
between 22 and 54): **wall time is not comparable, the instructions retired (`proc_pid_rusage`, millions per call) are the figure to
read.** Revision: `e84c9332` (PR #594) with the fixes of its review (the commit that adds this file).

| Operation | uncapped MInstr (ms) | capped MInstr (ms) | difference in instructions |
|---|---|---|---|
| `patch` add 10 nodes, `layout: now` | 16 958 (1 522) | 16 924 (1 579) | -0.2% |
| `patch` add 10 nodes, `layout: defer` | 223 (16.9) | 260 (17.5) | +37 M (+17%) |
| `patch` add 1 000 nodes, `layout: now` | 17 122 (2 330) | 17 105 (2 121) | -0.1% |
| `patch` change 10 labels, `layout: now` | 16 971 (1 993) | 16 975 (1 658) | 0% |

Reading: the bookkeeping of the cap is lost in the layout of a patch with `layout: now`; with `layout: defer`, where the patch itself is
cheap, it adds about 37 M instructions (about 0.5 ms of wall time at this load) to a request of 223 M, for a graph of 100 000 nodes.
No incremental model and no change of the change-log backup were made: the log's groups are behind an `Arc`, so a backup copies at most
1 000 pointers. Limits of this measurement: one graph shape, one machine, one load; content with many property cells, or a session with
many routes, costs more in proportion to what the model counts.
