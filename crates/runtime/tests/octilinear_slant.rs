//! Provisional (#1088): in an `octilinear` drawing every segment of a route is horizontal, vertical or at 45 degrees.
//! Requests through `dispatch`, answers measured by `slantedSegments` of the shared metrics: the demo's metro map (the
//! doctoral lineages of `apps/demo/data/wikidata-physicists.json`, imported as `apps/demo/explorer-model.js` does) and stars of
//! hubs with leaves.
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn lineages() -> Value {
    let path = format!(
        "{}/../../apps/demo/data/wikidata-physicists.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut graph: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let edges: Vec<Value> = graph["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "doctoral advisor")
        .cloned()
        .collect();
    let linked: std::collections::BTreeSet<String> = edges
        .iter()
        .flat_map(|e| [&e["source"], &e["target"]])
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    let nodes: Vec<Value> = graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| linked.contains(n["id"].as_str().unwrap()))
        .cloned()
        .collect();
    graph["nodes"] = json!(nodes);
    graph["edges"] = json!(edges);
    graph["defaultStrategy"] = json!("octilinear");
    graph["defaultRouting"] = json!("straight");
    graph
}

fn stars(components: usize, leaves: usize) -> Value {
    let mut nodes = vec![];
    let mut edges = vec![];
    for c in 0..components {
        nodes.push(json!({"id": format!("h{c}"), "kind": "k", "label": "hub"}));
        for l in 0..leaves {
            nodes.push(json!({"id": format!("n{c}_{l}"), "kind": "k", "label": "leaf"}));
            edges.push(json!({"id": format!("e{c}_{l}"), "kind": "line", "source": format!("h{c}"), "target": format!("n{c}_{l}")}));
        }
    }
    json!({"nodes": nodes, "edges": edges, "defaultDirection": "auto", "defaultStrategy": "octilinear"})
}

fn import(graph: &Value, options: Value) -> Snapshot {
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": 1000, "options": options}).to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

fn slanted(graph: &Value, options: Value) -> usize {
    let s = import(graph, options);
    let m = arqlet_layout::published_metrics(&s).unwrap();
    assert_eq!(m.line_node_hits, 0);
    m.slanted_segments
}

#[test]
fn the_metro_map_has_no_slanted_segment() {
    let options = json!({"busStyle": "lines", "octilinearRefine": true});
    assert_eq!(slanted(&lineages(), options), 0);
}

#[test]
fn stars_have_no_slanted_segment() {
    for refine in [false, true] {
        assert_eq!(
            slanted(&stars(9, 4), json!({"octilinearRefine": refine})),
            0,
            "refine {refine}"
        );
    }
}

#[test]
fn a_layered_drawing_does_not_count() {
    let mut g = stars(3, 5);
    g["defaultStrategy"] = json!("none");
    assert_eq!(slanted(&g, json!({})), 0);
}
