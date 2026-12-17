//! Arqlet: an incremental graph-layout engine for nested graphs with ports.
//!
//! **Provisional.** Arqlet is a prototype; every API, the JSON protocol and the snapshot format may change in any
//! release. This crate re-exports the engine's crates under one name.
//!
//! Every operation is a JSON request to one dispatcher, [`dispatch`]: the same protocol runs natively, in the browser
//! (WASM, npm package `@arqlet/engine-client`) and behind a backend. The response is `{"ok": true, ...}` or
//! `{"ok": false, "error": ...}`; it never panics on bad input.
//!
//! ```
//! // A graph in the JSON form ELK uses: two nodes and a cycle between them.
//! let request = r#"{"op": "elkLayout", "graph": {
//!   "id": "root",
//!   "children": [{"id": "a", "width": 40, "height": 30}, {"id": "b", "width": 40, "height": 30}],
//!   "edges": [{"id": "e1", "sources": ["a"], "targets": ["b"]},
//!             {"id": "e2", "sources": ["b"], "targets": ["a"]}]
//! }}"#;
//! let response = arqlet::dispatch(request);
//! // The graph comes back with positions (`x`, `y`) and edge `sections`.
//! assert!(response.contains(r#""ok":true"#));
//! ```
//!
//! The same requests exist as Rust values ([`protocol::Request`], provisional, ADR 0019): a host in Rust builds them
//! without JSON and gets a [`protocol::Response`].
//!
//! ```
//! use arqlet::protocol::{handle, Request, Response};
//! let graph = serde_json::from_str(r#"{"nodes": [
//!   {"id": "g", "kind": "group", "label": "G", "parentId": null},
//!   {"id": "a", "kind": "fn", "label": "A", "parentId": "g"},
//!   {"id": "b", "kind": "fn", "label": "B", "parentId": "g"}],
//!   "edges": [{"id": "ab", "kind": "calls", "source": "a", "target": "b"}]}"#).unwrap();
//! let Response::Snapshot(snapshot) = handle(Request::Import { graph, limit: 100, options: None }) else { panic!() };
//! assert_eq!(snapshot.graph.nodes.len(), 3);
//! ```
//!
//! A [`Session`] (provisional, ADR 0019) keeps a view's snapshot inside the engine: requests carry only the change, and
//! answers bring the new versions and the scene.
//!
//! ```
//! let mut session = arqlet::Session::new();
//! let graph = r#"{"nodes": [{"id": "g", "kind": "group", "label": "G", "parentId": null},
//!   {"id": "a", "kind": "fn", "label": "A", "parentId": "g"}], "edges": []}"#;
//! session.run(&format!(r#"{{"op": "import", "graph": {graph}, "limit": 10}}"#));
//! let answer = session.run(r#"{"op": "toggle", "nodeId": "g"}"#);
//! assert!(answer.contains(r#""collapsedIds":["g"]"#));
//! ```
//!
//! A Rust host sends the same requests to a resident session as values ([`Session::handle`], provisional, #930): the answer
//! is what [`Session::run`] answers for the request as JSON, and no JSON text is written or parsed. A request on the
//! session's own snapshot names only the versions it expects ([`protocol::Edit::resident`]).
//!
//! ```
//! use arqlet::protocol::{Edit, Request};
//! let graph = serde_json::from_str(r#"{"nodes": [
//!   {"id": "g", "kind": "group", "label": "G", "parentId": null},
//!   {"id": "a", "kind": "fn", "label": "A", "parentId": "g"}], "edges": []}"#).unwrap();
//! let mut session = arqlet::Session::new();
//! let imported = session.handle(Request::Import { graph: Box::new(graph), limit: 10, options: None });
//! let answer: serde_json::Value = serde_json::from_str(&imported.to_json()).unwrap();
//! assert_eq!(answer["ok"], true);
//! let on = Edit::resident(answer["revision"].as_u64().unwrap(), answer["layoutVersion"].as_u64().unwrap());
//! let toggled = session.handle(Request::Toggle { on, node_id: "g".into() });
//! assert!(toggled.to_json().contains(r#""collapsedIds":["g"]"#));
//! ```
//!
//! A host can prepare a large graph once (provisional): [`community_groups`] gives the groups and communities of the view
//! as the `groups` option takes them, so later views need not compute communities again, and [`import`] lays out the
//! first view (with `omitSource` through [`dispatch`], the snapshot leaves the source graph out).
//!
//! ```
//! use arqlet::model::{Graph, LayoutOptions};
//! // Three rings of eight nodes, at the top level.
//! let (mut nodes, mut edges) = (Vec::new(), Vec::new());
//! for ring in ["a", "b", "c"] {
//!     for i in 0..8 {
//!         nodes.push(serde_json::json!({"id": format!("{ring}{i}"), "kind": "fn", "label": format!("{ring}{i}")}));
//!         edges.push(serde_json::json!({"id": format!("{ring}{i}e"), "kind": "calls",
//!             "source": format!("{ring}{i}"), "target": format!("{ring}{}", (i + 1) % 8)}));
//!     }
//! }
//! let graph: Graph = serde_json::from_value(serde_json::json!({"nodes": nodes, "edges": edges})).unwrap();
//! let options = LayoutOptions { communities: 6, ..Default::default() };
//! // In the backend, once: node id → path of group labels.
//! let groups = arqlet::community_groups(&graph, &options).unwrap();
//! assert_eq!(groups.len(), 24);
//! // Later: the same containers from the groups, without Louvain; they start collapsed.
//! let given = LayoutOptions { groups, ..options };
//! let snapshot = arqlet::import(graph, 100, &given).unwrap();
//! assert_eq!(snapshot.collapsed_ids.len(), 3);
//! ```
//!
//! # Host API
//!
//! **Provisional, with a promise (#933).** A Rust host (an addon, a server) may build on these names across the patch releases of
//! one minor version (`0.N.x`); a change of one in the next minor version is announced in the changelog under "Rust API" in the
//! upgrade notes of that release, and a name is deprecated for one minor version before it is removed where that is possible:
//!
//! - [`dispatch`], [`dispatch_streaming`], [`import`] and [`community_groups`];
//! - [`Session`] (`new`, `run`, `run_framed`, `handle`, `handle_framed`) and the typed requests of [`protocol`]
//!   ([`protocol::Request`], [`protocol::Response`], [`protocol::Edit`], [`protocol::handle`]);
//! - the types of [`model`]: [`model::Graph`] (with `from_columns`), [`model::GraphPatch`], [`model::Snapshot`],
//!   [`model::LayoutOptions`];
//! - [`host`] (clock, panic guard, cancellable session runs) and [`shared_sessions`] (the sessions of one process on several
//!   threads), which are what `@arqlet/node` installs (#932).
//!
//! The promise covers the names and signatures, not the answers' content: the JSON protocol follows its own notes in the
//! changelog. New variants of [`protocol::Request`] and [`protocol::Response`] and new fields of the `model` types may appear in a
//! minor version, so match with a wildcard and build values with `..Default::default()` where the type has a default. The
//! snapshot format changes with the engine version (a snapshot of an earlier engine is refused by an edit).
//!
//! Everything else is outside the promise and may change in any release: the engine crates below, which the facade re-exports
//! for those who need them ([`scene`], [`elk`]; the others are hidden from this documentation), and every item of the host
//! API's crates not listed above. The test `tests/api.rs` compiles import, patch, overview and export record against the host
//! API only; `docs/releasing.md` says how a release checks it.
//!
//! The crates, in order of the pipeline (outside the promise):
//!
//! - [`model`]: canonical graph, identities, revisions and layout options (its types named above are host API);
//! - `view`: visible and aggregated projection;
//! - `layout`: layering, ordering, placement, ports and constraints;
//! - `routing`: edge routes and bundles;
//! - [`scene`]: renderer-independent geometry and metrics;
//! - `topology`: planarity embedding and straight-line grid drawings;
//! - `reference`: curated reference diagrams;
//! - [`elk`]: adapter for graphs in ELK's JSON form;
//! - `runtime`: dispatcher, snapshots, patches and incremental scheduling (its `host` and `shared_sessions` are host API).

pub use arqlet_elk as elk;
#[doc(hidden)]
pub use arqlet_layout as layout;
pub use arqlet_model as model;
#[doc(hidden)]
pub use arqlet_reference as reference;
#[doc(hidden)]
pub use arqlet_routing as routing;
#[doc(hidden)]
pub use arqlet_runtime as runtime;
pub use arqlet_runtime::engine_session::EngineSession as Session;
pub use arqlet_runtime::protocol;
pub use arqlet_runtime::{host, shared_sessions};
pub use arqlet_scene as scene;
#[doc(hidden)]
pub use arqlet_topology as topology;
#[doc(hidden)]
pub use arqlet_view as view;

pub use arqlet_runtime::{community_groups, dispatch, dispatch_streaming};

/// Provisional: the first view of `graph` within `limit` (the `import` operation, as [`dispatch`] runs it).
pub fn import(
    graph: model::Graph,
    limit: usize,
    options: &model::LayoutOptions,
) -> Result<model::Snapshot, String> {
    arqlet_runtime::import_graph_with(graph, limit, options)
}
