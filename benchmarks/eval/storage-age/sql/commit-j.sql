-- The data part of commit on schema J: a change written into the overlay $3 (the variant's own write path; the sets and the removals read the current rows by a lateral lookup per id), the change rows by the
-- same statement. $1 = the change as in commit-r.sql, $2 = the new revision, $3 = the overlay id. {{EV}} and {{XV}} are the merged
-- views of the variant: a set reads the current row through them (an upsert replaces the whole row), and the removal of a node reads
-- the edges at it. A removal is a tombstone row; removing a node removes its edges, as in R. Removing an element that does not exist writes no tombstone (the lateral read finds no row). The `DISTINCT ON (id) ... ORDER BY id, cop DESC` below keeps one row per id within a change: for the same id, 'set' sorts above 'remove' (and 'add' below both), so a 'set' beats a 'remove' of the same id in one change.
WITH p AS (SELECT $1::jsonb AS d),
ent AS (
  SELECT x.id, 'add' AS cop, 'upsert' AS op, x.kind, jsonb_build_object('label', x.label) AS props
    FROM p CROSS JOIN LATERAL jsonb_to_recordset(p.d->'addNodes') AS x(id text, kind text, label text)
  UNION ALL
  SELECT v.id, 'set', 'upsert', v.kind, jsonb_set(v.props, '{label}', to_jsonb(x.label))
    FROM p CROSS JOIN LATERAL jsonb_to_recordset(p.d->'setNodes') AS x(id text, label text) CROSS JOIN LATERAL (SELECT * FROM {{EV}} v WHERE v.id = x.id OFFSET 0) v
  UNION ALL
  SELECT v.id, 'remove', 'delete', v.kind, NULL::jsonb
    FROM p CROSS JOIN LATERAL jsonb_array_elements_text(p.d->'removeNodes') AS i(id) CROSS JOIN LATERAL (SELECT * FROM {{EV}} v WHERE v.id = i.id OFFSET 0) v
),
rel AS (
  SELECT x.id, 'add' AS cop, 'upsert' AS op, x.kind, x.src, x.dst, jsonb_build_object('since', x.since) AS props
    FROM p CROSS JOIN LATERAL jsonb_to_recordset(p.d->'addEdges') AS x(id text, kind text, src text, dst text, since int)
  UNION ALL
  SELECT v.id, 'set', 'upsert', v.kind, v.src, v.dst, jsonb_set(v.props, '{since}', to_jsonb(x.since))
    FROM p CROSS JOIN LATERAL jsonb_to_recordset(p.d->'setEdges') AS x(id text, since int) CROSS JOIN LATERAL (SELECT * FROM {{XV}} v WHERE v.id = x.id OFFSET 0) v
  UNION ALL
  SELECT v.id, 'remove', 'delete', v.kind, v.src, v.dst, NULL::jsonb
    FROM p CROSS JOIN LATERAL jsonb_array_elements_text(p.d->'removeEdges') AS i(id) CROSS JOIN LATERAL (SELECT * FROM {{XV}} v WHERE v.id = i.id OFFSET 0) v
  UNION ALL
  SELECT v.id, 'remove', 'delete', v.kind, v.src, v.dst, NULL::jsonb
    FROM p CROSS JOIN LATERAL jsonb_array_elements_text(p.d->'removeNodes') AS i(id) CROSS JOIN LATERAL (SELECT * FROM {{XV}} v WHERE v.src = i.id OFFSET 0) v
  UNION ALL
  SELECT v.id, 'remove', 'delete', v.kind, v.src, v.dst, NULL::jsonb
    FROM p CROSS JOIN LATERAL jsonb_array_elements_text(p.d->'removeNodes') AS i(id) CROSS JOIN LATERAL (SELECT * FROM {{XV}} v WHERE v.dst = i.id OFFSET 0) v
),
ent1 AS (SELECT DISTINCT ON (id) * FROM ent ORDER BY id, cop DESC),
rel1 AS (SELECT DISTINCT ON (id) * FROM rel ORDER BY id, cop DESC),
ie AS (
  INSERT INTO overlay_entity (overlay_id, entity_id, op, kind, props, revision)
  SELECT $3::int, id, op, CASE WHEN op = 'upsert' THEN kind END, props, $2::bigint FROM ent1
  ON CONFLICT (overlay_id, entity_id) DO UPDATE SET op = EXCLUDED.op, kind = EXCLUDED.kind, props = EXCLUDED.props, revision = EXCLUDED.revision
  RETURNING 1),
ix AS (
  INSERT INTO overlay_relationship (overlay_id, relationship_id, op, kind, src, dst, props, revision)
  SELECT $3::int, id, op, CASE WHEN op = 'upsert' THEN kind END, CASE WHEN op = 'upsert' THEN src END, CASE WHEN op = 'upsert' THEN dst END, props, $2::bigint FROM rel1
  ON CONFLICT (overlay_id, relationship_id) DO UPDATE SET op = EXCLUDED.op, kind = EXCLUDED.kind, src = EXCLUDED.src, dst = EXCLUDED.dst, props = EXCLUDED.props, revision = EXCLUDED.revision
  RETURNING 1),
ch AS (
  INSERT INTO changes (overlay_id, revision, seq, op, kind, id, ekind, src, dst, label, since)
  SELECT $3::int, $2::bigint, row_number() OVER (), cop, k, id, ekind, src, dst, label, since FROM (
    SELECT cop, 'node' AS k, id, kind AS ekind, NULL::text AS src, NULL::text AS dst, props->>'label' AS label, NULL::int AS since FROM ent1
    UNION ALL SELECT cop, 'edge', id, kind, src, dst, NULL, (props->>'since')::int FROM rel1
  ) u RETURNING 1)
SELECT (SELECT count(*) FROM ent1 WHERE cop = 'add')::int AS add_nodes, (SELECT count(*) FROM rel1 WHERE cop = 'add')::int AS add_edges,
       (SELECT count(*) FROM ent1 WHERE cop = 'set')::int AS set_nodes, (SELECT count(*) FROM rel1 WHERE cop = 'set')::int AS set_edges,
       (SELECT count(*) FROM rel1 WHERE cop = 'remove')::int AS removed_edges, (SELECT count(*) FROM ent1 WHERE cop = 'remove')::int AS removed_nodes,
       (SELECT count(*) FROM ch)::int AS change_rows, (SELECT count(*) FROM ie)::int AS overlay_entity_rows, (SELECT count(*) FROM ix)::int AS overlay_relationship_rows;
