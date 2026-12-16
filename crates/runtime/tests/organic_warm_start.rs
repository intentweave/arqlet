//! Provisional (#723): `organicWarmStart` keeps the boxes of an organic drawing where they were when the drawing is continued
//! (a patch, a compacting filter), and places new nodes next to their neighbours. A fresh import is unchanged.
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

/// An organic area: a ring, and two chords from every node (deterministic).
fn ring(n: usize) -> Value {
    let nodes: Vec<_> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": "node", "label": format!("n{i}")}))
        .collect();
    let mut edges: Vec<_> = (0..n)
        .map(|i| json!({"id": format!("r{i}"), "kind": "ring", "source": format!("n{i}"), "target": format!("n{}", (i + 1) % n)}))
        .collect();
    for i in 0..n {
        for (k, step) in [7usize, 13].into_iter().enumerate() {
            edges.push(json!({"id": format!("c{i}-{k}"), "kind": "chord", "source": format!("n{i}"), "target": format!("n{}", (i * step + 3) % n)}));
        }
    }
    edges.retain(|e| e["source"] != e["target"]);
    json!({"defaultStrategy": "organic", "nodes": nodes, "edges": edges})
}

fn answer(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn import(graph: &Value, options: Value) -> Snapshot {
    let limit = graph["nodes"].as_array().unwrap().len();
    let r = answer(
        json!({"op": "import", "graph": graph, "limit": limit, "scene": false, "options": options}),
    );
    assert_eq!(r["ok"], true, "{r}");
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

fn edit(s: &Snapshot, body: Value) -> Result<Snapshot, String> {
    let mut request = json!({
        "snapshot": s, "expectedRevision": s.revision, "expectedLayoutVersion": s.layout_version, "scene": false
    });
    request
        .as_object_mut()
        .unwrap()
        .extend(body.as_object().unwrap().clone());
    let r = answer(request);
    if r["ok"] == true {
        Ok(serde_json::from_value(r["snapshot"].clone()).unwrap())
    } else {
        Err(r["error"].as_str().unwrap_or("").to_string())
    }
}

/// Two new nodes, each linked to an old one.
fn add_two() -> Value {
    json!({"op": "patch", "patch": {
    "nodes": [{"id": "new-a", "kind": "node", "label": "A"}, {"id": "new-b", "kind": "node", "label": "B"}],
    "edges": [
        {"id": "ea", "kind": "ring", "source": "n5", "target": "new-a"},
        {"id": "eb", "kind": "ring", "source": "new-b", "target": "n20"}
    ]}})
}

/// How many of the nodes both drawings have are within `tolerance` of their place.
fn kept(before: &Snapshot, after: &Snapshot, tolerance: f64) -> (usize, usize) {
    let mut share = (0, 0);
    for (id, a) in &before.boxes {
        if let Some(b) = after.boxes.get(id) {
            share.1 += 1;
            if (a.x - b.x).hypot(a.y - b.y) <= tolerance {
                share.0 += 1;
            }
        }
    }
    share
}

#[test]
fn the_option_is_off_by_default_and_written_only_when_on() {
    assert!(!arqlet_model::LayoutOptions::default().organic_warm_start);
    let defaults = serde_json::to_value(arqlet_model::LayoutOptions::default()).unwrap();
    assert!(defaults.get("organicWarmStart").is_none());
    let on: arqlet_model::LayoutOptions =
        serde_json::from_value(json!({"organicWarmStart": true})).unwrap();
    assert_eq!(serde_json::to_value(on).unwrap()["organicWarmStart"], true);
}

#[test]
fn a_fresh_import_is_the_same_with_the_option() {
    let graph = ring(60);
    let plain = import(&graph, json!({}));
    let warm = import(&graph, json!({"organicWarmStart": true}));
    assert_eq!(plain.boxes, warm.boxes);
    assert_eq!(
        serde_json::to_string(&plain.routes).unwrap(),
        serde_json::to_string(&warm.routes).unwrap()
    );
}

#[test]
fn new_nodes_arrive_and_the_others_stay() {
    let graph = ring(60);
    let plain = import(&graph, json!({}));
    let warm = import(&graph, json!({"organicWarmStart": true}));
    let after_plain = edit(&plain, add_two()).unwrap();
    let after_warm = edit(&warm, add_two()).unwrap();
    // Without the option the drawing is seeded again: almost nothing stays.
    let (k, n) = kept(&plain, &after_plain, 1.);
    assert!(k * 10 < n, "{k} of {n} stayed without the option");
    // With it, the share of boxes within 1 unit is at least 90 % (the repair may move a few to resolve a conflict).
    let (k, n) = kept(&warm, &after_warm, 1.);
    assert_eq!(n, 60);
    assert!(k * 10 >= n * 9, "{k} of {n} stayed");
    // The new nodes stand near the boxes of their neighbours (within three node spacings of the centre).
    for (new, old) in [("new-a", "n5"), ("new-b", "n20")] {
        let (a, b) = (&after_warm.boxes[new], &after_warm.boxes[old]);
        let distance = ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt();
        assert!(
            distance < 3. * (a.width + a.height),
            "{new} is {distance} from {old}"
        );
    }
    // A valid drawing: no overlaps, every edge drawn.
    let metrics = arqlet_layout::published_metrics(&after_warm).unwrap();
    assert_eq!(metrics.sibling_overlaps + metrics.cross_branch_overlaps, 0);
    assert_eq!(after_warm.routes.len(), after_warm.graph.edges.len());
    assert!(after_warm.options.organic_warm_start);
}

#[test]
fn removed_nodes_leave_the_others_in_place() {
    let warm = import(&ring(60), json!({"organicWarmStart": true}));
    let after = edit(
        &warm,
        json!({"op": "patch", "patch": {"removeNodes": ["n3", "n30", "n41"]}}),
    )
    .unwrap();
    let (k, n) = kept(&warm, &after, 1.);
    assert_eq!(n, 57);
    assert!(k * 10 >= 57 * 9, "{k} of 57 stayed");
}

#[test]
fn a_compacting_filter_keeps_the_boxes() {
    let warm = import(&ring(60), json!({"organicWarmStart": true}));
    let after = edit(
        &warm,
        json!({"op": "filter", "hide": {"edgeKinds": ["chord"], "compact": true}}),
    )
    .unwrap();
    let (k, n) = kept(&warm, &after, 1.);
    assert!(k * 10 >= n * 9, "{k} of {n} stayed");
}

#[test]
fn the_same_request_gives_the_same_answer() {
    let warm = import(&ring(60), json!({"organicWarmStart": true}));
    let one = edit(&warm, add_two()).unwrap();
    let two = edit(&warm, add_two()).unwrap();
    assert_eq!(
        serde_json::to_string(&one).unwrap(),
        serde_json::to_string(&two).unwrap()
    );
}

#[test]
fn a_refinement_after_the_edit_is_the_same_for_any_thread_count() {
    let warm = import(&ring(40), json!({"organicWarmStart": true}));
    let after = edit(&warm, add_two()).unwrap();
    let refined = |threads: u64| {
        let mut request = json!({
            "op": "refine", "snapshot": after, "expectedRevision": after.revision,
            "expectedLayoutVersion": after.layout_version, "workBudget": 200, "threads": threads, "scene": false
        });
        request["snapshot"] = serde_json::to_value(&after).unwrap();
        let r = answer(request);
        r["snapshot"]["boxes"].to_string() + &r["snapshot"]["routes"].to_string()
    };
    assert_eq!(refined(1), refined(4));
}

#[test]
fn a_stale_edit_is_refused() {
    let warm = import(&ring(30), json!({"organicWarmStart": true}));
    let mut request = add_two();
    let map = request.as_object_mut().unwrap();
    map.insert("snapshot".into(), serde_json::to_value(&warm).unwrap());
    map.insert("expectedRevision".into(), json!(warm.revision + 1));
    map.insert("expectedLayoutVersion".into(), json!(warm.layout_version));
    let r = answer(request);
    assert_eq!(r["ok"], false, "{r}");
}
