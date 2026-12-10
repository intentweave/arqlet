-- The edge-property filter (#539) on schema R. {{x}} = the equality value, {{y}} = the range bound.
-- eq
SELECT count(*) FROM edges WHERE since = {{x}}
-- range
SELECT count(*) FROM edges WHERE since > {{y}}
