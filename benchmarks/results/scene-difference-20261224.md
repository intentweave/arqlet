# Size of the scene difference against the whole scene (#226, ADR 0023 D1)

Machine: Apple M3, macOS (darwin arm64). Revision: the commit that adds this file, on 823b38bc. WASM engine, release
build. Command: `node benchmarks/scene-difference.mjs` (datasets: `python3 benchmarks/generate.py --no-manifest`, the
generator's fixed seeds; default options). The figures are bytes of the answer texts (`scene` against `sceneDifference`,
gzip level 6), not times; they do not depend on the load of the machine. Every difference was applied and compared with
the whole scene. "Nodes / routes" is the view before the edit.

| View | Nodes / routes | Edit | Scene bytes | Difference bytes | Share | Scene gz | Difference gz | Share gz |
|---|---|---|---:|---:|---:|---:|---:|---:|
| small | 3 / 4 | collapse a container | 414 | 709 | 171.3 % | 268 | 374 | 139.6 % |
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
| cloud-architecture | 34 / 32 | remove an edge | 30337 | 30558 | 100.7 % | 3839 | 3903 | 101.7 % |
| cloud-architecture | 34 / 31 | rename a node | 30347 | 428 | 1.4 % | 3851 | 277 | 7.2 % |
| cloud-architecture | 34 / 31 | change the direction | 30411 | 30556 | 100.5 % | 3868 | 3916 | 101.2 % |
| mixed-layouts | 18 / 16 | collapse a container | 11428 | 11748 | 102.8 % | 1918 | 2031 | 105.9 % |
| mixed-layouts | 15 / 14 | expand it | 13051 | 13287 | 101.8 % | 2130 | 2235 | 104.9 % |
| mixed-layouts | 18 / 16 | add a node and an edge | 14092 | 14299 | 101.5 % | 2265 | 2347 | 103.6 % |
| mixed-layouts | 19 / 17 | remove them | 13359 | 9508 | 71.2 % | 2147 | 1762 | 82.1 % |
| mixed-layouts | 18 / 16 | remove an edge | 12832 | 2069 | 16.1 % | 2081 | 716 | 34.4 % |
| mixed-layouts | 18 / 15 | rename a node | 12837 | 9044 | 70.5 % | 2084 | 1677 | 80.5 % |
| mixed-layouts | 18 / 15 | change the direction | 13020 | 13165 | 101.1 % | 2107 | 2150 | 102.0 % |
| tree-100 | 100 / 99 | add a node and an edge | 59478 | 59659 | 100.3 % | 5678 | 5771 | 101.6 % |
| tree-100 | 101 / 100 | remove them | 58828 | 59067 | 100.4 % | 5583 | 5686 | 101.8 % |
| tree-100 | 100 / 99 | remove an edge | 58421 | 58561 | 100.2 % | 5566 | 5615 | 100.9 % |
| tree-100 | 100 / 98 | rename a node | 58431 | 423 | 0.7 % | 5582 | 271 | 4.9 % |
| tree-100 | 100 / 98 | change the direction | 58431 | 186 | 0.3 % | 5582 | 133 | 2.4 % |

## Reading

- The difference is small when most boxes and routes stay where they are: a rename (0.7 % to 21 % in three of the four
  views), a toggle or a patch in cloud-architecture (1.4 % to 6.9 %).
- It is **not smaller** when an edit moves nearly every box or route: the changed elements are sent whole, with a little
  overhead on top (100 % to 106 % of the scene; 171 % on the three-node fixture, where the frame of the answer counts).
  This is the case for most structural edits on tree-100 and mixed-layouts.
- Not tried: sending only the changed fields of an element (bounds, points), or answering the whole scene when the
  difference is larger (the client's application takes both answers).
