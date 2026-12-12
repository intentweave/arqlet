//! ADR 0044, addendum "the first page when the demand is too large" (provisional): a traversal on a scope session whose demand is
//! over `maxDemand` answers the first page, marked incomplete, when the request says `onTooLarge: "page"`; without the key it
//! refuses as before. The criteria are numbered as in the addendum. The expected values are derived by hand from the graph.
//! Only with the cargo feature `query`.
#![cfg(feature = "query")]
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

fn node(id: &str) -> Value {
    json!({"id": id, "kind": "k", "label": id})
}

fn edge(id: &str, s: &str, t: &str) -> Value {
    json!({"id": id, "kind": "calls", "source": s, "target": t})
}

/// A member `m`, a hub `H` that is not a member (`m -> H`), `H -> c1..c4`, `ci -> di`.
fn graph() -> Value {
    let mut nodes = vec![node("m"), node("H")];
    let mut edges = vec![edge("mh", "m", "H")];
    for i in 1..=4 {
        nodes.push(node(&format!("c{i}")));
        nodes.push(node(&format!("d{i}")));
        edges.push(edge(&format!("hc{i}"), "H", &format!("c{i}")));
        edges.push(edge(&format!("cd{i}"), &format!("c{i}"), &format!("d{i}")));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn load(demand: &Value, extra: &[&str]) -> Vec<Value> {
    let mut demands = demand["blocks"].as_array().unwrap().clone();
    for d in demands.iter_mut() {
        let ids = d["ids"].as_array_mut().unwrap();
        for e in extra {
            ids.push(json!(e));
        }
    }
    let loaded =
        call(json!({"op": "referenceBlocks", "graph": graph(), "revision": 7, "demands": demands}));
    assert_eq!(loaded["ok"], true, "{loaded}");
    loaded["blocks"].as_array().unwrap().clone()
}

/// The scope of `m` with no hop: `m` is the only member and `H` a stub.
fn session() -> EngineSession {
    let mut s = EngineSession::default();
    let mut blocks: Vec<Value> = Vec::new();
    let scope = json!({"kind": "neighbourhood", "anchors": ["m"], "hops": 0});
    for round in 0..20 {
        let a = s.run_value(
            &json!({"op": "openScope", "open": true, "revision": 7, "blocks": blocks,
            "round": round, "scope": scope}),
        );
        if a["error"] == "demand" {
            blocks.extend(load(&a["demand"], &[]));
            continue;
        }
        assert_eq!(a["ok"], true, "{a}");
        return s;
    }
    panic!("the scope never opened");
}

const Q: &str = "MATCH (n {id: 'H'})-[*1..3]->(x) RETURN DISTINCT x.id ORDER BY x.id";
const COUNT: &str = "MATCH (n {id: 'H'})-[*1..3]->(x) RETURN count(DISTINCT x) AS c";

#[derive(Clone, Default)]
struct Run {
    reverse: bool,
    pad: &'static [&'static str],
    threads: Option<u64>,
    revision: Option<u64>,
}

/// One page: the loop of a host from `blocks`. The ids demanded in each round and the answer; the blocks are kept in `blocks`.
fn page(
    s: &mut EngineSession,
    query: &str,
    demand: Value,
    blocks: &mut Vec<Value>,
    run: &Run,
) -> (Value, Vec<Vec<String>>) {
    let mut demand = demand;
    let mut asked = Vec::new();
    for round in 0..30 {
        let mut b = blocks.clone();
        if run.reverse {
            b.reverse();
        }
        let mut request = json!({"op": "query", "query": query, "demand": demand, "blocks": b,
            "round": round, "storeRevision": run.revision.unwrap_or(7)});
        if let Some(t) = run.threads {
            request["threads"] = json!(t);
        }
        let a = s.run_value(&request);
        if a["error"] != "demand" {
            return (a, asked);
        }
        asked.push(
            a["demand"]["blocks"][0]["ids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i.as_str().unwrap().to_string())
                .collect(),
        );
        // The host carries what the engine says to carry.
        if let Some(left) = a["demand"].get("leftOut") {
            demand["leftOut"] = left.clone();
        }
        blocks.extend(load(&a["demand"], run.pad));
    }
    panic!("the demand never ended");
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap().to_string())
        .collect()
}

fn column(a: &Value) -> Vec<String> {
    assert_eq!(a["ok"], true, "{a}");
    a["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[0].as_str().unwrap().to_string())
        .collect()
}

fn paged() -> Value {
    json!({"structure": true, "maxDemand": 2, "onTooLarge": "page"})
}

/// The blocks of `H` only, the host's state before the round that is too large.
fn with_hub() -> Vec<Value> {
    load(
        &json!({"blocks": [{"on": "adjacency", "ids": ["H"], "direction": "both"}]}),
        &[],
    )
}

#[test]
fn criterion_1_without_the_key_the_refusal_is_unchanged() {
    let mut s = session();
    let blocks = with_hub();
    let a = s.run_value(
        &json!({"op": "query", "query": Q, "demand": {"structure": true, "maxDemand": 2},
        "blocks": blocks, "round": 1, "storeRevision": 7}),
    );
    assert_eq!(a["ok"], false, "{a}");
    assert_eq!(a["error"], "demandTooLarge", "{a}");
    assert_eq!(a["demandSize"], 4);
    assert_eq!(a["maxDemand"], 2);
    assert!(a.get("rows").is_none(), "{a}");
    // "refuse" is the same bytes as no key.
    let b = s.run_value(&json!({"op": "query", "query": Q,
        "demand": {"structure": true, "maxDemand": 2, "onTooLarge": "refuse"},
        "blocks": blocks, "round": 1, "storeRevision": 7}));
    assert_eq!(a.to_string(), b.to_string());
}

#[test]
fn criterion_2_the_first_page_has_the_rows_and_the_markers() {
    let mut s = session();
    let mut blocks = Vec::new();
    let (a, asked) = page(&mut s, Q, paged(), &mut blocks, &Run::default());
    assert_eq!(
        json!(asked),
        json!([["H"], ["c1", "c2"], ["d1", "d2"]]),
        "{a}"
    );
    assert_eq!(column(&a), ["c1", "c2", "c3", "c4", "d1", "d2"], "{a}");
    let c = &a["completeness"];
    assert_eq!(c["complete"], false, "{a}");
    assert_eq!(c["reason"], "demandSize");
    assert_eq!(c["rows"], "subset");
    assert_eq!(c["storeRevision"], 7);
    assert_eq!(
        c["page"],
        json!({"n": 1, "limit": 2, "left": 2, "leftIds": ["c3", "c4"],
               "next": {"n": 1, "storeRevision": 7}})
    );
}

#[test]
fn the_demand_of_the_round_that_is_too_large_carries_the_left_out_ids() {
    let mut s = session();
    let blocks = with_hub();
    let a = s.run_value(
        &json!({"op": "query", "query": Q, "demand": paged(), "blocks": blocks,
        "round": 1, "storeRevision": 7}),
    );
    assert_eq!(a["error"], "demand", "{a}");
    assert_eq!(ids(&a["demand"]["blocks"][0]["ids"]), ["c1", "c2"]);
    assert_eq!(a["demandSize"], 2);
    assert_eq!(
        a["demand"]["leftOut"],
        json!({"n": 1, "ids": ["c3", "c4"], "storeRevision": 7})
    );
}

#[test]
fn criterion_3_a_monotone_plan_is_a_subset_and_another_is_unknown() {
    let mut s = session();
    let mut blocks = Vec::new();
    let (a, _) = page(&mut s, COUNT, paged(), &mut blocks, &Run::default());
    // The loaded part has c1..c4 and d1, d2; the full answer is 8: the count is not claimed.
    assert_eq!(a["rows"], json!([[6]]), "{a}");
    assert_eq!(a["completeness"]["rows"], "unknown");
    assert_eq!(a["completeness"]["complete"], false);
    // LIMIT and ORDER BY ... LIMIT are not a prefix of the full answer.
    for q in [
        "MATCH (n {id: 'H'})-[*1..3]->(x) RETURN x.id ORDER BY x.id LIMIT 3",
        "MATCH (n {id: 'H'})-[*1..3]->(x) RETURN x.id SKIP 1",
    ] {
        let mut blocks = Vec::new();
        let (a, _) = page(&mut s, q, paged(), &mut blocks, &Run::default());
        assert_eq!(a["completeness"]["rows"], "unknown", "{q}: {a}");
    }
    // A sorted monotone plan without LIMIT is a sorted subset.
    let mut blocks = Vec::new();
    let (a, _) = page(&mut s, Q, paged(), &mut blocks, &Run::default());
    assert_eq!(a["completeness"]["rows"], "subset");
}

#[test]
fn criterion_4_the_continuation_fetches_the_next_page_and_the_last_is_complete() {
    let mut s = session();
    let mut blocks = Vec::new();
    let (first, _) = page(&mut s, Q, paged(), &mut blocks, &Run::default());
    let next = first["completeness"]["page"]["next"].clone();
    let mut demand = paged();
    demand["after"] = next;
    let (second, asked) = page(&mut s, Q, demand, &mut blocks, &Run::default());
    assert_eq!(
        json!(asked),
        json!([["c3", "c4"], ["d3", "d4"]]),
        "{second}"
    );
    assert_eq!(
        column(&second),
        ["c1", "c2", "c3", "c4", "d1", "d2", "d3", "d4"]
    );
    assert_eq!(second["completeness"]["complete"], true, "{second}");
    assert_eq!(second["completeness"]["page"], json!({"n": 2, "left": 0}));
    // The full graph's rows.
    let mut full = EngineSession::new();
    let imported =
        full.run_value(&json!({"op": "import", "graph": graph(), "limit": 100, "scene": false}));
    assert_eq!(imported["ok"], true);
    let want = full.run_value(&json!({"op": "query", "query": Q}));
    assert_eq!(second["rows"], want["rows"], "{second}");
    // The rows of the page before are among those of the next (a superset, not a slice).
    for r in first["rows"].as_array().unwrap() {
        assert!(second["rows"].as_array().unwrap().contains(r));
    }
}

#[test]
fn criterion_5_a_cursor_of_another_store_revision_is_stale() {
    let mut s = session();
    let mut blocks = Vec::new();
    let (first, _) = page(&mut s, Q, paged(), &mut blocks, &Run::default());
    let mut next = first["completeness"]["page"]["next"].clone();
    next["storeRevision"] = json!(8);
    let a = s.run_value(&json!({"op": "query", "query": Q,
        "demand": {"structure": true, "maxDemand": 2, "onTooLarge": "page", "after": next},
        "blocks": blocks, "round": 0}));
    assert_eq!(a["ok"], false, "{a}");
    assert_eq!(a["error"], "stale", "{a}");
    assert_eq!(a["storeRevision"], 7);
    assert!(a.get("rows").is_none());
    // The same for the left-out set.
    let a = s.run_value(&json!({"op": "query", "query": Q,
        "demand": {"structure": true, "maxDemand": 2, "onTooLarge": "page",
                   "leftOut": {"n": 1, "ids": ["c3"], "storeRevision": 8}},
        "blocks": with_hub(), "round": 2}));
    assert_eq!(a["error"], "stale", "{a}");
    // The request's own revision.
    let b = s.run_value(
        &json!({"op": "query", "query": Q, "demand": paged(), "blocks": with_hub(),
        "round": 1, "storeRevision": 8}),
    );
    assert_eq!(b["error"], "stale", "{b}");
    // A cursor or a left-out set without the key is an error, and so is an unknown value.
    for demand in [
        json!({"structure": true, "after": {"n": 1, "storeRevision": 7}}),
        json!({"structure": true, "leftOut": {"n": 1, "ids": [], "storeRevision": 7}}),
        json!({"structure": true, "onTooLarge": "all"}),
    ] {
        let e = s.run_value(
            &json!({"op": "query", "query": Q, "demand": demand, "blocks": [],
            "round": 0, "storeRevision": 7}),
        );
        assert_eq!(e["ok"], false, "{e}");
        assert_ne!(e["error"], "stale", "{e}");
    }
}

#[test]
fn criterion_6_the_answer_is_deterministic_for_any_block_order_padding_threads_and_path() {
    let mut s = session();
    let mut blocks = Vec::new();
    let (base, asked) = page(&mut s, Q, paged(), &mut blocks, &Run::default());
    for run in [
        Run {
            reverse: true,
            ..Run::default()
        },
        Run {
            threads: Some(1),
            ..Run::default()
        },
        Run {
            threads: Some(4),
            ..Run::default()
        },
        Run {
            pad: &["m"],
            ..Run::default()
        },
    ] {
        let mut blocks = Vec::new();
        let (a, again) = page(&mut s, Q, paged(), &mut blocks, &run);
        assert_eq!(asked, again);
        assert_eq!(base.to_string(), a.to_string());
    }
    // The text path (a stateless request with the session's snapshot) gives the same answer text.
    let exported = s.run_value(&json!({"op": "export"}));
    let snapshot = exported["snapshot"].clone();
    let mut blocks: Vec<Value> = Vec::new();
    let mut demand = paged();
    for round in 0..30 {
        let a = call(
            json!({"op": "query", "snapshot": snapshot, "query": Q, "demand": demand,
            "blocks": blocks, "round": round, "storeRevision": 7}),
        );
        if a["error"] == "demand" {
            if let Some(left) = a["demand"].get("leftOut") {
                demand["leftOut"] = left.clone();
            }
            blocks.extend(load(&a["demand"], &[]));
            continue;
        }
        assert_eq!(base.to_string(), a.to_string());
        return;
    }
    panic!("the demand never ended");
}
