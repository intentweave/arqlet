# arqlet-query-cypher

The openCypher front end of the Arqlet query layer (ADR 0021): the parser `decypher` behind a guard over its syntax tree and HIR, and the lowering into the plan of `arqlet-query`. The guard and the lowering together reject every construct the executor does not run.

Part of [Arqlet](https://github.com/intentweave/arqlet), an incremental graph-layout
engine. The query operation is reached through [`arqlet-runtime`](https://crates.io/crates/arqlet-runtime) with its
cargo feature `query` (off by default).

**Provisional:** the query layer is experimental. This crate's API may change in any release.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

## Trademarks

The query layer reads a subset of the Cypher® query language as described by the
[openCypher](https://opencypher.org/) project. Arqlet is developed independently of Neo4j, Inc., which neither
endorses nor sponsors it. Cypher® and Neo4j® are registered trademarks of Neo4j, Inc.
