//! The `filter` operation (provisional): hiding nodes by kind or id and edges by kind keeps the place of everything else.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn ok(response: Value) -> Value {
    assert_eq!(response["ok"], true, "{response}");
    response["snapshot"].clone()
}

fn scene(snapshot: &Value) -> Value {
    let response = call(json!({"op": "scene", "snapshot": snapshot}));
    assert_eq!(response["ok"], true, "{response}");
    response["scene"].clone()
}

fn filter(snapshot: &Value, hide: Value) -> Value {
    call(json!({"op": "filter", "snapshot": snapshot, "hide": hide,
        "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]}))
}

/// Two packages with files; files call and import each other across the packages; a cycle,
/// a self-loop and a parallel edge among the files.
fn catalog() -> Value {
    let mut nodes = Vec::new();
    for package in ["e0", "e1"] {
        nodes.push(json!({"id": package, "kind": "package", "label": package}));
        for f in 0..3 {
            nodes.push(json!({"id": format!("{package}/f{f}"), "kind": "file", "label": format!("f{f}"), "parentId": package}));
        }
        nodes.push(
            json!({"id": format!("{package}/test"), "kind": "test", "label": "test", "parentId": package}),
        );
    }
    let mut edges = Vec::new();
    let mut add = |id: &str, kind: &str, s: &str, t: &str| {
        edges.push(json!({"id": id, "kind": kind, "source": s, "target": t}));
    };
    add("c0", "calls", "e0/f0", "e1/f0");
    add("c1", "calls", "e1/f1", "e0/f1");
    add("c2", "calls", "e0/f2", "e1/f2");
    add("c3", "calls", "e0/f2", "e1/f2");
    add("s0", "imports", "e0/f0", "e1/f1");
    add("s1", "imports", "e1/f2", "e0/f0");
    add("d0", "calls", "e0/test", "e0/f0");
    add("loop", "calls", "e1/f0", "e1/f0");
    add("x0", "calls", "e0/f1", "e0/f2");
    add("x1", "calls", "e0/f2", "e0/f1");
    json!({"nodes": nodes, "edges": edges})
}

fn bounds(scene: &Value) -> std::collections::BTreeMap<String, Value> {
    scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap().to_string(), n["bounds"].clone()))
        .collect()
}

fn route_ids(scene: &Value) -> Vec<String> {
    scene["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn hiding_keeps_the_place_of_everything_else_and_showing_brings_it_back() {
    let snapshot = ok(call(
        json!({"op": "import", "graph": catalog(), "limit": 100}),
    ));
    let before = scene(&snapshot);
    let hidden = ok(filter(
        &snapshot,
        json!({"nodeKinds": ["test"], "edgeKinds": ["imports"]}),
    ));
    assert_eq!(
        hidden["layoutVersion"],
        snapshot["layoutVersion"].as_u64().unwrap() + 1
    );
    assert_eq!(
        hidden["options"]["hidden"],
        json!({"nodeKinds": ["test"], "edgeKinds": ["imports"]})
    );
    let after = scene(&hidden);
    // What stays has exactly the bounds it had; the hidden nodes and their edges are gone.
    let (all, left) = (bounds(&before), bounds(&after));
    assert!(!left.contains_key("e0/test") && !left.contains_key("e1/test"));
    assert_eq!(left.len(), all.len() - 2);
    for (id, b) in &left {
        assert_eq!(b, &all[id], "{id} keeps its place");
    }
    let routes = route_ids(&after);
    for gone in ["s0", "s1", "d0"] {
        assert!(!routes.contains(&gone.to_string()), "{gone} is hidden");
    }
    assert!(routes.contains(&"c0".to_string()) && routes.contains(&"loop".to_string()));
    assert_eq!(
        after["bounds"], before["bounds"],
        "the drawing does not jump"
    );
    // An empty filter shows everything again, as it was.
    let shown = ok(filter(&hidden, json!({})));
    let again = scene(&shown);
    assert_eq!(bounds(&again), all);
    assert_eq!(route_ids(&again), route_ids(&before));
    assert!(
        shown["options"].get("hidden").is_none(),
        "omitted when empty"
    );
}

#[test]
fn a_hidden_container_hides_what_it_holds_and_an_edit_keeps_the_filter() {
    let snapshot = ok(call(
        json!({"op": "import", "graph": catalog(), "limit": 100}),
    ));
    let hidden = ok(filter(&snapshot, json!({"nodes": ["e1"]})));
    let s = scene(&hidden);
    assert!(
        bounds(&s).keys().all(|id| !id.starts_with("e1")),
        "e1 and its files are hidden"
    );
    assert!(
        route_ids(&s)
            .iter()
            .all(|r| ["d0", "x0", "x1"].contains(&r.as_str())),
        "only edges inside e0 stay"
    );
    // Collapsing e0 keeps the filter: the view state travels with the snapshot.
    let toggled = ok(call(
        json!({"op": "toggle", "snapshot": hidden, "nodeId": "e0",
        "expectedRevision": hidden["revision"], "expectedLayoutVersion": hidden["layoutVersion"]}),
    ));
    assert_eq!(toggled["options"]["hidden"], json!({"nodes": ["e1"]}));
    assert!(bounds(&scene(&toggled))
        .keys()
        .all(|id| !id.starts_with("e1")));
}

#[test]
fn a_route_for_collapsed_content_counts_only_the_edges_still_shown() {
    let snapshot = ok(call(
        json!({"op": "import", "graph": catalog(), "limit": 100,
        "options": {"levelOfDetail": {"depth": 0}}}),
    ));
    let total = |s: &Value| -> u64 {
        s["routes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["weight"].as_u64().unwrap() + r["backWeight"].as_u64().unwrap_or(0))
            .sum()
    };
    // Between the two packages: c0, c1, c2, c3 (calls) and s0, s1 (imports).
    assert_eq!(total(&scene(&snapshot)), 6);
    let calls = ok(filter(&snapshot, json!({"edgeKinds": ["imports"]})));
    assert_eq!(total(&scene(&calls)), 4);
    let none = ok(filter(
        &snapshot,
        json!({"edgeKinds": ["imports", "calls"]}),
    ));
    assert!(
        route_ids(&scene(&none)).is_empty(),
        "nothing left between them: no route"
    );
}

#[test]
fn unknown_nodes_and_stale_requests_are_refused() {
    let snapshot = ok(call(
        json!({"op": "import", "graph": catalog(), "limit": 100}),
    ));
    let unknown = filter(&snapshot, json!({"nodes": ["nowhere"]}));
    assert_eq!(unknown["ok"], false);
    assert!(unknown["error"].as_str().unwrap().contains("Unknown node"));
    let stale = call(
        json!({"op": "filter", "snapshot": snapshot, "hide": {"nodeKinds": ["test"]},
        "expectedRevision": snapshot["revision"], "expectedLayoutVersion": 99}),
    );
    assert_eq!(stale["ok"], false);
    let wrong = filter(&snapshot, json!({"nodeKinds": "test"}));
    assert_eq!(wrong["ok"], false);
    // A kind the graph does not have hides nothing (a filter may name kinds of other views).
    let other = ok(filter(&snapshot, json!({"nodeKinds": ["module"]})));
    assert_eq!(bounds(&scene(&other)), bounds(&scene(&snapshot)));
}

#[test]
fn a_resident_session_filters_too() {
    let mut session = arqlet_runtime::engine_session::EngineSession::new();
    let opened = session.run_value(&json!({"op": "import", "graph": catalog(), "limit": 100}));
    assert_eq!(opened["ok"], true, "{opened}");
    let filtered =
        session.run_value(&json!({"op": "filter", "hide": {"nodeKinds": ["test"]}, "scene": true}));
    assert_eq!(filtered["ok"], true, "{filtered}");
    let ids: Vec<&str> = filtered["scene"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    assert!(!ids.iter().any(|id| id.ends_with("/test")));
}

#[test]
fn a_trace_follows_only_the_edge_kinds_asked_for() {
    let snapshot = ok(call(
        json!({"op": "import", "graph": catalog(), "limit": 100}),
    ));
    let trace = |from: &str, to: &str, kinds: Value| {
        let mut request = json!({"op": "trace", "snapshot": snapshot, "from": from, "to": to});
        if !kinds.is_null() {
            request["edgeKinds"] = kinds;
        }
        call(request)
    };
    // e0/f2 calls e1/f2 (twice), which imports e0/f0.
    let any = trace("e0/f2", "e0/f0", Value::Null);
    assert_eq!(any["found"], true, "{any}");
    assert_eq!(any["length"], 2);
    assert_eq!(any["edges"], json!(["c2", "c3", "s1"]));
    let both = trace("e0/f2", "e0/f0", json!(["calls", "imports"]));
    assert_eq!(both["edges"], any["edges"]);
    // Along calls only there is no way, in either direction.
    let calls = trace("e0/f2", "e0/f0", json!(["calls"]));
    assert_eq!(calls["ok"], true, "{calls}");
    assert_eq!(calls["found"], false);
    assert_eq!(calls["visible"]["routes"], json!([]));
    assert_eq!(
        trace("e0/f1", "e0/f2", json!(["calls"]))["edges"],
        json!(["x0"])
    );
    assert_eq!(trace("e0/f1", "e0/f2", json!(["imports"]))["found"], false);
    // Bad kinds are refused; a kind the graph lacks just finds nothing.
    for bad in [json!([]), json!("calls")] {
        assert_eq!(trace("e0/f1", "e0/f2", bad)["ok"], false);
    }
    assert_eq!(trace("e0/f1", "e0/f2", json!(["events"]))["found"], false);
    // In a session the same.
    let mut session = arqlet_runtime::engine_session::EngineSession::new();
    session.run_value(&json!({"op": "import", "graph": catalog(), "limit": 100, "scene": false}));
    let resident = session
        .run_value(&json!({"op": "trace", "from": "e0/f1", "to": "e0/f2", "edgeKinds": ["calls"]}));
    assert_eq!(resident["edges"], json!(["x0"]));
}

#[test]
fn a_compacting_filter_lays_the_view_out_again_without_the_hidden() {
    let snapshot = ok(call(
        json!({"op": "import", "graph": catalog(), "limit": 100}),
    ));
    let area = |s: &Value| {
        let b = &scene(s)["bounds"];
        b["width"].as_f64().unwrap() * b["height"].as_f64().unwrap()
    };
    let in_graph = |s: &Value, id: &str| {
        s["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["id"] == id)
    };
    // Kept in place: the hidden keep their room, the drawing does not shrink.
    let kept = ok(filter(&snapshot, json!({"nodes": ["e1"]})));
    assert_eq!(area(&kept), area(&snapshot));
    assert!(in_graph(&kept, "e1"), "still laid out");
    // Compact: laid out again without e1 and its files; the drawing closes up.
    let compact = ok(filter(&snapshot, json!({"nodes": ["e1"], "compact": true})));
    assert!(!in_graph(&compact, "e1") && !in_graph(&compact, "e1/f0"));
    assert!(
        area(&compact) < area(&snapshot) * 0.75,
        "{} vs {}",
        area(&compact),
        area(&snapshot)
    );
    assert_eq!(
        compact["options"]["hidden"],
        json!({"nodes": ["e1"], "compact": true})
    );
    assert_eq!(
        compact["layoutVersion"],
        snapshot["layoutVersion"].as_u64().unwrap() + 1
    );
    let s = scene(&compact);
    assert!(
        route_ids(&s)
            .iter()
            .all(|r| ["d0", "x0", "x1"].contains(&r.as_str())),
        "only edges inside e0"
    );
    // A toggle keeps the compacting filter; the same nodes can be named again, and a kept filter of them works too.
    let toggled = ok(call(
        json!({"op": "toggle", "snapshot": compact, "nodeId": "e0",
        "expectedRevision": compact["revision"], "expectedLayoutVersion": compact["layoutVersion"]}),
    ));
    assert_eq!(toggled["options"]["hidden"]["compact"], true);
    assert!(!in_graph(&toggled, "e1"));
    let back_to_kept = ok(filter(&compact, json!({"nodes": ["e1"]})));
    assert!(in_graph(&back_to_kept, "e1"), "laid out again with e1");
    // Showing everything again: everything is laid out again.
    let shown = ok(filter(&compact, json!({})));
    assert!(in_graph(&shown, "e1") && in_graph(&shown, "e1/f2"));
    assert_eq!(
        route_ids(&scene(&shown)).len(),
        route_ids(&scene(&snapshot)).len()
    );
    // Hiding an edge kind compactly keeps every node.
    let calls = ok(filter(
        &snapshot,
        json!({"edgeKinds": ["calls"], "compact": true}),
    ));
    assert!(in_graph(&calls, "e1/f0"));
    assert!(route_ids(&scene(&calls)).iter().all(|r| r.starts_with('s')));
}

/// #387: a route lifted onto collapsed containers is named after an edge that is still shown, not after a hidden one: with
/// kind `tests` hidden, the route of e1 (tests) and e2 (imports) between the packages is e2 (imports); when only an edge the
/// other way is left, the route runs the other way.
#[test]
fn a_lifted_route_is_not_named_after_a_hidden_edge() {
    let node = |id: &str, parent: Option<&str>| {
        let kind = if parent.is_some() { "m" } else { "package" };
        json!({"id": id, "kind": kind, "label": id, "parentId": parent})
    };
    let nodes = json!([
        node("p", None),
        node("q", None),
        node("a", Some("p")),
        node("c", Some("p")),
        node("b", Some("q")),
        node("d", Some("q"))
    ]);
    let routes_hiding = |edges: Value| -> Vec<[String; 4]> {
        let graph = json!({"nodes": nodes, "edges": edges});
        let imported = ok(call(json!({"op": "import", "graph": graph, "limit": 100,
            "options": {"levelOfDetail": {"depth": 0}}})));
        let hidden = ok(filter(&imported, json!({"edgeKinds": ["tests"]})));
        scene(&hidden)["routes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| ["id", "kind", "source", "target"].map(|k| r[k].as_str().unwrap().to_string()))
            .collect()
    };
    let same_way = routes_hiding(json!([
        {"id": "e1", "kind": "tests", "source": "a", "target": "b"},
        {"id": "e2", "kind": "imports", "source": "c", "target": "d"}]));
    assert_eq!(same_way, [["e2", "imports", "p", "q"].map(String::from)]);
    let other_way = routes_hiding(json!([
        {"id": "e1", "kind": "tests", "source": "a", "target": "b"},
        {"id": "e3", "kind": "imports", "source": "d", "target": "c"}]));
    assert_eq!(other_way, [["e3", "imports", "q", "p"].map(String::from)]);
}

/// #710: `options.hidden` of an import or a configure refuses a key the filter does not know, as `filter` does; the accepted
/// keys work, and a snapshot that holds a hidden set still loads.
#[test]
fn options_hidden_refuses_unknown_keys_in_requests() {
    let imported = call(json!({"op": "import", "graph": catalog(), "limit": 100,
        "options": {"hidden": {"edgeKinds": [], "where": {"since": 1930}}}}));
    assert_eq!(imported["ok"], false, "{imported}");
    let message = imported["error"].as_str().unwrap();
    assert!(
        message.contains("\"where\"") && message.contains("nodeKinds"),
        "{message}"
    );
    let snapshot = ok(call(
        json!({"op": "import", "graph": catalog(), "limit": 100,
        "options": {"hidden": {"nodeKinds": ["test"]}}}),
    ));
    let configured = call(
        json!({"op": "configure", "snapshot": snapshot, "options": {"hidden": {"edgeKind": ["calls"]}},
        "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]}),
    );
    assert_eq!(configured["ok"], false, "{configured}");
    assert!(
        configured["error"]
            .as_str()
            .unwrap()
            .contains("\"edgeKind\""),
        "{configured}"
    );
    // The snapshot with its hidden set loads and answers a scene.
    let again = call(json!({"op": "scene", "snapshot": snapshot}));
    assert_eq!(again["ok"], true, "{again}");
}

/// #710: a key of `hide` the filter does not know is refused, naming the key and the accepted ones; nothing is applied (the
/// revision stays), in a stateless request and in a session. The accepted keys answer as before.
#[test]
fn a_key_of_hide_the_filter_does_not_know_is_refused() {
    let snapshot = ok(call(
        json!({"op": "import", "graph": catalog(), "limit": 100}),
    ));
    for (hide, key) in [
        (json!({"edgeKinds": [], "where": {"since": 1930}}), "where"),
        (json!({"edgeKind": ["calls"]}), "edgeKind"),
        (json!({"nodeKind": ["test"]}), "nodeKind"),
    ] {
        let refused = filter(&snapshot, hide.clone());
        assert_eq!(refused["ok"], false, "{refused}");
        let message = refused["error"].as_str().unwrap();
        assert!(message.contains(&format!("\"{key}\"")), "{message}");
        for accepted in ["nodeKinds", "nodes", "edgeKinds", "compact"] {
            assert!(message.contains(accepted), "{message}");
        }
        assert!(refused.get("snapshot").is_none(), "{refused}");

        let mut session = arqlet_runtime::engine_session::EngineSession::new();
        let opened = session.run_value(&json!({"op": "import", "graph": catalog(), "limit": 100}));
        assert_eq!(opened["ok"], true, "{opened}");
        let before = session.run_value(&json!({"op": "export"}))["snapshot"]["revision"].clone();
        let refused = session.run_value(&json!({"op": "filter", "hide": hide}));
        assert_eq!(refused["ok"], false, "{refused}");
        assert!(refused["error"].as_str().unwrap().contains(key));
        let after = session.run_value(&json!({"op": "export"}))["snapshot"]["revision"].clone();
        assert_eq!(before, after, "a refused filter changes nothing");
    }
    // The accepted keys, all four, still work.
    let all = ok(filter(
        &snapshot,
        json!({"nodeKinds": ["test"], "nodes": ["e0/f1"], "edgeKinds": ["imports"], "compact": true}),
    ));
    assert_eq!(all["options"]["hidden"]["compact"], true, "{all}");
}

/// People (P) and awards (A): `p0` and `p1` have an advisor edge and awards, `p2` and `p4` only an award, `p3` no edge.
fn people_and_awards() -> Value {
    let node = |id: &str, kind: &str| json!({"id": id, "kind": kind, "label": id});
    let edge = |id: &str, kind: &str, s: &str, t: &str| json!({"id": id, "kind": kind, "source": s, "target": t});
    json!({
        "nodes": [node("p0", "P"), node("p1", "P"), node("p2", "P"), node("p3", "P"), node("p4", "P"),
            node("a0", "A"), node("a1", "A")],
        "edges": [edge("adv", "advisor", "p0", "p1"), edge("w0", "award", "p0", "a0"),
            edge("w1", "award", "p1", "a0"), edge("w2", "award", "p2", "a1"), edge("w4", "award", "p4", "a0")],
    })
}

fn node_ids(scene: &Value) -> Vec<String> {
    let mut ids: Vec<String> = bounds(scene).into_keys().collect();
    ids.sort();
    ids
}

/// #709 (provisional `dropOrphans`): a node that lost its last visible edge through the hide goes with it. Without the option
/// the answer is as before; a node with a visible edge stays; a node that had no edge before is not dropped.
#[test]
fn drop_orphans_takes_the_nodes_whose_last_visible_edge_was_hidden() {
    let snapshot = ok(call(
        json!({"op": "import", "graph": people_and_awards(), "limit": 100}),
    ));
    let all = ["a0", "a1", "p0", "p1", "p2", "p3", "p4"];
    // 2. Without the option: the awards go, the nodes stay, and nothing is serialized for the option.
    let plain = ok(filter(&snapshot, json!({"edgeKinds": ["award"]})));
    assert_eq!(plain["options"]["hidden"], json!({"edgeKinds": ["award"]}));
    assert_eq!(node_ids(&scene(&plain)), all);
    let off = ok(filter(
        &snapshot,
        json!({"edgeKinds": ["award"], "dropOrphans": false}),
    ));
    assert_eq!(off["options"], plain["options"]);
    // 1, 3, 4: with it, A and the P with only awards go; p0, p1 (an advisor edge) stay; p3 (no edge before) stays.
    for compact in [false, true] {
        let hide = json!({"edgeKinds": ["award"], "dropOrphans": true, "compact": compact});
        let dropped = ok(filter(&snapshot, hide));
        assert_eq!(
            dropped["options"]["hidden"]["dropOrphans"], true,
            "{dropped}"
        );
        let s = scene(&dropped);
        assert_eq!(node_ids(&s), ["p0", "p1", "p3"], "compact {compact}");
        assert_eq!(route_ids(&s), ["adv"]);
    }
    // The other direction: a hidden node takes the edges of its neighbours; `p4` had only that edge.
    let without_a0 = ok(filter(&snapshot, json!({"nodes": ["a0"]})));
    assert_eq!(
        node_ids(&scene(&without_a0)),
        ["a1", "p0", "p1", "p2", "p3", "p4"]
    );
    for compact in [false, true] {
        let hide = json!({"nodes": ["a0"], "dropOrphans": true, "compact": compact});
        let s = scene(&ok(filter(&snapshot, hide)));
        assert_eq!(
            node_ids(&s),
            ["a1", "p0", "p1", "p2", "p3"],
            "compact {compact}"
        );
    }
    // Hiding nothing drops nothing, also the nodes without an edge.
    let nothing = ok(filter(&snapshot, json!({"dropOrphans": true})));
    assert_eq!(node_ids(&scene(&nothing)), all);
}

/// #709: a value that is not a boolean is refused; the filter works in a session, which keeps it in its snapshot.
#[test]
fn drop_orphans_is_a_boolean_and_works_in_a_session() {
    let snapshot = ok(call(
        json!({"op": "import", "graph": people_and_awards(), "limit": 100}),
    ));
    let refused = filter(
        &snapshot,
        json!({"edgeKinds": ["award"], "dropOrphans": "yes"}),
    );
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(refused.get("snapshot").is_none(), "{refused}");
    let message = refused["error"].as_str().unwrap();
    assert!(message.contains("dropOrphans"), "{message}");

    let mut session = arqlet_runtime::engine_session::EngineSession::new();
    let opened =
        session.run_value(&json!({"op": "import", "graph": people_and_awards(), "limit": 100}));
    assert_eq!(opened["ok"], true, "{opened}");
    let answer = session
        .run_value(&json!({"op": "filter", "hide": {"edgeKinds": ["award"], "dropOrphans": true}}));
    assert_eq!(answer["ok"], true, "{answer}");
    let s = session.run_value(&json!({"op": "scene"}));
    assert_eq!(node_ids(&s["scene"]), ["p0", "p1", "p3"], "{s}");
}

/// #904: rows of a node that a filter hides are ignored, with `compact` (the node leaves the view) and without; and a refused filter
/// leaves the view as it was: the next request on the same snapshot answers as if the filter had not been sent.
#[test]
fn rows_of_a_hidden_node_are_ignored_and_a_refused_filter_changes_nothing() {
    let rows = json!([{"id": "r1", "label": "r1", "width": 80, "height": 20}]);
    let options = json!({"nodeRows": {"e0/f0": rows}});
    let snapshot = ok(call(
        json!({"op": "import", "graph": catalog(), "limit": 100, "options": options}),
    ));
    let before = scene(&snapshot);
    for compact in [true, false] {
        let hidden = filter(&snapshot, json!({"nodes": ["e0/f0"], "compact": compact}));
        assert_eq!(hidden["ok"], true, "compact {compact}: {hidden}");
        let shown = scene(&hidden["snapshot"]);
        assert!(
            !node_ids(&shown).contains(&"e0/f0".to_string()),
            "compact {compact}"
        );
        // The view that the filter left is a view like any other: it takes a next request.
        let again = filter(&hidden["snapshot"], json!({}));
        assert_eq!(again["ok"], true, "compact {compact}: {again}");
        assert_eq!(
            node_ids(&scene(&again["snapshot"])),
            node_ids(&before),
            "compact {compact}"
        );
    }
    // The same with the rows of a node that is hidden already: a view like any other.
    for compact in [true, false] {
        let options = json!({"nodeRows": {"e0/f0": rows}, "hidden": {"nodes": ["e0/f0"], "compact": compact}});
        let hidden =
            call(json!({"op": "import", "graph": catalog(), "limit": 100, "options": options}));
        assert_eq!(hidden["ok"], true, "compact {compact}: {hidden}");
        let next = filter(
            &hidden["snapshot"],
            json!({"nodes": ["e0/f0"], "edgeKinds": ["imports"], "compact": compact}),
        );
        assert_eq!(next["ok"], true, "compact {compact}: {next}");
        assert!(!node_ids(&scene(&next["snapshot"])).contains(&"e0/f0".to_string()));
    }
    // Refused (an unknown node), the same snapshot answers as before.
    let refused = filter(&snapshot, json!({"nodes": ["e0/nope"], "compact": false}));
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(scene(&snapshot), before);
    // In a session too: the next request answers as if the refused filter was never sent.
    let mut session = arqlet_runtime::engine_session::EngineSession::new();
    let opened = session
        .run_value(&json!({"op": "import", "graph": catalog(), "limit": 100, "options": options}));
    assert_eq!(opened["ok"], true, "{opened}");
    let first = session.run_value(&json!({"op": "scene"}));
    let refused = session
        .run_value(&json!({"op": "filter", "hide": {"nodes": ["e0/nope"], "compact": false}}));
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(session.run_value(&json!({"op": "scene"})), first);
    let hidden =
        session.run_value(&json!({"op": "filter", "hide": {"nodes": ["e0/f0"], "compact": false}}));
    assert_eq!(hidden["ok"], true, "{hidden}");
    let next = session.run_value(&json!({"op": "filter", "hide": {}}));
    assert_eq!(next["ok"], true, "{next}");
    assert_eq!(
        node_ids(&session.run_value(&json!({"op": "scene"}))["scene"]),
        node_ids(&first["scene"])
    );
}
