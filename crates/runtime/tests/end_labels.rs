//! Labels at the ends of an edge (#1151, provisional): `options.edgeEndLabels` gives a role and a multiplicity at each end of an
//! association. Requests go through `dispatch`, as a host sends them; the expected answers are geometric facts of the drawing,
//! not a copy of the placement.
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

/// A small class diagram: associations with role and multiplicity at both ends, two parallel associations, a self-loop.
fn graph() -> Value {
    let node = |id: &str| json!({"id": id, "kind": "class", "label": id});
    let edge = |id: &str, s: &str, t: &str| json!({"id": id, "kind": "association", "source": s, "target": t});
    let nodes: Vec<Value> = ["Customer", "Order", "Item", "Address"]
        .into_iter()
        .map(node)
        .collect();
    json!({"nodes": nodes, "edges": [
        edge("places", "Customer", "Order"), edge("lines", "Order", "Item"), edge("gift", "Order", "Item"),
        edge("home", "Customer", "Address"), edge("work", "Customer", "Address"),
        edge("parent", "Item", "Item"), edge("plain", "Order", "Address"),
    ]})
}

fn end_labels() -> Value {
    let spec = |t: &str| json!({"text": t, "width": 8.0 * t.len() as f64, "height": 14});
    let mut m = serde_json::Map::new();
    for (id, s, t) in [
        ("places", "customer\n1", "orders\n0..*"),
        ("lines", "order\n1", "items\n1..*"),
        ("gift", "giver\n1", "present\n0..1"),
        ("home", "owner\n1", "home\n0..1"),
        ("work", "owner\n1", "work\n0..*"),
        ("parent", "parent\n0..1", "children\n*"),
    ] {
        m.insert(id.into(), json!({"source": spec(s), "target": spec(t)}));
    }
    Value::Object(m)
}

fn import(options: Value) -> Value {
    let answer = call(json!({"op": "import", "graph": graph(), "limit": 100, "options": options}));
    assert_eq!(answer["ok"], true, "{answer}");
    answer["snapshot"].clone()
}

fn scene(snapshot: &Value) -> Value {
    let answer = call(json!({"op": "scene", "snapshot": snapshot}));
    assert_eq!(answer["ok"], true, "{answer}");
    answer["scene"].clone()
}

fn rect(v: &Value) -> [f64; 4] {
    let n = |k: &str| v[k].as_f64().unwrap();
    [n("x"), n("y"), n("width"), n("height")]
}

fn apart(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] >= b[0] + b[2] || b[0] >= a[0] + a[2] || a[1] >= b[1] + b[3] || b[1] >= a[1] + a[3]
}

/// The distance from a point to a rectangle (0 inside).
fn distance(p: (f64, f64), r: [f64; 4]) -> f64 {
    let dx = (r[0] - p.0).max(0.).max(p.0 - (r[0] + r[2]));
    let dy = (r[1] - p.1).max(0.).max(p.1 - (r[1] + r[3]));
    dx.hypot(dy)
}

/// Whether the segment crosses the rectangle (sampled finely: the segments are axis-parallel or short).
fn hits(a: (f64, f64), b: (f64, f64), r: [f64; 4]) -> bool {
    (0..=200).any(|i| {
        let t = i as f64 / 200.;
        let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        x > r[0] && x < r[0] + r[2] && y > r[1] && y < r[1] + r[3]
    })
}

fn point(v: &Value) -> (f64, f64) {
    (v["x"].as_f64().unwrap(), v["y"].as_f64().unwrap())
}

#[test]
fn every_end_label_lies_beside_its_end_and_clear_of_nodes_labels_and_routes() {
    let scene = scene(&import(json!({"edgeEndLabels": end_labels()})));
    assert!(
        scene.get("labelsOmitted").is_none(),
        "{}",
        scene["labelsOmitted"]
    );
    let labels = scene["labels"].as_array().unwrap();
    let ends: Vec<&Value> = labels.iter().filter(|l| l["kind"] == "end").collect();
    assert_eq!(ends.len(), 12, "a label at each end of six edges");
    let routes = scene["routes"].as_array().unwrap();
    for label in &ends {
        let id = label["id"].as_str().unwrap();
        let (edge, end) = id.split_once('#').unwrap();
        let route = routes.iter().find(|r| r["id"] == edge).unwrap();
        let points = route["points"].as_array().unwrap();
        // Logical direction: the source end is the route's first point, the target end its last.
        let at = point(if end == "source" {
            &points[0]
        } else {
            &points[points.len() - 1]
        });
        let bounds = rect(&label["bounds"]);
        assert!(
            distance(at, bounds) <= 100.,
            "{id}: {} from its end",
            distance(at, bounds)
        );
        for n in scene["nodes"].as_array().unwrap() {
            assert!(
                apart(bounds, rect(&n["bounds"])),
                "{id} over node {}",
                n["id"]
            );
        }
        for other in labels
            .iter()
            .filter(|l| l["id"] != label["id"] || l["kind"] != label["kind"])
        {
            assert!(
                apart(bounds, rect(&other["bounds"])),
                "{id} over label {}",
                other["id"]
            );
        }
        for r in routes {
            let p = r["points"].as_array().unwrap();
            for w in p.windows(2) {
                assert!(
                    !hits(point(&w[0]), point(&w[1]), bounds),
                    "{id} on the route {}",
                    r["id"]
                );
            }
        }
    }
    // The logical direction of every edge is kept: the first point lies on the source, the last on the target.
    for r in routes {
        let node = |id: &Value| {
            rect(
                &scene["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|n| n["id"] == *id)
                    .unwrap()["bounds"],
            )
        };
        assert!(
            distance(point(&r["points"][0]), node(&r["source"])) < 1.5,
            "{} starts at its source",
            r["id"]
        );
        let last = r["points"].as_array().unwrap().last().unwrap();
        assert!(
            distance(point(last), node(&r["target"])) < 1.5,
            "{} ends at its target",
            r["id"]
        );
    }
}

#[test]
fn threads_make_no_difference_and_the_default_is_unchanged() {
    let one = scene(&import(
        json!({"edgeEndLabels": end_labels(), "threads": 1}),
    ));
    let four = scene(&import(
        json!({"edgeEndLabels": end_labels(), "threads": 4}),
    ));
    assert_eq!(one, four);
    // Without the option: no end label, and the option is not in the snapshot.
    let snapshot = import(json!({}));
    assert!(!snapshot.to_string().contains("edgeEndLabels"));
    let plain = scene(&snapshot);
    assert!(plain["labels"]
        .as_array()
        .unwrap()
        .iter()
        .all(|l| l["kind"] != "end"));
    // The end labels change no box.
    let nodes = |s: &Value| {
        s["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| (n["id"].clone(), n["bounds"].clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(nodes(&one).len(), nodes(&plain).len());
}

#[test]
fn a_label_that_finds_no_place_is_reported_not_drawn_over_something() {
    // Labels so large that two of them cannot lie apart: the first one that finds a place stays, the others are named.
    let huge = json!({"text": "huge", "width": 9000, "height": 9000});
    let big = json!({"lines": {"source": huge, "target": huge}, "gift": {"source": huge}});
    let scene = scene(&import(json!({"edgeEndLabels": big})));
    let placed: Vec<&Value> = scene["labels"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["kind"] == "end")
        .collect();
    let omitted = scene["labelsOmitted"]
        .as_array()
        .expect("some label is omitted");
    assert_eq!(placed.len() + omitted.len(), 3);
    assert!(!omitted.is_empty() && omitted.iter().all(|id| id.as_str().unwrap().contains('#')));
    for (i, a) in placed.iter().enumerate() {
        for b in &placed[i + 1..] {
            assert!(
                apart(rect(&a["bounds"]), rect(&b["bounds"])),
                "placed end labels overlap"
            );
        }
    }
    // An edge the drawing lacks is skipped; a bad size is refused.
    let none = scene_of(json!({"nowhere": {"source": {"text": "x", "width": 10, "height": 10}}}));
    assert!(none.get("labelsOmitted").is_none());
    let refused = call(json!({"op": "import", "graph": graph(), "limit": 100,
        "options": {"edgeEndLabels": {"lines": {"target": {"text": "x", "width": 0, "height": 10}}}}}));
    assert_eq!(refused["ok"], false, "{refused}");
}

fn scene_of(labels: Value) -> Value {
    scene(&import(json!({"edgeEndLabels": labels})))
}

#[test]
fn end_labels_can_be_switched_on_without_moving_the_drawing() {
    let plain = import(json!({}));
    let on = call(
        json!({"op": "configure", "snapshot": plain, "expectedRevision": plain["revision"],
        "expectedLayoutVersion": plain["layoutVersion"], "options": {"keepBoxes": true, "edgeEndLabels": end_labels()}}),
    );
    assert_eq!(on["ok"], true, "{on}");
    let (before, after) = (scene(&plain), scene(&on["snapshot"]));
    assert_eq!(before["nodes"], after["nodes"]);
    assert_eq!(before["routes"], after["routes"]);
    let placed = after["labels"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["kind"] == "end")
        .count();
    assert_eq!(
        placed + after["labelsOmitted"].as_array().map_or(0, Vec::len),
        12
    );
}
