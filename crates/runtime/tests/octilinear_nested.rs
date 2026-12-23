//! Provisional (#1100): the options `octilinearCompact` and `octilinearLinks` on nested octilinear drawings. Requests through
//! `dispatch` on the demo's object (49 nodes, 74 edges, 6 groups, three levels), answers measured by the shared metrics.
//! Without the options the drawing is as before; stars (no groups) and other strategies do not change with them.
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn object(strategy: &str) -> Value {
    let path = format!(
        "{}/../../apps/demo/data/arqlet-object.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut graph: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    // The demo's request (`tour.json`, step `strategies`): free directions, the strategy for every area.
    graph["defaultDirection"] = json!("auto");
    graph["defaultStrategy"] = json!(strategy);
    graph.as_object_mut().unwrap().remove("containerDirections");
    graph
}

/// The options of the drawing before the port and track passes (on by default since 0.21), under the options of the test.
fn before_ports(mut options: Value) -> Value {
    for key in [
        "alignPorts",
        "spreadPorts",
        "separateTracks",
        "keepPortsOffCorners",
    ] {
        options[key] = options.get(key).cloned().unwrap_or(json!(false));
    }
    options
}

fn import(graph: &Value, options: Value) -> Snapshot {
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": 1000, "options": before_ports(options)})
            .to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

/// The area of the box around the root's children, as the drawing's extent.
fn extent_area(s: &Snapshot) -> f64 {
    let roots: Vec<&str> = s
        .graph
        .nodes
        .iter()
        .filter(|n| n.parent_id.is_none())
        .map(|n| n.id.as_str())
        .collect();
    let (mut x1, mut y1) = (0f64, 0f64);
    for id in roots {
        let b = &s.boxes[id];
        x1 = x1.max(b.x + b.width);
        y1 = y1.max(b.y + b.height);
    }
    x1 * y1
}

fn same_drawing(a: &Snapshot, b: &Snapshot) -> bool {
    serde_json::to_string(&(&a.boxes, &a.routes)).unwrap()
        == serde_json::to_string(&(&b.boxes, &b.routes)).unwrap()
}

#[test]
fn compact_groups_lie_near_each_other() {
    let graph = object("octilinear");
    let plain = import(&graph, json!({}));
    let compact = import(&graph, json!({"octilinearCompact": true}));
    // The groups were a cell of the largest group's size apart (6654 x 6651 for the demo's object, measured).
    assert!(
        extent_area(&compact) * 4. < extent_area(&plain),
        "{} against {}",
        extent_area(&compact),
        extent_area(&plain)
    );
    let m = arqlet_layout::published_metrics(&compact).unwrap();
    assert_eq!(m.line_node_hits, 0);
    assert_eq!(m.sibling_overlaps + m.cross_branch_overlaps, 0);
    assert_eq!(m.edges, 74);
    assert!(
        compact.routing_issues.is_empty(),
        "{:?}",
        compact.routing_issues
    );
}

#[test]
fn links_are_drawn_on_the_45_degree_grid_with_fewer_bends() {
    let graph = object("octilinear");
    let both = json!({"octilinearCompact": true, "octilinearLinks": true});
    let plain = arqlet_layout::published_metrics(&import(&graph, json!({}))).unwrap();
    let s = import(&graph, both);
    let m = arqlet_layout::published_metrics(&s).unwrap();
    assert_eq!(m.line_node_hits, 0);
    assert_eq!(m.edges, 74);
    // Measured: 171 bends and 135 crossings before, 108 and 109 after (the links are kept straight where that scores better
    // than the router's tracks).
    assert!(
        m.bends * 3 <= plain.bends * 2,
        "{} against {}",
        m.bends,
        plain.bends
    );
    assert!(
        m.crossings <= plain.crossings,
        "{} against {}",
        m.crossings,
        plain.crossings
    );
    assert!(m.slanted_segments <= 4, "{}", m.slanted_segments);
    // Some links are diagonal now.
    let drawing = arqlet_layout::published_drawing(&s);
    let diagonal = drawing
        .edges
        .iter()
        .flat_map(|e| e.points.windows(2))
        .filter(|w| (w[1].x - w[0].x).abs() > 1e-6 && (w[1].y - w[0].y).abs() > 1e-6)
        .count();
    assert!(diagonal > 30, "{diagonal}");
}

#[test]
fn the_options_leave_stars_and_other_strategies_as_they_were() {
    let both = json!({"octilinearCompact": true, "octilinearLinks": true});
    // Stations without groups: the square lattice stays and the links were already straight or are not in an octilinear area.
    let stars = {
        let mut nodes = vec![];
        let mut edges = vec![];
        for c in 0..4 {
            nodes.push(json!({"id": format!("h{c}"), "kind": "k", "label": "hub"}));
            for l in 0..4 {
                nodes.push(json!({"id": format!("n{c}_{l}"), "kind": "k", "label": "leaf"}));
                edges.push(json!({"id": format!("e{c}_{l}"), "kind": "line", "source": format!("h{c}"), "target": format!("n{c}_{l}")}));
            }
        }
        json!({"nodes": nodes, "edges": edges, "defaultDirection": "auto", "defaultStrategy": "octilinear", "defaultRouting": "straight"})
    };
    assert!(same_drawing(
        &import(&stars, json!({})),
        &import(&stars, both.clone())
    ));
    for strategy in ["none", "organic"] {
        let graph = object(strategy);
        assert!(
            same_drawing(&import(&graph, json!({})), &import(&graph, both.clone())),
            "{strategy}"
        );
    }
}

#[test]
fn an_authored_routing_style_wins_over_the_links_option() {
    let mut graph = object("octilinear");
    graph["defaultRouting"] = json!("orthogonal");
    let plain = import(&graph, json!({}));
    let linked = import(&graph, json!({"octilinearLinks": true}));
    assert!(same_drawing(&plain, &linked));
}

/// Dense views (#1100 follow-up): the links are chosen per area and per edge against the channel router's routes of the same
/// placement, so crossings never rise above the drawing without the option (and the hits stay 0).
#[test]
fn links_never_add_crossings_to_the_same_placement() {
    let graph = object("octilinear");
    for options in [
        json!({"octilinearLinks": true}),
        json!({"octilinearCompact": true, "octilinearLinks": true}),
    ] {
        let base_options = if options["octilinearCompact"] == true {
            json!({"octilinearCompact": true})
        } else {
            json!({})
        };
        let plain = arqlet_layout::published_metrics(&import(&graph, base_options)).unwrap();
        let linked = arqlet_layout::published_metrics(&import(&graph, options)).unwrap();
        assert!(linked.crossings <= plain.crossings, "{linked:?} {plain:?}");
        assert_eq!(linked.line_node_hits, 0);
    }
}
