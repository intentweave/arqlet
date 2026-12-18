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
    let scene = scene_of(with(json!({"b": {"mirror": true}})));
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
