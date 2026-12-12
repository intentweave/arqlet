//! The automatic first page at hubs (ADR 0043 step 6d, provisional): the session option `autoPage: {above, page}` of `openScope`. An
//! `expandScope` at a hub that brings more than `above` new members answers as the explicit request with `limit: page` would; below
//! it, nothing changes. The graph is built by hand, so every expected value is known from its construction.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

/// The hub `h` has 120 new neighbours (80 by `calls` out of it, 40 by `owns` into it, one of them with a parallel edge) and a self-loop;
/// the small hub `s` has 30 (no more than `above`). The root `r` reaches both.
const BIG: usize = 120;
const SMALL: usize = 30;
const ABOVE: usize = 50;
const PAGE: usize = 20;

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

fn node(id: &str) -> Value {
    json!({"id": id, "kind": "k", "label": id})
}

fn edge(id: &str, kind: &str, s: &str, t: &str) -> Value {
    json!({"id": id, "kind": kind, "source": s, "target": t})
}

fn graph() -> Value {
    let mut nodes = vec![node("r"), node("h"), node("s")];
    let mut edges = vec![
        edge("a-root", "calls", "r", "h"),
        edge("a-small", "calls", "r", "s"),
        edge("a-loop", "calls", "h", "h"),
    ];
    for i in 0..BIG {
        let n = format!("n{i:03}");
        nodes.push(node(&n));
        if i < 80 {
            edges.push(edge(&format!("e{i:03}"), "calls", "h", &n));
        } else {
            edges.push(edge(&format!("f{i:03}"), "owns", &n, "h"));
        }
    }
    for i in 0..SMALL {
        let n = format!("m{i:03}");
        nodes.push(node(&n));
        edges.push(edge(&format!("g{i:03}"), "calls", "s", &n));
    }
    edges.push(edge("e999", "owns", "n003", "h"));
    json!({"nodes": nodes, "edges": edges})
}

fn serve(session: &mut EngineSession, request: Value, graph: &Value) -> Value {
    serve_at(session, request, graph, 7)
}

fn serve_at(session: &mut EngineSession, request: Value, graph: &Value, revision: u64) -> Value {
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let mut r = request.clone();
        r["blocks"] = json!(blocks);
        r["round"] = json!(round);
        let answer = session.run_value(&r);
        if answer["error"] != "demand" {
            return answer;
        }
        let loaded = call(
            json!({"op": "referenceBlocks", "graph": graph, "revision": revision, "demands": answer["demand"]["blocks"]}),
        );
        blocks.extend(loaded["blocks"].as_array().unwrap().clone());
    }
    panic!("the demand never ended");
}

fn scope(hops: u64) -> Value {
    json!({"kind": "neighbourhood", "anchors": ["r"], "hops": hops})
}

fn open_request(hops: u64, extra: &Value) -> Value {
    let mut request = json!({"op": "openScope", "open": true, "scope": scope(hops), "revision": 7, "layout": "defer", "scene": false});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    request
}

/// A session over the scope of `r` with `hops`, with `extra` in the open request (`autoPage`, `budget`, ...).
fn open(g: &Value, hops: u64, extra: Value) -> EngineSession {
    let mut session = EngineSession::default();
    let answer = serve(&mut session, open_request(hops, &extra), g);
    assert_eq!(answer["ok"], true, "{answer}");
    session
}

fn auto() -> Value {
    json!({"autoPage": {"above": ABOVE, "page": PAGE}})
}

fn expand(s: &mut EngineSession, g: &Value, request: Value) -> Value {
    let mut r = json!({"op": "expandScope", "scene": false, "layout": "defer"});
    for (k, v) in request.as_object().unwrap() {
        r[k] = v.clone();
    }
    serve(s, r, g)
}

fn ids_of(s: &mut EngineSession, what: &str) -> Vec<String> {
    let e = s.run_value(&json!({"op": "export"}));
    let g = &e["snapshot"]["sourceGraph"];
    let g = if g.is_null() {
        &e["snapshot"]["graph"]
    } else {
        g
    };
    let mut ids: Vec<String> = g[what]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    ids.sort();
    ids
}

fn members(s: &mut EngineSession) -> Vec<String> {
    ids_of(s, "nodes")
}

fn edges_of(s: &mut EngineSession) -> Vec<String> {
    ids_of(s, "edges")
}

fn expansions(s: &mut EngineSession) -> Value {
    s.run_value(&json!({"op": "export"}))["snapshot"]["partial"]["expansions"].clone()
}

/// The whole export of a session, without the option's own record (the one thing that differs from a session without it).
fn export_without_option(s: &mut EngineSession) -> Value {
    let mut e = s.run_value(&json!({"op": "export"}));
    e["snapshot"]["partial"]
        .as_object_mut()
        .unwrap()
        .remove("autoPage");
    e
}

fn state(v: &Value) -> Value {
    json!({"stubs": v["stubs"], "boundary": v["boundary"], "boundaryCounts": v["boundaryCounts"],
        "reparented": v["reparented"], "completeness": v["completeness"]})
}

#[test]
fn at_or_below_the_threshold_the_answer_is_what_it_was() {
    let g = graph();
    for hops in [0, 1] {
        let mut plain = open(&g, hops, json!({}));
        let mut paged = open(&g, hops, auto());
        // The small hub: 30 new members, under 50.
        let a = expand(&mut plain, &g, json!({"at": ["s"], "hops": 1}));
        let b = expand(&mut paged, &g, json!({"at": ["s"], "hops": 1}));
        assert_eq!(a["ok"], true, "{a}");
        assert!(a["page"].is_null(), "{a}");
        assert_eq!(a, b, "hops {hops}");
        assert_eq!(members(&mut plain), members(&mut paged));
        assert_eq!(expansions(&mut plain), expansions(&mut paged));
    }
    // Exactly `above` new members is not over it: with the threshold at 30 the small hub is not paged, at 29 it is.
    let mut at = open(&g, 1, json!({"autoPage": {"above": SMALL, "page": 10}}));
    let a = expand(&mut at, &g, json!({"at": ["s"], "hops": 1}));
    assert!(a["page"].is_null(), "{a}");
    assert_eq!(a["added"]["nodes"], SMALL);
    let mut over = open(&g, 1, json!({"autoPage": {"above": SMALL - 1, "page": 10}}));
    let b = expand(&mut over, &g, json!({"at": ["s"], "hops": 1}));
    assert_eq!(b["page"]["limit"], 10, "{b}");
    assert_eq!(b["added"]["nodes"], 10);
}

#[test]
fn above_the_threshold_the_answer_is_the_explicit_page() {
    let g = graph();
    // The hub is a member (hops 1) and a stub (hops 0); the demand differs, the answer does not.
    for hops in [0, 1] {
        let mut explicit = open(&g, hops, json!({}));
        let mut paged = open(&g, hops, auto());
        let a = expand(
            &mut explicit,
            &g,
            json!({"at": ["h"], "hops": 1, "limit": PAGE}),
        );
        let b = expand(&mut paged, &g, json!({"at": ["h"], "hops": 1}));
        assert_eq!(a["ok"], true, "{a}");
        assert_eq!(a["page"]["limit"], PAGE);
        assert_eq!(a["page"]["remaining"], BIG - PAGE);
        assert_eq!(a["completeness"]["complete"], false);
        assert_eq!(a, b, "hops {hops}");
        assert_eq!(members(&mut explicit), members(&mut paged));
        assert_eq!(edges_of(&mut explicit), edges_of(&mut paged));
        assert_eq!(expansions(&mut explicit), expansions(&mut paged));
        // Everything else the session holds is the same too: revisions, layout version and the export, but for the option.
        assert_eq!(a["revision"], b["revision"]);
        assert_eq!(a["storeRevision"], b["storeRevision"]);
        assert_eq!(a["layoutVersion"], b["layoutVersion"]);
        assert_eq!(
            export_without_option(&mut explicit),
            export_without_option(&mut paged)
        );
    }
}

#[test]
fn a_session_without_the_option_exports_and_loads_without_the_key() {
    let g = graph();
    let mut s = open(&g, 1, json!({}));
    let _ = expand(&mut s, &g, json!({"at": ["s"], "hops": 1}));
    let exported = s.run_value(&json!({"op": "export"}));
    assert!(
        !exported.to_string().contains("autoPage"),
        "the key must be absent"
    );
    let mut t = EngineSession::default();
    let loaded = t.run_value(&json!({"op": "load", "snapshot": exported["snapshot"]}));
    assert_eq!(loaded["ok"], true, "{loaded}");
    assert!(!t
        .run_value(&json!({"op": "export"}))
        .to_string()
        .contains("autoPage"));
}

#[test]
fn a_loaded_option_is_never_inert() {
    let g = graph();
    // `true`, `{}` and `{above: 100}` as a snapshot may carry them (a host's own hand): each is the option it says.
    for (given, hub_pages) in [
        (json!(true), false), // above 500: the hub of 120 is under it
        (json!({}), false),
        (json!({"above": 100}), true), // above 100, page 100: the hub of 120 is over it
        (json!({"above": 50, "page": 20}), true),
    ] {
        let mut s = open(&g, 1, auto());
        let mut snapshot = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
        snapshot["partial"]["autoPage"] = given.clone();
        let mut t = EngineSession::default();
        let loaded = t.run_value(&json!({"op": "load", "snapshot": snapshot}));
        assert_eq!(loaded["ok"], true, "{given}: {loaded}");
        let answer = expand(&mut t, &g, json!({"at": ["h"], "hops": 1}));
        assert_eq!(answer["ok"], true, "{answer}");
        assert_eq!(answer["page"].is_object(), hub_pages, "{given}: {answer}");
    }
    // `true` over a hub of more than 500: the default page.
    let mut nodes = vec![node("r"), node("h")];
    let mut edges = vec![edge("a-root", "calls", "r", "h")];
    for i in 0..520 {
        let n = format!("n{i:03}");
        nodes.push(node(&n));
        edges.push(edge(&format!("e{i:03}"), "calls", "h", &n));
    }
    let big = json!({"nodes": nodes, "edges": edges});
    let mut s = open(&big, 1, auto());
    let mut snapshot = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
    snapshot["partial"]["autoPage"] = json!(true);
    let mut t = EngineSession::default();
    assert_eq!(
        t.run_value(&json!({"op": "load", "snapshot": snapshot}))["ok"],
        true
    );
    let answer = expand(&mut t, &big, json!({"at": ["h"], "hops": 1}));
    assert_eq!(answer["page"]["limit"], 250, "{answer}");
    // A malformed one is refused by `load`.
    let mut snapshot = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
    snapshot["partial"]["autoPage"] = json!({"above": 5, "page": 9});
    let refused = EngineSession::default().run_value(&json!({"op": "load", "snapshot": snapshot}));
    assert_ne!(refused["ok"], true, "{refused}");
}

#[test]
fn the_threshold_counts_the_new_members_the_request_would_bring() {
    let g = graph();
    // `h` has 80 neighbours by `calls` (out) and 40 by `owns` (in): 120 in all, over 100, but each way alone is under it.
    let option = json!({"autoPage": {"above": 100, "page": 20}});
    let paged = |request: Value| {
        let mut s = open(&g, 1, option.clone());
        let answer = expand(&mut s, &g, request);
        assert_eq!(answer["ok"], true, "{answer}");
        answer["page"].is_object()
    };
    assert!(paged(json!({"at": ["h"], "hops": 1})));
    assert!(!paged(
        json!({"at": ["h"], "hops": 1, "edgeTypes": ["calls"]})
    ));
    assert!(!paged(json!({"at": ["h"], "hops": 1, "direction": "in"})));
    assert!(!paged(json!({"at": ["h"], "hops": 1, "direction": "out"})));
    // The count is of all of `at`: `h` (120) and `s` (30) are under 140 and over it, respectively, alone and together.
    let option = json!({"autoPage": {"above": 140, "page": 20}});
    let mut alone = open(&g, 1, option.clone());
    assert!(expand(&mut alone, &g, json!({"at": ["h"], "hops": 1}))["page"].is_null());
    let mut both = open(&g, 1, option);
    let answer = expand(&mut both, &g, json!({"at": ["h", "s"], "hops": 1}));
    assert_eq!(answer["page"]["limit"], 20, "{answer}");
    // `remaining` is what the page leaves of that total (150 - 20); `above` compares the total, not `remaining`.
    assert_eq!(answer["page"]["remaining"], BIG + SMALL - 20);
    // Equal to the explicit request for the same two nodes.
    let mut explicit = open(&g, 1, json!({}));
    let b = expand(
        &mut explicit,
        &g,
        json!({"at": ["h", "s"], "hops": 1, "limit": 20}),
    );
    assert_eq!(answer, b);
}

#[test]
fn the_continuation_fetches_the_rest_and_the_union_is_the_unpaged_expansion() {
    let g = graph();
    for hops in [0, 1] {
        let mut whole = open(&g, hops, json!({}));
        let all = expand(&mut whole, &g, json!({"at": ["h"], "hops": 1}));
        assert!(all["page"].is_null(), "{all}");
        let mut paged = open(&g, hops, auto());
        let mut answer = expand(&mut paged, &g, json!({"at": ["h"], "hops": 1}));
        let mut pages = 1;
        while !answer["page"]["next"].is_null() {
            // The host continues as with any page: the page's own size, the cursor and the store revision.
            answer = expand(
                &mut paged,
                &g,
                json!({"at": ["h"], "hops": 1, "limit": answer["page"]["limit"],
                    "after": answer["page"]["next"], "storeRevision": answer["page"]["storeRevision"]}),
            );
            assert_eq!(answer["ok"], true, "{answer}");
            pages += 1;
        }
        assert_eq!(pages, BIG / PAGE);
        assert_eq!(answer["page"]["remaining"], 0);
        assert_eq!(members(&mut paged), members(&mut whole));
        assert_eq!(edges_of(&mut paged), edges_of(&mut whole));
        assert_eq!(state(&answer), state(&all), "hops {hops}");
    }
}

#[test]
fn an_explicit_request_wins_over_the_option() {
    let g = graph();
    let mut s = open(&g, 1, auto());
    // A larger explicit page is not cut to the option's.
    let big = expand(&mut s, &g, json!({"at": ["h"], "hops": 1, "limit": 100}));
    assert_eq!(big["page"]["limit"], 100, "{big}");
    assert_eq!(big["added"]["nodes"], 100);
    // A page that is larger than the hub brings it all, and says so.
    let mut t = open(&g, 1, auto());
    let everything = expand(
        &mut t,
        &g,
        json!({"at": ["h"], "hops": 1, "limit": 100_000}),
    );
    assert_eq!(everything["added"]["nodes"], BIG);
    assert!(everything["page"]["next"].is_null());
    // `maxNew` is the host's own cap: the request is read as before (refused over the cap, unpaged under it).
    let mut u = open(&g, 1, auto());
    let refused = expand(&mut u, &g, json!({"at": ["h"], "hops": 1, "maxNew": 50}));
    assert_eq!(refused["error"], "expansionTooLarge", "{refused}");
    assert_eq!(refused["wanted"], BIG);
    let unpaged = expand(&mut u, &g, json!({"at": ["h"], "hops": 1, "maxNew": 500}));
    assert!(unpaged["page"].is_null(), "{unpaged}");
    assert_eq!(unpaged["added"]["nodes"], BIG);
}

#[test]
fn the_option_does_not_apply_where_a_page_has_no_meaning() {
    let g = graph();
    let mut plain = open(&g, 1, json!({}));
    let mut s = open(&g, 1, auto());
    // hops 0 brings nothing new; hops 2 is not paged (an explicit limit is refused for it too).
    for request in [
        json!({"at": ["h"], "hops": 0}),
        json!({"at": ["h"], "hops": 2}),
    ] {
        let a = expand(&mut plain, &g, request.clone());
        let b = expand(&mut s, &g, request);
        assert_eq!(a, b);
        assert!(b["page"].is_null(), "{b}");
    }
    assert_eq!(members(&mut plain), members(&mut s));
}

#[test]
fn the_page_counts_against_a_budget_as_the_explicit_page_does() {
    let g = graph();
    // A budget of 60 nodes: the hub's 120 neighbours do not fit, the first page of 20 does (r, h, s and the 20).
    let mut budgeted = open(
        &g,
        1,
        json!({"autoPage": {"above": ABOVE, "page": PAGE}, "budget": {"nodes": 60}}),
    );
    let mut explicit = open(&g, 1, json!({"budget": {"nodes": 60}}));
    let a = expand(
        &mut explicit,
        &g,
        json!({"at": ["h"], "hops": 1, "limit": PAGE}),
    );
    let b = expand(&mut budgeted, &g, json!({"at": ["h"], "hops": 1}));
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(a, b);
    // Without the option the whole hub is refused (it does not fit, and the members that are no longer needed are not enough).
    let mut without = open(&g, 1, json!({"budget": {"nodes": 60}}));
    let c = expand(
        &mut without,
        &g,
        json!({"at": ["h"], "hops": 1, "keep": ["h", "r", "s"]}),
    );
    assert_eq!(c["ok"], false, "{c}");
}

#[test]
fn the_option_is_read_strictly_and_kept_with_the_session() {
    let g = graph();
    let echoed = |extra: Value| {
        let mut s = EngineSession::default();
        let answer = serve(&mut s, open_request(1, &extra), &g);
        (answer, s)
    };
    let (none, mut s) = echoed(json!({}));
    assert!(none["autoPage"].is_null(), "{none}");
    assert!(s.run_value(&json!({"op": "export"}))["snapshot"]["partial"]["autoPage"].is_null());
    // `true` is the default values, which are not written (the default); a missing key takes its own; `false` and `null` are off and are.
    for default in [json!(true), json!({"above": 500, "page": 250}), json!({})] {
        let (on, mut s) = echoed(json!({"autoPage": default}));
        assert!(on["autoPage"].is_null(), "{on}");
        assert!(s.run_value(&json!({"op": "export"}))["snapshot"]["partial"]["autoPage"].is_null());
    }
    let (half, _) = echoed(json!({"autoPage": {"above": 80}}));
    assert_eq!(half["autoPage"], json!({"above": 80, "page": 80}), "{half}");
    for off in [json!(false), json!(null)] {
        let (answer, mut s) = echoed(json!({"autoPage": off}));
        assert_eq!(answer["ok"], true);
        assert_eq!(answer["autoPage"], json!(false), "{answer}");
        assert_eq!(
            s.run_value(&json!({"op": "export"}))["snapshot"]["partial"]["autoPage"],
            json!(false)
        );
    }
    for bad in [
        json!({"above": 0}),
        json!({"page": 0}),
        json!({"above": "x"}),
        json!("yes"),
        json!({"above": 5, "other": 1}),
        json!({"above": 5, "page": 6}),
        json!({"page": 501}),
        json!(3),
    ] {
        let (answer, _) = echoed(json!({"autoPage": bad.clone()}));
        let text = answer.to_string();
        assert!(
            answer["ok"] != true && text.contains("autoPage"),
            "{bad}: {answer}"
        );
    }
    // The option travels in the snapshot: a restored session pages the same.
    let (_, mut s) = echoed(auto());
    let exported = s.run_value(&json!({"op": "export"}));
    assert_eq!(
        exported["snapshot"]["partial"]["autoPage"],
        json!({"above": ABOVE, "page": PAGE})
    );
}

#[test]
fn the_result_does_not_depend_on_the_thread_count() {
    let g = graph();
    let mut results: Vec<(Value, Vec<String>)> = Vec::new();
    for threads in [1, 4] {
        let mut s = open(&g, 1, auto());
        let mut answer = expand(
            &mut s,
            &g,
            json!({"at": ["h"], "hops": 1, "threads": threads}),
        );
        let first = answer.clone();
        while !answer["page"]["next"].is_null() {
            answer = expand(
                &mut s,
                &g,
                json!({"at": ["h"], "hops": 1, "limit": PAGE, "after": answer["page"]["next"],
                    "storeRevision": 7, "threads": threads}),
            );
        }
        let refined = s.run_value(&json!({"op": "refine", "threads": threads}));
        let scene = s.run_value(&json!({"op": "scene"}));
        results.push((
            json!({"first": first, "last": answer, "refine": refined, "scene": scene}),
            members(&mut s),
        ));
    }
    assert_eq!(results[0], results[1]);
}

/// A hub of 520 new neighbours: over the default threshold of 500.
fn big_hub() -> Value {
    let mut nodes = vec![node("r"), node("h")];
    let mut edges = vec![edge("a-root", "calls", "r", "h")];
    for i in 0..520 {
        let n = format!("n{i:03}");
        nodes.push(node(&n));
        edges.push(edge(&format!("e{i:03}"), "calls", "h", &n));
    }
    json!({"nodes": nodes, "edges": edges})
}

#[test]
fn without_the_key_a_hub_over_500_gets_the_first_page_of_250() {
    let big = big_hub();
    let mut s = open(&big, 1, json!({}));
    let answer = expand(&mut s, &big, json!({"at": ["h"], "hops": 1}));
    assert_eq!(answer["page"]["limit"], 250, "{answer}");
    assert_eq!(answer["added"]["nodes"], 250);
    assert_eq!(answer["page"]["remaining"], 270);
    // As the explicit request of the same page, and as `autoPage: true`.
    let mut explicit = open(&big, 1, json!({"autoPage": false}));
    let b = expand(
        &mut explicit,
        &big,
        json!({"at": ["h"], "hops": 1, "limit": 250}),
    );
    assert_eq!(answer, b);
    let mut on = open(&big, 1, json!({"autoPage": true}));
    assert_eq!(
        expand(&mut on, &big, json!({"at": ["h"], "hops": 1})),
        answer
    );
}

#[test]
fn opting_out_gives_the_unpaged_answer_byte_for_byte() {
    let big = big_hub();
    // The unpaged answer: `maxNew` set means no page, and 600 is over the 520 (the same request path as before the option).
    let mut reference = open(&big, 1, json!({"autoPage": false}));
    let all = expand(&mut reference, &big, json!({"at": ["h"], "hops": 1}));
    assert!(all["page"].is_null(), "{all}");
    assert_eq!(all["added"]["nodes"], 520);
    let mut capped = open(&big, 1, json!({}));
    let same = expand(
        &mut capped,
        &big,
        json!({"at": ["h"], "hops": 1, "maxNew": 600}),
    );
    assert_eq!(same, all);
    assert_eq!(members(&mut reference), members(&mut capped));
    // `null` is off too.
    let mut off = open(&big, 1, json!({"autoPage": null}));
    assert_eq!(expand(&mut off, &big, json!({"at": ["h"], "hops": 1})), all);
}

#[test]
fn the_default_false_and_a_custom_value_round_trip_through_a_snapshot() {
    let big = big_hub();
    for (given, key, pages) in [
        (json!({}), json!(null), Some(250)),
        (json!(false), json!(false), None),
        (
            json!({"above": 100, "page": 40}),
            json!({"above": 100, "page": 40}),
            Some(40),
        ),
    ] {
        let mut s = open(&big, 1, json!({"autoPage": given.clone()}));
        let exported = s.run_value(&json!({"op": "export"}));
        assert_eq!(exported["snapshot"]["partial"]["autoPage"], key, "{given}");
        let mut t = EngineSession::default();
        let loaded = t.run_value(&json!({"op": "load", "snapshot": exported["snapshot"]}));
        assert_eq!(loaded["ok"], true, "{given}: {loaded}");
        assert_eq!(
            t.run_value(&json!({"op": "export"}))["snapshot"]["partial"]["autoPage"],
            key
        );
        let answer = expand(&mut t, &big, json!({"at": ["h"], "hops": 1}));
        assert_eq!(answer["ok"], true, "{answer}");
        match pages {
            Some(limit) => assert_eq!(answer["page"]["limit"], limit, "{given}: {answer}"),
            None => assert!(answer["page"].is_null(), "{given}: {answer}"),
        }
    }
    // A snapshot of an earlier version has no key: it gets the default.
    let mut s = open(&big, 1, json!({"autoPage": false}));
    let mut snapshot = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
    snapshot["partial"]
        .as_object_mut()
        .unwrap()
        .remove("autoPage");
    let mut t = EngineSession::default();
    assert_eq!(
        t.run_value(&json!({"op": "load", "snapshot": snapshot}))["ok"],
        true
    );
    let answer = expand(&mut t, &big, json!({"at": ["h"], "hops": 1}));
    assert_eq!(answer["page"]["limit"], 250, "{answer}");
}

#[test]
fn a_refresh_keeps_the_option_the_default_and_the_opt_out() {
    let big = big_hub();
    // The store moved on: one more neighbour of the hub (521), at store revision 8.
    let mut moved = big.clone();
    moved["nodes"].as_array_mut().unwrap().push(node("zz"));
    moved["edges"]
        .as_array_mut()
        .unwrap()
        .push(edge("e999", "calls", "h", "zz"));
    for (given, key, limit) in [
        (json!({}), json!(null), Some(250)),
        (
            json!({"above": 100, "page": 40}),
            json!({"above": 100, "page": 40}),
            Some(40),
        ),
        (json!({"autoPage": false}), json!(false), None),
    ] {
        let extra = if given.get("autoPage").is_some() {
            given.clone()
        } else {
            json!({"autoPage": given.clone()})
        };
        let extra = if given == json!({}) { json!({}) } else { extra };
        let mut s = open(&big, 1, extra);
        let refreshed = serve_at(
            &mut s,
            json!({"op": "refreshScope", "storeRevision": 8, "scene": false, "layout": "defer"}),
            &moved,
            8,
        );
        assert_eq!(refreshed["ok"], true, "{given}: {refreshed}");
        assert_eq!(
            s.run_value(&json!({"op": "export"}))["snapshot"]["partial"]["autoPage"],
            key,
            "{given}"
        );
        let answer = serve_at(
            &mut s,
            json!({"op": "expandScope", "at": ["h"], "hops": 1, "scene": false, "layout": "defer", "storeRevision": 8}),
            &moved,
            8,
        );
        assert_eq!(answer["ok"], true, "{given}: {answer}");
        match limit {
            Some(l) => assert_eq!(answer["page"]["limit"], l, "{given}: {answer}"),
            None => {
                assert!(answer["page"].is_null(), "{given}: {answer}");
                assert_eq!(answer["added"]["nodes"], 521);
            }
        }
    }
}
