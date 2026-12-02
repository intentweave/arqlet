# ADR 0034: Overview lenses: several viewpoints on the same model

Date: 2026-12-02.
Status: proposed. Provisional; step 1 (named lenses and switching) and step 2 (focus) are built, the rest is not. Builds on the overview
(`groups`, `start.carry`, #239), group ids (`GroupStep`, `compressGroups`, `shownBy`, #355) and
[ADR 0033](0033-shared-source-many-views.md) (shared source, many views).

Issue: #356. Relates to #296.

## Context

The same nodes can be grouped in several ways: by folder path, by module, by containment, by detected community. A host
that wants to show these gets one overview per hierarchy, today by sending a new `groups` each time. That works, but:

- Each hierarchy is a request of its own with its own `groups` object; the host keeps the definitions and resends them.
- Two overviews of one source share almost no nodes: the group nodes differ, and every container's disc is measured from
  its own arrangement. `start.carry` starts the leaves from their earlier places, but the forces, the new padding and
  the re-centring of each container move them again, so little of the earlier picture is left.
- A node that belongs to two modules can be in only one group of a hierarchy.
- A deep hierarchy has to be cut by the host before it is sent.

## Terminology: model, lens, view

| Term | Meaning here | ISO 42010 (MBSE) |
|---|---|---|
| **Model** | The whole graph (the source, ADR 0033). A lens never changes it. | the system's model / architecture description |
| **Lens** | A named, reusable definition of how to show the model: a grouping, what to hide, layout options. No per-user state. | viewpoint (the conventions for constructing a view) |
| **View** | The state of one user on one lens: which lens, what is expanded or collapsed, focus, pinned positions. ADR 0033's view descriptor. | view (a representation of the model governed by a viewpoint) |

A lens only **hides and groups**: it adds group nodes and chooses what the representation collapses, and the graph under
it is the same. Per-user state (focus, positions, open containers) stays out of the lens; it is the view's.

## Decision

### 1. A lens is groups, representation and options

`lenses: {name: {groups?, options?, configSet?, intent?}}`, nothing else (a bare `groups` definition is refused: the
feature is unreleased):

- `groups`: node id to a path of steps, each a name or `{id, label?}`, exactly `options.groups` (#355 ids).
- `configSet` and `intent`: the overview's existing way to hide: the representation rules by kind (`collapsed`,
  `structured`, `organic`), the level of detail, and per-node decisions. **There is no separate filter in the overview
  and none is added**; what a lens hides is what its representation collapses. A node a lens must drop altogether from
  the model is outside this ADR (the model stays whole).
- `options`: layout options (`communities`, `satellites`, `hubs`, `compressGroups`, `gap`, ...).

Group ids are those of #355, so a lens's groups keep their ids in every request and the host can name them in `intent`,
`radii` and `start`.

Request (provisional):

- `lenses` registers lenses. A session keeps the last `lenses` it was given (a request that gives them again replaces
  the set; one that gives none leaves it). A request without a session carries them itself.
- `lens: name` applies the lens: the request is read as if its `groups` and `options` were in `options`, and its
  `configSet` and `intent` at the request's top level. **Merging is by key and never silent**: the request's own
  `options` merge with the lens's, and a key both give (`groups` included), or a `configSet` or `intent` both give, is
  refused ("give it in one place"). A name that is not registered, or a lens with another key, is refused; a refused
  request changes nothing.
- Example: `lenses: {folders: {groups: byFolder}, modules: {groups: byModule, options: {compressGroups: true},
  intent: {decisions: {'m:legacy': 'collapsed'}}}}`, then `lens: 'modules'`.

The session's registry is a **stopgap** until the view descriptor of ADR 0033 (#367) carries the lenses. Until then a host
resends `lenses` whenever the engine may have forgotten them (after `release` of the overview, a restart, recovery);
`createOverviewSession` does it with every request that names a lens. `options.groups: null` together with `lens` is
refused (any `groups` key is), and `options` that is not an object gives the usual "options must be an object" error.

Because the lens's groups and options become the request's, the session's hierarchy key (`groups`, `compressGroups`, `communities`, ...)
already tells whether its clusters hold. Switching builds the other hierarchy from the graph the session has: no import,
no new graph on the wire. Switching back builds it again (no per-lens cache in step 1), and the answer is the one a fresh
request with that `groups` gives, byte for byte.

### 2. Multiple membership (next step)

In a lens a node may be listed in several paths: `groups[node]` takes a list of paths. The overview is a tree, so one
placement is primary (the first path, or the one marked) and the others are **references**: a small disc in the other
group, linked to the primary by the same mechanism as hub references, and counted in neither group's size nor in
`shownBy` (a reference maps to its primary). Edges attach to the primary. The answer lists `references` per node so that
a host can highlight all places of a node. Not built; the graph stays a tree in every answer, so layout, routing of
edges and the columnar answer keep their shape.

### 3. Switching with a focus (step 2, built)

`start.carry` places new leaves at their earlier absolute places, then arranges each container with the forces from
those places and centres it again, passing the shift up. Containers of the new lens have no earlier disc, so their radii
are measured anew, and the forces and separation move every leaf; nothing is pinned, so even the leaf the user looks at
moves with the rest.

`focus: nodeId` (provisional) is view state, so it is a request field and not part of a lens. It continues from the last overview by id as `start: {carry: true}` does (or from
`start.nodes`), lays out, and then shifts the whole overview rigidly so that the focus node stands exactly where it
stood. Deterministic (a translation of the answer, rounded to hundredths), identical for any thread count. A focus that
is not a node of the overview, or has no earlier place, is refused. The overview is no longer centred on the origin after
a focus switch. Not done: keeping the focus node's group in place when both lenses show it in a group with the same id
(a rigid shift can hold only one point); neighbours pulled harder than the rest.

Measured (`benchmarks/results/lenses-20261202.md`, one generated graph, 2000 nodes, 10 foci): the focus node moves 0
instead of 227 units; its direct neighbours move 188 instead of 246; but the mean movement of all nodes grows from 233 to
329, since the shift moves what carry had kept. It gives a fixed point and a steadier neighbourhood, not less movement
overall.

### 4. Cut depth (next step)

`cut` per lens (`lenses: {name: {groups, cut}}`, one more key of the lens): a depth
beyond which a path is shortened (the deeper steps are dropped, the nodes stay direct children of the group at the
cut), or a size, `{maxChildren: n}`, below which a group is not split further. This is what a host does today before
sending a deep hierarchy; it moves into the engine and into the lens key, so that the cut and the lens switch together.
`compressGroups` composes with it (it runs after the cut).

### 5. Fit with ADR 0033

The **source** is the shared graph (the model). A lens is a reusable definition that many views name; a view of ADR 0033
holds the chosen lens name next to its own state (collapsed set, direction, focus, pinned positions). The lens
definitions are small data kept beside the views, not in the source, and part of the descriptor's content address. Many views of one source may use
different lenses at the same time without a copy of the graph. Today's single overview session is the one-view case.

### 6. Determinism and byte identity

- A request without `lenses` and `lens` is answered exactly as before: the test `overview_lenses::` and the stored
  fingerprints cover it. The new request fields are omitted when unset.
- A lens is resolved into the request before anything else reads the request, so every later step (hierarchy, carry,
  columns, `positionsOnly`) sees what a request with those `groups` would give. A switch A, B, A equals a fresh request
  for A and for B (tested in `crates/runtime/tests/overview_lenses.rs` and `packages/engine-client/session.test.mjs`).
- Lenses are looked up by name only, so the answer does not depend on the order in which they were given, nor on the
  thread count.

## Provisional and open

- All of it is provisional: names (`lenses`, `lens`), the replace-on-give rule of the registry, and the keys of a lens.
- Built (step 1): `lenses`, `lens`, switching in a session and without one, `start.carry` across a switch as today
  (unchanged: it keeps what it kept), typed in `@arqlet/contracts` and `session.d.ts`.
- Next steps, in this order: (a) the group of the focus, and a pull on its neighbourhood instead of the rigid shift alone; (b) cut depth per lens or by
  size; (c) multiple membership with references; (d) a per-lens hierarchy cache in a session, if switching back is
  measured to be slow (no figure exists yet); (e) lenses as part of ADR 0033's view descriptor when it is built.
- No performance claim is made.
