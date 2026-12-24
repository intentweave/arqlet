- A deferred write that moves nodes (`changeNodes` with `parentId`), alone or with removals, additions and changed edges, edits
  the graph of an unbounded session in place (#1220, provisional), and so do new edge ends beside removed nodes. A move that
  changes what communities are made of, and every write the copying path refuses, take the copying path as before; answers are
  the same.
