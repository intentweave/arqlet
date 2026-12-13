//! #716: the open ends of a scope count only the edges the scope follows. A neighbourhood with `edgeTypes` has a boundary, stubs
//! and counts of those kinds only; an edge of another kind across the cut is not an open end of this scope (it is not followed, so
//! opening the end would not show it). Without `edgeTypes` every kind counts, as before. All requests go through a session.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn node(id: &str) -> Value {
    json!({"id": id, "kind": "k", "label": id})
}

fn edge(id: &str, kind: &str, s: &str, t: Option<&str>) -> Value {
    let mut e = json!({"id": id, "kind": kind, "source": s});
    if let Some(t) = t {
        e["target"] = json!(t);
    }
    e
}

/// `x` has edges of kinds a, b and c: two of a (one in, one out), one of b, a parallel edge of kind c to `n1` (which has an a
/// edge too), more c edges to `n4` and `n5`, a self-loop of kind c, a c edge to an id the store lacks and one without a target.
fn graph() -> Value {
    json!({
        "nodes": [node("x"), node("n1"), node("n2"), node("n3"), node("n4"), node("n5")],
        "edges": [
            edge("xa1", "a", "x", Some("n1")), edge("xa2", "a", "n2", Some("x")), edge("xb", "b", "x", Some("n3")),
            edge("xc1", "c", "x", Some("n1")), edge("xc4", "c", "x", Some("n4")), edge("xc5", "c", "n5", Some("x")),
            edge("xcc", "c", "x", Some("x")), edge("ghost", "c", "x", Some("nowhere")), edge("loose", "c", "x", None),
        ]
    })
}

fn serve(session: &mut EngineSession, request: Value, graph: &Value) -> Value {
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let mut r = request.clone();
        r["blocks"] = json!(blocks);
        r["round"] = json!(round);
        let answer = session.run_value(&r);
        if answer["error"] != "demand" {
            return answer;
        }
        let loaded = call(
            json!({"op": "referenceBlocks", "graph": graph, "revision": 7,
            "demands": answer["demand"]["blocks"]}),
        );
        blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
    }
    panic!("the demand never ended");
}

fn open(edge_types: Option<Value>, level: &str) -> (EngineSession, Value) {
    let mut scope = json!({"kind": "neighbourhood", "anchors": ["x"], "hops": 0});
    if let Some(t) = edge_types {
        scope["edgeTypes"] = t;
    }
    let mut s = EngineSession::default();
    let answer = serve(
        &mut s,
        json!({"op": "openScope", "open": true, "scope": scope, "revision": 7,
            "options": {"appearance": {"openEnds": level}}}),
        &graph(),
    );
    assert_eq!(answer["ok"], true, "{answer}");
    (s, answer)
}

fn boundary_ids(v: &Value) -> BTreeSet<String> {
    v["boundary"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["edge"].as_str().unwrap().to_string())
        .collect()
}

fn total(v: &Value) -> u64 {
    v["boundaryCounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["count"].as_u64().unwrap())
        .sum()
}

fn ends_total(scene: &Value) -> u64 {
    scene["openEnds"]
        .as_array()
        .map_or(0, |l| l.iter().map(|e| e["count"].as_u64().unwrap()).sum())
}

fn set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

fn scene_of(s: &mut EngineSession) -> Value {
    s.run_value(&json!({"op": "scene"}))["scene"].clone()
}

#[test]
fn the_boundary_and_the_stubs_hold_only_the_followed_kinds() {
    let (mut s, a) = open(Some(json!(["a", "b"])), "all");
    assert_eq!(boundary_ids(&a), set(&["xa1", "xa2", "xb"]), "{a}");
    assert_eq!(total(&a), 3);
    let stubs: BTreeSet<String> = a["stubs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(stubs, set(&["n1", "n2", "n3"]), "{a}");
    assert_eq!(a["completeness"]["boundary"], 3);
    // The scene says the same: the open ends and the stub boxes are those of the followed kinds.
    let scene = scene_of(&mut s);
    assert_eq!(
        ends_total(&scene),
        0,
        "no unresolved or loose edge of kind a or b"
    );
    let boxes: BTreeSet<String> = scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(boxes, set(&["x", "n1", "n2", "n3"]), "{scene}");
}

#[test]
fn an_unresolved_edge_of_another_kind_is_not_an_open_end() {
    let (mut s, a) = open(Some(json!(["a"])), "unresolved");
    assert_eq!(boundary_ids(&a), set(&["xa1", "xa2"]), "{a}");
    assert_eq!(ends_total(&scene_of(&mut s)), 0);
    // Following the kind of the unresolved edge: its ends appear.
    let (mut s, a) = open(Some(json!(["c"])), "unresolved");
    assert_eq!(
        boundary_ids(&a),
        set(&["xc1", "xc4", "xc5", "ghost", "loose"]),
        "{a}"
    );
    assert_eq!(ends_total(&scene_of(&mut s)), 2);
}

#[test]
fn without_edge_types_every_kind_counts() {
    let (_, a) = open(None, "all");
    assert_eq!(
        boundary_ids(&a),
        set(&["xa1", "xa2", "xb", "xc1", "xc4", "xc5", "ghost", "loose"]),
        "{a}"
    );
    assert_eq!(total(&a), 8);
}

#[test]
fn expanding_at_an_end_adds_as_many_nodes_as_the_end_counted() {
    let g = graph();
    let (mut s, a) = open(Some(json!(["a", "b"])), "all");
    let stubs = a["stubs"].as_array().unwrap().len() as u64;
    // Opening the frontier adds exactly the far ends the boundary named; the cut then holds nothing (kind c is not followed).
    let e = serve(&mut s, json!({"op": "expandScope"}), &g);
    assert_eq!(e["ok"], true, "{e}");
    assert_eq!(e["added"]["nodes"], stubs, "{e}");
    assert!(boundary_ids(&e).is_empty(), "{e}");
    // One end: n1 joins, its parallel c edge to x is an ordinary edge, and the other ends stay.
    let (mut t, _) = open(Some(json!(["a", "b"])), "all");
    let one = serve(
        &mut t,
        json!({"op": "expandScope", "at": ["n1"], "hops": 0}),
        &g,
    );
    assert_eq!(one["added"]["nodes"], 1, "{one}");
    assert_eq!(boundary_ids(&one), set(&["xa2", "xb"]), "{one}");
}

#[test]
fn evicting_a_member_does_not_turn_an_unfollowed_edge_into_an_open_end() {
    let g = graph();
    let (mut s, _) = open(Some(json!(["a", "b"])), "all");
    let e = serve(&mut s, json!({"op": "expandScope"}), &g);
    assert_eq!(e["ok"], true, "{e}");
    let ev = s.run_value(&json!({"op": "evictScope", "keep": []}));
    assert_eq!(ev["ok"], true, "{ev}");
    assert_eq!(boundary_ids(&ev), set(&["xa1", "xa2", "xb"]), "{ev}");
}
