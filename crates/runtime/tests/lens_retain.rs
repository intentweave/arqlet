//! #1218 (follows #1028), provisional: `lens` with `retain: true` on a scope session keeps the loaded blocks in the scope.
//! Requests and answers through `dispatch` sessions; the expected answers are those of the request-only lens and of an
//! independent full-graph session (see `lens_partial`).
use super::lens_partial::*;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn retain(lens: &Value) -> Value {
    json!({"op": "lens", "lens": lens, "retain": true})
}

fn view(lens: &Value, name: &str) -> Value {
    let mut r = retain(lens);
    r["view"] = json!(name);
    r
}

fn state(s: &mut EngineSession) -> Value {
    let a = s.run_value(&json!({"op": "export"}));
    assert_eq!(a["ok"], true, "{a}");
    a["snapshot"].clone()
}

fn members(s: &mut EngineSession) -> Vec<String> {
    let snapshot = state(s);
    let mut ids: Vec<String> = snapshot["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    ids.sort();
    ids
}

fn union(s: &mut EngineSession) -> Value {
    s.run_value(&json!({"op": "memory"}))["lensUnion"].clone()
}

/// The same lens again, without a block, with and without `retain`: no demand, the drawing and the versions as before.
fn again(s: &mut EngineSession, lens: &Value, first: &Value) {
    for keep in [true, false] {
        let mut r = retain(lens);
        r["retain"] = json!(keep);
        let answer = s.run_value(&r);
        assert_eq!(answer["ok"], true, "retain {keep}: {answer}");
        assert_eq!(drawn(&answer), without_retained(first), "retain {keep}");
        assert_eq!(answer["lensVersion"], first["lensVersion"]);
        assert_eq!(answer["layoutVersion"], first["layoutVersion"]);
        assert!(answer.get("retained").is_none(), "{answer}");
    }
}

fn without_retained(answer: &Value) -> Value {
    let mut a = drawn(answer);
    let map = a.as_object_mut().unwrap();
    map.remove("retained");
    map.remove("carried");
    a
}

#[test]
fn the_group_nodes_become_members_and_are_not_demanded_again() {
    let lens = layered(json!({}));
    let mut plain = seed(&["p1"]);
    let only = demand_loop(&mut plain, request(&lens), false);
    let mut s = seed(&["p1"]);
    let run = demand_loop(&mut s, retain(&lens), false);
    assert_eq!(run.rounds, only.rounds);
    assert_eq!(without_retained(&run.answer), drawn(&only.answer));
    assert_eq!(
        drawn(&only.answer),
        drawn(&full_answer(
            session_of(induced(&["p1", "i1", "i2"])),
            &lens
        ))
    );
    // Said in the answer: what joined, and that the session's revision moved.
    assert_eq!(run.answer["retained"]["nodes"], 2, "{}", run.answer);
    assert_eq!(run.answer["retained"]["revision"], run.answer["revision"]);
    assert_ne!(run.answer["revision"], only.answer["revision"]);
    assert_eq!(members(&mut s), ["i1", "i2", "p1"]);
    assert_eq!(members(&mut plain), ["p1"]);
    again(&mut s, &lens, &run.answer);
    // The union counts their bytes (the request-only view lists them and holds none).
    let (held, apart) = (union(&mut s), union(&mut plain));
    assert_eq!(held["members"], apart["members"]);
    assert!(
        held["bytes"].as_u64() > apart["bytes"].as_u64(),
        "{held} {apart}"
    );
}

#[test]
fn a_subtree_scope_takes_the_group_nodes_with_their_children() {
    let lens = layered(json!({}));
    let mut plain = scope_session(json!({"kind": "subtree", "root": "p1"}));
    let only = demand_loop(&mut plain, request(&lens), false);
    let mut s = scope_session(json!({"kind": "subtree", "root": "p1"}));
    let run = demand_loop(&mut s, retain(&lens), false);
    assert_eq!(run.rounds, only.rounds);
    assert_eq!(without_retained(&run.answer), drawn(&only.answer));
    again(&mut s, &lens, &run.answer);
}

/// An expression scope does not grow yet.
#[test]
fn an_expression_scope_is_refused_by_name() {
    let lens = layered(json!({}));
    let mut s = scope_session(
        json!({"kind": "expression", "seeds": {"subtree": "p1"}, "expand": {"hops": 1}}),
    );
    let before = state(&mut s);
    let refused = s.run_value(&retain(&lens));
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("expression scope"),
        "{refused}"
    );
    assert_eq!(state(&mut s), before);
}

#[test]
fn a_subgraph_is_not_demanded_again() {
    let mut lenses: Vec<Value> = (1..=3)
        .map(|n| layered(json!({"subgraph": hops(n)})))
        .collect();
    lenses.push(
        json!({"subgraph": {"seeds": {"subtree": "team"}, "expand": {"hops": 1}},
        "grouping": [{"by": "kind"}], "render": {"strategy": "layered"}}),
    );
    for lens in &lenses {
        let expected = drawn(&full_answer(session_of(importable()), lens));
        for scope in [
            json!({"kind": "neighbourhood", "anchors": ["p1"], "hops": 0}),
            json!({"kind": "neighbourhood", "anchors": ["p6"], "hops": 0}),
            json!({"kind": "subtree", "root": "team"}),
        ] {
            let mut s = scope_session(scope.clone());
            let run = demand_loop(&mut s, retain(lens), false);
            assert_eq!(without_retained(&run.answer), expected, "{lens} {scope}");
            again(&mut s, lens, &run.answer);
        }
    }
}

#[test]
fn every_rendering_is_kept() {
    for render in [
        json!({"strategy": "layered", "as": "lanes"}),
        json!({"strategy": "layered", "as": "bus"}),
        json!({"strategy": "pack"}),
        json!({"strategy": "organic"}),
        json!({"strategy": "organic", "as": "scene"}),
    ] {
        let lens = layered(json!({"subgraph": hops(3), "render": render}));
        let mut s = seed(&["p1"]);
        let run = demand_loop(&mut s, retain(&lens), false);
        assert_eq!(
            without_retained(&run.answer),
            drawn(&full_answer(session_of(importable()), &lens)),
            "{render}"
        );
        again(&mut s, &lens, &run.answer);
    }
}

/// A grouping whose group nodes have edges of the same relation: the lens reads the groups of its members, not of its groups,
/// after the group nodes became members too.
#[test]
fn a_chain_of_the_relation_is_not_followed_further() {
    let lens = json!({"grouping": [{"by": {"relation": "partOf", "container": "target"}}],
        "render": {"strategy": "layered"}});
    let mut plain = seed(&["i1"]);
    let only = demand_loop(&mut plain, request(&lens), false);
    let mut s = seed(&["i1"]);
    let run = demand_loop(&mut s, retain(&lens), false);
    assert_eq!(run.rounds, only.rounds);
    assert_eq!(without_retained(&run.answer), drawn(&only.answer));
    again(&mut s, &lens, &run.answer);
}

#[test]
fn an_evicted_block_is_demanded_again_and_no_longer_counted() {
    let lens = layered(json!({}));
    let mut s = seed(&["p1"]);
    let run = demand_loop(&mut s, retain(&lens), false);
    let held = union(&mut s);
    let evicted = s.run_value(&json!({"op": "evictScope", "drop": ["i2"]}));
    assert_eq!(evicted["ok"], true, "{evicted}");
    assert_eq!(evicted["evicted"], json!(["i2"]));
    assert!(union(&mut s)["bytes"].as_u64() < held["bytes"].as_u64());
    let demand = s.run_value(&retain(&lens));
    assert_eq!(demand["error"], "demand", "{demand}");
    assert_eq!(demand["demand"]["blocks"][0]["ids"], json!(["i2"]));
    let back = demand_loop(&mut s, retain(&lens), false);
    assert_eq!(
        without_retained(&back.answer)["scene"],
        without_retained(&run.answer)["scene"]
    );

    // `keep: []` takes everything back to the declared scope.
    let evicted = s.run_value(&json!({"op": "evictScope", "keep": []}));
    assert_eq!(evicted["ok"], true, "{evicted}");
    assert_eq!(members(&mut s), ["p1"]);
    assert_eq!(s.run_value(&retain(&lens))["error"], "demand");
}

#[test]
fn the_certified_children_leave_with_an_evicted_child() {
    let lens = json!({"subgraph": {"seeds": {"subtree": "team"}},
        "grouping": [{"by": "kind"}], "render": {"strategy": "layered"}});
    let mut s = seed(&["p6"]);
    let run = demand_loop(&mut s, retain(&lens), false);
    again(&mut s, &lens, &run.answer);
    let evicted = s.run_value(&json!({"op": "evictScope", "drop": ["p2"]}));
    assert_eq!(evicted["ok"], true, "{evicted}");
    let back = demand_loop(&mut s, retain(&lens), false);
    assert!(!back.rounds.is_empty());
    assert_eq!(
        without_retained(&back.answer)["scene"],
        without_retained(&run.answer)["scene"]
    );
}

/// Without `retain` (absent or false) the request is what it was: the same answers, the session unchanged.
#[test]
fn the_default_keeps_the_scope_as_it_is() {
    let lens = layered(json!({"subgraph": hops(2)}));
    let mut a = seed(&["p1"]);
    let mut b = seed(&["p1"]);
    let before = state(&mut a);
    let first = demand_loop(&mut a, request(&lens), false);
    let mut off = request(&lens);
    off["retain"] = json!(false);
    let second = demand_loop(&mut b, off, false);
    assert_eq!(first.answer.to_string(), second.answer.to_string());
    assert_eq!(state(&mut a), before);
    assert_eq!(state(&mut b), before);
}

#[test]
fn a_refused_request_keeps_nothing() {
    let lens = layered(json!({"subgraph": hops(2)}));
    let mut full = session_of(importable());
    let refused = full.run_value(&retain(&lens));
    assert_eq!(refused["ok"], false);
    assert!(
        refused["error"].as_str().unwrap().contains("scope session"),
        "{refused}"
    );

    let mut s = seed(&["p1"]);
    let run = demand_loop(&mut s, request(&lens), false);
    let before = state(&mut s);
    let mut refusals = Vec::new();
    for (key, value) in [
        ("retain", json!("yes")),
        ("storeRevision", json!(8)),
        ("revision", json!(99)),
        ("lensVersion", json!(99)),
    ] {
        let mut r = retain(&lens);
        r["blocks"] = json!(run.blocks);
        r[key] = value;
        refusals.push(r);
    }
    let mut stale_block = retain(&lens);
    let mut old = run.blocks.clone();
    old[0]["revision"] = json!(8);
    stale_block["blocks"] = json!(old);
    refusals.push(stale_block);
    // Refused after the blocks are read: a grouping the drawing does not take.
    let mut bad = retain(&layered(json!({"subgraph": hops(2),
        "grouping": [{"by": {"relation": "nothing", "container": "target"}}]})));
    bad["blocks"] = json!(run.blocks);
    refusals.push(bad);
    refusals.push(json!({"op": "lens", "toggle": "i1", "retain": true}));
    for r in refusals {
        let answer = s.run_value(&r);
        assert_eq!(answer["ok"], false, "{r} {answer}");
        assert_eq!(state(&mut s), before, "{r}");
    }
}

#[test]
fn a_cap_or_a_budget_refuses_and_leaves_the_session() {
    let lens = layered(json!({"subgraph": hops(3)}));
    let small = layered(json!({"subgraph": hops(1)}));
    let mut probe = seed(&["p1"]);
    let run = demand_loop(&mut probe, request(&lens), false);
    // The cap: room for the second view's drawing and a little more, less than the merge of its blocks takes.
    let mut s = seed(&["p1"]);
    demand_loop(&mut s, view(&small, "a"), false);
    let drawn_a = union(&mut s);
    let bytes = |s: &mut EngineSession| {
        s.run_value(&json!({"op": "sessionLimit"}))["bytes"]
            .as_u64()
            .unwrap()
    };
    let mut r = view(&lens, "b");
    r["blocks"] = json!(run.blocks);
    r["retain"] = json!(false);
    assert_eq!(s.run_value(&r)["ok"], true);
    let with_view = bytes(&mut s);
    assert_eq!(
        s.run_value(&json!({"op": "lens", "close": "b"}))["ok"],
        true
    );
    let set = s.run_value(&json!({"op": "sessionLimit", "maxBytes": with_view + 1000}));
    assert_eq!(set["ok"], true, "{set}");
    let before = (state(&mut s), union(&mut s));
    r["retain"] = json!(true);
    let refused = s.run_value(&r);
    assert_eq!(refused["error"], "tooLarge", "{refused}");
    assert_eq!((state(&mut s), union(&mut s)), before);
    assert_eq!(union(&mut s)["views"], drawn_a["views"]);
    // With room, the same request is kept.
    let set = s.run_value(&json!({"op": "sessionLimit", "maxBytes": null}));
    assert_eq!(set["ok"], true, "{set}");
    assert!(s.run_value(&r)["retained"]["nodes"].as_u64() > Some(0));

    // A scope budget: a lens never evicts to make room.
    let mut b = EngineSession::default();
    let mut blocks: Vec<Value> = Vec::new();
    loop {
        let a = b.run_value(&json!({"op": "openScope", "open": true, "revision": 7, "blocks": blocks,
            "budget": {"nodes": 3}, "scope": {"kind": "neighbourhood", "anchors": ["p1"], "hops": 0}}));
        if a["error"] != "demand" {
            assert_eq!(a["ok"], true, "{a}");
            break;
        }
        blocks.extend(load(&a["demand"]));
    }
    let before = state(&mut b);
    let over = demand_loop(&mut b, retain(&lens), false);
    assert_eq!(over.answer["error"], "budget", "{}", over.answer);
    assert_eq!(state(&mut b), before);
    assert_eq!(union(&mut b), Value::Null);
}

/// A scope session takes no graph write; a write happens in the store, under a new revision. Its blocks are refused until the
/// session is refreshed, and a refresh goes back to the declared scope: what the lens kept is read again.
#[test]
fn a_write_in_the_store_between_two_uses() {
    let lens = layered(json!({}));
    let mut s = seed(&["p1"]);
    let run = demand_loop(&mut s, retain(&lens), false);
    for write in [
        json!({"op": "patch", "patch": {"nodes": [node("p9", "person", None)]}}),
        json!({"op": "add", "sourceId": "p1"}),
    ] {
        let refused = s.run_value(&write);
        assert_eq!(refused["ok"], false, "{refused}");
    }
    // The store's new revision: i2 has another label.
    let mut written = graph();
    for n in written["nodes"].as_array_mut().unwrap() {
        if n["id"] == "i2" {
            n["label"] = json!("renamed");
        }
    }
    let at = |demand: &Value| {
        let a = call(
            json!({"op": "referenceBlocks", "graph": written, "revision": 8, "demands": demand["blocks"]}),
        );
        a["blocks"].as_array().unwrap().clone()
    };
    let before = state(&mut s);
    let mut newer = retain(&lens);
    newer["blocks"] = json!(at(
        &json!({"blocks": [{"on": "adjacency", "ids": ["i2"], "direction": "both"}]})
    ));
    let stale = s.run_value(&newer);
    assert_eq!(stale["error"], "stale", "{stale}");
    assert_eq!(state(&mut s), before);

    let mut blocks: Vec<Value> = Vec::new();
    loop {
        let a = s.run_value(&json!({"op": "refreshScope", "storeRevision": 8, "blocks": blocks}));
        if a["error"] != "demand" {
            assert_eq!(a["ok"], true, "{a}");
            break;
        }
        blocks.extend(at(&a["demand"]));
    }
    assert_eq!(members(&mut s), ["p1"]);
    let mut r = retain(&lens);
    let demand = s.run_value(&r);
    assert_eq!(demand["error"], "demand", "{demand}");
    r["blocks"] = json!(at(&demand["demand"]));
    let answer = s.run_value(&r);
    assert_eq!(answer["ok"], true, "{answer}");
    assert_ne!(answer["scene"], run.answer["scene"]);
    assert!(answer.to_string().contains("renamed"), "{answer}");
    assert_eq!(members(&mut s), ["i1", "i2", "p1"]);
}

#[test]
fn views_share_the_kept_blocks() {
    let a = layered(json!({"subgraph": hops(1)}));
    let b = layered(json!({"subgraph": hops(2)}));
    let mut s = seed(&["p1"]);
    let first = demand_loop(&mut s, view(&a, "a"), false);
    let second = demand_loop(&mut s, view(&b, "b"), false);
    let alone = demand_loop(&mut seed(&["p1"]), view(&b, "b"), false);
    let asked = |rounds: &[Vec<String>]| rounds.iter().map(Vec::len).sum::<usize>();
    assert!(asked(&second.rounds) < asked(&alone.rounds));
    assert_eq!(
        without_retained(&second.answer)["scene"],
        without_retained(&alone.answer)["scene"]
    );
    // The first view fell behind with the revision, and is current again when asked, unchanged.
    let held = union(&mut s);
    assert_eq!(held["perView"][0]["behind"], true, "{held}");
    let back = s.run_value(&view(&a, "a"));
    assert_eq!(back["ok"], true, "{back}");
    assert_eq!(
        without_retained(&back)["scene"],
        without_retained(&first.answer)["scene"]
    );
    assert_eq!(back["lensVersion"], first.answer["lensVersion"]);
}

#[test]
fn a_loaded_snapshot_keeps_what_the_lens_certified() {
    let lens = json!({"subgraph": {"seeds": {"subtree": "team"}, "expand": {"hops": 1}},
        "grouping": [{"by": "kind"}], "render": {"strategy": "layered"}});
    let mut s = seed(&["p6"]);
    let run = demand_loop(&mut s, retain(&lens), false);
    let mut replica = EngineSession::default();
    let loaded =
        replica.run_value(&json!({"op": "load", "snapshot": state(&mut s), "scene": false}));
    assert_eq!(loaded["ok"], true, "{loaded}");
    let there = replica.run_value(&retain(&lens));
    assert_eq!(there["ok"], true, "{there}");
    assert_eq!(
        without_retained(&there)["scene"],
        without_retained(&run.answer)["scene"]
    );
}

/// `retain` where layouts are deferred: the lens draws from the members, and the scope's own drawing follows when it is asked for.
#[test]
fn a_deferred_layout_gives_the_same_lens_and_scene() {
    let lens = layered(json!({}));
    let mut now = seed(&["p1"]);
    let expected = demand_loop(&mut now, retain(&lens), false);
    let mut s = seed(&["p1"]);
    let mode = s.run_value(&json!({"op": "layoutMode", "mode": "onDemand"}));
    assert_eq!(mode["ok"], true, "{mode}");
    let run = demand_loop(&mut s, retain(&lens), false);
    assert_eq!(run.answer["retained"]["nodes"], 2, "{}", run.answer);
    assert_eq!(
        without_retained(&run.answer)["scene"],
        without_retained(&expected.answer)["scene"]
    );
    // Again, now with the scope's own layout pending.
    let second = s.run_value(&retain(&lens));
    assert_eq!(second["ok"], true, "{second}");
    assert!(second.get("retained").is_none(), "{second}");
    let scene = |s: &mut EngineSession| s.run_value(&json!({"op": "scene"}))["scene"].clone();
    let (a, b) = (scene(&mut s), scene(&mut now));
    assert!(a["nodes"].as_array().is_some_and(|n| n.len() == 3), "{a}");
    assert_eq!(a["nodes"], b["nodes"]);
    assert_eq!(members(&mut s), members(&mut now));
}
