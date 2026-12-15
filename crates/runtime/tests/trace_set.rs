//! #844: `trace` over a set of nodes (`nodeIds`, `hops`; provisional): everything on the paths between any two members in one
//! call. The oracle is the union of the pairwise traces (mode `all`) over all ordered pairs; the answer is the same from a
//! snapshot, a resident session and a scope session; the budget, the hop limit and bad input are answered by name.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

/// A graph from a fixed generator: cycles, self-loops, parallel edges, two kinds, an isolated last node.
fn graph(nodes: usize, edges: usize, seed: u64) -> Value {
    let mut state = seed;
    let mut next = move |m: usize| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 33) as usize) % m
    };
    let ns: Vec<Value> = (0..nodes)
        .map(|i| json!({"id": format!("n{i}"), "kind": "k", "label": format!("n{i}")}))
        .collect();
    let mut ends: Vec<(usize, usize)> = Vec::new();
    for i in 0..edges {
        let end = match i % 7 {
            3 => {
                let s = next(nodes - 1);
                (s, s)
            }
            // Parallel to the edge before.
            1 => ends[i - 1],
            _ => (next(nodes - 1), next(nodes - 1)),
        };
        ends.push(end);
    }
    let es: Vec<Value> = ends
        .iter()
        .enumerate()
        .map(|(i, (s, t))| {
            let kind = if i % 3 == 0 { "calls" } else { "uses" };
            json!({"id": format!("e{i}"), "kind": kind, "source": format!("n{s}"), "target": format!("n{t}")})
        })
        .collect();
    json!({"nodes": ns, "edges": es})
}

fn strs(v: &Value) -> BTreeSet<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect()
}

fn ask(snapshot: &Value, members: &[&str], extra: Value) -> Value {
    let mut r = json!({"op": "trace", "snapshot": snapshot, "nodeIds": members});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    call(r)
}

type Parts = (BTreeSet<String>, BTreeSet<String>);

/// The union of the pairwise `all` traces over all ordered pairs: (nodes, edges).
fn oracle(snapshot: &Value, members: &[&str], kinds: Option<&Value>) -> Parts {
    let (mut nodes, mut edges) = (BTreeSet::new(), BTreeSet::new());
    for a in members {
        for b in members {
            if a == b {
                continue;
            }
            let mut r =
                json!({"op": "trace", "snapshot": snapshot, "from": a, "to": b, "mode": "all"});
            if let Some(k) = kinds {
                r["edgeKinds"] = k.clone();
            }
            let t = call(r);
            assert_eq!(t["ok"], true, "{t}");
            nodes.extend(strs(&t["nodes"]));
            edges.extend(strs(&t["edges"]));
        }
    }
    (nodes, edges)
}

fn imported(g: &Value) -> Value {
    let a = call(json!({"op": "import", "graph": g, "limit": 1000}));
    assert_eq!(a["ok"], true, "{a}");
    a["snapshot"].clone()
}

#[test]
fn the_set_answer_is_the_union_of_the_pairwise_traces() {
    let mut nonempty = 0;
    for seed in 1..=6u64 {
        let g = graph(24, 40 + 6 * seed as usize, seed);
        let snapshot = imported(&g);
        let mut session = EngineSession::default();
        let opened = session.run_value(&json!({"op": "import", "graph": g, "limit": 1000}));
        assert_eq!(opened["ok"], true);
        for members in [
            vec!["n0", "n1"],
            vec!["n2", "n5", "n9"],
            vec!["n1", "n3", "n4", "n8", "n12"],
            vec!["n7", "n23"],
        ] {
            for kinds in [None, Some(json!(["calls"]))] {
                let (nodes, edges) = oracle(&snapshot, &members, kinds.as_ref());
                let mut extra = json!({});
                if let Some(k) = &kinds {
                    extra["edgeKinds"] = k.clone();
                }
                let answer = ask(&snapshot, &members, extra.clone());
                assert_eq!(answer["ok"], true, "{answer}");
                assert_eq!(strs(&answer["nodes"]), nodes, "seed {seed} {members:?}");
                assert_eq!(strs(&answer["edges"]), edges, "seed {seed} {members:?}");
                // Listed once each; found says whether any path joins two members.
                assert_eq!(answer["nodes"].as_array().unwrap().len(), nodes.len());
                assert_eq!(answer["edges"].as_array().unwrap().len(), edges.len());
                assert_eq!(answer["found"], !nodes.is_empty());
                assert_eq!(answer["reversed"], false);
                // Revealed: the view is open, so every path node is a visible node.
                assert_eq!(strs(&answer["visible"]["nodes"]), nodes);
                // The resident session (kept structures) answers the same, twice.
                let mut request = json!({"op": "trace", "nodeIds": members});
                for (k, v) in extra.as_object().unwrap() {
                    request[k] = v.clone();
                }
                let first = session.run_value(&request);
                assert_eq!(first, session.run_value(&request));
                assert_eq!(first, answer, "session differs, seed {seed} {members:?}");
                nonempty += usize::from(!nodes.is_empty());
            }
        }
    }
    assert!(nonempty >= 10, "the graphs must have paths: {nonempty}");
}

#[test]
fn edges_keep_their_direction_and_loops_and_parallels_come_along() {
    let node = |id: &str| json!({"id": id, "kind": "k", "label": id});
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "k", "source": s, "target": t});
    let g = json!({"nodes": [node("a"), node("b"), node("c"), node("x")],
      "edges": [edge("ab1", "a", "b"), edge("ab2", "a", "b"), edge("bb", "b", "b"), edge("bc", "b", "c"),
                edge("cb", "c", "b"), edge("bx", "b", "x")]});
    let snapshot = imported(&g);
    let t = ask(&snapshot, &["a", "c"], json!({}));
    // x is a dead end: nothing leads from it to a member.
    assert_eq!(strs(&t["nodes"]), strs(&json!(["a", "b", "c"])));
    assert_eq!(
        strs(&t["edges"]),
        strs(&json!(["ab1", "ab2", "bb", "bc", "cb"]))
    );
    assert_eq!(t["length"], 2);
    assert_eq!(t["reversed"], false);
    // A set with no path between its members is not found, not an error.
    let none = ask(&snapshot, &["a", "x"], json!({"hops": 1}));
    assert_eq!(none["ok"], true);
    assert_eq!(none["found"], false);
    assert_eq!(none["nodes"], json!([]));
    assert_eq!(none["length"], Value::Null);
    // a leads to x (through b, c may be walked on the way), x leads nowhere.
    let to_x = ask(&snapshot, &["x", "a"], json!({}));
    assert_eq!(strs(&to_x["nodes"]), strs(&json!(["a", "b", "c", "x"])));
    assert_eq!(to_x["length"], 2);
}

#[test]
fn the_hop_limit_bounds_the_paths() {
    let nodes: Vec<Value> = (0..6)
        .map(|i| json!({"id": format!("c{i}"), "kind": "k", "label": "c"}))
        .collect();
    let mut edges: Vec<Value> = (0..5)
        .map(|i| json!({"id": format!("h{i}"), "kind": "k", "source": format!("c{i}"), "target": format!("c{}", i + 1)}))
        .collect();
    // A shortcut c1 to c4 and a way back from c4 to c1.
    edges.push(json!({"id": "s", "kind": "k", "source": "c1", "target": "c4"}));
    edges.push(json!({"id": "r", "kind": "k", "source": "c4", "target": "c1"}));
    let snapshot = imported(&json!({"nodes": nodes, "edges": edges}));
    let at = |hops: u64| ask(&snapshot, &["c0", "c4"], json!({"hops": hops}));
    assert_eq!(at(0)["found"], false);
    assert_eq!(at(1)["found"], false);
    // c0 to c4 takes 2 edges through the shortcut (h0, s); h1 h2 h3 take 4, going round c1 c4 c1 too.
    assert_eq!(at(2), at(3));
    let three = at(3);
    assert_eq!(strs(&three["nodes"]), strs(&json!(["c0", "c1", "c4"])));
    assert_eq!(strs(&three["edges"]), strs(&json!(["h0", "s"])));
    assert_eq!(three["length"], 2);
    let four = at(4);
    assert_eq!(
        strs(&four["nodes"]),
        strs(&json!(["c0", "c1", "c2", "c3", "c4"]))
    );
    assert_eq!(four["length"], 2);
    assert!(strs(&four["edges"]).contains("r"));
    // Without a limit, the oracle.
    let all = ask(&snapshot, &["c0", "c4"], json!({}));
    assert_eq!(
        (strs(&all["nodes"]), strs(&all["edges"])),
        oracle(&snapshot, &["c0", "c4"], None)
    );
}

#[test]
fn bad_input_is_refused_by_name_and_without_the_field_nothing_changes() {
    let snapshot = imported(&graph(8, 14, 3));
    let error = |extra: Value| -> String {
        let mut r = json!({"op": "trace", "snapshot": snapshot});
        for (k, v) in extra.as_object().unwrap() {
            r[k] = v.clone();
        }
        let a = call(r);
        assert_eq!(a["ok"], false, "{a}");
        a["error"].as_str().unwrap().to_string()
    };
    assert!(error(json!({"nodeIds": []})).contains("at least two"));
    assert!(error(json!({"nodeIds": ["n1"]})).contains("(got 1)"));
    assert!(error(json!({"nodeIds": ["n1", "n1"]})).contains("(got 1)"));
    assert!(error(json!({"nodeIds": ["n1", "ghost"]})).contains("Unknown node: ghost"));
    assert!(error(json!({"nodeIds": "n1"})).contains("list of node ids"));
    assert!(error(json!({"nodeIds": ["n1", 4]})).contains("node ids"));
    assert!(error(json!({"nodeIds": ["n1", "n2"], "from": "n1"})).contains("not both"));
    assert!(error(json!({"nodeIds": ["n1", "n2"], "mode": "shortest"})).contains("mode all"));
    assert!(error(json!({"nodeIds": ["n1", "n2"], "hops": 5000})).contains("hops"));
    assert!(error(json!({"nodeIds": ["n1", "n2"], "hops": -1})).contains("hops"));
    assert!(error(json!({"from": "n1"})).contains("Missing to"));
    // The pair form is as it was: no new field, and `hops` is ignored.
    let pair =
        call(json!({"op": "trace", "snapshot": snapshot, "from": "n0", "to": "n1", "mode": "all"}));
    let with_hops = call(
        json!({"op": "trace", "snapshot": snapshot, "from": "n0", "to": "n1", "mode": "all", "hops": 1}),
    );
    assert_eq!(pair, with_hops);
    let keys: BTreeSet<&str> = pair
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        BTreeSet::from([
            "distance", "edges", "found", "length", "nodes", "ok", "reversed", "visible"
        ])
    );
}

#[test]
fn a_budget_cut_is_reported() {
    let g = graph(24, 70, 2);
    let mut session = EngineSession::default();
    session.run_value(&json!({"op": "import", "graph": g, "limit": 1000}));
    let members = json!(["n0", "n1", "n2"]);
    let whole = session.run_value(&json!({"op": "trace", "nodeIds": members}));
    assert_eq!(whole["ok"], true);
    assert!(whole.get("truncated").is_none());
    let refused = session.run_value(&json!({"op": "trace", "nodeIds": members, "maxSteps": 5}));
    assert_eq!(refused["ok"], false, "{refused}");
    let cut = session.run_value(
        &json!({"op": "trace", "nodeIds": members, "maxSteps": 5, "overBudget": "answer"}),
    );
    assert_eq!(cut["ok"], true);
    assert_eq!(cut["truncated"], true);
    assert_eq!(cut["found"], false);
    // The same cut from the whole-graph path of a snapshot.
    let stateless = call(
        json!({"op": "trace", "snapshot": imported(&g), "nodeIds": members,
        "maxSteps": 5, "overBudget": "answer"}),
    );
    assert_eq!(stateless, cut);
    // A budget that fits is no cut and gives the whole answer.
    let fits = session.run_value(
        &json!({"op": "trace", "nodeIds": members, "maxSteps": 100000, "overBudget": "answer"}),
    );
    assert_eq!(fits["truncated"], false);
    assert_eq!(fits["nodes"], whole["nodes"]);
}

/// The chain a-b-c-d-e with a cycle, a self-loop and parallel edges, as a store holds it.
fn store_graph() -> Value {
    let node = |id: &str| json!({"id": id, "kind": "k", "label": id});
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "calls", "source": s, "target": t});
    json!({
        "nodes": [node("a"), node("b"), node("c"), node("d"), node("e")],
        "edges": [edge("ab", "a", "b"), edge("ba", "b", "a"), edge("bb", "b", "b"), edge("bc1", "b", "c"),
                  edge("bc2", "b", "c"), edge("cb", "c", "b"), edge("cc", "c", "c"), edge("cd", "c", "d"),
                  edge("de", "d", "e"), edge("ed", "e", "d")]
    })
}

#[test]
fn a_scope_session_answers_as_the_resident_session_on_its_members() {
    let g = store_graph();
    let scope = json!({"kind": "neighbourhood", "anchors": ["c"], "hops": 4});
    let mut scoped = EngineSession::default();
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let answer = scoped.run_value(&json!({"op": "openScope", "open": true, "scope": scope,
            "revision": 7, "blocks": blocks, "round": round}));
        if answer["error"] != "demand" {
            assert_eq!(answer["ok"], true, "{answer}");
            break;
        }
        let loaded = call(json!({"op": "referenceBlocks", "graph": g, "revision": 7,
            "demands": answer["demand"]["blocks"]}));
        blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
    }
    let mut resident = EngineSession::default();
    resident.run_value(&json!({"op": "import", "graph": g, "limit": 1000}));
    for (members, hops) in [
        (json!(["a", "e"]), json!(null)),
        (json!(["a", "c", "e"]), json!(null)),
        (json!(["b", "d"]), json!(3)),
        (json!(["a", "e"]), json!(2)),
    ] {
        let mut request = json!({"op": "trace", "nodeIds": members});
        if !hops.is_null() {
            request["hops"] = hops;
        }
        let mut a = scoped.run_value(&request);
        assert!(a["completeness"].is_object(), "{a}");
        a.as_object_mut().unwrap().remove("completeness");
        assert_eq!(a, resident.run_value(&request), "{request}");
    }
    // Refusals are the same there.
    let bad = scoped.run_value(&json!({"op": "trace", "nodeIds": ["a"]}));
    assert_eq!(bad["ok"], false);
    assert_eq!(
        bad,
        resident.run_value(&json!({"op": "trace", "nodeIds": ["a"]}))
    );
}
