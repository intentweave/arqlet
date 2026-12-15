//! #828 (provisional): a toggle that makes room. `toggle` (open) and `reveal` with `start: {carry: true}` keep every box that the
//! new content does not touch and push only the others, in views of 12 to 500 boxes, layered and organic, without lifted edges.
//! Requests and answers through `dispatch`; the expected answers come from the scene of the view before and from the metrics of
//! the same view laid out whole (an oracle outside the carry).
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn ok(request: Value) -> Value {
    let a = call(request);
    assert_eq!(a["ok"], true, "{a}");
    a
}

/// `p` packages of `f` files of `s` functions: chains in the files, calls between the files, across the packages (a cycle),
/// a self-loop and parallel edges. `p + p*f + p*f*s` boxes.
fn graph(p: usize, f: usize, s: usize, strategy: &str) -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for a in 0..p {
        nodes.push(json!({"id": format!("p{a}"), "kind": "package", "label": format!("p{a}")}));
        for b in 0..f {
            let file = format!("p{a}f{b}");
            nodes.push(
                json!({"id": file, "kind": "file", "label": file, "parentId": format!("p{a}")}),
            );
            for c in 0..s {
                nodes.push(json!({"id": format!("{file}s{c}"), "kind": "fn", "label": format!("s{c}"), "parentId": file}));
                if c > 0 {
                    edges.push(json!({"id": format!("{file}e{c}"), "kind": "calls",
                        "source": format!("{file}s{}", c - 1), "target": format!("{file}s{c}")}));
                }
            }
            if b > 0 {
                edges.push(json!({"id": format!("p{a}g{b}"), "kind": "calls",
                    "source": format!("p{a}f{}s{}", b - 1, s - 1), "target": format!("{file}s0")}));
            }
        }
        let next = (a + 1) % p;
        for k in ["x", "y"] {
            edges.push(json!({"id": format!("{k}{a}"), "kind": "calls",
                "source": format!("p{a}f0s{}", s.min(2) - 1), "target": format!("p{next}f{}s0", f - 1)}));
        }
        edges.push(json!({"id": format!("z{a}"), "kind": "calls",
            "source": format!("p{a}f{}s0", f - 1), "target": format!("p{}f0s{}", (a + 2) % p, s - 1)}));
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": "p0f0s0", "target": "p0f0s0"}));
    json!({"nodes": nodes, "edges": edges, "defaultStrategy": strategy})
}

fn on(snapshot: &Value, mut request: Value) -> Value {
    request["snapshot"] = snapshot.clone();
    request["expectedRevision"] = snapshot["revision"].clone();
    request["expectedLayoutVersion"] = snapshot["layoutVersion"].clone();
    request
}

type Rect = (f64, f64, f64, f64);

fn rects(snapshot: &Value) -> BTreeMap<String, Rect> {
    let scene = ok(json!({"op": "scene", "snapshot": snapshot}))["scene"].clone();
    scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            let b = &n["bounds"];
            let f = |k: &str| b[k].as_f64().unwrap();
            (
                n["id"].as_str().unwrap().to_string(),
                (f("x"), f("y"), f("width"), f("height")),
            )
        })
        .collect()
}

fn metrics(snapshot: &Value) -> Value {
    let snapshot: arqlet_model::Snapshot = serde_json::from_value(snapshot.clone()).unwrap();
    serde_json::to_value(arqlet_layout::published_metrics(&snapshot).unwrap()).unwrap()
}

/// Whether two boxes come within `clear` of each other (a negative `clear`: overlap of a positive area).
fn overlap(a: &Rect, b: &Rect, clear: f64) -> bool {
    a.0 < b.0 + b.2 + clear
        && b.0 < a.0 + a.2 + clear
        && a.1 < b.1 + b.3 + clear
        && b.1 < a.1 + a.3 + clear
}

/// Route ends lie on their boxes, every drawn edge has a route, and a route starts at its source.
fn assert_routes(snapshot: &Value, edges: &Value) {
    let scene = ok(json!({"op": "scene", "snapshot": snapshot}))["scene"].clone();
    let boxes = rects(snapshot);
    let off = |p: &Value, id: &str| {
        let (x, y, w, h) = boxes[id];
        let (px, py) = (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap());
        let (dx, dy) = ((x - px).max(px - x - w), (y - py).max(py - y - h));
        if dx > 0. || dy > 0. {
            dx.max(0.).hypot(dy.max(0.))
        } else {
            -dx.max(dy)
        }
    };
    let routes = scene["routes"].as_array().unwrap();
    for r in routes {
        let pts = r["points"].as_array().unwrap();
        let (s, t) = (r["source"].as_str().unwrap(), r["target"].as_str().unwrap());
        assert!(
            off(pts.first().unwrap(), s) < 0.5,
            "start of {} off {s}",
            r["id"]
        );
        assert!(
            off(pts.last().unwrap(), t) < 0.5,
            "end of {} off {t}",
            r["id"]
        );
    }
    for e in edges.as_array().unwrap() {
        let (s, t) = (e["source"].as_str().unwrap(), e["target"].as_str().unwrap());
        if boxes.contains_key(s) && boxes.contains_key(t) {
            assert!(
                routes.iter().any(|r| r["id"] == e["id"]),
                "no route for {}",
                e["id"]
            );
        }
    }
}

struct Case {
    name: String,
    opened: String,
    answer: Value,
    before: BTreeMap<String, Rect>,
    after: BTreeMap<String, Rect>,
    parent: BTreeMap<String, Option<String>>,
}

/// One carried opening of `id` in the view where `id` was collapsed, checked against the criteria; `reveal` opens it by naming a
/// node below it.
fn carried(p: usize, f: usize, s: usize, strategy: &str, id: &str, reveal: Option<bool>) -> Case {
    let g = graph(p, f, s, strategy);
    let opened_view = ok(json!({"op": "import", "graph": g, "limit": 5000}))["snapshot"].clone();
    let collapsed = ok(on(&opened_view, json!({"op": "toggle", "nodeId": id})))["snapshot"].clone();
    let (request, plain) = match reveal {
        None => (
            json!({"op": "toggle", "nodeId": id, "start": {"carry": true}}),
            json!({"op": "toggle", "nodeId": id}),
        ),
        Some(partial) => {
            let below = if id.contains('f') {
                format!("{id}s0")
            } else {
                format!("{id}f0s0")
            };
            (
                json!({"op": "reveal", "nodeIds": [below], "partial": partial, "start": {"carry": true}}),
                json!({"op": "reveal", "nodeIds": [below], "partial": partial}),
            )
        }
    };
    let answer = ok(on(&collapsed, request));
    let whole = ok(on(&collapsed, plain));
    let after_snapshot = answer["snapshot"].clone();
    let (before, after) = (rects(&collapsed), rects(&after_snapshot));
    let parent = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["id"].as_str().unwrap().to_string(),
                n["parentId"].as_str().map(String::from),
            )
        })
        .collect();
    let name = format!("{p}x{f}x{s} {strategy} {id} {reveal:?}");
    assert!(
        answer["declined"].is_null(),
        "{name}: {}",
        answer["declined"]
    );
    let c = Case {
        name,
        opened: id.to_string(),
        answer,
        before,
        after,
        parent,
    };
    // Criterion 2: no line-node hit and no overlap that the view laid out whole does not have; complete routes.
    let (mine, fresh) = (metrics(&after_snapshot), metrics(&whole["snapshot"]));
    for key in ["lineNodeHits", "siblingOverlaps", "crossBranchOverlaps"] {
        assert!(
            mine[key].as_u64() <= fresh[key].as_u64(),
            "{}: {key} {} against {} laid out whole",
            c.name,
            mine[key],
            fresh[key]
        );
    }
    // No more geometry issues of any kind (`minimum_gap` included) than the same toggle laid out whole.
    let issues = |s: &Value| s["geometryIssues"].as_array().map_or(0, Vec::len);
    assert!(
        issues(&after_snapshot) <= issues(&whole["snapshot"]),
        "{}: {} geometry issues against {} laid out whole: {}",
        c.name,
        issues(&after_snapshot),
        issues(&whole["snapshot"]),
        after_snapshot["geometryIssues"]
    );
    assert_routes(&after_snapshot, &g["edges"]);
    c
}

fn is_under<'a>(parent: &'a BTreeMap<String, Option<String>>, mut id: &'a str, top: &str) -> bool {
    loop {
        if id == top {
            return true;
        }
        match parent.get(id) {
            Some(Some(p)) => id = p,
            _ => return false,
        }
    }
}

/// Criterion 1: what the report says is what the scene says, and a box moves only when the grown area (or a box that was
/// pushed) is in its way.
fn assert_room(c: &Case) {
    let a = &c.answer;
    let kept: Vec<&str> = a["kept"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k.as_str().unwrap())
        .collect();
    let moved: BTreeMap<&str, (f64, f64)> = a["moved"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["id"].as_str().unwrap(),
                (m["dx"].as_f64().unwrap(), m["dy"].as_f64().unwrap()),
            )
        })
        .collect();
    for id in &kept {
        let (b, r) = (c.before[*id], c.after[*id]);
        // Tolerance 0: the position is the same to the bit (a container that grows keeps its place; its size is not one).
        assert!(
            (b.0, b.1) == (r.0, r.1),
            "{}: {id} is listed as kept but went from {b:?} to {r:?}",
            c.name
        );
    }
    for id in c.before.keys() {
        assert!(
            kept.contains(&id.as_str()) || moved.contains_key(id.as_str()),
            "{}: {id} neither kept nor moved",
            c.name
        );
    }
    // The grown boxes: the opened container and the ancestors that got larger.
    let grown: Vec<&String> = c
        .before
        .keys()
        .filter(|id| {
            c.after[*id].2 > c.before[*id].2 + 1e-9
                || c.after[*id].3 > c.before[*id].3 + 1e-9
                || **id == c.opened
        })
        .collect();
    assert!(grown.contains(&&c.opened), "{}", c.name);
    for (id, (dx, dy)) in &moved {
        let before = c.before[*id];
        // Justified: the old area overlaps a grown box (that is not its ancestor or below it), or comes within the clearance of
        // the new area of a box that moved (the ripple), or lies in a container that moved.
        let by_container = c.parent[*id]
            .as_deref()
            .is_some_and(|p| moved.contains_key(p));
        let by_growth = grown.iter().any(|g| {
            !is_under(&c.parent, id, g)
                && !is_under(&c.parent, g, id)
                && overlap(&before, &c.after[*g], 12.)
        });
        let by_ripple = moved.keys().any(|o| {
            o != id
                && !is_under(&c.parent, id, o)
                && !is_under(&c.parent, o, id)
                && overlap(&before, &c.after[*o], 12.)
        });
        assert!(
            by_container || by_growth || by_ripple,
            "{}: {id} moved by ({dx}, {dy}) with nothing in its way",
            c.name
        );
    }
    // Boxes that do not nest do not overlap.
    let ids: Vec<&String> = c
        .after
        .keys()
        .filter(|id| c.parent.contains_key(*id))
        .collect();
    for (i, x) in ids.iter().enumerate() {
        for y in &ids[i + 1..] {
            if is_under(&c.parent, x, y) || is_under(&c.parent, y, x) {
                continue;
            }
            assert!(
                !overlap(&c.after[*x], &c.after[*y], -1e-9),
                "{}: {x} and {y} overlap",
                c.name
            );
        }
    }
    eprintln!(
        "{}: {} boxes before, {} kept, {} moved, {} added",
        c.name,
        c.before.len(),
        kept.len(),
        moved.len(),
        a["added"].as_array().unwrap().len()
    );
}

const SIZES: [(usize, usize, usize); 4] = [(2, 2, 2), (4, 3, 4), (6, 4, 6), (8, 6, 8)];
/// Organic views carry up to 170 boxes; at 440 the router cannot lead the routes around the boxes (it declines, and the answer
/// says so: `organic_beyond_the_router_declines_and_says_so`).
const ORGANIC: [(usize, usize, usize); 3] = [(2, 2, 2), (4, 3, 4), (6, 4, 6)];

#[test]
fn opening_a_package_keeps_the_boxes_that_are_not_in_the_way_layered() {
    for (p, f, s) in SIZES {
        for id in ["p1", "p0"] {
            assert_room(&carried(p, f, s, "none", id, None));
        }
    }
}

#[test]
fn opening_a_package_keeps_the_boxes_that_are_not_in_the_way_organic() {
    for (p, f, s) in ORGANIC {
        assert_room(&carried(p, f, s, "organic", "p1", None));
    }
}

#[test]
fn opening_a_file_keeps_the_boxes_that_are_not_in_the_way() {
    for strategy in ["none", "organic"] {
        for (p, f, s) in SIZES {
            assert_room(&carried(p, f, s, strategy, "p1f1", None));
        }
    }
}

#[test]
fn reveal_keeps_the_boxes_that_are_not_in_the_way() {
    for (strategy, sizes) in [("none", SIZES.as_slice()), ("organic", ORGANIC.as_slice())] {
        for (p, f, s) in sizes.iter().copied() {
            for partial in [false, true] {
                assert_room(&carried(p, f, s, strategy, "p1", Some(partial)));
            }
        }
    }
}

#[test]
fn organic_beyond_the_router_declines_and_says_so() {
    let g = graph(8, 6, 8, "organic");
    let view = ok(json!({"op": "import", "graph": g, "limit": 5000}))["snapshot"].clone();
    let collapsed = ok(on(&view, json!({"op": "toggle", "nodeId": "p1"})))["snapshot"].clone();
    let a = ok(on(
        &collapsed,
        json!({"op": "toggle", "nodeId": "p1", "start": {"carry": true}}),
    ));
    // Either the room was made (and the places kept), or the view was laid out whole and the answer says why.
    assert!(
        a["declined"].is_string() || a["moved"].as_array().unwrap().len() < 100,
        "{a}"
    );
    let required = call(on(
        &collapsed,
        json!({"op": "toggle", "nodeId": "p1", "start": {"carry": "required"}}),
    ));
    assert!(
        required["ok"] == true
            || required["error"]
                .as_str()
                .unwrap()
                .contains("carry was required")
    );
}

/// The measurement of criterion 3 (`benchmarks/results/toggle-room-20261215.md`): not a test. `ROOM_MODE` is `none` (set up
/// only), `fresh` (the toggle laid out whole) or `room` (with `start.carry`), `ROOM_REPS` repeats, `ROOM_SIZE` is `p,f,s`,
/// `ROOM_STRATEGY` the strategy, `ROOM_ID` the container. Run the binary under `/usr/bin/time -l` for the instructions retired.
#[test]
#[ignore]
fn cost_of_room_against_a_layout_whole() {
    let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
    let size: Vec<usize> = env("ROOM_SIZE", "4,3,4")
        .split(',')
        .map(|n| n.parse().unwrap())
        .collect();
    let g = graph(size[0], size[1], size[2], &env("ROOM_STRATEGY", "none"));
    let id = env("ROOM_ID", "p1");
    let view = ok(json!({"op": "import", "graph": g, "limit": 5000}))["snapshot"].clone();
    let collapsed = ok(on(&view, json!({"op": "toggle", "nodeId": id})))["snapshot"].clone();
    let request = match env("ROOM_MODE", "none").as_str() {
        "fresh" => Some(json!({"op": "toggle", "nodeId": id})),
        "room" => Some(json!({"op": "toggle", "nodeId": id, "start": {"carry": true}})),
        _ => None,
    };
    let reps: usize = env("ROOM_REPS", "1").parse().unwrap();
    let text = request.map(|r| on(&collapsed, r).to_string());
    for _ in 0..reps {
        if let Some(text) = &text {
            let a: Value = serde_json::from_str(&dispatch(text)).unwrap();
            assert_eq!(a["ok"], true);
            assert!(a["declined"].is_null(), "{}", a["declined"]);
        }
    }
}

#[test]
fn reveal_more_with_start_carries_too() {
    let g = graph(4, 3, 4, "none");
    let view = ok(json!({"op": "import", "graph": g, "limit": 5000}))["snapshot"].clone();
    let collapsed = ok(on(&view, json!({"op": "toggle", "nodeId": "p1"})))["snapshot"].clone();
    let more = json!({"container": "p1", "count": 2});
    let a = ok(on(
        &collapsed,
        json!({"op": "reveal", "more": more, "start": {"carry": true}}),
    ));
    assert!(a["declined"].is_null(), "{}", a["declined"]);
    assert!(!a["added"].as_array().unwrap().is_empty());
    assert!(!a["kept"].as_array().unwrap().is_empty());
    // Without `start` the request is the typed one and answers as before: the same view.
    let plain = ok(on(&collapsed, json!({"op": "reveal", "more": more})));
    assert_eq!(
        rects(&plain["snapshot"]).keys().collect::<Vec<_>>(),
        rects(&a["snapshot"]).keys().collect::<Vec<_>>()
    );
}
