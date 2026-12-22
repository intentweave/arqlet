# uncrossTracks on by default (#1048)

Machine: Apple M3, heavily loaded; build `--release`, revision of the branch `uncross-default-1048` (base `uncross-cost-1048b`, #1105). Gate: `benchmarks/eval/away-crossings-gate.mjs` (15 views, limit 100, import and refine; refine changes nothing here), arms `uncrossTracks: false` (the 0.20 default) and the new default. layerweave-code is the local input of 4434 nodes (drifted since the 0.20.0 file: 4291). Geometry issues 0 on every row. Crossings = crossings + shared-endpoint crossings. Times are not recorded here (loaded machine). Measured with the guard against exchanging a segment next to a parallel one (`1048-uncross-tracks-slant.md`); it changes none of these numbers. Raw rows: `away-crossings-default-1048-20261222.jsonl`.

| view | crossings off | on | shared off | on | bends off | on | hits off/on | length off | length on |
|---|---|---|---|---|---|---|---|---|---|
| cloud-architecture | 30 | 30 | 8 | 8 | 108 | 108 | 0/0 | 33963 | 33963 |
| activity-order | 91 | 91 | 22 | 22 | 79 | 79 | 0/0 | 21858 | 21858 |
| deployment-cluster | 109 | 107 | 14 | 12 | 227 | 227 | 0/0 | 68598 | 68598 |
| state-order | 0 | 0 | 0 | 0 | 19 | 19 | 0/0 | 2374 | 2374 |
| state-tcp | 0 | 0 | 0 | 0 | 26 | 26 | 0/0 | 5286 | 5286 |
| workflow-dag | 529 | 516 | 114 | 108 | 798 | 796 | 0/0 | 307223 | 307238 |
| arqlet-pipeline | 22 | 22 | 1 | 1 | 76 | 76 | 0/0 | 20110 | 20110 |
| org-chart | 47 | 41 | 10 | 4 | 335 | 335 | 0/0 | 88170 | 88146 |
| uml-class | 6 | 6 | 3 | 3 | 49 | 49 | 0/0 | 13873 | 13873 |
| er-diagram | 0 | 0 | 0 | 0 | 23 | 23 | 0/0 | 3084 | 3084 |
| bpmn-pools | 12 | 12 | 2 | 2 | 59 | 59 | 0/0 | 14449 | 14449 |
| network-vlan | 23 | 23 | 0 | 0 | 106 | 106 | 0/0 | 31332 | 31332 |
| petri-net | 32 | 32 | 0 | 0 | 84 | 84 | 0/0 | 24174 | 24174 |
| layerweave-code | 94 | 84 | 13 | 3 | 676 | 676 | 0/0 | 498778 | 498778 |
| synthetic-2k | 2191 | 2181 | 146 | 146 | 1230 | 1230 | 0/0 | 550259 | 549531 |
| total | 3186 | 3145 | 333 | 309 | 3895 | 3893 | 0/0 | 1683531 | 1682794 |
