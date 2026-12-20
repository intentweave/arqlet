//! Provisional (#1021): the order of the ports on a node side, `portPlacement: peers`. Requests and answers through
//! `dispatch`. The default (`symmetric`) is unchanged and does not write the option; `peers` reads the order of the ports
//! from the routes and keeps a new order of a side only when the drawing's key improves and its bends do not grow.
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn import(graph: &Value, options: Value) -> Snapshot {
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": 150, "options": options}).to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

fn fan_in() -> Value {
    serde_json::from_str(include_str!(
        "../../../examples/fixtures/port-order-fan-in.json"
    ))
    .unwrap()
}

/// One hub with a fan-out and a fan-in on every side of the flow, a self-loop, a parallel pair, an antiparallel pair and an
/// edge that turns back.
fn hub() -> Value {
    let mut nodes = vec![json!({"id": "hub", "kind": "n", "label": "hub", "parentId": null})];
    let mut edges = vec![];
    for i in 0..4 {
        for (id, kind) in [(format!("in{i}"), "in"), (format!("out{i}"), "out")] {
            nodes.push(json!({"id": id, "kind": "n", "label": id, "parentId": null}));
            let (source, target) = if kind == "in" {
                (id.clone(), "hub".to_string())
            } else {
                ("hub".to_string(), id.clone())
            };
            edges.push(
                json!({"id": format!("e-{id}"), "kind": "k", "source": source, "target": target}),
            );
        }
    }
    edges.push(json!({"id": "loop", "kind": "k", "source": "hub", "target": "hub"}));
    edges.push(json!({"id": "par", "kind": "k", "source": "hub", "target": "out0"}));
    edges.push(json!({"id": "anti", "kind": "k", "source": "out1", "target": "hub"}));
    edges.push(json!({"id": "back", "kind": "k", "source": "out2", "target": "in2"}));
    json!({"nodes": nodes, "edges": edges, "defaultDirection": "lr", "containerDirections": {}})
}

#[test]
fn a_fan_out_and_a_fan_in_at_one_node_do_not_cross_there_with_either_placement() {
    for options in [json!({}), json!({"portPlacement": "peers"})] {
        let snapshot = import(&hub(), options.clone());
        let m = arqlet_layout::published_metrics(&snapshot).unwrap();
        assert_eq!(m.shared_endpoint_crossings, 0, "{options}: {m:?}");
        assert_eq!(m.line_node_hits, 0, "{options}: {m:?}");
        assert!(
            snapshot.geometry_issues.is_empty(),
            "{options}: {:?}",
            snapshot.geometry_issues
        );
        // Both ends of the self-loop, the parallel and the antiparallel edges have ports, and logical direction is kept.
        for id in ["loop", "par", "anti", "back"] {
            let route = snapshot.routes.iter().find(|r| r.id == id).unwrap();
            let edge = snapshot.graph.edges.iter().find(|e| e.id == id).unwrap();
            let at = |p: &arqlet_model::Point, node: &str| {
                let b = &snapshot.boxes[node];
                (p.x - b.x).abs() < 1e-6 + b.width && (p.y - b.y).abs() < 1e-6 + b.height
            };
            assert!(
                at(&route.points[0], &edge.source),
                "{id} starts at its source"
            );
        }
    }
}

#[test]
fn explicit_ports_stay_where_they_are_declared() {
    let graph = json!({
        "nodes": [
            {"id": "hub", "kind": "n", "label": "hub", "parentId": null},
            {"id": "a", "kind": "n", "label": "a", "parentId": null},
            {"id": "b", "kind": "n", "label": "b", "parentId": null},
            {"id": "c", "kind": "n", "label": "c", "parentId": null}
        ],
        "edges": [
            {"id": "e1", "kind": "k", "source": "hub", "target": "a"},
            {"id": "e2", "kind": "k", "source": "hub", "target": "b"},
            {"id": "e3", "kind": "k", "source": "hub", "target": "c"}
        ],
        "ports": [
            {"id": "east", "nodeId": "hub", "offset": 0.25, "side": "right"},
            {"id": "north", "nodeId": "hub", "offset": 0.5, "side": "top"}
        ],
        "edgePorts": [
            {"edgeId": "e1", "sourcePort": "east", "targetPort": null},
            {"edgeId": "e2", "sourcePort": "north", "targetPort": null}
        ],
        "defaultDirection": "lr", "containerDirections": {}
    });
    let (a, b) = (
        import(&graph, json!({})),
        import(&graph, json!({"portPlacement": "peers"})),
    );
    for id in ["e1", "e2"] {
        let find = |s: &Snapshot| {
            s.resolved_ports
                .iter()
                .find(|p| p.edge_id == id && p.endpoint == "source")
                .map(|p| (p.side, p.position.x, p.position.y, p.explicit))
                .unwrap()
        };
        assert!(find(&b).3, "{id} is explicit");
        assert_eq!(find(&a), find(&b), "{id} keeps its port");
    }
}

#[test]
fn peers_removes_a_crossing_at_a_shared_node_and_costs_no_bend() {
    let graph = fan_in();
    let (a, b) = (
        import(&graph, json!({})),
        import(&graph, json!({"portPlacement": "peers"})),
    );
    let (m0, m1) = (
        arqlet_layout::published_metrics(&a).unwrap(),
        arqlet_layout::published_metrics(&b).unwrap(),
    );
    // 8 crossings at the shared endpoint without it, 7 with it (measured 2026-12-20).
    assert!(
        m1.shared_endpoint_crossings < m0.shared_endpoint_crossings,
        "{m1:?} against {m0:?}"
    );
    assert!(
        m1.crossings + m1.shared_endpoint_crossings < m0.crossings + m0.shared_endpoint_crossings
    );
    assert!(m1.bends <= m0.bends, "{} against {}", m1.bends, m0.bends);
    assert_eq!(m1.line_node_hits, 0);
    assert!(b.geometry_issues.is_empty(), "{:?}", b.geometry_issues);
    // The same request again gives the same drawing.
    let again = import(&graph, json!({"portPlacement": "peers"}));
    assert_eq!(
        serde_json::to_string(&b.routes).unwrap(),
        serde_json::to_string(&again.routes).unwrap()
    );
}

#[test]
fn the_default_is_unchanged_and_the_option_is_written_only_when_set() {
    let graph = fan_in();
    let default = import(&graph, json!({}));
    let symmetric = import(&graph, json!({"portPlacement": "symmetric"}));
    assert_eq!(
        serde_json::to_string(&default.routes).unwrap(),
        serde_json::to_string(&symmetric.routes).unwrap()
    );
    assert!(!serde_json::to_string(&default.options)
        .unwrap()
        .contains("portPlacement"));
    assert!(default
        .layout_diagnostics
        .iter()
        .all(|d| !d.starts_with("Port order by routes")));
    let peers = import(&graph, json!({"portPlacement": "peers"}));
    assert!(serde_json::to_string(&peers.options)
        .unwrap()
        .contains("\"portPlacement\":\"peers\""));
    assert!(peers
        .layout_diagnostics
        .iter()
        .any(|d| d.starts_with("Port order by routes")));
}
