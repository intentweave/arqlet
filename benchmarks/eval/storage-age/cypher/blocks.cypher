// loadBlocks on schema G: the adjacency of a set of ids in one Cypher query: every edge at one of the ids, with the far end's
// identity. {{L}} is the id list literal. One row per (edge, id of the set at one end): an edge between two ids of the set
// appears twice and a self-loop twice (R's query gives one row per edge).
-- blocks (id, kind, src, dst, since, far, farKind, farLabel)
MATCH (a)-[e]->(b) WHERE a.id IN {{L}} RETURN e.id, type(e), a.id, b.id, e.since, b.id, label(b), b.label UNION ALL MATCH (a)-[e]->(b) WHERE b.id IN {{L}} RETURN e.id, type(e), a.id, b.id, e.since, a.id, label(a), a.label
