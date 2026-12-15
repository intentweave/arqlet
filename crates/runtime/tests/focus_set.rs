//! #843 (provisional): a focus set. `options.focusSet` lays a host-given set of nodes out close together and marks every other
//! node `faded` in the scene; adding nodes to the set keeps the places of those already in it (`configure` with `start: {carry}`
//! answers `kept` and `moved`). Requests and answers through `dispatch`; the expected sizes come from the same nodes laid out alone.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

/// 40 nodes in a ring of chains with chords, a self-loop, a back edge (cycle) and a parallel pair.
fn graph() -> Value {
    let n = 40;
    let nodes: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": "unit", "label": format!("Unit {i}")}))
        .collect();
    let mut edges = Vec::new();
    let mut add = |s: usize, t: usize| {
        let id = format!("e{}", edges.len());
        edges.push(
            json!({"id": id, "kind": "uses", "source": format!("n{s}"), "target": format!("n{t}")}),
        );
    };
    for i in 0..n - 1 {
        add(i, i + 1);
    }
    for i in (0..n).step_by(3) {
        add(i, (i * 7 + 5) % n);
    }
    add(5, 5);
    add(9, 8);
    add(3, 4);
    add(3, 4);
    json!({"nodes": nodes, "edges": edges})
}

const SET: [&str; 6] = ["n3", "n4", "n12", "n13", "n21", "n30"];

fn import(graph: &Value, options: Value) -> Value {
    call(json!({"op": "import", "graph": graph, "limit": 100, "options": options}))
}

fn snapshot(answer: &Value) -> Value {
    answer.get("snapshot").unwrap_or(answer).clone()
}

fn scene(snapshot: &Value) -> Value {
    let s: arqlet_model::Snapshot = serde_json::from_value(snapshot.clone()).unwrap();
    serde_json::to_value(arqlet_runtime::filter::scene_of(&s).unwrap()).unwrap()
}

fn boxes(scene: &Value) -> BTreeMap<String, [f64; 4]> {
    scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            let b = &n["bounds"];
            let f = |k: &str| b[k].as_f64().unwrap();
            (
                n["id"].as_str().unwrap().into(),
                [f("x"), f("y"), f("width"), f("height")],
            )
        })
        .collect()
}

fn extent(b: &BTreeMap<String, [f64; 4]>, ids: &[&str]) -> (f64, f64) {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for id in ids {
        let [x, y, w, h] = b[*id];
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + w), y1.max(y + h));
    }
    (x1 - x0, y1 - y0)
}

fn ends(scene: &Value) -> Vec<(String, String)> {
    let mut v: Vec<_> = scene["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["source"].as_str().unwrap().to_string(),
                r["target"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    v.sort();
    v
}

fn hits(snapshot: &Value) -> usize {
    let s: arqlet_model::Snapshot = serde_json::from_value(snapshot.clone()).unwrap();
    arqlet_layout::published_metrics(&s).unwrap().line_node_hits
}

#[test]
fn the_set_stands_together_and_the_rest_is_faded() {
    let g = graph();
    let focused = snapshot(&import(&g, json!({"focusSet": SET})));
    let plain = snapshot(&import(&g, json!({})));
    let (sf, sp) = (scene(&focused), scene(&plain));
    let b = boxes(&sf);
    // The same nodes laid out alone (the edges between them only).
    let ids: Vec<&str> = SET.to_vec();
    let alone_graph = json!({
        "nodes": g["nodes"].as_array().unwrap().iter().filter(|n| ids.contains(&n["id"].as_str().unwrap())).collect::<Vec<_>>(),
        "edges": g["edges"].as_array().unwrap().iter().filter(|e| ids.contains(&e["source"].as_str().unwrap()) && ids.contains(&e["target"].as_str().unwrap())).collect::<Vec<_>>(),
    });
    let alone = boxes(&scene(&snapshot(&import(&alone_graph, json!({})))));
    let (aw, ah) = extent(&alone, &ids);
    let (fw, fh) = extent(&b, &ids);
    let spacing = 100.;
    assert!(
        fw <= aw + spacing && fh <= ah + spacing,
        "set {fw}x{fh} against alone {aw}x{ah}"
    );
    // Against the same view without a set, the set is no wider.
    let (pw, ph) = extent(&boxes(&sp), &ids);
    assert!(fw * fh <= pw * ph, "set {fw}x{fh} against plain {pw}x{ph}");
    // Faded: every node outside the set, and none in it (the key is omitted for false).
    for n in sf["nodes"].as_array().unwrap() {
        let id = n["id"].as_str().unwrap();
        assert_eq!(n["faded"] == json!(true), !SET.contains(&id), "{id}");
    }
    assert!(sp["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|n| n.get("faded").is_none()));
}

#[test]
fn edges_keep_direction_and_no_line_hits_a_node() {
    let g = graph();
    let focused = snapshot(&import(&g, json!({"focusSet": SET})));
    let plain = snapshot(&import(&g, json!({})));
    assert_eq!(ends(&scene(&focused)), ends(&scene(&plain)));
    assert!(hits(&focused) <= hits(&plain));
    assert_eq!(hits(&focused), 0);
    assert!(focused["geometryIssues"].as_array().unwrap().is_empty());
}

#[test]
fn adding_nodes_keeps_the_places_of_the_set() {
    let g = graph();
    let first = import(&g, json!({"focusSet": SET}));
    let snap = snapshot(&first);
    let before = boxes(&scene(&snap));
    let mut bigger: Vec<&str> = SET.to_vec();
    bigger.extend(["n14", "n22", "n31"]);
    let grown = call(json!({"op": "configure", "snapshot": snap,
        "expectedRevision": snap["revision"], "expectedLayoutVersion": snap["layoutVersion"],
        "options": {"focusSet": bigger}, "start": {"carry": {"tolerance": 0.0}}}));
    assert_eq!(grown["ok"], json!(true), "{grown}");
    let after = boxes(&scene(&grown["snapshot"]));
    for id in SET {
        assert_eq!(before[id], after[id], "{id} moved");
        assert!(grown["kept"].as_array().unwrap().contains(&json!(id)));
        assert!(!grown["moved"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == json!(id)));
    }
    let faded: Vec<&str> = grown["snapshot"]["options"]["focusSet"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap())
        .collect();
    assert_eq!(faded.len(), 9);
    assert_eq!(hits(&grown["snapshot"]), 0);
    assert_eq!(
        ends(&scene(&grown["snapshot"])),
        ends(&scene(&snapshot(&import(&g, json!({})))))
    );
}

#[test]
fn unknown_ids_and_an_empty_set_are_refused_by_name() {
    let g = graph();
    let unknown = import(&g, json!({"focusSet": ["n1", "nope"]}));
    assert_eq!(unknown["ok"], json!(false), "{unknown}");
    assert!(unknown["error"].as_str().unwrap().contains("nope"));
    let empty = import(&g, json!({"focusSet": []}));
    assert_eq!(empty["ok"], json!(false), "{empty}");
    assert!(empty["error"].as_str().unwrap().contains("focusSet"));
}
