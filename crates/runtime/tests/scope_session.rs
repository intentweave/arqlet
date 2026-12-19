//! A session on a scope (#448, step 2, provisional): `openScope` with `open: true`, the `completeness` of its reads, and the scope
//! in `export` and `load`. Against a full session on the induced subgraph.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn node(id: &str, parent: Option<&str>) -> Value {
    let mut n = json!({"id": id, "kind": "k", "label": id});
    if let Some(p) = parent {
        n["parentId"] = json!(p);
    }
    n
}

fn edge(id: &str, kind: &str, s: &str, t: Option<&str>) -> Value {
    let mut e = json!({"id": id, "kind": kind, "source": s});
    if let Some(t) = t {
        e["target"] = json!(t);
    }
    e
}

/// A chain a-b-c-d-e with a cycle, a self-loop and parallel edges across the border between b and c, a container and an
/// edge to an id the store lacks.
fn graph() -> Value {
    json!({
        "nodes": [node("pkg", None), node("a", Some("pkg")), node("b", Some("pkg")), node("c", None), node("d", None),
                  node("e", None)],
        "edges": [
            edge("ab", "calls", "a", Some("b")), edge("ba", "calls", "b", Some("a")), edge("bb", "calls", "b", Some("b")),
            edge("bc1", "calls", "b", Some("c")), edge("bc2", "owns", "b", Some("c")), edge("cb", "calls", "c", Some("b")),
            edge("cc", "calls", "c", Some("c")), edge("cd", "calls", "c", Some("d")), edge("de", "calls", "d", Some("e")),
            edge("ed", "calls", "e", Some("d")),
        ]
    })
}

/// The same with an edge to an id the store lacks (an ordinary import refuses such a graph; a scope reports the edge as an
/// unresolved open end).
fn graph_with_unresolved() -> Value {
    let mut g = graph();
    g["edges"]
        .as_array_mut()
        .unwrap()
        .push(edge("ghost", "calls", "a", Some("nowhere")));
    g
}

pub(crate) fn scope(anchor: &str, hops: u64) -> Value {
    json!({"kind": "neighbourhood", "anchors": [anchor], "hops": hops})
}

/// Opens a session on the scope, answering each demand from the reference adapter, as a host would from a store.
pub(crate) fn open_with(graph: &Value, scope: &Value, extra: Value) -> (EngineSession, Value) {
    let mut session = EngineSession::default();
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let mut request = json!({"op": "openScope", "open": true, "scope": scope, "revision": 7,
            "blocks": blocks, "round": round});
        for (k, v) in extra.as_object().unwrap() {
            request[k] = v.clone();
        }
        let answer = session.run_value(&request);
        if answer["error"] != "demand" {
            return (session, answer);
        }
        // The session holds nothing until the scope is resolved.
        assert!(session.run_value(&json!({"op": "export"}))["ok"] == false);
        let loaded = call(
            json!({"op": "referenceBlocks", "graph": graph, "revision": 7,
            "demands": answer["demand"]["blocks"]}),
        );
        blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
    }
    panic!("the demand never ended");
}

fn open(scope: &Value) -> (EngineSession, Value) {
    open_with(&graph(), scope, json!({}))
}

fn without_completeness(mut v: Value) -> Value {
    v.as_object_mut().unwrap().remove("completeness");
    v
}

fn ids(v: &Value) -> BTreeSet<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect()
}

/// The members of a scope, from the stateless operation (the oracle for what the session was imported with).
fn stateless_members(graph: &Value, scope: &Value) -> Value {
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let a = call(
            json!({"op": "openScope", "scope": scope, "revision": 7, "blocks": blocks, "round": round}),
        );
        if a["error"] != "demand" {
            return a;
        }
        let loaded = call(
            json!({"op": "referenceBlocks", "graph": graph, "revision": 7,
            "demands": a["demand"]["blocks"]}),
        );
        blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
    }
    panic!("never ended");
}

#[test]
fn a_scoped_sessions_answers_equal_those_of_a_full_session_on_the_members() {
    let g = graph();
    for (anchor, hops) in [("a", 1), ("b", 1), ("c", 2), ("d", 1), ("a", 4)] {
        let sc = scope(anchor, hops);
        let (mut scoped, opened) = open(&sc);
        assert_eq!(opened["ok"], true, "{opened}");
        let members = stateless_members(&g, &sc);
        let mut full = EngineSession::default();
        let imported =
            full.run_value(&json!({"op": "import", "graph": members["graph"], "limit": 1000}));
        // The import answer is the import's (the scene too), plus the scope's fields.
        for key in ["revision", "layoutVersion", "collapsedIds", "scene"] {
            assert_eq!(opened[key], imported[key], "{key} for {anchor}/{hops}");
        }
        assert_eq!(opened["storeRevision"], 7);
        assert_eq!(opened["scopeKey"], members["scopeKey"]);
        let member_ids = ids(&members["graph"]["nodes"]);
        for id in &member_ids {
            for request in [
                json!({"op": "neighbourhood", "nodeId": id, "hops": 2}),
                json!({"op": "neighbourhood", "nodeId": id, "hops": 1, "direction": "out"}),
                json!({"op": "details", "nodeId": id}),
                json!({"op": "find", "query": id}),
                json!({"op": "trace", "from": id, "to": "a"}),
            ] {
                let a = scoped.run_value(&request);
                let b = full.run_value(&request);
                assert_eq!(
                    without_completeness(a.clone()),
                    b,
                    "{request} for {anchor}/{hops}"
                );
                // (A trace to a node outside the scope is an error, here as in the full session.)
                assert!(
                    a["completeness"].is_object() || a["ok"] == false,
                    "no completeness: {request}"
                );
            }
        }
        for id in ["a", "b", "c"] {
            let e = scoped.run_value(&json!({"op": "details", "edgeId": format!("{id}b")}));
            let f = full.run_value(&json!({"op": "details", "edgeId": format!("{id}b")}));
            assert_eq!(without_completeness(e), f);
        }
        assert_eq!(
            scoped.run_value(&json!({"op": "scene"})),
            full.run_value(&json!({"op": "scene"}))
        );
    }
}

#[test]
fn the_flags_appear_exactly_where_a_result_touches_the_cut() {
    // a - b | c: scope a, hops 1 holds a and b; b's edges to c are cut (bc1, bc2, cb); a's edge to "nowhere" is unresolved.
    let (mut s, opened) = open_with(&graph_with_unresolved(), &scope("a", 1), json!({}));
    assert_eq!(ids(&opened["stubs"]), ["pkg", "c"].map(String::from).into());
    assert_eq!(opened["completeness"]["complete"], false);
    // b is expanded from at hops 1 only when the search starts at b.
    let nb = |s: &mut EngineSession, id: &str, hops: u64| {
        s.run_value(&json!({"op": "neighbourhood", "nodeId": id, "hops": hops}))
    };
    // From a with 1 hop: a is expanded (its dangling edge is cut: a has the unresolved edge `ghost`).
    let n = nb(&mut s, "a", 1);
    assert_eq!(n["completeness"]["complete"], false);
    assert_eq!(n["completeness"]["reason"], "boundary");
    assert_eq!(n["completeness"]["openEnds"], 1);
    assert_eq!(n["completeness"]["boundaryNodes"], json!(["a"]));
    assert_eq!(n["completeness"]["storeRevision"], 7);
    // A walk that follows only a kind that has no cut edge at the expanded nodes is complete.
    let kinds = s.run_value(
        &json!({"op": "neighbourhood", "nodeId": "a", "hops": 1, "edgeKinds": ["owns"]}),
    );
    assert_eq!(kinds["completeness"]["complete"], true, "{kinds}");
    assert!(kinds["completeness"].get("reason").is_none());
    // Zero hops expands nothing: complete whatever the node's cut.
    assert_eq!(nb(&mut s, "b", 0)["completeness"]["complete"], true);
    // From b with 1 hop: b is expanded, its three edges to c are cut (a cycle's two edges and a parallel edge).
    let n = nb(&mut s, "b", 1);
    assert_eq!(n["completeness"]["openEnds"], 3);
    assert_eq!(n["completeness"]["boundaryNodes"], json!(["b"]));
    // Direction is the member's side: `out` from b cuts bc1 and bc2, `in` cuts cb.
    let out =
        s.run_value(&json!({"op": "neighbourhood", "nodeId": "b", "hops": 1, "direction": "out"}));
    assert_eq!(out["completeness"]["openEnds"], 2);
    let inn =
        s.run_value(&json!({"op": "neighbourhood", "nodeId": "b", "hops": 1, "direction": "in"}));
    assert_eq!(inn["completeness"]["openEnds"], 1);
    // The cut is reported where the walk expands from a member, not where it merely arrives: from a with 1 hop reaches b but
    // does not expand it.
    let from_a = nb(&mut s, "a", 1);
    assert_eq!(from_a["completeness"]["openEnds"], 1);

    // details of b: the cut edges as boundary entries, not as edges; the counts are the resolved ones only.
    let d = s.run_value(&json!({"op": "details", "nodeId": "b"}));
    assert_eq!(d["node"]["incoming"], 2); // ab, bb
    assert_eq!(d["node"]["outgoing"], 2); // ba, bb
    assert_eq!(d["completeness"]["openEnds"], 3);
    let edges: BTreeSet<String> = d["completeness"]["boundary"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["edge"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(edges, ["bc1", "bc2", "cb"].map(String::from).into());
    let cb = d["completeness"]["boundary"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["edge"] == "cb")
        .unwrap();
    assert_eq!(
        (cb["direction"].as_str(), cb["end"].as_str()),
        (Some("in"), Some("stub"))
    );
    // details of an edge of the scope has nothing cut to say.
    let e = s.run_value(&json!({"op": "details", "edgeId": "ab"}));
    assert_eq!(e["completeness"]["complete"], true);
    // find and trace read the whole scope: partial, with the open ends of the members they name.
    let f = s.run_value(&json!({"op": "find", "query": "b"}));
    assert_eq!(f["completeness"]["complete"], false);
    assert_eq!(f["completeness"]["reason"], "scope");
    assert_eq!(f["completeness"]["openEnds"], 3);
    let t = s.run_value(&json!({"op": "trace", "from": "a", "to": "b"}));
    assert_eq!(t["completeness"]["reason"], "scope");
    assert_eq!(t["completeness"]["openEnds"], 4);
    // Errors are left as they are.
    let bad = s.run_value(&json!({"op": "details", "nodeId": "c"}));
    assert_eq!(bad["ok"], false);
    assert!(bad.get("completeness").is_none());

    // A scope that holds everything it can reach has nothing to flag but unresolved ends: from d, the chain d-e is closed.
    let (mut closed, opened) = open_with(
        &json!({"nodes": [node("d", None), node("e", None)],
            "edges": [edge("de", "k", "d", Some("e")), edge("ed", "k", "e", Some("d"))]}),
        &scope("d", 3),
        json!({}),
    );
    assert_eq!(
        opened["completeness"],
        json!({"complete": true, "stubs": 0, "boundary": 0})
    );
    for request in [
        json!({"op": "neighbourhood", "nodeId": "d", "hops": 3}),
        json!({"op": "details", "nodeId": "d"}),
        json!({"op": "find", "query": "d"}),
        json!({"op": "trace", "from": "d", "to": "e"}),
    ] {
        let a = closed.run_value(&request);
        assert_eq!(
            a["completeness"],
            json!({"complete": true, "storeRevision": 7}),
            "{request}"
        );
    }
}

#[test]
fn full_sessions_are_unchanged() {
    let mut a = EngineSession::default();
    let mut b = EngineSession::default();
    let g = graph();
    let imported = a.run_value(&json!({"op": "import", "graph": g, "limit": 1000}));
    assert_eq!(imported["ok"], true);
    assert!(imported.get("scope").is_none() && imported.get("completeness").is_none());
    b.run_value(&json!({"op": "import", "graph": g, "limit": 1000}));
    for request in [
        json!({"op": "neighbourhood", "nodeId": "b", "hops": 2}),
        json!({"op": "details", "nodeId": "b"}),
        json!({"op": "find", "query": "b"}),
        json!({"op": "trace", "from": "a", "to": "e"}),
    ] {
        let answer = a.run_value(&request);
        assert!(answer.get("completeness").is_none(), "{request}");
        assert_eq!(answer, b.run_value(&request));
    }
    // The exported snapshot of an ordinary session has no `partial` field at all.
    let exported = a.run_value(&json!({"op": "export"}));
    assert!(exported["snapshot"].get("partial").is_none());
    // A store revision in a request of a full session means nothing there.
    assert_eq!(
        a.run_value(&json!({"op": "find", "query": "b", "storeRevision": 99}))["ok"],
        true
    );
}

#[test]
fn export_and_load_carry_the_scope() {
    let (mut s, _) = open(&scope("a", 1));
    let exported = s.run_value(&json!({"op": "export"}));
    assert_eq!(exported["snapshot"]["partial"]["storeRevision"], 7);
    assert_eq!(
        exported["snapshot"]["partial"]["scopeKey"],
        r#"{"anchors":["a"],"hops":1,"kind":"neighbourhood"}"#
    );
    // A replica restores the snapshot (as text, which `run` reads in one pass, and as a value) and knows it is partial.
    for text in [true, false] {
        let mut replica = EngineSession::default();
        let load = json!({"op": "load", "snapshot": exported["snapshot"]});
        let loaded = if text {
            serde_json::from_str(&replica.run(&load.to_string())).unwrap()
        } else {
            replica.run_value(&load)
        };
        assert_eq!(loaded["ok"], true, "{loaded}");
        let d = replica.run_value(&json!({"op": "details", "nodeId": "b"}));
        assert_eq!(d["completeness"]["openEnds"], 3);
        assert_eq!(d["completeness"]["storeRevision"], 7);
        assert_eq!(
            replica.run_value(&json!({"op": "find", "query": "b"}))["completeness"]["reason"],
            "scope"
        );
        // Restored equals the session it came from: the same export, byte for byte.
        assert_eq!(replica.run_value(&json!({"op": "export"})), exported);
        // A replica never claims completeness: a stale store revision is refused here too.
        assert_eq!(
            replica.run_value(&json!({"op": "find", "query": "b", "storeRevision": 8}))["error"],
            "stale"
        );
    }
    // A lean export (`omitSource`) keeps the scope as well.
    let lean = s.run_value(&json!({"op": "export", "omitSource": true}));
    assert_eq!(lean["snapshot"]["partial"], exported["snapshot"]["partial"]);
    // Loading an ordinary snapshot makes the session ordinary again.
    let mut ordinary = EngineSession::default();
    ordinary.run_value(&json!({"op": "import", "graph": graph(), "limit": 100}));
    let plain = ordinary.run_value(&json!({"op": "export"}));
    s.run_value(&json!({"op": "load", "snapshot": plain["snapshot"]}));
    assert!(s.run_value(&json!({"op": "find", "query": "b"}))["completeness"].is_null());
}

#[test]
fn a_stale_store_revision_is_refused_and_edits_of_the_cut_graph_are_not_applied() {
    let (mut s, _) = open(&scope("a", 1));
    let stale = s.run_value(&json!({"op": "neighbourhood", "nodeId": "a", "storeRevision": 8}));
    assert_eq!(
        (stale["ok"].clone(), stale["error"].clone()),
        (json!(false), json!("stale"))
    );
    assert_eq!(stale["storeRevision"], 7);
    // The same revision is fine.
    assert_eq!(
        s.run_value(&json!({"op": "neighbourhood", "nodeId": "a", "storeRevision": 7}))["ok"],
        true
    );
    // A graph edit is refused with a reason, and the session is unchanged.
    let before = s.run_value(&json!({"op": "export"}));
    for request in [
        json!({"op": "patch", "patch": {"nodes": []}, "expectedRevision": 0}),
        json!({"op": "payload"}),
        json!({"op": "diff"}),
        json!({"op": "batch", "action": "begin"}),
        json!({"op": "batch", "action": "write", "payload": {"nodes": {"a": {"k": 1}}}}),
        json!({"op": "batch", "action": "commit"}),
        json!({"op": "add", "sourceId": "a", "expectedRevision": 0}),
        json!({"op": "release", "parts": ["content"]}),
        json!({"op": "queryWrite", "query": "MATCH (n) SET n.k = 1"}),
    ] {
        let refused = s.run_value(&request);
        assert_eq!(refused["ok"], false, "{request}");
        assert!(
            refused["error"].as_str().unwrap().contains("scope session"),
            "{refused}"
        );
    }
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
    // A new import makes the session ordinary: no completeness, edits allowed.
    s.run_value(&json!({"op": "import", "graph": graph(), "limit": 100}));
    assert!(s.run_value(&json!({"op": "find", "query": "b"}))["completeness"].is_null());
}

#[test]
fn layout_edits_keep_the_scope_and_reads_stay_flagged() {
    let g = json!({"nodes": [node("g", None), node("x", Some("g")), node("y", Some("g")), node("z", None)],
        "edges": [edge("xy", "k", "x", Some("y")), edge("xz", "k", "x", Some("z"))]});
    let sc = json!({"kind": "neighbourhood", "anchors": ["g", "x", "y"], "hops": 0});
    let (mut s, opened) = open_with(&g, &sc, json!({}));
    assert_eq!(opened["ok"], true, "{opened}");
    let revision = opened["revision"].clone();
    let layout = opened["layoutVersion"].clone();
    let toggled = s.run_value(
        &json!({"op": "toggle", "nodeId": "g", "expectedRevision": revision,
        "expectedLayoutVersion": layout}),
    );
    assert_eq!(toggled["ok"], true, "{toggled}");
    let d = s.run_value(&json!({"op": "details", "nodeId": "x"}));
    assert_eq!(d["completeness"]["openEnds"], 1);
    assert_eq!(
        s.run_value(&json!({"op": "export"}))["snapshot"]["partial"]["storeRevision"],
        7
    );
}

#[test]
fn a_demand_leaves_the_session_as_it_was() {
    let mut s = EngineSession::default();
    s.run_value(&json!({"op": "import", "graph": graph(), "limit": 100}));
    let before = s.run_value(&json!({"op": "export"}));
    let demand = s.run_value(
        &json!({"op": "openScope", "open": true, "scope": scope("a", 1), "revision": 7}),
    );
    assert_eq!(demand["error"], "demand");
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
    // A scope the host cannot complete (stale blocks) is refused, and nothing is applied.
    let stale = s.run_value(
        &json!({"op": "openScope", "open": true, "scope": scope("a", 1), "revision": 8,
        "blocks": call(json!({"op": "referenceBlocks", "graph": graph(), "revision": 7,
            "demands": [{"on": "adjacency", "ids": ["a"]}]}))["blocks"]}),
    );
    assert_eq!(stale["error"], "stale");
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
    // A bounded import is not combined with a scope.
    let limited = s.run_value(&json!({"op": "openScope", "open": true, "scope": scope("a", 1), "revision": 7, "limit": 3}));
    assert_eq!(limited["ok"], false);
    // The stateless operation ignores `open`: it answers the scope and keeps nothing.
    let a = call(json!({"op": "openScope", "open": true, "scope": scope("a", 1), "revision": 7}));
    assert_eq!(a["error"], "demand");
}

#[test]
fn shared_reads_carry_completeness_as_exclusive_ones_do() {
    let (mut s, _) = open(&scope("a", 1));
    for request in [
        json!({"op": "neighbourhood", "nodeId": "b", "hops": 1}),
        json!({"op": "details", "nodeId": "b"}),
        json!({"op": "find", "query": "b"}),
        json!({"op": "trace", "from": "a", "to": "b"}),
        json!({"op": "find", "query": "b", "storeRevision": 9}),
    ] {
        let text = request.to_string();
        s.prepare_read(&text);
        let shared = s.run_shared(&text).expect("a shared read");
        let exclusive = s.run(&text);
        assert_eq!(shared, exclusive, "{request}");
    }
}

#[cfg(feature = "query")]
#[test]
fn a_query_over_a_partial_graph_is_flagged() {
    let (mut s, _) = open(&scope("a", 1));
    let q =
        s.run_value(&json!({"op": "query", "query": "MATCH (n) RETURN n.id AS id ORDER BY id"}));
    assert_eq!(q["ok"], true, "{q}");
    assert_eq!(q["completeness"]["complete"], false);
    assert_eq!(q["completeness"]["reason"], "scope");
    // The rows are the members only (a, b, pkg is a stub and not a node).
    let rows = q["rows"].as_array().map(|r| r.len());
    assert_eq!(rows, Some(2), "{q}");
    // A full session's answer has no such field.
    let mut full = EngineSession::default();
    full.run_value(&json!({"op": "import", "graph": graph(), "limit": 100}));
    assert!(
        full.run_value(&json!({"op": "query", "query": "MATCH (n) RETURN n.id AS id"}))
            ["completeness"]
            .is_null()
    );
}

#[test]
fn a_malformed_partial_is_refused_on_load_and_leaves_the_session_alone() {
    let (mut s, _) = open(&scope("a", 1));
    let exported = s.run_value(&json!({"op": "export"}));
    let good = exported["snapshot"].clone();
    assert!(good["partial"].is_object());
    // The good one loads.
    assert_eq!(
        s.run_value(&json!({"op": "load", "snapshot": good}))["ok"],
        true
    );
    let some_member = good["graph"]["nodes"][0]["id"].clone();
    let mutate = |f: &dyn Fn(&mut Value)| {
        let mut snapshot = good.clone();
        f(&mut snapshot["partial"]);
        snapshot
    };
    let cases: Vec<(&str, Value)> = vec![
        ("scopeKey", mutate(&|p| p["scopeKey"] = json!(5))),
        (
            "storeRevision",
            mutate(&|p| p["storeRevision"] = Value::Null),
        ),
        (
            "storeRevision",
            mutate(&|p| {
                p.as_object_mut().unwrap().remove("storeRevision");
            }),
        ),
        (
            "stubs must be an array",
            mutate(&|p| p["stubs"] = json!({})),
        ),
        (
            "boundary must be an array",
            mutate(&|p| p["boundary"] = json!("x")),
        ),
        (
            "expansions must be an array",
            mutate(&|p| p["expansions"] = json!(5)),
        ),
        (
            "expansions entries",
            mutate(&|p| p["expansions"] = json!([{"hops": 1}])),
        ),
        (
            "which is a node of the graph",
            mutate(&|p| p["stubs"] = json!([{"id": some_member}])),
        ),
        (
            "which is not in the graph",
            mutate(&|p| p["boundary"] = json!([{"member": "nowhere"}])),
        ),
    ];
    let before = s.run_value(&json!({"op": "export"}));
    for (needle, snapshot) in cases {
        let refused = s.run_value(&json!({"op": "load", "snapshot": snapshot}));
        assert_eq!(refused["ok"], false, "{needle}: {refused}");
        assert!(
            refused["error"].as_str().unwrap().contains(needle),
            "{needle}: {refused}"
        );
        assert_eq!(s.run_value(&json!({"op": "export"})), before, "{needle}");
    }
}

#[test]
fn only_a_scoped_export_carries_the_marker() {
    let (mut s, _) = open(&scope("a", 1));
    let scoped = s.run_value(&json!({"op": "export"}));
    assert_eq!(scoped["snapshot"]["schemaVersion"], 1);
    assert_eq!(scoped["snapshot"]["partial"]["storeRevision"], 7);
    // An ordinary export has no `partial` key at all.
    let mut ordinary = EngineSession::default();
    ordinary.run_value(&json!({"op": "import", "graph": graph(), "limit": 100}));
    let plain = ordinary.run_value(&json!({"op": "export"}));
    assert_eq!(plain["snapshot"]["schemaVersion"], 1);
    assert!(plain["snapshot"].get("partial").is_none());
}

/// The text path (`session.run(text)`) reads `payload` and `diff` with a graph into their types before the general way: it must
/// refuse the writes of a scope session as the value path does, and change nothing.
#[test]
fn the_text_path_refuses_graph_writes_on_a_scope_session() {
    let (mut s, _) = open(&scope("a", 1));
    let before = s.run_value(&json!({"op": "export"}));
    let mut next = graph();
    next["nodes"].as_array_mut().unwrap().push(node("zz", None));
    for request in [
        json!({"op": "payload", "set": {"nodes": {"a": {"k": 1}}}}),
        json!({"op": "diff", "graph": next, "apply": true}),
        json!({"op": "diff", "graph": next, "apply": true, "scene": false}),
    ] {
        let refused: Value = serde_json::from_str(&s.run(&request.to_string())).unwrap();
        assert_eq!(refused["ok"], false, "{request}");
        assert!(
            refused["error"].as_str().unwrap().contains("scope session"),
            "{refused}"
        );
        assert_eq!(s.run_value(&json!({"op": "export"})), before, "{request}");
    }
}

/// The text path of `load` refuses a malformed `partial` before it touches the session: not the loaded view, not the flag that
/// says whether the whole graph of a bounded view was validated.
#[test]
fn a_malformed_partial_is_refused_on_text_load_and_leaves_the_session_alone() {
    let (mut scoped, _) = open(&scope("a", 1));
    let good = scoped.run_value(&json!({"op": "export"}))["snapshot"].clone();
    // A bounded view that arrived by `load` (its whole graph is not validated), held by the session under test.
    let mut big = graph();
    for i in 0..20 {
        big["nodes"]
            .as_array_mut()
            .unwrap()
            .push(node(&format!("n{i}"), None));
    }
    let mut bounded = EngineSession::default();
    bounded.run_value(&json!({"op": "import", "graph": big, "limit": 5}));
    let bounded_snapshot = bounded.run_value(&json!({"op": "export"}))["snapshot"].clone();
    let mut s = EngineSession::default();
    let loaded = s.run(&json!({"op": "load", "snapshot": bounded_snapshot}).to_string());
    assert!(loaded.contains("\"ok\":true"), "{loaded}");
    let before = s.run_value(&json!({"op": "export"}));
    let mutations: [fn(&mut Value); 4] = [
        |p| p["scopeKey"] = json!(5),
        |p| p["storeRevision"] = Value::Null,
        |p| p["stubs"] = json!({}),
        |p| p["boundary"] = json!([{"member": "nowhere"}]),
    ];
    for mutate in mutations {
        let mut snapshot = good.clone();
        // It carries a whole graph, as a bounded export does, so that the flag could be overwritten by it.
        snapshot["fullGraph"] = bounded_snapshot["fullGraph"].clone();
        mutate(&mut snapshot["partial"]);
        let refused: Value =
            serde_json::from_str(&s.run(&json!({"op": "load", "snapshot": snapshot}).to_string()))
                .unwrap();
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(s.run_value(&json!({"op": "export"})), before);
    }
}
