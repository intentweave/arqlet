//! Stage 8a of ADR 0044 (provisional): a query on a scope session that demands its missing frontier. A run that reads the edges of
//! a stub answers the adjacency it needs; the host loads it, sends all blocks again and the run repeats. Once a run reads no open
//! end its answer is the full graph's. Only with the cargo feature `query`.
#![cfg(feature = "query")]
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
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

/// A chain a-b-c-d-e-f with a cycle, a self-loop and parallel edges across the border between b and c, a container `pkg` that
/// holds a and b, an edge to an id the store lacks and an edge without a target; `g` hangs off `f` and `h` is isolated.
fn graph() -> Value {
    json!({
        "nodes": [node("pkg", None), node("a", Some("pkg")), node("b", Some("pkg")), node("c", None), node("d", None),
                  node("e", None), node("f", None), node("g", None), node("h", None)],
        "edges": [
            edge("ab", "calls", "a", Some("b")), edge("ba", "calls", "b", Some("a")), edge("bb", "calls", "b", Some("b")),
            edge("bc1", "calls", "b", Some("c")), edge("bc2", "owns", "b", Some("c")), edge("cb", "calls", "c", Some("b")),
            edge("cc", "calls", "c", Some("c")), edge("cd", "calls", "c", Some("d")), edge("de", "calls", "d", Some("e")),
            edge("ed", "calls", "e", Some("d")), edge("ef", "calls", "e", Some("f")), edge("fg", "calls", "f", Some("g")),
            edge("ghost", "calls", "d", Some("nowhere")), edge("open", "calls", "e", None),
        ]
    })
}

/// The full graph as a session: an import refuses an edge whose target the graph lacks, so `ghost` (which the store tells as
/// declared missing, and which no query sees) is left out, as it is on every read.
fn full_session() -> EngineSession {
    let mut s = EngineSession::new();
    let mut g = graph();
    g["edges"]
        .as_array_mut()
        .unwrap()
        .retain(|e| e["id"] != "ghost");
    let a = s.run_value(&json!({"op": "import", "graph": g, "limit": 100, "scene": false}));
    assert_eq!(a["ok"], true, "{a}");
    s
}

/// The blocks a store would answer for the demand, from the reference adapter, optionally with more ids than asked.
fn load(demand: &Value, extra: &[&str]) -> Vec<Value> {
    let mut demands = demand["blocks"].as_array().unwrap().clone();
    for d in demands.iter_mut() {
        let ids = d["ids"].as_array_mut().unwrap();
        for e in extra {
            if !ids.iter().any(|i| i == e) {
                ids.push(json!(e));
            }
        }
    }
    let loaded =
        call(json!({"op": "referenceBlocks", "graph": graph(), "revision": 7, "demands": demands}));
    assert_eq!(loaded["ok"], true, "{loaded}");
    loaded["blocks"].as_array().unwrap().clone()
}

fn open_scope(anchors: &[&str], hops: u64) -> EngineSession {
    open_with(json!({"kind": "neighbourhood", "anchors": anchors, "hops": hops}))
}

fn open_with(scope: Value) -> EngineSession {
    let mut s = EngineSession::default();
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let answer = s.run_value(
            &json!({"op": "openScope", "open": true, "revision": 7, "blocks": blocks,
            "round": round, "scope": scope}),
        );
        if answer["error"] == "demand" {
            blocks.extend(load(&answer["demand"], &[]));
            continue;
        }
        assert_eq!(answer["ok"], true, "{answer}");
        return s;
    }
    panic!("the scope never opened");
}

/// How a host answers: all blocks so far, in the given order, with padding.
#[derive(Clone, Copy, Default)]
struct Host {
    reverse: bool,
    pad: &'static [&'static str],
}

/// The answer of a query after the demand loop, and the ids demanded in each round.
fn demanding(
    s: &mut EngineSession,
    query: &str,
    params: Value,
    host: Host,
) -> (Value, Vec<Vec<String>>) {
    let mut blocks: Vec<Value> = Vec::new();
    let mut rounds = Vec::new();
    for round in 0..40 {
        let mut b = blocks.clone();
        if host.reverse {
            b.reverse();
        }
        let answer = s.run_value(&json!({"op": "query", "query": query, "params": params,
            "demand": {"structure": true}, "blocks": b, "round": round, "storeRevision": 7}));
        if answer["error"] != "demand" {
            return (answer, rounds);
        }
        assert_eq!(answer["demand"]["round"], round + 1, "{answer}");
        assert_eq!(answer["ok"], false);
        let asked = &answer["demand"]["blocks"];
        assert_eq!(asked.as_array().unwrap().len(), 1, "{answer}");
        assert_eq!(asked[0]["on"], "adjacency");
        assert_eq!(asked[0]["direction"], "both");
        let ids: Vec<String> = asked[0]["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i.as_str().unwrap().to_string())
            .collect();
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(ids, sorted, "a demand names each id once, sorted");
        assert_eq!(answer["demandSize"], ids.len());
        rounds.push(ids);
        blocks.extend(load(&answer["demand"], host.pad));
    }
    panic!("the demand never ended");
}

fn rows(a: &Value) -> Value {
    assert_eq!(a["ok"], true, "{a}");
    a["rows"].clone()
}

/// The queries whose answers are those of the full graph once their frontier is loaded: every one starts from an id, and has a
/// total `ORDER BY` where it returns more than one row.
fn anchored() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "one hop from a member over a boundary edge",
            "MATCH (n {id: 'b'})-[r]->(m) RETURN r.id, m.id ORDER BY r.id",
        ),
        (
            "one hop from a stub",
            "MATCH (n {id: 'c'})-[r]->(m) RETURN r.id, m.id ORDER BY r.id",
        ),
        (
            "both directions with a self-loop and parallel edges",
            "MATCH (n {id: 'c'})-[r]-(m) RETURN r.id, m.id ORDER BY r.id",
        ),
        (
            "bounded var-length across the border",
            "MATCH (n {id: 'a'})-[:calls*1..4]->(m) RETURN DISTINCT m.id ORDER BY m.id",
        ),
        (
            "var-length paths, not nodes (cycles and parallel edges count)",
            "MATCH (n {id: 'a'})-[r:calls*2..4]->(m) RETURN count(*) AS paths",
        ),
        (
            "unbounded var-length",
            "MATCH (n {id: 'a'})-[*]->(m) RETURN DISTINCT m.id ORDER BY m.id",
        ),
        (
            "var-length against the direction from a node that is not resident",
            "MATCH (n {id: 'g'})<-[*1..3]-(m) RETURN DISTINCT m.id ORDER BY m.id",
        ),
        (
            "two hops from a stub, filtering on the type",
            "MATCH (n {id: 'c'})-[:owns]-(m)-[r:calls]->(k) RETURN m.id, r.id, k.id ORDER BY r.id",
        ),
        (
            "count of a neighbourhood",
            "MATCH (n {id: 'd'})-[]-(m) RETURN count(m) AS c",
        ),
        (
            "an edge to an id the store lacks and an edge without a target are no edges",
            "MATCH (n {id: 'e'})-[r]->(m) RETURN r.id ORDER BY r.id",
        ),
        (
            "a node that is isolated",
            "MATCH (n {id: 'h'})-[r]-(m) RETURN r.id",
        ),
        (
            "an id the store lacks",
            "MATCH (n {id: 'nowhere'})-[r]->(m) RETURN r.id",
        ),
        (
            "a path with EXISTS",
            "MATCH (n {id: 'a'})-[*1..5]->(m) WHERE EXISTS { (m)-[:calls]->({id: 'g'}) } RETURN DISTINCT m.id ORDER BY m.id",
        ),
        (
            "shortestPath",
            "MATCH p = shortestPath((x {id: 'a'})-[*]->(y {id: 'g'})) RETURN length(p) AS len",
        ),
    ]
}

#[test]
fn the_repeat_answers_what_the_full_graph_answers() {
    let mut full = full_session();
    for (what, query) in anchored() {
        let want = full.run_value(&json!({"op": "query", "query": query}));
        assert_eq!(want["ok"], true, "{what}: {want}");
        // The comparison means something: all but the two queries about nothing have rows.
        let empty = what == "a node that is isolated" || what == "an id the store lacks";
        assert_eq!(want["rowCount"] == 0, empty, "{what}: {want}");
        for (anchors, hops) in [(vec!["a"], 1), (vec!["b"], 0), (vec!["a", "b"], 0)] {
            let mut s = open_scope(&anchors, hops);
            let (got, _) = demanding(&mut s, query, json!({}), Host::default());
            assert_eq!(got["ok"], true, "{what}: {got}");
            assert_eq!(rows(&got), rows(&want), "{what} from {anchors:?}/{hops}");
            assert_eq!(got["columns"], want["columns"], "{what}");
            assert_eq!(got["completeness"]["complete"], true, "{what}: {got}");
            assert_eq!(got["completeness"]["storeRevision"], 7);
        }
    }
}

#[test]
fn the_answer_does_not_depend_on_block_order_padding_or_the_split_into_rounds() {
    let mut full = full_session();
    for (what, query) in anchored() {
        let want = rows(&full.run_value(&json!({"op": "query", "query": query})));
        for host in [
            Host {
                reverse: true,
                pad: &[],
            },
            Host {
                reverse: false,
                pad: &["d", "e", "f", "g", "h"],
            },
            Host {
                reverse: true,
                pad: &["g", "c"],
            },
        ] {
            let mut s = open_scope(&["a"], 1);
            let (got, _) = demanding(&mut s, query, json!({}), host);
            assert_eq!(rows(&got), want, "{what}");
            assert_eq!(got["completeness"]["complete"], true, "{what}: {got}");
        }
    }
}

#[test]
fn the_demand_names_the_open_ends_the_run_read() {
    // Scope {a, b}: the stubs are c (across the border) and pkg (the container).
    let mut s = open_scope(&["a"], 1);
    let (got, rounds) = demanding(
        &mut s,
        "MATCH (n {id: 'a'})-[:calls*1..4]->(m) RETURN DISTINCT m.id ORDER BY m.id",
        json!({}),
        Host::default(),
    );
    assert_eq!(got["ok"], true, "{got}");
    // The walk reaches c at depth 2 (a, b, c), then d at 3: one level per round, never a node the walk did not read.
    assert_eq!(rounds, vec![vec!["c".to_string()], vec!["d".to_string()]]);
    // A run that reads no open end demands nothing and loads nothing.
    let mut s = open_scope(&["a"], 1);
    let (got, rounds) = demanding(
        &mut s,
        "MATCH (n {id: 'b'})-[r]->(m) RETURN r.id ORDER BY r.id",
        json!({}),
        Host::default(),
    );
    assert!(rounds.is_empty(), "{rounds:?}");
    assert_eq!(
        got["completeness"]["loaded"],
        json!({"nodes": 0, "edges": 0})
    );
    assert_eq!(got["completeness"]["rounds"], 0);
    // A var-length walk that stops at the bound does not read the adjacency of the nodes at the bound.
    let mut s = open_scope(&["a"], 1);
    let (_, rounds) = demanding(
        &mut s,
        "MATCH (n {id: 'a'})-[*1..2]->(m) RETURN DISTINCT m.id ORDER BY m.id",
        json!({}),
        Host::default(),
    );
    assert!(rounds.is_empty(), "{rounds:?}");
    // An id the plan names that the session does not know is demanded; the host's `missing` certifies its absence.
    let mut s = open_scope(&["a"], 1);
    let (got, rounds) = demanding(
        &mut s,
        "MATCH (n {id: $x})-[r]->(m) RETURN r.id",
        json!({"x": "zzz"}),
        Host::default(),
    );
    assert_eq!(rounds, vec![vec!["zzz".to_string()]]);
    assert_eq!(rows(&got), json!([]));
    assert_eq!(got["completeness"]["complete"], true);
}

/// #716: a scope that follows only some edge kinds holds no boundary entry of the others, so a block that lists such an edge
/// (every adjacency lists all kinds) is not a contradiction. The query reads the followed kinds only, and its completeness says
/// which kinds those are.
#[test]
fn a_block_may_list_edges_of_kinds_the_scope_does_not_follow() {
    let mut s = open_with(
        json!({"kind": "neighbourhood", "anchors": ["b"], "hops": 0, "edgeTypes": ["calls"]}),
    );
    // `bc2` (owns, b to c) crosses the cut and is not followed; the blocks of b and c list it.
    let (got, _) = demanding(
        &mut s,
        "MATCH (n {id: 'c'})-[r]-(m) RETURN r.id, m.id",
        json!({}),
        Host::default(),
    );
    assert_eq!(got["ok"], true, "{got}");
    let ids: Vec<&str> = got["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[0].as_str().unwrap())
        .collect();
    assert!(!ids.contains(&"bc2"), "{got}");
    assert!(ids.contains(&"bc1"), "{got}");
    // The answer says the kinds outside `edgeTypes` were not read.
    assert_eq!(got["completeness"]["edgeTypes"], json!(["calls"]), "{got}");
}

#[test]
fn a_query_that_scans_says_the_rows_are_a_subset() {
    let mut full = full_session();
    let query = "MATCH (n:k)-[r:owns]->(m) RETURN n.id, m.id, r.id ORDER BY r.id";
    let want = rows(&full.run_value(&json!({"op": "query", "query": query})));
    let mut s = open_scope(&["a"], 0);
    let (got, _) = demanding(&mut s, query, json!({}), Host::default());
    assert_eq!(got["completeness"]["complete"], false, "{got}");
    assert_eq!(got["completeness"]["rows"], "subset");
    assert_eq!(got["completeness"]["reason"], "scan");
    // Never a row the full graph does not have.
    for row in got["rows"].as_array().unwrap() {
        assert!(want.as_array().unwrap().contains(row), "{row}");
    }
}

#[test]
fn a_property_of_a_node_outside_the_scope_is_not_read_as_if_it_had_none() {
    let mut s = open_scope(&["a"], 1);
    let (got, _) = demanding(
        &mut s,
        "MATCH (n {id: 'b'})-[:calls]->(m) RETURN m.id, m.loc ORDER BY m.id",
        json!({}),
        Host::default(),
    );
    assert_eq!(got["completeness"]["complete"], false, "{got}");
    assert_eq!(got["completeness"]["reason"], "properties");
    // A member's property is the session's content (here none), and the answer is complete.
    let (got, _) = demanding(
        &mut s,
        "MATCH (n {id: 'a'})-[:calls]->(m) RETURN m.id, m.loc ORDER BY m.id",
        json!({}),
        Host::default(),
    );
    assert_eq!(got["completeness"]["complete"], true, "{got}");
    assert_eq!(got["rows"], json!([["b", null]]));
}

#[test]
fn without_the_demand_a_query_reads_the_members_as_before() {
    let mut s = open_scope(&["a"], 1);
    let a = s.run_value(&json!({"op": "query", "query": "MATCH (n {id: 'b'})-[r]->(m) RETURN m.id, r.id ORDER BY r.id"}));
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(a["completeness"]["reason"], "scope");
    assert_eq!(a["completeness"]["complete"], false);
    // `demand` without `structure` is the same request.
    let b = s.run_value(&json!({"op": "query", "demand": {}, "query": "MATCH (n {id: 'b'})-[r]->(m) RETURN m.id, r.id ORDER BY r.id"}));
    assert_eq!(a, b);
}

#[test]
fn on_a_session_without_a_scope_the_demand_changes_nothing() {
    let mut full = full_session();
    let query = "MATCH (n {id: 'a'})-[*]->(m) RETURN DISTINCT m.id ORDER BY m.id";
    let plain = full.run_value(&json!({"op": "query", "query": query}));
    let asked =
        full.run_value(&json!({"op": "query", "query": query, "demand": {"structure": true}}));
    assert_eq!(plain, asked);
}

#[test]
fn the_session_is_not_changed_by_a_query_that_demanded_and_loaded() {
    let mut s = open_scope(&["a"], 1);
    let before = s.run_value(&json!({"op": "export"}));
    let (got, rounds) = demanding(
        &mut s,
        "MATCH (n {id: 'a'})-[*]->(m) RETURN DISTINCT m.id ORDER BY m.id",
        json!({}),
        Host::default(),
    );
    assert_eq!(got["ok"], true, "{got}");
    assert!(rounds.len() >= 3);
    let after = s.run_value(&json!({"op": "export"}));
    assert_eq!(before, after);
    // The next request finds none of the blocks (the overlay is the request's): it demands again.
    let again = s.run_value(&json!({"op": "query", "query": "MATCH (n {id: 'c'})-->(m) RETURN m.id", "demand": {"structure": true}}));
    assert_eq!(again["error"], "demand");
}

#[test]
fn a_stateless_request_with_the_snapshot_of_a_scope_session_demands_the_same() {
    let mut s = open_scope(&["a"], 1);
    let exported = s.run_value(&json!({"op": "export"}));
    let snapshot = exported["snapshot"].clone();
    assert!(!snapshot["partial"].is_null(), "{snapshot}");
    let query = "MATCH (n {id: 'a'})-[*]->(m) RETURN DISTINCT m.id ORDER BY m.id";
    let mut blocks: Vec<Value> = Vec::new();
    let mut last = Value::Null;
    for round in 0..40 {
        let a = call(json!({"op": "query", "snapshot": snapshot, "query": query,
            "demand": {"structure": true}, "blocks": blocks, "round": round}));
        if a["error"] == "demand" {
            blocks.extend(load(&a["demand"], &[]));
            continue;
        }
        last = a;
        break;
    }
    let mut full = full_session();
    let want = full.run_value(&json!({"op": "query", "query": query}));
    assert_eq!(rows(&last), rows(&want), "{last}");
    // The same answer through the session.
    let (via_session, _) = demanding(&mut s, query, json!({}), Host::default());
    assert_eq!(via_session["rows"], last["rows"]);
}

#[test]
fn a_block_that_contradicts_the_session_is_refused_and_no_answer_comes_from_it() {
    let mut s = open_scope(&["a"], 1);
    let first = s.run_value(
        &json!({"op": "query", "query": "MATCH (n {id: 'c'})-->(m) RETURN m.id",
        "demand": {"structure": true}, "storeRevision": 7}),
    );
    assert_eq!(first["demand"]["blocks"][0]["ids"], json!(["c"]));
    let blocks = load(&first["demand"], &[]);
    let ask = |s: &mut EngineSession, blocks: &[Value]| {
        s.run_value(
            &json!({"op": "query", "query": "MATCH (n {id: 'c'})-->(m) RETURN m.id",
            "demand": {"structure": true}, "blocks": blocks, "round": 1}),
        )
    };
    // The honest block answers.
    assert_eq!(ask(&mut s, &blocks)["ok"], true);
    // A block that drops an edge the session's boundary names, with its counts made to agree.
    let mut dropped = blocks.clone();
    let block = &mut dropped[0];
    let at = block["edges"]
        .as_array()
        .unwrap()
        .iter()
        .position(|e| e["id"] == "cb")
        .unwrap();
    block["edges"].as_array_mut().unwrap().remove(at);
    let c = &mut block["counts"]["c"];
    c["out"] = json!(c["out"].as_u64().unwrap() - 1);
    let a = ask(&mut s, &dropped);
    assert_eq!(a["error"], "blockMismatch", "{a}");
    // Counts that differ from the edges.
    let mut counted = blocks.clone();
    counted[0]["counts"]["c"]["out"] = json!(99);
    assert_eq!(ask(&mut s, &counted)["error"], "blockMismatch");
    // A block of another store revision.
    let mut other = blocks.clone();
    other[0]["revision"] = json!(8);
    assert_eq!(ask(&mut s, &other)["error"], "stale");
    // A request for another store revision.
    let a = s.run_value(
        &json!({"op": "query", "query": "RETURN 1", "demand": {"structure": true},
        "storeRevision": 9}),
    );
    assert_eq!(a["error"], "stale");
    // A block of a member with edges the session does not hold.
    let member = call(
        json!({"op": "referenceBlocks", "graph": graph(), "revision": 7,
        "demands": [{"on": "adjacency", "ids": ["b"]}]}),
    );
    let mut forged = member["blocks"].as_array().unwrap().clone();
    forged[0]["edges"]
        .as_array_mut()
        .unwrap()
        .retain(|e| e["id"] != "bb");
    forged[0]["counts"]["b"]["out"] = json!(forged[0]["counts"]["b"]["out"].as_u64().unwrap() - 1);
    forged[0]["counts"]["b"]["in"] = json!(forged[0]["counts"]["b"]["in"].as_u64().unwrap() - 1);
    let a = ask(&mut s, &forged);
    assert_eq!(a["error"], "blockMismatch", "{a}");
}

#[test]
fn the_demand_has_a_limit_and_takes_only_the_keys_of_this_stage() {
    let mut s = open_scope(&["a"], 1);
    let a = s.run_value(
        &json!({"op": "query", "query": "MATCH (n {id: 'c'})-->(m) RETURN m.id",
        "demand": {"structure": true, "maxDemand": 0}}),
    );
    assert_eq!(a["error"], "demandTooLarge", "{a}");
    assert_eq!(a["demandSize"], 1);
    let a = s.run_value(
        &json!({"op": "query", "query": "RETURN 1", "demand": {"structure": true, "maxRounds": 3}}),
    );
    assert_eq!(a["ok"], false);
    assert!(a["error"].as_str().unwrap().contains("maxRounds"), "{a}");
}

#[test]
fn a_cut_through_a_container_and_a_cycle_still_gives_the_full_answer() {
    // Scope: the container's children only; the cycle b-c-b and the loop on c cross the border.
    let mut full = full_session();
    let query = "MATCH (n {id: 'pkg'})-[*]-(m) RETURN DISTINCT m.id ORDER BY m.id";
    let want = rows(&full.run_value(&json!({"op": "query", "query": query})));
    let mut s = open_scope(&["b"], 0);
    let (got, _) = demanding(&mut s, query, json!({}), Host::default());
    assert_eq!(rows(&got), want, "{got}");
    // The parent of a member whose container is outside the scope is the store's, as on a full session.
    let q = "MATCH (n {id: 'b'}) RETURN n.parentId";
    let want = rows(&full.run_value(&json!({"op": "query", "query": q})));
    let (got, _) = demanding(&mut s, q, json!({}), Host::default());
    assert_eq!(rows(&got), want, "{got}");
}

#[test]
fn a_subtree_scope_demands_and_resumes_the_same_way() {
    let mut full = full_session();
    // The container and its children: the stubs are across the border (`c`), and the walk leaves through them.
    for query in [
        "MATCH (n {id: 'a'})-[*]->(m) RETURN DISTINCT m.id ORDER BY m.id",
        "MATCH (n {id: 'b'})-[r]-(m) RETURN r.id, m.id ORDER BY r.id",
    ] {
        let want = rows(&full.run_value(&json!({"op": "query", "query": query})));
        let mut s = open_with(json!({"kind": "subtree", "root": "pkg"}));
        let (got, rounds) = demanding(&mut s, query, json!({}), Host::default());
        assert_eq!(rows(&got), want, "{query}: {got}");
        assert_eq!(got["completeness"]["complete"], true);
        assert!(!rounds.is_empty() || query.contains("-[r]-"), "{query}");
    }
}

/// Equality with the full graph is up to row order and tie-breaks (the overlay orders nodes and edges by id, the full graph by
/// store order): lists inside a row and the rows are compared sorted, and only a total `ORDER BY` pins the sequence.
fn sorted_rows(rows: &Value) -> Vec<String> {
    let mut out: Vec<String> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let cells: Vec<Value> = row
                .as_array()
                .unwrap()
                .iter()
                .map(|cell| match cell.as_array() {
                    Some(list) => {
                        let mut items: Vec<String> = list.iter().map(|i| i.to_string()).collect();
                        items.sort();
                        json!(items)
                    }
                    None => cell.clone(),
                })
                .collect();
            json!(cells).to_string()
        })
        .collect();
    out.sort();
    out
}

#[test]
fn anchored_optional_not_exists_aggregates_union_distinct_and_limit_give_the_full_rows() {
    let mut full = full_session();
    // (query, whether a total ORDER BY pins the sequence)
    let cases: [(&str, bool); 11] = [
        ("MATCH (n {id: 'c'}) OPTIONAL MATCH (n)-[r:owns]->(m) RETURN n.id, m.id", false),
        ("MATCH (n {id: 'c'}) OPTIONAL MATCH (n)-[r:owns]->(m) RETURN n.id, m.id ORDER BY m.id", true),
        ("MATCH (n {id: 'g'}) OPTIONAL MATCH (n)-[r:owns]->(m) RETURN n.id, m.id", false),
        ("MATCH (n {id: 'd'})-[]-(m) WHERE NOT EXISTS { (m)-[:owns]->() } RETURN m.id", false),
        ("MATCH (n {id: 'c'})-[r]-(m) RETURN count(r) AS c, count(DISTINCT m) AS d", false),
        ("MATCH (n {id: 'c'})-[:calls]-(m) RETURN collect(m.id) AS ids", false),
        ("MATCH (n {id: 'b'})-[:calls]->(m) RETURN m.id AS x UNION MATCH (n {id: 'd'})-[:calls]->(m) RETURN m.id AS x", false),
        ("MATCH (n {id: 'b'})-[:calls]->(m) RETURN m.id AS x UNION ALL MATCH (n {id: 'd'})-[:calls]->(m) RETURN m.id AS x", false),
        ("MATCH (n {id: 'c'})-[]-(m) RETURN DISTINCT m.id", false),
        ("MATCH (n {id: 'c'})-[r]-(m) RETURN r.id ORDER BY r.id LIMIT 3", true),
        ("MATCH (n {id: 'c'})-[r]-(m) RETURN r.id ORDER BY r.id SKIP 1 LIMIT 2", true),
    ];
    for (query, pinned) in cases {
        let want = full.run_value(&json!({"op": "query", "query": query}));
        assert_eq!(want["ok"], true, "{query}: {want}");
        assert!(want["rowCount"] != 0, "{query}: {want}");
        for (anchors, hops) in [(vec!["a"], 1), (vec!["b"], 0)] {
            let mut s = open_scope(&anchors, hops);
            let (got, _) = demanding(&mut s, query, json!({}), Host::default());
            assert_eq!(got["completeness"]["complete"], true, "{query}: {got}");
            assert_eq!(
                sorted_rows(&got["rows"]),
                sorted_rows(&want["rows"]),
                "{query} from {anchors:?}"
            );
            if pinned {
                assert_eq!(got["rows"], want["rows"], "{query} from {anchors:?}");
            }
        }
    }
}

#[test]
fn rows_are_a_subset_over_a_scan_only_for_a_monotone_plan() {
    let monotone = ["MATCH (n:k)-[r:owns]->(m) RETURN r.id ORDER BY r.id"];
    let not_monotone = [
        "MATCH (n:k) RETURN count(*) AS c",
        "MATCH (n:k) RETURN min(n.id) AS x",
        "MATCH (n:k) RETURN max(n.id) AS x",
        "MATCH (n:k) RETURN avg(size(n.id)) AS x",
        "MATCH (n:k) WHERE NOT EXISTS { (n)-[:owns]->() } RETURN n.id",
        "MATCH (n:k) OPTIONAL MATCH (n)-[:owns]->(m) RETURN n.id, m.id",
        "MATCH (n:k) RETURN n.id ORDER BY n.id LIMIT 2",
        "MATCH (n:k) RETURN n.id ORDER BY n.id SKIP 1",
    ];
    for (query, label) in monotone
        .iter()
        .map(|q| (q, "subset"))
        .chain(not_monotone.iter().map(|q| (q, "unknown")))
    {
        let mut s = open_scope(&["a"], 0);
        let (got, _) = demanding(&mut s, query, json!({}), Host::default());
        assert_eq!(got["ok"], true, "{query}: {got}");
        assert_eq!(got["completeness"]["complete"], false, "{query}: {got}");
        assert_eq!(got["completeness"]["rows"], label, "{query}: {got}");
        assert_eq!(got["completeness"]["reason"], "scan", "{query}: {got}");
    }
}

#[test]
fn explain_with_demand_is_refused() {
    let mut s = open_scope(&["a"], 1);
    for extra in [
        json!({"explain": true}),
        json!({"query": "EXPLAIN MATCH (n {id: 'a'}) RETURN n.id"}),
    ] {
        let mut ask = json!({"op": "query", "query": "MATCH (n {id: 'a'}) RETURN n.id",
            "demand": {"structure": true}});
        for (k, v) in extra.as_object().unwrap() {
            ask[k] = v.clone();
        }
        let a = s.run_value(&ask);
        assert_eq!(a["ok"], false, "{a}");
        assert!(a["error"].as_str().unwrap().contains("explain"), "{a}");
    }
}

#[test]
fn a_cancelled_run_answers_the_cancel_not_the_demand() {
    use arqlet_runtime::guard::{self, CancelFlag};
    use std::sync::atomic::Ordering;
    let mut s = open_scope(&["a"], 1);
    // The run reads the open end `c` in its first row and then walks enough paths (cycles, parallel edges) to meet the cancel flag.
    let ask = json!({"op": "query", "demand": {"structure": true}, "storeRevision": 7,
        "query": "MATCH (n {id: 'c'})-[*1..12]-(m) RETURN count(*) AS c"});
    let plain = s.run_value(&ask);
    assert_eq!(plain["error"], "demand", "{plain}");
    let flag: CancelFlag = Default::default();
    flag.store(true, Ordering::Relaxed);
    let got = guard::scope(Some(flag), || s.run_value(&ask));
    assert_eq!(got["ok"], false, "{got}");
    assert!(
        got["error"].as_str().unwrap().ends_with("cancelled"),
        "{got}"
    );
}
