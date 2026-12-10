-- Schema J: a customer-like schema (entity and relationship tables with jsonb properties), versions and variants as a snapshot
-- plus overlays. Label, parent and since live in props. Tables first (primary keys only); the secondary indexes come after the bulk
-- load (indexes-j.sql). The base rows (entity, relationship) are the rows of snapshot 1.
CREATE TABLE entity (id text PRIMARY KEY, kind text NOT NULL, props jsonb NOT NULL);
CREATE TABLE relationship (id text PRIMARY KEY, kind text NOT NULL, src text NOT NULL, dst text NOT NULL, props jsonb NOT NULL);
CREATE TABLE snapshot (id int PRIMARY KEY, base_revision bigint NOT NULL, entity_table text NOT NULL, relationship_table text NOT NULL);
INSERT INTO snapshot VALUES (1, 1, 'entity', 'relationship');
-- An overlay is the delta of a version or variant against its base: the base is a snapshot (base_overlay null) or another overlay.
CREATE TABLE overlay (
  id           int PRIMARY KEY,
  snapshot_id  int NOT NULL REFERENCES snapshot (id),
  base_overlay int REFERENCES overlay (id),
  name         text NOT NULL,
  revision     bigint NOT NULL
);
-- op = upsert (the row is replaced as a whole: kind, props) or delete (a tombstone). revision = the revision that wrote the row.
CREATE TABLE overlay_entity (
  overlay_id int NOT NULL REFERENCES overlay (id),
  entity_id  text NOT NULL,
  op         text NOT NULL CHECK (op IN ('upsert', 'delete')),
  kind       text,
  props      jsonb,
  revision   bigint NOT NULL,
  PRIMARY KEY (overlay_id, entity_id)
);
CREATE TABLE overlay_relationship (
  overlay_id      int NOT NULL REFERENCES overlay (id),
  relationship_id text NOT NULL,
  op              text NOT NULL CHECK (op IN ('upsert', 'delete')),
  kind            text,
  src             text,
  dst             text,
  props           jsonb,
  revision        bigint NOT NULL,
  PRIMARY KEY (overlay_id, relationship_id)
);
