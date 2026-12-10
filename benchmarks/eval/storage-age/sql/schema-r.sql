-- Schema R: relational. Tables first (primary keys only); the secondary indexes come after the bulk load (indexes-r.sql).
CREATE TABLE nodes (id text PRIMARY KEY, kind text NOT NULL, label text NOT NULL, parent text);
CREATE TABLE edges (id text PRIMARY KEY, kind text NOT NULL, src text NOT NULL, dst text NOT NULL, since integer NOT NULL);
