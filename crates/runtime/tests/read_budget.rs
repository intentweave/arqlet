//! #353: the work budget (`maxSteps`, `overBudget`) and the cancel flag of `neighbourhood`, `details` and `find`. The budget is
//! counted in deterministic steps, so a given budget gives the same answer from the structures a session keeps, from the
//! whole-graph functions, from a fresh session and from a shared read; without a budget the answer has no new field.
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::guard::{self, CancelFlag};
use arqlet_runtime::shared_sessions::SharedSessionStore;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;

/// A hub `h` with 40 leaves, each leaf with 3 children of its own; a directory `d` holding 60 files; 3000 more nodes `m<i>`
/// labelled `many` (for the scans that must cross a cancel check).
fn graph(many: usize) -> Value {
    let mut nodes = vec![
        json!({"id": "h", "kind": "n", "label": "hub"}),
        json!({"id": "d", "kind": "dir", "label": "dir"}),
    ];
    let mut edges = Vec::new();
    for i in 0..40 {
        nodes.push(json!({"id": format!("l{i}"), "kind": "n", "label": format!("leaf {i}")}));
        edges.push(json!({"id": format!("hl{i}"), "kind": "calls", "source": "h", "target": format!("l{i}")}));
        for j in 0..3 {
            nodes.push(
                json!({"id": format!("c{i}_{j}"), "kind": "n", "label": format!("child {i} {j}")}),
            );
            edges.push(json!({"id": format!("lc{i}_{j}"), "kind": "calls", "source": format!("l{i}"), "target": format!("c{i}_{j}")}));
        }
    }
    for i in 0..60 {
        nodes.push(json!({"id": format!("f{i}"), "kind": "file", "label": format!("file {i}"), "parentId": "d"}));
    }
    for i in 0..many {
        nodes.push(json!({"id": format!("m{i}"), "kind": "n", "label": "many"}));
        if i > 0 {
            edges.push(json!({"id": format!("me{i}"), "kind": "calls", "source": format!("m{}", i - 1), "target": format!("m{i}")}));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

fn session(many: usize) -> EngineSession {
    let mut s = EngineSession::new();
    let a =
        s.run_value(&json!({"op": "import", "graph": graph(many), "limit": 10000, "scene": false}));
    assert_eq!(a["ok"], true, "{a}");
    s
}

fn ask(op: Value, extra: Value) -> Value {
    let mut v = op;
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

/// The same read from the session's kept structures (twice: the first may build them), from the whole-graph functions and from
/// a shared read of a store; all must be one text. Returns it.
fn same_everywhere(s: &mut EngineSession, v: &Value) -> Value {
    let first = s.run_value(v);
    let kept = s.run_value(v);
    assert_eq!(first, kept);
    assert_eq!(
        s.read_whole_graph(v),
        kept,
        "kept and whole-graph paths differ for {v}"
    );
    let store = SharedSessionStore::default();
    let id = store.open();
    store.run(
        id,
        &json!({"op": "import", "graph": graph(3000), "limit": 10000, "scene": false}).to_string(),
    );
    store.run(id, &v.to_string());
    let shared: Value = serde_json::from_str(&store.run(id, &v.to_string())).unwrap();
    assert_eq!(shared, kept, "shared read differs for {v}");
    kept
}

#[test]
fn neighbourhood_stops_at_the_level_that_does_not_fit() {
    let mut s = session(3000);
    let base = json!({"op": "neighbourhood", "nodeId": "h", "hops": 3});
    let full = s.run_value(&base);
    assert_eq!(full["ok"], true);
    assert!(full.get("truncated").is_none(), "no budget, no new field");
    // Level 0 costs the hub's 40 edge ends, level 1 the 40 leaves' 160 (one in, three out each, all `both`).
    let cut = same_everywhere(
        &mut s,
        &ask(
            base.clone(),
            json!({"maxSteps": 100, "overBudget": "answer"}),
        ),
    );
    assert_eq!(cut["truncated"], true, "{cut}");
    assert_eq!(cut["nodes"].as_array().unwrap().len(), 41);
    assert_eq!(cut["hops"]["l0"], 1);
    let refused = s.run_value(&ask(base.clone(), json!({"maxSteps": 100})));
    assert_eq!(refused["ok"], false);
    assert_eq!(
        refused["error"],
        "Neighbourhood stopped after 200 steps (the work budget is 100)"
    );
    // Enough budget: the whole answer, and `truncated: false` only when the answer form was asked for.
    let fits = same_everywhere(
        &mut s,
        &ask(
            base.clone(),
            json!({"maxSteps": 1_000_000, "overBudget": "answer"}),
        ),
    );
    assert_eq!(fits["truncated"], false);
    let mut plain = fits.clone();
    plain.as_object_mut().unwrap().remove("truncated");
    assert_eq!(plain, full);
    let roomy = s.run_value(&ask(base.clone(), json!({"maxSteps": 1_000_000})));
    assert_eq!(roomy, full, "a budget that is not reached changes nothing");
    // Deterministic: a fresh session gives the same cut.
    let again =
        session(3000).run_value(&ask(base, json!({"maxSteps": 100, "overBudget": "answer"})));
    assert_eq!(again, cut);
}

#[test]
fn a_budget_of_neighbourhood_is_checked_for_its_form() {
    let mut s = session(0);
    for bad in [
        json!({"maxSteps": "many"}),
        json!({"maxSteps": -1}),
        json!({"overBudget": "sometimes"}),
    ] {
        let a = s.run_value(&ask(json!({"op": "neighbourhood", "nodeId": "h"}), bad));
        assert_eq!(a["ok"], false, "{a}");
    }
}

#[test]
fn find_counts_the_nodes_it_looks_at() {
    let mut s = session(3000);
    let base = json!({"op": "find", "query": "leaf", "limit": 1000});
    let full = s.run_value(&base);
    assert_eq!(full["total"], 40);
    assert!(full.get("truncated").is_none());
    // Nodes are looked at in the graph's order: `h`, `d`, then `l0`, `c0_0`, … (four per leaf); 14 steps cover 3 leaves.
    let cut = same_everywhere(
        &mut s,
        &ask(
            base.clone(),
            json!({"maxSteps": 14, "overBudget": "answer"}),
        ),
    );
    assert_eq!(cut["truncated"], true, "{cut}");
    assert_eq!(cut["total"], 3, "{cut}");
    let refused = s.run_value(&ask(base.clone(), json!({"maxSteps": 14})));
    assert_eq!(
        refused["error"],
        "Find stopped after 15 steps (the work budget is 14)"
    );
    let roomy = s.run_value(&ask(base, json!({"maxSteps": 100_000})));
    assert_eq!(roomy, full);
}

#[test]
fn find_by_key_gives_the_same_cut_with_and_without_a_property_index() {
    let mut s = session(0);
    let set: serde_json::Map<String, Value> = (0..40)
        .map(|i| {
            (
                format!("l{i}"),
                json!({"team": format!("t{}", (i * 7) % 5)}),
            )
        })
        .collect();
    let a = s.run_value(&json!({"op": "payload", "set": {"nodes": set}}));
    assert_eq!(a["ok"], true, "{a}");
    let base = json!({"op": "find", "query": "t1", "key": "team", "limit": 1000});
    // Without a budget the property index is built and kept; the budgeted answer must not depend on it.
    let indexed = s.run_value(&base);
    assert_eq!(indexed["ok"], true, "{indexed}");
    let ask_cut = ask(
        base.clone(),
        json!({"maxSteps": 30, "overBudget": "answer"}),
    );
    let warm = s.run_value(&ask_cut);
    let mut fresh = session(0);
    fresh.run_value(&json!({"op": "payload", "set": {"nodes": set}}));
    let cold = fresh.run_value(&ask_cut);
    assert_eq!(warm, cold);
    assert_eq!(warm["truncated"], true);
    assert!(warm["total"].as_u64() < indexed["total"].as_u64());
}

#[test]
fn details_counts_the_nodes_below_a_node() {
    let mut s = session(0);
    let base = json!({"op": "details", "nodeId": "d"});
    let full = s.run_value(&base);
    assert_eq!(full["node"]["descendants"], 60);
    assert!(full.get("truncated").is_none());
    let cut = same_everywhere(
        &mut s,
        &ask(
            base.clone(),
            json!({"maxSteps": 10, "overBudget": "answer"}),
        ),
    );
    assert_eq!(cut["node"]["descendants"], 10, "{cut}");
    assert_eq!(cut["truncated"], true);
    // The rest of the answer is the full one's.
    assert_eq!(cut["node"]["children"], full["node"]["children"]);
    let refused = s.run_value(&ask(base.clone(), json!({"maxSteps": 10})));
    assert_eq!(
        refused["error"],
        "Details stopped after 11 steps (the work budget is 10)"
    );
    assert_eq!(s.run_value(&ask(base, json!({"maxSteps": 60}))), full);
}

#[test]
fn details_of_a_line_counts_the_edges_it_is_checked_for() {
    let mut s = session(0);
    // Collapse the hub's neighbours' parent? The hub's edges are drawn as themselves: ask for one.
    let base = json!({"op": "details", "edgeId": "hl0"});
    let full = s.run_value(&base);
    assert_eq!(full["ok"], true, "{full}");
    let cut = same_everywhere(
        &mut s,
        &ask(base, json!({"maxSteps": 0, "overBudget": "answer"})),
    );
    assert_eq!(cut["truncated"], true, "{cut}");
    assert_eq!(cut["route"]["edgeCount"], 0, "{cut}");
}

#[test]
fn a_cancelled_read_answers_cancelled_and_changes_nothing() {
    let mut s = session(3000);
    let reads = [
        json!({"op": "neighbourhood", "nodeId": "m0", "hops": 1000}),
        json!({"op": "find", "query": "many", "limit": 5}),
        json!({"op": "find", "query": "zzz"}),
    ];
    let before: Vec<Value> = reads.iter().map(|r| s.run_value(r)).collect();
    let scene = s.run_value(&json!({"op": "digest"}));
    for r in &reads {
        let flag: CancelFlag = Default::default();
        flag.store(true, Ordering::Relaxed);
        // Inside the scope the read notices the flag between its steps and fails; the host's wrapper says so.
        let direct = guard::scope(Some(flag.clone()), || s.run_value(r));
        assert_eq!(direct["ok"], false, "{direct}");
        assert_eq!(direct["error"], "cancelled", "{direct}");
        let wrapped = guard::run_cancellable(Some(flag), || s.run(&r.to_string()));
        assert_eq!(wrapped, guard::cancelled_answer().to_string());
    }
    let after: Vec<Value> = reads.iter().map(|r| s.run_value(r)).collect();
    assert_eq!(before, after);
    assert_eq!(s.run_value(&json!({"op": "digest"})), scene);
}

#[test]
fn a_cancelled_details_scan_stops_between_steps() {
    // 3000 nodes below one directory: the walk crosses the check every 1024 steps.
    let mut s = EngineSession::new();
    let mut g = graph(0);
    for i in 0..3000 {
        g["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": format!("g{i}"), "kind": "file", "label": "g", "parentId": "d"}));
    }
    s.run_value(&json!({"op": "import", "graph": g, "limit": 10000, "scene": false}));
    let ask = json!({"op": "details", "nodeId": "d"});
    let before = s.run_value(&ask);
    assert_eq!(before["node"]["descendants"], 3060);
    let flag: CancelFlag = Default::default();
    flag.store(true, Ordering::Relaxed);
    let cancelled = guard::scope(Some(flag), || s.run_value(&ask));
    assert_eq!(cancelled["error"], "cancelled", "{cancelled}");
    assert_eq!(s.run_value(&ask), before);
}

#[test]
fn the_budget_goes_through_a_shared_session_store_as_it_does_alone() {
    let store = SharedSessionStore::default();
    let id = store.open();
    store.run(
        id,
        &json!({"op": "import", "graph": graph(0), "limit": 1000, "scene": false}).to_string(),
    );
    let ask =
        r#"{"op":"neighbourhood","nodeId":"h","hops":3,"maxSteps":100,"overBudget":"answer"}"#;
    let mut alone = session(0);
    let expected = alone.run(ask);
    for _ in 0..3 {
        assert_eq!(store.run(id, ask), expected);
    }
}

/// #364: a snapshot that was never validated may hold a `parentId` cycle; the reads must end on it (they used to loop in
/// `ViewMap::owner`).
#[test]
fn a_loaded_parent_cycle_does_not_make_the_reads_loop() {
    let mut s = EngineSession::new();
    let g = json!({"nodes": [
        {"id": "a", "kind": "n", "label": "alpha"},
        {"id": "b", "kind": "n", "label": "beta", "parentId": "a"},
        {"id": "c", "kind": "n", "label": "gamma", "parentId": "b"},
    ], "edges": [{"id": "ab", "kind": "calls", "source": "a", "target": "c"}]});
    s.run_value(&json!({"op": "import", "graph": g, "limit": 100, "scene": false}));
    let mut snapshot = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
    // a's parent becomes c: a -> c -> b -> a.
    for part in ["graph", "sourceGraph"] {
        if let Some(nodes) = snapshot[part]["nodes"].as_array_mut() {
            nodes[0]["parentId"] = json!("c");
        }
    }
    let loaded = s.run_value(&json!({"op": "load", "snapshot": snapshot, "scene": false}));
    assert_eq!(loaded["ok"], true, "{loaded}");
    for read in [
        json!({"op": "find", "query": "a"}),
        json!({"op": "details", "nodeId": "b"}),
        json!({"op": "neighbourhood", "nodeId": "a", "hops": 2}),
        json!({"op": "trace", "from": "a", "to": "c"}),
    ] {
        // Only that it ends (with an answer or an error), and the same way on the second ask.
        let first = s.run_value(&read);
        assert_eq!(first, s.run_value(&read), "{read}");
        if read["op"] != "trace" {
            assert_eq!(first, s.read_whole_graph(&read), "{read}");
        }
    }
}
