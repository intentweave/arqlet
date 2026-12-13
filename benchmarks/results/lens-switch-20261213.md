# Switching the grouping or the filter of a lens view, with carry (ADR 0049 addendum, #726, step 2)

Machine: Apple M3 (arm64), macOS (Darwin 27.2), other builds and agents running beside it (a loaded machine: read the numbers as
orders of magnitude). Build: `cargo run --release -p arqlet-runtime --example lens_switch -- <persons> <institutions> <seed>`
(release profile, thin LTO). Revision: 572acf73 (the step-2 commit; the measured carry path is unchanged since). Seed 1 (`lcg`, in the example).
Data: synthetic, one `worksAt` edge per person (a second for one in five), an award for one in eight, two `knows` edges per
person; institutions as given, a quarter as many awards. Median of 5 runs of each request.

Requests, all through `dispatch`: the **fresh** request is `{op: "lens", graph, lens}` of the new lens (a full layout of the derived
graph). The **carry** request is `{op: "lens", graph, lens, snapshot, revision, layoutVersion, start: {carry: {tolerance: 1}}}`
over the answer of the old lens: it reads the places of the old drawing and lays the new derived graph out with a pin on every box
both drawings have under the same parent (single-pass pins, ADR 0016), then reports `kept` and `moved`. "Kept" is the top-left corner
within 1 px. "Kept by a fresh layout" is how many of the shared boxes a plain new layout happens to leave where they were.

## 1000 persons, 40 institutions (seed 1)

| switch | boxes before | fresh ms | carry ms | shared | kept with carry | kept by a fresh layout |
|---|---|---|---|---|---|---|
| containers: add the awards (filter) | 1247 | 853.6 | 1591.7 | 1247 | 25 | 0 |
| containers: drop the knows edges (filter) | 1247 | 36.6 | 112.4 | 1247 | 0 | 0 |
| containers: workplace, then award (grouping) | 1247 | 375.7 | 716.2 | 1040 | 1 | 0 |
| lanes: add the awards (filter) | 1207 | 1073.3 | 2568.4 | 1207 | 7 | 0 |
| lanes: workplace to kind (grouping) | 1207 | 1546.6 | 3329.7 | 1000 | 0 | 0 |

## 300 persons, 20 institutions (seed 1)

| switch | boxes before | fresh ms | carry ms | shared | kept with carry | kept by a fresh layout |
|---|---|---|---|---|---|---|
| containers: add the awards (filter) | 376 | 48.6 | 100.8 | 376 | 20 | 0 |
| containers: drop the knows edges (filter) | 376 | 8.4 | 22.8 | 376 | 0 | 0 |
| containers: workplace, then award (grouping) | 376 | 44.8 | 92.5 | 320 | 1 | 0 |
| lanes: add the awards (filter) | 356 | 155.4 | 371.5 | 356 | 6 | 6 |
| lanes: workplace to kind (grouping) | 356 | 232.9 | 552.4 | 300 | 0 | 0 |

## What it shows

- **Criterion 7's cost clause is not met.** A switch with carry costs about 2 times a fresh request (it is the layout plus reading
  the old places and a second scene), not less. No cost below a new import is claimed.
- **The places are not kept at scale.** The fixture of 12 boxes keeps all 12 when members are only added (test
  `switching_the_grouping_or_the_filter_keeps_the_places_it_reports`), but at 300 and 1000 persons single-pass pins hold across the
  flow and leave the position along the flow to the rank band, and a switch moves the ranks. The answer states exactly what
  moved (`kept`, `moved` with `dx` and `dy`), so nothing is silent; the guarantee "shared boxes keep their places within the
  tolerance" is **not** met by this mechanism for graphs of this size. The first patch route (`patch` of the difference into the
  lens snapshot) was tried and kept fewer (a patch of a lifted-edge snapshot lays the whole view out again).
- A form change (containers to lanes) is not carried: the answer says `declined` and why; with `carry: "required"` it is refused.
- Open: a layout step that keeps ranks (or the local path of ADR 0037 for a change of members), so that the carry both keeps
  places and costs less than a fresh layout.
