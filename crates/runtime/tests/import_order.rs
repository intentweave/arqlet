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
