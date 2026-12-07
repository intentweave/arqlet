//! #344 item 7 (provisional): the `index` operation builds property indexes ahead of the first query. The answers of a
//! session configured this way equal those of its twin that builds them lazily, byte for byte, step counts included.
#![cfg(feature = "query")]
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn nodes(n: usize) -> Vec<Value> {
    (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("l{i}")}))
        .collect()
}

fn content(range: std::ops::Range<usize>) -> Value {
    let map: serde_json::Map<String, Value> = range
        .map(|i| {
            (
                format!("n{i}"),
                json!({"loc": i % 100, "tag": format!("t{}", i % 50), "ratio": (i % 7) as f64 / 4.0}),
            )
        })
        .collect();
    json!(map)
}

fn session(n: usize) -> EngineSession {
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": {"nodes": nodes(n), "edges": []}, "limit": 1000, "scene": false})));
    ok(s.run_value(&json!({"op": "payload", "set": {"nodes": content(0..n)}})));
    s
}

const QUERIES: [&str; 7] = [
    "MATCH (m {loc: 7}) RETURN m.id",
    "MATCH (m) WHERE m.loc >= 98 RETURN m.id",
    "MATCH (m) WHERE m.tag STARTS WITH 't4' RETURN m.id",
    "MATCH (m) RETURN m.id ORDER BY m.loc DESC LIMIT 3",
    "MATCH (m) RETURN m.id ORDER BY m.ratio, m.id LIMIT 5",
    "MATCH (m) WHERE m.loc IN [1, 2] RETURN m.id",
    "MATCH (m) RETURN count(*)",
];

fn answers(s: &mut EngineSession) -> Vec<String> {
    QUERIES
        .iter()
        .flat_map(|q| {
            [
                json!({"op": "query", "query": q, "plan": true}),
                // A budget that stops the query: the error and the step count are the same too.
                json!({"op": "query", "query": q, "maxSteps": 20}),
                json!({"op": "query", "query": q, "maxSteps": 20, "overBudget": "answer"}),
            ]
        })
        .map(|r| s.run_value(&r).to_string())
        .collect()
}

#[test]
fn entries_are_validated_and_a_refused_request_changes_nothing() {
    let mut s = session(50);
    let refused = |s: &mut EngineSession, keys: Value, needle: &str| {
        let a = s.run_value(&json!({"op": "index", "keys": keys}));
        assert_eq!(a["ok"], false, "{a}");
        assert!(a["error"].as_str().unwrap().contains(needle), "{a}");
    };
    let a = s.run_value(&json!({"op": "index", "keys": "loc"}));
    assert!(a["error"].as_str().unwrap().contains("needs `keys`"), "{a}");
    refused(&mut s, json!([1]), "string or an object");
    refused(&mut s, json!([""]), "empty");
    refused(&mut s, json!(["loc", "loc"]), "twice");
    refused(&mut s, json!(["id"]), "model itself");
    refused(
        &mut s,
        json!([{"on": "edges", "key": "k"}]),
        "edge properties",
    );
    refused(
        &mut s,
        json!([{"on": "nodes", "key": "k", "x": 1}]),
        "unknown field",
    );
    refused(&mut s, json!([{"on": "nodes"}]), "`key` must be a string");
    refused(
        &mut s,
        json!(["loc", "nothere"]),
        "no node has the property nothere",
    );
    let many: Vec<String> = (0..65).map(|i| format!("k{i}")).collect();
    refused(&mut s, json!(many), "at most 64");
    // Nothing was taken over from the refused requests: the session is unconfigured and builds nothing.
    assert!(!s.query_index_kept());
    let a = ok(s.run_value(&json!({"op": "index", "keys": []})));
    assert_eq!(a["built"], json!([]));
    // A mixed column cannot be indexed.
    ok(s.run_value(
        &json!({"op": "payload", "set": {"nodes": {"n1": {"mixed": 1}, "n2": {"mixed": "x"}}}}),
    ));
    refused(&mut s, json!(["mixed"]), "not of one type");
    // Content loaded on demand has no index.
    let mut d = session(10);
    ok(d.run_value(
        &json!({"op": "payload", "loaded": {"columns": [{"on": "nodes", "key": "loc", "ids": ["n1"]}]}}),
    ));
    refused(&mut d, json!(["loc"]), "loads its content on demand");
    // The stateless dispatch has no session to keep them in.
    let a: Value = serde_json::from_str(&arqlet_runtime::dispatch(
        &json!({"op": "index", "keys": ["loc"]}).to_string(),
    ))
    .unwrap();
    assert_eq!(a["ok"], false);
    assert!(
        a["error"].as_str().unwrap().contains("resident session"),
        "{a}"
    );
}

#[test]
fn configured_indexes_are_built_in_order_before_the_first_query() {
    let mut s = session(300);
    let a = ok(s.run_value(
        &json!({"op": "index", "keys": ["tag", {"on": "nodes", "key": "loc"}, "ratio"]}),
    ));
    assert_eq!(a["keys"], json!(["tag", "loc", "ratio"]));
    assert_eq!(a["built"], json!(["tag", "loc", "ratio"]));
    assert!(s.query_index_kept());
    let builds = s.query_index_stats().builds;
    assert_eq!(builds, 1);
    ok(s.run_value(&json!({"op": "query", "query": "MATCH (m {loc: 7}) RETURN m.id"})));
    assert_eq!(s.query_index_stats().builds, builds);
    s.verify_query_index().unwrap();
}

#[test]
fn answers_with_configured_indexes_equal_the_lazy_ones_byte_for_byte() {
    let n = 400;
    let mut lazy = session(n);
    let mut configured = session(n);
    ok(configured.run_value(&json!({"op": "index", "keys": ["loc", "tag", "ratio"]})));
    let steps = |s: &mut EngineSession| -> Vec<u64> {
        QUERIES
            .iter()
            .map(|q| {
                ok(s.run_value(&json!({"op": "query", "query": q, "plan": true})))["steps"]
                    .as_u64()
                    .unwrap()
            })
            .collect()
    };
    let check = |lazy: &mut EngineSession, configured: &mut EngineSession, what: &str| {
        assert_eq!(answers(lazy), answers(configured), "{what}");
        assert_eq!(steps(lazy), steps(configured), "{what}");
        for op in [
            json!({"op": "content"}),
            json!({"op": "changesSince", "sequence": 0}),
            json!({"op": "digest"}),
        ] {
            assert_eq!(
                lazy.run_value(&op).to_string(),
                configured.run_value(&op).to_string(),
                "{what}: {op}"
            );
        }
        configured.verify_query_index().unwrap();
        lazy.verify_query_index().unwrap();
    };
    check(&mut lazy, &mut configured, "initial");
    let changes = [
        json!({"op": "patch", "patch": {"nodes": [{"id": "z1", "kind": "fn", "label": "z"}], "edges": []}}),
        json!({"op": "payload", "set": {"nodes": {"z1": {"loc": 7, "tag": "t4", "ratio": 0.5}, "n3": {"loc": 99}}}}),
        json!({"op": "patch", "patch": {"removeNodes": ["n5", "n6"]}}),
        json!({"op": "payload", "unset": {"nodes": {"n7": ["loc"]}}}),
        json!({"op": "payload", "set": {"nodes": {"n8": {"loc": "text"}}}}),
        json!({"op": "toggle", "nodeIds": ["n9"]}),
        json!({"op": "import", "graph": {"nodes": nodes(n), "edges": []}, "limit": 1000, "scene": false}),
        json!({"op": "payload", "set": {"nodes": content(0..n)}}),
    ];
    for (i, change) in changes.iter().enumerate() {
        let a = lazy.run_value(change);
        let b = configured.run_value(change);
        assert_eq!(a.to_string(), b.to_string(), "change {i}: {change}");
        check(&mut lazy, &mut configured, &format!("after change {i}"));
    }
    ok(configured.run_value(&json!({"op": "query", "query": "MATCH (m {loc: 7}) RETURN m.id"})));
    assert!(configured.query_index_kept());
}

#[test]
fn a_configuration_survives_an_import_and_applies_when_the_content_arrives() {
    let mut s = EngineSession::new();
    // Before any view: the shape is checked, nothing can be built.
    let a = ok(s.run_value(&json!({"op": "index", "keys": ["loc"]})));
    assert_eq!(a["built"], json!([]));
    ok(s.run_value(&json!({"op": "import", "graph": {"nodes": nodes(20), "edges": []}, "limit": 100, "scene": false})));
    ok(s.run_value(&json!({"op": "payload", "set": {"nodes": content(0..20)}})));
    // A payload alone builds nothing; `index` again does, from the setting kept.
    let a = ok(s.run_value(&json!({"op": "index", "keys": ["loc"]})));
    assert_eq!(a["built"], json!(["loc"]));
    let builds = s.query_index_stats().builds;
    ok(s.run_value(&json!({"op": "query", "query": "MATCH (m {loc: 3}) RETURN m.id"})));
    assert_eq!(s.query_index_stats().builds, builds);
    s.verify_query_index().unwrap();
}

fn tree_graph() -> Value {
    let mut nodes: Vec<Value> = (0..4)
        .map(|c| json!({"id": format!("c{c}"), "kind": "dir", "label": format!("c{c}")}))
        .collect();
    for i in 0..60 {
        nodes.push(json!({"id": format!("n{i}"), "kind": "fn", "label": format!("l{i}"), "parentId": format!("c{}", i % 4)}));
    }
    let edges: Vec<Value> = (0..59)
        .map(|i| json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{i}"), "target": format!("n{}", i + 1)}))
        .collect();
    json!({"nodes": nodes, "edges": edges})
}

fn tree_session(configured: bool, limit: u64, options: Option<Value>) -> EngineSession {
    let mut s = EngineSession::new();
    let mut r = json!({"op": "import", "graph": tree_graph(), "limit": limit, "scene": false});
    if let Some(o) = options {
        r["options"] = o;
    }
    ok(s.run_value(&r));
    ok(s.run_value(&json!({"op": "payload", "set": {"nodes": content(0..60)}})));
    if configured {
        ok(s.run_value(&json!({"op": "index", "keys": ["loc", "tag"]})));
    }
    s
}

fn tree_queries(s: &mut EngineSession) -> Vec<String> {
    [
        "MATCH (m {loc: 7}) RETURN m.id",
        "MATCH (m) WHERE m.loc >= 28 RETURN m.id ORDER BY m.id",
        "MATCH (m) RETURN m.id ORDER BY m.loc DESC, m.id LIMIT 4",
        "MATCH (m) WHERE m.tag STARTS WITH 't1' RETURN count(*)",
    ]
    .iter()
    .flat_map(|q| {
        [
            json!({"op": "query", "query": q, "plan": true}),
            json!({"op": "query", "query": q, "maxSteps": 15}),
        ]
    })
    .map(|r| s.run_value(&r).to_string())
    .collect()
}

/// A configured session and a lazy one take the same requests; every answer (apart from the memory figures, which are what
/// differs) and every query after each request are equal.
fn twin_run(limit: u64, options: Option<Value>, requests: Vec<Value>) {
    let mut lazy = tree_session(false, limit, options.clone());
    let mut conf = tree_session(true, limit, options);
    assert_eq!(tree_queries(&mut lazy), tree_queries(&mut conf));
    for (i, r) in requests.iter().enumerate() {
        let (a, b) = (lazy.run_value(r), conf.run_value(r));
        assert_eq!(a["ok"], true, "{r}: {a}");
        if matches!(r["op"].as_str(), Some("release" | "memory")) {
            assert_eq!(a["ok"], b["ok"]);
        } else {
            assert_eq!(a.to_string(), b.to_string(), "request {i}: {r}");
        }
        assert_eq!(
            tree_queries(&mut lazy),
            tree_queries(&mut conf),
            "after {i}: {r}"
        );
        conf.verify_query_index().unwrap();
        for op in [
            json!({"op": "content"}),
            json!({"op": "changesSince", "sequence": 0}),
        ] {
            assert_eq!(
                lazy.run_value(&op).to_string(),
                conf.run_value(&op).to_string()
            );
        }
    }
}

fn interactions() -> Vec<Value> {
    vec![
        json!({"op": "toggle", "nodeId": "c1"}),
        json!({"op": "reveal", "nodeIds": ["n9"]}),
        json!({"op": "direction", "direction": "tb"}),
        json!({"op": "patch", "patch": {"nodes": [{"id": "z", "kind": "fn", "label": "z", "parentId": "c0"}], "edges": []}, "scene": false}),
        json!({"op": "change", "scene": false, "patch": {"changeNodes": [{"id": "z", "label": "zz"}]},
            "payload": {"set": {"nodes": {"z": {"loc": 3, "tag": "t3"}}}}}),
        json!({"op": "queryWrite", "query": "MATCH (n {id: 'n4'}) SET n.loc = 50", "apply": true, "scene": false}),
        json!({"op": "release", "parts": ["kept", "columns"]}),
        json!({"op": "release", "parts": ["content"], "keys": ["tag"]}),
        json!({"op": "payload", "set": {"nodes": {"n2": {"tag": "t2"}}}}),
    ]
}

#[test]
fn interactions_answer_alike_with_and_without_the_configuration() {
    twin_run(1000, None, interactions());
    // A bounded import: the query reads the selection the engine kept.
    twin_run(30, None, interactions());
    // A communities view.
    twin_run(1000, Some(json!({"communities": 4})), interactions());
}

#[test]
fn diff_and_load_and_a_deferred_layout_answer_alike() {
    let mut next = tree_graph();
    next["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "y", "kind": "fn", "label": "y", "parentId": "c2"}));
    let mut lazy = tree_session(false, 1000, None);
    let snapshot = ok(lazy.run_value(&json!({"op": "export"})))["snapshot"].clone();
    let saved = ok(lazy.run_value(&json!({"op": "content"})));
    twin_run(
        1000,
        None,
        vec![
            json!({"op": "diff", "graph": next, "apply": true, "scene": false}),
            json!({"op": "load", "snapshot": snapshot, "content": saved, "scene": false}),
            json!({"op": "layoutMode", "mode": "onDemand"}),
            json!({"op": "patch", "patch": {"nodes": [{"id": "w", "kind": "fn", "label": "w"}], "edges": []}, "scene": false}),
            json!({"op": "query", "query": "MATCH (m {loc: 7}) RETURN m.id"}),
            json!({"op": "layout"}),
        ],
    );
}

#[test]
fn the_configuration_costs_no_build_before_a_query() {
    let mut s = tree_session(true, 1000, None);
    assert_eq!(s.query_index_stats().builds, 1);
    let kept = ok(s.run_value(&json!({"op": "index"})));
    assert_eq!(kept["kept"], json!(["loc", "tag"]));
    // A patch carries the store over; toggles and refinements drop it but build nothing.
    ok(s.run_value(&json!({"op": "patch", "patch": {"nodes": [{"id": "z", "kind": "fn", "label": "z"}], "edges": []}, "scene": false})));
    for r in [
        json!({"op": "toggle", "nodeId": "c1"}),
        json!({"op": "reveal", "nodeIds": ["n9"]}),
        json!({"op": "direction", "direction": "tb"}),
        json!({"op": "release", "parts": ["kept"]}),
    ] {
        ok(s.run_value(&r));
        assert!(!s.query_index_kept(), "{r}");
        assert_eq!(s.query_index_stats().builds, 1, "{r}");
    }
    // Content that arrives or goes does not build either; the first query builds the store and the configured indexes.
    ok(s.run_value(&json!({"op": "release", "parts": ["content"]})));
    assert_eq!(s.query_index_stats().builds, 1);
    ok(s.run_value(&json!({"op": "payload", "set": {"nodes": content(0..60)}})));
    assert_eq!(s.query_index_stats().builds, 1);
    ok(s.run_value(&json!({"op": "query", "query": "MATCH (m {loc: 7}) RETURN m.id"})));
    assert_eq!(s.query_index_stats().builds, 2);
    let kept = ok(s.run_value(&json!({"op": "index"})));
    assert_eq!(kept["kept"], json!(["loc", "tag"]));
    // An import builds nothing before content exists.
    ok(s.run_value(&json!({"op": "import", "graph": tree_graph(), "limit": 1000, "scene": false})));
    assert!(!s.query_index_kept());
    // `[]` frees the indexes.
    ok(s.run_value(&json!({"op": "payload", "set": {"nodes": content(0..60)}})));
    ok(s.run_value(&json!({"op": "index", "keys": ["loc"]})));
    let before = s.heap_estimate();
    ok(s.run_value(&json!({"op": "index", "keys": []})));
    assert!(s.heap_estimate() < before);
    assert_eq!(ok(s.run_value(&json!({"op": "index"})))["kept"], json!([]));
}

#[test]
fn odd_entries_are_refused() {
    let mut s = tree_session(false, 1000, None);
    let mut refuse = |keys: Value, needle: &str| {
        let a = s.run_value(&json!({"op": "index", "keys": keys}));
        assert_eq!(a["ok"], false, "{a}");
        assert!(a["error"].as_str().unwrap().contains(needle), "{a}");
    };
    refuse(json!([{"on": 5, "key": "loc"}]), "`on` must be");
    refuse(json!([{"on": "other", "key": "loc"}]), "`on` must be");
    refuse(json!(["k".repeat(300)]), "longer than");
    // A key only edges have.
    refuse(json!(["cost"]), "no node has the property cost");
}

#[test]
fn an_edge_only_key_is_refused_and_a_source_with_views_answers_alike() {
    let mut s = tree_session(false, 1000, None);
    ok(s.run_value(&json!({"op": "payload", "set": {"edges": {"e1": {"cost": 3}}}})));
    let a = s.run_value(&json!({"op": "index", "keys": ["cost"]}));
    assert_eq!(a["ok"], false, "{a}");
    // A source configured with the index, and a view on it.
    use arqlet_runtime::shared_views::SharedViewStore;
    let parse = |t: String| -> Value { serde_json::from_str(&t).unwrap() };
    let mut answers = vec![];
    for configured in [false, true] {
        let store = SharedViewStore::default();
        let src = parse(store.open_source(&json!({"graph": tree_graph()}).to_string()));
        let source = src["source"].as_u64().unwrap();
        ok(parse(store.source_run(
            source,
            &json!({"op": "payload", "set": {"nodes": content(0..60)}}).to_string(),
        )));
        if configured {
            // A source takes no `index` (only writes and lenses): its views build and share the indexes lazily.
            let r = parse(
                store.source_run(source, &json!({"op": "index", "keys": ["loc"]}).to_string()),
            );
            assert_eq!(r["ok"], false, "{r}");
        }
        let view = parse(store.open_view(source, &json!({"limit": 1000}).to_string()))["view"]
            .as_u64()
            .unwrap();
        let q = json!({"op": "query", "query": "MATCH (m) RETURN m.id ORDER BY m.loc DESC, m.id LIMIT 3", "plan": true});
        answers.push(store.view_run(view, &q.to_string()));
        // A view refuses the operation: it belongs to the source.
        let r = parse(store.view_run(view, &json!({"op": "index", "keys": ["loc"]}).to_string()));
        assert_eq!(r["ok"], false, "{r}");
    }
    assert_eq!(answers[0], answers[1]);
}

#[test]
fn the_work_limit_refuses_without_change_and_a_pending_build_is_skipped_past_it() {
    use arqlet_runtime::query::{index_work, MAX_INDEX_WORK};
    assert_eq!(index_work(1_000_000, 20), MAX_INDEX_WORK);
    assert_eq!(index_work(usize::MAX, 2), usize::MAX);
    let mut s = tree_session(false, 1000, None);
    // 64 nodes (4 containers, 60 leaves); two keys are 128 units of work.
    s.set_index_cap_for_tests(130);
    ok(s.run_value(&json!({"op": "index", "keys": ["loc", "tag"]})));
    let a = s.run_value(&json!({"op": "index", "keys": ["loc", "tag", "ratio"]}));
    assert_eq!(a["ok"], false, "{a}");
    assert!(
        a["error"].as_str().unwrap().contains("above the limit"),
        "{a}"
    );
    // Refused: the setting and the built indexes are as they were. (A list over the limit is refused also when it is the one
    // already built.)
    let r = ok(s.run_value(&json!({"op": "index"})));
    assert_eq!(
        (r["keys"].clone(), r["kept"].clone()),
        (json!(["loc", "tag"]), json!(["loc", "tag"]))
    );
    // The graph grows past the limit: the pending build after a dropped store is skipped, the lazy path answers alike.
    ok(s.run_value(&json!({"op": "patch", "scene": false, "patch": {"nodes": [{"id": "g1", "kind": "fn", "label": "g1"}, {"id": "g2", "kind": "fn", "label": "g2"}], "edges": []}})));
    ok(s.run_value(&json!({"op": "toggle", "nodeId": "c1"})));
    let mut lazy = tree_session(false, 1000, None);
    ok(lazy.run_value(&json!({"op": "patch", "scene": false, "patch": {"nodes": [{"id": "g1", "kind": "fn", "label": "g1"}, {"id": "g2", "kind": "fn", "label": "g2"}], "edges": []}})));
    ok(lazy.run_value(&json!({"op": "toggle", "nodeId": "c1"})));
    assert_eq!(tree_queries(&mut s), tree_queries(&mut lazy));
    // Only the keys the queries read were made (both here); with the limit passed, `tag` alone is not made ahead.
    let mut s2 = tree_session(false, 1000, None);
    s2.set_index_cap_for_tests(130);
    ok(s2.run_value(&json!({"op": "index", "keys": ["loc", "tag"]})));
    ok(s2.run_value(&json!({"op": "patch", "scene": false, "patch": {"nodes": [{"id": "g1", "kind": "fn", "label": "g1"}, {"id": "g2", "kind": "fn", "label": "g2"}], "edges": []}})));
    ok(s2.run_value(&json!({"op": "toggle", "nodeId": "c1"})));
    ok(s2.run_value(&json!({"op": "query", "query": "MATCH (m {loc: 7}) RETURN m.id"})));
    assert_eq!(
        ok(s2.run_value(&json!({"op": "index"})))["kept"],
        json!(["loc"])
    );
}

#[test]
fn a_patch_while_the_build_is_pending_then_a_query_matches_the_lazy_twin() {
    let patch = json!({"op": "patch", "scene": false, "patch": {"nodes": [{"id": "z", "kind": "fn", "label": "z", "parentId": "c0"}],
        "edges": [{"id": "ze", "kind": "calls", "source": "z", "target": "n1"}], "removeNodes": ["n5"]}});
    let mut lazy = tree_session(false, 1000, None);
    let mut conf = tree_session(true, 1000, None);
    for s in [&mut lazy, &mut conf] {
        ok(s.run_value(&json!({"op": "toggle", "nodeId": "c2"})));
    }
    // The toggle dropped the store: the build is pending. A patch and a payload come before the first query.
    for s in [&mut lazy, &mut conf] {
        ok(s.run_value(&patch));
        ok(s.run_value(
            &json!({"op": "payload", "set": {"nodes": {"z": {"loc": 9, "tag": "t9"}}}}),
        ));
    }
    assert_eq!(tree_queries(&mut lazy), tree_queries(&mut conf));
    conf.verify_query_index().unwrap();
    assert_eq!(
        ok(conf.run_value(&json!({"op": "index"})))["kept"],
        json!(["loc", "tag"])
    );
}

/// Measurement (ignored by default): the first query after import and payload, with the property indexes made by it
/// (lazy) or by `index` before it. `IC_SIZES=100000 IC_RUNS=7 cargo test --release -p arqlet-runtime --features query
/// --test all index_config_bench -- --ignored --nocapture`. Synthetic graph: n leaf nodes in 20 containers, 2 edges per
/// node (fixed arithmetic), properties `loc` (int), `tag` (string), `ratio` (float) on every node.
#[test]
#[ignore]
fn index_config_bench() {
    use std::time::Instant;
    let sizes: Vec<usize> = std::env::var("IC_SIZES")
        .unwrap_or_else(|_| "100000".into())
        .split(',')
        .filter_map(|s| s.parse().ok())
        .collect();
    let runs: usize = std::env::var("IC_RUNS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(7);
    let query = "MATCH (m) RETURN m.id ORDER BY m.loc DESC LIMIT 3";
    let p50 = |mut v: Vec<f64>| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v[v.len() / 2]
    };
    for n in sizes {
        let mut graph_nodes: Vec<Value> = (0..20)
            .map(|k| json!({"id": format!("c{k}"), "kind": "module", "label": format!("c{k}")}))
            .collect();
        for i in 0..n {
            graph_nodes.push(
                json!({"id": format!("n{i}"), "kind": "fn", "label": format!("l{i}"),
                "parentId": format!("c{}", i % 20)}),
            );
        }
        let edges: Vec<Value> = (0..n * 2)
            .map(|e| {
                let a = (e as u64).wrapping_mul(2654435761) as usize % n;
                let b = (e as u64).wrapping_mul(40503).wrapping_add(17) as usize % n;
                json!({"id": format!("e{e}"), "kind": "calls", "source": format!("n{a}"), "target": format!("n{b}")})
            })
            .collect();
        let graph = json!({"nodes": graph_nodes, "edges": edges});
        let props = content(0..n);
        let (mut lazy_first, mut conf_index, mut conf_first) = (vec![], vec![], vec![]);
        // Per interaction after the first query: [toggle, query after it, patch, query after it] for lazy and configured.
        let mut inter: [Vec<Vec<f64>>; 2] = [vec![vec![]; 4], vec![vec![]; 4]];
        let mut same = true;
        for _ in 0..runs {
            let mut results = vec![];
            for configured in [false, true] {
                let mut s = EngineSession::new();
                ok(s.run_value(
                    &json!({"op": "import", "graph": graph, "limit": 1000, "scene": false,
                    "options": {"levelOfDetail": {"depth": 0}}}),
                ));
                ok(s.run_value(&json!({"op": "payload", "set": {"nodes": props}})));
                if configured {
                    let t = Instant::now();
                    ok(s.run_value(&json!({"op": "index", "keys": ["loc"]})));
                    conf_index.push(t.elapsed().as_secs_f64() * 1e3);
                }
                let t = Instant::now();
                let a = s.run_value(&json!({"op": "query", "query": query, "plan": true}));
                let ms = t.elapsed().as_secs_f64() * 1e3;
                results.push(a.to_string());
                let mut step = |r: Value, slot: usize| {
                    let t = Instant::now();
                    let a = s.run_value(&r);
                    inter[configured as usize][slot].push(t.elapsed().as_secs_f64() * 1e3);
                    a
                };
                let q = json!({"op": "query", "query": query, "plan": true});
                step(json!({"op": "toggle", "nodeId": "c0", "scene": false}), 0);
                let a1 = step(q.clone(), 1);
                step(
                    json!({"op": "patch", "scene": false, "patch": {"nodes": [{"id": "zz", "kind": "fn", "label": "zz", "parentId": "c1"}], "edges": []}}),
                    2,
                );
                let a2 = step(q, 3);
                results.push(format!("{a1}{a2}"));
                if configured {
                    conf_first.push(ms)
                } else {
                    lazy_first.push(ms)
                }
            }
            same &= results[0] == results[2] && results[1] == results[3];
        }
        println!(
            "n={n} runs={runs} first query lazy p50 {:.1} ms | configured: index op p50 {:.1} ms, first query p50 {:.1} ms | answers identical: {same}",
            p50(lazy_first),
            p50(conf_index),
            p50(conf_first)
        );
        for (name, v) in ["lazy", "configured"].iter().zip(inter) {
            let m: Vec<String> = v.into_iter().map(|x| format!("{:.1}", p50(x))).collect();
            println!(
                "n={n} per interaction p50 ms ({name}): toggle {}, query after {}, patch {}, query after {}",
                m[0], m[1], m[2], m[3]
            );
        }
        assert!(same);
    }
}
