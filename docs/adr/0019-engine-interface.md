# ADR 0019: An own engine interface: typed operations, sessions in Rust and JavaScript, a columnar data path

Date: 2026-11-12.
Status: accepted (2026-11-12); steps 1 and 3 implemented in part, step 2 and 4 done (see Steps).

Related: [ADR 0006](0006-reactive-layout-session.md) (reactive sessions), [ADR 0008](0008-engine-client-viewer-boundaries.md)
(engine, client, viewer), [ADR 0018](0018-cluster-overview.md) (cluster overview).

## Context

Arqlet's interface today is one JSON dispatcher: `dispatch(&str) -> String` in Rust, `lw_run` over JSON in WASM, the
same JSON behind the loopback backend. Hosts call it in three ways:

- **ELK-compatible, one shot** (`elkLayout`, `createElkLayout`): a graph in, positions out, every call from scratch.
- **Operations on a snapshot** (`import`, `toggle`, `reveal`, `direction`, …), with revision checks; in JavaScript
  wrapped by `createSession`.
- **The overview** (`overview`), which answers with parallel arrays instead of objects.

What 0.2 and 0.3 added (sessions that keep positions, groups and drill-down, path cut-outs, the overview with in-place
structure) does not fit ELK's model, which knows neither state between calls nor views of a graph. Integrations ask for
both a Rust interface (backends) and a JavaScript one (browsers, TypeScript products).

Two properties of the current protocol limit large graphs
([message sizes](../../benchmarks/results/message-sizes-20261112.md)):

1. **The state travels with every request.** An edit sends the whole snapshot and returns a whole one. At 10 000 nodes
   with 105 visible boxes, one `toggle` request is 3.86 MB, and the answer is as large. In the browser each of them is
   copied into the worker (structured clone) and parsed into WASM memory.
2. **Everything is JSON objects keyed by string ids.** Fine for control and small views; for whole graphs and
   positions it is several times larger than columns of numbers (the overview's columnar answer is about 5× smaller
   than the snapshot of the same graph).

The goal of 100 000 nodes and more is unmeasured. The interface should not have to be replaced to reach it, so the data
path for large graphs is designed now and built when measurements ask for it.

## Decision

### 1. Three layers

1. **Protocol.** Every operation is a variant of one typed `Request` enum and answers with one typed `Response`, in a
   protocol module that the facade crate exports (`#[serde(tag = "op")]`, field names as today). JSON is its
   serialization; `dispatch` parses into `Request`, handles it, and writes `Response`. The JSON format does not change
   in this step: every request the tests and the playground send today must parse and answer byte-identically. Each
   response carries a `protocolVersion`; snapshots and scenes keep their `schemaVersion`.
2. **Sessions.** The interface for hosts. A session owns the state (snapshot, view, revisions) and offers methods:
   `import`, `toggle`, `expand`, `collapse`, `reveal`, `trace`, `apply` (any other operation), `scene`, `overview`.
   The same session exists in Rust (`arqlet::Session`) and in JavaScript (`createSession`, as today); names and
   semantics match. Revision checks live inside the session, so a host cannot apply a stale answer by mistake.
3. **Adapters** for other worlds, outside the core interface: ELK (one shot, kept for compatibility and comparison),
   Intentweave exports, React Flow output, the SVG and WebGL viewers.

### 2. Rust and JavaScript as equals

- Rust: `Session` with typed options (`#[non_exhaustive]` structs, `Default`), `Result` errors, no JSON in the API.
- JavaScript: `createSession(run)` over the WASM engine, a worker or the backend; hand-written `.d.ts`, the data types
  generated from the Rust types (`ts-rs`, as today).
- One protocol underneath both, so a backend session and a browser session can hand a view to each other (split mode).

### 3. State stays where it is computed

A session keeps its snapshot inside the engine: in WASM memory, in a native process, or in the backend. A request then
names the session and the change (`{op: "toggle", session, nodeId, expectedRevision}`), not the whole state; the answer
carries what changed (the scene or the delta), not the whole snapshot. A snapshot is exported only on request (save,
hand-over between backend and browser, undo history). The operations on a passed snapshot stay as they are, for hosts
that hold the state themselves.

The core crates stay pure and synchronous: the session store (handles, lifetimes) lives in `crates/runtime` and the
adapters (`crates/wasm`, the backend), not in `model`, `layout` or `view`.

### 4. A columnar data path for large graphs

Designed now, built step by step when measurements ask for it:

- **Interned ids.** At import every node and edge id gets a dense `u32` index; columns use indices, the string ids are
  kept once in a table.
- **Columns for bulk data** (struct of arrays): nodes (parent, kind index, size), edges (source, target), results
  (x, y, width, height per node; route points as offsets into one coordinate array). The overview already answers this
  way; `overviewBuffers` and the WebGL renderer consume it.
- **Zero-copy reads in the browser.** Bulk results are typed-array views (`Float32Array`, `Uint32Array`) into WASM memory,
  valid until the next change of that session; a host that keeps them copies them.
- **Between worker and page:** results move as transferable `ArrayBuffer`s (no copy, no special headers) by default.
  **`SharedArrayBuffer`** (one memory read by page and worker while the engine computes, for example for progressive
  publications and live positions) is an optional mode: it needs cross-origin isolation (COOP/COEP headers), which a
  host must opt into; the interface reports whether it is available and works the same without it.
- **Between backend and browser:** the same columns as a binary frame. Apache Arrow IPC is the first candidate (zero-copy
  readers exist for Rust and JavaScript), weighed against its dependency size; JSON stays for control and small views.
- **Natively:** slices into the session's columns; memory-mapped files for very large graphs only if a measurement asks
  for it.

Determinism does not change: columns are filled in the same fixed order as today's objects, and output stays identical
for any thread count and on every platform.

### 5. Stability rules

- The facade crate (`arqlet`) and the npm entry (`arqlet`) export the protocol, the session and the adapters; the inner
  crates stay free to change.
- New options are additive and omitted when default (as today); enums and option structs are `#[non_exhaustive]`.
- Removal goes through `#[deprecated]` and a release note; `cargo-semver-checks` in CI once the API is meant to be
  stable.
- Every provisional part stays marked provisional until accepted.

## Steps

Each step keeps every existing test and the stored refinement fingerprints, and runs in all three deployment modes.

1. **Typed protocol.** `Request`/`Response` for the existing operations; `dispatch` goes through them; a test sends every
   request of the test suite and the playground fixtures through parse and serialize and compares the JSON.
   *Done in part (2026-11-12):* `arqlet_runtime::protocol` (re-exported as `arqlet::protocol`) types the import and every
   operation on a snapshot field by field; the read-only and tool operations (scene, trace, overview, ELK, metrics,
   refinement of parts, references) are variants that still carry their fields as a JSON object, and their answers are
   still JSON text (`Response::Encoded`). `dispatch` parses, handles and writes through it; a test compares 68 requests
   (29 answered, 39 refused) byte for byte with the dispatcher before, and one that every typed request written back
   gets the same answer. Open: the fields of those operations and typed answers.
2. **Measurement.** Time per operation split into parse, compute, serialize and transfer (native, WASM in Node, worker
   in Chrome), at 10 000, 50 000 and 100 000 nodes; results with machine and revision in `benchmarks/results/`.
   *Done (2026-11-12, [results](../../benchmarks/results/protocol-20261112.md)):* in the browser path the protocol is
   83–87 % of a scene request but 2–23 % of a toggle, whose time is layout work; large inputs move in hundreds of
   milliseconds. So step 3 (resident state) comes next; steps 5–6 wait. The worker was measured with Node's
   `worker_threads`, not in Chrome.
3. **Sessions with resident state.** `arqlet::Session` in Rust; a session store in the runtime; WASM entry points that
   keep a session (`lw_session_open`, `lw_session_run`, `lw_session_close`); `createSession` uses them when available.
   Measured against step 2.
   *Done in part (2026-11-12):* `arqlet_runtime::engine_session::EngineSession` (`arqlet::Session`), a plain value that
   keeps its snapshot; requests without `snapshot` (versions default to the session's own), answers with revision,
   layout version, collapsed containers and the scene; `load`/`export` for hand-over. WASM keeps sessions by handle
   (`lw_session_open`, `lw_session_run`, `lw_session_close`), the worker by message, and `createSession` uses them
   by default where the engine offers them (`resident: 'auto'`, since the measurement below; `false` sends the
   snapshot as before). The backend keeps sessions too (2026-11-12): `layout-command --sessions`
   is one long-running process with one JSON message per line; the playground backend serves it at `/api/session` with
   random keys, one message at a time, a time limit per message (it restarts the process; the sessions are lost and
   answered as unknown) and at most 32 sessions; `httpRun` is its `run` in JavaScript. A size limit in bytes for the
   sessions with least-recently-used eviction followed with ADR 0023 R7 (`--session-bytes`). Open: deltas instead of whole
   scenes.
   *Prepared source (2026-11-18):* the snapshot shares its source graph (`Arc<Graph>`) and keeps the view's structure
   (`Snapshot.structure`, not serialized: groups, communities and rests, keyed by the source and the options they depend
   on), so a session's toggle does not copy, structure and validate the whole source again; at 1 000 000 nodes 8.5 s →
   3.8 s per toggle, byte-identical ([results](../../benchmarks/results/sessions-prepared-20261118.md)). The structure keeps
   an index of its graph (`arqlet_model::GraphIndex`, decision 4 for the projection), and the projection walks it
   (`arqlet_view::project_indexed`): 3.9 s → 2.5 s per toggle at 1M on the same load, byte-identical
   ([results](../../benchmarks/results/sessions-indexed-20261118.md)); the layout of the view is now two thirds of a toggle.
   The import walks the same index for its selection, collapsed containers and budget (1M: 16.5 s → 10.6 s,
   byte-identical). *Lean snapshots (2026-11-18, provisional):* an import with `omitSource` leaves the source graph out
   and sets `sourceDigest` (FNV-1a over its JSON); requests on that snapshot bring the graph as `source`, which the
   engine resolves as the import did and checks before use, and answer without it again (a changed source comes back
   whole); at 1M the import answers 7.3 MB instead of 187 MB
   ([results](../../benchmarks/results/import-index-20261118.md)). One-shot requests still send the graph; sessions do
   not.
   *Precomputing for a host (2026-11-18, provisional):* the `communities` operation (`arqlet::community_groups`, npm
   `communityGroups`) answers the view's groups and communities as the `groups` option takes them, so a backend computes
   them once and later views (also in a browser) take them without Louvain; `arqlet::import` and npm `importGraph` run the
   import as a library call. A native Node binding (`crates/node`) is still a placeholder. Measured
   ([results](../../benchmarks/results/protocol-resident-20261112.md)): a trace 20–30× and a scene 4–6× faster in the
   browser path, an edit with its scene 1.2–1.6× (its time is layout work).
4. **Columnar results**: positions and routes as typed arrays from a session, zero-copy in the browser; the overview
   moves onto the same buffers.
   *Done (2026-11-18):* the `columns` request of a session (`arqlet_runtime::columns::SceneColumns`) answers
   with the id tables and each column's name, type and length, and keeps the numbers in the session until its snapshot
   changes: node bounds (`f32`, x y width height), parent index, flags, kind and shape, route ends as node indices, weight, flags,
   route offsets and one array of route points, and the rest of the scene the same way: ports (node, edge, flags, side,
   position), boundary crossings, placed labels, rows (with their node), conflicts (kind, and the nodes and routes each
   names as indices behind offsets, `NONE` for one outside the scene) and junctions. Strings are kept once in tables
   (ids, labels, texts, kinds, reasons; the edges that ports and crossings name), the extent, `showPorts` and the buses
   stay in the JSON description. WASM: `lw_session_column(id, index)` gives a column's address, and
   `openSession().columns()` returns typed-array views into the module's memory (no copy; valid until the next request
   or a growth of the memory). In the worker the columns are copied once and transferred (`postMessage` with a transfer
   list). `createSession().columns()` falls back to `columnsOfScene(scene)` where the engine keeps no columns (backend,
   `resident: false`); a test checks that engine and fallback give the same arrays. Coordinates are `f32`.
   The overview uses the same path: a session's `overview` request with `columns: true` keeps `x`, `y`, `r`, `parent`,
   `kind`, `edges` and `links` as columns (`OverviewColumns`; a continuation with `positionsOnly` only `x`, `y`, `r`),
   `lw_session_overview_column`, `createOverviewSession(run, {columns: true})` (opt-in: typed arrays index like arrays,
   but JSON cannot carry them, so a host that sends positions back as `start` gets plain arrays made for it). Positions
   stay `f64`; a test compares the numbers with the JSON answer and the viewer's model and vertex buffers from both.
   **Measured** ([results](../../benchmarks/results/columns-20261118.md), load 4 to 2 on the machine, one run per size): the
   scene is 3.3–3.7 times smaller as columns (the strings, a quarter of the column side, cap it), and 8.2–8.6 times faster
   to the page in a small view (the transfer dominates there) and 1.8–1.9 times in a full one (the engine's own work
   dominates). The overview's continuation is 1.7 times faster at 10 000 and 100 000 nodes, but its answer is 25–34 % larger in bytes (JSON positions are rounded to
   hundredths); the whole answer is layout time and shows no effect. So columns buy time, not bytes, and the binary
   frame of step 5 should weigh `i32` hundredths for positions. The SVG viewer takes columns (`renderSvg(host, columns)`
   through `sceneOfColumns`; same markup as from the scene, tested). Drawn in Chrome (load 18.7, not quiet), the saving
   is the engine call (small view 15.6 → 3.4 ms, 10 000 boxes 617 → 456 ms) and the page's total 1.4 times and 7 %
   less; drawing itself is DOM work (158 000 elements, 550 ms with paint) and does not change, and the conversion costs
   0.4 and 6.7 ms, so the viewer does not read the columns by index.
5. **Columnar input and binary frames** between backend and browser, if step 2 shows that parsing or transfer
   dominates.
6. **Optional shared memory** (`SharedArrayBuffer`) for live positions and progressive publications, behind a capability
   check.

## Consequences

- One interface for every host and language: sessions in Rust and JavaScript over one protocol; ELK stays an adapter.
- The large-graph path is planned from the start without being built before it is measured: steps 4–6 only follow a
  measurement that asks for them.
- A session store adds state with a lifetime to the runtime: sessions need closing, a size limit, and an export for
  hand-over; stale answers are still refused by revision.
- `SharedArrayBuffer` constrains hosts (cross-origin isolation); it stays optional, so the interface works without it.
- Arrow would be the first larger dependency outside the core; it is decided by measurement and recorded with source,
  version and license before it is added.

## Not decided here

The binary format (Arrow or a smaller own layout), the size limit of the session store, whether deltas or whole scenes
are returned after an edit, and when the protocol is declared stable.

## Addendum (2026-11-29, #262): interned ids for the source graph

Provisional. Decision 4 planned dense `u32` indices for node and edge ids. This addendum measures where string keys cost
today, chooses the scheme, and orders the work. Measurements: [interned-ids-20261129.md](../../benchmarks/results/interned-ids-20261129.md).

### Where string keys cost (main at f9c4cb3, 1M nodes, native session, `sample` profile)

After #260 and #263, a toggle, a reveal and a small patch cost 1.8 to 2.8 s, of which 1.3 to 1.5 s is the layout of the
view (its own maps, not the source graph's) and 0.3 s the projection. The source graph's string keys now cost most in the
import (8.65 s wall, 7.2 s of samples on the engine's thread):

| where | samples (ms) | what |
|---|---|---|
| `validate`: `BTreeMap<&str,_>` of nodes, `BTreeSet` of edge ids, parent walk | about 1 700 | 1M and 1.5M string inserts, each comparing paths that share most bytes |
| `NodeLookup::get` (binary search by comparing ids) | 929 | `GraphIndex` parents and ends (4M lookups), `select_visible` (`index.node[id]`, four passes) |
| `prepare_import` self | 556 | `parents: BTreeMap<String, Option<String>>` (1M cloned ids), `BTreeSet<String>` selection |
| `overview::index_of` / `ends_of` (the communities) | about 450 | `BTreeMap<&str, usize>` rebuilt per call |
| `GraphIndex::of` | 379 | owned `BTreeMap<String, usize>` (clones every id) |

String comparison was 43 % of the import's samples and the allocator 10 %. Toggle (30 % / 9 %), reveal and patch are
dominated by the layout (`place`, `crossings`, `reserve_once`, routing channels), which an id table of the source graph
does not touch; the projection (`merge_aggregated_pairs`, `project_indexed`, 0.3 s) is the only source-graph share left
there. So the order is: import (validation, selection, structure's lookups) first; the projection second; the layout's own
maps are a separate job (its keys are per-view and small).

### The scheme

- **One id table per source graph.** `arqlet_model::ids::IdIndex` (built, step 1) gives each id of a list its position
  as a `u32` (limit `MAX_IDS`, checked by `validate` before anything is indexed, so 32-bit WASM and 64-bit hosts index the
  same) and finds it by hash (open addressing, 8 bytes a slot, upper hash half as a tag; the hash is computed in `u64`,
  fixed byte order). The ids stay where they are, in `Graph` (`String` per node, as the boundary and the public structs have
  them); the table borrows them. Nothing that is serialized or public changes, which keeps the JSON in/out and the
  published struct layouts as they are. A later step may intern the ids into one `Arc<str>` table that `Graph` shares;
  that needs the public `Node::id: String` to change, so it is a breaking change and waits for a measurement that asks.
- **Order.** Today's output order is the node order of the graph and, where ids decided (seeds among equals, neighbours),
  the order of the ids in bytes; `NodeLookup::values()` keeps that order and the table never replaces it: the hash decides
  only where a probe starts, so no answer depends on it. The hash has no seed (the core takes no host randomness), so ids can be built to collide: a table whose probe or cluster passes 256 slots gives way to a list sorted by id (O(n log n), as the ordered maps were), with the same answers. First node of an id wins where the old maps had `entry().or_insert`,
  the last where they collected into a map; both are explicit constructors (`first`, `last`, `unique`).
- **Survival through patches.** Positions are positions in `Graph::nodes` and `Graph::edges`, as `GraphIndex` already has
  them, so a patch that removes nodes renumbers (`remap`, as `lookup_after` does) and one that adds appends. Tombstones were
  weighed and rejected for now: the layout and the output iterate nodes in order, and a tombstone would have to be skipped
  in every walk, with no measured gain (the table is rebuilt in one pass over the ids, about 0.1 s at 1M, and a patch's
  structure is not built from it). A persistent table (kept with the structure, updated by the patch) is the next step if
  the 0.1 s shows in a profile.
- **Where it is built.** Per pass, dropped after (step 1: validate, `GraphIndex` build, selection in `select_visible` and
  `prepare_import`, the communities' `index_of`). Kept per source graph (inside `NodeLookup::Shared`, replacing the binary
  search) is step 2, because it changes the public enum (breaking, provisional).

### Order of work

1. (built, PR for #262) the table; validation, the index build, the import's selection and the communities' lookups on it.
2. `NodeLookup::Shared` with a kept table (public enum changes; stated as breaking), `GraphIndex::of` without cloned ids,
   one table shared by validate and the index (one hash per id in the whole import).
   (built, 2026-11-29: `ids::Table` holds the positions by hash and reads the ids from the graph's node list, so
   `NodeLookup::Shared` keeps 8 bytes a node and no order; `validate_resolved` hands its table, parents and ends to
   `GraphIndex::resolved`; `lookup_after` copies the table and places the new ids when nothing moves, otherwise builds it.
   Measured shares of the 1M import after step 1: `structured` copying the graph 1.2 s, index 0.4 s, ordering all ids 0.3 s,
   validation twice 0.6 s, the merge's map of all edges 0.1 s; see the results file of step 2.)
3. The projection on indices (`merge_aggregated_pairs`), then the patch's `apply`/clone costs.
   (first part built, 2026-12-01: an abstracting view's projection, `lift_edges` and `merge_aggregated_pairs` are one walk over
   the edges by index (`arqlet_view::project_merged_indexed`) that builds only the edges the view keeps, instead of a copy of
   every edge that it then merged; the containers are looked up in the index, not collected from all nodes; the patch's
   restructuring copies the view's nodes only where it has communities. A small patch on a resident 1M-node session: about
   2.0 s to about 0.5 s with the layout immediate, `benchmarks/results/patch-cost-20261201.md`. Open: the patch still copies the
   node and edge lists once (`Graph` clone, the shared list is copied on the first append) and frees the old ones, which is now
   most of its cost; avoiding that needs the session to own the snapshot through the patch, with an undo for a layout that
   fails, or lists that share a prefix.)
4. The layout's string maps, by their own measurement.

Measured again 2026-12-05 at 100k, 500k and 1M ([interned-ids-20261205.md](../../benchmarks/results/interned-ids-20261205.md)): the
source graph's string keys are about 10 % of the import and 8 % of a toggle, reveal or patch at 1M (all in `scene_of`, which the
second part of step 3 trims: a lookup of the scene's ids among the source's parents instead of a sorted set of all of them, and
runs of equal parents in `count_children`). The layout of the bounded view is 65 to 90 % of those operations and grows with the
source graph (0.44, 0.78, 1.26 s at 100k, 500k, 1M), so the next job is the layout's own maps and the reason for that growth, then
the patch's clones and drops.

### Requirements from the owner: the table must not block these (none is built here)

The session is meant to become an in-memory graph for views: one source per session, one writer, changes as patches,
read-only queries. The table is the identity layer such a store needs; each use attaches as follows.

1. **Properties and content (`payload`, ADR 0023 R1).** Columns indexed by node or edge position: `Vec<Option<Value>>` or a
   sparse map keyed by `u32` per property key, held in the session next to the source graph. A patch edits them through the
   same remap (removals renumber, additions append) that `lookup_after` applies to the index. The table gives id to
   position at the boundary (`get`) and position to id by the graph's own list; payload never goes into `Node`, so the
   canonical graph, view and scene stay separate types.
2. **The Cypher store (`arqlet-query-model`, `GraphStore`, ADR 0021).** `ModelStore` reads the graph in place and needs id
   to node (a `MATCH` by id or property) and an edge's ends. The table plus `GraphIndex::{parent, ends}` is exactly that on
   `u32`; `ModelStore` can hold an `Arc` of the source's index instead of building its own maps, and its node and edge
   handles become the positions (they must be stable for one revision only, which positions are). `arqlet-query-model`
   depends only on `arqlet-model`, so the table living in `arqlet-model` keeps the query layer free of the layout crates
   (`tools/check-query-isolation.mjs`).
3. **Diff of two revisions by id (`diff` then `patch`).** Build the table of the old and of the new list and walk the
   shorter against the other: ids in the new but not the old are additions, the reverse removals, and equal ids compare
   field by field by position. It is linear with hashing (no sort of ids), and its order is the node order of the new
   graph, so the patch it gives applies in a fixed order. `IdIndex::unique` already reports the first repeat, which a diff
   needs to refuse an invalid revision.

What the scheme leaves open: a persistent table updated by patches (step 2 or later), a shared `Arc<str>` id store, and the
position stability across revisions that a store handing out handles would promise (positions renumber on removal today;
a store would hand out per-revision handles or add tombstones then, with a measurement).
