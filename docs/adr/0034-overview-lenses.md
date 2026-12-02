# ADR 0034: Overview lenses: several hierarchies over the same nodes

Date: 2026-12-02.
Status: proposed. Provisional; step 1 (named lenses and switching) is built, the rest is not. Builds on the overview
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

## Decision

### 1. A lens is a named `groups` definition

A lens is what `options.groups` is today: node id to a path of steps, each a name or `{id, label?}`. It has no new
semantics of its own. Group ids are those of #355, so a lens's groups keep their ids in every request and the host can
name them in `intent`, `radii` and `start`. Two lenses may use the same group ids only for the same container, parent and
label (the rule of #355 applies within one overview, and a lens is one overview).

Request (provisional):

- `lenses: {name: groups}` registers lenses. A session keeps the last `lenses` it was given (a request that gives them
  again replaces the set; one that gives none leaves it). A request without a session carries them itself.
- `lens: name` shows that lens: the request is read as if `options.groups` were the lens's `groups`. `lens` together
  with `options.groups` is refused, and so is a name that is not registered; a refused request changes nothing.

Because the lens becomes `options.groups`, the session's hierarchy key (`groups`, `compressGroups`, `communities`, ...)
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

### 3. Switching with a focus (next step)

`start.carry` places new leaves at their earlier absolute places, then arranges each container with the forces from
those places and centres it again, passing the shift up. Containers of the new lens have no earlier disc, so their radii
are measured anew, and the forces and separation move every leaf; nothing is pinned, so even the leaf the user looks at
moves with the rest.

A focus (`focus: nodeId`) adds an anchor: after the layout the whole overview is shifted rigidly so that the focus node
stands where it stood (same screen place, same zoom). The nodes near it (its neighbourhood within a number of hops, or
its container) start from their earlier places with a stronger pull (`CARRY_ALPHA` raised for them), the rest as with
carry. The focus is a request field like `carry`, and it works across lenses and across other changes of `groups`. The
cost is the rigid shift only; the claim that the neighbourhood stays readable needs a measurement (displacement of the
neighbourhood against plain carry on the fixture graphs) before it is stated.

### 4. Cut depth (next step)

`cut` per lens (`lenses: {name: {groups, cut}}`, then the lens is an object; step 1 takes the plain `groups`): a depth
beyond which a path is shortened (the deeper steps are dropped, the nodes stay direct children of the group at the
cut), or a size, `{maxChildren: n}`, below which a group is not split further. This is what a host does today before
sending a deep hierarchy; it moves into the engine and into the lens key, so that the cut and the lens switch together.
`compressGroups` composes with it (it runs after the cut).

### 5. Fit with ADR 0033

A lens is **view state**; the **source** is the shared graph. A view descriptor of ADR 0033 gains the lens registry and
the chosen lens name next to its other options (collapsed set, direction, filters); the lens definitions are small data
of the view, not of the source, and they are part of the descriptor's content address. Many views of one source may use
different lenses at the same time without a copy of the graph. Today's single overview session is the one-view case.

### 6. Determinism and byte identity

- A request without `lenses` and `lens` is answered exactly as before: the test `overview_lenses::` and the stored
  fingerprints cover it. The new request fields are omitted when unset.
- A lens is resolved to `groups` before anything else reads the request, so every later step (hierarchy, carry,
  columns, `positionsOnly`) sees what a request with those `groups` would give. A switch A, B, A equals a fresh request
  for A and for B (tested in `crates/runtime/tests/overview_lenses.rs` and `packages/engine-client/session.test.mjs`).
- Lenses are looked up by name only, so the answer does not depend on the order in which they were given, nor on the
  thread count.

## Provisional and open

- All of it is provisional: names (`lenses`, `lens`), the replace-on-give rule of the registry, and the plain-`groups`
  form of a lens.
- Built (step 1): `lenses`, `lens`, switching in a session and without one, `start.carry` across a switch as today
  (unchanged: it keeps what it kept), typed in `@arqlet/contracts` and `session.d.ts`.
- Next steps, in this order: (a) focus on a switch (needs the displacement measurement); (b) cut depth per lens or by
  size; (c) multiple membership with references; (d) a per-lens hierarchy cache in a session, if switching back is
  measured to be slow (no figure exists yet); (e) lenses as part of ADR 0033's view descriptor when it is built.
- No performance claim is made.
