//! Acceptance of `refreshScope` (#585, ADR 0043 addendum "refreshScope as built (acceptance)", provisional). Every test sends
//! requests to a session through its `run_value` (the session half of `dispatch`) and compares the answer with an oracle outside
//! the implementation: a **fresh session**, the same scope opened with `openScope` on the store graph at the new revision, fed by
//! `referenceBlocks`. A refused refresh changes no state.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::BTreeSet;

const OLD: u64 = 7;
const NEW: u64 = 8;

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

fn node(id: &str, kind: &str, parent: Option<&str>) -> Value {
    let mut n = json!({"id": id, "kind": kind, "label": id});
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

/// pkg > {m1, m2 (modules), f1 (flow)}, m1 > s1, m2 > s2 (signals), top level: m3 (module), s3 (signal), f2 (flow), h1, h2 (hw).
/// A cycle (m1, m2, m3), a self-loop (m1, s3), parallel edges (m1 to m2), an edge to an id the store lacks and an edge without a
/// target.
fn graph() -> Value {
    json!({
        "nodes": [node("pkg", "pkg", None), node("m1", "module", Some("pkg")), node("m2", "module", Some("pkg")),
                  node("m3", "module", None), node("s1", "signal", Some("m1")), node("s2", "signal", Some("m2")),
                  node("s3", "signal", None), node("f1", "flow", Some("pkg")), node("f2", "flow", None),
                  node("h1", "hw", None), node("h2", "hw", None)],
        "edges": [
            edge("m1m2a", "calls", "m1", Some("m2")), edge("m1m2b", "owns", "m1", Some("m2")), edge("m2m3", "calls", "m2", Some("m3")),
            edge("m3m1", "calls", "m3", Some("m1")), edge("m1m1", "calls", "m1", Some("m1")),
            edge("m1s1", "has", "m1", Some("s1")), edge("s1s2", "drives", "s1", Some("s2")), edge("s2s3", "drives", "s2", Some("s3")),
            edge("s3s3", "drives", "s3", Some("s3")), edge("s3h1", "drives", "s3", Some("h1")), edge("h1m3", "reads", "h1", Some("m3")),
            edge("m2h2", "reads", "m2", Some("h2")), edge("h1h2", "reads", "h1", Some("h2")),
            edge("s1ghost", "drives", "s1", Some("nowhere")), edge("m3open", "calls", "m3", None),
            edge("f1m1", "uses", "f1", Some("m1")), edge("f1f2", "uses", "f1", Some("f2")), edge("pkgm1", "has", "pkg", Some("m1")),
        ]
    })
}

// ---- Store changes (the graph at revision 8 is the graph at 7 with some of these applied) ----

fn nodes(g: &mut Value) -> &mut Vec<Value> {
    g["nodes"].as_array_mut().unwrap()
}
fn edges(g: &mut Value) -> &mut Vec<Value> {
    g["edges"].as_array_mut().unwrap()
}
fn node_mut<'a>(g: &'a mut Value, id: &str) -> &'a mut Value {
    nodes(g).iter_mut().find(|n| n["id"] == id).unwrap()
}
fn edge_mut<'a>(g: &'a mut Value, id: &str) -> &'a mut Value {
    edges(g).iter_mut().find(|n| n["id"] == id).unwrap()
}
fn drop_edge(g: &mut Value, id: &str) {
    edges(g).retain(|e| e["id"] != id);
}
/// A node leaves the store; with `with_edges` its edges go too (otherwise they dangle: the store keeps them, unresolved).
fn drop_node(g: &mut Value, id: &str, with_edges: bool) {
    nodes(g).retain(|n| n["id"] != id);
    if with_edges {
        edges(g).retain(|e| e["source"] != id && e["target"] != id);
    }
}
fn add_edge(g: &mut Value, id: &str, kind: &str, s: &str, t: Option<&str>) {
    edges(g).push(edge(id, kind, s, t));
}

type Change = fn(&mut Value);

/// Inside the scope of m1 (hops 1): labels, kinds of edges, removals, a node that joins.
const INSIDE: &[(&str, Change)] = &[
    ("label and edge kind", |g| {
        node_mut(g, "m2")["label"] = json!("M two");
        edge_mut(g, "m1m2b")["kind"] = json!("calls");
        node_mut(g, "s1")["kind"] = json!("wire");
    }),
    ("an edge among members is removed", |g| drop_edge(g, "m3m1")),
    ("a member is removed with its edges", |g| {
        drop_node(g, "s1", true)
    }),
    ("a new edge brings a node in", |g| {
        add_edge(g, "m1s3", "drives", "m1", Some("s3"))
    }),
    ("an edge changes its ends", |g| {
        edge_mut(g, "m2m3")["target"] = json!("m1");
    }),
];

/// At the border: new and removed open ends of every kind.
const BOUNDARY: &[(&str, Change)] = &[
    ("a new stub", |g| {
        add_edge(g, "m2f2", "uses", "m2", Some("f2"))
    }),
    ("a stub disappears", |g| drop_edge(g, "m2h2")),
    ("an unresolved end", |g| {
        add_edge(g, "m3zz", "calls", "m3", Some("zz"))
    }),
    ("a target-less edge", |g| {
        add_edge(g, "m1none", "calls", "m1", None)
    }),
    ("a target-less edge gets a target", |g| {
        edge_mut(g, "m3open")["target"] = json!("m1");
    }),
    ("a node the unresolved end names is created", |g| {
        nodes(g).push(node("nowhere", "signal", None))
    }),
    (
        "the far end of a cut edge is deleted, the edge stays",
        |g| drop_node(g, "h2", false),
    ),
    ("a cycle, a self-loop and parallel edges", |g| {
        add_edge(g, "s2m1", "drives", "s2", Some("m1"));
        add_edge(g, "m3m3", "calls", "m3", Some("m3"));
        add_edge(g, "m1m2c", "calls", "m1", Some("m2"));
        add_edge(g, "m2h2b", "reads", "m2", Some("h2"));
        drop_edge(g, "m1m1");
    }),
];

fn scope_m1() -> Value {
    json!({"kind": "neighbourhood", "anchors": ["m1"], "hops": 1})
}
fn scope_labels() -> Value {
    json!({"kind": "labels", "kinds": ["module"]})
}
fn scope_subtree() -> Value {
    json!({"kind": "subtree", "root": "pkg"})
}

const KINDS: &[(&str, Change)] = &[
    ("a node joins the kind", |g| {
        node_mut(g, "s1")["kind"] = json!("module")
    }),
    ("a node leaves the kind", |g| {
        node_mut(g, "m2")["kind"] = json!("signal")
    }),
    ("a node of the kind is added and one removed", |g| {
        nodes(g).push(node("m4", "module", None));
        add_edge(g, "m4m3", "calls", "m4", Some("m3"));
        drop_node(g, "m3", true);
    }),
];

const TREE: &[(&str, Change)] = &[
    ("a child is added", |g| {
        nodes(g).push(node("g1", "module", Some("pkg")));
        add_edge(g, "g1m3", "calls", "g1", Some("m3"));
    }),
    ("a child is removed", |g| drop_node(g, "f1", true)),
    ("a child leaves the subtree", |g| {
        node_mut(g, "m2")
            .as_object_mut()
            .unwrap()
            .remove("parentId");
    }),
    ("a node moves in", |g| {
        node_mut(g, "m3")["parentId"] = json!("m2")
    }),
];

// ---- The host, the oracle and the comparison ----

/// Answers the demands of a request from the reference adapter, as a host would from a store, up to 40 rounds.
fn serve(session: &mut EngineSession, request: Value, graph: &Value, revision: u64) -> Value {
    serve_with(session, request, graph, revision, &|_| {})
}

fn serve_with(
    session: &mut EngineSession,
    request: Value,
    graph: &Value,
    revision: u64,
    tamper: &dyn Fn(&mut Vec<Value>),
) -> Value {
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
        assert_eq!(loaded["ok"], true, "{loaded}");
        blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
        tamper(&mut blocks);
    }
    panic!("the demand never ended");
}

fn open_at(graph: &Value, scope: &Value, extra: &Value, revision: u64) -> (EngineSession, Value) {
    let mut session = EngineSession::default();
    let mut request =
        json!({"op": "openScope", "open": true, "scope": scope, "revision": revision});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    let answer = serve(&mut session, request, graph, revision);
    assert_eq!(answer["ok"], true, "{answer}");
    (session, answer)
}

/// The options that make the scene draw the open ends, so that a scene comparison covers them.
fn drawn() -> Value {
    json!({"options": {"appearance": {"openEnds": "unresolved"}}})
}

fn refresh(s: &mut EngineSession, g: &Value, extra: Value) -> Value {
    let mut r = json!({"op": "refreshScope", "storeRevision": NEW});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    serve(s, r, g, NEW)
}

fn export(s: &mut EngineSession) -> Value {
    let e = s.run_value(&json!({"op": "export"}));
    assert_eq!(e["ok"], true, "{e}");
    e
}

fn snapshot_graph(s: &mut EngineSession) -> Value {
    let e = export(s);
    let g = &e["snapshot"]["sourceGraph"];
    let g = if g.is_null() {
        &e["snapshot"]["graph"]
    } else {
        g
    };
    let mut nodes: Vec<Value> = g["nodes"].as_array().unwrap().clone();
    let mut edges: Vec<Value> = g["edges"].as_array().unwrap().clone();
    nodes.sort_by_key(|n| n["id"].as_str().unwrap().to_string());
    edges.sort_by_key(|n| n["id"].as_str().unwrap().to_string());
    json!({"nodes": nodes, "edges": edges})
}

fn state(v: &Value) -> Value {
    json!({"scope": v["scope"], "scopeKey": v["scopeKey"], "stubs": v["stubs"], "boundary": v["boundary"],
        "boundaryCounts": v["boundaryCounts"], "reparented": v["reparented"], "completeness": v["completeness"],
        "storeRevision": v["storeRevision"]})
}

/// The geometry of a patched drawing is the patch path's own; everything else is read the same.
fn bare(mut v: Value) -> Value {
    match &mut v {
        Value::Object(m) => {
            m.remove("bounds");
            m.remove("length");
            m.remove("bends");
            m.values_mut().for_each(|x| *x = bare(x.take()));
        }
        Value::Array(l) => {
            l.iter_mut().for_each(|x| *x = bare(x.take()));
            // The patch path keeps the earlier order and appends what is new; the lists of ids are read as sets.
            if l.iter().all(Value::is_string) {
                l.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
            }
        }
        _ => {}
    }
    v
}

/// A refreshed session equals a fresh session on the same declared scope at the new store revision: the scope record, the members
/// and edges, the reads of every member, the exported `partial`, and with `fresh_layout` the scene byte for byte.
fn assert_equals_fresh(
    s: &mut EngineSession,
    answer: &Value,
    g1: &Value,
    scope: &Value,
    open_extra: &Value,
    fresh_layout: bool,
    what: &str,
) {
    assert_eq!(answer["ok"], true, "{what}: {answer}");
    let (mut fresh, opened) = open_at(g1, scope, open_extra, NEW);
    assert_eq!(state(answer), state(&opened), "{what}");
    let (mine, theirs) = (snapshot_graph(s), snapshot_graph(&mut fresh));
    assert_eq!(mine, theirs, "{what}: members and edges");
    assert_eq!(
        export(s)["snapshot"]["partial"],
        export(&mut fresh)["snapshot"]["partial"],
        "{what}: partial"
    );
    let norm = |v: Value| if fresh_layout { v } else { bare(v) };
    let members: BTreeSet<String> = theirs["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    for id in &members {
        for request in [
            json!({"op": "neighbourhood", "nodeId": id, "hops": 2}),
            json!({"op": "neighbourhood", "nodeId": id, "hops": 1, "direction": "in"}),
            json!({"op": "details", "nodeId": id}),
            json!({"op": "find", "query": id}),
        ] {
            assert_eq!(
                norm(s.run_value(&request)),
                norm(fresh.run_value(&request)),
                "{what}: {request}"
            );
        }
    }
    for e in theirs["edges"].as_array().unwrap() {
        let r = json!({"op": "details", "edgeId": e["id"]});
        assert_eq!(
            norm(s.run_value(&r)),
            norm(fresh.run_value(&r)),
            "{what}: edge {}",
            e["id"]
        );
    }
    let (a, b) = (
        s.run_value(&json!({"op": "scene"})),
        fresh.run_value(&json!({"op": "scene"})),
    );
    if fresh_layout {
        assert_eq!(a, b, "{what}: scene");
    } else {
        let ids = |v: &Value, k: &str| -> BTreeSet<String> {
            v[k].as_array()
                .map(|l| {
                    l.iter()
                        .filter_map(|i| i["id"].as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default()
        };
        assert_eq!(ids(&a, "nodes"), ids(&b, "nodes"), "{what}");
        assert_eq!(ids(&a, "routes"), ids(&b, "routes"), "{what}");
        assert_eq!(a["openEnds"], b["openEnds"], "{what}: open ends");
    }
}

/// A refresh to revision 8 of a session opened at 7, for `scope` and each change, on both layout rules.
fn check(scope: &Value, changes: &[(&str, Change)]) {
    for (name, change) in changes {
        let g0 = graph();
        let mut g1 = graph();
        change(&mut g1);
        for fresh in [true, false] {
            let what = format!("{scope} / {name} / fresh={fresh}");
            let (mut s, _) = open_at(&g0, scope, &drawn(), OLD);
            let before = export(&mut s)["snapshot"]["revision"].as_u64().unwrap();
            let mut extra = json!({});
            if fresh {
                extra = json!({"layout": "fresh", "options": drawn()["options"]});
            }
            let answer = refresh(&mut s, &g1, extra);
            assert_eq!(answer["refreshed"], true, "{what}: {answer}");
            assert_eq!(answer["previousStoreRevision"], OLD, "{what}");
            assert_equals_fresh(&mut s, &answer, &g1, scope, &drawn(), fresh, &what);
            // One revision when the canonical graph changed; a change of the open ends alone leaves the graph's revision as it is.
            let graph_changed = ["nodes", "edges"].iter().any(|k| {
                answer["diff"][k]
                    .as_object()
                    .is_some_and(|c| c.values().any(|n| n != 0))
            });
            if !fresh && graph_changed {
                assert_eq!(
                    answer["revision"].as_u64().unwrap(),
                    before + 1,
                    "{what}: one revision"
                );
            }
        }
    }
}

// ---- A: what changed in the store ----

#[test]
fn a1_a_refresh_after_changes_inside_the_scope_equals_a_fresh_open() {
    check(&scope_m1(), INSIDE);
    let g0 = graph();
    let mut g1 = graph();
    INSIDE[0].1(&mut g1);
    let (mut s, _) = open_at(&g0, &scope_m1(), &json!({}), OLD);
    let answer = refresh(&mut s, &g1, json!({}));
    assert_eq!(answer["changed"], true, "{answer}");
    assert_eq!(answer["diff"]["nodes"]["changed"], 2, "{answer}");
    assert_eq!(answer["diff"]["edges"]["changed"], 1, "{answer}");
}

#[test]
fn a2_new_and_removed_open_ends_at_the_boundary() {
    check(&scope_m1(), BOUNDARY);
}

#[test]
fn a3_a_change_outside_the_scope_changes_nothing_but_the_store_revision() {
    let g0 = graph();
    let mut g1 = graph();
    node_mut(&mut g1, "s3")["label"] = json!("elsewhere");
    add_edge(&mut g1, "s3f2", "drives", "s3", Some("f2"));
    let (mut s, _) = open_at(&g0, &scope_m1(), &drawn(), OLD);
    let (export_before, scene_before) = (export(&mut s), s.run_value(&json!({"op": "scene"})));
    let answer = refresh(&mut s, &g1, json!({}));
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["refreshed"], true, "{answer}");
    assert_eq!(answer["changed"], false, "{answer}");
    assert_eq!(answer["storeRevision"], NEW);
    let after = export(&mut s);
    assert_eq!(
        after["snapshot"]["revision"],
        export_before["snapshot"]["revision"]
    );
    assert_eq!(
        after["snapshot"]["layoutVersion"],
        export_before["snapshot"]["layoutVersion"]
    );
    assert_eq!(
        after["snapshot"]["graph"],
        export_before["snapshot"]["graph"]
    );
    assert_eq!(s.run_value(&json!({"op": "scene"})), scene_before);
    assert_equals_fresh(
        &mut s,
        &answer,
        &g1,
        &scope_m1(),
        &drawn(),
        false,
        "outside",
    );
    // The session reads at the new revision now.
    assert_eq!(
        s.run_value(&json!({"op": "find", "query": "m1", "storeRevision": NEW}))["ok"],
        true
    );
    assert_eq!(
        s.run_value(&json!({"op": "find", "query": "m1", "storeRevision": OLD}))["error"],
        "stale"
    );
}

#[test]
fn a4_a_labels_scope_follows_the_kinds_of_the_store() {
    check(&scope_labels(), KINDS);
    check(&scope_labels(), &[BOUNDARY[0], BOUNDARY[2], INSIDE[0]]);
    check(
        &json!({"kind": "labels", "kinds": ["module"], "anchors": ["m1"], "hops": 2}),
        KINDS,
    );
}

#[test]
fn a5_a_subtree_scope_follows_the_containment_of_the_store() {
    check(&scope_subtree(), TREE);
    check(&json!({"kind": "subtree", "root": "pkg", "depth": 1}), TREE);
    check(&scope_subtree(), &[BOUNDARY[0], INSIDE[2]]);
}

#[test]
fn a6_a_removed_anchor_is_refused_and_nothing_changes() {
    for scope in [
        scope_m1(),
        scope_subtree(),
        json!({"kind": "labels", "kinds": ["module"], "anchors": ["m1"], "hops": 1}),
    ] {
        let g0 = graph();
        let mut g1 = graph();
        drop_node(
            &mut g1,
            if scope["kind"] == "subtree" {
                "pkg"
            } else {
                "m1"
            },
            true,
        );
        let (mut s, _) = open_at(&g0, &scope, &json!({}), OLD);
        let before = export(&mut s);
        let answer = refresh(&mut s, &g1, json!({}));
        assert_eq!(answer["error"], "unknownAnchor", "{scope}: {answer}");
        assert_eq!(export(&mut s), before, "{scope}: no state change");
    }
}

// ---- B: revisions and blocks ----

#[test]
fn b1_the_store_revision_is_required_and_the_same_revision_is_nothing_to_do() {
    let g0 = graph();
    let (mut s, _) = open_at(&g0, &scope_m1(), &json!({}), OLD);
    let before = export(&mut s);
    let none = s.run_value(&json!({"op": "refreshScope"}));
    assert_eq!(none["ok"], false, "{none}");
    assert_eq!(none["error"], "storeRevision", "{none}");
    let same = s.run_value(&json!({"op": "refreshScope", "storeRevision": OLD}));
    assert_eq!(same["ok"], true, "{same}");
    assert_eq!(same["refreshed"], false, "{same}");
    assert_eq!(same["changed"], false, "{same}");
    assert_eq!(same["storeRevision"], OLD);
    assert_eq!(export(&mut s), before);
}

#[test]
fn b2_blocks_of_another_revision_are_stale() {
    let (g0, mut g1) = (graph(), graph());
    INSIDE[1].1(&mut g1);
    let (mut s, _) = open_at(&g0, &scope_m1(), &json!({}), OLD);
    let before = export(&mut s);
    // Blocks read at 7 for a request for 8.
    let request = json!({"op": "refreshScope", "storeRevision": NEW});
    let answer = serve(&mut s, request.clone(), &g0, OLD);
    assert_eq!(answer["error"], "stale", "{answer}");
    assert_eq!(answer["storeRevision"], OLD);
    // Blocks of two revisions: the last block is stamped 7.
    let mixed = serve_with(&mut s, request, &g1, NEW, &|blocks| {
        if blocks.len() > 1 {
            blocks.last_mut().unwrap()["revision"] = json!(OLD);
        }
    });
    assert_eq!(mixed["error"], "stale", "{mixed}");
    assert_eq!(export(&mut s), before);
}

#[test]
fn b3_a_torn_block_is_refused_and_the_old_state_stays() {
    let (g0, mut g1) = (graph(), graph());
    INSIDE[3].1(&mut g1);
    let tears: Vec<(&str, fn(&mut Vec<Value>))> = vec![
        ("not complete", |b| b[0]["complete"] = json!(false)),
        ("a count that does not match", |b| {
            b[0]["counts"]["m1"]["out"] = json!(99)
        }),
        ("an edge dropped from the block", |b| {
            b[0]["edges"].as_array_mut().unwrap().pop();
        }),
    ];
    for (name, tamper) in tears {
        let (mut s, _) = open_at(&g0, &scope_m1(), &json!({}), OLD);
        let before = export(&mut s);
        let answer = serve_with(
            &mut s,
            json!({"op": "refreshScope", "storeRevision": NEW}),
            &g1,
            NEW,
            &tamper,
        );
        assert_eq!(answer["error"], "blockMismatch", "{name}: {answer}");
        assert_eq!(export(&mut s), before, "{name}");
        // The session is intact: a good refresh still works.
        let ok = refresh(&mut s, &g1, json!({}));
        assert_eq!(ok["ok"], true, "{name}: {ok}");
    }
}

// ---- C: limits and expectations ----

#[test]
fn c1_a_refresh_over_the_budget_is_refused() {
    let (g0, mut g1) = (graph(), graph());
    add_edge(&mut g1, "m1s3", "drives", "m1", Some("s3"));
    add_edge(&mut g1, "m1h1", "reads", "m1", Some("h1"));
    let probe = open_at(
        &g0,
        &scope_m1(),
        &json!({"budget": {"nodes": 1_000_000}}),
        OLD,
    )
    .1;
    let members = probe["scopeSize"]["nodes"].as_u64().unwrap();
    let (mut s, _) = open_at(
        &g0,
        &scope_m1(),
        &json!({"budget": {"nodes": members}}),
        OLD,
    );
    let before = export(&mut s);
    let answer = refresh(&mut s, &g1, json!({}));
    assert_eq!(answer["error"], "budget", "{answer}");
    assert_eq!(export(&mut s), before);
    // A change that fits is applied and the budget stays.
    let mut small = graph();
    drop_node(&mut small, "s1", true);
    let ok = refresh(&mut s, &small, json!({}));
    assert_eq!(ok["ok"], true, "{ok}");
    assert_eq!(ok["budget"], json!({"nodes": members}));
}

#[test]
fn c2_a_demand_over_max_demand_loads_nothing() {
    let (g0, mut g1) = (graph(), graph());
    INSIDE[0].1(&mut g1);
    let (mut s, _) = open_at(&g0, &scope_m1(), &json!({}), OLD);
    let before = export(&mut s);
    // Round one demands the anchor; the round after it demands its neighbours, which are over the limit of 1.
    let answer = serve(
        &mut s,
        json!({"op": "refreshScope", "storeRevision": NEW, "maxDemand": 1}),
        &g1,
        NEW,
    );
    assert_eq!(answer["error"], "demandTooLarge", "{answer}");
    assert!(answer["demandSize"].as_u64().unwrap() > 1);
    assert_eq!(export(&mut s), before);
}

#[test]
fn c3_expected_revisions_are_checked() {
    let (g0, mut g1) = (graph(), graph());
    INSIDE[0].1(&mut g1);
    for key in ["expectedRevision", "expectedLayoutVersion"] {
        let (mut s, _) = open_at(&g0, &scope_m1(), &json!({}), OLD);
        let before = export(&mut s);
        let answer = refresh(&mut s, &g1, json!({key: 99}));
        assert_eq!(answer["ok"], false, "{key}: {answer}");
        assert!(
            answer["error"]
                .as_str()
                .unwrap()
                .contains("Stale edit revision"),
            "{answer}"
        );
        assert_eq!(export(&mut s), before);
    }
}

// ---- D: the state of the session ----

#[test]
fn d1_a_pending_layout_stays_pending_and_a_fresh_refresh_replaces_it() {
    let (g0, mut g1) = (graph(), graph());
    INSIDE[0].1(&mut g1);
    BOUNDARY[0].1(&mut g1);
    // The patch path with a deferred layout: members and reads equal a fresh session's; the drawing is laid out once.
    let (mut s, _) = open_at(&g0, &scope_m1(), &json!({"layout": "defer"}), OLD);
    assert!(s.layout_pending());
    let answer = refresh(&mut s, &g1, json!({}));
    // Still pending, and no scene in the answer, before any read forces the layout.
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["layoutPending"], true, "{answer}");
    assert!(answer.get("scene").is_none(), "{answer}");
    assert!(s.layout_pending());
    assert_equals_fresh(
        &mut s,
        &answer,
        &g1,
        &scope_m1(),
        &json!({}),
        false,
        "pending, patch",
    );
    // A fresh layout replaces the pending one with a laid out import: the scene is the fresh session's.
    let defer = json!({"layout": "defer", "options": drawn()["options"]});
    let (mut s, _) = open_at(&g0, &scope_m1(), &defer, OLD);
    let answer = refresh(
        &mut s,
        &g1,
        json!({"layout": "fresh", "options": drawn()["options"]}),
    );
    assert_equals_fresh(
        &mut s,
        &answer,
        &g1,
        &scope_m1(),
        &drawn(),
        true,
        "pending, fresh",
    );
}

#[test]
fn d2_a_session_that_is_not_on_a_scope_and_the_stateless_operation_refuse() {
    let mut plain = EngineSession::default();
    assert_eq!(
        plain.run_value(&json!({"op": "import", "graph": {"nodes": [node("a", "k", None)], "edges": []}, "limit": 100}))["ok"],
        true
    );
    let answer = plain.run_value(&json!({"op": "refreshScope", "storeRevision": NEW}));
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(
        answer["error"].as_str().unwrap().contains("refreshScope"),
        "{answer}"
    );
    let stateless = call(json!({"op": "refreshScope", "storeRevision": NEW}));
    assert_eq!(stateless["ok"], false, "{stateless}");
    assert_eq!(stateless["error"], "session", "{stateless}");
}

// ---- E: records, expansions and the change log ----

#[test]
fn e1_a_session_loaded_from_an_export_refreshes_like_the_original() {
    let (g0, mut g1) = (graph(), graph());
    INSIDE[0].1(&mut g1);
    BOUNDARY[0].1(&mut g1);
    let (mut s, _) = open_at(&g0, &scope_m1(), &json!({}), OLD);
    let snapshot = export(&mut s)["snapshot"].clone();
    let mut replica = EngineSession::default();
    assert_eq!(
        replica.run_value(&json!({"op": "load", "snapshot": snapshot, "scene": false}))["ok"],
        true
    );
    let a = refresh(&mut s, &g1, json!({"scene": false}));
    let b = refresh(&mut replica, &g1, json!({"scene": false}));
    assert_eq!(a, b);
    assert_equals_fresh(
        &mut replica,
        &b,
        &g1,
        &scope_m1(),
        &json!({}),
        false,
        "replica",
    );
    // The refreshed export loads again and refreshes again (to a revision 9).
    let snapshot = export(&mut replica)["snapshot"].clone();
    assert_eq!(snapshot["partial"]["storeRevision"], NEW);
    let mut again = EngineSession::default();
    assert_eq!(
        again.run_value(&json!({"op": "load", "snapshot": snapshot, "scene": false}))["ok"],
        true
    );
    let mut g2 = g1.clone();
    drop_edge(&mut g2, "m1m2a");
    let r = serve(
        &mut again,
        json!({"op": "refreshScope", "storeRevision": 9, "scene": false}),
        &g2,
        9,
    );
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["previousStoreRevision"], NEW, "{r}");
    assert_eq!(r["storeRevision"], 9, "{r}");
}

#[test]
fn e2_expansions_and_evictions_are_forgotten_the_declared_scope_is_refreshed() {
    let (g0, mut g1) = (graph(), graph());
    INSIDE[0].1(&mut g1);
    BOUNDARY[1].1(&mut g1);
    let (mut s, _) = open_at(&g0, &scope_m1(), &json!({}), OLD);
    let grown = serve(
        &mut s,
        json!({"op": "expandScope", "moreHops": 2, "storeRevision": OLD}),
        &g0,
        OLD,
    );
    assert_eq!(grown["ok"], true, "{grown}");
    let before_members = snapshot_graph(&mut s)["nodes"].as_array().unwrap().len();
    let evicted = s.run_value(&json!({"op": "evictScope", "drop": ["h1"]}));
    assert_eq!(evicted["ok"], true, "{evicted}");
    let answer = refresh(&mut s, &g1, json!({"layout": "fresh"}));
    assert_equals_fresh(
        &mut s,
        &answer,
        &g1,
        &scope_m1(),
        &json!({}),
        true,
        "expanded",
    );
    let partial = &export(&mut s)["snapshot"]["partial"];
    assert!(
        partial.get("expansions").is_none() && partial.get("evictions").is_none(),
        "{partial}"
    );
    let released = answer["released"].as_array().unwrap();
    assert!(
        !released.is_empty() && released.len() < before_members,
        "{answer}"
    );
    // The next expansion works at the new revision; blocks of 7 are stale.
    let stale = serve(
        &mut s,
        json!({"op": "expandScope", "moreHops": 1}),
        &g0,
        OLD,
    );
    assert_eq!(stale["error"], "stale", "{stale}");
    let again = serve(
        &mut s,
        json!({"op": "expandScope", "moreHops": 1}),
        &g1,
        NEW,
    );
    assert_eq!(again["ok"], true, "{again}");
}

#[test]
fn e3_the_change_log_is_cleared_by_a_change_and_left_alone_by_none() {
    let (g0, mut g1) = (graph(), graph());
    INSIDE[1].1(&mut g1);
    for fresh in [false, true] {
        let (mut s, _) = open_at(&g0, &scope_m1(), &json!({}), OLD);
        let since = s.run_value(&json!({"op": "changesSince", "sequence": 0}))["sequence"]
            .as_u64()
            .unwrap();
        let mut extra = json!({});
        if fresh {
            extra["layout"] = json!("fresh");
        }
        assert_eq!(refresh(&mut s, &g1, extra)["changed"], true);
        let after = s.run_value(&json!({"op": "changesSince", "sequence": since}));
        assert_eq!(after["resync"], true, "fresh {fresh}: {after}");
        // A refresh that changes nothing in the scope moves the store revision of the record, so a replica resyncs too; the
        // same revision again is nothing to do and leaves the log alone.
        let head = s.run_value(&json!({"op": "changesSince", "sequence": 0}))["sequence"]
            .as_u64()
            .unwrap();
        let mut outside = g1.clone();
        node_mut(&mut outside, "s3")["label"] = json!("elsewhere");
        let r = serve(
            &mut s,
            json!({"op": "refreshScope", "storeRevision": 9}),
            &outside,
            9,
        );
        assert_eq!(r["changed"], false, "{r}");
        let r = s.run_value(&json!({"op": "changesSince", "sequence": head}));
        assert_eq!(r["resync"], true, "{r}");
        let head = s.run_value(&json!({"op": "changesSince", "sequence": 0}))["sequence"]
            .as_u64()
            .unwrap();
        let same = s.run_value(&json!({"op": "refreshScope", "storeRevision": 9}));
        assert_eq!(same["refreshed"], false, "{same}");
        let r = s.run_value(&json!({"op": "changesSince", "sequence": head}));
        assert!(r.get("resync").is_none(), "{r}");
    }
}

// ---- F: the awkward edges ----

#[test]
fn f_cycles_self_loops_parallel_unresolved_and_target_less_edges() {
    // BOUNDARY holds the cases one by one (a cycle, a self-loop, parallel edges, edges that become unresolved or resolved, a
    // target-less edge that gets a target). Here the same changes at once, for each kind of scope.
    let g0 = graph();
    let mut all = graph();
    for (name, change) in BOUNDARY {
        if !name.contains("far end of a cut edge") {
            change(&mut all);
        }
    }
    let scopes = [
        scope_m1(),
        scope_labels(),
        scope_subtree(),
        json!({"kind": "neighbourhood", "anchors": ["s1", "m3"], "hops": 2, "direction": "out"}),
    ];
    for scope in scopes {
        let (mut s, _) = open_at(&g0, &scope, &drawn(), OLD);
        let fresh = json!({"layout": "fresh", "options": drawn()["options"]});
        let answer = refresh(&mut s, &all, fresh);
        assert_equals_fresh(
            &mut s,
            &answer,
            &all,
            &scope,
            &drawn(),
            true,
            &format!("{scope}"),
        );
        // An unresolved edge is never an edge of the session.
        let held = snapshot_graph(&mut s);
        for b in answer["boundary"].as_array().unwrap() {
            if b["end"] == "unresolved" || b["end"] == "noTarget" {
                assert!(
                    held["edges"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|e| e["id"] != b["edge"]),
                    "{b}"
                );
            }
        }
    }
}

// ---- G and H: the bounds of openScope, layout "defer", the patch-path scene, the import fallback ----

/// The store at 8: `graph()` with `n` more neighbours of m1.
fn crowded(n: usize) -> Value {
    let mut g = graph();
    for i in 0..n {
        nodes(&mut g).push(node(&format!("x{i}"), "signal", None));
        add_edge(
            &mut g,
            &format!("mx{i}"),
            "drives",
            "m1",
            Some(&format!("x{i}")),
        );
    }
    g
}

#[test]
fn g1_a_refresh_over_the_view_limit_is_refused_from_the_level_that_shows_it() {
    let (mut s, _) = open_at(&graph(), &scope_m1(), &json!({}), OLD);
    let before = export(&mut s);
    let answer = refresh(&mut s, &crowded(10_050), json!({}));
    assert_eq!(answer["ok"], false, "{}", &answer.to_string()[..300]);
    assert_eq!(answer["error"], "viewLimit");
    assert_eq!(answer["limit"], 10_000);
    assert_eq!(answer["atLeast"], true);
    assert!(answer["wanted"].as_u64().unwrap() > 10_000, "{answer}");
    assert_eq!(export(&mut s), before);
    // The session still reads at the old revision.
    assert_eq!(
        s.run_value(&json!({"op": "find", "query": "m1", "storeRevision": OLD}))["ok"],
        true
    );
}

#[test]
fn g2_a_refresh_over_the_nodes_of_the_budget_is_refused_before_the_next_level() {
    let probe = open_at(
        &graph(),
        &scope_m1(),
        &json!({"budget": {"nodes": 1_000_000}}),
        OLD,
    )
    .1;
    let members = probe["scopeSize"]["nodes"].as_u64().unwrap();
    let (mut s, _) = open_at(
        &graph(),
        &scope_m1(),
        &json!({"budget": {"nodes": members}}),
        OLD,
    );
    let before = export(&mut s);
    let answer = refresh(&mut s, &crowded(5), json!({}));
    assert_eq!(answer["error"], "budget", "{answer}");
    // The early refusal says it is a lower bound; the sizes of the whole scope would not.
    assert_eq!(answer["atLeast"], true, "{answer}");
    assert_eq!(answer["budget"]["nodes"], members);
    assert_eq!(export(&mut s), before);
}

#[test]
fn h1_layout_defer_is_the_patch_path_with_the_layout_left_pending() {
    let mut g1 = graph();
    INSIDE[0].1(&mut g1);
    BOUNDARY[0].1(&mut g1);
    let (mut s, _) = open_at(&graph(), &scope_m1(), &drawn(), OLD);
    let answer = refresh(&mut s, &g1, json!({"layout": "defer"}));
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["layoutPending"], true, "{answer}");
    assert!(answer.get("scene").is_none(), "{answer}");
    assert_eq!(answer["changed"], true);
    assert!(s.layout_pending());
    // Reads that need the drawing lay it out; members and every read equal the fresh session's.
    assert_equals_fresh(&mut s, &answer, &g1, &scope_m1(), &drawn(), false, "defer");
    assert!(!s.layout_pending());
    // An invalid layout is refused and changes nothing.
    let (mut s, _) = open_at(&graph(), &scope_m1(), &drawn(), OLD);
    let before = export(&mut s);
    let refused = refresh(&mut s, &g1, json!({"layout": "later"}));
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("layout must be"),
        "{refused}"
    );
    assert_eq!(export(&mut s), before);
}

#[test]
fn h1_the_session_mode_on_demand_defers_a_refresh_as_it_defers_a_patch() {
    let mut g1 = graph();
    INSIDE[0].1(&mut g1);
    let (mut s, _) = open_at(&graph(), &scope_m1(), &drawn(), OLD);
    let mode = s.run_value(&json!({"op": "layoutMode", "mode": "onDemand"}));
    assert_eq!(mode["ok"], true, "{mode}");
    let answer = refresh(&mut s, &g1, json!({}));
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["layoutPending"], true, "{answer}");
    assert!(answer.get("scene").is_none(), "{answer}");
    assert_equals_fresh(
        &mut s,
        &answer,
        &g1,
        &scope_m1(),
        &drawn(),
        false,
        "onDemand",
    );
}

/// The scene of a session is valid in itself: the geometry validator finds nothing, no route runs through a box, every edge
/// between members has a route, which starts on the border of its source and ends on the border of its target (direction kept).
fn assert_valid_scene(s: &mut EngineSession, what: &str) {
    let snapshot: arqlet_model::Snapshot =
        serde_json::from_value(export(s)["snapshot"].clone()).unwrap();
    let issues =
        arqlet_scene::validate_geometry(&snapshot.graph, &snapshot.boxes, Default::default());
    assert!(issues.is_empty(), "{what}: {issues:?}");
    assert_eq!(
        arqlet_layout::published_metrics(&snapshot)
            .expect("metrics")
            .line_node_hits,
        0,
        "{what}: line-node hits"
    );
    let scene = s.run_value(&json!({"op": "scene"}));
    let scene = &scene["scene"];
    let bounds = |id: &str| -> [f64; 4] {
        let n = scene["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .unwrap_or_else(|| panic!("{what}: no node {id}"));
        let b = &n["bounds"];
        [
            b["x"].as_f64().unwrap(),
            b["y"].as_f64().unwrap(),
            b["width"].as_f64().unwrap(),
            b["height"].as_f64().unwrap(),
        ]
    };
    let on_box = |b: [f64; 4], p: (f64, f64)| {
        let near = |a: f64, c: f64| (a - c).abs() < 1e-3;
        let ix = p.0 >= b[0] - 1e-3 && p.0 <= b[0] + b[2] + 1e-3;
        let iy = p.1 >= b[1] - 1e-3 && p.1 <= b[1] + b[3] + 1e-3;
        ((near(p.0, b[0]) || near(p.0, b[0] + b[2])) && iy)
            || ((near(p.1, b[1]) || near(p.1, b[1] + b[3])) && ix)
    };
    let held = snapshot_graph(s);
    let routes = scene["routes"].as_array().unwrap();
    for e in held["edges"].as_array().unwrap() {
        let id = e["id"].as_str().unwrap();
        let route = routes
            .iter()
            .find(|r| r["id"] == id)
            .unwrap_or_else(|| panic!("{what}: edge {id} has no route"));
        let points = route["points"].as_array().unwrap();
        let at = |p: &Value| (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap());
        assert!(points.len() >= 2, "{what}: route {id}");
        assert!(
            on_box(bounds(e["source"].as_str().unwrap()), at(&points[0])),
            "{what}: route {id} does not start on its source"
        );
        assert!(
            on_box(
                bounds(e["target"].as_str().unwrap()),
                at(points.last().unwrap())
            ),
            "{what}: route {id} does not end on its target"
        );
    }
}

#[test]
fn h2_the_scene_of_the_patch_path_is_valid_on_its_own() {
    for scope in [scope_m1(), scope_labels(), scope_subtree()] {
        let (mut before, _) = open_at(&graph(), &scope, &drawn(), OLD);
        assert_valid_scene(&mut before, "a freshly opened session");
        for (name, change) in INSIDE.iter().chain(BOUNDARY) {
            let mut g1 = graph();
            change(&mut g1);
            let (mut s, _) = open_at(&graph(), &scope, &drawn(), OLD);
            let answer = refresh(&mut s, &g1, json!({}));
            assert_eq!(answer["ok"], true, "{name}: {answer}");
            assert_valid_scene(&mut s, &format!("{scope} / {name}"));
        }
    }
}

#[test]
fn h3_a_difference_the_patch_cannot_say_is_applied_by_the_import() {
    let mut g1 = graph();
    INSIDE[0].1(&mut g1);
    BOUNDARY[0].1(&mut g1);
    let (mut s, _) = open_at(&graph(), &scope_m1(), &drawn(), OLD);
    // A replica that holds a port: the members of the store have none, and a patch carries none.
    let mut snapshot = export(&mut s)["snapshot"].clone();
    for key in ["graph", "sourceGraph"] {
        if snapshot[key].is_object() {
            snapshot[key]["ports"] =
                json!([{"id": "p1", "nodeId": "m1", "side": "left", "offset": 10}]);
        }
    }
    let mut replica = EngineSession::default();
    let loaded = replica.run_value(&json!({"op": "load", "snapshot": snapshot, "scene": false}));
    assert_eq!(loaded["ok"], true, "{loaded}");
    let answer = refresh(&mut replica, &g1, json!({"options": drawn()["options"]}));
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["changed"], true);
    assert_eq!(answer["diff"]["nodes"]["changed"], 2, "{answer}");
    // As the fresh session: the scene too (the import is a laid out one), the log is cleared.
    assert_equals_fresh(
        &mut replica,
        &answer,
        &g1,
        &scope_m1(),
        &drawn(),
        true,
        "import fallback",
    );
    assert_eq!(
        replica.run_value(&json!({"op": "changesSince", "sequence": 0}))["resync"],
        true
    );
    let held = export(&mut replica);
    assert!(
        held["snapshot"]["graph"]["ports"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "the replica's port went with the import"
    );
}

#[test]
fn h4_a_fresh_import_that_is_refused_midway_leaves_the_session_as_it_was() {
    let mut g1 = graph();
    INSIDE[0].1(&mut g1);
    let (mut s, _) = open_at(&graph(), &scope_m1(), &drawn(), OLD);
    let before = export(&mut s);
    let answer = refresh(
        &mut s,
        &g1,
        json!({"layout": "fresh", "options": "sideways"}),
    );
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(
        export(&mut s),
        before,
        "scope record, graph and drawing as before"
    );
    assert_eq!(
        s.run_value(&json!({"op": "find", "query": "m1", "storeRevision": OLD}))["ok"],
        true
    );
    // And the next, valid refresh works.
    let ok = refresh(
        &mut s,
        &g1,
        json!({"layout": "fresh", "options": drawn()["options"]}),
    );
    assert_eq!(ok["ok"], true, "{ok}");
}

#[test]
fn h5_released_lists_every_member_that_went() {
    // Without any expansion or eviction: a member the store removed.
    let mut g1 = graph();
    drop_node(&mut g1, "s1", true);
    let (mut s, _) = open_at(&graph(), &scope_m1(), &json!({}), OLD);
    let answer = refresh(&mut s, &g1, json!({}));
    assert_eq!(answer["released"], json!(["s1"]), "{answer}");
    // Nothing went: the key is absent.
    let mut g2 = graph();
    INSIDE[0].1(&mut g2);
    let (mut s, _) = open_at(&graph(), &scope_m1(), &json!({}), OLD);
    let answer = refresh(&mut s, &g2, json!({}));
    assert!(answer.get("released").is_none(), "{answer}");
}
