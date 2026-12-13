//! A route of the scene ends on the box of its node. Found by the demo page's Wikidata explorer (apps/demo/GAPS.md): with the
//! graph's `defaultDirection: "auto"`, the routes of a flat graph are 63 units below its boxes. With a fixed direction they meet.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn request(r: Value) -> Value {
    let a: Value = serde_json::from_str(&dispatch(&r.to_string())).unwrap();
    assert_eq!(a["ok"], true, "{a}");
    a
}

/// One node with three outgoing edges.
fn star(direction: &str) -> Value {
    let mut nodes = vec![json!({"id": "h", "kind": "k", "label": "h", "parentId": null})];
    let mut edges = Vec::new();
    for i in 0..3 {
        nodes.push(
            json!({"id": format!("n{i}"), "kind": "k", "label": format!("n{i}"), "parentId": null}),
        );
        edges.push(
            json!({"id": format!("e{i}"), "kind": "r", "source": "h", "target": format!("n{i}")}),
        );
    }
    json!({"nodes": nodes, "edges": edges, "defaultDirection": direction, "containerDirections": {}})
}

/// The distance of the ends of all routes from the vertical extent of their node's box (0 when every end is on a box).
fn worst_miss(direction: &str) -> f64 {
    let imported = request(json!({"op": "import", "graph": star(direction), "limit": 100}));
    let scene = request(json!({"op": "scene", "snapshot": imported["snapshot"]}))["scene"].clone();
    let bounds = |id: &str| -> Value {
        scene["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .unwrap()["bounds"]
            .clone()
    };
    let mut worst = 0.0f64;
    for route in scene["routes"].as_array().unwrap() {
        let points = route["points"].as_array().unwrap();
        for (point, node) in [
            (points.first().unwrap(), &route["source"]),
            (points.last().unwrap(), &route["target"]),
        ] {
            let b = bounds(node.as_str().unwrap());
            let (y, top, height) = (
                point["y"].as_f64().unwrap(),
                b["y"].as_f64().unwrap(),
                b["height"].as_f64().unwrap(),
            );
            worst = worst.max(top - y).max(y - (top + height));
        }
    }
    worst
}

#[test]
fn routes_end_on_boxes_with_a_fixed_direction() {
    assert!(worst_miss("lr") < 0.5);
}

#[test]
fn routes_end_on_boxes_with_a_free_direction() {
    let miss = worst_miss("auto");
    assert!(
        miss < 0.5,
        "the route ends of a free-direction scene are {miss} units off their boxes"
    );
}
