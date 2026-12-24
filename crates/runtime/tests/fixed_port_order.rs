//! Provisional (#1136), the option `orderByFixedPorts`: a node whose ports are declared with a side and an offset has its
//! ports in a fixed order, so the crossing reduction orders the neighbouring layer by those positions. Requests and answers
//! through `dispatch`. A column of sources feeds the fixed ports of one box in another order than the ids; a planar order
//! exists, so no crossing may remain. The default is off and writes no option.
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn import(graph: &Value, options: Value) -> Snapshot {
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": 200, "options": options}).to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

/// `groups` outer nodes of `per` edges each (one edge per fixed port when `per` is 1, a fan-out of `per` ports otherwise) at
/// a box `box` whose ports lie on `side` (`left` with the outer nodes before it, `right` with them after it); the places of
/// the ports are a fixed permutation of the ids. `container`: the box is an expanded container with one child.
fn graph(groups: usize, per: usize, side: &str, container: bool) -> Value {
    graph_in(groups, per, side, container, "lr", side == "left")
}

/// `graph` in the flow `direction`; `before`: the outer nodes are the sources (the box's ports are on its entering side).
fn graph_in(
    groups: usize,
    per: usize,
    side: &str,
    container: bool,
    direction: &str,
    before: bool,
) -> Value {
    let n = groups * per;
    let mut nodes = vec![
        json!({"id": "box", "kind": if container {"c"} else {"n"}, "label": "box", "parentId": null}),
    ];
    if container {
        nodes.push(json!({"id": "inner", "kind": "n", "label": "inner", "parentId": "box"}));
    }
    let (mut edges, mut ports, mut bound) = (vec![], vec![], vec![]);
    for g in 0..groups {
        let id = format!("n{g:02}");
        nodes.push(json!({"id": id, "kind": "n", "label": id, "parentId": null}));
        // The place of the group's block among the ports: 7 is coprime to every group count used, a scrambled order.
        let place = (g * 7 + 3) % groups;
        for k in 0..per {
            let (e, p) = (format!("e{g:02}-{k}"), format!("p{g:02}-{k}"));
            let slot = place * per + k;
            let (source, target) = if before {
                (id.as_str(), "box")
            } else {
                ("box", id.as_str())
            };
            edges.push(json!({"id": e, "kind": "k", "source": source, "target": target}));
            ports.push(json!({"id": p, "nodeId": "box", "side": side, "offset": (slot as f64 + 1.) / (n as f64 + 1.)}));
            bound.push(if before {
                json!({"edgeId": e, "targetPort": p})
            } else {
                json!({"edgeId": e, "sourcePort": p})
            });
        }
    }
    json!({"nodes": nodes, "edges": edges, "ports": ports, "edgePorts": bound, "defaultDirection": direction})
}

fn on() -> Value {
    json!({"orderByFixedPorts": true})
}

/// (shared-endpoint crossings, crossings, bends, line-node hits, geometry issues, edges drawn)
fn quality(graph: &Value, options: Value) -> (usize, usize, usize, usize, usize, usize) {
    let s = import(graph, options);
    let m = arqlet_layout::published_metrics(&s).unwrap();
    (
        m.shared_endpoint_crossings as usize,
        m.crossings as usize,
        m.bends as usize,
        m.line_node_hits as usize,
        s.geometry_issues.len(),
        s.routes.len(),
    )
}

fn check(groups: usize, per: usize, side: &str, container: bool) {
    check_graph(
        graph(groups, per, side, container),
        groups,
        per,
        container,
        &format!("{groups}x{per} {side} container={container}"),
    );
}

fn check_graph(g: Value, groups: usize, per: usize, container: bool, label: &str) {
    let (shared_off, crossings_off, bends_off, _, _, _) = quality(&g, json!({}));
    // A plain node with declared ports already gets its column in their order; an open container does not.
    assert!(
        !container || shared_off + crossings_off > 0,
        "{label}: the default has no crossing to remove"
    );
    let (shared, crossings, bends, hits, issues, routes) = quality(&g, on());
    assert_eq!(
        (shared, crossings),
        (0, 0),
        "{label}: off had {crossings_off}"
    );
    assert!(bends <= bends_off, "{label}: {bends} > {bends_off}");
    assert_eq!((hits, issues, routes), (0, 0, groups * per), "{label}");
}

#[test]
fn a_column_of_sources_follows_the_fixed_ports_of_a_box() {
    check(12, 1, "left", false);
}

#[test]
fn a_column_of_sources_follows_the_fixed_ports_of_an_open_container() {
    check(12, 1, "left", true);
}

#[test]
fn a_fan_out_to_adjacent_fixed_ports_stays_planar() {
    check(5, 3, "left", false);
}

#[test]
fn the_targets_after_a_box_follow_its_fixed_east_ports() {
    check(12, 1, "right", false);
    check(12, 1, "right", true);
}

#[test]
fn the_option_is_off_by_default_and_not_written() {
    let s = import(&graph(4, 1, "left", false), json!({}));
    assert!(!s.options.order_by_fixed_ports);
    assert!(serde_json::to_value(&s.options)
        .unwrap()
        .get("orderByFixedPorts")
        .is_none());
    assert!(
        import(&graph(4, 1, "left", false), on())
            .options
            .order_by_fixed_ports
    );
}

/// The side of the box that faces the outer nodes in each flow, with `before` (the outer nodes are the sources).
fn facing(direction: &str, before: bool) -> &'static str {
    match (direction, before) {
        ("lr", true) | ("rl", false) => "left",
        ("lr", false) | ("rl", true) => "right",
        ("tb", true) | ("bt", false) => "top",
        _ => "bottom",
    }
}

#[test]
#[ignore = "#1212: reversed flows with ports need single pass"]
fn reversed_flows_follow_the_fixed_ports_too() {
    for direction in ["rl", "tb", "bt"] {
        for before in [true, false] {
            let side = facing(direction, before);
            check_graph(
                graph_in(12, 1, side, true, direction, before),
                12,
                1,
                true,
                &format!("{direction} {side} before={before}"),
            );
        }
    }
}

/// The ports of the box declared in a block frame turned by `rotate`/`mirror` (lr, outer nodes before the box: the scene side
/// is left): the declared side and offset that the turn maps to the scene's left side at the offset the graph gave.
fn turned_frame(g: &mut Value, orientation: Value) {
    let (side, flip) = match (
        orientation["rotate"].as_u64().unwrap_or(0),
        orientation["mirror"] == true,
    ) {
        (0, true) => ("right", false),
        (90, false) => ("bottom", false),
        (180, false) => ("right", true),
        (270, false) => ("top", true),
        other => panic!("{other:?}"),
    };
    for p in g["ports"].as_array_mut().unwrap() {
        p["side"] = json!(side);
        if flip {
            p["offset"] = json!(1. - p["offset"].as_f64().unwrap());
        }
    }
}

fn rows(n: usize) -> Value {
    json!((0..n)
        .map(
            |k| json!({"id": format!("r{k}"), "label": format!("r{k}"), "width": 80, "height": 20})
        )
        .collect::<Vec<_>>())
}

/// Back edges in a positive flow: the edges enter the box by its trailing side (`orientationBackEdges`).
#[test]
fn back_edges_into_the_trailing_ports_follow_the_fixed_order() {
    for container in [false, true] {
        let mut g = graph_in(12, 1, "right", container, "lr", true);
        g["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "z", "kind": "n", "label": "z", "parentId": null}));
        let opts = json!({"orientationBackEdges": true, "nodeOrientation": {"z": {"rotate": 0}}});
        let (shared_off, crossings_off, bends_off, ..) = quality(&g, opts.clone());
        let mut on_opts = opts;
        on_opts["orderByFixedPorts"] = json!(true);
        let (shared, crossings, bends, hits, issues, routes) = quality(&g, on_opts);
        assert!(
            !container || shared_off > 0,
            "the default has nothing to remove"
        );
        assert_eq!((shared, crossings, hits, issues, routes), (0, 0, 0, 0, 12));
        assert!(bends <= bends_off && crossings_off == 0);
    }
}

/// `nodeOrientation` on a plain node (a container refuses one): the ports are declared in the node's own frame and the
/// scene's order is the default's already, and stays so with the option on.
#[test]
fn a_turned_box_keeps_its_ports_in_order() {
    for o in [
        json!({"mirror": true}),
        json!({"rotate": 90}),
        json!({"rotate": 180}),
        json!({"rotate": 270}),
    ] {
        let mut g = graph_in(12, 1, "left", false, "lr", true);
        turned_frame(&mut g, o.clone());
        let opts = json!({"nodeOrientation": {"box": o}});
        let off = quality(&g, opts.clone());
        let mut on_opts = opts;
        on_opts["orderByFixedPorts"] = json!(true);
        let on = quality(&g, on_opts);
        assert_eq!((on.0, on.1, on.3, on.4, on.5), (0, 0, 0, 0, 12));
        assert!(on.2 <= off.2 && off.0 + off.1 == 0);
    }
}

/// Row ports (ADR 0011): the port is at the middle of its row, so the rows give the order.
#[test]
fn row_ports_follow_their_rows() {
    for container in [false, true] {
        let mut g = graph_in(12, 1, "left", container, "lr", true);
        for p in g["ports"].as_array_mut().unwrap() {
            let slot = (p["offset"].as_f64().unwrap() * 13. - 1.).round() as usize;
            p["row"] = json!(format!("r{slot}"));
        }
        let opts = json!({"nodeRows": {"box": rows(12)}});
        let off = quality(&g, opts.clone());
        let mut on_opts = opts;
        on_opts["orderByFixedPorts"] = json!(true);
        let on = quality(&g, on_opts);
        assert!(!container || off.0 > 0, "container={container}: {off:?}");
        assert_eq!(
            (on.0, on.1, on.3, on.4, on.5),
            (0, 0, 0, 0, 12),
            "container={container}"
        );
        assert!(on.2 <= off.2);
    }
}

/// One source into three ports of an open container: its own edges share the source end and must not cross.
#[test]
fn a_fan_out_into_an_open_container_does_not_cross_at_the_source() {
    let mut g = graph(1, 3, "left", true);
    // The three ports in the reverse of the edges' order.
    for (k, p) in g["ports"].as_array_mut().unwrap().iter_mut().enumerate() {
        p["offset"] = json!(0.8 - 0.3 * k as f64);
    }
    let off = quality(&g, json!({}));
    let on = quality(&g, on());
    assert!(on.0 <= off.0 && on.1 == 0, "{off:?} {on:?}");
    assert_eq!((on.0, on.3, on.4, on.5), (0, 0, 0, 3), "{off:?} {on:?}");
}

/// The issue's case: five sources, each into three ports of an open container: 45 shared-endpoint crossings by default. The
/// order of the ports at each source now follows the container's ports; 10 remain, in the order of the vertical tracks of
/// one channel (a router building block, not the rank order or the port order; #1192).
#[test]
fn fans_out_into_an_open_container_cross_less_at_their_sources() {
    let g = graph(5, 3, "left", true);
    let off = quality(&g, json!({}));
    let on = quality(&g, on());
    assert_eq!(off.0, 45);
    assert!(on.0 <= 10 && on.1 == 0 && on.2 <= off.2, "{off:?} {on:?}");
    assert_eq!((on.3, on.4, on.5), (0, 0, 15));
}
