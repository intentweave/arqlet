# Arqlet

**Interactive graphs, continuously arranged.**

**An embeddable graph runtime for querying, exploring, and visualizing connected data.**

Arqlet keeps a graph in memory, applies changes incrementally, and turns it into
interactive views—from clustered overviews to detailed diagrams with nested
containers, ports, and routed edges. Query the graph using a supported subset of
Cypher, explore neighbourhoods and paths, and load properties on demand.

The same Rust engine runs natively and in the browser through WebAssembly. Use
the engine independently, connect your own renderer, or build on Arqlet's viewer.

> **Prototype: engine `0.12.0`.** Published on [npm](https://www.npmjs.com/package/arqlet)
> and [crates.io](https://crates.io/crates/arqlet). APIs, the JSON protocol and
> snapshots are provisional. This README describes `main`; entries under
> [Unreleased in the changelog](CHANGELOG.md#unreleased) are not in the published
> packages yet. See [Status and limits](#status-and-limits) before integrating.

## See it in action

![Arqlet opens a collapsed service container, highlights a dependency path, then returns to the compact view.](docs/assets/examples/explore-graph.gif)

A small synthetic dependency graph, rendered by Arqlet's SVG viewer from actual
WASM-engine results: expand a container, follow a path, and collapse it again.
This standalone consumer uses fixed pauses; it is a feature demonstration, not
a playground recording or a latency benchmark.
[Static image](docs/assets/examples/explore-graph.png) ·
[Recording source and reproduction](tools/readme-demo/README.md).

The diagrams below are engine-generated, painted by `@arqlet/viewer`. Regenerate
the SVGs with `node tools/readme-examples.mjs`; the inputs come from
`benchmarks/generate.py`.

<table>
<tr>
<td width="50%"><a href="docs/assets/examples/mixed-layouts.svg"><img src="docs/assets/examples/mixed-layouts.svg" alt="An organic root over layered containers: a build pipeline left to right, an operations container top to bottom and a radial service mesh, connected by straight edges"></a><br><sub>An organic root over layered containers and a radial service mesh, each area with its own strategy and direction.</sub></td>
<td width="50%"><a href="docs/assets/examples/cloud-architecture.svg"><img src="docs/assets/examples/cloud-architecture.svg" alt="A cloud architecture: nested containers (region, VPC, availability zones, subnets) with orthogonal routes that cross container borders through ports"></a><br><sub>Nested containers (region, VPC, zones, subnets) with orthogonal routes through their borders.</sub></td>
</tr>
<tr>
<td width="50%"><a href="docs/assets/examples/petri-net-shapes.svg"><img src="docs/assets/examples/petri-net-shapes.svg" alt="A Petri net laid out organically: circle places and box transitions connected by straight arcs"></a><br><sub>An organic layout with circles and boxes; edges end on each node's outline.</sub></td>
<td width="50%"><a href="docs/assets/examples/state-tcp.svg"><img src="docs/assets/examples/state-tcp.svg" alt="The TCP state machine laid out left to right, with cycles drawn as orthogonal back edges"></a><br><sub>A state machine with cycles, laid out left to right.</sub></td>
</tr>
</table>

### Cluster overview

A whole graph at once, before any box is laid out: containers and found communities as nested clusters, drawn with
WebGL by `@arqlet/viewer` (engine operation `overview`, [ADR 0018](docs/adr/0018-cluster-overview.md)). A cluster opens
into the layered layout when you drill down. Synthetic graphs from `benchmarks/overview/generate.py` (seed 1), as the
playground's overview page draws them (`apps/playground/overview.html`).

<table>
<tr>
<td width="50%"><a href="docs/assets/examples/overview-code-50000.jpg"><img src="docs/assets/examples/overview-code-50000.jpg" alt="The cluster overview of a synthetic code index of about 51 000 nodes: directories as nested coloured clusters, edges as faint lines between them"></a><br><sub>A synthetic code index: about 51 000 nodes and 75 000 edges in nested clusters.</sub></td>
<td width="50%"><a href="docs/assets/examples/overview-calls-flat.jpg"><img src="docs/assets/examples/overview-calls-flat.jpg" alt="The cluster overview of a flat synthetic call graph of about 6 000 nodes, grouped into communities marked with an approximately sign"></a><br><sub>A flat call graph without containers: about 6 000 nodes grouped into found communities (≈).</sub></td>
</tr>
</table>

## What you can build

Arqlet provides building blocks for dependency browsers, infrastructure views,
knowledge-graph explorers, and interactive diagram tools. For example:

- **Explore a codebase:** start from communities or folders, open a module, and
  follow dependencies without displaying every function at once.
- **Inspect a system:** combine nested infrastructure, process flows, and freely
  arranged networks in one connected diagram.
- **Keep a view current:** apply source changes as patches, fetch selected
  properties when needed, and update the drawing as users explore.

These are application patterns, not ready-made domain applications.

## Choose your starting point

| Goal | Start here |
|---|---|
| **Explore and visualize** | A session and [view controller](packages/arqlet/README.md): selection, drill-down, paths, history and bookmarks. The [viewer guide](docs/scene-viewers.md) covers rendering. |
| **Query a graph** | [Query-only WASM package](packages/query/README.md), without layout; or queries on a resident session in the [integration guide](docs/integration-guide.md). |
| **Compute layouts** | The [one-shot layout example](#using-the-engine) below: use the result with your own viewer or editor. |
| **Keep a database-backed graph ready** | The [source-cache example](examples/graph-store/README.md) and [integration guide](docs/integration-guide.md). |
| **Try the interactions locally** | The [browser playground](#quick-start-browser-demo). |

### Explore and visualize

```sh
npm install arqlet
```

This small example runs in Node or a browser with a package-aware bundler:

```js
import {loadEngine, createSession, createViewController} from 'arqlet';

const graph = {
  nodes: [
    {id: 'app', kind: 'service', label: 'Application'},
    {id: 'api', kind: 'component', label: 'API', parentId: 'app'},
    {id: 'db', kind: 'database', label: 'Database'},
  ],
  edges: [{id: 'e1', kind: 'uses', source: 'api', target: 'db'}],
};

const view = createViewController(createSession(await loadEngine()));
await view.import(graph);
await view.close('app');
await view.open('app');
const {scene} = view.getState(); // renderSvg(svg, scene), or your own renderer
```

For an interactive browser application, run the engine in a worker; see
[the package guide](packages/arqlet/README.md). Layout stays in the engine, while
the renderer reports measurements and forwards user interactions.

### Query a graph

For queries without layout, run `npm install @arqlet/query` and load an Arqlet graph:

```js
import {loadQueryEngine} from '@arqlet/query';

const engine = await loadQueryEngine();
engine.load({
  nodes: [
    {id: 'api', kind: 'service', label: 'API'},
    {id: 'db', kind: 'service', label: 'Database'},
  ],
  edges: [{id: 'uses', kind: 'uses', source: 'api', target: 'db'}],
});
const answer = engine.query(
  'MATCH (a:service)-[:uses]->(b) RETURN a.label, b.label',
);
if (!answer.ok) throw new Error(answer.error);
console.log(answer.rows); // [['API', 'Database']]
```

The [query package guide](packages/query/README.md) defines the supported
read-only Cypher subset, limits and errors. A resident layout session can also
query its source graph when loaded with query support; it does not need a second
copy in the query-only module.

## How it fits your application

```text
Your data source (database, files, application-owned graph)
                | imports, properties and revisioned changes
                v
Arqlet runtime: graph + indexes + resident session
                | queries, groups, paths and view decisions
                v
View projection -> layout and routing -> renderer-independent scene
                |
                v
Arqlet viewer or your renderer -> measurements and interactions back to the runtime
```

**Use Arqlet alongside your data store.** A resident session can hold an
application-owned graph or act as a cache beside your database. The source cache
compares revisions, applies changes, and can request properties from the host
when a query or selection needs them. Your application controls persistence and
synchronization with the source of truth. Arqlet does not promise database
transactions or durable commits.

**Choose where the work runs:**

- **Browser:** WASM in a worker, with local queries and interactions.
- **Backend:** Rust, the native `@arqlet/node` adapter, or WASM; the client renders
  results and sends interactions.
- **Split:** precompute on the backend, then hand the snapshot to a browser engine
  to continue locally, within its data and resource limits.

Results carry revisions; the session/controller rejects overtaken results rather
than replacing a newer view. See the [integration guide](docs/integration-guide.md)
for deployment, recovery, source caching and memory admission.

## Capabilities

| Area | Available capabilities (provisional) |
|---|---|
| **Graph and queries** | Nested containers, ports, cycles, self-loops, parallel edges; resident sessions, patches, property payloads, and an optional read-only Cypher subset. |
| **Exploration** | Communities and domain groups, level of detail, collapse/expand, neighbourhoods, path cut-outs, search, details, history and bookmarks. |
| **Layout and routing** | Layered, tree, radial and organic strategies; per-container direction and routing; orthogonal, polyline and straight edges; ports, labels, bundles and bus views. Strategy/routing combinations have constraints. |
| **Rendering and interaction** | Renderer-independent scenes, SVG and WebGL viewers, a React Flow adapter, dragging and resizing; a zoom viewer connecting the cluster overview with detailed scenes. |
| **Incremental execution** | Reuse of unaffected inner layouts, revision checks, optional refinement, deferred layout and source-cache recovery. Some changes still recompute a whole view. |

[Specification and implementation status](docs/specification.md) ·
[Configuration](docs/configuration.md) · [Changelog](CHANGELOG.md)

## Using the engine

For one-shot layout, the `arqlet` npm package accepts ELK-shaped JSON without
requiring a viewer:

```js
import {loadEngine, createElkLayout} from 'arqlet';

const graph = {
  id: 'root',
  children: [
    {id: 'a', width: 80, height: 40},
    {id: 'b', width: 80, height: 40},
  ],
  edges: [{id: 'e', sources: ['a'], targets: ['b']}],
};
const layout = createElkLayout(await loadEngine());
const laidOut = await layout.layout(graph);
```

Every one-shot call lays out from scratch. Use a session for edits and drill-down
that continue an existing view. ELK options without a counterpart are reported
as diagnostics; this is a format adapter, not the ELK implementation.

In Rust, add `arqlet = "0.12"` and pass JSON requests to
`arqlet::dispatch(&request)`. For newer work on `main`, depend on the repository
revision instead. The `layout-command` binary exposes the same dispatcher on
stdin; `--sessions` keeps graphs resident between requests.

## Large graphs: abstraction, paths and the overview

The cluster overview shows a graph as nested discs, using supplied containers or
found communities. Drill down to a detailed layout instead of laying out every
node as a labelled box. Level of detail, grouped edges and path reveal can keep
the detailed view bounded. [Overview and session examples](packages/arqlet/README.md)
and the [integration guide](docs/integration-guide.md) describe the contracts.

A bounded drawing is not necessarily a bounded source graph in memory. Property
loading, view limits and source completeness have different meanings; consult
the guide when querying a large source or handing work to the browser.

## Status and limits

- **Provisional interfaces:** API, JSON protocol and snapshot formats may change
  in any release. A newer engine can refuse edits of older snapshots; follow the
  [changelog's upgrade instructions](CHANGELOG.md).
- **Query scope:** the supported read-only Cypher subset is documented. Queries
  have work/row/hop limits; they are not a full graph-database implementation.
- **Routing quality:** full crossing minimization and obstacle-free routes in
  every case are not guaranteed. Some large or bus-heavy views still have known
  quality and execution-cost limitations.
- **Incremental is operation-dependent:** it does not mean every edit touches
  only the changed nodes. See the measurements and open issues.
- **Scale is workload-dependent:** import, query, overview, detailed layout and
  rendering are different workloads. Some operations have measurements up to
  1M nodes on one machine; there is no general 100K+/1M performance guarantee.
  Start with the [benchmark guide](benchmarks/README.md) and its recorded results.
- **Roadmap, not current guarantees:** multiple lightweight views over one shared
  source, structural block loading, Cypher writes and broader dependency analyses
  are ongoing proposals or follow-ups. See [open issues](https://github.com/intentweave/arqlet/issues).

Arqlet previously used the working name Layerweave. Older benchmark records and
some dataset names retain it.

## Quick start: browser demo

Requires Rust with the WASM target, Node 24+, pnpm (the version in `package.json`)
and Python 3. From a repository checkout:

```sh
corepack enable
pnpm install --frozen-lockfile
rustup target add wasm32-unknown-unknown
sh apps/playground/build.sh examples/fixtures/small.json
python3 apps/playground/server.py
```

Open <http://127.0.0.1:8765/> for the editor or
<http://127.0.0.1:8765/overview.html> for the cluster overview. The build script
also runs checks. Use synthetic examples when sharing screenshots or recordings;
see the [playground guide](apps/playground/README.md).

## Documentation

- [Specification and implementation status](docs/specification.md)
- [Integration guide](docs/integration-guide.md): interfaces, deployment modes, precompute and hand-over, refinement offers
- [Architecture](docs/architecture.md) and [decisions (ADRs)](docs/adr/)
- [Roadmap](docs/roadmap.md)
- [Configuration](docs/configuration.md) and [config sets](docs/config-sets.md)
- [Scene and viewers](docs/scene-viewers.md)
- [Comparison with other engines](docs/comparison.md) (dagre, elkjs, elk-rs)
- [Benchmarks](benchmarks/README.md)
- [Releasing to crates.io and npm](docs/releasing.md)

Performance figures are only stated with a results file in `benchmarks/results/`
that records machine, build and revision.

## Development

```sh
cargo fmt --all -- --check
cargo check --workspace --locked
cargo test --workspace --locked
sh apps/playground/build.sh examples/fixtures/small.json   # WASM, demo and browser tests
```

For faster local test runs use `cargo test --workspace --profile fast`. The
Intentweave exporter has its own tests: `cd tools/intentweave-export && npm test`.

## Contributing

Contributions are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md): every commit needs a
Developer Certificate of Origin sign-off (`git commit -s`).

## Third-party code

No implementation code from other layout engines has been copied. External
engines (elkjs, elk-rs, dagre) are used only for evaluation in `benchmarks/eval`
and keep their own licenses. ELK and Eclipse are trademarks of the Eclipse
Foundation; Arqlet is not affiliated with it.

## License

Copyright 2026 Benjamin Becker.

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
