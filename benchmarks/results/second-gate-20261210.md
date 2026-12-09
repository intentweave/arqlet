# Detail tiers, second gate after the ordering (#481, step 3 of #460), 2026-12-10

Option `levelOfDetail.detailSecondGate` (`"warn"` | `"simplify"`), provisional, **off by default and omitted when off**. After the
ordering the layout counts the crossings X (the bilayer crossings of the order of every layered area, dummies included:
`AreaPlan::crossings`) and the boxes B of the view, and estimates **T = 2.8 us * X + 0.37 ms * B**
(`arqlet_model::detail::second_estimate_us`, integer microseconds, from the two counts only, never a clock), before the plan and
the channel growth. Over `detailTargetMs` it either warns or, with the tier `auto`, stops there and prepares the view again once with a
tighter target. Raw rows: [second-gate-20261210.jsonl](second-gate-20261210.jsonl); driver `benchmarks/second-gate.sh`
(`crates/runtime/examples/dense_view.rs`, `benchmarks/flat-graph.mjs`).

**Constants: the issue's, provisional and not calibrated.** 2.8 us and 0.37 ms come from the dense-view fit of
`dense-view-layout-20261205.md`, made on a loaded machine. **An idle-machine calibration for native and WASM is still open**, and
nothing here is a timing claim: the machine was heavily loaded (1-minute load average 165 to 176 while these ran), and the table
holds counts and the decision taken, no wall time. `wallMs` is in the jsonl beside each row and means nothing under that load.

Machine: Apple M3 (8 cores), macOS, shared. Revision `1c5454f` plus the working tree of branch `small-0-15-403-481` (before its
commit). Build: `cargo build --profile fast -p arqlet-runtime --example dense_view` (release optimisation level, no LTO). One run
per row, one thread, `synthetic:N` sources of `dense_view` (seed fixed) with `limit` 10,000, and the flat graphs of the tests
(`flat-graph.mjs`: groups of eight, a self-loop, a parallel edge and an unresolved edge). The decisions are functions of counts, so the
rows are reproducible on any machine; the counts are the same for any thread count (the gate sits in the sequential core, and the
rest of the layout was not changed).

## What the gate sees

`first est` is the first gate's estimate (`21 us * B + 0.84 us * R^1.81`, boxes and routes of the view as drawn); `X` and `B` are the
gate's counts, `second est` its estimate; `decision` is what it did against the target (`within`: nothing; `warned`: over, the view
was laid out and the report says so; `simplified`: it stopped before the plan and the channel growth, prepared the view again with
the target tightened by `target * first / second`, and the new view's second estimate is within the user's target; "stopped at" is the
estimate and the crossings it stopped at). Rows `warn-*` use the tier `full` (nothing is coarsened, so the first estimate is of the
view the options give), rows `auto*` and `flat*-warn` the tier `auto` with `warn`, rows `simplify*` and `flat*-simplify` the tier
`auto` with `simplify`.

| label | tier, gate | target | B | R | first est | X (gate) | B (gate) | second est | decision | stopped at |
|---|---|---|---|---|---|---|---|---|---|---|
| warn-depth0-19k-keep600 | full, warn | 250 | 82 | 98 | 6 ms | 142 | 82 | 31 ms | within |  |
| warn-depth0-19k-keep1200 | full, warn | 250 | 82 | 209 | 16 ms | 1576 | 82 | 35 ms | within |  |
| warn-depth0-19k-keep1800 | full, warn | 250 | 82 | 292 | 27 ms | 3945 | 82 | 42 ms | within |  |
| warn-depth0-19k-keep0 | full, warn | 250 | 82 | 2199 | 943 ms | 376374 | 82 | 1085 ms | warned |  |
| warn-n100-e1000-100k | full, warn | 250 | 91 | 514 | 70 ms | 6489 | 91 | 52 ms | within |  |
| warn-n200-e1500-100k | full, warn | 250 | 189 | 1359 | 398 ms | 31363 | 189 | 158 ms | within |  |
| warn-n300-e3000-100k | full, warn | 250 | 283 | 2034 | 824 ms | 56182 | 283 | 263 ms | warned |  |
| warn-bind-100k | full, warn | 250 | 517 | 3000 | 1663 ms | 71813 | 517 | 393 ms | warned |  |
| auto60-19k | auto, warn | 60 | 186 | 417 | 51 ms | 455 | 186 | 71 ms | warned |  |
| auto60-100k | auto, warn | 60 | 80 | 457 | 57 ms | 5451 | 80 | 45 ms | within |  |
| auto250-19k | auto, warn | 250 | 718 | 994 | 239 ms | 529 | 718 | 268 ms | warned |  |
| auto250-100k | auto, warn | 250 | 279 | 1011 | 237 ms | 14409 | 279 | 144 ms | within |  |
| auto1000-19k | auto, warn | 1000 | 154 | 2207 | 951 ms | 357411 | 154 | 1058 ms | warned |  |
| auto1000-100k | auto, warn | 1000 | 407 | 2243 | 985 ms | 53899 | 407 | 302 ms | within |  |
| auto5000-19k | auto, warn | 5000 | 3919 | 5466 | 4975 ms | 356022 | 3919 | 2447 ms | within |  |
| auto5000-100k | auto, warn | 5000 | 2830 | 5475 | 4966 ms | 67912 | 2830 | 1238 ms | within |  |
| simplify60-19k | auto, simplify | 60 | 98 | 336 | 34 ms | 449 | 98 | 38 ms | simplified | 71 ms, X 455 |
| simplify60-100k | auto, simplify | 60 | 80 | 457 | 57 ms | 5451 | 80 | 45 ms | within |  |
| simplify250-19k | auto, simplify | 250 | 662 | 929 | 212 ms | 519 | 662 | 247 ms | simplified | 268 ms, X 529 |
| simplify250-100k | auto, simplify | 250 | 279 | 1011 | 237 ms | 14409 | 279 | 144 ms | within |  |
| simplify1000-19k | auto, simplify | 1000 | 82 | 2133 | 893 ms | 355141 | 82 | 1025 ms | warned | 1058 ms, X 357411 |
| simplify1000-100k | auto, simplify | 1000 | 407 | 2243 | 985 ms | 53899 | 407 | 302 ms | within |  |
| flat1200-d2-auto105-warn | auto, warn | 105 | 271 | 584 | 92 ms | 2036 | 271 | 106 ms | warned |  |
| flat1200-d2-auto105-simplify | auto, simplify | 105 | 242 | 531 | 77 ms | 2034 | 242 | 96 ms | simplified | 106 ms, X 2036 |
| flat900-d2-auto105-warn | auto, warn | 105 | 294 | 625 | 103 ms | 1867 | 294 | 115 ms | warned |  |
| flat900-d2-auto105-simplify | auto, simplify | 105 | 276 | 593 | 94 ms | 1876 | 276 | 108 ms | warned | 115 ms, X 1867 |
| flat800-d1-auto250-warn | auto, warn | 250 | 800 | 803 | 169 ms | 0 | 800 | 296 ms | warned |  |
| flat800-d1-auto250-simplify | auto, simplify | 250 | 768 | 624 | 113 ms | 0 | 768 | 285 ms | warned | 296 ms, X 0 |
| flat600-d3-auto250-warn | auto, warn | 250 | 371 | 1032 | 248 ms | 1268 | 371 | 141 ms | within |  |
| flat700-d4-auto250-warn | auto, warn | 250 | 274 | 1019 | 240 ms | 3629 | 274 | 112 ms | within |  |
| flat500-d6-auto250-warn | auto, warn | 250 | 180 | 1042 | 248 ms | 7735 | 180 | 89 ms | within |  |

## Reading

- **How often the first gate under-predicts.** Of the 14 views the tier `auto` accepted (first estimate within the target) and the
  gate only watched (`warn`), the second estimate was above the first in 6 and over the target in all 6: `auto60-19k` (71 ms against
  60), `auto250-19k` (268 against 250), `auto1000-19k` (1,058 against 1,000), `flat1200-d2` (106 against 105), `flat900-d2`
  (115 against 105) and `flat800-d1` (296 against 250). The second estimate is 1.11 to 1.75 times the first there. In the other 8 it is
  below the first (0.25 to 0.79 times: the structured and the denser views, where `R^1.81` over-counts crossings). Over all 31 rows
  (the `full` rows and the second try of each `simplify` row included) the second estimate is above the first in 16.
- **Dense views** (82 boxes, 2,199 routes, 376,374 crossings; `warn-depth0-19k-keep0`): first 943 ms, second 1,085 ms, 1.15 times,
  in line with "under-predicted by up to 31 %" of #460. `auto1000-19k` is the same case after the tier: 1.11 times.
- **The box term decides on sparse views.** `flat800-d1` has 800 boxes, 803 routes and **no crossing**: first 169 ms, second 296 ms,
  all of it the 0.37 ms per box. The coefficient was fitted on dense views where it absorbed crossing cost; flat graphs measured 9 to 30
  us a box in the idle round (`detail-tiers-20261206.md`), so on views like this one the second gate is likely a large over-estimate.
  That is a property of the issue's constants and says nothing yet; it is the first thing an idle-machine calibration should settle,
  and why the option stays off.
- **What `simplify` does.** Of the nine `simplify` rows: 3 never stopped (second within the target at once), 3 stopped and
  the second try fits (`simplify60-19k` 71 to 38 ms, `simplify250-19k` 268 to 247, `flat1200-d2` 106 to 96), and 3 stopped and the
  second try is still over, so they warn and say what they tried (`simplify1000-19k` 1,058 to 1,025, `flat900-d2` 115 to 108,
  `flat800-d1` 296 to 285). Where boxes dominate, a tighter first-gate target removes routes and hub stubs but few boxes, so it
  cannot fit the target; the report says `warned` with `stoppedEstimateMs`, never a silent success. The cost of a stop is the
  placement and ordering already done (the plan and growth are skipped), plus the second preparation and layout; not measured here.
- With the tier `full` the gate only warns whatever it is asked (a test pins that); with no tier it is ignored.

## Not done

- **Idle-machine times are unknown.** No row says how long a layout took on an idle machine; the estimates are counts through the issue's constants, not measurements.
- Calibration of the constants on an idle machine, native and WASM (open in #481).
- A timing: nothing above says how long a layout took, and nothing about the stopped layout's saving (the issue's 52 %).
- WASM rows. The default path: with the option off the gate is not asked for, and the 15 default fingerprints were checked
  (`fingerprint-check-481-20261210.md`).
