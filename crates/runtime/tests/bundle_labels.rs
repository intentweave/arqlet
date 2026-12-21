//! One label per bundle of parallel edges, and labels switched on without moving the drawing (#1040, provisional). Requests go
//! through `dispatch`, as a host sends them.
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

/// Parallel edges a->b (three of one kind, one of another), the opposite b->a, a cycle through c, a self-loop pair on d.
fn graph() -> Value {
    let node = |id: &str| json!({"id": id, "kind": "k", "label": id});
    let edge = |id: &str, kind: &str, s: &str, t: &str| json!({"id": id, "kind": kind, "source": s, "target": t});
    let nodes: Vec<Value> = ["a", "b", "c", "d"].into_iter().map(node).collect();
    json!({"nodes": nodes, "edges": [
        edge("ab1", "calls", "a", "b"), edge("ab2", "calls", "a", "b"), edge("ab3", "calls", "a", "b"),
        edge("abx", "reads", "a", "b"), edge("ba", "calls", "b", "a"),
        edge("bc", "calls", "b", "c"), edge("ca", "calls", "c", "a"),
        edge("d1", "calls", "d", "d"), edge("d2", "calls", "d", "d"),
    ]})
}

fn labels() -> Value {
    let mut m = serde_json::Map::new();
    for id in ["ab1", "ab2", "ab3", "abx", "ba", "bc", "ca", "d1", "d2"] {
        m.insert(id.into(), json!({"text": id, "width": 30, "height": 14}));
    }
    Value::Object(m)
}

fn import(options: Value) -> Value {
    let answer = call(json!({"op": "import", "graph": graph(), "limit": 100, "options": options}));
    assert_eq!(answer["ok"], true, "{answer}");
    answer["snapshot"].clone()
}

fn scene(snapshot: &Value) -> Value {
    let answer = call(json!({"op": "scene", "snapshot": snapshot}));
    assert_eq!(answer["ok"], true, "{answer}");
    answer["scene"].clone()
}

fn rect(v: &Value) -> [f64; 4] {
    let n = |k: &str| v[k].as_f64().unwrap();
    [n("x"), n("y"), n("width"), n("height")]
}

fn apart(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] >= b[0] + b[2] || b[0] >= a[0] + a[2] || a[1] >= b[1] + b[3] || b[1] >= a[1] + a[3]
}

/// No label over a box or another label; every route clear of nodes.
fn assert_clean(scene: &Value) {
    let labels: Vec<[f64; 4]> = scene["labels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| rect(&l["bounds"]))
        .collect();
    for (i, l) in labels.iter().enumerate() {
        for n in scene["nodes"].as_array().unwrap() {
            assert!(apart(*l, rect(&n["bounds"])), "label {i} over {}", n["id"]);
        }
        for o in &labels[i + 1..] {
            assert!(apart(*l, *o), "labels overlap");
        }
    }
    assert!(scene.get("conflicts").is_none(), "{}", scene["conflicts"]);
}

fn ids_of(scene: &Value) -> BTreeMap<String, Vec<String>> {
    scene["labels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            let edges = l["edges"]
                .as_array()
                .map(|a| a.iter().map(|e| e.as_str().unwrap().to_string()).collect())
                .unwrap_or_default();
            (l["id"].as_str().unwrap().to_string(), edges)
        })
        .collect()
}

#[test]
fn default_has_one_label_per_edge_and_no_new_key() {
    let snapshot = import(json!({"edgeLabels": labels()}));
    assert!(!snapshot.to_string().contains("bundleLabels"));
    let scene = scene(&snapshot);
    let found = ids_of(&scene);
    assert_eq!(found.len(), 9, "{found:?}");
    assert!(scene["labels"]
        .as_array()
        .unwrap()
        .iter()
        .all(|l| l.get("edges").is_none()));
    assert_clean(&scene);
}

#[test]
fn one_label_per_bundle_names_its_edges() {
    for threads in [1, 4] {
        let snapshot =
            import(json!({"edgeLabels": labels(), "bundleLabels": true, "threads": threads}));
        let scene = scene(&snapshot);
        let found = ids_of(&scene);
        // a->b calls (3), a->b reads, b->a, bc, ca, and the self-loops of d (2): six labels for nine edges.
        let expected: BTreeMap<String, Vec<String>> = [
            ("ab1", vec!["ab1", "ab2", "ab3"]),
            ("abx", vec![]),
            ("ba", vec![]),
            ("bc", vec![]),
            ("ca", vec![]),
            ("d1", vec!["d1", "d2"]),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.into_iter().map(String::from).collect()))
        .collect();
        assert_eq!(found, expected, "threads {threads}");
        assert!(scene.get("labelsOmitted").is_none(), "{scene}");
        assert_clean(&scene);
    }
}

#[test]
fn bundle_labels_are_identical_for_any_thread_count() {
    let a = import(json!({"edgeLabels": labels(), "bundleLabels": true, "threads": 1}));
    let b = import(json!({"edgeLabels": labels(), "bundleLabels": true, "threads": 4}));
    assert_eq!(scene(&a), scene(&b));
}

fn configure(snapshot: &Value, options: Value) -> Value {
    call(
        json!({"op": "configure", "snapshot": snapshot, "expectedRevision": snapshot["revision"],
        "expectedLayoutVersion": snapshot["layoutVersion"], "options": options}),
    )
}

#[test]
fn labels_switched_on_keep_every_box_in_place() {
    let before = import(json!({}));
    let drawn = scene(&before);
    let on = configure(
        &before,
        json!({"keepBoxes": true, "edgeLabels": labels(), "bundleLabels": true}),
    );
    assert_eq!(on["ok"], true, "{on}");
    let after = scene(&on["snapshot"]);
    assert_eq!(drawn["nodes"], after["nodes"], "a box moved or changed");
    assert_eq!(drawn["routes"], after["routes"], "a route moved");
    assert_eq!(ids_of(&after).len(), 6, "{}", after["labels"]);
    assert_eq!(
        on["snapshot"]["layoutVersion"].as_u64().unwrap(),
        before["layoutVersion"].as_u64().unwrap_or(0) + 1
    );
    assert_clean(&after);
    // Off again: the labels go, the boxes stay.
    let off = configure(
        &on["snapshot"],
        json!({"keepBoxes": true, "edgeLabels": {}}),
    );
    assert_eq!(off["ok"], true, "{off}");
    let gone = scene(&off["snapshot"]);
    assert_eq!(gone["labels"], json!([]));
    assert_eq!(gone["nodes"], drawn["nodes"]);
    // Without keepBoxes the same options lay the view out again (the room for the labels is made).
    let relaid = configure(&before, json!({"edgeLabels": labels()}));
    assert_eq!(relaid["ok"], true, "{relaid}");
}

#[test]
fn keep_boxes_refuses_with_the_reason() {
    let before = import(json!({}));
    let other = configure(&before, json!({"keepBoxes": true, "direction": "right"}));
    assert_eq!(other["ok"], false, "{other}");
    assert!(
        other["error"].as_str().unwrap().contains("direction"),
        "{other}"
    );
    let no = configure(&before, json!({"keepBoxes": false}));
    assert_eq!(no["ok"], false, "{no}");
    let size = configure(
        &before,
        json!({"keepBoxes": true, "edgeLabels": {"ab1": {"text": "x", "width": -1, "height": 4}}}),
    );
    assert_eq!(size["ok"], false, "{size}");
    let stale = call(
        json!({"op": "configure", "snapshot": before, "expectedRevision": 99999,
        "expectedLayoutVersion": before["layoutVersion"], "options": {"keepBoxes": true}}),
    );
    assert_eq!(stale["ok"], false, "{stale}");
}

#[test]
fn a_label_too_big_for_the_gaps_goes_clear_of_every_box() {
    let before = import(json!({}));
    let huge = json!({"ab1": {"text": "big", "width": 9000, "height": 9000}});
    let on = configure(&before, json!({"keepBoxes": true, "edgeLabels": huge}));
    assert_eq!(on["ok"], true, "{on}");
    let after = scene(&on["snapshot"]);
    assert_eq!(after["nodes"], scene(&before)["nodes"]);
    assert_eq!(after["labels"].as_array().unwrap().len(), 1);
    assert_clean(&after);
}
