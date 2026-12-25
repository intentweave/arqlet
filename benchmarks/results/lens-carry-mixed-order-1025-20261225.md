# Lens switch with carry: order kept in a mixed switch (#1025, provisional)

Machine: Apple M3 (arm64), macOS (Darwin 27.2), a shared machine at load average 20 to 50 on 8 cores: no wall times are used.
Build: `cargo build --release -p arqlet-runtime --example lens_switch`, `./target/release/examples/lens_switch <persons>
<institutions> 1` (the generated views of the #726 step-2 measurement; requests through `dispatch`).
Revision: branch `lens-switch-carry-1025` on `77868d27`; "before" is that commit, "after" the commit that adds this file.

## Cause

The order path (`carriedBy: "order"`) starts the layout from the old plans. `layered_plan::follow_order` places each element of a
new rank by its relative position `(index + 0.5) / length` in its *old* rank. When the `knows` edges go, many old ranks merge
into one (the ten institutions, one rank each, and the two or more ranks of the persons inside each), so elements of different
old ranks are interleaved by shares that have nothing to do with each other (the share depends on how many elements, dummies
included, the old rank had, not on which rank it was). Evidence at 100 persons: the old root plan has 10 ranks, one
institution each (`i0` in rank 0); the carried drawing ordered them `i4, i2, i7, i5, i0, ...` where a fresh layout has `i0, ...,
i9`. With the old ranks concatenated in the plan given to the layout, the carried root order is `i0, ..., i9`.

The record of 2026-12-19 said the ten boxes of 39 were "all ten institutions". That is not what the current build shows: they
are `i0` and nine persons.

## Fix

The runtime gives the order path a copy of the old drawing whose plans have one row per area, the ranks one after the other
(`ranks_in_a_row`). Where no rank merges or splits, the order within each rank is the same as before. No layout code changed.

## Result (every case of the example; containers)

| persons | switch | `keptInOrder` before | after | lost of the boxes a fresh layout keeps in rank and order | hits / shared / crossings / bends, before = after |
|---|---|---|---|---|---|
| 100 | add the awards, drop the knows edges | 40 of 127 | 98 of 127 | 10 of 39, after 0 | 0 / 0 / 0 / 14 |
| 300 | add the awards, drop the knows edges | 173 of 376 | 328 of 376 | 31 of 168, after 0 | 0 / 0 / 0 / 30 |

All other rows of the example (add the awards, removals, both regroupings, the grouping change, both lanes cases) have the same
`keptInOrder` and the same hits, shared lines, crossings and bends before and after, at both sizes. The "lost" column is the
assertion of `tests/lens_carry.rs` (the expected set is read from the stored plans of the old drawing and of a fresh layout).

Instructions per carried request are unchanged within the noise of the measurement (the copy of the old snapshot): 1042 to
1045 million at 300 persons (add the awards), 250 to 254 (mixed).

Limits: a box that changes its old rank still follows its share of that rank only; the boxes not counted in order in the mixed
switch (29 of 127, 48 of 376) are all boxes that a fresh layout of the target does not keep in rank and order either.
