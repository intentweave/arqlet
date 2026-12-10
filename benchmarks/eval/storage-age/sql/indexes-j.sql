-- Secondary indexes of schema J. GIN with jsonb_path_ops (supports @> only; smaller and faster than the default jsonb_ops, which
-- also serves ? ?| ?& and the jsonpath operators @? and @@).
CREATE INDEX entity_kind ON entity (kind);
CREATE INDEX entity_props ON entity USING gin (props jsonb_path_ops);
CREATE INDEX relationship_kind ON relationship (kind);
CREATE INDEX relationship_src ON relationship (src);
CREATE INDEX relationship_dst ON relationship (dst);
CREATE INDEX relationship_props ON relationship USING gin (props jsonb_path_ops);
-- Overlay indexes: by element id across overlays (the newest-wins test), by revision (the overlay as a feed), and the adjacency of
-- the relationships an overlay adds.
CREATE INDEX overlay_entity_by_id ON overlay_entity (entity_id, overlay_id);
CREATE INDEX overlay_entity_by_rev ON overlay_entity (overlay_id, revision);
CREATE INDEX overlay_relationship_by_id ON overlay_relationship (relationship_id, overlay_id);
CREATE INDEX overlay_relationship_by_rev ON overlay_relationship (overlay_id, revision);
CREATE INDEX overlay_relationship_src ON overlay_relationship (src);
CREATE INDEX overlay_relationship_dst ON overlay_relationship (dst);
ANALYZE;
