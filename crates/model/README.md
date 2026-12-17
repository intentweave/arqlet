# arqlet-model

Canonical graph identities, revisions, nested containers, ports and logical edges.

Part of [Arqlet](https://github.com/intentweave/arqlet), an incremental graph-layout
engine. Most users want the [`arqlet`](https://crates.io/crates/arqlet) crate, which
re-exports this one together with the rest of the engine.

**Provisional:** Arqlet is a prototype. This crate's API may change in any release.

A Rust host that holds its nodes and edges as arrays builds the graph with `Graph::from_columns` (provisional), without
JSON.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
