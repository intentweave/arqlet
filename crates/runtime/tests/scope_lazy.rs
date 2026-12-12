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
    let mut request = json!({"op": "openScope", "open": true, "scope": scope, "revision": 7});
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
        assert_eq!(a["members"], 10_051);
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
    assert_eq!(a["members"], 61);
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
    assert!(c["members"].as_u64().unwrap() > 10_000);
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
