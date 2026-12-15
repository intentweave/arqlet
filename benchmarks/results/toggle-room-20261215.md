# Toggle that makes room: cost against a layout of the whole view (#828)

Date 2026-12-15. Apple M3 (macOS), build `fast` profile (the optimisation level of `release`, no LTO), engine 0.17.0, branch
`toggle-room-828`. The machine was heavily loaded by other agents (load average 323 / 415 / 596 at the end of the run), so wall
times are not given; the figures are instructions retired (`/usr/bin/time -l`), which load does not inflate. Not a release build with LTO.

Driver: `cargo test --profile fast -p arqlet-runtime --test all -- --ignored toggle_room::cost_of_room_against_a_layout_whole`
(test binary run directly, one process per row), `ROOM_MODE` none (import and collapse only), fresh (`toggle` of the collapsed
container, laid out whole) and room (`toggle` with `start: {carry: true}`), five repetitions each; per toggle =
(mode - none) / 5. The generated view is p packages of f files of s functions (`p + p*f + p*f*s` boxes), the container opened
is `p1`. The room figure includes the report of `kept` and `moved` (two scene reads), which the fresh toggle does not make.

| view (boxes) | strategy | whole (M instr.) | room (M instr.) | room / whole |
|---|---|---|---|---|
| 2x2x2 (14) | layered | 15.0 | 20.9 | 1.39 |
| 4x3x4 (64) | layered | 90.1 | 93.6 | 1.04 |
| 6x4x6 (174) | layered | 233.5 | 217.3 | 0.93 |
| 8x6x8 (440) | layered | 551.7 | 529.1 | 0.96 |
| 4x3x4 (64) | organic | 153.9 | 137.0 | 0.89 |
| 6x4x6 (174) | organic | 572.8 | 420.2 | 0.73 |

Reading: from about 170 boxes the carried toggle costs less than the layout of the whole view (0.73 to 0.96); at 64 boxes it is
4 % above in one layered case, and at 14 boxes it is 1.39 times (about 6 million instructions more: the area's own layout, the
checks and the report weigh more than the whole layout there). Criterion 3 therefore holds from about 170 boxes and not in the
smallest views. Single runs per row; no repeated-run spread was measured.

Not carried: organic view of 440 boxes (8x6x8): the router cannot lead the routes around the boxes (25 line-node hits against 0 in the
drawing before, 401 of 401 routes made again), the toggle is laid out whole and the answer says `declined`
(test `organic_beyond_the_router_declines_and_says_so`).

Quality: the carried drawing is gated against the drawing before (line-node hits, sibling overlaps, complete routes, geometry
issues of the channel router); the tests compare `lineNodeHits`, `siblingOverlaps` and `crossBranchOverlaps` with the same toggle laid
out whole (`published_metrics`), all not above. Boxes the opened container does not touch keep their place with tolerance 0, so the
gap to a grown container can be below the clearance (a `minimum_gap` geometry issue in the answer), which a layout of the whole
view would not have.
