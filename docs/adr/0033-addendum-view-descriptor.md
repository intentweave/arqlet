# ADR 0033, addendum: the view descriptor and `viewKey` (#367)

Date: 2026-12-02.
Status: proposed; step 3 is built, provisional (#367). Builds on [ADR 0033](0033-shared-source-many-views.md) and its
[addendum on views over a source](0033-addendum-views-over-a-source.md) (#366). Leases and time to live (#368) are not part of it.

## What is built

**The descriptor** is the canonical JSON of what makes a view (`View::descriptor`, derived from `ViewState`; `view.descriptor()` and
`{op: "descriptor"}` answer `{ok, descriptor, viewKey}`):

```
{"descriptorVersion": 1, "source"?: "<id>", "sourceRevision": N, "limit": N, "options"?: {...}, "layout"?: "defer",
 "lens"?: ..., "selection"?: ..., "edits"?: [...], "dropped"?: [...]}
```

- `source`: the host's name for the data set, given with `openSource(graph, {id})` (a process-local handle is no name). Absent when
  none was given; a descriptor whose `source` differs from the source's is refused.
- `options`: only what differs from the defaults. The options as the view was opened are read into `LayoutOptions` and serialized
  again, which leaves defaults out (so `{direction: "tb"}` and the same with a default spelled out give one descriptor).
- `edits`: the edits the view accepted, in order (`toggle`, `reveal`, `direction`, `filter`, `pin`, `move`, `measure`, ...): opened,
  closed and partly revealed containers, pinned positions, measured sizes. A view built again replays them, as a catch-up does.
  `dropped`: the edits a catch-up could not replay, with why (the view's own record, `ViewState.dropped`).
- `lens` and `selection`: what the host keeps beside the view (the lens it looks through, by name, with its definition when it has
  one; the selection). The engine does not apply them (`overview` takes its own `lens`); they make two views different, so they
  address differently. Set them with `view.descriptor({lens, selection})` (`null` clears) or at `openView`.
- Keys of every object are sorted, defaults and empty lists are left out, and a number has one spelling (`-0.0` and `0.0` are `0`, a
  float with an integral value below 2^53 is that integer; other floats keep their shortest text). Equal views (equal state) give equal bytes. **Limit:** the
  edits are a history, not a normalized set: toggling a container twice, or the same edits in another order, are other
  descriptors (and other keys), though some pairs draw alike. Normalizing the history into sets is a later step; a miss only costs
  the client a descriptor.

**`viewKey`** is 16 hexadecimal digits: the project's 64-bit id hash (`arqlet_model::ids::hash_id`: `u64` with wrapping arithmetic and
fixed byte order, no `usize`) of the canonical text. The same on native, WASM and 32-bit targets (a literal is pinned in
`crates/runtime/tests/views.rs`; `tools/platform-parity.mjs` checks the key of a whole view natively, in the module and in WASM). It
is a content address, not a security measure: 64 bits, not collision resistant against an adversary.

**Requests.**

- `source.openView({descriptor, viewKey?, scene?})` draws the view again from the descriptor and replays its edits: it answers what
  the original answers (scene, details, find; its `revision` and `layoutVersion` start again, they are counters of drawings). With
  a `viewKey` too, a descriptor that does not give it is refused.
- `source.openView({viewKey})` alone: the store finds an open view of that source that holds the key (the lowest handle when several
  do: views are kept in handle order, never hash order) and gives the client **a view of its own**, drawn again from the held
  descriptor (same bytes, same key; `cached: true`): an edit through it changes no other view. The saving is that the client does
  not send the descriptor; the layout is paid again (forking the drawing instead is a later step). No such view: `{ok: false,
  unknown: "view"}`, and the client sends the descriptor. The packages answer both as a value, they do not throw. A request that
  carries `limit`, `options`, `layout`, `lens` or `selection` beside a `viewKey` alone, or beside a descriptor, is refused.
- **Counters restart.** A rebuilt view counts `revision` and `layoutVersion` from its own first drawing. A host's `expectedRevision`
  or `expectedLayoutVersion` refers to the view it was given by the answer of the rebuild (as after a catch-up that drew again), not
  to the original's. Scene, details, find and queries are the same as the original's, also after a catch-up with `dropped` edits.
- **Stale.** A descriptor whose `sourceRevision` is older than the source's is never answered as new: `{ok: false, stale: true,
  sourceRevision: <current>, descriptorRevision}`; one ahead of the source is refused. A held view on an older revision is `stale`
  too (a key names the revision it was made for). The client takes the new revision, asks the view (it catches up) or builds a new
  descriptor.
- **Edits answer the new key.** Every edit, a catch-up and `descriptor` answer `viewKey` of the view as it now is; so does the
  opening answer. A read does not change the view and does not answer it.

The store keeps each view's key and revision beside it (updated by each request that changes the view), so a key alone finds its
view without taking the view's lock. Computing a key serializes the descriptor: its cost grows with the edits kept (the same order
as keeping them).

## Remains

- Normalizing the edit history into sets (so that equal drawings of different histories share a key); pinned positions as their own
  field instead of edits.
- Leases, time to live and private handles for a key (#368); a descriptor cache in the host.
- A descriptor held by the host after the engine evicts the view is all that is needed to reopen it: that path is built here.
