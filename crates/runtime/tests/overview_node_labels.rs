//! Provisional (#712): `labels: {place: true, ...}` on an overview places a label rectangle for each group and leaf. The checks are the
//! issue's criteria, written as properties of the answer that the test computes itself (overlap, containment, sizes by the 7, 15 and
//! 4 rule of #725), not a second run of the engine.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

/// Two groups `g1` (with a subgroup `g1a`) and `g2`, each with leaves with names of different lengths, and a root leaf.
fn graph() -> Value {
    let node = |id: &str, label: &str, parent: Option<&str>| json!({"id": id, "kind": "fn", "label": label, "parentId": parent});
    let mut nodes = vec![
        node("g1", "first group", None),
        node("g1a", "inner", Some("g1")),
        node("g2", "second group", None),
        node("root", "a leaf at the root", None),
    ];
    let mut edges = Vec::new();
    for i in 0..6 {
        let parent = ["g1", "g1a", "g2"][i % 3];
        nodes.push(node(&format!("n{i}"), &"x".repeat(3 + i * 2), Some(parent)));
    }
    for i in 0..6 {
        edges.push(
            json!({"id": format!("e{i}"), "kind": "call", "source": format!("n{i}"),
            "target": format!("n{}", (i + 1) % 6)}),
        );
    }
    edges.push(json!({"id": "er", "kind": "call", "source": "n0", "target": "root"}));
    json!({"nodes": nodes, "edges": edges})
}

fn request(extra: Value) -> Value {
    let mut r = json!({"op": "overview", "graph": graph(), "options": {"communities": 0, "nodeRadius": 30, "gap": 10}});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    r
}

fn run(request: &Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn answer(request: &Value) -> Value {
    let response = run(request);
    assert_eq!(response["ok"], true, "{response}");
    response["overview"].clone()
}

fn n(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

struct Label {
    id: String,
    kind: String,
    rect: [f64; 4],
}

fn labels(o: &Value) -> Vec<Label> {
    o["placedLabels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| Label {
            id: l["id"].as_str().unwrap().into(),
            kind: l["kind"].as_str().unwrap().into(),
            rect: [
                n(&l["bounds"]["x"]),
                n(&l["bounds"]["y"]),
                n(&l["bounds"]["width"]),
                n(&l["bounds"]["height"]),
            ],
        })
        .collect()
}

fn index_of(o: &Value, id: &str) -> usize {
    o["ids"]
        .as_array()
        .unwrap()
        .iter()
        .position(|i| i == id)
        .unwrap()
}

fn overlaps(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

fn assert_no_overlap(ls: &[Label]) {
    for (i, a) in ls.iter().enumerate() {
        for b in &ls[i + 1..] {
            assert!(!overlaps(&a.rect, &b.rect), "{} and {} overlap", a.id, b.id);
        }
    }
}

/// Criterion 3: all four corners of a group's rectangle lie in its disc.
fn assert_in_disc(o: &Value, l: &Label) {
    let i = index_of(o, &l.id);
    let (cx, cy, r) = (n(&o["x"][i]), n(&o["y"][i]), n(&o["r"][i]));
    for px in [l.rect[0], l.rect[0] + l.rect[2]] {
        for py in [l.rect[1], l.rect[1] + l.rect[3]] {
            let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            assert!(d <= r + 1e-9, "{}: corner at {d} outside radius {r}", l.id);
        }
    }
}

#[test]
fn every_group_and_leaf_gets_a_rectangle_that_overlaps_no_other() {
    let o = answer(&request(json!({"labels": {"place": true}})));
    let ls = labels(&o);
    assert_eq!(ls.len(), o["ids"].as_array().unwrap().len());
    assert!(o.get("labelsDropped").is_none());
    assert_no_overlap(&ls);
    for l in &ls {
        let i = index_of(&o, &l.id);
        let group = o["parent"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p.as_i64() == Some(i as i64));
        assert_eq!(l.kind, if group { "group" } else { "leaf" }, "{}", l.id);
        if group {
            assert_in_disc(&o, l);
        }
    }
}

#[test]
fn an_unmeasured_label_is_seven_per_character_fifteen_per_line_and_four_padding() {
    let o = answer(&request(
        json!({"labels": {"place": true, "font": {"size": 12}}}),
    ));
    let ls = labels(&o);
    // `n0` is "xxx": 3 characters, one line.
    let l = ls.iter().find(|l| l.id == "n0").unwrap();
    assert_eq!((l.rect[2], l.rect[3]), (3. * 7. + 8., 15. + 8.));
    let big = answer(&request(
        json!({"labels": {"place": true, "font": {"size": 24}, "drop": true}}),
    ));
    let l = labels(&big).into_iter().find(|l| l.id == "n0").unwrap();
    assert_eq!((l.rect[2], l.rect[3]), (2. * (3. * 7. + 8.), 2. * 23.));
}

#[test]
fn a_measured_size_replaces_the_estimate() {
    let o = answer(&request(json!({"labels": {"place": true,
        "measure": {"n0": {"width": 33.5, "height": 9}}}})));
    let l = labels(&o).into_iter().find(|l| l.id == "n0").unwrap();
    assert_eq!((l.rect[2], l.rect[3]), (33.5, 9.));
}

#[test]
fn a_leaf_box_holds_its_label_when_it_fits() {
    let o = answer(&request(
        json!({"leafShape": "box", "options": {"communities": 0, "boxWidth": 80, "boxHeight": 40}, "labels": {"place": true,
        "measure": {"n0": {"width": 20, "height": 10}, "n1": {"width": 400, "height": 10}}}}),
    ));
    let ls = labels(&o);
    let inside = ls.iter().find(|l| l.id == "n0").unwrap();
    let i = index_of(&o, "n0");
    let (cx, cy) = (n(&o["x"][i]), n(&o["y"][i]));
    let (bw, bh) = (n(&o["boxWidth"][i]), n(&o["boxHeight"][i]));
    assert!(inside.rect[0] >= cx - bw / 2. - 0.01 && inside.rect[0] + 20. <= cx + bw / 2. + 0.01);
    assert!(inside.rect[1] >= cy - bh / 2. - 0.01 && inside.rect[1] + 10. <= cy + bh / 2. + 0.01);
    // The wide one does not fit: it lies beside the box, not over it.
    let wide = ls.iter().find(|l| l.id == "n1").unwrap();
    let j = index_of(&o, "n1");
    let (x, y) = (n(&o["x"][j]), n(&o["y"][j]));
    let (w, h) = (n(&o["boxWidth"][j]), n(&o["boxHeight"][j]));
    assert!(!overlaps(&wide.rect, &[x - w / 2., y - h / 2., w, h]));
    assert_no_overlap(&ls);
}

#[test]
fn without_the_option_the_answer_is_the_same_bytes() {
    let plain = run(&request(json!({}))).to_string();
    for labels in [Value::Null, json!({"place": false})] {
        let with = run(&request(json!({"labels": labels}))).to_string();
        assert_eq!(plain, with);
    }
    assert!(!plain.contains("placedLabels") && !plain.contains("labelsDropped"));
}

#[test]
fn edge_labels_and_node_labels_do_not_overlap() {
    let edge_labels: Value = (0..6)
        .map(|i| {
            (
                format!("e{i}"),
                json!({"text": "edge", "width": 30, "height": 14}),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into();
    let o = answer(&json!({"op": "overview", "graph": graph(),
        "options": {"communities": 0, "edgeLabels": edge_labels},
        "labels": {"place": true, "drop": true}}));
    let ls = labels(&o);
    assert!(ls.iter().any(|l| l.kind == "edge"));
    assert!(ls.iter().any(|l| l.kind == "leaf"));
    assert_no_overlap(&ls);
}

/// Every label is wider than any disc: none of the groups fits, and a leaf's label beside it is as wide as one allows.
fn huge() -> Value {
    let mut m = serde_json::Map::new();
    for id in [
        "g1", "g1a", "g2", "root", "n0", "n1", "n2", "n3", "n4", "n5",
    ] {
        m.insert(id.into(), json!({"width": 9000, "height": 9000}));
    }
    m.into()
}

#[test]
fn a_label_with_no_room_is_refused_or_dropped_lowest_priority_first() {
    let refused = run(&request(
        json!({"labels": {"place": true, "measure": huge()}}),
    ));
    assert_eq!(refused["ok"], false);
    assert!(refused["error"].as_str().unwrap().contains("labels.drop"));

    let o = answer(&request(
        json!({"labels": {"place": true, "measure": huge(), "drop": true}}),
    ));
    let ls = labels(&o);
    assert_no_overlap(&ls);
    let dropped = o["labelsDropped"].as_array().unwrap();
    assert!(!dropped.is_empty());
    assert!(dropped.iter().all(|d| d["reason"] == "no room"));
    // Placed and dropped are all the nodes, each once.
    assert_eq!(ls.len() + dropped.len(), o["ids"].as_array().unwrap().len());
    // The rule: shallower first, then larger, so the dropped list runs from the deepest and smallest.
    let depth = |id: &str| {
        let mut d = 0;
        let mut at = index_of(&o, id);
        while let Some(p) = o["parent"][at].as_i64().filter(|p| *p >= 0) {
            d += 1;
            at = p as usize;
        }
        d
    };
    let key: Vec<(i32, f64)> = dropped
        .iter()
        .map(|d| {
            let id = d["id"].as_str().unwrap();
            (-depth(id), n(&o["r"][index_of(&o, id)]))
        })
        .collect();
    assert!(
        key.windows(2)
            .all(|w| w[0].0 < w[1].0 || (w[0].0 == w[1].0 && w[0].1 <= w[1].1)),
        "{key:?}"
    );
}

#[test]
fn malformed_labels_are_refused() {
    for labels in [
        json!({"place": true, "font": {"size": 0}}),
        json!({"place": true, "measure": {"n0": {"width": -1, "height": 1}}}),
        json!({"place": true, "colour": 1}),
        json!("yes"),
    ] {
        let r = run(&request(json!({"labels": labels})));
        assert_eq!(r["ok"], false, "{labels}: {r}");
    }
}

#[test]
fn the_same_answer_in_a_session_and_for_one_request() {
    let r = request(json!({"labels": {"place": true, "drop": true}}));
    let direct = run(&r);
    let mut session = EngineSession::new();
    let first = session.run_value(&r);
    assert_eq!(direct, first);
    // Again from the session's cache.
    let again = session.run_value(&r);
    assert_eq!(first, again);
    assert_eq!(direct, run(&r));
}

#[test]
fn many_groups_place_deterministically() {
    let mut nodes = Vec::new();
    for g in 0..30 {
        nodes.push(
            json!({"id": format!("g{g}"), "kind": "dir", "label": format!("group number {g}")}),
        );
        for i in 0..12 {
            nodes.push(json!({"id": format!("g{g}n{i}"), "kind": "fn",
                "label": format!("function {g}.{i}"), "parentId": format!("g{g}")}));
        }
    }
    let r = json!({"op": "overview", "graph": {"nodes": nodes, "edges": []},
        "options": {"communities": 0}, "labels": {"place": true, "drop": true}});
    let a = answer(&r);
    let ls = labels(&a);
    assert_no_overlap(&ls);
    for l in ls.iter().filter(|l| l.kind == "group") {
        assert_in_disc(&a, l);
    }
    assert_eq!(a, answer(&r));
}
