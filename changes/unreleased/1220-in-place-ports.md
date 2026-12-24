- A deferred write to an unbounded session whose graph has ports, edge ports or buses edits it in place too (#1220,
  provisional): new nodes and edges, `changeNodes`, weights and kinds of edges, memberships and removals, with what hangs on
  the removed nodes and edges pruned as before. New edge ends beside bindings or buses, and removals and moves beside port
  forwards, take the copying path; answers are the same.
