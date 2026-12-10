-- loadBlocks on schema J, the lateral form: per id of the set, the relationships at it by index, and the far end by index (see blocks-j.sql).
SELECT e.id, e.kind, e.src, e.dst, (e.props->>'since')::int AS since, f.id AS far, f.kind AS far_kind, f.props->>'label' AS far_label
FROM unnest({{ids}}::text[]) AS i(id)
  CROSS JOIN LATERAL (SELECT * FROM {{X}} x WHERE x.src = i.id OFFSET 0) e
  CROSS JOIN LATERAL (SELECT * FROM {{E}} y WHERE y.id = e.dst OFFSET 0) f
UNION ALL
SELECT e.id, e.kind, e.src, e.dst, (e.props->>'since')::int, f.id, f.kind, f.props->>'label'
FROM unnest({{ids}}::text[]) AS i(id)
  CROSS JOIN LATERAL (SELECT * FROM {{X}} x WHERE x.dst = i.id OFFSET 0) e
  CROSS JOIN LATERAL (SELECT * FROM {{E}} y WHERE y.id = e.src OFFSET 0) f;
