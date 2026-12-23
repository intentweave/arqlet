//! Provisional (#722): `organicFallback: "scalableStress"` lays a fresh organic view out again with the scalable stress when the
//! repair used its whole scan budget, and says so.
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

/// 200 nodes, 40 edges (the seeded "advisor" input of `benchmarks/results/organic-comparison-722-20261216/gen.mjs`): the
/// default stress leaves 30 geometry issues after the repair spent its budget.
fn advisor() -> Value {
    serde_json::from_str(include_str!(
        "../../../examples/fixtures/organic-advisor-200.json"
    ))
    .unwrap()
}

fn import(graph: &Value, options: Value) -> Snapshot {
    let limit = graph["nodes"].as_array().unwrap().len();
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": limit, "scene": false, "options": options})
            .to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

const SAYS: &str = "organicFallback: the repair used its whole budget";

fn says(s: &Snapshot) -> bool {
    s.layout_diagnostics.iter().any(|d| d.starts_with(SAYS))
}

#[test]
fn the_option_is_none_by_default_and_written_only_when_set() {
    let defaults = serde_json::to_value(arqlet_model::LayoutOptions::default()).unwrap();
    assert!(defaults.get("organicFallback").is_none());
    let set: arqlet_model::LayoutOptions =
        serde_json::from_value(json!({"organicFallback": "scalableStress"})).unwrap();
    assert_eq!(
        serde_json::to_value(set).unwrap()["organicFallback"],
        "scalableStress"
    );
}

#[test]
fn an_exhausted_repair_falls_back_to_the_scalable_stress_and_the_answer_says_so() {
    let graph = advisor();
    let default = import(&graph, json!({}));
    // Without the option the drawing keeps what the repair could not resolve.
    assert!(!default.geometry_issues.is_empty());
    assert!(!says(&default));
    let fallback = import(&graph, json!({"organicFallback": "scalableStress"}));
    assert!(says(&fallback), "{:?}", fallback.layout_diagnostics);
    assert!(fallback.options.scalable_stress);
    assert!(fallback.geometry_issues.is_empty());
    assert!(fallback.routing_issues.is_empty());
    // It is the drawing the scalable stress gives for the same request (the oracle: the request with that option set).
    let scalable = import(&graph, json!({"scalableStress": true}));
    assert_eq!(fallback.boxes, scalable.boxes);
    let (a, b) = (
        arqlet_layout::published_metrics(&default).unwrap(),
        arqlet_layout::published_metrics(&fallback).unwrap(),
    );
    assert_eq!(b.line_node_hits, 0);
    assert!(b.line_node_hits < a.line_node_hits, "{a:?} {b:?}");
    // Every edge is there, in its logical direction.
    assert_eq!(
        fallback.graph.edges.len(),
        graph["edges"].as_array().unwrap().len()
    );
    for edge in graph["edges"].as_array().unwrap() {
        let drawn = fallback
            .graph
            .edges
            .iter()
            .find(|e| e.id == edge["id"].as_str().unwrap())
            .unwrap();
        assert_eq!(drawn.source, edge["source"].as_str().unwrap());
        assert_eq!(drawn.target.as_deref(), edge["target"].as_str());
    }
}

#[test]
fn a_repair_within_its_budget_is_not_replaced() {
    // A small organic view: the repair resolves what it finds, so the answer is the one without the option.
    let graph = json!({"defaultStrategy": "organic", "nodes": [
        {"id": "a", "kind": "node", "label": "A"}, {"id": "b", "kind": "node", "label": "B"},
        {"id": "c", "kind": "node", "label": "C"}, {"id": "d", "kind": "node", "label": "D"}],
        "edges": [{"id": "ab", "kind": "link", "source": "a", "target": "b"},
                  {"id": "bc", "kind": "link", "source": "b", "target": "c"},
                  {"id": "cd", "kind": "link", "source": "c", "target": "d"},
                  {"id": "da", "kind": "link", "source": "d", "target": "a"}]});
    let plain = import(&graph, json!({}));
    let with = import(&graph, json!({"organicFallback": "scalableStress"}));
    assert!(!says(&with));
    assert!(!with.options.scalable_stress);
    assert_eq!(plain.boxes, with.boxes);
    assert_eq!(plain.routes.len(), with.routes.len());
}

/// The advisor input inside a container `box`, with a node `side` outside it that has an edge into the container. `root` is the
/// strategy of the view: `organic` (every area organic) or `none` (layered root, organic container: a mixed view).
fn boxed(root: &str) -> Value {
    let g = advisor();
    let mut nodes = vec![
        json!({"id": "box", "kind": "group", "label": "Box"}),
        json!({"id": "side", "kind": "node", "label": "Side"}),
    ];
    for n in g["nodes"].as_array().unwrap() {
        let mut n = n.clone();
        n["parentId"] = json!("box");
        nodes.push(n);
    }
    let mut edges = g["edges"].as_array().unwrap().clone();
    edges.push(json!({"id": "x0", "kind": "link", "source": "side", "target": "box"}));
    let mut graph =
        json!({"nodes": nodes, "edges": edges, "containerStrategies": {"box": "organic"}});
    if root == "organic" {
        graph["defaultStrategy"] = json!("organic");
    }
    graph
}

fn call(request: Value) -> Value {
    let r: Value = serde_json::from_str(&dispatch(&request.to_string())).unwrap();
    assert_eq!(r["ok"], true, "{r}");
    r
}

fn snapshot_of(r: &Value) -> Snapshot {
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

#[test]
fn a_mixed_view_does_not_fall_back_and_says_why() {
    // A layered root with an organic container whose repair uses the whole budget: the scalable stress would also stop the
    // whole-drawing re-routing of the layered areas, so the answer is the one without the option, plus the reason.
    let graph = boxed("none");
    let plain = import(&graph, json!({}));
    let with = import(&graph, json!({"organicFallback": "scalableStress"}));
    assert!(!with.options.scalable_stress);
    assert!(!with
        .layout_diagnostics
        .iter()
        .any(|d| d.contains("was made again")));
    assert!(
        with.layout_diagnostics.iter().any(|d| d
            .starts_with("organicFallback: the repair used its whole budget; no fallback:")
            && d.contains("the root is not organic")),
        "{:?}",
        with.layout_diagnostics
    );
    assert_eq!(plain.boxes, with.boxes);
    assert_eq!(plain.routes.len(), with.routes.len());
    assert_eq!(
        serde_json::to_value(&with.options).unwrap()["organicFallback"],
        "scalableStress"
    );
}

#[test]
fn continuations_of_a_fallback_keep_the_scalable_stress_and_do_not_run_it_again() {
    let graph = boxed("organic");
    let first = call(
        json!({"op": "import", "graph": graph, "limit": 300, "scene": false,
        "options": {"organicFallback": "scalableStress", "alignPorts": false, "spreadPorts": false,
        "separateTracks": false, "keepPortsOffCorners": false}}),
    );
    let s = snapshot_of(&first);
    assert!(says(&s) && s.options.scalable_stress);
    let stays = |name: &str, r: &Value| {
        let t = snapshot_of(r);
        assert!(t.options.scalable_stress, "{name}");
        assert_eq!(
            serde_json::to_value(&t.options).unwrap()["organicFallback"],
            "scalableStress",
            "{name}"
        );
        assert!(
            !t.layout_diagnostics
                .iter()
                .any(|d| d.contains("was made again")),
            "{name}: {:?}",
            t.layout_diagnostics
        );
        t
    };
    let with = |mut request: Value| {
        request["snapshot"] = first["snapshot"].clone();
        request["expectedRevision"] = json!(s.revision);
        request["expectedLayoutVersion"] = json!(s.layout_version);
        request
    };
    let patch = json!({"nodes": [{"id": "z", "kind": "node", "label": "Z", "parentId": "box"}],
        "edges": [{"id": "ez", "kind": "link", "source": "z", "target": "q0"}]});
    let patched = call(with(json!({"op": "patch", "patch": patch, "scene": false})));
    assert!(stays("patch", &patched).boxes.contains_key("z"));
    let carried = call(with(json!({"op": "patch", "patch": patch, "scene": false,
        "options": {"continueLocalPatch": true}})));
    stays("carry", &carried);
    stays(
        "toggle",
        &call(with(
            json!({"op": "toggle", "nodeId": "box", "scene": false}),
        )),
    );
    stays("refine", &call(with(json!({"op": "refine", "threads": 1}))));
}
