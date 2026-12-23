//! Provisional (#1099): the option `sideNodesByPeers`. Requests and answers through `dispatch` on the demo's object (every
//! group is vertical inside a horizontal root): the side nodes of a container across the flow take its first rank (the last,
//! for leaving edges) and follow the places of their peers outside, so the ports along a frame follow the other ends and the
//! routes between the groups cross less. The inner leg of an edge becomes a long edge, which costs bends: on the object they rise
//! (239 to 311, recorded in `benchmarks/results/side-nodes-by-peers-1099-20261222.md`); the layout keeps the plain drawing of a
//! view where the first rank has more crossings. No route hits a node, and off the default drawing is unchanged.
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn object() -> Value {
    let path = format!(
        "{}/../../apps/demo/data/arqlet-object.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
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

fn import(options: Value) -> Snapshot {
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": object(), "limit": 100, "options": before_ports(options)})
            .to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

#[test]
fn the_object_has_fewer_crossings_and_bends_stay_bounded() {
    let off = import(json!({}));
    let on = import(json!({"sideNodesByPeers": true}));
    assert!(on.options.side_nodes_by_peers && !off.options.side_nodes_by_peers);
    let (a, b) = (
        arqlet_layout::published_metrics(&off).unwrap(),
        arqlet_layout::published_metrics(&on).unwrap(),
    );
    let total = |m: &arqlet_scene::metrics::Metrics| m.crossings + m.shared_endpoint_crossings;
    assert!(
        total(&b) < total(&a),
        "crossings {} -> {}",
        total(&a),
        total(&b)
    );
    // The price: bends rise on the object, by a third at most (a runaway would show here).
    assert!(
        3 * b.bends <= 4 * a.bends,
        "bends {} -> {}",
        a.bends,
        b.bends
    );
    assert_eq!(b.line_node_hits, 0);
    assert!(on.geometry_issues.len() <= off.geometry_issues.len());
    assert_eq!(on.routes.len(), off.routes.len());
}

#[test]
fn off_the_option_is_not_written() {
    let off = serde_json::to_value(import(json!({})).options).unwrap();
    assert!(off.get("sideNodesByPeers").is_none());
    let on = serde_json::to_value(import(json!({"sideNodesByPeers": true})).options).unwrap();
    assert_eq!(on["sideNodesByPeers"], true);
}
