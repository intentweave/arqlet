//! #727 (ADR 0049 addendum A5, provisional): `toggle` keeps the places of what the toggle does not touch (`start.carry`), one
//! request collapses or expands a set of containers (`containers` and `to`), and a lane dimension is refused by name. Requests and answers
//! through `dispatch` (and one session); the expected scenes of a batch are those of the same toggles one by one.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const POOLS: &str = include_str!("../../../examples/fixtures/memberships/pools-and-lanes.json");

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn ok(request: Value) -> Value {
    let a = call(request);
    assert_eq!(a["ok"], true, "{a}");
    a
}

/// Six packages of three files of four functions, with edges inside files, between files, across packages (a cycle over the
/// packages), a self-loop and parallel edges.
fn graph() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for p in 0..6 {
        nodes.push(json!({"id": format!("p{p}"), "kind": "package", "label": format!("p{p}")}));
        for f in 0..3 {
            let file = format!("p{p}f{f}");
            nodes.push(
                json!({"id": file, "kind": "file", "label": file, "parentId": format!("p{p}")}),
            );
            for s in 0..4 {
                nodes.push(json!({"id": format!("{file}s{s}"), "kind": "fn", "label": format!("s{s}"), "parentId": file}));
                if s > 0 {
                    edges.push(json!({"id": format!("{file}e{s}"), "kind": "calls",
                        "source": format!("{file}s{}", s - 1), "target": format!("{file}s{s}")}));
                }
            }
            if f > 0 {
                edges.push(json!({"id": format!("p{p}g{f}"), "kind": "calls",
                    "source": format!("p{p}f{}s3", f - 1), "target": format!("{file}s0")}));
            }
        }
        let next = (p + 1) % 6;
        for k in ["x", "y"] {
            edges.push(json!({"id": format!("{k}{p}"), "kind": "calls",
                "source": format!("p{p}f0s1"), "target": format!("p{next}f2s2")}));
        }
        edges.push(json!({"id": format!("z{p}"), "kind": "calls",
            "source": format!("p{p}f1s0"), "target": format!("p{}f1s1", (p + 2) % 6)}));
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": "p0f0s0", "target": "p0f0s0"}));
    json!({"nodes": nodes, "edges": edges})
}

fn packages() -> Vec<String> {
    (0..6).map(|p| format!("p{p}")).collect()
}

fn files() -> Vec<String> {
    (0..6)
        .flat_map(|p| (0..3).map(move |f| format!("p{p}f{f}")))
        .collect()
}

fn collapsed_options() -> Value {
    json!({"levelOfDetail": {"depth": 0}, "liftEdgesFrom": 0})
}

/// The view the local toggle works in: everything collapsed, edges lifted from the first edge on.
fn collapsed_view() -> Value {
    ok(json!({"op": "import", "graph": graph(), "limit": 100, "options": collapsed_options()}))
        ["snapshot"]
        .clone()
}

fn open_view() -> Value {
    ok(json!({"op": "import", "graph": graph(), "limit": 100}))["snapshot"].clone()
}

fn on(snapshot: &Value, mut request: Value) -> Value {
    request["snapshot"] = snapshot.clone();
    request["expectedRevision"] = snapshot["revision"].clone();
    request["expectedLayoutVersion"] = snapshot["layoutVersion"].clone();
    request
}

fn toggle(snapshot: &Value, id: &str) -> Value {
    ok(on(snapshot, json!({"op": "toggle", "nodeId": id})))["snapshot"].clone()
}

/// The scene of a snapshot, without the layout version (it counts the toggles that led here).
fn scene(snapshot: &Value) -> Value {
    let mut scene = ok(json!({"op": "scene", "snapshot": snapshot}))["scene"].clone();
    scene.as_object_mut().unwrap().remove("layoutVersion");
    scene
}

fn bounds(scene: &Value) -> BTreeMap<String, (f64, f64)> {
    scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["id"].as_str().unwrap().to_string(),
                (
                    n["bounds"]["x"].as_f64().unwrap(),
                    n["bounds"]["y"].as_f64().unwrap(),
                ),
            )
        })
        .collect()
}

/// How far a point is from the border of a box (0 on it).
fn from_border(p: (f64, f64), b: &Value) -> f64 {
    let f = |k: &str| b[k].as_f64().unwrap();
    let (x, y, w, h) = (f("x"), f("y"), f("width"), f("height"));
    let (dx, dy) = ((x - p.0).max(p.0 - x - w), (y - p.1).max(p.1 - y - h));
    if dx > 0. || dy > 0. {
        dx.max(0.).hypot(dy.max(0.))
    } else {
        -dx.max(dy)
    }
}

/// Route ends lie on their boxes (#720).
fn assert_route_ends_on_boxes(scene: &Value) {
    let find = |id: &str| {
        scene["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .unwrap_or_else(|| panic!("no box for {id}"))["bounds"]
            .clone()
    };
    for route in scene["routes"].as_array().unwrap() {
        let points = route["points"].as_array().unwrap();
        for (point, node) in [
            (points.first().unwrap(), &route["source"]),
            (points.last().unwrap(), &route["target"]),
        ] {
            let p = (point["x"].as_f64().unwrap(), point["y"].as_f64().unwrap());
            let miss = from_border(p, &find(node.as_str().unwrap()));
            assert!(miss < 0.5, "a route end is {miss} off its box {node}");
        }
    }
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap_or_else(|| panic!("not a list: {v}"))
        .iter()
        .map(|i| i.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn without_the_option_the_answer_is_what_it_was() {
    let s = collapsed_view();
    let a = ok(on(&s, json!({"op": "toggle", "nodeId": "p0"})));
    let keys: Vec<&String> = a.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["ok", "snapshot"]);
    // `carry: false` is the same request.
    let b = ok(on(
        &s,
        json!({"op": "toggle", "nodeId": "p0", "start": {"carry": false}}),
    ));
    assert_eq!(a["snapshot"], b["snapshot"]);
}

#[test]
fn carry_keeps_the_places_outside_the_toggled_container_and_says_what_moved() {
    let s = collapsed_view();
    let a = ok(on(
        &s,
        json!({"op": "toggle", "nodeId": "p0", "start": {"carry": true}}),
    ));
    assert!(a.get("declined").is_none(), "{}", a["declined"]);
    let (before, after) = (scene(&s), scene(&a["snapshot"]));
    let (was, now) = (bounds(&before), bounds(&after));
    let kept = ids(&a["kept"]);
    assert!(!kept.is_empty(), "no box kept its place: {a}");
    for id in &kept {
        assert_eq!(was[id], now[id], "{id} is said to be kept");
    }
    // Everything on screen before and after is either kept or moved, and a moved box says by how much.
    let moved = a["moved"].as_array().unwrap();
    for m in moved {
        let id = m["id"].as_str().unwrap();
        let (dx, dy) = (now[id].0 - was[id].0, now[id].1 - was[id].1);
        assert!((m["dx"].as_f64().unwrap() - dx).abs() < 1e-3, "{m}");
        assert!((m["dy"].as_f64().unwrap() - dy).abs() < 1e-3, "{m}");
        assert!(dx != 0. || dy != 0.);
    }
    let both = was.keys().filter(|k| now.contains_key(*k)).count();
    assert_eq!(kept.len() + moved.len(), both);
    // The members of the opened container appear.
    assert!(ids(&a["added"]).contains(&"p0f0".to_string()), "{a}");
    assert_route_ends_on_boxes(&after);
    // The tolerance of the request decides what counts as kept.
    let wide = ok(on(
        &s,
        json!({"op": "toggle", "nodeId": "p0", "start": {"carry": {"tolerance": 100000}}}),
    ));
    assert!(wide["moved"].as_array().unwrap().is_empty());
}

#[test]
fn carry_that_is_required_refuses_where_the_drawing_could_not_be_continued() {
    // Below `liftEdgesFrom` (the default) a toggle is laid out whole.
    let s = ok(json!({"op": "import", "graph": graph(), "limit": 100,
        "options": {"levelOfDetail": {"depth": 0}}}))["snapshot"]
        .clone();
    let asked = ok(on(
        &s,
        json!({"op": "toggle", "nodeId": "p0", "start": {"carry": true}}),
    ));
    assert!(asked["declined"].is_string(), "{asked}");
    let required = call(on(
        &s,
        json!({"op": "toggle", "nodeId": "p0", "start": {"carry": "required"}}),
    ));
    assert_eq!(required["ok"], false);
    assert!(required["error"].as_str().unwrap().contains("carry"));
    let bad = call(on(
        &s,
        json!({"op": "toggle", "nodeId": "p0", "start": {"carry": "yes"}}),
    ));
    assert_eq!(bad["ok"], false);
}

#[test]
fn a_stale_toggle_stays_refused() {
    let s = collapsed_view();
    for extra in [
        json!({"nodeId": "p0", "start": {"carry": true}}),
        json!({"containers": "all", "to": "expanded"}),
    ] {
        for key in ["expectedRevision", "expectedLayoutVersion"] {
            let mut r = on(&s, json!({"op": "toggle"}));
            for (k, v) in extra.as_object().unwrap() {
                r[k] = v.clone();
            }
            r[key] = json!(9);
            let a = call(r);
            assert_eq!(a["ok"], false, "{a}");
            assert!(a["error"].as_str().unwrap().contains("Stale"), "{a}");
        }
    }
}

/// The same toggles one by one (`order`), against one request.
fn assert_batch_equals_one_by_one(
    from: &Value,
    containers: Value,
    to: &str,
    order: &[String],
    what: &str,
) {
    let batch = ok(on(
        from,
        json!({"op": "toggle", "containers": containers, "to": to}),
    ));
    let mut one = from.clone();
    for id in order {
        one = toggle(&one, id);
    }
    assert_eq!(
        scene(&batch["snapshot"]),
        scene(&one),
        "{what}: the scene differs"
    );
    assert_eq!(
        batch["snapshot"]["collapsedIds"], one["collapsedIds"],
        "{what}"
    );
    assert_eq!(
        batch["snapshot"]["layoutVersion"].as_u64().unwrap(),
        from["layoutVersion"].as_u64().unwrap() + 1,
        "{what}: one request is one layout"
    );
}

#[test]
fn one_request_collapses_and_expands_a_set_like_the_toggles_one_by_one() {
    let open = open_view();
    let then = |a: Vec<String>, b: Vec<String>| [a, b].concat();
    // Collapse all: the files first, then the packages that hold them.
    assert_batch_equals_one_by_one(
        &open,
        json!("all"),
        "collapsed",
        &then(files(), packages()),
        "collapse all",
    );
    // By depth: the containers at depth 1 are the files.
    assert_batch_equals_one_by_one(
        &open,
        json!({"depth": 1}),
        "collapsed",
        &files(),
        "collapse depth 1",
    );
    // A list; a container that is hidden by another one of the list is collapsed too.
    let list = vec!["p2".to_string(), "p4f1".to_string(), "p4f2".to_string()];
    assert_batch_equals_one_by_one(
        &open,
        json!(list),
        "collapsed",
        &["p4f1".into(), "p4f2".into(), "p2".into()],
        "collapse a list",
    );
    // Expand all from the fully collapsed view: packages, then the files that appeared.
    let closed = ok(on(
        &open,
        json!({"op": "toggle", "containers": "all", "to": "collapsed"}),
    ))["snapshot"]
        .clone();
    assert_batch_equals_one_by_one(
        &closed,
        json!("all"),
        "expanded",
        &then(packages(), files()),
        "expand all",
    );
    // Expand the packages only: the files stay closed.
    assert_batch_equals_one_by_one(
        &closed,
        json!({"depth": 0}),
        "expanded",
        &packages(),
        "expand depth 0",
    );
    // Nothing to do: the view is as it was (no new layout).
    let same = ok(on(
        &open,
        json!({"op": "toggle", "containers": "all", "to": "expanded"}),
    ));
    assert_eq!(same["snapshot"]["layoutVersion"], open["layoutVersion"]);
}

#[test]
fn a_batch_with_carry_continues_the_drawing_and_answers_kept_and_moved() {
    let s = collapsed_view();
    let a = ok(on(
        &s,
        json!({"op": "toggle", "containers": ["p0", "p3"], "to": "expanded",
            "start": {"carry": true}}),
    ));
    assert!(a["declined"].is_null(), "{a}");
    assert_eq!(
        a["snapshot"]["layoutVersion"].as_u64().unwrap(),
        s["layoutVersion"].as_u64().unwrap() + 1
    );
    let (was, now) = (bounds(&scene(&s)), bounds(&scene(&a["snapshot"])));
    // Both containers open in a row of the flow: what is behind them is pushed, and the answer says by how much.
    assert_eq!(
        a["moved"].as_array().unwrap().len() + ids(&a["kept"]).len(),
        was.len()
    );
    for m in a["moved"].as_array().unwrap() {
        let id = m["id"].as_str().unwrap();
        assert!(
            (m["dx"].as_f64().unwrap() - (now[id].0 - was[id].0)).abs() < 1e-3,
            "{m}"
        );
    }
    for id in ids(&a["kept"]) {
        assert_eq!(was[&id], now[&id]);
    }
    assert!(ids(&a["added"]).contains(&"p3f0".to_string()));
    assert_route_ends_on_boxes(&scene(&a["snapshot"]));
}

#[test]
fn the_set_is_refused_where_it_is_not_a_set_of_containers() {
    let s = collapsed_view();
    for (extra, word) in [
        (
            json!({"containers": ["p0", "nope"], "to": "expanded"}),
            "not visible",
        ),
        (
            json!({"containers": ["p0f0s0"], "to": "expanded"}),
            "not visible",
        ),
        (json!({"containers": "all"}), "to"),
        (json!({"containers": "all", "to": "open"}), "to"),
        (
            json!({"containers": {"depth": -1}, "to": "expanded"}),
            "containers",
        ),
        (
            json!({"containers": "some", "to": "expanded"}),
            "containers",
        ),
    ] {
        let mut r = on(&s, json!({"op": "toggle"}));
        for (k, v) in extra.as_object().unwrap() {
            r[k] = v.clone();
        }
        let a = call(r);
        assert_eq!(a["ok"], false, "{extra}: {a}");
        assert!(a["error"].as_str().unwrap().contains(word), "{extra}: {a}");
    }
}

#[test]
fn a_lane_dimension_is_refused_by_name_and_a_lane_collapses() {
    // Collapsing a lane itself is `tests/lane_collapse.rs` (#727).
    let g: Value = serde_json::from_str(POOLS).unwrap();
    let s = ok(json!({"op": "import", "graph": g, "limit": 100,
        "options": {"groupingPriority": [{"by": "pool", "as": "lanes"}, {"by": "parent"}]}}))
        ["snapshot"]
        .clone();
    let a = call(on(&s, json!({"op": "toggle", "nodeId": "pool"})));
    assert_eq!(a["ok"], false);
    let e = a["error"].as_str().unwrap();
    assert!(e.contains("lane") && e.contains("pool"), "{e}");
    ok(on(&s, json!({"op": "toggle", "nodeId": "customer"})));
    ok(on(
        &s,
        json!({"op": "toggle", "containers": ["customer"], "to": "collapsed"}),
    ));
}

#[test]
fn a_session_answers_the_same_kept_and_moved() {
    let s = collapsed_view();
    let stateless = ok(on(
        &s,
        json!({"op": "toggle", "nodeId": "p1", "start": {"carry": true}}),
    ));
    let mut session = EngineSession::default();
    let imported = session.run_value(&json!({"op": "import", "graph": graph(), "limit": 100,
        "options": collapsed_options()}));
    assert_eq!(imported["ok"], true, "{imported}");
    let a = session.run_value(&json!({"op": "toggle", "nodeId": "p1", "start": {"carry": true}}));
    assert_eq!(a["ok"], true, "{a}");
    for key in ["kept", "moved", "added", "removed"] {
        assert_eq!(a[key], stateless[key], "{key}");
    }
    assert_eq!(a["scene"]["nodes"], scene(&stateless["snapshot"])["nodes"]);
    let b = session.run_value(&json!({"op": "toggle", "containers": "all", "to": "collapsed"}));
    assert_eq!(b["ok"], true, "{b}");
    let stale = session.run_value(
        &json!({"op": "toggle", "nodeId": "p1", "expectedLayoutVersion": 0,
        "start": {"carry": true}}),
    );
    assert_eq!(stale["ok"], false);
}

#[test]
fn nothing_to_toggle_is_nothing_to_carry_also_when_carry_is_required() {
    let open = open_view();
    let a = ok(on(
        &open,
        json!({"op": "toggle", "containers": "all", "to": "expanded",
            "start": {"carry": "required"}}),
    ));
    assert_eq!(a["snapshot"]["layoutVersion"], open["layoutVersion"]);
    assert!(a["declined"].is_null());
    assert!(a["moved"].as_array().unwrap().is_empty());
}

#[test]
fn a_depth_beyond_the_index_is_not_truncated() {
    let open = open_view();
    // 2^32 would be 0 as a 32-bit index (wasm32), which is every top-level container: it is refused there, and here it names
    // no container, so nothing changes.
    let a = call(on(
        &open,
        json!({"op": "toggle", "containers": {"depth": 4294967296u64}, "to": "collapsed"}),
    ));
    if a["ok"] == true {
        assert_eq!(a["snapshot"]["layoutVersion"], open["layoutVersion"]);
    } else {
        assert!(a["error"].as_str().unwrap().contains("containers"), "{a}");
    }
    let a = call(on(
        &open,
        json!({"op": "toggle", "containers": {"depth": 1.5}, "to": "collapsed"}),
    ));
    assert_eq!(a["ok"], false);
}

#[test]
fn an_incremental_layout_under_a_node_budget_is_not_called_declined() {
    let s = ok(json!({"op": "import", "graph": graph(), "limit": 100,
        "options": {"levelOfDetail": {"depth": 0}, "visibleNodeBudget": 60}}))["snapshot"]
        .clone();
    let a = ok(on(
        &s,
        json!({"op": "toggle", "nodeId": "p0", "start": {"carry": true}}),
    ));
    let notes = a["snapshot"]["layoutDiagnostics"].to_string();
    // Said one way or the other, and never both.
    assert_eq!(
        a["declined"].is_null(),
        notes.contains("Local toggle:"),
        "{notes} / {}",
        a["declined"]
    );
    // The default answer (no `start`) does not carry the note.
    let plain = ok(on(&s, json!({"op": "toggle", "nodeId": "p0"})));
    assert!(!plain["snapshot"]["layoutDiagnostics"]
        .to_string()
        .contains("Local toggle: incremental"));
}
