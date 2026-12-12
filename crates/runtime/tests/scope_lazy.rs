//! Opening a scope without layout, and the early refusal by member count (#598, provisional).
//!
//! `openScope` with `open: true` and `layout: "defer"` (or the session mode `onDemand`) resolves and imports the members and
//! leaves the layout for the first request that needs a drawing; `expandScope` takes `layout: "defer"` for the patch path. A scope
//! known to exceed the view limit (or the nodes of a budget) is refused from the blocks in hand, before the next level is asked
//! for, with the count and the bound, and without a change to the session.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

/// A hub `h` with `n` leaves `l0..`, a few edges among leaves, a self-loop and parallel edges; the leaves are children of `h`.
fn star(n: usize) -> Value {
    let mut nodes = vec![json!({"id": "h", "kind": "k", "label": "h"})];
    let mut edges = vec![
        json!({"id": "hh", "kind": "calls", "source": "h", "target": "h"}),
        json!({"id": "x0", "kind": "calls", "source": "h", "target": "l0"}),
        json!({"id": "x1", "kind": "owns", "source": "h", "target": "l0"}),
    ];
    for i in 0..n {
        nodes.push(
            json!({"id": format!("l{i}"), "kind": "k", "label": format!("l{i}"), "parentId": "h"}),
        );
        edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": format!("l{i}"), "target": "h"}));
        if i > 0 && i % 7 == 0 {
            edges.push(json!({"id": format!("c{i}"), "kind": "calls", "source": format!("l{i}"), "target": format!("l{}", i - 1)}));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

/// Answers the demands of `request` from the reference adapter; the answer and the number of rounds the host answered.
fn serve(s: &mut EngineSession, request: Value, graph: &Value) -> (Value, usize) {
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..40 {
        let mut r = request.clone();
        r["blocks"] = json!(blocks);
        r["round"] = json!(round);
        let answer = s.run_value(&r);
        if answer["error"] != "demand" {
            return (answer, round);
        }
        let loaded = call(
            json!({"op": "referenceBlocks", "graph": graph, "revision": 7,
            "demands": answer["demand"]["blocks"]}),
        );
        blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
    }
    panic!("the demand never ended");
}

fn open(s: &mut EngineSession, graph: &Value, scope: Value, extra: Value) -> (Value, usize) {
    // The default automatic page (ADR 0043 step 6d) is off here: these tests are of the unpaged expansion and its refusals.
    let mut request =
        json!({"op": "openScope", "open": true, "scope": scope, "revision": 7, "autoPage": false});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    serve(s, request, graph)
}

fn hood(hops: u64) -> Value {
    json!({"kind": "neighbourhood", "anchors": ["l0"], "hops": hops})
}

fn scene_ids(s: &mut EngineSession) -> Vec<String> {
    let a = s.run_value(&json!({"op": "scene"}));
    assert_eq!(a["ok"], true, "{a}");
    let mut ids: Vec<String> = a["scene"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    ids.sort();
    ids
}

/// The whole scene of the session (geometry, routes, everything the drawing says), not only the ids.
fn whole_scene(s: &mut EngineSession) -> Value {
    let a = s.run_value(&json!({"op": "scene"}));
    assert_eq!(a["ok"], true, "{a}");
    a["scene"].clone()
}

#[test]
fn a_deferred_open_has_no_scene_and_lays_out_when_asked() {
    let g = star(40);
    let scope = json!({"kind": "subtree", "root": "h"});
    let mut now = EngineSession::default();
    let (a, _) = open(&mut now, &g, scope.clone(), json!({}));
    assert_eq!(a["ok"], true, "{a}");
    assert!(a.get("scene").is_some());

    let mut lazy = EngineSession::default();
    let (b, _) = open(&mut lazy, &g, scope.clone(), json!({"layout": "defer"}));
    assert_eq!(b["ok"], true, "{b}");
    assert!(b.get("scene").is_none(), "no scene before a layout: {b}");
    assert_eq!(b["layoutPending"], true, "{b}");
    for key in [
        "scope",
        "scopeKey",
        "completeness",
        "stubs",
        "boundary",
        "boundaryCounts",
        "reparented",
        "storeRevision",
    ] {
        assert_eq!(a[key], b[key], "{key}");
    }
    // The scope reads (the content of the answer) are those of the scoped session; the drawing comes with the first view.
    assert_eq!(scene_ids(&mut lazy), scene_ids(&mut now));
    assert_eq!(whole_scene(&mut lazy), whole_scene(&mut now));
    let again = lazy.run_value(&json!({"op": "scene"}));
    assert!(again["scene"]["nodes"].as_array().unwrap().len() > 40);

    // The session mode does the same without the option.
    let mut mode = EngineSession::default();
    assert_eq!(
        mode.run_value(&json!({"op": "layoutMode", "mode": "onDemand"}))["ok"],
        true
    );
    let (c, _) = open(&mut mode, &g, scope, json!({}));
    assert!(c.get("scene").is_none(), "{c}");
    assert_eq!(scene_ids(&mut mode), scene_ids(&mut now));
    assert_eq!(whole_scene(&mut mode), whole_scene(&mut now));
}

#[test]
fn a_deferred_expansion_lays_out_on_the_first_view() {
    let g = star(40);
    let mut now = EngineSession::default();
    let mut lazy = EngineSession::default();
    for (s, extra) in [
        (&mut now, json!({})),
        (&mut lazy, json!({"layout": "defer"})),
    ] {
        let (a, _) = open(s, &g, hood(0), extra);
        assert_eq!(a["ok"], true, "{a}");
    }
    let (a, _) = serve(
        &mut now,
        json!({"op": "expandScope", "at": ["l0"], "hops": 1}),
        &g,
    );
    let (b, _) = serve(
        &mut lazy,
        json!({"op": "expandScope", "at": ["l0"], "hops": 1, "layout": "defer"}),
        &g,
    );
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(b["ok"], true, "{b}");
    assert!(b.get("scene").is_none(), "{b}");
    assert_eq!(b["layoutPending"], true, "{b}");
    assert_eq!(a["added"], b["added"]);
    assert_eq!(a["completeness"], b["completeness"]);
    assert_eq!(scene_ids(&mut lazy), scene_ids(&mut now));
    assert_eq!(whole_scene(&mut lazy), whole_scene(&mut now));
}

/// A default open, then `steps` expansions, each with `layout` (`None`: the default); the whole scene at the end.
fn open_then_expand(g: &Value, scope: Value, open_extra: Value, steps: &[(Value, bool)]) -> Value {
    let mut s = EngineSession::default();
    let (a, _) = open(&mut s, g, scope, open_extra);
    assert_eq!(a["ok"], true, "{a}");
    for (step, defer) in steps {
        let mut request = step.clone();
        if *defer {
            request["layout"] = json!("defer");
        }
        let (b, _) = serve(&mut s, request, g);
        assert_eq!(b["ok"], true, "{b}");
    }
    whole_scene(&mut s)
}

#[test]
fn deferred_expansions_after_a_default_open_give_the_default_scene() {
    // What holds: the patch path lays the new members out once the layout runs, from the state the open left; with a default
    // open (laid out) one deferred expansion ends in the scene of the same expansion made by default (whole scene).
    let g = star(40);
    let one = [(json!({"op": "expandScope", "at": ["l0"], "hops": 1}), false)];
    let one_lazy = [(json!({"op": "expandScope", "at": ["l0"], "hops": 1}), true)];
    assert_eq!(
        open_then_expand(&g, hood(0), json!({}), &one),
        open_then_expand(&g, hood(0), json!({}), &one_lazy)
    );
    // Two deferred expansions in a row coalesce into one layout of the union from the laid-out state: the same members, not
    // necessarily the geometry of two patches laid out one after the other.
    let two = [
        (json!({"op": "expandScope", "at": ["l0"], "hops": 1}), false),
        (json!({"op": "expandScope", "at": ["l7"], "hops": 1}), false),
    ];
    let two_lazy = [
        (json!({"op": "expandScope", "at": ["l0"], "hops": 1}), true),
        (json!({"op": "expandScope", "at": ["l7"], "hops": 1}), true),
    ];
    let (x, y) = (
        open_then_expand(&g, hood(0), json!({}), &two),
        open_then_expand(&g, hood(0), json!({}), &two_lazy),
    );
    assert_eq!(
        by_id(&x["nodes"]).keys().collect::<Vec<_>>(),
        by_id(&y["nodes"]).keys().collect::<Vec<_>>()
    );
}

#[test]
fn a_deferred_open_with_deferred_expansions_has_the_geometry_of_the_larger_scope_opened_fresh() {
    // Not "the same as a default open and default expansions" (those lay out in steps, the deferred ones once on the union): the
    // union laid out once, as the larger scope opened at once would be.
    let g = star(40);
    let steps = [
        (json!({"op": "expandScope", "at": ["l0"], "hops": 1}), true),
        (json!({"op": "expandScope", "at": ["l7"], "hops": 1}), true),
    ];
    let stepped = open_then_expand(&g, hood(0), json!({"layout": "defer"}), &steps);
    let mut whole = EngineSession::default();
    let (a, _) = open(
        &mut whole,
        &g,
        json!({"kind": "neighbourhood", "anchors": ["l0", "l7"], "hops": 1}),
        json!({}),
    );
    assert_eq!(a["ok"], true, "{a}");
    let whole = whole_scene(&mut whole);
    // Not byte for byte: the patch appends the new members and edges after the old ones, so the arrays are in another order (and
    // the routes, which depend on it, may differ; `revision` and `layoutVersion` count the steps). What is the same: the members and
    // the geometry of every node, and the set of routes.
    assert_eq!(by_id(&stepped["nodes"]), by_id(&whole["nodes"]));
    assert_eq!(
        by_id(&stepped["routes"]).keys().collect::<Vec<_>>(),
        by_id(&whole["routes"]).keys().collect::<Vec<_>>()
    );
}

fn by_id(list: &Value) -> std::collections::BTreeMap<String, Value> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap().to_string(), n.clone()))
        .collect()
}

#[test]
fn evict_scope_defers_its_layout() {
    let g = star(40);
    let grow = json!({"op": "expandScope", "at": ["l0"], "hops": 2});
    let mut now = EngineSession::default();
    let mut lazy = EngineSession::default();
    for (s, defer) in [(&mut now, false), (&mut lazy, true)] {
        let (a, _) = open(s, &g, hood(0), json!({}));
        assert_eq!(a["ok"], true, "{a}");
        let (b, _) = serve(s, grow.clone(), &g);
        assert_eq!(b["ok"], true, "{b}");
        let mut evict = json!({"op": "evictScope", "drop": ["l5", "l6"]});
        if defer {
            evict["layout"] = json!("defer");
        }
        let answer = s.run_value(&evict);
        assert_eq!(answer["ok"], true, "{answer}");
        assert_eq!(answer["evicted"].as_array().map(Vec::len), Some(2));
        if defer {
            assert!(answer.get("scene").is_none(), "{answer}");
            assert_eq!(answer["layoutPending"], true, "{answer}");
        }
    }
    assert_eq!(whole_scene(&mut lazy), whole_scene(&mut now));
}

#[test]
fn a_scope_over_the_view_limit_is_refused_from_the_level_that_shows_it() {
    let g = star(10_050);
    let mut s = EngineSession::default();
    for (scope, what) in [
        (json!({"kind": "subtree", "root": "h"}), "subtree"),
        (
            json!({"kind": "neighbourhood", "anchors": ["h"], "hops": 1}),
            "neighbourhood",
        ),
    ] {
        let (a, rounds) = open(&mut s, &g, scope, json!({"layout": "defer"}));
        assert_eq!(a["ok"], false, "{what}: {a}");
        assert_eq!(a["error"], "viewLimit", "{what}: {a}");
        assert_eq!(a["limit"], 10_000);
        assert_eq!(a["wanted"], 10_051);
        assert_eq!(a["atLeast"], true);
        // One demand answered (the hub's adjacency, with its children), then the count is known: no round for the 10,050.
        assert_eq!(rounds, 1, "{what}");
        assert_eq!(
            s.run_value(&json!({"op": "export"}))["ok"],
            false,
            "{what}: no state"
        );
    }
}

#[test]
fn a_budget_of_nodes_refuses_as_early() {
    let g = star(60);
    let mut s = EngineSession::default();
    let (a, rounds) = open(
        &mut s,
        &g,
        json!({"kind": "subtree", "root": "h"}),
        json!({"budget": {"nodes": 20}}),
    );
    assert_eq!(a["error"], "budget", "{a}");
    assert_eq!(a["wanted"]["nodes"], 61);
    assert_eq!(a["wanted"]["bytes"], Value::Null);
    assert_eq!(a["pinned"]["bytes"], Value::Null);
    assert_eq!(a["atLeast"], true);
    assert_eq!(a["budget"]["nodes"], 20);
    assert_eq!(rounds, 1);
    assert_eq!(s.run_value(&json!({"op": "export"}))["ok"], false);
}

#[test]
fn a_refused_open_and_a_refused_expansion_change_nothing() {
    let g = star(10_050);
    let mut s = EngineSession::default();
    let (a, _) = open(&mut s, &g, hood(0), json!({}));
    assert_eq!(a["ok"], true, "{a}");
    let before = s.run_value(&json!({"op": "export"}));
    assert_eq!(before["ok"], true);

    // Another scope over the limit on the same session.
    let (b, _) = open(
        &mut s,
        &g,
        json!({"kind": "subtree", "root": "h"}),
        json!({}),
    );
    assert_eq!(b["error"], "viewLimit", "{b}");
    assert_eq!(s.run_value(&json!({"op": "export"})), before);

    // An expansion over the limit.
    let (c, rounds) = serve(
        &mut s,
        json!({"op": "expandScope", "at": ["h"], "hops": 1}),
        &g,
    );
    assert_eq!(c["error"], "viewLimit", "{c}");
    assert_eq!(c["limit"], 10_000);
    assert!(c["wanted"].as_u64().unwrap() > 10_000);
    assert_eq!(rounds, 1, "the hub's adjacency, then the count shows it");
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
}

#[test]
fn a_scope_at_the_limit_still_opens() {
    // 9,999 leaves and the hub: exactly 10,000 members.
    let g = star(9_999);
    let mut s = EngineSession::default();
    let (a, _) = open(
        &mut s,
        &g,
        json!({"kind": "subtree", "root": "h"}),
        json!({"layout": "defer", "scene": false}),
    );
    assert_eq!(
        a["ok"],
        true,
        "{}",
        &a.to_string()[..200.min(a.to_string().len())]
    );
}

fn head(v: &Value) -> String {
    let t = v.to_string();
    t[..300.min(t.len())].to_string()
}

#[test]
fn an_expansion_on_a_budget_makes_room_by_eviction_and_is_not_refused_early() {
    // The early check leaves a session with a budget to the check after the eviction: the members known so far may exceed the
    // budget's nodes while the eviction makes room, so the expansion is answered, not refused as `viewLimit` or `budget`.
    let g = star(40);
    let mut s = EngineSession::default();
    let (a, _) = open(&mut s, &g, hood(0), json!({"budget": {"nodes": 6}}));
    assert_eq!(a["ok"], true, "{a}");
    let mut evicted = 0;
    for at in ["l0", "l7", "l20", "l21", "l30"] {
        let (b, _) = serve(
            &mut s,
            json!({"op": "expandScope", "at": [at], "hops": 1, "layout": "defer", "scene": false}),
            &g,
        );
        assert_eq!(b["ok"], true, "{at}: {}", head(&b));
        evicted += b["evicted"].as_array().map_or(0, Vec::len);
        let held = s.run_value(&json!({"op": "export"}));
        let n = held["snapshot"]["graph"]["nodes"].as_array().unwrap().len();
        assert!(n <= 6, "{at}: {n} nodes, over the budget");
    }
    assert!(evicted > 0, "room was made by eviction");
}

#[test]
fn an_expansion_counts_the_nodes_it_adds_not_those_already_members() {
    // 9,999 leaves and the hub are exactly 10,000 members. The scope holds l0 first; expanding at the hub reaches every leaf, l0
    // (a member) among them, and the hub (l0's parent): each counted once, so the limit is met, not passed.
    let g = star(9_999);
    let mut s = EngineSession::default();
    let (a, _) = open(
        &mut s,
        &g,
        hood(0),
        json!({"layout": "defer", "scene": false}),
    );
    assert_eq!(a["ok"], true, "{a}");
    let (b, _) = serve(
        &mut s,
        json!({"op": "expandScope", "at": ["h"], "hops": 1, "layout": "defer", "scene": false}),
        &g,
    );
    assert_eq!(b["ok"], true, "{}", head(&b));
    // One more leaf is over the limit.
    let g = star(10_000);
    let mut s = EngineSession::default();
    let (a, _) = open(
        &mut s,
        &g,
        hood(0),
        json!({"layout": "defer", "scene": false}),
    );
    assert_eq!(a["ok"], true, "{a}");
    let (c, _) = serve(
        &mut s,
        json!({"op": "expandScope", "at": ["h"], "hops": 1, "layout": "defer", "scene": false}),
        &g,
    );
    assert_eq!(c["error"], "viewLimit", "{}", head(&c));
    assert_eq!(c["wanted"], 10_001);
}
