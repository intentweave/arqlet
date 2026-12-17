//! #919 (provisional): `options.importOrder` makes a bounded import keep the host's top nodes instead of the engine's first.
//! Requests and answers through `dispatch`.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

/// A hub `h` with ten spokes `s0..s9` (the engine's choice at a small limit), and six loose nodes `l0..l5`.
fn graph() -> Value {
    let mut nodes = vec![json!({"id": "h", "kind": "n", "label": "h"})];
    let mut edges = Vec::new();
    for i in 0..10 {
        nodes.push(json!({"id": format!("s{i}"), "kind": "n", "label": format!("s{i}")}));
        edges.push(
            json!({"id": format!("e{i}"), "kind": "e", "source": "h", "target": format!("s{i}")}),
        );
    }
    for i in 0..6 {
        nodes.push(json!({"id": format!("l{i}"), "kind": "n", "label": format!("l{i}")}));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn import(limit: u64, options: Value) -> Value {
    let mut r = json!({"op": "import", "graph": graph(), "limit": limit});
    if !options.is_null() {
        r["options"] = options;
    }
    call(r)
}

fn shown(answer: &Value) -> BTreeSet<String> {
    assert_eq!(answer["ok"], true, "{answer}");
    answer["snapshot"]["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect()
}

fn set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_view_keeps_the_hosts_top_nodes() {
    // By the engine's order the hub and its spokes come first.
    assert!(shown(&import(4, Value::Null)).contains("h"));
    let a = import(4, json!({"importOrder": ["l3", "l0", "s7", "l5", "h"]}));
    assert_eq!(shown(&a), set(&["l3", "l0", "s7", "l5"]), "{a}");
    // The order is a request input: the snapshot does not carry it.
    assert!(a["snapshot"]["options"].get("importOrder").is_none());
}

#[test]
fn a_short_list_is_filled_by_the_engine_and_repeats_count_once() {
    let a = shown(&import(4, json!({"importOrder": ["l2", "l2", "l1"]})));
    assert!(
        a.contains("l2") && a.contains("l1") && a.len() == 4,
        "{a:?}"
    );
    // Deterministic: the same request, the same view.
    assert_eq!(
        a,
        shown(&import(4, json!({"importOrder": ["l2", "l2", "l1"]})))
    );
}

#[test]
fn an_unknown_id_is_refused_by_name() {
    let a = import(4, json!({"importOrder": ["l1", "nope"]}));
    assert_eq!(a["ok"], false);
    assert!(a["error"].as_str().unwrap().contains("nope"), "{a}");
}

#[test]
fn without_an_order_the_import_is_what_it_was() {
    let plain = import(4, Value::Null);
    let empty = import(4, json!({"importOrder": []}));
    assert_eq!(plain, empty);
}

fn plain_graph() -> Value {
    let nodes: Vec<Value> = (0..12)
        .map(|i| json!({"id": format!("n{i}"), "kind": "file", "label": format!("f{i}")}))
        .collect();
    let edges: Vec<Value> = (0..12)
        .map(|i| json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{i}"), "target": format!("n{}", (i * 5 + 1) % 12)}))
        .collect();
    json!({"nodes": nodes, "edges": edges})
}

#[test]
fn a_view_of_a_shared_source_takes_the_hosts_order_too() {
    use arqlet_runtime::shared_views::SharedViewStore;
    let store = SharedViewStore::default();
    let opened: Value =
        serde_json::from_str(&store.open_source(&json!({"graph": plain_graph()}).to_string()))
            .unwrap();
    assert_eq!(opened["ok"], true, "{opened}");
    let nodes_of = |request: Value| -> BTreeSet<String> {
        let view: Value = serde_json::from_str(&store.open_view(1, &request.to_string())).unwrap();
        assert_eq!(view["ok"], true, "{view}");
        let id = view["view"].as_u64().unwrap();
        let scene: Value =
            serde_json::from_str(&store.view_run(id, &json!({"op": "scene"}).to_string())).unwrap();
        scene["scene"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_str().unwrap().to_string())
            .collect()
    };
    // The engine's kept selections are cached by limit: an order must not be answered from them, nor leave one behind.
    let by_engine = nodes_of(json!({"limit": 3}));
    assert_eq!(
        nodes_of(json!({"limit": 3, "options": {"importOrder": ["n11", "n3", "n7", "n0"]}})),
        set(&["n11", "n3", "n7"])
    );
    assert_eq!(
        nodes_of(json!({"limit": 3, "options": {"importOrder": ["n9", "n2", "n4"]}})),
        set(&["n9", "n2", "n4"])
    );
    assert_eq!(nodes_of(json!({"limit": 3})), by_engine);
    // An id that is no node is refused by name.
    let bad: Value = serde_json::from_str(&store.open_view(
        1,
        &json!({"limit": 3, "options": {"importOrder": ["n1", "nope"]}}).to_string(),
    ))
    .unwrap();
    assert_eq!(bad["ok"], false);
    assert!(bad["error"].as_str().unwrap().contains("nope"), "{bad}");
}

#[test]
fn a_sealed_build_takes_the_order_and_refuses_an_unknown_id_by_name() {
    use arqlet_runtime::engine_session::EngineSession;
    let g = plain_graph();
    let build = |s: &mut EngineSession, request: Value| {
        let mut request = request;
        request["op"] = json!("build");
        s.run_value(&request)
    };
    let mut s = EngineSession::new();
    let begun = build(&mut s, json!({"action": "begin"}));
    assert_eq!(begun["ok"], true, "{begun}");
    let id = begun["build"]["buildId"].clone();
    let appended = build(
        &mut s,
        json!({"action": "append", "buildId": id, "seq": 0, "nodes": g["nodes"], "edges": g["edges"]}),
    );
    assert_eq!(appended["ok"], true, "{appended}");
    let bad = build(
        &mut s,
        json!({"action": "seal", "buildId": id, "limit": 3, "scene": false,
               "options": {"importOrder": ["n1", "nope"]}}),
    );
    assert_eq!(bad["ok"], false);
    assert!(bad["error"].as_str().unwrap().contains("nope"), "{bad}");
    // The refusal leaves the build open.
    let sealed = build(
        &mut s,
        json!({"action": "seal", "buildId": id, "limit": 3, "scene": false,
               "options": {"importOrder": ["n9", "n2", "n4", "n1"]}}),
    );
    assert_eq!(sealed["ok"], true, "{sealed}");
    let exported = s.run_value(&json!({"op": "export"}));
    assert_eq!(shown(&exported), set(&["n9", "n2", "n4"]));
}

#[test]
fn hidden_nodes_do_not_count_against_the_limit_and_a_container_counts_as_itself() {
    let g = graph();
    let mut nodes = vec![json!({"id": "x", "kind": "secret", "label": "x"})];
    nodes.extend(g["nodes"].as_array().unwrap().iter().cloned());
    let a = call(
        json!({"op": "import", "graph": {"nodes": nodes, "edges": g["edges"]}, "limit": 3,
        "options": {"importOrder": ["x", "l3", "l0", "l1", "l2", "l4"],
                    "hidden": {"nodes": ["l3"], "nodeKinds": ["secret"]}}}),
    );
    // A list led by hidden ids (by id and by kind) still gives `limit` nodes that are shown.
    assert_eq!(shown(&a), set(&["l0", "l1", "l2"]), "{a}");
    // A container in the list is the container and one node of the limit, not its members.
    let mut with_container = g["nodes"].as_array().unwrap().clone();
    with_container.push(json!({"id": "c", "kind": "n", "label": "c"}));
    with_container.push(json!({"id": "c1", "kind": "n", "label": "c1", "parentId": "c"}));
    let b = call(
        json!({"op": "import", "graph": {"nodes": with_container, "edges": g["edges"]},
        "limit": 2, "options": {"importOrder": ["c", "l5", "c1"]}}),
    );
    assert_eq!(shown(&b), set(&["c", "l5"]), "{b}");
}
