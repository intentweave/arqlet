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

/// A connected sparse area of 150 children: a ring with a chord every ten places (1.1 links per child, one component).
fn sparse_ring() -> Value {
    let ns: Vec<Value> = (0..150)
        .map(|i| json!({"id": format!("q{i}"), "kind": "entity", "label": format!("Q{i}")}))
        .collect();
    let mut es: Vec<Value> = (0..150)
        .map(|i| json!({"id": format!("r{i}"), "kind": "link", "source": format!("q{i}"), "target": format!("q{}", (i + 1) % 150)}))
        .collect();
    for i in (0..150).step_by(10) {
        es.push(json!({"id": format!("x{i}"), "kind": "link", "source": format!("q{i}"), "target": format!("q{}", (i + 40) % 150)}));
    }
    json!({"nodes": ns, "edges": es, "defaultStrategy": "organic"})
}

#[test]
fn a_sparse_connected_area_keeps_the_default_drawing() {
    let graph = sparse_ring();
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
fn a_sparse_area_in_many_components_is_placed_constructively() {
    // The advisor fixture: 200 children, 161 components. The default leaves geometry issues and line-node hits.
    let graph = advisor();
    let default = import(&graph, json!({}), 1);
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
    let (a, d) = (
        arqlet_layout::published_metrics(&auto).unwrap(),
        arqlet_layout::published_metrics(&default).unwrap(),
    );
    assert_eq!(a.line_node_hits, 0);
    assert!(a.line_node_hits <= d.line_node_hits);
    // Area per node box not worse than the default's by more than 25 % (measured: 2.4 against 2.8).
    assert!(area_per_box(&auto) <= 1.25 * area_per_box(&default));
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

/// Many small components: `chains` chains of `len` nodes, then `singles` isolated nodes, and a few parallel links, loops and
/// a reversed link (ADR 0056, component packing).
fn components(chains: usize, len: usize, singles: usize) -> Value {
    let mut ns = Vec::new();
    let mut es = Vec::new();
    for c in 0..chains {
        for k in 0..len {
            ns.push(
                json!({"id": format!("c{c}-{k}"), "kind": "entity", "label": format!("C{c} {k}")}),
            );
            if k > 0 {
                es.push(json!({"id": format!("e{c}-{k}"), "kind": "link", "source": format!("c{c}-{k}"), "target": format!("c{c}-{}", k - 1)}));
            }
        }
        if c % 7 == 0 {
            es.push(json!({"id": format!("p{c}"), "kind": "link", "source": format!("c{c}-1"), "target": format!("c{c}-0")}));
            es.push(json!({"id": format!("l{c}"), "kind": "link", "source": format!("c{c}-0"), "target": format!("c{c}-0")}));
        }
    }
    for s in 0..singles {
        ns.push(json!({"id": format!("s{s}"), "kind": "entity", "label": format!("S{s}")}));
    }
    json!({"nodes": ns, "edges": es, "defaultStrategy": "organic"})
}

/// Bounding box of the boxes over the sum of the box areas: the area per node box (the records' column, up to the mean box).
fn area_per_box(s: &Snapshot) -> f64 {
    let b: Vec<_> = s.boxes.values().collect();
    let (x0, y0) = b
        .iter()
        .fold((f64::MAX, f64::MAX), |a, r| (a.0.min(r.x), a.1.min(r.y)));
    let (x1, y1) = b.iter().fold((f64::MIN, f64::MIN), |a, r| {
        (a.0.max(r.x + r.width), a.1.max(r.y + r.height))
    });
    (x1 - x0) * (y1 - y0) / b.iter().map(|r| r.width * r.height).sum::<f64>()
}

#[test]
fn many_components_are_packed_without_overlaps_and_with_complete_routes() {
    let graph = components(40, 3, 30);
    let n = graph["nodes"].as_array().unwrap().len();
    let snap = import(&graph, json!({"organicMethod": "constructive"}), 1);
    assert_eq!(snap.boxes.len(), n);
    assert!(
        snap.geometry_issues.is_empty(),
        "{:?}",
        snap.geometry_issues
    );
    let m = arqlet_layout::published_metrics(&snap).unwrap();
    assert_eq!(m.line_node_hits, 0);
    // Every edge has a route that runs from its source to its target (logical direction kept, also for the reversed link).
    for e in &snap.graph.edges {
        let r = snap
            .routes
            .iter()
            .find(|r| r.id == e.id)
            .unwrap_or_else(|| panic!("no route for {}", e.id));
        let near = |p: &arqlet_model::Point, id: &str| {
            let b = &snap.boxes[id];
            p.x >= b.x - 2.
                && p.x <= b.x + b.width + 2.
                && p.y >= b.y - 2.
                && p.y <= b.y + b.height + 2.
        };
        let target = e.target.as_deref().unwrap();
        if e.source != target {
            assert!(
                near(r.points.first().unwrap(), &e.source),
                "{} starts away from its source",
                e.id
            );
            assert!(
                near(r.points.last().unwrap(), target),
                "{} ends away from its target",
                e.id
            );
        }
    }
    // The component rectangles are packed: the area is bounded (the unpacked placement took 17 to 24 times on such inputs).
    let a = area_per_box(&snap);
    assert!(a <= AREA_BOUND, "area per node box {a}");
}

/// The bound stated for a multi-component input: the area per node box of a packed placement (the default: about 3).
const AREA_BOUND: f64 = 4.0;

#[test]
fn many_components_give_the_same_answer_for_any_thread_count() {
    let graph = components(40, 3, 30);
    let one = import(&graph, json!({"organicMethod": "constructive"}), 1);
    let four = import(&graph, json!({"organicMethod": "constructive"}), 4);
    assert_eq!(one.boxes, four.boxes);
    assert_eq!(
        serde_json::to_string(&one.routes).unwrap(),
        serde_json::to_string(&four.routes).unwrap()
    );
}
