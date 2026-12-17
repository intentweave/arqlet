//! Provisional (ADR 0051 section 6, #693): the default of a large scope. A scope lens of `LARGE_SCOPE_MEMBERS` members or more is
//! drawn with `liftEdges: true` and a node budget of `LARGE_SCOPE_NODE_BUDGET`, unless the request names those options; the answer
//! says so (`scopeDefault`). Below the threshold the answer is today's, byte for byte.
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::scope::{LARGE_SCOPE_MEMBERS, LARGE_SCOPE_NODE_BUDGET};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

/// One root, `modules` modules of `per` leaves each (so `1 + modules * (1 + per)` members), a chain of calls inside each module,
/// calls across modules, parallel edges, a self-loop and a cycle. Deterministic.
pub(crate) fn graph(modules: usize, per: usize) -> Value {
    let mut nodes = vec![json!({"id": "root", "kind": "k", "label": "root"})];
    let mut edges = Vec::new();
    for m in 0..modules {
        nodes.push(json!({"id": format!("m{m}"), "kind": "k", "label": format!("m{m}"), "parentId": "root"}));
        for l in 0..per {
            nodes.push(json!({"id": format!("m{m}l{l}"), "kind": "k", "label": format!("m{m}l{l}"), "parentId": format!("m{m}")}));
            if l > 0 {
                edges.push(json!({"id": format!("c{m}_{l}"), "kind": "calls", "source": format!("m{m}l{}", l - 1), "target": format!("m{m}l{l}")}));
            }
        }
        let next = (m + 1) % modules;
        edges.push(json!({"id": format!("x{m}"), "kind": "calls", "source": format!("m{m}l0"), "target": format!("m{next}l1")}));
        edges.push(json!({"id": format!("y{m}"), "kind": "calls", "source": format!("m{m}l0"), "target": format!("m{next}l1")}));
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": "m0l0", "target": "m0l0"}));
    edges.push(json!({"id": "back", "kind": "calls", "source": "m1l1", "target": "m0l0"}));
    edges.push(json!({"id": "fwd", "kind": "calls", "source": "m0l0", "target": "m1l1"}));
    json!({"nodes": nodes, "edges": edges})
}

fn serve(session: &mut EngineSession, request: Value, graph: &Value) -> Value {
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..40 {
        let mut r = request.clone();
        r["blocks"] = json!(blocks);
        r["round"] = json!(round);
        let answer = session.run_value(&r);
        if answer["error"] != "demand" {
            return answer;
        }
        let loaded = call(
            json!({"op": "referenceBlocks", "graph": graph, "revision": 7,
            "demands": answer["demand"]["blocks"]}),
        );
        blocks.extend(loaded["blocks"].as_array().unwrap().clone());
    }
    panic!("the demand never ended");
}

pub(crate) fn open(graph: &Value, extra: Value) -> (EngineSession, Value) {
    let mut session = EngineSession::default();
    let mut request = json!({"op": "openScope", "open": true, "revision": 7,
        "scope": {"kind": "subtree", "root": "root"}, "layout": "defer", "scene": false});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    let answer = serve(&mut session, request, graph);
    assert_eq!(answer["ok"], true, "{answer}");
    (session, answer)
}

fn scene(session: &mut EngineSession) -> Value {
    let answer = session.run_value(&json!({"op": "scene"}));
    assert_eq!(answer["ok"], true, "{answer}");
    answer["scene"].clone()
}

fn members(answer: &Value) -> usize {
    answer["nodes"].as_array().unwrap().len()
}

/// 1 + 30 * (1 + 40) = 1,231 members.
fn large() -> Value {
    graph(30, 40)
}

/// Members drawn and members inside collapsed containers, from the source graph's parent links (independent of the engine).
fn reachable(g: &Value, scene: &Value) -> (usize, usize) {
    let parent: BTreeMap<&str, Option<&str>> = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n["parentId"].as_str()))
        .collect();
    let nodes = scene["nodes"].as_array().unwrap();
    let collapsed: BTreeSet<&str> = nodes
        .iter()
        .filter(|n| n["collapsed"] == true)
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    let mut inside = 0;
    for id in parent.keys() {
        let mut at = parent[id];
        while let Some(p) = at {
            if collapsed.contains(p) {
                inside += 1;
                break;
            }
            at = parent.get(p).copied().flatten();
        }
    }
    (nodes.len(), inside)
}

fn any_collapsed(scene: &Value) -> bool {
    scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["collapsed"] == true)
}

#[test]
fn the_constants_are_the_owner_decision() {
    assert_eq!(
        (LARGE_SCOPE_MEMBERS, LARGE_SCOPE_NODE_BUDGET),
        (1_000, 1_500)
    );
}

#[test]
fn a_scope_below_the_threshold_answers_as_before() {
    let g = graph(10, 40);
    let (mut a, answer) = open(&g, json!({}));
    assert!(members(&g) < LARGE_SCOPE_MEMBERS);
    assert!(answer.get("scopeDefault").is_none(), "{answer}");
    // Byte-identical to the request that names the old defaults: edges not lifted, no budget.
    let (mut b, _) = open(
        &g,
        json!({"options": {"liftEdges": false, "levelOfDetail": null}}),
    );
    assert_eq!(scene(&mut a).to_string(), scene(&mut b).to_string());
    assert!(!any_collapsed(&scene(&mut a)));
}

#[test]
fn the_threshold_is_at_one_thousand_members() {
    // 1 + 24 * 41 = 985 members, plus 15 leaves in one module: exactly 1,000.
    let mut g = graph(24, 40);
    for l in 40..55 {
        g["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": format!("m0l{l}"), "kind": "k", "label": "x", "parentId": "m0"}));
    }
    let (_, answer) = open(&g, json!({}));
    assert_eq!(members(&g), 1000);
    assert_eq!(
        answer["scopeDefault"],
        json!({"members": 1000, "threshold": 1000, "liftEdges": true, "nodes": 1500}),
        "{answer}"
    );
    g["nodes"].as_array_mut().unwrap().pop();
    let (_, answer) = open(&g, json!({}));
    assert_eq!(members(&g), 999);
    assert!(answer.get("scopeDefault").is_none());
}

#[test]
fn a_large_scope_says_the_default_applied_and_keeps_every_member_reachable() {
    let g = large();
    let (mut s, answer) = open(&g, json!({}));
    assert_eq!(members(&g), 1231);
    assert_eq!(
        answer["scopeDefault"],
        json!({"members": 1231, "threshold": 1000, "liftEdges": true, "nodes": 1500})
    );
    let (drawn, inside) = reachable(&g, &scene(&mut s));
    assert_eq!(drawn + inside, 1231);
}

#[test]
fn a_budget_that_binds_closes_containers_and_lifts_the_edges() {
    // 1 + 40 * 41 = 1,641 members, over the budget of 1,500: some containers start closed.
    let g = graph(40, 40);
    let (mut s, answer) = open(&g, json!({}));
    let total = members(&g);
    assert_eq!(total, 1641);
    let coarse = scene(&mut s);
    let (drawn, inside) = reachable(&g, &coarse);
    assert!(
        drawn <= LARGE_SCOPE_NODE_BUDGET && inside > 0,
        "{drawn} {inside}"
    );
    assert_eq!(drawn + inside, total);
    // Every edge is drawn or counted in the weight of an aggregated route; none is lost.
    let routes = coarse["routes"].as_array().unwrap();
    let all = g["edges"].as_array().unwrap().len();
    assert!(
        routes.len() < all,
        "{} routes for {all} edges",
        routes.len()
    );
    // The same scope with the defaults named off is the full drawing: all members, no closed container.
    let (mut full, _) = open(
        &g,
        json!({"options": {"liftEdges": false, "levelOfDetail": null}}),
    );
    let full = scene(&mut full);
    assert!(!any_collapsed(&full));
    assert_eq!(full["nodes"].as_array().unwrap().len(), total);
}

#[test]
fn an_explicit_option_wins() {
    let g = graph(40, 40);
    // Lifting off: the budget still applies and the report names only it.
    let (mut s, a) = open(&g, json!({"options": {"liftEdges": false}}));
    assert_eq!(
        a["scopeDefault"],
        json!({"members": 1641, "threshold": 1000, "nodes": 1500})
    );
    assert!(any_collapsed(&scene(&mut s)));
    // A budget of the request's own: the lifted edges still default, the budget is the request's.
    let (mut s, a) = open(&g, json!({"options": {"levelOfDetail": {"nodes": 5000}}}));
    assert_eq!(
        a["scopeDefault"],
        json!({"members": 1641, "threshold": 1000, "liftEdges": true})
    );
    assert_eq!(reachable(&g, &scene(&mut s)), (1641, 0));
    let (mut s, _) = open(&g, json!({"options": {"levelOfDetail": {"nodes": 300}}}));
    assert!(reachable(&g, &scene(&mut s)).0 <= 300);
    // Both named: nothing is defaulted and nothing is reported.
    let (mut s, a) = open(
        &g,
        json!({"options": {"liftEdges": false, "levelOfDetail": null}}),
    );
    assert!(a.get("scopeDefault").is_none(), "{a}");
    assert!(!any_collapsed(&scene(&mut s)));
    // Other options are kept next to the defaults.
    let (_, a) = open(&g, json!({"options": {"direction": "RIGHT"}}));
    assert!(a.get("scopeDefault").is_some());
}

#[test]
fn a_whole_graph_import_is_not_changed() {
    let g = graph(40, 40);
    let mut s = EngineSession::default();
    let answer = s.run_value(
        &json!({"op": "import", "graph": g, "limit": 5000, "layout": "defer", "scene": false}),
    );
    assert_eq!(answer["ok"], true, "{answer}");
    assert!(answer.get("scopeDefault").is_none());
    let scene = scene(&mut s);
    assert!(!any_collapsed(&scene));
    assert_eq!(scene["nodes"].as_array().unwrap().len(), 1641);
}

#[test]
fn a_stale_store_revision_is_refused_as_before() {
    let g = large();
    let (mut s, answer) = open(&g, json!({}));
    assert_eq!(answer["storeRevision"], json!(7));
    let stale = s.run_value(&json!({"op": "scene", "storeRevision": 8}));
    assert_eq!(stale["ok"], false, "{stale}");
    let fresh = s.run_value(&json!({"op": "scene", "storeRevision": 7}));
    assert_eq!(fresh["ok"], true, "{fresh}");
}

// ---- expandScope and refreshScope (the same rule by the resulting member count) ----

fn serve_at(session: &mut EngineSession, request: Value, graph: &Value, revision: u64) -> Value {
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..40 {
        let mut r = request.clone();
        r["blocks"] = json!(blocks);
        r["round"] = json!(round);
        let answer = session.run_value(&r);
        if answer["error"] != "demand" {
            return answer;
        }
        let loaded = call(
            json!({"op": "referenceBlocks", "graph": graph, "revision": revision,
            "demands": answer["demand"]["blocks"]}),
        );
        blocks.extend(loaded["blocks"].as_array().unwrap().clone());
    }
    panic!("the demand never ended");
}

fn open_depth(graph: &Value, depth: u64, extra: Value) -> (EngineSession, Value) {
    let mut session = EngineSession::default();
    let mut request = json!({"op": "openScope", "open": true, "revision": 7, "layout": "defer", "scene": false,
        "scope": {"kind": "subtree", "root": "root", "depth": depth}});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    let answer = serve_at(&mut session, request, graph, 7);
    assert_eq!(answer["ok"], true, "{answer}");
    (session, answer)
}

fn expand(s: &mut EngineSession, g: &Value, extra: Value) -> Value {
    let mut r = json!({"op": "expandScope", "moreDepth": 1, "scene": false});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    let answer = serve_at(s, r, g, 7);
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn refresh(s: &mut EngineSession, g: &Value, extra: Value) -> Value {
    let mut r = json!({"op": "refreshScope", "storeRevision": 8, "scene": false});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    let answer = serve_at(s, r, g, 8);
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

/// `graph(modules, 40)` with `extra` grandchildren under `m0l0` (depth 3), so that a depth-2 scope can be expanded by one level.
fn with_grandchildren(modules: usize, extra: usize) -> Value {
    let mut g = graph(modules, 40);
    for i in 0..extra {
        g["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": format!("g{i}"), "kind": "k", "label": "g", "parentId": "m0l0"}));
    }
    g
}

#[test]
fn an_expansion_across_the_threshold_gets_the_default() {
    let g = graph(40, 40);
    let (mut s, opened) = open_depth(&g, 1, json!({}));
    assert!(opened.get("scopeDefault").is_none());
    let answer = expand(&mut s, &g, json!({}));
    assert_eq!(
        answer["scopeDefault"],
        json!({"members": 1641, "threshold": 1000, "liftEdges": true, "nodes": 1500}),
        "{answer}"
    );
    let drawn = scene(&mut s);
    assert!(any_collapsed(&drawn));
    let (nodes, inside) = reachable(&g, &drawn);
    assert_eq!(nodes + inside, 1641);
}

#[test]
fn an_expansion_that_stays_below_the_threshold_is_as_before() {
    let g = graph(10, 40);
    let (mut s, _) = open_depth(&g, 1, json!({}));
    let answer = expand(&mut s, &g, json!({}));
    assert!(answer.get("scopeDefault").is_none(), "{answer}");
    assert!(!any_collapsed(&scene(&mut s)));
}

#[test]
fn an_explicit_choice_at_the_expansion_wins() {
    let g = graph(40, 40);
    let (mut s, _) = open_depth(&g, 1, json!({}));
    let answer = expand(
        &mut s,
        &g,
        json!({"options": {"liftEdges": false, "levelOfDetail": null}}),
    );
    assert!(answer.get("scopeDefault").is_none(), "{answer}");
    assert!(!any_collapsed(&scene(&mut s)));
    let (mut s, _) = open_depth(&g, 1, json!({}));
    let answer = expand(
        &mut s,
        &g,
        json!({"options": {"levelOfDetail": {"nodes": 300}}}),
    );
    assert_eq!(
        answer["scopeDefault"],
        json!({"members": 1641, "threshold": 1000, "liftEdges": true}),
        "{answer}"
    );
    assert!(reachable(&g, &scene(&mut s)).0 <= 300);
}

#[test]
fn an_expansion_of_a_coarse_scope_stays_coarse() {
    let g = with_grandchildren(40, 5);
    let (mut s, opened) = open_depth(&g, 2, json!({}));
    assert_eq!(opened["scopeDefault"]["members"], json!(1641));
    assert!(any_collapsed(&scene(&mut s)));
    let answer = expand(&mut s, &g, json!({}));
    assert!(answer.get("scopeDefault").is_none(), "{answer}");
    let drawn = scene(&mut s);
    assert!(any_collapsed(&drawn));
    let (nodes, inside) = reachable(&g, &drawn);
    assert_eq!(nodes + inside, 1646);
}

#[test]
fn a_refresh_across_the_threshold_gets_the_default() {
    let (old, new) = (graph(10, 40), graph(40, 40));
    let (mut s, _) = open_depth(&old, 99, json!({}));
    let answer = refresh(&mut s, &new, json!({}));
    assert_eq!(
        answer["scopeDefault"],
        json!({"members": 1641, "threshold": 1000, "liftEdges": true, "nodes": 1500}),
        "{answer}"
    );
    let drawn = scene(&mut s);
    assert!(any_collapsed(&drawn));
    let (nodes, inside) = reachable(&new, &drawn);
    assert_eq!(nodes + inside, 1641);
}

#[test]
fn a_refresh_with_an_explicit_choice_or_below_the_threshold_is_as_before() {
    let (old, new) = (graph(10, 40), graph(40, 40));
    let (mut s, _) = open_depth(&old, 99, json!({}));
    let answer = refresh(
        &mut s,
        &new,
        json!({"options": {"liftEdges": false, "levelOfDetail": null}}),
    );
    assert!(answer.get("scopeDefault").is_none(), "{answer}");
    assert!(!any_collapsed(&scene(&mut s)));
    let (mut s, _) = open_depth(&old, 99, json!({}));
    let answer = refresh(&mut s, &graph(12, 40), json!({}));
    assert!(answer.get("scopeDefault").is_none(), "{answer}");
    assert!(!any_collapsed(&scene(&mut s)));
}

#[test]
fn a_refresh_of_a_coarse_scope_stays_coarse() {
    let old = graph(40, 40);
    let mut new = graph(40, 40);
    new["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "extra", "kind": "k", "label": "x", "parentId": "m3"}));
    let (mut s, opened) = open_depth(&old, 99, json!({}));
    assert!(opened.get("scopeDefault").is_some());
    let answer = refresh(&mut s, &new, json!({}));
    assert!(answer.get("scopeDefault").is_none(), "{answer}");
    let drawn = scene(&mut s);
    assert!(any_collapsed(&drawn));
    let (nodes, inside) = reachable(&new, &drawn);
    assert_eq!(nodes + inside, 1642);
}

// ---- the choices of the session travel through a fresh re-import (review of #701) ----

fn session_options(s: &mut EngineSession) -> Value {
    let e = s.run_value(&json!({"op": "export"}));
    assert_eq!(e["ok"], true, "{e}");
    e["snapshot"]["options"].clone()
}

#[test]
fn an_explicit_choice_at_open_survives_a_fresh_expansion() {
    let g = with_grandchildren(40, 5);
    let off = json!({"options": {"liftEdges": false, "levelOfDetail": null}});
    let (mut s, opened) = open_depth(&g, 2, off);
    assert!(opened.get("scopeDefault").is_none());
    assert!(!any_collapsed(&scene(&mut s)));
    let answer = expand(&mut s, &g, json!({"layout": "fresh"}));
    assert!(answer.get("scopeDefault").is_none(), "{answer}");
    assert!(!any_collapsed(&scene(&mut s)));
}

#[test]
fn an_explicit_choice_at_open_survives_a_fresh_refresh() {
    let old = graph(40, 40);
    let mut new = graph(40, 40);
    new["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "extra", "kind": "k", "label": "x", "parentId": "m3"}));
    let off = json!({"options": {"liftEdges": false, "levelOfDetail": null}});
    let (mut s, _) = open_depth(&old, 99, off);
    let answer = refresh(&mut s, &new, json!({"layout": "fresh"}));
    assert!(answer.get("scopeDefault").is_none(), "{answer}");
    assert!(!any_collapsed(&scene(&mut s)));
}

#[test]
fn the_other_options_of_the_session_travel_through_a_re_import() {
    // 985 members, an option of the session, then an expansion to 1,005: the crossing draws again with the default.
    let g = with_grandchildren(24, 20);
    let (mut s, _) = open_depth(&g, 2, json!({"options": {"selfLoopClearance": 7}}));
    let answer = expand(&mut s, &g, json!({}));
    assert!(answer.get("scopeDefault").is_some(), "{answer}");
    assert_eq!(session_options(&mut s)["selfLoopClearance"], json!(7.0));
    // The request's own options override per key.
    let (mut s, _) = open_depth(&g, 2, json!({"options": {"selfLoopClearance": 7}}));
    expand(&mut s, &g, json!({"options": {"selfLoopClearance": 9}}));
    assert_eq!(session_options(&mut s)["selfLoopClearance"], json!(9.0));
    // An explicit fresh layout never kept them.
    let (mut s, _) = open_depth(&g, 2, json!({"options": {"selfLoopClearance": 7}}));
    expand(&mut s, &g, json!({"layout": "fresh"}));
    assert_eq!(session_options(&mut s)["selfLoopClearance"], json!(7.0));
}

#[test]
fn the_applied_defaults_persist_in_the_session() {
    let g = with_grandchildren(40, 5);
    let (mut s, _) = open_depth(&g, 2, json!({}));
    let options = session_options(&mut s);
    assert_eq!(options["liftEdges"], json!(true));
    assert_eq!(options["levelOfDetail"]["nodes"], json!(1500));
}
