//! Channel routes between close nodes whose ports face each other (#1062): the stubs of one edge may not overlap, so no route
//! runs back on itself or crosses itself. The graphs are the try-it page's examples with the organic strategy (and a triangle).
//! Requests go through `dispatch`, as a host sends them.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

const FIXTURES: [(&str, &str); 6] = [
    (
        "triangle",
        include_str!("../../../examples/fixtures/loops/triangle-organic.json"),
    ),
    (
        "network",
        include_str!("../../../examples/fixtures/loops/network-organic.json"),
    ),
    (
        "lines",
        include_str!("../../../examples/fixtures/loops/lines-organic.json"),
    ),
    (
        "services",
        include_str!("../../../examples/fixtures/loops/services-organic.json"),
    ),
    (
        "loops",
        include_str!("../../../examples/fixtures/loops/loops-organic.json"),
    ),
    (
        "pipeline",
        include_str!("../../../examples/fixtures/loops/pipeline-organic.json"),
    ),
];

type P = (f64, f64);

fn points(route: &Value) -> Vec<P> {
    route["points"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap()))
        .collect()
}

/// Segments of a route without the zero-length ones.
fn segments(route: &Value) -> Vec<(P, P)> {
    let p = points(route);
    p.windows(2)
        .filter(|w| (w[0].0 - w[1].0).abs() > 1e-9 || (w[0].1 - w[1].1).abs() > 1e-9)
        .map(|w| (w[0], w[1]))
        .collect()
}

/// A segment that goes back along the one before it (a 180 degree turn).
fn reverses(route: &Value) -> bool {
    segments(route).windows(2).any(|w| {
        let (a, b) = (
            (w[0].1 .0 - w[0].0 .0, w[0].1 .1 - w[0].0 .1),
            (w[1].1 .0 - w[1].0 .0, w[1].1 .1 - w[1].0 .1),
        );
        let cross = a.0 * b.1 - a.1 * b.0;
        let dot = a.0 * b.0 + a.1 * b.1;
        dot < 0. && cross.abs() <= 1e-6 * (dot.abs() + 1.)
    })
}

fn orient(a: P, b: P, c: P) -> f64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

/// Two segments on one line that share a stretch.
fn overlaps(a: (P, P), b: (P, P)) -> bool {
    if orient(a.0, a.1, b.0).abs() > 1e-6 || orient(a.0, a.1, b.1).abs() > 1e-6 {
        return false;
    }
    let along = |p: P| {
        if (a.1 .0 - a.0 .0).abs() >= (a.1 .1 - a.0 .1).abs() {
            p.0
        } else {
            p.1
        }
    };
    let (a0, a1, b0, b1) = (along(a.0), along(a.1), along(b.0), along(b.1));
    a0.max(a1).min(b0.max(b1)) - a0.min(a1).max(b0.min(b1)) > 1e-6
}

/// Two segments of one route that are not neighbours and touch or run over each other.
fn crosses_itself(route: &Value) -> bool {
    let s = segments(route);
    for i in 0..s.len() {
        for j in i + 2..s.len() {
            let (a, b) = (s[i], s[j]);
            if overlaps(a, b) {
                return true;
            }
            let (d1, d2) = (orient(a.0, a.1, b.0), orient(a.0, a.1, b.1));
            let (d3, d4) = (orient(b.0, b.1, a.0), orient(b.0, b.1, a.1));
            if d1 * d2 < 0. && d3 * d4 < 0. {
                return true;
            }
        }
    }
    false
}

type R = (f64, f64, f64, f64);

fn rect(n: &Value) -> R {
    let n = &n["bounds"];
    let f = |k: &str| n[k].as_f64().unwrap();
    (f("x"), f("y"), f("width"), f("height"))
}

/// A segment passes through the interior of a box (shrunk a little, so a touch at the side does not count).
fn hits(seg: (P, P), r: R) -> bool {
    let (x0, y0, x1, y1) = (r.0 + 1., r.1 + 1., r.0 + r.2 - 1., r.1 + r.3 - 1.);
    let (mut t0, mut t1) = (0f64, 1f64);
    let (dx, dy) = (seg.1 .0 - seg.0 .0, seg.1 .1 - seg.0 .1);
    for (p, q) in [
        (-dx, seg.0 .0 - x0),
        (dx, x1 - seg.0 .0),
        (-dy, seg.0 .1 - y0),
        (dy, y1 - seg.0 .1),
    ] {
        if p == 0. {
            if q < 0. {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0. {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
        }
    }
    t0 < t1 - 1e-9
}

fn dist(p: P, r: R) -> f64 {
    let dx = (r.0 - p.0).max(p.0 - r.0 - r.2).max(0.);
    let dy = (r.1 - p.1).max(p.1 - r.1 - r.3).max(0.);
    dx.hypot(dy)
}

/// What is wrong with the routes of an answer (empty when nothing).
pub fn problems(graph: &Value, scene: &Value) -> Vec<String> {
    let parents: Vec<&str> = graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|n| n["parentId"].as_str())
        .collect();
    let all = scene["nodes"].as_array().unwrap();
    let nodes: Vec<&Value> = all
        .iter()
        .filter(|n| !parents.contains(&n["id"].as_str().unwrap()))
        .collect();
    let boxes = |id: &str| rect(all.iter().find(|n| n["id"] == id).unwrap());
    let mut found = Vec::new();
    for edge in graph["edges"].as_array().unwrap() {
        let id = edge["id"].as_str().unwrap();
        let (s, t) = (
            edge["source"].as_str().unwrap(),
            edge["target"].as_str().unwrap(),
        );
        let Some(route) = scene["routes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
        else {
            found.push(format!("{id}: no route"));
            continue;
        };
        if reverses(route) {
            found.push(format!("{id}: runs back on itself"));
        }
        if crosses_itself(route) {
            found.push(format!("{id}: crosses itself"));
        }
        if s != t {
            for seg in segments(route) {
                for n in &nodes {
                    let nid = n["id"].as_str().unwrap();
                    if nid != s && nid != t && hits(seg, rect(n)) {
                        found.push(format!("{id}: passes through {nid}"));
                    }
                }
            }
            let p = points(route);
            let (first, last) = (p[0], *p.last().unwrap());
            if dist(first, boxes(s)) > dist(first, boxes(t))
                || dist(last, boxes(t)) > dist(last, boxes(s))
            {
                found.push(format!("{id}: not drawn from source to target"));
            }
        }
    }
    found
}

fn import(graph: &Value, extra: Value) -> Value {
    let mut request = json!({"op": "import", "graph": graph, "limit": 200});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    let answer: Value = serde_json::from_str(&dispatch(&request.to_string())).unwrap();
    assert_eq!(answer["ok"], true, "{answer}");
    let scene = json!({"op": "scene", "snapshot": answer["snapshot"]});
    serde_json::from_str::<Value>(&dispatch(&scene.to_string())).unwrap()["scene"].clone()
}

#[test]
fn no_route_runs_back_on_itself_between_close_nodes() {
    let mut all = Vec::new();
    for (name, text) in FIXTURES {
        let graph: Value = serde_json::from_str(text).unwrap();
        for threads in [1, 4] {
            let scene = import(&graph, json!({"threads": threads}));
            let scene = &scene;
            assert!(scene["routes"].is_array(), "{name}: {scene}");
            all.extend(
                problems(&graph, scene)
                    .into_iter()
                    .map(|p| format!("{name} (threads {threads}): {p}")),
            );
        }
    }
    assert!(all.is_empty(), "{}", all.join("\n"));
}

#[test]
fn the_answer_is_the_same_for_any_thread_count() {
    for (name, text) in FIXTURES {
        let graph: Value = serde_json::from_str(text).unwrap();
        let one = import(&graph, json!({"threads": 1}));
        let four = import(&graph, json!({"threads": 4}));
        assert_eq!(one, four, "{name}");
    }
}
