# Junction detours (#1137): the 15 fingerprint views with `trunks: "ports"`

Gate: `benchmarks/eval/ports-tracks-gate.mjs --arm 'ports={"trunks":"ports"}'` (limit 100, import and refine, threads 1), the
`fast` build of `layout-command`, Apple M3, loaded machine (times not comparable). Before = `origin/main`, after = this change.
The default arm (`trunks` off) is identical in every metric on all 15 views, so default output and the stored fingerprints are
unchanged.

| view | crossings before | after | bends before | after |
|---|---|---|---|---|
| cloud-architecture | 30 | 30 | 108 | 108 |
| activity-order | 72 | 72 | 79 | 79 |
| deployment-cluster | 113 | 111 | 227 | 227 |
| state-order | 0 | 0 | 19 | 19 |
| state-tcp | 0 | 0 | 26 | 26 |
| workflow-dag | 507 | 509 | 798 | 796 |
| arqlet-pipeline | 22 | 22 | 76 | 76 |
| org-chart | 57 | 51 | 335 | 335 |
| uml-class | 6 | 6 | 49 | 49 |
| er-diagram | 0 | 0 | 23 | 23 |
| bpmn-pools | 11 | 11 | 59 | 59 |
| network-vlan | 26 | 25 | 106 | 106 |
| petri-net | 33 | 33 | 84 | 84 |
| layerweave-code (local input, drifts) | 1269 | 1259 | 672 | 672 |
| synthetic-2k | 2220 | 2214 | 1146 | 1150 |
| sum | 4366 | 4343 | 3807 | 3809 |

Crossings are routed plus shared-endpoint crossings. Line-node hits 0 before and after. Length 1693107 to 1691339. Two views are
worse in one metric (workflow-dag crossings +2 with bends -2; synthetic-2k bends +4 with crossings -6): the change is in the opt-in
`trunks` path only.
