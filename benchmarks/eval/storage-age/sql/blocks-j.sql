-- loadBlocks on schema J (see blocks-r.sql), over {{E}} and {{X}}. {{ids}} is a SQL array literal of generated ids.
SELECT e.id, e.kind, e.src, e.dst, (e.props->>'since')::int AS since, f.id AS far, f.kind AS far_kind, f.props->>'label' AS far_label
FROM {{X}} e JOIN {{E}} f ON f.id = e.dst WHERE e.src = ANY ({{ids}}::text[])
UNION ALL
SELECT e.id, e.kind, e.src, e.dst, (e.props->>'since')::int, f.id, f.kind, f.props->>'label'
FROM {{X}} e JOIN {{E}} f ON f.id = e.src WHERE e.dst = ANY ({{ids}}::text[]);
