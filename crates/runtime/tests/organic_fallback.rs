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
