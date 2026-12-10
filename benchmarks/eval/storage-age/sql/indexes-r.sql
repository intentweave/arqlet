CREATE INDEX edges_src ON edges (src);
CREATE INDEX edges_dst ON edges (dst);
ANALYZE nodes;
ANALYZE edges;
