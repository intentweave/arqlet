//! #929 (provisional): a graph from columns (`Graph::from_columns`). Acceptance: the graph a Rust host builds from its arrays
//! is the graph the JSON of the same graph reads as, and everything after it through a session is byte for byte the same
//! (the import, a patch, a toggle).
use arqlet_model::{EdgePorts, Graph, GraphColumns, Port, PortSide};
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::protocol::{Edit, Request};
use serde_json::{json, Value};

/// A graph with containers, a cycle, a self-loop, parallel edges, weights, an unresolved edge (no target), an empty and a
/// non-ASCII label, and ports with their bindings.
fn json_graph() -> Value {
    json!({
        "nodes": [
            {"id": "pkg", "kind": "group", "label": "Paket", "parentId": null},
            {"id": "a", "kind": "fn", "label": "Ärger \u{1F600}", "parentId": "pkg"},
            {"id": "b", "kind": "fn", "label": "", "parentId": "pkg"},
            {"id": "c", "kind": "fn", "label": "c", "parentId": null}],
        "edges": [
            {"id": "ab", "kind": "calls", "source": "a", "target": "b"},
            {"id": "ba", "kind": "calls", "source": "b", "target": "a", "weight": 3},
            {"id": "ab2", "kind": "calls", "source": "a", "target": "b"},
            {"id": "cc", "kind": "calls", "source": "c", "target": "c"},
            {"id": "ac", "kind": "calls", "source": "a", "target": "c"},
            {"id": "open", "kind": "calls", "source": "c", "target": null}],
        "ports": [{"id": "p1", "nodeId": "a", "side": "right", "offset": 0.5},
                  {"id": "p2", "nodeId": "c", "side": "left", "offset": 0.25}],
        "edgePorts": [{"edgeId": "ac", "sourcePort": "p1", "targetPort": "p2"}]
    })
}

fn columns_graph() -> Graph {
    let ports = vec![
        Port {
            id: "p1".into(),
            node_id: "a".into(),
            side: PortSide::Right,
            offset: 0.5,
            row: None,
            forwards: Vec::new(),
        },
        Port {
            id: "p2".into(),
            node_id: "c".into(),
            side: PortSide::Left,
            offset: 0.25,
            row: None,
            forwards: Vec::new(),
        },
    ];
    let edge_ports = vec![EdgePorts {
        edge_id: "ac".into(),
        source_port: Some("p1".into()),
        target_port: Some("p2".into()),
        source_stands_for: Vec::new(),
        target_stands_for: Vec::new(),
    }];
    Graph::from_columns(
        GraphColumns {
            node_ids: &["pkg", "a", "b", "c"],
            node_kinds: &["group", "fn", "fn", "fn"],
            node_labels: &["Paket", "Ärger \u{1F600}", "", "c"],
            node_parents: &[None, Some("pkg"), Some("pkg"), None],
            edge_ids: &["ab", "ba", "ab2", "cc", "ac", "open"],
            edge_kinds: &["calls"; 6],
            edge_sources: &["a", "b", "a", "c", "a", "c"],
            edge_targets: &[Some("b"), Some("a"), Some("b"), Some("c"), Some("c"), None],
            edge_weights: &[None, Some(3), None, None, None, None],
        },
        ports,
        edge_ports,
    )
    .unwrap()
}

#[test]
fn columns_equal_the_json_graph() {
    let from_json: Graph = serde_json::from_value(json_graph()).unwrap();
    let from_columns = columns_graph();
    assert_eq!(
        serde_json::to_string(&from_columns).unwrap(),
        serde_json::to_string(&from_json).unwrap()
    );
}

#[test]
fn a_session_answers_the_same_from_columns() {
    let (mut a, mut b) = (EngineSession::new(), EngineSession::new());
    let text = a.run(&json!({"op": "import", "graph": json_graph(), "limit": 100}).to_string());
    let typed = b.handle(Request::Import {
        graph: Box::new(columns_graph()),
        limit: 100,
        options: None,
    });
    assert_eq!(typed.to_json(), text);
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    let on = Edit::resident(
        v["revision"].as_u64().unwrap(),
        v["layoutVersion"].as_u64().unwrap(),
    );
    let toggled = a.run(&json!({"op": "toggle", "nodeId": "pkg"}).to_string());
    let typed = b.handle(Request::Toggle {
        on,
        node_id: "pkg".into(),
    });
    assert_eq!(typed.to_json(), toggled);
}

#[test]
fn columns_of_different_lengths_are_refused() {
    let refused = Graph::from_columns(
        GraphColumns {
            node_ids: &["a", "b"],
            node_kinds: &["fn"],
            node_labels: &["a", "b"],
            node_parents: &[None, None],
            ..GraphColumns::default()
        },
        Vec::new(),
        Vec::new(),
    );
    let error = refused.unwrap_err();
    assert!(error.contains("node_kinds"), "{error}");
    // Weights may be left out altogether (an empty column), but not be short.
    let refused = Graph::from_columns(
        GraphColumns {
            edge_ids: &["e1", "e2"],
            edge_kinds: &["k", "k"],
            edge_sources: &["a", "a"],
            edge_targets: &[Some("a"), None],
            edge_weights: &[Some(2)],
            ..GraphColumns::default()
        },
        Vec::new(),
        Vec::new(),
    );
    assert!(refused.unwrap_err().contains("edge_weights"));
}
