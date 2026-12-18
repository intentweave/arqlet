//! #916 (provisional): `start.carry` on `toggle` and `reveal` in views with bus lines. The boxes the toggle does not touch keep
//! their places by id and the bus drawing (bars, taps) is made again from them; where the drawing cannot be continued the answer
//! says why, naming the box or bus that blocks it. Requests and answers through `dispatch`.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Vehicle with a backbone, three zones (container, zone controller, a bus line of its own, three units) and a brake unit.
const ZONAL: &str = include_str!("../../../benchmarks/datasets/vehicle-zonal.json");

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn ok(request: Value) -> Value {
    let a = call(request);
    assert_eq!(a["ok"], true, "{a}");
    a
}

fn graph() -> Value {
    serde_json::from_str(ZONAL).unwrap()
}

fn on(snapshot: &Value, mut request: Value) -> Value {
    request["snapshot"] = snapshot.clone();
    request["expectedRevision"] = snapshot["revision"].clone();
    request["expectedLayoutVersion"] = snapshot["layoutVersion"].clone();
    request
}

fn scene(snapshot: &Value) -> Value {
    ok(json!({"op": "scene", "snapshot": snapshot}))["scene"].clone()
}

type Boxes = BTreeMap<String, [f64; 4]>;

/// Absolute boxes of the scene, by id.
fn boxes(scene: &Value) -> Boxes {
    scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            let b = &n["bounds"];
            let f = |k: &str| b[k].as_f64().unwrap();
            (
                n["id"].as_str().unwrap().to_string(),
                [f("x"), f("y"), f("width"), f("height")],
            )
        })
        .collect()
}

fn disjoint(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] + a[2] <= b[0] + 1e-6
        || b[0] + b[2] <= a[0] + 1e-6
        || a[1] + a[3] <= b[1] + 1e-6
        || b[1] + b[3] <= a[1] + 1e-6
}

fn contains(outer: &[f64; 4], inner: &[f64; 4]) -> bool {
    inner[0] >= outer[0] - 1e-6
        && inner[1] >= outer[1] - 1e-6
        && inner[0] + inner[2] <= outer[0] + outer[2] + 1e-6
        && inner[1] + inner[3] <= outer[1] + outer[3] + 1e-6
}

/// No two boxes that are neither nested nor equal overlap (the parents of the view say which are nested).
fn assert_no_overlaps(snapshot: &Value, scene: &Value) {
    let b = boxes(scene);
    let parent: BTreeMap<&str, Option<&str>> = snapshot["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n["parentId"].as_str()))
        .collect();
    let nested = |a: &str, z: &str| {
        let mut at = parent.get(a).copied().flatten();
        while let Some(p) = at {
            if p == z {
                return true;
            }
            at = parent.get(p).copied().flatten();
        }
        false
    };
    let ids: Vec<&String> = b.keys().collect();
    for (i, a) in ids.iter().enumerate() {
        for z in &ids[i + 1..] {
            if nested(a, z) || nested(z, a) {
                continue;
            }
            assert!(disjoint(&b[*a], &b[*z]), "{a} and {z} overlap");
        }
    }
}

/// Every edge of the view is a route from its source to its target, and every tap of a bus line runs between its node and the bar
/// in the edge's own direction.
fn assert_complete(snapshot: &Value) {
    let s: arqlet_model::Snapshot = serde_json::from_value(snapshot.clone()).unwrap();
    assert!(s.geometry_issues.is_empty(), "{:?}", s.geometry_issues);
    let abs = arqlet_layout::absolute_all(&s.graph, &s.boxes);
    for e in &s.graph.edges {
        let r = s
            .routes
            .iter()
            .find(|r| r.id == e.id)
            .unwrap_or_else(|| panic!("no route for {}", e.id));
        let at = |p: &arqlet_model::Point, id: &str| {
            let b = &abs[id];
            p.x >= b.x - 0.5
                && p.x <= b.x + b.width + 0.5
                && p.y >= b.y - 0.5
                && p.y <= b.y + b.height + 0.5
        };
        assert!(
            at(&r.points[0], &e.source),
            "{} starts off its source",
            e.id
        );
        assert!(
            at(r.points.last().unwrap(), e.target.as_ref().unwrap()),
            "{} ends off its target",
            e.id
        );
    }
    for bus in s.graph.buses.iter().filter(|b| !b.taps.is_empty()) {
        let line = &s.bus_lines[&bus.id];
        for tap in &bus.taps {
            let points = &line.taps[&tap.edge];
            let (node_end, bar_end) = if tap.to_bus {
                (points.first().unwrap(), points.last().unwrap())
            } else {
                (points.last().unwrap(), points.first().unwrap())
            };
            let b = &abs[tap.node.as_str()];
            assert!(
                node_end.x >= b.x - 0.5
                    && node_end.x <= b.x + b.width + 0.5
                    && node_end.y >= b.y - 0.5
                    && node_end.y <= b.y + b.height + 0.5,
                "tap {} leaves its node {}",
                tap.edge,
                tap.node
            );
            let bar = &line.bar;
            assert!(
                bar_end.x >= bar.x - 0.5
                    && bar_end.x <= bar.x + bar.width + 0.5
                    && bar_end.y >= bar.y - 0.5
                    && bar_end.y <= bar.y + bar.height + 0.5,
                "tap {} misses the bar of {}",
                tap.edge,
                bus.id
            );
        }
    }
}

/// Whether the segment `a`-`b` runs through the inside of `r` (its edge is not inside).
fn segment_enters(
    a: &arqlet_model::Point,
    b: &arqlet_model::Point,
    r: &arqlet_model::Rect,
) -> bool {
    let (x0, x1, y0, y1) = (
        r.x + 0.5,
        r.x + r.width - 0.5,
        r.y + 0.5,
        r.y + r.height - 0.5,
    );
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for (p, q) in [
        (-dx, a.x - x0),
        (dx, x1 - a.x),
        (-dy, a.y - y0),
        (dy, y1 - a.y),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                lo = lo.max(t);
            } else {
                hi = hi.min(t);
            }
        }
    }
    lo < hi
}

/// The bars and taps after a carry are the bus drawing of those places made afresh (the drawing of the view from its own
/// boxes, `apply_bus_lines`), and no tap runs through a box that is neither its node nor holds it.
fn assert_bus_drawing(snapshot: &Value) {
    let s: arqlet_model::Snapshot = serde_json::from_value(snapshot.clone()).unwrap();
    assert!(!s.bus_lines.is_empty());
    let mut fresh = s.clone();
    arqlet_layout::apply_bus_lines(&mut fresh);
    assert_eq!(
        serde_json::to_value(&s.bus_lines).unwrap(),
        serde_json::to_value(&fresh.bus_lines).unwrap(),
        "the bars and taps are not the drawing of these places"
    );
    let abs = arqlet_layout::absolute_all(&s.graph, &s.boxes);
    let parent: BTreeMap<&str, Option<&str>> = s
        .graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let holds = |outer: &str, inner: &str| {
        let mut at = Some(inner);
        while let Some(a) = at {
            if a == outer {
                return true;
            }
            at = parent.get(a).copied().flatten();
        }
        false
    };
    for bus in s.graph.buses.iter().filter(|b| !b.taps.is_empty()) {
        for tap in &bus.taps {
            let points = &s.bus_lines[&bus.id].taps[&tap.edge];
            for (id, rect) in &abs {
                if holds(id, &tap.node) {
                    continue;
                }
                for w in points.windows(2) {
                    assert!(
                        !segment_enters(&w[0], &w[1], rect),
                        "tap {} of {} runs through {id}",
                        tap.edge,
                        bus.id
                    );
                }
            }
        }
    }
}

/// The view below the lifting threshold with every zone closed: laid out whole by each collapse (a toggle that opens makes room).
fn closed() -> Value {
    let mut s = ok(json!({"op": "import", "graph": graph(), "limit": 100}))["snapshot"].clone();
    for zone in ["zone-front", "zone-left", "zone-right"] {
        s = ok(on(&s, json!({"op": "toggle", "nodeId": zone})))["snapshot"].clone();
    }
    s
}

/// The same with the local toggle of ADR 0037 (`levelOfDetail`, lifted edges).
fn closed_lifted() -> Value {
    let options = json!({"levelOfDetail": {"depth": 0}, "liftEdgesFrom": 0});
    ok(json!({"op": "import", "graph": graph(), "limit": 100, "options": options}))["snapshot"]
        .clone()
}

/// What a toggle with carry did to the places, checked against the scenes before and after: every box said to be kept is
/// where it was (the opened container keeps its corner, not its size), every box said to be moved moved by what is said, no two
/// boxes overlap, every edge is complete in its direction, and no box is left out of the report.
fn assert_continued(before: &Value, a: &Value, opened: &str, tolerance: f64) {
    assert!(a.get("declined").is_none(), "{}", a["declined"]);
    let was = boxes(&scene(before));
    let after_scene = scene(&a["snapshot"]);
    let now = boxes(&after_scene);
    let kept: Vec<&str> = a["kept"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k.as_str().unwrap())
        .collect();
    assert!(!kept.is_empty(), "{a}");
    for id in &kept {
        let (w, n) = (was[*id], now[*id]);
        assert!(
            (w[0] - n[0]).abs() <= tolerance && (w[1] - n[1]).abs() <= tolerance,
            "{id} is said to be kept"
        );
        if *id != opened {
            assert_eq!([w[2], w[3]], [n[2], n[3]], "{id} changed its size");
        }
    }
    for m in a["moved"].as_array().unwrap() {
        let id = m["id"].as_str().unwrap();
        assert!(
            (now[id][0] - was[id][0] - m["dx"].as_f64().unwrap()).abs() < 1e-3,
            "{m}"
        );
        assert!(
            (now[id][1] - was[id][1] - m["dy"].as_f64().unwrap()).abs() < 1e-3,
            "{m}"
        );
    }
    let both = was.keys().filter(|k| now.contains_key(*k)).count();
    assert_eq!(
        kept.len() + a["moved"].as_array().unwrap().len(),
        both,
        "{a}"
    );
    assert_no_overlaps(&a["snapshot"], &after_scene);
    assert_complete(&a["snapshot"]);
    assert_bus_drawing(&a["snapshot"]);
}

#[test]
fn opening_a_zone_with_carry_keeps_the_places_and_draws_the_buses_again() {
    for (s, what) in [(closed(), "makes room"), (closed_lifted(), "local toggle")] {
        let a = ok(on(
            &s,
            json!({"op": "toggle", "nodeId": "zone-front", "start": {"carry": {"tolerance": 0}}}),
        ));
        assert_continued(&s, &a, "zone-front", 0.);
        // The units of the zone are drawn now, with the bus line of the zone, inside the zone.
        let now = boxes(&scene(&a["snapshot"]));
        assert!(
            now.contains_key("zc-front") && now.contains_key("front-headlamps"),
            "{what}"
        );
        assert!(
            a["snapshot"]["busLines"].get("can-front").is_some(),
            "{what}"
        );
        assert!(
            contains(&now["zone-front"], &now["front-headlamps"]),
            "{what}"
        );
        // The other zones are kept or only pushed aside.
        let was = boxes(&scene(&s));
        for z in ["zone-left", "zone-right"] {
            assert_eq!(
                [was[z][2], was[z][3]],
                [now[z][2], now[z][3]],
                "{what}: {z}"
            );
        }
    }
}

#[test]
fn reveal_with_carry_opens_the_way_to_a_unit_and_keeps_the_other_zones() {
    let s = closed();
    let a = ok(on(
        &s,
        json!({"op": "reveal", "nodeIds": ["left-door-left"], "start": {"carry": {"tolerance": 0}}}),
    ));
    assert_continued(&s, &a, "zone-left", 0.);
    assert!(boxes(&scene(&a["snapshot"])).contains_key("left-door-left"));
}

#[test]
fn carry_that_cannot_be_met_names_what_blocks_it() {
    // A pin stops the drawing from being continued; the answer names the pinned node.
    let mut pinned = closed();
    pinned["options"]["pins"] = json!({"central": {"x": 0.0, "y": 0.0}});
    let a = ok(on(
        &pinned,
        json!({"op": "toggle", "nodeId": "zone-front", "start": {"carry": true}}),
    ));
    let why = a["declined"].as_str().unwrap_or_default().to_string();
    assert!(why.contains("central"), "{a}");
}

/// #966: `nodeText` and `nodeRows` of units inside closed zones size the boxes when the zone opens, and the carry still
/// carries (the answer is not declined, the places of the other boxes are kept).
#[test]
fn carry_still_carries_with_sizes_of_hidden_nodes() {
    let sizes = json!({
        "nodeText": {"front-headlamps": {"text": "lamps = 2", "width": 260, "height": 70}},
        "nodeRows": {"zc-front": [{"id": "r1", "label": "r1", "width": 220, "height": 24}]}
    });
    let mut lifted = sizes.clone();
    lifted["levelOfDetail"] = json!({"depth": 0});
    lifted["liftEdgesFrom"] = json!(0);
    let mut plain = ok(json!({"op": "import", "graph": graph(), "limit": 100, "options": sizes}))
        ["snapshot"]
        .clone();
    for zone in ["zone-front", "zone-left", "zone-right"] {
        plain = ok(on(&plain, json!({"op": "toggle", "nodeId": zone})))["snapshot"].clone();
    }
    let lifted = ok(json!({"op": "import", "graph": graph(), "limit": 100, "options": lifted}))
        ["snapshot"]
        .clone();
    for (s, what) in [(plain, "makes room"), (lifted, "local toggle")] {
        let a = ok(on(
            &s,
            json!({"op": "toggle", "nodeId": "zone-front", "start": {"carry": {"tolerance": 0}}}),
        ));
        assert_continued(&s, &a, "zone-front", 0.);
        let now = boxes(&scene(&a["snapshot"]));
        assert!(now["front-headlamps"][2] >= 260., "{what}");
        assert!(now["zc-front"][2] >= 220., "{what}");
    }
}
