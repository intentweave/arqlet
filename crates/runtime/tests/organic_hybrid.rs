//! Provisional (ADR 0056): `organicMethod: "auto"` places a dense fresh organic area constructively and leaves a sparse one
//! to the stress, unchanged, and the answer says which ran.
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

/// A dense organic view from a fixed generator: `nodes` nodes, `edges` links to a node 1 to 12 places on.
fn dense(nodes: usize, edges: usize) -> Value {
    let mut s: u64 = 722;
    let mut next = |n: usize| {
        s = (s * 1103515245 + 12345) % 2147483648;
        ((s * n as u64) / 2147483648) as usize
    };
    let ns: Vec<Value> = (0..nodes)
        .map(|i| json!({"id": format!("q{i}"), "kind": "entity", "label": format!("Q{i}")}))
        .collect();
    let es: Vec<Value> = (0..edges)
        .map(|i| {
            let a = next(nodes);
            let b = (a + 1 + next(12)) % nodes;
            json!({"id": format!("r{i}"), "kind": "link", "source": format!("q{a}"), "target": format!("q{b}")})
        })
        .collect();
    json!({"nodes": ns, "edges": es, "defaultStrategy": "organic"})
}

/// Two containers of `nodes` dense children each (and `edges` links inside each), side by side in an organic root.
fn nested(nodes: usize, edges: usize) -> Value {
    let mut ns = vec![
        json!({"id": "left", "kind": "group", "label": "Left"}),
        json!({"id": "right", "kind": "group", "label": "Right"}),
    ];
    let mut es = Vec::new();
    for (k, side) in ["left", "right"].into_iter().enumerate() {
        let inner = dense(nodes, edges);
        for n in inner["nodes"].as_array().unwrap() {
            let mut n = n.clone();
            n["id"] = json!(format!("{side}-{}", n["id"].as_str().unwrap()));
            n["parentId"] = json!(side);
            ns.push(n);
        }
        for e in inner["edges"].as_array().unwrap() {
            es.push(
                json!({"id": format!("{side}-{}", e["id"].as_str().unwrap()), "kind": "link",
                "source": format!("{side}-{}", e["source"].as_str().unwrap()),
                "target": format!("{side}-{}", e["target"].as_str().unwrap())}),
            );
        }
        let _ = k;
    }
    json!({"nodes": ns, "edges": es, "defaultStrategy": "organic"})
}

fn advisor() -> Value {
    serde_json::from_str(include_str!(
        "../../../examples/fixtures/organic-advisor-200.json"
    ))
    .unwrap()
}

fn import(graph: &Value, options: Value, threads: usize) -> Snapshot {
    let limit = graph["nodes"].as_array().unwrap().len();
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": limit, "scene": false, "options": options, "threads": threads})
            .to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

fn says(s: &Snapshot) -> Vec<&String> {
    s.layout_diagnostics
        .iter()
        .filter(|d| d.starts_with("organicMethod auto (final attempt):"))
        .collect()
}

#[test]
fn auto_is_written_only_when_set() {
    let defaults = serde_json::to_value(arqlet_model::LayoutOptions::default()).unwrap();
    assert!(defaults.get("organicMethod").is_none());
    let set: arqlet_model::LayoutOptions =
        serde_json::from_value(json!({"organicMethod": "auto"})).unwrap();
    assert_eq!(serde_json::to_value(set).unwrap()["organicMethod"], "auto");
}

#[test]
fn a_dense_area_is_placed_constructively_and_the_answer_says_so() {
    let graph = dense(120, 300);
    let auto = import(&graph, json!({"organicMethod": "auto"}), 1);
    assert_eq!(
        says(&auto),
        ["organicMethod auto (final attempt): 1 organic areas placed constructively, 0 with the stress"]
    );
    let constructive = import(&graph, json!({"organicMethod": "constructive"}), 1);
    assert_eq!(auto.boxes, constructive.boxes);
    assert!(
        auto.geometry_issues.is_empty(),
        "{:?}",
        auto.geometry_issues
    );
    assert_eq!(
        arqlet_layout::published_metrics(&auto)
            .unwrap()
            .line_node_hits,
        0
    );
    assert_eq!(auto.graph.edges.len(), 300);
}

/// A connected sparse area of 150 children: a ring with a chord every ten places (1.1 links per child, one component).
fn sparse_ring() -> Value {
    sparse_ring_of(150)
}

fn sparse_ring_of(n: usize) -> Value {
    let ns: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("q{i}"), "kind": "entity", "label": format!("Q{i}")}))
        .collect();
    let mut es: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("r{i}"), "kind": "link", "source": format!("q{i}"), "target": format!("q{}", (i + 1) % n)}))
        .collect();
    for i in (0..n).step_by(10) {
        es.push(json!({"id": format!("x{i}"), "kind": "link", "source": format!("q{i}"), "target": format!("q{}", (i + 40) % n)}));
    }
    json!({"nodes": ns, "edges": es, "defaultStrategy": "organic"})
}

#[test]
fn a_sparse_connected_area_keeps_the_default_drawing() {
    let graph = sparse_ring();
    let default = import(&graph, json!({}), 1);
    let auto = import(&graph, json!({"organicMethod": "auto"}), 1);
    assert_eq!(
        says(&auto),
        ["organicMethod auto (final attempt): 0 organic areas placed constructively, 1 with the stress"]
    );
    assert_eq!(auto.boxes, default.boxes);
    assert_eq!(auto.geometry_issues.len(), default.geometry_issues.len());
    assert_eq!(
        serde_json::to_string(&auto.routes).unwrap(),
        serde_json::to_string(&default.routes).unwrap()
    );
    assert!(says(&default).is_empty());
}

#[test]
fn a_sparse_area_in_many_components_is_placed_constructively() {
    // The advisor fixture: 200 children, 161 components. The default leaves geometry issues and line-node hits.
    let graph = advisor();
    let default = import(&graph, json!({}), 1);
    let auto = import(&graph, json!({"organicMethod": "auto"}), 1);
    assert_eq!(
        says(&auto),
        ["organicMethod auto (final attempt): 1 organic areas placed constructively, 0 with the stress"]
    );
    let constructive = import(&graph, json!({"organicMethod": "constructive"}), 1);
    assert_eq!(auto.boxes, constructive.boxes);
    assert!(
        auto.geometry_issues.is_empty(),
        "{:?}",
        auto.geometry_issues
    );
    let (a, d) = (
        arqlet_layout::published_metrics(&auto).unwrap(),
        arqlet_layout::published_metrics(&default).unwrap(),
    );
    assert_eq!(a.line_node_hits, 0);
    assert!(a.line_node_hits <= d.line_node_hits);
    // Area per node box not worse than the default's by more than 25 % (measured: 2.4 against 2.8).
    assert!(area_per_box(&auto) <= 1.25 * area_per_box(&default));
}

#[test]
fn auto_is_identical_for_any_thread_count() {
    let graph = dense(120, 300);
    let one = import(&graph, json!({"organicMethod": "auto"}), 1);
    let four = import(&graph, json!({"organicMethod": "auto"}), 4);
    assert_eq!(one.boxes, four.boxes);
    assert_eq!(
        serde_json::to_string(&one.routes).unwrap(),
        serde_json::to_string(&four.routes).unwrap()
    );
}

#[test]
fn nested_containers_are_decided_area_by_area() {
    let graph = nested(110, 260);
    let auto = import(&graph, json!({"organicMethod": "auto"}), 1);
    assert_eq!(
        says(&auto),
        ["organicMethod auto (final attempt): 2 organic areas placed constructively, 1 with the stress"]
    );
    assert!(
        auto.geometry_issues.is_empty(),
        "{:?}",
        auto.geometry_issues
    );
}

/// Many small components: `chains` chains of `len` nodes, then `singles` isolated nodes, and a few parallel links, loops and
/// a reversed link (ADR 0056, component packing).
fn components(chains: usize, len: usize, singles: usize) -> Value {
    let mut ns = Vec::new();
    let mut es = Vec::new();
    for c in 0..chains {
        for k in 0..len {
            ns.push(
                json!({"id": format!("c{c}-{k}"), "kind": "entity", "label": format!("C{c} {k}")}),
            );
            if k > 0 {
                es.push(json!({"id": format!("e{c}-{k}"), "kind": "link", "source": format!("c{c}-{k}"), "target": format!("c{c}-{}", k - 1)}));
            }
        }
        if c % 7 == 0 {
            es.push(json!({"id": format!("p{c}"), "kind": "link", "source": format!("c{c}-1"), "target": format!("c{c}-0")}));
            es.push(json!({"id": format!("l{c}"), "kind": "link", "source": format!("c{c}-0"), "target": format!("c{c}-0")}));
        }
    }
    for s in 0..singles {
        ns.push(json!({"id": format!("s{s}"), "kind": "entity", "label": format!("S{s}")}));
    }
    json!({"nodes": ns, "edges": es, "defaultStrategy": "organic"})
}

/// Bounding box of the boxes over the sum of the box areas: the area per node box (the records' column, up to the mean box).
fn area_per_box(s: &Snapshot) -> f64 {
    let b: Vec<_> = s.boxes.values().collect();
    let (x0, y0) = b
        .iter()
        .fold((f64::MAX, f64::MAX), |a, r| (a.0.min(r.x), a.1.min(r.y)));
    let (x1, y1) = b.iter().fold((f64::MIN, f64::MIN), |a, r| {
        (a.0.max(r.x + r.width), a.1.max(r.y + r.height))
    });
    (x1 - x0) * (y1 - y0) / b.iter().map(|r| r.width * r.height).sum::<f64>()
}

#[test]
fn many_components_are_packed_without_overlaps_and_with_complete_routes() {
    let graph = components(40, 3, 30);
    let n = graph["nodes"].as_array().unwrap().len();
    let snap = import(&graph, json!({"organicMethod": "constructive"}), 1);
    assert_eq!(snap.boxes.len(), n);
    assert!(
        snap.geometry_issues.is_empty(),
        "{:?}",
        snap.geometry_issues
    );
    let m = arqlet_layout::published_metrics(&snap).unwrap();
    assert_eq!(m.line_node_hits, 0);
    // Every edge has a route that runs from its source to its target (logical direction kept, also for the reversed link).
    for e in &snap.graph.edges {
        let r = snap
            .routes
            .iter()
            .find(|r| r.id == e.id)
            .unwrap_or_else(|| panic!("no route for {}", e.id));
        let near = |p: &arqlet_model::Point, id: &str| {
            let b = &snap.boxes[id];
            p.x >= b.x - 2.
                && p.x <= b.x + b.width + 2.
                && p.y >= b.y - 2.
                && p.y <= b.y + b.height + 2.
        };
        let target = e.target.as_deref().unwrap();
        if e.source != target {
            assert!(
                near(r.points.first().unwrap(), &e.source),
                "{} starts away from its source",
                e.id
            );
            assert!(
                near(r.points.last().unwrap(), target),
                "{} ends away from its target",
                e.id
            );
        }
    }
    // The component rectangles are packed: the area is bounded (the unpacked placement took 17 to 24 times on such inputs).
    let a = area_per_box(&snap);
    assert!(a <= AREA_BOUND, "area per node box {a}");
}

/// The bound stated for a multi-component input: the area per node box of a packed placement (the default: about 3).
const AREA_BOUND: f64 = 4.0;

#[test]
fn many_components_give_the_same_answer_for_any_thread_count() {
    let graph = components(40, 3, 30);
    let one = import(&graph, json!({"organicMethod": "constructive"}), 1);
    let four = import(&graph, json!({"organicMethod": "constructive"}), 4);
    assert_eq!(one.boxes, four.boxes);
    assert_eq!(
        serde_json::to_string(&one.routes).unwrap(),
        serde_json::to_string(&four.routes).unwrap()
    );
}

// ---- Port sides by grid direction (ADR 0056, #398) ----

fn side_of(s: &Snapshot, edge: &str, endpoint: &str) -> arqlet_model::PortSide {
    s.resolved_ports
        .iter()
        .find(|p| p.edge_id == edge && p.endpoint == endpoint)
        .unwrap_or_else(|| panic!("no {endpoint} port for {edge}"))
        .side
}

#[test]
fn only_children_placed_on_a_grid_carry_cells_and_the_field_is_omitted_otherwise() {
    let graph = dense(120, 300);
    let constructive = import(&graph, json!({"organicMethod": "constructive"}), 1);
    assert_eq!(constructive.organic_grids.len(), 120);
    assert!(serde_json::to_value(&constructive).unwrap()["organicGrids"].is_object());
    // The default, `reserved`, and the stress under `auto` never carry cells; the key is not written.
    for options in [json!({}), json!({"organicMethod": "auto"})] {
        let graph = if options == json!({}) {
            dense(120, 300)
        } else {
            sparse_ring()
        };
        let s = import(&graph, options, 1);
        assert!(s.organic_grids.is_empty());
        assert!(serde_json::to_value(&s)
            .unwrap()
            .get("organicGrids")
            .is_none());
    }
    // A nested container's stress area has none, its dense sibling has (auto decides area by area).
    let mixed = import(&nested(110, 260), json!({"organicMethod": "auto"}), 1);
    assert_eq!(mixed.organic_grids.len(), 220);
    assert!(mixed
        .organic_grids
        .keys()
        .all(|id| id.starts_with("left-") || id.starts_with("right-")));
}

/// Every edge between two cells of one group has the sides the grid asks for; returns the numbers of edges that ask for
/// top and bottom, for left and right, and for the facing sides.
fn assert_sides_follow_cells(s: &Snapshot) -> (usize, usize, usize) {
    use arqlet_model::PortSide::*;
    let (mut vertical, mut horizontal, mut kept) = (0, 0, 0);
    for e in &s.graph.edges {
        let (a, b) = (
            s.organic_grids[&e.source],
            s.organic_grids[e.target.as_deref().unwrap()],
        );
        if a[0] != b[0] {
            continue;
        }
        let (dr, dc) = (a[1].abs_diff(b[1]), a[2].abs_diff(b[2]));
        let (from, to) = (side_of(s, &e.id, "source"), side_of(s, &e.id, "target"));
        if dr <= 1 && dc >= 2 {
            vertical += 1;
            assert!(
                matches!(from, Top | Bottom) && matches!(to, Top | Bottom),
                "{} {from:?} {to:?}",
                e.id
            );
        } else if dc <= 1 && dr >= 2 {
            horizontal += 1;
            assert!(
                matches!(from, Left | Right) && matches!(to, Left | Right),
                "{} {from:?} {to:?}",
                e.id
            );
        } else {
            kept += 1;
        }
    }
    (vertical, horizontal, kept)
}

#[test]
fn ports_between_cells_of_a_group_face_along_the_grid() {
    let s = import(
        &dense(120, 300),
        json!({"organicMethod": "constructive"}),
        1,
    );
    let (vertical, horizontal, kept) = assert_sides_follow_cells(&s);
    assert!(
        vertical > 0 && horizontal > 0 && kept > 0,
        "{vertical} {horizontal} {kept}"
    );
    assert!(s.geometry_issues.is_empty());
    assert_eq!(
        arqlet_layout::published_metrics(&s).unwrap().line_node_hits,
        0
    );
}

#[test]
fn the_cells_survive_the_snapshot_and_a_patch() {
    let graph = dense(120, 300);
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": 120, "scene": false, "options": {"organicMethod": "constructive"}}).to_string(),
    ))
    .unwrap();
    let before: Snapshot = serde_json::from_value(r["snapshot"].clone()).unwrap();
    // The snapshot written and read again keeps them; one written without the field loads (an older snapshot).
    let again: Snapshot = serde_json::from_str(&serde_json::to_string(&before).unwrap()).unwrap();
    assert_eq!(again.organic_grids, before.organic_grids);
    let mut old = r["snapshot"].clone();
    old.as_object_mut().unwrap().remove("organicGrids");
    assert!(serde_json::from_value::<Snapshot>(old)
        .unwrap()
        .organic_grids
        .is_empty());
    // A patch that adds a node and a link lays the area out again (a new node has no place to start from): the cells are
    // those of the new drawing, for all 121 children, and the ports follow them.
    let p: Value = serde_json::from_str(&dispatch(
        &json!({"op": "patch", "snapshot": r["snapshot"], "scene": false,
        "expectedRevision": r["snapshot"]["revision"], "expectedLayoutVersion": r["snapshot"]["layoutVersion"],
        "patch": {"nodes": [{"id": "zz", "kind": "entity", "label": "ZZ"}],
        "edges": [{"id": "ezz", "kind": "link", "source": "zz", "target": "q3"}]}})
        .to_string(),
    ))
    .unwrap();
    assert_eq!(p["ok"], true, "{p}");
    let after: Snapshot = serde_json::from_value(p["snapshot"].clone()).unwrap();
    assert_eq!(after.organic_grids.len(), 121);
    assert!(after.organic_grids.contains_key("zz"));
    let (vertical, horizontal, _) = assert_sides_follow_cells(&after);
    assert!(vertical > 0 && horizontal > 0);
    assert!(
        after.geometry_issues.is_empty(),
        "{:?}",
        after.geometry_issues
    );
}

#[test]
fn a_declared_port_keeps_its_side_and_a_turned_block_has_no_cell() {
    let mut graph = dense(120, 300);
    // q5 has a declared port on its left side, and the first edge of q5 ends in it.
    let e = graph["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["target"] == "q5")
        .unwrap()["id"]
        .clone();
    graph["ports"] = json!([{"id": "q5-in", "nodeId": "q5", "side": "left", "offset": 0.5}]);
    graph["edgePorts"] = json!([{"edgeId": e, "targetPort": "q5-in"}]);
    let s = import(&graph, json!({"organicMethod": "constructive"}), 1);
    let declared = s
        .resolved_ports
        .iter()
        .find(|p| p.explicit && p.node_id == "q5")
        .expect("the declared port is resolved");
    assert_eq!(declared.side, arqlet_model::PortSide::Left);
    assert!(s.geometry_issues.is_empty(), "{:?}", s.geometry_issues);
    // A block with an orientation lies in a ranked area: an organic area refuses it, so no turned block has a cell (the
    // placement leaves such a node out of the grid besides).
    let turned = json!({"op": "import", "graph": graph, "limit": 120, "scene": false,
        "options": {"organicMethod": "constructive", "nodeOrientation": {"q7": {"rotate": 90}}}});
    let r: Value = serde_json::from_str(&dispatch(&turned.to_string())).unwrap();
    assert_eq!(r["ok"], false);
    assert!(
        r["error"]
            .as_str()
            .unwrap()
            .contains("not laid out in ranks"),
        "{r}"
    );
}

#[test]
fn the_grid_sides_are_the_same_for_one_and_four_threads() {
    let graph = dense(120, 300);
    let one = import(&graph, json!({"organicMethod": "constructive"}), 1);
    let four = import(&graph, json!({"organicMethod": "constructive"}), 4);
    assert_eq!(one.organic_grids, four.organic_grids);
    assert_eq!(
        serde_json::to_string(&one.resolved_ports).unwrap(),
        serde_json::to_string(&four.resolved_ports).unwrap()
    );
}

// ---- Shapes the review of the component packing asked for (#398) ----

fn assert_valid_and_complete(s: &Snapshot, nodes: usize) {
    assert_eq!(s.boxes.len(), nodes);
    assert!(s.geometry_issues.is_empty(), "{:?}", s.geometry_issues);
    assert_eq!(
        arqlet_layout::published_metrics(s).unwrap().line_node_hits,
        0
    );
    for e in &s.graph.edges {
        assert!(
            s.routes.iter().any(|r| r.id == e.id),
            "no route for {}",
            e.id
        );
    }
}

#[test]
fn a_container_inside_an_area_of_many_components_is_packed_with_the_rest() {
    let mut graph = components(30, 3, 40);
    let ns = graph["nodes"].as_array_mut().unwrap();
    ns.push(json!({"id": "box", "kind": "group", "label": "Box"}));
    for k in 0..12 {
        ns.push(json!({"id": format!("in{k}"), "kind": "entity", "label": format!("In{k}"), "parentId": "box"}));
    }
    let es = graph["edges"].as_array_mut().unwrap();
    for k in 1..12 {
        es.push(json!({"id": format!("ie{k}"), "kind": "link", "source": format!("in{k}"), "target": format!("in{}", k - 1)}));
    }
    // One link from a chain into the container: the area's links are lifted to the container.
    es.push(json!({"id": "out", "kind": "link", "source": "c0-0", "target": "in3"}));
    let n = graph["nodes"].as_array().unwrap().len();
    for options in [
        json!({"organicMethod": "constructive"}),
        json!({"organicMethod": "auto"}),
    ] {
        let s = import(&graph, options, 1);
        assert_valid_and_complete(&s, n);
    }
}

#[test]
fn one_very_long_component_and_many_small_ones_are_packed() {
    // A path of 150 nodes (a component as wide or as tall as its groups lie in a line) with 30 chains of 3 and 30 isolated nodes.
    let mut graph = components(30, 3, 30);
    let ns = graph["nodes"].as_array_mut().unwrap();
    for k in 0..150 {
        ns.push(json!({"id": format!("long{k}"), "kind": "entity", "label": format!("L{k}")}));
    }
    let es = graph["edges"].as_array_mut().unwrap();
    for k in 1..150 {
        es.push(json!({"id": format!("le{k}"), "kind": "link", "source": format!("long{k}"), "target": format!("long{}", k - 1)}));
    }
    let n = graph["nodes"].as_array().unwrap().len();
    let s = import(&graph, json!({"organicMethod": "constructive"}), 1);
    assert_valid_and_complete(&s, n);
    assert!(area_per_box(&s) <= 2. * AREA_BOUND, "{}", area_per_box(&s));
}

#[test]
fn one_large_sparse_component_with_a_tenth_isolated_children() {
    // 180 children in a ring with a chord every ten places and 20 isolated ones: the many-components rule takes it (21
    // components in 200 children). Measured against the stress path (ADR 0056 record, #398): the same views have 0 hits both
    // ways and 4 times the default's crossings (144 against 34) at less than half its area (6.2 against 14.5); with a chord
    // every five places the stress leaves 28 hits where this has 0.
    let mut graph = sparse_ring_of(180);
    {
        let ns = graph["nodes"].as_array_mut().unwrap();
        for k in 0..20 {
            ns.push(json!({"id": format!("iso{k}"), "kind": "entity", "label": format!("I{k}")}));
        }
    }
    let n = graph["nodes"].as_array().unwrap().len();
    let auto = import(&graph, json!({"organicMethod": "auto"}), 1);
    assert_eq!(n, 200);
    assert_eq!(
        says(&auto),
        ["organicMethod auto (final attempt): 1 organic areas placed constructively, 0 with the stress"]
    );
    assert_valid_and_complete(&auto, n);
}
