//! Provisional (#1137): a net branch leaves its junction towards its target, else the net is drawn apart. Requests and answers
//! through `dispatch`. The block diagram is a synthetic one (13 blocks in an expanded container, a declared input and output
//! port on each, 23 edges; found by shrinking a random one): with `trunks: "ports"` three nets of the first inference ran
//! their branches up and across the container (e3 and e11 of `n11` leave the junction upwards, towards a target below,
//! and run back down) where the edge drawn alone ran straight on. The cause was the track exchange of `uncrossTracks`, which
//! counted the crossings of net members as free (see `track_uncross.rs`). A detour is: an edge whose way through a net is longer
//! than the same edge's route without nets (orthogonal length), which is exactly a branch that runs away from its target
//! before it turns, or across lines it need not. The oracle is the same graph drawn with `trunks: "off"` (placement and routing
//! do not depend on the option; the nets only redraw routes). The scene's count `junctionDetours` cannot tell a net's detour from
//! one that the separate route has as well (e0 and e13 go round on their own); it is 0 or 1 here, and 3 without the fix.

use arqlet_model::Snapshot;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn run(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

const EDGES: [(&str, &str, &str); 23] = [
    ("e0", "n10", "n7"),
    ("e1", "n11", "n2"),
    ("e2", "n3", "n6"),
    ("e3", "n11", "n7"),
    ("e5", "n8", "n13"),
    ("e6", "n11", "n2"),
    ("e7", "n2", "n10"),
    ("e8", "n11", "n1"),
    ("e9", "n11", "n3"),
    ("e10", "n5", "n11"),
    ("e11", "n11", "n7"),
    ("e12", "n3", "n5"),
    ("e13", "n11", "n4"),
    ("e14", "n5", "n11"),
    ("e15", "n10", "n9"),
    ("e16", "n6", "n13"),
    ("e17", "n2", "n8"),
    ("e18", "n7", "n2"),
    ("e19", "n10", "n13"),
    ("e20", "n10", "n8"),
    ("e21", "n8", "n7"),
    ("e22", "n6", "n4"),
    ("e23", "n13", "n0"),
];

fn diagram() -> Value {
    let mut nodes = vec![json!({"id": "box", "kind": "group", "label": "box", "parentId": null})];
    let mut ports = Vec::new();
    for i in (0..=13).filter(|i| *i != 12) {
        let id = format!("n{i}");
        nodes.push(json!({"id": id, "kind": "block", "label": id, "parentId": "box"}));
        ports.push(json!({"id": format!("{id}.o"), "nodeId": id, "side": "right", "offset": 0.5}));
        ports.push(json!({"id": format!("{id}.i"), "nodeId": id, "side": "left", "offset": 0.5}));
    }
    let edges: Vec<Value> = EDGES
        .iter()
        .map(|(id, s, t)| json!({"id": id, "kind": "signal", "source": s, "target": t}))
        .collect();
    let bound: Vec<Value> = EDGES
        .iter()
        .map(|(id, s, t)| json!({"edgeId": id, "sourcePort": format!("{s}.o"), "targetPort": format!("{t}.i")}))
        .collect();
    json!({"nodes": nodes, "edges": edges, "ports": ports, "edgePorts": bound, "defaultDirection": "lr"})
}

fn draw(options: Value) -> (Snapshot, Value) {
    let imported =
        run(json!({"op": "import", "graph": diagram(), "limit": 1000, "options": options}));
    assert_eq!(imported["ok"], true, "{imported}");
    let scene = run(json!({"op": "scene", "snapshot": imported["snapshot"]}));
    assert_eq!(scene["ok"], true, "{scene}");
    (
        serde_json::from_value(imported["snapshot"].clone()).unwrap(),
        scene["scene"].clone(),
    )
}

fn length(route: &Value) -> f64 {
    let p: Vec<(f64, f64)> = route["points"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| (q["x"].as_f64().unwrap(), q["y"].as_f64().unwrap()))
        .collect();
    p.windows(2)
        .map(|w| (w[0].0 - w[1].0).abs() + (w[0].1 - w[1].1).abs())
        .sum()
}

fn lengths(scene: &Value) -> BTreeMap<String, f64> {
    scene["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["id"].as_str().unwrap().to_string(), length(r)))
        .collect()
}

/// The edges whose way is longer with the nets than alone.
fn detoured(on: &Value, off: &Value) -> Vec<String> {
    let alone = lengths(off);
    lengths(on)
        .into_iter()
        .filter(|(id, l)| *l > alone[id] + 1e-6)
        .map(|(id, _)| id)
        .collect()
}

#[test]
fn no_branch_runs_away_from_its_target_and_the_scene_counts_none() {
    let (off_snapshot, off) = draw(json!({}));
    let (snapshot, on) = draw(json!({"trunks": "ports"}));
    // The nets are still drawn: the fix does not draw everything apart.
    assert!(
        on["nets"].as_array().is_some_and(|n| !n.is_empty()),
        "no net is drawn"
    );
    assert!(
        on["junctionDetours"].as_u64().unwrap_or(0) <= 1,
        "{}",
        on["junctionDetours"]
    );
    assert_eq!(detoured(&on, &off), Vec::<String>::new());
    // Edges complete, in their logical direction, from source to target.
    let routes = on["routes"].as_array().unwrap();
    for e in snapshot.graph.edges.iter() {
        let r = routes.iter().find(|r| r["id"] == e.id.as_str()).unwrap();
        assert_eq!(r["source"], e.source.as_str());
        assert_eq!(r["target"].as_str(), e.target.as_deref());
        assert!(r["points"].as_array().unwrap().len() >= 2);
    }
    // Crossings and bends no worse than the nets drawn apart, no line-node hit, no geometry issue.
    let a = arqlet_layout::published_metrics(&off_snapshot).unwrap();
    let b = arqlet_layout::published_metrics(&snapshot).unwrap();
    assert_eq!(b.line_node_hits, 0);
    assert!(snapshot.geometry_issues.is_empty());
    assert!(
        b.crossings + b.shared_endpoint_crossings <= a.crossings + a.shared_endpoint_crossings,
        "crossings {} against {}",
        b.crossings + b.shared_endpoint_crossings,
        a.crossings + a.shared_endpoint_crossings
    );
    assert!(b.bends <= a.bends, "bends {} against {}", b.bends, a.bends);
}
