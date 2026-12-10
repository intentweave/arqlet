-- loadBlocks, adjacency of a node set: every edge at one of the ids, with the identity of the far end. One statement.
-- {{ids}} is a SQL array literal of generated ids. One row per (edge, id of the set at one end), as in schema G's query: an edge
-- between two ids of the set appears twice, a self-loop twice. (A first version joined the far end through a CTE of the ids;
-- the planner then estimated 1000 ids and chose a hash join with a scan of all nodes. ANY over the array literal gives the
-- nested loop with the index.)
SELECT e.id, e.kind, e.src, e.dst, e.since, f.id AS far, f.kind AS far_kind, f.label AS far_label
FROM edges e JOIN nodes f ON f.id = e.dst WHERE e.src = ANY ({{ids}}::text[])
UNION ALL
SELECT e.id, e.kind, e.src, e.dst, e.since, f.id, f.kind, f.label
FROM edges e JOIN nodes f ON f.id = e.src WHERE e.dst = ANY ({{ids}}::text[]);
