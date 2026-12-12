# Default lens: containment with `split: 120` against the old default (#530, ADR 0034 section 13)

Machine: Apple M3 (arm64), native `fast` build of engine 0.15.0 at the revision before the default switch (`b4ecb7f2`), one process per request
(`layout-command`, operation `overview`, no `nodeBudget`, default options except `containment`). **The machine was loaded (load average 60 to 100
on 8 cores): the times are best of three single-process wall times including parsing the graph, and are not comparable between rows; no timing
claim is made.** Counts are exact. The sweep is `node benchmarks/lens-default.mjs GRAPH.json ...` (it prints the counts and a digest of the whole answer per mode; the tables below were made by an equivalent earlier script, the digests of the unchanged modes are the check).

Graphs: `layerweave-code` (the local `benchmarks/datasets` copy, 3,101 nodes, 7,239 edges), an Intentweave export of this repository (index of
the tree at `b4ecb7f2`, 2,851 nodes, 2,355 edges, written outside the repository), `code-10000` and `code-50000` (`benchmarks/overview/generate.py`),
`full-3000`, `org-chart`, `cloud-architecture`, `mixed-large`, `examples/fixtures/small.json`. "Clusters" are the nodes of the answer with children,
"largest" is the most children of one cluster in the answer, "kept" the source containers (nodes with children in the graph) that are still clusters.

| graph | mode | clusters | communities | largest | roots |
|---|---|---:|---:|---:|---:|
| layerweave-code (3,101) | old default (communities 120) | 219 | 27 | 88 | 20 |
| | `containment: true` | 192 | 0 | 164 | 20 |
| | `{split: 60}` | 260 | 68 | 58 | 20 |
| | `{split: 120}` | 219 | 27 | 88 | 20 |
| | `{split: 250}`, `{split: 500}` | 192 | 0 | 164 | 20 |
| arqlet export (2,851) | old default | 538 | 12 | 115 | 1 |
| | `true`, `{split: 250}`, `{split: 500}` | 526 | 0 | 162 | 1 |
| | `{split: 60}`, `{split: 120}` | 538 | 12 | 115 | 1 |
| code-10000 | old default | 781 | 227 | 120 | 5 |
| | `true`, `{split: 500}` | 554 | 0 | 400 | 5 |
| | `{split: 60}` | 892 | 338 | 56 | 5 |
| | `{split: 120}` | 781 | 227 | 120 | 5 |
| | `{split: 250}` | 661 | 107 | 169 | 5 |
| code-50000 | old default | 3,913 | 1,088 | 120 | 12 |
| | `true`, `{split: 500}` | 2,825 | 0 | 400 | 12 |
| | `{split: 60}` | 4,428 | 1,603 | 60 | 12 |
| | `{split: 120}` | 3,913 | 1,088 | 120 | 12 |
| | `{split: 250}` | 3,393 | 568 | 247 | 12 |
| full-3000 | old default, `{split: 60..250}` | 328 | 28 | 25 | 17 |
| | `true`, `{split: 500}` | 300 | 0 | 10 | 300 |
| mixed-large, org-chart, cloud-architecture, small | every mode | the source containers | 0 | at most 7 | |

Findings:

- **Every source container is kept as a cluster, with its id and label, in every mode and on every graph** (`kept` = all of them in every run). Communities only ever nest under a container (`community:<container>:<level>.<k>`), so a container that a reader knows by name never
  turns into a community. What the threshold changes is how many communities divide the containers above it.
- **`{split: 120}` is the old default.** Cluster, community and largest counts are equal on every graph, and the whole answer is byte for byte the old
  default's (sha-256 of the answer without its `version`, layerweave-code, the export, code-10000, full-3000, org-chart, small: equal for the old
  default, the new default, `containment: false` and `{split: 120}`). The old default already followed the containment first; the mode adds the
  decoupling of the threshold from `communities` and from the request's budget, and `true` and larger splits as choices.
- A larger split leaves bigger containers undivided (largest 164 on layerweave-code, 400 on code-10000: a container of 400 children drawn
  as 400 discs), a smaller one divides more (code-10000: 338 communities at 60 against 227 at 120). 120 is the number the code's `communities` and
  the playground's panel already use, and the one a reader sees today.
- `full-3000` has 300 containers that are all roots under `true` (a flat list of 300 top containers: 300 roots, none divided) while 120 divides the
  top level into 17 groups: a case the rule "a graph without any containment is divided as `communities` says" does not cover, because this graph has containment.
  The default divides it as before; a lens wanting it undivided gives `true`.

Decision: the default is `containment: {split: 120}`. A request without `options.containment` is read so; `containment: false` is the old communities
mode, `true` the undivided containment. A request that gives `communities: N` and no `containment` divides at N (0: never), so such a request keeps its
answer.

Playground build on larger inputs: `apps/playground/smoke.mjs` (native `spawnSync` with the default 1 MiB `maxBuffer`: the child was killed, status null, on the 10,000-node input) and `server_test.py::test_query_runs_at_the_backend` (counted the 40-node snapshot's graph, not the whole input) failed on inputs larger than the default fixture. Neither file touches the overview; both are fixed by one line (`maxBuffer`, and the count read from `generated/graph.json`), and `build.sh` passes with them on the 2,851-node export.
