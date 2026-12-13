- **Added: a lens as lanes, collapse in one request, switching a lens with carry (ADR 0049 addendum, step 2, #726; provisional).**
  `render: {strategy: "layered", as: "lanes"}` draws one lane per group of the lens (one grouping step; members in their lane, a
  reference box in each further lane; the lanes come from a transient memberships dimension of the lens view, never of the source).
  The `lens` operation also takes `containers: "all" | {depth: n} | [ids]` with `to: "collapsed" | "expanded"` (the shape of the general `toggle`), answered as one scene
  equal to the toggles one by one. Provisional: a `lens` request with `start: {carry}` over an open lens view (or over `snapshot`, `graph` and
  `lens` statelessly) switches the grouping or filter, pins the boxes both drawings have and answers `kept`, `moved`, `added`,
  `removed`, `declined`. Collapsing a lane is refused naming #727. Measured: the carry does not keep the places at 300 to 1000
  persons and costs about twice a fresh request, so no guarantee or speedup is claimed (`benchmarks/results/lens-switch-20261213.md`).
