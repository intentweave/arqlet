//! Provisional (#722): `organicRepair: false` draws the organic placement as it is, straight lines over nodes included; the
//! conflicts that remain are reported, not resolved.
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

/// A dense organic area: a ring, and three chords from every node (deterministic).
fn dense(n: usize) -> Value {
    let nodes: Vec<_> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": "node", "label": format!("n{i}")}))
        .collect();
    let mut edges: Vec<_> = (0..n)
        .map(|i| json!({"id": format!("r{i}"), "kind": "link", "source": format!("n{i}"), "target": format!("n{}", (i + 1) % n)}))
        .collect();
    for i in 0..n {
        for (k, step) in [7usize, 13, 29].into_iter().enumerate() {
            edges.push(json!({"id": format!("c{i}-{k}"), "kind": "link", "source": format!("n{i}"), "target": format!("n{}", (i * step + 3) % n)}));
        }
    }
    edges.retain(|e| e["source"] != e["target"]);
    json!({"defaultStrategy": "organic", "defaultRouting": "straight", "nodes": nodes, "edges": edges})
}

fn import(graph: &Value, options: Value) -> (Snapshot, Value) {
    let limit = graph["nodes"].as_array().unwrap().len();
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": limit, "scene": false, "options": options})
            .to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    (serde_json::from_value(r["snapshot"].clone()).unwrap(), r)
}

fn straight_lines(extra: Value) -> Value {
    let mut options =
        json!({"scalableStress": true, "edgeRouting": "straight", "straightDetours": false});
    options
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    options
}

#[test]
fn the_option_is_on_by_default_and_written_only_when_off() {
    assert!(arqlet_model::LayoutOptions::default().organic_repair);
    let defaults = serde_json::to_value(arqlet_model::LayoutOptions::default()).unwrap();
    assert!(defaults.get("organicRepair").is_none());
    let off: arqlet_model::LayoutOptions =
        serde_json::from_value(json!({"organicRepair": false})).unwrap();
    assert!(!off.organic_repair);
    assert_eq!(serde_json::to_value(off).unwrap()["organicRepair"], false);
}

#[test]
fn turned_on_the_answer_is_byte_identical_to_the_one_without_the_key() {
    let graph = dense(40);
    let (_, plain) = import(&graph, straight_lines(json!({})));
    let (_, explicit) = import(&graph, straight_lines(json!({"organicRepair": true})));
    assert_eq!(plain.to_string(), explicit.to_string());
}

#[test]
fn off_places_without_repair_and_counts_the_lines_over_nodes() {
    let graph = dense(90);
    let (repaired, _) = import(&graph, straight_lines(json!({})));
    let (placed, _) = import(&graph, straight_lines(json!({"organicRepair": false})));
    assert!(!placed.options.organic_repair);
    // The repair moved boxes; the option leaves them where the placement put them.
    assert_ne!(repaired.boxes, placed.boxes);
    // No node overlaps another (the scalable stress separates the boxes itself).
    let off = arqlet_layout::published_metrics(&placed).unwrap();
    assert_eq!(off.sibling_overlaps + off.cross_branch_overlaps, 0);
    // The lines over nodes stand, and are counted: in the metrics and as geometry issues of the answer.
    assert!(off.line_node_hits > 0, "{off:?}");
    let through = |s: &Snapshot| {
        s.geometry_issues
            .iter()
            .filter(|i| i.kind == "straight-through-node")
            .count()
    };
    assert!(through(&placed) > 0);
    // Every edge is drawn in its logical direction: its line starts at the source and ends at the target.
    let near = |p: &arqlet_model::Point, id: &str| {
        let r = &placed.boxes[id];
        p.x >= r.x - 1e-6
            && p.x <= r.x + r.width + 1e-6
            && p.y >= r.y - 1e-6
            && p.y <= r.y + r.height + 1e-6
    };
    for edge in &placed.graph.edges {
        let route = placed
            .routes
            .iter()
            .find(|r| r.id == edge.id)
            .unwrap_or_else(|| panic!("no route for {}", edge.id));
        assert!(
            near(route.points.first().unwrap(), &edge.source),
            "{}",
            edge.id
        );
        assert!(
            near(route.points.last().unwrap(), edge.target.as_ref().unwrap()),
            "{}",
            edge.id
        );
    }
}
