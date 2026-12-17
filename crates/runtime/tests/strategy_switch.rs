//! #717 criterion 4: the `strategy` operation without `nodeId` switches the root strategy of a snapshot: a new layout
//! version, and the drawing of a fresh import with that `defaultStrategy`; stale and unknown requests are refused.
use serde_json::{json, Value};

fn graph(strategy: &str) -> Value {
    let mut nodes = vec![];
    let mut edges = vec![];
    for c in 0..4 {
        for i in 0..4 {
            nodes.push(json!({"id": format!("n{c}_{i}"), "kind": "k", "label": "n"}));
            if i > 0 {
                let (s, t) = (format!("n{c}_{}", i - 1), format!("n{c}_{i}"));
                edges.push(
                    json!({"id": format!("e{c}_{i}"), "kind": "line", "source": s, "target": t}),
                );
            }
        }
        edges.push(json!({"id": format!("c{c}"), "kind": "line", "source": format!("n{c}_0"), "target": format!("n{c}_2")}));
    }
    json!({"nodes": nodes, "edges": edges, "defaultDirection": "auto", "defaultStrategy": strategy})
}

fn run(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

fn import(strategy: &str) -> Value {
    let a = run(json!({"op": "import", "graph": graph(strategy), "limit": 1000}));
    assert_eq!(a["ok"], true, "{a}");
    a
}

fn switch(snapshot: &Value, strategy: Value) -> Value {
    run(
        json!({"op": "strategy", "snapshot": snapshot, "expectedRevision": snapshot["revision"],
        "expectedLayoutVersion": snapshot["layoutVersion"], "strategy": strategy}),
    )
}

/// The drawing of a snapshot: boxes and edge routes, without the bookkeeping that names the history.
fn drawing(answer: &Value) -> Value {
    let s = &answer["snapshot"];
    json!({"boxes": s["boxes"], "routes": s["routes"], "scene": answer["scene"]})
}

#[test]
fn a_root_switch_equals_a_fresh_import_with_that_strategy() {
    for (from, to) in [
        ("none", "octilinear"),
        ("none", "organic"),
        ("organic", "none"),
        ("octilinear", "none"),
    ] {
        let start = import(from);
        let switched = switch(&start["snapshot"], json!(to));
        assert_eq!(switched["ok"], true, "{from}->{to}: {switched}");
        let fresh = import(to);
        assert_ne!(
            drawing(&start),
            drawing(&switched),
            "{from}->{to} changed nothing"
        );
        assert_eq!(drawing(&switched), drawing(&fresh), "{from}->{to}");
        assert_eq!(
            switched["snapshot"]["layoutVersion"].as_u64().unwrap(),
            start["snapshot"]["layoutVersion"].as_u64().unwrap() + 1,
            "{from}->{to}"
        );
    }
}

#[test]
fn a_stale_or_unknown_switch_is_refused() {
    let start = import("none");
    let s = &start["snapshot"];
    let stale = run(
        json!({"op": "strategy", "snapshot": s, "expectedRevision": 999,
        "expectedLayoutVersion": s["layoutVersion"], "strategy": "organic"}),
    );
    assert_eq!(stale["ok"], false, "{stale}");
    let stale = run(
        json!({"op": "strategy", "snapshot": s, "expectedRevision": s["revision"],
        "expectedLayoutVersion": 999, "strategy": "organic"}),
    );
    assert_eq!(stale["ok"], false, "{stale}");
    let unknown = switch(s, json!("bogus"));
    assert_eq!(unknown["ok"], false, "{unknown}");
    assert!(unknown.to_string().contains("bogus"), "{unknown}");
}

fn bus_graph(strategy: &str) -> Value {
    let mut nodes = vec![
        json!({"id": "can", "kind": "bus", "label": "CAN", "shape": "busLine"}),
        json!({"id": "display", "kind": "ecu", "label": "Display"}),
    ];
    let mut edges =
        vec![json!({"id": "out", "kind": "connects", "source": "can", "target": "display"})];
    for i in 0..5 {
        nodes.push(json!({"id": format!("ecu{i}"), "kind": "ecu", "label": format!("ECU {i}")}));
        edges.push(json!({"id": format!("in{i}"), "kind": "connects", "source": format!("ecu{i}"), "target": "can"}));
    }
    json!({"defaultDirection": "tb", "nodes": nodes, "edges": edges, "defaultStrategy": strategy})
}

#[test]
fn a_view_with_a_bus_line_switches_like_a_fresh_import() {
    for (from, to) in [("none", "organic"), ("organic", "none")] {
        let open = |s: &str| run(json!({"op": "import", "graph": bus_graph(s), "limit": 100}));
        let start = open(from);
        assert_eq!(start["ok"], true, "{start}");
        let switched = switch(&start["snapshot"], json!(to));
        assert_eq!(switched["ok"], true, "{from}->{to}: {switched}");
        assert_eq!(drawing(&switched), drawing(&open(to)), "{from}->{to}");
    }
}

#[test]
fn a_lens_view_switches_or_is_refused_with_a_reason() {
    let people: Value =
        serde_json::from_str(include_str!("../../../examples/lens/people.json")).unwrap();
    let all: Value =
        serde_json::from_str(include_str!("../../../examples/lens/expected.json")).unwrap();
    let opened =
        run(json!({"op": "lens", "graph": people, "lens": all["busByInstitution"]["lens"]}));
    assert_eq!(opened["ok"], true, "{opened}");
    let switched = switch(&opened["snapshot"], json!("organic"));
    if switched["ok"] == true {
        assert_eq!(
            switched["snapshot"]["layoutVersion"].as_u64().unwrap(),
            opened["snapshot"]["layoutVersion"].as_u64().unwrap() + 1
        );
    } else {
        assert!(
            !switched["error"].as_str().unwrap_or("").is_empty(),
            "{switched}"
        );
    }
}
