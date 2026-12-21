# Arqlet

![Arqlet — Interactive graphs, continuously arranged. A hierarchy, a flow and a graph connected in one diagram.](docs/assets/brand/arqlet-cover.svg)

**Interactive graphs, continuously arranged.**

Arqlet is an embeddable graph runtime written in Rust: it keeps a graph in memory, applies changes incrementally, and lays
it out as nested containers with ports and routed edges, so that a user can explore it without losing their place. The
same engine runs natively and in the browser through WebAssembly, can answer a supported subset of Cypher, and ends in a
renderer-independent scene that you draw with your own renderer or with Arqlet's viewer.

> **Prototype: `0.20.0`.** Published on [npm](https://www.npmjs.com/package/arqlet) and
> [crates.io](https://crates.io/crates/arqlet). The APIs, the JSON protocol and the snapshot format are provisional and may
> change in any release; see [Status and limits](#status-and-limits). This README describes `main`; entries under
> [Unreleased in the changelog](CHANGELOG.md#unreleased) are not in the published packages yet. What changed in each
> release, with upgrade notes: [the changelog](CHANGELOG.md).

## One graph, five strategies

Each picture is made by the engine itself (a scene from `layout-command`, painted by `sceneToSvg` of `@arqlet/viewer`),
from a synthetic dataset of `benchmarks/generate.py`, with the engine's default options except for what is named under it.
Every layout strategy of `LayoutOptions` that draws a picture is here; `shortest` only chooses an orientation per area.

<table>
<tr>
<td width="50%"><a href="docs/assets/examples/strategy-layered.svg"><img src="docs/assets/examples/strategy-layered.svg" alt="A Petri net drawn in layers from left to right, with cycles routed as orthogonal back edges"></a><br><sub><b>Layered</b> (strategy <code>none</code>, the default). Dataset <code>petri-net</code> (24 nodes), default options, direction <code>lr</code> from the dataset; orthogonal routes, cycles as back edges.</sub></td>
<td width="50%"><a href="docs/assets/examples/strategy-tree.svg"><img src="docs/assets/examples/strategy-tree.svg" alt="A tree of 25 nodes, the root on top and its children below, joined by straight edges"></a><br><sub><b>Tree</b>. Dataset <code>tree-25</code> (25 nodes); <code>defaultStrategy: "tree"</code>, direction <code>tb</code> from the dataset.</sub></td>
</tr>
<tr>
<td width="50%"><a href="docs/assets/examples/strategy-radial.svg"><img src="docs/assets/examples/strategy-radial.svg" alt="A tree of 50 nodes drawn on rings around its root"></a><br><sub><b>Radial</b>. Dataset <code>tree-50</code> (50 nodes); <code>defaultStrategy: "radial"</code> and <code>defaultDirection: "auto"</code> (a radial area needs a free direction), set by the image script.</sub></td>
<td width="50%"><a href="docs/assets/examples/strategy-organic.svg"><img src="docs/assets/examples/strategy-organic.svg" alt="A graph of 50 nodes placed by stress majorization, connected by straight edges"></a><br><sub><b>Organic</b> (stress majorization, then separated by size). Dataset <code>organic-50</code> (50 nodes); <code>defaultStrategy: "organic"</code>, direction <code>auto</code> from the dataset.</sub></td>
</tr>
<tr>
<td width="50%"><a href="docs/assets/examples/strategy-octilinear.svg"><img src="docs/assets/examples/strategy-octilinear.svg" alt="A vehicle network of 25 boxes drawn as an octilinear star: branches leave the central gateway in the eight compass directions"></a><br><sub><b>Octilinear</b> (a star whose branches run in the eight compass directions, as metro lines leave an interchange). Dataset <code>vehicle-metro</code> (25 nodes); <code>defaultStrategy: "octilinear"</code>, direction <code>auto</code> from the dataset.</sub></td>
<td width="50%"></td>
</tr>
</table>

Strategies can differ per container, in one drawing; the [examples below](#see-it-in-action) mix them. Reproduce every
image of this README with one command from the repository root (Node 24+, Python 3, Rust):

```sh
python3 benchmarks/generate.py && cargo build --release -p arqlet-runtime --bins && node tools/readme-examples.mjs
```

The same input gives the same bytes. The script's header says how to draw one example or a variant.

**Run it yourself.** The public demo (a guided tour on the query-enabled WASM engine) and the try-it page (type a small
flowchart and see it laid out as you type) are not hosted anywhere yet. Build and open them locally, from a checkout with
Rust (`wasm32-unknown-unknown` target), Node 24+ and pnpm:

```sh
pnpm install --frozen-lockfile
sh apps/demo/build.sh          # builds apps/demo/generated/ and runs its checks
node apps/demo/serve.mjs       # then open http://127.0.0.1:8766/ (the tour) and /tryit.html (the try-it page)
```

## Quick start

Three hosts, one engine. Each snippet lays out a small graph with a container; the package names are the published ones
and the snippets were run against the published `0.20.0` packages.

**Browser (WebAssembly, npm package `arqlet`).** Run the engine in a worker for an interactive page (see the
[package guide](packages/arqlet/README.md)); this runs it in the page:

```js
import {loadEngine, createSession, renderSvg} from 'arqlet';   // npm install arqlet

const session = createSession(await loadEngine());
await session.import({
  nodes: [
    {id: 'app', kind: 'service', label: 'Application'},
    {id: 'api', kind: 'component', label: 'API', parentId: 'app'},
    {id: 'db', kind: 'database', label: 'Database'},
  ],
  edges: [{id: 'e1', kind: 'uses', source: 'api', target: 'db'}],
});
await session.collapse('app');                           // the container closes, the rest keeps its place
renderSvg(document.querySelector('svg'), await session.scene());
```

**Node (`@arqlet/node`, the native module with a WASM fallback).** The same session, computing on libuv's thread pool:

```js
import {createSession} from 'arqlet';                    // npm install arqlet @arqlet/node
import {loadEngine} from '@arqlet/node';

const session = createSession(await loadEngine({engine: 'auto'}));   // native, else WASM
await session.import({nodes: [{id: 'a', kind: 'x', label: 'A'}, {id: 'b', kind: 'x', label: 'B'}],
                      edges: [{id: 'e', kind: 'uses', source: 'a', target: 'b'}]});
const scene = await session.scene();                     // boxes, routes, ports: draw them as you like
```

**Rust (crate `arqlet`).** Every operation is one JSON request to `dispatch`:

```rust
// Cargo.toml: arqlet = "0.20"
let request = r#"{"op": "elkLayout", "graph": {"id": "root",
  "children": [{"id": "a", "width": 40, "height": 30}, {"id": "b", "width": 40, "height": 30}],
  "edges": [{"id": "e1", "sources": ["a"], "targets": ["b"]}]}}"#;
let response: String = arqlet::dispatch(request);       // {"ok":true,"graph":{... x, y, edge sections ...}}
```

The three modes are the same engine: [precompute on a backend and hand the snapshot to the browser, run everything in the
browser, or run everything on a backend](docs/integration-guide.md).

## See it in action

![Arqlet opens a collapsed service container, highlights a dependency path, then returns to the compact view.](docs/assets/examples/explore-graph.gif)

A small synthetic dependency graph, rendered by Arqlet's SVG viewer from actual
WASM-engine results: expand a container, follow a path, and collapse it again.
This standalone consumer uses fixed pauses; it is a feature demonstration, not
a playground recording or a latency benchmark.
[Static image](docs/assets/examples/explore-graph.png) ·
[Recording source and reproduction](tools/readme-demo/README.md).

The diagrams below are engine-generated, painted by `@arqlet/viewer`, with the default
options (see [the command above](#one-graph-five-strategies)); the inputs come from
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

In Rust, add `arqlet = "0.20"` and pass JSON requests to
`arqlet::dispatch(&request)`. For newer work on `main`, depend on the repository
revision instead. The `layout-command` binary exposes the same dispatcher on
stdin; `--sessions` keeps graphs resident between requests.

## Large graphs: abstraction, paths and the overview

The cluster overview shows a graph as nested discs, using supplied containers or
found communities. Drill down to a detailed layout instead of laying out every
node as a labelled box. Level of detail, grouped edges and path reveal can keep
the detailed view bounded. [Overview and session examples](packages/arqlet/README.md)
and the [integration guide](docs/integration-guide.md) describe the contracts.

`trace` finds the paths between two nodes (also inside collapsed groups) and names the boxes and routes that carry them; `reveal` opens only the groups on the way; `neighbourhood` answers the same for the nodes within some hops:

```js
const path = await session.trace('a', 'z');                 // read only; {mode: 'all'} for every path
const flow = await session.trace('a', 'z', {edgeKinds: ['imports']});   // along these edge kinds only
const near = await session.neighbourhood('a', {hops: 2, direction: 'out'}); // what a leads to, two hops; 'in', 'both'
await session.reveal(near.nodes);
renderSvg(svg, await session.scene(), {trace: {...path.visible, distance: path.distance, fade: true}});
await session.reveal(path.nodes);                            // only as far as needed; {partial: false} opens whole
```

A bounded drawing is not necessarily a bounded source graph in memory. Property
loading, view limits and source completeness have different meanings; consult
the guide when querying a large source or handing work to the browser.

## Against elk-rs

elk-rs (`@openedges/elk-layout` 0.12.1, a Rust port of ELK) is used here only as a measured reference (evaluation only;
no code is copied, see [Third-party code](#third-party-code); the pin is in `benchmarks/eval/package-lock.json`). Both engines lay out the same bounded view
of each dataset (at most 100 nodes, leaves of the same size); one `metrics` operation scores every drawing. Lower is better.

| 15 views, refined, sums | Arqlet | elk-rs | Results file |
|---|---:|---:|---|
| Crossings (including those at a shared end) | 3186 | 2786 | [away-crossings-1022-20261221](benchmarks/results/away-crossings-1022-20261221.md) |
| Bends | 3895 | 3108 | [away-crossings-1022-20261221](benchmarks/results/away-crossings-1022-20261221.md) |
| Lines through nodes | 0 | not recorded there | [away-crossings-1022-20261221](benchmarks/results/away-crossings-1022-20261221.md) |
| Time, 9 views, import (sum of medians) | 185.74 ms | 76.17 ms | [elkrs-inprocess-20261103](benchmarks/results/elkrs-inprocess-20261103.md) |

How to read it:

- **Quality rows:** Arqlet at engine 0.20.0 with default options (revision `a1e3686c`); the elk-rs columns are the pinned
  elk-rs run on the same views, recorded in [ports-pass2-1022-20261221](benchmarks/results/ports-pass2-1022-20261221.md).
  Apple M3, a loaded machine, single runs. On these views elk-rs has about 13 % fewer crossings and 20 % fewer bends; Arqlet
  has no line through a node on any of them. The per-view numbers are in the first file, and the gap is largest on
  `workflow-dag` (529 against 278 crossings).
- **Time row: old.** It was measured on 2026-11-03 with an engine from before 0.4.0 (revision `dac8190` plus uncommitted
  changes), on nine other views, on a shared Apple M3; the Arqlet engine has changed much since, and no newer time
  comparison with elk-rs exists. Arqlet's time is the in-process import; elk-rs is timed around `layout()` only. Treat it as
  an order of magnitude, not as a result for 0.20.
- Larger tables (31 views, other engines, dagre and elkjs) and their caveats: [Comparison with other engines](docs/comparison.md).

## Status and limits

Arqlet is a bounded correctness prototype (see the [specification's status table](docs/specification.md)). Nothing in it is
a stable interface yet.

**Provisional, in every release:** the JSON protocol, the snapshot and binary formats, the npm and WASM APIs, the viewer and
view controller, layout options and their defaults, the query subset, the native Node adapter and the demo pages.

**What does hold, and is tested:** layouts are deterministic and the same for any thread count; native builds and WASM
give identical answers (`tools/platform-parity.mjs`, run in CI on Linux, macOS and Windows after a merge); a result that a newer revision
overtook is rejected, not applied; logical edge direction, cycles, self-loops and parallel edges are kept in every output.
For Rust hosts, the names listed under "Host API" in the [`arqlet` crate README](crates/arqlet/README.md) are kept across
the patch releases of one minor version.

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
- **Shared source, many views:** several views over one shared source are on `main`
  (unreleased, provisional; ADR 0033); view descriptors and leases follow.
- **Roadmap, not current guarantees:** structural block loading, Cypher writes and broader dependency analyses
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

## Repository structure

| Path | Contents |
|---|---|
| `crates/model` | canonical graph, identities, layout options |
| `crates/view` | visible and aggregated projection |
| `crates/layout` | layering, ordering, placement, ports, constraints |
| `crates/routing` | edge routes and bundles |
| `crates/scene` | renderer-independent geometry and metrics |
| `crates/topology` | planarity embedding and straight-line grid drawings |
| `crates/runtime` | dispatcher, snapshots, patches, incremental scheduling; `snapshot` and `layout-command` binaries |
| `crates/elk` | adapter for graphs in ELK's JSON form |
| `crates/reference` | curated reference diagrams (canonical JSON, validation, SVG) |
| `crates/wasm` | browser ABI (`lw_alloc`, `lw_free`, `lw_run` with JSON payloads) |
| `crates/contracts` | generates the TypeScript contract types (tooling) |
| `crates/query*` | the read-only openCypher query layer, usable without layout (ADR 0021, provisional) |
| `crates/node` | native Node.js adapter (napi-rs): dispatch and sessions on libuv's thread pool (ADR 0030, provisional) |
| `crates/arqlet` | facade crate: re-exports the engine crates and `dispatch` |
| `packages/arqlet` | npm entry point: re-exports engine client and viewer |
| `packages/engine-client` | the WASM engine with loader, worker protocol, presets, ELK-style API; a second module with the operation `query` (`loadEngine({query: true})`, provisional) |
| `packages/viewer` | SVG rendering, navigation, React Flow adapter |
| `packages/node` | `@arqlet/node`: the engine as a native Node.js module with a WASM fallback (provisional) |
| `packages/node-<platform>` | `@arqlet/node-darwin-arm64`, `-linux-x64-gnu`, `-linux-arm64-gnu`, `-win32-x64-msvc`: the prebuilt module per platform, installed by `@arqlet/node` (generated by `tools/node-platforms.mjs`) |
| `packages/query` | `@arqlet/query`: the query layer as WASM, without the layout engine (provisional) |
| `packages/containment-tree` | interactive containment tree of a scene |
| `packages/contracts` | generated TypeScript types for snapshot, scene and config sets |
| `apps/playground` | demo UI, comparison view and loopback backend |
| `examples/react-flow` | React Flow example |
| `examples/graph-store` | source cache, warm start, sessions across pods |
| `examples/graph-postgres` | a session next to PostgreSQL (PGlite for tests), answers checked against SQL |
| `tests/e2e` | end-to-end tests through the public packages, checked against PGlite, twin imports and native vs WASM |
| `tools/intentweave-export` | standalone exporter for Intentweave graphs (Node 24+) |
| `benchmarks/` | datasets, measurement scripts, recorded results, external-engine evaluation |

The core crates are synchronous, pure and deterministic. They have no browser,
Node, file system or network dependencies; only `serde` and `serde_json`.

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

## Trademarks

Arqlet's query layer reads a subset of the Cypher® query language as described by the
[openCypher](https://opencypher.org/) project. Arqlet is developed independently of Neo4j, Inc., which neither
endorses nor sponsors it. Cypher® and Neo4j® are registered trademarks of Neo4j, Inc.

## License

Copyright 2026 Benjamin Becker.

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
