# Memory of the union scope against two single-lens sessions (ADR 0055 L3, #726; decides 6.1, provisional)

Machine: Apple M3 (arm64), 8 cores, macOS 27.2, rustc 1.99.0. A shared machine, load average 25 to 50 during the runs. The figures are
byte counts (estimates of the engine's `memory` operation and the portable model of `cap`), not times: they do not depend on the load.
Build: `cargo test --profile fast -p arqlet-runtime --test all lens_union::measure -- --ignored --nocapture`, with
`LENS_UNION_SIZES=1000,4000` (layered) and `LENS_UNION_STRATEGY=pack LENS_UNION_SIZES=5000` (pack). The test is
`measure_the_union_against_two_single_lens_sessions` in `crates/runtime/tests/lens_union.rs`. Revision: branch `lens-union-l3` on
`a399fbec` (working tree, before commit).

Graph (no seed, fixed): two blocks `ba` and `bb` of `m` members each (a container and a chain of members of three kinds); the lens of
each view is `grouping: [{by: "kind"}]`, rendered `containers`, with `subgraph: {seeds: {subtree: <block>}, expand: {hops: 1}}`.
`overlap` percent of the members of `ba` are linked from members of `bb`, so each view reaches them (and the other view's members
behind them): at 0 the views are disjoint, at 100 they hold the same members but the two containers. View A is the block `ba`, B is `bb`.

Columns: `union bytes` is the portable model of the members (a node, and an edge that joins two members of one view) held once, `apart
bytes` what the two views would hold apart (both from `memory.lensUnion`); `drawings` is `memory.parts.lensViews` (the derived graph, the
boxes, the routes and the member list of each view) in one session with both views, and the sum of two sessions with one view each;
`session total` is `memory.total` of the whole session (it holds the whole graph, so the two sessions hold it twice).

## Layered (containers), members per view up to 8,001

| m per block | overlap % | members A | members B | shared | union bytes | apart bytes | drawings both | drawings A alone + B alone | session total (both) | session totals (two sessions) |
|---|---|---|---|---|---|---|---|---|---|---|
| 1000 | 0 | 1001 | 1001 | 0 | 491586 | 491586 | 529164 | 529164 | 1604990 | 2680816 |
| 1000 | 50 | 1501 | 1501 | 1000 | 548756 | 850936 | 1031092 | 1031092 | 2401860 | 3772628 |
| 1000 | 100 | 2001 | 2001 | 2000 | 606256 | 1212270 | 1534152 | 1534152 | 2975920 | 4417688 |
| 4000 | 0 | 4001 | 4001 | 0 | 1999584 | 1999584 | 2129796 | 2129796 | 6348794 | 10567792 |
| 4000 | 50 | 6001 | 6001 | 4000 | 2232254 | 3458932 | 4158164 | 4158164 | 8891104 | 13624044 |
| 4000 | 100 | 8001 | 8001 | 8000 | 2468254 | 4936266 | 6203472 | 6203472 | 11445412 | 16687352 |

## Pack (overview form), members per view up to 10,001

| m per block | overlap % | members A | members B | shared | union bytes | apart bytes | drawings both | drawings A alone + B alone | session total (both) | session totals (two sessions) |
|---|---|---|---|---|---|---|---|---|---|---|
| 5000 | 0 | 5001 | 5001 | 0 | 2502250 | 2502250 | 297832 | 297832 | 5564554 | 10831276 |
| 5000 | 50 | 7501 | 7501 | 5000 | 2793920 | 4330932 | 445612 | 445612 | 6513276 | 12580940 |
| 5000 | 100 | 10001 | 10001 | 10000 | 3088920 | 6177598 | 595612 | 595612 | 7246276 | 13896940 |

## Reading

- **What the union saves.** The members of the views are held once by the session (they are the source graph's, already in `sourceGraph`
  and `fullGraph`); counted apart they would be twice as many bytes at 100 percent overlap (`apart` is 2.0 times `union`), 1.55 times
  at 50 and the same at 0. That is the saving of a union against one scope per view, **as a count**.
- **What it does not save yet.** The views' drawings are the same size in one session as in two (`drawings both` equals `drawings A alone +
  B alone` in every row): each view holds its own derived graph, copies of its members. In the layered rows the drawings are 1.1 to 2.5
  times the members' model bytes at 0 to 100 percent overlap, so they are the larger part of what a second view costs; the sharing of
  member records between views is not built.
- **Against two sessions** the whole session is 1.5 to 2.0 times smaller (`session total`), but that is the one graph held once instead
  of twice, which a session of one process does anyway; it is not an effect of the union.
- **6.1.** The members are within the session's graph and count against the session's budget there; what a view adds is its drawing, which
  grows with its members and is not shared. So the proposed answer holds: the budget counts the views' drawings together with the union, and the
  open of a view that would exceed it is refused naming the budget (built: `tooLarge` with `maxBytes`, no view is evicted). **6.1 is confirmed**
  (nothing here contradicts it); the finer question, whether member records should be shared between views to make the union cheaper than its
  drawings, is open and is a measurement of its own after the move into the shared store (6.9).

## Not measured

- 100,000 members: not run. A layered lens view has a limit of 10,000 members (the engine answers "View limit must be between 1 and 10000"
  for more), and the evaluation of a `subgraph` over 50,000-member blocks stopped at its demand limit ("the demand is over the limit"). The
  largest figures are therefore 8,001 members per view (layered) and 10,001 (pack).
- Native only; no WASM run (the figures are of the engine's estimate, which uses 64-bit sizes, not of a WASM heap).
- Times of the views: not part of this measurement.
