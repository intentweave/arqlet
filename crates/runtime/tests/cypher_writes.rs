//! Spike (ADR 0036 draft): Cypher writes answered as a change (`arqlet_query_json::write`, `apply: false` semantics: the store
//! is only read), and the change applied through the existing `change` op gives the graph a hand-written patch gives.
#![cfg(feature = "query")]
use arqlet_model::Graph;
use arqlet_query_model::Payload;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn graph() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for p in 0..3 {
        nodes.push(json!({"id": format!("p{p}"), "kind": "package", "label": format!("p{p}")}));
        for f in 0..4 {
            nodes.push(json!({"id": format!("p{p}/f{f}"), "kind": "fn", "label": format!("f{f}"), "parentId": format!("p{p}")}));
            if f > 0 {
                edges.push(json!({"id": format!("e{p}.{f}"), "kind": "calls", "source": format!("p{p}/f{}", f - 1), "target": format!("p{p}/f{f}")}));
            }
        }
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": "p0/f1", "target": "p0/f1"}));
    edges.push(json!({"id": "par1", "kind": "calls", "source": "p1/f1", "target": "p2/f1"}));
    edges.push(json!({"id": "par2", "kind": "calls", "source": "p1/f1", "target": "p2/f1"}));
    json!({"nodes": nodes, "edges": edges})
}

fn content() -> Value {
    json!({"nodes": {"p1/f1": {"owner": "ann", "loc": 10}, "p1/f2": {"owner": "bob", "loc": 20}, "p0/f0": {"owner": "ann"}},
        "edges": {"par1": {"since": 2020}}})
}

fn session() -> EngineSession {
    let mut s = EngineSession::new();
    let a = s.run_value(&json!({"op": "import", "graph": graph(), "limit": 1000, "scene": false}));
    assert_eq!(a["ok"], true, "{a}");
    let a = s.run_value(&json!({"op": "payload", "set": content(), "scene": false}));
    assert_eq!(a["ok"], true, "{a}");
    s
}

/// The change a write query describes over the fixture (the store is only read).
fn write(query: &str, prefix: &str) -> Result<Value, String> {
    let g: Graph = serde_json::from_value(graph()).unwrap();
    let payload = Payload::from_json(&content()).unwrap();
    arqlet_query_json::write(&g, &payload, &json!({"query": query, "idPrefix": prefix}))
}

fn apply(s: &mut EngineSession, change: &Value) -> Value {
    let mut request = json!({"op": "change", "scene": false});
    for part in ["patch", "payload"] {
        if let Some(p) = change.get(part) {
            request[part] = p.clone();
        }
    }
    s.run_value(&request)
}

/// Everything a reader can see of the graph and its content, in a fixed order.
fn state(s: &mut EngineSession) -> (Value, Value) {
    let q = |s: &mut EngineSession, text: &str| {
        let a = s.run_value(&json!({"op": "query", "query": text}));
        assert_eq!(a["ok"], true, "{a}");
        a["rows"].clone()
    };
    (
        q(s, "MATCH (n) RETURN n.id, n.kind, n.label, n.parentId, n.owner, n.loc, n.rank ORDER BY n.id"),
        q(s, "MATCH (a)-[r]->(b) RETURN r.id, type(r), a.id, b.id, r.since, r.w ORDER BY r.id"),
    )
}

#[test]
fn create_a_node_and_a_relationship_equals_the_hand_written_patch() {
    let answer = write(
        "MATCH (a {id: 'p0/f1'}) \
         CREATE (n:fn {id: 'new1', label: 'New', parentId: 'p0', owner: 'cy', loc: 7})-[:calls {id: 'enew', w: 2}]->(a)",
        "w1",
    )
    .unwrap();
    assert_eq!(answer["applied"], false);
    assert_eq!(answer["counters"]["nodesCreated"], 1);
    assert_eq!(answer["counters"]["relationshipsCreated"], 1);
    let mut via_cypher = session();
    assert_eq!(apply(&mut via_cypher, &answer["change"])["ok"], true);

    let mut by_hand = session();
    let patch = json!({"nodes": [{"id": "new1", "kind": "fn", "label": "New", "parentId": "p0"}],
        "edges": [{"id": "enew", "kind": "calls", "source": "new1", "target": "p0/f1"}]});
    let payload =
        json!({"set": {"nodes": {"new1": {"owner": "cy", "loc": 7}}, "edges": {"enew": {"w": 2}}}});
    let a = by_hand
        .run_value(&json!({"op": "change", "patch": patch, "payload": payload, "scene": false}));
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(state(&mut via_cypher), state(&mut by_hand));
    // The created ones are there.
    assert_eq!(state(&mut via_cypher).0.as_array().unwrap().len(), 16);
}

#[test]
fn created_ids_are_deterministic_and_never_random() {
    let q = "UNWIND [1, 2, 3] AS i CREATE (:fn {label: 'x'})";
    let a = write(q, "w7").unwrap();
    let b = write(q, "w7").unwrap();
    assert_eq!(a, b);
    let ids: Vec<&str> = a["change"]["patch"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["w7-n0", "w7-n1", "w7-n2"]);
    // Another revision, another prefix: other ids.
    assert_ne!(a, write(q, "w8").unwrap());
}

#[test]
fn set_equals_the_hand_written_change() {
    let answer = write(
        "MATCH (n:fn) WHERE n.owner = 'ann' SET n.label = 'mine', n.rank = 3, n.loc = null",
        "w1",
    )
    .unwrap();
    // Two matched nodes, three sets each.
    assert_eq!(answer["counters"]["propertiesSet"], 6);
    let mut via_cypher = session();
    assert_eq!(apply(&mut via_cypher, &answer["change"])["ok"], true);
    let mut by_hand = session();
    let a = by_hand.run_value(&json!({"op": "change", "scene": false,
        "patch": {"changeNodes": [{"id": "p0/f0", "label": "mine"}, {"id": "p1/f1", "label": "mine"}]},
        "payload": {"set": {"nodes": {"p0/f0": {"rank": 3}, "p1/f1": {"rank": 3}}},
                    "unset": {"nodes": {"p0/f0": ["loc"], "p1/f1": ["loc"]}}}}));
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(state(&mut via_cypher), state(&mut by_hand));
}

#[test]
fn detach_delete_equals_the_hand_written_removal_and_counts_what_goes() {
    let answer = write("MATCH (n {id: 'p1/f1'}) DETACH DELETE n", "w1").unwrap();
    // e1.1, e1.2 (the chain at f1), par1 and par2 (from f1): four edges.
    assert_eq!(answer["counters"]["nodesDeleted"], 1);
    assert_eq!(answer["counters"]["relationshipsDeleted"], 4);
    let mut via_cypher = session();
    assert_eq!(apply(&mut via_cypher, &answer["change"])["ok"], true);
    let mut by_hand = session();
    let a = by_hand
        .run_value(&json!({"op": "patch", "patch": {"removeNodes": ["p1/f1"]}, "scene": false}));
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(state(&mut via_cypher).1, state(&mut by_hand).1);
    assert_eq!(
        state(&mut via_cypher).0.as_array().unwrap().len(),
        14,
        "one node less"
    );
}

#[test]
fn delete_without_detach_is_refused_while_edges_or_children_remain() {
    let e = write("MATCH (n {id: 'p1/f1'}) DELETE n", "w1").unwrap_err();
    assert!(e.contains("DETACH DELETE"), "{e}");
    // A container: nodes below it. Not silently a subtree removal.
    let e = write("MATCH (n {id: 'p2'}) DELETE n", "w1").unwrap_err();
    assert!(e.contains("nodes below it"), "{e}");
    // With DETACH the subtree goes (as `patch` removes it) and the counters say how much.
    let a = write("MATCH (n {id: 'p2'}) DETACH DELETE n", "w1").unwrap();
    assert_eq!(a["counters"]["nodesDeleted"], 5);
    // A node nothing touches can be deleted plainly; a plain relationship delete names the edge only.
    let a = write("MATCH ()-[r {id: 'par1'}]->() DELETE r", "w1").unwrap();
    assert_eq!(a["change"]["patch"]["removeEdges"], json!(["par1"]));
}

#[test]
fn apply_false_changes_nothing_and_a_stale_revision_is_refused() {
    let mut s = session();
    let before = state(&mut s);
    // The revision the host read the graph at (the first edit of this fixture moves it from 0 to 1).
    let read_at = 0;
    let answer = write("CREATE (:fn {id: 'z', label: 'Z'})", "w1").unwrap();
    assert_eq!(state(&mut s), before, "answering a write applies nothing");
    // Another writer gets in first.
    let a = s.run_value(&json!({"op": "patch", "scene": false,
        "patch": {"nodes": [{"id": "other", "kind": "fn", "label": "o"}]}}));
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(a["revision"], 1, "{a}");
    // The host's commit went through at the revision it read; the session has moved on: refused, not applied.
    let mut request = json!({"op": "change", "scene": false, "expectedRevision": read_at});
    request["patch"] = answer["change"]["patch"].clone();
    let refused = s.run_value(&request);
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(
        refused["error"].as_str().unwrap().contains("Stale"),
        "{refused}"
    );
    // At the current sequence it applies.
    request["expectedRevision"] = json!(1);
    assert_eq!(s.run_value(&request)["ok"], true);
}

#[test]
fn a_content_only_change_moves_the_sequence_but_not_the_revision() {
    // Why the write-through token is the change sequence (or the source revision), not the snapshot revision alone: a SET
    // that only touches content does not move `revision`.
    let mut s = session();
    let answer = write("MATCH (n {id: 'p0/f0'}) SET n.rank = 9", "w1").unwrap();
    assert!(answer["change"].get("patch").is_none());
    let before = s.run_value(&json!({"op": "change", "scene": false, "payload": {"set": {"nodes": {"p0/f1": {"x": 1}}}}}));
    let after = apply(&mut s, &answer["change"]);
    assert_eq!(after["ok"], true, "{after}");
    assert_eq!(after["revision"], before["revision"], "{before} {after}");
    assert_eq!(
        after["sequence"].as_u64(),
        before["sequence"].as_u64().map(|n| n + 1)
    );
}

#[test]
fn an_existing_id_is_an_error_not_a_merge_and_the_whole_query_fails() {
    let e = write("CREATE (:fn {id: 'ok1'}), (:fn {id: 'p0'})", "w1").unwrap_err();
    assert!(e.contains("exists already"), "{e}");
    let e = write("CREATE (:fn {id: 'a'}), (:fn {id: 'a'})", "w1").unwrap_err();
    assert!(e.contains("exists already"), "{e}");
}

#[test]
fn what_step_1_refuses_is_named() {
    for (q, word) in [
        ("MERGE (n:fn {id: 'x'})", "MERGE"),
        ("MATCH (n) REMOVE n.owner", "REMOVE"),
        ("MATCH (n {id: 'p0'}) SET n:Extra", "SET n:Label"),
        ("MATCH (n {id: 'p0'}) SET n += {a: 1}", "SET n = "),
        ("CREATE (n:fn {id: 'x'}) RETURN n", "after a write"),
        ("MATCH (n) CALL { CREATE (:fn) }", "CALL"),
        ("CREATE (:A:B {id: 'x'})", "several labels"),
        ("MATCH (a {id: 'p0'}) SET a.id = 'q'", "id"),
    ] {
        let e = write(q, "w1").unwrap_err();
        assert!(e.contains(word), "{q}: {e}");
    }
    // The read path still refuses every write.
    let a = session().run_value(&json!({"op": "query", "query": "CREATE (n:fn {id: 'x'})"}));
    assert_eq!(a["ok"], false, "{a}");
}

#[test]
fn the_sketched_oracle_cases_agree_with_the_prototype_on_counters_and_errors() {
    // `examples/cypher/writes-sketch.jsonl` is not wired into the oracle's ratchet; its counters and errors are checked here.
    let g: Graph =
        serde_json::from_str(include_str!("../../../examples/cypher/graphs/small.json")).unwrap();
    let payload = Payload::default();
    for line in include_str!("../../../examples/cypher/writes-sketch.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let request = json!({"query": case["query"], "idPrefix": case.get("idPrefix").cloned().unwrap_or(json!("w"))});
        let answer = arqlet_query_json::write(&g, &payload, &request);
        match case.get("error") {
            Some(_) => assert!(answer.is_err(), "{}: {answer:?}", case["id"]),
            None => {
                let a = answer.unwrap_or_else(|e| panic!("{}: {e}", case["id"]));
                assert_eq!(a["counters"], case["counters"], "{}", case["id"]);
            }
        }
    }
}

#[test]
fn deleted_content_stays_behind_and_a_recreated_id_inherits_it() {
    // Known gap of step 1 (ADR 0036 draft, "Prerequisites"): the store cannot list a node's keys, so the change does not
    // clean the content of a deleted node. A new node with the same id sees the old properties. A payload `forget` is needed.
    let mut s = session();
    let del = write("MATCH (n {id: 'p0/f0'}) DETACH DELETE n", "w1").unwrap();
    assert_eq!(apply(&mut s, &del["change"])["ok"], true);
    let create = json!({"patch": {"nodes": [{"id": "p0/f0", "kind": "fn", "label": "again", "parentId": "p0"}]}});
    assert_eq!(apply(&mut s, &create)["ok"], true);
    let a = s.run_value(&json!({"op": "query", "query": "MATCH (n {id: 'p0/f0'}) RETURN n.owner"}));
    assert_eq!(a["rows"], json!([["ann"]]), "{a}");
}
