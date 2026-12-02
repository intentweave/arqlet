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
    same_in_sessions(s, v, true)
}

/// `same_everywhere`, with the whole-graph comparison only where the read has a path from kept structures (`trace` has the
/// whole-graph path only, in every session).
fn same_in_sessions(s: &mut EngineSession, v: &Value, whole_graph: bool) -> Value {
    let first = s.run_value(v);
    let kept = s.run_value(v);
    assert_eq!(first, kept);
    if whole_graph {
        assert_eq!(
            s.read_whole_graph(v),
            kept,
            "kept and whole-graph paths differ for {v}"
        );
    }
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
fn trace_counts_the_edge_ends_it_expands() {
    let mut s = session(3000);
    let base = json!({"op": "trace", "from": "h", "to": "c0_0"});
    let full = s.run_value(&base);
    assert_eq!(full["found"], true, "{full}");
    assert_eq!(full["length"], 2);
    assert!(full.get("truncated").is_none(), "no budget, no new field");
    // Forward: the hub's 40 edge ends, then `l0`'s 3 (which reaches `c0_0`); backward from `c0_0` to the length: 1 + 1.
    let at = |max: u64| {
        ask(
            base.clone(),
            json!({"maxSteps": max, "overBudget": "answer"}),
        )
    };
    let cut = same_in_sessions(&mut s, &at(44), false);
    assert_eq!(cut["truncated"], true, "{cut}");
    assert_eq!(cut["found"], false);
    assert_eq!(cut["nodes"], json!([]));
    let again = session(3000).run_value(&at(44));
    assert_eq!(again, cut, "the same cut for a given budget");
    let fits = same_in_sessions(&mut s, &at(45), false);
    assert_eq!(fits["truncated"], false, "{fits}");
    let mut plain = fits.clone();
    plain.as_object_mut().unwrap().remove("truncated");
    assert_eq!(plain, full);
    let refused = s.run_value(&ask(base.clone(), json!({"maxSteps": 44})));
    assert_eq!(
        refused["error"],
        "Trace stopped after 45 steps (the work budget is 44)"
    );
    let roomy = s.run_value(&ask(base.clone(), json!({"maxSteps": 1_000_000})));
    assert_eq!(roomy, full, "a budget that is not reached changes nothing");
    // A graph without a path is not a cut one: `truncated: false` with the budget that was enough.
    let none = s.run_value(&json!({"op": "trace", "from": "c0_0", "to": "c1_0",
        "maxSteps": 1_000_000, "overBudget": "answer"}));
    assert_eq!(none["found"], false);
    assert_eq!(none["truncated"], false, "{none}");
    // Mode `all` searches the whole of what the start reaches (the hub's 40 and the leaves' 120) and back (1 + 1).
    let all = json!({"op": "trace", "from": "h", "to": "c0_0", "mode": "all"});
    let all_full = s.run_value(&all);
    assert_eq!(all_full["found"], true);
    let all_cut = s.run_value(&ask(
        all.clone(),
        json!({"maxSteps": 161, "overBudget": "answer"}),
    ));
    assert_eq!(all_cut["truncated"], true, "{all_cut}");
    let all_fits = same_in_sessions(
        &mut s,
        &ask(all, json!({"maxSteps": 162, "overBudget": "answer"})),
        false,
    );
    assert_eq!(all_fits["truncated"], false, "{all_fits}");
    assert_eq!(all_fits["nodes"], all_full["nodes"]);
}

#[test]
fn a_cut_trace_that_found_no_path_forward_goes_on_backward_within_one_budget() {
    // `c0_0` to `h` has no forward path; the way back (the reversed trace) is found, and the steps of both searches add up.
    let mut s = session(0);
    let base = json!({"op": "trace", "from": "c0_0", "to": "h"});
    let full = s.run_value(&base);
    assert_eq!(full["reversed"], true, "{full}");
    let huge = s.run_value(&ask(
        base.clone(),
        json!({"maxSteps": 1_000_000, "overBudget": "answer"}),
    ));
    assert_eq!(huge["truncated"], false);
    assert_eq!(huge["nodes"], full["nodes"]);
    let cut = s.run_value(&ask(base, json!({"maxSteps": 44, "overBudget": "answer"})));
    assert_eq!(cut["truncated"], true, "{cut}");
    assert_eq!(cut["found"], false);
}

#[test]
fn a_budget_of_trace_is_checked_for_its_form() {
    let mut s = session(0);
    for bad in [
        json!({"maxSteps": "many"}),
        json!({"maxSteps": -1}),
        json!({"overBudget": "sometimes"}),
    ] {
        let a = s.run_value(&ask(json!({"op": "trace", "from": "h", "to": "l0"}), bad));
        assert_eq!(a["ok"], false, "{a}");
    }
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
        // Never reaches its end, so the search crosses the check every 256 nodes it expands.
        json!({"op": "trace", "from": "m0", "to": "h", "mode": "all"}),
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
