- **A write session takes properties** (#1221, provisional): a change group of `createWriteSession` may hold a `payload`
  (`set`, `unset`, `clear`), beside a `patch` or alone; `open` takes the first properties. The store gets the change
  (`version.payload`, `version.contentRevision`) and `content()` for all properties of the version; `resume` of such a
  version needs that content. A group of properties only lays out no view and stores the views of the version before.
  A refused group changes neither a view nor the properties. Structural groups cost what they did before: the layout of
  each view is the largest part (`benchmarks/results/write-session-parts-20261224.md`).
