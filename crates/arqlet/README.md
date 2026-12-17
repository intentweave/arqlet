# arqlet

**Interactive graphs, continuously arranged.**

Arqlet is an incremental graph-layout engine in Rust. It lays out nested graphs with
ports, cycles, self-loops and parallel edges, routes their edges and keeps the layout
up to date as the graph changes. The same engine runs natively and in the browser
via WebAssembly (npm package [`@arqlet/engine-client`](https://www.npmjs.com/package/@arqlet/engine-client)).

> **Status: prototype.** Every API, the JSON protocol and the snapshot format are
> provisional and may change in any release. Large graphs (100K+ nodes) are a goal,
> not a measured result.

## Example

Every operation is a JSON request to one dispatcher. This one lays out a graph in
the JSON form [ELK](https://eclipse.dev/elk/) uses:

```rust
let request = r#"{"op": "elkLayout", "graph": {
  "id": "root",
  "children": [{"id": "a", "width": 40, "height": 30}, {"id": "b", "width": 40, "height": 30}],
  "edges": [{"id": "e1", "sources": ["a"], "targets": ["b"]},
            {"id": "e2", "sources": ["b"], "targets": ["a"]}]
}}"#;
let response = arqlet::dispatch(request);
// {"ok": true, "graph": {...with x, y and edge sections...}, "diagnostics": [...]}
```

Arqlet is not affiliated with the Eclipse Foundation; it contains no ELK code.

## Host API (provisional)

A Rust host (an addon, a server) may build on these names across the patch releases of one minor version (`0.N.x`):
`dispatch`, `dispatch_streaming`, `import`, `community_groups`, `Session`, `protocol::{Request, Response, Edit, handle}`,
`model::{Graph, GraphPatch, Snapshot, LayoutOptions}`, and `host` and `shared_sessions` (what `@arqlet/node` installs: clock,
panic guard, cancel flag, byte cap, shared sessions). A change of one of them in a minor version is listed under "Rust API" in
the upgrade notes of the changelog, and a name is deprecated for one minor version before it is removed where that is
possible. Everything else, including the engine crates re-exported under `layout`, `routing`, `view`, `topology`,
`reference` and `runtime` (hidden from the documentation), may change in any release. The promise covers names and
signatures, not the JSON protocol, which follows the notes of the changelog, nor the snapshot format.
`tests/api.rs` compiles import, patch, overview and export record against this API alone.

See the [repository](https://github.com/intentweave/arqlet) for the documentation,
the browser demo and the current status.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
