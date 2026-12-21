//! Provisional (#1021, on by default since 0.20): the order of the ports at a node inside a container of another axis than its parent, with the option
//! `borderOrderByPeers`. Requests and answers through `dispatch`. The peers outside lie in one rank, their ids in another
//! order than their places; the edges that enter the container at one node must not cross at that node. The default is
//! on and writes no option; `false` is written.
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn import(graph: &Value, options: Value) -> Snapshot {
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": 150, "options": options}).to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

/// A container `dc` of flow `parent` holding `peers` and a container `vlan` of flow `inner` with a node `sw` and three hosts;
/// every peer has an edge to `sw`. `extra` are further edges (source, target) among the peers and `dc`'s children.
fn fan_in(peers: &[&str], parent: &str, inner: &str, extra: &[(&str, &str)]) -> Value {
    let mut nodes = vec![json!({"id": "dc", "kind": "c", "label": "dc", "parentId": null})];
    for p in peers {
        nodes.push(json!({"id": p, "kind": "n", "label": p, "parentId": "dc"}));
    }
    nodes.push(json!({"id": "vlan", "kind": "c", "label": "vlan", "parentId": "dc"}));
    nodes.push(json!({"id": "sw", "kind": "n", "label": "sw", "parentId": "vlan"}));
    let mut edges = vec![];
    for i in 0..3 {
        nodes.push(
            json!({"id": format!("h{i}"), "kind": "n", "label": format!("h{i}"), "parentId": "vlan"}),
        );
        edges.push(
            json!({"id": format!("o{i}"), "kind": "k", "source": "sw", "target": format!("h{i}")}),
        );
    }
    for p in peers {
        edges.push(json!({"id": format!("in-{p}"), "kind": "k", "source": p, "target": "sw"}));
    }
    for (a, b) in extra {
        edges.push(json!({"id": format!("x-{a}-{b}"), "kind": "k", "source": a, "target": b}));
    }
    json!({"nodes": nodes, "edges": edges, "defaultDirection": parent,
        "containerDirections": {"dc": parent, "vlan": inner}})
}

fn quality(graph: &Value, options: Value) -> (usize, usize, usize, usize, usize) {
    let s = import(graph, options);
    let m = arqlet_layout::published_metrics(&s).unwrap();
    (
        m.shared_endpoint_crossings as usize,
        m.crossings as usize,
        m.bends as usize,
        m.line_node_hits as usize,
        s.geometry_issues.len(),
    )
}

/// The option off (the default drawing before 0.20); `json!({})` is the default, which is on.
fn off() -> Value {
    json!({"borderOrderByPeers": false})
}

/// Peers in one rank, the ids not in the order of their places: no crossing at `sw` with the option, and nothing else worse.
#[test]
fn a_fan_in_from_peers_in_mixed_order_does_not_cross_at_the_node_inside() {
    for (parent, inner) in [("tb", "lr"), ("lr", "tb")] {
        let graph = fan_in(&["zz", "mm", "aa", "qq"], parent, inner, &[]);
        let (_, crossings_off, bends_off, _, _) = quality(&graph, off());
        let (shared, crossings, bends, hits, issues) = quality(&graph, json!({}));
        assert_eq!(shared, 0, "{parent}/{inner}");
        assert!(crossings <= crossings_off, "{parent}/{inner}");
        assert!(bends <= bends_off, "{parent}/{inner}");
        assert_eq!((hits, issues), (0, 0), "{parent}/{inner}");
    }
}

/// The two cores of a network above a subnet (network-vlan, shrunk).
#[test]
fn two_peers_above_a_container_do_not_cross_at_its_switch() {
    let graph = fan_in(&["core-a", "core-b"], "tb", "lr", &[]);
    let (shared, _, _, hits, issues) = quality(&graph, json!({}));
    assert_eq!((shared, hits, issues), (0, 0, 0));
}

/// network-vlan shrunk to one subnet, with the firewalls a rank above the cores: the placement still orders the dummies of the
/// longer edges after the order of the side nodes was fixed; the second pass (#1022) orders the side nodes by the final order
/// of the peers, so none remains. No more bends than the default.
#[test]
fn the_network_vlan_shrink_has_fewer_crossings_at_the_switch() {
    let mut graph = fan_in(&["core-a", "core-b", "fw-a", "fw-b"], "tb", "lr", &[]);
    for (a, b) in [("fw-a", "core-a"), ("fw-b", "core-b")] {
        graph["edges"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": format!("up-{a}"), "kind": "k", "source": a, "target": b}));
    }
    let (shared_off, _, bends_off, _, _) = quality(&graph, off());
    let (shared, _, bends, hits, issues) = quality(&graph, json!({}));
    assert!(shared < shared_off, "{shared} against {shared_off}");
    assert_eq!(shared, 0);
    assert!(bends <= bends_off);
    assert_eq!((hits, issues), (0, 0));
}

/// A container of its parent's axis orders its border nodes by the peers already: unchanged by the option.
#[test]
fn a_container_of_the_parents_axis_is_unchanged_by_the_option() {
    let graph = fan_in(&["zz", "mm", "aa", "qq"], "tb", "tb", &[]);
    let (a, b) = (import(&graph, off()), import(&graph, json!({})));
    assert_eq!(
        serde_json::to_value(&a.routes).unwrap(),
        serde_json::to_value(&b.routes).unwrap()
    );
}

#[test]
fn the_default_is_on_and_writes_no_option_and_false_is_written() {
    let graph = fan_in(&["zz", "mm"], "tb", "lr", &[]);
    let s = import(&graph, json!({}));
    assert!(s.options.border_order_by_peers);
    assert!(!serde_json::to_string(&s.options)
        .unwrap()
        .contains("borderOrderByPeers"));
    let s = import(&graph, off());
    assert!(!s.options.border_order_by_peers);
    assert!(serde_json::to_string(&s.options)
        .unwrap()
        .contains("\"borderOrderByPeers\":false"));
    // A snapshot written before 0.20 has no field: it means on.
    let old: arqlet_model::LayoutOptions = serde_json::from_str("{}").unwrap();
    assert!(old.border_order_by_peers);
}
