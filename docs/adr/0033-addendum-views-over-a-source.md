# ADR 0033, addendum: views over a shared source (#366)

Date: 2026-12-02.
Status: proposed; the first slice of step 2 is built, provisional (#366). Builds on [ADR 0033](0033-shared-source-many-views.md)
and its [addendum on concurrent reads](0033-addendum-concurrent-reads.md) (#353). The canonical descriptor and `viewKey` (#367) are in
[their own addendum](0033-addendum-view-descriptor.md); leases (#368) are not built.

## What is built

A **source** (`arqlet_runtime::views::Source`) holds what is the same for every client of a data set: the whole graph, the query
store (index, tree, row maps, property indexes) and the content. A **view** (`views::View`) holds what one client chose and what
that derives: a `ViewState` (the view limit, the options, the edits it accepted, the source revision it is on) and a drawing (the
snapshot of the view's selection, an `EngineSession` that holds no graph or content of its own beyond that selection) with a cache
of reads. `shared_views::SharedViewStore` keeps sources and views by handle for a process (native, `@arqlet/node`) and in the WASM
module (one thread, the same store); `EngineSource` and `EngineView` are the API of `@arqlet/engine-client` and `@arqlet/node`
(`openSource(graph)`, `source.openView({limit, options})`, `source.write(request)`, `view.run(request)`, `close`).

- **Sharing.** The whole graph is one `Arc<Graph>`: a view's selection (`prepare_import_shared`) takes it as the snapshot's whole
  graph, and a view of a graph within its limit shares it as its structure. The query store's index, tree, row maps and property
  indexes are reference counted (`QueryCache` keeps them in `Arc`s; a session holds the only reference, so changing them in place
  copies nothing and a session's answers and weight are unchanged): `QueryCache::share_for` gives a view a cache over the same
  objects, with its own structure and view data. A read that builds something the source's cache lacks (the row maps of a
  property read, a property index) hands it to the source afterwards (`adopt`), so the next view shares it. A graph of more nodes
  than the view limit is the case measured; a graph within the limit and without a derived structure is copied by a view (it is
  at most 10 000 nodes).
- **The source's writer** is an `EngineSession` over the whole graph with an empty view (a bounded import of limit 1, never laid
  out, in the session mode `onDemand`). It takes `patch`, `payload`, `change` and `diff` with `apply` exactly as a session does (a
  patch carries the index over). Each successful write publishes the next **source revision** (1 at open). The writer is the
  step 1 object: one revision in place under the write lock, readers under the read lock. A write does not touch the views.
- **Locks.** The store's book, then the view, then the source. A read of a view takes view and source shared (any number at once,
  also on one view); a read that must build, and an edit, take the view exclusively and the source shared (edits of different
  views run at once and none holds the source's write lock); a write takes the source exclusively and waits for the readers.
- **Staleness.** A view on revision N when the source is at N+1 is stale. Its next request first catches up and the answer says
  so: `caughtUp: {from, to, rebuilt, replayed, skipped}`. When only the content changed (`graphChanged: false`) the view keeps
  its drawing and reads on; when the graph changed the view is drawn again from its state on the new graph, its accepted edits
  replayed in order (an edit that no longer applies is dropped and counted in `skipped`). The drawing is not patched
  incrementally in this slice: a catch-up costs one layout and the replay (a view may be bounded, so the layout is). Its `revision`
  and `layoutVersion` go on counting from the drawing it replaces, so a host's expected values from before are refused. Every
  answer of a view names `sourceRevision`; a view never answers an older revision silently.
- **What a view refuses.** `patch`, `payload`, `change`, `diff`, `add` (the graph and the content are the source's; add nodes with a
  patch to the source), `content`, `changesSince`, `revisionKey` (the content and the change log are the source's), `release`,
  `layoutMode`, `import`, `load`, `keep` and `recall` (a view is opened, not imported; its state is its edits), each with a reason.
  `memory` answers for the view alone (`scope: "view"`, beside the source's weight). `layout: "defer"` at `openView` opens without laying out.
- **Source writes** take `expectedSourceRevision` (refused as stale when the source has moved on) and refuse `expectedRevision` and
  `expectedLayoutVersion`. The writer's record of deferred patches is let go after each write. What a catch-up cannot replay is answered
  in `caughtUp.dropped` and kept in `ViewState.dropped`; a request that names a drawing from before such a catch-up is refused. The other operations are the session's:
  edits (toggle, reveal, direction, ...), `scene`, `export`, `trace`, `peek`, `columns` and so on, on the view's drawing.
- **Eviction.** One limit in bytes over all (`sessionBytes` for the native engine's views). A source is weighed once (graph,
  content, read structures), a view by its own drawing and what its cache holds alone. Over the limit the least recently used idle
  view goes first (it answers `{unknown: "view"}`; the host opens it again from its state), then an idle source that no view holds.
  A source that views hold is not dropped for the limit (the limit is soft); closing a source closes its views (they answer
  unknown). The alternative of dropping a source and giving its views "unknown" is not built.
- **The session is unchanged.** `EngineSession` is still one object holding source and view; its answers, fingerprints and
  platform parity are the same bytes. Expressing it as a source plus one view is not done.

## Measured

`benchmarks/results/views-memory-20261202.md`: the live heap of the native module per extra view and per extra session at 200k
nodes, and calls per second with K views against K sessions. See there for machine, revision and load.

## Remains of step 2

- The session as a source plus one view (one implementation of the two parts; today the writer is a session and a view's drawing
  is a session without content).
- Catch-up by applying the patch to the view's projection and drawing instead of drawing again.
- Reads that need no view: `query`, `neighbourhood`, `details` and `find` are answered by the source directly (built: `Source::read`, `sourceRead`, `source.read`; the whole graph and the content, `sourceRevision` in the answer; #402, see "Structure reads without a view"). `trace` still needs a view.
- The client side (#381, built): `cache.view(sourceId)` in `@arqlet/engine-client` drives a view controller from a source-cache entry (pinned, per-call lock, `refresh()`).
- Several revisions kept for views that still name an old one (a view now always catches up to the current revision).
- `ViewState` is the struct #367 serializes (limit, options, edits, lens, selection, dropped); pinned positions and measured sizes are part of the
  edits it keeps today, not a separate state.
- Note (performance, not changed): a source write while views still hold the old revision copies the whole index (`Arc::make_mut`
  of the shared index, once per write); the old copy lives until the views catch up.

## Catch-up by patch (#366, step 1; provisional)

A view opened with `catchUp: "patch"` does not draw again after a write that changed the graph. The source keeps one entry per revision
(the patch the write applied, taken from its change log, for the last 64 revisions and 8 MiB); the view applies the entries after its revision to its
own drawing with the session's patch path (all but the last with `layout: "defer"`, so the layout is made once), then takes the source's graph object so that
it goes on sharing the graph and the read structures. A write that changes nothing the view shows (judged on its selection and its edges, before any
staging and before the bounds on the number of writes and the staging cost) costs no layout and leaves the drawing as it was, unless the view abstracts
or has bus lines, its layout is pending, or the source no longer holds the writes. The answer says which path ran (`caughtUp.catchUp`: `none`, `patch`, `redraw`) and why not a patch.
The rule that chooses (documented in `crates/runtime/src/views.rs`) is a fixed function of the view, the writes and the source's size, so it is the same
on every platform and thread count; the guard after a patch (more hard violations, or half again the crossings or bends of the drawing before) is the engine's
own metric and is deterministic too. The default stays a redraw, because on layered views the patched drawing is valid but has more crossings than a redraw
(`benchmarks/results/view-catchup-patch-20261204.md`). Consequences: a descriptor describes a view as a fresh draw would draw it, so a patched view opened
again from its descriptor may differ; the `viewKey` carries `catchUp`. A view tells its graph from the source's by a counter of the writes that changed the
graph (`graph_version`), no longer by the address of the graph's object.

## Layout on demand and shared staging (#366, step 2; provisional)

What the code did before this step, found by reading it and by the tests: a write to the source never laid a view out. It published a revision
(and logged the patch); each view was laid out by the first request of any kind that reached it (`View::run` caught up before it dispatched, so
even `descriptor`, `memory` and `query` laid out), the writes behind coalesced into one catch-up (one redraw, or one patch layout) and the source's own writer never drew.
A view with `layout: "defer"` only deferred its *first* layout; the session's `layoutMode: "onDemand"` is a mode of a session, and views refuse it.
The packages' source cache (`packages/engine-client/source-cache.js`) is a client-side mode that keeps the source idle without views. What was missing, and is built:

- **`layoutOn`** (`request`, `write`, `draw`): when a view that is behind lays out. `request` is the old behaviour and the default (left out of the descriptor and the `viewKey`);
  `write` is eager (the store catches the views up after the write, in handle order, and the write's answer lists them); `draw` leaves a view behind for requests that need no drawing:
  `query` is answered by the source (it reads the graph and the content, which are the source's and new), `memory` by the view, both marked `behind` with `viewRevision` and `sourceRevision`.
  `details`, `find`, `neighbourhood` and `trace` stay requests that catch up: they read the view's projection, which the layout makes (making them layout-free would need the projection
  of a behind view without its layout, which the session does only for a first deferred layout, `reads_from_placeholder`).
- **`ifBehind: "answer"`** on a `scene`: the old drawing, marked `behind`, nothing caught up and nothing applied; its `revision` and `layoutVersion` are the old ones, so a host's edit made against it
  is refused as stale after the catch-up. This is the way a host draws what it has while another call (`layout`) lays the view out. A view never answers with its old drawing unless the request says so.
- **Shared staging.** Applying a patch to the whole graph (`patch::stage`, ~39 ms at 100 000 nodes: a clone of the graph and the patch applied) is a function of the graph and the patch, not of the view.
  The source's writer (a bounded session of limit 1) computes it for every write anyway; the source now keeps it with the write (`Written::staged`: the staged whole graph and what the patch changed) and a
  view that catches up by patch gives it to its session (`EngineSession::run_with_staging`) instead of staging. The graph a staging holds is a whole graph of its own, so the source keeps the
  newest one (it is the source's graph, no extra memory) and older ones only while their graphs fit `STAGING_KEEP_NODES` (400 000 nodes: at 10 000 nodes the last 40, at 100 000 the last 4, at 1 000 000 none),
  counted in the source's weight; a view behind a write whose staging was let go stages that patch itself. A staging is used only for the write that follows the graph the view's drawing is of
  by exactly one graph change (a counter), so a view behind several writes takes the shared ones and stages the others. `PATCH_MAX_STAGED` (writes times source nodes) counts only the patches a view has to stage itself.
  A write that staged no patch on the writer (a content write) keeps no staging, and neither does one that staged more than one. The drawings are identical with and without
  sharing (tested on three configurations, one, two and eight writes; `openSource({sharedStaging: false})`).
- Not done: a view behind a write could take the new graph without a layout and answer the projection-dependent reads from it (a "staged but not drawn" state of a view that is not a first layout); the layout of a view
  in a background worker while the host draws the old scene exists only as the two calls above (`ifBehind: "answer"`, then `layout`), not as a scheduler.
  Measurement: `benchmarks/results/view-layout-on-demand-20261204.md`.

## Lens views (#430, provisional)

A view may be a *lens view*: `openView({lens})` on a lens the source holds, whose drawing is that lens's overview ([ADR 0034](0034-overview-lenses.md), section 7). It is the
view descriptor's `lens` field applied (a string, with `lensKey` and the last `overview` request in the descriptor), shares the graph with the source and every other view, and exports and
imports as a lean snapshot that names the source (`id`, `origin`, `digest`, `revision`); the full set (`exportLenses({full: true})`, `openSource({lensSet})`) carries the graph for hosts
without a shared source. Code: `crates/runtime/src/views/lens.rs`, `shared_views/lenses.rs`; tests `crates/runtime/tests/lens_views.rs`.

## Structure reads without a view (#402, provisional)

`sourceRead` answers `neighbourhood`, `details` and `find` besides `query` (`Source::read`, `read_shared`; `crates/runtime/src/views.rs`). The source's own session
(the writer, an empty view of limit 1) runs them through the machinery of every session read (`run_shared` under the source's read lock, the
exclusive build first when the query store lacks something, #353, #408), so the answers are those of a view on the same graph, byte for byte, and
reads of one revision run together. What a source adds and removes:

- **Kept:** ids, kinds, labels, `parents` (the containers above, outermost first), `children` and `descendants`, `incoming` and `outgoing` counts of the source graph (a
  self-loop counts in both, parallel edges each), edge `source`, `target` and `kind`, properties and `contentRevision`, `hops`, `nodes` and `edges` of a neighbourhood, `total` and `value` of a `find`,
  `truncated`. `sourceRevision` is added (the revision the read was admitted at; a read never answers an older one silently, and never catches a view up).
- **Left out, not null-filled** (the answer is edited after the session made it): `shownAs`, `bounds`, `collapsed` of a node; `route` of an edge and the drawn-line `route` of `details`; `visible` and `distance` of
  `neighbourhood`; the `laidOut` and `layoutState` the owner's first read adds. The generated contract types require these fields, so the hand-written `Source*Answer` types in
  `@arqlet/engine-client/wasm-client.d.ts` are `Omit` of the generated types (no duplicate export of the contract types).
- **Unresolved edges** are not in the source's graph (they are excluded when it is opened, as for every view), so they are neither walked nor askable; cycles, self-loops and parallel edges work as in a view.
- **Bound.** A request without `maxSteps` runs under `SOURCE_READ_STEPS` (16 000 000: edge ends of a neighbourhood, nodes looked at by a `find`, nodes below and edges of a line for `details`); a larger `maxSteps` is lowered to
  `SOURCE_READ_STEPS_MAX` (256 000 000). Over the budget the read fails with the budget in the message, or with `overBudget: "answer"` answers what it allowed with `truncated: true`, the same for a given budget as for views. A `find` with `key` and no `maxSteps` keeps no
  budget: it uses the property index (a budget makes it a scan), whose cost is one build per revision. The numbers are not measured against a 1M-node graph; they bound the work, they do not predict it.
- **Concurrency and modes.** Read lock only (no write lock; a first read after a write builds exclusively, as `query` does). Wired through `@arqlet/node` (`source.read`), the WASM client, the worker client (`read` message, new) and the playground backend's allowlist (`/api/views`, `sourceRead`).
- Not done: `trace` without a view; the budget is not measured at 1M.
