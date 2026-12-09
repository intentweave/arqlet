# Revisions: publishing with marks (#508) and the take-out of the edit (#507), measurements, 2026-12-10

Provisional, indicative. Driver `crates/runtime/examples/revisions_take_out.rs` (raw lines: `revisions-take-out-20261210-100k.jsonl`,
`revisions-take-out-20261210-1m.jsonl`). `cargo build --profile fast -p arqlet-runtime --example revisions_take_out`, rustc 1.99.0,
Apple M3 (8 cores), macOS, base commit a7af829 plus the #508 change. Graph and bounded import of `write_bounded` (10 modules, N leaves,
2.2 edges per leaf, `limit 1000`, view of 1010 nodes and about 1010 edges, seed 493), imported into a `SharedSessionStore` session.
`change` of one node and one edge, `scene: false`, one request each.

**The machine was heavily loaded: 1-minute load 120 to 150 during all runs, so every time is only indicative (the same write ranges
from 1.0 s to 1.7 s between runs at 100k).** Each line carries the **instructions retired** by the process per sample
(`proc_pid_rusage`, `ri_instructions`; it includes the helper threads, which do next to nothing), which hold under load; the shares below
are shares of instructions. Samples: 10 at 100k, 5 at 1M (20 for the payload line). No optimisation claim is made from the times.

## #508: marks of on-demand loading in a revision

`Content.loaded` was `Option<Loaded>`, so `read_revision` (every publish) and `Content::marks` (every `payload` write, whatever it
marked) deep-cloned it. Measured with row marks on N/10 nodes (100k marks at 1M):

| size | marks | heap | deep clone (before: per publish and per payload write) | `Arc` clone (now) | publish as built (now) |
|---|---|---|---|---|---|
| 100k | 10 000 | 0.5 MB | 0.24 ms | under 0.001 ms | 0.003 ms |
| 1M | 100 000 | 5.4 MB | 2.6 ms | under 0.001 ms | 0.002 ms |

The 100k row uses 10k marks and the 1M row 100k (row marks on one tenth of the nodes), as in the "marks" column.

So before the change a publish with 100k marks cost about 2.6 ms (the 0.002 ms publish plus one deep clone), O(marks), and with a
partial-graph session (#446 to #448) the marks grow with what was loaded. Now it is a count. The "before" figures are the measured deep
clone added to the measured publish, not a run of the old build. A `payload` write with marks and no new mark (`payload_set_with_marks`,
one property set): 0.7 ms p50 at 100k, 26 ms p50 at 1M (4.3e6 and 4.1e7 instructions; the 1M figure is dominated by the content write
itself on a loaded machine, not by the marks, which are no longer cloned).

## #507: where a write on a shared session spends its time

Instructions per write (p50 of the time in brackets, load 120 to 150, so only the instructions mean something):

| write | 100k | 1M |
|---|---|---|
| beside the revision (default) | 2.76e9 (1.39 s) | 9.65e9 (3.28 s) |
| beside, a reader holds the revision | 2.75e9 (1.73 s) | 9.55e9 (1.79 s) |
| `set_in_place_from(0)`, nobody holds the revision | 1.99e9 (0.98 s) | 2.01e9 (0.28 s) |
| `set_in_place_from(0)`, a reader holds the revision (the writer falls back to beside; 0 of 10 and 0 of 5 writes were taken out) | 2.75e9 (1.33 s) | 9.49e9 (1.61 s) |
| beside, with the scene in the answer | 2.92e9 (1.44 s) | 9.78e9 (2.07 s) |

Where the copy falls (phase marks of the engine, mean ms per write; they sum to the load-inflated times above):

| | 100k beside | 100k in place | 1M beside | 1M in place |
|---|---|---|---|---|
| `stage.whole` (copy of the whole graph and its validation) | 271 (clone 12, validate 191) | 0 | 2065 (clone 132, validate 1607) | 0 |
| `stage.bounded` (the in-place edit) | 49 | **0.014** | 264 | **0.010** |
| `stage.snapshot_clone` | 3.5 | 0 | 0.7 | 0 |
| `layout.restrict` and `patch.selection` | 29 | 0 | 148 | 0 |
| `layout.view` (layout of the 1010-node view) | 1019 | 962 | 444 | 289 |

The parts of a copy of the snapshot (`Snapshot::clone`, p50 of 10, `snapshot_copy` lines): whole snapshot 1.0 to 1.2 ms and 1.4e7
instructions at both sizes; of that the layout structures (`layered_plans` 0.5 to 1.0 ms, `resolved_ports` 0.2 ms), the view's graph
(0.1 ms), `boxes`, `routes` and `boundary_crossings` (under 0.1 ms each). The scene is not stored in the session; building it for
the answer costs about 1.6e8 instructions (6 %) at 100k and 1.2e8 (1 %) at 1M. `Content` and the revision itself are a count (publish
0.002 to 0.003 ms). The whole source graph behind `full_graph` (an `Arc` in the snapshot, so not part of the snapshot copy) costs
1.4e8 instructions (31 to 45 ms) to copy at 100k and 1.4e9 (109 ms) at 1M.

**Findings.**

1. The layout structures and the snapshot are **not** a real share of a write beside the revision: 1.4e7 instructions against 2.8e9 at 100k
   (0.5 %) and 9.7e9 at 1M (0.15 %). The share that a revision costs is the **copy and validation of the whole source graph**
   (`stage.whole`): 28 % of the instructions of a write at 100k and 79 % at 1M, because the revision holds `full_graph`, so the bounded
   in-place path (`patch/bounded.rs`, #516) does not apply and the write takes the copying path. That is the structural sharing of
   `full_graph` (#521, ADR 0041 step d/e), not a take-out of the edit.
2. What is left in place is the layout of the view: 1.0 s at 100k (loaded), 0.29 s at 1M, O(view), the same with and without a
   revision.
3. **Reader wait** (a reader arrives 3 ms into a `change` and asks for any shared read; p50, load 130 to 140): by default 0.002 to
   0.003 ms (never waits). With `set_in_place_from(0)` it waits for the rest of the write: **1213 ms at 100k (write 1217 ms) and
   250 ms at 1M (write 254 ms)**, max 1.3 s and 0.27 s. The edit itself is 0.01 ms of that (`stage.bounded`); the rest is the layout.
   A take-out of the edit alone would cut the wait to the order of that edit (milliseconds, under the take-out lock), if the layout
   could then run beside a published revision.
4. With a reader holding the revision the take-out never applies (0 writes taken out), so a host that opts in pays the copy exactly
   when readers are present. The default and the opt-in cost the same there.
