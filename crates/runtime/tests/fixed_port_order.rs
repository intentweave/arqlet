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
    let n = groups * per;
    let before = side == "left";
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
    json!({"nodes": nodes, "edges": edges, "ports": ports, "edgePorts": bound, "defaultDirection": "lr"})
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
    let g = graph(groups, per, side, container);
    let label = format!("{groups}x{per} {side} container={container}");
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
