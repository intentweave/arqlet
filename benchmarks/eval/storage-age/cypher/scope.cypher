// loadScope on schema G: the statements of one neighbourhood scope. `name` lines start a statement; {{seed}}, {{k}} and {{L}}
// (the member ids as a list literal) are substituted by the driver. Directed patterns only: AGE plans an undirected
// single-hop pattern as a join with an OR filter over all vertices and edges (seen in EXPLAIN), so out and in are asked apart.
-- seed (id, kind, label)
MATCH (s) WHERE s.id = '{{seed}}' RETURN s.id, label(s), s.label
-- members (id, kind, label): the nodes within k hops, undirected variable-length path
MATCH (s)-[*1..{{k}}]-(m) WHERE s.id = '{{seed}}' RETURN DISTINCT m.id, label(m), m.label
-- inner (id, kind, src, dst, since): both ends are members
MATCH (a)-[e]->(b) WHERE a.id IN {{L}} AND b.id IN {{L}} RETURN e.id, type(e), a.id, b.id, e.since
-- openOut (id, kind, member, outside, outsideKind, outsideLabel): the stub is the target
MATCH (a)-[e]->(b) WHERE a.id IN {{L}} AND NOT b.id IN {{L}} RETURN e.id, type(e), a.id, b.id, label(b), b.label
-- openIn (id, kind, member, outside, outsideKind, outsideLabel): the stub is the source
MATCH (a)-[e]->(b) WHERE b.id IN {{L}} AND NOT a.id IN {{L}} RETURN e.id, type(e), b.id, a.id, label(a), a.label
-- boundaryOut (member, kind, count)
MATCH (a)-[e]->(b) WHERE a.id IN {{L}} AND NOT b.id IN {{L}} RETURN a.id, type(e), count(e)
-- boundaryIn (member, kind, count)
MATCH (a)-[e]->(b) WHERE b.id IN {{L}} AND NOT a.id IN {{L}} RETURN b.id, type(e), count(e)
