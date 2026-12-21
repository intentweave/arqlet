//! #965 (provisional): a patch that removes edges or nodes on a session loaded from a binary record. The whole graph of such a
//! session is chunked, and a removal marks the entries dead in place (tombstones, as ADR 0053 slice 5) instead of renumbering
//! the entries behind them. The answers are those of a session that holds the whole graph flat and copies it for a removal:
//! the twin of every request here is the same request on an import without a bound.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

/// Four containers of twelve leaves; a cycle, a self-loop, parallel and antiparallel edges, an edge into a container, an edge
/// without a target (unresolved), and a ring of calls that gives every leaf edges.
fn graph() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for c in 0..4 {
        nodes
            .push(json!({"id": format!("c{c}"), "kind": "module", "label": format!("module {c}")}));
        for i in 0..12 {
            nodes.push(json!({"id": format!("c{c}n{i}"), "kind": "fn", "label": format!("fn {c}.{i}"), "parentId": format!("c{c}")}));
        }
    }
    let edge = |id: &str, a: &str, b: Option<&str>| {
        let mut e = json!({"id": id, "kind": "calls", "source": a});
        if let Some(b) = b {
            e["target"] = json!(b);
        }
        e
    };
    edges.push(edge("cyc1", "c0n0", Some("c0n1")));
    edges.push(edge("cyc2", "c0n1", Some("c0n2")));
    edges.push(edge("cyc3", "c0n2", Some("c0n0")));
    edges.push(edge("loop", "c0n3", Some("c0n3")));
    edges.push(edge("par1", "c0n4", Some("c1n4")));
    edges.push(edge("par2", "c0n4", Some("c1n4")));
    edges.push(edge("anti", "c1n4", Some("c0n4")));
    edges.push(edge("into", "c0n5", Some("c1")));
    edges.push(edge("open", "c0n6", None));
    for c in 0..4 {
        for i in 0..12 {
            edges.push(edge(
                &format!("r{c}-{i}"),
                &format!("c{c}n{i}"),
                Some(&format!("c{}n{}", (c + 1) % 4, (i * 5 + 1) % 12)),
            ));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

/// The session as a host loads it from a record: a bounded view (30 of the 52 nodes), the whole graph behind it.
fn loaded() -> EngineSession {
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": graph(), "limit": 30, "scene": false})));
    let (answer, bytes) = s.run_framed(
        &json!({"op": "export", "format": "binary"}).to_string(),
        &[],
    );
    ok(serde_json::from_str(&answer).unwrap());
    let bytes = bytes.expect("the record");
    let mut session = EngineSession::new();
    let (answer, _) = session.run_framed(
        &json!({"op": "load", "bytes": true, "scene": false}).to_string(),
        &bytes,
    );
    ok(serde_json::from_str(&answer).unwrap());
    session
}

/// The twin: the same graph, whole and flat.
fn whole() -> EngineSession {
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": graph(), "limit": 1000, "scene": false})));
    s
}

/// What a reader sees of the graph: the nodes and the edges in their order, and the revision.
fn content(s: &mut EngineSession) -> Value {
    let snapshot = ok(s.run_value(&json!({"op": "export"})))["snapshot"].clone();
    let graph = if snapshot["fullGraph"].is_null() {
        &snapshot["sourceGraph"]
    } else {
        &snapshot["fullGraph"]
    };
    json!({"nodes": graph["nodes"], "edges": graph["edges"], "revision": snapshot["revision"],
        "omitted": snapshot["omittedUnresolvedEdges"]})
}

fn reached(s: &mut EngineSession, node: &str) -> Value {
    // A node that is gone is refused alike in both.
    let a = s.run_value(&json!({"op": "neighbourhood", "nodeId": node, "hops": 2}));
    json!({"ok": a["ok"], "error": a["error"], "nodes": a["nodes"], "edges": a["edges"]})
}

/// The same patch on both; the graph and what is reached from some nodes are the same.
fn both(a: &mut EngineSession, b: &mut EngineSession, patch: Value, step: &str) {
    for (k, s) in [&mut *a, &mut *b].into_iter().enumerate() {
        let answer = s.run_value(&json!({"op": "patch", "patch": patch, "scene": false}));
        assert_eq!(answer["ok"], true, "{step}, session {k}: {answer}");
    }
    assert_eq!(content(a), content(b), "{step}: the graph");
    for node in ["c0n0", "c0n4", "c1n4", "c0n3", "c2n7"] {
        assert_eq!(reached(a, node), reached(b, node), "{step}: {node}");
    }
}

#[test]
fn removals_on_a_loaded_record_answer_as_the_whole_graph_session() {
    let (mut a, mut b) = (loaded(), whole());
    assert!(!content(&mut a)["nodes"].as_array().unwrap().is_empty());
    // A collapsed container, in both.
    for s in [&mut a, &mut b] {
        ok(s.run_value(&json!({"op": "toggle", "nodeId": "c1"})));
    }
    // A cycle edge, the self-loop, one of two parallel edges, an edge into a container, (the edge without a target is not in the graph: it is only counted, and the count stays the same).
    both(
        &mut a,
        &mut b,
        json!({"removeEdges": ["cyc2", "loop", "par1", "into"]}),
        "edges",
    );
    // Writes one after the other with no read between: the tombstones stay, then a read sees them gone.
    both(
        &mut a,
        &mut b,
        json!({"removeEdges": ["anti", "r2-3"]}),
        "again",
    );
    both(
        &mut a,
        &mut b,
        json!({"edges": [{"id": "loop", "kind": "calls", "source": "c0n3", "target": "c0n3"},
                         {"id": "back", "kind": "calls", "source": "c0n2", "target": "c0n1"}],
               "removeEdges": ["par2"]}),
        "an id removed is added again",
    );
    both(
        &mut a,
        &mut b,
        json!({"removeNodes": ["c0n4", "c2n7"]}),
        "nodes",
    );
    both(
        &mut a,
        &mut b,
        json!({"nodes": [{"id": "fresh", "kind": "fn", "label": "fresh", "parentId": "c0"}],
               "edges": [{"id": "fe", "kind": "calls", "source": "fresh", "target": "c0n0"}],
               "removeEdges": ["cyc1"]}),
        "added with a removal",
    );
    // A container with what it holds, and the edges at them.
    both(
        &mut a,
        &mut b,
        json!({"removeNodes": ["c3"]}),
        "a container",
    );
}

#[test]
fn a_removal_the_in_place_path_does_not_take_falls_back_with_the_same_answer() {
    let (mut a, mut b) = (loaded(), whole());
    // A move beside a removal is not planned in place; an edge that does not exist is refused; both as the whole graph does.
    both(
        &mut a,
        &mut b,
        json!({"removeEdges": ["cyc1"], "changeNodes": [{"id": "c0n8", "parentId": "c1"}]}),
        "a move beside a removal",
    );
    for s in [&mut a, &mut b] {
        let before = content(s);
        let answer = s.run_value(
            &json!({"op": "patch", "patch": {"removeEdges": ["r0-0", "nothing"]}, "scene": false}),
        );
        assert_eq!(answer["ok"], false, "{answer}");
        assert!(answer["error"].as_str().unwrap().contains("Unknown edge"));
        assert_eq!(content(s), before, "a refused patch changes nothing");
    }
}

#[test]
fn a_stale_removal_is_refused_and_the_graph_is_as_it_was() {
    let mut a = loaded();
    let revision = ok(
        a.run_value(&json!({"op": "patch", "patch": {"removeEdges": ["cyc1"]}, "scene": false}))
    )["revision"]
        .as_u64()
        .unwrap();
    let before = content(&mut a);
    let answer = a.run_value(&json!({"op": "patch", "patch": {"removeEdges": ["cyc2"]},
        "expectedRevision": revision - 1, "scene": false}));
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(
        answer["error"].as_str().unwrap().contains("Stale"),
        "{answer}"
    );
    assert_eq!(content(&mut a), before);
}

#[test]
fn the_result_of_a_removal_does_not_depend_on_threads() {
    let mut results = Vec::new();
    for threads in [1, 4] {
        let mut s = loaded();
        let answer = ok(
            s.run_value(&json!({"op": "patch", "threads": threads, "scene": true,
            "patch": {"removeEdges": ["cyc1", "r1-1"], "removeNodes": ["c2n2"]}})),
        );
        results.push((answer, content(&mut s)));
    }
    assert_eq!(results[0], results[1]);
}

#[test]
fn edges_keep_their_logical_direction_after_a_removal() {
    let mut a = loaded();
    ok(a.run_value(
        &json!({"op": "patch", "patch": {"removeEdges": ["cyc1", "par1"]}, "scene": false}),
    ));
    let graph = content(&mut a);
    let edge = |id: &str| {
        graph["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == id)
            .cloned()
    };
    let anti = edge("anti").expect("the antiparallel edge stays");
    assert_eq!(
        (&anti["source"], &anti["target"]),
        (&json!("c1n4"), &json!("c0n4"))
    );
    let par2 = edge("par2").expect("the other parallel edge stays");
    assert_eq!(
        (&par2["source"], &par2["target"]),
        (&json!("c0n4"), &json!("c1n4"))
    );
    assert!(edge("par1").is_none() && edge("cyc1").is_none());
}
