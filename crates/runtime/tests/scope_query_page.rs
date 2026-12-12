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

/// A member `m`, a hub `H` that is not a member (`m -> H`), `H -> c1..c4`, `ci -> di`, and four isolated nodes `x1..x4`.
fn graph() -> Value {
    let mut nodes = vec![node("m"), node("H")];
    let mut edges = vec![edge("mh", "m", "H")];
    for i in 1..=4 {
        nodes.push(node(&format!("c{i}")));
        nodes.push(node(&format!("d{i}")));
        nodes.push(node(&format!("x{i}")));
        edges.push(edge(&format!("hc{i}"), "H", &format!("c{i}")));
        edges.push(edge(&format!("cd{i}"), &format!("c{i}"), &format!("d{i}")));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn load(g: &Value, demand: &Value, extra: &[&str]) -> Vec<Value> {
    let mut demands = demand["blocks"].as_array().unwrap().clone();
    for d in demands.iter_mut() {
        let ids = d["ids"].as_array_mut().unwrap();
        for e in extra {
            ids.push(json!(e));
        }
    }
    let loaded =
        call(json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": demands}));
    assert_eq!(loaded["ok"], true, "{loaded}");
    loaded["blocks"].as_array().unwrap().clone()
}

/// The scope of `anchor` with no hop: the anchor is the only member and its neighbours are stubs.
fn session_of(g: &Value, anchor: &str) -> EngineSession {
    let mut s = EngineSession::default();
    let mut blocks: Vec<Value> = Vec::new();
    let scope = json!({"kind": "neighbourhood", "anchors": [anchor], "hops": 0});
    for round in 0..20 {
        let a = s.run_value(
            &json!({"op": "openScope", "open": true, "revision": 7, "blocks": blocks,
            "round": round, "scope": scope}),
        );
        if a["error"] == "demand" {
            blocks.extend(load(g, &a["demand"], &[]));
            continue;
        }
        assert_eq!(a["ok"], true, "{a}");
        return s;
    }
    panic!("the scope never opened");
}

fn session() -> EngineSession {
    session_of(&graph(), "m")
}

const Q: &str = "MATCH (n {id: 'H'})-[*1..3]->(x) RETURN DISTINCT x.id ORDER BY x.id";
const COUNT: &str = "MATCH (n {id: 'H'})-[*1..3]->(x) RETURN count(DISTINCT x) AS c";

#[derive(Clone, Default)]
struct Run {
    reverse: bool,
    pad: &'static [&'static str],
    threads: Option<u64>,
}

/// One page: the loop of a host from `blocks`. The ids demanded in each round and the answer; the blocks are kept in `blocks`.
fn page_of(
    s: &mut EngineSession,
    g: &Value,
    query: &str,
    demand: Value,
    blocks: &mut Vec<Value>,
    run: &Run,
) -> (Value, Vec<Vec<String>>) {
    let mut demand = demand;
    let mut asked = Vec::new();
    for round in 0..60 {
        let mut b = blocks.clone();
        if run.reverse {
            b.reverse();
        }
        let mut request = json!({"op": "query", "query": query, "demand": demand, "blocks": b,
            "round": round, "storeRevision": 7});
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
        blocks.extend(load(g, &a["demand"], run.pad));
    }
    panic!("the demand never ended");
}

fn page(
    s: &mut EngineSession,
    query: &str,
    demand: Value,
    blocks: &mut Vec<Value>,
    run: &Run,
) -> (Value, Vec<Vec<String>>) {
    page_of(s, &graph(), query, demand, blocks, run)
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
        &graph(),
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
    // A key of a later stage is refused with the text of 8a.
    let c = s.run_value(
        &json!({"op": "query", "query": Q, "demand": {"structure": true, "maxRounds": 3},
        "blocks": [], "round": 0}),
    );
    assert_eq!(
        c["error"],
        "query demand.maxRounds is not supported yet (stage 8a takes `structure` and `maxDemand`)"
    );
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
    let next = &c["page"]["next"];
    assert_eq!(next["n"], 1);
    assert_eq!(next["storeRevision"], 7);
    assert!(next["q"].is_string());
    let mut page = c["page"].clone();
    page.as_object_mut().unwrap().remove("next");
    assert_eq!(
        page,
        json!({"n": 1, "limit": 2, "left": 2, "leftIds": ["c3", "c4"]})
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
    let left = &a["demand"]["leftOut"];
    assert_eq!(left["n"], 1);
    assert_eq!(left["ids"], json!(["c3", "c4"]));
    assert_eq!(left["storeRevision"], 7);
    assert!(left["q"].is_string());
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
    for q in [
        "MATCH (n {id: 'H'})-[*1..3]->(x) RETURN x.id ORDER BY x.id LIMIT 3",
        "MATCH (n {id: 'H'})-[*1..3]->(x) RETURN x.id SKIP 1",
        "MATCH (n {id: 'H'}) OPTIONAL MATCH (n)-[*1..3]->(x) RETURN x.id",
        "MATCH (n {id: 'H'})-[*1..3]->(x) WHERE NOT EXISTS { MATCH (x)-[:calls]->() } RETURN x.id",
    ] {
        let mut blocks = Vec::new();
        let (a, _) = page(&mut s, q, paged(), &mut blocks, &Run::default());
        assert_eq!(a["completeness"]["complete"], false, "{q}: {a}");
        assert_eq!(a["completeness"]["rows"], "unknown", "{q}: {a}");
    }
    // A monotone plan: DISTINCT with and without ORDER BY (no LIMIT) is a subset.
    for q in [Q, "MATCH (n {id: 'H'})-[*1..3]->(x) RETURN DISTINCT x.id"] {
        let mut blocks = Vec::new();
        let (a, _) = page(&mut s, q, paged(), &mut blocks, &Run::default());
        assert_eq!(a["completeness"]["complete"], false, "{q}: {a}");
        assert_eq!(a["completeness"]["rows"], "subset", "{q}: {a}");
    }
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
    let want = full(&graph(), Q);
    assert_eq!(second["rows"], want["rows"], "{second}");
    // The rows of the page before are among those of the next (a superset, not a slice).
    for r in first["rows"].as_array().unwrap() {
        assert!(second["rows"].as_array().unwrap().contains(r));
    }
}

fn full(g: &Value, query: &str) -> Value {
    let mut full = EngineSession::new();
    let imported =
        full.run_value(&json!({"op": "import", "graph": g, "limit": 100, "scene": false}));
    assert_eq!(imported["ok"], true, "{imported}");
    full.run_value(&json!({"op": "query", "query": query}))
}

#[test]
fn criterion_5_a_cursor_of_another_store_revision_is_stale_and_a_bad_token_is_an_error() {
    let mut s = session();
    let mut blocks = Vec::new();
    let (first, _) = page(&mut s, Q, paged(), &mut blocks, &Run::default());
    let next = first["completeness"]["page"]["next"].clone();
    let with = |token: &Value, key: &str, blocks: &Value| -> Value {
        let mut demand = paged();
        demand[key] = token.clone();
        json!({"op": "query", "query": Q, "demand": demand, "blocks": blocks, "round": 0})
    };
    let mut stale = next.clone();
    stale["storeRevision"] = json!(8);
    let a = s.run_value(&with(&stale, "after", &json!(blocks)));
    assert_eq!(a["ok"], false, "{a}");
    assert_eq!(a["error"], "stale", "{a}");
    assert_eq!(a["storeRevision"], 7);
    assert!(a.get("rows").is_none());
    // The same for the left-out set.
    let hub = s.run_value(
        &json!({"op": "query", "query": Q, "demand": paged(), "blocks": with_hub(),
        "round": 1, "storeRevision": 7}),
    );
    let mut left = hub["demand"]["leftOut"].clone();
    left["storeRevision"] = json!(8);
    let a = s.run_value(&with(&left, "leftOut", &json!(with_hub())));
    assert_eq!(a["error"], "stale", "{a}");
    // The request's own revision.
    let b = s.run_value(
        &json!({"op": "query", "query": Q, "demand": paged(), "blocks": with_hub(),
        "round": 1, "storeRevision": 8}),
    );
    assert_eq!(b["error"], "stale", "{b}");
    // A token without its revision, with another query's hash, or with a page number out of range is an error (not accepted).
    let mut no_revision = next.clone();
    no_revision.as_object_mut().unwrap().remove("storeRevision");
    let mut other_query = next.clone();
    other_query["q"] = json!("0000000000000000");
    let mut huge = next.clone();
    huge["n"] = json!(u64::MAX);
    let mut zero = next.clone();
    zero["n"] = json!(0);
    for token in [no_revision, other_query, huge, zero] {
        let e = s.run_value(&with(&token, "after", &json!(blocks)));
        assert_eq!(e["ok"], false, "{e}");
        assert_ne!(e["error"], "stale", "{e}");
        assert!(e["error"].as_str().unwrap().contains("demand.after"), "{e}");
    }
    // A cursor or a left-out set without the key is an error, and so is an unknown value.
    left["storeRevision"] = json!(7);
    for demand in [
        json!({"structure": true, "after": next}),
        json!({"structure": true, "leftOut": left}),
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
            blocks.extend(load(&graph(), &a["demand"], &[]));
            continue;
        }
        assert_eq!(base.to_string(), a.to_string());
        return;
    }
    panic!("the demand never ended");
}

#[test]
fn a_left_out_id_the_plan_names_is_not_read_as_complete() {
    // Four anchors in a UNION, more than `maxDemand` (2): x3 and x4 are left out, and the plan names them.
    let q = "MATCH (a {id: 'x1'}) RETURN a.id UNION MATCH (a {id: 'x2'}) RETURN a.id \
             UNION MATCH (a {id: 'x3'}) RETURN a.id UNION MATCH (a {id: 'x4'}) RETURN a.id";
    let mut s = session();
    let mut blocks = Vec::new();
    let (a, asked) = page(&mut s, q, paged(), &mut blocks, &Run::default());
    assert_eq!(json!(asked), json!([["x1", "x2"]]), "{a}");
    let c = &a["completeness"];
    assert_eq!(c["complete"], false, "{a}");
    assert_eq!(c["reason"], "demandSize");
    assert_eq!(c["page"]["left"], 2);
    assert_eq!(c["page"]["leftIds"], json!(["x3", "x4"]));
    assert_eq!(column(&a), ["x1", "x2"]);
    // The next page finishes it, and equals the full graph's rows (as a set: UNION's order is the plan's).
    let mut demand = paged();
    demand["after"] = c["page"]["next"].clone();
    let (b, _) = page(&mut s, q, demand, &mut blocks, &Run::default());
    assert_eq!(b["completeness"]["complete"], true, "{b}");
    let mut got = column(&b);
    got.sort();
    assert_eq!(got, ["x1", "x2", "x3", "x4"]);
    // A forged left-out set (ids the graph neither has nor certified absent) cannot make an answer complete.
    let forged = json!({"structure": true, "maxDemand": 2, "onTooLarge": "page",
        "leftOut": {"n": 1, "ids": ["nobody"], "storeRevision": 7, "q": c["page"]["next"]["q"]}});
    let f = s.run_value(
        &json!({"op": "query", "query": q, "demand": forged, "blocks": blocks,
        "round": 3, "storeRevision": 7}),
    );
    assert_eq!(f["completeness"]["complete"], false, "{f}");
    assert_eq!(f["completeness"]["page"]["leftIds"], json!(["nobody"]));
}

#[test]
fn a_page_that_read_a_property_outside_the_session_claims_no_rows() {
    // `x.k IS NULL` is true of every node whose property the session does not hold: rows can be added by what is missing.
    let q = "MATCH (n {id: 'H'})-[*1..3]->(x) WHERE x.k IS NULL RETURN DISTINCT x.id ORDER BY x.id";
    let mut s = session();
    let mut blocks = Vec::new();
    let (a, _) = page(&mut s, q, paged(), &mut blocks, &Run::default());
    let c = &a["completeness"];
    assert_eq!(c["complete"], false, "{a}");
    assert_eq!(c["rows"], "unknown", "{a}");
    assert_eq!(c["reasons"], json!(["demandSize", "properties"]), "{a}");
    assert_eq!(c["reason"], "demandSize");
}

#[test]
fn the_left_out_set_is_bounded() {
    let mut s = session();
    let blocks = with_hub();
    let demand = json!({"structure": true, "maxDemand": 2, "onTooLarge": "page", "maxLeftOut": 1});
    let a = s.run_value(
        &json!({"op": "query", "query": Q, "demand": demand, "blocks": blocks,
        "round": 1, "storeRevision": 7}),
    );
    assert_eq!(a["ok"], false, "{a}");
    assert_eq!(a["error"], "leftOutTooLarge", "{a}");
    assert_eq!(a["leftOut"], 2);
    assert_eq!(a["maxLeftOut"], 1);
    assert!(a["leftOutBytes"].as_u64().unwrap() > 0);
    // A forged token over the limit is refused as well.
    let hub = s.run_value(
        &json!({"op": "query", "query": Q, "demand": paged(), "blocks": with_hub(),
        "round": 1, "storeRevision": 7}),
    );
    let mut left = hub["demand"]["leftOut"].clone();
    left["ids"] = json!(["c3", "c4"]);
    let demand = json!({"structure": true, "maxDemand": 2, "onTooLarge": "page", "maxLeftOut": 1, "leftOut": left});
    let e = s.run_value(
        &json!({"op": "query", "query": Q, "demand": demand, "blocks": with_hub(),
        "round": 2, "storeRevision": 7}),
    );
    assert_eq!(e["ok"], false, "{e}");
    assert!(e["error"].as_str().unwrap().contains("maxLeftOut"), "{e}");
}

/// A deterministic graph of `n` nodes (`g0`..): `edges` pseudo-random edges (self-loops and parallel edges allowed) and one hub.
fn generated(seed: u64, n: usize, edges: usize, hub_degree: usize) -> Value {
    let mut x = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let mut next = move |m: usize| {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((x >> 33) as usize) % m
    };
    let nodes: Vec<Value> = (0..n).map(|i| node(&format!("g{i}"))).collect();
    let mut es = Vec::new();
    for i in 0..edges {
        es.push(edge(
            &format!("e{i}"),
            &format!("g{}", next(n)),
            &format!("g{}", next(n)),
        ));
    }
    for i in 0..hub_degree {
        es.push(edge(
            &format!("h{i}"),
            "g1",
            &format!("g{}", 2 + next(n - 2)),
        ));
    }
    json!({"nodes": nodes, "edges": es})
}

#[test]
fn on_generated_graphs_the_last_page_equals_a_full_session() {
    let q = "MATCH (n {id: 'g1'})-[*1..3]-(x) RETURN DISTINCT x.id ORDER BY x.id";
    for (seed, n, edges, hub, pad) in [
        (1u64, 24usize, 30usize, 0usize, &[][..]),
        (2, 30, 40, 18, &["g3"][..]),
        (3, 40, 60, 25, &["g5", "g7"][..]),
        (4, 20, 25, 12, &[][..]),
    ] {
        let g = generated(seed, n, edges, hub);
        let mut s = session_of(&g, "g0");
        let want = full(&g, q);
        let run = Run {
            pad,
            ..Run::default()
        };
        let mut blocks = Vec::new();
        let mut demand = json!({"structure": true, "maxDemand": 3, "onTooLarge": "page"});
        let mut last = Value::Null;
        let mut previous: Vec<Value> = Vec::new();
        for pages in 0..60 {
            let (a, _) = page_of(&mut s, &g, q, demand.clone(), &mut blocks, &run);
            assert_eq!(a["ok"], true, "seed {seed}: {a}");
            // Each page contains the rows of the page before it, and a monotone page is a subset of the full answer.
            let rows = a["rows"].as_array().unwrap().clone();
            for r in &previous {
                assert!(rows.contains(r), "seed {seed}: page {pages} lost {r}");
            }
            for r in &rows {
                assert!(
                    want["rows"].as_array().unwrap().contains(r),
                    "seed {seed}: {r} is not a row"
                );
            }
            previous = rows;
            if a["completeness"]["complete"] == true {
                last = a;
                break;
            }
            assert_eq!(a["completeness"]["rows"], "subset", "seed {seed}: {a}");
            demand = json!({"structure": true, "maxDemand": 3, "onTooLarge": "page",
                "after": a["completeness"]["page"]["next"]});
        }
        assert_eq!(
            last["rows"], want["rows"],
            "seed {seed}: the last page differs from a full session"
        );
    }
}

#[test]
fn the_default_demand_of_a_page_is_1000() {
    // A hub with 1,500 neighbours: without `maxDemand` the page demands 1,000 of them and leaves 500 out.
    let mut nodes = vec![node("m"), node("H")];
    let mut edges = vec![edge("mh", "m", "H")];
    for i in 0..1500 {
        nodes.push(node(&format!("n{i:04}")));
        edges.push(edge(&format!("hn{i:04}"), "H", &format!("n{i:04}")));
    }
    let g = json!({"nodes": nodes, "edges": edges});
    let mut s = session_of(&g, "m");
    let blocks = load(
        &g,
        &json!({"blocks": [{"on": "adjacency", "ids": ["H"], "direction": "both"}]}),
        &[],
    );
    let a = s.run_value(&json!({"op": "query", "query": Q,
        "demand": {"structure": true, "onTooLarge": "page"}, "blocks": blocks, "round": 1, "storeRevision": 7}));
    assert_eq!(a["error"], "demand", "{a}");
    assert_eq!(a["demandSize"], 1000);
    assert_eq!(a["demand"]["leftOut"]["ids"].as_array().unwrap().len(), 500);
    // Without the key the default stays 10,000: nothing is too large here.
    let b = s.run_value(
        &json!({"op": "query", "query": Q, "demand": {"structure": true},
        "blocks": blocks, "round": 1, "storeRevision": 7}),
    );
    assert_eq!(b["demandSize"], 1500, "{b}");
}
