-- The data part of commit: one statement, the change as one json parameter ($1), the change rows written by the same statement.
-- $1 = {addNodes:[{id,kind,label}], addEdges:[{id,kind,src,dst,since}], setNodes:[{id,label}], setEdges:[{id,since}],
--       removeEdges:[id], removeNodes:[id]}   $2 = the new revision. Removing a node removes its edges.
WITH p AS (SELECT $1::jsonb AS d),
an AS (INSERT INTO nodes (id, kind, label) SELECT x.id, x.kind, x.label FROM p, jsonb_to_recordset(p.d->'addNodes') AS x(id text, kind text, label text) RETURNING id, kind, label),
ae AS (INSERT INTO edges (id, kind, src, dst, since) SELECT x.id, x.kind, x.src, x.dst, x.since FROM p, jsonb_to_recordset(p.d->'addEdges') AS x(id text, kind text, src text, dst text, since int) RETURNING id, kind, src, dst, since),
sn AS (UPDATE nodes n SET label = x.label FROM p, jsonb_to_recordset(p.d->'setNodes') AS x(id text, label text) WHERE n.id = x.id RETURNING n.id, n.label),
se AS (UPDATE edges e SET since = x.since FROM p, jsonb_to_recordset(p.d->'setEdges') AS x(id text, since int) WHERE e.id = x.id RETURNING e.id, e.since),
re AS (DELETE FROM edges e WHERE e.id = ANY (ARRAY(SELECT jsonb_array_elements_text(d->'removeEdges') FROM p))
         OR e.src = ANY (ARRAY(SELECT jsonb_array_elements_text(d->'removeNodes') FROM p))
         OR e.dst = ANY (ARRAY(SELECT jsonb_array_elements_text(d->'removeNodes') FROM p)) RETURNING e.id, e.kind, e.src, e.dst),
rn AS (DELETE FROM nodes n WHERE n.id = ANY (ARRAY(SELECT jsonb_array_elements_text(d->'removeNodes') FROM p)) RETURNING n.id, n.kind),
ch AS (
  INSERT INTO changes (revision, seq, op, kind, id, ekind, src, dst, label, since)
  SELECT $2::bigint, row_number() OVER (), op, kind, id, ekind, src, dst, label, since FROM (
    SELECT 'add' AS op, 'node' AS kind, id, kind AS ekind, NULL::text AS src, NULL::text AS dst, label, NULL::int AS since FROM an
    UNION ALL SELECT 'add', 'edge', id, kind, src, dst, NULL, since FROM ae
    UNION ALL SELECT 'set', 'node', id, NULL, NULL, NULL, label, NULL FROM sn
    UNION ALL SELECT 'set', 'edge', id, NULL, NULL, NULL, NULL, since FROM se
    UNION ALL SELECT 'remove', 'edge', id, kind, src, dst, NULL, NULL FROM re
    UNION ALL SELECT 'remove', 'node', id, kind, NULL, NULL, NULL, NULL FROM rn
  ) u RETURNING 1)
SELECT (SELECT count(*) FROM an)::int AS add_nodes, (SELECT count(*) FROM ae)::int AS add_edges, (SELECT count(*) FROM sn)::int AS set_nodes,
       (SELECT count(*) FROM se)::int AS set_edges, (SELECT count(*) FROM re)::int AS removed_edges, (SELECT count(*) FROM rn)::int AS removed_nodes,
       (SELECT count(*) FROM ch)::int AS change_rows;
