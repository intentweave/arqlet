//! Provisional (ADR 0056): `organicMethod: "auto"` places a dense fresh organic area constructively and leaves a sparse one
//! to the stress, unchanged, and the answer says which ran.
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

/// A dense organic view from a fixed generator: `nodes` nodes, `edges` links to a node 1 to 12 places on.
fn dense(nodes: usize, edges: usize) -> Value {
    let mut s: u64 = 722;
    let mut next = |n: usize| {
        s = (s * 1103515245 + 12345) % 2147483648;
        ((s * n as u64) / 2147483648) as usize
    };
    let ns: Vec<Value> = (0..nodes)
        .map(|i| json!({"id": format!("q{i}"), "kind": "entity", "label": format!("Q{i}")}))
        .collect();
    let es: Vec<Value> = (0..edges)
        .map(|i| {
            let a = next(nodes);
            let b = (a + 1 + next(12)) % nodes;
            json!({"id": format!("r{i}"), "kind": "link", "source": format!("q{a}"), "target": format!("q{b}")})
        })
        .collect();
    json!({"nodes": ns, "edges": es, "defaultStrategy": "organic"})
}

/// Two containers of `nodes` dense children each (and `edges` links inside each), side by side in an organic root.
fn nested(nodes: usize, edges: usize) -> Value {
    let mut ns = vec![
        json!({"id": "left", "kind": "group", "label": "Left"}),
        json!({"id": "right", "kind": "group", "label": "Right"}),
    ];
    let mut es = Vec::new();
    for (k, side) in ["left", "right"].into_iter().enumerate() {
        let inner = dense(nodes, edges);
        for n in inner["nodes"].as_array().unwrap() {
            let mut n = n.clone();
            n["id"] = json!(format!("{side}-{}", n["id"].as_str().unwrap()));
            n["parentId"] = json!(side);
            ns.push(n);
        }
        for e in inner["edges"].as_array().unwrap() {
            es.push(
                json!({"id": format!("{side}-{}", e["id"].as_str().unwrap()), "kind": "link",
                "source": format!("{side}-{}", e["source"].as_str().unwrap()),
                "target": format!("{side}-{}", e["target"].as_str().unwrap())}),
            );
        }
        let _ = k;
    }
    json!({"nodes": ns, "edges": es, "defaultStrategy": "organic"})
}

fn advisor() -> Value {
    serde_json::from_str(include_str!(
        "../../../examples/fixtures/organic-advisor-200.json"
    ))
    .unwrap()
}

fn import(graph: &Value, options: Value, threads: usize) -> Snapshot {
    let limit = graph["nodes"].as_array().unwrap().len();
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": limit, "scene": false, "options": options, "threads": threads})
            .to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

fn says(s: &Snapshot) -> Vec<&String> {
    s.layout_diagnostics
        .iter()
        .filter(|d| d.starts_with("organicMethod auto (final attempt):"))
        .collect()
}

#[test]
fn auto_is_written_only_when_set() {
    let defaults = serde_json::to_value(arqlet_model::LayoutOptions::default()).unwrap();
    assert!(defaults.get("organicMethod").is_none());
    let set: arqlet_model::LayoutOptions =
        serde_json::from_value(json!({"organicMethod": "auto"})).unwrap();
    assert_eq!(serde_json::to_value(set).unwrap()["organicMethod"], "auto");
}

#[test]
fn a_dense_area_is_placed_constructively_and_the_answer_says_so() {
    let graph = dense(120, 300);
    let auto = import(&graph, json!({"organicMethod": "auto"}), 1);
    assert_eq!(
        says(&auto),
        ["organicMethod auto (final attempt): 1 organic areas placed constructively, 0 with the stress"]
    );
    let constructive = import(&graph, json!({"organicMethod": "constructive"}), 1);
    assert_eq!(auto.boxes, constructive.boxes);
    assert!(
        auto.geometry_issues.is_empty(),
        "{:?}",
        auto.geometry_issues
    );
    assert_eq!(
        arqlet_layout::published_metrics(&auto)
            .unwrap()
            .line_node_hits,
        0
    );
    assert_eq!(auto.graph.edges.len(), 300);
}

#[test]
fn a_sparse_area_keeps_the_default_drawing() {
    let graph = advisor();
    let default = import(&graph, json!({}), 1);
    let auto = import(&graph, json!({"organicMethod": "auto"}), 1);
    assert_eq!(
        says(&auto),
        ["organicMethod auto (final attempt): 0 organic areas placed constructively, 1 with the stress"]
    );
    assert_eq!(auto.boxes, default.boxes);
    assert_eq!(auto.geometry_issues.len(), default.geometry_issues.len());
    assert_eq!(
        serde_json::to_string(&auto.routes).unwrap(),
        serde_json::to_string(&default.routes).unwrap()
    );
    assert!(says(&default).is_empty());
}

#[test]
fn auto_is_identical_for_any_thread_count() {
    let graph = dense(120, 300);
    let one = import(&graph, json!({"organicMethod": "auto"}), 1);
    let four = import(&graph, json!({"organicMethod": "auto"}), 4);
    assert_eq!(one.boxes, four.boxes);
    assert_eq!(
        serde_json::to_string(&one.routes).unwrap(),
        serde_json::to_string(&four.routes).unwrap()
    );
}

#[test]
fn nested_containers_are_decided_area_by_area() {
    let graph = nested(110, 260);
    let auto = import(&graph, json!({"organicMethod": "auto"}), 1);
    assert_eq!(
        says(&auto),
        ["organicMethod auto (final attempt): 2 organic areas placed constructively, 1 with the stress"]
    );
    assert!(
        auto.geometry_issues.is_empty(),
        "{:?}",
        auto.geometry_issues
    );
}
