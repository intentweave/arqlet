- Fixed: a `patch` could put a child under a triangle or polygon node, or add a polygon without `points`, when the session held
  the structure of its graph. The rules are now refused on every path, with the reasons of the whole-graph check.
