//! A route of the scene ends on the box of its node (#720). Found by the demo page's Wikidata explorer: with the graph's
//! `defaultDirection: "auto"`, the routes of a flat graph were 63 units below its boxes, because the plan of a free area
//! kept what the last arranged orientation (top to bottom) left, while the boxes were those of left to right.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

/// How far a route end may lie from the border of its box: boxes and routes are on a grid of whole units, so any distance
/// beyond rounding is a real miss.
const TOLERANCE: f64 = 0.5;

fn request(r: Value) -> Value {
    let a: Value = serde_json::from_str(&dispatch(&r.to_string())).unwrap();
    assert_eq!(a["ok"], true, "{a}");
    a
}

/// A change on the snapshot of an earlier answer.
fn edit(snapshot: &Value, mut r: Value) -> Value {
    r["snapshot"] = snapshot.clone();
    r["expectedRevision"] = snapshot["revision"].clone();
    r["expectedLayoutVersion"] = snapshot["layoutVersion"].clone();
    request(r)["snapshot"].clone()
}

fn node(id: &str, parent: Option<&str>) -> Value {
    json!({"id": id, "kind": "k", "label": id, "parentId": parent})
}

fn edge(id: &str, source: &str, target: &str) -> Value {
    json!({"id": id, "kind": "r", "source": source, "target": target})
}

fn graph(nodes: Vec<Value>, edges: Vec<Value>, direction: &str) -> Value {
    json!({"nodes": nodes, "edges": edges, "defaultDirection": direction, "containerDirections": {}})
}

/// One node with three outgoing edges.
fn star(direction: &str) -> Value {
    let mut nodes = vec![node("h", None)];
    let mut edges = Vec::new();
    for i in 0..3 {
        nodes.push(node(&format!("n{i}"), None));
        edges.push(edge(&format!("e{i}"), "h", &format!("n{i}")));
    }
    graph(nodes, edges, direction)
}

/// Two containers with three children each, edges inside them, between them and across, a cycle, a self-loop and an edge
/// between the containers.
fn containers(direction: &str) -> Value {
    let mut nodes = vec![node("c1", None), node("c2", None), node("top", None)];
    for c in ["c1", "c2"] {
        for i in 0..3 {
            nodes.push(node(&format!("{c}x{i}"), Some(c)));
        }
    }
    let edges = [
        ("c1x0", "c1x1"),
        ("c1x0", "c1x2"),
        ("c1x1", "c1x2"),
        ("c2x0", "c2x1"),
        ("c2x0", "c2x2"),
        ("c2x2", "c2x0"),
        ("c1x1", "c2x0"),
        ("c1x2", "c2x1"),
        ("top", "c1x0"),
        ("top", "c2x2"),
        ("c2x1", "c2x1"),
        ("c1", "c2"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (s, t))| edge(&format!("e{i}"), s, t))
    .collect();
    graph(nodes, edges, direction)
}

/// The distance of a point from the border of a box: 0 on it, else the distance to the nearest side (inside) or to the box
/// (outside).
fn from_border(p: (f64, f64), b: &Value) -> f64 {
    let (x, y, w, h) = (
        b["x"].as_f64().unwrap(),
        b["y"].as_f64().unwrap(),
        b["width"].as_f64().unwrap(),
        b["height"].as_f64().unwrap(),
    );
    let (dx, dy) = ((x - p.0).max(p.0 - x - w), (y - p.1).max(p.1 - y - h));
    if dx > 0. || dy > 0. {
        dx.max(0.).hypot(dy.max(0.))
    } else {
        -dx.max(dy)
    }
}

/// The worst distance of a route's first or last point from the border of its source or target box in the scene of the
/// snapshot (0 when every end is on a border).
fn worst_miss(snapshot: &Value) -> f64 {
    let scene = request(json!({"op": "scene", "snapshot": snapshot}))["scene"].clone();
    let bounds = |id: &str| -> Value {
        scene["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .unwrap_or_else(|| panic!("no box for {id}"))["bounds"]
            .clone()
    };
    let mut worst = 0.0f64;
    for route in scene["routes"].as_array().unwrap() {
        let points = route["points"].as_array().unwrap();
        for (point, node) in [
            (points.first().unwrap(), &route["source"]),
            (points.last().unwrap(), &route["target"]),
        ] {
            let p = (point["x"].as_f64().unwrap(), point["y"].as_f64().unwrap());
            worst = worst.max(from_border(p, &bounds(node.as_str().unwrap())));
        }
    }
    worst
}

fn assert_on_boxes(what: &str, snapshot: &Value) {
    let miss = worst_miss(snapshot);
    assert!(
        miss < TOLERANCE,
        "{what}: route ends are {miss} units off their boxes"
    );
}

fn import(graph: Value) -> Value {
    request(json!({"op": "import", "graph": graph, "limit": 100}))["snapshot"].clone()
}

#[test]
fn routes_end_on_boxes_with_a_fixed_direction() {
    for direction in ["lr", "tb"] {
        assert_on_boxes(direction, &import(star(direction)));
        assert_on_boxes(direction, &import(containers(direction)));
    }
}

#[test]
fn routes_end_on_boxes_with_a_free_direction() {
    assert_on_boxes("flat auto", &import(star("auto")));
}

#[test]
fn routes_end_on_boxes_after_edits_in_every_direction() {
    for direction in ["lr", "tb", "auto"] {
        let first = import(containers(direction));
        assert_on_boxes(&format!("{direction} import"), &first);
        let filtered = edit(&first, json!({"op": "filter", "hide": {"nodes": ["c1x2"]}}));
        assert_on_boxes(&format!("{direction} filter"), &filtered);
        let toggled = edit(&first, json!({"op": "toggle", "nodeId": "c1"}));
        assert_on_boxes(&format!("{direction} toggle"), &toggled);
        let turned = edit(
            &first,
            json!({"op": "direction", "nodeId": "c2", "direction": "tb"}),
        );
        assert_on_boxes(&format!("{direction} direction of c2"), &turned);
        let turned = edit(&first, json!({"op": "direction", "direction": "auto"}));
        assert_on_boxes(&format!("{direction} direction auto"), &turned);
        let patched = edit(
            &first,
            json!({"op": "patch", "patch": {
                "nodes": [node("c1x3", Some("c1")), node("late", None)],
                "edges": [edge("p0", "c1x2", "c1x3"), edge("p1", "late", "top"), edge("p2", "c1x3", "late")]}}),
        );
        assert_on_boxes(&format!("{direction} patch"), &patched);
    }
}
