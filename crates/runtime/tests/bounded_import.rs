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
    // Reads of the graph and the projection answer from the placeholder: no layout, and the answer an immediate import gives.
    let near = json!({"op": "neighbourhood", "nodeId": "p39f4", "hops": 2});
    let a = ok(deferred.run_value(&near));
    assert!(
        deferred.layout_pending(),
        "a neighbourhood needs no drawing"
    );
    assert_eq!(a, ok(immediate.run_value(&near)));
    for request in [
        json!({"op": "trace", "from": "p0f0", "to": "p0f3"}),
        json!({"op": "find", "query": "fn 3."}),
    ] {
        let a = deferred.run_value(&request);
        assert!(deferred.layout_pending(), "{request}");
        assert_eq!(a, immediate.run_value(&request), "{request}");
    }
    // `details` of a node leaves its bounds out and says the drawing is pending; everything else is the immediate answer.
    let request = json!({"op": "details", "nodeId": "p0f1"});
    let mut a = ok(deferred.run_value(&request));
    assert!(deferred.layout_pending());
    assert_eq!(a["layoutPending"], true);
    let mut b = ok(immediate.run_value(&request));
    for answer in [&mut a, &mut b] {
        let node = answer["node"].as_object_mut().unwrap();
        node.remove("bounds");
        let map = answer.as_object_mut().unwrap();
        map.remove("layoutPending");
        map.remove("layoutRevision");
        map.remove("pendingPatches");
    }
    assert_eq!(a, b);
    // A drawing request makes the layout.
    ok(deferred.run_value(&json!({"op": "find", "query": "x", "key": null, "limit": 1})));
    let first = ok(deferred.run_value(&json!({"op": "scene"})));
    assert!(
        first.get("laidOut").is_some() || !deferred.layout_pending(),
        "{first}"
    );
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
    let (mut immediate, _) = import(&graph, 1000, json!({}));
    ok(immediate.run_value(&json!({"op": "patch", "patch": patch, "scene": false})));
    assert_eq!(
        reached(&mut deferred, "z", 2),
        reached(&mut immediate, "z", 2)
    );
    // The first drawing is the import's, and the patch laid out from it: the immediate session's snapshot, byte for byte.
    assert_eq!(export(&mut deferred), export(&mut immediate));
    assert!(!deferred.layout_pending());
    // A change whose payload is refused leaves the pending import as it was.
    let (mut s, _) = import(&graph, 1000, json!({"layout": "defer"}));
    let refused = s.run_value(
        &json!({"op": "change", "layout": "defer", "patch": patch, "payload": {"set": {"nodes": {"p1": {"label": "x"}}}}}),
    );
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(s.layout_pending());
    assert_eq!(s.run_value(&json!({"op": "memory"}))["nodes"], 30);
    // A patch that does not defer lays the first drawing out and the patch after it.
    let now = ok(s.run_value(&json!({"op": "patch", "patch": patch, "scene": false})));
    assert!(
        now.get("layoutPending").is_none() && !s.layout_pending(),
        "{now}"
    );
    assert_eq!(export(&mut s), export(&mut immediate));
}

fn view_of(s: &mut EngineSession) -> (Value, Value, Value) {
    let e = export(s);
    (
        e["sourceGraph"]["nodes"].clone(),
        e["graph"]["nodes"].clone(),
        e["fullGraph"].clone(),
    )
}

#[test]
fn a_bounded_deferred_import_keeps_the_view_the_immediate_one_keeps() {
    let graph = many_roots(GRAPH.0, GRAPH.1);
    let (mut probe, _) = import(&graph, 60, json!({}));
    let kept: Vec<String> = export(&mut probe)["sourceGraph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    let root = (0..GRAPH.0)
        .map(|r| format!("p{r}"))
        .find(|id| !kept.contains(id))
        .expect("a root the view dropped");
    let other = (0..GRAPH.0)
        .map(|r| format!("p{r}"))
        .filter(|id| !kept.contains(id) && *id != root)
        .last()
        .unwrap();
    let inside = kept.iter().find(|id| id.contains('f')).unwrap().clone();
    let z = json!({"nodes": [{"id": "z", "kind": "fn", "label": "z", "parentId": root}]});
    let steps = [
        z.clone(),
        json!({"removeNodes": ["z"]}),
        // A node moves out of its container and back.
        json!({"changeNodes": [{"id": inside, "parentId": other}]}),
        json!({"changeNodes": [{"id": inside, "parentId": kept.iter().find(|k| k.starts_with('p') && !k.contains('f')).unwrap()}]}),
    ];
    // One patch before the first layout: the session's whole snapshot equals the immediate one's.
    for step in [&steps[0], &steps[2]] {
        let (mut deferred, _) = import(&graph, 60, json!({"layout": "defer"}));
        let (mut immediate, _) = import(&graph, 60, json!({}));
        let r = ok(deferred
            .run_value(&json!({"op": "patch", "patch": step, "layout": "defer", "scene": false})));
        assert_eq!(r["layoutPending"], true);
        ok(immediate.run_value(&json!({"op": "patch", "patch": step, "scene": false})));
        assert_eq!(export(&mut deferred), export(&mut immediate), "{step}");
    }
    // Several patches, laid out together or one by one: the same view (the selection and the whole graph).
    for upto in [2, 4] {
        let (mut deferred, _) = import(&graph, 60, json!({"layout": "defer"}));
        let (mut immediate, _) = import(&graph, 60, json!({}));
        for step in &steps[..upto] {
            ok(deferred.run_value(
                &json!({"op": "patch", "patch": step, "layout": "defer", "scene": false}),
            ));
            ok(immediate.run_value(&json!({"op": "patch", "patch": step, "scene": false})));
        }
        assert_eq!(
            view_of(&mut deferred),
            view_of(&mut immediate),
            "{upto} patches"
        );
        // And once more with the first drawing made before the patches.
        let (mut warm, _) = import(&graph, 60, json!({}));
        for step in &steps[..upto] {
            ok(warm.run_value(
                &json!({"op": "patch", "patch": step, "layout": "defer", "scene": false}),
            ));
        }
        assert_eq!(
            view_of(&mut warm),
            view_of(&mut immediate),
            "{upto} patches, drawn first"
        );
    }
}

#[test]
fn a_patch_cannot_grow_a_bounded_view_past_its_limit() {
    let graph = many_roots(GRAPH.0, GRAPH.1);
    let (mut s, _) = import(&graph, 60, json!({}));
    let before = export(&mut s)["sourceGraph"]["nodes"]
        .as_array()
        .unwrap()
        .len();
    let nodes: Vec<Value> = (0..40)
        .map(|i| json!({"id": format!("new{i}"), "kind": "fn", "label": "n", "parentId": "p39"}))
        .collect();
    let a = ok(s.run_value(&json!({"op": "patch", "patch": {"nodes": nodes}, "scene": false})));
    let e = export(&mut s);
    let after = e["sourceGraph"]["nodes"].as_array().unwrap().len();
    assert!(after <= before + 1, "{before} -> {after}");
    assert!(a["droppedFromView"].as_u64().unwrap() > 0, "{a}");
    // They are in the whole graph.
    assert_eq!(e["fullGraph"]["nodes"].as_array().unwrap().len(), 240 + 40);
    assert!(
        reached(&mut s, "new39", 1)["nodes"]
            .as_array()
            .unwrap()
            .len()
            >= 1
    );
}

#[test]
fn the_edge_share_of_a_patch_is_counted_in_the_view() {
    let mut graph = many_roots(GRAPH.0, GRAPH.1);
    graph["defaultStrategy"] = json!("organic");
    let (mut s, _) = import(&graph, 60, json!({"options": {"incrementalPatch": true}}));
    let kept: Vec<String> = export(&mut s)["sourceGraph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    // Fifty edges outside the view (a quarter of the whole graph's) and none inside.
    let outside: Vec<String> = (0..GRAPH.0)
        .flat_map(|r| (1..GRAPH.1).map(move |f| (r, f)))
        .filter(|(r, f)| {
            !kept.contains(&format!("p{r}f{f}")) && !kept.contains(&format!("p{r}f{}", f - 1))
        })
        .map(|(r, f)| format!("c{r}-{f}"))
        .take(50)
        .collect();
    assert_eq!(outside.len(), 50);
    ok(s.run_value(&json!({"op": "patch", "patch": {"removeEdges": outside,
        "nodes": [{"id": "q", "kind": "fn", "label": "q", "parentId": kept.iter().find(|k| !k.contains('f')).unwrap()}]},
        "scene": false})));
    let notes: Vec<String> = export(&mut s)["layoutDiagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d.as_str().unwrap().to_string())
        .collect();
    let incremental: Vec<&String> = notes
        .iter()
        .filter(|d| d.contains("incrementalPatch"))
        .collect();
    assert!(
        incremental
            .iter()
            .any(|d| d.contains("incrementalPatch: local")),
        "{incremental:?}"
    );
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

/// Every read that answers from a deferred import's placeholder, against an immediate session's answer.
fn placeholder_reads_equal(graph: &Value, limit: usize, options: Value, nodes: &[String]) {
    let extra = if options.is_null() {
        json!({})
    } else {
        json!({"options": options})
    };
    let mut with_layout = extra.clone();
    with_layout["layout"] = json!("now");
    let (mut immediate, _) = import(graph, limit, with_layout);
    let mut deferred_request = extra.clone();
    deferred_request["layout"] = json!("defer");
    let (mut deferred, _) = import(graph, limit, deferred_request);
    assert!(deferred.layout_pending());
    let strip = |mut a: Value| {
        if let Some(node) = a.get_mut("node").and_then(Value::as_object_mut) {
            node.remove("bounds");
        }
        let map = a.as_object_mut().unwrap();
        for key in ["layoutPending", "layoutRevision", "pendingPatches"] {
            map.remove(key);
        }
        a
    };
    for id in nodes {
        let mut requests = vec![
            json!({"op": "details", "nodeId": id}),
            json!({"op": "neighbourhood", "nodeId": id, "hops": 2}),
            json!({"op": "find", "query": id}),
        ];
        requests.push(json!({"op": "trace", "from": id, "to": nodes[0]}));
        for request in requests {
            let a = deferred.run_value(&request);
            let b = immediate.run_value(&request);
            assert!(deferred.layout_pending(), "{request} laid out");
            assert_eq!(strip(a), strip(b), "{request}");
        }
    }
}

#[test]
fn placeholder_reads_equal_the_immediate_ones_in_bounded_and_abstracting_views() {
    let graph = many_roots(GRAPH.0, GRAPH.1);
    let (mut probe, _) = import(&graph, 60, json!({}));
    let kept: Vec<String> = export(&mut probe)["sourceGraph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    // A dropped node under a kept container, a kept node, a kept container, a dropped container, and the boundary: a kept
    // node next to a dropped one.
    let under_kept = (0..GRAPH.0)
        .filter(|r| kept.contains(&format!("p{r}")))
        .flat_map(|r| (0..GRAPH.1).map(move |f| format!("p{r}f{f}")))
        .find(|id| !kept.contains(id));
    let dropped_root = (0..GRAPH.0)
        .map(|r| format!("p{r}"))
        .find(|id| !kept.contains(id));
    let mut nodes: Vec<String> = vec![
        kept.iter().find(|id| id.contains('f')).unwrap().clone(),
        kept.iter().find(|id| !id.contains('f')).unwrap().clone(),
        "p33f1".into(),
        "p33".into(),
    ];
    nodes.extend(under_kept);
    nodes.extend(dropped_root.clone());
    nodes.extend(dropped_root.map(|r| format!("{r}f1")));
    placeholder_reads_equal(&graph, 60, Value::Null, &nodes);
    // A level of detail (a view that abstracts) and communities, bounded and not.
    for options in [
        json!({"levelOfDetail": {"nodes": 20, "edges": 60}}),
        json!({"communities": 4}),
    ] {
        for limit in [60, 1000] {
            placeholder_reads_equal(&graph, limit, options.clone(), &nodes);
        }
    }
}

/// #363: a patch of a bounded view is laid out as a patch of the unbounded view of the same selection is: the two imports
/// draw the same selection, take the same (local) path under `incrementalPatch`, and the patch gives the same drawing.
#[test]
fn a_bounded_patch_is_laid_out_as_the_unbounded_twin_of_its_selection() {
    let mut graph = many_roots(GRAPH.0, GRAPH.1);
    graph["defaultStrategy"] = json!("organic");
    let options = json!({"options": {"incrementalPatch": true}});
    let (mut bounded, _) = import(&graph, 80, options.clone());
    let selection = export(&mut bounded)["sourceGraph"].clone();
    let mut twin_graph = selection.clone();
    twin_graph["defaultStrategy"] = json!("organic");
    let (mut twin, _) = import(&twin_graph, 1000, options);
    // A view at its limit takes no new node, so the patch removes a leaf and adds an edge between two others.
    let leaves: Vec<Value> = selection["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| !n["parentId"].is_null())
        .map(|n| n["id"].clone())
        .collect();
    let patch = json!({"removeNodes": [leaves[2]],
        "edges": [{"id": "qe", "kind": "calls", "source": leaves[0], "target": leaves[4]}]});
    for s in [&mut bounded, &mut twin] {
        ok(s.run_value(&json!({"op": "patch", "patch": patch, "scene": false})));
    }
    let (b, t) = (export(&mut bounded), export(&mut twin));
    for s in [&b, &t] {
        let notes = s["layoutDiagnostics"].to_string();
        assert!(notes.contains("incrementalPatch: local"), "{notes}");
        // Complete: every edge of the view has a route.
        assert_eq!(
            s["routes"].as_array().unwrap().len(),
            s["graph"]["edges"].as_array().unwrap().len()
        );
    }
    let ids = |s: &Value| -> Vec<String> {
        s["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].to_string())
            .collect()
    };
    let (bi, ti) = (ids(&b), ids(&t));
    assert!(
        bi == ti,
        "nodes: {} against {}; only bounded {:?}; only twin {:?}",
        bi.len(),
        ti.len(),
        bi.iter().filter(|i| !ti.contains(i)).collect::<Vec<_>>(),
        ti.iter().filter(|i| !bi.contains(i)).collect::<Vec<_>>()
    );
    assert!(b["graph"]["nodes"] == t["graph"]["nodes"], "node records");
    assert!(!bi.contains(&leaves[2].to_string()));
    assert!(b["boxes"] == t["boxes"], "boxes");
    assert!(b["routes"] == t["routes"], "routes");
    assert_eq!(b["fullGraph"]["nodes"].as_array().unwrap().len(), 239);
}

/// #583 lever 2: a bounded import that left its first layout for later holds the whole graph once (the placeholder's chunks),
/// not a second time as the flat graph its pending layout was prepared with. The first layout takes the whole graph back from
/// the placeholder and gives the scene and the snapshot an immediate import gives.
#[test]
fn a_pending_first_layout_does_not_hold_the_whole_graph_twice() {
    let graph = many_roots(GRAPH.0, GRAPH.1);
    let (mut deferred, _) = import(&graph, 60, json!({"layout": "defer"}));
    assert!(deferred.layout_pending());
    let m = ok(deferred.run_value(&json!({"op": "memory"})));
    let full = m["parts"]["fullGraph"].as_u64().unwrap();
    let pending = m["parts"]["pendingImport"].as_u64().unwrap();
    assert!(
        pending * 20 < full,
        "pending import {pending} B beside the whole graph {full} B"
    );
    // A read that needs no drawing does not bring it back.
    ok(deferred.run_value(&json!({"op": "neighbourhood", "nodeId": "p39f4", "hops": 2})));
    assert!(deferred.layout_pending());
    // The first view: the same scene, snapshot and whole graph as an immediate import.
    let (mut immediate, _) = import(&graph, 60, json!({}));
    let a = ok(deferred.run_value(&json!({"op": "scene"})));
    let b = ok(immediate.run_value(&json!({"op": "scene"})));
    assert_eq!(a["scene"], b["scene"]);
    let (a, b) = (export(&mut deferred), export(&mut immediate));
    assert_eq!(a["fullGraph"], b["fullGraph"]);
    assert_eq!(a["fullGraph"]["nodes"].as_array().unwrap().len(), 240);
    let m = ok(deferred.run_value(&json!({"op": "memory"})));
    assert!(m["parts"].get("pendingImport").is_none());
}

/// A graph with what the whole graph's `rest` holds beside nodes and edges: ports and their bindings, a bus, memberships and an
/// edge without a target (a repeated node id is refused by validation, so the chunks' round trip covers it in the model).
fn with_rest(graph: &Value) -> Value {
    let mut g = graph.clone();
    g["ports"] = json!([
        {"id": "p0f1.out", "nodeId": "p0f1", "side": "right", "offset": 0.5},
        {"id": "p0f2.in", "nodeId": "p0f2", "side": "left", "offset": 0.5}
    ]);
    g["edgePorts"] = json!([{"edgeId": "c0-2", "sourcePort": "p0f1.out", "targetPort": "p0f2.in"}]);
    g["buses"] = json!([{"id": "bus", "edges": ["c1-2", "c1-3"]}]);
    g["memberships"] = json!({"dimensions": [{"id": "team", "groups": [
        {"id": "red", "members": ["p1f1", "p2f1", "p39f1"]}]}]});
    g["edges"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "open", "kind": "calls", "source": "p3f1"}));
    g
}

/// #583 lever 2: the first layout of a deferred import takes the whole graph back from the placeholder; on a graph with ports,
/// bindings, a bus, memberships and an open edge, the snapshot (the export) is the immediate import's, not only its scene.
#[test]
fn a_deferred_import_of_a_graph_with_ports_and_buses_equals_an_immediate_one() {
    let graph = with_rest(&many_roots(GRAPH.0, GRAPH.1));
    let (mut deferred, _) = import(&graph, 60, json!({"layout": "defer"}));
    let (mut immediate, _) = import(&graph, 60, json!({}));
    assert!(deferred.layout_pending());
    let a = ok(deferred.run_value(&json!({"op": "scene"})));
    let b = ok(immediate.run_value(&json!({"op": "scene"})));
    assert_eq!(a["scene"], b["scene"]);
    let (a, b) = (export(&mut deferred), export(&mut immediate));
    assert_eq!(a["fullGraph"], b["fullGraph"]);
    assert_eq!(a["fullGraph"]["ports"].as_array().map(Vec::len), Some(2));
    assert_eq!(a["fullGraph"]["buses"].as_array().map(Vec::len), Some(1));
    assert_eq!(a, b, "the whole snapshot");
}

/// The same with a patch before the first layout: the layout is made from the placeholder's patched graph, and the snapshot
/// keeps the patched whole graph.
#[test]
fn a_patch_before_the_first_layout_keeps_the_patched_whole_graph() {
    let graph = with_rest(&many_roots(GRAPH.0, GRAPH.1));
    let patch = json!({
        "removeNodes": ["p39f4"],
        "nodes": [{"id": "new", "kind": "fn", "label": "new", "parentId": "p38"}],
        "edges": [{"id": "e-new", "kind": "calls", "source": "p38f1", "target": "new"}],
    });
    let (mut deferred, _) = import(&graph, 60, json!({"layout": "defer"}));
    ok(deferred
        .run_value(&json!({"op": "patch", "patch": patch, "layout": "defer", "scene": false})));
    assert!(deferred.layout_pending());
    let (mut immediate, _) = import(&graph, 60, json!({}));
    ok(immediate.run_value(&json!({"op": "patch", "patch": patch, "scene": false})));
    ok(deferred.run_value(&json!({"op": "scene"})));
    let (a, b) = (export(&mut deferred), export(&mut immediate));
    assert_eq!(a["fullGraph"], b["fullGraph"]);
    assert_eq!(a["sourceGraph"], b["sourceGraph"]);
    assert_eq!(a["revision"], b["revision"]);
    assert_eq!(a["fullGraph"]["nodes"].as_array().unwrap().len(), 240);
    assert!(!deferred.layout_pending());
}
