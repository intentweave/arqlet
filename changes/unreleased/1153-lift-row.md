- **A row of a box as an edge, and back (#1153, ADR 0061, provisional).** A row names the node its member refers to
  (`target`). `liftRow` draws an edge from the row's port to that node (id, kind, label and end labels given by the host),
  `dropRow` takes it away again; through `dispatch`, sessions and `@arqlet/engine-client`. The row stays in its box, so no
  box changes its size; where the drawing cannot be continued, the answer says why (`declined`) and what moved (`moved`).
