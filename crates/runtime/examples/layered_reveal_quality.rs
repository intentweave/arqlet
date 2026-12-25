//! #1135: how many shown nodes a `reveal` with `start.carry` moves, and the crossings and bends of its drawing against the
//! fresh layout of the same view, on the fingerprint views (`python3 benchmarks/generate.py`). Requests through `dispatch`.
//!
//!   cargo run --profile fast -p arqlet-runtime --example layered_reveal_quality
//!
//! Each view is imported collapsed (`levelOfDetail.depth: 0`), then up to six hidden leaves, spread over the graph, are
//! revealed one by one, each continuing the carried answer before. "Fresh" is the same request without `start` on the same
//! snapshot. Every drawing is checked: a route for every edge, from its source box to its target box.
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::BTreeSet;

const VIEWS: &[(&str, usize)] = &[
    ("cloud-architecture", 100),
    ("activity-order", 100),
    ("deployment-cluster", 100),
    ("state-order", 100),
    ("state-tcp", 100),
    ("workflow-dag", 100),
    ("arqlet-pipeline", 100),
    ("org-chart", 100),
    ("uml-class", 100),
    ("er-diagram", 100),
    ("bpmn-pools", 100),
    ("network-vlan", 100),
    ("petri-net", 100),
    ("layerweave-code", 25),
    ("layerweave-code", 50),
    ("layerweave-code", 100),
    ("synthetic-2k", 25),
    ("synthetic-2k", 50),
    ("synthetic-2k", 100),
];

fn call(request: &Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn snapshot(answer: &Value) -> Snapshot {
    assert_eq!(answer["ok"], true, "{answer}");
    serde_json::from_value(answer["snapshot"].clone()).unwrap()
}

/// Edges without a route, and route ends off the box of their source (first point) or target (last point).
fn broken(s: &Snapshot) -> usize {
    let boxes = arqlet_layout::absolute_all(&s.graph, &s.boxes);
    let on = |p: &arqlet_model::Point, id: &str| {
        let b = &boxes[id];
        p.x >= b.x - 0.5
            && p.x <= b.x + b.width + 0.5
            && p.y >= b.y - 0.5
            && p.y <= b.y + b.height + 0.5
    };
    s.graph
        .edges
        .iter()
        .filter_map(|e| Some((e, e.target.as_deref()?)))
        .filter(|(e, target)| {
            s.routes.iter().find(|r| r.id == e.id).is_none_or(|r| {
                !on(&r.points[0], &e.source) || !on(r.points.last().unwrap(), target)
            })
        })
        .count()
}

/// crossing pairs, bends, line-node hits, shared line pairs, broken edges.
fn quality(s: &Snapshot) -> [usize; 5] {
    let m = arqlet_layout::published_metrics(s).unwrap();
    [
        m.crossing_pairs,
        m.bends,
        m.line_node_hits,
        m.shared_line_pairs,
        broken(s),
    ]
}

fn main() {
    println!("| view | limit | reveals | moved / shown (sum) | reveals that moved / declined | crossing pairs carried / fresh | bends carried / fresh | hits, shared lines, broken (carried; fresh) |");
    println!("|---|---|---|---|---|---|---|---|");
    for &(name, limit) in VIEWS {
        let path = format!(
            "{}/../../benchmarks/datasets/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let graph: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut answer = call(
            &json!({"op": "import", "graph": graph, "limit": limit, "options": {"levelOfDetail": {"depth": 0}}}),
        );
        let first = snapshot(&answer);
        let source = first.source_graph.as_deref().unwrap_or(&first.graph);
        let containers: BTreeSet<&str> = source
            .nodes
            .iter()
            .filter_map(|n| n.parent_id.as_deref())
            .collect();
        let shown: BTreeSet<&String> = first.boxes.keys().collect();
        let hidden: Vec<String> = source
            .nodes
            .iter()
            .map(|n| n.id.clone())
            .filter(|id| !containers.contains(id.as_str()) && !shown.contains(id))
            .collect();
        let step = (hidden.len() / 6).max(1);
        let (mut reveals, mut moved, mut of, mut moving, mut declined) = (0, 0, 0, 0, 0);
        let (mut carried, mut fresh) = ([0; 5], [0; 5]);
        for id in hidden.into_iter().step_by(step).take(6) {
            let s = &answer["snapshot"];
            if s["boxes"].get(&id).is_some() {
                continue;
            }
            let plain = json!({"op": "reveal", "nodeIds": [id], "snapshot": s,
                "expectedRevision": s["revision"], "expectedLayoutVersion": s["layoutVersion"]});
            let mut with = plain.clone();
            with["start"] = json!({"carry": true});
            let (next, whole) = (call(&with), call(&plain));
            let (a, b) = (snapshot(&next), snapshot(&whole));
            assert!(
                !b.layout_diagnostics
                    .iter()
                    .any(|d| d.starts_with("Local toggle")),
                "{name}: the fresh layout continued the drawing"
            );
            let list = |key: &str| next[key].as_array().unwrap().len();
            reveals += 1;
            moved += list("moved");
            of += list("moved") + list("kept");
            moving += usize::from(list("moved") > 0);
            declined += usize::from(next["declined"].is_string());
            assert_eq!(list("moved") > 0, next["notKept"].is_string(), "{name}");
            for (sum, one) in [(&mut carried, quality(&a)), (&mut fresh, quality(&b))] {
                sum.iter_mut().zip(one).for_each(|(s, v)| *s += v);
            }
            answer = next;
        }
        if reveals == 0 {
            println!("| {name} | {limit} | 0 (nothing hidden) | | | | | |");
            continue;
        }
        println!(
            "| {name} | {limit} | {reveals} | {moved} / {of} | {moving} / {declined} | {} / {} | {} / {} | {}, {}, {}; {}, {}, {} |",
            carried[0], fresh[0], carried[1], fresh[1], carried[2], carried[3], carried[4], fresh[2], fresh[3], fresh[4]
        );
    }
}
