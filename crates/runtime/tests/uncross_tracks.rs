//! Provisional (#1022): the option `uncrossTracks`. Requests and answers through `dispatch`. Two routes that share an end node
//! and cross in the channel (the track order along their route) are drawn again with their tracks exchanged: fewer crossings,
//! the same bends, no line through a node and no shared line. Off, the default drawing is unchanged and no option is written.
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn import(graph: &Value, options: Value) -> Snapshot {
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": 100, "options": options}).to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

/// Four ranks of four nodes (`rank-place`) and the edges between them: a layered graph in which two edges at one node cross
/// in the channel with the default tracks.
fn layered() -> Value {
    let edges = [
        ("0-0", "1-1"),
        ("0-0", "1-3"),
        ("0-1", "1-0"),
        ("0-1", "1-2"),
        ("0-2", "1-0"),
        ("0-2", "1-2"),
        ("0-3", "1-1"),
        ("1-0", "2-2"),
        ("1-0", "2-3"),
        ("1-1", "2-0"),
        ("1-1", "2-2"),
        ("1-2", "2-1"),
        ("1-3", "2-3"),
        ("2-0", "3-3"),
        ("2-1", "3-1"),
        ("2-2", "3-0"),
        ("2-2", "3-1"),
        ("2-2", "3-2"),
        ("2-3", "3-0"),
        ("2-3", "3-1"),
        ("0-0", "2-2"),
        ("0-2", "2-1"),
        ("1-3", "3-0"),
    ];
    let nodes: Vec<Value> = (0..4)
        .flat_map(|r| (0..4).map(move |p| json!({"id": format!("n{r}-{p}"), "kind": "n", "label": format!("n{r}-{p}"), "parentId": null})))
        .collect();
    let edges: Vec<Value> = edges
        .iter()
        .enumerate()
        .map(|(i, (a, b))| json!({"id": format!("e{i}"), "kind": "k", "source": format!("n{a}"), "target": format!("n{b}")}))
        .collect();
    json!({"nodes": nodes, "edges": edges, "defaultDirection": "tb"})
}

#[test]
fn exchanged_tracks_remove_crossings_and_nothing_else_gets_worse() {
    let graph = layered();
    let off = import(&graph, json!({"uncrossTracks": false}));
    let on = import(&graph, json!({}));
    let (a, b) = (
        arqlet_layout::published_metrics(&off).unwrap(),
        arqlet_layout::published_metrics(&on).unwrap(),
    );
    assert!(
        b.crossings + b.shared_endpoint_crossings < a.crossings + a.shared_endpoint_crossings,
        "crossings {} -> {}",
        a.crossings + a.shared_endpoint_crossings,
        b.crossings + b.shared_endpoint_crossings
    );
    assert_eq!(b.bends, a.bends);
    assert!(b.line_node_hits <= a.line_node_hits);
    assert!(b.shared_line_pairs <= a.shared_line_pairs);
    assert!(b.hug_pairs <= a.hug_pairs);
    assert_eq!(on.geometry_issues.len(), off.geometry_issues.len());
    // Every edge is still drawn from its source to its target.
    for e in &on.graph.edges {
        let route = on.routes.iter().find(|r| r.id == e.id).unwrap();
        let (first, last) = (route.points.first().unwrap(), route.points.last().unwrap());
        let off_route = off.routes.iter().find(|r| r.id == e.id).unwrap();
        assert_eq!(
            (first, last),
            (
                off_route.points.first().unwrap(),
                off_route.points.last().unwrap()
            )
        );
    }
}

#[test]
fn the_result_is_the_same_for_any_thread_count() {
    let graph = layered();
    let run = |threads: u64| {
        let r: Value = serde_json::from_str(&dispatch(
            &json!({"op": "import", "graph": graph, "limit": 100, "threads": threads, "options": {}}).to_string(),
        ))
        .unwrap();
        r["snapshot"]["routes"].clone()
    };
    assert_eq!(run(1), run(4));
}

#[test]
fn on_is_the_default_and_off_is_written() {
    let graph = layered();
    let s = import(&graph, json!({}));
    assert!(s.options.uncross_tracks);
    assert!(!serde_json::to_string(&s.options)
        .unwrap()
        .contains("uncrossTracks"));
    let s = import(&graph, json!({"uncrossTracks": false}));
    assert!(!s.options.uncross_tracks);
    assert!(serde_json::to_string(&s.options)
        .unwrap()
        .contains("\"uncrossTracks\":false"));
    // A snapshot's options without the field mean on.
    let options: arqlet_model::LayoutOptions = serde_json::from_str("{}").unwrap();
    assert!(options.uncross_tracks);
}
