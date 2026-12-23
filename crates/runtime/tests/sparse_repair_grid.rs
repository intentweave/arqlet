//! #203 acceptance: `sparseRepairGrid` through `dispatch` on a generated view over the router's grid bound.
//!
//! The view is `benchmarks/experiments/bus-mesh.mjs 60 0 organic lines 200 500` (60 units, no bus, 200 children under
//! the first 11 units, 500 edges to the other of those units), 260 boxes: the repair grid of the whole view is over the
//! 120,000 cells the router holds. The expected answers come from the drawing itself: every route of the answer is
//! checked against the drawn boxes, not against the router's own tests.

use serde_json::{json, Value};

fn request(sparse: Option<bool>) -> Value {
    let (units, children, edge_count) = (60, 200, 500);
    let mut nodes: Vec<Value> = (0..units)
        .map(|i| json!({"id": format!("u{i}"), "kind": "unit", "label": format!("U{i}")}))
        .collect();
    let members: Vec<String> = (0..11).map(|i| format!("u{i}")).collect();
    for k in 0..children {
        nodes.push(
            json!({"id": format!("f{k}"), "kind": "frame", "label": format!("F{k}"),
            "parentId": members[k % members.len()]}),
        );
    }
    let edges: Vec<Value> = (0..edge_count)
        .map(|k| {
            let f = k % children;
            let to = &members[(f + 1 + (k % (members.len() - 1))) % members.len()];
            json!({"id": format!("rx{k}"), "kind": "rx", "source": format!("f{f}"), "target": to})
        })
        .collect();
    let graph = json!({"nodes": nodes, "edges": edges, "defaultStrategy": "organic", "defaultDirection": "auto"});
    let mut options = json!({"busStyle": "lines"});
    if let Some(on) = sparse {
        options["sparseRepairGrid"] = json!(on);
    }
    json!({"op": "import", "graph": graph, "limit": 10000, "options": options})
}

fn run(request: &Value) -> Value {
    let answer: Value =
        serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap();
    assert_eq!(answer["ok"], true, "{answer}");
    answer["snapshot"].clone()
}

#[derive(Clone, Copy)]
struct Box4 {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

fn absolute(
    snapshot: &Value,
) -> (
    std::collections::BTreeMap<String, Option<String>>,
    std::collections::BTreeMap<String, Box4>,
) {
    let parent: std::collections::BTreeMap<String, Option<String>> = snapshot["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["id"].as_str().unwrap().to_string(),
                n["parentId"].as_str().map(str::to_string),
            )
        })
        .collect();
    let mut out = std::collections::BTreeMap::new();
    for id in parent.keys() {
        let (mut x, mut y) = (0., 0.);
        let mut at = Some(id.clone());
        while let Some(i) = at {
            let b = &snapshot["boxes"][&i];
            x += b["x"].as_f64().unwrap();
            y += b["y"].as_f64().unwrap();
            at = parent[&i].clone();
        }
        let b = &snapshot["boxes"][id];
        out.insert(
            id.clone(),
            Box4 {
                x,
                y,
                w: b["width"].as_f64().unwrap(),
                h: b["height"].as_f64().unwrap(),
            },
        );
    }
    (parent, out)
}

/// A summary of the drawing: the routes through a drawn box that is neither an end nor holds one, the edges without a
/// route, and the edges whose route does not run from their source's box to their target's.
struct Drawing {
    through: usize,
    missing: usize,
    reversed: usize,
}

fn inspect(snapshot: &Value) -> Drawing {
    const EPS: f64 = 1e-6;
    let (parent, boxes) = absolute(snapshot);
    let routes: std::collections::BTreeMap<&str, &Value> = snapshot["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["id"].as_str().unwrap(), r))
        .collect();
    let on_border = |p: (f64, f64), b: &Box4| {
        let slack = 0.5;
        let in_x = p.0 >= b.x - slack && p.0 <= b.x + b.w + slack;
        let in_y = p.1 >= b.y - slack && p.1 <= b.y + b.h + slack;
        (in_x && ((p.1 - b.y).abs() <= slack || (p.1 - b.y - b.h).abs() <= slack))
            || (in_y && ((p.0 - b.x).abs() <= slack || (p.0 - b.x - b.w).abs() <= slack))
    };
    let mut drawing = Drawing {
        through: 0,
        missing: 0,
        reversed: 0,
    };
    for edge in snapshot["graph"]["edges"].as_array().unwrap() {
        let (source, target) = (
            edge["source"].as_str().unwrap(),
            edge["target"].as_str().unwrap(),
        );
        let Some(route) = routes.get(edge["id"].as_str().unwrap()) else {
            drawing.missing += 1;
            continue;
        };
        let points: Vec<(f64, f64)> = route["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap()))
            .collect();
        if points.len() < 2 {
            drawing.missing += 1;
            continue;
        }
        if !(on_border(points[0], &boxes[source])
            && on_border(points[points.len() - 1], &boxes[target]))
        {
            drawing.reversed += 1;
        }
        let mut skip = std::collections::BTreeSet::new();
        for end in [source, target] {
            let mut at = Some(end.to_string());
            while let Some(i) = at {
                at = parent[&i].clone();
                skip.insert(i);
            }
        }
        let hit = boxes.iter().any(|(id, b)| {
            !skip.contains(id)
                && points.windows(2).any(|w| {
                    w[0].0.max(w[1].0) > b.x + EPS
                        && w[0].0.min(w[1].0) < b.x + b.w - EPS
                        && w[0].1.max(w[1].1) > b.y + EPS
                        && w[0].1.min(w[1].1) < b.y + b.h - EPS
                })
        });
        drawing.through += usize::from(hit);
    }
    drawing
}

#[test]
fn a_view_over_the_grid_bound_has_no_route_through_a_box_with_the_sparse_repair_grid() {
    let off = run(&request(None));
    let on = run(&request(Some(true)));
    let (before, after) = (inspect(&off), inspect(&on));
    // Measured on the release build: 131 routes through boxes without the option before #1146, 0 with it (11 with the first
    // version of the option, which gave up on touching boxes and on ports closer than a stub to a neighbour). Since #1146 the
    // sparse grid is also the last means without the option in a view with containers (this one has), for a route the
    // windows found no way for.
    assert_eq!(before.through, 0, "routes through boxes by default");
    assert_eq!(after.through, 0, "routes through boxes with the option");
    // Every edge has a route from its source's box to its target's box, in that direction.
    assert_eq!((after.missing, after.reversed), (0, 0));
    assert_eq!(on["graph"]["edges"], off["graph"]["edges"]);
    assert_eq!(on["options"]["sparseRepairGrid"], true);
}

#[test]
fn the_default_does_not_change_with_the_option_omitted_or_false() {
    let omitted = run(&request(None));
    let off = run(&request(Some(false)));
    assert_eq!(omitted, off);
    assert!(omitted["options"].get("sparseRepairGrid").is_none());
}
