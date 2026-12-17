//! Provisional (#933): the host API of the facade, used only through the names the crate documents as the host API (see "Host
//! API" in the crate documentation): import, patch, overview and export record through a `Session`, `protocol` values and
//! `model` types. A change that makes this file fail to compile is a change of the host API and needs a "Rust API" entry in the
//! changelog (`docs/releasing.md`).
use arqlet::model::{Graph, GraphPatch};
use arqlet::protocol::{handle, Edit, Request, Response};
use arqlet::Session;
use serde_json::{json, Map, Value};

fn graph() -> Graph {
    serde_json::from_value(json!({
        "nodes": [
            {"id": "g", "kind": "group", "label": "G"},
            {"id": "a", "kind": "fn", "label": "A", "parentId": "g"},
            {"id": "b", "kind": "fn", "label": "B", "parentId": "g"},
            {"id": "c", "kind": "fn", "label": "C"}],
        "edges": [
            {"id": "ab", "kind": "calls", "source": "a", "target": "b"},
            {"id": "bc", "kind": "calls", "source": "b", "target": "c"},
            {"id": "ca", "kind": "calls", "source": "c", "target": "a"}]
    }))
    .unwrap()
}

fn answer(response: &Response) -> Value {
    serde_json::from_str(&response.to_json()).unwrap()
}

#[test]
fn import_patch_overview_and_export_record_use_only_the_host_api() {
    let mut session = Session::new();

    // Import.
    let imported = answer(&session.handle(Request::Import {
        graph: Box::new(graph()),
        limit: 100,
        options: None,
    }));
    assert_eq!(imported["ok"], true, "{imported}");
    let on = |a: &Value| {
        Edit::resident(
            a["revision"].as_u64().unwrap(),
            a["layoutVersion"].as_u64().unwrap(),
        )
    };

    // Patch: one node and one edge more.
    let patch: GraphPatch = serde_json::from_value(json!({
        "nodes": [{"id": "d", "kind": "fn", "label": "D"}],
        "edges": [{"id": "cd", "kind": "calls", "source": "c", "target": "d"}]
    }))
    .unwrap();
    let patched = answer(&session.handle(Request::Patch {
        on: on(&imported),
        patch,
    }));
    assert_eq!(patched["ok"], true, "{patched}");

    // Overview of a whole graph (stateless: the graph is in the request).
    let mut body = Map::new();
    body.insert("graph".into(), serde_json::to_value(graph()).unwrap());
    let overview = handle(Request::Overview { body });
    assert!(
        matches!(overview, Response::Overview(_)),
        "{}",
        overview.to_json()
    );

    // Export record: the session's snapshot, as the JSON a later import takes back.
    let exported = answer(&session.handle(Request::Export { body: Map::new() }));
    assert_eq!(exported["ok"], true, "{exported}");
    let ids: Vec<&str> = exported["snapshot"]["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"d"), "{ids:?}");
}
