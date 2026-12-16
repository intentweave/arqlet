# Lens regroup against a fresh request (ADR 0055 L2, #726 criterion 5, provisional)

Machine: Apple M3 (arm64), macOS (Darwin 27.2); a shared machine, load average 30 to 40 on 8 cores during the runs (other builds
and agents beside it): read the times as orders of magnitude, the ratios within one row (interleaved rounds) as the better figure.
Build: `cargo build --release -p arqlet-runtime --example lens_switch`, then `ONLY=regroup ./target/release/examples/lens_switch
<persons> <institutions> 1` (seed 1; graph of `lens_switch.rs`). Requests through `dispatch`, tolerance 0 for "kept". Median of 5
rounds; in each round the three requests run one after the other (interleaved): the target lens asked bare ("fresh"), the same
request with the earlier snapshot beside it and without `start` ("fresh with the snapshot"), and the carried switch
(`start: {carry: {tolerance: 0}}`). Revision: branch `lens-render-l1l2` on `8a9f8996` (working tree, before commit).
Load before and after each size: 33 / 33 (100), 33 / 40 (300), 40 / 30 (1000).

The two regroups: from `grouping: [{by: "kind"}]` to `[{by: {relation: "worksAt", container: "target"}}]` and back, no filter,
layered containers, no `subgraph`.

| persons, institutions | switch | boxes before | fresh ms | fresh with snapshot ms | carry ms | shared | kept with carry | new containers | containers left |
|---|---|---|---|---|---|---|---|---|---|
| 100, 10 | kind to workplace | 115 | 15.2 | 18.7 | 20.0 | 112 | 0 | 11 | 3 |
| 100, 10 | workplace to kind | 130 | 50.9 | 67.2 | 73.2 | 112 | 0 | 3 | 11 |
| 300, 20 | kind to workplace | 328 | 87.9 | 119.2 | 139.0 | 325 | 0 | 21 | 3 |
| 300, 20 | workplace to kind | 382 | 235.5 | 242.8 | 251.5 | 325 | 0 | 3 | 21 |
| 1000, 40 | kind to workplace | 1053 | 536.3 | 642.0 | 599.3 | 1050 | 0 | 41 | 3 |
| 1000, 40 | workplace to kind | 1258 | 982.0 | 1038.6 | 1003.2 | 1050 | 0 | 3 | 41 |

Both switches were carried by the pins path (`carriedBy: "pins"`; the append and removal paths decline because members and groups were
both added and removed).

## Findings (figures only)

- The report names the containers: the counts in `containers` equal the difference of the oracle's two group trees on the
  fixture (`examples/lens/oracle.py`, tests `lens_render::a_regroup_reports_*`), and at these sizes they are the groups of
  the two lenses (for example 41 and 3 at 1000 persons).
- Carry against a fresh request: 0.93 to 1.17 times the fresh request that parses the same snapshot (0.93 and 0.97 at 1000
  persons, 1.04 to 1.17 at 100 and 300), and 1.02 to 1.58 times the bare fresh request.
- Places: 0 of the 112, 325 and 1050 shared boxes keep their place (a fresh layout of the target keeps 0 of them too); every
  shared box is in `moved`, each with a `cause`.
- So at 100, 300 and 1000 persons a regroup is not clearly below a fresh request in time (within load noise at best) and keeps no place: criterion 5's cost clause
  is not met by this path; only the report of containers is. A regroup with `subgraph`, and 100k graphs, were not measured.
