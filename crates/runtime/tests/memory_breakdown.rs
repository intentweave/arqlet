//! #766 (provisional): `memory` answers `breakdown`, the session's bytes by what they hold, beside `parts`. The categories add up to
//! `total` (exactly: every part goes into one category), `parts` and `total` are what they were, and the figures say what they
//! should about a structure-only session: ids and their copies, records and adjacency are there, layout state is not.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

const CATEGORIES: [&str; 11] = [
    "ids",
    "idCopies",
    "kindsAndLabels",
    "records",
    "adjacency",
    "indexes",
    "layoutState",
    "changeLog",
    "caches",
    "content",
    "other",
];

/// Containment only: three trees of 40 nodes.
fn tree() -> Value {
    let mut nodes = Vec::new();
    for t in 0..3 {
        nodes.push(json!({"id": format!("root-{t}"), "kind": "package", "label": ""}));
        for i in 1..40 {
            let p = if i == 1 || i % 5 == 0 {
                format!("root-{t}")
            } else {
                format!("t{t}-n{}", i - 1)
            };
            nodes.push(
                json!({"id": format!("t{t}-n{i}"), "kind": "file", "label": "", "parentId": p}),
            );
        }
    }
    json!({"nodes": nodes, "edges": []})
}

/// Edges between nearby nodes, parallel edges and a self-loop.
fn graph() -> Value {
    let mut g = tree();
    let ids: Vec<String> = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    let mut edges = Vec::new();
    for (k, id) in ids.iter().enumerate() {
        edges.push(json!({"id": format!("e{k}"), "kind": "calls", "source": id, "target": ids[(k * 7 + 3) % ids.len()]}));
        edges.push(json!({"id": format!("p{k}"), "kind": "reads", "source": id, "target": ids[(k + 1) % ids.len()]}));
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": ids[5], "target": ids[5]}));
    edges.push(json!({"id": "dup", "kind": "calls", "source": ids[5], "target": ids[6]}));
    edges.push(json!({"id": "dup2", "kind": "calls", "source": ids[5], "target": ids[6]}));
    g["edges"] = json!(edges);
    g
}

/// One hub that every other node points at, with a few containers and labels.
fn star() -> Value {
    let mut nodes = vec![json!({"id": "hub", "kind": "service", "label": "hub"})];
    let mut edges = Vec::new();
    for i in 0..150 {
        let mut n =
            json!({"id": format!("leaf-{i}"), "kind": "endpoint", "label": format!("leaf {i}")});
        if i % 10 != 0 {
            n["parentId"] = json!(format!("leaf-{}", i - i % 10));
        }
        nodes.push(n);
        edges.push(json!({"id": format!("s{i}"), "kind": "calls", "source": format!("leaf-{i}"), "target": "hub"}));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn check(m: &Value, what: &str) -> u64 {
    assert_eq!(m["ok"], true, "{what}: {m}");
    let parts: u64 = m["parts"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(Value::as_u64)
        .sum();
    let total = m["total"].as_u64().unwrap();
    assert_eq!(total, parts, "{what}: total is the sum of parts");
    let b = m["breakdown"]
        .as_object()
        .unwrap_or_else(|| panic!("{what}: no breakdown: {m}"));
    assert_eq!(b.len(), CATEGORIES.len(), "{what}: {b:?}");
    let sum: u64 = CATEGORIES
        .iter()
        .map(|c| b[*c].as_u64().unwrap_or_else(|| panic!("{what}: {c}")))
        .sum();
    // Stated tolerance: none. Every part goes into one category, so the sum is the total to the byte.
    assert_eq!(sum, total, "{what}: breakdown {b:?} against total");
    total
}

fn run(graph: &Value, limit: Option<usize>, what: &str) {
    let mut s = EngineSession::new();
    let mut req = json!({"op": "import", "graph": graph, "layout": "defer", "scene": false});
    if let Some(l) = limit {
        req["limit"] = json!(l);
    }
    let a = s.run_value(&req);
    assert_eq!(a["ok"], true, "{what}: {a}");
    let m = s.run_value(&json!({"op": "memory"}));
    let first = check(&m, &format!("{what}, structure only"));
    let b = &m["breakdown"];
    let nodes = graph["nodes"].as_array().unwrap().len();
    let edges = graph["edges"].as_array().unwrap().len();
    assert!(
        b["ids"].as_u64().unwrap() >= (nodes + edges) as u64,
        "{what}: an id is at least a byte"
    );
    assert!(b["records"].as_u64().unwrap() > 0, "{what}");
    if edges > 0 {
        assert!(
            b["idCopies"].as_u64().unwrap() > 0,
            "{what}: edges name their ends by copies"
        );
    }
    assert!(
        b["layoutState"].as_u64().unwrap() < b["records"].as_u64().unwrap(),
        "{what}: no layout yet: {b}"
    );
    assert_eq!(b["changeLog"], 0, "{what}");
    assert!(m["parts"].get("breakdown").is_none());
    // After the first view and after a read that builds the query index: layout state and caches appear.
    assert_eq!(s.run_value(&json!({"op": "scene"}))["ok"], true, "{what}");
    let after_view = check(
        &s.run_value(&json!({"op": "memory"})),
        &format!("{what}, after the view"),
    );
    assert!(after_view >= first, "{what}");
    let read = json!({"op": "neighbourhood", "nodeId": graph["nodes"][3]["id"], "hops": 1});
    assert_eq!(s.run_value(&read)["ok"], true, "{what}");
    let m = s.run_value(&json!({"op": "memory"}));
    check(&m, &format!("{what}, after a read"));
    assert!(
        m["breakdown"]["caches"].as_u64().unwrap() > 0,
        "{what}: the query index is a cache: {m}"
    );
    assert!(
        m["breakdown"]["layoutState"].as_u64().unwrap() > 0,
        "{what}: {m}"
    );
}

#[test]
fn the_breakdown_adds_up_to_the_total_on_three_shapes() {
    for (name, g) in [("tree", tree()), ("graph", graph()), ("star", star())] {
        run(&g, Some(20), &format!("{name}, bounded"));
        run(&g, Some(10_000), &format!("{name}, whole graph in view"));
    }
}

/// A written session (a change log) is split too.
#[test]
fn the_breakdown_adds_up_after_a_write() {
    let mut s = EngineSession::new();
    let a = s.run_value(
        &json!({"op": "import", "graph": graph(), "layout": "defer", "scene": false, "limit": 20}),
    );
    assert_eq!(a["ok"], true, "{a}");
    let w = s.run_value(&json!({"op": "patch", "layout": "defer", "patch": {
        "nodes": [{"id": "new-1", "kind": "file", "label": "", "parentId": "root-0"}],
        "edges": [{"id": "new-e", "kind": "calls", "source": "new-1", "target": "root-1"}]}}));
    assert_eq!(w["ok"], true, "{w}");
    let m = s.run_value(&json!({"op": "memory"}));
    check(&m, "after a write");
    assert!(m["breakdown"]["changeLog"].as_u64().unwrap() > 0, "{m}");
}

/// ADR 0053, slice 4: an unbounded session in the chunked state of deferred node writes (no layout since), and after the layout
/// has made the flat graph again: the breakdown adds up to the total in both.
#[test]
fn the_breakdown_adds_up_in_the_chunked_state_of_deferred_node_writes() {
    let mut s = EngineSession::new();
    let a = s.run_value(&json!({"op": "import", "graph": graph(), "scene": false, "limit": 10000}));
    assert_eq!(a["ok"], true, "{a}");
    // One immediate write: the session keeps the structure the chunked state builds on.
    let w = s.run_value(
        &json!({"op": "patch", "layout": "now", "scene": false, "patch": {
        "nodes": [{"id": "warm", "kind": "file", "label": "", "parentId": "root-0"}]}}),
    );
    assert_eq!(w["ok"], true, "{w}");
    // A move below a node of the same patch is one the in-place path (#1220) declines; the chunks serve it, from the fifth write on.
    for i in 0..8 {
        let moved: Vec<Value> = (i > 0)
            .then(|| json!({"id": format!("c{}", i - 1), "parentId": format!("c{i}")}))
            .into_iter()
            .collect();
        let w = s.run_value(&json!({"op": "patch", "layout": "defer", "scene": false, "patch": {
            "nodes": [{"id": format!("c{i}"), "kind": "file", "label": "", "parentId": "root-0"}],
            "edges": [{"id": format!("ce{i}"), "kind": "calls", "source": format!("c{i}"), "target": "root-1"}],
            "changeNodes": moved}}));
        assert_eq!(w["ok"], true, "{w}");
    }
    assert!(
        s.snapshot_copy_for_measurement()
            .is_some_and(|x| x.full_graph.is_some()),
        "the session is in the chunked state"
    );
    let m = s.run_value(&json!({"op": "memory"}));
    let chunked = check(&m, "chunked state");
    assert!(
        s.snapshot_copy_for_measurement()
            .is_some_and(|x| x.full_graph.is_some()),
        "the memory request leaves the chunked state as it is"
    );
    assert!(m["breakdown"]["records"].as_u64().unwrap() > 0, "{m}");
    // The first request that needs the flat lists makes them again.
    assert_eq!(
        s.run_value(&json!({"op": "layout", "scene": false}))["ok"],
        true
    );
    assert!(s.snapshot().is_some_and(|x| x.full_graph.is_none()));
    let flat = check(&s.run_value(&json!({"op": "memory"})), "after the layout");
    assert!(flat > 0 && chunked > 0);
}
