//! Provisional (#771): node shapes beyond boxes. A `triangle` (with an `apex`) and a `polygon` (`points` in unit space) are laid
//! out in their box; their ports lie on the outline at their side, routes end on the outline and do not enter any node's outline,
//! a circle's ports lie on its circle, and an unknown shape is refused naming the accepted ones. All asked through `dispatch`.
//!
//! The expected answers come from outside the engine: the test holds its own point-in-polygon and distance code.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

type Pt = (f64, f64);

fn ask(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).expect("the answer is JSON")
}

fn ok(request: Value) -> Value {
    let answer = ask(request);
    assert_eq!(answer["ok"], json!(true), "{answer}");
    answer
}

/// The corners of the outline of node `n` in unit space, as the issue states them (written out here, not read from the engine).
fn unit(n: &Value) -> Option<Vec<Pt>> {
    let p = |a: f64, b: f64| (a, b);
    match n["shape"].as_str()? {
        "triangle" => Some(match n["apex"].as_str().unwrap_or("right") {
            "right" => vec![p(0., 0.), p(1., 0.5), p(0., 1.)],
            "left" => vec![p(1., 0.), p(0., 0.5), p(1., 1.)],
            "up" => vec![p(0., 1.), p(0.5, 0.), p(1., 1.)],
            "down" => vec![p(0., 0.), p(1., 0.), p(0.5, 1.)],
            other => panic!("apex {other}"),
        }),
        "polygon" => Some(
            n["points"]
                .as_array()?
                .iter()
                .map(|q| (q[0].as_f64().unwrap(), q[1].as_f64().unwrap()))
                .collect(),
        ),
        _ => None,
    }
}

struct Outline {
    corners: Vec<Pt>,
    disc: Option<(Pt, f64)>,
    rect: [f64; 4],
}

fn outline(n: &Value, b: &Value) -> Outline {
    let (x, y, w, h) = (
        b["x"].as_f64().unwrap(),
        b["y"].as_f64().unwrap(),
        b["width"].as_f64().unwrap(),
        b["height"].as_f64().unwrap(),
    );
    let corners = unit(n)
        .map(|c| c.iter().map(|(u, v)| (x + u * w, y + v * h)).collect())
        .unwrap_or_default();
    let disc = (n["shape"] == "circle").then(|| ((x + w / 2., y + h / 2.), w.min(h) / 2.));
    Outline {
        corners,
        disc,
        rect: [x, y, x + w, y + h],
    }
}

fn seg_distance(p: Pt, a: Pt, b: Pt) -> f64 {
    let (ex, ey) = (b.0 - a.0, b.1 - a.1);
    let len2 = ex * ex + ey * ey;
    let t = if len2 == 0. {
        0.
    } else {
        (((p.0 - a.0) * ex + (p.1 - a.1) * ey) / len2).clamp(0., 1.)
    };
    ((p.0 - a.0 - t * ex).powi(2) + (p.1 - a.1 - t * ey).powi(2)).sqrt()
}

impl Outline {
    /// The distance of `p` to the outline's boundary.
    fn boundary_distance(&self, p: Pt) -> f64 {
        if let Some((c, r)) = self.disc {
            return (((p.0 - c.0).powi(2) + (p.1 - c.1).powi(2)).sqrt() - r).abs();
        }
        if self.corners.is_empty() {
            let [x0, y0, x1, y1] = self.rect;
            let dx = (x0 - p.0).max(p.0 - x1);
            let dy = (y0 - p.1).max(p.1 - y1);
            return if dx <= 0. && dy <= 0. {
                -dx.max(dy)
            } else {
                dx.max(0.).hypot(dy.max(0.))
            };
        }
        (0..self.corners.len())
            .map(|i| {
                seg_distance(
                    p,
                    self.corners[i],
                    self.corners[(i + 1) % self.corners.len()],
                )
            })
            .fold(f64::INFINITY, f64::min)
    }

    /// Whether `p` lies strictly inside (deeper than `eps`).
    fn strictly_inside(&self, p: Pt, eps: f64) -> bool {
        if let Some((c, r)) = self.disc {
            return ((p.0 - c.0).powi(2) + (p.1 - c.1).powi(2)).sqrt() < r - eps;
        }
        if self.corners.is_empty() {
            let [x0, y0, x1, y1] = self.rect;
            return p.0 > x0 + eps && p.0 < x1 - eps && p.1 > y0 + eps && p.1 < y1 - eps;
        }
        let mut inside = false;
        for i in 0..self.corners.len() {
            let (a, b) = (self.corners[i], self.corners[(i + 1) % self.corners.len()]);
            if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
                inside = !inside;
            }
        }
        inside && self.boundary_distance(p) > eps
    }
}

fn node(id: &str, extra: Value) -> Value {
    let mut n = json!({"id": id, "kind": "block", "label": id, "parentId": null});
    for (k, v) in extra.as_object().unwrap() {
        n[k] = v.clone();
    }
    n
}

/// A signal-flow style graph: source, gain triangle, sum circle, polygon, and a sink; with a feedback edge.
fn graph(apex: &str, routing: &str, direction: &str) -> Value {
    json!({
        "nodes": [
            node("in", json!({})),
            node("gain", json!({"shape": "triangle", "apex": apex})),
            node("sum", json!({"shape": "circle"})),
            node("poly", json!({"shape": "polygon",
                "points": [[0.0, 0.0], [0.7, 0.0], [1.0, 0.5], [0.7, 1.0], [0.0, 1.0], [0.2, 0.5]]})),
            node("out", json!({})),
        ],
        "edges": [
            {"id": "e1", "kind": "signal", "source": "in", "target": "gain"},
            {"id": "e2", "kind": "signal", "source": "gain", "target": "sum"},
            {"id": "e3", "kind": "signal", "source": "sum", "target": "poly"},
            {"id": "e4", "kind": "signal", "source": "poly", "target": "out"},
            {"id": "e5", "kind": "signal", "source": "out", "target": "sum"},
            {"id": "e6", "kind": "signal", "source": "in", "target": "sum"},
            {"id": "e7", "kind": "signal", "source": "gain", "target": "poly"},
        ],
        "defaultDirection": direction,
        "defaultRouting": routing,
    })
}

fn import(graph: &Value) -> Value {
    ok(json!({"op": "import", "graph": graph, "limit": 10000}))
}

/// The ports, routes and outlines of the scene of `snapshot`, with the checks of every acceptance criterion made here.
fn check(graph: &Value, label: &str) {
    let imported = import(graph);
    let snapshot = &imported["snapshot"];
    let scene = ok(json!({"op": "scene", "snapshot": snapshot}))["scene"].clone();
    let nodes = scene["nodes"].as_array().unwrap();
    let outlines: Vec<(String, Outline)> = nodes
        .iter()
        .map(|n| {
            (
                n["id"].as_str().unwrap().to_string(),
                outline(n, &n["bounds"]),
            )
        })
        .collect();
    let of = |id: &str| &outlines.iter().find(|(i, _)| i == id).unwrap().1;
    let tolerance = 1e-6;

    // 1 and 3: ports of triangles, polygons and circles lie on the outline.
    let ports = scene["ports"].as_array().unwrap();
    let mut checked = 0;
    for port in ports {
        let id = port["nodeId"].as_str().unwrap_or_default();
        let shaped = nodes.iter().any(|n| {
            n["id"] == id && matches!(n["shape"].as_str(), Some("triangle" | "polygon" | "circle"))
        });
        if !shaped {
            continue;
        }
        let p = (
            port["position"]["x"].as_f64().unwrap(),
            port["position"]["y"].as_f64().unwrap(),
        );
        let d = of(id).boundary_distance(p);
        assert!(
            d < tolerance,
            "{label}: port {} of {id} is {d} off the outline",
            port["id"]
        );
        checked += 1;
    }
    assert!(
        checked >= 8,
        "{label}: the shaped nodes have ports ({checked})"
    );

    // 2: every route ends on its end nodes' outlines and enters no node's outline anywhere.
    for route in scene["routes"].as_array().unwrap() {
        let pts: Vec<Pt> = route["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap()))
            .collect();
        let (source, target) = (
            route["source"].as_str().unwrap(),
            route["target"].as_str().unwrap(),
        );
        let (first, last) = (pts[0], *pts.last().unwrap());
        assert!(
            of(source).boundary_distance(first) < tolerance,
            "{label}: route {} starts off the outline of {source}",
            route["id"]
        );
        assert!(
            of(target).boundary_distance(last) < tolerance,
            "{label}: route {} ends off the outline of {target}",
            route["id"]
        );
        for w in pts.windows(2) {
            for k in 0..=40 {
                let t = k as f64 / 40.;
                let p = (
                    w[0].0 + t * (w[1].0 - w[0].0),
                    w[0].1 + t * (w[1].1 - w[0].1),
                );
                for (id, o) in &outlines {
                    assert!(
                        !o.strictly_inside(p, 1e-3),
                        "{label}: route {} enters the outline of {id} at {p:?}\nroute {pts:?}\nnodes {}\nports {}",
                        route["id"], scene["nodes"], scene["ports"]
                    );
                }
            }
        }
    }
}

#[test]
fn ports_and_routes_lie_on_the_outline_of_every_apex_and_direction() {
    for apex in ["right", "left", "up", "down"] {
        for routing in ["orthogonal", "straight"] {
            for direction in ["lr", "tb"] {
                check(
                    &graph(apex, routing, direction),
                    &format!("{apex}/{routing}/{direction}"),
                );
            }
        }
    }
}

#[test]
fn a_triangle_and_a_polygon_keep_their_geometry_through_the_snapshot_and_the_default_stays_omitted()
{
    let imported = import(&graph("up", "orthogonal", "lr"));
    let nodes = imported["snapshot"]["graph"]["nodes"].as_array().unwrap();
    let gain = nodes.iter().find(|n| n["id"] == "gain").unwrap();
    assert_eq!(gain["shape"], "triangle");
    assert_eq!(gain["apex"], "up");
    let poly = nodes.iter().find(|n| n["id"] == "poly").unwrap();
    assert_eq!(poly["points"].as_array().unwrap().len(), 6);
    // Nodes without the new fields do not get them: the default output carries neither `apex` nor `points`.
    for id in ["in", "sum", "out"] {
        let n = nodes.iter().find(|n| n["id"] == id).unwrap();
        assert!(n.get("apex").is_none() && n.get("points").is_none(), "{n}");
    }
    let mut plain = graph("right", "orthogonal", "lr");
    plain["nodes"][1] = node("gain", json!({"shape": "triangle"}));
    let again = import(&plain);
    let gain = again["snapshot"]["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == "gain")
        .cloned()
        .unwrap();
    assert!(
        gain.get("apex").is_none(),
        "the default apex is omitted: {gain}"
    );
}

#[test]
fn a_graph_without_the_new_shapes_answers_as_before() {
    let plain = json!({
        "nodes": [node("a", json!({})), node("b", json!({"shape": "circle"})), node("c", json!({}))],
        "edges": [
            {"id": "e1", "kind": "k", "source": "a", "target": "b"},
            {"id": "e2", "kind": "k", "source": "b", "target": "c"},
        ],
    });
    let answer = dispatch(&json!({"op": "import", "graph": plain, "limit": 100}).to_string());
    assert!(
        !answer.contains("\"apex\"") && !answer.contains("\"points\":null"),
        "{answer}"
    );
    assert!(!answer.contains("polygon") && !answer.contains("triangle"));
}

#[test]
fn an_unknown_shape_is_refused_and_the_answer_names_the_accepted_ones() {
    let mut g = graph("right", "orthogonal", "lr");
    g["nodes"][0]["shape"] = json!("hexagon");
    let answer = ask(json!({"op": "import", "graph": g, "limit": 100}));
    assert_eq!(answer["ok"], json!(false), "{answer}");
    let error = answer["error"].as_str().unwrap_or_default().to_string() + &answer.to_string();
    for name in [
        "hexagon", "rect", "square", "circle", "busLine", "triangle", "polygon",
    ] {
        assert!(error.contains(name), "the refusal names {name}: {error}");
    }
}

#[test]
fn a_polygon_needs_valid_points_and_only_a_polygon_has_points() {
    let refused = |mutate: &dyn Fn(&mut Value)| {
        let mut g = graph("right", "orthogonal", "lr");
        mutate(&mut g);
        let answer = ask(json!({"op": "import", "graph": g, "limit": 100}));
        assert_eq!(answer["ok"], json!(false), "{answer}");
        answer.to_string()
    };
    let missing = refused(&|g| {
        g["nodes"][3].as_object_mut().unwrap().remove("points");
    });
    assert!(
        missing.contains("polygon") && missing.contains("points"),
        "{missing}"
    );
    refused(&|g| g["nodes"][3]["points"] = json!([[0.0, 0.0], [1.0, 1.0]]));
    refused(&|g| g["nodes"][3]["points"] = json!([[0.0, 0.0], [2.0, 0.0], [1.0, 1.0]]));
    refused(&|g| g["nodes"][0]["points"] = json!([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]));
}

#[test]
fn explicit_ports_anchor_on_the_outline_at_their_side() {
    for apex in ["right", "left", "up", "down"] {
        let mut g = graph(apex, "orthogonal", "lr");
        g["ports"] = json!([
            {"id": "gain.in", "nodeId": "gain", "side": "left", "offset": 0.3},
            {"id": "gain.out", "nodeId": "gain", "side": "right", "offset": 0.7},
            {"id": "poly.in", "nodeId": "poly", "side": "left", "offset": 0.4},
            {"id": "poly.up", "nodeId": "poly", "side": "top", "offset": 0.5},
        ]);
        g["edgePorts"] = json!([
            {"edgeId": "e1", "sourcePort": null, "targetPort": "gain.in"},
            {"edgeId": "e2", "sourcePort": "gain.out", "targetPort": null},
            {"edgeId": "e3", "sourcePort": null, "targetPort": "poly.in"},
            {"edgeId": "e7", "sourcePort": null, "targetPort": "poly.up"},
        ]);
        check(&g, &format!("explicit/{apex}"));
        let snapshot = import(&g)["snapshot"].clone();
        let scene = ok(json!({"op": "scene", "snapshot": snapshot}))["scene"].clone();
        for (id, side) in [
            ("gain.in", "left"),
            ("gain.out", "right"),
            ("poly.in", "left"),
            ("poly.up", "top"),
        ] {
            let port = scene["ports"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["id"] == id)
                .unwrap_or_else(|| panic!("{apex}: port {id} is in the scene"));
            assert_eq!(port["side"], side, "{apex}: {id}");
        }
    }
}
