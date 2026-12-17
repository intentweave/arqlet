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
