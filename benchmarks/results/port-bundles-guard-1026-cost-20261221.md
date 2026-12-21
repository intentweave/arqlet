# Cost of the per-net guard of #1026 (`trunks`)

**Question:** does the per-net guard of #1026 change the cost of an import, with and without the `trunks` option?

**Method.**
- One `import` per input and arm through `layout-command`, with the request `{op: "import", graph, limit: viewLimit, options: {trunks: arm}}`. The arm `off` omits `options`.
- The figure is the instructions retired, from `/usr/bin/time -l`, minimum of 3 runs, in millions. These counts do not depend on the machine's load; wall time does, and is not used.
- Inputs: the 8 inputs listed in `benchmarks/inputs/manifest.json`, at their `viewLimit`. nested-tree-radial and state-order are in the folder but not in the manifest, and were not run.
- Machine: Apple M3 (8 cores), macOS, rustc 1.99.0, `--profile fast`. The machine was loaded (other builds running).
- Builds:
  - base `7bbfd7ee` (main before #1026);
  - branch `428d47ca` (`port-bundles2-1026`, PR #1033).

## Sums over the 8 inputs (M instructions)

| arm | base | with #1026 | change by #1026 | cost of the arm against `off` (with #1026) |
|---|--:|--:|--:|--:|
| off | 1536 | 1538 | +0.1 % | +0 % |
| sourcePort | 1952 | 1928 | -1.2 % | +25 % |
| targetPort | 1966 | 1922 | -2.2 % | +25 % |
| ports | 2087 | 2105 | +0.9 % | +37 % |

## Per input (M instructions)

| input | arm | base | with #1026 | change |
|---|---|--:|--:|--:|
| bpmn-pools | off | 50 | 51 | +2.0 % |
| bpmn-pools | ports | 52 | 52 | +0.0 % |
| bpmn-pools | sourcePort | 52 | 52 | +0.0 % |
| bpmn-pools | targetPort | 52 | 52 | +0.0 % |
| layerweave-code | off | 399 | 399 | +0.0 % |
| layerweave-code | ports | 535 | 560 | +4.7 % |
| layerweave-code | sourcePort | 454 | 470 | +3.5 % |
| layerweave-code | targetPort | 528 | 535 | +1.3 % |
| network-vlan | off | 66 | 66 | +0.0 % |
| network-vlan | ports | 73 | 75 | +2.7 % |
| network-vlan | sourcePort | 72 | 72 | +0.0 % |
| network-vlan | targetPort | 71 | 72 | +1.4 % |
| org-chart | off | 161 | 161 | +0.0 % |
| org-chart | ports | 175 | 178 | +1.7 % |
| org-chart | sourcePort | 168 | 169 | +0.6 % |
| org-chart | targetPort | 174 | 175 | +0.6 % |
| state-tcp | off | 33 | 33 | +0.0 % |
| state-tcp | ports | 35 | 35 | +0.0 % |
| state-tcp | sourcePort | 34 | 34 | +0.0 % |
| state-tcp | targetPort | 34 | 34 | +0.0 % |
| synthetic-2k | off | 483 | 483 | +0.0 % |
| synthetic-2k | ports | 827 | 809 | -2.2 % |
| synthetic-2k | sourcePort | 798 | 747 | -6.4 % |
| synthetic-2k | targetPort | 737 | 680 | -7.7 % |
| uml-class | off | 66 | 66 | +0.0 % |
| uml-class | ports | 68 | 68 | +0.0 % |
| uml-class | sourcePort | 68 | 68 | +0.0 % |
| uml-class | targetPort | 68 | 68 | +0.0 % |
| workflow-dag | off | 278 | 279 | +0.4 % |
| workflow-dag | ports | 322 | 328 | +1.9 % |
| workflow-dag | sourcePort | 306 | 316 | +3.3 % |
| workflow-dag | targetPort | 302 | 306 | +1.3 % |

## Reading

- **Without the option:** the guard does not run. The cost is unchanged (within ±1 M of count noise).
- **With the option:** the guard changes the sum by −2 % to +1 %.
  - It adds up to +5 % where many nets are measured: layerweave-code, workflow-dag.
  - It saves 2–8 % on synthetic-2k, where it draws nets apart, so less shared way is built.
- **The option itself** costs +25 % to +37 % against `off` in sum, and up to +70 % on synthetic-2k. This cost predates #1026 and applies only to requests that set `trunks`.
