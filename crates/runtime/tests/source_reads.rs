//! #402: `neighbourhood`, `details` and `find` answered by a source on the whole graph, without a view (`sourceRead`), with
//! `sourceRevision` and without the fields that describe a drawing.
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};

/// A package `p` with a, b; x outside. A cycle a, b, x; a self-loop on b; two parallel edges a to b; an unresolved edge of a.
fn graph() -> Value {
    json!({
        "nodes": [
            {"id": "p", "kind": "package", "label": "p"},
            {"id": "a", "kind": "file", "label": "alpha", "parentId": "p"},
            {"id": "b", "kind": "file", "label": "beta", "parentId": "p"},
            {"id": "x", "kind": "file", "label": "alpha two"},
            {"id": "lone", "kind": "file", "label": "lone"},
        ],
        "edges": [
            {"id": "ab", "kind": "calls", "source": "a", "target": "b"},
            {"id": "ab2", "kind": "uses", "source": "a", "target": "b"},
            {"id": "bx", "kind": "calls", "source": "b", "target": "x"},
            {"id": "xa", "kind": "calls", "source": "x", "target": "a"},
            {"id": "bb", "kind": "calls", "source": "b", "target": "b"},
            {"id": "u", "kind": "calls", "source": "a", "target": null},
        ],
    })
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

fn store() -> SharedViewStore {
    let store = SharedViewStore::default();
    store.open_source(&json!({"graph": graph()}).to_string());
    store
}

fn read(store: &SharedViewStore, request: Value) -> Value {
    parse(&store.source_read(1, &request.to_string()))
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn strings(v: &Value) -> Vec<&str> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect()
}

#[test]
fn details_of_a_node_have_no_drawn_state() {
    let s = store();
    // Properties come from the source's content.
    let set = json!({"op": "payload", "set": {"nodes": {"a": {"owner": "Ann", "loc": 120}}, "edges": {"ab": {"since": 2024}}}});
    ok(parse(&s.source_run(1, &set.to_string())));
    let a = ok(read(&s, json!({"op": "details", "nodeId": "a"})));
    assert_eq!(a["sourceRevision"], 2);
    assert_eq!(a["contentRevision"], 1);
    let n = &a["node"];
    assert_eq!(
        (&n["id"], &n["kind"], &n["label"], &n["parents"]),
        (&json!("a"), &json!("file"), &json!("alpha"), &json!(["p"]))
    );
    assert_eq!(n["properties"], json!({"loc": 120, "owner": "Ann"}));
    // Parallel edges both count as the node's edges.
    assert_eq!(
        (n["incoming"].as_u64(), n["outgoing"].as_u64()),
        (Some(1), Some(2))
    );
    for field in ["shownAs", "bounds", "collapsed"] {
        assert!(n.get(field).is_none(), "{field}: {a}");
    }
    assert!(a.get("route").is_none() && a.get("edge").is_none());
    // A container knows its children, a self-loop counts in both directions.
    let p = ok(read(&s, json!({"op": "details", "nodeId": "p"})));
    assert_eq!(
        (
            p["node"]["children"].as_u64(),
            p["node"]["descendants"].as_u64()
        ),
        (Some(2), Some(2))
    );
    let b = ok(read(&s, json!({"op": "details", "nodeId": "b"})));
    assert_eq!(
        (
            b["node"]["incoming"].as_u64(),
            b["node"]["outgoing"].as_u64()
        ),
        (Some(3), Some(2))
    );
}

#[test]
fn details_of_an_edge_have_no_route() {
    let s = store();
    let set = json!({"op": "payload", "set": {"edges": {"ab": {"since": 2024}}}});
    ok(parse(&s.source_run(1, &set.to_string())));
    let e = ok(read(&s, json!({"op": "details", "edgeId": "ab"})));
    assert_eq!(e["edge"]["source"], "a");
    assert_eq!(e["edge"]["target"], "b");
    assert_eq!(e["edge"]["properties"], json!({"since": 2024}));
    assert!(
        e["edge"].get("route").is_none() && e.get("route").is_none(),
        "{e}"
    );
    // An unresolved edge is excluded when the source is opened, as for every view: it is not an edge to ask about.
    let u = read(&s, json!({"op": "details", "edgeId": "u"}));
    assert_eq!(u["ok"], false);
    // A parallel edge is its own edge.
    assert_eq!(
        ok(read(&s, json!({"op": "details", "edgeId": "ab2"})))["edge"]["kind"],
        "uses"
    );
    assert_eq!(
        read(&s, json!({"op": "details", "nodeId": "nope"}))["ok"],
        false
    );
    assert_eq!(
        read(&s, json!({"op": "details", "edgeId": "nope"}))["ok"],
        false
    );
}

#[test]
fn find_lists_ids_kinds_labels_and_parents() {
    let s = store();
    let found = ok(read(&s, json!({"op": "find", "query": "alpha"})));
    assert_eq!(found["sourceRevision"], 1);
    assert_eq!(found["total"], 2);
    let ids: Vec<&str> = found["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["a", "x"], "an exact match first, then a prefix");
    let m = &found["matches"][0];
    assert_eq!(m["parents"], json!(["p"]));
    assert_eq!((&m["kind"], &m["label"]), (&json!("file"), &json!("alpha")));
    assert!(m.get("shownAs").is_none(), "{found}");
    // By a property key, through the property index.
    let set = json!({"op": "payload", "set": {"nodes": {"b": {"owner": "Bob"}, "x": {"owner": "Bobby"}}}});
    ok(parse(&s.source_run(1, &set.to_string())));
    let by_key = ok(read(
        &s,
        json!({"op": "find", "query": "bob", "key": "owner"}),
    ));
    assert_eq!(by_key["total"], 2);
    assert_eq!(by_key["matches"][0]["value"], "Bob");
    assert_eq!(by_key["contentRevision"], 1);
    assert!(by_key["matches"][0].get("shownAs").is_none());
}

#[test]
fn neighbourhood_walks_the_whole_graph_and_names_no_drawing() {
    let s = store();
    let one = ok(read(&s, json!({"op": "neighbourhood", "nodeId": "a"})));
    assert_eq!(one["sourceRevision"], 1);
    for field in ["visible", "distance"] {
        assert!(one.get(field).is_none(), "{field}: {one}");
    }
    // The cycle, the parallel edges and the self-loop are walked; the unresolved edge leads nowhere.
    let two = ok(read(
        &s,
        json!({"op": "neighbourhood", "nodeId": "a", "hops": 3}),
    ));
    let nodes = strings(&two["nodes"]);
    assert!(nodes.contains(&"a") && nodes.contains(&"b") && nodes.contains(&"x"));
    assert!(!nodes.contains(&"lone"));
    let edges = strings(&two["edges"]);
    for e in ["ab", "ab2", "bx", "xa", "bb"] {
        assert!(edges.contains(&e), "{e}: {two}");
    }
    assert!(
        !edges.contains(&"u"),
        "an unresolved edge is excluded: {two}"
    );
    assert_eq!(two["hops"]["a"], 0);
    // The same nodes a view answers, minus what it draws.
    s.open_view(1, &json!({"limit": 100}).to_string());
    let viewed = parse(&s.view_run(
        1,
        &json!({"op": "neighbourhood", "nodeId": "a", "hops": 3}).to_string(),
    ));
    for field in ["nodes", "edges", "hops"] {
        assert_eq!(viewed[field], two[field], "{field}");
    }
    assert!(viewed.get("visible").is_some());
}

#[test]
fn the_work_is_bounded_and_truncates_as_the_view_reads_do() {
    let s = store();
    let err = read(&s, json!({"op": "find", "query": "a", "maxSteps": 2}));
    assert_eq!(err["ok"], false);
    assert!(
        err["error"].as_str().unwrap().contains("work budget is 2"),
        "{err}"
    );
    let cut = json!({"op": "find", "query": "a", "maxSteps": 2, "overBudget": "answer"});
    let part = ok(read(&s, cut.clone()));
    assert_eq!(part["truncated"], true);
    assert_eq!(part, ok(read(&s, cut)));
    let whole = ok(read(
        &s,
        json!({"op": "find", "query": "a", "maxSteps": 1000, "overBudget": "answer"}),
    ));
    assert_eq!(whole["truncated"], false);
    let hood = ok(read(
        &s,
        json!({"op": "neighbourhood", "nodeId": "a", "hops": 3, "maxSteps": 1, "overBudget": "answer"}),
    ));
    assert_eq!(hood["truncated"], true);
    // A request that names no budget runs under the source's own, which it may not lift past the cap: the budget in the error is
    // the cap, not what was asked for.
    assert!(ok(read(&s, json!({"op": "find", "query": "a"})))
        .get("truncated")
        .is_none());
    let huge = ok(read(
        &s,
        json!({"op": "find", "query": "a", "maxSteps": u64::MAX, "overBudget": "answer"}),
    ));
    assert_eq!(huge["truncated"], false);
    assert!(
        arqlet_runtime::views::SOURCE_READ_STEPS < arqlet_runtime::views::SOURCE_READ_STEPS_MAX
    );
}

#[test]
fn a_read_names_the_revision_and_sees_the_writes() {
    let s = store();
    let q = json!({"op": "find", "query": "new"});
    assert_eq!(ok(read(&s, q.clone()))["total"], 0);
    let w = json!({"op": "patch", "patch": {"nodes": [{"id": "n1", "kind": "file", "label": "new one"}],
        "edges": [{"id": "e1", "kind": "calls", "source": "n1", "target": "a"}]}});
    ok(parse(&s.source_run(1, &w.to_string())));
    let after = ok(read(&s, q));
    assert_eq!(
        (after["total"].as_u64(), after["sourceRevision"].as_u64()),
        (Some(1), Some(2))
    );
    let hood = ok(read(&s, json!({"op": "neighbourhood", "nodeId": "n1"})));
    assert_eq!(hood["sourceRevision"], 2);
    assert!(strings(&hood["nodes"]).contains(&"a"));
    // A view that is behind keeps its drawing until it is asked; the source read does not catch it up.
    s.open_view(1, &json!({"limit": 100}).to_string());
    let w2 = json!({"op": "patch", "patch": {"nodes": [{"id": "n2", "kind": "file", "label": "newer"}]}});
    ok(parse(&s.source_run(1, &w2.to_string())));
    let seen = ok(read(&s, json!({"op": "details", "nodeId": "n2"})));
    assert_eq!(seen["sourceRevision"], 3);
    let view = parse(&s.view_run(1, &json!({"op": "details", "nodeId": "n2"}).to_string()));
    assert_eq!(view["sourceRevision"], 3);
    assert!(view["node"].get("shownAs").is_some());
}

#[test]
fn reads_run_together_and_answer_alike() {
    let s = store();
    let requests = [
        json!({"op": "find", "query": "a"}),
        json!({"op": "details", "nodeId": "b"}),
        json!({"op": "neighbourhood", "nodeId": "x", "hops": 2}),
    ];
    // The first read of each builds the structures (exclusively), the next ones are shared: the bytes are the same.
    let first: Vec<String> = requests
        .iter()
        .map(|r| s.source_read(1, &r.to_string()))
        .collect();
    let again: Vec<Vec<String>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    requests
                        .iter()
                        .map(|r| s.source_read(1, &r.to_string()))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for run in again {
        assert_eq!(run, first);
    }
}

#[test]
fn the_ops_are_protocol_requests_and_other_reads_stay_refused() {
    let s = store();
    for request in [
        json!({"op": "find", "query": "alpha"}),
        json!({"op": "details", "nodeId": "a"}),
        json!({"op": "neighbourhood", "nodeId": "a"}),
    ] {
        let answer = parse(
            &s.dispatch(&json!({"op": "sourceRead", "source": 1, "request": request}).to_string())
                .unwrap(),
        );
        assert_eq!(answer["ok"], true, "{answer}");
        assert_eq!(answer["sourceRevision"], 1);
    }
    for op in ["scene", "trace", "toggle"] {
        assert_eq!(read(&s, json!({"op": op}))["ok"], false, "{op}");
    }
    assert_eq!(
        parse(&s.source_read(9, r#"{"op":"find","query":"a"}"#))["unknown"],
        "source"
    );
}

#[test]
fn a_key_find_the_index_cannot_serve_runs_under_the_budget() {
    let s = store();
    // The key's values are loaded on demand (every element marked), so the property index does not apply: the find scans and
    // gets the source's budget. On a tiny graph the default budget is not reached, so the find completes without `maxSteps`.
    let loaded = json!({"op": "payload",
        "set": {"nodes": {"b": {"owner": "Bob"}}},
        "loaded": {"columns": [{"on": "nodes", "key": "owner"}], "rows": {"nodes": [], "edges": []}}});
    ok(parse(&s.source_run(1, &loaded.to_string())));
    let found = ok(read(
        &s,
        json!({"op": "find", "query": "bob", "key": "owner"}),
    ));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["matches"][0]["id"], "b");
    // The budget is what a scan of this graph is bounded by: a budget smaller than the graph refuses it, as for every read.
    let err = read(
        &s,
        json!({"op": "find", "query": "bob", "key": "owner", "maxSteps": 2}),
    );
    assert_eq!(err["ok"], false, "{err}");
    assert!(err["error"].as_str().unwrap().contains("work budget is 2"));
}

#[test]
fn a_lowered_budget_is_named_and_only_then() {
    let s = store();
    let capped = ok(read(
        &s,
        json!({"op": "find", "query": "a", "maxSteps": u64::MAX, "overBudget": "answer"}),
    ));
    assert_eq!(
        capped["maxStepsCapped"],
        json!(arqlet_runtime::views::SOURCE_READ_STEPS_MAX)
    );
    assert_eq!(capped["truncated"], false);
    let detail = ok(read(
        &s,
        json!({"op": "details", "nodeId": "a", "maxSteps": u64::MAX}),
    ));
    assert_eq!(
        detail["maxStepsCapped"],
        json!(arqlet_runtime::views::SOURCE_READ_STEPS_MAX)
    );
    // A budget within the cap is kept as asked, and nothing is named.
    let named = ok(read(
        &s,
        json!({"op": "find", "query": "a", "maxSteps": 1000, "overBudget": "answer"}),
    ));
    assert!(named.get("maxStepsCapped").is_none(), "{named}");
    assert!(ok(read(&s, json!({"op": "find", "query": "a"})))
        .get("maxStepsCapped")
        .is_none());
}
