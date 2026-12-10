// The edge-property filter (#539) on schema G. {{x}} = the equality value, {{y}} = the range bound.
-- eq
MATCH ()-[r]->() WHERE r.since = {{x}} RETURN count(r)
-- eqmap
MATCH ()-[r {since: {{x}}}]->() RETURN count(r)
-- range
MATCH ()-[r]->() WHERE r.since > {{y}} RETURN count(r)
