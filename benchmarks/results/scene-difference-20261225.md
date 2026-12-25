# The whole scene when the difference is not shorter (#1233, point 1)

Machine: Apple M3, macOS (darwin arm64), loaded (load average about 230). Revision: d4aed4f2. `layout-command --sessions`,
build profile `fast` (the settings of `release` without LTO), default options; datasets of `benchmarks/generate.py`.

## Cost of the choice, in instructions

Retired instructions (`/usr/bin/time -l`), median of 5 runs, per request over 40 edits each followed by `sceneDifference`
with `from`. "Edit and ask" is the run minus the same edits without any `sceneDifference`. "Without the choice" is the same
source with the length check replaced by `true` (always the difference). Spread: the largest max minus min of the 5 runs
of either binary, per request.

| Edits | Whole answers | Answer bytes (mean) | Edit and ask, without the choice (M) | With it (M) | Choice (M) | Spread (M) |
|---|---:|---:|---:|---:|---:|---:|
| tree-100, rename a node | 0/40 | 415 | 12.383 | 12.275 | -0.108 | 0.092 |
| tree-100, remove / add an edge | 0/40 | 742 | 12.417 | 12.327 | -0.090 | 0.253 |
| mixed-layouts, collapse / expand a container | 40/40 | 11336 | 3.618 | 3.666 | 0.049 | 0.180 |
| tree-100, remove / add the first edge | 0/40 | 58758 | 22.635 | 23.375 | 0.740 | 1.404 |
| mixed-layouts, change the direction | 0/40 | 1331 | 2.546 | 2.593 | 0.047 | 0.265 |

The cost does not stand out from the spread. The largest figure, +0.74 M (3 %), is the case where the difference is large
and still shorter than the scene, so that the count reads all of it. A small difference costs almost nothing to count, and
a count stops at the scene's length.

## Sizes (`node benchmarks/scene-difference.mjs`, WASM, release)

Bytes of the answer texts. "(whole)": the whole scene was sent with `reason: "differenceNotSmaller"`. The choice compares
the difference with the scene, not the two answers: an answer can be longer than the `scene` answer by its `from` and `to`
(small "expand it", tree-100 "remove an edge"). A whole answer is 166 bytes longer than the `scene` answer (`from`, `to`
and `reason`). Against the difference answers of `scene-difference-20261224.md` it replaces, it is shorter by up to 154 bytes
or longer by up to 37, where the difference is only just as long as the scene.

| View | Nodes / routes | Edit | Scene bytes | Difference bytes | Share | Scene gz | Difference gz | Share gz |
|---|---|---|---:|---:|---:|---:|---:|---:|
| small | 3 / 4 | collapse a container | 414 | 580 (whole) | 140.1 % | 268 | 344 | 128.4 % |
| small | 1 / 0 | expand it | 2369 | 2493 | 105.2 % | 586 | 631 | 107.7 % |
| small | 3 / 4 | add a node and an edge | 3036 | 2799 | 92.2 % | 664 | 691 | 104.1 % |
| small | 4 / 5 | remove them | 2369 | 2210 | 93.3 % | 587 | 624 | 106.3 % |
| small | 3 / 4 | remove an edge | 1979 | 1102 | 55.7 % | 553 | 376 | 68.0 % |
| small | 3 / 3 | rename a node | 1989 | 421 | 21.2 % | 564 | 270 | 47.9 % |
| small | 3 / 3 | change the direction | 1994 | 1922 | 96.4 % | 564 | 584 | 103.5 % |
| cloud-architecture | 34 / 32 | collapse a container | 30435 | 1002 | 3.3 % | 3897 | 467 | 12.0 % |
| cloud-architecture | 33 / 32 | expand it | 30817 | 1406 | 4.6 % | 3918 | 559 | 14.3 % |
| cloud-architecture | 34 / 32 | add a node and an edge | 31523 | 2167 | 6.9 % | 4001 | 593 | 14.8 % |
| cloud-architecture | 35 / 33 | remove them | 30817 | 1520 | 4.9 % | 3918 | 513 | 13.1 % |
| cloud-architecture | 34 / 32 | remove an edge | 30337 | 30503 (whole) | 100.5 % | 3839 | 3927 | 102.3 % |
| cloud-architecture | 34 / 31 | rename a node | 30347 | 428 | 1.4 % | 3851 | 277 | 7.2 % |
| cloud-architecture | 34 / 31 | change the direction | 30411 | 30577 (whole) | 100.5 % | 3868 | 3953 | 102.2 % |
| mixed-layouts | 18 / 16 | collapse a container | 11428 | 11594 (whole) | 101.5 % | 1918 | 2003 | 104.4 % |
| mixed-layouts | 15 / 14 | expand it | 13051 | 13217 (whole) | 101.3 % | 2130 | 2215 | 104.0 % |
| mixed-layouts | 18 / 16 | add a node and an edge | 14092 | 14258 (whole) | 101.2 % | 2265 | 2349 | 103.7 % |
| mixed-layouts | 19 / 17 | remove them | 13359 | 9508 | 71.2 % | 2147 | 1762 | 82.1 % |
| mixed-layouts | 18 / 16 | remove an edge | 12832 | 2069 | 16.1 % | 2081 | 716 | 34.4 % |
| mixed-layouts | 18 / 15 | rename a node | 12837 | 9044 | 70.5 % | 2084 | 1677 | 80.5 % |
| mixed-layouts | 18 / 15 | change the direction | 13020 | 13186 (whole) | 101.3 % | 2107 | 2192 | 104.0 % |
| tree-100 | 100 / 99 | add a node and an edge | 59478 | 59644 (whole) | 100.3 % | 5678 | 5794 | 102.0 % |
| tree-100 | 101 / 100 | remove them | 58828 | 58994 (whole) | 100.3 % | 5583 | 5701 | 102.1 % |
| tree-100 | 100 / 99 | remove an edge | 58421 | 58561 | 100.2 % | 5566 | 5615 | 100.9 % |
| tree-100 | 100 / 98 | rename a node | 58431 | 423 | 0.7 % | 5582 | 271 | 4.9 % |
| tree-100 | 100 / 98 | change the direction | 58431 | 186 | 0.3 % | 5582 | 133 | 2.4 % |
