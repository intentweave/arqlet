# Arqlet

![Arqlet — Interactive graphs, continuously arranged. A hierarchy, a flow and a graph connected in one diagram.](docs/assets/brand/arqlet-cover.svg)

**Interactive graphs, continuously arranged.**

Combine hierarchies, flows, and graphs in a single diagram.

Arqlet is an incremental graph-layout engine in Rust. It lays out nested graphs
with ports, routes their edges and keeps the layout up to date as the graph
changes. The same engine runs natively and in the browser via WebAssembly.

> **Status: prototype (engine `0.11.0`).** Arqlet works end to end and is
> tested, but every API, the JSON protocol and the snapshot format are
> provisional and may change in any release. Version 0.11.0 is on
> [crates.io](https://crates.io/crates/arqlet) and [npm](https://www.npmjs.com/package/arqlet). Large graphs (100K+ nodes) are a goal: a few
> operations were measured up to 1M nodes on one machine (see *New in 0.11*), but there is no general scaling result.

Arqlet was developed under the working name Layerweave. Measurement records in
`benchmarks/results` from before 2026-11-09 and some dataset names (such as
`layerweave-code`) keep that name.

## Examples

Drawn by Arqlet with the default options and painted by the SVG viewer of `@arqlet/viewer`
(regenerate with `node tools/readme-examples.mjs`; the graphs come from `benchmarks/generate.py`).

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

## What works today

- **Graphs:** nested containers, ports, cycles, self-loops and parallel edges.
  Logical edge direction is preserved in every output.
- **Flexible layout:** hierarchical (layered) layout with a single pass by default;
  each container chooses its own direction, strategy (layered, tree, radial, organic)
  and routing style, all in one diagram.
- **Routing:** orthogonal and polyline routes, port sides and order, and bundled
  edges.
- **Incremental edits:** you can add a node, collapse or expand a container,
  change a direction or repair routing locally. Unaffected inner layouts are
  reused, and an optional background refinement improves the result.
- **Stale results:** every result carries a revision and is rejected if the
  graph has moved on, never applied silently.
- **Deterministic output:** identical for any thread count.
- **Three deployment modes over one dispatcher:**
  - split: the backend precomputes and the browser continues;
  - browser-only;
  - backend-only.
- **Inputs:**
  - Arqlet snapshots;
  - [Intentweave](https://github.com/intentweave) graph exports;
  - graphs in the JSON form [ELK](https://eclipse.dev/elk/) uses (`children`,
    `ports`, `edges`, `layoutOptions`). Options without a counterpart are
    reported as diagnostics.
- **Output:** a renderer-independent scene, an SVG viewer and a React Flow
  adapter.
- **Abstraction for large graphs (provisional):** groups found in the edges
  (communities) or given by the domain, collapsed at first and opened level by level;
  edges between groups drawn as one weighted route per pair.
- **Path cut-out (provisional):** the paths between two nodes highlighted, also through
  collapsed groups; only the groups on the way opened, the rest faded.
- **Cluster overview (prototype):** the whole graph as nested discs, laid out per
  container and drawn with WebGL, with a fisheye lens; a click switches a small cluster
  in place to a layered layout, and its neighbours make room. Nodes can be dragged (the
  neighbours follow with the forces), bus lines are drawn as thick lines with stubs, and
  the renderer offers a galaxy style, a pseudo-3D orbit, adaptive edge dimming and names
  when zoomed in; a large graph can appear rough first and then bloom
  ([ADR 0018](docs/adr/0018-cluster-overview.md), `apps/playground/overview.html`).

### New in 0.11

All of this is provisional; the default layout and the default answers do not change.
Details are in [CHANGELOG.md](CHANGELOG.md) and the [integration guide](docs/integration-guide.md).

- **Native Node.js adapter, `@arqlet/node`:** the engine as a Node-API module (napi-rs) with
  prebuilt binaries for macOS arm64, Linux x64 and arm64 (glibc) and Windows x64. Computation
  runs on libuv's thread pool, sessions run in parallel, and the answers are byte-identical to WASM.
  Where no binary loads, `loadEngine({engine: 'auto'})` falls back to WASM and says why. The
  `query` operation is built in. On generated graphs of 3 000 nodes, four sessions sent at once took
  9 775 ms against 19 908 ms one after the other (median of 3, one loaded Apple M3;
  [results](benchmarks/results/node-adapter-20261127.md)).
- **Memory estimate and admission:** `{op: 'estimate', request}` answers the peak heap a request will
  need before it runs, so a worker pool can admit by memory. It is calibrated, not a guarantee: on the
  calibration rows it was at or above every measured peak with a margin of 1.15, and it can fall below
  on shapes left out of the fit ([results](benchmarks/results/memory-estimate-20261127.md),
  [guide, section 10](docs/integration-guide.md)).
- **Cluster overview as a server result:** `edgeIds` and `edgeData` in the answer, continuation by
  id, a deterministic `workBudget`, filling given clusters later (`start.fill`), per-container
  statistics and modularity (`containerStats`), the host's own partition through `groups`, a calmer
  partition switch (`start.carry`), and `communityAlgorithm: "leiden"` beside Louvain (default
  unchanged). See [the guide](docs/integration-guide.md#the-cluster-overview-as-a-server-result-provisional).
- **Cypher over the current view in the browser:** `loadEngine({query: true})` loads a second WASM
  module with the `query` operation; `session.query(text, {view: true})` maps hits onto the drawn boxes
  and lines ([guide](docs/integration-guide.md#querying-the-current-view-in-the-browser-provisional);
  sizes in [engine-query-wasm-20261128.md](benchmarks/results/engine-query-wasm-20261128.md)). The
  query front end uses decypher 0.4.1.
- **Metro style and octilinear refinement:** stations drawn as ticks and interchanges as pills
  (`glyph: 'tick'` and `'pill'`, the `metro` preset); `octilinearRefine` (off) makes the links outside the
  spanning tree octilinear too.
- **Incremental patch (option `incrementalPatch`, off):** a `patch` keeps what it does not touch and
  routes only what changed. On generated views a small patch took 0.11 to 0.35 of a fresh import on some
  and more than one on others, and on organic bus meshes it has more line-node hits than today's patch,
  so it stays off ([results](benchmarks/results/incremental-patch-20261128.md)).
- **Large graphs, speed and memory (one machine, Apple M3, loaded; code-index graphs, seed 1):**
  - at 1M nodes a native session imports the first view (10 000 nodes) in a median of 10.25 s
    ([throughput-1m-20261128.md](benchmarks/results/throughput-1m-20261128.md));
  - a reveal no longer rebuilds the structure of the whole graph: 7.94 to 3.33 s at 1M nodes (median of
    three, answers byte-identical; [reveal-structure-20261128.md](benchmarks/results/reveal-structure-20261128.md));
  - at 1M nodes the heap a session keeps after the import goes from 765 to 516 MB, the peak of the
    import from 3 111 to 1 147 MB and of the first overview from 6 331 to 1 707 MB (counted heap); the
    WASM overview after a 1M import, which ran out of the 4 GiB before, now completes with 2 081 MiB of
    linear memory ([memory-1m-20261128.md](benchmarks/results/memory-1m-20261128.md));
  - the second routing pass of a dense organic bus view takes 3 938 ms instead of 15 871 ms (4.03 times
    faster, median of 5), output byte-identical ([overlap-index-20261127.md](benchmarks/results/overlap-index-20261127.md)).

Not yet: full crossing minimization, guaranteed obstacle-free routes in every
case, a stable API (the native Node.js adapter `@arqlet/node` exists, provisional; no musl Linux or Intel macOS binaries). See
[docs/specification.md](docs/specification.md) section 8 for the detailed status.

## Quick start: browser demo

Requires Rust with the `wasm32-unknown-unknown` target, Node 24+ and Python 3.

```sh
rustup target add wasm32-unknown-unknown
sh apps/playground/build.sh examples/fixtures/small.json
python3 apps/playground/server.py      # http://127.0.0.1:8765
```

`build.sh` builds the WASM engine and runs the demo's tests. Pass any other
`graph.json`, for example an Intentweave export. See the
[playground README](apps/playground/README.md).

## Using the engine

Every operation is a JSON request to one dispatcher, the same in Rust, in WASM and
behind the loopback backend. In Rust, add the `arqlet` crate (newer, unreleased work:
depend on the Git repository instead):

```toml
[dependencies]
arqlet = "0.11"
```

```rust
let request = r#"{"op": "elkLayout", "graph": {
  "id": "root",
  "children": [{"id": "a", "width": 40, "height": 30}, {"id": "b", "width": 40, "height": 30}],
  "edges": [{"id": "e1", "sources": ["a"], "targets": ["b"]},
            {"id": "e2", "sources": ["b"], "targets": ["a"]}]
}}"#;
let response = arqlet::dispatch(request);
// {"ok": true, "graph": {...with x, y and edge sections...}, "diagnostics": [...]}
```

The `layout-command` binary does the same on stdin:

```sh
cargo run --release -p arqlet-runtime --bin layout-command < request.json
```

In JavaScript, `npm install arqlet` (`packages/arqlet`) is the entry point. It ships the
WASM engine, which runs in browsers and in Node:

```js
import {loadEngine, createElkLayout} from 'arqlet';

const run = await loadEngine();
const laidOut = await createElkLayout(run).layout(graph);   // an elk.layout(graph)-style call
```

`createEngineWorker()` runs the engine in a worker; `renderSvg` and `toReactFlow` draw
or map a scene.

In a Node server, `@arqlet/node` (provisional) runs the same engine natively, off the event loop,
with the same interface and a WASM fallback; `loadEngine({engine})` takes `'native'`, `'wasm'` or
`'auto'` (default: `ARQLET_ENGINE`, else `'auto'`; `run.kind` says which one loaded):

```js
import {loadEngine} from '@arqlet/node';
import {createSession} from '@arqlet/engine-client/session.js';

const session = createSession(await loadEngine({engine: 'auto'}));
```

In a browser the engine is WASM; `loadEngine({query: true})` loads the build with the `query`
operation. See the [integration guide](docs/integration-guide.md) (*A Node server: the native module*).

### Integrating: one-shot layout or a session

- **One-shot, ELK-compatible:** `createElkLayout(run).layout(graph)` takes a graph in
  ELK's JSON form and returns it laid out. Every call lays out from scratch, like ELK.
  `refine: true` only helps where the first layout has conflicts (routes through nodes,
  shared lines); on a clean drawing it returns the same drawing, a little later.
- **A session that keeps positions** (drill-down, edits): `createSession(run)` keeps the
  current snapshot and sends changes as operations on it. Unchanged parts are reused,
  changes run in order, and an answer overtaken by a new import is reported as stale
  instead of applied:

  ```js
  import {loadEngine, createSession} from 'arqlet';

  const session = createSession(await loadEngine());
  await session.import(graph);           // nodes with parentId are containers
  await session.collapse('group-1');     // or expand, toggle, apply({op: 'direction', …})
  draw(await session.scene());
  ```

  In a browser, `createSession(workerRun(createEngineWorker()))` runs the same in a
  worker, and `createSession(httpRun('/api'))` in a backend (the playground's
  `server.py`, or any host that runs `layout-command --sessions`). The snapshot stays inside the engine (or its worker): a change sends only
  itself and gets back the scene, so reading and drawing large views stays cheap
  ([measurement](benchmarks/results/protocol-resident-20261112.md)).
  `session.snapshot` holds the view's state; `await session.exportSnapshot()` gives the
  whole snapshot, to save or to hand to another engine.
- **Large graphs:** `{op: 'overview', graph}` and the WebGL renderer (see the
  [package README](packages/arqlet/README.md)).

## Large graphs: abstraction, paths and the overview

All of this is provisional and off by default; the default layout does not change. The
examples use the JavaScript session; the same requests go to `arqlet::dispatch` in Rust.

### Flexible layout per container

A graph says per container how it is laid out, and a session can change it later:

```js
await session.import({
  nodes, edges,                                   // nodes with parentId are containers
  defaultDirection: 'lr',
  containerDirections: {'service-a': 'tb'},       // lr, rl, tb, bt, or auto
  containerStrategies: {'org': 'tree', 'deps': 'organic'},   // layered, tree, radial, organic
  containerRouting: {'deps': 'straight'},         // orthogonal, polyline, straight, …
});
await session.apply({op: 'direction', nodeId: 'service-a', direction: 'lr'});
await session.apply({op: 'strategy', nodeId: 'org', strategy: 'radial'});
```

### Groups and drill-down

Large containers and flat graphs are divided into groups that start collapsed; a
collapsed group is one box, and the edges it exchanges with another group are one route
that carries their number in both directions (`weight`, `backWeight` in the scene). An
input edge that already stands for several (a pre-aggregated relation) says how many with
`weight` (`{id, kind, source, target, weight: 12}`); it counts as many in these routes, in
bundles, in the filter's recount and in the overview's pull, and does not move anything.

```js
await session.import(graph, {options: {
  communities: 40,                       // divide containers of more than 40 children (Louvain)
  communityHubs: {minLinks: 50},         // but leave hubs out: they stay as themselves
  groups: {'fn-1': ['Billing', 'Invoices']}, // or groups the domain gives: a path of names per node
  levelOfDetail: {depth: 1},             // and/or collapse containers from a depth or by kind
}});
await session.toggle('group:#:Billing'); // open a group in place; the others keep their place
```

Given groups come first; Louvain only divides what is still large. Groups exist only in
the view: the source graph is never changed. In the playground: *Communities above*,
*Domain groups*, *Level of detail*, and the example *Flat call graph*.

The same words apply to both views (the session's layered view and the cluster overview):
`groups`, `communities` divide what is large; `levelOfDetail: {depth, kinds}` says what is
collapsed at first, and the user opens it (`toggle`, `reveal`, a double-click in the
overview).

### Path cut-out

`trace` finds the nodes and edges on the shortest (or all) directed paths between two
nodes, also inside collapsed groups, and tells which boxes and routes of the current
view carry them and how far every other node is. `reveal` opens only the groups on the
way: the other children of an opened group wait in a collapsed `+N more` box. With
`edgeKinds` the paths follow only edges of those kinds (the data flow, say, not the calls).
`neighbourhood` answers the same way for the nodes within some hops of a node.

```js
const path = await session.trace('a', 'z');                 // read only; {mode: 'all'} for every path
const flow = await session.trace('a', 'z', {edgeKinds: ['imports']});   // along these edge kinds only
const near = await session.neighbourhood('a', {hops: 2, direction: 'out'}); // what a leads to, two hops; 'in', 'both'
await session.reveal(near.nodes);
renderSvg(svg, await session.scene(), {trace: {...path.visible, distance: path.distance, fade: true}});
await session.reveal(path.nodes);                            // only as far as needed; {partial: false} opens whole
```

In the playground: section *Path* (from, to, *Trace*, *Reveal path*, *Fade others*,
*Show a node*).

### Details

`details` (read only) tells what the engine knows about a node or an edge and the scene
does not show: the groups above a node, the box that shows it when it is inside a
collapsed group, what a box holds, and for a drawn line the edges of the graph it stands
for in each direction. Domain attributes stay with the host, which looks them up by id.

```js
const {node} = await session.details({nodeId: 'a'});         // node.parents, node.shownAs, node.bounds, node.children
const {route} = await session.details({edgeId: 'e7'});       // route.edges, route.edgeCount, route.opposite
```

In the playground: select a node or an edge; the line *Engine:* below the edge details.

### Search, focus and bookmarks

`find` searches the whole graph by name or id, also inside collapsed groups, and names
the box that shows each match. The view controller's `focus` opens what hides a node
(one undo step), selects it and hands the host the bounds to center the camera on.
`bookmark` keeps the view (open groups, pages, filter, highlight, selection) as a value,
`encodeBookmark` turns it into URL text, and `openBookmark` opens it again; a bookmark of
another graph is refused (the engine's `digest`; changed shapes, directions, strategies,
routing and ports do not make it another one). For links, `compactBookmark` gives a short
text (only what the user changed); opened on another revision of the graph it restores what
still exists and reports the rest ([integration guide](docs/integration-guide.md), section 7).

```js
const {matches} = await session.find('parser', {limit: 10}); // best first: exact, prefix, word start, anywhere
await view.focus(matches[0].id);                              // state.focus = {nodeId, bounds, shownAs, serial}
location.hash = `view=${(await view.compactBookmark()).text}`;
const {missing} = await view.openBookmark(location.hash.slice(6)); // ids the graph no longer has
```

In the playground: *Find* in the section *Path*, and *Link to this view*.

`navigate(direction)` moves the selection by keyboard: to the nearest box left, right, up
or down, to the container or its first child, between siblings, or along an edge; the
camera follows `state.focus`. In the playground: arrows, Shift+arrows, `[` and `]`, Enter.

`peek` looks into a collapsed container without opening it: its contents laid out on
their own as a small scene, and per child the edges that cross its border. In the
playground: *Look inside* or Space on a selected closed container.

### Filter

`filter` hides nodes by kind or id (each with what it holds) and edges by kind, without
a new import: what stays keeps its place, and a route that stands for collapsed content
counts only the edges still shown. With `compact: true` the view is laid out again
without what is hidden, so the rest closes up (positions change). The next filter
replaces it; `{}` shows everything.

```js
await session.filter({nodeKinds: ['test'], edgeKinds: ['imports']});
await session.filter({nodes: ['vendor']});                   // a container with all it holds
await session.filter({nodes: ['vendor'], compact: true});    // and close up the gap
await session.filter({});                                    // everything again
```

In the playground: section *Filter* (a box per node kind and edge kind, *Close up*).

### Graph changes

`patch` changes the graph of a view without a new import: `{nodes, edges, removeNodes,
removeEdges}` (removals first; a removed node takes what it holds and its edges). The
view keeps its state (collapsed containers, filter); a view with a level of detail,
communities or groups, or with buses, is laid out as an import of the changed graph lays
it out (the drawing depends only on the graph and the view; the layout option
`incrementalPatch`, off and provisional, keeps untouched places instead, see *New in 0.11*). A host can start with aggregated edges between collapsed
containers and load the member edges of a container when it is opened:

```js
await session.expand('billing');
await session.patch({edges: memberEdgesOf('billing'), removeEdges: aggregatedEdgesOf('billing')});
```

### Cluster overview

For a whole graph of tens of thousands of nodes, `{op: 'overview', graph}` lays it out
as nested discs and the WebGL renderer draws it; a cluster can switch in place to its
layered layout. A fisheye lens follows the pointer (enlarging what is under it and its
labels, picking through it), and the discs can breathe while nobody touches the view:

```js
bindOverviewNavigation(canvas, renderer, {
  lens: () => ({radius: 180, magnification: 3}),
  idle: {after: 8000, breathe: {amplitude: 0.06}},   // off under reduced motion
});
```

A host that computes its own communities (for example with Leiden) passes them as
`options: {groups: {nodeId: ['package', 'community']}, communities: 0}`: the overview shows
exactly that partition, nested, with stable group ids, and can switch to another partition
of the same nodes by node id ([integration guide](docs/integration-guide.md#showing-your-own-partition-provisional)).

Paths and neighbourhoods work there too: the overview session traces on its graph, and
the viewer draws the path over the discs that show it and opens the clusters on the way:

```js
const answer = await overview.trace('a', 'z');               // or overview.neighbourhood('a', {hops: 2})
renderer.setState({trace: pathOf(model, answer)});           // amber path, the rest dimmed
for (const [id, r] of revealPathDecisions(model, pathOf(model, answer))) decisions.set(id, r);
```

For hierarchical exports the overview can gather and fold what adds little (all off by
default): `satellites` gathers a node with the siblings that send most of their edges to it
(`<hub> +<n>`), `chains` draws a chain of single children (a package with one module
with one file) as one disc, and `groups` takes the domain's groups as for an import. Added
clusters are named after their most connected member (`≈ <name>`). A config set's
`overview.levelOfDetail` collapses from a depth or by kind, and the renderer draws a kind
as a circle, square, octagon or diamond:

```js
const {overview} = await run({op: 'overview', graph, options: {satellites: 0.6, chains: true},
  configSet: {...base, overview: {levelOfDetail: {depth: 0}}}});
const renderer = createOverviewRenderer(canvas, overviewModel(overview), {shapes: {service: 'square', package: 'octagon'}});
```

Nodes can be moved: the overview lays itself out again from the moved node's new centre,
the other nodes of its cluster settle around it, and a cluster that a node leaves closes up
(the overview page sends the pointer while dragging, so neighbours follow live):

```js
const answer = await overview.layOut({start: {moved: {[id]: {x, y}}}});
renderer.morph(overviewModel(answer.overview));
```

A node of shape `busLine` (a CAN, LIN or Ethernet bus) is drawn as a thick line with a
stub to each member instead of a disc, and picking hits the line; with the option
`busRows` the members of a bus line up along it.

The renderer has a few looks of its own (all provisional):

```js
renderer.setGalaxy(true);                          // glows and stars, faint lines, light that adds up
renderer.setOrbit({yaw: 0.4, pitch: 0.25, depth: 400});   // pseudo-3D: a drag turns it, Shift-drag pans
renderer.setNames({nodes: true, details: true});   // names (with kind and links) once a disc is 6 px across
// createOverviewRenderer(canvas, model, {edgeDimming: true}) (the default) dims edges by how many
// overlap on a pixel, so a dense mesh does not turn into a white tangle.
```

In the galaxy style, when nobody touches the view, the galaxies seem to rotate and shear
against each other (instead of breathing; bounded, nothing drifts away), and the stars
twinkle. For a graph that takes a while, the overview page shows a rough
overview first (the coarse clusters with their strongest links) and lets the full one
bloom out of it (`apps/playground/progressive.js`).

A host that computes the overview on a server can bound it and continue it (all provisional,
[integration guide](docs/integration-guide.md#the-cluster-overview-as-a-server-result-provisional)):
`workBudget` makes the answer valid when the budget runs out and says what was left out;
`start.fill` arranges chosen clusters later; `start.carry: true` starts a switch between two
partitions from the old places and reports the `movement`; `containerStats: true` adds the inner-edge
share and modularity per container; `edgeIds: true` lets a host without the graph map traces onto
edges; `communityAlgorithm: "leiden"` finds communities with Leiden instead of Louvain.

See the [package README](packages/arqlet/README.md) and `apps/playground/overview.html`.

The engine computes the same on every platform: native builds (Linux x64 and arm64,
macOS arm64, Windows x64) and WASM give identical responses (checked in CI by
`tools/platform-parity.mjs`), so a backend and a browser can continue each other's work.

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

## License

Copyright 2026 Benjamin Becker.

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
