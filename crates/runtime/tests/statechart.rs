//! Statecharts (#1007, part a, provisional): a state machine is an ordinary graph (hierarchical states, `region` containers as
//! `swimlanes`, pseudostates as small shaped nodes, entry/do/exit as `nodeRows`, transition texts as `edgeLabels`, `markBackEdges`),
//! sent through `dispatch`. The graph and its options are the viewer's fixtures (`packages/viewer/fixtures/state-machine.*.json`;
//! the options are `stateMachineOptions(graph, model)` of `packages/viewer/state-machine.js`, which the viewer test keeps in step).
//! The expected answers come from the source graph (its edges, its containment, its model), not from the layout.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn fixture(name: &str) -> Value {
    let path = format!(
        "{}/../../packages/viewer/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

struct Drawn {
    graph: Value,
    model: Value,
    snapshot: Value,
    scene: Value,
}

fn draw_with(options: Value) -> Drawn {
    let fixed = fixture("state-machine.graph.json");
    let graph = fixed["graph"].clone();
    let imported = call(json!({"op": "import", "graph": graph, "limit": 200, "options": options}));
    assert_eq!(imported["ok"], true, "{imported}");
    let snapshot = imported["snapshot"].clone();
    let scene = call(json!({"op": "scene", "snapshot": snapshot}));
    assert_eq!(scene["ok"], true, "{scene}");
    Drawn {
        graph,
        model: fixed["model"].clone(),
        snapshot,
        scene: scene["scene"].clone(),
    }
}

fn draw() -> Drawn {
    draw_with(fixture("state-machine.options.json"))
}

fn rect(v: &Value) -> (f64, f64, f64, f64) {
    let f = |k: &str| v[k].as_f64().unwrap();
    (f("x"), f("y"), f("x") + f("width"), f("y") + f("height"))
}

fn node_rect(d: &Drawn, id: &str) -> (f64, f64, f64, f64) {
    let n = d.scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap_or_else(|| panic!("{id}"));
    rect(&n["bounds"])
}

fn parent_of<'a>(d: &'a Drawn, id: &str) -> Option<&'a str> {
    d.graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap()["parentId"]
        .as_str()
}

fn edges(d: &Drawn) -> Vec<(String, String, String)> {
    d.graph["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["id"].as_str().unwrap().into(),
                e["source"].as_str().unwrap().into(),
                e["target"].as_str().unwrap().into(),
            )
        })
        .collect()
}

/// A graph without the marked edges has no cycle (the marked ones are a feedback set): Kahn's algorithm.
fn acyclic_without(edges: &[(String, String)]) -> bool {
    let mut out: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut indegree: BTreeMap<&str, usize> = BTreeMap::new();
    for (s, t) in edges {
        out.entry(s).or_default().push(t);
        *indegree.entry(t).or_default() += 1;
        indegree.entry(s).or_default();
    }
    let mut ready: Vec<&str> = indegree
        .iter()
        .filter(|(_, d)| **d == 0)
        .map(|(n, _)| *n)
        .collect();
    let mut seen = 0;
    while let Some(n) = ready.pop() {
        seen += 1;
        for t in out.get(n).into_iter().flatten() {
            let d = indegree.get_mut(t).unwrap();
            *d -= 1;
            if *d == 0 {
                ready.push(t);
            }
        }
    }
    seen == indegree.len()
}

#[test]
fn every_transition_is_drawn_in_its_logical_direction_without_hits_and_the_back_edges_are_marked() {
    let d = draw();
    let s: arqlet_model::Snapshot = serde_json::from_value(d.snapshot.clone()).unwrap();
    let m = arqlet_layout::published_metrics(&s).unwrap();
    assert_eq!(m.line_node_hits, 0);
    eprintln!(
        "MEASURE statechart: crossings {} bends {} bounds {:?}",
        m.crossings, m.bends, d.scene["bounds"]
    );
    // The scene's route diagnostics test a diamond by its outline too (#1161): a route that ends on a corner of the decision or
    // the merge is no route through it, and nothing else is listed.
    assert_eq!(
        d.scene["conflicts"].as_array().map_or(0, Vec::len),
        0,
        "{}",
        d.scene["conflicts"]
    );
    let issues: Vec<&str> = d.snapshot["routingIssues"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|i| i.contains("passes through node"))
        .collect();
    assert!(issues.is_empty(), "{issues:?}");
    let routes = d.scene["routes"].as_array().unwrap();
    let mut drawn: BTreeSet<String> = BTreeSet::new();
    for r in routes {
        drawn.insert(r["id"].as_str().unwrap().into());
        for member in r["members"].as_array().into_iter().flatten() {
            drawn.insert(member.as_str().unwrap().into());
        }
    }
    let all = edges(&d);
    for (id, _, _) in &all {
        assert!(drawn.contains(id), "transition {id} is not drawn");
    }
    let mut kept: Vec<(String, String)> = Vec::new();
    let mut marked: BTreeSet<String> = BTreeSet::new();
    for r in routes {
        let id = r["id"].as_str().unwrap();
        let (_, s, t) = all.iter().find(|e| e.0 == id).unwrap();
        assert_eq!(
            (r["source"].as_str().unwrap(), r["target"].as_str().unwrap()),
            (s.as_str(), t.as_str()),
            "{id}"
        );
        if r["back"] == true {
            marked.insert(id.into());
        } else {
            kept.push((s.clone(), t.clone()));
            // Between siblings an unmarked transition points with the flow (`lr`).
            if parent_of(&d, s) == parent_of(&d, t) && s != t {
                assert!(
                    node_rect(&d, t).0 >= node_rect(&d, s).0,
                    "{id}: {s} -> {t} points against the flow but is not marked"
                );
            }
        }
    }
    eprintln!("MEASURE statechart: marked back edges {marked:?}");
    // The self-transition and the cycle back to an earlier state (`rejected -> draft`) are marked; what is left has no cycle.
    let id_of = |s: &str, t: &str| all.iter().find(|e| e.1 == s && e.2 == t).unwrap().0.clone();
    assert!(marked.contains(&id_of("draft", "draft")));
    assert!(
        marked.contains(&id_of("rejected", "draft")),
        "marked: {marked:?}"
    );
    assert!(acyclic_without(&kept), "{kept:?}");
    // The history states close their cycles too: resuming returns to a state that was left.
    assert!(
        marked.len() <= 5,
        "{} back edges of {}: {marked:?}",
        marked.len(),
        all.len()
    );
}

#[test]
fn regions_are_bands_inside_their_state_and_no_transition_leaves_its_region() {
    let d = draw();
    let lanes = d.scene["membershipLanes"].as_array().unwrap();
    assert_eq!(lanes.len(), 2, "{lanes:?}");
    let band = |region: &str| -> (f64, f64, f64, f64) {
        let l = lanes.iter().find(|l| l["group"] == region).unwrap();
        assert_eq!(l["area"], "processing");
        rect(&l["rect"])
    };
    let (payment, fulfilment) = (band("payment"), band("fulfilment"));
    // The bands do not overlap and lie inside the state that holds the regions.
    assert!(
        payment.3 <= fulfilment.1 || fulfilment.3 <= payment.1,
        "{payment:?} {fulfilment:?}"
    );
    let state = node_rect(&d, "processing");
    for b in [payment, fulfilment] {
        assert!(
            b.0 >= state.0 - 0.5
                && b.1 >= state.1 - 0.5
                && b.2 <= state.2 + 0.5
                && b.3 <= state.3 + 0.5,
            "{b:?} not inside {state:?}"
        );
    }
    // The members of each region are inside its band (the expected members come from the graph's containment).
    for (region, b) in [("payment", payment), ("fulfilment", fulfilment)] {
        let members: Vec<&str> = d.graph["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["parentId"] == region)
            .map(|n| n["id"].as_str().unwrap())
            .collect();
        assert!(members.len() >= 5, "{region}: {members:?}");
        for m in members {
            let r = node_rect(&d, m);
            assert!(
                r.0 >= b.0 - 0.5 && r.1 >= b.1 - 0.5 && r.2 <= b.2 + 0.5 && r.3 <= b.3 + 0.5,
                "{m} {r:?} is outside the band of {region} {b:?}"
            );
        }
    }
    // No transition joins two regions, and none runs through the band of another region. A transition between members of one
    // region stays in its band, except that a back edge may run in the strip between the band and the border of the state.
    let (mut inside, mut outside) = (0, 0);
    let regions = [("payment", payment), ("fulfilment", fulfilment)];
    for (id, s, t) in edges(&d) {
        let (rs, rt) = (parent_of(&d, &s), parent_of(&d, &t));
        let of = |p: Option<&str>| regions.iter().find(|r| Some(r.0) == p).map(|r| r.1);
        if of(rs).is_some() || of(rt).is_some() {
            assert_eq!(rs, rt, "{id}: a transition crosses a region border");
        }
        let Some(own) = of(rs).filter(|_| rs == rt) else {
            continue;
        };
        let other = regions.iter().find(|r| r.1 != own).unwrap().1;
        let route = d.scene["routes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id.as_str())
            .unwrap();
        let mut left = false;
        for p in route["points"].as_array().unwrap() {
            let (x, y) = (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap());
            assert!(
                !(x > other.0 + 0.5 && x < other.2 - 0.5 && y > other.1 + 0.5 && y < other.3 - 0.5),
                "{id}: ({x}, {y}) runs through the other band {other:?}"
            );
            assert!(
                x >= state.0 && x <= state.2 && y >= state.1 && y <= state.3,
                "{id}: ({x}, {y}) leaves the state"
            );
            left |= x < own.0 - 0.5 || x > own.2 + 0.5 || y < own.1 - 0.5 || y > own.3 + 0.5;
        }
        if left {
            outside += 1;
            eprintln!("MEASURE statechart: {id} leaves its band into the strip beside it");
        } else {
            inside += 1;
        }
    }
    eprintln!(
        "MEASURE statechart: {inside} region transitions inside their band, {outside} leave it"
    );
    assert!(inside >= 10 && outside <= 1, "{inside} {outside}");
}

#[test]
fn pseudostates_are_small_shaped_nodes() {
    let d = draw();
    let expected = [
        ("order.init", "circle", 16.),
        ("pay.init", "circle", 16.),
        ("order.final", "circle", 24.),
        ("pay.h", "circle", 26.),
        ("ful.hs", "circle", 30.),
        ("decide", "polygon", 28.),
        ("merge1", "polygon", 28.),
    ];
    for (id, shape, size) in expected {
        let n = d.scene["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .unwrap();
        assert_eq!(n["shape"], shape, "{id}");
        let b = rect(&n["bounds"]);
        assert!(
            ((b.2 - b.0) - size).abs() < 1e-6 && ((b.3 - b.1) - size).abs() < 1e-6,
            "{id} {b:?}"
        );
    }
    let diamond = d.scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == "decide")
        .unwrap();
    assert_eq!(diamond["points"].as_array().unwrap().len(), 4);
    // Fork and join are bars: rectangles that are thin across the flow and long along the cut.
    for id in ["fork1", "join1"] {
        let b = node_rect(&d, id);
        assert!(
            (b.2 - b.0 - 8.).abs() < 1e-6 && (b.3 - b.1 - 48.).abs() < 1e-6,
            "{id}"
        );
    }
}

#[test]
fn entry_do_and_exit_are_the_titled_rows_of_a_state() {
    let d = draw();
    let rows_of = |id: &str| -> Vec<String> {
        d.scene["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .unwrap()["rows"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .map(|r| r["label"].as_str().unwrap().into())
                    .collect()
            })
            .unwrap_or_default()
    };
    // The expected rows come from the model: the state's label (the title, the first row), then the actions in the order entry, do, exit.
    for (id, actions) in d.model["states"].as_object().unwrap() {
        let label = d.graph["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id.as_str())
            .unwrap()["label"]
            .as_str()
            .unwrap()
            .to_string();
        // A container draws its own title (#1161): its rows are the actions only.
        let container = d.graph["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["parentId"] == id.as_str());
        let mut expected = if container { vec![] } else { vec![label] };
        expected.extend(
            ["entry", "do", "exit"]
                .iter()
                .filter_map(|k| actions[k].as_str().map(|a| format!("{k} / {a}"))),
        );
        assert_eq!(rows_of(id), expected, "{id}");
        let n = node_rect(&d, id);
        let node = d.scene["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id.as_str())
            .unwrap();
        for r in node["rows"].as_array().unwrap() {
            let b = rect(&r["bounds"]);
            assert!(b.0 >= n.0 && b.1 >= n.1 && b.2 <= n.2 && b.3 <= n.3, "{id}");
        }
    }
    assert_eq!(rows_of("pack"), Vec::<String>::new());
}

#[test]
fn transition_labels_are_placed_off_every_state() {
    let d = draw();
    let labels = d.scene["labels"].as_array().unwrap();
    let mut expected = 0;
    for (id, t) in d.model["transitions"].as_object().unwrap() {
        let text = [
            t["trigger"].as_str().unwrap_or("").to_string(),
            t["guard"]
                .as_str()
                .map(|g| format!("[{g}]"))
                .unwrap_or_default(),
            t["effect"]
                .as_str()
                .map(|e| format!("/ {e}"))
                .unwrap_or_default(),
        ]
        .iter()
        .filter(|p| !p.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
        if text.is_empty() {
            continue;
        }
        expected += 1;
        let label = labels
            .iter()
            .find(|l| l["id"] == id.as_str())
            .unwrap_or_else(|| panic!("no label for {id}: {text}"));
        assert_eq!(label["text"], text.as_str(), "{id}");
    }
    assert!(expected >= 15);
    assert!(
        d.scene.get("labelsOmitted").is_none(),
        "{}",
        d.scene["labelsOmitted"]
    );
    // A label lies on no state (leaf), and no two labels overlap.
    let leaves: Vec<(String, (f64, f64, f64, f64))> = d.scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["container"] != true)
        .map(|n| (n["id"].as_str().unwrap().to_string(), rect(&n["bounds"])))
        .collect();
    let hit = |a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)| {
        a.0 < b.2 - 0.5 && b.0 < a.2 - 0.5 && a.1 < b.3 - 0.5 && b.1 < a.3 - 0.5
    };
    for l in labels {
        for (id, r) in &leaves {
            assert!(
                !hit(rect(&l["bounds"]), *r),
                "label {} lies on {id}",
                l["id"]
            );
        }
    }
    for (i, a) in labels.iter().enumerate() {
        for b in &labels[i + 1..] {
            assert!(
                !hit(rect(&a["bounds"]), rect(&b["bounds"])),
                "labels {} and {} overlap",
                a["id"],
                b["id"]
            );
        }
    }
}

#[test]
fn a_composite_state_shows_its_rows_under_its_title_and_no_member_overlaps_them() {
    let d = draw();
    let node = d.scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == "processing")
        .unwrap();
    assert_eq!(node["container"], true);
    let labels: Vec<&str> = node["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["entry / startBatch", "exit / closeBatch"]);
    let outer = node_rect(&d, "processing");
    let rows: Vec<_> = node["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| rect(&r["bounds"]))
        .collect();
    for r in &rows {
        // Inside the box, under the title row (the viewer draws the title in the first 36 units).
        assert!(r.0 >= outer.0 && r.2 <= outer.2 && r.3 <= outer.3, "{r:?}");
        assert!(
            r.1 >= outer.1 + 36. - 1e-6,
            "{r:?} under the title of {outer:?}"
        );
    }
    // Every member lies inside the state and below the last row; the lane labels are drawn in the bands, which start there too.
    let below = rows.iter().map(|r| r.3).fold(0., f64::max);
    for n in d.scene["nodes"].as_array().unwrap() {
        if parent_of(&d, n["id"].as_str().unwrap()) == Some("processing") {
            let b = rect(&n["bounds"]);
            assert!(b.1 >= below - 1e-6, "{} overlaps the rows: {b:?}", n["id"]);
        }
    }
    // The same graph without the rows has the same members in the same order: the rows only add room above them.
    let mut options = fixture("state-machine.options.json");
    options["nodeRows"]
        .as_object_mut()
        .unwrap()
        .remove("processing");
    let plain = draw_with(options);
    assert!(
        node_rect(&d, "processing").3 - node_rect(&d, "processing").1
            > node_rect(&plain, "processing").3 - node_rect(&plain, "processing").1
    );
}

/// A transition label wider than a very short edge (adjacent states in a fan) widens the channel between their layers (#1161,
/// `labelRoom`): every label is drawn, on no state and on no other label. Without the option the same graph omits labels.
fn fan(label_room: bool) -> Value {
    let ids = ["a", "b1", "b2", "b3", "b4", "c"];
    let nodes: Vec<Value> = ids
        .iter()
        .map(|id| json!({"id": id, "kind": "state", "label": id, "parentId": null}))
        .collect();
    let mut edges = Vec::new();
    let mut labels = serde_json::Map::new();
    for b in ["b1", "b2", "b3", "b4"] {
        for (s, t) in [("a", b), (b, "c")] {
            let id = format!("{s}{t}");
            edges.push(json!({"id": id, "kind": "transition", "source": s, "target": t}));
            labels.insert(id, json!({"text": "t", "width": 200, "height": 18}));
        }
    }
    let size = json!({"width": 80, "height": 40});
    let sizes: serde_json::Map<String, Value> = ids
        .iter()
        .map(|id| (id.to_string(), size.clone()))
        .collect();
    let graph = json!({"defaultDirection": "lr", "nodes": nodes, "edges": edges});
    let mut options = json!({"nodeSizes": sizes, "edgeLabels": labels});
    if label_room {
        options["labelRoom"] = json!(true);
    }
    let imported = call(json!({"op": "import", "graph": graph, "limit": 50, "options": options}));
    assert_eq!(imported["ok"], true, "{imported}");
    let scene = call(json!({"op": "scene", "snapshot": imported["snapshot"]}));
    scene["scene"].clone()
}

#[test]
fn a_label_wider_than_a_short_edge_is_drawn_off_the_states_and_the_other_labels() {
    assert!(
        fan(false).get("labelsOmitted").is_some(),
        "the case no longer omits labels without the option: pick a harder one"
    );
    let scene = fan(true);
    assert!(
        scene.get("labelsOmitted").is_none(),
        "{}",
        scene["labelsOmitted"]
    );
    let labels = scene["labels"].as_array().unwrap();
    assert_eq!(labels.len(), 8, "{labels:?}");
    let hit = |a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)| {
        a.0 < b.2 - 0.5 && b.0 < a.2 - 0.5 && a.1 < b.3 - 0.5 && b.1 < a.3 - 0.5
    };
    for l in labels {
        for n in scene["nodes"].as_array().unwrap() {
            assert!(
                !hit(rect(&l["bounds"]), rect(&n["bounds"])),
                "label {} on {}",
                l["id"],
                n["id"]
            );
        }
    }
    for (i, a) in labels.iter().enumerate() {
        for b in &labels[i + 1..] {
            assert!(
                !hit(rect(&a["bounds"]), rect(&b["bounds"])),
                "{} and {}",
                a["id"],
                b["id"]
            );
        }
    }
}
