-- loadScope on schema J (the IN form: the adjacency, members and stubs are selected with IN (SELECT id FROM m), the shape of scope-r.sql): the query of scope-r.sql over two relations, {{E}} (entities: id, kind, props) and {{X}} (relationships:
-- id, kind, src, dst, props), which are the base tables, a materialised snapshot or the merged view of an overlay chain.
-- label = props->>'label', since = (props->>'since')::int. {{seed}} and {{k}} are substituted by the driver.
WITH RECURSIVE reach(id, d) AS (
  SELECT '{{seed}}'::text, 0
  UNION
  SELECT x.id, r.d + 1 FROM reach r
    CROSS JOIN LATERAL (
      SELECT e.dst AS id FROM {{X}} e WHERE e.src = r.id
      UNION ALL
      SELECT e.src FROM {{X}} e WHERE e.dst = r.id) x
  WHERE r.d < {{k}}
),
m AS (SELECT DISTINCT id FROM reach),
adj AS (
  SELECT e.* FROM {{X}} e WHERE e.src IN (SELECT id FROM m)
  UNION
  SELECT e.* FROM {{X}} e WHERE e.dst IN (SELECT id FROM m)
),
inner_edges AS (SELECT * FROM adj WHERE src IN (SELECT id FROM m) AND dst IN (SELECT id FROM m)),
open_ends AS (
  SELECT a.id AS edge_id, a.kind AS ekind,
         CASE WHEN a.src IN (SELECT id FROM m) THEN a.src ELSE a.dst END AS member,
         CASE WHEN a.src IN (SELECT id FROM m) THEN 'out' ELSE 'in' END AS dir,
         CASE WHEN a.src IN (SELECT id FROM m) THEN a.dst ELSE a.src END AS outside
  FROM adj a
  WHERE NOT (a.src IN (SELECT id FROM m) AND a.dst IN (SELECT id FROM m))
)
SELECT json_build_object(
  'revision', (SELECT n FROM revision),
  'members', (SELECT coalesce(json_agg(json_build_array(n.id, n.kind, n.props->>'label')), '[]') FROM {{E}} n JOIN m USING (id)),
  'edges', (SELECT coalesce(json_agg(json_build_array(id, kind, src, dst, (props->>'since')::int)), '[]') FROM inner_edges),
  'openEnds', (SELECT coalesce(json_agg(json_build_array(edge_id, ekind, member, dir, outside)), '[]') FROM open_ends),
  'stubs', (SELECT coalesce(json_agg(json_build_array(n.id, n.kind, n.props->>'label')), '[]') FROM {{E}} n WHERE n.id IN (SELECT outside FROM open_ends)),
  'boundary', (SELECT coalesce(json_agg(json_build_array(member, dir, ekind, c)), '[]')
               FROM (SELECT member, dir, ekind, count(*) AS c FROM open_ends GROUP BY 1, 2, 3) b)
) AS answer;
