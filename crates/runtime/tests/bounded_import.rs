//! #349 and #350 (provisional): an import whose graph has more roots than the view limit keeps the whole graph as the
//! session's graph (only the drawing is bounded) and says what the view keeps and leaves out; an import with
//! `layout: "defer"` builds the graph and leaves the first layout for the first request that needs the drawing.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

/// `roots` packages of `size` functions each, a chain in every package and a call from each package to the next one.
fn many_roots(roots: usize, size: usize) -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for r in 0..roots {
        nodes.push(
            json!({"id": format!("p{r}"), "kind": "package", "label": format!("package {r}")}),
        );
        for f in 0..size {
            nodes.push(json!({"id": format!("p{r}f{f}"), "kind": "fn", "label": format!("fn {r}.{f}"), "parentId": format!("p{r}")}));
            if f > 0 {
                edges.push(json!({"id": format!("c{r}-{f}"), "kind": "calls", "source": format!("p{r}f{}", f - 1), "target": format!("p{r}f{f}")}));
            }
        }
        edges.push(json!({"id": format!("x{r}"), "kind": "imports", "source": format!("p{r}f0"), "target": format!("p{}f1", (r + 1) % roots)}));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn import(graph: &Value, limit: usize, extra: Value) -> (EngineSession, Value) {
    let mut s = EngineSession::new();
    let mut request = json!({"op": "import", "graph": graph, "limit": limit, "scene": false});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    let answer = ok(s.run_value(&request));
    (s, answer)
}

fn export(s: &mut EngineSession) -> Value {
    ok(s.run_value(&json!({"op": "export"})))["snapshot"].clone()
}

/// What `neighbourhood` finds of `node` (the ids it reaches, not what the view shows of them).
fn reached(s: &mut EngineSession, node: &str, hops: u64) -> Value {
    let a = ok(s.run_value(&json!({"op": "neighbourhood", "nodeId": node, "hops": hops})));
    json!({"nodes": a["nodes"], "edges": a["edges"]})
}

const GRAPH: (usize, usize) = (40, 5);

#[test]
fn a_bounded_import_keeps_the_whole_graph_and_says_what_the_view_left_out() {
    let graph = many_roots(GRAPH.0, GRAPH.1);
    let (mut bounded, answer) = import(&graph, 60, json!({}));
    // 40 roots and 240 nodes; the view keeps what 60 nodes select.
    let kept = &answer["kept"];
    let dropped = &answer["dropped"];
    assert!(kept["nodes"].as_u64().unwrap() >= 1 && kept["nodes"].as_u64().unwrap() < 240);
    assert_eq!(
        kept["nodes"].as_u64().unwrap() + dropped["nodes"].as_u64().unwrap(),
        240,
        "{answer}"
    );
    assert_eq!(
        kept["roots"].as_u64().unwrap() + dropped["roots"].as_u64().unwrap(),
        40
    );
    assert_eq!(
        kept["edges"].as_u64().unwrap() + dropped["edges"].as_u64().unwrap(),
        40 * 4 + 40
    );
    // An import that kept every node answers as it always did.
    let (_, whole) = import(&graph, 1000, json!({}));
    assert!(whole.get("kept").is_none() && whole.get("dropped").is_none());

    let snapshot = export(&mut bounded);
    assert_eq!(snapshot["sourceBounded"], 240);
    assert_eq!(
        snapshot["fullGraph"]["nodes"].as_array().unwrap().len(),
        240
    );
    assert_eq!(snapshot["viewLimit"], 60);
    assert!(snapshot["sourceGraph"]["nodes"].as_array().unwrap().len() < 240);
    // The drawing is bounded.
    assert!(snapshot["graph"]["nodes"].as_array().unwrap().len() < 240);
}

#[test]
fn a_bounded_import_answers_every_graph_request_like_an_unbounded_one() {
    let graph = many_roots(GRAPH.0, GRAPH.1);
    let (mut bounded, _) = import(&graph, 60, json!({}));
    let (mut whole, _) = import(&graph, 1000, json!({}));
    // The nodes of the last packages are not in the view.
    let dropped = {
        let s = export(&mut bounded);
        let kept: Vec<&str> = s["sourceGraph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_str().unwrap())
            .collect();
        (0..GRAPH.0)
            .map(|r| format!("p{r}f2"))
            .find(|id| !kept.contains(&id.as_str()))
            .expect("a node the view dropped")
    };
    for node in [dropped.as_str(), "p0f1", "p39f4"] {
        for hops in [1, 3] {
            assert_eq!(
                reached(&mut bounded, node, hops),
                reached(&mut whole, node, hops),
                "{node} within {hops}"
            );
        }
    }
    // A node outside the view is found, with what the view shows of it (nothing).
    let label = format!("fn {}.2", &dropped[1..dropped.len() - 2]);
    let find = ok(bounded.run_value(&json!({"op": "find", "query": label})));
    assert_eq!(find["matches"][0]["id"], dropped.as_str(), "{find}");
    assert_eq!(find["matches"][0]["shownAs"], Value::Null);
    let twin = ok(whole.run_value(&json!({"op": "find", "query": label})));
    assert_eq!(twin["total"], find["total"]);
    let details = ok(bounded.run_value(&json!({"op": "details", "nodeId": dropped})));
    let twin = ok(whole.run_value(&json!({"op": "details", "nodeId": dropped})));
    assert_eq!(details["node"]["id"], twin["node"]["id"]);
    assert_eq!(details["node"]["edges"], twin["node"]["edges"]);
    // Properties of a dropped node are accepted: the content checks against the whole graph.
    let payload = json!({"op": "payload", "set": {"nodes": {dropped.clone(): {"owner": "a"}}}, "scene": false});
    assert_eq!(ok(bounded.run_value(&payload))["ok"], true);
}

#[cfg(feature = "query")]
#[test]
fn a_bounded_import_answers_queries_like_an_unbounded_one() {
    let graph = many_roots(GRAPH.0, GRAPH.1);
    let (mut bounded, _) = import(&graph, 60, json!({}));
    let (mut whole, _) = import(&graph, 1000, json!({}));
    for query in [
        "MATCH (n) RETURN count(n) AS n",
        "MATCH ()-[e]->() RETURN count(e) AS e",
        "MATCH (a:fn)-[:calls]->(b:fn) RETURN a.id, b.id ORDER BY a.id, b.id",
        "MATCH (n {id: 'p39f4'}) RETURN n.label AS label",
    ] {
        let a = bounded.run_value(&json!({"op": "query", "query": query}));
        let b = whole.run_value(&json!({"op": "query", "query": query}));
        assert_eq!(a, b, "{query}");
    }
}

#[test]
fn a_patch_sees_the_whole_graph_of_a_bounded_import() {
    let graph = many_roots(GRAPH.0, GRAPH.1);
    for defer in [false, true] {
        let (mut bounded, _) = import(&graph, 60, json!({}));
        let (mut whole, _) = import(&graph, 1000, json!({}));
        // Names a node and an edge the view dropped, and adds a node under a dropped package.
        let patch = json!({
            "removeNodes": ["p39f4"],
            "nodes": [{"id": "new", "kind": "fn", "label": "new", "parentId": "p38"}],
            "edges": [{"id": "e-new", "kind": "calls", "source": "p38f1", "target": "new"}],
            "removeEdges": ["x37"],
        });
        let layout = if defer { "defer" } else { "now" };
        for s in [&mut bounded, &mut whole] {
            ok(s.run_value(
                &json!({"op": "patch", "patch": patch, "layout": layout, "scene": false}),
            ));
        }
        let a = ok(bounded.run_value(&json!({"op": "export"})));
        let b = ok(whole.run_value(&json!({"op": "export"})));
        let (a, b) = (&a["snapshot"], &b["snapshot"]);
        assert_eq!(a["fullGraph"], b["sourceGraph"], "defer {defer}");
        assert_eq!(a["revision"], b["revision"]);
        assert_eq!(a["sourceBounded"], 240);
        assert!(a["graph"]["nodes"].as_array().unwrap().len() < 240);
        assert_eq!(
            reached(&mut bounded, "new", 2),
            reached(&mut whole, "new", 2)
        );
    }
}

#[test]
fn a_diff_applies_to_the_whole_graph_of_a_bounded_import() {
    let graph = many_roots(GRAPH.0, GRAPH.1);
    let (mut bounded, _) = import(&graph, 60, json!({}));
    let mut next = graph.clone();
    next["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "late", "kind": "fn", "label": "late", "parentId": "p39"}));
    let a = ok(bounded.run_value(&json!({"op": "diff", "graph": next, "apply": false})));
    assert_eq!(a["expressible"], true, "{a}");
    let a =
        ok(bounded.run_value(&json!({"op": "diff", "graph": next, "apply": true, "scene": false})));
    assert_eq!(a["applied"], true, "{a}");
    let again = ok(bounded.run_value(&json!({"op": "diff", "graph": next})));
    assert_eq!(again["empty"], true);
}

#[test]
fn a_view_edit_of_a_bounded_import_follows_in_the_whole_graph() {
    let graph = many_roots(GRAPH.0, GRAPH.1);
    let (mut s, _) = import(&graph, 60, json!({}));
    let snapshot = export(&mut s);
    let shown = snapshot["sourceGraph"]["nodes"][1]["id"]
        .as_str()
        .unwrap()
        .to_string();
    ok(s.run_value(&json!({"op": "shape", "nodeId": shown, "shape": "circle",
        "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]})));
    let after = export(&mut s);
    let in_full = after["fullGraph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == shown.as_str())
        .unwrap();
    assert_eq!(in_full["shape"], "circle");
    assert_eq!(after["fullGraph"]["nodes"].as_array().unwrap().len(), 240);
    assert_eq!(after["fullGraph"]["edges"], snapshot["fullGraph"]["edges"]);
}

#[test]
fn a_stateless_bounded_snapshot_carries_the_whole_graph() {
    let graph = many_roots(GRAPH.0, GRAPH.1);
    let answer: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": 60, "omitSource": true}).to_string(),
    ))
    .unwrap();
    ok(answer.clone());
    assert!(answer["kept"]["nodes"].as_u64().unwrap() < 240, "{answer}");
    let snapshot = answer["snapshot"].clone();
    assert_eq!(
        snapshot["fullGraph"]["nodes"].as_array().unwrap().len(),
        240
    );
    let near: Value = serde_json::from_str(&dispatch(
        &json!({"op": "neighbourhood", "snapshot": snapshot, "nodeId": "p39f4", "hops": 1})
            .to_string(),
    ))
    .unwrap();
    assert!(
        near["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n == "p39f3"),
        "{near}"
    );
    // A patch through dispatch changes the whole graph.
    let patched: Value = serde_json::from_str(&dispatch(
        &json!({"op": "patch", "snapshot": snapshot, "expectedRevision": snapshot["revision"],
            "expectedLayoutVersion": snapshot["layoutVersion"], "patch": {"removeNodes": ["p39f4"]}})
        .to_string(),
    ))
    .unwrap();
    ok(patched.clone());
    assert_eq!(
        patched["snapshot"]["fullGraph"]["nodes"]
            .as_array()
            .unwrap()
            .len(),
        239
    );
    // A snapshot of an earlier version (a selection and `sourceBounded`, no whole graph) works as before.
    let mut old = snapshot.clone();
    old.as_object_mut().unwrap().remove("fullGraph");
    let diff: Value = serde_json::from_str(&dispatch(
        &json!({"op": "diff", "snapshot": old, "graph": many_roots(GRAPH.0, GRAPH.1)}).to_string(),
    ))
    .unwrap();
    assert_eq!(diff["expressible"], false, "{diff}");
}

#[test]
fn a_deferred_import_lays_out_once_for_the_first_drawing_request() {
    let graph = many_roots(6, 4);
    let (mut immediate, _) = import(&graph, 1000, json!({}));
    let (mut deferred, answer) = import(&graph, 1000, json!({"layout": "defer"}));
    assert_eq!(answer["layoutPending"], true, "{answer}");
    assert!(answer.get("scene").is_none());
    // Requests that need no drawing leave it pending and answer as an immediate import does.
    for request in [
        json!({"op": "content"}),
        json!({"op": "changesSince", "sequence": 0}),
    ] {
        let mut a = deferred.run_value(&request);
        let b = immediate.run_value(&request);
        assert_eq!(a["layoutPending"], Value::Null, "{a}");
        a.as_object_mut().map(|m| m.remove("layoutPending"));
        assert_eq!(a, b);
    }
    let memory = deferred.run_value(&json!({"op": "memory"}));
    assert_eq!(memory["layoutPending"], true);
    assert_eq!(
        memory["nodes"],
        immediate.run_value(&json!({"op": "memory"}))["nodes"]
    );
    assert!(deferred.layout_pending());
    // The first drawing request lays out, once, and gives the immediate import's scene.
    let scene = ok(deferred.run_value(&json!({"op": "scene"})));
    assert_eq!(scene["laidOut"], true);
    assert!(!deferred.layout_pending());
    assert_eq!(
        scene["scene"],
        ok(immediate.run_value(&json!({"op": "scene"})))["scene"]
    );
    assert_eq!(export(&mut deferred), export(&mut immediate));
    let again = ok(deferred.run_value(&json!({"op": "scene"})));
    assert!(again.get("laidOut").is_none());
}

#[test]
fn a_deferred_import_answers_the_graph_requests_like_an_immediate_one() {
    let graph = many_roots(GRAPH.0, GRAPH.1);
    let (mut immediate, _) = import(&graph, 60, json!({}));
    let (mut deferred, answer) = import(&graph, 60, json!({"layout": "defer"}));
    assert_eq!(answer["layoutPending"], true);
    // The counts of a bounded import do not need the drawing.
    let (_, twin) = import(&graph, 60, json!({}));
    assert_eq!(answer["kept"], twin["kept"]);
    assert_eq!(answer["dropped"], twin["dropped"]);
    #[cfg(feature = "query")]
    for query in [
        "MATCH (n) RETURN count(n) AS n",
        "MATCH (a:fn)-[:calls]->(b:fn) RETURN a.id, b.id ORDER BY a.id, b.id",
    ] {
        let a = deferred.run_value(&json!({"op": "query", "query": query}));
        assert_eq!(
            a,
            immediate.run_value(&json!({"op": "query", "query": query})),
            "{query}"
        );
        assert!(deferred.layout_pending(), "a query does not lay out");
    }
    let a = reached(&mut deferred, "p39f4", 2);
    assert!(
        !deferred.layout_pending(),
        "a neighbourhood reports what the view shows"
    );
    assert_eq!(a, reached(&mut immediate, "p39f4", 2));
    assert_eq!(export(&mut deferred), export(&mut immediate));
}

#[test]
fn a_patch_before_the_first_layout_does_no_layout_work() {
    let graph = many_roots(6, 4);
    let patch = json!({"nodes": [{"id": "z", "kind": "fn", "label": "z", "parentId": "p1"}],
        "edges": [{"id": "ze", "kind": "calls", "source": "z", "target": "p1f1"}]});
    let (mut deferred, _) = import(&graph, 1000, json!({"layout": "defer"}));
    let a = ok(deferred
        .run_value(&json!({"op": "patch", "patch": patch, "layout": "defer", "scene": false})));
    assert_eq!(a["layoutPending"], true, "{a}");
    assert_eq!(a["revision"], 1);
    assert!(deferred.layout_pending());
    // The graph is the patched one for what reads it.
    let (mut twin, _) = {
        let mut g = graph.clone();
        g["nodes"]
            .as_array_mut()
            .unwrap()
            .extend(patch["nodes"].as_array().unwrap().clone());
        g["edges"]
            .as_array_mut()
            .unwrap()
            .extend(patch["edges"].as_array().unwrap().clone());
        import(&g, 1000, json!({}))
    };
    assert_eq!(reached(&mut deferred, "z", 2), reached(&mut twin, "z", 2));
    // The same drawing as an import of the patched graph; only the revision differs.
    let geometry = |s: &mut EngineSession| {
        let mut scene = ok(s.run_value(&json!({"op": "scene"})))["scene"].clone();
        scene.as_object_mut().unwrap().remove("revision");
        scene
    };
    assert_eq!(geometry(&mut deferred), geometry(&mut twin));
    // A change whose payload is refused leaves the pending import as it was.
    let (mut s, _) = import(&graph, 1000, json!({"layout": "defer"}));
    let refused = s.run_value(
        &json!({"op": "change", "layout": "defer", "patch": patch, "payload": {"set": {"nodes": {"p1": {"label": "x"}}}}}),
    );
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(s.layout_pending());
    assert_eq!(s.run_value(&json!({"op": "memory"}))["nodes"], 30);
    // A patch that does not defer lays the first drawing out, for the patched graph.
    let now = ok(s.run_value(&json!({"op": "patch", "patch": patch, "scene": false})));
    assert!(
        now.get("layoutPending").is_none() && !s.layout_pending(),
        "{now}"
    );
    assert_eq!(geometry(&mut s), geometry(&mut twin));
}

#[test]
fn the_session_mode_applies_to_the_import_and_dispatch_refuses_deferral() {
    let graph = many_roots(6, 4);
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "layoutMode", "mode": "onDemand"})));
    let answer = ok(s.run_value(&json!({"op": "import", "graph": graph, "limit": 1000})));
    assert_eq!(answer["layoutPending"], true, "{answer}");
    // `layout: "now"` lays out whatever the mode.
    let answer =
        ok(s.run_value(&json!({"op": "import", "graph": graph, "limit": 1000, "layout": "now"})));
    assert_eq!(answer["layoutPending"], Value::Null, "{answer}");
    assert!(answer.get("scene").is_some());
    // Text form, as a host sends it.
    let text = json!({"op": "import", "graph": graph, "limit": 1000}).to_string();
    let answer: Value = serde_json::from_str(&s.run(&text)).unwrap();
    assert_eq!(answer["layoutPending"], true, "{answer}");
    let refused: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": 1000, "layout": "defer"}).to_string(),
    ))
    .unwrap();
    assert_eq!(refused["ok"], false);
    assert!(refused["error"]
        .as_str()
        .unwrap()
        .contains("resident session"));
    let bad =
        s.run_value(&json!({"op": "import", "graph": graph, "limit": 1000, "layout": "later"}));
    assert_eq!(bad["ok"], false);
}
