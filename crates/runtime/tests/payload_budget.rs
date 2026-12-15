//! ADR 0049 section 3 (provisional): a byte budget for the payload of a scope session (`payloadBudget` of `openScope`, in portable
//! bytes), and the eviction of the least recently read elements, nodes and edges alike. A property filter answers the same rows as
//! without a budget (the oracle), the evicted properties are demanded again, the structure is not touched, and `memory` reports
//! the payload apart. Only with the cargo feature `query`.
#![cfg(feature = "query")]
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn graph() -> Value {
    let node = |id: &str| json!({"id": id, "kind": "k", "label": id});
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "calls", "source": s, "target": t});
    json!({
        "nodes": [node("a"), node("b"), node("c"), node("d"), node("e")],
        "edges": [edge("ab", "a", "b"), edge("ba", "b", "a"), edge("bc", "b", "c"), edge("bc2", "b", "c"),
                  edge("cc", "c", "c"), edge("cd", "c", "d"), edge("de", "d", "e")],
    })
}

/// What the store holds: the payload a host serves on demand.
fn store() -> Value {
    json!({
        "nodes": {"a": {"loc": 10, "owner": "alpha"}, "b": {"loc": 20, "owner": "beta"}, "c": {"loc": 30, "owner": "gamma"},
                  "d": {"loc": 40, "owner": "delta"}, "e": {"loc": 50, "owner": "epsilon"}},
        "edges": {"ab": {"since": 2019}, "ba": {"since": 2020}, "bc": {"since": 2021}, "bc2": {"since": 2022},
                  "cc": {"since": 2023}, "cd": {"since": 2024}, "de": {"since": 2025}},
    })
}

/// A scope session over the whole graph (an anchor and enough hops), with or without a payload budget; its payload loads on demand.
fn open(budget: Option<u64>) -> EngineSession {
    let mut s = EngineSession::default();
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let mut request = json!({"op": "openScope", "open": true, "revision": 7, "blocks": blocks, "round": round,
            "scope": {"kind": "neighbourhood", "anchors": ["a"], "hops": 5}});
        if let Some(b) = budget {
            request["payloadBudget"] = json!(b);
        }
        let answer = s.run_value(&request);
        if answer["error"] == "demand" {
            let loaded = call(
                json!({"op": "referenceBlocks", "graph": graph(), "revision": 7,
                "demands": answer["demand"]["blocks"]}),
            );
            blocks.extend(ok(loaded)["blocks"].as_array().unwrap().iter().cloned());
            continue;
        }
        let answer = ok(answer);
        if let Some(b) = budget {
            assert_eq!(answer["payloadBudget"], b, "{answer}");
        } else {
            // Tracking without a budget: the oracle.
            ok(s.run_value(&json!({"op": "payload", "loaded": {}})));
        }
        return s;
    }
    panic!("the scope never opened");
}

/// What a host does for a demand: loads the asked columns and rows from the store and says what it loaded.
fn serve(s: &mut EngineSession, demand: &Value) {
    let everything = store();
    let mut set = json!({"nodes": {}, "edges": {}});
    let mut loaded = json!({"columns": [], "rows": {"nodes": [], "edges": []}});
    let g = graph();
    for column in demand["columns"].as_array().unwrap() {
        let on = column["on"].as_str().unwrap();
        let key = column["key"].as_str().unwrap();
        for e in g[on].as_array().unwrap() {
            let wanted = match (column.get("ids"), column.get("kinds")) {
                (Some(ids), _) => ids.as_array().unwrap().contains(&e["id"]),
                (None, Some(kinds)) => kinds.as_array().unwrap().contains(&e["kind"]),
                (None, None) => true,
            };
            let id = e["id"].as_str().unwrap();
            if let (true, Some(v)) = (wanted, everything[on][id].get(key)) {
                set[on][id][key] = v.clone();
            }
        }
        loaded["columns"]
            .as_array_mut()
            .unwrap()
            .push(column.clone());
    }
    for on in ["nodes", "edges"] {
        for id in demand["rows"][on].as_array().unwrap() {
            let id = id.as_str().unwrap();
            if let Some(p) = everything[on].get(id) {
                set[on][id] = p.clone();
            }
            loaded["rows"][on].as_array_mut().unwrap().push(json!(id));
        }
    }
    ok(s.run_value(&json!({"op": "payload", "set": set, "loaded": loaded})));
}

/// The rows of a query after the demand loop, and the number of demands the host served.
fn ask(s: &mut EngineSession, query: &str) -> (Value, usize) {
    ask_with(s, json!({"op": "query", "query": query}))
}

fn ask_with(s: &mut EngineSession, mut request: Value) -> (Value, usize) {
    let mut demands = 0;
    for _ in 0..10 {
        let a = s.run_value(&request);
        match a.get("demand") {
            Some(d) => {
                request["round"] = d["round"].clone();
                demands += 1;
                serve(s, d);
            }
            None => return (ok(a)["rows"].clone(), demands),
        }
    }
    panic!("no answer after 10 rounds");
}

fn payload(s: &mut EngineSession) -> Value {
    ok(s.run_value(&json!({"op": "memory"})))["payload"].clone()
}

/// The ids that have properties in the session's content.
fn held(s: &mut EngineSession, part: &str) -> Vec<String> {
    let content = ok(s.run_value(&json!({"op": "content"})));
    content[part].as_object().unwrap().keys().cloned().collect()
}

/// The structure of a session, as its host sees it.
fn structure(s: &mut EngineSession) -> Value {
    let digest = ok(s.run_value(&json!({"op": "digest"})))["digest"].clone();
    let scene = ok(s.run_value(&json!({"op": "scene"})));
    let members =
        ok(s.run_value(&json!({"op": "query", "query": "MATCH (n) RETURN n.id ORDER BY n.id"})))
            ["rows"]
            .clone();
    json!({"digest": digest, "revision": scene["revision"], "layoutVersion": scene["layoutVersion"], "members": members})
}

const NODES: &str = "MATCH (n) WHERE n.loc > 15 RETURN n.id, n.owner ORDER BY n.id";
const EDGES: &str = "MATCH ()-[r]->() WHERE r.since >= 2021 RETURN r.id ORDER BY r.id";
const BOTH: &str =
    "MATCH (a)-[r]->(b) WHERE a.loc >= 20 AND r.since > 2021 RETURN a.id, r.id, b.id ORDER BY r.id";

#[test]
fn a_small_payload_budget_answers_the_rows_of_an_unbounded_one_and_demands_again() {
    let queries = [NODES, EDGES, BOTH, NODES, EDGES];
    let mut oracle = open(None);
    let mut want = Vec::new();
    for q in queries {
        want.push(ask(&mut oracle, q));
    }
    let all = payload(&mut oracle)["bytes"].as_u64().unwrap();
    assert!(all > 0);
    assert!(payload(&mut oracle).get("budget").is_none());
    // The unbounded session asks for nothing twice.
    assert_eq!(want[3].1, 0, "{want:?}");
    assert_eq!(want[4].1, 0, "{want:?}");

    let budget = all / 3;
    let mut s = open(Some(budget));
    let before = structure(&mut s);
    let mut demands = Vec::new();
    for (q, (rows, _)) in queries.iter().zip(&want) {
        let (got, n) = ask(&mut s, q);
        assert_eq!(&got, rows, "{q}");
        demands.push(n);
        let p = payload(&mut s);
        assert!(p["bytes"].as_u64().unwrap() <= budget, "{p} over {budget}");
        assert_eq!(p["budget"], budget);
    }
    // Evicted, and demanded again where the unbounded session had it.
    let p = payload(&mut s);
    assert!(p["evicted"]["nodes"].as_u64().unwrap() > 0, "{p}");
    assert!(p["evicted"]["edges"].as_u64().unwrap() > 0, "{p}");
    assert!(demands[3] > 0 && demands[4] > 0, "{demands:?}");
    // The structure was not touched.
    assert_eq!(structure(&mut s), before);
}

#[test]
fn the_least_recently_read_elements_go_first() {
    let first = "MATCH (n) WHERE n.id IN ['a', 'b'] RETURN n.loc ORDER BY n.id";
    let second = "MATCH (n) WHERE n.id IN ['c', 'd'] RETURN n.loc ORDER BY n.id";
    let mut oracle = open(None);
    ask(&mut oracle, first);
    ask(&mut oracle, second);
    let four = payload(&mut oracle)["bytes"].as_u64().unwrap();
    // Room for about three of the four rows: the oldest read go.
    let mut s = open(Some(four * 3 / 4));
    ask(&mut s, first);
    ask(&mut s, second);
    let ids = held(&mut s, "nodes");
    assert!(
        ids.contains(&"c".into()) && ids.contains(&"d".into()),
        "{ids:?}"
    );
    assert!(!ids.contains(&"a".into()), "{ids:?}");
    // Reading `c` again keeps it newer than `d`: the next eviction takes `d`, not `c`.
    ask(&mut s, "MATCH (n {id: 'c'}) RETURN n.loc");
    ask(&mut s, "MATCH (n {id: 'e'}) RETURN n.loc");
    let ids = held(&mut s, "nodes");
    assert!(
        ids.contains(&"e".into()) && ids.contains(&"c".into()),
        "{ids:?}"
    );
    assert!(!ids.contains(&"d".into()), "{ids:?}");
}

#[test]
fn edges_obey_the_same_budget() {
    let mut oracle = open(None);
    ask(&mut oracle, EDGES);
    let all = payload(&mut oracle)["bytes"].as_u64().unwrap();
    let mut s = open(Some(all / 2));
    let (rows, _) = ask(&mut s, EDGES);
    assert_eq!(rows, ask(&mut oracle, EDGES).0);
    let p = payload(&mut s);
    assert!(p["bytes"].as_u64().unwrap() <= all / 2, "{p}");
    assert!(p["evicted"]["edges"].as_u64().unwrap() > 0, "{p}");
    assert!(held(&mut s, "edges").len() < 5);
}

/// #647: under a small budget a pinned read is answered or refused, never mixed. Eviction is a change of the payload (it moves
/// `contentRevision`), so a reader pinned before it is told so; the rows are the oracle's and the structure is untouched.
#[test]
fn a_pinned_read_under_a_small_budget_is_refused_after_eviction_and_the_rows_stay_the_same() {
    let mut oracle = open(None);
    let want = ask(&mut oracle, NODES).0;
    let all = payload(&mut oracle)["bytes"].as_u64().unwrap();
    let mut s = open(Some(all / 3));
    assert_eq!(ask(&mut s, NODES).0, want);
    let before = structure(&mut s);
    let revision = |s: &mut EngineSession| {
        ok(s.run_value(&json!({"op": "content"})))["contentRevision"].clone()
    };
    let at = revision(&mut s);
    ask(&mut s, EDGES);
    let now = revision(&mut s);
    assert_ne!(at, now);
    let stale = s.run_value(&json!({"op": "content", "expectedContentRevision": at}));
    assert_eq!(
        (stale["error"].clone(), stale["contentRevision"].clone()),
        (json!("stale"), now.clone()),
        "{stale}"
    );
    ok(s.run_value(&json!({"op": "content", "expectedContentRevision": now})));
    assert_eq!(ask(&mut s, NODES).0, want);
    assert_eq!(structure(&mut s), before);
}

#[test]
fn a_budget_must_be_a_whole_number_of_at_least_one() {
    for bad in [json!(0), json!(-1), json!("big"), json!(1.5)] {
        let r = EngineSession::default().run_value(&json!({"op": "openScope", "open": true, "revision": 7,
            "scope": {"kind": "neighbourhood", "anchors": ["a"], "hops": 1}, "payloadBudget": bad}));
        assert_eq!(r["ok"], false, "{bad}: {r}");
        assert!(
            r["error"].as_str().unwrap().contains("payloadBudget"),
            "{r}"
        );
    }
}

#[test]
fn a_plain_write_stays_refused_on_a_scope_session() {
    let mut s = open(Some(1000));
    let r = s.run_value(&json!({"op": "payload", "set": {"nodes": {"a": {"k": 1}}}}));
    assert_eq!(r["ok"], false, "{r}");
    assert!(
        r["error"].as_str().unwrap().contains("scope session"),
        "{r}"
    );
}

#[test]
fn a_query_that_demands_structure_obeys_the_budget_too() {
    let with = |q: &str| json!({"op": "query", "query": q, "demand": {"structure": true}, "storeRevision": 7});
    let queries = [NODES, EDGES, BOTH, NODES];
    let mut oracle = open(None);
    let want: Vec<_> = queries
        .iter()
        .map(|q| ask_with(&mut oracle, with(q)))
        .collect();
    let all = payload(&mut oracle)["bytes"].as_u64().unwrap();
    assert!(all > 0, "the oracle loaded nothing");
    let budget = all / 3;
    let mut s = open(Some(budget));
    let mut demands = Vec::new();
    for (q, (rows, _)) in queries.iter().zip(&want) {
        let (got, n) = ask_with(&mut s, with(q));
        assert_eq!(&got, rows, "{q}");
        demands.push(n);
        let p = payload(&mut s);
        assert!(p["bytes"].as_u64().unwrap() <= budget, "{p} over {budget}");
    }
    let p = payload(&mut s);
    assert!(p["evicted"]["nodes"].as_u64().unwrap() > 0, "{p}");
    assert!(demands[3] > 0, "{demands:?}");
}

/// A full-graph session: every property loaded up front, the way it always was.
fn complete() -> EngineSession {
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": graph(), "limit": 100, "scene": false})));
    ok(s.run_value(&json!({"op": "payload", "set": store()})));
    s
}

#[test]
fn a_scoped_query_over_tracked_content_demands_and_answers_the_full_graphs_rows_without_a_budget() {
    // Behaviour pinned (it was: null for every property not loaded): no budget, content that loads on demand.
    for q in [NODES, EDGES, BOTH] {
        let want = ok(complete().run_value(&json!({"op": "query", "query": q})))["rows"].clone();
        let mut s = open(None);
        let (got, demands) = ask_with(
            &mut s,
            json!({"op": "query", "query": q, "demand": {"structure": true}, "storeRevision": 7}),
        );
        assert!(demands > 0, "{q} demanded nothing");
        assert_eq!(got, want, "{q}");
    }
}

#[test]
fn only_a_demand_answer_fills_the_cache_of_a_scope_session() {
    let mut s = open(Some(100_000));
    for extra in [
        json!({"unset": {"nodes": {"a": ["loc"]}}}),
        json!({"clear": true}),
        json!({"dropKeys": ["loc"]}),
        json!({"evict": {"nodes": ["a"]}}),
        json!({"expectedContentRevision": 0}),
    ] {
        let mut request = json!({"op": "payload", "loaded": {}});
        for (k, v) in extra.as_object().unwrap() {
            request[k] = v.clone();
        }
        let r = s.run_value(&request);
        assert_eq!(r["ok"], false, "{request}: {r}");
        assert!(
            r["error"].as_str().unwrap().contains("scope session"),
            "{r}"
        );
    }
    let r = s.run_value(&json!({"op": "payload", "loaded": {"complete": true}}));
    assert_eq!(r["ok"], false, "{r}");
    // The demand answer itself is accepted.
    ok(s.run_value(
        &json!({"op": "payload", "set": {"nodes": {"a": {"loc": 10}}}, "loaded": {"rows": {"nodes": ["a"]}}}),
    ));
}

#[test]
fn a_range_filter_stamps_its_reads_and_an_answer_over_the_budget_is_evicted_right_after() {
    let range = "MATCH (n) WHERE n.loc >= 20 AND n.loc < 100 RETURN n.id ORDER BY n.loc DESC";
    let mut oracle = open(None);
    let want = ask(&mut oracle, range).0;
    let all = payload(&mut oracle)["bytes"].as_u64().unwrap();
    // One byte too much: the answer needs more than the budget keeps. `a` was read first, the range query reads every node and
    // stamps them alike, so the tie goes by id and `a` is the one evicted (unstamped reads would evict `b`).
    let mut s = open(Some(all - 1));
    ask(&mut s, "MATCH (n {id: 'a'}) RETURN n.loc");
    assert_eq!(ask(&mut s, range).0, want);
    let ids = held(&mut s, "nodes");
    assert!(
        !ids.contains(&"a".into()) && ids.contains(&"b".into()),
        "{ids:?}"
    );
    assert!(payload(&mut s)["bytes"].as_u64().unwrap() < all);
    // The next identical query demands again.
    let (rows, demands) = ask(&mut s, range);
    assert_eq!(rows, want);
    assert!(demands > 0);
}

#[test]
fn an_eviction_counts_only_elements_that_held_properties() {
    // The session's own `evict` change on a session that allows it (a scope session refuses a host's).
    let mut plain = complete();
    ok(plain.run_value(&json!({"op": "payload", "loaded": {"payloadBudget": 1000000}})));
    ok(plain
        .run_value(&json!({"op": "payload", "evict": {"nodes": ["a", "zz"], "edges": ["nope"]}})));
    let p = payload(&mut plain);
    assert_eq!(p["evicted"], json!({"nodes": 1, "edges": 0}), "{p}");
}
