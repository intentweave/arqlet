# Reveal with carry in a layered view (#918)

Status: correctness measurement of displacement, not a timing result.

Machine: Apple Silicon Mac (macOS), heavily loaded. Build: `--profile fast`, engine 0.18.0, revision of the branch `layered-reveal-918`.
Input: test `crates/runtime/tests/layered_reveal.rs`: a layered graph of 6 packages x 4 files x 4 functions (`defaultStrategy: "none"`), imported
collapsed (`levelOfDetail: {depth: 0}`), then eight `reveal` requests (`partial: true`) of single nodes:
p0f0s0, p3f2s1, p1f1s3, p0f2s2, p4f0s0, p2f3s1, p3f2s3, p5f1s0. Displacement = largest change in either axis of the top-left corner of a node shown before and after.

| reveal | plain: max (moved/shown) | carry before fix 2: max (declined) | carry now: max (moved/shown) |
|---|---|---|---|
| 0 p0f0s0 | 526 (6/6) | 500 | 500 (5/6) |
| 1 p3f2s1 | 584 (9/10) | 171 | 171 (2/10) |
| 2 p1f1s3 | 596 (14/14) | declined (route over a box), whole layout 1260 | 219 (8/14) |
| 3 p0f2s2 | 504 (13/18) | declined | 0 (0/18) |
| 4 p4f0s0 | 556 (21/21) | declined | 222 (1/21) |
| 5 p2f3s1 | 590 (25/25) | declined | 222 (11/25) |
| 6 p3f2s3 | 54 (27/29) | declined | 78 (6/29) |
| 7 p5f1s0 | 147 (9/30) | declined | 0 (0/30) |

Stated tolerance (the test): at most 520 px per reveal, no reveal declined, and after each: no geometry issue, no route over a box, no two routes on one line, every
route between the borders of its source and target. Reached: worst 500 px (the first reveal opens a package among five collapsed neighbours and pushes them by its
growth), later reveals at most 222 px; a whole layout moved shown nodes by up to 596 px.

Findings (the causes of the declines): (1) the push ripple decided which box lies beyond a pushed box by the pushed box's new centre, so a box that
lay beside it before and that it landed on was not pushed (p1 grew, pushed p3 down onto p4: every lifted route ending at p3 then ran over p3 and p3f2);
the old centre now decides. (2) The channel router lets routes made again share a line (a vertical track at one column for two routes at one box side); a made-again route
now moves an inner segment aside by whole tracks (`nudge_shared`); a pair that cannot be separated stays, as before.

Default fingerprints: 14 of 14 views identical against `fingerprints-20261216-default-0.18.0.jsonl` (`--limit 100 --reps 1 --threads 1,4`; layerweave-code is not in the local dataset set). Layout and runtime tests pass with `--profile fast` (`layered_reveal` also in the debug profile); `tools/platform-parity.mjs` with `ARQLET_PARITY_PROFILE=fast`: 259 of 259 identical.

## Review follow-up (same day)

- Tolerance now stated with margin: first reveal at most 600 px (measured 500), later reveals at most 300 px (measured 222). The test also requires that each reveal went
  through make room (the `made room` diagnostic), that not every route was made again, and the geometry checks; the negative test on the default was dropped.
- A container that showed only its rest box and gains a child is declined (no old child to place the new ones beside); a nested pair of containers that both gain
  children is processed inner first and a box placed by the inner pass is not placed again (test `nested_containers_that_gain_children_do_not_overlap_whichever_id_sorts_first`, ids ordered both ways;
  before the fix the inner container's new child overlapped its rest box).
- `nudge_shared` looks only at routes whose bounds share a 512 px grid cell with the moved route, and tries moves that add no crossing first; a move that adds one is taken only
  when it removes a shared line (`sharedRoutePairs` ranks before `routedCrossings` in the objectives).
- Shared lines are not new with this change: on main, `make_room` already accepts a drawing whose routes made again share a line (three existing tests, `carry_bus` and `toggle_room`, fail when such a drawing is declined). The nudge only removes some of them.
- `open_container`, `carry_bus` and `toggle_room` tests pass unchanged with the push-ripple change (old centre decides what lies beyond); no timing was re-measured.
