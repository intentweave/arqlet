//! ADR 0055 L5 (criterion 8 of #726, #1028), provisional: a layered (or pack, organic) lens on a scope session demands what it
//! lacks, and after the blocks answers what the same lens answers on a full-graph session. Requests and answers through
//! `dispatch` sessions; the expected answer is that of an independent full-graph session (with `subgraph` of the same lens;
//! without it, of the graph induced on the scope's members and the group nodes, built by this file).
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub(crate) fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

pub(crate) fn node(id: &str, kind: &str, parent: Option<&str>) -> Value {
    let mut n = json!({"id": id, "kind": kind, "label": format!("label {id}")});
    if let Some(p) = parent {
        n["parentId"] = json!(p);
    }
    n
}

pub(crate) fn edge(id: &str, kind: &str, s: &str, t: &str) -> Value {
    json!({"id": id, "kind": kind, "source": s, "target": t})
}

/// Persons with a cycle (p1 p2 p3), parallel edges, self-loops and a person with two employers; a team that contains two persons;
/// institutions tied to each other; an edge to a node the store lacks.
pub(crate) fn graph() -> Value {
    let mut i1 = node("i1", "institution", None);
    i1["shape"] = json!("circle");
    json!({
        "nodes": [
            node("team", "team", None), node("p1", "person", Some("team")), node("p2", "person", Some("team")),
            node("p3", "person", None), node("p4", "person", None), node("p5", "person", None), node("p6", "person", None),
            i1, node("i2", "institution", None), node("i3", "institution", None),
        ],
        "edges": [
            edge("c12", "cites", "p1", "p2"), edge("c12b", "cites", "p1", "p2"), edge("c23", "cites", "p2", "p3"),
            edge("c31", "cites", "p3", "p1"), edge("c11", "cites", "p1", "p1"), edge("c34", "cites", "p3", "p4"),
            edge("c45", "cites", "p4", "p5"), edge("c56", "cites", "p5", "p6"),
            edge("w1", "worksAt", "p1", "i1"), edge("w1b", "worksAt", "p1", "i2"), edge("w2", "worksAt", "p2", "i1"),
            edge("w3", "worksAt", "p3", "i2"), edge("w4", "worksAt", "p4", "i3"), edge("w5", "worksAt", "p5", "i3"),
            edge("i12", "partOf", "i1", "i2"), edge("i11", "partOf", "i1", "i1"),
            edge("ghost", "cites", "p2", "nowhere"),
        ]
    })
}

/// The graph without the edge a full session cannot import (the store declares `nowhere` missing).
pub(crate) fn importable() -> Value {
    let mut g = graph();
    g["edges"]
        .as_array_mut()
        .unwrap()
        .retain(|e| e["id"] != "ghost");
    g
}

pub(crate) fn session_of(g: Value) -> EngineSession {
    let mut s = EngineSession::default();
    let a = s.run_value(&json!({"op": "import", "graph": g, "limit": 100, "scene": false}));
    assert_eq!(a["ok"], true, "{a}");
    s
}

/// The graph induced on `ids` (what a full session would hold if those were all nodes), nodes and edges ordered by id.
pub(crate) fn induced(ids: &[&str]) -> Value {
    let g = importable();
    let has = |v: &Value| v.as_str().is_some_and(|i| ids.contains(&i));
    let mut nodes: Vec<Value> = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| has(&n["id"]))
        .cloned()
        .collect();
    for n in &mut nodes {
        if !n["parentId"].is_null() && !has(&n["parentId"]) {
            n.as_object_mut().unwrap().remove("parentId");
        }
    }
    let mut edges: Vec<Value> = g["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| has(&e["source"]) && has(&e["target"]))
        .cloned()
        .collect();
    nodes.sort_by_key(|n| n["id"].as_str().unwrap().to_string());
    edges.sort_by_key(|n| n["id"].as_str().unwrap().to_string());
    json!({"nodes": nodes, "edges": edges})
}

pub(crate) fn load(demand: &Value) -> Vec<Value> {
    let answer = call(
        json!({"op": "referenceBlocks", "graph": graph(), "revision": 7, "demands": demand["blocks"]}),
    );
    assert_eq!(answer["ok"], true, "{answer}");
    answer["blocks"].as_array().unwrap().clone()
}

/// A scope session opened on `scope` against the store `graph()` at revision 7.
pub(crate) fn scope_session(scope: Value) -> EngineSession {
    let mut s = EngineSession::default();
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let answer = s.run_value(
            &json!({"op": "openScope", "open": true, "revision": 7, "blocks": blocks, "round": round, "scope": scope}),
        );
        if answer["error"] == "demand" {
            blocks.extend(load(&answer["demand"]));
            continue;
        }
        assert_eq!(answer["ok"], true, "{answer}");
        return s;
    }
    panic!("the scope never opened");
}

pub(crate) fn seed(anchors: &[&str]) -> EngineSession {
    scope_session(json!({"kind": "neighbourhood", "anchors": anchors, "hops": 0}))
}

pub(crate) fn relation() -> Value {
    json!({"by": {"relation": "worksAt", "container": "target"}})
}

pub(crate) fn layered(extra: Value) -> Value {
    let mut lens = json!({"grouping": [relation()], "render": {"strategy": "layered"}});
    lens.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    lens
}

pub(crate) fn hops(n: u64) -> Value {
    json!({"seeds": {"subtree": "p1"}, "expand": {"hops": n, "direction": "out"}})
}

pub(crate) struct Run {
    pub(crate) answer: Value,
    /// The ids each round asked for.
    pub(crate) rounds: Vec<Vec<String>>,
    /// All blocks the host loaded.
    pub(crate) blocks: Vec<Value>,
}

/// The host's loop: answers every demand until the lens answers. No block is asked for twice and a partial answer says so.
pub(crate) fn demand_loop(s: &mut EngineSession, request: Value, reverse: bool) -> Run {
    let mut blocks: Vec<Value> = Vec::new();
    let mut rounds: Vec<Vec<String>> = Vec::new();
    let mut asked = BTreeSet::new();
    for round in 0..30 {
        let mut r = request.clone();
        let mut sent = blocks.clone();
        if reverse {
            sent.reverse();
        }
        r["blocks"] = json!(sent);
        r["round"] = json!(round);
        r["storeRevision"] = json!(7);
        let answer = s.run_value(&r);
        if answer["error"] != "demand" {
            return Run {
                answer,
                rounds,
                blocks,
            };
        }
        assert_eq!(answer["ok"], false, "{answer}");
        assert_eq!(answer["demand"]["round"], round + 1, "{answer}");
        assert_eq!(answer["completeness"]["complete"], false, "{answer}");
        assert_eq!(answer["completeness"]["reason"], "demand", "{answer}");
        for key in ["scene", "snapshot", "groups"] {
            assert!(
                answer.get(key).is_none(),
                "a demand draws nothing: {answer}"
            );
        }
        let mut ids = Vec::new();
        for block in answer["demand"]["blocks"].as_array().unwrap() {
            assert_eq!(block["on"], "adjacency", "{answer}");
            for id in block["ids"].as_array().unwrap() {
                let id = id.as_str().unwrap().to_string();
                assert!(
                    asked.insert((id.clone(), block["children"] == true)),
                    "{id} was demanded twice"
                );
                ids.push(id);
            }
        }
        rounds.push(ids);
        blocks.extend(load(&answer["demand"]));
    }
    panic!("the lens never completed");
}

/// What two sessions must agree on: the answer without the session's counters and the coverage record.
pub(crate) fn drawn(answer: &Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    let mut a = answer.clone();
    let map = a.as_object_mut().unwrap();
    for key in [
        "revision",
        "layoutVersion",
        "lensVersion",
        "completeness",
        "view",
    ] {
        map.remove(key);
    }
    // The snapshot counters of the scene are the session's.
    if let Some(scene) = map.get_mut("scene").and_then(Value::as_object_mut) {
        scene.remove("revision");
        scene.remove("layoutVersion");
    }
    a
}

pub(crate) fn full_answer(mut full: EngineSession, lens: &Value) -> Value {
    full.run_value(&json!({"op": "lens", "lens": lens}))
}

pub(crate) fn request(lens: &Value) -> Value {
    json!({"op": "lens", "lens": lens})
}

/// The lens of criterion 8: only p1 resident; the demand names the group nodes of its relation, and then the answer is that of the
/// full graph over the members and their group nodes.
#[test]
fn a_relation_grouping_demands_the_group_nodes() {
    let lens = layered(json!({}));
    let mut s = seed(&["p1"]);
    let run = demand_loop(&mut s, request(&lens), false);
    assert_eq!(run.rounds, [["i1", "i2"]]);
    assert_eq!(
        drawn(&run.answer),
        drawn(&full_answer(
            session_of(induced(&["p1", "i1", "i2"])),
            &lens
        ))
    );
    // The lens covers the session's scope only, and says so.
    let c = &run.answer["completeness"];
    assert_eq!(c["complete"], false, "{c}");
    assert_eq!(c["reason"], "scope", "{c}");
    assert_eq!(c["storeRevision"], 7, "{c}");
}

/// The members of a `subgraph` are demanded level by level until the lens is that of the full graph.
#[test]
fn a_subgraph_demands_its_members_over_several_rounds() {
    for n in 0..=3 {
        let lens = layered(json!({"subgraph": hops(n)}));
        let expected = full_answer(session_of(importable()), &lens);
        // The seed's children are certified first (the session certifies none), then one round per level, also when the seed or
        // a level is resident in part.
        for anchor in ["p1", "p6"] {
            for reverse in [false, true] {
                let mut s = seed(&[anchor]);
                let run = demand_loop(&mut s, request(&lens), reverse);
                if n == 0 {
                    // The seed alone has no edge of the relation: the refusal of the full graph.
                    assert_eq!(run.answer["ok"], false, "{}", run.answer);
                    assert_eq!(run.answer["error"], expected["error"]);
                } else {
                    assert_eq!(
                        drawn(&run.answer),
                        drawn(&expected),
                        "hops {n} from {anchor}"
                    );
                    assert_eq!(run.answer["completeness"]["complete"], true);
                }
                assert_eq!(
                    run.rounds.len(),
                    n as usize + 1,
                    "hops {n}: {:?}",
                    run.rounds
                );
            }
        }
    }
}

#[test]
fn a_subtree_seed_demands_the_certified_children() {
    let lens = json!({"subgraph": {"seeds": {"subtree": "team"}, "expand": {"hops": 1}},
        "grouping": [{"by": "kind"}], "render": {"strategy": "layered"}});
    let expected = drawn(&full_answer(session_of(importable()), &lens));
    let mut s = seed(&["p6"]);
    let run = demand_loop(&mut s, request(&lens), false);
    assert_eq!(drawn(&run.answer), expected);
    assert!(run.rounds.len() >= 2, "{:?}", run.rounds);
}

#[test]
fn every_rendering_answers_as_on_the_full_graph() {
    let renders = [
        json!({"strategy": "layered", "as": "containers"}),
        json!({"strategy": "layered", "as": "lanes"}),
        json!({"strategy": "layered", "as": "bus"}),
        json!({"strategy": "pack"}),
        json!({"strategy": "organic"}),
        json!({"strategy": "organic", "as": "scene"}),
    ];
    for render in renders {
        let lens = layered(json!({"subgraph": hops(3), "render": render}));
        let expected = drawn(&full_answer(session_of(importable()), &lens));
        let mut s = seed(&["p1"]);
        for threads in [1, 4] {
            let mut r = request(&lens);
            r["threads"] = json!(threads);
            let run = demand_loop(&mut s, r, false);
            assert_eq!(drawn(&run.answer), expected, "{render} threads {threads}");
        }
    }
}

/// A store that does not have a seed: the refusal of the full graph, not an endless demand.
#[test]
fn an_absent_seed_is_refused_as_on_the_full_graph() {
    let lens = layered(json!({"subgraph": {"seeds": {"subtree": "nobody"}}}));
    let full = full_answer(session_of(importable()), &lens);
    let mut s = seed(&["p1"]);
    let run = demand_loop(&mut s, request(&lens), false);
    assert_eq!(run.rounds, [["nobody"]]);
    assert_eq!(run.answer["ok"], false);
    assert_eq!(run.answer["error"], full["error"]);
}

/// The blocks are not merged into the session: a block the host no longer sends is asked again, and nothing else; a member that
/// was evicted from the session is no member of the lens.
#[test]
fn an_evicted_block_is_demanded_again() {
    let lens = layered(json!({}));
    let mut s = seed(&["p2"]);
    let mut blocks: Vec<Value> = Vec::new();
    loop {
        let a = s.run_value(&json!({"op": "expandScope", "blocks": blocks, "storeRevision": 7}));
        if a["error"] != "demand" {
            assert_eq!(a["ok"], true, "{a}");
            break;
        }
        blocks.extend(load(&a["demand"]));
    }
    // i1 is a member by the expansion; i2 is only a group node.
    let run = demand_loop(&mut s, request(&lens), false);
    assert_eq!(run.rounds, [["i2"]]);
    assert_eq!(
        drawn(&run.answer),
        drawn(&full_answer(
            session_of(induced(&["p1", "p2", "p3", "i1", "i2"])),
            &lens
        ))
    );
    let again = s.run_value(&request(&lens));
    assert_eq!(again["error"], "demand", "{again}");
    assert_eq!(again["demand"]["blocks"][0]["ids"], json!(["i2"]));

    let evicted = s.run_value(&json!({"op": "evictScope", "drop": ["p1"]}));
    assert_eq!(evicted["ok"], true, "{evicted}");
    let mut r = request(&lens);
    r["blocks"] = json!(run.blocks);
    assert_eq!(
        drawn(&s.run_value(&r)),
        drawn(&full_answer(
            session_of(induced(&["p2", "p3", "i1", "i2"])),
            &lens
        ))
    );
}

/// An expansion of the scope changes the source: the lens view falls behind and answers the new scope when asked again.
#[test]
fn a_toggle_of_the_drawn_view_needs_no_blocks() {
    let lens = layered(json!({"subgraph": hops(2)}));
    let mut s = seed(&["p1"]);
    let run = demand_loop(&mut s, request(&lens), false);
    let group = run.answer["groups"][0]["id"].clone();
    let shut = s.run_value(&json!({"op": "lens", "toggle": group}));
    let mut full = session_of(importable());
    full.run_value(&request(&lens));
    let expected = full.run_value(&json!({"op": "lens", "toggle": group}));
    assert_eq!(drawn(&shut)["scene"], drawn(&expected)["scene"]);
}

#[test]
fn a_named_view_demands_the_same_and_the_union_counts_its_members() {
    let lens = layered(json!({"subgraph": hops(2)}));
    let mut s = seed(&["p1"]);
    let mut r = request(&lens);
    r["view"] = json!("a");
    let run = demand_loop(&mut s, r, false);
    assert_eq!(run.answer["ok"], true, "{}", run.answer);
    assert_eq!(run.answer["view"], "a");
    let memory = s.run_value(&json!({"op": "memory"}));
    let mut full = session_of(importable());
    full.run_value(&json!({"op": "lens", "lens": lens, "view": "a"}));
    let expected = full.run_value(&json!({"op": "memory"}));
    assert_eq!(
        memory["lensUnion"]["members"],
        expected["lensUnion"]["members"]
    );
}

#[test]
fn a_loaded_snapshot_of_a_scope_demands_the_same() {
    let lens = layered(json!({"subgraph": hops(2)}));
    let mut s = seed(&["p1"]);
    let exported = s.run_value(&json!({"op": "export"}));
    let mut replica = EngineSession::default();
    let loaded =
        replica.run_value(&json!({"op": "load", "snapshot": exported["snapshot"], "scene": false}));
    assert_eq!(loaded["ok"], true, "{loaded}");
    let here = demand_loop(&mut s, request(&lens), false);
    let there = demand_loop(&mut replica, request(&lens), false);
    assert_eq!(here.rounds, there.rounds);
    assert_eq!(drawn(&here.answer), drawn(&there.answer));
}

#[test]
fn another_revision_is_refused() {
    let lens = layered(json!({"subgraph": hops(1)}));
    let mut s = seed(&["p1"]);
    let stale = s.run_value(&json!({"op": "lens", "lens": lens, "storeRevision": 8}));
    assert_eq!(stale["error"], "stale", "{stale}");
    assert_eq!(stale["storeRevision"], 7, "{stale}");
    let run = demand_loop(&mut s, request(&lens), false);
    let mut old = run.blocks.clone();
    old[0]["revision"] = json!(8);
    let answer = s.run_value(&json!({"op": "lens", "lens": lens, "blocks": old}));
    assert_eq!(answer["error"], "stale", "{answer}");
    assert_eq!(answer["storeRevision"], 7, "{answer}");
    let source = s.run_value(&json!({"op": "lens", "lens": lens, "revision": 99}));
    assert_eq!(source["ok"], false);
    assert!(
        source["error"].as_str().unwrap().contains("revision 99"),
        "{source}"
    );
}

#[test]
fn shapes_that_a_partial_graph_cannot_answer_are_refused_by_name() {
    let refused = |s: &mut EngineSession, lens: Value, names: &[&str]| {
        let answer = s.run_value(&request(&lens));
        assert_eq!(answer["ok"], false, "{answer}");
        let text = answer["error"].as_str().unwrap();
        for name in names {
            assert!(text.contains(name), "{text}");
        }
    };
    let mut s = seed(&["p1"]);
    let query =
        json!({"query": "MATCH (n)-[:worksAt]->(g) RETURN n.id AS member, g.id AS `group`"});
    refused(
        &mut s,
        layered(json!({"grouping": [{"by": "query", "query": query["query"]}]})),
        &["scope session", "query"],
    );
    refused(
        &mut s,
        layered(json!({"subgraph": {"seeds": {"query": "MATCH (n) RETURN n"}}})),
        &["scope session", "query seed"],
    );
    let mut cites = scope_session(
        json!({"kind": "neighbourhood", "anchors": ["p1"], "hops": 0, "edgeTypes": ["cites"]}),
    );
    refused(
        &mut cites,
        layered(json!({})),
        &["scope session", "edge kinds"],
    );
    refused(
        &mut cites,
        layered(json!({"subgraph": hops(1)})),
        &["scope session", "edge kinds"],
    );
    // i3 has no cites edge: the scope has no open end and still lacks the worksAt edges to i3.
    let mut closed = scope_session(
        json!({"kind": "neighbourhood", "anchors": ["i3"], "hops": 0, "edgeTypes": ["cites"]}),
    );
    refused(
        &mut closed,
        layered(json!({})),
        &["scope session", "edge kinds"],
    );
    // A lens that reads nothing across the cut answers as before.
    let kind = json!({"grouping": [{"by": "kind"}], "render": {"strategy": "layered"}});
    let answer = cites.run_value(&request(&kind));
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["completeness"]["complete"], false, "{answer}");
}

#[test]
fn a_demand_over_the_limit_is_refused() {
    let lens = layered(json!({}));
    let mut s = seed(&["p1"]);
    let answer = s.run_value(&json!({"op": "lens", "lens": lens, "maxDemand": 1}));
    assert_eq!(answer["error"], "demandTooLarge", "{answer}");
    assert_eq!(answer["demandSize"], 2, "{answer}");
}
