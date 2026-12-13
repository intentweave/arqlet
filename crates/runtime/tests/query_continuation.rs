//! ADR 0052 (provisional): query continuation in the store, engine side. A query on a scope session whose walk meets open ends
//! answers `demand.continue` (a `reach` step plan and a token) beside the blocks; a host with the capability runs the plan in its store
//! and repeats the query with `continued: {token, rows, more?, ran}`; the engine checks the token and the rows and demands blocks for the
//! row ids only. The numbers are those of ADR 0052 section 5 (criteria 6 to 13). The store is played by an independent walk over the
//! graph (`store_reach`, written without the engine); the expected rows are those of the same query on the full graph.
//! Only with the cargo feature `query`.
#![cfg(feature = "query")]
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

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

/// A chain a-b-c-d-e-f with cycles, a self-loop and parallel edges, a container `pkg`, `g` off `f`, an isolated `h`; `x` is of
/// another kind and hangs off `d`.
fn graph() -> Value {
    let mut x = node("x", None);
    x["kind"] = json!("other");
    json!({
        "nodes": [node("pkg", None), node("a", Some("pkg")), node("b", Some("pkg")), node("c", None), node("d", None),
                  node("e", None), node("f", None), node("g", None), node("h", None), x],
        "edges": [
            edge("ab", "calls", "a", Some("b")), edge("ba", "calls", "b", Some("a")), edge("bb", "calls", "b", Some("b")),
            edge("bc1", "calls", "b", Some("c")), edge("bc2", "owns", "b", Some("c")), edge("cb", "calls", "c", Some("b")),
            edge("cc", "calls", "c", Some("c")), edge("cd", "calls", "c", Some("d")), edge("de", "calls", "d", Some("e")),
            edge("ed", "calls", "e", Some("d")), edge("ef", "calls", "e", Some("f")), edge("fg", "calls", "f", Some("g")),
            edge("dx", "calls", "d", Some("x")),
            edge("ghost", "calls", "d", Some("nowhere")), edge("open", "calls", "e", None),
        ]
    })
}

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

fn load(demand: &Value) -> Vec<Value> {
    let loaded = call(
        json!({"op": "referenceBlocks", "graph": graph(), "revision": 7, "demands": demand["blocks"]}),
    );
    assert_eq!(loaded["ok"], true, "{loaded}");
    loaded["blocks"].as_array().unwrap().clone()
}

fn open_scope(anchors: &[&str], hops: u64) -> EngineSession {
    let mut s = EngineSession::default();
    let scope = json!({"kind": "neighbourhood", "anchors": anchors, "hops": hops});
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let answer = s.run_value(&json!({"op": "openScope", "open": true, "revision": 7,
            "blocks": blocks, "round": round, "scope": scope}));
        if answer["error"] == "demand" {
            blocks.extend(load(&answer["demand"]));
            continue;
        }
        assert_eq!(answer["ok"], true, "{answer}");
        return s;
    }
    panic!("the scope never opened");
}

/// The store's part, written as a plain level-by-level walk (the meaning of the plan, ADR 0052 section 1).
fn store_reach(plan: &Value) -> Vec<Value> {
    let g = graph();
    let kinds: BTreeMap<String, String> = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["id"].as_str().unwrap().into(),
                n["kind"].as_str().unwrap().into(),
            )
        })
        .collect();
    let types: Option<Vec<&str>> = plan["types"]
        .as_array()
        .map(|t| t.iter().map(|k| k.as_str().unwrap()).collect());
    let out = plan["direction"] == "out";
    let mut next: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for e in g["edges"].as_array().unwrap() {
        let Some(t) = e["target"].as_str() else {
            continue;
        };
        let s = e["source"].as_str().unwrap();
        if !kinds.contains_key(t) || !kinds.contains_key(s) {
            continue;
        }
        if types
            .as_ref()
            .is_some_and(|ty| !ty.contains(&e["kind"].as_str().unwrap()))
        {
            continue;
        }
        let (from, to) = if out { (s, t) } else { (t, s) };
        next.entry(from.into()).or_default().push(to.into());
    }
    let mut walked: BTreeMap<String, u64> = BTreeMap::new();
    for f in plan["from"].as_array().unwrap() {
        let id = f["id"].as_str().unwrap();
        if kinds.contains_key(id) {
            walked.insert(id.into(), f["level"].as_u64().unwrap());
        }
    }
    let mut reached: BTreeMap<String, u64> = BTreeMap::new();
    for level in 0..plan["hops"].as_u64().unwrap() {
        let here: Vec<String> = walked
            .iter()
            .filter(|(_, l)| **l == level)
            .map(|(i, _)| i.clone())
            .collect();
        for id in here {
            for to in next.get(&id).cloned().unwrap_or_default() {
                if reached.contains_key(&to) {
                    continue;
                }
                reached.insert(to.clone(), level + 1);
                walked.entry(to).or_insert(level + 1);
            }
        }
    }
    let mut rows: Vec<(u64, String)> = reached.into_iter().map(|(i, l)| (l, i)).collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.as_bytes().cmp(b.1.as_bytes())));
    let end: Option<BTreeSet<&str>> = plan["endKinds"]
        .as_array()
        .map(|k| k.iter().map(|k| k.as_str().unwrap()).collect());
    rows.into_iter()
        .filter(|(_, i)| end.as_ref().is_none_or(|e| e.contains(kinds[i].as_str())))
        .map(|(l, i)| json!({"id": i, "level": l, "kind": kinds[&i]}))
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Host {
    /// Runs `demand.continue` in its store.
    Capable,
    /// Ignores `continue`: loads blocks.
    Blocks,
    /// Tries the capability, the store answers `unsupported`: loads blocks.
    Unsupported,
}

/// What the loop saw: every answer in order, the plans the store ran, and the ids demanded after the rows were given.
#[derive(Default)]
struct Log {
    answers: Vec<Value>,
    ran: Vec<Value>,
    asked_after_rows: Vec<String>,
}

fn opt_in() -> Value {
    json!({"structure": true, "continuation": true})
}

fn continuing(s: &mut EngineSession, query: &str, host: Host, demand: Value) -> (Value, Log) {
    let mut log = Log::default();
    let mut blocks: Vec<Value> = Vec::new();
    let mut round = 0;
    let mut continued: Option<Value> = None;
    for _ in 0..40 {
        let mut request = json!({"op": "query", "query": query, "demand": demand, "blocks": blocks,
            "round": round, "storeRevision": 7});
        if let Some(c) = &continued {
            request["continued"] = c.clone();
        }
        let answer = s.run_value(&request);
        log.answers.push(answer.clone());
        if answer["error"] != "demand" {
            return (answer, log);
        }
        round = answer["demand"]["round"].as_u64().unwrap();
        let step = &answer["demand"]["continue"];
        if host == Host::Capable && continued.is_none() && step.is_object() {
            let plan = step["plan"].clone();
            log.ran.push(plan.clone());
            let rows = store_reach(&plan);
            continued = Some(json!({"token": step["token"], "rows": rows,
                "ran": {"statements": 1, "levels": rows.last().map_or(0, |r| r["level"].as_u64().unwrap())}}));
            continue;
        }
        if host == Host::Unsupported && continued.is_none() && step.is_object() {
            log.ran.push(json!({"unsupported": step["plan"]}));
        }
        if continued.is_some() {
            for id in answer["demand"]["blocks"][0]["ids"].as_array().unwrap() {
                log.asked_after_rows.push(id.as_str().unwrap().into());
            }
        }
        blocks.extend(load(&answer["demand"]));
    }
    panic!("the demand never ended");
}

fn rows(a: &Value) -> Value {
    assert_eq!(a["ok"], true, "{a}");
    a["rows"].clone()
}

const LIFTED: &str = "MATCH (n {id: 'a'})-[:calls*1..3]->(m) RETURN DISTINCT m.id ORDER BY m.id";

/// Queries of the subset, with the direction each must lift to.
fn liftable() -> Vec<(&'static str, &'static str)> {
    vec![
        (LIFTED, "out"),
        (
            "MATCH (n {id: 'a'})-[:calls*1..4]->(m) RETURN DISTINCT m.id ORDER BY m.id",
            "out",
        ),
        (
            "MATCH (n {id: 'g'})<-[*1..4]-(m) RETURN DISTINCT m.id ORDER BY m.id",
            "in",
        ),
        (
            "MATCH (n {id: 'a'})-[:calls|owns*1..3]->(m:k) RETURN DISTINCT m.id ORDER BY m.id LIMIT 3",
            "out",
        ),
        (
            "MATCH (n {id: 'a'})-[*1..6]->(m) RETURN DISTINCT m.id, m.kind ORDER BY m.id",
            "out",
        ),
        (
            "MATCH (n {id: 'a'})-[:calls*1..4]->(m) RETURN count(DISTINCT m) AS c",
            "out",
        ),
        (
            "MATCH (n {id: 'a'})-[:calls*1..6]->(m:other) RETURN DISTINCT m.id",
            "out",
        ),
    ]
}

/// Acceptance 6.
#[test]
fn the_engine_continues_in_the_store_and_the_rows_are_the_full_graphs() {
    let mut full = full_session();
    for (query, direction) in liftable() {
        let want = full.run_value(&json!({"op": "query", "query": query}));
        assert_eq!(want["ok"], true, "{query}: {want}");
        assert!(want["rowCount"].as_u64().unwrap() > 0, "{query}");
        // The scope holds one node of the walk only: the query's own anchor, or the node next to it.
        let base = if direction == "in" { "g" } else { "a" };
        let others: [&str; 2] = if direction == "in" {
            ["g", "f"]
        } else {
            ["a", "b"]
        };
        for anchor in others {
            let query = query.replace(&format!("{{id: '{base}'}}"), &format!("{{id: '{anchor}'}}"));
            let want = full.run_value(&json!({"op": "query", "query": query}));
            assert_eq!(want["ok"], true, "{query}: {want}");
            let mut s = open_scope(&[anchor], 0);
            let (got, log) = continuing(&mut s, &query, Host::Capable, opt_in());
            assert_eq!(rows(&got), rows(&want), "{query}");
            assert_eq!(got["completeness"]["complete"], true, "{query}: {got}");
            // The first answer carries the plan and the token beside the blocks.
            let first = &log.answers[0]["demand"];
            assert_eq!(first["continue"]["plan"]["op"], "reach", "{query}");
            assert_eq!(first["continue"]["plan"]["direction"], direction, "{query}");
            assert_eq!(first["continue"]["plan"]["from"][0]["id"], anchor);
            assert_eq!(first["continue"]["plan"]["from"][0]["level"], 0);
            assert!(first["blocks"].is_array(), "the fallback stays: {query}");
            let token = &first["continue"]["token"];
            assert_eq!(token["storeRevision"], 7);
            assert_eq!(token["n"], 1);
            assert!(token["q"].is_string() && token["p"].is_string());
            // One continue, and blocks for the row ids only (never the walked part, never the anchor).
            assert_eq!(log.ran.len(), 1, "{query}");
            let row_ids: BTreeSet<String> = store_reach(&log.ran[0])
                .iter()
                .map(|r| r["id"].as_str().unwrap().to_string())
                .collect();
            assert!(
                log.asked_after_rows.iter().all(|i| row_ids.contains(i)),
                "{query}: asked {:?}, rows {row_ids:?}",
                log.asked_after_rows
            );
            assert_eq!(got["continuation"], json!({"used": true}), "{query}");
        }
    }
}

/// Acceptance 7 and 13: without the capability, or with `unsupported`, the same rows by blocks.
#[test]
fn without_the_capability_the_rows_come_by_blocks() {
    let mut full = full_session();
    for host in [Host::Blocks, Host::Unsupported] {
        for (query, _) in liftable() {
            let want = rows(&full.run_value(&json!({"op": "query", "query": query})));
            let mut s = open_scope(&["a"], 0);
            let (got, log) = continuing(&mut s, query, host, opt_in());
            assert_eq!(rows(&got), want, "{query}");
            assert_eq!(
                got["continuation"],
                json!({"used": false, "reason": "blocks"}),
                "{query}"
            );
            // The first answer offers the plan, the later ones (the host chose blocks) do not.
            assert!(log.answers[0]["demand"]["continue"].is_object());
            for later in &log.answers[1..log.answers.len() - 1] {
                assert!(later["demand"]["continue"].is_null(), "{later}");
                // Acceptance 13: the record of a host on the blocks path.
                assert_eq!(later["progress"]["phase"], "blocks");
                assert_eq!(later["progress"]["reason"], "frontier");
            }
        }
    }
}

/// Acceptance 8.
#[test]
fn a_stale_or_foreign_token_is_refused_and_the_session_is_unchanged() {
    let mut s = open_scope(&["a"], 0);
    let before = s.run_value(&json!({"op": "exportSnapshot"}));
    let first = s.run_value(&json!({"op": "query", "query": LIFTED, "demand": opt_in(),
        "round": 0, "storeRevision": 7}));
    let step = first["demand"]["continue"].clone();
    let plan = step["plan"].clone();
    let good = json!({"token": step["token"], "rows": store_reach(&plan), "ran": {"statements": 1, "levels": 3}});
    let ask = |s: &mut EngineSession, query: &str, continued: Value| {
        s.run_value(
            &json!({"op": "query", "query": query, "demand": opt_in(), "round": 1,
            "storeRevision": 7, "continued": continued}),
        )
    };
    // The good one is answered (a demand for the row ids).
    let ok = ask(&mut s, LIFTED, good.clone());
    assert_eq!(ok["error"], "demand", "{ok}");
    // A token of an older revision: stale with the current one, no rows.
    let mut old = good.clone();
    old["token"]["storeRevision"] = json!(6);
    let stale = ask(&mut s, LIFTED, old);
    assert_eq!(stale["ok"], false);
    assert_eq!(stale["error"], "stale", "{stale}");
    assert_eq!(stale["storeRevision"], 7);
    assert!(stale["rows"].is_null());
    // A token of another query.
    let other = ask(
        &mut s,
        "MATCH (n {id: 'a'})-[:calls*1..2]->(m) RETURN DISTINCT m.id",
        good.clone(),
    );
    assert_eq!(other["ok"], false, "{other}");
    assert!(
        other["error"]
            .as_str()
            .unwrap()
            .contains("demand.continued is of another query"),
        "{other}"
    );
    // A plan that is not the one the engine lowers.
    let mut plan_hash = good.clone();
    plan_hash["token"]["p"] = json!("0000000000000000");
    let mismatch = ask(&mut s, LIFTED, plan_hash);
    assert_eq!(mismatch["error"], "continuationMismatch", "{mismatch}");
    // Rows the engine can check: out of order, a duplicate, a level above the bound or not above the frontier, a kind that is not asked.
    let rows_of = |f: &dyn Fn(&mut Vec<Value>)| {
        let mut c = good.clone();
        let mut r = c["rows"].as_array().unwrap().clone();
        f(&mut r);
        c["rows"] = json!(r);
        c
    };
    for (what, bad) in [
        ("order", rows_of(&|r| r.reverse())),
        ("duplicate", rows_of(&|r| r.push(r[0].clone()))),
        ("above the bound", rows_of(&|r| r[0]["level"] = json!(4))),
        (
            "the frontier's level",
            rows_of(&|r| r[0]["level"] = json!(0)),
        ),
        ("not a row", rows_of(&|r| r[0] = json!({"id": 3}))),
    ] {
        let answer = ask(&mut s, LIFTED, bad);
        assert_eq!(answer["error"], "continuationMismatch", "{what}: {answer}");
    }
    let labeled = "MATCH (n {id: 'a'})-[:calls*1..6]->(m:other) RETURN DISTINCT m.id";
    let step = s.run_value(&json!({"op": "query", "query": labeled, "demand": opt_in(),
        "round": 0, "storeRevision": 7}))["demand"]["continue"]
        .clone();
    assert_eq!(step["plan"]["endKinds"], json!(["other"]));
    let wrong_kind = json!({"token": step["token"], "rows": [{"id": "b", "level": 1, "kind": "k"}], "ran": {"statements": 1, "levels": 1}});
    let answer = ask(&mut s, labeled, wrong_kind);
    assert_eq!(answer["error"], "continuationMismatch", "{answer}");
    // None of this changed the session.
    assert_eq!(s.run_value(&json!({"op": "exportSnapshot"})), before);
    // `continued` without the opt-in, and the opt-in without `structure`, are refused.
    let bare = s.run_value(
        &json!({"op": "query", "query": LIFTED, "demand": {"structure": true},
        "round": 1, "storeRevision": 7, "continued": good}),
    );
    assert_eq!(bare["ok"], false, "{bare}");
    let alone =
        s.run_value(&json!({"op": "query", "query": LIFTED, "demand": {"continuation": true}}));
    assert_eq!(alone["ok"], false, "{alone}");
}

/// Acceptance 9: outside the subset, blocks only.
#[test]
fn a_query_outside_the_subset_demands_blocks_only() {
    let mut full = full_session();
    let outside = [
        "MATCH (n {id: 'a'})-[:calls*2..3]->(m) RETURN DISTINCT m.id ORDER BY m.id",
        "MATCH p = (n {id: 'a'})-[:calls*1..3]->(m) RETURN m.id, length(p) AS len ORDER BY m.id, len",
        "MATCH (n {id: 'a'})-[:calls*1..3]->(m) RETURN m.id ORDER BY m.id",
        "MATCH (n {id: 'a'})-[:calls*1..3]-(m) RETURN DISTINCT m.id ORDER BY m.id",
        "MATCH (n {id: 'a'})-[:calls*1..3]->(m {kind: 'k'}) RETURN DISTINCT m.id ORDER BY m.id",
        "MATCH (n {id: 'a'})-[:calls*1..3]->(m) RETURN DISTINCT n.id, m.id ORDER BY m.id",
        "MATCH (n {id: 'a'})-[:calls]->(m) RETURN DISTINCT m.id ORDER BY m.id",
        "MATCH (n:k)-[:calls*1..3]->(m) RETURN DISTINCT m.id ORDER BY m.id",
        "MATCH (n {id: 'a'})-[:calls*1..2]->(m)-[:calls*1..2]->(k) RETURN DISTINCT k.id ORDER BY k.id",
    ];
    for query in outside {
        let want = full.run_value(&json!({"op": "query", "query": query}));
        assert_eq!(want["ok"], true, "{query}: {want}");
        let mut s = open_scope(&["a"], 0);
        let (got, log) = continuing(&mut s, query, Host::Capable, opt_in());
        assert!(log.ran.is_empty(), "{query}");
        for a in &log.answers {
            assert!(a["demand"]["continue"].is_null(), "{query}: {a}");
        }
        if !query.contains("n:k") {
            assert_eq!(rows(&got), rows(&want), "{query}");
        }
        assert_eq!(
            got["continuation"],
            json!({"used": false, "reason": "notLifted"}),
            "{query}: {got}"
        );
    }
}

/// The paging cursor: `more` asks for the next page of the same plan.
#[test]
fn rows_given_in_pages_follow_the_cursor() {
    let mut s = open_scope(&["a"], 0);
    let paging = json!({"structure": true, "continuation": true, "maxDemand": 2});
    let first = s.run_value(&json!({"op": "query", "query": LIFTED, "demand": paging,
        "round": 0, "storeRevision": 7}));
    let step = &first["demand"]["continue"];
    assert_eq!(step["limit"], 2);
    let all = store_reach(&step["plan"]);
    assert!(all.len() > 2);
    // Page 1 with a cursor: the engine asks for the rest, with `after` and the same plan.
    let after = json!({"level": all[1]["level"], "id": all[1]["id"]});
    let page = json!({"token": step["token"], "rows": all[..2], "more": {"after": after},
        "ran": {"statements": 1, "levels": 3}});
    let second = s.run_value(&json!({"op": "query", "query": LIFTED, "demand": paging,
        "round": 1, "storeRevision": 7, "continued": page}));
    assert_eq!(second["error"], "demand", "{second}");
    let again = &second["demand"]["continue"];
    assert_eq!(again["plan"], step["plan"]);
    assert_eq!(again["after"], after);
    assert_eq!(again["limit"], 2);
    assert_eq!(second["progress"]["phase"], "store");
    assert_eq!(second["demand"]["round"], 2);
    // The whole, in the order of the pages, is accepted; the blocks asked for are the row ids.
    let done = json!({"token": again["token"], "rows": all, "ran": {"statements": 1, "levels": 3}});
    let third = s.run_value(&json!({"op": "query", "query": LIFTED, "demand": opt_in(),
        "round": 2, "storeRevision": 7, "continued": done}));
    assert_eq!(third["error"], "demand", "{third}");
    let asked: Vec<&str> = third["demand"]["blocks"][0]["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap())
        .collect();
    // The anchor is a member whose edges the session holds: it needs no block, though a cycle brings it back as a row.
    let mut expected: Vec<&str> = all
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .filter(|id| *id != "a")
        .collect();
    expected.sort();
    assert_eq!(asked, expected);
}

/// Acceptance 10, 11, 12 and 13: the progress record.
#[test]
fn the_progress_record_says_where_the_query_stands() {
    // 10: two rounds of blocks.
    let walk = "MATCH (n {id: 'a'})-[:calls*1..4]->(m) RETURN DISTINCT m.id ORDER BY m.id";
    let mut s = open_scope(&["a"], 1);
    let (last, log) = continuing(&mut s, walk, Host::Blocks, opt_in());
    let demands: Vec<&Value> = log
        .answers
        .iter()
        .filter(|a| a["error"] == "demand")
        .collect();
    assert_eq!(demands.len(), 2, "{:?}", log.answers);
    for (i, d) in demands.iter().enumerate() {
        let round = i as u64 + 1;
        // The first demand of a lifted query says "store" (the engine cannot know the host's capability); the next one blocks.
        let phase = if i == 0 { "store" } else { "blocks" };
        assert_eq!(d["progress"]["phase"], phase, "{d}");
        assert_eq!(d["progress"]["round"], round);
        assert_eq!(d["progress"]["pending"]["blocks"], d["demandSize"]);
        assert!(d["progress"]["pending"]["rows"].is_null());
        assert!(d["progress"]["estimate"].is_null());
        assert!(d["progress"]["maxRounds"].is_null());
    }
    assert_eq!(demands[0]["progress"]["reason"], "continuation");
    assert_eq!(demands[1]["progress"]["reason"], "frontier");
    assert_eq!(last["progress"]["phase"], "done");
    assert!(last["progress"]["reason"].is_null());
    assert_eq!(last["progress"]["round"], 2);
    // The same request gives the same record every time.
    let mut again = open_scope(&["a"], 1);
    let (last2, log2) = continuing(&mut again, walk, Host::Blocks, opt_in());
    assert_eq!(last, last2);
    assert_eq!(log.answers, log2.answers);

    // 11: the store continues.
    let mut s = open_scope(&["a"], 0);
    let (last, log) = continuing(&mut s, LIFTED, Host::Capable, opt_in());
    let first = &log.answers[0];
    assert_eq!(first["progress"]["phase"], "store");
    assert_eq!(first["progress"]["reason"], "continuation");
    assert_eq!(first["progress"]["round"], 1);
    assert!(first["progress"]["pending"]["rows"].is_null());
    assert!(first["progress"]["estimate"].is_null());
    assert!(first["progress"]["store"].is_null());
    let second = &log.answers[1];
    let ids = second["demand"]["blocks"][0]["ids"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(second["progress"]["phase"], "blocks");
    assert_eq!(second["progress"]["pending"]["blocks"], ids);
    assert_eq!(
        second["progress"]["store"],
        json!({"statements": 1, "levels": 3})
    );
    assert_eq!(last["progress"]["phase"], "done");
    assert_eq!(
        last["progress"]["store"],
        json!({"statements": 1, "levels": 3})
    );

    // 12: a paged demand (a query outside the subset, so that the demand is the blocks').
    let wide = "MATCH (n {id: 'b'})-[*1..2]-(m) RETURN DISTINCT m.id ORDER BY m.id";
    let mut s = open_scope(&["b"], 0);
    let page =
        json!({"structure": true, "continuation": true, "maxDemand": 1, "onTooLarge": "page"});
    let answer = s.run_value(
        &json!({"op": "query", "query": wide, "demand": page, "round": 0, "storeRevision": 7}),
    );
    assert_eq!(answer["error"], "demand", "{answer}");
    let left = answer["demand"]["leftOut"]["ids"].as_array().unwrap().len();
    assert!(left > 0, "{answer}");
    assert_eq!(answer["progress"]["phase"], "blocks");
    assert_eq!(answer["progress"]["reason"], "page");
    assert_eq!(answer["progress"]["pending"]["blocks"], 1);
    assert_eq!(
        answer["progress"]["estimate"],
        json!({"kind": "blocks", "value": left, "bound": "atLeast", "exact": false})
    );
    // No field of the record is a time, and an estimate is never exact.
    let text = answer["progress"].to_string();
    for word in ["ms", "seconds", "duration", "rate", "eta"] {
        assert!(!text.contains(&format!("\"{word}")), "{text}");
    }
}

/// A request without `continuation: true` is answered as before: no new key, and the same bytes as the same request with the opt-in
/// minus what the opt-in adds.
#[test]
fn requests_without_the_opt_in_are_unchanged() {
    for query in [
        LIFTED,
        "MATCH (n {id: 'b'})-[*1..2]-(m) RETURN DISTINCT m.id ORDER BY m.id",
    ] {
        let mut plain = open_scope(&["a"], 0);
        let mut opted = open_scope(&["a"], 0);
        let mut blocks: Vec<Value> = Vec::new();
        for round in 0..10 {
            let request = |demand: Value, blocks: &Vec<Value>| {
                json!({"op": "query", "query": query, "demand": demand,
                "blocks": blocks, "round": round, "storeRevision": 7})
            };
            let a = plain.run_value(&request(json!({"structure": true}), &blocks));
            let mut b = opted.run_value(&request(opt_in(), &blocks));
            if b["demand"].is_object() {
                b["demand"].as_object_mut().unwrap().remove("continue");
            }
            for key in ["progress", "continuation"] {
                b.as_object_mut().unwrap().remove(key);
            }
            assert_eq!(a, b, "{query} round {round}");
            assert!(a["progress"].is_null() && a["continuation"].is_null());
            assert!(a["demand"]["continue"].is_null());
            if a["error"] != "demand" {
                break;
            }
            blocks.extend(load(&a["demand"]));
        }
    }
}

/// SKIP and LIMIT are lifted only after a total ORDER BY; an unbounded `*` is not lifted (the executor's own limit applies); both are
/// answered as the full graph answers them.
#[test]
fn what_the_store_cannot_reproduce_is_not_lifted() {
    let mut full = full_session();
    for (query, max_hops) in [
        ("MATCH (n {id: 'a'})-[:calls*1..4]->(m) RETURN DISTINCT m.id LIMIT 3", None),
        ("MATCH (n {id: 'a'})-[:calls*1..4]->(m) RETURN DISTINCT m.id SKIP 2", None),
        ("MATCH (n {id: 'a'})-[:calls*1..4]->(m) RETURN DISTINCT m.id, m.kind ORDER BY m.kind LIMIT 3", None),
        ("MATCH (n {id: 'a'})-[*]->(m) RETURN DISTINCT m.id ORDER BY m.id", Some(2)),
    ] {
        let mut want = json!({"op": "query", "query": query});
        let mut s = open_scope(&["a"], 0);
        let mut demand = opt_in();
        let _ = &mut demand;
        if let Some(h) = max_hops {
            want["maxHops"] = json!(h);
        }
        let want = full.run_value(&want);
        let mut blocks: Vec<Value> = Vec::new();
        let mut round = 0;
        let got = loop {
            let mut r = json!({"op": "query", "query": query, "demand": demand, "blocks": blocks,
                "round": round, "storeRevision": 7});
            if let Some(h) = max_hops {
                r["maxHops"] = json!(h);
            }
            let a = s.run_value(&r);
            assert!(a["demand"]["continue"].is_null(), "{query}: {a}");
            if a["error"] != "demand" {
                break a;
            }
            round = a["demand"]["round"].as_u64().unwrap();
            blocks.extend(load(&a["demand"]));
        };
        assert_eq!(got["ok"], want["ok"], "{query}: {got} / {want}");
        if want["ok"] == true {
            assert_eq!(got["rows"], want["rows"], "{query}");
        }
        assert_eq!(got["continuation"]["reason"], "notLifted", "{query}");
    }
}

/// Refusals carry no progress; `continuation: false` is no opt-in.
#[test]
fn refusals_have_no_progress_and_false_is_absent() {
    let mut s = open_scope(&["a"], 0);
    let stale = s.run_value(&json!({"op": "query", "query": LIFTED, "demand": opt_in(),
        "round": 0, "storeRevision": 6}));
    assert_eq!(stale["error"], "stale");
    assert!(stale["progress"].is_null(), "{stale}");
    let off = json!({"structure": true, "continuation": false});
    let a = s.run_value(
        &json!({"op": "query", "query": LIFTED, "demand": off, "round": 0, "storeRevision": 7}),
    );
    let b = s.run_value(&json!({"op": "query", "query": LIFTED, "demand": {"structure": true}, "round": 0, "storeRevision": 7}));
    assert_eq!(a, b);
}
