# Publish pointer and removed rollback copy (ADR 0041, steps a and b), 2026-12-09

Indicative only. Apple M3, shared machine, `--profile fast`. Load averages (1 min) at the start of each run: before 10 000: 25; after 10 000: 14; before 100 000: 12;
after 100 000: 10 (the machine was at 45 during part of the first run). Times in ms. Driver: `crates/runtime/examples/publish_pointer.rs`
(`--features query`), generated graph (roots of 10 nodes, seed fixed), one session of a `SharedSessionStore`, imported with `limit = min(nodes, 10000)`.
Before: revision `7c00e6c` (origin/main, the `RwLock` design); after: this branch. The same example file ran against both.
5 `change` and 5 `queryWrite apply:true` per run at 10 000 nodes (3 at 100 000); 20 (3) small reads (`details` of one node) beside a writer that
runs `change` back to back; "idle" is the same read with no writer. Very few samples: p50/max only mean something where the difference is orders of magnitude.

## Publish cost per write (review item 1)

`crates/runtime/examples/publish_cost.rs`, apple M3, `--profile fast`, load average about 20 to 28 (shared machine), 20 samples each, import
`limit` 10 000. "Deep copy" is what the first version of the pointer did per write (clone of the snapshot and the content); "publish" is the
revision as now built: the snapshot sits behind an `Arc` (`SnapSlot`) and publishing is a count.

| source nodes | view | deep copy p50 / max | publish p50 / max |
|---|---|---|---|
| 10 000 | whole | 3.98 / 12.03 ms | 0.0042 / 0.0060 ms |
| 100 000 | bounded at 10 000 | 18.42 / 91.41 ms | 0.0055 / 0.0812 ms |
| 1 000 000 | bounded at 10 000 | 16.35 / 29.87 ms | 0.0042 / 0.0201 ms |

The copy moves to the writer, and only where it changes the snapshot while a revision holds it (`Arc::make_mut`): an edit that builds a new snapshot
(the default patch) pays nothing extra, an in-place edit with a sole owner pays nothing, a contended in-place edit copies the view once. The query index
is copied on its first edit while a revision shares it (`Arc::make_mut` in `carry`; 108 MB at 1M in the ADR's table): a session whose readers keep a
revision alive pays that per write, a session without readers does not (the writer takes the revision out, see ADR section 3.2). Not measured here.
`Content.loaded` (demand-loaded marks) is still cloned deeply by `read_revision`; it is empty unless the host loads on demand.

## Small read while a write runs (what step a is for)

Note (decision 5, decided: readers never wait by default): this table was measured with the take-out gated off, which is now the default, so it reflects the default.

The four rows below were measured with the writer never taking the revision out (`set_in_place_from(usize::MAX)`, the first version's size gate
at a value above these sessions). The default is now to take the revision out for `patch`, `change` and `queryWrite` whenever nobody holds it and
nothing else shares the source, at any size (`IN_PLACE_FROM_NODES = 0`); a small read that arrives during such a write waits for it, as before this
change. A host that prefers readers that never wait sets the gate high and pays the copies named above. The wait is bounded by one request.


| view | build | idle p50 | during writes p50 | during writes max |
|---|---|---|---|---|
| 10 000 nodes, whole graph | before | 0.42 | 18 865 | 176 636 |
| 10 000 nodes, whole graph | after | 0.42 | 0.65 | 1.15 |
| 100 000 nodes, bounded at 10 000 | before | 0.003 | 110 710 | 145 294 |
| 100 000 nodes, bounded at 10 000 | after | 0.004 | 0.038 | 0.039 |

Before, the writer holds the session's write lock for a whole `change` (seconds: the layout of the view) and keeps the readers out; a back-to-back writer
starves them (the tens of seconds are the queue of writes ahead of the read, not one write). After, the read answers from the published revision and
does not wait. In the "after" runs one write overlapped the reads (`writesDuringReads` 1) as the reads are fast.

## Cost of `change` / `queryWrite` (step b)

| view | build | `change` p50 | `queryWrite` p50 |
|---|---|---|---|
| 10 000 nodes, whole graph | before | 14 428 | 12 192 |
| 10 000 nodes, whole graph | after | 9 544 | 11 687 |
| 100 000 nodes, bounded at 10 000 | before | 12 645 | 7 530 |
| 100 000 nodes, bounded at 10 000 | after | 5 840 | 11 502 |

These do not show a gain from step b, and they are not a clean comparison (load differs between runs by a factor of two or more, 3 to 5 samples). The
cost is the layout of the view after every write (seconds with this graph), not the copy of the source; the rollback copy that step b removes costs a
copy of the snapshot's view-sized parts and, above all, keeps the patch off the in-place path, which saves the O(source) copy of the source graph and
index (5 to 16 ms at 1M in `patch-in-place-20261207.md`). A measurement that isolates it needs a view whose layout is cheap (a small view over a large
source), which the bounded path does not allow yet: a bounded view (`fullGraph`) still takes the rollback copy and the old path (#487, step e).
The in-place path is shown by test (`a_change_with_a_sole_owner_takes_the_in_place_path`), not by these numbers.

## Batch writes on a shared session (#493 with ADR 0041 (a))

`cargo run --profile fast -p arqlet-runtime --example batch_bench -- 100000 1000,10000 1000` against the same with `SHARED=1` (the
requests go through `SharedSessionStore::run`; the driver's request serialisation and answer parsing are inside the timing).
Same machine and build, 100000 nodes, indicative (the machine was loaded), per write by kind, from 10000 writes of an aborted batch:

| kind | alone, us | shared, before the fix, us | shared, us |
|---|---|---|---|
| add_node | 0.81 | 906 | 4.1 |
| add_edge | 1.04 | 1351 | 4.4 |
| set_property | 1.20 | 964 | 3.9 |
| delete_edge | 0.92 | 956 | 3.3 |

The first shared run weighed the whole session again after every `batch write` (about 1 ms at 100k nodes): `batch` was not
among the requests that leave the weight as it was. `write` and `abort` now do (`keeps_weight`). The remaining 2 to 3 us are the
store's lock, book and key checks plus the driver's JSON text. `begin` costs about 1 ms (it weighs, and may make the id tables), a
commit of 1000 or 10000 writes 62 and 95 ms shared against 57 and 83 ms alone. `batch` stays out of the in-place list of `run`.

## Copy cost of the default (writes beside the revision, decision 5)

`crates/runtime/examples/write_beside.rs`: 20 `change` writes (one node, one edge, `scene: false`) on a fresh session, the default (copy on write
beside the published revision) against `set_in_place_from(0)` (no reader holds the revision, so it is taken out where the source is whole).
Apple M3, `--profile fast`, loaded machine, p50 / max in ms, `limit` min(nodes, 10000):

| nodes | default beside | take-out | takes |
|---|---|---|---|
| 10000 (whole) | 429.9 / 482.1 | 426.4 / 429.8 | 19 of 20 |
| 100000 (bounded) | 1412 / 2041 | 1398 / 1438 | 0 |
| 1000000 (bounded) | 1622 / 1890 | 1561 / 3620 | 0 |

A write is layout-dominated; the extra copy of the default is about 3.5 ms (0.8 percent) at 10k, where the take-out applies. The bounded sizes never
take the revision out (the source graph is shared), so both columns run the same path and the differences (14 and 60 ms) are noise. The publish
itself costs about 0.004 ms (table above). The copy a first query-index edit makes (`Arc::make_mut` on the CSR) is not in these numbers.
