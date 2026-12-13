//! The expansion of a scope session (#448, step 4, provisional): `expandScope`. After an expansion the session answers as one
//! opened directly on the larger scope; a block of another store revision is refused with the session unchanged.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::BTreeSet;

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

/// A chain a-b-c-d-e-f with a cycle, a self-loop and parallel edges across the border between b and c, a container `pkg` that
/// holds a and b, an edge to an id the store lacks and an edge without a target.
fn graph() -> Value {
    json!({
        "nodes": [node("pkg", None), node("a", Some("pkg")), node("b", Some("pkg")), node("c", None), node("d", None),
                  node("e", None), node("f", None)],
        "edges": [
            edge("ab", "calls", "a", Some("b")), edge("ba", "calls", "b", Some("a")), edge("bb", "calls", "b", Some("b")),
            edge("bc1", "calls", "b", Some("c")), edge("bc2", "owns", "b", Some("c")), edge("cb", "calls", "c", Some("b")),
            edge("cc", "calls", "c", Some("c")), edge("cd", "calls", "c", Some("d")), edge("de", "calls", "d", Some("e")),
            edge("ed", "calls", "e", Some("d")), edge("ef", "calls", "e", Some("f")),
            edge("ghost", "calls", "d", Some("nowhere")), edge("open", "calls", "e", None),
        ]
    })
}

fn scope(anchors: &[&str], hops: u64) -> Value {
    json!({"kind": "neighbourhood", "anchors": anchors, "hops": hops})
}

/// Answers the demands of a request from the reference adapter, as a host would from a store, up to 20 rounds.
fn serve(session: &mut EngineSession, request: Value, graph: &Value, revision: u64) -> Value {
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
            json!({"op": "referenceBlocks", "graph": graph, "revision": revision,
            "demands": answer["demand"]["blocks"]}),
        );
        blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
    }
    panic!("the demand never ended");
}

fn open(graph: &Value, scope: &Value, extra: Value) -> (EngineSession, Value) {
    let mut session = EngineSession::default();
    let mut request = json!({"op": "openScope", "open": true, "scope": scope, "revision": 7});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    let answer = serve(&mut session, request, graph, 7);
    assert_eq!(answer["ok"], true, "{answer}");
    (session, answer)
}

fn expand(s: &mut EngineSession, g: &Value, request: Value) -> Value {
    let mut r = json!({"op": "expandScope"});
    for (k, v) in request.as_object().unwrap() {
        r[k] = v.clone();
    }
    serve(s, r, g, 7)
}

fn ids(v: &Value) -> BTreeSet<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect()
}

/// What the scope says of itself, minus the declared scope (which an expansion keeps) and the rounds.
fn state(v: &Value) -> Value {
    json!({"stubs": v["stubs"], "boundary": v["boundary"], "boundaryCounts": v["boundaryCounts"],
        "reparented": v["reparented"], "completeness": v["completeness"], "storeRevision": v["storeRevision"]})
}

fn snapshot_graph(s: &mut EngineSession) -> Value {
    let e = s.run_value(&json!({"op": "export"}));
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

/// Every read of a member of the larger scope, as a pair of sessions answers it.
fn same_reads(
    a: &mut EngineSession,
    b: &mut EngineSession,
    members: &BTreeSet<String>,
    positions: bool,
    what: &str,
) {
    // Through the patch path the drawing is the patch path's, so positions may differ; everything else is the same.
    fn bare(mut v: Value) -> Value {
        match &mut v {
            Value::Object(m) => {
                m.remove("bounds");
                m.remove("length");
                m.values_mut().for_each(|x| *x = bare(x.take()));
            }
            Value::Array(l) => l.iter_mut().for_each(|x| *x = bare(x.take())),
            _ => {}
        }
        v
    }
    let norm = |v: Value| if positions { v } else { bare(v) };
    for id in members {
        for request in [
            json!({"op": "neighbourhood", "nodeId": id, "hops": 2}),
            json!({"op": "neighbourhood", "nodeId": id, "hops": 1, "direction": "in"}),
            json!({"op": "details", "nodeId": id}),
            json!({"op": "find", "query": id}),
        ] {
            assert_eq!(
                norm(a.run_value(&request)),
                norm(b.run_value(&request)),
                "{request} {what}"
            );
        }
    }
    for id in ["ab", "bc1", "cc", "de"] {
        let r = json!({"op": "details", "edgeId": id});
        assert_eq!(
            norm(a.run_value(&r)),
            norm(b.run_value(&r)),
            "edge {id} {what}"
        );
    }
}

/// Opening scope S and expanding it to T gives what opening T at once gives: members, edges, stubs, boundary, counts,
/// completeness, reparenting, and every read. With `layout: "fresh"` the scene is the same too; through the patch path the
/// scene is the patch path's (the same nodes and routes, laid out by its own rules).
#[test]
fn expanding_equals_opening_the_larger_scope() {
    let g = graph();
    let cases: Vec<(Value, Value, Value, Value)> = vec![
        // (opened, expansion, scope opened at once)
        (
            scope(&["a"], 1),
            json!({}),
            scope(&["a"], 2),
            json!("frontier"),
        ),
        (
            scope(&["a"], 1),
            json!({"moreHops": 1}),
            scope(&["a"], 2),
            json!("more"),
        ),
        (
            scope(&["a"], 1),
            json!({"moreHops": 3}),
            scope(&["a"], 4),
            json!("more"),
        ),
        (
            scope(&["a"], 2),
            json!({"at": ["d"], "hops": 1}),
            scope(&["a", "d"], 1),
            json!("at"),
        ),
        (
            scope(&["a"], 1),
            json!({"at": ["c"], "hops": 1}),
            scope(&["a", "c"], 1),
            json!("at"),
        ),
        // A container that is a stub (the ancestor of b) becomes a member and b gets its parent back.
        (
            scope(&["c"], 1),
            json!({"at": ["pkg"]}),
            scope(&["c", "pkg"], 1),
            json!("at"),
        ),
    ]
    .into_iter()
    .map(|(a, b, c, d)| (a, b, c, d))
    .collect();
    for (opened, expansion, larger, _) in cases {
        for fresh in [true, false] {
            let what = format!("{opened} + {expansion} fresh={fresh}");
            let (mut s, first) = open(&g, &opened, json!({}));
            let mut request = expansion.clone();
            if fresh {
                request["layout"] = json!("fresh");
            }
            let answer = expand(&mut s, &g, request);
            assert_eq!(answer["ok"], true, "{what}: {answer}");
            let (mut direct, d) = open(&g, &larger, json!({}));
            assert_eq!(state(&answer), state(&d), "{what}");
            // The declared scope and its key do not move.
            assert_eq!(answer["scope"], opened);
            assert_eq!(answer["scopeKey"], first["scopeKey"]);
            assert_eq!(
                snapshot_graph(&mut s),
                snapshot_graph(&mut direct),
                "{what}"
            );
            let members = ids(&snapshot_graph(&mut direct)["nodes"]);
            same_reads(&mut s, &mut direct, &members, fresh, &what);
            let (se, de) = (
                s.run_value(&json!({"op": "scene"})),
                direct.run_value(&json!({"op": "scene"})),
            );
            if fresh {
                assert_eq!(se, de, "{what}");
            } else {
                let ids_of = |v: &Value, k: &str| -> BTreeSet<String> {
                    v[k].as_array()
                        .map(|l| {
                            l.iter()
                                .filter_map(|i| i["id"].as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_default()
                };
                assert_eq!(ids_of(&se, "nodes"), ids_of(&de, "nodes"), "{what}");
                assert_eq!(ids_of(&se, "routes"), ids_of(&de, "routes"), "{what}");
                assert!(
                    se["conflicts"].as_array().is_none_or(Vec::is_empty),
                    "{what}: {}",
                    se["conflicts"]
                );
            }
            // The revision of the session moved by one change (the patch) or by an import.
            assert_eq!(answer["expanded"], true);
        }
    }
}

/// The demand names only the nodes that are not members yet.
#[test]
fn the_demand_names_only_what_is_new() {
    let g = graph();
    let (mut s, _) = open(&g, &scope(&["a"], 1), json!({}));
    let first = s.run_value(&json!({"op": "expandScope"}));
    assert_eq!(first["error"], "demand", "{first}");
    // The frontier of a-b are the stubs pkg (an ancestor, no boundary edge) and c.
    assert_eq!(first["demand"]["blocks"][0]["ids"], json!(["c"]));
    assert_eq!(first["demand"]["round"], 1);
    // The session is unchanged by a demand.
    let before = s.run_value(&json!({"op": "export"}));
    let _ = s.run_value(&json!({"op": "expandScope", "at": ["e"], "hops": 0}));
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
    let too_big = s.run_value(&json!({"op": "expandScope", "maxDemand": 0}));
    assert_eq!(too_big["error"], "demandTooLarge");
    // An id the store lacks.
    let unknown = expand(&mut s, &g, json!({"at": ["zzz"]}));
    assert_eq!(unknown["error"], "unknownAnchor", "{unknown}");
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
}

/// Blocks of another store revision are refused, whatever the request says, and the session stays as it was.
#[test]
fn mixed_revisions_are_refused_and_change_nothing() {
    let g = graph();
    let (mut s, _) = open(&g, &scope(&["a"], 1), json!({}));
    let before = s.run_value(&json!({"op": "export"}));
    let demand = s.run_value(&json!({"op": "expandScope"}));
    let block = |rev: u64| {
        call(json!({"op": "referenceBlocks", "graph": g, "revision": rev, "demands": demand["demand"]["blocks"]}))
            ["blocks"]
            .clone()
    };
    // A newer store revision.
    let stale = s.run_value(&json!({"op": "expandScope", "blocks": block(8), "round": 1}));
    assert_eq!(stale["ok"], false);
    assert_eq!(stale["error"], "stale", "{stale}");
    assert_eq!(stale["storeRevision"], 7);
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
    // Blocks of two revisions in one request.
    let mut mixed = block(7).as_array().unwrap().clone();
    mixed.extend(block(8).as_array().unwrap().iter().cloned());
    let torn = s.run_value(&json!({"op": "expandScope", "blocks": mixed, "round": 1}));
    assert_eq!(torn["error"], "stale", "{torn}");
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
    // A request for another store revision.
    let r = s.run_value(
        &json!({"op": "expandScope", "blocks": block(7), "round": 1, "storeRevision": 9}),
    );
    assert_eq!(r["error"], "stale", "{r}");
    let r =
        s.run_value(&json!({"op": "expandScope", "blocks": block(7), "round": 1, "revision": 9}));
    assert_eq!(r["error"], "stale", "{r}");
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
    // A block that drops an edge the session holds at its member (the store changed under one revision) is torn, not newer.
    let mut dropped = block(7);
    let c = dropped[0]["edges"].as_array_mut().unwrap();
    c.retain(|e| e["id"] != "bc1");
    dropped[0]["counts"]["c"]["in"] = json!(c.iter().filter(|e| e["target"] == "c").count());
    let r = s.run_value(&json!({"op": "expandScope", "blocks": dropped, "round": 1}));
    assert_eq!(r["error"], "blockMismatch", "{r}");
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
    // And the right blocks still work afterwards.
    let ok = s.run_value(&json!({"op": "expandScope", "blocks": block(7), "round": 1}));
    assert_eq!(ok["ok"], true, "{ok}");
}

/// The text path and the value path give the same answers and the same session.
#[test]
fn the_text_path_and_the_value_path_agree() {
    let g = graph();
    let go = |text: bool| {
        let (mut s, _) = open(&g, &scope(&["a"], 1), json!({}));
        let mut blocks = Vec::new();
        let mut last = Value::Null;
        for round in 0..20 {
            let r = json!({"op": "expandScope", "moreHops": 2, "blocks": blocks, "round": round});
            last = if text {
                serde_json::from_str(&s.run(&r.to_string())).unwrap()
            } else {
                s.run_value(&r)
            };
            if last["error"] != "demand" {
                break;
            }
            let loaded = call(json!({"op": "referenceBlocks", "graph": g, "revision": 7,
                "demands": last["demand"]["blocks"]}));
            blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
        }
        (last, s.run_value(&json!({"op": "export"})))
    };
    let (a, ea) = go(true);
    let (b, eb) = go(false);
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(a, b);
    assert_eq!(ea, eb);
}

/// Cycles, self-loops and parallel edges across the old cut are ordinary edges after the expansion, and an expansion
/// that changes nothing leaves the revision alone.
#[test]
fn edges_across_the_old_cut_become_interior() {
    let g = graph();
    let (mut s, opened) = open(&g, &scope(&["a"], 1), json!({}));
    let cut: BTreeSet<String> = opened["boundary"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["edge"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(cut, ["bc1", "bc2", "cb"].map(String::from).into());
    let answer = expand(&mut s, &g, json!({}));
    assert_eq!(answer["added"], json!({"nodes": 1, "edges": 4}), "{answer}");
    let inner = ids(&snapshot_graph(&mut s)["edges"]);
    for e in ["bc1", "bc2", "cb", "cc"] {
        assert!(inner.contains(e), "{e} is interior now");
    }
    assert!(!inner.contains("cd"), "cd leads to the stub d");
    let boundary: BTreeSet<String> = answer["boundary"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["edge"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(boundary, ["cd".to_string()].into());
    assert_eq!(answer["boundary"][0]["end"], "stub");
    assert_eq!(answer["boundary"][0]["direction"], "out");
    let revision = answer["revision"].clone();
    // Expanding at a member with no hops reaches nothing new.
    let nothing = s.run_value(&json!({"op": "expandScope", "at": ["a"], "hops": 0}));
    assert_eq!(nothing["ok"], true);
    assert_eq!(nothing["expanded"], false);
    assert_eq!(nothing["revision"], revision);
}

/// `completeness` follows the expansion, the open ends of the scene follow the new boundary, and the writes stay refused.
#[test]
fn completeness_open_ends_and_writes_follow_the_new_scope() {
    let g = graph();
    let options = json!({"options": {"appearance": {"openEnds": "unresolved"}}});
    let (mut s, _) = open(&g, &scope(&["d"], 0), options);
    let d = s.run_value(&json!({"op": "details", "nodeId": "d"}));
    assert_eq!(d["completeness"]["openEnds"], 4);
    let answer = expand(&mut s, &g, json!({"hops": 5}));
    assert_eq!(answer["ok"], true, "{answer}");
    // The whole graph but pkg's chain is reached by the frontier: only `ghost` and `open` remain, and the container (an ancestor).
    assert_eq!(answer["completeness"]["complete"], false);
    let sc = s.run_value(&json!({"op": "scene"}));
    let ends: usize = sc["scene"]["openEnds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["count"].as_u64().unwrap() as usize)
        .sum();
    assert_eq!(ends, answer["boundary"].as_array().unwrap().len());
    let find = s.run_value(&json!({"op": "find", "query": "e"}));
    assert_eq!(find["completeness"]["reason"], "scope");
    // Expanding at the ancestor completes everything but the dangling and target-less edges.
    let all = expand(&mut s, &g, json!({"at": ["pkg"], "hops": 3}));
    assert_eq!(all["ok"], true, "{all}");
    assert_eq!(ids(&all["stubs"]), BTreeSet::new());
    // Writes stay refused (ADR 0043: the writes belong to the store adapter, step 7).
    for request in [
        json!({"op": "patch", "patch": {"nodes": [node("zz", None)]}}),
        json!({"op": "payload", "set": {"nodes": {"a": {"k": 1}}}}),
    ] {
        let r = s.run_value(&request);
        assert_eq!(r["ok"], false, "{request}");
        assert!(
            r["error"].as_str().unwrap().contains("scope session"),
            "{r}"
        );
    }
    // Refused again after the expansion, also on the text path.
    let r = s.run_value(&json!({"op": "patch", "patch": {"nodes": [node("zz", None)]}}));
    assert_eq!(r["ok"], false);
    for request in [
        json!({"op": "payload", "set": {"nodes": {"a": {"k": 1}}}}),
        json!({"op": "diff", "graph": g, "apply": true}),
        json!({"op": "patch", "patch": {"nodes": [node("zz", None)]}}),
    ] {
        let refused: Value = serde_json::from_str(&s.run(&request.to_string())).unwrap();
        assert_eq!(refused["ok"], false, "{request}");
        assert!(
            refused["error"].as_str().unwrap().contains("scope session"),
            "{refused}"
        );
    }
}

/// A replica that follows `changesSince` must not be told "no changes" after an expansion (the log is cleared: `resync`), on
/// the patch path and with a fresh layout; an expansion that reaches nothing leaves the log alone.
#[test]
fn changes_since_after_an_expansion_answers_resync() {
    let g = graph();
    for fresh in [false, true] {
        let (mut s, _) = open(&g, &scope(&["a"], 1), json!({}));
        let head = s.run_value(&json!({"op": "changesSince", "sequence": 0}));
        assert_eq!(head["ok"], true, "{head}");
        let since = head["sequence"].as_u64().unwrap();
        let mut request = json!({"at": ["c"], "hops": 1});
        if fresh {
            request["layout"] = json!("fresh");
        }
        assert_eq!(expand(&mut s, &g, request)["ok"], true);
        let after = s.run_value(&json!({"op": "changesSince", "sequence": since}));
        assert_eq!(after["resync"], true, "fresh {fresh}: {after}");
        let head = s.run_value(&json!({"op": "changesSince", "sequence": 0}));
        let since = head["sequence"].as_u64().unwrap();
        let none = expand(&mut s, &g, json!({"at": ["a"], "hops": 0}));
        assert_eq!(none["expanded"], false, "{none}");
        let r = s.run_value(&json!({"op": "changesSince", "sequence": since}));
        assert!(r.get("resync").is_none(), "{r}");
    }
}

/// A session that tracks what content was loaded: the members an expansion adds are not loaded (patch path); a fresh layout
/// is an import, which ends the tracking.
#[test]
fn expansion_marks_the_new_members_as_not_loaded() {
    let g = graph();
    for fresh in [false, true] {
        let (mut origin, _) = open(&g, &scope(&["a"], 1), json!({}));
        let snapshot = origin.run_value(&json!({"op": "export"}))["snapshot"].clone();
        let mut plain = EngineSession::default();
        plain.run_value(&json!({"op": "import", "graph": g, "scene": false}));
        plain.run_value(
            &json!({"op": "payload", "loaded": {"columns": [{"on": "nodes", "key": "k"}]}}),
        );
        let content = plain.run_value(&json!({"op": "content"}));
        let mut s = EngineSession::default();
        let loaded = s.run_value(&json!({"op": "load", "snapshot": snapshot, "content": content}));
        assert_eq!(loaded["ok"], true, "{loaded}");
        let before = s.run_value(&json!({"op": "content"}));
        assert!(
            before["loaded"]["columns"][0].get("except").is_none(),
            "{before}"
        );
        let mut request = json!({"at": ["c"], "hops": 1});
        if fresh {
            request["layout"] = json!("fresh");
        }
        assert_eq!(expand(&mut s, &g, request)["ok"], true);
        let after = s.run_value(&json!({"op": "content"}));
        if fresh {
            assert!(after.get("loaded").is_none(), "{after}");
        } else {
            let except = after["loaded"]["columns"][0]["except"].to_string();
            assert!(except.contains("\"c\""), "{after}");
        }
    }
}

/// `expandScope` through the shared session store (the exclusive path).
#[test]
fn expand_scope_runs_through_shared_sessions() {
    let g = graph();
    let store = arqlet_runtime::shared_sessions::SharedSessionStore::default();
    let id = store.open();
    let run = |request: Value| -> Value {
        let mut blocks: Vec<Value> = Vec::new();
        for round in 0..20 {
            let mut r = request.clone();
            r["blocks"] = json!(blocks);
            r["round"] = json!(round);
            let answer: Value = serde_json::from_str(&store.run(id, &r.to_string())).unwrap();
            if answer["error"] != "demand" {
                return answer;
            }
            let loaded = call(json!({"op": "referenceBlocks", "graph": g, "revision": 7,
                "demands": answer["demand"]["blocks"]}));
            blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
        }
        panic!("the demand never ended");
    };
    let opened =
        run(json!({"op": "openScope", "open": true, "scope": scope(&["a"], 1), "revision": 7}));
    assert_eq!(opened["ok"], true, "{opened}");
    let expanded = run(json!({"op": "expandScope", "at": ["c"], "hops": 1}));
    assert_eq!(expanded["ok"], true, "{expanded}");
    assert_eq!(expanded["expanded"], true);
}

/// Export and load carry an expanded scope: a replica restores what the session is.
#[test]
fn an_expanded_scope_round_trips() {
    let g = graph();
    for fresh in [false, true] {
        let (mut s, _) = open(&g, &scope(&["a"], 1), json!({}));
        let mut request = json!({"at": ["c"], "hops": 1});
        if fresh {
            request["layout"] = json!("fresh");
        }
        assert_eq!(expand(&mut s, &g, request)["ok"], true);
        let exported = s.run_value(&json!({"op": "export"}));
        assert_eq!(
            exported["snapshot"]["partial"]["expansions"],
            json!([{"at": ["c"], "hops": 1}])
        );
        for text in [true, false] {
            let mut replica = EngineSession::default();
            let load = json!({"op": "load", "snapshot": exported["snapshot"]});
            let loaded = if text {
                serde_json::from_str(&replica.run(&load.to_string())).unwrap()
            } else {
                replica.run_value(&load)
            };
            assert_eq!(loaded["ok"], true, "{loaded}");
            assert_eq!(replica.run_value(&json!({"op": "export"})), exported);
            assert_eq!(
                replica.run_value(&json!({"op": "details", "nodeId": "d"}))["completeness"],
                s.run_value(&json!({"op": "details", "nodeId": "d"}))["completeness"]
            );
            // The replica can expand further: it asks, the host answers, and the result is the larger scope.
            let more = expand(&mut replica, &g, json!({"moreHops": 3}));
            assert_eq!(more["ok"], true, "{more}");
        }
        // A scope that was never expanded exports as before (no `expansions`).
        let (mut plain, _) = open(&g, &scope(&["a"], 1), json!({}));
        let p = plain.run_value(&json!({"op": "export"}));
        assert!(p["snapshot"]["partial"].get("expansions").is_none());
    }
}

/// Full sessions and the stateless operation: refused, and nothing changes.
#[test]
fn expand_scope_needs_a_scope_session() {
    let g = graph();
    let mut full = EngineSession::default();
    full.run_value(&json!({"op": "import", "graph": g, "limit": 100}));
    let before = full.run_value(&json!({"op": "export"}));
    let r = full.run_value(&json!({"op": "expandScope"}));
    assert_eq!(r["ok"], false);
    assert!(
        r["error"].as_str().unwrap().contains("scope session"),
        "{r}"
    );
    assert_eq!(full.run_value(&json!({"op": "export"})), before);
    let stateless = call(json!({"op": "expandScope"}));
    assert_eq!(stateless["error"], "session");
}
