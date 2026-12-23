//! #1138 (provisional): `options.nodeNames`, the name of a block outside its box. Requests and answers through `dispatch`; the
//! expected answers are geometric facts on the scene, counted here by independent code (a segment against a rectangle), not by the
//! engine's own metrics: no route runs through a name, boxes and declared ports keep their size and offsets, the name follows the
//! orientation, and it holds for nodes shown later.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn run(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

/// First column a1..a3, a block b and c after them; every block has an input on the left and an output on the right.
fn graph() -> Value {
    let ids = ["a1", "a2", "a3", "b", "c"];
    let nodes: Vec<Value> = ids
        .iter()
        .map(|id| json!({"id": id, "kind": "block", "label": id}))
        .collect();
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "wire", "source": s, "target": t});
    let mut ports = Vec::new();
    for id in ids {
        ports.push(json!({"id": format!("{id}.in"), "nodeId": id, "side": "left", "offset": 0.5}));
        ports
            .push(json!({"id": format!("{id}.out"), "nodeId": id, "side": "right", "offset": 0.5}));
    }
    json!({
        "nodes": nodes,
        "edges": [edge("a1b", "a1", "b"), edge("a2b", "a2", "b"), edge("a3c", "a3", "c"), edge("a1c", "a1", "c"), edge("bc", "b", "c")],
        "ports": ports,
        "edgePorts": [
            {"edgeId": "a1b", "sourcePort": "a1.out", "targetPort": "b.in"},
            {"edgeId": "a2b", "sourcePort": "a2.out", "targetPort": "b.in"},
            {"edgeId": "a3c", "sourcePort": "a3.out", "targetPort": "c.in"},
            {"edgeId": "a1c", "sourcePort": "a1.out", "targetPort": "c.in"},
            {"edgeId": "bc", "sourcePort": "b.out", "targetPort": "c.in"}
        ]
    })
}

/// The names are wider than the boxes (80), so lines in the channel beside a column run through them, and two lines high.
fn name_width(i: usize) -> f64 {
    100. + 30. * (i % 3) as f64
}

fn options(names: bool) -> Value {
    let mut sizes = serde_json::Map::new();
    let mut named = serde_json::Map::new();
    for (i, id) in ["a1", "a2", "a3", "b", "c"].iter().enumerate() {
        sizes.insert(id.to_string(), json!({"width": 80, "height": 50}));
        named.insert(
            id.to_string(),
            json!({"text": format!("Block {id}\nsecond line"), "width": name_width(i), "height": 32}),
        );
    }
    let mut o =
        json!({"nodeSizes": sizes, "appearance": {"showPorts": true, "declaredPorts": true}});
    if names {
        o["nodeNames"] = Value::Object(named);
    }
    o
}

fn scene_of(options: Value) -> Value {
    let imported = run(json!({"op": "import", "graph": graph(), "limit": 40, "options": options}));
    assert_eq!(imported["ok"], true, "{imported}");
    let scene = run(json!({"op": "scene", "snapshot": imported["snapshot"]}));
    assert_eq!(scene["ok"], true, "{scene}");
    scene["scene"].clone()
}

type R = [f64; 4];

fn rect(v: &Value) -> R {
    ["x", "y", "width", "height"].map(|k| v[k].as_f64().unwrap())
}

fn node_bounds(scene: &Value, id: &str) -> R {
    let n = scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id);
    rect(&n.unwrap_or_else(|| panic!("{id} not in the scene"))["bounds"])
}

fn names(scene: &Value) -> Vec<(String, R)> {
    scene["labels"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["kind"] == "name")
        .map(|l| (l["id"].as_str().unwrap().to_string(), rect(&l["bounds"])))
        .collect()
}

fn polylines(scene: &Value) -> Vec<(String, Vec<(f64, f64)>)> {
    scene["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let points = r["points"].as_array().unwrap();
            (
                r["id"].as_str().unwrap().to_string(),
                points
                    .iter()
                    .map(|p| (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap()))
                    .collect(),
            )
        })
        .collect()
}

/// Whether the segment a-b meets the interior of the rectangle (Liang-Barsky, so slanted segments count too).
fn segment_in(a: (f64, f64), b: (f64, f64), r: R) -> bool {
    let (mut t0, mut t1) = (0f64, 1f64);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    for (p, q) in [
        (-dx, a.0 - r[0]),
        (dx, r[0] + r[2] - a.0),
        (-dy, a.1 - r[1]),
        (dy, r[1] + r[3] - a.1),
    ] {
        if p == 0. {
            if q <= 1e-9 {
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
    t1 - t0 > 1e-9
}

/// Routes that run through the rectangles, as (route, rectangle number) pairs.
fn through(scene: &Value, rects: &[R]) -> Vec<(String, usize)> {
    let mut found = Vec::new();
    for (id, points) in polylines(scene) {
        for (i, r) in rects.iter().enumerate() {
            if points.windows(2).any(|w| segment_in(w[0], w[1], *r)) {
                found.push((id.clone(), i));
            }
        }
    }
    found
}

fn bends(scene: &Value) -> usize {
    polylines(scene)
        .iter()
        .map(|(_, p)| {
            p.windows(3)
                .filter(|w| {
                    let cross = (w[1].0 - w[0].0) * (w[2].1 - w[1].1)
                        - (w[1].1 - w[0].1) * (w[2].0 - w[1].0);
                    cross.abs() > 1e-9
                })
                .count()
        })
        .sum()
}

fn crossings(scene: &Value) -> usize {
    let routes = polylines(scene);
    let mut count = 0;
    for (i, (_, a)) in routes.iter().enumerate() {
        for (_, b) in &routes[i + 1..] {
            for s in a.windows(2) {
                for t in b.windows(2) {
                    if proper(s[0], s[1], t[0], t[1]) {
                        count += 1;
                    }
                }
            }
        }
    }
    count
}

fn proper(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    let side = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| {
        (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
    };
    let (d1, d2, d3, d4) = (side(c, d, a), side(c, d, b), side(a, b, c), side(a, b, d));
    d1 * d2 < -1e-9 && d3 * d4 < -1e-9
}

fn overlap(a: R, b: R) -> bool {
    a[0] < b[0] + b[2] - 1e-9
        && b[0] < a[0] + a[2] - 1e-9
        && a[1] < b[1] + b[3] - 1e-9
        && b[1] < a[1] + a[3] - 1e-9
}

fn port(scene: &Value, id: &str) -> (f64, f64) {
    let p = scene["ports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id);
    let p = &p.unwrap_or_else(|| panic!("port {id} missing"))["position"];
    (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap())
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

const IDS: [&str; 5] = ["a1", "a2", "a3", "b", "c"];

#[test]
fn a_name_lies_below_its_box_and_box_and_ports_keep_size_and_offsets() {
    let plain = scene_of(options(false));
    let scene = scene_of(options(true));
    let listed = names(&scene);
    assert_eq!(listed.len(), IDS.len(), "{scene}");
    for (i, id) in IDS.iter().enumerate() {
        let b = node_bounds(&scene, id);
        assert_eq!((b[2], b[3]), (80., 50.), "{id}: the box keeps its size");
        let (_, label) = listed.iter().find(|(n, _)| n == id).unwrap();
        // The host's measured size is kept; the name is below the box, centred under it, with room between.
        assert_eq!((label[2], label[3]), (name_width(i), 32.), "{id}");
        assert!(
            label[1] >= b[1] + b[3] + 4. - 1e-6,
            "{id}: {label:?} is not below {b:?}"
        );
        assert!(
            close(label[0] + label[2] / 2., b[0] + b[2] / 2.),
            "{id}: not centred"
        );
        // The declared ports lie on the box at their offsets: left and right, in the middle of the side.
        let (x, y) = port(&scene, &format!("{id}.in"));
        assert!(
            close(x, b[0]) && close(y, b[1] + b[3] * 0.5),
            "{id}.in at ({x}, {y}) of {b:?}"
        );
        let (x, y) = port(&scene, &format!("{id}.out"));
        assert!(
            close(x, b[0] + b[2]) && close(y, b[1] + b[3] * 0.5),
            "{id}.out at ({x}, {y}) of {b:?}"
        );
        // The same block without a name is the same size.
        let q = node_bounds(&plain, id);
        assert_eq!((q[2], q[3]), (b[2], b[3]));
    }
}

#[test]
fn no_route_runs_through_a_name_and_the_names_keep_clear_of_boxes_and_each_other() {
    let scene = scene_of(options(true));
    let listed = names(&scene);
    let rects: Vec<R> = listed.iter().map(|(_, r)| *r).collect();
    assert_eq!(through(&scene, &rects), vec![], "{scene}");
    let boxes: Vec<R> = IDS.iter().map(|id| node_bounds(&scene, id)).collect();
    for (i, r) in rects.iter().enumerate() {
        for (j, b) in boxes.iter().enumerate() {
            assert!(
                !overlap(*r, *b),
                "name of {} over the box of {}",
                listed[i].0,
                IDS[j]
            );
        }
        for s in &rects[i + 1..] {
            assert!(!overlap(*r, *s), "two names overlap");
        }
    }
    // The engine says the same: no conflict of any kind (a route through a node or a name).
    assert_eq!(
        scene["conflicts"].as_array().map_or(0, Vec::len),
        0,
        "{scene}"
    );
}

/// What the host does today: it draws the name where it likes, below the box, in a drawing laid out without it. Lines run through them.
#[test]
fn today_the_lines_run_through_the_names_a_host_draws() {
    let plain = scene_of(options(false));
    let mut hosts = Vec::new();
    for (i, id) in IDS.iter().enumerate() {
        let b = node_bounds(&plain, id);
        let w = name_width(i);
        hosts.push([b[0] + b[2] / 2. - w / 2., b[1] + b[3] + 4., w, 32.]);
    }
    assert!(
        !through(&plain, &hosts).is_empty(),
        "the case does not show the finding: {plain}"
    );
}

#[test]
fn crossings_and_bends_are_no_worse_than_without_names() {
    let plain = scene_of(options(false));
    let scene = scene_of(options(true));
    assert!(
        crossings(&scene) <= crossings(&plain),
        "{} against {}",
        crossings(&scene),
        crossings(&plain)
    );
    assert!(
        bends(&scene) <= bends(&plain) + 0,
        "{} against {}",
        bends(&scene),
        bends(&plain)
    );
}

fn error_of(request: Value) -> String {
    let answer = run(request);
    assert_eq!(answer["ok"], false, "{answer}");
    answer["error"].as_str().unwrap_or_default().to_string()
}

/// The own bottom of a block turned by `orientation` (mirror, then clockwise) is where the name lies: rotate 90 left, 180 top,
/// 270 right, a mirror alone (left to right) leaves it below. The ports are the block's own, turned too; they stay on the box.
#[test]
fn the_name_follows_the_orientation_as_defined() {
    let cases = [
        (json!({"rotate": 90}), "left"),
        (json!({"rotate": 180}), "top"),
        (json!({"rotate": 270}), "right"),
        (json!({"mirror": true}), "bottom"),
        (json!({"rotate": 90, "mirror": true}), "left"),
    ];
    for (orientation, side) in cases {
        let mut o = options(true);
        for id in IDS {
            o["nodeNames"][id]["placement"] = json!("orientation");
        }
        o["nodeOrientation"] = json!({"b": orientation});
        // A block turned so that its input lies on the trailing side ranks as a back edge: no line has to wrap around it.
        o["orientationBackEdges"] = json!(true);
        let scene = scene_of(o);
        let (_, label) = names(&scene).into_iter().find(|(n, _)| n == "b").unwrap();
        let b = node_bounds(&scene, "b");
        assert_eq!(
            (b[2], b[3]),
            (80., 50.),
            "{orientation}: the measured box stays"
        );
        let (cx, cy) = (b[0] + b[2] / 2., b[1] + b[3] / 2.);
        let (lx, ly) = (label[0] + label[2] / 2., label[1] + label[3] / 2.);
        match side {
            "left" => assert!(
                label[0] + label[2] <= b[0] - 4. + 1e-6 && close(ly, cy),
                "{orientation}: {label:?} {b:?}"
            ),
            "right" => assert!(
                label[0] >= b[0] + b[2] + 4. - 1e-6 && close(ly, cy),
                "{orientation}: {label:?} {b:?}"
            ),
            "top" => assert!(
                label[1] + label[3] <= b[1] - 4. + 1e-6 && close(lx, cx),
                "{orientation}: {label:?} {b:?}"
            ),
            _ => assert!(
                label[1] >= b[1] + b[3] + 4. - 1e-6 && close(lx, cx),
                "{orientation}: {label:?} {b:?}"
            ),
        }
        // Every declared port of the block lies on the border of its box, on its turned side, in the middle of it.
        for p in ["b.in", "b.out"] {
            let (x, y) = port(&scene, p);
            let turned = scene["ports"]
                .as_array()
                .unwrap()
                .iter()
                .find(|q| q["id"] == p)
                .unwrap()["side"]
                .as_str()
                .unwrap()
                .to_string();
            let (ex, ey) = match turned.as_str() {
                "left" => (b[0], cy),
                "right" => (b[0] + b[2], cy),
                "top" => (cx, b[1]),
                _ => (cx, b[1] + b[3]),
            };
            assert!(
                close(x, ex) && close(y, ey),
                "{orientation}: {p} at ({x}, {y}), expected ({ex}, {ey}) on {turned}"
            );
        }
        let rects: Vec<R> = names(&scene).iter().map(|(_, r)| *r).collect();
        assert_eq!(through(&scene, &rects), vec![], "{orientation}: {scene}");
        // The engine names no conflict with a name either (the router's own weakness, a line back through its own block when the
        // ports face away from its target, is not what this checks).
        let conflicts = scene["conflicts"].as_array().cloned().unwrap_or_default();
        assert!(
            conflicts
                .iter()
                .all(|c| !c["reason"].as_str().unwrap().contains("name")),
            "{orientation}: {conflicts:?}"
        );
        let boxes: Vec<R> = IDS.iter().map(|id| node_bounds(&scene, id)).collect();
        for (i, r) in rects.iter().enumerate() {
            assert!(
                boxes.iter().all(|b| !overlap(*r, *b)),
                "{orientation}: name {i} over a box"
            );
            assert!(
                rects[i + 1..].iter().all(|s| !overlap(*r, *s)),
                "{orientation}: names overlap"
            );
        }
    }
}

#[test]
fn what_the_footprint_cannot_follow_is_refused_by_name() {
    let import = |options: Value| {
        error_of(json!({"op": "import", "graph": graph(), "limit": 40, "options": options}))
    };
    assert!(
        import(json!({"nodeNames": {"nope": {"text": "x", "width": 10, "height": 10}}}))
            .contains("unknown node: nope")
    );
    assert!(
        import(json!({"nodeNames": {"a1": {"text": "x", "width": 0, "height": 10}}}))
            .contains("a1")
    );
    // A port declared on the side the name takes: below the block, a port at the bottom (own frame, turned by 90: the right one).
    let on_the_side = import(
        json!({"nodeOrientation": {"a1": {"rotate": 90}}, "nodeNames": {"a1": {"text": "x", "width": 10, "height": 10}}}),
    );
    assert!(
        on_the_side.contains("Name of a1") && on_the_side.contains("a1.out"),
        "{on_the_side}"
    );
    let with_text = import(
        json!({"nodeText": {"a1": {"text": "x", "width": 10, "height": 10}}, "nodeNames": {"a1": {"text": "x", "width": 10, "height": 10}}}),
    );
    assert!(with_text.contains("text block"), "{with_text}");
    let rows = import(
        json!({"nodeRows": {"a1": [{"id": "r", "label": "r", "width": 20, "height": 10}]}, "nodeNames": {"a1": {"text": "x", "width": 10, "height": 10}}}),
    );
    assert!(rows.contains("rows"), "{rows}");
}

#[test]
fn an_empty_option_changes_nothing() {
    let plain =
        run(json!({"op": "import", "graph": graph(), "limit": 40, "options": options(false)}));
    let mut o = options(false);
    o["nodeNames"] = json!({});
    let empty = run(json!({"op": "import", "graph": graph(), "limit": 40, "options": o}));
    assert_eq!(plain["snapshot"], empty["snapshot"]);
}

/// The same blocks inside a container: shown later by `toggle` and `reveal`, a name lies where the full expanded view has it,
/// next to its box, with no route through it.
mod later {
    use super::*;
    use arqlet_runtime::engine_session::EngineSession;

    fn graph() -> Value {
        let node = |id: &str, parent: Option<&str>| match parent {
            Some(p) => json!({"id": id, "kind": "block", "label": id, "parentId": p}),
            None => json!({"id": id, "kind": "block", "label": id}),
        };
        let mut ports = Vec::new();
        for id in ["g/a", "g/b", "g/c", "d"] {
            ports.push(
                json!({"id": format!("{id}.in"), "nodeId": id, "side": "left", "offset": 0.5}),
            );
            ports.push(
                json!({"id": format!("{id}.out"), "nodeId": id, "side": "right", "offset": 0.5}),
            );
        }
        let edges = [
            ("ab", "g/a", "g/b"),
            ("ac", "g/a", "g/c"),
            ("bc", "g/b", "g/c"),
            ("cd", "g/c", "d"),
            ("ad", "g/a", "d"),
        ];
        json!({
            "nodes": [node("g", None), node("g/a", Some("g")), node("g/b", Some("g")), node("g/c", Some("g")), node("d", None)],
            "edges": edges.iter().map(|(id, s, t)| json!({"id": id, "kind": "wire", "source": s, "target": t})).collect::<Vec<_>>(),
            "ports": ports,
            "edgePorts": edges.iter().map(|(id, s, t)| json!({"edgeId": id, "sourcePort": format!("{s}.out"), "targetPort": format!("{t}.in")})).collect::<Vec<_>>()
        })
    }

    fn options() -> Value {
        let mut o = json!({"nodeSizes": {}, "nodeNames": {}, "appearance": {"showPorts": true, "declaredPorts": true}});
        for (i, id) in ["g/a", "g/b", "g/c", "d"].iter().enumerate() {
            o["nodeSizes"][id] = json!({"width": 80, "height": 50});
            o["nodeNames"][id] =
                json!({"text": format!("Block {id}"), "width": 90 + 20 * i as i64, "height": 18});
        }
        o
    }

    fn session(limit: usize) -> EngineSession {
        let mut s = EngineSession::new();
        let opened = s.run_value(
            &json!({"op": "import", "graph": graph(), "limit": limit, "options": options()}),
        );
        assert_eq!(opened["ok"], true, "{opened}");
        s
    }

    fn op(s: &mut EngineSession, request: Value) {
        let a = s.run_value(&request);
        assert_eq!(a["ok"], true, "{a}");
    }

    fn scene_of(s: &mut EngineSession) -> Value {
        let a = s.run_value(&json!({"op": "scene"}));
        assert_eq!(a["ok"], true, "{a}");
        a["scene"].clone()
    }

    /// Every shown node with a name: the name has the host's size, lies below the unchanged box, clear of the other boxes, names and routes.
    fn attached_and_free(scene: &Value, shown: &[&str]) {
        let listed = names(scene);
        for id in shown {
            let (_, label) = listed
                .iter()
                .find(|(n, _)| n == id)
                .unwrap_or_else(|| panic!("no name for {id}: {scene}"));
            let b = node_bounds(scene, id);
            assert_eq!((b[2], b[3]), (80., 50.), "{id}");
            assert_eq!(label[3], 18., "{id}");
            assert!(
                label[1] >= b[1] + b[3] + 4. - 1e-6
                    && close(label[0] + label[2] / 2., b[0] + b[2] / 2.),
                "{id}: {label:?} {b:?}"
            );
        }
        assert_eq!(
            listed.len(),
            shown.len(),
            "names of nodes that are not shown"
        );
        let rects: Vec<R> = listed.iter().map(|(_, r)| *r).collect();
        assert_eq!(through(scene, &rects), vec![], "{scene}");
        for (i, r) in rects.iter().enumerate() {
            for n in scene["nodes"].as_array().unwrap() {
                assert!(
                    n["container"] == true || !overlap(*r, rect(&n["bounds"])),
                    "name {i} over node {}",
                    n["id"]
                );
            }
            assert!(rects[i + 1..].iter().all(|s| !overlap(*r, *s)));
        }
    }

    #[test]
    fn a_toggle_shows_the_node_with_its_name() {
        let mut s = session(100);
        let all = scene_of(&mut s);
        attached_and_free(&all, &["g/a", "g/b", "g/c", "d"]);
        op(&mut s, json!({"op": "toggle", "nodeId": "g"}));
        attached_and_free(&scene_of(&mut s), &["d"]);
        op(&mut s, json!({"op": "toggle", "nodeId": "g"}));
        let again = scene_of(&mut s);
        attached_and_free(&again, &["g/a", "g/b", "g/c", "d"]);
        // The names have the sizes of the full view, relative to their boxes.
        for id in ["g/a", "g/b", "g/c", "d"] {
            let rel = |scene: &Value| {
                let (_, l) = names(scene).into_iter().find(|(n, _)| n == id).unwrap();
                let b = node_bounds(scene, id);
                [l[0] - b[0], l[1] - b[1], l[2], l[3]]
            };
            assert_eq!(rel(&again), rel(&all), "{id}");
        }
    }

    #[test]
    fn a_reveal_shows_the_node_with_its_name() {
        let mut s = session(100);
        op(
            &mut s,
            json!({"op": "toggle", "containers": "all", "to": "collapsed"}),
        );
        assert!(names(&scene_of(&mut s)).iter().all(|(n, _)| n == "d"));
        op(
            &mut s,
            json!({"op": "reveal", "nodeIds": ["g/a", "g/c"], "partial": false}),
        );
        let scene = scene_of(&mut s);
        let shown: Vec<&str> = names(&scene)
            .iter()
            .map(|(n, _)| n.as_str())
            .map(|n| IDS_LATER.iter().find(|i| **i == n).copied().unwrap())
            .collect();
        assert!(shown.contains(&"g/a") && shown.contains(&"g/c"), "{scene}");
        attached_and_free(&scene, &shown);
    }

    const IDS_LATER: [&str; 4] = ["g/a", "g/b", "g/c", "d"];
}
