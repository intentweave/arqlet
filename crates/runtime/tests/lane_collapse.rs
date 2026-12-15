//! #727 (ADR 0022, ADR 0049 addendum A5, provisional): a lane (`groupingPriority` `as: lanes`) collapses into one aggregated box
//! of its band and expands again. Requests and answers through `dispatch`.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn ok(request: Value) -> Value {
    let a = call(request);
    assert_eq!(a["ok"], true, "{a}");
    a
}

/// Three lanes of three nodes; a cycle across the lanes, parallel edges, a self-loop and edges inside a lane.
fn graph() -> Value {
    let mut nodes = Vec::new();
    let mut members = serde_json::Map::new();
    for l in ["a", "b", "c"] {
        let mut ms = Vec::new();
        for i in 1..=3 {
            nodes
                .push(json!({"id": format!("{l}{i}"), "kind": "task", "label": format!("{l}{i}")}));
            ms.push(format!("{l}{i}"));
        }
        members.insert(l.into(), json!(ms));
    }
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "flow", "source": s, "target": t});
    let edges = vec![
        edge("e1", "a1", "b1"),
        edge("e2", "a1", "b1"),
        edge("e3", "a2", "b2"),
        edge("e4", "b1", "b2"),
        edge("e5", "b2", "b3"),
        edge("e6", "b3", "c1"),
        edge("e7", "c1", "a1"),
        edge("e8", "b2", "b2"),
        edge("e9", "c1", "c2"),
        edge("e10", "c2", "c3"),
        edge("e11", "b3", "a3"),
    ];
    let groups: Vec<Value> = ["a", "b", "c"]
        .iter()
        .map(|l| json!({"id": l, "label": l.to_uppercase(), "members": members[*l]}))
        .collect();
    json!({"nodes": nodes, "edges": edges, "defaultDirection": "lr",
        "memberships": {"dimensions": [{"id": "lane", "label": "Lane", "groups": groups}]}})
}

fn options() -> Value {
    json!({"groupingPriority": [{"by": "lane", "as": "lanes"}, {"by": "parent"}]})
}

fn view() -> Value {
    ok(json!({"op": "import", "graph": graph(), "limit": 100, "options": options()}))["snapshot"]
        .clone()
}

fn on(snapshot: &Value, mut request: Value) -> Value {
    request["snapshot"] = snapshot.clone();
    request["expectedRevision"] = snapshot["revision"].clone();
    request["expectedLayoutVersion"] = snapshot["layoutVersion"].clone();
    request
}

fn scene(snapshot: &Value) -> Value {
    let mut scene = ok(json!({"op": "scene", "snapshot": snapshot}))["scene"].clone();
    scene.as_object_mut().unwrap().remove("layoutVersion");
    scene
}

const BOX: &str = "membership:lane/";

fn toggle(snapshot: &Value, id: &str) -> Value {
    ok(on(snapshot, json!({"op": "toggle", "nodeId": id})))["snapshot"].clone()
}

fn boxes(scene: &Value) -> Vec<String> {
    scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect()
}

fn node<'a>(scene: &'a Value, id: &str) -> &'a Value {
    scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap_or_else(|| panic!("no box {id}"))
}

/// Route ends lie on their boxes.
fn assert_route_ends_on_boxes(scene: &Value) {
    for route in scene["routes"].as_array().unwrap() {
        let points = route["points"].as_array().unwrap();
        for (point, id) in [
            (points.first().unwrap(), &route["source"]),
            (points.last().unwrap(), &route["target"]),
        ] {
            let b = &node(scene, id.as_str().unwrap())["bounds"];
            let f = |k: &str| b[k].as_f64().unwrap();
            let (px, py) = (point["x"].as_f64().unwrap(), point["y"].as_f64().unwrap());
            let dx = (f("x") - px).max(px - f("x") - f("width"));
            let dy = (f("y") - py).max(py - f("y") - f("height"));
            let miss = if dx > 0. || dy > 0. {
                dx.max(0.).hypot(dy.max(0.))
            } else {
                -dx.max(dy)
            };
            assert!(miss < 0.5, "a route end is {miss} off its box {id}");
        }
    }
}

type Pairs = std::collections::BTreeMap<(String, String), usize>;

/// The oracle: the edges of `graph()` with the nodes of the lanes `collapsed` replaced by their lane box, the edges inside
/// a collapsed lane dropped, as the number of edges per (source, target) pair, the logical direction kept.
fn expected_pairs(collapsed: &[&str]) -> Pairs {
    let lane = |n: &str| {
        let l = &n[..1];
        if collapsed.contains(&l) {
            format!("{BOX}{l}")
        } else {
            n.to_string()
        }
    };
    let mut out = Pairs::new();
    for e in graph()["edges"].as_array().unwrap() {
        let (s, t) = (
            lane(e["source"].as_str().unwrap()),
            lane(e["target"].as_str().unwrap()),
        );
        // Inside a collapsed lane (its self-loop too) an edge is hidden; the self-loop of a shown node stays.
        if !(s == t && s.starts_with(BOX)) {
            *out.entry((s, t)).or_insert(0) += 1;
        }
    }
    out
}

/// The routes of a scene as the total weight per (source, target) pair.
fn pairs(scene: &Value) -> Pairs {
    let mut out = Pairs::new();
    for r in scene["routes"].as_array().unwrap() {
        *out.entry((
            r["source"].as_str().unwrap().to_string(),
            r["target"].as_str().unwrap().to_string(),
        ))
        .or_insert(0) += r["weight"].as_u64().unwrap() as usize;
    }
    out
}

#[test]
fn a_toggle_of_a_lane_collapses_it_to_one_box_and_expands_it_back() {
    let s = view();
    let before = scene(&s);
    let collapsed = toggle(&s, "b");
    let now = scene(&collapsed);
    let b = node(&now, "membership:lane/b");
    assert_eq!(b["hiddenCount"], 3);
    assert_eq!(b["collapsed"], true);
    for hidden in ["b1", "b2", "b3"] {
        assert!(!boxes(&now).contains(&hidden.to_string()));
    }
    // Edges into and out of the lane are aggregated by pair with their weight; an edge inside it (and the self-loop) is gone;
    // the cycle through the lane (a1 -> b -> c1 -> a1) keeps every direction.
    assert_eq!(pairs(&now), expected_pairs(&["b"]));
    assert_route_ends_on_boxes(&now);
    // The box stands in its band: between the lane before and the one after, across the flow.
    let y = |id: &str| node(&now, id)["bounds"]["y"].as_f64().unwrap();
    let bottom = |id: &str| y(id) + node(&now, id)["bounds"]["height"].as_f64().unwrap();
    assert!(bottom("a2") < y("membership:lane/b") && bottom("membership:lane/b") < y("c1"));
    // The option is view state: the answer's options say it.
    assert_eq!(collapsed["options"]["collapsedLanes"], json!(["b"]));
    // Again: expanded, the scene is the one before, and the default options carry no trace.
    let again = toggle(&collapsed, "b");
    assert_eq!(scene(&again), before);
    assert!(again["options"].get("collapsedLanes").is_none());
    assert!(s["options"].get("collapsedLanes").is_none());
    // The box of the lane names it as well as the group.
    let by_box = toggle(&s, "membership:lane/b");
    assert_eq!(scene(&by_box), now);
}

#[test]
fn lanes_with_a_cycle_parallel_edges_and_a_self_loop_keep_every_direction() {
    let s = view();
    for lane in ["a", "b", "c"] {
        let now = scene(&toggle(&s, lane));
        assert_eq!(pairs(&now), expected_pairs(&[lane]), "{lane}");
        assert_route_ends_on_boxes(&now);
    }
    let both = scene(&toggle(&toggle(&s, "a"), "c"));
    assert_eq!(pairs(&both), expected_pairs(&["a", "c"]));
    assert_route_ends_on_boxes(&both);
}

#[test]
fn a_batch_takes_lanes_and_equals_the_toggles_one_by_one() {
    let s = view();
    let one_by_one = |ids: &[&str]| {
        let mut at = s.clone();
        for id in ids {
            at = toggle(&at, id);
        }
        scene(&at)
    };
    let batch = |from: &Value, containers: Value, to: &str| {
        scene(
            &ok(on(
                from,
                json!({"op": "toggle", "containers": containers, "to": to}),
            ))["snapshot"],
        )
    };
    assert_eq!(
        batch(&s, json!(["c", "a"]), "collapsed"),
        one_by_one(&["c", "a"])
    );
    assert_eq!(batch(&s, json!(["b"]), "collapsed"), one_by_one(&["b"]));
    assert_eq!(
        batch(&s, json!("all"), "collapsed"),
        one_by_one(&["a", "b", "c"])
    );
    assert_eq!(
        batch(&s, json!({"depth": 0}), "collapsed"),
        one_by_one(&["a", "b", "c"])
    );
    // A lane in the state asked for stays; expanding a set opens only it.
    let two = toggle(&toggle(&s, "a"), "b");
    assert_eq!(batch(&two, json!(["a", "b"]), "collapsed"), scene(&two));
    assert_eq!(batch(&two, json!(["a"]), "expanded"), one_by_one(&["b"]));
    assert_eq!(batch(&two, json!("all"), "expanded"), scene(&s));
    let none = ok(on(
        &s,
        json!({"op": "toggle", "containers": ["a"], "to": "expanded"}),
    ));
    assert_eq!(none["snapshot"], s);
}

#[test]
fn carry_reports_which_boxes_moved_and_that_the_lane_view_was_laid_out_whole() {
    let s = view();
    let before = scene(&s);
    let a = ok(on(
        &s,
        json!({"op": "toggle", "nodeId": "b", "start": {"carry": true}}),
    ));
    let after = scene(&a["snapshot"]);
    assert!(a["declined"].is_string(), "{a}");
    assert_eq!(a["added"], json!(["membership:lane/b"]));
    let at = |scene: &Value, id: &str| {
        let b = &node(scene, id)["bounds"];
        (b["x"].as_f64().unwrap(), b["y"].as_f64().unwrap())
    };
    let kept: Vec<&str> = a["kept"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k.as_str().unwrap())
        .collect();
    let moved: Vec<&str> = a["moved"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    for id in &kept {
        assert_eq!(at(&before, id), at(&after, id));
    }
    for id in ["a1", "a2", "a3", "c1", "c2", "c3"] {
        assert!(
            kept.contains(&id) || moved.contains(&id),
            "{id} is neither kept nor moved"
        );
    }
    let r = call(on(
        &s,
        json!({"op": "toggle", "nodeId": "b", "start": {"carry": "required"}}),
    ));
    assert_eq!(r["ok"], false);
    assert!(r["error"].as_str().unwrap().contains("carry"), "{r}");
}

#[test]
fn a_stale_lane_toggle_is_refused_and_lanes_that_cannot_collapse_are_named() {
    let s = view();
    for key in ["expectedRevision", "expectedLayoutVersion"] {
        for extra in [
            json!({"nodeId": "b"}),
            json!({"containers": ["b"], "to": "collapsed"}),
        ] {
            let mut r = on(&s, json!({"op": "toggle"}));
            for (k, v) in extra.as_object().unwrap() {
                r[k] = v.clone();
            }
            r[key] = json!(9);
            let a = call(r);
            assert_eq!(a["ok"], false);
            assert!(a["error"].as_str().unwrap().contains("Stale"), "{a}");
        }
    }
    // The dimension is no lane; a grid with phases (a second criterion as lanes) does not collapse.
    let a = call(on(&s, json!({"op": "toggle", "nodeId": "lane"})));
    assert!(a["error"].as_str().unwrap().contains("lane"), "{a}");
    let pools: Value = serde_json::from_str(include_str!(
        "../../../examples/fixtures/memberships/pools-and-lanes.json"
    ))
    .unwrap();
    let grid = ok(json!({"op": "import", "graph": pools, "limit": 100,
        "options": {"groupingPriority": [{"by": "pool", "as": "lanes"}, {"by": "phase", "as": "lanes"}]}}))
        ["snapshot"]
        .clone();
    let a = call(on(&grid, json!({"op": "toggle", "nodeId": "customer"})));
    assert_eq!(a["ok"], false);
    assert!(
        a["error"].as_str().unwrap().contains("not collapsible"),
        "{a}"
    );
}

#[test]
fn the_lanes_of_the_pools_fixture_collapse_too() {
    let pools: Value = serde_json::from_str(include_str!(
        "../../../examples/fixtures/memberships/pools-and-lanes.json"
    ))
    .unwrap();
    let s = ok(json!({"op": "import", "graph": pools, "limit": 100,
        "options": {"groupingPriority": [{"by": "pool", "as": "lanes"}, {"by": "parent"}]}}))
        ["snapshot"]
        .clone();
    let now = scene(&toggle(&s, "supplier"));
    assert_eq!(node(&now, "membership:pool/supplier")["hiddenCount"], 4);
    assert_route_ends_on_boxes(&now);
    assert_eq!(
        scene(&toggle(&toggle(&s, "supplier"), "supplier")),
        scene(&s)
    );
}

fn import_with(graph: Value, options: Value) -> Value {
    ok(json!({"op": "import", "graph": graph, "limit": 100, "options": options}))["snapshot"]
        .clone()
}

fn lane_options(extra: Value) -> Value {
    let mut o = options();
    for (k, v) in extra.as_object().unwrap() {
        o[k] = v.clone();
    }
    o
}

fn configure(snapshot: &Value, options: Value) -> Value {
    ok(on(snapshot, json!({"op": "configure", "options": options})))["snapshot"].clone()
}

fn has_box(snapshot: &Value) -> bool {
    snapshot["collapsedIds"]
        .as_array()
        .is_some_and(|ids| ids.iter().any(|i| i == "membership:lane/b"))
}

#[test]
fn the_collapsed_state_of_a_lane_follows_the_options() {
    let plain = view();
    // An import that carries `collapsedLanes` is collapsed, and the next toggle expands it.
    let s = import_with(graph(), lane_options(json!({"collapsedLanes": ["b"]})));
    assert!(has_box(&s), "{}", s["collapsedIds"]);
    assert_eq!(node(&scene(&s), "membership:lane/b")["hiddenCount"], 3);
    assert_eq!(scene(&toggle(&s, "b")), scene(&plain));
    // A grouping priority that no longer draws the lane leaves no state behind.
    let off = configure(&s, json!({"groupingPriority": []}));
    assert!(!has_box(&off), "{}", off["collapsedIds"]);
    assert!(
        off["options"].get("collapsedLanes").is_none(),
        "{}",
        off["options"]
    );
    // A group that is no lane is dropped from the options.
    let unknown = import_with(graph(), lane_options(json!({"collapsedLanes": ["zzz"]})));
    assert!(unknown["options"].get("collapsedLanes").is_none());
    assert_eq!(scene(&unknown), scene(&plain));
    // A lane that later owns no node leaves no dangling state either.
    let collapsed = toggle(&plain, "b");
    let emptied = ok(on(
        &collapsed,
        json!({"op": "patch", "patch": {"removeNodes": ["b1", "b2", "b3"]}}),
    ))["snapshot"]
        .clone();
    assert!(!has_box(&emptied), "{}", emptied["collapsedIds"]);
}

#[test]
fn a_real_node_with_the_id_of_a_group_is_toggled_as_the_node() {
    let mut g = graph();
    g["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "b", "kind": "package", "label": "b"}));
    g["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "bx", "kind": "file", "label": "bx", "parentId": "b"}));
    let s = import_with(g, options());
    let now = scene(&toggle(&s, "b"));
    assert_eq!(node(&now, "b")["hiddenCount"], 1);
    assert!(
        boxes(&now).contains(&"b1".to_string()),
        "the lane b stays open"
    );
    let batch = ok(on(
        &s,
        json!({"op": "toggle", "containers": ["b"], "to": "collapsed"}),
    ))["snapshot"]
        .clone();
    assert_eq!(scene(&batch), now);
    // The lane stays reachable by its box.
    assert_eq!(
        node(
            &scene(&toggle(&s, "membership:lane/b")),
            "membership:lane/b"
        )["hiddenCount"],
        3
    );
}

#[test]
fn a_node_with_the_id_of_a_lane_box_is_refused_by_name_and_the_view_stays_whole() {
    let mut g = graph();
    g["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "membership:lane/b", "kind": "task", "label": "x"}));
    let s = import_with(g, options());
    for request in [
        json!({"nodeId": "b"}),
        json!({"containers": ["b"], "to": "collapsed"}),
    ] {
        let mut r = json!({"op": "toggle"});
        for (k, v) in request.as_object().unwrap() {
            r[k] = v.clone();
        }
        let a = call(on(&s, r));
        assert_eq!(a["ok"], false);
        assert!(
            a["error"].as_str().unwrap().contains("membership:lane/b"),
            "{a}"
        );
    }
    // Another lane still collapses.
    assert_eq!(
        node(&scene(&toggle(&s, "a")), "membership:lane/a")["hiddenCount"],
        3
    );
}

#[test]
fn a_collapse_survives_a_patch_and_a_saved_session() {
    let s = toggle(&view(), "b");
    let added = ok(on(
        &s,
        json!({"op": "patch", "patch": {"nodes": [{"id": "a4", "kind": "task", "label": "a4"}],
            "edges": [{"id": "n1", "kind": "flow", "source": "a4", "target": "b1"}]}}),
    ))["snapshot"]
        .clone();
    assert!(has_box(&added), "{}", added["collapsedIds"]);
    let now = scene(&added);
    assert_eq!(node(&now, "membership:lane/b")["hiddenCount"], 3);
    assert!(pairs(&now).contains_key(&("a4".to_string(), "membership:lane/b".to_string())));
    // A saved snapshot loaded into a session keeps the collapse, and the session expands it again.
    let mut session = arqlet_runtime::engine_session::EngineSession::default();
    let loaded = session.run_value(&json!({"op": "load", "snapshot": added}));
    assert_eq!(loaded["ok"], true, "{loaded}");
    assert_eq!(
        node(&loaded["scene"], "membership:lane/b")["hiddenCount"],
        3
    );
    let back = session.run_value(&json!({"op": "toggle", "nodeId": "b", "start": {"carry": true}}));
    assert_eq!(back["ok"], true, "{back}");
    assert!(!boxes(&back["scene"]).contains(&"membership:lane/b".to_string()));
    assert!(boxes(&back["scene"]).contains(&"b1".to_string()));
}
