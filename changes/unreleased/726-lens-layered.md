- **The operation `lens` draws a lens as a layered view (#726, provisional, ADR 0049 addendum step 1).** A lens `{grouping?, filter?,
  render: {strategy: "layered", as: "containers"}}` makes containers of its groups: `grouping` is an ordered list (later steps nest),
  `{by: "kind"}` or `{by: {relation, container}}`, where the node at the far end of the relation is the group (one box with its own
  label, id `parentId/id` when nested) and a member without a value is in `none:<step>` ("No group"). A node in several groups has a
  primary place and a reference in each other group (`ref:<group>:<node>`); `filter` drops members and edges. `toggle` of a group
  with `start: {carry: true}` continues the drawing (ADR 0037) and the answer lists `kept` and `moved` (`declined` where it could
  not); `carry: "required"` refuses instead. Without a session the operation answers from `graph` (or a lens `snapshot` with
  `toggle`) and `dispatch` stays stateless; a session keeps the lens view, follows its source (`patch`) and counts a `lensVersion`.
  `revision`, `layoutVersion` and `lensVersion` of an older value are refused naming both. Every other strategy, `as: "lanes"`,
  `by: "containment"` and explicit `groups` are refused naming them, as are a lens that would draw over 200000 boxes (references
  multiply) and a group id that is a member's id. The answer's `dropped` counts by reason what the lens left out (filtered nodes, group
  nodes whose own places in other steps are not drawn, unresolved edges, edges of the grouping relation, of a filtered kind, or with
  an end that is not a member); a lifted route stands for all the edges of its pair of boxes (`weight`, `backWeight`, the first
  edge's id). A session's lens view ends with every `import`, `load`, `recall` and `restore`, and a re-asked lens notices a changed
  label or kind, not only structure. The fixture and its independent oracle are in `examples/lens/`.
