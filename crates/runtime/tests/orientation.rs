//! #967 (design, provisional): `options.nodeOrientation`, a rotation (0, 90, 180, 270 clockwise) and a mirror (left to right)
//! per node. Declared ports (`ports`, `side`) are given in the block's own frame; the orientation turns them into the sides
//! of the scene, and ranking follows them: an edge into a port on the trailing side ranks as a back edge, so a mirrored block
//! does not pull its lines across itself. Requests and answers through `dispatch`. The tests are written first and ignored
//! until the option is built.
//!
//! Options (design note). A: per-node `nodeOrientation {rotate, mirror}`; sides of declared ports are turned by it, the rank
//! of an edge follows the turned sides (an edge into a trailing-side port is a back edge; 90/270 on a block only turns its
//! sides and size, ranking sees the edge as a back or forward edge only for left/right ports). B: the rule alone, no option:
//! rank an edge as a back edge when its declared target port is on the trailing side or its source port on the leading side;
//! it needs no new request shape and covers mirror and 180, but not rotation of undeclared ports, shapes or the box's size.
//! Both reuse the back-edge handling of cycles in the layered phases (logical direction kept). Open: single-pass ordering
//! with trailing-side ports (`ports` crate-level fixed sides), shapes (a mirrored circle is itself), trunks and bus taps
//! (taps follow the turned side), and a declared side that conflicts with the rotation (declared sides are the block's own).
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

/// a -> b -> c, left to right; `b` has an input on its left and an output on its right in its own frame.
fn chain() -> Value {
    let node = |id: &str| json!({"id": id, "kind": "block", "label": id});
    json!({
        "nodes": [node("a"), node("b"), node("c")],
        "edges": [
            {"id": "ab", "kind": "wire", "source": "a", "target": "b"},
            {"id": "bc", "kind": "wire", "source": "b", "target": "c"}
        ],
        "ports": [
            {"id": "a.out", "nodeId": "a", "side": "right", "offset": 0.5},
            {"id": "b.in", "nodeId": "b", "side": "left", "offset": 0.5},
            {"id": "b.out", "nodeId": "b", "side": "right", "offset": 0.5},
            {"id": "c.in", "nodeId": "c", "side": "left", "offset": 0.5}
        ],
        "edgePorts": [
            {"edgeId": "ab", "sourcePort": "a.out", "targetPort": "b.in"},
            {"edgeId": "bc", "sourcePort": "b.out", "targetPort": "c.in"}
        ]
    })
}

fn scene_of(options: Value) -> Value {
    let imported =
        call(json!({"op": "import", "graph": chain(), "limit": 100, "options": options}));
    assert_eq!(imported["ok"], true, "{imported}");
    let scene = call(json!({"op": "scene", "snapshot": imported["snapshot"]}));
    assert_eq!(scene["ok"], true, "{scene}");
    scene["scene"].clone()
}

fn shown() -> Value {
    json!({"appearance": {"showPorts": true, "declaredPorts": true}})
}

fn with(orientation: Value) -> Value {
    let mut o = shown();
    o["nodeOrientation"] = orientation;
    o
}

fn side_of(scene: &Value, port: &str) -> String {
    scene["ports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == port)
        .unwrap_or_else(|| panic!("port {port} missing"))["side"]
        .as_str()
        .unwrap()
        .to_string()
}

fn bounds(scene: &Value, id: &str) -> [f64; 4] {
    let b = &scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap()["bounds"];
    let f = |k: &str| b[k].as_f64().unwrap();
    [f("x"), f("y"), f("width"), f("height")]
}

/// Whether a route's orthogonal segment passes through the inside of a box.
fn crosses(route: &Value, b: [f64; 4]) -> bool {
    let p: Vec<(f64, f64)> = route["points"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap()))
        .collect();
    p.windows(2).any(|w| {
        let (x0, x1) = (w[0].0.min(w[1].0), w[0].0.max(w[1].0));
        let (y0, y1) = (w[0].1.min(w[1].1), w[0].1.max(w[1].1));
        x1 > b[0] + 1e-6 && x0 < b[0] + b[2] - 1e-6 && y1 > b[1] + 1e-6 && y0 < b[1] + b[3] - 1e-6
    })
}

/// 1: a chain with one mirrored block: the in-edge enters on the declared side as mirrored, no line crosses the block, and the
/// edges keep their logical direction.
#[test]
fn a_mirrored_block_takes_its_in_edge_on_the_mirrored_side_and_nothing_crosses_it() {
    for rule in [false, true] {
        mirrored_chain(rule);
    }
}

fn mirrored_chain(rule: bool) {
    let mut options = with(json!({"b": {"mirror": true}}));
    options["orientationBackEdges"] = json!(rule);
    let scene = scene_of(options);
    assert_eq!(side_of(&scene, "b.in"), "right");
    assert_eq!(side_of(&scene, "b.out"), "left");
    let b = bounds(&scene, "b");
    for route in scene["routes"].as_array().unwrap() {
        assert!(!crosses(route, b), "{route} crosses b");
    }
    let route = |id: &str| {
        scene["routes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(route("ab")["source"], "a");
    assert_eq!(route("ab")["target"], "b");
    assert_eq!(route("bc")["source"], "b");
    assert_eq!(route("bc")["target"], "c");
    // The in-edge ends on the right border of b, and ranking put b before a (a back edge for the layout direction).
    let end = route("ab")["points"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert!(
        (end["x"].as_f64().unwrap() - (b[0] + b[2])).abs() < 1e-6,
        "{end}"
    );
}

/// 2: a block with a port on each side, rotated by 90, 180 and 270 clockwise: the sides turn with the block.
#[test]
fn rotation_turns_the_declared_sides_with_the_block() {
    let mut graph = chain();
    for (id, side) in [("b.top", "top"), ("b.bottom", "bottom")] {
        graph["ports"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": id, "nodeId": "b", "side": side, "offset": 0.5}));
    }
    let sides = |rotate: u32| {
        let options = with(json!({"b": {"rotate": rotate}}));
        let imported =
            call(json!({"op": "import", "graph": graph, "limit": 100, "options": options}));
        assert_eq!(imported["ok"], true, "{imported}");
        let scene = call(json!({"op": "scene", "snapshot": imported["snapshot"]}))["scene"].clone();
        ["b.in", "b.top", "b.out", "b.bottom"].map(|p| side_of(&scene, p))
    };
    assert_eq!(sides(0), ["left", "top", "right", "bottom"]);
    assert_eq!(sides(90), ["top", "right", "bottom", "left"]);
    assert_eq!(sides(180), ["right", "bottom", "left", "top"]);
    assert_eq!(sides(270), ["bottom", "left", "top", "right"]);
}

/// 3: without orientation the answers are the ones of today (an explicit empty map is the omitted option), and the identity
/// orientation is the same drawing.
#[test]
fn default_answers_are_unchanged() {
    let omitted = scene_of(shown());
    assert_eq!(omitted, scene_of(with(json!({}))));
    assert_eq!(
        omitted,
        scene_of(with(json!({"b": {"rotate": 0, "mirror": false}})))
    );
}

/// An unknown id or a rotation other than 0, 90, 180, 270 is refused by name.
#[test]
fn bad_orientations_are_refused_by_name() {
    for (orientation, named) in [
        (json!({"nope": {"mirror": true}}), "nope"),
        (json!({"b": {"rotate": 45}}), "45"),
    ] {
        let r = call(
            json!({"op": "import", "graph": chain(), "limit": 100, "options": with(orientation)}),
        );
        assert_eq!(r["ok"], false, "{r}");
        assert!(r["error"].as_str().unwrap().contains(named), "{r}");
    }
}

fn session_scene(s: &mut arqlet_runtime::engine_session::EngineSession) -> Value {
    let a = s.run_value(&json!({"op": "scene"}));
    assert_eq!(a["ok"], true, "{a}");
    a["scene"].clone()
}

/// The turn is made for the layout and never written into the source: after toggles and layouts again the sides are still
/// the turned ones once (not turned again), in a container too.
#[test]
fn the_turn_is_not_applied_twice_after_toggles() {
    use arqlet_runtime::engine_session::EngineSession;
    let mut graph = chain();
    for n in graph["nodes"].as_array_mut().unwrap() {
        n["parentId"] = json!("g");
    }
    graph["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "g", "kind": "group", "label": "g"}));
    let options = with(json!({"b": {"mirror": true}}));
    let mut s = EngineSession::new();
    let opened =
        s.run_value(&json!({"op": "import", "graph": graph, "limit": 100, "options": options}));
    assert_eq!(opened["ok"], true, "{opened}");
    for _ in 0..2 {
        let scene = session_scene(&mut s);
        assert_eq!(side_of(&scene, "b.in"), "right");
        for route in scene["routes"].as_array().unwrap() {
            assert!(!crosses(route, bounds(&scene, "b")), "{route}");
        }
        for _ in 0..2 {
            let t = s.run_value(&json!({"op": "toggle", "nodeId": "g"}));
            assert_eq!(t["ok"], true, "{t}");
        }
    }
}

/// A block turned by 90 swaps width and height of its box.
#[test]
fn a_block_turned_by_90_swaps_its_box() {
    let plain = bounds(&scene_of(shown()), "b");
    let turned = bounds(&scene_of(with(json!({"b": {"rotate": 90}}))), "b");
    assert_eq!((turned[2], turned[3]), (plain[3], plain[2]));
    let same = bounds(&scene_of(with(json!({"b": {"rotate": 180}}))), "b");
    assert_eq!((same[2], same[3]), (plain[2], plain[3]));
}

/// What the view cannot follow is refused by name.
#[test]
fn a_circle_is_refused_by_name() {
    let mut graph = chain();
    graph["nodes"][1]["shape"] = json!("circle");
    let r = call(json!({"op": "import", "graph": graph, "limit": 100,
        "options": with(json!({"b": {"mirror": true}}))}));
    assert_eq!(r["ok"], false, "{r}");
    let m = r["error"].as_str().unwrap();
    assert!(m.contains('b') && m.contains("circle"), "{m}");
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    /// Ports in the block's own frame, the mirrored blocks given to `nodeOrientation`.
    Oriented,
    /// As `Oriented`, with `orientationBackEdges`.
    OrientedBackEdges,
    /// Ports in the block's own frame, no orientation: the blocks are not mirrored.
    Plain,
    /// The mirrored blocks' ports declared on the mirrored sides by hand, no orientation.
    DeclaredOnly,
}

/// A chain n0 .. n(len-1) with a branch n0 - e - n3 joining it, ports in and out on every block; `mirrored` blocks are
/// drawn mirrored (inputs on the right).
fn blocks(len: usize, mirrored: &[usize], mode: Mode) -> (Value, Value) {
    let mut nodes: Vec<Value> = (0..len)
        .map(|i| json!({"id": format!("n{i}"), "kind": "block", "label": format!("n{i}")}))
        .collect();
    nodes.push(json!({"id": "e", "kind": "block", "label": "e"}));
    let mut edges = Vec::new();
    let mut ports = Vec::new();
    let mut bound = Vec::new();
    let flipped =
        |id: Option<usize>| mode == Mode::DeclaredOnly && id.is_some_and(|i| mirrored.contains(&i));
    let side = |id: Option<usize>, own: &str| {
        match (flipped(id), own) {
            (true, "left") => "right",
            (true, "right") => "left",
            (_, other) => other,
        }
        .to_string()
    };
    let mut link = |from: &str, to: &str, from_i: Option<usize>, to_i: Option<usize>, k: usize| {
        let id = format!("w{k}");
        edges.push(json!({"id": id, "kind": "wire", "source": from, "target": to}));
        let (out, inn) = (format!("{id}.out"), format!("{id}.in"));
        ports
            .push(json!({"id": out, "nodeId": from, "side": side(from_i, "right"), "offset": 0.5}));
        ports.push(json!({"id": inn, "nodeId": to, "side": side(to_i, "left"), "offset": 0.5}));
        bound.push(json!({"edgeId": id, "sourcePort": out, "targetPort": inn}));
    };
    for i in 0..len - 1 {
        link(
            &format!("n{i}"),
            &format!("n{}", i + 1),
            Some(i),
            Some(i + 1),
            i,
        );
    }
    link("n0", "e", Some(0), None, 100);
    link("e", "n3", None, Some(3), 101);
    let graph = json!({"nodes": nodes, "edges": edges, "ports": ports, "edgePorts": bound});
    let mut options = shown();
    if matches!(mode, Mode::Oriented | Mode::OrientedBackEdges) {
        let map: serde_json::Map<String, Value> = mirrored
            .iter()
            .map(|i| (format!("n{i}"), json!({"mirror": true})))
            .collect();
        options["nodeOrientation"] = Value::Object(map);
        options["orientationBackEdges"] = json!(mode == Mode::OrientedBackEdges);
    }
    (graph, options)
}

/// Criterion 4 of #967: crossings and bends of oriented examples against the same views without orientation and with the
/// mirrored sides declared by hand. The oriented drawing has no line through a node; the numbers are printed (`--nocapture`).
#[test]
fn oriented_views_are_measured_against_declared_sides_only() {
    let mut rows = Vec::new();
    for (len, mirrored) in [(4usize, vec![1usize]), (6, vec![1, 3]), (6, vec![2, 3, 4])] {
        for mode in [
            Mode::Oriented,
            Mode::OrientedBackEdges,
            Mode::Plain,
            Mode::DeclaredOnly,
        ] {
            let (graph, options) = blocks(len, &mirrored, mode);
            let imported =
                call(json!({"op": "import", "graph": graph, "limit": 100, "options": options}));
            assert_eq!(imported["ok"], true, "{imported}");
            let snapshot: arqlet_model::Snapshot =
                serde_json::from_value(imported["snapshot"].clone()).unwrap();
            let m = arqlet_layout::published_metrics(&snapshot).unwrap();
            rows.push(format!(
                "{len} blocks, mirrored {mirrored:?}, {mode:?}: crossings {}, bends {}, line-node hits {}",
                m.crossings, m.bends, m.line_node_hits
            ));
            if matches!(mode, Mode::Oriented | Mode::OrientedBackEdges) {
                assert_eq!(m.line_node_hits, 0, "{rows:?}");
            }
        }
    }
    println!("{}", rows.join("\n"));
}

/// The point a route ends at lies on the border of `b` at `side`.
fn ends_on(route: &Value, b: [f64; 4], side: &str) -> bool {
    let end = route["points"].as_array().unwrap().last().unwrap().clone();
    let (x, y) = (end["x"].as_f64().unwrap(), end["y"].as_f64().unwrap());
    let near = |a: f64, c: f64| (a - c).abs() < 1e-6;
    match side {
        "left" => near(x, b[0]),
        "right" => near(x, b[0] + b[2]),
        "top" => near(y, b[1]),
        _ => near(y, b[1] + b[3]),
    }
}

/// Every flow direction (the sides the flow enters and leaves by differ: `rl` and `bt` run against the forward axis) and all
/// eight orientations of the block: the in-edge ends on the turned side, nothing crosses the block, the edges keep their logical
/// direction; also after a toggle lays the view out again.
#[test]
fn every_direction_and_orientation_ends_on_the_turned_side_without_crossing() {
    use arqlet_runtime::engine_session::EngineSession;
    let mut graph = chain();
    for n in graph["nodes"].as_array_mut().unwrap() {
        n["parentId"] = json!("g");
    }
    graph["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "g", "kind": "group", "label": "g"}));
    let turn = |side: &str, rotate: u32, mirror: bool| {
        let mut side = side.to_string();
        if mirror {
            side = match side.as_str() {
                "left" => "right".into(),
                "right" => "left".into(),
                other => other.into(),
            };
        }
        for _ in 0..rotate / 90 {
            side = match side.as_str() {
                "top" => "right",
                "right" => "bottom",
                "bottom" => "left",
                _ => "top",
            }
            .into();
        }
        side
    };
    for (direction, rule) in ["lr", "rl", "tb", "bt"]
        .into_iter()
        .flat_map(|d| [(d, false), (d, true)])
    {
        for rotate in [0u32, 90, 180, 270] {
            for mirror in [false, true] {
                let mut options = with(json!({"b": {"rotate": rotate, "mirror": mirror}}));
                options["direction"] = json!(direction);
                options["orientationBackEdges"] = json!(rule);
                let name = format!("{direction} rule {rule} rotate {rotate} mirror {mirror}");
                let mut s = EngineSession::new();
                let opened = s.run_value(
                    &json!({"op": "import", "graph": graph, "limit": 100, "options": options}),
                );
                assert_eq!(opened["ok"], true, "{name}: {opened}");
                for round in 0..2 {
                    let scene = session_scene(&mut s);
                    let side = turn("left", rotate, mirror);
                    assert_eq!(side_of(&scene, "b.in"), side, "{name}");
                    let b = bounds(&scene, "b");
                    for route in scene["routes"].as_array().unwrap() {
                        assert!(!crosses(route, b), "{name} round {round}: {route}");
                    }
                    let ab = scene["routes"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|r| r["id"] == "ab")
                        .unwrap();
                    assert_eq!(
                        (ab["source"].as_str(), ab["target"].as_str()),
                        (Some("a"), Some("b"))
                    );
                    assert!(ends_on(ab, b, &side), "{name} round {round}: {ab}");
                    for _ in 0..2 {
                        let t = s.run_value(&json!({"op": "toggle", "nodeId": "g"}));
                        assert_eq!(t["ok"], true, "{name}: {t}");
                    }
                }
            }
        }
    }
}

/// A patch or a shape change must not make an oriented node something the orientation cannot follow: refused by name, and the
/// session is as it was.
#[test]
fn patches_and_shape_changes_that_break_an_orientation_are_refused_by_name() {
    use arqlet_runtime::engine_session::EngineSession;
    let mut s = EngineSession::new();
    let opened = s.run_value(&json!({"op": "import", "graph": chain(), "limit": 100,
        "options": with(json!({"b": {"mirror": true}}))}));
    assert_eq!(opened["ok"], true, "{opened}");
    let before = session_scene(&mut s);
    for (request, why) in [
        (
            json!({"op": "patch", "patch": {"nodes": [{"id": "k", "kind": "block", "label": "k", "parentId": "b"}]}}),
            "container",
        ),
        (
            json!({"op": "patch", "patch": {"changeNodes": [{"id": "b", "shape": "circle"}]}}),
            "circle",
        ),
        (
            json!({"op": "shape", "nodeId": "b", "shape": "circle"}),
            "circle",
        ),
    ] {
        let r = s.run_value(&request);
        assert_eq!(r["ok"], false, "{request}: {r}");
        let m = r["error"].as_str().unwrap();
        assert!(m.contains("Orientation of b") && m.contains(why), "{m}");
        assert_eq!(session_scene(&mut s), before);
    }
    // A change that keeps the node a leaf is accepted, and the turn stays.
    let r =
        s.run_value(&json!({"op": "patch", "patch": {"changeNodes": [{"id": "b", "label": "B"}]}}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(side_of(&session_scene(&mut s), "b.in"), "right");
}
