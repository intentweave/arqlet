//! #966 (provisional): `nodeText` and `nodeRows` of a node the view does not show size its box when `toggle`, `reveal` or
//! `expandAll` shows it (as the rows of #926 wait for the node). Requests and answers through `dispatch`; the reference is the
//! same request on the full graph with the container expanded.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn catalog() -> Value {
    let mut nodes = Vec::new();
    for package in ["e0", "e1"] {
        nodes.push(json!({"id": package, "kind": "package", "label": package}));
        for f in 0..3 {
            nodes.push(json!({"id": format!("{package}/f{f}"), "kind": "file", "label": format!("f{f}"), "parentId": package}));
        }
    }
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "calls", "source": s, "target": t});
    json!({"nodes": nodes, "edges": [edge("c0", "e0/f0", "e1/f0"), edge("c1", "e1/f1", "e0/f1"), edge("c2", "e0/f2", "e1/f2")]})
}

fn sizes() -> Value {
    json!({
        "nodeText": {"e0/f0": {"text": "gain = 2\nbias = 0.5", "width": 240, "height": 60}, "e1/f2": {"text": "x", "width": 100, "height": 90}},
        "nodeRows": {"e0/f1": [{"id": "r1", "label": "r1", "width": 200, "height": 30}]}
    })
}

fn session(limit: usize, options: Value) -> EngineSession {
    let mut s = EngineSession::new();
    let opened = s.run_value(
        &json!({"op": "import", "graph": catalog(), "limit": limit, "options": options}),
    );
    assert_eq!(opened["ok"], true, "{opened}");
    s
}

fn op(s: &mut EngineSession, request: Value) -> Value {
    let a = s.run_value(&request);
    assert_eq!(a["ok"], true, "{a}");
    a
}

fn scene_of(s: &mut EngineSession) -> Value {
    op(s, json!({"op": "scene"}))["scene"].clone()
}

fn size(scene: &Value, id: &str) -> (f64, f64) {
    let n = scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap_or_else(|| panic!("{id} not shown"));
    (
        n["bounds"]["width"].as_f64().unwrap(),
        n["bounds"]["height"].as_f64().unwrap(),
    )
}

fn reference() -> Value {
    scene_of(&mut session(100, sizes()))
}

fn same_sizes(after: &Value, all: &Value) {
    for id in ["e0/f0", "e0/f1", "e1/f2"] {
        assert_eq!(size(after, id), size(all, id), "{id}");
    }
    // The sizes are not the default ones.
    assert!(size(all, "e0/f0").0 >= 240. && size(all, "e1/f2").1 >= 90.);
}

#[test]
fn toggle_shows_the_node_with_its_size() {
    let all = reference();
    let mut s = session(100, sizes());
    op(&mut s, json!({"op": "toggle", "nodeId": "e0"}));
    op(&mut s, json!({"op": "toggle", "nodeId": "e1"}));
    op(&mut s, json!({"op": "toggle", "nodeId": "e0"}));
    op(&mut s, json!({"op": "toggle", "nodeId": "e1"}));
    same_sizes(&scene_of(&mut s), &all);
}

#[test]
fn expand_all_shows_the_node_with_its_size() {
    let all = reference();
    let mut s = session(100, sizes());
    op(
        &mut s,
        json!({"op": "toggle", "containers": "all", "to": "collapsed"}),
    );
    op(
        &mut s,
        json!({"op": "toggle", "containers": "all", "to": "expanded"}),
    );
    same_sizes(&scene_of(&mut s), &all);
    // An import that starts abstract.
    let mut options = sizes();
    options["levelOfDetail"] = json!({"depth": 0});
    let mut s = session(100, options);
    op(
        &mut s,
        json!({"op": "toggle", "containers": "all", "to": "expanded"}),
    );
    same_sizes(&scene_of(&mut s), &all);
}

#[test]
fn reveal_shows_the_node_with_its_size() {
    let all = reference();
    let mut s = session(100, sizes());
    op(
        &mut s,
        json!({"op": "toggle", "containers": "all", "to": "collapsed"}),
    );
    op(
        &mut s,
        json!({"op": "reveal", "nodeIds": ["e0/f0", "e0/f1", "e1/f2"], "partial": false}),
    );
    same_sizes(&scene_of(&mut s), &all);
}

/// A filter that takes a node out and shows it again, and a reveal that opens containers in part (the default).
#[test]
fn filtered_and_partly_revealed_nodes_have_their_size() {
    let all = reference();
    for compact in [true, false] {
        let mut s = session(100, sizes());
        op(
            &mut s,
            json!({"op": "filter", "hide": {"nodes": ["e0/f0", "e1/f2"], "compact": compact}}),
        );
        op(&mut s, json!({"op": "filter", "hide": {}}));
        same_sizes(&scene_of(&mut s), &all);
    }
    let mut s = session(100, sizes());
    op(
        &mut s,
        json!({"op": "toggle", "containers": "all", "to": "collapsed"}),
    );
    op(
        &mut s,
        json!({"op": "reveal", "nodeIds": ["e0/f0", "e0/f1", "e1/f2"]}),
    );
    same_sizes(&scene_of(&mut s), &all);
}

#[test]
fn text_of_nodes_cut_by_the_limit_is_kept() {
    let mut s = session(3, sizes());
    let exported = op(&mut s, json!({"op": "export"})).to_string();
    assert!(exported.contains("bias = 0.5") && exported.contains("\"x\""));
}

#[test]
fn unknown_ids_are_handled_as_before() {
    let mut options = sizes();
    options["nodeText"]["nope"] = json!({"text": "x", "width": 10, "height": 10});
    let r = EngineSession::new()
        .run_value(&json!({"op": "import", "graph": catalog(), "limit": 100, "options": options}));
    assert_eq!(r["ok"], true, "{r}");
}

fn call(request: Value) -> Value {
    let a: Value = serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap();
    assert_eq!(a["ok"], true, "{a}");
    a
}

fn on(snapshot: &Value, rest: Value) -> Value {
    let mut r = json!({"snapshot": snapshot, "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]});
    for (k, v) in rest.as_object().unwrap() {
        r[k] = v.clone();
    }
    r
}

/// The same through snapshots (`dispatch` without a session) and with the toggle paths that keep the earlier drawing
/// (`localToggle`, `separateContainers`, `carryToggle`): the sizes of the shown node are the imported ones.
#[test]
fn stateless_requests_and_the_carry_paths_use_the_sizes() {
    for extra in [
        json!({}),
        json!({"localToggle": true}),
        json!({"separateContainers": true, "localToggle": true, "carryToggle": true, "crossingEdges": "bundled", "bundleFrom": 2}),
    ] {
        let mut options = sizes();
        for (k, v) in extra.as_object().unwrap() {
            options[k] = v.clone();
        }
        let import = || {
            call(json!({"op": "import", "graph": catalog(), "limit": 100, "options": options.clone()}))
                ["snapshot"]
                .clone()
        };
        let opened = import();
        let all = call(json!({"op": "scene", "snapshot": opened}))["scene"].clone();
        let closed = call(on(
            &opened,
            json!({"op": "toggle", "containers": "all", "to": "collapsed"}),
        ))["snapshot"]
            .clone();
        for (name, request) in [
            ("toggle e0", json!({"op": "toggle", "nodeId": "e0"})),
            (
                "expand all",
                json!({"op": "toggle", "containers": "all", "to": "expanded"}),
            ),
            (
                "reveal",
                json!({"op": "reveal", "nodeIds": ["e0/f0", "e0/f1", "e1/f2"], "partial": false}),
            ),
        ] {
            let shown = call(on(&closed, request));
            let scene =
                call(json!({"op": "scene", "snapshot": shown["snapshot"]}))["scene"].clone();
            let ids: &[&str] = if name == "toggle e0" {
                &["e0/f0", "e0/f1"]
            } else {
                &["e0/f0", "e0/f1", "e1/f2"]
            };
            for id in ids {
                assert_eq!(size(&scene, id), size(&all, id), "{extra} {name} {id}");
            }
        }
    }
}
