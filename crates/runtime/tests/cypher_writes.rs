//! ADR 0039, step 1: the operation `queryWrite`. A write query answers a change (`apply: false`: the store is only read), and
//! the change applied through the existing `change` op, or by `apply: true` in the same call, gives the graph a hand-written
//! patch gives: one revision, one change-log group, all or nothing.
#![cfg(feature = "query")]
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

/// The answer of `queryWrite` in `s`, or its error.
fn write_in(s: &mut EngineSession, mut request: Value) -> Result<Value, String> {
    request["op"] = json!("queryWrite");
    request["scene"] = json!(false);
    let a = s.run_value(&request);
    match a["ok"] == true {
        true => Ok(a),
        false => Err(a["error"].as_str().unwrap_or("?").to_string()),
    }
}

/// The change a write query describes over the fixture (`apply: false`: nothing is applied).
fn write(query: &str, prefix: &str) -> Result<Value, String> {
    write_in(&mut session(), json!({"query": query, "idPrefix": prefix}))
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
    // Two matched nodes, three sets each; p0/f0 has no `loc`, so its `SET n.loc = null` counts nothing and adds nothing to the
    // change (Neo4j's rule, owner's decision 2026-12-10): five. The graph equals the hand-written change, which unsets both.
    assert_eq!(answer["counters"]["propertiesSet"], 5);
    assert_eq!(
        answer["change"]["payload"]["unset"]["nodes"],
        json!({"p1/f1": ["loc"]})
    );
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
    assert!(e.contains("more than once"), "{e}");
    // An explicit id with several rows would be created once per row: refused, and not as if MERGE were the remedy.
    let e = write("UNWIND [1, 2] AS i CREATE (:fn {id: 'a'})", "w1").unwrap_err();
    assert!(e.contains("once per row") && !e.contains("MERGE"), "{e}");
}

#[test]
fn nodes_and_relationships_are_separate_id_namespaces() {
    let a = write(
        "MATCH (a {id: 'p0'}) CREATE (n:fn {id: 'same'})-[:calls {id: 'same'}]->(a)",
        "w1",
    )
    .unwrap();
    let mut s = session();
    assert_eq!(apply(&mut s, &a["change"])["ok"], true);
}

#[test]
fn a_set_on_a_created_element_is_a_field_of_the_new_node() {
    for apply_it in [false, true] {
        let mut s = session();
        let a = write_in(
            &mut s,
            json!({"query": "CREATE (n:A {id: 'z'}) SET n.label = 'x', n.kind = 'K', n.parentId = 'p0', n.owner = 'cy'",
                "apply": apply_it, "idPrefix": "w1"}),
        )
        .unwrap();
        let node = &a["change"]["patch"]["nodes"][0];
        assert_eq!(
            (
                node["label"].as_str(),
                node["kind"].as_str(),
                node["parentId"].as_str()
            ),
            (Some("x"), Some("K"), Some("p0")),
            "{a}"
        );
        assert!(a["change"]["patch"].get("changeNodes").is_none(), "{a}");
        if !apply_it {
            assert_eq!(apply(&mut s, &a["change"])["ok"], true);
        }
        let rows = s.run_value(&json!({"op": "query",
            "query": "MATCH (n {id: 'z'}) RETURN n.label, n.kind, n.parentId, n.owner"}));
        assert_eq!(rows["rows"], json!([["x", "K", "p0", "cy"]]), "{rows}");
    }
}

/// `apply: false` answers no change that `apply: true` refuses: the same reason, and nothing changes.
fn refused_alike(query: &str, word: &str) {
    let mut s = session();
    let before = (
        state(&mut s),
        s.run_value(&json!({"op": "summary", "scene": false})),
    );
    let mut errors = Vec::new();
    for apply_it in [false, true] {
        let e = write_in(
            &mut s,
            json!({"query": query, "apply": apply_it, "idPrefix": "w1"}),
        )
        .unwrap_err();
        assert!(e.contains(word), "{query}: {e}");
        errors.push(e);
    }
    assert_eq!(errors[0], errors[1], "{query}");
    assert_eq!(
        (
            state(&mut s),
            s.run_value(&json!({"op": "summary", "scene": false}))
        ),
        before,
        "{query}"
    );
}

#[test]
fn a_change_the_model_refuses_is_refused_by_apply_false_too() {
    // An edge id the store has.
    refused_alike(
        "MATCH (a {id: 'p0'}), (b {id: 'p1'}) CREATE (a)-[:calls {id: 'par1'}]->(b)",
        "par1",
    );
    // A parent that does not exist.
    refused_alike("CREATE (:A {id: 'z', parentId: 'nowhere'})", "nowhere");
    // A parent the same query deletes.
    refused_alike(
        "MATCH (p {id: 'p2/f3'}) CREATE (:A {id: 'z', parentId: 'p2/f3'}) DETACH DELETE p",
        "p2/f3",
    );
    // A containment cycle.
    refused_alike(
        "MATCH (a {id: 'p0'}), (b {id: 'p0/f1'}) SET a.parentId = b.id",
        "ycle",
    );
    // A model key on a relationship is a field, not content.
    refused_alike("MATCH ()-[r {id: 'par1'}]->() SET r.label = 'x'", "label");
    refused_alike("MATCH ()-[r {id: 'par1'}]->() SET r.kind = 'x'", "kind");
    // An edge at a node the query deletes.
    refused_alike(
        "MATCH (a {id: 'p2/f3'}), (b {id: 'p0'}) CREATE (a)-[:calls {id: 'ez'}]->(b) DETACH DELETE a",
        "Missing source: ez",
    );
}

#[test]
fn merge_is_deterministic_and_finds_what_an_earlier_row_made() {
    let q = "UNWIND [1, 1, 2, 3, 2] AS i MERGE (n:fn {rank: i}) ON CREATE SET n.fresh = true ON MATCH SET n.again = i";
    let a = write(q, "w7").unwrap();
    assert_eq!(a, write(q, "w7").unwrap());
    assert_eq!(a["counters"]["nodesCreated"], 3);
    // three creations and two matches: three `rank` in the pattern, three `fresh`, two `again`
    assert_eq!(a["counters"]["propertiesSet"], 8);
    let ids: Vec<&str> = a["change"]["patch"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["w7-n0", "w7-n1", "w7-n2"]);
    // A MERGE that matches changes nothing and does not move the revision.
    let mut s = session();
    let before = whole_of(&mut s);
    let a = write_in(
        &mut s,
        json!({"query": "MERGE (n:fn {id: 'p0/f0'})", "apply": true}),
    )
    .unwrap();
    assert_eq!(a["counters"]["nodesCreated"], 0);
    assert_eq!(whole_of(&mut s), before);
    // A seek is no change of meaning: the same MERGE by a content key finds the node the seek names.
    let a = write(
        "MERGE (n:fn {owner: 'bob'}) ON MATCH SET n.hit = true",
        "w1",
    )
    .unwrap();
    assert_eq!(a["counters"]["nodesCreated"], 0);
    assert_eq!(a["counters"]["propertiesSet"], 1);
}

#[test]
fn an_action_reads_the_merged_element_whatever_it_sets() {
    // The SET targets another element than the merged one: the value is the merged element's, not null (it was, silently).
    let sets = |a: &Value| a["change"]["payload"]["set"].clone();
    let a = write(
        "MATCH (o {id: 'p1/f2'}) MERGE (n {id: 'p1/f1'}) ON MATCH SET o.copy = n.owner",
        "w1",
    )
    .unwrap();
    assert_eq!(a["counters"]["propertiesSet"], 1, "{a}");
    assert_eq!(sets(&a)["nodes"]["p1/f2"]["copy"], "ann", "{a}");
    // A target bound by an earlier MATCH that spans several rows: each row sets its own node.
    let a = write(
        "MATCH (m) WHERE m.id STARTS WITH 'p1/f' MERGE (n {id: 'p1/f1'}) ON MATCH SET m.l = n.loc",
        "w1",
    )
    .unwrap();
    assert_eq!(a["counters"]["propertiesSet"], 4, "{a}");
    for f in 0..4 {
        assert_eq!(sets(&a)["nodes"][format!("p1/f{f}")]["l"], 10, "{a}");
    }
    // A relationship MERGE with a node target reads the relationship's property.
    let a = write(
        "MATCH (a {id: 'p1/f1'}), (b {id: 'p2/f1'}) MERGE (a)-[r:calls {id: 'par1'}]->(b) ON MATCH SET a.x = r.since",
        "w1",
    )
    .unwrap();
    assert_eq!(a["counters"]["propertiesSet"], 1, "{a}");
    assert_eq!(sets(&a)["nodes"]["p1/f1"]["x"], 2020, "{a}");
    // Several matches set the same target in id order: the last one's value stays.
    let a = write(
        "MATCH (o {id: 'p0/f0'}) MERGE (n:fn {owner: 'ann'}) ON MATCH SET o.last = n.loc",
        "w1",
    )
    .unwrap();
    // p0/f0 (no loc: a null, which counts nothing) then p1/f1 (loc 10): one set, the last match's value.
    assert_eq!(a["counters"]["propertiesSet"], 1, "{a}");
    assert_eq!(sets(&a)["nodes"]["p0/f0"]["last"], 10, "{a}");
}

fn whole_of(s: &mut EngineSession) -> (Value, Value) {
    (
        s.run_value(&json!({"op": "export"}))["snapshot"].clone(),
        s.run_value(&json!({"op": "content"})),
    )
}

#[test]
fn what_step_1_refuses_is_named() {
    for (q, word) in [
        ("MERGE (n:fn {id: 'x'}) RETURN n", "after a write"),
        (
            "MERGE (a:fn {id: 'x'})-[:calls]->(b:fn {id: 'y'})",
            "both ends bound",
        ),
        (
            "MATCH (a {id: 'p0'}) MERGE (a)-[:calls]->(b)-[:calls]->(c)",
            "longer than one hop",
        ),
        (
            "MATCH (a {id: 'p0'}) MERGE (n:fn {id: 'x'}) DETACH DELETE a",
            "MERGE and DELETE",
        ),
        ("MERGE (n:fn {kind: 'x'})", "kind"),
        ("MERGE (n:fn {id: null})", "null property"),
        ("MERGE (n:fn {id: 'x'}) ON MATCH SET n = {a: 1}", "SET n = "),
        (
            "MERGE (n:fn {id: 'x'}) ON CREATE SET n.v = n",
            "not the element itself",
        ),
        (
            "MERGE (n:fn {id: 'p0/f0', label: 'other'})",
            "exists already",
        ),
        ("MATCH (n {id: 'p0'}) SET n:Extra", "SET n:Label"),
        ("MATCH (n {id: 'p0'}) SET n += {a: 1}", "SET n = "),
        ("CREATE (n:fn {id: 'x'}) RETURN n", "after a write"),
        ("MATCH (n) CALL { CREATE (:fn) }", "CALL"),
        ("CREATE (:A:B {id: 'x'})", "several labels"),
        ("MATCH (a {id: 'p0'}) SET a.id = 'q'", "id"),
        ("MATCH (n {id: 'p0'}) REMOVE n:Extra", "REMOVE of labels"),
        ("MATCH (n {id: 'p0'}) REMOVE n.id", "REMOVE n.id"),
        ("MATCH (n {id: 'p0'}) REMOVE n.label", "REMOVE n.label"),
        ("MATCH (n {id: 'p0'}) REMOVE n.kind", "REMOVE n.kind"),
        // Refused early: no row has to match.
        ("MATCH (n {id: 'nope'}) REMOVE n.label", "REMOVE n.label"),
    ] {
        let e = write(q, "w1").unwrap_err();
        assert!(e.contains(word), "{q}: {e}");
    }
    // The read path still refuses every write.
    let a = session().run_value(&json!({"op": "query", "query": "CREATE (n:fn {id: 'x'})"}));
    assert_eq!(a["ok"], false, "{a}");
}

/// The ratchet of the write cases of the oracle (`examples/cypher/writes.jsonl`, written by `oracle.py`): it only goes up.
const MIN_WRITE_CASES: usize = 75;

fn oracle_graph(name: &str) -> Value {
    let text =
        std::fs::read_to_string(format!("../../examples/cypher/graphs/{name}.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Reads the whole state of a session as the oracle writes it: nodes, edges and the content of the keys the case names.
fn oracle_state(s: &mut EngineSession, keys: &[String]) -> Value {
    let q = |s: &mut EngineSession, text: &str| {
        let a = s.run_value(&json!({"op": "query", "query": text}));
        assert_eq!(a["ok"], true, "{text}: {a}");
        a["rows"].as_array().unwrap().clone()
    };
    let sorted = |mut rows: Vec<Value>| {
        rows.sort_by_key(|r| r.to_string());
        rows
    };
    let nodes = sorted(q(s, "MATCH (n) RETURN n.id, n.kind, n.label, n.parentId"));
    let edges = sorted(q(s, "MATCH (a)-[r]->(b) RETURN r.id, type(r), a.id, b.id"));
    let mut content = json!({"nodes": {}, "edges": {}});
    for key in keys {
        for (table, pattern, id) in [("nodes", "(n)", "n"), ("edges", "()-[r]->()", "r")] {
            for row in q(
                s,
                &format!("MATCH {pattern} WHERE {id}.{key} IS NOT NULL RETURN {id}.id, {id}.{key}"),
            ) {
                content[table][row[0].as_str().unwrap()][key] = row[1].clone();
            }
        }
    }
    // The weight of a relationship is a field, not content.
    let mut weights = json!({});
    for row in q(
        s,
        "MATCH ()-[r]->() WHERE r.weight IS NOT NULL RETURN r.id, r.weight",
    ) {
        weights[row[0].as_str().unwrap()] = row[1].clone();
    }
    json!({"nodes": nodes, "edges": edges, "content": content, "weights": weights})
}

/// The whole of a session: the snapshot (graph, revision), the content with its revision and the change log's sequence.
fn whole(s: &mut EngineSession) -> (Value, Value) {
    let snapshot = s.run_value(&json!({"op": "export"}));
    assert_eq!(snapshot["ok"], true, "{snapshot}");
    let content = s.run_value(&json!({"op": "content"}));
    assert_eq!(content["ok"], true, "{content}");
    (snapshot["snapshot"].clone(), content)
}

fn oracle_expected(after: &Value) -> Value {
    let sorted = |v: &Value| {
        let mut rows = v.as_array().unwrap().clone();
        rows.sort_by_key(|r| r.to_string());
        Value::Array(rows)
    };
    json!({"nodes": sorted(&after["nodes"]), "edges": sorted(&after["edges"]), "content": after["content"], "weights": after["weights"]})
}

#[test]
fn oracle_write_cases() {
    // Each case of `writes.jsonl` is a query over a fixture graph, the counters Cypher reports and the graph and content
    // that result, all computed by `oracle.py` without a Cypher engine. `apply: true` and `apply: false` followed by the
    // `change` op must both give that state; a case with an error must be refused in the way the oracle names and leave
    // the graph as it was.
    let mut passing = 0;
    for line in include_str!("../../../examples/cypher/writes.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let id = case["id"].as_str().unwrap();
        let fresh = || {
            let mut s = EngineSession::new();
            let a = s.run_value(&json!({"op": "import", "graph": oracle_graph(case["graph"].as_str().unwrap()), "limit": 1000, "scene": false}));
            assert_eq!(a["ok"], true, "{id}: {a}");
            if let Some(p) = case.get("payload") {
                let text = std::fs::read_to_string(format!(
                    "../../examples/cypher/payloads/{}.json",
                    p.as_str().unwrap()
                ))
                .unwrap();
                let set: Value = serde_json::from_str(&text).unwrap();
                let a = s.run_value(&json!({"op": "payload", "set": set, "scene": false}));
                assert_eq!(a["ok"], true, "{id}: {a}");
            }
            s
        };
        let keys: Vec<String> = case
            .get("keys")
            .and_then(|k| k.as_array())
            .map(|k| k.iter().map(|k| k.as_str().unwrap().to_string()).collect())
            .unwrap_or_default();
        let request = |apply: bool| json!({"query": case["query"], "idPrefix": case["idPrefix"], "apply": apply});
        if case.get("error").is_some() {
            let mut s = fresh();
            let before = oracle_state(&mut s, &keys);
            let whole_before = whole(&mut s);
            // The class the oracle names (`unsupported`: the lowering or the executor does not run it; `runtime`: it runs and a
            // value or the graph stops it): the error text starts with `query <class>:`.
            let class = case["error"].as_str().unwrap();
            for apply in [false, true] {
                let e = write_in(&mut s, request(apply)).expect_err(id);
                assert!(
                    e.starts_with(&format!("query {class}:")),
                    "{id}: the oracle names the class {class}, the engine said: {e}"
                );
            }
            assert_eq!(
                oracle_state(&mut s, &keys),
                before,
                "{id}: a refused write changed the graph"
            );
            // Nothing else moved either: the snapshot (revision included), the content and its revision and the sequence.
            assert_eq!(
                whole(&mut s),
                whole_before,
                "{id}: a refused write changed the session"
            );
            passing += 1;
            continue;
        }
        let want = oracle_expected(&case["after"]);
        // apply: true, in one call
        let mut s = fresh();
        let a = write_in(&mut s, request(true)).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(a["counters"], case["counters"], "{id}: counters");
        assert_eq!(
            oracle_state(&mut s, &keys),
            want,
            "{id}: state after apply:true"
        );
        // apply: false, then the change by hand (the write-through path)
        let mut s = fresh();
        let a = write_in(&mut s, request(false)).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(a["counters"], case["counters"], "{id}: counters");
        if a["change"].as_object().is_some_and(|c| !c.is_empty()) {
            assert_eq!(apply(&mut s, &a["change"])["ok"], true, "{id}");
        }
        assert_eq!(
            oracle_state(&mut s, &keys),
            want,
            "{id}: state after the change op"
        );
        passing += 1;
    }
    assert!(
        passing >= MIN_WRITE_CASES,
        "only {passing} write cases pass, the ratchet is {MIN_WRITE_CASES}"
    );
}

#[test]
fn deleted_content_is_cleaned_in_the_same_change_and_a_recreated_id_starts_empty() {
    let mut s = session();
    // p1 holds f1 and f2 with content; its subtree and the edge par1 (content `since`) go with it.
    let del = write_in(
        &mut s,
        json!({"query": "MATCH (n {id: 'p1'}) SET n.late = 1 DETACH DELETE n", "apply": true}),
    )
    .unwrap();
    assert_eq!(del["applied"], true);
    assert_eq!(del["counters"]["nodesDeleted"], 5);
    // The set on a node the same query removes was counted (as Cypher does) and leaves nothing behind.
    assert_eq!(del["counters"]["propertiesSet"], 1);
    let c = s.run_value(&json!({"op": "content"}));
    assert_eq!(c["ok"], true, "{c}");
    let text = c.to_string();
    for gone in ["p1/f1", "p1/f2", "par1", "\"late\"", "bob"] {
        assert!(!text.contains(gone), "{gone} stays in the content: {text}");
    }
    assert!(text.contains("p0/f0"), "{text}");
    // The same id again starts with nothing.
    let create = json!({"patch": {"nodes": [{"id": "p1/f1", "kind": "fn", "label": "again"}]}});
    assert_eq!(apply(&mut s, &create)["ok"], true);
    let a = s.run_value(
        &json!({"op": "query", "query": "MATCH (n {id: 'p1/f1'}) RETURN n.owner, n.loc"}),
    );
    assert_eq!(a["rows"], json!([[null, null]]), "{a}");
    // `apply: false` carries the cleanup in its change, for a host that applies it later.
    let mut t = session();
    let a = write_in(
        &mut t,
        json!({"query": "MATCH (n {id: 'p0/f0'}) DETACH DELETE n"}),
    )
    .unwrap();
    assert_eq!(
        a["change"]["payload"]["unset"]["nodes"],
        json!({"p0/f0": ["owner"]}),
        "{a}"
    );
}

#[test]
fn apply_true_is_one_change_one_revision_one_log_group() {
    let mut s = session();
    let seq = s.run_value(&json!({"op": "changesSince", "sequence": 0}))["sequence"]
        .as_u64()
        .unwrap();
    let revision = s.run_value(&json!({"op": "change", "scene": false,
        "payload": {"set": {"nodes": {"p0/f0": {"touched": true}}}}}))["revision"]
        .clone();
    let seq = seq + 1;
    let a = write_in(
        &mut s,
        json!({"apply": true, "expectedSequence": seq, "query":
            "MATCH (a {id: 'p0/f1'}) \
             CREATE (n:fn {id: 'new1', label: 'New', parentId: 'p0', owner: 'cy'})-[:calls {id: 'enew', weight: 3}]->(a) \
             SET a.rank = 1"}),
    )
    .unwrap();
    assert_eq!(a["applied"], true, "{a}");
    assert_eq!(
        a["revision"].as_u64().unwrap(),
        revision.as_u64().unwrap() + 1
    );
    assert_eq!(a["sequence"].as_u64().unwrap(), seq + 1);
    assert_eq!(a["counters"]["nodesCreated"], 1);
    assert_eq!(a["counters"]["relationshipsCreated"], 1);
    assert_eq!(a["counters"]["propertiesSet"], 7);
    let log = s.run_value(&json!({"op": "changesSince", "sequence": seq}));
    let groups = log["changes"].as_array().unwrap();
    assert_eq!(groups.len(), 1, "{log}");
    assert!(groups[0].get("patch").is_some() && groups[0].get("payload").is_some());
    // Equal to the hand-written change.
    let mut by_hand = session();
    by_hand.run_value(&json!({"op": "change", "scene": false,
        "payload": {"set": {"nodes": {"p0/f0": {"touched": true}}}}}));
    let h = by_hand.run_value(&json!({"op": "change", "scene": false,
        "patch": {"nodes": [{"id": "new1", "kind": "fn", "label": "New", "parentId": "p0"}],
                  "edges": [{"id": "enew", "kind": "calls", "source": "new1", "target": "p0/f1", "weight": 3}]},
        "payload": {"set": {"nodes": {"new1": {"owner": "cy"}, "p0/f1": {"rank": 1}}}}}));
    assert_eq!(h["ok"], true, "{h}");
    assert_eq!(state(&mut s), state(&mut by_hand));
    let w = s.run_value(
        &json!({"op": "query", "query": "MATCH ()-[r {id: 'enew'}]->() RETURN r.weight"}),
    );
    assert_eq!(w["rows"], json!([[3]]), "{w}");
}

#[test]
fn apply_true_is_atomic_when_the_engine_refuses_the_change() {
    let mut s = session();
    let before = state(&mut s);
    let seq = s.run_value(&json!({"op": "changesSince", "sequence": 0}))["sequence"].clone();
    let e = write_in(
        &mut s,
        json!({"apply": true, "query":
            "CREATE (:fn {id: 'ok1', owner: 'x'}), (:fn {id: 'bad', parentId: 'nowhere', owner: 'x'})"}),
    )
    .unwrap_err();
    assert!(!e.is_empty());
    assert_eq!(state(&mut s), before);
    assert_eq!(
        s.run_value(&json!({"op": "changesSince", "sequence": 0}))["sequence"],
        seq
    );
    let a =
        s.run_value(&json!({"op": "query", "query": "MATCH (n) WHERE n.owner = 'x' RETURN n.id"}));
    assert_eq!(a["rows"], json!([]), "{a}");
}

#[test]
fn the_token_is_the_sequence_and_a_stale_one_is_refused_never_applied() {
    let mut s = session();
    let described = write_in(
        &mut s,
        json!({"query": "CREATE (:fn {id: 'z', label: 'Z'})"}),
    )
    .unwrap();
    assert_eq!(described["applied"], false);
    let token = described["sequence"].as_u64().unwrap();
    // Another writer (a content-only change moves the sequence, not the revision).
    let other = s.run_value(&json!({"op": "payload", "set": {"nodes": {"p0/f0": {"x": 1}}}}));
    assert_eq!(other["ok"], true, "{other}");
    let before = state(&mut s);
    // Both ways to apply with the old token are refused.
    let mut late = json!({"op": "change", "scene": false, "expectedSequence": token});
    late["patch"] = described["change"]["patch"].clone();
    let refused = s.run_value(&late);
    assert!(
        refused["error"].as_str().unwrap().contains("Stale"),
        "{refused}"
    );
    let e = write_in(
        &mut s,
        json!({"apply": true, "expectedSequence": token, "query": "CREATE (:fn {id: 'z'})"}),
    )
    .unwrap_err();
    assert!(e.contains("Stale"), "{e}");
    let e = write_in(
        &mut s,
        json!({"expectedRevision": 99, "query": "CREATE (:fn {id: 'z'})"}),
    )
    .unwrap_err();
    assert!(e.contains("Stale"), "{e}");
    assert_eq!(state(&mut s), before);
    // The current token applies.
    let now = s.run_value(&json!({"op": "changesSince", "sequence": 0}))["sequence"].clone();
    late["expectedSequence"] = now;
    assert_eq!(s.run_value(&late)["ok"], true);
}

#[test]
fn cycles_self_loops_and_parallel_edges_keep_their_direction() {
    let mut s = session();
    let a = write_in(
        &mut s,
        json!({"apply": true, "query":
            "MATCH (a {id: 'p0/f3'}), (b {id: 'p0/f0'}) \
             CREATE (a)-[:calls {id: 'back'}]->(b), (a)-[:calls {id: 'loop2'}]->(a), \
                    (b)-[:calls {id: 'dup1'}]->(a), (b)-[:calls {id: 'dup2'}]->(a)"}),
    )
    .unwrap();
    assert_eq!(a["counters"]["relationshipsCreated"], 4);
    let rows = |s: &mut EngineSession, id: &str| {
        s.run_value(&json!({"op": "query", "query":
            format!("MATCH (a)-[r {{id: '{id}'}}]->(b) RETURN a.id, b.id")}))["rows"]
            .clone()
    };
    assert_eq!(rows(&mut s, "back"), json!([["p0/f3", "p0/f0"]]));
    assert_eq!(rows(&mut s, "loop2"), json!([["p0/f3", "p0/f3"]]));
    assert_eq!(rows(&mut s, "dup1"), json!([["p0/f0", "p0/f3"]]));
    assert_eq!(rows(&mut s, "dup2"), json!([["p0/f0", "p0/f3"]]));
    // Deleting one of two parallel edges and a self-loop leaves the rest.
    let d = write_in(
        &mut s,
        json!({"apply": true, "query": "MATCH ()-[r]->() WHERE r.id IN ['dup1', 'loop'] DELETE r"}),
    )
    .unwrap();
    assert_eq!(d["counters"]["relationshipsDeleted"], 2);
    assert_eq!(rows(&mut s, "dup1"), json!([]));
    assert_eq!(rows(&mut s, "dup2"), json!([["p0/f0", "p0/f3"]]));
    assert_eq!(rows(&mut s, "loop"), json!([]));
    // Deleting the node that has the self-loop takes it along; the counters count it once.
    let d = write_in(
        &mut s,
        json!({"apply": true, "query": "MATCH (n {id: 'p0/f3'}) DETACH DELETE n"}),
    )
    .unwrap();
    assert_eq!(d["counters"]["nodesDeleted"], 1);
    assert_eq!(rows(&mut s, "loop2"), json!([]));
    assert_eq!(rows(&mut s, "back"), json!([]));
}

#[test]
fn created_ids_default_to_the_sequence_and_are_the_same_in_every_session() {
    let q = json!({"query": "UNWIND [1, 2] AS i CREATE (:fn {label: 'x'})-[:calls]->(:fn)"});
    let a = write_in(&mut session(), q.clone()).unwrap();
    let b = write_in(&mut session(), q.clone()).unwrap();
    assert_eq!(a, b);
    let seq = a["sequence"].as_u64().unwrap();
    let nodes: Vec<&str> = a["change"]["patch"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        nodes,
        [
            format!("w{seq}-n0"),
            format!("w{seq}-n1"),
            format!("w{seq}-n2"),
            format!("w{seq}-n3")
        ]
    );
    let edges: Vec<&str> = a["change"]["patch"]["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    assert_eq!(edges, [format!("w{seq}-e0"), format!("w{seq}-e1")]);
    // Applying the answer's change and running the query again at the new sequence gives other ids, never a clash.
    let mut s = session();
    write_in(
        &mut s,
        json!({"query": "UNWIND [1, 2] AS i CREATE (:fn {label: 'x'})", "apply": true}),
    )
    .unwrap();
    write_in(
        &mut s,
        json!({"query": "UNWIND [1, 2] AS i CREATE (:fn {label: 'x'})", "apply": true}),
    )
    .unwrap();
}

#[test]
fn a_null_apply_is_false_without_a_session_too() {
    let mut s = session();
    let snapshot = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
    for apply in [json!(null), json!(false)] {
        let a = arqlet_runtime::query::write_response(
            &json!({"op": "queryWrite", "snapshot": snapshot,
            "query": "CREATE (:fn {id: 'z'})", "apply": apply}),
        );
        assert_eq!(a["ok"], true, "{a}");
    }
}

#[test]
fn a_query_that_describes_too_many_writes_is_refused_before_any_change() {
    let mut s = session();
    let q = "UNWIND [1, 2, 3, 4, 5, 6] AS i CREATE (:fn {label: 'x'})";
    let e = write_in(&mut s, json!({"query": q, "maxWrites": 5})).unwrap_err();
    assert!(
        e.contains("maxWrites") && e.starts_with("query limit"),
        "{e}"
    );
    assert!(write_in(&mut s, json!({"query": q, "maxWrites": 6})).is_ok());
    // A cascading delete counts what goes.
    let e = write_in(
        &mut s,
        json!({"query": "MATCH (n {id: 'p0'}) DETACH DELETE n", "maxWrites": 3}),
    )
    .unwrap_err();
    assert!(e.contains("maxWrites"), "{e}");
}

#[test]
fn fields_null_and_what_the_request_may_not_say() {
    // `parentId: null` creates at the top level; `weight` is an edge field; a node cannot have a weight.
    let a = write(
        "MATCH (a {id: 'p0'}) CREATE (:fn {id: 'top', parentId: null}), (a)-[:calls {id: 'ew', weight: 2}]->(a)",
        "w1",
    )
    .unwrap();
    assert!(a["change"]["patch"]["nodes"][0].get("parentId").is_none());
    assert_eq!(a["change"]["patch"]["edges"][0]["weight"], 2);
    for (q, word) in [
        ("CREATE (:fn {id: 'x', weight: 2})", "weight"),
        (
            "MATCH (a {id: 'p0'}) CREATE (a)-[:calls {weight: 0}]->(a)",
            "weight",
        ),
        (
            "MATCH (a {id: 'p0'}) CREATE (a)-[:calls {parentId: 'p0'}]->(a)",
            "parentId",
        ),
        ("CREATE (:fn {id: 5})", "string"),
    ] {
        let e = write(q, "w1").unwrap_err();
        assert!(e.contains(word), "{q}: {e}");
    }
    let mut s = session();
    let e = write_in(&mut s, json!({"query": "CREATE (:fn)", "apply": "yes"})).unwrap_err();
    assert!(e.contains("apply"), "{e}");
    let e = write_in(&mut s, json!({"query": "CREATE (:fn)", "view": true})).unwrap_err();
    assert!(e.contains("view"), "{e}");
    let e = write_in(&mut s, json!({"query": "CREATE (:fn)", "idPrefix": 3})).unwrap_err();
    assert!(e.contains("idPrefix"), "{e}");
}

#[test]
fn a_write_that_matches_nothing_applies_nothing_and_moves_nothing() {
    let mut s = session();
    let before = s.run_value(&json!({"op": "changesSince", "sequence": 0}))["sequence"].clone();
    let a = write_in(
        &mut s,
        json!({"apply": true, "query": "MATCH (n {id: 'nobody'}) SET n.x = 1"}),
    )
    .unwrap();
    assert_eq!(a["applied"], false, "{a}");
    assert_eq!(a["counters"]["propertiesSet"], 0);
    assert_eq!(a["sequence"], before);
}

#[test]
fn stateless_dispatch_answers_the_change_and_cannot_apply() {
    let mut s = session();
    let snapshot = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
    let request = json!({"op": "queryWrite", "query": "MATCH (n {id: 'p0/f0'}) SET n.rank = 4",
        "snapshot": snapshot, "content": content()});
    let a: Value = serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap();
    assert_eq!(a["ok"], true, "{a}");
    let in_session = write_in(
        &mut s,
        json!({"query": "MATCH (n {id: 'p0/f0'}) SET n.rank = 4"}),
    )
    .unwrap();
    assert_eq!(a["change"], in_session["change"]);
    assert_eq!(a["counters"], in_session["counters"]);
    let mut apply = request.clone();
    apply["apply"] = json!(true);
    let r: Value = serde_json::from_str(&arqlet_runtime::dispatch(&apply.to_string())).unwrap();
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("session"), "{r}");
}

#[test]
fn a_shared_source_takes_it_as_a_write_and_views_refuse_it() {
    use arqlet_runtime::shared_views::SharedViewStore;
    let store = SharedViewStore::default();
    let parse = |t: String| -> Value { serde_json::from_str(&t).unwrap() };
    let opened = parse(store.open_source(&json!({"graph": graph()}).to_string()));
    assert_eq!(opened["ok"], true, "{opened}");
    let source = opened["source"].as_u64().unwrap();
    let view = parse(store.open_view(source, &json!({"limit": 1000}).to_string()));
    let view = view["view"].as_u64().unwrap();
    let run = |request: Value| parse(store.source_run(source, &request.to_string()));
    // Described only: no revision published.
    let a = run(json!({"op": "queryWrite", "query": "CREATE (:fn {id: 'z', label: 'Z'})"}));
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(a["applied"], false);
    assert_eq!(a["sourceRevision"], 1);
    assert_eq!(a["graphChanged"], false);
    // Applied: the next source revision.
    let a = run(
        json!({"op": "queryWrite", "apply": true, "expectedSourceRevision": 1,
        "query": "CREATE (:fn {id: 'z', label: 'Z'})"}),
    );
    assert_eq!(a["applied"], true, "{a}");
    assert_eq!(a["sourceRevision"], 2);
    assert_eq!(a["graphChanged"], true);
    // A stale token is refused, never applied.
    let a = run(
        json!({"op": "queryWrite", "apply": true, "expectedSourceRevision": 1,
        "query": "CREATE (:fn {id: 'y'})"}),
    );
    assert_eq!(a["ok"], false, "{a}");
    assert!(a["error"].as_str().unwrap().contains("Stale"), "{a}");
    // Content only: the revision moves, the graph does not.
    let a = run(
        json!({"op": "queryWrite", "apply": true, "query": "MATCH (n {id: 'p0/f0'}) SET n.rank = 2"}),
    );
    assert_eq!(a["sourceRevision"], 3, "{a}");
    assert_eq!(a["graphChanged"], false);
    // A view belongs to the source's writes.
    let v = parse(store.view_run(
        view,
        &json!({"op": "queryWrite", "query": "CREATE (:fn)"}).to_string(),
    ));
    assert_eq!(v["ok"], false, "{v}");
    assert!(v["error"].as_str().unwrap().contains("source"), "{v}");
    // The source reads what it wrote.
    let r = parse(store.source_read(
        source,
        &json!({"op": "query", "query": "MATCH (n {id: 'z'}) RETURN n.label"}).to_string(),
    ));
    assert_eq!(r["rows"], json!([["Z"]]), "{r}");
}

#[test]
fn everything_else_the_guard_cannot_run_is_refused_with_its_name_and_nothing_is_applied() {
    let mut s = session();
    let before = state(&mut s);
    for (q, word) in [
        ("FOREACH (x IN [1] | CREATE (:fn {id: 'f'}))", "FOREACH"),
        (
            "LOAD CSV FROM 'file:///x.csv' AS r CREATE (:fn {id: r[0]})",
            "LOAD CSV",
        ),
        (
            "CREATE (:fn {id: 'a'}) UNION CREATE (:fn {id: 'b'})",
            "UNION",
        ),
        (
            "CALL db.labels() YIELD label CREATE (:fn {id: label})",
            "CALL",
        ),
        ("MATCH (n {id: 'p0'}) DELETE n.owner", "variable"),
        (
            "CREATE p = (:fn {id: 'a'})-[:calls]->(:fn {id: 'b'})",
            "path",
        ),
        (
            "MATCH (a {id: 'p0'}) CREATE (a)-[:calls|uses]->(a)",
            "one type",
        ),
        ("MATCH (a {id: 'p0'}) CREATE (a)-[:calls]-(a)", "direction"),
        (
            "MATCH (a {id: 'p0'}) CREATE (a)-[:calls*2]->(a)",
            "variable-length",
        ),
        // A read after a write, or a write after one that reads what the first made: step 1 has one part.
        (
            "CREATE (n:fn {id: 'x'}) WITH n MATCH (m) SET m.k = 1",
            "WITH",
        ),
        (
            "MATCH (n {id: 'p0'}) SET n.k = 1 WITH n MATCH (m) RETURN m",
            "WITH",
        ),
        ("MATCH (n) REMOVE n:Extra", "REMOVE"),
        ("MATCH (n {id: 'p0'}) SET n = {a: 1}", "SET n = "),
        ("MATCH (n) RETURN n", "no CREATE"),
    ] {
        let e = write_in(&mut s, json!({"query": q, "apply": true})).unwrap_err();
        assert!(e.contains(word), "{q}: {e}");
    }
    assert_eq!(state(&mut s), before);
}

#[test]
fn a_merge_scan_is_metered_by_max_steps_and_a_cancelled_one_stops_and_changes_nothing() {
    use arqlet_runtime::guard::{self, CancelFlag};
    use std::sync::atomic::Ordering;
    // No seek helps a content key without a label: every row scans, and the nodes the statement made are scanned too.
    let q = "UNWIND $xs AS i MERGE (n {rank: i}) ON CREATE SET n.fresh = true";
    let xs = || (1..=300).collect::<Vec<i64>>();
    let mut s = session();
    let before = whole_of(&mut s);
    // Within the default budget it runs.
    let a = write_in(
        &mut s,
        json!({"query": q, "params": {"xs": xs()}, "apply": false}),
    )
    .unwrap();
    assert_eq!(a["counters"]["nodesCreated"], 300);
    // Over the budget: the same class of error as a read that runs out of steps, and nothing applied.
    let e = write_in(
        &mut s,
        json!({"query": q, "params": {"xs": xs()}, "apply": true, "maxSteps": 2000}),
    )
    .unwrap_err();
    assert!(
        e.contains("query limit") && e.contains("work budget"),
        "{e}"
    );
    assert_eq!(whole_of(&mut s), before);
    let read = s.run_value(
        &json!({"op": "query", "query": "MATCH (a), (b), (c) RETURN count(*)", "maxSteps": 500}),
    );
    assert_eq!(read["ok"], false, "{read}");
    assert!(
        read["error"].as_str().unwrap().contains("query limit"),
        "{read}"
    );
    // The same MERGE over relationships.
    let e = write_in(
        &mut s,
        json!({"query": "MATCH (a {id: 'p1/f1'}), (b {id: 'p2/f1'}) UNWIND $xs AS i MERGE (a)-[:calls {w: i}]->(b)", "params": {"xs": xs()}, "apply": true, "maxSteps": 600}),
    )
    .unwrap_err();
    assert!(
        e.contains("query limit") && e.contains("work budget"),
        "{e}"
    );
    assert_eq!(whole_of(&mut s), before);
    // Cancelled: the flag is checked between rows.
    let flag: CancelFlag = Default::default();
    flag.store(true, Ordering::Relaxed);
    let ask = json!({"op": "queryWrite", "query": q, "apply": true, "params": {"xs": xs()}, "scene": false});
    let a = guard::scope(Some(flag), || s.run_value(&ask));
    assert_eq!(a["ok"], false, "{a}");
    assert!(a["error"].as_str().unwrap().ends_with("cancelled"), "{a}");
    assert_eq!(whole_of(&mut s), before);
}
