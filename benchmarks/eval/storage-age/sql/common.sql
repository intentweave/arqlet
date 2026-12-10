-- The tables of ADR 0042 section 8.3, in both databases: the revision counter, the change table and the request ids.
CREATE TABLE revision (n bigint NOT NULL);
INSERT INTO revision VALUES (1);
CREATE TABLE changes (
  revision bigint NOT NULL,
  seq      integer NOT NULL,
  op       text NOT NULL,      -- add | set | remove
  kind     text NOT NULL,      -- node | edge
  id       text NOT NULL,
  ekind    text,               -- node kind or edge kind
  src      text,
  dst      text,
  label    text,
  since    integer,
  PRIMARY KEY (revision, seq)
);
CREATE TABLE requests (request_id text PRIMARY KEY, revision bigint NOT NULL);
