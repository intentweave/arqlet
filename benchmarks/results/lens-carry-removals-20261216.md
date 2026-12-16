# Lens switch with carry: removals (#749 criterion 2, provisional)

Machine: Apple M3 (arm64), macOS (Darwin 27.2); a shared machine, load average 16 to 25 on 8 cores during all runs (other builds
and agents beside it): read the times as orders of magnitude, the ratios within one row (interleaved rounds) as the better figure.
Build: `cargo build --release -p arqlet-runtime --example lens_switch`, then `./target/release/examples/lens_switch <persons>
<institutions> <seed>` (seed 1, `ONLY=<text>` keeps the cases whose name contains it). Requests through `dispatch`, tolerance 0 for
"kept" (the earlier record used 1 px). Median of 5 rounds; in each round the three requests run one after the other
(interleaved): the target lens asked bare ("fresh"), the same request with the earlier snapshot beside it and without `start`
("fresh with the snapshot": it parses the same input as the carried request does), and the carried switch.
Revision: branch `lens-carry-removals-749` on `f818e4a1` (working tree, before commit).
"Before" is the same binary with the removal path switched off (a temporary environment variable, not committed): the switch is
carried by pins, which is what the engine did before. "After" is the removal path.

Mechanism: where the derived graph only lost members, groups and edges (every node and edge it has is one the drawing has,
unchanged), the drawing is continued by the local patch (`arqlet_layout::patch_in_place`, ADR 0040 step 4): no box moves or changes
size, the routes at what went are drawn again around those that stay. A drawing with an item that the earlier one did not have
(route over a box, overlapping boxes, geometry issue; by identity, `arqlet_layout::quality_items`) is not taken. The check
measures the earlier drawing only when the new one has items.

## 100 persons, 10 institutions (127 shared boxes)

| switch | fresh ms | fresh with snapshot ms | carry ms before (pins) | kept before | carry ms after | kept after |
|---|---|---|---|---|---|---|
| drop the knows edges | 4.0 | 5.9 | 9.3 | 0 of 127 | 6.3 | 127 of 127 |
| drop the awards | 14.1 | 16.6 | 29.4 | 9 of 127 | 10.8 | 127 of 127 |
| drop the awards and the knows edges | 4.1 | 6.4 | 10.4 | 0 of 127 | 7.6 | 127 of 127 |

## 300 persons, 20 institutions (376 shared boxes)

| switch | fresh ms | fresh with snapshot ms | carry ms before (pins) | kept before | carry ms after | kept after |
|---|---|---|---|---|---|---|
| drop the knows edges | 11.3 | 18.8 | 31.0 | 0 of 376 | 17.0 | 376 of 376 |
| drop the awards | 57.3 | 64.7 | 122.3 | 20 of 376 | 31.7 | 376 of 376 |
| drop the awards and the knows edges | 11.7 | 19.1 | 31.5 | 0 of 376 | 18.8 | 376 of 376 |

(At each size the "after" run came first and the "before" run directly after it, load 25 then 16 on the 100 and 300 persons runs, so
each had its own fresh columns; the fresh columns above are those of the "before" run, the "after" run gave 4.6 / 17.1 / 5.4 ms
fresh and 6.7 / 19.4 / 8.0 ms fresh with the snapshot at 100 persons, 11.3 / 58.2 / 12.0 and 17.9 / 66.5 / 19.6 at 300.)

## 1000 persons, 40 institutions (1247 shared boxes), "after" only, load 18 to 23

| switch | fresh ms | fresh with snapshot ms | carry ms | kept |
|---|---|---|---|---|
| drop the knows edges | 51.5 | 93.9 | 93.7 | 1247 of 1247 |
| drop the awards | 442.7 | 474.1 | 170.0 | 1247 of 1247 |
| drop the awards and the knows edges | 43.9 | 80.3 | 80.5 | 1247 of 1247 |

The "before" at 1000 persons was not rerun; the record `lens-carry-20261215.md` has the pins carry of dropping the knows edges
(one indicative run, load 47 to 48): fresh 278 ms, carry 1077 ms, 25 of 1247 kept at best.

## Findings

- Criterion 2 is met and goes further: every shared box keeps its place (not only those whose rank and order do not change),
  at 100, 300 and 1000 persons, for a removed member kind, a removed edge kind and both. The answer reports the count (`keptCount`).
- Criterion 3 (cost no more than a fresh request): met for removed members against both baselines (carry to fresh with the
  snapshot: 0.65 at 100, 0.49 at 300, 0.36 at 1000 persons; to the bare fresh request: 0.77, 0.55, 0.38). For a removed edge kind
  the carry is as dear as the fresh request that parses the same snapshot (0.90 to 1.19; 1.07 and 1.19 at 100 persons, where
  the times are 6 to 8 ms and the load is noise), and 1.4 to 1.8 times the bare fresh request, whose target view is a cheap
  layout (4 to 50 ms). The difference is the parse of the earlier snapshot (about 2 ms at 100, 7 ms at 300 and 40 ms at 1000
  persons); a session that holds the view does not pay it. So the clause is met where the fresh request is dear and is met
  against the same wire form elsewhere; it is **not** met against the bare fresh request for an edge-kind removal. The carry costs
  1.5 to 4 times less than the pins carry it replaces.
- Quality: by item (`arqlet_layout::quality_items`) the continued drawing has no hit, overlap or geometry issue that a fresh
  layout of the target lens does not have (tests `lens_carry::a_filter_that_removes_*`, 30, 100 and 300 persons, debug build).
  The boxes stay at their old sizes, so a container that lost members keeps its room (the drawing is not compacted).
- Default answers without `start`: fingerprints of the 13 small datasets (limit 100, threads 1 and 4, release, one repetition)
  against `fingerprints-20261216-default-0.18.0.jsonl`: 13 of 13 identical (`fingerprint_compare.py`).
- Platform parity (`ARQLET_PARITY_PROFILE=fast`): 211 of 211 identical between native and WASM, with four new lens cases
  (removal of members, removal of an edge kind, removal with `carry: "required"`, a regrouping refused under `required`).
- Not done: the lane router for larger appends (add-only switches beyond `APPEND_WORK_LIMIT` still go the pins way).
