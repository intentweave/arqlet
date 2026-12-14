//! Block diagrams (#772, provisional): host text on nodes (`options.nodeText`) and edges (`edgeLabels` with `anchor`),
//! every declared port in the scene (`appearance.declaredPorts`). Requests go through `dispatch`, as a host sends them;
//! the expected answers are geometric facts checked on the scene (inside, clear, on the route), not the engine's own numbers.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn run(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn graph() -> Value {
    json!({
        "nodes": [
            {"id": "a", "kind": "block", "label": "Gain"},
            {"id": "b", "kind": "block", "label": "Filter"},
            {"id": "c", "kind": "block", "label": "Sink"}
        ],
        "edges": [
            {"id": "ab", "kind": "signal", "source": "a", "target": "b"},
            {"id": "bc", "kind": "signal", "source": "b", "target": "c"}
        ],
        "ports": [
            {"id": "a.out", "nodeId": "a", "side": "right", "offset": 0.5},
            {"id": "a.in", "nodeId": "a", "side": "left", "offset": 0.3},
            {"id": "a.en", "nodeId": "a", "side": "top", "offset": 0.5},
            {"id": "b.in", "nodeId": "b", "side": "left", "offset": 0.5},
            {"id": "b.spare", "nodeId": "b", "side": "bottom", "offset": 0.25}
        ],
        "edgePorts": [{"edgeId": "ab", "sourcePort": "a.out", "targetPort": "b.in"}]
    })
}

fn text(t: &str, width: f64, height: f64) -> Value {
    json!({"text": t, "width": width, "height": height})
}

fn scene_of(options: Value) -> Value {
    let imported = run(json!({"op": "import", "graph": graph(), "limit": 40, "options": options}));
    assert_eq!(imported["ok"], true, "{imported}");
    let scene = run(json!({"op": "scene", "snapshot": imported["snapshot"]}));
    assert_eq!(scene["ok"], true, "{scene}");
    scene["scene"].clone()
}

fn rect(v: &Value) -> [f64; 4] {
    ["x", "y", "width", "height"].map(|k| v[k].as_f64().unwrap())
}

fn overlap(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

fn inside(inner: [f64; 4], outer: [f64; 4]) -> bool {
    inner[0] >= outer[0] - 1e-6
        && inner[1] >= outer[1] - 1e-6
        && inner[0] + inner[2] <= outer[0] + outer[2] + 1e-6
        && inner[1] + inner[3] <= outer[1] + outer[3] + 1e-6
}

fn distance_to_polyline(p: (f64, f64), points: &[Value]) -> f64 {
    let pts: Vec<(f64, f64)> = points
        .iter()
        .map(|q| (q["x"].as_f64().unwrap(), q["y"].as_f64().unwrap()))
        .collect();
    pts.windows(2)
        .map(|w| {
            let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            let len2 = dx * dx + dy * dy;
            let t = if len2 == 0. {
                0.
            } else {
                (((p.0 - w[0].0) * dx + (p.1 - w[0].1) * dy) / len2).clamp(0., 1.)
            };
            ((p.0 - w[0].0 - t * dx).powi(2) + (p.1 - w[0].1 - t * dy).powi(2)).sqrt()
        })
        .fold(f64::INFINITY, f64::min)
}

fn text_options() -> Value {
    json!({
        "nodeText": {
            "a": text("gain = 2\nbias = 0.5\nunit = V", 150., 45.),
            "b": text("order = 4\ncutoff = 1 kHz", 160., 30.)
        },
        "edgeLabels": {
            "ab": {"text": "u\n[V]", "width": 40, "height": 30, "anchor": true},
            "bc": {"text": "y", "width": 20, "height": 15, "anchor": true}
        }
    })
}

#[test]
fn node_text_has_a_position_inside_its_box_and_the_box_grows_for_it() {
    let scene = scene_of(text_options());
    let nodes = scene["nodes"].as_array().unwrap();
    let labels = scene["labels"].as_array().unwrap();
    for (id, w, h, lines) in [("a", 150., 45., 3), ("b", 160., 30., 2)] {
        let label = labels
            .iter()
            .find(|l| l["id"] == id && l["kind"] == "node")
            .unwrap_or_else(|| panic!("no node text for {id}: {scene}"));
        assert_eq!(label["text"].as_str().unwrap().lines().count(), lines);
        let bounds = rect(&label["bounds"]);
        assert_eq!((bounds[2], bounds[3]), (w, h), "the host's size is kept");
        let node = nodes.iter().find(|n| n["id"] == id).unwrap();
        assert!(
            inside(bounds, rect(&node["bounds"])),
            "{id}: text {bounds:?} not inside box {:?}",
            node["bounds"]
        );
    }
}

#[test]
fn no_text_overlaps_a_node_it_does_not_belong_to_or_another_label() {
    let scene = scene_of(text_options());
    let nodes = scene["nodes"].as_array().unwrap();
    let labels = scene["labels"].as_array().unwrap();
    assert_eq!(
        labels.len(),
        4,
        "two node texts, two edge labels: {labels:?}"
    );
    for (i, l) in labels.iter().enumerate() {
        let own = (l["kind"] == "node").then(|| l["id"].clone());
        for n in nodes {
            if Some(n["id"].clone()) != own {
                assert!(
                    !overlap(rect(&l["bounds"]), rect(&n["bounds"])),
                    "label {l} overlaps node {n}"
                );
            }
        }
        for m in &labels[i + 1..] {
            assert!(
                !overlap(rect(&l["bounds"]), rect(&m["bounds"])),
                "{l} overlaps {m}"
            );
        }
    }
}

#[test]
fn an_edge_label_carries_an_anchor_on_its_route_when_asked() {
    let scene = scene_of(text_options());
    for id in ["ab", "bc"] {
        let label = scene["labels"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["id"] == id && l["kind"] == "edge")
            .unwrap();
        let anchor = &label["anchor"];
        let p = (anchor["x"].as_f64().unwrap(), anchor["y"].as_f64().unwrap());
        let route = scene["routes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap();
        assert!(
            distance_to_polyline(p, route["points"].as_array().unwrap()) < 1e-6,
            "anchor {p:?} is not on the route of {id}"
        );
    }
}

#[test]
fn without_anchor_the_label_has_no_anchor_and_explicit_defaults_are_the_omitted_options() {
    let scene = scene_of(json!({"edgeLabels": {"ab": text("u", 20., 15.)}}));
    assert!(scene["labels"][0].get("anchor").is_none(), "{scene}");
    let explicit = json!({"edgeLabels": {"ab": {"text": "u", "width": 20, "height": 15, "anchor": false}},
        "nodeText": {}, "appearance": {"declaredPorts": false}});
    let a = scene_of(json!({"edgeLabels": {"ab": text("u", 20., 15.)}}));
    let b = scene_of(explicit);
    assert_eq!(a.to_string(), b.to_string());
}

#[test]
fn every_declared_port_is_in_the_scene_with_side_and_position_when_asked() {
    let without = scene_of(json!({}));
    let bound: Vec<&str> = without["ports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert!(
        !bound.contains(&"a.en"),
        "default: only bound ports {bound:?}"
    );

    let scene = scene_of(json!({"appearance": {"showPorts": true, "declaredPorts": true}}));
    let ports = scene["ports"].as_array().unwrap();
    let nodes = scene["nodes"].as_array().unwrap();
    for (id, node, side) in [
        ("a.out", "a", "right"),
        ("a.in", "a", "left"),
        ("a.en", "a", "top"),
        ("b.in", "b", "left"),
        ("b.spare", "b", "bottom"),
    ] {
        let port = ports
            .iter()
            .find(|p| p["id"] == id)
            .unwrap_or_else(|| panic!("port {id} missing: {ports:?}"));
        assert_eq!(port["nodeId"], node);
        assert_eq!(port["side"], side);
        let b = rect(&nodes.iter().find(|n| n["id"] == node).unwrap()["bounds"]);
        let (x, y) = (
            port["position"]["x"].as_f64().unwrap(),
            port["position"]["y"].as_f64().unwrap(),
        );
        let on_border = match side {
            "left" => (x - b[0]).abs() < 1e-6 && y >= b[1] && y <= b[1] + b[3],
            "right" => (x - b[0] - b[2]).abs() < 1e-6 && y >= b[1] && y <= b[1] + b[3],
            "top" => (y - b[1]).abs() < 1e-6 && x >= b[0] && x <= b[0] + b[2],
            _ => (y - b[1] - b[3]).abs() < 1e-6 && x >= b[0] && x <= b[0] + b[2],
        };
        assert!(
            on_border,
            "{id} at ({x}, {y}) is not on the {side} side of {b:?}"
        );
    }
    // A bound port is listed once, and an unbound one belongs to no edge.
    assert_eq!(ports.iter().filter(|p| p["id"] == "a.out").count(), 1);
    assert_eq!(
        ports.iter().find(|p| p["id"] == "a.en").unwrap()["edgeId"],
        ""
    );
    // The bound ports of the edges and the unbound ones, no more: the automatic end of bc (two) and the declared (five, of
    // which two are bound to ab) add up to seven.
    assert_eq!(ports.len(), 7, "{ports:?}");
}

#[test]
fn an_unbound_port_takes_a_label_clear_of_nodes_and_other_labels() {
    let scene = scene_of(json!({
        "appearance": {"showPorts": true, "declaredPorts": true},
        "portLabels": {"a.en": text("enable", 44., 14.), "b.spare": text("spare", 38., 14.)}
    }));
    let labels = scene["labels"].as_array().unwrap();
    for id in ["a.en", "b.spare"] {
        let label = labels
            .iter()
            .find(|l| l["id"] == id && l["kind"] == "port")
            .unwrap_or_else(|| panic!("no label for {id}: {scene}"));
        for n in scene["nodes"].as_array().unwrap() {
            assert!(!overlap(rect(&label["bounds"]), rect(&n["bounds"])));
        }
    }
    assert!(scene["labelsOmitted"].is_null(), "{scene}");
}

#[test]
fn a_label_with_an_invalid_size_is_refused() {
    let refused = run(json!({"op": "import", "graph": graph(), "limit": 40,
        "options": {"nodeText": {"a": text("x", -1., 10.)}}}));
    assert_eq!(refused["ok"], false, "{refused}");
}

#[test]
fn a_container_gets_no_text_block_and_the_issue_says_so() {
    let graph = json!({"nodes": [
        {"id": "g", "kind": "group", "label": "G"},
        {"id": "x", "kind": "block", "label": "X", "parentId": "g"}
    ], "edges": []});
    let imported = run(json!({"op": "import", "graph": graph, "limit": 40,
        "options": {"nodeText": {"g": text("p = 1", 40., 15.), "x": text("q = 2", 40., 15.)}}}));
    assert_eq!(imported["ok"], true, "{imported}");
    let scene = run(json!({"op": "scene", "snapshot": imported["snapshot"]}))["scene"].clone();
    let ids: Vec<&str> = scene["labels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["x"], "{scene}");
    let issues = imported["snapshot"]["routingIssues"].to_string();
    assert!(issues.contains("text of node g is not placed"), "{issues}");
}

fn import_snapshot(options: Value) -> Value {
    let imported = run(json!({"op": "import", "graph": graph(), "limit": 40, "options": options}));
    assert_eq!(imported["ok"], true, "{imported}");
    imported["snapshot"].clone()
}

fn configured(snapshot: &Value, options: Value) -> Value {
    let answer = run(json!({"op": "configure", "snapshot": snapshot,
        "expectedRevision": snapshot["revision"],
        "expectedLayoutVersion": snapshot["layoutVersion"].as_u64().unwrap_or(0),
        "options": options}));
    assert_eq!(answer["ok"], true, "{answer}");
    answer["snapshot"].clone()
}

fn drawing(snapshot: &Value) -> (Value, Value, Value) {
    let scene = run(json!({"op": "scene", "snapshot": snapshot}))["scene"].clone();
    (
        scene["nodes"].clone(),
        scene["ports"].clone(),
        scene["labels"].clone(),
    )
}

#[test]
fn declared_ports_set_at_import_or_by_configure_give_the_same_drawing_and_take_no_room() {
    let on = json!({"appearance": {"showPorts": true, "declaredPorts": true},
        "portLabels": {"a.en": text("enable", 44., 14.)}});
    let off = json!({"appearance": {"showPorts": true, "declaredPorts": false},
        "portLabels": {"a.en": text("enable", 44., 14.)}});
    let imported_on = drawing(&import_snapshot(on.clone()));
    let imported_off = drawing(&import_snapshot(off.clone()));
    let turned_on = drawing(&configured(&import_snapshot(off), on.clone()));
    let turned_off = drawing(&configured(
        &import_snapshot(on),
        json!({"appearance": {"declaredPorts": false}}),
    ));
    assert_eq!(imported_on.to_owned(), turned_on, "off, then configure on");
    assert_eq!(imported_off, turned_off, "on, then configure off");
    // The boxes are the same with and without them: they take no room.
    assert_eq!(imported_on.0, imported_off.0);
    assert!(imported_on.1.as_array().unwrap().len() > imported_off.1.as_array().unwrap().len());
}

#[test]
fn many_declared_ports_do_not_grow_the_box() {
    let mut g = graph();
    for i in 0..14 {
        g["ports"].as_array_mut().unwrap().push(
            json!({"id": format!("a.r{i}"), "nodeId": "a", "side": "right", "offset": i as f64 / 14.}),
        );
    }
    let boxes = |declared: bool| {
        let r = run(json!({"op": "import", "graph": g, "limit": 40,
            "options": {"minPortSpacing": 20, "appearance": {"declaredPorts": declared}}}));
        assert_eq!(r["ok"], true, "{r}");
        r["snapshot"]["boxes"].clone()
    };
    assert_eq!(boxes(true), boxes(false));
}

#[test]
fn label_anchors_are_the_same_in_the_json_and_the_columnar_scene() {
    let mut session = arqlet_runtime::engine_session::EngineSession::default();
    let imported = session.run_value(&json!({"op": "import", "graph": graph(), "limit": 40,
        "options": text_options()}));
    assert_eq!(imported["ok"], true, "{imported}");
    let scene = session.run_value(&json!({"op": "scene"}))["scene"].clone();
    let columns = session.run_value(&json!({"op": "columns"}));
    assert_eq!(columns["ok"], true, "{columns}");
    let described = columns.to_string();
    let anchors = columns["columns"]["labelAnchors"]
        .as_array()
        .or_else(|| columns["labelAnchors"].as_array())
        .unwrap_or_else(|| panic!("no labelAnchors: {described}"));
    let labels = scene["labels"].as_array().unwrap();
    assert_eq!(anchors.len(), labels.len());
    for (label, anchor) in labels.iter().zip(anchors) {
        match label.get("anchor") {
            Some(a) => {
                assert_eq!(anchor[0], a["x"]);
                assert_eq!(anchor[1], a["y"]);
            }
            None => assert!(anchor.is_null()),
        }
    }
    assert!(labels.iter().any(|l| l.get("anchor").is_some()));
}

#[test]
fn node_text_goes_with_a_removed_node() {
    let s = import_snapshot(json!({"nodeText": {"c": text("p = 1", 40., 15.)}}));
    let patch = |s: &Value, patch: Value| {
        let r = run(json!({"op": "patch", "snapshot": s, "patch": patch,
            "expectedRevision": s["revision"],
            "expectedLayoutVersion": s["layoutVersion"].as_u64().unwrap_or(0)}));
        assert_eq!(r["ok"], true, "{r}");
        r["snapshot"].clone()
    };
    let removed = patch(&s, json!({"removeNodes": ["c"]}));
    let again = patch(
        &removed,
        json!({"nodes": [{"id": "c", "kind": "block", "label": "Sink"}]}),
    );
    assert!(
        again["options"].get("nodeText").is_none(),
        "{}",
        again["options"]
    );
    let (_, _, labels) = drawing(&again);
    assert!(labels.as_array().unwrap().is_empty(), "{labels}");
}

#[test]
fn node_text_lies_below_the_rows_of_a_node() {
    let rows = json!([{"id": "r1", "label": "r1", "width": 80, "height": 20},
                      {"id": "r2", "label": "r2", "width": 80, "height": 20}]);
    let scene = scene_of(json!({"nodeRows": {"a": rows},
        "nodeText": {"a": text("k = 3", 60., 15.)}}));
    let label = scene["labels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["kind"] == "node")
        .unwrap_or_else(|| panic!("no node text: {scene}"));
    let node = scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == "a")
        .unwrap();
    assert!(inside(rect(&label["bounds"]), rect(&node["bounds"])));
    for row in node["rows"].as_array().unwrap() {
        assert!(
            !overlap(rect(&label["bounds"]), rect(&row["bounds"])),
            "{row}"
        );
    }
}
