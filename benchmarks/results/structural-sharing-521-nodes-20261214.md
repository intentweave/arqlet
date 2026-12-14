# Node list shared as a whole on the unbounded path: writes that leave the nodes alone (#521, slice 1), 2026-12-14

Driver: `crates/runtime/examples/regress_551.rs`, new scenario `edges` (`regress_551 180000 400000 7 edges`): `patch` that adds 10
edges between existing nodes, `layout: now` and `layout: defer`, session in the default `copy` mode, synthetic graph of #551 (180 000
nodes, 400 000 edges, seed 551), default options. `cargo build --release --locked -p arqlet-runtime --example regress_551`.
Base = `origin/main` d1a5055f plus the driver; new = base plus this change. Three rounds, binaries interleaved, p50 of 7 repetitions.

Machine: Apple M3, macOS (Darwin 27.2), `release` profile. The machine was shared and heavily loaded (1-minute load 21 to 33 on
the rounds), so wall times are not comparable between rounds and are not claimed; the figure is instructions retired of the process
(`proc_pid_rusage`, millions per call), which agrees between rounds to within 1.5 %. Thread CPU time (ms) is given for orientation.

| Operation | base Minstr | new Minstr | change | base CPU ms | new CPU ms |
|---|---|---|---|---|---|
| `patch` add 10 edges, `now` | 1 491 / 1 487 / 1 513 | 1 234 / 1 253 / 1 248 | -16.6 % | 117.5 / 111.1 / 117.5 | 113.0 / 107.3 / 105.6 |
| `patch` add 10 edges, `defer` | 899 / 896 / 894 | 658 / 660 / 659 | -26.5 % | 48.7 / 47.1 / 44.9 | 34.6 / 36.5 / 35.3 |

Operations that touch nodes are unchanged (they still copy the list once; first-run table, two rounds each, base / new): `patch` add 10
nodes `now` 909 / 902, add 1 000 `now` 956 / 956, add 10 `defer` 325 / 333, add 1 000 `defer` 368 / 366, `changeNodes` 10 labels `now`
912 / 910, `defer` 327 / 327.

## What changed

`Graph::nodes` is a `SharedVec<Node>` as `Graph::edges` already was: a clone of the graph shares the node list, and the list is
copied by the first write that touches it. A patch of edges only (new edges, `changeEdges`, `removeEdges`, memberships) no longer
copies the 180 000 nodes of the revision a reader holds. The incremental path no longer extends the list with an empty patch list
(an empty extension copied a shared list), and `Graph::shrink_to_fit` trims the node list only when nothing shares it. Serialization
is the plain list, so documents and snapshots are unchanged.

This is slice 1 of the unbounded path. A write that adds or changes nodes still copies the whole list (O(N)); making that O(change)
needs the chunked list (`ChunkedVec`, as on the bounded path) behind the unbounded source, which in turn needs a view that is not the
source itself (layout reads a `Graph` of `Vec`s). Left for #580 and #528.
