//! #926, #927 (provisional): rows (`nodeRows`) of a node the view does not show wait for the node; rows of an id the graph
//! lacks are refused by name, per reason and with a bounded number of examples. Requests and answers through `dispatch`.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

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

fn rows(ids: &[&str]) -> Value {
    json!(ids
        .iter()
        .map(|i| json!({"id": i, "label": i, "width": 80, "height": 20}))
        .collect::<Vec<_>>())
}

fn session(limit: usize, options: Value) -> EngineSession {
    let mut s = EngineSession::new();
    let opened = s.run_value(
        &json!({"op": "import", "graph": catalog(), "limit": limit, "options": options}),
    );
    assert_eq!(opened["ok"], true, "{opened}");
    s
}

fn scene_of(s: &mut EngineSession) -> Value {
    let a = s.run_value(&json!({"op": "scene"}));
    assert_eq!(a["ok"], true, "{a}");
    a["scene"].clone()
}

/// The rows' ids and the box of a node of the scene.
fn node(scene: &Value, id: &str) -> Option<(Vec<String>, Value)> {
    let n = scene["nodes"].as_array()?.iter().find(|n| n["id"] == id)?;
    let rows = n["rows"]
        .as_array()
        .map(|r| {
            r.iter()
                .map(|r| r["id"].as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default();
    Some((rows, n["bounds"].clone()))
}

fn leaf_rows() -> Value {
    json!({"e0/f0": rows(&["r1", "r2"]), "e1/f2": rows(&["q1"])})
}

fn op(s: &mut EngineSession, request: Value) -> Value {
    let a = s.run_value(&request);
    assert_eq!(a["ok"], true, "{a}");
    a
}

/// The scene of a request that sent the rows with every node shown: what a node answers when its rows wait for it.
fn reference() -> Value {
    scene_of(&mut session(100, json!({"nodeRows": leaf_rows()})))
}

fn same_box(a: &Value, b: &Value, id: &str) {
    let (ra, ba) = node(a, id).unwrap_or_else(|| panic!("{id} not shown"));
    let (rb, bb) = node(b, id).unwrap();
    assert_eq!(ra, rb, "{id}");
    assert_eq!(ba["width"], bb["width"], "{id}");
    assert_eq!(ba["height"], bb["height"], "{id}");
}

#[test]
fn rows_of_nodes_cut_by_the_limit_are_accepted_and_kept() {
    let mut s = session(3, json!({"nodeRows": leaf_rows()}));
    let scene = scene_of(&mut s);
    assert!(node(&scene, "e1/f2").is_none());
    assert_eq!(node(&scene, "e0/f0").unwrap().0, ["r1", "r2"]);
    // The rows of the cut node stay in the session's options: they apply once a view shows the node.
    let exported = op(&mut s, json!({"op": "export"}));
    assert!(
        exported.to_string().contains("\"q1\""),
        "the rows of a cut node are kept"
    );
}

#[test]
fn rows_of_nodes_hidden_by_level_of_detail_wait_for_the_node() {
    let all = reference();
    let options = json!({"nodeRows": leaf_rows(), "levelOfDetail": {"depth": 0}});
    let mut s = session(100, options.clone());
    op(&mut s, json!({"op": "toggle", "nodeId": "e0"}));
    op(&mut s, json!({"op": "toggle", "nodeId": "e1"}));
    let after = scene_of(&mut s);
    same_box(&after, &all, "e0/f0");
    same_box(&after, &all, "e1/f2");
    let mut s = session(100, options);
    op(
        &mut s,
        json!({"op": "toggle", "containers": "all", "to": "expanded"}),
    );
    assert_eq!(node(&scene_of(&mut s), "e0/f0").unwrap().0, ["r1", "r2"]);
}

#[test]
fn rows_of_the_children_of_a_closed_container_wait_for_it() {
    let all = reference();
    let mut s = session(100, json!({"nodeRows": leaf_rows()}));
    op(&mut s, json!({"op": "toggle", "nodeId": "e0"}));
    assert!(node(&scene_of(&mut s), "e0/f0").is_none());
    op(&mut s, json!({"op": "toggle", "nodeId": "e0"}));
    same_box(&scene_of(&mut s), &all, "e0/f0");
    // The whole view collapsed and opened again (`collapseAll`, `expandAll`).
    op(
        &mut s,
        json!({"op": "toggle", "containers": "all", "to": "collapsed"}),
    );
    assert!(node(&scene_of(&mut s), "e1/f2").is_none());
    op(
        &mut s,
        json!({"op": "toggle", "containers": "all", "to": "expanded"}),
    );
    let again = scene_of(&mut s);
    assert_eq!(node(&again, "e1/f2").unwrap().0, ["q1"]);
    assert_eq!(node(&again, "e0/f0").unwrap().0, ["r1", "r2"]);
}

#[test]
fn rows_of_filtered_nodes_wait_for_the_node() {
    for compact in [true, false] {
        let mut s = session(100, json!({"nodeRows": leaf_rows()}));
        op(
            &mut s,
            json!({"op": "filter", "hide": {"nodes": ["e0/f0"], "compact": compact}}),
        );
        assert!(node(&scene_of(&mut s), "e0/f0").is_none());
        op(&mut s, json!({"op": "filter", "hide": {}}));
        assert_eq!(node(&scene_of(&mut s), "e0/f0").unwrap().0, ["r1", "r2"]);
    }
}

/// #927: the refusal says per reason how many ids and names a bounded number of them; a refused call changes nothing.
#[test]
fn refused_rows_name_the_reason_the_count_and_a_few_examples() {
    let rows_of = |ids: &[&str]| -> Value {
        let mut m = serde_json::Map::new();
        for id in ids {
            m.insert((*id).into(), rows(&["r"]));
        }
        Value::Object(m)
    };
    let refused = call(json!({"op": "import", "graph": catalog(), "limit": 100,
        "options": {"nodeRows": rows_of(&["e0/f0", "n1", "n2", "n3", "n4", "n5"])}}));
    assert_eq!(refused["ok"], false, "{refused}");
    let m = refused["error"].as_str().unwrap();
    assert!(m.contains("unknown"), "{m}");
    assert!(m.contains(": 5 ("), "{m}");
    assert!(m.contains("n1, n2, n3, ..."), "{m}");
    assert!(!m.contains("n4"), "{m}");
    // A limit that cuts nodes: the cut one is accepted, the unknown one is not.
    let refused = call(json!({"op": "import", "graph": catalog(), "limit": 3,
        "options": {"nodeRows": rows_of(&["e1/f2", "nope"])}}));
    assert_eq!(refused["ok"], false, "{refused}");
    let m = refused["error"].as_str().unwrap();
    assert!(m.contains("nope") && !m.contains("e1/f2"), "{m}");
    // `configure` with an unknown row leaves the session as it was.
    let mut s = session(100, json!({"nodeRows": leaf_rows()}));
    let first = scene_of(&mut s);
    let r = s.run_value(&json!({"op": "configure", "options": {"nodeRows": rows_of(&["nope"])}}));
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("unknown"), "{r}");
    assert_eq!(scene_of(&mut s), first);
    // Rows of a node that is hidden are accepted by `configure`.
    op(&mut s, json!({"op": "toggle", "nodeId": "e0"}));
    op(
        &mut s,
        json!({"op": "configure", "options": {"nodeRows": leaf_rows()}}),
    );
    op(&mut s, json!({"op": "toggle", "nodeId": "e0"}));
    assert_eq!(node(&scene_of(&mut s), "e0/f0").unwrap().0, ["r1", "r2"]);
}

/// #927: an id (a pin) of a node that the view does not show says why.
#[test]
fn refused_ids_name_why_the_view_does_not_show_the_node() {
    let refuse = |s: &mut EngineSession, id: &str| -> String {
        let r =
            s.run_value(&json!({"op": "configure", "options": {"pins": {id: {"x": 10, "y": 10}}}}));
        assert_eq!(r["ok"], false, "{r}");
        r["error"].as_str().unwrap().to_string()
    };
    let mut s = session(100, json!({}));
    let m = refuse(&mut s, "nope");
    assert!(m.contains("unknown (not in the graph): 1 (nope)"), "{m}");
    op(&mut s, json!({"op": "toggle", "nodeId": "e0"}));
    let m = refuse(&mut s, "e0/f1");
    assert!(m.contains("collapsed: 1 (e0/f1)"), "{m}");
    let mut s = session(3, json!({}));
    let m = refuse(&mut s, "e1/f2");
    assert!(m.contains("cut by limit: 1 (e1/f2)"), "{m}");
    let mut s = session(100, json!({}));
    op(
        &mut s,
        json!({"op": "filter", "hide": {"nodes": ["e1/f1"], "compact": true}}),
    );
    let m = refuse(&mut s, "e1/f1");
    assert!(m.contains("filtered: 1 (e1/f1)"), "{m}");
}
