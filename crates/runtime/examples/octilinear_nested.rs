//! Provisional (#1100): the size and the metrics of an octilinear drawing, for the table of
//! `benchmarks/results/octilinear-nested-1100-*.md`.
//!
//! ```sh
//! cargo run --profile fast -p arqlet-runtime --example octilinear_nested -- GRAPH.json 'OPTIONS-JSON' [GRAPH-OVERRIDES-JSON]
//! ```
//!
//! One JSON line: the extent of all boxes, the fill ratio (leaf box area over the extent), the shared metrics and the geometry
//! issues. The graph is imported with `defaultStrategy` and `defaultDirection` as the overrides say. Measures only.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut graph: Value =
        serde_json::from_str(&std::fs::read_to_string(&args[0]).unwrap()).unwrap();
    let options: Value = serde_json::from_str(args.get(1).map_or("{}", |s| s)).unwrap();
    if let Some(over) = args.get(2) {
        let over: Value = serde_json::from_str(over).unwrap();
        for (k, v) in over.as_object().unwrap() {
            if v.is_null() {
                graph.as_object_mut().unwrap().remove(k);
            } else {
                graph[k] = v.clone();
            }
        }
    }
    let limit = std::env::var("LIMIT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10_000);
    let answer: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": limit, "options": options}).to_string(),
    ))
    .unwrap();
    assert_eq!(answer["ok"], true, "{answer}");
    let snapshot: arqlet_model::Snapshot =
        serde_json::from_value(answer["snapshot"].clone()).unwrap();
    let drawing = arqlet_layout::published_drawing(&snapshot);
    let metrics = arqlet_layout::published_metrics(&snapshot).unwrap();
    let issues = arqlet_scene::validate_geometry(
        &snapshot.graph,
        &snapshot.boxes,
        arqlet_scene::GeometryRules::default(),
    );
    // FNV-1a of the snapshot's boxes and routes, to tell an unchanged drawing from a changed one.
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in serde_json::to_string(&(&snapshot.boxes, &snapshot.routes))
        .unwrap()
        .bytes()
    {
        hash = (hash ^ byte as u64).wrapping_mul(0x100000001b3);
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    let mut leaf_area = 0.;
    for n in &drawing.nodes {
        x0 = x0.min(n.x);
        y0 = y0.min(n.y);
        x1 = x1.max(n.x + n.width);
        y1 = y1.max(n.y + n.height);
        if !n.container {
            leaf_area += n.width * n.height;
        }
    }
    let (w, h) = (x1 - x0, y1 - y0);
    if std::env::var("BOXES").is_ok() {
        for n in &drawing.nodes {
            if n.container || n.parent_id.is_none() {
                eprintln!(
                    "{} parent {:?} x {:.0} y {:.0} w {:.0} h {:.0}",
                    n.id, n.parent_id, n.x, n.y, n.width, n.height
                );
            }
        }
    }
    let (mut segments, mut diagonal) = (0, 0);
    for e in &drawing.edges {
        for s in e.points.windows(2) {
            let (dx, dy) = ((s[1].x - s[0].x).abs(), (s[1].y - s[0].y).abs());
            segments += 1;
            if dx > 1e-6 && dy > 1e-6 {
                diagonal += 1;
            }
        }
    }
    println!(
        "{}",
        json!({
            "hash": format!("{hash:016x}"), "nodes": metrics.nodes, "edges": metrics.edges, "width": w, "height": h, "area": w * h,
            "fill": leaf_area / (w * h), "hits": metrics.line_node_hits, "crossings": metrics.crossings,
            "bends": metrics.bends, "length": metrics.length, "slanted": metrics.slanted_segments, "segments": segments, "diagonal": diagonal,
            "overlaps": metrics.sibling_overlaps + metrics.cross_branch_overlaps,
            "geometryIssues": issues.len(), "routingIssues": snapshot.routing_issues.len(),
        })
    );
}
